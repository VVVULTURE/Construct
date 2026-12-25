//! `construct` — the headless command line.

use construct_io::ExportFormat;
use construct_model::Document;
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_slice::ownpost::{Named, OwnPost};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod join;
mod lightest;
mod animate;
mod mcp;
#[cfg(test)]
#[path = "../../construct-model/tests/brittle/mod.rs"]
mod brittle;

const USAGE: &str = "\
construct — headless Construct

USAGE:
  construct new <file.construct> [--name NAME]
  construct info <file.construct> [--faces]
  construct versions <file.construct> [--name N NAME] [--clear]   list the versions kept, name one, or keep only the newest
  construct versions <file.construct> --release REV [--version N] [--what TEXT] [--by NAME] | --take-back   release a version (the last, unless told), or undo the last release
  construct restore <file.construct> <N> <out.construct>   write version N to a new file
  construct check <file.construct> [--overhang DEG]   exit 1 if any feature fails
  construct set <file.construct> NAME=EXPR...          set parameters, recompute, save
  construct run <file.construct> <script.json|script.rhai> [-o OUT] [--input NAME=VALUE]... [--large]   apply a JSON command list or add-in, or run a script (see docs/USER_GUIDE.md)
  construct ... --scripts   with any command: lets the scripts of custom features in the design run (look at them first)
  construct import <file.construct> <part.step|iges|stl|obj|3mf>
  construct export <file.construct> <out.stl|obj|3mf|step|iges> [--ascii] [--chord MM]
  construct drawing <file.construct> <out.svg|dxf|pdf> [--sheet A4|A3|A2|A1|letter|tabloid] [--portrait]
                    [--scale 1:2] [--first-angle] [--no-hidden] [--no-centres] [--bolt-circles] [--no-dims] [--parts] [--explode F] [--named NAME]... [--annotations FILE.json] [--logo FILE.png] [--row NAME=TEXT]... [--force]
  construct drawing <file.construct> <out.svg|dxf|pdf> --saved [NAME] [--force]   a drawing saved in the design (the first, or by name)
  construct send <print.gcode> --to HOST[:PORT] [--kind octoprint|klipper|prusalink] [--start] [--force]
      sends a sliced program to a printer on your network; its API key, if it wants one, comes from the
      environment variable CONSTRUCT_PRINTER_KEY; --start prints it right away
  construct slice <file.construct> <out.gcode> [--layer MM] [--width MM] [--perimeters N] [--infill PCT]
                  [--pattern lines|grid|gyroid] [--brim MM] [--skirt LINES]
                  [--supports [--support-trees] [--support-spacing MM] [--support-interface LAYERS] [--support-interface-spacing MM]
                  [--support-gap LAYERS]] [--no-support-in X,Y,Z,X,Y,Z]... [--support-in X,Y,Z,X,Y,Z]...
                  [--nozzle C] [--bed-temp C] [--bed WxH] [--orient auto]
                  [--arrange [--copies N] [--gap MM]] [--force]   --arrange lays the bodies out on the bed
  construct mill <file.construct> <out.nc> [--tool MM] [--flute MM] [--stepover PCT] [--stepdown MM]
                  [--allowance MM] [--no-finish] [--drill MAX_DIA] [--rpm N] [--feed MM_MIN] [--force]
                  [--tool-name NAME [--material MAT --max-rpm N]] [--post generic|grbl|linuxcnc|fanuc]
                  [--sheet OUT.html]   a setup sheet: stock, zero, cutter, steps and times, with a plan
  construct mill <file.construct> <out.nc> --setup NAME [--post generic|grbl|linuxcnc|fanuc | --post-file MINE.json]
                  [--sheet OUT.html] [--force]   a milling setup kept in the design, all its steps;
                  for grbl, which changes no cutters, a file for each: out-1.nc, out-2.nc
  construct cut <file.construct> <out.nc> [--kerf MM] [--feed MM_MIN] [--power S] [--z MM] [--force]
  construct interference <file.construct> [--clearance MM]
  construct import-sketch <in.construct> <drawing.dxf|svg> <out.construct> [--force]
  construct stress <file.construct> [--body f2.0 --fixed FACE[,FACE] --force FACE[,FACE]=FX,FY,FZ
                  --pressure FACE[,FACE]=MPA --cell MM --material NAME [--elements auto|cubes|surface]
                  --slide FACE[,FACE]=xy (held along x and y, free along z) --gravity 0,0,-9.81 (m/s2)
                  --remote FACE[,FACE]=FX,FY,FZ@X,Y,Z (a force at a point off the part)] [--modes N] [--buckling N]   (no flags: runs the saved studies;
                  --modes lists the N lowest natural frequencies with the study's supports instead (none: the part hangs free);
                  --buckling lists the N lowest buckling load factors for the study's loads;
                  --large counts the part's change of shape while it moves; --yields [MPA] lets the material yield, its yield stress
                  rising by MPA for a plastic strain of 1; --let-go with either takes the load off again;
                  --sudden puts the loads on at once; --blow MS lets them come and go within MS thousandths of a second;
                  --fall HEIGHT drops the part along -z on a hard floor, held by nothing; --look MS says how long to look;
                  --calculix FILE.inp [--overwrite] writes the study as an input file of CalculiX instead;
                  --optimize VF [--iterations N] [--shape out.stl --overwrite] keeps VF of the volume where it stiffens the part most;
                  with --member MM no member gets thinner than that, all studies of the document count as load cases, and
                  [--worst] [--solid BODY,..] [--empty BODY,..] [--threads N] can be given; under supports and loads it keeps
                  a solid skin half a member deep, which costs some stiffness but makes the design the same at any cell size)
                  --lightest S --member MM  finds the least material that keeps the safety factor S in every study, and checks the
                  finished shape; [--still FACE[,FACE]=MM] (moves no more than that) [--above HZ] (its lowest natural
                  frequency) [--mirror yz] (both sides alike) [--plate z]
                  (one outline through the plate) [--print +z=45] (nothing
                  leans more than 45 degrees from the way up without something beneath) [--mill +z,-z=3] (straight tools of 3 mm
                  radius from these sides reach every pocket) [--thickest MM] [--iterations N] [--solid ..] [--empty ..] [--threads N] [--shape out.stl]
  construct generative <file.construct> [--study NAME] [--check] [--iterations N] [--threads N] [--shape out.stl [--cells]] [--solid out.construct [--keep-places]] [--overwrite]   the lightest part
                  between the places of the design's join studies, from nothing (--check only says whether all is there; `construct join` is the same);
                  --all [--csv out.csv] [--keep out.construct] works out every combination a study says to try and compares them
  construct compare <file.construct> <scan.stl|obj|3mf> [--body NAME] [--lay anywhere|near|no] [--tolerance MM]
                  [--far MM] [--laid OUT.stl [--overwrite]]   how far a scanned part is off its model
  construct thermal <file.construct> [--body f2.0 --temp FACE[,FACE]=C --flow FACE[,FACE]=W
                  --convect FACE[,FACE]=H,AMBIENT --cell MM --material NAME]   (no flags: saved thermal studies)
  construct nest <file.construct> <out.nc> [--sheet WxH --spacing MM --kerf MM --qty N --svg out.svg --no-rotate --sheets N --force]
                  (lays each part flat and nests the copies on a sheet for laser/router cutting; --sheets N
                  goes on over up to N sheets, writing out.nc, out-2.nc, ...)
  construct features <file.construct> [--body N] [-o OUT] [--force]   (finds holes, chamfers and rounded edges in bodies, and makes features of them)
  construct bake <file.construct> (-o OUT | --in-place) [--force]   (replace the features before the marker with their bodies, which keep their names)
  construct render <file.construct> <out.png | --turntable N FOLDER> [--view iso|front|top|... | --named NAME] [--size WxH]
  construct render <file.construct> <folder> --all-named   a picture of every named view, as NAME.png
                   [--quality draft|normal|excellent | --samples N] [--cpu]
                   [--environment Studio|\"Sharp highlights\"|Overcast|\"Warm light\"|\"Cool light\"|\"Dark sky\"]
                   [--exposure X] [--ground-reflection 0..1] [--background R,G,B] [--no-ground]
                   [--light DIRECTION,HEIGHT,DISTANCE,SIZE,BRIGHTNESS[,RRGGBB]]... (up to 4; degrees, then parts of the model's diagonal)
                   [--dof AMOUNT (lens radius / focus distance, e.g. 0.02)] [--gif (turntable.gif too)] [--annotations (those on the model; of a named view, those it shows)] [--force]
                   (path-traced on the GPU, or the CPU with --cpu or when there is no GPU; a turntable
                   writes frame_000.png .. into FOLDER)
  construct animate <file.construct> <out.mp4 | out.webm | out.gif | FOLDER> [--storyboard NAME] [--fps 30] [--size 1280x720] [--annotations]
                   [--quality draft|normal|excellent | --samples N] [--cpu]   (.mp4 and .webm are made by ffmpeg, if it is installed)
  construct animate <file.construct> --list
  construct surface <file.construct> <body> [--pull X,Y,Z] [--min-draft DEG]   (curvature and draft per face, inside radii, reach)
  construct advice <file.construct> <body> [--pull X,Y,Z]   (hard to mould in plastic, by the design's plastic rule: walls, undercuts, draft, gaps)
  construct motion <file.construct> <param> <from> <to> [--steps N] [--unit deg|mm] [--clearance MM]
                  (drives a parameter through a range and checks for collisions at each step)
  construct motion <file.construct> --study NAME [--every N] [--clearance MM]
                  (the same along a motion study of the design, at every N-th step; 5 without --every)
  construct resin <file.construct> <out.sl1> [--res WxH] [--pixel MM] [--layer MM] [--exposure S] [--aa N] [--orient auto]
                  (resin printer layer images, SL1-style zip)
  construct turn <file.construct> <out.nc> [--axis x|y|z] [--stock D] [--doc MM] [--allowance MM] [--plunge DEG] [--nose RADIUS]
                  (lathe roughing and finishing of the part's turned profile)
  construct finish <file.construct> <out.nc> [--cutter ball|flat] [--tool D] [--stepover MM] [--along-y] [--margin MM]
                  (3D parallel finishing by drop-cutter)
  construct bom <file.construct> [--csv out.csv [--force]]   (identical bodies counted together)
  construct derive <host.construct> <source.construct> [--bodies NAME,NAME] [--params NAME,NAME|all] [--at X,Y,Z]   (embed another design's bodies and parameters)
  construct insert <host.construct> <part.construct> [--in COMPONENT] [--at X,Y,Z]   (another design as a component, linked to its file)
  construct derive <host.construct> --update   (refresh embedded copies and their parameters from their source files)
  construct config <file.construct> [--capture NAME] [--apply NAME] [--remove NAME]   (named sets of parameters, suppression, materials and appearances)
  construct property <file.construct> BODY|COMPONENT [NAME=VALUE...] [--remove NAME] [--unlisted]   (told in the parts list unless --unlisted)
  construct part <file.construct> [NAME [QTY] [PROPERTY=VALUE...] [--material M] [--mass G] | --remove NAME]   (parts that are not modelled, for the parts list)
  construct component <file.construct> [NAME BODY... [--part-number PN] [--in COMPONENT] | --remove NAME | --place NAME [X Y Z] | --origin NAME [X Y Z] | --ground NAME | --unground NAME | --list]   (bodies that move together and count as one part)
  construct bench [N]                                  timed recompute benchmarks
  construct mcp                                        Model Context Protocol server on stdio (for AI agents)
  construct --version
";

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| {
        Box::new(construct_kernel_ogeom::OgeomSession::new())
    }));
    construct_io::wire_engine(&mut e);
    e
}

/// Runs what was asked for so that a panic in it is an error like any other (what it was is on
/// stderr by then).
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(BROKE_DOWN.into()))
}

const BROKE_DOWN: &str = "the geometry kernel broke down on this design";

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("error: {msg}");
    ExitCode::from(2)
}

fn opt(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

/// The options of the commands that write programs for a machine: those with a value, and those without.
const MACHINE: [(&str, &[&str], &[&str]); 6] = [
    ("mill", &["--tool", "--flute", "--stepover", "--stepdown", "--allowance", "--drill", "--rpm", "--feed", "--tool-name", "--material", "--max-rpm", "--post", "--post-file", "--sheet", "--setup"], &["--no-finish", "--no-sim", "--force"]),
    ("cut", &["--kerf", "--feed", "--power", "--z"], &["--force"]),
    ("compare", &["--body", "--lay", "--tolerance", "--far", "--laid"], &["--overwrite"]),
    ("nest", &["--sheet", "--spacing", "--kerf", "--feed", "--qty", "--svg", "--sheets"], &["--no-rotate", "--force"]),
    ("turn", &["--axis", "--stock", "--doc", "--allowance", "--plunge", "--nose", "--rpm"], &["--force"]),
    ("finish", &["--cutter", "--tool", "--stepover", "--step", "--margin", "--floor", "--tolerance", "--rpm", "--feed"], &["--along-y", "--force"]),
];

/// Refuses what such a command does not know. A mistyped option would be left out without a word, and the machine
/// would run with a speed or a depth nobody asked for.
fn only_known(args: &[String]) -> Result<(), String> {
    let Some((name, values, flags)) = args.first().and_then(|a| MACHINE.iter().find(|m| m.0 == a)) else { return Ok(()) };
    let mut seen: Vec<&str> = Vec::new();
    let mut rest = args[1..].iter().enumerate();
    while let Some((n, a)) = rest.next() {
        let a = a.as_str();
        if n < 2 && !a.starts_with("--") {
            continue;
        }
        if n < 2 {
            return Err(format!("construct {name} needs the design and the file to write first, before {a}"));
        }
        if !values.contains(&a) && !flags.contains(&a) {
            return Err(format!("construct {name} does not know {a}; it takes {}", values.iter().chain(*flags).copied().collect::<Vec<_>>().join(", ")));
        }
        if seen.contains(&a) {
            return Err(format!("{a} is given twice"));
        }
        seen.push(a);
        if values.contains(&a) && rest.next().is_none_or(|(_, v)| v.starts_with("--")) {
            return Err(format!("{a} needs a value after it"));
        }
    }
    Ok(())
}

fn report(doc: &Document, scene: &Scene) {
    println!(
        "{}  ({} features, units {}, kernel ogeom)",
        doc.meta.name,
        doc.features.len(),
        doc.units.symbol()
    );
    if !doc.params.params.is_empty() {
        println!("parameters:");
        for p in &doc.params.params {
            let v = match scene.params.values.get(&p.name) {
                Some(Ok(q)) => q.display(doc.units),
                Some(Err(e)) => format!("ERROR {e}"),
                None => "?".into(),
            };
            println!("  {:<16} = {:<20} -> {v}", p.name, p.expr);
        }
    }
    println!("timeline:");
    for (i, f) in doc.features.iter().enumerate() {
        let st = scene.status.get(&f.id);
        let mark = match st {
            None => {
                if doc.rollback.is_some_and(|r| i >= r) {
                    "rolled back"
                } else {
                    "-"
                }
            }
            Some(s) if !s.ok() => "ERROR",
            Some(s) if !s.warnings.is_empty() => "warning",
            Some(_) => {
                if scene.ruled.out.contains_key(&f.id) {
                    "left out"
                } else if f.suppressed {
                    "suppressed"
                } else {
                    "ok"
                }
            }
        };
        println!(
            "  {:>3} {:<6} {:<16} {:<12} {mark}",
            i + 1,
            f.id.to_string(),
            f.name,
            f.kind.type_name()
        );
        if let Some(s) = st {
            for e in &s.errors {
                println!("        error: {e}");
            }
            for w in &s.warnings {
                println!("        warning: {w}");
            }
            for d in &s.details {
                println!("        in the kernel's words: {d}");
            }
            for n in &s.notes {
                println!("        {n}");
            }
        }
    }
    for why in scene.ruled.told() {
        println!("  against a rule: {why}");
    }
    println!("bodies:");
    for b in &scene.bodies {
        match &b.kind {
            SceneBodyKind::Solid { mass: Some(m), .. } => println!(
                "  {:<8} {:<12} volume {:.6} mm3  area {:.6} mm2  bbox [{:.3} {:.3} {:.3}]..[{:.3} {:.3} {:.3}]{}",
                b.id.to_string(),
                b.name,
                m.volume,
                m.area,
                m.bbox_min.x,
                m.bbox_min.y,
                m.bbox_min.z,
                m.bbox_max.x,
                m.bbox_max.y,
                m.bbox_max.z,
                if b.problems.is_empty() {
                    String::new()
                } else {
                    format!("  INVALID: {}", b.problems.len())
                }
            ),
            SceneBodyKind::Solid { mass: None, .. } => println!(
                "  {:<8} {:<12} (mass properties unavailable)",
                b.id.to_string(),
                b.name
            ),
            SceneBodyKind::Sheet { area, .. } => println!("  {:<8} {:<12} surface, area {:.6} mm2", b.id.to_string(), b.name, area),
            SceneBodyKind::Mesh => println!(
                "  {:<8} {:<12} mesh, {} triangles",
                b.id.to_string(),
                b.name,
                b.mesh.triangle_count()
            ),
        }
    }
    println!(
        "recompute: {:.1} ms ({} computed, {} reused)",
        scene.stats.millis, scene.stats.computed, scene.stats.reused
    );
}

fn load(p: &str) -> Result<Document, String> {
    let doc = construct_io::load(Path::new(p)).map_err(|e| format!("{p}: {e}"))?;
    if let Some(n) = doc.unknown_note() {
        eprintln!("note: {n}");
    }
    Ok(doc)
}

fn save(doc: &Document, p: &str) -> Result<(), String> {
    construct_io::save(doc, Path::new(p))
        .map(|_| ())
        .map_err(|e| format!("{p}: {e}"))
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--scripts") {
        args.remove(i);
        construct_script::allow_all();
    }
    let Some(cmd) = args.first().map(|s| s.as_str()) else {
        print!("{USAGE}");
        return ExitCode::from(2);
    };
    let r = only_known(&args).and_then(|()| guarded(|| match cmd {
        "--version" | "-V" => {
            println!(
                "construct {} (kernel ogeom 0.24.3)",
                env!("CARGO_PKG_VERSION")
            );
            Ok(ExitCode::SUCCESS)
        }
        "drawing" => {
            let p = args.get(1).ok_or("missing file")?;
            let out = args.get(2).ok_or("missing output (.svg .dxf .pdf)")?;
            if Path::new(out).exists() && !args.iter().any(|a| a == "--force") {
                return Err(format!("{out} exists; pass --force to replace it"));
            }
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            if args.iter().any(|a| a == "--saved") {
                // a drawing made in the app or by set_drawings, by name or the first
                let name = opt(&args, "--saved").filter(|n| !n.starts_with("--"));
                let d = match &name {
                    Some(n) => doc.drawings.iter().find(|d| d.name == *n).ok_or(format!("no drawing named {n}"))?,
                    None => doc.drawings.first().ok_or("the design has no saved drawings")?,
                };
                let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, d, &mut Default::default())?;
                if !drawn.unseen.is_empty() && !d.balloon_views.is_empty() {
                    eprintln!("without a balloon, as the views with balloons do not show them: items {}", drawn.unseen.iter().map(u32::to_string).collect::<Vec<_>>().join(", "));
                }
                let at = doc.drawings.iter().position(|x| std::ptr::eq(x, d)).unwrap_or(0);
                let (page, faults) = drawn.page_after(d, &doc.drawings[..at])?;
                for (what, why) in &faults {
                    let (n, i) = match what { construct_drawing::sheet::Part::Dim(i) => ("dimension", i), construct_drawing::sheet::Part::Mark(i) => ("symbol", i), construct_drawing::sheet::Part::Balloon(i) => ("balloon", i) };
                    eprintln!("{n} {} left out: {why}", i + 1);
                }
                let bytes = construct_io::drawing_bytes(&page, Path::new(out))?;
                std::fs::write(out, &bytes).map_err(|e| format!("{out}: {e}"))?;
                println!("wrote {out}: {}, scale {}, {} views, {} dimensions", d.name, construct_drawing::scale_label(page.scale), page.views.len(), page.dims.len());
                return Ok(ExitCode::SUCCESS);
            }
            let mut spec = construct_drawing::Spec { title: doc.meta.name.clone(), ..Default::default() };
            if let Some(sh) = opt(&args, "--sheet") {
                spec.sheet = construct_drawing::SheetSize::parse(&sh).ok_or(format!("unknown sheet {sh}"))?;
            }
            spec.portrait = args.iter().any(|a| a == "--portrait");
            if let Some(sc) = opt(&args, "--scale") {
                let (a, b) = sc.split_once(':').ok_or("scale is like 1:2 or 2:1")?;
                let (a, b): (f64, f64) = (a.trim().parse().map_err(|_| "bad scale")?, b.trim().parse().map_err(|_| "bad scale")?);
                spec.scale = Some(a / b);
            }
            if args.iter().any(|a| a == "--first-angle") {
                spec.projection = construct_drawing::Projection::FirstAngle;
            }
            spec.show_hidden = !args.iter().any(|a| a == "--no-hidden");
            spec.dimensions = !args.iter().any(|a| a == "--no-dims");
            spec.centres = !args.iter().any(|a| a == "--no-centres");
            spec.bolt_circles = args.iter().any(|a| a == "--bolt-circles");
            for w in args.windows(2).filter(|w| w[0] == "--named") {
                let v = construct_io::named::view_named(&doc.named_views, &w[1])?;
                spec.add_named(&v.name, v.azimuth, v.elevation)?;
            }
            if let Some(x) = opt(&args, "--explode") {
                spec.explode = x.parse().map_err(|_| "--explode takes a factor, e.g. 1")?;
            }
            if let Some(f) = opt(&args, "--logo") {
                let png = std::fs::read(&f).map_err(|e| format!("{f}: {e}"))?;
                spec.logo = Some(construct_drawing::Logo::from_png(&png).map_err(|e| format!("{f}: {e}"))?);
            }
            for w in args.windows(2).filter(|w| w[0] == "--row") {
                let (n, t) = w[1].split_once('=').ok_or("--row is like MATERIAL=STEEL")?;
                spec.fields.push((n.trim().into(), t.trim().into()));
            }
            if let Some(f) = opt(&args, "--annotations") {
                // a JSON list of annotations (data only)
                let text = std::fs::read_to_string(&f).map_err(|e| format!("{f}: {e}"))?;
                spec.annotations = serde_json::from_str(&text).map_err(|e| format!("{f}: {e}"))?;
            }
            let page = if args.iter().any(|a| a == "--parts") {
                construct_io::drawing_with_bom(&mut e, &scene, &doc, &spec)?
            } else {
                construct_io::drawing(&mut e, &scene, &spec)?
            };
            let bytes = construct_io::drawing_bytes(&page, Path::new(out))?;
            std::fs::write(out, &bytes).map_err(|e| format!("{out}: {e}"))?;
            println!("wrote {out}: scale {}, {} items", construct_drawing::scale_label(page.scale), page.items.len());
            Ok(ExitCode::SUCCESS)
        }
        "features" => {
            // construct features FILE [--body N] [-o OUT [--force]]
            let p = args.get(1).ok_or("missing file")?;
            let mut doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            let solids: Vec<_> = scene.bodies.iter().filter(|b| matches!(b.kind, construct_model::engine::SceneBodyKind::Solid { .. })).collect();
            let only = opt(&args, "--body").map(|n| n.parse::<usize>().ok().filter(|n| (1..=solids.len()).contains(n)).ok_or(format!("--body is a number from 1 to {}", solids.len()))).transpose()?;
            let stop = std::sync::atomic::AtomicBool::new(false);
            let mut made = 0;
            for (i, b) in solids.iter().enumerate().filter(|b| only.is_none_or(|n| b.0 + 1 == n)) {
                let (found, not) = construct_io::recognise::find(&mut e, &doc, b.id, &stop)?;
                println!("{} ({}): {} found", b.name, i + 1, found.len());
                found.iter().for_each(|f| println!("  {}", f.what));
                not.iter().for_each(|(f, why)| println!("  not taken: {f}: {why}"));
                if opt(&args, "-o").is_some() && !found.is_empty() {
                    let (cmds, _) = construct_io::recognise::commands(&mut e, &doc, b.id, &found, &stop)?;
                    History::new().apply_all(&mut doc, "Find Features", &cmds).map_err(|e| e.to_string())?;
                    made += found.len();
                }
            }
            if let Some(out) = opt(&args, "-o") {
                if Path::new(&out).exists() && !args.iter().any(|a| a == "--force") {
                    return Err(format!("{out} already exists; refusing to overwrite (use --force)"));
                }
                save(&doc, &out)?;
                println!("{made} made features; saved {out}");
            }
            Ok(ExitCode::SUCCESS)
        }
        "bake" => {
            // construct bake FILE (-o OUT | --in-place) [--force]
            let p = args.get(1).ok_or("missing file")?;
            let out = match (opt(&args, "-o"), args.iter().any(|a| a == "--in-place")) {
                (Some(o), false) => o,
                (None, true) => p.clone(),
                _ => return Err("give -o OUT.construct, or --in-place to replace the file's history".into()),
            };
            if out != *p && Path::new(&out).exists() && !args.iter().any(|a| a == "--force") {
                return Err(format!("{out} already exists; refusing to overwrite (use --force)"));
            }
            let mut doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            let n = doc.features.len();
            let cmds = construct_io::bake_commands(&mut e, &scene, &doc)?;
            History::new().apply_all(&mut doc, "Bake history", &cmds).map_err(|e| format!("bake refused, nothing changed: {e}"))?;
            let after = engine().recompute(&doc);
            report(&doc, &after);
            save(&doc, &out)?;
            println!("baked {} features into one base feature; saved {out}", n + 1 - doc.features.len());
            Ok(if after.errors() > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        "render" => {
            // construct render FILE OUT.png [--view iso | --named NAME | --all-named] [--size 1600x1000] [--samples 32]
            //   [--environment NAME] [--exposure X] [--ground-reflection 0..1] [--background R,G,B]
            //   [--no-ground] [--turntable N] [--force]
            let p = args.get(1).ok_or("missing file")?;
            let frames: Option<usize> = opt(&args, "--turntable").map(|v| v.parse().map_err(|_| "--turntable is a frame count")).transpose()?;
            if frames.is_some_and(|n| !(1..=720).contains(&n)) {
                return Err("--turntable takes 1 to 720 frames".into());
            }
            let (named, all) = (opt(&args, "--named"), args.iter().any(|a| a == "--all-named"));
            if args.last().is_some_and(|a| a == "--named") {
                return Err("--named needs the name of a view".into());
            }
            if [named.is_some(), all, opt(&args, "--view").is_some()].iter().filter(|x| **x).count() > 1 || (all && frames.is_some()) {
                return Err("--view, --named and --all-named exclude each other, and --all-named makes no turntable".into());
            }
            let doc = load(p)?;
            let views = match &named {
                Some(n) => vec![construct_io::named::view_named(&doc.named_views, n)?.clone()],
                None if all && doc.named_views.is_empty() => return Err("the design has no named views".into()),
                None if all => doc.named_views.clone(),
                None => vec![],
            };
            // the output: a PNG, or for a turntable the folder that takes the frames (the
            // argument after the frame count, or the one after the file)
            let out = match frames {
                Some(_) => args.iter().position(|a| a == "--turntable").and_then(|i| args.get(i + 2)).filter(|a| !a.starts_with("--")).or(args.get(2).filter(|a| !a.starts_with("--"))),
                None => args.get(2).filter(|a| !a.starts_with("--")),
            }
            .ok_or(if frames.is_some() { "missing output folder for the turntable" } else if all { "missing output folder for the views" } else { "missing output PNG" })?;
            let outs: Vec<std::path::PathBuf> = match frames {
                None if all => {
                    if Path::new(out).extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
                        return Err(format!("{out}: the views go into a folder, not a PNG file"));
                    }
                    std::fs::create_dir_all(out).map_err(|e| format!("{out}: {e}"))?;
                    construct_io::named::view_files(&views, Path::new(out))
                }
                None => vec![Path::new(out).to_path_buf()],
                Some(n) => {
                    let dir = Path::new(out);
                    if dir.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
                        return Err(format!("{out}: a turntable goes into a folder, not a PNG file"));
                    }
                    std::fs::create_dir_all(dir).map_err(|e| format!("{out}: {e}"))?;
                    construct_render::turntable_paths(dir, n)
                }
            };
            let gif_path = (frames.is_some() && args.iter().any(|a| a == "--gif")).then(|| Path::new(out).join("turntable.gif"));
            if let Some(g) = &gif_path
                && g.exists()
            {
                // with --force it goes once there is something to put in its place
                if !args.iter().any(|a| a == "--force") {
                    return Err(format!("{} already exists; refusing to overwrite (use --force)", g.display()));
                }
            }
            if let Some(e) = outs.iter().find(|o| o.exists())
                && !args.iter().any(|a| a == "--force")
            {
                return Err(format!("{} already exists; refusing to overwrite (use --force)", e.display()));
            }
            // as the design has it, unless said otherwise
            let mut st = doc.rendering.as_ref().map(construct_io::render_settings).unwrap_or_default();
            if let Some(v) = opt(&args, "--environment") {
                let env = construct_render::Environment::named(&v).ok_or_else(|| {
                    let names: Vec<&str> = construct_render::ENVIRONMENTS.iter().map(|e| e.name).collect();
                    format!("unknown environment {v} ({})", names.join(", "))
                })?;
                st = st.with_environment(&env);
            }
            if let Some(v) = opt(&args, "--exposure") {
                st.exposure = v.parse::<f32>().ok().filter(|x| *x > 0.0 && *x <= 16.0).ok_or("--exposure is a number between 0 and 16")?;
            }
            if let Some(v) = opt(&args, "--ground-reflection") {
                st.ground_reflection = v.parse::<f32>().ok().filter(|x| (0.0..=1.0).contains(x)).ok_or("--ground-reflection is between 0 and 1")?;
            }
            if let Some(v) = opt(&args, "--background") {
                let c: Vec<f32> = v.split(',').map(|x| x.trim().parse::<f32>()).collect::<Result<_, _>>().map_err(|_| "--background is R,G,B (0-255)")?;
                if c.len() != 3 || c.iter().any(|x| !(0.0..=255.0).contains(x)) {
                    return Err("--background is R,G,B (0-255)".into());
                }
                st.background = Some(glam::Vec3::new(c[0], c[1], c[2]) / 255.0);
            }
            let given: Vec<&String> = args.iter().zip(args.iter().skip(1)).filter(|(a, _)| *a == "--light").map(|(_, v)| v).collect();
            if args.last().is_some_and(|a| a == "--light") || given.len() > construct_render::LIGHTS {
                return Err(format!("--light needs its numbers, and {} lights are the most", construct_render::LIGHTS));
            }
            if !given.is_empty() {
                st.lights = Default::default();
            }
            for (l, v) in st.lights.iter_mut().zip(given) {
                *l = Some(construct_render::Light::parse(v).ok_or_else(|| format!("--light {v}: DIRECTION,HEIGHT,DISTANCE,SIZE,BRIGHTNESS and perhaps a colour as RRGGBB, such as 30,35,1.5,0.2,1,FFD0A0"))?);
            }
            if let Some(v) = opt(&args, "--dof") {
                st.depth_of_field = v.parse::<f32>().ok().filter(|x| (0.0..=0.5).contains(x)).ok_or("--dof is between 0 and 0.5")?;
            }
            if args.iter().any(|a| a == "--no-ground") {
                st.ground = false;
            }
            if let Some(v) = opt(&args, "--size") {
                let (w, h) = v.split_once('x').ok_or("--size is WIDTHxHEIGHT")?;
                st.width = w.parse().map_err(|_| "--size width")?;
                st.height = h.parse().map_err(|_| "--size height")?;
                if st.width == 0 || st.height == 0 || st.width * st.height > 64_000_000 {
                    return Err("--size must be between 1x1 and 64 megapixels".into());
                }
            }
            // the GPU unless asked for the CPU or there is none
            let mut gpu = if args.iter().any(|a| a == "--cpu") {
                None
            } else {
                match construct_render::gpu::headless_device() {
                    Ok(d) => Some(d),
                    Err(e) => {
                        eprintln!("{e}; rendering on the CPU");
                        None
                    }
                }
            };
            st.samples = if gpu.is_some() { 128 } else { 16 };
            if let Some(v) = opt(&args, "--quality") {
                st.samples = match construct_render::quality(&v) {
                    Some(Some(n)) => n as usize,
                    Some(None) => return Err("Infinite quality only applies in the app (it renders until stopped); use --samples".into()),
                    None => return Err(format!("unknown quality {v} (draft, normal, excellent)")),
                };
            }
            if let Some(v) = opt(&args, "--samples") {
                st.samples = v.parse().map_err(|_| "--samples is a count")?;
                st.samples = st.samples.clamp(1, 65536);
            }
            let view = opt(&args, "--view").unwrap_or_else(|| "iso".into());
            let mut e = engine();
            let scene = e.recompute(&doc);
            let t = std::time::Instant::now();
            let (meshes, fitted) = construct_io::render_setup(&scene, &doc, &view)?;
            let cams: Vec<_> = views.iter().map(construct_io::named::view_camera).collect();
            // an upright picture shows all of it too; a named view keeps the height it has
            let fitted = fitted.for_size(st.width, st.height);
            let sc = construct_render::Scene::new(&meshes);
            let n = outs.len();
            if let Some((dev, q, _)) = &gpu
                && let Err(e) = construct_render::gpu::GpuTracer::new(dev, q, &sc, st.width as u32, st.height as u32)
            {
                eprintln!("{e}; rendering on the CPU");
                gpu = None;
                if !args.iter().any(|a| a == "--quality" || a == "--samples") {
                    st.samples = 16;
                }
            }
            let mut on = match &gpu {
                Some((.., name)) => format!("GPU ({name})"),
                None => "CPU".to_string(),
            };
            if let Some(g) = gif_path.as_ref().filter(|g| g.exists()) {
                std::fs::remove_file(g).map_err(|e| format!("{}: {e}", g.display()))?;
            }
            let mut gif = match &gif_path {
                Some(g) => Some(construct_render::GifWriter::create(g, st.width, st.height, 800, 12.0)?),
                None => None,
            };
            let mut ink = None;
            for (i, o) in outs.iter().enumerate() {
                let cam = cams.get(if all { i } else { 0 }).copied().unwrap_or(fitted);
                let c = if frames.is_some() { cam.orbited(std::f32::consts::TAU * i as f32 / n as f32) } else { cam };
                let img = match &gpu {
                    Some((dev, q, _)) => construct_render::gpu::render_gpu(dev, q, &sc, &c, &st),
                    None => Err(String::new()),
                };
                let mut img = match img {
                    Ok(img) => img,
                    Err(e) => {
                        // a card that fails leaves this and the rest to the CPU
                        if gpu.take().is_some() {
                            eprintln!("the GPU failed: {e}; rendering on the CPU");
                            on = "CPU, as the GPU failed,".into();
                        }
                        construct_render::render_scene(&sc, &c, &st, None)
                    }
                };
                if args.iter().any(|a| a == "--annotations") {
                    let shows = views.get(if all { i } else { 0 }).and_then(|v| v.shows.as_deref());
                    let ink = *ink.get_or_insert_with(|| construct_io::labels::Ink::of(&img));
                    construct_io::labels::annotate(&mut img, &sc, &c, &scene, &doc, shows, &Default::default(), ink);
                }
                std::fs::write(o, img.png()?).map_err(|e| format!("{}: {e}", o.display()))?;
                if let Some(g) = &mut gif {
                    g.add(&img)?;
                }
            }
            if all {
                println!("rendered {n} views ({}x{}, {} samples) on the {on} in {:.1} s into {out}: {}", st.width, st.height, st.samples, t.elapsed().as_secs_f64(), outs.iter().filter_map(|o| o.file_name()).map(|o| o.to_string_lossy()).collect::<Vec<_>>().join(", "));
            } else if frames.is_none() {
                println!("rendered {}x{} at {} samples per pixel on the {on} in {:.1} s to {out}", st.width, st.height, st.samples, t.elapsed().as_secs_f64());
            } else {
                println!("rendered a {n}-frame turntable ({}x{}, {} samples) on the {on} in {:.1} s into {out}: {} .. {}", st.width, st.height, st.samples, t.elapsed().as_secs_f64(), outs[0].display(), outs[n - 1].display());
            }
            Ok(ExitCode::SUCCESS)
        }
        "animate" => animate::run(&args).map(|()| ExitCode::SUCCESS),
        "surface" | "advice" => {
            // construct surface FILE BODY [--pull X,Y,Z] [--min-draft DEG]
            let p = args.get(1).ok_or("missing file")?;
            let body: construct_model::BodyId = args.get(2).ok_or("missing body (e.g. f2.0)")?.parse().map_err(|e| format!("body: {e}"))?;
            let pull = match opt(&args, "--pull") {
                Some(v) => {
                    let n: Vec<f64> = v.split(',').map(|x| x.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| "--pull is X,Y,Z")?;
                    if n.len() != 3 {
                        return Err("--pull is X,Y,Z".into());
                    }
                    glam::DVec3::new(n[0], n[1], n[2])
                }
                None => glam::DVec3::Z,
            };
            if args[0] == "advice" {
                let doc = load(p)?;
                let mut e = engine();
                let scene = e.recompute(&doc);
                print!("{}", construct_io::advice::report(&mut e, &scene, &doc, body, pull)?);
                return Ok(ExitCode::SUCCESS);
            }
            let min_draft: f64 = opt(&args, "--min-draft").map(|v| v.parse().map_err(|_| "--min-draft: degrees")).transpose()?.unwrap_or(1.0);
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            let c = construct_io::curvature(&mut e, &scene, body, 8)?;
            let d = construct_io::draft_analysis(&scene, body, pull)?;
            println!("{:<22} {:>12} {:>12} {:>10} {:>9} {:>9}", "face", "k min 1/mm", "k max 1/mm", "radius", "draft min", "draft max");
            let mut low = 0;
            for f in &c {
                let dr = d.iter().find(|x| x.face == f.face);
                let (dmin, dmax) = dr.map(|x| (x.min, x.max)).unwrap_or((f64::NAN, f64::NAN));
                // a face that crosses zero draft (other than a flat top or bottom) cannot release
                let warn = dmin.abs() < min_draft || dmax.abs() < min_draft || (dmin < 0.0 && dmax > 0.0);
                if warn {
                    low += 1;
                }
                println!(
                    "{:<22} {:>12.5} {:>12.5} {:>10} {:>9.2} {:>9.2}{}",
                    f.face,
                    f.min,
                    f.max,
                    if f.min_radius.is_finite() { format!("{:.3}", f.min_radius) } else { "flat".into() },
                    dmin,
                    dmax,
                    if warn { "  < draft" } else { "" }
                );
            }
            println!("{low} face(s) with less than {min_draft}° of draft along ({}, {}, {})", pull.x, pull.y, pull.z);
            print!("{}", construct_io::analysis::report(&mut e, &scene, body, pull)?);
            Ok(ExitCode::SUCCESS)
        }
        "bom" => {
            let p = args.get(1).ok_or("missing file")?;
            let doc = load(p)?;
            let mut doc = doc;
            let scene = engine().recompute(&doc);
            if let Some(first) = opt(&args, "--number") {
                let n = construct_io::number_parts(&scene, &doc, &first)?;
                n.unsure.iter().for_each(|u| eprintln!("{u}: equal parts have different numbers, so it is left without one"));
                if !n.cmds.is_empty() {
                    History::new().apply_all(&mut doc, "Number parts", &n.cmds).map_err(|e| e.to_string())?;
                    save(&doc, p)?;
                }
                println!("{} parts numbered", n.given.len());
            }
            let rows = construct_io::bom(&scene, &doc);
            if let Some(out) = opt(&args, "--csv") {
                if Path::new(&out).exists() && !args.iter().any(|a| a == "--force") {
                    return Err(format!("{out} exists; pass --force to replace it"));
                }
                std::fs::write(&out, construct_io::bom_csv(&rows)).map_err(|e| format!("{out}: {e}"))?;
                println!("wrote {out}: {} rows", rows.len());
            } else {
                println!("{:<5} {:<20} {:<22} {:>4} {:>14} {:>10}", "item", "name", "material", "qty", "volume mm3", "mass g");
                for r in &rows {
                    println!(
                        "{:<5} {:<20} {:<22} {:>4} {:>14} {:>10}",
                        r.item,
                        r.name,
                        if r.material.is_empty() { "-" } else { &r.material },
                        r.qty,
                        if r.bodies.is_empty() { "-".into() } else { format!("{:.3}", r.volume) },
                        r.mass_g.map(|m| format!("{m:.2}")).unwrap_or_else(|| "-".into())
                    );
                    for (n, v) in &r.properties {
                        println!("      {n}: {v}");
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "insert" => {
            // construct insert HOST PART [--in COMPONENT] [--at X,Y,Z]
            let p = args.get(1).ok_or("missing host file")?;
            let sp = args.get(2).filter(|a| !a.starts_with("--")).ok_or("missing the design to insert")?;
            if std::fs::canonicalize(sp).ok().is_some_and(|a| std::fs::canonicalize(p).is_ok_and(|b| a == b)) {
                return Err("a design cannot be inserted into itself".into());
            }
            let mut doc = load(p)?;
            let at: Vec<String> = opt(&args, "--at").map_or_else(|| vec!["0".into(); 3], |v| v.split(',').map(|s| s.trim().to_string()).collect());
            let at = <[String; 3]>::try_from(at).map_err(|_| "--at takes three lengths: X,Y,Z")?;
            let (cmds, name) = construct_io::insert_commands(&doc, Path::new(sp), &opt(&args, "--in").unwrap_or_default(), at)?;
            let mut h = History::new();
            h.apply_all(&mut doc, "Insert", &cmds).map_err(|e| e.to_string())?;
            let scene = engine().recompute(&doc);
            if scene.errors() > 0 {
                let first = scene.status.values().flat_map(|s| s.errors.iter()).next().cloned().unwrap_or_default();
                return Err(format!("not saved: {first}"));
            }
            if let Some(components) = doc.take_in(scene.bodies.iter().map(|b| b.id)) {
                h.apply(&mut doc, &Command::SetComponents { components }).map_err(|e| e.to_string())?;
            }
            save(&doc, p)?;
            println!("inserted {sp} into {p} as {name}: {} bodies", scene.bodies.iter().filter(|b| doc.home(b.id.0).is_some_and(|c| c.name == name)).count());
            Ok(ExitCode::SUCCESS)
        }
        "derive" => {
            // construct derive HOST SOURCE [--bodies A,B]   |   construct derive HOST --update
            let p = args.get(1).ok_or("missing host file")?;
            let mut doc = load(p)?;
            let mut h = History::new();
            if args.iter().any(|a| a == "--update") {
                let (cmds, notes) = construct_io::update_commands(&doc, Some(Path::new(p)), None)?;
                for n in notes {
                    println!("{n}");
                }
                if !cmds.is_empty() {
                    for c in &cmds {
                        h.apply(&mut doc, c).map_err(|e| e.to_string())?;
                    }
                    save(&doc, p)?;
                }
                return Ok(ExitCode::SUCCESS);
            }
            let sp = args.get(2).filter(|a| !a.starts_with("--")).ok_or("missing source file (or --update)")?;
            let bodies: Vec<String> = opt(&args, "--bodies").map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
            if std::fs::canonicalize(sp).ok().is_some_and(|a| std::fs::canonicalize(p).is_ok_and(|b| a == b)) {
                return Err("a design cannot be derived into itself".into());
            }
            let named = |o: &str| -> Vec<String> { opt(&args, o).map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default() };
            let params = if opt(&args, "--params").as_deref() == Some("all") { construct_io::parameters(&load(sp)?).into_iter().map(|p| p.0).collect() } else { named("--params") };
            let (mut cmds, notes) = construct_io::derive_commands(&doc, Path::new(sp), bodies, &params)?;
            for n in notes {
                println!("{n}");
            }
            let at = named("--at");
            if let Some(construct_model::command::Command::AddFeature { kind: construct_model::FeatureKind::Derive { place, .. }, .. }) = cmds.last_mut()
                && !at.is_empty()
            {
                let [x, y, z] = <[String; 3]>::try_from(at).map_err(|_| "--at takes three lengths: X,Y,Z")?;
                *place = Some(construct_model::Placed { translate: [x, y, z], ..Default::default() });
            }
            for c in cmds {
                h.apply(&mut doc, &c).map_err(|e| e.to_string())?;
            }
            let mut e = engine();
            let scene = e.recompute(&doc);
            if scene.errors() > 0 {
                let first = scene.status.values().flat_map(|s| s.errors.iter()).next().cloned().unwrap_or_default();
                return Err(format!("not saved: {first}"));
            }
            save(&doc, p)?;
            println!("derived {} bodies from {sp} into {p}", scene.bodies.iter().filter(|b| doc.features.last().is_some_and(|f| b.id.0 == f.id)).count());
            Ok(ExitCode::SUCCESS)
        }
        "config" => {
            // construct config FILE [--list] [--capture NAME] [--apply NAME] [--remove NAME]
            let p = args.get(1).ok_or("missing file")?;
            let mut doc = load(p)?;
            let mut h = History::new();
            let mut changed = false;
            if let Some(n) = opt(&args, "--capture") {
                h.apply(&mut doc, &Command::CaptureConfiguration { name: n }).map_err(|e| e.to_string())?;
                changed = true;
            }
            if let Some(n) = opt(&args, "--apply") {
                h.apply(&mut doc, &Command::ApplyConfiguration { name: n }).map_err(|e| e.to_string())?;
                changed = true;
            }
            if let Some(n) = opt(&args, "--remove") {
                let rest: Vec<_> = doc.configurations.iter().filter(|c| c.name != n).cloned().collect();
                if rest.len() == doc.configurations.len() {
                    return Err(format!("no configuration named {n}"));
                }
                h.apply(&mut doc, &Command::SetConfigurations { configurations: rest }).map_err(|e| e.to_string())?;
                changed = true;
            }
            if changed {
                save(&doc, p)?;
            }
            for c in &doc.configurations {
                let mark = if doc.active_configuration.as_deref() == Some(c.name.as_str()) { "*" } else { " " };
                let sup = c.suppressed.iter().filter(|(_, s)| *s).count();
                let vals: Vec<String> = c.params.iter().map(|(n, e)| format!("{n}={e}")).collect();
                println!("{mark} {}: {} ({} suppressed)", c.name, vals.join(", "), sup);
            }
            if doc.configurations.is_empty() {
                println!("no configurations (capture one with --capture NAME)");
            }
            Ok(ExitCode::SUCCESS)
        }
        "part" => {
            // construct part FILE [NAME [QTY] [PROPERTY=VALUE...] [--material M] [--mass G] | --remove NAME]
            let p = args.get(1).ok_or("missing file")?;
            let mut doc = load(p)?;
            let mut parts = doc.extra_parts.clone();
            let find = |parts: &[construct_model::ExtraPart], n: &str| match parts.iter().filter(|x| x.name == n).count() {
                0 => Ok(None),
                1 => Ok(parts.iter().position(|x| x.name == n)),
                k => Err(format!("{k} of the parts are called {n}")),
            };
            match args.get(2).map(String::as_str) {
                None => {}
                Some("--remove") => {
                    let n = args.get(3).ok_or("--remove needs a name")?;
                    parts.remove(find(&parts, n)?.ok_or_else(|| format!("no part called {n} was added"))?);
                }
                Some(n) => {
                    let i = find(&parts, n)?.unwrap_or_else(|| {
                        parts.push(construct_model::ExtraPart { name: n.into(), ..Default::default() });
                        parts.len() - 1
                    });
                    let mut rest = args[3..].iter();
                    while let Some(a) = rest.next() {
                        let mut next = || rest.next().ok_or(format!("{a} needs a value"));
                        if a == "--material" {
                            parts[i].material = next()?.clone();
                        } else if a == "--mass" {
                            let m = next()?;
                            parts[i].mass_g = Some(m.parse().map_err(|_| format!("'{m}' is not a mass in grams"))?);
                        } else if let Some((k, v)) = a.split_once('=') {
                            parts[i].properties.retain(|x| x.name.to_lowercase() != k.trim().to_lowercase());
                            parts[i].properties.push(construct_model::Property { name: k.trim().into(), value: v.trim().into(), listed: true });
                        } else {
                            parts[i].qty = a.parse().map_err(|_| format!("'{a}' is not a quantity"))?;
                        }
                    }
                }
            }
            if parts != doc.extra_parts {
                History::new().apply(&mut doc, &Command::SetExtraParts { parts }).map_err(|e| e.to_string())?;
                save(&doc, p)?;
            }
            for x in &doc.extra_parts {
                println!("{} x {}", x.qty, x.name);
            }
            Ok(ExitCode::SUCCESS)
        }
        "property" => {
            // construct property FILE BODY|COMPONENT [NAME=VALUE...] [--remove NAME] [--unlisted]
            let p = args.get(1).ok_or("missing file")?;
            let mut doc = load(p)?;
            let of = args.get(2).ok_or("missing body (as listed by 'construct info') or component")?;
            // a component's name, else a body
            let comp = doc.components.iter().position(|c| c.name == *of);
            let body = if comp.is_none() {
                let body: construct_model::BodyId = of.parse().map_err(|_| format!("there is no component or body {of}"))?;
                if engine().recompute(&doc).body(body).is_none() {
                    return Err(format!("there is no body {body}"));
                }
                Some(body)
            } else {
                None
            };
            let before = match (comp, body) {
                (Some(i), _) => doc.components[i].properties.clone(),
                (_, b) => b.and_then(|b| doc.body_properties.get(&b)).cloned().unwrap_or_default(),
            };
            let mut list = before.clone();
            let listed = !args.iter().any(|a| a == "--unlisted");
            let same = |a: &str, b: &str| a.to_lowercase() == b.trim().to_lowercase();
            let mut rest = args[3..].iter();
            while let Some(a) = rest.next() {
                if a == "--unlisted" {
                } else if a == "--remove" {
                    let n = rest.next().ok_or("--remove needs a name")?;
                    if !list.iter().any(|x| same(&x.name, n)) {
                        return Err(format!("{of} has no property called {n}"));
                    }
                    list.retain(|x| !same(&x.name, n));
                } else {
                    let (n, v) = a.split_once('=').ok_or_else(|| format!("expected NAME=VALUE, not '{a}'"))?;
                    let new = construct_model::Property { name: n.trim().into(), value: v.trim().into(), listed };
                    match list.iter_mut().find(|x| same(&x.name, n)) {
                        Some(x) => *x = new,
                        None => list.push(new),
                    }
                }
            }
            if list != before {
                let cmd = match (comp, body) {
                    (_, Some(body)) => Command::SetBodyProperties { body, properties: list.clone() },
                    (i, _) => {
                        let mut components = doc.components.clone();
                        if let Some(i) = i {
                            components[i].properties = list.clone();
                        }
                        Command::SetComponents { components }
                    }
                };
                History::new().apply(&mut doc, &cmd).map_err(|e| e.to_string())?;
                save(&doc, p)?;
            }
            for x in &list {
                println!("{}={}{}", x.name, x.value, if x.listed { "" } else { "   (not in the parts list)" });
            }
            Ok(ExitCode::SUCCESS)
        }
        "component" => {
            // construct component FILE NAME BODY... [--part-number PN] [--in COMPONENT] | --remove NAME | --place NAME [X Y Z] | --list
            let p = args.get(1).ok_or("missing file")?;
            let mut doc = load(p)?;
            if args.iter().any(|a| a == "--list") || args.len() == 2 {
                for c in &doc.components {
                    let ids: Vec<String> = c.bodies.iter().map(|b| b.to_string()).collect();
                    println!("{}{}{}{}: {}", c.name, if c.part_number.is_empty() { String::new() } else { format!(" ({})", c.part_number) }, if c.parent.is_empty() { String::new() } else { format!(" in {}", c.parent) }, if c.grounded { ", grounded" } else { "" }, ids.join(" "));
                }
                return Ok(ExitCode::SUCCESS);
            }
            if let Some(component) = opt(&args, "--place") {
                let at = args.iter().position(|a| a == "--place").unwrap_or(0) + 2;
                let translate = std::array::from_fn(|i| args.get(at + i).cloned().unwrap_or_else(|| "0".into()));
                let cmd = Command::PlaceComponent { component, translate, axis: construct_model::OriginAxis::Z, angle: "0 deg".into() };
                let made = History::new().apply(&mut doc, &cmd).map_err(|e| e.to_string())?.feature;
                save(&doc, p)?;
                for c in doc.components.iter().filter(|c| c.bodies.iter().any(|b| Some(b.0) == made)) {
                    println!("placed {}: {}", c.name, c.bodies.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(" "));
                }
                return Ok(ExitCode::SUCCESS);
            }
            if let Some(component) = opt(&args, "--origin") {
                let at = args.iter().position(|a| a == "--origin").unwrap_or(0) + 2;
                let translate = std::array::from_fn(|i| args.get(at + i).cloned().unwrap_or_else(|| "0".into()));
                let kind = construct_model::FeatureKind::ComponentOrigin { base: construct_model::PlaneRef::Origin(construct_model::OriginPlane::XY), translate, angle: "0 deg".into() };
                let made = History::new().apply(&mut doc, &Command::GiveOrigin { component: component.clone(), kind }).map_err(|e| e.to_string())?.feature;
                save(&doc, p)?;
                println!("{component} has its origin: feature {}", made.map(|f| f.to_string()).unwrap_or_default());
                return Ok(ExitCode::SUCCESS);
            }
            let mut comps = doc.components.clone();
            if let Some((name, on)) = opt(&args, "--ground").map(|n| (n, true)).or(opt(&args, "--unground").map(|n| (n, false))) {
                comps.iter_mut().find(|c| c.name == name).ok_or_else(|| format!("no component named {name}"))?.grounded = on;
            } else if let Some(name) = opt(&args, "--remove") {
                construct_model::component::dissolve(&mut comps, &name)?;
            } else {
                let name = args.get(2).ok_or("missing component name")?.clone();
                let pn = opt(&args, "--part-number").unwrap_or_default();
                let parent = opt(&args, "--in").unwrap_or_default();
                let mut bodies = Vec::new();
                let mut skip = false;
                for a in &args[3..] {
                    if skip {
                        skip = false;
                        continue;
                    }
                    if a == "--part-number" || a == "--in" {
                        skip = true;
                        continue;
                    }
                    bodies.push(a.parse::<construct_model::BodyId>().map_err(|e| format!("{a}: {e}"))?);
                }
                // one without bodies is an assembly to put others in
                let was = comps.iter().find(|c| c.name == name).cloned().unwrap_or_default();
                comps.retain(|c| c.name != name);
                comps.push(construct_model::Component { name, bodies, part_number: pn, parent, ..was });
            }
            History::new().apply(&mut doc, &Command::SetComponents { components: comps }).map_err(|e| e.to_string())?;
            save(&doc, p)?;
            println!("{} components", doc.components.len());
            Ok(ExitCode::SUCCESS)
        }
        "import-sketch" => {
            let p = args.get(1).ok_or("missing document")?;
            let src = args.get(2).ok_or("missing drawing")?;
            let out = args.get(3).ok_or("missing output document")?;
            if Path::new(out).exists() && !args.iter().any(|a| a == "--force") {
                return Err(format!("{out} exists; pass --force to replace it"));
            }
            let text = String::from_utf8_lossy(&std::fs::read(src).map_err(|e| format!("{src}: {e}"))?).into_owned();
            let (sketch, rep) = if src.to_ascii_lowercase().ends_with(".svg") {
                construct_sketch::import::from_svg(&text)
            } else {
                construct_sketch::import::from_dxf(&text)
            }
            .map_err(|e| format!("{src}: {e}"))?;
            let mut doc = load(p)?;
            let mut h = History::new();
            let name = Path::new(src).file_stem().map(|s| s.to_string_lossy().into_owned());
            h.apply(
                &mut doc,
                &Command::AddFeature {
                    name,
                    kind: construct_model::FeatureKind::Sketch { plane: construct_model::PlaneRef::Origin(construct_model::OriginPlane::XY), sketch, projected: vec![] },
                    index: None,
                },
            )
            .map_err(|e| e.to_string())?;
            construct_io::save(&doc, Path::new(out)).map_err(|e| e.to_string())?;
            println!(
                "wrote {out}: {} lines, {} arcs, {} circles, {} splines and ellipses, {} damaged splines as line chains{}; skipped {:?}",
                rep.lines, rep.arcs, rep.circles, rep.curves, rep.flattened, if rep.paper_space { ", from the paper space, as the model space is empty" } else { "" }, rep.skipped
            );
            Ok(ExitCode::SUCCESS)
        }
        "thermal" => {
            let p = args.get(1).ok_or("missing file")?;
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            let mut studies = doc.thermal_studies.clone();
            if let Some(b) = opt(&args, "--body") {
                let body: construct_model::BodyId = b.parse()?;
                let faces = |list: &str| list.split(',').map(|n| construct_model::FaceRef { body, name: n.trim().to_string(), hint: None }).collect::<Vec<_>>();
                let mut loads = Vec::new();
                for (i, a) in args.iter().enumerate() {
                    let v = || args.get(i + 1).ok_or(format!("{a} needs FACES=VALUE")).and_then(|v| v.split_once('=').ok_or(format!("{a} is like FACE=VALUE")));
                    match a.as_str() {
                        "--temp" => {
                            let (f, x) = v()?;
                            loads.push(construct_model::ThermalLoadDef::Temperature { faces: faces(f), celsius: x.into() });
                        }
                        "--flow" => {
                            let (f, x) = v()?;
                            loads.push(construct_model::ThermalLoadDef::HeatFlow { faces: faces(f), watts: x.into() });
                        }
                        "--convect" => {
                            let (f, x) = v()?;
                            let (hc, amb) = x.split_once(',').ok_or("--convect is like FACE=H,AMBIENT")?;
                            loads.push(construct_model::ThermalLoadDef::Convection { faces: faces(f), coefficient: hc.into(), ambient: amb.into() });
                        }
                        _ => {}
                    }
                }
                studies = vec![construct_model::ThermalStudyDef {
                    name: "command line".into(),
                    body,
                    cell: opt(&args, "--cell").unwrap_or_else(|| "2 mm".to_string()),
                    material: opt(&args, "--material").unwrap_or_default(),
                    loads,
                }];
            }
            if studies.is_empty() {
                return Err("the document has no thermal studies; define one with --body and --temp/--flow/--convect".into());
            }
            for st in &studies {
                let r = construct_io::thermal(&scene, &doc, st)?;
                println!(
                    "{}: {} elements ({} mm), temperature {:.3} .. {:.3} °C, {} CG iterations{}",
                    st.name,
                    r.elements.len(),
                    r.cell,
                    r.min,
                    r.max,
                    r.iterations,
                    if r.converged { "" } else { " (NOT converged)" }
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        "join" | "generative" => {
            let doc = load(args.get(1).ok_or("missing file")?)?;
            let scene = engine().recompute(&doc);
            if scene.errors() > 0 {
                return Err("the document has feature errors; fix them first".into());
            }
            join::run(&args, &scene, &doc)?;
            Ok(ExitCode::SUCCESS)
        }
        "stress" => {
            let p = args.get(1).ok_or("missing file")?;
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            if scene.errors() > 0 {
                return Err("the document has feature errors; fix them first".into());
            }
            let mut studies = doc.studies.clone();
            if opt(&args, "--fixed").is_some() || opt(&args, "--slide").is_some() {
                let body: construct_model::BodyId = opt(&args, "--body").ok_or("--body is needed with --fixed and --slide")?.parse()?;
                let faces = |list: &str| list.split(',').map(|n| construct_model::FaceRef { body, name: n.trim().to_string(), hint: None }).collect::<Vec<_>>();
                let three = |flag: &str, v: &str| -> Result<[String; 3], String> {
                    let c: Vec<String> = v.split(',').map(|x| x.trim().to_string()).collect();
                    c.try_into().map_err(|_| format!("{flag} needs three numbers X,Y,Z, not {v}"))
                };
                let (mut loads, mut sliding) = (Vec::new(), Vec::new());
                for (i, a) in args.iter().enumerate() {
                    let value = || args.get(i + 1).ok_or(format!("{a} needs a value"));
                    match a.as_str() {
                        "--gravity" => loads.push(construct_model::StudyLoad::Gravity { acceleration: three(a, value()?)? }),
                        "--remote" => {
                            let (fs, rest) = value()?.split_once('=').ok_or("--remote is like FACE=FX,FY,FZ@X,Y,Z")?;
                            let (force, at) = rest.split_once('@').ok_or("--remote needs the place the force acts at: FACE=FX,FY,FZ@X,Y,Z")?;
                            loads.push(construct_model::StudyLoad::Remote { faces: faces(fs), force: three(a, force)?, at: three(a, at)? });
                        }
                        "--slide" => {
                            let (fs, axes) = value()?.split_once('=').ok_or("--slide is like FACE=xy, naming the directions held")?;
                            let axes = axes.to_lowercase();
                            if axes.is_empty() || axes.chars().any(|c| !"xyz".contains(c)) {
                                return Err(format!("--slide names the directions held with x, y and z, not {axes}"));
                            }
                            sliding.push(construct_model::SlidingFaces { faces: faces(fs), hold: ['x', 'y', 'z'].map(|c| axes.contains(c)) });
                        }
                        _ => {}
                    }
                    if a == "--force" || a == "--pressure" {
                        let v = args.get(i + 1).ok_or(format!("{a} needs FACES=VALUE"))?;
                        let (fs, val) = v.split_once('=').ok_or(format!("{a} is like FACE=1,2,3"))?;
                        loads.push(if a == "--force" {
                            construct_model::StudyLoad::Force { faces: faces(fs), force: three(a, val)? }
                        } else {
                            construct_model::StudyLoad::Pressure { faces: faces(fs), pressure: val.to_string() }
                        });
                    }
                }
                studies = vec![construct_model::StressStudy {
                    name: "command line".into(),
                    body,
                    cell: opt(&args, "--cell").unwrap_or_else(|| "2 mm".to_string()),
                    material: opt(&args, "--material").unwrap_or_default(),
                    fixed: opt(&args, "--fixed").map(|f| faces(&f)).unwrap_or_default(),
                    sliding,
                    loads,
                    delta_t: opt(&args, "--delta-t").unwrap_or_default(),
                    thermal: None,
                    elements: Default::default(),
                    beyond: Default::default(), event: None,
                }];
            }
            if let Some(e) = opt(&args, "--elements") {
                let e = match e.as_str() {
                    "auto" => construct_model::StudyElements::Auto,
                    "cubes" => construct_model::StudyElements::Cubes,
                    "surface" => construct_model::StudyElements::Surface,
                    _ => return Err(format!("--elements is auto, cubes or surface, not {e}")),
                };
                studies.iter_mut().for_each(|s| s.elements = e);
            }
            if studies.is_empty() {
                return Err("the document has no stress studies; define one with --body, --fixed and --force".into());
            }
            let has = |f: &str| args.iter().any(|a| a == f);
            if has("--large") || has("--yields") {
                let rise = opt(&args, "--yields").filter(|v| !v.starts_with("--")).unwrap_or_default();
                studies.iter_mut().for_each(|s| s.beyond = construct_model::Beyond { large: has("--large"), yields: has("--yields"), rise: rise.clone(), let_go: has("--let-go") });
            } else if has("--let-go") {
                return Err("--let-go goes with --large or --yields".into());
            }
            let value = |f: &str| if has(f) { opt(&args, f).filter(|v| !v.starts_with("--")).map(Some).ok_or(format!("{f} needs a value after it")) } else { Ok(None) };
            {
                use construct_model::{Happens, StudyEvent};
                let what = match (has("--sudden"), value("--blow")?, value("--fall")?) {
                    (false, None, None) => None,
                    (true, None, None) => Some(Happens::Sudden),
                    (false, Some(lasts), None) => Some(Happens::Blow { lasts }),
                    (false, None, Some(height)) => Some(Happens::Falls { height, down: ["0".into(), "0".into(), "-1".into()] }),
                    _ => return Err("one of --sudden, --blow and --fall at a time".into()),
                };
                let look = value("--look")?;
                match what {
                    Some(what) => studies.iter_mut().for_each(|s| s.event = Some(StudyEvent { what: what.clone(), look: look.clone().unwrap_or_default() })),
                    None if look.is_some() => return Err("--look goes with --sudden, --blow or --fall".into()),
                    None => {}
                }
            }
            if args.iter().any(|a| a == "--calculix") {
                let out = opt(&args, "--calculix").filter(|v| !v.starts_with("--")).ok_or("--calculix needs the file to write, e.g. part.inp")?;
                let [st] = &studies[..] else { return Err("--calculix writes one study, and the document has more; define it with --body, --fixed and --force".into()) };
                if Path::new(&out).exists() && !args.iter().any(|a| a == "--overwrite") {
                    return Err(format!("{out} exists; pass --overwrite to replace it"));
                }
                std::fs::write(&out, construct_io::stress_calculix(&scene, &doc, st)?).map_err(|e| format!("{out}: {e}"))?;
                println!("wrote {out}");
                return Ok(ExitCode::SUCCESS);
            }
            if args.iter().any(|a| a == "--lightest") {
                lightest::run(&args, &scene, &doc, &studies)?;
                return Ok(ExitCode::SUCCESS);
            }
            if let Some(f) = ["--above", "--mill", "--thickest", "--still", "--mirror", "--plate", "--print"].iter().find(|f| args.iter().any(|a| a == *f)) {
                return Err(format!("{f} goes with --lightest"));
            }
            if let Some(v) = opt(&args, "--optimize") {
                let vf: f64 = v.parse::<f64>().map_err(|_| "--optimize needs a volume fraction, e.g. 0.4")?;
                let mut t = construct_fea::Topology { volume_fraction: vf, ..Default::default() };
                if let Some(n) = opt(&args, "--iterations") {
                    t.max_iterations = n.parse().map_err(|_| "--iterations: a count")?;
                }
                let out = opt(&args, "--shape");
                if let Some(o) = &out
                    && Path::new(o).exists()
                    && !args.iter().any(|a| a == "--overwrite")
                {
                    return Err(format!("{o} exists; pass --overwrite to replace it"));
                }
                if let Some(f) = ["--member", "--solid", "--empty", "--threads"].iter().find(|f| args.iter().any(|a| a == *f) && opt(&args, f).is_none_or(|v| v.starts_with("--"))) {
                    return Err(format!("{f} needs a value after it"));
                }
                if let Some(m) = opt(&args, "--member") {
                    let bodies = |flag: &str| opt(&args, flag).map_or(Ok(vec![]), |v| v.split(',').map(|b| b.trim().parse()).collect::<Result<Vec<construct_model::BodyId>, _>>());
                    let mut s = construct_generative::Settings { keep: vf, member: m.parse().map_err(|_| "--member needs a size in mm, e.g. 4")?, ..Default::default() };
                    if let Some(n) = opt(&args, "--iterations") {
                        s.steps = n.parse().map_err(|_| "--iterations: a count")?;
                    }
                    if let Some(n) = opt(&args, "--threads") {
                        s.threads = n.parse().map_err(|_| "--threads: a count")?;
                    }
                    if args.iter().any(|a| a == "--worst") {
                        s.aim = construct_generative::Aim::Worst;
                    }
                    let p = construct_io::optimisation(&scene, &doc, &studies, &bodies("--solid")?, &bodies("--empty")?)?;
                    let r = construct_generative::optimise(&p, &s, &std::sync::atomic::AtomicBool::new(false), &mut |g| {
                        eprint!("\rstep {} of at most {}, {:.1}% kept ", g.step, g.steps, g.kept * 100.0);
                        true
                    })?;
                    eprintln!();
                    let why = if r.why == construct_generative::Why::Settled { "settled" } else { "stopped at the limit" };
                    println!("{} cells, {} steps ({why}); {:.1}% of the volume kept, in {} piece{}", r.density.len(), r.steps, r.kept * 100.0, r.pieces, if r.pieces == 1 { "" } else { "s" });
                    for ((c, v), w) in p.cases.iter().zip(&r.compliance).zip(&r.whole) {
                        println!("  {}: compliance {w:.4} -> {v:.4} N mm", c.name);
                    }
                    if !r.carries() {
                        println!("  the design does not carry this: {:.0}% is too little for members of {} mm; keep more, or allow thinner ones", vf * 100.0, s.member);
                    }
                    println!("  thinnest member, measured to about a cell: {} mm of the {} asked for", (r.thinnest(s.member) * 100.0).round() / 100.0, s.member);
                    println!("stress is not looked at: run a stress study on the finished shape");
                    if let Some(o) = out {
                        std::fs::write(&o, construct_mesh::write_stl_binary(&r.shape(), "Construct shape optimisation")).map_err(|e| e.to_string())?;
                        println!("shape -> {o} (import it as a mesh to model over it)");
                    }
                    return Ok(ExitCode::SUCCESS);
                }
                if let Some(f) = ["--worst", "--solid", "--empty", "--threads"].iter().find(|f| args.iter().any(|a| a == *f)) {
                    return Err(format!("{f} needs --member, the smallest member size in mm"));
                }
                let st = &studies[0];
                let r = construct_io::topology(&scene, &doc, st, &t)?;
                println!(
                    "{}: {} elements, {} iterations{}; compliance {:.4} -> {:.4} N mm",
                    st.name,
                    r.elements.len(),
                    r.iterations,
                    if r.converged { "" } else { " (stopped at the limit)" },
                    r.compliance[0],
                    r.compliance.last().unwrap()
                );
                println!("solid design: {:.1}% of the volume, compliance {:.4} N mm", r.solid_fraction * 100.0, r.solid_compliance);
                if let Some(o) = out {
                    let m = r.shape(0.5);
                    std::fs::write(&o, construct_mesh::write_stl_binary(&m, "Construct topology")).map_err(|e| e.to_string())?;
                    println!("shape -> {o} (import it as a mesh to model over it)");
                }
                return Ok(ExitCode::SUCCESS);
            }
            if let Some(n) = opt(&args, "--buckling") {
                let n: usize = n.parse().map_err(|_| "--buckling needs a count")?;
                for st in &studies {
                    let b = construct_io::buckling(&scene, &doc, st, n)?;
                    println!("{}: {} subspace iterations{}", st.name, b.iterations, if b.converged { "" } else { " (NOT converged)" });
                    for (i, f) in b.factors.iter().enumerate() {
                        println!("  mode {}: load factor {:.3}{}", i + 1, f, if *f < 1.0 { "  (buckles under the loads as given)" } else { "" });
                    }
                }
                return Ok(ExitCode::SUCCESS);
            }
            if let Some(n) = opt(&args, "--modes") {
                let n: usize = n.parse().map_err(|_| "--modes needs a count")?;
                for st in &studies {
                    if st.elements != construct_model::StudyElements::Cubes {
                        println!("{}: on elements that follow the surface", st.name);
                        for (i, f) in construct_io::swings(&scene, &doc, st, n)?.0.iter().enumerate() {
                            println!("  mode {}: {f:.2} Hz", i + 1);
                        }
                        continue;
                    }
                    let m = construct_io::modes(&scene, &doc, st, n)?;
                    println!("{}: {} subspace iterations{}", st.name, m.iterations, if m.converged { "" } else { " (NOT converged)" });
                    for (i, f) in m.frequencies.iter().enumerate() {
                        println!("  mode {}: {:.2} Hz", i + 1, f);
                    }
                }
                return Ok(ExitCode::SUCCESS);
            }
            for st in &studies {
                let r = construct_io::stress_answer(&scene, &doc, st)?;
                println!(
                    "{}: {}, max displacement {:.6} mm, max von Mises {}, safety factor {:.2}{}",
                    st.name,
                    r.made_with(),
                    r.max_displacement,
                    r.highest(),
                    r.safety_factor,
                    if r.converged { "" } else { " (NOT converged)" }
                );
                if let Some(t) = r.plain() {
                    println!("  {t}");
                }
                for (a, b) in r.rows().into_iter() {
                    println!("  {}: {b}", a.to_lowercase());
                }
                for n in &r.notes {
                    println!("  note: {n}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "compare" => {
            // construct compare FILE SCAN [--body N] [--lay anywhere|near|no] [--tolerance MM] [--far MM] [--laid OUT.stl]
            let (p, scan) = (args.get(1).ok_or("missing file")?, args.get(2).ok_or("missing scan (STL, OBJ or 3MF)")?);
            let num = |k: &str| opt(&args, k).map(|v| v.parse::<f64>().map_err(|_| format!("{k}: not a number: {v}"))).transpose();
            let lay = match opt(&args, "--lay").as_deref() {
                None | Some("anywhere") => Some(construct_mesh::compare::Start::Anywhere),
                Some("near") => Some(construct_mesh::compare::Start::Near),
                Some("no") => None,
                Some(v) => return Err(format!("--lay is anywhere, near or no, not {v}")),
            };
            let ask = construct_io::scan::Ask { lay, tolerance: num("--tolerance")?.unwrap_or(0.2), far: num("--far")? };
            let laid = opt(&args, "--laid");
            if let Some(l) = laid.as_ref().filter(|l| Path::new(l).exists() && !args.iter().any(|a| a == "--overwrite")) {
                return Err(format!("{l} exists; pass --overwrite to replace it"));
            }
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            let solids: Vec<_> = scene.bodies.iter().filter(|b| b.visible).collect();
            let body = match opt(&args, "--body") {
                Some(w) => solids.iter().find(|b| b.id.to_string() == w || b.name == w).ok_or(format!("no visible body {w}"))?,
                None if solids.len() == 1 => &solids[0],
                None => return Err(format!("say which body with --body: {}", solids.iter().map(|b| format!("{} ({})", b.id, b.name)).collect::<Vec<_>>().join(", "))),
            }
            .id;
            let file = Path::new(scan).file_name().unwrap_or_default().to_string_lossy();
            let mesh = construct_mesh::read_any(&file, &std::fs::read(scan).map_err(|e| format!("{scan}: {e}"))?).map_err(|e| format!("{scan}: {e}"))?;
            let model = construct_io::scan::fine(&mut e, &doc, body, construct_io::scan::fineness(ask.tolerance))?;
            let a = construct_io::scan::against(&model, &mesh, ask)?;
            a.words().iter().for_each(|l| println!("{l}"));
            if let Some(l) = laid {
                std::fs::write(&l, construct_mesh::write_stl_binary(&a.compared.mesh, "Construct")).map_err(|e| format!("{l}: {e}"))?;
                println!("wrote the scan as it was laid: {l}");
            }
            Ok(ExitCode::SUCCESS)
        }
        "interference" => {
            let p = args.get(1).ok_or("missing file")?;
            let clr = opt(&args, "--clearance").map(|v| v.parse::<f64>().map_err(|_| format!("--clearance: not a number: {v}"))).transpose()?.unwrap_or(0.0);
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            let name = |id: construct_model::BodyId| scene.bodies.iter().find(|b| b.id == id).map(|b| b.name.clone()).unwrap_or_default();
            let found = e.interference(&[], clr)?;
            for x in &found {
                if x.volume > 0.0 {
                    println!("{} and {} overlap by {:.6} mm3", name(x.a), name(x.b), x.volume);
                } else {
                    println!("{} and {} are {:.6} mm apart", name(x.a), name(x.b), x.distance);
                }
            }
            if found.is_empty() {
                println!("no interference{}", if clr > 0.0 { format!(" and no gaps under {clr} mm") } else { String::new() });
            }
            Ok(if found.iter().any(|x| x.volume > 0.0) { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        "motion" => {
            // construct motion FILE PARAM FROM TO [--steps N] [--unit deg|mm] [--clearance MM]
            let p = args.get(1).ok_or("missing file")?;
            let named = opt(&args, "--study");
            let param = args.get(2).ok_or("missing parameter name")?;
            let num = |i: usize, what: &str| -> Result<f64, String> { args.get(i).ok_or(format!("missing {what}"))?.parse::<f64>().map_err(|_| format!("{what}: not a number")) };
            let (from, to) = if named.is_some() { (0.0, 0.0) } else { (num(3, "FROM")?, num(4, "TO")?) };
            let steps: usize = opt(&args, "--steps").map(|v| v.parse().map_err(|_| "--steps: a count")).transpose()?.unwrap_or(10);
            let unit = opt(&args, "--unit").unwrap_or_default();
            let clr = opt(&args, "--clearance").map(|v| v.parse::<f64>().map_err(|_| "--clearance: mm")).transpose()?.unwrap_or(0.0);
            let doc = load(p)?;
            let mut e = engine();
            let study = match &named {
                Some(n) => {
                    let every: u32 = opt(&args, "--every").map(|v| v.parse().map_err(|_| "--every: a count")).transpose()?.unwrap_or(5);
                    let m = doc.motions.iter().find(|m| m.name.eq_ignore_ascii_case(n)).ok_or_else(|| format!("no motion study named {n}"))?;
                    construct_io::play_study(&mut e, &doc, m, every, clr, &mut |_| true)?
                }
                None => construct_io::motion_study(&mut e, &doc, param, from, to, &unit, steps, clr)?,
            };
            let scene = e.recompute(&doc);
            let name = |id: construct_model::BodyId| scene.bodies.iter().find(|b| b.id == id).map(|b| b.name.clone()).unwrap_or_else(|| id.to_string());
            let mut hits = 0;
            for st in &study {
                let mut line = if named.is_some() { format!("{:<12}", st.value) } else { format!("{param} = {:<12}", st.value) };
                if !st.errors.is_empty() {
                    line += &format!(" ERROR {}", st.errors.join("; "));
                } else if st.clashes.is_empty() {
                    line += " clear";
                } else {
                    hits += 1;
                    let parts: Vec<String> = st
                        .clashes
                        .iter()
                        .map(|x| if x.volume > 0.0 { format!("{} x {} overlap {:.3} mm3", name(x.a), name(x.b), x.volume) } else { format!("{} x {} gap {:.3} mm", name(x.a), name(x.b), x.distance) })
                        .collect();
                    line += &format!(" {}", parts.join("; "));
                }
                if !st.warnings.is_empty() {
                    line += &format!("  ({})", st.warnings.join("; "));
                }
                println!("{line}");
            }
            println!("{hits} of {} positions clash", study.len());
            Ok(if hits > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS })
        }
        "cut" => {
            let p = args.get(1).ok_or("missing file")?;
            let out = args.get(2).ok_or("missing output .nc")?;
            if Path::new(out).exists() && !args.iter().any(|a| a == "--force") {
                return Err(format!("{out} exists; pass --force to replace it"));
            }
            let mut c = construct_slice::cam::CutSettings::default();
            let num = |name: &str| -> Result<Option<f64>, String> {
                opt(&args, name).map(|v| v.parse::<f64>().map_err(|_| format!("{name}: not a number: {v}"))).transpose()
            };
            if let Some(v) = num("--kerf")? { c.kerf = v; }
            if let Some(v) = num("--feed")? { c.feed = v; }
            if let Some(v) = num("--power")? { c.power = v; }
            c.z = num("--z")?;
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            if scene.errors() > 0 {
                return Err("the document has feature errors; fix them first".into());
            }
            let mesh = construct_io::print_mesh(&scene);
            let (loops, g, len) = construct_slice::cam::profile_cut(&mesh, &c)?;
            construct_slice::check::cut(&mesh, &c, &g).map_err(|e| format!("not written: {e}"))?;
            std::fs::write(out, g).map_err(|e| format!("{out}: {e}"))?;
            println!("wrote {out}: {} contours, cut length {len:.0} mm, about {:.1} min", loops.len(), len / c.feed);
            for (at, size) in construct_slice::cam::cut_left_out(&mesh, &c, &loops) {
                eprintln!("warning: not cut: {size:.2} mm large at x {:.2}, y {:.2}, too small for this cut", at.x, at.y);
            }
            Ok(ExitCode::SUCCESS)
        }
        "nest" => {
            // construct nest FILE out.nc [--sheet WxH] [--spacing MM] [--kerf MM] [--qty N] [--svg out.svg] [--no-rotate] [--force]
            let p = args.get(1).ok_or("missing file")?;
            let out = args.get(2).ok_or("missing output .nc")?;
            let force = args.iter().any(|a| a == "--force");
            let svg = opt(&args, "--svg");
            for f in std::iter::once(out.clone()).chain(svg.clone()) {
                if Path::new(&f).exists() && !force {
                    return Err(format!("{f} exists; pass --force to replace it"));
                }
            }
            let num = |name: &str| -> Result<Option<f64>, String> {
                opt(&args, name).map(|v| v.parse::<f64>().map_err(|_| format!("{name}: not a number: {v}"))).transpose()
            };
            let mut ns = construct_slice::nest::NestSettings::default();
            if let Some(v) = opt(&args, "--sheet") {
                let (w, h) = v.split_once(['x', 'X']).ok_or("--sheet is WIDTHxHEIGHT in mm")?;
                ns.sheet = [w.trim().parse().map_err(|_| "--sheet width")?, h.trim().parse().map_err(|_| "--sheet height")?];
            }
            if let Some(v) = num("--spacing")? { ns.spacing = v; }
            if args.iter().any(|a| a == "--no-rotate") { ns.rotations = vec![0.0]; }
            let mut c = construct_slice::cam::CutSettings::default();
            if let Some(v) = num("--kerf")? { c.kerf = v; }
            if let Some(v) = num("--feed")? { c.feed = v; }
            let mult = num("--qty")?.unwrap_or(1.0).max(0.0) as usize;
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            if scene.errors() > 0 {
                return Err("the document has feature errors; fix them first".into());
            }
            // one part per BOM row (identical bodies are copies), each laid flat on its widest side
            let mut parts = Vec::new();
            for row in construct_io::bom(&scene, &doc).into_iter().filter(|r| !r.bodies.is_empty()) {
                let meshes = construct_io::scene_meshes(&scene, Some(&row.bodies[..1]), true);
                let mut m = construct_mesh::TriMesh::default();
                for (_, x) in &meshes {
                    let base = m.positions.len() as u32;
                    m.positions.extend_from_slice(&x.positions);
                    m.indices.extend(x.indices.iter().map(|i| i + base));
                }
                if let Some(o) = construct_mesh::best_orientation(&m, 45.0) {
                    m = construct_mesh::rotated(&m, &o);
                }
                parts.push(construct_slice::nest::NestPart { name: row.name.clone(), mesh: m, qty: row.qty as usize * mult });
            }
            let most = match opt(&args, "--sheets") {
                Some(v) => v.parse::<usize>().map_err(|_| format!("--sheets: not a whole number: {v}"))?,
                None => 1,
            };
            let sheets = construct_slice::nest::nest_sheets(&parts, &ns, most)?;
            // the first sheet's files are named as asked, the next ones NAME-2, NAME-3, ...
            let files = |f: &str| -> Vec<std::path::PathBuf> {
                let p = Path::new(f);
                let part = |s: Option<&std::ffi::OsStr>| s.map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                (1..=sheets.len()).map(|i| if i == 1 { p.to_path_buf() } else { p.with_file_name(format!("{}-{i}.{}", part(p.file_stem()), part(p.extension()))) }).collect()
            };
            let (gs, svgs) = (files(out), svg.as_deref().map(files));
            for f in gs.iter().chain(svgs.iter().flatten()) {
                if f.exists() && !force {
                    return Err(format!("{} exists; pass --force to replace it", f.display()));
                }
            }
            for p in &parts {
                for (_, size) in construct_slice::cam::cut_left_out(&p.mesh, &c, &construct_slice::cam::profile_cut(&p.mesh, &c)?.0) {
                    eprintln!("warning: not cut: a hole of {size:.2} mm in {}, too small for this cut", p.name);
                }
            }
            // all of them are checked before the first is written
            let mut programs = Vec::new();
            for (i, n) in sheets.iter().enumerate() {
                let p = construct_slice::nest::nest_gcode(&parts, n, &c)?;
                construct_slice::check::nested(&parts, n, &ns, &c, &p.0).map_err(|e| format!("not written: sheet {}, {e}", i + 1))?;
                programs.push(p);
            }
            for (i, (n, (g, len))) in sheets.iter().zip(programs).enumerate() {
                let write = |f: &Path, t: String| std::fs::write(f, t).map_err(|e| format!("{}: {e}", f.display()));
                write(&gs[i], g)?;
                if let Some(s) = &svgs {
                    write(&s[i], construct_slice::nest::nest_svg(&parts, n, &ns)?)?;
                }
                println!(
                    "wrote {}: {} parts on a {}x{} mm sheet ({:.1}% used), cut length {len:.0} mm, about {:.1} min",
                    gs[i].display(),
                    n.placements.len(),
                    ns.sheet[0],
                    ns.sheet[1],
                    n.utilisation * 100.0,
                    len / c.feed
                );
                for (pi, k) in &n.unplaced {
                    println!("  did not fit: {} x {}", k, parts[*pi].name);
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        "resin" => {
            // construct resin FILE OUT.sl1 [--res WxH] [--pixel MM] [--layer MM] [--exposure S] [--bottom-exposure S] [--bottom-layers N] [--aa N] [--orient auto] [--force]
            let p = args.get(1).ok_or("missing file")?;
            let out = args.get(2).ok_or("missing output .sl1")?;
            if Path::new(out).exists() && !args.iter().any(|a| a == "--force") {
                return Err(format!("{out} exists; pass --force to replace it"));
            }
            let mut r = construct_slice::resin::ResinSettings::default();
            let num = |name: &str| -> Result<Option<f64>, String> { opt(&args, name).map(|v| v.parse::<f64>().map_err(|_| format!("{name}: not a number: {v}"))).transpose() };
            if let Some(v) = opt(&args, "--res") {
                let (a, b) = v.split_once('x').ok_or("--res is WIDTHxHEIGHT in pixels")?;
                r.resolution = [a.parse().map_err(|_| "--res width")?, b.parse().map_err(|_| "--res height")?];
            }
            if let Some(v) = num("--pixel")? { r.pixel = v; }
            if let Some(v) = num("--layer")? { r.layer_height = v; }
            if let Some(v) = num("--exposure")? { r.exposure = v; }
            if let Some(v) = num("--bottom-exposure")? { r.bottom_exposure = v; }
            if let Some(v) = num("--bottom-layers")? { r.bottom_layers = v as u32; }
            if let Some(v) = num("--aa")? { r.supersample = v as u32; }
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            if scene.errors() > 0 {
                return Err("the document has feature errors; fix them first".into());
            }
            let mut mesh = construct_io::print_mesh(&scene);
            if opt(&args, "--orient").as_deref() == Some("auto") {
                if let Some(o) = construct_mesh::best_orientation(&mesh, 45.0) {
                    mesh = construct_mesh::rotated(&mesh, &o);
                }
            }
            let job = construct_slice::resin::slice(&mesh, &r)?;
            let name = Path::new(p).file_stem().and_then(|s| s.to_str()).unwrap_or("construct");
            std::fs::write(out, construct_slice::resin::write_zip(&job, name)?).map_err(|e| e.to_string())?;
            println!("{} layers of {}x{} px, {:.2} ml of resin, about {:.0} min -> {out}", job.layers.len(), r.resolution[0], r.resolution[1], job.volume_ml, job.print_seconds / 60.0);
            if let Some(t) = &job.inside_text {
                eprintln!("warning: {t}");
            }
            Ok(ExitCode::SUCCESS)
        }
        "turn" => {
            // construct turn FILE OUT.nc [--axis x|y|z] [--stock D] [--doc MM] [--allowance MM] [--plunge DEG] [--nose MM] [--rpm N] [--force]
            let p = args.get(1).ok_or("missing file")?;
            let out = args.get(2).ok_or("missing output .nc")?;
            if Path::new(out).exists() && !args.iter().any(|a| a == "--force") {
                return Err(format!("{out} exists; pass --force to replace it"));
            }
            let mut t = construct_slice::turn::TurnSettings::default();
            let num = |name: &str| -> Result<Option<f64>, String> { opt(&args, name).map(|v| v.parse::<f64>().map_err(|_| format!("{name}: not a number: {v}"))).transpose() };
            if let Some(v) = num("--stock")? { t.stock_diameter = v; }
            if let Some(v) = num("--doc")? { t.depth_of_cut = v; }
            if let Some(v) = num("--allowance")? { t.allowance = v; }
            if let Some(v) = num("--plunge")? { t.max_plunge_angle = v; }
            if let Some(v) = num("--rpm")? { t.spindle_rpm = v; }
            if let Some(v) = num("--nose")? { t.nose_radius = v; }
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            if scene.errors() > 0 {
                return Err("the document has feature errors; fix them first".into());
            }
            let mut mesh = construct_io::print_mesh(&scene);
            // the spindle axis becomes z, through the middle of the part's box
            let axis = opt(&args, "--axis").unwrap_or_else(|| "z".into());
            for v in mesh.positions.iter_mut() {
                *v = match axis.as_str() {
                    "z" => *v,
                    "x" => [v[1], v[2], v[0]],
                    "y" => [v[2], v[0], v[1]],
                    o => return Err(format!("--axis: x, y or z, not {o}")),
                };
            }
            let (lo, hi) = mesh.positions.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(l, h), p| ([l[0].min(p[0]), l[1].min(p[1])], [h[0].max(p[0]), h[1].max(p[1])]));
            let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
            for v in mesh.positions.iter_mut() {
                v[0] -= c[0];
                v[1] -= c[1];
            }
            let path = construct_slice::turn::plan(&mesh, &t)?;
            let g = construct_slice::turn::gcode(&path);
            construct_slice::check::turned(&path, &g).map_err(|e| format!("not written: {e}"))?;
            std::fs::write(out, g).map_err(|e| e.to_string())?;
            let filled = path.unreached();
            println!(
                "stock Ø{:.2}, {} roughing passes, finish {} points{} -> {out}",
                path.stock_radius * 2.0,
                path.rough.len(),
                path.finish.len(),
                if filled > 0.0 { format!("; {filled:.1} mm of recess the tool cannot dive into at {}°", t.max_plunge_angle) } else { String::new() }
            );
            Ok(ExitCode::SUCCESS)
        }
        "finish" => {
            // construct finish FILE OUT.nc [--cutter ball|flat] [--tool D] [--stepover MM] [--step MM] [--along-y] [--margin MM] [--floor Z] [--tolerance MM] [--rpm] [--feed] [--force]
            let p = args.get(1).ok_or("missing file")?;
            let out = args.get(2).ok_or("missing output .nc")?;
            if Path::new(out).exists() && !args.iter().any(|a| a == "--force") {
                return Err(format!("{out} exists; pass --force to replace it"));
            }
            use construct_slice::cam3d::{Cutter, Finish3d};
            let mut f = Finish3d::default();
            let num = |name: &str| -> Result<Option<f64>, String> { opt(&args, name).map(|v| v.parse::<f64>().map_err(|_| format!("{name}: not a number: {v}"))).transpose() };
            f.cutter = match opt(&args, "--cutter").as_deref() {
                None | Some("ball") => Cutter::Ball,
                Some("flat") => Cutter::Flat,
                Some(o) => return Err(format!("--cutter: ball or flat, not {o}")),
            };
            if let Some(v) = num("--tool")? { f.diameter = v; }
            if let Some(v) = num("--stepover")? { f.stepover = v; }
            if let Some(v) = num("--step")? { f.step = v; }
            if let Some(v) = num("--margin")? { f.margin = v; }
            if let Some(v) = num("--floor")? { f.floor = v; }
            if let Some(v) = num("--tolerance")? { f.tolerance = v; }
            if let Some(v) = num("--rpm")? { f.spindle_rpm = v; }
            if let Some(v) = num("--feed")? { f.feed = v; }
            f.along_y = args.iter().any(|a| a == "--along-y");
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            if scene.errors() > 0 {
                return Err("the document has feature errors; fix them first".into());
            }
            let mesh = construct_io::print_mesh(&scene);
            let path = construct_slice::cam3d::finish(&mesh, &f)?;
            let (g, len) = construct_slice::cam3d::finish_gcode(&path);
            construct_slice::check::finished(&mesh, &path, &g).map_err(|e| format!("not written: {e}"))?;
            std::fs::write(out, g).map_err(|e| e.to_string())?;
            let pts: usize = path.lines.iter().map(|l| l.len()).sum();
            println!("{} lines, {} points, {:.0} mm of cutting (about {:.1} min) -> {out}", path.lines.len(), pts, len, len / f.feed);
            Ok(ExitCode::SUCCESS)
        }
        "mill" => {
            let p = args.get(1).ok_or("missing file")?;
            let out = args.get(2).ok_or("missing output .nc")?;
            if Path::new(out).exists() && !args.iter().any(|a| a == "--force") {
                return Err(format!("{out} exists; pass --force to replace it"));
            }
            let sheet = opt(&args, "--sheet");
            if let Some(h) = &sheet {
                if h == out {
                    return Err("--sheet: give the setup sheet another name than the G-code".into());
                }
                if Path::new(h).exists() && !args.iter().any(|a| a == "--force") {
                    return Err(format!("{h} exists; pass --force to replace it"));
                }
            }
            if let Some(name) = opt(&args, "--setup") {
                return mill_setup(p, out, &name, sheet.as_deref(), &args);
            }
            let mut m = construct_slice::cam::MillSettings::default();
            let num = |name: &str| -> Result<Option<f64>, String> {
                opt(&args, name).map(|v| v.parse::<f64>().map_err(|_| format!("{name}: not a number: {v}"))).transpose()
            };
            // a library cutter, and speeds and feeds for a workpiece material, first; explicit
            // numbers after override them
            let mut tool_number = 1;
            let mut cutter = None;
            if let Some(name) = opt(&args, "--tool-name") {
                let lib = construct_slice::tools::load_library(&tool_library_path())?;
                let t = lib.iter().find(|t| t.name.eq_ignore_ascii_case(&name)).ok_or_else(|| {
                    format!("no tool named {name}; the library has: {}", lib.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", "))
                })?;
                m.tool = t.cam_tool();
                tool_number = t.number;
                cutter = Some((t.number, t.name.clone()));
                if let Some(mat) = opt(&args, "--material") {
                    let max = num("--max-rpm")?.unwrap_or(24000.0);
                    let sf = construct_slice::tools::speeds_feeds(t, &mat, max).ok_or_else(|| {
                        format!("unknown material {mat}; one of: {}", construct_slice::tools::WORK_MATERIALS.iter().map(|m| m.0).collect::<Vec<_>>().join(", "))
                    })?;
                    m.spindle_rpm = sf.rpm;
                    m.feed = sf.feed;
                    m.plunge_feed = sf.plunge;
                    m.stepdown = sf.stepdown;
                    if sf.stepover > 0.0 {
                        m.stepover = sf.stepover;
                    }
                    println!("{} in {mat}: {:.0} rpm{}, feed {:.0} mm/min, plunge {:.0}, depth of cut {} mm (starting values)", t.name, sf.rpm, if sf.rpm_limited { " (spindle limit)" } else { "" }, sf.feed, sf.plunge, sf.stepdown);
                }
            } else if opt(&args, "--material").is_some() {
                return Err("--material needs --tool-name".into());
            }
            let (post, mine) = the_post(&args)?;
            if let Some(v) = num("--tool")? { m.tool.diameter = v; }
            if let Some(v) = num("--flute")? { m.tool.flute_length = v; }
            if let Some(v) = num("--stepover")? { m.stepover = v / 100.0; }
            if let Some(v) = num("--stepdown")? { m.stepdown = v; }
            if let Some(v) = num("--allowance")? { m.allowance = v; }
            if let Some(v) = num("--drill")? { m.drill_max_diameter = v; }
            if let Some(v) = num("--rpm")? { m.spindle_rpm = v; }
            if let Some(v) = num("--feed")? { m.feed = v; }
            m.finish = !args.iter().any(|a| a == "--no-finish");
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            if scene.errors() > 0 {
                return Err("the document has feature errors; fix them first".into());
            }
            let mesh = construct_io::print_mesh(&scene);
            let tp = construct_slice::cam::plan(&mesh, &m)?;
            let (g, st) = construct_slice::cam::mill_gcode(&tp);
            let g = construct_slice::tools::post_process(&g, post, tool_number);
            // the program as it will be written, followed as the machine would
            let sim = construct_slice::cam::check(&mesh, &tp, &g)?;
            if let Some(why) = sim.fault() {
                return Err(format!("not written, as it must not be run: {why}"));
            }
            let mut simulation = None;
            if !args.iter().any(|a| a == "--no-sim") {
                println!(
                    "simulated: {:.0} mm3 removed; {}; material left on the part up to {:.3} mm (mean {:.3}); of what this cutter can reach {:.0} mm3 left, up to {:.3} mm",
                    sim.removed_volume,
                    if sim.gouged_cells == 0 { "no gouges".to_string() } else { format!("GOUGES in {} cells, up to {:.3} mm deep", sim.gouged_cells, sim.max_gouge) },
                    sim.max_rest,
                    sim.mean_rest,
                    sim.uncut_volume,
                    sim.max_uncut
                );
                simulation = Some(sim);
            }
            let label = mine.as_ref().map_or(post.label(), |p| &p.name);
            let used = Named { number: tool_number, name: cutter.as_ref().map(|c| c.1.to_string()).unwrap_or_default(), diameter: m.tool.diameter };
            let g = match &mine {
                Some(o) => o.write(&g, &doc.meta.name, &[used])?,
                None => g,
            };
            std::fs::write(out, g).map_err(|e| format!("{out}: {e}"))?;
            println!(
                "wrote {out} ({} post): {} passes, {} holes drilled, cutting {:.0} mm, about {:.1} min",
                label,
                tp.passes.len(),
                tp.holes.len(),
                st.cutting_length,
                st.time_min
            );
            if let Some(t) = tp.comes_loose() {
                eprintln!("warning: {t}");
            }
            if tp.narrow > 0 {
                eprintln!("warning: {} hole{} narrower than the {} mm tool: not drilled", tp.narrow, if tp.narrow == 1 { " is" } else { "s are" }, m.tool.diameter);
            }
            if let Some(h) = sheet {
                // a cutter changed by hand is no longer the library's
                let own = ["--tool", "--flute"].iter().any(|f| opt(&args, f).is_some());
                let job = construct_slice::sheet::Job { design: &doc.meta.name, cutter: cutter.as_ref().filter(|_| !own).map(|c| (c.0, c.1.as_str())), post: label, simulation: simulation.as_ref() };
                std::fs::write(&h, construct_slice::sheet::setup_sheet(&tp, &st, &job)).map_err(|e| format!("{h}: {e}"))?;
                println!("wrote {h} (setup sheet)");
            }
            Ok(ExitCode::SUCCESS)
        }
        "send" => {
            use construct_io::printer::{self, NotSent, Printer, PrinterKind};
            let file = args.get(1).ok_or("missing file")?;
            let address = opt(&args, "--to").ok_or("--to HOST[:PORT] says where the printer is")?;
            let kind = match opt(&args, "--kind").as_deref() {
                Some("octoprint") | None => PrinterKind::OctoPrint,
                Some("klipper" | "moonraker") => PrinterKind::Moonraker,
                Some("prusalink") => PrinterKind::PrusaLink,
                Some(k) => return Err(format!("--kind is octoprint, klipper or prusalink, not {k}")),
            };
            // not on the command line, where other programs can read it
            let key = std::env::var("CONSTRUCT_PRINTER_KEY").unwrap_or_default();
            let p = Printer { name: String::new(), kind, address, key };
            let stop = std::sync::atomic::AtomicBool::new(false);
            println!("{}", printer::hello(&p, &stop).map_err(|e| e.to_string())?);
            let text = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let name = printer::file_name(&Path::new(file).file_stem().unwrap_or_default().to_string_lossy());
            let has = |a: &str| args.iter().any(|x| x == a);
            match printer::send(&p, &name, &text, has("--start"), has("--force"), &Default::default(), &stop) {
                Ok(said) => {
                    println!("{said}");
                    Ok(ExitCode::SUCCESS)
                }
                Err(NotSent::Exists) => Err(format!("{name} is on the printer already; pass --force to replace it")),
                Err(e) => Err(e.to_string()),
            }
        }
        "slice" => {
            let p = args.get(1).ok_or("missing file")?;
            let out = args.get(2).ok_or("missing output .gcode")?;
            if Path::new(out).exists() && !args.iter().any(|a| a == "--force") {
                return Err(format!("{out} exists; pass --force to replace it"));
            }
            let mut s = construct_slice::Settings::default();
            let num = |name: &str| -> Result<Option<f64>, String> {
                opt(&args, name).map(|v| v.parse::<f64>().map_err(|_| format!("{name}: not a number: {v}"))).transpose()
            };
            if let Some(v) = num("--layer")? { s.layer_height = v; s.first_layer_height = v.max(0.2); }
            if let Some(v) = num("--width")? { s.line_width = v; }
            if let Some(v) = num("--perimeters")? { s.perimeters = v as usize; }
            if let Some(v) = num("--infill")? { s.infill_density = v / 100.0; }
            if let Some(v) = num("--brim")? { s.brim = v; }
            if let Some(v) = opt(&args, "--skirt") { s.skirt = v.parse().map_err(|_| format!("--skirt: not a whole number: {v}"))?; }
            s.pattern = match opt(&args, "--pattern").as_deref() {
                None | Some("lines") => construct_slice::Pattern::Lines,
                Some("grid") => construct_slice::Pattern::Grid,
                Some("gyroid") => construct_slice::Pattern::Gyroid,
                Some(v) => return Err(format!("--pattern is lines, grid or gyroid, not {v}")),
            };
            if let Some(v) = num("--nozzle")? { s.nozzle_temp = v; }
            if let Some(v) = num("--bed-temp")? { s.bed_temp = v; }
            if let Some(b) = opt(&args, "--bed") {
                let (w, h) = b.split_once('x').ok_or("--bed is like 220x220")?;
                s.bed = [w.parse().map_err(|_| "bad --bed")?, h.parse().map_err(|_| "bad --bed")?];
            }
            s.support_trees = args.iter().any(|a| a == "--support-trees");
            s.supports = s.support_trees || args.iter().any(|a| a == "--supports");
            let boxes = |flag: &str| -> Result<Vec<construct_slice::SupportBox>, String> {
                let mut out = Vec::new();
                for (i, _) in args.iter().enumerate().filter(|(_, a)| *a == flag) {
                    let v = args.get(i + 1).ok_or(format!("{flag} needs X,Y,Z,X,Y,Z"))?;
                    let n: Result<Vec<f64>, _> = v.split(',').map(|x| x.trim().parse::<f64>()).collect();
                    match n.as_deref() {
                        Ok(&[a, b, c, d, e, f]) => out.push(construct_slice::SupportBox { min: [a, b, c], max: [d, e, f] }),
                        _ => return Err(format!("{flag} takes two corners, the lowest first: X,Y,Z,X,Y,Z, not {v}")),
                    }
                }
                Ok(out)
            };
            s.blockers = boxes("--no-support-in")?;
            s.enforcers = boxes("--support-in")?;
            let count = |flag: &str| opt(&args, flag).map(|v| v.parse::<usize>().map_err(|_| format!("{flag}: not a whole number: {v}"))).transpose();
            if let Some(v) = num("--support-spacing")? { s.support_spacing = v; }
            if let Some(v) = count("--support-interface")? { s.support_interface_layers = v; }
            if let Some(v) = num("--support-interface-spacing")? { s.support_interface_spacing = v; }
            if let Some(v) = count("--support-gap")? { s.support_z_gap = v; }
            let doc = load(p)?;
            let mut e = engine();
            let scene = e.recompute(&doc);
            if scene.errors() > 0 {
                return Err("the document has feature errors; fix them before slicing".into());
            }
            let mut mesh = construct_io::print_mesh(&scene);
            let orient = opt(&args, "--orient").as_deref() == Some("auto");
            if args.iter().any(|a| a == "--arrange") {
                let mut ps = construct_slice::plate::PlateSettings { orient, ..Default::default() };
                if let Some(v) = opt(&args, "--copies") { ps.copies = v.parse().map_err(|_| format!("--copies: not a whole number: {v}"))?; }
                if let Some(v) = num("--gap")? { ps.gap = v; }
                let plate = construct_slice::plate::arrange(&construct_io::scene_meshes(&scene, None, true), &s, &ps)?;
                println!("{} parts on the {} x {} mm bed", plate.parts.len(), s.bed[0], s.bed[1]);
                mesh = plate.mesh;
            } else if orient {
                let o = construct_mesh::best_orientation(&mesh, 45.0).ok_or("nothing to orient")?;
                println!(
                    "orientation: model direction ({:.3}, {:.3}, {:.3}) down; {:.1} mm2 needs support, {:.1} mm2 on the bed, {:.2} mm tall",
                    o.down.x, o.down.y, o.down.z, o.overhang_area, o.base_area, o.height
                );
                mesh = construct_mesh::rotated(&mesh, &o);
            }
            let sl = construct_slice::slice(&mesh, &s)?;
            let (g, st) = construct_slice::gcode(&sl);
            std::fs::write(out, g).map_err(|e| format!("{out}: {e}"))?;
            println!(
                "wrote {out}: {} layers, {:.2} m of filament ({:.2} cm3), about {:.0} min",
                st.layers,
                st.filament_length / 1000.0,
                st.volume / 1000.0,
                st.time / 60.0
            );
            for t in sl.left_out_text().iter().chain(&sl.inside_text) {
                eprintln!("warning: {t}");
            }
            Ok(ExitCode::SUCCESS)
        }
        "mcp" => {
            mcp::serve(engine()).map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
                "help" | "--help" | "-h" => {
            print!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        "new" => {
            let p = args.get(1).ok_or("missing file")?;
            if Path::new(p).exists() {
                return Err(format!("{p} already exists; refusing to overwrite"));
            }
            let name = opt(&args, "--name").unwrap_or_else(|| {
                Path::new(p)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or("Untitled".into())
            });
            save(&Document::new(&name), p)?;
            println!("created {p}");
            Ok(ExitCode::SUCCESS)
        }
        "versions" => {
            use construct_io::versions;
            let p = Path::new(args.get(1).ok_or("missing file")?);
            let v = if let Some(i) = args.iter().position(|a| a == "--name") {
                let id = args.get(i + 1).and_then(|n| n.parse().ok()).ok_or("--name needs a version number and a name")?;
                versions::name(p, id, args.get(i + 2).ok_or("--name needs a version number and a name")?)
            } else if let Some(rev) = opt(&args, "--release") {
                let id = match opt(&args, "--version") {
                    Some(n) => n.parse().map_err(|_| "--version needs a number")?,
                    None => versions::list(p).map_err(|e| format!("{}: {e}", p.display()))?.last().ok_or("no versions kept yet: each save adds one")?.id,
                };
                let told = |k: &str| opt(&args, k).unwrap_or_default();
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                versions::release(p, id, construct_drawing::Revision { rev, what: told("--what"), by: told("--by"), date: versions::date(now)[..10].into() })
            } else if args.iter().any(|a| a == "--take-back") {
                versions::take_back(p)
            } else if args.iter().any(|a| a == "--clear") {
                versions::clear(p)
            } else {
                versions::list(p)
            }
            .map_err(|e| format!("{}: {e}", p.display()))?;
            let mut before: Option<Document> = None;
            for x in &v {
                println!("{:>4}  {}  {}", x.id, versions::date(x.saved), x.name);
                if let Some(r) = &x.release {
                    println!("        released as revision {} on {}{}{}", r.rev, r.date, if r.by.is_empty() { String::new() } else { format!(" by {}", r.by) }, if r.what.is_empty() { String::new() } else { format!(": {}", r.what) });
                }
                let d = x.design().map_err(|e| e.to_string())?;
                for l in before.iter().flat_map(|b| versions::changes(b, &d)) {
                    println!("        {l}");
                }
                before = Some(d);
            }
            if v.is_empty() {
                println!("no versions kept yet: each save adds one");
            }
            Ok(ExitCode::SUCCESS)
        }
        "restore" => {
            let p = args.get(1).ok_or("missing file")?;
            let id: u32 = args.get(2).and_then(|n| n.parse().ok()).ok_or("missing version number")?;
            let out = args.get(3).ok_or("missing output file")?;
            if Path::new(out).exists() {
                return Err(format!("{out} already exists; refusing to overwrite"));
            }
            let v = construct_io::versions::list(Path::new(p)).map_err(|e| format!("{p}: {e}"))?;
            let v = v.iter().find(|v| v.id == id).ok_or_else(|| format!("{p} has no version {id}"))?;
            save(&v.design().map_err(|e| e.to_string())?, out)?;
            println!("version {id} written to {out}");
            Ok(ExitCode::SUCCESS)
        }
        "info" | "check" => {
            let p = args.get(1).ok_or("missing file")?;
            let doc = load(p)?;
            let scene = engine().recompute(&doc);
            report(&doc, &scene);
            if args.iter().any(|a| a == "--faces") {
                // each face's name with its centre and normal (area-weighted over its triangles)
                for b in &scene.bodies {
                    println!("faces of {}:", b.id);
                    for (fi, name) in b.face_names.iter().enumerate() {
                        let (mut c, mut n, mut area) = (glam::DVec3::ZERO, glam::DVec3::ZERO, 0.0);
                        for (t, tri) in b.mesh.indices.chunks_exact(3).enumerate() {
                            if b.mesh.tri_face[t] as usize != fi {
                                continue;
                            }
                            let p = |i: u32| glam::DVec3::from(b.mesh.positions[i as usize].map(|v| v as f64));
                            let (p0, p1, p2) = (p(tri[0]), p(tri[1]), p(tri[2]));
                            let cr = (p1 - p0).cross(p2 - p0);
                            let a = cr.length() / 2.0;
                            c += (p0 + p1 + p2) / 3.0 * a;
                            n += cr;
                            area += a;
                        }
                        if area > 0.0 {
                            let n = n.normalize_or_zero();
                            println!("  {name:<24} centre [{:.3} {:.3} {:.3}]  normal [{:.3} {:.3} {:.3}]  area {area:.3}", c.x / area, c.y / area, c.z / area, n.x, n.y, n.z);
                        }
                    }
                }
            }
            if cmd == "check" {
                let deg: f64 = opt(&args, "--overhang")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(45.0);
                println!("print check (overhang limit {deg}°):");
                for b in &scene.bodies {
                    let m = construct_mesh::TriMesh {
                        positions: b.mesh.positions.clone(),
                        indices: b.mesh.indices.clone(),
                    };
                    let a = construct_mesh::analyse(&m, deg);
                    println!(
                        "  {:<12} watertight {}  consistent {}  shells {}  overhang area {:.1} mm2  {}",
                        b.name,
                        a.watertight(),
                        a.inconsistent_edges == 0,
                        a.components,
                        a.overhang_area,
                        if a.printable() {
                            "PRINTABLE"
                        } else {
                            "NOT PRINTABLE"
                        }
                    );
                }
                let bad = scene.errors() > 0 || scene.bodies.iter().any(|b| !b.problems.is_empty());
                return Ok(if bad {
                    ExitCode::from(1)
                } else {
                    ExitCode::SUCCESS
                });
            }
            Ok(ExitCode::SUCCESS)
        }
        "set" => {
            let p = args.get(1).ok_or("missing file")?;
            let mut doc = load(p)?;
            let mut h = History::new();
            for kv in &args[2..] {
                let (k, v) = kv
                    .split_once('=')
                    .ok_or_else(|| format!("expected NAME=EXPR, got {kv}"))?;
                let comment = doc
                    .params
                    .get(k.trim())
                    .map(|p| p.comment.clone())
                    .unwrap_or_default();
                h.apply(
                    &mut doc,
                    &Command::SetParam {
                        name: k.trim().into(),
                        expr: v.trim().into(),
                        comment,
                    },
                )
                .map_err(|e| e.to_string())?;
            }
            let scene = engine().recompute(&doc);
            report(&doc, &scene);
            save(&doc, p)?;
            Ok(if scene.errors() > 0 {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            })
        }
        "run" => {
            let p = args.get(1).ok_or("missing file")?;
            let script = args.get(2).ok_or("missing script")?;
            let mut doc = if Path::new(p).exists() {
                load(p)?
            } else {
                Document::new(
                    Path::new(p)
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .as_deref()
                        .unwrap_or("Untitled"),
                )
            };
            // a bare command list, or an add-in with inputs (--input NAME=VALUE, repeatable)
            let rhai = Path::new(script).extension().is_some_and(|x| x.eq_ignore_ascii_case("rhai"));
            let name = Path::new(script).file_stem().unwrap_or_default().to_string_lossy();
            let program = rhai.then(|| construct_script::read_file(Path::new(script)).and_then(|t| construct_script::Script::parse(&t, &name))).transpose().map_err(|e| format!("{script}: {e}"))?;
            let addin = (!rhai).then(|| construct_io::addin::AddIn::load(Path::new(script))).transpose().map_err(|e| format!("{script}: {e}"))?;
            let names: Vec<&str> = program.iter().flat_map(|p| &p.inputs).map(|i| i.name.as_str()).chain(addin.iter().flat_map(|a| &a.inputs).map(|i| i.name.as_str())).collect();
            let mut vals = program.as_ref().map(|p| p.defaults()).or(addin.as_ref().map(|a| a.defaults())).unwrap_or_default();
            for (i, a) in args.iter().enumerate() {
                if a == "--input" {
                    let kv = args.get(i + 1).ok_or("--input needs NAME=VALUE")?;
                    let (k, v) = kv.split_once('=').ok_or("--input needs NAME=VALUE")?;
                    let at = names.iter().position(|x| *x == k).ok_or_else(|| format!("{script} has no input {k}"))?;
                    vals[at] = v.to_string();
                }
            }
            // steps may come to more triangles than it takes a tick for in the app
            let large = args.iter().any(|a| a == "--large");
            let mut cmds: Vec<Command> = match (&program, &addin) {
                (Some(p), _) => {
                    // as it is made there, so it has to be allowed there
                    let make = move || {
                        let mut e = engine();
                        e.large = large;
                        e
                    };
                    let done = p.run(&vals, &doc, make, &Default::default());
                    let said = done.as_ref().map_or_else(|e| &e.printed, |d| &d.printed);
                    said.iter().for_each(|l| println!("{l}"));
                    done.map_err(|e| format!("{script}: {e} (nothing changed)"))?.commands
                }
                (_, Some(a)) => a.commands(&vals).map_err(|e| format!("{script}: {e}"))?,
                _ => vec![],
            };
            if large {
                cmds.iter_mut().for_each(Command::allow_large);
            }
            let mut h = History::new();
            h.apply_all(&mut doc, "script", &cmds)
                .map_err(|e| format!("script refused, nothing changed: {e}"))?;
            let scene = engine().recompute(&doc);
            report(&doc, &scene);
            let out = opt(&args, "-o").unwrap_or_else(|| p.clone());
            save(&doc, &out)?;
            println!("saved {out}");
            Ok(if scene.errors() > 0 {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            })
        }
        "import" => {
            let p = args.get(1).ok_or("missing file")?;
            let input = args.get(2).ok_or("missing input")?;
            let mut doc = load(p)?;
            let cmds = construct_io::import_commands_into(&doc, &PathBuf::from(input))?;
            let mut h = History::new();
            h.apply_all(&mut doc, "import", &cmds).map_err(|e| e.to_string())?;
            let scene = engine().recompute(&doc);
            report(&doc, &scene);
            if let Some(o) = scene.offered.as_ref().filter(|o| doc.features.last().is_some_and(|f| f.id == o.feature)) {
                let callouts = doc.callouts.iter().chain(&o.callouts).cloned().collect();
                h.apply(&mut doc, &Command::SetCallouts { callouts }).map_err(|e| e.to_string())?;
                println!("annotations: {}", o.callouts.len());
                o.left.iter().for_each(|l| eprintln!("not taken over: {l}"));
            }
            save(&doc, p)?;
            Ok(if scene.errors() > 0 {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            })
        }
        "export" => {
            let p = args.get(1).ok_or("missing file")?;
            let out = args.get(2).ok_or("missing output")?;
            let mut fmt = ExportFormat::from_path(Path::new(out))
                .ok_or("unknown export format (use .stl .obj .3mf .step .iges)")?;
            if fmt == ExportFormat::StlBinary && args.iter().any(|a| a == "--ascii") {
                fmt = ExportFormat::StlAscii;
            }
            let doc = load(p)?;
            let mut e = engine();
            if let Some(c) = opt(&args, "--chord").and_then(|s| s.parse::<f64>().ok()) {
                e.quality.chord = c;
            }
            let scene = e.recompute(&doc);
            if scene.errors() > 0 {
                eprintln!(
                    "warning: the model has {} feature error(s); exporting what computed",
                    scene.errors()
                );
            }
            let (bytes, left) = construct_io::export_noted(&mut e, &scene, &doc, None, fmt)?;
            left.iter().for_each(|l| eprintln!("not in the file: {l}"));
            if Path::new(out).exists() {
                return Err(format!(
                    "{out} already exists; refusing to overwrite (delete it first)"
                ));
            }
            std::fs::write(out, &bytes).map_err(|e| format!("{out}: {e}"))?;
            println!("wrote {out} ({} bytes)", bytes.len());
            Ok(ExitCode::SUCCESS)
        }
        "bench" => {
            let n: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(5);
            bench(n);
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command '{other}'\n\n{USAGE}")),
    }));
    match r {
        Ok(c) => c,
        Err(e) => fail(e),
    }
}

/// The machine a milling program is for: a family, or a post of one's own from a file.
fn the_post(args: &[String]) -> Result<(construct_slice::tools::Post, Option<OwnPost>), String> {
    let Some(f) = opt(args, "--post-file") else {
        let post = match opt(args, "--post") {
            Some(v) => construct_slice::tools::Post::parse(&v).ok_or("--post is generic, grbl, linuxcnc or fanuc")?,
            None => construct_slice::tools::Post::Generic,
        };
        return Ok((post, None));
    };
    if opt(args, "--post").is_some() {
        return Err("--post-file says itself which family it is based on: leave --post out".into());
    }
    let text = std::fs::read_to_string(&f).map_err(|e| format!("{f}: {e}"))?;
    let own: OwnPost = serde_json::from_str(&text).map_err(|e| format!("{f}: {e}"))?;
    own.check().map_err(|e| format!("{f}: {e}"))?;
    Ok((own.base, Some(own)))
}

/// Benchmarks: full and incremental recompute of a parametric part with N drilled holes.
/// Writes the programs of a milling setup kept in the design, and its sheet.
fn mill_setup(p: &str, out: &str, name: &str, sheet: Option<&str>, args: &[String]) -> Result<ExitCode, String> {
    // what the setup says is not to be thought changed from here
    if let Some(a) = args.iter().find(|a| a.starts_with("--") && !["--setup", "--post", "--post-file", "--sheet", "--force"].contains(&a.as_str())) {
        return Err(format!("{a} does not go with --setup: the setup in the design says that"));
    }
    let (post, mine) = the_post(args)?;
    let doc = load(p)?;
    let mut e = engine();
    let scene = e.recompute(&doc);
    let m = construct_io::milling::job(&doc, &scene, &mut e, name)?.work(post).map_err(|e| format!("not written: {e}"))?;
    let files = construct_io::milling::file_names(Path::new(out), m.work.programs.len());
    if !args.iter().any(|a| a == "--force")
        && let Some(f) = files.iter().find(|f| f.exists())
    {
        return Err(format!("{} exists; pass --force to replace it", f.display()));
    }
    println!("{}: zero, G{}, is {}; up is {}", m.name, m.wcs, m.zero, m.up);
    for (d, o) in m.work.done.iter().map(|d| (d, &m.operations[d.op])) {
        println!("  {}: T{} {}, cutting {:.0} mm, about {:.1} min", o.name, o.cutter.number, o.cutter.name, d.stats.length, d.stats.time_min);
        d.load().iter().for_each(|l| println!("    even load: {l}"));
        d.notes.iter().for_each(|n| println!("    check: {n}"));
    }
    println!("followed: nothing cuts into the part; up to {:.3} mm of material left on it", m.work.left.rest);
    let label = mine.as_ref().map_or(post.label(), |p| &p.name);
    let used: Vec<Named> = m.operations.iter().map(|o| Named { number: o.cutter.number, name: o.cutter.name.clone(), diameter: o.cutter.diameter }).collect();
    let texts = m.work.programs.iter().map(|p| mine.as_ref().map_or(Ok(p.text.clone()), |o| o.write(&p.text, &doc.meta.name, &used))).collect::<Result<Vec<_>, _>>()?;
    for (f, t) in files.iter().zip(&texts) {
        std::fs::write(f, t).map_err(|e| format!("{}: {e}", f.display()))?;
        println!("wrote {} ({label} post)", f.display());
    }
    if let Some(h) = sheet {
        let names: Vec<String> = files.iter().map(|f| f.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect();
        std::fs::write(h, m.sheet(&doc.meta.name, label, &names)).map_err(|e| format!("{h}: {e}"))?;
        println!("wrote {h} (setup sheet)");
    }
    Ok(ExitCode::SUCCESS)
}

fn bench(runs: usize) {
    use construct_model::*;
    fn part(holes: usize, width: f64) -> Document {
        let mut doc = Document::new("bench");
        let mut h = History::new();
        h.apply(
            &mut doc,
            &Command::SetParam {
                name: "w".into(),
                expr: format!("{width} mm"),
                comment: String::new(),
            },
        )
        .unwrap();
        let b = h
            .apply(
                &mut doc,
                &Command::AddFeature {
                    name: None,
                    kind: FeatureKind::Primitive {
                        kind: PrimitiveKind::Box {
                            x: "200".into(),
                            y: "w".into(),
                            z: "10".into(),
                        },
                        plane: PlaneRef::Origin(OriginPlane::XY),
                        origin: ["0".into(), "0".into(), "0".into()],
                        op: BodyOp::NewBody,
                        targets: vec![],
                    },
                    index: None,
                },
            )
            .unwrap()
            .feature
            .unwrap();
        let body = BodyId(b, 0);
        for i in 0..holes {
            let x = 10.0 + (i % 18) as f64 * 10.0;
            let y = 10.0 + (i / 18) as f64 * 10.0;
            h.apply(
                &mut doc,
                &Command::AddFeature {
                    name: None,
                    kind: FeatureKind::Primitive {
                        kind: PrimitiveKind::Cylinder {
                            radius: "3".into(),
                            height: "20".into(),
                        },
                        plane: PlaneRef::Origin(OriginPlane::XY),
                        origin: [format!("{x}"), format!("{y}"), "-5".into()],
                        op: BodyOp::Cut,
                        targets: vec![body],
                    },
                    index: None,
                },
            )
            .unwrap();
        }
        let top = FaceRef {
            body,
            name: format!("{b}:+z"),
            hint: None,
        };
        let _ = top;
        doc
    }
    println!(
        "construct bench — {} runs each, kernel ogeom 0.24.3, release={}",
        runs,
        !cfg!(debug_assertions)
    );
    for holes in [1usize, 10, 36] {
        let doc = part(holes, 60.0);
        let mut full = Vec::new();
        let mut tess = Vec::new();
        for _ in 0..runs {
            let mut e = engine();
            e.tessellate = false;
            let t = std::time::Instant::now();
            let s = e.recompute(&doc);
            full.push(t.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(s.errors(), 0);
            let mut e2 = engine();
            let t = std::time::Instant::now();
            let _ = e2.recompute(&doc);
            tess.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        // incremental: change only the last hole's feature by editing nothing upstream
        let mut e = engine();
        e.tessellate = false;
        let _ = e.recompute(&doc);
        let mut inc = Vec::new();
        for k in 0..runs {
            let mut d2 = doc.clone();
            if let Some(FeatureKind::Primitive {
                kind: PrimitiveKind::Cylinder { radius, .. },
                ..
            }) = d2.features.last_mut().map(|f| &mut f.kind)
            {
                *radius = format!("{}", 2.0 + (k % 2) as f64 * 0.5);
            }
            let t = std::time::Instant::now();
            let s = e.recompute(&d2);
            inc.push(t.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(s.stats.computed, 1);
        }
        let med = |v: &mut Vec<f64>| {
            v.sort_by(|a, b| a.total_cmp(b));
            v[v.len() / 2]
        };
        println!(
            "  plate with {holes:>2} holes ({} features): full recompute {:>8.2} ms | with display tessellation {:>8.2} ms | edit last feature {:>7.2} ms (median)",
            holes + 1,
            med(&mut full),
            med(&mut tess),
            med(&mut inc)
        );
    }
}

/// The cutter library shared with the app (next to its settings).
fn tool_library_path() -> std::path::PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(std::path::PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
    };
    base.unwrap_or_else(|| std::path::PathBuf::from(".")).join("Construct").join("tools.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `turn --depth 50` wrote a program with the depth it had by itself, and said nothing: it is called --doc.
    #[test]
    fn a_mistyped_option_writes_no_program() {
        let say = |line: &str| only_known(&line.split_whitespace().map(String::from).collect::<Vec<_>>());
        for good in [
            "mill a.construct b.nc", "mill a.construct b.nc --tool 6 --rpm 9000 --no-sim --force", "mill a.construct b.nc --setup Top --post-file my.json --sheet s.html", "turn a.construct b.nc --axis x --doc 0.5",
            "finish a.construct b.nc --floor -5 --along-y", "cut a.construct b.nc --z -2.5", "nest a.construct b.nc --sheet 600x400 --no-rotate --sheets 3", "info a.construct --whatever", "",
        ] {
            assert_eq!(say(good), Ok(()), "{good}");
        }
        for (bad, why) in [
            ("turn a.construct b.nc --depth 50", "does not know --depth"), ("mill a.construct b.nc --rmp 500", "does not know --rmp"), ("mill a.construct b.nc --rpm=500", "does not know --rpm=500"),
            ("mill a.construct b.nc -rpm 500", "does not know -rpm"), ("cut a.construct b.nc 0.2", "does not know 0.2"), ("nest a.construct b.nc --power 200", "does not know --power"),
            ("mill a.construct b.nc --rpm", "needs a value"), ("mill a.construct b.nc --rpm --force", "needs a value"), ("mill a.construct b.nc --feed 100 --feed 900", "given twice"), ("finish a.construct --force", "file to write first"),
        ] {
            assert!(say(bad).is_err_and(|e| e.contains(why)), "{bad}: {:?}", say(bad));
        }
    }

    /// What the help promises is taken.
    #[test]
    fn the_help_names_only_options_there_are() {
        let mut of = None;
        let mut found = 0;
        for l in USAGE.lines() {
            if let Some(c) = l.strip_prefix("  construct ") {
                of = MACHINE.iter().find(|m| c.split_whitespace().next() == Some(m.0));
            }
            let Some((name, values, flags)) = of else { continue };
            for o in l.split(|c: char| !(c.is_ascii_lowercase() || c == '-')).filter(|o| o.starts_with("--") && o.len() > 2) {
                assert!(values.contains(&o) || flags.contains(&o), "{name} {o}");
                found += 1;
            }
        }
        assert!(found > 40, "{found}");
    }
}
