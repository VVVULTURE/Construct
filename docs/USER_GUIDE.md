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

**Newer versions.** When Construct starts it asks GitHub whether there is a newer release, and if so shows it in the lower right
corner. *Download* puts it into your Downloads folder and compares its checksum with the one GitHub gives; nothing is installed until
you press *Install now* (Windows installer) or open the file yourself. *Skip it* says nothing until there is a version after that one.
Help → *Check for updates…* asks at once, and Edit → Preferences switches the question at the start off. Nothing about you or your
designs is sent.

## The three things you do most

1. **Sketch.** Press `S`, then `Enter`. `S` opens the command search, where Sketch stands first, and
   `Enter` starts it. Then click a plane or a flat face to draw on. (Or click the face first, then
   Sketch.)
2. **Extrude.** Press `E`. This gives thickness to a closed profile in a sketch. Every shape that lines enclose
   can be clicked, also a circle in a rectangle or what lies between lines that cross. Click several to take them together.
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
| `Enter` | Finish a spline, or the shape whose size you are typing |
| a digit, `Tab` | Type the sizes of the shape you are drawing (see below) |
| `Delete` | Delete the selection |
| `Esc` | Back out of the current thing; press it again to leave the sketch |

**Type sizes while you draw.** After the first click of a line, rectangle, circle, arc, polygon or slot, small
boxes beside the shape show its sizes as the mouse moves. Type a number and it goes into the first box; `Tab` goes to the
next one. What you typed stays, and the mouse leads the rest. `Enter` or a click places it. Each typed size becomes a
dimension, which you can change later. It may be a formula, a parameter's name or have a unit (`2*w`, `1 in`); for one that
begins with a letter press `Tab` first, since letters alone choose tools. `Esc` lets go of the typed sizes, and once more of
the shape. Good to know:

- Angles of lines and slots are from the sketch's X axis, 0 to 180 degrees to the side the mouse is on; `-30` is always
  below. The dimension stands on a level construction line. 0, 90 and 180 make the line horizontal or vertical instead.
- The angle of an arc is how far it goes round, counter-clockwise. Over 180 degrees its dimension is the angle left over,
  such as `360 deg - 250 deg`.
- Width and height of a centre rectangle, and the width of a slot, are whole sizes. The sides of a polygon are a number and
  no dimension.
- The boxes show the design's unit, which is also what a bare number is taken in.
- With only the width or the height of a rectangle typed, and the mouse on a point, the other size keeps following that point.
- A size that the sketch has already is not added again, and you are told.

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

- **Middle-drag** pans, **right-drag** orbits; with Shift held it is the other way round. The wheel zooms.
  Edit → Preferences can swap them, as it was up to 0.1.0.253; the Help menu says which is set.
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

**Add-ins** runs lists of commands and scripts that build things (see Scripts). **Help** shows the version, the mouse and the keys.

## Workspaces

The workspace switcher at the top left changes which tools are shown:

| Workspace | For |
|---|---|
| DESIGN | Parametric solid modelling |
| SURFACE | Surfaces, patches and stitching |
| SHEET METAL | Sheet metal parts |
| MESH | Mesh work |
| SIMULATION | Analysis |
| 3D PRINT | Looking parts over for printing, and opening them in your slicing program |
| RENDER | Images |
| ANIMATION | Exploded views and videos |
| DRAWING | Drawings |

## Tools

Each workspace has a toolbar, with the rest of its commands in the drop-downs under the icons. Some of
them:

**From a sketch:** Extrude, Revolve (about an axis), Sweep (along a path), Loft (through several
profiles; click them one after another), Rib (a wall from an open chain of lines), Web (each separate open line becomes a wall).

**Loft** goes through its profiles freely, or as you say in its dialog: Rails are curves its skin follows
(press Rails, then click curves in the view; each has to cross the outline of every profile, and profiles
with corners need one through every corner). Centreline is a path the profiles are carried along. Start
and End can leave their profile square to it. A flat face of a body can be a profile as well: there Smooth
goes on from the faces beside it without a crease. Close goes from the last profile back to the first.
**Sweep** can twist on its way, end larger or smaller, stop part of the way, keep its direction, or turn
with a Guide beside the path. A curve is clicked together with all that is joined to it end to end.

**Holes:** pick a flat face and Hole, in either order. Centres says where they go: at the points of a
sketch, so far from two straight edges (click them, then type the distances), or over points: construction
points, corners, points of sketches, and round edges for a hole in the same middle. With the edges or
points selected along with the face, Hole takes them at once. Type makes a counterbore or countersink.

**Added to a body:** Boss (posts with holes and ribs), Hole, Thread (modelled metric thread), Coil
(helical sweep), Pipe (tube along a path), Text (emboss or engrave), Emboss (sketch profiles raised on flat or curved faces or sunk in; **Wrap round the face** lays them round a post or a hole in their true size), Snap Fit and Lip and Groove for
closing a case, Rest.

**Primitives:** Box, Cylinder, Sphere, Cone, Torus.

**Copying things:** Rectangular Pattern, Circular Pattern, Pattern on Path, Mirror, Feature Pattern,
Face Pattern, Feature Mirror, Face Mirror.

**Paths** of Sweep, Pipe, Pattern on Path and a plane along a path, and the rails, guides and centreline of a loft or
sweep, can be a sketch or **edges of a body**: click *Path* in the dialog and then the edges, or select them first. They have
to be straight or round, lie in one plane and run on from one another. A face selected first stands for its outline.

**Changing a body:** Fillet, Chamfer, Shell (hollow it out), Draft (tilt faces),
Scale, Combine (join, cut or intersect), Split Body, Split Face, Thicken, Press Pull, Offset, Offset Body, Replace
Face, Delete Face, Move/Copy, Align, Lattice (fill a part with a light pattern under a solid skin; it
becomes a mesh). A Mesh to B-Rep of more than 100,000 triangles, or a Lattice that by an estimate comes to
more than 3,000,000, is not shown beforehand: its dialog says how many, and OK makes it.

**Move/Copy** takes whole bodies, or with **Faces** chosen in its dialog the faces of a solid: click all that
belongs together, such as the wall, the top and the hole of a boss, and pull. Rounded edges beside them
go along, as they do with Press Pull and Draft.

In designs from version 0.1.0.245 or before, a cut or join that only touched a flat face has left its outline there and parted
the face; such steps stay as they are, so that nothing after them changes. To be rid of an outline, delete that step and
make it anew.

A click on an edge for Fillet or Chamfer takes the edges that run on from it without a
corner as well, such as the whole rim of a slot. Clear **Tangent chain** in the dialog to pick
them one by one.

The size of a **Fillet** is a radius, a chord length (the same width of round whatever the angle between
the faces), two distances (*Asymmetric*, one on each face; *Conic* makes it sharper or flatter by its rho,
0 to 1), or a radius that changes along the edges (*Variable*). **More edges, another size** adds edges with a
size of their own to the same step, so that the corners where they meet are made for both. **Full round** takes a face instead, such as the top of a rib: it
gives way to a round that touches the faces on both sides of it.

**Mending a damaged import:** Repair turns faces that look the wrong way, sews gaps, covers missing flat
faces and makes a closed skin a solid. It lists what it mended and what is left.

**Reference geometry:** Offset Plane, Plane at Angle, Plane 3 Points, Midplane, Tangent Plane, Plane
Along Path, Axis, Axis Through Cylinder, Axis Normal to Face, and points: on a corner, at the middle of
an edge or ball, or where lines and planes meet. Joints and Align take all of these.

**Close Loop** (under ASSEMBLE) makes a mechanism of a chain of joints, a linkage for one. Put the parts in place first, then join them one after
the other from the part that stays: with As-Built Joint they stay where you made them. The last connection is not a joint but Close Loop: click the
two holes that are to meet. Give a value to the joint that drives (its angle) and leave the others blank: they go along. Right-click a joint in the
timeline and choose Play Motion to see it move. Where the mechanism locks, it stops and the step says at which angle.
**Drag Joints** (under ASSEMBLE) moves the parts by hand: drag one and the rest goes along. The joint that drives keeps the value where you let go,
unless it takes it from a parameter. Esc ends.

**Motion Study** (under ASSEMBLE) moves several joints, each on its own timing. New starts one, Add joint
puts a joint in it. Click a joint's strip to add a point, drag a point along to change when it happens, and
type its angle or offset under Points. Play shows it in the view; the design itself does not move. Check for
collisions looks at every few steps and lists where parts overlap or come closer than the smallest gap:
click a line to see it.
*Smooth starts and stops* makes the joint gather speed and slow down instead of moving evenly.

**Assembly and measurement:** New Component, Place Again, Joint, As-Built Joint, Close Loop, Drag Joints, Constrain, Measure,
Zebra Analysis (reflection stripes that kink where faces are not tangent).

## Parts moulded in plastic

## Scans and sculptures

In the Mesh workspace, **Mesh to Form** makes a smooth solid of a rounded mesh: a scan, or something sculpted. Choose how
many faces go along its longest side, *Work it out*, read how far the form is off the mesh, and *Add to the design*.
Double-click the new step to pull on its cage. Holes in the mesh are closed first. Sharp edges come out rounded; for parts
with flat faces and sharp edges use Mesh to B-Rep.

DESIGN > INSPECT > **Compare Scan** holds a scanned or printed part against its model. Choose the model and the scan,
a mesh in the design or a file (STL, OBJ, 3MF, in millimetres), say what is good enough and press *Compare*. The scan is
laid onto the model however it is turned; choose *From where it is* when the part looks alike from several sides. Green is
good, yellow to red has too much, light to dark blue too little, grey has nothing of the model near it. It
looks from the scan to the model: a place that was never scanned is not told of.

DESIGN > INSPECT > **Design Advice** looks at every visible solid as a part to be moulded. Choose the
plastic and the way the mould opens. It lists walls that are too thin or too thick, places where the
thickness changes a lot, what would be caught in the mould (*undercut*), walls with too little draft, and
gaps so narrow that the steel between them would be thin. Click one to select its face; rest on it to
read what helps. *Thickness* colours every wall instead, from blue (thin) to red (too thick).

*Edit* changes the values for this design. The wall thicknesses are those Protolabs publishes for each
plastic; the other values are starting points, and the maker of the mould has the last word.

## Values that depend on others, and rules

Any field can choose its value: `if(length > 100 mm, 5 mm, 3 mm)`. Compare with `<`, `<=`, `>`, `>=`,
`==` and `!=`, and put comparisons together with `and(..)`, `or(..)` and `not(..)`.

Under MODIFY > **Configurations** a design can have rules. *Features only while…* keeps features only as
long as something holds: a rib only while `length > 100 mm`. *Values never…* forbids a combination and says
why. A rule acts as soon as a value changes. A row of the table that breaks one is marked with a red **!** and
cannot be used.

## A script as a feature

In the Script window, *Add as a feature* puts the script into the timeline. Its inputs become fields of the
feature, which take expressions with your parameters, and what it makes is worked out anew whenever one
changes. It can stand on a face and be joined to or cut from a body. The script starts from an empty design,
so it does not see the bodies around it.

A design from somebody else can have such scripts in it. They do **not** run until you open the feature,
look at the script and click *Let this script run*. That holds for exactly that text, in every design.

## Surfaces within curves

SURFACE > CREATE > **Loft** goes through its sections. Choose *Rails* and click curves that cross every
section, and the surface follows them too. Two curves and two rails that meet at their ends make a surface
within four edges.

## Patterns over a face

DESIGN > CREATE > **Geometric Pattern**, then a flat face, covers it with circles, squares, hexagons or
triangles, for a grille, a sieve or grip. Give the spacing and two sizes: the size goes from the first to
the second from the middle out, across the face, or from the rim in. The pattern keeps clear of the rim
and of holes. *Cut* with no depth goes right through; *Join* makes them stand on the face.

## Free-form shapes

DESIGN > CREATE > **Create Form** starts with a rounded box, plane, cylinder, ball or ring. The blue
lines are its cage: the smooth body is drawn towards it. While the form is open the toolbar has its tools.

* **Pick** points, edges or faces by clicking; Shift adds, a double-click on an edge takes its whole line.
* **Move** them with the arrows or the dot in the middle, or turn and scale them (Handles, in the panel).
  Hold Alt as you begin to drag faces, and they are drawn out of the form.
* **Soft over** takes the points round them along, less the further away. **Both sides of** does
  everything on the other side of the form too.
* **Slide Edge** moves a line of edges sideways, **Bevel Edge** puts a row of faces in its place, and **Insert Point** cuts single faces, without going right round. Their amounts are under *Tools*.
* **Alike round** makes every change in as many places round an axis, for a form that is alike there; **Circular** makes such a form from one part of it.
* **Crease** makes edges sharp, **Insert Edge** adds a line where more shape is needed, **Bridge** joins two
  faces, also straight through the form, **Thicken** makes a wall of an open form.
* **Pipe**, **Draw Sketch** and **Turn Sketch** make the form from a line of a sketch: press one, then click the line.
* **Sweep Sketch** carries a line of a sketch along another: click the line, then the path. **Loft Sketches** runs a skin through several lines: click them in turn, then *Make it*.
* A tool pressed with nothing picked waits for your clicks. Ctrl+Z steps back inside the form.
* **Finish Form** makes it one step of the timeline; double-click that step to go on shaping.

An open form is a surface; closed, it is a solid for holes, joins and cuts. Shell does not work on
rounded forms: use an open form and Thicken instead.

**Blend** (Surface → Create) joins two runs of edges by a smooth surface: click the edges of the first body, then those of the other. Each side only touches its edges, is tangent to the faces beside them, or bends as those do; *Other face* takes the edges' other face, and a larger weight holds longer to that face's way. *Stitch* then makes one skin of it all.

## With and without history

Every step goes into the timeline and can be changed later. When that is not wanted:

- **Bake history** (Design, Modify) puts the bodies in the place of the features before the timeline's marker. What comes after the marker goes on working, as bodies, faces and edges keep their names. If something would come out otherwise it says so and changes nothing.
- **Work without history** (Design, Modify) does that after every step by itself. Sketches and planes stay where they are, also when the face they were on moves. The timeline says "Without history"; **Keep history** beside it goes back to steps being kept.

Undo works as always, and brings baked features back.

**Find Features** (Design, Create) goes the other way: it finds the holes, chamfers and rounded edges of a solid without history, such as one from a STEP file. Click one in the list to see it in the model, untick what should stay as it is, and the rest become features in the timeline. Each has been taken off and made again to see that the body stays the same.

## Animation

Choose ANIMATION in the workspace list. A *storyboard* is a list of things that happen by time; the
design itself stays as it is. The strip at the bottom is its timeline: drag along the ruler to see
another time, drag a bar to move it, or the end of a bar to make it longer.

1. Press **+** for a storyboard. It begins with the view as it is now.
2. **Explode** pulls the assembly apart, **Explode All** down to the innermost components. On the right,
   choose how far, along which direction, and whether one part goes after another.
3. **Transform** moves one part: click it, then drag the arrows or the ring, or type numbers on the right.
   A body in a component takes the whole component along.
4. **Home** brings parts back, **Show** and **Hide** do what they say, **Colour** paints them.
5. To lead the view, go to a time, turn the model as you want to see it, and press **View**.
6. **Motion** plays a motion study of the design, with its joints.
7. **Publish** makes a video. GIF and single pictures always work; MP4 and WebM need the free program
   ffmpeg on your computer. The light and ground are those of the Render workspace.

A new action begins at the time shown, takes as long as "New actions" says, and the timeline goes on to its
end, so one press after another makes one thing happen after another. Delete takes the chosen action away.

## Files

Your design is saved as a **`.construct`** file. It holds the whole history, so reopening it rebuilds
the model from the list of steps rather than from a finished shape.

Every save keeps a version. **File → Version history** lets you look at them, name them, and bring one
back. *Release* says that a version is the one to make: it gets a revision (A, B, … or 1, 2, …), what changed and
who approved it, and is kept for good. In a drawing, *Revisions → Take from the releases* fills the revision table.
Part numbers are given in the Parts List: *Number the parts from* P-001, or whatever yours begin with.

Bodies derived from another Construct design are kept in this one. When that design changes, the feature
says so and you choose when to take the new version.

## Simulation

The SIMULATION workspace answers three questions: will it hold, how hot does it get, and do parts
collide. Each is a short list of numbered steps that say what is required and what is still missing.

For strength, choose the part and its material, the faces that are held, and what pushes on it:

- **Held**: faces that cannot move at all, or a *sliding support*, held along some of X, Y and Z and free
  along the others.
- **Force**, **Pressure**, the part's **own weight**, or a **force at a distance**, such as a weight on an
  arm bolted to the part. Pick a face and add a force: it stands square to the face. Plus pushes into the
  face, minus pulls on it, and three angles lean it about X, then Y, then Z of the design. Several faces share a force by
  their areas, each pushed square to itself. *By X, Y and Z* gives the same force along the axes instead. A pressure can
  lean as well, on flat faces. A face that looks every way round, such as the whole side of a rod, has no one direction:
  use a pressure there, or X, Y and Z.

The result is the stress and the movement, painted on the part, with the safety factor. A part that can
still move is refused, with the ways it can move. Run it again with a finer detail before you trust the
numbers; FEATURE_STATUS.md says how they were checked. *Check buckling* is for long, thin parts.

The **Generative** workspace makes a new part between places you choose, from nothing. Held places are green, pushed ones red; drag the knobs at a force's arrow to change it. Click the places (bodies, faces, or a
typed point), say which are held and what pushes on the others, which bodies to stay clear of, how strong
and how thick it must be and how it will be made. A run takes minutes. Under *Compare several* it does the
same for other materials and thicknesses, and shows the outcomes side by side. Click an outcome's picture or its dot in the chart to see it in the view. *Add the shape* puts it in the design as a mesh, *Add as a solid* as a form you can edit, joined with its places; check the final part again by a strength study.

**Something is in the way?** Say so under *Stay clear of*, and the new part goes round it. **+ Bodies** takes bodies of the design, such
as a shaft or a motor, each with a distance to keep. **+ Area** makes a box, a cylinder or a ball that is there for the study alone:
type its middle and its size, or drag its knobs in the view (a dot on another area takes that one in hand). Areas are red, and nothing of the new part enters them. So to join the ends of two rods
past a third one between them: click the two end faces as places, hold one, push on the other, and choose the third rod under
*Stay clear of*.

**How sure is the safety?** The search works with small cubes, which can show half of the true stress in a thin member that is bent.
So the finished part is judged by a study whose elements follow its surface, prints too, and gets thicker where the stress is too high.
Beside the result it says what its figures come from. A part that is joined with bodies as its places is still judged with cubes:
where that could matter Construct says so. Take a finer detail then, and check the finished part in the Strength tab.

You do not know what it has to carry? Choose **I do not know: just connect them sensibly**, say how much of the room it may
take, and *Suggest shapes* makes four: heavier and lighter, with thick and with thin members, each stiff every way. Take the
one you like as a solid. Nobody knows how strong it is then, and no safety factor is shown: look at it in the Strength tab
with the real loads before it carries anything that matters.

**How will it be made?** is always asked: nothing runs before you choose, and no number is filled in for you.

**Strength and supports are two answers.** For a print it is said beside the strength whether it needs supports: how much hangs in
the air, where, and which other way up would do without. What the search adds never hangs; a face you hold or load may, where
nothing in the part can be put beneath it. When you join bodies, the new part is made for being printed by itself. Tick **print the
places too** to print all of it as one: the new part then holds the bodies up as well.

- *CNC, 2D*: one outline all the way through, from one side. *3 axis*: from the sides you tick. *4 axis*: from any side
  round one axis. *5 axis*: from any side. Each asks for the **diameter of the tool**. For 4 and 5 axis 16 and 26
  directions are looked at; what is only reached from between them stays solid.
- *3D print*: which way is up, and the **lowest overhang angle** that prints without supports, counted from the bed: 0 lies
  flat, 90 stands upright. If you know how strong your prints are across their layers, as a share of the material's
  strength, enter it: the part is then made for that too. Left empty, the safety is that of solid material.
- *Cut from a sheet*: by laser, water jet or plasma, with the width of the cut. *Two-part mould or casting*: nothing is
  undercut, but the walls have no draft; add it yourself.
- *Unrestricted*: no limit of any machine. Only the cells limit it: nothing thinner than one and a half of them.

The finished part is then measured by itself, and the answer says what misses the limit and how much of it. *Add as a
solid* rounds its surface a little: for a print the undersides can get too low by that, and it says so.

Ask for the **Lightest that holds** with a safety factor, or for the **Strongest for its weight**: the highest safety
factor that was found for so many grams, or for a share of the full room. It looks in several ways and takes about five
times as long; Stop gives the best so far. It is a search, not a proof: now and then another run finds one a few percent
stronger. Below a safety of 1 it is said not to hold.
The same choice is in Simulation under *Lightest*. What that gives is smooth where material was taken
away, and has the faces, edges and holes of your part everywhere else.

Tick **warmer than when it was joined** if it gets hot or cold in use. All of it gets as warm; places that are held stand
still and do not grow, so the new part is pressed against them. More material does not help against that: when the
temperature alone is too much, it says so. The figures of the materials are those of room temperature, and warm they are
weaker: look up the yield stress at that temperature and enter it. In *Lightest* the temperature of the Strength tab
counts; one from a heat study is that of the whole part, and the lighter one gets warm in another way.

## Components

A component is a part or an assembly: bodies that belong together, move together and count as one part.
**New Component** makes one from the selected bodies. With nothing selected it makes an empty one and
you work in it at once.

**Working in a component.** Click the ring beside its name in the browser, or right-click it and choose
Activate. What you make next belongs to it, tools start from its own planes, the other parts stand back
in grey, and the timeline shows its part of the history. **Back to the Design** ends that.

**Its origin** is in the browser under its name: a point and three planes. It goes along when the whole
component is moved, by Move, Align, a joint or a constraint, so a sketch made on it later is where the
component is by then. What was drawn before that stays where it was drawn. Double-click it to say where
it is. In a joint, click *Point* under a component's origin to join by the origin; joined that way, the
two components stand alike.

**Another design as a component.** INSERT > Insert Design brings a Construct file in as a component with
an origin, its own components, materials and colours. The design keeps a copy, so it opens without the
file. Right-click the component and choose *Open Its Design* to work on it in a window of its own. Once
that is saved, the browser here says it has changed and offers *Update*. What you built on its faces
stays on them.

**Ground** (right-click) keeps a component where it is. A joint, Move or Align that would move it says so
instead.

**Edit In Place** (right-click a component that was inserted from another file): its design opens in this window, with the rest of the assembly standing round it in grey. **Finish** saves it in its own file and brings the change into the assembly; **Leave** goes back without saving.

What stands round the part can be used in it: click a flat face of a neighbour to begin a sketch on it, or tick **Project** in a sketch and click
its edges and faces. Extrude *to a face*, planes, axes, points and Align take neighbours as well. The part keeps a copy of that neighbour to measure from (**Around: …** in the timeline), so it opens anywhere by itself. When the
neighbour changes, edit the part in place again: it takes the change over and says so.

## Scripts

**Add-ins > Script** opens a window to write, open and run a script: a small program, in the
[Rhai](https://rhai.rs/book/language/) language, that builds things. Files ending in `.rhai` in the
add-ins folder are listed in the menu; clicking one shows it, and it runs when you click **Run**.

A script works on a copy of the design. What it makes goes in as one step, which one undo takes out
again. If it fails, nothing changes and the window says which line and why. Scripts cannot reach
files, the network or other programs, and are stopped when they take too long or too much memory.

```
// name: Row of posts
// about: Posts of growing height on a plate
// input count = 5 : How many
// input step = 12 mm : From one to the next

let step = value(step);
let plate = block(value(count) * step, step, 3);
for i in 0..value(count).to_int() {
    plate = join(plate, cylinder(3, 8 + 2 * i, [(i + 0.5) * step, step / 2, 0]));
}
fillet(edges(plate).filter(|e| e.kind == "circle" && e.middle[2] > 3), 0.5);
```

Numbers are in the unit of the design, and angles in degrees. Wherever a size goes, text works too:
`"5 mm"`, or a parameter such as `"width / 2"`, which the feature then keeps. Inputs come as text;
`value()` makes a number of it.

| Words | What they do |
|---|---|
| `param(name, size)`, `value(size)` | set a parameter; work a size out |
| `block(x, y, z)`, `cylinder(r, h)`, `cone(r1, r2, h)`, `ball(r)`, `ring(r, thickness)` | a solid; one more argument `[x, y, z]` places it |
| `sketch("XY")`, `sketch("XY", offset)`, `sketch(face)` | begin a sketch on a plane or a flat face |
| `s.line(a, b)`, `s.rect(a, b)`, `s.circle(c, r)`, `s.arc(c, r, from, to)`, `s.polygon(points)`, `s.spline(points, closed)` | draw in it, with points as `[x, y]` |
| `on_face(face, [x, y, z])` | where a point in space is in a sketch on that face |
| `extrude(s, d)`, `revolve(s, "Z", angle)` | a new body; add `"join"`, `"cut"` or `"common"` and the body to change one |
| `loft([s1, s2, face])`, `sweep(s, path)`, `pipe(path, diameter)` | the same, through sketches and flat faces in order, or along the lines of another sketch |
| `place(s)` | put the sketch in the design and give its number, for `feature()` |
| `join(a, b)`, `cut(a, b)`, `common(a, b)` | combine bodies; the first one stays |
| `fillet(edges, r)`, `chamfer(edges, d)`, `shell(body, open_faces, t)` | change a body |
| `shift(body, [x, y, z])`, `turn(body, "Z", angle)`, `rename(body, name)` | move, turn, name |
| `bodies()`, `faces(body)`, `edges(body)` | lists to look through |
| `volume(body)`, `area(body)`, `centre(body)`, `bounds(body)`, `overlap(a, b)` | measure; `exact(body)` is false where the first three come from a fine mesh |
| `feature(kind, #{...})`, `command(#{cmd: ...})`, `body(feature)`, `remove(feature)` | anything else, with the fields it has in a design's file |
| `print(...)` | say something in the window |

A face has `kind` (`"flat"`, `"cylinder"`, `"cone"`, `"ball"`, `"ring"`, `"free"`), `area`, `centre`,
`normal`, and `radius` and `axis` where it is round. An edge has `kind` (`"line"`, `"circle"`,
`"free"`), `length`, `start`, `end`, `middle`, and `radius`, `centre` and `axis` where it is a circle.
Both can be given as they are to the words that want faces or edges.

`construct run design.construct script.rhai --input count=8` does the same without the window. `--large`
allows steps that come to more triangles than the app shows without asking (see Mesh to B-Rep and Lattice).

## Printing

The **3D PRINT** workspace says whether the parts are closed and opens them in your slicing program, which does the
layers, supports and printing. Choose that program once, from those found on the computer or any other; from then on it
has a button of its own. You can keep several, and *Forget* takes one off the list. *Export* writes a 3MF or STL file
instead. *Fineness* says how far the triangles may stand off round faces.

Construct makes no programs for milling, turning or cutting machines: export STEP or DXF for the program that does. A design from
version 0.1.0.245 or before that has milling setups opens as ever, says that it has them, and keeps them when it is saved.

## When something goes wrong

**It takes too long.** After a second the bar at the bottom shows how long it has been working, and a **Stop** button. Stop takes the design back to what was last shown, and Redo does the step again. While a dialog is open only its preview is stopped, and OK then makes the step without one. Most steps end within a second or so; some, among them the check of a body, end only when they are done, and the bar says so while it waits.

The line at the bottom says how long the last update took and, in red, how many features failed. Point at
the red items in the timeline to read why. A feature that fails leaves the model as it was before it, and
the ones after it go on if they can.

While you are in a sketch, `Ctrl+Z` and `Ctrl+Y` go through the edits made in that sketch since you
opened it. Once it is finished, the whole visit is one step.
