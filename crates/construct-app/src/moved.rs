//! A study's part drawn as it moves, the shape it buckles in, and the load against how far it moves.

use super::sim::{mark, neat};
use super::*;
use construct_fea::{Field, Moves, Path as Way, Times};
use crate::gpu::Vtx;

/// How the movement is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub(super) enum As {
    #[default]
    Not,
    True,
    Larger,
}

#[derive(Default)]
pub(super) struct MovedUi {
    pub how: As,
    /// How many times larger, as typed; empty for a fitting one.
    times: String,
    /// Swinging to and fro since then.
    swing: Option<std::time::Instant>,
    /// The shape the part buckles in, its largest movement being 1.
    pub buckled: Option<Arc<Moves>>,
    /// Shapes it swings in by itself and how often a second, and which is picked.
    pub swings: Vec<(f64, Arc<Moves>)>,
    pub picked: Option<usize>,
    /// Turns a second of a motor or the like, as typed.
    motor: String,
    /// What the shapes were worked out for.
    pub shape_of: Option<(StressStudy, u64)>,
    /// That shape is on show in the place of the stress study's result.
    pub show_buckled: bool,
    /// The moment on show of a study in time, and since when and where from it plays.
    pub moment: usize,
    plays: Option<(std::time::Instant, usize)>,
    /// The result's number, the moment, and the part then.
    #[allow(clippy::type_complexity)]
    then: std::cell::RefCell<Option<((u64, usize), Arc<Vec<Field>>, Arc<Moves>)>>,
    /// How far each corner of the painted part moves, and what for.
    #[allow(clippy::type_complexity)]
    kept: std::cell::RefCell<Option<((u64, u64), Arc<Vec<DVec3>>)>>,
}

/// The round number (1, 2 or 5 and noughts) by which `most` comes nearest below a tenth of `size`; never under 1.
pub(super) fn fitting(most: f64, size: f64) -> f64 {
    let f = 0.1 * size / most;
    if !(f.is_finite() && f > 1.0) {
        return 1.0;
    }
    let ten = 10f64.powf(f.log10().floor());
    // (a hair, as 2 / 1 can come out as 1.9999)
    [5.0, 2.0, 1.0].into_iter().find(|k| k * ten <= f * 1.000_001).unwrap_or(1.0) * ten
}

/// Times a second, with as many digits as tell something.
fn times(f: f64) -> String {
    if f >= 1000.0 { grouped(f.round() as usize) } else if f >= 100.0 { format!("{f:.0}") } else { format!("{f:.1}") }
}

/// What something that shakes `m` times a second does to a part that swings `all` times a second by itself, and whether
/// that is bad. Of its own swing's rate a shake is taken up fully; a fifth away from it twice to three times
/// as far as at rest: 1 / |1 - (m / f)²|.
fn motor(m: f64, all: &[f64]) -> (bool, String) {
    let Some(near) = all.iter().copied().min_by(|a, b| (a / m).ln().abs().total_cmp(&(b / m).ln().abs())) else { return (false, String::new()) };
    if (m / near - 1.0).abs() < 0.2 {
        return (true, format!("That makes it shake: it swings by itself {} times a second. Make it stiffer, or let the other thing run at least a fifth faster or slower.", times(near)));
    }
    if all.last().is_some_and(|last| m > 1.2 * last) {
        return (false, format!("None of these is near it, but there are faster swings than these {}, which are not looked at.", all.len()));
    }
    (false, format!("None of these is near it. The nearest is {} times a second.", times(near)))
}

fn number(f: f64) -> String {
    if f >= 10.0 || f.fract() == 0.0 { grouped(f.round() as usize) } else { format!("{f}") }
}

impl App {
    /// How the shown result moves a body, and how many times larger that is drawn.
    pub(super) fn sim_moves(&self, body: BodyId) -> Option<(Arc<Moves>, f64)> {
        self.sim_result().filter(|r| r.1 == body)?;
        let (m, times) = self.moves_drawn()?;
        let phase = self.moved.swing.map_or(1.0, |t| (t.elapsed().as_secs_f64() * std::f64::consts::PI).sin());
        Some((m, times * phase))
    }

    /// The movement on show and how many times larger it is drawn, if it is.
    fn moves_drawn(&self) -> Option<(Arc<Moves>, f64)> {
        if self.sim.tab != 0 {
            return None;
        }
        let (m, body) = if self.moved.show_buckled {
            (self.moved.buckled.clone()?, self.study_draft.as_ref()?.body)
        } else {
            let m = self.moment_shown().map_or_else(|| self.stress_result.as_ref().map(|r| r.moves.clone()), |m| Some(m.1))?;
            (m, self.study_draft.as_ref()?.body)
        };
        let size = self.part_size(body).map_or(0.0, |s| s.1.max_element());
        let own = self.moved.times.trim().parse::<f64>().ok().filter(|t| t.is_finite() && *t >= 0.0);
        let times = match self.moved.how {
            // a shape has no size of its own: it is always drawn to be seen
            _ if self.moved.show_buckled => own.unwrap_or(1.0) * 0.1 * size,
            As::Not => return None,
            As::True => 1.0,
            As::Larger => own.unwrap_or_else(|| fitting(m.most, size)),
        };
        Some((m, times))
    }

    /// What of this the drawing has to notice.
    pub(super) fn moved_key(&self) -> String {
        format!("{:?}{}{}{:?}", self.moved.how, self.moved.times, self.moved.show_buckled, self.moved.swing.map(|t| t.elapsed().as_millis()))
    }

    /// The painted part moved: its corners, and the way they face with each triangle's turn.
    pub(super) fn paint_moved(&self, body: BodyId, id: u64, v: &Arc<Vec<Vtx>>) -> Option<Arc<Vec<Vtx>>> {
        let (moves, times) = self.sim_moves(body)?;
        let key = (id, self.scene_rev);
        let mut kept = self.moved.kept.borrow_mut();
        let by = match &*kept {
            Some((k, by)) if *k == key && by.len() == v.len() => by.clone(),
            _ => {
                let mut by = vec![DVec3::ZERO; v.len()];
                construct_mesh::groups::in_pieces(&mut by, 3, |at, some| some.iter_mut().enumerate().for_each(|(i, u)| *u = moves.at(DVec3::from(v[at + i].pos.map(f64::from)))));
                let by = Arc::new(by);
                *kept = Some((key, by.clone()));
                by
            }
        };
        Some(Arc::new(moved(v, &by, times)))
    }

    /// Fields and movement at the moment on show, if the result is one in time.
    pub(super) fn moment_shown(&self) -> Option<(Arc<Vec<Field>>, Arc<Moves>)> {
        let t = self.stress_result.as_ref()?.times.as_ref()?;
        let key = (self.sim.number[0], self.moved.moment.min(t.seconds.len() - 1));
        let mut then = self.moved.then.borrow_mut();
        if let Some((k, f, m)) = &*then
            && *k == key
        {
            return Some((f.clone(), m.clone()));
        }
        let (stress, movement, moves) = t.at(key.1);
        let now = (Arc::new(vec![stress, movement]), Arc::new(moves));
        *then = Some((key, now.0.clone(), now.1.clone()));
        Some(now)
    }

    /// A new result: a study in time begins at its highest stress, a fall at its true size.
    pub(super) fn moment_first(&mut self, r: &construct_fea::Answer, falls: bool) {
        self.moved.plays = None;
        if let Some(t) = &r.times {
            self.moved.moment = t.top;
            self.moved.swing = None;
            self.moved.how = if falls { As::True } else { As::Larger };
        }
    }

    /// The moments of a study in time: a slider, playing, and the chart of the places read.
    fn times_ui(&mut self, ui: &mut egui::Ui, t: &Arc<Times>) {
        let last = t.seconds.len() - 1;
        if let Some((since, from)) = self.moved.plays {
            // all of it in six seconds, over and over
            let gone = (since.elapsed().as_secs_f64() / 6.0 * (last + 1) as f64) as usize;
            self.moved.moment = (from + gone) % (last + 1);
            ui.ctx().request_repaint();
        }
        let ms = |k: usize| format!("{:.4} ms", 1e3 * t.seconds[k]);
        ui.horizontal(|ui| {
            let on = self.moved.plays.is_some();
            let r = ui.button(if on { "Stop" } else { "Play" }).on_hover_text("shows all of it, slowed down to six seconds");
            mark(ui, "time-play", &r);
            if r.clicked() {
                self.moved.plays = (!on).then(|| (std::time::Instant::now(), if self.moved.moment >= last { 0 } else { self.moved.moment }));
            }
            ui.spacing_mut().slider_width = (ui.available_width() - 90.0).max(60.0);
            let r = ui.add(egui::Slider::new(&mut self.moved.moment, 0..=last).show_value(false));
            mark(ui, "time-slider", &r);
            if r.dragged() || r.clicked() {
                self.moved.plays = None;
            }
            ui.label(ms(self.moved.moment.min(last)));
        });
        ui.horizontal_wrapped(|ui| {
            let r = ui.small_button("Go to the highest stress");
            mark(ui, "time-top", &r);
            if r.clicked() {
                (self.moved.moment, self.moved.plays) = (t.top, None);
            }
        });
        let which = self.sim.movement;
        let mut all: Vec<(String, Vec<f64>)> = self.sim_places().into_iter().enumerate().map(|(i, p)| (format!("{}", i + 1), t.of(p).into_iter().map(|v| if which { v.1 } else { v.0 }).collect())).collect();
        let title = match (all.is_empty(), which) {
            (true, _) => {
                all.push((String::new(), t.high.clone()));
                "Highest stress in time, MPa"
            }
            (false, true) => "Movement at the points in time, mm",
            (false, false) => "Stress at the points in time, MPa",
        };
        if let Some(k) = in_time(ui, title, &t.seconds, &all, self.moved.moment.min(last)) {
            (self.moved.moment, self.moved.plays) = (k, None);
        }
        if self.sim_places().is_empty() {
            ui.label(RichText::new("\"Read at a point\" and a click on the part shows that place in time.").weak().small());
        }
    }

    /// Whether and how the movement is drawn, under the choice of what is shown.
    pub(super) fn moved_ui(&mut self, ui: &mut egui::Ui) {
        let shape = self.moved.show_buckled;
        ui.horizontal_wrapped(|ui| {
            ui.label("As it moves:");
            if !shape {
                for (how, key, words, tip) in [
                    (As::Not, "not", "Not at all", "the part stays as it is drawn"),
                    (As::True, "true", "True size", "moved as far as it really moves; often too little to see"),
                    (As::Larger, "larger", "Enlarged", "moved many times as far, so that it can be seen"),
                ] {
                    let r = ui.selectable_value(&mut self.moved.how, how, words).on_hover_text(tip);
                    mark(ui, &format!("moved-{key}"), &r);
                    if r.clicked() {
                        self.moved.swing = None;
                    }
                }
            }
            let in_time = self.stress_result.as_ref().is_some_and(|r| r.times.is_some());
            if shape || self.moved.how != As::Not && !in_time {
                let on = self.moved.swing.is_some();
                let r = ui.button(if on { "Stop" } else { "Play" }).on_hover_text("lets it swing to and fro");
                mark(ui, "moved-play", &r);
                if r.clicked() {
                    self.moved.swing = (!on).then(std::time::Instant::now);
                }
            }
        });
        if self.moved.swing.is_some() {
            ui.ctx().request_repaint();
        }
        if shape || self.moved.how == As::Larger {
            let drawn = self.moves_drawn().map_or(1.0, |m| m.1);
            ui.horizontal_wrapped(|ui| {
                if shape {
                    ui.label("The shape only: how far it goes is not known.");
                } else {
                    ui.label(format!("Drawn {} times larger.", number(drawn)));
                }
                ui.label(if shape { "Larger by" } else { "Another number:" });
                let r = super::sim::amount_field(ui, &mut self.moved.times, 40.0);
                mark(ui, "moved-times", &r);
            });
        }
    }

    /// The shapes it swings in by itself: which there are, and what a motor would do to it.
    pub(super) fn swings_ui(&mut self, ui: &mut egui::Ui) {
        if self.moved.swings.is_empty() {
            return;
        }
        let h = self.design_hash();
        // what pushes on it makes no difference here
        let bare = |s: &StressStudy| StressStudy { loads: vec![], delta_t: String::new(), thermal: None, event: None, beyond: Default::default(), ..s.clone() };
        let stale = self.moved.shape_of.as_ref().is_none_or(|(s, d)| self.study_draft.as_ref().map(&bare) != Some(bare(s)) || *d != h);
        ui.separator();
        ui.strong("It swings by itself");
        if stale {
            ui.colored_label(super::sim::NEED, "Out of date: the part or what holds it changed. Find it again.");
            return;
        }
        let first = self.moved.swings[0].0;
        ui.add(egui::Label::new(format!("Struck once, it swings {} times a second at the slowest. Whatever shakes it as often makes it swing further and further.", times(first))).wrap());
        let mut pick = None;
        for (i, (often, _)) in self.moved.swings.iter().enumerate() {
            let r = ui.selectable_label(self.moved.show_buckled && self.moved.picked == Some(i), format!("{}.  {} a second  ({} a minute)", i + 1, times(*often), grouped((often * 60.0).round() as usize))).on_hover_text("shows how it swings then");
            mark(ui, &format!("swing-{i}"), &r);
            if r.clicked() {
                pick = Some(i);
            }
        }
        if let Some(i) = pick {
            self.pick_swing(i);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Does something on it turn or shake?");
            let r = super::sim::amount_field(ui, &mut self.moved.motor, 50.0);
            mark(ui, "swing-motor", &r);
            ui.label("times a second");
        });
        if let Some(m) = self.moved.motor.trim().parse::<f64>().ok().filter(|m| *m > 0.0) {
            let all: Vec<f64> = self.moved.swings.iter().map(|s| s.0).collect();
            let (bad, words) = motor(m, &all);
            ui.add(egui::Label::new(RichText::new(words).strong().color(if bad { super::sim::BAD } else { super::sim::DONE })).wrap());
        }
        if self.moved.show_buckled && self.moved.picked.is_some() && self.stress_result.is_none() {
            self.moved_ui(ui);
        }
    }

    /// Shows a shape swinging.
    pub(super) fn pick_swing(&mut self, i: usize) {
        let Some((_, m)) = self.moved.swings.get(i) else { return };
        self.moved.buckled = Some(m.clone());
        (self.moved.picked, self.moved.show_buckled) = (Some(i), true);
        self.moved.swing = Some(std::time::Instant::now());
        self.sim.number[2] += 1;
        self.stress_view = true;
    }

    /// Stress, movement, or the shape it buckles in.
    pub(super) fn shown_ui(&mut self, ui: &mut egui::Ui, stress: bool, buckled: bool) {
        ui.horizontal_wrapped(|ui| {
            let shape = if self.moved.picked.is_some() { "Swinging" } else { "Buckled shape" };
            for (kind, words) in [(0, "Stress"), (1, "Movement"), (2, shape)] {
                if if kind == 2 { !buckled } else { !stress } {
                    continue;
                }
                let on = if self.moved.show_buckled { kind == 2 } else { kind == usize::from(self.sim.movement) };
                let b = ui.selectable_label(on, words);
                mark(ui, ["sim-stress", "sim-movement", "sim-buckled"][kind], &b);
                if b.clicked() {
                    self.moved.show_buckled = kind == 2;
                    if kind < 2 {
                        self.sim.movement = kind == 1;
                    }
                }
            }
        });
        self.moved_ui(ui);
        if let Some(t) = self.stress_result.as_ref().and_then(|r| r.times.clone()).filter(|_| !self.moved.show_buckled) {
            self.times_ui(ui, &t);
        }
    }
}

fn moved(v: &[Vtx], by: &[DVec3], times: f64) -> Vec<Vtx> {
    let mut out = v.to_vec();
    construct_mesh::groups::in_pieces(&mut out, 3, |at, some| {
        for (k, t) in some.chunks_exact_mut(3).enumerate() {
            let old = [0, 1, 2].map(|i| DVec3::from(t[i].pos.map(f64::from)));
            let new = [0, 1, 2].map(|i| old[i] + by[at + 3 * k + i] * times);
            let face = |p: [DVec3; 3]| (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
            let (a, b) = (face(old), face(new));
            let turn = if a == DVec3::ZERO || b == DVec3::ZERO { glam::DQuat::IDENTITY } else { glam::DQuat::from_rotation_arc(a, b) };
            for i in 0..3 {
                t[i].pos = new[i].as_vec3().to_array();
                t[i].nrm = (turn * DVec3::from(t[i].nrm.map(f64::from))).as_vec3().to_array();
            }
        }
    });
    out
}

/// A piece of an edge where the part moves it, and thin and pale where it was.
pub(super) fn edge(to: &mut Vec<Vtx>, [a, b]: [[f32; 3]; 2], (moves, times): &(Arc<Moves>, f64), col: [f32; 3]) {
    let line = |to: &mut Vec<Vtx>, p: DVec3, q: DVec3, col| [p, q].iter().for_each(|p| to.push(Vtx { pos: p.as_vec3().to_array(), nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col }));
    let (a, b) = (DVec3::from(a.map(f64::from)), DVec3::from(b.map(f64::from)));
    line(to, a, b, [0.45, 0.48, 0.53]);
    let n = (a.distance(b) / moves.cell).ceil().clamp(1.0, 500.0) as usize;
    let at = |k: usize| { let p = a.lerp(b, k as f64 / n as f64); p + moves.at(p) * *times };
    (0..n).for_each(|k| line(to, at(k), at(k + 1), col));
}

/// How far it moves (across) against the share of the load (up), with the straight line of the usual study. Points
/// at the pointer are read off.
pub(super) fn chart(ui: &mut egui::Ui, way: &Way) {
    let points: Vec<(f64, f64)> = std::iter::once((0.0, 0.0)).chain(way.curve.iter().map(|(s, u)| (*u, 100.0 * s))).collect();
    if points.len() < 3 {
        return;
    }
    ui.add_space(4.0);
    ui.strong("Load against movement").on_hover_text("where it leaves the straight grey line the part bends far or yields");
    let (r, held) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 160.0), egui::Sense::hover());
    mark(ui, "load-chart", &held);
    let p = ui.painter().with_clip_rect(r);
    let area = egui::Rect::from_min_max(r.min + egui::vec2(10.0, 22.0), r.max - egui::vec2(12.0, 20.0));
    p.rect_filled(r, 6.0, Color32::from_rgb(30, 33, 40));
    let (mx, my) = (points.iter().map(|p| p.0).fold(1e-12, f64::max) * 1.05, points.iter().map(|p| p.1).fold(1.0, f64::max) * 1.05);
    let at = |(x, y): (f64, f64)| egui::pos2(area.left() + area.width() * (x / mx) as f32, area.bottom() - area.height() * (y / my) as f32);
    let axis = egui::Stroke::new(1.0, Color32::GRAY);
    p.line_segment([area.left_top(), area.left_bottom()], axis);
    p.line_segment([area.left_bottom(), area.right_bottom()], axis);
    let font = egui::FontId::proportional(11.0);
    p.text(r.left_top() + egui::vec2(10.0, 4.0), egui::Align2::LEFT_TOP, "load, %", font.clone(), Color32::LIGHT_GRAY);
    p.text(r.right_bottom() - egui::vec2(10.0, 4.0), egui::Align2::RIGHT_BOTTOM, format!("moves, up to {} mm", neat(mx / 1.05)), font.clone(), Color32::LIGHT_GRAY);
    // the usual study up to the edge of the chart
    let far = (my / 100.0).min(mx / way.linear.max(1e-300));
    p.line_segment([at((0.0, 0.0)), at((way.linear * far, 100.0 * far))], egui::Stroke::new(1.0, Color32::from_gray(120)));
    p.add(egui::Shape::line(points.iter().map(|q| at(*q)).collect(), egui::Stroke::new(2.0, Color32::from_rgb(90, 170, 250))));
    let near = held.hover_pos().and_then(|h| points.iter().skip(1).copied().min_by(|a, b| at(*a).distance(h).total_cmp(&at(*b).distance(h))));
    for q in points.iter().skip(1) {
        let on = near == Some(*q);
        p.circle_filled(at(*q), if on { 5.0 } else { 3.0 }, if on { Color32::WHITE } else { Color32::from_rgb(90, 170, 250) });
    }
    if let Some((u, s)) = near {
        let words = format!("{s:.1} % of the load: moves {} mm", neat(u));
        p.text(r.right_top() + egui::vec2(-10.0, 4.0), egui::Align2::RIGHT_TOP, words, font, Color32::WHITE);
    }
}

/// Values against time, a line for each; the place at the pointer is read off, and a click there goes to that moment.
fn in_time(ui: &mut egui::Ui, title: &str, seconds: &[f64], all: &[(String, Vec<f64>)], now: usize) -> Option<usize> {
    const COLOURS: [[u8; 3]; 6] = [[90, 170, 250], [250, 170, 70], [110, 210, 120], [235, 110, 130], [180, 140, 250], [220, 210, 90]];
    let last = seconds.len() - 1;
    let high = all.iter().flat_map(|a| &a.1).copied().fold(1e-12, f64::max);
    ui.add_space(4.0);
    ui.strong(title);
    let (r, held) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 150.0), egui::Sense::click_and_drag());
    mark(ui, "time-chart", &held);
    let p = ui.painter().with_clip_rect(r);
    let area = egui::Rect::from_min_max(r.min + egui::vec2(10.0, 22.0), r.max - egui::vec2(12.0, 20.0));
    p.rect_filled(r, 6.0, Color32::from_rgb(30, 33, 40));
    let x = |k: usize| area.left() + area.width() * (seconds[k] / seconds[last]) as f32;
    let y = |v: f64| area.bottom() - area.height() * (v / high / 1.05) as f32;
    let axis = egui::Stroke::new(1.0, Color32::GRAY);
    p.line_segment([area.left_top(), area.left_bottom()], axis);
    p.line_segment([area.left_bottom(), area.right_bottom()], axis);
    p.line_segment([egui::pos2(x(now), area.top()), egui::pos2(x(now), area.bottom())], egui::Stroke::new(1.0, Color32::from_gray(150)));
    for (i, (name, v)) in all.iter().enumerate() {
        let [a, b, c] = COLOURS[i % COLOURS.len()];
        let col = Color32::from_rgb(a, b, c);
        p.add(egui::Shape::line(v.iter().enumerate().map(|(k, v)| egui::pos2(x(k), y(*v))).collect(), egui::Stroke::new(1.5, col)));
        let top = (0..v.len()).max_by(|a, b| v[*a].total_cmp(&v[*b])).unwrap_or(0);
        p.text(egui::pos2(x(top), y(v[top])) + egui::vec2(4.0, -1.0), egui::Align2::LEFT_BOTTOM, name, egui::FontId::proportional(12.0), col);
    }
    let font = egui::FontId::proportional(11.0);
    p.text(r.right_bottom() - egui::vec2(10.0, 4.0), egui::Align2::RIGHT_BOTTOM, format!("{:.4} ms", 1e3 * seconds[last]), font.clone(), Color32::LIGHT_GRAY);
    p.text(r.left_top() + egui::vec2(10.0, 4.0), egui::Align2::LEFT_TOP, neat(high), font.clone(), Color32::LIGHT_GRAY);
    let near = |at: egui::Pos2| (0..=last).min_by(|a, b| (x(*a) - at.x).abs().total_cmp(&(x(*b) - at.x).abs())).unwrap_or(0);
    let k = held.hover_pos().map_or(now, near);
    let words: Vec<String> = all.iter().map(|(n, v)| if n.is_empty() { neat(v[k]) } else { format!("{n}: {}", neat(v[k])) }).collect();
    p.text(r.right_top() + egui::vec2(-10.0, 4.0), egui::Align2::RIGHT_TOP, format!("{:.4} ms  {}", 1e3 * seconds[k], words.join("  ")), font, Color32::WHITE);
    held.interact_pointer_pos().filter(|_| held.clicked() || held.dragged()).map(near)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_motor_near_a_swing_is_told() {
        let all = [48.0, 120.0, 300.0];
        assert!(motor(50.0, &all).0 && motor(50.0, &all).1.contains("48.0 times a second") && motor(130.0, &all).0);
        assert!(!motor(80.0, &all).0 && motor(80.0, &all).1.contains("The nearest is 120"));
        assert!(!motor(900.0, &all).0 && motor(900.0, &all).1.contains("faster swings than these 3"));
    }

    #[test]
    fn the_enlargement_is_round_and_fits() {
        for (most, size, right) in [(0.054, 100.0, 100.0), (0.0054, 100.0, 1000.0), (0.02, 100.0, 500.0), (0.05, 100.0, 200.0), (51.0, 100.0, 1.0), (0.0, 100.0, 1.0), (4.0, 100.0, 2.0)] {
            assert_eq!(fitting(most, size), right, "{most} {size}");
        }
    }

    /// A triangle that turns with its part keeps facing out.
    #[test]
    fn what_moves_turns_its_face_along() {
        let v: Vec<Vtx> = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].map(|pos| Vtx { pos, nrm: [0.0, 0.0, 1.0], col: [0.0; 3], fin: crate::gpu::NO_FINISH }).to_vec();
        // turned by a quarter about x: up becomes back
        let by: Vec<DVec3> = v.iter().map(|v| { let p = DVec3::from(v.pos.map(f64::from)); DVec3::new(p.x, 0.0, p.y) - p }).collect();
        let m = moved(&v, &by, 1.0);
        assert!(m.iter().all(|v| (glam::Vec3::from(v.nrm) - glam::Vec3::NEG_Y).length() < 1e-6));
        assert!((glam::Vec3::from(m[2].pos) - glam::Vec3::Z).length() < 1e-6);
        let half = moved(&v, &by, 0.5);
        assert!((glam::Vec3::from(half[2].pos) - glam::Vec3::new(0.0, 0.5, 0.5)).length() < 1e-6);
    }
}
