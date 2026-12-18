# Architecture

## Principles

1. **The kernel is replaceable.** Everything above `construct-geom` talks to geometry only through
   the `KernelSession` trait and opaque handles. Changing kernels means writing one crate.
2. **The document is data.** A `Document` is plain serde data: parameters, an ordered list of
   features and some display state. Geometry is never stored; it is recomputed. Files are small,
   diffable and safe to load, because loading never runs code.
3. **Every change is a command.** The app, the CLI and scripts all change documents only through
   `Command`s. That gives undo/redo, scripting and a future plug-in/MCP API from one place.
4. **Failures are local.** A feature that fails records an error and the rest of the timeline still
   computes, as users of parametric CAD expect.
5. **Honest numbers.** Mass properties come from the exact B-rep. Display meshes are only for
   display and printing checks.

## Layers

```
construct-app (egui/wgpu UI)        construct-cli (headless)
          \                          /
           construct-io  (files: .construct, STEP, STL, OBJ, 3MF)
                 |
           construct-model  (Document, features, naming, Engine, Commands, History)
            /          |             \
 construct-sketch  construct-params  construct-geom  (kernel contract)
                                          |
                                 construct-kernel-ogeom  (ogeom 0.24.3)
 construct-mesh (mesh I/O + analysis, used by io and app)
```

## Units

Internally everything is SI-like with millimetres: lengths in **mm**, angles in **radians**, mass
in kg and time in s. Documents also have a display unit (mm, cm, m, in, ft). A bare number in an
expression takes the document unit, so `10` means 10 mm in a mm document and 10 in in an inch
document. Expressions are checked for dimensions: `10 mm + 2 deg` is an error, not a silent
conversion.

## Kernel decision

Four Rust B-rep options were tried in a bake-off (tools/kernel-bakeoff, docs/KERNEL_BAKEOFF.md).
Each was given the same twelve operations, with answers known exactly: coplanar and tangent
booleans, fillets, an inward shell, extrude, revolve, STEP round-trip, 20 sequential cuts, and
operation history.

* **ogeom 0.24.3** (pure Rust, LGPL-2.1): 12/12 exact, with operation history (modified/generated
  shapes), which persistent naming needs. **Chosen.**
* **cadrum 0.9** (Rust bindings to OpenCASCADE): 4/4 of the cases its API exposes, exact. It is
  kept as the candidate second backend, mainly as a reference oracle and for features ogeom lacks.
  It needs a C++ toolchain and a large native library.
* **truck** and **monstertruck** were not run, because ogeom had already passed every case.
  monstertruck (which has a fillet module) remains a possible future candidate.

## The kernel contract (`construct-geom`)

`KernelSession` owns a set of shapes and hands out `ShapeId` handles. Operations take handles and
return an `OpOut`:

* `body`: the new solid.
* `lineage`: for each face of the result, where it came from: `Face(parent)` (same or modified),
  `FromFace` (generated from a face), `Edge` (e.g. a fillet face), `ProfileSeg(tag)` (the side of
  an extrusion from sketch curve *tag*), `Cap(start|end)` or `Role("+z")` for primitives.
* `warnings`.

Queries cover faces, edges, edge→face adjacency, surface/curve kind, samples, bounds, mass
properties, validity check, tessellation and STEP I/O. The ogeom backend gets lineage from ogeom's
operation history. When history is silent it falls back to geometry, for example matching an
extrusion side to the nearest profile segment.

## Persistent naming (`construct-model/naming.rs`)

This is what keeps "fillet this edge" attached to the same edge after an upstream edit.

* **Face names** are built from lineage when each feature runs:
  * `f3:+z` is the top face of primitive feature 3.
  * `f5:s12` is the side of extrude 5 swept from sketch curve 12; `f5:start` and `f5:end` are its
    caps.
  * `f9:blend[f5:s12&f5:end]` is the fillet face made from that edge.
  * A face that survives an operation keeps its name. A face that splits gets `#k` suffixes,
    ordered by centroid.
* **Edge names** are the sorted names of the two faces they join: `f5:end&f5:s12`.
* **Copies** made by pattern or mirror are prefixed `{feature}.{source}.{k}/`.
* **Resolving** a stored reference tries an exact name first. If the name now matches several
  pieces, it takes the one nearest the stored hint point and direction. If it matches nothing, it
  falls back to the geometry nearest the hint and adds a warning; only after that is it an error.
* **Bodies** are named `BodyId(feature, index)` by the feature that created them, and keep that id
  through join, cut, fillet and the rest.

Test: `fillet_reference_survives_upstream_edit` changes a sketch dimension under a fillet and
checks the same edge is still filleted.

## Recompute engine (`construct-model/engine.rs`)

* Features run in timeline order up to the rollback marker; suppressed features are skipped.
* **Incremental recompute.** Each feature gets a hash chained from:
  * the previous feature's hash;
  * its own JSON;
  * the values of every parameter its expressions reference;
  * the bytes of attachments it uses.

  The longest prefix whose hashes match the last run is reused, with its kernel state, and only
  the rest is recomputed. Editing the last of 37 features takes 23 ms instead of 105 ms.
* Results are a `Scene`: bodies with display meshes and face/edge names, solved sketches with
  their regions, construction planes, and per-feature status (errors and warnings), plus timing
  stats.
* In the app, recompute runs on a worker thread. Jobs coalesce, so dragging a slider never queues
  stale work, and a panic in a kernel call is caught and reported instead of crashing the app.

## Sketches (`construct-sketch`)

* **Entities**: points, plus lines, circles and arcs that refer to points.
* **Constraints** each produce residual equations. Dimensional constraints hold an expression,
  not a number.
* **Solver**: damped Levenberg–Marquardt on all free coordinates.
  * It computes the Jacobian rank to count degrees of freedom, and finds which constraints conflict
    by removing them one at a time.
  * Dragging adds weighted "stay near the cursor" equations, so the sketch moves minimally.
* **Profiles**:
  * Curves are joined into loops by shared or coincident endpoints.
  * Loops are nested by even–odd containment into regions (an outer loop plus holes).
  * Each region has a key, the sorted curve ids of its loops, so a selected profile stays selected
    when dimensions change.

## File format

A `.construct` file is a zip archive holding:

* `manifest.json`: format id, version and the app version.
* `document.json`: the `Document`.
* `attachments/…`: embedded imports (STEP text, meshes).

Load and save rules:

* **Loading** refuses a newer format version, unsafe member names (absolute, `..`, drive letters), members that
  expand past 512 MiB, and more than 10 000 entries. Mesh readers stop where 32-bit vertex numbers run out (about 1.4 billion triangles).
* **Saving** writes a temporary file, reads it back to verify it, keeps the old file as `.bak`, and
  then renames. A failed save never damages the existing file.
* The CLI's `new` and `export` refuse to overwrite existing files.
* The app writes a recovery copy to the temp folder every two minutes while there are unsaved
  changes.

## Security notes

* Imported files are parsed, never executed, and readers have size limits. STEP is read by ogeom's
  parser; STL, OBJ and 3MF by Construct's own readers, which reject truncated or oversized input.
* There is no network access in any binary. The REA import audit shows no networking DLLs; see
  docs/SECURITY_AUDIT.md.

## Licence reasoning

Construct is **GPL-3.0-or-later**:

* The kernel, ogeom, is LGPL-2.1-only. LGPL code may be combined into a GPL-3 program (LGPL-2.1
  §3), and a GPL program with full source meets the LGPL's relinking requirement automatically.
  Statically linking ogeom into an MIT or Apache Construct would instead need extra care to stay
  compliant.
* A CAD application is an end-user program whose value is its code. Copyleft keeps derived
  versions open, which is what the project is for. Users still own the files they make: the GPL
  does not apply to documents a program produces.
* OpenCASCADE, the likely second backend, is LGPL-2.1 with an exception, which is also compatible.

The only non-permissive dependencies are the 17 ogeom crates (LGPL-2.1-only); every other
dependency is MIT, Apache-2.0, BSD, Zlib, ISC or Unicode licensed. Checked with `cargo metadata`
on 2026-12-12.

## Name

"Construct" is a working name. It is a common word, and other software products use it, notably
the Construct game engine by Scirra. Before any public release the name should be checked for
trademark conflicts in the software class.
