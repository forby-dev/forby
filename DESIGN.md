# Интерфейс Forby на компьютере

В настройках доступны пять тёмных палитр («Бирюза», «Угли», «Лес», «Ирис», «Вишня») и шесть светлых («Светлая», «Лагуна», «Терракота», «Мята», «Мёд», «Роза»). По умолчанию выбрана «Бирюза». Системная тема переключается между «Светлой» и «Бирюзой».

Три точки рядом с названием показывают цвета панели, подключения и отключения. Галочка отмечает выбор. На узком экране кнопки переносятся на следующие строки.

## Окно и панели

Окно использует системную рамку. Размеры в [layout.rs](src/ui/gpui/layout.rs) заданы в логических пикселях. В Forby выбраны минимум 400×400 и порог 800 для двух панелей. На этой ширине помещаются список, разделитель и сведения о сеансе. Когда окно сужается, управление подключением переходит вниз. При расширении восстанавливается выбранная ширина списка. Под кнопкой подключения рядом с проверкой пинга показано число открытых TCP-соединений Xray с внешними адресами; оно скрыто, если система не даёт его получить.

## Выбор и фокус

Стрелки перемещают фокус в списке. Галочка отмечает выбор пользователя, а подпись «Активен» указывает на действующий сервер. Это позволяет объяснить неудачную смену сервера и предложить повторную попытку, пока прежний сеанс работает.

В [servers.rs](src/ui/gpui/servers.rs) виртуализированный список хранит позиции исходных строк после фильтрации. Поиск и прокрутка живут вместе с представлением подписки. Таймер сеанса и счётчики запросов обновляют свои представления отдельно. При возврате со страницы настроек восстанавливается фокус.

## Подтверждения и обратная связь

Настройки, подписки и статистика открываются в основном окне. При наличии сервера команда подключения остаётся доступной на каждой странице. Ошибки сохранения настроек отображаются в строке уведомлений. Удаление подписки и сброс данных требуют подтверждения с начальным фокусом на «Отмена». Если при запуске в фоне найден zapret (`winws.exe` или `winws2.exe`), Forby предлагает закрыть его и при отказе оставляет запущенным.

[Снимки и сценарии проверки](docs/desktop/validation.md)

## Основания решений

- [Apple · Designing for macOS](https://developer.apple.com/design/human-interface-guidelines/designing-for-macos), [Split views](https://developer.apple.com/design/human-interface-guidelines/split-views), [Alerts](https://developer.apple.com/design/human-interface-guidelines/alerts) и [Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility) — управление окном, видимый выбор, системные команды и ограниченная модальность.
- [Microsoft · Design guidelines](https://learn.microsoft.com/en-us/windows/apps/design/guidelines-overview), [Responsive design techniques](https://learn.microsoft.com/en-us/windows/apps/design/layout/responsive-design) и [Commanding basics](https://learn.microsoft.com/en-us/windows/apps/design/basics/commanding-basics) — перестроение групп, иерархия поверхностей, явные команды и способы ввода.
- [GPUI Kit · Design Guides](https://gpui-kit.com/docs/design-guides/), [Coding Guides](https://gpui-kit.com/docs/coding-guides/), [Focus](https://gpui-kit.com/docs/focus/), [Accessibility](https://gpui-kit.com/docs/accessibility/) и [Testing](https://gpui-kit.com/docs/test/) — владение состоянием, масштаб, виртуализация, фокус и проверка поведения.
- GPUI - https://gpui.rs/docs/
