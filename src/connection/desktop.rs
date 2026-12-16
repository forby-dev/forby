use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    config::{self, Mode},
    geodata, platform, profiles,
    statistics::Counts,
};

use super::{Core, Meter, POLL, STARTUP, xray_command};

const HELP_TIMEOUT: Duration = Duration::from_secs(80);
const TOKEN_LENGTH: usize = 48;
const MAX_REPLY: u64 = 8192;

#[derive(Deserialize, Serialize)]
struct Backup {
    original: platform::ProxySettings,
    applied: platform::ProxySettings,
}

struct ProxyGuard {
    backup: Backup,
    journal: Option<PathBuf>,
    restored: bool,
}

impl ProxyGuard {
    fn enable(journal: Option<PathBuf>) -> Result<Self> {
        let original = platform::ProxySettings::current()?;
        #[cfg(target_os = "macos")]
        original.can_replace()?;
        let applied = original.enabled();
        let backup = Backup { original, applied };
        if let Some(path) = &journal {
            profiles::write_json(path, &backup)
                .context("Не удалось записать настройки для восстановления прокси")?;
        }
        let mut guard = Self {
            backup,
            journal,
            restored: false,
        };
        if let Err(error) = guard.backup.applied.apply() {
            guard
                .backup
                .original
                .apply()
                .context("Не удалось восстановить исходный системный прокси")?;
            guard.clear_journal()?;
            return Err(error);
        }
        Ok(guard)
    }

    fn restore(&mut self) -> Result<()> {
        if !self.restored {
            self.backup.original.restore(&self.backup.applied)?;
            self.clear_journal()?;
        }
        Ok(())
    }

    fn clear_journal(&mut self) -> Result<()> {
        if let Some(path) = &self.journal {
            fs::remove_file(path).context("Не удалось очистить журнал системного прокси")?;
        }
        self.restored = true;
        Ok(())
    }
}

impl Drop for ProxyGuard {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

pub fn recover(directory: &Path) -> Result<()> {
    let path = journal_path(directory);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).context("Не удалось прочитать журнал системного прокси"),
    };
    let backup: Backup =
        serde_json::from_slice(&bytes).context("Журнал системного прокси повреждён")?;
    backup
        .original
        .restore(&backup.applied)
        .context("Не удалось восстановить системный прокси после сбоя")?;
    fs::remove_file(path).context("Не удалось очистить журнал системного прокси")?;
    Ok(())
}

fn journal_path(directory: &Path) -> PathBuf {
    directory.join("proxy-restore.json")
}

pub struct Session {
    inner: Running,
    pub(crate) meter: Option<Meter>,
    proxy: Option<Box<ProxyGuard>>,
    pub(crate) tcp_route: Option<platform::TcpRoute>,
}

enum Running {
    Local(Core),
    Elevated(Helper),
}

struct Helper {
    stream: BufReader<TcpStream>,
    statistics: bool,
}

impl Helper {
    fn ready(mut stream: BufReader<TcpStream>) -> Result<Self> {
        // Legacy services reply with Ok and treat any additional byte as a stop.
        let statistics = match read_reply(&mut stream)? {
            Reply::Ok(()) => false,
            Reply::Requests(_) => true,
            Reply::Err(message) => return Err(anyhow::Error::msg(message)),
            Reply::Connections(_) => bail!("Некорректный ответ сетевого процесса"),
        };
        stream
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.get_ref().set_nonblocking(true)?;
        Ok(Self { stream, statistics })
    }

    fn running(&self) -> bool {
        self.stream.buffer().is_empty()
            && matches!(self.stream.get_ref().peek(&mut [0]), Err(error) if error.kind() == io::ErrorKind::WouldBlock)
    }

    fn collect(&mut self, counts: &mut Counts) -> Result<bool> {
        if !self.statistics {
            return Ok(false);
        }
        match self.request(b"?")? {
            Reply::Requests(requests) => counts.add(requests),
            Reply::Err(message) => return Err(anyhow::Error::msg(message)),
            _ => bail!("Нет статистики сетевого процесса"),
        }
        Ok(true)
    }

    // Only helpers bundled with this build hear `c`: legacy ones stop on it.
    #[cfg(not(windows))]
    fn connections(&mut self) -> Result<usize> {
        match self.request(b"c")? {
            Reply::Connections(Some(count)) => Ok(count),
            Reply::Err(message) => Err(anyhow::Error::msg(message)),
            _ => bail!("Сетевой процесс не сообщает число соединений"),
        }
    }

    fn request(&mut self, command: &[u8]) -> Result<Reply> {
        let stream = &mut self.stream;
        stream.get_ref().set_nonblocking(false)?;
        let reply = stream
            .get_mut()
            .write_all(command)
            .map_err(anyhow::Error::from)
            .and_then(|_| read_reply(stream));
        stream.get_ref().set_nonblocking(true)?;
        reply
    }

    fn stop(mut self, counts: &mut Counts) -> Result<()> {
        let socket = self.stream.get_ref();
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(Duration::from_secs(10)))?;
        let _ = socket.shutdown(std::net::Shutdown::Write);
        // A final batch precedes the normal stop/error reply, including on a core failure.
        loop {
            match read_reply(&mut self.stream)? {
                Reply::Requests(requests) => counts.add(requests),
                Reply::Ok(()) => return Ok(()),
                Reply::Err(message) => return Err(anyhow::Error::msg(message)),
                Reply::Connections(_) => {}
            }
        }
    }
}

impl Session {
    pub fn start(
        profile: &Value,
        mode: Mode,
        directory: &Path,
        assets: Option<&Path>,
    ) -> Result<Self> {
        recover(directory)?;
        let tcp_route = (mode != Mode::Proxy).then(platform::TcpRoute::before_tun);
        let meter = Meter::new().ok();
        let inner = if platform::elevated_for(mode) {
            Running::Elevated(start_elevated(profile, mode, assets, meter.as_ref())?)
        } else {
            Running::Local(Core::start(
                profile,
                mode,
                meter.as_ref(),
                xray_command(Some(mode), assets)?,
            )?)
        };
        let mut session = Self {
            inner,
            meter,
            proxy: None,
            tcp_route,
        };
        #[cfg(target_os = "linux")]
        let system_proxy = platform::system_proxy_supported();
        #[cfg(windows)]
        let system_proxy = true;
        #[cfg(target_os = "macos")]
        let system_proxy = false; // The elevated helper manages networksetup.
        if system_proxy && mode.uses_proxy() {
            match ProxyGuard::enable(Some(journal_path(directory))) {
                Ok(proxy) => session.proxy = Some(Box::new(proxy)),
                Err(error) => {
                    session.stop(&mut Counts::default())?;
                    return Err(error);
                }
            }
        }
        Ok(session)
    }

    pub fn running(&mut self) -> bool {
        match &mut self.inner {
            Running::Local(core) => core.running(),
            Running::Elevated(helper) => helper.running(),
        }
    }

    pub fn collect(&mut self, counts: &mut Counts) -> Result<bool> {
        match &mut self.inner {
            Running::Local(core) => {
                counts.add(core.take_requests());
                Ok(true)
            }
            Running::Elevated(helper) => helper.collect(counts),
        }
    }

    pub fn connections(&mut self) -> Result<usize> {
        match &mut self.inner {
            Running::Local(core) => core.connections(),
            // The Windows TUN service runs Xray as its child, so the table is
            // filtered by the executable name instead of a known pid.
            #[cfg(windows)]
            Running::Elevated(_) => crate::platform::established_connections(None),
            #[cfg(not(windows))]
            Running::Elevated(helper) => helper.connections(),
        }
    }

    pub fn stop(mut self, counts: &mut Counts) -> Result<()> {
        let restore = self.proxy.as_mut().map_or(Ok(()), |proxy| proxy.restore());
        let stopped = match self.inner {
            Running::Local(mut core) => core.finish(counts),
            Running::Elevated(helper) => helper.stop(counts),
        };
        restore.and(stopped)
    }
}

fn start_elevated(
    profile: &Value,
    mode: Mode,
    assets: Option<&Path>,
    meter: Option<&Meter>,
) -> Result<Helper> {
    config::validate(profile)?;
    #[cfg(windows)]
    let listener = platform::helper_listener()?;
    #[cfg(not(windows))]
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    let token = profiles::random_token()?;
    #[cfg(windows)]
    let service = platform::start_tun_service(port, &token, mode)?;
    #[cfg(not(windows))]
    let service = false;
    let timeout = if service {
        Duration::from_secs(8)
    } else {
        platform::elevate(port, &token, mode)?;
        HELP_TIMEOUT
    };
    let mut stream = accept_helper(&listener, &token, service, Instant::now() + timeout)?;
    stream.set_read_timeout(Some(STARTUP + Duration::from_secs(8)))?;
    stream.set_write_timeout(Some(geodata::TRANSFER_TIMEOUT))?;
    // Older helpers ignore the optional field when rebuilding the config.
    let mut request = profile.clone();
    request["forbyMeter"] = serde_json::to_value(meter)?;
    request["forbyStatistics"] = Value::Bool(true);
    let body = serde_json::to_vec(&request)?;
    ensure!(
        body.len() <= profiles::MAX_RESPONSE,
        "Профиль слишком большой для TUN"
    );
    stream.write_all(&(body.len() as u32).to_be_bytes())?;
    stream.write_all(&body)?;
    geodata::send(&mut stream, assets)
        .context("Не удалось передать геоданные сетевому процессу")?;
    Helper::ready(BufReader::new(stream))
}

fn accept_helper(
    listener: &TcpListener,
    token: &str,
    service: bool,
    deadline: Instant,
) -> Result<TcpStream> {
    let (helper_proof, client_proof) = if service {
        token.as_bytes().split_at(TOKEN_LENGTH / 2)
    } else {
        (token.as_bytes(), &[][..])
    };
    loop {
        ensure!(
            Instant::now() < deadline,
            if service {
                "Служба TUN не ответила вовремя"
            } else {
                "Запрос прав на изменение сети истёк"
            }
        );
        match listener.accept() {
            Ok((mut stream, _)) => {
                // Winsock inherits nonblocking mode from the listener.
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(POLL))?;
                stream.set_write_timeout(Some(POLL))?;
                let mut hello = [0; TOKEN_LENGTH];
                let hello = &mut hello[..helper_proof.len()];
                if stream.read_exact(hello).is_ok()
                    && hello == helper_proof
                    && stream.write_all(client_proof).is_ok()
                {
                    return Ok(stream);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => thread::sleep(POLL),
            Err(error) => return Err(error.into()),
        }
    }
}

pub fn run_helper(port: u16, token: &str, mode: Mode) -> Result<()> {
    check_helper_token(token)?;
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    stream.set_write_timeout(Some(STARTUP))?;
    stream.write_all(token.as_bytes())?;
    run_connected_helper(stream, mode)
}

#[cfg(windows)]
pub(crate) fn run_service_helper(mut stream: TcpStream, token: &str, mode: Mode) -> Result<()> {
    check_helper_token(token)?;
    authenticate_service(&mut stream, token)?;
    run_connected_helper(stream, mode)
}

#[cfg(windows)]
fn authenticate_service(stream: &mut TcpStream, token: &str) -> Result<()> {
    // The port can be reused after the GUI exits. The service must verify its peer too.
    let (helper_proof, client_proof) = token.as_bytes().split_at(TOKEN_LENGTH / 2);
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(STARTUP))?;
    stream.write_all(helper_proof)?;
    let mut hello = [0; TOKEN_LENGTH / 2];
    stream.read_exact(&mut hello)?;
    ensure!(hello == client_proof, "Некорректный запрос службы TUN");
    Ok(())
}

fn check_helper_token(token: &str) -> Result<()> {
    ensure!(
        token.len() == TOKEN_LENGTH && token.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "Некорректный запрос сетевого процесса"
    );
    Ok(())
}

fn run_connected_helper(mut stream: TcpStream, mode: Mode) -> Result<()> {
    stream.set_read_timeout(Some(geodata::TRANSFER_TIMEOUT))?;
    let result = serve_helper(&mut stream, mode);
    let reply = result.as_ref().map(|_| ()).map_err(ToString::to_string);
    let mut line = serde_json::to_vec(&reply)?;
    line.push(b'\n');
    let _ = stream.write_all(&line);
    result
}

fn serve_helper(stream: &mut TcpStream, mode: Mode) -> Result<()> {
    platform::prepare_helper()?;
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    ensure!(
        length <= profiles::MAX_RESPONSE,
        "Профиль слишком большой для TUN"
    );
    let mut buffer = vec![0; length];
    stream.read_exact(&mut buffer)?;
    let profile: Value =
        serde_json::from_slice(&buffer).context("Не удалось прочитать конфигурацию Xray")?;
    config::validate(&profile)?;
    let assets = geodata::receive(&mut *stream)?;
    #[cfg(target_os = "macos")]
    let mut proxy = mode
        .uses_proxy()
        .then(|| ProxyGuard::enable(None))
        .transpose()?;
    #[cfg(target_os = "macos")]
    let dns = (mode != Mode::Proxy)
        .then(platform::DnsGuard::enable)
        .transpose()?;
    let meter: Option<Meter> = serde_json::from_value(profile["forbyMeter"].clone())?;
    let mut core = Core::start(
        &profile,
        mode,
        meter.as_ref(),
        xray_command(
            Some(mode),
            assets.as_ref().map(|directory| directory.path.as_path()),
        )?,
    )?;
    let statistics = profile["forbyStatistics"] == true;
    if statistics {
        send_requests(stream, Counts::default())?;
    } else {
        // Older clients treat CRLF as an advertisement for memory polling.
        stream.write_all(b"{\"Ok\":null}\n")?;
    }
    stream.set_read_timeout(Some(POLL))?;
    while core.running() {
        let mut command = [0];
        match stream.read(&mut command) {
            Ok(1) if statistics && command == *b"?" => send_requests(stream, core.take_requests())?,
            Ok(1) if command == *b"c" => send_connections(stream, core.connections().ok())?,
            Ok(_) => break,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
    let mut remaining = Counts::default();
    let result = core.finish(&mut remaining);
    if statistics {
        send_requests(stream, remaining)?;
    }
    #[cfg(target_os = "macos")]
    {
        drop(dns);
        proxy.as_mut().map_or(Ok(()), ProxyGuard::restore)?;
    }
    result
}

#[derive(Deserialize, Serialize)]
enum Reply {
    Ok(()),
    Err(String),
    Requests(Counts),
    Connections(Option<usize>),
}

fn send_requests(stream: &mut TcpStream, counts: Counts) -> Result<()> {
    let mut line = serde_json::to_vec(&Reply::Requests(counts))?;
    line.push(b'\n');
    stream.write_all(&line)?;
    Ok(())
}

fn send_connections(stream: &mut TcpStream, count: Option<usize>) -> Result<()> {
    let mut line = serde_json::to_vec(&Reply::Connections(count))?;
    line.push(b'\n');
    stream.write_all(&line)?;
    Ok(())
}

fn read_reply(stream: &mut impl BufRead) -> Result<Reply> {
    let mut line = String::new();
    ensure!(
        stream.take(MAX_REPLY).read_line(&mut line)? != 0,
        "Сетевой процесс завершился без подтверждения"
    );
    ensure!(line.ends_with('\n'), "Неполный ответ сетевого процесса");
    serde_json::from_str(&line).context("Некорректный ответ сетевого процесса")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_batches_survive_live_reset_and_final_shutdown() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let client = TcpStream::connect(listener.local_addr()?)?;
        let (mut child, _) = listener.accept()?;
        child.set_read_timeout(Some(Duration::from_secs(2)))?;
        let task = thread::spawn(move || -> Result<()> {
            send_requests(&mut child, Counts::default())?;
            for proxied in [5, 2, 1] {
                let mut request = [0];
                child.read_exact(&mut request)?;
                assert_eq!(&request, b"?");
                send_requests(
                    &mut child,
                    Counts {
                        proxied,
                        ..Counts::default()
                    },
                )?;
            }
            assert_eq!(child.read(&mut [0])?, 0);
            send_requests(
                &mut child,
                Counts {
                    blocked: 2,
                    direct: 4,
                    proxied: 0,
                },
            )?;
            child.write_all(b"{\"Ok\":null}\n")?;
            Ok(())
        });
        let mut helper = Helper::ready(BufReader::new(client))?;
        let mut counts = Counts::default();
        assert!(helper.running());
        assert!(helper.collect(&mut counts)?);
        assert!(helper.collect(&mut counts)?);
        assert_eq!(counts.proxied, 7);
        counts = Counts::default();
        assert!(helper.running());
        assert!(helper.collect(&mut counts)?);
        helper.stop(&mut counts)?;
        task.join().unwrap()?;
        assert_eq!(
            counts,
            Counts {
                proxied: 1,
                blocked: 2,
                direct: 4
            }
        );
        Ok(())
    }

    #[test]
    fn connections_reply_roundtrips_through_the_helper_channel() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let client = TcpStream::connect(listener.local_addr()?)?;
        let (mut server, _) = listener.accept()?;
        let task = thread::spawn(move || -> Result<()> {
            send_connections(&mut server, Some(12))?;
            send_connections(&mut server, None)
        });
        let mut reader = BufReader::new(client);
        assert!(matches!(
            read_reply(&mut reader)?,
            Reply::Connections(Some(12))
        ));
        assert!(matches!(read_reply(&mut reader)?, Reply::Connections(None)));
        task.join().unwrap()?;
        Ok(())
    }

    #[test]
    fn accepts_legacy_helper_ready_and_preserves_a_buffered_failure() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let client = TcpStream::connect(listener.local_addr()?)?;
        client.set_read_timeout(Some(Duration::from_secs(2)))?;
        let (mut child, _) = listener.accept()?;
        child.write_all(b"{\"Ok\":null}\r\n{\"Err\":\"Xray stopped\"}\n")?;
        child.shutdown(std::net::Shutdown::Write)?;

        let helper = Helper::ready(BufReader::new(client))?;
        let mut session = Session {
            inner: Running::Elevated(helper),
            proxy: None,
            tcp_route: None,
            meter: None,
        };
        assert!(!session.running());
        let mut counts = Counts::default();
        assert!(!session.collect(&mut counts)?);
        assert_eq!(
            session.stop(&mut counts).unwrap_err().to_string(),
            "Xray stopped"
        );
        Ok(())
    }

    #[test]
    fn accepted_helper_socket_waits_for_delayed_reply() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let token = "0123456789abcdef0123456789abcdef0123456789abcdef";
        let helper = thread::spawn(move || -> io::Result<()> {
            let mut socket = TcpStream::connect(address)?;
            socket.set_read_timeout(Some(Duration::from_secs(2)))?;
            socket.write_all(token.as_bytes())?;
            socket.read_exact(&mut [0])?;
            thread::sleep(Duration::from_millis(40));
            socket.write_all(b"{\"Ok\":null}\n")
        });
        let mut socket = accept_helper(
            &listener,
            token,
            false,
            Instant::now() + Duration::from_secs(2),
        )?;
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        socket.write_all(&[1])?;
        assert!(matches!(
            read_reply(&mut BufReader::new(socket))?,
            Reply::Ok(())
        ));
        helper.join().expect("helper thread panicked")?;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn service_and_client_authenticate_over_loopback() -> Result<()> {
        let listener = platform::helper_listener()?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        assert_eq!(address.ip(), Ipv4Addr::LOCALHOST);
        let token = "0123456789abcdef0123456789abcdef0123456789abcdef";
        let helper = thread::spawn(move || -> Result<()> {
            let mut socket = TcpStream::connect(address)?;
            authenticate_service(&mut socket, token)?;
            socket.write_all(b"{\"Ok\":null}\n")?;
            Ok(())
        });
        let socket = accept_helper(
            &listener,
            token,
            true,
            Instant::now() + Duration::from_secs(2),
        )?;
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        assert!(matches!(
            read_reply(&mut BufReader::new(socket))?,
            Reply::Ok(())
        ));
        helper.join().expect("helper thread panicked")?;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn service_rejects_its_own_proof_replayed_by_the_peer() -> Result<()> {
        let listener = platform::helper_listener()?;
        let address = listener.local_addr()?;
        let token = "0123456789abcdef0123456789abcdef0123456789abcdef";
        let helper = thread::spawn(move || -> Result<()> {
            let mut socket = TcpStream::connect(address)?;
            let result = authenticate_service(&mut socket, token);
            assert_eq!(
                result.unwrap_err().to_string(),
                "Некорректный запрос службы TUN"
            );
            Ok(())
        });
        let (mut socket, _) = listener.accept()?;
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut proof = [0; TOKEN_LENGTH / 2];
        socket.read_exact(&mut proof)?;
        socket.write_all(&proof)?;
        helper.join().expect("helper thread panicked")?;
        Ok(())
    }

    #[test]
    fn missing_geodata_reports_category_without_raw_config() {
        let line = "Failed to start: main: private.example > common/geodata: failed to check code WHITELIST from geosite.dat > EOF";
        assert_eq!(
            super::super::xray_reason(line).as_deref(),
            Some("В geosite.dat нет категории whitelist")
        );
    }
}
