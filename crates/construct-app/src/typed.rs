//! Sizes typed while a shape is being drawn: the boxes beside it, what they hold the shape to, and the dimensions they
//! become. A box left empty follows the mouse. What a box says is kept as it was typed, so it may be a formula.

use super::*;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// What a box gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// How far the next point is: of a line, of a slot's other centre, of an arc's other end.
    Length,
    /// From the sketch's X axis, 0 to 180 degrees to the side the mouse is on; less than nothing is always below.
    Angle,
    Width,
    Height,
    Diameter,
    Radius,
    /// How far an arc goes round, counter-clockwise.
    Sweep,
    Sides,
    /// Of a slot, from side to side.
    Across,
}

impl What {
    pub fn label(self) -> &'static str {
        match self {
            What::Length => "Length",
            What::Angle | What::Sweep => "Angle",
            What::Width | What::Across => "Width",
            What::Height => "Height",
            What::Diameter => "Diameter",
            What::Radius => "Radius",
            What::Sides => "Sides",
        }
    }
    fn dim(self) -> Dim {
        match self {
            What::Angle | What::Sweep => Dim::ANGLE,
            What::Sides => Dim::NONE,
            _ => Dim::LENGTH,
        }
    }
    /// The value of what was typed, in mm or radians, if a shape can have it.
    fn read(self, text: &str, ev: &Evaluated) -> Result<f64, String> {
        let c: Vec<char> = text.chars().collect();
        // (a comma parts the arguments of `max(2,5)`)
        let comma = !text.contains('(') && c.windows(3).any(|w| w[1] == ',' && w[0].is_ascii_digit() && w[2].is_ascii_digit());
        let v = ev.eval_field(text, self.dim()).map_err(|e| if comma { "write decimals with a point, not a comma".into() } else { e.to_string() })?;
        let (fits, why) = match self {
            What::Angle => (v.abs() <= PI + 1e-12, "an angle is from -180 to 180 degrees"),
            What::Sweep => (v > 1e-9 && v < TAU - 1e-9, "an arc goes round by more than 0 and less than 360 degrees"),
            What::Sides => ((v - v.round()).abs() < 1e-9 && (3.0..=64.0).contains(&v), "a polygon has 3 to 64 sides"),
            _ => (v.is_finite() && v > 1e-6, "a size has to be more than nothing"),
        };
        if fits { Ok(v) } else { Err(why.into()) }
    }
}

#[derive(Debug, Clone)]
pub struct SizeBox {
    pub what: What,
    pub text: String,
    /// What the text comes to; none while the box is empty.
    pub value: Option<Result<f64, String>>,
}

type Stage = (Tool, Option<Id>, usize);

/// The boxes of the step of the shape that is being drawn.
#[derive(Default)]
pub struct Typed {
    pub boxes: Vec<SizeBox>,
    stage: Option<Stage>,
    /// What was typed in the steps before.
    said: Vec<(What, String, f64)>,
    /// The box typed in last.
    pub at: usize,
    /// The sizes as the boxes show them while they are empty.
    pub shown: Vec<String>,
    /// Where the mouse was last over the drawing.
    pub mouse: Option<DVec2>,
}

/// A key that means something to the boxes, after what was typed before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Next,
    Back,
    Finish,
    Clear,
}

pub fn box_id(i: usize) -> egui::Id {
    egui::Id::unique(("typed-size", i))
}

/// A place at a distance and an angle, on the axes to the last digit.
fn polar(o: [f64; 2], r: f64, angle: f64) -> [f64; 2] {
    let quarter = angle / FRAC_PI_2;
    let (c, s) = if (quarter - quarter.round()).abs() < 1e-12 { [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][quarter.round().rem_euclid(4.0) as usize] } else { (angle.cos(), angle.sin()) };
    [o[0] + r * c, o[1] + r * s]
}

fn angle_of(o: [f64; 2], p: [f64; 2]) -> f64 {
    (p[1] - o[1]).atan2(p[0] - o[0])
}

/// The number of a text that is one, with or without a sign for degrees.
fn plain(text: &str) -> Option<f64> {
    text.trim().trim_end_matches("deg").trim_end_matches('°').trim().parse().ok()
}

impl SketchEdit {
    /// Whether a shape has been begun and is not finished.
    pub fn half_drawn(&self) -> bool {
        !self.clicks.is_empty() || (self.tool == Tool::Line && self.chain.is_some())
    }

    /// Leaves the shape half drawn, with all that belongs to it.
    pub fn drop_shape(&mut self) {
        self.chain = None;
        self.clicks.clear();
        self.snap_ids.clear();
        self.pending.clear();
        self.op_before = None;
        self.forget_typed();
    }

    pub fn forget_typed(&mut self) {
        self.typed.said.clear();
        self.typed.stage = None;
        self.typed.boxes.clear();
        self.typed.at = 0;
    }

    pub fn has_typed(&self) -> bool {
        self.typed.boxes.iter().any(|b| !b.text.trim().is_empty())
    }

    /// Lets the mouse lead again.
    pub fn clear_typed(&mut self) {
        for b in &mut self.typed.boxes {
            b.text.clear();
            b.value = None;
        }
        self.typed.at = 0;
    }

    fn wants(&self) -> &'static [What] {
        use What::*;
        match (self.tool, self.clicks.len()) {
            (Tool::Line, _) if self.chain.is_some_and(|c| self.sketch.pos(c).is_some()) => &[Length, Angle],
            (Tool::Rectangle | Tool::CenterRect, 1) => &[Width, Height],
            (Tool::Circle, 1) => &[Diameter],
            (Tool::Arc, 1) => &[Radius],
            (Tool::Arc, 2) => &[Sweep],
            (Tool::Arc3, 1) => &[Length],
            (Tool::Polygon, 1) => &[Radius, Sides],
            (Tool::Slot, 1) => &[Length, Angle],
            (Tool::Slot, 2) => &[Across],
            _ => &[],
        }
    }

    /// Puts out the boxes of the step the shape is at, and reads what stands in them.
    pub fn read_typed(&mut self, ev: &Evaluated) {
        let stage = (self.tool, self.chain, self.clicks.len());
        if self.typed.stage != Some(stage) {
            if self.clicks.is_empty() || self.typed.stage.is_none_or(|s| s.0 != self.tool || s.2 >= stage.2) {
                self.typed.said.clear();
            }
            self.typed.stage = Some(stage);
            self.typed.at = 0;
            self.typed.boxes = self.wants().iter().map(|w| SizeBox { what: *w, text: String::new(), value: None }).collect();
        }
        for b in &mut self.typed.boxes {
            b.value = (!b.text.trim().is_empty()).then(|| b.what.read(&b.text, ev));
        }
    }

    fn given(&self, what: What) -> Option<f64> {
        self.typed.boxes.iter().find(|b| b.what == what)?.value.as_ref()?.as_ref().ok().copied()
    }

    /// The sides of the polygon being drawn.
    pub(super) fn sides(&self) -> usize {
        self.given(What::Sides).map_or(self.polygon_sides, |n| n.round() as usize)
    }

    /// The first thing typed that no shape can have.
    pub(super) fn wrong_typed(&self) -> Option<String> {
        self.typed.boxes.iter().find_map(|b| Some(format!("{} '{}': {}", b.what.label(), b.text.trim(), b.value.as_ref()?.as_ref().err()?)))
    }

    /// Where the next point goes when the mouse says `p`: what was typed holds, the mouse leads the rest.
    fn held(&self, p: [f64; 2]) -> [f64; 2] {
        if self.typed.boxes.iter().all(|b| !matches!(b.value, Some(Ok(_)))) {
            return p;
        }
        let o = match (self.tool, self.chain.and_then(|c| self.sketch.pos(c))) {
            (Tool::Line, Some(o)) => o,
            _ => match self.clicks.first() {
                Some(o) => *o,
                None => return p,
            },
        };
        let d = [p[0] - o[0], p[1] - o[1]];
        let far = d[0].hypot(d[1]);
        let toward = |r: f64| if far < 1e-12 { [o[0] + r, o[1]] } else { [o[0] + d[0] / far * r, o[1] + d[1] / far * r] };
        match self.tool {
            Tool::Line | Tool::Slot if self.clicks.len() < 2 => {
                let length = self.given(What::Length);
                match self.given(What::Angle) {
                    Some(a) => {
                        let a = if a >= 0.0 && d[1] < 0.0 { -a } else { a };
                        let u = polar([0.0; 2], 1.0, a);
                        polar(o, length.unwrap_or((d[0] * u[0] + d[1] * u[1]).abs()), a)
                    }
                    None => length.map_or(p, toward),
                }
            }
            Tool::Slot => match (self.given(What::Across), self.clicks.get(1)) {
                (Some(w), Some(b)) => {
                    let l = dist2(o, *b).sqrt().max(1e-12);
                    let u = [(b[0] - o[0]) / l, (b[1] - o[1]) / l];
                    let (along, side) = (d[0] * u[0] + d[1] * u[1], if d[1] * u[0] - d[0] * u[1] < 0.0 { -w / 2.0 } else { w / 2.0 });
                    [o[0] + u[0] * along - u[1] * side, o[1] + u[1] * along + u[0] * side]
                }
                _ => p,
            },
            Tool::Rectangle | Tool::CenterRect => {
                let whole = if self.tool == Tool::CenterRect { 0.5 } else { 1.0 };
                let one = |i: usize, what| self.given(what).map_or(p[i], |v| o[i] + if d[i] < 0.0 { -v } else { v } * whole);
                [one(0, What::Width), one(1, What::Height)]
            }
            Tool::Circle => self.given(What::Diameter).map_or(p, |v| toward(v / 2.0)),
            Tool::Arc => match (self.given(What::Radius), self.given(What::Sweep), self.clicks.get(1)) {
                (Some(r), ..) => toward(r),
                (_, Some(s), Some(a)) => polar(o, dist2(o, *a).sqrt(), angle_of(o, *a) + s),
                _ => p,
            },
            Tool::Arc3 => self.given(What::Length).map_or(p, toward),
            Tool::Polygon => self.given(What::Radius).map_or(p, toward),
            _ => p,
        }
    }

    /// A snap, led to where what was typed allows. One it had to leave is none any more.
    pub(super) fn hold_snap(&self, sn: Snap) -> Snap {
        let p = self.held(sn.p);
        if dist2(p, sn.p) < 1e-18 {
            return sn;
        }
        // level with a point or upright to it, where the corner stays tied to it that way
        let guides = self.half_tie(&sn).map(|_| (sn.p, p)).into_iter().collect();
        Snap { p, kind: SnapKind::Free, guides }
    }

    /// A rectangle's corner snapped to a point, with one of its two sizes typed: the other still comes from that point. Gives
    /// what it was snapped to, and whether the corner is level with it (else upright).
    pub(super) fn half_tie(&self, sn: &Snap) -> Option<(SnapKind, bool)> {
        if !matches!(self.tool, Tool::Rectangle | Tool::CenterRect) || self.clicks.len() != 1 || !matches!(sn.kind, SnapKind::Origin | SnapKind::Point(_) | SnapKind::Center(_)) {
            return None;
        }
        match (self.given(What::Width), self.given(What::Height)) {
            (Some(_), None) => Some((sn.kind.clone(), true)),
            (None, Some(_)) => Some((sn.kind.clone(), false)),
            _ => None,
        }
    }

    /// Ties the corner made at `at` to the point its height or width came from, if that says anything new.
    pub(super) fn tie_half(&mut self, (to, level): (SnapKind, bool), at: [f64; 2], before: &BTreeSet<Id>, ev: &Evaluated) {
        let to = match to {
            SnapKind::Origin => construct_sketch::snap::origin_point(&mut self.sketch),
            k => match k.point() {
                Some(p) => p,
                None => return,
            },
        };
        let corner = self.sketch.points.iter().find(|p| !before.contains(&p.id) && p.id != to && dist2([p.x, p.y], at) < 1e-12).map(|p| p.id);
        if let Some(c) = corner {
            self.if_it_adds(ev, |s| { s.constrain(if level { Kind::HorizontalPoints(c, to) } else { Kind::VerticalPoints(c, to) }); });
        }
    }

    /// Keeps what was typed for the step that ends now.
    pub(super) fn keep_typed(&mut self) -> Vec<(What, String, f64)> {
        let now = self.typed.boxes.iter().filter_map(|b| Some((b.what, b.text.trim().to_string(), *b.value.as_ref()?.as_ref().ok()?)));
        let was = self.typed.said.clone();
        self.typed.said.extend(now);
        was
    }

    /// The step did not end after all.
    pub(super) fn unkeep_typed(&mut self, was: Vec<(What, String, f64)>) {
        self.typed.said = was;
    }

    /// The shape is finished: what was typed becomes dimensions of the curves made after `from`.
    pub(super) fn typed_to_dimensions(&mut self, tool: Tool, from: Id, ev: &Evaluated) {
        let said = std::mem::take(&mut self.typed.said);
        if said.is_empty() {
            return;
        }
        let new: Vec<(Id, Geom)> = self.sketch.curves.iter().filter(|c| c.id > from).map(|c| (c.id, c.geom.clone())).collect();
        let round = |g: &Geom| match g {
            Geom::Circle { c, .. } | Geom::Arc { c, .. } => Some(*c),
            _ => None,
        };
        let mut left = vec![];
        for (what, text, value) in said {
            let value_text = text.clone();
            let kind = match (tool, what, &new[..]) {
                (_, What::Sides, _) => {
                    self.polygon_sides = value.round() as usize;
                    continue;
                }
                (Tool::Line, What::Length, [(l, _), ..]) => Kind::Length { l: *l, value: value_text },
                (Tool::Rectangle | Tool::CenterRect, What::Width, [(l, _), ..]) => Kind::Length { l: *l, value: value_text },
                (Tool::Rectangle | Tool::CenterRect, What::Height, [_, (l, _), ..]) => Kind::Length { l: *l, value: value_text },
                (Tool::Circle, What::Diameter, [(c, _), ..]) => Kind::Diameter { c: *c, value: value_text },
                (Tool::Arc, What::Radius, [(c, _), ..]) => Kind::Radius { c: *c, value: value_text },
                (Tool::Arc3, What::Length, [(_, Geom::Arc { a, b, .. }), ..]) => Kind::Distance { a: *a, b: *b, value: value_text },
                (Tool::Slot, What::Length, [_, (_, end), _, (_, start), ..]) => match (round(start), round(end)) {
                    (Some(a), Some(b)) => Kind::Distance { a, b, value: value_text },
                    _ => continue,
                },
                (Tool::Slot, What::Across, [(l, _), _, (_, Geom::Line { a, .. }), ..]) => Kind::PointLineDistance { p: *a, l: *l, value: value_text },
                (Tool::Polygon, What::Radius, [(side, _), .., (c, circle)]) => match round(circle) {
                    // the circle goes through the corners; the other radius ends at a side
                    Some(p) if !self.polygon_inscribed => Kind::PointLineDistance { p, l: *side, value: value_text },
                    _ => Kind::Radius { c: *c, value: value_text },
                },
                (Tool::Line | Tool::Slot, What::Angle, [(l, Geom::Line { a, b }), ..]) => {
                    let start = if tool == Tool::Slot { new.get(3).and_then(|c| round(&c.1)).unwrap_or(*a) } else { *a };
                    if !self.angle_to_axis(*l, [*a, *b], start, &text, value, ev) {
                        left.push(what);
                    }
                    continue;
                }
                (Tool::Arc, What::Sweep, [(_, Geom::Arc { c, a, b }), ..]) => {
                    // an angle between lines is never over 180 degrees
                    let texts = if value > PI { vec![plain(&text).map_or(String::new(), |n| format!("360 deg - {n} deg")), format!("360 deg - ({text})"), format!("360 deg - ({text}) * 1 deg")] } else { vec![text] };
                    let Some(text) = same(&texts, if value > PI { TAU - value } else { value }, ev) else {
                        left.push(what);
                        continue;
                    };
                    let (c, a, b) = (*c, *a, *b);
                    let done = self.if_it_adds(ev, |s| {
                        let l1 = guide(s, c, a);
                        let l2 = guide(s, c, b);
                        s.constrain(Kind::Angle { l1, l2, value: text });
                    });
                    if !done {
                        left.push(what);
                    }
                    continue;
                }
                _ => continue,
            };
            if !self.if_it_adds(ev, |s| { s.constrain(kind); }) {
                left.push(what);
            }
        }
        if !left.is_empty() {
            let names: Vec<&str> = left.iter().map(|w| w.label()).collect();
            self.message = Some(format!("{} was not kept as a dimension: the constraints there already say it, or something else", names.join(" and ")));
        }
        self.solve(ev);
    }

    /// Holds a line to its angle from the X axis: level and upright ones as the mouse does it, others by a dimension to a
    /// level construction line as long as they are, which leaves nothing free.
    fn angle_to_axis(&mut self, l: Id, ends: [Id; 2], start: Id, text: &str, value: f64, ev: &Evaluated) -> bool {
        let square = plain(text).and_then(|v| match v.abs() {
            0.0 | 180.0 => Some(Kind::Horizontal(l)),
            90.0 => Some(Kind::Vertical(l)),
            _ => None,
        });
        if let Some(k) = square {
            return self.sketch.constraints.iter().any(|c| c.kind == k) || self.if_it_adds(ev, |s| { s.constrain(k); });
        }
        let text = text.trim();
        let texts = if value < 0.0 { vec![text.strip_prefix('-').unwrap_or(text).trim().to_string(), format!("-({text})"), format!("-({text}) * 1 deg")] } else { vec![text.to_string()] };
        let (Some(text), Some(p), Some([a, b])) = (same(&texts, value.abs(), ev), self.sketch.pos(start), self.sketch.pos(ends[0]).zip(self.sketch.pos(ends[1])).map(|(a, b)| [a, b])) else { return false };
        let long = dist2(a, b).sqrt();
        let was = self.sketch.clone();
        // a formula that comes to level or upright just now is still a formula
        self.sketch.constraints.retain(|c| c.kind != Kind::Horizontal(l) && c.kind != Kind::Vertical(l));
        let done = self.if_it_adds(ev, |s| {
            let end = s.add_point(p[0] + long, p[1]);
            let level = guide(s, start, end);
            s.constrain(Kind::Horizontal(level));
            s.constrain(Kind::Equal(level, l));
            s.constrain(Kind::Angle { l1: level, l2: l, value: text });
        });
        if !done {
            self.sketch = was;
        }
        done
    }

    /// Adds to the sketch what `add` does, unless it says what is said already or goes against it.
    fn if_it_adds(&mut self, ev: &Evaluated, add: impl FnOnce(&mut Sketch2d)) -> bool {
        let f = eval_fn(ev);
        let was = self.sketch.clone();
        let before = solve::solve(&mut was.clone(), &f);
        let from = was.next_id;
        add(&mut self.sketch);
        let after = solve::solve(&mut self.sketch, &f);
        let bad = after.conflicting.iter().any(|c| *c > from) || (before.ok() && !after.ok()) || after.redundant_equations > before.redundant_equations;
        if bad {
            self.sketch = was;
        }
        !bad
    }

    /// The size a box would have with the point at `p`, as it is written.
    fn size_now(&self, what: What, p: [f64; 2], unit: f64) -> String {
        let fmt_len = |v: f64| in_unit(v, unit);
        let o = if self.tool == Tool::Line { self.chain.and_then(|c| self.sketch.pos(c)) } else { self.clicks.first().copied() }.unwrap_or(p);
        let d = [p[0] - o[0], p[1] - o[1]];
        let whole = if self.tool == Tool::CenterRect { 2.0 } else { 1.0 };
        let deg = |a: f64| format!("{}°", super::fmt_len(a.to_degrees()).trim_end_matches(" mm"));
        match what {
            What::Length | What::Radius => fmt_len(d[0].hypot(d[1])),
            What::Diameter => fmt_len(2.0 * d[0].hypot(d[1])),
            What::Width => fmt_len(whole * d[0].abs()),
            What::Height => fmt_len(whole * d[1].abs()),
            What::Angle => deg(angle_of(o, p).abs()),
            What::Sweep => deg(self.clicks.get(1).map_or(0.0, |a| (angle_of(o, p) - angle_of(o, *a)).rem_euclid(TAU))),
            What::Sides => self.sides().to_string(),
            What::Across => fmt_len(self.clicks.get(1).map_or(0.0, |b| 2.0 * minor_of(o, *b, p))),
        }
    }

    /// The shape as it would be with the next point at `p`, for the tools whose clicks do not show it.
    pub(super) fn shape_with(&self, p: [f64; 2]) -> Vec<Vec<[f64; 2]>> {
        let mut s = Sketch2d::default();
        let done = match (self.tool, &self.clicks[..]) {
            (Tool::Polygon, [c]) => s.add_regular_polygon(*c, dist2(*c, p).sqrt(), self.sides(), self.polygon_inscribed, angle_of(*c, p)).is_ok(),
            (Tool::CenterRect, [c]) => {
                s.add_center_rectangle(*c, p);
                true
            }
            (Tool::Slot, [a, b]) => s.add_slot(*a, *b, minor_of(*a, *b, p)).is_ok(),
            (Tool::Arc3, [a, b]) => s.add_arc_3pt(*a, p, *b).is_ok(),
            (Tool::Arc, [c, a]) => {
                s.add_arc(*c, dist2(*c, *a).sqrt(), angle_of(*c, *a), angle_of(*c, p));
                true
            }
            _ => false,
        };
        if done { s.curves.iter().filter(|c| !c.construction).map(|c| curve_poly(&s, c)).collect() } else { vec![] }
    }

    /// Where the boxes stand in the window, clear of the mouse and of each other.
    fn box_places(&self, cam: &Camera, size: DVec2, view: egui::Rect, mouse: DVec2, p: [f64; 2]) -> Vec<egui::Rect> {
        let on = |q: [f64; 2]| self.to_screen(cam, size, view.min, q).unwrap_or(view.center());
        let o = if self.tool == Tool::Line { self.chain.and_then(|c| self.sketch.pos(c)) } else { self.clicks.first().copied() }.unwrap_or(p);
        let (so, sp) = (on(o), on(p));
        let mid = so + (sp - so) / 2.0;
        let along = if (sp - so).length() > 1.0 { (sp - so).normalized() } else { egui::vec2(1.0, 0.0) };
        let mut beside = egui::vec2(-along.y, along.x);
        if beside.y > 0.0 {
            beside = -beside;
        }
        let from = if self.tool == Tool::CenterRect { [2.0 * o[0] - p[0], 2.0 * o[1] - p[1]] } else { o };
        let sf = on(from);
        let away = |a: f32, b: f32| if a <= b { -1.0 } else { 1.0 };
        // under a shape that lies round its middle, not on it
        let under = match self.tool {
            Tool::Circle => so.y + (sp - so).length(),
            _ => self.shape_with(p).iter().flatten().map(|q| on(*q).y).fold(so.y, f32::max),
        } + 22.0;
        let mut out: Vec<egui::Rect> = vec![];
        for b in &self.typed.boxes {
            let at = match b.what {
                What::Width => egui::pos2(sf.x + (sp.x - sf.x) / 2.0, sf.y + 24.0 * away(sf.y, sp.y)),
                What::Height => egui::pos2(sf.x + 84.0 * away(sf.x, sp.x), sf.y + (sp.y - sf.y) / 2.0),
                What::Angle | What::Sweep => so + egui::vec2(-84.0 * if along.x < 0.0 { -1.0 } else { 1.0 }, 20.0),
                What::Diameter | What::Across => egui::pos2(so.x, under),
                What::Radius if self.tool == Tool::Polygon => egui::pos2(so.x, under),
                What::Sides => egui::pos2(so.x, under + 27.0),
                _ => mid + beside * egui::vec2(84.0, 34.0),
            };
            let room = view.shrink(4.0);
            let inside = |r: egui::Rect| r.translate(egui::vec2((room.min.x - r.min.x).max(0.0) + (room.max.x - r.max.x).min(0.0), (room.min.y - r.min.y).max(0.0) + (room.max.y - r.max.y).min(0.0)));
            let first = inside(egui::Rect::from_center_size(at, BOX));
            let cursor = view.min + egui::vec2(mouse.x as f32, mouse.y as f32);
            // the nearest place up or down that is free: a click has to go to the drawing, never to a box
            let r = (0..40)
                .map(|k| {
                    let y = (k + 1) / 2 * if k % 2 == 1 { -1 } else { 1 };
                    inside(first.translate(egui::vec2(0.0, y as f32 * 13.0)))
                })
                .find(|r| !r.expand(12.0).contains(cursor) && out.iter().all(|o| !o.expand(2.0).intersects(*r)))
                .unwrap_or(first);
            out.push(r);
        }
        out
    }

    /// Shows the boxes and takes what is typed in them. Gives where each is.
    pub fn typed_ui(&mut self, ui: &mut egui::Ui, cam: &Camera, size: DVec2, view: egui::Rect, ev: &Evaluated) -> Vec<egui::Rect> {
        self.read_typed(ev);
        let Some(mouse) = self.typed.mouse.filter(|_| !self.typed.boxes.is_empty()) else { return vec![] };
        let Some(p) = self.snap_at(cam, size, mouse).map(|s| s.p) else { return vec![] };
        let places = self.box_places(cam, size, view, mouse, p);
        let now: Vec<String> = self.typed.boxes.iter().map(|b| self.size_now(b.what, p, ev.default_length)).collect();
        self.typed.shown.clone_from(&now);
        for (i, (r, now)) in places.iter().zip(now).enumerate() {
            let b = &mut self.typed.boxes[i];
            let (wrong, on) = (matches!(b.value, Some(Err(_))), ui.memory(|m| m.has_focus(box_id(i))));
            let rim = if wrong { Color32::from_rgb(255, 90, 80) } else if on { Color32::from_rgb(120, 190, 255) } else if b.value.is_some() { Color32::from_rgb(240, 222, 130) } else { Color32::from_gray(90) };
            ui.painter().rect(*r, 4.0, Color32::from_rgb(30, 32, 38), Stroke::new(if on || wrong { 2.0 } else { 1.0 }, rim), egui::StrokeKind::Outside);
            ui.painter().text(r.left_center() + egui::vec2(5.0, 0.0), egui::Align2::LEFT_CENTER, b.what.label(), egui::FontId::proportional(11.0), Color32::from_gray(170));
            let field = egui::Rect::from_min_max(r.min + egui::vec2(54.0, 2.0), r.max - egui::vec2(3.0, 2.0));
            // Tab and Escape are the boxes' own: see `typed_keys`
            let mine = egui::EventFilter { tab: true, escape: true, horizontal_arrows: true, vertical_arrows: true };
            let edit = egui::TextEdit::singleline(&mut b.text).id(box_id(i)).frame(egui::Frame::NONE).margin(egui::Margin::symmetric(2, 1)).hint_text(now).event_filter(mine);
            let resp = ui.put(field, edit);
            if resp.has_focus() {
                self.typed.at = i;
            }
            // beside the box and not only under the mouse, which never gets there
            if let Some(Err(why)) = &self.typed.boxes[i].value {
                let text = ui.painter().layout(why.clone(), egui::FontId::proportional(11.5), Color32::from_rgb(255, 150, 140), 230.0);
                let wide = text.size() + egui::vec2(10.0, 6.0);
                let x = if r.max.x + 6.0 + wide.x <= view.max.x { r.max.x + 6.0 } else { r.min.x - 6.0 - wide.x };
                let at = egui::Rect::from_min_size(egui::pos2(x, r.min.y.min(view.max.y - wide.y)), wide);
                ui.painter().rect_filled(at, 4.0, Color32::from_rgb(60, 28, 30));
                ui.painter().galley(at.min + egui::vec2(5.0, 3.0), text, Color32::WHITE);
            }
        }
        self.read_typed(ev);
        places
    }
}

/// How large a box is, with its name.
const BOX: egui::Vec2 = egui::vec2(142.0, 22.0);

/// A length in the design's unit, which is also what a bare number typed is taken in; to a ten-thousandth of a millimetre or
/// finer.
fn in_unit(mm: f64, factor: f64) -> String {
    use construct_params::LengthUnit;
    let unit = LengthUnit::ALL.into_iter().find(|u| (u.factor() - factor).abs() < 1e-9).unwrap_or(LengthUnit::Millimetre);
    let places = 4 + unit.factor().log10().round() as usize;
    let s = format!("{:.places$}", mm / unit.factor());
    format!("{} {}", s.trim_end_matches('0').trim_end_matches('.'), unit.symbol())
}

/// The first of these texts that comes to `value`.
fn same(texts: &[String], value: f64, ev: &Evaluated) -> Option<String> {
    texts.iter().find(|t| ev.eval_field(t, Dim::ANGLE).is_ok_and(|v| (v - value).abs() < 1e-9)).cloned()
}

/// A construction line between two points.
fn guide(s: &mut Sketch2d, a: Id, b: Id) -> Id {
    let l = s.add_line(a, b);
    if let Some(c) = s.curves.last_mut() {
        c.construction = true;
    }
    l
}

/// Takes from the frame's input what is meant for the boxes, before anything else looks at it. What is typed after a Tab, Enter
/// or Escape in the same frame is held back in `later` for the next one, so that nothing goes to the wrong box however slow
/// the frames are.
pub fn typed_keys(ctx: &egui::Context, se: &mut SketchEdit, later: &mut Vec<egui::Event>) -> Option<Act> {
    use egui::{Event, Key};
    let n = se.typed.boxes.len();
    let focus = ctx.memory(|m| m.focused());
    let mut inside = (0..n).any(|i| focus == Some(box_id(i)));
    if n == 0 || (focus.is_some() && !inside) {
        return None;
    }
    let mut act = None;
    let mut begin = None;
    ctx.input_mut(|i| {
        let mut k = 0;
        while k < i.events.len() {
            match &i.events[k] {
                Event::Text(t) if !inside && t.starts_with(|c: char| c.is_ascii_digit() || ".(-".contains(c)) => {
                    inside = true;
                    begin = Some(se.typed.at.min(n - 1));
                }
                Event::Paste(_) if !inside => {
                    inside = true;
                    begin = Some(se.typed.at.min(n - 1));
                }
                Event::Key { key: Key::Tab, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.alt => {
                    let back = modifiers.shift;
                    i.events.remove(k);
                    if inside {
                        act = Some(if back { Act::Back } else { Act::Next });
                    } else {
                        begin = Some(if back { n - 1 } else { 0 });
                    }
                    later.extend(i.events.split_off(k));
                    break;
                }
                Event::Key { key: key @ (Key::Enter | Key::Escape), pressed: true, .. } if inside => {
                    act = Some(if *key == Key::Enter { Act::Finish } else { Act::Clear });
                    i.events.remove(k);
                    later.extend(i.events.split_off(k));
                    break;
                }
                _ => {}
            }
            k += 1;
        }
    });
    if let Some(b) = begin {
        ctx.memory_mut(|m| {
            // egui has seen the Tab too, and would go to the first button of the window
            m.move_focus(egui::FocusDirection::None);
            m.request_focus(box_id(b));
        });
    }
    if !later.is_empty() {
        ctx.request_repaint();
    }
    act
}
