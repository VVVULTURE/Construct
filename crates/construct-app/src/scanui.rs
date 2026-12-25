//! Compare Scan: a scanned or printed part, as a mesh, held against the model.

use super::*;
use construct_io::scan::{Answer, Ask, fineness};
use construct_mesh::TriMesh;
use construct_mesh::compare::Start;

const GOOD: [f32; 3] = [0.35, 0.72, 0.42];
const NOTHING: [f32; 3] = [0.36, 0.37, 0.40];
/// Too little and too much: where the tolerance ends, and at the end of the scale.
const UNDER: [[f32; 3]; 2] = [[0.45, 0.72, 0.92], [0.10, 0.22, 0.78]];
const OVER: [[f32; 3]; 2] = [[0.96, 0.82, 0.34], [0.82, 0.12, 0.12]];
/// The scale ends at so many tolerances.
const SCALE: f32 = 5.0;

#[derive(Clone)]
enum Source {
    File(String, Arc<TriMesh>),
    Body(BodyId),
}

pub(super) struct ScanUi {
    pub open: bool,
    model: Option<BodyId>,
    scan: Option<Source>,
    /// By itself, from where it is, or not at all.
    lay: usize,
    tolerance: f64,
    /// The body seen through beside the scan.
    both: bool,
    /// What was asked for last: its number, the state of the design, and the scan.
    asked: Option<(u64, u64, Arc<TriMesh>, Ask)>,
    number: u64,
    working: Option<std::sync::mpsc::Receiver<Result<Answer, String>>>,
    answer: Option<(u64, Result<Answer, String>)>,
    seen: Arc<Vec<Vtx>>,
}

impl Default for ScanUi {
    fn default() -> Self {
        ScanUi { open: false, model: None, scan: None, lay: 0, tolerance: 0.2, both: false, asked: None, number: 0, working: None, answer: None, seen: Default::default() }
    }
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0))
}

/// The colour of a place this far off.
fn colour(off: f32, tolerance: f32) -> [f32; 3] {
    let t = off / tolerance;
    if t.is_nan() {
        NOTHING
    } else if t.abs() <= 1.0 {
        GOOD
    } else {
        let [a, b] = if t > 0.0 { OVER } else { UNDER };
        mix(a, b, (t.abs() - 1.0) / (SCALE - 1.0))
    }
}

fn painted(a: &Answer) -> Vec<Vtx> {
    let (m, tol) = (&a.compared.mesh, a.ask.tolerance as f32);
    let mut out = Vec::with_capacity(m.indices.len());
    for t in m.indices.chunks_exact(3) {
        let p = [0, 1, 2].map(|k| glam::Vec3::from(m.positions[t[k] as usize]));
        let nrm = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero().to_array();
        out.extend([0, 1, 2].map(|k| Vtx { pos: p[k].to_array(), nrm, col: colour(a.compared.off[t[k] as usize], tol), fin: crate::gpu::NO_FINISH }));
    }
    out
}

impl App {
    fn is_mesh(&self, id: BodyId) -> bool {
        self.scene.as_ref().and_then(|s| s.body(id)).is_some_and(|b| matches!(b.kind, SceneBodyKind::Mesh))
    }

    /// Opens the window with what is selected: a mesh is the scan, a solid the model.
    pub(super) fn scan_open(&mut self) {
        let picked: Vec<BodyId> = self.sel_bodies();
        for b in picked {
            if self.is_mesh(b) { self.scan.scan = Some(Source::Body(b)) } else { self.scan.model = Some(b) }
        }
        let ids: Vec<BodyId> = self.scene.iter().flat_map(|s| s.bodies.iter()).filter(|b| b.visible).map(|b| b.id).collect();
        let there = |b: &BodyId| ids.contains(b);
        if !self.scan.model.as_ref().is_some_and(there) {
            self.scan.model = ids.iter().copied().find(|b| !self.is_mesh(*b));
        }
        if let Some(Source::Body(b)) = &self.scan.scan
            && !there(b)
        {
            self.scan.scan = None;
        }
        if self.scan.scan.is_none() {
            self.scan.scan = ids.iter().copied().find(|b| self.is_mesh(*b)).map(Source::Body);
        }
        self.scan.open = true;
    }

    pub(super) fn scan_file(&mut self, name: String, bytes: &[u8]) {
        match construct_mesh::read_any(&name, bytes) {
            Ok(m) if m.triangle_count() > 0 => self.scan.scan = Some(Source::File(name, Arc::new(m))),
            Ok(_) => self.error(format!("{name} has no triangles.")),
            Err(e) => self.error(format!("{name}: {e}")),
        }
    }

    fn scan_run(&mut self) {
        let (Some(body), Some(from)) = (self.scan.model, self.scan.scan.clone()) else { return };
        let mesh = match from {
            Source::File(_, m) => m,
            Source::Body(b) => {
                let Some(b) = self.scene.as_ref().and_then(|s| s.body(b)) else { return };
                Arc::new(TriMesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone() })
            }
        };
        let s = &mut self.scan;
        let ask = Ask { lay: [Some(Start::Anywhere), Some(Start::Near), None][s.lay.min(2)], tolerance: s.tolerance, far: None };
        s.number += 1;
        (s.asked, s.answer, s.working) = (Some((s.number, self.scene_rev, mesh, ask)), None, None);
        let number = s.number;
        self.worker.send(Job::Fine { number, doc: Box::new(self.shown_doc()), body, chord: fineness(ask.tolerance) });
    }

    /// The model came as fine as it was asked for: the rest is worked out beside the window.
    pub(super) fn scan_model(&mut self, number: u64, model: Result<TriMesh, String>) {
        let Some((_, rev, scan, ask)) = self.scan.asked.clone().filter(|a| a.0 == number) else { return };
        match model {
            Err(e) => self.scan.answer = Some((rev, Err(e))),
            Ok(m) => {
                let (tx, rx) = std::sync::mpsc::channel();
                self.scan.working = Some(rx);
                std::thread::spawn(move || {
                    let _ = tx.send(construct_io::scan::against(&m, &scan, ask));
                });
            }
        }
    }

    /// The answer, while it is about the design on screen and its window is open.
    fn scan_shown(&self) -> Option<&Answer> {
        let (rev, a) = self.scan.answer.as_ref()?;
        a.as_ref().ok().filter(|_| self.scan.open && *rev == self.scene_rev && self.sketch.is_none() && self.dialog.is_none())
    }

    /// Where the scan on show is.
    pub(super) fn scan_places(&self) -> &[[f32; 3]] {
        self.scan_shown().map_or(&[], |a| &a.compared.mesh.positions)
    }

    pub(super) fn scan_key(&self) -> (u64, bool, bool) {
        (self.scan.number, self.scan_shown().is_some(), self.scan.both)
    }

    /// Whether a body gives way to the scan in the view.
    pub(super) fn scan_hides(&self, body: BodyId) -> bool {
        self.scan_shown().is_some() && !(self.scan.both && self.scan.model == Some(body))
    }

    pub(super) fn scan_sees_through(&self, body: BodyId) -> bool {
        self.scan.both && self.scan.model == Some(body) && self.scan_shown().is_some()
    }

    pub(super) fn scan_draw(&self, tris: &mut Vec<Vtx>) {
        if self.scan_shown().is_some() {
            tris.extend_from_slice(&self.scan.seen);
        }
    }

    /// The scale of the colours, on the left of the canvas.
    pub(super) fn scan_scale(&self, painter: &egui::Painter) {
        let Some(a) = self.scan_shown() else { return };
        let bar = egui::Rect::from_min_size(self.viewport_rect.left_center() + egui::vec2(18.0, -110.0), egui::vec2(16.0, 220.0));
        const N: usize = 60;
        let paint = |c: [f32; 3]| {
            let [r, g, b] = c.map(|v| (v * 255.0) as u8);
            Color32::from_rgb(r, g, b)
        };
        for i in 0..N {
            let t = SCALE * (1.0 - 2.0 * (i as f32 + 0.5) / N as f32);
            let y = bar.min.y + bar.height() * i as f32 / N as f32;
            painter.rect_filled(egui::Rect::from_min_size(egui::pos2(bar.min.x, y), egui::vec2(bar.width(), bar.height() / N as f32 + 0.5)), 0.0, paint(colour(t, 1.0)));
        }
        let font = egui::FontId::proportional(12.0);
        painter.text(bar.left_top() + egui::vec2(0.0, -8.0), egui::Align2::LEFT_BOTTOM, "Off the model, mm", font.clone(), Color32::WHITE);
        for (t, more) in [(SCALE, " and more: too much"), (1.0, ""), (-1.0, ""), (-SCALE, " and more: too little")] {
            let v = t as f64 * a.ask.tolerance;
            let y = bar.center().y - bar.height() / 2.0 * t / SCALE;
            painter.text(egui::pos2(bar.max.x + 6.0, y), egui::Align2::LEFT_CENTER, format!("{v:+.2}{more}"), font.clone(), Color32::WHITE);
        }
    }

    pub(super) fn scan_window(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.scan.working {
            let got = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(_) => Some(Err("the comparison failed".into())),
            };
            if let Some(r) = got {
                self.scan.working = None;
                self.scan.seen = Arc::new(r.as_ref().map_or(vec![], painted));
                let rev = self.scan.asked.as_ref().map_or(0, |a| a.1);
                self.scan.answer = Some((rev, r));
                // (it may have come from far away)
                if self.scan_shown().is_some() {
                    self.fit();
                }
            }
        }
        if self.scan.asked.is_some() && self.scan.answer.is_none() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if !self.scan.open {
            return;
        }
        let bodies: Vec<(BodyId, String, bool)> = self.scene.iter().flat_map(|s| s.bodies.iter()).map(|b| (b.id, b.name.clone(), matches!(b.kind, SceneBodyKind::Mesh))).collect();
        let name = |id: BodyId| bodies.iter().find(|b| b.0 == id).map_or("(gone)".to_string(), |b| b.1.clone());
        let (mut open, mut run, mut browse) = (true, false, false);
        let mut marks: Vec<(String, egui::Rect)> = vec![];
        let state = self.scene_rev;
        let s = &mut self.scan;
        let at = self.viewport_rect.right_top() + egui::vec2(-390.0, 130.0);
        egui::Window::new("Compare Scan").open(&mut open).collapsible(false).resizable(false).default_pos(at).default_width(360.0).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.label(RichText::new("How far a scanned part is off its model.").weak());
            egui::Grid::new("scan-what").num_columns(2).show(ui, |ui| {
                ui.label("Model");
                let r = egui::ComboBox::from_id_salt("scan-model").width(220.0).selected_text(s.model.map_or("choose a body".into(), name)).show_ui(ui, |ui| {
                    for (id, n, _) in &bodies {
                        ui.selectable_value(&mut s.model, Some(*id), n);
                    }
                });
                marks.push(("scan-model".into(), r.response.rect));
                ui.end_row();
                ui.label("Scan");
                let shown = match &s.scan {
                    None => "choose a mesh".into(),
                    Some(Source::File(n, _)) => n.clone(),
                    Some(Source::Body(b)) => name(*b),
                };
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("scan-scan").width(150.0).selected_text(shown).show_ui(ui, |ui| {
                        for (id, n, _) in bodies.iter().filter(|b| b.2) {
                            if ui.selectable_label(matches!(&s.scan, Some(Source::Body(b)) if b == id), n).clicked() {
                                s.scan = Some(Source::Body(*id));
                            }
                        }
                    });
                    browse = ui.button("File…").on_hover_text("an STL, OBJ or 3MF file; it is only looked at and does not come into the design").clicked();
                });
                ui.end_row();
                ui.label("Lay it on");
                ui.horizontal(|ui| {
                    for (i, (l, tip)) in [
                        ("By itself", "however the scan is turned and wherever it lies"),
                        ("From where it is", "it lies about right already; for parts that look alike from several sides"),
                        ("Leave it", "it is measured where it is"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let r = ui.selectable_label(s.lay == i, l).on_hover_text(tip);
                        marks.push((format!("scan-lay-{i}"), r.rect));
                        if r.clicked() {
                            s.lay = i;
                        }
                    }
                });
                ui.end_row();
                ui.label("Good within");
                let r = ui.add(egui::DragValue::new(&mut s.tolerance).range(0.001..=100.0).speed(0.01).suffix(" mm"));
                marks.push(("scan-tolerance".into(), r.rect));
                ui.end_row();
            });
            let busy = s.asked.is_some() && s.answer.is_none();
            let same = matches!((&s.scan, s.model), (Some(Source::Body(b)), Some(m)) if *b == m);
            ui.horizontal(|ui| {
                let r = ui.add_enabled(!busy && !same && s.model.is_some() && s.scan.is_some(), egui::Button::new("Compare"));
                marks.push(("scan-run".into(), r.rect));
                run = r.clicked();
                if busy {
                    ui.spinner();
                }
            });
            if same {
                ui.label("The model and the scan are the same body.");
            }
            match &s.answer {
                Some((rev, _)) if *rev != state => {
                    ui.label("The design has changed since: compare again.");
                }
                Some((_, Err(e))) => {
                    ui.colored_label(Color32::from_rgb(240, 110, 90), e);
                }
                Some((_, Ok(a))) => {
                    ui.separator();
                    for l in a.words() {
                        ui.label(l);
                    }
                    let r = ui.checkbox(&mut s.both, "Show the model too, seen through");
                    marks.push(("scan-both".into(), r.rect));
                }
                None => {}
            }
        });
        self.scan.open = open;
        self.handle_rects.extend(marks);
        if browse
            && let Some(p) = rfd::FileDialog::new().add_filter("Mesh", &["stl", "obj", "3mf"]).pick_file()
        {
            match std::fs::read(&p) {
                Ok(b) => self.scan_file(p.file_name().unwrap_or_default().to_string_lossy().into_owned(), &b),
                Err(e) => self.error(format!("{}: {e}", p.display())),
            }
        }
        if run {
            self.scan_run();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use super::*;

    #[test]
    fn a_scan_is_compared_by_clicks() {
        let mut r = Run::new();
        r.size = egui::vec2(1600.0, 1000.0);
        r.add("20");
        r.shown();
        let b = &r.a.scene.as_ref().unwrap().bodies[0];
        let (id, m) = (b.id, TriMesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone() });
        // the same part a little too tall, turned over and lying elsewhere
        let top = m.positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
        let tall = |p: &[f32; 3]| [p[0], p[1], p[2] + if p[2] == top { 0.5 } else { 0.0 }];
        let turned = TriMesh { positions: m.positions.iter().map(|p| tall(p)).map(|p| [p[1] + 300.0, p[0], -p[2]]).collect(), indices: m.indices.clone() };
        let there = TriMesh { positions: m.positions.iter().map(tall).collect(), indices: m.indices.clone() };
        r.a.run_tool("scan");
        assert!(r.a.scan.open && r.a.scan.model == Some(id));
        r.a.scan_file("part.stl".into(), &construct_mesh::write_stl_binary(&turned, "t"));
        (0..4).for_each(|_| r.frame(vec![]));
        let compare = |r: &mut Run| {
            r.click("scan-run");
            r.frame(vec![]);
            let since = std::time::Instant::now();
            while r.a.scan.answer.is_none() {
                r.frame(vec![]);
                r.a.pump();
                assert!(since.elapsed().as_secs() < 60);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            r.frame(vec![]);
            let c = &r.a.scan_shown().expect("an answer").compared;
            (c.out.0, c.inside.0)
        };
        // laid on by itself it stands out at both ends, about half of it at each
        let (out, inside) = compare(&mut r);
        assert!((0.24..0.35).contains(&out) && inside > -0.03, "{out} {inside}");
        // lying in its place and left there, all of it at the top
        r.a.scan_file("part.stl".into(), &construct_mesh::write_stl_binary(&there, "t"));
        r.click("scan-lay-2");
        r.frame(vec![]);
        let (out, inside) = compare(&mut r);
        assert!((out - 0.5).abs() < 1e-5 && inside > -1e-5, "{out} {inside}");
        assert!(r.a.scan_hides(id) && !r.a.scan.seen.is_empty());
        // the view goes to where the part is
        assert!(r.a.cam.target.length() < 40.0 && r.a.cam.distance < 200.0, "{} {}", r.a.cam.target, r.a.cam.distance);
        r.click("scan-both");
        r.frame(vec![]);
        assert!(!r.a.scan_hides(id) && r.a.scan_sees_through(id));
        // a change of the design makes the answer an old one
        r.add("5");
        r.shown();
        assert!(r.a.scan_shown().is_none() && !r.a.scan_hides(id));
    }

    #[test]
    fn the_colours_tell_too_much_from_too_little() {
        assert_eq!((colour(0.1, 0.2), colour(-0.2, 0.2), colour(f32::NAN, 0.2)), (GOOD, GOOD, NOTHING));
        let same = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
        assert!(same(colour(3.0, 0.2), OVER[1]) && same(colour(-3.0, 0.2), UNDER[1]));
        assert!(colour(0.21, 0.2)[0] > 0.9 && colour(-0.21, 0.2)[2] > 0.9);
    }
}
