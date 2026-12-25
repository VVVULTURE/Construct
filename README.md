# Construct

Construct is an open-source parametric CAD application written in Rust. It is in early development.
You can sketch with constraints, extrude and revolve, and use fillets, chamfers, shells, booleans,
patterns and mirrors, all driven by named parameters and a feature timeline. Parts export to STEP,
STL, OBJ and 3MF, with checks for 3D printing.

It is **not** a replacement for Autodesk Fusion or any commercial CAD system. FEATURE_STATUS.md
lists, honestly, which of the 169 researched capabilities exist: most do not yet. The
[user guide](docs/USER_GUIDE.md) covers the everyday things.

![Design workspace](docs/screenshots/design.png)

| Sketch with dimensions driven by parameters | Feature dialog with live preview | Make (3D print) checks |
|---|---|---|
| ![](docs/screenshots/sketch.png) | ![](docs/screenshots/extrude.png) | ![](docs/screenshots/make.png) |

## What works today

* **Parameters and units**: named parameters with expressions (`len / 4 + 2 mm`, `sqrt(a^2+b^2)`)
  and dimension checking. Any dimension or feature field takes an expression.
* **Sketcher**: lines, rectangles (corner and centre), circles (centre and 3-point), arcs
  (centre and 3-point), polygons, slots, points, splines, conics and ellipses, with 12 geometric constraints and driving
  dimensions. Fillet, chamfer, trim, extend, break, offset, mirror and rectangular/circular pattern tools.
  A Levenberg–Marquardt solver reports degrees of freedom and names conflicting constraints.
* **Solid features**: extrude (one side, symmetric, two sides or up to a face, with taper),
  revolve, loft, sweep, coil, thread, hole (simple, counterbore, countersink), rib, pipe, box,
  cylinder, sphere, cone, torus, fillet, chamfer, shell, draft, press-pull, delete face, split,
  scale, thicken, offset body, text (emboss/engrave), emboss (sketch profiles on flat or curved faces), combine, move/rotate, mirror and
  linear/circular pattern.
* **Construction geometry**: planes (offset, three points, at an angle, midplane) and axes
  (two points, along an edge, where two planes meet).
* **Sheet metal**: contour flange from an open sketch chain, and unfold to a flat pattern with a
  K-factor.
* **Parametric timeline**: suppress, roll back, reorder and delete with dependents. Recompute is
  incremental, and a failed feature reports its error without breaking the rest.
* **Stable references**: faces and edges are named from how they were made (`f2:s13&f2:s14` is the
  edge between the sides from sketch curves 13 and 14 of feature 2). A fillet therefore stays on
  its edge when upstream dimensions change.
* **Materials**: 23 physical materials; mass, centre of mass and inertia tensor.
* **Drawings**: front/top/right/iso views with hidden lines, automatic scale, overall dimensions and
  a title block, to PDF, SVG or DXF.
* **Files**:
  * `.construct` native format, with atomic save and a backup.
  * STEP and IGES import/export (exact B-rep).
  * STL, OBJ and 3MF import/export.
  * DXF and SVG import into sketches.
* **3D printing**: checks that parts are closed, and opens them in the slicing programs you choose
  (OrcaSlicer, Bambu Studio, PrusaSlicer, Cura or any other).
* **CAM**: 2.5D milling (area clearing, finishing, drilling) and laser/waterjet profile cutting,
  to G-code. No toolpath has been run on a machine yet.
* **Surfaces**: surface extrude and revolve, planar and boundary patches, trim, stitch into
  solids, unstitch, reverse normal.
* **Simulation**: linear static stress (voxel hex mesh, checked against beam theory), with
  materials, fixed faces, forces and pressures, displacement, von Mises and safety factor;
  natural frequencies; steady-state heat conduction and thermal stress.
* **Assembly**: constraints (mate, flush, concentric, angle, parallel), joints between bodies (rigid, revolute, slider, cylindrical, planar, ball) and
  interference/clearance checks.
* **Headless CLI**: the same engine as the app, for scripts and CI (`construct mill`,
  `construct drawing`, `construct export` and more).
* **Scripts**: small programs with loops and conditions that build things, held away from files and the
  network, one step to undo each (Add-ins > Script, `construct run`).
* **MCP server**: `construct mcp` lets AI assistants build and edit models through the same
  command layer as the app.

None of this has been checked against Autodesk Fusion yet; see FEATURE_STATUS.md for what is
tested and how.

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
| `construct-io` | `.construct` archives, 3MF, export, import, drawings |
| `construct-drawing` | 2D drawing sheets: layout, PDF/SVG/DXF writers |
| `construct-slice` | Milling, turning, cutting and nesting: toolpaths, their checks and G-code |
| `construct-fea` | linear static stress analysis |
| `construct-form` | free-form shapes: cages, their smooth surfaces and spline patches |
| `construct-generative` | shape optimisation for several load cases |
| `construct-cli` | the `construct` command-line tool |
| `construct-app` | the desktop app (egui + wgpu) |

See ARCHITECTURE.md for the design, ROADMAP.md for what comes next, and TESTING.md for how it is
verified.

## Licence

Construct is licensed under the GNU GPL, version 3 or later (see LICENSE). The geometry kernel,
ogeom, is LGPL-2.1; `vendor/ogeom-hlr`, `vendor/ogeom-offset`, `vendor/ogeom-algo` and `vendor/ogeom-bool` are copies of four of its crates with small corrections (see their CHANGED.md).
`vendor/egui-wgpu` is a copy of that crate, MIT or Apache-2.0, with one line changed. ARCHITECTURE.md explains the choice.

"Autodesk" and "Fusion" are trademarks of Autodesk, Inc. Construct has no connection to Autodesk.
The research document that guided the project compares against Fusion only to describe common CAD
capabilities.
