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
