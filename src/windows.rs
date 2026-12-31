use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::null;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::{GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows_sys::Win32::System::Environment::GetCommandLineW;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, GetStartupInfoW, PROCESS_INFORMATION, STARTUPINFOW,
    WaitForSingleObject,
};

use spaceshim::{RecoveryError, build_child_command_line, recover_command};

/// Capture the original command line, find the intended executable, and run it.
pub fn run() -> Result<u32, String> {
    // A GUI-subsystem shim does not automatically attach to a console parent.
    // Attach when one exists so console children inherit the same console.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }

    let command_line = current_command_line()?;
    let profile = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .ok_or_else(|| "USERPROFILE is not set".to_string())?;
    let shim =
        std::env::current_exe().map_err(|error| format!("cannot determine shim path: {error}"))?;

    let profile_wide = to_wide(profile.as_os_str());
    let shim_wide = to_wide(shim.as_os_str());

    let recovered = recover_command(&command_line, &profile_wide, &shim_wide, is_file)
        .map_err(format_recovery_error)?;

    let application_name = nul_terminated(recovered.executable.clone());
    let mut child_command_line =
        build_child_command_line(&recovered.executable, &recovered.arguments);
    child_command_line.push(0);

    launch_and_wait(&application_name, &mut child_command_line)
        .map_err(|error| format!("failed to launch recovered executable: {error}"))
}

fn current_command_line() -> Result<Vec<u16>, String> {
    // GetCommandLineW returns a process-owned, NUL-terminated UTF-16 string.
    let pointer = unsafe { GetCommandLineW() };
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

fn is_file(path: &[u16]) -> bool {
    let path = nul_terminated(path.to_vec());
    let attributes = unsafe { GetFileAttributesW(path.as_ptr()) };
    attributes != INVALID_FILE_ATTRIBUTES && (attributes & 0x10) == 0
}

fn format_recovery_error(error: RecoveryError) -> String {
    match error {
        RecoveryError::CommandLineDoesNotStartWithProfile => {
            "the original command line does not begin with USERPROFILE; refusing to guess".into()
        }
        RecoveryError::NoMatchingExecutable => {
            "no existing .exe or .com matching the command line was found under USERPROFILE".into()
        }
        RecoveryError::AmbiguousExecutable => {
            "multiple executable paths match the command line; refusing to choose one".into()
        }
    }
}

fn launch_and_wait(application_name: &[u16], command_line: &mut [u16]) -> io::Result<u32> {
    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    unsafe {
        GetStartupInfoW(&mut startup);
    }

    let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let created = unsafe {
        CreateProcessW(
            application_name.as_ptr(),
            command_line.as_mut_ptr(),
            null(),
            null(),
            1, // Preserve inheritable handles, including redirected standard streams.
            0,
            null(),
            null(), // Inherit the shim's current directory and environment.
            &startup,
            &mut process,
        )
    };

    if created == 0 {
        return Err(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32
        ));
    }

    let wait_result = unsafe { WaitForSingleObject(process.hProcess, u32::MAX) };
    let mut exit_code = 1u32;

    if wait_result == WAIT_OBJECT_0 {
        let queried = unsafe { GetExitCodeProcess(process.hProcess, &mut exit_code) };
        if queried == 0 {
            let error = io::Error::from_raw_os_error(unsafe { GetLastError() } as i32);
            unsafe {
                CloseHandle(process.hThread);
                CloseHandle(process.hProcess);
            }
            return Err(error);
        }
    }

    unsafe {
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }

    if wait_result != WAIT_OBJECT_0 {
        return Err(io::Error::other(
            "waiting for the original application failed",
        ));
    }

    Ok(exit_code)
}

fn to_wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().collect()
}

fn nul_terminated(mut value: Vec<u16>) -> Vec<u16> {
    value.push(0);
    value
}

/// Send diagnostics to an attached debugger without creating a console window.
pub fn debug_error(message: &str) {
    let mut wide: Vec<u16> = message.encode_utf16().collect();
    wide.extend([b'\r' as u16, b'\n' as u16, 0]);
    unsafe {
        OutputDebugStringW(wide.as_ptr());
    }
}
