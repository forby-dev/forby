use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

#[cfg(not(target_os = "android"))]
use anyhow::{Context, Result, ensure};
#[cfg(not(target_os = "android"))]
use std::process::{Command, Stdio};

use crate::profiles;

const NAME: &str = "forby.log";
const MAX_BYTES: u64 = 256 * 1024;

pub struct Journal(PathBuf);

impl Journal {
    pub fn new(directory: &Path) -> Self {
        Self(directory.join(NAME))
    }

    pub fn write(&self, message: &str, error: bool) {
        let _ = self.append(message, if error { "ERROR" } else { "INFO" });
    }

    #[cfg(not(target_os = "android"))]
    pub fn clear(&self) -> Result<()> {
        let archive = self.0.with_extension("log.1");
        if let Err(error) = fs::remove_file(archive)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error).context("Не удалось удалить архив журнала");
        }
        Self::options()
            .truncate(true)
            .open(&self.0)
            .context("Не удалось очистить журнал")?;
        Ok(())
    }

    fn append(&self, message: &str, level: &str) -> std::io::Result<()> {
        if fs::metadata(&self.0).is_ok_and(|file| file.len() >= MAX_BYTES) {
            fs::rename(&self.0, self.0.with_extension("log.1"))?;
        }
        let mut file = Self::options().append(true).open(&self.0)?;
        let line = message.replace(['\n', '\r'], " ");
        writeln!(file, "{} {level} {line}", profiles::now())
    }

    fn options() -> OpenOptions {
        let mut options = OpenOptions::new();
        options.create(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
    }
}

#[cfg(not(target_os = "android"))]
pub fn open() -> Result<()> {
    let path = profiles::data_directory()?.join(NAME);
    ensure!(path.is_file(), "Журнал появится после запуска Forby");
    #[cfg(windows)]
    let mut command = Command::new("notepad.exe");
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("/usr/bin/open");
        command.arg("-t");
        command
    };
    #[cfg(target_os = "linux")]
    let mut command = Command::new("xdg-open");
    let mut viewer = command
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Не удалось открыть журнал")?;
    std::thread::spawn(move || {
        let _ = viewer.wait();
    });
    Ok(())
}
