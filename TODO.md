# Construct working todo list

The standing list Claude works through. Resume from the first open item after any pause.
Rules (from the user): no guessing or assuming; verify every feature (tests plus screenshots
for UI); commit and push verified work (CI releases installers on each push); keep
FEATURE_STATUS honest; work at low priority (the user may be gaming).

## Requested 2026-12-17

- [x] **Fusion-style timeline bar** along the bottom:
  - [x] playback controls: go to start, step back, step forward, go to end
  - [x] a rollback marker you can drag (a slider) to move back and forth through history
  - [x] each feature shown as a small icon of the tool that made it (name on hover)
  - [x] edit past features (double-click / right-click Edit) and delete them (right-click, Delete key)
  - [x] drag a feature to reorder it, where its dependencies allow
  - [x] rolled-back features greyed; suppressed, warning and error states shown
- [x] **Home menu** like Fusion's data panel / home:
  - [x] grid of recent designs with a thumbnail image and the name
  - [x] double-click opens a design
  - [x] right-click menu: Open, Open containing folder, Copy path, Duplicate, Rename,
        Remove from list (never deletes files silently)
  - [x] thumbnails saved when a design is saved
- [x] Audit stale FEATURE_STATUS rows UI-01, UI-02 (and add command search, the UI-02 gap)
- [ ] Audit the remaining FEATURE_STATUS rows against the code as each is worked on
- [x] Canvas manipulators: Extrude (existed), Press Pull, Move X/Y/Z arrows
- [x] SO-18 Boundary Fill
- [x] Fillet radius and chamfer distance arrows
- [x] More canvas handles: shell thickness, revolve angle, Move rotation ring
- [x] MS-04 face groups and mesh sections
- [x] AM-02 send to an installed slicer
- [x] AS-05 joints that stop at contact
- [x] DM-02 version history and milestones
- [x] UI-05 preferences (left: SpaceMouse)
- [x] MS-03 mesh plane cut
- [x] DW-01/DW-02 sheet on screen: section and detail views, dimensions the user places
- [x] DW-03 notes, datums and symbols placed on the sheet in the app; DW-05 revision table
- [x] DW-04 drawing templates and standards
- [x] SM-01 sheet metal rules
- [x] AM-03 saved print profiles and filaments
- [x] SO-17 split a body by a surface, a solid or a curved face
- [x] DW-02 chain, baseline and ordinate dimensions
- [x] AM-04 arrange the bodies on the build plate
- [x] Inspector and Measure: exact sizes from the kernel, distance and angle between two picks
- [x] A full round rim is two halves in the kernel: highlight and pick it as one
- [x] SI-13 result points, comparing runs, reports (left: animation, a picture in the report)
- [x] **What stands round a part can be used in it (AS-08)**: sketch planes, Project, dialogs and Measure by clicks (Measure takes its corners too); and its corners; Joint, Close Loop and Constrain too; left: mesh bodies: a feature `Around { attachment, bodies, from }` keeps the exact bodies that were
      used, as the part sees them, in the part's own file (written like a base feature, `Engine::based`). They go into a map of their own in the
      engine (`State::around`), which only `face`, `edge`, `plane_frame`, `axis`, `spot` look into: nothing that changes, counts, exports or draws
      bodies meets them. In place, clicks in Project, a sketch's plane, measuring and "to object" reach them; editing in place again takes over
      how they are now, by their names, and says what is gone. A format of its own, as older versions would lose it.
- [x] **Joints that work as one mechanism (AS-01)** (left: contact on joints that go along): `mechanism.rs` solves a chain of joints whose ends are joined too. A feature of its own closes
      the chain (`CloseLoop { a, b, kind }`: two places, a pin in a hole, a ball, a slot, a plane), after the joints that place the parts. Joints with a
      typed value drive, blank ones go along, linked ones follow, limits hold. From rest to the typed value it goes by small steps, so that it does not
      jump to its mirror image; where it locks it stops and says at which value. Older designs are not touched: no joint of theirs is solved anew.
      Refused where a part was moved by something else after its joint. Then the app: dialog, Play Motion, motion studies, guide.
- [x] **Split Face by a curve that goes past the side of a round face** cuts one side or both by the last digits: over 400 places 0.005 mm apart 280
      one, 120 both, and the same design differs between Windows and Linux. Always both, for every new step (rules 4). Left: no note where a curve exactly touches the side.
- [ ] `typing_goes_on_in_every_box` lost the first of two digits once on a helper's computer under full load (Design, m_size picked 2, box 1, focus
      still there). 705 runs of that tool alone here, 211 of them twelve at a time on two cores: nothing lost. Cause not known.
- [ ] Order after that (owner's list of 2026-12-25): joints solved together (AS-01), finer elements by themselves (SI-01) and contacts (SI-02) are the
      helpers', then the rest of what FEATURE_STATUS.md has as partially supported
- [ ] **Every remaining feature in FEATURE_STATUS.md** implemented and verified, one at a time
      (Not started first, then Partially supported gaps).

## Requested 2026-12-18

- [x] **Select first or tool first, same result**: click a face then a tool (e.g. Extrude), or the
      tool then the face. Tools that act on a whole body take the body of whatever was clicked
      (face, edge or body).
  - [x] Extrude a face directly (no sketch needed), both orders
  - [x] every other tool audited for both orders
- [x] **View cube labels** drawn in the plane of their wall (skewed with it), not just scaled
- [x] **Mesh to solid: no triangle limit**, only a warning. GPU: measured, not worth it. The maths a
      GPU could do (planes, areas, fold angles) takes 3 ms of a 14 s conversion of 297k triangles;
      the rest is the kernel building and checking faces and edges, which only runs on the CPU.
      Mass was the slowest part and is now about 9 times faster.
  - [ ] the kernel's check is now about half the time (8.6 s for 297k triangles): look for a quicker one
- [x] **Simulation made easy**: minimum required inputs clearly stated and easy to see
  - [x] buckling was slow (21 s for a 1,900-cell column, over a minute for a chunky 3,000-cell block): solved in parallel now
- [x] **Studies hidden** outside the Simulation workspace

## Requested 2026-12-26 (the owner's words, shortened; do these first)

- [ ] **Any enclosed shape of a sketch can be picked as a profile.** A rectangle with a circle in it: only the rectangle without the circle
      can be extruded, the area in the circle cannot be picked. "The user must be able to select any enclosed shape within a sketch profile."
      Read in the code, not mended: `regions()` in `construct-sketch/src/profile.rs` goes by even and odd, so a loop at an odd depth is only ever a hole.
      Watch out: a feature whose list of profiles is empty means "all regions of today", and the keys of regions are saved in designs. Both
      have to mean the same as before for old designs (back to 0.1.0.245).
- [ ] **Sizes can be typed while a shape is drawn** in a sketch: length, width, diameter, angle and so on, not only the mouse. Today a size can
      be given only afterwards, with a dimension.
- [ ] **A force or pressure is square to the picked face to begin with** in simulations. Pick the face or body, then give one amount, plus or
      minus; the direction starts square to the face and can then be turned by an angle about each axis. Now a force asks for X, Y and Z
      (`construct-app/src/sim.rs`; `StudyLoad::Force { faces, force: [String; 3] }` in construct-model); a pressure is square to the face already, but cannot be
      leaned. X, Y, Z of older studies must keep working. See to the same in Lightest and Join, which take loads too.
- [ ] The subtext of 3D PRINT in the menu at the upper left becomes exactly **"Review & transfer for slicing"**
      (`blurb` in `construct-app/src/workspace.rs`; now "Look parts over for printing, and hand them to your slicing program").

## Requested 2026-12-25

- [x] No floating pieces in what Lightest leaves (seen on the user's own part with all 150 steps: one piece)
- [ ] **Areas the generative design may not enter or touch** (two faces of two cylinders with a third between them)
  - [x] bodies to stay clear of, each with a distance (Stay Clear): tried on just that, it goes round on both sides,
        2 mm asked for and 2.8 mm measured on the finished part, safety 4.35 of 2
  - [x] that very case as a test in the suite, its gap measured by a way of its own
  - [x] make an area on the spot, a box, a cylinder or a ball, without modelling a body first; it is not part of the design's parts
  - [x] drag an area in the view, by its middle and its sides
  - [x] a step in the guide
  - [ ] a finished part is rounded off at the rim of round faces it lies against: flush to 7 mm of 8, up to 0.5 mm off beyond (cells of 1.5 mm)
- [ ] Topology faster without losing detail, strength or honesty
  - [ ] no limbs that stick out and carry nothing
  - [x] the check of the finished shape (one core, minutes)
  - [ ] the search itself: measure, then the CPU side, then whether the GPU is worth it

## Requested 2026-12-24

- [x] **Temperature in Lightest and in Join**, optional, beside forces, pressure and weight
- [x] **Strongest connection for a given weight**, beside "the lightest that holds", in both
- [x] **How it is made has to be chosen in every generative study**: CNC 2D, 3 axis or 4/5 axis (with the tool's
      diameter), 3D print (with the lowest overhang angle, so that it needs no supports), other machines, or
      unrestricted. The finished part is checked against it.
- [x] **Update check at the start** (asked for on 2026-12-25): look on GitHub for the newest release, say so, and download
      it only after the user agrees. Never blocks the start, quiet when offline, can be switched off, the download checked
      against its checksum. Watch out: Windows Defender flagged another program of ours for saving a downloaded .exe
- [x] **Files of older versions** (rule from 2026-12-25 on): every new version opens AND edits files made by any version
      from **0.1.0.245** on, with the same shapes. Designs saved by 0.1.0.245 go into the tests; files from before it
      are not promised
- [ ] A generated print that needs **no supports as an editable solid** either: the smooth part keeps the angle, the solid
      has patches up to 3 mm wide that are too low (told in the window)
- [ ] What is put beneath hanging faces is as thick as was asked for: legs came out 0.1 to 1.2 mm thick
- [ ] The searches for prints take 1.3 to 2.8 times as long since then; and with small loads they end heavier than needed
- [x] Joining picked faces and bodies without giving loads (DI-03)
- [ ] ... in a few minutes, always four that differ, and clean: now a quarter of an hour or more for each, rough, with loose ends
- [x] Own slicer taken out; parts open in slicing programs that are chosen once and remembered
- [x] Programs for machines are out (2026-12-25): milling, turning, cutting, nesting; also no AI assistant, no SpaceMouse
- [x] Out of the plan: electronics, multi-axis toolpaths, probing, machine connection, moulding and cooling
      simulation, metal printing

## Requested 2026-12-23

- [x] **View cube holds the mouse while it is dragged**: the pointer cannot reach the edge of the screen
      or touch anything else until the button is let go, and comes back where it was
- [x] **Work package for another Claude on another computer** (folder "Other AI Work/Work Package 2026-12-23",
      not in git), then a notification. It has: topology optimisation (SI-10), generative design (GD-01 to
      GD-03), organic mesh to solid (MS-06, on construct-form), body-fitted meshes (SI-01),
      nonlinear stress (SI-08), event simulation (SI-09), 3+2 milling (CM-05)
- [ ] **Generative design**: pick several places on a model, give loads, forces and limits, and get the
      lightest shape that joins them (in the package)
- [ ] Check the package's result the same way as the earlier ones when it comes back, then bring it in

## Requested 2026-12-19

- [x] **Check every change the other AI made** ("Construct Updates", started from fbf5537), one by one.
      21 source files, 2,190 lines once its reformatting is taken out; 272 tests passed in a copy, then
      each change was tried on cases its tests left out.
- [x] **Bring in what is worth having**, each reworked and verified:
  - [x] configurations keep materials and appearances (its version could not take a colour off again)
  - [x] custom properties on bodies, as undoable commands, in the app, CLI and parts list
        (its version merged identical parts with different properties and kept one set)
  - [x] thread data on holes (checked against the thread tables, in the app and on drawings)
  - [x] thin extrude (its version filled in holes, ignored the taper and left faces without names)
  - Not used: nested components (crash when two name each other), face patterns (copies float off
    curved faces), Heal (Stitch does it already), Align Edge/Point and drawing tolerances (done here, in
    the app and tested), its status changes and reports.
- [x] **Work package for the other AI** (folder "Other AI Work/Work Package 2026-12-19", not in git):
      control-point splines and conics, faster buckling, gravity and sliding supports, support interfaces,
      nesting on several sheets, gyroid lattice, user guide. Crates it has: sketch, fea, slice, mesh.
- [x] Components in the app, and components inside components (CP-01); repeated occurrences of one component are still to do
- [x] Boss, snap fit, and lip and groove (PL-02); rest is still to do
- [x] Align onto planes and axes, taking bodies along (SO-21)
- [x] Flanges on bent sheets, set in, with reliefs (SM-02); downward bends mended
- [x] Tables of one's own on drawings (DW-05)
- [x] Hole tables that follow the model (DW-05)
- [x] Components placed again, following their original (CP-01)
- [x] Rest (PL-02)
- [x] Balloons that can be moved, properties in the drawing's parts list (DW-05, CP-08)
- [x] Broken views (DW-01)
- [x] Arc length, chamfer and jogged radius dimensions (DW-02)
- [x] Jogged lengths (DW-02)
- [x] Review of 2026-12-23 (another Claude): eight bugs, each confirmed and fixed
- [x] Cancel in a dialog that made its own sketch took back the last step, whatever that was
- [x] Materials of your own, and appearances on single faces (CP-09)
- [x] **Check the package's result the same way** when it comes back, then bring it in. Its gravity broke shape
      optimisation, free parts got absurd answers, support gaps ate the dense layers, and its lattice did not
      close: all mended or rewritten, and joined to the app.

## Done earlier (2026-12-16/17), for reference

- [x] GPU path-traced render: frame the view with the view cube, Start/Stop, Draft/Normal/Excellent/Infinite
- [x] Turntable into one user-chosen folder (+ looping GIF)
- [x] Depth of field, focal length; procedural textures; per-body texture choice
- [x] Sketch AutoConstrain

## Paused 2026-12-24 (usage limit): resume here

- [x] Loft/Sweep/Coil dialogs (app `paths.rs`): try them in the running app (rails, centreline, guide, path by clicking), add a windowless test, user guide
- [x] Read and merge what the helpers sent meanwhile (`link.py list`), then start `wait` again
- [x] See that the CI passes again and installers are published (it failed on Windows from the decals commit to 109b91e)
