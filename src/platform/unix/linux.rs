use std::{fs, path::Path, process::Command};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::config::HTTP_PORT;

use super::DeviceInfo;

pub(crate) fn device_info() -> DeviceInfo {
    let model = [
        "/sys/class/dmi/id/product_name",
        "/sys/firmware/devicetree/base/model",
    ]
    .into_iter()
    .filter_map(|path| fs::read_to_string(path).ok())
    .map(|model| model.trim_end_matches('\0').trim().to_owned())
    .find(|model| !model.is_empty());
    DeviceInfo {
        os: "Linux",
        version: fs::read_to_string("/proc/sys/kernel/osrelease").ok(),
        model,
    }
}

const KEYS: [(&str, &str); 6] = [
    ("org.gnome.system.proxy.http", "host"),
    ("org.gnome.system.proxy.http", "port"),
    ("org.gnome.system.proxy.https", "host"),
    ("org.gnome.system.proxy.https", "port"),
    ("org.gnome.system.proxy", "use-same-proxy"),
    ("org.gnome.system.proxy", "mode"),
];

#[derive(Deserialize, Serialize, PartialEq, Eq)]
pub struct ProxySettings([String; KEYS.len()]);

impl ProxySettings {
    pub fn current() -> Result<Self> {
        let mut values = std::array::from_fn(|_| String::new());
        for ((schema, key), value) in KEYS.into_iter().zip(&mut values) {
            let output = Command::new("gsettings")
                .args(["get", schema, key])
                .output()
                .context("Для системного прокси GNOME нужен gsettings")?;
            ensure!(
                output.status.success(),
                "Не удалось прочитать системный прокси GNOME"
            );
            *value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        }
        Ok(Self(values))
    }

    pub fn enabled(&self) -> Self {
        Self([
            "'127.0.0.1'".into(),
            HTTP_PORT.to_string(),
            "'127.0.0.1'".into(),
            HTTP_PORT.to_string(),
            "false".into(),
            "'manual'".into(),
        ])
    }

    pub fn apply(&self) -> Result<()> {
        for ((schema, key), value) in KEYS.into_iter().zip(&self.0) {
            set(schema, key, value)?;
        }
        Ok(())
    }

    pub fn restore(&self, applied: &Self) -> Result<()> {
        let current = Self::current()?;
        for (index, (schema, key)) in KEYS.into_iter().enumerate() {
            if current.0[index] == applied.0[index] && current.0[index] != self.0[index] {
                set(schema, key, &self.0[index])?;
            }
        }
        Ok(())
    }
}

fn set(schema: &str, key: &str, value: &str) -> Result<()> {
    let output = Command::new("gsettings")
        .args(["set", schema, key, value])
        .output()?;
    ensure!(
        output.status.success(),
        "Не удалось изменить системный прокси GNOME"
    );
    Ok(())
}

pub fn system_proxy_supported() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .any(|desktop| desktop.eq_ignore_ascii_case("GNOME"))
}

pub fn elevation_command(exe: &Path, port: &str, token: &str, mode: &str) -> Result<Command> {
    let mut command = Command::new("pkexec");
    command
        .arg(exe)
        .args(["--network-helper", port, token, mode]);
    Ok(command)
}
