# MCP capabilities used in this project

Two MCP servers were available while Construct was built. This file records what each one
offers, what was actually called, and what was deliberately not done. Everything here comes from
real `tools/list` and `tools/call` responses captured on 2026-12-12; nothing is inferred.

**Construct does not depend on either server.** Both were development aids only. Construct builds
and runs with neither installed.

## Construct's own MCP server (`construct mcp`)

Construct ships a Model Context Protocol server in its command-line tool, so AI agents can
build and inspect designs. Run it as a stdio server:

```json
{ "mcpServers": { "construct": { "command": "construct", "args": ["mcp"] } } }
```

(On Windows the installer's optional "add to PATH" task makes `construct` available; otherwise
give the full path to `construct.exe`. The AppImage runs it as `Construct.AppImage cli mcp`.)

It speaks JSON-RPC 2.0, one message per line, protocol version 2025-06-18. Tools:

| Tool | What it does |
|---|---|
| `command_reference` | How commands are written, with a complete example script |
| `new_document`, `open_document`, `save_document` | One open document at a time |
| `apply_commands` | A list of `Command` JSON objects applied atomically, then recomputed; returns the summary |
| `undo`, `redo` | Snapshot history |
| `get_summary` | Parameters, timeline status with errors, bodies with volume, area, centroid, box, mass, face names |
| `get_document_json` | The whole document |
| `export` | STEP, IGES, STL, OBJ or 3MF by file extension |

Agents can do nothing a `construct run` script could not. Files are written only at paths the agent
names, and an existing file is never replaced unless the call passes `overwrite: true`.
Tested by `mcp::tests::an_agent_builds_checks_saves_and_exports` and by a stdio smoke run of the
release binary.

## Autodesk Fusion MCP (Fusion's built-in MCP server)

### Discovery

Only `initialize` and `tools/list` were called. It exposes 4 tools:

| Tool | What it offers (from its own descriptions) |
|---|---|
| `fusion_mcp_read` | Read-only queries: licensing/entitlement, projects, documents, API documentation search (classes, members, descriptions), viewport screenshot, active command |
| `fusion_mcp_execute` | `featureType` is one of `script` (runs a Fusion API Python script in the active document), `document`, `purchase` (opens the purchase manager), `editImage`, `generatePowerpoint`, `powerpointSchema`, `previewImage` |
| `fusion_mcp_update` | `undo` / `redo` in the active document |
| `fusion_mcp_electronics_read` | Read Fusion Electronics schematic/board/library entities (requires an Electronics document) |

### What this means for validation

The only way to build geometry through this server is `fusion_mcp_execute` with
`featureType: "script"`, which runs arbitrary Fusion API Python in the active document. A
validation pass would therefore have to:

1. create a **new, empty** document;
2. script the same model as a Construct test, for example the bracket in `examples/bracket.json`;
3. read back volume and area with a script;
4. compare them with Construct's numbers;
5. close the document without saving.

### What was done and why

* **Not run.** No geometry was created in Fusion, and no user document was opened, read or
  changed.
* Reason 1: using a commercial product as an oracle to build a competing product may conflict with
  its licence terms. That is the user's call, so it has been left as a question for them.
* Reason 2: Construct's tests already check against exact analytic answers (TESTING.md). These
  are stronger than another program's tessellated numbers for the shapes tested so far.
* Known hazards, from earlier sessions, if validation is ever run:
  * never set `app.isOffLine`;
  * modal pop-ups block script execution;
  * use only new, isolated documents and never touch existing designs.

As a result, **no feature in FEATURE_STATUS.md is "Validated against reference."**

## REA — Reverse Engineer Anything (rea-agents 7.0.0)

### Discovery

REA was installed locally into the session scratchpad and spoken to over stdio MCP. It exposes
274 tools, covering:

* native disassembly and decompilation;
* PE/ELF/Mach-O inspection;
* binary hardening;
* release exposure audits;
* Rust, Go, .NET, Android, web, Electron and firmware analysis;
* debugger sessions (gdb/rizin/Frida);
* artifact comparison and reconstruction ledgers.

### Use in Construct

REA's reverse-engineering tools are **not** used to study Autodesk software. Construct is designed
from public documentation and the research document, not from Fusion's binaries.

REA was used for one thing: **auditing Construct's own release binaries** before calling them
shippable. These four tools were run on `construct.exe` and `construct-app.exe`:

* `inspect_binary_hardening`
* `inspect_pe_imports`
* `inspect_rust_binary`
* `audit_release_exposure`

docs/SECURITY_AUDIT.md has the findings and the fix (Control Flow Guard) with before/after
results.

## Other MCP servers in the environment

Other servers were connected to the development environment, for unrelated services. None is
used by Construct or its build, and none was called for this project.
