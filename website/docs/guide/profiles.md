# Subscriptions and protocols

Forby imports HTTPS subscriptions returning XRAY_JSON, either an object or an array of configurations. It sends Remnawave-compatible device headers.

The configuration validator accepts VLESS, VMess, Trojan, Shadowsocks, WireGuard, Hysteria, MASQUE, SOCKS and HTTP outbounds, along with routing outbounds such as freedom and blackhole.

REALITY and XHTTP depend on the Xray configuration and bundled core. Not every combination has been tested. Direct share-link and generic Base64 import are not currently documented as supported.

See [Xray documentation](https://xtls.github.io/en/) for core configuration.
