# Подписки и протоколы

Forby импортирует HTTPS-подписки в формате XRAY_JSON (один JSON-объект или массив конфигураций). Клиент передаёт совместимые с Remnawave заголовки устройства.

Валидатор конфигураций принимает VLESS, VMess, Trojan, Shadowsocks, WireGuard, Hysteria, MASQUE, SOCKS и HTTP, а также служебные исходящие подключения Xray, например freedom и blackhole.

REALITY и XHTTP зависят от конфигурации и версии ядра. Не все комбинации протестированы. Импорт отдельных ссылок VLESS/VMess и обычных Base64-подписок пока не заявлен.

Подробнее: [документация Xray](https://xtls.github.io/ru/).
