use std::{path::Path, process::Command};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::config::{HTTP_PORT, TUN_DNS};

use super::DeviceInfo;

pub(crate) fn device_info() -> DeviceInfo {
    let read = |command: &str, args: &[&str]| {
        let output = Command::new(command).args(args).output().ok()?;
        if !output.status.success() {
            return None;
        }
        String::from_utf8(output.stdout).ok()
    };
    DeviceInfo {
        os: "macOS",
        version: read("/usr/bin/sw_vers", &["-productVersion"]),
        model: read("/usr/sbin/sysctl", &["-n", "hw.model"]),
    }
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct WebProxy {
    enabled: bool,
    server: String,
    port: u16,
    authenticated: bool,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
pub struct ProxySettings {
    service: String,
    web: WebProxy,
    secure: WebProxy,
    pac: bool,
    discover: bool,
}

impl ProxySettings {
    pub fn current() -> Result<Self> {
        Self::for_service(active_service()?)
    }

    fn for_service(service: String) -> Result<Self> {
        Ok(Self {
            web: read_proxy("-getwebproxy", &service)?,
            secure: read_proxy("-getsecurewebproxy", &service)?,
            pac: line(&network(&["-getautoproxyurl", &service])?, "Enabled") == "Yes",
            discover: line(
                &network(&["-getproxyautodiscovery", &service])?,
                "Auto Proxy Discovery",
            ) == "On",
            service,
        })
    }

    pub fn enabled(&self) -> Self {
        let proxy = || WebProxy {
            enabled: true,
            server: "127.0.0.1".into(),
            port: HTTP_PORT,
            authenticated: false,
        };
        Self {
            service: self.service.clone(),
            web: proxy(),
            secure: proxy(),
            pac: false,
            discover: false,
        }
    }

    pub fn apply(&self) -> Result<()> {
        let service = &self.service;
        apply_web(service, "web", &self.web)?;
        apply_web(service, "secureweb", &self.secure)?;
        network(&["-setautoproxystate", service, on(self.pac)])?;
        network(&["-setproxyautodiscovery", service, on(self.discover)])?;
        Ok(())
    }

    pub fn restore(&self, applied: &Self) -> Result<()> {
        let current = Self::for_service(self.service.clone())?;
        if current == *applied {
            self.apply()?;
        }
        Ok(())
    }

    pub fn can_replace(&self) -> Result<()> {
        ensure!(
            !self.web.authenticated && !self.secure.authenticated,
            "Для этой сети задан прокси с паролем. Выберите режим TUN"
        );
        Ok(())
    }
}

fn read_proxy(command: &str, service: &str) -> Result<WebProxy> {
    let output = network(&[command, service])?;
    Ok(WebProxy {
        enabled: line(&output, "Enabled") == "Yes",
        server: line(&output, "Server").to_owned(),
        port: line(&output, "Port").parse().unwrap_or_default(),
        authenticated: line(&output, "Authenticated Proxy Enabled") == "1",
    })
}

fn apply_web(service: &str, kind: &str, setting: &WebProxy) -> Result<()> {
    network(&[
        &format!("-set{kind}proxy"),
        service,
        &setting.server,
        &setting.port.to_string(),
        "off",
    ])?;
    network(&[
        &format!("-set{kind}proxystate"),
        service,
        on(setting.enabled),
    ])?;
    Ok(())
}

fn on(active: bool) -> &'static str {
    if active { "on" } else { "off" }
}

pub struct DnsGuard {
    service: String,
    servers: Vec<String>,
}

impl DnsGuard {
    pub fn enable() -> Result<Self> {
        let service = active_service()?;
        let servers = dns_servers(&service)?;
        network(&["-setdnsservers", &service, TUN_DNS])?;
        Ok(Self { service, servers })
    }
}

impl Drop for DnsGuard {
    fn drop(&mut self) {
        if dns_servers(&self.service).is_ok_and(|servers| servers == [TUN_DNS]) {
            let mut args = vec!["-setdnsservers", &self.service];
            if self.servers.is_empty() {
                args.push("Empty");
            } else {
                args.extend(self.servers.iter().map(String::as_str));
            }
            let _ = network(&args);
        }
    }
}

fn dns_servers(service: &str) -> Result<Vec<String>> {
    Ok(network(&["-getdnsservers", service])?
        .lines()
        .map(str::trim)
        .filter(|value| value.parse::<std::net::IpAddr>().is_ok())
        .map(str::to_owned)
        .collect())
}

fn active_service() -> Result<String> {
    let output = Command::new("/sbin/route")
        .args(["-n", "get", "default"])
        .output()?;
    let route = String::from_utf8_lossy(&output.stdout);
    let interface = line(&route, "interface");
    ensure!(
        !interface.is_empty(),
        "Не найдено активное подключение macOS"
    );
    let services = network(&["-listnetworkserviceorder"])?;
    let mut name = None;
    for row in services.lines() {
        if row.ends_with(&format!("Device: {interface})"))
            && let Some(name) = name
        {
            return Ok(name);
        }
        if let Some((number, service)) = row.strip_prefix('(').and_then(|row| row.split_once(") "))
            && number.parse::<u32>().is_ok()
        {
            name = Some(service.to_owned());
        }
    }
    anyhow::bail!("Не найдена активная сетевая служба macOS")
}

fn line<'a>(output: &'a str, key: &str) -> &'a str {
    output
        .lines()
        .filter_map(|line| line.trim().split_once(':'))
        .find_map(|(name, value)| (name == key).then(|| value.trim()))
        .unwrap_or_default()
}

fn network(args: &[&str]) -> Result<String> {
    let output = Command::new("/usr/sbin/networksetup")
        .args(args)
        .env("LC_ALL", "C")
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    ensure!(
        output.status.success() && !text.contains("** Error"),
        "Не удалось изменить или прочитать сетевые настройки macOS"
    );
    Ok(text.into_owned())
}

pub fn elevation_command(exe: &Path, port: &str, token: &str, mode: &str) -> Result<Command> {
    let quote_shell = |word: &str| format!("'{}'", word.replace('\'', "'\\''"));
    let path = exe.to_str().context("Не удалось прочитать путь к Forby")?;
    let shell = [path, "--network-helper", port, token, mode]
        .map(quote_shell)
        .join(" ");
    let script = format!(
        "do shell script \"{}\" with administrator privileges",
        shell.replace('\\', "\\\\").replace('"', "\\\"")
    );
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-e", &script]);
    Ok(command)
}
