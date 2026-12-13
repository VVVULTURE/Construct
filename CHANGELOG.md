# Changelog

## 0.1.0 — 2026-12-12 (unreleased)

First working version.

### Parameters and units

* Expressions with units and functions, dimension checking, and dependency-ordered evaluation
  with cycle detection.
* Parameter table with CSV import/export.

### Sketcher

* Points, lines, circles and arcs.
* 12 constraint types, and dimensions as expressions.
* Levenberg–Marquardt solver with DOF and conflict reporting, and drag solving.
* Profile and region detection.

### Modelling

* Kernel contract with an ogeom 0.24.3 backend.
* Features:
  * sketch on an origin plane, construction plane or face;
  * extrude (one side, symmetric, two sides; new, join, cut, intersect);
  * revolve;
  * box, cylinder, sphere, cone, torus;
  * fillet, chamfer, shell;
  * combine;
  * move/rotate;
  * mirror;
  * linear/circular pattern;
  * offset construction plane;
  * STEP and mesh import.
* Persistent face/edge naming from lineage.
* Incremental recompute.
* Commands with undo/redo.
* Timeline: suppress, rollback, reorder, cascade delete.

### Files

* `.construct` archive with atomic save and `.bak`.
* STEP, STL (binary/ASCII), OBJ and 3MF export and import.
* Mesh analysis and repair for 3D printing.

### Command-line tool

* `construct` CLI: new, info, check, set, run, import, export, bench.

### Desktop app

* egui/wgpu viewport with picking.
* Sketch editor.
* Feature dialogs with live preview.
* Parameters window.
* Make workspace: overhangs, layer section, export.
* Recovery copies.
* Scripted screenshot mode.

### Tests, performance and hardening

* 54 automated tests.
* 37-feature model recomputes in 105 ms, or 23 ms after editing the last feature.
* Windows builds use Control Flow Guard.
