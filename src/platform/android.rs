use std::{
    io,
    os::unix::process::CommandExt,
    process::{Child, Command},
    sync::{Mutex, MutexGuard},
};

use anyhow::Result;

use crate::config::Mode;

pub(crate) use crate::android::device_info;
pub use crate::android::xray_paths;

pub type ProfileLock = MutexGuard<'static, ()>;

pub fn lock_profile_store() -> Result<ProfileLock> {
    // The activity and VPN service share this process. Xray never writes the store.
    static STORE: Mutex<()> = Mutex::new(());
    STORE
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Хранилище профилей уже открыто в Forby"))
}

pub fn configure_command(command: &mut Command, _: Option<Mode>) {
    // The kernel reaps the tunnel when Forby's worker dies, including on process kill.
    unsafe {
        let parent = libc::getpid();
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

pub fn graceful_stop(child: &Child, _: Mode) -> bool {
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) == 0 }
}

pub struct ChildGuard;

impl ChildGuard {
    pub fn new(_: &Child) -> Result<Self> {
        Ok(Self)
    }
}
