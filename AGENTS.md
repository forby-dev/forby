# Forby

VPN-клиент: Rust + GPUI (`gpui-kit`) + Xray-core. Платформы: Windows, macOS, Linux, Android.
Язык интерфейса, ошибок пользователю и документации — русский. Комментарии в коде — английские, короткие, по делу.

## Команды

Не делай сборку и сетап если не просили
Обновляй версию перед сборкой сетапом

Окружение сборки на этой машине (Rust, MSVC, Windows SDK, `fxc.exe`, NSIS, офлайн-кеш Cargo) лежит в `.build/`:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command ". .\.build\env.ps1; cargo check --locked --target x86_64-pc-windows-msvc"
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command ". .\.build\env.ps1; cargo test --locked --target x86_64-pc-windows-msvc --lib"
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command ". .\.build\env.ps1; & .\packaging\windows.ps1"
```

- `packaging/windows.ps1` — релизная сборка и установщик NSIS в `dist/`; версия берётся из `Cargo.toml` (строго `X.Y.Z`), Xray `v26.11.9` качается один раз в `.build/xray-windows-64.zip` и сверяется по SHA-256.
- `packaging/android.ps1` — APK для `aarch64-linux-android` (minSdk 26), нужны `ANDROID_HOME` и NDK 28.
- `preview_window` (`ui/gpui/preview.rs`) — `#[ignore]`-тест, нужен интерактивный рабочий стол; сценарии `PREVIEW=verify|online|dark|small|failed|settings|account|stats|edge|updates|prompt`, размер `PREVIEW_SIZE=400x400|1024x600`. Подробности и ручной чек-лист — `docs/desktop/validation.md`.
- Версии `gpui-kit`, `rust-embed`, `unicode-segmentation`, `jni`, `tray-icon` закреплены точно (`=`) — не поднимать без причины.

## Архитектура

- `src/lib.rs` — `run()`: разбор argv (TUN-служба, `--network-helper`, автозапуск), затем `ui::run`.
- `src/worker.rs` — фоновый поток: единственный владелец `Store`, статистики и сессии Xray. Принимает `Command`, шлёт `Event` в UI. Вся работа с сетью, диском и Xray — здесь.
- `src/ui.rs` — `State` и машина состояний без GPUI: `State::handle(Action) -> Option<Effect>` (+ `Command` в worker), `State::apply(Event)`. Покрыта юнит-тестами.
- `src/ui/gpui.rs` — `Forby`: корневой элемент GPUI, рендер, приём `Event` из `async_channel`, отправка `Action`. Экраны и контролы — `src/ui/gpui/*` (`shell`, `servers`, `connection`, `settings`, `subscriptions`, `statistics`, `toolbar`, `layout`, `control`, `activity`).
- `src/ui/gpui/theme.rs` и `src/ui/palette.rs` — дизайн-токены (цвета, отступы, радиусы, размеры, тайминги). Не хардкодить цвета и размеры в разметке.
- `src/profiles.rs` — хранилище: подписки, профили, выбор, настройки, `write_json` (атомарная запись через `.tmp` + rename). На Windows профили шифруются DPAPI (`platform/windows/profile_protection.rs`). Каталог данных: `%LOCALAPPDATA%\Forby`, macOS `~/Library/Application Support/Forby`, Linux `~/.local/share/forby`.
- `src/config.rs` — сборка и валидация конфига Xray, `Mode` (`Proxy`/`Tun`/`TunProxy`), порты, DNS, теги инбаундов/аутбаундов.
- `src/connection.rs` + `src/connection/` — запуск и контроль Xray: `desktop.rs` (сессия, восстановление прокси, helper-процесс), `requests.rs` (подсчёт маршрутов), `traffic.rs` (`Meter`), `android.rs` (VPN fd через JNI).
- `src/worker/` — пинги и проверки: `tcp_ping.rs`, `real_ping.rs` (HTTPS GET через Xray), `server_check.rs`.
- `src/platform/` — ОС-специфика: `windows/` (TUN-служба, системный прокси, DPAPI, автозапуск), `unix/linux.rs`, `unix/macos.rs`, `android.rs`, `tcp_route.rs`.
- `src/geodata.rs` — упаковка и подстановка `geosite.dat`/`geoip.dat` для Xray.
- `src/statistics.rs` — счётчики запросов (`statistics.json`, сброс/запись раз в 5 с). `src/journal.rs` — `forby.log` (ротация 256 КБ).
- `src/android.rs` — JNI-мост к `android/java/org/forby/client/` (`MainActivity`, `TunnelService`, `Bridge`).

## Правила

- Rust edition 2024, ошибки через `anyhow::Result`, пользовательские сообщения — по-русски. Формат кода — rustfmt по умолчанию.
- Новые действия: `Action` (`ui.rs`) → `Command` (`worker.rs`) → `Event` (`worker.rs`) → ветка в `State::handle` / `State::apply` и в `Forby`. Синхронизация worker↔UI идёт только через эти каналы; UI не трогает `Store` и Xray напрямую.
- Вся бизнес-логика состояния — в `State::handle`/`apply` (`ui.rs`), чтобы её можно было проверить без окна. Тесты — в `#[cfg(test)] mod tests` в конце файла, имена описательные в snake_case (например `split_fits_both_panes_without_overwriting_requested_width`).
- Побочные эффекты UI — только через `Effect` (`Show`, `Hide`, `Alert`, `Confirm`, `Exit`). Подтверждения требуют начального фокуса на «Отмена».
- Данные сохранять только через `write_json` в `profiles::data_directory()`; новые файлы настроек читать терпимо (ошибка/старое значение → значение по умолчанию).
- Платформенные ветки — через `#[cfg(windows)]`, `#[cfg(target_os = "macos")]`, `#[cfg(target_os = "linux")]`, `#[cfg(target_os = "android")]`. На Android десктопный `ui` не собирается — общий код живёт в `worker.rs`, `connection.rs`, `profiles.rs`, `config.rs`.
- Интерфейс: русские подписи, `Tab`/`Shift+Tab` и стрелки везде должны двигать видимый фокус, ширина 400×400 минимальна, порог двух панелей — 800 (`layout.rs`).
- Существующие комментарии, стиль и структуру не менять без нужды. Документация: `DESIGN.md` (решения по UI), `docs/desktop/validation.md` (сценарии и скриншоты), `README.md` (пользовательское описание). При изменении поведения UI — обновить соответствующее место.
