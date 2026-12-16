use std::{collections::HashSet, mem::size_of, ptr::null_mut};

use anyhow::{Result, ensure};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, INVALID_HANDLE_VALUE},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP_STATE_ESTAB, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID,
        MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
};

// The bundled core keeps this name in every installation.
const BINARY: &str = "xray.exe";

/// Counts established TCP sockets of Xray that reach a non-loopback peer.
///
/// `pid` narrows the scan to one process. Without it, the counter falls back to
/// the process name, which is the only option for the elevated TUN service.
pub(crate) fn established_connections(pid: Option<u32>) -> Result<usize> {
    let pids = match pid {
        Some(pid) => HashSet::from([pid]),
        None => process_ids()?,
    };
    if pids.is_empty() {
        return Ok(0);
    }
    let mut total = 0;
    for family in [AF_INET as u32, AF_INET6 as u32] {
        total += table(family, &pids)?;
    }
    Ok(total)
}

fn process_ids() -> Result<HashSet<u32>> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    ensure!(
        snapshot != INVALID_HANDLE_VALUE,
        "Не удалось получить список процессов"
    );
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut pids = HashSet::new();
    let mut next = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while next {
        if name_matches(&entry.szExeFile) {
            pids.insert(entry.th32ProcessID);
        }
        next = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    unsafe { CloseHandle(snapshot) };
    Ok(pids)
}

fn name_matches(name: &[u16]) -> bool {
    let end = name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(name.len());
    String::from_utf16_lossy(&name[..end]).eq_ignore_ascii_case(BINARY)
}

fn table(family: u32, pids: &HashSet<u32>) -> Result<usize> {
    let mut size = 0;
    let status = unsafe {
        GetExtendedTcpTable(null_mut(), &mut size, 0, family, TCP_TABLE_OWNER_PID_ALL, 0)
    };
    ensure!(
        status == ERROR_INSUFFICIENT_BUFFER,
        "Не удалось получить размер таблицы соединений"
    );
    // Rows hold DWORD fields, so the buffer stays aligned for the table cast.
    let mut buffer = vec![0u32; size.div_ceil(4) as usize];
    let status = unsafe {
        GetExtendedTcpTable(
            buffer.as_mut_ptr().cast(),
            &mut size,
            0,
            family,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        )
    };
    ensure!(
        status == ERROR_SUCCESS,
        "Не удалось прочитать таблицу соединений"
    );
    // Both tables start with dwNumEntries and the rows follow in the same buffer.
    unsafe {
        if family == AF_INET as u32 {
            let table = &*buffer.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
            let entries = table.dwNumEntries as usize;
            ensure!(
                size_of::<u32>() + entries * size_of::<MIB_TCPROW_OWNER_PID>() <= size as usize,
                "Таблица соединений повреждена"
            );
            let rows = std::slice::from_raw_parts(table.table.as_ptr(), entries);
            Ok(rows
                .iter()
                .filter(|row| {
                    row.dwState == MIB_TCP_STATE_ESTAB as u32
                        && pids.contains(&row.dwOwningPid)
                        && !loopback_v4(row.dwRemoteAddr)
                })
                .count())
        } else {
            let table = &*buffer.as_ptr().cast::<MIB_TCP6TABLE_OWNER_PID>();
            let entries = table.dwNumEntries as usize;
            ensure!(
                size_of::<u32>() + entries * size_of::<MIB_TCP6ROW_OWNER_PID>() <= size as usize,
                "Таблица соединений повреждена"
            );
            let rows = std::slice::from_raw_parts(table.table.as_ptr(), entries);
            Ok(rows
                .iter()
                .filter(|row| {
                    row.dwState == MIB_TCP_STATE_ESTAB as u32
                        && pids.contains(&row.dwOwningPid)
                        && !loopback_v6(&row.ucRemoteAddr)
                })
                .count())
        }
    }
}

// Addresses arrive in network byte order, so the first byte is the first octet.
fn loopback_v4(address: u32) -> bool {
    address.to_ne_bytes()[0] == 127
}

fn loopback_v6(address: &[u8; 16]) -> bool {
    let loopback = address[..15].iter().all(|&byte| byte == 0) && address[15] == 1;
    let mapped = address[..10].iter().all(|&byte| byte == 0)
        && address[10] == 0xff
        && address[11] == 0xff
        && address[12] == 127;
    loopback || mapped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_xray_processes_match() {
        let wide = |text: &str| {
            let mut name = [0u16; 260];
            for (unit, letter) in name.iter_mut().zip(text.encode_utf16()) {
                *unit = letter;
            }
            name
        };
        assert!(name_matches(&wide("xray.exe")));
        assert!(name_matches(&wide("Xray.EXE")));
        assert!(!name_matches(&wide("xray.exe.bak")));
        assert!(!name_matches(&wide("notxray.exe")));
    }

    #[test]
    fn reads_the_system_tcp_table() {
        let count = established_connections(Some(std::process::id())).unwrap();
        assert!(count < 10_000);
    }

    #[test]
    fn loopback_addresses_are_recognized_in_both_families() {
        assert!(loopback_v4(u32::from_ne_bytes([127, 0, 0, 1])));
        assert!(loopback_v4(u32::from_ne_bytes([127, 12, 0, 9])));
        assert!(!loopback_v4(u32::from_ne_bytes([10, 0, 0, 1])));
        let mut address = [0u8; 16];
        address[15] = 1;
        assert!(loopback_v6(&address));
        let mut mapped = [0u8; 16];
        mapped[10] = 0xff;
        mapped[11] = 0xff;
        mapped[12] = 127;
        mapped[15] = 1;
        assert!(loopback_v6(&mapped));
        let mut public = [0u8; 16];
        public[0] = 0x20;
        public[1] = 0x01;
        assert!(!loopback_v6(&public));
    }
}
