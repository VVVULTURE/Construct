# Roadmap

Phases follow the project brief and the research document's staging (§23 "stage" column). Every
feature ID is in FEATURE_STATUS.md with its current status; this file is the order of work.
A phase is "done" when its features are **Tested**, not just written.

## Phase 1 — Foundation  ✅ mostly done

Done:

* kernel abstraction and ogeom backend
* units and expressions
* parameters
* document model and commands
* undo/redo
* persistent naming
* native file format
* viewport and selection
* headless CLI

Open:

* selection filters and window selection (FND-11)
* B-rep healing exposed as a command (FND-03)
* construction axes and points (CP-04)

## Phase 2 — Core CAD  🟡 in progress

Done:

* sketcher with constraints, dimensions and drag
* extrude (one side, symmetric, two sides)
* revolve
* primitives
* fillet, chamfer and shell
* combine
* move
* body mirror and pattern
* STEP, STL, OBJ and 3MF
* print checks
* Design/Make workspaces

Next, in this order:

1. Sketch: trim/extend, offset, sketch fillet, slot, polygon, spline, ellipse, project/include
   geometry (SK-02, SK-07), sketch pattern/mirror (SK-08).
2. Extrude to object, taper and thin extrude; Hole feature with counterbore/countersink
   (SO-01, SO-07).
3. Feature-level pattern and mirror, scale and align (SO-19, SO-20, SO-21).
4. Sweep and loft. ogeom has both, so this is mostly wiring and naming (SO-03, SO-04).
5. Components and occurrences (CP-01), and material density for real mass (AS-07, CP-09).
6. IGES through ogeom (IO-02); DXF/SVG sketch import and export (IO-03).
7. Command search, a preferences dialog and manipulators in the view (UI-02, UI-03, UI-05).

## Phase 3 — Advanced geometry

* draft
* split body/face
* press-pull, offset, replace and delete face
* thicken
* rib/web
* thread
* surface tools: patch, trim, extend, stitch, offset (SF-*)
* sheet metal with unfold (SM-*)
* 2D drawings with associative views and DXF/PDF output (DW-01, DW-02, DW-04, DW-07)

Research needed first:

* sheet-metal K-factor bend tables
* a hidden-line removal approach for drawings (ogeom has an HLR crate to evaluate)

## Phase 4 — Assemblies

* joints (rigid, revolute, slider, cylindrical, pin-slot, planar, ball) with limits (AS-01–AS-03)
* interference checks (AS-06)
* motion study (AS-04)
* bill of materials (CP-08)
* derived/external references (CP-03)
* versions and milestones stored in the file or a folder (DM-02)

## Phase 5 — Rendering and animation

* PBR viewport and environment lighting (RN-01)
* a path tracer, which could be wgpu compute (RN-02)
* exploded views and storyboards (AN-01)

## Phase 6 — Additive manufacturing (beyond the current checks)

* print setup with machine profiles
* orientation search
* supports
* an FFF slicer producing G-code (AM-03–AM-06)

Before writing our own slicer, consider integrating with an existing open-source slicer.

## Phase 7 — CAM

* setups and stock
* tool library
* 2D and drilling toolpaths
* 3D adaptive/parallel toolpaths
* simulation
* post-processors (CM-01–CM-04, CM-09, CM-10)

Each needs its own research note; toolpath robustness is the risk.

## Phase 8 — Simulation and electronics

* linear static FEA with tetrahedral meshing (SI-01–SI-03)

This needs a mesher and solver choice. Electronics (EC-*) is probably best served by
interoperating with KiCad rather than reimplementing it.

## Phase 9 — Ecosystem

* plug-in API over the existing `Command` layer (AP-02, AP-03)
* an MCP server exposing commands (AP-04)
* MBD/PMI (DW-06)

## Not planned

* Cloud hubs (DM-01) and cloud rendering (RN-03): Construct is local-first.
* Native import of proprietary formats such as f3d or sldprt (IO-05): no open specification.
* Generative design (GD-*) waits on simulation.
