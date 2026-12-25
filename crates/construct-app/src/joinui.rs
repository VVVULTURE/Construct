//! The panel of the Generative workspace: a part between chosen places, from nothing. Places are picked
//! in the view before or after the button that adds them.
use super::light::{Effort, Finished, Num, Work, maybe, thickness_for, warm_ui, wishes_missing, wishes_ui};
use super::sim::{NEED, Step, amount_field, mark, material_combo, step, three_fields};
use super::*;
use construct_generative::Lightest;
use construct_model::generative::{AreaShape, JoinAct, JoinArea, JoinClear, JoinLoads, JoinPlace, JoinPoint, JoinRoom, JoinSpot, JoinStudy, Pad, Verdict};
use construct_params::Dim;

const EFFORT: Effort = [("Quick", 80), ("Normal", 250), ("Long (lighter, mostly)", 500)];

/// What the next picks in the view are for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Adding {
    Bodies,
    Faces,
    Clear,
}

#[derive(Default)]
pub(super) struct JoinUi {
    /// The study being edited, and which of the design's it is; one past them for a new one.
    pub(super) draft: Option<JoinStudy>,
    which: usize,
    /// The load case on show.
    pub(super) case: usize,
    /// The area to keep out of that has its knobs in the view.
    pub(super) area: usize,
    /// The tool of the toolbar that was pressed.
    pressed: Option<&'static str>,
    adding: Option<Adding>,
    /// The smallest thickness was typed and no longer follows the places' size.
    by_hand: bool,
    pub(super) work: Work<JoinStudy>,
}

impl JoinUi {
    pub fn running(&self) -> bool {
        self.work.running()
    }
    /// A tool of the toolbar, which does what the button in the panel does.
    pub fn press(&mut self, tool: &str) {
        self.pressed = ["gen_bodies", "gen_faces", "gen_point", "gen_clear"].into_iter().find(|t| *t == tool);
    }
    pub fn stop_picking(&mut self) {
        self.adding = None;
    }
}

fn fresh(names: &[String]) -> JoinStudy {
    let name = (1..).map(|n| format!("Join {n}")).find(|n| !names.contains(n)).expect("some number is free");
    let mut s = JoinStudy { name, cases: vec![JoinLoads { name: "Load case 1".into(), ..Default::default() }], ..Default::default() };
    s.wishes.steps = EFFORT[1].1;
    s
}

/// What a study still needs, by step.
fn missing(s: &JoinStudy, there: &dyn Fn(BodyId) -> bool, cell: Option<f64>, num: Num) -> Vec<(u8, &'static str)> {
    let mut out = Vec::new();
    let len = |t: &str| num(t, Dim::LENGTH);
    let none = |t: &str| t.trim().is_empty();
    if s.places.len() < 2 {
        out.push((1, "choose at least two places to join"));
    }
    for p in &s.places {
        match &p.spot {
            JoinSpot::Body(b) if !there(*b) => out.push((1, "a place's body is not in the design any more: remove the place")),
            JoinSpot::Faces(f) if f.iter().any(|f| !there(f.body)) => out.push((1, "a place's body is not in the design any more: remove the place")),
            JoinSpot::Point { at, pad } => {
                if matches!(at, JoinPoint::At(t) if t.iter().any(|t| len(t).is_none())) {
                    out.push((1, "enter where the point is"));
                }
                let ok = |t: &str| len(t).is_some_and(|v| v > 0.0);
                let fine = match pad {
                    Pad::Ball { radius } => ok(radius),
                    Pad::Disc { radius, thickness, hole, .. } => ok(radius) && ok(thickness) && (none(hole) || len(hole).zip(len(radius)).is_some_and(|(h, r)| h >= 0.0 && h < r)),
                };
                if !fine {
                    out.push((1, "enter the size of the point's pad"));
                }
            }
            _ => {}
        }
    }
    if s.unloaded && none(&s.wishes.fills) {
        out.push((5, "say how much material it may take"));
    }
    if s.cases.is_empty() && !s.unloaded {
        out.push((2, "add a load case"));
    }
    for c in s.cases.iter().filter(|_| !s.unloaded) {
        if c.acts.iter().all(|a| a.hold == [false; 3]) {
            out.push((2, "choose a place that is held"));
        }
        let pushes = |a: &JoinAct| a.force.is_some() || a.moment.is_some() || !none(&a.pressure);
        if !c.acts.iter().any(pushes) && c.gravity.is_none() {
            out.push((2, "add a force, a moment or the weight"));
        }
        let amounts = c.acts.iter().flat_map(|a| a.force.iter().chain(&a.moment).flatten()).chain(c.gravity.iter().flatten());
        if amounts.chain(c.acts.iter().map(|a| &a.pressure)).any(|t| !none(t) && num(t, Dim::NONE).is_none()) || c.acts.iter().flat_map(|a| a.at.iter().flatten()).any(|t| !none(t) && len(t).is_none()) {
            out.push((2, "enter the amounts of the loads"));
        }
        if !none(&c.rise) && num(&c.rise, Dim::NONE).is_none() {
            out.push((2, "enter how much warmer it is"));
        }
        if !none(&c.yields) && !num(&c.yields, Dim::NONE).is_some_and(|y| y > 0.0) {
            out.push((2, "enter the yield stress at that temperature, or leave it empty"));
        }
    }
    if s.clear.iter().any(|c| !there(c.body)) {
        out.push((3, "a body to stay clear of is not in the design any more: remove it"));
    }
    if s.clear.iter().any(|c| !none(&c.distance) && !len(&c.distance).is_some_and(|d| d >= 0.0)) {
        out.push((3, "enter the distance to stay clear"));
    }
    let over = |t: &str| len(t).is_some_and(|v| v > 0.0);
    if s.areas.iter().any(|a| a.at.iter().any(|t| len(t).is_none()) || !match &a.shape { AreaShape::Box { size } => size.iter().all(|t| over(t)), AreaShape::Cylinder { radius, length, .. } => over(radius) && over(length), AreaShape::Ball { radius } => over(radius) }) {
        out.push((3, "enter where the area to keep out of is, and its size"));
    }
    if matches!(&s.room, JoinRoom::Round(m) if !none(m) && !len(m).is_some_and(|m| m >= 0.0)) || matches!(&s.room, JoinRoom::Body(b) if !there(*b)) {
        out.push((4, "enter the margin of the room, or choose another body"));
    }
    out.extend(wishes_missing(&s.wishes, 5, cell, num).into_iter().filter(|m| !(s.unloaded && m.0 == 5 && none(&s.wishes.fills))));
    out.dedup();
    out
}

/// Takes a place out of a study, with all that is said of it.
fn remove_place(s: &mut JoinStudy, i: usize) {
    s.places.remove(i);
    for c in &mut s.cases {
        c.acts.retain(|a| a.place != i);
        c.acts.iter_mut().filter(|a| a.place > i).for_each(|a| a.place -= 1);
    }
}

/// What is said of a place in a load case; made when there is nothing yet.
fn act(c: &mut JoinLoads, place: usize) -> &mut JoinAct {
    let i = c.acts.iter().position(|a| a.place == place).unwrap_or_else(|| {
        c.acts.push(JoinAct { place, ..Default::default() });
        c.acts.len() - 1
    });
    &mut c.acts[i]
}

/// Adds bodies as places, each once.
fn add_bodies(s: &mut JoinStudy, bodies: &[(BodyId, String)]) {
    for (b, name) in bodies {
        if !s.places.iter().any(|p| p.spot == JoinSpot::Body(*b)) {
            s.clear.retain(|c| c.body != *b);
            s.places.push(JoinPlace { name: name.clone(), spot: JoinSpot::Body(*b) });
        }
    }
}

/// An area in the middle between the places, a third as large as what lies between them.
fn new_area(s: &JoinStudy, lo: DVec3, hi: DVec3) -> JoinArea {
    let mm = |v: f64| format!("{} mm", super::sim::trim((v * 10.0).round() / 10.0));
    let name = (1..).map(|i| format!("Area {i}")).find(|n| s.areas.iter().all(|a| a.name != *n)).unwrap_or_default();
    let size = ((hi - lo) / 3.0).max(DVec3::splat(((hi - lo).max_element() / 10.0).max(1.0)));
    JoinArea { name, at: ((lo + hi) / 2.0).to_array().map(mm), shape: AreaShape::Box { size: size.to_array().map(mm) } }
}

/// An area to keep out of: its name, kind, middle and sizes. Whether it is to go.
fn area_ui(ui: &mut egui::Ui, a: &mut JoinArea) -> bool {
    let mut gone = false;
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut a.name).desired_width(80.0));
        gone = ui.small_button("Remove").clicked();
    });
    ui.horizontal(|ui| {
        // what is known of its size goes on to the next kind
        let size = match &a.shape {
            AreaShape::Box { size } => size.clone(),
            AreaShape::Cylinder { axis, radius, length } => { let mut t = [0; 3].map(|_| format!("2 * ({radius})")); t[*axis as usize % 3] = length.clone(); t }
            AreaShape::Ball { radius } => [0; 3].map(|_| format!("2 * ({radius})")),
        };
        let half = |t: &String| t.strip_prefix("2 * (").and_then(|t| t.strip_suffix(')')).map_or(format!("({t}) / 2"), String::from);
        let now = match a.shape { AreaShape::Box { .. } => 0, AreaShape::Cylinder { .. } => 1, AreaShape::Ball { .. } => 2 };
        for (i, l) in ["box", "cylinder", "ball"].into_iter().enumerate() {
            let r = ui.selectable_label(now == i, l);
            mark(ui, &format!("join-area-{l}"), &r);
            if r.clicked() && now != i {
                a.shape = match i {
                    0 => AreaShape::Box { size: size.clone() },
                    1 => AreaShape::Cylinder { axis: 2, radius: half(&size[0]), length: size[2].clone() },
                    _ => AreaShape::Ball { radius: half(&size[0]) },
                };
            }
        }
    });
    three_fields(ui, "middle", &mut a.at, "", Some("join-area-at"));
    let one = |ui: &mut egui::Ui, l: &str, t: &mut String| {
        ui.horizontal(|ui| {
            ui.label(l);
            let r = amount_field(ui, t, 50.0);
            mark(ui, &format!("join-area-{l}"), &r);
        });
    };
    match &mut a.shape {
        AreaShape::Box { size } => three_fields(ui, "size", size, "", Some("join-area-size")),
        AreaShape::Cylinder { axis, radius, length } => {
            ui.horizontal(|ui| {
                ui.label("along");
                for (i, l) in ["x", "y", "z"].into_iter().enumerate() {
                    ui.selectable_value(axis, i as u8, l);
                }
            });
            one(ui, "radius", radius);
            one(ui, "length", length);
        }
        AreaShape::Ball { radius } => one(ui, "radius", radius),
    }
    gone
}

fn add_clear(s: &mut JoinStudy, bodies: &[(BodyId, String)]) {
    for (b, _) in bodies {
        let place = s.places.iter().any(|p| p.spot == JoinSpot::Body(*b));
        if !place && !s.clear.iter().any(|c| c.body == *b) {
            s.clear.push(JoinClear { body: *b, distance: "2 mm".into() });
        }
    }
}

/// X, Y and Z that are there when a box is ticked.
fn three_maybe(ui: &mut egui::Ui, key: &str, label: &str, unit: &str, v: &mut Option<[String; 3]>, first: [&str; 3]) {
    let mut on = v.is_some();
    let r = ui.checkbox(&mut on, label);
    mark(ui, key, &r);
    if r.changed() {
        *v = on.then(|| first.map(String::from));
    }
    if let Some(v) = v {
        ui.indent(ui.scope_id().with(key), |ui| three_fields(ui, "", v, unit, Some(key)));
    }
}

impl App {
    pub(super) fn join_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Which places should hang together? Makes the lightest part between them, from nothing.").weak());
        let mut l = std::mem::take(&mut self.sim.join);
        let names: Vec<String> = self.doc.joins.iter().map(|j| j.name.clone()).collect();
        let mut s = l.draft.take().unwrap_or_else(|| {
            l.which = l.which.min(names.len());
            l.by_hand = l.which < names.len();
            self.doc.joins.get(l.which).cloned().unwrap_or_else(|| fresh(&names))
        });
        let mut other = None;
        ui.horizontal(|ui| {
            ui.label("Study");
            ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(120.0));
            if !names.is_empty() {
                egui::ComboBox::from_id_salt("join-which").selected_text("…").width(30.0).show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        if ui.selectable_label(i == l.which, n).clicked() {
                            other = Some(i);
                        }
                    }
                    if ui.selectable_label(l.which == names.len(), "New study").clicked() {
                        other = Some(names.len());
                    }
                });
            }
        });

        let sc = self.scene.clone();
        let num = |t: &str, d: Dim| sc.as_ref().and_then(|s| s.params.eval_field(t, d).ok()).filter(|v| v.is_finite());
        let body = |b: BodyId| sc.as_ref().and_then(|s| s.body(b)).map(|b| b.name.clone());
        let there = |b: BodyId| body(b).is_some();
        // a body nobody named is better known by the feature that made it
        let called = |b: BodyId, n: String| if self.doc.body_names.contains_key(&b) { n } else { self.doc.feature(self.doc.maker(b.0)).map_or(n, |f| f.name.clone()) };
        let named = |v: Vec<BodyId>| -> Vec<(BodyId, String)> { v.into_iter().filter_map(|b| body(b).map(|n| (b, called(b, n)))).collect() };
        // picked while a button waits for it, or before the button is pressed
        let (bodies, faces) = (named(self.sel_bodies()), self.sel_faces());
        let corner = self.sel.iter().find_map(|s| if let Sel::Vertex { at, .. } = s { Some(*at) } else { None });
        let used = std::cell::Cell::new(false);
        let take = |what: Adding, s: &mut JoinStudy| match what {
            Adding::Bodies if !bodies.is_empty() => { add_bodies(s, &bodies); true }
            Adding::Clear if !bodies.is_empty() => { add_clear(s, &bodies); true }
            Adding::Faces if !faces.is_empty() => {
                let n = s.places.iter().filter(|p| matches!(p.spot, JoinSpot::Faces(_))).count() + 1;
                s.places.push(JoinPlace { name: format!("Faces {n}"), spot: JoinSpot::Faces(faces.clone()) });
                true
            }
            _ => false,
        };
        // bodies go on being added while their button is down, faces are one place at a time
        if let Some(a) = l.adding
            && take(a, &mut s)
        {
            used.set(true);
            if a == Adding::Faces {
                l.adding = None;
            }
        }
        // as it is worked out: of the first place that is a body, else steel
        let own = s.places.iter().find_map(|p| if let JoinSpot::Body(b) = &p.spot { Some(self.own_material(*b)) } else { None }).unwrap_or_else(|| "Steel".into());
        let long = self.join_size(&s);
        if !l.by_hand && let Some(long) = long {
            // a twentieth of the places' extent
            s.wishes.member = thickness_for((long / 40.0).max(1e-3));
        }
        let cell = num(&s.cell, Dim::LENGTH).filter(|c| *c > 0.0);
        let need = missing(&s, &there, cell, &num);
        let state = |n: u8| need.iter().find(|m| m.0 == n).map_or(Step::Done, |m| Step::Need(m.1));
        let pressed = l.pressed.take();
        let button = |ui: &mut egui::Ui, key: &str, label: &str, what: Adding, tip: &str, adding: &mut Option<Adding>, s: &mut JoinStudy| {
            let on = *adding == Some(what);
            let r = ui.add(egui::Button::selectable(on, if on { "Done picking" } else { label })).on_hover_text(tip);
            mark(ui, key, &r);
            let tool = match what { Adding::Bodies => "gen_bodies", Adding::Faces => "gen_faces", Adding::Clear => "gen_clear" };
            if r.clicked() || pressed == Some(tool) {
                if on {
                    *adding = None;
                } else if take(what, s) {
                    used.set(true);
                } else {
                    *adding = Some(what);
                }
            }
        };

        step(ui, 1, "Places to join", state(1), |ui| {
            let mut gone = None;
            for (i, p) in s.places.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(90.0));
                    ui.label(RichText::new(match &p.spot {
                        JoinSpot::Body(b) => body(*b).unwrap_or("body is gone".into()),
                        JoinSpot::Faces(f) => format!("{} face{}", f.len(), if f.len() == 1 { "" } else { "s" }),
                        JoinSpot::Point { .. } => "point".into(),
                    }).weak());
                    if ui.small_button("Remove").clicked() {
                        gone = Some(i);
                    }
                });
                if let JoinSpot::Point { at, pad } = &mut p.spot {
                    ui.push_id(("join-point", i), |ui| point_ui(ui, at, pad, corner, faces.first(), &used));
                }
            }
            if let Some(i) = gone {
                remove_place(&mut s, i);
            }
            ui.horizontal_wrapped(|ui| {
                button(ui, "join-bodies", "+ Bodies", Adding::Bodies, "bodies that become the ends of the new part and stay as they are, such as bolt pads", &mut l.adding, &mut s);
                button(ui, "join-faces", "+ Faces", Adding::Faces, "faces of something else that the new part lies against", &mut l.adding, &mut s);
                let r = ui.button("+ Point").on_hover_text("a point with a pad round it");
                mark(ui, "join-point", &r);
                if r.clicked() || pressed == Some("gen_point") {
                    let n = s.places.iter().filter(|p| matches!(p.spot, JoinSpot::Point { .. })).count() + 1;
                    let at = corner.map_or(["0 mm".to_string(), "0 mm".into(), "0 mm".into()], |c| c.to_array().map(|v| format!("{} mm", super::sim::trim(v))));
                    used.set(used.get() || corner.is_some());
                    s.places.push(JoinPlace { name: format!("Point {n}"), spot: JoinSpot::Point { at: JoinPoint::At(at), pad: Pad::Ball { radius: "5 mm".into() } } });
                }
            });
            picking(ui, l.adding == Some(Adding::Bodies), "Click bodies in the view");
            picking(ui, l.adding == Some(Adding::Faces), "Click a face in the view; for several, select them first");
        });

        l.case = l.case.min(s.cases.len().saturating_sub(1));
        step(ui, 2, "What holds and pushes them?", state(2), |ui| {
            let was = s.unloaded;
            let r = ui.radio_value(&mut s.unloaded, false, "I know what it has to carry");
            mark(ui, "join-loaded", &r);
            let r = ui.radio_value(&mut s.unloaded, true, "I do not know: just connect them sensibly");
            mark(ui, "join-unloaded", &r);
            if s.unloaded != was {
                let w = &mut s.wishes;
                (w.weighs, w.moves, w.above) = Default::default();
                (w.safety, w.fills) = if s.unloaded { (String::new(), "15".into()) } else { ("2".into(), String::new()) };
            }
            if s.unloaded {
                ui.label(RichText::new("Early: it can take half an hour, and the shapes are often still rough. No loads are given, so nobody knows how strong it is. It is made stiff every way: each place is held in turn while the others are pushed and turned along x, y and z, all as hard. Before it carries anything that matters, look at it in the Strength tab with the real loads, or say here what it has to carry.").color(NEED).small());
                return;
            }
            ui.horizontal_wrapped(|ui| {
                for i in 0..s.cases.len() {
                    ui.selectable_value(&mut l.case, i, &s.cases[i].name);
                }
                if ui.small_button("+ Load case").on_hover_text("another set of supports and loads; the part has to hold in each by itself").clicked() {
                    // what is held stays held as a rule
                    let mut c = s.cases.get(l.case).cloned().unwrap_or_default();
                    c.name = format!("Load case {}", s.cases.len() + 1);
                    (c.gravity, c.rise, c.yields) = (None, String::new(), String::new());
                    c.acts.iter_mut().for_each(|a| *a = JoinAct { place: a.place, hold: a.hold, ..Default::default() });
                    s.cases.push(c);
                    l.case = s.cases.len() - 1;
                }
                if s.cases.len() > 1 && ui.small_button("Remove").clicked() {
                    s.cases.remove(l.case);
                    l.case = l.case.saturating_sub(1);
                }
            });
            let Some(c) = s.cases.get_mut(l.case) else { return };
            for (i, p) in s.places.iter().enumerate() {
                ui.push_id(("join-act", l.case, i), |ui| {
                    let a = act(c, i);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.strong(&p.name);
                        let mut held = a.hold != [false; 3];
                        let r = ui.checkbox(&mut held, "held");
                        mark(ui, &format!("join-held-{i}"), &r);
                        if r.changed() {
                            a.hold = [held; 3];
                        }
                        if held {
                            for (h, t) in a.hold.iter_mut().zip(["x", "y", "z"]) {
                                ui.checkbox(h, t);
                            }
                        }
                    });
                    three_maybe(ui, &format!("join-force-{i}"), "force", "N", &mut a.force, ["0", "0", "-100"]);
                    if a.force.is_some() {
                        three_maybe(ui, &format!("join-at-{i}"), "acting at another point", "", &mut a.at, ["0 mm", "0 mm", "0 mm"]);
                    } else {
                        a.at = None;
                    }
                    three_maybe(ui, &format!("join-moment-{i}"), "moment", "N·mm", &mut a.moment, ["0", "0", "1000"]);
                    if matches!(p.spot, JoinSpot::Faces(_)) {
                        ui.horizontal(|ui| {
                            ui.label("pressure");
                            amount_field(ui, &mut a.pressure, 50.0);
                            ui.label("MPa");
                        });
                    }
                });
            }
            ui.separator();
            three_maybe(ui, "join-weight", "own weight", "m/s²", &mut c.gravity, ["0", "0", "-9.81"]);
            maybe(ui, "join-warm", "warmer than when it was joined, by", &mut c.rise, "50", "K");
            if c.rise.trim().is_empty() {
                c.yields.clear();
            } else {
                warm_ui(ui, "join-yields", &mut c.yields);
                ui.label(RichText::new("All of it gets as warm. Places that are held stand still and do not grow, and the new part is pressed against them; all others grow with it. If what holds them gets warm as well, enter only how much warmer the part is. Below 0 is colder.").weak().small());
            }
        });
        // nothing is said of a place that is neither held nor pushed
        s.cases.iter_mut().for_each(|c| c.acts.retain(|a| *a != JoinAct { place: a.place, ..Default::default() }));

        let between = self.places_box(&s, None);
        step(ui, 3, "Stay clear of", if need.iter().any(|m| m.0 == 3) { state(3) } else { Step::Optional }, |ui| {
            let mut gone = None;
            for (i, c) in s.clear.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(body(c.body).map_or("a body that is gone".into(), |n| called(c.body, n)));
                    ui.label("by");
                    amount_field(ui, &mut c.distance, 50.0);
                    if ui.small_button("Remove").clicked() {
                        gone = Some(i);
                    }
                });
            }
            if let Some(i) = gone {
                s.clear.remove(i);
            }
            button(ui, "join-clear", "+ Bodies", Adding::Clear, "bodies nothing of the new part may touch: a motor, or the way in for a screwdriver", &mut l.adding, &mut s);
            picking(ui, l.adding == Some(Adding::Clear), "Click bodies in the view");
            let mut gone = None;
            for (i, a) in s.areas.iter_mut().enumerate() {
                ui.push_id(("area", i), |ui| {
                    ui.separator();
                    if area_ui(ui, a) {
                        gone = Some(i);
                    }
                });
            }
            if let Some(i) = gone {
                s.areas.remove(i);
            }
            let r = ui.button("+ Area").on_hover_text("a box, a cylinder or a ball nothing of the new part may enter, without a body for it in the design");
            mark(ui, "join-area", &r);
            if r.clicked() {
                let (lo, hi) = between.unwrap_or((DVec3::splat(-10.0), DVec3::splat(10.0)));
                l.area = s.areas.len();
                s.areas.push(new_area(&s, lo, hi));
            }
        });
        step(ui, 4, "Room, material and detail", if need.iter().any(|m| m.0 == 4) { state(4) } else { Step::Optional }, |ui| {
            ui.horizontal(|ui| {
                ui.label("Room");
                let now = matches!(s.room, JoinRoom::Body(_));
                let mut to = now;
                ui.selectable_value(&mut to, false, "round the places");
                ui.selectable_value(&mut to, true, "a body").on_hover_text("select a body first");
                if to != now {
                    s.room = match (to, bodies.first()) {
                        (true, Some(b)) => JoinRoom::Body(b.0),
                        (true, None) => JoinRoom::Round(String::new()),
                        (false, _) => JoinRoom::default(),
                    };
                }
            });
            match &mut s.room {
                JoinRoom::Round(m) => {
                    ui.horizontal(|ui| {
                        ui.label("larger than them by");
                        amount_field(ui, m, 50.0);
                        if m.trim().is_empty() {
                            ui.label(RichText::new("empty: what fits their size").weak().small());
                        }
                    });
                }
                JoinRoom::Body(b) => drop(ui.label(body(*b).unwrap_or("a body that is gone".into()))),
            }
            material_combo(ui, "join-mat", &mut s.material, &own, &self.doc.materials);
            ui.horizontal(|ui| {
                ui.label("Cell size");
                amount_field(ui, &mut s.cell, 50.0);
                if s.cell.trim().is_empty() {
                    ui.label(RichText::new("empty: what fits the room").weak().small());
                }
            });
        });
        let printed = matches!(s.wishes.made, construct_model::generative::Made::Printed { .. }) && s.places.iter().any(|p| matches!(p.spot, JoinSpot::Body(_)));
        l.by_hand |= wishes_ui(ui, &mut s.wishes, 5, &need, "loaded places", &EFFORT, s.unloaded, |ui| {
            if printed {
                let r = ui.checkbox(&mut s.places_too, "print the places too, as one with the part").on_hover_text("The new part is then made to hold them up in the printer. Without this the places count as parts you have already, and the new part is printed by itself.");
                mark(ui, "join-places-too", &r);
            }
        });
        let cell = num(&s.cell, Dim::LENGTH).filter(|c| *c > 0.0);
        self.tries_step(ui, &mut s, cell, &num);

        let need = missing(&s, &there, num(&s.cell, Dim::LENGTH).filter(|c| *c > 0.0), &num);
        let h = self.design_hash();
        let suggesting = s.unloaded && self.sim.tries.busy();
        let hit = if suggesting {
            ui.label("Working on the suggestions, see below.");
            false
        } else {
            l.work.button(ui, &need, if s.unloaded { "Suggest shapes" } else { "Make the part between them" })
        };
        let saved = self.doc.joins.get(l.which) == Some(&s);
        let mut save = false;
        ui.horizontal(|ui| {
            let r = ui.add_enabled(!saved, egui::Button::new(if saved { "Saved in the design" } else { "Save in the design" }));
            mark(ui, "join-save", &r);
            save = r.clicked();
            if l.which < names.len() && ui.button("Delete study").clicked() {
                let mut joins = self.doc.joins.clone();
                joins.remove(l.which);
                self.apply(Command::SetJoins { joins });
                other = Some(0);
            }
        });
        if (save || hit) && !saved {
            let mut joins = self.doc.joins.clone();
            match joins.get_mut(l.which) {
                Some(j) => *j = s.clone(),
                None => joins.push(s.clone()),
            }
            l.which = l.which.min(joins.len() - 1);
            // refused, say for a name that is taken: then it is not run either
            if self.apply(Command::SetJoins { joins }).is_none() {
                save = true;
            }
        }
        if hit && s.unloaded && self.doc.joins.get(l.which) == Some(&s) {
            l.adding = None;
            self.sim.tries.begin(s.variants());
        } else if hit && self.doc.joins.get(l.which) == Some(&s) {
            l.adding = None;
            let j = s.clone();
            l.work.begin(s.clone(), h, &self.doc, ui.ctx(), move |sc, doc| {
                let (j, q, light) = construct_io::generative::join_study(sc, doc, &j)?;
                let (p, asked) = (q.problem.clone(), light.clone());
                Ok((p, asked, Box::new(move |r: &mut Lightest, stop: &std::sync::atomic::AtomicBool| {
                    let Some(s) = construct_io::generative::smooth_if(&j, &q, &light, r, stop, &mut |_| true)? else {
                        return Ok(Finished { measured: construct_generative::measure_cells(&r.outcome, &light), shape: q.new_part(&r.outcome), said: format!("{} Made smooth it would not keep the limits here.", super::light::STEPS), unsure: unsure(None) });
                    };
                    let measured = construct_generative::measure(&j, &q, &light, &r.outcome, &s.mesh);
                    Ok(super::light::finished(r, s, measured))
                })))
            });
        }
        let _ = save;
        if l.work.take() {
            self.info("Stopped.");
        }
        if let Some(f) = l.work.answer(ui, Some(&s), h, None, "the new part between the places, as a mesh body; places that are bodies stay as they are") {
            let done = self.add_shape(&f.shape, "Joining part", vec![], "The new part is in the design as a mesh body. The places it joins stay bodies of their own.");
            l.work.was_added(done);
        }
        let ready = need.is_empty() && !l.work.running() && self.doc.joins.get(l.which) == Some(&s);
        self.tries_ui(ui, &s, ready);
        if used.get() {
            self.sel.clear();
        }
        l.draft = Some(s);
        if let Some(i) = other {
            (l.which, l.draft, l.case) = (i, None, 0);
        }
        self.sim.join = l;
    }

    /// The longest side of the box round the places (mm), of what can be told quickly.
    fn join_size(&self, s: &JoinStudy) -> Option<f64> {
        self.places_box(s, None).map(|(a, b)| (b - a).max_element()).filter(|l| *l > 0.0)
    }

    /// Changes with the colours of [`App::join_face`].
    pub(super) fn join_key(&self) -> String {
        let l = &self.sim.join;
        l.draft.as_ref().map_or(String::new(), |s| format!("{:?}{:?}{:?}", s.places.iter().map(|p| &p.spot).collect::<Vec<_>>(), s.clear, s.case(l.case)))
    }

    pub(super) fn join_report(&self) {
        println!("sim join: {}", serde_json::to_string(&self.sim.join.draft).unwrap_or_default());
        println!("sim join adding {:?} saved {}", self.sim.join.adding, self.doc.joins.len());
        self.sim.join.work.report();
    }

    /// The colour of a body or face the study on show uses: places green when held in the case on
    /// show, red when pushed, else orange; what to stay clear of grey.
    pub(super) fn join_face(&self, body: BodyId, name: &str) -> Option<[f32; 3]> {
        let l = &self.sim.join;
        let s = l.draft.as_ref()?;
        if s.clear.iter().any(|c| c.body == body) {
            return Some([0.45, 0.47, 0.52]);
        }
        let i = s.places.iter().position(|p| match &p.spot {
            JoinSpot::Body(b) => *b == body,
            JoinSpot::Faces(f) => f.iter().any(|f| f.body == body && f.name == name),
            JoinSpot::Point { .. } => false,
        })?;
        let a = s.case(l.case).and_then(|c| c.acts.iter().find(|a| a.place == i));
        Some(colour_of(a))
    }
}

/// Green for a place that is held, red for one that is pushed, else orange.
pub(super) fn colour_of(a: Option<&JoinAct>) -> [f32; 3] {
    match a {
        Some(a) if a.hold != [false; 3] => super::sim::HELD,
        Some(_) => super::sim::LOADED,
        None => [0.95, 0.72, 0.25],
    }
}

fn picking(ui: &mut egui::Ui, on: bool, text: &str) {
    if on {
        ui.colored_label(NEED, text);
    }
}

/// Where a point is and the pad round it.
fn point_ui(ui: &mut egui::Ui, at: &mut JoinPoint, pad: &mut Pad, corner: Option<DVec3>, face: Option<&FaceRef>, used: &std::cell::Cell<bool>) {
    match at {
        JoinPoint::At(t) => three_fields(ui, "at", t, "", Some("join-point-at")),
        JoinPoint::Point(f) => drop(ui.label(format!("at the construction point {f}"))),
        JoinPoint::Face(_) => drop(ui.label("in the middle of a face; it follows the design")),
    }
    ui.horizontal_wrapped(|ui| {
        if let Some(c) = corner
            && ui.small_button("Put it at the selected corner").clicked()
        {
            *at = JoinPoint::At(c.to_array().map(|v| format!("{} mm", super::sim::trim(v))));
            used.set(true);
        }
        if let Some(f) = face
            && ui.small_button("Put it in the middle of the selected face").clicked()
        {
            *at = JoinPoint::Face(f.clone());
            used.set(true);
        }
        if matches!(at, JoinPoint::Face(_) | JoinPoint::Point(_)) && ui.small_button("Type its place").clicked() {
            *at = JoinPoint::At(["0 mm", "0 mm", "0 mm"].map(String::from));
        }
    });
    ui.horizontal(|ui| {
        ui.label("Pad");
        let ball = matches!(pad, Pad::Ball { .. });
        if ui.selectable_label(ball, "ball").clicked() && !ball {
            *pad = Pad::Ball { radius: "5 mm".into() };
        }
        if ui.selectable_label(!ball, "disc").on_hover_text("with a hole for a bolt, if wanted").clicked() && ball {
            *pad = Pad::Disc { axis: 2, radius: "8 mm".into(), thickness: "6 mm".into(), hole: "3.3 mm".into() };
        }
    });
    match pad {
        Pad::Ball { radius } => {
            ui.horizontal(|ui| {
                ui.label("radius");
                amount_field(ui, radius, 50.0);
            });
        }
        Pad::Disc { axis, radius, thickness, hole } => {
            ui.horizontal(|ui| {
                ui.label("about");
                for (i, a) in ["x", "y", "z"].iter().enumerate() {
                    ui.selectable_value(axis, i as u8, *a);
                }
            });
            for (l, t) in [("radius", radius), ("thickness", thickness), ("hole's radius", hole)] {
                ui.horizontal(|ui| {
                    ui.label(l);
                    amount_field(ui, t, 50.0);
                });
            }
        }
    }
}

/// What to say of a part that holds in the study it was found with, when a finer one was not made or
/// does not agree.
pub(super) fn unsure(finer: Option<bool>) -> Option<&'static str> {
    match Verdict::new(true, finer) {
        Verdict::Holds | Verdict::Unknown | Verdict::No => None,
        Verdict::CoarseOnly => Some("It holds with coarse cells only: not with cells half as large"),
        Verdict::CoarseTried => Some("It holds with these cells; finer ones were not tried"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use construct_model::generative::Made;
    use construct_model::generative::Wishes;

    fn num(t: &str, _: Dim) -> Option<f64> {
        t.split_whitespace().next()?.parse().ok()
    }

    fn b(n: u32) -> BodyId {
        BodyId(FeatureId(n), 0)
    }

    /// Two bodies, the first held, the second pushed.
    fn study() -> JoinStudy {
        let mut s = fresh(&["Join 1".into()]);
        s.wishes = Wishes { made: Made::Unrestricted, member: "4".into(), ..s.wishes };
        add_bodies(&mut s, &[(b(1), "A".into()), (b(2), "B".into())]);
        act(&mut s.cases[0], 0).hold = [true; 3];
        act(&mut s.cases[0], 1).force = Some(["0", "0", "-5"].map(String::from));
        s
    }

    #[test]
    fn a_study_says_what_it_still_needs() {
        let steps = |s: &JoinStudy| missing(s, &|q| q.0.0 < 9, None, &num).iter().map(|m| m.0).collect::<Vec<_>>();
        let none: Vec<u8> = vec![];
        let s = study();
        assert_eq!((s.name.as_str(), steps(&s)), ("Join 2", none));
        assert_eq!(steps(&fresh(&[])), [1, 2, 2, 6, 7]);
        let with = |f: &dyn Fn(&mut JoinStudy)| { let mut s = s.clone(); f(&mut s); steps(&s) };
        assert_eq!(with(&|s| s.places[1].spot = JoinSpot::Body(b(9))), [1]);
        let point = |at: &str, r: &str| JoinSpot::Point { at: JoinPoint::At([at, "0", "0"].map(String::from)), pad: Pad::Ball { radius: r.into() } };
        assert_eq!((with(&|s| s.places[1].spot = point("", "5")), with(&|s| s.places[1].spot = point("1", "0"))), (vec![1], vec![1]));
        let disc = |hole: &str| JoinSpot::Point { at: JoinPoint::At(["0", "0", "0"].map(String::from)), pad: Pad::Disc { axis: 0, radius: "5".into(), thickness: "2".into(), hole: hole.into() } };
        assert_eq!((with(&|s| s.places[1].spot = disc("5")), with(&|s| s.places[1].spot = disc(""))), (vec![1], vec![]));
        assert_eq!(with(&|s| s.cases[0].acts[0].hold = [false; 3]), [2]);
        assert_eq!(with(&|s| s.cases[0].acts[1].force = None), [2]);
        assert_eq!(with(&|s| s.cases[0].acts[1].force = Some(["0", "0", "x"].map(String::from))), [2]);
        // heat alone asks for no part, and its numbers have to be numbers
        assert_eq!(with(&|s| (s.cases[0].rise, s.cases[0].acts[1].force) = ("50".into(), None)), [2]);
        let warm = |t: &str, y: &str| with(&|s| (s.cases[0].rise, s.cases[0].yields) = (t.into(), y.into()));
        assert_eq!([warm("50", ""), warm("-50", "180"), warm("hot", ""), warm("50", "0")], [vec![], vec![], vec![2], vec![2]]);
        assert_eq!(with(&|s| s.clear = vec![JoinClear { body: b(3), distance: "-1".into() }]), [3]);
        assert_eq!(with(&|s| s.room = JoinRoom::Body(b(9))), [4]);
        assert_eq!(with(&|s| s.wishes.safety.clear()), [5]);
    }

    /// Warm, and the strongest for its weight, by clicks from a study to its answer.
    #[test]
    fn a_warm_strong_part_is_asked_for_by_clicks() {
        use super::super::logic::Run;
        let mut r = Run::new();
        r.size = egui::vec2(1800.0, 3000.0);
        for x in ["0", "30"] {
            let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "5".into(), y: "15".into(), z: "15".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x, "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
            r.a.apply(Command::AddFeature { name: None, kind, index: None });
        }
        r.shown();
        let ids: Vec<BodyId> = r.a.scene.as_ref().unwrap().bodies.iter().map(|b| b.id).collect();
        let mut s = fresh(&[]);
        add_bodies(&mut s, &[(ids[0], "A".into()), (ids[1], "B".into())]);
        act(&mut s.cases[0], 0).hold = [true; 3];
        act(&mut s.cases[0], 1).force = Some(["1000", "0", "0"].map(String::from));
        (s.cell, s.room, s.wishes.member, s.wishes.steps) = ("2.5 mm".into(), JoinRoom::Round("2.5 mm".into()), "5 mm".into(), 60);
        assert_eq!(s.wishes.made, Made::Unset);
        r.a.apply(Command::SetJoins { joins: vec![s] });
        r.a.set_space(Space::Generative);
        let click = |r: &mut Run, name: &str| {
            (0..12).for_each(|_| r.frame(vec![]));
            r.click(name);
            r.frame(vec![]);
        };
        let draft = |r: &Run| r.a.sim.join.draft.clone().unwrap();
        click(&mut r, "join-warm");
        assert_eq!(draft(&r).cases[0].rise, "50");
        click(&mut r, "join-yields");
        r.frame(vec![egui::Event::Text("180".into())]);
        click(&mut r, "light-strongest");
        assert_eq!((draft(&r).wishes.safety.as_str(), draft(&r).wishes.fills.as_str()), ("", "30"));
        // emptied by the change to grams it waits for a number, and does not go back to a safety factor
        click(&mut r, "light-weighs-g");
        (0..3).for_each(|_| r.frame(vec![]));
        assert!(!draft(&r).wishes.strongest() && draft(&r).wishes.safety.is_empty());
        click(&mut r, "light-weighs");
        r.frame(vec![egui::Event::Text("35".into())]);
        assert_eq!((draft(&r).wishes.weighs.as_str(), draft(&r).cases[0].yields.as_str()), ("35", "180"));
        // nothing is made before it is said how: then the numbers are asked for, and are empty
        let need = |r: &Run| missing(&draft(r), &|_| true, Some(2.5), &|t, d| r.a.scene.as_ref()?.params.eval_field(t, d).ok());
        assert_eq!(need(&r), [(7, "choose how it will be made")]);
        click(&mut r, "light-way");
        r.frame(vec![]);
        r.click("light-way-4");
        (0..3).for_each(|_| r.frame(vec![]));
        assert!(matches!(&draft(&r).wishes.made, Made::Printed { lowest, across, .. } if lowest.is_empty() && across.is_empty()));
        assert_eq!(need(&r).len(), 1);
        click(&mut r, "light-size");
        r.frame(vec![egui::Event::Text("45 deg".into())]);
        click(&mut r, "light-across");
        r.frame(vec![egui::Event::Text("60".into())]);
        assert!(need(&r).is_empty() && matches!(&draft(&r).wishes.made, Made::Printed { lowest, across, .. } if lowest == "45 deg" && across == "60"));
        // others to compare, the first as above and the next with nothing chosen
        click(&mut r, "try-way");
        click(&mut r, "try-way");
        assert_eq!(draft(&r).tries.made, [draft(&r).wishes.made, Made::Unset]);
        r.a.sim.join.draft.as_mut().unwrap().tries.made.clear();
        click(&mut r, "join-save");
        assert!(r.a.doc.joins[0] == draft(&r) && r.a.doc.joins[0].cases[0].rise == "50");
        // and back to the lightest, which has its safety factor again
        click(&mut r, "light-lightest");
        assert_eq!((draft(&r).wishes.safety.as_str(), draft(&r).wishes.strongest()), ("2", false));
        click(&mut r, "join-warm");
        assert!(draft(&r).cases[0].rise.is_empty() && draft(&r).cases[0].yields.is_empty());
        // the answer says what was asked for
        let sc = r.a.scene.clone().unwrap();
        let o = construct_io::generative::work_out(&sc, &r.a.doc, &r.a.doc.joins[0], 0, &Default::default(), &mut |_| true).unwrap();
        println!("{} | {} {:.1} g {:?}", o.asked(), o.failed, o.mass, o.cases);
        assert!(o.asked().starts_with("the strongest of no more than 35 g; Load case 1 50 K warmer, which alone makes ") && o.mass <= 35.0);
        assert!(o.holds && o.pieces == 1 && o.cases[0].safety.unwrap() >= 1.0, "{:?}", o.cases);
        assert!(o.process.len() == 3 && o.process[0].contains("45° from the bed") && o.process[1].contains("Printed as one with its places") && o.process[2].starts_with("Its thinnest member is"), "{:?}", o.process);
    }

    /// For a print, and for no other way of making, it can be asked that the places are printed as well.
    #[test]
    fn the_places_can_be_printed_too() {
        use super::super::logic::Run;
        use construct_model::generative::{Made, Way};
        let mut r = Run::new();
        r.size = egui::vec2(1800.0, 4200.0);
        r.shown();
        r.a.set_space(Space::Generative);
        r.frame(vec![]);
        let place = |k| JoinPlace { name: format!("P{k}"), spot: JoinSpot::Body(BodyId(FeatureId(k), 0)) };
        let mut s = JoinStudy { name: "P".into(), places: vec![place(1), place(2)], ..Default::default() };
        s.wishes.made = Made::Printed { up: Way { axis: 2, up: true }, lowest: "45 deg".into(), across: String::new() };
        r.a.sim.join.draft = Some(s);
        (0..12).for_each(|_| r.frame(vec![]));
        r.click("join-places-too");
        r.frame(vec![]);
        assert!(r.a.sim.join.draft.as_ref().unwrap().places_too);
        let text = serde_json::to_string(r.a.sim.join.draft.as_ref().unwrap()).unwrap();
        assert!(text.contains("places_too") && !serde_json::to_string(&JoinStudy::default()).unwrap().contains("places_too"));
    }

    /// An area to keep out of is made by a click between the places, changed from kind to kind, and taken out again.
    #[test]
    fn an_area_to_keep_out_of_needs_no_body() {
        use super::super::logic::Run;
        let mut r = Run::new();
        r.size = egui::vec2(1800.0, 4200.0);
        r.shown();
        r.a.set_space(Space::Generative);
        r.frame(vec![]);
        let place = |x: &str| JoinPlace { name: x.into(), spot: JoinSpot::Point { at: JoinPoint::At([x, "0", "0"].map(String::from)), pad: Pad::Ball { radius: "5".into() } } };
        r.a.sim.join.draft = Some(JoinStudy { name: "A".into(), places: vec![place("0"), place("60")], ..Default::default() });
        (0..12).for_each(|_| r.frame(vec![]));
        let areas = |r: &Run| r.a.sim.join.draft.as_ref().unwrap().areas.clone();
        r.click("join-area");
        r.frame(vec![]);
        let one = &areas(&r)[0];
        assert_eq!((one.name.as_str(), &one.at), ("Area 1", &["30 mm", "0 mm", "0 mm"].map(String::from)));
        // 70 long and 10 wide from end to end: a third, and no less than a tenth of the longest
        assert_eq!(one.shape, AreaShape::Box { size: ["23.3 mm", "7 mm", "7 mm"].map(String::from) });
        r.click("join-area-cylinder");
        r.frame(vec![]);
        assert_eq!(areas(&r)[0].shape, AreaShape::Cylinder { axis: 2, radius: "(23.3 mm) / 2".into(), length: "7 mm".into() });
        r.click("join-area-ball");
        r.frame(vec![]);
        r.click("join-area-box");
        r.frame(vec![]);
        assert!(matches!(&areas(&r)[0].shape, AreaShape::Box { size } if size[0] == "2 * ((23.3 mm) / 2)"), "{:?}", areas(&r));
        // what is drawn is what the search is given, and it changes the picture's key
        let key = r.a.generative_key();
        let sc = r.a.scene.as_ref().unwrap();
        assert_eq!(construct_mesh::analyse(&construct_io::generative::area(sc, &areas(&r)[0]).unwrap(), 45.0).volume.round(), (23.3f64.powi(3)).round());
        r.click("join-area");
        r.frame(vec![]);
        assert!(areas(&r).len() == 2 && areas(&r)[1].name == "Area 2" && r.a.generative_key() != key);
        // a size that is none is asked for
        let mut s = r.a.sim.join.draft.clone().unwrap();
        s.areas[0].shape = AreaShape::Ball { radius: "0".into() };
        assert!(missing(&s, &|_| true, None, &num).iter().any(|m| m.0 == 3));
    }

    /// From nothing to a solid, by clicks, without a load: places, how it is made, how much, and one of what is suggested.
    #[test]
    fn a_sensible_connection_is_suggested() {
        use super::super::logic::Run;
        let mut r = Run::new();
        r.size = egui::vec2(1800.0, 4200.0);
        for x in ["0", "35"] {
            let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "5".into(), y: "15".into(), z: "15".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x, "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
            r.a.apply(Command::AddFeature { name: None, kind, index: None });
        }
        r.shown();
        let ids: Vec<BodyId> = r.a.scene.as_ref().unwrap().bodies.iter().map(|b| b.id).collect();
        let click = |r: &mut Run, name: &str| {
            (0..12).for_each(|_| r.frame(vec![]));
            r.click(name);
            r.frame(vec![]);
        };
        r.a.set_space(Space::Generative);
        r.frame(vec![]);
        r.a.sel = ids.iter().map(|b| Sel::Body(*b)).collect();
        click(&mut r, "join-bodies");
        click(&mut r, "join-unloaded");
        let draft = |r: &Run| r.a.sim.join.draft.clone().unwrap();
        assert!(draft(&r).places.len() == 2 && draft(&r).unloaded && draft(&r).wishes.fills == "15" && draft(&r).wishes.safety.is_empty());
        // loads from before are kept, but neither shown nor asked for
        let first = draft(&r).places[0].spot.clone();
        let JoinSpot::Body(b) = first else { panic!("{first:?}") };
        r.a.sim.join.draft.as_mut().unwrap().cases = vec![JoinLoads { name: "Old".into(), acts: vec![JoinAct { place: 0, hold: [true; 3], ..Default::default() }], ..Default::default() }];
        assert_eq!(r.a.join_face(b, ""), Some(colour_of(None)));
        r.a.sim.join.draft.as_mut().unwrap().unloaded = false;
        assert_eq!(r.a.join_face(b, ""), Some(super::super::sim::HELD));
        r.a.sim.join.draft.as_mut().unwrap().unloaded = true;
        r.forget();
        (0..12).for_each(|_| r.frame(vec![]));
        assert!(r.a.handle_rects.contains_key("light-way") && !r.a.handle_rects.contains_key("light-moves") && !r.a.handle_rects.contains_key("light-above"));
        // no load is asked for, but how it is made is
        let need = |r: &Run| missing(&draft(r), &|_| true, None, &|t, d| r.a.scene.as_ref()?.params.eval_field(t, d).ok()).iter().map(|m| m.0).collect::<Vec<_>>();
        assert_eq!(need(&r), [7]);
        click(&mut r, "light-way");
        r.frame(vec![]);
        r.click("light-way-3");
        click(&mut r, "light-size");
        r.frame(vec![egui::Event::Text("6 mm".into())]);
        click(&mut r, "light-fills-2");
        assert!(need(&r).is_empty() && draft(&r).wishes.fills == "30");
        // (coarse and short, for the test)
        r.a.sim.join.by_hand = true;
        let d = r.a.sim.join.draft.as_mut().unwrap();
        (d.cell, d.wishes.member, d.wishes.steps, d.tries.members, d.tries.fills) = ("5".into(), "8 mm".into(), 20, vec!["8 mm".into()], vec!["45".into(), "33".into()]);
        click(&mut r, "sim-run");
        assert!(r.a.sim.tries.busy());
        let from = std::time::Instant::now();
        while r.a.doc.outcomes.len() < 2 || r.a.sim.tries.busy() {
            assert!(from.elapsed().as_secs() < 180, "{} came out", r.a.doc.outcomes.len());
            std::thread::sleep(std::time::Duration::from_millis(50));
            r.frame(vec![]);
        }
        let o = &r.a.doc.outcomes;
        println!("{:?}", o.iter().map(|o| format!("{:.1} g {} {}", o.mass, o.asked(), o.failed)).collect::<Vec<_>>());
        assert!(o.iter().all(|o| o.unloaded && o.worst().is_none() && o.verdict() == Verdict::Unknown) && o[1].mass < o[0].mass);
        click(&mut r, "try-solid-0");
        let from = std::time::Instant::now();
        let n = r.a.doc.features.len();
        while r.a.doc.features.len() == n {
            assert!(from.elapsed().as_secs() < 180, "no solid came");
            std::thread::sleep(std::time::Duration::from_millis(50));
            r.frame(vec![]);
        }
        r.shown();
        assert!(r.a.doc.features.iter().any(|f| f.name.contains("Joining part")) && r.a.scene.as_ref().unwrap().errors() == 0);
        // and back: with loads a safety factor is asked for again
        click(&mut r, "join-loaded");
        assert!(!draft(&r).unloaded && draft(&r).wishes.safety == "2" && draft(&r).wishes.fills.is_empty() && need(&r).contains(&2));
    }

    /// The loads stay with their places when one before them goes.
    #[test]
    fn removing_a_place_leaves_the_others_what_is_theirs() {
        let mut s = study();
        add_bodies(&mut s, &[(b(3), "C".into()), (b(1), "again".into())]);
        act(&mut s.cases[0], 2).pressure = "7".into();
        assert_eq!(s.places.len(), 3);
        remove_place(&mut s, 1);
        assert_eq!(s.places.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["A", "C"]);
        assert_eq!(s.cases[0].acts.iter().map(|a| (a.place, a.hold[0], a.pressure.as_str())).collect::<Vec<_>>(), [(0, true, ""), (1, false, "7")]);
        // what is a place is not in the way, and the other way round
        add_clear(&mut s, &[(b(1), "A".into()), (b(4), "D".into())]);
        assert_eq!(s.clear.iter().map(|c| c.body).collect::<Vec<_>>(), [b(4)]);
        add_bodies(&mut s, &[(b(4), "D".into())]);
        assert!(s.clear.is_empty());
    }
}
