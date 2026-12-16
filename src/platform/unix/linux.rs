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

const XRAY_BINARY: &str = "xray";

/// Counts established TCP sockets of Xray that reach a non-loopback peer.
///
/// `pid` narrows the scan to one process. Without it, `/proc` is searched by
/// executable name. Sockets are matched through the inode links of the process.
pub(crate) fn established_connections(pid: Option<u32>) -> Result<usize> {
    let pids: Vec<u32> = match pid {
        Some(pid) => vec![pid],
        None => fs::read_dir("/proc")
            .context("Не удалось открыть список процессов")?
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().to_string_lossy().parse().ok())
            .filter(|pid| {
                fs::read_link(format!("/proc/{pid}/exe"))
                    .ok()
                    .and_then(|exe| {
                        exe.file_name()
                            .and_then(|name| name.to_str())
                            .map(str::to_owned)
                    })
                    .is_some_and(|name| name == XRAY_BINARY)
            })
            .collect(),
    };
    let mut inodes = std::collections::HashSet::new();
    for pid in pids {
        let fds = match fs::read_dir(format!("/proc/{pid}/fd")) {
            Ok(fds) => fds,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => anyhow::bail!("Нет доступа к сокетам Xray"),
        };
        for fd in fds.flatten() {
            let Ok(target) = fs::read_link(fd.path()) else {
                continue;
            };
            if let Some(inode) = socket_inode(&target) {
                inodes.insert(inode);
            }
        }
    }
    if inodes.is_empty() {
        return Ok(0);
    }
    let mut total = 0;
    for (path, ipv6) in [("/proc/net/tcp", false), ("/proc/net/tcp6", true)] {
        let Ok(content) = fs::read_to_string(path) else {
            continue;
        };
        total += count_established(&content, &inodes, ipv6);
    }
    Ok(total)
}

fn socket_inode(target: &Path) -> Option<u64> {
    target
        .to_str()?
        .strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

fn count_established(content: &str, inodes: &std::collections::HashSet<u64>, ipv6: bool) -> usize {
    content
        .lines()
        .filter(|line| {
            let mut fields = line.split_whitespace();
            let (Some(_slot), Some(_local), Some(remote), Some(state)) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                return false;
            };
            state == "01"
                && fields
                    .nth(5)
                    .and_then(|inode| inode.parse::<u64>().ok())
                    .is_some_and(|inode| inodes.contains(&inode))
                && !remote_loopback(remote, ipv6)
        })
        .count()
}

fn remote_loopback(remote: &str, ipv6: bool) -> bool {
    let Some((address, _port)) = remote.split_once(':') else {
        return true;
    };
    if !ipv6 {
        return u32::from_str_radix(address, 16).is_ok_and(|value| value.to_le_bytes()[0] == 127);
    }
    let mut bytes = [0u8; 16];
    for (group, chunk) in bytes.chunks_exact_mut(4).zip(address.as_bytes().chunks(8)) {
        let Ok(chunk) = std::str::from_utf8(chunk) else {
            return true;
        };
        let Ok(word) = u32::from_str_radix(chunk, 16) else {
            return true;
        };
        group.copy_from_slice(&word.to_le_bytes());
    }
    bytes[..15].iter().all(|&byte| byte == 0) && bytes[15] == 1
        || (bytes[..10].iter().all(|&byte| byte == 0)
            && bytes[10] == 0xff
            && bytes[11] == 0xff
            && bytes[12] == 127)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_matching_established_external_sockets() {
        let inodes = std::collections::HashSet::from([101, 102, 103, 104]);
        let content = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:9999 0100007F:9998 01 00000000:00000000 00:00000000 00000000  1000        0 101 1
   1: 0100007F:9997 08080808:01BB 01 00000000:00000000 00:00000000 00000000  1000        2 102 1
   2: 0100007F:9996 08080808:01BB 06 00000000:00000000 00:00000000 00000000  1000        0 103 1
   3: 0100007F:9995 0A000001:01BB 01 00000000:00000000 00:00000000 00000000  1000        0 999 1
";
        assert_eq!(count_established(content, &inodes, false), 1);
    }

    #[test]
    fn detects_loopback_remotes_in_both_families() {
        // /proc prints each 32-bit group as a native-endian word.
        let encoded = |bytes: [u8; 16]| -> String {
            bytes
                .chunks_exact(4)
                .map(|chunk| format!("{:08X}", u32::from_le_bytes(chunk.try_into().unwrap())))
                .collect()
        };
        assert!(remote_loopback("0100007F:0050", false));
        assert!(!remote_loopback("08080808:01BB", false));
        let mut loopback = [0u8; 16];
        loopback[15] = 1;
        assert!(remote_loopback(
            &format!("{}:0050", encoded(loopback)),
            true
        ));
        let mut mapped = [0u8; 16];
        mapped[10] = 0xff;
        mapped[11] = 0xff;
        mapped[12] = 127;
        mapped[15] = 1;
        assert!(remote_loopback(&format!("{}:0050", encoded(mapped)), true));
        let mut public = [0u8; 16];
        public[0] = 0x20;
        public[1] = 0x01;
        assert!(!remote_loopback(&format!("{}:01BB", encoded(public)), true));
    }
}
