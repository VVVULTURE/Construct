//! The Inspect analyses: their panel at the bottom left of the canvas, and what they paint. The
//! kernel's thread works out combs, isocurves, tool radii and reach; until it answers for the
//! model on screen, nothing of them is shown.

use super::*;
use construct_io::analysis::{Ask, Comb, Found};

#[derive(Default)]
pub(crate) struct AnaUi {
    pub comb: bool,
    pub iso: bool,
    /// What the combs and isocurves are on: what was selected last.
    edges: Vec<(BodyId, String)>,
    faces: Vec<(BodyId, String)>,
    /// A side taken from a face, instead of an axis.
    from: Option<DVec3>,
    asked: Option<(Ask, u64)>,
    number: u64,
    /// The answer and the state of the design it is for.
    answer: Option<(u64, Result<Arc<Found>, String>)>,
    paint: std::cell::RefCell<std::collections::HashMap<BodyId, (u64, Arc<Vec<Vtx>>)>>,
}

const GOOD: [f32; 3] = [0.24, 0.72, 0.34];
const SMALLER: [f32; 3] = [0.98, 0.80, 0.20];
const BAD: [f32; 3] = [0.90, 0.24, 0.21];
const TOOTH: [f32; 3] = [0.95, 0.35, 0.85];
const ISO: [f32; 3] = [0.10, 0.85, 0.95];

fn vtx(pos: DVec3, nrm: DVec3, col: [f32; 3]) -> Vtx {
    Vtx { pos: pos.as_vec3().to_array(), nrm: nrm.as_vec3().to_array(), fin: crate::gpu::NO_FINISH, col }
}

/// The sharpest bend of some combs, in 1/mm.
fn sharpest<'a>(c: impl Iterator<Item = &'a Comb>) -> f64 {
    c.flatten().map(|t| t.1.length()).fold(0.0, f64::max)
}

impl App {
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
        48usize.div_ceil(self.ui_cfg.comb_teeth.clamp(2, 100) as usize - 1)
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
            line_teeth: (teeth - 1) * self.iso_steps() + 1,
            inside: u.analysis == 4,
            reach: (u.analysis == 5).then(|| self.reach_from()),
        };
        if ask.edges.is_empty() && ask.faces.is_empty() && !ask.inside && ask.reach.is_none() {
            (self.ana.asked, self.ana.answer) = (None, None);
            self.ana.number += 1;
            return;
        }
        // the scene on screen must be the one asked about; a playing joint moves on at once
        let state = self.scene_rev;
        if self.want != state || self.play.is_some() || self.ana.asked.as_ref().is_some_and(|a| a.0 == ask && a.1 == state) {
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
        format!("{f:?} {} {} {} {} {} {} {} {} {}", u.analysis, u.tool_max, u.tool_min, u.tool_sharp, u.comb_size, u.iso_combs, u.comb_teeth, self.ana.comb, self.ana.iso)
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
        let found = self.found().filter(|_| matches!(u.analysis, 4 | 5))?;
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
        let mut teeth = |combs: &[Comb], every: usize| {
            let most = sharpest(combs.iter());
            if most < 1e-9 {
                return;
            }
            let long = size * u.comb_size as f64 / 100.0 / most;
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
            teeth(&f.edges, 1);
        }
        if self.ana.iso {
            if u.iso_combs {
                teeth(&f.lines, self.iso_steps());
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
        if a == 0 && !self.ana.comb && !self.ana.iso {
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
        egui::Area::new(ui.scope_id().with("analysis")).pivot(egui::Align2::LEFT_BOTTOM).fixed_pos(rect.left_bottom() + egui::vec2(12.0, -12.0)).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(250.0);
                let head = |ui: &mut egui::Ui, title: &str, marks: &mut Vec<(String, egui::Rect)>| {
                    let mut off = false;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let r = ui.small_button("Close");
                            marks.push((format!("close-{title}"), r.rect));
                            off = r.clicked();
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
                match a {
                    1 => {
                        if head(ui, "Draft Analysis", &mut marks) {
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
                        if head(ui, "Curvature Map Analysis", &mut marks) {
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
                        if head(ui, "Environment Map Analysis", &mut marks) {
                            cfg.analysis = 0;
                            save = true;
                        }
                        small(ui, "Bodies are mirrors in a lined room. Lines that run on without a kink across an edge show a smooth join.");
                    }
                    4 => {
                        if head(ui, "Minimum Radius Analysis", &mut marks) {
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
                        if head(ui, "Accessibility Analysis", &mut marks) {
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
                let teeth = |ui: &mut egui::Ui, cfg: &mut crate::workspace::UiSettings, id: &str, marks: &mut Vec<(String, egui::Rect)>| {
                    let mut c = false;
                    ui.horizontal(|ui| {
                        ui.label("Teeth");
                        let r = ui.add(egui::DragValue::new(&mut cfg.comb_teeth).range(2..=100).speed(0.3));
                        marks.push((format!("{id}-teeth"), r.rect));
                        ui.label("Tallest").on_hover_text("The tallest tooth, as a part of the model's size");
                        let t = ui.add(egui::DragValue::new(&mut cfg.comb_size).range(0.1..=100.0).speed(0.2).suffix(" %"));
                        marks.push((format!("{id}-size"), t.rect));
                        c = r.changed() || t.changed();
                    });
                    c
                };
                if ana.0 {
                    if head(ui, "Curvature Comb Analysis", &mut marks) {
                        ana.0 = false;
                    }
                    if edges == 0 {
                        ui.label("Click edges on the model");
                    } else {
                        ui.label(match &bends {
                            Some((r, true, ..)) => format!("Edges: {edges}, tightest radius {r}"),
                            Some(_) => format!("Edges: {edges}, straight"),
                            None => wait.clone(),
                        });
                    }
                    save |= teeth(ui, &mut cfg, "comb", &mut marks);
                }
                if ana.1 {
                    if head(ui, "Isocurve Analysis", &mut marks) {
                        ana.1 = false;
                    }
                    if faces == 0 {
                        ui.label("Click faces or bodies on the model");
                    } else {
                        ui.label(match &bends {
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
                        save |= teeth(ui, &mut cfg, "iso", &mut marks);
                    }
                }
                for n in found.iter().flat_map(|f| &f.notes).take(3) {
                    ui.colored_label(Color32::from_rgb(240, 170, 80), n);
                }
            });
        });
        self.mark_handles(marks);
        self.ui_cfg = cfg;
        (self.ana.comb, self.ana.iso, self.ana.from) = ana;
        if save {
            self.save_ui();
        }
    }

    /// What the analyses show, for scripted runs.
    pub(super) fn print_analysis(&self) {
        let Some(f) = self.found() else { return };
        let long = |c: &[Comb]| c.iter().map(|c| c.windows(2).map(|w| (w[1].0 - w[0].0).length()).sum::<f64>()).sum::<f64>();
        println!("analysis: {} edges {} teeth {} bend {:.6} lines {} long {:.3} bend {:.6} tight {:?} sharp {:?} reach {:?} notes {:?}", self.ui_cfg.analysis, f.edges.len(), f.edges.iter().map(Vec::len).sum::<usize>(), sharpest(f.edges.iter()), f.lines.len(), long(&f.lines), sharpest(f.lines.iter()), f.inside.iter().map(|i| i.tightest.map(|t| (t * 1e4).round() / 1e4)).collect::<Vec<_>>(), f.inside.iter().map(|i| i.sharp.len()).collect::<Vec<_>>(), f.reach.iter().map(|r| r.faces.iter().fold((0.0, 0.0), |s, f| (s.0 + f.0, s.1 + f.1))).map(|(a, b)| format!("{b:.1}/{a:.1}")).collect::<Vec<_>>(), f.notes);
    }
}
