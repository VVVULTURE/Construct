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

* selection filters for sketch curves, points, profiles and joints (FND-11)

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

## Phase 6 — Additive manufacturing

* parts opened in the user's own slicing programs (AM-02), done

## Phase 7 — CAM

Taken out on 2026-12-25: Construct makes no programs for machines. How a part is made shapes what Lightest and Join design.

## Phase 8 — Simulation

* linear static FEA with tetrahedral meshing (SI-01–SI-03)

This needs a mesher and solver choice.

## Phase 9 — Ecosystem

* plug-in API over the existing `Command` layer (AP-02, AP-03)
* an MCP server exposing commands (AP-04)
* MBD/PMI (DW-06)

## Not planned

* Anything in a cloud (hubs, sharing, comments, working on one design together, rendering, generative outcomes): Construct
  works on the computer it is on, without a network. Only the look for a newer version asks GitHub, and it can be switched off.
* What was still missing of the features that FEATURE_STATUS.md has as "As far as it is wanted" or "Not planned" (owner, 2026-12-25).
* Native import of proprietary formats such as f3d or sldprt (IO-05): no open specification.
* A slicer of our own, printer connections and resin files (AM-03 to AM-07, AM-10): taken out on 2026-12-24.
* Programs for machines: milling, turning, cutting, nesting and all that goes with them (CM-01 to CM-11, CM-13): taken out on
  2026-12-25. They are in the history up to release 0.1.0.245.
* An AI assistant (AP-05) and SpaceMouse support.
* Electronics (EC-*), probing and machine connection (CM-12, CM-14), moulding and
  electronics cooling simulation (SI-11, SI-12), metal printing and its simulation (AM-08, AM-09).
