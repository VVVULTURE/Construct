//! The Simulation panel: one question at a time, each study a short list of numbered steps that
//! say what is required, what is optional and what is still missing. Faces can be picked before
//! or after the step that uses them.
use super::*;
use construct_params::Dim;

const DONE: Color32 = Color32::from_rgb(120, 220, 120);
const NEED: Color32 = Color32::from_rgb(255, 190, 80);
const BAD: Color32 = Color32::from_rgb(255, 110, 90);
const HELD: [f32; 3] = [0.25, 0.78, 0.45];
const LOADED: [f32; 3] = [0.93, 0.33, 0.27];

/// What the clicks on the model's faces go to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum SimPick {
    /// Stress: the faces held still.
    Held,
    /// Stress: the faces of one load.
    Load(usize),
    /// Thermal: the faces of one condition.
    Heat(usize),
}

#[derive(Default)]
pub(super) struct SimUi {
    /// 0 stress, 1 thermal, 2 interference.
    pub tab: u8,
    pub pick: Option<SimPick>,
    /// Why the last run failed.
    error: Option<String>,
    /// What the shown results were solved for.
    stress_of: Option<(StressStudy, u64)>,
    thermal_of: Option<(ThermalStudyDef, u64)>,
    /// The design's hash at a scene revision.
    hash: Option<(u64, u64)>,
    /// Set to end the solver that is running.
    stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Scroll the panel to the answer that just arrived.
    show_answer: bool,
    /// The painted part, with the result and scene revision it was made for.
    paint: std::cell::RefCell<Option<(usize, u64, Arc<Vec<Vtx>>)>>,
}

/// Values at the corners of a solver's cells, to read anywhere on the part.
struct Field {
    origin: DVec3,
    cell: f64,
    values: std::collections::HashMap<[i64; 3], f64>,
    low: f64,
    high: f64,
}

impl Field {
    /// Each corner takes the mean stress of the cells round it.
    fn stress(r: &construct_fea::Results) -> Field {
        let mut sums: std::collections::HashMap<[i64; 3], (f64, f64)> = Default::default();
        for (e, v) in r.elements.iter().zip(&r.von_mises) {
            for d in 0..8usize {
                let k = [e[0] + (d & 1), e[1] + ((d >> 1) & 1), e[2] + ((d >> 2) & 1)].map(|x| x as i64);
                let s = sums.entry(k).or_default();
                *s = (s.0 + v, s.1 + 1.0);
            }
        }
        Field { origin: r.origin, cell: r.cell, values: sums.into_iter().map(|(k, (s, n))| (k, s / n)).collect(), low: 0.0, high: r.max_von_mises }
    }

    fn heat(r: &construct_fea::ThermalResults) -> Field {
        Field { origin: r.origin, cell: r.cell, values: r.nodes.iter().zip(&r.temperature).map(|(n, t)| (n.map(|x| x as i64), *t)).collect(), low: r.min, high: r.max }
    }

    /// The value at a point: blended from the corners round it that belong to the part, else
    /// the nearest corner's (the surface of a curved part is not quite on the cells).
    fn at(&self, p: DVec3) -> Option<f64> {
        let q = (p - self.origin) / self.cell;
        let b = q.floor();
        let f = q - b;
        let base = b.to_array().map(|x| x as i64);
        let (mut sum, mut weight) = (0.0, 0.0);
        for d in 0..8i64 {
            let c = [d & 1, (d >> 1) & 1, (d >> 2) & 1];
            if let Some(v) = self.values.get(&[base[0] + c[0], base[1] + c[1], base[2] + c[2]]) {
                let w: f64 = (0..3).map(|i| if c[i] == 1 { f[i] } else { 1.0 - f[i] }).product();
                sum += v * w;
                weight += w;
            }
        }
        if weight > 1e-6 {
            return Some(sum / weight);
        }
        let mut best: Option<(f64, f64)> = None;
        for i in -2..=3 {
            for j in -2..=3 {
                for k in -2..=3 {
                    let c = [base[0] + i, base[1] + j, base[2] + k];
                    if let Some(v) = self.values.get(&c) {
                        let far = (DVec3::from_array(c.map(|x| x as f64)) - q).length_squared();
                        if best.is_none_or(|x| far < x.0) {
                            best = Some((far, *v));
                        }
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    fn colour(&self, p: DVec3) -> [f32; 3] {
        match self.at(p) {
            Some(v) if self.high > self.low => ramp(((v - self.low) / (self.high - self.low)) as f32),
            Some(_) => ramp(0.0),
            None => [0.5, 0.5, 0.5],
        }
    }
}

/// Blue, cyan, green, yellow, red for 0 to 1.
fn ramp(t: f32) -> [f32; 3] {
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
                out.push(Vtx { pos: p.as_vec3().to_array(), nrm: n.as_vec3().to_array(), col: field.colour(p), fin: crate::gpu::NO_FINISH });
            }
        }
    }
    out
}

/// A step's state, shown beside its title.
enum Step {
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

/// What a stress study still needs, in step order. `num` evaluates an expression.
fn stress_missing(st: &StressStudy, part: bool, num: &dyn Fn(&str, Dim) -> Option<f64>) -> Vec<Missing> {
    let mut v = Vec::new();
    if !part {
        v.push((1, "choose the part"));
    }
    if st.fixed.is_empty() {
        v.push((3, "pick the faces held still"));
    }
    let temperature = st.thermal.is_some() || num(&st.delta_t, Dim::NONE).is_some_and(|t| t != 0.0);
    if st.loads.is_empty() && !temperature {
        v.push((4, "add a force or a pressure"));
    }
    for l in &st.loads {
        let (faces, amounts) = match l {
            StudyLoad::Force { faces, force } => (faces, &force[..]),
            StudyLoad::Pressure { faces, pressure } => (faces, std::slice::from_ref(pressure)),
        };
        if faces.is_empty() {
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
fn step(ui: &mut egui::Ui, n: u8, title: &str, state: Step, body: impl FnOnce(&mut egui::Ui)) {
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
        body(ui);
    });
}

/// Names a panel button for scripted input (`handle:KEY`).
fn mark(ui: &egui::Ui, key: &str, r: &egui::Response) {
    ui.data_mut(|d| d.get_temp_mut_or_default::<std::collections::BTreeMap<String, egui::Rect>>(egui::Id::unique("sim-marks")).insert(key.into(), r.rect));
}

/// The run button, and beside it what is still missing. True when pressed. While it solves, a
/// Stop button sets `stop`.
fn run_button(ui: &mut egui::Ui, missing: &[Missing], running: bool, label: &str, stop: Option<&Arc<std::sync::atomic::AtomicBool>>) -> bool {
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
            ui.label("Solving…");
            if let Some(s) = stop {
                let r = ui.button("Stop");
                mark(ui, "sim-stop", &r);
                if r.clicked() {
                    s.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
        });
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
                SimPick::Load(i) => format!("sim-load{i}"),
                SimPick::Heat(i) => format!("sim-heat{i}"),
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

fn material_combo(ui: &mut egui::Ui, id: &str, material: &mut String, own: &str) {
    egui::ComboBox::from_id_salt(id).width(ui.available_width() - 8.0).selected_text(if material.is_empty() { own.to_string() } else { material.clone() }).show_ui(ui, |ui| {
        ui.selectable_value(material, String::new(), own);
        for m in construct_model::material::LIBRARY {
            ui.selectable_value(material, m.name.to_string(), m.name);
        }
    });
}

/// How fine the calculation is: a preset sized to the part, or a cell size typed in.
fn detail_ui(ui: &mut egui::Ui, id: &str, cell: &mut String, part: Option<(f64, DVec3)>) {
    let sizes: Vec<String> = part.map(|(v, s)| DETAIL.iter().map(|(_, n)| cell_for(v, s, *n)).collect()).unwrap_or_default();
    let now = sizes.iter().position(|s| s == cell);
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(id).selected_text(now.map_or("Custom", |i| DETAIL[i].0)).show_ui(ui, |ui| {
            for (i, s) in sizes.iter().enumerate() {
                if ui.selectable_label(now == Some(i), format!("{}: {s} cells", DETAIL[i].0)).clicked() {
                    *cell = s.clone();
                }
            }
        });
        ui.label("cell size");
        ui.add(egui::TextEdit::singleline(cell).desired_width(60.0));
    });
}

impl App {
    /// The volume and box of a solid body, when it is in the model.
    fn part_size(&self, body: BodyId) -> Option<(f64, DVec3)> {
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
    fn design_hash(&mut self) -> u64 {
        if let Some((rev, h)) = self.sim.hash
            && rev == self.scene_rev
        {
            return h;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{:?}{:?}{:?}{:?}", self.doc.active(), self.doc.params, self.doc.body_materials, self.doc.units).hash(&mut h);
        let h = h.finish();
        self.sim.hash = Some((self.scene_rev, h));
        h
    }

    pub(super) fn reset_sim(&mut self) {
        self.sim = SimUi { tab: self.sim.tab, ..Default::default() };
        self.study_draft = None;
        self.thermal_draft = None;
        self.stress_result = None;
        self.thermal_result = None;
        self.stress_rx = None;
        self.thermal_rx = None;
        self.buckle_rx = None;
        self.buckle_factors.clear();
        self.interference = None;
        self.interference_rx = None;
    }

    pub(super) fn simulation_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Simulation");
        ui.horizontal_wrapped(|ui| {
            for (i, (l, tip)) in [("Strength", "Will it hold? Stress: forces on a part, how much it bends and how close it is to breaking"), ("Heat", "How hot does it get? Thermal: the steady temperatures in a part"), ("Collisions", "Do parts collide? Interference: overlaps and gaps between bodies")].iter().enumerate() {
                if ui.add(egui::Button::selectable(self.sim.tab == i as u8, *l).min_size(egui::vec2(0.0, 28.0))).on_hover_text(*tip).clicked() {
                    self.sim.tab = i as u8;
                    self.sim.pick = None;
                    self.sim.error = None;
                }
            }
        });
        match self.sim.tab {
            0 => self.stress_panel(ui),
            1 => self.thermal_panel(ui),
            _ => self.interference_panel(ui),
        }
        // where its buttons are, for scripted input
        if self.shot.is_some()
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
    fn own_material(&self, body: BodyId) -> String {
        match self.doc.body_materials.get(&body) {
            Some(m) => format!("{m} (the part's own)"),
            None => "Steel (none set on the part)".into(),
        }
    }

    fn stress_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Will it hold? How much a part bends under forces, and how close it is to failing.").weak());
        if self.study_draft.is_none() {
            self.study_draft = self.doc.studies.first().cloned().or_else(|| {
                let body = self.part_to_study()?;
                let (v, s) = self.part_size(body)?;
                Some(StressStudy { name: "Study 1".into(), body, cell: cell_for(v, s, DETAIL[1].1), material: String::new(), fixed: vec![], loads: vec![], delta_t: String::new(), thermal: None })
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
            st = StressStudy { name: st.name.clone(), body: b, cell: cell_for(v, s, DETAIL[1].1), material: String::new(), fixed: vec![], loads: vec![], delta_t: String::new(), thermal: None };
            pick = None;
        }
        let own = self.own_material(st.body);
        step(ui, 2, "Material", Step::Done, |ui| material_combo(ui, "stress-mat", &mut st.material, &own));
        step(ui, 3, "Where is it held?", step_state(&missing, 3), |ui| {
            ui.label(RichText::new("Faces that cannot move: bolted, glued or clamped.").weak().small());
            used |= faces_button(ui, &mut st.fixed, SimPick::Held, &mut pick, &selected);
        });
        step(ui, 4, "What pushes on it?", step_state(&missing, 4), |ui| {
            let mut remove = None;
            for (i, l) in st.loads.iter_mut().enumerate() {
                ui.push_id(("load", i), |ui| {
                    ui.horizontal(|ui| {
                        ui.strong(if matches!(l, StudyLoad::Force { .. }) { "Force" } else { "Pressure" });
                        if ui.small_button("Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                    match l {
                        StudyLoad::Force { faces, force } => {
                            force_ui(ui, force, &num);
                            used |= faces_button(ui, faces, SimPick::Load(i), &mut pick, &selected);
                        }
                        StudyLoad::Pressure { faces, pressure } => {
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(pressure).desired_width(60.0));
                                ui.label("MPa, pushing into the face");
                            });
                            used |= faces_button(ui, faces, SimPick::Load(i), &mut pick, &selected);
                        }
                    }
                    ui.separator();
                });
            }
            if let Some(i) = remove {
                st.loads.remove(i);
                pick = None;
            }
            ui.horizontal(|ui| {
                let mut add = None;
                let r = ui.button("+ Force").on_hover_text("a push or pull in newtons, shared by the faces");
                mark(ui, "sim-force", &r);
                if r.clicked() {
                    add = Some(StudyLoad::Force { faces: selected.clone(), force: ["0".into(), "0".into(), "-100".into()] });
                }
                let r = ui.button("+ Pressure").on_hover_text("a push on every bit of the face, such as air or water");
                mark(ui, "sim-pressure", &r);
                if r.clicked() {
                    add = Some(StudyLoad::Pressure { faces: selected.clone(), pressure: "0.1".into() });
                }
                if let Some(l) = add {
                    st.loads.push(l);
                    used |= !selected.is_empty();
                    pick = selected.is_empty().then(|| SimPick::Load(st.loads.len() - 1));
                }
            });
        });
        step(ui, 5, "Detail", step_state(&missing, 5), |ui| detail_ui(ui, "stress-detail", &mut st.cell, part));
        egui::CollapsingHeader::new("More (optional): temperature").id_salt("stress-more").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Heated evenly by");
                ui.add(egui::TextEdit::singleline(&mut st.delta_t).desired_width(50.0));
                ui.label("°C");
            });
            if let Some(ts) = self.doc.thermal_studies.first().filter(|t| t.body == st.body) {
                let mut on = st.thermal.is_some();
                if ui.checkbox(&mut on, format!("Use the temperatures of \"{}\"", ts.name)).on_hover_text("needs the same cell size in both studies").changed() {
                    st.thermal = on.then(|| (ts.name.clone(), "20".into()));
                    st.cell = ts.cell.clone();
                }
                if let Some((_, reference)) = &mut st.thermal {
                    ui.horizontal(|ui| {
                        ui.label("stress-free at");
                        ui.add(egui::TextEdit::singleline(reference).desired_width(50.0));
                        ui.label("°C");
                    });
                }
            }
        });

        let missing = stress_missing(&st, self.part_size(st.body).is_some(), &num);
        let (mut run, mut buckle, mut over) = (false, false, false);
        let running = self.stress_rx.is_some() || self.buckle_rx.is_some();
        run |= run_button(ui, &missing, running, "Run stress study", self.sim.stop.as_ref());
        ui.horizontal(|ui| {
            let loads = !st.loads.is_empty() && missing.is_empty() && !running;
            let r = ui.add_enabled(loads, egui::Button::new("Check buckling")).on_hover_text("for long, thin parts: how many times these loads it takes before it folds sideways. Can take minutes; a coarser detail is quicker");
            mark(ui, "sim-buckle", &r);
            buckle = r.clicked();
            over = ui.button("Start over").on_hover_text("clears this study").clicked();
        });
        if run || buckle {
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
            if run {
                let h = self.design_hash();
                self.sim.stress_of = Some((st.clone(), h));
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let sc = fresh_scene(&doc);
                    let _ = tx.send(construct_fea::with_stop(stop, || construct_io::stress(&sc, &doc, &study)));
                });
                self.stress_rx = Some(rx);
            } else {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let sc = fresh_scene(&doc);
                    let _ = tx.send(construct_fea::with_stop(stop, || construct_io::buckling(&sc, &doc, &study, 1).map(|b| b.factors)));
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
            self.sim.pick = None;
            self.sim.error = None;
            self.sel.clear();
        }
        if let Some(Ok(r)) = self.stress_rx.as_ref().map(|rx| rx.try_recv()) {
            self.stress_rx = None;
            match r {
                Ok(r) => {
                    self.stress_result = Some(Arc::new(r));
                    self.stress_view = true;
                    self.sim.show_answer = true;
                }
                Err(e) => self.sim_failed(e),
            }
        }
        if let Some(Ok(r)) = self.buckle_rx.as_ref().map(|rx| rx.try_recv()) {
            self.buckle_rx = None;
            match r {
                Ok(f) => {
                    self.buckle_factors = f;
                    self.sim.show_answer = true;
                }
                Err(e) => self.sim_failed(e),
            }
        }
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
            println!("sim stress: {} cells, max {:.4} MPa, moves {:.6} mm, safety {:.3}", r.elements.len(), r.max_von_mises, r.max_displacement, r.safety_factor);
        }
        if let Some(r) = &self.thermal_result {
            println!("sim heat: {:.3} to {:.3} C", r.min, r.max);
        }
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
            let (col, text) = if f >= 3.0 {
                (DONE, format!("Buckles at {f:.1} times these loads"))
            } else if f >= 1.0 {
                (NEED, format!("Buckles at only {f:.2} times these loads"))
            } else {
                (BAD, format!("Buckles: these loads are over the limit ({f:.2} times)"))
            };
            ui.colored_label(col, RichText::new(text).strong());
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
        let sf = r.safety_factor;
        let (col, text) = if sf >= 2.0 {
            (DONE, "It holds, with room to spare")
        } else if sf >= 1.0 {
            (NEED, "It holds, but close to its limit")
        } else {
            (BAD, "It fails: the stress is over the material's strength")
        };
        if r.converged {
            ui.colored_label(col, RichText::new(text).strong().size(15.0));
        }
        egui::Grid::new("stress-numbers").num_columns(2).show(ui, |ui| {
            for (a, b) in [
                ("Safety factor", format!("{sf:.2}  (strength ÷ highest stress)")),
                ("Highest stress", format!("{:.3} MPa (von Mises)", r.max_von_mises)),
                ("Moves at most", format!("{:.4} mm", r.max_displacement)),
                ("Cells", format!("{} of {:.3} mm", grouped(r.elements.len()), r.cell)),
            ] {
                ui.label(a);
                ui.label(b);
                ui.end_row();
            }
        });
        ui.checkbox(&mut self.stress_view, "Show the stress on the model");
        ui.label(RichText::new(format!("Blue is 0, red is {:.3} MPa. An estimate for small bending; run it with a finer detail too, and trust it once the numbers stop changing.", r.max_von_mises)).weak().small());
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
        step(ui, 2, "Material", Step::Done, |ui| material_combo(ui, "thermal-mat", &mut st.material, &own));
        let mut remove = None;
        let mut add = None;
        let mut rows = |ui: &mut egui::Ui, heat: bool, loads: &mut [ThermalLoadDef], pick: &mut Option<SimPick>| {
            for (i, l) in loads.iter_mut().enumerate().filter(|(_, l)| matches!(l, ThermalLoadDef::HeatFlow { .. }) == heat) {
                ui.push_id(("heat", i), |ui| {
                    let faces = match l {
                        ThermalLoadDef::Temperature { faces, celsius } => {
                            ui.horizontal(|ui| {
                                ui.strong("Kept at");
                                ui.add(egui::TextEdit::singleline(celsius).desired_width(50.0));
                                ui.label("°C");
                                if ui.small_button("Remove").clicked() {
                                    remove = Some(i);
                                }
                            });
                            faces
                        }
                        ThermalLoadDef::Convection { faces, coefficient, ambient } => {
                            ui.horizontal(|ui| {
                                ui.strong("Air at");
                                ui.add(egui::TextEdit::singleline(ambient).desired_width(40.0));
                                ui.label("°C");
                                if ui.small_button("Remove").clicked() {
                                    remove = Some(i);
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("cooling");
                                ui.add(egui::TextEdit::singleline(coefficient).desired_width(40.0));
                                ui.label("W/m²K").on_hover_text("still air is about 5 to 10, a fan 25 to 100");
                            });
                            faces
                        }
                        ThermalLoadDef::HeatFlow { faces, watts } => {
                            ui.horizontal(|ui| {
                                ui.strong("Heat in");
                                ui.add(egui::TextEdit::singleline(watts).desired_width(50.0));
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
        let run = run_button(ui, &missing, self.thermal_rx.is_some(), "Run thermal study", self.sim.stop.as_ref());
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
        if run_button(ui, missing, self.interference_rx.is_some(), "Check for collisions", None) {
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
        self.stress_rx.is_some() || self.thermal_rx.is_some() || self.buckle_rx.is_some() || self.interference_rx.is_some()
    }

    /// A click on the model while a step is picking its faces. False when none is.
    pub(super) fn sim_click(&mut self, hit: &Option<Hit>) -> bool {
        let Some(pick) = self.sim.pick else { return false };
        let Some(Sel::Face { body, name, hint }) = hit.as_ref().and_then(|h| self.hit_to_sel(h)) else { return true };
        let study = if matches!(pick, SimPick::Heat(_)) { self.thermal_draft.as_ref().map(|s| s.body) } else { self.study_draft.as_ref().map(|s| s.body) };
        if study != Some(body) {
            self.error("That face is on another part than the one being studied.");
            return true;
        }
        let faces = match pick {
            SimPick::Held => self.study_draft.as_mut().map(|s| &mut s.fixed),
            SimPick::Load(i) => self.study_draft.as_mut().and_then(|s| s.loads.get_mut(i)).map(|l| match l {
                StudyLoad::Force { faces, .. } | StudyLoad::Pressure { faces, .. } => faces,
            }),
            SimPick::Heat(i) => self.thermal_draft.as_mut().and_then(|s| s.loads.get_mut(i)).map(heat_faces_mut),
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
            SimPick::Load(_) => "Click the faces the load acts on; click one again to take it out  (Esc when done)",
            SimPick::Heat(_) => "Click the faces it acts on; click one again to take it out  (Esc when done)",
        })
    }

    /// The colour of a face the open study uses: green held, red loaded.
    pub(super) fn sim_face(&self, body: BodyId, name: &str) -> Option<[f32; 3]> {
        if self.ui_cfg.space != Space::Simulation {
            return None;
        }
        let has = |v: &[FaceRef]| v.iter().any(|f| f.body == body && f.name == name);
        match self.sim.tab {
            0 => {
                let s = self.study_draft.as_ref()?;
                let loaded = s.loads.iter().any(|l| match l {
                    StudyLoad::Force { faces, .. } | StudyLoad::Pressure { faces, .. } => has(faces),
                });
                if has(&s.fixed) { Some(HELD) } else { loaded.then_some(LOADED) }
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
        if self.ui_cfg.space != Space::Simulation {
            return String::new();
        }
        format!("{}{:?}{:?}{}{}{:?}{:?}", self.sim.tab, self.study_draft, self.thermal_draft, self.stress_view, self.thermal_view, self.sim.hash, self.sim_result().map(|r| r.0))
    }

    /// The result shown on the model, if one is: something that tells results apart, the body,
    /// and its values. Only while it still matches the study and the design.
    fn sim_result(&self) -> Option<(usize, BodyId, Box<dyn Fn() -> Field>)> {
        if self.ui_cfg.space != Space::Simulation || self.sim.pick.is_some() {
            return None;
        }
        let now = self.sim.hash.map(|h| h.1)?;
        match self.sim.tab {
            0 if self.stress_view => {
                let (r, (of, d)) = (self.stress_result.clone()?, self.sim.stress_of.as_ref()?);
                (self.study_draft.as_ref() == Some(of) && *d == now).then(|| (Arc::as_ptr(&r) as usize, of.body, Box::new(move || Field::stress(&r)) as Box<dyn Fn() -> Field>))
            }
            1 if self.thermal_view => {
                let (r, (of, d)) = (self.thermal_result.clone()?, self.sim.thermal_of.as_ref()?);
                (self.thermal_draft.as_ref() == Some(of) && *d == now).then(|| (Arc::as_ptr(&r) as usize, of.body, Box::new(move || Field::heat(&r)) as Box<dyn Fn() -> Field>))
            }
            _ => None,
        }
    }

    /// The studied part painted with its result, when that is on show.
    pub(super) fn sim_paint(&self, body: BodyId, m: &construct_geom::BodyMesh, normals: &[[f32; 3]]) -> Option<Arc<Vec<Vtx>>> {
        let (id, of, field) = self.sim_result().filter(|r| r.1 == body)?;
        debug_assert_eq!(of, body);
        let mut kept = self.sim.paint.borrow_mut();
        if let Some((i, rev, v)) = &*kept
            && *i == id
            && *rev == self.scene_rev
        {
            return Some(v.clone());
        }
        let v = Arc::new(paint(m, normals, &field()));
        *kept = Some((id, self.scene_rev, v.clone()));
        Some(v)
    }

    /// The colour scale of the result on show, on the left of the canvas.
    fn sim_scale(&self, painter: &egui::Painter) {
        if self.sim_result().is_none() {
            return;
        }
        let (low, high, title) = match (self.sim.tab, &self.stress_result, &self.thermal_result) {
            (0, Some(r), _) => (0.0, r.max_von_mises, "Stress, MPa"),
            (1, _, Some(r)) => (r.min, r.max, "Temperature, °C"),
            _ => return,
        };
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
            let digits = if high.abs() >= 100.0 { 1 } else { 3 };
            painter.text(egui::pos2(bar.max.x + 6.0, bar.max.y - bar.height() * t as f32), egui::Align2::LEFT_CENTER, format!("{v:.digits$}"), font.clone(), Color32::WHITE);
        }
    }

    /// Arrows for the stress study's loads, each with its size, on the canvas.
    pub(super) fn sim_arrows(&self, painter: &egui::Painter) {
        self.sim_scale(painter);
        if self.ui_cfg.space != Space::Simulation || self.sim.tab != 0 {
            return;
        }
        let (Some(st), Some(sc)) = (&self.study_draft, &self.scene) else { return };
        let Some(b) = sc.body(st.body).filter(|b| b.mesh.indices.len() < 3 * construct_model::MANY_TRIANGLES) else { return };
        let num = |t: &str| sc.params.eval_field(t, Dim::NONE).ok();
        let screen = |p: DVec3| self.cam.project(p, self.viewport_size).map(|q| self.viewport_rect.min + egui::vec2(q.x as f32, q.y as f32));
        let col = Color32::from_rgb(255, 92, 74);
        for l in &st.loads {
            let (faces, text) = match l {
                StudyLoad::Force { faces, force } => {
                    let v: Vec<f64> = force.iter().filter_map(|t| num(t)).collect();
                    (faces, (v.len() == 3).then(|| format!("{} N", trim(DVec3::new(v[0], v[1], v[2]).length()))))
                }
                StudyLoad::Pressure { faces, pressure } => (faces, num(pressure).map(|p| format!("{} MPa", trim(p)))),
            };
            for (k, f) in faces.iter().enumerate() {
                let Some(fi) = b.face_names.iter().position(|n| *n == f.name) else { continue };
                let Some((_, at, n)) = face_area_centre_normal(&b.mesh, fi as u32) else { continue };
                let dir = match l {
                    StudyLoad::Force { force, .. } => DVec3::from_array([0, 1, 2].map(|i| num(&force[i]).unwrap_or(0.0))).normalize_or_zero(),
                    StudyLoad::Pressure { pressure, .. } => -n * num(pressure).unwrap_or(1.0).signum(),
                };
                let Some(a) = screen(at) else { continue };
                // a fixed length on screen, along the direction as seen
                let span = (self.cam.eye() - at).length() * 0.12;
                let Some(far) = screen(at + dir * span) else { continue };
                // pushing: the tip touches the face; pulling: the tail does
                let (tail, tip) = if dir.dot(n) < 0.0 { (a - (far - a), a) } else { (a, far) };
                let d = tip - tail;
                if d.length() > 4.0 {
                    let (u, s) = (d.normalized(), egui::vec2(-d.y, d.x).normalized());
                    painter.line_segment([tail, tip - u * 8.0], egui::Stroke::new(3.0, col));
                    painter.add(egui::Shape::convex_polygon(vec![tip, tip - u * 12.0 + s * 6.0, tip - u * 12.0 - s * 6.0], col, egui::Stroke::NONE));
                }
                if k == 0
                    && let Some(t) = &text
                {
                    painter.text(tail + egui::vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, t, egui::FontId::proportional(13.0), Color32::WHITE);
                }
            }
        }
    }
}

/// A number without needless digits.
fn trim(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

/// The design computed afresh, for a solver on its own thread.
fn fresh_scene(doc: &Document) -> Scene {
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

/// How strong a force is and which way it points: along an axis, or its three components.
fn force_ui(ui: &mut egui::Ui, force: &mut [String; 3], num: &dyn Fn(&str, Dim) -> Option<f64>) {
    const WAYS: [(&str, usize, bool); 6] = [("Down (−Z)", 2, true), ("Up (+Z)", 2, false), ("Right (+X)", 0, false), ("Left (−X)", 0, true), ("Back (+Y)", 1, false), ("Front (−Y)", 1, true)];
    let id = ui.scope_id().with("components");
    let mut custom = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let along = axis_force(force).filter(|_| !custom);
    let shown = along.as_ref().and_then(|(a, n, _)| WAYS.iter().find(|w| w.1 == *a && w.2 == *n)).map_or("Any direction", |w| w.0);
    ui.horizontal(|ui| {
        let mut amount = along.as_ref().map(|a| a.2.clone());
        if let Some((axis, neg, _)) = &along
            && let Some(t) = &mut amount
        {
            if ui.add(egui::TextEdit::singleline(t).desired_width(60.0)).changed() {
                set_axis_force(force, *axis, *neg, t);
            }
            ui.label("N");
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
        ui.horizontal(|ui| {
            for (c, l) in force.iter_mut().zip(["X", "Y", "Z"]) {
                ui.label(l);
                ui.add(egui::TextEdit::singleline(c).desired_width(44.0));
            }
            ui.label("N");
        });
    }
    ui.data_mut(|d| d.insert_temp(id, custom));
    let v: Vec<f64> = force.iter().filter_map(|t| num(t, Dim::NONE)).collect();
    if v.len() == 3 {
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
        StressStudy { name: "s".into(), body: BodyId(FeatureId(1), 0), cell: "2 mm".into(), material: String::new(), fixed: vec![], loads: vec![], delta_t: String::new(), thermal: None }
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
        let f = Field { origin: DVec3::ZERO, cell: 1.0, values, low: 0.0, high: 10.0 };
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
