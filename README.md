# SpaceShim

SpaceShim is a small Windows compatibility shim for applications that pass an
unquoted executable path to `CreateProcessW`.

When `CreateProcessW` is called with a null `lpApplicationName`, Windows may
probe executable names at whitespace boundaries. For a profile named
`C:\Users\Edward Laverick`, an unquoted launch beginning with that path
can select `C:\Users\Edward.exe` before the intended executable.

SpaceShim uses that Windows resolution behaviour. Its generic build output is
`spaceshim.exe`; after downloading it, the user renames the file to the
short prefix Windows is probing (for example, `Edward.exe`) and places it
in `C:\Users`.

## Build

GitHub Actions builds a Windows x64 MSVC executable and runs the parser tests,
format check, and Clippy. Download the `spaceshim-windows-x64` artifact from a
successful [Actions run](https://github.com/elaverick/spaceshim/actions).

## Install

1. Download `spaceshim.exe` from a successful GitHub Actions run.
2. Rename it to match the first component of the user profile directory.
   For `C:\Users\Edward Laverick`, the filename is `Edward.exe`.
3. Copy it to `C:\Users\Edward.exe`. Writing in this directory may
   require administrative permission.
4. Test with a harmless application before relying on it.

The program does not rename itself. A running Windows executable cannot
reliably replace or rename its own image file; manual renaming is predictable
and avoids a self-installing program requiring additional privileges.

## Recovery behaviour

The shim captures the original UTF-16 command line with `GetCommandLineW`.
It looks for an existing `.exe` or `.com` path that:

- begins with the exact current `USERPROFILE` path;
- ends at an executable extension followed by whitespace or the end of the
  command line; and
- is the only matching executable candidate.

If exactly one candidate exists, SpaceShim launches it with an explicit
`lpApplicationName`, quotes the executable token correctly, and preserves the original argument suffix verbatim.
It waits for the child and returns the child's exit code. For a normal launch,
the current working directory, environment, startup information, and
inheritable handles are passed through.

If `CreateProcessW` fails with `ERROR_ELEVATION_REQUIRED` (740), SpaceShim retries the
recovered executable through `ShellExecuteExW` using the `runas` verb. Windows then displays
its standard UAC consent prompt for that recovered executable. SpaceShim
never elevates merely because it encountered an executable: the fallback is
used only after the normal creation attempt specifically reports error 740.
If the user cancels the prompt, the executable is not started and the
cancellation is logged. Shell error dialogs are suppressed so failures are
reported in the diagnostic log; Windows security prompts remain enabled.
A no-association error (1155) is logged explicitly because it can indicate a
missing or damaged Windows executable/runas association.

The elevated fallback preserves the recovered executable path and arguments
and uses the current working directory. Windows manages the elevation and
token selection. The ShellExecuteEx launch path cannot reproduce every
CreateProcess startup setting or inheritable-handle arrangement, so programs
that depend on redirected standard streams or unusual startup settings may
behave differently when elevated.

When recovery is ambiguous or unsupported, SpaceShim fails closed rather than
guessing and launching a potentially unrelated program. Repeated spaces or
tabs in the part of the command line corresponding to `USERPROFILE` are
mapped back to the actual profile path. Whitespace elsewhere in the executable
path and arguments is left untouched.

### Diagnostics

Every invocation appends diagnostics to:

`%TEMP%\spaceshim.log`

The log records the raw command line, `USERPROFILE`, the shim image path,
whether the profile prefix matched, every executable candidate checked and
whether it exists, the recovered executable, the preserved argument suffix,
the final child command line, process creation, exit code, and any recovery
or launch errors. When elevation is requested, it also records the `runas` retry
and whether UAC consent was cancelled.

The same messages are sent to the Windows debugger output stream
(`OutputDebugStringW`). This is useful when the shim has no visible console.

After testing a failing application, open `%TEMP%\spaceshim.log` and check
whether a new invocation entry appears. If the file is not created, use a
debugger such as DebugView to check the debugger output stream.

## Limitations

- It only handles the unquoted `CreateProcessW` resolution case where the
  original command line begins with the current user profile path.
- A command line with multiple existing executable-prefix candidates is
  considered ambiguous and is not launched.
- It does not repair shell associations, `ShellExecute`, launchers that
  provide an explicit `lpApplicationName`, or custom command resolvers.
- Elevated launches use Windows `runas` handling and cannot preserve all startup
  information or inheritable handles from the original process creation.
- Installing a binary in `C:\Users` changes executable resolution and has
  security implications. Only install a binary built from trusted source.

## Development

The project is written in Rust. All source changes should be committed to
GitHub; build artifacts are produced by GitHub Actions rather than stored in
the repository.

## License

MIT. See [LICENSE](LICENSE).
