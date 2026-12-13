# Construct

Construct is an open-source parametric CAD application written in Rust. It is in early development.
You can sketch with constraints, extrude and revolve, and use fillets, chamfers, shells, booleans,
patterns and mirrors, all driven by named parameters and a feature timeline. Parts export to STEP,
STL, OBJ and 3MF, with checks for 3D printing.

It is **not** a replacement for Autodesk Fusion or any commercial CAD system. FEATURE_STATUS.md
lists, honestly, which of the 169 researched capabilities exist: most do not yet.

![Design workspace](docs/screenshots/design.png)

| Sketch with dimensions driven by parameters | Feature dialog with live preview | Make (3D print) checks |
|---|---|---|
| ![](docs/screenshots/sketch.png) | ![](docs/screenshots/extrude.png) | ![](docs/screenshots/make.png) |

## What works today

* **Parameters and units**: named parameters with expressions (`len / 4 + 2 mm`, `sqrt(a^2+b^2)`)
  and dimension checking. Any dimension or feature field takes an expression.
* **Sketcher**: lines, rectangles, circles, arcs and points, with 12 geometric constraints and
  driving dimensions. A Levenberg–Marquardt solver reports degrees of freedom and names conflicting
  constraints. Points can be dragged, and closed profiles are found automatically.
* **Solid features**: extrude (one side, symmetric or two sides), revolve, box, cylinder, sphere,
  cone, torus, fillet, chamfer, shell, combine (join/cut/intersect), move/rotate, mirror,
  linear/circular pattern, and offset construction planes.
* **Parametric timeline**: suppress, roll back, reorder and delete with dependents. Recompute is
  incremental, and a failed feature reports its error without breaking the rest.
* **Stable references**: faces and edges are named from how they were made (`f2:s13&f2:s14` is the
  edge between the sides from sketch curves 13 and 14 of feature 2). A fillet therefore stays on
  its edge when upstream dimensions change.
* **Files**:
  * `.construct` native format, with atomic save and a backup.
  * STEP import/export (exact B-rep).
  * STL, OBJ and 3MF import/export.
* **3D printing**: watertightness and orientation checks, overhang analysis and colouring, a layer
  section preview, and 3MF/STL export at a chosen tolerance.
* **Headless CLI**: the same engine as the app, for scripts and CI.

## Install

Download from [Releases](https://github.com/VVVULTURE/Construct/releases):

| System | File |
|---|---|
| Windows 10/11 (x64) | `Construct-…-windows-x64-setup.exe` (installer: Start menu, `.construct` file type, optional `construct` on PATH), or the portable `.zip` |
| Debian, Ubuntu, Mint… | `construct-cad_…_amd64.deb` (`sudo apt install ./construct-cad_…_amd64.deb`) |
| Any x86_64 Linux | `Construct-…-linux-x86_64.AppImage` (`chmod +x` and run; `./Construct….AppImage cli --help` runs the command-line tool) |

Each push to `main` also builds these installers as workflow artifacts (Actions tab). The
installers are unsigned, so Windows SmartScreen will warn on first run.

## Build and run

Needs Rust 1.90 or later (developed on 1.99.1) and a GPU with Vulkan, DirectX 12 or Metal.

```sh
cargo run --release -p construct-app                       # the desktop app
cargo run --release -p construct-app -- part.construct     # open a file
cargo run --release -p construct-cli -- --help             # the headless CLI
cargo test --workspace                                     # all tests
```

Try the example: `construct new bracket.construct`, then
`construct run bracket.construct examples/bracket.json`. Open the result in the app and change
`thk` or `len` in **Edit → Parameters**.

### Using the app

| Action | How |
|---|---|
| Orbit | middle-drag, or left-drag on empty space |
| Pan | right-drag or shift + middle-drag |
| Zoom | mouse wheel (zooms at the cursor) |
| Select | click a face or edge; shift adds to the selection; double-click selects the body |
| Sketch | **S**, then click a planar face or an origin plane in the browser |
| Sketch tools | **L** line, **R** rectangle, **C** circle, **A** arc, **P** point, **D** dimension, **X** construction |
| Extrude | **E**. Click profiles in the view to choose them; with none chosen, all are used |
| Edit a feature | double-click it in the timeline; right-click for suppress, roll back, rename and delete |
| Undo / redo / save | Ctrl+Z / Ctrl+Y / Ctrl+S |

## Project layout

| Crate | What it is |
|---|---|
| `construct-params` | units, expressions, parameter table |
| `construct-sketch` | 2D sketch model, constraint solver, profile/region detection |
| `construct-geom` | the kernel contract (`KernelSession` trait) and geometry types |
| `construct-kernel-ogeom` | the kernel backend on [ogeom](https://crates.io/crates/ogeom) |
| `construct-model` | document, features, persistent naming, recompute engine, commands, undo |
| `construct-mesh` | triangle meshes: STL/OBJ, analysis, repair, sections |
| `construct-io` | `.construct` archives, 3MF, export, import |
| `construct-cli` | the `construct` command-line tool |
| `construct-app` | the desktop app (egui + wgpu) |

See ARCHITECTURE.md for the design, ROADMAP.md for what comes next, and TESTING.md for how it is
verified.

## Licence

Construct is licensed under the GNU GPL, version 3 or later (see LICENSE). The geometry kernel,
ogeom, is LGPL-2.1. ARCHITECTURE.md explains the choice.

"Autodesk" and "Fusion" are trademarks of Autodesk, Inc. Construct has no connection to Autodesk.
The research document that guided the project compares against Fusion only to describe common CAD
capabilities.
