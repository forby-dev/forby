# Forby — Xray VPN & proxy client

**A lightweight native Xray Core client for Windows, Linux and macOS, built with Rust and GPUI.**

**Forby — нативный VPN и прокси-клиент на базе Xray Core для Windows, Linux и macOS, написанный на Rust с интерфейсом GPUI.**

[![Release](https://img.shields.io/github/v/release/forby-dev/forby?include_prereleases&label=release)](https://github.com/forby-dev/forby/releases)
[![Downloads](https://img.shields.io/github/downloads/forby-dev/forby/total)](https://github.com/forby-dev/forby/releases)
[![Rust](https://img.shields.io/badge/Rust-native-orange)](https://www.rust-lang.org/)
[![Xray Core](https://img.shields.io/badge/Xray--core-network%20engine-blue)](https://github.com/XTLS/Xray-core)

[English](#english) · [Русский](#русский) · [Download / Скачать](https://github.com/forby-dev/forby/releases) · [Issues](https://github.com/forby-dev/forby/issues)

## English

Forby is a native graphical VPN and proxy client for managing Xray configurations and connecting to your own server or VPN provider. It combines a Rust application, a GPUI desktop interface and the Xray Core networking engine, without relying on an Electron or browser-based interface.

Forby is designed for users who want a dedicated Xray client with system proxy, TUN mode, subscription management and connection statistics. The project is in early development; compatibility depends on the platform and server configuration.

### Features

- Native desktop interface with light, dark and system themes.
- System proxy, TUN and combined TUN + proxy modes.
- HTTPS subscription import using the XRAY_JSON format, including Remnawave-compatible device headers.
- Subscription refresh, server selection, latency checks and profile validation.
- Connection statistics, traffic counters and an activity journal.
- Configurable launch and connection on login.
- Xray geodata handling (geoip.dat and geosite.dat).
- Bundled Xray Core in desktop release packages.

### Xray protocols and compatibility

Forby accepts Xray JSON profiles with VLESS, VMess, Trojan, Shadowsocks, WireGuard, Hysteria, MASQUE, SOCKS and HTTP outbounds. VLESS configurations can use transports and security options provided by the bundled Xray Core, including REALITY and XHTTP where supported.

Forby imports HTTPS subscriptions returning Xray JSON (a configuration object or an array of configurations). Plain VLESS/VMess share links and generic Base64 subscriptions are not currently documented as supported import formats. Individual protocol and transport combinations have not all been tested.

### Download Forby

**[Download the latest available release](https://github.com/forby-dev/forby/releases)**

| Platform | Package | Status |
| --- | --- | --- |
| Windows x64 | NSIS installer (.exe) | Available |
| Linux x64 | Portable archive (.tar.gz) | Available; built for Ubuntu 24.04 |
| macOS Apple Silicon | Disk image (.dmg) | In development |
| macOS Intel | Disk image (.dmg) | In development |
| Android | Native Android implementation | In development |

Download the package for your operating system from GitHub Releases. Verify its SHA-256 checksum using the SHA256SUMS.txt file provided with the release.

1. On Windows, run the installer. On Linux, extract the archive and run the Forby executable inside the extracted folder.
2. Add an HTTPS subscription from your VPN provider or your own Xray-compatible server management panel.
3. Select a server and choose the connection mode.
4. Connect. TUN and certain system proxy operations may require administrator privileges.

Forby is a client, not a VPN service: a compatible server or subscription is required. Linux system proxy integration currently targets GNOME; other desktop environments may require additional setup. The current packages are pre-releases, not a guarantee of production readiness.

### Build from source

Requirements: Rust 1.100.1 or a compatible newer toolchain, Cargo and the native build dependencies required by GPUI on your operating system.

~~~bash
git clone https://github.com/forby-dev/forby.git
cd forby
cargo build --locked --release --bin forby
~~~

The binary alone is not a complete distribution. Forby needs a matching Xray Core binary and geodata in the expected xray/ directory alongside the executable (or in the macOS application resources). See [connection.rs](src/connection.rs) and [the desktop release workflow](.github/workflows/release.yml) for the packaging layout.

Windows installer packaging is implemented in [packaging/windows.ps1](packaging/windows.ps1) using NSIS and the MSVC toolchain.

## Русский

Forby — нативный графический VPN-клиент и прокси-клиент на базе Xray Core для управления подключениями к собственному серверу или VPN-провайдеру. Приложение написано на Rust, использует GPUI для интерфейса и Xray Core для сетевого подключения, без Electron и браузерной оболочки.

Forby разрабатывается как удобный клиент Xray с поддержкой VLESS, системного прокси, режима TUN, подписок и статистики соединения. Проект находится на ранней стадии разработки; доступность функций зависит от ОС и конфигурации сервера.

### Возможности Forby

- Нативный интерфейс, светлая, тёмная и системная темы.
- Системный прокси, режим TUN и комбинированный режим TUN + прокси.
- Импорт HTTPS-подписок в формате XRAY_JSON, включая совместимые с Remnawave заголовки устройства.
- Обновление подписок, выбор сервера, измерение задержки и проверка конфигураций.
- Статистика трафика и журнал событий.
- Автозапуск и подключение при входе в систему.
- Работа с геоданными Xray: geoip.dat и geosite.dat.
- Xray Core в составе дистрибутивов для настольных ОС.

### Поддерживаемые протоколы Xray

Forby принимает JSON-конфигурации Xray с исходящими подключениями VLESS, VMess, Trojan, Shadowsocks, WireGuard, Hysteria, MASQUE, SOCKS и HTTP. Для VLESS могут использоваться транспортные и защитные механизмы комплектного Xray Core, в том числе REALITY и XHTTP при наличии соответствующей поддержки.

Поддерживаются HTTPS-подписки, возвращающие Xray JSON (один объект конфигурации или массив объектов). Импорт отдельных ссылок VLESS/VMess и обычных Base64-подписок пока не заявлен. Не все комбинации протоколов и транспортов протестированы.

### Скачать Forby

**[Скачать актуальную доступную версию Forby VPN](https://github.com/forby-dev/forby/releases)**

| Платформа | Формат | Статус |
| --- | --- | --- |
| Windows x64 | Установщик NSIS (.exe) | Доступен |
| Linux x64 | Архив (.tar.gz) | Доступен; сборка для Ubuntu 24.04 |
| macOS Apple Silicon | Образ (.dmg) | В разработке |
| macOS Intel | Образ (.dmg) | В разработке |
| Android | Нативная реализация | В разработке |

Скачивайте файлы из GitHub Releases. Контрольные суммы SHA-256 находятся в файле SHA256SUMS.txt соответствующего релиза.

1. Установите Forby на Windows или распакуйте архив на Linux и запустите исполняемый файл из полученной папки.
2. Добавьте HTTPS-ссылку на совместимую подписку Xray.
3. Выберите сервер и режим подключения.
4. Подключитесь. Для TUN и некоторых операций с системным прокси потребуются права администратора.

Forby — клиент, а не VPN-сервис: нужен собственный сервер или подписка провайдера. Системный прокси Linux сейчас ориентирован на GNOME. Текущие релизы предварительные, работоспособность на всех устройствах не гарантирована.

### Сборка из исходного кода

Понадобятся Rust 1.100.1 или совместимая более новая версия, Cargo и системные зависимости GPUI.

~~~bash
git clone https://github.com/forby-dev/forby.git
cd forby
cargo build --locked --release --bin forby
~~~

Для подключения необходим комплектный Xray Core и геоданные в каталоге xray/ рядом с исполняемым файлом (либо в ресурсах приложения macOS). Структура дистрибутива описана в [connection.rs](src/connection.rs) и [GitHub Actions](.github/workflows/release.yml).

Скрипт [packaging/windows.ps1](packaging/windows.ps1) собирает установщик Windows с использованием MSVC и NSIS.

## Technology / Технологии

| Component / Компонент | Technology / Технология |
| --- | --- |
| Application / Приложение | [Rust](https://www.rust-lang.org/) |
| Native UI / Интерфейс | [GPUI](https://www.gpui.rs/) via gpui-kit |
| Network engine / Сетевое ядро | [Xray Core](https://github.com/XTLS/Xray-core) |
| Windows TUN | Wintun |
| Releases / Сборки | GitHub Actions |

## Feedback / Обратная связь

Report bugs or suggest features in [GitHub Issues](https://github.com/forby-dev/forby/issues). Include your OS, Forby version, connection mode and relevant error messages. Remove subscription URLs, credentials and other sensitive information before posting.

Сообщайте об ошибках и предлагайте новые функции в [GitHub Issues](https://github.com/forby-dev/forby/issues). Укажите ОС, версию Forby, режим подключения и текст ошибки. Не публикуйте ссылки подписок, пароли и другие конфиденциальные данные.

Third-party components retain their respective licenses. / Сторонние компоненты распространяются на условиях их собственных лицензий.
