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
- [ ] SM-01 sheet metal rules (designed, not started): `Document.sheet_rule` (name, thickness, bend radius, K-factor as
      expressions) set by a command; a blank field in Contour Flange, Edge Flange, Bend or Unfold takes the rule's value;
      add the rule to `feature_hash`, RenameParam and RemoveParam; built-in rules plus the user's own in UiSettings
- [ ] AM-03 saved printer and material profiles (`construct_slice::Settings` in UiSettings)
- [x] Inspector and Measure: exact sizes from the kernel, distance and angle between two picks
- [x] A full round rim is two halves in the kernel: highlight and pick it as one
- [x] SI-13 result points, comparing runs, reports (left: animation, a picture in the report)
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
  - [ ] buckling is slow (21 s for a 1,900-cell column, over a minute for a chunky 3,000-cell block): a faster solver
- [x] **Studies hidden** outside the Simulation workspace

## Done earlier (2026-12-16/17), for reference

- [x] GPU path-traced render: frame the view with the view cube, Start/Stop, Draft/Normal/Excellent/Infinite
- [x] Turntable into one user-chosen folder (+ looping GIF)
- [x] Depth of field, focal length; procedural textures; per-body texture choice
- [x] Sketch AutoConstrain
