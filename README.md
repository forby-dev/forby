# Forby

**Forby** — нативный VPN- и прокси-клиент на базе Xray Core для Windows и Linux. Приложение написано на Rust и использует GPUI.

[![Release](https://img.shields.io/github/v/release/forby-dev/forby?include_prereleases&label=release)](https://github.com/forby-dev/forby/releases)
[![Downloads](https://img.shields.io/github/downloads/forby-dev/forby/total)](https://github.com/forby-dev/forby/releases)
[![Rust](https://img.shields.io/badge/Rust-native-orange)](https://www.rust-lang.org/)
[![Xray Core](https://img.shields.io/badge/Xray--core-network%20engine-blue)](https://github.com/XTLS/Xray-core)

## Возможности

- Подключение через Xray Core.
- Поддержка VLESS, VMess, Trojan, Shadowsocks и других протоколов Xray.
- Импорт HTTPS-подписок в формате XRAY_JSON, а также обычных подписок со списком `vless://`-ссылок (в том числе в base64).
- Добавление отдельных конфигураций `vless://` (VLESS + TLS/REALITY, WS, gRPC, XHTTP, HTTPUpgrade, mKCP).
- Режимы системного прокси и TUN.
- Выбор серверов и проверка задержки.
- Статистика трафика и журнал событий.
- Проверка запущенного в фоне zapret при старте и предложение закрыть его.
- В разделе «Настройки» → «Тема» можно выбрать одну из 11 палитр или системную тему. Выбор сохраняется после перезапуска.

## Скачать

[**Скачать последнюю версию**](https://github.com/forby-dev/forby/releases)

Доступные сборки:
- **Windows x64** — установщик.
- **Linux x64** — архив.

Сборки для macOS и Android находятся в разработке. Linux и macOS пока что не проверены.

## Как начать

1. Скачайте и установите приложение.
2. Добавьте HTTPS-ссылку на подписку Xray или отдельную ссылку `vless://`.
3. Выберите сервер и режим подключения.
4. Нажмите кнопку подключения.

Для работы нужен собственный Xray-сервер или подписка VPN-провайдера. Forby — это клиент, а не VPN-сервис.

## Сборка из исходного кода

Понадобятся Rust, Cargo и системные зависимости GPUI.

```bash
git clone https://github.com/forby-dev/forby.git
cd forby
cargo build --locked --release --bin forby
```

## Обратная связь

Нашли ошибку или есть предложение? Создайте [обращение](https://github.com/forby-dev/forby/issues).

Перед публикацией не забудьте удалить ссылки на подписки, пароли и другие личные данные.

---

Сторонние компоненты распространяются на условиях их собственных лицензий.
