# SpaceShim

A small Windows compatibility shim for applications that pass unquoted executable paths to
`CreateProcessW`.

When a caller supplies a null `lpApplicationName`, Windows may probe executable names at
whitespace boundaries. If the affected user's profile path is `C:\\Users\\Edward Laverick`,
a suitably named shim placed at `C:\\Users\\Edward.exe` may be selected before the intended
executable.

SpaceShim aims to detect that invocation, reconstruct the intended executable path, and
launch the original program with an explicit application name.

> **Status: experimental.** This project is an initial proof of concept, not yet a general-purpose
> command-line repair utility. It cannot fix every launcher or every quoting problem. In
> particular, applications that implement their own command resolution, use shell execution,
> or supply a non-null application name may not invoke this shim.

## Installation

1. Download the Windows x64 `spaceshim.exe` artifact from a successful GitHub Actions build.
2. Rename it to the exact executable name required by the affected profile path. For example,
   for a profile directory named `Edward Laverick`, rename it to `Edward.exe`.
3. Copy it to `C:\\Users\\Edward.exe` (administrative permission is normally required).
4. Test with a harmless application before relying on it.

The binary deliberately has a generic name in CI. It does not rename itself: a running Windows
executable cannot reliably replace or rename its own image file, and self-installation would
require additional privilege and failure handling.

## Development

The project is written in Rust and built on GitHub Actions for Windows x64. No local build
artifacts are required or committed.

## Safety and limitations

- The shim must fail closed when it cannot identify one unambiguous target.
- It must not guess by splitting arguments on spaces.
- Re-launches must use an explicit application name to avoid repeating the ambiguity.
- Elevation, console attachment, inherited handles, working-directory semantics, and shell
  associations require dedicated handling and are not promised by the initial prototype.
- Installing an executable in `C:\\Users` changes process-resolution behaviour and has
  security implications. Only install a binary you built or obtained from this repository.

## License

MIT. See [LICENSE](LICENSE).
