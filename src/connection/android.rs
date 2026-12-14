use std::{io, os::fd::AsRawFd, os::unix::process::CommandExt, path::Path};

use anyhow::Result;
use serde_json::Value;

use super::{Core, xray_command};
use crate::{
    android,
    config::{self, Mode},
    statistics::Counts,
};

pub struct Session(Core);

impl Session {
    pub fn start(profile: &Value, mode: Mode, _: &Path, assets: Option<&Path>) -> Result<Self> {
        let config = config::build(profile, mode)?;
        let mut command = xray_command(Some(mode), assets)?;
        let tunnel = (mode == Mode::Tun).then(android::open_tunnel).transpose()?;
        if let Some(tunnel) = &tunnel {
            let fd = tunnel.as_raw_fd();
            command.env("XRAY_TUN_FD", fd.to_string());
            // Inherit the descriptor in Xray only. Forby closes its own copy after launch.
            unsafe {
                command.pre_exec(move || {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        Core::start_session(config, mode, &mut command).map(Self)
    }

    pub fn running(&mut self) -> bool {
        self.0.running()
    }

    pub fn collect(&mut self, counts: &mut Counts) -> Result<bool> {
        counts.add(self.0.take_requests());
        Ok(true)
    }

    pub fn stop(mut self, counts: &mut Counts) -> Result<()> {
        self.0.finish(counts)
    }
}

pub fn recover(_: &Path) -> Result<()> {
    // Android removes the VPN interface when Xray's descriptor closes.
    Ok(())
}
