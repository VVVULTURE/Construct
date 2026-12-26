//! `construct mcp`: a Model Context Protocol server on stdio, so AI agents can build and
//! inspect Construct documents. It speaks JSON-RPC 2.0, one message per line.
//!
//! The server holds one open document. Every change goes through the same `Command` list the
//! GUI and `construct run` use, so an agent can do nothing a script could not. Files are only
//! written where the agent names a path, and an existing file is never replaced unless the call
//! says `overwrite: true`.

use construct_io::ExportFormat;
use construct_model::Document;
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

pub const PROTOCOL: &str = "2025-06-18";
const EXAMPLE: &str = include_str!("../../../examples/bracket.json");

pub struct Server {
    doc: Document,
    path: Option<PathBuf>,
    history: History,
    engine: Engine,
    scene: Option<Scene>,
}

impl Server {
    pub fn new(engine: Engine) -> Server {
        Server { doc: Document::new("Untitled"), path: None, history: History::new(), engine, scene: None }
    }

    fn scene(&mut self) -> &Scene {
        if self.scene.is_none() {
            self.scene = Some(self.engine.recompute(&self.doc));
        }
        self.scene.as_ref().unwrap()
    }

    fn changed(&mut self) {
        self.scene = None;
    }

    /// Handles one JSON-RPC message; returns the response (none for notifications).
    pub fn handle(&mut self, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let result: Result<Value, (i64, String)> = match method {
            "initialize" => Ok(json!({
                "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL),
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "construct", "version": construct_model::version() },
                "instructions": "Construct is a parametric CAD modeller. Call command_reference first to learn the command JSON, then apply_commands to build, get_summary to check, and save_document or export to write files."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools() })),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                // one design the kernel breaks down on must not end the server
                let done = crate::guarded(|| self.call(name, &args));
                if done.as_ref().is_err_and(|e| e == crate::BROKE_DOWN) {
                    self.engine.reset();
                    self.changed();
                }
                let done = done.map_err(|e| if e == crate::BROKE_DOWN { format!("{e}; the server goes on. undo takes back the last change") } else { e });
                Ok(match done {
                    Ok(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": false }),
                    Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
                })
            }
            m if m.starts_with("notifications/") => return None,
            m => Err((-32601, format!("method not found: {m}"))),
        };
        id.as_ref()?;
        Some(match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        })
    }

    fn call(&mut self, name: &str, a: &Value) -> Result<String, String> {
        let s = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_string);
        let overwrite = a.get("overwrite").and_then(Value::as_bool).unwrap_or(false);
        match name {
            "command_reference" => Ok(format!(
                "Commands are JSON objects tagged by \"cmd\" (snake_case), applied in order and atomically.\n\
                 Lengths are expressions with units (\"10 mm\", \"len/2\"); angles take \"deg\".\n\
                 Feature kinds include Sketch, Extrude, Revolve, Primitive, Fillet, Chamfer, Shell, Combine, Move, Mirror, Pattern, \
                 ConstructionPlane, ConstructionPlaneBy, ConstructionAxis, ConstructionPoint {{def: {{\"On\": what Align takes as from or to}} | {{\"Axes\": [AxisRef, AxisRef]}} | {{\"Planes\": [PlaneRef, PlaneRef, PlaneRef]}} | {{\"Through\": [AxisRef, PlaneRef]}} | {{\"AlongPath\": {{path, at}}}}}} (the axis and plane kinds have {{\"Points\": [...]}} of the same), Joint (on_moving and target: {{\"Face\": FaceRef}} | {{\"Circle\": EdgeRef}} | {{\"Point\": [x, y, z]}} | {{\"On\": what Align takes}}), Hole {{sketch, points, kind: \"Simple\" | {{\"Counterbore\": {{diameter, depth}}}} | {{\"Countersink\": {{diameter, angle}}}}, diameter, depth: \"ThroughAll\" | {{\"Distance\": len}}; instead of sketch, place: {{face (flat), at: {{\"FromEdges\": [{{edge, distance}}, {{edge, distance}}]}} | {{\"Over\": [{{spot: construction point id}} | {{place: [x, y, z]}} | {{edge: round EdgeRef}}]}}}}}}, (a Sketch may carry projected: [{{\"Face\": FaceRef}} or {{\"Edge\": EdgeRef}} or {{\"MeshSection\": {{body, offset, tolerance}}}}]), Draft, Loft, Sweep, Coil, Thread, PressPull, MoveFaces {{faces, translate: [x, y, z], axis: \"X\" | \"Y\" | \"Z\" (through their middle), angle}}, DeleteFace, Split, Scale, Rib, Emboss {{sketch, profiles (region keys; empty: all), faces: [FaceRef] (of one body, flat or curved), depth (negative sinks them in), flip (the faces lie against the sketch's normal), shift: [x, y], turn, wrap (true: laid round a cylinder in true size)}}, Boss {{sketch, points (ids; empty: all loose ones), body, shape: {{diameter (at the top), height, draft, hole: {{diameter, depth}}, ribs: {{count, thickness, length, height}}}}, flip}}, Snap {{sketch, points, body, shape: {{width, thickness, length (to the edge that catches), hook (depth), tip, catch (angle, empty: square), turn (angle from sketch x), gap}}, flip, mate (body to cut room from)}}, Lip {{face (a flat rim), outside, groove (cut one instead), width, height, gap, mate (body that gets the groove)}}, GeometricPattern {{face (flat), object: Circle|Square|Hexagon|Triangle, layout: Rectangular|Triangular|Hexagonal|Circular|Radial, spacing, spokes (radial: 12), sizes: [first, second], grade: Middle|Along|Rim (by what the size goes from the first to the second), spread (1: evenly), angle, offset: [x, y], facing, margin (from the rim), over (keep those over the rim), depth (empty: through all), op}} (many like objects over a face), Rest {{sketch, profiles (empty: all), body (thin-walled), thickness, side: Inside|Outside|Centre, offset (top of the landing above the sketch, empty: on it), flip (the outside is against the sketch normal)}}, Pipe, Thicken, OffsetSurface {{faces, distance}} (a new surface along their normals), OffsetBody, Text, ContourFlange, Unfold, Bend {{face, sketch, line (curve id), angle (+ up out of the face), bend_radius, k_factor, flip}}, EdgeFlange {{edge, also: [EdgeRef] (more edges that get the same flange), length, angle, bend_radius, k_factor, insets: [from one end, from the other] (empty: none), relief: [width, depth] of the slot beside an end set in (empty: the thickness, 0: none)}}, Rip {{along: {{\"Face\": FaceRef}} (take a wall out) | {{\"Edge\": EdgeRef}} | {{\"Points\": {{from: {{edge: EdgeRef, at (distance along it, empty: its middle)}}, to}}}} (outer edges of one face), gap, side: Centre|Side1|Side2}} (opens a closed sheet so it can be unfolded), JoinByBend {{a: EdgeRef, b: EdgeRef (the straight end of each of two flat sheets), bend_radius}} (extends or cuts both back to a bend where their planes meet; b becomes part of a), CornerClosure {{a: EdgeRef, b: EdgeRef (the upright end edge of two flanges of one body at a corner), gap, overlap (0 to 1, how much of b's thickness a covers; empty: both end alike), flip (b covers a), relief (size cut off the corner of the sheet and the bends' ends; empty: none)}}, Derive {{attachment, bodies, source}} (use the CLI `construct derive` to embed a design), SurfaceExtrude {{sketch, curves, distance, symmetric}}, SurfaceRevolve {{sketch, curves, axis, angle}}, SurfacePrimitive {{kind, plane, origin}} (the sides of a Primitive as a surface), SurfaceLoft {{sections: [[sketch, [curve ids or empty for all]]], ruled}}, SurfaceSweep {{sketch, curves, path_sketch, path_curves}}, MeshToBrep {{body, merge_planar, level: true puts the corners of flat faces a file has rounded into one plane}}, MeshEdit {{body, op: \"Repair\" | \"FillHoles\" | {{\"Smooth\": {{iterations, factor}}}} | {{\"Simplify\": {{off (greatest deviation) or left (triangles)}}}} | {{\"Reduce\": {{cell}}}} (on a grid) | {{\"FaceGroups\": {{angle}}}} | {{\"CombineGroups\": {{groups: [numbers]}}}} | {{\"DeleteGroups\": {{groups}}}} | {{\"Lattice\": {{surface: \"Gyroid\"|\"SchwarzP\"|\"Diamond\", cell, wall, skin (0: open), detail (empty: half the thinnest wall)}}}} (also on a solid, which becomes a mesh)}}, Patch {{sketch, profiles}}, Stitch {{bodies, tolerance}}, Repair {{bodies, gap, close: bool}} (mends a damaged imported body, or several surfaces as one skin; close puts flat faces over flat openings), ReverseNormal {{body}}, BoundaryPatch {{edges, tangent}}, Trim {{body, tool: {{\"Plane\": PlaneRef}} or {{\"Body\": BodyId}}, flip}}, Unstitch {{body}}, FeaturePattern {{feature, body, kind: Linear {{axis, count, spacing, second: {{axis, count, spacing, spread}} or left out, spread: {{both: copies to each side of the original in turn, whole: spacing is the length of the whole run}} or left out}} | Circular {{axis, count, angle, both}}}} (repeats what an earlier feature added to and removed from the body; Pattern and FeaturePattern take skip: [copy numbers to leave out, the original being 1]; FeaturePattern and FeatureMirror take faces: [FaceRef] of the body to repeat the hole, pocket or boss they form in place of the feature), Align {{body, with: [BodyId] (bodies that go along), from, to, flush, slide (do not turn), offset, angle}} (from and to: a FaceRef, {{edge: EdgeRef, at: Middle|Start|End}} or {{corner: EdgeRef, end: bool}}; to also {{plane: PlaneRef}}, {{axis: AxisRef}}, {{sketch: id, point: id or left out}}, {{place: [x, y, z]}} or {{spot: id of a ConstructionPoint}}), FeatureMirror {{feature, body, plane}}, Constrain {{moving, constraints: [{{kind: Mate|Flush|Concentric|Angle|Parallel, a: GeoRef on moving ({{\"Face\": FaceRef}}|{{\"Edge\": EdgeRef}}|{{\"Plane\": PlaneRef}}|{{\"Axis\": AxisRef}}), b: GeoRef, value}}]}}.\n\
                 Components: {{\"cmd\": \"set_components\", \"components\": [{{name, bodies: [BodyId], part_number, properties: [{{name, value, listed}}], parent, origin, grounded}}]}} replaces all components (hand origin back as it was; grounded: true means nothing moves it): bodies that move together (Joint, Constrain) and count as one part in the BOM. \"parent\" names the component it is inside, which takes it along. {{\"cmd\": \"place_component\", \"component\": name, \"translate\": [x, y, z], \"axis\": \"X\"|\"Y\"|\"Z\", \"angle\"}} places one again (turned about the axis through the origin, then moved): its copies follow every change to the original, before or after; feature kind Occurrence {{bodies, translate, axis, angle}} does it for loose bodies. A feature that changes a copy itself makes it a body of its own, with a warning. {{\"cmd\": \"give_origin\", \"component\": name, \"kind\": {{\"ComponentOrigin\": {{base: PlaneRef, translate: [x, y, z], angle}}}}}} gives a component an origin, a feature in the timeline that goes along whenever the whole component is moved: PlaneRef {{\"Copy\": [origin feature, 1|2|3]}} are its XY, XZ and YZ planes, AxisRef {{\"Copy\": [origin feature, 1|2|3]}} its X, Y and Z axes, and Joint takes {{\"Origin\": origin feature}} as on_moving or target. {{\"cmd\": \"set_home\", \"ids\": [features], \"origin\": origin feature}} says that features are part of that component.\n\
                 Joint takes optional limits: {{angle: [min, max], offset: [min, max]}} (empty strings = free); a motion past a limit is held there with a warning; rest: [angle, offset] is where the joint sits when its angle or offset is left empty; contact: true stops the motion where the bodies first touch another solid. Joint kinds: Rigid, Revolute, Slider, Cylindrical, Planar, Ball, PinSlot (offset is the way along the slot, along: EdgeRef its direction). Joint takes as_built: true (the moving body stays where it was made; target is only what it turns about or slides along, on_moving is ignored). Joint takes an optional link to an earlier joint, as gears or a rack: {{joint: id, of: Angle|Offset, moves: \"360 deg\", motion: Angle|Offset, by: \"-180 deg\"}}: whenever that joint has moved `moves` from rest this one has moved `by`.\n\
                 Form {{cage: {{points: [[x, y, z]], faces: [[point numbers from 0, counter-clockwise from outside]], creases: [[[a, b], s]]}}, plane, op, targets}} is a smooth free-form body round a cage (Catmull-Clark); creases name edges, the lower point first, s from 0 to 4, or 10 for one that stays sharp. Every edge lies between two faces that run along it opposite ways; an open cage makes a surface.\n\
                 ReplaceFace {{face, with: {{\"Body\": BodyId}} (a surface), {{\"Face\": FaceRef}} or {{\"Plane\": PlaneRef}}, also: [FaceRef]}} puts flat faces of a solid on another surface.\n\
                 BoundaryPatch {{edges: [EdgeRef], meet: \"Touch\"|\"Tangent\"|\"Curvature\", flip (the edge's other face), own: [{{edge, how, flip}}], through: [sketch ids]}} fills a loop of edges, running on from their faces as asked and through the curves and loose points of sketches.\n\
                 Blend {{from: [EdgeRef], to: [EdgeRef], meet: [\"Touch\"|\"Tangent\"|\"Curvature\", the same for the other side], flip: [bool, bool], weight: [\"1\", \"1\"]}} is a smooth surface between two runs of edges.\n\
                 Ruled {{edges: [EdgeRef], way: \"Tangent\"|\"Normal\"|{{Along: AxisRef}}, distance, angle, flip (from the edges' other face), mitred, join (to the surface it stands on)}} makes strips standing on edges.\n\
                 Untrim {{faces: [FaceRef], what: \"All\"|\"Inside\"|\"Outside\"|\"Picked\", edges: [EdgeRef] (for Picked: one of each opening), distance}} makes faces of a surface whole again.\n\
                 ConstructionPattern {{of (a construction plane or axis feature), kind, skip}} repeats it; other features refer to copy n (2 on) as plane or axis {{\"Copy\": [pattern id, n]}}.\n\
                 OccurrencePattern {{bodies, kind, skip}} repeats whole components (all their bodies); every copy follows the original and is a component too.\n\
                 In both, kind {{\"Mirror\": {{\"plane\": PlaneRef}}}} makes the mirror image (copy 2). FeaturePattern and FeatureMirror take also: [feature ids] to repeat more features along. Mirror {{bodies, plane, join, gap}}: joined surfaces are sewn where their edges are within gap (empty: 0.01 mm).\n\
                 Pattern {{bodies, kind, join, skip}} with kind {{Path: {{path: {{sketch, curves: []}}, count, distance (empty: as far as the path goes), orient, run: {{start (0 to 1), flip, both, gaps (the distance is from copy to copy)}}}}}} lays copies along a sketch path.\n\
                 SplitFace {{faces: [FaceRef], sketch: id or null, curves: [], way: \"Normal\"|\"Closest\"|{{Along: AxisRef}}, by: null|{{Plane: PlaneRef}}|{{Body: BodyId}}|{{Face: {{face, extend}}}}}} cuts faces along sketch curves, or where `by` crosses them; the body stays one.\n\
                 SilhouetteSplit {{body, along: AxisRef, faces_only}} cuts a body where its round faces turn away from a direction: two bodies (the line must lie in one plane) or only the faces.\n\
                 Split {{body, plane}} cuts with a plane; add tool: {{\"Body\": BodyId}} (a surface right across it, or a solid) or {{\"Face\": FaceRef}} to cut with that instead.\n\
                 Rules: {{\"cmd\": \"set_rules\", \"rules\": [{{name, when: \"length > 100 mm\", then: {{\"Only\": [feature ids]}} (these features are there only while it holds) or {{\"Refuse\": \"why\"}} (it must not hold)}}]}} replaces them all. In any expression if(test, a, b), and(..), or(..), not(..) and < <= > >= == != may be used.\n\
                 Sheet metal: {{\"cmd\": \"set_sheet_rule\", \"rule\": {{name, thickness, bend_radius, k_factor}}}} (expressions); ContourFlange, EdgeFlange, Bend, JoinByBend and Unfold take it wherever their own thickness, bend_radius or k_factor is an empty string.\n\
                 Materials: {{\"cmd\": \"set_body_material\", \"body\", \"material\": name}}. One of your own first: {{\"cmd\": \"set_material\", \"name\": \"\" (or the one to change), \"material\": {{name, density (g/cm3), youngs (MPa), poisson, yield_strength (MPa), conductivity (W/(m K)), expansion (1/K), like (the library material it looks like)}}}}; material null deletes it.\n\
                 Looks: {{\"cmd\": \"set_body_look\", \"body\", \"look\": {{rgb: [r, g, b], metal, roughness, clear (each 0 to 1), texture: None | Wood | Brushed | Carbon fibre | Speckle}}}}, or look null to look like the material; {{\"cmd\": \"set_face_look\", \"body\", \"face\": name, \"look\"}} the same for one face; {{\"cmd\": \"set_body_material\", \"body\", \"material\"}} sets what it is made of.\n\
                 Thin walls: an Extrude takes \"wall\": {{\"thickness\": \"2 mm\", \"side\": \"Inside\" (default), \"Outside\" or \"Centre\"}}: a wall along its profiles, or along the open lines of a sketch without closed ones.\n\
                 Properties: {{\"cmd\": \"set_body_properties\", \"body\", \"properties\": [{{name, value, listed (in the BOM)}}]}} replaces what is told about a body; parts told differently are separate BOM rows. {{\"cmd\": \"set_extra_parts\", \"parts\": [{{name, material, qty, mass_g (of one, or null), properties}}]}} replaces the rows for what is not modelled, such as screws.\n\
                 Analyses shown in the app's browser: {{\"cmd\": \"set_analyses\", \"analyses\": [{{name, kind}}]}} replaces them all; kind is \"Zebra\", \"EnvironmentMap\", {{Draft: {{pull: [0,0,1], threshold (degrees)}}}}, {{CurvatureMap: {{radius}}}}, {{MinimumRadius: {{largest, smallest, sharp}}}}, {{Accessibility: {{from: [0,0,1]}}}}, {{DesignAdvice: {{pull: [0,0,1]}}}}, {{CurvatureComb: {{edges: [[BodyId, name]], teeth, tallest (percent of the model's size)}}}} or {{Isocurves: {{faces: [[BodyId, name]], lines, u, v, combs, teeth, tallest}}}}.\n\
                 Configurations: {{\"cmd\": \"capture_configuration\", \"name\"}} records the current parameters, suppression, materials and appearances; {{\"cmd\": \"apply_configuration\", \"name\"}} switches to one.\n\
                 Body ids are [feature id, index]; faces are referred to by stable names (e.g. \"f3:+z\") listed by get_summary.\n\
                 A full working example (an angle bracket):\n{EXAMPLE}"
            )),
            "new_document" => {
                self.doc = Document::new(&s("name").unwrap_or_else(|| "Untitled".into()));
                self.path = None;
                self.history = History::new();
                self.engine.reset();
                self.changed();
                Ok("new empty document".into())
            }
            "open_document" => {
                let p = s("path").ok_or("missing path")?;
                self.doc = construct_io::load(Path::new(&p)).map_err(|e| format!("{p}: {e}"))?;
                self.path = Some(PathBuf::from(&p));
                self.history = History::new();
                self.engine.reset();
                self.changed();
                let note = self.doc.unknown_note().map_or(String::new(), |n| format!("\n{n}"));
                Ok(format!("{}{note}", self.summary_text()))
            }
            "save_document" => {
                let p = s("path").map(PathBuf::from).or_else(|| self.path.clone()).ok_or("no path: give one")?;
                if p.exists() && Some(&p) != self.path.as_ref() && !overwrite {
                    return Err(format!("{} exists; pass overwrite: true to replace it", p.display()));
                }
                construct_io::save(&self.doc, &p).map_err(|e| format!("{}: {e}", p.display()))?;
                self.path = Some(p.clone());
                Ok(format!("saved {}", p.display()))
            }
            "apply_commands" => {
                let cmds = a.get("commands").ok_or("missing commands")?;
                let cmds: Vec<Command> = serde_json::from_value(cmds.clone()).map_err(|e| format!("bad command JSON: {e}"))?;
                self.history.apply_all(&mut self.doc, "agent", &cmds).map_err(|e| format!("refused, nothing changed: {e}"))?;
                self.changed();
                Ok(self.summary_text())
            }
            "run_script" => {
                let script = construct_script::Script::parse(&s("script").ok_or("missing script")?, "script")?;
                let mut vals = script.defaults();
                for (k, v) in a.get("inputs").and_then(Value::as_object).into_iter().flatten() {
                    let at = script.inputs.iter().position(|i| i.name == *k).ok_or_else(|| format!("the script has no input {k}"))?;
                    vals[at] = v.as_str().map_or_else(|| v.to_string(), String::from);
                }
                let said = |p: &[String]| p.iter().map(|l| format!("{l}\n")).collect::<String>();
                let done = script.run(&vals, &self.doc, crate::engine, &Default::default()).map_err(|e| format!("{}{e}\nnothing changed", said(&e.printed)))?;
                if !done.commands.is_empty() {
                    self.history.apply_all(&mut self.doc, &script.name, &done.commands).map_err(|e| format!("refused, nothing changed: {e}"))?;
                    self.changed();
                }
                Ok(format!("{}{}", said(&done.printed), self.summary_text()))
            }
            "undo" | "redo" => {
                let r = if name == "undo" { self.history.undo(&mut self.doc) } else { self.history.redo(&mut self.doc) };
                self.changed();
                r.map(|l| format!("{name}: {l}")).ok_or_else(|| format!("nothing to {name}"))
            }
            "get_summary" => Ok(self.summary_text()),
            "get_document_json" => serde_json::to_string_pretty(&self.doc).map_err(|e| e.to_string()),
            "export" => {
                let p = PathBuf::from(s("path").ok_or("missing path")?);
                if p.exists() && !overwrite {
                    return Err(format!("{} exists; pass overwrite: true to replace it", p.display()));
                }
                let fmt = ExportFormat::from_path(&p).ok_or("unknown format: use .step .iges .stl .obj .3mf")?;
                self.scene_ref();
                let scene = self.scene.take().unwrap();
                let r = construct_io::export_noted(&mut self.engine, &scene, &self.doc, None, fmt);
                self.scene = Some(scene);
                let (bytes, left) = r?;
                std::fs::write(&p, &bytes).map_err(|e| format!("{}: {e}", p.display()))?;
                let left: String = left.iter().map(|l| format!("\nnot in the file: {l}")).collect();
                Ok(format!("wrote {} ({} bytes){left}", p.display(), bytes.len()))
            }
            "motion_study" => {
                let clr = a.get("clearance").and_then(Value::as_f64).unwrap_or(0.0);
                let steps = a.get("steps").and_then(Value::as_u64).unwrap_or(10).clamp(1, 1000) as usize;
                let named = s("study");
                let param = s("param").or(named.as_ref().map(|_| String::new())).ok_or("give param or study")?;
                let num = |k: &str| a.get(k).and_then(Value::as_f64).ok_or(format!("give {k}"));
                let st = if let Some(n) = &named {
                    let m = self.doc.motions.iter().find(|m| m.name.eq_ignore_ascii_case(n)).ok_or_else(|| format!("no motion study named {n}"))?;
                    construct_io::play_study(&mut self.engine, &self.doc, m, m.steps.div_ceil(steps as u32), clr, &mut |_| true)?
                } else {
                    let unit = s("unit").unwrap_or_default();
                    construct_io::motion_study(&mut self.engine, &self.doc, &param, num("from")?, num("to")?, &unit, steps, clr)?
                };
                self.scene = None;
                let mut o = String::new();
                for x in &st {
                    o += &if named.is_some() { format!("{}: ", x.value) } else { format!("{param} = {}: ", x.value) };
                    if !x.errors.is_empty() {
                        o += &format!("error {}\n", x.errors.join("; "));
                    } else if x.clashes.is_empty() {
                        o += "clear\n";
                    } else {
                        let v: Vec<String> = x.clashes.iter().map(|c| if c.volume > 0.0 { format!("{} x {} overlap {:.3} mm3", c.a, c.b, c.volume) } else { format!("{} x {} gap {:.3} mm", c.a, c.b, c.distance) }).collect();
                        o += &format!("{}\n", v.join("; "));
                    }
                }
                Ok(o)
            }
            "surface_analysis" => {
                let body: construct_model::BodyId = s("body").ok_or("give body, e.g. \"f2.0\"")?.parse().map_err(|e| format!("body: {e}"))?;
                let pull = a.get("pull").and_then(Value::as_array).map(|v| v.iter().filter_map(Value::as_f64).collect::<Vec<f64>>()).unwrap_or_else(|| vec![0.0, 0.0, 1.0]);
                if pull.len() != 3 {
                    return Err("pull is [x, y, z]".into());
                }
                self.scene();
                let scene = self.scene.take().unwrap();
                let r = (|| -> Result<String, String> {
                    let c = construct_io::curvature(&mut self.engine, &scene, body, 8)?;
                    let d = construct_io::draft_analysis(&scene, body, glam::DVec3::new(pull[0], pull[1], pull[2]))?;
                    let mut o = String::from("face, min curvature 1/mm, max curvature 1/mm, tightest radius mm, min draft deg, max draft deg\n");
                    for f in &c {
                        let dr = d.iter().find(|x| x.face == f.face);
                        o += &format!(
                            "{}, {:.5}, {:.5}, {}, {}, {}\n",
                            f.face,
                            f.min,
                            f.max,
                            if f.min_radius.is_finite() { format!("{:.3}", f.min_radius) } else { "flat".into() },
                            dr.map(|x| format!("{:.2}", x.min)).unwrap_or_default(),
                            dr.map(|x| format!("{:.2}", x.max)).unwrap_or_default()
                        );
                    }
                    o += &construct_io::analysis::report(&mut self.engine, &scene, body, glam::DVec3::new(pull[0], pull[1], pull[2]))?;
                    Ok(o)
                })();
                self.scene = Some(scene);
                r
            }
            "bom" => {
                self.scene();
                let rows = construct_io::bom(self.scene.as_ref().unwrap(), &self.doc);
                Ok(construct_io::bom_csv(&rows))
            }
            "list_faces" => {
                let scene = self.scene();
                let mut o = String::new();
                for b in &scene.bodies {
                    o += &format!("{}:\n", b.id);
                    for n in &b.face_names {
                        o += &format!("  {n}\n");
                    }
                }
                Ok(o)
            }
            "design_advice" => {
                let body: construct_model::BodyId = s("body").ok_or("give body, e.g. \"f2.0\"")?.parse().map_err(|e| format!("body: {e}"))?;
                let pull: glam::DVec3 = a.get("pull").map(|p| serde_json::from_value(p.clone())).transpose().map_err(|e| format!("pull is [x, y, z]: {e}"))?.unwrap_or(glam::DVec3::Z);
                self.scene();
                let scene = self.scene.take().unwrap();
                let r = construct_io::advice::report(&mut self.engine, &scene, &self.doc, body, pull);
                self.scene = Some(scene);
                r
            }
            "check_sheet" => {
                let face: construct_model::FaceRef = serde_json::from_value(a.get("face").cloned().unwrap_or_default()).map_err(|e| format!("face: {e}"))?;
                self.scene();
                let c = self.engine.check_sheet(&face)?;
                Ok(format!("thickness {:.6} mm\n{}\n", c.thickness, match c.flat {
                    Ok(n) => format!("can be laid flat: {n} bends"),
                    Err(e) => format!("cannot be laid flat: {e}"),
                }))
            }
            "measure" => {
                use construct_model::measure::{Pick, Size};
                let picks: Vec<Pick> = serde_json::from_value(a.get("picks").cloned().unwrap_or_default()).map_err(|e| format!("picks: {e}"))?;
                self.scene();
                let m = self.engine.measure(&picks)?;
                let mut o = String::new();
                for s in &m.sizes {
                    o += &match s {
                        Size::Corner(p) => format!("point {p}\n"),
                        Size::Edge(e) => format!("edge {:?}: length {:.6} mm, {} to {}{}\n", e.kind, e.length, e.start, e.end, e.circle.map(|(c, n, r)| format!(", radius {r:.6}, centre {c}, axis {n}")).unwrap_or_default()),
                        Size::Face(f) => format!("face {:?}: area {}{:.6} mm2, normal {}{}\n", f.kind, construct_geom::about(f.about), f.area, f.normal, f.axis.map(|(c, n, r)| format!(", radius {r:.6}, axis through {c} along {n}")).unwrap_or_default()),
                        Size::Body(b) => b.as_ref().map(|b| format!("body: volume {0}{1:.6} mm3, area {0}{2:.6} mm2\n", construct_geom::about(b.about), b.volume, b.area)).unwrap_or_default(),
                    };
                }
                if let Some((d, p, q)) = m.gap {
                    o += &format!("distance {d:.6} mm, from {p} to {q}\n");
                }
                for (n, v, u) in [("angle", m.angle, "deg"), ("between centres", m.centres, "mm"), ("between axes", m.axes, "mm")] {
                    if let Some(v) = v {
                        o += &format!("{n} {v:.6} {u}\n");
                    }
                }
                Ok(o)
            }
            "run_thermal" => {
                self.scene();
                let scene = self.scene.take().unwrap();
                let mut out = String::new();
                let mut err = None;
                if self.doc.thermal_studies.is_empty() {
                    err = Some("no thermal studies: add one with a set_thermal_studies command".to_string());
                }
                for st in &self.doc.thermal_studies {
                    match construct_io::thermal(&scene, &self.doc, st) {
                        Ok(r) => out += &format!("{}: {:.3} .. {:.3} °C over {} elements{}\n", st.name, r.min, r.max, r.elements.len(), if r.converged { "" } else { " (not converged)" }),
                        Err(e) => {
                            err = Some(format!("{}: {e}", st.name));
                            break;
                        }
                    }
                }
                self.scene = Some(scene);
                match err {
                    Some(e) => Err(e),
                    None => Ok(out),
                }
            }
            "run_generative" => {
                use construct_io::generative::{made_words, outcome_solid, work_out};
                let (one, solid) = (s("study"), a.get("solid").and_then(Value::as_bool).unwrap_or(false));
                let variants: Vec<_> = self.doc.joins.iter().filter(|j| one.as_ref().is_none_or(|n| *n == j.name)).flat_map(|j| j.variants()).collect();
                if variants.is_empty() {
                    return Err(match one {
                        Some(n) => format!("there is no study called {n}"),
                        None => "no studies that join places: add one with a set_joins command".into(),
                    });
                }
                if let Some(e) = variants.iter().find_map(|v| construct_io::generative::ready(v).err()) {
                    return Err(format!("{e}. Ask the user, nothing is chosen for them"));
                }
                self.scene();
                let scene = self.scene.take().unwrap();
                let stop = Default::default();
                let done: Vec<_> = variants.iter().filter_map(|v| work_out(&scene, &self.doc, v, 0, &stop, &mut |_| true)).collect();
                let mut out = String::new();
                for (i, o) in done.iter().enumerate() {
                    let what = format!("{}. {}: {}, {}, {}", i + 1, o.study, if o.material.is_empty() { "own material" } else { &o.material }, made_words(&o.wishes.made), o.wishes.member);
                    out += &match o.worst() {
                        _ if !o.failed.is_empty() => format!("{what}: no shape: {}\n", o.failed),
                        Some((s, m)) => format!("{what}, {}: {:.2} g, safety {s:.2}, moves {m:.4} mm, {}. {} {}\n", o.asked(), o.mass, o.result(), o.smooth.as_ref().map_or("", |s| s.judge.as_str()), o.process.join(" ")),
                        None if o.unloaded => format!("{what}, {}: {:.2} g, {}. {}\n", o.asked(), o.mass, o.result(), o.process.join(" ")),
                        None => format!("{what}: does not carry its loads\n"),
                    };
                }
                let mut all = self.doc.outcomes.clone();
                all.retain(|o| !done.iter().any(|n| (&n.study, &n.material, &n.wishes) == (&o.study, &o.material, &o.wishes)));
                all.extend(done.iter().cloned());
                let mut cmds = vec![Command::SetOutcomes { outcomes: all }];
                // of those that hold as surely as any the lightest
                let best = done.iter().enumerate().filter(|(_, o)| o.holds).min_by(|a, b| b.1.verdict().cmp(&a.1.verdict()).then(a.1.mass.total_cmp(&b.1.mass)));
                if solid {
                    match best {
                        None => out += "no solid was added: none of them holds\n",
                        Some((i, o)) => match outcome_solid(&scene, &self.doc, o, false, &stop, &|d| crate::engine().recompute(d)) {
                            Err(e) => out += &format!("no solid was added of number {}: {e}\n", i + 1),
                            Ok(p) => {
                                out += &format!("number {} added as a solid: {:.2} g{}\n", i + 1, p.form.mass, p.apart.map_or(String::new(), |w| format!(", not joined with its places: {w}")));
                                cmds.extend(p.steps);
                            }
                        },
                    }
                }
                self.scene = Some(scene);
                self.history.apply_all(&mut self.doc, "generative", &cmds).map_err(|e| format!("refused, nothing changed: {e}"))?;
                if cmds.len() > 1 {
                    self.scene = None;
                }
                Ok(out + "the outcomes are kept with the document\n")
            }
            "run_modes" => {
                let count = a.get("count").and_then(|v| v.as_u64()).unwrap_or(6).clamp(1, 30) as usize;
                self.scene();
                let scene = self.scene.take().unwrap();
                let r: Result<String, String> = (|| {
                    let st = self.doc.studies.first().ok_or("no studies: the first study's body, material, cell and fixed faces are used")?;
                    if st.elements != construct_model::StudyElements::Cubes {
                        return Ok(construct_io::swings(&scene, &self.doc, st, count)?.0.iter().enumerate().map(|(i, f)| format!("mode {}: {f:.3} Hz\n", i + 1)).collect());
                    }
                    let m = construct_io::modes(&scene, &self.doc, st, count)?;
                    Ok(m.frequencies.iter().enumerate().map(|(i, f)| format!("mode {}: {:.3} Hz\n", i + 1, f)).collect::<String>()
                        + if m.converged { "" } else { "(not converged)\n" })
                })();
                self.scene = Some(scene);
                r
            }
            "run_buckling" => {
                let count = a.get("count").and_then(|v| v.as_u64()).unwrap_or(3).clamp(1, 20) as usize;
                self.scene();
                let scene = self.scene.take().unwrap();
                let r: Result<String, String> = (|| {
                    let st = self.doc.studies.first().ok_or("no studies: the first study's body, material, cell, fixed faces and loads are used")?;
                    let b = construct_io::buckling(&scene, &self.doc, st, count)?;
                    Ok(b.factors.iter().enumerate().map(|(i, f)| format!("mode {}: load factor {:.4}\n", i + 1, f)).collect::<String>()
                        + if b.converged { "" } else { "(not converged)\n" })
                })();
                self.scene = Some(scene);
                r
            }
            "run_topology" => {
                let vf = a.get("volume_fraction").and_then(Value::as_f64).ok_or("give volume_fraction, e.g. 0.4")?;
                let iterations = a.get("iterations").and_then(Value::as_u64).unwrap_or(60).clamp(1, 300) as usize;
                let out = s("shape_stl");
                if let Some(o) = &out
                    && std::path::Path::new(o).exists()
                {
                    return Err(format!("{o} exists; give a new file name"));
                }
                self.scene();
                let scene = self.scene.take().unwrap();
                let r: Result<String, String> = (|| {
                    let st = self.doc.studies.first().ok_or("no studies: the first study's body, material, cell, fixed faces and loads are used")?;
                    let t = construct_fea::Topology { volume_fraction: vf, max_iterations: iterations, ..Default::default() };
                    let r = construct_io::topology(&scene, &self.doc, st, &t)?;
                    let mut o = format!(
                        "{} elements, {} iterations{}; compliance {:.4} -> {:.4} N mm; solid design {:.1}% of the volume, compliance {:.4} N mm\n",
                        r.elements.len(),
                        r.iterations,
                        if r.converged { "" } else { " (stopped at the limit)" },
                        r.compliance[0],
                        r.compliance.last().unwrap(),
                        r.solid_fraction * 100.0,
                        r.solid_compliance
                    );
                    if let Some(p) = &out {
                        std::fs::write(p, construct_mesh::write_stl_binary(&r.shape(0.5), "Construct topology")).map_err(|e| e.to_string())?;
                        o += &format!("shape written to {p}\n");
                    }
                    Ok(o)
                })();
                self.scene = Some(scene);
                r
            }
            "run_stress" => {
                let points: Vec<glam::DVec3> = match a.get("points") {
                    None | Some(Value::Null) => vec![],
                    Some(v) => serde_json::from_value::<Vec<[f64; 3]>>(v.clone()).map_err(|e| format!("points: {e}"))?.into_iter().map(glam::DVec3::from_array).collect(),
                };
                self.scene();
                let scene = self.scene.take().unwrap();
                let mut out = String::new();
                let mut err = None;
                if self.doc.studies.is_empty() {
                    err = Some("no studies: add one with apply_commands [{\"cmd\":\"set_studies\",\"studies\":[...]}]".to_string());
                }
                for st in &self.doc.studies {
                    match construct_io::stress_answer(&scene, &self.doc, st) {
                        Ok(r) => {
                            out += &format!(
                                "{}: {}, max displacement {:.6} mm, max von Mises {}, safety factor {:.2}{}\n",
                                st.name,
                                r.made_with(),
                                r.max_displacement,
                                r.highest(),
                                r.safety_factor,
                                if r.converged { "" } else { " (not converged)" }
                            );
                            r.plain().iter().for_each(|t| out += &format!("  {t}\n"));
                            r.rows().into_iter().for_each(|(a, b)| out += &format!("  {}: {b}\n", a.to_lowercase()));
                            r.notes.iter().for_each(|n| out += &format!("  note: {n}\n"));
                            let (s, d) = (&r.stress, &r.movement);
                            for p in &points {
                                let [x, y, z] = p.to_array();
                                out += &match (s.at(*p), d.at(*p)) {
                                    (Some(s), Some(d)) => format!("  at {x}, {y}, {z}: {s:.4} MPa, moves {d:.6} mm\n"),
                                    _ => format!("  at {x}, {y}, {z}: not on the part\n"),
                                };
                            }
                        }
                        Err(e) => {
                            err = Some(format!("{}: {e}", st.name));
                            break;
                        }
                    }
                }
                self.scene = Some(scene);
                match err {
                    Some(e) => Err(e),
                    None => Ok(out),
                }
            }
            other => Err(format!("unknown tool {other}")),
        }
    }

    fn scene_ref(&mut self) -> &Scene {
        self.scene()
    }

    fn summary_text(&mut self) -> String {
        self.scene();
        summary(&self.doc, self.scene.as_ref().unwrap())
    }
}

fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    json!({ "name": name, "description": description,
            "inputSchema": { "type": "object", "properties": props, "required": required } })
}

fn tools() -> Vec<Value> {
    let path = json!({ "type": "string", "description": "file path" });
    let ow = json!({ "type": "boolean", "description": "replace an existing file" });
    vec![
        tool("command_reference", "How to write Construct commands, with a complete example script.", json!({}), &[]),
        tool("new_document", "Start a new empty document (unsaved changes to the current one are dropped).", json!({ "name": { "type": "string" } }), &[]),
        tool("open_document", "Open a .construct file.", json!({ "path": path }), &["path"]),
        tool("save_document", "Save the document (to its own path, or a new one).", json!({ "path": path, "overwrite": ow }), &[]),
        tool("apply_commands", "Apply a list of commands atomically, recompute, and return the summary.", json!({ "commands": { "type": "array", "items": { "type": "object" } } }), &["commands"]),
        tool("run_script", "Run a script in the Rhai language on the design: loops, conditions, functions, questions about bodies, faces and edges. All it makes is one undo step; when it fails nothing changes and the error names the line. Numbers are in the unit of the design, text such as \"5 mm\" or a parameter works too. Words: param(name, expr), value(expr); block(x,y,z[,at]), cylinder(r,h[,at]), cone, ball, ring; sketch(\"XY\"|face[, offset]) with .line .rect .circle .arc .polygon .spline; extrude(sketch, d[, \"join\"|\"cut\"|\"common\", body]), revolve(sketch, \"Z\", angle[, how, body]); join(a,b), cut(a,b), common(a,b), fillet(edges, r), chamfer(edges, d), shell(body, open_faces, t), shift(body, [x,y,z]), turn(body, \"Z\", angle); faces(body), edges(body), bodies(), volume, area, centre, bounds, overlap; feature(kind, #{fields}) and command(#{cmd: ...}) for all else; print. No files, no network.", json!({ "script": { "type": "string" }, "inputs": { "type": "object", "description": "values for the script's `// input name = default : label` lines" } }), &["script"]),
        tool("undo", "Undo the last change.", json!({}), &[]),
        tool("redo", "Redo the last undone change.", json!({}), &[]),
        tool("get_summary", "Parameters, timeline with errors, and bodies with volume, mass and face names.", json!({}), &[]),
        tool("get_document_json", "The whole document as JSON.", json!({}), &[]),
        tool("export", "Export visible bodies by extension: .step .iges .stl .obj .3mf.", json!({ "path": path, "overwrite": ow }), &["path"]),
        tool("motion_study", "Drive a parameter from `from` to `to` in `steps` (unit e.g. deg or mm), checking every body pair for overlap (and gaps under `clearance`) at each step. Or give `study`: a motion study of the design (made with set_motions: joints with an angle or offset at some of its steps), gone through in `steps` parts. The document is not changed.", json!({ "study": { "type": "string" }, "param": { "type": "string" }, "from": { "type": "number" }, "to": { "type": "number" }, "steps": { "type": "integer" }, "unit": { "type": "string" }, "clearance": { "type": "number" } }), &[]),
        tool("surface_analysis", "Per-face curvature (principal curvatures, tightest radius) and draft angles against a pull direction for one body; its tightest inside radius and sharp inside edges (for round tools); and how much of each face can be reached straight in from the side the pull points to.", json!({ "body": { "type": "string" }, "pull": { "type": "array", "items": { "type": "number" } } }), &["body"]),
        tool("bom", "Bill of materials as CSV: identical visible solids counted together, with material and mass.", json!({}), &[]),
        tool("list_faces", "Face names of every body, for references in commands and studies.", json!({}), &[]),
        tool("design_advice", "What of one body will be hard to mould in plastic, face by face, for a mould opening along pull (default +Z) both ways: walls thinner or thicker than the design's plastic rule allows, large changes of thickness, undercuts, too little draft, narrow gaps. Set the rule with {\"cmd\": \"set_plastic_rule\", \"rule\": {name, thinnest, thickest, variation (0.6: 60 percent off the usual), draft, gap}} (expressions).", json!({ "body": { "type": "string" }, "pull": { "type": "array", "items": { "type": "number" } } }), &["body"]),
        tool("check_sheet", "How thick a body is behind one of its faces, and whether it can be laid flat from there as sheet metal (how many bends, or why not). Set the design's rule to that thickness with set_sheet_rule.", json!({ "face": { "type": "object", "description": "{\"body\": [1,0], \"name\": \"f1:+z\"}" } }), &["face"]),
        tool("measure", "Exact sizes of one or two picks and the distance, angle and centre distance between them. A pick is {\"Face\": FaceRef}, {\"Edge\": EdgeRef}, {\"Corner\": [EdgeRef, [x, y, z] near the end meant]} or {\"Body\": [feature, n]}; a FaceRef or EdgeRef is {\"body\": [1,0], \"name\": \"f1:+z\"} (an edge is named by its two faces, f1:+x&f1:+z).", json!({ "picks": { "type": "array", "items": { "type": "object" } } }), &["picks"]),
        tool(
            "run_thermal",
            "Run the document's steady-state thermal studies (set_thermal_studies: [{\"name\":\"t\",\"body\":[2,0],\"cell\":\"2 mm\",\"material\":\"\",\"loads\":[{\"Temperature\":{\"faces\":[FaceRef],\"celsius\":\"100\"}},{\"HeatFlow\":{\"faces\":[...],\"watts\":\"5\"}},{\"Convection\":{\"faces\":[...],\"coefficient\":\"10\",\"ambient\":\"20\"}}]}]). A stress study's \"thermal\": [\"t\", \"20\"] adds its thermal stress; \"delta_t\" a uniform rise.",
            json!({}),
            &[],
        ),
        tool("run_topology", "Topology optimisation of the first study's body: keeps volume_fraction of it where it stiffens the part most under the study's supports and loads; optionally writes the shape as STL (a new file).", json!({ "volume_fraction": { "type": "number" }, "iterations": { "type": "integer" }, "shape_stl": { "type": "string" } }), &["volume_fraction"]),
        tool("run_generative", "Make the lightest new part between the places of the document's join studies (add them with set_joins), for every material, way of making and thickness a study says to try. Its wishes have to say how it is `made`, or nothing is worked out; diameters and angles from the bed, as expressions: {\"Flat\": {\"from\": {\"axis\": 2, \"up\": true}, \"tool\": \"6 mm\"}} (CNC 2D), {\"Milled\": {\"from\": [..], \"tool\": ..}} (3 axis), {\"Turned\": {\"axis\": 0, \"tool\": ..}} (4 axis), {\"AnySide\": {\"tool\": ..}} (5 axis), {\"Printed\": {\"up\": {..}, \"lowest\": \"45 deg\", \"across\": \"\"}} (lowest angle from the bed without supports; across is the strength between the layers in %), {\"Sheet\": {\"axis\": 2, \"cut\": \"0.2 mm\"}}, {\"Mould\": {\"axis\": 2}} or \"Unrestricted\". Ask the user which, and for the numbers; do not choose for them. For a print also ask whether the bodies it joins are parts they have already, or are to be printed along with it as one: then `places_too` is true, and the new part holds them up. The answer says NEEDS SUPPORTS where something hangs: tell the user that beside the strength. If the user does not know what it has to carry, a study with `unloaded`: true, no cases and `fills` in its wishes gives four shapes to choose from, stiff every way; then tell the user that its strength is not known. With `weighs` (g) or `fills` (% of the full room) in its wishes and an empty `safety` it is the strongest part of no more than that. A case can have `rise` (K warmer than when it was joined; held places stand still) and `yields`, the yield stress in MPa at that temperature: without it that of room temperature is taken, which is too high when it is hot. Keeps the outcomes with the document. Takes from seconds to many minutes.", json!({ "study": { "type": "string", "description": "one study by name; without it all" }, "solid": { "type": "boolean", "description": "add the best one that holds to the timeline as a solid joined with its places" } }), &[]),
        tool("run_buckling", "Linear buckling load factors of the first study (its loads times the factor buckle the part), lowest first.", json!({ "count": { "type": "integer" } }), &[]),
        tool("run_modes", "Lowest natural frequencies (Hz) of the first study's body with its fixed faces.", json!({ "count": { "type": "integer" } }), &[]),
        tool(
            "run_stress",
            "Run the document's linear static stress studies, on elements that follow the surface, or on cubes where those cannot be used (\"elements\":\"Cubes\" or \"Surface\" in a study asks for one kind; \"beyond\":{\"large\":true,\"yields\":true,\"rise\":\"1000\",\"let_go\":true} counts large movement and yielding, and takes the load off again; \"event\":{\"what\":\"Sudden\"} puts the loads on at once, {\"what\":{\"Blow\":{\"lasts\":\"1\"}}} for so many ms, {\"what\":{\"Falls\":{\"height\":\"1 m\",\"down\":[\"0\",\"0\",\"-1\"]}}} drops the part on a hard floor, with \"look\" for how many ms to look; set them with a set_studies command: {\"cmd\":\"set_studies\",\"studies\":[{\"name\":\"s\",\"body\":[2,0],\"cell\":\"1 mm\",\"material\":\"Steel\",\"fixed\":[FaceRef],\"loads\":[{\"Force\":{\"faces\":[FaceRef],\"force\":[\"0\",\"0\",\"-100\"]}}]}]}). Other loads: Pressure {faces, pressure}, Gravity {acceleration: [m/s2 x, y, z]} (the part's own weight), Remote {faces, force, at: [x, y, z]} (a force at a point off the part). sliding: [{faces, hold: [x, y, z] booleans}] holds faces in some directions only. Units mm, N, MPa. points reads the stress and movement at places on the part.",
            json!({ "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } }, "description": "optional places [x, y, z] in mm to read the result at" } }),
            &[],
        ),
    ]
}

/// A compact text summary of the document and its recomputed state.
pub fn summary(doc: &Document, scene: &Scene) -> String {
    let mut o = format!("{}: {} features, units {}, {} error(s)\n", doc.meta.name, doc.features.len(), doc.units.symbol(), scene.errors());
    for p in &doc.params.params {
        let v = match scene.params.values.get(&p.name) {
            Some(Ok(q)) => q.display(doc.units),
            Some(Err(e)) => format!("ERROR {e}"),
            None => "?".into(),
        };
        o += &format!("param {} = {} -> {v}\n", p.name, p.expr);
    }
    for f in &doc.features {
        let st = scene.status.get(&f.id);
        let mark = match st {
            Some(s) if !s.ok() => format!("ERROR {}", s.errors.join("; ")),
            Some(s) if !s.warnings.is_empty() => format!("warning {}", s.warnings.join("; ")),
            Some(s) if !s.notes.is_empty() => format!("ok ({})", s.notes.join("; ")),
            Some(_) => "ok".into(),
            None => "inactive".into(),
        };
        o += &format!("feature {} {:?} ({}): {mark}\n", f.id, f.name, f.kind.type_name());
    }
    for b in &scene.bodies {
        match &b.kind {
            SceneBodyKind::Solid { mass: Some(m), .. } => {
                let mat = doc.body_materials.get(&b.id).and_then(|n| doc.material(n));
                let about = construct_geom::about(m.about);
                o += &format!(
                    "body {} {:?}: volume {about}{:.4} mm3, area {about}{:.4} mm2, centroid {about}({:.3}, {:.3}, {:.3}), box ({:.3}, {:.3}, {:.3})-({:.3}, {:.3}, {:.3}){}\n",
                    b.id, b.name, m.volume, m.area, m.centroid.x, m.centroid.y, m.centroid.z,
                    m.bbox_min.x, m.bbox_min.y, m.bbox_min.z, m.bbox_max.x, m.bbox_max.y, m.bbox_max.z,
                    mat.map(|mt| format!(", {} {about}{:.3} g", mt.name, construct_model::material::mass_g(m.volume, mt.density))).unwrap_or_default()
                );
                o += &format!("  faces: {}\n", b.face_names.join(" "));
            }
            _ => o += &format!("body {} {:?}: mesh\n", b.id, b.name),
        }
        if !b.problems.is_empty() {
            o += &format!("  problems: {}\n", b.problems.join("; "));
        }
    }
    o
}

/// Serves on stdin/stdout until stdin closes. Logs go to stderr only.
pub fn serve(engine: Engine) -> std::io::Result<()> {
    serve_on(engine, std::io::stdin().lock(), std::io::stdout().lock())
}

fn serve_on(engine: Engine, input: impl BufRead, mut out: impl Write) -> std::io::Result<()> {
    let mut server = Server::new(engine);
    for line in input.split(b'\n') {
        // text in another encoding is a bad message, not the end of them
        let line = line?;
        let line = String::from_utf8_lossy(&line);
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let r: Vec<Value> = batch.iter().filter_map(|m| server.handle(m)).collect();
                (!r.is_empty()).then(|| Value::Array(r))
            }
            Ok(m) => server.handle(&m),
            Err(e) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("parse error: {e}") } })),
        };
        if let Some(r) = reply {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(s: &mut Server, id: i64, name: &str, args: Value) -> Value {
        s.handle(&json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap()
    }
    fn text(r: &Value) -> &str {
        r["result"]["content"][0]["text"].as_str().unwrap()
    }

    use crate::brittle;

    fn round(kind: &str, sizes: Value) -> Value {
        json!({ "commands": [{ "cmd": "add_feature", "kind": { "Primitive": { "kind": { kind: sizes }, "plane": { "Origin": "XY" }, "origin": ["0", "0", "0"], "op": "NewBody", "targets": [] } } }] })
    }

    /// The server outlives a kernel that panics, in a feature and outside of one.
    #[test]
    fn a_kernel_that_breaks_down_does_not_end_the_server() {
        let mut s = Server::new(brittle::engine());
        let r = call(&mut s, 1, "apply_commands", round("Box", json!({ "x": "2", "y": "2", "z": "2" })));
        assert!(text(&r).contains("0 error(s)"), "{}", text(&r));
        // the feature fails, and what is good is still there
        let r = call(&mut s, 2, "apply_commands", round("Sphere", json!({ "radius": "13" })));
        assert_eq!(r["result"]["isError"], false);
        assert!(text(&r).contains("1 error(s)") && text(&r).contains("broke down on this feature: a sphere of 13") && text(&r).contains("volume"), "{}", text(&r));
        assert!(text(&call(&mut s, 3, "undo", json!({}))).contains("undo"));
        // outside the features there is no more to say than that
        let r = call(&mut s, 4, "apply_commands", round("Cylinder", json!({ "radius": "13", "height": "1" })));
        assert_eq!(r["result"]["isError"], true);
        assert!(text(&r).contains("the server goes on"), "{}", text(&r));
        assert_eq!(call(&mut s, 5, "undo", json!({}))["result"]["isError"], false);
        let r = call(&mut s, 6, "get_summary", json!({}));
        assert!(text(&r).contains("0 error(s)"), "{}", text(&r));
    }

    #[test]
    fn a_line_that_is_not_text_does_not_end_the_server() {
        let mut out = Vec::new();
        let input = b"{\"caf\xe9\n\xff\xfe\n\r\n{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\r\n";
        serve_on(crate::engine(), &input[..], &mut out).unwrap();
        let said: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(said.iter().map(|r| r["error"]["code"].as_i64()).collect::<Vec<_>>(), [Some(-32700), Some(-32700), None]);
        assert_eq!(said[2]["id"], 7);
    }

    #[test]
    fn a_panic_in_a_command_is_an_error() {
        assert_eq!(crate::guarded(|| Ok(5)), Ok(5));
        assert_eq!(crate::guarded::<()>(|| Err("no file".into())), Err("no file".into()));
        assert_eq!(crate::guarded::<()>(|| panic!("a test")), Err(crate::BROKE_DOWN.into()));
    }

    /// Two plates pulled apart get a part between them, which is added as one solid and undone again.
    #[test]
    fn a_part_is_made_between_places() {
        let mut s = Server::new(crate::engine());
        assert_eq!(call(&mut s, 1, "run_generative", json!({}))["result"]["isError"], true);
        let plate = |x: &str| json!({ "cmd": "add_feature", "kind": { "Primitive": { "kind": { "Box": { "x": "5", "y": "20", "z": "20" } }, "plane": { "Origin": "XY" }, "origin": [x, "0", "0"], "op": "NewBody", "targets": [] } } });
        let study_made = |force: &str, made: Value| json!({ "cmd": "set_joins", "joins": [{ "name": "Tie", "places": [{ "name": "a", "spot": { "Body": [1, 0] } }, { "name": "b", "spot": { "Body": [2, 0] } }],
            "cases": [{ "name": "pull", "acts": [{ "place": 0, "hold": [true, true, true] }, { "place": 1, "force": [force, "0", "0"] }] }], "room": { "Round": "5" }, "cell": "5", "wishes": { "member": "8 mm", "steps": 15, "made": made } }] });
        let study = |force: &str| study_made(force, json!({ "Milled": { "from": [{ "axis": 2, "up": true }, { "axis": 2, "up": false }], "tool": "6 mm" } }));
        // how it is made is asked for, and nothing is chosen in the place of the user
        call(&mut s, 2, "apply_commands", json!({ "commands": [plate("0"), plate("45"), study_made("2000", json!("Unset"))] }));
        let r = call(&mut s, 2, "run_generative", json!({}));
        assert!(r["result"]["isError"] == true && text(&r).contains("choose how it will be made") && s.doc.outcomes.is_empty(), "{}", text(&r));
        let r = call(&mut s, 2, "apply_commands", json!({ "commands": [study("2000")] }));
        assert_eq!(r["result"]["isError"], false, "{}", text(&r));
        assert!(text(&call(&mut s, 3, "run_generative", json!({ "study": "Tea" }))).contains("no study called Tea"));
        let r = call(&mut s, 4, "run_generative", json!({ "solid": true }));
        assert!(text(&r).contains("1. Tie: ") && text(&r).contains("CNC 3 axis from +z -z, tool 6 mm across") && text(&r).contains("a tool 6 mm across") && text(&r).contains("added as a solid") && !text(&r).contains("not joined"), "{}", text(&r));
        assert_eq!((s.doc.outcomes.len(), s.doc.features.len()), (1, 4));
        assert!(text(&call(&mut s, 5, "get_summary", json!({}))).contains("0 error(s)"));
        call(&mut s, 6, "undo", json!({}));
        assert_eq!((s.doc.outcomes.len(), s.doc.features.len()), (0, 2));
        // what nothing can carry says so, and adds nothing
        call(&mut s, 7, "apply_commands", json!({ "commands": [study("1e8")] }));
        let r = call(&mut s, 8, "run_generative", json!({ "solid": true }));
        assert!(text(&r).contains("limits not met") && text(&r).contains("no solid was added"), "{}", text(&r));
        assert_eq!((s.doc.outcomes.len(), s.doc.features.len()), (1, 2));
    }

    /// A 10 x 10 bar pulled by 1000 N reads 10 MPa in the middle, and nothing off the part.
    #[test]
    fn stress_is_read_at_points() {
        let mut s = Server::new(crate::engine());
        let face = |n: &str| json!({ "body": [1, 0], "name": format!("f1:{n}") });
        let cmds = json!([
            { "cmd": "add_feature", "name": "Bar", "kind": { "Primitive": { "kind": { "Box": { "x": "100", "y": "10", "z": "10" } }, "plane": { "Origin": "XY" }, "origin": ["0", "0", "0"], "op": "NewBody", "targets": [] } } },
            { "cmd": "set_studies", "studies": [{ "name": "pull", "body": [1, 0], "cell": "2 mm", "material": "Steel", "fixed": [face("-x")], "loads": [{ "Force": { "faces": [face("+x")], "force": ["1000", "0", "0"] } }] }] }
        ]);
        let r = call(&mut s, 1, "apply_commands", json!({ "commands": cmds }));
        assert_eq!(r["result"]["isError"], false, "{}", text(&r));
        let r = call(&mut s, 2, "run_stress", json!({ "points": [[50, 5, 10], [50, 5, 90]] }));
        assert_eq!(r["result"]["isError"], false, "{}", text(&r));
        let t = text(&r);
        let line = t.lines().find(|l| l.contains("at 50, 5, 10:")).unwrap_or_else(|| panic!("{t}"));
        let mpa: f64 = line.split(": ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        assert!((mpa - 10.0).abs() < 0.05, "{line}");
        assert!(t.contains("at 50, 5, 90: not on the part"), "{t}");
        assert_eq!(call(&mut s, 3, "run_stress", json!({ "points": "middle" }))["result"]["isError"], true);
        let r = call(&mut s, 4, "measure", json!({ "picks": [{ "Face": face("-x") }, { "Face": face("+x") }] }));
        assert!(text(&r).contains("distance 100.000000 mm") && text(&r).contains("area 100.000000 mm2"), "{}", text(&r));
        let edge = json!({ "body": [1, 0], "name": "f1:+x&f1:+z" });
        let r = call(&mut s, 5, "measure", json!({ "picks": [{ "Edge": edge }] }));
        assert!(text(&r).contains("length 10.000000 mm"), "{}", text(&r));
        assert_eq!(call(&mut s, 6, "measure", json!({ "picks": [] }))["result"]["isError"], true);
        let r = call(&mut s, 7, "check_sheet", json!({ "face": face("+z") }));
        assert!(text(&r).contains("thickness 10.000000 mm"), "{}", text(&r));
        assert_eq!(call(&mut s, 8, "check_sheet", json!({ "face": face("nothing") }))["result"]["isError"], true);
        // 10 thick is too thick for ABS, and its sides have no draft
        let r = call(&mut s, 9, "design_advice", json!({ "body": "f1.0" }));
        assert!(text(&r).contains("usual thickness 10.000 mm") && text(&r).contains("Too thick: f1:+z, 10.000 mm") && text(&r).contains("Too little draft: f1:+x, 0.000 deg"), "{}", text(&r));
    }

    #[test]
    fn an_agent_builds_checks_saves_and_exports() {
        let mut s = Server::new(crate::engine());
        let init = s.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": PROTOCOL } })).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "construct");
        assert!(s.handle(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
        let list = s.handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
        assert!(list["result"]["tools"].as_array().unwrap().len() >= 10);
        // the reference example runs as is
        let cmds: Value = serde_json::from_str(EXAMPLE).unwrap();
        let r = call(&mut s, 3, "apply_commands", json!({ "commands": cmds }));
        assert_eq!(r["result"]["isError"], false, "{}", text(&r));
        assert!(text(&r).contains("0 error(s)") && text(&r).contains("volume"), "{}", text(&r));
        // a bad command is refused and changes nothing
        let before = text(&call(&mut s, 4, "get_summary", json!({}))).to_string();
        let r = call(&mut s, 5, "apply_commands", json!({ "commands": [{ "cmd": "no_such_command" }] }));
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(text(&call(&mut s, 6, "get_summary", json!({}))), before);
        // save, never clobber, export
        let dir = std::env::temp_dir().join(format!("construct-mcp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let doc = dir.join("agent.construct");
        let _ = std::fs::remove_file(&doc);
        assert_eq!(call(&mut s, 7, "save_document", json!({ "path": doc })) ["result"]["isError"], false);
        let step = dir.join("agent.step");
        std::fs::write(&step, "keep me").unwrap();
        let r = call(&mut s, 8, "export", json!({ "path": step }));
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(std::fs::read_to_string(&step).unwrap(), "keep me");
        let r = call(&mut s, 9, "export", json!({ "path": step, "overwrite": true }));
        assert_eq!(r["result"]["isError"], false, "{}", text(&r));
        assert!(std::fs::read_to_string(&step).unwrap().starts_with("ISO-10303-21;"));
        // reopen and undo
        let r = call(&mut s, 10, "open_document", json!({ "path": doc }));
        assert!(text(&r).contains("0 error(s)"));
        let unknown = s.handle(&json!({ "jsonrpc": "2.0", "id": 11, "method": "bogus" })).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_script_is_one_step_or_none() {
        let mut s = Server::new(crate::engine());
        let r = call(&mut s, 1, "run_script", json!({ "script": "// input a = 2 mm : Side\nlet b = block(a, a, a);\nfor i in 1..3 { b = join(b, block(a, a, a, [0, 0, 2 * i])); }\nprint(volume(b));", "inputs": { "a": "3 mm" } }));
        assert!(text(&r).starts_with("63.0") && text(&r).contains("0 error(s)"), "{}", text(&r));
        let r = call(&mut s, 2, "run_script", json!({ "script": "print(\"here\");\nblock(1, 1, 1);\nthrow \"no\";" }));
        assert!(r["result"]["isError"] == true && text(&r).contains("here\nline 3: no"), "{}", text(&r));
        assert_eq!(s.doc.features.len(), 5);
        call(&mut s, 3, "undo", json!({}));
        assert!(s.doc.features.is_empty());
        let r = call(&mut s, 4, "run_script", json!({ "script": "block(1, 1, 1);", "inputs": { "b": "1" } }));
        assert!(text(&r).contains("no input b"), "{}", text(&r));
    }
}
