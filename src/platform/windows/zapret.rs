use std::{
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_SERVICE_CANNOT_ACCEPT_CTRL,
        ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_NOT_ACTIVE, INVALID_HANDLE_VALUE,
        WAIT_OBJECT_0,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Services::{
            CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatus,
            SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS,
            SERVICE_STATUS, SERVICE_STOP, SERVICE_STOP_PENDING, SERVICE_STOPPED,
        },
        Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess,
            WaitForSingleObject,
        },
    },
    UI::{
        Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::SW_HIDE,
    },
};
use windows_sys::w;

use super::wide;

pub const STOP_ZAPRET_ARG: &str = "--stop-zapret";
const PROCESS_NAMES: [&str; 2] = ["winws.exe", "winws2.exe"];
const SERVICE_NAME: windows_sys::core::PCWSTR = w!("zapret");
const STOP_TIMEOUT: Duration = Duration::from_secs(3);
const SERVICE_TIMEOUT: Duration = Duration::from_secs(5);
const ELEVATED_TIMEOUT: u32 = 30_000;

enum TerminateOutcome {
    Stopped,
    NeedsElevation,
}

struct ServiceHandle(SC_HANDLE);

impl Drop for ServiceHandle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

pub fn zapret_running() -> bool {
    zapret_pids().is_ok_and(|pids| !pids.is_empty())
}

fn stop_zapret_inner() -> Result<TerminateOutcome> {
    if matches!(stop_service()?, TerminateOutcome::NeedsElevation) {
        return Ok(TerminateOutcome::NeedsElevation);
    }
    terminate_zapret()
}

pub fn stop_zapret_elevated() -> Result<()> {
    match stop_zapret_inner()? {
        TerminateOutcome::Stopped => Ok(()),
        TerminateOutcome::NeedsElevation => bail!("Недостаточно прав для закрытия zapret"),
    }
}

pub fn stop_zapret() -> Result<()> {
    if !zapret_running() {
        return Ok(());
    }
    match stop_zapret_inner() {
        Ok(TerminateOutcome::Stopped) => return Ok(()),
        Ok(TerminateOutcome::NeedsElevation) => {}
        Err(error) => {
            if !zapret_running() {
                return Ok(());
            }
            return Err(error);
        }
    }
    elevate_stop()?;
    ensure!(!zapret_running(), "Не удалось закрыть zapret");
    Ok(())
}

fn stop_service() -> Result<TerminateOutcome> {
    let manager = unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
            return Ok(TerminateOutcome::NeedsElevation);
        }
        return Err(error).context("Не удалось получить доступ к службам Windows");
    }
    let manager = ServiceHandle(manager);
    let query = unsafe { OpenServiceW(manager.0, SERVICE_NAME, SERVICE_QUERY_STATUS) };
    if query.is_null() {
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(code) if code == ERROR_SERVICE_DOES_NOT_EXIST as i32 => {
                return Ok(TerminateOutcome::Stopped);
            }
            Some(code) if code == ERROR_ACCESS_DENIED as i32 => {
                return Ok(TerminateOutcome::NeedsElevation);
            }
            _ => return Err(error).context("Не удалось открыть службу zapret"),
        }
    }
    let query = ServiceHandle(query);
    let mut status = SERVICE_STATUS::default();
    if unsafe { QueryServiceStatus(query.0, &mut status) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
            return Ok(TerminateOutcome::NeedsElevation);
        }
        return Err(error).context("Не удалось проверить состояние службы zapret");
    }
    if status.dwCurrentState == SERVICE_STOPPED {
        return Ok(TerminateOutcome::Stopped);
    }
    let service =
        unsafe { OpenServiceW(manager.0, SERVICE_NAME, SERVICE_STOP | SERVICE_QUERY_STATUS) };
    if service.is_null() {
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(code) if code == ERROR_SERVICE_DOES_NOT_EXIST as i32 => {
                return Ok(TerminateOutcome::Stopped);
            }
            Some(code) if code == ERROR_ACCESS_DENIED as i32 => {
                return Ok(TerminateOutcome::NeedsElevation);
            }
            _ => return Err(error).context("Не удалось открыть службу zapret"),
        }
    }
    let service = ServiceHandle(service);
    if status.dwCurrentState != SERVICE_STOP_PENDING {
        let mut ignored = SERVICE_STATUS::default();
        if unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut ignored) } == 0 {
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(code)
                    if code == ERROR_SERVICE_NOT_ACTIVE as i32
                        || code == ERROR_SERVICE_DOES_NOT_EXIST as i32 =>
                {
                    return Ok(TerminateOutcome::Stopped);
                }
                Some(code) if code == ERROR_ACCESS_DENIED as i32 => {
                    return Ok(TerminateOutcome::NeedsElevation);
                }
                Some(code) if code == ERROR_SERVICE_CANNOT_ACCEPT_CTRL as i32 => {}
                _ => return Err(error).context("Не удалось остановить службу zapret"),
            }
        }
    }
    let deadline = Instant::now() + SERVICE_TIMEOUT;
    loop {
        if unsafe { QueryServiceStatus(query.0, &mut status) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
                return Ok(TerminateOutcome::NeedsElevation);
            }
            return Err(error).context("Не удалось проверить состояние службы zapret");
        }
        if status.dwCurrentState == SERVICE_STOPPED {
            return Ok(TerminateOutcome::Stopped);
        }
        if Instant::now() >= deadline {
            bail!("Служба zapret не остановилась вовремя");
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn is_zapret_process(name: &str) -> bool {
    PROCESS_NAMES
        .iter()
        .any(|process| name.eq_ignore_ascii_case(process))
}

fn zapret_pids() -> Result<Vec<u32>> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error()).context("Не удалось получить список процессов");
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut pids = Vec::new();
    let mut found = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } != 0;
    while found {
        let length = entry
            .szExeFile
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(entry.szExeFile.len());
        if let Ok(name) = String::from_utf16(&entry.szExeFile[..length])
            && is_zapret_process(&name)
            && entry.th32ProcessID != 0
        {
            pids.push(entry.th32ProcessID);
        }
        found = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } != 0;
    }
    Ok(pids)
}

fn terminate_zapret() -> Result<TerminateOutcome> {
    let pids = zapret_pids()?;
    if pids.is_empty() {
        return Ok(TerminateOutcome::Stopped);
    }
    let mut needs_elevation = false;
    let mut failure = None;
    for pid in pids {
        if pid == std::process::id() {
            continue;
        }
        let handle = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(code) if code == ERROR_ACCESS_DENIED as i32 => needs_elevation = true,
                Some(code) if code == ERROR_INVALID_PARAMETER as i32 => {}
                _ => {
                    failure.get_or_insert(error);
                }
            }
            continue;
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        if unsafe { TerminateProcess(handle.as_raw_handle(), 1) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
                needs_elevation = true;
            } else if error.raw_os_error() != Some(ERROR_INVALID_PARAMETER as i32) {
                failure.get_or_insert(error);
            }
            continue;
        }
        unsafe { WaitForSingleObject(handle.as_raw_handle(), STOP_TIMEOUT.as_millis() as u32) };
    }
    if needs_elevation {
        return Ok(TerminateOutcome::NeedsElevation);
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    loop {
        if zapret_pids()?.is_empty() {
            return Ok(TerminateOutcome::Stopped);
        }
        if Instant::now() >= deadline {
            return Err(failure
                .map(anyhow::Error::from)
                .unwrap_or_else(|| anyhow::anyhow!("Не удалось закрыть zapret")));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn elevate_stop() -> Result<()> {
    let exe = wide(std::env::current_exe()?.as_os_str());
    let verb = wide("runas");
    let args = wide(STOP_ZAPRET_ARG);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: verb.as_ptr(),
        lpFile: exe.as_ptr(),
        lpParameters: args.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(1223) {
            bail!("Закрытие zapret отменено");
        }
        return Err(error).context("Не удалось запросить права для закрытия zapret");
    }
    if !info.hProcess.is_null() {
        let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
        if unsafe { WaitForSingleObject(process.as_raw_handle(), ELEVATED_TIMEOUT) }
            != WAIT_OBJECT_0
        {
            bail!("Закрытие zapret не завершилось вовремя");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_zapret_process;

    #[test]
    fn matches_only_zapret_bypass_processes() {
        assert!(is_zapret_process("winws.exe"));
        assert!(is_zapret_process("WINWS2.EXE"));
        assert!(!is_zapret_process("winws1.exe"));
        assert!(!is_zapret_process("xray.exe"));
        assert!(!is_zapret_process("winws.exe.bak"));
    }
}
