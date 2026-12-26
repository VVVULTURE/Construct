# Testing

```sh
cargo test --workspace            # everything (about a minute on a cold build)
cargo test --workspace --release  # same tests, optimised
cargo test --workspace --profile quick  # optimised, without the slow link step: the one to use while working
construct bench 5                 # recompute timings (release build)
```

Most geometry tests compare against an **analytic answer**: a volume or length computed by hand
from the dimensions, with tolerance 1e-6 mm³, or 1e-9 relative for STEP round trips. Reference
volumes never come from another CAD program. The exact values make regressions obvious.

## What was covered first (54 tests on 2026-12-12; there are 426 on 2026-12-20)

| Crate | Tests | What they check |
|---|---|---|
| construct-params | 12 | literals and units, precedence, functions, dimension errors, default units, cycles, CSV, inch documents |
| construct-sketch | 14 | fully/under-constrained DOF, conflicting constraints named, triangle by distances and angle, tangent circle, arcs and symmetry, dimension edits keep topology, bad expressions are non-fatal, drag moves minimally, regions with holes, nested and separate regions, open/branching issues, stable region keys |
| construct-geom | 1 | frame transforms |
| construct-kernel-ogeom | 4 | extrude with hole + lineage, primitive roles + boolean lineage, fillet/shell/transform/mesh, revolve + STEP round trip |
| construct-model | 1 + 7 | parameter change propagates (exact volume); fillet reference survives an upstream edit; cut/join/shell and rollback; sketch on a face, revolve, pattern, mirror, copy naming; chamfer, combine with kept tools, move/rotate, circular pattern, symmetric and two-sided extents, construction planes; errors are reported, not fatal; JSON round trip |
| construct-mesh | 5 | printable cube, STL binary/ASCII round trip, hostile files rejected, orientation repair and hole detection, Z section |
| construct-io | 4 | save/load lossless + atomic + `.bak`; hostile archives refused (zip bomb, unsafe names, newer version); STL/OBJ/3MF exports re-import watertight within 0.5 % volume; STEP export re-imports as an exact solid that can be modelled on |
| construct-app | 6 | camera project/ray agree; ray–triangle; line tool closes a triangle with shared points and auto-horizontal; rectangle + circle → region with hole, dimension edit to 50, drag follows cursor; constraint options follow the selection; picks named faces and edges on a real ogeom body |

## Kernel bake-off

`tools/kernel-bakeoff/bo-ogeom` and `bo-cadrum` are standalone programs that run the same exact
cases on each kernel. Run them with `cargo run --release` in each folder; each writes its output
to `RESULTS.txt`. See docs/KERNEL_BAKEOFF.md.

## GUI checks

The app has a scripted screenshot mode that drives the real UI and captures one frame:

```sh
construct-app examples/bracket.construct --screenshot out.png [--select-body] [--edit FEATURE_ID] [--tool fillet] [--make]
```

The pictures in docs/screenshots were made this way and inspected by eye:

* the design view;
* the sketch editor on feature 1, fully constrained, with parameter-named dimensions;
* the fillet dialog with live preview;
* the Make workspace print report.

This covers rendering, layout and the dialogs. It does not cover mouse interaction; that is
tested at the unit level (sketcher and picking tests above).

## Performance (release, Windows 11, median of 5)

Measured on the developer's PC (see `construct bench`). The model is a plate with N holes:

| Features | Full recompute | + display tessellation | Edit last feature |
|---|---|---|---|
| 2 | 6.4 ms | 7.7 ms | 6.5 ms |
| 11 | 27.7 ms | 31.7 ms | 13.0 ms |
| 37 | 104.6 ms | 116.8 ms | 23.0 ms |

An earlier build took 754.9 ms for the 37-feature case. Four changes made it 7.2× faster:

* bounding boxes instead of volume integration;
* one edge→face map per body;
* face samples instead of per-face area;
* no full validity check after every operation.

## Not yet tested

* Mouse-driven interaction end to end.
* Very large models (thousands of features).
* Files from other CAD systems beyond our own STEP output. Real-world STEP files from other tools
  are the next import test set.
* Any comparison against Autodesk Fusion. Nothing is marked "Validated against reference"; see
  MCP_CAPABILITIES.md.

## Random sessions

`sessions.rs` in construct-app runs the app without a window through random clicks, keys and
typing, each session from its number alone. After every step the design may only have changed
with a step in the history; at the end everything open can be left, the file reads back the
same, undo and redo give the same documents, and the view is that of a new engine. A few run
with the other tests. Many: `CONSTRUCT_SECONDS=600 CONSTRUCT_THREADS=4 cargo test -p
construct-app many_sessions -- --ignored --nocapture`, which prints what was covered. One again,
shortened to the fewest steps: `CONSTRUCT_SEED=10767 cargo test -p construct-app one_session --
--ignored --nocapture`.

## Scripted UI input

`construct-app FILE --screenshot OUT.png --input STEPS.json` replays real pointer and key
events through the app, one step a frame, after the design loads, then takes the shot and
prints the timeline (feature names, `~` = suppressed), the marker and the undo count. The
design file is never saved in screenshot mode. Steps:
`{"click": T}`, `{"double_click": T}`, `{"context": T}` (right-click), `{"down": T}`,
`{"move": T}`, `{"up": T}`, `{"middle": [T, T]}` (middle-button drag), `{"key": "Delete"}` (or `"Ctrl+S"`), `{"text": "abc"}`,
`{"replace": "abc"}` (Ctrl+A then text), `{"tool": "extrude"}` (start a toolbar command), `{"solve": seconds}` (wait until no study or stock simulation is running, at most that long), `{"scroll": points}` (the wheel where the pointer is; negative goes down a panel), `{"wait": frames}`, `{"pause": ms}` (real time;
frames run fast, so separate clicks need a pause of 400+ ms or egui counts a double or
triple click). Home page: `--home` shows it at start; set `CONSTRUCT_CONFIG_DIR` to a test
folder holding `recent.json` (screenshot runs otherwise use a throwaway folder, never the
user's list). A target `T` is
`[x, y]` in screen points or a name: `marker`, `cell:N`, `gap:N` (timeline), `start`,
`back`, `play`, `forward`, `end` (playback buttons), `home` (Home button), `card:N`
(Home page card), `item:KEY` (Home right-click item: open, reveal, copy, dup, rename, remove),
`row:N` (command search result), `world:X Y Z` (a point of the design, in mm, where it is drawn), `handle:KEY` (canvas arrows: presspull, move-x, move-y,
move-z, extrude, fillet, chamfer, shell, revolve, move-turn, section, typed-0, typed-1 (the size boxes of a shape being drawn in a sketch; they keep clear of the mouse, so type instead of clicking), slicer-N, slicer-add-N, slicer-forget-N (with CONSTRUCT_LOGO naming a PNG for sheet-logo); split-plane, split-body, split-face; pattern-both, pattern-whole, pattern-rows, rows-both, rows-whole, look-NAME, looks-GROUP, look-metal, look-roughness, look-clear, look-texture, look-none, look-name, look-keep, tol-kind, tol-0 to tol-4; joint-rest, joint-rest-here, joint-limits, joint-type, joint-type-KIND, joint-slot, joint-link, joint-link-NAME (in the Joint dialog), joint-stop, tl-play, tl-edit and the other timeline menu items after `{"context": "cell:N"}`; sheet-centres, sheet-halfA, sheet-new, sheet-delete, sheet-top, sheet-right, sheet-isometric, sheet-flipA, sheet-dropA, sheet-before, sheet-after, sheet-symbol, sheet-templates, sheet-template0, sheet-template-name, sheet-template-save, sheet-title, sheet-number, sheet-company, sheet-general, sheet-datum0, sheet-revisions, sheet-revision, sheet-rev0 and the targets `sheet:X Y` (sheet mm) and `view:top X Y` (a view's own mm; also front, right, isometric, section-a-a, detail-b) with `--workspace drawing`; pref-orbit, pref-pan, pref-reverse, pref-scale125, pref-in, pref-reset, pref-close after `{"tool": "prefs"}`; version-openN, version-nameN, version-clear, version-clear-yes after `{"tool": "versions"}` (naming and clearing do write the file, so use a copy); Simulation panel buttons: sim-held, sim-load0, sim-heat0, sim-force, sim-pressure, sim-known, sim-heat, sim-run, sim-buckle, sim-stop, sim-cell, sim-stress, sim-movement, sim-read, sim-run0, sim-report (saves beside the picture); cell1, cell2… for Boundary Fill badges). Any name takes an offset: `handle:presspull@0,-60`. A name is resolved when its
step runs, so for a drag give the end point as coordinates (the handle moves meanwhile). Example, drag the history marker
before feature 2: `[{"down":"marker"},{"move":"gap:2"},{"up":"gap:2"},{"wait":5}]`.
