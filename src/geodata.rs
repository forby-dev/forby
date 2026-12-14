use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

const NAMES: [&str; 2] = ["geosite.dat", "geoip.dat"];
const MAX_FILE: u64 = 128 * 1024 * 1024;
const REFRESH_INTERVAL: u64 = 7 * 24 * 60 * 60;
#[cfg(not(target_os = "android"))]
pub const TRANSFER_TIMEOUT: Duration = Duration::from_secs(75);

#[derive(Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Sources {
    site: Option<String>,
    ip: Option<String>,
    updated: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Categories {
    site: BTreeSet<String>,
    ip: BTreeSet<String>,
}

impl Categories {
    fn from_routing(value: &Value) -> Self {
        let mut categories = Self::default();
        for name in [
            "DirectSites",
            "ProxySites",
            "BlockSites",
            "DirectIp",
            "ProxyIp",
            "BlockIp",
        ] {
            if let Some(rules) = field(value, name) {
                categories.collect(rules);
            }
        }
        categories
    }

    pub fn with_profiles(&self, profiles: &[crate::profiles::Profile]) -> Self {
        let mut categories = self.clone();
        for profile in profiles {
            for key in ["routing", "dns", "outbounds"] {
                if let Some(value) = profile.config.get(key) {
                    categories.collect(value);
                }
            }
        }
        categories
    }

    fn collect(&mut self, value: &Value) {
        match value {
            Value::String(rule) => self.insert(rule),
            Value::Array(values) => values.iter().for_each(|value| self.collect(value)),
            Value::Object(object) => object.iter().for_each(|(key, value)| {
                self.insert(key);
                self.collect(value);
            }),
            _ => {}
        }
    }

    fn insert(&mut self, rule: &str) {
        let rule = rule.trim().trim_start_matches('!');
        if let Some(code) = rule.strip_prefix("geosite:") {
            self.insert_site(code);
        } else if let Some(code) = rule.strip_prefix("geoip:") {
            self.insert_ip(code);
        } else if let Some((file, code)) = external_category(rule) {
            match file {
                "geosite.dat" => self.insert_site(code),
                "geoip.dat" => self.insert_ip(code),
                _ => {}
            }
        }
    }

    fn insert_site(&mut self, code: &str) {
        let code = code.split('@').next().unwrap_or_default();
        if !code.is_empty() {
            self.site.insert(code.to_uppercase());
        }
    }

    fn insert_ip(&mut self, code: &str) {
        let code = code.trim_start_matches('!');
        if !code.is_empty() {
            self.ip.insert(code.to_uppercase());
        }
    }
}

pub fn external_category(rule: &str) -> Option<(&str, &str)> {
    let rule = rule.trim_start_matches('!');
    let (kind, parts) = rule.split_once(':')?;
    let (file, code) = parts.split_once(':')?;
    match (kind, file) {
        ("ext" | "ext-site" | "ext-domain", "geosite.dat") | ("ext" | "ext-ip", "geoip.dat") => {
            Some((file, code))
        }
        _ => None,
    }
}

impl Sources {
    pub fn from_routing(header: Option<&str>) -> (Self, Categories) {
        let Some(value) = header.and_then(parse_routing) else {
            return (Self::default(), Categories::default());
        };
        let source = |name| {
            field(&value, name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|url| !url.is_empty())
                .map(str::to_owned)
        };
        let sources = Self {
            site: source("Geositeurl"),
            ip: source("Geoipurl"),
            updated: field(&value, "LastUpdated")
                .and_then(|value| value.as_u64().or_else(|| value.as_str()?.parse().ok())),
        };
        (sources, Categories::from_routing(&value))
    }

    pub fn needed_for(&self, categories: &Categories) -> bool {
        (self.site.is_some() && !categories.site.is_empty())
            || (self.ip.is_some() && !categories.ip.is_empty())
    }

    pub fn stage(
        &self,
        cache: &Path,
        bundled: &Path,
        categories: &Categories,
    ) -> Result<Directory> {
        let directory = Directory::create(cache)?;
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .new_agent();
        for ((name, source), codes) in NAMES
            .into_iter()
            .zip([self.site.as_deref(), self.ip.as_deref()])
            .zip([&categories.site, &categories.ip])
        {
            let destination = directory.path.join(name);
            if codes.is_empty() {
                // Packs and the TUN helper always expect the pair, even for one database.
                File::create_new(destination)?;
            } else if let Some(source) = source {
                download(&agent, source, &destination, codes)
                    .with_context(|| format!("Не удалось загрузить {name}"))?;
            } else {
                filter_to_file(&mut File::open(bundled.join(name))?, &destination, codes)
                    .with_context(|| format!("Не удалось прочитать комплектный {name}"))?;
            }
        }
        Ok(directory)
    }
}

fn parse_routing(header: &str) -> Option<Value> {
    let header = header.trim();
    let payload = header
        .strip_prefix("happ://routing/add/")
        .or_else(|| header.strip_prefix("happ://routing/onadd/"))
        .or_else(|| header.strip_prefix("base64:"))
        .unwrap_or(header);
    if payload.len() > 64 * 1024 {
        return None;
    }
    if payload.starts_with('{') {
        serde_json::from_str(payload).ok()
    } else {
        let bytes = crate::profiles::decode_header(payload)?;
        serde_json::from_slice(&bytes).ok()
    }
}

fn field<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    value
        .as_object()?
        .iter()
        .find_map(|(key, value)| key.eq_ignore_ascii_case(name).then_some(value))
}

fn filter_to_file(
    source: &mut dyn Read,
    destination: &Path,
    codes: &BTreeSet<String>,
) -> Result<u64> {
    // Limit the whole stream, including records that are discarded.
    let mut input = BufReader::new(source.take(MAX_FILE + 1));
    let mut output = BufWriter::new(File::create_new(destination)?);
    filter_entries(&mut input, &mut output, codes)?;
    let bytes = MAX_FILE + 1 - input.get_ref().limit();
    ensure!(bytes <= MAX_FILE, "Файл геоданных больше 128 МБ");
    output.flush()?;
    Ok(bytes)
}

// GeoSiteList and GeoIPList both use message field 1 for entries and string
// field 1 for the leading category code. Copy matching entries byte for byte.
fn filter_entries(
    mut input: impl BufRead,
    mut output: impl Write,
    codes: &BTreeSet<String>,
) -> Result<()> {
    let mut code = [0; 127];
    while let Some(&tag) = input.fill_buf()?.first() {
        input.consume(1);
        ensure!(
            tag < 0x80 && tag & 7 == 2,
            "Некорректная запись в файле геоданных"
        );
        let mut length_bytes = [0; 4];
        let mut length = 0u64;
        let mut encoded = 0;
        for (shift, byte) in length_bytes.iter_mut().enumerate() {
            input.read_exact(std::slice::from_mut(byte))?;
            length |= u64::from(*byte & 0x7f) << (7 * shift);
            if *byte < 0x80 {
                encoded = shift + 1;
                break;
            }
        }
        ensure!(
            encoded != 0 && length <= MAX_FILE,
            "Некорректная длина записи геоданных"
        );
        if tag != 0x0a {
            ensure!(
                io::copy(&mut (&mut input).take(length), &mut io::sink())? == length,
                "Неполная запись в файле геоданных"
            );
            continue;
        }
        ensure!(length >= 3, "Некорректная длина записи геоданных");
        let mut prefix = [0; 2];
        input.read_exact(&mut prefix)?;
        let size = usize::from(prefix[1]);
        ensure!(
            prefix[0] == 0x0a && (1..=code.len()).contains(&size) && length >= 2 + size as u64,
            "Некорректный код категории геоданных"
        );
        input.read_exact(&mut code[..size])?;
        let name =
            std::str::from_utf8(&code[..size]).context("Некорректный код категории геоданных")?;
        let bytes = length - 2 - size as u64;
        let mut body = (&mut input).take(bytes);
        let copied = if codes.contains(name) {
            output.write_all(&[tag])?;
            output.write_all(&length_bytes[..encoded])?;
            output.write_all(&prefix)?;
            output.write_all(&code[..size])?;
            io::copy(&mut body, &mut output)?
        } else {
            io::copy(&mut body, &mut io::sink())?
        };
        ensure!(copied == bytes, "Неполная запись в файле геоданных");
    }
    Ok(())
}

fn download(
    agent: &ureq::Agent,
    address: &str,
    destination: &Path,
    codes: &BTreeSet<String>,
) -> Result<()> {
    let mut url =
        Url::parse(address).map_err(|_| anyhow::anyhow!("Некорректная ссылка на геоданные"))?;
    for _ in 0..5 {
        ensure!(
            url.scheme() == "https"
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none(),
            "Геоданные должны быть доступны по HTTPS"
        );
        let response = match agent.get(url.as_str()).call() {
            Ok(response) => response,
            Err(ureq::Error::StatusCode(status)) => bail!("Сервер геоданных вернул HTTP {status}"),
            Err(_) => bail!("Сервер геоданных недоступен"),
        };
        if response.status().is_redirection() {
            let next = response
                .headers()
                .get("Location")
                .and_then(|h| h.to_str().ok())
                .context("Перенаправление геоданных без адреса")?;
            url = url
                .join(next)
                .map_err(|_| anyhow::anyhow!("Некорректное перенаправление геоданных"))?;
            continue;
        }
        let mut reader = response.into_body().into_reader();
        let bytes = filter_to_file(&mut reader, destination, codes)?;
        ensure!(bytes != 0, "Файл геоданных пуст");
        return Ok(());
    }
    bail!("Слишком много перенаправлений геоданных")
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Pack {
    id: String,
    sources: Sources,
    downloaded: u64,
    #[serde(default)]
    categories: Option<Categories>,
}

impl Pack {
    pub fn path(&self, cache: &Path) -> Result<PathBuf> {
        ensure!(
            self.id.len() == 48 && self.id.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "Некорректный идентификатор геоданных"
        );
        let path = cache.join(&self.id);
        ensure!(
            NAMES.iter().all(|name| path.join(name).is_file()),
            "Файлы геоданных подписки отсутствуют"
        );
        Ok(path)
    }

    pub fn current(&self, sources: &Sources, categories: &Categories) -> bool {
        self.sources == *sources
            && self.categories.as_ref() == Some(categories)
            && crate::profiles::now().saturating_sub(self.downloaded) < REFRESH_INTERVAL
    }

    pub fn matches(&self, sources: &Sources, categories: &Categories) -> bool {
        self.sources == *sources
            && self.categories.as_ref().is_none_or(|saved| {
                categories.site.is_subset(&saved.site) && categories.ip.is_subset(&saved.ip)
            })
    }

    pub fn remove(&self, cache: &Path) {
        if let Ok(path) = self.path(cache) {
            remove_directory(&path);
        }
    }
}

pub struct Directory {
    pub path: PathBuf,
    keep: bool,
}

impl Directory {
    fn create(parent: &Path) -> Result<Self> {
        fs::create_dir_all(parent)?;
        let path = parent.join(crate::profiles::random_token()?);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&path)?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&path)?;
        Ok(Self { path, keep: false })
    }

    pub fn pack(&self, sources: Sources, categories: Categories) -> Result<Pack> {
        let id = self
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .context("Не найдено имя набора геоданных")?;
        Ok(Pack {
            id: id.into(),
            sources,
            downloaded: crate::profiles::now(),
            categories: Some(categories),
        })
    }

    pub fn retain(&self, categories: &Categories) -> Result<()> {
        for (name, codes) in NAMES.into_iter().zip([&categories.site, &categories.ip]) {
            let source = self.path.join(name);
            let filtered = self.path.join(format!("{name}.full"));
            filter_to_file(&mut File::open(&source)?, &filtered, codes)?;
            fs::rename(filtered, source)?;
        }
        Ok(())
    }

    pub fn keep(mut self) {
        self.keep = true;
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        if !self.keep {
            remove_directory(&self.path);
        }
    }
}

fn remove_directory(path: &Path) {
    for name in NAMES {
        let _ = fs::remove_file(path.join(name));
        let _ = fs::remove_file(path.join(format!("{name}.full")));
    }
    let _ = fs::remove_dir(path);
}

#[cfg(not(target_os = "android"))]
pub fn send(mut stream: impl Write, path: Option<&Path>) -> Result<()> {
    stream.write_all(&[u8::from(path.is_some())])?;
    if let Some(path) = path {
        for name in NAMES {
            let file =
                File::open(path.join(name)).context("Не удалось прочитать геоданные подписки")?;
            let size = file.metadata()?.len();
            ensure!(size <= MAX_FILE, "Некорректный размер базы геоданных");
            stream.write_all(&(size as u32).to_be_bytes())?;
            ensure!(
                io::copy(&mut file.take(size), &mut stream)? == size,
                "Файл геоданных изменился"
            );
        }
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
pub fn receive(mut stream: impl Read) -> Result<Option<Directory>> {
    let mut present = [0];
    stream.read_exact(&mut present)?;
    if present == [0] {
        return Ok(None);
    }
    ensure!(present == [1], "Некорректный запрос геоданных");
    let directory = Directory::create(&std::env::temp_dir())?;
    for name in NAMES {
        let mut length = [0; 4];
        stream.read_exact(&mut length)?;
        let size = u64::from(u32::from_be_bytes(length));
        ensure!(size <= MAX_FILE, "Некорректный размер базы геоданных");
        let mut file = File::create_new(directory.path.join(name))?;
        ensure!(
            io::copy(&mut (&mut stream).take(size), &mut file)? == size,
            "Не удалось передать геоданные"
        );
    }
    Ok(Some(directory))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{
        Engine,
        engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    };

    #[test]
    fn happ_routing_extracts_sources_and_categories_from_the_base64_header() {
        let raw = r#"{"Name":"Тест","Geoipurl":"https://example.com/geoip.dat","Geositeurl":"https://example.com/geosite.dat","LastUpdated":1790980208,"DirectSites":["geosite:whitelist@cn"],"proxyip":["!geoip:!de"],"BlockSites":["ext:geosite.dat:ads","full:example.net"]}"#;
        for (prefix, payload) in [
            ("happ://routing/add/", STANDARD.encode(raw)),
            ("happ://routing/onadd/", URL_SAFE_NO_PAD.encode(raw)),
        ] {
            let (sources, categories) = Sources::from_routing(Some(&format!("{prefix}{payload}")));
            assert_eq!(
                sources.site.as_deref(),
                Some("https://example.com/geosite.dat")
            );
            assert_eq!(sources.ip.as_deref(), Some("https://example.com/geoip.dat"));
            assert_eq!(sources.updated, Some(1790980208));
            let profile = crate::profiles::Profile {
                name: "Test".into(),
                config: serde_json::json!({
                    "dns": {"hosts": {"geosite:local@trusted": "127.0.0.1"}},
                    "routing": {"rules": [{"ip": ["geoip:private"]}]}
                }),
            };
            let categories = categories.with_profiles(&[profile]);
            assert_eq!(
                categories.site,
                ["ADS", "LOCAL", "WHITELIST"].map(String::from).into()
            );
            assert_eq!(categories.ip, ["DE", "PRIVATE"].map(String::from).into());
        }
    }

    #[test]
    fn only_overridden_categories_require_a_pack() {
        let mut categories = Categories::default();
        let sources = Sources {
            site: Some("https://example.invalid/site".into()),
            ..Sources::default()
        };
        assert!(!sources.needed_for(&categories));
        categories.insert("geoip:private");
        assert!(!sources.needed_for(&categories));
        categories.insert("geosite:ads");
        assert!(sources.needed_for(&categories));
        assert!(!Sources::default().needed_for(&categories));
    }

    #[test]
    fn staging_skips_unused_sources_and_preserves_the_helper_file_pair() -> Result<()> {
        let bundled = Directory::create(&std::env::temp_dir())?;
        let us = b"\x0a\x04\x0a\x02US";
        let de = b"\x0a\x04\x0a\x02DE";
        fs::write(bundled.path.join("geoip.dat"), [us.as_slice(), de].concat())?;
        let sources = Sources {
            site: Some("unused".into()),
            ..Sources::default()
        };
        let mut categories = Categories::default();
        categories.insert("geoip:de");
        let staged = sources.stage(&bundled.path, &bundled.path, &categories)?;
        assert_eq!(fs::read(staged.path.join("geoip.dat"))?, de);
        assert!(fs::read(staged.path.join("geosite.dat"))?.is_empty());
        staged.retain(&Categories::default())?;
        assert_eq!(fs::read_dir(&staged.path)?.count(), 2);
        assert!(fs::read(staged.path.join("geoip.dat"))?.is_empty());
        Ok(())
    }

    #[test]
    fn filters_protobuf_records_without_reencoding_their_contents() -> Result<()> {
        let kept = b"\x0a\x09\x0a\x02DE\x12\x01\x00\x18\x01";
        let skipped = b"\x0a\x07\x0a\x02US\x12\x01\x00";
        let full = [skipped.as_slice(), kept.as_slice()].concat();
        let mut output = Vec::new();
        let codes = BTreeSet::from(["DE".into()]);
        filter_entries(full.as_slice(), &mut output, &codes)?;
        assert_eq!(output, kept);
        output.clear();
        filter_entries(full.as_slice(), &mut output, &BTreeSet::new())?;
        assert!(output.is_empty());
        assert!(filter_entries(&full[..full.len() - 1], &mut output, &codes).is_err());
        Ok(())
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn helper_receives_the_two_assets_by_name() -> Result<()> {
        let source = Directory::create(&std::env::temp_dir())?;
        fs::write(source.path.join(NAMES[0]), NAMES[0])?;
        fs::write(source.path.join(NAMES[1]), [])?;
        let mut wire = Vec::new();
        send(&mut wire, Some(&source.path))?;
        let received = receive(wire.as_slice())?.context("geodata expected")?;
        for name in NAMES {
            assert_eq!(
                fs::read(received.path.join(name))?,
                fs::read(source.path.join(name))?
            );
        }
        Ok(())
    }
}
