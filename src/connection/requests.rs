use std::collections::HashMap;

use anyhow::Result;
use serde_json::{Value, json};

use crate::{config::USER_INBOUNDS, profiles, statistics::Counts};

pub(super) struct Routes(HashMap<String, Route>);

enum Route {
    Proxy,
    Block,
    Direct,
}

impl Routes {
    pub fn configure(config: &mut Value) -> Result<Self> {
        // Xray omits the entire route suffix when the default outbound has no tag.
        // Change only the runtime config. Access records stay in the stdout pipe.
        config["log"]["access"] = json!("");
        let default = &mut config["outbounds"][0];
        if default["tag"].as_str().is_none_or(str::is_empty) {
            default["tag"] = json!(format!("forby-default-{}", profiles::random_token()?));
        }
        let mut routes = HashMap::new();
        for outbound in config["outbounds"].as_array().into_iter().flatten() {
            let Some(tag) = outbound["tag"].as_str() else {
                continue;
            };
            let route = match outbound["protocol"].as_str() {
                Some("freedom") => Route::Direct,
                Some("blackhole") => Route::Block,
                Some("dns" | "loopback") | None => continue,
                Some(_) => Route::Proxy,
            };
            routes.insert(tag.to_owned(), route);
        }
        Ok(Self(routes))
    }

    pub fn request(&self, line: &str) -> Option<Counts> {
        // Both explicit rules (->) and the default route (>>) are accepted by
        // Xray, even when the selected handler is a blackhole.
        let (_, destination) = line.split_once(" accepted ")?;
        let (_, route) = destination.strip_suffix(']')?.split_once(" [")?;
        let (inbound, rest) = route.split_once(' ')?;
        let (arrow, tag) = rest.split_once(' ')?;
        if !USER_INBOUNDS.contains(&inbound) || !matches!(arrow, "->" | ">>" | "=>") {
            return None;
        }
        let mut counts = Counts::default();
        match self.0.get(tag)? {
            Route::Proxy => counts.proxied = 1,
            Route::Block => counts.blocked = 1,
            Route::Direct => counts.direct = 1,
        }
        Some(counts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{self, Mode};

    #[test]
    fn counts_user_routes_by_protocol_and_skips_internal_traffic() -> Result<()> {
        let profile = json!({"outbounds":[
            {"protocol":"vless", "tag":"direct"},
            {"protocol":"blackhole", "tag":"blocked ads"},
            {"protocol":"freedom", "tag":"proxy"},
            {"protocol":"loopback", "tag":"loop"}
        ]});
        let mut config = config::build(&profile, Mode::Tun)?;
        let routes = Routes::configure(&mut config)?;
        let mut counts = Counts::default();
        for line in [
            "from tcp:127.0.0.1:1 accepted tcp:example.org:443 [forby-socks >> direct]",
            "from 127.0.0.1:1 accepted //example.org:443 [forby-http -> blocked ads]",
            "from udp:[::1]:1 accepted udp:[::1]:53 [forby-tun -> proxy]",
            "from tcp:127.0.0.1:1 accepted tcp:example.org:443 [forby-tun >> direct]",
            "from 127.0.0.1:1 accepted //test [forby-meter -> proxy]",
            "from udp:[::1]:1 accepted udp:example.org:53 [forby-tun -> forby-dns]",
            "from 127.0.0.1:1 accepted //test [forby-http -> loop]",
            "from 127.0.0.1:1 accepted //test [forby-http -> unknown]",
            "from 127.0.0.1:1 rejected //test [forby-http -> proxy]",
            "not a request",
        ] {
            if let Some(request) = routes.request(line) {
                counts.add(request);
            }
        }
        assert_eq!(
            counts,
            Counts {
                proxied: 2,
                blocked: 1,
                direct: 1
            }
        );
        assert_eq!(counts.total(), 4);
        assert_eq!(config["log"]["access"], "");
        assert_eq!(
            config::for_latency(&profile, 12345)?["log"]["access"],
            "none"
        );
        Ok(())
    }

    #[test]
    fn tags_only_the_runtime_default_outbound() -> Result<()> {
        let profile = json!({"outbounds":[{"protocol":"blackhole"}]});
        let mut config = config::build(&profile, Mode::Proxy)?;
        let routes = Routes::configure(&mut config)?;
        let tag = config["outbounds"][0]["tag"].as_str().unwrap();
        let line = format!("from 127.0.0.1:1 accepted //test [forby-http >> {tag}]");
        assert_eq!(routes.request(&line).unwrap().blocked, 1);
        assert!(profile["outbounds"][0].get("tag").is_none());
        Ok(())
    }

    #[test]
    #[ignore = "requires FORBY_TEST_XRAY pointing to the bundled executable"]
    fn local_xray_routes_and_live_reset() -> Result<()> {
        use crate::connection::Core;
        use std::{
            io::Write,
            net::{Ipv4Addr, TcpListener, TcpStream},
            process::{Command, Stdio},
            thread,
            time::{Duration, Instant},
        };
        let http = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = http.local_addr()?;
        let upstream = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = upstream.local_addr()?.port();
        let mut config = config::build(
            &json!({
                "outbounds":[
                    {"protocol":"blackhole"},
                    {"tag":"custom proxy", "protocol":"http",
                     "settings":{"servers":[{"address":"127.0.0.1","port":port}]}},
                    {"tag":"bypass", "protocol":"freedom"}
                ],
                "routing":{"rules":[
                    {"type":"field","port":"2","outboundTag":"custom proxy"},
                    {"type":"field","port":port.to_string(),"outboundTag":"bypass"}
                ]}
            }),
            Mode::Proxy,
        )?;
        config["inbounds"].as_array_mut().unwrap().truncate(1);
        config["inbounds"][0]["port"] = json!(address.port());
        drop(http);
        let mut core = Core::start_session(
            config,
            Mode::Proxy,
            Command::new(std::env::var("FORBY_TEST_XRAY")?)
                .args(["run", "-format", "json", "-c", "stdin:"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        )?;
        // All destinations, including the mock upstream proxy, stay on loopback.
        let mut clients = Vec::new();
        for ports in [vec![1, 2, port, 1], vec![2]] {
            let mut batch = Counts::default();
            for &target in &ports {
                let mut client = TcpStream::connect(address)?;
                write!(
                    client,
                    "GET http://127.0.0.1:{target}/ HTTP/1.1\r\nHost: 127.0.0.1:{target}\r\nConnection: close\r\n\r\n"
                )?;
                clients.push(client);
            }
            let deadline = Instant::now() + Duration::from_secs(3);
            while batch.total() < ports.len() as u64 && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
                batch.add(core.take_requests());
            }
            assert_eq!(batch.proxied, 1);
            assert_eq!(batch.blocked, if ports.len() == 1 { 0 } else { 2 });
            assert_eq!(batch.direct, if ports.len() == 1 { 0 } else { 1 });
        }
        let mut remaining = Counts::default();
        core.finish(&mut remaining)?;
        assert_eq!(remaining.total(), 0);
        Ok(())
    }
}
