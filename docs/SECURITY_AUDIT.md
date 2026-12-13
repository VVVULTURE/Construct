# Release binary audit

On 2026-12-12, Construct's Windows release binaries (`construct.exe`, `construct-app.exe`, x86_64,
MSVC) were checked with REA 7.0.0. The tools run were `inspect_binary_hardening`,
`inspect_pe_imports`, `inspect_rust_binary` and `audit_release_exposure`. All results below are
what REA reported.

## Hardening

| Property | Before | After `-C control-flow-guard` |
|---|---|---|
| ASLR (dynamic base) | enabled | enabled |
| High-entropy VA | enabled | enabled |
| NX / DEP | enabled | enabled |
| Control Flow Guard (`guard_cf`) | **disabled** | **enabled** |
| CFG instrumented | enabled (linker claim only) | enabled |
| Authenticode signature | absent | absent |

The fix is in `.cargo/config.toml`: `rustflags = ["-C", "control-flow-guard"]` for
`x86_64-pc-windows-msvc`. After rebuilding, the CLI and app were smoke-tested again (`check` on
the example and a GUI screenshot), and both ran correctly.

## Imports

* `construct.exe` imports only kernel32, ntdll, bcryptprimitives (random numbers for hash maps)
  and the C runtime.
* `construct-app.exe` adds the expected windowing and graphics DLLs: user32, gdi32, dxgi,
  opengl32, dwmapi, imm32, uxtheme, shell32/ole32 (file dialogs), uiautomationcore (accessibility)
  and setupapi.
* Neither imports a networking library such as ws2_32, winhttp or wininet. Construct makes no
  network connections.

## Exposure

* `native.debug_companions` (medium): `.pdb` files sit next to the executables in
  `target/release`. Don't ship them in release archives; keep them for crash symbolication.
* `native.pdb_path` (low): each exe records its PDB file name. This is acceptable and leaks only a
  file name.
* No extractable payload. Rust dependency metadata is not embedded, because `cargo auditable` is
  not used; consider adding it to release builds.

## Still open

* No code signing (Authenticode). Unsigned binaries will trigger SmartScreen warnings.
* `cargo auditable` for embedded SBOMs.
