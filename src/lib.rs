//! Pure command-line recovery logic shared by the Windows shim and its tests.

/// A recovered executable path and the original argument suffix.
///
/// The arguments start at the first character after the executable extension.
/// They are intentionally retained verbatim, including whitespace and quoting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveredCommand {
    pub executable: Vec<u16>,
    pub arguments: Vec<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryError {
    CommandLineDoesNotStartWithProfile,
    NoMatchingExecutable,
    AmbiguousExecutable,
}

/// Finds the intended executable in an unquoted command line.
///
/// The recovery is deliberately constrained to the current user's profile.
/// Each .exe or .com boundary is tested as a possible executable path.
/// Exactly one existing executable (other than the shim itself) must match;
/// otherwise recovery fails closed.
///
/// is_file is injected so the parser can be tested without Windows APIs.
pub fn recover_command<F>(
    command_line: &[u16],
    profile: &[u16],
    shim_path: &[u16],
    mut is_file: F,
) -> Result<RecoveredCommand, RecoveryError>
where
    F: FnMut(&[u16]) -> bool,
{
    let start = skip_whitespace(command_line, 0);
    let command_line = &command_line[start..];
    let profile = trim_trailing_separators(profile);

    if profile.is_empty()
        || command_line.first() == Some(&(b'"' as u16))
        || !starts_with_path(command_line, profile)
    {
        return Err(RecoveryError::CommandLineDoesNotStartWithProfile);
    }

    let mut matches: Vec<(Vec<u16>, usize)> = Vec::new();

    for end in executable_boundaries(command_line) {
        let candidate = &command_line[..end];
        if equal_path(candidate, shim_path) {
            continue;
        }
        if is_file(candidate) {
            matches.push((candidate.to_vec(), end));
        }
    }

    match matches.as_slice() {
        [(executable, end)] => Ok(RecoveredCommand {
            executable: executable.clone(),
            arguments: command_line[*end..].to_vec(),
        }),
        [] => Err(RecoveryError::NoMatchingExecutable),
        _ => Err(RecoveryError::AmbiguousExecutable),
    }
}

/// Builds a correctly quoted child command line while preserving the raw
/// argument suffix exactly as captured from the intercepted process.
pub fn build_child_command_line(executable: &[u16], arguments: &[u16]) -> Vec<u16> {
    let mut quoted = Vec::with_capacity(executable.len() + arguments.len() + 3);
    quoted.push(b'"' as u16);

    let mut backslashes = 0usize;
    for &character in executable {
        match character {
            value if value == b'\\' as u16 => backslashes += 1,
            value if value == b'"' as u16 => {
                quoted.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2 + 1));
                quoted.push(value);
                backslashes = 0;
            }
            value => {
                quoted.extend(std::iter::repeat_n(b'\\' as u16, backslashes));
                quoted.push(value);
                backslashes = 0;
            }
        }
    }

    // Backslashes immediately before the closing quote must be doubled.
    quoted.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2));
    quoted.push(b'"' as u16);
    quoted.extend_from_slice(arguments);
    quoted
}

fn executable_boundaries(command_line: &[u16]) -> Vec<usize> {
    let mut boundaries = Vec::new();

    for (index, window) in command_line.windows(4).enumerate() {
        let is_exe = ascii_matches(window, b".exe");
        let is_com = ascii_matches(window, b".com");
        let end = index + 4;

        if (is_exe || is_com) && (end == command_line.len() || is_whitespace(command_line[end])) {
            boundaries.push(end);
        }
    }

    boundaries
}

fn ascii_matches(value: &[u16], expected: &[u8; 4]) -> bool {
    value.len() == expected.len()
        && value
            .iter()
            .zip(expected.iter())
            .all(|(&actual, &expected)| {
                let actual = if (b'A' as u16..=b'Z' as u16).contains(&actual) {
                    actual + 32
                } else {
                    actual
                };
                actual == expected as u16
            })
}

fn starts_with_path(value: &[u16], prefix: &[u16]) -> bool {
    if value.len() <= prefix.len() {
        return false;
    }

    let value_prefix = String::from_utf16_lossy(&value[..prefix.len()]);
    let expected = String::from_utf16_lossy(prefix);
    value_prefix.to_lowercase() == expected.to_lowercase() && is_path_separator(value[prefix.len()])
}

fn equal_path(left: &[u16], right: &[u16]) -> bool {
    String::from_utf16_lossy(left).to_lowercase() == String::from_utf16_lossy(right).to_lowercase()
}

fn trim_trailing_separators(mut path: &[u16]) -> &[u16] {
    while path.len() > 3 && path.last().copied().is_some_and(is_path_separator) {
        path = &path[..path.len() - 1];
    }
    path
}

fn skip_whitespace(value: &[u16], mut index: usize) -> usize {
    while index < value.len() && is_whitespace(value[index]) {
        index += 1;
    }
    index
}

fn is_whitespace(value: u16) -> bool {
    value == b' ' as u16 || value == b'\t' as u16
}

fn is_path_separator(value: u16) -> bool {
    value == b'\\' as u16 || value == b'/' as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().collect()
    }

    fn recover(command: &str, existing: &[&str]) -> Result<RecoveredCommand, RecoveryError> {
        let command = wide(command);
        let profile = wide(r"C:\Users\Edward Laverick");
        let shim = wide(r"C:\Users\Edward.exe");

        recover_command(&command, &profile, &shim, |candidate| {
            existing
                .iter()
                .any(|path| equal_path(candidate, &wide(path)))
        })
    }

    #[test]
    fn recovers_profile_executable_and_preserves_raw_arguments() {
        let result = recover(
            r#"C:\Users\Edward Laverick\Tools\My App\app.exe --verbose "two words" --path=C:\Temp"#,
            &[r"C:\Users\Edward Laverick\Tools\My App\app.exe"],
        )
        .unwrap();

        assert_eq!(
            String::from_utf16_lossy(&result.executable),
            r"C:\Users\Edward Laverick\Tools\My App\app.exe"
        );
        assert_eq!(
            String::from_utf16_lossy(&result.arguments),
            r#" --verbose "two words" --path=C:\Temp"#
        );
    }

    #[test]
    fn supports_executable_without_arguments() {
        let result = recover(
            r"C:\Users\Edward Laverick\Apps\tool.exe",
            &[r"C:\Users\Edward Laverick\Apps\tool.exe"],
        )
        .unwrap();

        assert!(result.arguments.is_empty());
    }

    #[test]
    fn supports_com_executables() {
        let result = recover(
            r"C:\Users\Edward Laverick\Tools\legacy.com /x",
            &[r"C:\Users\Edward Laverick\Tools\legacy.com"],
        )
        .unwrap();

        assert_eq!(String::from_utf16_lossy(&result.arguments), " /x");
    }

    #[test]
    fn rejects_executables_outside_the_profile() {
        assert_eq!(
            recover(
                r"C:\Users\Edward.exe --something",
                &[r"C:\Users\Edward.exe"],
            ),
            Err(RecoveryError::CommandLineDoesNotStartWithProfile)
        );
    }

    #[test]
    fn rejects_command_lines_outside_the_profile() {
        assert_eq!(
            recover(
                r"C:\Program Files\Vendor\tool.exe --flag",
                &[r"C:\Program Files\Vendor\tool.exe"],
            ),
            Err(RecoveryError::CommandLineDoesNotStartWithProfile)
        );
    }

    #[test]
    fn rejects_quoted_command_lines() {
        assert_eq!(
            recover(
                r#""C:\Users\Edward Laverick\Apps\tool.exe" --flag"#,
                &[r"C:\Users\Edward Laverick\Apps\tool.exe"],
            ),
            Err(RecoveryError::CommandLineDoesNotStartWithProfile)
        );
    }

    #[test]
    fn refuses_ambiguous_existing_executable_prefixes() {
        assert_eq!(
            recover(
                r"C:\Users\Edward Laverick\Tools\Suite.exe Files\app.exe --flag",
                &[
                    r"C:\Users\Edward Laverick\Tools\Suite.exe",
                    r"C:\Users\Edward Laverick\Tools\Suite.exe Files\app.exe",
                ],
            ),
            Err(RecoveryError::AmbiguousExecutable)
        );
    }

    #[test]
    fn ignores_exe_text_that_is_not_a_boundary() {
        let result = recover(
            r"C:\Users\Edward Laverick\Apps\tool.exe.config\runner.exe --flag",
            &[r"C:\Users\Edward Laverick\Apps\tool.exe.config\runner.exe"],
        )
        .unwrap();

        assert_eq!(
            String::from_utf16_lossy(&result.executable),
            r"C:\Users\Edward Laverick\Apps\tool.exe.config\runner.exe"
        );
    }

    #[test]
    fn matches_profile_prefix_case_insensitively() {
        let command = wide(r"c:\users\EDWARD LAVERICK\Apps\tool.exe --flag");
        let profile = wide(r"C:\Users\Edward Laverick");
        let shim = wide(r"C:\Users\Edward.exe");

        let result = recover_command(&command, &profile, &shim, |candidate| {
            equal_path(candidate, &wide(r"C:\Users\Edward Laverick\Apps\tool.exe"))
        })
        .unwrap();

        assert_eq!(
            String::from_utf16_lossy(&result.executable),
            r"c:\users\EDWARD LAVERICK\Apps\tool.exe"
        );
    }

    #[test]
    fn quotes_executable_and_preserves_arguments() {
        let executable = wide(r"C:\Users\Edward Laverick\Apps\My App\app.exe");
        let arguments = wide(r#" --mode "a value" --quiet"#);
        let child = build_child_command_line(&executable, &arguments);

        assert_eq!(
            String::from_utf16_lossy(&child),
            r#""C:\Users\Edward Laverick\Apps\My App\app.exe" --mode "a value" --quiet"#
        );
    }

    #[test]
    fn doubles_backslashes_before_embedded_quotes() {
        let executable = wide(r#"C:\Users\Edward Laverick\Apps\app\"name.exe"#);
        let child = build_child_command_line(&executable, &[]);
        assert_eq!(
            String::from_utf16_lossy(&child),
            r#""C:\Users\Edward Laverick\Apps\app\\\"name.exe""#
        );
    }
}
