use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::null;
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::{GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows_sys::Win32::System::Environment::GetCommandLineW;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, GetProcessId, GetStartupInfoW, PROCESS_INFORMATION,
    STARTUPINFOW, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_CLASSNAME, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
    SHELLEXECUTEINFOW, ShellExecuteExW,
};

use spaceshim::{
    RecoveryError, build_child_command_line, profile_prefix_match_len, recover_command,
    shell_parameter_string,
};

const ERROR_ELEVATION_REQUIRED: u32 = 740;
const ERROR_CANCELLED: u32 = 1223;
const ERROR_NO_ASSOCIATION: u32 = 1155;
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106_u32 as i32;

struct LaunchOutcome {
    exit_code: u32,
    waited: bool,
}

/// Capture the original command line, find the intended executable, and run it.
pub fn run() -> Result<u32, String> {
    log_message("invoked");
    log_message(&format!(
        "diagnostic log file: {}",
        std::env::temp_dir().join("spaceshim.log").display()
    ));

    // A GUI-subsystem shim does not automatically attach to a console parent.
    // Attach when one exists so console children inherit the same console.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }

    let command_line = current_command_line()?;
    log_message(&format!(
        "raw command line: {:?}",
        String::from_utf16_lossy(&command_line)
    ));

    let profile = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .ok_or_else(|| "USERPROFILE is not set".to_string())?;
    let shim =
        std::env::current_exe().map_err(|error| format!("cannot determine shim path: {error}"))?;

    log_message(&format!("USERPROFILE: {}", profile.display()));
    log_message(&format!("running image: {}", shim.display()));

    let profile_wide = to_wide(profile.as_os_str());
    let shim_wide = to_wide(shim.as_os_str());

    match profile_prefix_match_len(&command_line, &profile_wide) {
        Some(offset) => log_message(&format!(
            "profile prefix matched (including whitespace normalisation) at UTF-16 offset {offset}"
        )),
        None => log_message("profile prefix did not match the original command line"),
    }

    let recovered = recover_command(&command_line, &profile_wide, &shim_wide, |candidate| {
        let exists = is_file(candidate);
        log_message(&format!(
            "executable candidate: {:?} (file exists: {exists})",
            String::from_utf16_lossy(candidate)
        ));
        exists
    })
    .map_err(format_recovery_error)?;

    let executable = String::from_utf16_lossy(&recovered.executable);
    let arguments = String::from_utf16_lossy(&recovered.arguments);
    log_message(&format!("recovered executable: {executable:?}"));
    log_message(&format!("preserved argument suffix: {arguments:?}"));

    let application_name = nul_terminated(recovered.executable.clone());
    let mut child_command_line =
        build_child_command_line(&recovered.executable, &recovered.arguments);
    child_command_line.push(0);

    log_message(&format!(
        "child command line: {:?}",
        String::from_utf16_lossy(&child_command_line[..child_command_line.len() - 1])
    ));
    log_message(&format!(
        "launching with explicit application name: {executable:?}"
    ));

    let outcome = launch_and_wait(
        &application_name,
        &mut child_command_line,
        &recovered.arguments,
    )
    .map_err(|error| format!("failed to launch recovered executable: {error}"))?;

    if outcome.waited {
        log_message(&format!(
            "child process exited with code {}",
            outcome.exit_code
        ));
    } else {
        log_message(
            "child process was started, but Windows returned no process handle; its exit code cannot be collected",
        );
    }

    Ok(outcome.exit_code)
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

fn launch_and_wait(
    application_name: &[u16],
    command_line: &mut [u16],
    arguments: &[u16],
) -> io::Result<LaunchOutcome> {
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
        let error_code = unsafe { GetLastError() };
        let error = io::Error::from_raw_os_error(error_code as i32);
        log_message(&format!(
            "CreateProcessW failed: {error} (Win32 error {error_code})"
        ));

        if error_code == ERROR_ELEVATION_REQUIRED {
            log_message(
                "CreateProcessW returned ERROR_ELEVATION_REQUIRED (740); retrying through ShellExecuteExW with the runas verb",
            );
            return launch_elevated_and_wait(application_name, arguments);
        }

        return Err(error);
    }

    log_message(&format!(
        "child process created: pid {}",
        process.dwProcessId
    ));

    let wait_result = wait_for_process(process.hProcess);
    unsafe {
        CloseHandle(process.hThread);
    }

    Ok(LaunchOutcome {
        exit_code: wait_result?,
        waited: true,
    })
}

fn launch_elevated_and_wait(
    application_name: &[u16],
    arguments: &[u16],
) -> io::Result<LaunchOutcome> {
    log_message(&format!(
        "requesting Windows UAC elevation for recovered executable: {:?}",
        String::from_utf16_lossy(&application_name[..application_name.len() - 1])
    ));

    let _com_apartment = ComApartment::initialize().map_err(|error| {
        log_message(&format!(
            "COM initialisation for ShellExecuteExW failed: {error}"
        ));
        error
    })?;

    // ShellExecuteExW requires every string pointer in SHELLEXECUTEINFO
    // to reference a NUL-terminated UTF-16 string.
    let verb = nul_terminated(to_wide(OsStr::new("runas")));
    // Resolve the executable through the exefile ProgID directly rather than
    // relying on the .exe extension's association mapping.
    let executable_class = nul_terminated(to_wide(OsStr::new("exefile")));
    let parameters = shell_parameter_string(arguments);
    let parameters = if parameters.is_empty() {
        None
    } else {
        Some(nul_terminated(parameters))
    };

    let mut execute_info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    execute_info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    execute_info.fMask =
        SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_CLASSNAME;
    execute_info.lpVerb = verb.as_ptr();
    execute_info.lpFile = application_name.as_ptr();
    execute_info.lpParameters = parameters.as_ref().map_or(null(), |value| value.as_ptr());
    execute_info.lpClass = executable_class.as_ptr();
    execute_info.nShow = 1; // SW_SHOWNORMAL

    let launched = unsafe { ShellExecuteExW(&mut execute_info) };
    if launched == 0 {
        let error_code = unsafe { GetLastError() };

        if error_code == ERROR_CANCELLED {
            log_message(
                "UAC elevation was cancelled by the user (ERROR_CANCELLED, 1223); executable was not started",
            );
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "UAC elevation was cancelled by the user",
            ));
        }

        if error_code == ERROR_NO_ASSOCIATION {
            log_message(
                "ShellExecuteExW could not resolve the runas operation for this executable (ERROR_NO_ASSOCIATION, 1155); the Windows .exe/exefile shell association may be missing or damaged",
            );
        }

        let error = io::Error::from_raw_os_error(error_code as i32);
        log_message(&format!(
            "ShellExecuteExW with runas failed: {error} (Win32 error {error_code})"
        ));
        return Err(error);
    }

    if execute_info.hProcess.is_null() {
        log_message(
            "ShellExecuteExW succeeded but returned no process handle; unable to wait for the child or collect its exit code",
        );
        return Ok(LaunchOutcome {
            exit_code: 0,
            waited: false,
        });
    }

    let process_id = unsafe { GetProcessId(execute_info.hProcess) };
    log_message(&format!("elevated child process created: pid {process_id}"));

    let exit_code = wait_for_process(execute_info.hProcess)?;
    Ok(LaunchOutcome {
        exit_code,
        waited: true,
    })
}

fn wait_for_process(process: windows_sys::Win32::Foundation::HANDLE) -> io::Result<u32> {
    let wait_result = unsafe { WaitForSingleObject(process, u32::MAX) };

    if wait_result != WAIT_OBJECT_0 {
        let error = if wait_result == u32::MAX {
            io::Error::from_raw_os_error(unsafe { GetLastError() } as i32)
        } else {
            io::Error::other(format!(
                "unexpected WaitForSingleObject result 0x{wait_result:08X}"
            ))
        };

        unsafe {
            CloseHandle(process);
        }
        log_message(&format!("waiting for child process failed: {error}"));
        return Err(error);
    }

    let mut exit_code = 1u32;
    let queried = unsafe { GetExitCodeProcess(process, &mut exit_code) };
    let query_error = if queried == 0 {
        Some(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32
        ))
    } else {
        None
    };

    unsafe {
        CloseHandle(process);
    }

    if let Some(error) = query_error {
        log_message(&format!("GetExitCodeProcess failed: {error}"));
        return Err(error);
    }

    Ok(exit_code)
}

struct ComApartment {
    initialized: bool,
}

impl ComApartment {
    fn initialize() -> io::Result<Self> {
        let result = unsafe {
            CoInitializeEx(
                null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };

        if result < 0 && result != RPC_E_CHANGED_MODE {
            return Err(io::Error::other(format!(
                "CoInitializeEx failed with HRESULT 0x{:08X}",
                result as u32
            )));
        }

        if result == RPC_E_CHANGED_MODE {
            log_message(
                "COM was already initialised in a different apartment; continuing with the existing apartment",
            );
        }

        Ok(Self {
            initialized: result >= 0,
        })
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.initialized {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn to_wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().collect()
}

fn nul_terminated(mut value: Vec<u16>) -> Vec<u16> {
    value.push(0);
    value
}

/// Write a diagnostic line to %TEMP%\spaceshim.log and the Windows debugger.
fn log_message(message: &str) {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    let line = format!("[{timestamp}] {message}\r\n");

    let log_path = std::env::temp_dir().join("spaceshim.log");
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_path) {
        let _ = file.write_all(line.as_bytes());
    }

    let mut wide: Vec<u16> = line.encode_utf16().collect();
    wide.push(0);
    unsafe {
        OutputDebugStringW(wide.as_ptr());
    }
}

/// Send errors to both the log file and an attached debugger.
pub fn debug_error(message: &str) {
    log_message(&format!("ERROR: {message}"));
}
