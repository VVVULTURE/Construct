//! The Inspect analyses: their panel at the bottom left of the canvas, and what they paint. The
//! kernel's thread works out combs, isocurves, tool radii and reach; until it answers for the
//! model on screen, nothing of them is shown.

use super::*;
use construct_io::advice::{Fault, Limits};
use construct_io::analysis::{Ask, Comb, Found};
use construct_model::plastic::{self, PlasticRule};
use construct_model::{AnalysisKind, SavedAnalysis};

#[derive(Default)]
pub(crate) struct AnaUi {
    pub comb: bool,
    pub iso: bool,
    /// What the combs and isocurves are on: what was selected last.
    edges: Vec<(BodyId, String)>,
    faces: Vec<(BodyId, String)>,
    /// A side taken from a face, instead of an axis.
    from: Option<DVec3>,
    /// The analyses of the design that are on show, as shading, combs and isocurves.
    kept: [Option<String>; 3],
    /// One being renamed, and its new name.
    naming: Option<(String, String)>,
    /// Which fault of Design Advice is painted; none: all of them.
    fault: Option<Fault>,
    /// The walls coloured by their thickness instead.
    range: bool,
    /// The plastic rule being changed, not yet used.
    rule: Option<PlasticRule>,
    asked: Option<(Ask, u64)>,
    pub number: u64,
    /// The answer and the state of the design it is for.
    answer: Option<(u64, Result<Arc<Found>, String>)>,
    paint: std::cell::RefCell<std::collections::HashMap<BodyId, (u64, Arc<Vec<Vtx>>)>>,
}

const GOOD: [f32; 3] = [0.24, 0.72, 0.34];
const SMALLER: [f32; 3] = [0.98, 0.80, 0.20];
const BAD: [f32; 3] = [0.90, 0.24, 0.21];
/// Where there is nothing wrong.
const PLAIN: [f32; 3] = [0.62, 0.66, 0.70];
const TOOTH: [f32; 3] = [0.95, 0.35, 0.85];
const ISO: [f32; 3] = [0.10, 0.85, 0.95];

/// A number as it is written, so that 0.1 does not turn into 0.10000000149.
fn plain(v: f32) -> f64 {
    v.to_string().parse().unwrap_or(v as f64)
}

/// From blue at 0 over green to red at 1.
fn spread(t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0) * 4.0;
    [(t - 2.0).clamp(0.0, 1.0), if t < 2.0 { t.min(1.0) } else { (4.0 - t).min(1.0) }, (2.0 - t).clamp(0.0, 1.0)].map(|v| 0.12 + 0.8 * v)
}

/// Which of the three things shown at once an analysis is: shading, combs or isocurves.
fn slot(k: &AnalysisKind) -> usize {
    match k {
        AnalysisKind::CurvatureComb { .. } => 1,
        AnalysisKind::Isocurves { .. } => 2,
        _ => 0,
    }
}

fn icon(k: &AnalysisKind) -> &'static str {
    match k {
        AnalysisKind::Zebra => "zebra",
        AnalysisKind::Draft { .. } => "draftana",
        AnalysisKind::CurvatureMap { .. } => "curvana",
        AnalysisKind::EnvironmentMap => "envana",
        AnalysisKind::MinimumRadius { .. } => "toolana",
        AnalysisKind::Accessibility { .. } => "reachana",
        AnalysisKind::DesignAdvice { .. } => "adviceana",
        AnalysisKind::CurvatureComb { .. } => "combana",
        AnalysisKind::Isocurves { .. } => "isoana",
    }
}

fn vtx(pos: DVec3, nrm: DVec3, col: [f32; 3]) -> Vtx {
    Vtx { pos: pos.as_vec3().to_array(), nrm: nrm.as_vec3().to_array(), fin: crate::gpu::NO_FINISH, col }
}

/// The sharpest bend of some combs, in 1/mm.
fn sharpest<'a>(c: impl Iterator<Item = &'a Comb>) -> f64 {
    c.flatten().map(|t| t.1.length()).fold(0.0, f64::max)
}

impl App {
    /// What is on show in a slot, as it would be kept with the design.
    fn ana_now(&self, slot: usize) -> Option<AnalysisKind> {
        let u = &self.ui_cfg;
        Some(match slot {
            0 if u.zebra => AnalysisKind::Zebra,
            0 => match u.analysis {
                1 => AnalysisKind::Draft { pull: glam::Vec3::from(draft_dir_vec(u.draft_dir)).as_dvec3(), threshold: plain(u.draft_angle) },
                2 => AnalysisKind::CurvatureMap { radius: plain(u.curv_radius) },
                3 => AnalysisKind::EnvironmentMap,
                4 => AnalysisKind::MinimumRadius { largest: plain(u.tool_max), smallest: plain(u.tool_min), sharp: u.tool_sharp },
                5 => AnalysisKind::Accessibility { from: self.reach_from() },
                6 => AnalysisKind::DesignAdvice { pull: glam::Vec3::from(draft_dir_vec(u.draft_dir)).as_dvec3() },
                _ => return None,
            },
            1 if self.ana.comb && !self.ana.edges.is_empty() => AnalysisKind::CurvatureComb { edges: self.ana.edges.clone(), teeth: u.comb_teeth, tallest: plain(u.comb_size) },
            2 if self.ana.iso && !self.ana.faces.is_empty() => AnalysisKind::Isocurves { faces: self.ana.faces.clone(), lines: u.iso_lines, u: u.iso_way != 2, v: u.iso_way != 1, combs: u.iso_combs, teeth: u.iso_teeth, tallest: plain(u.iso_size) },
            _ => return None,
        })
    }

    /// Puts an analysis on show.
    fn ana_show(&mut self, k: &AnalysisKind) {
        let u = &mut self.ui_cfg;
        let side = |d: DVec3| (0..6u8).find(|i| glam::Vec3::from(draft_dir_vec(*i)).as_dvec3() == d);
        if slot(k) == 0 {
            u.zebra = *k == AnalysisKind::Zebra;
            u.analysis = analysis_of(icon(k));
        }
        match k {
            AnalysisKind::Zebra | AnalysisKind::EnvironmentMap => {}
            AnalysisKind::Draft { pull, threshold } => (u.draft_dir, u.draft_angle) = (side(*pull).unwrap_or(0), *threshold as f32),
            AnalysisKind::DesignAdvice { pull } => u.draft_dir = side(*pull).unwrap_or(0),
            AnalysisKind::CurvatureMap { radius } => u.curv_radius = *radius as f32,
            AnalysisKind::MinimumRadius { largest, smallest, sharp } => (u.tool_max, u.tool_min, u.tool_sharp) = (*largest as f32, *smallest as f32, *sharp),
            AnalysisKind::Accessibility { from } => {
                self.ana.from = side(*from).is_none().then_some(*from);
                u.reach_dir = side(*from).unwrap_or(u.reach_dir);
            }
            AnalysisKind::CurvatureComb { edges, teeth, tallest } => {
                (self.ana.comb, self.ana.edges) = (true, edges.clone());
                (u.comb_teeth, u.comb_size) = (*teeth, *tallest as f32);
            }
            AnalysisKind::Isocurves { faces, lines, u: along, v, combs, teeth, tallest } => {
                (self.ana.iso, self.ana.faces) = (true, faces.clone());
                (u.iso_lines, u.iso_combs) = (*lines, *combs);
                u.iso_way = if *along && *v { 0 } else if *along { 1 } else { 2 };
                (u.iso_teeth, u.iso_size) = (*teeth, *tallest as f32);
            }
        }
        if slot(k) > 0 {
            // what is selected would take the place of what was kept
            self.sel.clear();
        }
        self.save_ui();
    }

    fn ana_hide(&mut self, slot: usize) {
        match slot {
            0 => (self.ui_cfg.zebra, self.ui_cfg.analysis) = (false, 0),
            1 => self.ana.comb = false,
            _ => self.ana.iso = false,
        }
        self.ana.kept[slot] = None;
        self.save_ui();
    }

    /// Keeps what is on show with the design: under a new name, or in place of the one it
    /// was opened from.
    fn ana_keep(&mut self, at: usize) {
        let Some(kind) = self.ana_now(at) else { return };
        let mut all = self.doc.analyses.clone();
        if let Some(a) = all.iter_mut().find(|a| Some(&a.name) == self.ana.kept[at].as_ref()) {
            a.kind = kind;
        } else {
            let name = (1..).map(|n| format!("{} {n}", kind.title())).find(|n| !all.iter().any(|a| a.name.eq_ignore_ascii_case(n))).expect("some number is free");
            self.ana.kept[at] = Some(name.clone());
            all.push(SavedAnalysis { name, kind });
        }
        self.apply(Command::SetAnalyses { analyses: all });
    }

    /// Forgets which kept analysis is on show once another kind is, or it is gone.
    fn ana_tidy(&mut self) {
        for at in 0..3 {
            let Some(n) = &self.ana.kept[at] else { continue };
            let title = self.doc.analyses.iter().find(|a| a.name == *n).map(|a| a.kind.title());
            if title.is_none() || title != self.ana_now(at).map(|k| k.title()) {
                self.ana.kept[at] = None;
            }
        }
    }

    /// The browser's folder of kept analyses.
    pub(super) fn analysis_folder(&mut self, ui: &mut egui::Ui) {
        self.ana_tidy();
        if self.doc.analyses.is_empty() {
            return;
        }
        let all = self.doc.analyses.clone();
        let (mut marks, mut change) = (Vec::new(), None);
        egui::CollapsingHeader::new(format!("Analysis ({})", all.len())).id_salt("Analysis").default_open(true).show(ui, |ui| {
            for (i, a) in all.iter().enumerate() {
                let at = slot(&a.kind);
                ui.horizontal(|ui| {
                    let was = self.ana.kept[at].as_ref() == Some(&a.name);
                    let mut on = was;
                    let eye = eye_toggle(ui, &mut on);
                    marks.push((format!("eye-{}", a.name), eye.rect));
                    small_icon(ui, icon(&a.kind));
                    if let Some((of, text)) = &mut self.ana.naming
                        && *of == a.name
                    {
                        let r = ui.add(egui::TextEdit::singleline(text).desired_width(120.0));
                        marks.push(("name-analysis".into(), r.rect));
                        if r.lost_focus() {
                            let new = text.trim().to_string();
                            if !ui.input(|i| i.key_pressed(egui::Key::Escape)) && !new.is_empty() && new != a.name {
                                let mut all = all.clone();
                                all[i].name = new.clone();
                                change = Some((all, was.then_some((at, new))));
                            }
                            self.ana.naming = None;
                        } else {
                            r.request_focus();
                        }
                    } else {
                        let r = ui.selectable_label(was, &a.name).on_hover_text("double-click to show it with its settings · right-click for more");
                        marks.push((format!("analysis-{}", a.name), r.rect));
                        on |= r.double_clicked();
                        r.context_menu(|ui| {
                            for (k, l) in [("edit", "Edit"), ("rename", "Rename"), ("delete", "Delete")] {
                                let r = ui.button(l);
                                marks.push((format!("{k}-analysis"), r.rect));
                                if r.clicked() {
                                    match k {
                                        "edit" => on = true,
                                        "rename" => self.ana.naming = Some((a.name.clone(), a.name.clone())),
                                        _ => {
                                            let mut all = all.clone();
                                            all.remove(i);
                                            on = false;
                                            change = Some((all, None));
                                        }
                                    }
                                    ui.close();
                                }
                            }
                        });
                    }
                    if on && !was {
                        self.ana_show(&a.kind);
                        self.ana.kept[at] = Some(a.name.clone());
                    } else if was && !on {
                        self.ana_hide(at);
                    }
                });
            }
        });
        self.mark_handles(marks);
        if let Some((all, shown)) = change
            && self.apply(Command::SetAnalyses { analyses: all }).is_some()
            && let Some((at, name)) = shown
        {
            self.ana.kept[at] = Some(name);
        }
    }

    /// Turns curvature combs or isocurves on and off.
    pub(super) fn toggle_lines(&mut self, comb: bool) {
        let on = if comb { &mut self.ana.comb } else { &mut self.ana.iso };
        *on = !*on;
        self.ana.asked = None;
    }

    fn reach_from(&self) -> DVec3 {
        self.ana.from.unwrap_or_else(|| glam::Vec3::from(draft_dir_vec(self.ui_cfg.reach_dir)).as_dvec3())
    }

    /// Each comb drawn with the steps between two teeth, so that a line with few teeth is
    /// still round.
    fn iso_steps(&self) -> usize {
        48usize.div_ceil(self.ui_cfg.iso_teeth.clamp(2, 100) as usize - 1)
    }

    /// What the design's plastic rule comes to.
    fn limits(&self) -> Result<Limits, String> {
        construct_io::advice::limits(&self.doc).map(|l| l.1)
    }

    /// Selects a face told of in an alert.
    fn point_at_face(&mut self, body: BodyId, face: usize, at: DVec3, out: DVec3) {
        let Some(names) = self.scene.as_ref().and_then(|s| s.body(body)).map(|b| &b.face_names) else { return };
        let Some(name) = names.get(face).cloned() else { return };
        let of = construct_model::naming::pieces(names, &name);
        self.sel = vec![Sel::Face { body, name, hint: Hint { of, point: at, dir: out } }];
    }

    /// Asks the kernel's thread for what the analyses on show need.
    fn feed_analysis(&mut self) {
        let u = &self.ui_cfg;
        if self.ana.comb {
            let e: Vec<_> = self.sel_edges().into_iter().map(|e| (e.body, e.name)).collect();
            if !e.is_empty() {
                self.ana.edges = e;
            }
        }
        if self.ana.iso {
            let mut f: Vec<_> = self.sel_faces().into_iter().map(|f| (f.body, f.name)).collect();
            for b in self.sel.iter().filter_map(|s| if let Sel::Body(b) = s { Some(*b) } else { None }) {
                f.extend(self.scene.as_ref().and_then(|s| s.body(b)).into_iter().flat_map(|b| b.face_names.iter().map(move |n| (b.id, n.clone()))));
            }
            if !f.is_empty() {
                self.ana.faces = f;
            }
        }
        let n = u.iso_lines.clamp(1, 20) as usize;
        let teeth = u.comb_teeth.clamp(2, 100) as usize;
        let ask = Ask {
            edges: if self.ana.comb { self.ana.edges.clone() } else { vec![] },
            edge_teeth: teeth,
            faces: if self.ana.iso { self.ana.faces.clone() } else { vec![] },
            lines: (if u.iso_way == 2 { 0 } else { n }, if u.iso_way == 1 { 0 } else { n }),
            line_teeth: (u.iso_teeth.clamp(2, 100) as usize - 1) * self.iso_steps() + 1,
            inside: u.analysis == 4,
            reach: (u.analysis == 5).then(|| self.reach_from()),
            advice: (u.analysis == 6).then(|| glam::Vec3::from(draft_dir_vec(u.draft_dir)).as_dvec3()),
        };
        if ask.edges.is_empty() && ask.faces.is_empty() && !ask.inside && ask.reach.is_none() && ask.advice.is_none() {
            (self.ana.asked, self.ana.answer) = (None, None);
            self.ana.number += 1;
            return;
        }
        // the scene on screen must be the one asked about; a playing joint moves on at once
        let state = self.scene_rev;
        if self.want != state || self.playing() || self.ana.asked.as_ref().is_some_and(|a| a.0 == ask && a.1 == state) {
            return;
        }
        self.ana.asked = Some((ask.clone(), state));
        self.ana.number += 1;
        self.worker.send(Job::Analyse { number: self.ana.number, doc: Box::new(self.shown_doc()), ask });
    }

    pub(super) fn analysed(&mut self, number: u64, r: Result<Found, String>) {
        if number == self.ana.number
            && let Some((_, state)) = self.ana.asked
        {
            self.ana.answer = Some((state, r.map(Arc::new)));
            self.ana.paint.borrow_mut().clear();
        }
    }

    /// What was found for the model on screen.
    fn found(&self) -> Option<&Arc<Found>> {
        self.ana.answer.as_ref().filter(|a| a.0 == self.scene_rev)?.1.as_ref().ok()
    }

    /// Everything the analyses' drawing hangs on.
    pub(super) fn ana_key(&self) -> String {
        let u = &self.ui_cfg;
        let f = self.found().map(|f| Arc::as_ptr(f) as usize);
        format!("{f:?} {:?} {} {} {} {} {} {} {} {} {} {} {} {}", (u.analysis == 6).then(|| self.limits()), self.ana.fault.map_or(9, |f| f as u8 as u32) + 100 * self.ana.range as u32, u.iso_size, u.iso_teeth, u.analysis, u.tool_max, u.tool_min, u.tool_sharp, u.comb_size, u.iso_combs, u.comb_teeth, self.ana.comb, self.ana.iso)
    }

    /// The sharp inside edges of a body, where they are to be shown.
    pub(super) fn ana_sharp(&self, b: BodyId) -> Option<&Vec<usize>> {
        if self.ui_cfg.analysis != 4 || !self.ui_cfg.tool_sharp {
            return None;
        }
        self.found()?.inside.iter().find(|i| i.body == b).map(|i| &i.sharp)
    }

    /// A body's triangles in the colours of the tool radius or reach analysis.
    pub(super) fn ana_paint(&self, id: BodyId, m: &construct_geom::BodyMesh, normals: &[[f32; 3]]) -> Option<Arc<Vec<Vtx>>> {
        let u = &self.ui_cfg;
        let found = self.found().filter(|_| matches!(u.analysis, 4..=6))?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.ana_key().hash(&mut h);
        let key = h.finish();
        if let Some((k, v)) = self.ana.paint.borrow().get(&id)
            && *k == key
        {
            return Some(v.clone());
        }
        let v: Vec<Vtx> = if u.analysis == 4 {
            let i = found.inside.iter().find(|i| i.body == id)?;
            i.corners
                .chunks_exact(3)
                .enumerate()
                .flat_map(|(t, k)| {
                    // a tool just as round as the curve fits it
                    let k = k[0].max(k[1]).max(k[2]) * 0.9999;
                    let col = if k * u.tool_max <= 1.0 { GOOD } else if k * u.tool_min <= 1.0 { SMALLER } else { BAD };
                    (0..3).map(move |j| (t * 3 + j, col))
                })
                .map(|(j, col)| Vtx { pos: m.positions[m.indices[j] as usize], nrm: normals[j], col, fin: crate::gpu::NO_FINISH })
                .collect()
        } else if u.analysis == 6 {
            let a = found.advice.iter().find(|a| a.body == id)?;
            let l = self.limits().ok()?;
            let top = l.thickest * 1.25;
            a.patches
                .iter()
                .flat_map(|p| {
                    let bad = Fault::ALL.into_iter().filter(|f| self.ana.fault.is_none_or(|g| g == *f)).any(|f| a.wrong(p, f, &l).is_some());
                    let col = match p.thick {
                        Some(t) if self.ana.range => spread((t / top) as f32),
                        _ if self.ana.range => PLAIN,
                        _ if bad => BAD,
                        _ => PLAIN,
                    };
                    (0..3).map(move |j| vtx(p.at[j], p.normals[j], col))
                })
                .collect()
        } else {
            let r = found.reach.iter().find(|r| r.body == id)?;
            r.pieces.iter().flat_map(|p| (0..3).map(move |j| vtx(p.at[j], p.normals[j], if p.free { GOOD } else { BAD }))).collect()
        };
        let v = Arc::new(v);
        self.ana.paint.borrow_mut().insert(id, (key, v.clone()));
        Some(v)
    }

    /// Combs and isocurves, the tallest tooth a set part of the model's size.
    pub(super) fn ana_lines(&self, dd: &mut DrawData, size: f64) {
        let Some(f) = self.found() else { return };
        let u = &self.ui_cfg;
        let mut teeth = |combs: &[Comb], every: usize, tall: f32| {
            let most = sharpest(combs.iter());
            if most < 1e-9 {
                return;
            }
            let long = size * tall as f64 / 100.0 / most;
            for c in combs {
                // the teeth stand on the outside of the bend, a line along their tips
                let tips: Vec<(DVec3, DVec3)> = c.iter().map(|(p, k)| (*p, *p - *k * long)).collect();
                for (i, (p, t)) in tips.iter().enumerate() {
                    if i % every == 0 {
                        dd.lines.extend([*p, *t].map(|q| vtx(q, DVec3::ZERO, TOOTH)));
                    }
                }
                for w in tips.windows(2) {
                    dd.lines.extend([w[0].1, w[1].1].map(|q| vtx(q, DVec3::ZERO, TOOTH)));
                }
            }
        };
        if self.ana.comb {
            teeth(&f.edges, 1, u.comb_size);
        }
        if self.ana.iso {
            if u.iso_combs {
                teeth(&f.lines, self.iso_steps(), u.iso_size);
            }
            for l in &f.lines {
                dd.edges.extend(l.windows(2).flat_map(|w| [w[0].0, w[1].0]).map(|q| vtx(q, DVec3::ZERO, ISO)));
            }
        }
    }

    /// The settings, figures and colour key of the analyses on show, at the canvas's bottom
    /// left.
    pub(super) fn analysis_panel(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        self.feed_analysis();
        let a = self.ui_cfg.analysis;
        self.ana_tidy();
        // whether what is on show can be kept, and under which name it is kept already
        let keep: [Option<(&str, String)>; 3] = std::array::from_fn(|i| {
            let now = self.ana_now(i)?;
            match self.ana.kept[i].as_ref().and_then(|n| self.doc.analyses.iter().find(|a| a.name == *n)) {
                None => Some(("Keep", "Keeps this analysis with the design, in the browser's Analysis folder".into())),
                Some(a) => (a.kind != now).then(|| ("Update", format!("Keeps these settings as {}", a.name))),
            }
        });
        let keeping = std::cell::Cell::new(None);
        if a == 0 && !self.ui_cfg.zebra && !self.ana.comb && !self.ana.iso {
            return;
        }
        let mut save = false;
        let found = self.found().cloned();
        let wait = match &self.ana.answer {
            Some((_, Err(e))) => e.clone(),
            _ => "Working it out…".into(),
        };
        let size = |mm: f64| if mm > 0.0 { self.len_text((mm * 1e4).round() / 1e4) } else { "-".into() };
        let mut marks: Vec<(String, egui::Rect)> = Vec::new();
        let face = match &self.sel[..] {
            [Sel::Face { hint, .. }] => Some(hint.dir),
            _ => None,
        };
        // figures are worked out first: the settings below are changed through `cfg`
        let tight = found.as_ref().and_then(|f| f.inside.iter().filter_map(|i| i.tightest).min_by(f64::total_cmp)).map(size);
        let bends = found.as_ref().map(|f| (size(1.0 / sharpest(f.edges.iter()).max(1e-12)), sharpest(f.edges.iter()) > 1e-9, size(1.0 / sharpest(f.lines.iter()).max(1e-12)), sharpest(f.lines.iter()) > 1e-9));
        let (mut cfg, mut ana) = (self.ui_cfg.clone(), (self.ana.comb, self.ana.iso, self.ana.from));
        let (edges, faces) = (self.ana.edges.len(), self.ana.faces.len());
        let scene = self.scene.as_deref();
        let advice = if a == 6 { self.advice_told() } else { Told::default() };
        let mut picked = Did { fault: self.ana.fault, range: self.ana.range, rule: self.ana.rule.clone(), ..Did::default() };
        egui::Area::new(ui.scope_id().with("analysis")).pivot(egui::Align2::LEFT_BOTTOM).fixed_pos(rect.left_bottom() + egui::vec2(12.0, -12.0)).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(280.0);
                let head = |ui: &mut egui::Ui, title: &str, at: usize, marks: &mut Vec<(String, egui::Rect)>| {
                    let mut off = false;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let r = ui.small_button("Close");
                            marks.push((format!("close-{title}"), r.rect));
                            off = r.clicked();
                            if let Some((label, tip)) = &keep[at] {
                                let r = ui.add(egui::Button::new(*label).small()).on_hover_text(tip);
                                marks.push((format!("keep-{title}"), r.rect));
                                if r.clicked() {
                                    keeping.set(Some(at));
                                }
                            }
                        });
                    });
                    off
                };
                let key = |ui: &mut egui::Ui, cols: &[([f32; 3], &str)]| {
                    ui.horizontal_wrapped(|ui| {
                        for (c, l) in cols {
                            let [r, g, b] = c.map(|v| (v * 255.0) as u8);
                            let (at, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                            ui.painter().rect_filled(at, 2.0, Color32::from_rgb(r, g, b));
                            ui.label(RichText::new(*l).small());
                        }
                    });
                };
                let small = |ui: &mut egui::Ui, t: &str| ui.label(RichText::new(t).small().weak());
                let dirs = |ui: &mut egui::Ui, id: &str, v: &mut u8, shown: Option<&str>| {
                    let mut c = false;
                    egui::ComboBox::from_id_salt(id).width(70.0).selected_text(shown.unwrap_or(DRAFT_DIRS[*v as usize % 6])).show_ui(ui, |ui| {
                        for (i, l) in DRAFT_DIRS.iter().enumerate() {
                            c |= ui.selectable_value(v, i as u8, *l).clicked();
                        }
                    });
                    c
                };
                if cfg.zebra {
                    if head(ui, "Zebra Analysis", 0, &mut marks) {
                        cfg.zebra = false;
                        save = true;
                    }
                    small(ui, "Stripes kink where faces meet at an angle and jump where they bend differently.");
                }
                match a {
                    1 => {
                        if head(ui, "Draft Analysis", 0, &mut marks) {
                            cfg.analysis = 0;
                            save = true;
                        }
                        ui.horizontal(|ui| {
                            ui.label("Pull");
                            save |= dirs(ui, "draft_dir", &mut cfg.draft_dir, None);
                            ui.label("Threshold");
                            save |= ui.add(egui::DragValue::new(&mut cfg.draft_angle).range(0.0..=45.0).speed(0.1).suffix(" deg")).changed();
                        });
                        key(ui, &[([0.20, 0.78, 0.30], "positive"), ([0.98, 0.84, 0.18], "under threshold"), ([0.90, 0.22, 0.20], "negative")]);
                    }
                    2 => {
                        if head(ui, "Curvature Map Analysis", 0, &mut marks) {
                            cfg.analysis = 0;
                            save = true;
                        }
                        ui.horizontal(|ui| {
                            ui.label("Reference radius");
                            save |= ui.add(egui::DragValue::new(&mut cfg.curv_radius).range(0.01..=1.0e5).speed(0.2).suffix(" mm")).changed();
                        });
                        key(ui, &[([0.15, 0.35, 0.95], "flat"), ([0.25, 0.85, 0.30], "r = ref"), ([0.92, 0.22, 0.18], "r <= ref/2")]);
                        small(ui, "Read from the display mesh: an indication, not a measurement. Curvature combs and isocurves give exact values.");
                    }
                    3 => {
                        if head(ui, "Environment Map Analysis", 0, &mut marks) {
                            cfg.analysis = 0;
                            save = true;
                        }
                        small(ui, "Bodies are mirrors in a lined room. Lines that run on without a kink across an edge show a smooth join.");
                    }
                    4 => {
                        if head(ui, "Minimum Radius Analysis", 0, &mut marks) {
                            cfg.analysis = 0;
                            save = true;
                        }
                        for (l, k, v) in [("Largest tool radius", "tool-max", &mut cfg.tool_max), ("Smallest tool radius", "tool-min", &mut cfg.tool_min)] {
                            ui.horizontal(|ui| {
                                ui.label(l);
                                let r = ui.add(egui::DragValue::new(v).range(0.001..=1.0e5).speed(0.05).suffix(" mm"));
                                marks.push((k.into(), r.rect));
                                save |= r.changed();
                            });
                        }
                        cfg.tool_min = cfg.tool_min.min(cfg.tool_max);
                        let r = ui.checkbox(&mut cfg.tool_sharp, "Sharp inside edges");
                        marks.push(("tool-sharp".into(), r.rect));
                        save |= r.changed();
                        key(ui, &[(GOOD, "largest fits"), (SMALLER, "smaller tool"), (BAD, "none fits")]);
                        match &found {
                            None => ui.label(&wait),
                            Some(f) => ui.label(format!("Tightest inside radius {}\nSharp inside edges: {}", tight.as_deref().unwrap_or("-"), f.inside.iter().map(|i| i.sharp.len()).sum::<usize>())),
                        };
                        small(ui, "How tightly faces curve inwards; narrow slots and depth are not looked at. Meshes are left out.");
                    }
                    5 => {
                        if head(ui, "Accessibility Analysis", 0, &mut marks) {
                            cfg.analysis = 0;
                            save = true;
                        }
                        ui.horizontal(|ui| {
                            ui.label("From");
                            if dirs(ui, "reach_dir", &mut cfg.reach_dir, ana.2.map(|_| "a face")) {
                                ana.2 = None;
                                save = true;
                            }
                            let r = ui.add_enabled(face.is_some(), egui::Button::new("Selected face").small()).on_hover_text("From the side the selected face looks to");
                            marks.push(("reach-face".into(), r.rect));
                            if r.clicked() {
                                ana.2 = face;
                            }
                        });
                        key(ui, &[(GOOD, "reached"), (BAD, "covered")]);
                        match &found {
                            None => ui.label(&wait),
                            Some(f) => {
                                let (whole, got) = f.reach.iter().flat_map(|r| &r.faces).fold((0.0, 0.0), |s, f| (s.0 + f.0, s.1 + f.1));
                                ui.label(format!("{:.1} % of the surface can be reached", if whole > 0.0 { got / whole * 100.0 } else { 0.0 }))
                            }
                        };
                        small(ui, "Straight in, past the other visible bodies. A wall along the direction counts if nothing stands over it.");
                    }
                    _ => {}
                }
                if a == 6 {
                    if head(ui, "Design Advice", 0, &mut marks) {
                        cfg.analysis = 0;
                        save = true;
                    }
                    ui.horizontal(|ui| {
                        ui.label("The mould opens along");
                        save |= dirs(ui, "advice_dir", &mut cfg.draft_dir, None);
                    });
                    advice_ui(ui, scene, &advice, &mut picked, &mut marks);
                    if found.is_none() {
                        ui.label(&wait);
                    }
                    small(ui, "Read from the display mesh, each body by itself. Thicknesses are those Protolabs publishes; the gap is a starting value.");
                }
                let teeth = |ui: &mut egui::Ui, n: &mut u32, tall: &mut f32, id: &str, marks: &mut Vec<(String, egui::Rect)>| {
                    let mut c = false;
                    ui.horizontal(|ui| {
                        ui.label("Teeth");
                        let r = ui.add(egui::DragValue::new(n).range(2..=100).speed(0.3));
                        marks.push((format!("{id}-teeth"), r.rect));
                        ui.label("Tallest").on_hover_text("The tallest tooth, as a part of the model's size");
                        let t = ui.add(egui::DragValue::new(tall).range(0.1..=100.0).speed(0.2).suffix(" %"));
                        marks.push((format!("{id}-size"), t.rect));
                        c = r.changed() || t.changed();
                    });
                    c
                };
                if ana.0 {
                    if head(ui, "Curvature Comb Analysis", 1, &mut marks) {
                        ana.0 = false;
                    }
                    if edges == 0 {
                        ui.label("Click edges on the model");
                    } else {
                        ui.label(match &bends {
                            _ if found.as_ref().is_some_and(|f| f.edges.is_empty()) => "None of its edges was found".into(),
                            Some((r, true, ..)) => format!("Edges: {edges}, tightest radius {r}"),
                            Some(_) => format!("Edges: {edges}, straight"),
                            None => wait.clone(),
                        });
                    }
                    save |= teeth(ui, &mut cfg.comb_teeth, &mut cfg.comb_size, "comb", &mut marks);
                }
                if ana.1 {
                    if head(ui, "Isocurve Analysis", 2, &mut marks) {
                        ana.1 = false;
                    }
                    if faces == 0 {
                        ui.label("Click faces or bodies on the model");
                    } else {
                        ui.label(match &bends {
                            _ if found.as_ref().is_some_and(|f| f.lines.is_empty()) => "None of its faces was found".into(),
                            Some((.., r, true)) => format!("Faces: {faces}, tightest radius {r}"),
                            Some(_) => format!("Faces: {faces}, straight lines"),
                            None => wait.clone(),
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label("Lines");
                        let r = ui.add(egui::DragValue::new(&mut cfg.iso_lines).range(1..=20).speed(0.1));
                        marks.push(("iso-lines".into(), r.rect));
                        save |= r.changed();
                        for (v, l) in [(0, "U and V"), (1, "U"), (2, "V")] {
                            let r = ui.selectable_value(&mut cfg.iso_way, v, l);
                            marks.push((format!("iso-way-{v}"), r.rect));
                            save |= r.changed();
                        }
                    });
                    let r = ui.checkbox(&mut cfg.iso_combs, "Curvature combs");
                    marks.push(("iso-combs".into(), r.rect));
                    save |= r.changed();
                    if cfg.iso_combs {
                        save |= teeth(ui, &mut cfg.iso_teeth, &mut cfg.iso_size, "iso", &mut marks);
                    }
                }
                for n in found.iter().flat_map(|f| &f.notes).take(3) {
                    ui.colored_label(Color32::from_rgb(240, 170, 80), n);
                }
            });
        });
        self.mark_handles(marks);
        self.ui_cfg = cfg;
        (self.ana.fault, self.ana.range, self.ana.rule) = (picked.fault, picked.range, picked.rule);
        if let Some(r) = picked.used {
            self.ana.rule = None;
            self.apply(Command::SetPlasticRule { rule: Some(r) });
        }
        if let Some((b, f, at, out)) = picked.face {
            self.point_at_face(b, f, at, out);
        }
        (self.ana.comb, self.ana.iso, self.ana.from) = ana;
        if save {
            self.save_ui();
        }
        if let Some(at) = keeping.get() {
            self.ana_keep(at);
        }
    }

    /// The alerts in words, and the rule they are by.
    fn advice_told(&self) -> Told {
        let rule = self.doc.plastic_rule.clone().unwrap_or_default();
        let mut t = Told { limits: self.limits(), rule, ..Told::default() };
        let (Some(f), Ok(l)) = (self.found(), &t.limits) else { return t };
        for a in &f.advice {
            let Some(b) = self.scene.as_ref().and_then(|s| s.body(a.body)) else { continue };
            if let Some(u) = a.usual {
                t.usual.push(format!("{}: walls are mostly {} thick", b.name, self.len_text((u * 1e3).round() / 1e3)));
            }
            for w in a.alerts(l) {
                let size = || self.len_text((w.worst * 1e3).round() / 1e3);
                let (what, long) = match w.fault {
                    Fault::Undercut => (String::new(), "cannot leave the mould either way: turn the part, open the shape to one side, or plan a slide"),
                    Fault::LittleDraft => (format!(", {:.2}\u{b0}", w.worst.max(0.0)), "give it a slope with Modify > Draft"),
                    Fault::TooThin => (format!(", {}", size()), "may not fill, or break: make it thicker"),
                    Fault::TooThick => (format!(", {}", size()), "cools slowly and sinks in: hollow it out, or use ribs"),
                    Fault::Uneven => (format!(", {}", size()), "cools unevenly and warps: go from one thickness to the other slowly"),
                    Fault::NarrowGap => (format!(", {}", size()), "leaves thin steel in the mould: move the walls apart"),
                };
                let face = b.face_names.get(w.face).map(|n| labels::face(n)).unwrap_or_default();
                t.alerts.push((w.fault, format!("{face} on {}{what}", b.name), long, (a.body, w.face, w.at, w.out)));
            }
        }
        t
    }

    /// What the analyses show, for scripted runs.
    pub(super) fn print_analysis(&self) {
        println!("kept: {:?} on show {:?} {:?}", self.doc.analyses, self.ana.kept, [0, 1, 2].map(|i| self.ana_now(i)));
        let Some(f) = self.found() else { return };
        let long = |c: &[Comb]| c.iter().map(|c| c.windows(2).map(|w| (w[1].0 - w[0].0).length()).sum::<f64>()).sum::<f64>();
        println!("analysis: {} edges {} teeth {} bend {:.6} lines {} long {:.3} bend {:.6} tight {:?} sharp {:?} reach {:?} notes {:?}", self.ui_cfg.analysis, f.edges.len(), f.edges.iter().map(Vec::len).sum::<usize>(), sharpest(f.edges.iter()), f.lines.len(), long(&f.lines), sharpest(f.lines.iter()), f.inside.iter().map(|i| i.tightest.map(|t| (t * 1e4).round() / 1e4)).collect::<Vec<_>>(), f.inside.iter().map(|i| i.sharp.len()).collect::<Vec<_>>(), f.reach.iter().map(|r| r.faces.iter().fold((0.0, 0.0), |s, f| (s.0 + f.0, s.1 + f.1))).map(|(a, b)| format!("{b:.1}/{a:.1}")).collect::<Vec<_>>(), f.notes);
    }
}

/// What Design Advice has to say.
struct Told {
    rule: PlasticRule,
    limits: Result<Limits, String>,
    usual: Vec<String>,
    /// What is wrong, where in words, what to do about it, and the place.
    alerts: Vec<(Fault, String, &'static str, Place)>,
}

impl Default for Told {
    fn default() -> Self {
        Told { rule: PlasticRule::default(), limits: Err(String::new()), usual: vec![], alerts: vec![] }
    }
}

/// A face of a body by its place in the list, a point on it and the way out there.
type Place = (BodyId, usize, DVec3, DVec3);

/// What was done in its panel.
#[derive(Default)]
struct Did {
    fault: Option<Fault>,
    range: bool,
    rule: Option<PlasticRule>,
    used: Option<PlasticRule>,
    face: Option<Place>,
}

fn advice_ui(ui: &mut egui::Ui, sc: Option<&Scene>, told: &Told, did: &mut Did, marks: &mut Vec<(String, egui::Rect)>) {
    use construct_params::Dim;
    ui.horizontal(|ui| {
        ui.label("Plastic");
        let r = egui::ComboBox::from_id_salt("plastic").width(170.0).selected_text(&told.rule.name).show_ui(ui, |ui| {
            for (i, r) in plastic::library().into_iter().enumerate() {
                let b = ui.selectable_label(r == told.rule, &r.name);
                marks.push((format!("plastic{i}"), b.rect));
                if b.clicked() {
                    did.used = Some(r);
                }
            }
        });
        marks.push(("plastic".into(), r.response.rect));
        let r = ui.selectable_label(did.rule.is_some(), "Edit");
        marks.push(("plastic-edit".into(), r.rect));
        if r.clicked() {
            did.rule = if did.rule.is_some() { None } else { Some(told.rule.clone()) };
        }
    });
    if let Some(r) = &mut did.rule {
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut r.name);
        });
        expr_field(ui, "Thinnest wall", &mut r.thinnest, sc, Dim::LENGTH);
        let b = ui.scope(|ui| expr_field(ui, "Thickest wall", &mut r.thickest, sc, Dim::LENGTH));
        marks.push(("plastic-thickest".into(), b.response.rect));
        expr_field(ui, "Off the usual thickness, at most", &mut r.variation, sc, Dim::NONE);
        expr_field(ui, "Least draft", &mut r.draft, sc, Dim::ANGLE);
        expr_field(ui, "Narrowest gap", &mut r.gap, sc, Dim::LENGTH);
        let b = ui.add_enabled(*r != told.rule, egui::Button::new("Use these values"));
        marks.push(("plastic-use".into(), b.rect));
        if b.clicked() {
            did.used = Some(r.clone());
        }
    }
    match &told.limits {
        Err(e) => {
            ui.colored_label(Color32::from_rgb(240, 170, 80), e);
        }
        Ok(l) => {
            let _ = ui.label(RichText::new(format!("Walls {:.3} to {:.3} mm, draft {:.3}\u{b0}, gaps {:.3} mm", l.thinnest, l.thickest, l.draft, l.gap)).small().weak());
        }
    }
    for u in told.usual.iter().take(4) {
        ui.label(u);
    }
    ui.horizontal_wrapped(|ui| {
        let r = ui.selectable_label(did.fault.is_none() && !did.range, format!("All {}", told.alerts.len()));
        marks.push(("advice-all".into(), r.rect));
        if r.clicked() {
            (did.fault, did.range) = (None, false);
        }
        for f in Fault::ALL {
            let n = told.alerts.iter().filter(|a| a.0 == f).count();
            if n == 0 && did.fault != Some(f) {
                continue;
            }
            let r = ui.selectable_label(did.fault == Some(f) && !did.range, format!("{} {n}", f.title()));
            marks.push((format!("advice-{f:?}"), r.rect));
            if r.clicked() {
                (did.fault, did.range) = (Some(f), false);
            }
        }
        let r = ui.selectable_label(did.range, "Thickness").on_hover_text("blue is thin, red thicker than allowed");
        marks.push(("advice-range".into(), r.rect));
        if r.clicked() {
            did.range = !did.range;
        }
    });
    egui::ScrollArea::vertical().id_salt("advice").max_height(170.0).show(ui, |ui| {
        for (i, (f, at, long, place)) in told.alerts.iter().filter(|a| did.fault.is_none_or(|f| f == a.0)).enumerate().take(200) {
            let r = ui.add(egui::Button::selectable(false, format!("{}: {at}", f.title())).wrap()).on_hover_text(*long);
            marks.push((format!("alert{i}"), r.rect));
            if r.clicked() {
                did.face = Some(*place);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::logic::{Run, sized};
    use super::*;

    /// A block of 60 is too thick for ABS and its sides stand upright: told, chosen by clicks,
    /// painted, and gone after the rule was changed; undo brings the rule back.
    #[test]
    fn advice_is_asked_for_read_and_followed_by_clicks() {
        let mut r = Run::new();
        r.a.apply(Command::AddFeature { name: None, kind: sized("60"), index: None });
        r.shown();
        r.a.run_tool("adviceana");
        let until = |r: &mut Run| {
            for _ in 0..600 {
                r.frame(vec![]);
                if r.a.found().is_some_and(|f| !f.advice.is_empty()) {
                    // the panel takes its size over some frames
                    (0..4).for_each(|_| r.frame(vec![]));
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            panic!("no answer: {:?}", r.a.ana.answer.as_ref().map(|a| a.1.is_ok()));
        };
        until(&mut r);
        let count = |r: &Run, f: Fault| r.a.advice_told().alerts.iter().filter(|a| a.0 == f).count();
        assert_eq!((count(&r, Fault::TooThick), count(&r, Fault::LittleDraft), count(&r, Fault::TooThin)), (6, 4, 0));
        let body = r.a.scene.as_ref().unwrap().bodies[0].id;
        let red = |r: &Run| {
            let s = r.a.scene.clone().unwrap();
            let v = r.a.ana_paint(body, &s.bodies[0].mesh, &[]).unwrap();
            v.iter().filter(|v| v.col == BAD).count() as f64 / v.len() as f64
        };
        assert_eq!(red(&r), 1.0);
        r.click("advice-LittleDraft");
        r.frame(vec![]);
        assert!(red(&r) > 0.3 && red(&r) < 0.99, "{} {:?} {}", red(&r), r.a.ana.fault, r.a.ana_key());
        r.click("alert0");
        assert!(matches!(&r.a.sel[..], [Sel::Face { body: b, name, hint }] if *b == body && !name.ends_with('z') && hint.dir.z.abs() < 1e-9), "{:?}", r.a.sel);
        // the rule: another plastic, then one of our own
        r.click("plastic-edit");
        r.frame(vec![]);
        r.frame(vec![]);
        let rule = r.a.ana.rule.as_mut().unwrap();
        (rule.name, rule.thickest, rule.draft) = ("Ours".into(), "100 mm".into(), "0 deg".into());
        r.frame(vec![]);
        r.frame(vec![]);
        r.click("plastic-use");
        r.shown();
        until(&mut r);
        assert_eq!(r.a.doc.plastic_rule.as_ref().unwrap().name, "Ours");
        assert!(r.a.advice_told().alerts.is_empty() && red(&r) == 0.0);
        r.key(egui::Key::Z, egui::Modifiers::COMMAND);
        r.shown();
        assert!(r.a.doc.plastic_rule.is_none());
    }
}
