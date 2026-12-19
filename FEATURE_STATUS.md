# Feature status

Every feature in the research matrix (`docs/research/CONSTRUCT_FUSION_RESEARCH.md` §23, 169 rows) has exactly one status here.
Statuses are from a fixed list: Not started · Research required · Architecture designed · In development · Implemented · Tested · Validated against reference · Partially supported · Unsupported · Blocked.

* **Tested** means automated tests in this repository exercise it, usually against an analytic answer (see TESTING.md).
* **Implemented** means it works and was checked by hand (for UI: real screenshots), without an automated test.
* **Partially supported** means a useful subset works; the note says what is missing.
* Nothing is **Validated against reference** yet: no comparison with Autodesk Fusion has been run (see MCP_CAPABILITIES.md).

Last updated 2026-12-18, Construct 0.1.0.

## Summary

* Tested: 63
* Partially supported: 57
* Not started: 42
* Implemented: 5
* Unsupported: 2

## Foundation

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| FND-01 | B-Rep topology and geometry core | 1 | Critical | **Tested** | ogeom 0.24.3 B-rep behind the `KernelSession` trait (construct-geom). Kernel tests + 12/12 bake-off cases with analytic answers. |
| FND-02 | Boolean operations | 1 | Critical | **Tested** | Join/cut/intersect via ogeom; bake-off coplanar/tangent cases and engine tests (`cut_join_shell_and_rollback`, `chamfer_combine_…`). |
| FND-03 | Tolerant modeling and healing | 1 | Critical | **Partially supported** | Mesh side only: weld + orientation repair in construct-mesh (tested). B-rep stitch/heal is not exposed yet. |
| FND-04 | Tessellation for display and export | 1 | Critical | **Tested** | Kernel tessellation with chord/angle tolerance; exported meshes are watertight and within 0.5 % volume (io roundtrip test). |
| FND-05 | Units system | 1 | Critical | **Tested** | mm/cm/m/in/ft, angle and dimensional analysis in construct-params; document units; inch documents tested. |
| FND-06 | Parameters and expressions | 1 | Critical | **Tested** | Named parameters, expressions with units and functions, cycle detection, CSV; used in every feature field. |
| FND-07 | Document and object model | 1 | Critical | **Tested** | `Document` + `FeatureKind` + serde-tagged `Command`s; JSON round-trip test is lossless. |
| FND-08 | Persistent entity identity | 1 | Critical | **Tested** | Lineage-based face/edge names with hint fallback; `fillet_reference_survives_upstream_edit` test. |
| FND-09 | Undo, redo, transactions | 1 | Critical | **Tested** | Snapshot `History` with labelled undo/redo; used by the app and tests. |
| FND-10 | 3D viewport and navigation | 1 | Critical | **Implemented** | wgpu viewport (MSAA 4, depth), orbit/pan/zoom, standard views, ortho/persp, fit. Verified by real screenshots (docs/screenshots); camera unit test. |
| FND-11 | Selection system and filters | 1 | Critical | **Partially supported** | Face/edge/body picking with hover highlight and occlusion test (tested on a real body). Window selection (left-drag right: wholly inside) and crossing selection (left-drag left: anything touched) of bodies, faces or edges, judged by display-mesh vertices (tested: one of two cubes, its 6 faces and 12 edges, half-window vs crossing). SELECT dropdown: body or face/edge priority, body/face/edge filters, left-drag window or orbit; saved. No freeform/paint selection, no sketch or feature filters, no select-through. |

## Sketch

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| SK-01 | Sketch creation on plane or face | 1 | Critical | **Tested** | Sketch on origin planes, construction planes and planar faces; face-sketch test. |
| SK-02 | Curve tools | 1 | Critical | **Partially supported** | Line, rectangle, centre rectangle, circle, 3-point circle, centre arc, 3-point arc, regular polygon, slot, point, fit-point spline (open or closed) and ellipse; fillet, chamfer, trim, break, offset (tested in construct-sketch `tools`). Splines are exact interpolating cubic B-splines (chord-length, C2, closed ones smooth across the seam) and ellipses exact rational quadratics, passed to the kernel as NURBS edges (tested: through every fit point, ellipse equation to 1e-12, extruded ellipse = pi a b h, closed-spline and spline-arch volumes). Splines follow their points when constraints or drags move them. No control-point splines, conics, elliptical arcs or extend; trim, break and offset refuse splines and ellipses; no tangency handles on fit points. |
| SK-03 | Geometric constraints | 1 | Critical | **Tested** | Coincident, on-curve, horizontal, vertical, parallel, perpendicular, tangent, equal, midpoint, concentric, symmetric, fix. |
| SK-04 | Dimensions | 1 | Critical | **Tested** | Length, distance, radius/diameter, angle — each an expression; edit-in-place in the app. |
| SK-05 | Constraint solving and definition state | 1 | Critical | **Tested** | Levenberg–Marquardt solver, DOF count, conflicting constraints named, redundancy count, drag solving. |
| SK-06 | AutoConstrain | 3 | Optional | **Tested** | While drawing: auto horizontal/vertical and endpoint snapping. AutoConstrain command (sketch panel): adds the relations a drawing nearly has (joined ends within 0.5 mm, horizontal/vertical, tangent line-arc joins, equal radii, parallel, perpendicular within 1 degree), each kept only when the solver confirms it removes a degree of freedom without conflict or redundancy (tested: a crooked hand-drawn loop is closed and squared to 4 DOF; a second run adds nothing; a line run into an arc end becomes tangent). Tangency at a shared or coincident end is solved as square-to-radius, well conditioned there. Tolerances fixed (not user-set yet). |
| SK-07 | Projected and included geometry | 2 | Essential | **Tested** | Project body edges or whole face outlines into a sketch; exact lines, arcs and circles via the kernel's plane projection (other curves as chains), kept on the sketch feature and recomputed so they follow the model (tested: hole outline, parameter change, JSON round trip). Projected geometry is fixed and forms profiles; it cannot yet carry sketch constraints. No intersect/include-3D modes. |
| SK-08 | Sketch patterns and mirror | 2 | Important | **Tested** | Mirror curves about a line (with Symmetric constraints), circular and rectangular sketch patterns (tested). |

## Construction, components and timeline

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| CP-04 | Construction planes, axes, points and UCS | 1 | Critical | **Tested** | Construction planes: offset, through three points, at an angle about an axis, midplane of parallel planes or bisector of meeting ones, tangent to a cylinder, square to a path at a fraction along it; construction axes: two points, along an edge/axis, where two planes meet, through a cylinder/cone/sphere/torus face, normal to a flat face; all usable by features (tested). Drawn as translucent squares and lines sized to the model, listed in the browser's Construction folder with show/hide. No construction points. |
| CP-01 | Components, bodies and occurrences | 1 | Critical | **Partially supported** | Bodies with names, visibility, colour; components group bodies (name, part number): joints and assembly constraints move the whole component, and the BOM counts a component as one part, identical components as quantity (tested). CLI 'construct component', MCP set_components. No nested components, occurrences/instancing or external references yet. |
| CP-02 | Timeline and dependency recompute | 2 | Critical | **Tested** | Ordered timeline, suppress, rollback, reorder, cascade delete, incremental recompute with prefix reuse; failures don't stop later features. |
| CP-03 | Derive and external references | 4 | Important | **Partially supported** | Derive: another Construct design embedded as a copy and recomputed in its own engine, its solids (all or by name) brought across as exact B-rep via STEP, modelled on like any body, nested derives (8 deep), refresh from the source path (tested: volumes, body filter, a cut on a derived body, update after a source parameter change, two-level nesting, missing copy). CLI derive/--update, app File menu. No live link or change notification, parameters/sketches not derived, no placement on derive. |
| CP-05 | Configurations | 7 | Advanced | **Partially supported** | Configurations: named sets of parameter expressions and feature suppression; capture from the current state, apply in one undoable command, validated (unknown params/features, duplicate names refused), saved with the document (tested). CLI 'construct config', app Parameters window, MCP. No configuration table, per-configuration materials/appearances or joints. |
| CP-06 | Configuration rules | 7 | Optional | **Not started** |  |
| CP-07 | System Modeler and AutoTimeline | 7 | Optional | **Not started** |  |
| CP-08 | Bill of materials and properties | 4 | Important | **Partially supported** | BOM rows per component or loose solid, identical parts counted together, material and mass; CSV, CLI, MCP, drawing parts list with balloons (tested). Part numbers stored on components; no custom properties table. |
| CP-09 | Materials and appearances library | 2 | Essential | **Partially supported** | Per-body colour, and a physical-material library (23 materials with densities) for mass. No appearance/texture library. |

## Solid modelling

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| SO-01 | Extrude | 2 | Critical | **Tested** | One side, symmetric, two sides, to a face (parametric: follows the target); new/join/cut/intersect; taper angle (tested); flat faces as profiles without a sketch (`extrude_and_revolve_faces`). No thin extrude. |
| SO-02 | Revolve | 2 | Critical | **Tested** | Revolve about origin axes, sketch lines or edges; ring volume matches analytic; flat faces as profiles (tested). |
| SO-03 | Sweep | 2 | Essential | **Tested** | Profile along a chain of sketch lines/arcs (ogeom pipe shell); volume matches Pappus within 1e-4 (`loft_sweep_coil_thread_features`). No guide rails, twist or scaling. |
| SO-04 | Loft | 3 | Essential | **Tested** | Ruled or smooth loft through 2+ single-profile sketches; ruled frustum volume exact. Outer loops only; no rails or centreline. |
| SO-05 | Rib and Web | 3 | Important | **Tested** | Rib from an open sketch chain grown until it meets the body (exact volume tested); Web makes every separate chain in the sketch its own rib in one feature (tested exact: two ribs dropped onto a plate, 2 x 30 x 15 each; the same lines as one Rib refused). |
| SO-06 | Emboss | 3 | Advanced | **Partially supported** | Text feature: single-stroke font embossed (join) or engraved (cut) on a plane or planar face (tested: emboss and engrave volumes match). Text only, flat faces only; no wrapping onto curved faces, no sketch profiles. |
| SO-07 | Hole | 2 | Essential | **Tested** | Simple, counterbore and countersink holes at sketch points, blind or through-all, drill-point tip; exact volume test. No tapped/cosmetic thread data or hole table. |
| SO-08 | Thread | 3 | Important | **Tested** | Modelled ISO metric thread on a cylindrical face (ogeom `make_thread`), right or left hand. No cosmetic threads or thread standards table. |
| SO-09 | Primitives | 2 | Essential | **Tested** | Box, cylinder, sphere, cone, torus with position on a plane and body operation. |
| SO-10 | Coil | 3 | Optional | **Tested** | Helical sweep of a profile about an axis in its sketch plane: pitch, turns, handedness; volume within 1e-3. No taper or spiral modes. |
| SO-11 | Pipe | 3 | Optional | **Tested** | Round pipe along sketch lines/arcs, solid or hollow; exact volume test. No square/triangular sections. |
| SO-12 | Fillet | 2 | Essential | **Tested** | Constant-radius edge fillet; variable radius running linearly from a start to an end radius along each edge or chain (tested: removed volume (1 - pi/4) L (r0^2 + r0 r1 + r1^2) / 3 within 1 %). No setback, rule or full-round fillets; no radius points along the edge in the app (the kernel supports them). |
| SO-13 | Chamfer | 2 | Essential | **Tested** | Equal distance, two distances and distance-angle chamfers with a flip to swap the faces (tested exact: 2 x 5 and 3 at 60 deg bevels on a cube edge, flipped centroid moves, same volume). Corners where three bevels meet use the kernel's facet. |
| SO-14 | Shell | 2 | Essential | **Tested** | Inward shell with removed faces; analytic volume test. |
| SO-15 | Draft | 3 | Important | **Tested** | Fixed-plane draft of chosen faces about a neutral plane, either pull direction; exact wedge volume. No parting-line draft. |
| SO-16 | Combine | 2 | Critical | **Tested** | Join/cut/intersect bodies, keep tools option (tested). |
| SO-17 | Split body, split face, silhouette split | 2 | Important | **Partially supported** | Split body by a plane or flat face, a surface of one or several faces, another solid, or a closed round face (which goes on past its ends). Tested against hand-worked volumes: an L-shaped wall, an arc wall, a pin as a solid and by its round face, a flat face of another body; a surface that stops inside the body or misses it is refused. Checked in the app by clicking. Split Face cuts faces along a sketch's curves carried onto them along the sketch normal, open chains edge to edge or closed curves inside (tested exact). No silhouette split; surfaces that fold back on themselves are refused, and Split Face takes sketch curves only. |
| SO-18 | Boundary fill | 3 | Advanced | **Implemented** | Boundary Fill (Design and Surface CREATE): tool bodies and planes (origin, construction or planar faces) split space into cells — the tools' insides, cut where they overlap or a plane crosses them, and empty pockets the tools and planes close off. Cells are numbered by centroid. The dialog lists them (inside or pocket, volume, centre); you tick them there or click numbered badges on the canvas. New Body makes a body per cell; Join, Cut or Intersect applies them to target bodies; Remove Tools. Tested exact: two overlapping cubes make three 4000 mm³ cells; a ring with planes at z 2 and 8 makes three slices and a 600 mm³ pocket (the open hole above and below is no cell); the pocket joined to the ring gives 8600 mm³; a missing cell number and removing a tool that is also the target are refused. Canvas badge clicks were replayed through the app. Surface (sheet) tools are refused; only solids bound cells. |
| SO-19 | Patterns | 2 | Essential | **Partially supported** | Rectangular (linear), circular and path patterns of bodies; Pattern on Path spaces copies by arc length along a sketch chain of lines, arcs, circles or splines, the whole way or a set distance, identical or turning with the path (tested exact: a quarter-turned block round a circle, cubes at 20/40/60 along a line, a distance past the end refused); Feature Pattern repeats the material an earlier feature added and removed (tested exact: 4 pockets + 3 bosses, follows count edits, refuses a feature that changed nothing). App, MCP. No face or path patterns, no per-instance suppression. |
| SO-20 | Mirror | 2 | Essential | **Partially supported** | Mirror bodies across planes; Feature Mirror mirrors the material an earlier feature added and removed (tested: pocket mirrored, exact volume, centroid back on the plane). App, MCP. No face mirror. |
| SO-21 | Scale, move, align | 2 | Essential | **Partially supported** | Move/rotate bodies; uniform scale about a point (tested, volume x k^3); non-uniform scale by X/Y/Z factors about a point, which turns analytic faces into exact NURBS (tested: a cylinder scaled (2, 1, 3) has volume x6 to 1e-4 and the elliptic extents; a box keeps its flat faces; zero factors refused). Align moves a body so one of its flat faces lands on a flat face of another body: mated or flush, centres together, with an offset and a turn about the normal (tested exact: cube on a plate, offset 2, flush, a side face turned 45 deg; a target on the same body refused). Align by edges, points or axes is not supported. |
| SO-22 | Press Pull, offset face, replace face, delete face | 3 | Essential | **Partially supported** | Press Pull / offset face and delete face with healing (tested). Replace Face puts a flat face of a solid on a surface body or on a face of any body; the sides are extended or cut back to meet it (tested exact: a slope through the solid and one above it, an arch, the level of another body's top with a leaning side; a surface below the whole solid and a face square to it are refused). Checked in the app by clicking, face first and tool first. Replace Face takes one flat face of a solid at a time, no round faces. |
| SO-23 | Thicken | 3 | Essential | **Tested** | Thicken one face or several touching faces (sewn) by a thickness, one side or both; new body/join/cut/intersect (tested: exact volumes, placement). Surface bodies cannot be thickened yet because Construct has no surface bodies. |

## Direct modelling

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| DI-01 | Direct modeling mode and base features | 3 | Important | **Partially supported** | Bake history (Design → Modify, `construct bake`): every feature is replaced by one exact STEP base feature of the current solids; parameters, colours and materials carry over; later features (press-pull, fillet, cut, move) edit the base; one undo step restores the history. Test: volumes kept, material kept, a cut on the base works, undo restores. No history-free mode that skips the timeline as you work, no base-feature edit container; components and studies that named old bodies must be re-pointed. |
| DI-02 | Find Features and Edit Face | 6 | Advanced | **Not started** |  |
| DI-03 | Automated Modeling | 7 | Optional | **Not started** |  |

## Surfaces

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| SF-01 | Surface extrude, revolve, sweep, loft, primitives | 3 | Essential | **Partially supported** | Surface extrude (one side or symmetric), surface revolve, surface loft (smooth or ruled, any number of sections) and surface sweep (rotation-minimizing) from open or closed sketch chains, as sheet bodies with per-segment face names (tested: areas exact against closed forms: frustum side, flat strip, cylinder, swept arc strip). No surface primitives yet. |
| SF-02 | Patch | 3 | Essential | **Partially supported** | Planar patch over closed sketch profiles, and Boundary Patch filling a loop of model edges (C0 tested: lid closes an open box into an exact 800 mm3 solid; G1 option wired, not separately verified). No interior guide points. |
| SF-03 | Ruled and boundary surfaces | 3 | Important | **Partially supported** | Ruled surfaces between sketch curve chains (Surface Loft, ruled; tested exact: frustum side and flat strip). No boundary surface from 4 edge curves with guide rails yet. |
| SF-04 | Trim, untrim, extend | 3 | Essential | **Partially supported** | Trim a surface with a plane (either side) or a solid body (outside or inside), areas tested exact. Extend grows a surface past free edges by a distance along the surface: Natural (the surface continues as itself) on planes, cylinders, cones, spheres, tori and B-spline patches; Tangent where the crossing direction is straight or the face is a B-spline (tested exact: strip +150 mm2, quarter cylinder round the circle and up its rulings, solids refused). Tangent across a curved analytic direction is refused with a message (not approximated). No trim by another surface or untrim. |
| SF-05 | Offset surface | 2 | Essential | **Partially supported** | Offset body: a whole solid grown or shrunk, with sharp (extended) or rounded joins (tested: exact 1698.44 / 512 / 1728 mm3 on a cube). No offset of surface faces. |
| SF-06 | Stitch, unstitch, reverse normal | 3 | Essential | **Tested** | Stitch with tolerance (closed result becomes a solid that booleans accept), Unstitch into one body per face (areas checked), Reverse Normal (tessellated normals checked to flip). |
| SF-07 | Surface analysis | 3 | Important | **Partially supported** | Curvature analysis per face from the kernel (principal curvatures on a grid, tightest radius; tested exact: cylinder -1/5 and 0, sphere -1/10 both ways, flat faces 0) and draft analysis against a pull direction from surface normals (tested: box walls 0, top/bottom +-90, cone side atan(1/2) to 0.001 deg). CLI 'construct surface', MCP surface_analysis. Zebra stripes in the viewport (Display settings or the navigation bar), checked by screenshot on an elliptic cylinder. Viewport Draft Analysis (pull +-X/Y/Z, threshold; green/yellow/red by the outward normal, checked by screenshot: cone wall green, box walls yellow, sphere underside red) and Curvature Map Analysis (colour by 1/r against a reference radius, estimated from the display mesh in the shader, so an indication only: sphere r 12 vs ref 10 green, torus tube r 4 red) in INSPECT, as in Fusion. No curvature-comb display. |

## Form (T-splines)

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| FM-01 | Form primitives and creation | 6 | Advanced | **Not started** | Needs a subdivision-surface kernel; none chosen. |
| FM-02 | Form editing | 6 | Advanced | **Not started** |  |

## Mesh

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| MS-01 | Mesh import and insert | 2 | Essential | **Tested** | STL (binary/ASCII), OBJ, 3MF imported as mesh bodies, embedded in the document; size limits on read. |
| MS-02 | Mesh repair | 3 | Important | **Tested** | Weld, degenerate/duplicate removal, consistent outward orientation, watertightness/component analysis, and hole filling (fan per boundary loop; tested: open cube closes to exactly 1000 mm3 and printable, open sphere cap closes, closed meshes untouched); as a Mesh Edit timeline feature (tested end-to-end from an imported STL). No remeshing. |
| MS-03 | Mesh edit | 4 | Important | **Partially supported** | Mesh Edit feature: Taubin smoothing (tested: noise spread cut by >70% with volume held within 2%), vertex-cluster reduction (tested: >3x fewer triangles, bbox within 1.5 mm, volume within 10%), and deleting face groups (tested). Mesh bodies can be moved, rotated and scaled (tested). App dialog, MCP. No sculpting. Plane Cut: along any plane with an offset or a dragged arrow, keeping either side or both as two bodies, the cut closed with a flat face that becomes its own face group (tested: a square tube cut five ways, through corners and across its hole, stays closed and the volumes add up to the whole; a cube cut 700/300; an open mesh is cut and reported as left open; checked in the app). |
| MS-04 | Face groups and mesh sections | 4 | Advanced | **Tested** | Face groups split a mesh at edges sharper than an angle (slivers never bridge two groups); groups are coloured, selectable, combined and deleted, kept through smoothing, and reported gone when an edit rebuilds the mesh. Mesh Section: a parametric sketch of where a plane at a height cuts the mesh, fitted with lines, arcs and circles within a tolerance (tested: a 48-sided rod cut across is one circle of radius 5 and extrudes to pi*250 mm3 within 0.01; a rounded bar gives 4 lines and 4 arcs; polygons stay polygons; open meshes give open chains). App tools, drag arrow for the height (replayed through the app), MCP. Cuts one plane per section; no guided face-group types. |
| MS-05 | Mesh to B-Rep conversion | 6 | Advanced | **Partially supported** | Mesh to B-Rep (faceted): closed meshes repaired then built as a solid with a flat face per triangle, coplanar faces optionally merged (tested: an L-shaped STL becomes 8 faces / 20 unmerged, exact volume 750, then drilled exactly). App tool, MCP. No prismatic fitting of cylinders/curved surfaces (the 'organic' T-spline route); no triangle limit (a warning above 200k; 1M measured at 70 s and 10.7 GB). |
| MS-06 | Organic mesh conversion | 7 | Optional | **Not started** |  |

## Sheet metal

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| SM-01 | Sheet metal rules | 3 | Important | **Tested** | A design has one rule (thickness, inner bend radius, K-factor, each an expression); a sheet metal field left blank takes it and follows it when it changes, a filled one keeps its own. Seven starting rules, your own saved between designs, set from the Rule tool, the CLI and MCP (set_sheet_rule). Tested: a ruled flange matches one given the same numbers, only ruled features recompute, parameters in a rule are renamed with it and cannot be deleted from under it; window and dialog checked in the app. One rule per design, no bend tables. |
| SM-02 | Flanges | 3 | Important | **Partially supported** | Contour flange from an open chain of lines with bends at corners (exact volume test). Edge flange on a straight edge of a flat sheet: length past the bend, angle either way, inner radius, K-factor (tested: exact volume and flange position; unfolds to 60 + BA + L). No partial-width flanges, miter/relief options or flanges on bent sheets' curved edges. |
| SM-03 | Bend, corner, rip, convert, join by bend | 3 | Important | **Partially supported** | Bend: a flat sheet bent up or down along a sketch line (inner radius, K-factor, either side), the bend allowance (r + k t) * angle taken from the flat length, faces re-unified so the result unfolds (tested: 90 deg bend keeps the volume at k = 0.5, exact flange position; Unfold returns the original 40x60x2 plate; downward bend at k = 0.3; too-short sheets refused). No corner relief, rip, convert-to-sheet-metal or join by bend. |
| SM-04 | Unfold, refold and flat pattern | 3 | Important | **Tested** | Unfold to a flat pattern about a planar face, bends at neutral radius r + k·t (exact flat volume and length tested). No refold command (suppress the Unfold feature instead). |

## Plastic

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| PL-01 | Plastic rules and design advice | 7 | Optional | **Not started** |  |
| PL-02 | Boss, snap fit, lip/groove, rest | 7 | Advanced | **Not started** |  |
| PL-03 | Geometric pattern | 7 | Optional | **Not started** |  |
| PL-04 | Volumetric lattice | 7 | Optional | **Not started** |  |

## Assemblies

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| AS-01 | Joints and as-built joints | 3 | Essential | **Partially supported** | Joint feature between bodies: rigid, revolute, slider, cylindrical, planar and ball, attached at planar-face centroids or circular-edge centres (axis out of the material), mate or align, with angle/offset/slide/tilt values that are parameters (tested: rigid seat, 45 deg revolute + offset, pin seated in a hole with zero interference). Bodies, not components; joints place bodies in timeline order, they are not solved as a mechanism; no as-built joints. |
| AS-02 | Assembly constraints | 3 | Essential | **Tested** | Constrain feature: mate, flush (with gap), concentric (cylindrical faces, circular or straight edges, construction axes), angle and parallel between a moving body and fixed geometry, solved together by Levenberg-Marquardt over the body's 6 DOF; conflicts are reported. Tested: pin seated in a hole from a tipped-over start, gap edit, conflict detection; solver unit tests. One moving body per feature (no simultaneous multi-body solve). |
| AS-03 | Joint limits, rest positions, rigid groups | 3 | Essential | **Partially supported** | Joint motion values are expressions (parameter-driven); angle and offset limits hold a motion at its limit with a warning (tested: 45 deg / 3 drive held at 30 deg / 2, reversed limits refused); rigid groups via components (joints and constraints move a whole component, tested). No rest positions. |
| AS-04 | Motion links and motion study | 4 | Important | **Partially supported** | Motion study: a driving parameter (any joint angle/offset or dimension) stepped through a range, recomputing and checking every body pair for overlap volume and gaps under a clearance at each step (tested: a sliding cube hits a block at exactly the expected steps with exact overlap volumes 500/1000/500 mm3; clearance gap reported; the document left untouched). CLI 'construct motion', MCP motion_study. No motion links between joints, animation playback or contact physics. |
| AS-05 | Contact sets | 4 | Advanced | **Tested** | A joint can stop at contact: the motion runs from rest (or the nearest limit) to its values and stops where the moving body or component first overlaps another solid, found by stepping no farther than the parts are thick and then bisecting to 1e-4 mm; bodies already touching do not block it; the message names the other body and the position (tested exact: a slide onto a 1 mm plate stops at 20 mm, a swing onto a post at 45.578 deg within 0.01). App checkbox, MCP; motion studies follow it. Set per joint against every other solid: no named sets of chosen bodies. |
| AS-06 | Interference and clearance | 3 | Important | **Tested** | Interference between every pair of bodies (shared volume by boolean intersection, after a box prefilter) and clearance below a gap with the nearest points (tested: 200 mm3 overlap, 3 mm gap, far body skipped). Bodies, not components: there are no components yet. App inspector and 'construct interference'. |
| AS-07 | Mass properties | 2 | Important | **Tested** | Volume, area, centroid, bounding box, mass from material density, inertia tensor about the centroid (box tensor checked exactly). |
| AS-08 | Edit in place and top-down design | 4 | Advanced | **Not started** |  |

## Rendering

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| RN-01 | PBR viewport and appearances | 4 | Important | **Partially supported** | Viewport shades each body by its material's finish (metalness, roughness, clear) with a studio environment reflection and Fresnel, MSAA, edges; visual styles: shaded with visible edges, shaded, shaded with hidden (dashed) edges, wireframe; saved with the UI settings. Checked by screenshots (brass, hidden edges, wireframe); unit tests cover the style settings and per-face corner normals. Approximate real-time shading, not physically based; clear materials are not see-through; no appearance/texture library or environment choice. |
| RN-02 | Path-traced local and in-canvas render | 4 | Advanced | **Tested** | GPU path tracer (construct-render gpu.rs + trace.wgsl, a wgpu compute shader): the CPU's BVH and smooth normals uploaded once, full multi-bounce paths with sun shadows through clear bodies, glossy/metal Fresnel, ground reflections, solid backdrop, Russian roulette, ACES tone map. In-canvas and progressive: the Render workspace keeps the live viewport (view cube, orbit/pan/zoom) until Start, then refines in the viewport; the view is held fixed until Stop; quality Draft 32 / Normal 128 / Excellent 512 samples or Infinite (until stopped); image saved as PNG. `construct render` uses the GPU (`--quality`, `--cpu` for the CPU tracer, which stays as fallback). Tested: GPU vs CPU on the same scene (mean brightness within 20%, silhouettes agree on 93%+ of pixels), exact backdrop, noise falls with samples, progressive restart/step counting; CPU tests as before. Measured: 1280x800 at 512 samples in 0.8 s on an RTX 5070 (CPU: 32 samples in the same time). Depth of field (thin lens focused on the orbit centre, GPU and CPU; tested: a far cube blurs, the focused one keeps its colour) and focal length in mm (35 mm frame; tested conversion) in Scene settings, `--dof` on the CLI. Procedural textures (wood grain, brushed metal, carbon-fibre weave, speckle) from the surface position, no UV mapping needed: set by the material (Oak, Plywood, Stainless/Aluminium, Carbon fibre (CFRP), Concrete) or chosen per body in the Appearance panel (SetBodyTexture; tested: overrides the material, round-trips, unknown names refused), the same WGSL in the path tracer and the live viewport, CPU parity (tested: textured faces vary far more than plain ones on GPU and CPU). No image textures or decals. |
| RN-03 | Cloud render and turntable | 7 | Optional | **Partially supported** | Turntable on the GPU: the camera orbits the model from the current view and every frame goes into one chosen folder as frame_000.png, frame_001.png, ... plus an optional looping turntable.gif (streamed a frame at a time, scaled to at most 800 px wide; tested: frame count, size, delay, refuses to overwrite) (Render workspace, cancellable; `construct render FILE --turntable N FOLDER`); existing frames are never overwritten (CLI: unless --force). Tested: orbit keeps distance and height, four quarter turns come home; frame naming. No cloud service: local-first by design. No video encoding. |
| RN-04 | Lights, decals, texture mapping, camera | 4 | Advanced | **Partially supported** | Environment library (Studio, Sharp highlights, Overcast, Warm light, Cool light, Dark sky), exposure, ground reflections and a solid background (tested: environments differ, backdrop exact in the corners, exposure brightens, a polished floor mirrors a red cube); sun direction/height/brightness and ground shadow in the Render workspace; renders use the current camera (perspective or orthographic); each library material has a finish (metal, plastic roughness, clear) and colour. Tests: clear bodies pass light, metal tints reflections, every library material has a look. No decals, textures, extra lights or depth of field. |
| RN-05 | AI visualization | 7 | Optional | **Not started** |  |

## Animation

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| AN-01 | Storyboards, exploded views, camera actions | 4 | Optional | **Partially supported** | Exploded views on drawings: each rigid group (component, or loose body) moved from the volume-weighted assembly centre by a factor, balloons following (tested: centre held, components move as one, view changes; rendered and checked). CLI --explode, app menu. No storyboards, animated explode or camera actions. |
| AN-02 | Video publish | 4 | Optional | **Not started** |  |

## Additive manufacturing

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| AM-01 | Mesh export for printing | 2 | Essential | **Tested** | STL/3MF/OBJ export at a chosen chord; exports re-import watertight within 0.5 % volume. |
| AM-02 | Send to external slicer | 2 | Essential | **Tested** | Export 3MF/STL for any slicer, and Send to slicer: the visible bodies go as 3MF to a new file in the temporary folder and open in OrcaSlicer, Bambu Studio, PrusaSlicer, SuperSlicer, Cura or Creality Print (found by install folder, newest version first), or any program chosen once. Tested with a stand-in program that records its argument, also through the app (the file it received re-imports as the part); OrcaSlicer found on a real install but not started by the tests. Other slicers' folders not checked on real installs. |
| AM-03 | Additive setup, machine and print settings | 5 | Advanced | **Partially supported** | Print settings: layer height, line width, perimeters, top/bottom layers, infill, temperatures, speeds, retraction, bed size and height. Profiles saved by name, the last one used comes back at start (round trip tested, saving checked in the app); starting temperatures and speed for PLA, PETG, ABS, ASA, TPU. No library of printer models. |
| AM-04 | Orientation and arrangement | 5 | Advanced | **Tested** | Automatic print orientation: 26 axis/diagonal directions plus the normals of the largest flat areas, ranked by area needing support, then footprint, then height (tested: a mushroom is stood on its cap with zero overhang). Plate arrangement: every visible body, with copies, stood on the bed, turned in quarter turns and kept a chosen gap apart, centred, then sliced together; what does not fit is named (tested: gaps measured between every pair, all within the bed, sliced plastic matches the bodies' volume, a tall post laid down). In the Manufacture panel with a plan of the bed, and 'construct slice --arrange --copies N --gap MM' (both run). One plate at a time; 3MF and STL exports keep the design's positions. |
| AM-05 | Support structures | 5 | Advanced | **Partially supported** | Grid supports under overhangs steeper than an angle, with an xy gap (tested). No tree supports, interface layers or blockers. |
| AM-06 | Slicing and FFF toolpaths with G-code | 5 | Advanced | **Tested** | construct-slice: layers, perimeters (distance-field iso-lines), top/bottom skins, sparse infill, Marlin G-code with retraction, filament and time estimate; tested on a cube (extruded volume within 4 %), a tube (perimeter radii to 0.06 mm) and a T (supports). In the Make workspace and as 'construct slice'. Not validated on a real printer. |
| AM-07 | SLA/SLS/MJF/binder jet build files | 7 | Optional | **Partially supported** | Masked-SLA/DLP resin: per-layer greyscale images anti-aliased (exact x coverage, supersampled y), part centred and quarter-turned to fit, SL1-style zip with config.ini and numbered PNGs, resin volume and print-time estimate (tested: block and cylinder section areas within the sampling bound; PNGs decode back to the same pixels; config keys). CLI 'construct resin'. Not tried on a physical printer; no supports, hollowing or ChituBox/CTB formats; SLS/MJF/binder jet not done. |
| AM-08 | Metal PBF, eBeam, DED | 7 | Optional | **Not started** |  |
| AM-09 | Additive process simulation | 7 | Optional | **Not started** |  |
| AM-10 | Direct printer communication | 7 | Optional | **Not started** |  |

## CAM

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| CM-01 | Setups, WCS, stock | 5 | Advanced | **Partially supported** | Stock = part box + margin and extra top; WCS = model origin. No setup objects or fixtures. |
| CM-02 | Tool, holder, machine, post libraries | 5 | Advanced | **Partially supported** | Cutter library (flat, ball, drill; flutes, lengths, stickout, tool number) saved as tools.json next to the app settings, with built-in defaults; starting speeds and feeds from workpiece material, carbide/HSS and spindle limit; posts for Generic, GRBL (pecks expanded, no canned cycles), LinuxCNC and Fanuc (%, O-number, T/M6, G43). Manufacture → Subtractive tab and `construct mill --tool-name --material --post`. Tests: speeds/feeds ranges, library round trip, each post's output. Speeds and feeds are textbook starting values, not validated on a machine; no holder geometry in collision checks, no machine definitions. |
| CM-03 | 2D and drilling toolpaths | 5 | Advanced | **Tested** | 2.5D area clearing at step-downs (tool reaches from above; union of sections), finishing wall pass, G83 peck drilling of vertical round holes found automatically; tested for no gouging and full pocket coverage on an analytic part. No adaptive/trochoidal clearing, ramping or tabs; drills at the tool's diameter. |
| CM-04 | 3D milling toolpaths | 5 | Advanced | **Partially supported** | 3D parallel (raster) finishing with ball or flat end mills by exact drop-cutter against the part's triangles (facet, edge, vertex contact), adaptive refinement plus simplification held within a tolerance (tested: ball over a dome matches the offset sphere and never gouges any vertex; flat and ball over a block match the analytic heights exactly). CLI 'construct finish'. No 3D roughing, scallop/pencil/contour strategies, holder collision or rest machining. |
| CM-05 | Advanced 3-axis and 3+2 automation | 7 | Optional | **Not started** |  |
| CM-06 | Multi-axis (4/5-axis) toolpaths | 7 | Optional | **Not started** |  |
| CM-07 | Turning and turn-mill | 7 | Optional | **Partially supported** | Turning (2-axis lathe): turned envelope of the part about an axis, reach limited by the tool's maximum plunge angle, facing, roughing in depth-of-cut levels that leave exactly the allowance, a finishing pass along the profile, G7 diameter-mode G18 G-code (tested: stepped shaft profile/roughing/finish exact; groove reach = tan(plunge) limit; 90-degree grooving reaches the bottom). CLI 'construct turn'. No tool nose radius compensation, threading, boring/ID work, parting, or turn-mill. |
| CM-08 | Cutting (waterjet, laser, plasma) | 5 | Optional | **Tested** | Profile cutting at half-kerf offset, holes before outlines, M3/M5 per contour with pierce dwell (tested: path radius, size and length). |
| CM-09 | Toolpath simulation and collision checking | 5 | Advanced | **Partially supported** | Stock simulation on a top-down height grid: flat end mill and drills follow the toolpath; reports removed volume, gouges into the part (with a side tolerance for the planner's own accuracy) and material left. Tested: a pocket plan cuts nothing below the part even with no tolerance, and a pass dropped 1 mm is caught exactly. 'construct mill' prints it; app 'Simulate stock'. No holder/machine collision checking or animated playback. |
| CM-10 | Post-processing and NC programs | 5 | Advanced | **Partially supported** | One generic metric post (G21/G90, M3/M5, G83, M30), GRBL/Fanuc style. No machine-specific post library. |
| CM-11 | Setup sheets and machining time | 5 | Optional | **Partially supported** | Cutting length and time estimate at programmed feeds. No setup sheet document. |
| CM-12 | Probing, inspection, part alignment | 7 | Optional | **Not started** |  |
| CM-13 | Nesting and fabrication | 7 | Optional | **Partially supported** | Nesting on one sheet: each part laid flat, silhouette rasterised per rotation and grown by half the gap, bottom-left fill largest first; cut G-code (kerf-offset outlines, holes first) and SVG preview. Tested: 9 rectangles packed with no overlap and the full gap, sizes that do not fit reported, a part that only fits turned is turned. CLI 'construct nest'. No true-shape interlocking beyond the raster, multiple sheets, or common-line cutting. |
| CM-14 | Machine Connect | 7 | Optional | **Not started** |  |

## Simulation

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| SI-01 | FE meshing for analysis | 6 | Advanced | **Partially supported** | Automatic voxel hex mesh at a chosen cell size; staircase boundary, so stresses at curved/sloped faces and re-entrant corners are approximate. No tetrahedral or adaptive meshing. |
| SI-02 | Materials, loads, constraints, contacts | 6 | Advanced | **Partially supported** | Materials from the library (E, nu, yield, density); fixed faces; forces (spread by area) and pressures on faces. No contacts, bolts, gravity, remote loads or partial constraints. |
| SI-03 | Linear static stress | 6 | Advanced | **Tested** | construct-fea: linear static stress on a voxel mesh of incompatible-mode hex8 elements, matrix-free Jacobi-PCG (tested against FL/EA within 0.5 %, Timoshenko cantilever deflection within 2 % (0.8 % seen), mid-span bending stress per element within 1 MPa; element rigid-body checks). App Stress panel, 'construct stress', MCP run_stress. Not compared with Fusion or another FEA code. |
| SI-04 | Modal frequencies | 6 | Optional | **Tested** | construct-fea modes(): lumped mass, subspace iteration with Rayleigh-Ritz over the stress solver's stiffness; steel cantilever first bending pair within 3 % of Euler-Bernoulli (0.2 % seen). 'construct stress --modes N', MCP run_modes. No prestress, no app mode-shape animation yet. |
| SI-05 | Thermal (steady state) | 6 | Optional | **Tested** | Steady-state conduction on the voxel mesh (trilinear hex), faces held at temperatures, heat flow in, convection to ambient. Tested: linear bar profile exact to 1e-6, convective fin tip within 2 % of 1/cosh(mL) (0.1 % seen), a modelled bar through the document. App Thermal panel with temperature overlay, 'construct thermal', MCP run_thermal. No radiation, contact resistance or internal heat generation. |
| SI-06 | Thermal stress | 6 | Optional | **Tested** | Thermal strain alpha*dT as an equivalent load, from a uniform rise or a thermal study's node temperatures on the same mesh. Tested: free stretch alpha*dT*L within 0.5 % away from the clamp; restrained stress -E*alpha*dT approached as the bar lengthens (3.1 % at 10:1, 1.0 % at 30:1, the end effect of fully clamped faces); a modelled bar coupled through the document within 3 %. |
| SI-07 | Structural buckling | 6 | Optional | **Tested** | Linear buckling on the voxel hex8 mesh: geometric stiffness from the static stresses, subspace iteration on K_sigma phi = mu K phi. Validated: fixed-free Euler column 10.293 vs 10.281 (0.1%), second mode ~9x, square-section pair equal, a pull refused; and through a modelled document (aluminium box, within 4%). CLI --buckling, MCP run_buckling, app button. No mode-shape display in the app yet. |
| SI-08 | Nonlinear static stress | 7 | Optional | **Not started** |  |
| SI-09 | Event simulation (dynamic, quasi-static) | 7 | Optional | **Not started** |  |
| SI-10 | Shape optimization | 7 | Optional | **Partially supported** | Topology (shape) optimisation: minimum-compliance SIMP on the voxel FEA mesh with a sensitivity filter and optimality-criteria update, supports and loaded faces kept solid, thresholded shape out as a closed voxel STL (tested: 60x20 cantilever at 50% volume converges to a Michell truss; volume held to 1%; its solid design is 4.6x stiffer than a plain beam of the same mass). CLI stress --optimize, MCP run_topology. No manufacturing constraints (symmetry, overhang, milling), no smooth surface output, single load case. |
| SI-11 | Injection molding | 7 | Optional | **Not started** |  |
| SI-12 | Electronics cooling | 7 | Optional | **Not started** |  |
| SI-13 | Results, probes, comparison, reports | 6 | Advanced | **Partially supported** | Stress or movement, or temperature, painted on the part with a scale; values read at clicked points (tested against F/A, sigma/E and linear conduction; also MCP run_stress points); the last 6 stress runs compared side by side, shown again, and checked against another detail for settling (5%); report saved as a web page (names escaped, tested). Checked in the app by scripted clicks. Not done: animation, bent shape, a picture in the report, several views at once; runs and points are not saved with the design. |
| SI-14 | Ansys hand-off | 7 | Optional | **Not started** |  |

## Generative design

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| GD-01 | Generative study definition | 7 | Optional | **Not started** |  |
| GD-02 | Cloud outcome generation and exploration | 7 | Optional | **Not started** |  |
| GD-03 | Design from outcome | 7 | Optional | **Not started** |  |

## Electronics

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| EC-01 | Schematic capture | 7 | Optional | **Not started** |  |
| EC-02 | Component libraries | 7 | Optional | **Not started** |  |
| EC-03 | PCB layout and routing | 7 | Optional | **Not started** |  |
| EC-04 | DRC, layer stack, 3D PCB, ECAD-MCAD sync | 7 | Optional | **Not started** |  |
| EC-05 | Manufacturing outputs | 7 | Optional | **Not started** |  |
| EC-06 | SPICE simulation (ngspice) | 7 | Optional | **Not started** |  |
| EC-07 | Signal integrity analysis | 7 | Optional | **Not started** |  |

## Drawings

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| DW-01 | Associative drawing views | 3 | Essential | **Partially supported** | The Drawing workspace shows the sheet and saves it with the design (several per design, undoable). Front, top, right and isometric views by hidden-line projection, third or first angle, automatic or chosen scale, each view but the front can be left off; dragging the front view takes the top and right with it. Section views along a line at any angle on the front, top or right view, hatched per body, looked at from either side; detail views of any view but a detail (tested: exact cut areas, a body the plane misses is drawn uncut, axes for every direction, free places found without overlap). Sheets follow the model. Checked in the app by scripted input and as PDF. No broken, half, offset or auxiliary views, no section of a section, no centre lines. |
| DW-02 | Dimensions and annotations | 3 | Essential | **Partially supported** | Dimensions placed on the sheet: an edge's length, across / up / straight between corners and centres, between parallel edges, diameter, radius, angle, with text before and after, in mm, cm, m, in or ft. Chain, baseline and ordinate runs: the first is placed, each point clicked after adds one in line, stacked clear, or written beside a number in its way; every one can be moved or deleted on its own (tested: values, leaders, save and reopen; checked in the app, also after an undo and for a point clicked twice). Tied to named edges, so they follow the model, and one whose edges are gone is left off and listed (tested: a parameter change, a deleted hole). Overall sizes per view. No tolerance stacks or fits (type them as text), no centre lines. |
| DW-03 | GD&T, surface texture, welding symbols | 4 | Advanced | **Tested** | Placed on the sheet in the app and saved with the design: feature control frames (14 characteristic symbols in line geometry, diametral zone, MMC/LMC, up to three datums), datum symbols with the next free letter, surface texture (any / removal required / prohibited, roughness), weld symbols (fillet, square, V, bevel; arrow, other or both sides; all round) and notes of several lines, with a leader or standing alone. Each is tied to a corner, a centre or a place along a named edge, in any view; it follows the model and is listed when its edge is gone. Tested: leaders reach the feature, cells and symbols, left and right of the leader, a note half way along an edge that grows, a lost hole, save and reopen; placing, typing, dragging and deleting checked in the app by scripted input; SVG, DXF, PDF. The sheet does not check that a tolerance scheme makes sense. |
| DW-04 | Sheets, title blocks, templates, standards | 3 | Important | **Partially supported** | A4/A3/A2/A1/Letter/Tabloid landscape sheets, several to a design. Title block with title, scale, units, projection, drawn by and date, and rows for company, number and general tolerance when filled in (tested: it grows and the views move up). Templates: ISO and ASME setups and the user's own, applied to a sheet without touching what is drawn on it, saved with the settings, one of them used for new sheets (tested; applying and saving checked in the app by scripted input). A standard sets the size, projection and units only: text, arrows and line widths are the same for both. No portrait sheets, custom title block layouts or logos. |
| DW-05 | Parts lists, tables, balloons, revisions | 4 | Important | **Partially supported** | Parts list above the title block and numbered balloons on the isometric view from the BOM. Revision table in the top right corner (letter, description, date, by), rows added in the app with the next letter and today's date; views keep clear of it (tested; checked in the app). No custom tables or balloon placement editing. |
| DW-06 | Model-based definition (PMI) | 7 | Advanced | **Not started** |  |
| DW-07 | PDF, DWG, DXF output | 3 | Essential | **Tested** | Drawing export as PDF (structure-checked), SVG and DXF R12 (VISIBLE/HIDDEN/DIMENSION layers). No DWG. |

## Data management

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| DM-01 | Hubs, projects, folders, cloud documents | 7 | Important | **Unsupported** | Local-first: no hosted hubs. Files work with any sync tool. A local Home page stands in for Fusion's data panel: recent designs as cards with a rendered thumbnail (drawn in the background, cached beside the settings and redrawn when the file is newer), name and last use, search, double-click to open (unsaved-changes guard), right-click Open / Open containing folder / Copy path / Duplicate (never replaces a file) / Rename (refuses taken, invalid and reserved names) / Remove from list (the file is untouched), shown at start when no file is given. Tested: unit tests for the list, file actions and thumbnails, and real input replayed through the app (open, duplicate, remove, refused and accepted rename, save refreshing the thumbnail, Home button, search). Open containing folder and Copy path were not clicked in tests (they would open Explorer and replace the clipboard on the test machine). |
| DM-02 | Versions, milestones, history | 4 | Essential | **Tested** | Every save adds a version inside the .construct file (shared content stored once, the last 50 and all named ones kept, 256 MB limit); File > Version history lists them with what changed, names milestones, opens one as an unsaved change, or removes the earlier ones; CLI versions and restore. Tested: exact round trip with embedded files, a file from before versions, a damaged history (the old file is kept whole), thinning, dates; the window by scripted clicks. Local only: no branches, no cloud; versions are compared as a list of changes, not side by side. |
| DM-03 | Sharing, roles, comments | 7 | Optional | **Not started** |  |
| DM-04 | Reservation and collaborative editing | 7 | Optional | **Not started** |  |
| DM-05 | Offline cache | 1 | Critical | **Implemented** | Everything is local and offline; there is no online dependency to cache. |
| DM-06 | Change, release, item numbering (Manage) | 7 | Optional | **Not started** |  |

## Import/export

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| IO-01 | STEP import and export | 2 | Critical | **Tested** | STEP AP214 export/import through ogeom; re-imported solid volume matches to 1e-9 and can be modelled on. |
| IO-02 | IGES import and export | 3 | Important | **Tested** | IGES 5.3 export and import of exact solids through ogeom; round trip keeps the volume to 1e-9 (`iges_export_reimports_as_exact_solid`). Open surfaces and wireframe are not imported yet. |
| IO-03 | DXF, DWG, SVG | 2 | Essential | **Partially supported** | Import DXF (LINE, CIRCLE, ARC, LWPOLYLINE/POLYLINE with bulges, SPLINE, ELLIPSE, POINT; $INSUNITS) and SVG (line, rect, circle, ellipse, polyline, polygon, path with all commands, group transforms, mm/in/px units) into a sketch, endpoints welded (tested: exact areas, spline within tolerance). Splines/ellipses/Beziers become line chains. Export: drawings as DXF/SVG. No DWG. |
| IO-04 | Mesh formats | 2 | Essential | **Tested** | STL binary/ASCII, OBJ, 3MF read and write (tested). |
| IO-05 | Native third-party CAD import | 7 | Optional | **Unsupported** | Proprietary formats (f3d, sldprt, ipt…) have no open specification. |
| IO-06 | Native project format | 1 | Critical | **Tested** | `.construct` zip: manifest + document JSON + attachments; atomic save with verify and `.bak`; zip-bomb and path guards (tested). |

## API and extensibility

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| AP-01 | Public scripting API | 3 | Essential | **Partially supported** | JSON command scripts run by `construct run`; the command set is the API. No embedded scripting language. |
| AP-02 | Commands, events, custom UI, add-ins | 4 | Important | **Partially supported** | Add-ins are JSON command scripts with named inputs (`{{name}}` substituted on the parsed tree, so inputs cannot change structure); app Add-ins menu (folder next to ui.json, input dialog, one undo step, refused as a whole), `construct run --input`; example `examples/addins/mounting-plate.json` tested to build the expected volume. Data only, by design: no code add-ins, events or custom UI panels. |
| AP-03 | Custom features | 6 | Advanced | **Not started** |  |
| AP-04 | MCP servers for agents | 4 | Advanced | **Tested** | construct mcp: stdio MCP server exposing the Command API (apply, undo, summary, save, export); see MCP_CAPABILITIES.md. |
| AP-05 | AI assistant | 7 | Optional | **Not started** |  |

## User interface

| ID | Feature | Research stage | Priority | Status | Notes |
|---|---|---|---|---|---|
| UI-01 | Workspaces and contextual environments | 2 | Essential | **Partially supported** | Workspace switcher with Design, Surface, Sheet Metal, Mesh, Simulation, Manufacture, Render and Drawing, each with its own dropdowns and pinned tools; the sketch is a contextual environment with its own panel. No Form (sub-D), Animation, Generative or Electronics workspaces. |
| UI-02 | Toolbar, tabs, panels, marking menu, command search, shortcuts | 2 | Essential | **Implemented** | Fusion-style toolbar of dropdown groups with pinnable tools (customisable, saved), right-click marking menu (radial) with repeat-last, keyboard shortcuts, and command search on S: every command of every workspace, best matches first, the current workspace's first, workspace and dropdown shown, arrows and Enter, running a command from another workspace switches to it; S then Enter starts a sketch. Tested: ranking unit test; real keys replayed through the app (S, typing, Enter runs Flange from Design in Sheet Metal, S Enter starts a sketch, Esc closes). |
| UI-03 | Browser, timeline bar, canvas manipulators | 1 | Critical | **Partially supported** | Browser (origin, bodies, sketches, construction). Fusion-style timeline bar: go to start / step back / play / step forward / go to end, each feature as its tool's icon (name and status on hover), a draggable history marker that previews the model live and records one undo step on release, drag-to-reorder with an insertion line (moves that break dependencies refused with a message), double-click to edit, right-click Edit / Rename / Suppress / Roll marker here or before / Delete / Delete with dependents, Delete key; rolled-back features dimmed, suppressed struck through, warnings and errors underlined. Tested: layout maths unit tests, and real input replayed through the app (`--input`): marker drag, reorder, refused reorder, Delete key, step buttons, play to the end, double-click edit, menu suppress and delete. Canvas manipulators: drag arrows for Extrude distance, Press Pull distance (on the face, along its normal) and Move (red/green/blue X/Y/Z arrows from the bodies' centre), each changing the value by how far the pointer moves along the arrow from where the drag began (snapped to 0.1 mm, 1 mm past 50); tested: line/ray maths unit test, and drags replayed through the app (Press Pull 5 → 10.1 mm with the face following; Move ΔY 0 → 10.3 mm with X and Z unchanged). Fillet radius and chamfer distance arrows sit on the first edge's round or bevel face in the preview and point into the material (drag tested: fillet 4 → 10.1 mm, chamfer 4 → 9.2 mm). Shell thickness arrow on an inner wall. Revolve and Move rotation have a knob on a ring, in whole degrees and past half a turn (tested: ring angle and turn maths; drags replayed through the app: revolve 90 to 180 degrees with the volume doubling, back through 0 to 90; Move to 90, 270 and -90 exactly). |
| UI-04 | Command dialogs with live preview | 1 | Critical | **Implemented** | Feature dialogs with live preview and expression evaluation; verified by screenshot (docs/screenshots/extrude.png). |
| UI-05 | Preferences, units, materials, graphics, SpaceMouse | 2 | Important | **Partially supported** | Edit > Preferences: mouse layout (middle drag orbits, or pans as in Fusion), zoom direction and speed, interface size 75-200%, background, unit of new designs, recovery copy interval, slicer; saved at once, reset alone, bad or older settings files handled (tested). Mouse layout, size and reset checked in the app by scripted input; zoom direction, starting unit and recovery interval not checked in the running app. Materials and graphics settings live in their own panels. No SpaceMouse. |
