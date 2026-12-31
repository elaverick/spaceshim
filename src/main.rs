#![cfg_attr(windows, windows_subsystem = "console")]

#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() {
    if let Err(error) = windows::run() {
        eprintln!("spaceshim: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("spaceshim is a Windows-only application");
    std::process::exit(1);
}
