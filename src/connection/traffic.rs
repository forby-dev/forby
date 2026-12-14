use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::Read,
    net::{Ipv4Addr, TcpListener},
    time::Duration,
};

// The metrics handler also provides profiling routes. Never give it a public
// listener. Only a separate, authenticated HTTP inbound routes to this tag.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Meter {
    port: u16,
    secret: String,
}

impl Meter {
    pub(super) fn new() -> Result<Self> {
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
            .local_addr()?
            .port();
        Ok(Self {
            port,
            secret: crate::profiles::random_token()?,
        })
    }

    pub(super) fn configure(&self, config: &mut Value) -> Result<()> {
        ensure!(
            self.port >= 1024
                && self.secret.len() == 48
                && self.secret.bytes().all(|c| c.is_ascii_hexdigit()),
            "Некорректные параметры статистики"
        );
        let tag = format!("meter-{}", crate::profiles::random_token()?);
        config["stats"] = json!({});
        config["policy"] =
            json!({"system":{"statsInboundUplink":true,"statsInboundDownlink":true}});
        config["metrics"] = json!({"tag":tag});
        config["inbounds"]
            .as_array_mut()
            .context("Нет входов Xray")?
            .push(json!({
            "tag":"forby-meter","listen":"127.0.0.1","port":self.port,"protocol":"http",
            "settings":{"allowTransparent":true,"accounts":[{"user":"forby","pass":self.secret}]}
            }));
        crate::config::prepend_rule(
            config,
            json!({"type":"field","inboundTag":["forby-meter"],"outboundTag":tag}),
        )
    }

    pub(crate) fn read(&self) -> Result<[u64; 2]> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let auth = STANDARD.encode(format!("forby:{}", self.secret));
        let response = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_millis(650)))
            .build()
            .new_agent()
            .get(&format!("http://127.0.0.1:{}/debug/vars", self.port))
            .header("Proxy-Authorization", format!("Basic {auth}"))
            .call()?;
        let value: Value =
            serde_json::from_reader(response.into_body().into_reader().take(512 * 1024))?;
        totals(&value["stats"]["inbound"])
    }
}

fn totals(inbounds: &Value) -> Result<[u64; 2]> {
    let mut total = [0u64; 2];
    let mut found = false;
    for tag in crate::config::USER_INBOUNDS {
        let Some(values) = inbounds.get(tag) else {
            continue;
        };
        for (sum, key) in total.iter_mut().zip(["downlink", "uplink"]) {
            *sum = sum.saturating_add(values[key].as_u64().context("Нет данных Xray")?);
        }
        found = true;
    }
    ensure!(found, "Нет счётчиков Xray");
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excludes_metrics_traffic() {
        assert_eq!(totals(&json!({"forby-http":{"downlink":4,"uplink":3},"forby-socks":{"downlink":6,"uplink":7},"forby-tun":{"downlink":10,"uplink":2},"forby-meter":{"downlink":200,"uplink":199}})).unwrap(),[20,12]);
        assert!(totals(&json!({})).is_err());
    }

    #[test]
    #[ignore = "requires FORBY_TEST_XRAY pointing to the bundled executable"]
    fn local_xray_metrics() -> Result<()> {
        use std::process::{Command, Stdio};
        use std::thread;
        let meter = Meter::new()?;
        let mut config = crate::config::build(
            &json!({"outbounds":[{"protocol":"freedom"}]}),
            crate::config::Mode::Proxy,
        )?;
        for inbound in config["inbounds"].as_array_mut().unwrap() {
            inbound["port"] = json!(
                TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
                    .local_addr()?
                    .port()
            );
        }
        meter.configure(&mut config)?;
        let mut core = crate::connection::Core::start_session(
            config.clone(),
            crate::config::Mode::Proxy,
            Command::new(std::env::var("FORBY_TEST_XRAY")?)
                .args(["run", "-format", "json", "-c", "stdin:"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        )?;
        let mut wrong = meter.clone();
        wrong.secret = crate::profiles::random_token()?;
        ensure!(wrong.read().is_err(), "unexpected access to counters");
        let before = meter.read()?;
        ensure!(meter.read()? == before, "meter counts its own requests");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let proxy = ureq::Proxy::new(&format!(
            "http://127.0.0.1:{}",
            config["inbounds"][0]["port"]
        ))?;
        let client = ureq::Agent::config_builder()
            .proxy(Some(proxy))
            .timeout_global(Some(Duration::from_secs(3)))
            .build()
            .new_agent();
        thread::spawn(move || {
            use std::io::Write;
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.read(&mut [0; 2048]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ntest");
            }
        });
        ensure!(
            client
                .get(&format!("http://{address}/"))
                .call()?
                .body_mut()
                .read_to_string()?
                == "test"
        );
        thread::sleep(Duration::from_millis(100));
        let after = meter.read()?;
        ensure!(
            after[0] > before[0] && after[1] > before[1],
            "missing traffic {before:?} {after:?}"
        );
        let mut requests = crate::statistics::Counts::default();
        core.finish(&mut requests)?;
        assert_eq!(requests.direct, 1);
        assert_eq!(requests.total(), 1);
        Ok(())
    }
}
