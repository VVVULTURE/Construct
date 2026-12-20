# Construct user guide

Construct is a parametric solid modeller. You draw a shape, give it thickness, and then change your
mind later: every step stays on a list, and editing an earlier step updates everything after it.

This guide describes what the program does as it is built. Nothing here is aspirational.

## Starting out

When Construct opens it shows a home screen with your recent designs. Pick one to open it, or choose
**File → New** for an empty document.

A new document starts in the **DESIGN** workspace, which is where solid modelling happens. The other
workspaces are listed further down.

## The three things you do most

1. **Sketch.** Press `S`, then `Enter`. That opens the command search with Sketch already typed; press
   `Enter` again and it starts a sketch. You then pick a plane or a flat face to draw on.
2. **Extrude.** Press `E`. This gives thickness to a closed profile in a sketch.
3. **Fit.** Press `F` at any time to fit the model to the window.

`S` is the command search, not the Sketch tool. Typing into it filters commands; `Enter` runs the one
highlighted.

## Keys

These work while you are drawing in a sketch:

| Key | What it does |
|---|---|
| `L` | Line |
| `R` | Rectangle |
| `C` | Circle |
| `A` | Arc |
| `P` | Point |
| `S` | Select |
| `X` | Toggle construction geometry (lines that guide but do not become edges) |
| `D` | Add a dimension to what you selected |
| `F` | Fit the view |
| `Enter` | Finish a spline |
| `Delete` | Delete the selection |
| `Esc` | Back out of the current thing; press it again to leave the sketch |

Outside a sketch:

| Key | What it does |
|---|---|
| `S` | Command search |
| `E` | Extrude |
| `F` | Fit the view |
| `Delete` | Delete selected features |
| `Esc` | Cancel whatever is in progress, then clear the selection |

## The mouse

- **Middle-drag** orbits. **Shift + middle-drag**, or **right-drag**, pans. The wheel zooms.
  There is a preference that swaps these two behaviours; the Help menu always tells you which is
  currently set.
- **Left-drag on empty space** selects: drag towards the right for a window selection (only what is
  fully inside), towards the left for a crossing selection (anything touched).
- **Right-click the model** opens a marking menu that repeats your last command.
- Holding **Alt** while sketching places points freely rather than snapping.

## Menus

**File** — Home, New, Open, Save (`Ctrl+S`), Save as, Version history, then import and export:
STEP, IGES, STL (binary or ASCII), OBJ and 3MF; DXF and SVG brought in as a sketch; STEP, IGES, STL,
OBJ and 3MF brought in as geometry. Drawings export as SVG, DXF or PDF, including an exploded view.

**Edit** — Preferences, Undo (`Ctrl+Z`), Redo (`Ctrl+Y`), Parameters.

**View** — the seven standard views (Front, Back, Left, Right, Top, Bottom and Home isometric), Fit all
(`F`), an orthographic toggle, visual style, and checkboxes for the grid and for showing sketches.

**Add-ins** and **Help**. Help also states the current mouse behaviour, the key list above, and the
version of the geometry kernel.

## Workspaces

The workspace switcher along the side changes which tools are shown:

| Workspace | For |
|---|---|
| DESIGN | Parametric solid modelling |
| SURFACE | Surfaces, patches and stitching |
| SHEET METAL | Sheet metal parts |
| MESH | Mesh work |
| SIMULATION | Analysis |
| MANUFACTURE | Preparing to print or machine |
| RENDER | Images |
| DRAWING | Drawings |

## Tools

The toolbar holds every command. The main ones:

**From a sketch:** Extrude, Revolve (about an axis), Sweep (along a path), Loft (through several
profiles), Rib (a wall from an open chain of lines), Web (each separate open line becomes a wall).

**Added to a body:** Boss (posts with holes and ribs), Hole, Thread (modelled metric thread), Coil
(helical sweep), Pipe (tube along a path), Text (emboss or engrave), Snap Fit and Lip and Groove for
closing a case.

**Primitives:** Box, Cylinder, Sphere, Cone, Torus.

**Copying things:** Rectangular Pattern, Circular Pattern, Pattern on Path, Mirror, Feature Pattern,
Face Pattern, Feature Mirror, Face Mirror.

**Changing a body:** Fillet (`F` rounds edges), Chamfer, Shell (hollow it out), Draft (tilt faces),
Scale, Combine (join, cut or intersect), Split Body, Thicken, Press Pull, Offset, Offset Body, Replace
Face, Delete Face, Move/Copy, Align.

**Reference geometry:** Offset Plane, Plane at Angle, Plane 3 Points, Midplane, Tangent Plane, Plane
Along Path, Axis, Axis Through Cylinder, Axis Normal to Face.

**Assembly and measurement:** Component, Place Again, Joint, As-Built Joint, Constrain, Measure,
Zebra Analysis (reflection stripes that kink where faces are not tangent).

## Files

Your design is saved as a **`.construct`** file. It holds the whole history, so reopening it rebuilds
the model from the list of steps rather than from a finished shape.

Every save keeps a version. **File → Version history** lets you look at them, name them, and bring one
back.

Geometry can be brought in as STEP, IGES, STL, OBJ or 3MF, and DXF or SVG can be imported as a sketch.
A design from another Construct file can be derived from, so changes to the original carry through.

## Simulation

The SIMULATION workspace runs analysis on a solid. Gravity, sliding supports and loads applied at a
distance are all available, and results include displacement and stress. A part that is not held
against moving is refused rather than solved, with a message saying which motion was free.

## Making something printable

The MANUFACTURE workspace prepares a model for printing or cutting. It nests flat parts onto sheets,
checking that they do not overlap and keeping a gap between them and from the sheet edge; anything
that does not fit is listed rather than silently dropped. Slicing produces G-code, and supports are
generated under overhangs with an interface layer where the part meets them.

## When something goes wrong

The status bar at the bottom reports how long the last recompute took and whether any feature failed.
A red count means one or more features errored — hover the red items on the timeline to see which and
why. The model keeps its earlier good shape rather than disappearing.

Undo (`Ctrl+Z`) steps back through your history. Note that undo is disabled while you are inside a
sketch; press `Esc` first.