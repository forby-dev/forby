use std::{
    ffi::OsStr,
    io,
    mem::{size_of, size_of_val},
    net::SocketAddr,
    num::NonZeroU32,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command},
    ptr::null,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use socket2::{SockAddr, Socket};
use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, GlobalFree, HANDLE},
    NetworkManagement::IpHelper::GetBestInterfaceEx,
    Networking::{
        WinInet::*,
        WinSock::{
            IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, WSAGetLastError, setsockopt,
        },
    },
    System::{
        Console::{AllocConsole, CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent, GetConsoleWindow},
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
        SystemInformation::OSVERSIONINFOW,
        Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW},
    },
    UI::{
        Shell::{SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::{SW_HIDE, ShowWindow},
    },
};
use windows_sys::{Wdk::System::SystemServices::RtlGetVersion, w};

use crate::config::{HTTP_ADDRESS, Mode};

use super::DeviceInfo;

mod connections;
pub(crate) use connections::established_connections;

mod tun_service;
pub use tun_service::{helper_listener, start_tun_service, tun_service_command};

mod zapret;
pub use zapret::{STOP_ZAPRET_ARG, stop_zapret, stop_zapret_elevated, zapret_running};

pub(super) fn outbound_interface(address: SocketAddr) -> Option<NonZeroU32> {
    let address = SockAddr::from(address);
    let mut index = 0;
    // SockAddr holds a Winsock sockaddr of the correct family and size.
    let status = unsafe { GetBestInterfaceEx(address.as_ptr().cast(), &mut index) };
    (status == ERROR_SUCCESS)
        .then(|| NonZeroU32::new(index))
        .flatten()
}

pub(super) fn bind_outbound_interface(
    socket: &Socket,
    ipv4: bool,
    index: NonZeroU32,
) -> io::Result<()> {
    let (level, option, index) = if ipv4 {
        (IPPROTO_IP, IP_UNICAST_IF, index.get().to_be())
    } else {
        (IPPROTO_IPV6, IPV6_UNICAST_IF, index.get())
    };
    // Winsock reads a DWORD, with network byte order for IPv4 and host order for IPv6.
    let status = unsafe {
        setsockopt(
            socket.as_raw_socket() as usize,
            level,
            option,
            (&raw const index).cast(),
            size_of_val(&index) as i32,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
    }
    Ok(())
}

pub(crate) fn device_info() -> DeviceInfo {
    let mut system = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    let version = (unsafe { RtlGetVersion(&mut system) } == 0).then(|| {
        format!(
            "{}.{}.{}",
            system.dwMajorVersion, system.dwMinorVersion, system.dwBuildNumber
        )
    });

    DeviceInfo {
        os: "Windows",
        version,
        model: device_model(),
    }
}

fn device_model() -> Option<String> {
    let mut model = [0u16; 512];
    let mut size = size_of_val(&model) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"HARDWARE\DESCRIPTION\System\BIOS"),
            w!("SystemProductName"),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            model.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if result != ERROR_SUCCESS {
        return None;
    }
    let length = model.iter().position(|&unit| unit == 0)?;
    String::from_utf16(&model[..length]).ok()
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
pub struct ProxySettings {
    flags: u32,
    server: String,
    bypass: String,
}

impl ProxySettings {
    pub fn current() -> Result<Self> {
        let mut options = proxy_options();
        let mut list = option_list(&mut options);
        let mut size = list.dwSize;
        let result = unsafe {
            InternetQueryOptionW(
                null(),
                INTERNET_OPTION_PER_CONNECTION_OPTION,
                (&mut list as *mut INTERNET_PER_CONN_OPTION_LISTW).cast(),
                &mut size,
            )
        };
        let error = io::Error::last_os_error();
        // WinINet allocates the returned strings, even if a later option fails.
        let server = unsafe { take_string(options[1].Value.pszValue) };
        let bypass = unsafe { take_string(options[2].Value.pszValue) };
        if result == 0 {
            return Err(error).context("Не удалось прочитать системный прокси Windows");
        }
        Ok(Self {
            flags: unsafe { options[0].Value.dwValue },
            server,
            bypass,
        })
    }

    pub fn enabled(&self) -> Self {
        Self {
            flags: PROXY_TYPE_DIRECT | PROXY_TYPE_PROXY,
            server: HTTP_ADDRESS.into(),
            bypass: "<local>".into(),
        }
    }

    pub fn apply(&self) -> Result<()> {
        let mut server = wide(&self.server);
        let mut bypass = wide(&self.bypass);
        let mut options = proxy_options();
        options[0].Value.dwValue = self.flags;
        options[1].Value.pszValue = server.as_mut_ptr();
        options[2].Value.pszValue = bypass.as_mut_ptr();
        let list = option_list(&mut options);
        unsafe {
            if InternetSetOptionW(
                null(),
                INTERNET_OPTION_PER_CONNECTION_OPTION,
                (&list as *const INTERNET_PER_CONN_OPTION_LISTW).cast(),
                list.dwSize,
            ) == 0
            {
                return Err(io::Error::last_os_error())
                    .context("Не удалось изменить системный прокси Windows");
            }
            InternetSetOptionW(null(), INTERNET_OPTION_PROXY_SETTINGS_CHANGED, null(), 0);
            InternetSetOptionW(null(), INTERNET_OPTION_SETTINGS_CHANGED, null(), 0);
            InternetSetOptionW(null(), INTERNET_OPTION_REFRESH, null(), 0);
        }
        Ok(())
    }

    pub fn restore(&self, applied: &Self) -> Result<()> {
        if Self::current()? == *applied {
            self.apply()?;
        }
        Ok(())
    }
}

fn proxy_options() -> [INTERNET_PER_CONN_OPTIONW; 3] {
    [
        INTERNET_PER_CONN_FLAGS,
        INTERNET_PER_CONN_PROXY_SERVER,
        INTERNET_PER_CONN_PROXY_BYPASS,
    ]
    .map(|option| INTERNET_PER_CONN_OPTIONW {
        dwOption: option,
        ..Default::default()
    })
}

fn option_list(options: &mut [INTERNET_PER_CONN_OPTIONW]) -> INTERNET_PER_CONN_OPTION_LISTW {
    INTERNET_PER_CONN_OPTION_LISTW {
        dwSize: size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
        dwOptionCount: options.len() as u32,
        pOptions: options.as_mut_ptr(),
        ..Default::default()
    }
}

unsafe fn take_string(pointer: *mut u16) -> String {
    if pointer.is_null() {
        return String::new();
    }
    // The pointer is a NUL-terminated string owned by WinINet's caller.
    unsafe {
        let len = (0..).take_while(|&index| *pointer.add(index) != 0).count();
        let value = String::from_utf16_lossy(std::slice::from_raw_parts(pointer, len));
        GlobalFree(pointer.cast());
        value
    }
}

pub fn elevated_for(mode: Mode) -> bool {
    mode != Mode::Proxy
}

pub fn elevate(port: u16, token: &str, mode: Mode) -> Result<()> {
    let exe = wide(std::env::current_exe()?.as_os_str());
    let verb = wide("runas");
    let args = wide(format!(
        "--network-helper {port} {token} {}",
        mode.helper_arg()
    ));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        lpVerb: verb.as_ptr(),
        lpFile: exe.as_ptr(),
        lpParameters: args.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(1223) {
            bail!("Запрос прав для TUN отменён");
        }
        return Err(error).context("Не удалось запросить права для TUN");
    }
    Ok(())
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

pub fn prepare_helper() -> Result<()> {
    // TUN needs a shared console so Xray can receive Ctrl+Break and remove its routes.
    unsafe {
        if AllocConsole() == 0 {
            return Err(io::Error::last_os_error()).context("Не удалось подготовить остановку TUN");
        }
        let window = GetConsoleWindow();
        if !window.is_null() {
            ShowWindow(window, SW_HIDE);
        }
    }
    Ok(())
}

pub fn configure_command(command: &mut Command, session_mode: Option<Mode>) {
    command.creation_flags(
        if matches!(session_mode, Some(Mode::Tun | Mode::TunProxy)) {
            CREATE_NEW_PROCESS_GROUP
        } else {
            CREATE_NO_WINDOW
        },
    );
}

pub fn graceful_stop(child: &Child, mode: Mode) -> bool {
    mode != Mode::Proxy && unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, child.id()) != 0 }
}

pub struct ChildGuard {
    _job: OwnedHandle,
}

impl ChildGuard {
    pub fn new(child: &Child) -> Result<Self> {
        unsafe {
            let handle = CreateJobObjectW(null(), null());
            if handle.is_null() {
                return Err(io::Error::last_os_error())
                    .context("Не удалось создать группу процесса Xray");
            }
            let owned = OwnedHandle::from_raw_handle(handle);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) == 0
                || AssignProcessToJobObject(handle, child.as_raw_handle() as HANDLE) == 0
            {
                return Err(io::Error::last_os_error())
                    .context("Не удалось привязать процесс Xray к Forby");
            }
            Ok(Self { _job: owned })
        }
    }
}
mod profile_protection;
pub(crate) use profile_protection::{protect_profiles, unprotect_profiles};
