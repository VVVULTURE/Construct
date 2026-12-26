//! The Simulation panel: one question at a time, each study a short list of numbered steps that
//! say what is required, what is optional and what is still missing. Faces can be picked before
//! or after the step that uses them.
use super::*;
use crate::report;
use construct_fea::Field;
use construct_params::Dim;

pub(super) const DONE: Color32 = Color32::from_rgb(120, 220, 120);
pub(super) const NEED: Color32 = Color32::from_rgb(255, 190, 80);
pub(super) const BAD: Color32 = Color32::from_rgb(255, 110, 90);
pub(super) const HELD: [f32; 3] = [0.25, 0.78, 0.45];
pub(super) const LOADED: [f32; 3] = [0.93, 0.33, 0.27];
const SLIDES: [f32; 3] = [0.25, 0.72, 0.78];

/// What the clicks on the model's faces go to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum SimPick {
    /// Stress: the faces held still.
    Held,
    /// Stress: the faces of one sliding support.
    Slide(usize),
    /// Stress: the faces of one load.
    Load(usize),
    /// Thermal: the faces of one condition.
    Heat(usize),
    /// Points where the result is read.
    Read,
}

/// A finished stress run, kept to compare with and go back to.
struct Run {
    study: StressStudy,
    design: u64,
    result: Arc<construct_fea::Answer>,
}

/// How many stress runs are kept.
const RUNS: usize = 6;

/// Whether two studies differ in nothing but the size of the cells.
fn same_but_detail(a: &StressStudy, b: &StressStudy) -> bool {
    StressStudy { cell: String::new(), ..a.clone() } == StressStudy { cell: String::new(), ..b.clone() }
}

/// What comparing a run with one on other cells says about trusting it: highest stress and
/// movement, this run's and the other's.
fn settled(stress: (f64, f64), moved: (f64, f64)) -> (bool, String) {
    let pc = |(a, b): (f64, f64)| if b.abs() > 0.0 { (a - b) / b * 100.0 } else { 0.0 };
    let (s, m) = (pc(stress), pc(moved));
    let ok = s.abs() <= 5.0 && m.abs() <= 5.0;
    let end = if ok {
        "Both are within 5%, so the detail is fine enough."
    } else if m.abs() <= 5.0 {
        "The movement has settled, the stress has not. Try a finer detail; at a sharp inner corner it can keep rising."
    } else {
        "Not settled yet. Try a finer detail."
    };
    (ok, format!("highest stress {s:+.1}%, movement {m:+.1}%. {end}"))
}

#[derive(Default)]
pub(super) struct SimUi {
    /// 0 stress, 1 thermal, 2 interference, 3 the lightest shape, 4 a part between places.
    pub tab: u8,
    pub pick: Option<SimPick>,
    pub light: super::light::LightUi,
    pub join: super::joinui::JoinUi,
    pub tries: super::tries::TriesUi,
    /// Why the last run failed.
    pub error: Option<String>,
    /// What the shown results were solved for.
    stress_of: Option<(StressStudy, u64)>,
    thermal_of: Option<(ThermalStudyDef, u64)>,
    /// The design's hash at a scene revision.
    hash: Option<(u64, u64)>,
    /// Set to end the solver that is running.
    stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// What it is doing, and since when.
    pub doing: Option<(construct_fea::Doing, std::time::Instant)>,
    /// Scroll the panel to the answer that just arrived.
    show_answer: bool,
    /// The painted part, with the result and scene revision it was made for.
    paint: std::cell::RefCell<Option<(u64, u64, Arc<Vec<Vtx>>)>>,
    /// Counts the stress and thermal results as they arrive, to tell them apart.
    pub number: [u64; 3],
    /// The fields of the result on show (stress and movement, or temperature), and its number.
    fields: std::cell::RefCell<Option<(u64, Arc<Vec<Field>>)>>,
    /// The stress study shows how far it moves instead of the stress.
    pub movement: bool,
    /// Points where results are read, with the surface's normal there.
    points: Vec<(BodyId, DVec3, DVec3)>,
    runs: Vec<Run>,
    /// What the buckling answer was solved for.
    buckle_of: Option<(StressStudy, u64)>,
}

/// The colour a field has at a point.
fn colour(f: &Field, p: DVec3) -> [f32; 3] {
    match f.at(p) {
        Some(v) if f.high > f.low => ramp(((v - f.low) / (f.high - f.low)) as f32),
        Some(_) => ramp(0.0),
        None => [0.5, 0.5, 0.5],
    }
}

/// Blue, cyan, green, yellow, red for 0 to 1.
pub(super) fn ramp(t: f32) -> [f32; 3] {
    const C: [[f32; 3]; 5] = [[0.10, 0.25, 0.85], [0.10, 0.70, 0.85], [0.20, 0.75, 0.30], [0.95, 0.80, 0.15], [0.88, 0.15, 0.12]];
    let x = t.clamp(0.0, 1.0) * 4.0;
    let i = (x as usize).min(3);
    let f = x - i as f32;
    [0, 1, 2].map(|k| C[i][k] + (C[i + 1][k] - C[i][k]) * f)
}

/// The part's triangles cut to about `size`, each corner coloured from the field.
fn paint(m: &construct_geom::BodyMesh, normals: &[[f32; 3]], field: &Field) -> Vec<Vtx> {
    // a huge part in tiny cells is painted more coarsely rather than filling the memory
    let area: f64 = m.indices.chunks_exact(3).map(|t| {
        let p = [0, 1, 2].map(|i| DVec3::from(m.positions[t[i] as usize].map(|v| v as f64)));
        (p[1] - p[0]).cross(p[2] - p[0]).length() / 2.0
    }).sum();
    let size = field.cell.max((area / 400_000.0).sqrt());
    let mut out = Vec::new();
    let mut todo: Vec<[(DVec3, DVec3); 3]> = Vec::new();
    for (ti, t) in m.indices.chunks_exact(3).enumerate() {
        todo.push([0, 1, 2].map(|i| (DVec3::from(m.positions[t[i] as usize].map(|v| v as f64)), DVec3::from(normals[ti * 3 + i].map(|v| v as f64)))));
        while let Some(q) = todo.pop() {
            // split across the longest side
            let len = |i: usize| (q[(i + 1) % 3].0 - q[i].0).length();
            let i = (0..3).max_by(|a, b| len(*a).total_cmp(&len(*b))).unwrap_or(0);
            if len(i) > size * 1.5 {
                let (a, b, c) = (q[i], q[(i + 1) % 3], q[(i + 2) % 3]);
                let h = ((a.0 + b.0) / 2.0, ((a.1 + b.1) / 2.0).normalize_or_zero());
                todo.push([a, h, c]);
                todo.push([h, b, c]);
                continue;
            }
            for (p, n) in q {
                out.push(Vtx { pos: p.as_vec3().to_array(), nrm: n.as_vec3().to_array(), col: colour(field, p), fin: crate::gpu::NO_FINISH });
            }
        }
    }
    out
}

/// A step's state, shown beside its title.
pub(super) enum Step {
    Done,
    /// Required, and what is missing.
    Need(&'static str),
    Optional,
}

/// Something still missing before a study can run: the step's number and what to do.
type Missing = (u8, &'static str);

/// Mesh fineness presets and about how many cells each gives.
const DETAIL: [(&str, f64); 3] = [("Coarse (quick)", 3_000.0), ("Normal", 15_000.0), ("Fine (slow)", 60_000.0)];

/// The cell size that fills a part with about `cells` cells, to two digits, without the box
/// round a thin or sprawling part going over the solver's limit.
fn cell_for(volume: f64, size: DVec3, cells: f64) -> String {
    let h = (volume / cells).cbrt().max((size.x * size.y * size.z / 3.0e6).cbrt());
    if !(h > 0.0 && h.is_finite()) {
        return "2 mm".into();
    }
    let step = 10f64.powf(h.log10().floor() - 1.0);
    let digits = (-step.log10().round()).max(0.0) as usize;
    format!("{:.*} mm", digits, (h / step).round() * step)
}

/// A force along one world axis: the axis, whether it points the negative way, and the amount.
/// None when it has several components.
fn axis_force(f: &[String; 3]) -> Option<(usize, bool, String)> {
    let zero = |s: &str| s.trim().parse::<f64>() == Ok(0.0);
    let on: Vec<usize> = (0..3).filter(|i| !zero(&f[*i])).collect();
    let i = match on[..] {
        [] => 2,
        [i] => i,
        _ => return None,
    };
    let t = f[i].trim();
    match t.strip_prefix('-') {
        // "-(a + b)" as set_axis_force writes it, or a plain number
        Some(r) if r.is_empty() || r.parse::<f64>().is_ok() => Some((i, true, r.to_string())),
        Some(r) if r.starts_with('(') && r.ends_with(')') => Some((i, true, r[1..r.len() - 1].to_string())),
        Some(_) => None,
        None => Some((i, false, t.to_string())),
    }
}

fn set_axis_force(f: &mut [String; 3], axis: usize, negative: bool, amount: &str) {
    *f = ["0".into(), "0".into(), "0".into()];
    let plain = amount.is_empty() || amount.parse::<f64>().is_ok_and(|v| v >= 0.0);
    f[axis] = match (negative, plain) {
        (false, _) => amount.to_string(),
        (true, true) => format!("-{amount}"),
        (true, false) => format!("-({amount})"),
    };
}

/// The one way out of the part that all these faces look, turned as said, if there is one.
fn one_way(b: Option<&construct_model::engine::SceneBody>, faces: &[FaceRef], turn: [f64; 3]) -> Option<DVec3> {
    let ways = construct_io::square_to(b?, faces, turn).ok()?;
    let out = ways.first()?.out;
    ways.iter().all(|w| w.out.distance(out) < 1e-6).then_some(out)
}

/// The axis a way goes along, and whether the negative way.
fn along_axis(way: DVec3) -> Option<(usize, bool)> {
    (0..3).find(|i| way[*i].abs() > 1.0 - 1e-9).map(|i| (i, way[i] < 0.0))
}

fn negated(amount: &str) -> String {
    let t = amount.trim();
    if let Some(r) = t.strip_prefix('-').filter(|r| r.parse::<f64>().is_ok()) {
        return r.into();
    }
    let mut f = Default::default();
    set_axis_force(&mut f, 0, true, t);
    std::mem::take(&mut f[0])
}

/// The same push given by X, Y and Z; straight down where the faces look several ways, which no one force can do.
fn by_axes(out: Option<DVec3>, amount: &str, num: &dyn Fn(&str, Dim) -> Option<f64>) -> [String; 3] {
    let way = out.map_or(DVec3::NEG_Z, |o| -o);
    let mut f = ["0"; 3].map(String::from);
    match (along_axis(way), num(amount, Dim::NONE)) {
        // what was typed stays as it is, a formula too
        (Some((i, neg)), _) => f[i] = if neg { negated(amount) } else { amount.trim().into() },
        (None, Some(v)) => f = (way * v).to_array().map(|c| format!("{}", trim(c) + 0.0)),
        (None, None) => {}
    }
    f
}

/// How much of a push into the faces a force by X, Y and Z is: as strong, and a pull if it goes out of them.
fn square_amount(out: Option<DVec3>, force: &[String; 3], num: &dyn Fn(&str, Dim) -> Option<f64>) -> String {
    let way = out.map_or(DVec3::NEG_Z, |o| -o);
    if let (Some((i, neg, text)), Some((axis, back))) = (axis_force(force), along_axis(way))
        && i == axis
    {
        return if neg == back { text } else { negated(&text) };
    }
    match [0, 1, 2].map(|i| num(&force[i], Dim::NONE)) {
        [Some(x), Some(y), Some(z)] => {
            let v = DVec3::new(x, y, z);
            format!("{}", trim(if v.dot(way) < -1e-9 * v.length() { -v.length() } else { v.length() }))
        }
        _ => "100".into(),
    }
}

/// What a stress study still needs, in step order. `num` evaluates an expression.
fn stress_missing(st: &StressStudy, part: bool, num: &dyn Fn(&str, Dim) -> Option<f64>) -> Vec<Missing> {
    let mut v = Vec::new();
    if !part {
        v.push((1, "choose the part"));
    }
    let falls = matches!(&st.event, Some(e) if matches!(e.what, construct_model::Happens::Falls { .. }));
    if let Some(e) = &st.event {
        use construct_model::Happens::{Blow, Falls, Sudden};
        if !e.look.trim().is_empty() && num(&e.look, Dim::NONE).is_none_or(|t| t <= 0.0) {
            v.push((5, "enter how long to look in ms, or leave it empty"));
        }
        match &e.what {
            Sudden => {}
            Blow { lasts } => if num(lasts, Dim::NONE).is_none_or(|t| t <= 0.0) { v.push((5, "enter how long the blow lasts, in ms")) },
            Falls { height, .. } => if num(height, Dim::LENGTH).is_none_or(|h| h <= 0.0) { v.push((5, "enter from how high it falls")) },
        }
    }
    if falls {
        // held by nothing, pushed by the floor alone
        if num(&st.cell, Dim::LENGTH).is_none_or(|c| c <= 0.0) {
            v.push((5, "enter a cell size above 0"));
        }
        return v;
    }
    if st.fixed.is_empty() && st.sliding.is_empty() {
        v.push((3, "pick the faces held still"));
    }
    for s in &st.sliding {
        if s.faces.is_empty() {
            v.push((3, "pick the faces of the sliding support"));
        }
        if s.hold == [false; 3] {
            v.push((3, "choose the directions the sliding support holds"));
        }
    }
    let temperature = st.thermal.is_some() || num(&st.delta_t, Dim::NONE).is_some_and(|t| t != 0.0);
    if st.loads.is_empty() && !temperature {
        v.push((4, "add a force or a pressure"));
    }
    for l in &st.loads {
        let (faces, amounts) = match l {
            StudyLoad::Force { faces, force } => (faces, &force[..]),
            StudyLoad::Pressure { faces, pressure } => (faces, std::slice::from_ref(pressure)),
            StudyLoad::Square { faces, amount, turn, .. } => {
                if turn.iter().any(|a| !a.trim().is_empty() && num(a, Dim::ANGLE).is_none()) {
                    v.push((4, "enter the load's angles as numbers, or leave them blank"));
                }
                (faces, std::slice::from_ref(amount))
            }
            StudyLoad::Gravity { acceleration } => (&vec![], &acceleration[..]),
            StudyLoad::Remote { faces, force, at } => {
                if at.iter().any(|a| num(a, Dim::LENGTH).is_none()) {
                    v.push((4, "enter the place the force acts at"));
                }
                (faces, &force[..])
            }
        };
        if faces.is_empty() && !matches!(l, StudyLoad::Gravity { .. }) {
            v.push((4, "pick the faces the load acts on"));
        }
        let values: Vec<Option<f64>> = amounts.iter().map(|a| num(a, Dim::NONE)).collect();
        if values.iter().any(|x| x.is_none()) {
            v.push((4, "enter the load's amount as a number"));
        } else if values.iter().all(|x| *x == Some(0.0)) {
            v.push((4, "the load's amount is 0: enter how strong it is"));
        }
    }
    if !st.delta_t.trim().is_empty() && num(&st.delta_t, Dim::NONE).is_none() {
        v.push((4, "the temperature rise is not a number"));
    }
    if st.beyond.yields && !st.beyond.rise.trim().is_empty() && num(&st.beyond.rise, Dim::NONE).is_none_or(|r| r < 0.0) {
        v.push((5, "enter how the yield stress rises as a number, 0 or more"));
    }
    if num(&st.cell, Dim::LENGTH).is_none_or(|c| c <= 0.0) {
        v.push((5, "enter a cell size above 0"));
    }
    v.dedup();
    v
}

/// What a thermal study still needs, in step order.
fn thermal_missing(st: &ThermalStudyDef, part: bool, num: &dyn Fn(&str, Dim) -> Option<f64>) -> Vec<Missing> {
    let mut v = Vec::new();
    if !part {
        v.push((1, "choose the part"));
    }
    if !st.loads.iter().any(|l| !matches!(l, ThermalLoadDef::HeatFlow { .. })) {
        v.push((3, "add a known temperature or air cooling"));
    }
    for l in &st.loads {
        let (step, faces, bad) = match l {
            ThermalLoadDef::Temperature { faces, celsius } => (3, faces, num(celsius, Dim::NONE).is_none()),
            ThermalLoadDef::Convection { faces, coefficient, ambient } => {
                (3, faces, num(coefficient, Dim::NONE).is_none_or(|h| h <= 0.0) || num(ambient, Dim::NONE).is_none())
            }
            ThermalLoadDef::HeatFlow { faces, watts } => (4, faces, num(watts, Dim::NONE).is_none()),
        };
        if faces.is_empty() {
            v.push((step, "pick the faces it acts on"));
        }
        if bad {
            v.push((step, "enter its amounts as numbers (air cooling above 0)"));
        }
    }
    if num(&st.cell, Dim::LENGTH).is_none_or(|c| c <= 0.0) {
        v.push((5, "enter a cell size above 0"));
    }
    v.sort_by_key(|m| m.0);
    v.dedup();
    v
}

fn step_state(missing: &[Missing], n: u8) -> Step {
    missing.iter().find(|m| m.0 == n).map_or(Step::Done, |m| Step::Need(m.1))
}

/// One numbered step: its title, REQUIRED / done / optional, then its controls.
pub(super) fn step(ui: &mut egui::Ui, n: u8, title: &str, state: Step, body: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(4.0);
    let edge = if matches!(state, Step::Need(_)) { NEED } else { Color32::from_rgb(58, 63, 74) };
    egui::Frame::new().fill(Color32::from_rgb(38, 41, 49)).stroke(egui::Stroke::new(1.0, edge)).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.strong(format!("{n}. {title}"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match &state {
                // a drawn tick: the app's font has no such character
                Step::Done => {
                    let r = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover()).0;
                    let at = |x: f32, y: f32| r.min + egui::vec2(x, y);
                    ui.painter().line(vec![at(2.0, 7.5), at(5.5, 11.0), at(12.0, 3.0)], egui::Stroke::new(2.0, DONE));
                }
                Step::Need(_) => {
                    ui.colored_label(NEED, RichText::new("REQUIRED").small().strong());
                }
                Step::Optional => {
                    ui.label(RichText::new("optional").small().weak());
                }
            });
        });
        if let Step::Need(what) = &state {
            ui.colored_label(NEED, format!("{}{}.", what[..1].to_uppercase(), &what[1..]));
        }
        // under an id of its own: else the line above, gone with the first digit typed, makes every box below it another
        // one, and the cursor is lost
        let own = ui.scope_id().with(("step", n));
        ui.scope_builder(egui::UiBuilder::new().scope_id(own), body);
    });
}

/// Names a panel button for scripted input (`handle:KEY`).
pub(super) fn mark(ui: &egui::Ui, key: &str, r: &egui::Response) {
    let seen = ui.clip_rect().contains(r.rect.center());
    ui.data_mut(|d| {
        let m = d.get_temp_mut_or_default::<std::collections::BTreeMap<String, egui::Rect>>(egui::Id::unique("sim-marks"));
        m.insert(key.into(), r.rect);
        // (a script that clicks there would hit something else)
        m.insert(format!("hidden:{key}"), if seen { egui::Rect::NOTHING } else { r.rect });
    });
}

/// The run button, and beside it what is still missing. True when pressed. While it solves, a
/// Stop button sets `stop`.
pub(super) fn run_button(ui: &mut egui::Ui, missing: &[Missing], running: bool, label: &str, stop: Option<&Arc<std::sync::atomic::AtomicBool>>, doing: Option<&(construct_fea::Doing, std::time::Instant)>) -> bool {
    ui.add_space(6.0);
    let ready = missing.is_empty() && !running;
    let b = egui::Button::new(RichText::new(label).strong().color(Color32::WHITE)).min_size(egui::vec2(ui.available_width(), 32.0));
    let b = if ready { b.fill(Color32::from_rgb(0, 112, 196)) } else { b };
    let r = ui.add_enabled(ready, b);
    mark(ui, "sim-run", &r);
    let hit = r.clicked();
    if running {
        ui.horizontal(|ui| {
            ui.spinner();
            if let Some(s) = stop {
                let r = ui.button("Stop");
                mark(ui, "sim-stop", &r);
                if r.clicked() {
                    s.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
        });
        // in a line of its own, where it can wrap
        let stopping = stop.is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed));
        let words = doing.map(|(d, since)| { let w = d.lock().map(|w| w.clone()).unwrap_or_default(); format!("{}, {} s", if w.is_empty() { "starting" } else { &w }, since.elapsed().as_secs()) });
        let r = ui.add(egui::Label::new(if stopping { "Stopping…".into() } else { words.unwrap_or_else(|| "Solving…".into()) }).wrap());
        mark(ui, "sim-doing", &r);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    } else if missing.is_empty() {
        ui.colored_label(DONE, "Everything needed is set.");
    } else {
        ui.colored_label(NEED, "Still needed:");
        for (n, what) in missing {
            ui.colored_label(NEED, format!("   step {n}: {what}"));
        }
    }
    hit
}

/// Beside the text of a field: its frame on both sides and the cursor.
const AROUND: f32 = 20.0;

/// How wide a field has to be for a text so wide: at least `least`, and not so much that it runs out
/// of the panel.
fn amount_width(text: f32, least: f32) -> f32 {
    (text + AROUND).clamp(least, 230.0)
}

/// A field for an amount. It grows with what is typed, and what still does not fit is in its tip.
pub(super) fn amount_field(ui: &mut egui::Ui, text: &mut String, least: f32) -> egui::Response {
    amount_field_as(ui, None, text, least)
}

/// The same under an id of its own, for a field that can move while it is typed in.
fn amount_field_as(ui: &mut egui::Ui, id: Option<egui::Id>, text: &mut String, least: f32) -> egui::Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let wide = ui.painter().layout_no_wrap(text.clone(), font, Color32::WHITE).size().x;
    let width = amount_width(wide, least);
    let mut edit = egui::TextEdit::singleline(text).desired_width(width);
    if let Some(id) = id {
        edit = edit.id(id);
    }
    let r = ui.add(edit);
    if wide + AROUND > width { r.on_hover_text(text.as_str()) } else { r }
}

/// X, Y and Z of something: side by side, or below each other as soon as one is long. Marks the
/// fields for scripted input by `key` and their number.
pub(super) fn three_fields(ui: &mut egui::Ui, before: &str, three: &mut [String; 3], after: &str, key: Option<&str>) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let long = three.iter().any(|t| ui.painter().layout_no_wrap(t.clone(), font.clone(), Color32::WHITE).size().x + AROUND > 60.0);
    let id = ui.scope_id().with(("three", before));
    let mut one = |ui: &mut egui::Ui, k: usize| {
        ui.label(["X", "Y", "Z"][k]);
        let r = amount_field_as(ui, Some(id.with(k)), &mut three[k], 44.0);
        if let Some(key) = key {
            mark(ui, &format!("{key}-{k}"), &r);
        }
    };
    if long {
        if !before.is_empty() {
            ui.label(before);
        }
        for k in 0..3 {
            ui.horizontal(|ui| {
                one(ui, k);
                ui.label(after);
            });
        }
    } else {
        ui.horizontal(|ui| {
            if !before.is_empty() {
                ui.label(before);
            }
            (0..3).for_each(|k| one(ui, k));
            ui.label(after);
        });
    }
}

/// A label moved up until it is clear of those already there.
fn clear_of(placed: &[egui::Rect], mut r: egui::Rect) -> egui::Rect {
    while let Some(q) = placed.iter().find(|q| q.shrink(0.5).intersects(r)) {
        r = r.translate(egui::vec2(0.0, q.min.y - r.max.y));
    }
    r
}

/// The button that starts or ends picking faces for a step, with how many it has.
/// `selected`: faces already selected, taken at once. Returns true when the list changed.
fn faces_button(ui: &mut egui::Ui, faces: &mut Vec<FaceRef>, me: SimPick, pick: &mut Option<SimPick>, selected: &[FaceRef]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let on = *pick == Some(me);
        let b = if on { egui::Button::selectable(true, "Done picking") } else { egui::Button::new(if selected.is_empty() { "Pick faces" } else { "Use selected faces" }) };
        let r = ui.add(b).on_hover_text("then click faces on the model; click one again to take it out");
        mark(
            ui,
            &match me {
                SimPick::Held => "sim-held".to_string(),
                SimPick::Slide(i) => format!("sim-slide{i}"),
                SimPick::Load(i) => format!("sim-load{i}"),
                SimPick::Heat(i) => format!("sim-heat{i}"),
                SimPick::Read => "sim-read".to_string(),
            },
            &r,
        );
        if r.clicked() {
            if on {
                *pick = None;
            } else if selected.is_empty() {
                *pick = Some(me);
            } else {
                for f in selected {
                    if !faces.iter().any(|x| x.name == f.name) {
                        faces.push(f.clone());
                    }
                }
                changed = true;
            }
        }
        ui.label(match faces.len() {
            0 => "no faces yet".to_string(),
            1 => "1 face".to_string(),
            n => format!("{n} faces"),
        });
        if !faces.is_empty() && ui.small_button("Clear").clicked() {
            faces.clear();
            changed = true;
        }
    });
    if *pick == Some(me) {
        ui.colored_label(Color32::from_rgb(255, 220, 120), "Click the faces on the model.");
    }
    changed
}

pub(super) fn material_combo(ui: &mut egui::Ui, id: &str, material: &mut String, own: &str, mine: &[construct_model::material::Material]) {
    egui::ComboBox::from_id_salt(id).width(ui.available_width() - 8.0).selected_text(if material.is_empty() { own.to_string() } else { material.clone() }).show_ui(ui, |ui| {
        ui.selectable_value(material, String::new(), own);
        for m in mine.iter().chain(construct_model::material::LIBRARY) {
            ui.selectable_value(material, m.name.to_string(), m.name.as_ref());
        }
    });
}

/// How fine the calculation is: a preset sized to the part, or a cell size typed in.
fn detail_ui(ui: &mut egui::Ui, id: &str, cell: &mut String, part: Option<(f64, DVec3)>) {
    let sizes: Vec<String> = part.map(|(v, s)| DETAIL.iter().map(|(_, n)| cell_for(v, s, *n)).collect()).unwrap_or_default();
    let now = sizes.iter().position(|s| s == cell);
    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_id_salt(id).selected_text(now.map_or("Custom", |i| DETAIL[i].0)).show_ui(ui, |ui| {
            for (i, s) in sizes.iter().enumerate() {
                if ui.selectable_label(now == Some(i), format!("{}: {s} cells", DETAIL[i].0)).clicked() {
                    *cell = s.clone();
                }
            }
        });
        ui.label("cell size");
        let r = amount_field(ui, cell, 60.0);
        mark(ui, "sim-cell", &r);
    });
}

impl App {
    /// The volume and box of a solid body, when it is in the model.
    pub(super) fn part_size(&self, body: BodyId) -> Option<(f64, DVec3)> {
        match &self.scene.as_ref()?.body(body)?.kind {
            SceneBodyKind::Solid { mass: Some(m), .. } => Some((m.volume, m.bbox_max - m.bbox_min)),
            _ => None,
        }
    }

    /// The part a new study is about: what is selected, else the only solid there is.
    fn part_to_study(&self) -> Option<BodyId> {
        let picked = self.sel_bodies().first().copied().or_else(|| self.sel_faces().first().map(|f| f.body));
        if let Some(b) = picked {
            return self.part_size(b).map(|_| b);
        }
        let s = self.scene.as_ref()?;
        let mut solids = s.bodies.iter().filter(|b| b.visible && matches!(b.kind, SceneBodyKind::Solid { .. }));
        match (solids.next(), solids.next()) {
            (Some(b), None) => Some(b.id),
            _ => None,
        }
    }

    /// A hash of everything in the design that a result depends on.
    pub(super) fn design_hash(&mut self) -> u64 {
        if let Some((rev, h)) = self.sim.hash
            && rev == self.scene_rev
        {
            return h;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{:?}{:?}{:?}{:?}{:?}", self.doc.active(), self.doc.params, self.doc.materials, self.doc.body_materials, self.doc.units).hash(&mut h);
        let h = h.finish();
        self.sim.hash = Some((self.scene_rev, h));
        h
    }

    pub(super) fn simulation_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Simulation");
        ui.horizontal_wrapped(|ui| {
            for (i, (l, tip)) in [("Strength", "Will it hold? Stress: forces on a part, how much it bends and how close it is to breaking"), ("Heat", "How hot does it get? Thermal: the steady temperatures in a part"), ("Collisions", "Do parts collide? Interference: overlaps and gaps between bodies"), ("Lightest", "What is the least material that still holds? Takes away what a part does not need")].iter().enumerate() {
                if {
                    let r = ui.add(egui::Button::selectable(self.sim.tab == i as u8, *l).min_size(egui::vec2(0.0, 28.0))).on_hover_text(*tip);
                    mark(ui, &format!("sim-tab-{i}"), &r);
                    r.clicked()
                } {
                    self.sim.tab = i as u8;
                    self.sim.pick = None;
                    self.sim.error = None;
                }
            }
        });
        match self.sim.tab {
            0 => self.stress_panel(ui),
            1 => self.thermal_panel(ui),
            3 => self.light_panel(ui),
            _ => self.interference_panel(ui),
        }
        self.take_marks(ui);
    }

    /// Hands the marked buttons to scripted input.
    pub(super) fn take_marks(&mut self, ui: &egui::Ui) {
        if (self.shot.is_some() || cfg!(test))
            && let Some(m) = ui.data(|d| d.get_temp::<std::collections::BTreeMap<String, egui::Rect>>(egui::Id::unique("sim-marks")))
        {
            self.handle_rects.extend(m);
        }
    }

    /// Step 1, shared by the stress and thermal studies. Returns the part to change to.
    fn part_step(&self, ui: &mut egui::Ui, body: Option<BodyId>, missing: &[Missing]) -> Option<BodyId> {
        let mut to = None;
        step(ui, 1, "Part", step_state(missing, 1), |ui| {
            let name = |b: BodyId| self.scene.as_ref().and_then(|s| s.body(b)).map(|b| b.name.clone()).unwrap_or_else(|| b.to_string());
            match body {
                Some(b) => {
                    ui.label(name(b));
                    if let Some(o) = self.part_to_study().filter(|o| *o != b)
                        && !self.sel.is_empty()
                        && ui.button(format!("Study {} instead", name(o))).clicked()
                    {
                        to = Some(o);
                    }
                }
                None => {
                    ui.label("Click the part on the model or in the browser.");
                }
            }
        });
        to
    }

    /// "Use the part's material", naming it.
    pub(super) fn own_material(&self, body: BodyId) -> String {
        match self.doc.body_materials.get(&body) {
            Some(m) => format!("{m} (the part's own)"),
            None => "Steel (none set on the part)".into(),
        }
    }

    /// The study of the Strength tab, as it is there or would be.
    pub(super) fn strength_study(&self) -> Option<StressStudy> {
        self.study_draft.clone().or_else(|| self.doc.studies.first().cloned())
    }

    /// How many things that study still needs.
    pub(super) fn strength_missing(&self, st: &StressStudy) -> usize {
        let num = |t: &str, d: Dim| self.scene.as_ref().and_then(|s| s.params.eval_field(t, d).ok()).filter(|v| v.is_finite());
        stress_missing(st, self.part_size(st.body).is_some(), &num).len()
    }

    fn stress_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Will it hold? How much a part bends under forces, and how close it is to failing.").weak());
        if self.study_draft.is_none() {
            self.study_draft = self.doc.studies.first().cloned().or_else(|| {
                let body = self.part_to_study()?;
                let (v, s) = self.part_size(body)?;
                Some(StressStudy { name: "Study 1".into(), body, cell: cell_for(v, s, DETAIL[1].1), material: String::new(), fixed: vec![], sliding: vec![], loads: vec![], delta_t: String::new(), thermal: None, elements: Default::default(), beyond: Default::default(), event: None })
            });
        }
        let Some(mut st) = self.study_draft.clone() else {
            self.part_step(ui, None, &[(1, "choose the part")]);
            return;
        };
        let sc = self.scene.clone();
        let num = |t: &str, d: Dim| sc.as_ref().and_then(|s| s.params.eval_field(t, d).ok()).filter(|v| v.is_finite());
        let part = self.part_size(st.body);
        let missing = stress_missing(&st, part.is_some(), &num);
        let selected: Vec<FaceRef> = self.sel_faces().into_iter().filter(|f| f.body == st.body).collect();
        let mut pick = self.sim.pick;
        let mut used = false;

        if let Some(b) = self.part_step(ui, part.map(|_| st.body), &missing)
            && let Some((v, s)) = self.part_size(b)
        {
            st = StressStudy { name: st.name.clone(), body: b, cell: cell_for(v, s, DETAIL[1].1), material: String::new(), fixed: vec![], sliding: vec![], loads: vec![], delta_t: String::new(), thermal: None, elements: Default::default(), beyond: Default::default(), event: None };
            pick = None;
        }
        let own = self.own_material(st.body);
        step(ui, 2, "Material", Step::Done, |ui| material_combo(ui, "stress-mat", &mut st.material, &own, &self.doc.materials));
        step(ui, 3, "Where is it held?", step_state(&missing, 3), |ui| {
            ui.label(RichText::new("Faces that cannot move: bolted, glued or clamped.").weak().small());
            used |= faces_button(ui, &mut st.fixed, SimPick::Held, &mut pick, &selected);
            let mut remove = None;
            for (i, h) in st.sliding.iter_mut().enumerate() {
                ui.push_id(("slide", i), |ui| {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.strong("Sliding support");
                        if ui.small_button("Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("cannot move along");
                        for (k, l) in ["X", "Y", "Z"].iter().enumerate() {
                            let r = ui.checkbox(&mut h.hold[k], *l);
                            mark(ui, &format!("sim-slide{i}-{}", l.to_lowercase()), &r);
                        }
                    });
                    used |= faces_button(ui, &mut h.faces, SimPick::Slide(i), &mut pick, &selected);
                });
            }
            if let Some(i) = remove {
                st.sliding.remove(i);
                pick = None;
            }
            let r = ui.button("+ Sliding support").on_hover_text("faces that rest on something or run in a guide: held one way, free to slide the other ways. Good for the cut side of half a part, too");
            mark(ui, "sim-slide", &r);
            if r.clicked() {
                st.sliding.push(construct_model::SlidingFaces { faces: selected.clone(), hold: [false, false, true] });
                used |= !selected.is_empty();
                pick = selected.is_empty().then(|| SimPick::Slide(st.sliding.len() - 1));
            }
        });
        let body = st.body;
        step(ui, 4, "What pushes on it?", step_state(&missing, 4), |ui| {
            let mut remove = None;
            for (i, l) in st.loads.iter_mut().enumerate() {
                ui.push_id(("load", i), |ui| {
                    ui.horizontal(|ui| {
                        ui.strong(match l {
                            StudyLoad::Force { .. } => "Force",
                            StudyLoad::Pressure { .. } | StudyLoad::Square { pressure: true, .. } => "Pressure",
                            StudyLoad::Square { .. } => "Force",
                            StudyLoad::Gravity { .. } => "Own weight",
                            StudyLoad::Remote { .. } => "Force at a distance",
                        });
                        if ui.small_button("Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                    let mut other = None;
                    match l {
                        StudyLoad::Force { faces, force } => {
                            force_ui(ui, force, "N", &num);
                            used |= faces_button(ui, faces, SimPick::Load(i), &mut pick, &selected);
                            let r = ui.small_button("Square to the face").on_hover_text("one amount, straight into the face or out of it, with angles to lean it");
                            mark(ui, &format!("sim-square{i}"), &r);
                            if r.clicked() {
                                let amount = square_amount(one_way(sc.as_ref().and_then(|s| s.body(body)), faces, [0.0; 3]), force, &num);
                                other = Some(StudyLoad::Square { faces: faces.clone(), amount, pressure: false, turn: Default::default() });
                            }
                        }
                        StudyLoad::Pressure { faces, pressure } => {
                            let mut turn = <[String; 3]>::default();
                            square_ui(ui, i, pressure, true, &mut turn, &num);
                            used |= faces_button(ui, faces, SimPick::Load(i), &mut pick, &selected);
                            // only one that leans is of a kind older versions do not know
                            if turn.iter().any(|t| !t.is_empty()) {
                                other = Some(StudyLoad::Square { faces: faces.clone(), amount: pressure.clone(), pressure: true, turn });
                            }
                        }
                        StudyLoad::Square { faces, amount, pressure, turn } => {
                            square_ui(ui, i, amount, *pressure, turn, &num);
                            used |= faces_button(ui, faces, SimPick::Load(i), &mut pick, &selected);
                            if *pressure {
                                if turn.iter().all(|t| t.is_empty()) {
                                    other = Some(StudyLoad::Pressure { faces: faces.clone(), pressure: amount.clone() });
                                }
                            } else {
                                let r = ui.small_button("By X, Y and Z").on_hover_text("give the force along the axes of the design instead, whatever way the face looks");
                                mark(ui, &format!("sim-xyz{i}"), &r);
                                if r.clicked() {
                                    let by = [0, 1, 2].map(|k| num(&turn[k], Dim::ANGLE).unwrap_or(0.0));
                                    let out = one_way(sc.as_ref().and_then(|s| s.body(body)), faces, by);
                                    other = Some(StudyLoad::Force { faces: faces.clone(), force: by_axes(out, amount, &num) });
                                }
                            }
                        }
                        StudyLoad::Gravity { acceleration } => {
                            force_ui(ui, acceleration, "m/s²", &num);
                            ui.label(RichText::new("on the whole part, by its material's density").weak().small());
                        }
                        StudyLoad::Remote { faces, force, at } => {
                            force_ui(ui, force, "N", &num);
                            three_fields(ui, "acts at", at, "", Some(&format!("sim-at{i}")));
                            used |= faces_button(ui, faces, SimPick::Load(i), &mut pick, &selected);
                        }
                    }
                    if let Some(o) = other {
                        *l = o;
                    }
                    ui.separator();
                });
            }
            if let Some(i) = remove {
                st.loads.remove(i);
                pick = None;
            }
            ui.horizontal_wrapped(|ui| {
                let mut add = None;
                let r = ui.button("+ Force").on_hover_text("a push or pull in newtons, square to the faces and shared by them");
                mark(ui, "sim-force", &r);
                if r.clicked() {
                    add = Some(StudyLoad::Square { faces: selected.clone(), amount: "100".into(), pressure: false, turn: Default::default() });
                }
                let r = ui.button("+ Pressure").on_hover_text("a push on every bit of the face, such as air or water");
                mark(ui, "sim-pressure", &r);
                if r.clicked() {
                    add = Some(StudyLoad::Pressure { faces: selected.clone(), pressure: "0.1".into() });
                }
                let r = ui.button("+ Own weight").on_hover_text("gravity on the whole part");
                mark(ui, "sim-gravity", &r);
                if r.clicked() {
                    add = Some(StudyLoad::Gravity { acceleration: ["0".into(), "0".into(), "-9.80665".into()] });
                }
                let r = ui.button("+ Force at a distance").on_hover_text("a force on something fastened to these faces, such as a weight on an arm: they carry its turning as well");
                mark(ui, "sim-remote", &r);
                if r.clicked() {
                    add = Some(StudyLoad::Remote { faces: selected.clone(), force: ["0".into(), "0".into(), "-100".into()], at: ["0 mm".into(), "0 mm".into(), "0 mm".into()] });
                }
                if let Some(l) = add {
                    let whole = matches!(l, StudyLoad::Gravity { .. });
                    st.loads.push(l);
                    used |= !whole && !selected.is_empty();
                    pick = (!whole && selected.is_empty()).then(|| SimPick::Load(st.loads.len() - 1));
                }
            });
        });
        step(ui, 5, "Detail", step_state(&missing, 5), |ui| {
            detail_ui(ui, "stress-detail", &mut st.cell, part);
            ui.horizontal_wrapped(|ui| {
                use construct_model::StudyElements::{Auto, Cubes, Surface};
                for (e, key, words, tip) in [
                    (Auto, "auto", "Best", "elements that follow the surface where the part can be filled with them, else cubes; the result says which"),
                    (Surface, "surface", "On the surface", "only elements that follow the surface: right at curved faces and sharp edges"),
                    (Cubes, "cubes", "Cubes", "equal cubes, as in earlier versions: they make steps on curved faces, and the stress there can be far off"),
                ] {
                    let b = ui.selectable_value(&mut st.elements, e, words).on_hover_text(tip);
                    mark(ui, &format!("stress-elements-{key}"), &b);
                }
            });
        });
        ui.add_space(4.0);
        ui.label(RichText::new("Does it happen suddenly?").strong());
        ui.horizontal_wrapped(|ui| {
            use construct_model::{Happens, StudyEvent};
            let is = |k: u8| match st.event.as_ref().map(|e| &e.what) { None => k == 0, Some(Happens::Sudden) => k == 1, Some(Happens::Blow { .. }) => k == 2, Some(Happens::Falls { .. }) => k == 3 };
            let mut new = None;
            for (k, key, words, tip) in [
                (0, "no", "No", "the load rests on the part: the usual study"),
                (1, "sudden", "The load is there at once", "the part swings, and moves up to about twice as far as when the load rests on it"),
                (2, "blow", "A blow", "the load comes and goes within a moment, such as a hammer's"),
                (3, "falls", "It falls", "the part falls on a hard floor. What holds it and pushes on it does not count then"),
            ] {
                let r = ui.selectable_label(is(k), words).on_hover_text(tip);
                mark(ui, &format!("stress-event-{key}"), &r);
                if r.clicked() && !is(k) {
                    new = Some(k);
                }
            }
            if let Some(k) = new {
                st.event = [None, Some(Happens::Sudden), Some(Happens::Blow { lasts: "1".into() }), Some(Happens::Falls { height: "1 m".into(), down: ["0".into(), "0".into(), "-1".into()] })][k as usize].clone().map(|what| StudyEvent { what, look: String::new() });
                if st.event.is_some() {
                    st.beyond = Default::default();
                }
            }
        });
        if let Some(e) = &mut st.event {
            use construct_model::Happens;
            ui.horizontal_wrapped(|ui| match &mut e.what {
                Happens::Sudden => {}
                Happens::Blow { lasts } => {
                    ui.label("It lasts");
                    let r = amount_field(ui, lasts, 50.0);
                    mark(ui, "stress-blow", &r);
                    ui.label("ms (thousandths of a second)");
                }
                Happens::Falls { height, down } => {
                    ui.label("from a height of");
                    let r = amount_field(ui, height, 60.0);
                    mark(ui, "stress-height", &r);
                    ui.label("on the side facing");
                    for (d, words) in [(["0", "0", "-1"], "down"), (["-1", "0", "0"], "left"), (["1", "0", "0"], "right"), (["0", "-1", "0"], "front"), (["0", "1", "0"], "back"), (["0", "0", "1"], "up")] {
                        if ui.selectable_label(down[..] == d.map(String::from)[..], words).clicked() {
                            *down = d.map(String::from);
                        }
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Look for");
                let r = amount_field(ui, &mut e.look, 50.0);
                mark(ui, "stress-look", &r);
                ui.label("ms. Empty: as long as it takes to see it.");
            });
            ui.label(RichText::new("A fall and what a load does within a moment take many small steps: start with a coarse detail.").weak().small());
        } else {
        ui.label(RichText::new("Does it bend a lot, or stay bent?").strong());
        ui.horizontal_wrapped(|ui| {
            let b = &mut st.beyond;
            for (large, yields, key, words, tip) in [
                (false, false, "usual", "Neither", "the usual study: for stiff parts that move little and spring back. Quick"),
                (true, false, "large", "It bends a lot", "for thin parts such as springs, clips and strips: the load comes on in steps, and the part's new shape counts. Takes minutes"),
                (false, true, "yields", "It may stay bent", "metal loaded past its strength gives, and does not spring back all the way. Shows how much stays when the load is off, or at what load it gives way. Takes minutes"),
                (true, true, "both", "Both", "for thin metal parts that are bent far and stay bent. Takes minutes"),
            ] {
                let r = ui.selectable_label((b.large, b.yields) == (large, yields), words).on_hover_text(tip);
                mark(ui, &format!("stress-bend-{key}"), &r);
                if r.clicked() {
                    // what stays is the answer to the question, so the load comes off again
                    *b = construct_model::Beyond { large, yields, rise: if yields { b.rise.clone() } else { String::new() }, let_go: yields };
                }
            }
        });
        if st.beyond.yields {
            let own = if st.material.is_empty() { self.own_material(st.body) } else { st.material.clone() };
            if let Some(m) = construct_io::stress_material(&self.doc, st.body, &st.material).ok().filter(|m| m.yield_strength > 0.0) {
                ui.label(format!("{own} starts to stay bent at {} MPa (its yield strength).", neat(m.yield_strength)));
            }
            egui::CollapsingHeader::new("If you know how the metal hardens").id_salt("stress-hardens").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("its yield stress rises by");
                    amount_field(ui, &mut st.beyond.rise, 50.0);
                    ui.label("MPa for a plastic strain of 1. Empty: not at all, which is the careful side.");
                });
                ui.checkbox(&mut st.beyond.let_go, "Take the load off again at the end");
            });
        }
        }
        let more = egui::CollapsingHeader::new("More (optional): temperature").id_salt("stress-more").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Heated evenly by");
                amount_field(ui, &mut st.delta_t, 50.0);
                ui.label("°C");
            });
            if let Some(ts) = self.doc.thermal_studies.first().filter(|t| t.body == st.body) {
                let mut on = st.thermal.is_some();
                if ui.checkbox(&mut on, format!("Use the temperatures of \"{}\"", ts.name)).on_hover_text("needs the same cell size in both studies").changed() {
                    st.thermal = on.then(|| (ts.name.clone(), "20".into()));
                    st.cell = ts.cell.clone();
                }
                if let Some((_, reference)) = &mut st.thermal {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("stress-free at");
                        amount_field(ui, reference, 50.0);
                        ui.label("°C");
                    });
                }
            }
        });
        mark(ui, "stress-more", &more.header_response);

        let missing = stress_missing(&st, self.part_size(st.body).is_some(), &num);
        let (mut run, mut buckle, mut swings, mut over) = (false, false, false, false);
        let running = self.stress_rx.is_some() || self.buckle_rx.is_some() || self.swing_rx.is_some();
        run |= run_button(ui, &missing, running, "Run stress study", self.sim.stop.as_ref(), self.sim.doing.as_ref());
        ui.horizontal_wrapped(|ui| {
            let loads = !st.loads.is_empty() && missing.is_empty() && !running;
            let r = ui.add_enabled(loads, egui::Button::new("Check buckling")).on_hover_text("for long, thin parts: how many times these loads it takes before it folds sideways. Can take minutes; a coarser detail is quicker");
            mark(ui, "sim-buckle", &r);
            buckle = r.clicked();
            let ready = !running && !missing.iter().any(|m| matches!(m.0, 1 | 2)) && num(&st.cell, Dim::LENGTH).is_some_and(|c| c > 0.0);
            let r = ui.add_enabled(ready, egui::Button::new("How it swings")).on_hover_text("how often a second the part swings by itself, and in which shapes: near a motor's turns that is trouble. What pushes on it does not count, and it may hang free");
            mark(ui, "sim-swings", &r);
            swings = r.clicked();
            over = ui.button("Start over").on_hover_text("clears this study").clicked();
        });
        if run || buckle || swings {
            pick = None;
            self.sim.error = None;
            // the first saved study is the one edited here; the others stay
            let mut studies = self.doc.studies.clone();
            if studies.first() != Some(&st) {
                if studies.is_empty() { studies.push(st.clone()) } else { studies[0] = st.clone() }
                self.apply(Command::SetStudies { studies });
            }
            let (doc, study) = (self.doc.clone(), st.clone());
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            self.sim.stop = Some(stop.clone());
            let doing = construct_fea::Doing::default();
            self.sim.doing = Some((doing.clone(), std::time::Instant::now()));
            if run {
                let h = self.design_hash();
                self.sim.stress_of = Some((st.clone(), h));
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let sc = fresh_scene(&doc);
                    let _ = tx.send(construct_fea::with_progress(doing, || construct_fea::with_stop(stop, || construct_io::stress_answer(&sc, &doc, &study))));
                });
                self.stress_rx = Some(rx);
            } else if swings {
                self.moved.shape_of = Some((st.clone(), self.design_hash()));
                self.moved.swings.clear();
                (self.moved.buckled, self.moved.picked, self.moved.show_buckled) = (None, None, false);
                self.buckle_factors.clear();
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let sc = fresh_scene(&doc);
                    let _ = tx.send(construct_fea::with_progress(doing, || construct_fea::with_stop(stop, || construct_io::swings(&sc, &doc, &study, 6))));
                });
                self.swing_rx = Some(rx);
            } else {
                let h = self.design_hash();
                self.sim.buckle_of = Some((st.clone(), h));
                self.buckle_factors.clear();
                self.moved.shape_of = Some((st.clone(), h));
                self.moved.swings.clear();
                (self.moved.buckled, self.moved.picked, self.moved.show_buckled) = (None, None, false);
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let sc = fresh_scene(&doc);
                    let _ = tx.send(construct_fea::with_stop(stop, || construct_io::buckling(&sc, &doc, &study, 1).map(|b| { let m = construct_fea::Moves::of_cells(&b.nodes, b.shapes.first().map_or(&[], |s| &s[..]), b.origin, b.cell); (b.factors, Arc::new(m)) })));
                });
                self.buckle_rx = Some(rx);
            }
        }
        self.sim.pick = pick;
        if used {
            self.sel.clear();
        }
        self.study_draft = Some(st);
        if over {
            if !self.doc.studies.is_empty() {
                let studies = self.doc.studies[1..].to_vec();
                self.apply(Command::SetStudies { studies });
            }
            self.study_draft = None;
            self.stress_result = None;
            self.buckle_factors.clear();
            (self.moved.buckled, self.moved.show_buckled) = (None, false);
            self.moved.swings.clear();
            self.sim.pick = None;
            self.sim.error = None;
            self.sel.clear();
        }
        if let Some(Ok(r)) = self.stress_rx.as_ref().map(|rx| rx.try_recv()) {
            self.stress_rx = None;
            match r {
                Ok(r) => {
                    let r = Arc::new(r);
                    let falls = self.sim.stress_of.as_ref().is_some_and(|s| matches!(&s.0.event, Some(e) if matches!(e.what, construct_model::Happens::Falls { .. })));
                    self.moment_first(&r, falls);
                    if let Some((study, design)) = self.sim.stress_of.clone() {
                        self.sim.runs.retain(|x| x.study != study || x.design != design);
                        self.sim.runs.push(Run { study, design, result: r.clone() });
                        if self.sim.runs.len() > RUNS {
                            self.sim.runs.remove(0);
                        }
                    }
                    self.stress_result = Some(r);
                    self.moved.show_buckled = false;
                    self.sim.number[0] += 1;
                    self.stress_view = true;
                    self.sim.show_answer = true;
                }
                Err(e) => self.sim_failed(e),
            }
        }
        if let Some(Ok(r)) = self.swing_rx.as_ref().map(|rx| rx.try_recv()) {
            self.swing_rx = None;
            match r {
                Ok((often, shapes)) => {
                    self.moved.swings = often.into_iter().zip(shapes.into_iter().map(Arc::new)).collect();
                    self.pick_swing(0);
                }
                Err(e) => self.sim_failed(e),
            }
        }
        if let Some(Ok(r)) = self.buckle_rx.as_ref().map(|rx| rx.try_recv()) {
            self.buckle_rx = None;
            match r {
                Ok((f, shape)) => {
                    self.buckle_factors = f;
                    self.moved.buckled = Some(shape);
                    self.moved.show_buckled = true;
                    self.sim.number[2] += 1;
                    self.stress_view = true;
                    self.sim.show_answer = true;
                }
                Err(e) => self.sim_failed(e),
            }
        }
        self.swings_ui(ui);
        self.stress_answer(ui);
    }

    fn sim_failed(&mut self, e: String) {
        if e == construct_fea::STOPPED {
            self.info("Stopped.");
        } else {
            self.sim.error = Some(e);
        }
    }

    /// The heading over an answer, scrolled into view when the answer is new.
    fn answer_heading(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        let r = ui.strong("Result");
        if std::mem::take(&mut self.sim.show_answer) {
            r.scroll_to_me(Some(egui::Align::Min));
        }
    }

    /// The study results, for scripted test runs.
    pub(super) fn sim_report(&self) {
        println!("sim: tab {} pick {:?} error {:?}", self.sim.tab, self.sim.pick, self.sim.error);
        println!("sim study: {}", serde_json::to_string(&self.study_draft).unwrap_or_default());
        println!("sim thermal: {}", serde_json::to_string(&self.thermal_draft).unwrap_or_default());
        if let Some(r) = &self.stress_result {
            println!("sim stress: {}, max {:.4} MPa, moves {:.6} mm, safety {:.3}, notes {:?}", r.made_with(), r.max_von_mises, r.max_displacement, r.safety_factor, r.notes);
        }
        if let Some(r) = &self.thermal_result {
            println!("sim heat: {:.3} to {:.3} C", r.min, r.max);
        }
        for (p, v) in self.readings() {
            println!("sim point: {:.3} {:.3} {:.3}: {v}", p.x, p.y, p.z);
        }
        for r in &self.sim.runs {
            println!("sim run: {:?}", self.run_row(r));
        }
        if let Some(t) = self.stress_result.as_ref().and_then(|r| self.settling(r)) {
            println!("sim settled: {t:?}");
        }
        self.light_report();
        self.join_report();
        self.tries_report();
        println!("sim swings: {:?}", self.moved.swings.iter().map(|s| s.0).collect::<Vec<_>>());
        println!("sim buckling: {:?} collisions: {:?}", self.buckle_factors, self.interference);
    }

    fn stress_answer(&mut self, ui: &mut egui::Ui) {
        if let Some(e) = &self.sim.error {
            ui.colored_label(BAD, format!("It could not be solved: {e}"));
        }
        if let Some(f) = self.buckle_factors.first().copied() {
            if self.stress_result.is_none() {
                self.answer_heading(ui);
            }
            let h = self.design_hash();
            let stale = self.sim.buckle_of.as_ref().is_none_or(|(s, d)| Some(s) != self.study_draft.as_ref() || *d != h);
            let (col, text) = if stale {
                (NEED, "The buckling answer is out of date. Check it again.".to_string())
            } else if f >= 3.0 {
                (DONE, format!("Buckles at {f:.1} times these loads"))
            } else if f >= 1.0 {
                (NEED, format!("Buckles at only {f:.2} times these loads"))
            } else {
                (BAD, format!("Buckles: these loads are over the limit ({f:.2} times)"))
            };
            ui.colored_label(col, RichText::new(text).strong());
            if self.stress_result.is_none() && !stale {
                self.shown_ui(ui, false, true);
            }
        }
        let Some(r) = self.stress_result.clone() else { return };
        let h = self.design_hash();
        let stale = self.stress_rx.is_none() && self.sim.stress_of.as_ref().is_none_or(|(s, d)| Some(s) != self.study_draft.as_ref() || *d != h);
        self.answer_heading(ui);
        if stale {
            ui.colored_label(NEED, "Out of date: the study or the design changed. Run it again.");
        }
        if !r.converged {
            ui.colored_label(BAD, "The solver did not settle, so these numbers cannot be trusted. Try a coarser detail.");
        }
        for n in &r.notes {
            ui.colored_label(NEED, format!("Note: {n}."));
        }
        let (col, text) = stress_verdict(&r);
        if r.converged {
            ui.colored_label(col, RichText::new(text).strong().size(15.0));
        }
        if let Some(t) = r.plain() {
            ui.label(RichText::new(t).strong());
        }
        // both columns wrap: a line longer than the panel would push it wider, and again in each frame
        const NAMES: f32 = 135.0;
        let wide = (ui.available_width() - NAMES - 2.0 * ui.spacing().item_spacing.x - 4.0).max(100.0);
        egui::Grid::new("stress-numbers").num_columns(2).show(ui, |ui| {
            for (a, b) in [
                ("Safety factor", r.safety()),
                ("Highest stress, von Mises", r.highest()),
                ("Moves at most", format!("{} mm", neat(r.max_displacement))),
                ("Made with", made_with(&r)),
            ].into_iter().chain(r.rows().into_iter()) {
                for (words, most) in [(a.to_string(), NAMES), (b, wide)] {
                    ui.scope(|ui| {
                        ui.set_max_width(most);
                        ui.add(egui::Label::new(words).wrap());
                    });
                }
                ui.end_row();
            }
        });
        ui.checkbox(&mut self.stress_view, "Show the result on the model");
        let shape = self.moved.buckled.is_some();
        ui.add_enabled_ui(self.stress_view, |ui| self.shown_ui(ui, true, shape));
        if let Some(p) = &r.path {
            super::moved::chart(ui, p);
        }
        self.points_ui(ui, stale);
        self.runs_ui(ui, &r, stale);
        ui.label(RichText::new(format!("Blue is 0, red is {}. An estimate{}; run it with a finer detail too, and trust it once the numbers stop changing.", if self.sim.movement { format!("{} mm", neat(r.max_displacement)) } else { format!("{:.3} MPa", r.max_von_mises) }, if r.path.is_none() { " for small bending" } else { "" })).weak().small());
    }

    /// The points where the result is read, and their values.
    fn points_ui(&mut self, ui: &mut egui::Ui, stale: bool) {
        // nothing to read once the study has changed
        if stale && self.sim.pick == Some(SimPick::Read) {
            self.sim.pick = None;
        }
        let on = self.sim.pick == Some(SimPick::Read);
        ui.horizontal(|ui| {
            let b = ui.add_enabled(!stale, egui::Button::selectable(on, if on { "Done reading" } else { "Read at a point" })).on_hover_text("then click anywhere on the part; click a point again to remove it");
            mark(ui, "sim-read", &b);
            if b.clicked() {
                self.sim.pick = (!on).then_some(SimPick::Read);
                match self.sim.tab {
                    0 => self.stress_view = true,
                    _ => self.thermal_view = true,
                }
            }
            if !self.sim.points.is_empty() && ui.button("Clear points").clicked() {
                self.sim.points.clear();
            }
            self.report_button(ui, stale);
        });
        let rows = self.readings();
        if !rows.is_empty() {
            egui::Grid::new("sim-points").num_columns(2).striped(true).show(ui, |ui| {
                for (i, (_, v)) in rows.iter().enumerate() {
                    ui.label(format!("Point {}", i + 1));
                    ui.label(v);
                    ui.end_row();
                }
            });
            if self.sim.tab == 0 {
                ui.label(RichText::new("A point reads the average of the cells round it, so it can be below the highest stress.").weak().small());
            }
        }
    }

    /// Each point on the studied part with what the result on show says there.
    fn readings(&self) -> Vec<(DVec3, String)> {
        // (a buckled shape has no size to read)
        if self.sim.points.is_empty() || self.sim.tab == 0 && self.moved.show_buckled {
            return vec![];
        }
        let (Some((_, body)), Some(f)) = (self.sim_result(), self.sim_fields()) else { return vec![] };
        let read = |p: DVec3| {
            let v: Vec<Option<f64>> = f.iter().map(|f| f.at(p)).collect();
            match v[..] {
                [Some(s), Some(m)] => format!("{} MPa, moves {} mm", neat(s), neat(m)),
                [Some(t)] => format!("{t:.2} °C"),
                _ => "nothing to read here".into(),
            }
        };
        self.sim.points.iter().filter(|p| p.0 == body).map(|p| (p.1, read(p.1))).collect()
    }

    /// The runs kept so far, side by side, and whether the numbers have settled.
    fn runs_ui(&mut self, ui: &mut egui::Ui, now: &Arc<construct_fea::Answer>, stale: bool) {
        if self.sim.runs.len() < 2 {
            return;
        }
        let h = self.design_hash();
        let mut show = None;
        ui.add_space(4.0);
        ui.strong("Compare runs");
        egui::Grid::new("sim-runs").num_columns(6).striped(true).show(ui, |ui| {
            for t in ["Cell", "Material", "MPa", "mm", "Safety", ""] {
                ui.label(RichText::new(t).weak());
            }
            ui.end_row();
            for (i, r) in self.sim.runs.iter().enumerate() {
                for t in self.run_row(r) {
                    ui.label(t);
                }
                if Arc::ptr_eq(&r.result, now) {
                    ui.label(RichText::new("shown").weak());
                } else if r.design != h {
                    ui.label(RichText::new("older design").weak()).on_hover_text("the design has changed since this run");
                } else {
                    let b = ui.small_button("Show").on_hover_text("brings back this run's settings and result");
                    mark(ui, &format!("sim-run{i}"), &b);
                    if b.clicked() {
                        show = Some(i);
                    }
                }
                ui.end_row();
            }
        });
        if !stale && let Some((ok, t)) = self.settling(now) {
            ui.colored_label(if ok { DONE } else { NEED }, t);
        }
        if let Some(r) = show.and_then(|i| self.sim.runs.get(i)) {
            self.study_draft = Some(r.study.clone());
            self.sim.stress_of = Some((r.study.clone(), r.design));
            let (result, falls) = (r.result.clone(), matches!(&r.study.event, Some(e) if matches!(e.what, construct_model::Happens::Falls { .. })));
            self.moment_first(&result, falls);
            self.stress_result = Some(result);
            self.sim.number[0] += 1;
            self.sim.pick = None;
        }
    }

    fn run_row(&self, r: &Run) -> [String; 5] {
        let material = if !r.study.material.is_empty() { r.study.material.clone() } else { self.doc.body_materials.get(&r.study.body).cloned().unwrap_or_else(|| "Steel".into()) };
        [format!("{:.3}", r.result.cell), material, neat(r.result.max_von_mises), neat(r.result.max_displacement), format!("{:.2}", r.result.safety_factor)]
    }

    /// This result against the run with the nearest other detail, all else the same.
    fn settling(&self, now: &Arc<construct_fea::Answer>) -> Option<(bool, String)> {
        let me = self.sim.runs.iter().find(|r| Arc::ptr_eq(&r.result, now))?;
        let far = |r: &Run| (r.result.cell / now.cell).ln().abs();
        let other = self.sim.runs.iter().filter(|r| r.design == me.design && r.result.kind == now.kind && same_but_detail(&r.study, &me.study) && far(r) > 0.05).min_by(|a, b| far(a).total_cmp(&far(b)))?;
        let o = &other.result;
        let (ok, t) = settled((now.max_von_mises, o.max_von_mises), (now.max_displacement, o.max_displacement));
        Some((ok, format!("Against {} of {:.3} mm: {t}", if o.kind == construct_fea::Kind::Cubes { "cubes" } else { "elements" }, o.cell)))
    }

    /// Saves the study on show as a page.
    fn report_button(&mut self, ui: &mut egui::Ui, stale: bool) {
        let b = ui.add_enabled(!stale, egui::Button::new("Save report…")).on_hover_text("the study, its answer, the points read and the runs compared, as a page for any browser");
        mark(ui, "sim-report", &b);
        if !b.clicked() {
            return;
        }
        let Some((name, page)) = self.report() else { return };
        // a scripted run saves beside its picture instead of opening a window
        let path = match &self.shot {
            Some(s) => Some(s.path.with_extension("html")),
            None => rfd::FileDialog::new().add_filter("Web page", &["html"]).set_file_name(format!("{name}.html")).save_file(),
        };
        if let Some(p) = path {
            match std::fs::write(&p, page) {
                Ok(()) => self.info(format!("Saved {}", p.display())),
                Err(e) => self.error(format!("{}: {e}", p.display())),
            }
        }
    }

    /// The report's name and page.
    pub(super) fn report(&self) -> Option<(String, String)> {
        let part = |b: BodyId| self.scene.as_ref().and_then(|s| s.body(b)).map(|b| b.name.clone()).unwrap_or_else(|| b.to_string());
        let row = |a: &str, b: String| vec![a.to_string(), b];
        let words = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let many = |f: &[FaceRef]| format!("{} face{}", f.len(), if f.len() == 1 { "" } else { "s" });
        let material = |own: &str, b: BodyId| if own.is_empty() { self.own_material(b) } else { own.to_string() };
        let (name, verdict, mut tables): (String, String, Vec<report::Table>) = if self.sim.tab == 0 {
            let (st, r) = (self.study_draft.as_ref()?, self.stress_result.as_ref()?);
            let mut setup = vec![row("Part", part(st.body)), row("Material", material(&st.material, st.body)), row("Held still", many(&st.fixed))];
            if st.fixed.is_empty() {
                setup.pop();
            }
            setup.extend(st.sliding.iter().map(|h| {
                let along: Vec<&str> = ["X", "Y", "Z"].into_iter().zip(h.hold).filter(|a| a.1).map(|a| a.0).collect();
                row("Sliding support", format!("{}, held along {}", many(&h.faces), along.join(" and ")))
            }));
            setup.extend(st.loads.iter().map(|l| match l {
                StudyLoad::Gravity { acceleration: a } => row("Own weight", format!("X {}, Y {}, Z {} m/s²", a[0], a[1], a[2])),
                StudyLoad::Remote { faces, force, at } => {
                    row("Force at a distance", format!("X {}, Y {}, Z {} N at ({}, {}, {}) on {}", force[0], force[1], force[2], at[0], at[1], at[2], many(faces)))
                }
                StudyLoad::Force { faces, force } => row("Force", format!("X {}, Y {}, Z {} N on {}", force[0], force[1], force[2], many(faces))),
                StudyLoad::Pressure { faces, pressure } => row("Pressure", format!("{pressure} MPa on {}", many(faces))),
                StudyLoad::Square { faces, amount, pressure, turn } => {
                    let turned: Vec<String> = turn.iter().zip(["X", "Y", "Z"]).filter(|t| !t.0.trim().is_empty()).map(|(t, a)| format!("{t} about {a}")).collect();
                    let leans = if turned.is_empty() { String::new() } else { format!(", turned {} (degrees where no unit is given)", turned.join(", ")) };
                    row(if *pressure { "Pressure" } else { "Force" }, format!("{amount} {} square to {}{leans}", if *pressure { "MPa" } else { "N" }, many(faces)))
                }
            }));
            if !st.delta_t.is_empty() {
                setup.push(row("Warmed by", format!("{} K", st.delta_t)));
            }
            if let Some(e) = &st.event {
                use construct_model::Happens;
                let what = match &e.what {
                    Happens::Sudden => "the load is there at once".into(),
                    Happens::Blow { lasts } => format!("a blow of {lasts} ms, strongest half way"),
                    Happens::Falls { height, down } => format!("falls from {height} on a hard floor, along ({})", down.join(", ")),
                };
                setup.push(row("In time", what));
            }
            if st.beyond.large {
                setup.push(row("Large movement", "counted, the load in steps".into()));
            }
            if st.beyond.yields {
                setup.push(row("Yielding", format!("above the yield strength, which rises by {} MPa for a plastic strain of 1", if st.beyond.rise.is_empty() { "0" } else { &st.beyond.rise })));
            }
            if let Some((t, from)) = &st.thermal {
                setup.push(row("Temperatures", format!("from {t}, stress-free at {from} °C")));
            }
            let answer = vec![
                row("Safety factor", r.safety()),
                row("Highest stress (von Mises)", r.highest()),
                row("Moves at most", format!("{} mm", neat(r.max_displacement))),
                row("Made with", made_with(r)),
            ];
            let mut answer = answer;
            answer.extend(r.plain().map(|t| row("In plain words", t)));
            answer.extend(r.rows().into_iter().map(|(a, b)| row(a, b)));
            answer.extend(r.notes.iter().map(|n| row("Note", n.clone())));
            let mut t = vec![("Set up".into(), vec![], setup), ("Result".into(), vec![], answer)];
            if let Some(x) = &r.times {
                let some = x.seconds.len().div_ceil(25);
                t.push(("In time".into(), words(&["Time (ms)", "Highest stress (MPa)", "Floor (N)"]), (0..x.seconds.len()).step_by(some).map(|k| vec![format!("{:.4}", 1e3 * x.seconds[k]), neat(x.high[k]), format!("{:.0}", x.floor[k])]).collect()));
            }
            if let Some(p) = &r.path {
                t.push(("Load against movement".into(), words(&["Load (%)", "Moves (mm)", "Usual study (mm)"]), p.curve.iter().map(|(s, u)| vec![format!("{:.1}", 100.0 * s), neat(*u), neat(p.linear * s)]).collect()));
            }
            if self.sim.runs.len() > 1 {
                let rows = self.sim.runs.iter().map(|x| {
                    let mut v = self.run_row(x).to_vec();
                    v.push(if Some(x.design) == self.sim.hash.map(|h| h.1) { "this one".into() } else { "an older one".into() });
                    v
                });
                t.push(("Runs compared".into(), words(&["Cell (mm)", "Material", "Highest stress (MPa)", "Moves (mm)", "Safety factor", "Design"]), rows.collect()));
            }
            (st.name.clone(), stress_verdict(r).1.into(), t)
        } else {
            let (st, r) = (self.thermal_draft.as_ref()?, self.thermal_result.as_ref()?);
            let mut setup = vec![row("Part", part(st.body)), row("Material", material(&st.material, st.body))];
            setup.extend(st.loads.iter().map(|l| match l {
                ThermalLoadDef::Temperature { faces, celsius } => row("Held at", format!("{celsius} °C on {}", many(faces))),
                ThermalLoadDef::HeatFlow { faces, watts } => row("Heated by", format!("{watts} W on {}", many(faces))),
                ThermalLoadDef::Convection { faces, coefficient, ambient } => row("Air", format!("{coefficient} W/(m²·K) at {ambient} °C on {}", many(faces))),
            }));
            setup.push(row("Cells", format!("{} of {:.3} mm", grouped(r.elements.len()), r.cell)));
            let verdict = if r.converged { format!("Hottest {:.2} °C, coolest {:.2} °C", r.max, r.min) } else { NOT_SETTLED.into() };
            (st.name.clone(), verdict, vec![("Set up".into(), vec![], setup)])
        };
        let points = self.readings();
        if !points.is_empty() {
            let rows = points.into_iter().enumerate().map(|(i, (p, v))| vec![(i + 1).to_string(), format!("{:.3}, {:.3}, {:.3}", p.x, p.y, p.z), v]);
            tables.push(("Values at points".into(), words(&["Point", "Place (mm)", "Value"]), rows.collect()));
        }
        let cubes = self.sim.tab != 0 || self.stress_result.as_ref().is_some_and(|r| r.kind == construct_fea::Kind::Cubes);
        let mut notes = vec![if cubes { "Made with Construct. An estimate from a model cut into small cubes: check it with a finer detail, and with a real test before relying on it." } else { "Made with Construct. An estimate from a model divided into small elements that follow the surface: check it with a finer detail, and with a real test before relying on it." }];
        if self.sim.tab == 0 {
            let b = self.study_draft.as_ref().map(|s| s.beyond.clone()).unwrap_or_default();
            let in_time = self.study_draft.as_ref().is_some_and(|s| s.event.is_some());
            notes.push(if in_time { "It follows the part in time, without anything that slows its swinging, and assumes a material that springs back." } else { match (b.large, b.yields) {
                (false, false) => "It assumes small bending and a material that springs back.",
                (true, false) => "It counts large movement, and assumes a material that springs back and is strained by less than 5 %.",
                (false, true) => "It counts yielding, and assumes small bending and strains below 5 %.",
                (true, true) => "It counts large movement and yielding, and assumes strains below 5 %.",
            } });
        }
        let design = &self.doc.meta.name;
        Some((format!("{design} - {name}"), report::html(&format!("{design}: {name}"), &verdict, "", &tables, &notes)))
    }

    fn thermal_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("How hot does it get? The temperatures a part settles at.").weak());
        if self.thermal_draft.is_none() {
            self.thermal_draft = self.doc.thermal_studies.first().cloned().or_else(|| {
                let body = self.part_to_study()?;
                let (v, s) = self.part_size(body)?;
                Some(ThermalStudyDef { name: "Thermal 1".into(), body, cell: cell_for(v, s, DETAIL[1].1), material: String::new(), loads: vec![] })
            });
        }
        let Some(mut st) = self.thermal_draft.clone() else {
            self.part_step(ui, None, &[(1, "choose the part")]);
            return;
        };
        let sc = self.scene.clone();
        let num = |t: &str, d: Dim| sc.as_ref().and_then(|s| s.params.eval_field(t, d).ok()).filter(|v| v.is_finite());
        let part = self.part_size(st.body);
        let missing = thermal_missing(&st, part.is_some(), &num);
        let selected: Vec<FaceRef> = self.sel_faces().into_iter().filter(|f| f.body == st.body).collect();
        let mut pick = self.sim.pick;
        let mut used = false;
        if let Some(b) = self.part_step(ui, part.map(|_| st.body), &missing)
            && let Some((v, s)) = self.part_size(b)
        {
            st = ThermalStudyDef { name: st.name.clone(), body: b, cell: cell_for(v, s, DETAIL[1].1), material: String::new(), loads: vec![] };
            pick = None;
        }
        let own = self.own_material(st.body);
        step(ui, 2, "Material", Step::Done, |ui| material_combo(ui, "thermal-mat", &mut st.material, &own, &self.doc.materials));
        let mut remove = None;
        let mut add = None;
        let mut rows = |ui: &mut egui::Ui, heat: bool, loads: &mut [ThermalLoadDef], pick: &mut Option<SimPick>| {
            for (i, l) in loads.iter_mut().enumerate().filter(|(_, l)| matches!(l, ThermalLoadDef::HeatFlow { .. }) == heat) {
                ui.push_id(("heat", i), |ui| {
                    let faces = match l {
                        ThermalLoadDef::Temperature { faces, celsius } => {
                            ui.horizontal_wrapped(|ui| {
                                ui.strong("Kept at");
                                amount_field(ui, celsius, 50.0);
                                ui.label("°C");
                                if ui.small_button("Remove").clicked() {
                                    remove = Some(i);
                                }
                            });
                            faces
                        }
                        ThermalLoadDef::Convection { faces, coefficient, ambient } => {
                            ui.horizontal_wrapped(|ui| {
                                ui.strong("Air at");
                                amount_field(ui, ambient, 40.0);
                                ui.label("°C");
                                if ui.small_button("Remove").clicked() {
                                    remove = Some(i);
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label("cooling");
                                amount_field(ui, coefficient, 40.0);
                                ui.label("W/m²K").on_hover_text("still air is about 5 to 10, a fan 25 to 100");
                            });
                            faces
                        }
                        ThermalLoadDef::HeatFlow { faces, watts } => {
                            ui.horizontal_wrapped(|ui| {
                                ui.strong("Heat in");
                                amount_field(ui, watts, 50.0);
                                ui.label("W");
                                if ui.small_button("Remove").clicked() {
                                    remove = Some(i);
                                }
                            });
                            faces
                        }
                    };
                    used |= faces_button(ui, faces, SimPick::Heat(i), pick, &selected);
                    ui.separator();
                });
            }
        };
        step(ui, 3, "What sets its temperature?", step_state(&missing, 3), |ui| {
            ui.label(RichText::new("At least one face at a known temperature, or cooled by air.").weak().small());
            rows(ui, false, &mut st.loads, &mut pick);
            ui.horizontal(|ui| {
                let r = ui.button("+ Known temperature");
                mark(ui, "sim-known", &r);
                if r.clicked() {
                    add = Some(ThermalLoadDef::Temperature { faces: selected.clone(), celsius: "20".into() });
                }
                if ui.button("+ Air cooling").clicked() {
                    add = Some(ThermalLoadDef::Convection { faces: selected.clone(), coefficient: "10".into(), ambient: "20".into() });
                }
            });
        });
        let heat = if missing.iter().any(|m| m.0 == 4) { step_state(&missing, 4) } else { Step::Optional };
        step(ui, 4, "What heats it?", heat, |ui| {
            rows(ui, true, &mut st.loads, &mut pick);
            let r = ui.button("+ Heat source").on_hover_text("heat flowing into faces, in watts");
            mark(ui, "sim-heat", &r);
            if r.clicked() {
                add = Some(ThermalLoadDef::HeatFlow { faces: selected.clone(), watts: "5".into() });
            }
        });
        if let Some(i) = remove {
            st.loads.remove(i);
            pick = None;
        }
        if let Some(l) = add {
            st.loads.push(l);
            used |= !selected.is_empty();
            pick = selected.is_empty().then(|| SimPick::Heat(st.loads.len() - 1));
        }
        step(ui, 5, "Detail", step_state(&missing, 5), |ui| detail_ui(ui, "thermal-detail", &mut st.cell, part));
        let missing = thermal_missing(&st, self.part_size(st.body).is_some(), &num);
        let run = run_button(ui, &missing, self.thermal_rx.is_some(), "Run thermal study", self.sim.stop.as_ref(), None);
        let over = ui.button("Start over").on_hover_text("clears this study").clicked();
        if run {
            pick = None;
            self.sim.error = None;
            let mut studies = self.doc.thermal_studies.clone();
            if studies.first() != Some(&st) {
                if studies.is_empty() { studies.push(st.clone()) } else { studies[0] = st.clone() }
                self.apply(Command::SetThermalStudies { studies });
            }
            let h = self.design_hash();
            self.sim.thermal_of = Some((st.clone(), h));
            let (doc, study) = (self.doc.clone(), st.clone());
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            self.sim.stop = Some(stop.clone());
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let sc = fresh_scene(&doc);
                let _ = tx.send(construct_fea::with_stop(stop, || construct_io::thermal(&sc, &doc, &study)));
            });
            self.thermal_rx = Some(rx);
        }
        self.sim.pick = pick;
        if used {
            self.sel.clear();
        }
        self.thermal_draft = Some(st);
        if over {
            if !self.doc.thermal_studies.is_empty() {
                let studies = self.doc.thermal_studies[1..].to_vec();
                self.apply(Command::SetThermalStudies { studies });
            }
            self.thermal_draft = None;
            self.thermal_result = None;
            self.sim.pick = None;
            self.sim.error = None;
            self.sel.clear();
        }
        if let Some(Ok(r)) = self.thermal_rx.as_ref().map(|rx| rx.try_recv()) {
            self.thermal_rx = None;
            match r {
                Ok(r) => {
                    self.thermal_result = Some(Arc::new(r));
                    self.sim.number[1] += 1;
                    self.thermal_view = true;
                    self.sim.show_answer = true;
                }
                Err(e) => self.sim_failed(e),
            }
        }
        if let Some(e) = &self.sim.error {
            ui.colored_label(BAD, format!("It could not be solved: {e}"));
        }
        let Some(r) = self.thermal_result.clone() else { return };
        let h = self.design_hash();
        self.answer_heading(ui);
        if self.thermal_rx.is_none() && self.sim.thermal_of.as_ref().is_none_or(|(s, d)| Some(s) != self.thermal_draft.as_ref() || *d != h) {
            ui.colored_label(NEED, "Out of date: the study or the design changed. Run it again.");
        }
        if !r.converged {
            ui.colored_label(BAD, "The solver did not settle, so these numbers cannot be trusted.");
        }
        ui.label(RichText::new(format!("Hottest {:.1} °C, coolest {:.1} °C", r.max, r.min)).strong().size(15.0));
        ui.checkbox(&mut self.thermal_view, "Show the temperatures on the model (blue cool, red hot)");
        let stale = self.sim_stale();
        self.points_ui(ui, stale);
    }

    fn interference_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Do parts collide? Finds bodies that overlap, or sit closer than you allow.").weak());
        let solids = self.scene.as_ref().map_or(0, |s| s.bodies.iter().filter(|b| matches!(b.kind, SceneBodyKind::Solid { .. })).count());
        let missing: &[Missing] = if solids < 2 { &[(1, "at least two solid parts in the design")] } else { &[] };
        step(ui, 1, "Parts", step_state(missing, 1), |ui| {
            ui.label(format!("{solids} solid part{} in the design; all are checked", if solids == 1 { "" } else { "s" }));
        });
        step(ui, 2, "Smallest gap allowed", Step::Optional, |ui| {
            ui.add(egui::DragValue::new(&mut self.clearance).range(0.0..=100.0).speed(0.1).suffix(" mm"));
            ui.label(RichText::new("0 reports only overlaps.").weak().small());
        });
        if run_button(ui, missing, self.interference_rx.is_some(), "Check for collisions", None, None) {
            self.sim.error = None;
            let doc = self.doc.clone();
            let clr = self.clearance;
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
                construct_io::wire_engine(&mut e);
                let sc = e.recompute(&doc);
                let names: std::collections::BTreeMap<BodyId, String> = sc.bodies.iter().map(|b| (b.id, b.name.clone())).collect();
                let r = e.interference(&[], clr).map(|v| {
                    v.iter()
                        .map(|x| {
                            let (na, nb) = (names.get(&x.a).cloned().unwrap_or_default(), names.get(&x.b).cloned().unwrap_or_default());
                            if x.volume > 0.0 { format!("{na} and {nb} overlap by {:.3} mm³", x.volume) } else { format!("{na} and {nb} are {:.3} mm apart", x.distance) }
                        })
                        .collect()
                });
                let _ = tx.send(r);
            });
            self.interference_rx = Some(rx);
        }
        if let Some(Ok(r)) = self.interference_rx.as_ref().map(|rx| rx.try_recv()) {
            self.interference_rx = None;
            match r {
                Ok(v) => self.interference = Some(v),
                Err(e) => self.sim.error = Some(e),
            }
        }
        if let Some(e) = &self.sim.error {
            ui.colored_label(BAD, e);
        }
        if let Some(v) = &self.interference {
            ui.separator();
            if v.is_empty() {
                ui.colored_label(DONE, "Nothing collides.");
            }
            for l in v {
                ui.colored_label(NEED, l);
            }
        }
    }

    /// True while a study is being solved.
    pub(super) fn solving(&self) -> bool {
        self.stress_rx.is_some() || self.swing_rx.is_some() || self.thermal_rx.is_some() || self.buckle_rx.is_some() || self.interference_rx.is_some() || self.sim.light.running() || self.sim.join.running() || self.sim.tries.running()
    }

    /// A click on the model while a step is picking its faces. False when none is.
    pub(super) fn sim_click(&mut self, hit: &Option<Hit>) -> bool {
        let Some(pick) = self.sim.pick else { return false };
        if pick == SimPick::Read {
            self.sim_read(hit);
            return true;
        }
        let Some(Sel::Face { body, name, hint }) = hit.as_ref().and_then(|h| self.hit_to_sel(h)) else { return true };
        let study = if matches!(pick, SimPick::Heat(_)) { self.thermal_draft.as_ref().map(|s| s.body) } else { self.study_draft.as_ref().map(|s| s.body) };
        if study != Some(body) {
            self.error("That face is on another part than the one being studied.");
            return true;
        }
        let faces = match pick {
            SimPick::Held => self.study_draft.as_mut().map(|s| &mut s.fixed),
            SimPick::Load(i) => self.study_draft.as_mut().and_then(|s| s.loads.get_mut(i)).and_then(|l| l.faces_mut()),
            SimPick::Slide(i) => self.study_draft.as_mut().and_then(|s| s.sliding.get_mut(i)).map(|s| &mut s.faces),
            SimPick::Heat(i) => self.thermal_draft.as_mut().and_then(|s| s.loads.get_mut(i)).map(heat_faces_mut),
            SimPick::Read => None,
        };
        if let Some(v) = faces {
            match v.iter().position(|f| f.name == name) {
                Some(i) => {
                    v.remove(i);
                }
                None => v.push(FaceRef { body, name, hint: Some(hint) }),
            }
        }
        true
    }

    /// What the canvas asks for while a step is picking.
    pub(super) fn sim_prompt(&self) -> Option<&'static str> {
        Some(match self.sim.pick? {
            SimPick::Held => "Click the faces that are held still; click one again to take it out  (Esc when done)",
            SimPick::Slide(_) => "Click the faces that rest or slide there; click one again to take it out  (Esc when done)",
            SimPick::Load(_) => "Click the faces the load acts on; click one again to take it out  (Esc when done)",
            SimPick::Heat(_) => "Click the faces it acts on; click one again to take it out  (Esc when done)",
            SimPick::Read => "Click the part to read the result there; click a point again to remove it  (Esc when done)",
        })
    }

    /// The colour of a face the open study uses: green held, teal sliding, red loaded.
    pub(super) fn sim_face(&self, body: BodyId, name: &str) -> Option<[f32; 3]> {
        if self.ui_cfg.space == Space::Generative {
            return self.join_face(body, name);
        }
        if self.ui_cfg.space != Space::Simulation {
            return None;
        }
        let has = |v: &[FaceRef]| v.iter().any(|f| f.body == body && f.name == name);
        match self.sim.tab {
            0 => {
                let s = self.study_draft.as_ref()?;
                if has(&s.fixed) {
                    Some(HELD)
                } else if s.loads.iter().any(|l| has(l.faces())) {
                    Some(LOADED)
                } else {
                    s.sliding.iter().any(|h| has(&h.faces)).then_some(SLIDES)
                }
            }
            1 => self.thermal_draft.as_ref()?.loads.iter().find(|l| has(heat_faces(l))).map(|l| match l {
                ThermalLoadDef::Convection { .. } => [0.35, 0.65, 0.95],
                ThermalLoadDef::Temperature { .. } => [0.95, 0.72, 0.25],
                ThermalLoadDef::HeatFlow { .. } => LOADED,
            }),
            _ => None,
        }
    }

    /// What the draw key needs to notice a change of study.
    pub(super) fn sim_key(&self) -> String {
        if self.ui_cfg.space == Space::Generative {
            return self.join_key();
        }
        if self.ui_cfg.space != Space::Simulation {
            return String::new();
        }
        format!("{}{:?}{:?}{}{}{:?}{:?}", self.sim.tab, self.study_draft, self.thermal_draft, self.stress_view, self.thermal_view, self.sim.hash, (self.sim_result().map(|r| r.0), self.sim.movement, self.moved_key()))
    }

    /// The places read on the body of the result on show.
    pub(super) fn sim_places(&self) -> Vec<DVec3> {
        let Some((_, body)) = self.sim_result() else { return vec![] };
        self.sim.points.iter().filter(|p| p.0 == body).map(|p| p.1).collect()
    }

    /// Adds a point to read at, or takes away the one clicked.
    fn sim_read(&mut self, hit: &Option<Hit>) {
        let Some(Hit::Face { body, point, normal, .. }) = hit else { return };
        let Some(body) = self.scene.as_ref().and_then(|s| s.bodies.get(*body)).map(|b| b.id) else { return };
        match self.sim_result() {
            None => return self.error("The result is out of date or not shown. Run the study again first."),
            Some((_, of)) if of != body => return self.error("That is another part than the one studied."),
            _ => {}
        }
        let at = |p: DVec3| self.cam.project(p, self.viewport_size);
        let here = at(*point);
        let near = self.sim.points.iter().position(|(b, p, n)| *b == body && n.dot(self.cam.eye() - *p) > 0.0 && at(*p).zip(here).is_some_and(|(a, b)| (a - b).length() < 9.0));
        match near {
            Some(i) => {
                self.sim.points.remove(i);
            }
            None => self.sim.points.push((body, *point, *normal)),
        }
    }

    /// The points read, numbered on the part with their values; those round the back are faint.
    fn sim_points(&self, painter: &egui::Painter) {
        let rows = self.readings();
        let Some((_, body)) = self.sim_result() else { return };
        for (i, ((p, text), n)) in rows.iter().zip(self.sim.points.iter().filter(|p| p.0 == body).map(|p| p.2)).enumerate() {
            let Some(q) = self.cam.project(*p, self.viewport_size) else { continue };
            let q = self.viewport_rect.min + egui::vec2(q.x as f32, q.y as f32);
            let facing = n.dot(self.cam.eye() - *p) > 0.0;
            let a = if facing { 1.0 } else { 0.35 };
            painter.circle(q, 4.0, Color32::WHITE.gamma_multiply(a), egui::Stroke::new(1.5, Color32::BLACK.gamma_multiply(a)));
            let g = painter.layout_no_wrap(format!("{}  {text}", i + 1), egui::FontId::proportional(12.5), Color32::WHITE.gamma_multiply(a));
            let r = egui::Rect::from_min_size(q + egui::vec2(10.0, -g.size().y - 6.0), g.size() + egui::vec2(10.0, 4.0));
            painter.rect_filled(r, 3.0, Color32::from_black_alpha(if facing { 190 } else { 70 }));
            painter.galley(r.min + egui::vec2(5.0, 2.0), g, Color32::WHITE);
        }
    }

    /// The result shown on the model, if one is: a number that tells results apart, and the
    /// body. Only while it still matches the study and the design.
    pub(super) fn sim_result(&self) -> Option<(u64, BodyId)> {
        if self.ui_cfg.space != Space::Simulation || self.sim.pick.is_some_and(|p| p != SimPick::Read) || self.sim_stale() {
            return None;
        }
        match self.sim.tab {
            0 if self.stress_view && self.moved.show_buckled => Some(((1 << 40) + self.sim.number[2] * 2, self.moved.shape_of.as_ref()?.0.body)),
            0 if self.stress_view => Some((self.sim.number[0] * 2 + if self.stress_result.as_ref().is_some_and(|r| r.times.is_some()) { (self.moved.moment as u64 + 1) << 24 } else { 0 }, self.sim.stress_of.as_ref()?.0.body)),
            1 if self.thermal_view => Some((self.sim.number[1] * 2 + 1, self.sim.thermal_of.as_ref()?.0.body)),
            _ => None,
        }
    }

    /// Whether the open tab has no result that matches its study and the design.
    fn sim_stale(&self) -> bool {
        let Some(now) = self.sim.hash.map(|h| h.1) else { return true };
        match self.sim.tab {
            0 if self.moved.show_buckled => self.moved.buckled.is_none() || self.moved.shape_of.as_ref().is_none_or(|(s, d)| self.study_draft.as_ref() != Some(s) || *d != now),
            0 => self.stress_result.is_none() || self.sim.stress_of.as_ref().is_none_or(|(s, d)| self.study_draft.as_ref() != Some(s) || *d != now),
            1 => self.thermal_result.is_none() || self.sim.thermal_of.as_ref().is_none_or(|(s, d)| self.thermal_draft.as_ref() != Some(s) || *d != now),
            _ => true,
        }
    }

    /// The fields of the result on show: stress and movement, or temperature.
    fn sim_fields(&self) -> Option<Arc<Vec<Field>>> {
        let (id, _) = self.sim_result()?;
        if self.sim.tab == 0 && !self.moved.show_buckled && let Some((f, _)) = self.moment_shown() {
            return Some(f);
        }
        let mut kept = self.sim.fields.borrow_mut();
        if let Some((i, f)) = &*kept
            && *i == id
        {
            return Some(f.clone());
        }
        let f = Arc::new(if self.sim.tab == 0 && self.moved.show_buckled {
            let f = self.moved.buckled.as_ref()?.field();
            vec![f.clone(), f]
        } else if self.sim.tab == 0 {
            let r = self.stress_result.as_ref()?;
            vec![r.stress.clone(), r.movement.clone()]
        } else {
            vec![Field::heat(self.thermal_result.as_ref()?)]
        });
        *kept = Some((id, f.clone()));
        Some(f)
    }

    /// The studied part painted with its result, when that is on show.
    pub(super) fn sim_paint(&self, body: BodyId, m: &construct_geom::BodyMesh, normals: &[[f32; 3]]) -> Option<Arc<Vec<Vtx>>> {
        let (id, _) = self.sim_result().filter(|r| r.1 == body)?;
        let fields = self.sim_fields()?;
        let which = usize::from(self.sim.tab == 0 && self.sim.movement);
        let id = id * 2 + which as u64;
        let mut kept = self.sim.paint.borrow_mut();
        if let Some((i, rev, v)) = &*kept
            && *i == id
            && *rev == self.scene_rev
        {
            return Some(self.paint_moved(body, id, v).unwrap_or_else(|| v.clone()));
        }
        let v = Arc::new(paint(m, normals, &fields[which]));
        *kept = Some((id, self.scene_rev, v.clone()));
        Some(self.paint_moved(body, id, &v).unwrap_or(v))
    }

    /// The colour scale of the result on show, on the left of the canvas.
    fn sim_scale(&self, painter: &egui::Painter) {
        if self.sim_result().is_none() {
            return;
        }
        let (low, high, title) = match (self.sim.tab, &self.stress_result, &self.thermal_result) {
            (0, _, _) if self.moved.show_buckled => (0.0, 1.0, "Shape, by its largest"),
            (0, Some(r), _) if self.sim.movement => (0.0, r.max_displacement, "Movement, mm"),
            (0, Some(r), _) => (0.0, r.max_von_mises, "Stress, MPa"),
            (1, _, Some(r)) => (r.min, r.max, "Temperature, °C"),
            _ => return,
        };
        self.colour_scale(painter, low, high, title);
    }

    /// A bar of the colours from `low` to `high`, with figures beside it.
    pub(super) fn colour_scale(&self, painter: &egui::Painter, low: f64, high: f64, title: &str) {
        let bar = egui::Rect::from_min_size(self.viewport_rect.left_center() + egui::vec2(18.0, -100.0), egui::vec2(16.0, 200.0));
        const N: usize = 40;
        for i in 0..N {
            let t = 1.0 - (i as f32 + 0.5) / N as f32;
            let [r, g, b] = ramp(t).map(|v| (v * 255.0) as u8);
            let y = bar.min.y + bar.height() * i as f32 / N as f32;
            painter.rect_filled(egui::Rect::from_min_size(egui::pos2(bar.min.x, y), egui::vec2(bar.width(), bar.height() / N as f32 + 0.5)), 0.0, Color32::from_rgb(r, g, b));
        }
        let font = egui::FontId::proportional(12.0);
        painter.text(bar.left_top() + egui::vec2(0.0, -8.0), egui::Align2::LEFT_BOTTOM, title, font.clone(), Color32::WHITE);
        for i in 0..5 {
            let t = i as f64 / 4.0;
            let v = low + (high - low) * t;
            let digits = if high.abs() >= 100.0 { 1 } else if high > 0.0 { (2 - high.log10().floor() as i32).clamp(3, 9) as usize } else { 3 };
            painter.text(egui::pos2(bar.max.x + 6.0, bar.max.y - bar.height() * t as f32), egui::Align2::LEFT_CENTER, format!("{v:.digits$}"), font.clone(), Color32::WHITE);
        }
    }

    /// Arrows for the stress study's loads, each with its size, on the canvas.
    pub(super) fn sim_arrows(&self, painter: &egui::Painter) {
        self.sim_scale(painter);
        self.sim_points(painter);
        if self.ui_cfg.space != Space::Simulation || self.sim.tab != 0 {
            return;
        }
        let (Some(st), Some(sc)) = (&self.study_draft, &self.scene) else { return };
        let Some(b) = sc.body(st.body).filter(|b| b.mesh.indices.len() < 3 * construct_model::MANY_TRIANGLES) else { return };
        let num = |t: &str| sc.params.eval_field(t, Dim::NONE).ok();
        let screen = |p: DVec3| self.cam.project(p, self.viewport_size).map(|q| self.viewport_rect.min + egui::vec2(q.x as f32, q.y as f32));
        let col = Color32::from_rgb(255, 92, 74);
        let arrow = |tail: egui::Pos2, tip: egui::Pos2| {
            let d = tip - tail;
            if d.length() > 4.0 {
                let (u, s) = (d.normalized(), egui::vec2(-d.y, d.x).normalized());
                painter.line_segment([tail, tip - u * 8.0], egui::Stroke::new(3.0, col));
                painter.add(egui::Shape::convex_polygon(vec![tip, tip - u * 12.0 + s * 6.0, tip - u * 12.0 - s * 6.0], col, egui::Stroke::NONE));
            }
        };
        // labels already there, which the next ones go over
        let placed = std::cell::RefCell::new(Vec::<egui::Rect>::new());
        let label = |at: egui::Pos2, t: String| {
            let words = painter.layout_no_wrap(t, egui::FontId::proportional(13.0), Color32::WHITE);
            let r = clear_of(&placed.borrow(), egui::Rect::from_min_size(at + egui::vec2(8.0, -8.0 - words.size().y), words.size()));
            placed.borrow_mut().push(r);
            painter.galley(r.min, words, Color32::WHITE);
        };
        let all = |v: &[String; 3], d: Dim| {
            let n = [0, 1, 2].map(|i| sc.params.eval_field(&v[i], d).ok());
            Some(DVec3::new(n[0]?, n[1]?, n[2]?))
        };
        for l in &st.loads {
            // loads that stand at a place of their own: the middle of the part, or where they act
            if let StudyLoad::Gravity { acceleration: f } | StudyLoad::Remote { force: f, .. } = l {
                let place = match l {
                    StudyLoad::Remote { at, .. } => all(at, Dim::LENGTH),
                    _ => match &b.kind {
                        SceneBodyKind::Solid { mass: Some(m), .. } => Some((m.bbox_min + m.bbox_max) / 2.0),
                        _ => None,
                    },
                };
                let (Some(at), Some(f)) = (place, all(f, Dim::NONE)) else { continue };
                let (Some(tail), Some(tip)) = (screen(at), screen(at + f.normalize_or_zero() * (self.cam.eye() - at).length() * 0.12)) else { continue };
                // the arm that carries a force off the part
                for face in l.faces() {
                    let Some(fi) = b.face_names.iter().position(|n| *n == face.name) else { continue };
                    if let Some(end) = face_area_centre_normal(&b.mesh, fi as u32).and_then(|c| screen(c.1)) {
                        crate::sketcher::dashes(painter, tail, end, egui::Stroke::new(1.5, col), 6.0, 4.0);
                    }
                }
                arrow(tail, tip);
                label(tail, format!("{} {}", trim(f.length()), if matches!(l, StudyLoad::Gravity { .. }) { "m/s²" } else { "N" }));
                continue;
            }
            let (faces, text) = match l {
                StudyLoad::Force { faces, force } => {
                    let v: Vec<f64> = force.iter().filter_map(|t| num(t)).collect();
                    (faces, (v.len() == 3).then(|| format!("{} N", trim(DVec3::new(v[0], v[1], v[2]).length()))))
                }
                StudyLoad::Pressure { faces, pressure } => (faces, num(pressure).map(|p| format!("{} MPa", trim(p)))),
                StudyLoad::Square { faces, amount, pressure, .. } => (faces, num(amount).map(|p| format!("{} {}", trim(p.abs()), if *pressure { "MPa" } else { "N" }))),
                _ => continue,
            };
            let ways = match l {
                StudyLoad::Square { turn, .. } => {
                    let by = [0, 1, 2].map(|i| sc.params.eval_field(&turn[i], Dim::ANGLE).unwrap_or(0.0));
                    faces.iter().map(|f| construct_io::square_to(b, std::slice::from_ref(f), by).ok().map(|s| s[0].out)).collect()
                }
                _ => vec![],
            };
            for (k, f) in faces.iter().enumerate() {
                let Some(fi) = b.face_names.iter().position(|n| *n == f.name) else { continue };
                let Some((_, at, n)) = face_area_centre_normal(&b.mesh, fi as u32) else { continue };
                let dir = match l {
                    StudyLoad::Force { force, .. } => DVec3::from_array([0, 1, 2].map(|i| num(&force[i]).unwrap_or(0.0))).normalize_or_zero(),
                    StudyLoad::Pressure { pressure, .. } => -n * num(pressure).unwrap_or(1.0).signum(),
                    StudyLoad::Square { amount, .. } => match ways[k] {
                        Some(out) => -out * num(amount).unwrap_or(1.0).signum(),
                        None => continue,
                    },
                    _ => continue,
                };
                let Some(a) = screen(at) else { continue };
                // a fixed length on screen, along the direction as seen
                let span = (self.cam.eye() - at).length() * 0.12;
                let Some(far) = screen(at + dir * span) else { continue };
                // pushing: the tip touches the face; pulling: the tail does
                let (tail, tip) = if dir.dot(n) < 0.0 { (a - (far - a), a) } else { (a, far) };
                arrow(tail, tip);
                if k == 0
                    && let Some(t) = &text
                {
                    label(tail, t.clone());
                }
            }
        }
    }
}

/// A number without needless digits.
/// A value to four figures, however small.
pub(super) fn neat(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return format!("{v}");
    }
    format!("{v:.*}", (3 - v.abs().log10().floor() as i32).clamp(0, 12) as usize)
}

/// The elements of an answer in a few words.
fn made_with(r: &construct_fea::Answer) -> String {
    match r.kind {
        construct_fea::Kind::Cubes => format!("{} cubes of {:.3} mm", grouped(r.elements), r.cell),
        construct_fea::Kind::Surface => format!("{} elements on the surface, {:.3} mm{}", grouped(r.elements), r.cell, if r.finer { ", smaller where needed" } else { "" }),
    }
}

const NOT_SETTLED: &str = "The solver did not settle, so these numbers cannot be trusted";

/// The stress result in a sentence, and its colour.
fn stress_verdict(r: &construct_fea::Answer) -> (Color32, &'static str) {
    if !r.converged {
        (BAD, NOT_SETTLED)
    } else if r.path.as_ref().is_some_and(|p| p.gave_way) {
        (BAD, "It gives way before the whole load is on")
    } else if r.path.as_ref().and_then(|p| p.plastic).is_some_and(|p| p > 0.0) {
        (NEED, "It carries the load, but yields and stays bent")
    } else if r.safety_factor >= 1.0 && r.doubt.is_some() {
        (NEED, "It seems to hold, but the highest stress can be far off")
    } else if r.safety_factor >= 2.0 {
        (DONE, "It holds, with room to spare")
    } else if r.safety_factor >= 1.0 {
        (NEED, "It holds, but close to its limit")
    } else {
        (BAD, "It fails: the stress is over the material's strength")
    }
}

pub(super) fn trim(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

/// The design computed afresh, for a solver on its own thread.
pub(super) fn fresh_scene(doc: &Document) -> Scene {
    let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e.recompute(doc)
}

fn heat_faces(l: &ThermalLoadDef) -> &Vec<FaceRef> {
    match l {
        ThermalLoadDef::Temperature { faces, .. } | ThermalLoadDef::HeatFlow { faces, .. } | ThermalLoadDef::Convection { faces, .. } => faces,
    }
}

fn heat_faces_mut(l: &mut ThermalLoadDef) -> &mut Vec<FaceRef> {
    match l {
        ThermalLoadDef::Temperature { faces, .. } | ThermalLoadDef::HeatFlow { faces, .. } | ThermalLoadDef::Convection { faces, .. } => faces,
    }
}

/// A load square to its faces: one amount, and what it is turned by about each axis.
fn square_ui(ui: &mut egui::Ui, i: usize, amount: &mut String, pressure: bool, turn: &mut [String; 3], num: &dyn Fn(&str, Dim) -> Option<f64>) {
    let v = num(amount, Dim::NONE);
    ui.horizontal_wrapped(|ui| {
        let r = amount_field(ui, amount, 60.0).on_hover_text("plus pushes into the face, minus pulls on it");
        mark(ui, &format!("sim-amount{i}"), &r);
        ui.label(if pressure { "MPa," } else { "N," });
        ui.label(if v.is_some_and(|v| v < 0.0) { "pulling on the face" } else { "pushing into the face" });
    });
    three_fields(ui, "turned about", turn, "°", Some(&format!("sim-turn{i}")));
    if let Some(v) = v.filter(|_| !pressure) {
        ui.label(RichText::new(format!("about the weight of {:.1} kg", v.abs() / 9.80665)).weak().small());
    }
}

/// How strong a force is and which way it points: along an axis, or its three components.
fn force_ui(ui: &mut egui::Ui, force: &mut [String; 3], unit: &str, num: &dyn Fn(&str, Dim) -> Option<f64>) {
    const WAYS: [(&str, usize, bool); 6] = [("Down (−Z)", 2, true), ("Up (+Z)", 2, false), ("Right (+X)", 0, false), ("Left (−X)", 0, true), ("Back (+Y)", 1, false), ("Front (−Y)", 1, true)];
    let id = ui.scope_id().with("components");
    let mut custom = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let along = axis_force(force).filter(|_| !custom);
    let shown = along.as_ref().and_then(|(a, n, _)| WAYS.iter().find(|w| w.1 == *a && w.2 == *n)).map_or("Any direction", |w| w.0);
    ui.horizontal_wrapped(|ui| {
        let mut amount = along.as_ref().map(|a| a.2.clone());
        if let Some((axis, neg, _)) = &along
            && let Some(t) = &mut amount
        {
            if amount_field(ui, t, 60.0).changed() {
                set_axis_force(force, *axis, *neg, t);
            }
            ui.label(unit);
        }
        egui::ComboBox::from_id_salt("way").selected_text(shown).show_ui(ui, |ui| {
            for (l, axis, neg) in WAYS {
                if ui.selectable_label(shown == l, l).clicked() {
                    custom = false;
                    set_axis_force(force, axis, neg, amount.as_deref().unwrap_or("100"));
                }
            }
            if ui.selectable_label(along.is_none(), "Any direction").clicked() {
                custom = true;
            }
        });
    });
    if along.is_none() {
        three_fields(ui, "", force, unit, None);
    }
    ui.data_mut(|d| d.insert_temp(id, custom));
    let v: Vec<f64> = force.iter().filter_map(|t| num(t, Dim::NONE)).collect();
    if unit == "N" && v.len() == 3 {
        ui.label(RichText::new(format!("about the weight of {:.1} kg", DVec3::new(v[0], v[1], v[2]).length() / 9.80665)).weak().small());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(t: &str, _: Dim) -> Option<f64> {
        t.trim().trim_end_matches("mm").trim().parse().ok()
    }
    fn face(n: &str) -> FaceRef {
        FaceRef { body: BodyId(FeatureId(1), 0), name: n.into(), hint: None }
    }
    fn study() -> StressStudy {
        StressStudy { name: "s".into(), body: BodyId(FeatureId(1), 0), cell: "2 mm".into(), material: String::new(), fixed: vec![], sliding: vec![], loads: vec![], delta_t: String::new(), thermal: None, elements: Default::default(), beyond: Default::default(), event: None }
    }

    #[test]
    fn a_force_said_the_other_way_is_the_same_force() {
        let s = |v: [&str; 3]| v.map(String::from);
        let x = Some(DVec3::X);
        assert_eq!(by_axes(x, "100", &num), s(["-100", "0", "0"]));
        assert_eq!(by_axes(x, "-100", &num), s(["100", "0", "0"]));
        assert_eq!(by_axes(Some(-DVec3::Y), "a + b", &num), s(["0", "a + b", "0"]));
        assert_eq!(by_axes(x, "a + b", &num), s(["-(a + b)", "0", "0"]));
        assert_eq!(by_axes(Some(DVec3::new(0.6, 0.0, 0.8)), "50", &num), s(["-30", "0", "-40"]));
        assert_eq!(by_axes(None, "100", &num), s(["0", "0", "-100"]));
        for (out, amount) in [(x, "100"), (x, "-100"), (x, "a + b"), (Some(-DVec3::Z), "7"), (Some(DVec3::new(0.6, 0.0, 0.8)), "50"), (Some(DVec3::new(0.6, 0.0, 0.8)), "-50")] {
            assert_eq!(square_amount(out, &by_axes(out, amount, &num), &num), amount);
        }
        assert_eq!(square_amount(x, &s(["0", "3", "4"]), &num), "5");
    }

    #[test]
    fn runs_are_compared_only_when_nothing_but_the_detail_differs() {
        let (a, mut b) = (study(), study());
        b.cell = "1 mm".into();
        assert!(same_but_detail(&a, &b));
        b.material = "Brass".into();
        assert!(!same_but_detail(&a, &b));
        assert!(settled((10.4, 10.0), (1.0, 1.01)).0);
        let (ok, t) = settled((12.0, 10.0), (1.0, 1.0));
        assert!(!ok && t.contains("+20.0%") && t.contains("inner corner"));
        assert!(!settled((10.0, 10.0), (1.2, 1.0)).0);
        assert_eq!([neat(0.0), neat(1.08912), neat(229.546), neat(0.00012345)], ["0", "1.089", "229.5", "0.0001234"]);
    }

    #[test]
    fn a_stress_study_says_what_it_still_needs() {
        let steps = |s: &StressStudy| stress_missing(s, true, &num).iter().map(|m| m.0).collect::<Vec<_>>();
        let mut s = study();
        assert_eq!(stress_missing(&s, false, &num).iter().map(|m| m.0).collect::<Vec<_>>(), [1, 3, 4]);
        assert_eq!(steps(&s), [3, 4]);
        s.fixed.push(face("a"));
        assert_eq!(steps(&s), [4]);
        // heating alone is enough of a load
        s.delta_t = "50".into();
        assert!(steps(&s).is_empty());
        s.delta_t = "warm".into();
        assert!(!steps(&s).is_empty());
        s.delta_t.clear();
        // a load needs faces and an amount that is not 0
        s.loads.push(StudyLoad::Force { faces: vec![], force: ["0".into(), "0".into(), "-100".into()] });
        assert_eq!(steps(&s), [4]);
        s.loads[0] = StudyLoad::Force { faces: vec![face("b")], force: ["0".into(), "0".into(), "-100".into()] };
        assert!(steps(&s).is_empty());
        s.loads[0] = StudyLoad::Force { faces: vec![face("b")], force: ["0".into(), "0".into(), "0".into()] };
        assert_eq!(steps(&s), [4]);
        s.loads[0] = StudyLoad::Pressure { faces: vec![face("b")], pressure: "lots".into() };
        assert_eq!(steps(&s), [4]);
        s.loads[0] = StudyLoad::Pressure { faces: vec![face("b")], pressure: "0.2".into() };
        s.cell = "0 mm".into();
        assert_eq!(steps(&s), [5]);
        s.cell = "2 mm".into();
        // a sliding support will do instead of a fixed face, once it has faces and a direction
        s.fixed.clear();
        s.sliding.push(construct_model::SlidingFaces { faces: vec![], hold: [false; 3] });
        assert_eq!(steps(&s), [3, 3]);
        s.sliding[0] = construct_model::SlidingFaces { faces: vec![face("a")], hold: [false, true, false] };
        assert!(steps(&s).is_empty());
        // weight needs no faces; a force at a distance needs faces and a place
        s.loads[0] = StudyLoad::Gravity { acceleration: ["0".into(), "0".into(), "-9.81".into()] };
        assert!(steps(&s).is_empty());
        let remote = |faces, x: &str| StudyLoad::Remote { faces, force: ["0".into(), "5".into(), "0".into()], at: [x.into(), "0 mm".into(), "0 mm".into()] };
        s.loads[0] = remote(vec![], "9 mm");
        assert_eq!(steps(&s), [4]);
        s.loads[0] = remote(vec![face("b")], "far");
        assert_eq!(steps(&s), [4]);
        s.loads[0] = remote(vec![face("b")], "9 mm");
        assert!(steps(&s).is_empty());
    }

    #[test]
    fn a_thermal_study_needs_something_that_sets_the_temperature() {
        let mut s = ThermalStudyDef { name: "t".into(), body: BodyId(FeatureId(1), 0), cell: "2 mm".into(), material: String::new(), loads: vec![] };
        let steps = |s: &ThermalStudyDef| thermal_missing(s, true, &num).iter().map(|m| m.0).collect::<Vec<_>>();
        assert_eq!(steps(&s), [3]);
        // heat alone has no settled temperature
        s.loads.push(ThermalLoadDef::HeatFlow { faces: vec![face("a")], watts: "5".into() });
        assert_eq!(steps(&s), [3]);
        s.loads.push(ThermalLoadDef::Convection { faces: vec![face("b")], coefficient: "0".into(), ambient: "20".into() });
        assert_eq!(steps(&s), [3]);
        s.loads[1] = ThermalLoadDef::Temperature { faces: vec![face("b")], celsius: "20".into() };
        assert!(steps(&s).is_empty());
        s.loads[0] = ThermalLoadDef::HeatFlow { faces: vec![], watts: "5".into() };
        assert_eq!(steps(&s), [4]);
    }

    /// The painted part covers the same surface, in pieces no larger than the cells ask for,
    /// and reads a field that rises evenly along x back exactly, also just off the cells.
    #[test]
    fn a_result_is_painted_over_the_part() {
        let mut values = std::collections::HashMap::new();
        for i in 0..=10i64 {
            for j in 0..=5i64 {
                for k in 0..=1i64 {
                    values.insert([i, j, k], i as f64);
                }
            }
        }
        let f = Field { origin: DVec3::ZERO, cell: 1.0, values, low: 0.0, high: 10.0, on: None };
        for x in [0.0, 0.25, 3.5, 9.99, 10.0] {
            assert!((f.at(DVec3::new(x, 2.3, 0.4)).unwrap() - x).abs() < 1e-9);
        }
        assert_eq!(f.at(DVec3::new(10.0, 5.0, 2.2)), Some(10.0));
        assert_eq!(f.at(DVec3::new(50.0, 0.0, 0.0)), None);
        let m = construct_geom::BodyMesh { positions: vec![[0.0, 0.0, 1.0], [10.0, 0.0, 1.0], [10.0, 5.0, 1.0], [0.0, 5.0, 1.0]], indices: vec![0, 1, 2, 0, 2, 3], ..Default::default() };
        let v = paint(&m, &[[0.0, 0.0, 1.0]; 6], &f);
        let area = |t: &[Vtx]| {
            let p = [0, 1, 2].map(|i| glam::Vec3::from(t[i].pos));
            (p[1] - p[0]).cross(p[2] - p[0]).z / 2.0
        };
        assert!((v.chunks(3).map(area).sum::<f32>() - 50.0).abs() < 1e-3);
        for t in v.chunks(3) {
            assert!(area(t) > 0.0);
            assert!((0..3).all(|i| (glam::Vec3::from(t[i].pos) - glam::Vec3::from(t[(i + 1) % 3].pos)).length() <= 1.5001));
            assert!(t.iter().all(|c| c.col == ramp(c.pos[0] / 10.0) || (0..3).all(|k| (c.col[k] - ramp(c.pos[0] / 10.0)[k]).abs() < 1e-4)));
        }
    }

    #[test]
    fn forces_along_an_axis_survive_the_round_trip() {
        for (axis, neg, amount) in [(2, true, "100"), (0, false, "12.5"), (1, true, ""), (1, false, ""), (2, true, "load * 2"), (0, true, "-5")] {
            let mut f = [String::new(), String::new(), String::new()];
            set_axis_force(&mut f, axis, neg, amount);
            assert_eq!(axis_force(&f), Some((axis, neg, amount.to_string())), "{f:?}");
        }
        assert_eq!(axis_force(&["1".into(), "0".into(), "-3".into()]), None);
        // "-a + b" is not "-(a + b)"
        assert_eq!(axis_force(&["0".into(), "0".into(), "-a + b".into()]), None);
    }

    #[test]
    fn labels_go_over_each_other_and_not_on() {
        let at = |x: f32, y: f32| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(60.0, 16.0));
        let mut placed = vec![];
        for r in [at(100.0, 100.0), at(110.0, 100.0), at(100.0, 92.0), at(300.0, 100.0)] {
            let r = clear_of(&placed, r);
            placed.push(r);
        }
        assert!((0..4).all(|i| (0..i).all(|k| !placed[k].shrink(0.6).intersects(placed[i]))), "{placed:?}");
        // where nothing is, it stays; the others go no further than needed
        assert_eq!([0, 1, 2, 3].map(|i| placed[i].min.y), [100.0, 84.0, 68.0, 100.0]);
    }

    #[test]
    fn a_field_is_as_wide_as_what_is_in_it() {
        // a short one keeps its size, a longer one has room for all of it, the longest stays in the panel
        assert_eq!(amount_width(20.0, 60.0), 60.0);
        assert!([49.0, 100.0, 200.0].iter().all(|w| amount_width(*w, 60.0) > *w));
        assert_eq!(amount_width(900.0, 60.0), 230.0);
    }

    #[test]
    fn cell_sizes_fit_the_part() {
        let cells = |c: &str, s: DVec3| {
            let h = num(c, Dim::LENGTH).unwrap();
            (s / h).to_array().iter().map(|n| n.round().max(1.0)).product::<f64>()
        };
        let block = DVec3::new(40.0, 30.0, 20.0);
        for (_, n) in DETAIL {
            let got = cells(&cell_for(24000.0, block, n), block);
            assert!((got / n - 1.0).abs() < 0.25, "{n}: {got}");
        }
        // a thin frame in a huge box stays under the solver's four million
        let big = DVec3::new(2000.0, 2000.0, 2000.0);
        assert!(cells(&cell_for(1000.0, big, DETAIL[2].1), big) < 4.0e6);
        assert_eq!(cell_for(0.0, DVec3::ZERO, 1000.0), "2 mm");
    }
}
