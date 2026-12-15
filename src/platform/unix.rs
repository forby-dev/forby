use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    num::NonZeroU32,
    process::{Child, Command, Stdio},
    ptr,
};

use anyhow::{Context, Result};
use socket2::Socket;

use crate::config::Mode;

use super::DeviceInfo;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

pub(super) fn outbound_interface(address: SocketAddr) -> Option<NonZeroU32> {
    let local = if address.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(local).ok()?;
    socket.connect(address).ok()?;
    let source = socket.local_addr().ok()?.ip();
    let mut interfaces = ptr::null_mut();
    // The address list and each name remain valid until freeifaddrs.
    unsafe {
        if libc::getifaddrs(&mut interfaces) != 0 {
            return None;
        }
        let mut current = interfaces;
        let mut found = None;
        while let Some(interface) = current.as_ref() {
            current = interface.ifa_next;
            let Some(address) = interface.ifa_addr.as_ref() else {
                continue;
            };
            let ip = match i32::from(address.sa_family) {
                libc::AF_INET => {
                    let ipv4 = &*interface.ifa_addr.cast::<libc::sockaddr_in>();
                    IpAddr::V4(Ipv4Addr::from(ipv4.sin_addr.s_addr.to_ne_bytes()))
                }
                libc::AF_INET6 => {
                    let ipv6 = &*interface.ifa_addr.cast::<libc::sockaddr_in6>();
                    IpAddr::V6(Ipv6Addr::from(ipv6.sin6_addr.s6_addr))
                }
                _ => continue,
            };
            if ip == source {
                found = NonZeroU32::new(libc::if_nametoindex(interface.ifa_name));
                break;
            }
        }
        libc::freeifaddrs(interfaces);
        found
    }
}

pub(super) fn bind_outbound_interface(
    socket: &Socket,
    ipv4: bool,
    index: NonZeroU32,
) -> io::Result<()> {
    if ipv4 {
        socket.bind_device_by_index_v4(Some(index))
    } else {
        socket.bind_device_by_index_v6(Some(index))
    }
}

pub fn zapret_running() -> bool {
    false
}

pub fn stop_zapret() -> Result<()> {
    Ok(())
}

pub fn elevated_for(mode: Mode) -> bool {
    mode != Mode::Proxy || cfg!(target_os = "macos")
}

pub fn elevate(port: u16, token: &str, mode: Mode) -> Result<()> {
    let exe = std::env::current_exe()?;
    let mut command = elevation_command(&exe, &port.to_string(), token, mode.helper_arg())?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Не удалось запросить права на изменение сети")?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn prepare_helper() -> Result<()> {
    anyhow::ensure!(
        unsafe { libc::geteuid() } == 0,
        "Для изменения сети требуются права администратора"
    );
    Ok(())
}

pub fn configure_command(_: &mut Command, _: Option<Mode>) {}

pub fn graceful_stop(child: &Child, _: Mode) -> bool {
    // The PID belongs to the running child we own and have not yet reaped.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) == 0 }
}

pub struct ChildGuard;

impl ChildGuard {
    pub fn new(_: &Child) -> Result<Self> {
        Ok(Self)
    }
}
