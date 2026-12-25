//! Manufacture, milling setups: the list, one setup step by step, its picture in the view, and
//! its programs. What is typed goes into the design once the field is left and all of it makes
//! sense; a program is only written from what is in the design.
use super::sim::{BAD, DONE, NEED, Step, amount_field, mark, step};
use super::*;
use construct_io::milling::{Job as Given, Milled, STOPPED, file_names};
use construct_model::milling::*;
use construct_slice::ownpost::Named;
use construct_slice::tools::{CutterKind, LibTool, Post};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// What clicks in the view go to.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pick {
    Part,
    Held,
    Stock,
    Up,
    Zero,
}

/// A setup worked out, and what for.
struct Found {
    id: u32,
    mark: String,
    post: Post,
    is: Result<Box<Milled>, String>,
}

#[derive(Default)]
pub(super) struct Mills {
    /// The setup and the operation shown.
    open: Option<u32>,
    op: Option<u32>,
    /// The setups as they are typed, and what the design had when that began.
    draft: Option<(Vec<MillSetup>, Vec<MillSetup>)>,
    pick: Option<Pick>,
    number: u64,
    /// The state of the design and the setup asked about, and the answer.
    asked: Option<(u64, u32)>,
    given: Option<Result<Box<Given>, String>>,
    run: Option<(Receiver<Result<Box<Milled>, String>>, u32, String, Post)>,
    /// Ends what is being worked out.
    stop: Arc<AtomicBool>,
    found: Option<Found>,
    /// What the setups' programs hang on, by the state of the design.
    marks: Option<(u64, Vec<(u32, String)>)>,
    no_paths: bool,
}

const WAYS: [(&str, OriginAxis, bool); 6] = [("+Z", OriginAxis::Z, false), ("-Z", OriginAxis::Z, true), ("+X", OriginAxis::X, false), ("-X", OriginAxis::X, true), ("+Y", OriginAxis::Y, false), ("-Y", OriginAxis::Y, true)];
const COLOURS: [[f32; 3]; 5] = [[0.95, 0.65, 0.2], [0.3, 0.9, 0.4], [0.9, 0.3, 0.9], [0.35, 0.7, 1.0], [0.85, 0.85, 0.3]];
const NOT_RUN: &str = "Checked by reading the G-code line by line, not on a machine.";

fn shape(k: CutterKind) -> CutterShape {
    match k {
        CutterKind::FlatEnd => CutterShape::Flat,
        CutterKind::BallEnd => CutterShape::Ball,
        CutterKind::Drill => CutterShape::Drill,
    }
}

fn cutter(t: &LibTool) -> Cutter {
    Cutter { name: t.name.clone(), shape: shape(t.kind), diameter: t.diameter, flutes: t.flutes, flute_length: t.flute_length, stickout: t.stickout, number: t.number }
}

/// The same way the other way round, for the other side of a part.
fn over(up: &Up) -> Option<Up> {
    match up {
        Up::Along { axis, against } => Some(Up::Along { axis: *axis, against: !against }),
        Up::Face(_) => None,
    }
}

fn choose<T: PartialEq + Copy>(ui: &mut egui::Ui, key: &str, now: &mut T, all: &[(T, &str)]) {
    let shown = all.iter().find(|a| a.0 == *now).map_or("", |a| a.1);
    let r = egui::ComboBox::from_id_salt(key).selected_text(shown).show_ui(ui, |ui| {
        for (i, (v, name)) in all.iter().enumerate() {
            let r = ui.selectable_value(now, *v, *name);
            mark(ui, &format!("{key}-{i}"), &r);
        }
    });
    mark(ui, key, &r.response);
}

fn field(ui: &mut egui::Ui, key: &str, label: &str, text: &mut String, scene: &Scene, dim: construct_params::Dim) {
    ui.horizontal(|ui| {
        ui.label(label);
        let r = amount_field(ui, text, 60.0);
        mark(ui, key, &r);
        if !text.trim().is_empty()
            && let Err(e) = scene.params.eval_field(text, dim)
        {
            ui.colored_label(BAD, "!").on_hover_text(e.to_string());
        }
    });
}

fn number(ui: &mut egui::Ui, key: &str, label: &str, v: &mut f64, range: std::ops::RangeInclusive<f64>, unit: &str) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        let r = ui.add(egui::DragValue::new(v).range(range).speed(0.1).max_decimals(3).suffix(unit));
        mark(ui, key, &r);
        r.changed()
    })
    .inner
}

/// Low, middle or high along each way, in the words of someone in front of the machine.
fn sides(ui: &mut egui::Ui, at: &mut [Side; 3]) {
    const WORDS: [[&str; 3]; 3] = [["left", "middle", "right"], ["front", "middle", "back"], ["bottom", "halfway up", "top"]];
    ui.horizontal(|ui| {
        for (k, w) in WORDS.iter().enumerate() {
            choose(ui, &format!("mill-at-{k}"), &mut at[k], &[(Side::Low, w[0]), (Side::Middle, w[1]), (Side::High, w[2])]);
        }
    });
}

impl App {
    pub(super) fn milling(&self) -> bool {
        self.mills.run.is_some()
    }

    #[cfg(test)]
    pub(super) fn mills_open(&mut self, id: u32) {
        (self.mills.open, self.mills.op, self.mills.pick) = (Some(id), None, None);
    }

    #[cfg(test)]
    pub(super) fn mills_wait(&self) -> bool {
        // (what the engine has not answered comes with the next answer of the engine)
        self.milling()
    }

    /// Why there is no program, once one was asked for.
    #[cfg(test)]
    pub(super) fn mills_refusal(&self) -> Option<String> {
        self.mills.found.as_ref().and_then(|f| f.is.as_ref().err().cloned())
    }

    fn mills_shown(&self) -> bool {
        self.ui_cfg.space == Space::Manufacture && self.camlib.tab == 1
    }

    /// What the picture hangs on besides `cam_rev`.
    pub(super) fn mills_key(&self) -> (bool, Option<u32>, bool) {
        (self.mills_shown(), self.mills.open, self.mills.no_paths)
    }

    pub(super) fn mills_leave(&mut self) -> bool {
        self.mills.pick.take().is_some()
    }

    pub(super) fn mills_prompt(&self) -> Option<&'static str> {
        if !self.mills_shown() {
            return None;
        }
        Some(match self.mills.pick? {
            Pick::Part => "Click the bodies that are milled; click one again to take it out  (Esc when done)",
            Pick::Held => "Click the bodies that hold the part; click one again to take it out  (Esc when done)",
            Pick::Stock => "Click the body the stock is",
            Pick::Up => "Click the flat face that is up on the machine",
            Pick::Zero => "Click the point where zero is: a corner, a round edge, the middle of an edge or a face",
        })
    }

    /// A click in the view while something is picked for a setup.
    pub(super) fn mills_click(&mut self, hit: &Option<Hit>) -> bool {
        let Some(pick) = self.mills.pick.filter(|_| self.mills_shown()) else { return false };
        let on = hit.as_ref().and_then(|h| self.hit_to_sel(h));
        let body = match &on {
            Some(Sel::Face { body, .. } | Sel::Edge { body, .. }) | Some(Sel::Body(body)) => Some(*body),
            _ => None,
        };
        let spot = if pick == Pick::Zero { self.over_vertex.clone().or_else(|| self.over_part.clone()).or(on.clone()).and_then(|s| align_pick(Some(s), self.scene.as_deref())) } else { None };
        let mut all = self.mills.draft.take().map_or_else(|| self.doc.mill_setups.clone(), |d| d.0);
        let Some(s) = all.iter_mut().find(|s| Some(s.id) == self.mills.open) else { return true };
        let turn = |list: &mut Vec<BodyId>, b: BodyId| match list.iter().position(|x| *x == b) {
            Some(i) => drop(list.remove(i)),
            None => list.push(b),
        };
        let mut taken = true;
        match (pick, body, on, spot) {
            (Pick::Part, Some(b), ..) => {
                s.fixtures.retain(|x| *x != b);
                turn(&mut s.bodies, b);
                taken = false;
            }
            (Pick::Held, Some(b), ..) => {
                s.bodies.retain(|x| *x != b);
                turn(&mut s.fixtures, b);
                taken = false;
            }
            (Pick::Stock, Some(b), ..) => s.stock = Stock::Body(b),
            (Pick::Up, _, Some(Sel::Face { body, name, hint }), _) => s.up = Up::Face(FaceRef { body, name, hint: Some(hint) }),
            (Pick::Zero, _, _, Some(p)) => s.zero = Zero::Point(p),
            _ => taken = false,
        }
        if taken {
            self.mills.pick = None;
        }
        self.mills_take(all);
        true
    }

    /// Puts changed setups into the design, or keeps them as they are typed while they make no
    /// sense yet.
    fn mills_take(&mut self, all: Vec<MillSetup>) {
        if all == self.doc.mill_setups {
            self.mills.draft = None;
        } else if check(&all).is_err() {
            self.mills.draft = Some((all, self.doc.mill_setups.clone()));
        } else {
            self.mills.draft = None;
            self.apply(Command::SetMillSetups { setups: all });
        }
    }

    /// The part, stock and zero of a setup, from the engine.
    pub(super) fn mills_given(&mut self, number: u64, r: Result<Given, String>) {
        if number == self.mills.number {
            self.mills.given = Some(r.map(Box::new));
            self.cam_rev += 1;
        }
    }

    fn mill_mark(&mut self, id: u32) -> String {
        if self.mills.marks.as_ref().is_none_or(|m| m.0 != self.want) {
            let all = self.doc.mill_setups.iter().map(|s| (s.id, construct_model::milling::mark(&self.doc, s.id))).collect();
            self.mills.marks = Some((self.want, all));
        }
        self.mills.marks.iter().flat_map(|m| &m.1).find(|m| m.0 == id).map(|m| m.1.clone()).unwrap_or_default()
    }

    /// An operation with a cutter of the library that can do it, and speeds for the material chosen.
    fn new_operation(&self, s: &MillSetup, kind: MillKind) -> Option<MillOperation> {
        let before = s.operations.iter().rev().map(|o| &o.cutter).find(|c| kind.takes(c.shape));
        // one near 6 mm that reaches down the part; if none does, the longest
        let deep = self.mill_depth(s);
        let better = |a: &&LibTool, b: &&LibTool| {
            let short = |t: &LibTool| (deep - t.flute_length).max(0.0);
            short(a).total_cmp(&short(b)).then((a.diameter - 6.0).abs().total_cmp(&(b.diameter - 6.0).abs()))
        };
        let t = self.camlib.tools.iter().filter(|t| kind.takes(shape(t.kind))).min_by(better)?;
        let title = kind.title();
        let name = (1..).map(|n| if n == 1 { title.to_string() } else { format!("{title} {n}") }).find(|n| s.operations.iter().all(|o| o.name != *n))?;
        let id = s.operations.iter().map(|o| o.id).max().unwrap_or(0) + 1;
        let mut o = MillOperation { id, name, cutter: before.cloned().unwrap_or_else(|| cutter(t)), kind, ..Default::default() };
        self.speeds(&mut o);
        Some(o)
    }

    /// About how deep a setup goes: the height of the part as it stands, and of what is over it.
    fn mill_depth(&self, s: &MillSetup) -> f64 {
        let up = match &s.up {
            Up::Along { axis, .. } => [DVec3::X, DVec3::Y, DVec3::Z][*axis as usize],
            // known once the engine has looked at the face
            Up::Face(_) => self.mills.given.as_ref().and_then(|g| g.as_ref().ok()).map_or(DVec3::Z, |g| g.look().turn.row(2)),
        };
        let part = |b: &construct_model::engine::SceneBody| if s.bodies.is_empty() { b.visible && !s.fixtures.contains(&b.id) } else { s.bodies.contains(&b.id) };
        let heights = self.scene.iter().flat_map(|x| &x.bodies).filter(|b| part(b)).flat_map(|b| &b.mesh.positions).map(|p| DVec3::from(p.map(f64::from)).dot(up));
        let (lo, hi) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), h| (a.min(h), b.max(h)));
        if hi > lo { hi - lo + 1.0 } else { 0.0 }
    }

    /// Starting values for the cutter in the material chosen.
    fn speeds(&self, o: &mut MillOperation) -> bool {
        let c = &o.cutter;
        let kind = match c.shape {
            CutterShape::Flat => CutterKind::FlatEnd,
            CutterShape::Ball => CutterKind::BallEnd,
            CutterShape::Drill => CutterKind::Drill,
        };
        let carbide = self.camlib.tools.iter().find(|t| t.number == c.number).is_none_or(|t| t.carbide);
        let t = LibTool { name: c.name.clone(), kind, diameter: c.diameter, flutes: c.flutes, flute_length: c.flute_length, stickout: c.stickout, carbide, number: c.number };
        let Some(sf) = construct_slice::tools::WORK_MATERIALS.get(self.camlib.material).and_then(|m| construct_slice::tools::speeds_feeds(&t, m.0, self.camlib.max_rpm)) else { return false };
        (o.rpm, o.feed, o.plunge) = (sf.rpm.round(), sf.feed.round(), sf.plunge.round());
        let deep = format!("{} mm", sim::trim(sf.stepdown));
        match &mut o.kind {
            MillKind::Clear(k) => (k.stepdown, k.stepover) = (deep, if sf.stepover > 0.0 { sf.stepover.min(if k.even { 0.5 } else { 1.0 }) } else { k.stepover }),
            MillKind::Walls(k) => k.stepdown = deep,
            MillKind::Drill(k) => k.peck = deep,
            MillKind::Finish(_) => {}
        }
        true
    }

    /// What the present settings of the panel without setups make, as a setup.
    pub(super) fn keep_as_setup(&mut self) {
        let m = self.mill_settings.clone();
        let mm = |v: f64| format!("{} mm", sim::trim(v));
        let mut all = self.doc.mill_setups.clone();
        let lib = self.camlib.selected.and_then(|i| self.camlib.tools.get(i)).filter(|t| t.cam_tool() == m.tool);
        let c = lib.map_or_else(|| Cutter { name: mm(m.tool.diameter), diameter: m.tool.diameter, flutes: m.tool.flutes, flute_length: m.tool.flute_length, ..Default::default() }, cutter);
        let op = |id, kind: MillKind| MillOperation { id, name: kind.title().into(), off: false, cutter: c.clone(), rpm: m.spindle_rpm, feed: m.feed, plunge: m.plunge_feed, kind };
        let mut operations = vec![op(1, MillKind::Clear(Clear { even: false, stepover: m.stepover, stepdown: mm(m.stepdown), leave: mm(m.allowance), bottom: String::new() }))];
        if m.finish {
            operations.push(op(2, MillKind::Walls(Walls { stepdown: mm(m.stepdown), ..Default::default() })));
        }
        let s = MillSetup { id: free_id(&all), name: free_name(&all), stock: Stock::Around { side: mm(m.stock_margin), above: mm(m.stock_top), below: String::new() }, zero: Zero::Origin, clearance: mm(m.clearance), operations, ..Default::default() };
        self.mills.open = Some(s.id);
        all.push(s);
        self.mills_take(all);
        if m.drill_max_diameter > 0.0 {
            self.info("The setup has no drilling yet: add it with a drill of the holes' size.");
        }
    }

    pub(super) fn mills_ui(&mut self, ui: &mut egui::Ui, s: &Scene) {
        // an undo, or another design, ends what was being typed
        if self.mills.draft.as_ref().is_some_and(|d| d.1 != self.doc.mill_setups) {
            self.mills.draft = None;
        }
        let had = self.doc.mill_setups.clone();
        let mut all = self.mills.draft.as_ref().map_or_else(|| had.clone(), |d| d.0.clone());
        if !all.iter().any(|x| Some(x.id) == self.mills.open) {
            (self.mills.open, self.mills.pick) = (None, None);
        }
        self.mills_list(ui, &mut all);
        if let Some(i) = all.iter().position(|x| Some(x.id) == self.mills.open) {
            ui.separator();
            if all[i].unread.is_some() {
                ui.colored_label(BAD, "A newer Construct made this setup. It is kept as it is, but no program can be made from it here.");
            } else {
                self.mill_setup_ui(ui, s, &mut all, i);
            }
        }
        // while a field is typed in or dragged, the design waits
        let busy = ui.ctx().egui_wants_keyboard_input() || ui.input(|i| i.pointer.any_down());
        if self.doc.mill_setups != had {
            // saving has just noted what was written: this copy is older than that
        } else if busy && all != self.doc.mill_setups {
            self.mills.draft = Some((all, self.doc.mill_setups.clone()));
        } else {
            self.mills_take(all);
        }
        self.mills_ask();
        self.mills_pump(ui);
        self.take_marks(ui);
    }

    fn mills_list(&mut self, ui: &mut egui::Ui, all: &mut Vec<MillSetup>) {
        ui.strong("Setups");
        if all.is_empty() {
            ui.label(RichText::new("A setup is the part clamped one way: its stock, where zero is, and what is cut in what order. It is kept with the design.").weak().small());
        }
        let mut change: Option<Vec<MillSetup>> = None;
        for i in 0..all.len() {
            let (id, name) = (all[i].id, all[i].name.clone());
            let old = all[i].written.as_ref().is_some_and(|w| w.mark != self.mill_mark(id));
            ui.horizontal(|ui| {
                let on = self.mills.open == Some(id);
                let r = ui.selectable_label(on, format!("{}. {name}", i + 1));
                mark(ui, &format!("mill-setup-{i}"), &r);
                if r.clicked() {
                    (self.mills.open, self.mills.op, self.mills.pick) = ((!on).then_some(id), None, None);
                    self.cam_rev += 1;
                }
                if old {
                    ui.colored_label(NEED, "changed since it was written");
                }
                let menu = ui.menu_button("…", |ui| {
                    let item = |ui: &mut egui::Ui, key: &str, label: &str, can: bool| {
                        let r = ui.add_enabled(can, egui::Button::new(label));
                        mark(ui, &format!("mill-{key}"), &r);
                        if r.clicked() {
                            ui.close();
                        }
                        r.clicked()
                    };
                    let mut to = all.clone();
                    if item(ui, "up", "Move up", i > 0) {
                        to.swap(i - 1, i);
                    }
                    if item(ui, "down", "Move down", i + 1 < all.len()) {
                        to.swap(i, i + 1);
                    }
                    if item(ui, "copy", "Copy", all[i].unread.is_none()) {
                        let copy = MillSetup { id: free_id(all), name: free_name(all), written: None, ..all[i].clone() };
                        self.mills.open = Some(copy.id);
                        to.insert(i + 1, copy);
                    }
                    if item(ui, "delete", "Delete", true) {
                        to.remove(i);
                    }
                    if to != *all {
                        change = Some(to);
                    }
                });
                mark(ui, &format!("mill-menu-{i}"), &menu.response);
            });
        }
        if let Some(to) = change {
            // the order means something: a setup comes after the one it starts from
            match check(&to) {
                Ok(()) => *all = to,
                Err(e) => self.error(e),
            }
        }
        ui.horizontal(|ui| {
            let r = ui.button("+ Setup").on_hover_text("the part clamped one way");
            mark(ui, "mill-add", &r);
            if r.clicked() {
                let mut s = MillSetup { id: free_id(all), name: free_name(all), ..Default::default() };
                for k in [MillKind::Clear(Clear::default()), MillKind::Walls(Walls::default())] {
                    s.operations.extend(self.new_operation(&s, k));
                }
                (self.mills.open, self.mills.op) = (Some(s.id), None);
                all.push(s);
            }
            let from = all.iter().find(|s| Some(s.id) == self.mills.open).filter(|s| s.unread.is_none()).and_then(|s| Some((s.clone(), over(&s.up)?)));
            let r = ui.add_enabled(from.is_some(), egui::Button::new("+ Other side")).on_hover_text("the part turned over: what this setup leaves is the stock");
            mark(ui, "mill-over", &r);
            if let Some((s, up)) = from.filter(|_| r.clicked()) {
                let new = MillSetup { id: free_id(all), name: free_name(all), stock: Stock::LeftBy(s.id), up, fixtures: vec![], written: None, zero: if matches!(s.zero, Zero::Stock(_)) { s.zero.clone() } else { Zero::default() }, ..s.clone() };
                (self.mills.open, self.mills.op) = (Some(new.id), None);
                let at = all.iter().position(|x| x.id == s.id).map_or(all.len(), |i| i + 1);
                all.insert(at, new);
            }
        });
    }

    fn mill_setup_ui(&mut self, ui: &mut egui::Ui, scene: &Scene, all: &mut Vec<MillSetup>, i: usize) {
        use construct_params::Dim;
        let wrong = check(all).err();
        let before: Vec<(u32, String)> = all[..i].iter().map(|s| (s.id, s.name.clone())).collect();
        let selected = self.sel_bodies();
        let look = self.mills.given.as_ref().and_then(|g| g.as_ref().ok()).map(|g| g.look());
        let s = &mut all[i];
        let id = s.id;
        let body = |b: &BodyId| scene.body(*b).map_or_else(|| "a body that is gone".to_string(), |b| b.name.clone());
        let named = |v: &[BodyId]| v.iter().map(body).collect::<Vec<_>>().join(", ");
        // bodies already selected are taken at once
        let pick = std::cell::Cell::new(self.mills.pick);
        let bodies = |ui: &mut egui::Ui, key: &str, me: Pick, list: &mut Vec<BodyId>, none: &str| {
            ui.label(if list.is_empty() { none.to_string() } else { named(list) });
            ui.horizontal(|ui| {
                let on = pick.get() == Some(me);
                let r = ui.add(if on { egui::Button::selectable(true, "Done picking") } else { egui::Button::new(if selected.is_empty() { "Pick bodies" } else { "Use selected bodies" }) });
                mark(ui, key, &r);
                if r.clicked() {
                    if !on && !selected.is_empty() {
                        *list = selected.clone();
                    } else {
                        pick.set((!on).then_some(me));
                    }
                }
                if !list.is_empty() && ui.small_button("Clear").clicked() {
                    list.clear();
                }
            });
        };

        ui.horizontal(|ui| {
            ui.label("Name");
            let r = ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(150.0));
            mark(ui, "mill-name", &r);
        });
        step(ui, 1, "Part", Step::Done, |ui| {
            bodies(ui, "mill-part", Pick::Part, &mut s.bodies, "All visible solids that are not stock or clamps.");
        });
        step(ui, 2, "Stock", Step::Done, |ui| {
            let mut now = match &s.stock { Stock::Around { .. } => 0, Stock::Box { .. } => 1, Stock::Cylinder { .. } => 2, Stock::Body(_) => 3, Stock::LeftBy(_) => 4 };
            let was = now;
            let mut kinds = vec![(0, "Box round the part"), (1, "Box of a size"), (2, "Round bar, standing"), (3, "A body")];
            if !before.is_empty() {
                kinds.push((4, "What another setup leaves"));
            }
            choose(ui, "mill-stock", &mut now, &kinds);
            if now != was {
                let mm = |v: f64| format!("{} mm", sim::trim((v * 10.0).ceil() / 10.0));
                let size = look.as_ref().map_or(DVec3::splat(50.0), |l| l.part[1] - l.part[0]);
                match now {
                    1 => s.stock = Stock::Box { size: [mm(size.x + 10.0), mm(size.y + 10.0), mm(size.z + 1.0)], at: [Side::Middle, Side::Middle, Side::Low] },
                    2 => s.stock = Stock::Cylinder { diameter: mm(size.truncate().length() + 2.0), height: mm(size.z + 1.0), at: Side::Low },
                    3 => match selected.first() {
                        Some(b) => s.stock = Stock::Body(*b),
                        None => pick.set(Some(Pick::Stock)),
                    },
                    4 => s.stock = Stock::LeftBy(before[before.len() - 1].0),
                    _ => s.stock = Stock::default(),
                }
            }
            if pick.get() == Some(Pick::Stock) {
                ui.colored_label(NEED, "Click the body in the view.");
            }
            match &mut s.stock {
                Stock::Around { side, above, below } => {
                    field(ui, "mill-side", "more at the sides", side, scene, Dim::LENGTH);
                    field(ui, "mill-above", "more on top", above, scene, Dim::LENGTH);
                    field(ui, "mill-below", "more below", below, scene, Dim::LENGTH);
                }
                Stock::Box { size, at } => {
                    sim::three_fields(ui, "", size, "", Some("mill-size"));
                    ui.label("The part is flush with it, or in its middle:");
                    sides(ui, at);
                }
                Stock::Cylinder { diameter, height, at } => {
                    field(ui, "mill-diameter", "diameter", diameter, scene, Dim::LENGTH);
                    field(ui, "mill-height", "height", height, scene, Dim::LENGTH);
                    choose(ui, "mill-bar-at", at, &[(Side::Low, "flush with the part's bottom"), (Side::Middle, "the part halfway up"), (Side::High, "flush with the part's top")]);
                }
                Stock::Body(b) => {
                    ui.label(body(b));
                }
                Stock::LeftBy(of) => {
                    let names: Vec<(u32, &str)> = before.iter().map(|b| (b.0, b.1.as_str())).collect();
                    choose(ui, "mill-left", of, &names);
                }
            }
        });
        step(ui, 3, "Held by", Step::Optional, |ui| {
            bodies(ui, "mill-held", Pick::Held, &mut s.fixtures, "Nothing given: keep clamps clear of the paths yourself.");
            if !s.fixtures.is_empty() {
                ui.label(RichText::new("The cutter stays 1 mm away from them, on rapid moves too.").weak().small());
            }
        });
        step(ui, 4, "Up and zero", Step::Done, |ui| {
            ui.horizontal(|ui| {
                ui.label("Up is");
                let mut now = match &s.up { Up::Along { axis, against } => WAYS.iter().position(|w| (w.1, w.2) == (*axis, *against)).unwrap_or(0), Up::Face(_) => 6 };
                let was = now;
                let kinds: Vec<(usize, &str)> = WAYS.iter().enumerate().map(|(k, w)| (k, w.0)).chain([(6, "a face")]).collect();
                choose(ui, "mill-way", &mut now, &kinds);
                if now != was {
                    match WAYS.get(now) {
                        Some(w) => s.up = Up::Along { axis: w.1, against: w.2 },
                        None => pick.set(Some(Pick::Up)),
                    }
                }
                if matches!(s.up, Up::Face(_)) && ui.small_button("Pick another").clicked() {
                    pick.set(Some(Pick::Up));
                }
            });
            field(ui, "mill-turned", "turned about it by", &mut s.turned, scene, Dim::ANGLE);
            ui.horizontal(|ui| {
                ui.label("Zero is");
                let mut now = match &s.zero { Zero::Stock(_) => 0, Zero::Part(_) => 1, Zero::Point(_) => 2, Zero::Origin => 3 };
                let was = now;
                choose(ui, "mill-zero", &mut now, &[(0, "on the stock"), (1, "on the part"), (2, "a point"), (3, "the design's origin")]);
                if now != was {
                    let at = match &s.zero { Zero::Stock(a) | Zero::Part(a) => *a, _ => [Side::Low, Side::Low, Side::High] };
                    match now {
                        0 => s.zero = Zero::Stock(at),
                        1 => s.zero = Zero::Part(at),
                        2 => pick.set(Some(Pick::Zero)),
                        _ => s.zero = Zero::Origin,
                    }
                }
                let mut g = s.wcs;
                choose(ui, "mill-wcs", &mut g, &[(54, "G54"), (55, "G55"), (56, "G56"), (57, "G57"), (58, "G58"), (59, "G59")]);
                s.wcs = g;
            });
            if let Zero::Stock(at) | Zero::Part(at) = &mut s.zero {
                sides(ui, at);
            }
            if matches!(s.zero, Zero::Point(_)) && ui.small_button("Pick another point").clicked() {
                pick.set(Some(Pick::Zero));
            }
            if let Some(t) = pick.get().filter(|p| matches!(p, Pick::Up | Pick::Zero)) {
                ui.colored_label(NEED, if t == Pick::Up { "Click a flat face in the view." } else { "Click a point in the view." });
            }
            field(ui, "mill-clearance", "rapid moves over it by", &mut s.clearance, scene, Dim::LENGTH);
            if let Some(l) = &look {
                ui.label(RichText::new(format!("Up: {}. To the right: {}. To the back: {}.", l.up, l.right, l.back)).small());
                ui.label(RichText::new(format!("Zero, G{}: {}.", s.wcs, l.zero)).small());
            }
        });
        self.mills.pick = pick.get();
        let state = if s.operations.iter().any(|o| !o.off) { Step::Done } else { Step::Need("add an operation") };
        step(ui, 5, "Operations, in order", state, |ui| self.mill_operations(ui, scene, s));

        // what comes of it
        ui.add_space(6.0);
        if let Some(e) = wrong {
            ui.colored_label(BAD, format!("Not in the design yet: {e}."));
            return;
        }
        let settled = self.mills.draft.is_none() && self.asked_now(id) && self.scene_rev == self.want;
        match &self.mills.given {
            Some(Err(e)) if settled => {
                ui.colored_label(BAD, e);
                return;
            }
            _ => {}
        }
        let (now, post) = (self.mill_mark(id), self.camlib.post);
        let running = self.mills.run.is_some();
        let current = self.mills.found.as_ref().is_some_and(|f| (f.id, &f.mark, f.post) == (id, &now, post)) && self.mills.draft.is_none();
        self.machine_ui(ui);
        let ready = settled && !running && !current && matches!(self.mills.given, Some(Ok(_)));
        let r = ui.add_enabled(ready, egui::Button::new(RichText::new(if running { "Working it out…" } else { "Work out the programs" }).strong()).min_size(egui::vec2(ui.available_width(), 30.0)));
        mark(ui, "mill-run", &r);
        if r.clicked()
            && let Some(Ok(g)) = &self.mills.given
        {
            let (tx, rx) = channel();
            let g = g.clone();
            let ctx = ui.ctx().clone();
            let stop = Arc::new(AtomicBool::new(false));
            self.mills.stop = stop.clone();
            std::thread::spawn(move || {
                let _ = tx.send(g.work_until(post, &stop).map(Box::new));
                ctx.request_repaint();
            });
            self.mills.run = Some((rx, id, now.clone(), post));
        }
        if running {
            ui.horizontal(|ui| {
                ui.spinner();
                let r = ui.button("Stop");
                mark(ui, "mill-stop", &r);
                if r.clicked() {
                    self.mills.stop.store(true, Relaxed);
                }
            });
        }
        if let Some(w) = &self.doc.mill_setups.iter().find(|s| s.id == id).and_then(|s| s.written.clone()) {
            if w.mark == now {
                ui.colored_label(DONE, format!("Written: {}. Nothing has changed since.", w.files.join(", ")));
            } else {
                ui.colored_label(BAD, format!("The design or this setup has changed since {} was written: write it again before you run it.", w.files.join(", ")));
            }
        }
        if current {
            self.mill_result(ui, id, now);
        }
    }

    fn mill_operations(&mut self, ui: &mut egui::Ui, scene: &Scene, s: &mut MillSetup) {
        let mut change: Option<Vec<MillOperation>> = None;
        for i in 0..s.operations.len() {
            let n = s.operations.len();
            let id = s.operations[i].id;
            let on = self.mills.op == Some(id);
            ui.horizontal(|ui| {
                let o = &mut s.operations[i];
                let mut run = !o.off;
                let r = ui.checkbox(&mut run, "").on_hover_text("in the program");
                mark(ui, &format!("mill-op-on-{i}"), &r);
                o.off = !run;
                let r = ui.selectable_label(on, format!("{} · T{} {}", o.name, o.cutter.number, o.cutter.name));
                mark(ui, &format!("mill-op-{i}"), &r);
                if r.clicked() {
                    self.mills.op = (!on).then_some(id);
                }
                let menu = ui.menu_button("…", |ui| {
                    let mut to = s.operations.clone();
                    for (key, label, can) in [("up", "Move up", i > 0), ("down", "Move down", i + 1 < n), ("delete", "Delete", true)] {
                        let r = ui.add_enabled(can, egui::Button::new(label));
                        mark(ui, &format!("mill-op-{key}"), &r);
                        if r.clicked() {
                            match key {
                                "up" => to.swap(i - 1, i),
                                "down" => to.swap(i, i + 1),
                                _ => drop(to.remove(i)),
                            }
                            change = Some(to.clone());
                            ui.close();
                        }
                    }
                });
                mark(ui, &format!("mill-op-menu-{i}"), &menu.response);
            });
            if on {
                ui.indent(("mill-op", id), |ui| self.mill_operation(ui, scene, &mut s.operations[i]));
                // a number is one cutter in the whole setup
                let c = s.operations[i].cutter.clone();
                s.operations.iter_mut().filter(|o| o.cutter.number == c.number && o.kind.takes(c.shape)).for_each(|o| o.cutter = c.clone());
            }
        }
        if let Some(to) = change {
            s.operations = to;
        }
        ui.horizontal_wrapped(|ui| {
            for (k, tip) in [
                (MillKind::Clear(Clear::default()), "takes away what is round the part and in it, level by level"),
                (MillKind::Walls(Walls::default()), "goes round along the walls"),
                (MillKind::Drill(Drill::default()), "drills upright round holes that go through"),
                (MillKind::Finish(Finish::default()), "goes over the part in lines, for slopes and round shapes"),
            ] {
                let r = ui.small_button(format!("+ {}", k.title())).on_hover_text(tip);
                mark(ui, &format!("mill-add-{}", k.title()), &r);
                if r.clicked() {
                    match self.new_operation(s, k) {
                        Some(o) => {
                            self.mills.op = Some(o.id);
                            s.operations.push(o);
                        }
                        None => self.error("The tool library has no cutter for that."),
                    }
                }
            }
        });
    }

    fn mill_operation(&mut self, ui: &mut egui::Ui, scene: &Scene, o: &mut MillOperation) {
        use construct_params::Dim;
        ui.horizontal(|ui| {
            ui.label("Name");
            let r = ui.add(egui::TextEdit::singleline(&mut o.name).desired_width(130.0));
            mark(ui, "mill-op-name", &r);
        });
        let mut other = None;
        let r = egui::ComboBox::from_id_salt("mill-cutter").selected_text(format!("T{} {}", o.cutter.number, o.cutter.name)).show_ui(ui, |ui| {
            for (k, t) in self.camlib.tools.iter().enumerate().filter(|(_, t)| o.kind.takes(shape(t.kind))) {
                let r = ui.selectable_label(o.cutter == cutter(t), format!("T{} {}", t.number, t.name));
                mark(ui, &format!("mill-cutter-{k}"), &r);
                if r.clicked() {
                    other = Some(cutter(t));
                }
            }
        });
        mark(ui, "mill-cutter", &r.response);
        if let Some(c) = other {
            o.cutter = c;
            self.speeds(o);
        }
        number(ui, "mill-cutter-diameter", "Ø", &mut o.cutter.diameter, 0.1..=100.0, " mm");
        number(ui, "mill-cutter-flute", "flutes long", &mut o.cutter.flute_length, 0.5..=300.0, " mm");
        number(ui, "mill-cutter-out", "out of the holder", &mut o.cutter.stickout, 0.0..=400.0, " mm");
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("mill-material").selected_text(construct_slice::tools::WORK_MATERIALS[self.camlib.material].0).show_ui(ui, |ui| {
                for (k, m) in construct_slice::tools::WORK_MATERIALS.iter().enumerate() {
                    ui.selectable_value(&mut self.camlib.material, k, m.0);
                }
            });
            let r = ui.button("Speeds for it").on_hover_text("usual starting values for this cutter in this material");
            mark(ui, "mill-speeds", &r);
            if r.clicked() && !self.speeds(o) {
                self.error("There are no usual speeds for that.");
            }
        });
        number(ui, "mill-rpm", "spindle", &mut o.rpm, 1.0..=100000.0, " rpm");
        number(ui, "mill-feed", "feed", &mut o.feed, 1.0..=50000.0, " mm/min");
        number(ui, "mill-plunge", "straight down", &mut o.plunge, 1.0..=50000.0, " mm/min");
        let mm = Dim::LENGTH;
        match &mut o.kind {
            MillKind::Clear(k) => {
                let mut share = k.stepover * 100.0;
                if number(ui, "mill-stepover", "stepover, of its Ø", &mut share, 5.0..=if k.even { 50.0 } else { 100.0 }, " %") {
                    k.stepover = share / 100.0;
                }
                let r = ui.checkbox(&mut k.even, "even load").on_hover_text("The cutter is never in more material than a cut of this stepover along a straight wall. It goes in curves instead of rounds, and may leave a little in inner corners.");
                mark(ui, "mill-even", &r);
                if r.changed() && k.even {
                    k.stepover = k.stepover.min(0.5);
                }
                if k.even {
                    ui.label(RichText::new(format!("in material over {:.0}° at most", construct_slice::even::contact_of(k.stepover).to_degrees())).small());
                }
                field(ui, "mill-stepdown", "stepdown", &mut k.stepdown, scene, mm);
                field(ui, "mill-leave", "leaves on walls", &mut k.leave, scene, mm);
                field(ui, "mill-bottom", "not below Z (empty: the part's bottom)", &mut k.bottom, scene, mm);
            }
            MillKind::Walls(k) => {
                field(ui, "mill-stepdown", "stepdown", &mut k.stepdown, scene, mm);
                field(ui, "mill-leave", "leaves on walls", &mut k.leave, scene, mm);
                field(ui, "mill-bottom", "not below Z (empty: the part's bottom)", &mut k.bottom, scene, mm);
                let mut hold = k.tabs > 0;
                let r = ui.checkbox(&mut hold, "leave holding tabs").on_hover_text("Short bridges to the stock round the part, so that it stays where it is when it is cut out all round. They go on straight stretches, off corners and thin walls. Cut them by hand afterwards.");
                mark(ui, "mill-tabs", &r);
                if r.changed() {
                    k.tabs = if hold { 4 } else { 0 };
                }
                if hold {
                    ui.horizontal(|ui| {
                        ui.label("how many");
                        let r = ui.add(egui::DragValue::new(&mut k.tabs).range(1..=50).speed(0.05));
                        mark(ui, "mill-tab-count", &r);
                    });
                    field(ui, "mill-tab-width", "how wide", &mut k.tab_width, scene, mm);
                    field(ui, "mill-tab-height", "how high", &mut k.tab_height, scene, mm);
                }
            }
            MillKind::Drill(k) => {
                field(ui, "mill-largest", "holes up to Ø (empty: the drill's own)", &mut k.largest, scene, mm);
                field(ui, "mill-peck", "at once", &mut k.peck, scene, mm);
            }
            MillKind::Finish(k) => {
                field(ui, "mill-over-by", "from line to line", &mut k.stepover, scene, mm);
                ui.checkbox(&mut k.along_y, "lines along Y");
                let mut steep = !k.steep.trim().is_empty();
                let r = ui.checkbox(&mut steep, "level rounds where it is steep").on_hover_text("Lines are far apart on steep slopes and leave ridges there. With this, what is steep is gone round level by level, from the top down, and lines go over the rest.");
                mark(ui, "mill-steep", &r);
                if r.changed() {
                    k.steep = if steep { "45 deg".into() } else { String::new() };
                }
                if steep {
                    field(ui, "mill-steep-from", "steeper than", &mut k.steep, scene, Dim::ANGLE);
                }
                field(ui, "mill-tolerance", "tolerance", &mut k.tolerance, scene, mm);
            }
        }
    }

    fn mill_result(&mut self, ui: &mut egui::Ui, id: u32, now: String) {
        let Some(f) = self.mills.found.take() else { return };
        match &f.is {
            Err(e) => {
                ui.colored_label(BAD, format!("No program: {e}."));
            }
            Ok(m) => {
                let minutes: f64 = m.work.done.iter().map(|d| d.stats.time_min).sum();
                ui.colored_label(DONE, format!("Nothing cuts into the part{}, and no rapid move goes into material.", if m.held.fixtures.is_some() { " or what holds it" } else { "" }));
                ui.label(format!("About {minutes:.1} min of cutting, {} file{}.", m.work.programs.len(), if m.work.programs.len() == 1 { "" } else { "s, one for each cutter" }));
                for d in &m.work.done {
                    let o = &m.operations[d.op];
                    ui.label(RichText::new(format!("{}: {:.1} min{}", o.name, d.stats.time_min, if d.holes > 0 { format!(", {} holes", d.holes) } else { String::new() })).small());
                    if let Some(l) = d.load() {
                        ui.label(RichText::new(format!("{l}, measured from the program")).small());
                    }
                    d.notes.iter().for_each(|n| drop(ui.colored_label(NEED, format!("Check: {}: {n}.", o.name))));
                }
                let l = &m.work.left;
                if l.rest > 0.01 {
                    let only = l.uncut.is_some_and(|u| u < 0.05);
                    ui.label(RichText::new(format!("Up to {:.2} mm of material is left on the part{}.", l.rest, if only { ", only in corners and places the clearing cutter does not get to" } else { "" })).small());
                }
                let mut paths = !self.mills.no_paths;
                let r = ui.checkbox(&mut paths, "Show the paths");
                mark(ui, "mill-paths", &r);
                self.mills.no_paths = !paths;
                ui.horizontal(|ui| {
                    let r = ui.button("Save programs…");
                    mark(ui, "mill-save", &r);
                    if r.clicked() {
                        self.save_programs(id, m, &now);
                    }
                    let r = ui.button("Setup sheet…").on_hover_text("a page for the machine: how it is clamped, where zero is, the cutters and each step");
                    mark(ui, "mill-sheet", &r);
                    if r.clicked() {
                        self.save_work_sheet(id, m, f.post);
                    }
                });
                ui.label(RichText::new(NOT_RUN).weak().small());
            }
        }
        self.mills.found = Some(f);
    }

    /// Where to: a scripted run saves beside its picture instead of opening a window.
    fn mill_path(&self, what: &str, end: &str, ends: &[&str], name: String) -> Option<PathBuf> {
        match &self.shot {
            Some(p) => Some(p.path.with_extension(end)),
            None => rfd::FileDialog::new().add_filter(what, ends).set_file_name(name).save_file(),
        }
    }

    fn save_programs(&mut self, id: u32, m: &Milled, now: &str) {
        let used: Vec<Named> = m.operations.iter().map(|o| Named { number: o.cutter.number, name: o.cutter.name.clone(), diameter: o.cutter.diameter }).collect();
        let texts = match m.work.programs.iter().map(|p| self.posts.write(&p.text, &self.doc.meta.name, &used)).collect::<Result<Vec<_>, _>>() {
            Ok(t) => t,
            Err(e) => return self.error(e),
        };
        let end = self.posts.ending().to_string();
        let Some(p) = self.mill_path("G-code", &end, &["nc", "gcode", "tap", &end], format!("{} - {}.{end}", self.doc.meta.name, m.name)) else { return };
        let files = file_names(&p, m.work.programs.len());
        let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let names: Vec<String> = files.iter().map(name).collect();
        let own = self.doc.mill_setups.iter().find(|s| s.id == id).and_then(|s| s.written.as_ref()).is_some_and(|w| w.files == names);
        // the window asked about the name given, not about the numbered ones: only programs of
        // this setup are written over, which say so in their second line
        let same = |f: &PathBuf, text: &str| std::fs::read(f).is_ok_and(|b| String::from_utf8_lossy(&b).lines().nth(1).is_some_and(|l| l.starts_with(['(', ';']) && text.lines().nth(1) == Some(l)));
        if files.len() > 1
            && let Some((f, _)) = files.iter().zip(&texts).find(|(f, t)| f.exists() && !(own && same(f, t)))
        {
            return self.error(format!("{} is there already: choose another name.", f.display()));
        }
        for (f, t) in files.iter().zip(&texts) {
            if let Err(e) = std::fs::write(f, t) {
                return self.error(format!("{}: {e}", f.display()));
            }
        }
        self.info(format!("Saved {}. {NOT_RUN}", files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().join(", ")));
        let mut all = self.doc.mill_setups.clone();
        if let Some(s) = all.iter_mut().find(|s| s.id == id) {
            s.written = Some(Written { files: names, mark: now.into() });
        }
        if all != self.doc.mill_setups {
            self.apply(Command::SetMillSetups { setups: all });
        }
    }

    fn save_work_sheet(&mut self, id: u32, m: &Milled, post: Post) {
        let files = self.doc.mill_setups.iter().find(|s| s.id == id).and_then(|s| s.written.as_ref()).map(|w| w.files.clone()).filter(|f| f.len() == m.work.programs.len()).unwrap_or_else(|| file_names(Path::new("program"), m.work.programs.len()).iter().map(|f| f.display().to_string()).collect());
        let page = m.sheet(&self.doc.meta.name, self.posts.picked().filter(|p| p.base == post).map_or(post.label(), |p| &p.name), &files);
        let Some(p) = self.mill_path("Web page", "html", &["html"], format!("{} - {}.html", self.doc.meta.name, m.name)) else { return };
        match std::fs::write(&p, page) {
            Ok(()) => self.info(format!("Saved {}", p.display())),
            Err(e) => self.error(format!("{}: {e}", p.display())),
        }
    }

    fn asked_now(&self, id: u32) -> bool {
        self.mills.asked == Some((self.want, id))
    }

    /// Asks the engine for the open setup once the design stands still.
    fn mills_ask(&mut self) {
        let Some(id) = self.mills.open else { return };
        if self.mills.draft.is_some() || self.scene_rev != self.want || self.asked_now(id) || self.dialog.is_some() {
            return;
        }
        let Some(s) = self.doc.mill_setups.iter().find(|s| s.id == id) else { return };
        let name = s.name.clone();
        // (the design itself, not what is shown while something is isolated)
        (self.mills.asked, self.mills.given) = (Some((self.want, id)), None);
        self.mills.number += 1;
        self.worker.send(Job::Mill { number: self.mills.number, doc: Box::new(self.doc.clone()), name });
    }

    fn mills_pump(&mut self, ui: &egui::Ui) {
        let Some((_, id, mark, _)) = &self.mills.run else { return };
        // nobody waits for the programs of a design that has changed
        let (id, mark) = (*id, mark.clone());
        if self.mill_mark(id) != mark {
            self.mills.stop.store(true, Relaxed);
        }
        let Some((rx, ..)) = &self.mills.run else { return };
        let is = match rx.try_recv() {
            Err(TryRecvError::Empty) => {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                return;
            }
            Err(TryRecvError::Disconnected) => Err("working it out broke down: this is a fault in Construct".into()),
            Ok(r) => r,
        };
        let (_, id, mark, post) = self.mills.run.take().unwrap();
        if is.as_ref().is_err_and(|e| e == STOPPED) {
            return self.info("Stopped working out the programs.");
        }
        self.mills.found = Some(Found { id, mark, post, is });
        self.cam_rev += 1;
        ui.ctx().request_repaint();
    }

    /// The stock, zero and the paths in the view.
    pub(super) fn mills_draw(&self, dd: &mut DrawData) {
        let Some(id) = self.mills.open.filter(|_| self.mills_shown()) else { return };
        let Some(Ok(g)) = &self.mills.given else { return };
        let look = g.look();
        let line = |list: &mut Vec<Vtx>, a: DVec3, b: DVec3, col: [f32; 3]| {
            for p in [a, b] {
                list.push(Vtx { pos: p.as_vec3().to_array(), nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col });
            }
        };
        let back = look.turn.transpose();
        // what was worked out knows the stock and zero of a setup that starts from another
        let done = self.mills.found.as_ref().filter(|f| f.id == id && self.mills.marks.as_ref().is_some_and(|m| m.0 == self.want && m.1.contains(&(id, f.mark.clone())))).and_then(|f| f.is.as_ref().ok());
        let from = done.map(|m| m.to.inverse());
        let corners = |[lo, hi]: [DVec3; 2]| -> [DVec3; 8] { std::array::from_fn(|k| DVec3::new(if k & 1 == 0 { lo.x } else { hi.x }, if k & 2 == 0 { lo.y } else { hi.y }, if k & 4 == 0 { lo.z } else { hi.z })) };
        let stock = look.stock.map(|s| corners(s).map(|p| back * p)).or_else(|| Some(corners(done?.work.stock).map(|p| from.unwrap().transform_point3(p))));
        let size = look.part[1] - look.part[0];
        if let Some(c) = stock {
            for (a, b) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
                line(&mut dd.lines, c[a], c[b], [0.75, 0.8, 0.9]);
            }
        }
        let zero = look.at.map(|p| back * p).or_else(|| Some(from?.transform_point3(DVec3::ZERO)));
        if let Some(o) = zero {
            // X, Y and Z of the machine in the colours of the axes
            let long = 0.3 * size.max_element();
            for (k, col) in [[0.95, 0.3, 0.3], [0.35, 0.85, 0.35], [0.35, 0.55, 1.0]].into_iter().enumerate() {
                let way = back.col(k);
                let (tip, side) = (o + way * long, back.col((k + 1) % 3) * long * 0.06);
                line(&mut dd.xray_lines, o, tip, col);
                for s in [side, -side] {
                    line(&mut dd.xray_lines, tip, tip - way * long * 0.15 + s, col);
                }
            }
        }
        if let (Some(m), Some(from), false) = (done, from, self.mills.no_paths) {
            for (k, d) in m.work.done.iter().enumerate() {
                for l in &d.lines {
                    for w in l.windows(2) {
                        line(&mut dd.lines, from.transform_point3(w[0]), from.transform_point3(w[1]), COLOURS[k % COLOURS.len()]);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::{Run, folder};
    use super::*;

    fn block(r: &mut Run, at: [&str; 3], size: [&str; 3], op: BodyOp, on: Option<BodyId>) -> BodyId {
        let [x, y, z] = size.map(String::from);
        let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x, y, z }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets: on.into_iter().collect() };
        BodyId(r.a.apply(Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0)
    }

    /// A plate with a pocket, a clamp 20 mm beside it, and the panel open.
    fn plate() -> (Run, BodyId, BodyId) {
        let mut r = Run::new();
        r.size = egui::vec2(3400.0, 2200.0);
        let a = block(&mut r, ["0", "0", "0"], ["40", "30", "10"], BodyOp::NewBody, None);
        block(&mut r, ["10", "8", "6"], ["20", "14", "4"], BodyOp::Cut, Some(a));
        let b = block(&mut r, ["-30", "10", "0"], ["10", "10", "14"], BodyOp::NewBody, None);
        r.shown();
        r.a.run_tool("mill");
        r.frame(vec![]);
        r.a.fit();
        still(&mut r);
        (r, a, b)
    }

    /// Frames until the engine and the planner have answered.
    fn still(r: &mut Run) {
        let since = Instant::now();
        loop {
            r.a.pump();
            r.frame(vec![]);
            let asked = r.a.mills.open.is_none() || r.a.mills.draft.is_some() || r.a.mills.given.is_some() && r.a.asked_now(r.a.mills.open.unwrap());
            if r.a.scene_rev == r.a.want && asked && !r.a.milling() {
                break;
            }
            assert!(since.elapsed().as_secs() < 120, "{:?}", r.a.log.last());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        // sizes settle, and what came is on screen
        (0..3).for_each(|_| r.frame(vec![]));
    }

    fn click(r: &mut Run, key: &str) {
        r.click(key);
        still(r);
    }

    fn setup(r: &Run) -> &MillSetup {
        r.a.doc.mill_setups.iter().find(|s| Some(s.id) == r.a.mills.open).unwrap()
    }

    fn typed(r: &mut Run, key: &str, text: &str) {
        r.click(key);
        r.key(egui::Key::A, egui::Modifiers::COMMAND);
        for c in text.chars() {
            r.frame(vec![egui::Event::Text(c.to_string())]);
        }
    }

    #[test]
    fn from_nothing_to_the_file_and_told_when_it_is_old() {
        let (mut r, _, clamp) = plate();
        click(&mut r, "mill-add");
        assert!(setup(&r).operations.iter().all(|o| o.cutter.flute_length >= 11.0 && o.cutter.diameter == 6.0), "{:?}", setup(&r).operations);
        assert_eq!((setup(&r).name.as_str(), setup(&r).operations.iter().map(|o| o.name.as_str()).collect::<Vec<_>>()), ("Setup 1", vec!["Clear", "Walls"]));
        // the clamp, by a click on it
        click(&mut r, "mill-held");
        r.click_on(DVec3::new(-25.0, 15.0, 14.0));
        assert_eq!(setup(&r).fixtures, [clamp]);
        r.key(egui::Key::Escape, egui::Modifiers::NONE);
        still(&mut r);
        assert!(r.a.mills.pick.is_none() && r.a.mills_prompt().is_none());
        let given = r.a.mills.given.as_ref().unwrap().as_ref().unwrap().look();
        assert_eq!((given.part[1], given.at), (DVec3::new(40.0, 30.0, 10.0), Some(DVec3::new(-5.0, -5.0, 10.0))));

        let dir = folder("mill-files");
        rfd::files(Some(dir.clone()), 0);
        click(&mut r, "mill-run");
        let found = r.a.mills.found.as_ref().unwrap();
        assert!(found.is.is_ok(), "{:?}", found.is.as_ref().err());
        click(&mut r, "mill-save");
        let [file] = &rfd::written()[..] else { panic!("{:?}", r.a.log.last()) };
        let text = std::fs::read_to_string(file).unwrap();
        assert!(text.contains("zero, G54: the front left corner of the stock, at the top") && text.contains("up: +Z of the design"), "{}", &text[..300]);
        assert!(r.a.log.last().unwrap().0.contains("not on a machine"), "{:?}", r.a.log.last());
        let id = setup(&r).id;
        let w = setup(&r).written.clone().unwrap();
        assert_eq!((w.files.len(), &w.mark), (1, &r.a.mill_mark(id)));
        let says = |r: &mut Run, what: &str| r.there().iter().any(|w| w.name.contains(what));
        assert!(says(&mut r, "Save programs"));
        // the picture has the paths, and goes with its workspace
        let lines = |r: &mut Run| { r.a.rebuild_draw(); r.a.draw.lines.len() };
        let with = lines(&mut r);
        click(&mut r, "mill-paths");
        assert!(lines(&mut r) + 1000 < with, "{with}");
        // a deeper pocket: the programs are old, and cannot be saved again as they are
        block(&mut r, ["12", "10", "5"], ["10", "10", "4"], BodyOp::Cut, Some(BodyId(FeatureId(1), 0)));
        still(&mut r);
        assert_ne!(r.a.mill_mark(id), setup(&r).written.as_ref().unwrap().mark);
        assert!(!says(&mut r, "Save programs") && says(&mut r, "Work out the programs"));
        r.a.undo();
        still(&mut r);
        assert_eq!(r.a.mill_mark(id), setup(&r).written.as_ref().unwrap().mark);
        assert!(says(&mut r, "Save programs"));
        rfd::files(None, 0);
    }

    /// The window asks about the name given only; numbered files of others are left alone, in
    /// whatever folder they lie.
    #[test]
    fn numbered_files_of_others_are_not_written_over() {
        let (mut r, ..) = plate();
        click(&mut r, "mill-add");
        let mut all = r.a.doc.mill_setups.clone();
        all[0].operations[1].cutter = Cutter { name: "thin".into(), diameter: 3.0, number: 77, ..Default::default() };
        r.a.mills_take(all);
        still(&mut r);
        click(&mut r, "mill-post-GRBL");
        click(&mut r, "mill-run");
        let save = |r: &mut Run, dir: &Path| {
            rfd::files(Some(dir.to_path_buf()), 0);
            click(r, "mill-save");
            let asked = rfd::written().pop().unwrap();
            (file_names(&asked, 2), r.a.log.last().unwrap().clone())
        };
        let (one, two) = (folder("mill-one"), folder("mill-two"));
        let (files, said) = save(&mut r, &one);
        assert!(!said.1 && files.iter().all(|f| f.exists()) && setup(&r).written.as_ref().unwrap().files.len() == 2, "{said:?}");
        // once more to the same place: these are its own
        assert!(!save(&mut r, &one).1.1);
        // elsewhere there is one of the same name, of another part
        let theirs = two.join("out").join(files[1].file_name().unwrap());
        std::fs::create_dir_all(two.join("out")).unwrap();
        std::fs::write(&theirs, "(generated by Construct)\n(Lid: Setup 1)\nG21\n").unwrap();
        let (files, said) = save(&mut r, &two);
        assert!(said.1 && said.0.contains("there already"), "{said:?}");
        assert!(!files[0].exists() && std::fs::read_to_string(&theirs).unwrap().contains("Lid"));
        rfd::files(None, 0);
    }

    #[test]
    fn a_long_one_is_stopped_by_hand_and_by_a_change() {
        let (mut r, ..) = plate();
        click(&mut r, "mill-add");
        let mut all = r.a.doc.mill_setups.clone();
        // some seconds of work
        all[0].operations = vec![MillOperation { id: 1, name: "Fine".into(), cutter: Cutter { shape: CutterShape::Ball, ..Default::default() }, kind: MillKind::Finish(Finish { stepover: "0.004 mm".into(), ..Default::default() }), ..Default::default() }];
        r.a.mills_take(all);
        still(&mut r);
        for by_hand in [true, false] {
            let t = Instant::now();
            r.click("mill-run");
            r.frame(vec![]);
            assert!(r.a.milling());
            if by_hand {
                r.click("mill-stop");
            } else {
                r.a.apply(Command::SetParam { name: "x".into(), expr: "1".into(), comment: String::new() });
            }
            still(&mut r);
            assert!(r.a.log.last().unwrap().0.contains("Stopped") && r.a.mills.found.is_none(), "{by_hand}: {:?} after {:?}", r.a.log.last(), t.elapsed());
        }
    }

    #[test]
    fn steep_places_are_gone_round_when_it_is_ticked() {
        let (mut r, ..) = plate();
        click(&mut r, "mill-add");
        let mut all = r.a.doc.mill_setups.clone();
        all[0].operations = vec![MillOperation { id: 1, name: "Fine".into(), cutter: Cutter { shape: CutterShape::Ball, diameter: 4.0, ..Default::default() }, kind: MillKind::Finish(Finish { stepover: "1 mm".into(), ..Default::default() }), ..Default::default() }];
        r.a.mills_take(all);
        r.a.mills.op = Some(1);
        still(&mut r);
        // rounds: ways at one height that end where they began
        let rounds = |r: &mut Run| {
            click(r, "mill-run");
            let m = r.a.mills.found.as_ref().unwrap().is.as_ref().unwrap();
            m.work.done[0].lines.iter().filter(|l| l.len() > 4 && l[0] == l[l.len() - 1] && l.iter().all(|p| p.z == l[0].z)).count()
        };
        assert_eq!(rounds(&mut r), 0);
        click(&mut r, "mill-steep");
        let steep = |r: &Run| match &setup(r).operations[0].kind { MillKind::Finish(f) => f.steep.clone(), k => panic!("{k:?}") };
        assert_eq!(steep(&r), "45 deg");
        // the plate is 10 mm high with a pocket of 4 in it, and the block beside it 14: round each
        // of them, a millimetre apart
        assert_eq!(rounds(&mut r), 10 + 4 + 14);
        typed(&mut r, "mill-steep-from", "95 deg");
        r.click_at(egui::pos2(3390.0, 2190.0));
        still(&mut r);
        click(&mut r, "mill-run");
        assert!(r.a.mills.found.as_ref().unwrap().is.as_ref().is_err_and(|e| e.contains("between 10 and 80 degrees")));
        click(&mut r, "mill-steep");
        assert_eq!((steep(&r).as_str(), rounds(&mut r)), ("", 0));
    }

    /// Tabs by a tick: the sizes are asked for, and the part hangs in its stock.
    #[test]
    fn tabs_are_left_when_it_is_ticked() {
        let (mut r, ..) = plate();
        click(&mut r, "mill-add");
        let mut all = r.a.doc.mill_setups.clone();
        all[0].stock = Stock::Around { side: "20 mm".into(), above: String::new(), below: String::new() };
        all[0].fixtures = vec![];
        all[0].operations = vec![MillOperation { id: 1, name: "Out".into(), kind: MillKind::Walls(Walls::default()), ..Default::default() }];
        r.a.mills_take(all);
        r.a.mills.op = Some(1);
        still(&mut r);
        click(&mut r, "mill-tabs");
        let walls = |r: &Run| match &setup(r).operations[0].kind { MillKind::Walls(w) => w.clone(), k => panic!("{k:?}") };
        assert_eq!(walls(&r).tabs, 4);
        click(&mut r, "mill-run");
        // without their sizes there is nothing to work out
        assert!(r.a.mills.found.is_none());
        typed(&mut r, "mill-tab-width", "4 mm");
        typed(&mut r, "mill-tab-height", "2 mm");
        r.click_at(egui::pos2(3390.0, 2190.0));
        still(&mut r);
        click(&mut r, "mill-run");
        let m = r.a.mills.found.as_ref().unwrap().is.as_ref().unwrap();
        assert!(m.work.done[0].tabs.len() >= 4 && m.work.done[0].notes.iter().any(|n| n.contains("4 mm wide and 2 mm high")), "{:?}", m.work.done[0].notes);
        click(&mut r, "mill-tabs");
        assert_eq!(walls(&r).tabs, 0);
    }

    #[test]
    fn what_is_typed_is_one_step_and_nonsense_stays_out() {
        let (mut r, ..) = plate();
        click(&mut r, "mill-add");
        let steps = r.a.hist.undo_len();
        typed(&mut r, "mill-side", "12 mm");
        assert_eq!((r.a.hist.undo_len(), setup(&r).stock.clone()), (steps, Stock::default()));
        r.click_at(egui::pos2(3390.0, 2190.0));
        still(&mut r);
        assert_eq!((r.a.hist.undo_len(), setup(&r).stock.clone()), (steps + 1, Stock::Around { side: "12 mm".into(), above: "0 mm".into(), below: "0 mm".into() }));
        typed(&mut r, "mill-side", "3 +");
        r.click_at(egui::pos2(3390.0, 2190.0));
        still(&mut r);
        assert!(r.a.mills.draft.is_some() && r.a.hist.undo_len() == steps + 1);
        // what is on screen is not what would be written: there is nothing to press
        assert!(!r.there().iter().any(|w| w.name.contains("Work out")));
        typed(&mut r, "mill-side", "2 mm");
        r.click_at(egui::pos2(3390.0, 2190.0));
        still(&mut r);
        assert!(r.a.mills.draft.is_none() && matches!(&setup(&r).stock, Stock::Around { side, .. } if side == "2 mm"));
        // one that can be read but not be: said, and no program
        typed(&mut r, "mill-side", "-2 mm");
        r.click_at(egui::pos2(3390.0, 2190.0));
        still(&mut r);
        click(&mut r, "mill-run");
        assert!(r.a.mills.found.as_ref().unwrap().is.as_ref().is_err_and(|e| e.contains("not inside the stock")));
        assert!(!r.there().iter().any(|w| w.name.contains("Save programs")));
    }

    #[test]
    fn zero_on_a_corner_up_a_face_and_the_other_side() {
        let (mut r, plate, clamp) = plate();
        click(&mut r, "mill-add");
        r.a.mills_take(r.a.doc.mill_setups.iter().map(|s| MillSetup { fixtures: vec![clamp], ..s.clone() }).collect());
        still(&mut r);
        click(&mut r, "mill-zero");
        click(&mut r, "mill-zero-2");
        assert_eq!(r.a.mills.pick, Some(Pick::Zero));
        let corner = DVec3::new(40.0, 0.0, 10.0);
        // the pointer has to be there before it can tell the corner
        let q = r.a.cam.project(corner, r.a.viewport_size).unwrap();
        let at = r.a.viewport_rect.min + egui::vec2(q.x as f32, q.y as f32);
        (0..3).for_each(|_| r.frame(vec![egui::Event::PointerMoved(at)]));
        r.click_on(corner);
        still(&mut r);
        assert!(matches!(setup(&r).zero, Zero::Point(AlignOn::Corner { .. })) && r.a.mills.pick.is_none(), "{:?}", setup(&r).zero);
        let look = r.a.mills.given.as_ref().unwrap().as_ref().unwrap().look();
        assert!(look.at.unwrap().distance(corner) < 1e-6, "{look:?}");

        click(&mut r, "mill-over");
        let s = setup(&r).clone();
        assert_eq!((s.stock.clone(), s.up.clone(), s.fixtures.len(), r.a.doc.mill_setups.len()), (Stock::LeftBy(1), Up::Along { axis: OriginAxis::Z, against: true }, 0, 2));
        click(&mut r, "mill-run");
        let found = r.a.mills.found.as_ref().unwrap();
        assert!(found.is.is_ok(), "{:?}", found.is.as_ref().err());
        // the clamp of the first is no part of the second
        assert_eq!((found.is.as_ref().unwrap().work.part[1] - found.is.as_ref().unwrap().work.part[0]).round(), DVec3::new(40.0, 30.0, 10.0));
        // the first cannot go while the second starts from it
        click(&mut r, "mill-menu-0");
        click(&mut r, "mill-delete");
        assert!(r.a.doc.mill_setups.len() == 2 && r.a.log.last().unwrap().1, "{:?}", r.a.log.last());

        click(&mut r, "mill-way");
        click(&mut r, "mill-way-6");
        r.click_on(DVec3::new(20.0, 0.0, 3.0));
        still(&mut r);
        assert!(matches!(&setup(&r).up, Up::Face(f) if f.body == plate));
        assert!(r.a.mills.given.as_ref().unwrap().as_ref().unwrap().look().up.starts_with("-Y of the design"));
    }

    #[test]
    fn the_settings_without_a_setup_become_one() {
        let (mut r, ..) = plate();
        r.a.mill_settings.stock_margin = 4.5;
        r.a.mill_settings.finish = false;
        click(&mut r, "mill-without");
        (0..10).for_each(|_| r.frame(vec![]));
        click(&mut r, "mill-keep");
        let s = setup(&r);
        assert_eq!((s.zero.clone(), s.operations.len()), (Zero::Origin, 1));
        assert!(matches!(&s.stock, Stock::Around { side, .. } if side == "4.5 mm"));
        // operations are added, and moved by their menu
        click(&mut r, "mill-add-Drill");
        click(&mut r, "mill-op-menu-1");
        click(&mut r, "mill-op-up");
        assert_eq!(setup(&r).operations.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Drill", "Clear"]);
        assert_eq!(setup(&r).operations[0].cutter.shape, CutterShape::Drill);
    }
}
