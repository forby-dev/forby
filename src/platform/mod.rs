#[cfg(not(target_os = "android"))]
pub(crate) mod autostart;

pub(crate) struct DeviceInfo {
    pub os: &'static str,
    pub version: Option<String>,
    pub model: Option<String>,
}

#[cfg(not(target_os = "android"))]
mod tcp_route;
#[cfg(not(target_os = "android"))]
pub(crate) use tcp_route::TcpRoute;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(all(unix, not(target_os = "android")))]
mod unix;
#[cfg(all(unix, not(target_os = "android")))]
pub use unix::*;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
pub use android::*;

#[cfg(unix)]
mod child {
    use crate::config::Mode;
    use anyhow::Result;
    use std::process::Child;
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
}
#[cfg(unix)]
pub use child::{ChildGuard, graceful_stop};
