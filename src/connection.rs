use std::{
    io::{BufRead, BufReader, Read},
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use serde_json::Value;

use crate::{
    config::{self, Mode},
    platform, profiles,
    statistics::Counts,
};

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
pub use android::{Session, recover};
#[cfg(not(target_os = "android"))]
mod desktop;
mod requests;
use requests::Routes;
#[cfg(not(target_os = "android"))]
mod traffic;
#[cfg(windows)]
pub(crate) use desktop::run_service_helper;
#[cfg(not(target_os = "android"))]
pub use desktop::{Session, recover, run_helper};
#[cfg(not(target_os = "android"))]
pub(crate) use traffic::Meter;

const STARTUP: Duration = Duration::from_secs(12);
const POLL: Duration = Duration::from_millis(200);

struct Core {
    child: Child,
    mode: Mode,
    _guard: platform::ChildGuard,
    output: XrayOutput,
}

impl Core {
    #[cfg(not(target_os = "android"))]
    fn start(
        profile: &Value,
        mode: Mode,
        meter: Option<&Meter>,
        mut command: Command,
    ) -> Result<Self> {
        let mut config = config::build(profile, mode)?;
        if let Some(meter) = meter {
            meter.configure(&mut config)?;
        }
        Self::start_session(config, mode, &mut command)
    }

    fn start_session(mut config: Value, mode: Mode, command: &mut Command) -> Result<Self> {
        let routes = Routes::configure(&mut config)?;
        Self::start_config(&config, mode, command, Some(routes))
    }

    fn start_config(
        config: &Value,
        mode: Mode,
        command: &mut Command,
        routes: Option<Routes>,
    ) -> Result<Self> {
        let mut child = command
            .spawn()
            .context("Не удалось запустить комплектный Xray-core")?;
        let guard = match platform::ChildGuard::new(&child) {
            Ok(guard) => guard,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        let (ready, receiver) = mpsc::sync_channel(1);
        let output = XrayOutput::capture(&mut child, Some(ready), routes);
        let mut core = Self {
            child,
            mode,
            _guard: guard,
            output,
        };
        let mut stdin = core.child.stdin.take().context("Ввод Xray недоступен")?;
        let write = serde_json::to_writer(&mut stdin, config);
        drop(stdin);
        if write.is_err() {
            return Err(core.start_error("Xray закрыл ввод при запуске"));
        }
        match receiver.recv_timeout(STARTUP) {
            Ok(()) => Ok(core),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(core.start_error("Xray не запустился"))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                Err(core.start_error("Xray не подтвердил запуск вовремя"))
            }
        }
    }

    fn start_error(&mut self, message: &str) -> anyhow::Error {
        self.stop();
        self.output.drain();
        xray_error(message, &self.output, self.child.try_wait().ok().flatten())
    }

    fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn take_requests(&self) -> Counts {
        std::mem::take(&mut *self.output.requests.lock().unwrap())
    }

    #[cfg(not(target_os = "android"))]
    fn connections(&self) -> Result<usize> {
        platform::established_connections(Some(self.child.id()))
    }

    fn finish(&mut self, counts: &mut Counts) -> Result<()> {
        let failed = !self.running();
        self.stop();
        self.output.drain();
        counts.add(self.take_requests());
        if failed {
            return Err(xray_error(
                "Xray завершился",
                &self.output,
                self.child.try_wait().ok().flatten(),
            ));
        }
        Ok(())
    }

    fn stop(&mut self) {
        if !self.running() {
            return;
        }
        if platform::graceful_stop(&self.child, self.mode) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if !self.running() {
                    return;
                }
                thread::sleep(POLL);
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn latency(profile: &Value, assets: Option<&Path>) -> Result<u64> {
    let reservation = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = reservation.local_addr()?.port();
    let config = config::for_latency(profile, port)?;
    let mut command = xray_command(Some(Mode::Proxy), assets)?;
    let proxy = ureq::Proxy::new(&format!("http://127.0.0.1:{port}"))?;
    let agent = ureq::Agent::config_builder()
        .proxy(Some(proxy))
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .new_agent();
    drop(reservation);
    let _core = Core::start_config(&config, Mode::Proxy, &mut command, None)?;
    https_latency(&agent)
}

fn https_latency(agent: &ureq::Agent) -> Result<u64> {
    for url in [
        "https://www.google.com/generate_204",
        "https://cp.cloudflare.com/generate_204",
    ] {
        let start = Instant::now();
        if agent
            .get(url)
            .call()
            .is_ok_and(|response| response.status() == 204)
        {
            return Ok(start.elapsed().as_millis() as u64);
        }
    }
    anyhow::bail!("Профиль не получил ответ от серверов проверки задержки")
}

pub fn validate_profile(profile: &profiles::Profile, assets: Option<&Path>) -> Result<()> {
    validate_mode(&profile.config, Mode::Proxy, assets)?;
    #[cfg(not(target_os = "android"))]
    validate_mode(&profile.config, Mode::TunProxy, assets)
        .context("Проверка конфигурации TUN+Прокси")?;
    #[cfg(target_os = "android")]
    validate_mode(&profile.config, Mode::Tun, assets)
        .context("Проверка конфигурации Android TUN")?;
    Ok(())
}

fn validate_mode(profile: &Value, mode: Mode, assets: Option<&Path>) -> Result<()> {
    let config = config::build(profile, mode)?;
    let mut child = xray_command(None, assets)?
        .spawn()
        .context("Не удалось запустить проверку конфигурации Xray")?;
    let mut output = XrayOutput::capture(&mut child, None, None);
    let write = child
        .stdin
        .take()
        .context("Ввод Xray недоступен")
        .and_then(|stdin| {
            serde_json::to_writer(stdin, &config).context("Xray отклонил конфигурацию")
        });
    let deadline = Instant::now() + STARTUP;
    let (message, status) = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() && write.is_ok() => return Ok(()),
            Ok(Some(status)) => break ("Xray отклонил конфигурацию", Some(status)),
            Ok(None) if write.is_ok() && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(25))
            }
            result => {
                let _ = child.kill();
                let status = child.wait().ok();
                let message = if write.is_err() {
                    "Xray закрыл ввод при проверке"
                } else if result.is_err() {
                    "Не удалось получить результат проверки Xray"
                } else {
                    "Проверка конфигурации Xray заняла слишком много времени"
                };
                break (message, status);
            }
        }
    };
    output.drain();
    Err(xray_error(message, &output, status))
}

struct XrayOutput {
    reason: Arc<Mutex<Option<String>>>,
    requests: Arc<Mutex<Counts>>,
    readers: Vec<thread::JoinHandle<()>>,
}

impl XrayOutput {
    fn capture(
        child: &mut Child,
        ready: Option<mpsc::SyncSender<()>>,
        routes: Option<Routes>,
    ) -> Self {
        let reason = Arc::new(Mutex::new(None));
        let requests = Arc::new(Mutex::new(Counts::default()));
        let mut readers = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            readers.push(read_xray(
                stdout,
                ready,
                Arc::clone(&reason),
                routes.map(|map| (map, requests.clone())),
            ));
        }
        if let Some(stderr) = child.stderr.take() {
            readers.push(read_xray(stderr, None, Arc::clone(&reason), None));
        }
        Self {
            reason,
            requests,
            readers,
        }
    }

    fn drain(&mut self) {
        for reader in self.readers.drain(..) {
            let _ = reader.join();
        }
    }
}

fn read_xray(
    pipe: impl Read + Send + 'static,
    mut ready: Option<mpsc::SyncSender<()>>,
    reason: Arc<Mutex<Option<String>>>,
    routes: Option<(Routes, Arc<Mutex<Counts>>)>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        // Keep draining even when an access record contains non-UTF-8 bytes.
        for bytes in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
            let Ok(line) = std::str::from_utf8(&bytes) else {
                continue;
            };
            let line = line.trim_end();
            if let Some((routes, counts)) = &routes
                && line.contains(" accepted ")
            {
                if let Some(request) = routes.request(line) {
                    counts.lock().unwrap().add(request);
                }
                continue;
            }
            if line.contains(" core: Xray ")
                && line.trim_end().ends_with(" started")
                && let Some(sender) = ready.take()
            {
                let _ = sender.send(());
            }
            if let Some(detail) = xray_reason(line)
                && let Ok(mut reason) = reason.lock()
            {
                *reason = Some(detail);
            }
        }
    })
}

fn xray_error(
    message: &str,
    output: &XrayOutput,
    status: Option<std::process::ExitStatus>,
) -> anyhow::Error {
    let reason = output.reason.lock().ok().and_then(|value| value.clone());
    let code = status.and_then(|status| status.code());
    match (reason, code) {
        (Some(reason), Some(code)) => anyhow::anyhow!("{message} (код {code}). {reason}"),
        (Some(reason), None) => anyhow::anyhow!("{message}. {reason}"),
        (None, Some(code)) => anyhow::anyhow!("{message} (код {code})"),
        (None, None) => anyhow::anyhow!("{message}"),
    }
}

fn xray_reason(line: &str) -> Option<String> {
    // Keep diagnostic categories and short geodata tags from Xray's fixed error format.
    let line = line.to_ascii_lowercase();
    if !line.contains("failed to start:") && !line.contains("panic:") {
        return None;
    }
    if let Some((_, failure)) = line.rsplit_once("failed to check code ") {
        for file in ["geosite.dat", "geoip.dat"] {
            if let Some((tag, _)) = failure.split_once(&format!(" from {file}"))
                && (1..=64).contains(&tag.len())
                && tag
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            {
                return Some(format!("В {file} нет категории {tag}"));
            }
        }
    }
    const REASONS: &[(&str, &str)] = &[
        (
            "from geosite.dat",
            "В geosite.dat нет списка доменов, который требует профиль",
        ),
        (
            "from geoip.dat",
            "В geoip.dat нет списка адресов, который требует профиль",
        ),
        ("geosite.dat", "Xray не смог загрузить geosite.dat"),
        ("geoip.dat", "Xray не смог загрузить geoip.dat"),
        ("wintun.dll", "Xray не смог загрузить wintun.dll"),
        (
            "only one usage of each socket address",
            "Локальный порт уже занят",
        ),
        ("address already in use", "Локальный порт уже занят"),
        (
            "bad file descriptor",
            "Xray не получил дескриптор VPN-интерфейса",
        ),
        (
            "fail to get system interface information",
            "Xray не смог получить список сетевых интерфейсов для имени TUN",
        ),
        ("access is denied", "Система отказала Xray в доступе"),
        ("permission denied", "Система отказала Xray в доступе"),
        ("operation not permitted", "Система отказала Xray в доступе"),
        (
            "failed to build routing configuration",
            "Ошибка в правилах маршрутизации профиля",
        ),
        ("failed to build dns", "Ошибка в настройках DNS профиля"),
        (
            "failed to parse ip",
            "Xray отклонил адрес в настройках профиля",
        ),
        ("reality", "Ошибка в настройках REALITY профиля"),
        ("xhttp", "Ошибка в настройках XHTTP профиля"),
        (
            "failed to build outbound",
            "Ошибка в настройках исходящего подключения профиля",
        ),
        (
            "failed to create server",
            "Xray не смог создать подключение из настроек профиля",
        ),
        (
            "failed to load config",
            "Xray не смог разобрать конфигурацию профиля",
        ),
    ];
    REASONS
        .iter()
        .find_map(|(pattern, message)| line.contains(pattern).then(|| (*message).to_owned()))
}

fn xray_command(session_mode: Option<Mode>, assets: Option<&Path>) -> Result<Command> {
    let (binary, bundled) = xray_paths()?;
    let mut command = Command::new(binary);
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("XRAY_")
        {
            command.env_remove(key);
        }
    }
    command
        .args(["run", "-format", "json", "-c", "stdin:"])
        .current_dir(&bundled)
        .env("XRAY_LOCATION_ASSET", assets.unwrap_or(&bundled))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if session_mode.is_none() {
        command.arg("-test");
    }
    platform::configure_command(&mut command, session_mode);
    Ok(command)
}

#[cfg(not(target_os = "android"))]
fn xray_paths() -> Result<(PathBuf, PathBuf)> {
    let current = std::env::current_exe()?;
    let app = current.parent().context("Папка приложения недоступна")?;
    let bundled = app.join("xray");
    let resources = app.join("../Resources/xray");
    let name = if cfg!(windows) { "xray.exe" } else { "xray" };
    let mut directories = vec![bundled, resources];
    if cfg!(debug_assertions) {
        directories.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("xray"));
    }
    for assets in directories {
        let binary = assets.join(name);
        if binary.is_file() {
            return Ok((binary, assets));
        }
    }
    anyhow::bail!("Xray-core не найден. Запустите Forby из полного комплекта")
}

#[cfg(target_os = "android")]
use platform::xray_paths;

pub fn bundled_assets() -> Result<PathBuf> {
    xray_paths().map(|(_, directory)| directory)
}
