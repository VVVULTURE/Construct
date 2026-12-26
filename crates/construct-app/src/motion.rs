//! Motion Study: several joints moving on a timing of their own, played in the view and checked
//! for collisions on the way. The design itself stays as it is.

use super::*;
use construct_io::MotionStep;
use construct_model::motion::{Key, MotionStudy, Track, motions};
use construct_model::{JointMotion, params::Dim};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    #[default]
    Once,
    BackAndForth,
    Loop,
}

struct Check {
    rx: Receiver<Result<Vec<MotionStep>, String>>,
    done: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    steps: Vec<u32>,
    study: MotionStudy,
    /// The design it was started on, by its history's revision.
    rev: u64,
}

#[derive(Default)]
pub struct MotionUi {
    pub open: bool,
    /// What the design had when this was last read from it.
    from: Vec<MotionStudy>,
    /// The studies as they are being edited, and the one on show.
    all: Vec<MotionStudy>,
    at: usize,
    row: usize,
    /// The step the view shows.
    pub step: f64,
    /// Playing since, and from where.
    run: Option<(Instant, f64)>,
    mode: Mode,
    /// A point being moved along: its track and place in it.
    held: Option<(usize, usize)>,
    every: u32,
    gap: f64,
    check: Option<Check>,
    /// What a check found, for which study and which revision of the design.
    found: Option<(MotionStudy, Vec<Trouble>, u64)>,
    error: Option<String>,
    /// Whether the last view asked for was posed.
    posed: bool,
}

impl MotionUi {
    pub fn runs(&self) -> bool {
        self.run.is_some()
    }
}

/// Something wrong over a run of the steps that were checked.
#[derive(Debug, Clone, PartialEq)]
struct Trouble {
    text: String,
    from: u32,
    to: u32,
    /// The step to look at: where it is worst.
    at: u32,
}

/// One line for each pair of bodies, or message, and each run of checked steps it lasts for.
fn troubles(steps: &[u32], found: &[MotionStep], name: &dyn Fn(BodyId) -> String) -> Vec<Trouble> {
    // by what is wrong: from, to, where worst, and how bad
    let mut open: Vec<(String, u32, u32, u32, f64, bool)> = Vec::new();
    let mut out = Vec::new();
    let close = |o: (String, u32, u32, u32, f64, bool)| {
        let (what, from, to, at, much, clash) = o;
        let text = if clash && much > 0.0 { format!("{what} overlap, at most {much:.3} mm³") } else if clash { format!("{what} are {:.3} mm apart", -much) } else { what };
        Trouble { text, from, to, at }
    };
    for (k, s) in steps.iter().zip(found) {
        let mut now: Vec<(String, f64, bool)> = s.clashes.iter().map(|c| (format!("{} and {}", name(c.a), name(c.b)), if c.volume > 0.0 { c.volume } else { -c.distance }, true)).collect();
        now.extend(s.errors.iter().map(|e| (e.clone(), 0.0, false)));
        // a value in a message changes from step to step
        now.extend(s.warnings.iter().map(|w| (w.split(" (").next().unwrap_or(w).to_string(), 0.0, false)));
        let gone = |o: &(String, u32, u32, u32, f64, bool)| !now.iter().any(|n| n.0 == o.0);
        let (ended, still): (Vec<_>, Vec<_>) = open.into_iter().partition(gone);
        out.extend(ended.into_iter().map(close));
        open = still;
        for (what, much, clash) in now {
            match open.iter_mut().find(|o| o.0 == what) {
                Some(o) => {
                    o.2 = *k;
                    if much > o.4 {
                        (o.3, o.4) = (*k, much);
                    }
                }
                None => open.push((what, *k, *k, *k, much, clash)),
            }
        }
    }
    out.extend(open.into_iter().map(close));
    out.sort_by_key(|t| (t.from, t.to));
    out
}

/// Where a study is after `t` seconds from `start`, and whether it goes on.
fn step_after(m: &MotionStudy, mode: Mode, start: f64, t: f64) -> (f64, bool) {
    let n = f64::from(m.steps);
    let x = start + t / m.seconds * n;
    match mode {
        Mode::Once => (x.min(n), x < n),
        Mode::Loop => (x.rem_euclid(n), true),
        Mode::BackAndForth => {
            let y = x.rem_euclid(2.0 * n);
            (if y > n { 2.0 * n - y } else { y }, true)
        }
    }
}

impl App {
    fn study(&self) -> Option<&MotionStudy> {
        self.motion.all.get(self.motion.at)
    }

    /// Whether the view shows the study's joints rather than the design's.
    fn motion_shown(&self) -> bool {
        self.motion.open && self.play.is_none() && self.dialog.is_none() && self.sketch.is_none() && self.study().is_some_and(|m| !m.tracks.is_empty())
    }

    pub(super) fn pose_motion(&self, d: &mut Document) {
        if self.motion_shown()
            && let Some(m) = self.study()
        {
            // a point that cannot be read is said in the window
            let _ = m.pose(d, self.motion.step);
        }
    }

    /// The next place while it plays, once the last one is on screen.
    pub(super) fn motion_on(&mut self) {
        let Some((since, start)) = self.motion.run else { return };
        let Some((step, on)) = self.study().map(|m| step_after(m, self.motion.mode, start, since.elapsed().as_secs_f64())) else { return };
        self.motion.step = step;
        if !on {
            self.motion.run = None;
        }
        self.want += 1;
    }

    fn typed(&self, v: f64, m: JointMotion) -> String {
        let trim = |v: f64| {
            let t = format!("{v:.4}");
            let t = t.trim_end_matches('0').trim_end_matches('.');
            if t == "-0" { "0".to_string() } else { t.to_string() }
        };
        match m {
            JointMotion::Angle => format!("{} deg", trim(v.to_degrees())),
            JointMotion::Offset => format!("{} {}", trim(v / self.doc.units.factor()), self.doc.units.symbol()),
        }
    }

    /// A joint's motion from where it is now to the end of its range.
    fn new_track(&self, joint: FeatureId, motion: JointMotion, steps: u32) -> Option<Track> {
        let turns = motion == JointMotion::Angle;
        let (from, to, _) = self.joint_range(joint, turns)?;
        let Some(FeatureKind::Joint { angle, offset, .. }) = self.doc.feature(joint).map(|f| &f.kind) else { return None };
        let now = if turns { angle } else { offset };
        let first = if now.trim().is_empty() { self.typed(from, motion) } else { now.clone() };
        Some(Track { joint, motion, keys: vec![Key { step: 0, value: first }, Key { step: steps, value: self.typed(to, motion) }], smooth: false })
    }

    /// One joint's strip: its points over the steps. Returns whether something changed, and
    /// whether that is to be kept now.
    fn strip(&mut self, ui: &mut egui::Ui, m: &mut MotionStudy, i: usize, marks: &mut Vec<(String, egui::Rect)>) -> (bool, bool) {
        let ev = self.doc.params.evaluate(self.doc.units);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(200.0), 40.0), egui::Sense::click_and_drag());
        let p = ui.painter_at(rect.expand(6.0));
        let on = self.motion.row == i;
        p.rect_filled(rect, 4.0, if on { Color32::from_rgb(44, 50, 62) } else { Color32::from_rgb(30, 32, 38) });
        let area = rect.shrink2(egui::vec2(10.0, 9.0));
        let n = f64::from(m.steps);
        let x = |s: f64| area.left() + (s / n) as f32 * area.width();
        let read = |t: &Track| t.keys.iter().map(|k| ev.eval_field(&k.value, t.motion.dim()).unwrap_or(0.0)).collect::<Vec<_>>();
        let v = read(&m.tracks[i]);
        let (lo, hi) = v.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
        let y = |v: f64| if hi - lo > 1e-12 { area.bottom() - ((v - lo) / (hi - lo)) as f32 * area.height() } else { area.center().y };
        let pts: Vec<egui::Pos2> = m.tracks[i].keys.iter().zip(&v).map(|(k, v)| egui::pos2(x(f64::from(k.step)), y(*v))).collect();
        let mut line = if m.tracks[i].smooth {
            let (a, b) = (f64::from(m.tracks[i].keys[0].step), m.tracks[i].keys.last().map_or(0.0, |k| f64::from(k.step)));
            (0..=120).map(|q| a + (b - a) * f64::from(q) / 120.0).filter_map(|s| Some(egui::pos2(x(s), y(m.tracks[i].at(s, &ev).ok()?)))).collect()
        } else {
            pts.clone()
        };
        if let (Some(a), Some(b)) = (pts.first().copied(), pts.last().copied()) {
            line.insert(0, egui::pos2(area.left(), a.y));
            line.push(egui::pos2(area.right(), b.y));
        }
        p.line(line, egui::Stroke::new(1.5, Color32::from_rgb(110, 180, 255)));
        let now = x(self.motion.step);
        p.line_segment([egui::pos2(now, rect.top()), egui::pos2(now, rect.bottom())], egui::Stroke::new(1.0, Color32::from_rgb(255, 170, 60)));
        for (k, q) in pts.iter().enumerate() {
            p.circle(*q, 4.0, if self.motion.held == Some((i, k)) { Color32::from_rgb(255, 170, 60) } else { Color32::from_rgb(110, 180, 255) }, egui::Stroke::new(1.0, Color32::WHITE));
            marks.push((format!("motion-{i}-point{k}"), egui::Rect::from_center_size(*q, egui::vec2(6.0, 6.0))));
        }
        marks.push((format!("motion-strip{i}"), rect));
        let step_at = |q: egui::Pos2| (f64::from((q.x - area.left()) / area.width()) * n).round().clamp(0.0, n) as u32;
        let near = |q: egui::Pos2| pts.iter().position(|p| p.distance(q) < 8.0);
        let (mut changed, mut keep) = (false, false);
        if resp.drag_started() {
            self.motion.held = ui.input(|i| i.pointer.press_origin()).and_then(near).map(|k| (i, k));
            self.motion.row = i;
        }
        if let (Some((t, k)), Some(q)) = (self.motion.held, resp.interact_pointer_pos())
            && t == i
            && resp.dragged()
        {
            let keys = &mut m.tracks[i].keys;
            let least = if k == 0 { 0 } else { keys[k - 1].step + 1 };
            let most = keys.get(k + 1).map_or(m.steps, |n| n.step - 1);
            let to = step_at(q).clamp(least, most);
            if keys[k].step != to {
                (keys[k].step, changed) = (to, true);
            }
        }
        if resp.drag_stopped() && self.motion.held.take().is_some() {
            keep = true;
        }
        if resp.clicked()
            && let Some(q) = resp.interact_pointer_pos()
        {
            self.motion.row = i;
            let s = step_at(q);
            if near(q).is_none() && m.tracks[i].keys.iter().all(|k| k.step != s) {
                if let Ok(v) = m.tracks[i].at(f64::from(s), &ev) {
                    let at = m.tracks[i].keys.iter().position(|k| k.step > s).unwrap_or(m.tracks[i].keys.len());
                    let value = self.typed(v, m.tracks[i].motion);
                    m.tracks[i].keys.insert(at, Key { step: s, value });
                    (changed, keep) = (true, true);
                }
            }
            self.motion.run = None;
            self.motion.step = f64::from(s);
            self.want += 1;
        }
        resp.on_hover_text("Click to add a point there, drag a point along");
        (changed, keep)
    }

    pub(super) fn motion_window(&mut self, ctx: &egui::Context) {
        if self.motion.open && self.motion.from != self.doc.motions {
            self.motion.from = self.doc.motions.clone();
            self.motion.all = self.doc.motions.clone();
            self.motion.at = self.motion.at.min(self.motion.all.len().saturating_sub(1));
            self.motion.held = None;
        }
        let shown = self.motion_shown();
        if shown != self.motion.posed {
            self.motion.posed = shown;
            self.want += 1;
        }
        if !shown {
            self.motion.run = None;
        }
        if self.motion.every == 0 {
            self.motion.every = 5;
        }
        self.motion_checked();
        if !self.motion.open {
            return;
        }
        if self.motion.run.is_some() {
            ctx.request_repaint();
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.motion.run = None;
            }
        }
        let joints: Vec<(FeatureId, String, JointMotion)> = self.doc.active().iter().filter(|f| !f.suppressed).flat_map(|f| motions(&f.kind).iter().map(|m| (f.id, f.name.clone(), *m))).collect();
        let (mut open, mut marks) = (true, Vec::new());
        // whether the studies changed, and whether to give them to the design now
        let (mut changed, mut keep) = (false, false);
        let mut all = std::mem::take(&mut self.motion.all);
        egui::Window::new("Motion Study").default_pos([232.0, 330.0]).default_width(430.0).collapsible(false).open(&mut open).show(ctx, |ui| {
            ui.horizontal(|ui| {
                if all.len() > 1 {
                    let r = egui::ComboBox::from_id_salt("motion-which").selected_text(all.get(self.motion.at).map_or("", |m| m.name.as_str())).show_ui(ui, |ui| {
                        for (i, m) in all.iter().enumerate() {
                            if ui.selectable_label(i == self.motion.at, &m.name).clicked() {
                                (self.motion.at, self.motion.row, self.motion.run, self.motion.step) = (i, 0, None, 0.0);
                                self.want += 1;
                            }
                        }
                    });
                    marks.push(("motion-which".into(), r.response.rect));
                }
                let new = ui.button("New");
                marks.push(("motion-new".into(), new.rect));
                if new.clicked() {
                    let name = (1..).map(|n| format!("Motion {n}")).find(|n| !all.iter().any(|m| m.name.trim().eq_ignore_ascii_case(n))).expect("some number is free");
                    all.push(MotionStudy { name, steps: 100, seconds: 4.0, tracks: vec![] });
                    (self.motion.at, self.motion.row, self.motion.run, self.motion.step) = (all.len() - 1, 0, None, 0.0);
                    (changed, keep) = (true, true);
                }
                if !all.is_empty() {
                    let del = ui.button("Delete");
                    marks.push(("motion-delete".into(), del.rect));
                    if del.clicked() {
                        all.remove(self.motion.at);
                        (self.motion.at, self.motion.run) = (self.motion.at.saturating_sub(1), None);
                        (changed, keep) = (true, true);
                    }
                }
            });
            let Some(mut m) = all.get(self.motion.at).cloned() else {
                ui.label("Move several joints together, each on its own timing, and see where parts collide.");
                if joints.is_empty() {
                    ui.colored_label(Color32::from_rgb(255, 190, 90), "The design has no joint that moves yet: add one with Joint.");
                }
                return;
            };
            ui.horizontal(|ui| {
                ui.label("Name");
                let r = ui.add(egui::TextEdit::singleline(&mut m.name).desired_width(140.0));
                marks.push(("motion-name".into(), r.rect));
                changed |= r.changed();
                keep |= r.lost_focus();
                ui.label("Steps");
                let last = m.tracks.iter().flat_map(|t| &t.keys).map(|k| k.step).max().unwrap_or(0).max(1);
                let s = ui.add(egui::DragValue::new(&mut m.steps).range(last..=MotionStudy::MOST)).on_hover_text("Not fewer than the last point is at");
                marks.push(("motion-steps".into(), s.rect));
                ui.label("in");
                let t = ui.add(egui::DragValue::new(&mut m.seconds).range(0.1..=3600.0).speed(0.05).max_decimals(2).suffix(" s"));
                marks.push(("motion-seconds".into(), t.rect));
                for r in [&s, &t] {
                    changed |= r.changed();
                    keep |= r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus());
                }
            });
            ui.separator();
            let mut gone = None;
            let ev = self.doc.params.evaluate(self.doc.units);
            for i in 0..m.tracks.len() {
                ui.horizontal(|ui| {
                    let t = &m.tracks[i];
                    let name = self.doc.feature(t.joint).map_or("?", |f| f.name.as_str());
                    let r = ui.selectable_label(self.motion.row == i, format!("{name} {}", if t.motion == JointMotion::Angle { "turns" } else { "slides" }));
                    marks.push((format!("motion-row{i}"), r.rect));
                    match t.at(self.motion.step, &ev) {
                        Ok(v) => ui.label(RichText::new(self.typed(v, t.motion)).weak()),
                        Err(e) => ui.colored_label(Color32::from_rgb(255, 110, 90), e),
                    };
                    if r.clicked() {
                        self.motion.row = i;
                    }
                    let x = ui.small_button("×").on_hover_text("Leave this joint out");
                    marks.push((format!("motion-drop{i}"), x.rect));
                    if x.clicked() {
                        gone = Some(i);
                    }
                });
                let (c, k) = self.strip(ui, &mut m, i, &mut marks);
                changed |= c;
                keep |= k;
            }
            if let Some(i) = gone {
                m.tracks.remove(i);
                (changed, keep) = (true, true);
            }
            let left: Vec<_> = joints.iter().filter(|j| !m.tracks.iter().any(|t| t.joint == j.0 && t.motion == j.2)).collect();
            if !left.is_empty() {
                let r = ui.menu_button("Add joint", |ui| {
                    for (id, name, motion) in &left {
                        let r = ui.button(format!("{name} {}", if *motion == JointMotion::Angle { "turns" } else { "slides" }));
                        marks.push((format!("motion-add-{name}-{motion:?}"), r.rect));
                        if r.clicked() {
                            if let Some(t) = self.new_track(*id, *motion, m.steps) {
                                m.tracks.push(t);
                                self.motion.row = m.tracks.len() - 1;
                                (changed, keep) = (true, true);
                            }
                            ui.close();
                        }
                    }
                });
                marks.push(("motion-add".into(), r.response.rect));
            } else if m.tracks.is_empty() {
                ui.colored_label(Color32::from_rgb(255, 190, 90), "The design has no joint that moves of itself: add one with Joint.");
            }
            let steps = m.steps;
            if let Some(t) = m.tracks.get_mut(self.motion.row) {
                let mut drop = None;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Points").strong()).on_hover_text("It moves evenly from one point to the next, and rests before the first and after the last");
                    let r = ui.checkbox(&mut t.smooth, "Smooth starts and stops").on_hover_text("It gathers speed and slows down, and is at rest at the first point, the last, and where it turns back");
                    marks.push(("motion-smooth".into(), r.rect));
                    if r.changed() {
                        (changed, keep) = (true, true);
                    }
                });
                egui::ScrollArea::vertical().id_salt("motion-points").max_height(130.0).show(ui, |ui| {
                    egui::Grid::new("motion-points").num_columns(4).show(ui, |ui| {
                        for k in 0..t.keys.len() {
                            let least = if k == 0 { 0 } else { t.keys[k - 1].step + 1 };
                            let most = t.keys.get(k + 1).map_or(steps, |n| n.step - 1);
                            let r = ui.add(egui::DragValue::new(&mut t.keys[k].step).range(least..=most).prefix("step "));
                            marks.push((format!("motion-step{k}"), r.rect));
                            changed |= r.changed();
                            keep |= r.drag_stopped() || r.lost_focus();
                            let v = ui.add_sized([130.0, 20.0], egui::TextEdit::singleline(&mut t.keys[k].value));
                            marks.push((format!("motion-value{k}"), v.rect));
                            changed |= v.changed();
                            keep |= v.lost_focus();
                            match ev.eval_field(&t.keys[k].value, t.motion.dim()) {
                                Ok(v) => ui.label(RichText::new(if t.motion.dim() == Dim::ANGLE { format!("= {:.3}°", v.to_degrees()) } else { format!("= {}", sketcher::fmt_len(v)) }).weak()),
                                Err(e) => ui.colored_label(Color32::from_rgb(255, 110, 90), "!").on_hover_text(e.to_string()),
                            };
                            let x = ui.add_enabled(t.keys.len() > 1, egui::Button::new("×").small());
                            marks.push((format!("motion-point-drop{k}"), x.rect));
                            if x.clicked() {
                                drop = Some(k);
                            }
                            ui.end_row();
                        }
                    });
                });
                if let Some(k) = drop {
                    t.keys.remove(k);
                    (changed, keep) = (true, true);
                }
            }
            if !m.tracks.is_empty() {
                ui.separator();
                self.motion_player(ui, &m, &mut marks);
                ui.separator();
                self.motion_check(ui, &m, &mut marks);
            }
            if changed {
                self.want += 1;
            }
            all[self.motion.at] = m;
        });
        self.motion.all = all;
        self.motion.open = open;
        if !open {
            self.want += 1;
            self.motion.posed = false;
        }
        // half-typed things wait; what cannot be kept is said and stays in the window
        if keep || !open {
            if self.motion.all != self.doc.motions {
                let named: Vec<MotionStudy> = self.motion.all.iter().map(|m| MotionStudy { name: m.name.trim().into(), ..m.clone() }).collect();
                match construct_model::motion::check_motions(&named, &self.doc) {
                    Ok(()) => {
                        self.motion.error = None;
                        self.motion.from = named.clone();
                        self.motion.all = named.clone();
                        if named != self.doc.motions {
                            self.apply(Command::SetMotions { motions: named });
                        }
                    }
                    Err(e) if open => self.motion.error = Some(e),
                    Err(e) => self.error(format!("The motion study was not kept: {e}")),
                }
            } else {
                self.motion.error = None;
            }
        }
        if !open {
            // next time it starts from what the design has
            self.motion.from = vec![];
            self.motion.all = vec![];
            self.motion.error = None;
        }
        self.mark_handles(marks);
    }

    fn motion_player(&mut self, ui: &mut egui::Ui, m: &MotionStudy, marks: &mut Vec<(String, egui::Rect)>) {
        ui.horizontal(|ui| {
            let on = self.motion.run.is_some();
            let b = ui.button(if on { "Stop" } else { "Play" });
            marks.push(("motion-play".into(), b.rect));
            if b.clicked() {
                // one of the two moves the view
                self.stop_joint();
                self.motion.run = if on {
                    None
                } else {
                    let start = if self.motion.step >= f64::from(m.steps) { 0.0 } else { self.motion.step };
                    Some((Instant::now(), start))
                };
                self.want += 1;
            }
            for (k, key, text) in [(Mode::Once, "once", "Once"), (Mode::BackAndForth, "back", "Back and forth"), (Mode::Loop, "loop", "Loop")] {
                let r = ui.selectable_label(self.motion.mode == k, text);
                marks.push((format!("motion-{key}"), r.rect));
                if r.clicked() && self.motion.mode != k {
                    self.motion.mode = k;
                    if on {
                        self.motion.run = Some((Instant::now(), self.motion.step));
                    }
                }
            }
            // a slider of whole steps would take what lies between them for a change by hand
            let mut s = self.motion.step.round();
            let r = ui.add(egui::Slider::new(&mut s, 0.0..=f64::from(m.steps)).step_by(1.0).fixed_decimals(0).text("step"));
            marks.push(("motion-slider".into(), r.rect));
            if r.changed() {
                (self.motion.step, self.motion.run) = (s, None);
                self.want += 1;
            }
        });
        if let Some(e) = &self.motion.error {
            ui.colored_label(Color32::from_rgb(255, 110, 90), e);
        }
    }

    fn motion_check(&mut self, ui: &mut egui::Ui, m: &MotionStudy, marks: &mut Vec<(String, egui::Rect)>) {
        ui.horizontal(|ui| {
            ui.label("Every");
            let r = ui.add(egui::DragValue::new(&mut self.motion.every).range(1..=m.steps.max(1)).suffix(" steps"));
            marks.push(("motion-every".into(), r.rect));
            ui.label("Smallest gap");
            let r = ui.add(egui::DragValue::new(&mut self.motion.gap).range(0.0..=100.0).speed(0.1).suffix(" mm")).on_hover_text("0 finds only overlaps");
            marks.push(("motion-gap".into(), r.rect));
            if let Some(c) = &self.motion.check {
                ui.add(egui::ProgressBar::new(c.done.load(Relaxed) as f32 / c.steps.len() as f32).desired_width(90.0));
                let r = ui.button("Stop checking");
                marks.push(("motion-check".into(), r.rect));
                if r.clicked() {
                    c.stop.store(true, Relaxed);
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            } else {
                let r = ui.button("Check for collisions");
                marks.push(("motion-check".into(), r.rect));
                if r.clicked() {
                    self.start_motion_check(m);
                }
            }
        });
        let Some((of, found, rev)) = self.motion.found.clone() else { return };
        if of.tracks != m.tracks || of.steps != m.steps || rev != self.hist.revision {
            ui.label(RichText::new("The study or the design changed since it was checked.").weak());
        }
        if found.is_empty() {
            ui.colored_label(Color32::from_rgb(120, 210, 130), "Nothing collides at the steps checked.");
        }
        egui::ScrollArea::vertical().id_salt("motion-found").max_height(110.0).show(ui, |ui| {
            for (i, t) in found.iter().enumerate() {
                let when = if t.from == t.to { format!("Step {}", t.from) } else { format!("Steps {} to {}", t.from, t.to) };
                let r = ui.selectable_label(false, format!("{when}: {}", t.text)).on_hover_text("Click to see it");
                marks.push((format!("motion-found{i}"), r.rect));
                if r.clicked() {
                    (self.motion.step, self.motion.run) = (f64::from(t.at), None);
                    self.want += 1;
                }
            }
        });
    }

    fn start_motion_check(&mut self, m: &MotionStudy) {
        let (tx, rx) = channel();
        let (done, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let (doc, study, every, gap) = (self.doc.clone(), m.clone(), self.motion.every, self.motion.gap);
        let steps = construct_io::study_steps(&study, every);
        self.motion.check = Some(Check { rx, done: done.clone(), stop: stop.clone(), steps, study: study.clone(), rev: self.hist.revision });
        self.motion.found = None;
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
                construct_io::wire_engine(&mut e);
                construct_io::play_study(&mut e, &doc, &study, every, gap, &mut |n| {
                    done.store(n, Relaxed);
                    !stop.load(Relaxed)
                })
            }));
            let _ = tx.send(r.unwrap_or_else(|_| Err("the geometry kernel failed".into())));
        });
    }

    fn motion_checked(&mut self) {
        let Some(r) = self.motion.check.as_ref().and_then(|c| c.rx.try_recv().ok()) else { return };
        let Some(c) = self.motion.check.take() else { return };
        match r {
            Ok(v) => {
                let mut steps = c.steps;
                if v.len() < steps.len() {
                    steps.truncate(v.len());
                    self.info(format!("Stopped after step {}.", steps.last().copied().unwrap_or(0)));
                }
                let name = |b: BodyId| self.scene.as_ref().and_then(|s| s.body(b)).map_or_else(|| b.to_string(), |b| b.name.clone());
                let t = troubles(&steps, &v, &name);
                self.motion.found = Some((c.study, t, c.rev));
            }
            Err(e) => self.error(e),
        }
    }

    pub(super) fn motion_report(&self) {
        let u = &self.motion;
        println!("motion: open {} step {:.0} playing {} {:?} kept {:?} found {:?} error {:?}", u.open, u.step, u.run.is_some(), u.mode, self.doc.motions.iter().map(|m| (&m.name, m.steps, m.tracks.iter().map(|t| (t.joint.0, t.motion, t.keys.iter().map(|k| format!("{}: {}", k.step, k.value)).collect::<Vec<_>>())).collect::<Vec<_>>())).collect::<Vec<_>>(), u.found.as_ref().map(|f| &f.1), u.error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::logic::Run;
    use construct_model::engine::Interference;

    #[test]
    fn what_goes_wrong_is_told_once() {
        let hit = |v: f64, d: f64| Interference { a: BodyId(FeatureId(1), 0), b: BodyId(FeatureId(2), 0), volume: v, distance: d, points: Default::default() };
        let st = |clashes, warnings: &[&str]| MotionStep { value: String::new(), clashes, errors: vec![], warnings: warnings.iter().map(|s| s.to_string()).collect() };
        let found = [st(vec![], &[]), st(vec![hit(5.0, 0.0)], &["J: held at its limit (3.0)"]), st(vec![hit(9.0, 0.0)], &["J: held at its limit (4.0)"]), st(vec![], &[]), st(vec![hit(0.0, 1.5)], &[])];
        let t = troubles(&[0, 5, 10, 15, 17], &found, &|b| format!("b{}", b.0.0));
        let t: Vec<_> = t.iter().map(|t| (t.text.as_str(), t.from, t.to, t.at)).collect();
        assert_eq!(t, [("b1 and b2 overlap, at most 9.000 mm³", 5, 10, 10), ("J: held at its limit", 5, 10, 5), ("b1 and b2 are 1.500 mm apart", 17, 17, 17)]);
    }

    #[test]
    fn it_plays_once_round_or_back() {
        let m = MotionStudy { name: "m".into(), steps: 100, seconds: 4.0, tracks: vec![] };
        assert_eq!(step_after(&m, Mode::Once, 0.0, 1.0), (25.0, true));
        assert_eq!(step_after(&m, Mode::Once, 50.0, 3.0), (100.0, false));
        assert_eq!(step_after(&m, Mode::Loop, 50.0, 3.0), (25.0, true));
        assert_eq!(step_after(&m, Mode::BackAndForth, 0.0, 5.0), (75.0, true));
        assert_eq!(step_after(&m, Mode::BackAndForth, 0.0, 9.0), (25.0, true));
    }

    /// Three bars and the ground: the chain is closed by the tool and two clicks on the rims that are to meet, and then the
    /// rocker's joint is played: the crank turns, and the rocker with it.
    #[test]
    fn a_linkage_is_closed_by_clicks_and_played() {
        let mut r = Run::new();
        let bar = |r: &mut Run, at: [f64; 3], long: f64| {
            let mut s = Sketch2d::default();
            s.add_rectangle([-5.0, -5.0], [long + 5.0, 5.0]);
            for x in [0.0, long] {
                s.add_circle([x, 0.0], 2.0);
            }
            let fr = construct_geom::Frame3 { origin: DVec3::from(at), ..construct_geom::Frame3::WORLD };
            let sk = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Fixed(fr), sketch: s, projected: vec![] }, index: None }).unwrap().feature.unwrap();
            BodyId(r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("4".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None }, index: None }).unwrap().feature.unwrap(), 0)
        };
        let crank = bar(&mut r, [0.0, 0.0, 0.0], 20.0);
        let rod = bar(&mut r, [20.0, 0.0, 4.0], 50.0);
        let rocker = bar(&mut r, [60.0, 0.0, 0.0], 40.0);
        r.shown();
        let point = |x: f64| JointOrigin::Point([format!("{x}"), "0".into(), "0".into()]);
        let rim = |r: &Run, b: BodyId, near: DVec3| {
            let s = r.a.scene.as_ref().unwrap().body(b).unwrap();
            let far = |l: &[[f32; 3]]| l.iter().map(|p| (DVec3::from(p.map(f64::from)).distance(near) - 2.0).abs()).fold(0.0, f64::max);
            let i = (0..s.edge_names.len()).find(|i| far(&s.mesh.edges[*i].1) < 0.01).unwrap();
            JointOrigin::Circle(EdgeRef { body: b, name: s.edge_names[i].clone(), hint: None })
        };
        let joint = |moving, target, angle: &str, rest: &str| FeatureKind::Joint { moving, on_moving: point(0.0), target, kind: JointKind::Revolute, angle: angle.into(), offset: String::new(), slide: Default::default(), tilt: String::new(), flip: false, limits: JointLimits { rest: [rest.into(), String::new()], ..Default::default() }, link: None, as_built: true, along: None };
        let on = rim(&r, crank, DVec3::new(20.0, 0.0, 4.0));
        let add = |r: &mut Run, kind| r.a.apply(Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
        let drive = add(&mut r, joint(crank, point(0.0), "0", ""));
        add(&mut r, joint(rod, on, "", ""));
        let follow = add(&mut r, joint(rocker, point(60.0), "", "90 deg"));
        r.shown();
        assert_eq!(construct_model::mechanism::driver(&r.a.doc, follow), None, "nothing is closed yet");
        // the tool, and the two rims from above: the rod's far one, and the rocker's, which stands up at its rest
        r.a.sel.clear();
        r.a.run_tool("closeloop");
        r.shown();
        (r.a.cam.target, r.a.cam.distance) = (DVec3::new(55.0, 20.0, 0.0), 200.0);
        (0..3).for_each(|_| r.frame(vec![]));
        r.click_on(DVec3::new(70.0 + 2.0 * 0.6, 2.0 * 0.8, 8.0));
        r.shown();
        r.frame(vec![]);
        assert!(matches!(&r.a.dialog, Some(Dialog { kind: FeatureKind::CloseLoop { a: JointOrigin::On(_), .. }, field: Field::JointB, .. })), "{:?}", r.a.dialog.as_ref().map(|d| &d.kind));
        r.click_on(DVec3::new(60.0 + 2.0 * 0.6, 40.0 + 2.0 * 0.8, 4.0));
        r.shown();
        r.frame(vec![]);
        assert!(matches!(&r.a.dialog, Some(Dialog { kind: FeatureKind::CloseLoop { b: JointOrigin::On(_), .. }, .. })), "{:?}", r.a.dialog.as_ref().map(|d| &d.kind));
        r.key(egui::Key::Enter, Default::default());
        r.shown();
        assert!(r.a.dialog.is_none() && r.a.scene.as_ref().unwrap().errors() == 0, "{:?}", r.a.scene.as_ref().unwrap().status);
        // the far hole of the rocker is as far from the crank's end as the rod is long
        let end = |r: &Run, b: BodyId| {
            let m = &r.a.scene.as_ref().unwrap().body(b).unwrap().mesh;
            m.positions.iter().map(|p| DVec3::from(p.map(f64::from))).fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), p| (a.min(p), b.max(p)))
        };
        assert_eq!(construct_model::mechanism::driver(&r.a.doc, follow), Some(drive));
        r.a.play_joint(follow);
        assert_eq!(r.a.play.as_ref().map(|p| p.joint), Some(drive));
        let was = end(&r, rocker);
        let far = |r: &Run| end(r, rocker).0.distance(was.0) + end(r, rocker).1.distance(was.1);
        let since = std::time::Instant::now();
        while far(&r) < 5.0 {
            assert!(since.elapsed().as_secs() < 60, "{}", far(&r));
            r.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(5));
            assert_eq!(r.a.scene.as_ref().unwrap().errors(), 0, "{:?}", r.a.scene.as_ref().unwrap().status);
        }
        r.a.stop_joint();
        r.shown();
        assert!(far(&r) < 1e-4);
    }
}
