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
* Neither imports a networking library such as ws2_32, winhttp or wininet. Construct made no
  network connections then.

## Network, since 0.1.0.251 (not part of the audit above)

The app makes one kind of connection (`crates/construct-app/src/update.rs`), with `ureq` and `rustls` and the root certificates
that come with `webpki-roots`; the command line tool makes none.

* At the start, unless switched off in Preferences, and from Help: the newest release of this project is asked for at
  `api.github.com`. Nothing about the user, the computer or a design is sent beyond what any request has.
* Only after the user presses Download: the file is fetched, over HTTPS alone, from this project's own releases on GitHub; any
  other address in the answer is refused, and so is an answer without a size and a SHA-256 checksum.
* The file goes to the Downloads folder under a temporary name, gets its own when size and checksum are right, never replaces a
  file, and is deleted when they are not. The checksum is compared again right before the installer is started, which happens only
  when the user presses Install now.
* The releases are not signed: the checksum comes from GitHub as the file does, so it guards against a damaged file, and not
  against somebody who has taken over the project's account there.

New licences by this: ring (Apache-2.0 and ISC), rustls-webpki and untrusted (ISC), webpki-roots (CDLA-Permissive-2.0).

## Scripts

Scripts (`.rhai`) are programs, so they are held in rather than trusted (crate `construct-script`,
test `scripts_are_kept_in`):

* The language is built without modules, custom syntax and the clock, `eval` is switched off, and no
  function given to it opens files, sockets or processes. A script can only issue the app's own
  commands on a copy of the design.
* Limits on steps, depth of calls, sizes of text, lists and maps, memory taken, what is printed and
  the number of commands. The user can stop a run.
* Nothing runs by itself: opening a script, or a design, runs nothing.
* What is not limited: how long the geometry kernel works on one step.

This is a design and a set of tests, not an outside audit of the language's implementation.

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
