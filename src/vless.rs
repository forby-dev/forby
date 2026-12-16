use std::collections::HashMap;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};

pub(crate) fn parse_uri(uri: &str) -> Result<(String, Value)> {
    let uri = uri.trim();
    let (scheme, rest) = uri
        .split_once("://")
        .context("Ссылка должна начинаться с vless://")?;
    ensure!(
        scheme.eq_ignore_ascii_case("vless"),
        "Поддерживаются только ссылки vless://"
    );
    let (rest, fragment) = match rest.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (rest, None),
    };
    let (authority, query) = match rest.split_once('?') {
        Some((authority, query)) => (authority, Some(query)),
        None => (rest, None),
    };
    let (userinfo, hostport) = authority
        .rsplit_once('@')
        .context("В ссылке vless:// не указан UUID")?;
    let id = percent_decode(userinfo).trim().to_owned();
    ensure!(!id.is_empty(), "В ссылке vless:// не указан UUID");
    let (address, port) = split_host_port(hostport)?;
    let params = parse_query(query);

    let network = match param(&params, "type")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "" | "tcp" | "raw" => "raw",
        "ws" | "websocket" => "ws",
        "grpc" => "grpc",
        "kcp" | "mkcp" => "kcp",
        "xhttp" | "splithttp" => "xhttp",
        "httpupgrade" => "httpupgrade",
        other => bail!("Неподдерживаемый тип транспорта в vless://: {other}"),
    };

    let mut stream = Map::new();
    stream.insert("network".into(), json!(network));
    let security = param(&params, "security")
        .unwrap_or("none")
        .to_ascii_lowercase();
    match security.as_str() {
        "" | "none" => {}
        "tls" => {
            stream.insert("security".into(), json!("tls"));
            let mut tls = Map::new();
            let sni = param(&params, "sni").unwrap_or(address.as_str());
            tls.insert("serverName".into(), json!(sni));
            tls.insert(
                "fingerprint".into(),
                json!(param(&params, "fp").unwrap_or("chrome")),
            );
            if let Some(alpn) = param(&params, "alpn") {
                let alpn: Vec<_> = alpn
                    .split(',')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .collect();
                if !alpn.is_empty() {
                    tls.insert("alpn".into(), json!(alpn));
                }
            }
            for (query, field) in [
                ("ech", "echConfigList"),
                ("pcs", "pinnedPeerCertSha256"),
                ("vcn", "verifyPeerCertByName"),
            ] {
                if let Some(value) = param(&params, query) {
                    tls.insert(field.into(), json!(value));
                }
            }
            stream.insert("tlsSettings".into(), Value::Object(tls));
        }
        "reality" => {
            let password =
                param(&params, "pbk").context("В ссылке REALITY не указан публичный ключ pbk")?;
            stream.insert("security".into(), json!("reality"));
            let mut reality = Map::new();
            let sni = param(&params, "sni").unwrap_or(address.as_str());
            reality.insert("serverName".into(), json!(sni));
            reality.insert(
                "fingerprint".into(),
                json!(param(&params, "fp").unwrap_or("chrome")),
            );
            reality.insert("password".into(), json!(password));
            if let Some(sid) = param(&params, "sid") {
                reality.insert("shortId".into(), json!(sid));
            }
            if let Some(spider) = param(&params, "spx") {
                reality.insert("spiderX".into(), json!(spider));
            }
            if let Some(verify) = param(&params, "pqv") {
                reality.insert("mldsa65Verify".into(), json!(verify));
            }
            stream.insert("realitySettings".into(), Value::Object(reality));
        }
        "xtls" => bail!("Устаревший тип защиты xtls не поддерживается Xray"),
        other => bail!("Неподдерживаемый тип защиты в vless://: {other}"),
    }

    match network {
        "ws" | "httpupgrade" => {
            let mut settings = Map::new();
            settings.insert("path".into(), json!(param(&params, "path").unwrap_or("/")));
            if let Some(host) = param(&params, "host") {
                settings.insert("host".into(), json!(host));
            }
            let key = if network == "ws" {
                "wsSettings"
            } else {
                "httpupgradeSettings"
            };
            stream.insert(key.into(), Value::Object(settings));
        }
        "grpc" => {
            let mut settings = Map::new();
            if let Some(service) = param(&params, "serviceName").or_else(|| param(&params, "path"))
            {
                settings.insert("serviceName".into(), json!(service));
            }
            if let Some(authority) = param(&params, "authority") {
                settings.insert("authority".into(), json!(authority));
            }
            if param(&params, "mode").is_some_and(|mode| mode.eq_ignore_ascii_case("multi")) {
                settings.insert("multiMode".into(), json!(true));
            }
            if !settings.is_empty() {
                stream.insert("grpcSettings".into(), Value::Object(settings));
            }
        }
        "xhttp" => {
            let mut settings = Map::new();
            settings.insert("path".into(), json!(param(&params, "path").unwrap_or("/")));
            if let Some(host) = param(&params, "host") {
                settings.insert("host".into(), json!(host));
            }
            if let Some(mode) = param(&params, "mode") {
                settings.insert("mode".into(), json!(mode));
            }
            if let Some(extra) = param(&params, "extra")
                && let Ok(value) = serde_json::from_str::<Value>(extra)
                && value.is_object()
            {
                settings.insert("extra".into(), value);
            }
            stream.insert("xhttpSettings".into(), Value::Object(settings));
        }
        "kcp" => {
            let mut settings = Map::new();
            if let Some(header) = param(&params, "headerType") {
                settings.insert("header".into(), json!({ "type": header }));
            }
            if let Some(seed) = param(&params, "seed") {
                settings.insert("seed".into(), json!(seed));
            }
            for key in ["mtu", "tti"] {
                if let Some(value) = param(&params, key).and_then(|value| value.parse::<u32>().ok())
                {
                    settings.insert(key.into(), json!(value));
                }
            }
            if !settings.is_empty() {
                stream.insert("kcpSettings".into(), Value::Object(settings));
            }
        }
        _ => {}
    }

    let mut settings = Map::new();
    settings.insert("address".into(), json!(address));
    settings.insert("port".into(), json!(port));
    settings.insert("id".into(), json!(id));
    settings.insert(
        "encryption".into(),
        json!(param(&params, "encryption").unwrap_or("none")),
    );
    if let Some(flow) = param(&params, "flow") {
        settings.insert("flow".into(), json!(flow));
    }

    let outbound = json!({
        "tag": "proxy",
        "protocol": "vless",
        "settings": Value::Object(settings),
        "streamSettings": Value::Object(stream),
    });
    let name = fragment
        .map(percent_decode)
        .map(|name| clean_name(&name))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| format!("{address}:{port}"));
    Ok((name, json!({ "outbounds": [outbound] })))
}

fn split_host_port(value: &str) -> Result<(String, u16)> {
    let value = value.trim().trim_end_matches('/');
    ensure!(
        !value.is_empty(),
        "В ссылке vless:// не указан адрес сервера"
    );
    let (host, port) = if let Some(rest) = value.strip_prefix('[') {
        let (host, rest) = rest
            .split_once(']')
            .context("Некорректный IPv6-адрес в ссылке vless://")?;
        let port = rest
            .strip_prefix(':')
            .context("В ссылке vless:// не указан порт")?;
        (host, port)
    } else {
        let (host, port) = value
            .rsplit_once(':')
            .context("В ссылке vless:// не указан порт")?;
        (host, port)
    };
    let host = percent_decode(host.trim());
    ensure!(
        !host.is_empty()
            && !host.chars().any(|ch| ch.is_control() || ch.is_whitespace())
            && !host.contains(['/', '?', '#', '@', '[', ']']),
        "Некорректный адрес сервера в ссылке vless://"
    );
    let port = port
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|&port| port != 0)
        .context("Некорректный порт в ссылке vless://")?;
    Ok((host, port))
}

fn parse_query(query: Option<&str>) -> HashMap<String, String> {
    let mut params = HashMap::new();
    let Some(query) = query else {
        return params;
    };
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode(key).to_ascii_lowercase();
        if key.is_empty() || params.contains_key(&key) {
            continue;
        }
        params.insert(key, percent_decode(value));
    }
    params
}

fn param<'a>(params: &'a HashMap<String, String>, name: &str) -> Option<&'a str> {
    params
        .get(&name.to_ascii_lowercase())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            decoded.push(high * 16 + low);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn clean_name(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(120)
        .collect::<String>()
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vless_reality_vision_uri() -> Result<()> {
        let (name, config) = parse_uri(
            "vless://11111111-2222-3333-4444-555555555555@example.com:443?type=tcp&security=reality&sni=www.example.com&fp=chrome&pbk=abcdef123456&sid=12ab&spx=%2F&flow=xtls-rprx-vision&encryption=none#My%20Server",
        )?;
        assert_eq!(name, "My Server");
        let outbound = &config["outbounds"][0];
        assert_eq!(outbound["protocol"], "vless");
        assert_eq!(outbound["settings"]["address"], "example.com");
        assert_eq!(outbound["settings"]["port"], 443);
        assert_eq!(
            outbound["settings"]["id"],
            "11111111-2222-3333-4444-555555555555"
        );
        assert_eq!(outbound["settings"]["encryption"], "none");
        assert_eq!(outbound["settings"]["flow"], "xtls-rprx-vision");
        let stream = &outbound["streamSettings"];
        assert_eq!(stream["network"], "raw");
        assert_eq!(stream["security"], "reality");
        assert_eq!(stream["realitySettings"]["serverName"], "www.example.com");
        assert_eq!(stream["realitySettings"]["fingerprint"], "chrome");
        assert_eq!(stream["realitySettings"]["password"], "abcdef123456");
        assert_eq!(stream["realitySettings"]["shortId"], "12ab");
        assert_eq!(stream["realitySettings"]["spiderX"], "/");
        Ok(())
    }

    #[test]
    fn parses_vless_ws_tls_uri_with_ipv6_and_alpn() -> Result<()> {
        let (name, config) = parse_uri(
            "vless://uuid@[2001:db8::1]:8443?type=ws&security=tls&sni=cdn.example.com&host=cdn.example.com&path=%2Fws%3Fed%3D2048&alpn=h2%2Chttp%2F1.1&fp=firefox#WS",
        )?;
        assert_eq!(name, "WS");
        let outbound = &config["outbounds"][0];
        assert_eq!(outbound["settings"]["address"], "2001:db8::1");
        assert_eq!(outbound["settings"]["port"], 8443);
        let stream = &outbound["streamSettings"];
        assert_eq!(stream["network"], "ws");
        assert_eq!(stream["security"], "tls");
        assert_eq!(stream["tlsSettings"]["serverName"], "cdn.example.com");
        assert_eq!(stream["tlsSettings"]["fingerprint"], "firefox");
        assert_eq!(stream["tlsSettings"]["alpn"], json!(["h2", "http/1.1"]));
        assert_eq!(stream["wsSettings"]["path"], "/ws?ed=2048");
        assert_eq!(stream["wsSettings"]["host"], "cdn.example.com");
        Ok(())
    }

    #[test]
    fn parses_vless_grpc_xhttp_and_kcp_transports() -> Result<()> {
        let (_, config) = parse_uri(
            "vless://uuid@grpc.example.com:443?type=grpc&security=tls&serviceName=svc&mode=multi&authority=auth.example.com",
        )?;
        let stream = &config["outbounds"][0]["streamSettings"];
        assert_eq!(stream["network"], "grpc");
        assert_eq!(stream["grpcSettings"]["serviceName"], "svc");
        assert_eq!(stream["grpcSettings"]["authority"], "auth.example.com");
        assert_eq!(stream["grpcSettings"]["multiMode"], true);

        let extra = "%7B%22xPaddingBytes%22%3A%22100-200%22%7D";
        let (_, config) = parse_uri(&format!(
            "vless://uuid@xhttp.example.com:443?type=xhttp&security=tls&path=%2Fx&host=cdn.example.com&mode=stream-up&extra={extra}"
        ))?;
        let stream = &config["outbounds"][0]["streamSettings"];
        assert_eq!(stream["network"], "xhttp");
        assert_eq!(stream["xhttpSettings"]["path"], "/x");
        assert_eq!(stream["xhttpSettings"]["host"], "cdn.example.com");
        assert_eq!(stream["xhttpSettings"]["mode"], "stream-up");
        assert_eq!(stream["xhttpSettings"]["extra"]["xPaddingBytes"], "100-200");

        let (_, config) = parse_uri(
            "vless://uuid@kcp.example.com:443?type=kcp&headerType=wireguard&seed=abc&mtu=1400",
        )?;
        let stream = &config["outbounds"][0]["streamSettings"];
        assert_eq!(stream["network"], "kcp");
        assert_eq!(stream["kcpSettings"]["header"]["type"], "wireguard");
        assert_eq!(stream["kcpSettings"]["seed"], "abc");
        assert_eq!(stream["kcpSettings"]["mtu"], 1400);
        Ok(())
    }

    #[test]
    fn accepts_trailing_slash_before_vless_query() -> Result<()> {
        let (name, config) =
            parse_uri("vless://uuid@example.com:443/?type=raw&security=none#Slash")?;
        assert_eq!(name, "Slash");
        assert_eq!(config["outbounds"][0]["settings"]["address"], "example.com");
        assert_eq!(config["outbounds"][0]["settings"]["port"], 443);
        assert_eq!(config["outbounds"][0]["streamSettings"]["network"], "raw");
        Ok(())
    }

    #[test]
    fn rejects_invalid_vless_uris() {
        for uri in [
            "https://example.com/sub",
            "vless://example.com:443",
            "vless://uuid@example.com",
            "vless://uuid@example.com:70000",
            "vless://uuid@example.com:443?type=http",
            "vless://uuid@example.com:443?security=reality",
            "vless://uuid@example.com:443?security=xtls",
        ] {
            assert!(parse_uri(uri).is_err(), "expected error for {uri}");
        }
    }
}
