use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub const HTTP_PORT: u16 = 17890;
pub const SOCKS_PORT: u16 = 17891;
#[cfg(not(target_os = "android"))]
pub const HTTP_ADDRESS: &str = "127.0.0.1:17890";
pub const TUN_DNS: &str = "10.255.253.2";
pub const TUN_DNS_V6: &str = "fdfe:dcba:9876::2";
const TUN_V4: &str = "10.255.253.1";
const TUN_V6: &str = "fdfe:dcba:9876::1";
const FALLBACK_DNS: &str = "https://1.1.1.1/dns-query";

const HTTP_TAG: &str = "forby-http";
const SOCKS_TAG: &str = "forby-socks";
const TUN_TAG: &str = "forby-tun";
const DNS_TAG: &str = "forby-dns";
pub(crate) const USER_INBOUNDS: [&str; 3] = [HTTP_TAG, SOCKS_TAG, TUN_TAG];

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Mode {
    Proxy,
    Tun,
    #[cfg(not(target_os = "android"))]
    TunProxy,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Proxy => "Прокси",
            Self::Tun => "TUN",
            #[cfg(not(target_os = "android"))]
            Self::TunProxy => "TUN+Прокси",
        }
    }

    fn uses_tun(self) -> bool {
        self != Self::Proxy
    }

    pub fn uses_proxy(self) -> bool {
        self != Self::Tun
    }

    #[cfg(not(target_os = "android"))]
    pub fn helper_arg(self) -> &'static str {
        match self {
            Self::Proxy => "proxy",
            Self::Tun => "TUN",
            Self::TunProxy => "tun-proxy",
        }
    }

    #[cfg(not(target_os = "android"))]
    pub fn from_helper_arg(arg: &str) -> Option<Self> {
        [Self::Proxy, Self::Tun, Self::TunProxy]
            .into_iter()
            .find(|mode| mode.helper_arg() == arg)
    }
}

#[cfg(not(target_os = "android"))]
pub fn outbound_description(profile: &Value) -> String {
    let outbound = &profile["outbounds"][0];
    let stream = &outbound["streamSettings"];
    [
        &outbound["protocol"],
        &stream["network"],
        &stream["security"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .filter(|value| !value.is_empty() && *value != "none")
    .collect::<Vec<_>>()
    .join(" ")
}

pub fn validate(profile: &Value) -> Result<()> {
    let outbounds = profile
        .get("outbounds")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
        .context("Нет исходящих подключений Xray")?;
    for outbound in outbounds {
        let protocol = outbound
            .get("protocol")
            .and_then(Value::as_str)
            .unwrap_or_default();
        ensure!(
            matches!(
                protocol,
                "vless"
                    | "vmess"
                    | "trojan"
                    | "shadowsocks"
                    | "wireguard"
                    | "hysteria"
                    | "masque"
                    | "socks"
                    | "http"
                    | "freedom"
                    | "blackhole"
                    | "dns"
                    | "loopback"
            ),
            "Профиль использует неподдерживаемый тип исходящего подключения"
        );
        ensure!(
            outbound.get("tag").and_then(Value::as_str) != Some(DNS_TAG),
            "Профиль использует зарезервированный тег DNS"
        );
    }
    for field in [
        "outbounds",
        "routing",
        "dns",
        "fakedns",
        "observatory",
        "burstObservatory",
    ] {
        if let Some(value) = profile.get(field) {
            reject_local_files(value)?;
        }
    }
    if let Some(routing) = profile.get("routing").filter(|value| !value.is_null()) {
        ensure!(routing.is_object(), "Некорректные правила маршрутизации");
        ensure!(
            routing
                .get("rules")
                .is_none_or(|rules| rules.is_null() || rules.is_array()),
            "Некорректные правила маршрутизации"
        );
    }
    ensure!(
        profile
            .get("dns")
            .is_none_or(|dns| dns.is_null() || dns.is_object()),
        "Некорректная конфигурация DNS"
    );
    Ok(())
}

fn reject_local_files(value: &Value) -> Result<()> {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                let key = key.to_ascii_lowercase();
                ensure!(
                    !(key.ends_with("file") || key.ends_with("path") && key != "path"),
                    "Профиль ссылается на локальный файл"
                );
                reject_local_files(value)?;
            }
        }
        Value::Array(values) => {
            for item in values {
                reject_local_files(item)?;
            }
        }
        Value::String(value) => {
            let normalized = value.trim_start_matches('!').to_ascii_lowercase();
            let prefix = normalized.split(':').next().unwrap_or_default();
            ensure!(
                !(matches!(
                    prefix,
                    "ext" | "ext-ip" | "ext-site" | "ext-domain" | "file"
                ) && normalized.contains(':'))
                    || crate::geodata::external_category(value).is_some(),
                "Профиль ссылается на локальный файл"
            );
        }
        _ => {}
    }
    Ok(())
}

pub fn build(profile: &Value, mode: Mode) -> Result<Value> {
    validate(profile)?;
    let originals = profile.get("inbounds").and_then(Value::as_array);
    let mut inbounds = Vec::new();
    if mode.uses_proxy() {
        inbounds.extend([
            json!({ "tag": HTTP_TAG, "listen": "127.0.0.1", "port": HTTP_PORT, "protocol": "http", "sniffing": sniffing() }),
            json!({ "tag": SOCKS_TAG, "listen": "127.0.0.1", "port": SOCKS_PORT, "protocol": "socks", "settings": {"udp": true}, "sniffing": sniffing() }),
        ]);
    }
    if mode.uses_tun() {
        inbounds.push(tun_inbound(std::env::consts::OS));
    }
    let mut result = json!({
        "log": { "loglevel": "warning", "access": "none" },
        "inbounds": inbounds,
        "outbounds": profile["outbounds"],
    });
    for key in [
        "routing",
        "dns",
        "fakedns",
        "observatory",
        "burstObservatory",
    ] {
        if let Some(value) = profile.get(key).filter(|value| !value.is_null()) {
            result[key] = value.clone();
        }
    }
    if let Some(rules) = result
        .get_mut("routing")
        .and_then(|routing| routing.get_mut("rules"))
        .and_then(Value::as_array_mut)
    {
        for rule in rules {
            let Some(tags) = rule.get_mut("inboundTag").and_then(Value::as_array_mut) else {
                continue;
            };
            let mut include_tun = false;
            for tag in tags.iter_mut() {
                let protocol = originals
                    .into_iter()
                    .flatten()
                    .find(|inbound| inbound.get("tag") == Some(tag))
                    .and_then(|inbound| inbound.get("protocol"))
                    .and_then(Value::as_str);
                include_tun |=
                    mode.uses_tun() && matches!(protocol, Some("http" | "socks" | "tun"));
                let replacement = match protocol {
                    Some("http") if mode.uses_proxy() => Some(HTTP_TAG),
                    Some("socks") if mode.uses_proxy() => Some(SOCKS_TAG),
                    Some("http" | "socks" | "tun") if mode.uses_tun() => Some(TUN_TAG),
                    _ => None,
                };
                if let Some(replacement) = replacement {
                    *tag = json!(replacement);
                }
            }
            if include_tun && !tags.iter().any(|tag| tag == TUN_TAG) {
                tags.push(json!(TUN_TAG));
            }
        }
    }
    if mode.uses_tun() {
        if result["dns"]["servers"]
            .as_array()
            .is_none_or(Vec::is_empty)
        {
            result["dns"]["servers"] = json!([FALLBACK_DNS]);
        }
        if cfg!(any(target_os = "linux", target_os = "android"))
            && let Some(servers) = result["dns"]["servers"].as_array_mut()
        {
            for server in servers {
                if server.as_str() == Some("localhost") {
                    *server = json!(FALLBACK_DNS);
                } else if server.get("address").and_then(Value::as_str) == Some("localhost") {
                    server["address"] = json!(FALLBACK_DNS);
                }
            }
        }
        result["outbounds"]
            .as_array_mut()
            .context("Нет исходящих подключений Xray")?
            .push(json!({ "tag": DNS_TAG, "protocol": "dns" }));
        prepend_rule(
            &mut result,
            json!({
                "type": "field", "inboundTag": [TUN_TAG], "ip": [TUN_DNS, TUN_DNS_V6],
                "port": "53", "outboundTag": DNS_TAG
            }),
        )?;
    }
    Ok(result)
}

pub fn for_latency(profile: &Value, port: u16) -> Result<Value> {
    let mut result = build(profile, Mode::Proxy)?;
    result["inbounds"]
        .as_array_mut()
        .expect("local inbounds")
        .truncate(1);
    result["inbounds"][0]["port"] = json!(port);
    let outbounds = result["outbounds"]
        .as_array_mut()
        .context("Нет исходящих подключений Xray")?;
    // A direct route must never count as a successful server check.
    let server = outbounds
        .iter_mut()
        .find(|outbound| {
            !matches!(
                outbound["protocol"].as_str(),
                Some("freedom" | "blackhole" | "dns" | "loopback")
            )
        })
        .context("В профиле нет внешнего сервера для проверки")?;
    let tag = match server
        .get("tag")
        .and_then(Value::as_str)
        .filter(|tag| !tag.is_empty())
    {
        Some(tag) => tag.to_owned(),
        None => {
            let tag = format!("forby-ping-{}", crate::profiles::random_token()?);
            server["tag"] = json!(&tag);
            tag
        }
    };
    ensure!(
        outbounds
            .iter()
            .filter(|outbound| outbound["tag"] == tag)
            .count()
            == 1,
        "У нескольких исходящих подключений одинаковый тег"
    );
    prepend_rule(
        &mut result,
        json!({"type": "field", "inboundTag": [HTTP_TAG], "outboundTag": tag}),
    )?;
    Ok(result)
}

pub(crate) fn prepend_rule(config: &mut Value, rule: Value) -> Result<()> {
    let rules = &mut config["routing"]["rules"];
    if rules.is_null() {
        *rules = json!([]);
    }
    rules
        .as_array_mut()
        .context("Некорректные правила маршрутизации")?
        .insert(0, rule);
    Ok(())
}

fn sniffing() -> Value {
    json!({ "enabled": true, "destOverride": ["http", "tls", "quic", "fakedns"], "routeOnly": true })
}

fn tun_inbound(target_os: &str) -> Value {
    let mut settings = json!({
        "mtu": 1500,
        "gateway": [format!("{TUN_V4}/30"), format!("{TUN_V6}/126")]
    });
    if target_os == "android" {
        // Android provides the TUN descriptor. An empty name makes Xray query
        // interfaces through netlink, which can fail in the app sandbox.
        settings["name"] = json!("Forby");
    } else {
        settings["autoSystemRoutingTable"] = json!(["0.0.0.0/0", "::/0"]);
        settings["autoOutboundsInterface"] = json!("auto");
    }
    if target_os == "windows" {
        settings["name"] = json!("Ethernet 3");
        settings["desc"] = json!("Ethernet Adapter");
        settings["dns"] = json!([TUN_DNS, TUN_DNS_V6]);
        settings["autoSystemWfpBlockLeak"] = json!(["dns", "misconfigtun"]);
    }
    if target_os == "linux" {
        settings["autoSystemDnsToGateway"] = json!(true);
    }
    json!({ "tag": TUN_TAG, "protocol": "tun", "settings": settings, "sniffing": sniffing() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_tun_supplies_name_without_requesting_system_routes() {
        let inbound = tun_inbound("android");
        let settings = &inbound["settings"];
        assert_eq!(settings["name"], "Forby");
        assert!(settings.get("autoSystemRoutingTable").is_none());
        assert!(settings.get("autoOutboundsInterface").is_none());
    }

    #[test]
    fn windows_tun_uses_neutral_system_names() {
        let inbound = tun_inbound("windows");
        assert_eq!(inbound["settings"]["name"], "Ethernet 3");
        assert_eq!(inbound["settings"]["desc"], "Ethernet Adapter");
    }

    #[test]
    fn latency_cannot_succeed_through_a_direct_outbound() -> Result<()> {
        let mut profile = json!({"outbounds": [
            {"protocol": "freedom", "tag": "direct"},
            {"protocol": "blackhole", "tag": "block"}
        ]});
        assert!(for_latency(&profile, 23456).is_err());
        profile["outbounds"]
            .as_array_mut()
            .unwrap()
            .push(json!({"protocol": "wireguard", "tag": "server"}));
        let probe = for_latency(&profile, 23456)?;
        assert_eq!(probe["routing"]["rules"][0]["outboundTag"], "server");
        assert_eq!(
            probe["routing"]["rules"][0]["inboundTag"],
            json!([HTTP_TAG])
        );
        profile["outbounds"][2]["tag"] = json!("direct");
        assert!(for_latency(&profile, 23456).is_err());
        Ok(())
    }

    #[test]
    fn latency_config_uses_a_separate_http_port_and_the_primary_outbound() -> Result<()> {
        let profile = json!({
            "outbounds": [{"protocol": "vless"}, {"protocol": "freedom", "tag": "direct"}],
            "routing": {"rules": [{"type": "field", "port": "443", "outboundTag": "direct"}]}
        });
        let probe = for_latency(&profile, 23456)?;
        assert_eq!(probe["inbounds"].as_array().unwrap().len(), 1);
        assert_eq!(probe["inbounds"][0]["port"], 23456);
        assert_eq!(
            probe["routing"]["rules"][0]["outboundTag"],
            probe["outbounds"][0]["tag"]
        );
        assert_eq!(probe["routing"]["rules"][1]["outboundTag"], "direct");
        Ok(())
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn combined_mode_preserves_proxy_routing_and_adds_tun_dns() -> Result<()> {
        let profile = json!({
            "inbounds": [{"tag":"old-http","protocol":"http"},{"tag":"old-socks","protocol":"socks"}],
            "outbounds": [{"protocol":"freedom","tag":"direct"}],
            "routing":{"rules":[{"inboundTag":["old-http","old-socks"],"outboundTag":"direct"}]}
        });
        let combined = build(&profile, Mode::TunProxy)?;
        assert_eq!(combined["inbounds"][0]["listen"], "127.0.0.1");
        assert_eq!(combined["inbounds"][1]["listen"], "127.0.0.1");
        assert_eq!(combined["inbounds"][2]["protocol"], "tun");
        assert_eq!(
            combined["routing"]["rules"][0]["inboundTag"],
            json!([TUN_TAG])
        );
        assert_eq!(
            combined["routing"]["rules"][0]["ip"],
            json!([TUN_DNS, TUN_DNS_V6])
        );
        assert_eq!(
            combined["routing"]["rules"][1]["inboundTag"],
            json!([HTTP_TAG, SOCKS_TAG, TUN_TAG])
        );
        Ok(())
    }
}
