use super::*;

gpui_kit::actions!(
    forby,
    [
        CloseWindow,
        FindServer,
        ShowSettings,
        ToggleDetails,
        QuitForby,
        HideForby,
        Minimize,
        Zoom
    ]
);

pub(super) fn install(events: &Sender<Action>, cx: &mut App) {
    let events = events.clone();
    cx.on_action(move |_: &QuitForby, _| {
        let _ = events.try_send(Action::Exit);
    });
    let keys = |mac, other| {
        if cfg!(target_os = "macos") {
            mac
        } else {
            other
        }
    };
    cx.bind_keys([
        KeyBinding::new(keys("cmd-w", "ctrl-w"), CloseWindow, None),
        KeyBinding::new(keys("cmd-f", "ctrl-f"), FindServer, None),
        KeyBinding::new(keys("cmd-,", "ctrl-,"), ShowSettings, None),
        KeyBinding::new(keys("cmd-i", "ctrl-i"), ToggleDetails, None),
        #[cfg(not(windows))]
        KeyBinding::new(keys("cmd-q", "ctrl-q"), QuitForby, None),
    ]);
    if cfg!(target_os = "macos") {
        cx.on_action(|_: &HideForby, cx| cx.hide());
        cx.bind_keys([
            KeyBinding::new("cmd-h", HideForby, None),
            KeyBinding::new("cmd-m", Minimize, None),
        ]);
        use gpui_kit::base::input as edit;
        cx.set_menus([
            Menu::new("Forby").items([
                MenuItem::action("Настройки…", ShowSettings),
                MenuItem::separator(),
                MenuItem::action("Скрыть Forby", HideForby),
                MenuItem::action("Завершить Forby", QuitForby),
            ]),
            Menu::new("Правка").items([
                MenuItem::os_action("Отменить", edit::Undo, OsAction::Undo),
                MenuItem::os_action("Повторить", edit::Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Вырезать", edit::Cut, OsAction::Cut),
                MenuItem::os_action("Копировать", edit::Copy, OsAction::Copy),
                MenuItem::os_action("Вставить", edit::Paste, OsAction::Paste),
                MenuItem::os_action("Выбрать всё", edit::SelectAll, OsAction::SelectAll),
                MenuItem::separator(),
                MenuItem::action("Найти сервер", FindServer),
            ]),
            Menu::new("Вид").items([MenuItem::action(
                "Показать или скрыть сведения",
                ToggleDetails,
            )]),
            Menu::new("Окно").items([
                MenuItem::action("Свернуть", Minimize),
                MenuItem::action("Изменить размер", Zoom),
                MenuItem::action("Закрыть окно", CloseWindow),
            ]),
        ]);
    }
}
