use anyhow::{Context, Result};

// Keep older login entries using --autostart inert until the user opts in.
pub(crate) const ARG: &str = "--connect-on-login";

pub(crate) fn enabled() -> Result<bool> {
    native::enabled().context("Не удалось проверить автозапуск Forby")
}

pub(crate) fn set(enabled: bool) -> Result<()> {
    native::set(enabled).context("Не удалось изменить настройку автозапуска Forby")
}

#[cfg(windows)]
mod native {
    use std::{io, mem::size_of_val, ptr::null_mut};

    use anyhow::{Result, ensure};
    use windows_sys::{
        Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
            System::Registry::{
                HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
                RegSetKeyValueW,
            },
        },
        core::PCWSTR,
        w,
    };

    use super::ARG;

    const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
    const NAME: PCWSTR = w!("NetHelper");
    // Login entry written by releases before the system-facing rename.
    const LEGACY_NAME: PCWSTR = w!("Forby");

    fn command() -> Result<Vec<u16>> {
        let exe = std::env::current_exe()?;
        let command = format!(r#""{}" {ARG}"#, exe.display());
        let value: Vec<_> = command.encode_utf16().chain([0]).collect();
        ensure!(value.len() <= 260, "Слишком длинный путь к Forby");
        Ok(value)
    }

    fn value(name: PCWSTR) -> Result<Option<Vec<u16>>> {
        let mut data = [0u16; 260];
        let mut bytes = size_of_val(&data) as u32;
        // RegGetValueW takes the buffer size in bytes and includes the terminating NUL.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN,
                name,
                RRF_RT_REG_SZ,
                null_mut(),
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        match status {
            ERROR_FILE_NOT_FOUND => Ok(None),
            ERROR_SUCCESS => Ok(Some(data[..bytes as usize / 2].to_vec())),
            _ => Err(io::Error::from_raw_os_error(status as i32).into()),
        }
    }

    fn write(enabled: bool) -> Result<()> {
        let status = if enabled {
            let value = command()?;
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    RUN,
                    NAME,
                    REG_SZ,
                    value.as_ptr().cast(),
                    size_of_val(value.as_slice()) as u32,
                )
            }
        } else {
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) }
        };
        if status != ERROR_SUCCESS && (enabled || status != ERROR_FILE_NOT_FOUND) {
            return Err(io::Error::from_raw_os_error(status as i32).into());
        }
        Ok(())
    }

    fn delete(name: PCWSTR) -> Result<()> {
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, name) };
        if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
            return Err(io::Error::from_raw_os_error(status as i32).into());
        }
        Ok(())
    }

    pub(super) fn enabled() -> Result<bool> {
        let expected = command()?;
        if value(NAME)?.is_some_and(|data| data == expected) {
            // Retry a migration that previously left the old value behind.
            let _ = delete(LEGACY_NAME);
            return Ok(true);
        }
        if value(LEGACY_NAME)?.is_some_and(|data| data == expected) {
            // Move the old value to the neutral name; failure leaves login enabled.
            let _ = write(true);
            let _ = delete(LEGACY_NAME);
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn set(enabled: bool) -> Result<()> {
        write(enabled)?;
        // Remove the old value even when login stays enabled.
        delete(LEGACY_NAME)
    }
}

#[cfg(unix)]
mod native {
    use std::{env, fs, io::ErrorKind, path::PathBuf};

    use anyhow::{Context, Result};

    use super::ARG;

    fn path() -> Result<PathBuf> {
        let home = || {
            env::var_os("HOME")
                .map(PathBuf::from)
                .context("Папка пользователя недоступна")
        };
        #[cfg(target_os = "linux")]
        {
            let config = match env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
                Some(dir) if dir.is_absolute() => dir,
                _ => home()?.join(".config"),
            };
            Ok(config.join("autostart/org.forby.client.desktop"))
        }
        #[cfg(target_os = "macos")]
        Ok(home()?.join("Library/LaunchAgents/org.forby.client.plist"))
    }

    fn entry() -> Result<String> {
        let exe = env::current_exe()?;
        let exe = exe.to_str().context("Недопустимый путь к Forby")?;
        #[cfg(target_os = "linux")]
        {
            anyhow::ensure!(!exe.contains(['\n', '\r']), "Недопустимый путь к Forby");
            // Desktop entries unescape backslashes before parsing the quoted Exec argument.
            let exe = exe
                .replace('\\', r"\\\\")
                .replace('"', r#"\\""#)
                .replace('$', r"\\$")
                .replace('`', r"\\`")
                .replace('%', "%%");
            Ok(format!(
                "[Desktop Entry]\nType=Application\nName=Forby\nExec=\"{exe}\" {ARG}\n"
            ))
        }
        #[cfg(target_os = "macos")]
        {
            let exe = exe
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            Ok(format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>org.forby.client</string>
<key>ProgramArguments</key><array><string>{exe}</string><string>{ARG}</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>
"#
            ))
        }
    }

    pub(super) fn enabled() -> Result<bool> {
        match fs::read_to_string(path()?) {
            Ok(data) => Ok(data == entry()?),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn set(enabled: bool) -> Result<()> {
        let path = path()?;
        if enabled {
            fs::create_dir_all(path.parent().unwrap())?;
            let tmp = path.with_extension("tmp");
            fs::write(&tmp, entry()?)?;
            fs::rename(tmp, path)?;
        } else if let Err(error) = fs::remove_file(path)
            && error.kind() != ErrorKind::NotFound
        {
            return Err(error.into());
        }
        Ok(())
    }
}
