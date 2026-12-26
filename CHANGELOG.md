# Changelog

Releases on GitHub are versioned `<crate version>.<build number>`; what each brought is in its notes there.

## Unreleased (0.1.x builds)

### Simulation

* A new force in Strength and Lightest stands square to the picked faces: one amount, plus pushes and minus pulls, and angles that lean it about X, Y and Z. Pressures on flat faces can lean too. Forces by X, Y and Z are still there, and older studies are as they were. A design with such a load is saved in format 10, which versions up to 0.1.0.260 refuse to open. On the command line it is `--push`.

### Modelling

* Fixed: most slanted planes that cross the rim of a cone were refused by Split Face and Split Body ("v parameter 20.00000004 outside [0, 20]").
* Hole: simple, counterbore and countersink holes at sketch points, blind or through all, with an optional drill-point tip.
* Extrude taper angle.
* Draft, Press Pull (offset faces) and Delete Face.
* Split Body by a plane, and uniform Scale about a point.
* Loft (ruled or smooth), Sweep along a chain of sketch lines and arcs, Coil, and modelled metric Thread.
* Each of these has a toolbar button and an edit dialog, and tests that check exact volumes.

* Copies of a component get the bodies and components it is given later.
* Meshes can be placed again, patterned and mirrored, and move with their component in joints and alignments.
* Align: to and from the corners of bodies, and onto points, lines and planes of sketches or a point given by its coordinates.
* Replace Face takes several faces at once, and origin and construction planes as the new level.
* Fixed: Replace Face cut off parts of the body that stood higher than the new level beside the face.
* Construction points, under CONSTRUCT: at corners and centres, where lines and planes meet, along a path. Axes and planes can be put through points by clicking them.
* Fixed: Axis Through Cylinder only worked on cylinders, not on cones, balls and rings, and a body could not be split by a ball.
* Fixed: a parameter used in the typed point of an Align was not renamed with it.
* Joints attach to corners, edges, round faces, the centres of balls and rings, construction points and points of sketches; what is selected before the tool is used.
* Click a profile or a point of a sketch, then a tool: the tool starts with it. Single curves too, with "Sketch curves" ticked under SELECT.
* Loft: click profiles in the view to put them in, change them or take them out.
* Fixed: Patch, Coil, Pipe, Rib, Contour Flange and others used the newest sketch even when another was selected.
* Fixed: the two sketch lists of Loft and Sweep could be mixed up with each other.
* Edge Flange on several edges at once.
* Fixed: while a feature was previewed, a click could pick edges the preview itself had made, and the feature then failed (Fillet and Chamfer by a whole face, Edge Flange and others).
* Sketch offset works on splines, ellipses and conics, alone or in a chain with lines and arcs.
* Ctrl+Z and Ctrl+Y inside a sketch, one edit at a time. Before, they did nothing there.
* The inner points of cut and offset splines show only while the curve is selected.
* Changed: on a closed shape Offset always goes outward and Offset (other side) inward; which way it went used to depend on how the shape was drawn. An offset too large for a side is refused instead of turning inside out.
* Sketch constraints: Tangent between a spline, conic or ellipse and a line, arc or circle anywhere along it, and Curvature (G2) where a spline or conic joins another curve.
* Extend works on splines, pieces of ellipses and conics.
* A constraint that cannot hold is refused and the drawing stays as it was. Before, it was added and the drawing was left bent out of shape.
* Splines with few points are drawn smoothly in sketches.
* DXF and SVG import keeps splines, ellipses, arcs and Bezier curves exact. Before, they became chains of short lines. Rounded SVG rectangles keep their corners.
* Dragging the view cube holds the mouse: it is hidden, never runs into the edge of the screen and touches nothing else, and is back where it was when you let go.
* On computers set to a light theme, half of the window was white and the menus could not be read. The window is dark everywhere now.
* Sketch: Ellipse arc tool, and Tangent between two splines, ellipses or conics.
* Windows, loops, painting and Select All also take profiles, points and lines of sketches and construction planes, where they catch no body.
* Construct no longer redraws its window all the time while nothing happens.
* Motion Study, under ASSEMBLE: move several joints, each on its own timing, play it and find where parts collide.
* Hole: counterbore and countersink in the dialog (they were only in files and scripts), and holes without a sketch, measured from two edges or over points and round edges.
* Drawings: bolt circles, a switch beside Centre lines.
* Drawings: Jogged line, a switch on a selected length that puts a zigzag in its line.
* Fixed: a click on a face of the view cube sets the view again (broken since holding the mouse came in).
* Fixed: a hole measured from an inner edge of an L, a U or a pocket goes where the face is. Holes placed that way before may move.
* Fixed: switching a finished hole to sketch points could not be saved; bolt circles on flanges round a bore; a changed joint kept motion studies from being edited; a collision check says when the design changed since; Play Motion with the Motion Study window open.
* Fixed: Cancel in a Hole, Boss or Snap dialog could undo a parameter added while it was open.
* Fixed: many designs with a freely placed sketch point could not be saved ("does not read back identically"). Numbers now come back from a file to the last bit.
* Fixed: saving while a sketch was open left out what was drawn in it, the copy for recovery did too, and closing the window then did not always ask.
* Tangent handles on the points of a spline: select a point, Add tangent handle, and drag its square end. The handle goes along with its point and can be constrained like any other.
* Sketches, fixed: rounding or chamfering a corner made a part with lengths on its sides grow; trimming a joint away could stop the whole sketch from solving; a dimension on points in line or in one place was called a conflict; centre rectangles could not be rounded at two of their corners; an arc was sometimes not cut at its start; trimming near the start of an arc took the wrong end.
* Profiles, fixed: a hole close to a round wall is a hole; curves that only pass close by are no longer said to cross; a circle drawn twice counts once; an outline that crosses itself is told, and an offset that would is refused.
* Import, fixed: a second file of the same name no longer replaces the first; names with ".." and numbers that are none no longer make a design impossible to save; SVG pages keep their shape and hidden layers stay out; more DXF units; mirrored 3MF parts are no longer inside out; damaged files are refused where they crashed or ran without end. The paper space of a DXF comes in only when its model space is empty.
* Saving over a damaged design keeps the damaged file, and the versions in it, beside it.
* A design that names a source on another computer no longer makes this one look there by itself; Update still does.
* `construct stress --optimize 0.3 --member 4`: a new, much faster shape optimiser with a smallest member size, several load cases at once, own weight, and bodies that stay solid or empty. Without `--member` the first one runs as before.
* 3MF files whose objects are made of components, or lie in several parts of the file, are read.
* STEP and IGES imports say when something in the file could not be read. Before, a body could be missing without a word.
* Fixed: repairing a mesh, or making a solid from it, filled in its hollows.
* Fixed: OBJ faces and mesh holes with a dent were covered with triangles lying over each other.
* Mesh files with small oddities (a byte too many, capitals, names in other encodings) are read; STL files that are cut short are refused.
* **Changed:** `round`, `floor` and `ceil` in expressions go to whole degrees and to whole ones of the design's length unit. They worked on radians and millimetres inside, so `round(2.3 in)` was 58 mm. Designs in millimetres that round lengths stay as they are; designs in other units that round lengths, and any that round angles, can come out different.
* Fixed: changing a parameter from `10 mm` to `10` in an inch design left the part at its old size.
* Fixed: `floor(0.6/0.2)` gave 2 instead of 3, one copy too few in a pattern.
* Fixed: a division by zero could be hidden by the next step of an expression, and give a size.
* Fixed: renaming a parameter missed simulation studies and configurations, and could change numbers such as `1e3`.
* Fixed: a file with a very deep expression, or a very long chain of parameters, ended the program.
* Emboss, under CREATE: sketch profiles raised on flat or curved faces, or sunk into them, and moved or turned on the way.
* Fixed: an STL, OBJ or 3MF exported from the app was as coarse as the screen, whatever fineness was chosen.
* Fixed: what was built on one piece of a split face could move to another piece when the face was split again.
* Fixed: interference and contact missed some overlaps. Undo no longer keeps a copy of the embedded files for every step.
* Changed: "100 mm^2" is refused, as it can be read in two ways; the message says how to write either. Circular patterns of more than 360 degrees, drill points outside 0 to 180 degrees and rings that run through themselves are refused too.
* When the geometry kernel breaks down on a feature, that feature gets an error and the rest of the design is still worked out, in the app, on the command line and in the MCP server.
* Work that was not saved: after a crash the Home page offers it again, each running Construct with a copy of its own. Opened, it is an unsaved design that knows which file it came from; that file is not changed.
* Fixed: undo with a tool open also undid the step before it; a tool or sketch that was refused was lost with all that was put in; deleting the sketch being drawn lost it.
* Fixed: things of the last design could still be selected, shown or applied after another was opened.
* Fixed: keys did things to the design behind the Home page and behind the question to save, and Escape in a text field of another window cancelled the open tool.
* Fixed: a file that was read-only once could never be saved again on Windows.
* Scripts: Add-ins > Script opens a window to write, open and run small programs with loops and conditions that build things and ask about them. What one makes is a single step to undo; one that fails changes nothing and names the line. Also `construct run FILE SCRIPT.rhai`, and `run_script` for AI assistants. An example is in `examples/addins`.
* Fixed: the round sides of holes and pins had no lasting names when several profiles were extruded at once, and were found again only by where they lie.
* Sketch: parts of ellipses stay ellipses, drawn, trimmed or imported. Both radii take dimensions, for whole ellipses too.
* Trim keeps the new ends on the curves that cut them, so the shape stays closed when a size changes.
* Trim, Break and Extend also see curves that only touch.
* **Turning, 3D finishing, plate cutting and nesting, important:** make programs from earlier versions again. A shaft with a shoulder was not roughed behind it, so the finishing pass took everything there at once; 3D finishing could cut into the part at a step (up to 0.8 mm with a flat cutter); cuts on large plates were off by up to half a millimetre; nested parts closer than the kerf cut into each other, which is refused now. Facing goes by the depth of cut.
* **Milling, important:** do not run milling G-code made with earlier versions; make it again. With step-downs over 1 mm (2 mm is the default) the tool moved at rapid speed up to a millimetre into the stock, what lay between two depth levels was not seen and could be cut into, and with a wide stepover the tool could go straight through thin walls. All three are fixed.
* Every milling program is read back and followed as the machine would before it is written. One that runs into the part, or makes a rapid move into material, is refused with the line and the depth.
* Components can be worked in: click the ring beside a component's name. What you make belongs to it, tools start from its planes, the other parts stand back, and the timeline shows its own part of the history.
* Components have an origin of their own, with planes to sketch on and a point to join by. It goes where the component goes.
* Components can be grounded, so that nothing moves them.
* `construct stress --lightest`: the least material that keeps a safety factor, checked in a stress study of the finished shape.
* Fixed: a conic with its three points in a line could leave a sketch that Finish refused, so that only Cancel led out. An edit like that is now taken back at once, with the reason.
* Insert Design, under INSERT and in the File menu: another Construct design as a component of this one, linked to its file. It brings its own components, materials, colours and names. When its file changes, Update takes the changes over, and joints and sketches on its faces hold. Right-click it for Open Its Design. On the command line: `construct insert`.
* On computers without a graphics card a render no longer runs on Windows' software device, which could take the program down. The turntable and the command line use the processor there.
* Rendering in the viewport works without a graphics card, on the processor, and goes on there when the card fails.
* Unsaved work is kept as a recovery copy at once when Construct has to close for a fault or a lost graphics card.
* The first render starts sooner: the tracing program is a quarter of the size, with the same pictures.
* Milling cuts level floors at their own height, also between two depth levels, and leaves no pillar in a pocket with a wide stepover. The simulation line says how much is left that the cutter could have reached.
* Dialogs and the panel on the right say "+Z side of Box1" or "rounding of Fillet2" in place of internal names.
* Fixed: a body could not be named in the panel on the right, and only one body could be named in the Derive dialog: what was typed did not stay.
* Fixed: faces no longer light up behind an open window.
* **Fixed:** a loft came out twisted, without a word, when its profiles were drawn from different corners or the other way round. Look at lofts made with earlier versions: they are worked out anew and may change.
* Loft: rails, a centreline, square ends with a weight, closing on itself, and profiles with holes. Sweep: twist, size at the end, a guide (growing with the distance to it if wanted), keeping its direction, and only part of the path. Paths, guides and rails are picked by clicking a curve. Coil can lean outwards.
* Fixed: a sweep along a single arc could start from its wrong end.
* Simulation has a tab Lightest: the least material that still carries the loads of the Strength tab, for any way of making, for printing without supports, for milling with a tool of a given radius, or cut from a plate. It can also limit how far loaded faces move, the lowest natural frequency and the largest thickness. The same on the command line: `stress --lightest` with `--print`, `--mill`, `--above` and `--thickest`.
* Turning takes the tool's round nose into account (0.4 mm unless set with `--nose`; 0 is a sharp point), so cones and shoulders come out to size without G41/G42. **The finishing cut now goes up to two nose radii past the chuck end of the part: mind the jaws.**
* Programs for turning, 3D finishing, profile cutting and nesting are read back line by line before they are written, as milling is, and refused with the line that would do harm.
* Printing: walls too thin for two lines get one line down their middle (0.25 to 0.45 mm walls were left out, 0.6 mm got half as much again as needed). What is still too thin to print is said, with layer and place.
* Fixed: bodies that overlap came out hollow where they overlap, in printing, resin, milling and profile cutting.
* Fixed: Repair and Mesh to BRep filled the hollow of a part that is inside out as a whole. Printing, resin, milling and cutting no longer mind faces of an imported mesh that look the wrong way.
* Animation workspace: storyboards with parts that move, turn, hide and take on colours, exploded views, and a view that is led from place to place. Drag actions along the timeline; publish as MP4, WebM, GIF or pictures. `construct animate` does it from the command line.
* Storyboards of large designs play smoothly: parts are drawn at another place instead of being made there anew.
* Simulation has a tab Join: the lightest part between chosen places, from nothing, for several materials, ways of making and thicknesses side by side. The wishes of Lightest are saved.
* Fixed: copies of bodies with a ring joined to them were damaged (edges off by up to 10 mm), could not be cut, and took a minute to check. Mirrored, scaled and stretched ones too.
* Parts made by Join can be added as a solid: a form whose cage can be edited, joined with the parts it lies between.
* Parts made by Join are smooth: holes, flat sides and distances to stay clear are exact, plates have straight cut sides, and the figures are those of the smooth part.
* Fixed: Save G-code refused programs for parts whose floors lie between two thousandths of a millimetre.
* Create Form: forms of many faces are made in a third of the time, and one that passes through itself says so.
* Create Form: Enter in a number ends the typing, not the form.
* Stop: when something takes more than a second to work out, a button in the bar at the bottom ends it and takes the design back to what it was.
* `construct join`: a study saved in the design joins chosen places (bodies, faces, points) by the lightest part that carries the loads, clear of what is in the way. A panel for it follows.
* Create Form, under CREATE: free-form shapes. Pull the points, edges and faces of a cage, and a smooth body follows; extrude, bridge, crease, thicken, mirror and more in a toolbar of their own, with undo inside. The result is an exact solid (or a surface while it is open) that can be bored, joined and exported like any other.
* Copies of a pattern: a sketch, fillet or hole on one copy could jump to another when a design was opened again, because their faces shared a name. Every face and edge now has a name of its own; designs saved before go to the face that was clicked.
* Configurations, under MODIFY: all configurations in a table, with a column for every parameter, feature and material that differs. Type a size, tick a feature off or choose a material in any row; the row in use changes the design.
* Mesh to B-Rep above 100,000 triangles and Lattice above an estimated 3 million say so before they are made, and are made on OK; `construct run` takes `--large` for them.
* The slicers say when a closed surface inside another is taken as solid.
* Render: clear bodies let what is behind them be seen, however many there are; carbon fibre looks alike on the processor and the graphics card; parallel views no longer cut the model open near by; upright pictures show all of a wide model; pictures of any size on the graphics card.
* Loft between flat faces of bodies, clicked like profiles. Smooth, at its start or end, goes on from the faces beside that one without a crease.
* Fixed: a loft with rails through round profiles came out lopsided, with creases along the first rail and at the quarters of the circle.
* Fixed: single empty rows in sliced layers where an edge lay exactly on a row.
* Holes too small for the cut are named when cutting and nesting.
* Fixed: faces made by Thicken from several faces could change their names after an undo and redo, and what was built on them was lost.
* Fixed: with a drawing sheet shown, Escape did not end a pick.
* Repair, under MODIFY: mends damaged imported bodies (faces the wrong way round, gaps, missing flat faces) and makes closed surfaces solid. It says what it mended and what is left. A file that comes in damaged says so.
* IGES files with open surfaces can be imported.
* Isolate, in the right-click menu of bodies and components, shows them alone for a while. `V` hides or shows what is selected.
* Selecting: vertices can be picked, and two of them show their distance. Selection priority is now Body, Face, Edge or Component. Select by Boundary takes the bodies inside, across or outside a box, cylinder or sphere round a body.
* Sketch: Extend lengthens a line or arc to the next curve. Trim and Break cut splines, ellipses and conics too, and what is left stays the exact curve. Trim and Extend show beforehand what a click will do. Points snap to these curves and stay on them, and a curve joined to the end of a spline or conic can be made tangent to it.
* Fixed: a spline, ellipse or conic anywhere in a sketch made Trim and Break fail on every curve.
* Mirror takes whole components (the image follows the original and is a part of its own), and construction planes and axes. Joined surfaces are sewn to their mirror image.
* Feature Mirror and Feature Pattern repeat several features in one step.
* Fixed: parts lists counted left-hand and right-hand parts as the same part.
* Lattice, under MODIFY: fills a part with the walls of a repeating pattern (gyroid, Schwarz P or diamond) under a solid skin, for light prints.
* Simulation: the part's own weight, forces at a distance, and sliding supports that hold a face only along some directions. A part that can still move is refused, with the ways it can move. Buckling is several times faster on computers with many cores.
* Sketch: control-point splines and conics.
* Printing: empty layers between supports and part, denser layers right under it, and from the command line boxes with or without supports. `construct nest --sheets N` goes on over several sheets.
* A user guide: docs/USER_GUIDE.md.
* Fixed: the program stopped when a mesh was too large for one graphics buffer (a few million triangles).
* Drawings: balloons on any view, also sections and details. They point at a place of the part that can be seen there, stand clear of lines and words, and can be left out one by one (Delete now leaves a balloon out; Put back returns a moved one).
* Fixed: in isometric and other slanted views some hidden edges of plain boxes were drawn as visible ones.
* Analyses can be kept with the design: Keep in an analysis's panel puts it into the browser's new Analysis folder, where it is shown, hidden, edited, renamed and deleted.
* Derive: place and turn what is brought in, and bring parameters of the other design along. When that design's file changes, the browser says so, with a button that takes the change over, parameters too. The source is also found beside the design when both files have moved.
* Selecting: draw a freeform loop (2) or paint over things (3) instead of a window (1). With Select Through off, windows and loops take only what can be seen. Also Select All (Ctrl+A), Invert Selection, By Name and By Size in the SELECT menu, which now stays open while in use.
* Sketches and construction planes can be selected by clicking them in the view, with a filter for each.
* Fixed: a crossing window missed faces it went across without a corner inside. Ctrl with a window takes away what was selected and adds the rest.
* CONSTRUCT > Pattern Plane or Axis: a construction plane or axis repeated in rows, round an axis or along a path. Sketches, splits, mirrors and everything else that takes a plane or axis can use any of the copies.
* Construction planes can be clicked on the canvas and in the browser when a sketch or a dialog asks for a plane, and a plane selected first is used by the next tool.
* Fixed: clicking a feature's own preview put it among what the feature is made from, and the feature could then not be made.
* Fixed: the arrows and letters of a section line could lie on the sheet's frame or on the name of the view. Views now stand far enough in, and the name goes lower where a line ends at it. Views you moved by hand stay where they are.
* Drawing sheets can follow ISO or ASME in text heights, arrowheads, line widths and, for ISO, how sizes stand on their line: Standard in the drawing panel. The ISO and ASME templates set it. Sheets you have stay as they are.
* Drawings: Comma beside the unit writes 0,5 in place of 0.5 in sizes, hole tables, masses and scales. It is off unless ticked, on ISO sheets too.
* Fixed: with overall sizes on, the line of a section ran into the size under or beside its view.
* Fixed: a long parts list or revision table shrank the views to almost nothing and then ran off the sheet. It now goes on in columns side by side, and a sheet too small for it says so. Short lists stay as they were.
* Parts lists on drawings: choose the columns and their order under Columns of the list, properties of the parts among them.
* Revision marks on drawings: SYMBOLS > Revision puts the letter of a revision in a circle beside what it changed.
* Fixed: the name of a section or detail wider than its view could lie on a size or another view. On ISO sheets the value of a short overall size stands past its end, with the arrowheads outside where they do not fit.
* Render: up to four lights of your own besides the sun, with colour, size and brightness, under Scene settings and as `--light` on the command line.
* Render: decals, PNG or JPEG pictures on single faces, flat or wrapped round cylinders, kept in the design.
* Render: a picture of your own as the texture of a body, repeated at a size in mm.
* Decals and picture textures are shown in the live view, not only in a render.
* Render: your lights are marks in the view; click one to choose it, drag it round the model.
* Named Views, a folder in the browser: keep the view you have, go back to it with a click, rename, update or delete it with a right click.
* `construct render --named NAME` renders from a named view, `--all-named` a picture of every one into a folder; the Render panel has a button for that.
* Drawings take views from named views, in the panel of the sheet and with `construct drawing --named NAME`.
* The parts list can stand on sheets of its own, going on from one to the next, while the views keep their balloons.
* Pictures are traced on the graphics card in strips of about a tenth of a second, so large ones no longer hold up the desktop.
* A graphics card that does not answer for 30 seconds while rendering is told of, and the processor goes on, instead of waiting for ever.
* STEP import: a tolerance to a common datum (A-B) keeps both letters, each hole of a group its own annotation, and the depth of a hole is no longer taken for its diameter.
* The words of annotations on the model keep clear of each other, in the view and in pictures.
* The annotations on the model can be written into pictures and videos.
* Named views keep which annotations are shown.
* The view can show materials in the light of the render (style menu), with soft shadows, also on the ground, and darker corners, without its mirrored parts. Where the shadows take the graphics card too long they are switched off, and you are told.
* STEP import takes over the sizes, tolerances and datums of AP242 files.
* STEP export has the sizes, tolerances and datums on the model (AP242).
* "Take from the model" on a drawing: the annotations of the model on the views that show them true; all of them, or those that a named view shows.
* Sizes, tolerances, datums, finishes and notes on the model itself: select a face or edge, or two, then a tool under ANNOTATE. They follow the design.
* construct-render: a mesh can have a place; its grain, pictures and decals move with it, and a scene can keep its ground, lights and grain while parts move.
* Forms with thousands of faces: the view keeps up with the pointer.
* Glass and other clear materials are seen through in the live view, not only in renders.
* Fixed: the red or green axis was sometimes hidden by the line of the grid in the same place.
* Large designs: pointing and selecting no longer slow down with the number of triangles (a mesh of a million took 0.2 s for each move of the pointer), thousands of bodies are scrolled and pointed at smoothly, and large meshes take about half the memory.
* Fixed: on computers with neither Vulkan nor DirectX 12, where the program runs on OpenGL, the whole window was black.
* Render: environment, sun, lights, ground, lens and exposure are kept in the design; `construct render` uses them too.
* Aligned sections in drawings: DRAWING VIEWS > Aligned Section, a cutting line with a bend, such as at the middle of a round part. The second leg is turned into the plane of the first. One bend; a size that goes round it is refused.
* Sections can be drawn on other sections and on auxiliary views. They cut the whole part, not only what the first section left.
* Fixed: a half section along a line going up a view was cut square to where it should be, and an offset section along such a line was refused.
* Fixed: Flip on a section moved the details drawn on it to another place of the part.
* Offset sections in drawings: DRAWING VIEWS > Offset Section, a cutting line that steps aside to go through holes that are not in line.
* ASSEMBLE > Parts List: every part with its quantity and mass, and rows of your own for what is not modelled, such as screws and glue. They are in the CSV and on drawings too.
* Components have properties of their own (vendor, finish, anything) for the parts list, beside the part number.
* Five more analyses in INSPECT: curvature combs on edges, isocurves on faces, an environment map, minimum radius (where a round tool is too big, and sharp inside edges) and accessibility (what can be reached from one side).
* Ruled, in the Surface workspace: a strip standing on edges, on from their faces, square to them or in one direction, by a distance and an angle, with rounded or mitred corners, and joined to the surface if you like.
* Boundary Patch runs on from its edges' faces without a crease, or bent as they are, for all edges or each its own way, and passes through the curves and points of sketches.
* Untrim makes the faces of a surface whole again: all holes, the outside, both, or only the openings you click, and further out if you like.
* Patterns repeat whole components too: each copy is a component with its own parts, follows every change to the original, and comes or goes with the count. Also in the browser's menu on a component.
* Pattern on Path starts anywhere on the path, runs either way or to both sides, and takes the distance as an extent or as the spacing between copies.
* Split Face also cuts with a plane, one face (a flat one can go on past its edges) or another body, and carries sketch curves square to the sketch, along an axis or edge, or to the closest point.
* Split Body and Draft take an origin plane clicked in the browser; before, the click did nothing.
* Silhouette Split: cuts a body where its round faces turn away from a direction, as the parting line of a mould would run. Two bodies, or only the faces. It says when a half has a hollow or an undercut.
* Corner Closure, in the Sheet Metal workspace: two flanges run on until they meet at the corner, with a gap or an overlap, and a relief for the bends if wanted.
* Convert to Sheet Metal: finds the thickness of a solid and whether it can be laid flat, and gives the design a rule for it.
* Fixed: Unfold left out steps and other parts that are not plain sheet without saying so; it warns now.
* Join by Bend, in the Sheet Metal workspace: two flat sheets become one, with a bend where their planes meet.
* Rip, in the Sheet Metal workspace: opens a closed sheet with a slot along an edge or between two points, or takes out a whole wall, so that it can be unfolded.
* Align lands on planes and axes of the design, and can take other bodies along.
* Sheet metal: flanges on every side of a sheet, narrower than the edge if wanted, with relief slots.
* Fixed: bends and flanges with a negative angle (downward) built their curve the wrong way and damaged the part, with no error.
* Drawings: tables of your own on the sheet.
* Drawings: hole tables, with where each hole of a view is and its size, kept up with the model.
* Components can be placed again: the copies follow the original and are joined on their own (ASSEMBLE > Place Again).
* Rest: a flat landing across a sloping or curved thin wall, under CREATE.
* Drawings: balloons can be dragged where they should go, and the listed properties of bodies are columns of the parts list.
* Drawings: broken views. Break, under Drawing Views, leaves out the middle of a long part so the rest is drawn larger, with its true sizes.
* Drawings: arc length, chamfer (2 × 45°) and jogged radius dimensions, under Dimensions. The settings of a selected dimension or symbol now stand at the top of the panel, and the line of a radius written inside its circle no longer runs through its text.
* Appearances on single faces: choose "single faces" at the top of the appearances in the Render workspace.
* Materials of your own (My materials, in the panel of a selected body): their weight, strength and heat figures count in the parts list and the studies like any other, and later designs offer them too.
* Bodies can be picked in the browser while a tool asks for one, so a hidden body can be chosen too.
* Snap Fit: springy hooks that hold two halves together, the room they catch in, and how much the plastic strains as they go in.
* Lip and Groove: a lip round the rim of one half of a case, and the groove it goes into in the other half, with a gap between them.
* Fixed: Extrude and Revolve refused flat faces with an opening in the middle, such as the rim of a hollow box.
* Boss: posts for screws or pins, with draft, a hole and ribs. Click a flat face, or use sketch points for several at once.
* Components in the app: a tree in the browser and New Component under ASSEMBLE. Group bodies, put components inside components, name and number them, hide or select them whole. Until now only scripts and the command line could make them.
* The parts list shows part numbers, and no longer counts parts with different numbers together.
* Fixed: with several bodies selected, their Material lists in the panel shared one identity.
* Holes can carry a metric thread: pick M6 and the hole gets its tapping diameter, and drawings say M6 in place of the diameter.
* Extrude can make a thin wall along a profile instead of filling it, and along open lines.
* Fixed: a tapered extrude whose sides met below the end gave a broken solid; it now says so.
* Configurations also keep the materials and appearances of bodies.
* Properties on bodies, such as a vendor or a cost: in the panel of a selected body, or with `construct property`. They become columns in the CSV parts list, and identical parts with different properties are listed apart.
* Sheet metal rules: Sheet Metal → Rule sets the thickness, bend radius and K-factor for the design. Fields left blank in Flange, Edge Flange, Bend and Unfold follow it; save your own rules for other designs.
* Replace Face (Design, MODIFY): put a flat face on another surface or on the level of another face; the sides follow.
* Split Body cuts with more than planes: pick a surface, another solid, or a face of another body (round faces go on past their ends).
* Patterns can run to both sides of the original, and linear ones can be given by their whole length.
* Appearance library in the Render workspace: 48 looks, body first or appearance first, editable, and your own can be kept. Scripts and MCP: `set_body_look`.
* Picking a body colour can be undone everywhere, a drag on it is one undo step, and the colour button shows the colour the body has.
* The title block of a drawing takes a PNG logo and rows of your own, also with `construct drawing --logo` and `--row NAME=TEXT`.
* Dimensions on drawings take tolerances: ±, upper and lower, limits, or a fit class such as H7 with its figures from ISO 286. The rim of a small hole can be clicked anywhere; its centre and the joints of its arcs used to be picked instead.
* Drawings can be portrait, also with `construct drawing --portrait`. The names of views no longer run into the title block.
* Surface primitives (Surface workspace): box, cylinder, sphere, cone and torus as surfaces.
* Boundary Patch closes round openings of a single edge, and flat openings get an exactly flat patch.
* Align works with edges, corners, circles and round faces too, and can slide a body without turning it.
* Face Pattern and Face Mirror (Create): repeat or mirror a hole, pocket or boss by clicking its faces, also on imported parts.
* Linear patterns can run in a second direction, making rows of copies.
* Fixed: in the Feature Pattern and Feature Mirror dialogs, the pattern's type, axis, count and spacing and the mirror plane could not be changed.
* Patterns: click a copy's number on the canvas to leave it out, and again to put it back.
* Pin-slot joints: a pin that turns and slides along a slot.
* As-Built Joint (Assemble): let a part turn or slide from where it already is. Click the part, then the hole or face it moves about.
* Trim cuts a surface with another surface: click the surface to trim, then the one that cuts it.
* Fixed: splitting a body with some round walls was refused, depending on where on their circle they lay.
* Offset Surface (Surface workspace): a new surface standing off the faces you pick.
* The Drawing panel lists sections and details right under the buttons that add them, instead of at the bottom.
* Auxiliary views on drawings: click the two ends of a slanted edge to see that side at its true size.
* Half sections on drawings: draw a section line from one side to the middle of the part and press Half.
* Joints can drive one another, like gears or a rack (Joint dialog, 'Driven by'), and right-clicking a joint on the timeline plays its motion.
* Joints have a rest position: leave the angle or offset blank and the joint sits there. 'Back to rest' and 'Rest here' are in the Joint dialog.
* Fixed: round faces no longer show a line down one side, in the 3D view and on drawings. It was where the face closes on itself, not an edge.
* Drawings: centre lines through holes and round parts, with a cross where they are seen end on. New sheets have them; switch them on for older ones.
* Drawings: Chain, Baseline and Ordinate dimensions. Place the first, then click point after point.
* Milling: a setup sheet to take to the machine (stock, zero, cutter, steps with times, a plan of the paths), from the Milling panel or `construct mill --sheet`.
* Fixed: the Milling button on the toolbar now opens the milling page instead of the 3D printing one.
* 3D printing: arrange the bodies, and copies of them, on the bed before slicing, with a plan of the bed.
* 3D printing: save print settings as named profiles, and pick a filament (PLA, PETG, ABS, ASA, TPU) for starting temperatures and speed.

### Sketcher

* Every enclosed shape of a sketch can be clicked as a profile: the circle in a rectangle, the parts of a plate with a line across, and what lies between curves that cross. Click several, and they come out as one. With no profile picked, a sketch is taken as before.
* Fixed: while Extrude, Revolve and other tools showed their preview, a profile under it could not be clicked.
* Sizes can be typed while a line, rectangle, circle, arc, polygon or slot is drawn: length, width, height, diameter, radius, angle and sides, in boxes beside the shape. They become dimensions.
* While they are drawn, polygons, slots, centre rectangles and arcs are shown as they will be.
* In the middle of a shape, a click beside a dimension is the next point and no longer opens the dimension.
* Fixed: a circle begun on a point and left by a right click gave its middle to the next circle.
* New tools: centre rectangle, 3-point circle and arc, regular polygon, slot, fillet, chamfer, trim, break, offset, mirror and circular pattern.

* Pipe (solid or hollow) and Rib.
* Physical materials (23 with densities): mass and inertia tensor in the inspector.

* New interface: a workspace switcher (Design, Surface, Sheet Metal, Mesh, Simulation, Manufacture, Render, Drawing) that picks the whole toolbar; tools grouped in dropdowns (CREATE, MODIFY, ASSEMBLE, CONSTRUCT, INSPECT, INSERT…) with the common ones pinned above them; pin or unpin any tool, or take it out of its menu (Customize), saved between sessions. Hand-drawn icons, a calmer dark theme, studio gradient backgrounds. The toolbar wraps instead of running off the window.
* CAM tool library: saved cutters, starting speeds and feeds by workpiece material and spindle limit, and posts for GRBL, LinuxCNC and Fanuc as well as generic G-code. The Manufacture panel now has Additive and Subtractive tabs.
* Strength studies use elements that follow the surface. Studies saved before give other, better figures at curved faces and edges; choose Cubes in step 5 for the old way.
* The render's light in the view: soft shadows on the ground under the model.
* A sketch line to a place far outside the window no longer takes all of the memory.
* A strength study says when a small hole is missing in its elements, and when its highest stress is in a sharp inner corner.
* Milling: the last operation of a Fanuc-style program was written without its last checks; now it has them like the others.
* Motion Study: joints can start and stop smoothly.
* Move works on faces too: choose Faces in its dialog and pull a hole, a boss or a pocket to another place, or turn it.
* Press Pull works beside rounded edges: they go along with the face and keep their radius. Pushing a round itself changes its radius, and a face goes on through what is in its way, so a blind hole can become a through hole.
* Draft takes rounded edges beside the drafted faces along. Before, a rounded rim stayed where it was and hung over the leaning sides; designs with such a draft change when they are opened.
* Fixed: Delete Face on the round of a half circle, such as the end of a slot, gave a damaged body.
* Fixed: Press Pull on a part that had a ring-shaped round anywhere (such as at the foot of a boss) could give a damaged body with a wrong volume, without saying so.
* Simulation: **How it swings**, the rates at which a part swings by itself, each shown swinging, and whether a motor of yours would make it shake.
* Stress studies can follow a part in time: a load that is there at once, a blow, or a fall on a hard floor, with a time slider and charts of places on the part.
* Studies draw the part as it moves, at its true size or enlarged, and the shape it buckles in; they say how far they are, and stop within about a second.
* Shell and Offset Body work on cones up to the tip. Shell refuses walls that run into each other, with the reason, where it gave a broken body before.
* Fixed: Delete Face on the narrow end of a cone gave a broken body; the cone runs on to its tip now.
* Fixed: a mirrored shell of a pointed cone was drawn as something else.
* Milling: a **machine of your own**, with its lines at the start, at a change of cutter, round the spindle and at the end, its comments, line numbers and file ending. The machine chosen is remembered.
* The walls of a **Rest** can have a draft, so that it comes out of a mould.
* Sweep, Pipe, Loft, Pattern on Path and planes and points along a path can run along the **edges of a body**: no sketch is needed for a path, guide, rail or centreline that is there already.
* **Mesh to Form**, in the Mesh workspace, and `construct organic`: a rounded mesh, such as a scan or a sculpture, becomes a smooth solid whose cage can be edited.
* **Lightest gives a smooth part** in the place of small cubes: the faces, edges and holes of your part stay exact, and only where material was taken away the surface is new. Its figures are worked out again on the smooth shape, also with cells half as large. `--cells` gives the cubes.
* Generative design and Lightest always ask **how the part is made** and work nothing out before that: CNC 2D, 3, 4 or 5 axis with the diameter of the tool, 3D print with the lowest overhang angle from the bed, a sheet with the width of the cut, a two-part mould, or unrestricted.
* The finished part is measured against the way it is made, and what misses is told with its size. Prints stand flat on the bed, and their strength across the layers can be given.
* On the command line `--made` takes the place of `--mill`, `--print` and `--plate`.
* Generative design and Lightest take a **temperature** as a load, if wanted, and say what it makes by itself.
* Generative design and Lightest can look for the **strongest part for a weight**, not only for the lightest that holds. It is looked for in several ways, which takes about five times as long.
* Stop in both gives the best design found so far; pressed twice it drops that too.
* **Compare Scan**, under INSPECT, and `construct compare`: a scanned or printed part is laid onto its model by itself, painted where it has too much or too little, and measured.
* **3D Print opens parts in your slicing programs**: choose each once, and it has a button from then on. Construct's own slicer is gone, with its supports, resin files, print profiles and sending to printers, and `construct slice`, `resin` and `send`.
* Fixed: `--optimize` without `--member` left a temperature of the study out without a word; it refuses it now.
* Milling, turning, finishing and laser programs are refused when the spindle would stand still or a feed is missing.
* Holes narrower than the cutter are left alone and named; drills keep their whole width off clamps.
* `mill`, `cut`, `nest`, `turn` and `finish` refuse options they do not know.
* Nested parts inside a hole are cut before that hole.
* **Milling, turning and cutting, important:** make programs from earlier versions again.
* Emboss can wrap a sketch round the side of a post or a hole: it keeps its true size there, and its walls stand square to the face.
* A volume, area, mass or centre that is not exact now says **about**, in the window, the parts list, drawings and the command line; `exact(body)` tells a script.
* Fixed: the shown volume of a body with a turned ball could be off by a little after rounding an edge elsewhere, though the body was right.
* Fixed: Shell on a body whose hole would leave its wall made a wrong body; it is refused now.
* Press Pull, Move Faces and Draft on one piece of a joined body's flat or round side move all of that side; they were refused. A face divided with Split Face stays divided.
* Holding tabs for parts that are cut out: in the Walls step of milling setups, and in `cut` and `nest` (`--tabs 4 --tab-width 1.5`).
* Milling setups tell after which step the part is cut off from its clamps.
* `turn` refuses parts that are not round, and `--max-rpm` is the most that chuck and stock bear.
* Fixed, important: the check of laser and water jet programs looked at the two ends of each cut only, not at the way between them.
* Fixed, important: cutting a part out of a sheet with Walls, without clearing first, went round the clamps too and milled them free.
* Fixed, important: Lightest for a 3D print could say "it holds" of a shape whose held or loaded faces were partly missing, because they hang in the air: the loads were put on what was left. Such a shape does not hold now, and it says how much is missing. Prints made with Lightest from version 0.1.0.202 on have to be looked at for missing faces.
* Lightest for a 3D print keeps **all** of your held and loaded faces now, and puts material beneath them where there is room. (The versions from 0.1.0.238 on only said no to shapes that lacked them.) Beside whether it holds, it says whether the print needs supports, how much of your own faces hangs, where, and which way up would do without. Prints made with Lightest from version 0.1.0.202 on should be made again (not those made by joining places, which had their faces whole).
* Results of joining that were kept with a design open with the very shape they had. A print kept by an older version says what its search lacked; the finished parts were right, only heavier than needed. Those left as cells say in red not to use them.
* Prints made by Lightest and by joining are lighter: only the places with too much stress get more material, and arches close in a ridge. Strips up to 2 mm wide count as bridged.
* Joining bodies by a print: **"Print the places too"** makes the part hold them up in the printer. Without it, it says how much of them would hang.
* Fixed: the weight told of smooth parts and solids was up to 5 % of the new part too much; joining for a print searched with places that were partly missing.
* A generated part that lost a leg while it was made lighter is no longer said to hold.
* Printed parts stand on members as thick as asked for, not on hairs, and the thinnest place is measured on the finished part and said.
* These searches for prints take about 1.3 to 2.8 times as long as before.
* Places can be joined **without giving loads**: choose "I do not know: just connect them sensibly" and take one of four shapes. Nobody knows how strong such a part is, and it says so. **Early:** it takes a quarter of an hour or more for each shape, the shapes are often rough, with coarse cells only two of the four come out, and for 3D prints the lighter ones can have pillars that end in the air: look at them before you take one.
* Delete Face, and rounds beside free-form faces, no longer go on for minutes where a curve cannot be fitted any closer.
* Draft on bodies with round or free-form faces is many times as fast: single steps on small bodies could take over a minute.
* **Taken out:** programs for milling, turning, cutting and nesting. MANUFACTURE is now 3D PRINT. Designs with milling setups open as before and keep them.
* Fixed: in Simulation and Generative a text box lost the cursor after the first digit. The same with a size on the model.
* The same search gives the same part on every computer. Before, systems and processors rounded a last digit differently, and a search could end at another design, as strong but not the same. And the finished surface was thinned out in as many slabs as the computer has processors, so that each got a slightly different one.
* A generated part that holds by its cubes says so when its thin members may be weaker: where a member is bent, the true stress is twice what is shown with two cubes across it, and half as much again with three.
* Generative: **areas nothing of the new part may enter**, a box, a cylinder or a ball, without a body for them in the design (+ Area, under "Stay clear of"). They are shown red in the view.
* Generating a part that cannot hold its loads says so much sooner.
* Generated parts no longer have limbs that end in the air: faint streaks the search had left behind showed up as material when a part was made fuller.
* Whether a generated part holds is decided by a study that follows its surface. Cubes had shown up to twice the true safety in thin members. Where the stress is too high in some places, the part gets thicker there. (Parts joined with bodies are still judged with cubes.)
* Printed parts have an even surface, without the steps of the grid.
* The middle mouse button pans and the right one orbits. Preferences has the way it was before.
* Fixed: Replace Face cut off small rounds beside a face that was put higher, and left a stump of large ones. They go along whole now. Steps made before keep their shape and say so.
* Split Face says where a curve passes over a face a second time without cutting it there.
* Fixed: a cone cut by a plane and then over its side was called unsound.
* Edit In Place: what stands round the part can be used in it. Begin a sketch on a neighbour's flat face, or project its edges and faces, by clicking them. The part follows when the neighbour changes and it is edited in place again. Extrude up to a face, planes, axes, points and Align take the neighbours as well.
* Close Loop, under ASSEMBLE: joins the two ends of a chain of joints, so that the parts move as one mechanism: a linkage, a crank with a piston. Joints with a value drive it, those left blank go along, and where it locks it stops and says so.
* Edit In Place: Measure also takes the faces, edges and corners of the parts round the one you edit, exactly. Points, axes and Align take their corners too, and a body can be joined to them with Joint, Close Loop and Constrain.
* Fixed: Close Loop said that the ends cannot be brought together where all bars of the chain lay in one line, though they could fold.
* Ruled stands on sketch curves too: square to the sketch's plane, in it on either side, or along a direction.
* Emboss, Tangent Chain: a click on a face takes all faces that go on from it without a crease.
* Derive brings sketches, construction planes, axes and points of the other design too, each as a step that follows it, and surfaces and meshes by name. No Bodies brings only those. In the command line: `--with` and `--no-bodies`.
* Selection sets, under SELECT: keep what is selected under a name and select it again with one click. They are saved with the design.
* The panel beside the view names selected steps, such as joints and planes, and opens them for editing.
* Joints and construction axes are selected by clicking them in the view, with filters of their own under SELECT.
* Drag Joints, under ASSEMBLE: move the parts of a mechanism by hand. Drag one, and all that is joined to it goes along; the joint keeps the value.
* Configurations keep the angles and offsets of joints: a lid open in one and shut in the other.
* Fixed: Project took only half of a round rim that was clicked.
* Fixed: Split Face by a curve that goes past the side of a round face cut the front, or front and back, by tiny rounding differences, and so differently on Windows and Linux. New steps always cut both. Steps made before are left as they are.
* Fixed: Shell made a leaning wall too thin or too thick beside an opening that is only a part of a flat face. New steps follow the wall. Steps made before keep their shape and say how thick the wall is there.
* Shell and Move Face work on most walls that Split Face has divided, and on round bars with a twist. They were refused, some only after minutes.
* Fixed: Split Face left a face whole, or made pieces that lay over each other, where the cut runs through a corner of the face. Nothing was said. Designs made with older versions come out right and say so once at that step.
* Fixed: Split Face could turn a hollow body with free-form faces inside out.
* Fixed: Split Face by a plane and Silhouette Split divided rings at the wrong place: a part of the line was missing, and nothing was said. Designs made with older versions come out right and say so once at that step.
* Silhouette Split divides the faces of a ring that is seen aslant. It was refused.
* Split Body cuts with surfaces that fold back on themselves, as a dovetail or the knob of a jigsaw piece, where the surface crosses the body all the way. They were refused.
* Fixed: a Sweep that grows along a line and an arc was mostly refused, and once made with two faces missing.
* Rounds where rods cross, and rounds on free-form faces, take a half to a third of the time.
* Construct looks for a newer version on GitHub when it starts, and downloads it into your Downloads folder **if you say so**. Its checksum has to match. It can be switched off under Edit > Preferences, and asked for under Help.
* Fixed: Lightest left pieces floating beside the part, above all for a CNC tool. Whatever no support, load or region that has to stay is on is left out.
* "Checking the finished shape" took minutes on one core. Strength studies of cells are now solved with coarser and coarser grids on all cores, to the same accuracy, and where a tool reaches is worked out faster, with the same result.
* A body and its mirror image weigh the same: some with a ball in them were weighed only roughly.
* Fixed: Delete Face, and Find Features, on several holes at once could fail when done again after an undo.
* A cut or join whose tool only touches a flat face no longer leaves its outline there; it parted the face, and Draft, Shell and others refused it or took a part for the whole. Designs made before stay exactly as they are; make the step anew to be rid of the outline.
* Designs with new cuts and joins cannot be opened by versions before this one; those say that a newer Construct made them.
* Fixed, important: Shell on bodies with rounded edges could leave out parts of the wall (0.1.0.241, 0.1.0.243 and 0.1.0.244), with the warning "the hollow does not reach into a small bump". Look again at shells made with these versions that have this warning. It names the bump now, and comes only where there is one.
* Fixed: rounded offsets and shells that those versions refused although they are right.
* Shell refuses, with words, when a wall would cover all of an opening; and it fills a small bump the hollow cannot reach into, with a warning.
* Fillet and Chamfer say so when a line is only the seam of a round face and no edge. Among real edges it is left out, with a warning. (0.1.0.241 and 0.1.0.243 refuse the whole round then, also in designs made before: open those with a newer version.)
* Fixed: a second Shell exactly half as thick as the first gave a hollow of no thickness and sizes far too large; Offset Body could turn a short curved edge round, or leave flat pieces beyond a rounded edge. All three are refused now.
* Shell and Offset Body work on rods, and on plates with through holes, that were joined from pieces or with their mirror image; they were mostly refused.
* Shell works where pegs are thinner than the wall, and outwards where blind holes are narrower than it.
* Fixed: a round along a rim in two halves could leave a skin of no thickness inside the body.
* Fixed: rounding an edge elsewhere on a body with a ball through a plate, or with a dent and mirrored, could spoil the ball's face: a wrong picture, or a size that is a little off.
* Fixed: Shell on a body with a small ball-shaped bump, no larger than the wall is thick, lost the bump.
* Fixed: Shell on a body joined from pieces, with a strip of a wall narrower than the shell, added the hollow to the body in place of taking it out.
* Fixed: Shell outwards with an open side made of several faces left the rim too high by the wall's thickness.
* Fixed: a rounded Offset Body exactly as wide as a round post or pocket is high gave a body that cannot be drawn.
* Fixed: Shell outwards on a body with a hole narrower than the new wall lost the content of that hole.
* Fixed: a rounded Offset Body beside a step lower than the offset cut into the wall behind it; that is refused now, with advice.
* Fixed: Draft on a wall with a round groove left straight edges where they are curved, up to 0.02 mm off.
* Fixed: a round exactly as large as the wall under it is high could give a body that cannot be drawn.
* Fixed: turning or moving the view with the middle or right button took hold of a symbol or arrow that lay under the pointer, and moved it in the design.
* Fixed: Draft on a wall beside a cone could give a wrong body without a word.
* Fixed: Offset Body and Shell past the tip of a conical hole gave an hourglass; that is refused now.
* Fixed: a body in several pieces was turned partly inside out by Move or Mirror after a Draft, Press Pull, Move Faces or Offset Body.
* Fixed: Delete Face on the flat end of a ball gave a wrong size; the ball closes there now. What does not close is refused.
* Fixed: one click on an arc of a rim rounds the whole rim, on every body.
* Fixed: after rounding an edge, a turned body with a ball in it could state a wrong volume, wherever the edge was.
* Fixed: on a mirrored body the rims of round holes and cones could not be rounded.
* Fixed: both rims of a disc could not be rounded in one step for some radii.
* Fixed: Offset Body and Shell on a mirrored body with round parts gave a wrong size without a word, or were refused.
* Fixed: Delete Face on the end of a round boss or the bottom of a round hole left the wall open; it is refused now, and works with the wall picked as well.
* Fixed: a Draft whose sides meet inside the body gave an unsound one; it is refused now.
* Fixed: a disc whose two rims were rounded in two steps could not be seen.
* Fixed: a mirrored part with a rounded boss, and some other rounded parts, came out with a wrong volume (up to 1.4 %). They are worked out anew and are right now.
* Offset Body refuses distances at which faces run into each other, where it gave a wrong body before.
* Fillets on plates with many holes are much faster (200 holes: 7 s instead of 176 s).
* 3D Print: supports as **trees**, which join on the way down and go round the part to the bed. On a ball on a stem they take less than half the material.
* Fixed: supports were left out, or came out as dots, under slopes between the angle set (50° from upright) and about 71°. Such parts get more support now than before.
* The printer's program says what each line is (`;TYPE:`), for previews in other programs.
* File > Version history: **Release** a version under a revision (A, B …), with what changed and who approved it. A drawing takes its revision table from the releases.
* Parts List: **Number the parts**, with equal parts sharing a number and those there are kept.
* Fixed: some hollow parts, such as a closed shell with a cut-off cone in it, counted the hollow as material: volume and weight came out far too high.
* Origin planes are shown in the view to be clicked whenever a plane is asked for, such as by Sketch.
* The 3D Print tab begins with what is needed most, and no longer slows the view with large parts.
* 3D Print: **Slice and send to printer**, for OctoPrint, Klipper (Moonraker) and PrusaLink on your network, with a check of who answers. Files there are only replaced, and prints only started, when you say so. `construct send` does the same.
* Rounding rims with arcs is three to ten times quicker.
* A highest stress at a held edge or a sharp inner corner is told apart from the highest elsewhere, which the safety factor goes by.
* Strength studies take smaller elements by themselves where walls are thin and where the stress changes fast, and say beside the highest stress when it can be far off.
* Strength studies can count large movement and yielding, and what stays bent when the load is taken off again.
* Scripts: `loft`, `sweep` and `pipe`.
* Milling, Finish: what is steeper than an angle can be gone round in level rounds, close together where lines would be far apart. All 3D finishing is worked out faster.
* Fixed: Shell and Offset Body with walls as thick as the part's rounds, or thicker, were refused; inside they now have sharp corners. Delete Face takes off rounds that meet in a ball.
* Fixed: an unequal chamfer keeps to the same side along a run of edges; rounds or bevels that just meet on a thin wall leave no face of no width between them.
* Fixed: Reduce could cover part of a hole in a mesh. Rims are now kept as near as the surface.
* Blend says when its skin passes through itself, and refuses one that folds over at its rim.
* Fixed: a click on a cone's underside took the direction into the body for the face's own.
* Fillet: Full round, where a face gives way to a round that touches the faces on both sides of it, such as the top of a rib or the wall of a slot.
* Fillet: several sets of edges in one step, each with its own size; by chord length; by two distances, as an ellipse or a conic; and corners a rolling ball makes.
* Tangent chain: a click on an edge for Fillet, Chamfer, Blend, Patch, Extend or Ruled takes the edges that run on from it as well. A tick box in the dialog switches it off.
* Mesh Edit > Reduce takes out triangles where they are not needed: say how far off the mesh may be, or how many triangles are to be left. Face groups stay. The way on a grid is still there.
* `construct stress --calculix` writes a strength study as an input file for CalculiX.
* Blend: a smooth surface from the edges of one body to those of another, tangent to their faces or bent as they are, with a weight for each side.
* Forms: Sweep Sketch and Loft Sketches make a form from the lines of sketches.
* Custom features: a script as a step of the timeline that follows its values. A script that came with a design runs only once you allow it.
* Comparisons, `and`, `or`, `not` and `if(test, a, b)` in every expression.
* Rules, in the Configurations window: features that are there only while something holds, and values that may not be.
* Surface Loft follows rails, closes on itself, and takes its sections and rails from clicks: a surface within four edges.
* Milling: Clear can keep an even load on the cutter (adaptive clearing); the angle it is in material over is measured from the written program, and one over the limit is refused.
* Design Advice, under INSPECT: what of a part will be hard to mould in plastic (thin and thick walls, undercuts, little draft, narrow gaps), by a plastic rule kept with the design.
* Geometric Pattern: many circles, squares, hexagons or triangles over a flat face, their size changing across it.
* Extruding a sketch with many profiles is many times faster: 256 circles in 0.4 s instead of 10 s.
* Pads of points are seen in the Generative workspace before a run.
* Forms: Insert Point, Slide Edge, Bevel Edge, Interpolate, Circular, and changes made alike in every place round an axis. The toolbar no longer runs under the dialog. Insert Edge off the middle is alike on both sides.
* An outcome shown in the view has the colours of its stress.
* A render no longer waits without an end for a graphics card that does not answer: after 30 seconds it says so.
* Mesh to B-Rep gives slanted flat faces of STL files back as one face each: corners the file has rounded are put into their planes first. Designs made before keep what they have.
* Rounding an edge where a ring runs through a flat side could take all of the computer's memory.
* Outcomes of a generative study have pictures and can be sorted, compared in a chart and shown in the view; `construct generative`.
* A Generative workspace makes new parts between places. Its forces can be dragged in the view, and the part is seen growing. A solid can leave the places as bodies of their own.
* Mesh to B-Rep joins flat places before it builds the solid, not after: 290,000 triangles of a ball in 5.7 s instead of 9.7 s, with the same faces and edges. It and Lattice end within about a second of Stop.
* The status bar no longer counts what an open dialog only tries out as a feature error.
* Edit In Place: an inserted design is worked on in the same window with the rest of the assembly round it, and taken over when finished.
* Find Features (Design → Create, `construct features`): holes, chamfers and rounded edges of an imported solid become features that can be edited; each is checked to give the same body.
* Work without history (Design → Modify): what is done to bodies goes into one base feature step by step, as in direct modelling; Keep history in the timeline turns it back.
* Bake history (direct modeling): replaces the features before the timeline's marker, or all of them, with one base feature that has their bodies exactly. Bodies, faces and edges keep their names, so features after the marker, components, looks, studies and annotations go on working; it is refused if a body would come out otherwise. Undo brings the history back. Design → Modify → Bake history, or `construct bake FILE -o OUT`.
* Render materials and light: library materials now set each body's finish (polished or brushed metal, glossy or matte plastic, clear glass and acrylic) and, unless a colour is picked, its colour in the viewport and renders. Reflections show the scene; sun direction, height and brightness are adjustable.
* Add-ins: reusable JSON command scripts with inputs (Add-ins menu, input dialog, one undo step; `construct run … --input NAME=VALUE`). Example: examples/addins/mounting-plate.json.
* Ray-traced renders (new construct-render crate): soft sun shadows, sky light with a bounce, clear-coat highlights and a ground shadow catcher. Render workspace → Ray-traced render (size, quality, progress bar, Save PNG), and `construct render FILE OUT.png [--view] [--size] [--samples]`.
* Sketch dimensions drawn like a drawing: extension and dimension lines with arrows, radius/diameter leaders, angle arcs, and named values shown with their result ("leg = 40 mm"); constraints as small badges.
* Browser icons with eye toggles.
* Sketch splines and ellipses: Spline (click fit points; click the last point again or press Enter to finish, click the first point to close) and Ellipse (centre, major radius, minor radius). Both are exact curves in the kernel, so they extrude, revolve, cut and sweep like lines and arcs.
* Navigation bar at the bottom of the viewport (fit, home, perspective/orthographic, display settings, zebra, grid) and Fusion's visual styles: shaded with visible edges, shaded, shaded with hidden edges (dashed), wireframe. Bodies shade by their material's finish (metal, plastic, glass) with studio reflections, and zebra stripes show surface continuity. Choices are saved.
* Window and crossing selection: left-drag on empty space draws a box (right: items wholly inside, left: anything touched). A SELECT dropdown on the toolbar sets body or face/edge priority, filters, and whether left-drag selects or orbits.
* Chamfer types (equal, two distances, distance and angle, with Flip) and variable-radius fillets (start and end radius) in the Fillet and Chamfer dialogs.
* Boundary Fill: solids from the cells that tool bodies and planes enclose, chosen in a list or by clicking numbered badges on the canvas.
* Select first or tool first: click a face, edge or body and then a tool, or the tool and then what it works on; the result is the same. Tools for whole bodies take the body of whatever was clicked. A tool that needs something first says what to click and waits for it.
* Extrude and Revolve take flat faces as profiles, with no sketch. Pulling a face joins, pushing it in cuts.
* Fillet and Chamfer take a face (all the edges round it). Hole, Sketch, Text and the primitives start where a flat face was clicked.
* Mesh to B-Rep has no triangle limit any more: over 200,000 triangles it says about how much memory it needs and converts when you press OK. A million triangles took 70 s and 10.7 GB on the development PC. Mass properties of solids with only flat faces are about 9 times faster.
* View cube: each label is drawn in the plane of its wall, and the cube is a little larger.
* Drawing workspace: the sheet is on screen and saved with the design. Drag views where you want them, draw a line for a hatched section view, circle a part for a detail view, and place dimensions on edges, points, circles and angles; dimensions follow the model, and any whose edges are gone are listed. Several sheets per design, inches or millimetres, export to PDF, SVG and DXF; `construct drawing --saved`.
* Drawing templates: set a sheet up as ISO, ASME or one of your own, save the present setup as a template, and choose what new sheets start as. The title block has room for a company, a drawing number and a general tolerance.
* The panel on the right keeps its width whatever is in it, so the view no longer shifts.
* Notes, tolerance frames, datums, surface finish and weld symbols are placed on the drawing in the app: click an edge or corner, then where the symbol goes, and fill it in beside the sheet. They are saved with the design, follow the model, and can be dragged. Notes can have several lines, or stand on the sheet alone.
* Revision table on drawings.
* Either half of a round rim picks and lights up the whole of it, and clicking a selected edge or face anywhere takes it off the selection again.
* A short drag (a view, a sketch point, a selection window) starts where the button went down, so things no longer lag a few pixels behind the pointer.
* Measure works on real geometry: click a corner, edge or face for its exact size, and a second one for the shortest distance, the angle, and the distance between centres or axes, in the design's unit. Faces and edges you select show the same exact sizes in the inspector (they were read off the display mesh). MCP tool `measure`.
* Lengths of arcs and curves are those of the curve itself, not of short chords along it (a 10 mm hole's rim read 31.403 instead of 31.416).
* Text in PDF drawings is the size the layout allows for, so it stays in its cells.
* Plane Cut (Mesh workspace): cut a mesh in two, or cut one side away, with the cut closed by a flat face.
* Preferences (Edit menu): Fusion's mouse layout or the usual one, zoom direction and speed, size of text and buttons, background, the unit new designs start in, how often a recovery copy is made, and the slicer.
* Toolbar groups that do not fit move to the next row whole.
* Version history (File menu): every save keeps a version inside the design file. See what changed in each, name milestones, bring one back, or remove them before passing the file on. Also `construct versions` and `construct restore`.
* Simulation results: click the part to read the value there, see stress or movement, compare runs and be told whether the numbers have settled, and save a report.
* Joints can stop where the moving body first touches another one, and say which and where.
* Send to slicer: one button in Manufacture opens the part in OrcaSlicer, Bambu Studio, PrusaSlicer, Cura and others found on the computer, or any program you choose.
* Face Groups split a mesh into coloured areas at its sharp edges; groups can be selected, combined and deleted.
* Mesh Section: a sketch where a plane cuts a mesh, as real lines, arcs and circles. Drag the cut up and down; the sketch follows the mesh and extrudes like any other.
* Move and Scale work on mesh bodies.
* Meshes are shaded with crisp edges (a flat top used to look hollow).
* Drag a knob round a ring on the canvas to set a Revolve's angle or a Move's rotation, in whole degrees and past half a turn.
* Simulation is new: pick Strength, Heat or Collisions and follow numbered steps. Each is marked REQUIRED, done or optional, the Run button lists what is still missing, and faces can be picked before or after the step that uses them. The detail is sized to the part for you.
* Study results are painted on the part itself with a colour scale, next to a plain answer (holds, close to its limit, fails). Held faces show green, loaded faces red with an arrow. A running study has a Stop button, and a result that no longer matches the design says so.
* Fixed: opening another design kept the last one's study and results, and running a study dropped any other saved studies.
* Solids with very many faces (converted meshes) show only the edges where the surface folds.
* Stress and thermal results show only in the Simulation workspace.
* Drag arrows on the canvas for Press Pull, Move (X/Y/Z), Fillet radius, Chamfer distance and Shell thickness, like Extrude's.
* Command search: press S and type to find any command in any workspace; Enter runs it (S then Enter still starts a sketch).
* Home page: your recent designs as picture cards (thumbnails drawn automatically), with search; double-click to open, right-click to open its folder, copy its path, duplicate, rename or remove it from the list.
* Timeline bar like Fusion's: playback buttons, a tool icon per feature, a history marker you drag like a slider (the model follows live), drag features to reorder, double-click to edit, right-click to suppress, roll back or delete.
* Sketch AutoConstrain: one click adds the joins, horizontal/vertical, tangent, equal, parallel and perpendicular relations a rough sketch nearly has, without over-constraining it. Tangent line-arc joins now solve more reliably.
* Turntable GIF: the turntable can also be saved as a looping turntable.gif in the same folder (app checkbox, on by default; `construct render --turntable N DIR --gif`).
* Textured appearances: wood, brushed metal, carbon fibre and concrete show their grain, streaks, weave and speckle in the viewport and in renders. New material: Carbon fibre (CFRP). Each body's texture can also be chosen in the Appearance panel, separately from its material (like Fusion's appearance vs physical material).
* Render camera: depth of field and focal length (mm) in Scene settings; `construct render --dof`.
* GPU rendering: the path tracer now runs as a compute shader on the graphics card. The Render workspace renders in the canvas: frame the shot with the view cube, press Start, press Stop; quality Draft, Normal, Excellent or Infinite. Turntables render on the GPU into one chosen folder. `construct render` uses the GPU (`--quality`, `--cpu`).
* CONSTRUCT: Tangent Plane, Plane Along Path, Axis Through Cylinder, Axis Normal to Face; Midplane also bisects planes that meet. Planes are translucent, sized to the model, and listed in a Construction browser folder with show/hide.
* Web (CREATE): each separate line of a sketch becomes a rib.
* Align (MODIFY): put one body's flat face onto another's, mated or flush, with offset and angle.
* Render scene settings: environment library, exposure, ground reflections, solid background; turntable renders to numbered PNGs (app and `construct render --turntable N`).
* Split Face (MODIFY): cut faces along a sketch's curves projected onto them.
* Body bounding boxes are now tight (they used to include whole curves and spline control hulls, so a split line or a spline could stretch the box past the solid).
* Surface Extend (SURFACE > MODIFY): grow a surface past its free edges, Natural or Tangent.
* Toolbar groups with nothing pinned keep their title in line.
* INSPECT gains Zebra Analysis, Draft Analysis and Curvature Map Analysis, each shading the bodies in the viewport with a settings and colour-key panel.
* Pattern on Path, plus separate Rectangular Pattern and Circular Pattern commands in CREATE (as in Fusion); the Pattern dialog's type switch now has Linear, Circular and Path.
* Non-uniform scale: the Scale dialog's Non-uniform type scales bodies by separate X, Y and Z factors (circles become ellipses).
* Flat faces now shade flat: the caps of cylinders and other faces bordered by curved faces no longer show a fan of false shading.
* Sketch snapping reaches the model too: corners, edge midpoints and edges lying in the sketch plane, with alignment to model corners.
* Right-click marking menu around the pointer (repeat the last command, sketch, extrude, fillet, press pull, move, measure, fit).
* View cube: click a face for that view, drag it to orbit, home button; axis tripod at its corner.
* Timeline entries carry their feature's icon; closed sketch profiles are shaded; Extrude shows a distance arrow you can drag (with a live value box).
* Sketches stay visible after you finish them (show/hide each in the browser, or all from View).
* Sketch snapping: endpoints, midpoints, centres, quadrants, intersections, points on curves, the origin, alignment with existing points (dashed guides), angle steps and a zoom-aware grid, each with a Fusion-style marker; snaps become constraints (midpoint, on curve, coincident) so they hold through edits. Alt places freely.
* Render workspace: body colours, backgrounds, save the viewport as a PNG. Simulation and Manufacture workspaces hold the studies and toolpaths.
* Mesh to B-Rep: a closed mesh becomes a real solid with a flat face per triangle, or with faces on one plane merged, ready for booleans and fillets (app tool, MCP).
* Derive: bring the bodies of another Construct design into this one as an embedded, recomputed copy (exact B-rep through STEP), all or by name, nested derives allowed, refreshed from the source with `construct derive <host> --update` (CLI, app File menu).
* Sheet metal Edge Flange: a bent flange of given length along a straight edge of a flat sheet (app tool, MCP); unfolds to the full flat length.
* Sheet metal Bend: bend a flat sheet up or down along a sketch line with an inner radius and K-factor; the flat length used is the bend allowance, so Unfold gives the original sheet back (app tool, MCP).
* Drawing annotations: GD&T feature control frames (all 14 characteristics drawn as line symbols, Ø zones, MMC/LMC, datum references), datum feature symbols, surface texture symbols, weld symbols and leader notes, attached to model points in any view (`construct drawing --annotations FILE.json`).
* Resin printing: anti-aliased layer images packed as an SL1-style zip (config.ini + PNG per layer), the part centred and turned to fit the screen, resin volume and print time (`construct resin`).
* Turning: lathe facing, roughing and finishing of a part's turned profile in diameter-mode G-code, with recesses limited by the tool's plunge angle (`construct turn`).
* Topology optimisation: minimum-compliance SIMP on a stress study's body to a target volume fraction, with the result as an STL shape (`construct stress --optimize VF --shape out.stl`, MCP `run_topology`).
* 3D milling: parallel finishing with a ball or flat end mill by drop-cutter (vertex, edge and facet contact), adaptive refinement and tolerance-bounded simplification (`construct finish`).
* Motion study: drive a parameter through a range and check every body pair for collisions and tight gaps at each step (`construct motion`, MCP `motion_study`).
* Configurations: named sets of parameter values and feature suppression, captured and switched in one undoable step (`construct config`, app Parameters window, MCP).
* Surface analysis: per-face principal curvatures and tightest radius (exact, from the kernel) and draft angles against a pull direction (`construct surface`, MCP `surface_analysis`).
* Exploded drawings: the isometric view with parts (components move as one) pulled apart from the assembly centre, balloons following (`construct drawing --explode F`, app menu).
* Joint limits: angle and offset ranges; a drive past a limit is held there with a warning.
* Mesh Edit feature: repair, fill holes, Taubin smoothing and vertex-cluster reduction of imported meshes.
* Nesting: flat parts laid flat and packed onto a sheet (bottom-left fill, right-angle rotations, gap) with cut G-code and an SVG preview (`construct nest`).
* Linear buckling: load factors and mode shapes from the stress study's loads (`construct stress --buckling N`, MCP `run_buckling`, app "Buckling").
* Surface Loft (smooth or ruled) and Surface Sweep from open or closed sketch curves.
* Feature Mirror: mirror what a feature did to a body across a plane.
* Feature Pattern: repeat what a feature (cut, boss, hole) did to a body along a linear or circular pattern.
* Components: bodies that move together in joints and constraints and count as one BOM part (`construct component`, MCP `set_components`).
* Milling stock simulation: gouge and leftover-material check (`construct mill` reports it; app "Simulate stock").
* Automatic print orientation (`construct slice --orient auto`, app Make panel).
* Bill of materials (`construct bom`, CSV, MCP `bom`) and drawing parts lists with item balloons (`construct drawing --parts`; automatic in the app for multi-part drawings).
* Thermal analysis (steady state: fixed temperatures, heat flow, convection) and thermal stress (uniform rise or a thermal study's temperatures); materials gained conductivity and expansion. App Thermal panel, `construct thermal`, MCP `run_thermal`.
* Assembly constraints (Constrain): mate, flush, concentric, angle and parallel, solved together; conflicts reported.
* Surface bodies: Surface Extrude, Surface Revolve, Patch, Boundary Patch over model edges, Trim (by plane or body), Stitch (closed results become solids), Unstitch and Reverse Normal; surfaces show as "(surface)" with their area and export to STEP/IGES.
* Modal analysis: natural frequencies and mode shapes (`construct stress --modes N`, MCP `run_modes`).
* Linear static stress analysis (construct-fea): app Stress panel, `construct stress`, MCP `run_stress`; studies saved in the document.
* `construct info --faces` lists face names with centres and normals; MCP `list_faces`.
* Fixed: documents with renamed, coloured or material-assigned bodies failed to save (per-body maps now use string keys).
* Joints (rigid, revolute, slider, cylindrical, planar, ball) between bodies by face centres or circular edges.
* Project body edges and face outlines into sketches (associative).
* Import DXF and SVG into a sketch (File menu, `construct import-sketch`).
* Interference and clearance check (app inspector, `construct interference`).
* Thicken faces, Offset body (sharp or rounded), and Text (emboss/engrave).
* CAM: 2.5D roughing, wall finishing and peck drilling (`construct mill`), and laser/waterjet profile cutting (`construct cut`), with toolpath preview in the Make workspace.
* FFF slicer (construct-slice): perimeters, skins, infill, supports and Marlin G-code, in the Make workspace and as `construct slice`.
* Extrude up to a face (follows the target when it moves).
* Construction axes (two points, along an edge, two planes) and more construction planes (three points, at an angle, midplane).
* Sheet metal: Contour Flange and Unfold (flat pattern with K-factor).

### Drawings

* Front, top, right and isometric views with hidden lines and overall dimensions, on a sheet with a title block; PDF, SVG or DXF (`construct drawing`, or File > Export drawing).

### Files

* IGES import and export of exact solids.

### Automation

* `construct mcp`: a Model Context Protocol server, so AI agents can build, check and export designs.

### Packaging

* Every update to `main` now publishes a Release with the Windows installer, the portable zip, the .deb, the AppImage and the tarball.

## 0.1.0 — 2026-12-12 (unreleased)

First working version.

### Parameters and units

* Expressions with units and functions, dimension checking, and dependency-ordered evaluation
  with cycle detection.
* Parameter table with CSV import/export.

### Sketcher

* Points, lines, circles and arcs.
* 12 constraint types, and dimensions as expressions.
* Levenberg–Marquardt solver with DOF and conflict reporting, and drag solving.
* Profile and region detection.

### Modelling

* Kernel contract with an ogeom 0.24.3 backend.
* Features:
  * sketch on an origin plane, construction plane or face;
  * extrude (one side, symmetric, two sides; new, join, cut, intersect);
  * revolve;
  * box, cylinder, sphere, cone, torus;
  * fillet, chamfer, shell;
  * combine;
  * move/rotate;
  * mirror;
  * linear/circular pattern;
  * offset construction plane;
  * STEP and mesh import.
* Persistent face/edge naming from lineage.
* Incremental recompute.
* Commands with undo/redo.
* Timeline: suppress, rollback, reorder, cascade delete.

### Files

* `.construct` archive with atomic save and `.bak`.
* STEP, STL (binary/ASCII), OBJ and 3MF export and import.
* Mesh analysis and repair for 3D printing.

### Command-line tool

* `construct` CLI: new, info, check, set, run, import, export, bench.

### Desktop app

* egui/wgpu viewport with picking.
* Sketch editor.
* Feature dialogs with live preview.
* Parameters window.
* Make workspace: overhangs, layer section, export.
* Recovery copies.
* Scripted screenshot mode.

### Tests, performance and hardening

* 54 automated tests.
* 37-feature model recomputes in 105 ms, or 23 ms after editing the last feature.
* Windows builds use Control Flow Guard.
