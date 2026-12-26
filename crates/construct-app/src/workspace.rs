//! Workspaces (Design, Surface, Sheet Metal, Mesh, Simulation, Generative, 3D Print, Render, Animation, Drawing),
//! the tool catalogue, each workspace's dropdown groups and default toolbar, and the user's
//! saved toolbar/menu choices and snap settings.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Space {
    Design,
    Surface,
    SheetMetal,
    Mesh,
    Simulation,
    Generative,
    Manufacture,
    Render,
    Animation,
    Drawing,
}

impl Space {
    pub const ALL: [Space; 10] = [
        Space::Design,
        Space::Surface,
        Space::SheetMetal,
        Space::Mesh,
        Space::Simulation,
        Space::Generative,
        Space::Manufacture,
        Space::Render,
        Space::Animation,
        Space::Drawing,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Space::Design => "DESIGN",
            Space::Surface => "SURFACE",
            Space::SheetMetal => "SHEET METAL",
            Space::Mesh => "MESH",
            Space::Simulation => "SIMULATION",
            Space::Generative => "GENERATIVE",
            Space::Manufacture => "3D PRINT",
            Space::Render => "RENDER",
            Space::Animation => "ANIMATION",
            Space::Drawing => "DRAWING",
        }
    }
    pub fn blurb(self) -> &'static str {
        match self {
            Space::Design => "Parametric solid modelling",
            Space::Surface => "Surfaces, patches and stitching",
            Space::SheetMetal => "Flanges, bends and flat patterns",
            Space::Mesh => "Repair and convert imported meshes",
            Space::Simulation => "Stress, thermal, interference",
            Space::Generative => "New parts between places, from their loads",
            Space::Manufacture => "Look parts over for printing, and hand them to your slicing program",
            Space::Render => "Appearance and images",
            Space::Animation => "Exploded views and videos",
            Space::Drawing => "2D drawings from the model",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Space::Design => "design",
            Space::Surface => "surface",
            Space::SheetMetal => "sheetmetal",
            Space::Mesh => "mesh",
            Space::Simulation => "simulation",
            Space::Generative => "generative",
            Space::Manufacture => "manufacture",
            Space::Render => "render",
            Space::Animation => "animation",
            Space::Drawing => "drawing",
        }
    }
}

pub struct ToolDef {
    pub key: &'static str,
    pub label: &'static str,
    pub tip: &'static str,
}

/// Every command a toolbar or dropdown can hold.
pub const TOOLS: &[ToolDef] = &[
    ToolDef { key: "sketch", label: "Sketch", tip: "Create a sketch on a plane or planar face (S, Enter)" },
    ToolDef { key: "extrude", label: "Extrude", tip: "Extrude sketch profiles (E)" },
    ToolDef { key: "revolve", label: "Revolve", tip: "Revolve sketch profiles about an axis" },
    ToolDef { key: "sweep", label: "Sweep", tip: "Sweep a profile along a path" },
    ToolDef { key: "loft", label: "Loft", tip: "Solid through profiles" },
    ToolDef { key: "rib", label: "Rib", tip: "Wall from an open sketch chain" },
    ToolDef { key: "web", label: "Web", tip: "A network of ribs: each separate open line in the sketch becomes a wall" },
    ToolDef { key: "boss", label: "Boss", tip: "Posts for screws or pins, with a hole and ribs, on a face or at sketch points" },
    ToolDef { key: "rest", label: "Rest", tip: "A flat landing across a sloping or curved thin wall, for another part to sit on" },
    ToolDef { key: "snap", label: "Snap Fit", tip: "Springy hooks that hold two halves of a case together, and the room they catch in" },
    ToolDef { key: "geopattern", label: "Geometric Pattern", tip: "Many circles, squares, hexagons or triangles over a flat face, their size changing across it: grilles, sieves, grip" },
    ToolDef { key: "lip", label: "Lip and Groove", tip: "A lip round the rim of one half of a case, and the groove it goes into in the other" },
    ToolDef { key: "hole", label: "Hole", tip: "Holes at sketch points" },
    ToolDef { key: "thread", label: "Thread", tip: "Modelled metric thread" },
    ToolDef { key: "coil", label: "Coil", tip: "Helical sweep" },
    ToolDef { key: "pipe", label: "Pipe", tip: "Tube along a path" },
    ToolDef { key: "box", label: "Box", tip: "Box primitive" },
    ToolDef { key: "cylinder", label: "Cylinder", tip: "Cylinder primitive" },
    ToolDef { key: "sphere", label: "Sphere", tip: "Sphere primitive" },
    ToolDef { key: "cone", label: "Cone", tip: "Cone primitive" },
    ToolDef { key: "torus", label: "Torus", tip: "Torus primitive" },
    ToolDef { key: "text", label: "Text", tip: "Emboss or engrave text" },
    ToolDef { key: "emboss", label: "Emboss", tip: "Raise sketch profiles on flat or curved faces, or sink them in" },
    ToolDef { key: "pattern", label: "Rectangular Pattern", tip: "Copies of bodies in a row along an axis" },
    ToolDef { key: "circpattern", label: "Circular Pattern", tip: "Copies of bodies round an axis" },
    ToolDef { key: "pathpattern", label: "Pattern on Path", tip: "Copies of bodies spaced along a path of a sketch or along edges, optionally turning with it" },
    ToolDef { key: "mirror", label: "Mirror", tip: "The mirror image of bodies, components, or a construction plane or axis" },
    ToolDef { key: "featpattern", label: "Feature Pattern", tip: "Repeat what a feature did (a cut, boss or hole) along a pattern" },
    ToolDef { key: "facepattern", label: "Face Pattern", tip: "Repeat the hole, pocket or boss that picked faces form" },
    ToolDef { key: "facemirror", label: "Face Mirror", tip: "Mirror the hole, pocket or boss that picked faces form" },
    ToolDef { key: "featmirror", label: "Feature Mirror", tip: "Mirror what one or more features did across a plane" },
    ToolDef { key: "thicken", label: "Thicken", tip: "Thicken faces into a solid" },
    ToolDef { key: "bfill", label: "Boundary Fill", tip: "Turn the regions that bodies and planes enclose into solids" },
    ToolDef { key: "presspull", label: "Press Pull", tip: "Offset faces" },
    ToolDef { key: "fillet", label: "Fillet", tip: "Round edges" },
    ToolDef { key: "chamfer", label: "Chamfer", tip: "Bevel edges" },
    ToolDef { key: "shell", label: "Shell", tip: "Hollow a body" },
    ToolDef { key: "draft", label: "Draft", tip: "Tilt faces" },
    ToolDef { key: "scale", label: "Scale", tip: "Scale bodies" },
    ToolDef { key: "combine", label: "Combine", tip: "Join, cut or intersect bodies" },
    ToolDef { key: "split", label: "Split Body", tip: "Split a body with a plane" },
    ToolDef { key: "silhouette", label: "Silhouette Split", tip: "Split a body where its round faces turn away from a direction, like the parting line of a mould" },
    ToolDef { key: "splitface", label: "Split Face", tip: "Cut faces along a sketch's curves, or where a plane, a face or another body crosses them" },
    ToolDef { key: "surf_offset", label: "Offset", tip: "A new surface standing off faces by a distance" },
    ToolDef { key: "offsetbody", label: "Offset Body", tip: "Grow or shrink a whole body" },
    ToolDef { key: "replaceface", label: "Replace Face", tip: "Put a flat face on another surface; its sides follow" },
    ToolDef { key: "deleteface", label: "Delete Face", tip: "Remove and heal faces" },
    ToolDef { key: "move", label: "Move/Copy", tip: "Move or rotate bodies" },
    ToolDef { key: "align", label: "Align", tip: "Move a body so one of its faces or edges lands on one of another body" },
    ToolDef { key: "params", label: "Parameters", tip: "Change the named parameters and configurations" },
    ToolDef { key: "form", label: "Create Form", tip: "A free-form shape: pull the points, edges and faces of a cage, and a smooth body follows" },
    ToolDef { key: "form_box", label: "Box", tip: "A rounded box to shape" },
    ToolDef { key: "form_plane", label: "Plane", tip: "An open sheet to shape" },
    ToolDef { key: "form_cylinder", label: "Cylinder", tip: "A round bar to shape" },
    ToolDef { key: "form_ball", label: "Ball", tip: "A ball of six sides to shape" },
    ToolDef { key: "form_ring", label: "Ring", tip: "A ring to shape" },
    ToolDef { key: "form_pipe", label: "Pipe", tip: "A round pipe along a line of a sketch: click a curve of it" },
    ToolDef { key: "form_draw", label: "Draw Sketch", tip: "Draw a sketch's line out square to it: click a curve of it" },
    ToolDef { key: "form_turn", label: "Turn Sketch", tip: "Turn a sketch's line about an axis: click a curve of it" },
    ToolDef { key: "form_sweep", label: "Sweep Sketch", tip: "Carry a line of a sketch along another: click the line, then the path" },
    ToolDef { key: "form_loft", label: "Loft Sketches", tip: "A skin through lines of sketches: click them in turn, then Make it" },
    ToolDef { key: "form_extrude", label: "Extrude", tip: "Draw the picked faces out of the form" },
    ToolDef { key: "form_insert", label: "Insert Edge", tip: "A new line of edges across the picked edge, right round the form" },
    ToolDef { key: "form_point", label: "Insert Point", tip: "A point on each picked edge, joined where two lie on one face; or join two picked points across a face" },
    ToolDef { key: "form_slide", label: "Slide Edge", tip: "Move the picked edges along the form towards the next ones; a negative number goes the other way" },
    ToolDef { key: "form_bevel", label: "Bevel Edge", tip: "A row of faces in place of the picked line of edges" },
    ToolDef { key: "form_interpolate", label: "Interpolate", tip: "Move the cage so that the surface goes through where its points are" },
    ToolDef { key: "form_subdivide", label: "Subdivide", tip: "Cut the picked faces into smaller ones" },
    ToolDef { key: "form_bridge", label: "Bridge", tip: "Join the two picked faces by a tube, also through the form" },
    ToolDef { key: "form_fill", label: "Fill Hole", tip: "Close the opening at the picked edge with a face" },
    ToolDef { key: "form_weld", label: "Weld", tip: "Make the picked points one" },
    ToolDef { key: "form_crease", label: "Crease", tip: "Make the picked edges sharp" },
    ToolDef { key: "form_uncrease", label: "Uncrease", tip: "Make the picked edges smooth again" },
    ToolDef { key: "form_flatten", label: "Flatten", tip: "Lay the picked points on one plane" },
    ToolDef { key: "form_smooth", label: "Smooth", tip: "Even the picked points out between their neighbours" },
    ToolDef { key: "form_thicken", label: "Thicken", tip: "Make a wall of an open form" },
    ToolDef { key: "form_delete", label: "Delete", tip: "Take the picked faces out, or join what an edge or a point divides" },
    ToolDef { key: "form_round", label: "Circular", tip: "Put the form round an axis, joined where it meets itself; say the axis and how often under Alike round" },
    ToolDef { key: "form_mirror", label: "Mirror", tip: "Add the form's image in the plane through the origin" },
    ToolDef { key: "configs", label: "Configurations", tip: "A table of variants of the design: other sizes, features left out, other materials" },
    ToolDef { key: "component", label: "New Component", tip: "Group the selected bodies: they move together and count as one part" },
    ToolDef { key: "occurrence", label: "Place Again", tip: "Another of the selected component or bodies; it follows every change to the original" },
    ToolDef { key: "asbuilt", label: "As-Built Joint", tip: "Let a body turn or slide from where it already is: click the body, then the hole or face it moves about" },
    ToolDef { key: "joint", label: "Joint", tip: "Join a body to another by faces or circular edges" },
    ToolDef { key: "closeloop", label: "Close Loop", tip: "Join the two ends of a chain of joints, so that its parts move as one mechanism: a linkage, a crank with a piston" },
    ToolDef { key: "drive", label: "Drag Joints", tip: "Move the parts by hand: drag one, and its joints and all that is joined to it move along" },
    ToolDef { key: "constrain", label: "Constrain", tip: "Place a body by mate/flush/concentric/angle constraints" },
    ToolDef { key: "plane", label: "Offset Plane", tip: "Construction plane offset from a plane or face" },
    ToolDef { key: "plane_angle", label: "Plane at Angle", tip: "Plane through an axis at an angle" },
    ToolDef { key: "plane_3pt", label: "Plane 3 Points", tip: "Plane through three points" },
    ToolDef { key: "midplane", label: "Midplane", tip: "Plane halfway between two faces/planes" },
    ToolDef { key: "plane_tangent", label: "Tangent Plane", tip: "Plane touching a cylindrical face" },
    ToolDef { key: "planepattern", label: "Pattern Plane or Axis", tip: "Repeat a construction plane or axis in rows, round an axis or along a path" },
    ToolDef { key: "plane_path", label: "Plane Along Path", tip: "Plane square to a sketch path at a point along it" },
    ToolDef { key: "axis_points", label: "Axis Through Two Points", tip: "Axis through two corners, centres or other points" },
    ToolDef { key: "point", label: "Construction Point", tip: "A point at a corner or centre, where lines or planes meet, or along a path" },
    ToolDef { key: "axis", label: "Axis", tip: "Construction axis" },
    ToolDef { key: "axis_cyl", label: "Axis Through Cylinder", tip: "Axis of a cylindrical, conical, spherical or toroidal face" },
    ToolDef { key: "axis_normal", label: "Axis Normal to Face", tip: "Axis square to a flat face through its centre" },
    ToolDef { key: "measure", label: "Measure", tip: "Distance between two picked points" },
    ToolDef { key: "m_size", label: "Size on Model", tip: "Write the size of what is selected on the model: an edge, a round face, or what lies between two" },
    ToolDef { key: "m_frame", label: "Tolerance on Model", tip: "A feature control frame on the selected face or edge" },
    ToolDef { key: "m_datum", label: "Datum on Model", tip: "Name the selected face or edge as a datum" },
    ToolDef { key: "m_texture", label: "Finish on Model", tip: "A surface texture on the selected face" },
    ToolDef { key: "m_weld", label: "Weld on Model", tip: "A weld symbol on the selected edge" },
    ToolDef { key: "m_note", label: "Note on Model", tip: "Words that point at the selected face or edge" },
    ToolDef { key: "zebra", label: "Zebra Analysis", tip: "Reflection stripes: they kink where faces meet without tangency" },
    ToolDef { key: "draftana", label: "Draft Analysis", tip: "Colour faces by their draft angle to a pull direction: green positive, red negative, yellow under the threshold" },
    ToolDef { key: "curvana", label: "Curvature Map Analysis", tip: "Colour surfaces by how tightly they curve, from flat (blue) to tight (red)" },
    ToolDef { key: "envana", label: "Environment Map Analysis", tip: "Bodies as mirrors in a lined room: the lines bend with the surface and break at creases" },
    ToolDef { key: "combana", label: "Curvature Comb Analysis", tip: "Teeth along edges, as tall as the edge bends there" },
    ToolDef { key: "isoana", label: "Isocurve Analysis", tip: "Lines of even parameter over faces, with curvature combs if wanted" },
    ToolDef { key: "toolana", label: "Minimum Radius Analysis", tip: "Where inside curves are too tight for a round tool, and which inside edges are sharp" },
    ToolDef { key: "scan", label: "Compare Scan", tip: "How far a scanned or printed part, as a mesh, is off its model: laid onto it by itself and painted where it has too much or too little" },
    ToolDef { key: "adviceana", label: "Design Advice", tip: "What of a part will be hard to mould in plastic: thin and thick walls, undercuts, little draft, narrow gaps" },
    ToolDef { key: "reachana", label: "Accessibility Analysis", tip: "What can be reached straight in from one side, and what is covered" },
    ToolDef { key: "import", label: "Import", tip: "Import STEP / IGES / STL / OBJ / 3MF" },
    ToolDef { key: "insert_design", label: "Insert Design", tip: "Another Construct design as a component of this one, linked to its file" },
    ToolDef { key: "derive", label: "Derive", tip: "Bring the bodies of another Construct design" },
    ToolDef { key: "direct", label: "Work without history", tip: "Direct modelling: what is done to bodies is not kept as steps in the timeline; the same tool turns history on again" },
    ToolDef { key: "findfeat", label: "Find Features", tip: "Find holes, chamfers and rounded edges in a solid without history, such as an imported one, and make features of them" },
    ToolDef { key: "bake", label: "Bake history", tip: "Replace the features before the timeline's marker with their bodies; what is after it goes on working (one undo step)" },
    ToolDef { key: "import_sketch", label: "DXF/SVG", tip: "Import a DXF or SVG as a sketch" },
    ToolDef { key: "surf_extrude", label: "Extrude", tip: "Surface from sketch curves" },
    ToolDef { key: "surf_box", label: "Box", tip: "The four sides of a box as a surface" },
    ToolDef { key: "surf_cylinder", label: "Cylinder", tip: "The round side of a cylinder as a surface" },
    ToolDef { key: "surf_sphere", label: "Sphere", tip: "A sphere as a surface" },
    ToolDef { key: "surf_cone", label: "Cone", tip: "The round side of a cone as a surface" },
    ToolDef { key: "surf_torus", label: "Torus", tip: "A torus as a surface" },
    ToolDef { key: "surf_revolve", label: "Revolve", tip: "Surface turned from sketch curves" },
    ToolDef { key: "surf_loft", label: "Loft", tip: "Surface through sketch curve sections" },
    ToolDef { key: "surf_sweep", label: "Sweep", tip: "Surface from a curve swept along a path" },
    ToolDef { key: "patch", label: "Patch", tip: "Flat surface filling a profile" },
    ToolDef { key: "boundary_patch", label: "Boundary Fill", tip: "Surface filling a loop of edges" },
    ToolDef { key: "trim", label: "Trim", tip: "Cut a surface back with a plane or body" },
    ToolDef { key: "blend", label: "Blend", tip: "A smooth surface from the edges of one body to those of another, tangent to their faces or bent as they are" },
    ToolDef { key: "ruled", label: "Ruled", tip: "A surface of straight lines standing on edges: on from their faces, square to them, or one way all along" },
    ToolDef { key: "untrim", label: "Untrim", tip: "Make a surface's faces whole again: fill their holes, or take the outside back to a rectangle" },
    ToolDef { key: "extend", label: "Extend", tip: "Grow a surface past its free edges, naturally or along its tangent" },
    ToolDef { key: "stitch", label: "Stitch", tip: "Sew surfaces; closed ones become solids" },
    ToolDef { key: "repair", label: "Repair", tip: "Mend a damaged body: turn faces, close gaps and openings, make a closed skin a solid" },
    ToolDef { key: "unstitch", label: "Unstitch", tip: "Break a body into its faces" },
    ToolDef { key: "reverse", label: "Reverse Normal", tip: "Flip a surface's normals" },
    ToolDef { key: "flange", label: "Flange", tip: "Sheet metal contour flange" },
    ToolDef { key: "edge_flange", label: "Edge Flange", tip: "A bent flange along a straight edge" },
    ToolDef { key: "bend", label: "Bend", tip: "Bend a flat sheet along a sketch line" },
    ToolDef { key: "to_sheet", label: "Convert", tip: "Convert to Sheet Metal: find a solid's thickness and give the design a rule for it" },
    ToolDef { key: "join_bend", label: "Join by Bend", tip: "Join two flat sheets by a bend where their planes meet" },
    ToolDef { key: "corner", label: "Corner", tip: "Corner Closure: run two flanges on until they meet at the corner, with a gap or an overlap" },
    ToolDef { key: "rip", label: "Rip", tip: "Open a closed sheet with a slot, or take out a wall, so it can be laid flat" },
    ToolDef { key: "parts", label: "Parts List", tip: "Every part with its quantity and mass, and rows for what is not modelled, such as screws" },
    ToolDef { key: "anim_new", label: "New Storyboard", tip: "Another storyboard, beginning with the view as it is now" },
    ToolDef { key: "anim_move", label: "Transform", tip: "Move and turn parts, by arrows in the view or by numbers" },
    ToolDef { key: "anim_home", label: "Home", tip: "Bring parts back to where the design has them" },
    ToolDef { key: "anim_explode", label: "Explode", tip: "One level: pull the assembly apart: components at the top, and loose bodies, stay whole" },
    ToolDef { key: "anim_explode_all", label: "Explode All", tip: "All levels: pull the assembly apart down to the innermost components" },
    ToolDef { key: "anim_show", label: "Show", tip: "Parts come into sight" },
    ToolDef { key: "anim_hide", label: "Hide", tip: "Parts go out of sight" },
    ToolDef { key: "anim_colour", label: "Colour", tip: "Parts take on another colour" },
    ToolDef { key: "anim_view", label: "View", tip: "Lead the view to how it is now" },
    ToolDef { key: "anim_motion", label: "Motion", tip: "A motion study of the design plays in the storyboard: joints move as they do" },
    ToolDef { key: "anim_publish", label: "Publish", tip: "Render the storyboard as MP4, WebM, GIF or pictures" },
    ToolDef { key: "motion", label: "Motion Study", tip: "Move several joints, each on its own timing, and check for collisions on the way" },
    ToolDef { key: "sheet_rule", label: "Rule", tip: "Thickness, bend radius and K-factor for the sheet metal of this design" },
    ToolDef { key: "unfold", label: "Unfold", tip: "Flat pattern" },
    ToolDef { key: "meshedit", label: "Mesh Edit", tip: "Repair, fill holes, smooth or reduce a mesh" },
    ToolDef { key: "facegroups", label: "Face Groups", tip: "Split a mesh into areas at its sharp edges" },
    ToolDef { key: "combinegroups", label: "Combine Groups", tip: "Make one face group of several" },
    ToolDef { key: "deletegroups", label: "Delete Groups", tip: "Take face groups out of a mesh" },
    ToolDef { key: "meshcut", label: "Plane Cut", tip: "Cut a mesh in two, or cut one side away, along a plane" },
    ToolDef { key: "meshsection", label: "Mesh Section", tip: "A sketch of lines, arcs and circles where a plane cuts a mesh" },
    ToolDef { key: "lattice", label: "Lattice", tip: "Make a part light: fill it with the walls of a repeating pattern under a solid skin. It becomes a mesh, for printing" },
    ToolDef { key: "organic", label: "Mesh to Form", tip: "Turn a rounded closed mesh, such as a scan or a sculpture, into a smooth solid whose cage can be edited" },
    ToolDef { key: "mesh2brep", label: "Mesh to B-Rep", tip: "Turn a closed mesh into a solid" },
    ToolDef { key: "stress", label: "Static Stress", tip: "Linear static stress study" },
    ToolDef { key: "thermal", label: "Thermal", tip: "Steady thermal study" },
    ToolDef { key: "lightest", label: "Lightest", tip: "Take away from a part all it does not need for its loads" },
    ToolDef { key: "joinplaces", label: "Join", tip: "Make the lightest part between chosen places, from nothing" },
    ToolDef { key: "gen_bodies", label: "Bodies", tip: "Bodies that become the ends of a new part, such as bolt pads: select them before or after" },
    ToolDef { key: "gen_faces", label: "Faces", tip: "Faces the new part lies against: select them before or after" },
    ToolDef { key: "gen_point", label: "Point", tip: "A point with a pad round it, at the selected corner if there is one" },
    ToolDef { key: "gen_clear", label: "Stay Clear", tip: "Bodies nothing of the new part may touch: select them before or after" },
    ToolDef { key: "interference", label: "Interference", tip: "Find bodies that overlap or come too close" },
    ToolDef { key: "print", label: "3D Print", tip: "Open the parts in your slicing program: OrcaSlicer, Bambu Studio, PrusaSlicer, Cura or any other" },
    ToolDef { key: "appearance", label: "Appearance", tip: "Body colours" },
    ToolDef { key: "scene", label: "Scene", tip: "Background, edges and lighting look" },
    ToolDef { key: "capture", label: "Capture Image", tip: "Save the viewport as a PNG image" },
    ToolDef { key: "draw_section", label: "Section", tip: "Draw a line across a view to see the part cut there" },
    ToolDef { key: "draw_aligned", label: "Aligned Section", tip: "A section whose line has a bend: its second leg is turned into the plane of the first" },
    ToolDef { key: "draw_offset", label: "Offset Section", tip: "A section whose line steps aside, to go through holes that are not in line" },
    ToolDef { key: "draw_aux", label: "Auxiliary", tip: "Click the two ends of a slanted edge to see that side square on, at its true size" },
    ToolDef { key: "draw_detail", label: "Detail", tip: "Circle a small part of a view to draw it larger" },
    ToolDef { key: "draw_chain", label: "Chain", tip: "Dimensions end to end: place the first, then click the next points" },
    ToolDef { key: "draw_baseline", label: "Baseline", tip: "Dimensions from one shared point, stacked: place the first, then click the next points" },
    ToolDef { key: "draw_ordinate", label: "Ordinate", tip: "Distances from one point, written at each point without arrows" },
    ToolDef { key: "draw_break", label: "Break", tip: "Leave out the middle of a long part: click where it stops and where it goes on" },
    ToolDef { key: "draw_arc", label: "Arc Length", tip: "The length along an arc" },
    ToolDef { key: "draw_chamfer", label: "Chamfer", tip: "Click the slanted edge, then the straight edge beside it: 2 × 45°" },
    ToolDef { key: "draw_jog", label: "Jogged Radius", tip: "A radius with a broken line, for an arc whose centre is far off" },
    ToolDef { key: "draw_dim", label: "Dimension", tip: "Dimension an edge, two points or two edges on the sheet" },
    ToolDef { key: "draw_holes", label: "Hole Table", tip: "The round holes a view shows, with where they are and their sizes, kept up with the model" },
    ToolDef { key: "draw_table", label: "Table", tip: "A table of your own on the sheet, its first row the heading" },
    ToolDef { key: "draw_note", label: "Note", tip: "Words with a leader to an edge or corner, or standing on the sheet" },
    ToolDef { key: "draw_frame", label: "Tolerance", tip: "A feature control frame: flatness, position, runout and the rest" },
    ToolDef { key: "draw_datum", label: "Datum", tip: "Name an edge as a datum for tolerance frames" },
    ToolDef { key: "draw_texture", label: "Finish", tip: "A surface texture symbol with its roughness" },
    ToolDef { key: "draw_weld", label: "Weld", tip: "A weld symbol" },
    ToolDef { key: "draw_revision", label: "Revision", tip: "Mark what a revision changed: its letter in a circle" },
    ToolDef { key: "export_drawing", label: "Export", tip: "Save the drawing as PDF, SVG or DXF" },
    ToolDef { key: "export_exploded", label: "Exploded", tip: "Export an exploded isometric drawing" },
    ToolDef { key: "fit", label: "Fit", tip: "Fit the model in the view (F)" },
];

pub fn tool(key: &str) -> Option<&'static ToolDef> {
    TOOLS.iter().find(|t| t.key == key)
}

/// One command search result: the tool, the workspace and dropdown that hold it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub key: &'static str,
    pub space: Space,
    pub group: &'static str,
}

/// Command search (Fusion's S box): every command of every workspace, the current
/// workspace's first, best matches first: the name starting with the query, then a word of
/// it, then the name containing it, then its description. An empty query suggests Sketch
/// and then the current workspace's commands. At most `limit` results.
pub fn search(query: &str, current: Space, limit: usize) -> Vec<Found> {
    let q = query.trim().to_lowercase();
    let mut all: Vec<Found> = Vec::new();
    let order = std::iter::once(current).chain(Space::ALL.into_iter().filter(|s| *s != current));
    for space in order {
        for (group, keys) in groups(space) {
            for key in keys.iter().copied() {
                if tool(key).is_some() && !all.iter().any(|f| f.key == key) {
                    all.push(Found { key, space, group });
                }
            }
        }
    }
    if q.is_empty() {
        if let Some(i) = all.iter().position(|f| f.key == "sketch") {
            let f = all.remove(i);
            all.insert(0, f);
        }
        all.retain(|f| f.space == current || f.key == "sketch");
        all.truncate(limit);
        return all;
    }
    let score = |f: &Found| -> Option<u8> {
        let t = tool(f.key)?;
        let label = t.label.to_lowercase();
        if label.starts_with(&q) {
            Some(0)
        } else if label.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&q)) {
            Some(1)
        } else if label.contains(&q) {
            Some(2)
        } else if t.tip.to_lowercase().contains(&q) || f.key.contains(&q) {
            Some(3)
        } else {
            None
        }
    };
    let mut hits: Vec<(u8, usize, Found)> = all.iter().enumerate().filter_map(|(i, f)| score(f).map(|s| (s, i, *f))).collect();
    // stable: by score, then the current workspace's first (the collection order)
    hits.sort_by_key(|(s, i, _)| (*s, *i));
    hits.into_iter().map(|(_, _, f)| f).take(limit).collect()
}

/// The toolbar while a form is open.
pub const FORM_TOOLS: &[(&str, &[&str])] = &[
    ("CREATE", &["form_box", "form_plane", "form_cylinder", "form_ball", "form_ring", "form_pipe", "form_draw", "form_turn", "form_sweep", "form_loft"]),
    ("SYMMETRY", &["form_mirror", "form_round"]),
    ("CLOSE", &["form_fill", "form_thicken"]),
    ("MODIFY", &["form_extrude", "form_insert", "form_point", "form_slide", "form_bevel", "form_subdivide", "form_bridge", "form_delete"]),
    ("SMOOTHNESS", &["form_weld", "form_crease", "form_uncrease", "form_flatten", "form_smooth", "form_interpolate"]),
];

pub type Groups = &'static [(&'static str, &'static [&'static str])];

/// The dropdown groups of a workspace, left to right.
pub fn groups(space: Space) -> Groups {
    match space {
        Space::Design => &[
            ("CREATE", &["sketch", "form", "extrude", "revolve", "sweep", "loft", "rib", "web", "emboss", "boss", "snap", "lip", "rest", "hole", "thread", "coil", "pipe", "box", "cylinder", "sphere", "cone", "torus", "text", "pattern", "circpattern", "pathpattern", "mirror", "featpattern", "featmirror", "facepattern", "facemirror", "geopattern", "thicken", "bfill", "findfeat"]),
            ("MODIFY", &["presspull", "fillet", "chamfer", "shell", "draft", "scale", "combine", "splitface", "split", "silhouette", "offsetbody", "replaceface", "deleteface", "move", "align", "repair", "params", "configs", "bake", "direct", "lattice"]),
            ("ASSEMBLE", &["component", "occurrence", "joint", "asbuilt", "closeloop", "drive", "constrain", "motion", "parts"]),
            ("CONSTRUCT", &["plane", "midplane", "plane_angle", "plane_tangent", "plane_3pt", "plane_path", "axis", "axis_cyl", "axis_normal", "axis_points", "point", "planepattern"]),
            ("INSPECT", &["measure", "interference", "scan", "zebra", "envana", "draftana", "curvana", "combana", "isoana", "reachana", "toolana", "adviceana"]),
            ("ANNOTATE", &["m_size", "m_frame", "m_datum", "m_texture", "m_weld", "m_note"]),
            ("INSERT", &["import", "insert_design", "derive", "import_sketch"]),
        ],
        Space::Surface => &[
            ("CREATE", &["sketch", "surf_extrude", "surf_revolve", "surf_loft", "surf_sweep", "surf_box", "surf_cylinder", "surf_sphere", "surf_cone", "surf_torus", "patch", "boundary_patch", "blend", "ruled", "surf_offset", "thicken", "bfill"]),
            ("MODIFY", &["trim", "untrim", "extend", "stitch", "unstitch", "repair", "reverse", "split", "move", "scale"]),
            ("CONSTRUCT", &["plane", "midplane", "plane_angle", "plane_tangent", "plane_3pt", "plane_path", "axis", "axis_cyl", "axis_normal", "axis_points", "point", "planepattern"]),
            ("INSPECT", &["measure"]),
            ("INSERT", &["import", "import_sketch"]),
        ],
        Space::SheetMetal => &[
            ("CREATE", &["sketch", "flange", "edge_flange", "bend", "to_sheet", "extrude", "hole"]),
            ("MODIFY", &["sheet_rule", "corner", "join_bend", "rip", "unfold", "fillet", "chamfer", "combine", "move", "params", "configs"]),
            ("CONSTRUCT", &["plane", "midplane", "plane_angle", "plane_tangent", "plane_path", "axis", "axis_cyl", "axis_normal", "axis_points", "point", "planepattern"]),
            ("INSPECT", &["measure"]),
        ],
        Space::Mesh => &[
            ("PREPARE", &["import", "meshedit", "facegroups", "combinegroups", "deletegroups"]),
            ("CREATE", &["meshsection", "sketch", "extrude", "plane"]),
            ("MODIFY", &["meshcut", "lattice", "mesh2brep", "organic", "move", "scale", "combine"]),
            ("INSPECT", &["measure", "scan"]),
        ],
        Space::Simulation => &[("STUDIES", &["stress", "thermal", "interference", "lightest"]), ("INSPECT", &["measure"])],
        Space::Generative => &[("PLACES", &["joinplaces", "gen_bodies", "gen_faces", "gen_point"]), ("ROOM", &["gen_clear"]), ("INSPECT", &["measure"])],
        Space::Manufacture => &[("PRINT", &["print"]), ("INSPECT", &["measure"])],
        Space::Animation => &[("STORYBOARD", &["anim_new"]), ("TRANSFORM", &["anim_move", "anim_home", "anim_explode", "anim_explode_all", "anim_show", "anim_hide", "anim_colour", "anim_motion"]), ("VIEW", &["anim_view"]), ("PUBLISH", &["anim_publish"])],
        Space::Render => &[("SETUP", &["appearance", "scene"]), ("RENDER", &["capture"])],
        Space::Drawing => &[("DRAWING VIEWS", &["draw_section", "draw_offset", "draw_aligned", "draw_aux", "draw_detail", "draw_break"]), ("DIMENSIONS", &["draw_dim", "draw_arc", "draw_chamfer", "draw_jog", "draw_chain", "draw_baseline", "draw_ordinate"]), ("SYMBOLS", &["draw_note", "draw_table", "draw_holes", "draw_frame", "draw_datum", "draw_texture", "draw_weld", "draw_revision"]), ("EXPORT", &["export_drawing", "export_exploded"])],
    }
}

/// The tools shown on a workspace's toolbar out of the box.
pub fn default_bar(space: Space) -> &'static [&'static str] {
    match space {
        Space::Design => &["sketch", "extrude", "revolve", "hole", "box", "presspull", "fillet", "chamfer", "shell", "combine", "move", "joint", "plane", "measure", "m_size", "import"],
        Space::Surface => &["sketch", "surf_extrude", "surf_revolve", "surf_loft", "patch", "surf_offset", "trim", "stitch", "plane", "measure"],
        Space::SheetMetal => &["sketch", "flange", "edge_flange", "bend", "corner", "join_bend", "sheet_rule", "rip", "unfold", "plane", "measure"],
        Space::Mesh => &["import", "meshedit", "facegroups", "meshcut", "lattice", "meshsection", "mesh2brep", "organic", "measure"],
        Space::Simulation => &["stress", "thermal", "interference", "lightest", "measure"],
        Space::Generative => &["gen_bodies", "gen_faces", "gen_point", "gen_clear", "measure"],
        Space::Manufacture => &["print", "measure"],
        Space::Render => &["appearance", "scene", "capture"],
        Space::Animation => &["anim_new", "anim_move", "anim_home", "anim_explode", "anim_explode_all", "anim_show", "anim_hide", "anim_colour", "anim_motion", "anim_view", "anim_publish"],
        Space::Drawing => &["draw_section", "draw_aux", "draw_detail", "draw_dim", "draw_chain", "draw_baseline", "draw_ordinate", "draw_note", "draw_frame", "draw_datum", "draw_texture", "draw_weld", "export_drawing", "export_exploded"],
    }
}

/// The user's choices, saved between sessions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    pub space: Space,
    /// Per workspace key: the tools on its toolbar (absent: the defaults).
    pub bars: BTreeMap<String, Vec<String>>,
    /// Per workspace key: tools taken out of its dropdowns.
    pub hidden: BTreeMap<String, BTreeSet<String>>,
    pub snap_objects: bool,
    pub snap_grid: bool,
    pub snap_angle: bool,
    pub snap_align: bool,
    pub angle_step: f64,
    pub sketch_grid: bool,
    /// Viewport background: 0 dark gradient, 1 light gradient, 2 flat.
    pub background: u8,
    pub icon_labels: bool,
    /// Index into `gpu::Style::ALL`.
    pub visual_style: u8,
    /// Shade bodies by their material's finish (metal, roughness, clear).
    pub finishes: bool,
    /// Those in the light that pictures are traced in.
    pub live_light: bool,
    /// And with the shadows the model casts on itself.
    pub live_shadows: bool,
    /// A click on an edge for a tool takes those that run on from it without a corner too.
    pub tangent_chain: bool,
    /// Also where they take long: they were switched on by hand.
    pub live_shadows_kept: bool,
    pub zebra: bool,
    /// Viewport analysis shading: 0 none, 1 draft, 2 curvature map, 3 environment map,
    /// 4 tool radius, 5 reach.
    pub analysis: u8,
    /// Draft analysis pull direction: 0 +Z, 1 +Y, 2 +X, 3 -Z, 4 -Y, 5 -X.
    pub draft_dir: u8,
    /// Draft analysis threshold in degrees.
    pub draft_angle: f32,
    /// Curvature map reference radius (mm): curvature 1/r sits mid-scale.
    pub curv_radius: f32,
    /// Curvature combs: teeth per line, and the tallest tooth in percent of the model's size.
    pub comb_teeth: u32,
    pub comb_size: f32,
    /// The same for the combs on isocurves.
    pub iso_teeth: u32,
    pub iso_size: f32,
    /// Isocurves: lines each way, which ways (0 both, 1 and 2 one), and combs on them.
    pub iso_lines: u32,
    pub iso_way: u8,
    pub iso_combs: bool,
    /// The largest and smallest round tool to fit into inside curves (mm).
    pub tool_max: f32,
    pub tool_min: f32,
    pub tool_sharp: bool,
    /// The side things are reached from, counted as `draft_dir`.
    pub reach_dir: u8,
    /// Selection filters (what a click or window may select) and the one kind that is taken
    /// instead of them: 0 none, 1 bodies, 2 faces, 3 edges, 4 components.
    pub sel_bodies: bool,
    pub sel_faces: bool,
    pub sel_edges: bool,
    pub sel_priority: u8,
    /// Left-drag on empty space draws a selection window (else it orbits).
    pub window_select: bool,
    /// What a left-drag draws: 0 a window, 1 a freeform loop, 2 it paints.
    pub sel_mode: u8,
    /// Windows and loops also take what is hidden.
    pub sel_through: bool,
    pub sel_sketches: bool,
    pub sel_planes: bool,
    pub sel_axes: bool,
    pub sel_joints: bool,
    /// Closed profiles, points and single curves of sketches.
    pub sel_profiles: bool,
    pub sel_points: bool,
    pub sel_curves: bool,
    pub sel_vertices: bool,
    /// The slicing programs parts are opened in.
    pub slicers: Vec<std::path::PathBuf>,
    /// The only one, as older versions kept it.
    #[serde(skip_serializing)]
    pub slicer: Option<std::path::PathBuf>,
    /// Middle-drag pans and right-drag orbits, and the other way round with Shift. Else, as up to 0.1.0.253, middle-drag orbits,
    /// and right-drag or Shift+middle-drag pans. (Under a name of its own in the file: what older versions wrote there was their
    /// way, whether it had been chosen or not.)
    #[serde(rename = "pan_with_middle")]
    pub middle_pans: bool,
    /// Turning the wheel away zooms out.
    pub zoom_reversed: bool,
    /// How far one turn of the wheel zooms; 1 is usual.
    pub zoom_speed: f32,
    /// The size of text and controls; 1 is usual.
    pub scale: f32,
    /// The unit a new design starts in.
    pub new_units: construct_params::LengthUnit,
    /// Looks on GitHub for a newer version at the start; and the one the user wants to hear nothing of.
    pub look_for_updates: bool,
    pub skip_version: Option<String>,
    /// Minutes between recovery copies of unsaved work.
    pub recovery_minutes: u32,
    /// Drawing sheet setups the user saved.
    pub templates: Vec<construct_model::drawing::Template>,
    /// The name of the one new sheets start from; none: the usual sheet.
    pub new_sheets: Option<String>,
    /// Appearances the user saved.
    pub looks: Vec<construct_model::look::Named>,
    /// Materials the user made, in any design.
    pub materials: Vec<construct_model::material::Material>,
    /// Sheet metal rules the user saved.
    pub sheet_rules: Vec<construct_model::sheetmetal::SheetRule>,
    /// Scripts that may run as features, by their whole text.
    pub allowed_scripts: Vec<String>,
}

impl Default for UiSettings {
    fn default() -> Self {
        UiSettings {
            space: Space::Design,
            bars: BTreeMap::new(),
            hidden: BTreeMap::new(),
            snap_objects: true,
            snap_grid: true,
            snap_angle: true,
            snap_align: true,
            angle_step: 15.0,
            sketch_grid: true,
            background: 0,
            icon_labels: true,
            visual_style: 0,
            finishes: true,
            live_light: false,
            live_shadows: true,
            tangent_chain: true,
            live_shadows_kept: false,
            zebra: false,
            analysis: 0,
            draft_dir: 0,
            draft_angle: 1.0,
            curv_radius: 10.0,
            comb_teeth: 50,
            comb_size: 10.0,
            iso_teeth: 50,
            iso_size: 10.0,
            iso_lines: 5,
            iso_way: 0,
            iso_combs: false,
            tool_max: 6.0,
            tool_min: 2.0,
            tool_sharp: true,
            reach_dir: 0,
            sel_bodies: true,
            sel_faces: true,
            sel_edges: true,
            sel_priority: 0,
            window_select: true,
            sel_mode: 0,
            sel_through: true,
            sel_sketches: true,
            sel_planes: true,
            sel_axes: true,
            sel_joints: true,
            sel_profiles: true,
            sel_points: true,
            sel_curves: false,
            sel_vertices: true,
            slicers: vec![],
            slicer: None,
            middle_pans: true,
            zoom_reversed: false,
            zoom_speed: 1.0,
            scale: 1.0,
            new_units: Default::default(),
            recovery_minutes: 2,
            look_for_updates: true,
            skip_version: None,
            templates: vec![],
            looks: vec![],
            materials: vec![],
            new_sheets: None,
            sheet_rules: vec![],
            allowed_scripts: vec![],
        }
    }
}

impl UiSettings {
    pub fn path() -> Option<PathBuf> {
        // a test never touches the settings of whoever runs it
        if cfg!(test) {
            return None;
        }
        let base = if cfg!(windows) {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        }?;
        Some(base.join("Construct").join("ui.json"))
    }

    pub fn load() -> Self {
        Self::path().and_then(|p| std::fs::read(p).ok()).and_then(|b| Self::read(&b)).unwrap_or_default()
    }

    fn read(b: &[u8]) -> Option<Self> {
        let mut s: Self = serde_json::from_slice(b).ok()?;
        // what an older version kept as the only slicing program
        let old = s.slicer.take();
        s.slicers.extend(old.filter(|p| !s.slicers.contains(p)).into_iter().collect::<Vec<_>>());
        Some(s)
    }

    /// Whether a drag with the middle or the right button turns the view; else it moves it.
    pub fn orbits(&self, middle: bool, shift: bool) -> bool {
        if self.middle_pans { middle == shift } else { middle && !shift }
    }

    /// What the mouse does to the view, in words.
    pub fn mouse_words(&self) -> &'static str {
        if self.middle_pans { "middle-drag: pan · right-drag: orbit · wheel: zoom" } else { "middle-drag: orbit · right-drag: pan · wheel: zoom" }
    }

    /// How much bigger or smaller a wheel turn makes the view's width.
    pub fn zoom_by(&self, scroll: f32) -> f64 {
        let speed = if self.zoom_speed.is_finite() { self.zoom_speed.clamp(0.1, 5.0) } else { 1.0 };
        let way = if self.zoom_reversed { 1.0 } else { -1.0 };
        (way * scroll as f64 * 0.0015 * speed as f64).exp()
    }

    /// The scale as set, held to what stays usable.
    pub fn safe_scale(&self) -> f32 {
        if self.scale.is_finite() { self.scale.clamp(0.75, 2.0) } else { 1.0 }
    }

    /// The preferences window's settings as they come; toolbars and the rest stay.
    pub fn reset_prefs(&mut self) {
        let d = Self::default();
        *self = UiSettings {
            middle_pans: d.middle_pans,
            zoom_reversed: d.zoom_reversed,
            zoom_speed: d.zoom_speed,
            scale: d.scale,
            background: d.background,
            new_units: d.new_units,
            recovery_minutes: d.recovery_minutes,
            look_for_updates: d.look_for_updates,
            ..std::mem::take(self)
        };
    }

    /// Saves an appearance, in place of one of the user's with the same name.
    pub fn keep_look(&mut self, n: construct_model::look::Named) -> Result<(), String> {
        if n.name.is_empty() {
            return Err("Give the appearance a name.".into());
        }
        if construct_model::look::by_name(&n.name).is_some() {
            return Err("That name belongs to the library.".into());
        }
        match self.looks.iter_mut().find(|x| x.name == n.name) {
            Some(x) => *x = n,
            None => self.looks.push(n),
        }
        Ok(())
    }

    /// The sheet setups there are: the standards, then the user's own.
    pub fn sheet_templates(&self) -> Vec<construct_model::drawing::Template> {
        construct_model::drawing::standards().into_iter().chain(self.templates.iter().cloned()).collect()
    }

    /// Saves a sheet setup, in place of one of the user's with the same name.
    pub fn keep_template(&mut self, t: construct_model::drawing::Template) -> Result<(), String> {
        if t.name.trim().is_empty() {
            return Err("Give the template a name.".into());
        }
        if construct_model::drawing::standards().iter().any(|s| s.name == t.name) {
            return Err("That name belongs to a standard.".into());
        }
        match self.templates.iter_mut().find(|x| x.name == t.name) {
            Some(x) => *x = t,
            None => self.templates.push(t),
        }
        Ok(())
    }

    /// A new, empty design in the chosen unit.
    pub fn new_design(&self) -> construct_model::Document {
        construct_model::Document { units: self.new_units, ..construct_model::Document::new("Untitled") }
    }

    pub fn save(&self) -> Result<(), String> {
        let p = Self::path().ok_or("no settings folder")?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        // write then rename, so a crash never leaves half a file
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }

    pub fn bar(&self, space: Space) -> Vec<String> {
        self.bars
            .get(space.key())
            .cloned()
            .unwrap_or_else(|| default_bar(space).iter().map(|s| s.to_string()).collect())
    }

    pub fn on_bar(&self, space: Space, key: &str) -> bool {
        self.bar(space).iter().any(|k| k == key)
    }

    pub fn set_on_bar(&mut self, space: Space, key: &str, on: bool) {
        let mut bar = self.bar(space);
        bar.retain(|k| k != key);
        if on {
            // keep the dropdown order so pinned tools sit where they belong
            let order: Vec<&str> = groups(space).iter().flat_map(|(_, t)| t.iter().copied()).collect();
            let pos = order.iter().position(|k| *k == key).unwrap_or(usize::MAX);
            let at = bar.iter().position(|k| order.iter().position(|o| o == k).unwrap_or(usize::MAX) > pos).unwrap_or(bar.len());
            bar.insert(at, key.to_string());
        }
        self.bars.insert(space.key().into(), bar);
    }

    pub fn in_menu(&self, space: Space, key: &str) -> bool {
        !self.hidden.get(space.key()).is_some_and(|h| h.contains(key))
    }

    pub fn set_in_menu(&mut self, space: Space, key: &str, on: bool) {
        let h = self.hidden.entry(space.key().into()).or_default();
        if on {
            h.remove(key);
        } else {
            h.insert(key.into());
        }
    }

    pub fn reset(&mut self, space: Space) {
        self.bars.remove(space.key());
        self.hidden.remove(space.key());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_reset_alone_and_hold_bad_values() {
        let mut s = UiSettings { middle_pans: false, scale: 1.5, new_units: construct_params::LengthUnit::Inch, zoom_reversed: true, ..Default::default() };
        s.set_on_bar(Space::Design, "web", true);
        assert_eq!(s.new_design().units, construct_params::LengthUnit::Inch);
        assert!(s.zoom_by(100.0) > 1.0);
        let bar = s.bar(Space::Design);
        s.reset_prefs();
        assert_eq!((s.middle_pans, s.scale, s.bar(Space::Design)), (true, 1.0, bar));
        assert!(s.zoom_by(100.0) < 1.0);
        // a settings file edited by hand
        (s.scale, s.zoom_speed) = (90.0, f32::NAN);
        assert_eq!((s.safe_scale(), s.zoom_by(0.0)), (2.0, 1.0));
        assert!(s.zoom_by(100.0).is_finite());
        // an older file without these settings
        let old: UiSettings = serde_json::from_str("{\"background\":1}").unwrap();
        assert_eq!((old.background, old.recovery_minutes, old.scale), (1, 2, 1.0));
    }

    /// Settings of an older version: its one slicer stays, and what printing kept is left out.
    #[test]
    fn the_slicer_of_an_older_version_is_kept() {
        let old = br#"{"slicer": "C:/x/orca-slicer.exe", "print_profile": "PLA", "print_profiles": [{"name": "PLA", "settings": {"layer_height": 0.2}}], "printers": [], "printer": 0, "scale": 1.25}"#;
        let s = UiSettings::read(old).unwrap();
        assert_eq!((s.slicers.clone(), s.scale), (vec![std::path::PathBuf::from("C:/x/orca-slicer.exe")], 1.25));
        let again = UiSettings::read(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(again.slicers, s.slicers);
    }

    #[test]
    fn appearances_are_kept_with_the_settings() {
        use construct_model::look::{Named, by_name};
        let mut s = UiSettings::default();
        let n = |name: &str, like: &str| Named { name: name.into(), look: by_name(like).unwrap() };
        s.keep_look(n("Shop red", "Gloss red")).unwrap();
        s.keep_look(n("Shop red", "Matt red")).unwrap();
        assert!(s.keep_look(n("", "Gold")).is_err() && s.keep_look(n("gold", "Copper")).is_err());
        let s: UiSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(s.looks, vec![n("Shop red", "Matt red")]);
    }

    #[test]
    fn sheet_templates_are_kept_with_the_settings() {
        use construct_model::drawing::{Drawing, Template};
        let mut s = UiSettings::default();
        let mut d = Drawing::new("Sheet 1", "Lid");
        d.spec.company = "ACME".into();
        s.keep_template(Template::of("Shop", &d)).unwrap();
        d.spec.company = "ACME 2".into();
        s.keep_template(Template::of("Shop", &d)).unwrap();
        let standard = construct_model::drawing::standards()[0].name.clone();
        assert!(s.keep_template(Template::of(" ", &d)).is_err() && s.keep_template(Template::of(standard, &d)).is_err());
        s.new_sheets = Some("Shop".into());
        s.reset_prefs();
        let s: UiSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        let all = s.sheet_templates();
        assert_eq!((all.len(), all[2].spec.company.as_str(), s.new_sheets.as_deref()), (3, "ACME 2", Some("Shop")));
    }

    /// Command search: Sketch first when empty (then only this workspace), prefix matches
    /// before word matches, commands from other workspaces found with their workspace and
    /// dropdown, descriptions searched, each command once, nothing for nonsense.
    #[test]
    fn command_search_ranks_and_finds_every_workspace() {
        let empty = search("", Space::Render, 12);
        assert_eq!(empty[0].key, "sketch");
        assert!(empty[1..].iter().all(|f| f.space == Space::Render), "{empty:?}");
        let f = search("fla", Space::Design, 12);
        assert_eq!((f[0].key, f[0].space, f[0].group), ("flange", Space::SheetMetal, "CREATE"));
        // "pat": names starting with it come before names with a word starting with it
        let p = search("pat", Space::Design, 30);
        let first_word_only = p.iter().position(|f| !tool(f.key).unwrap().label.to_lowercase().starts_with("pat")).unwrap();
        assert!(p[first_word_only..].iter().all(|f| !tool(f.key).unwrap().label.to_lowercase().starts_with("pat")), "{p:?}");
        assert!(p.iter().any(|f| f.key == "pattern") && p.iter().any(|f| f.key == "circpattern"));
        assert_eq!(search("round edges", Space::Design, 5)[0].key, "fillet");
        assert!(search("zzqx", Space::Design, 5).is_empty());
        let all = search("e", Space::Design, 1000);
        let mut keys: Vec<&str> = all.iter().map(|f| f.key).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), all.len());
        // the current workspace's own copy wins (fillet is in Design and Sheet Metal)
        assert_eq!(search("fillet", Space::SheetMetal, 3)[0].space, Space::SheetMetal);
        assert_eq!(search("fillet", Space::Design, 3)[0].space, Space::Design);
    }

    #[test]
    fn every_listed_tool_is_in_the_catalogue() {
        for sp in Space::ALL {
            for (_, tools) in groups(sp) {
                for k in *tools {
                    assert!(tool(k).is_some(), "{k} in {sp:?}");
                }
            }
            for k in default_bar(sp) {
                assert!(tool(k).is_some(), "{k}");
                assert!(groups(sp).iter().any(|(_, t)| t.contains(k)), "{k} on the {sp:?} bar but in none of its menus");
            }
        }
    }

    #[test]
    fn pinning_keeps_menu_order_and_round_trips() {
        let mut s = UiSettings::default();
        assert!(s.on_bar(Space::Design, "fillet"));
        s.set_on_bar(Space::Design, "fillet", false);
        assert!(!s.on_bar(Space::Design, "fillet"));
        s.set_on_bar(Space::Design, "loft", true);
        let bar = s.bar(Space::Design);
        let i = |k: &str| bar.iter().position(|x| x == k).unwrap();
        assert!(i("revolve") < i("loft") && i("loft") < i("hole"), "{bar:?}");
        s.set_in_menu(Space::Design, "torus", false);
        let back: UiSettings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(!back.in_menu(Space::Design, "torus") && back.in_menu(Space::Design, "box"));
        assert_eq!(back.bar(Space::Design), bar);
        let mut r = back.clone();
        r.reset(Space::Design);
        assert!(r.on_bar(Space::Design, "fillet") && r.in_menu(Space::Design, "torus"));
        // other workspaces are untouched
        assert_eq!(back.bar(Space::Surface), UiSettings::default().bar(Space::Surface));
    }
}
