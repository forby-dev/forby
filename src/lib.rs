#[cfg(target_os = "android")]
mod android;
mod config;
mod connection;
mod geodata;
mod journal;
mod platform;
mod profiles;
mod statistics;
#[cfg(not(target_os = "android"))]
mod ui;
mod vless;
mod worker;

#[cfg(not(target_os = "android"))]
pub fn run() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if matches!(args.as_slice(), [command] if command == platform::STOP_ZAPRET_ARG) {
        if platform::stop_zapret_elevated().is_err() {
            std::process::exit(1);
        }
        return;
    }
    #[cfg(windows)]
    if let [command] = args.as_slice()
        && let Some(result) = platform::tun_service_command(command)
    {
        if let Err(error) = result {
            let code = error
                .downcast_ref::<std::io::Error>()
                .and_then(std::io::Error::raw_os_error)
                .unwrap_or(1);
            std::process::exit(code);
        }
        return;
    }
    if let [command, port, token, mode] = args.as_slice()
        && command == "--network-helper"
    {
        let Some(mode) = config::Mode::from_helper_arg(mode) else {
            std::process::exit(2);
        };
        let Ok(port) = port.parse::<u16>() else {
            std::process::exit(2)
        };
        if connection::run_helper(port, token, mode).is_err() {
            std::process::exit(1);
        }
        return;
    }
    // Older versions may still have a login entry with this argument.
    if matches!(args.as_slice(), [command] if command == "--autostart") {
        return;
    }
    let login = matches!(args.as_slice(), [command] if command == platform::autostart::ARG);
    ui::run(login);
}
