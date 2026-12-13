# CONSTRUCT — Autodesk Fusion Research Reference

| | |
|---|---|
| Document | `CONSTRUCT_FUSION_RESEARCH.md` |
| Research dates | 2026-12-12 to 2026-12-13 (tool clocks straddled the two dates) |
| Fusion build studied | 2707.1.23 (Windows), installed locally |
| Audience | Claude Opus 5.5 and human developers designing **Construct**, a new open-source desktop CAD/CAM/CAE application written mainly in Rust |
| Status | Research and planning only. No part of Construct has been implemented. |

**How to read this document.** Start with §1, §3, §24 and §25. Use §4 as the index and §23 as the full comparison table (every capability has an ID such as `SO-12`), and §5–§19 for behaviour. Bracketed tags such as `[FILLET]` are clickable references defined in §28. Statements tagged **(estimate)** or **(recommendation)** are engineering judgement by the author of this document, not facts from Autodesk. Statements tagged **(unverified)** could not be confirmed.

## Contents

1. [Executive Summary](#1-executive-summary)
2. [Research Methodology](#2-research-methodology)
3. [Research Scope and Limitations](#3-research-scope-and-limitations)
4. [Complete Autodesk Fusion Feature Inventory](#4-complete-autodesk-fusion-feature-inventory)
5. [CAD Modeling Reference](#5-cad-modeling-reference)
6. [Assembly and Mechanical Design Reference](#6-assembly-and-mechanical-design-reference)
7. [Rendering and Visualization Reference](#7-rendering-and-visualization-reference)
8. [Animation Reference](#8-animation-reference)
9. [3D Printing and Additive Manufacturing Reference](#9-3d-printing-and-additive-manufacturing-reference)
10. [CAM and CNC Manufacturing Reference](#10-cam-and-cnc-manufacturing-reference)
11. [Simulation and CAE Reference](#11-simulation-and-cae-reference)
12. [Generative Design Reference](#12-generative-design-reference)
13. [Electronics and PCB Reference](#13-electronics-and-pcb-reference)
14. [Technical Drawings Reference](#14-technical-drawings-reference)
15. [Data Management and Collaboration Reference](#15-data-management-and-collaboration-reference)
16. [Import and Export Compatibility Matrix](#16-import-and-export-compatibility-matrix)
17. [API and Plugin Reference](#17-api-and-plugin-reference)
18. [User Interface and Workflow Reference](#18-user-interface-and-workflow-reference)
19. [Extensions and Licensing Dependencies](#19-extensions-and-licensing-dependencies)
20. [Underlying Technical Concepts](#20-underlying-technical-concepts)
21. [Rust Ecosystem and Technology Research](#21-rust-ecosystem-and-technology-research)
22. [MCP Capabilities and Documentation](#22-mcp-capabilities-and-documentation)
23. [Fusion Feature-to-Construct Implementation Matrix](#23-fusion-feature-to-construct-implementation-matrix)
24. [Construct Architecture Recommendations](#24-construct-architecture-recommendations)
25. [Construct Development Roadmap](#25-construct-development-roadmap)
26. [Testing and Validation Requirements](#26-testing-and-validation-requirements)
27. [Known Limitations and Unverified Findings](#27-known-limitations-and-unverified-findings)
28. [Complete Source Bibliography](#28-complete-source-bibliography)

---

## 1. Executive Summary

### 1.1 What Fusion is

Fusion is a single desktop application (Windows and macOS) that joins parametric and direct CAD, surface, T-Spline, mesh and sheet-metal modelling, assemblies, rendering, animation, 2D drawings, CAM, additive preparation, finite element simulation, generative design, and electronics/PCB design over one shared document that is stored in Autodesk's cloud [UI] [BASICS] [TOC]. Heavy solvers (all simulation studies, generative design) run on Autodesk servers [SOLVE]. The whole object model is exposed to Python, C++ and TypeScript through one API [PY] [CPP], and Autodesk now ships MCP servers so AI agents can drive it [MCPD] [MCPC].

### 1.2 The twelve findings that matter most for Construct

1. **The geometry kernel is the project.** Fusion sits on a mature kernel. Nearly every feature in this document is a thin layer over booleans, surface intersection, offsetting, blending and persistent naming. These are the research-grade items (complexity "Research" in §23). Choosing or building the kernel is the first and largest decision (§21, §24).
2. **No pure-Rust kernel is proven at Fusion's level.** Several exist and some are moving very fast, but the young ones have short histories and one or two main authors. The mature open option is OpenCASCADE (C++, LGPL-2.1 with exception) through Rust bindings. NVIDIA open-sourced the SMLib NURBS B-rep kernel under Apache-2.0 in October 2026 [USDBREP], a significant new option that did not exist a year ago.
3. **Licences constrain the architecture.** Some attractive libraries are GPL or AGPL (brepkit AGPL, evalexpr AGPL, libslic3r-based slicers AGPL, TetGen AGPL, Gmsh and CalculiX GPL). Decide Construct's licence before adopting any of them.
4. **Fusion does slice.** The Manufacture workspace creates FFF toolpaths and post-processes them to G-code; MPBF and eBeam toolpaths need the Manufacturing Extension. The Design workspace path "3D Print" can also just export or hand a mesh to an external slicer. These are two different workflows and must not be conflated (§9) [PRINT] [ADDWF] [ADDTUT].
5. **Fusion is not fully available through its API.** Six primitive/rule-fillet feature collections are read-only in the installed API, some assembly-constraint, animation and drawing classes are marked preview, and 685 classes carry a preview marker [API]. Construct should treat "every operation is scriptable from day one" as a differentiator.
6. **Offline and local-first is a real gap.** Fusion's offline mode lasts two weeks at a time and uses last-save-wins syncing [OFFLINE]; simulation requires the cloud [SOLVE]; cloud rendering is being discontinued for US-region hubs in January 2027 and is already absent in India and Germany [RCLOUD].
7. **Licensing is about to change.** Autodesk's plan names, contents and prices are reported to change on 2027-01-28, ending separately sold extensions (§19). This was read second-hand because autodesk.com blocked automated fetching [PLAN1] [PLAN2]. Feature classifications below use the **current** (pre-change) model.
8. **Topological naming is the hardest "invisible" requirement.** Parametric history is only as good as the persistent identity of faces and edges. Design it in from the first commit (§20.6).
9. **A sketch constraint solver is a first-stage deliverable**, not a detail. Fusion offers about 25 constraint creation types in its API [API].
10. **Electronics is a second product.** Its object model is EAGLE-like (nets, signals, pours, libraries) and nearly independent of the B-rep side [API]. Defer it; interoperate with KiCad first **(recommendation)**.
11. **Do not clone Fusion's internals.** Autodesk's Acceptable Use Policy prohibits using its offerings to reverse engineer or replicate the functionality of an offering [AUP]. This research used public documentation, the documented API definitions and the visible UI only. Get legal advice before the project relies on any further use of Fusion (§3.4).
12. **The name "Construct" needs checking.** Scirra holds a registered US mark "CONSTRUCT 3" for game-design software [C3TM]. That is a neighbouring software field (§27).

### 1.3 Recommended strategy (recommendation)

- Build Construct **local-first**, with a plain, versionable project format and no account requirement.
- Put a **kernel abstraction** between the application and any geometry engine. Start on OpenCASCADE through Rust bindings for coverage, keep the abstraction honest by maintaining a second, pure-Rust back end for the simple cases, and re-evaluate the Rust kernels and SMLib at fixed checkpoints.
- Ship in this order: documents, parameters and viewport → sketcher → solids and timeline → assemblies, drawings and exchange → mesh and printing → CAM → simulation → everything else (§25).
- Make the **command layer the public API**: the GUI, Rust plugins, scripts and MCP tools all call the same typed commands.

## 2. Research Methodology

### 2.1 Evidence sources, in the order they were trusted

| Rank | Source | How it was used |
|---|---|---|
| 1 | **Installed Fusion 2707.1.23** | The API definition files were parsed into class, enum, method and property lists [API]. The command inventory of 38 workspaces was enumerated live through the Fusion MCP server with read-only scripts [UI]. Material, tool, post and machine libraries were listed read-only [REF]. |
| 2 | **Autodesk Fusion Help** (help.autodesk.com) | Table of contents with 6,105 entries [TOC]; reference and concept pages read per topic; 2026 release notes [REL]; extension, token and MCP pages. |
| 3 | **Project repositories and registries** | crates.io API [CRATES], GitHub API [GH], licence files and project home pages. |
| 4 | **Web search** | Used for licensing changes, legal terms, advisories, and prior art. Where only a search-engine extract was read, §28 says so. |
| 5 | **Third-party guides** | Used only for the 2027 plan change and Personal Use limits, and flagged wherever used. |

### 2.2 Verification rules applied

- A capability is listed as existing only if it appears in the installed product, its API, or Autodesk's help.
- **Availability** was taken from the extension pages and from extension banners on help pages. "Built-in" in the tables means *no extension requirement was found*, not "included in every subscription tier". Personal Use limits are in §19.4.
- **API** status was derived from the installed definition files. "Yes" means a creation or control entry point was found; "Partial" means some of the capability is reachable; "Read" means inspection only; "Not found" means no entry point was identified (it is not proof that none exists); "Preview" means Autodesk marks it as subject to change. No API call that creates geometry was executed.
- Where a behaviour is described from general engineering knowledge rather than from a source, it is labelled.

### 2.3 What was done to the user's Fusion installation

Read-only queries only: command definitions, library listings, licence type, MCP tool and resource listings. No document was opened, created, modified or saved. Fusion's offline setting was not touched.

## 3. Research Scope and Limitations

### 3.1 In scope

All workspaces and extensions of desktop Fusion; the file formats; the public API; the MCP servers available in this environment; and the technology needed to build a comparable Rust application.

### 3.2 Limits of the evidence

- **No behavioural testing.** Features were not exercised on models. Robustness, performance, numerical accuracy and failure modes of Fusion are therefore not assessed.
- **Help pages were sampled, not all read.** The whole table of contents was reviewed, but only the pages needed for each topic were read, many of them only in their opening part.
- **One licence type on one machine.** The installed copy reports an education licence. The command inventory is what that licence shows.
- **macOS, the web client and the mobile apps were not examined.**
- **autodesk.com blocks automated fetching** (HTTP 403), so marketing, pricing and legal pages there were only seen as search-engine extracts.
- **No project was inspected**, so design-dependent API behaviour was not observed.

### 3.3 Volatility

Fusion ships roughly every one to two months [REL]. Re-verify anything important against current documentation, especially licensing (§19), previews (§17.6) and tokens (§19.5).

### 3.4 Legal and clean-room guidance (not legal advice)

- Build Construct from public documentation, published standards (ISO 10303, ISO 128, ASME Y14.5 and so on), textbooks, papers and permissively licensed code.
- Do not decompile, disassemble or instrument Fusion or its libraries. The reverse-engineering MCP server available here (§22.3) must not be pointed at Fusion.
- Autodesk's Acceptable Use Policy bars using its offerings to "reverse engineer or replicate the functionality" of any offering, including by training AI models [AUP]. Using Fusion output, or Fusion itself as an oracle to build a competing product, is a question for a lawyer **before** it happens.
- Do not copy Autodesk's icons, help text, sample files, material libraries, post processors or thread tables. Create Construct's own, or use openly licensed sources.
- Third-party projects that decode `.f3d` files exist (§21.6). Their legality for Construct is a separate question.
- The T-spline patent US 7,274,364 is shown as expired (anticipated expiry 2024-03-26) [TPAT]. Later related patents were not searched.

## 4. Complete Autodesk Fusion Feature Inventory

This section has two views. **4.1** is the curated capability inventory: an index of 169 capabilities with IDs, grouped by domain. The full comparison table for the same IDs (operations, dependencies, API status, complexity, priority, stage and sources) is in §23. **4.2** summarises what the API exposes, and **§18.5** lists every command found in the installed user interface.

Availability words: *Built-in* = no extension requirement found; *Design / Mfg / Sim / SI Ext* = extension; *Fusion Manage* = separate product; *Cloud* = runs on or needs Autodesk's services; *Tokens* = can be bought per use; *External app* and *Third-party* = not native; *Preview* and *Legacy/retiring* as named. Where two words appear, both apply or either route works.

### 4.1 Capability inventory

#### Foundation (kernel, document, viewport)

| ID | Feature | What it does | Availability |
|---|---|---|---|
| FND-01 | B-Rep topology and geometry core | Faces, edges, vertices, shells, lumps over analytic and NURBS geometry | Built-in |
| FND-02 | Boolean operations | Join, cut, intersect of solid and surface bodies | Built-in |
| FND-03 | Tolerant modeling and healing | Stitch gaps, repair imported geometry | Built-in |
| FND-04 | Tessellation for display and export | Surface/normal deviation, edge length, aspect ratio controls | Built-in |
| FND-05 | Units system | Fixed internal units, user-facing unit strings and conversion | Built-in |
| FND-06 | Parameters and expressions | Named model and user parameters referencing each other | Built-in |
| FND-07 | Document and object model | Components, bodies, sketches, features in one hierarchy | Built-in |
| FND-08 | Persistent entity identity | References to faces/edges survive recompute | Built-in |
| FND-09 | Undo, redo, transactions | Reversible command groups | Built-in |
| FND-10 | 3D viewport and navigation | Orbit, pan, zoom, view cube, visual styles | Built-in |
| FND-11 | Selection system and filters | Window, freeform, paint, chain, filters, selection sets | Built-in |

#### Sketching

| ID | Feature | What it does | Availability |
|---|---|---|---|
| SK-01 | Sketch creation on plane or face | 2D sketch with origin and projected geometry; 3D sketch with a subset of tools | Built-in |
| SK-02 | Curve tools | Line, rectangle, circle, arc, polygon, ellipse, slot, spline, conic, point, text | Built-in |
| SK-03 | Geometric constraints | Coincident, collinear, concentric, midpoint, parallel, perpendicular, horizontal, vertical, tangent, smooth/curvature, equal, symmetry, fix, polygon, offset, pattern | Built-in |
| SK-04 | Dimensions | Driving and driven distance, angle, radius, diameter and related dimensions | Built-in |
| SK-05 | Constraint solving and definition state | Fully/under-constrained feedback | Built-in |
| SK-06 | AutoConstrain | Suggests constraint and dimension sets, optionally adjusting geometry | Built-in |
| SK-07 | Projected and included geometry | Project, intersect, include 3D, project to surface, intersection curve, spun profile, isoparametric | Built-in |
| SK-08 | Sketch patterns and mirror | Rectangular, circular pattern and mirror of sketch geometry | Built-in |

#### Construction geometry

| ID | Feature | What it does | Availability |
|---|---|---|---|
| CP-04 | Construction planes, axes, points and UCS | Reference geometry from faces, edges, points, paths | Built-in |

#### Solid modeling

| ID | Feature | What it does | Availability |
|---|---|---|---|
| SO-01 | Extrude | Profile or face extruded; thin option; start, direction, extent, taper | Built-in |
| SO-02 | Revolve | Profile about an axis; partial, to object, full | Built-in |
| SO-03 | Sweep | Profile along path, with guide rail or surface; solid-body sweep | Built-in |
| SO-04 | Loft | Transition between profiles with end conditions and rails | Built-in |
| SO-05 | Rib and Web | Thin features from open profiles toward existing faces | Built-in |
| SO-06 | Emboss | Raise or recess sketch profiles on faces | Built-in |
| SO-07 | Hole | Simple, counterbore, countersink; simple, clearance, tapped, taper tapped | Built-in |
| SO-08 | Thread | Cosmetic or modeled internal/external threads from a thread library | Built-in |
| SO-09 | Primitives | Box, cylinder, sphere, torus | Built-in |
| SO-10 | Coil | Helical solid from revolutions/height/pitch or spiral | Built-in |
| SO-11 | Pipe | Circular, square, triangular section along a path, optionally hollow | Built-in |
| SO-12 | Fillet | Constant/variable radius sets, rule fillet, full round; G1 or G2 | Built-in |
| SO-13 | Chamfer | Equal distance, two distance, distance and angle | Built-in |
| SO-14 | Shell | Hollow a solid with wall thickness, open faces | Built-in |
| SO-15 | Draft | Fixed-plane or parting-line draft | Built-in |
| SO-16 | Combine | Boolean between bodies | Built-in |
| SO-17 | Split body, split face, silhouette split | Partition bodies and faces with tools | Built-in |
| SO-18 | Boundary fill | Turn regions enclosed by tool bodies into solids | Built-in |
| SO-19 | Patterns | Rectangular, circular and path patterns of faces, bodies, features, components | Built-in |
| SO-20 | Mirror | Mirror faces, bodies, features, components, construction geometry | Built-in |
| SO-21 | Scale, move, align | Transform bodies, faces, components | Built-in |
| SO-22 | Press Pull, offset face, replace face, delete face | Edit faces directly, context-dependent command | Built-in |
| SO-23 | Thicken | Solid from surface faces by offset | Built-in |

#### Direct modeling

| ID | Feature | What it does | Availability |
|---|---|---|---|
| DI-01 | Direct modeling mode and base features | Edit geometry without recorded history; base features inside parametric timelines | Built-in |
| DI-02 | Find Features and Edit Face | Recognize fillets, holes, chamfers, extrudes, revolves, patterns on dumb solids; convert face to T-Spline for editing | Built-in |
| DI-03 | Automated Modeling | Generates alternative connecting shapes between selected faces | Cloud |

#### Surface modeling

| ID | Feature | What it does | Availability |
|---|---|---|---|
| SF-01 | Surface extrude, revolve, sweep, loft, primitives | Open bodies from the solid-style tools | Built-in |
| SF-02 | Patch | Fill boundary loops with G0 or G1 continuity | Built-in |
| SF-03 | Ruled and boundary surfaces | Ruled surface normal, tangent or in a direction | Built-in |
| SF-04 | Trim, untrim, extend | Edit surface domains | Built-in |
| SF-05 | Offset surface | Sharp or rounded offset of faces | Built-in |
| SF-06 | Stitch, unstitch, reverse normal | Assemble surfaces into quilts or solids | Built-in |
| SF-07 | Surface analysis | Zebra, curvature comb and map, isocurve, draft, environment map, accessibility, minimum radius | Built-in |

#### Freeform (T-Spline)

| ID | Feature | What it does | Availability |
|---|---|---|---|
| FM-01 | Form primitives and creation | Box, plane, cylinder, sphere, torus, quadball, pipe, face, extrude, revolve, sweep, loft | Built-in |
| FM-02 | Form editing | Edit form, edge/point insertion, subdivide, bridge, crease, bevel, weld, match, interpolate, symmetry, thicken | Built-in |

#### Mesh

| ID | Feature | What it does | Availability |
|---|---|---|---|
| MS-01 | Mesh import and insert | STL, OBJ, 3MF mesh bodies | Built-in |
| MS-02 | Mesh repair | Close holes, stitch and remove, one-touch fix, wrap, rebuild | Built-in |
| MS-03 | Mesh edit | Direct edit, remesh, reduce, plane cut, shell, combine, smooth, separate, align, texture extrude | Built-in |
| MS-04 | Face groups and mesh sections | Segment meshes and derive sketches | Built-in |
| MS-05 | Mesh to B-Rep conversion | Faceted and prismatic in base; organic (T-Spline fit) with extension | Built-in |
| MS-06 | Organic mesh conversion | Smooth NURBS-like fit of organic meshes | Design Ext |

#### Sheet metal

| ID | Feature | What it does | Availability |
|---|---|---|---|
| SM-01 | Sheet metal rules | Thickness, bend radius, K factor, relief rules in a library | Built-in |
| SM-02 | Flanges | Base, edge, contour and lofted flanges; hems | Built-in |
| SM-03 | Bend, corner, rip, convert, join by bend | Modify sheet bodies and convert solids | Built-in |
| SM-04 | Unfold, refold and flat pattern | Neutral-fiber unfolding and DXF/DWG/STEP export | Built-in |

#### Plastic design

| ID | Feature | What it does | Availability |
|---|---|---|---|
| PL-01 | Plastic rules and design advice | Material-aware wall rules and manufacturability advice | Design Ext |
| PL-02 | Boss, snap fit, lip/groove, rest | Molded-part features | Design Ext |
| PL-03 | Geometric pattern | Graded pattern of objects across faces | Design Ext |
| PL-04 | Volumetric lattice | Implicit/graph lattice structures | Design Ext |

#### Components, history, configurations

| ID | Feature | What it does | Availability |
|---|---|---|---|
| CP-01 | Components, bodies and occurrences | Reusable component definitions placed as instances | Built-in |
| CP-02 | Timeline and dependency recompute | Ordered features with rollback, reorder, suppress, groups, health states | Built-in |
| CP-03 | Derive and external references | Linked insertion of other designs, parameters, bodies | Built-in |
| CP-05 | Configurations | Table-driven variants of parameters, suppression, visibility, joints, materials, rules | Built-in |
| CP-06 | Configuration rules | If/then rules across configuration values | Design Ext |
| CP-07 | System Modeler and AutoTimeline | Node-graph automation; AI timeline generation (tech preview) | Built-in |

#### Assembly and mechanism

| ID | Feature | What it does | Availability |
|---|---|---|---|
| AS-01 | Joints and as-built joints | Rigid, revolute, slider, cylindrical, pin-slot, planar, ball | Built-in |
| AS-02 | Assembly constraints | Align, angle, center, tangent relationships | Built-in |
| AS-03 | Joint limits, rest positions, rigid groups | Range of motion and grouping | Built-in |
| AS-04 | Motion links and motion study | Couple joint values; scrub joint motion | Built-in |
| AS-05 | Contact sets | Bodies stop at contact during motion | Built-in |
| AS-06 | Interference and clearance | Overlap volumes and coincident faces | Built-in |
| AS-07 | Mass properties | Mass, volume, area, center of mass, inertia | Built-in |
| AS-08 | Edit in place and top-down design | Edit a referenced component in assembly context | Built-in |
| CP-08 | Bill of materials and properties | Item list, part numbers, custom properties, manual rows | Built-in |
| CP-09 | Materials and appearances library | Physical and visual materials | Built-in |

#### Rendering and animation

| ID | Feature | What it does | Availability |
|---|---|---|---|
| RN-01 | PBR viewport and appearances | Real-time shaded display with environment lighting | Built-in |
| RN-02 | Path-traced local and in-canvas render | Progressive ray-traced images on the local machine | Built-in |
| RN-03 | Cloud render and turntable | Server rendering, gallery, turntable; being discontinued in US hubs Jan 2027 | Legacy/retiring |
| RN-04 | Lights, decals, texture mapping, camera | Point, spot, photometric lights; decals; depth of field; exposure | Built-in |
| RN-05 | AI visualization | Generative image from the viewport | Cloud |
| AN-01 | Storyboards, exploded views, camera actions | Presentation timeline independent of joint motion | Built-in |
| AN-02 | Video publish | Export storyboard to video | Built-in |

#### Additive manufacturing and 3D printing

| ID | Feature | What it does | Availability |
|---|---|---|---|
| AM-01 | Mesh export for printing | 3MF, STL binary/ASCII, OBJ with refinement and units | Built-in |
| AM-02 | Send to external slicer | Open the export in an installed print utility | External app |
| AM-03 | Additive setup, machine and print settings | Choose machine, technology, material profile | Built-in |
| AM-04 | Orientation and arrangement | Automatic orientation, minimize height, 2D/3D arrange, fill volume | Built-in |
| AM-05 | Support structures | Volume, bar, polyline, lattice, base plate, setter and others; some need extension | Built-in |
| AM-06 | Slicing and FFF toolpaths with G-code | Layer toolpaths, simulation, print statistics, post to G-code or 3MF | Built-in |
| AM-07 | SLA/SLS/MJF/binder jet build files | 3MF or machine-specific build files | Built-in |
| AM-08 | Metal PBF, eBeam, DED | Metal additive toolpaths and multi-axis deposition | Mfg Ext |
| AM-09 | Additive process simulation | Thermomechanical distortion prediction and compensation | Mfg Ext |
| AM-10 | Direct printer communication | Monitor/connect machines (Machine Connect is CNC-oriented); no generic FFF upload found | Third-party |

#### CAM

| ID | Feature | What it does | Availability |
|---|---|---|---|
| CM-01 | Setups, WCS, stock | Define what to machine, orientation, stock solids | Built-in |
| CM-02 | Tool, holder, machine, post libraries | Local and cloud libraries | Built-in |
| CM-03 | 2D and drilling toolpaths | Face, contour, adaptive, pocket, slot, trace, thread, bore, circular, engrave, chamfer, drill | Built-in |
| CM-04 | 3D milling toolpaths | Adaptive, offset roughing, parallel, scallop, contour, pencil, ramp, spiral, radial, morph, flow and others | Built-in |
| CM-05 | Advanced 3-axis and 3+2 automation | Steep and shallow, corner, deburr, 3+2 roughing, hole recognition | Mfg Ext |
| CM-06 | Multi-axis (4/5-axis) toolpaths | Swarf, multi-axis contour/finishing, rotary, collision avoidance | Mfg Ext |
| CM-07 | Turning and turn-mill | Facing, profiling, grooving, threading, parting, sub-spindle | Built-in |
| CM-08 | Cutting (waterjet, laser, plasma) | 2D profile cutting | Built-in |
| CM-09 | Toolpath simulation and collision checking | Stock removal, holder and machine display | Built-in |
| CM-10 | Post-processing and NC programs | JavaScript .cps posts produce NC files | Built-in |
| CM-11 | Setup sheets and machining time | HTML/Excel documentation | Built-in |
| CM-12 | Probing, inspection, part alignment | On-machine probing, CMM, surface inspection, alignment | Mfg Ext |
| CM-13 | Nesting and fabrication | Sheet nesting studies and process materials | Mfg Ext |
| CM-14 | Machine Connect | Gateways and machine status for Fanuc, Haas, Heidenhain, Mazak, Siemens | Cloud |

#### Simulation and CAE

| ID | Feature | What it does | Availability |
|---|---|---|---|
| SI-01 | FE meshing for analysis | Tetrahedral meshes, local refinement, adaptive refinement | Built-in |
| SI-02 | Materials, loads, constraints, contacts | Study setup objects | Built-in |
| SI-03 | Linear static stress | Displacement, stress, strain, reactions, factor of safety | Built-in, Cloud |
| SI-04 | Modal frequencies | Natural frequencies and mode shapes | Sim Ext, Tokens |
| SI-05 | Thermal (steady state) | Temperature and heat flux | Sim Ext, Tokens |
| SI-06 | Thermal stress | Stress from temperature fields plus loads | Sim Ext, Tokens |
| SI-07 | Structural buckling | Eigenvalue buckling load factors | Sim Ext, Tokens |
| SI-08 | Nonlinear static stress | Material, geometric and contact nonlinearity | Sim Ext, Tokens |
| SI-09 | Event simulation (dynamic, quasi-static) | Explicit time integration, impact, element deletion | Sim Ext, Tokens |
| SI-10 | Shape optimization | Suggests material removal for stiffness-to-weight | Sim Ext, Tokens |
| SI-11 | Injection molding | Fill, pack, warp prediction for one body | Sim Ext, Tokens |
| SI-12 | Electronics cooling | Board temperatures with air and fans | Sim Ext, Tokens |
| SI-13 | Results, probes, comparison, reports | Contours, animation, convergence, multi-view compare | Built-in |
| SI-14 | Ansys hand-off | Send or export a study to Ansys tools | External app |

#### Generative design

| ID | Feature | What it does | Availability |
|---|---|---|---|
| GD-01 | Generative study definition | Preserve, obstacle, starting shape, loads, objectives, manufacturing constraints | Sim Ext, Tokens |
| GD-02 | Cloud outcome generation and exploration | Many outcomes per study, similarity, plots, filtering | Sim Ext, Tokens, Cloud |
| GD-03 | Design from outcome | Editable or mesh design created from an outcome | Sim Ext, Cloud |

#### Electronics

| ID | Feature | What it does | Availability |
|---|---|---|---|
| EC-01 | Schematic capture | Parts, nets, buses, modules, ports, ERC | Built-in |
| EC-02 | Component libraries | Symbols, footprints, 3D packages, package generators | Built-in |
| EC-03 | PCB layout and routing | Board outline, layers, vias, manual/differential/auto routing, copper pours | Built-in |
| EC-04 | DRC, layer stack, 3D PCB, ECAD-MCAD sync | Rules and mechanical co-design | Built-in |
| EC-05 | Manufacturing outputs | Gerber, NC drill, ODB++, IPC-D-356, pick and place, BOM | Built-in |
| EC-06 | SPICE simulation (ngspice) | Operating point, transient, AC, DC sweep | Built-in |
| EC-07 | Signal integrity analysis | Impedance and delay checks; extension closed to new purchase | SI Ext, Legacy/retiring |

#### Drawings

| ID | Feature | What it does | Availability |
|---|---|---|---|
| DW-01 | Associative drawing views | Base, projected, auxiliary, section, detail, break, breakout, crop, perspective | Built-in |
| DW-02 | Dimensions and annotations | Linear to ordinate dimensions, center lines, notes, hole/thread notes | Built-in |
| DW-03 | GD&T, surface texture, welding symbols | ISO and ASME symbols | Built-in |
| DW-04 | Sheets, title blocks, templates, standards | ISO/ASME, placeholder views and tables | Built-in |
| DW-05 | Parts lists, tables, balloons, revisions | BOM, hole, bend, configuration, revision tables | Built-in |
| DW-06 | Model-based definition (PMI) | 3D annotations on the model | Design Ext, Mfg Ext |
| DW-07 | PDF, DWG, DXF output | Drawing export | Built-in |

#### Data management and collaboration

| ID | Feature | What it does | Availability |
|---|---|---|---|
| DM-01 | Hubs, projects, folders, cloud documents | Cloud-hosted storage | Cloud |
| DM-02 | Versions, milestones, history | Save creates versions; named milestones | Cloud |
| DM-03 | Sharing, roles, comments | Links with password/download options; permissions | Cloud |
| DM-04 | Reservation and collaborative editing | Lock a design or edit concurrently | Cloud |
| DM-05 | Offline cache | Cached designs, two weeks at a time | Built-in |
| DM-06 | Change, release, item numbering (Manage) | Change orders, lifecycle, approvals | Fusion Manage |

#### Import and export

| ID | Feature | What it does | Availability |
|---|---|---|---|
| IO-01 | STEP import and export | Neutral B-Rep exchange with assemblies | Built-in |
| IO-02 | IGES import and export | Legacy surface exchange | Built-in |
| IO-03 | DXF, DWG, SVG | 2D geometry in and out | Built-in |
| IO-04 | Mesh formats | STL, OBJ, 3MF, FBX, USD | Built-in |
| IO-05 | Native third-party CAD import | Inventor, SketchUp and others via translators; many need a commercial subscription | Cloud |
| IO-06 | Native project format | Self-contained design archive with history | Built-in |

#### Automation and extensibility

| ID | Feature | What it does | Availability |
|---|---|---|---|
| AP-01 | Public scripting API | Same object model from Python, C++, TypeScript | Built-in |
| AP-02 | Commands, events, custom UI, add-ins | Dialogs, HTML palettes, custom graphics, event handlers | Built-in |
| AP-03 | Custom features | Scripted features that recompute in the timeline (preview) | Preview |
| AP-04 | MCP servers for agents | Local desktop and hosted data servers | Built-in |
| AP-05 | AI assistant | Chat assistant that scripts and generates content | Cloud, Tokens |

#### User interface

| ID | Feature | What it does | Availability |
|---|---|---|---|
| UI-01 | Workspaces and contextual environments | Task-specific tool sets sharing one document | Built-in |
| UI-02 | Toolbar, tabs, panels, marking menu, command search, shortcuts | Command access | Built-in |
| UI-03 | Browser, timeline bar, canvas manipulators | Structure tree, history and in-canvas input | Built-in |
| UI-04 | Command dialogs with live preview | Selections, values and expressions with preview | Built-in |
| UI-05 | Preferences, units, materials, graphics, SpaceMouse | User settings | Built-in |

### 4.2 API footprint

The namespace summary is in §17.5 and the per-feature creation status in §17.6.

## 5. CAD Modeling Reference

### 5.1 Modelling paradigms

| Paradigm | How it works in Fusion | Geometry | History |
|---|---|---|---|
| **Parametric** (design history on) | Each operation is a feature in the timeline with stored inputs; editing an input recomputes everything after it | B-rep solids and surfaces | Yes |
| **Direct** (history off, or inside a base feature) | Edits change the geometry; nothing is replayed | B-rep | No (a base feature is one opaque timeline entry) [BASEF] |
| **Form** (T-Spline) | A contextual environment where a control cage is pushed and pulled; the result converts to B-rep on finish | T-Spline, then NURBS B-rep | One `Form` entry [API] |
| **Mesh** | Triangle or quad bodies with face groups; mesh features appear in the timeline in parametric designs [TESS] | Polygon mesh | Yes, for mesh features |
| **Sheet metal** | Components governed by a rule; features understand thickness and bends [SMRULE] | B-rep plus sheet data | Yes |
| **Volumetric** | Node graphs define implicit fields and lattices [API] | Implicit / voxel | Graph-based |

The API names two design types, `Parametric` and `Direct`, and design *intents* `Part`, `Assembly`, `Hybrid`, `Electronics` and `ElectronicsLibrary` [API].

### 5.2 Sketching [SKETCH] [SK-01…SK-08 in §4]

**Where.** A sketch lies on an origin plane, construction plane or planar face; it can contain 3D geometry, with a restricted tool and constraint set [SK3D].

**Curve creation available in the API** [API]:

| Entity | Creation methods |
|---|---|
| Line | two points; midpoint line; rectangles (2-point, 3-point, centre); polygons; chamfer |
| Arc | centre-start-sweep; three points; centre-start-end; fillet |
| Circle | centre-radius; two points; three points; tangent to two; tangent to three |
| Ellipse | ellipse; elliptical arc |
| Spline | fit-point (with tangency and curvature handles), control-point (degree selectable; the enum spans 1–9), from a NURBS curve, blend curve |
| Other | conic curve, point, text (including text on a path, explodable), slots (centre-to-centre, centre point, overall, three-point arc, centre-point arc) |

**Editing:** fillet, chamfer, offset, trim, extend, break, scale, move/copy, mirror, rectangular and circular patterns [UI].

**Reference geometry:** project, project cut edges, include 3D geometry, intersect with sketch plane, project to surface (with a projection type), intersection curve, spun-profile projection, isoparametric curve; projected geometry can stay associative [SKETCH] [API].

**Constraints** — every constraint creation method found on `GeometricConstraints` [API]:

| Constraint | Meaning | Applies to (general CAD meaning) |
|---|---|---|
| Coincident | point lies on point or curve | point–point, point–curve |
| Coincident to surface | point lies on a surface | 3D sketch point–surface |
| Collinear | lines share one infinite line | line–line |
| Concentric | circles/arcs share a centre | circle, arc, ellipse |
| Midpoint | point at the middle of a curve | point–line/arc |
| Parallel / Perpendicular | direction relationship | lines (and line–curve cases) |
| Perpendicular to surface | line normal to a face | line–surface |
| Line on planar surface / parallel to planar surface | 3D placement | line–face |
| Horizontal / Vertical (and point variants) | aligned with sketch axes | line or two points |
| Tangent | G1 contact | curve–curve |
| Smooth | curvature (G2) continuity | spline–curve |
| Equal | equal length or radius | like curves |
| Symmetry | mirrored about a line | points or curves |
| Offset, two-sides offset | maintain an offset chain | curve chains |
| Rectangular / Circular pattern | keep pattern instances linked | sketch entities |
| Polygon | keep a regular polygon | line loop |
| Fix / Unfix | lock in place | any (exposed as the entity property, and in the UI) |

The release of November 2026 added perpendicular line–circle constraints [REL].

**Dimensions** [API]: distance, offset, angular, diameter, radial, ellipse major and minor radius, concentric circle, tangent distance, linear diameter, point-to-surface distance, line-to-planar-surface distance. Dimensions can be driving or driven and accept expressions that reference parameters [PARAM].

**Definition state.** Fully constrained geometry turns black and the sketch shows a red lock in the browser [FULLY]. AutoConstrain proposes ranked sets of constraints and dimensions, optionally nudging geometry within tolerances [AUTOC].

**Profiles.** Closed regions become selectable profiles consumed by solid features; text can be extruded as a whole sketch selection [EXTRUDE].

**Sketch output** can be exported to DXF from any licence tier [FORMATS], and SVG and DXF can be inserted [UI].

### 5.3 Construction geometry [API]

| Kind | Definition methods |
|---|---|
| Planes | offset, at angle, tangent, midplane (two planes), through two edges, through three points, tangent at point, along path, perpendicular to plane, offset through point, on curved face at angle, three snap points, path to object |
| Axes | from line, through cylinder/cone/torus, perpendicular at point, through two planes, through two points, along edge, normal to face at point |
| Points | at vertex, two edges, three planes, edge and plane, centre of circle/sphere/torus, along path, snap point |
| Coordinate systems | User Coordinate System (added April 2026) [REL] |

### 5.4 Solid features

Operations for feature results: **Join, Cut, Intersect, New Body, New Component**. Extents: one side, two sides, symmetric [API].

| Feature | Inputs | Key options and behaviour | Output | API creation |
|---|---|---|---|---|
| Extrude [EXTRUDE] | profiles, faces, sketch text | Solid or thin; start at profile plane, offset or object; direction and extent per side; taper | solid or surface | yes |
| Revolve [REVOLVE] | profile, axis | partial, to object, full; one side, two sides, symmetric; optional axis projection | solid or surface | yes |
| Sweep [SWEEP] | profile or solid body, path | single path; path + guide rail; path + guide surface; solid sweep; taper, twist, distance fraction, orientation | solid or surface | yes |
| Loft [LOFT] | two or more profiles, faces, edges, points | end conditions Free, Direction, Tangent (G1), Smooth (G2), Sharp, Point Tangent; rails or centre line | solid or surface | yes |
| Rib [RIB] | open profile | thickness *parallel* to the sketch plane, to next face or to depth | thin solid | yes |
| Web [WEB] | open profile(s) | thickness *perpendicular* to the sketch plane, to next face or depth | thin solid | yes |
| Emboss [EMBOSS] | profiles, faces | emboss or deboss by depth; alignment offsets and rotation | modified solid | yes |
| Hole [HOLE] | point(s) or face with edge references | simple, counterbore, countersink; simple, clearance, tapped, taper-tapped; flat or angled drill point; distance, to, all | cut feature | yes |
| Thread [THREAD] | cylindrical face | cosmetic or modelled; thread type, size, designation, class from a library; full or partial length; hand | annotation or geometry | yes |
| Box, Cylinder, Sphere, Torus [UI] | plane and dimensions | primitive solids | solid | **read only** as features; use temporary B-rep instead [API] [TBREP] |
| Coil [COIL] | plane, radius | revolutions+height, revolutions+pitch, height+pitch, spiral; circular, square, triangular sections; inside, on-centre, outside | solid | **read only** [API] |
| Pipe [PIPE] | path | circular, square, triangular section; optional hollow wall | solid | yes |
| Fillet [FILLET] | edges, faces, features | constant and other radius types per selection set; continuity option; rule fillet; full round fillet | blended solid | yes |
| Chamfer [CHAMFER] | edges, faces, features | equal distance, two distances, distance and angle; corner type chamfer, miter or blend | solid | yes |
| Shell [UI] [API] | faces to remove or whole body | inside/outside wall thickness | hollow solid | yes |
| Draft [DRAFT] | faces, pull direction | fixed plane or parting line; one side, two side, symmetric; relative or absolute angle | tapered faces | yes |
| Scale | bodies, sketches, components | uniform or per-axis | scaled geometry | yes |
| Combine [COMBINE] | target and tool bodies | join, cut, intersect; keep tools; new component | solid | yes |
| Split Body / Split Face / Silhouette Split [UI] | body or face, splitting tool | partition | bodies or faces | yes |
| Offset Face, Replace Face, Delete/Remove [PRESS] | faces | direct face edits with healing | solid | yes |
| Press Pull [PRESS] | profile, edge or face | dispatches to Extrude, Fillet or Offset Face by selection | depends | via the underlying features |
| Thicken | faces | solid from surface by offset | solid | yes |
| Boundary Fill [BFILL] | tool bodies and planes | choose enclosed cells; join, cut, intersect, new | solid | yes |
| Rectangular, Circular, Path pattern [PATTERN] | faces, bodies, features, components, construction | counts, spacing or extent; symmetric; instance suppression; compute Optimized, Identical or Adjust | instances | yes |
| Mirror [MIRROR] | faces, bodies, features, components, construction | plane; new body or join | copies | yes |
| Bounding Solid [UI] | bodies | stock-like envelope | solid | (unverified) |
| Fluid Volume [API] | bodies | enclosing or internal fluid body (direct mode in Design; also in Simulation Simplify) | solid | (unverified) |

**Fusion-specific behaviour worth copying deliberately:** cut operations decide participating bodies from visibility at creation time and let the user recompute or keep that list on edit [COMBINE].

### 5.5 Direct modelling

Press Pull, Offset Face, Move/Copy of faces, Delete with healing, Edit Face (converts a selected B-rep face into T-Spline faces, edges and vertices; direct mode only [EDITF]), and Find Features (recognises fillets, holes, chamfers, extrudes, revolves, mirrors and patterns on a dumb solid; direct mode only [FINDF]).

### 5.6 Surface modelling [SFC]

| Tool | Behaviour |
|---|---|
| Extrude, Revolve, Sweep, Loft, primitives | Same commands producing open bodies |
| Patch [PATCH] | Fills boundary edges with Connected (G0) or Tangent (G1) continuity per edge or per group, with tangency weight |
| Ruled [RULED] | Surface from edges normal to the face, tangent to it, or in a chosen direction, at a distance and angle |
| Offset [OFFSET] | Offsets faces or bodies with sharp or rounded corners |
| Trim / Untrim [TRIM] [UNTRIM] | Removes areas cut by a tool surface; restores internal, external, all or chosen edges, optionally extending |
| Extend [EXTEND] | Natural, perpendicular or tangent extension with free or aligned edges |
| Stitch / Unstitch [STITCH] [UNSTITCH] | Sews with a tolerance and reports free edges; a watertight result becomes a solid. This is the surface-to-solid path, with Boundary Fill and Thicken |
| Reverse Normal | Flips orientation |

The API's `SurfaceContinuity` values are Connected (G0), Tangent (G1) and Curvature (G2); loft offers a G2 end condition [API] [LOFT].

**Analysis tools:** zebra, curvature comb, curvature map, isocurve, draft, environment map, accessibility, minimum radius, section, component colours, mesh face groups [UI] [API].

### 5.7 Freeform (T-Spline) modelling

The Form environment [UI] provides:

- **Create:** box, plane, cylinder, sphere, torus, quadball, pipe, face, extrude, revolve, sweep, loft.
- **Modify:** edit form, edit by curve, insert edge, insert point, subdivide, merge edge, bridge, fill hole, erase and fill, weld vertices, unweld edges, crease, uncrease, bevel edge, slide edge, smooth, cylindrify, pull, flatten, straighten, match, interpolate, thicken, freeze and thaw.
- **Symmetry:** mirror and circular, internal or duplicate; clear; isolate.
- **Utilities:** display mode (box, control frame, smooth), repair body, make uniform, convert between T-Spline, B-rep and quad mesh, better-performance toggle.

The API exposes `TSplineBody`, faces, edges, vertices and grips, plus import and export of the T-Spline description through `TSplineManager`; fine-grained interactive editing operations were not found as API calls [API]. **Construct note (recommendation):** implement Catmull–Clark-style subdivision surfaces with creases first; they give most of the sculpting experience with far less work than full T-splines.

### 5.8 Mesh modelling [MESHC] [REPAIR]

| Operation | Details from the API and help |
|---|---|
| Insert | STL, OBJ, 3MF bodies; units cm, mm, m, in, ft |
| Tessellate [TESS] | Refinement High, Medium, Low or Custom (surface deviation, normal deviation, maximum edge length, aspect ratio); optional quads; face groups automatic |
| Repair [REPAIR] | Close Holes; Stitch and Remove; One Touch Fix; Wrap; Rebuild (Fast, Preserve Sharp Edges, Accurate, Adaptive, Blocky). Analysis checks closed, oriented, positive volume, non-manifold and self-intersection issues |
| Reduce | Adaptive or Uniform, targeting maximum deviation, proportion or face count |
| Remesh | Adaptive or Uniform, by density or edge length |
| Combine | Join, Cut, Intersect, Merge |
| Other | plane cut, shell, smooth, smooth boundary, reverse normal, close cracks, erase and fill, bridge, align, attract to reference, texture extrude, separate, scale, direct edit, face groups, mesh section sketch, fit curves to section |
| Convert to B-rep | Faceted (one face per triangle group), Prismatic (planes and cylinders from face groups), **Organic (Design Extension)**; accuracy Low, Medium, High, Precise or by facet count; parametric or base feature [API] [XDES] |

A mesh-assisted fallback for failing B-rep booleans was added in September 2026 [REL].

### 5.9 Sheet metal [SMRULE]

- **Rules** carry name, description, units, material label, thickness, K-factor and bend, relief and corner settings, live in a library and can be overridden per component.
- **Features:** base, edge and contour flange [FLANGE]; lofted flange from open or closed profiles of lines and arcs [LFLANGE]; hem (flat, open, rolled, teardrop, rope and others) [HEM]; fold/bend; corner closure with symmetric or (extension) overlap gap [CORNER]; rip by face, edge or points [RIP]; convert solid to sheet metal by thickness detection [SMCONV]; join by bend (Design Extension) [JOIN]; sheet-metal fillet and chamfer [REL].
- **Unfold/Refold** temporarily flatten for in-context features; **Flat Pattern** is the manufacturing representation, goes out of date when the model changes, and exports to DXF, DWG or STEP [UNFOLD] [FLAT] [API].

### 5.10 Plastic design (Design Extension except where noted) [XDES]

Plastic rules (assign, manage), Boss [BOSS], Snap Fit [SNAP], Lip/Groove [LIP], Rest [REST], draft and fillet options on Rib and Web, Geometric Pattern [GEOPAT], and Design Advice (checks against the plastic rule).

### 5.11 Parameters, expressions and units [PARAM] [UNITS]

- Every dimension and feature input creates a **model parameter**; users add **user parameters** with units and comments; expressions reference other parameters.
- Parameters can be imported and exported, and drive configurations.
- The API's internal units are fixed: **cm, radians, kg** in Design; CAM uses different internal units (degrees, mm/min, rpm, seconds, watts, litres/min, °C) [UNITS]. **Construct lesson (recommendation):** use one SI-based internal system everywhere and a strongly typed quantity type, so this split never appears.
- Value inputs accept a bare number (current unit), a number with unit, arithmetic, or parameter names [UNITS].

### 5.12 Components, bodies and the timeline

- A **component** is a definition; **occurrences** are placed instances. Bodies live inside components. The root component contains everything [BASICS].
- The **timeline** supports rollback, reorder, suppression, grouping and per-feature health (Healthy, Warning, Error, Suppressed, Rolled back, Unknown) [API]. "Compute All" rebuilds; "Compute Unresolved" targets failed items [UI].
- **Derive** and **Insert** bring external designs in as linked content [UI].

### 5.13 Configurations [CONFIG]

Table-driven variants of parameters, feature parameters, suppression, visibility, joint snaps, materials, appearances, sheet metal rules, plastic rules and properties; theme tables; custom configurations; used downstream by insert, derive, render, animation, simulation, generative design, manufacture, drawings and BOM. Configuration **rules** require the Design Extension [XDES].

### 5.14 Automation inside modelling

- **Automated Modeling** proposes alternative shapes connecting chosen faces [AUTOM].
- **System Modeler** is a node-graph environment with lists, conditionals, loops, subgraphs and packages [SYSM].
- **AutoTimeline / Generate Timeline** (tech preview, Design Extension) reconstructs a feature history [XDES] [REL].

## 6. Assembly and Mechanical Design Reference

### 6.1 Structure

- Components form a tree; an occurrence places a component with a transform. One component can occur many times and edits affect every instance [BASICS].
- Components can be **grounded** or **pinned**; positions moved without a joint can be **captured** into history or **reverted** [UI].
- **Internal** components live in the document; **external** components are references to other cloud documents, which version independently.

### 6.2 Design approaches

| Approach | Fusion mechanism |
|---|---|
| Bottom-up | Design parts separately, then Insert Component and relate them |
| Top-down | Create New Component inside an assembly and model against neighbouring geometry |
| In-context editing of an external part | **Edit In Place**, associative or non-associative; a documented subset of commands is available (for example Include 3D Geometry, Project To Surface and Intersection Curve are not) [EIP] |
| Skeleton / master sketch | Sketches and Derive carry shared dimensions (general practice) |

### 6.3 Joints [JOINTS]

Both **Joint** (moves a component into place) and **As-Built Joint** (relates components where they already are) offer seven motion types:

| Type | Free DOF | Motion | Axis choice | Typical use |
|---|---|---|---|---|
| Rigid | 0 | none | offsets only | welded or bolted parts |
| Revolute | 1 | 1 rotation | one rotation axis | hinges, linkages |
| Slider | 1 | 1 translation | one translation axis | rails |
| Cylindrical | 2 | translation + rotation about the **same** axis | one axis | rod in bore |
| Pin-Slot | 2 | translation and rotation about **different** axes | two axes, must differ | pin in slot |
| Planar | 3 | 2 translations + 1 rotation | two translation axes; rotation is the remaining one | part sliding on a face |
| Ball | 3 | 3 rotations | fixed (all three) | spherical joints |

Every joint type accepts per-axis offsets [JOINTS]. A joint is built from **joint geometry** on each side: planar or non-planar face, profile, curve, point, mid-plane of two faces, two-edge intersection, cylinder or cone, sphere, torus, spline face or tangent face edge, with start, middle, end or centre key points; directions X, Y, Z or custom [API]. **Joint Origins** can be predefined on a component so it snaps on insertion [UI].

### 6.4 Assembly constraints

Fusion also offers **Align, Angle, Centre and Tangent** constraints (the "Create Relationships" tools) [UI]. Constraints use *offset limits* while joints use *motion limits* [LIMITS]. The November 2026 release replaced the earlier assembly-constraint API with `AssemblyConstraintSet`, and it is marked preview [REL] [API].

### 6.5 Limits, grouping and motion

| Capability | Behaviour |
|---|---|
| Motion limits [LIMITS] | Minimum, maximum and rest value per motion axis, flip, preview; each value is a parameter, so limits can be expressions |
| Rigid Group | Locks a set of components together [UI] |
| Drive Joints | Set joint values numerically [UI] |
| Motion Link | Couples the values of two joints (gear or screw style ratios) [UI] [API] |
| Motion Study [MSTUDY] | Kinematic playback of joint values: once, ping-pong or loop, with speed control. It is **kinematic**, not dynamic: no forces or masses |
| Contact Sets [CONTACT] | Selected bodies (or all) stop at contact while joints are dragged or driven; sets can be suppressed |

**Dynamic** behaviour with loads is a simulation task (§11), not a motion study.

### 6.6 Analysis

- **Interference** [INTERF]: volumes of overlap between selected bodies or components, optionally coincident faces; results can be kept as bodies; automatic removal of interference is supported only under stated conditions (for example direct modelling mode).
- **Clearance:** there is no dedicated clearance command in the inventory; use Measure for minimum distance, or a section view [UI]. A first-class clearance analysis is an opportunity for Construct **(recommendation)**.
- **Mass properties:** mass, volume, area, centre of mass and inertia through component properties and the API; Center of Mass display [UI] [API].
- **Fastener Stack Analysis** and **Component Connection Analysis** (2026) [UI] [REL].
- **Assembly Statistics** and **Sustainability Insights** [UI].

### 6.7 Fasteners and purchased parts

Built-in fastener library with ANSI, DIN and ISO filters, McMaster-Carr, TraceParts and "manufacturer part" insertion [UI]. These are external content services; Construct should treat them as optional plugins.

### 6.8 Exploded views and suppression

Exploded views are made in the Animation workspace (§8). Suppression works on timeline features, on configuration tables and on contact sets [CONFIG] [CONTACT].

### 6.9 Bill of materials

The BOM lists components with quantities, part numbers and properties, supports manual rows (November 2026), shared part numbers, and can be shared by link or exported [BOM] [REL]. Release, revision and change control belong to Fusion Manage (§15).

### 6.10 What Construct needs (recommendation)

1. A rigid-body **assembly graph** that is separate from the part feature graph.
2. One solver for both joints and constraints: treat joints as predefined bundles of geometric constraints, solved by the same numeric engine family as the sketcher (in SE(3) rather than 2D), with explicit DOF reporting.
3. Stable joint geometry references that survive part edits (depends on persistent naming, §20.6).
4. Instanced rendering and instanced storage from the start.

## 7. Rendering and Visualization Reference

### 7.1 Viewport versus render environment

| | Design viewport | Render workspace |
|---|---|---|
| Purpose | Modelling feedback | Presentation images |
| Technique | Real-time rasterisation; visual styles shaded, shaded with hidden or visible edges, wireframe variants [API] | Same view plus in-canvas and offline path-traced rendering |
| Appearance | Physical materials and appearances | Adds lights, decals, texture mapping, scene settings |
| Camera | Orthographic, perspective, perspective with orthographic faces [API] | Scene Settings add focal length, exposure and depth of field (shown only when ray tracing is on) [RENDER] |

### 7.2 Materials and textures [CP-09, RN-04]

- **Physical material** (engineering properties) and **appearance** (visual) are separate and assignable independently [UI].
- The installed libraries contain: Fusion Material Library (324 materials, 326 appearances), Fusion Appearance Library (172 appearances), Additive Material Library (20 materials), Nonlinear Material Library (12 materials), plus favourites and a private visual library [REF]. Counts are for this build and may change.
- Appearances can be edited in the Material Editor; texture map controls adjust projection; decals place images on faces [RENDER].
- **Dielectric priority control** resolves overlapping transparent bodies [UI].

### 7.3 Lighting and environment [RENDER]

Image-based environment lighting from a style library or a custom EXR, HDR, PIC, RGBE or XYZE file, with brightness and rotation controls; background as environment or solid colour; ground plane with optional reflections and roughness; scene lights added in 2026: point, spot and photometric, with emitter shapes (point, line, rectangle, disc, sphere, cylinder) and distributions (uniform, diffuse, spot, IES web) [API].

### 7.4 Rendering modes

| Mode | Where it runs | Notes |
|---|---|---|
| In-canvas render | Local | Progressive refinement in the viewport; settings for limit and quality [UI] |
| Local render [RLOCAL] | Local | Presets for web, mobile, print and video sizes plus custom; PNG, JPEG or TIFF; Standard or Final quality, or an advanced Draft-to-Excellent slider; default option since June 2026 [REL] |
| Cloud render [RCLOUD] | Autodesk servers | Gallery, rerender, post-processing, turntable. **Not available in India or Germany data regions; to be discontinued for US-region hubs in January 2027.** Treat as legacy |
| AI visualization | Cloud | Generative image from the view; monthly allowance then tokens [TOKAI] |
| Capture Image | Local | Screenshot of the canvas [UI] |

### 7.5 API

`RenderManager` (activate, scene settings, environments, in-canvas rendering, asynchronous rendering objects), lights, cameras and appearances are scriptable [API]. Cloud rendering submission was not found in the API.

### 7.6 Construct recommendations

- Real time: `wgpu` with a metallic-roughness PBR shader, image-based lighting, screen-space ambient occlusion, shadow maps, order-independent transparency, and dedicated edge rendering (edges matter more than photorealism in CAD).
- Offline: a GPU compute path tracer in `wgpu`, or optional export to an external renderer (Blender, Mitsuba) through USD or glTF. Intel Embree and Open Image Denoise (both Apache-2.0) [GH] are options through bindings.
- Keep materials as two linked records (physical, visual). Use openly licensed material data.
- Keep rendering behind a scene-graph interface so the kernel never knows about the GPU.

## 8. Animation Reference

### 8.1 Model [ANIM]

An animation is a set of **storyboards**; each is a timeline of **views** and **actions**. Its main uses are exploded views and illustrating assembly or repair.

| Capability | Detail |
|---|---|
| Storyboards | create, copy, delete, reorder, play, reverse |
| Component actions | move, rotate, show/hide, change appearance |
| Explode | manual, auto explode one level or all levels |
| Camera | view actions record camera moves; changes made at time 0 or in the "scratch zone" set up the scene without being recorded |
| Annotation | callouts |
| Output | Publish Video for one storyboard or the whole document, at window or custom resolution [VIDEO] |

### 8.2 Relationship to motion simulation

| | Animation workspace | Motion Study / Drive Joints | Event simulation |
|---|---|---|---|
| Driven by | authored keyframes | joint values | forces, contact, time integration |
| Obeys joints | no (it is presentation; components are moved by the author) | yes | not joint-based |
| Physics | none | kinematics only | dynamics |

The statement about joints in the animation column is the author's reading of the documented tool set; test before relying on it **(unverified)**.

### 8.3 API

An animation API (manager, storyboards, move/rotate/show-hide/appearance actions, explode, video publishing) appeared in **preview** in November 2026 [API] [REL].

### 8.4 Construct recommendations

Represent animation as data: tracks of keyframes over component transforms, visibility, appearance and camera. Allow a track to drive a **joint value** so mechanisms animate correctly, something a presentation-only system cannot do. Export video through an external encoder, and glTF animation for the web.

## 9. 3D Printing and Additive Manufacturing Reference

### 9.1 What Fusion does itself, and what needs something else

| Task | Fusion alone? | Details |
|---|---|---|
| Model and repair printable geometry | **Yes** | Solid and mesh tools, mesh repair and analysis [REPAIR] |
| Export STL, 3MF, OBJ | **Yes** | Design > Utilities > Make > 3D Print > Export; binary or ASCII STL; unit choice; refinement control [PRINT] |
| Hand the mesh to a slicer | Needs the **external slicer** | "Print Utility" preparation type: pick a detected or custom application; Fusion exports and opens it [PRINT] |
| Orient, arrange, support | **Yes** (some support types need an extension) | Manufacture > Additive [ADDWF] |
| **Slice FFF parts and produce G-code** | **Yes** | Additive setup → print setting → arrange → supports → generate additive toolpath → simulate → post process to G-code or export 3MF [ADDWF] [ADDTUT] |
| SLA/DLP, SLS | **Yes** | Generates 3MF or machine-specific build files [ADDWF] |
| HP MJF | Needs the **HP add-in** | Send to HP SmartStream requires the Marketplace add-in; 3MF export works without it [ADDWF] |
| Binder jetting | **Yes** | 3MF output, base plate and setter supports [ADDWF] |
| Metal PBF, eBeam, DED | **Manufacturing Extension** | Toolpaths, build files, multi-axis deposition [ADDWF] [XMFG] |
| Process simulation and distortion compensation | **Manufacturing Extension** (MPBF) | [ADDWF] [API] |
| Send a job to an FFF printer over the network or USB | **Not found** | No help page or command for generic printer upload was found. Machine Connect targets CNC machine monitoring [MCONN]. Treat direct printer control as **not provided** (unverified absence) |

So the accurate summary is: Fusion can **model, prepare, slice (for supported technologies) and write machine files**; getting the file onto the printer is normally done by other software or removable media.

### 9.2 Export options [PRINT] [TESS]

| Format | Units | Colour/texture | Notes |
|---|---|---|---|
| 3MF | stored in file | yes | preferred for additive; multiple objects |
| STL binary / ASCII | none | no | triangle soup |
| OBJ | none | references materials and textures | |

Refinement: preset levels or custom **surface deviation** (maximum distance from the true surface), **normal deviation** (maximum angle between normals), **maximum edge length** and **aspect ratio**, with preview and triangle count.

Object selection is per body or component. The exact behaviour for multi-body selections and whether each body becomes a separate 3MF object was not tested **(unverified)**.

### 9.3 Additive workspace inventory [UI] [ADDWF]

- **Setup:** additive setup from a machine in the Machine Library (which fixes the technology) and a print setting from the Print Setting Library; setup from existing G-code.
- **Technologies in the API:** FFF, SLA, SLS, MJF, binder jetting, MPBF, eBeam, DED, plus "NA" and "Other" [API].
- **Positioning:** move, place on platform, minimize build height, automatic orientation, 2D and 3D arrangement, sub-nest group, fill build volume, duplicate, mirror, scale, Sinterbox (cage for small powder-bed parts), interference analysis, assign body presets.
- **Supports:** volume, solid volume, surround by polyline, bar, solid bar, down-oriented point bar, lattice, edge with bar, polyline, edge with polyline, cluster contour, medial axis, base plate, setter, lateral, manual; split supports.
- **Actions:** generate, simulate additive toolpath, slice analysis, print and platform statistics (FFF statistics include energy and filament cost estimates [STATS]), post process, create machine build file, 3MF scene export; compensated or warped STL and colour 3MF outputs after process simulation.
- **Build volume** comes from the machine definition; custom machines are made in Machine Builder [UI].

### 9.4 Industrial and metal additive

Metal PBF adds laser print settings, support strategies for heat removal, build-file formats for specific machine vendors, and thermomechanical process simulation with compensation (the API exposes thermal, mechanical and thermomechanical analysis types) [API]. DED is programmed as multi-axis feature construction with a depositing tool [ADDWF].

### 9.5 Construct design (recommendation)

| Layer | Stage | Choice |
|---|---|---|
| Printability checks: watertight, manifold, self-intersection, thin walls, overhang angle, build volume, small features | 4 | Native Rust; visible as an analysis overlay |
| 3MF first, STL and OBJ second | 2 | `threemf` or `lib3mf` crates, or own writer; keep units, colours and object names |
| Slicer hand-off | 2 | "Open in slicer" for PrusaSlicer, OrcaSlicer, Bambu Studio, Cura |
| Integrated slicing | 5+ | Run an existing slicer as a **separate process** through its command line (the major ones are AGPL-3.0 [GH]; linking them would impose AGPL on Construct). A native slicer is a large project of its own |
| Printer communication | 7 | Plugin for open protocols (OctoPrint, Moonraker); never in the core |

Construct could exceed Fusion here: live printability feedback in the modelling view, per-face overhang shading, automatic hole compensation parameters and tolerance test coupons **(recommendation)**.

## 10. CAM and CNC Manufacturing Reference

### 10.1 Workflow

**Setup → tools → toolpath operations → generate → simulate → post process → NC program → machine.**

- A **setup** states the machine, operation type, work coordinate system, model, fixtures and stock [SETUP]. Stock modes: fixed or relative box, fixed or relative cylinder, fixed or relative tube, solid, or from the previous setup [API].
- Operation types: milling, turning, jet (cutting), additive [API].
- Setup groups, folders, patterns, tool orientation, manufacturing models (a CAM-only copy of the design for stock-side edits) [UI].

### 10.2 Libraries [REF]

Installed Fusion libraries: 14 tool libraries (cutting, holders, hole making, milling, turning in inch and metric, holder taper blanks, probes, tutorial), a post library of at least 100 entries (the listing was capped), and 53 machine definitions including generic 3-axis and 5-axis mills and additive machines. Local and cloud libraries are separate locations.

### 10.3 Toolpath strategies [UI]

| Group | Strategies | Availability |
|---|---|---|
| 2D | Face, 2D Contour, 2D Adaptive Roughing, 2D Offset Roughing, Slot, Trace, Thread, Bore, Circular, Engrave, 2D Chamfer, Feature Recognition | built-in |
| Drilling | Drill (with cycle types), Hole Recognition, Hole Manager, Hole Machining | built-in; 3-axis hole recognition listed under the Manufacturing Extension [XMFG] |
| 3D roughing | 3D Adaptive, 3D Offset Roughing, Model Area Clearance | built-in |
| 3D finishing | Parallel, Scallop, 3D Contour, Flat, Wall, Rib, Ramp, Pencil, Horizontal, Spiral, Radial, Morphed Spiral, Project, Blend, Morph, Flow, 3D Chamfer, Geodesic | built-in except where the extension page says otherwise (next row) |
| Advanced 3-axis and 3+2 | Steep and Shallow, Corner, Deburr, 3+2 Roughing/Clearing | Manufacturing Extension |
| 4/5-axis | Rotary roughing, Multi-Axis Roughing, Swarf, Advanced Swarf, Multi-Axis Contour, Multi-Axis Finishing, Rotary Parallel, Rotary Contour, multi-axis options on Contour, Blend and Flow, collision avoidance | Manufacturing Extension |
| Automation | Automated CAM, templates, hole manager | mixed **(unverified per item)** |
| Turning | Face, Profile Roughing and Finishing, Groove Roughing and Finishing, Adaptive Roughing, Single Groove, Thread, Chamfer, Part, Trace; sub-spindle grab and return, bar pull | built-in |
| Cutting | 2D profile for waterjet, laser, plasma | built-in |

Turn-mill combines turning and live-tool milling in one machine definition. The reported 2027 plans move 3+2 and turn-mill above the Standard tier (§19).

**Passes and linking.** Operations share parameter tabs: tool, geometry, heights, passes, linking; post-edit tools trim or delete passes, change leads and links, move entry points, replace the tool and edit feed rates (several are extension features) [XMFG] [UI].

### 10.4 Simulation and verification

Toolpath simulation shows tool, holder and shaft, machine, toolpaths, stock and in-process stock, detects issues (collisions), shows NC code, compares stock to model, and has a GPU-accelerated mode [UI]. Machine simulation uses the kinematic machine model; Machine Builder creates those models, with spindle/table collision added in November 2026 [REL].

### 10.5 Posting and documentation [POST] [NC]

- A **post processor** is a JavaScript `.cps` file that turns Fusion's neutral toolpath data into controller-specific G-code. Generic posts are installed; users edit them or download more.
- **NC Programs** group operations, post settings and machine into a repeatable output.
- **Setup sheets** export as HTML or Excel; machining time estimates are available through UI and API [API].
- Posting through the Autodesk cloud (cloud post) and posting to a CNC controller via Machine Connect are separate services.

### 10.6 Probing, inspection, fabrication [UI] [XMFG]

WCS probing, Probe Geometry, Inspect Surface, inspection plans, CMM setup, manual inspection, import results, live connection, part alignment and live part alignment, scan surface, inspection report (advanced items: Manufacturing Extension). Fabrication: component sources, nest studies, 2D profiles, process material library, additive-style arrangement.

### 10.7 API

The `cam` namespace has 411 classes and enums: setups, operations, strategies, templates, libraries, machines and kinematics, NC programs, post processing, setup sheets, hole recognition, nest studies, additive setups and process simulation, and custom operations [API].

### 10.8 Construct design (recommendation)

1. **Start with 2.5D**: facing, contour, pocket (offset and simple adaptive), drilling, engraving, plus 2D cutting. These need robust 2D offsetting and booleans, not exotic math.
2. **Neutral toolpath IR**: typed moves (rapid, linear, arc, helix, canned cycle, tool change, coolant, spindle) with metadata. Posts consume only the IR.
3. **Posts as sandboxed scripts** (WASM or an embedded scripting language) with golden-file tests per controller. Do not reuse Autodesk's `.cps` files.
4. **3D** next: drop-cutter and waterline on tessellations (OpenCAMLib, LGPL-2.1 [GH], is prior art), then rest machining with a dexel or voxel stock model.
5. **Multi-axis last**: it is research-grade and dangerous to get wrong.
6. **Safety:** never present unverified output as machine-ready. Require a simulation pass, show the controller and units, and ship machine-envelope checks early.

Prior art worth studying: FreeCAD's CAM workbench (LGPL-2.1 repository), LinuxCNC documentation for G-code semantics, Clipper2 (BSL-1.0) for polygon offsetting [GH].

## 11. Simulation and CAE Reference

### 11.1 Common model

- **All simulation studies solve on Autodesk's cloud**; a Simulation Extension subscription or token balance is needed for most types [SOLVE] [XSIM].
- Workflow: create study → (optional) **Simplify** environment to defeature or idealise without touching the design → materials → constraints → loads → contacts → mesh → **Pre-check** → Solve → Results (contours, probes, slice planes, animation, convergence, reports, up to four synchronised comparison views) [UI].
- **Mesh:** tetrahedral solids; default average element size 10 % of model size, curved (higher-order) elements on by default, grading factor 1.5; local mesh control and adaptive refinement [MESHSET] [UI]. Element order in the API: linear or parabolic [API].
- **Contacts:** Bonded, Offset Bonded, Separation (optional friction), Sliding, Rough, Free (nonlinear), self-contact; automatic and manual; some types are unavailable in modal analysis, and event simulation has its own handling [CONTYPE].
- **Loads** [API]: force, pressure, hydrostatic, moment, bearing, remote and point-mass related loads, gravity, linear and angular global loads; thermal: applied temperature, convection, radiation, internal heat, surface heat; cooling: flow rate, flow velocity, fan, heat sink.
- **Constraints** [API]: fixed, prescribed displacement, frictionless, pin, remote; connectors: rigid body, bolt (with nut or threaded hole, axial or torque preload), spring.
- **Materials:** from the material library; a separate nonlinear library holds plasticity data [REF].
- **API:** the `sim` namespace creates, clones, meshes and solves studies and reads settings; its study-type enum lists linear static, modal, electronics cooling, thermal, thermal stress, buckling, injection molding and generative — **not** nonlinear, event or shape optimisation [API].

- **Solver configuration:** per-study settings (mesh, adaptive refinement, load cases, and study-specific options) are set before solving; **Pre-check** reports missing inputs; **Solve Details** reports upload, scheduling, mesh information, warnings and solver error codes [SOLVE] [UI].

### 11.2 Analysis by analysis

| Study | What it calculates | Geometry | Main inputs | Results | Licence / solver | Limitations | API |
|---|---|---|---|---|---|---|---|
| **Static stress** [STATIC] | Linear elastic equilibrium (K u = F) | solid bodies (tetrahedra) | material, constraints, loads, contacts | displacement, strain, stress components and equivalents, reactions, factor of safety (yield or ultimate) | included with subscription; cloud (Nastran error codes are referenced in help) | small displacement, linear material | yes |
| **Modal frequencies** [MODAL] | Eigenvalues: natural frequencies and mode shapes | solids | material (density, stiffness), optional constraints and preload | frequencies, shapes, mass participation | Sim Ext or tokens | undamped; several contact types unavailable | yes |
| **Thermal (steady state)** [THERM] | Temperature field and heat flux | solids | conductivity, heat loads, convection, radiation | temperature, flux | Sim Ext or tokens | steady state; convection coefficient is user-supplied | yes |
| **Thermal stress** [XSIM] | Stress from a temperature field plus mechanical loads | solids | thermal and structural inputs | thermal and structural results | Sim Ext or tokens | linear | yes |
| **Structural buckling** [BUCK] | Linear (eigenvalue) buckling load factors | solids, mainly axially loaded | loads, constraints, material | load multipliers, mode shapes | Sim Ext or tokens | elastic assumption; ignores yield | yes |
| **Nonlinear static** [NONLIN] | Incremental equilibrium with material and geometric nonlinearity and contact | solids | nonlinear material data, load steps | stresses, strains, displacement history | Sim Ext or tokens | cost, convergence | partial (not in study enum) |
| **Quasi-static event** [QS] | Explicit time integration for slowly applied loads | solids | loads over time, contact, friction, damping | time history | Sim Ext or tokens | step size limited by the Courant condition | partial |
| **Dynamic event** [DYN] | Explicit central-difference solution of M a + C v + K u = F (impact) | solids | initial velocities, contact, element deletion | time history, failure | Sim Ext or tokens | very small time steps; long durations impractical | partial |
| **Shape optimisation** [SHAPE] | Material layout: which regions can be removed | solids | preserve regions, criteria (mass target), symmetry | suggested mesh | Sim Ext or tokens | mesh dependent; output is a guide to remodel, not CAD | partial |
| **Injection molding** [MOLD] | Filling, packing and warpage prediction | one body per study | polymer, injection locations, process settings | fill, pressure, temperature, warpage and quality results | Sim Ext or tokens | a single body per study | yes |
| **Electronics cooling** [ECOOL] | Board and component temperatures with air flow | PCB assembly | component heat (THERMALLOSS, MAXTEMP attributes), fans, heat sinks | temperatures, airflow | Sim Ext or tokens | air volume and simplification are automatic | yes |

Token prices are in §19.5. Ansys hand-off (send to Mechanical or Discovery, export setup) is an external integration that needs Ansys [UI].

### 11.3 Verification material

Fusion Help includes accuracy verification examples (elliptic membrane, hemisphere, square plate, square column, pin-ended double cross and others) [TOC]. These mirror the style of the classic NAFEMS benchmarks and are a good template for Construct's validation suite (§26).

### 11.4 Construct design (recommendation)

| Topic | Recommendation |
|---|---|
| Architecture | Solver behind a process boundary: Construct writes a neutral model (mesh, materials, BCs), an external solver returns results. This isolates crashes and licences |
| First solver | Linear static, then modal and buckling and steady thermal. Either drive CalculiX (GPL, as a separate program [CCX]) or write a focused Rust solver using `faer` and `nalgebra-sparse` |
| Meshing | This is the hard part. Gmsh (GPL v2 or later with exception [GMSH]) and TetGen (AGPLv3 since 1.5 [TETGEN]) are copyleft; Netgen is LGPL-2.1 and mmg is LGPL-3 [GH]; fTetWild is MPL-2.0 [GH]. Choose after deciding Construct's licence |
| Results | Reuse the CAD viewport: nodal fields, deformed shapes, probes, section planes |
| Honesty | Show mesh convergence guidance, units, and a validation badge per solver version. Never present results as certification |

## 12. Generative Design Reference

### 12.1 What it is [GENDES]

A cloud study that synthesises many alternative designs from engineering requirements, rather than analysing one.

### 12.2 Study inputs [UI] [GD-01]

| Input | Meaning |
|---|---|
| Preserve geometry | must exist in every outcome (interfaces, bosses) |
| Obstacle geometry | keep-out volumes; obstacle offsets |
| Starting shape | optional initial material |
| Symmetry planes | enforced symmetry |
| Loads and constraints | structural constraints, forces, gravity, angular and linear global loads, point mass, multiple load cases |
| Fluid Path inputs | fluid preserve, solid obstacle, fluid starting shape (fluid study; Insider Program) [XSIM] |
| Objectives | minimise mass or maximise stiffness, with safety factor and optional displacement limits [API] |
| Manufacturing methods | unrestricted, additive, 2.5-, 3- and 5-axis milling, 2-axis cutting, die casting [API] |
| Materials | a set of candidates |

### 12.3 Outputs [GENDES] [UI]

Outcomes explored as thumbnails, property lists, scatter plots, tables and 3D views with stress or flow overlays; similarity grouping and recommendations; favourites and labels; CSV export; comparison; **Design from Outcome** (editable geometry) and **Mesh Design from Outcome**.

### 12.4 Licence

Part of the Simulation Extension (which replaced the Generative Design Extension), or 11 tokens per study [XSIM] [TOKGEN].

### 12.5 How it differs from topology optimisation

| | Topology / shape optimisation (Fusion Shape Optimization) | Generative Design |
|---|---|---|
| Starts from | a full part that is carved away | interfaces and keep-outs; material grows or is chosen between them |
| Variants | one result per run | many outcomes across materials and manufacturing methods |
| Manufacturing constraints | limited | explicit input |
| Output | guide mesh | editable CAD or mesh design |

The row "Starts from" describes the general difference; Autodesk's internal algorithm is not published **(unverified)**.

### 12.6 Construct design (recommendation)

Stage 7. Begin with plain density-based (SIMP) or level-set topology optimisation on the in-house linear solver, run as a batch of parameter variations (volume fraction, material, overhang or draw-direction constraint). That already gives an "outcomes explorer". Mesh-to-B-rep reconstruction of results is the hard part; offer mesh output first.

## 13. Electronics and PCB Reference

### 13.1 Structure

An electronics design links a **schematic**, a **2D PCB** and a **3D PCB**, fed by **libraries** of symbols, footprints and 3D packages [UI] [API].

### 13.2 Capabilities [UI]

| Area | Commands and behaviour |
|---|---|
| Schematic | place components, net, bus, junction, label, modules and ports, net classes, rework tools, ERC, BOM, assembly variants, synchronise |
| SPICE | built-in **ngspice**: operating point, transient, AC, DC; sources, voltage and phase probes, model assignment, overlays [SPICE] |
| Board | outline from sketch, polyline, spline, arc, circle; signals; plated and non-plated holes; layer stack |
| Routing | manual, differential pair, multiple, vias, via stitching, meander; QuickRoute (airwire, signal, multiple, smooth, guided), fanout, **autorouter** with effort levels and cost parameters [AUTOR], QuickTune; copper pour, cutouts, restrict areas, unroute |
| Checks | design rules (clearances, mask and stencil openings and so on), ERC |
| Outputs | CAM preview and processor, Gerber, NC drill, ODB++, IPC-D-356 netlist, pick-and-place, assembly drawings, BOM |
| Libraries | symbol, footprint, package and component editors; component generator; ~48 parametric package generators; import EAGLE libraries; library.io link/push/pull; SPICE models; SMD and through-hole pads and arrays |
| Scripting | ULP (User Language Programs) and scripts; an electronics Python API since May 2026 [REL] |
| Collaboration | electronics designs use the same cloud data management as mechanical ones (projects, versions, sharing, §15), and libraries can be linked, pushed and pulled; no electronics-specific review workflow was verified |
| ECAD–MCAD | 3D PCB inside Design with push and pull of board shape and placement; cooling analysis (§11) |
| Signal integrity and EM | impedance and propagation-delay overlay through the **Signal Integrity Extension, closed to new purchase** [SI] [XSI]. Export of PCB data for Ansys [UI]. No native full-wave EM solver was found |
| Interchange | EAGLE import, Altium project import (July 2026) [REL] |

### 13.3 API

The `electron` namespace (221 classes and enums, 170 marked preview) models boards, schematics, libraries, nets, signals, vias, pads, pours, modules and variants, and can run non-interactive commands such as NET, ROUTE and MOVE [API]. The desktop MCP server exposes 61 electronics entity types for reading (§22).

### 13.4 Construct design (recommendation)

Do not build ECAD early. Order: (1) import KiCad board outlines and component placement, or IDF/STEP (check each format's licence and semantics), (2) 3D board visualisation and clearance checks, (3) round-trip board outline changes, (4) only then consider native schematic and PCB editors. KiCad (GPL-3.0 [GH]) is a mature open ECAD tool; interoperating beats duplicating it.

## 14. Technical Drawings Reference

### 14.1 Model [DWG]

A drawing is a separate document that references a design. Views and tables are **associative**: they update from the model. Drawings are made from a design or a sheet metal flat pattern, from scratch or from a **template** with placeholder views and tables [TEMPL].

### 14.2 Capabilities [UI]

| Area | Items |
|---|---|
| Views | base, projected, auxiliary, section, simple section, detail, break, breakout section, crop, perspective, placeholders |
| View settings | scale, visual style (visible and hidden edges), content of full assembly or visible only [API] |
| 2D sketching | view sketches with constraints; offset, rotate, trim, extend, move, copy, delete |
| Centre geometry | centre line, centre mark, centre mark pattern, edge extension |
| Dimensions | general, auto dimension, tidy up, arrange, match, break; ordinate, linear, aligned, angular, radius, diameter, jogged, arc length, curve minimum and maximum, baseline, chain |
| Text and symbols | text, note, leader note, hole and thread note, bend note, image |
| GD&T and symbols | feature control frame, datum identifier, surface texture (ISO 21920-1:2021 and ASME Y14.36-2018 added in November 2026 [REL]), welding (ISO and ASME), taper and slope, edge symbol |
| Tables | parts list, balloons, bend table, hole table, configuration table, custom table, revision history, markers and clouds |
| Sheets | ISO A0–A4, ASME A–E and custom sizes; multiple sheets; title blocks and borders |
| Standards | ISO and ASME, metric or imperial [DWG] [API] |
| Electronics views | layer stack, copper, drills and tables |
| Output | PDF, DWG, DXF per sheet, CSV tables [UI] [API] |
| Release | item number, quick release, change order from the drawing (Manage) |

Geometric characteristics in the API: straightness, flatness, circularity, cylindricity, profile of a line and of a surface, angularity, perpendicularity, parallelism, position, concentricity, coaxiality, symmetry, circular and total runout [API].

### 14.3 Model-based definition

3D annotations (hole and thread, leader note, dimension, geometric tolerance, general note) authored on the model; authoring requires the Design or Manufacturing Extension, and STEP export can carry PMI [XDES] [UI] [API].

### 14.4 Construct design (recommendation)

- The core algorithm is **hidden line removal** on B-rep (exact) with a mesh-based fallback; sections are boolean cuts plus hatching.
- Keep drawing entities as references to model topology (persistent IDs), so dimensions survive edits and report "lost reference" clearly when they cannot.
- Output SVG and PDF natively (`krilla` or `pdf-writer`), DXF through `dxf` or `acadrust`.
- Implement ISO and ASME rules as data (styles), not code branches.
- Plan semantic PMI (machine-readable tolerances) from the start of the data model, even if the authoring UI comes late.

## 15. Data Management and Collaboration Reference

### 15.1 Standard capabilities

| Capability | Behaviour |
|---|---|
| Storage | Hubs → projects → folders → items, in Autodesk's cloud [BASICS] [TOC] |
| Versions | Saving creates versions; **milestones** name important ones; history and restore [UI] |
| Sharing | Share links with "latest version", optional download and password; project members and roles [SHARE] |
| Comments and review | comments on designs; the web client views and marks up designs (the web client is not included with Personal Use or trials) |
| Concurrency | Design Reservation (lock) and Collaborative Editing (rolling out in 2026, not in education) [COLLAB] [REL] |
| References | designs reference other designs; versions are tracked and can be updated |
| Offline | manual caching; up to **two weeks**; on reconnect the **last save wins**; uploads, new folders and milestones are unavailable offline [OFFLINE] |
| Desktop Connector | file-system access to cloud data for other products [TOC] |
| Data regions | hubs can select a region (India and Germany added in November 2026) [REL] |

### 15.2 Fusion Manage and paid data features [MANAGE]

Item numbering, release with change orders, change requests, problem reports, tasks, approval templates, lifecycle states, roles, dashboards and workspaces. Fusion Manage is a separate PLM product that an administrator enables; some basic numbering and release commands appear in the design and drawing Manage tabs [UI]. Autodesk's pages list it with the "Fusion for Design" offering [ACCESS].

### 15.3 APIs

- Desktop API `core` data objects: hubs, projects, folders, data files; move, copy, promote, download, create milestone and data version [API].
- **Manufacturing Data Model API** (GraphQL, hosted by Autodesk) for product data and BOM exports; it had deprecations and breaking changes during 2026 [REL].
- **Fusion Data MCP** server for agents (§22.2) [MCPC].

### 15.4 Construct design (recommendation)

Construct's advantage can be **files you own**:

| Need | Recommendation |
|---|---|
| Format | A documented container (ZIP) holding a schema-versioned operation log or feature tree, parameters, a cached B-rep, tessellation and thumbnails. Text or canonical binary, deterministic, so it can be diffed |
| Versions | Local history first; optional Git (with large-file handling) |
| Offline | The default, not a mode |
| Collaboration | Later: operation-based sync (CRDT libraries `automerge`, `yrs`, `loro` exist), with feature-level conflict resolution and explicit "rebase" of features, not last-save-wins |
| Release and PLM | Part numbers, revisions and release states as plain metadata; a server is optional and separate |
| Privacy | No account, no telemetry by default |

Note that CRDTs merge data, not geometric intent: two merged edits can still produce a failing recompute. Design the failure-and-repair experience **(estimate)**.

## 16. Import and Export Compatibility Matrix

### 16.1 Verified formats

Columns "Import" and "Export" follow Autodesk's supported-formats page [FORMATS], which distinguishes what **Personal Use** can do. Autodesk states that **every format in the table is supported with commercial subscriptions**, and that a blank Personal Use cell means a commercial subscription is required. ✓ = available with Personal Use; C = commercial subscription; — = not listed or not applicable.

| Format | Import | Export | Geometry carried | Assembly | Appearance / metadata | Parametric history | Notes |
|---|---|---|---|---|---|---|---|
| Fusion `.f3d` | ✓ | ✓ | all Fusion data | single design | yes | **yes** | native archive; API import and export [EXPORT] [API] |
| Fusion `.f3z` | ✓ | C | all | with external references | yes | yes | archive with referenced designs |
| Drawing template `.f2t` | ✓ | ✓ | drawing template | — | — | — | |
| STEP `.stp/.step` | ✓ | ✓ | B-rep, PMI | yes | names, colours, PMI | no | preferred neutral format |
| IGES `.igs/.iges` | ✓ | C (the page's cell is blank; a note says IGES export is commercial only) | surfaces, curves | limited | limited | no | API has IGES export options [API] |
| SAT/SAB (ACIS) | C | ✓ | B-rep | limited | limited | no | import supports ACIS up to version 7 only |
| SMB | C | ✓ | B-rep (Autodesk ShapeManager binary) | limited | limited | no | |
| SMT | ✓ | ✓ | B-rep (ShapeManager text) | limited | limited | no | API import and export |
| Parasolid `.x_t/.x_b` | C | — | B-rep | yes | partial | no | import only |
| Inventor `.ipt/.iam` | ✓ | ✓ | B-rep | yes | partial | no | |
| SolidWorks parts and assemblies | C | — | B-rep | yes | partial | no | `.slddrw` drawings cannot be opened |
| CATIA V5, CATIA V6 | C | — | B-rep | yes | partial | no | translator updates in 2026 [REL] |
| Creo / Pro/E | C | — | B-rep | yes | partial | no | |
| NX `.prt` | C | — | B-rep | yes | partial | no | |
| Solid Edge | C | — | B-rep | yes | partial | no | |
| Rhino `.3dm` | C | — | NURBS | partial | partial | no | |
| Alias `.wire` | C | — | NURBS surfaces | partial | partial | no | |
| SketchUp `.skp` | ✓ | ✓ | faceted | yes | materials | no | |
| JT | ✓ | C | tessellation / B-rep | yes | partial | no | |
| Granite `.g`, Neutral `.neu` | C | — | B-rep | — | — | no | |
| 123D `.123dx` | C | — | legacy | — | — | no | |
| TSM (T-Spline mesh) | C | — | T-Spline control data | no | no | no | |
| STL | ✓ | ✓ | mesh | no | none | no | unitless |
| OBJ | ✓ | ✓ | mesh | groups | materials | no | unitless |
| 3MF | ✓ | ✓ | mesh | multiple objects | colour, units | no | |
| FBX | ✓ | ✓ | mesh / scene | hierarchy | materials | no | |
| USD/`.usdz` | ✓ | ✓ | mesh / scene | hierarchy | materials | no | API exports USD |
| SPD | ✓ | ✓ | (format not otherwise documented here) | — | — | — | listed by Autodesk; purpose **unverified** |
| SVG | ✓ | — | 2D curves | — | — | — | inserted into sketches |
| DXF | ✓ | ✓ for sketch export; **File > Export DXF is commercial only** | 2D | — | layers | no | flat pattern DXF from sheet metal |
| DWG | C | ✓ | 2D, 3D | — | layers | no | drawings export DWG |
| EAGLE `.sch/.brd/.lbr` | C | — | electronics | — | — | — | |
| Electronics `.fsch/.fbrd/.flbr` | C | ✓ | electronics | — | — | — | |
| `cam360` | C | ✓ | (CAM data) | — | — | — | as listed |

The geometry, assembly, metadata and history columns are the author's summary of what each format can carry in general; Autodesk's page does not specify them, and they were **not tested** in Fusion. Where Autodesk's table shows both cells blank for Personal Use, export support with a commercial subscription is not spelled out by the page; "—" means no export was found.

### 16.2 Other outputs verified elsewhere

| Output | Where | Source |
|---|---|---|
| PDF | drawings | [API] [UI] |
| Gerber, NC drill, ODB++, IPC-D-356, pick-and-place | electronics | [UI] |
| NC / G-code, setup sheets (HTML, Excel), Autodesk CLD, PRM, Formlabs, additive build files | manufacture | [API] |
| CSV / XLSX | BOM, parameters, drawing tables | [BOM] [PARAM] |
| Video | animation | [VIDEO] |
| SVF | design export (Autodesk viewing format) | [API] |
| STEP flat pattern, DWG flat pattern | sheet metal | [API] |
| Altium projects | import (July 2026) | [REL] |

**JSON:** no JSON design import or export was found; JSON appears in add-in manifests [SCRIPTS] and in API and MCP payloads.

**Not verified:** PDF import, IDF, DAE (Collada), glTF, PLY, VRML, IFC. Do not assume Fusion reads or writes them.

### 16.3 API coverage

- Export manager: IGES, STEP, SAT, SMT, Fusion archive, STL, 3MF, USD, OBJ, DXF (sketch and flat pattern), STEP and DWG flat pattern, SVF [API].
- Import manager: IGES, STEP, SAT, SMT, Fusion archive, DXF 2D, SVG, electronics [API].

### 16.4 Construct priorities (recommendation)

1. Native format with tests for forward and backward compatibility.
2. STEP AP214/AP242 import and export with names, colours and assemblies — the single most important interchange feature.
3. STL, 3MF, OBJ; DXF and SVG for 2D.
4. glTF (not a verified Fusion format, but valuable).
5. IGES import.
6. Treat proprietary formats (SolidWorks, NX, CATIA, `.f3d`) as optional third-party plugins with legal review; the open decoders noted in §21 are young.

## 17. API and Plugin Reference

### 17.1 Languages and packaging

| Aspect | Detail |
|---|---|
| Languages | **Python** and **C++** (full), **TypeScript** (beta in July 2026, released September 2026; its manual page carries a preview marker) [PY] [CPP] [REL] |
| Scripts vs add-ins | A script runs once; an add-in stays loaded, can run on startup and adds commands [SCRIPTS] |
| Manifest | JSON `.manifest` with `autodeskProduct` ("Fusion360"), `type`, `id`, `author`, `description` (localised map), `version`, `runOnStartup`, `supportedOS` [SCRIPTS] |
| Install location (Windows) | `%appdata%\Autodesk\Autodesk Fusion\API\AddIns` and `…\Scripts` [SCRIPTS] |
| C++ | Visual Studio or Xcode projects, compiled per operating system; errors are return codes, not exceptions; objects use a `Ptr` smart pointer [CPP] |
| Python | Debugged through VS Code [PY] |
| Distribution | Design and Make Marketplace (app store) [UI] |

### 17.2 Object model [BASICS]

`Application` → documents and data; `Document` → products; `Design` → root component → sketches, features, construction geometry, bodies, occurrences, joints. Parallel products: CAM, Drawing, Electronics, Simulation. Every object exposes `objectType`, `classType` and validity. Geometry-math classes (points, vectors, matrices, curves, NURBS) live in `core`.

Two layers of geometry access matter:
- **Feature API** (parametric, appears in the timeline).
- **TemporaryBRepManager** [TBREP]: direct kernel access without history — booleans, primitives (box, cylinder, cone, sphere, torus), helix wire, ruled surface, silhouette and outline projection, copy, delete faces, import and export of bodies.

### 17.3 Commands, events and UI [EVENTS] [PALETTE] [CUSTOMF]

- Commands are defined, then react to events (created, input changed, validate, preview, execute, destroy) with typed command inputs.
- Application events cover document, command, selection and data changes.
- **Palettes** are docked or floating HTML windows with two-way messaging to the add-in.
- **Custom graphics** draw non-model geometry in the canvas.
- **Attributes** attach persistent name/value data to entities.
- **Custom features** (preview) let an add-in own a timeline feature that recomputes; Autodesk says not to ship programs that use preview functionality.

### 17.4 Units and threading

Internal units are cm, radians and kg in Design; CAM uses its own set [UNITS]. The API is driven from the main application thread; background work must marshal back through custom events (general Fusion add-in practice; **verify** before relying on it).

### 17.5 What the installed API contains [API]

| Namespace | Classes and enums | Classes marked preview | Main subject |
|---|---|---|---|
| `adsk.core` | 386 | 6 | Application, documents, data, UI, geometry math, import |
| `adsk.fusion` | 1195 | 234 | Design modelling, features, assemblies, render, animation, export |
| `adsk.cam` | 411 | 1 | Manufacture: setups, operations, libraries, posting, additive |
| `adsk.drawing` | 240 | 170 | Drawing views, annotations, symbols, export |
| `adsk.electron` | 221 | 170 | Schematic, board, library objects |
| `adsk.sim` | 158 | 104 | Simulation and generative studies |
| `adsk.volume` | 44 | 0 | Volumetric and lattice models |

### 17.6 Feature collections and how to create each [API]

Read from the installed `adsk.fusion` definitions. A collection with no `add`/`create…` method can only read existing features.

| Feature collection | Creation entry points | Preview? |
|---|---|---|
| `ArrangeFeatures` | createInput, add |  |
| `BaseFeatures` | add |  |
| `BossFeatures` | add, createInput |  |
| `BoundaryFillFeatures` | createInput, add |  |
| `BoxFeatures` | **none (read only)** |  |
| `ChamferFeatures` | createInput, add, createInput2 |  |
| `CircularPatternFeatures` | createInput, add |  |
| `CoilFeatures` | **none (read only)** |  |
| `CombineFeatures` | createInput, add |  |
| `CornerClosureFeatures` | createInput, add | class |
| `CosmeticBendFeatures` | createInput, add | class |
| `CustomFeatures` | createInput, add | class |
| `CylinderFeatures` | **none (read only)** |  |
| `DeleteFaceFeatures` | add |  |
| `DeriveFeatures` | createInput, add |  |
| `DraftFeatures` | createInput, add |  |
| `EmbossFeatures` | createInput, add |  |
| `ExtendFeatures` | createInput, add |  |
| `ExtrudeFeatures` | createInput, add, addSimple |  |
| `FilletFeatures` | createInput, add, createFullRoundFilletInput, addFullRoundFillet, createRuleFilletInput, addRuleFillet |  |
| `FlangeFeatures` | createBaseFlangeInput, createContourFlangeInput, createEdgeFlangeInput, add |  |
| `FoldFeatures` | createInput, add | class |
| `FormFeatures` | add |  |
| `HemFeatures` | createHemFeatureInput, add |  |
| `HoleFeatures` | createSimpleInput, createCounterboreInput, createCountersinkInput, add |  |
| `JoinByBendFeatures` | createInput, add | class |
| `LoftedFlangeFeatures` | createInput, add | class |
| `LoftFeatures` | createInput, add |  |
| `MergeFacesFeatures` | createInput, add |  |
| `MeshCombineFaceGroupsFeatures` | createInput, add | class |
| `MeshCombineFeatures` | createInput, add | class |
| `MeshConvertFeatures` | createInput, add | class |
| `MeshGenerateFaceGroupsFeatures` | createInput, add | class |
| `MeshPlaneCutFeatures` | createInput, add |  |
| `MeshReduceFeatures` | createInput, add | class |
| `MeshRemeshFeatures` | createInput, add | class |
| `MeshRemoveFeatures` | createInput, add | class |
| `MeshRepairFeatures` | createInput, add | class |
| `MeshReverseNormalFeatures` | createInput, add | class |
| `MeshSeparateFeatures` | createInput, add | class |
| `MeshShellFeatures` | createInput, add | class |
| `MeshSmoothFeatures` | createInput, add | class |
| `MirrorFeatures` | createInput, add |  |
| `MoveFeatures` | createInput, add, createInput2 |  |
| `OffsetFacesFeatures` | createInput, add |  |
| `OffsetFeatures` | createInput, add |  |
| `PatchFeatures` | createInput, add |  |
| `PathPatternFeatures` | createInput, add |  |
| `PipeFeatures` | createInput, add |  |
| `RectangularPatternFeatures` | createInput, add |  |
| `RefoldFeatures` | createInput, add |  |
| `RemoveFeatures` | add |  |
| `ReplaceFaceFeatures` | createInput, add |  |
| `ReverseNormalFeatures` | add |  |
| `RevolveFeatures` | createInput, add |  |
| `RibFeatures` | createInput, add |  |
| `RipFeatures` | createRipFeatureInput, add |  |
| `RuledSurfaceFeatures` | createInput, add |  |
| `RuleFilletFeatures` | **none (read only)** |  |
| `ScaleFeatures` | createInput, add |  |
| `SheetMetalChamferFeatures` | createInput, add | class |
| `SheetMetalFilletFeatures` | createInput, add | class |
| `ShellFeatures` | createInput, add |  |
| `SilhouetteSplitFeatures` | createInput, add |  |
| `SphereFeatures` | **none (read only)** |  |
| `SplitBodyFeatures` | createInput, add |  |
| `SplitFaceFeatures` | createInput, add |  |
| `StitchFeatures` | createInput, add |  |
| `SurfaceDeleteFaceFeatures` | add |  |
| `SweepFeatures` | createInput, add, createInputForSolid |  |
| `TessellateFeatures` | createInput, add | class |
| `ThickenFeatures` | createInput, add |  |
| `ThreadFeatures` | createInput, createThreadInfo, add |  |
| `TorusFeatures` | **none (read only)** |  |
| `TrimFeatures` | createInput, add |  |
| `UnfoldFeatures` | createInput, add |  |
| `UnstitchFeatures` | add |  |
| `UntrimFeatures` | createInputFromFaces, createInputFromLoops, add |  |
| `VolumetricCustomFeatures` | add, createInput | class |
| `VolumetricModelFeatures` | createInput, add | class |
| `VolumetricModelToMeshFeatures` | add, createInput | class |
| `WebFeatures` | createInput, add |  |

Classes marked "preview" by Autodesk (they may change; Autodesk says not to use them in distributed programs):

- `adsk.core` (6): CopyFileInput, Curve3DPath, DataComponent, SelectionFilterSettings, CopyDesignFileInput, ElectronicsImportOptions
- `adsk.fusion` (234): AnimationAction, AnimationActor, AnimationComponent, AnimationExplodeInput, AnimationVideoInput, AssemblyConstraint, AssemblyConstraintCenteredPlaneDefinition, AssemblyConstraintDefinition, AssemblyConstraintDefinitions, AssemblyConstraintLimits, AssemblyConstraints, AssemblyConstraintSet, AssemblyConstraintSetInput, AssemblyConstraintSets, ConfigurationRule, ConfigurationRuleBlockValue, ConfigurationRuleCondition, ConfigurationRuleIfBranch, ConfigurationRuleNumberSelectionEntry, ConfigurationRuleResult, ConfigurationRulesIssue, ConfigurationRulesManager, ConfigurationRulesModifyInput, ConfigurationRulesResult, ConfigurationRuleStatement, ConfigurationRuleStatus, ConfigurationRuleStatusesResult, CornerClosureFeatureInput, CornerClosureFeatures, CosmeticBendFeatureInput, CosmeticBendFeatures, CustomConfigurationValues, CustomFeatureDefinition, CustomFeatureDependencies, CustomFeatureDependency, CustomFeatureInput, CustomFeatureParameters, CustomFeatures, CustomNamedValues, EditFormInput, FlangeEdgeDefinition, FlangeEdgeDefinitions, FlangeFeatureDefinition, FlangeFeatureInput, FoldBendLineDefinition, FoldBendLineDefinitions, FoldFeatureInput, FoldFeatures, FormAddFaceInput, FormInsertEdgeInput, FormInsertPointInput, FormSubdivideInput, JoinByBendFeatureInput, JoinByBendFeatures, Light, LightDistribution, Lights, LightShape, LoftedFlangeFeatureInput, LoftedFlangeFeatures, MeshCombineFaceGroupsFeatureInput, MeshCombineFaceGroupsFeatures, MeshCombineFeatureInput, MeshCombineFeatures, MeshConvertFeatureInput, MeshConvertFeatures, MeshGenerateFaceGroupsFeatureInput, MeshGenerateFaceGroupsFeatures, MeshReduceFeatureInput, MeshReduceFeatures, MeshRemeshFeatureInput, MeshRemeshFeatures, MeshRemoveFeatureInput, MeshRemoveFeatures, MeshRepairFeatureInput, MeshRepairFeatures, MeshReverseNormalFeatureInput, MeshReverseNormalFeatures, MeshSeparateFeatureInput, MeshSeparateFeatures, MeshShellFeatureInput, MeshShellFeatures, MeshSmoothFeatureInput, MeshSmoothFeatures, OccurrenceDefinition, PMIAnnotation, PMIAnnotations, PMIDatumModifier, PMIDatumReference, PMIDatumTarget, PMIDisplaySettings, PMIGeometricValue, PMIGeometricValueTolerance, PMIHoleThreadNotes, PMIImportedDimensions, PMIImportedFolders, PMIImportedGDTDatums, PMIImportedGeometricTolerances, PMIImportedGraphicals, PMIImportedNotes, PMIImportedSurfaceTextures, PMIInput, PMILeaderLineNotes, PMIRoughness, PMISegment, PMISettings, RefoldFeatureInput, SheetMetalChamferEdgeSet, SheetMetalChamferEdgeSetInput, SheetMetalChamferEdgeSetInputs, SheetMetalChamferEdgeSets, SheetMetalChamferFeatureInput, SheetMetalChamferFeatures, SheetMetalFilletEdgeSet, SheetMetalFilletEdgeSetInput, SheetMetalFilletEdgeSetInputs, SheetMetalFilletEdgeSets, SheetMetalFilletFeatureInput, SheetMetalFilletFeatures, SheetMetalRuleOverride, TessellateFeatureInput, TessellateFeatures, TSplineManager, UnfoldFeatureInput, UserCoordinateSystem, UserCoordinateSystemGeometry, UserCoordinateSystemInput, VolumetricCustomFeatureInput, VolumetricCustomFeatures, VolumetricModelFeatureInput, VolumetricModelFeatures, VolumetricModelToMeshFeatureInput, VolumetricModelToMeshFeatures, AlignAssemblyConstraintDefinition, AngleAssemblyConstraintDefinition, AnimationMoveAction, AnimationRotationAction, AnimationViewAction, AnimationVisibilityAction, BaseFlangeFeatureDefinition, BaseFlangeInput, BendRadiusOverride, BendReliefOverride, CenteredAssemblyConstraintDefinition, ConfigurationRuleAndBlock, ConfigurationRuleBooleanValue, ConfigurationRuleCommentBlock, ConfigurationRuleExpressionValue, ConfigurationRuleGetBlock, ConfigurationRuleGetRangeValue, ConfigurationRuleIfBlock, ConfigurationRuleNotBlock, ConfigurationRuleNumberSelectionValue, ConfigurationRuleNumberValue, ConfigurationRuleOrBlock, ConfigurationRuleRawCondition, ConfigurationRuleRawStatement, ConfigurationRuleSetBlock, ConfigurationRuleSetRangeValue, ConfigurationRuleStringListValue, ConfigurationRuleStringValue, ContentLibraryOccurrenceDefinition, ContourFlangeFeatureDefinition, ContourFlangeInput, CornerClosureFeature, CosmeticBendFeature, CustomFeature, CustomFeatureEvent, CustomFeatureEventArgs, CylinderLightShape, DiffuseLightDistribution, DirectionalLight, DiscLightShape, DWGFlatPatternExportOptions, EdgeFlangeFeatureDefinition, EdgeFlangeInput, FlangeFeature, FoldFeature, FullLengthFlangeEdgeDefinition, JoinByBendFeature, LineLightShape, LoftedFlangeFeature, MeshConvertFeature, MeshFeature, PhotometricLight, PMICreatedAnnotation, PMIHoleThreadNoteInput, PMIImportedDimension, PMIImportedFolder, PMIImportedGDTDatum, PMIImportedGeometricTolerance, PMIImportedGraphical, PMIImportedNote, PMIImportedSurfaceTexture, PMILeaderLineNoteInput, PMILineBreakSegment, PMISymbolSegment, PMITextSegment, PointLight, PointLightShape, RectangleLightShape, SheetMetalChamferFeature, SheetMetalFilletFeature, SphereLightShape, SpotLight, SpotLightDistribution, STEPFlatPatternExportOptions, SymmetricFlangeEdgeDefinition, TangentAssemblyConstraintDefinition, ThreeBendCornerOverride, TwoBendCornerOverride, TwoOffsetsFlangeEdgeDefinition, TwoSidedFlangeEdgeDefinition, UniformLightDistribution, VolumetricCustomFeature, VolumetricModelFeature, VolumetricModelToMeshFeature, WebLightDistribution, CustomFeatureParameter, FastenerOccurrenceDefinition, MeshCombineFaceGroupsFeature, MeshCombineFeature, MeshGenerateFaceGroupsFeature, MeshReduceFeature, MeshRemeshFeature, MeshRemoveFeature, MeshRepairFeature, MeshReverseNormalFeature, MeshSeparateFeature, MeshShellFeature, MeshSmoothFeature, PMIHoleThreadNote, PMILeaderLineNote, TessellateFeature
- `adsk.cam` (1): PowerMillImportedToolLibrary
- `adsk.drawing` (170): AnimationPreferences, AnnotationSettings, Arc, Arcs, AssemblyPreferences, AssemblySheetPreferences, AutoCenterLineOptions, AutoCenterMarkOptions, AutoDimensionBasePreferences, AutoDimensionInput, AutomationPreferences, AuxiliaryViewInput, BackingWeldTypeOptions, BaseViewInput, BendTableInput, BendTableRow, BendTables, CenterLineOptions, CenterMark, CenterMarkOptions, CenterMarks, Circle, Circles, ComponentPreferences, ComponentSheetViewPreferences, ConfigurationTable, ConfigurationTableInput, ConfigurationTables, CreateDrawingInput, CustomSheetSize, CustomTableInput, CustomTables, DimensionSettings, DocumentSettings, DrawingDimension, DrawingDimensions, DrawingManager, DrawingPoint, DrawingSketch, DrawingSketches, DrawingStandardsSettings, DrawingSymbol, DrawingSymbolInput, DrawingSymbols, DrawingViewOptions, DrawingViewPreferences, DrawingViewSettings, Ellipse, Ellipses, FeatureControlFrameSectionInput, FlatPatternOrthogonalViewPreferences, FlatPatternPreferences, FoldedModelPreferences, GeneralTableSettings, GlobalPreferences, HatchSettings, HoleTable, HoleTableInput, HoleTables, ImageInsertInput, Images, LabelSettings, Line, Lines, LineWidthSettings, NondestructiveExaminationWeldSymbolTypeOptions, NoteSettings, OverlayWeldTypeOptions, PartsListSettings, PerspectiveViewInput, PerspectiveViewParameters, PlugASMEWeldTypeOptions, PlugWeldTypeOptions, ProjectedViewInput, Rectangle, Rectangles, RevisionHistorySettings, RevisionTableInput, RevisionTableRow, SecondProcessWeldParameters, Sheet, SheetBorder, SheetInput, Sheets, SketchSettings, SketchSymbol, SketchSymbols, SpotASMEWeldSymbolTypeOptions, SpotWeldTypeOptions, StudASMEWeldSymbolTypeOptions, SurfacingWeldSymbolTypeOptions, SymbolPaletteList, SymbolSettings, Table, TableSettings, Text, TextInput, Texts, TextSettings, TextStyle, TitleBlock, TitleBlockAttributeParameter, TitleBlockInput, TitleBlocks, UnitSettingParameters, UnitSettings, View, ViewCurve, ViewCurves, ViewParameters, Views, ViewSettings, WeldASMEDistanceLayoutOptions, WeldDistanceLayoutOptions, WeldParameters, WeldSecondProcessTypeOptions, WeldTailSideParameters, WeldTypeOptions, AlignedDrawingDimension, AngularDrawingDimension, ArcLengthDrawingDimension, ArcViewCurve, AutoDimensionComponentPreferences, BackRunOrBackingWeldTypeOptions, BendTable, CircleViewCurve, CurveMinMaxDrawingDimension, CustomTable, DatumIdentifierInput, DatumIdentifierSymbol, DiameterDrawingDimension, DrawingViewFlatPatternPreferences, DWGExportOptions, DXFExportOptions, EdgeSymbol, EdgeSymbolInput, EdgeWeldTypeOptions, EllipseViewCurve, FeatureControlFrameInput, FeatureControlFrameSymbol, FilletASMEWeldTypeOptions, FilletWeldTypeOptions, FlatPatternDrawingViewSettings, JoggedRadiusDrawingDimension, LinearDrawingDimension, LineViewCurve, OrdinateDrawingDimension, PlugCircularHolesWeldTypeOptions, PlugSlotsWeldTypeOptions, PolylineViewCurve, RadiusDrawingDimension, RevisionTable, SeamASMEWeldSymbolTypeOptions, SeamWeldTypeOptions, SizedWeldTypeOptions, SlotASMEWeldTypeOptions, SplineViewCurve, SquareButtWeldTypeOptions, SquareGrooveWeldTypeOptions, StakeWeldTypeOptions, SurfaceTextureSymbol, SurfaceTextureSymbolInput, TaperSlopeSymbol, TaperSlopeSymbolInput, TextDataValue, WeldSymbol, WeldSymbolInput, ScarfGrooveWeldTypeOptions, VButtWeldTypeOptions, VGrooveWeldTypeOptions
- `adsk.electron` (170): AirWireList, Arc, Area, BusDefinitions, Busses, CamExportOptions, CircleList, Circles, Class, Classes, ContactRefs, Contacts, DeviceList, Devices, DeviceSets, Dimensions, EcadCommandBatchResult, EcadCommandInput, EcadCommandMessage, EcadCommandMessages, EcadCommandResult, EcadCommandResults, EcadObject, EcadPoint2D, ElectronicsExportManager, ElectronicsExportOptions, ElectronManager, Elements, Error, Errors, FrameList, Frames, GateList, Gates, Grid, HoleList, Holes, IndexedAttribute, IndexedAttributes, IndexedComponent, IndexedDevice, IndexedDevices, IndexedLibraries, IndexedLibrary, IndexedPackage, InstanceInput, InstancePin, InstancePins, Instances, JunctionList, Junctions, Labels, Layers, Libraries, LibraryManager, LibraryQueryResult, LibrarySearchHit, LibrarySearchInput, LibrarySearchResults, MetaAttributes, ModuleInstanceList, ModuleInstances, Modules, NetRouteResult, Nets, Packages, Packages3d, PadInput, PadList, Pads, Parts, PinInput, PinList, PinRefs, Pins, PlacedAttributes, PolyCutouts, PolyPourInput, PolyPours, PolyShapes, PortInstances, PortNetMapping, PortNetMappingEntry, PortRefs, Ports, RectangleList, Rectangles, RouteInput, Segments, Sheets, SignalRouteResult, SignalRouting, Signals, SmdInput, SmdList, Smds, Splines, Symbols, Technologies, TextInput, TextList, Texts, UnconnectMarkList, UnconnectMarks, Units, VariantDefs, Variants, ViaInput, ViaList, Vias, WireList, Wires, AirWire, BoardDocument, Bus, BusDefinition, Circle, Contact, ContactRef, Device, DeviceSet, Dimension, EcadDesign, EcadDesignDocument, EcadDrawing, Element, Frame, Gate, Hole, Instance, Junction, Label, Layer, LibraryDocument, MetaAttribute, Module, ModuleInstance, Net, Package, Package3d, Pad, Part, PdfExportOptions, Pin, PinRef, PlacedAttribute, PolyCutout, PolyPour, PolyShape, Port, PortInstance, PortRef, Rectangle, SchematicDocument, Segment, Sheet, Signal, Smd, Spline, Symbol, Technology, Text, UnconnectMark, Variant, VariantDef, Via, Wire, Board, Library, Schematic
- `adsk.sim` (104): AdaptiveMeshRefinementSettings, AdditiveManufacturingSetup, AxisMaskDefinition, AxisSelectionDefinition, BoltConnectorDefinition, Connector, ConnectorInput, Connectors, Constraint, ConstraintInput, Constraints, ContactBase, ContactInput, Contacts, CuttingManufacturingSetup, DieCastingManufacturingSetup, DisplacementComponent, DisplacementLimitDefinition, GeneralSettings, GenerativeModel, GenerativeModels, GenerativeObjectiveDefinition, GenerativeStudyMaterial, GenerativeStudyMaterials, GenerativeStudySettings, Load, LoadCase, LoadCases, LoadInput, Loads, LocalDisplacementLimit, LocalMeshControl, LocalMeshControlInput, LocalMeshControls, ManufacturingConstraints, ManufacturingOrientation, MaterialAssignment, MaterialAssignments, MeshSettings, MillingConfiguration, Objectives, ObstacleOffset, ObstacleOffsets, OptionalDouble, PointMass, PointMasses, PointMassInput, PrecheckMessage, PreloadDefinition, SafetyFactorThresholds, Settings, SimDefaultUnits, SimulationModel, SimulationModels, SolveDetails, SolveDetailsMessage, SolveSettings, Studies, Study, VectorDefinition, AngularGlobalLoad, AngularLoadInput, AppliedTemperatureLoad, AppliedTemperatureLoadInput, AutomaticPointMass, AutomaticPointMassInput, BearingLoad, BoltConnector, BoltConnectorInput, Contact, CostFuture, FiveAxisMillingConfiguration, FixedConstraint, ForceLoad, FrictionlessConstraint, GenerativeStudy, GlobalDisplacementLimitDefinition, GravityLoad, HydrostaticPressureLoad, LinearGlobalLoad, LocalDisplacementLimitDefinition, LocalMeshControlByEntities, LocalMeshControlByEntitiesInput, ManualPointMass, ManualPointMassInput, MaximizeStiffnessObjectiveDefinition, MeshFuture, MinimizeMassObjectiveDefinition, MomentLoad, PinConstraint, PrescribedDisplacementConstraint, PressureLoad, RemoteConstraint, RigidBodyConnector, RigidBodyConnectorInput, Simulations, SimUnitsManager, SolveFuture, StructuralConstraintInput, StructuralLoadInput, ThermalConvectionLoad, ThermalConvectionLoadInput, ThreeAxisMillingConfiguration, TwoPointFiveAxisMillingConfiguration

### 17.7 Representative operations

A minimal script shape (documented structure; not executed during this research):

```python
import adsk.core, adsk.fusion

def run(context):
    app = adsk.core.Application.get()
    design = adsk.fusion.Design.cast(app.activeProduct)
    root = design.rootComponent
    sketch = root.sketches.add(root.xYConstructionPlane)
    sketch.sketchCurves.sketchCircles.addByCenterRadius(
        adsk.core.Point3D.create(0, 0, 0), 2.0)            # radius in cm
    extrudes = root.features.extrudeFeatures
    extrudes.addSimple(
        sketch.profiles.item(0),
        adsk.core.ValueInput.createByString("10 mm"),
        adsk.fusion.FeatureOperations.NewBodyFeatureOperation)
```

The pattern is consistent across features: get the collection → `createInput(...)` → set options → `add(input)`.

### 17.8 Limitations observed

- Box, cylinder, sphere, torus, coil and rule-fillet **feature** collections expose no creation method (read only); use temporary B-rep and base features instead.
- Interactive T-Spline and sculpting operations are largely not exposed.
- Preview areas (assembly constraints, animation, much of drawing and electronics, parts of simulation) may change.
- Automation needs a running, signed-in Fusion on a desktop; headless or server execution of the desktop API was not found. Autodesk's cloud automation services are a separate offering that was not researched **(unverified)**.
- Cloud rendering submission was not found.

### 17.9 Ecosystem

Add-ins through the Design and Make Marketplace and independent repositories; common categories are gear and spur generators, parameter import/export, post processors, slicer senders, and vendor machine integrations. Individual third-party add-ins were not audited.

### 17.10 What Construct should expose (recommendation)

1. **One typed command layer** (`CreateSketch`, `Extrude`, `AddConstraint`, `Export`…) used by the GUI, undo/redo, the file format, plugins, scripts and MCP.
2. **Rust crate API** (`construct-api`) with stable, semver-versioned document queries and commands.
3. **Plugins as WebAssembly components** (`wasmtime` or `extism`) with declared capabilities (files, network, UI). Do not rely on native Rust dynamic libraries: Rust has no stable ABI.
4. **Embedded scripting** for end users (Python through `pyo3`, or `rhai`/Lua for a small footprint).
5. **Declarative UI for plugins**: inputs, preview and validation, like Fusion's command inputs, so plugins look native.
6. **Custom features as first-class** feature-graph nodes with a pure `recompute(inputs) → geometry` contract.
7. **Persistent IDs and attributes** in the public API.
8. A **built-in MCP server** (`rmcp`) with read, screenshot and command tools, permissions and an undo boundary per agent action.

## 18. User Interface and Workflow Reference

### 18.1 Screen anatomy and the purpose of each part

| Element | Purpose |
|---|---|
| Application bar | file, save, undo/redo, job status (online/offline, cloud jobs), notifications, profile and preferences |
| Data panel | browse hubs, projects, folders and designs; insert and derive |
| Workspace switcher | change discipline (Design, Generative Design, Render, Animation, Simulation, Manufacture, Drawing, electronics) while keeping one document |
| Toolbar with tabs and panels | tools grouped by task; panels can be pinned into the toolbar |
| Browser (tree) | structure: document settings, named views, origin, joints, bodies, sketches, construction, components; visibility and activation |
| Canvas | 3D view, selection, in-canvas manipulators and dimension entry |
| Snapping | sketch grid show/hide and snap-to-grid in the Sketch Palette [SKPAL]; object snaps in drawings; vertex snapping in Form |
| Visibility | show, hide and isolate in the browser; slice the model at the sketch plane; toggles for profiles, points, dimensions, constraints and projected geometry [SKPAL] |
| Notifications | job status and in-product notices (for example maintenance warnings) in the application bar [OFFLINE] |
| ViewCube and navigation bar | orientation, home view, orbit, pan, zoom, look-at, display and grid settings |
| Timeline | design history: rollback, reorder, group, suppress, edit, health colours |
| Sketch palette | per-sketch display and behaviour options [SKETCH] |
| Marking menu | right-click radial menu for frequent and repeat commands |
| Command search | find and run a command by name |
| Comments panel | discussion attached to the design |
| Autodesk Assistant | chat-driven help and automation [TOKAI] [REL] |
| Text commands window | diagnostic command console |

Some elements in this table (marking menu, navigation bar, application bar contents) are described from general familiarity with Fusion and the help table of contents rather than a page read line by line **(partly unverified)**.

### 18.2 Interaction patterns worth keeping

1. Select-then-command **and** command-then-select.
2. Live preview with in-canvas manipulators, and a numeric box that accepts expressions.
3. Contextual environments (Sketch, Form, Base Feature, Sheet Metal flat pattern, Simplify, Manufacturing Model) with an explicit "Finish" action.
4. Automatic operation choice (join, cut, new body) inferred from drag direction and overlap, always overridable.
5. Presets for command defaults [RIB].
6. Selection filters, chain/tangent selection, selection sets.
7. Errors stay attached to the failed feature; the rest of the model remains usable.

### 18.3 Preferences and settings [UI] [REL]

General (language, API, offline cache), design behaviour (design type, modelling intent), material and unit defaults, graphics (DirectX 11 on Windows since 2026; DirectX 9 retired), navigation presets, SpaceMouse, keyboard shortcuts (a Command Shortcut Manager preview arrived in November 2026), drawing and manufacture defaults. Esc cancels long computations (November 2026).

### 18.4 Construct UI guidance (recommendation)

- Keyboard-first: command palette, remappable shortcuts, presets imitating common navigation styles.
- Never block the UI thread: recompute, mesh and solve run in cancellable background jobs.
- Show **why** something failed, and offer the repair.
- Accessibility (`accesskit`), high-DPI, dark and light themes, localisation from the start.
- Fewer workspaces than Fusion: Model, Assemble, Draw, Make (CAM and print), Analyze.
- Do not copy Fusion's icons, layout artwork or wording.

### 18.5 Command inventory of the installed product [UI]

The following lists were enumerated from Fusion 2707.1.23. They depend on the licence and on context; identical panels that repeat across tabs or workspaces are listed once, so later workspaces show only their own panels.
Workspace and environment names reported by Fusion (38 entries, some are contextual environments that reuse a name):

Form (`TSplineEnvironment`), Design (`FusionSolidEnvironment`), Generative Design (`GenerativeEnvironment`), Edit Model (`EditModelWMEnv`), Explore (`ExploreEnvironment`), Surface (`FusionSurfaceEnvironment`), Sheet Metal (`FusionSheetMetalEnvironment`), PCB (`PCBEnvironment`), 3D PCB (`PCB3DEnvironment`), Package (`Package3DEnvironment`), Render (`FusionRenderEnvironment`), Animation (`Publisher3DEnvironment`), Simulation (`SimulationEnvironment`), Simplify (`SimplifyWMEnv`), Compare (`SimCompareEnvironment`), Manufacture (`CAMEnvironment`), Modeling (`FusionModelingEnvironment`), Assemble (`FusionAssembleEnvironment`), Visualization (`FusionVisualizationEnvironment`), ResultsViewerDora (`ResultsViewerEnvironmentDora`), ResultsViewerHawkeye (`ResultsViewerEnvironmentHawkeye`), Prepare (`MfgWorkingModelEnv`), Machine Builder (`MachineBuilderEnvironment`), Drawing (`FusionDocumentationEnvironment`), Drawings Block Editor (`FusionDrawingsBlockEditorEnv`), Drawings Sketch Editor (`FusionDrawingsSketchEnv`), Drawings Sketch Symbol Editor (`FusionDrawingsSketchSymbolEnv`), Drawings Sketch Editor (`FusionDrawingsViewSketchEnv`), Electronics Library (`ElectronEmptyLbrEnvironment`), Electronics Library - Component (`ElectronDeviceEnvironment`), Electronics Library - Footprint (`ElectronFootprintEnvironment`), Electronics Library - Symbol (`ElectronSymbolEnvironment`), Electronics 3D Package (`ElectronPackageEnvironment`), Electronics Design (`PCBDesignEnvironement`), Schematic Editor (`SchEditorEnvironement`), PCB Editor (`BoardLayoutEnvironement`), ParaMesh (`ParaMeshEnvironment`).


##### Design workspace

- **SOLID** tab
  - *Create*: Create Sketch; Create Form; Derive; Extrude; Revolve; Sweep; Loft; Rib; Web; Emboss; Hole; Thread; Box; Cylinder; Sphere; Torus; Coil; Pipe; Bounding Solid; Mirror; Thicken; Boundary Fill; Find Features; Fluid Volume; Create Base Feature; Joint Origin
  - *Modify*: Press Pull; Edit Face; Fillet; Chamfer; Shell; Draft; Scale; Combine; Offset Face; Replace Face; Split Face; Split Body; Silhouette Split; Move/Copy; Align; Delete; Remove; Arrange; Physical Material; Appearance; Manage Materials; Change Parameters; Compute All; Compute Unresolved; Convert
  - *ASSEMBLE*: Insert Component; New Component; Duplicate With Joints; Create Relationships; Align Constraint; Angle Constraint; Center Constraint; Tangent Constraint; Joint; As-Built Joint; Joint Origin; Rigid Group; Drive Joints; Motion Link; Motion Study; Enable Contact Sets; Enable All Contact; Disable Contact; New Contact Set
  - *Configure*: Configure; Display Configuration Table; Create Configuration Rules
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Inspect*: Measure; Section Analysis; Interference; Center of Mass; Curvature Comb Analysis; Curvature Map Analysis; Draft Analysis; Environment Map Analysis; Isocurve Analysis; Zebra Analysis; Accessibility Analysis; Minimum Radius Analysis; Component Connection Analysis; Fastener Stack Analysis; Grapher; Edit Component Connection Analysis; Display Component Colors; Edit Component Colors; Display Mesh Face Groups; Assembly Statistics; Sustainability Insights
  - *Insert*: Decal; Canvas; Insert SVG; Insert DXF; Insert Component; Insert Local; Duplicate With Joints; Insert Derive; Insert a manufacturer part; Insert TraceParts Supplier Components
  - *ASSEMBLE*: Add To Assembly
  - *Select*: Select; Window Selection; Freeform Selection; Paint Selection; Chain Selection; Selection Bar; Component Drag; Selection Filters
  - *Position*: Capture Position; Revert Position
- **SURFACE** tab
  - *Create*: New Component; Create Sketch; Create Form; Derive; Extrude; Loft; Box; Cylinder; Sphere; Torus; Coil; Pipe; Mirror; Thicken; Boundary Fill; Joint Origin
  - *Modify*: Press Pull; Edit Face; Fillet; Chamfer; Extend; Scale; Split Face; Split Body; Move/Copy; Align; Delete; Remove; Convert; Physical Material; Appearance; Manage Materials; Change Parameters; Compute All; Compute Unresolved
  - *ASSEMBLE*: Insert Component; New Component; Duplicate With Joints; Create Relationships; Align Constraint; Angle Constraint; Center Constraint; Tangent Constraint; Joint; As-Built Joint; Joint Origin; Rigid Group; Drive Joints; Motion Link; Motion Study; Enable Contact Sets; Enable All Contact; Disable Contact; New Contact Set
  - *Configure*: Configure; Display Configuration Table; Create Configuration Rules
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Insert*: Decal; Canvas; Insert SVG; Insert DXF; Insert Component; Insert Local; Duplicate With Joints; Insert Derive; Insert a manufacturer part; Insert TraceParts Supplier Components
  - *ASSEMBLE*: Add To Assembly
- **Mesh** tab
  - *Create*: New Component; Insert Mesh; Tessellate; Create Mesh Section Sketch; Create Base Mesh Feature
  - *Prepare*: Repair; Generate Face Groups; Combine Face Groups; Create Face Group
  - *Modify*: Direct Edit; Remesh; Reduce; Plane Cut; Shell; Combine; Smooth; Smooth Boundary; Reverse Normal; Close Cracks; Erase And Fill; Bridge; Mesh Align; Attract to Reference; Texture Extrude; Separate; Move/Copy; Scale Mesh; Delete; Remove; Convert Mesh; Convert To Quad Mesh; Physical Material; Appearance; Change Parameters; Compute All; Bill of Materials
  - *ASSEMBLE*: Insert Component; New Component; Duplicate With Joints; Create Relationships; Align Constraint; Angle Constraint; Center Constraint; Tangent Constraint; Joint; As-Built Joint; Joint Origin; Rigid Group; Drive Joints; Motion Link; Motion Study; Enable Contact Sets; Enable All Contact; Disable Contact; New Contact Set
  - *Configure*: Configure; Display Configuration Table; Create Configuration Rules
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Insert*: Decal; Canvas; Insert SVG; Insert DXF; Insert Component; Insert Local; Duplicate With Joints; Insert Derive; Insert a manufacturer part; Insert TraceParts Supplier Components
  - *ASSEMBLE*: Add To Assembly
  - *Select*: Select; Window Selection; Freeform Selection; Paint Selection; Mesh Palette; Selection Filters
  - *Export*: 3D Print
- **FORM** tab
  - *Create*: New Component; Create Sketch; Loft
  - *Modify*: Move/Copy; Align; Delete; Physical Material; Appearance; Manage Materials
  - *Utilities*: Convert
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Insert*: Decal; Canvas; Insert SVG; Insert DXF; Insert Component; Insert Local; Duplicate With Joints; Insert Derive; Insert a manufacturer part; Insert TraceParts Supplier Components
  - *ASSEMBLE*: Add To Assembly
  - *Finish Form*: Finish Form
- **SHEET METAL** tab
  - *Create*: New Component; Create Sketch; Derive; Extrude; Hole; Thread; Mirror; Joint Origin
  - *Modify*: Fillet; Chamfer; Move/Copy; Align; Delete; Remove; Physical Material; Appearance; Manage Materials; Change Parameters; Compute All; Compute Unresolved
  - *ASSEMBLE*: Insert Component; New Component; Duplicate With Joints; Create Relationships; Align Constraint; Angle Constraint; Center Constraint; Tangent Constraint; Joint; As-Built Joint; Joint Origin; Rigid Group; Drive Joints; Motion Link; Motion Study; Enable Contact Sets; Enable All Contact; Disable Contact; New Contact Set
  - *Configure*: Configure; Display Configuration Table; Create Configuration Rules
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Insert*: Decal; Canvas; Insert SVG; Insert DXF; Insert Component; Insert Local; Duplicate With Joints; Insert Derive; Insert a manufacturer part; Insert TraceParts Supplier Components
  - *ASSEMBLE*: Add To Assembly
- **PLASTIC** tab
  - *Create*: New Component; Create Sketch; Create Form; Derive; Extrude; Revolve; Sweep; Loft; Rib; Web; Emboss; Hole; Thread; Box; Cylinder; Sphere; Torus; Coil; Pipe; Mirror; Thicken; Boundary Fill; Create Base Feature; Joint Origin
  - *Modify*: Press Pull; Edit Face; Fillet; Chamfer; Shell; Draft; Scale; Combine; Offset Face; Replace Face; Split Face; Split Body; Silhouette Split; Move/Copy; Align; Delete; Remove; Arrange; Physical Material; Appearance; Manage Materials; Change Parameters; Compute All; Compute Unresolved; Convert
  - *ASSEMBLE*: Insert Component; New Component; Duplicate With Joints; Create Relationships; Align Constraint; Angle Constraint; Center Constraint; Tangent Constraint; Joint; As-Built Joint; Joint Origin; Rigid Group; Drive Joints; Motion Link; Motion Study; Enable Contact Sets; Enable All Contact; Disable Contact; New Contact Set
  - *Configure*: Configure; Display Configuration Table; Create Configuration Rules
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Insert*: Decal; Canvas; Insert SVG; Insert DXF; Insert Component; Insert Local; Duplicate With Joints; Insert Derive; Insert a manufacturer part; Insert TraceParts Supplier Components
  - *ASSEMBLE*: Add To Assembly
- **ASSEMBLY** tab
  - *INSERT*: Insert Component; Insert parameters; Duplicate With Joints; Insert Derive; Decal; Canvas; Add To Assembly
  - *Create*: New Component; Create Sketch; Derive
  - *Relationships*: Create Relationships; Align Constraint; Angle Constraint; Center Constraint; Tangent Constraint; Joint; As-Built Joint; Rigid Group; Joint Origin
  - *Motion*: Drive Joints; Motion Link; Motion Study
  - *Modify*: Move/Copy; Align; Delete; Remove; Arrange; Change Parameters; Physical Material; Appearance; Manage Materials; Compute All
  - *Contact*: Enable Contact Sets; Enable All Contact
  - *Configure*: Configure; Display Configuration Table; Create Configuration Rules
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
- **UTILITIES** tab
  - *MODELING TOOLS*: Modeling Tools
  - *Make*: 3D Print
  - *Nest*: Nest Preparation
  - *Add-ins*: Scripts and Add-Ins...; Design and Make Marketplace; Fusion API
  - *Utility*: Manage Materials; Compute All; Entity Tracking Debug
  - *Inspect*: Measure; Section Analysis; Interference; Center of Mass; Curvature Comb Analysis; Curvature Map Analysis; Draft Analysis; Isocurve Analysis; Zebra Analysis; Accessibility Analysis; Minimum Radius Analysis; Component Connection Analysis; Fastener Stack Analysis; Grapher; Edit Component Connection Analysis; Display Component Colors; Edit Component Colors; Display Mesh Face Groups; Assembly Statistics; Sustainability Insights
- **Model-Based Definition** tab
  - *Create*: Hole and Thread; Leader Note; Dimension; Geometric Tolerance; General Note
- **AUTOMATION** tab
  - *Add-ins*: Scripts and Add-Ins...; Design and Make Marketplace; Fusion API
  - *System Modeler*: System Modeler; System Modeler Documentation
- **PCB** tab
  - *Create*: New Component
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Insert*: Decal; Canvas; Insert SVG; Insert DXF; Insert Component; Insert Local; Duplicate With Joints; Insert Derive; Insert a manufacturer part; Insert TraceParts Supplier Components
  - *ASSEMBLE*: Add To Assembly
- **Package** tab
  - *Package*: Move/Copy; Measure; Package Generator; Axial Generator; BGA Generator; Chip Generator; SOIC Generator; DFN-2 Generator; DFN-3 Generator; DFN-4 Generator; Pin Header(Male) Right Angle Generator; Receptacle Header(Female) Right Angle Generator; Pin Header(Male) Straight Generator; Receptacle Header(Female) Straight Generator; SON Generator; Chip LED Generator; QFP Generator; QFN Generator; Chip Array, 2 Side Convex Generator; Chip Array, 2 Side Flat/Concave Generator; Chip Array, 4 Side Flat/Concave Generator; SOT143 Generator; SOT223 Generator; SOT23 Generator; SOTFL Generator; PLCC Generator; Oscillator_j Generator; Oscillator_l Generator; SOJ Generator; Crystal Generator; Crystal(HC49) Generator; DIP Generator; E-Cap Generator; Melf Generator; Molded Generator; Female Standoff/Spacer Generator; Male-Female Standoff/Spacer Generator; SOD Generator; Snap Lock Generator; Radial Generator; Radial Round Led Generator; Cornerconcave Generator; SODFL Generator; TO/DPAK Generator; Surface Mount Receptacle Header (Female) Straight Generator; Surface Mount Pin Header (Male) Straight Generator; Surface Mount Pin Header (Male) Right Angle Generator; DIP Socket Generator; Radial Dipped Rectangle Generator
- **BASE FEATURE SOLID** tab
  - *Create*: Create Sketch; Create Form; Derive; Extrude; Revolve; Sweep; Loft; Rib; Web; Emboss; Hole; Thread; Box; Cylinder; Sphere; Torus; Coil; Pipe; Bounding Solid; Mirror; Thicken; Boundary Fill; Find Features; Fluid Volume; Create Base Feature; Joint Origin
  - *Modify*: Press Pull; Edit Face; Fillet; Chamfer; Shell; Draft; Scale; Combine; Offset Face; Replace Face; Split Face; Split Body; Silhouette Split; Move/Copy; Align; Delete; Remove; Arrange; Physical Material; Appearance; Manage Materials; Change Parameters; Compute All; Compute Unresolved; Convert
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Insert*: Decal; Canvas; Insert SVG; Insert DXF; Insert Component; Insert Local; Duplicate With Joints; Insert Derive; Insert a manufacturer part; Insert TraceParts Supplier Components
  - *ASSEMBLE*: Add To Assembly
  - *Finish Base Feature*: Finish Base Feature
- **BASE FEATURE SURFACE** tab
  - *Create*: New Component; Create Sketch; Create Form; Derive; Extrude; Loft; Box; Cylinder; Sphere; Torus; Coil; Pipe; Mirror; Thicken; Boundary Fill; Joint Origin
  - *Modify*: Press Pull; Edit Face; Fillet; Chamfer; Extend; Scale; Split Face; Split Body; Move/Copy; Align; Delete; Remove; Convert; Physical Material; Appearance; Manage Materials; Change Parameters; Compute All; Compute Unresolved
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Insert*: Decal; Canvas; Insert SVG; Insert DXF; Insert Component; Insert Local; Duplicate With Joints; Insert Derive; Insert a manufacturer part; Insert TraceParts Supplier Components
  - *ASSEMBLE*: Add To Assembly
  - *Finish Base Feature*: Finish Base Feature
- **SKETCH** tab
  - *CREATE*: Line; Midpoint Line; Ellipse; Conic Curve; Point; Text; Fit Curves to Mesh Section; Mirror; Circular Pattern; Rectangular Pattern; Sketch Dimension
  - *MODIFY*: Fillet; Blend Curve; Offset; Trim; Extend; Break; Sketch Scale; Move/Copy; Change Parameters
  - *CONSTRAINTS*: AutoConstrain; AutoConstrain from datum; Horizontal/Vertical; Coincident; Tangent; Equal; Parallel; Perpendicular; Fix/UnFix; MidPoint; Concentric; Collinear; Symmetry; Curvature; Polygon
  - *Configure*: Configure; Display Configuration Table; Create Configuration Rules
  - *Insert*: Decal; Canvas; Insert SVG; Insert DXF; Insert Component; Insert Local; Duplicate With Joints; Insert Derive; Insert a manufacturer part; Insert TraceParts Supplier Components
  - *ASSEMBLE*: Add To Assembly
  - *Finish Sketch*: Finish Sketch; Finish with AutoConstrain
- **POSITION** tab
  - *Modify*: Press Pull; Edit Face; Fillet; Chamfer; Shell; Draft; Scale; Combine; Replace Face; Split Face; Split Body; Silhouette Split; Move/Copy; Align; Delete; Change Parameters; Compute All; Compute Unresolved; Convert
  - *Finish Position*: Finish Position; Cancel Position
- **Direct Mesh Editing** tab
  - *Create*: Insert Mesh
  - *Prepare*: Repair; Generate Face Groups; Combine Face Groups; Create Face Group
  - *Modify*: Direct Edit; Remesh; Reduce; Plane Cut; Shell; Combine; Smooth; Smooth Boundary; Reverse Normal; Close Cracks; Erase And Fill; Bridge; Mesh Align; Attract to Reference; Texture Extrude; Separate; Move/Copy; Scale Mesh; Delete; Remove; Convert Mesh; Convert To Quad Mesh; Physical Material; Appearance; Change Parameters; Compute All; Bill of Materials
  - *ASSEMBLE*: Insert Component; New Component; Duplicate With Joints; Create Relationships; Align Constraint; Angle Constraint; Center Constraint; Tangent Constraint; Joint; As-Built Joint; Joint Origin; Rigid Group; Drive Joints; Motion Link; Motion Study; Enable Contact Sets; Enable All Contact; Disable Contact; New Contact Set
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Export*: 3D Print
  - *Finish direct editing*: Finish Direct Edit

##### Render workspace

- **RENDER** tab
  - *AI Visualization*: AI Visualization
  - *Setup*: Physical Material; Appearance; Scene Settings; Light; Decal; Texture Map Controls; Move/Copy
  - *OPTICAL OVERRIDES*: Dielectric Priority Control
  - *In-canvas Render*: In-canvas Render; In-canvas Render Settings; Capture Image...

##### Animation workspace

- **ANIMATION** tab
  - *Storyboard*: New Storyboard
  - *Transform*: Transform Components; Restore Home; Auto Explode: One Level; Auto Explode: All Levels; Manual Explode; Show/Hide; Appearance
  - *View*: View
  - *Publish*: Publish Video

##### Simulation workspace

- **SETUP** tab
  - *Study*: New Simulation Study; New Simulation Study From Generative Design; Copy Study; Update Simulation Study
  - *Simplify*: Simplify
  - *Shape Optimization*: Target Body; Preserve Region; Shape Optimization Criteria; Symmetry Plane
  - *Materials*: Study Materials; Material Properties; Manage Physical Materials; Display Study Material Colors
  - *Rigid Bodies*: Rigid Bodies
  - *Constraints*: Structural Constraints; Prescribed Translation; Prescribed Rotation; Bolt Connector; Rigid Body Connector; Spring Connector
  - *Loads*: Transient Loads; Structural Loads; Thermal Loads; Initial Linear Velocity; Initial Angular Velocity; Linear Global Load; Angular Global Load; Toggle Gravity On; Toggle Gravity Off; Edit Gravity; Point Mass (Auto); Point Mass (Manual)
  - *Contacts*: Global Contacts; Manage Contacts; Automatic Contacts; Manual Contacts
  - *Thresholds*: Safety Factor Thresholds
  - *Display*: Model View; Mesh View; DOF View; Groups View; Toggle Wireframe Visibility
  - *Manage*: Settings; Load Case Attributes; Local Mesh Control; Adaptive Mesh Refinement; Element Deletion Criteria
  - *Solve*: Pre-check; Data Check; Solve; Job Status; Generate Mesh; Solve Details; Show Meshing Issues; Hide Meshing Issues
  - *ANSYS*: Send Study to Ansys® Mechanical™; Send Study to Ansys® Discovery™; Export Study to Ansys® Setup
  - *Results*: Simulation Results
  - *Inspect*: Measure; Display Component Colors; Transparent Surfaces Toggle; History
  - *Select*: Select; Window Selection; Freeform Selection; Paint Selection; Select Adjacent Faces; Selection Filters
- **UTILITIES** tab
  - *Add-ins*: Scripts and Add-Ins...; Design and Make Marketplace
- **RESULTS** tab
  - *RESULT TOOLS*: Animate; Promote; Convergence Plot; Mass Participation Factors; Legend Options; Legend Min/Max; Report
  - *COMPARE*: Compare
  - *DEFORMATION*: Undeformed; Actual; Adjusted 0.5x; Adjusted; Adjusted 2x; Adjusted 5x
  - *Display*: Mesh View; DOF View; Groups View; Toggle Wireframe Visibility
  - *Manage*: Load Case Attributes
  - *Inspect*: Show Min/Max; Create Surface Probes; Create Point Probe; Show All Probes; Hide All Probes; Delete All Probes; Center of Mass; Reactions; Create Slice Plane; Transparent Surfaces Toggle; Solver Data; History
  - *Finish Results*: Finish Results
- **RESULTS** tab
  - *Study*: Guided Results; Results; Molding Process
  - *Compare*: Compare
  - *Display*: Mesh View; Wireframe View
  - *Inspect*: Min/Max Probes; Point Probes; Surface Probes; Show All Probes; Hide All Probes; Delete All Probes; Cutting Planes; Reactions; Center of Mass; History
  - *2D PLOTS*: Convergence Plot
  - *MASS PARTICIPATION*: Mass Participation Factors
  - *Solver Data*: Solver Data
  - *Report*: Report
- **COMPARE** tab
  - *Synchronize*: Synchronize Cameras; Synchronize Result Types; Synchronize Legends; Synchronize Animations
  - *Layouts*: Two Horizontal Views; Two Vertical Views; One Vertical and Two Horizontal Views; One Horizontal and Two Vertical Views; Four Views; One Horizontal and Three Vertical Views; One Vertical and Three Horizontal Views
  - *DEFORMATION*: Undeformed; Actual; Adjusted 0.5x; Adjusted; Adjusted 2x; Adjusted 5x
  - *Display*: Mesh View; Wireframe View
  - *Finish Compare*: Finish Compare
- **COMPARE** tab
  - *Synchronize*: Synchronize Camera; Synchronize Result Type; Synchronize Min/Max
  - *Animate*: Animate
  - *Options*: Legend Min/Max; Legend Options; 2D Chart
  - *Display*: Mesh View; Toggle Wireframe Visibility

##### Simplify workspace

- **SIMPLIFY SOLID** tab
  - *CREATE*: New Simulation Model; New Generative Model; Create Sketch; Extrude; Revolve; Sweep; Rib; Hole; Box; Cylinder; Sphere; Connector Obstacle; Mirror; Thicken; Fluid Volume
  - *Modify*: Remove Features; Remove Faces; Replace with Primitives; Press Pull; Fillet; Chamfer; Shell; Draft; Scale; Combine; Offset Face; Replace Face; Move/Copy; Align
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Inspect*: Measure; Section Analysis; Interference; Display Component Colors; Transparent Surfaces Toggle; History
  - *Finish Simplify*: Finish Simplify
- **SIMPLIFY SURFACE** tab
  - *Create*: New Simulation Model; New Generative Model; Create Sketch; Extrude; Revolve; Patch; Offset; Mirror; Thicken
  - *Modify*: Remove Features; Remove Faces; Replace with Primitives; Press Pull; Fillet; Chamfer; Trim; Extend; Stitch; Unstitch; Reverse Normal; Scale; Split Face; Split Body; Move/Copy; Align
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Finish Simplify*: Finish Simplify
- **IDEALIZE** tab
  - *Create*: New Simulation Model; New Generative Model; Create Sketch; Extrude; Revolve; Patch; Offset; Mirror; Thicken
  - *Modify*: Remove Features; Remove Faces; Replace with Primitives; Press Pull; Fillet; Chamfer; Trim; Extend; Stitch; Unstitch; Gap Fill; Reverse Normal; Move/Copy; Align
  - *SHELLS*: Midsurface Shell; Offset Shell; Shell from Surface
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Finish Simplify*: Finish Simplify
- **SKETCH** tab
  - *CREATE*: Line; Midpoint Line; Ellipse; Conic Curve; Point; Mirror; Circular Pattern; Rectangular Pattern; Sketch Dimension; Finish Sketch
  - *MODIFY*: Fillet; Trim; Extend; Break; Sketch Scale; Offset; Move/Copy
  - *AUTOMATE*: AutoConstrain; Quick Sketch Auto Constraint; Auto Arrange Dimension
  - *CONSTRAINTS*: Coincident; Collinear; Concentric; MidPoint; Fix/UnFix; Parallel; Perpendicular; Horizontal/Vertical; Tangent; Equal; Symmetry; Polygon
  - *Insert*: Decal; Canvas; Background Canvas; Insert T-Spline; Insert SVG; Insert DXF; Insert McMaster-Carr Component
  - *Finish Sketch*: Finish Sketch
- **TOOLS** tab
  - *Return*: Return to Previous Workspace; Return to Moldflow

##### Generative Design workspace

- **DEFINE** tab
  - *Study*: New Generative Study; Copy Study; Study Settings
  - *Edit Model*: Edit Model
  - *Design Space*: Preserve Geometry; Fluid Preserve Geometry; Obstacle Geometry; Solid Obstacle Geometry; Starting Shape; Fluid Starting Shape; Symmetry Plane; Obstacle Offset; Solid Obstacle Offset
  - *Design Conditions*: Structural Constraints; Structural Loads; Angular Global Load; Linear Global Load; Load Case Attributes; Point Mass (Manual)
  - *Design Criteria*: Objectives; Manufacturing
  - *Materials*: Study Materials; Study Material; Manage Physical Materials
  - *Generate*: Pre-check; Previewer; Generate; Job Status; Generate Details
  - *Explore*: Explore Generative Results
  - *Inspect*: Measure; History
  - *Select*: Select; Select Face Priority; Select Body Priority; Window Selection; Freeform Selection; Paint Selection; Select Adjacent Faces; Selection Filters
- **EXPLORE** tab
  - *Display*: Thumbnail View; Properties View; Scatter Plot View; Table View; Model View; Transparent View; Stress View; Pressure View; Flow Line View; Design Preview
  - *Show*: Preserve Geometry View; Obstacle Geometry View; Starting Shape View
  - *Export*: Export CSV
  - *Compare*: Compare
  - *Create*: Design from Outcome; Mesh Design from Outcome; Job Status
  - *Finish Outcome View*: Finish Outcome View
  - *Finish Explore*: Finish Explore
- **OUTCOME VIEW** tab
  - *Display*: Thumbnail View; Properties View; Scatter Plot View; Table View; Model View; Transparent View; Stress View; Pressure View; Flow Line View; Design Preview
  - *Show*: Preserve Geometry View; Obstacle Geometry View; Starting Shape View
  - *Compare*: Compare
  - *Tag*: Add to Favorites; Add Label
  - *Create*: Design from Outcome; Mesh Design from Outcome; Job Status
  - *Finish Outcome View*: Finish Outcome View
  - *Finish Explore*: Finish Explore

##### Explore workspace

- **EDIT MODEL SOLID** tab
  - *CREATE*: New Simulation Model; New Generative Model; Create Sketch; Extrude; Revolve; Sweep; Rib; Hole; Box; Cylinder; Sphere; Connector Obstacle; Mirror; Thicken; Fluid Volume
  - *Modify*: Remove Features; Remove Faces; Replace with Primitives; Press Pull; Fillet; Chamfer; Shell; Draft; Scale; Combine; Offset Face; Replace Face; Move/Copy; Align
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Finish Edit Model*: Finish Edit Model
- **EDIT MODEL SURFACE** tab
  - *Create*: New Simulation Model; New Generative Model; Create Sketch; Extrude; Revolve; Patch; Offset; Mirror; Thicken
  - *Modify*: Remove Features; Remove Faces; Replace with Primitives; Press Pull; Fillet; Chamfer; Trim; Extend; Stitch; Unstitch; Reverse Normal; Scale; Split Face; Split Body; Move/Copy; Align
  - *Construct*: User Coordinate System (UCS); Offset Plane; Plane at Angle; Tangent Plane; Midplane; Perpendicular Plane; Plane Through Two Edges; Plane Through Three Points; Plane Along Path; Axis Through Cylinder/Cone/Torus; Axis Perpendicular To Face; Axis Through Two Planes; Axis Through Two Points; Axis Through Edge; Point At Vertex; Point Through Two Edges; Point Through Three Planes; Point At Center Of Circle/Sphere/Torus; Point At Edge And Plane; Point Along Path
  - *Finish Edit Model*: Finish Edit Model

##### Manufacture workspace

- **Milling** tab
  - *Setup*: New Setup; Create NC Program; New Folder; New Pattern; Manual NC; Probe WCS; New Setup Group; Tool Orientation; Insert Manufacturing Data; Debug Cad Object Parameters; Create Manufacturing Model
  - *2D*: Feature Recognition; 2D Adaptive Roughing; 2D Offset Roughing (Pocket); Face; 2D Contour; Slot; Trace; Thread; Bore; Circular; Engrave; 2D Chamfer
  - *3D*: 3D Adaptive Roughing; 3D Offset Roughing (Pocket); 3+2 Roughing; Model Area Clearance; Steep and Shallow; Flat; Wall; Rib; Parallel; Scallop; 3D Contour; Ramp; Pencil; Horizontal; Spiral; Radial; Morphed Spiral; Project; Blend; Morph; Corner; Flow (Old); Flow; 3D Chamfer; Deburr; Geodesic
  - *Drilling*: Drill; Hole Recognition; Hole Manager; Hole Machining
  - *Multi-Axis*: Rotary Offset Roughing (Pocket); Multi-Axis Roughing; Swarf; Advanced Swarf; Multi-Axis Contour; Rotary Parallel; Rotary Contour; Multi-Axis Finishing
  - *Automate*: Automated CAM
  - *Modify*: Trim; Delete Passes; Leads and Links; Replace Tool; Move Entry Positions; Feedrate
  - *Actions*: Generate; Simulate; Simulate with Machine; Post Process; Setup Sheet; Machining Time
  - *Manage*: Form Mill; Tool Library; Stock Materials Library; Machine Library; Post Library; Template Library; Setup Sheet Configurations; Task Manager; Export Defaults; Import Defaults; Reset Defaults; Debug Cad Object Parameters
  - *Inspect*: Measure; Section Analysis; Interference; Curvature Comb Analysis; Curvature Map Analysis; Draft Analysis; Isocurve Analysis; Zebra Analysis; Accessibility Analysis; Minimum Radius Analysis; Sustainability Insights
  - *Select*: Select; Window Selection; Freeform Selection; Paint Selection; Selection Bar; Selection Filters
- **Turning** tab
  - *Setup*: New Setup; Create NC Program; New Folder; New Pattern; Manual NC; Probe WCS; New Setup Group; Tool Orientation; Insert Manufacturing Data; Debug Cad Object Parameters; Create Manufacturing Model
  - *Turning*: Turning Face; Turning Profile Roughing; Turning Profile Finishing; Turning Groove Roughing; Turning Groove Finishing; Turning Profile; Turning Adaptive Roughing; Turning Groove; Turning Single Groove; Turning Thread; Turning Chamfer; Turning Part; Turning Trace
  - *Part Handling*: Subspindle Grab; Bar Pull; Subspindle Return; Tool Call
  - *Drilling*: Drill; Hole Recognition; Hole Manager; Hole Machining
  - *Modify*: Trim; Delete Passes; Feedrate
  - *Actions*: Generate; Simulate; Simulate with Machine; Post Process; Setup Sheet; Machining Time
  - *Manage*: Form Mill; Tool Library; Stock Materials Library; Machine Library; Post Library; Template Library; Setup Sheet Configurations; Task Manager; Export Defaults; Import Defaults; Reset Defaults; Debug Cad Object Parameters
- **Additive** tab
  - *Setup*: New Setup; New Setup Group; New Setup from G-Code; Create Manufacturing Model
  - *Position*: Move Components; Minimize Build Height; Automatic Orientation; Arrange; Sub-Nest Group; Place on Platform; Interference Analysis
  - *Modify*: Fill Build Volume; Duplicate; Sinterbox; Mirror; Assign Body Presets; Split Supports; Remove Components; Scale Components
  - *Supports*: Volume Support; Solid Volume Support; Surround Volume by Polyline Support; Bar Support; Solid Bar Support; Down Oriented Point Bar Support; Lattice Support; Edge with Bar Support; Polyline Support; Edge with Polyline Support; Cluster Contour with Polyline Support; Medial Axis with Polyline Support; Base Plate Support; Setter Support; Lateral Support; Manual Support; Convert Automatic Support; Delete Supports
  - *Multi-Axis*: Feature Construction
  - *Modify*: Trim; Delete Passes; Move Entry Positions; Feedrate
  - *Process Simulation*: Study; PreCheck; Solve; View Mesh; View Results
  - *Actions*: Generate; Simulate; Simulate Additive Toolpath; Post Process; Create Machine Build File; Print Statistics; Platform Statistics; Slice Analysis; 3MF Scene Export
  - *Manage*: Print Setting Library; Tool Library; Stock Materials Library; Machine Library; Post Library; Template Library; Task Manager; Export Defaults; Import Defaults; Reset Defaults
- **Results** tab
  - *Edit*: Toggle Element Edges; Toggle Min/Max Probes; Open Results Folder; Solve; Export Compensated
  - *Actions*: Export Compensated STL; Export Warped STL; Export Color 3MF
  - *Finish Results*: Finish Results
- **Inspection** tab
  - *Setup*: New Setup; Create NC Program; New Folder; New Pattern; Manual NC; Probe WCS; New Setup Group; Tool Orientation; Insert Manufacturing Data; Debug Cad Object Parameters; Create Manufacturing Model
  - *Probing*: Probe WCS; Probe Geometry; Inspect Surface; Create Inspection Plan; Part Alignment; Live Part Alignment
  - *CMM Inspection*: CMM Inspection Setup; Align CAD to Part; Manual Inspect Surface; Scan Surface
  - *Manual*: Create Manual Inspection; Record Manual Inspection
  - *Actions*: Generate; Simulate; Simulate with Machine; Post Process; Setup Sheet; Machining Time; Import Inspection Results; Live Connection; Inspection Report
  - *Manage*: Form Mill; Tool Library; Stock Materials Library; Machine Library; Post Library; Template Library; Setup Sheet Configurations; Task Manager; Export Defaults; Import Defaults; Reset Defaults; Debug Cad Object Parameters
- **Fabrication** tab
  - *Sources*: Component Sources
  - *NEST*: Create Nest Study; Generate
  - *Setup*: New Setup; Create NC Program; New Folder; New Pattern; Manual NC; Probe WCS; New Setup Group; Tool Orientation; Insert Manufacturing Data; Debug Cad Object Parameters; Create Manufacturing Model
  - *Cutting*: 2D Profile
  - *Modify*: Feedrate
  - *Actions*: Generate; Simulate; Simulate with Machine; Post Process; Setup Sheet; Machining Time
  - *Manage*: Process Material Library; Material and Packaging Presets; Automatic Naming; Form Mill; Tool Library; Stock Materials Library; Machine Library; Post Library; Template Library; Setup Sheet Configurations; Task Manager; Export Defaults; Import Defaults; Reset Defaults
- **Utilities** tab
  - *Actions*: Automatic In-Process Stock Generation; Clear In-Process Stock Cache; Generate Setup based GPU IPS
  - *Manage*: Form Mill; Tool Library; Stock Materials Library; Machine Library; Post Library; Template Library; Setup Sheet Configurations; Task Manager; Export Defaults; Import Defaults; Reset Defaults; Debug Cad Object Parameters
  - *Add-ins*: Scripts and Add-Ins...; Design and Make Marketplace; Fusion API
- **Automation** tab
  - *Add-ins*: Scripts and Add-Ins...; Design and Make Marketplace; Fusion API
  - *System Modeler*: System Modeler; System Modeler Documentation
- **Part Alignment** tab
  - *Edit Alignment*: Edit Alignment
  - *Inspect Surface*: Inspect Surface
  - *Post for Alignment*: Post For Alignment
  - *Get Results*: Import Inspection Results; Show Part Alignment Information; Show Results
  - *Post with Alignment*: Post with Alignment
  - *Exit Alignment*: Exit Part Alignment
- **Live Part Alignment** tab
  - *Edit Alignment*: Edit Alignment
  - *Inspect Surface*: Inspect Surface
  - *Post*: Post For Live Alignment
  - *Get Results*: Live Connection; Show Part Alignment Information; Show Results
  - *Exit Alignment*: Exit Live Part Alignment
- **Simulation** tab
  - *Tool*: Holder; Shaft; Flute; Hide Tool
  - *Display*: Machine; Toolpaths; Stock
  - *Information*: Issues; NC Code
  - *Inspect*: Section Analysis; Stock to Model
  - *Mode*: Simulate Faster (GPU)
  - *Exit Simulation*: Exit Simulation

##### Prepare workspace

- **SOLID** tab
  - *Create*: Create Sketch; Automated Modeling; Extrude; Revolve; Sweep; Loft; Rib; Web; Emboss; Hole; Thread; Box; Cylinder; Sphere; Torus; Coil; Pipe; Bounding Solid; Mirror; Thicken; Boundary Fill; Find Features; Fluid Volume; Joint Origin; Generate Timeline
  - *Modify*: Press Pull; Edit Face; Fillet; Chamfer; Shell; Draft; Scale; Combine; Offset Face; Replace Face; Split Face; Split Body; Silhouette Split; Move/Copy; Align; Delete; Remove; Arrange; Physical Material; Appearance; Manage Materials; Change Parameters; Compute All; Compute Unresolved; Convert; Bill of Materials
  - *Inspect*: Measure; Section Analysis; Interference; Center of Mass; Curvature Comb Analysis; Curvature Map Analysis; Draft Analysis; Environment Map Analysis; Isocurve Analysis; Zebra Analysis; Validate; Accessibility Analysis; Minimum Radius Analysis; Component Connection Analysis; Fastener Stack Analysis; Navigator; Grapher; Edit Component Connection Analysis; Display Component Colors; Edit Component Colors; Display Mesh Face Groups; Assembly Statistics; Find Similar Components; History; Change Summary
  - *Insert*: Decal; Canvas; Insert T-Spline; Insert SVG; Insert DXF; Insert Component; Insert Local; Insert Fastener; Duplicate With Joints; Insert Derive; Insert McMaster-Carr Component
- **SURFACE** tab
  - *Create*: New Component; Create Sketch; Extrude; Revolve; Sweep; Loft; Patch; Ruled; Offset; Box; Cylinder; Sphere; Torus; Coil; Pipe; Mirror; Thicken; Boundary Fill; Joint Origin
  - *Modify*: Press Pull; Edit Face; Fillet; Chamfer; Trim; Untrim; Extend; Stitch; Unstitch; Merge; Reverse Normal; Scale; Split Face; Split Body; Move/Copy; Align; Delete; Remove; Convert; Physical Material; Appearance; Manage Materials; Change Parameters; Compute All; Compute Unresolved; Bill of Materials
  - *Insert*: Decal; Canvas; Insert T-Spline; Insert SVG; Insert DXF; Insert Component; Insert Local; Insert Fastener; Duplicate With Joints; Insert Derive; Insert McMaster-Carr Component
- **Mesh** tab
  - *Modify*: Move/Copy; Delete; Physical Material; Appearance; Change Parameters; Compute All
  - *Insert*: Decal; Canvas; Insert T-Spline; Insert SVG; Insert DXF; Insert Component; Insert Local; Insert Fastener; Duplicate With Joints; Insert Derive; Insert McMaster-Carr Component
  - *Select*: Select; Window Selection; Freeform Selection; Paint Selection; Selection Filters
- **FORM** tab
  - *Create*: New Component; Create Sketch; Box; Plane; Cylinder; Sphere; Torus; Quadball; Pipe; Face; Extrude; Revolve; Sweep; Loft
  - *Modify*: Edit Form; Edit By Curve; Insert Edge; Subdivide; Insert Point; Merge Edge; Bridge; Fill Hole; Erase And Fill; Weld Vertices; UnWeld Edges; Crease; UnCrease; Bevel Edge; Slide Edge; Smooth; Cylindrify; Pull; Flatten; Straighten; Match; Interpolate; Thicken; Move/Copy; Align; Delete; Physical Material; Appearance; Manage Materials
  - *Symmetry*: Mirror - Internal; Circular - Internal; Mirror - Duplicate; Circular - Duplicate; Clear Symmetry; Isolate Symmetry
  - *Utilities*: Display Mode; Repair Body; Make Uniform; Convert; Enable Better Performance
  - *Insert*: Decal; Canvas; Insert T-Spline; Insert SVG; Insert DXF; Insert Component; Insert Local; Insert Fastener; Duplicate With Joints; Insert Derive; Insert McMaster-Carr Component
- **PLASTIC** tab
  - *Setup*: Assign Plastic Rule; Manage Plastic Rules
  - *Create*: New Component; Create Sketch; Extrude; Revolve; Sweep; Loft; Rib; Web; Emboss; Boss; Snap Fit; Lip; Rest; Hole; Thread; Box; Cylinder; Sphere; Torus; Coil; Pipe; Mirror; Thicken; Boundary Fill; Joint Origin
  - *Modify*: Press Pull; Edit Face; Fillet; Chamfer; Shell; Draft; Scale; Combine; Offset Face; Replace Face; Split Face; Split Body; Silhouette Split; Move/Copy; Align; Delete; Remove; Arrange; Physical Material; Appearance; Manage Materials; Change Parameters; Compute All; Compute Unresolved; Convert; Bill of Materials
  - *Inspect*: Measure; Section Analysis; Interference; Center of Mass; Curvature Comb Analysis; Curvature Map Analysis; Draft Analysis; Environment Map Analysis; Isocurve Analysis; Zebra Analysis; Validate; Accessibility Analysis; Minimum Radius Analysis; Design Advice; Component Connection Analysis; Fastener Stack Analysis; Navigator; Grapher; Edit Component Connection Analysis; Display Component Colors; Edit Component Colors; Display Mesh Face Groups; Assembly Statistics; Find Similar Components; History; Change Summary
  - *Insert*: Decal; Canvas; Insert T-Spline; Insert SVG; Insert DXF; Insert Component; Insert Local; Insert Fastener; Duplicate With Joints; Insert Derive; Insert McMaster-Carr Component
- **UTILITIES** tab
  - *Utility*: Manage Materials; Manage Threads Library; Compute All; Entity Tracking Debug
  - *Inspect*: Measure; Section Analysis; Interference; Center of Mass; Curvature Comb Analysis; Curvature Map Analysis; Draft Analysis; Isocurve Analysis; Zebra Analysis; Validate; Accessibility Analysis; Minimum Radius Analysis; Component Connection Analysis; Fastener Stack Analysis; Navigator; Grapher; Edit Component Connection Analysis; Display Component Colors; Edit Component Colors; Display Mesh Face Groups; Assembly Statistics; Find Similar Components; History; Change Summary
- **BASE FEATURE SOLID** tab
  - *Create*: Create Sketch; Automated Modeling; Extrude; Revolve; Sweep; Loft; Rib; Web; Emboss; Hole; Thread; Box; Cylinder; Sphere; Torus; Coil; Pipe; Bounding Solid; Mirror; Thicken; Boundary Fill; Find Features; Fluid Volume; Joint Origin; Generate Timeline
  - *Modify*: Press Pull; Edit Face; Fillet; Chamfer; Shell; Draft; Scale; Combine; Offset Face; Replace Face; Split Face; Split Body; Silhouette Split; Move/Copy; Align; Delete; Remove; Arrange; Physical Material; Appearance; Manage Materials; Change Parameters; Compute All; Compute Unresolved; Convert; Bill of Materials
  - *Insert*: Decal; Canvas; Insert T-Spline; Insert SVG; Insert DXF; Insert Component; Insert Local; Insert Fastener; Duplicate With Joints; Insert Derive; Insert McMaster-Carr Component
- **BASE FEATURE SURFACE** tab
  - *Create*: New Component; Create Sketch; Extrude; Revolve; Sweep; Loft; Patch; Ruled; Offset; Box; Cylinder; Sphere; Torus; Coil; Pipe; Mirror; Thicken; Boundary Fill; Joint Origin
  - *Modify*: Press Pull; Edit Face; Fillet; Chamfer; Trim; Untrim; Extend; Stitch; Unstitch; Merge; Reverse Normal; Scale; Split Face; Split Body; Move/Copy; Align; Delete; Remove; Convert; Physical Material; Appearance; Manage Materials; Change Parameters; Compute All; Compute Unresolved; Bill of Materials
  - *Insert*: Decal; Canvas; Insert T-Spline; Insert SVG; Insert DXF; Insert Component; Insert Local; Insert Fastener; Duplicate With Joints; Insert Derive; Insert McMaster-Carr Component
- **SKETCH** tab
  - *Insert*: Decal; Canvas; Insert T-Spline; Insert SVG; Insert DXF; Insert Component; Insert Local; Insert Fastener; Duplicate With Joints; Insert Derive; Insert McMaster-Carr Component

##### Drawing workspace

- **DRAWING** tab
  - *Create*: Base View; Base View Placeholder; Projected View; Projected View Placeholder; Auxiliary View; Simple Section View; Section View; Detail View; Break View; Breakout Section View; Crop View; Perspective View; Create Sketch
  - *Constraints*: Horizontal/Vertical; Coincident; Tangent; Equal; Parallel; Perpendicular; Fix; Concentric; Collinear; Symmetric
  - *Modify*: Offset; Rotate; Trim; Extend; Move; Copy; Delete; Refresh Properties
  - *Geometry*: Center Line; Center Mark; Center Mark Pattern; Edge Extension
  - *Dimensions*: Dimension; Auto Dimension; Tidy Up; Ordinate Dimension; Change Automation Settings; Linear Dimension; Aligned Dimension; Angular Dimension; Radius Dimension; Diameter Dimension; Jogged Radial Dimension; Arc Length Dimension; Curve Min Max Dimension; Baseline Dimension; Chain Dimension; Arrange Dimensions; Match Dimension; Flip Arrows; Dimension Break; Replace with Configured Aspect
  - *Text*: Text; Note; Leader Note; Hole and Thread Note; Bend Note; Attribute
  - *Symbols*: Surface Texture; Feature Control Frame; Datum Identifier; Welding; Taper and Slope; Edge Symbol
  - *Insert*: Insert Image; Image
  - *Tables*: Parts List; Table; Table Placeholder; Custom Table; Balloon; Bend Table; Bend Identifier; Hole Table; Configuration Table; Revision History; Revision Marker; Revision Cloud; Renumber; Align Balloons
  - *Automation*: Automation Preferences
  - *Finish Title Block*: Finish Title Block; Finish Border; Finish Sketch; Finish Sketch Symbol
  - *Export*: Export PDF; Export DWG; Export Sheet as DXF; Output Drawing Template; Export CSV; Drawing Debug
  - *Inspect*: Change Summary; Measure; History
  - *Finish Sketch*: Finish Sketch
- **ELECTRONICS** tab
  - *Create*: Layer Stack View; Copper View; Drills View
  - *Tables*: Layer Stack Table; Drills Table
- **MANAGE** tab
  - *Assign*: Assign Item Number
  - *Release*: Quick Release; Release with Change Order
  - *Process Management*: Dashboard; Details; Change Orders
  - *Task Management*: New Task; Related Tasks; Open on the Web
  - *Refresh*: Refresh
- **TITLE BLOCK** tab
  - *Create*: Line; 2-Point Rectangle; Center Radius Circle; Ellipse; 3-Point Arc; Leader; Text; Attribute; Label; Sketch Dimension
  - *Constraints*: Horizontal/Vertical; Coincident; Tangent; Equal; Parallel; Perpendicular; Fix; Concentric; Collinear; Symmetric
  - *Modify*: Offset; Rotate; Trim; Extend; Move; Copy; Delete; Refresh Properties
  - *Insert*: Insert Image; Image
  - *Finish Title Block*: Finish Title Block
- **BORDER** tab
  - *Create*: Line; 2-Point Rectangle; Center Radius Circle; Ellipse; 3-Point Arc; Leader; Text; Attribute; Label; Sketch Dimension
  - *Constraints*: Horizontal/Vertical; Coincident; Tangent; Equal; Parallel; Perpendicular; Fix; Concentric; Collinear; Symmetric
  - *Modify*: Offset; Rotate; Trim; Extend; Move; Copy; Delete; Refresh Properties
  - *Insert*: Insert Image; Image
  - *Finish Border*: Finish Border
- **SKETCH** tab
  - *Create*: Line; 2-Point Rectangle; Center Radius Circle; Ellipse; 3-Point Arc; Leader; Text; Attribute; Label; Sketch Dimension
  - *Constraints*: Horizontal/Vertical; Coincident; Tangent; Equal; Parallel; Perpendicular; Fix; Concentric; Collinear; Symmetric
  - *Modify*: Offset; Rotate; Trim; Extend; Move; Copy; Delete; Refresh Properties
  - *Insert*: Insert Image; Image
- **SKETCH SYMBOL** tab
  - *Create*: Line; 2-Point Rectangle; Center Radius Circle; Ellipse; 3-Point Arc; Leader; Text; Attribute; Label; Sketch Dimension
  - *Constraints*: Horizontal/Vertical; Coincident; Tangent; Equal; Parallel; Perpendicular; Fix; Concentric; Collinear; Symmetric
  - *Modify*: Offset; Rotate; Trim; Extend; Move; Copy; Delete; Refresh Properties
  - *Insert*: Insert Image; Image
  - *Finish Sketch Symbol*: Finish Sketch Symbol

##### Schematic Editor workspace

- **DESIGN** tab
  - *SWITCH*: Electronics Design; 2D PCB; 3D PCB
  - *VIEW*: Info; Show; Grid Settings; Display Layers; Zoom to Fit; Redraw; Zoom Window; Schematic Origins
  - *EDIT*: Copy; Paste; Delete; Add Custom 3D Model; Edit Custom 3D Model; Remove Custom 3D Model
  - *LAYERS*: Display Layers; Next Layer; Previous Layer
  - *PLACE*: Place Components; Pattern; Insert Schematic; Insert Design Block; Insert Electronic Design; Insert DXF/DWG; Insert SVG
  - *CONNECT*: Net; Net Breakout; Break Out Pins; Name; Label; Junction; Add Bus; Break Out Bus; Module; Port
  - *SIMULATE*: Simulate; Show Simulation Overlay; Analog Source Setup; Digital Source Setup; Voltage Probe; Phase Probe; Add Spice Model; Remove Spice Model
  - *REWORK*: Miter; Split; Slice; Optimize
  - *MODIFY*: Move; Rotate; Mirror; Align; Arrange; Copy Format; Change; Value; Renumber Designators; Invoke; Replace; Pin Swap; Gate Swap; Optimize
  - *SHORTCUTS*: Shortcuts
  - *SELECT*: Select; Window Selection; Polygon Selection; Cross Selection
  - *PROBLEMS*: Replace Missing Fonts; Replace Missing Fonts With Proportional; Replace Missing Fonts With Arial
- **DOCUMENT** tab
  - *SWITCH*: Electronics Design; 2D PCB; 3D PCB
  - *VIEW*: Info; Show; Grid Settings; Display Layers; Zoom to Fit; Redraw; Zoom Window; Schematic Origins
  - *Assembly Variant*: Assembly Variant
  - *IMPORT*: Import Design
  - *Output*: Bill of Materials; Print; Export
  - *DRAW*: Line; Text; Arc; Circle; Rectangle; Polygon Shape
  - *ATTRIBUTES*: Attribute; Reposition Attributes; Document Attributes
  - *RENUMBER*: Renumber Designators
  - *SELECT*: Select; Window Selection; Polygon Selection; Cross Selection
  - *PROBLEMS*: Replace Missing Fonts; Replace Missing Fonts With Proportional; Replace Missing Fonts With Arial
- **VALIDATE** tab
  - *SWITCH*: Electronics Design; 2D PCB; 3D PCB
  - *VIEW*: Info; Show; Grid Settings; Display Layers; Zoom to Fit; Redraw; Zoom Window; Schematic Origins
  - *VALIDATE*: Synchronize; ERC; Net Class
  - *SELECT*: Select; Window Selection; Polygon Selection; Cross Selection
  - *PROBLEMS*: Replace Missing Fonts; Replace Missing Fonts With Proportional; Replace Missing Fonts With Arial
- **LIBRARY** tab
  - *SWITCH*: Electronics Design; 2D PCB; 3D PCB
  - *LIBRARIES*: Open Library Manager; Update design from library; Update design from all libraries used in design; Swap Libraries; Export Libraries
- **UTILITIES** tab
  - *SWITCH*: Electronics Design; 2D PCB; 3D PCB
  - *VIEW*: Info; Show; Grid Settings; Display Layers; Zoom to Fit; Redraw; Zoom Window; Schematic Origins
  - *AUTOMATE*: Run ULP; Run Script
  - *SELECT*: Select; Window Selection; Polygon Selection; Cross Selection

##### PCB Editor workspace

- **DESIGN** tab
  - *SWITCH*: Electronics Design; Schematic; 3D PCB; Remove 3D PCB Link
  - *VIEW*: Grid Settings; Info; Show; Zoom to Fit; Redraw; Zoom Window; Show All PCB Sketches; Hide All PCB Sketches; Net Class and Signal Colors; >PCB Origins; Top Origins; Bottom Origins; <
  - *LAYERS*: Display Layers; Flip Board to Bottom Side; Single Layer View; Layer Stack; Next Layer; Previous Layer
  - *BOARD SHAPE*: Edit Board Outline Sketch; Outline Polyline; Outline Spline; Outline Arc; Outline Circle
  - *PLACE*: Place Components; Signal; Hole (NPTH); Plated Hole (PTH); Pattern; Insert 2D PCB; Insert Design Block; Insert Electronic Design; Insert DXF/DWG; Insert SVG
  - *ROUTE*: Route Manual; Route Differential Pair; Route Multiple; Via; Via Stitching; Meander
  - *QUICK ROUTE*: QuickRoute Airwire; QuickRoute Signal; QuickRoute Multiple; QuickRoute Smooth; QuickRoute Guided; Fanout; Autorouter; QuickTune
  - *COPPER POUR*: Copper Pour; Copper Pour Cutout; Copper Pour from Outline; Show all Copper Pour Fills; Auto-pour all Copper Pours; Re-fill Copper Pours; Restrict Area
  - *UNROUTE*: Unroute; Unroute All; Unroute Incomplete
  - *REWORK*: Miter; Split; Slice; Reroute; Meander; Optimize
  - *MODIFY*: Move; Rotate; Mirror; Flip; Align; Arrange; Copy Format; Change; Name; Value; Renumber Designators; Replace; Pin Swap
  - *INSPECT*: Measure
- **DOCUMENT** tab
  - *SWITCH*: Electronics Design; Schematic; 3D PCB; Remove 3D PCB Link
  - *VIEW*: Grid Settings; Info; Show; Zoom to Fit; Redraw; Zoom Window; Show All PCB Sketches; Hide All PCB Sketches; Net Class and Signal Colors; >PCB Origins; Top Origins; Bottom Origins; <
  - *LAYERS*: Display Layers; Flip Board to Bottom Side; Single Layer View; Layer Stack; Next Layer; Previous Layer
  - *ANNOTATE*: Name; Value
  - *OUTPUTS*: Print; Bill of Materials; Export
  - *DRAW*: Line; Arc; Circle; Text; Rectangle; Polygon Shape; Mark Local Origin; Dimension
- **Rules** tab
  - *SWITCH*: Electronics Design; Schematic; 3D PCB; Remove 3D PCB Link
  - *VIEW*: Grid Settings; Info; Show; Zoom to Fit; Redraw; Zoom Window; Show All PCB Sketches; Hide All PCB Sketches; Net Class and Signal Colors; >PCB Origins; Top Origins; Bottom Origins; <
  - *RULES*: Design Rules; Check Design Rules
  - *PREFERENCES*: Design Preferences; Layer Stack; Net Class
  - *SELECT*: Select; Window Selection; Polygon Selection; Cross Selection
  - *PROBLEMS*: Replace Missing Fonts; Replace Missing Fonts With Proportional; Replace Missing Fonts With Arial
- **Manufacturing** tab
  - *SWITCH*: Electronics Design; Schematic; 3D PCB; Remove 3D PCB Link
  - *VIEW*: Grid Settings; Info; Show; Zoom to Fit; Redraw; Zoom Window; Show All PCB Sketches; Hide All PCB Sketches; Net Class and Signal Colors; >PCB Origins; Top Origins; Bottom Origins; <
  - *Manufacturing*: CAM Preview; CAM Processor; Export Gerber, NC Drill, Assembly and Drawing Outputs; Export ODB++ Output
  - *OUTPUTS*: IPC-D-356 Netlist; PickAndPlace
  - *SELECT*: Select; Window Selection; Polygon Selection; Cross Selection
- **SIMULATION** tab
  - *SWITCH*: Electronics Design; Schematic; 3D PCB; Remove 3D PCB Link
  - *VIEW*: Grid Settings; Info; Show; Zoom to Fit; Redraw; Zoom Window; Show All PCB Sketches; Hide All PCB Sketches; Net Class and Signal Colors; >PCB Origins; Top Origins; Bottom Origins; <
  - *Ansys*: Export PCB Data for Ansys
  - *Analyze Signal*: Analyze Signal
  - *SELECT*: Select; Window Selection; Polygon Selection; Cross Selection
- **LIBRARY** tab
  - *SWITCH*: Electronics Design; Schematic; 3D PCB; Remove 3D PCB Link
  - *LIBRARIES*: Open Library Manager; Update design from library; Update design from all libraries used in design; Swap Libraries
- **UTILITIES** tab
  - *SWITCH*: Electronics Design; Schematic; 3D PCB; Remove 3D PCB Link
  - *VIEW*: Grid Settings; Info; Show; Zoom to Fit; Redraw; Zoom Window; Show All PCB Sketches; Hide All PCB Sketches; Net Class and Signal Colors; >PCB Origins; Top Origins; Bottom Origins; <

##### Electronics Library workspace

- **CREATE** tab
  - *CREATE*: New Component; New Symbol; New Footprint; New Package; Component Generator
  - *IMPORT*: Import Library; Import Components; Import Symbols; Import Footprints
  - *OPEN*: Open Library Manager
  - *LAYERS*: Display Layers; Next Layer; Previous Layer
- **DOCUMENT** tab
  - *CREATE*: New Component; New Symbol; New Footprint; New Package; Component Generator
  - *IMPORT*: Import Library; Import Components; Import Symbols; Import Footprints
  - *OPEN*: Open Library Manager
  - *OUTPUTS*: Print; Export
  - *LAYERS*: Display Layers; Next Layer; Previous Layer
- **MANAGE** tab
  - *CREATE*: New Component; New Symbol; New Footprint; New Package; Component Generator
  - *IMPORT*: Import Library; Import Components; Import Symbols; Import Footprints
  - *OPEN*: Open Library Manager
  - *LIBRARY.IO*: Push changes to managed library on library.io; Pull changes from managed library on library.io; Link to managed library on library.io; Unlink from managed library on library.io
  - *PACKAGE*: Import Packages into Fusion; Remove All Packages
  - *LAYERS*: Display Layers; Next Layer; Previous Layer
- **UTILITIES** tab
  - *CREATE*: New Component; New Symbol; New Footprint; New Package; Component Generator
  - *IMPORT*: Import Library; Import Components; Import Symbols; Import Footprints
  - *OPEN*: Open Library Manager
  - *LAYERS*: Display Layers; Next Layer; Previous Layer

##### 3D PCB workspace

- **SKETCH** tab
  - *CREATE*: Line; Conic Curve; Point; Text; Mirror; Circular Pattern; Rectangular Pattern; Sketch Dimension

## 19. Extensions and Licensing Dependencies

### 19.1 Current model (as of the research date)

Fusion is a subscription. Extensions add capability on top of a subscription; some capabilities can instead be bought per use with tokens. Sources: Autodesk extension pages, dated by access on 2026-12-12.

| Extension | What it adds | Dependencies and access | Implication for Construct |
|---|---|---|---|
| **Design** [XDES] | Configuration Rules, Plastic Rules, Boss, Snap Fit, draft/fillet on Web and Rib, Presets, Geometric Pattern, Organic mesh conversion, Volumetric Lattice, Design Advice, Find Similar Components, PMI authoring, Generate Timeline (tech preview). Help pages also mark Lip, Rest and Join by Bend | subscription, or bundles [ACCESS] | mostly convenience features; lattices and organic conversion are research-grade |
| **Manufacturing** [XMFG] | advanced 3-axis (Hole Recognition, Steep and Shallow, Corner, Deburr, 3+2 Clearing), all 4/5-axis, toolpath modification, probing, inspection, part alignment, live connection, MPBF/eBeam/DED, additive process simulation, advanced arrange and nesting, fabrication tools, PMI. Replaced the older Machining, Additive Build, and Nesting & Fabrication extensions | subscription; included in "Fusion for Manufacturing" | where CAM becomes expensive: a later-stage target |
| **Simulation** [XSIM] | modal, electronics cooling, thermal, thermal stress, injection molding, buckling, nonlinear, quasi-static, dynamic event, shape optimisation, **generative design**. Replaced the Generative Design Extension | subscription or tokens per result; included in "Fusion for Design" | everything but linear static is paid in Fusion |
| **Signal Integrity** [XSI] [SI] | impedance and delay analysis with PCB overlay | **no longer sold to new buyers** | legacy |
| **Fusion Manage** [MANAGE] | PLM: items, change, release, workflows | separate product, admin enablement; included in "Fusion for Design" | build light versioning first |
| **Generative Design** | now inside Simulation Extension | — | — |

### 19.2 Offerings that bundle extensions [ACCESS]

- **Fusion for Manufacturing:** includes the Manufacturing Extension.
- **Fusion for Design:** includes Design Extension, Simulation Extension and Fusion Manage.
- Extensions offer 14-day trials and daily access through Flex tokens.

### 19.3 Reported changes on 2027-01-28 (second-hand, unverified at primary level)

Autodesk's support article on the change could not be fetched (HTTP 403). The details below come from a search-engine extract of it [PLAN1] and a third-party guide that cites Autodesk's blog of 2026-11-19 and support article of 2026-11-20 [PLAN2].

| New plan | Reported price (USD / year) | Reported contents |
|---|---|---|
| Starter | free | renamed Personal Use, same capabilities, non-commercial |
| Standard | 680 | core CAD, CAM, PCB; **without** 3+2 and turn-mill |
| Professional | 1,150 | adds design automation, 3+2, turn-mill, nesting, engineering BOMs, team administration |
| Enterprise | 2,250 | adds 5-axis, advanced inspection, generative design, simulation, PDM, workflow automation, BOM management, Fusion Manage capabilities |
| Contributor | 250 | limited role |

Also reported: extensions stop being sold separately (Design Extension owners move to Professional; Manufacturing and Simulation owners to Enterprise); pay-per-result simulation ends; an annual purchase or renewal before 2027-01-28 keeps a discounted price for two years. The sources disagree on the details of that offer. **Do not rely on any of this without checking Autodesk's page in a browser.**

### 19.4 Personal Use (free) limits

Verified from Autodesk's help: the reduced import/export set in §16, no `File > Export` DXF [FORMATS], no web client. From search extracts and third-party sources only: non-commercial use, under US$1,000 per year of related revenue, a limit of 10 editable documents, restricted CAM, electronics and drawing features, no extensions, no simulation **(unverified; one source also claims restricted tool changes and rapids, which should be checked before repeating)**. The renewal term is reported inconsistently.

### 19.5 Tokens

| Item | Cost | Source |
|---|---|---|
| Linear static stress | free with subscription | [TOKSIM] |
| "Basic" studies (modal, thermal, thermal stress, shape optimisation) | 3 tokens | [TOKSIM] |
| "Advanced" studies (nonlinear static, event, injection molding, buckling, electronics cooling) | 6 tokens | [TOKSIM] |
| Generative design | 11 tokens per study | [TOKGEN] |
| Design or Manufacturing Extension for 24 hours | tokens | [TOKENS] |
| Autodesk Assistant | monthly included Flex tokens (beta since 2026-09-30): commercial and startup 20, trial, education and personal 10; 1 token = 120 assists | [TOKAI] |
| AI visualisation | 20 per month commercial, then 1 token = 10 images | [TOKAI] |

The bare-token price was reported as US$3.00 by the third-party guide [PLAN2].

### 19.6 Current prices (third-party, for orientation only) [PLAN2]

Fusion US$85/month, $680/year, $2,040/3 years; Fusion for Manufacturing $2,040/year; Fusion for Design $2,190/year; Manufacturing or Simulation Extension $185/month or $1,465/year; Design Extension $75/month or $595/year; Fusion Manage $1,115/year; startup programme $150 per user for 3 years; education free.

### 19.7 Native versus external

| Native | External service or application | Third-party add-in |
|---|---|---|
| everything in the workspaces, ngspice (bundled) | slicers (mesh hand-off), Ansys hand-off, McMaster-Carr, TraceParts, manufacturer part search, HP SmartStream (add-in), Sandvik integration (API object), library.io | Marketplace apps, custom post processors, community scripts |

## 20. Underlying Technical Concepts

This section is general engineering background written by the author, to orient implementation. It is not a description of Fusion's internals, which Autodesk does not publish.

### 20.1 What is known about Fusion's kernel

The install directory contains libraries named like `ASMKERN232.dll`, and Fusion reads and writes `SMT`/`SMB` files [INST] [FORMATS]. These names match **Autodesk ShapeManager (ASM)**, the kernel Autodesk forked from ACIS 7.0 around 2001 [ASMW]. That Fusion's modelling uses ASM is therefore a well-supported inference, not an Autodesk statement read during this research.

### 20.2 Representations

| Representation | Strength | Weakness | Construct use |
|---|---|---|---|
| **B-rep** (topology + analytic/NURBS geometry) | exact, editable, manufacturing-grade | hard booleans, blends, tolerances | the primary model |
| **CSG** (tree of primitives and booleans) | simple, robust history | weak for edge-based operations | the feature tree is CSG-like; evaluation is B-rep |
| **NURBS** curves and surfaces | exact conics and freeform | parameterisation and trimming complexity | required for STEP and surfaces |
| **Mesh** | simple, fast to display and print | approximate | display, printing, scans, FEA input |
| **SubD / T-Spline** | intuitive sculpting | conversion to NURBS, extraordinary points | stage 6 |
| **Implicit / voxel** | lattices, organic unions, robust offsets | resolution, exactness | stage 7; also useful for CAM stock |

### 20.3 B-rep topology

Typical hierarchy: body → lump → shell → face → loop → coedge → edge → vertex. A face is a surface plus trimming loops; a coedge carries the edge's use and its 2D curve on that face. Invariants to test continuously: Euler–Poincaré consistency, manifoldness, closed oriented shells, edge curves lying on both faces within tolerance. In Rust, use arenas with typed generational indices (`slotmap`) instead of reference-counted graphs.

### 20.4 Robustness and tolerances

- Choose a model tolerance and store **local** tolerances on edges and vertices for imported data.
- Use exact or adaptive predicates for orientation and incircle tests (`robust`, `geometry-predicates`).
- Degeneracies (coincident faces, tangent surfaces, tiny slivers) are the normal case in CAD, not the exception.
- **Surface–surface intersection** is the core hard problem: analytic pairs have closed forms; general pairs need subdivision for seeds, marching, singularity and tangency handling, and curve fitting.
- **Booleans** pipeline: intersect → split faces → classify inside/outside/on → sew → merge → validate.
- **Fillets** are rolling-ball surfaces with trimming and corner patches; **offsets and shells** must handle self-intersection and face removal.

### 20.5 Tessellation and analysis meshing

Display tessellation needs chord, angle and length control with **watertight** results along shared edges, incremental per face, and multiple levels of detail. Analysis meshing (tetrahedra with quality guarantees) is a different algorithm and a different library.

### 20.6 Persistent identity (topological naming)

A feature that stores "edge 7" breaks when an earlier edit changes the edge count. Techniques:
1. **History-based naming:** every operation reports how input entities map to outputs (preserved, modified, generated, deleted); names are built from the producing feature and its source entities.
2. **Geometric and neighbourhood matching** as a fallback (area, normal, centroid, adjacent faces).
3. **Explicit repair UI** when resolution is ambiguous.

Prior art: OpenCASCADE's OCAF naming with reference keys [OCAF]; FreeCAD 1.0 merged a community element-mapping algorithm that reduces, but does not eliminate, the problem [FCTNP]. A kernel without operation history reporting cannot support robust parametrics: **require it of any kernel you adopt.**

### 20.7 Feature history and recompute

Model the document as a DAG: parameters → sketches → features → bodies → assemblies → downstream (drawings, CAM, simulation). Store feature *inputs*; cache outputs keyed by input hashes; recompute only dirty nodes; make recompute deterministic (stable iteration order, no wall-clock or random seeds); record per-node health.

### 20.8 Sketch constraint solving

Variables are point coordinates and curve parameters; constraints are residual equations. Numerics: damped Newton or Levenberg–Marquardt with sparse Jacobians; graph decomposition to solve independent clusters; rank analysis (QR/SVD) for degrees of freedom and redundant or conflicting constraints; during dragging, minimise movement from the previous solution to avoid flips. The last two items are what separate a usable solver from a demonstration.

### 20.9 Expressions and units

A small typed expression language with dimensional analysis (length, angle, mass, dimensionless), dependency tracking and cycle detection. Store the expression text and the evaluated SI value.

### 20.10 Assemblies, transforms, coordinate systems

Occurrence tree with rigid transforms (use `f64`; keep quaternions normalised); joints as constraints in SE(3); right-handed coordinates; configurable up axis; large-assembly support through instancing, bounding-volume hierarchies and lazy loading.

### 20.11 Undo/redo and serialisation

Command pattern over an operation log, with snapshots at intervals; transactions group multi-step commands. Version the schema from the first release and keep a test corpus of old files.

### 20.12 Visualisation

Scene graph separate from the model; instanced rendering; ID-buffer picking for faces and edges; anti-aliased line rendering with depth bias; section capping; image-based PBR lighting; shadow mapping; order-independent transparency.

### 20.13 Performance

Parallelise independent features and per-face tessellation with `rayon`; make the kernel thread-safe by construction; profile booleans and tessellation first; set budgets (for example interactive rotation of large assemblies at 60 fps) and measure them in CI.

## 21. Rust Ecosystem and Technology Research

Versions, licences and dates were read on 2026-12-12 from crates.io [CRATES]; stars and push dates from GitHub [GH]. **None of these libraries was built or tested.** Maturity ratings are estimates from age, activity and authorship.

Legend: **Pure** = written in Rust. **Bind** = Rust bindings to a library in another language.

### 21.1 B-rep kernels

| Kernel | Type | Licence | Version (date) | Signals | Assessment (estimate) |
|---|---|---|---|---|---|
| **OpenCASCADE** via `opencascade` / `opencascade-sys` | Bind (C++) | OCCT: LGPL-2.1 with exception [OCCT]; crate LGPL-2.1 | 0.3.0 (2026-08-24); `occt-sys` 7.8.1 | OCCT active and long-lived (3,279 stars on its repository); bindings cover only part of the API | **Most capable open option.** You will extend the bindings yourself |
| `cadrum` | Bind (statically linked OCCT) | MIT (crate); OCCT terms still apply | 0.9.3 (2026-12-04) | first release March 2026, 78 stars | Convenient; young |
| **SMLib** (NVIDIA USD BRep) | C++/Python, no Rust bindings found | Apache-2.0 [USDBREP] | 1.0.2 (2026-11-19) | public since 2026-10-08; 2,200 stars; booleans, fillets, sweeps, offsets, healing, tessellation; commercial heritage (Solid Modeling Solutions) | **Evaluate seriously.** Permissive; needs a `cxx` binding layer; IGES/STEP coverage must be checked |
| `truck` (`truck-modeling`, `truck-shapeops`, `truck-stepio`) | Pure | Apache-2.0 | 0.6.0 / 0.4.0 / 0.3.0 (2024-09-20) | since 2020; 1,722 stars; repository pushed 2026-12-08; crates not released since 2024; mostly one author | Good architecture reference; incomplete (no mature blends) |
| `monstertruck` | Pure | Apache-2.0 | 0.4.3 (2026-11-23) | fork of truck; 44 stars | Watch |
| `brepkit` | Pure (+WASM) | **AGPL-3.0-only or commercial** | 4.12.9 (2026-12-11) | first crate August 2026, hundreds of releases; very broad claimed scope; mainly one author plus automation | AGPL blocks use unless Construct is AGPL or licensed; claims unverified |
| `ogeom` | Pure | LGPL-2.1 (declared a derivative work of OCCT) | 0.24.3 (2026-12-11) | first release September 2026; 10 stars; publishes a capability matrix including STEP/IGES, fillets, hidden-line removal and history-stable identity | Very promising scope, very young; verify with your own tests |
| `vcad` | Pure (+WASM) | Apache-2.0 repo | (kernel crates 2026) | 467 stars, since January 2026 | Watch |
| `fj` (Fornjot) | Pure | 0BSD | 0.49.0 (2024-03-21) | **project shut down; repository archived** | Do not use |

### 21.2 Geometry, meshes and predicates

| Need | Candidates (licence) | Notes |
|---|---|---|
| NURBS | `curvo` 0.3.3 (MIT), `truck-geometry` 0.5.0 (Apache-2.0) | Pure |
| Mesh booleans | `manifold3d` 0.5.1 (Apache-2.0, **Bind**), `manifold-rust` 0.19.8 (Apache-2.0, Pure port, young), `boolmesh` 0.2.3 (MPL-2.0, Pure), `csgrs` 0.20.1 (MIT, Pure, BSP) | Manifold is the proven algorithm |
| 2D booleans and offsets | `i_overlay` 9.3.0 (Pure), `clipper2` 0.6.1 (Bind) | For sketches, CAM, slicing |
| Triangulation | `spade` 2.15.1, `earcutr` 0.5.0, `lyon` 1.0.19 | |
| Predicates | `robust` 1.2.0, `geometry-predicates` 0.3.0 | |
| Spatial indexes | `parry3d` 0.31.1, `bvh` 0.13.0, `rstar` 0.14.0, `kiddo` 6.3.2 | |
| Mesh processing | `baby_shark` 0.3.12, `tri-mesh` 0.6.1, `meshopt` 0.7.0 (Bind) | |
| 2D geometry | `geo` 0.34.0 | |

### 21.3 Constraint solvers, math, expressions

| Need | Candidates (licence) | Notes |
|---|---|---|
| Sketch solver | `ezpz` 0.2.29 (MIT, Pure, from Zoo/KittyCAD); `brepkit-sketch` (AGPL); `slvs` 0.6.0 (**GPL-3.0**, Bind to SolveSpace, 2023) | `ezpz` is the permissive starting point; expect to write your own or contribute |
| Linear algebra | `nalgebra` 0.35.0, `glam` 0.34.3, `faer` 0.24.4, `nalgebra-sparse` 0.12.0, `sprs` 0.11.6 | Pure |
| Optimisation | `argmin` 0.11.0 | |
| Units | `uom` 0.38.0, or own small quantity type | |
| Expressions | own parser (recommended); `evalexpr` 14.0.0 is **AGPL-3.0**; `fasteval` (2020) and `meval` (2018) are stale | |

### 21.4 Rendering and GUI

| Layer | Candidates (licence, version) | Assessment |
|---|---|---|
| GPU | `wgpu` 31.0.1 (MIT/Apache, Pure; 18,802 stars), `ash` 0.38.0, `glow` 0.18.0, `vulkano` 0.35.2 | **`wgpu`** |
| Engines | `bevy_render` 0.20.1, `three-d` 0.19.0, `rend3` 0.3.0 (dormant since 2022), `vello` 0.12.1 (2D) | Write a CAD-specific renderer on `wgpu`; engines optimise for games |
| Ray tracing | `embree4-rs` 0.0.17 (Bind), `oidn` 2.5.1 (Bind) | optional |
| GUI | `egui`/`eframe` 0.38.0 (MIT/Apache; 32,799 stars), `iced` 0.14.0 (MIT), `slint` 1.19.1 (GPL-3.0, royalty-free or commercial), `gpui` 0.3.0 (Apache-2.0), `xilem` 0.5.0 (early), `dioxus` 0.7.10, `tauri` 2.13.1 (web UI), `cxx-qt` 0.10.0 (Bind to Qt) | **`egui`** for speed with `egui_dock` 0.23.0; reassess for text-heavy panels, IME and accessibility. Fusion itself uses Qt [REL] |
| Windowing and OS | `winit` 0.30.13, `rfd` 0.18.0, `muda` 0.22.2, `accesskit` 0.25.2 | |

### 21.5 Simulation, physics, electronics

| Need | Options |
|---|---|
| Rigid bodies / collision | `rapier3d` 0.36.1, `parry3d` 0.31.1 (Pure). Game physics is not engineering dynamics |
| FEM | `fenris` 0.0.33 (experimental, 2023); CalculiX (GPL-2 or later, external) [CCX]; MFEM (BSD-3), deal.II, Elmer, SU2 (check each licence) [GH] |
| Meshing | Gmsh (GPL-2+ with exception) [GMSH], TetGen (AGPL-3) [TETGEN], Netgen (LGPL-2.1), mmg (LGPL-3), fTetWild (MPL-2.0) [GH] |
| Circuit simulation | ngspice (modified BSD) [NGSPICE] |
| CAM prior art | OpenCAMLib (LGPL-2.1) [GH] |

### 21.6 File formats

| Format | Crates (licence, date) | Notes |
|---|---|---|
| STEP | `step-io` 0.4.0 (MIT/Apache, 2026-11), `ruststep` 0.4.0 (Apache-2.0, 2024), `step-p21` 0.1.1 (Apache-2.0), `truck-stepio` | Parsing Part 21 is easy; mapping AP214/AP242 to a robust B-rep is hard |
| Native and multi-format | `cadmpeg` 0.7.5 (Apache-2.0): STEP, IGES, 3DM, FreeCAD, USD, `.f3d` and other proprietary decoders, first released July 2026; states it forbids vendor SDKs and decompiled binaries | Promising, young; **legal review before shipping proprietary decoders** |
| DXF/DWG | `dxf` 0.6.2 (MIT, DXF), `acadrust` 0.6.9 (MPL-2.0; its repository describes DXF **and DWG**), LibreDWG (**GPL-3**) | verify DWG claims with real files |
| Mesh and scene | `stl_io` 0.11.1, `tobj` 4.0.5, `threemf` 0.8.1, `lib3mf` 0.1.7 (MIT), `gltf` 1.4.1, `openusd` 0.9.0 (MIT, Pure), `fbxcel-dom` 0.0.10 (2023), `ply-rs` 0.1.3 (2020) | |
| IGES | no dedicated mature crate found; `cadmpeg-codec-iges`, `brepkit-io` (AGPL), OCCT | |
| Electronics | `gerber_parser` 0.5.0, `gerber-types` 0.7.0 | |
| CAM and drawing | `gcode` 0.7.0, `svg` 0.18.0, `usvg` 0.51.0, `pdf-writer` 0.15.0, `printpdf` 0.13.1, `krilla` 0.8.2 | |

### 21.7 Serialisation, storage, plugins, packaging

| Need | Options | Notes |
|---|---|---|
| Serialisation | `serde` 1.0.230, `postcard` 1.2.0, `rkyv` 0.8.18, `prost` 0.14.6 | **Do not use `bincode`**: RustSec lists it as unmaintained [BINCODE] |
| Storage | `zip` 9.9.0, `quick-xml` 0.42.0, `rusqlite` 0.44.0, `redb` 5.0.1 | |
| Collaboration | `automerge` 0.12.0, `yrs` 0.28.2, `loro` 1.20.0 | |
| Parallelism and incremental computation | `rayon` 1.12.0, `salsa` 0.28.7 (describes itself as experimental), `petgraph` 0.8.3 | |
| Plugins and scripting | `wasmtime` 51.0.1, `extism` 1.42.0, `pyo3` 0.30.1, `rhai` 1.27.0, `mlua` 0.12.3, `boa_engine` 0.22.0, `deno_core` 0.414.0, `libloading` 0.9.1, `abi_stable` 0.11.3 (2023) | |
| Agents | `rmcp` 3.13.0 (MCP SDK) | |
| Testing | `proptest` 1.12.0, `insta` 1.49.0, `criterion` 0.8.2 | |
| Errors and logging | `thiserror` 2.0.21, `anyhow`, `tracing` | |
| Packaging | `cargo-dist` 0.34.0, `cargo-packager` 0.11.8, `velopack` 1.2.161 | installers, signing, updates |

### 21.8 Licensing summary for the decision

| If Construct is… | You may use | Avoid linking |
|---|---|---|
| MIT/Apache | permissive crates, SMLib; OCCT and other LGPL libraries with LGPL obligations (dynamic linking or relinkable objects) | GPL, AGPL (run GPL tools as separate programs only after legal review) |
| GPL-3.0 | the above plus GPL libraries (Gmsh, CalculiX, SolveSpace, LibreDWG) | AGPL obligations differ; check |
| AGPL-3.0 | nearly everything listed, including brepkit and TetGen | — |

This table is a simplification, not legal advice.

## 22. MCP Capabilities and Documentation

Servers found in this environment's configuration and tool list: the Fusion desktop server (running locally), REA, Patch, GitHub and several unrelated general servers. Only CAD- or engineering-relevant ones are documented. **No tool that modifies a model was called.**

| Server | Identity | Needs | Inspect geometry | Create/modify CAD | Automate | Relevance |
|---|---|---|---|---|---|---|
| Fusion desktop MCP | "MCP Server Adapter" 1.0.0, protocol 2025-06-18, `http://127.0.0.1:27182/mcp` | Fusion running, enabled in Preferences | yes, through read tools and read-only scripts | yes, **only through scripts** | yes | high |
| Fusion Data MCP | Autodesk-hosted | Autodesk sign-in | product data, not live geometry | data only as documented | partly | medium (not configured here) |
| REA | `rea` 7.0.0 | local process | **no CAD geometry** | no | n/a | not for this project |
| Patch | patch.gg | Patch account, credits | Blender scenes in the cloud | mesh modelling in Blender via Python | yes | renders and mesh experiments only |

### 22.1 Fusion desktop MCP [MCPD] [MCPL] [MCPO]

- **Transport and security:** local HTTP, local connections only, no authentication; desktop app only; tool set described by Autodesk as dynamic.
- **Capabilities:** tools and resources. 62 resources: `resource://mcp.electronics_entity_types` plus one schema per electronics entity (`resource://mcp.electronics_schema_<class>`, for example `board`, `bus`, `air_wire`, `via`, `wire`).
- **Limitations:** no dedicated geometry-creation tool (everything goes through the Fusion API in a script); an open command dialog or a modal popup can block non-read-only scripts; script output is capped (1 MiB documented in the tool description); long scripts may hang the session.
- **Change over time:** compared with a snapshot taken in October 2026 on this machine, the live server adds purchase, image editing, presentation generation, image preview, a licensing query, a read-only script flag, TypeScript and more electronics entities.

Highlights of the four tools:

| Tool | Operations |
|---|---|
| `fusion_mcp_read` | API documentation search; screenshot (size, view direction, transparency); document search, open list and recent; projects; inputs of the active command; licensing |
| `fusion_mcp_execute` | run a Python or TypeScript script (optionally read-only); open, close and save documents; open a purchase page (needs user confirmation); AI image edit; generate a PowerPoint and its schema; preview an image |
| `fusion_mcp_update` | undo, redo |
| `fusion_mcp_electronics_read` | query 61 electronics entity types with fields, filters and pagination; needs an active electronics document |

#### Full input schemas as served on 2026-12-12

#### `fusion_mcp_electronics_read`

Read Fusion Electronics design data (schematic, board, library). Requires an active Electronics document. === ENTITY TYPES === Pass one of these as "entity_type". Omit "object" for all rows and columns. electronics.AirWire - An unrouted connection between two separately connected parts of a signal. electronics.Board - The PCB board design for a product. electronics.Bus - A multi-bit bus on a schematic sheet. electronics.BusDefinition - Logical bus identity shared by bus wires within a schematic or module scope. electronics.Circle - A circle on a schematic sheet, board, library symbol, or packa…

| Input | Type | Required | Allowed values |
|---|---|---|---|
| `entity_type` | string | yes | electronics.PlacedAttribute, electronics.Bus, electronics.BusDefinition, electronics.Circle, electronics.Contact, electronics.Element, electronics.Frame, electronics.Gate, electronics.Hole, electronic |
| `object` | object | no |  |
| `object.fields` | array | no |  |
| `object.filters` | array | no |  |
| `object.pagination` | object | no |  |

No output schema declared; results come back as MCP content blocks.

#### `fusion_mcp_execute`

Execute operations in the active Fusion model. This tool provides the Execute operation, supporting execution with a dispatcher pattern that routes to specific execution handlers. === FEATURE TYPES === purchase: - Opens the in-app Purchase Manager for buying, pricing, subscriptions, trials, renewals, extensions, Flex tokens, or billing - Invoke when the user asks to buy, subscribe, renew, upgrade, add seats, purchase extensions, or buy Flex tokens, or asks how to purchase with a licensing or checkout angle - Do not invoke for general product how-to unless the user ties it to purchase or licens…

| Input | Type | Required | Allowed values |
|---|---|---|---|
| `featureType` | string | yes | script, document, purchase, editImage, generatePowerpoint, powerpointSchema, previewImage |
| `object` | object | yes |  |
| `object.action` | string | no | preview, external, download |
| `object.extensionName` | string | no |  |
| `object.fileId` | string | no |  |
| `object.file_name` | string | no |  |
| `object.image_url` | any | no |  |
| `object.language` | string | no | python, typescript |
| `object.operation` | string | no | open, close, save |
| `object.prompt` | string | no |  |
| `object.purchaseInterest` | string | no | extension, fusion_subscription, flex |
| `object.readOnly` | boolean | no |  |
| `object.s3_url` | any | no |  |
| `object.script` | string | no |  |
| `object.slides_json` | string | no |  |
| `object.title` | string | no |  |
| `object.userConfirmedCloseWithoutSave` | boolean | no |  |
| `object.userConfirmedOpenPurchaseManager` | boolean | no |  |
| `object.userConfirmedSaveAndClose` | boolean | no |  |
| `object.userMessageSummary` | string | no |  |

No output schema declared; results come back as MCP content blocks.

#### `fusion_mcp_read`

Read geometric properties and data from the active Fusion model. This tool provides the Read operation in the MCP CRUD framework with query types supporting comprehensive read-only access to API documentation, documents, projects, licensing, and screenshots. === ENTITLEMENT / LICENSING QUERY === licensing: - Returns the signed-in user's Fusion license and entitlement status - No parameters required - Example: {"queryType": "licensing"} - Returns: {success:true, queryType:"licensing", licenseTypeSummary, summary, services, activeExtensions, purchasableExtensions, flexTokens} - flexTokens: Flex …

| Input | Type | Required | Allowed values |
|---|---|---|---|
| `antiAliasing` | boolean | no |  |
| `apiCategory` | string | no | class, member, description, all |
| `direction` | string | no | current, front, back, bottom, top, left, right, iso-bottom-left, iso-bottom-right, iso-top-left, iso-top-right |
| `filter` | string | no |  |
| `height` | number | no |  |
| `name` | string | no |  |
| `operation` | string | no | search, open, recent |
| `project` | string | no |  |
| `queryType` | string | yes | apiDocumentation, licensing, screenshot, document, projects, activeCommand |
| `searchPattern` | string | no |  |
| `transparentBackground` | boolean | no |  |
| `width` | number | no |  |

No output schema declared; results come back as MCP content blocks.

#### `fusion_mcp_update`

Update the active Fusion model. This tool provides undo and redo operations. === FEATURE TYPES === undo: Undoes the most recent operation in the active document Required parameters: - featureType: "undo" Returns: {"success": true, "message": "Undo completed successfully", "canUndo": true, "canRedo": true} Error cases: - Nothing to undo: {"success": false, "error": "Nothing to undo", "canUndo": false, "canRedo": false} - Interactive mode: {"success": false, "error": "Cannot undo during interactive operation..."} Notes: - Undoes the last committed transaction (e.g., create feature, delete, edit)…

| Input | Type | Required | Allowed values |
|---|---|---|---|
| `featureType` | string | yes | undo, redo |

No output schema declared; results come back as MCP content blocks.

### 22.2 Fusion Data MCP [MCPC]

Autodesk-hosted server for Fusion's cloud data (hubs, projects, folders, items, BOM and the Manufacturing Data Model), requiring authentication against Autodesk's platform. It is **not configured in this environment**; its tool list was not inspected, so individual tool names and parameters are **unverified**.

### 22.3 REA (reverse engineering) [REAL]

- Identity `rea` 7.0.0 (npm package `rea-agents`, MIT). It was started over stdio only to list its tools; no analysis tool was called.
- Protocol 2025-06-18; capabilities: completions, prompts, resources, tools; **274 tools**, none with a declared output schema in the listing, 9 annotated read-only.
- Scope: native binaries (through Ghidra, Hopper or Rizin), managed .NET, Android, Electron/JavaScript and browser pages, firmware, packet captures, debuggers (GDB, Rizin, Frida), evidence bundles and disposable build environments. Name families include `inspect_*` (91 tools), `list_*`, `compare_*`, `trace_*`, `procedure_*`, `start_*`.
- **CAD capability: none.** It cannot create or inspect CAD geometry.
- **Do not use it on Fusion or other proprietary CAD software** for this project: it conflicts with clean-room development and with Autodesk's terms (§3.4). Legitimate later uses would be debugging Construct's own binaries.

### 22.4 Patch cloud Blender

The Patch MCP server configured here includes cloud Blender session tools (start and stop sessions, run Python, inspect and view the scene, save, render, checkpoints, file transfer). They were not called during this research. Blender is a mesh modeller: useful for render experiments and mesh test data, **not** a B-rep CAD reference. Starting sessions spends the account owner's credits.

### 22.5 Other MCP servers

GitHub (repository operations), file and terminal servers, and general productivity servers are present. None offers CAD or engineering geometry capabilities.

### 22.6 Using MCP in Construct development (recommendation)

- Use the Fusion desktop MCP only for **read-only documentation lookups** during design, and weigh §3.4 before using Fusion's outputs as test oracles.
- Ship Construct's own MCP server early (§17.10). Lessons from Fusion's: provide typed geometry tools rather than only "run this script", declare output schemas, mark read-only tools, require confirmation for destructive actions, and make each agent action one undo step.

## 23. Fusion Feature-to-Construct Implementation Matrix

The full comparison table. The category is the subheading above each table; IDs match the index in §4.1. **Complexity** (Low, Medium, High, Very high, Research), **Priority** (Critical foundation, Essential, Important, Advanced, Optional) and **Stage** (§25) are engineering **estimates** for Construct, not measurements. Dependencies were checked automatically: every ID exists and no feature depends on a later stage.

### Matrix: Foundation (kernel, document, viewport)

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| FND-01 | B-Rep topology and geometry core | Faces, edges, vertices, shells, lumps over analytic and NURBS geometry | create, query, traverse, validate | none | Built-in | Read | Research | Critical | 1 | [UI] [API] |
| FND-02 | Boolean operations | Join, cut, intersect of solid and surface bodies | union, subtract, intersect, split | FND-01 | Built-in | Yes | Research | Critical | 1 | [COMBINE] [TBREP] |
| FND-03 | Tolerant modeling and healing | Stitch gaps, repair imported geometry | stitch, unstitch, heal | FND-01 | Built-in | Partial | Research | Critical | 1 | [STITCH] |
| FND-04 | Tessellation for display and export | Surface/normal deviation, edge length, aspect ratio controls | refine, preview, triangle count | FND-01 | Built-in | Yes | High | Critical | 1 | [TESS] [PRINT] |
| FND-05 | Units system | Fixed internal units, user-facing unit strings and conversion | convert, evaluate | none | Built-in | Yes | Low | Critical | 1 | [UNITS] |
| FND-06 | Parameters and expressions | Named model and user parameters referencing each other | create, edit, import/export CSV | FND-05 | Built-in | Yes | Medium | Critical | 1 | [PARAM] |
| FND-07 | Document and object model | Components, bodies, sketches, features in one hierarchy | open, save, query | FND-01 | Built-in | Yes | High | Critical | 1 | [BASICS] |
| FND-08 | Persistent entity identity | References to faces/edges survive recompute | resolve, repair lost references | FND-01, FND-07 | Built-in | Partial | Research | Critical | 1 | [API] [OCAF] |
| FND-09 | Undo, redo, transactions | Reversible command groups | undo, redo | FND-07 | Built-in | Partial | Medium | Critical | 1 | [MCPD] |
| FND-10 | 3D viewport and navigation | Orbit, pan, zoom, view cube, visual styles | navigate, select, section | FND-04 | Built-in | Yes | High | Critical | 1 | [UI] |
| FND-11 | Selection system and filters | Window, freeform, paint, chain, filters, selection sets | select, filter, save set | FND-10 | Built-in | Yes | Medium | Critical | 1 | [UI] [SELSET] |

### Matrix: Sketching

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| SK-01 | Sketch creation on plane or face | 2D sketch with origin and projected geometry; 3D sketch with a subset of tools | create, edit, redefine plane | FND-07, CP-04 | Built-in | Yes | Medium | Critical | 1 | [SKETCH] [SK3D] |
| SK-02 | Curve tools | Line, rectangle, circle, arc, polygon, ellipse, slot, spline, conic, point, text | draw, trim, extend, break, fillet, chamfer, offset, blend curve | SK-01 | Built-in | Yes | High | Critical | 1 | [SKETCH] [API] |
| SK-03 | Geometric constraints | Coincident, collinear, concentric, midpoint, parallel, perpendicular, horizontal, vertical, tangent, smooth/curvature, equal, symmetry, fix, polygon, offset, pattern | add, delete, inspect | SK-02 | Built-in | Yes | Very high | Critical | 1 | [API] [SK3D] |
| SK-04 | Dimensions | Driving and driven distance, angle, radius, diameter and related dimensions | add, edit, set expression | SK-03, FND-06 | Built-in | Yes | High | Critical | 1 | [API] [FULLY] |
| SK-05 | Constraint solving and definition state | Fully/under-constrained feedback | solve, drag, diagnose | SK-03, SK-04 | Built-in | Partial | Research | Critical | 1 | [FULLY] |
| SK-06 | AutoConstrain | Suggests constraint and dimension sets, optionally adjusting geometry | generate, rank, apply | SK-05 | Built-in | Partial | High | Optional | 3 | [AUTOC] |
| SK-07 | Projected and included geometry | Project, intersect, include 3D, project to surface, intersection curve, spun profile, isoparametric | project, link, break link | SK-01, FND-08 | Built-in | Yes | High | Essential | 2 | [SKETCH] |
| SK-08 | Sketch patterns and mirror | Rectangular, circular pattern and mirror of sketch geometry | create, edit | SK-02, SK-03 | Built-in | Yes | Medium | Important | 2 | [SKETCH] |

### Matrix: Construction geometry

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| CP-04 | Construction planes, axes, points and UCS | Reference geometry from faces, edges, points, paths | create, edit | FND-01 | Built-in | Yes | Medium | Critical | 1 | [SKETCH] [API] |

### Matrix: Solid modeling

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| SO-01 | Extrude | Profile or face extruded; thin option; start, direction, extent, taper | join, cut, intersect, new body | SK-02, FND-02 | Built-in | Yes | High | Critical | 2 | [EXTRUDE] |
| SO-02 | Revolve | Profile about an axis; partial, to object, full | same operations | SK-02, FND-02 | Built-in | Yes | Medium | Critical | 2 | [REVOLVE] |
| SO-03 | Sweep | Profile along path, with guide rail or surface; solid-body sweep | taper, twist, orient | SK-02, FND-02 | Built-in | Yes | Very high | Essential | 2 | [SWEEP] |
| SO-04 | Loft | Transition between profiles with end conditions and rails | G0/G1/G2 ends | SK-02, FND-02 | Built-in | Yes | Research | Essential | 3 | [LOFT] |
| SO-05 | Rib and Web | Thin features from open profiles toward existing faces | thickness, extent | SO-01 | Built-in | Yes | High | Important | 3 | [RIB] [WEB] |
| SO-06 | Emboss | Raise or recess sketch profiles on faces | emboss, deboss, align | SO-01, SF-05 | Built-in | Yes | High | Advanced | 3 | [EMBOSS] |
| SO-07 | Hole | Simple, counterbore, countersink; simple, clearance, tapped, taper tapped | place by point or sketch | SO-01 | Built-in | Yes | Medium | Essential | 2 | [HOLE] |
| SO-08 | Thread | Cosmetic or modeled internal/external threads from a thread library | standard, size, class, hand | SO-07 | Built-in | Yes | High | Important | 3 | [THREAD] |
| SO-09 | Primitives | Box, cylinder, sphere, torus | create | FND-01 | Built-in | Partial | Low | Essential | 2 | [API] |
| SO-10 | Coil | Helical solid from revolutions/height/pitch or spiral | section, rotation | SO-03 | Built-in | Partial | Medium | Optional | 3 | [COIL] |
| SO-11 | Pipe | Circular, square, triangular section along a path, optionally hollow | create | SO-03 | Built-in | Yes | Medium | Optional | 3 | [PIPE] |
| SO-12 | Fillet | Constant/variable radius sets, rule fillet, full round; G1 or G2 | add, edit | FND-02 | Built-in | Yes | Research | Essential | 2 | [FILLET] |
| SO-13 | Chamfer | Equal distance, two distance, distance and angle | add, edit | FND-02 | Built-in | Yes | High | Essential | 2 | [CHAMFER] |
| SO-14 | Shell | Hollow a solid with wall thickness, open faces | inside, outside | SF-05 | Built-in | Yes | Very high | Essential | 2 | [API] |
| SO-15 | Draft | Fixed-plane or parting-line draft | one side, two side, symmetric | FND-01 | Built-in | Yes | High | Important | 3 | [DRAFT] |
| SO-16 | Combine | Boolean between bodies | join, cut, intersect, keep tools, new component | FND-02 | Built-in | Yes | Medium | Critical | 2 | [COMBINE] |
| SO-17 | Split body, split face, silhouette split | Partition bodies and faces with tools | split | FND-02 | Built-in | Yes | High | Important | 2 | [API] |
| SO-18 | Boundary fill | Turn regions enclosed by tool bodies into solids | select cells; join, cut, intersect, new | FND-02 | Built-in | Yes | High | Advanced | 3 | [BFILL] |
| SO-19 | Patterns | Rectangular, circular and path patterns of faces, bodies, features, components | suppress instances, compute options | SO-01 | Built-in | Yes | High | Essential | 2 | [PATTERN] |
| SO-20 | Mirror | Mirror faces, bodies, features, components, construction geometry | new body or join | SO-01 | Built-in | Yes | Medium | Essential | 2 | [MIRROR] |
| SO-21 | Scale, move, align | Transform bodies, faces, components | move, rotate, copy | FND-07 | Built-in | Yes | Low | Essential | 2 | [API] |
| SO-22 | Press Pull, offset face, replace face, delete face | Edit faces directly, context-dependent command | offset, replace, delete and heal | FND-02, SF-05 | Built-in | Yes | Very high | Essential | 3 | [PRESS] |
| SO-23 | Thicken | Solid from surface faces by offset | symmetric or one side | SF-05 | Built-in | Yes | High | Essential | 3 | [API] |

### Matrix: Direct modeling

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| DI-01 | Direct modeling mode and base features | Edit geometry without recorded history; base features inside parametric timelines | enable/disable history, finish base feature | FND-07, SO-22 | Built-in | Yes | High | Important | 3 | [BASEF] |
| DI-02 | Find Features and Edit Face | Recognize fillets, holes, chamfers, extrudes, revolves, patterns on dumb solids; convert face to T-Spline for editing | recognize, edit | DI-01 | Built-in | Partial | Research | Advanced | 6 | [FINDF] [EDITF] |
| DI-03 | Automated Modeling | Generates alternative connecting shapes between selected faces | generate, pick alternative | FM-02, SO-16 | Cloud | Not found | Research | Optional | 7 | [AUTOM] |

### Matrix: Surface modeling

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| SF-01 | Surface extrude, revolve, sweep, loft, primitives | Open bodies from the solid-style tools | create | SK-02, FND-01 | Built-in | Yes | High | Essential | 3 | [SFC] |
| SF-02 | Patch | Fill boundary loops with G0 or G1 continuity | group edges, tangency weight | FND-01 | Built-in | Yes | Research | Essential | 3 | [PATCH] |
| SF-03 | Ruled and boundary surfaces | Ruled surface normal, tangent or in a direction | distance, angle | FND-01 | Built-in | Yes | Medium | Important | 3 | [RULED] |
| SF-04 | Trim, untrim, extend | Edit surface domains | natural, perpendicular, tangent extension | FND-01 | Built-in | Yes | Very high | Essential | 3 | [TRIM] [UNTRIM] [EXTEND] |
| SF-05 | Offset surface | Sharp or rounded offset of faces | offset | FND-01 | Built-in | Yes | Research | Essential | 2 | [OFFSET] |
| SF-06 | Stitch, unstitch, reverse normal | Assemble surfaces into quilts or solids | tolerance, free-edge report | FND-03 | Built-in | Yes | High | Essential | 3 | [STITCH] [UNSTITCH] |
| SF-07 | Surface analysis | Zebra, curvature comb and map, isocurve, draft, environment map, accessibility, minimum radius | inspect | FND-04 | Built-in | Yes | Medium | Important | 3 | [UI] [API] |

### Matrix: Freeform (T-Spline)

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| FM-01 | Form primitives and creation | Box, plane, cylinder, sphere, torus, quadball, pipe, face, extrude, revolve, sweep, loft | create | FND-01 | Built-in | Partial | High | Advanced | 6 | [UI] |
| FM-02 | Form editing | Edit form, edge/point insertion, subdivide, bridge, crease, bevel, weld, match, interpolate, symmetry, thicken | push, pull, convert to B-Rep | FM-01 | Built-in | Partial | Research | Advanced | 6 | [UI] [API] |

### Matrix: Mesh

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| MS-01 | Mesh import and insert | STL, OBJ, 3MF mesh bodies | insert, position, set units | FND-07 | Built-in | Yes | Low | Essential | 2 | [MESHC] |
| MS-02 | Mesh repair | Close holes, stitch and remove, one-touch fix, wrap, rebuild | analyze, repair | MS-01 | Built-in | Yes | High | Important | 3 | [REPAIR] |
| MS-03 | Mesh edit | Direct edit, remesh, reduce, plane cut, shell, combine, smooth, separate, align, texture extrude | edit | MS-01 | Built-in | Yes | High | Important | 4 | [UI] [API] |
| MS-04 | Face groups and mesh sections | Segment meshes and derive sketches | generate, combine, section | MS-01 | Built-in | Yes | High | Advanced | 4 | [SKETCH] [API] |
| MS-05 | Mesh to B-Rep conversion | Faceted and prismatic in base; organic (T-Spline fit) with extension | convert | MS-04, FND-02 | Built-in | Yes | Research | Advanced | 6 | [API] [XDES] |
| MS-06 | Organic mesh conversion | Smooth NURBS-like fit of organic meshes | convert | MS-05 | Design Ext | Yes | Research | Optional | 7 | [XDES] |

### Matrix: Sheet metal

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| SM-01 | Sheet metal rules | Thickness, bend radius, K factor, relief rules in a library | create, edit, override | FND-06 | Built-in | Partial | Medium | Important | 3 | [SMRULE] |
| SM-02 | Flanges | Base, edge, contour and lofted flanges; hems | create | SM-01, SO-01 | Built-in | Yes | Very high | Important | 3 | [FLANGE] [LFLANGE] [HEM] |
| SM-03 | Bend, corner, rip, convert, join by bend | Modify sheet bodies and convert solids | create | SM-02 | Built-in | Yes | Very high | Important | 3 | [SMCONV] [CORNER] [RIP] [JOIN] |
| SM-04 | Unfold, refold and flat pattern | Neutral-fiber unfolding and DXF/DWG/STEP export | unfold, export | SM-02 | Built-in | Yes | Very high | Important | 3 | [UNFOLD] [FLAT] |

### Matrix: Plastic design

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| PL-01 | Plastic rules and design advice | Material-aware wall rules and manufacturability advice | assign, check | FND-06 | Design Ext | Partial | Medium | Optional | 7 | [XDES] |
| PL-02 | Boss, snap fit, lip/groove, rest | Molded-part features | create | SO-01, SO-16 | Design Ext | Partial | High | Advanced | 7 | [BOSS] [SNAP] [LIP] [REST] |
| PL-03 | Geometric pattern | Graded pattern of objects across faces | create | SO-19 | Design Ext | Not found | High | Optional | 7 | [GEOPAT] |
| PL-04 | Volumetric lattice | Implicit/graph lattice structures | design graph, mesh | FND-04 | Design Ext | Yes | Research | Optional | 7 | [XDES] [API] |

### Matrix: Components, history, configurations

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| CP-01 | Components, bodies and occurrences | Reusable component definitions placed as instances | new, activate, pin, ground | FND-07 | Built-in | Yes | High | Critical | 1 | [ASMG] [API] |
| CP-02 | Timeline and dependency recompute | Ordered features with rollback, reorder, suppress, groups, health states | edit, roll, compute all | FND-07, FND-08 | Built-in | Yes | Research | Critical | 2 | [TIMELINE] [API] |
| CP-03 | Derive and external references | Linked insertion of other designs, parameters, bodies | insert, update, break link | CP-01, IO-06 | Built-in | Yes | High | Important | 4 | [UI] |
| CP-05 | Configurations | Table-driven variants of parameters, suppression, visibility, joints, materials, rules | theme tables, custom configs | CP-02, FND-06 | Built-in | Yes | Very high | Advanced | 7 | [CONFIG] |
| CP-06 | Configuration rules | If/then rules across configuration values | create | CP-05 | Design Ext | Preview | Medium | Optional | 7 | [XDES] |
| CP-07 | System Modeler and AutoTimeline | Node-graph automation; AI timeline generation (tech preview) | build graph, generate | CP-02, AP-01 | Built-in | Not found | Research | Optional | 7 | [SYSM] [REL] |

### Matrix: Assembly and mechanism

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| AS-01 | Joints and as-built joints | Rigid, revolute, slider, cylindrical, pin-slot, planar, ball | place, offset, drive | CP-01, FND-08 | Built-in | Yes | High | Essential | 3 | [JOINTS] |
| AS-02 | Assembly constraints | Align, angle, center, tangent relationships | create, limit, solve | AS-01 | Built-in | Preview | Very high | Essential | 3 | [API] [REL] |
| AS-03 | Joint limits, rest positions, rigid groups | Range of motion and grouping | edit, preview | AS-01 | Built-in | Yes | Medium | Essential | 3 | [LIMITS] |
| AS-04 | Motion links and motion study | Couple joint values; scrub joint motion | link, play | AS-01 | Built-in | Partial | Medium | Important | 4 | [MSTUDY] |
| AS-05 | Contact sets | Bodies stop at contact during motion | enable, new set | AS-01 | Built-in | Yes | High | Advanced | 4 | [CONTACT] |
| AS-06 | Interference and clearance | Overlap volumes and coincident faces | compute, create bodies | FND-02 | Built-in | Yes | Medium | Important | 3 | [INTERF] |
| AS-07 | Mass properties | Mass, volume, area, center of mass, inertia | compute | FND-01, CP-09 | Built-in | Yes | Medium | Important | 2 | [API] |
| AS-08 | Edit in place and top-down design | Edit a referenced component in assembly context | associative or not | CP-03 | Built-in | Partial | Very high | Advanced | 4 | [EIP] |
| CP-08 | Bill of materials and properties | Item list, part numbers, custom properties, manual rows | edit, export, share | CP-01 | Built-in | Partial | Medium | Important | 4 | [BOM] |
| CP-09 | Materials and appearances library | Physical and visual materials | assign, edit, libraries | FND-07 | Built-in | Yes | Medium | Essential | 2 | [REF] |

### Matrix: Rendering and animation

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| RN-01 | PBR viewport and appearances | Real-time shaded display with environment lighting | visual styles, scene settings | FND-10, CP-09 | Built-in | Yes | High | Important | 4 | [RENDER] |
| RN-02 | Path-traced local and in-canvas render | Progressive ray-traced images on the local machine | quality, size, format | RN-01 | Built-in | Yes | Very high | Advanced | 4 | [RLOCAL] |
| RN-03 | Cloud render and turntable | Server rendering, gallery, turntable; being discontinued in US hubs Jan 2027 | queue, rerender, post-process | RN-02, DM-01 | Legacy/retiring | Not found | High | Optional | 7 | [RCLOUD] |
| RN-04 | Lights, decals, texture mapping, camera | Point, spot, photometric lights; decals; depth of field; exposure | place, map | RN-01 | Built-in | Yes | Medium | Advanced | 4 | [RENDER] [API] |
| RN-05 | AI visualization | Generative image from the viewport | generate | RN-01 | Cloud | Not found | Research | Optional | 7 | [TOKAI] |
| AN-01 | Storyboards, exploded views, camera actions | Presentation timeline independent of joint motion | move, rotate, explode, show/hide, appearance, view | CP-01, FND-10 | Built-in | Preview | Medium | Optional | 4 | [ANIM] |
| AN-02 | Video publish | Export storyboard to video | resolution, scope | AN-01 | Built-in | Preview | Medium | Optional | 4 | [VIDEO] |

### Matrix: Additive manufacturing and 3D printing

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| AM-01 | Mesh export for printing | 3MF, STL binary/ASCII, OBJ with refinement and units | export | FND-04 | Built-in | Yes | Low | Essential | 2 | [PRINT] |
| AM-02 | Send to external slicer | Open the export in an installed print utility | choose application | AM-01 | External app | Not found | Low | Essential | 2 | [PRINT] |
| AM-03 | Additive setup, machine and print settings | Choose machine, technology, material profile | create setup | CM-01 | Built-in | Yes | High | Advanced | 5 | [ADDWF] |
| AM-04 | Orientation and arrangement | Automatic orientation, minimize height, 2D/3D arrange, fill volume | arrange | AM-03 | Built-in | Yes | High | Advanced | 5 | [ADDWF] [UI] |
| AM-05 | Support structures | Volume, bar, polyline, lattice, base plate, setter and others; some need extension | generate, split | AM-04 | Built-in | Partial | Very high | Advanced | 5 | [ADDWF] [UI] |
| AM-06 | Slicing and FFF toolpaths with G-code | Layer toolpaths, simulation, print statistics, post to G-code or 3MF | generate, simulate, post | AM-05 | Built-in | Yes | Very high | Advanced | 5 | [ADDTUT] [STATS] |
| AM-07 | SLA/SLS/MJF/binder jet build files | 3MF or machine-specific build files | export | AM-05 | Built-in | Partial | High | Optional | 7 | [ADDWF] |
| AM-08 | Metal PBF, eBeam, DED | Metal additive toolpaths and multi-axis deposition | generate | AM-06 | Mfg Ext | Partial | Research | Optional | 7 | [ADDWF] |
| AM-09 | Additive process simulation | Thermomechanical distortion prediction and compensation | solve, export compensated mesh | AM-08, SI-01 | Mfg Ext | Yes | Research | Optional | 7 | [ADDWF] [API] |
| AM-10 | Direct printer communication | Monitor/connect machines (Machine Connect is CNC-oriented); no generic FFF upload found | none verified | AM-06 | Third-party | Not found | Medium | Optional | 7 | [MCONN] |

### Matrix: CAM

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| CM-01 | Setups, WCS, stock | Define what to machine, orientation, stock solids | create, duplicate | CP-01, FND-01 | Built-in | Yes | High | Advanced | 5 | [SETUP] |
| CM-02 | Tool, holder, machine, post libraries | Local and cloud libraries | create, import, select | CM-01 | Built-in | Yes | Medium | Advanced | 5 | [REF] [API] |
| CM-03 | 2D and drilling toolpaths | Face, contour, adaptive, pocket, slot, trace, thread, bore, circular, engrave, chamfer, drill | generate | CM-02 | Built-in | Yes | Very high | Advanced | 5 | [UI] |
| CM-04 | 3D milling toolpaths | Adaptive, offset roughing, parallel, scallop, contour, pencil, ramp, spiral, radial, morph, flow and others | generate | CM-03 | Built-in | Yes | Research | Advanced | 5 | [UI] |
| CM-05 | Advanced 3-axis and 3+2 automation | Steep and shallow, corner, deburr, 3+2 roughing, hole recognition | generate | CM-04 | Mfg Ext | Yes | Research | Optional | 7 | [XMFG] |
| CM-06 | Multi-axis (4/5-axis) toolpaths | Swarf, multi-axis contour/finishing, rotary, collision avoidance | generate | CM-04 | Mfg Ext | Yes | Research | Optional | 7 | [XMFG] |
| CM-07 | Turning and turn-mill | Facing, profiling, grooving, threading, parting, sub-spindle | generate | CM-02 | Built-in | Yes | Very high | Optional | 7 | [UI] |
| CM-08 | Cutting (waterjet, laser, plasma) | 2D profile cutting | generate | CM-01 | Built-in | Yes | Medium | Optional | 5 | [SETUP] |
| CM-09 | Toolpath simulation and collision checking | Stock removal, holder and machine display | play, inspect issues | CM-03 | Built-in | Partial | Very high | Advanced | 5 | [UI] |
| CM-10 | Post-processing and NC programs | JavaScript .cps posts produce NC files | post, edit post | CM-03 | Built-in | Yes | High | Advanced | 5 | [POST] [NC] |
| CM-11 | Setup sheets and machining time | HTML/Excel documentation | generate | CM-03 | Built-in | Yes | Low | Optional | 5 | [API] |
| CM-12 | Probing, inspection, part alignment | On-machine probing, CMM, surface inspection, alignment | plan, import results | CM-01 | Mfg Ext | Partial | Very high | Optional | 7 | [XMFG] [UI] |
| CM-13 | Nesting and fabrication | Sheet nesting studies and process materials | nest, export | SM-04 | Mfg Ext | Partial | High | Optional | 7 | [XMFG] |
| CM-14 | Machine Connect | Gateways and machine status for Fanuc, Haas, Heidenhain, Mazak, Siemens | monitor, report | CM-10 | Cloud | Not found | High | Optional | 7 | [MCONN] |

### Matrix: Simulation and CAE

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| SI-01 | FE meshing for analysis | Tetrahedral meshes, local refinement, adaptive refinement | mesh, refine | FND-04 | Built-in | Yes | Research | Advanced | 6 | [MESHSET] |
| SI-02 | Materials, loads, constraints, contacts | Study setup objects | apply, automatic contacts | SI-01, CP-09 | Built-in | Yes | High | Advanced | 6 | [CONTYPE] [API] |
| SI-03 | Linear static stress | Displacement, stress, strain, reactions, factor of safety | solve (cloud), results | SI-02 | Built-in, Cloud | Yes | Very high | Advanced | 6 | [STATIC] |
| SI-04 | Modal frequencies | Natural frequencies and mode shapes | solve | SI-02 | Sim Ext, Tokens | Yes | Very high | Optional | 6 | [MODAL] |
| SI-05 | Thermal (steady state) | Temperature and heat flux | solve | SI-02 | Sim Ext, Tokens | Yes | High | Optional | 6 | [THERM] |
| SI-06 | Thermal stress | Stress from temperature fields plus loads | solve | SI-05 | Sim Ext, Tokens | Yes | High | Optional | 6 | [XSIM] |
| SI-07 | Structural buckling | Eigenvalue buckling load factors | solve | SI-03 | Sim Ext, Tokens | Yes | High | Optional | 6 | [BUCK] |
| SI-08 | Nonlinear static stress | Material, geometric and contact nonlinearity | solve | SI-03 | Sim Ext, Tokens | Partial | Research | Optional | 7 | [NONLIN] |
| SI-09 | Event simulation (dynamic, quasi-static) | Explicit time integration, impact, element deletion | solve | SI-02 | Sim Ext, Tokens | Partial | Research | Optional | 7 | [DYN] [QS] |
| SI-10 | Shape optimization | Suggests material removal for stiffness-to-weight | solve, export mesh | SI-03 | Sim Ext, Tokens | Partial | Research | Optional | 7 | [SHAPE] |
| SI-11 | Injection molding | Fill, pack, warp prediction for one body | solve | SI-01 | Sim Ext, Tokens | Yes | Research | Optional | 7 | [MOLD] |
| SI-12 | Electronics cooling | Board temperatures with air and fans | solve | SI-05, EC-04 | Sim Ext, Tokens | Yes | Research | Optional | 7 | [ECOOL] |
| SI-13 | Results, probes, comparison, reports | Contours, animation, convergence, multi-view compare | inspect, report | SI-03 | Built-in | Partial | High | Advanced | 6 | [UI] |
| SI-14 | Ansys hand-off | Send or export a study to Ansys tools | send, export | SI-02 | External app | Not found | Medium | Optional | 7 | [UI] |

### Matrix: Generative design

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| GD-01 | Generative study definition | Preserve, obstacle, starting shape, loads, objectives, manufacturing constraints | define, pre-check | SI-02 | Sim Ext, Tokens | Partial | Very high | Optional | 7 | [GENDES] |
| GD-02 | Cloud outcome generation and exploration | Many outcomes per study, similarity, plots, filtering | generate, compare, export | GD-01 | Sim Ext, Tokens, Cloud | Partial | Research | Optional | 7 | [GENDES] |
| GD-03 | Design from outcome | Editable or mesh design created from an outcome | create | GD-02, FM-02 | Sim Ext, Cloud | Partial | Research | Optional | 7 | [GENDES] |

### Matrix: Electronics

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| EC-01 | Schematic capture | Parts, nets, buses, modules, ports, ERC | place, connect, check | FND-07 | Built-in | Yes | High | Optional | 7 | [UI] [API] |
| EC-02 | Component libraries | Symbols, footprints, 3D packages, package generators | create, import, link | EC-01 | Built-in | Yes | Medium | Optional | 7 | [UI] |
| EC-03 | PCB layout and routing | Board outline, layers, vias, manual/differential/auto routing, copper pours | route, pour | EC-01 | Built-in | Yes | Research | Optional | 7 | [UI] [AUTOR] |
| EC-04 | DRC, layer stack, 3D PCB, ECAD-MCAD sync | Rules and mechanical co-design | check, push/pull | EC-03, CP-01 | Built-in | Partial | Very high | Optional | 7 | [UI] |
| EC-05 | Manufacturing outputs | Gerber, NC drill, ODB++, IPC-D-356, pick and place, BOM | export | EC-03 | Built-in | Partial | Medium | Optional | 7 | [UI] |
| EC-06 | SPICE simulation (ngspice) | Operating point, transient, AC, DC sweep | simulate, probe | EC-01 | Built-in | Partial | High | Optional | 7 | [SPICE] |
| EC-07 | Signal integrity analysis | Impedance and delay checks; extension closed to new purchase | analyze | EC-03 | SI Ext, Legacy/retiring | Not found | Research | Optional | 7 | [SI] |

### Matrix: Drawings

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| DW-01 | Associative drawing views | Base, projected, auxiliary, section, detail, break, breakout, crop, perspective | place, update | FND-01, CP-01 | Built-in | Partial | Very high | Essential | 3 | [DWG] [UI] |
| DW-02 | Dimensions and annotations | Linear to ordinate dimensions, center lines, notes, hole/thread notes | add, tidy, auto-dimension | DW-01 | Built-in | Partial | High | Essential | 3 | [UI] |
| DW-03 | GD&T, surface texture, welding symbols | ISO and ASME symbols | add | DW-02 | Built-in | Partial | High | Advanced | 4 | [API] |
| DW-04 | Sheets, title blocks, templates, standards | ISO/ASME, placeholder views and tables | manage | DW-01 | Built-in | Partial | Medium | Important | 3 | [TEMPL] |
| DW-05 | Parts lists, tables, balloons, revisions | BOM, hole, bend, configuration, revision tables | add, export CSV | DW-01, CP-08 | Built-in | Partial | Medium | Important | 4 | [UI] |
| DW-06 | Model-based definition (PMI) | 3D annotations on the model | author, export in STEP | DW-03 | Design Ext, Mfg Ext | Yes | High | Advanced | 7 | [XDES] [API] |
| DW-07 | PDF, DWG, DXF output | Drawing export | export | DW-01 | Built-in | Yes | Medium | Essential | 3 | [API] |

### Matrix: Data management and collaboration

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| DM-01 | Hubs, projects, folders, cloud documents | Cloud-hosted storage | create, move, copy, upload | FND-07 | Cloud | Yes | High | Important | 7 | [BASICS] [API] |
| DM-02 | Versions, milestones, history | Save creates versions; named milestones | promote, compare, restore | IO-06 | Cloud | Partial | Medium | Essential | 4 | [UI] |
| DM-03 | Sharing, roles, comments | Links with password/download options; permissions | share, comment | DM-01 | Cloud | Partial | Medium | Optional | 7 | [SHARE] |
| DM-04 | Reservation and collaborative editing | Lock a design or edit concurrently | reserve, sync | DM-01 | Cloud | Not found | Research | Optional | 7 | [COLLAB] |
| DM-05 | Offline cache | Cached designs, two weeks at a time | cache, sync | IO-06 | Built-in | Partial | Medium | Critical | 1 | [OFFLINE] |
| DM-06 | Change, release, item numbering (Manage) | Change orders, lifecycle, approvals | create, approve, release | DM-02, CP-08 | Fusion Manage | Partial | High | Optional | 7 | [MANAGE] |

### Matrix: Import and export

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| IO-01 | STEP import and export | Neutral B-Rep exchange with assemblies | read, write | FND-01, CP-01 | Built-in | Yes | Research | Critical | 2 | [FORMATS] |
| IO-02 | IGES import and export | Legacy surface exchange | read, write | FND-01 | Built-in | Yes | High | Important | 3 | [FORMATS] |
| IO-03 | DXF, DWG, SVG | 2D geometry in and out | read, write | SK-02 | Built-in | Partial | High | Essential | 2 | [FORMATS] |
| IO-04 | Mesh formats | STL, OBJ, 3MF, FBX, USD | read, write | FND-04 | Built-in | Partial | Medium | Essential | 2 | [FORMATS] |
| IO-05 | Native third-party CAD import | Inventor, SketchUp and others via translators; many need a commercial subscription | translate | IO-01 | Cloud | Not found | Research | Optional | 7 | [FORMATS] |
| IO-06 | Native project format | Self-contained design archive with history | save, open | FND-07 | Built-in | Yes | High | Critical | 1 | [EXPORT] |

### Matrix: Automation and extensibility

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| AP-01 | Public scripting API | Same object model from Python, C++, TypeScript | read, create, edit | FND-07 | Built-in | Yes | Very high | Essential | 3 | [BASICS] [PY] [CPP] |
| AP-02 | Commands, events, custom UI, add-ins | Dialogs, HTML palettes, custom graphics, event handlers | register, run | AP-01 | Built-in | Yes | High | Important | 4 | [EVENTS] [PALETTE] |
| AP-03 | Custom features | Scripted features that recompute in the timeline (preview) | define, compute, edit | AP-01, CP-02 | Preview | Preview | Research | Advanced | 6 | [CUSTOMF] |
| AP-04 | MCP servers for agents | Local desktop and hosted data servers | read, execute script, screenshot | AP-01 | Built-in | Yes | Medium | Advanced | 4 | [MCPD] [MCPC] |
| AP-05 | AI assistant | Chat assistant that scripts and generates content | ask, execute | AP-04 | Cloud, Tokens | Not found | Research | Optional | 7 | [TOKAI] |

### Matrix: User interface

| ID | Feature | Description | Operations | Depends on | Availability | API | Complexity | Priority | Stage | Sources |
|---|---|---|---|---|---|---|---|---|---|---|
| UI-01 | Workspaces and contextual environments | Task-specific tool sets sharing one document | switch | FND-10 | Built-in | Yes | Medium | Essential | 2 | [UI] |
| UI-02 | Toolbar, tabs, panels, marking menu, command search, shortcuts | Command access | run, pin, rebind | UI-01 | Built-in | Yes | Medium | Essential | 2 | [UI] [REL] |
| UI-03 | Browser, timeline bar, canvas manipulators | Structure tree, history and in-canvas input | show, hide, isolate, drag | FND-07, FND-10 | Built-in | Partial | High | Critical | 1 | [UI] |
| UI-04 | Command dialogs with live preview | Selections, values and expressions with preview | preview, commit, cancel | FND-09 | Built-in | Yes | Medium | Critical | 1 | [EVENTS] |
| UI-05 | Preferences, units, materials, graphics, SpaceMouse | User settings | configure | FND-05 | Built-in | Partial | Low | Important | 2 | [UI] [REL] |

## 24. Construct Architecture Recommendations

Everything in this section is **recommendation** and **estimate**.

### 24.1 Principles

1. Headless core, replaceable UI. Every feature works without a window.
2. One command layer for GUI, scripts, plugins, MCP and tests.
3. Deterministic recompute; the document is data, caches are disposable.
4. Persistent identity is a kernel contract, not an afterthought.
5. Heavy or copyleft engines live behind process boundaries.
6. Local-first; network features are optional.

### 24.2 Layers and crates

```
┌──────────────────────────────────────────────────────────────────┐
│ construct-app (egui + wgpu shell)   construct-cli   construct-mcp │
├──────────────────────────────────────────────────────────────────┤
│ construct-commands: typed commands, undo/redo, transactions       │
│ construct-plugin-host (WASM)      construct-script (embedded)     │
├───────────────┬───────────────┬───────────────┬──────────────────┤
│ construct-    │ construct-    │ construct-    │ construct-       │
│ drawing       │ cam           │ sim           │ print            │
├───────────────┴───────────────┴───────────────┴──────────────────┤
│ construct-assembly (occurrence tree, joints, solver)              │
│ construct-model (feature DAG, recompute, persistent naming)       │
│ construct-sketch (entities, constraints, solver)                  │
│ construct-params (units, quantities, expressions)                 │
├──────────────────────────────────────────────────────────────────┤
│ construct-geom: kernel trait  ── kernel-occt ── kernel-rust …     │
│ construct-mesh (tessellation, repair, booleans)                   │
├──────────────────────────────────────────────────────────────────┤
│ construct-doc (format, versions)   construct-io (STEP, STL, …)    │
│ construct-render (scene graph, picking, materials)                │
└──────────────────────────────────────────────────────────────────┘
```

Dependency rule: arrows point downward only; `render` consumes tessellations and never calls the kernel directly.

### 24.3 The kernel boundary

```rust
/// Sketch of the contract; names are illustrative.
pub trait Kernel: Send + Sync {
    type Body: Clone + Send;
    fn extrude(&self, p: &Profile, spec: &ExtrudeSpec) -> Result<OpResult<Self::Body>, KernelError>;
    fn boolean(&self, a: &Self::Body, b: &Self::Body, op: BoolOp) -> Result<OpResult<Self::Body>, KernelError>;
    fn tessellate(&self, b: &Self::Body, tol: Tolerance) -> Result<TriMesh, KernelError>;
    fn serialize(&self, b: &Self::Body) -> Result<Vec<u8>, KernelError>;
}

pub struct OpResult<B> {
    pub body: B,
    /// input entity -> generated / modified / deleted entities (for persistent naming)
    pub history: EntityHistory,
    pub warnings: Vec<Diagnostic>,
}
```

Requirements for any back end: operation history, tolerance control, validity checking, no global mutable state, errors instead of guesses, STEP fidelity.

### 24.4 Kernel decision

| Option | For | Against |
|---|---|---|
| A. OpenCASCADE via `cxx` | broad, proven, STEP/IGES, blends, HLR | C++ build and memory model in the core; LGPL duties; naming still yours |
| B. SMLib (Apache-2.0) | permissive, NURBS commercial heritage, healing | newly open; Rust bindings to write; ecosystem and exchange coverage to verify |
| C. Adopt a young Rust kernel | pure Rust, WASM | unproven robustness, bus factor, some are AGPL |
| D. Write a kernel | full control | years of specialist work |

**Recommendation:** spend the first weeks on a **bake-off** of A, B and the two most promising Rust kernels against the same corpus (booleans with coplanar and tangent faces, fillets on three-edge corners, shell of a filleted part, STEP round-trip, history reporting). Default to A if time matters. Keep D only for narrow pieces (2D profiles, analytic extrusions) where a pure-Rust path is valuable.

### 24.5 Document and feature graph

```
Document
 ├─ parameters (expression DAG)
 ├─ components[]
 │    ├─ sketches[]  (entities, constraints, dimensions)
 │    ├─ features[]  (ordered; typed inputs referencing PersistentId)
 │    └─ bodies[]    (cache: B-rep + mesh, keyed by input hash)
 ├─ assembly (occurrences, joints, limits, links)
 ├─ configurations (table of parameter/suppression overrides)
 └─ downstream: drawings[], manufacture[], studies[], animations[]
```

### 24.6 Persistent identity

`PersistentId = (producing feature, role, source entity ids, disambiguator)`, resolved through the history maps, with a geometric fallback and a user-visible repair step when ambiguous. Property tests must edit upstream sketches and confirm downstream references survive.

### 24.7 Concurrency

UI thread renders; a recompute worker owns the model; immutable snapshots flow to the UI; long jobs are cancellable; mesh and toolpath work uses `rayon`.

### 24.8 File format

ZIP container: `manifest.json` (schema version, units), `model.json` or canonical binary feature data, `geometry/` caches, `thumbnails/`, `attachments/`. Caches may be deleted without loss. Provide `construct-cli migrate` and `diff`.

### 24.9 Cross-cutting

Errors as structured diagnostics tied to entities; `tracing` everywhere; crash recovery from the operation log; signed installers and updates; optional, opt-in crash reports only.

### 24.10 Where Construct should deliberately differ from Fusion

| Fusion | Construct |
|---|---|
| Cloud storage and account | local files, no account |
| Simulation solved remotely, paid per type | local solvers |
| Read-only or preview gaps in the API | complete, stable command API |
| Licence-gated manufacturability tools | open |
| Linux not supported (runs on Windows and macOS) | Linux from day one |
| Closed format | documented format |

The platform statement rests on the Windows and macOS material read during this research [REL].

## 25. Construct Development Roadmap

Estimates, not commitments. The stage numbers match §23. Effort depends heavily on the kernel choice and team size, so none is given.

### 25.1 Stages

| Stage | Name | Contents | Exit criteria | Depends on |
|---|---|---|---|---|
| **1** | Foundation | kernel bake-off and abstraction; units and parameters; document and commands with undo; viewport and picking; sketcher with solver; native format | open, sketch, constrain, save, reload; solver test suite green | — |
| **2** | Core CAD | extrude, revolve, sweep, hole, fillet, chamfer, shell, combine, split, pattern, mirror; timeline recompute with persistent naming; STEP, STL, 3MF, OBJ, DXF | model a corpus of mechanical parts; edit upstream sketches without broken references; STEP round-trip passes | 1 |
| **3** | Advanced CAD | loft, surfaces, sheet metal, direct editing, assemblies with joints, interference, drawings, scripting | a multi-part product with drawings and flat patterns | 2 |
| **4** | Visualization | PBR, materials, rendering, animation, mesh tools, printability analysis, plugins, MCP server | publishable images; third-party plugin runs sandboxed | 2 (some 3) |
| **5** | Manufacturing | integrated slicing hand-off, additive setup, CAM setups, 2.5D and 3D toolpaths, simulation of stock, posts | verified G-code on a real machine for reference parts | 2, 4 |
| **6** | Engineering | meshing, static and modal analysis, results; T-spline/SubD; mesh-to-B-rep | benchmark problems within stated error | 2, 4 |
| **7** | Professional ecosystem | advanced CAM, multi-axis, advanced simulation, generative design, PLM, collaboration, ECAD | per feature | 3–6 |

### 25.2 Feature counts by stage and priority

| Stage | Critical | Essential | Important | Advanced | Optional | Total |
|---|---|---|---|---|---|---|
| 1 | 22 | 0 | 0 | 0 | 0 | 22 |
| 2 | 5 | 19 | 4 | 0 | 0 | 28 |
| 3 | 0 | 14 | 14 | 2 | 3 | 33 |
| 4 | 0 | 1 | 7 | 7 | 2 | 17 |
| 5 | 0 | 0 | 0 | 10 | 2 | 12 |
| 6 | 0 | 0 | 0 | 9 | 4 | 13 |
| 7 | 0 | 0 | 1 | 3 | 40 | 44 |

### 25.3 Critical path

```
kernel contract ──► persistent naming ──► timeline recompute ──► assemblies ──► drawings
      │                                          │
units/params ──► sketch solver ──► profiles ──► solid features ──► STEP
                                                 │
                               tessellation ──► viewport ──► picking ──► UI commands
                                                 │
                          solids + libraries ──► CAM setups ──► toolpaths ──► posts
                          solids + meshing   ──► solver ──► results
```

### 25.4 Independent versus foundation-dependent work

| Can proceed early and in parallel | Must wait for the foundation |
|---|---|
| parameter and expression engine; sketch solver; mesh repair and printability; STL/3MF I/O; renderer; G-code post framework; toolpath simulation on meshes; FEM solver on imported meshes; format and versioning design | fillets and shells; assembly joints (need persistent references); drawings (need HLR and naming); CAM on B-rep; sheet metal; PMI; configurations |

### 25.5 Do not start yet

Multi-axis CAM, generative design, T-splines, event simulation, ECAD, PLM and real-time collaboration should not start before stages 1–3 are stable.

### 25.6 First milestones for the implementing model (recommendation)

1. Repository, CI on Windows, Linux and macOS, licence decision recorded.
2. Kernel bake-off harness with the corpus from §24.4.
3. `construct-params` with units and expressions, property-tested.
4. `construct-sketch` with point, line, circle, arc and the core constraints, plus a headless test format.
5. Window with `wgpu` viewport, camera, grid and picking.
6. Command layer with undo/redo; extrude end to end; save and reload.

## 26. Testing and Validation Requirements

All recommendations.

### 26.1 Layers

| Layer | What to test | How |
|---|---|---|
| Units and expressions | dimensional correctness, cycles, round-trip parsing | unit and property tests (`proptest`) |
| Sketch solver | convergence, DOF count, redundancy and conflict detection, drag stability, degenerate input | randomised sketches with known solutions; regression corpus |
| Kernel operations | validity after every operation; volume, area, centroid against analytic values; boolean identities such as vol(A∪B) + vol(A∩B) = vol(A) + vol(B) | property tests plus a degeneracy corpus |
| Persistent naming | downstream references survive upstream edits | scripted edit sequences |
| Recompute | determinism; incremental equals full rebuild | hash comparison |
| File format | round-trip; open files from every previous version | golden corpus |
| Exchange | STEP/STL/3MF round-trip properties; public conformance files; cross-check with independent readers | automated diff of mass properties and topology counts |
| Tessellation | watertightness, deviation bound | mesh checks |
| Rendering | image comparisons with tolerance | `insta`-style snapshots |
| Drawings | view geometry and dimension values | SVG snapshots |
| CAM | no gouging below the model, no rapid through stock, post output | simulation checks and golden G-code per controller |
| FEM | analytic cases (cantilever, pressure vessel, plate), NAFEMS benchmarks, mesh convergence studies | tolerance thresholds per case |
| Additive | known-bad meshes are flagged; 3MF validates against the specification | corpus |
| Performance | recompute, boolean, tessellation, frame time | `criterion` with budgets in CI |
| Robustness | parsers and file loaders | fuzzing (`cargo-fuzz`) |
| Plugins and MCP | sandbox limits, permission denial, undo of agent actions | integration tests |

### 26.2 Hardware validation

Before claiming printing or machining works: print dimensional coupons; dry-run then cut reference parts on each supported controller with a qualified operator. Software-only validation is not sufficient for machine output.

### 26.3 Definition of done for a feature

Headless command and API; undo/redo; serialisation and migration test; persistent references; error messages; units; documentation; performance budget.

## 27. Known Limitations and Unverified Findings

### 27.1 Unverified or second-hand

| # | Item | Status |
|---|---|---|
| 1 | Plan names, prices and contents from 2027-01-28 | second-hand (search extract and third-party guide); autodesk.com returned 403 |
| 2 | Personal Use limits beyond the help pages (revenue cap, 10 editable documents, missing features, tool-change limits, term length) | third-party, partly conflicting |
| 3 | Current list prices | third-party |
| 4 | Fusion uses the ShapeManager kernel | inference from library names and file formats |
| 5 | No generic FFF printer upload in Fusion | absence not proven |
| 6 | No headless execution of the desktop API | absence not proven; Autodesk cloud automation not researched |
| 7 | API threading rules | general practice, not read from a page |
| 8 | Animation ignoring joints | author's reading |
| 9 | Bounding Solid and Fluid Volume API creation | not determined |
| 10 | SPD format purpose | unknown |
| 11 | IDF, DAE, glTF, PLY, VRML, IFC support in Fusion | not verified; do not assume |
| 12 | Per-format geometry, assembly and metadata fidelity (§16.1) | author's summary, untested |
| 13 | IGES export tier | Autodesk's table and note are ambiguous together |
| 14 | Fusion Data MCP tool list | not inspected |
| 15 | Maturity, robustness and feature claims of all third-party crates and kernels | not built or tested |
| 16 | Licences: several were read from GitHub's detector; `NOASSERTION` entries (CGAL, deal.II, Elmer, SU2, OpenFOAM, OpenUSD, assimp) need reading the actual files | partial |
| 17 | The name "Construct" | Scirra holds US registration for "CONSTRUCT 3" covering game-design software [C3TM]; no search for the bare word in other classes or countries was done. **Get a trademark search before publishing under this name** |
| 18 | T-spline patent status | one patent checked |
| 19 | Autodesk Acceptable Use Policy wording | read through search extracts |
| 20 | Parts of the UI description (§18.1) | from familiarity and the help index |
| 21 | Availability of individual "Automated CAM" functions | not determined per item |

### 27.2 Conflicts found between sources

- Autodesk's supported-formats table leaves IGES export blank for Personal Use while also noting IGES export is commercial only, and leaves some formats blank in both columns.
- Sources disagree about the 2027 early-purchase price lock.
- The desktop MCP server's tools differ from an October 2026 snapshot: documentation and behaviour change quickly.

### 27.3 Coverage gaps a later pass should close

Hands-on tests of import/export fidelity; reading every Simulation, Manufacture and Electronics reference page; macOS and web client; Autodesk Platform Services (cloud automation); accessibility and localisation; performance limits for large assemblies; BIM-related interoperability; a kernel bake-off (§24.4).

## 28. Complete Source Bibliography

Access date for every entry: **2026-12-12** (some web searches ran on 2026-12-13 by the tool clock). "Search extract" means only a search-engine summary of the page was read.

Link check on 2026-12-12: the Autodesk Help, repository and project links returned HTTP 200. The two www.autodesk.com pages were not re-requested (the site refuses automated clients), and the trademark record page returned HTTP 403; open those three in a browser.

### 28.1 First-hand local evidence

| Key | Source |
|---|---|
| <a id="src-api"></a>API | Installed API definition files, Fusion 2707.1.23 (Api/Python/packages/adsk/*.py) |
| <a id="src-inst"></a>INST | File listing of the Fusion install directory |
| <a id="src-mcpl"></a>MCPL | Live MCP initialize, tools/list and resources/list against 127.0.0.1:27182 |
| <a id="src-real"></a>REAL | REA 7.0.0 MCP tools/list over stdio |
| <a id="src-ref"></a>REF | Live read-only listing of material, appearance, tool, post and machine libraries |
| <a id="src-ui"></a>UI | Live UI command enumeration through the Fusion MCP, Fusion 2707.1.23 |

### 28.2 Autodesk Fusion Help

| Key | Title | Type | URL |
|---|---|---|---|
| ACCESS | Ways to access extensions | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-WAYS-TO-ACCESS.htm> |
| ADDTUT | Fusion Help: Manufacture / Tutorials / Tutorial: Additive FFF | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TUT-ADDITIVE-FFF.htm> |
| ADDWF | Fusion Help: Manufacture / Additive / Workflow: Preparing parts for additive manufacturing | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-AM-WORKFLOW-PREPARE-PARTS-FOR-ADDITIVE-MANUFACTURE.htm> |
| ANIM | Fusion Help: Animation / Animation overview | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/GUID-25E6D2E0-8057-4BFF-93B3-E7AEE2C4404A.htm> |
| ASMG | Fusion Help: Design: Assemblies / Assemblies overview | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-ASSEMBLIES.htm> |
| AUTOC | Fusion Help: Design: Sketch / AutoConstrain / Automatically constrain and dimension your sketch | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-AUTO-CONSTRAIN.htm> |
| AUTOM | Fusion Help: Design: Solid / Automated Modeling / Automated Modeling reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-AM-BEST-PRACTICES.htm> |
| AUTOR | Fusion Help: Electronics / Route signals / Automatic routing / About Autorouter / Use Autorouter / Autorouter dialog | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-AUTOROUTE-REF.htm> |
| BASEF | Fusion Help: Design: Solid / Direct modeling tools / Create a base feature | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-BASE-FEATURE.htm> |
| BASICS | Fusion Help: Programming Interface / Fusion API User's Manual / Basic Concepts of Fusion's API | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/BasicConcepts_UM.htm> |
| BFILL | Fusion Help: Design: Solid / Solids from surfaces / Create a solid body with Boundary Fill | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-575E005F-8D01-40C6-8399-602D6B196ED4.htm> |
| BOM | Fusion Help: Designs / Bill of Materials / Share or export the Bill of Materials | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/ASM-BOM-SHARE-EXPORT.htm> |
| BOSS | Fusion Help: Design: Solid / Solids from sketches / Create a boss | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-BOSS.htm> |
| BUCK | Fusion Help: Simulation / Study types / Structural buckling / Theoretical background | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-12BA41E2-6574-4AEE-A5C5-9C5CE33FD36C.htm> |
| CHAMFER | Fusion Help: Design: Solid / Modify solids / Chamfer reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-CHAMFER.htm> |
| COIL | Fusion Help: Design: Solid / Solid primitives / Coil reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-COIL.htm> |
| COLLAB | Fusion Help: Designs / Collaborate on designs / Collaborative editing | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/TC-COLLAB-EDIT.htm> |
| COMBINE | Fusion Help: Design: Solid / Modify solids / Combine reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-COMBINE.htm> |
| CONFIG | Fusion Help: Configurations / Configurations overview | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Configurations/files/CFG-OVERVIEW.htm> |
| CONTACT | Fusion Help: Design: Assemblies / Contact sets / Create contact sets | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-NEW-CONTACT-SET.htm> |
| CONTYPE | Fusion Help: Simulation / Contacts / Contact types | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-CONTACT-TYPES-CPT.htm> |
| CORNER | Fusion Help: Design: Sheet Metal / Corner Closure / Corner closure reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-CORNER-CLOSURE.htm> |
| CPP | Fusion Help: Programming Interface / Fusion API User's Manual / C++ Specific Issues | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/CPPSpecific_UM.htm> |
| CUSTOMF | Fusion Help: Programming Interface / Fusion API User's Manual / Custom Features  🧪 | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/CustomFeatures_UM.htm> |
| DRAFT | Fusion Help: Design: Solid / Modify solids / Draft reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-DRAFT.htm> |
| DWG | Fusion Help: Drawing / Drawing overview | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-A476C8D8-1EE2-4AA1-9A97-88DB74A4E837.htm> |
| DYN | Fusion Help: Simulation / Study types / Dynamic event simulation / Theoretical background | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-8329D22A-3FAD-4A20-B330-2D9522FF76F4.htm> |
| ECOOL | Fusion Help: Simulation / Study types / Electronics cooling / Electronics cooling setup | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-ECOOLING-OVERVIEW-TASK.htm> |
| EDITF | Fusion Help: Design: Solid / Modify solids / Edit Face reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-EDIT-FACE.htm> |
| EIP | Fusion Help: Design: Assemblies / Assemblies overview / Edit In Place / Edit In Place reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm> |
| EMBOSS | Fusion Help: Design: Solid / Solids from sketches / Emboss reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-EMBOSS.htm> |
| EVENTS | Fusion Help: Programming Interface / Fusion API User's Manual / Events | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/Events_UM.htm> |
| EXPORT | Export a design | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/ASM-EXPORT-DESIGN.htm> |
| EXTEND | Fusion Help: Design: Surface / Modify tools for surface bodies / Extend a surface body | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-EXTEND.htm> |
| EXTRUDE | Fusion Help: Design: Solid / Solids from sketches / Extrude reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-EXTRUDE.htm> |
| FILLET | Fusion Help: Design: Solid / Modify solids / Fillet reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-FILLET.htm> |
| FINDF | Fusion Help: Design: Solid / Direct modeling tools / Find Features reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-F5985EAE-1B4E-4F2D-8A5E-F6CCBC39CAA5.htm> |
| FLANGE | Fusion Help: Design: Sheet Metal / Flanges / Base/edge/contour flange reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-BASE-EDGE-CONTOUR-FLANGE.htm> |
| FLAT | Fusion Help: Design: Sheet Metal / Flat pattern / Use flat pattern in sheet metal | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/GUID-7EBD9424-C264-4B0B-9655-811454A922E9.htm> |
| FORMATS | Supported file formats | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/TPD-SUPPORTED-FILE-FORMATS.htm> |
| FULLY | Fusion Help: Design: Sketch / Constraints / Fully define and constrain sketches | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-FULLY-DEFINE-CONSTRAIN-SKETCH.htm> |
| GENDES | Fusion Help: Generative Design / Overview | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-OVERVIEW.htm> |
| GEOPAT | Fusion Help: Design: Solid / Mirrors and patterns / Create a geometric pattern | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-GEOMETRIC-PATTERN.htm> |
| HEM | Fusion Help: Design: Sheet Metal / Flanges / Hem reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-HEM-FLANGE.htm> |
| HOLE | Fusion Help: Design: Solid / Holes and threads / Hole reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-3A76B269-8C8D-437B-8F4A-85D0B2BBA492.htm> |
| INTERF | Fusion Help: Design: Solid / Analysis tools / Detect interferences and coincident faces | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INTERFERENCE.htm> |
| JOIN | Fusion Help: Design: Sheet Metal / Join by Bend / Join by bend reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-JOIN-BY-BEND.htm> |
| JOINTS | Fusion Help: Design: Assemblies / Assembly relationships / Joint types | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/GUID-8818AE31-958A-4A59-989B-9875A174C67A.htm> |
| LFLANGE | Fusion Help: Design: Sheet Metal / Flanges / Lofted flange reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-LOFTED-FLANGE.htm> |
| LIMITS | Fusion Help: Design: Assemblies / Assembly relationships / Joint Motion Limits | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/GUID-543C82D9-F1E8-42B3-9C34-31BB108AFAA3.htm> |
| LIP | Fusion Help: Design: Solid / Solids from sketches / Create a lip and groove | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-LIP.htm> |
| LOFT | Fusion Help: Design: Solid / Solids from sketches / Loft reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-EC6CECCD-55C1-4B08-95E4-5B1EEDE78D07.htm> |
| MANAGE | Fusion Manage | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/FUSION-MANAGE.htm> |
| MCONN | Fusion Help: Machine Connect / Machine Connect | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-MachineConnectivity/files/MACHINE-CONNECT-CONCEPT.html> |
| MCPC | Autodesk Fusion Data MCP server | official help | <https://help.autodesk.com/cloudhelp/ENU/ADSKMCP-FusionCloudMcp/files/ADSKMCP_FusionCloudMcp_autodesk_fusion_data_mcp_server_html.html> |
| MCPD | Autodesk Fusion desktop MCP server | official help | <https://help.autodesk.com/cloudhelp/ENU/ADSKMCP-FusionDesktopMcp/files/ADSKMCP_FusionDesktopMcp_autodesk_fusion_mcp_server_html.html> |
| MCPO | Fusion MCP overview | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-MCP/files/FMCP-OVERVIEW.htm> |
| MESHC | Fusion Help: Design: Mesh / Mesh creation / Insert a mesh body | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-INSERT-MESH.htm> |
| MESHSET | Fusion Help: Simulation / Meshes / Mesh Settings dialog | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-6DFF3995-E770-4ACD-AE93-B15BC96ABC7E.htm> |
| MIRROR | Fusion Help: Design: Solid / Mirrors and patterns / Mirror reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-MIRROR-DIALOG.htm> |
| MODAL | Fusion Help: Simulation / Study types / Modal frequencies / Modal frequencies theory | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-AAD5CB04-DE0D-4F11-B9BC-927DB2F6201A.htm> |
| MOLD | Fusion Help: Simulation / Study types / Plastic injection molding / Injection molding setup | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-FIM-NEW-STUDY-TSK.htm> |
| MSTUDY | Fusion Help: Design: Assemblies / Motion studies / Motion Study reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/GUID-6FEC8081-9E93-4A5F-B31E-8B7AA86790F6.htm> |
| NC | Fusion Help: Manufacture / Concepts / NC code and documentation / NC Programs | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-NC-PROGRAM-OVERVIEW.htm> |
| NONLIN | Fusion Help: Simulation / Study types / Nonlinear static stress / Nonlinear static stress theoretical background | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-FB34EA0E-86C6-4896-9926-23D9636DD996.htm> |
| OFFLINE | Fusion Help: Designs / Work offline | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/ASM-FUSION-OFFLINE-MODE.htm> |
| OFFSET | Fusion Help: Design: Surface / Surfaces from existing geometry / Create an offset surface | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-OFFSET.htm> |
| PALETTE | Fusion Help: Programming Interface / Fusion API Reference Manual / Design (core & fusion) / Palettes | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/core_Palettes.htm> |
| PARAM | Fusion Help: Design: Solid / Parameters / Parameters reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-76272551-3275-46C4-AE4D-10D58B408C20.htm> |
| PATCH | Fusion Help: Design: Surface / Surfaces from existing geometry / Patch open areas on a surface body | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-PATCH.htm> |
| PATTERN | Fusion Help: Design: Solid / Mirrors and patterns / Pattern reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-PATTERN.htm> |
| PIPE | Fusion Help: Design: Solid / Solid primitives / Create a solid pipe | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-PIPE-SOLID.htm> |
| POST | Fusion Help: Manufacture / Concepts / NC code and documentation / Post processing | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-POST-PROCESSING-OVERVIEW.htm> |
| PRESS | Fusion Help: Design: Solid / Modify solids / Create solids with Press Pull | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-02F9ADA3-7556-42A9-8AD1-552728D537AB.htm> |
| PRINT | Fusion Help: Design: Solid / Make tools / 3D print a design | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-3D-PRINT.htm> |
| PY | Fusion Help: Programming Interface / Fusion API User's Manual / Python Specific Issues | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/PythonSpecific_UM.htm> |
| QS | Fusion Help: Simulation / Study types / Quasi-static event simulation / Theoretical background | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-QUASiSTATIC-THEORY-CONCEPT.htm> |
| RCLOUD | Fusion Help: Render / Rendering in the cloud / Cloud render settings reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/RND-RENDER-CLOUD-REF.htm> |
| REL | Release notes (2026) | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-ReleaseNotes/files/FIC-REL-NOTES-INC.htm> |
| RENDER | Fusion Help: Render / Environmental lighting / Set the lighting, background, and camera in your render | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/GUID-5646B2CB-0156-431C-B642-BCFEBEA5722B.htm> |
| REPAIR | Fusion Help: Design: Mesh / Mesh preparation / Repair a mesh body | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-REPAIR.htm> |
| REST | Fusion Help: Design: Solid / Solids from sketches / Create a rest | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REST.htm> |
| REVOLVE | Fusion Help: Design: Solid / Solids from sketches / Revolve reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-D74BB28A-9570-43AD-97A4-E094021C036B.htm> |
| RIB | Fusion Help: Design: Solid / Solids from sketches / Rib reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-RIB.htm> |
| RIP | Fusion Help: Design: Sheet Metal / Rip / Create a sheet metal rip | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-RIP.htm> |
| RLOCAL | Fusion Help: Render / Rendering locally / Local render settings reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/RND-RENDER-LOCAL-REF.htm> |
| RULED | Fusion Help: Design: Surface / Surfaces from existing geometry / Create a ruled surface body | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-RULED.htm> |
| SCRIPTS | Fusion Help: Programming Interface / Fusion API User's Manual / Creating Scripts and Add-Ins | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/WritingDebugging_UM.htm> |
| SELSET | Fusion Help: Design: Solid / Selection / Create selection sets | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SELECTION-SETS.htm> |
| SETUP | Fusion Help: Manufacture / Setups | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID-AC4E6A7A-6A9A-45F3-9CEE-AC6BA29AB49A.htm> |
| SFC | Fusion Help: Design: Surface / Surface overview | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/GUID-B1A3AD96-A19E-4A7E-A5A3-27327A4E074B.htm> |
| SHAPE | Fusion Help: Simulation / Study types / Shape optimization / Shape optimization setup | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-SHAPE-OP.htm> |
| SHARE | Fusion Help: Designs / Collaborate on designs / Share designs | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/ASM-SHARE-DESIGN.htm> |
| SI | Fusion Help: Electronics / Analysis tools / Simulate / PCB simulation tools / Signal integrity | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-SIGNAL-INTEGRITY-CPT.htm> |
| SK3D | Fusion Help: Design: Sketch / Sketches / Supported 3D sketch constraints | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-REF-3D-SKETCH-SUPPORTED-CONSTRAINT.htm> |
| SKETCH | Fusion Help: Design: Sketch / Sketch overview | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/GUID-91E892FC-BE5D-4AAB-A823-61BFF7A7B663.htm> |
| SKPAL | Fusion Help: Design: Sketch / Sketches / Sketch Palette dialog | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/GUID-4183A4B7-E002-4396-AD5A-7FF3C8B2F33A.htm> |
| SMCONV | Fusion Help: Design: Sheet Metal / Components / Convert to Sheet Metal reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-CONVERT.htm> |
| SMRULE | Fusion Help: Design: Sheet Metal / Rules / Sheet metal rule reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-RULES-REF.htm> |
| SNAP | Fusion Help: Design: Solid / Solids from sketches / Create a snap fit | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SNAP-FIT.htm> |
| SOLVE | Fusion Help: Simulation / Solve | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-SOLVE-CONCEPT.htm> |
| SPICE | Fusion Help: Electronics / Analysis tools / Simulate / SPICE simulation | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECAD-SIM-SPICE-CPT.htm> |
| STATIC | Fusion Help: Simulation / Study types / Static stress / Theoretical background | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-FF449A93-D4A2-4921-A82F-03ED9A4EBB48.htm> |
| STATS | Fusion Help: Manufacture / Additive / Simulating builds / Statistics / Display print statistics for an additive FFF, MPBF, or eBeam print | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-AM-HOW-TO-DISPLAY-PRINT-STATISTICS.htm> |
| STITCH | Fusion Help: Design: Surface / Modify tools for surface bodies / Stitch surface bodies | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-STITCH.htm> |
| SWEEP | Fusion Help: Design: Solid / Solids from sketches / Sweep reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-SWEEP.htm> |
| SYSM | Fusion Help: System Modeler / Overview | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-System-Modeler/files/SYSM-OVERVIEW.htm> |
| TBREP | Fusion Help: Programming Interface / Fusion API Reference Manual / Design (core & fusion) / TemporaryBRepManager | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/fusion_TemporaryBRepManager.htm> |
| TEMPL | Fusion Help: Drawing / Templates | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-7D66F0CF-97BD-4EFB-9EB2-37CF89F76C56.htm> |
| TESS | Fusion Help: Design: Mesh / Mesh creation / Convert a solid body to a mesh body | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-TESSELLATE.htm> |
| THERM | Fusion Help: Simulation / Study types / Thermal / Thermal analysis theory | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-7C359F2A-093D-43D0-957D-D38C5BF19733.htm> |
| THREAD | Fusion Help: Design: Solid / Holes and threads / Thread reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-C37E8172-DE94-4EB0-AFE3-9D3172328441.htm> |
| TIMELINE | Fusion Help: Designs / Modeling mode and timeline / Use the Timeline | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/ASM-USE-TIMELINE.htm> |
| TOC | Fusion help table of contents (JSON) | official help | <https://help.autodesk.com/view/fusion360/ENU/data/toctree.json> |
| TOKAI | Tokens for AI capabilities | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-CloudCredits/files/AI-CAPABILITIES-TKNS.htm> |
| TOKENS | Fusion tokens (cloud credits) | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-CloudCredits/files/CC-CLOUD-CREDIT.htm> |
| TOKGEN | Token costs: generative design | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-CloudCredits/files/GUID-EB3D2326-6BBC-404E-91BF-AF6601E15606.htm> |
| TOKSIM | Token costs: simulation | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-CloudCredits/files/GUID-97268379-A0C4-4426-8929-2FB3F3FB439C.htm> |
| TRIM | Fusion Help: Design: Surface / Modify tools for surface bodies / Trim a surface body | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-TRIM.htm> |
| UNFOLD | Fusion Help: Design: Sheet Metal / Unfold / Unfold sheet metal bodies | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/GUID-5125C823-D9CC-4086-93E0-8A2D6EB5E55B.htm> |
| UNITS | Fusion Help: Programming Interface / Fusion API User's Manual / Units in Fusion | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/Units_UM.htm> |
| UNSTITCH | Fusion Help: Design: Surface / Modify tools for surface bodies / Unstitch faces | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-UNSTITCH.htm> |
| UNTRIM | Fusion Help: Design: Surface / Modify tools for surface bodies / Untrim a surface body | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-UNTRIM.htm> |
| VIDEO | Fusion Help: Animation / Share your animation / Publish documents | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/GUID-5C687D49-7714-469F-A8CA-FA0C5A89F823.htm> |
| WEB | Fusion Help: Design: Solid / Solids from sketches / Web reference | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-WEB.htm> |
| XDES | Design Extension | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-PRODUCT-DESIGN.htm> |
| XMFG | Manufacturing Extension | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-MANUFACTURING.htm> |
| XSI | Signal Integrity Extension | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIGNAL-INTEGRITY.htm> |
| XSIM | Simulation Extension | official help | <https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm> |

### 28.3 Other official pages

| Key | Title | Type | URL |
|---|---|---|---|
| AUP | Autodesk Acceptable Use Policy (read as a search-engine extract) | search extract of an official page | <https://www.autodesk.com/company/terms-of-use/en/acceptable-use> |
| BINCODE | RustSec advisory RUSTSEC-2025-0141: bincode unmaintained | search extract of an official page | <https://rustsec.org/advisories/RUSTSEC-2025-0141> |
| CCX | CalculiX home page (GPL) | official-web | <https://www.calculix.de/> |
| GMSH | Gmsh licence | official-web | <https://gmsh.info/LICENSE.txt> |
| NGSPICE | ngspice FAQ (modified BSD) | official-web | <https://ngspice.sourceforge.io/faq.html> |
| OCAF | Open CASCADE Technology: OCAF user guide (topological naming) | search extract of an official page | <https://dev.opencascade.org/doc/overview/html/occt_user_guides__ocaf.html> |
| PLAN1 | Autodesk support article: Autodesk Fusion plan changes (page returned HTTP 403 to automated fetch; only a search-engine extract was read) | search extract of an official page | <https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Autodesk-Fusion-plan-changes.html> |
| TETGEN | TetGen home page (AGPLv3 from 1.5) | official-web | <https://wias-berlin.de/software/index.jsp?id=TetGen&lang=1> |

### 28.4 Repositories and registries

| Key | Title | Type | URL |
|---|---|---|---|
| CRATES | crates.io API (versions, licences, dates) | registry | <https://crates.io/> |
| GH | GitHub REST API (stars, licence, last push, archived flag) | repository | <https://docs.github.com/rest> |
| OCCT | Open CASCADE Technology repository (LGPL-2.1 with exception) | repository | <https://github.com/Open-Cascade-SAS/OCCT> |
| USDBREP | NVIDIA USD BRep and SMLib kernel (Apache-2.0) | repository | <https://github.com/NVIDIA-Omniverse/usd-brep> |

### 28.5 Third-party and community

| Key | Title | Type | URL |
|---|---|---|---|
| ASMW | Wikipedia: ShapeManager | third-party | <https://en.wikipedia.org/wiki/ShapeManager> |
| C3TM | CONSTRUCT 3 US trademark record, serial 87110080 | search extract of a third-party page | <https://trademarks.justia.com/871/10/construct-87110080.html> |
| FCTNP | FreeCAD wiki: Topological naming problem (read as a search extract) | community | <https://wiki.freecad.org/Topological_naming_problem> |
| PLAN2 | FunctionalCAD: Fusion 360 pricing guide, updated 2026-11-26 | third-party | <https://functionalcad.com/fusion-360-pricing/> |
| TPAT | US patent 7,274,364 (T-splines), Google Patents | third-party | <https://patents.google.com/patent/US7274364> |

### 28.6 Repositories and packages consulted

GitHub: <https://github.com/ricosjp/truck>, <https://github.com/hannobraun/fornjot>, <https://github.com/bschwind/opencascade-rs>, <https://github.com/Open-Cascade-SAS/OCCT>, <https://github.com/elalish/manifold>, <https://github.com/andymai/brepkit>, <https://github.com/virtualritz/monstertruck>, <https://github.com/cadmpeg/cadmpeg>, <https://github.com/gilbertorconde/ogeom-rs>, <https://github.com/larsbrubaker/manifold-rust>, <https://github.com/lzpel/cadrum>, <https://github.com/mattatz/curvo>, <https://github.com/komietty/boolmesh>, <https://github.com/KittyCAD/ezpz>, <https://github.com/solvespace/solvespace>, <https://github.com/FreeCAD/FreeCAD>, <https://github.com/muni-works/vcad>, <https://github.com/timschmidt/csgrs>, <https://github.com/elgar328/step-io>, <https://github.com/hakanaktt/acadrust>, <https://github.com/emilk/egui>, <https://github.com/gfx-rs/wgpu>, <https://github.com/NVIDIA-Omniverse/usd-brep>, <https://github.com/prusa3d/PrusaSlicer>, <https://github.com/OrcaSlicer/OrcaSlicer>, <https://github.com/Ultimaker/CuraEngine>, <https://github.com/aewallin/opencamlib>, <https://github.com/Dhondtguido/CalculiX>, <https://github.com/RenderKit/embree>, <https://github.com/RenderKit/oidn>, <https://github.com/LibreDWG/libredwg>, <https://github.com/KiCad/kicad-source-mirror>, <https://github.com/NGSolve/netgen>, <https://github.com/MmgTools/mmg>, <https://github.com/wildmeshing/fTetWild>, <https://github.com/mfem/mfem>.

crates.io pages follow the pattern `https://crates.io/crates/<name>` for every crate named in §21.


<!-- reference link definitions -->
[ACCESS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-WAYS-TO-ACCESS.htm
[ADDTUT]: https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TUT-ADDITIVE-FFF.htm
[ADDWF]: https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-AM-WORKFLOW-PREPARE-PARTS-FOR-ADDITIVE-MANUFACTURE.htm
[ANIM]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/GUID-25E6D2E0-8057-4BFF-93B3-E7AEE2C4404A.htm
[API]: #28-complete-source-bibliography
[ASMG]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-ASSEMBLIES.htm
[ASMW]: https://en.wikipedia.org/wiki/ShapeManager
[AUP]: https://www.autodesk.com/company/terms-of-use/en/acceptable-use
[AUTOC]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-AUTO-CONSTRAIN.htm
[AUTOM]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-AM-BEST-PRACTICES.htm
[AUTOR]: https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-AUTOROUTE-REF.htm
[BASEF]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-BASE-FEATURE.htm
[BASICS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/BasicConcepts_UM.htm
[BFILL]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-575E005F-8D01-40C6-8399-602D6B196ED4.htm
[BINCODE]: https://rustsec.org/advisories/RUSTSEC-2025-0141
[BOM]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/ASM-BOM-SHARE-EXPORT.htm
[BOSS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-BOSS.htm
[BUCK]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-12BA41E2-6574-4AEE-A5C5-9C5CE33FD36C.htm
[C3TM]: https://trademarks.justia.com/871/10/construct-87110080.html
[CCX]: https://www.calculix.de/
[CHAMFER]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-CHAMFER.htm
[COIL]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-COIL.htm
[COLLAB]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/TC-COLLAB-EDIT.htm
[COMBINE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-COMBINE.htm
[CONFIG]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Configurations/files/CFG-OVERVIEW.htm
[CONTACT]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-NEW-CONTACT-SET.htm
[CONTYPE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-CONTACT-TYPES-CPT.htm
[CORNER]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-CORNER-CLOSURE.htm
[CPP]: https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/CPPSpecific_UM.htm
[CRATES]: https://crates.io/
[CUSTOMF]: https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/CustomFeatures_UM.htm
[DRAFT]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-DRAFT.htm
[DWG]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-A476C8D8-1EE2-4AA1-9A97-88DB74A4E837.htm
[DYN]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-8329D22A-3FAD-4A20-B330-2D9522FF76F4.htm
[ECOOL]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-ECOOLING-OVERVIEW-TASK.htm
[EDITF]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-EDIT-FACE.htm
[EIP]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm
[EMBOSS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-EMBOSS.htm
[EVENTS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/Events_UM.htm
[EXPORT]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/ASM-EXPORT-DESIGN.htm
[EXTEND]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-EXTEND.htm
[EXTRUDE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-EXTRUDE.htm
[FCTNP]: https://wiki.freecad.org/Topological_naming_problem
[FILLET]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-FILLET.htm
[FINDF]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-F5985EAE-1B4E-4F2D-8A5E-F6CCBC39CAA5.htm
[FLANGE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-BASE-EDGE-CONTOUR-FLANGE.htm
[FLAT]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/GUID-7EBD9424-C264-4B0B-9655-811454A922E9.htm
[FORMATS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/TPD-SUPPORTED-FILE-FORMATS.htm
[FULLY]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-FULLY-DEFINE-CONSTRAIN-SKETCH.htm
[GENDES]: https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-OVERVIEW.htm
[GEOPAT]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-GEOMETRIC-PATTERN.htm
[GH]: https://docs.github.com/rest
[GMSH]: https://gmsh.info/LICENSE.txt
[HEM]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-HEM-FLANGE.htm
[HOLE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-3A76B269-8C8D-437B-8F4A-85D0B2BBA492.htm
[INST]: #28-complete-source-bibliography
[INTERF]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INTERFERENCE.htm
[JOIN]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-JOIN-BY-BEND.htm
[JOINTS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/GUID-8818AE31-958A-4A59-989B-9875A174C67A.htm
[LFLANGE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-LOFTED-FLANGE.htm
[LIMITS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/GUID-543C82D9-F1E8-42B3-9C34-31BB108AFAA3.htm
[LIP]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-LIP.htm
[LOFT]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-EC6CECCD-55C1-4B08-95E4-5B1EEDE78D07.htm
[MANAGE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/FUSION-MANAGE.htm
[MCONN]: https://help.autodesk.com/cloudhelp/ENU/Fusion-MachineConnectivity/files/MACHINE-CONNECT-CONCEPT.html
[MCPC]: https://help.autodesk.com/cloudhelp/ENU/ADSKMCP-FusionCloudMcp/files/ADSKMCP_FusionCloudMcp_autodesk_fusion_data_mcp_server_html.html
[MCPD]: https://help.autodesk.com/cloudhelp/ENU/ADSKMCP-FusionDesktopMcp/files/ADSKMCP_FusionDesktopMcp_autodesk_fusion_mcp_server_html.html
[MCPL]: #28-complete-source-bibliography
[MCPO]: https://help.autodesk.com/cloudhelp/ENU/Fusion-MCP/files/FMCP-OVERVIEW.htm
[MESHC]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-INSERT-MESH.htm
[MESHSET]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-6DFF3995-E770-4ACD-AE93-B15BC96ABC7E.htm
[MIRROR]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-MIRROR-DIALOG.htm
[MODAL]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-AAD5CB04-DE0D-4F11-B9BC-927DB2F6201A.htm
[MOLD]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-FIM-NEW-STUDY-TSK.htm
[MSTUDY]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/GUID-6FEC8081-9E93-4A5F-B31E-8B7AA86790F6.htm
[NC]: https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-NC-PROGRAM-OVERVIEW.htm
[NGSPICE]: https://ngspice.sourceforge.io/faq.html
[NONLIN]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-FB34EA0E-86C6-4896-9926-23D9636DD996.htm
[OCAF]: https://dev.opencascade.org/doc/overview/html/occt_user_guides__ocaf.html
[OCCT]: https://github.com/Open-Cascade-SAS/OCCT
[OFFLINE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/ASM-FUSION-OFFLINE-MODE.htm
[OFFSET]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-OFFSET.htm
[PALETTE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/core_Palettes.htm
[PARAM]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-76272551-3275-46C4-AE4D-10D58B408C20.htm
[PATCH]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-PATCH.htm
[PATTERN]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-PATTERN.htm
[PIPE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-PIPE-SOLID.htm
[PLAN1]: https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Autodesk-Fusion-plan-changes.html
[PLAN2]: https://functionalcad.com/fusion-360-pricing/
[POST]: https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-POST-PROCESSING-OVERVIEW.htm
[PRESS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-02F9ADA3-7556-42A9-8AD1-552728D537AB.htm
[PRINT]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-3D-PRINT.htm
[PY]: https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/PythonSpecific_UM.htm
[QS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-QUASiSTATIC-THEORY-CONCEPT.htm
[RCLOUD]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/RND-RENDER-CLOUD-REF.htm
[REAL]: #28-complete-source-bibliography
[REF]: #28-complete-source-bibliography
[REL]: https://help.autodesk.com/cloudhelp/ENU/Fusion-ReleaseNotes/files/FIC-REL-NOTES-INC.htm
[RENDER]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/GUID-5646B2CB-0156-431C-B642-BCFEBEA5722B.htm
[REPAIR]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-REPAIR.htm
[REST]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REST.htm
[REVOLVE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-D74BB28A-9570-43AD-97A4-E094021C036B.htm
[RIB]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-RIB.htm
[RIP]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-RIP.htm
[RLOCAL]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/RND-RENDER-LOCAL-REF.htm
[RULED]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-RULED.htm
[SCRIPTS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/WritingDebugging_UM.htm
[SELSET]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SELECTION-SETS.htm
[SETUP]: https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID-AC4E6A7A-6A9A-45F3-9CEE-AC6BA29AB49A.htm
[SFC]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/GUID-B1A3AD96-A19E-4A7E-A5A3-27327A4E074B.htm
[SHAPE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-SHAPE-OP.htm
[SHARE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/ASM-SHARE-DESIGN.htm
[SI]: https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-SIGNAL-INTEGRITY-CPT.htm
[SK3D]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-REF-3D-SKETCH-SUPPORTED-CONSTRAINT.htm
[SKETCH]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/GUID-91E892FC-BE5D-4AAB-A823-61BFF7A7B663.htm
[SKPAL]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/GUID-4183A4B7-E002-4396-AD5A-7FF3C8B2F33A.htm
[SMCONV]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-REF-CONVERT.htm
[SMRULE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-RULES-REF.htm
[SNAP]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SNAP-FIT.htm
[SOLVE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-SOLVE-CONCEPT.htm
[SPICE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECAD-SIM-SPICE-CPT.htm
[STATIC]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-FF449A93-D4A2-4921-A82F-03ED9A4EBB48.htm
[STATS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-AM-HOW-TO-DISPLAY-PRINT-STATISTICS.htm
[STITCH]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-STITCH.htm
[SWEEP]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-SWEEP.htm
[SYSM]: https://help.autodesk.com/cloudhelp/ENU/Fusion-System-Modeler/files/SYSM-OVERVIEW.htm
[TBREP]: https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/fusion_TemporaryBRepManager.htm
[TEMPL]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-7D66F0CF-97BD-4EFB-9EB2-37CF89F76C56.htm
[TESS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-TESSELLATE.htm
[TETGEN]: https://wias-berlin.de/software/index.jsp?id=TetGen&lang=1
[THERM]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-7C359F2A-093D-43D0-957D-D38C5BF19733.htm
[THREAD]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-C37E8172-DE94-4EB0-AFE3-9D3172328441.htm
[TIMELINE]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Designs/files/ASM-USE-TIMELINE.htm
[TOC]: https://help.autodesk.com/view/fusion360/ENU/data/toctree.json
[TOKAI]: https://help.autodesk.com/cloudhelp/ENU/Fusion-CloudCredits/files/AI-CAPABILITIES-TKNS.htm
[TOKENS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-CloudCredits/files/CC-CLOUD-CREDIT.htm
[TOKGEN]: https://help.autodesk.com/cloudhelp/ENU/Fusion-CloudCredits/files/GUID-EB3D2326-6BBC-404E-91BF-AF6601E15606.htm
[TOKSIM]: https://help.autodesk.com/cloudhelp/ENU/Fusion-CloudCredits/files/GUID-97268379-A0C4-4426-8929-2FB3F3FB439C.htm
[TPAT]: https://patents.google.com/patent/US7274364
[TRIM]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-TRIM.htm
[UI]: #28-complete-source-bibliography
[UNFOLD]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/GUID-5125C823-D9CC-4086-93E0-8A2D6EB5E55B.htm
[UNITS]: https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/Units_UM.htm
[UNSTITCH]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-UNSTITCH.htm
[UNTRIM]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-UNTRIM.htm
[USDBREP]: https://github.com/NVIDIA-Omniverse/usd-brep
[VIDEO]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/GUID-5C687D49-7714-469F-A8CA-FA0C5A89F823.htm
[WEB]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-WEB.htm
[XDES]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-PRODUCT-DESIGN.htm
[XMFG]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-MANUFACTURING.htm
[XSI]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIGNAL-INTEGRITY.htm
[XSIM]: https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm
