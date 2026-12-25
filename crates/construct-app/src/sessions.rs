//! Sessions of random clicks, keys and typing in the app without a window. What one does follows
//! from its number alone, so a fault can be had again: `CONSTRUCT_SEED=n cargo test one_session`.
use super::logic::{Run, folder, sized};
use super::*;
use egui::{Event, Key, Modifiers, PointerButton};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Stands in for the system's file dialogs. They are cancelled, unless a session has said which
/// file is meant.
pub mod rfd {
    use std::cell::{Cell, RefCell};
    use std::path::{Path, PathBuf};

    thread_local! {
        static FROM: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
        static NTH: Cell<usize> = const { Cell::new(0) };
        static WRITTEN: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
    }
    /// From now on files are taken from `dir`, the `nth` that fits, and saved in `dir/out`.
    pub fn files(dir: Option<PathBuf>, nth: usize) {
        FROM.with(|f| *f.borrow_mut() = dir);
        NTH.with(|n| n.set(nth));
    }
    /// Where files were to be saved since the last time this was asked.
    pub fn written() -> Vec<PathBuf> {
        WRITTEN.with(|w| std::mem::take(&mut *w.borrow_mut()))
    }

    #[derive(Default)]
    pub struct FileDialog {
        ends: Vec<String>,
        name: String,
    }
    impl FileDialog {
        pub fn new() -> Self {
            FileDialog::default()
        }
        pub fn add_filter(mut self, _: impl Into<String>, ends: &[impl ToString]) -> Self {
            self.ends.extend(ends.iter().map(|e| e.to_string().to_lowercase()));
            self
        }
        pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
            self.name = name.into();
            self
        }
        pub fn set_directory(self, _: impl AsRef<Path>) -> Self {
            self
        }
        pub fn set_title(self, _: impl Into<String>) -> Self {
            self
        }
        /// Only of a kind that was asked for: what takes any file wants a program to start.
        pub fn pick_file(self) -> Option<PathBuf> {
            let dir = FROM.with(|f| f.borrow().clone())?;
            let mut all: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| self.ends.iter().any(|e| x.eq_ignore_ascii_case(e)))).collect();
            all.sort();
            (!all.is_empty()).then(|| all[NTH.with(Cell::get) % all.len()].clone())
        }
        pub fn save_file(self) -> Option<PathBuf> {
            let dir = FROM.with(|f| f.borrow().clone())?.join("out");
            std::fs::create_dir_all(&dir).ok()?;
            let name: String = self.name.chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c }).take(60).collect();
            let mut p = dir.join(if name.is_empty() { "file".into() } else { name });
            // one of the kinds offered
            if !self.ends.is_empty() && NTH.with(Cell::get) % 3 > 0 {
                p.set_extension(&self.ends[NTH.with(Cell::get) % self.ends.len()]);
            }
            WRITTEN.with(|w| w.borrow_mut().push(p.clone()));
            Some(p)
        }
        pub fn pick_folder(self) -> Option<PathBuf> {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Aim {
    Face(u32),
    Edge(u32),
    Corner(u32),
    Drawn(u32),
    /// A place in the view, in parts of its width and height.
    At(f32, f32),
}

/// Round the view.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Side {
    Browser,
    Panel,
    Timeline,
    Menus,
    /// The view, with the windows over it.
    View,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    Once,
    Twice,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
enum Step {
    Tool(&'static str),
    Click(Aim, bool),
    Drag(Aim, Aim),
    Orbit(f32, f32),
    Look(Aim),
    /// A place in the dialog, in parts.
    Dialog(f32, f32),
    Type(&'static str),
    Ok,
    Cancel,
    Undo,
    Redo,
    Press(Key),
    SketchTool(usize),
    /// An origin plane for the sketch that waits for one, as from the browser.
    Plane(usize),
    Panel(f32, f32),
    /// Something from the right-click menu of a feature in the timeline.
    Menu(u32, &'static str),
    RollTo(u32),
    Move(u32, u32),
    Finish(bool),
    /// A script run to its end, or stopped soon.
    Script(usize, bool),
    /// One of the workspaces.
    Space(usize),
    /// A real click beside the view: where, a place in it in parts, and how.
    Beside(Side, f32, f32, How),
    /// Drawn from one place to another there.
    Pull(Side, [f32; 4]),
    /// A little down and to the right of the last click, where a menu opens.
    Near(f32, f32),
    /// Something the app has marked, such as a row of the browser or a cell of the timeline.
    Mark(&'static str, u32, How),
    /// One of the widgets there are, by its name: the numbered one of those in that part of the
    /// window, or of those whose name starts so.
    Named(Side, u32, How),
    Called(&'static str, u32),
    /// Which file the next file dialogs mean.
    File(usize),
    /// Another program changes a file that others are linked to.
    Source(usize, u32),
    /// Milling setups made at random from the bodies there are.
    Setups(u64),
    /// Bodies with edges to go from one to the other, made at random.
    Bodies(u64),
}

const VALUES: [&str; 14] = ["5", "10 mm", "2 mm", "0.5", "-3", "0", "1e9", "width", "width / 2", "abc", "", "45 deg", "3", "7,5"];
/// Files, the taking over of whole windows, and what is not of this app's logic is left out.
const NOT: [&str; 6] = ["import", "derive", "insert_design", "import_sketch", "parts", "motion"];

/// Good ones, one that breaks off half way, one that never ends and one that cannot be read.
const SCRIPTS: [&str; 5] = [
    "// input a = 9 mm : Side\nlet b = block(a, a, a);\nlet c = cylinder(3, 20, [4, 4, -5]);\nprint(volume(join(b, c)));",
    "for i in 0..3 { block(4, 4, 4 + i, [40 + 9 * i, 0, 0]); }",
    "block(5, 5, 5, [0, 60, 0]);\nblock(0, 1, 1);",
    "print(1);\nlet i = 0;\nloop { i += 1; }",
    "let a = (;",
];

const SECOND: u64 = 1_000_000;
/// From here on: milling setups.
const MILLING: u64 = 3_000_000;
/// From here on: drawing sheets, printing and milling, linked designs and forms.
const THIRD: u64 = 2_000_000;

/// From here on: skins between bodies, and rims rounded in one go.
const SKINS: u64 = 4_000_000;
/// From here on: rounds of every kind by the panel, and walls made of what was rounded.
const ROUNDS: u64 = 5_000_000;

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn part(&mut self) -> f32 {
        self.below(1000) as f32 / 1000.0
    }
    fn aim(&mut self) -> Aim {
        let n = self.next() as u32;
        match self.below(12) {
            0..5 => Aim::Face(n),
            5..8 => Aim::Edge(n),
            8 => Aim::Corner(n),
            9 | 10 => Aim::Drawn(n),
            _ => Aim::At(self.part(), self.part()),
        }
    }
}

fn tools() -> Vec<&'static str> {
    use crate::workspace::{Space, groups};
    let mut v: Vec<&str> = [Space::Design, Space::Surface, Space::SheetMetal, Space::Mesh].into_iter().flat_map(|s| groups(s).iter().flat_map(|g| g.1.iter().copied())).filter(|k| !NOT.contains(k)).collect();
    v.sort();
    v.dedup();
    v
}

const MARKS: [&str; 10] = ["comp-", "comp-active", "eye-", "browser-", "cell", "cell", "cell", "component-", "name", ""];

/// Clicks and drags round the view, in all workspaces.
fn round_about(d: &mut Dice, v: &mut Vec<Step>) {
    let how = |d: &mut Dice| [How::Once, How::Once, How::Once, How::Twice, How::Right][d.below(5)];
    match d.below(6) {
        // a component, perhaps with something put into it
        0 => {
            if d.below(2) == 0 {
                v.push(Step::Click(d.aim(), false));
            }
            v.extend([Step::Tool("component"), Step::Mark("component-ok", 0, How::Once)]);
        }
        1 | 2 => {
            v.push(Step::Space(4 + d.below(crate::workspace::Space::ALL.len() - 4)));
            for _ in 0..3 + d.below(8) {
                v.push(match d.below(8) {
                    0 => Step::Click(d.aim(), d.below(3) == 0),
                    1 => Step::Type(VALUES[d.below(VALUES.len())]),
                    2 => Step::Near(d.part(), d.part()),
                    3 => Step::Pull(Side::Panel, [d.part(), d.part(), d.part(), d.part()]),
                    _ => Step::Beside(Side::Panel, d.part(), d.part(), how(d)),
                });
            }
            if d.below(2) == 0 {
                v.push(Step::Space(0));
            }
        }
        _ => {}
    }
    for _ in 0..2 + d.below(6) {
        let side = [Side::Browser, Side::Browser, Side::Timeline, Side::Timeline, Side::Menus, Side::Panel][d.below(6)];
        v.push(match d.below(10) {
            0..3 => Step::Beside(side, d.part(), d.part(), how(d)),
            3..6 => Step::Mark(MARKS[d.below(MARKS.len())], d.next() as u32, how(d)),
            6 => Step::Pull(side, [d.part(), d.part(), d.part(), d.part()]),
            7 => Step::Type(VALUES[d.below(VALUES.len())]),
            8 => Step::Press([Key::Enter, Key::Escape, Key::Delete][d.below(3)]),
            _ => [Step::Undo, Step::Redo][d.below(2)].clone(),
        });
        // what a click has opened
        for _ in 0..d.below(3) {
            v.push(Step::Near(d.part(), d.part()));
        }
    }
}

/// The number of a workspace.
fn space(key: &str) -> usize {
    crate::workspace::Space::ALL.iter().position(|s| s.key() == key).expect("there is such a workspace")
}

/// Sheets, programs for machines, linked designs and forms, by widgets with names.
fn third_round(d: &mut Dice) -> Vec<Step> {
    let how = |d: &mut Dice| [How::Once, How::Once, How::Once, How::Once, How::Twice, How::Right][d.below(6)];
    let mut v = vec![Step::File(d.below(9))];
    // something to draw and to mill
    for _ in 0..1 + d.below(3) {
        v.extend([Step::Tool(["box", "cylinder", "box", "torus", "form_box", "form_ball", "form_ring"][d.below(7)]), Step::Click(d.aim(), false)]);
        if d.below(2) == 0 {
            v.extend([Step::Dialog(d.part(), d.part()), Step::Type(VALUES[d.below(4)])]);
        }
        v.push(Step::Ok);
        if d.below(3) == 0 {
            v.extend([Step::Click(d.aim(), false), Step::Tool(["hole", "fillet", "chamfer", "shell"][d.below(4)]), Step::Click(d.aim(), false), Step::Ok]);
        }
    }
    let round = d.below(4);
    let sheet: Vec<&'static str> = crate::workspace::groups(crate::workspace::Space::Drawing).iter().flat_map(|g| g.1.iter().copied()).collect();
    for _ in 0..2 + d.below(4) {
        match round {
            0 => {
                v.push(Step::Space(space("drawing")));
                for _ in 0..2 + d.below(5) {
                    match d.below(3) {
                        0 => v.push(Step::Named(Side::Panel, d.next() as u32, how(d))),
                        _ => v.push(Step::Tool(sheet[d.below(sheet.len())])),
                    }
                    for _ in 0..d.below(5) {
                        v.push(match d.below(8) {
                            0 => Step::Type(VALUES[d.below(VALUES.len())]),
                            1 => Step::Press([Key::Enter, Key::Delete, Key::Escape][d.below(3)]),
                            2 => Step::Drag(Aim::At(d.part(), d.part()), Aim::At(d.part(), d.part())),
                            3 => Step::Named(Side::View, d.next() as u32, How::Once),
                            _ => Step::Click(Aim::At(0.1 + 0.8 * d.part(), 0.1 + 0.8 * d.part()), d.below(6) == 0),
                        });
                    }
                }
            }
            1 => {
                v.extend([Step::Space(space("manufacture")), Step::Tool(["print", "mill"][d.below(2)])]);
                for _ in 0..3 + d.below(8) {
                    v.push(match d.below(8) {
                        0 => Step::Type(VALUES[d.below(VALUES.len())]),
                        1 => Step::Pull(Side::Panel, [d.part(), d.part(), d.part(), d.part()]),
                        2 => Step::Called(["Preview", "Simulate", "Save", "Setup", "Slice"][d.below(5)], d.next() as u32),
                        3 => Step::File(d.below(9)),
                        _ => Step::Named(Side::Panel, d.next() as u32, how(d)),
                    });
                }
            }
            2 => {
                v.push(Step::Space(0));
                for _ in 0..2 + d.below(4) {
                    match d.below(5) {
                        0 | 1 => {
                            v.extend([Step::File(d.below(9)), Step::Tool(["insert_design", "insert_design", "derive"][d.below(3)])]);
                            if d.below(2) == 0 {
                                v.extend([Step::Dialog(d.part(), d.part()), Step::Type(VALUES[d.below(4)])]);
                            }
                            v.push(if d.below(5) > 0 { Step::Ok } else { Step::Cancel });
                        }
                        2 => v.extend([Step::Source(d.below(3), d.next() as u32), Step::Called("Update", d.next() as u32)]),
                        3 => v.extend([Step::Mark("comp-", d.next() as u32, How::Right), Step::Called(["Open Its Design", "Place", "Ground", "Delete", "Rename"][d.below(5)], 0)]),
                        _ => v.push(Step::Named(Side::Browser, d.next() as u32, how(d))),
                    }
                }
            }
            _ => {
                v.extend([Step::Space(0), Step::Tool("form")]);
                for _ in 0..4 + d.below(10) {
                    v.push(match d.below(8) {
                        0 => Step::Type(VALUES[d.below(VALUES.len())]),
                        1 => Step::Drag(d.aim(), Aim::At(d.part(), d.part())),
                        2 | 3 => Step::Click(d.aim(), d.below(3) == 0),
                        4 => Step::Mark("form", d.next() as u32, How::Once),
                        5 => Step::Named(Side::Menus, d.next() as u32, How::Once),
                        6 => Step::Press([Key::Delete, Key::Enter, Key::Escape][d.below(3)]),
                        _ => Step::Named(Side::Panel, d.next() as u32, How::Once),
                    });
                }
                v.extend([Step::Mark("form-finish", 0, How::Once), Step::Ok]);
                if d.below(2) == 0 {
                    v.extend([Step::Click(d.aim(), false), Step::Tool(["hole", "fillet", "shell", "combine"][d.below(4)]), Step::Click(d.aim(), false), Step::Ok]);
                }
            }
        }
        if d.below(4) == 0 {
            v.push([Step::Undo, Step::Redo][d.below(2)].clone());
        }
    }
    v
}

/// Two or three bodies, edges of them blended, and something done with the skin; or rims rounded.
fn skin_round(d: &mut Dice) -> Vec<Step> {
    let mut v = vec![Step::Bodies(d.next())];
    let edge = |d: &mut Dice| Step::Click(Aim::Edge(d.next() as u32), false);
    for _ in 0..1 + d.below(3) {
        if d.below(3) == 0 {
            v.extend([Step::Tool(["fillet", "chamfer"][d.below(2)]), edge(d)]);
            if d.below(2) == 0 {
                v.push(edge(d));
            }
            v.extend([Step::Type(["1", "2 mm", "0.5", "3"][d.below(4)]), Step::Ok]);
            continue;
        }
        v.push(Step::Tool("blend"));
        for _ in 0..2 + d.below(3) {
            v.push(edge(d));
        }
        for _ in 0..d.below(5) {
            v.push(match d.below(6) {
                0 => edge(d),
                1 => Step::Dialog(d.part(), d.part()),
                2 => Step::Type(["0.3", "2", "-1", "0", "5"][d.below(5)]),
                _ => Step::Mark("blend-", d.next() as u32, How::Once),
            });
        }
        v.push(Step::Ok);
        for _ in 0..d.below(3) {
            v.extend([Step::Click(d.aim(), false), Step::Tool(["stitch", "thicken", "trim", "surf_offset", "extend", "move", "scale", "fillet", "patch", "reverse", "split", "mirror"][d.below(12)]), Step::Click(d.aim(), false), Step::Click(d.aim(), false), Step::Ok]);
        }
    }
    if d.below(3) == 0 {
        v.extend([Step::Menu(d.next() as u32, "edit"), Step::Dialog(d.part(), d.part()), Step::Type(VALUES[d.below(4)]), Step::Ok]);
    }
    v
}

/// Rounds as the panel offers them: kinds, further sets, full rounds and corners, on edges and faces
/// clicked at random; then walls thinner and thicker than they are, and the round changed after that.
fn rounds_round(d: &mut Dice) -> Vec<Step> {
    const SIZES: [&str; 8] = ["0.5", "1", "1.5", "2 mm", "3", "0.8", "width / 5", "6"];
    let mut v = vec![Step::Bodies(d.next())];
    let some = |d: &mut Dice, v: &mut Vec<Step>, n: usize| {
        for _ in 0..n {
            let at = if d.below(4) == 0 { Aim::Face(d.next() as u32) } else { Aim::Edge(d.next() as u32) };
            v.push(Step::Click(at, false));
        }
    };
    let turn = |d: &mut Dice, v: &mut Vec<Step>| {
        for _ in 0..d.below(4) {
            v.push(match d.below(9) {
                0..4 => Step::Mark(["round0-kind", "round1-kind", "round2-kind"][d.below(3)], d.next() as u32, How::Once),
                4 => Step::Mark(["round0-flip", "round1-flip"][d.below(2)], 0, How::Once),
                5 => Step::Mark(["round-rolling", "round-setback"][d.below(2)], 0, How::Once),
                6 => Step::Mark(["round-gone", "round-set"][d.below(2)], d.next() as u32, How::Once),
                7 => Step::Dialog(d.part(), d.part()),
                _ => Step::Type(SIZES[d.below(8)]),
            });
        }
    };
    for _ in 0..1 + d.below(2) {
        v.push(Step::Tool("fillet"));
        if d.below(4) == 0 {
            v.extend([Step::Mark("round-full", 0, How::Once), Step::Click(Aim::Face(d.next() as u32), false)]);
            if d.below(2) == 0 {
                v.push(Step::Mark("round-other", 0, How::Once));
            }
        } else {
            let n = 1 + d.below(3);
            some(d, &mut v, n);
            v.push(Step::Type(SIZES[d.below(8)]));
            turn(d, &mut v);
            for _ in 0..d.below(3) {
                v.push(Step::Mark("round-more", 0, How::Once));
                let n = 1 + d.below(2);
                some(d, &mut v, n);
                turn(d, &mut v);
            }
        }
        v.push(Step::Ok);
        if d.below(3) == 0 {
            v.extend([Step::Undo, Step::Redo]);
        }
    }
    if d.below(2) == 0 {
        v.extend([Step::Click(Aim::Face(d.next() as u32), false), Step::Tool(["shell", "offsetbody", "mirror", "chamfer"][d.below(4)]), Step::Click(Aim::Face(d.next() as u32), false), Step::Type(["0.4", "1", "2", "3", "-1"][d.below(5)]), Step::Ok]);
    }
    if d.below(3) == 0 {
        v.push(Step::Menu(d.next() as u32, "edit"));
        turn(d, &mut v);
        v.push(Step::Ok);
    }
    v
}

/// The bodies for it: some way from each other, round and square, with and without rounded
/// edges, and surfaces.
fn bodies(d: &mut Dice, first: u32) -> Vec<FeatureKind> {
    use construct_model::EdgeRef;
    let mm = |v: f64| format!("{v}");
    let mut all = vec![];
    for n in 0..2 + d.below(2) {
        let origin = [26.0 * (n + 1) as f64 + d.below(8) as f64, d.below(12) as f64 - 6.0, d.below(16) as f64 - 4.0 + if n == 2 { 24.0 } else { 0.0 }].map(mm);
        let mut size = || mm(4.0 + d.below(12) as f64);
        let kind = match (size(), size(), size()) {
            (a, b, _) if n == 1 && a > b => PrimitiveKind::Cylinder { radius: "5".into(), height: b },
            (a, b, _) if n == 2 && a > b => PrimitiveKind::Cone { r1: "7".into(), r2: "3".into(), height: b },
            (x, y, z) => PrimitiveKind::Box { x, y, z },
        };
        let square = matches!(kind, PrimitiveKind::Box { .. });
        all.push(FeatureKind::Primitive { kind, plane: PlaneRef::Origin([OriginPlane::XY, OriginPlane::XY, OriginPlane::XZ][d.below(3)]), origin, op: BodyOp::NewBody, targets: vec![] });
        // (each step has the number after the one before)
        let id = FeatureId(first + all.len() as u32 - 1);
        if square && d.below(3) == 0 {
            let sides = [("+x", "+y"), ("+x", "-y"), ("-x", "+y"), ("-x", "-y")];
            let edges = sides.iter().map(|(a, b)| EdgeRef { body: BodyId(id, 0), name: format!("{id}:{a}&{id}:{b}"), hint: None }).collect();
            all.push(FeatureKind::Fillet { edges, radius: "1.5".into(), radius_end: String::new(), how: Default::default() });
        }
    }
    all
}

/// Each skin that says it is one is sound, goes from edge to edge, and where it is to run on
/// from the faces it does so without a crease.
fn skins_hold(doc: &Document) -> Result<usize, String> {
    let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    let mut good = 0;
    for (i, f) in doc.features.iter().enumerate() {
        let FeatureKind::Blend { from, to, meet, .. } = &f.kind else { continue };
        if f.suppressed {
            continue;
        }
        let s = e.recompute(&Document { rollback: (i + 1 < doc.features.len()).then_some(i + 1), ..doc.clone() });
        if s.status.get(&f.id).is_none_or(|s| !s.ok()) {
            continue;
        }
        let skin = s.body(BodyId(f.id, 0)).ok_or_else(|| format!("{} made nothing", f.name))?;
        if let Some(p) = skin.problems.first() {
            return Err(format!("the skin {} is not sound: {p}", f.name));
        }
        for (edges, meet) in [from, to].into_iter().zip(meet) {
            for r in edges {
                let Some(b) = s.body(r.body) else { continue };
                let Some(k) = b.edge_names.iter().position(|n| *n == r.name) else { continue };
                let line: Vec<DVec3> = b.mesh.edges[k].1.iter().map(|p| DVec3::from(p.map(f64::from))).collect();
                // where the faces that come by a place look there, by the kernel: the corners of a
                // mesh may have the normal of another face
                let mut looks = |m: &construct_geom::BodyMesh, p: DVec3| -> Vec<DVec3> {
                    let v = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
                    let far = |t: &[u32]| {
                        let [a, b, c] = [v(t[0]), v(t[1]), v(t[2])];
                        let n = (b - a).cross(c - a);
                        let l = n.length_squared().max(1e-300);
                        let w = [(c - b).cross(p - b).dot(n) / l, (a - c).cross(p - c).dot(n) / l, (b - a).cross(p - a).dot(n) / l].map(|w| w.clamp(0.0, 1.0));
                        ((a * w[0] + b * w[1] + c * w[2]) / (w[0] + w[1] + w[2])).distance(p)
                    };
                    let mut by: Vec<u32> = m.indices.chunks_exact(3).zip(&m.tri_face).filter(|(t, _)| far(t) < 0.3).map(|(_, f)| *f).collect();
                    by.sort_unstable();
                    by.dedup();
                    by.iter().filter_map(|f| e.kernel().normals_at(m.faces[*f as usize], &[p]).ok()?.first().copied()).collect()
                };
                for t in [0.3, 0.5, 0.7] {
                    let k = (line.len() - 1) as f64 * t;
                    let p = line[k as usize].lerp(line[(k as usize + 1).min(line.len() - 1)], k.fract());
                    let own = looks(&skin.mesh, p);
                    if own.is_empty() {
                        return Err(format!("the skin {} does not come to the edge {} at {p:.2}", f.name, r.name));
                    }
                    // of the faces at the edge the one it runs on from; and where the skin comes by
                    // again, the sheet of it that ends there
                    let off = looks(&b.mesh, p).iter().flat_map(|t| own.iter().map(move |o| t.dot(*o).abs().min(1.0).acos())).fold(f64::INFINITY, f64::min);
                    if *meet != construct_geom::Meeting::Touch && off.is_finite() && off > 0.06 {
                        return Err(format!("the skin {} has a crease of {:.1} degrees at {p:.2} on {}", f.name, off.to_degrees(), r.name));
                    }
                }
            }
        }
        good += 1;
    }
    Ok(good)
}

/// Each round, and each wall made after one, that says it is one left a sound body with the volume its
/// mesh has.
fn rounds_hold(doc: &Document) -> Result<usize, String> {
    let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    let mut good = 0;
    let mut were = std::collections::BTreeSet::new();
    for (i, f) in doc.features.iter().enumerate() {
        let s = e.recompute(&Document { rollback: (i + 1 < doc.features.len()).then_some(i + 1), ..doc.clone() });
        let made = matches!(f.kind, FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. } | FeatureKind::Shell { .. } | FeatureKind::OffsetBody { .. });
        let ok = !f.suppressed && s.status.get(&f.id).is_some_and(|s| s.ok());
        let mut unsound = std::collections::BTreeSet::new();
        for b in &s.bodies {
            let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind else { continue };
            if !b.problems.is_empty() {
                unsound.insert(b.id);
            }
            if !made || !ok || were.contains(&b.id) {
                continue;
            }
            if let Some(p) = b.problems.first() {
                return Err(format!("{} left {} not sound: {p}", f.name, b.name));
            }
            let at = |i: u32| DVec3::from(b.mesh.positions[i as usize].map(f64::from));
            let by_mesh: f64 = b.mesh.indices.chunks_exact(3).map(|t| at(t[0]).dot(at(t[1]).cross(at(t[2]))) / 6.0).sum();
            if (by_mesh - m.volume).abs() > 0.02 * m.volume + 0.1 * m.area {
                return Err(format!("{} left {} with a volume of {:.3}, and {by_mesh:.3} by its mesh", f.name, b.name, m.volume));
            }
        }
        were = unsound;
        good += usize::from(made && ok);
    }
    Ok(good)
}

/// Each face of each sound solid has the area it is drawn with, and each solid the volume: a size the
/// kernel works out exactly may be wrong with nothing else to show for it. How many solids, and how
/// long it took in thousandths of a second.
fn sizes_hold(doc: &Document) -> Result<[usize; 2], String> {
    let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    let s = e.recompute(doc);
    let at = Instant::now();
    let mut good = 0;
    for b in &s.bodies {
        let (SceneBodyKind::Solid { mass: Some(m), .. }, true, Some(h)) = (&b.kind, b.problems.is_empty(), e.body_handle(b.id)) else { continue };
        // (a drawing has its places in single precision: far from the origin it is that coarse)
        let coarse = m.bbox_min.abs().max(m.bbox_max.abs()).max_element() * 1e-6;
        let mut wrong = None;
        // (the drawing or the size? where they differ, a drawing ten times as fine tells)
        for (chord, angle, share) in [(0.01, 0.15, 0.006), (0.001, 0.04, 0.0015)] {
            let k = e.kernel();
            let mesh = k.tessellate(h, construct_geom::Quality { chord, angle }).map_err(|e| format!("{} cannot be drawn finely: {e}", b.name))?;
            let v = |i: u32| DVec3::from(mesh.positions[i as usize].map(f64::from));
            let mut areas = vec![0.0; mesh.faces.len()];
            let mut volume = 0.0;
            for (t, f) in mesh.indices.chunks_exact(3).zip(&mesh.tri_face) {
                let [a, b, c] = [v(t[0]), v(t[1]), v(t[2])];
                areas[*f as usize] += (b - a).cross(c - a).length() / 2.0;
                volume += a.dot(b.cross(c)) / 6.0;
            }
            wrong = mesh
                .faces
                .iter()
                .zip(areas)
                .filter_map(|(f, d)| k.face_info(*f).ok().map(|i| (i, d)))
                .find(|(i, d)| (i.area - d).abs() > share * i.area + 0.02 + coarse * (1.0 + i.area.sqrt()))
                .map(|(i, d)| format!("a {:?} at {:.3} of {} has an area of {:.4}, drawn {d:.4}", i.kind, i.point, b.name, i.area))
                .or_else(|| ((m.volume - volume).abs() > (2.0 * chord + coarse) * m.area + 0.05).then(|| format!("{} has a volume of {:.4}, drawn {volume:.4}", b.name, m.volume)));
            if wrong.is_none() {
                break;
            }
        }
        if let Some(w) = wrong {
            return Err(w);
        }
        good += 1;
    }
    Ok([good, at.elapsed().as_millis() as usize])
}

/// Milling setups made at random or by hand, worked out, written, and the design changed under them.
fn milling_round(d: &mut Dice) -> Vec<Step> {
    let mut v = vec![Step::File(d.below(9))];
    for _ in 0..1 + d.below(3) {
        v.extend([Step::Tool(["box", "cylinder", "box", "box", "torus", "cone"][d.below(6)]), Step::Click(d.aim(), false)]);
        if d.below(2) == 0 {
            v.extend([Step::Dialog(d.part(), d.part()), Step::Type(VALUES[d.below(4)])]);
        }
        v.push(Step::Ok);
        if d.below(2) == 0 {
            v.extend([Step::Click(d.aim(), false), Step::Tool(["hole", "fillet", "chamfer", "shell"][d.below(4)]), Step::Click(d.aim(), false), Step::Ok]);
        }
    }
    v.push(Step::Tool("mill"));
    v.push(if d.below(4) > 0 { Step::Setups(d.next()) } else { Step::Called("+ Setup", 0) });
    for _ in 0..4 + d.below(8) {
        match d.below(12) {
            0..3 => v.push(Step::Called("Work out", 0)),
            3 => v.extend([Step::Called("Work out", 0), Step::Called(["Save programs", "Setup sheet"][d.below(2)], 0)]),
            4 => v.extend([Step::Called(["Pick bodies", "Use selected", "Pick another"][d.below(3)], d.next() as u32), Step::Click(d.aim(), false), Step::Click(d.aim(), false)]),
            5 => v.extend([Step::Named(Side::Panel, d.next() as u32, How::Once), Step::Type(VALUES[d.below(VALUES.len())]), Step::Press(Key::Enter)]),
            6 => v.push(Step::Called(["+ Other side", "+ Setup", "+ Drill", "+ Finish", "+ Clear", "Keep as"][d.below(6)], 0)),
            7 => v.extend([Step::Called("…", d.next() as u32), Step::Called(["Move up", "Move down", "Copy", "Delete"][d.below(4)], 0)]),
            8 => v.extend([Step::Space(0), Step::Click(d.aim(), false), Step::Tool(["hole", "fillet", "chamfer", "box"][d.below(4)]), Step::Click(d.aim(), false), Step::Ok, Step::Tool("mill")]),
            9 => v.push([Step::Undo, Step::Redo][d.below(2)].clone()),
            10 => v.push(Step::Setups(d.next())),
            _ => v.push(Step::Named(Side::Panel, d.next() as u32, How::Once)),
        }
    }
    v.push(Step::Called("Work out", 0));
    v
}

/// Setups that make sense in themselves; whether they fit the bodies is another matter.
fn setups(d: &mut Dice, s: &Scene) -> Vec<construct_model::milling::MillSetup> {
    use construct_model::milling::*;
    let bodies: Vec<BodyId> = s.bodies.iter().filter(|b| matches!(b.kind, SceneBodyKind::Solid { .. })).map(|b| b.id).collect();
    let mm = |v: f64| format!("{v} mm");
    let mut all: Vec<MillSetup> = vec![];
    for id in 1..2 + d.below(3) as u32 {
        let side = |d: &mut Dice| [Side::Low, Side::Middle, Side::High][d.below(3)];
        let sides = |d: &mut Dice| [side(d), side(d), side(d)];
        let part: Vec<BodyId> = if bodies.is_empty() || d.below(2) == 0 { vec![] } else { vec![bodies[d.below(bodies.len())]] };
        let fixtures = bodies.iter().filter(|b| !part.is_empty() && !part.contains(b)).copied().filter(|_| d.below(2) == 0).collect();
        let stock = match d.below(6) {
            0 => Stock::Box { size: [40.0, 40.0, 40.0].map(|v| mm(v + d.below(30) as f64)), at: sides(d) },
            1 => Stock::Cylinder { diameter: mm(50.0 + d.below(30) as f64), height: mm(30.0 + d.below(20) as f64), at: side(d) },
            2 | 3 if id > 1 => Stock::LeftBy(1 + d.below(id as usize - 1) as u32),
            _ => Stock::Around { side: mm(d.below(12) as f64), above: mm(d.below(5) as f64 / 2.0), below: ["", "1 mm"][d.below(2)].into() },
        };
        let axis = [OriginAxis::Z, OriginAxis::Z, OriginAxis::X, OriginAxis::Y][d.below(4)];
        let mut operations = vec![];
        for n in 1..2 + d.below(4) as u32 {
            let step = mm(1.0 + d.below(5) as f64);
            let (shape, kind) = match d.below(6) {
                0 | 1 => (CutterShape::Flat, MillKind::Clear(Clear { even: d.below(3) == 0, stepover: 0.1 + 0.1 * d.below(5) as f64 + if d.below(4) == 0 { 0.5 } else { 0.0 }, stepdown: step, leave: mm(0.1 * d.below(6) as f64), bottom: String::new() })),
                2 | 3 => (CutterShape::Flat, MillKind::Walls(Walls { stepdown: step, ..Default::default() })),
                4 => (CutterShape::Drill, MillKind::Drill(Drill { largest: ["", "12 mm"][d.below(2)].into(), peck: step })),
                _ => ([CutterShape::Flat, CutterShape::Ball][d.below(2)], MillKind::Finish(Finish { stepover: mm(0.5 + d.below(4) as f64 / 2.0), along_y: d.below(2) == 0, steep: ["", "", "45 deg", "30 deg", "70 deg"][d.below(5)].into(), ..Default::default() })),
            };
            let diameter = [2.0, 3.0, 6.0, 8.0, 10.0][d.below(5)];
            // (an even load with a thin one takes the machine a day, and the planner minutes)
            let diameter = if matches!(kind, MillKind::Clear(Clear { even: true, .. })) { f64::max(diameter, 6.0) } else { diameter };
            // (a number for each sort and size)
            let number = 100 * shape as u32 + diameter as u32;
            operations.push(MillOperation { id: n, name: format!("Step {n}"), off: d.below(6) == 0, cutter: Cutter { name: "any".into(), shape, diameter, flute_length: 80.0, number, ..Default::default() }, kind, ..Default::default() });
        }
        let zero = match d.below(4) { 0 => Zero::Origin, 1 => Zero::Part(sides(d)), 2 => Zero::Point(AlignOn::Place { place: ["width", "3 mm", "0"].map(String::from) }), _ => Zero::Stock(sides(d)) };
        all.push(MillSetup { id, name: format!("Setup {id}"), bodies: part, fixtures, stock, up: Up::Along { axis, against: d.below(2) == 0 }, turned: ["", "", "90 deg", "30 deg"][d.below(4)].into(), zero, wcs: 54 + d.below(6) as u8, operations, ..Default::default() });
    }
    all
}

/// A refusal that is the planner's own fault: it made a program that must not be run.
fn unsound(e: &str) -> bool {
    [" cuts ", "is a rapid move", "in material over", "cannot be read", "is not known here", "broke down", "kernel failed"].iter().any(|w| e.contains(w))
}

/// Files for a session to take: designs that have others in them, and changed ones.
fn linked(dir: &Path) {
    for (n, name) in ["bracket", "pin", "tray"].iter().enumerate() {
        source(dir, name, 8 + 4 * n as u32);
    }
    // one that has one of them inside
    let (mut doc, mut h) = (Document::new("Assembly"), History::new());
    h.apply(&mut doc, &Command::AddFeature { name: None, kind: sized("6"), index: None }).unwrap();
    let cmds = construct_io::insert_commands(&doc, &dir.join("pin.construct"), "", ["9", "0", "0"].map(String::from)).unwrap().0;
    h.apply_all(&mut doc, "Insert", &cmds).unwrap();
    construct_io::save_fresh(&doc, &dir.join("with a pin.construct")).unwrap();
    std::fs::write(dir.join("broken.construct"), b"not a design").unwrap();
}

/// A block of that size with a hole, as a file.
fn source(dir: &Path, name: &str, size: u32) {
    let (mut doc, mut h) = (Document::new(name), History::new());
    h.apply(&mut doc, &Command::SetParam { name: "side".into(), expr: format!("{size} mm"), comment: String::new() }).unwrap();
    let body = BodyId(h.apply(&mut doc, &Command::AddFeature { name: None, kind: sized("side"), index: None }).unwrap().feature.unwrap(), 0);
    let kind = FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "side / 4".into(), height: "side * 3".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["side / 2", "side / 2", "-side"].map(String::from), op: BodyOp::Cut, targets: vec![body] };
    h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap();
    construct_io::save_fresh(&doc, &dir.join(format!("{name}.construct"))).unwrap();
}

/// What session `seed` does. From SECOND on it goes round the view as well; below that the
/// sessions are the ones they always were.
fn plan(seed: u64) -> Vec<Step> {
    let mut d = Dice(seed);
    if seed >= ROUNDS {
        return rounds_round(&mut d);
    }
    if seed >= SKINS {
        return skin_round(&mut d);
    }
    if seed >= MILLING {
        return milling_round(&mut d);
    }
    if seed >= THIRD {
        return third_round(&mut d);
    }
    let tools = tools();
    let mut v = vec![];
    let whole = 4 + d.below(5);
    for _ in 0..whole {
        if seed >= SECOND && d.below(2) == 0 {
            round_about(&mut d, &mut v);
            continue;
        }
        match d.below(21) {
            // a sketch with something drawn in it
            0..5 => {
                v.extend([Step::Tool("sketch"), Step::Click(d.aim(), false), Step::Plane(d.below(3))]);
                for _ in 0..1 + d.below(4) {
                    v.push(Step::SketchTool(d.below(Tool::ALL.len())));
                    for _ in 0..1 + d.below(5) {
                        v.push(match d.below(12) {
                            0 => Step::Drag(Aim::Drawn(d.next() as u32), Aim::At(d.part(), d.part())),
                            1 => Step::Panel(d.part(), d.part()),
                            2 => Step::Type(VALUES[d.below(VALUES.len())]),
                            3 => Step::Press([Key::Enter, Key::Delete, Key::D, Key::X, Key::Escape][d.below(5)]),
                            4 => [Step::Undo, Step::Redo][d.below(2)].clone(),
                            5 | 6 => Step::Click(Aim::Drawn(d.next() as u32), d.below(2) == 0),
                            _ => Step::Click(Aim::At(0.25 + d.part() / 2.0, 0.25 + d.part() / 2.0), false),
                        });
                    }
                    // what ends a spline
                    if d.below(3) == 0 {
                        v.push(Step::Press(Key::Enter));
                    }
                }
                v.push(Step::Finish(d.below(5) > 0));
            }
            // a tool, with things picked before and after
            5..15 => {
                for _ in 0..d.below(3) {
                    v.push(Step::Click(d.aim(), d.below(2) == 0));
                }
                v.push(Step::Tool(tools[d.below(tools.len())]));
                for _ in 0..d.below(7) {
                    v.push(match d.below(12) {
                        0..5 => Step::Click(d.aim(), false),
                        5..9 => Step::Dialog(d.part(), d.part()),
                        9 | 10 => Step::Type(VALUES[d.below(VALUES.len())]),
                        _ => [Step::Undo, Step::Redo, Step::Orbit(d.part(), d.part()), Step::Look(d.aim())][d.below(4)].clone(),
                    });
                }
                v.push(if d.below(5) > 0 { Step::Ok } else { Step::Cancel });
            }
            15 | 16 => {
                let what = ["edit", "edit", "suppress", "unsuppress", "delete", "delete_all"][d.below(6)];
                v.push(Step::Menu(d.next() as u32, what));
                if what == "edit" {
                    v.extend([Step::Dialog(d.part(), d.part()), Step::Type(VALUES[d.below(VALUES.len())]), Step::Ok]);
                }
            }
            17 => v.push([Step::RollTo(d.next() as u32), Step::Move(d.next() as u32, d.next() as u32)][d.below(2)].clone()),
            20 => {
                let n = d.below(SCRIPTS.len());
                v.push(Step::Script(n, n == 3 || d.below(4) == 0));
            }
            18 => v.push([Step::Undo, Step::Redo][d.below(2)].clone()),
            _ => v.push([Step::Press(Key::Delete), Step::Press(Key::V), Step::Look(d.aim()), Step::Orbit(d.part(), d.part()), Step::Drag(d.aim(), d.aim())][d.below(5)].clone()),
        }
    }
    v
}

/// Names of what takes the design away, which other sessions look at.
fn leaves(name: &str) -> bool {
    ["New", "Open", "Exit", "Quit", "Close", "Home", "File"].iter().any(|n| name.starts_with(n)) && name != "Open Its Design"
}

/// What happened in many sessions.
#[derive(Default)]
struct Seen {
    opened: BTreeMap<String, usize>,
    made: BTreeMap<String, usize>,
    drawn: BTreeMap<String, usize>,
    marks: BTreeMap<String, usize>,
    /// Widgets clicked, by workspace, sort and name.
    hits: BTreeMap<String, usize>,
    /// What the app said was wrong, and the first session it was in.
    said: BTreeMap<String, (usize, u64, String)>,
    /// Files written, by kind.
    files: BTreeMap<String, usize>,
    /// Sessions that ended early with a new design.
    left: usize,
    /// How often what was being worked out was stopped.
    stopped: usize,
    /// And how often because it took too long.
    long: usize,
    /// Where Stop did not help within a minute.
    deaf: Vec<String>,
    broke: BTreeMap<String, (usize, u64)>,
    slow: Vec<(u128, u64)>,
    /// Seconds for starting, for frames, for waiting on the kernel and for the checks.
    time: [f64; 4],
}

fn json(d: &Document) -> String {
    d.to_json()
}

/// The bodies and messages of a view, to compare with another. Numbers of the kernel's own differ.
fn looks(s: &Scene) -> String {
    let mut t = String::new();
    for b in &s.bodies {
        let size = match &b.kind {
            SceneBodyKind::Solid { mass: Some(m), .. } => format!("{:.6e} {:.6e} {:.4?} {:.4?}", m.volume, m.area, m.bbox_min.to_array(), m.bbox_max.to_array()),
            SceneBodyKind::Solid { .. } => "no mass".into(),
            SceneBodyKind::Sheet { area, .. } => format!("{area:.6e}"),
            SceneBodyKind::Mesh => format!("{}", b.mesh.triangle_count()),
        };
        // the kernel may list the same faces in another order
        let [mut faces, mut edges] = [&b.face_names, &b.edge_names].map(|n| n.iter().collect::<Vec<_>>());
        faces.sort();
        edges.sort();
        t += &format!("{} {} {} {size} {faces:?} {edges:?}\n", b.id, b.name, b.visible);
    }
    for (f, st) in &s.status {
        // where the kernel gives up first, and so its words, can differ from session to session
        let ours: Vec<String> = st.errors.iter().map(|e| without_keys(e.split(" (the kernel").next().unwrap())).collect();
        t += &format!("{f} {ours:?} {:?}\n", st.warnings.iter().map(|w| without_keys(w)).collect::<Vec<_>>());
    }
    t.replace("-0.0000", "0.0000")
}

/// A message without the numbers the kernel gives its parts, which are others in each session.
fn without_keys(t: &str) -> String {
    let mut parts = t.split("Key(");
    let first = parts.next().unwrap_or_default().to_string();
    parts.fold(first, |t, p| t + "Key(" + p.trim_start_matches(|c: char| c != ')'))
}

/// Bakes a design at a marker somewhere in it and looks at what comes of that: in a file of its own
/// and an engine that knows nothing, every body has to be the one it was, with the names it had, at
/// the marker and to the end of the timeline.
fn baking_holds(doc: &Document, seed: u64, seen: &mut Seen) -> Result<(), String> {
    use construct_model::engine::Engine;
    let fresh = || {
        let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        construct_io::wire_engine(&mut e);
        e
    };
    let mut doc = doc.clone();
    if doc.direct || doc.features.is_empty() {
        return Ok(());
    }
    doc.rollback = None;
    let whole = doc.clone();
    let mut h = History::new();
    let at = 1 + (seed as usize).wrapping_mul(7919) % doc.features.len();
    let marker = (at < doc.features.len()).then_some(at);
    h.apply(&mut doc, &Command::SetRollback { at: marker }).map_err(|e| format!("the marker cannot be put at {at}: {e}"))?;
    let marked = doc.clone();
    // a body: its size, where it is, its names in order, how many faults the kernel finds in it
    type Body = (construct_model::BodyId, [f64; 2], [DVec3; 2], [Vec<String>; 2], usize);
    let bodies = |e: &mut Engine, doc: &Document| -> Vec<Body> {
        let s = e.recompute(doc);
        s.bodies
            .iter()
            .map(|b| {
                let (size, place) = match &b.kind {
                    SceneBodyKind::Solid { mass: Some(m), .. } => ([m.volume, m.area], [m.bbox_min, m.bbox_max]),
                    SceneBodyKind::Sheet { area, .. } => ([0.0, *area], [DVec3::ZERO; 2]),
                    _ => ([0.0; 2], [DVec3::ZERO; 2]),
                };
                let sorted = |n: Vec<String>| { let mut n = n; n.sort(); n };
                let names = [sorted(e.face_names(b.id).into_values().collect()), sorted(e.edge_names(b.id).into_values().collect())];
                (b.id, size, place, names, b.problems.len())
            })
            .collect()
    };
    let mut e = fresh();
    let (all, here) = (bodies(&mut e, &whole), bodies(&mut e, &marked));
    let scene = e.recompute(&marked);
    let cmds = match construct_io::bake_commands(&mut e, &scene, &marked) {
        Ok(c) => c,
        Err(why) => {
            // it says no where it would not hold, and what for
            seen.said.entry(format!("Not baked, {}", sort_of(&why))).or_insert((0, seed, why.clone())).0 += 1;
            return Ok(());
        }
    };
    h.apply_all(&mut doc, "Bake history", &cmds).map_err(|e| format!("baked at {at}, but the design does not take it: {e}"))?;
    let bytes = construct_io::to_bytes(&doc).map_err(|e| format!("baked at {at} it cannot be saved: {e}"))?;
    let read = construct_io::from_bytes(&bytes).map_err(|e| format!("baked at {at} it cannot be opened again: {e}"))?;
    if read != doc {
        return Err(format!("baked at {at} it is not the same after saving and opening"));
    }
    let mut e = fresh();
    for (what, was, now) in [("at the marker", &here, bodies(&mut e, &read)), ("to the end", &all, bodies(&mut e, &Document { rollback: None, ..read.clone() }))] {
        if was.len() != now.len() {
            return Err(format!("baked at {at} there are {} bodies {what}, not {}", now.len(), was.len()));
        }
        for (a, b) in was.iter().zip(&now) {
            let long = (a.2[1] - a.2[0]).length() + a.2[0].length();
            let same = a.0 == b.0 && (0..2).all(|k| (a.1[k] - b.1[k]).abs() <= 1e-6 * a.1[k].abs() && a.2[k].distance(b.2[k]) <= 1e-5 * (1.0 + long));
            if !same {
                return Err(format!("baked at {at} body {} is otherwise {what}: {:?} {:?} and {:?} {:?} before", b.0, b.1, b.2, a.1, a.2));
            }
            if a.3 != b.3 {
                return Err(format!("baked at {at} body {} has other names {what}: {}", b.0, first_difference(&format!("{:?}", a.3), &format!("{:?}", b.3))));
            }
            if b.4 > a.4 {
                return Err(format!("baked at {at} body {} has {} faults {what}, and {} before", b.0, b.4, a.4));
            }
        }
    }
    h.undo(&mut doc);
    if doc != marked {
        return Err(format!("undoing the baking at {at} does not give the design back"));
    }
    *seen.made.entry("Baked".into()).or_default() += 1;
    Ok(())
}

/// The first line two texts differ in.
fn first_difference(a: &str, b: &str) -> String {
    let of = |x: &str, y: &str| {
        // from a little before the place on
        let same = x.chars().zip(y.chars()).take_while(|(a, b)| a == b).count().saturating_sub(60);
        let cut = |s: &str| s.chars().skip(same).take(200).collect::<String>();
        format!("[{}] and [{}]", cut(x).trim(), cut(y).trim())
    };
    a.lines().zip(b.lines()).find(|(x, y)| x != y).map_or_else(|| format!("{} and {} lines", a.lines().count(), b.lines().count()), |(x, y)| of(x, y))
}

impl Run {
    fn at(&self, aim: Aim) -> Pos2 {
        let r = self.a.viewport_rect;
        let free = |x: f32, y: f32| r.min + egui::vec2(x * r.width(), y * r.height());
        let put = |p: DVec3| self.a.cam.project(p, self.a.viewport_size).map(|q| r.min + egui::vec2(q.x as f32, q.y as f32)).filter(|q| r.contains(*q)).unwrap_or(free(0.5, 0.5));
        let v = |p: [f32; 3]| DVec3::from(p.map(f64::from));
        let Some(s) = &self.a.scene else { return free(0.5, 0.5) };
        let all: Vec<&SceneBody> = s.bodies.iter().filter(|b| b.visible && !b.mesh.indices.is_empty()).collect();
        let of = |n: u32| (!all.is_empty()).then(|| all[n as usize % all.len()]);
        match aim {
            Aim::At(x, y) => free(x, y),
            Aim::Face(n) => of(n).map_or(free(0.4, 0.6), |b| {
                let t = (n / 7) as usize % b.mesh.triangle_count();
                put((0..3).map(|k| v(b.mesh.positions[b.mesh.indices[3 * t + k] as usize])).sum::<DVec3>() / 3.0)
            }),
            Aim::Edge(n) | Aim::Corner(n) => of(n).filter(|b| !b.mesh.edges.is_empty()).map_or(free(0.6, 0.4), |b| {
                let line = &b.mesh.edges[(n / 7) as usize % b.mesh.edges.len()].1;
                match aim {
                    Aim::Corner(_) => put(v(line[0])),
                    _ if line.len() == 2 => put((v(line[0]) + v(line[1])) / 2.0),
                    _ => put(v(line[line.len() / 2])),
                }
            }),
            Aim::Drawn(n) => {
                let drawn: Vec<DVec3> = match &self.a.sketch {
                    Some(se) => se.sketch.points.iter().map(|p| se.frame.to_world(DVec2::new(p.x, p.y))).collect(),
                    None => s.sketches.values().flat_map(|k| k.sketch.points.iter().map(|p| k.frame.to_world(DVec2::new(p.x, p.y)))).collect(),
                };
                if drawn.is_empty() { free(0.5, 0.5) } else { put(drawn[n as usize % drawn.len()]) }
            }
        }
    }

    /// Where that is on the window.
    fn beside(&self, side: Side, x: f32, y: f32) -> Pos2 {
        let (v, all) = (self.a.viewport_rect, egui::Rect::from_min_size(Pos2::ZERO, self.size));
        let r = match side {
            Side::Browser => egui::Rect::from_min_max(egui::pos2(0.0, v.min.y), egui::pos2(v.min.x - 6.0, v.max.y)),
            Side::Panel => egui::Rect::from_min_max(egui::pos2(v.max.x + 6.0, v.min.y), egui::pos2(all.max.x, v.max.y)),
            Side::Timeline => egui::Rect::from_min_max(egui::pos2(0.0, v.max.y), egui::pos2(all.max.x, all.max.y - 22.0)),
            Side::Menus => egui::Rect::from_min_max(Pos2::ZERO, egui::pos2(all.max.x, v.min.y)),
            Side::View => v,
        };
        r.min + egui::vec2(x * r.width(), y * r.height())
    }

    fn click_as(&mut self, pos: Pos2, how: How) {
        self.last = pos;
        match how {
            How::Right => {
                self.frame(vec![Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    self.frame(vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]);
                }
            }
            _ => self.press_at(pos, false),
        }
        if how == How::Twice {
            self.button(pos, true, Modifiers::NONE);
            self.button(pos, false, Modifiers::NONE);
        }
        self.frame(vec![]);
    }

    fn pull(&mut self, a: Pos2, b: Pos2) {
        self.frame(vec![Event::PointerMoved(a)]);
        self.button(a, true, Modifiers::NONE);
        for k in 1..=4 {
            self.frame(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 4.0))]);
        }
        self.button(b, false, Modifiers::NONE);
    }

    fn button(&mut self, pos: Pos2, pressed: bool, modifiers: Modifiers) {
        self.frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }]);
    }

    fn press_at(&mut self, pos: Pos2, shift: bool) {
        let m = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
        // no double click with the one before
        self.frame(vec![Event::PointerMoved(pos)]);
        for _ in 0..4 {
            self.frame(vec![]);
        }
        self.button(pos, true, m);
        self.button(pos, false, m);
    }

    fn go(&mut self, step: &Step, seen: &mut Seen) {
        match step {
            Step::Tool(k) => {
                // as the toolbar and the search are: shut while something is open
                if self.a.sketch.is_none() && self.a.dialog.is_none() {
                    self.a.run_tool(k);
                    if self.a.dialog.is_some() || self.a.sketch.is_some() || self.a.waiting.is_some() || self.a.pick_sketch_plane {
                        *seen.opened.entry(k.to_string()).or_default() += 1;
                    }
                }
            }
            Step::Click(a, shift) => {
                let p = self.at(*a);
                self.press_at(p, *shift);
            }
            Step::Look(a) => {
                let p = self.at(*a);
                self.frame(vec![Event::PointerMoved(p)]);
            }
            Step::Drag(a, b) => {
                let (a, b) = (self.at(*a), self.at(*b));
                self.pull(a, b);
            }
            Step::Orbit(x, y) => {
                let (a, b) = (self.at(Aim::At(0.5, 0.5)), self.at(Aim::At(*x, *y)));
                self.frame(vec![Event::PointerMoved(a)]);
                self.frame(vec![Event::PointerButton { pos: a, button: PointerButton::Middle, pressed: true, modifiers: Modifiers::NONE }]);
                self.frame(vec![Event::PointerMoved(b)]);
                self.frame(vec![Event::PointerButton { pos: b, button: PointerButton::Middle, pressed: false, modifiers: Modifiers::NONE }]);
            }
            Step::Dialog(x, y) => {
                if self.a.dialog.is_some() {
                    self.frame(vec![]);
                    if let Some(r) = self.a.handle_rects.get("dialog").copied() {
                        self.press_at(r.min + egui::vec2(x * r.width(), y * r.height()), false);
                    }
                }
            }
            Step::Panel(x, y) => {
                if self.a.sketch.is_some() {
                    let v = self.a.viewport_rect;
                    self.press_at(egui::pos2(v.max.x + 10.0 + x * (1390.0 - v.max.x).max(1.0), v.min.y + y * v.height()), false);
                }
            }
            Step::Type(t) => {
                if self.typing() {
                    self.key(Key::A, Modifiers::COMMAND);
                    self.frame(vec![Event::Text(t.to_string())]);
                    // whoever types goes on typing: nothing that the text changes may take the cursor away
                    for _ in 0..3 {
                        self.a.pump();
                        self.frame(vec![]);
                    }
                    assert!(self.typing(), "the cursor left its box when something was typed: {t}");
                }
            }
            Step::Ok => {
                if let Some(d) = &self.a.dialog {
                    let (what, before) = (d.kind.type_name().to_string(), self.a.hist.revision);
                    self.a.commit_dialog();
                    if self.a.dialog.is_none() && self.a.hist.revision != before {
                        *seen.made.entry(what).or_default() += 1;
                    }
                }
            }
            Step::Cancel => self.key(Key::Escape, Modifiers::NONE),
            Step::Undo => self.key(Key::Z, Modifiers::COMMAND),
            Step::Redo => self.key(Key::Y, Modifiers::COMMAND),
            Step::Press(k) => self.key(*k, Modifiers::NONE),
            Step::SketchTool(i) => {
                if let Some(se) = &mut self.a.sketch {
                    // as the button does
                    se.tool = Tool::ALL[*i].0;
                    se.chain = None;
                    se.clicks.clear();
                }
            }
            Step::Menu(n, what) => {
                let Some(id) = (!self.a.doc.features.is_empty()).then(|| self.a.doc.features[*n as usize % self.a.doc.features.len()].id) else { return };
                match *what {
                    "edit" => self.a.edit_feature(id),
                    "suppress" | "unsuppress" => {
                        self.a.apply(Command::SuppressFeature { id, suppressed: *what == "suppress" });
                    }
                    _ => {
                        self.a.apply(Command::DeleteFeatures { ids: vec![id], cascade: *what == "delete_all" });
                    }
                }
            }
            Step::RollTo(n) => self.a.roll_to(*n as usize % (self.a.doc.features.len() + 1)),
            Step::Move(a, b) => {
                let n = self.a.doc.features.len();
                if n > 1 {
                    let id = self.a.doc.features[*a as usize % n].id;
                    self.a.apply(Command::MoveFeature { id, to: *b as usize % n });
                }
            }
            Step::Plane(n) => {
                if self.a.pick_sketch_plane {
                    let p = PlaneRef::Origin([OriginPlane::XY, OriginPlane::XZ, OriginPlane::YZ][*n]);
                    let f = self.a.frame_of(&p).unwrap();
                    self.a.begin_sketch(p, f);
                }
            }
            Step::Script(n, stop) => {
                self.a.script.open = true;
                self.a.script_set(SCRIPTS[*n]);
                self.frame(vec![]);
                self.frame(vec![]);
                let before = self.a.hist.revision;
                self.click("script-run");
                self.frame(vec![]);
                if *stop && self.a.script.running() {
                    self.click("script-stop");
                }
                let since = Instant::now();
                while self.a.script.running() {
                    assert!(since.elapsed().as_secs() < 60, "a script goes on and on");
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    self.frame(vec![]);
                }
                self.a.script.open = false;
                if matches!(self.a.script_said().1, Some(Err(_))) {
                    assert_eq!(before, self.a.hist.revision, "a script that failed left something behind");
                } else if self.a.hist.revision != before {
                    *seen.made.entry("Script".into()).or_default() += 1;
                }
            }
            Step::Space(n) => {
                if self.a.sketch.is_none() && self.a.dialog.is_none() {
                    self.a.set_space(crate::workspace::Space::ALL[*n]);
                    *seen.opened.entry(format!("{:?}", crate::workspace::Space::ALL[*n])).or_default() += 1;
                    self.frame(vec![]);
                }
            }
            Step::Beside(side, x, y, how) => {
                let p = self.beside(*side, *x, *y);
                self.click_as(p, *how);
            }
            Step::Pull(side, [x, y, u, w]) => {
                let (a, b) = (self.beside(*side, *x, *y), self.beside(*side, *u, *w));
                self.pull(a, b);
            }
            Step::Near(x, y) => {
                let p = self.last + egui::vec2(8.0 + x * 160.0, 6.0 + y * 220.0);
                // not where the menu was first opened from, or the next one would wander off
                let last = self.last;
                self.click_as(p.min(egui::pos2(1390.0, 890.0)), How::Once);
                self.last = last;
            }
            Step::Mark(what, n, how) => {
                // only what is there now
                self.a.handle_rects.clear();
                self.frame(vec![]);
                // the timeline's cells stand in a row up to the marker and on after it
                if let (&"cell", Some(m)) = (what, self.a.tl.marker) {
                    let k = *n as i32 % 13 - 9;
                    let p = egui::pos2(if k < 0 { m.min.x + (k as f32 + 0.5) * TL_PITCH } else { m.max.x + (k as f32 + 0.5) * TL_PITCH }, m.center().y);
                    if n / 13 % 4 == 0 {
                        // one cell to another place, or the marker
                        let from = if n / 52 % 2 == 0 { m.center() } else { p };
                        let to = egui::pos2(m.min.x + ((n / 104 % 13) as f32 - 9.5) * TL_PITCH, p.y);
                        self.pull(from, to);
                        *seen.marks.entry("cell pulled".into()).or_default() += 1;
                    } else {
                        self.click_as(p, *how);
                        *seen.marks.entry("cell".into()).or_default() += 1;
                    }
                    return;
                }
                let mut there: Vec<(String, egui::Rect)> = self.a.handle_rects.iter().filter(|(k, _)| k.starts_with(what)).map(|(k, r)| (k.clone(), *r)).collect();
                there.sort_by(|a, b| a.0.cmp(&b.0));
                if !there.is_empty() {
                    let (name, r) = &there[*n as usize % there.len()];
                    let sort: String = name.chars().take_while(|c| !c.is_ascii_digit()).take(24).collect();
                    *seen.marks.entry(sort).or_default() += 1;
                    self.click_as(r.center(), *how);
                }
            }
            Step::Named(side, n, how) => {
                let part = egui::Rect::from_two_pos(self.beside(*side, 0.0, 0.0), self.beside(*side, 1.0, 1.0));
                let there: Vec<super::logic::Widget> = self.there().into_iter().filter(|w| part.contains(w.rect.center()) && !leaves(&w.name)).collect();
                if !there.is_empty() {
                    self.hit(&there[*n as usize % there.len()], *how, seen);
                }
            }
            Step::Bodies(n) => {
                for kind in bodies(&mut Dice(*n), self.a.doc.next_feature) {
                    if let Err(e) = self.a.hist.apply(&mut self.a.doc, &Command::AddFeature { name: None, kind, index: None }) {
                        panic!("the bodies cannot be made: {e}");
                    }
                }
                self.a.want += 1;
                self.shown();
                self.a.fit();
                self.a.cam.pitch = 0.6;
            }
            Step::Setups(n) => {
                // nothing is milled from a design with errors
                while self.a.sketch.is_none() && self.a.dialog.is_none() && self.a.scene.as_ref().is_some_and(|s| s.errors() > 0) && self.a.hist.undo_len() > 0 {
                    self.a.undo();
                    self.shown();
                }
                if let Some(s) = self.a.scene.clone().filter(|_| self.a.sketch.is_none() && self.a.dialog.is_none()) {
                    let all = setups(&mut Dice(*n), &s);
                    let first = all[*n as usize % all.len()].id;
                    self.a.apply(Command::SetMillSetups { setups: all });
                    self.a.mills_open(first);
                    self.shown();
                    // the panel asks the engine once it is drawn
                    (0..3).for_each(|_| self.frame(vec![]));
                }
            }
            Step::Called(name, n) => {
                let there: Vec<super::logic::Widget> = self.there().into_iter().filter(|w| w.name.starts_with(name)).collect();
                if !there.is_empty() {
                    self.hit(&there[*n as usize % there.len()], How::Once, seen);
                }
            }
            Step::File(n) => rfd::files(Some(folder("linked")), *n),
            Step::Source(n, size) => {
                source(&folder("linked"), ["bracket", "pin", "tray"][*n], 5 + size % 20);
                // looked at now and not in two seconds
                self.a.derived_at = None;
                self.a.derived_key = 0;
                self.frame(vec![]);
            }
            Step::Finish(keep) => {
                if let Some(se) = &self.a.sketch {
                    for c in &se.sketch.curves {
                        let name = format!("{:?}", c.geom);
                        *seen.drawn.entry(name.split([' ', '{', '(']).next().unwrap().into()).or_default() += 1;
                    }
                }
                self.a.finish_sketch(*keep);
            }
        }
    }

    fn hit(&mut self, w: &super::logic::Widget, how: How, seen: &mut Seen) {
        if std::env::var_os("CONSTRUCT_TELL").is_some() {
            println!("  hits {:?} '{}' {how:?}", w.role, w.name);
        }
        let space = if self.a.form_open() { "Form".into() } else { format!("{:?}", self.a.ui_cfg.space) };
        *seen.hits.entry(format!("{space} {:?} {}", w.role, sort_of(&w.name).trim())).or_default() += 1;
        self.click_as(w.rect.center(), how);
    }

    /// Lets what runs beside the app come to its end: sheets, simulations, exports.
    fn settle(&mut self) {
        let since = Instant::now();
        while self.a.sheet_waits() || self.a.sim_rx.is_some() || self.a.mills_wait() {
            self.a.pump();
            assert!(since.elapsed().as_secs() < 120, "a sheet or a simulation goes on and on");
            std::thread::sleep(std::time::Duration::from_millis(2));
            self.frame(vec![]);
        }
    }

    fn typing(&self) -> bool {
        self.a.typing_in.is_some()
    }

    /// Leaves whatever is open, as a person who wants out.
    /// Waits until all is worked out. Without history the last step then goes into the base feature,
    /// and that is worked out again.
    fn put_away(&mut self) {
        for _ in 0..3 {
            self.shown();
            let since = Instant::now();
            while self.a.settling == Some(self.a.want) && construct_io::settles(&self.a.doc) && since.elapsed().as_secs() < 20 {
                std::thread::sleep(std::time::Duration::from_millis(2));
                self.a.pump();
            }
        }
    }

    fn leave(&mut self) -> Result<(), String> {
        // what is hidden only in the view is shown again
        if self.a.isolated.take().is_some() {
            self.a.want += 1;
        }
        // a history that plays is seen to its end
        let mut frames = 0;
        while self.a.tl.playing.is_some() {
            self.frame(vec![]);
            frames += 1;
            assert!(frames < 2000, "the history plays on and on");
        }
        self.frame(vec![Event::PointerMoved(egui::pos2(700.0, 5.0))]);
        for _ in 0..8 {
            if self.a.dialog.is_none() && self.a.sketch.is_none() && !self.a.pick_sketch_plane && self.a.waiting.is_none() && !self.a.measuring.on {
                return Ok(());
            }
            self.key(Key::Escape, Modifiers::NONE);
        }
        let said = self.a.log.last().map(|l| l.0.clone());
        if let Some((tool, what)) = &self.a.waiting {
            return Err(format!("Escape does not end the waiting for a pick: {tool}, {what}"));
        }
        if self.a.sketch.is_some() {
            self.a.finish_sketch(false);
        }
        if self.a.sketch.is_none() && self.a.dialog.is_none() && !self.a.pick_sketch_plane {
            return Err(format!("only Cancel in the panel gets out of this sketch: {}", said.unwrap_or_default()));
        }
        Err(format!("cannot be left: dialog {:?}, sketch {}", self.a.dialog.as_ref().map(|d| d.kind.type_name()), self.a.sketch.is_some()))
    }

    fn fresh_view(&self) -> String {
        let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        construct_io::wire_engine(&mut e);
        looks(&e.recompute(&self.a.doc))
    }

    /// A copy of a body that only stands somewhere else is as good as the body.
    fn copies_hold(&self) -> Result<(), String> {
        let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        construct_io::wire_engine(&mut e);
        let scene = e.recompute(&self.a.doc);
        let k = e.kernel();
        let m = glam::DMat4::from_translation(DVec3::new(31.0, -17.0, 5.0)) * glam::DMat4::from_rotation_z(0.4);
        for b in &scene.bodies {
            let SceneBodyKind::Solid { h, mass } = &b.kind else { continue };
            let h = *h;
            // a thousand kilometres out a number's last digit is more than the kernel's tolerance
            if mass.as_ref().is_some_and(|m| m.bbox_min.abs().max(m.bbox_max.abs()).max_element() > 1e8) {
                continue;
            }
            let loosest = |k: &dyn construct_geom::KernelSession, h| k.edges(h).unwrap_or_default().into_iter().map(|e| k.edge_tolerance(e)).fold(0.0, f64::max);
            let was = loosest(k, h);
            let two = k.transform(h, &m).map_err(|e| format!("{} cannot be copied: {e}", b.name))?.body;
            let now = loosest(k, two);
            // (one hundredth of a thousandth is what a curve that has to be fitted is held to)
            if now > was.max(1e-5) * 1.01 {
                return Err(format!("an edge of a copy of {} is off by {now:.1e}, of the body by {was:.1e}", b.name));
            }
            let clock = Instant::now();
            let first = k.check(h).map_err(|e| e.to_string())?;
            let (one, clock) = (clock.elapsed().as_secs_f64(), Instant::now());
            let second = k.check(two).map_err(|e| e.to_string())?;
            let other = clock.elapsed().as_secs_f64();
            if first.len() != second.len() {
                return Err(format!("the check of a copy of {} says {second:?}, of the body {first:?}", b.name));
            }
            if other > 3.0 + 10.0 * one {
                return Err(format!("the check of a copy of {} takes {other:.1} s, of the body {one:.1} s", b.name));
            }
        }
        Ok(())
    }

    fn view(&mut self) -> String {
        self.shown();
        looks(self.a.scene.as_ref().unwrap())
    }

    /// No two faces or edges of a body may have one name: what is on one would go to the other.
    fn names_differ(&self) -> Result<(), String> {
        for b in self.a.scene.iter().flat_map(|s| &s.bodies) {
            for names in [&b.face_names, &b.edge_names] {
                let mut seen = std::collections::HashSet::new();
                if let Some(n) = names.iter().find(|n| !seen.insert(*n)) {
                    return Err(format!("two of {} are both called {n}", b.name));
                }
            }
        }
        Ok(())
    }

    fn same_as(&mut self, view: &str, when: &str) -> Result<(), String> {
        let now = self.view();
        self.names_differ()?;
        if now == view { Ok(()) } else { Err(format!("the view {when} is not what it was: {}", first_difference(view, &now))) }
    }

    fn same_as_fresh(&mut self, when: &str) -> Result<(), String> {
        let (now, new) = (self.view(), self.fresh_view());
        self.names_differ()?;
        if now == new { Ok(()) } else { Err(format!("the view {when} is not that of a new engine: {}", first_difference(&now, &new))) }
    }
}

fn start(seed: u64) -> Run {
    let mut r = Run::new();
    let mut d = Document::new("session");
    let mut add = |c: Command| c.apply(&mut d).unwrap();
    add(Command::SetParam { name: "width".into(), expr: "12 mm".into(), comment: String::new() });
    match seed % 4 {
        0 => {}
        1 => {
            add(Command::AddFeature { name: None, kind: sized("20 mm"), index: None });
        }
        n => {
            add(Command::AddFeature { name: None, kind: sized("30 mm"), index: None });
            let mut sk = Sketch2d::default();
            let p: Vec<_> = [[5.0, 5.0], [20.0, 5.0], [20.0, 15.0], [5.0, 15.0]].iter().map(|p| sk.add_point(p[0], p[1])).collect();
            for i in 0..4 {
                sk.add_line(p[i], p[(i + 1) % 4]);
            }
            add(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(if n == 2 { OriginPlane::XY } else { OriginPlane::XZ }), sketch: sk, projected: vec![] }, index: None });
            if n == 3 {
                let kind = PrimitiveKind::Cylinder { radius: "8 mm".into(), height: "40 mm".into() };
                add(Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["50".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] }, index: None });
            }
        }
    }
    r.a.reset_doc(d, None);
    r.shown();
    r.frame(vec![]);
    r.frame(vec![]);
    r
}

/// Goes through the steps and says what is wrong, if anything.
fn session(seed: u64, steps: &[Step], seen: &mut Seen) -> Result<(), String> {
    let clock = Instant::now();
    let mut r = start(seed);
    seen.time[0] += clock.elapsed().as_secs_f64();
    let (first, first_view) = (r.a.doc.clone(), r.view());
    let name = first.meta.name.clone();
    let mut known = (r.a.hist.revision, json(&r.a.doc));
    let mut logged = r.a.log.len();
    let mut steps_known = r.a.hist.undo_len();
    rfd::files(None, 0);
    rfd::written();
    if seed >= THIRD {
        linked(&folder("linked"));
        // long enough for what is milled here
        r.a.mill_settings.tool.flute_length = 60.0;
        if seed >= MILLING {
            // the whole panel at once
            r.size = egui::vec2(2600.0, 2200.0);
            r.frame(vec![]);
        }
    }
    for (i, s) in steps.iter().enumerate() {
        let began = Instant::now();
        NOW.lock().unwrap_or_else(|e| e.into_inner()).insert(seed, (began, format!("step {i} {s:?}")));
        r.go(s, seen);
        // the question about unsaved work is answered with Cancel, and the home page left again
        r.a.confirm = None;
        r.a.home = false;
        if r.a.doc.meta.name != name {
            // File > New: another design, with nothing of this one
            seen.left += 1;
            return Ok(());
        }
        seen.time[1] += began.elapsed().as_secs_f64();
        if std::env::var_os("CONSTRUCT_TELL").is_some_and(|t| t == "2") {
            println!("step {i} {s:?}: {}", serde_json::to_string(&r.a.dialog.as_ref().map(|d| &d.kind)).unwrap().chars().take(600).collect::<String>());
        }
        r.settle();
        let kernel = Instant::now();
        // now and then it is stopped after some milliseconds
        let chance = seed.wrapping_mul(31).wrapping_add(i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32;
        if chance % 8 == 0 {
            r.a.pump();
            std::thread::sleep(std::time::Duration::from_millis(chance / 8 % 40));
            r.a.pump();
            if r.a.want != r.a.scene_rev {
                // (a step that only changed the one before goes with it)
                let changed = r.a.hist.revision != known.0 && r.a.hist.undo_len() != steps_known;
                r.a.stop_work();
                let now = json(&r.a.doc);
                if changed && r.a.sketch.is_none() && now != known.1 {
                    return Err(format!("stopped it is not what it was: step {i} {s:?}: {}", first_difference(&known.1, &now)));
                }
                seen.stopped += 1;
            }
        }
        // whoever waits that long presses Stop
        while kernel.elapsed().as_secs() < 20 && (r.a.sent != r.a.want || r.a.scene_rev != r.a.want) {
            r.a.pump();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        if r.a.scene_rev != r.a.want {
            r.a.stop_work();
            seen.long += 1;
            // some steps do not listen: the session ends with that
            while kernel.elapsed().as_secs() < 80 && (r.a.sent != r.a.want || r.a.scene_rev != r.a.want) {
                r.a.pump();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if r.a.scene_rev != r.a.want {
                let last = r.a.hist.can_redo().map(String::from).or(r.a.dialog.as_ref().map(|d| d.name.clone()));
                seen.deaf.push(format!("session {seed}, step {i} {s:?}: {}", last.unwrap_or_default()));
                return Ok(());
            }
        }
        r.put_away();
        seen.time[2] += kernel.elapsed().as_secs_f64();
        let took = began.elapsed().as_millis();
        if took > 1500 {
            seen.slow.push((took, seed));
            if std::env::var_os("CONSTRUCT_TELL").is_some() {
                let last = r.a.dialog.as_ref().map(|d| &d.kind).or(r.a.doc.features.last().map(|f| &f.kind));
                println!("{took} ms: step {i} {s:?}: {}", serde_json::to_string(&last).unwrap().chars().take(500).collect::<String>());
            }
        }
        for st in r.a.scene.iter().flat_map(|s| s.status.values()) {
            for e in st.errors.iter().filter(|e| e.contains("broke down")) {
                seen.broke.entry(e.clone()).or_insert((0, seed)).0 += 1;
            }
        }
        for (t, _) in r.a.log[logged.min(r.a.log.len())..].iter().filter(|l| l.1) {
            seen.said.entry(sort_of(t)).or_insert((0, seed, t.clone())).0 += 1;
            if t.starts_with("Not saved, as it must not be run") {
                return Err(format!("a program that must not be run: step {i} {s:?}: {t}"));
            }
        }
        if let Some(e) = r.a.mills_refusal().filter(|e| unsound(e)) {
            return Err(format!("a milling program that must not be run: step {i} {s:?}: {e}"));
        }
        logged = r.a.log.len();
        for p in rfd::written() {
            // some are written by the worker, after this
            r.a.pump();
            let kind = p.extension().unwrap_or_default().to_string_lossy().to_string();
            *seen.files.entry(format!("{kind}{}", if p.exists() { "" } else { " (not there)" })).or_default() += 1;
            if kind == "construct" && p.exists() {
                construct_io::load(&p).map_err(|e| format!("what was saved cannot be opened: {e}"))?;
            }
        }
        let now = json(&r.a.doc);
        if r.a.hist.revision == known.0 && now != known.1 {
            return Err(format!("changed without a step in the history: step {i} {s:?}: {}", first_difference(&known.1, &now)));
        }
        if matches!(s, Step::Look(_) | Step::Orbit(..)) && now != known.1 {
            return Err(format!("changed by looking: step {i} {s:?}: {}", first_difference(&known.1, &now)));
        }
        known = (r.a.hist.revision, now);
        steps_known = r.a.hist.undo_len();
    }
    let clock = Instant::now();
    r.leave()?;
    r.put_away();
    let last = r.a.doc.clone();
    let file = folder("session").join("a.construct");
    construct_io::save_fresh(&last, &file).map_err(|e| format!("cannot be saved: {e}"))?;
    let read = construct_io::load(&file).map_err(|e| format!("cannot be opened again: {e}"))?;
    if read != last {
        return Err(format!("not the same after saving and opening: {}", first_difference(&json(&last), &json(&read))));
    }
    r.same_as_fresh("at the end")?;
    r.copies_hold()?;
    match skins_hold(&last)? {
        0 => {}
        n => *seen.made.entry("Skins that hold".into()).or_default() += n,
    }
    if seed >= ROUNDS {
        let good = rounds_hold(&last).inspect_err(|_| {
            if std::env::var_os("CONSTRUCT_TELL").is_some() {
                println!("{}", json(&last));
            }
        })?;
        *seen.made.entry("Rounds that hold".into()).or_default() += good;
    }
    let [good, took] = sizes_hold(&last).inspect_err(|_| {
        if std::env::var_os("CONSTRUCT_TELL").is_some() {
            println!("{}", json(&last));
        }
    })?;
    *seen.made.entry("Solids as large as drawn".into()).or_default() += good;
    *seen.made.entry("Milliseconds for that".into()).or_default() += took;
    baking_holds(&last, seed, seen)?;
    if (MILLING..SKINS).contains(&seed) {
        // every setup, from the file, with an engine that knows nothing yet
        let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        construct_io::wire_engine(&mut e);
        let scene = e.recompute(&read);
        for s in &read.mill_setups {
            if construct_model::milling::mark(&read, s.id) != construct_model::milling::mark(&last, s.id) {
                return Err(format!("{} counts as changed after saving and opening", s.name));
            }
            let post = construct_slice::tools::Post::ALL[seed as usize % 4];
            match construct_io::milling::job(&read, &scene, &mut e, &s.name).and_then(|j| j.work(post)) {
                Ok(_) => *seen.made.entry("Milling programs".into()).or_default() += 1,
                Err(e) if unsound(&e) => return Err(format!("a milling program that must not be run: {e}")),
                Err(e) => seen.said.entry(sort_of(&e)).or_insert((0, seed, e.clone())).0 += 1,
            }
        }
    }
    let last_view = r.view();
    let steps = r.a.hist.undo_len();
    for k in 0..steps {
        r.a.undo();
        if k == steps / 2 {
            r.same_as_fresh("after undo")?;
        }
    }
    if r.a.doc != first {
        return Err(format!("undone to the start it is not the same: {}", first_difference(&json(&first), &json(&r.a.doc))));
    }
    r.same_as(&first_view, "undone to the start")?;
    for _ in 0..steps {
        r.a.redo();
    }
    if r.a.doc != last {
        return Err(format!("redone to the end it is not the same: {}", first_difference(&json(&last), &json(&r.a.doc))));
    }
    r.same_as(&last_view, "after redo")?;
    seen.time[3] += clock.elapsed().as_secs_f64();
    Ok(())
}

/// Which step each session is at, and since when.
static NOW: std::sync::Mutex<BTreeMap<u64, (Instant, String)>> = std::sync::Mutex::new(BTreeMap::new());

thread_local! {
    static PANIC: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// The same, with a panic as one more fault, named by its place.
fn tried(seed: u64, steps: &[Step], seen: &mut Seen) -> Result<(), String> {
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let old = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |i| {
            PANIC.with(|p| *p.borrow_mut() = i.to_string().replace('\n', " "));
            let quiet = std::thread::current().name().is_some_and(|n| n.contains("session") || n.contains("recompute"));
            if !quiet {
                old(i);
            }
        }));
    });
    let r = catch_unwind(AssertUnwindSafe(|| session(seed, steps, seen))).unwrap_or_else(|_| Err(PANIC.with(|p| p.borrow().clone())));
    NOW.lock().unwrap_or_else(|e| e.into_inner()).remove(&seed);
    r
}

/// What sort of fault it is, whatever the numbers in it.
fn sort_of(e: &str) -> String {
    e.split([':', '[']).next().unwrap().chars().filter(|c| !c.is_ascii_digit()).collect::<String>() + e.split("panicked at ").nth(1).map_or("", |w| w.split(' ').next().unwrap())
}

/// Leaves out steps as long as the same sort of fault stays.
fn shorten(seed: u64, mut steps: Vec<Step>, fault: String) -> (Vec<Step>, String) {
    let (sort, mut fault) = (sort_of(&fault), fault);
    let mut size = steps.len() / 2;
    while size > 0 {
        let mut i = 0;
        while i < steps.len() {
            let mut less = steps.clone();
            less.drain(i..(i + size).min(steps.len()));
            match tried(seed, &less, &mut Seen::default()) {
                Err(e) if sort_of(&e) == sort => (steps, fault) = (less, e),
                _ => i += size,
            }
        }
        size /= 2;
    }
    (steps, fault)
}

/// A few in every run of the tests.
#[test]
fn a_few_random_sessions() {
    for seed in (0..14).chain(SECOND..SECOND + 14).chain(THIRD..THIRD + 8).chain(MILLING..MILLING + 6).chain(SKINS..SKINS + 10).chain(ROUNDS..ROUNDS + 10).chain([10767]) {
        if let Err(e) = tried(seed, &plan(seed), &mut Seen::default()) {
            let (steps, e) = shorten(seed, plan(seed), e);
            panic!("session {seed}: {e}\n{steps:#?}");
        }
    }
}

/// One again, by its number.
#[test]
#[ignore]
fn one_session() {
    let seed = std::env::var("CONSTRUCT_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let r = tried(seed, &plan(seed), &mut Seen::default());
    println!("session {seed}: {r:?}");
    if let Err(e) = r
        && std::env::var_os("CONSTRUCT_TELL").is_none()
    {
        let (steps, e) = shorten(seed, plan(seed), e);
        println!("{e}\n{steps:#?}");
    }
}

/// Many: CONSTRUCT_SECONDS long (30) from CONSTRUCT_SEED on, CONSTRUCT_THREADS at once (4).
#[test]
#[ignore]
fn many_sessions() {
    let env = |n: &str, or: u64| std::env::var(n).ok().and_then(|s| s.parse().ok()).unwrap_or(or);
    let (first, seconds, threads) = (env("CONSTRUCT_SEED", 1000), env("CONSTRUCT_SECONDS", 30), env("CONSTRUCT_THREADS", 4));
    let next = std::sync::atomic::AtomicU64::new(first);
    let all = std::sync::Mutex::new((Seen::default(), BTreeMap::<String, (usize, u64, String)>::new()));
    let since = Instant::now();
    // a step that goes on and on is named while it does
    std::thread::spawn(|| {
        let mut told = std::collections::BTreeSet::new();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            for (seed, (_, step)) in NOW.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|n| n.1.0.elapsed().as_secs() >= 60) {
                if told.insert((*seed, step.clone())) {
                    println!("session {seed} is at this for a minute: {step}");
                }
            }
        }
    });
    std::thread::scope(|s| {
        for t in 0..threads {
            let (next, all) = (&next, &all);
            std::thread::Builder::new()
                .name(format!("session {t}"))
                .stack_size(8 << 20)
                .spawn_scoped(s, move || {
                    while since.elapsed().as_secs() < seconds {
                        let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let mut seen = Seen::default();
                        let r = tried(seed, &plan(seed), &mut seen);
                        let mut guard = all.lock().unwrap();
                        let a = &mut *guard;
                        for (to, from) in [(&mut a.0.opened, seen.opened), (&mut a.0.made, seen.made), (&mut a.0.drawn, seen.drawn), (&mut a.0.marks, seen.marks), (&mut a.0.hits, seen.hits), (&mut a.0.files, seen.files)] {
                            from.into_iter().for_each(|(k, n)| *to.entry(k).or_default() += n);
                        }
                        seen.broke.into_iter().for_each(|(k, (n, s))| a.0.broke.entry(k).or_insert((0, s)).0 += n);
                        seen.said.into_iter().for_each(|(k, (n, s, t))| a.0.said.entry(k).or_insert((0, s, t)).0 += n);
                        a.0.slow.extend(seen.slow);
                        a.0.left += seen.left;
                        a.0.stopped += seen.stopped;
                        a.0.long += seen.long;
                        a.0.deaf.extend(seen.deaf);
                        a.0.time.iter_mut().zip(seen.time).for_each(|(a, b)| *a += b);
                        if let Err(e) = r {
                            a.1.entry(sort_of(&e)).or_insert((0, seed, e)).0 += 1;
                        }
                    }
                })
                .unwrap();
        }
    });
    let done = next.into_inner() - first;
    let (mut seen, faults) = all.into_inner().unwrap();
    println!("{done} sessions in {:.0} s, {:.0} a minute", since.elapsed().as_secs_f64(), done as f64 * 60.0 / since.elapsed().as_secs_f64());
    println!("opened {:?}\nnever opened {:?}", seen.opened, tools().into_iter().filter(|t| !seen.opened.contains_key(*t)).collect::<Vec<_>>());
    println!("reached OK {:?}\ndrawn {:?}", seen.made, seen.drawn);
    println!("marks clicked {:?}\nended early with a new design {}", seen.marks, seen.left);
    println!("widgets clicked: {} sorts, {} clicks\nfiles written {:?}", seen.hits.len(), seen.hits.values().sum::<usize>(), seen.files);
    if std::env::var_os("CONSTRUCT_HITS").is_some() {
        seen.hits.iter().for_each(|(k, n)| println!("  hit {n} {k}"));
        seen.said.iter().for_each(|(_, (n, s, t))| println!("  said {n} from session {s}: {}", t.chars().take(220).collect::<String>()));
    }
    println!("seconds in all threads: start {:.0?}", seen.time);
    seen.slow.sort();
    println!("slow steps (ms, session) {} {:?}", seen.slow.len(), seen.slow.iter().rev().take(8).collect::<Vec<_>>());
    println!("stopped {}, and {} that took over 20 s\nkernel panics {}", seen.stopped, seen.long, seen.broke.len());
    seen.deaf.iter().for_each(|t| println!("  not stopped within a minute: {t}"));
    seen.broke.iter().for_each(|(k, (n, s))| println!("  {n} from session {s}: {k}"));
    println!("FAULTS {}", faults.len());
    for (n, seed, e) in faults.values() {
        println!("  {n} from session {seed}: {e}");
    }
}
