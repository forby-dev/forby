use std::{
    ffi::OsString,
    io,
    mem::size_of,
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawSocket, FromRawHandle, FromRawSocket, OwnedHandle, OwnedSocket},
    },
    ptr::{null, null_mut},
    sync::{Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use windows_sys::{
    Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_CANNOT_ACCEPT_CTRL,
            ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_NOT_ACTIVE, ERROR_SERVICE_SPECIFIC_ERROR,
            HANDLE, LocalFree, NO_ERROR,
        },
        Networking::WinSock::{
            AF_INET, INVALID_SOCKET, SO_EXCLUSIVEADDRUSE, SOCK_STREAM, SOCKADDR_IN, SOL_SOCKET,
            WSA_FLAG_NO_HANDLE_INHERIT, WSA_FLAG_OVERLAPPED, WSADATA, WSAGetLastError, WSASocketW,
            WSAStartup, bind, listen, setsockopt,
        },
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1,
            },
            DACL_SECURITY_INFORMATION, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        System::{
            Services::*,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
        UI::Shell::{CSIDL_PROGRAM_FILES, SHGetFolderPathW},
    },
    core::PWSTR,
};

use super::wide;
use crate::connection;

const NAME: &str = "NetHelper";
const DISPLAY_NAME: &str = "Network Helper";
// Registered by releases before the system-facing rename.
const LEGACY_NAME: &str = "ForbyTun";
const COMMAND: &str = "--tun-service";
const DELETE: u32 = 0x0001_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const POLL: Duration = Duration::from_millis(100);
const STOP_TIMEOUT: Duration = Duration::from_secs(30);

pub fn tun_service_command(command: &str) -> Option<Result<()>> {
    match command {
        COMMAND => Some(dispatch()),
        "--install-tun-service" => Some(install()),
        "--remove-tun-service" => Some(remove()),
        _ => None,
    }
}

struct ServiceHandle(SC_HANDLE);

impl ServiceHandle {
    fn new(handle: SC_HANDLE) -> io::Result<Self> {
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }

    fn manager(access: u32) -> io::Result<Self> {
        Self::new(unsafe { OpenSCManagerW(null(), null(), access) })
    }

    fn service(&self, name: &str, access: u32) -> io::Result<Self> {
        Self::new(unsafe { OpenServiceW(self.0, wide(name).as_ptr(), access) })
    }

    fn status(&self) -> io::Result<u32> {
        let mut status = SERVICE_STATUS::default();
        if unsafe { QueryServiceStatus(self.0, &mut status) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(status.dwCurrentState)
    }
}

impl Drop for ServiceHandle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn is_error(error: &io::Error, code: u32) -> bool {
    error.raw_os_error() == Some(code as i32)
}

pub fn start_tun_service(port: u16, token: &str, mode: crate::config::Mode) -> Result<bool> {
    let manager = ServiceHandle::manager(SC_MANAGER_CONNECT)?;
    let service = match manager.service(NAME, SERVICE_START) {
        Ok(service) => service,
        Err(error)
            if is_error(&error, ERROR_SERVICE_DOES_NOT_EXIST)
                || is_error(&error, ERROR_ACCESS_DENIED) =>
        {
            return Ok(false);
        }
        Err(error) => return Err(error).context("Не удалось открыть службу TUN"),
    };
    let port = wide(port.to_string());
    let token = wide(token);
    let mode = wide(mode.helper_arg());
    let args = [port.as_ptr(), token.as_ptr(), mode.as_ptr()];
    // The previous session may have acknowledged disconnect just before reporting stopped.
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if unsafe { StartServiceW(service.0, args.len() as u32, args.as_ptr()) } != 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        if !is_error(&error, ERROR_SERVICE_ALREADY_RUNNING) {
            return Err(error).context("Не удалось запустить службу TUN");
        }
        ensure!(Instant::now() < deadline, "Служба TUN уже занята");
        thread::sleep(POLL);
    }
}

fn install() -> Result<()> {
    let executable = installed_executable()?;
    let mut command = OsString::from("\"");
    command.push(executable);
    command.push(format!("\" {COMMAND}"));
    let sid = current_user_sid()?;
    // Only the account that confirmed setup can start TUN from an unelevated GUI.
    let sddl = wide(format!(
        "D:(A;;{SERVICE_ALL_ACCESS:#x};;;SY)(A;;{SERVICE_ALL_ACCESS:#x};;;BA)(A;;RP;;;{sid})"
    ));
    let mut descriptor = null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    // Old releases registered a recognizable service name. Remove it before
    // creating the neutral one so an upgrade cannot leave both behind.
    let _ = remove_service(LEGACY_NAME);
    let result = create(&wide(command), descriptor);
    unsafe { LocalFree(descriptor) };
    result
}

fn installed_executable() -> Result<std::path::PathBuf> {
    let mut buffer = [0; 260];
    let status = unsafe {
        SHGetFolderPathW(
            null_mut(),
            CSIDL_PROGRAM_FILES as i32,
            null_mut(),
            0,
            buffer.as_mut_ptr(),
        )
    };
    ensure!(status >= 0, "Папка Program Files недоступна");
    let root = std::fs::canonicalize(unsafe { wide_string(buffer.as_mut_ptr()) })?;
    let app = root.join("Forby");
    let exe = std::env::current_exe()?;
    ensure!(
        std::fs::canonicalize(&exe)? == app.join("Forby.exe"),
        "Установите Forby в Program Files для регистрации службы TUN"
    );
    for file in ["xray.exe", "wintun.dll"] {
        let path = app.join("xray").join(file);
        ensure!(
            std::fs::canonicalize(&path)? == path,
            "Комплектный Xray недоступен"
        );
    }
    Ok(exe)
}

fn create(command: &[u16], descriptor: *mut std::ffi::c_void) -> Result<()> {
    let manager = ServiceHandle::manager(SC_MANAGER_CREATE_SERVICE)?;
    let service = ServiceHandle::new(unsafe {
        CreateServiceW(
            manager.0,
            wide(NAME).as_ptr(),
            wide(DISPLAY_NAME).as_ptr(),
            WRITE_DAC | DELETE,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_DEMAND_START,
            SERVICE_ERROR_NORMAL,
            command.as_ptr(),
            null(),
            null_mut(),
            null(),
            null(),
            null(),
        )
    })?;
    if unsafe { SetServiceObjectSecurity(service.0, DACL_SECURITY_INFORMATION, descriptor) } == 0 {
        let error = io::Error::last_os_error();
        unsafe { DeleteService(service.0) };
        return Err(error.into());
    }
    Ok(())
}

fn current_user_sid() -> Result<String> {
    let mut token: HANDLE = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let _token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut size = 0;
    unsafe { GetTokenInformation(token, TokenUser, null_mut(), 0, &mut size) };
    ensure!(
        size as usize >= size_of::<TOKEN_USER>(),
        "SID Windows недоступен"
    );
    let mut buffer = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut sid = null_mut();
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let sid_text = unsafe { wide_string(sid) }.to_string_lossy().into_owned();
    unsafe { LocalFree(sid.cast()) };
    Ok(sid_text)
}

fn remove() -> Result<()> {
    let current = remove_service(NAME);
    let legacy = remove_service(LEGACY_NAME);
    current?;
    legacy
}

fn remove_service(name: &str) -> Result<()> {
    let manager = ServiceHandle::manager(SC_MANAGER_CONNECT)?;
    let service = match manager.service(
        name,
        SERVICE_QUERY_STATUS | SERVICE_STOP | SERVICE_CHANGE_CONFIG | DELETE,
    ) {
        Ok(service) => service,
        Err(error) if is_error(&error, ERROR_SERVICE_DOES_NOT_EXIST) => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    // Disable first so a racing GUI cannot restart the service during setup.
    if unsafe {
        ChangeServiceConfigW(
            service.0,
            SERVICE_NO_CHANGE,
            SERVICE_DISABLED,
            SERVICE_NO_CHANGE,
            null(),
            null(),
            null_mut(),
            null(),
            null(),
            null(),
            null(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    loop {
        let state = service.status()?;
        if state == SERVICE_STOPPED {
            if unsafe { DeleteService(service.0) } == 0 {
                return Err(io::Error::last_os_error().into());
            }
            return Ok(());
        }
        if state == SERVICE_RUNNING {
            let mut status = SERVICE_STATUS::default();
            if unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } == 0 {
                let error = io::Error::last_os_error();
                if !is_error(&error, ERROR_SERVICE_NOT_ACTIVE)
                    && !is_error(&error, ERROR_SERVICE_CANNOT_ACCEPT_CTRL)
                {
                    return Err(error.into());
                }
            }
        }
        ensure!(Instant::now() < deadline, "Служба TUN не остановилась");
        thread::sleep(POLL);
    }
}

fn dispatch() -> Result<()> {
    let mut name = wide(NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

struct ServiceState {
    // The SCM handle is opaque and can be used from both service threads.
    handle: usize,
    stopping: bool,
    stream: Option<TcpStream>,
}

static SERVICE: Mutex<ServiceState> = Mutex::new(ServiceState {
    handle: 0,
    stopping: false,
    stream: None,
});

impl ServiceState {
    fn report(&self, state: SERVICE_STATUS_CURRENT_STATE, failed: bool) {
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
            } else {
                0
            },
            dwWin32ExitCode: if failed {
                ERROR_SERVICE_SPECIFIC_ERROR
            } else {
                NO_ERROR
            },
            dwServiceSpecificExitCode: u32::from(failed),
            dwCheckPoint: u32::from(state == SERVICE_STOP_PENDING),
            dwWaitHint: if state == SERVICE_STOP_PENDING {
                STOP_TIMEOUT.as_millis() as u32
            } else {
                0
            },
        };
        unsafe { SetServiceStatus(self.handle as SERVICE_STATUS_HANDLE, &status) };
    }
}

unsafe extern "system" fn service_main(count: u32, args: *mut PWSTR) {
    let handle = unsafe { RegisterServiceCtrlHandlerW(wide(NAME).as_ptr(), Some(service_control)) };
    if handle.is_null() {
        return;
    }
    let failed = {
        let mut state = SERVICE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.handle = handle as usize;
        state.report(SERVICE_RUNNING, false);
        drop(state);
        let result = if count == 4 && !args.is_null() {
            let args = unsafe { std::slice::from_raw_parts(args, count as usize) };
            let port = unsafe { wide_string(args[1]) };
            let token = unsafe { wide_string(args[2]) };
            let mode = unsafe { wide_string(args[3]) };
            serve(
                &port.to_string_lossy(),
                &token.to_string_lossy(),
                &mode.to_string_lossy(),
            )
        } else {
            Ok(())
        };
        result.is_err()
    };
    let mut state = SERVICE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.stream = None;
    state.report(SERVICE_STOPPED, failed && !state.stopping);
    state.handle = 0;
}

unsafe extern "system" fn service_control(control: u32) {
    if matches!(control, SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN) {
        let mut state = SERVICE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.handle != 0 && !state.stopping {
            state.stopping = true;
            state.report(SERVICE_STOP_PENDING, false);
            if let Some(stream) = &state.stream {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}

fn serve(port: &str, token: &str, mode: &str) -> Result<()> {
    let mode = crate::config::Mode::from_helper_arg(mode)
        .filter(|mode| *mode != crate::config::Mode::Proxy)
        .context("Некорректный режим службы TUN")?;
    let port = port.parse::<u16>()?;
    let stream =
        TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2))?;
    let mut state = SERVICE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.stopping {
        return Ok(());
    }
    state.stream = Some(stream.try_clone()?);
    drop(state);
    connection::run_service_helper(stream, token, mode)
}

unsafe fn wide_string(pointer: PWSTR) -> OsString {
    unsafe {
        let length = (0..).take_while(|&index| *pointer.add(index) != 0).count();
        OsString::from_wide(std::slice::from_raw_parts(pointer, length))
    }
}

pub fn helper_listener() -> Result<TcpListener> {
    static WINSOCK: OnceLock<i32> = OnceLock::new();
    let code = *WINSOCK.get_or_init(|| unsafe { WSAStartup(0x0202, &mut WSADATA::default()) });
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code).into());
    }
    let socket = unsafe {
        WSASocketW(
            AF_INET as i32,
            SOCK_STREAM,
            0,
            null(),
            0,
            WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT,
        )
    };
    if socket == INVALID_SOCKET {
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }).into());
    }
    let socket = unsafe { OwnedSocket::from_raw_socket(socket as _) };
    let raw = socket.as_raw_socket() as _;
    let exclusive = 1i32;
    let mut address = SOCKADDR_IN {
        sin_family: AF_INET,
        ..Default::default()
    };
    address.sin_addr.S_un.S_addr = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());
    if unsafe {
        setsockopt(
            raw,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            (&exclusive as *const i32).cast(),
            size_of::<i32>() as i32,
        ) != 0
            || bind(
                raw,
                (&address as *const SOCKADDR_IN).cast(),
                size_of::<SOCKADDR_IN>() as i32,
            ) != 0
            || listen(raw, 16) != 0
    } {
        bail!(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
    }
    Ok(TcpListener::from(socket))
}
