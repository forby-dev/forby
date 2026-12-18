use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

#[cfg(target_os = "android")]
use crate::platform::{ProfileLock, lock_profile_store};
use crate::{
    config::Mode,
    geodata::{Categories, Pack, Sources},
    platform::{DeviceInfo, device_info},
};

#[cfg(not(target_os = "android"))]
type ProfileLock = fs::File;

pub const MAX_RESPONSE: usize = 8 * 1024 * 1024;

#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub struct Profile {
    pub name: String,
    pub config: Value,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub(crate) struct ProfileSelection {
    subscription: [u8; 32],
    name: String,
    config: [u8; 32],
}

impl ProfileSelection {
    pub(crate) fn new(subscription: &str, profile: &Profile) -> Self {
        Self {
            subscription: fingerprint(subscription),
            name: profile.name.clone(),
            config: fingerprint(&profile.config.to_string()),
        }
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn subscription_key(&self) -> u64 {
        u64::from_le_bytes(self.subscription[..8].try_into().unwrap())
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn same_subscription(&self, other: &Self) -> bool {
        self.subscription == other.subscription
    }

    fn matching_row(&self, profiles: &[Profile]) -> Option<usize> {
        let mut same_name = profiles
            .iter()
            .enumerate()
            .filter(|(_, profile)| profile.name == self.name);
        let (first, profile) = same_name.next()?;
        if fingerprint(&profile.config.to_string()) == self.config {
            return Some(first);
        }
        let Some(second) = same_name.next() else {
            return Some(first);
        };
        std::iter::once(second)
            .chain(same_name)
            .find(|(_, profile)| fingerprint(&profile.config.to_string()) == self.config)
            .map(|(row, _)| row)
    }
}

fn fingerprint(value: &str) -> [u8; 32] {
    ring::digest::digest(&ring::digest::SHA256, value.as_bytes())
        .as_ref()
        .try_into()
        .expect("SHA-256 returns 32 bytes")
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Subscription {
    pub url: String,
    pub profiles: Vec<Profile>,
    pub next_refresh: Option<u64>,
    #[serde(default)]
    pub geodata: Option<Pack>,
    #[serde(default)]
    pub details: SubscriptionDetails,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SubscriptionDetails {
    pub title: Option<String>,
    pub announcement: Option<String>,
    pub web_page: Option<String>,
    pub support: Option<String>,
    pub update_hours: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_info: Option<UserInfo>,
}

impl SubscriptionDetails {
    fn from_headers<'a>(header: impl Fn(&str) -> Option<&'a str>, now: u64) -> Self {
        Self {
            title: header("profile-title").and_then(|value| header_text(value, false)),
            announcement: header("announce").and_then(|value| header_text(value, true)),
            web_page: header("profile-web-page-url").and_then(web_url),
            support: header("support-url").and_then(web_url),
            update_hours: header("profile-update-interval")
                .and_then(|value| value.trim().parse::<u64>().ok())
                .filter(|&hours| hours > 0 && refresh_at(now, hours).is_some()),
            user_info: header("subscription-userinfo").and_then(UserInfo::from_header),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct UserInfo {
    pub used_bytes: Option<i64>,
    pub total_bytes: Option<i64>,
    pub expires_at: Option<u64>,
}

impl UserInfo {
    fn from_header(value: &str) -> Option<Self> {
        let mut info = Self::default();
        let mut upload = None;
        let mut download = None;
        for field in value.split(';') {
            let Some((name, value)) = field.split_once('=') else {
                continue;
            };
            let name = name.trim();
            let Some(value) = value.trim().parse::<i64>().ok().filter(|&value| value >= 0) else {
                continue;
            };
            if name.eq_ignore_ascii_case("upload") {
                upload = Some(value);
            } else if name.eq_ignore_ascii_case("download") {
                download = Some(value);
            } else if name.eq_ignore_ascii_case("total") {
                info.total_bytes = Some(value);
            } else if name.eq_ignore_ascii_case("expire") {
                info.expires_at = Some(value as u64);
            }
        }
        info.used_bytes = match (upload, download) {
            (Some(upload), Some(download)) => upload.checked_add(download),
            _ => upload.or(download),
        };
        (info != Self::default()).then_some(info)
    }
}

fn refresh_at(now: u64, hours: u64) -> Option<u64> {
    now.checked_add(hours.checked_mul(3600)?)
}

pub(crate) fn decode_header(encoded: &str) -> Option<Vec<u8>> {
    use general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};

    let engines = if encoded.len().is_multiple_of(4) {
        [&STANDARD, &URL_SAFE]
    } else {
        [&STANDARD_NO_PAD, &URL_SAFE_NO_PAD]
    };
    engines
        .into_iter()
        .find_map(|engine| engine.decode(encoded).ok())
}

fn header_text(value: &str, multiline: bool) -> Option<String> {
    let value = value.trim();
    let decoded;
    let text = if let Some(encoded) = value.strip_prefix("base64:") {
        decoded = decode_header(encoded.trim())?;
        std::str::from_utf8(&decoded).ok()?
    } else {
        value
    };
    let text: String = text
        .trim()
        .chars()
        .filter(|ch| !ch.is_control() || (multiline && *ch == '\n'))
        .take(if multiline { 4096 } else { 120 })
        .collect();
    (!text.trim().is_empty()).then_some(text)
}

pub(crate) fn web_url(value: &str) -> Option<String> {
    let url = Url::parse(value.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.into())
}

#[derive(Deserialize, Serialize)]
struct Data {
    hwid: String,
    subscriptions: Vec<Subscription>,
}

#[cfg(not(target_os = "android"))]
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Appearance {
    System,
    Light,
    #[default]
    Dark,
    Ember,
    Lagoon,
    Forest,
    Clay,
    Iris,
    Mint,
    Cherry,
    Honey,
    Rose,
}

// TCP opens a socket to the server, HTTPS GET measures a real request through it.
#[cfg(not(target_os = "android"))]
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PingType {
    #[default]
    Tcp,
    HttpsGet,
}

#[cfg(not(target_os = "android"))]
impl PingType {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Tcp => "TCP",
            Self::HttpsGet => "HTTPS GET",
        }
    }
}

pub struct Store {
    pub directory: PathBuf,
    data: Data,
    selection: Option<ProfileSelection>,
    _lock: ProfileLock,
}

impl Store {
    #[cfg(not(windows))]
    pub fn open() -> Result<Self> {
        Self::open_in(data_directory()?)
    }

    pub(crate) fn open_in(directory: PathBuf) -> Result<Self> {
        #[cfg(target_os = "android")]
        let lock = lock_profile_store()?;
        fs::create_dir_all(&directory).context("Не удалось создать папку данных")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
                .context("Не удалось настроить права доступа к папке данных")?;
        }
        #[cfg(not(target_os = "android"))]
        let lock = {
            let lock = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(directory.join("instance.lock"))?;
            match lock.try_lock() {
                Ok(()) => {}
                Err(error @ fs::TryLockError::WouldBlock) => {
                    return Err(error).context("Forby уже запущен");
                }
                Err(error) => {
                    return Err(error).context("Не удалось заблокировать хранилище профилей");
                }
            }
            lock
        };
        let path = directory.join("profiles.json");
        let data = match fs::read(&path) {
            Ok(bytes) => read_profiles(&path, &bytes)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let data = Data {
                    hwid: random_token()?,
                    subscriptions: Vec::new(),
                };
                write_profiles(&path, &data)?;
                data
            }
            Err(_) => bail!("Не удалось прочитать файл профилей"),
        };
        let selection = read_setting(directory.join("selection.json"));
        Ok(Self {
            directory,
            data,
            selection,
            _lock: lock,
        })
    }

    pub fn subscriptions(&self) -> &[Subscription] {
        &self.data.subscriptions
    }

    pub(crate) fn profiles(&self) -> impl Iterator<Item = (usize, &Profile)> {
        self.data
            .subscriptions
            .iter()
            .enumerate()
            .flat_map(|(index, sub)| sub.profiles.iter().map(move |profile| (index, profile)))
    }

    pub(crate) fn profile_selection(&self, index: usize, profile: &Profile) -> ProfileSelection {
        ProfileSelection::new(&self.data.subscriptions[index].url, profile)
    }

    pub(crate) fn selected_position(&self) -> Option<(usize, Option<usize>)> {
        let selection = self.selection.as_ref()?;
        let (index, subscription) = self
            .subscriptions()
            .iter()
            .enumerate()
            .find(|(_, sub)| fingerprint(&sub.url) == selection.subscription)?;
        Some((index, selection.matching_row(&subscription.profiles)))
    }

    pub(crate) fn selected_row(&self) -> Option<usize> {
        let (index, row) = self.selected_position()?;
        let offset: usize = self.subscriptions()[..index]
            .iter()
            .map(|sub| sub.profiles.len())
            .sum();
        Some(offset + row?)
    }

    pub(crate) fn save_selection(&mut self, selection: ProfileSelection) -> Result<()> {
        if self.selection.as_ref() != Some(&selection) {
            write_json(&self.directory.join("selection.json"), &selection)
                .context("Не удалось сохранить выбранный профиль")?;
            self.selection = Some(selection);
        }
        Ok(())
    }

    pub fn preferred_mode(&self) -> Mode {
        read_setting(self.directory.join("mode.json")).unwrap_or(if cfg!(target_os = "android") {
            Mode::Tun
        } else {
            Mode::Proxy
        })
    }

    pub fn save_mode(&self, mode: Mode) -> Result<()> {
        write_json(&self.directory.join("mode.json"), &mode)
            .context("Не удалось сохранить режим подключения")
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn appearance(&self) -> Appearance {
        read_setting(self.directory.join("appearance.json")).unwrap_or_default()
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn save_appearance(&self, appearance: Appearance) -> Result<()> {
        write_json(&self.directory.join("appearance.json"), &appearance)
            .context("Не удалось сохранить тему")
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn startup_ping(&self) -> bool {
        read_setting(self.directory.join("startup-ping.json")).unwrap_or(false)
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn save_startup_ping(&self, enabled: bool) -> Result<()> {
        write_json(&self.directory.join("startup-ping.json"), &enabled)
            .context("Не удалось сохранить настройку пинга при запуске")
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn ping_type(&self) -> PingType {
        read_setting(self.directory.join("ping-type.json")).unwrap_or_default()
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn save_ping_type(&self, ping_type: PingType) -> Result<()> {
        write_json(&self.directory.join("ping-type.json"), &ping_type)
            .context("Не удалось сохранить тип пинга")
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn reset(&mut self) -> Result<()> {
        // Keep the device identity and the live instance lock.
        let packs: Vec<_> = self
            .subscriptions()
            .iter()
            .filter_map(|sub| sub.geodata.clone())
            .collect();
        self.commit(Vec::new())?;
        self.selection = None;
        for pack in packs {
            pack.remove(&self.directory.join("geo"));
        }
        for name in [
            "selection.json",
            "mode.json",
            "startup-ping.json",
            "ping-type.json",
            "appearance.json",
        ] {
            if let Err(error) = fs::remove_file(self.directory.join(name))
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(error).context("Не удалось удалить сохранённые настройки");
            }
        }
        Ok(())
    }

    pub fn download(&self, url: &str) -> Result<(Subscription, Sources, Categories)> {
        download(url, &self.data.hwid)
    }

    pub fn save_subscription(&mut self, subscription: Subscription) -> Result<()> {
        let mut subscriptions = self.data.subscriptions.clone();
        if let Some(existing) = subscriptions
            .iter_mut()
            .find(|item| item.url == subscription.url)
        {
            *existing = subscription;
        } else {
            subscriptions.push(subscription);
        }
        self.commit(subscriptions)
    }

    pub fn remove(&mut self, index: usize) -> Result<()> {
        let mut subscriptions = self.data.subscriptions.clone();
        ensure!(index < subscriptions.len(), "Подписка уже удалена");
        subscriptions.remove(index);
        self.commit(subscriptions)
    }

    fn commit(&mut self, subscriptions: Vec<Subscription>) -> Result<()> {
        let data = Data {
            hwid: self.data.hwid.clone(),
            subscriptions,
        };
        write_profiles(&self.directory.join("profiles.json"), &data)
            .context("Не удалось сохранить профили")?;
        self.data = data;
        Ok(())
    }
}

#[cfg(windows)]
const PROFILES_HEADER: &[u8] = b"Forby DPAPI v1\n";

fn read_profiles(path: &Path, bytes: &[u8]) -> Result<Data> {
    #[cfg(windows)]
    if let Some(encrypted) = bytes.strip_prefix(PROFILES_HEADER) {
        let plaintext = crate::platform::unprotect_profiles(encrypted)?;
        return serde_json::from_slice(&plaintext).context("Файл профилей повреждён");
    }

    let data = serde_json::from_slice(bytes).context("Файл профилей повреждён")?;
    #[cfg(windows)]
    write_profiles(path, &data).context("Не удалось перенести профили в защищённое хранилище")?;
    #[cfg(not(windows))]
    let _ = path;
    Ok(data)
}

fn write_profiles(path: &Path, data: &Data) -> Result<()> {
    #[cfg(windows)]
    {
        let plaintext = serde_json::to_vec(data)?;
        let encrypted = crate::platform::protect_profiles(&plaintext)?;
        ensure!(
            crate::platform::unprotect_profiles(&encrypted)? == plaintext,
            "Не удалось проверить зашифрованные профили"
        );
        write_atomic(path, |file| {
            file.write_all(PROFILES_HEADER)?;
            file.write_all(&encrypted)?;
            Ok(())
        })
    }
    #[cfg(not(windows))]
    write_json(path, data)
}

fn read_setting<T: serde::de::DeserializeOwned>(path: PathBuf) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    write_atomic(path, |file| {
        let mut writer = std::io::BufWriter::new(file);
        serde_json::to_writer(&mut writer, value)?;
        Ok(writer.flush()?)
    })
}

fn write_atomic(path: &Path, write: impl FnOnce(&mut fs::File) -> Result<()>) -> Result<()> {
    let temporary = path.with_added_extension(format!("{}.tmp", random_token()?));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    let result = write(&mut file).and_then(|_| Ok(file.sync_all()?));
    drop(file);
    let result = result.and_then(|_| Ok(fs::rename(&temporary, path)?));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn random_token() -> Result<String> {
    let mut bytes = [0; 24];
    getrandom::fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("Генератор случайных чисел недоступен"))?;
    use std::fmt::Write as _;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(token, "{byte:02x}")?;
    }
    Ok(token)
}

#[cfg(target_os = "android")]
pub use crate::android::data_directory;

#[cfg(not(target_os = "android"))]
pub fn data_directory() -> Result<PathBuf> {
    if cfg!(windows) {
        return Ok(PathBuf::from(
            std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA недоступен")?,
        )
        .join("Forby"));
    }
    let home = || -> Result<PathBuf> {
        Ok(PathBuf::from(
            std::env::var_os("HOME").context("Папка пользователя недоступна")?,
        ))
    };
    if cfg!(target_os = "macos") {
        return Ok(home()?.join("Library/Application Support/Forby"));
    }
    let base = match std::env::var_os("XDG_DATA_HOME") {
        Some(path) if Path::new(&path).is_absolute() => PathBuf::from(path),
        _ => home()?.join(".local/share"),
    };
    Ok(base.join("forby"))
}

fn normalize_url(value: &str) -> Result<Url> {
    let mut url =
        Url::parse(value.trim()).map_err(|_| anyhow::anyhow!("Вставьте HTTPS-ссылку подписки"))?;
    ensure!(
        url.scheme() == "https" && url.has_host(),
        "Подписка должна использовать HTTPS"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "Уберите логин и пароль из адреса подписки"
    );
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/');
    if !path.ends_with("/json") {
        url.set_path(&format!("{path}/json"));
    } else if url.path().ends_with('/') {
        let path = path.to_owned();
        url.set_path(&path);
    }
    Ok(url)
}

fn subscription_request(
    agent: &ureq::Agent,
    address: &Url,
    hwid: &str,
    device: &DeviceInfo,
) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
    let mut request = agent
        .get(address.as_str())
        .header("Accept", "application/json, text/plain, */*")
        .header("User-Agent", concat!("Forby/", env!("CARGO_PKG_VERSION")))
        .header("x-hwid", hwid)
        .header("x-device-os", device.os);
    for (header, value) in [
        ("x-ver-os", device.version.as_deref()),
        ("x-device-model", device.model.as_deref()),
    ] {
        if let Some(value) = value.map(str::trim).filter(|value| {
            !value.is_empty()
                && !value.eq_ignore_ascii_case("unknown")
                && value.bytes().all(|byte| matches!(byte, b' '..=b'~'))
        }) {
            request = request.header(header, &value[..value.len().min(512)]);
        }
    }
    request
}

fn fallback_urls(url: &Url) -> Vec<Url> {
    let mut urls = vec![url.clone()];
    if let Some(base) = url.path().strip_suffix("/json") {
        let mut fallback = url.clone();
        fallback.set_path(if base.is_empty() { "/" } else { base });
        if fallback != *url {
            urls.push(fallback);
        }
    }
    urls
}

struct Fetched {
    body: Vec<u8>,
    details: SubscriptionDetails,
    next_refresh: Option<u64>,
    sources: Sources,
    categories: Categories,
}

fn fetch_subscription(
    agent: &ureq::Agent,
    address: &Url,
    original: &Url,
    hwid: &str,
    device: &DeviceInfo,
) -> Result<Fetched> {
    let mut address = address.clone();
    for _ in 0..4 {
        let response = subscription_request(agent, &address, hwid, device)
            .call()
            .map_err(|_| anyhow::anyhow!("Не удалось получить подписку по HTTPS"))?;
        let header = |name: &str| response.headers().get(name)?.to_str().ok();
        let status = response.status();
        if status.is_client_error() || status.is_server_error() {
            if header("x-hwid-max-devices-reached") == Some("true")
                || header("x-hwid-limit") == Some("true")
            {
                bail!("Достигнут лимит устройств для подписки");
            }
            bail!("Не удалось получить подписку: HTTP {}", status.as_u16())
        }
        if status.is_redirection() {
            let location = header("Location").context("Некорректное перенаправление подписки")?;
            let next = address
                .join(location)
                .map_err(|_| anyhow::anyhow!("Некорректное перенаправление подписки"))?;
            ensure!(
                next.origin() == original.origin()
                    && next.username().is_empty()
                    && next.password().is_none(),
                "Панель перенаправила на другой сервер. Вставьте прямую HTTPS-ссылку подписки"
            );
            address = next;
            continue;
        }
        let fetched_at = now();
        let details = SubscriptionDetails::from_headers(header, fetched_at);
        let next_refresh = details
            .update_hours
            .and_then(|hours| refresh_at(fetched_at, hours));
        let (sources, categories) = Sources::from_routing(header("routing"));
        let mut body = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_RESPONSE as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|_| anyhow::anyhow!("Не удалось прочитать ответ сервера подписки"))?;
        ensure!(body.len() <= MAX_RESPONSE, "Ответ подписки больше 8 МБ");
        return Ok(Fetched {
            body,
            details,
            next_refresh,
            sources,
            categories,
        });
    }
    bail!("Слишком много перенаправлений подписки")
}

fn parse_json_profiles(body: &[u8]) -> Result<Vec<Profile>> {
    let body: Value = serde_json::from_slice(body)
        .map_err(|_| anyhow::anyhow!("Панель должна вернуть XRAY_JSON"))?;
    let configurations = match body {
        Value::Array(values) => values,
        value => vec![value],
    };
    let profiles: Vec<_> = configurations
        .into_iter()
        .enumerate()
        .map(|(index, config)| {
            let name = config
                .get("remarks")
                .and_then(Value::as_str)
                .map(|name| crate::vless::clean_name(name))
                .filter(|name: &String| !name.is_empty())
                .unwrap_or_else(|| format!("Профиль {}", index + 1));
            Profile { name, config }
        })
        .collect();
    ensure!(!profiles.is_empty(), "Подписка не содержит профилей");
    Ok(profiles)
}

fn decode_subscription_text(text: &str) -> Result<String> {
    let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
    let bytes = decode_header(&compact).context("Не удалось декодировать ответ подписки")?;
    String::from_utf8(bytes).context("Ответ подписки не является текстом UTF-8")
}

fn parse_uri_profiles(body: &[u8]) -> Result<Vec<Profile>> {
    let text = std::str::from_utf8(body).context("Ответ подписки не является текстом UTF-8")?;
    let text = text.trim_start_matches('\u{feff}').trim();
    ensure!(!text.is_empty(), "Подписка не содержит профилей");
    let decoded;
    let text = if text.contains("://") {
        text
    } else {
        decoded = decode_subscription_text(text)?;
        decoded.as_str()
    };
    let text = text.trim_start_matches('\u{feff}').trim();
    let mut profiles = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((scheme, _)) = line.split_once("://") else {
            continue;
        };
        if !scheme.eq_ignore_ascii_case("vless") {
            continue;
        }
        if let Ok((name, config)) = crate::vless::parse_uri(line) {
            profiles.push(Profile { name, config });
        }
    }
    ensure!(
        !profiles.is_empty(),
        "В подписке не найдены ссылки vless://"
    );
    Ok(profiles)
}

fn parse_subscription_profiles(body: &[u8]) -> Result<Vec<Profile>> {
    let body = body.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(body);
    match serde_json::from_slice::<Value>(body) {
        Ok(_) => parse_json_profiles(body),
        Err(_) => parse_uri_profiles(body),
    }
}

fn download(value: &str, hwid: &str) -> Result<(Subscription, Sources, Categories)> {
    let trimmed = value.trim();
    let is_vless = trimmed
        .split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("vless"));
    if is_vless {
        let (name, config) = crate::vless::parse_uri(trimmed)?;
        let details = SubscriptionDetails {
            title: Some(name.clone()),
            ..SubscriptionDetails::default()
        };
        return Ok((
            Subscription {
                url: trimmed.to_owned(),
                profiles: vec![Profile { name, config }],
                next_refresh: None,
                geodata: None,
                details,
            },
            Sources::default(),
            Categories::default(),
        ));
    }
    let url = normalize_url(value)?;
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(12)))
        .build()
        .new_agent();
    let device = device_info();
    let mut last_error = None;
    for address in fallback_urls(&url) {
        let fetched = match fetch_subscription(&agent, &address, &url, hwid, &device) {
            Ok(fetched) => fetched,
            Err(error) => {
                last_error = Some(error);
                continue;
            }
        };
        let profiles = match parse_subscription_profiles(&fetched.body) {
            Ok(profiles) => profiles,
            Err(error) => {
                last_error = Some(error);
                continue;
            }
        };
        return Ok((
            Subscription {
                url: url.to_string(),
                profiles,
                next_refresh: fetched.next_refresh,
                geodata: None,
                details: fetched.details,
            },
            fetched.sources,
            fetched.categories,
        ));
    }
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("Не удалось получить подписку по HTTPS")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_write_preserves_settings_and_removes_partial_file() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("forby-write-{}", random_token()?));
        fs::create_dir(&dir)?;
        let path = dir.join("setting.json");
        write_json(&path, &true)?;
        let result = write_atomic(&path, |file| {
            file.write_all(b"fal")?;
            bail!("Ошибка записи")
        });
        assert!(result.is_err());
        assert_eq!(read_setting(path.clone()), Some(true));
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn subscription_request_sends_remnawave_device_headers() -> Result<()> {
        let address = normalize_url("https://example.invalid/subscription")?;
        let device = DeviceInfo {
            os: "Android",
            version: Some("16".into()),
            model: Some(" Pixel 8 Pro ".into()),
        };
        let request = subscription_request(
            &ureq::Agent::new_with_defaults(),
            &address,
            "device-test-1234",
            &device,
        );

        assert_eq!(
            request
                .headers_ref()
                .unwrap()
                .get("x-hwid")
                .and_then(|v| v.to_str().ok()),
            Some("device-test-1234")
        );
        assert_eq!(
            request
                .headers_ref()
                .unwrap()
                .get("x-device-os")
                .and_then(|v| v.to_str().ok()),
            Some("Android")
        );
        assert_eq!(
            request
                .headers_ref()
                .unwrap()
                .get("x-ver-os")
                .and_then(|v| v.to_str().ok()),
            Some("16")
        );
        assert_eq!(
            request
                .headers_ref()
                .unwrap()
                .get("x-device-model")
                .and_then(|v| v.to_str().ok()),
            Some("Pixel 8 Pro")
        );
        assert_eq!(
            request
                .headers_ref()
                .unwrap()
                .get("User-Agent")
                .and_then(|v| v.to_str().ok()),
            Some(concat!("Forby/", env!("CARGO_PKG_VERSION")))
        );
        Ok(())
    }

    #[test]
    fn unusable_optional_device_headers_do_not_break_subscription_requests() -> Result<()> {
        let address = normalize_url("https://example.invalid/subscription")?;
        let device = DeviceInfo {
            os: "Android",
            version: Some("unknown".into()),
            model: Some("invalid\r\nmodel".into()),
        };
        let request = subscription_request(
            &ureq::Agent::new_with_defaults(),
            &address,
            "device-test-1234",
            &device,
        );

        assert_eq!(
            request
                .headers_ref()
                .unwrap()
                .get("x-device-os")
                .and_then(|v| v.to_str().ok()),
            Some("Android")
        );
        assert_eq!(
            request
                .headers_ref()
                .unwrap()
                .get("x-ver-os")
                .and_then(|v| v.to_str().ok()),
            None
        );
        assert_eq!(
            request
                .headers_ref()
                .unwrap()
                .get("x-device-model")
                .and_then(|v| v.to_str().ok()),
            None
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_subscription_request_contains_the_running_os_version() -> Result<()> {
        let address = normalize_url("https://example.invalid/subscription")?;
        let request = subscription_request(
            &ureq::Agent::new_with_defaults(),
            &address,
            "device-test-1234",
            &device_info(),
        );

        assert_eq!(
            request
                .headers_ref()
                .unwrap()
                .get("x-device-os")
                .and_then(|v| v.to_str().ok()),
            Some("Windows")
        );
        assert!(
            request
                .headers_ref()
                .unwrap()
                .get("x-ver-os")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|version| version.split('.').count() == 3)
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn migrates_plaintext_profiles_and_preserves_a_failed_read() -> Result<()> {
        let directory = std::env::temp_dir().join(format!("forby-dpapi-{}", random_token()?));
        fs::create_dir(&directory)?;
        let result = (|| {
            let path = directory.join("profiles.json");
            let original = br#"{"hwid":"existing-device","subscriptions":[{"url":"https://example.invalid/secret","profiles":[],"next_refresh":null}]}"#;
            fs::write(&path, original)?;

            let store = Store::open_in(directory.clone())?;
            assert_eq!(store.data.hwid, "existing-device");
            assert_eq!(
                store.subscriptions()[0].url,
                "https://example.invalid/secret"
            );
            drop(store);

            let migrated = fs::read(&path)?;
            assert!(migrated.starts_with(PROFILES_HEADER));
            assert_eq!(
                Store::open_in(directory.clone())?.data.hwid,
                "existing-device"
            );
            assert_eq!(fs::read(&path)?, migrated);

            fs::write(&path, PROFILES_HEADER)?;
            assert!(Store::open_in(directory.clone()).is_err());
            assert_eq!(fs::read(&path)?, PROFILES_HEADER);
            Ok(())
        })();
        fs::remove_dir_all(directory)?;
        result
    }

    #[test]
    fn restores_selected_profile_after_reordering_duplicate_names_and_reopening() -> Result<()> {
        let directory = std::env::temp_dir().join(format!("forby-selection-{}", random_token()?));
        let result = (|| {
            let mut store = Store::open_in(directory.clone())?;
            let mut subscription = Subscription {
                url: "https://example.invalid/fixture/json".into(),
                profiles: ["freedom", "blackhole"]
                    .into_iter()
                    .map(|protocol| Profile {
                        name: "Same display name".into(),
                        config: serde_json::json!({"outbounds": [{"protocol": protocol}]}),
                    })
                    .collect(),
                next_refresh: None,
                geodata: None,
                details: SubscriptionDetails::default(),
            };
            store.save_subscription(subscription.clone())?;
            let selection = store.profile_selection(0, &subscription.profiles[1]);
            store.save_selection(selection)?;
            assert_eq!(store.selected_row(), Some(1));
            subscription.profiles.swap(0, 1);
            store.save_subscription(subscription.clone())?;
            drop(store);
            let mut store = Store::open_in(directory.clone())?;
            assert_eq!(store.selected_row(), Some(0));
            subscription.profiles[0].name = "Renamed selected profile".into();
            subscription.profiles[1].name = "Renamed other profile".into();
            store.save_subscription(subscription)?;
            assert_eq!(store.selected_position(), Some((0, None)));
            assert_eq!(store.selected_row(), None);
            store.remove(0)?;
            assert_eq!(store.selected_position(), None);
            Ok(())
        })();
        fs::remove_dir_all(directory)?;
        result
    }

    #[test]
    fn opens_store_with_leftover_lock_file_and_keeps_profiles_on_reopen() -> Result<()> {
        let directory = std::env::temp_dir().join(format!("forby-profiles-{}", random_token()?));
        fs::create_dir(&directory)?;
        let result = (|| {
            fs::File::create(directory.join("instance.lock"))?;
            let mut store = Store::open_in(directory.clone())?;
            store.save_mode(Mode::Tun)?;
            let hwid = store.data.hwid.clone();
            ensure!(!hwid.is_empty());
            ensure!(Store::open_in(directory.clone()).is_err());
            let profile = Profile {
                name: "Test server".into(),
                config: serde_json::json!({"outbounds": [{"protocol": "freedom"}]}),
            };
            store.save_subscription(Subscription {
                url: "https://example.invalid/json".into(),
                profiles: vec![profile.clone()],
                next_refresh: None,
                geodata: None,
                details: SubscriptionDetails::default(),
            })?;
            drop(store);

            let store = Store::open_in(directory.clone())?;
            ensure!(store.data.hwid == hwid);
            ensure!(store.subscriptions()[0].profiles == [profile]);
            ensure!(store.preferred_mode() == Mode::Tun);
            store.save_mode(Mode::Proxy)?;
            ensure!(store.preferred_mode() == Mode::Proxy);
            Ok(())
        })();
        fs::remove_dir_all(directory)?;
        result
    }

    #[test]
    fn both_header_alphabets_accept_padded_and_unpadded_values() {
        for value in ["+/8=", "+/8", "-_8=", "-_8"] {
            assert_eq!(decode_header(value).as_deref(), Some(&[251, 255][..]));
        }
        assert!(decode_header("Zg=").is_none());
    }

    #[test]
    fn subscription_headers_decode_unicode_and_validate_interval_and_links() {
        let title = "base64:8J+SmmdyZWVubGlzdA==";
        let announcement = format!(
            "base64:{}",
            general_purpose::URL_SAFE_NO_PAD.encode("Привет 🙂\nОбновление")
        );
        let headers = |name: &str| match name {
            "profile-title" => Some(title),
            "announce" => Some(announcement.as_str()),
            "profile-web-page-url" => Some("https://example.invalid/account"),
            "support-url" => Some("javascript:alert(1)"),
            "profile-update-interval" => Some(" 2 "),
            _ => None,
        };
        let details = SubscriptionDetails::from_headers(headers, 42);
        assert_eq!(details.title.as_deref(), Some("💚greenlist"));
        assert_eq!(
            details.announcement.as_deref(),
            Some("Привет 🙂\nОбновление")
        );
        assert_eq!(
            details.web_page.as_deref(),
            Some("https://example.invalid/account")
        );
        assert_eq!(details.support, None);
        assert_eq!(
            details.update_hours.and_then(|hours| refresh_at(42, hours)),
            Some(7242)
        );
        assert_eq!(
            SubscriptionDetails::from_headers(headers, u64::MAX).update_hours,
            None
        );
        assert_eq!(header_text("base64:?", true), None);
    }

    #[test]
    fn older_subscriptions_keep_their_refresh_deadline() -> Result<()> {
        let saved: Subscription = serde_json::from_value(serde_json::json!({
            "url": "https://example.invalid/json", "profiles": [], "next_refresh": 42
        }))?;
        assert_eq!(saved.next_refresh, Some(42));
        assert!(saved.details == SubscriptionDetails::default());
        Ok(())
    }

    #[test]
    fn direct_vless_link_creates_a_subscription_without_network() -> Result<()> {
        let link = " vless://11111111-2222-3333-4444-555555555555@example.com:443?security=tls&sni=example.com&type=ws&path=%2Fws#Мой сервер ";
        let (subscription, sources, categories) = download(link, "device-test")?;
        assert_eq!(
            subscription.url,
            "vless://11111111-2222-3333-4444-555555555555@example.com:443?security=tls&sni=example.com&type=ws&path=%2Fws#Мой сервер"
        );
        assert_eq!(subscription.profiles.len(), 1);
        assert_eq!(subscription.profiles[0].name, "Мой сервер");
        assert_eq!(subscription.details.title.as_deref(), Some("Мой сервер"));
        assert_eq!(subscription.next_refresh, None);
        assert!(sources == Sources::default());
        assert_eq!(categories, Categories::default());
        Ok(())
    }

    #[test]
    fn subscription_body_accepts_json_and_vless_lists() -> Result<()> {
        let json = br#"[{"remarks":"JSON server","outbounds":[{"protocol":"freedom"}]}]"#;
        let profiles = parse_subscription_profiles(json)?;
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "JSON server");

        let lines = "\u{feff}vless://11111111-2222-3333-4444-555555555555@first.example:443?security=tls&sni=first.example#First\r\nvmess://ignored\r\nvless://bad\r\nvless://11111111-2222-3333-4444-555555555555@second.example:8443?type=ws&path=%2Fws#Second\n";
        let plain = parse_subscription_profiles(lines.as_bytes())?;
        assert_eq!(plain.len(), 2);
        assert_eq!(plain[0].name, "First");
        assert_eq!(plain[1].name, "Second");
        assert_eq!(
            plain[1].config["outbounds"][0]["streamSettings"]["network"],
            "ws"
        );

        let padded = general_purpose::STANDARD.encode(lines);
        assert_eq!(parse_subscription_profiles(padded.as_bytes())?.len(), 2);
        let unpadded = general_purpose::URL_SAFE_NO_PAD.encode(lines.replace('\u{feff}', ""));
        assert_eq!(parse_subscription_profiles(unpadded.as_bytes())?.len(), 2);
        Ok(())
    }

    #[test]
    fn plain_subscription_falls_back_from_json_path_to_original_url() -> Result<()> {
        let normalized = normalize_url("https://example.invalid/sub/token?token=1&x=two")?;
        assert_eq!(
            normalized.as_str(),
            "https://example.invalid/sub/token/json?token=1&x=two"
        );
        let urls = fallback_urls(&normalized);
        assert_eq!(urls.len(), 2);
        assert_eq!(
            urls[1].as_str(),
            "https://example.invalid/sub/token?token=1&x=two"
        );
        assert_eq!(urls[0], normalized);
        Ok(())
    }

    #[test]
    fn subscription_user_info_preserves_traffic_expiry_and_zero_sentinels() -> Result<()> {
        let details = SubscriptionDetails::from_headers(
            |name| {
                (name == "subscription-userinfo").then_some(
                    "total=107374182400; Upload = 1073741824; download=2147483648; expire=1798797600",
                )
            },
            42,
        );
        assert_eq!(
            details.user_info,
            Some(UserInfo {
                used_bytes: Some(3_221_225_472),
                total_bytes: Some(107_374_182_400),
                expires_at: Some(1_798_797_600),
            })
        );
        let cached: SubscriptionDetails = serde_json::from_slice(&serde_json::to_vec(&details)?)?;
        assert_eq!(cached.user_info, details.user_info);
        assert_eq!(
            UserInfo::from_header("download=0; total=0; expire=0"),
            Some(UserInfo {
                used_bytes: Some(0),
                total_bytes: Some(0),
                expires_at: Some(0),
            })
        );
        assert_eq!(
            UserInfo::from_header("upload=9223372036854775807; download=1; total=oops; expire=-1"),
            None
        );
        assert_eq!(
            UserInfo::from_header("download=42; unrecognized=1; expire=9223372036854775808"),
            Some(UserInfo {
                used_bytes: Some(42),
                ..UserInfo::default()
            })
        );
        Ok(())
    }
}
