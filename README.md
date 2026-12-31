# SpaceShim

SpaceShim is a small Windows compatibility shim for applications that pass an
unquoted executable path to `CreateProcessW`.

When `CreateProcessW` is called with a null `lpApplicationName`, Windows may
probe executable names at whitespace boundaries. For a profile named
`C:\\Users\\Edward Laverick`, an unquoted launch beginning with that path
can select `C:\\Users\\Edward.exe` before the intended executable.

SpaceShim uses that Windows resolution behaviour. Its generic build output is
`spaceshim.exe`; after downloading it, the user renames the file to the
short prefix Windows is probing (for example, `Edward.exe`) and places it
in `C:\\Users`.

## Build

GitHub Actions builds a Windows x64 MSVC executable and runs the parser tests,
format check, and Clippy. Download the `spaceshim-windows-x64` artifact from a
successful [Actions run](https://github.com/elaverick/spaceshim/actions).

## Install

1. Download `spaceshim.exe` from a successful GitHub Actions run.
2. Rename it to match the first component of the user profile directory.
   For `C:\\Users\\Edward Laverick`, the filename is `Edward.exe`.
3. Copy it to `C:\\Users\\Edward.exe`. Writing in this directory may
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
`lpApplicationName`, quotes the executable token correctly, and preserves
the original argument suffix verbatim. It waits for the child and returns the
child's exit code. The current working directory, environment, startup
information, and inheritable handles are passed through.

When recovery is ambiguous or unsupported, SpaceShim fails closed rather than
guessing and launching a potentially unrelated program. Repeated spaces or
tabs in the part of the command line corresponding to `USERPROFILE` are
mapped back to the actual profile path. Whitespace elsewhere in the executable
path and arguments is left untouched.

### Diagnostics

Every invocation appends diagnostics to:

`%TEMP%\\spaceshim.log`

The log records the raw command line, `USERPROFILE`, the shim image path,
whether the profile prefix matched, every executable candidate checked and
whether it exists, the recovered executable, the preserved argument suffix,
the final child command line, process creation, exit code, and any recovery
or launch errors.
The same messages are sent to the Windows debugger output stream
(`OutputDebugStringW`). This is useful when the shim has no visible console.

After testing a failing application, open `%TEMP%\\spaceshim.log` and check
whether a new invocation entry appears. If the file is not created, use a
debugger such as DebugView to check the debugger output stream.

## Limitations

- It only handles the unquoted `CreateProcessW` resolution case where the
  original command line begins with the current user profile path.
- A command line with multiple existing executable-prefix candidates is
  considered ambiguous and is not launched.
- It does not repair shell associations, `ShellExecute`, launchers that
  provide an explicit `lpApplicationName`, or custom command resolvers.
- UAC elevation, special job-object behaviour, process mitigation policies,
  and unusual handle inheritance arrangements may need additional support.
- Installing a binary in `C:\\Users` changes executable resolution and has
  security implications. Only install a binary built from trusted source.

## Development

The project is written in Rust. All source changes should be committed to
GitHub; build artifacts are produced by GitHub Actions rather than stored in
the repository.

## License

MIT. See [LICENSE](LICENSE).
