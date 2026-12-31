use std::path::PathBuf;

/// The first milestone deliberately refuses to relaunch anything.
///
/// CreateProcessW's unquoted-path probing does not provide a dependable
/// delimiter between the intended executable and its arguments. A generic
/// prefix scan can mistake an argument for an executable, so it is not safe
/// to use as a launcher. The next milestone will add a documented, tested
/// recovery rule for the specific profile-path case.
pub fn run() -> Result<(), String> {
    let command_line = current_command_line()?;
    let shim_path = std::env::current_exe()
        .map_err(|error| format!("cannot determine shim path: {error}"))?;
    let profile = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .ok_or_else(|| "USERPROFILE is not set".to_string())?;

    let display = String::from_utf16_lossy(&command_line);
    eprintln!("spaceshim: intercepted invocation");
    eprintln!("spaceshim: image: {}", shim_path.display());
    eprintln!("spaceshim: profile: {}", profile.display());
    eprintln!("spaceshim: command line: {display}");
    Err("target recovery is not enabled yet; refusing to guess and launch the wrong program".into())
}

fn current_command_line() -> Result<Vec<u16>, String> {
    // GetCommandLineW returns a process-owned, NUL-terminated UTF-16 string.
    let pointer = unsafe { windows_sys::Win32::System::Threading::GetCommandLineW() };
    if pointer.is_null() {
        return Err("GetCommandLineW returned null".into());
    }

    let mut length = 0usize;
    unsafe {
        while *pointer.add(length) != 0 {
            length += 1;
        }
        Ok(std::slice::from_raw_parts(pointer, length).to_vec())
    }
}
