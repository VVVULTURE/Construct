# Construct user guide

Construct is a parametric solid modeller. You draw a shape, give it thickness, and then change your
mind later: every step stays on a list, and editing an earlier step updates everything after it.

This guide covers the everyday things. [FEATURE_STATUS.md](../FEATURE_STATUS.md) says of every feature
what works, how far it was tested and what is missing.

## Starting out

When Construct opens it shows a home screen with your recent designs. Pick one to open it, or choose
**File → New** for an empty document.

A new document starts in the **DESIGN** workspace, which is where solid modelling happens. The other
workspaces are listed further down.

## The three things you do most

1. **Sketch.** Press `S`, then `Enter`. `S` opens the command search, where Sketch stands first, and
   `Enter` starts it. Then click a plane or a flat face to draw on. (Or click the face first, then
   Sketch.)
2. **Extrude.** Press `E`. This gives thickness to a closed profile in a sketch.
3. **Fit.** Press `F` at any time to fit the model to the window.

Type into the command search to find any other command; the arrow keys choose and `Enter` runs it.
You can always click a face, edge or body first and the tool after, or the other way round.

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
| `D` | Dimension what you selected |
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
| `Delete` | Delete the features selected in the timeline |
| `V` | Hide or show the selected bodies |
| `1`, `2`, `3` | Select with a window, a freeform loop or a brush |
| `Ctrl+A` | Select everything |
| `Ctrl+Z`, `Ctrl+Y`, `Ctrl+S` | Undo, redo, save |
| `Esc` | Cancel whatever is in progress, then clear the selection |

## The mouse

- **Middle-drag** orbits. **Shift + middle-drag**, or **right-drag**, pans. The wheel zooms.
  Edit → Preferences can make the middle button pan instead; the Help menu says which is set.
- **Left-drag on empty space** selects: drag towards the right for a window selection (only what is
  fully inside), towards the left for a crossing selection (anything touched).
  Where nothing of a body is caught, it takes what is drawn there: profiles, points or lines of
  sketches, or construction planes.
- **Drag the view cube** to orbit too. The mouse is held while you do, so it never reaches the edge of
  the screen, and is back where it was when you let go.
- The **SELECT** menu says what a click or a drag takes: one kind only (Body, Face, Edge or
  Component), or whatever its filters allow, corners and the closed profiles and points of sketches
  among them (sketch curves can be switched on there). What is selected first is what the next tool
  works on. Two selected corners show the distance between them. **By Boundary** takes the bodies inside or outside a box, cylinder or sphere
  that you put round a body and size with arrows or numbers.
- **Right-click the model** opens a menu that begins with your last command.
- Holding **Alt** while sketching places points freely rather than snapping.

## Menus

**File** — Home, New, Open, Save (`Ctrl+S`), Save as, Version history; import (STEP, IGES, STL, OBJ and
3MF), Derive from another Construct design, DXF or SVG as a sketch; drawings as SVG, DXF or PDF, one
exploded too; and export to STEP, IGES, 3MF, STL (binary or ASCII) and OBJ.

**Edit** — Preferences, Undo (`Ctrl+Z`), Redo (`Ctrl+Y`), Parameters.

**View** — the seven standard views (Front, Back, Left, Right, Top, Bottom and Home isometric), Fit all
(`F`), an orthographic toggle, visual style, and switches for the grid and for sketches.

**Add-ins** runs small scripts that build things. **Help** shows the version, the mouse and the keys.

## Workspaces

The workspace switcher at the top left changes which tools are shown:

| Workspace | For |
|---|---|
| DESIGN | Parametric solid modelling |
| SURFACE | Surfaces, patches and stitching |
| SHEET METAL | Sheet metal parts |
| MESH | Mesh work |
| SIMULATION | Analysis |
| MANUFACTURE | Printing and milling |
| RENDER | Images |
| DRAWING | Drawings |

## Tools

Each workspace has a toolbar, with the rest of its commands in the drop-downs under the icons. Some of
them:

**From a sketch:** Extrude, Revolve (about an axis), Sweep (along a path), Loft (through several
profiles; click them one after another), Rib (a wall from an open chain of lines), Web (each separate open line becomes a wall).

**Holes:** pick a flat face and Hole, in either order. Centres says where they go: at the points of a
sketch, so far from two straight edges (click them, then type the distances), or over points: construction
points, corners, points of sketches, and round edges for a hole in the same middle. With the edges or
points selected along with the face, Hole takes them at once. Type makes a counterbore or countersink.

**Added to a body:** Boss (posts with holes and ribs), Hole, Thread (modelled metric thread), Coil
(helical sweep), Pipe (tube along a path), Text (emboss or engrave), Emboss (sketch profiles raised on flat or curved faces or sunk in), Snap Fit and Lip and Groove for
closing a case, Rest.

**Primitives:** Box, Cylinder, Sphere, Cone, Torus.

**Copying things:** Rectangular Pattern, Circular Pattern, Pattern on Path, Mirror, Feature Pattern,
Face Pattern, Feature Mirror, Face Mirror.

**Changing a body:** Fillet, Chamfer, Shell (hollow it out), Draft (tilt faces),
Scale, Combine (join, cut or intersect), Split Body, Split Face, Thicken, Press Pull, Offset, Offset Body, Replace
Face, Delete Face, Move/Copy, Align, Lattice (fill a part with a light pattern under a solid skin; it
becomes a mesh).

**Mending a damaged import:** Repair turns faces that look the wrong way, sews gaps, covers missing flat
faces and makes a closed skin a solid. It lists what it mended and what is left.

**Reference geometry:** Offset Plane, Plane at Angle, Plane 3 Points, Midplane, Tangent Plane, Plane
Along Path, Axis, Axis Through Cylinder, Axis Normal to Face, and points: on a corner, at the middle of
an edge or ball, or where lines and planes meet. Joints and Align take all of these.

**Motion Study** (under ASSEMBLE) moves several joints, each on its own timing. New starts one, Add joint
puts a joint in it. Click a joint's strip to add a point, drag a point along to change when it happens, and
type its angle or offset under Points. Play shows it in the view; the design itself does not move. Check for
collisions looks at every few steps and lists where parts overlap or come closer than the smallest gap:
click a line to see it.

**Assembly and measurement:** New Component, Place Again, Joint, As-Built Joint, Constrain, Measure,
Zebra Analysis (reflection stripes that kink where faces are not tangent).

## Files

Your design is saved as a **`.construct`** file. It holds the whole history, so reopening it rebuilds
the model from the list of steps rather than from a finished shape.

Every save keeps a version. **File → Version history** lets you look at them, name them, and bring one
back.

Bodies derived from another Construct design are kept in this one. When that design changes, the feature
says so and you choose when to take the new version.

## Simulation

The SIMULATION workspace answers three questions: will it hold, how hot does it get, and do parts
collide. Each is a short list of numbered steps that say what is required and what is still missing.

For strength, choose the part and its material, the faces that are held, and what pushes on it:

- **Held**: faces that cannot move at all, or a *sliding support*, held along some of X, Y and Z and free
  along the others.
- **Force**, **Pressure**, the part's **own weight**, or a **force at a distance**, such as a weight on an
  arm bolted to the part.

The result is the stress and the movement, painted on the part, with the safety factor. A part that can
still move is refused, with the ways it can move. Run it again with a finer detail before you trust the
numbers; FEATURE_STATUS.md says how they were checked. *Check buckling* is for long, thin parts.

## Printing and cutting

In MANUFACTURE, **3D Print** checks that a part is closed, can turn it to need least support and lay several on
the bed, and either exports it for your slicer or slices it to G-code itself. Supports can leave empty
layers towards the part, so that they break off, and end in some denser layers for a smoother side.
**Milling** makes 2.5D toolpaths.

The command line program `construct` can do more: `construct nest` lays flat parts out on sheets for a
laser or router and lists what does not fit, and `construct help` shows the rest.

## When something goes wrong

The line at the bottom says how long the last update took and, in red, how many features failed. Point at
the red items in the timeline to read why. A feature that fails leaves the model as it was before it, and
the ones after it go on if they can.

While you are in a sketch, `Ctrl+Z` and `Ctrl+Y` go through the edits made in that sketch since you
opened it. Once it is finished, the whole visit is one step.
