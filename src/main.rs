#![cfg_attr(windows, windows_subsystem = "windows")]

mod command_line;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() {
    let exit_code = match windows::run() {
        Ok(code) => code,
        Err(error) => {
            windows::debug_error(&error);
            1
        }
    };

    unsafe {
        windows_sys::Win32::System::Threading::ExitProcess(exit_code);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("spaceshim is a Windows-only application");
    std::process::exit(1);
}
