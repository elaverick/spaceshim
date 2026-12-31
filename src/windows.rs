use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::{GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
use windows_sys::Win32::System::Console::GetConsoleWindow;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, GetStartupInfoW, GetCommandLineW, WaitForSingleObject,
    CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTUPINFOW,
};

const MAX_CANDIDATES: usize = 128;

/// Entrypoint for the Windows build.
pub fn run() -> Result<(), String> {
    let raw = current_command_line()?;
    let profile = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .ok_or_else(|| "USERPROFILE is not set".to_string())?;

    let shim_path = std::env::current_exe()
        .map_err(|e| format!("cannot determine shim path: {e}"))?;

    let invocation = parse_invocation(&raw)?;
    let target = recover_target(&invocation, &profile, &shim_path)?;

    launch_and_wait(&target, &invocation.arguments, &invocation.working_directory)
        .map_err(|e| format!("failed to launch {}: {e}", target.display()))
}

struct Invocation {
    /// Text after the shim's argv[0], preserved as a raw command-line suffix.
    tail: Vec<u16>,
    arguments: Vec<u16>,
    working_directory: Option<OsString>,
}

fn current_command_line() -> Result<Vec<u16>, String> {
    // GetCommandLineW returns a process-owned, NUL-terminated UTF-16 string.
    let ptr = unsafe { GetCommandLineW() };
    if ptr.is_null() {
        return Err("GetCommandLineW returned null".into());
    }
    let mut len = 0usize;
    unsafe {
        while *ptr.add(len) != 0 {
            len += 1;
        }
        Ok(std::slice::from_raw_parts(ptr, len).to_vec())
    }
}

fn parse_invocation(raw: &[u16]) -> Result<Invocation, String> {
    let mut i = 0;
    skip_whitespace(raw, &mut i);

    // The first token is the shim path. It may itself be quoted.
    let _shim_token = parse_windows_token(raw, &mut i)
        .ok_or_else(|| "unable to parse shim executable token".to_string())?;

    let tail_start = i;
    skip_whitespace(raw, &mut i);
    let tail = raw[tail_start..].to_vec();

    // The raw tail is retained for eventual argument forwarding. We parse the
    // first candidate executable using Windows backslash/quote rules.
    let mut arg_start = 0;
    skip_whitespace(&tail, &mut arg_start);
    let _first_token = parse_windows_token(&tail, &mut arg_start)
        .ok_or_else(|| "no command-line payload was supplied".to_string())?;

    Ok(Invocation {
        tail,
        arguments: Vec::new(),
        working_directory: std::env::current_dir().ok().map(|p| p.into_os_string()),
    })
}

fn recover_target(
    invocation: &Invocation,
    profile: &Path,
    shim_path: &Path,
) -> Result<PathBuf, String> {
    let tail = &invocation.tail;
    let mut start = 0;
    skip_whitespace(tail, &mut start);
    if start >= tail.len() {
        return Err("no intended executable follows the shim invocation".into());
    }

    // Windows' unquoted CreateProcess search can split an input path at
    // whitespace boundaries. Reconstruct possible prefixes and select only
    // a unique existing executable whose path is not the shim itself.
    let candidates = candidate_prefixes(tail, start)?;
    let mut matches = Vec::new();

    for (end, candidate) in candidates {
        let expanded = expand_profile_prefix(&candidate, profile);
        if !looks_like_executable(&expanded) || !is_file(&expanded) {
            continue;
        }
        if same_path(&expanded, shim_path) {
            continue;
        }
        matches.push((expanded, end));
    }

    matches.sort_by(|a, b| a.0.cmp(&b.0));
    matches.dedup_by(|a, b| same_path(&a.0, &b.0));

    match matches.as_slice() {
        [(path, _)] => Ok(path.clone()),
        [] => Err("could not identify an existing executable in the captured command line".into()),
        _ => Err("command line is ambiguous: multiple executable prefixes exist".into()),
    }
}

fn candidate_prefixes(raw: &[u16], start: usize) -> Result<Vec<(usize, OsString)>, String> {
    let mut ends = Vec::new();
    let mut in_quotes = false;
    let mut i = start;
    while i < raw.len() {
        if raw[i] == b'"' as u16 {
            in_quotes = !in_quotes;
        } else if !in_quotes && is_space(raw[i]) {
            let end = i;
            if end > start {
                ends.push(end);
            }
            while i < raw.len() && is_space(raw[i]) {
                i += 1;
            }
            // Keep scanning: arguments can contain spaces, so every
            // boundary is only a candidate and must be checked against disk.
            continue;
        }
        i += 1;
    }
    if start < raw.len() {
        ends.push(raw.len());
    }
    ends.truncate(MAX_CANDIDATES);

    let mut out = Vec::new();
    for end in ends {
        let mut slice = raw[start..end].to_vec();
        trim_quotes(&mut slice);
        if !slice.is_empty() {
            out.push((end, OsString::from_wide(&slice)));
        }
    }
    if out.is_empty() {
        return Err("no executable path candidates found".into());
    }
    Ok(out)
}

fn expand_profile_prefix(candidate: &OsString, profile: &Path) -> PathBuf {
    let text = candidate.to_string_lossy();
    let profile_text = profile.to_string_lossy();
    // The shim is normally invoked for an unquoted path beginning with the
    // user's profile directory. Prefer that exact prefix when it is present.
    if text.to_ascii_lowercase().starts_with("c:\\users\\") {
        let suffix = text.get(9..).unwrap_or("");
        let profile_name = profile.file_name().unwrap_or_default().to_string_lossy();
        if suffix.to_ascii_lowercase().starts_with(&profile_name.to_ascii_lowercase()) {
            return PathBuf::from(format!("{}{}", profile_text, &suffix[profile_name.len()..]));
        }
    }
    PathBuf::from(candidate)
}

fn looks_like_executable(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("com"))
        .unwrap_or(false)
}

fn is_file(path: &Path) -> bool {
    let wide = nul_terminated(path.as_os_str().encode_wide());
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    attrs != INVALID_FILE_ATTRIBUTES && (attrs & 0x10) == 0
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

fn parse_windows_token(raw: &[u16], cursor: &mut usize) -> Option<Vec<u16>> {
    let mut result = Vec::new();
    let mut quoted = false;
    while *cursor < raw.len() {
        let ch = raw[*cursor];
        if !quoted && is_space(ch) {
            break;
        }
        if ch == b'\\' as u16 {
            let begin = *cursor;
            while *cursor < raw.len() && raw[*cursor] == b'\\' as u16 {
                *cursor += 1;
            }
            let count = *cursor - begin;
            if *cursor < raw.len() && raw[*cursor] == b'"' as u16 {
                result.extend(std::iter::repeat_n(b'\\' as u16, count / 2));
                if count % 2 == 0 {
                    quoted = !quoted;
                } else {
                    result.push(b'"' as u16);
                }
                *cursor += 1;
            } else {
                result.extend(std::iter::repeat_n(b'\\' as u16, count));
            }
            continue;
        }
        if ch == b'"' as u16 {
            quoted = !quoted;
            *cursor += 1;
            continue;
        }
        result.push(ch);
        *cursor += 1;
    }
    if result.is_empty() { None } else { Some(result) }
}

fn skip_whitespace(raw: &[u16], cursor: &mut usize) {
    while *cursor < raw.len() && is_space(raw[*cursor]) {
        *cursor += 1;
    }
}

fn is_space(ch: u16) -> bool {
    ch == b' ' as u16 || ch == b'\t' as u16
}

fn trim_quotes(raw: &mut Vec<u16>) {
    if raw.first() == Some(&(b'"' as u16)) {
        raw.remove(0);
    }
    if raw.last() == Some(&(b'"' as u16)) {
        raw.pop();
    }
}

fn nul_terminated(mut value: Vec<u16>) -> Vec<u16> {
    value.push(0);
    value
}

fn launch_and_wait(
    target: &Path,
    _arguments: &[u16],
    working_directory: &Option<OsString>,
) -> io::Result<()> {
    let app = nul_terminated(target.as_os_str().encode_wide().collect());
    // This initial implementation intentionally supplies no reconstructed
    // arguments until the raw-tail parser has unambiguous test coverage.
    let mut command = app.clone();

    let cwd = working_directory
        .as_ref()
        .map(|s| nul_terminated(s.encode_wide().collect()));
    let cwd_ptr = cwd.as_ref().map_or(null(), |v| v.as_ptr());

    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    unsafe { GetStartupInfoW(&mut startup) };

    let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let created = unsafe {
        CreateProcessW(
            app.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_UNICODE_ENVIRONMENT,
            null(),
            cwd_ptr,
            &startup,
            &mut process,
        )
    };
    if created == 0 {
        return Err(io::Error::from_raw_os_error(unsafe { GetLastError() } as i32));
    }

    let wait = unsafe { WaitForSingleObject(process.hProcess, u32::MAX) };
    let mut exit_code = 1u32;
    unsafe {
        if wait == WAIT_OBJECT_0 {
            let _ = GetExitCodeProcess(process.hProcess, &mut exit_code);
        }
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }
    if wait != WAIT_OBJECT_0 {
        return Err(io::Error::new(io::ErrorKind::Other, "child process wait failed"));
    }
    if exit_code != 0 {
        return Err(io::Error::new(io::ErrorKind::Other, format!("child exited with code {exit_code}")));
    }
    Ok(())
}
