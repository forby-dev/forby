use std::{
    fs, io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    ptr::null,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use async_channel::Sender;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    System::Threading::{
        CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject,
    },
    UI::WindowsAndMessaging::AllowSetForegroundWindow,
};

use super::Action;
use crate::profiles::{self, Store};

const ENDPOINT_FILE: &str = "window-activation.json";

#[derive(Deserialize, Serialize)]
struct Endpoint {
    pid: u32,
    token: String,
}

impl Endpoint {
    fn event_name(&self) -> Vec<u16> {
        format!("Local\\Forby.Activate.{}", self.token)
            .encode_utf16()
            .chain([0])
            .collect()
    }

    fn signal(&self) -> Result<()> {
        ensure!(
            self.pid > 0
                && self.pid != u32::MAX
                && self.token.len() == 48
                && self.token.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "Некорректные данные запуска Forby"
        );
        let name = self.event_name();
        let event = event_handle(unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) })?;
        unsafe {
            AllowSetForegroundWindow(self.pid);
            if SetEvent(event.as_raw_handle()) == 0 {
                return Err(io::Error::last_os_error().into());
            }
        }
        Ok(())
    }
}

pub(super) fn open(events: Sender<Action>) -> Result<Option<Store>> {
    let directory = profiles::data_directory()?;
    let path = directory.join(ENDPOINT_FILE);
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match Store::open_in(directory.clone()) {
            Ok(store) => {
                listen(&path, events).context("Не удалось настроить открытие окна Forby")?;
                return Ok(Some(store));
            }
            Err(error)
                if matches!(
                    error.downcast_ref::<fs::TryLockError>(),
                    Some(fs::TryLockError::WouldBlock)
                ) =>
            {
                let activation = activate(&path);
                if activation.is_ok() || Instant::now() >= deadline {
                    return activation
                        .context("Не удалось открыть окно запущенного Forby")
                        .map(|()| None);
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(error),
        }
    }
}

fn activate(path: &Path) -> Result<()> {
    let endpoint: Endpoint = serde_json::from_slice(&fs::read(path)?)?;
    endpoint.signal()
}

fn listen(path: &Path, events: Sender<Action>) -> Result<()> {
    let endpoint = Endpoint {
        pid: std::process::id(),
        token: profiles::random_token()?,
    };
    let name = endpoint.event_name();
    let event = event_handle(unsafe { CreateEventW(null(), 0, 0, name.as_ptr()) })?;
    profiles::write_json(path, &endpoint)?;
    thread::Builder::new()
        .name("Forby window activation".into())
        .spawn(move || {
            while unsafe { WaitForSingleObject(event.as_raw_handle(), INFINITE) } == WAIT_OBJECT_0 {
                if events.try_send(Action::Show).is_err() {
                    break;
                }
            }
        })?;
    Ok(())
}

fn event_handle(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // Both Win32 event APIs return a new owned handle on success.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}
