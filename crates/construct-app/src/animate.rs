//! The Animation workspace: storyboards put together on a timeline of their own, played in the
//! view, and written as videos. The design itself stays as it is: what moves is a copy of what is
//! drawn, which only the view sees.

use super::*;
use crate::gpu::{Stand, Stood};
use construct_io::animation::{Film, Player, film, has_ffmpeg, missing, pose_at, staged, weight};
use construct_model::animation::{Action, ActionKind, Pose, Storyboard, explode, parts};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

/// What a video is written as: its name, its ending, and what is said of it.
const FORMATS: [(&str, &str, &str); 4] = [
    ("MP4", "mp4", "Plays nearly everywhere. Made by ffmpeg, which has to be installed"),
    ("WebM", "webm", "For web pages. Made by ffmpeg, which has to be installed"),
    ("GIF", "gif", "Moving picture of few colours, up to 800 px wide, over and over"),
    ("Pictures", "", "A PNG for each frame, in a folder"),
];

struct Job {
    done: Arc<AtomicUsize>,
    all: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: std::thread::JoinHandle<Result<String, String>>,
}

pub struct Stage {
    /// The storyboard on show, and the action of it that is chosen.
    at: usize,
    chosen: Option<usize>,
    /// The time the view shows.
    t: f64,
    /// Playing since, and from where.
    run: Option<(Instant, f64)>,
    round: bool,
    /// How long a new action takes.
    long: f64,
    apart: f64,
    /// Which way parts come apart: every way, or along X, Y or Z only.
    along: usize,
    in_turn: bool,
    /// The storyboards while something of them is held or typed; the design gets them after that.
    draft: Option<Vec<Storyboard>>,
    /// A tool waiting for its bodies.
    waits: Option<&'static str>,
    /// How far along the motion studies are in what was last worked out.
    motions: Vec<(String, f64)>,
    /// The time the camera was last led at.
    led: Option<(usize, f64)>,
    /// What stands on the stage: for which result, how, and drawn so.
    posed: Option<(u64, Pose, Box<Scene>)>,
    /// Counts what was staged; 0 while the view shows the design.
    pub count: u64,
    counted: u64,
    /// Whether what `App::scene` holds now is that.
    pub on: bool,
    /// The bodies as the design has them, all that are ever to be seen, for which result; the
    /// view draws these, each at its place, while `quick`.
    pub rest: Option<(u64, Box<Scene>)>,
    pub quick: bool,
    /// How they stood in the last frame, and a scene with none in sight for while they move.
    shown: Option<(u64, Pose)>,
    /// An action being moved along the timeline: which, by its end, and how far from its beginning
    /// it was taken.
    held: Option<(usize, bool, f64)>,
    naming: Option<String>,
    format: usize,
    fps: f64,
    size: usize,
    quality: usize,
    every: bool,
    coder: Option<bool>,
    job: Option<Job>,
}

impl Default for Stage {
    fn default() -> Self {
        Stage {
            at: 0,
            chosen: None,
            t: 0.0,
            run: None,
            round: false,
            long: 1.0,
            apart: 1.0,
            along: 0,
            in_turn: false,
            draft: None,
            waits: None,
            motions: vec![],
            led: None,
            posed: None,
            count: 0,
            counted: 0,
            on: false,
            rest: None,
            quick: false,
            shown: None,
            held: None,
            naming: None,
            format: 0,
            fps: 30.0,
            size: 1,
            quality: 0,
            every: false,
            coder: None,
            job: None,
        }
    }
}

/// The sizes of a video.
const SIZES: [(usize, usize); 5] = [(854, 480), (1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)];

impl Stage {
    pub fn runs(&self) -> bool {
        self.run.is_some()
    }

    /// The colour over a body's own, while it is on the stage.
    pub fn tint(&self, b: BodyId, own: [f32; 3]) -> [f32; 3] {
        let tint = self.posed.as_ref().filter(|_| self.on && !self.quick).and_then(|p| p.1.colours.get(&b));
        construct_io::animation::tinted(own, tint)
    }
}

/// Which row of the timeline each action is on, so that none lies over another: `long` is as wide
/// as it is drawn, in seconds.
fn rows(actions: &[Action], least: f64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..actions.len()).collect();
    order.sort_by(|a, b| actions[*a].at.total_cmp(&actions[*b].at));
    let mut ends: Vec<f64> = vec![];
    let mut out = vec![0; actions.len()];
    for i in order {
        let a = &actions[i];
        let row = ends.iter().position(|e| *e <= a.at + 1e-9).unwrap_or(ends.len());
        if row == ends.len() {
            ends.push(0.0);
        }
        ends[row] = a.at + a.long.max(least);
        out[i] = row;
    }
    out
}

/// A step for the marks of a ruler, so that they stand at least `gap` apart.
fn tick(per: f64, gap: f64) -> f64 {
    [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 300.0].into_iter().find(|s| s * per >= gap).unwrap_or(600.0)
}

/// To the next twentieth of a second, or to where another action begins or ends nearby.
fn snapped(t: f64, near: &[f64], reach: f64) -> f64 {
    let close = near.iter().copied().filter(|n| (n - t).abs() <= reach).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()));
    close.unwrap_or((t * 20.0).round() / 20.0).max(0.0)
}

impl App {
    fn on_stage(&self) -> bool {
        self.ui_cfg.space == Space::Animation && !self.home && self.dialog.is_none() && self.sketch.is_none()
    }

    fn boards(&self) -> &[Storyboard] {
        self.stage.draft.as_deref().unwrap_or(&self.doc.storyboards)
    }

    fn board(&self) -> Option<&Storyboard> {
        self.boards().get(self.stage.at)
    }

    /// The storyboards to be changed. The design gets them at the end of the frame, or once what
    /// is held is let go.
    fn boards_mut(&mut self) -> &mut Vec<Storyboard> {
        self.stage.draft.get_or_insert_with(|| self.doc.storyboards.clone())
    }

    fn action_mut(&mut self) -> Option<&mut Action> {
        let (at, i) = (self.stage.at, self.stage.chosen?);
        self.boards_mut().get_mut(at)?.actions.get_mut(i)
    }

    /// The joints where a playing motion study has them, for what is worked out next.
    pub(super) fn pose_stage(&self, d: &mut Document) {
        let pose = Pose { motions: self.stage.motions.clone(), ..Default::default() };
        // a study that is gone is said in the panel
        if let Ok(Some(posed)) = construct_io::animation::driven(d, &pose) {
            *d = posed;
        }
    }

    /// Each frame, before anything is drawn.
    pub(super) fn stage_on(&mut self, ctx: &egui::Context) {
        self.film_done();
        let on = self.on_stage();
        self.stage.at = self.stage.at.min(self.boards().len().saturating_sub(1));
        if self.stage.chosen.is_some_and(|i| self.board().is_none_or(|b| i >= b.actions.len())) {
            self.stage.chosen = None;
        }
        if !on {
            (self.stage.run, self.stage.waits, self.stage.held) = (None, None, None);
            if self.stage.count != 0 {
                (self.stage.count, self.stage.posed, self.drawn_of) = (0, None, None);
            }
        }
        // given to the design once nothing is held
        if self.stage.draft.is_some() && !ctx.input(|i| i.pointer.any_down()) {
            let storyboards = self.stage.draft.take().unwrap_or_default();
            if storyboards != self.doc.storyboards {
                self.apply(Command::SetStoryboards { storyboards });
            }
        }
        if let Some(tool) = self.stage.waits
            && !self.stage_bodies().is_empty()
        {
            self.stage.waits = None;
            self.stage_tool(tool);
        }
        if let (Some((since, from)), Some(long)) = (self.stage.run, self.board().map(Storyboard::long)) {
            let t = from + since.elapsed().as_secs_f64();
            if t < long {
                self.stage.t = t;
            } else if self.stage.round && long > 0.0 {
                (self.stage.t, self.stage.run) = (0.0, Some((Instant::now(), 0.0)));
            } else {
                (self.stage.t, self.stage.run) = (long, None);
            }
            ctx.request_repaint();
        }
        let ways = self.board().filter(|_| on).map(|b| b.at(self.stage.t, &|_| DVec3::ZERO, None).motions).unwrap_or_default();
        // while it plays, one is worked out after another
        if ways != self.stage.motions && self.sent == self.want && self.scene_rev == self.want {
            self.stage.motions = ways;
            self.want += 1;
        }
        // the view is led when the time is another one; in between it can be turned freely
        let now = (self.stage.at, self.stage.t);
        if on && self.stage.led != Some(now) {
            self.stage.led = Some(now);
            if let Some(v) = self.board().and_then(|b| b.at(self.stage.t, &|_| DVec3::ZERO, None).view) {
                self.cam = views::camera(&v);
            }
        }
    }

    /// The view of the workspace. What moves is only drawn at another place, with the vertices
    /// there are; the scene is made anew, for what is pointed at and picked, once it stands
    /// still or something is clicked.
    pub(super) fn stage_view(&mut self, ui: &mut egui::Ui) {
        self.stage.quick = self.on_stage() && !self.home && self.ui_cfg.analysis < 4 && !self.ana.comb && !self.ana.iso;
        let pose = match (&self.scene, self.board()) {
            (Some(s), Some(b)) if self.stage.quick => pose_at(s, b, self.stage.t),
            _ => {
                self.stage.quick = false;
                self.stand_still();
                return self.staged(|a| a.viewport(ui));
            }
        };
        // what it is drawn from
        let ever: Vec<BodyId> = self.board().into_iter().flat_map(|b| &b.actions).filter(|a| matches!(a.kind, ActionKind::Show { .. })).flat_map(|a| a.kind.bodies().to_vec()).collect();
        let seen = |b: &construct_model::engine::SceneBody| b.visible || ever.contains(&b.id);
        let Some(own) = &self.scene else { return };
        let same = self.stage.rest.as_ref().is_some_and(|(rev, r)| *rev == self.scene_rev && r.bodies.len() == own.bodies.len() && r.bodies.iter().zip(&own.bodies).all(|(r, b)| r.visible == seen(b)));
        if !same {
            let mut rest = staged(own, &Pose::default());
            for (r, b) in rest.bodies.iter_mut().zip(&own.bodies) {
                r.visible = seen(b);
            }
            self.stage.rest = Some((self.scene_rev, Box::new(rest)));
            self.drawn_of = None;
        }
        // where each stands
        let all: Vec<_> = own
            .bodies
            .iter()
            .map(|b| {
                let place = pose.places.get(&b.id).copied().unwrap_or(glam::DAffine3::IDENTITY);
                (Stood::new(&place, pose.colours.get(&b.id)), pose.shown.get(&b.id).copied().unwrap_or(b.visible))
            })
            .collect();
        if self.stand.all != all {
            self.stand = Arc::new(Stand { rev: self.stand.rev + 1, all });
        }
        let still = self.stage.shown.as_ref().is_some_and(|(rev, p)| *rev == self.scene_rev && *p == pose);
        if still || ui.input(|i| i.pointer.any_pressed() || i.pointer.any_released()) {
            self.stage.shown = Some((self.scene_rev, pose));
            return self.staged(|a| a.viewport(ui));
        }
        self.stage.shown = Some((self.scene_rev, pose));
        // nothing to point at while it moves
        let none = Scene { params: own.params.clone(), ..Default::default() };
        let own = self.scene.replace(Box::new(none));
        self.stage.on = true;
        self.viewport(ui);
        self.stage.on = false;
        self.scene = own;
        ui.ctx().request_repaint();
    }

    /// The bodies where the design has them again.
    fn stand_still(&mut self) {
        if !self.stand.all.is_empty() {
            self.stand = Arc::new(Stand { rev: self.stand.rev + 1, all: vec![] });
        }
        if self.stage.rest.take().is_some() {
            (self.stage.shown, self.drawn_of) = (None, None);
        }
    }

    /// Does something while the scene is as the storyboard has it.
    pub(super) fn staged(&mut self, f: impl FnOnce(&mut App)) {
        let pose = match (&self.scene, self.board()) {
            (Some(s), Some(b)) if self.on_stage() => pose_at(s, b, self.stage.t),
            _ => return f(self),
        };
        let Some(own) = self.scene.take() else { return f(self) };
        if self.stage.posed.as_ref().is_none_or(|p| p.0 != self.scene_rev || p.1 != pose) {
            let scene = staged(&own, &pose);
            self.stage.counted += 1;
            self.stage.count = self.stage.counted;
            if !self.stage.quick {
                self.drawn_of = None;
            }
            self.stage.posed = Some((self.scene_rev, pose, Box::new(scene)));
        }
        let Some((rev, pose, scene)) = self.stage.posed.take() else { return };
        self.scene = Some(scene);
        self.stage.posed = Some((rev, pose, Default::default()));
        self.stage.on = true;
        f(self);
        self.stage.on = false;
        let scene = std::mem::replace(&mut self.scene, Some(own));
        // (what a click did may have put it away)
        self.stage.posed = self.stage.posed.take().zip(scene).map(|((rev, pose, _), s)| (rev, pose, s));
    }

    /// The bodies of what is selected, each with the component it is in.
    fn stage_bodies(&self) -> Vec<BodyId> {
        let mut out: Vec<BodyId> = vec![];
        for s in &self.sel {
            let b = match s {
                Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Body(body) => *body,
                Sel::Vertex { edge, .. } => edge.body,
                _ => continue,
            };
            for b in self.doc.rigid_group(b) {
                if !out.contains(&b) {
                    out.push(b);
                }
            }
        }
        out.retain(|b| self.scene.as_ref().is_some_and(|s| s.body(*b).is_some()));
        out
    }

    /// Another storyboard, which begins with the view as it is now.
    fn new_board(&mut self) {
        let name = (1..).map(|n| format!("Storyboard {n}")).find(|n| !self.boards().iter().any(|b| b.name.trim().eq_ignore_ascii_case(n))).expect("some number is free");
        let view = Action { at: 0.0, long: 0.0, even: false, kind: ActionKind::View(views::kept(&self.cam, "View".into())) };
        let all = self.boards_mut();
        all.push(Storyboard { actions: vec![view], ..Storyboard::new(name) });
        let at = all.len() - 1;
        self.show_board(at);
    }

    fn show_board(&mut self, at: usize) {
        (self.stage.at, self.stage.chosen, self.stage.t, self.stage.run, self.stage.naming) = (at, None, 0.0, None, None);
    }

    /// Goes to a time.
    fn stage_to(&mut self, t: f64) {
        (self.stage.t, self.stage.run) = (t.max(0.0), None);
    }

    fn add_actions(&mut self, new: Vec<Action>) {
        let Some(end) = new.iter().map(Action::end).max_by(f64::total_cmp) else { return };
        let at = self.stage.at;
        let Some(b) = self.boards_mut().get_mut(at) else { return };
        b.actions.extend(new);
        self.stage.chosen = Some(b.actions.len() - 1);
        self.stage_to(end);
    }

    pub(super) fn stage_tool(&mut self, key: &'static str) {
        self.set_space(Space::Animation);
        if key == "anim_new" {
            return self.new_board();
        }
        if key == "anim_publish" {
            return self.publish_dialog();
        }
        if self.boards().is_empty() {
            self.new_board();
        }
        let (at, long) = (self.stage.t, self.stage.long);
        let one = |long: f64, kind: ActionKind| vec![Action { at, long, even: false, kind }];
        let bodies = self.stage_bodies();
        match key {
            "anim_view" => {
                let kind = ActionKind::View(views::kept(&self.cam, "View".into()));
                let long = if at == 0.0 { 0.0 } else { long };
                // the view it begins with is only taken anew
                if at == 0.0
                    && let Some(i) = self.board().and_then(|b| b.actions.iter().position(|a| a.at == 0.0 && a.long == 0.0 && matches!(a.kind, ActionKind::View(_))))
                {
                    self.stage.chosen = Some(i);
                    if let Some(a) = self.action_mut() {
                        a.kind = kind;
                    }
                    return;
                }
                self.add_actions(one(long, kind));
            }
            "anim_motion" => match self.doc.motions.first() {
                Some(m) => {
                    let kind = ActionKind::Motion { study: m.name.clone() };
                    let long = m.seconds;
                    self.add_actions(one(long, kind));
                }
                None => self.info("There is no motion study to play: make one first, with Motion Study under ASSEMBLE in the Design workspace."),
            },
            "anim_explode" | "anim_explode_all" => {
                let Some(s) = &self.scene else { return };
                let there: Vec<BodyId> = s.bodies.iter().filter(|b| b.visible && (bodies.is_empty() || bodies.contains(&b.id))).map(|b| b.id).collect();
                let groups = parts(&self.doc, &there, key == "anim_explode_all");
                let new = explode(&groups, &|b| weight(s, b), [DVec3::ONE, DVec3::X, DVec3::Y, DVec3::Z][self.stage.along] * self.stage.apart, at, long.max(0.0), self.stage.in_turn);
                if new.is_empty() {
                    return self.info("There is nothing to pull apart: that takes at least two parts, each a component or a body in none.");
                }
                self.add_actions(new);
            }
            _ if bodies.is_empty() => {
                self.stage.waits = Some(key);
                self.info("Click what it is for: a body, or a component's body for all of the component.");
            }
            _ => {
                let kind = match key {
                    "anim_move" => {
                        let s = self.scene.as_ref();
                        let (sum, mass) = bodies.iter().filter_map(|b| Some(weight(s?, *b))).fold((DVec3::ZERO, 0.0), |(p, m), (c, v)| (p + c * v, m + v));
                        ActionKind::Move { bodies, by: DVec3::ZERO, about: if mass > 0.0 { sum / mass } else { DVec3::ZERO }, axis: DVec3::Z, angle: 0.0 }
                    }
                    "anim_home" => ActionKind::Home { bodies },
                    "anim_show" => ActionKind::Show { bodies, on: true },
                    "anim_hide" => ActionKind::Show { bodies, on: false },
                    _ => ActionKind::Colour { bodies, rgb: [0.90, 0.30, 0.20] },
                };
                let long = if matches!(kind, ActionKind::Show { .. }) { 0.0 } else { long };
                self.sel.clear();
                self.add_actions(one(long, kind));
            }
        }
    }

    /// Takes the chosen action away. Whether there was one.
    pub(super) fn stage_delete(&mut self) -> bool {
        let (at, Some(i)) = (self.stage.at, self.stage.chosen) else { return false };
        if !self.on_stage() || !self.sel.is_empty() {
            return false;
        }
        if let Some(b) = self.boards_mut().get_mut(at).filter(|b| i < b.actions.len()) {
            b.actions.remove(i);
        }
        self.stage.chosen = None;
        true
    }

    fn names_of(&self, bodies: &[BodyId]) -> String {
        let name = |b: &BodyId| self.scene.as_ref().and_then(|s| s.body(*b)).map_or("?".to_string(), |b| b.name.clone());
        // all of a component are called by its name
        if let Some(c) = bodies.first().and_then(|b| self.doc.component_of(*b)).filter(|c| bodies.len() > 1 && c.bodies.len() == bodies.len() && bodies.iter().all(|b| c.bodies.contains(b))) {
            return c.name.clone();
        }
        match bodies {
            [] => "nothing".into(),
            [b] => name(b),
            [b, more @ ..] => format!("{} +{}", name(b), more.len()),
        }
    }

    /// In the place of the history: what happens when.
    pub(super) fn stage_timeline(&mut self, ui: &mut egui::Ui) {
        let mut marks: Vec<(String, egui::Rect)> = vec![];
        let all: Vec<String> = self.boards().iter().map(|b| b.name.clone()).collect();
        ui.horizontal(|ui| {
            let r = ui.button("+").on_hover_text("New storyboard: it begins with the view as it is now");
            marks.push(("anim-add".into(), r.rect));
            if r.clicked() {
                self.new_board();
            }
            if all.is_empty() {
                ui.label(RichText::new("No storyboard yet. Press +, or begin with a tool such as Transform or Auto Explode.").weak());
            }
            for (i, name) in all.iter().enumerate() {
                let r = ui.selectable_label(i == self.stage.at, name);
                marks.push((format!("anim-board{i}"), r.rect));
                if r.clicked() {
                    self.show_board(i);
                }
            }
        });
        let Some(b) = self.board().cloned() else { return self.mark_handles(marks) };
        let long = b.long();
        ui.horizontal(|ui| {
            for (key, sign, tip) in [("start", TlButton::Start, "To the beginning"), ("play", if self.stage.run.is_some() { TlButton::Pause } else { TlButton::Play }, "Play or stop"), ("end", TlButton::End, "To the end")] {
                let r = timeline_button(ui, sign).on_hover_text(tip);
                marks.push((format!("anim-{key}"), r.rect));
                if r.clicked() {
                    match key {
                        "start" => self.stage_to(0.0),
                        "end" => self.stage_to(long),
                        _ if self.stage.run.is_some() => self.stage.run = None,
                        _ => {
                            self.stop_joint();
                            let from = if self.stage.t >= long - 1e-6 { 0.0 } else { self.stage.t };
                            self.stage.run = Some((Instant::now(), from));
                        }
                    }
                }
            }
            let r = ui.checkbox(&mut self.stage.round, "Over and over");
            marks.push(("anim-round".into(), r.rect));
            ui.label(format!("{:.2} of {long:.2} s", self.stage.t));
        });
        let lane = 20.0;
        let full = ui.available_width() - 16.0;
        let span = (long + 0.5).max(self.stage.t + 0.5).max(4.0);
        let per = f64::from(full) / span;
        let row = rows(&b.actions, 14.0 / per);
        let deep = row.iter().max().map_or(1, |m| m + 1);
        egui::ScrollArea::vertical().id_salt("anim-lanes").max_height(110.0).show(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(full + 12.0, 20.0 + lane * deep as f32 + 4.0), egui::Sense::hover());
            let left = rect.min.x + 6.0;
            let x = |t: f64| left + (t * per) as f32;
            let time = |p: Pos2| f64::from(p.x - left) / per;
            let painter = ui.painter_at(rect);
            let ruler = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), 18.0));
            painter.rect_filled(ruler, 2.0, Color32::from_rgb(38, 41, 48));
            let step = tick(per, 46.0);
            for k in 0..=(span / step) as usize {
                let t = k as f64 * step;
                painter.vline(x(t), ruler.y_range(), egui::Stroke::new(1.0, Color32::from_rgb(90, 96, 108)));
                painter.text(egui::pos2(x(t) + 3.0, ruler.min.y + 1.0), egui::Align2::LEFT_TOP, format!("{} s", (t * 10.0).round() / 10.0), egui::FontId::proportional(11.0), Color32::from_gray(170));
            }
            let r = ui.interact(ruler, ui.scope_id().with("anim-ruler"), egui::Sense::click_and_drag());
            marks.push(("anim-ruler".into(), ruler));
            // the places others begin and end at, which a time is drawn to
            let ends: Vec<f64> = b.actions.iter().flat_map(|a| [a.at, a.end()]).chain([0.0, long]).collect();
            let reach = 5.0 / per;
            if (r.clicked() || r.dragged())
                && let Some(p) = r.interact_pointer_pos()
            {
                self.stage_to(snapped(time(p), &ends, reach).min(span));
            }
            for (i, a) in b.actions.iter().enumerate() {
                let y = ruler.max.y + 2.0 + lane * row[i] as f32;
                let wide = ((a.long * per) as f32).max(12.0);
                let bar = egui::Rect::from_min_size(egui::pos2(x(a.at), y), egui::vec2(wide, lane - 3.0));
                let r = ui.interact(bar, ui.scope_id().with(("anim-bar", i)), egui::Sense::click_and_drag());
                marks.push((format!("anim-bar{i}"), bar));
                let end = egui::Rect::from_min_max(egui::pos2(bar.max.x - 6.0, bar.min.y), bar.max);
                let by_end = |p: Pos2| wide > 16.0 && end.expand(2.0).contains(p);
                if r.hovered() && ui.input(|i| i.pointer.hover_pos()).is_some_and(by_end) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if r.drag_started()
                    && let Some(p) = ui.input(|i| i.pointer.press_origin())
                {
                    self.stage.held = Some((i, by_end(p), time(p) - if by_end(p) { a.end() } else { a.at }));
                }
                if r.clicked() || r.drag_started() {
                    self.stage.chosen = Some(i);
                    self.sel.clear();
                }
                if r.dragged()
                    && let Some((held, by_end, off)) = self.stage.held
                    && held == i
                    && let Some(p) = r.interact_pointer_pos()
                {
                    let others: Vec<f64> = b.actions.iter().enumerate().filter(|(k, _)| *k != i).flat_map(|(_, a)| [a.at, a.end()]).chain([0.0]).collect();
                    let t = snapped(time(p) - off, &others, reach);
                    let at = self.stage.at;
                    if let Some(a) = self.boards_mut().get_mut(at).and_then(|b| b.actions.get_mut(i)) {
                        if by_end { a.long = (t - a.at).max(0.0) } else { a.at = t }
                    }
                }
                if r.drag_stopped() {
                    self.stage.held = None;
                }
                let col = match &a.kind {
                    ActionKind::Move { .. } => Color32::from_rgb(52, 104, 168),
                    ActionKind::Home { .. } => Color32::from_rgb(60, 124, 130),
                    ActionKind::Show { .. } => Color32::from_rgb(112, 86, 150),
                    ActionKind::Colour { rgb, .. } => Color32::from_rgb((rgb[0] * 190.0) as u8, (rgb[1] * 190.0) as u8, (rgb[2] * 190.0) as u8),
                    ActionKind::View(_) => Color32::from_rgb(134, 104, 48),
                    ActionKind::Motion { .. } => Color32::from_rgb(64, 128, 78),
                };
                let on = self.stage.chosen == Some(i);
                painter.rect(bar, 3.0, col, egui::Stroke::new(if on { 2.0 } else { 1.0 }, if on { Color32::from_rgb(255, 176, 60) } else { Color32::from_rgb(20, 22, 28) }), egui::StrokeKind::Inside);
                let words = match &a.kind {
                    ActionKind::View(_) => "View".to_string(),
                    ActionKind::Motion { study } => study.clone(),
                    k => format!("{} {}", k.label(), self.names_of(k.bodies())),
                };
                painter.with_clip_rect(bar.shrink(2.0).intersect(painter.clip_rect())).text(bar.left_center() + egui::vec2(5.0, 0.0), egui::Align2::LEFT_CENTER, &words, egui::FontId::proportional(11.5), Color32::WHITE);
                r.on_hover_text(format!("{words}: {:.2} to {:.2} s. Drag it, or its end, to another time", a.at, a.end()));
            }
            painter.vline(x(self.stage.t), rect.y_range(), egui::Stroke::new(2.0, Color32::from_rgb(255, 176, 60)));
        });
        self.mark_handles(marks);
    }

    /// Arrows and a ring on what the chosen action moves, once the view shows where it ends up.
    pub(super) fn stage_handles(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        if !self.stage.on || self.stage.run.is_some() {
            return;
        }
        let Some(a) = self.stage.chosen.and_then(|i| self.board()?.actions.get(i)).cloned() else { return };
        let ActionKind::Move { bodies, by, about, axis, angle } = &a.kind else { return };
        if (a.end() - self.stage.t).abs() > 1e-6 {
            return;
        }
        let Some(place) = bodies.first().map(|b| self.stage.posed.as_ref().and_then(|p| p.1.places.get(b)).copied().unwrap_or(glam::DAffine3::IDENTITY)) else { return };
        let hub = place.transform_point3(*about);
        for (i, (key, dir, col)) in [("anim-x", DVec3::X, Color32::from_rgb(235, 80, 70)), ("anim-y", DVec3::Y, Color32::from_rgb(90, 200, 90)), ("anim-z", DVec3::Z, Color32::from_rgb(70, 140, 255))].into_iter().enumerate() {
            if let Some(v) = self.linear_handle(ui, painter, rect, size, key, hub, dir, by[i], col, false)
                && let Some(Action { kind: ActionKind::Move { by, .. }, .. }) = self.action_mut()
            {
                by[i] = v;
            }
        }
        let axis = axis.normalize_or(DVec3::Z);
        // a ring of 100 px round it
        let Some(px) = self.cam.project(hub, size) else { return };
        let ((o, v), (o2, v2)) = (self.cam.ray(px, size), self.cam.ray(px + DVec2::X, size));
        let depth = (hub - o).dot(v);
        let per = (o2 + v2 * (depth / v2.dot(v)) - (o + v * depth)).length();
        let side = axis.any_orthonormal_vector() * 100.0 * per;
        if let Some(v) = self.angle_handle(ui, painter, rect, size, "anim-turn", hub, axis, side, *angle)
            && let Some(Action { kind: ActionKind::Move { angle, .. }, .. }) = self.action_mut()
        {
            *angle = v;
        }
    }

    /// The right side of the workspace.
    pub(super) fn stage_panel(&mut self, ui: &mut egui::Ui) {
        let mut marks: Vec<(String, egui::Rect)> = vec![];
        ui.heading("Animation");
        let Some(b) = self.board().cloned() else {
            ui.label(RichText::new("A storyboard moves, turns, hides and colours parts and leads the view, by time. The design stays as it is.").weak());
            let r = ui.button("New storyboard");
            marks.push(("anim-first".into(), r.rect));
            if r.clicked() {
                self.new_board();
            }
            return self.mark_handles(marks);
        };
        let at = self.stage.at;
        ui.horizontal(|ui| {
            ui.label("Storyboard");
            let mut text = self.stage.naming.clone().unwrap_or_else(|| b.name.clone());
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(150.0));
            marks.push(("anim-name".into(), r.rect));
            if r.changed() {
                self.stage.naming = Some(text.clone());
            }
            if r.lost_focus() {
                self.stage.naming = None;
                if !text.trim().is_empty() && text.trim() != b.name {
                    self.boards_mut()[at].name = text.trim().into();
                }
            }
        });
        ui.horizontal(|ui| {
            for (key, words, tip, can) in [("copy", "Copy", "The same again as another storyboard", true), ("earlier", "Earlier", "Before the one before it", at > 0), ("later", "Later", "After the one after it", at + 1 < self.boards().len()), ("delete", "Delete", "Takes this storyboard out of the design", true)] {
                let r = ui.add_enabled(can, egui::Button::new(words)).on_hover_text(tip);
                marks.push((format!("anim-{key}"), r.rect));
                if !r.clicked() {
                    continue;
                }
                let all = self.boards_mut();
                match key {
                    "copy" => {
                        let name = (2..).map(|n| format!("{} {n}", b.name)).find(|n| !all.iter().any(|b| b.name.trim().eq_ignore_ascii_case(n))).expect("some number is free");
                        all.insert(at + 1, Storyboard { name, ..b.clone() });
                        self.show_board(at + 1);
                    }
                    "delete" => {
                        all.remove(at);
                        self.show_board(at.saturating_sub(1));
                    }
                    k => {
                        let to = if k == "earlier" { at - 1 } else { at + 1 };
                        all.swap(at, to);
                        self.show_board(to);
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            let mut rest = b.rest;
            ui.label("Rests at the end for");
            let r = ui.add(egui::DragValue::new(&mut rest).range(0.0..=600.0).speed(0.05).suffix(" s").update_while_editing(false));
            if r.changed()
                && let Some(b) = self.boards_mut().get_mut(at)
            {
                b.rest = rest;
            }
        });
        if let Some(s) = &self.scene {
            for m in missing(&self.doc, s, &b) {
                ui.colored_label(Color32::from_rgb(240, 180, 80), m);
            }
        }
        ui.separator();
        ui.strong("New actions");
        ui.horizontal(|ui| {
            ui.label("begin at the time shown and take");
            let r = ui.add(egui::DragValue::new(&mut self.stage.long).range(0.0..=600.0).speed(0.05).suffix(" s"));
            marks.push(("anim-long".into(), r.rect));
        });
        ui.horizontal(|ui| {
            ui.label("Explode by");
            let r = ui.add(egui::DragValue::new(&mut self.stage.apart).range(0.05..=20.0).speed(0.02)).on_hover_text("times how far each part is from the middle of all");
            marks.push(("anim-apart".into(), r.rect));
            for (i, (l, tip)) in [("every way", "away from the middle"), ("X", "along X only"), ("Y", "along Y only"), ("Z", "along Z only: up and down")].into_iter().enumerate() {
                let r = ui.selectable_value(&mut self.stage.along, i, l).on_hover_text(tip);
                marks.push((format!("anim-along{i}"), r.rect));
            }
        });
        let r = ui.checkbox(&mut self.stage.in_turn, "Explode one part after another");
        marks.push(("anim-turns".into(), r.rect));
        if let Some(i) = self.stage.chosen
            && let Some(a) = b.actions.get(i)
        {
            ui.separator();
            let mut new = a.clone();
            self.action_fields(ui, &mut new, &mut marks);
            if new != *a
                && let Some(a) = self.action_mut()
            {
                *a = new;
            }
            ui.horizontal(|ui| {
                let r = ui.button("See its end").on_hover_text("Goes to the time it is done; there it can be dragged in the view");
                marks.push(("anim-see".into(), r.rect));
                if r.clicked() {
                    self.stage_to(a.end());
                }
                let r = ui.button("Delete action");
                marks.push(("anim-drop".into(), r.rect));
                if r.clicked() {
                    self.sel.clear();
                    self.stage_delete();
                }
            });
        }
        ui.separator();
        self.publish_fields(ui, &mut marks);
        self.mark_handles(marks);
    }

    fn action_fields(&mut self, ui: &mut egui::Ui, a: &mut Action, marks: &mut Vec<(String, egui::Rect)>) {
        ui.strong(a.kind.label());
        let mut number = |ui: &mut egui::Ui, key: &str, v: &mut f64, range: std::ops::RangeInclusive<f64>, speed: f64, unit: &str| {
            let r = ui.add(egui::DragValue::new(v).range(range).speed(speed).max_decimals(3).suffix(unit).update_while_editing(false));
            marks.push((format!("anim-{key}"), r.rect));
        };
        ui.horizontal(|ui| {
            ui.label("From");
            number(ui, "at", &mut a.at, 0.0..=3600.0, 0.05, " s");
            ui.label("for");
            number(ui, "for", &mut a.long, 0.0..=3600.0, 0.05, " s");
            ui.checkbox(&mut a.even, "even speed").on_hover_text("else it starts and stops gently");
        });
        match &mut a.kind {
            ActionKind::Move { by, about, axis, angle, .. } => {
                egui::Grid::new("anim-move").num_columns(4).show(ui, |ui| {
                    ui.label("Moves by");
                    for (v, k) in [(&mut by.x, "by-x"), (&mut by.y, "by-y"), (&mut by.z, "by-z")] {
                        number(ui, k, v, -1e6..=1e6, 0.5, " mm");
                    }
                    ui.end_row();
                    ui.label("Turns by");
                    number(ui, "angle", angle, -36000.0..=36000.0, 1.0, "°");
                    ui.end_row();
                    ui.label("round");
                    for (v, k) in [(&mut about.x, "about-x"), (&mut about.y, "about-y"), (&mut about.z, "about-z")] {
                        number(ui, k, v, -1e6..=1e6, 0.5, " mm");
                    }
                    ui.end_row();
                    ui.label("along");
                    for (v, k) in [(&mut axis.x, "axis-x"), (&mut axis.y, "axis-y"), (&mut axis.z, "axis-z")] {
                        number(ui, k, v, -1.0..=1.0, 0.02, "");
                    }
                    ui.end_row();
                });
                ui.label(RichText::new("The place it turns round is the one in the design, and goes along with the part.").small().weak());
            }
            ActionKind::Colour { rgb, .. } => {
                ui.horizontal(|ui| {
                    ui.label("Colour");
                    ui.color_edit_button_rgb(rgb);
                });
            }
            ActionKind::Motion { study } => {
                egui::ComboBox::from_id_salt("anim-study").selected_text(study.as_str()).show_ui(ui, |ui| {
                    for m in &self.doc.motions {
                        ui.selectable_value(study, m.name.clone(), &m.name);
                    }
                });
            }
            ActionKind::View(v) => {
                let r = ui.button("Take the view as it is now");
                marks.push(("anim-retake".into(), r.rect));
                if r.clicked() {
                    *v = views::kept(&self.cam, "View".into());
                }
            }
            ActionKind::Home { .. } | ActionKind::Show { .. } => {}
        }
        let own = self.names_of(a.kind.bodies());
        let selected = self.stage_bodies();
        if let Some(bodies) = a.kind.bodies_mut() {
            ui.horizontal(|ui| {
                ui.label(format!("For {own}"));
                let r = ui.add_enabled(!selected.is_empty(), egui::Button::new("Take what is selected"));
                marks.push(("anim-take".into(), r.rect));
                if r.clicked() {
                    *bodies = selected.clone();
                }
            });
        }
    }

    fn publish_fields(&mut self, ui: &mut egui::Ui, marks: &mut Vec<(String, egui::Rect)>) {
        ui.strong("Publish video");
        if let Some(j) = &self.stage.job {
            let (done, all) = (j.done.load(Relaxed), j.all.load(Relaxed).max(1));
            ui.add(egui::ProgressBar::new(done as f32 / all as f32).text(format!("picture {done} of {all}")));
            let r = ui.button("Cancel");
            marks.push(("anim-cancel".into(), r.rect));
            if r.clicked() {
                j.stop.store(true, Relaxed);
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            return;
        }
        ui.horizontal(|ui| {
            for (i, (name, _, tip)) in FORMATS.iter().enumerate() {
                let r = ui.selectable_value(&mut self.stage.format, i, *name).on_hover_text(*tip);
                marks.push((format!("anim-format{i}"), r.rect));
            }
        });
        let coded = self.stage.format < 2;
        if coded && !*self.stage.coder.get_or_insert_with(has_ffmpeg) {
            ui.colored_label(Color32::from_rgb(240, 180, 80), "ffmpeg was not found on this computer, so this is not to be had. GIF and pictures are made by Construct itself.");
            if ui.button("Look again").clicked() {
                self.stage.coder = None;
            }
        }
        ui.horizontal(|ui| {
            let (w, h) = SIZES[self.stage.size];
            egui::ComboBox::from_id_salt("anim-size").selected_text(format!("{w} × {h}")).show_ui(ui, |ui| {
                for (i, (w, h)) in SIZES.iter().enumerate() {
                    ui.selectable_value(&mut self.stage.size, i, format!("{w} × {h}"));
                }
            });
            ui.add(egui::DragValue::new(&mut self.stage.fps).range(1.0..=120.0).max_decimals(0).suffix(" a second"));
        });
        ui.horizontal(|ui| {
            ui.label("Quality");
            for (i, (l, n)) in construct_render::QUALITY.iter().enumerate() {
                if let Some(n) = n {
                    ui.selectable_value(&mut self.stage.quality, i, *l).on_hover_text(format!("{n} samples per pixel"));
                }
            }
        });
        if self.boards().len() > 1 {
            ui.checkbox(&mut self.stage.every, "All storyboards, one after another");
        }
        self.annotated_ui(ui);
        ui.label(RichText::new("Rendered like a picture, with the light and ground of the Render workspace.").small().weak());
        let r = ui.add_enabled(!coded || self.stage.coder == Some(true), egui::Button::new("Publish…"));
        marks.push(("anim-publish".into(), r.rect));
        if r.clicked() {
            self.publish_dialog();
        }
    }

    fn publish_dialog(&mut self) {
        let Some(b) = self.board() else { return self.info("There is no storyboard to publish yet.") };
        let (_, ending, _) = FORMATS[self.stage.format];
        let clean: String = b.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
        let to = if ending.is_empty() {
            rfd::FileDialog::new().set_title("Folder for the pictures").pick_folder()
        } else {
            rfd::FileDialog::new().add_filter(FORMATS[self.stage.format].0, &[ending]).set_file_name(format!("{}.{ending}", clean.trim())).save_file()
        };
        if let Some(to) = to {
            self.publish(&to);
        }
    }

    /// Makes the video in the background.
    pub(super) fn publish(&mut self, to: &std::path::Path) {
        if self.stage.job.is_some() {
            return self.error("A video is being made already.");
        }
        let stories: Vec<Storyboard> = if self.stage.every { self.boards().to_vec() } else { self.board().cloned().into_iter().collect() };
        let (w, h) = SIZES[self.stage.size];
        let fps = self.stage.fps.round().clamp(1.0, 120.0);
        let mut st = self.raytrace.settings(w, h);
        st.samples = construct_render::QUALITY[self.stage.quality].1.unwrap_or(32) as usize;
        let film_to = match Film::create(to, w, h, fps) {
            Ok(f) => f,
            Err(e) => return self.error(e),
        };
        let (doc, otherwise, annotated) = (self.doc.clone(), self.render_camera(), self.raytrace.annotated);
        let mut gpu = self.card().map(|rs| (rs.device, rs.queue));
        let (done, all, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let (d2, a2, s2, to) = (done.clone(), all.clone(), stop.clone(), to.to_path_buf());
        let handle = std::thread::Builder::new().name("film".into()).spawn(move || -> Result<String, String> {
            let mut players = vec![];
            for s in &stories {
                let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
                construct_io::wire_engine(&mut e);
                let mut p = Player::new(e, &doc, s)?;
                p.annotated = annotated;
                players.push(p);
            }
            let mut draw = |sc: &construct_render::Scene, c: &construct_render::Camera| {
                // a card that fails leaves the rest to the processor
                if let Some((d, q)) = &gpu {
                    if let Ok(img) = construct_render::gpu::render_gpu(d, q, sc, c, &st) {
                        return Ok(img);
                    }
                    gpu = None;
                }
                Ok(construct_render::render_scene(sc, c, &st, None))
            };
            let n = film(&mut players, film_to, fps, otherwise, &mut draw, &mut |i, n| {
                d2.store(i, Relaxed);
                a2.store(n, Relaxed);
                !s2.load(Relaxed)
            })?;
            Ok(if n < a2.load(Relaxed) { "The video was given up.".into() } else { format!("Saved {} ({n} pictures, {:.1} s)", to.display(), n as f64 / fps) })
        });
        match handle {
            Ok(handle) => self.stage.job = Some(Job { done, all, stop, handle }),
            Err(e) => self.error(format!("The video could not be begun: {e}")),
        }
    }

    fn film_done(&mut self) {
        if self.stage.job.as_ref().is_some_and(|j| j.handle.is_finished())
            && let Some(j) = self.stage.job.take()
        {
            match j.handle.join() {
                Ok(Ok(m)) => self.info(m),
                Ok(Err(e)) => self.error(format!("The video stopped: {e}")),
                Err(_) => self.error("The video stopped: the render failed."),
            }
        }
    }

    /// For a scripted run: what the workspace has.
    pub(super) fn stage_report(&self) {
        let s = &self.stage;
        println!("animation: at {} chosen {:?} t {:.2} playing {} boards {:?}", s.at, s.chosen, s.t, s.run.is_some(), self.doc.storyboards.iter().map(|b| (&b.name, b.actions.iter().map(|a| format!("{} {:.2}+{:.2} {}", a.kind.label(), a.at, a.long, self.names_of(a.kind.bodies()))).collect::<Vec<_>>())).collect::<Vec<_>>());
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::{Run, folder, sized};
    use super::*;

    /// A cube of 10 at the corner and one 30 mm along.
    fn two() -> (Run, BodyId, BodyId) {
        let mut r = Run::new();
        let a = r.a.apply(Command::AddFeature { name: None, kind: sized("10"), index: None }).unwrap().feature.unwrap();
        let mut kind = sized("10");
        if let FeatureKind::Primitive { origin, .. } = &mut kind {
            origin[0] = "30".into();
        }
        let b = r.a.apply(Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
        r.shown();
        r.a.set_space(Space::Animation);
        r.frame(vec![]);
        r.frame(vec![]);
        (r, BodyId(a, 0), BodyId(b, 0))
    }

    /// The least corner of a body in the view.
    fn low(r: &mut Run, b: BodyId) -> DVec3 {
        let mut out = DVec3::ZERO;
        r.a.staged(|a| out = a.scene.as_ref().unwrap().body(b).unwrap().mesh.positions.iter().fold(DVec3::INFINITY, |l, p| l.min(DVec3::from(p.map(f64::from)))));
        out
    }

    fn frames(r: &mut Run, n: usize) {
        (0..n).for_each(|_| r.frame(vec![]));
    }

    #[test]
    fn a_part_is_moved_tool_first_and_the_design_stays() {
        let (mut r, _, b) = two();
        let was = serde_json::to_string(&r.a.doc.features).unwrap();
        r.a.run_tool("anim_move");
        frames(&mut r, 1);
        assert_eq!(r.a.doc.storyboards.len(), 1, "it began a storyboard by itself");
        assert!(r.a.stage.waits.is_some());
        r.click_on(DVec3::new(35.0, 0.0, 5.0));
        frames(&mut r, 3);
        let actions = r.a.doc.storyboards[0].actions.clone();
        assert!(matches!(&actions[..], [_, Action { kind: ActionKind::Move { bodies, about, .. }, .. }] if *bodies == [b] && about.distance(DVec3::new(35.0, 5.0, 5.0)) < 1e-6), "{actions:?}");
        // drawn up by its arrow
        let from = r.a.handle_rects["anim-z"].center();
        r.drag(from, from - egui::vec2(0.0, 60.0), Default::default());
        frames(&mut r, 2);
        let ActionKind::Move { by, .. } = r.a.doc.storyboards[0].actions[1].kind.clone() else { panic!() };
        assert!(by.z > 2.0 && by.x == 0.0 && by.y == 0.0, "{by}");
        assert!((low(&mut r, b) - DVec3::new(30.0, 0.0, by.z)).length() < 1e-4);
        // the design has it where it was, and so has all that reads it
        assert_eq!(serde_json::to_string(&r.a.doc.features).unwrap(), was);
        assert_eq!(construct_io::animation::middle(r.a.scene.as_ref().unwrap(), b), DVec3::new(35.0, 5.0, 5.0));
        // one step back takes the drag back, another the action
        r.a.undo();
        assert!(matches!(r.a.doc.storyboards[0].actions[1].kind, ActionKind::Move { by: DVec3::ZERO, .. }));
        r.a.undo();
        assert_eq!(r.a.doc.storyboards[0].actions.len(), 1);
        // in another workspace nothing is moved
        r.a.redo();
        r.a.redo();
        r.a.set_space(Space::Design);
        frames(&mut r, 2);
        assert_eq!(low(&mut r, b), DVec3::new(30.0, 0.0, 0.0));
        assert_eq!(r.a.stage.count, 0);
    }

    #[test]
    fn it_plays_and_the_timeline_is_dragged() {
        let (mut r, a, b) = two();
        r.a.sel = vec![Sel::Body(b)];
        r.a.stage.long = 0.4;
        r.a.run_tool("anim_hide");
        frames(&mut r, 2);
        assert!((r.a.doc.storyboards[0].actions[1].long, r.a.stage.t) == (0.0, 0.0));
        r.a.stage.long = 1.0;
        r.a.run_tool("anim_explode");
        frames(&mut r, 2);
        // the middle of both is at 20, 15 from each
        assert!((low(&mut r, a).x + 15.0).abs() < 1e-4, "{}", low(&mut r, a));
        // along the timeline by its bar, to a round time
        let bar = r.a.handle_rects["anim-bar2"];
        r.drag(bar.center(), bar.center() + egui::vec2(bar.width(), 0.0), Default::default());
        frames(&mut r, 2);
        let moved = &r.a.doc.storyboards[0].actions[2];
        assert!((moved.at - 1.0).abs() < 0.06 && moved.long == 1.0, "{moved:?}");
        // and longer by its end
        let bar = r.a.handle_rects["anim-bar2"];
        r.drag(bar.right_center() - egui::vec2(3.0, 0.0), bar.right_center() + egui::vec2(bar.width() / 2.0, 0.0), Default::default());
        frames(&mut r, 2);
        let moved = &r.a.doc.storyboards[0].actions[2];
        assert!((moved.long - 1.5).abs() < 0.06 && moved.at < 1.1, "{moved:?}");
        r.click("anim-start");
        frames(&mut r, 1);
        assert_eq!(r.a.stage.t, 0.0);
        r.click("anim-play");
        std::thread::sleep(std::time::Duration::from_millis(150));
        frames(&mut r, 1);
        assert!(r.a.stage.t >= 0.15 && r.a.stage.runs());
        r.click("anim-play");
        assert!(!r.a.stage.runs());
        // the chosen one goes with Delete, and no feature of the design with it
        r.click("anim-bar2");
        r.key(egui::Key::Delete, egui::Modifiers::NONE);
        frames(&mut r, 2);
        assert!(r.a.doc.storyboards[0].actions.len() == 3 && r.a.doc.features.len() == 2);
    }

    #[test]
    fn the_view_is_led_and_can_be_turned_in_between() {
        let (mut r, ..) = two();
        r.click("anim-add");
        frames(&mut r, 2);
        let first = r.a.cam.yaw;
        r.a.stage_to(1.0);
        frames(&mut r, 1);
        r.a.cam.yaw += 1.0;
        frames(&mut r, 2);
        assert!((r.a.cam.yaw - first - 1.0).abs() < 1e-9, "not taken back while the time stands");
        r.a.run_tool("anim_view");
        frames(&mut r, 2);
        assert_eq!(r.a.stage.t, 2.0);
        r.a.stage_to(1.5);
        frames(&mut r, 1);
        let way = (r.a.cam.yaw - first).rem_euclid(std::f64::consts::TAU);
        assert!((way - 0.5).abs() < 1e-6, "{way}");
        // at the beginning it only takes the view it begins with anew
        r.a.stage_to(0.0);
        frames(&mut r, 1);
        r.a.run_tool("anim_view");
        frames(&mut r, 1);
        assert_eq!(r.a.doc.storyboards[0].actions.len(), 2);
    }

    #[test]
    fn a_video_is_made_in_the_background() {
        let (mut r, _, b) = two();
        r.a.sel = vec![Sel::Body(b)];
        r.a.stage.long = 0.2;
        r.a.run_tool("anim_colour");
        frames(&mut r, 2);
        r.a.boards_mut()[0].rest = 0.0;
        frames(&mut r, 1);
        let dir = folder("film").join("pictures");
        (r.a.stage.size, r.a.stage.fps) = (0, 10.0);
        r.a.raytrace.quality = 0;
        r.a.publish(&dir);
        assert!(r.a.stage.job.is_some(), "{:?}", r.a.log.last());
        let since = Instant::now();
        while r.a.stage.job.is_some() {
            assert!(since.elapsed().as_secs() < 200);
            std::thread::sleep(std::time::Duration::from_millis(20));
            r.a.film_done();
        }
        assert!(r.a.log.last().unwrap().0.contains("3 pictures"), "{:?}", r.a.log.last());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        // and never over what is there
        r.a.publish(&dir);
        assert!(r.a.stage.job.is_none() && r.a.log.last().unwrap().0.contains("already exists"));
    }

    /// A cylinder, a clear cube, a cube with a face marked and one that is hidden, all of them
    /// moved, turned and coloured by a storyboard.
    // (each waits for the model after a storyboard is set: one that comes later moves the bodies anew, and for one frame there
    // is nothing to point at)
    fn stage() -> (Run, Vec<BodyId>) {
        let mut r = Run::new();
        r.a.show_grid = false;
        let mut ids = vec![];
        for (i, kind) in [PrimitiveKind::Cylinder { radius: "8".into(), height: "20".into() }, PrimitiveKind::Box { x: "14".into(), y: "14".into(), z: "14".into() }, PrimitiveKind::Box { x: "10".into(), y: "12".into(), z: "16".into() }, PrimitiveKind::Sphere { radius: "6".into() }].into_iter().enumerate() {
            let origin = [format!("{}", 25 * i), "0".into(), "0".into()];
            let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin, op: BodyOp::NewBody, targets: vec![] };
            ids.push(BodyId(r.a.apply(Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0));
        }
        r.a.doc.body_finishes.insert(ids[1], construct_model::look::Surface { metal: 0.0, roughness: 0.1, clear: 0.8 });
        r.shown();
        let action = |at, kind| Action { at, long: 1.0, even: true, kind };
        let go = |b: BodyId, by: [f64; 3], angle: f64| ActionKind::Move { bodies: vec![b], by: by.into(), about: DVec3::new(20.0, 3.0, 5.0), axis: DVec3::new(1.0, 2.0, 0.5), angle };
        let actions = vec![
            action(0.0, go(ids[0], [5.0, -12.0, 9.0], 70.0)),
            action(0.0, go(ids[1], [-20.0, 4.0, 3.0], -40.0)),
            action(0.0, go(ids[2], [3.0, 14.0, -6.0], 25.0)),
            action(0.0, ActionKind::Colour { bodies: vec![ids[0], ids[2]], rgb: [0.9, 0.3, 0.1] }),
            action(0.0, ActionKind::Show { bodies: vec![ids[3]], on: false }),
        ];
        r.a.apply(Command::SetStoryboards { storyboards: vec![Storyboard { actions, ..Storyboard::new("S") }] }).unwrap();
        r.shown();
        r.a.set_space(Space::Animation);
        (r.a.cam.target, r.a.cam.distance) = (DVec3::new(25.0, 0.0, 8.0), 120.0);
        frames(&mut r, 3);
        (r, ids)
    }

    /// As it was before bodies had places: all vertices where the storyboard has them.
    fn plainly(a: &mut App) {
        a.staged(|a| {
            (a.stage.quick, a.stand, a.drawn_of, a.draw_key) = (false, Default::default(), None, 0);
            a.rebuild_draw();
        });
    }

    /// Bodies drawn at their places look as those made there: turned, coloured, clear, marked,
    /// hidden, with their edges and in each style, on both kinds of graphics; and no vertex is
    /// made for it.
    #[test]
    fn bodies_at_their_places_look_as_if_made_there() {
        let Some(_alone) = super::super::frames::alone() else { return };
        let mut cards = 0;
        for rs in super::super::frames::cards() {
            cards += 1;
            let screen = super::super::frames::Screen::new(rs);
            let (mut r, ids) = stage();
            let before = screen.see(&r.a);
            for (style, marked) in [(crate::gpu::Style::ShadedEdges, false), (crate::gpu::Style::ShadedEdges, true), (crate::gpu::Style::ShadedHidden, true), (crate::gpu::Style::Wireframe, true)] {
                r.a.ui_cfg.visual_style = style.index();
                r.a.stage_to(0.0);
                r.a.sel.clear();
                if marked {
                    let s = r.a.scene.as_ref().unwrap();
                    let b = s.body(ids[2]).unwrap();
                    let hint = Hint { point: DVec3::ZERO, dir: DVec3::Z, of: 0 };
                    r.a.sel = vec![Sel::Face { body: ids[2], name: b.face_names[0].clone(), hint }, Sel::Edge { body: ids[2], name: b.edge_names[3].clone(), hint }, Sel::Body(ids[1])];
                }
                frames(&mut r, 2);
                let made = r.a.draw.clone();
                assert!(!marked || r.a.top.marked.len() > 1);
                let apart = |a: &[[u8; 3]], b: &[[u8; 3]]| a.iter().zip(b).filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 2)).count();
                let seen = [0.35, 1.0].map(|t| {
                    r.a.stage_to(t);
                    // as it moves, and as it stands
                    frames(&mut r, 1);
                    let moving = screen.see(&r.a);
                    frames(&mut r, 2);
                    let still = screen.see(&r.a);
                    assert!(Arc::ptr_eq(&made, &r.a.draw), "vertices were made anew");
                    assert_eq!(apart(&moving, &still), 0);
                    (t, still)
                });
                for (t, still) in seen {
                    r.a.stage_to(t);
                    plainly(&mut r.a);
                    // (places are rounded otherwise: a pixel on a border may go to the other side)
                    let n = apart(&still, &screen.see(&r.a));
                    println!("{style:?} marked {marked} at {t}: {n} pixels differ, {} from where they were", apart(&still, &before));
                    assert!(n < 60 && apart(&still, &before) > 3000, "{style:?} {marked} {t}: {n}");
                }
                (r.a.draw_key, r.a.drawn_of) = (0, None);
                r.a.stage_to(0.0);
                frames(&mut r, 2);
            }
        }
        println!("{cards} kinds of graphics");
    }

    /// What is pointed at and clicked is the body where it is drawn, also in the middle of a
    /// movement; and the grain of wood goes with its body.
    #[test]
    fn a_moved_body_is_picked_where_it_is_and_keeps_its_grain() {
        let Some(_alone) = super::super::frames::alone() else { return };
        let (mut r, ids) = stage();
        r.a.stage_to(1.0);
        frames(&mut r, 2);
        let body = |r: &Run| match &r.a.hover { Some(Hit::Face { body, .. } | Hit::Edge { body, .. }) => Some(*body), _ => None };
        let place = r.a.stage.posed.as_ref().unwrap().1.places[&ids[0]];
        let (was, now) = (DVec3::new(0.0, 0.0, 10.0), place.transform_point3(DVec3::new(0.0, 0.0, 10.0)));
        // a corner it had at rest that is seen well beside all it covers now
        let corners: Vec<DVec3> = r.a.scene.as_ref().unwrap().body(ids[0]).unwrap().mesh.positions.iter().map(|p| DVec3::from(p.map(f64::from))).collect();
        let on = |p: DVec3| r.a.cam.project(p, r.a.viewport_size).unwrap();
        let (lo, hi) = corners.iter().map(|p| on(place.transform_point3(*p))).fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |b, p| (b.0.min(p), b.1.max(p)));
        let left = *corners.iter().find(|p| on(**p).cmplt(lo - 10.0).any() || on(**p).cmpgt(hi + 10.0).any()).unwrap();
        for (at, want) in [(now, true), (left, false)] {
            let px = r.a.cam.project(at, r.a.viewport_size).unwrap();
            let (was, cam) = (r.a.viewport_rect, r.a.cam);
            let px = was.min + egui::vec2(px.x as f32, px.y as f32);
            r.frame(vec![egui::Event::PointerMoved(px)]);
            frames(&mut r, 1);
            // (failed once on a build machine and could not be made to fail again: it says all it can)
            let a = &r.a;
            let about = || format!("{at} at {px}: over a corner {}, a part {}, a feature {:?}; view {was} then {}, camera kept {}; asked {} sent {} have {}; in the way {:?}; said {:?}", a.over_vertex.is_some(), a.over_part.is_some(), a.over_feature, a.viewport_rect, a.cam.eye_dir() == cam.eye_dir() && a.cam.distance == cam.distance && a.cam.target == cam.target, a.want, a.sent, a.scene_rev, r.ctx.layer_id_at(px), a.log.last());
            assert_eq!(body(&r) == Some(0), want, "{}", about());
        }
        // clicked in the very frame it comes to stand elsewhere
        r.a.sel.clear();
        let there = pose_at(r.a.scene.as_ref().unwrap(), r.a.board().unwrap(), 0.4).places[&ids[0]].transform_point3(was);
        r.a.stage_to(0.4);
        r.click_on(there);
        assert!(matches!(r.a.sel[..], [Sel::Face { body, .. } | Sel::Edge { body, .. }] if body == ids[0]), "{:?}", r.a.sel);
        // wood, and the view moved as the body is
        let Some(rs) = super::super::frames::cards().next() else { return };
        let screen = super::super::frames::Screen::new(rs);
        let (mut r, ids) = stage();
        r.a.doc.body_textures.insert(ids[2], "Wood".into());
        let by = DVec3::new(7.0, -30.0, 11.0);
        let go = Action { at: 0.0, long: 1.0, even: true, kind: ActionKind::Move { bodies: ids.clone(), by, about: DVec3::ZERO, axis: DVec3::Z, angle: 0.0 } };
        r.a.apply(Command::SetStoryboards { storyboards: vec![Storyboard { actions: vec![go], ..Storyboard::new("S") }] }).unwrap();
        r.shown();
        r.a.stage_to(0.0);
        frames(&mut r, 3);
        let rest = screen.see(&r.a);
        r.a.stage_to(1.0);
        r.a.cam.target += by;
        frames(&mut r, 2);
        let moved = screen.see(&r.a);
        let apart = |a: &[[u8; 3]], b: &[[u8; 3]]| a.iter().zip(b).filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 2)).count();
        let n = apart(&rest, &moved);
        plainly(&mut r.a);
        let swims = apart(&rest, &screen.see(&r.a));
        println!("wood moved with the view: {n} pixels differ, made there {swims}");
        assert!(n < 60 && swims > 1000, "{n} {swims}");
    }

    #[test]
    #[ignore = "a measurement: CONSTRUCT_LARGE=1000000 cargo test -p construct-app moving_bodies -- --ignored --nocapture"]
    fn how_long_moving_bodies_take() {
        let Some(_alone) = super::super::frames::alone() else { return };
        let Some(rs) = super::super::frames::card() else { return eprintln!("no graphics card") };
        let screen = super::super::frames::Screen::new(rs);
        let size = std::env::var("CONSTRUCT_LARGE").unwrap_or("1000000".into());
        let mut r = super::super::frames::large(&size);
        r.shown();
        let ids: Vec<BodyId> = r.a.scene.as_ref().unwrap().bodies.iter().map(|b| b.id).collect();
        let actions = ids.iter().enumerate().map(|(i, b)| Action { at: 0.0, long: 10.0, even: true, kind: ActionKind::Move { bodies: vec![*b], by: DVec3::new(1.0, 2.0, 0.1 * i as f64), about: DVec3::ZERO, axis: DVec3::Z, angle: 30.0 } }).collect();
        r.a.apply(Command::SetStoryboards { storyboards: vec![Storyboard { actions, ..Storyboard::new("S") }] }).unwrap();
        r.shown();
        r.a.set_space(Space::Animation);
        (r.a.cam.target, r.a.cam.distance) = (DVec3::new(50.0, 50.0, 0.0), 160.0);
        frames(&mut r, 3);
        screen.draw(&r.a);
        let mut time = |f: &mut dyn FnMut(&mut Run, usize)| {
            let mut all: Vec<f64> = (0..15).map(|i| { let t = Instant::now(); f(&mut r, i); screen.draw(&r.a); t.elapsed().as_secs_f64() * 1e3 }).collect();
            all.sort_by(f64::total_cmp);
            all[all.len() / 2]
        };
        let quick = time(&mut |r, i| { r.a.stage_to(1.0 + i as f64 * 0.1); frames(r, 1) });
        let stops = time(&mut |r, i| { r.a.stage_to(3.0 + i as f64 * 0.1); frames(r, 2) });
        let plain = time(&mut |r, i| { r.a.stage_to(5.0 + i as f64 * 0.1); plainly(&mut r.a) });
        println!("{size}, {} bodies, all moving; ms a frame with the card: at places {quick:.1}, with the frame after it in which it stands {stops:.1}, all vertices anew {plain:.1} (without the window)", ids.len());
    }

    #[test]
    fn rows_ticks_and_times() {
        let a = |at: f64, long: f64| Action { at, long, even: false, kind: ActionKind::Motion { study: "m".into() } };
        assert_eq!(rows(&[a(0.0, 1.0), a(1.0, 1.0), a(0.5, 2.0), a(1.9, 0.0), a(3.0, 0.0)], 0.2), [0, 0, 1, 2, 0]);
        assert_eq!((tick(100.0, 46.0), tick(10.0, 46.0)), (0.5, 5.0));
        assert_eq!((snapped(1.02, &[], 0.1), snapped(1.02, &[1.07], 0.1), snapped(-3.0, &[], 0.1)), (1.0, 1.07, 0.0));
    }
}
