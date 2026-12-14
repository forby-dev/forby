#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() {
    forby::run();
}

#[cfg(target_os = "android")]
fn main() {}
