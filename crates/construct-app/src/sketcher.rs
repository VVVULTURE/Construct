//! In-viewport sketch editing.

use crate::camera::Camera;
use construct_geom::Frame3;
use construct_model::FeatureId;
use construct_params::{Dim, Evaluated};
use construct_sketch::snap::{Snap, SnapKind, SnapOpts};
use construct_sketch::{Geom, Id, Kind, SCurve, Sketch2d, SolveReport, SolveStatus, solve};
use egui::{Color32, Pos2, Stroke};
use glam::{DVec2, DVec3};
use std::collections::BTreeSet;

/// A dashed line, of which only what is in sight is made: seen from close by an end can be any
/// number of pixels away, and a dash for every few of them would take all the memory there is.
pub fn dashes(painter: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke, dash: f32, gap: f32) {
    let sight = painter.clip_rect().expand(dash + gap);
    let (from, by) = (DVec2::new(a.x as f64, a.y as f64), DVec2::new(b.x as f64 - a.x as f64, b.y as f64 - a.y as f64));
    let (long, period) = (by.length(), (dash + gap) as f64);
    if !(long > 0.0 && long.is_finite() && from.is_finite() && period > 0.0) {
        return;
    }
    // how far along it comes into sight and goes out again
    let way = by / long;
    let (mut start, mut end) = (0.0, long);
    for (p, v, lo, hi) in [(from.x, way.x, sight.min.x, sight.max.x), (from.y, way.y, sight.min.y, sight.max.y)] {
        let (lo, hi) = (lo as f64 - p, hi as f64 - p);
        if v.abs() < 1e-12 {
            if lo > 0.0 || hi < 0.0 {
                return;
            }
            continue;
        }
        start = f64::max(start, (lo / v).min(hi / v));
        end = f64::min(end, (lo / v).max(hi / v));
    }
    let on = |t: f64| Pos2::new((from.x + way.x * t) as f32, (from.y + way.y * t) as f32);
    // counted, as adding a few pixels to a large number may change nothing
    let first = (start / period).floor();
    let count = ((end - start) / period).ceil().max(0.0) as usize + 1;
    for k in 0..count {
        let t = (first + k as f64) * period;
        if t < end {
            painter.line_segment([on(t.max(0.0)), on((t + dash as f64).min(long))], stroke);
        }
    }
}

#[path = "typed.rs"]
pub mod typed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Line,
    Rectangle,
    Circle,
    Arc,
    Point,
    CenterRect,
    Circle3,
    Arc3,
    Polygon,
    Slot,
    Fillet,
    Chamfer,
    Trim,
    Extend,
    Break,
    Spline,
    ControlSpline,
    Conic,
    Ellipse,
    EllipseArc,
}

impl Tool {
    pub const ALL: [(Tool, &'static str, &'static str); 21] = [
        (Tool::Select, "Select", "S"),
        (Tool::Line, "Line", "L"),
        (Tool::Rectangle, "Rectangle", "R"),
        (Tool::CenterRect, "Centre rect", "-"),
        (Tool::Circle, "Circle", "C"),
        (Tool::Circle3, "3-pt circle", "-"),
        (Tool::Arc, "Arc", "A"),
        (Tool::Arc3, "3-pt arc", "-"),
        (Tool::Polygon, "Polygon", "-"),
        (Tool::Slot, "Slot", "-"),
        (Tool::Spline, "Spline", "-"),
        (Tool::ControlSpline, "Ctrl spline", "-"),
        (Tool::Conic, "Conic", "-"),
        (Tool::Ellipse, "Ellipse", "-"),
        (Tool::EllipseArc, "Ellipse arc", "-"),
        (Tool::Point, "Point", "P"),
        (Tool::Fillet, "Fillet", "-"),
        (Tool::Chamfer, "Chamfer", "-"),
        (Tool::Trim, "Trim", "T"),
        (Tool::Extend, "Extend", "-"),
        (Tool::Break, "Break", "-"),
    ];

    /// How many clicks a drawing tool takes, for the click-collecting tools.
    fn clicks(self) -> usize {
        match self {
            Tool::CenterRect | Tool::Polygon => 2,
            Tool::Circle3 | Tool::Arc3 | Tool::Slot | Tool::Ellipse => 3,
            Tool::EllipseArc => 5,
            _ => 0,
        }
    }
}

/// The other radius of an ellipse about `c` with one end at `a`, set by any place `w`.
fn minor_of(c: [f64; 2], a: [f64; 2], w: [f64; 2]) -> f64 {
    let (ux, uy) = (a[0] - c[0], a[1] - c[1]);
    ((w[0] - c[0]) * -uy + (w[1] - c[1]) * ux).abs() / ux.hypot(uy).max(1e-9)
}

pub struct SketchEdit {
    /// See `enclosed`.
    counted: Option<(Sketch2d, usize, Vec<construct_sketch::profile::SketchIssue>)>,
    pub fid: FeatureId,
    pub original: Sketch2d,
    pub sketch: Sketch2d,
    pub frame: Frame3,
    pub frame_exact: bool,
    pub tool: Tool,
    pub chain: Option<Id>,
    pub clicks: Vec<[f64; 2]>,
    pub snap_ids: Vec<Option<Id>>,
    pub sel: BTreeSet<Id>,
    pub drag: Option<Id>,
    pub dim_edit: Option<(Id, String)>,
    pub report: Option<SolveReport>,
    pub message: Option<String>,
    pub is_new: bool,
    /// Value for fillet radius, chamfer distance, offset distance (an expression).
    pub tool_value: String,
    pub polygon_sides: usize,
    /// Degree of the control-point splines drawn, and the shape factor of the conics.
    pub cp_degree: usize,
    pub conic_rho: f64,
    pub polygon_inscribed: bool,
    /// Snapping switches (set from the app's saved settings).
    pub opts: SnapOpts,
    pub show_grid: bool,
    /// Model edges lying in the sketch plane (set by the app from the scene).
    pub model: construct_sketch::snap::ModelSnaps,
    /// Snaps of the clicks of the shape being drawn, and the points before it began.
    pending: Vec<Snap>,
    /// The sizes typed for it.
    pub typed: typed::Typed,
    op_before: Option<BTreeSet<Id>>,
    /// The sketch after the last finished edit with the line chain then going on, and those
    /// before and after it.
    settled: Step,
    back: Vec<Step>,
    ahead: Vec<Step>,
}

type Step = (Sketch2d, Option<Id>);

/// How many edits can be undone.
const STEPS: usize = 200;

pub const SNAP_PX: f64 = 9.0;

fn eval_fn(ev: &Evaluated) -> impl Fn(&str, bool) -> Result<f64, String> + '_ {
    move |t: &str, angle: bool| {
        ev.eval_field(t, if angle { Dim::ANGLE } else { Dim::LENGTH })
            .map_err(|e| e.to_string())
    }
}

pub fn fmt_len(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{s} mm")
}

impl SketchEdit {
    /// How many shapes the drawing encloses, and what is wrong with it. Asked for with every frame, and worked out anew only
    /// for another drawing.
    pub fn enclosed(&mut self) -> (usize, Vec<construct_sketch::profile::SketchIssue>) {
        if self.counted.as_ref().is_none_or(|c| c.0 != self.sketch) {
            let all = self.sketch.shapes();
            self.counted = Some((self.sketch.clone(), all.picks().count(), all.issues));
        }
        self.counted.as_ref().map(|c| (c.1, c.2.clone())).unwrap_or_default()
    }

    pub fn new(fid: FeatureId, sketch: Sketch2d, frame: Frame3, exact: bool, is_new: bool) -> Self {
        SketchEdit {
            fid,
            original: sketch.clone(),
            counted: None,
            settled: (sketch.clone(), None),
            back: vec![],
            ahead: vec![],
            sketch,
            frame,
            frame_exact: exact,
            tool: if is_new { Tool::Line } else { Tool::Select },
            chain: None,
            clicks: vec![],
            snap_ids: vec![],
            sel: BTreeSet::new(),
            drag: None,
            dim_edit: None,
            report: None,
            message: None,
            is_new,
            tool_value: "2 mm".into(),
            polygon_sides: 6,
            cp_degree: 3,
            conic_rho: 0.5,
            polygon_inscribed: true,
            opts: SnapOpts::default(),
            show_grid: true,
            model: Default::default(),
            pending: vec![],
            typed: Default::default(),
            op_before: None,
        }
    }

    /// Notes a finished edit, so that it can be undone. Called every frame: a shape half drawn
    /// and a point being dragged are not finished.
    pub fn settle(&mut self) {
        if self.drag.is_some() || !self.clicks.is_empty() {
            return;
        }
        if self.sketch == self.settled.0 {
            self.settled.1 = self.chain;
            return;
        }
        // Finish refuses an unsound sketch, and nothing but Cancel would then lead out of it
        if let Err(e) = self.sketch.validate()
            && self.settled.0.validate().is_ok()
        {
            (self.sketch, self.chain) = self.settled.clone();
            self.sel.clear();
            self.dim_edit = None;
            self.report = None;
            self.message = Some(format!("Taken back: {e}"));
            return;
        }
        let was = std::mem::replace(&mut self.settled, (self.sketch.clone(), self.chain));
        self.back.push(was);
        if self.back.len() > STEPS {
            self.back.remove(0);
        }
        self.ahead.clear();
    }

    /// Takes the sketch as it is for the last finished edit: after opening it or after a
    /// parameter changed it, which are not edits.
    pub fn take_as_settled(&mut self) {
        self.settled = (self.sketch.clone(), self.chain);
    }

    pub fn can_undo(&self) -> bool {
        !self.back.is_empty() || !self.clicks.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.ahead.is_empty()
    }

    /// Takes back the last edit, or the shape half drawn; `forward` takes the edit up again.
    pub fn step(&mut self, forward: bool, ev: &Evaluated) -> bool {
        if self.drag.is_some() {
            return false;
        }
        if !forward && !self.clicks.is_empty() {
            self.clicks.clear();
            self.snap_ids.clear();
            self.pending.clear();
            self.op_before = None;
            // a point made for it, such as the origin
            self.sketch = self.settled.0.clone();
            return true;
        }
        self.settle();
        let Some(to) = (if forward { self.ahead.pop() } else { self.back.pop() }) else { return false };
        (self.sketch, self.chain) = to.clone();
        let was = std::mem::replace(&mut self.settled, to);
        if forward { self.back.push(was) } else { self.ahead.push(was) }
        self.sel.clear();
        self.dim_edit = None;
        self.message = None;
        // for the degrees of freedom; nothing moves unless a parameter has changed since
        self.solve(ev);
        self.take_as_settled();
        true
    }

    fn tool_len(&self, ev: &Evaluated) -> Result<f64, String> {
        ev.eval_field(&self.tool_value, Dim::LENGTH).map_err(|e| e.to_string())
    }

    /// Runs a sketch edit; on error the sketch is left as it was and the message shown.
    fn try_edit(&mut self, ev: &Evaluated, f: impl FnOnce(&mut Sketch2d) -> Result<(), String>) -> bool {
        let before = self.sketch.clone();
        match f(&mut self.sketch) {
            Ok(()) => {
                self.sel.clear();
                self.solve(ev);
                true
            }
            Err(e) => {
                self.sketch = before;
                self.message = Some(e);
                false
            }
        }
    }

    /// AutoConstrain: adds the near-true relations (0.5 mm, 1 degree) and reports how many.
    pub fn auto_constrain(&mut self, ev: &Evaluated) -> usize {
        let f = eval_fn(ev);
        let n = self.sketch.auto_constrain(&f, 0.5, 1.0).len();
        self.solve(ev);
        self.message = Some(if n == 0 { "AutoConstrain: nothing to add".into() } else { format!("AutoConstrain added {n} constraint{}", if n == 1 { "" } else { "s" }) });
        n
    }

    /// Offsets the selected curves, a connected chain or one closed curve: closed shapes
    /// outward, or inward with `flip`; open chains to one side or the other.
    pub fn offset_selection(&mut self, ev: &Evaluated, flip: bool) -> bool {
        let curves: Vec<Id> = self.sel.iter().copied().filter(|i| self.sketch.curve(*i).is_some()).collect();
        if curves.is_empty() {
            self.message = Some("select the curves to offset".into());
            return false;
        }
        let d = match self.tool_len(ev) {
            Ok(d) => if flip != self.sketch.offset_goes_inward(&curves) { -d } else { d },
            Err(e) => {
                self.message = Some(e);
                return false;
            }
        };
        self.try_edit(ev, |s| s.offset_curves(&curves, d).map(|_| ()))
    }

    /// Mirrors the selected curves about the last selected line.
    pub fn mirror_selection(&mut self, ev: &Evaluated) -> bool {
        let curves: Vec<Id> = self.sel.iter().copied().filter(|i| self.sketch.curve(*i).is_some()).collect();
        let Some(axis) = curves.iter().rev().copied().find(|i| self.is_line(*i)) else {
            self.message = Some("select curves and a line to mirror about".into());
            return false;
        };
        let rest: Vec<Id> = curves.into_iter().filter(|i| *i != axis).collect();
        self.try_edit(ev, |s| s.mirror_curves(&rest, axis).map(|_| ()))
    }

    /// Circular pattern of the selected curves about the sketch origin (or a selected point).
    pub fn pattern_selection(&mut self, ev: &Evaluated, n: usize) -> bool {
        let curves: Vec<Id> = self.sel.iter().copied().filter(|i| self.sketch.curve(*i).is_some()).collect();
        let centre = self.sel.iter().find_map(|i| self.sketch.pos(*i)).unwrap_or([0.0, 0.0]);
        self.try_edit(ev, |s| s.pattern_curves_circular(&curves, centre, n, std::f64::consts::TAU).map(|_| ()))
    }

    pub fn solve(&mut self, ev: &Evaluated) {
        let f = eval_fn(ev);
        self.report = Some(solve::solve(&mut self.sketch, &f));
    }

    pub fn changed(&self) -> bool {
        self.sketch != self.original
    }

    pub fn to_screen(&self, cam: &Camera, size: DVec2, origin: Pos2, p: [f64; 2]) -> Option<Pos2> {
        let w = self.frame.to_world(DVec2::new(p[0], p[1]));
        cam.project(w, size)
            .map(|s| Pos2::new(origin.x + s.x as f32, origin.y + s.y as f32))
    }

    /// The cursor on the sketch plane.
    pub fn to_plane(&self, cam: &Camera, size: DVec2, px: DVec2) -> Option<[f64; 2]> {
        let (o, d) = cam.ray(px, size);
        let n = self.frame.z();
        let den = d.dot(n);
        if den.abs() < 1e-9 {
            return None;
        }
        let t = (self.frame.origin - o).dot(n) / den;
        let p = self.frame.to_local(o + d * t);
        Some([p.x, p.y])
    }

    /// Screen pixels per millimetre on the sketch plane around `p`.
    pub fn px_per_mm(&self, cam: &Camera, size: DVec2, p: [f64; 2]) -> f64 {
        let o = cam.project(self.frame.to_world(DVec2::new(p[0], p[1])), size);
        let x = cam.project(self.frame.to_world(DVec2::new(p[0] + 1.0, p[1])), size);
        let y = cam.project(self.frame.to_world(DVec2::new(p[0], p[1] + 1.0)), size);
        match (o, x, y) {
            (Some(o), Some(x), Some(y)) => (((x - o).length() + (y - o).length()) / 2.0).max(1e-9),
            _ => 1.0,
        }
    }

    /// The grid spacing shown and snapped to at this zoom (mm).
    pub fn grid_step(&self, cam: &Camera, size: DVec2) -> f64 {
        let c = self.to_plane(cam, size, size / 2.0).unwrap_or([0.0, 0.0]);
        construct_sketch::snap::grid_step(self.px_per_mm(cam, size, c), 14.0)
    }

    /// The previous point of the shape being drawn, for angle snaps.
    fn reference(&self) -> Option<[f64; 2]> {
        match self.tool {
            Tool::Line => self.chain.and_then(|c| self.sketch.pos(c)),
            Tool::Arc | Tool::Slot | Tool::Polygon | Tool::Arc3 | Tool::Circle3 | Tool::Spline | Tool::ControlSpline | Tool::Conic | Tool::Ellipse | Tool::EllipseArc => {
                self.clicks.last().copied()
            }
            _ => None,
        }
    }

    /// Where the cursor snaps to, with what it snapped to.
    pub fn snap_at(&self, cam: &Camera, size: DVec2, px: DVec2) -> Option<Snap> {
        self.mouse_snap(cam, size, px).map(|s| self.hold_snap(s))
    }

    /// Where the mouse alone would have it.
    fn mouse_snap(&self, cam: &Camera, size: DVec2, px: DVec2) -> Option<Snap> {
        let p = self.to_plane(cam, size, px)?;
        let mut o = self.opts;
        o.grid_step = self.grid_step(cam, size);
        if matches!(self.tool, Tool::Select | Tool::Trim | Tool::Extend | Tool::Break) {
            return Some(Snap { p, kind: SnapKind::Free, guides: vec![] });
        }
        if matches!(self.tool, Tool::Fillet | Tool::Chamfer) {
            o.grid = false;
            o.align = false;
            o.angle = false;
        }
        Some(construct_sketch::snap::snap_with(&self.sketch, &self.model, p, self.px_per_mm(cam, size, p), self.reference(), &o))
    }

    /// Points inside cut and offset splines, unless the curve or the point is selected.
    fn hidden_points(&self) -> BTreeSet<Id> {
        let mut h = self.sketch.inner_points();
        if !h.is_empty() {
            for c in self.sketch.curves.iter().filter(|c| self.sel.contains(&c.id)) {
                curve_points(&c.geom).iter().for_each(|p| { h.remove(p); });
            }
            self.sel.iter().for_each(|p| { h.remove(p); });
        }
        h
    }

    fn nearest_point(&self, cam: &Camera, size: DVec2, px: DVec2) -> Option<Id> {
        let mut best: Option<(f64, Id)> = None;
        let hidden = self.hidden_points();
        for p in self.sketch.points.iter().filter(|p| !hidden.contains(&p.id)) {
            let w = self.frame.to_world(DVec2::new(p.x, p.y));
            if let Some(s) = cam.project(w, size) {
                let d = (s - px).length();
                if d < SNAP_PX && best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, p.id));
                }
            }
        }
        best.map(|(_, id)| id)
    }

    fn curve_px_dist(&self, cam: &Camera, size: DVec2, px: DVec2, c: &SCurve) -> f64 {
        let pts = self.curve_poly(c);
        let mut best = f64::INFINITY;
        let proj: Vec<Option<DVec2>> = pts
            .iter()
            .map(|p| cam.project(self.frame.to_world(DVec2::new(p[0], p[1])), size))
            .collect();
        for w in proj.windows(2) {
            if let (Some(a), Some(b)) = (w[0], w[1]) {
                let ab = b - a;
                let t = if ab.length_squared() > 0.0 {
                    ((px - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                best = best.min((a + ab * t - px).length());
            }
        }
        best
    }

    pub fn curve_poly(&self, c: &SCurve) -> Vec<[f64; 2]> {
        curve_poly(&self.sketch, c)
    }
}

fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l = d[0] * d[0] + d[1] * d[1];
    let t = if l > 0.0 { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l).clamp(0.0, 1.0) } else { 0.0 };
    (a[0] + d[0] * t - p[0]).hypot(a[1] + d[1] * t - p[1])
}

/// A curve as a polyline in sketch coordinates.
pub fn curve_poly(s: &Sketch2d, c: &SCurve) -> Vec<[f64; 2]> {
    // Every curve that is not made of lines and arcs goes through its NURBS form. If the NURBS
    // cannot be built (a damaged file with a missing or stacked point) the control points are
    // drawn instead, so nothing here can fail on bad data.
    if !matches!(c.geom, Geom::Line { .. } | Geom::Circle { .. } | Geom::Arc { .. }) {
        return match s.nurbs(c.id) {
            Some(n) => n.smooth(),
            None => construct_sketch::curve_points(&c.geom).iter().filter_map(|p| s.pos(*p)).collect(),
        };
    }
    match c.geom {
        Geom::Line { a, b } => vec![s.pos(a).unwrap_or_default(), s.pos(b).unwrap_or_default()],
        Geom::Circle { c: cc, r } => {
            let p = s.pos(cc).unwrap_or_default();
            (0..=72)
                .map(|i| {
                    let t = i as f64 / 72.0 * std::f64::consts::TAU;
                    [p[0] + r * t.cos(), p[1] + r * t.sin()]
                })
                .collect()
        }
        Geom::Arc { c: cc, a, b } => {
            let (pc, pa, pb) = (
                s.pos(cc).unwrap_or_default(),
                s.pos(a).unwrap_or_default(),
                s.pos(b).unwrap_or_default(),
            );
            let r = ((pa[0] - pc[0]).powi(2) + (pa[1] - pc[1]).powi(2)).sqrt();
            let t0 = (pa[1] - pc[1]).atan2(pa[0] - pc[0]);
            let mut t1 = (pb[1] - pc[1]).atan2(pb[0] - pc[0]);
            while t1 <= t0 {
                t1 += std::f64::consts::TAU;
            }
            let n = (((t1 - t0) / std::f64::consts::TAU) * 72.0).ceil().max(4.0) as usize;
            (0..=n)
                .map(|i| {
                    let t = t0 + (t1 - t0) * i as f64 / n as f64;
                    [pc[0] + r * t.cos(), pc[1] + r * t.sin()]
                })
                .collect()
        }
        // The guard above sends every other curve through its NURBS, so this arm cannot be
        // reached. It stays an error rather than a panic: a new curve kind added later must be
        // handled here, not crash a file open.
        Geom::Spline { .. }
        | Geom::Ellipse { .. }
        | Geom::EllipseArc { .. }
        | Geom::CpSpline { .. }
        | Geom::Nurbs { .. }
        | Geom::Conic { .. } => Vec::new(),
    }
}

impl SketchEdit {
    /// The curve under the cursor, for the tools that cut and lengthen.
    fn curve_under(&self, cam: &Camera, size: DVec2, px: DVec2) -> Option<Id> {
        let near = self.sketch.curves.iter().map(|c| (self.curve_px_dist(cam, size, px, c), c.id)).filter(|c| c.0 < SNAP_PX);
        near.min_by(|a, b| a.0.total_cmp(&b.0)).map(|c| c.1)
    }

    /// What a click with Trim takes away, or what one with Extend adds, as lines to draw.
    fn cut_preview(&self, cam: &Camera, size: DVec2, px: DVec2) -> Option<(Vec<[f64; 2]>, Color32)> {
        let id = self.curve_under(cam, size, px)?;
        let at = self.to_plane(cam, size, px)?;
        let mut after = self.sketch.clone();
        let here = self.curve_poly(self.sketch.curve(id)?);
        let off = |p: [f64; 2], line: &[[f64; 2]]| line.windows(2).map(|w| seg_dist(p, w[0], w[1])).fold(f64::INFINITY, f64::min);
        let size_of = here.iter().map(|p| (p[0] - here[0][0]).hypot(p[1] - here[0][1])).fold(0.0, f64::max);
        if self.tool == Tool::Trim {
            after.trim(id, at).ok()?;
            let kept: Vec<Vec<[f64; 2]>> = after.curves.iter().filter(|c| c.id == id || self.sketch.curve(c.id).is_none()).map(|c| curve_poly(&after, c)).collect();
            // the stretch round the cursor that is on none of the pieces left
            let fine: Vec<[f64; 2]> = here.windows(2).flat_map(|w| (0..40).map(|i| i as f64 / 40.0).map(|t| [w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t])).chain(here.last().copied()).collect();
            let gone = |p: &[f64; 2]| kept.iter().all(|k| off(*p, k) > 2e-3 * size_of);
            let n = fine.len();
            let i = (0..n).min_by(|a, b| (fine[*a][0] - at[0]).hypot(fine[*a][1] - at[1]).total_cmp(&(fine[*b][0] - at[0]).hypot(fine[*b][1] - at[1])))?;
            let round = self.sketch.curve(id)?.geom.is_closed();
            let mut line = vec![fine[i]];
            for k in 1..n {
                let j = i + k;
                let Some(p) = fine.get(if round { j % n } else { j }).filter(|p| gone(p)) else { break };
                line.push(*p);
            }
            for k in 1..n {
                let j = if round { Some((i + n - k) % n) } else { i.checked_sub(k) };
                let Some(p) = j.map(|j| fine[j]).filter(|p| gone(p)) else { break };
                line.insert(0, p);
            }
            return Some((line, Color32::from_rgb(255, 90, 80)));
        }
        after.extend(id, at).ok()?;
        let long = curve_poly(&after, after.curve(id)?);
        let fine: Vec<[f64; 2]> = long.windows(2).flat_map(|w| (0..40).map(|i| i as f64 / 40.0).map(|t| [w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t])).chain(long.last().copied()).collect();
        Some((fine.into_iter().filter(|p| off(*p, &here) > 2e-3 * size_of).collect(), Color32::from_rgb(110, 220, 130)))
    }

    fn pick(&self, cam: &Camera, size: DVec2, px: DVec2) -> Option<Id> {
        if let Some(p) = self.nearest_point(cam, size, px) {
            return Some(p);
        }
        let mut best: Option<(f64, Id)> = None;
        for c in &self.sketch.curves {
            let d = self.curve_px_dist(cam, size, px, c);
            if d < SNAP_PX && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, c.id));
            }
        }
        best.map(|(_, id)| id)
    }

    fn point_at(&mut self, snap: Option<Id>, p: [f64; 2]) -> Id {
        snap.unwrap_or_else(|| self.sketch.add_point(p[0], p[1]))
    }

    /// Handles a click on the sketch plane. Returns true when the sketch changed.
    pub fn click(
        &mut self,
        cam: &Camera,
        size: DVec2,
        px: DVec2,
        shift: bool,
        ev: &Evaluated,
    ) -> bool {
        self.read_typed(ev);
        if let Some(why) = self.wrong_typed() {
            self.message = Some(why);
            return false;
        }
        let Some(sn) = self.snap_at(cam, size, px) else {
            return false;
        };
        let half = self.mouse_snap(cam, size, px).and_then(|s| self.half_tie(&s));
        let drawing = !matches!(self.tool, Tool::Select | Tool::Trim | Tool::Extend | Tool::Break | Tool::Fillet | Tool::Chamfer);
        if self.clicks.is_empty() {
            self.pending.clear();
            self.op_before = None;
        }
        if self.op_before.is_none() {
            self.op_before = Some(self.sketch.points.iter().map(|p| p.id).collect());
        }
        let snap = match sn.kind {
            SnapKind::Origin if drawing => Some(construct_sketch::snap::origin_point(&mut self.sketch)),
            k => k.point(),
        };
        self.pending.push(sn.clone());
        let (tool, from, step, before_it) = (self.tool, self.sketch.next_id, self.clicks.len(), self.keep_typed());
        let changed = self.click_at(cam, size, px, shift, ev, snap, sn.p, sn.p);
        if !changed && self.clicks.len() <= step {
            self.unkeep_typed(before_it);
        }
        if self.clicks.is_empty() {
            let snaps = std::mem::take(&mut self.pending);
            let before = self.op_before.take().unwrap_or_default();
            if changed && drawing {
                let mut any = false;
                for sn in &snaps {
                    let target = sn.kind.point();
                    let newp = self
                        .sketch
                        .points
                        .iter()
                        .filter(|q| !before.contains(&q.id) && Some(q.id) != target)
                        .map(|q| ((q.x - sn.p[0]).hypot(q.y - sn.p[1]), q.id))
                        .filter(|(d, _)| *d < 1e-6)
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map(|(_, id)| id);
                    let Some(np) = newp else { continue };
                    if let Some(t) = target
                        && self.sketch.constraints.iter().any(|c| c.kind == Kind::Coincident(np, t) || c.kind == Kind::Coincident(t, np))
                    {
                        continue;
                    }
                    any |= !construct_sketch::snap::anchor(&mut self.sketch, sn, np).is_empty();
                }
                if any {
                    self.solve(ev);
                }
                self.typed_to_dimensions(tool, from, ev);
                if let Some(half) = half {
                    self.tie_half(half, sn.p, &before, ev);
                    self.solve(ev);
                }
            }
        }
        changed
    }

    #[allow(clippy::too_many_arguments)]
    fn click_at(
        &mut self,
        cam: &Camera,
        size: DVec2,
        px: DVec2,
        shift: bool,
        ev: &Evaluated,
        snap: Option<Id>,
        sp: [f64; 2],
        p: [f64; 2],
    ) -> bool {
        match self.tool {
            Tool::Select => {
                match self.pick(cam, size, px) {
                    Some(id) => {
                        if !shift {
                            self.sel.clear();
                        }
                        if !self.sel.remove(&id) {
                            self.sel.insert(id);
                        }
                    }
                    None if !shift => self.sel.clear(),
                    None => {}
                }
                false
            }
            Tool::Point => {
                if snap.is_none() {
                    self.sketch.add_point(p[0], p[1]);
                    return true;
                }
                false
            }
            Tool::Line => {
                match self.chain {
                    None => {
                        let id = self.point_at(snap, sp);
                        self.chain = Some(id);
                        snap.is_none()
                    }
                    Some(start) => {
                        if Some(start) == snap {
                            return false;
                        }
                        let a = self.sketch.pos(start).unwrap_or_default();
                        let mut q = sp;
                        if self.has_typed() && dist2(a, q) < 1e-12 {
                            self.message = Some("the line has no length yet".into());
                            return false;
                        }
                        let (dx, dy) = (q[0] - a[0], q[1] - a[1]);
                        let horiz = snap.is_none() && dy.abs() < 1e-9 && dx.abs() > 1e-9;
                        let vert = snap.is_none() && dx.abs() < 1e-9 && dy.abs() > 1e-9;
                        if horiz {
                            q[1] = a[1];
                        }
                        if vert {
                            q[0] = a[0];
                        }
                        let b = self.point_at(snap, q);
                        let l = self.sketch.add_line(start, b);
                        if horiz {
                            self.sketch.constrain(Kind::Horizontal(l));
                        } else if vert {
                            self.sketch.constrain(Kind::Vertical(l));
                        }
                        // Closing onto an existing point ends the chain.
                        self.chain = if snap.is_some() { None } else { Some(b) };
                        self.solve(ev);
                        true
                    }
                }
            }
            Tool::Rectangle | Tool::Circle => {
                self.clicks.push(sp);
                self.snap_ids.push(snap);
                if self.clicks.len() < 2 {
                    return false;
                }
                let (p0, p1) = (self.clicks[0], self.clicks[1]);
                let s0 = self.snap_ids[0];
                self.clicks.clear();
                self.snap_ids.clear();
                if self.tool == Tool::Rectangle {
                    if (p1[0] - p0[0]).abs() < 1e-6 || (p1[1] - p0[1]).abs() < 1e-6 {
                        self.message = Some("a rectangle needs a width and a height".into());
                        return false;
                    }
                    self.sketch.add_rectangle(p0, p1);
                } else {
                    let r = ((p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2)).sqrt();
                    if r < 1e-6 {
                        return false;
                    }
                    let (cid, center) = self.sketch.add_circle(p0, r);
                    if let Some(s0) = s0 {
                        // reuse the snapped point as the centre
                        if let Some(c) = self.sketch.curves.iter_mut().find(|c| c.id == cid) {
                            c.geom = Geom::Circle { c: s0, r };
                        }
                        self.sketch.delete(&[center]);
                    }
                }
                self.solve(ev);
                true
            }
            Tool::Fillet | Tool::Chamfer => {
                let Some(corner) = snap else {
                    self.message = Some("click the corner point between two lines".into());
                    return false;
                };
                let d = match self.tool_len(ev) {
                    Ok(d) => d,
                    Err(e) => {
                        self.message = Some(e);
                        return false;
                    }
                };
                let text = self.tool_value.clone();
                let fillet = self.tool == Tool::Fillet;
                self.try_edit(ev, |s| if fillet { s.fillet_corner(corner, d, &text).map(|_| ()) } else { s.chamfer_corner(corner, d).map(|_| ()) })
            }
            Tool::Trim | Tool::Extend | Tool::Break => {
                let Some(cid) = self.curve_under(cam, size, px) else { return false };
                let tool = self.tool;
                self.try_edit(ev, |s| match tool {
                    Tool::Trim => s.trim(cid, p),
                    Tool::Extend => s.extend(cid, p),
                    _ => s.break_at_crossings(cid).map(|_| ()),
                })
            }
            t if t.clicks() > 0 => {
                self.clicks.push(sp);
                self.snap_ids.push(snap);
                if self.clicks.len() < t.clicks() {
                    return false;
                }
                let c = std::mem::take(&mut self.clicks);
                self.snap_ids.clear();
                let (sides, insc) = (self.sides(), self.polygon_inscribed);
                self.try_edit(ev, |s| match t {
                    Tool::CenterRect => {
                        if (c[1][0] - c[0][0]).abs() < 1e-6 || (c[1][1] - c[0][1]).abs() < 1e-6 {
                            return Err("a rectangle needs a width and a height".into());
                        }
                        s.add_center_rectangle(c[0], c[1]);
                        Ok(())
                    }
                    Tool::Polygon => {
                        let (dx, dy) = (c[1][0] - c[0][0], c[1][1] - c[0][1]);
                        s.add_regular_polygon(c[0], dx.hypot(dy), sides, insc, dy.atan2(dx)).map(|_| ())
                    }
                    Tool::Circle3 => s.add_circle_3pt(c[0], c[1], c[2]).map(|_| ()),
                    Tool::Arc3 => s.add_arc_3pt(c[0], c[2], c[1]).map(|_| ()),
                    Tool::Slot => {
                        // third click: any point on the slot's edge sets its half-width
                        let (a, b, w) = (c[0], c[1], c[2]);
                        let (ux, uy) = (b[0] - a[0], b[1] - a[1]);
                        let l = ux.hypot(uy);
                        if l < 1e-9 {
                            return Err("a slot needs two different centres".into());
                        }
                        let r = ((w[0] - a[0]) * -uy + (w[1] - a[1]) * ux).abs() / l;
                        s.add_slot(a, b, r).map(|_| ())
                    }
                    Tool::EllipseArc => {
                        let rb = minor_of(c[0], c[1], c[2]);
                        s.add_ellipse_arc(c[0], c[1], rb, c[3], c[4]).map(|_| ())
                    }
                    Tool::Ellipse => {
                        // centre, end of the major radius, then any point setting the minor radius
                        let (cc, a, w) = (c[0], c[1], c[2]);
                        let (ux, uy) = (a[0] - cc[0], a[1] - cc[1]);
                        let l = ux.hypot(uy);
                        if l < 1e-9 {
                            return Err("an ellipse needs a major radius".into());
                        }
                        let rb = ((w[0] - cc[0]) * -uy + (w[1] - cc[1]) * ux).abs() / l;
                        if rb < 1e-6 {
                            return Err("an ellipse needs a minor radius".into());
                        }
                        s.add_ellipse(cc, a, rb);
                        Ok(())
                    }
                    _ => Ok(()),
                })
            }
            Tool::Spline | Tool::ControlSpline => {
                // clicking the first point closes the spline; clicking the last one again ends it
                if self.clicks.len() >= 3
                    && (snap.is_some() && snap == self.snap_ids[0] || dist2(sp, self.clicks[0]) < 1e-9)
                {
                    return self.finish_spline(ev, true);
                }
                if let Some(l) = self.clicks.last()
                    && dist2(*l, sp) < 1e-9
                {
                    return self.finish_spline(ev, false);
                }
                self.clicks.push(sp);
                self.snap_ids.push(snap);
                false
            }
            Tool::Conic => {
                // the two ends, then the corner their tangents meet in
                self.clicks.push(sp);
                self.snap_ids.push(snap);
                if self.clicks.len() < 3 {
                    return false;
                }
                let c = std::mem::take(&mut self.clicks);
                let snaps = std::mem::take(&mut self.snap_ids);
                if let Err(e) = construct_sketch::spline::conic(c[0], c[2], c[1], self.conic_rho) {
                    self.message = Some(e);
                    return false;
                }
                let ids = self.points_for(&c, &snaps);
                let id = self.sketch.alloc();
                self.sketch.curves.push(SCurve { id, geom: Geom::Conic { a: ids[0], b: ids[1], apex: ids[2], rho: self.conic_rho }, construction: false });
                self.solve(ev);
                true
            }
            Tool::Arc => {
                self.clicks.push(sp);
                self.snap_ids.push(snap);
                if self.clicks.len() < 3 {
                    return false;
                }
                let (c, a, b) = (self.clicks[0], self.clicks[1], self.clicks[2]);
                let ids = std::mem::take(&mut self.snap_ids);
                self.clicks.clear();
                let r = ((a[0] - c[0]).powi(2) + (a[1] - c[1]).powi(2)).sqrt();
                if r < 1e-6 {
                    return false;
                }
                let a0 = (a[1] - c[1]).atan2(a[0] - c[0]);
                let a1 = (b[1] - c[1]).atan2(b[0] - c[0]);
                let id = self.sketch.add_arc(c, r, a0, a1);
                if let Some(Geom::Arc {
                    c: pc,
                    a: pa,
                    b: pb,
                }) = self.sketch.curve(id).map(|c| c.geom.clone())
                {
                    for (new, snapped) in [(pc, ids[0]), (pa, ids[1]), (pb, ids[2])] {
                        if let Some(s) = snapped {
                            self.sketch.constrain(Kind::Coincident(new, s));
                        }
                    }
                }
                self.solve(ev);
                true
            }
            _ => false,
        }
    }

    /// The degree a control-point spline of `n` points gets: what was asked, as far as they allow.
    fn degree_for(&self, n: usize) -> usize {
        self.cp_degree.min(n.saturating_sub(1)).max(1)
    }

    /// The points of a curve being drawn; snapped clicks reuse the points that are there, so the
    /// curve stays attached to them.
    fn points_for(&mut self, clicks: &[[f64; 2]], snaps: &[Option<Id>]) -> Vec<Id> {
        clicks.iter().zip(snaps).map(|(p, sn)| sn.unwrap_or_else(|| self.sketch.add_point(p[0], p[1]))).collect()
    }

    /// Gives a conic another shape factor or a control-point spline another degree.
    pub fn reshape(&mut self, id: Id, new_rho: Option<f64>, new_degree: Option<usize>, ev: &Evaluated) {
        let Some(c) = self.sketch.curves.iter_mut().find(|c| c.id == id) else { return };
        match &mut c.geom {
            Geom::Conic { rho, .. } => *rho = new_rho.unwrap_or(*rho),
            Geom::CpSpline { degree, .. } => *degree = new_degree.unwrap_or(*degree),
            _ => return,
        }
        self.solve(ev);
    }

    /// Ends a spline being drawn (Enter, or clicking its last point again). Returns true
    /// when a spline was added.
    pub fn finish_spline(&mut self, ev: &Evaluated, closed: bool) -> bool {
        if !matches!(self.tool, Tool::Spline | Tool::ControlSpline) {
            return false;
        }
        let clicks = std::mem::take(&mut self.clicks);
        let snaps = std::mem::take(&mut self.snap_ids);
        if clicks.len() < 2 {
            return false;
        }
        let degree = self.degree_for(clicks.len());
        let control = self.tool == Tool::ControlSpline;
        if (if control { construct_sketch::spline::cp_spline(&clicks, closed, degree) } else { construct_sketch::spline::fit_spline(&clicks, closed) }).is_err() {
            self.message = Some("a spline needs distinct points (three for a closed one)".into());
            return false;
        }
        let ids = self.points_for(&clicks, &snaps);
        let id = self.sketch.alloc();
        self.sketch.curves.push(SCurve { id, geom: if control { Geom::CpSpline { ctrl: ids, closed, degree } } else { Geom::Spline { pts: ids, closed, handles: vec![] } }, construction: false });
        self.solve(ev);
        true
    }

    pub fn begin_drag(&mut self, cam: &Camera, size: DVec2, px: DVec2) {
        if self.tool == Tool::Select {
            self.drag = self.nearest_point(cam, size, px);
        }
    }

    pub fn drag_to(&mut self, cam: &Camera, size: DVec2, px: DVec2, ev: &Evaluated) -> bool {
        let Some(id) = self.drag else { return false };
        let Some(p) = self.to_plane(cam, size, px) else {
            return false;
        };
        let f = eval_fn(ev);
        self.report = Some(solve::solve_drag(&mut self.sketch, &f, id, p));
        true
    }

    pub fn escape(&mut self) -> bool {
        if self.has_typed() {
            self.clear_typed();
            return true;
        }
        let busy = self.chain.is_some() || !self.clicks.is_empty() || self.dim_edit.is_some();
        self.drop_shape();
        self.dim_edit = None;
        if !busy {
            if self.tool != Tool::Select {
                self.tool = Tool::Select;
                return true;
            }
            if !self.sel.is_empty() {
                self.sel.clear();
                return true;
            }
            return false;
        }
        true
    }

    fn sel_split(&self) -> (Vec<Id>, Vec<Id>, Vec<Id>) {
        let mut pts = vec![];
        let mut curves = vec![];
        let mut cons = vec![];
        for id in &self.sel {
            if self.sketch.point(*id).is_some() {
                pts.push(*id);
            } else if self.sketch.curve(*id).is_some() {
                curves.push(*id);
            } else if self.sketch.constraint(*id).is_some() {
                cons.push(*id);
            }
        }
        (pts, curves, cons)
    }

    fn is_line(&self, id: Id) -> bool {
        matches!(
            self.sketch.curve(id).map(|c| &c.geom),
            Some(Geom::Line { .. })
        )
    }
    fn is_round(&self, id: Id) -> bool {
        matches!(
            self.sketch.curve(id).map(|c| &c.geom),
            Some(Geom::Circle { .. } | Geom::Arc { .. })
        )
    }

    fn is_oval(&self, id: Id) -> bool {
        matches!(self.sketch.curve(id).map(|c| &c.geom), Some(Geom::Ellipse { .. } | Geom::EllipseArc { .. }))
    }

    /// Constraint buttons available for the current selection.
    pub fn constraint_options(&self) -> Vec<(&'static str, Kind)> {
        let (p, c, _) = self.sel_split();
        let mut v = Vec::new();
        match (p.len(), c.len()) {
            (2, 0) => {
                v.push(("Coincident", Kind::Coincident(p[0], p[1])));
                v.push(("Horizontal", Kind::HorizontalPoints(p[0], p[1])));
                v.push(("Vertical", Kind::VerticalPoints(p[0], p[1])));
            }
            (1, 1) => {
                v.push(("On curve", Kind::PointOnCurve(p[0], c[0])));
                if self.is_line(c[0]) {
                    v.push(("Midpoint", Kind::Midpoint(p[0], c[0])));
                }
            }
            (2, 1) if self.is_line(c[0]) => {
                v.push(("Symmetric", Kind::Symmetric(p[0], p[1], c[0])))
            }
            (0, 1) if self.is_line(c[0]) => {
                v.push(("Horizontal", Kind::Horizontal(c[0])));
                v.push(("Vertical", Kind::Vertical(c[0])));
            }
            (0, 2) => {
                let (a, b) = (c[0], c[1]);
                if self.is_line(a) && self.is_line(b) {
                    v.push(("Parallel", Kind::Parallel(a, b)));
                    v.push(("Perpendicular", Kind::Perpendicular(a, b)));
                    v.push(("Equal", Kind::Equal(a, b)));
                }
                if self.is_round(a) && self.is_round(b) {
                    v.push(("Concentric", Kind::Concentric(a, b)));
                    v.push(("Equal", Kind::Equal(a, b)));
                }
                if self.is_oval(a) && self.is_oval(b) {
                    v.push(("Equal", Kind::Equal(a, b)));
                }
                let plain = |c: Id| self.is_line(c) || self.is_round(c);
                let joined = construct_sketch::solve::joint(&self.sketch, a, b).is_some();
                if !(self.is_line(a) && self.is_line(b)) {
                    v.push(("Tangent", Kind::Tangent(a, b)));
                }
                if joined && !(plain(a) && plain(b)) {
                    v.push(("Curvature", Kind::Curvature(a, b)));
                }
            }
            _ => {}
        }
        v
    }

    /// The dimension for the current selection, with its current value as text.
    pub fn dimension_option(&self) -> Option<Kind> {
        let (p, c, _) = self.sel_split();
        let s = &self.sketch;
        let len = |k: &Kind| s.measure(k).map(fmt_len).unwrap_or_else(|| "10 mm".into());
        Some(match (p.len(), c.len()) {
            (0, 1) => match s.curve(c[0])?.geom {
                Geom::Line { .. } => {
                    let k = Kind::Length {
                        l: c[0],
                        value: String::new(),
                    };
                    Kind::Length {
                        l: c[0],
                        value: len(&k),
                    }
                }
                Geom::Circle { .. } => {
                    let k = Kind::Diameter {
                        c: c[0],
                        value: String::new(),
                    };
                    Kind::Diameter {
                        c: c[0],
                        value: len(&k),
                    }
                }
                Geom::Arc { .. } => {
                    let k = Kind::Radius {
                        c: c[0],
                        value: String::new(),
                    };
                    Kind::Radius {
                        c: c[0],
                        value: len(&k),
                    }
                }
                // the major radius first, and the minor one when that is there
                Geom::Ellipse { c: o, a, .. } | Geom::EllipseArc { c: o, a, .. } => {
                    let major = s.constraints.iter().any(|k| matches!(k.kind, Kind::Distance { a: p, b: q, .. } if (p, q) == (o, a) || (q, p) == (o, a)));
                    let k = if major { Kind::Radius { c: c[0], value: String::new() } } else { Kind::Distance { a: o, b: a, value: String::new() } };
                    let value = len(&k);
                    if major { Kind::Radius { c: c[0], value } } else { Kind::Distance { a: o, b: a, value } }
                }
                // No single dimension describes a spline, control-point spline or conic.
                Geom::Spline { .. } | Geom::CpSpline { .. } | Geom::Nurbs { .. } | Geom::Conic { .. } => {
                    return None
                }
            },
            (2, 0) => {
                let k = Kind::Distance {
                    a: p[0],
                    b: p[1],
                    value: String::new(),
                };
                Kind::Distance {
                    a: p[0],
                    b: p[1],
                    value: len(&k),
                }
            }
            (1, 1) if self.is_line(c[0]) => {
                let k = Kind::PointLineDistance {
                    p: p[0],
                    l: c[0],
                    value: String::new(),
                };
                Kind::PointLineDistance {
                    p: p[0],
                    l: c[0],
                    value: len(&k),
                }
            }
            (0, 2) if self.is_line(c[0]) && self.is_line(c[1]) => {
                let k = Kind::Angle {
                    l1: c[0],
                    l2: c[1],
                    value: String::new(),
                };
                let v = s
                    .measure(&k)
                    .map(|a| format!("{:.3} deg", a.to_degrees()))
                    .unwrap_or_else(|| "90 deg".into());
                Kind::Angle {
                    l1: c[0],
                    l2: c[1],
                    value: v,
                }
            }
            _ => return None,
        })
    }

    /// Adds a constraint and solves. One without a value that cannot hold is not added, and the
    /// drawing stays as it was.
    pub fn add_constraint(&mut self, k: Kind, ev: &Evaluated) -> Id {
        let was = self.sketch.clone();
        let sound = solve::solve(&mut was.clone(), &eval_fn(ev)).ok();
        let (valued, name) = (k.is_dimension(), k.label());
        let smooth = matches!(k, Kind::Curvature(..));
        let id = self.sketch.constrain(k);
        self.solve(ev);
        if !valued && sound && self.report.as_ref().is_some_and(|r| !r.ok()) {
            self.sketch = was;
            self.solve(ev);
            self.message = Some(if smooth {
                "Curvature cannot be had here: a spline needs enough points between its ends to bend with, four where both ends are to have it, and they must not be held".into()
            } else {
                format!("{name} cannot hold together with the other constraints, so it was not added")
            });
            return id;
        }
        if let Some(r) = &self.report
            && r.status == SolveStatus::Conflicting
        {
            self.message = Some(
                "that constraint conflicts with the existing ones; undo it with Delete".into(),
            );
        }
        id
    }

    pub fn toggle_construction(&mut self) -> bool {
        let (_, c, _) = self.sel_split();
        for id in &c {
            if let Some(cv) = self.sketch.curves.iter_mut().find(|x| x.id == *id) {
                cv.construction = !cv.construction;
            }
        }
        !c.is_empty()
    }

    pub fn toggle_fix(&mut self, ev: &Evaluated) -> bool {
        let (p, _, _) = self.sel_split();
        for id in &p {
            if let Some(pt) = self.sketch.point_mut(*id) {
                pt.fixed = !pt.fixed;
            }
        }
        self.solve(ev);
        !p.is_empty()
    }

    /// Whether the points selected are fit points of splines that could get a tangent handle
    /// (true), or all have theirs (false).
    pub fn handle_option(&self) -> Option<bool> {
        let at: Vec<_> = self.sel.iter().flat_map(|p| self.sketch.splines_at(*p)).collect();
        (!at.is_empty()).then(|| at.iter().any(|(_, tip)| tip.is_none()))
    }

    /// Gives the splines through the points selected handles there, or takes them away.
    pub fn toggle_handles(&mut self, ev: &Evaluated) {
        let Some(add) = self.handle_option() else { return };
        for at in self.sel.clone() {
            for (c, tip) in self.sketch.splines_at(at) {
                if !add {
                    self.sketch.remove_handle(c, at);
                } else if tip.is_none()
                    && let Err(e) = self.sketch.add_handle(c, at)
                {
                    self.message = Some(e);
                }
            }
        }
        self.solve(ev);
    }

    pub fn delete_selection(&mut self, ev: &Evaluated) -> bool {
        if self.sel.is_empty() {
            return false;
        }
        let ids: Vec<Id> = self.sel.iter().copied().collect();
        self.sketch.delete(&ids);
        self.sel.clear();
        self.solve(ev);
        true
    }

    /// Draws the sketch over the viewport.
    /// The sketch grid: minor lines every grid step, major every five, axes through the origin.
    fn draw_grid(&self, painter: &egui::Painter, cam: &Camera, size: DVec2, origin: Pos2) {
        let corners = [DVec2::ZERO, DVec2::new(size.x, 0.0), size, DVec2::new(0.0, size.y)];
        let pts: Vec<[f64; 2]> = corners.iter().filter_map(|c| self.to_plane(cam, size, *c)).collect();
        if pts.len() < 4 {
            return;
        }
        let lim = 1e4;
        let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for p in &pts {
            x0 = x0.min(p[0]);
            x1 = x1.max(p[0]);
            y0 = y0.min(p[1]);
            y1 = y1.max(p[1]);
        }
        let (x0, x1, y0, y1) = (x0.max(-lim), x1.min(lim), y0.max(-lim), y1.min(lim));
        let mut g = self.grid_step(cam, size);
        while ((x1 - x0) / g).max((y1 - y0) / g) > 400.0 {
            g *= 5.0;
        }
        let minor = Color32::from_rgba_unmultiplied(170, 185, 210, 16);
        let major = Color32::from_rgba_unmultiplied(170, 185, 210, 38);
        let line = |a: [f64; 2], b: [f64; 2], col: Color32| {
            if let (Some(a), Some(b)) = (self.to_screen(cam, size, origin, a), self.to_screen(cam, size, origin, b)) {
                painter.line_segment([a, b], Stroke::new(1.0, col));
            }
        };
        let mut i = (x0 / g).floor() as i64;
        while (i as f64) * g <= x1 {
            let x = i as f64 * g;
            line([x, y0], [x, y1], if i % 5 == 0 { major } else { minor });
            i += 1;
        }
        let mut j = (y0 / g).floor() as i64;
        while (j as f64) * g <= y1 {
            let y = j as f64 * g;
            line([x0, y], [x1, y], if j % 5 == 0 { major } else { minor });
            j += 1;
        }
    }

    /// The snap marker (Fusion-style glyph per kind), its name and any alignment guides.
    fn draw_snap(&self, painter: &egui::Painter, cam: &Camera, size: DVec2, origin: Pos2, sn: &Snap) {
        let Some(q) = self.to_screen(cam, size, origin, sn.p) else { return };
        let guide = Color32::from_rgba_unmultiplied(110, 200, 255, 170);
        for (a, b) in &sn.guides {
            if let (Some(a), Some(b)) = (self.to_screen(cam, size, origin, *a), self.to_screen(cam, size, origin, *b)) {
                dashes(painter, a, b, Stroke::new(1.0, guide), 6.0, 6.0);
            }
        }
        let col = Color32::from_rgb(255, 196, 64);
        let st = Stroke::new(1.6, col);
        let r = 6.0;
        match sn.kind {
            SnapKind::ModelCorner => {
                painter.rect_filled(egui::Rect::from_center_size(q, egui::vec2(2.0 * r, 2.0 * r)), 0.0, Color32::from_rgba_unmultiplied(255, 196, 64, 60));
                painter.rect_stroke(egui::Rect::from_center_size(q, egui::vec2(2.0 * r, 2.0 * r)), 0.0, st, egui::StrokeKind::Middle);
            }
            SnapKind::ModelMidpoint => {
                let pts = vec![q + egui::vec2(0.0, -r), q + egui::vec2(r * 0.9, r * 0.6), q + egui::vec2(-r * 0.9, r * 0.6)];
                painter.add(egui::Shape::convex_polygon(pts, Color32::from_rgba_unmultiplied(255, 196, 64, 60), st));
            }
            SnapKind::ModelEdge => {
                painter.circle_stroke(q, r * 0.7, st);
                painter.line_segment([q + egui::vec2(-r, 0.0), q + egui::vec2(r, 0.0)], st);
            }
            SnapKind::Point(_) => {
                painter.rect_stroke(egui::Rect::from_center_size(q, egui::vec2(2.0 * r, 2.0 * r)), 0.0, st, egui::StrokeKind::Middle);
            }
            SnapKind::Center(_) => {
                painter.circle_stroke(q, r, st);
                painter.circle_filled(q, 1.8, col);
            }
            SnapKind::Midpoint(_) => {
                let pts = vec![q + egui::vec2(0.0, -r), q + egui::vec2(r * 0.9, r * 0.6), q + egui::vec2(-r * 0.9, r * 0.6), q + egui::vec2(0.0, -r)];
                painter.line(pts, st);
            }
            SnapKind::Quadrant { .. } => {
                let pts = vec![q + egui::vec2(0.0, -r), q + egui::vec2(r, 0.0), q + egui::vec2(0.0, r), q + egui::vec2(-r, 0.0), q + egui::vec2(0.0, -r)];
                painter.line(pts, st);
            }
            SnapKind::Intersection(..) => {
                painter.line_segment([q + egui::vec2(-r, -r), q + egui::vec2(r, r)], st);
                painter.line_segment([q + egui::vec2(-r, r), q + egui::vec2(r, -r)], st);
            }
            SnapKind::OnCurve(_) => {
                painter.circle_stroke(q, r * 0.7, st);
                painter.line_segment([q + egui::vec2(-r, r), q + egui::vec2(r, -r)], st);
            }
            SnapKind::Origin => {
                painter.circle_stroke(q, r, st);
                painter.line_segment([q + egui::vec2(-r - 3.0, 0.0), q + egui::vec2(r + 3.0, 0.0)], st);
                painter.line_segment([q + egui::vec2(0.0, -r - 3.0), q + egui::vec2(0.0, r + 3.0)], st);
            }
            SnapKind::Angle(_) | SnapKind::Aligned => {
                painter.circle_filled(q, 3.0, guide);
            }
            SnapKind::Grid => {
                let gs = Stroke::new(1.2, Color32::from_rgba_unmultiplied(200, 210, 230, 200));
                painter.line_segment([q + egui::vec2(-4.0, 0.0), q + egui::vec2(4.0, 0.0)], gs);
                painter.line_segment([q + egui::vec2(0.0, -4.0), q + egui::vec2(0.0, 4.0)], gs);
            }
            SnapKind::Free => {}
        }
        let label = match sn.kind {
            SnapKind::Angle(d) => format!("{d:.0}°"),
            k => k.label().to_string(),
        };
        if !label.is_empty() && !matches!(sn.kind, SnapKind::Grid) {
            let font = egui::FontId::proportional(11.0);
            let galley = painter.layout_no_wrap(label, font, Color32::from_rgb(20, 22, 26));
            let at = q + egui::vec2(10.0, -22.0);
            let bg = egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(4.0, 1.5));
            painter.rect_filled(bg, 3.0, Color32::from_rgba_unmultiplied(255, 205, 90, 230));
            painter.galley(at, galley, Color32::BLACK);
        }
    }

    /// Where a constraint is drawn: a dimension's extension and dimension lines, arrows, arc
    /// and label, or a badge beside its geometry. Shared by drawing and picking.
    pub fn dim_layout(&self, c: &construct_sketch::Constraint, cam: &Camera, size: DVec2, origin: Pos2) -> Option<DimLayout> {
        let s = &self.sketch;
        let scr = |p: [f64; 2]| self.to_screen(cam, size, origin, p);
        let line = |id: Id| match s.curve(id)?.geom {
            Geom::Line { a, b } => Some((s.pos(a)?, s.pos(b)?)),
            _ => None,
        };
        // the sketch's middle on screen, to put dimensions on the outside
        let centre = {
            let n = s.points.len().max(1) as f64;
            let (x, y) = s.points.iter().fold((0.0, 0.0), |a, p| (a.0 + p.x, a.1 + p.y));
            scr([x / n, y / n]).unwrap_or(origin)
        };
        let mut lay = DimLayout::default();
        let linear = |lay: &mut DimLayout, a: Pos2, b: Pos2| {
            let d = b - a;
            if d.length() < 2.0 {
                lay.label = a + egui::vec2(0.0, -14.0);
                return;
            }
            let u = d.normalized();
            let mut n = egui::vec2(-u.y, u.x);
            let mid = a + d / 2.0;
            if (mid + n * 10.0 - centre).length() < (mid - centre).length() {
                n = -n;
            }
            let off = 24.0;
            let (a2, b2) = (a + n * off, b + n * off);
            lay.lines.push([a + n * 4.0, a + n * (off + 5.0)]);
            lay.lines.push([b + n * 4.0, b + n * (off + 5.0)]);
            lay.lines.push([a2, b2]);
            lay.arrows.push((a2, -u));
            lay.arrows.push((b2, u));
            lay.label = a2 + (b2 - a2) / 2.0;
        };
        match c.kind {
            Kind::Length { l, .. } => {
                let (a, b) = line(l)?;
                linear(&mut lay, scr(a)?, scr(b)?);
            }
            Kind::Distance { a, b, .. } => linear(&mut lay, scr(s.pos(a)?)?, scr(s.pos(b)?)?),
            Kind::PointLineDistance { p, l, .. } => {
                let q = s.pos(p)?;
                let (a, b) = line(l)?;
                let d = [b[0] - a[0], b[1] - a[1]];
                let t = ((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-18);
                let foot = [a[0] + d[0] * t, a[1] + d[1] * t];
                linear(&mut lay, scr(foot)?, scr(q)?);
            }
            Kind::HorizontalDistance { a, b, .. } | Kind::VerticalDistance { a, b, .. } => {
                let (pa, pb) = (s.pos(a)?, s.pos(b)?);
                let horiz = matches!(c.kind, Kind::HorizontalDistance { .. });
                let ppm = self.px_per_mm(cam, size, pa);
                let off = 24.0 / ppm;
                let (qa, qb) = if horiz {
                    let y = pa[1].max(pb[1]) + off;
                    ([pa[0], y], [pb[0], y])
                } else {
                    let x = pa[0].max(pb[0]) + off;
                    ([x, pa[1]], [x, pb[1]])
                };
                let (sa, sb, ea, eb) = (scr(pa)?, scr(pb)?, scr(qa)?, scr(qb)?);
                lay.lines.push([sa, ea]);
                lay.lines.push([sb, eb]);
                lay.lines.push([ea, eb]);
                let u = if (eb - ea).length() > 1e-3 { (eb - ea).normalized() } else { egui::vec2(1.0, 0.0) };
                lay.arrows.push((ea, -u));
                lay.arrows.push((eb, u));
                lay.label = ea + (eb - ea) / 2.0;
            }
            // the minor radius of an ellipse, square to its major one
            Kind::Radius { c: cid, .. } | Kind::Diameter { c: cid, .. } if self.is_oval(cid) => {
                let (Geom::Ellipse { c, a, rb } | Geom::EllipseArc { c, a, rb, .. }) = s.curve(cid)?.geom else { return None };
                let (pc, pa) = (s.pos(c)?, s.pos(a)?);
                let k = rb / (pa[0] - pc[0]).hypot(pa[1] - pc[1]).max(1e-12);
                let (sc, rim) = (scr(pc)?, scr([pc[0] - (pa[1] - pc[1]) * k, pc[1] + (pa[0] - pc[0]) * k])?);
                let u = if (rim - sc).length() > 1e-3 { (rim - sc).normalized() } else { egui::vec2(0.7, -0.7) };
                lay.lines.push([sc, rim + u * 22.0]);
                lay.arrows.push((rim, u));
                lay.label = rim + u * 34.0;
            }
            Kind::Radius { c: cid, .. } | Kind::Diameter { c: cid, .. } => {
                let (ctr, r) = match s.curve(cid)?.geom {
                    Geom::Circle { c, r } => (s.pos(c)?, r),
                    Geom::Arc { c, a, .. } => {
                        let (pc, pa) = (s.pos(c)?, s.pos(a)?);
                        (pc, (pa[0] - pc[0]).hypot(pa[1] - pc[1]))
                    }
                    _ => return None,
                };
                let k = std::f64::consts::FRAC_1_SQRT_2;
                let rim = scr([ctr[0] + r * k, ctr[1] + r * k])?;
                let sc = scr(ctr)?;
                let u = if (rim - sc).length() > 1e-3 { (rim - sc).normalized() } else { egui::vec2(0.7, -0.7) };
                if matches!(c.kind, Kind::Diameter { .. }) {
                    let far = scr([ctr[0] - r * k, ctr[1] - r * k])?;
                    lay.lines.push([far, rim + u * 22.0]);
                    lay.arrows.push((far, -u));
                } else {
                    lay.lines.push([sc, rim + u * 22.0]);
                }
                lay.arrows.push((rim, u));
                lay.label = rim + u * 34.0;
            }
            Kind::Angle { l1, l2, .. } => {
                let (a1, b1) = line(l1)?;
                let (a2, b2) = line(l2)?;
                let d1 = [b1[0] - a1[0], b1[1] - a1[1]];
                let d2 = [b2[0] - a2[0], b2[1] - a2[1]];
                let den = d1[0] * d2[1] - d1[1] * d2[0];
                if den.abs() < 1e-12 {
                    lay.label = scr([(a1[0] + b2[0]) / 2.0, (a1[1] + b2[1]) / 2.0])?;
                } else {
                    let t = ((a2[0] - a1[0]) * d2[1] - (a2[1] - a1[1]) * d2[0]) / den;
                    let x = [a1[0] + d1[0] * t, a1[1] + d1[1] * t];
                    // each line's direction away from the crossing, toward its far end
                    let away = |a: [f64; 2], b: [f64; 2]| {
                        let (da, db) = ((a[0] - x[0]).hypot(a[1] - x[1]), (b[0] - x[0]).hypot(b[1] - x[1]));
                        let f = if da > db { a } else { b };
                        (f[1] - x[1]).atan2(f[0] - x[0])
                    };
                    let (t1, mut t2) = (away(a1, b1), away(a2, b2));
                    while t2 - t1 > std::f64::consts::PI {
                        t2 -= std::f64::consts::TAU;
                    }
                    while t1 - t2 > std::f64::consts::PI {
                        t2 += std::f64::consts::TAU;
                    }
                    let rr = 40.0 / self.px_per_mm(cam, size, x);
                    lay.arc = (0..=24)
                        .filter_map(|i| {
                            let t = t1 + (t2 - t1) * i as f64 / 24.0;
                            scr([x[0] + rr * t.cos(), x[1] + rr * t.sin()])
                        })
                        .collect();
                    let tm = (t1 + t2) / 2.0;
                    lay.label = scr([x[0] + rr * 1.45 * tm.cos(), x[1] + rr * 1.45 * tm.sin()])?;
                }
            }
            _ => {
                // a badge beside the geometry it ties
                let mut acc = [0.0, 0.0];
                let mut n = 0.0;
                for r in c.kind.refs() {
                    let q = if let Some(p) = s.pos(r) {
                        Some(p)
                    } else {
                        s.curve(r).map(|cv| {
                            let v = curve_poly(s, cv);
                            v[v.len() / 2]
                        })
                    };
                    if let Some(q) = q {
                        acc[0] += q[0];
                        acc[1] += q[1];
                        n += 1.0;
                    }
                }
                if n == 0.0 {
                    return None;
                }
                lay.label = scr([acc[0] / n, acc[1] / n])? + egui::vec2(10.0, 10.0);
            }
        }
        Some(lay)
    }

    pub fn draw(
        &self,
        painter: &egui::Painter,
        cam: &Camera,
        size: DVec2,
        origin: Pos2,
        hover: Option<DVec2>,
    ) {
        let determined = self
            .report
            .as_ref()
            .map(|r| r.determined_points.clone())
            .unwrap_or_default();
        let s = &self.sketch;
        let conflicting: BTreeSet<Id> = self
            .report
            .as_ref()
            .map(|r| r.conflicting.iter().copied().collect())
            .unwrap_or_default();
        // plane outline and axes
        let axis = |d: DVec3, col: Color32| {
            let a = cam.project(self.frame.origin - d * 1e4, size);
            let b = cam.project(self.frame.origin + d * 1e4, size);
            if let (Some(a), Some(b)) = (a, b) {
                painter.line_segment(
                    [
                        origin + egui::vec2(a.x as f32, a.y as f32),
                        origin + egui::vec2(b.x as f32, b.y as f32),
                    ],
                    Stroke::new(1.0, col),
                );
            }
        };
        axis(
            self.frame.x,
            Color32::from_rgba_unmultiplied(220, 80, 80, 90),
        );
        axis(
            self.frame.y,
            Color32::from_rgba_unmultiplied(80, 200, 80, 90),
        );
        if self.show_grid {
            self.draw_grid(painter, cam, size, origin);
        }
        for c in &s.curves {
            let pts: Vec<Pos2> = self
                .curve_poly(c)
                .iter()
                .filter_map(|p| self.to_screen(cam, size, origin, *p))
                .collect();
            let done = crate::sketcher::curve_points(&c.geom)
                .iter()
                .all(|p| determined.contains(p));
            let col = if self.sel.contains(&c.id) {
                Color32::from_rgb(255, 170, 40)
            } else if c.construction {
                Color32::from_rgb(220, 140, 60)
            } else if done {
                Color32::from_rgb(235, 235, 235)
            } else {
                Color32::from_rgb(90, 170, 255)
            };
            if c.construction {
                for w in pts.windows(2).step_by(2) {
                    painter.line_segment([w[0], w[1]], Stroke::new(1.0, col));
                }
            } else {
                painter.line(pts, Stroke::new(2.0, col));
            }
        }
        let mut tips = BTreeSet::new();
        for c in &s.curves {
            let Geom::Spline { handles, .. } = &c.geom else { continue };
            for h in handles {
                let on = |p: Id| s.pos(p).and_then(|p| self.to_screen(cam, size, origin, p));
                if let (Some(a), Some(b)) = (on(h.at), on(h.tip)) {
                    painter.line_segment([a, b], Stroke::new(1.0, Color32::from_rgb(130, 200, 130)));
                    tips.insert(h.tip);
                }
            }
        }
        let hidden = self.hidden_points();
        for p in s.points.iter().filter(|p| !hidden.contains(&p.id)) {
            if let Some(q) = self.to_screen(cam, size, origin, [p.x, p.y]) {
                let col = if self.sel.contains(&p.id) {
                    Color32::from_rgb(255, 170, 40)
                } else if p.fixed {
                    Color32::from_rgb(255, 90, 90)
                } else if determined.contains(&p.id) {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(90, 170, 255)
                };
                if tips.contains(&p.id) {
                    painter.rect_filled(egui::Rect::from_center_size(q, egui::vec2(7.0, 7.0)), 0.0, col);
                } else {
                    painter.circle_filled(q, 3.0, col);
                }
            }
        }
        // constraints: dimensions drawn as on a drawing, the rest as small badges
        for c in &s.constraints {
            let Some(lay) = self.dim_layout(c, cam, size, origin) else { continue };
            let selected = self.sel.contains(&c.id);
            let bad = conflicting.contains(&c.id);
            let dim = c.kind.is_dimension();
            let col = if bad {
                Color32::from_rgb(255, 90, 80)
            } else if selected {
                Color32::from_rgb(255, 176, 60)
            } else if dim {
                Color32::from_rgb(240, 222, 130)
            } else {
                Color32::from_rgb(170, 176, 190)
            };
            let st = Stroke::new(1.0, col);
            for l in &lay.lines {
                painter.line_segment(*l, st);
            }
            if lay.arc.len() > 1 {
                painter.line(lay.arc.clone(), st);
            }
            for (tip, dir) in &lay.arrows {
                let d = if dir.length() > 1e-3 { dir.normalized() } else { egui::vec2(1.0, 0.0) };
                let n = egui::vec2(-d.y, d.x);
                painter.add(egui::Shape::convex_polygon(vec![*tip, *tip - d * 8.0 + n * 3.0, *tip - d * 8.0 - n * 3.0], col, Stroke::NONE));
            }
            let text = if dim { dim_text(s, &c.kind) } else { glyph(&c.kind).to_string() };
            let font = egui::FontId::proportional(if dim { 12.5 } else { 10.0 });
            let galley = painter.layout_no_wrap(text, font, if dim { Color32::from_rgb(20, 22, 28) } else { col });
            let r = egui::Rect::from_center_size(lay.label, galley.size()).expand2(if dim { egui::vec2(5.0, 2.0) } else { egui::vec2(3.0, 1.0) });
            if dim {
                painter.rect_filled(r, 3.0, if bad { Color32::from_rgb(255, 120, 110) } else if selected { Color32::from_rgb(255, 190, 90) } else { Color32::from_rgb(240, 222, 130) });
            } else {
                painter.rect_filled(r, 3.0, Color32::from_rgba_unmultiplied(30, 32, 38, 220));
                painter.rect_stroke(r, 3.0, Stroke::new(1.0, col), egui::StrokeKind::Inside);
            }
            painter.galley(r.min + egui::vec2(if dim { 5.0 } else { 3.0 }, if dim { 2.0 } else { 1.0 }), galley, Color32::BLACK);
        }
        if let Some(h) = hover
            && matches!(self.tool, Tool::Trim | Tool::Extend)
            && let Some((line, col)) = self.cut_preview(cam, size, h)
        {
            painter.line(line.iter().filter_map(|p| self.to_screen(cam, size, origin, *p)).collect(), Stroke::new(4.0, col));
        }
        // tool preview
        if let Some(h) = hover
            && let Some(sn) = self.snap_at(cam, size, h)
        {
            let p = sn.p;
            self.draw_snap(painter, cam, size, origin, &sn);
            let pv = Stroke::new(1.5, Color32::from_rgb(120, 190, 255));
            let scr = |p: [f64; 2]| self.to_screen(cam, size, origin, p);
            match self.tool {
                Tool::Line => {
                    if let Some(st) = self.chain.and_then(|c| s.pos(c))
                        && let (Some(a), Some(b)) = (scr(st), scr(p))
                    {
                        painter.line_segment([a, b], pv);
                    }
                }
                Tool::Rectangle if self.clicks.len() == 1 => {
                    let a = self.clicks[0];
                    let c = [
                        [a[0], a[1]],
                        [p[0], a[1]],
                        [p[0], p[1]],
                        [a[0], p[1]],
                        [a[0], a[1]],
                    ];
                    let pts: Vec<Pos2> = c.iter().filter_map(|q| scr(*q)).collect();
                    painter.line(pts, pv);
                }
                Tool::Circle if self.clicks.len() == 1 => {
                    let c = self.clicks[0];
                    let r = ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt();
                    let pts: Vec<Pos2> = (0..=64)
                        .filter_map(|i| {
                            let t = i as f64 / 64.0 * std::f64::consts::TAU;
                            scr([c[0] + r * t.cos(), c[1] + r * t.sin()])
                        })
                        .collect();
                    painter.line(pts, pv);
                }
                t @ (Tool::Spline | Tool::ControlSpline) if !self.clicks.is_empty() => {
                    let mut q = self.clicks.clone();
                    if dist2(*q.last().unwrap(), p) > 1e-9 {
                        q.push(p);
                    }
                    let made = if t == Tool::ControlSpline {
                        painter.line(q.iter().filter_map(|x| scr(*x)).collect(), Stroke::new(1.0, Color32::from_gray(120)));
                        construct_sketch::spline::cp_spline(&q, false, self.degree_for(q.len()))
                    } else {
                        construct_sketch::spline::fit_spline(&q, false)
                    };
                    let line: Vec<[f64; 2]> = match made {
                        Ok(n) => n.smooth(),
                        Err(_) => q.clone(),
                    };
                    painter.line(line.iter().filter_map(|x| scr(*x)).collect(), pv);
                    for c in &self.clicks {
                        if let Some(c) = scr(*c) {
                            painter.circle_filled(c, 3.5, Color32::from_rgb(120, 190, 255));
                        }
                    }
                    if let Some(b) = scr(p) {
                        painter.text(
                            b + egui::vec2(12.0, 12.0),
                            egui::Align2::LEFT_TOP,
                            "click the last point again or press Enter to finish; the first point closes it",
                            egui::FontId::proportional(11.0),
                            Color32::LIGHT_GRAY,
                        );
                    }
                }
                Tool::Conic if !self.clicks.is_empty() => {
                    let mut q = self.clicks.clone();
                    q.push(p);
                    if let [a, b, apex] = q[..] {
                        painter.line([a, apex, b].iter().filter_map(|x| scr(*x)).collect(), Stroke::new(1.0, Color32::from_gray(120)));
                        if let Ok(c) = construct_sketch::spline::conic(a, apex, b, self.conic_rho) {
                            painter.line(c.smooth().iter().filter_map(|x| scr(*x)).collect(), pv);
                        }
                    } else {
                        painter.line(q.iter().filter_map(|x| scr(*x)).collect(), pv);
                    }
                    if let Some(b) = scr(p) {
                        let what = if q.len() == 2 { "the other end" } else { "the corner its ends point to" };
                        painter.text(b + egui::vec2(12.0, 12.0), egui::Align2::LEFT_TOP, what, egui::FontId::proportional(11.0), Color32::LIGHT_GRAY);
                    }
                }
                Tool::EllipseArc if self.clicks.len() >= 3 => {
                    let k = &self.clicks;
                    let rb = minor_of(k[0], k[1], k[2]);
                    let e = construct_sketch::spline::ellipse(k[0], [k[1][0] - k[0][0], k[1][1] - k[0][1]], rb.max(1e-9));
                    painter.line(e.smooth().iter().filter_map(|x| scr(*x)).collect(), Stroke::new(1.0, Color32::from_gray(120)));
                    if let Some(start) = k.get(3) {
                        let mut s = Sketch2d::default();
                        if let Some(n) = s.add_ellipse_arc(k[0], k[1], rb, *start, p).ok().and_then(|id| s.nurbs(id)) {
                            painter.line(n.smooth().iter().filter_map(|x| scr(*x)).collect(), pv);
                        }
                    }
                    if let (Some(a), Some(b)) = (scr(k[0]), scr(p)) {
                        painter.line_segment([a, b], Stroke::new(1.0, Color32::from_rgb(120, 190, 255)));
                        let what = if k.len() == 3 { "where it starts" } else { "where it ends, counter-clockwise" };
                        painter.text(b + egui::vec2(12.0, 12.0), egui::Align2::LEFT_TOP, what, egui::FontId::proportional(11.0), Color32::LIGHT_GRAY);
                    }
                }
                Tool::Ellipse | Tool::EllipseArc if !self.clicks.is_empty() => {
                    let c = self.clicks[0];
                    let (a, rb) = if self.clicks.len() == 1 {
                        let l = dist2(c, p).sqrt();
                        (p, l * 0.5)
                    } else {
                        let a = self.clicks[1];
                        let (ux, uy) = (a[0] - c[0], a[1] - c[1]);
                        let l = ux.hypot(uy).max(1e-9);
                        (a, ((p[0] - c[0]) * -uy + (p[1] - c[1]) * ux).abs() / l)
                    };
                    if dist2(a, c) > 1e-12 && rb > 1e-9 {
                        let e = construct_sketch::spline::ellipse(c, [a[0] - c[0], a[1] - c[1]], rb);
                        painter.line(e.smooth().iter().filter_map(|x| scr(*x)).collect(), pv);
                    }
                    if let (Some(s0), Some(s1)) = (scr(c), scr(a)) {
                        painter.line_segment([s0, s1], Stroke::new(1.0, Color32::from_rgb(120, 190, 255)));
                    }
                }
                t if t.clicks() > 0 && !self.clicks.is_empty() => {
                    let mut pts: Vec<Pos2> = self.clicks.iter().filter_map(|q| scr(*q)).collect();
                    if let Some(b) = scr(p) {
                        pts.push(b);
                    }
                    let shape = self.shape_with(p);
                    // the clicks go back behind the shape they give
                    painter.line(pts, if shape.is_empty() { pv } else { Stroke::new(1.0, Color32::from_gray(120)) });
                    for c in shape {
                        painter.line(c.iter().filter_map(|q| scr(*q)).collect(), pv);
                    }
                }
                Tool::Arc if !self.clicks.is_empty() => {
                    let c = self.clicks[0];
                    if let (Some(a), Some(b)) = (
                        scr(c),
                        scr(if self.clicks.len() > 1 {
                            self.clicks[1]
                        } else {
                            p
                        }),
                    ) {
                        painter.line_segment([a, b], pv);
                    }
                    for c in self.shape_with(p) {
                        painter.line(c.iter().filter_map(|q| scr(*q)).collect(), pv);
                    }
                }
                _ => {}
            }
        }
    }
}

pub fn curve_points(g: &Geom) -> Vec<Id> {
    construct_sketch::curve_points(g)
}

fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

pub fn glyph(k: &Kind) -> &'static str {
    match k {
        Kind::Coincident(..) => "C",
        Kind::PointOnCurve(..) => "On",
        Kind::Horizontal(_) | Kind::HorizontalPoints(..) => "H",
        Kind::Vertical(_) | Kind::VerticalPoints(..) => "V",
        Kind::Parallel(..) => "//",
        Kind::Perpendicular(..) => "Perp",
        Kind::Tangent(..) => "T",
        Kind::Curvature(..) => "G2",
        Kind::Equal(..) => "=",
        Kind::Concentric(..) => "Conc",
        Kind::Midpoint(..) => "M",
        Kind::Symmetric(..) => "S",
        _ => "",
    }
}

/// Picks a constraint label under the cursor (for selecting/editing dimensions).
pub fn pick_constraint(se: &SketchEdit, cam: &Camera, size: DVec2, px: DVec2) -> Option<Id> {
    let at = Pos2::new(px.x as f32, px.y as f32);
    se.sketch
        .constraints
        .iter()
        .filter_map(|c| se.dim_layout(c, cam, size, Pos2::ZERO).map(|l| (c.id, l.label)))
        .map(|(id, l)| (id, (l - at).length()))
        .filter(|(_, d)| *d < 14.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

/// A dimension's text: its expression, with the value when the expression is not a number.
fn dim_text(s: &Sketch2d, k: &Kind) -> String {
    let expr = k.value_text().unwrap_or("").trim().to_string();
    let plain = expr.trim_end_matches("mm").trim_end_matches("deg").trim_end_matches('°').trim().parse::<f64>().is_ok();
    let prefix = match k {
        Kind::Radius { .. } => "R ",
        Kind::Diameter { .. } => "Ø ",
        _ => "",
    };
    if plain {
        return format!("{prefix}{expr}");
    }
    match s.measure(k) {
        Some(v) if k.is_angle() => format!("{prefix}{expr} = {:.2}°", v.to_degrees()),
        Some(v) => format!("{prefix}{expr} = {}", fmt_len(v)),
        None => format!("{prefix}{expr}"),
    }
}

/// How a constraint is drawn on screen.
#[derive(Debug, Clone, Default)]
pub struct DimLayout {
    pub label: Pos2,
    pub lines: Vec<[Pos2; 2]>,
    pub arrows: Vec<(Pos2, egui::Vec2)>,
    pub arc: Vec<Pos2>,
}

#[cfg(test)]
mod dash_tests {
    use super::*;

    /// The dashes of a line in a window of 800 by 600.
    fn drawn(a: Pos2, b: Pos2) -> Vec<[Pos2; 2]> {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| dashes(&ui.ctx().layer_painter(egui::LayerId::background()), a, b, Stroke::new(1.0, Color32::WHITE), 6.0, 6.0));
        out.textures_delta.clear();
        std::mem::take(&mut out.shapes).into_iter().filter_map(|s| if let egui::Shape::LineSegment { points, .. } = s.shape { Some(points) } else { None }).collect()
    }

    #[test]
    fn only_what_is_in_sight_is_drawn() {
        // all of it in sight: six on, six off, to the end
        let near = drawn(Pos2::new(100.0, 100.0), Pos2::new(130.0, 100.0));
        assert_eq!(near.iter().map(|d| (d[0].x, d[1].x)).collect::<Vec<_>>(), [(100.0, 106.0), (112.0, 118.0), (124.0, 130.0)]);
        // to places far outside, any way round, and right through
        // (so far out that no number tells one pixel from the next, few is all that is asked for)
        for (far, least) in [(1e5, 20), (1e9, 20), (1e30f32, 0)] {
            for (a, b) in [((400.0, 300.0), (far, 300.0)), ((far, far), (400.0, 300.0)), ((-far, 300.0), (far, 300.0)), ((400.0, -far), (400.0, far))] {
                let n = drawn(a.into(), b.into()).len();
                assert!((least..200).contains(&n), "{a:?} to {b:?}: {n}");
            }
            assert!(drawn(Pos2::new(far, 0.0), Pos2::new(far, 600.0)).is_empty());
        }
        for odd in [f32::NAN, f32::INFINITY] {
            assert!(drawn(Pos2::new(1.0, 1.0), Pos2::new(odd, 1.0)).is_empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;

    /// A camera looking straight down at the XY plane, 1 px = 0.1 mm around the origin.
    fn top_cam() -> (Camera, DVec2) {
        let mut c = Camera::default();
        c.ortho = true;
        c.look_along(DVec3::Z);
        c.target = DVec3::ZERO;
        let size = DVec2::new(1000.0, 1000.0);
        // half-height in world units = distance * tan(fov/2); make it 50 mm
        c.distance = 50.0 / (c.fov_y / 2.0).tan();
        (c, size)
    }

    fn px(c: &Camera, size: DVec2, x: f64, y: f64) -> DVec2 {
        c.project(DVec3::new(x, y, 0.0), size).unwrap()
    }

    #[test]
    fn a_constraint_that_cannot_hold_is_not_added() {
        let ev = Evaluated::default();
        let mut se = SketchEdit::new(FeatureId(1), Sketch2d::default(), Frame3::WORLD, true, true);
        let (l, a, b) = se.sketch.add_line_xy([0.0, 0.0], [10.0, 4.0]);
        for p in [a, b] {
            se.sketch.point_mut(p).unwrap().fixed = true;
        }
        let was = se.sketch.clone();
        se.add_constraint(Kind::Horizontal(l), &ev);
        assert!(se.sketch == was && se.message.as_ref().unwrap().contains("was not added"));
        // a spline joined to a line can have its tangent and its curvature
        let (w, p) = se.sketch.add_spline(&[[10.0, 4.0], [20.0, 12.0], [30.0, 4.0], [40.0, 9.0]], false);
        se.sketch.constrain(Kind::Coincident(p[0], b));
        se.sel = [l, w].into_iter().collect();
        let names: Vec<&str> = se.constraint_options().iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["Tangent", "Curvature"]);
        se.add_constraint(Kind::Curvature(l, w), &ev);
        assert!(se.sketch.constraints.iter().any(|c| matches!(c.kind, Kind::Curvature(..))), "{:?}", se.message);
        assert!(se.sketch.nurbs(w).unwrap().end_curvature(false).abs() < 1e-8);
    }

    /// A conic whose corner was dragged into the line of its ends is refused by Finish.
    #[test]
    fn an_edit_that_leaves_an_unsound_sketch_is_taken_back() {
        let mut sk = Sketch2d::default();
        let [a, b, apex] = [[0.0, 0.0], [10.0, 0.0], [5.0, 5.0]].map(|p| sk.add_point(p[0], p[1]));
        let id = sk.alloc();
        sk.curves.push(SCurve { id, geom: Geom::Conic { a, b, apex, rho: 0.5 }, construction: false });
        let mut se = SketchEdit::new(FeatureId(1), sk.clone(), Frame3::WORLD, true, false);
        let to = |se: &mut SketchEdit, y: f64| se.sketch.points.iter_mut().find(|p| p.id == apex).unwrap().y = y;
        to(&mut se, 0.0);
        se.settle();
        assert!(se.sketch == sk && !se.can_undo(), "{:?}", se.message);
        assert!(se.message.as_ref().unwrap().contains("in a line"));
        to(&mut se, 3.0);
        se.settle();
        assert!(se.sketch != sk && se.can_undo());
    }

    #[test]
    fn edits_undo_one_at_a_time_and_redo() {
        let (cam, size) = top_cam();
        let ev = Evaluated::default();
        let mut se = SketchEdit::new(FeatureId(1), Sketch2d::default(), Frame3::WORLD, true, true);
        se.opts = SnapOpts { grid: false, align: false, ..Default::default() };
        se.tool = Tool::Line;
        assert!(!se.can_undo() && !se.step(false, &ev));
        let mut seen = vec![se.sketch.clone()];
        for (x, y) in [(5.0, 5.0), (20.0, 9.0), (10.0, 15.0)] {
            se.click(&cam, size, px(&cam, size, x, y), false, &ev);
            // every frame, changed or not
            se.settle();
            se.settle();
            seen.push(se.sketch.clone());
        }
        // back to nothing and forward again, the same places each time
        for n in (0..3).rev() {
            assert!(se.step(false, &ev));
            se.settle();
            assert_eq!(se.sketch, seen[n]);
        }
        assert!(!se.can_undo() && !se.changed());
        for s in &seen[1..] {
            assert!(se.step(true, &ev));
            assert_eq!(&se.sketch, s);
        }
        assert!(!se.can_redo());
        // the chain goes on from where it was: a further click draws one more line
        assert!(se.step(false, &ev));
        se.click(&cam, size, px(&cam, size, 30.0, 20.0), false, &ev);
        se.settle();
        assert_eq!(se.sketch.curves.len(), 2);
        assert!(!se.can_redo(), "a new edit leaves nothing to redo");
        // a half-drawn circle goes first, then the edit before it
        let drawn = se.sketch.clone();
        se.escape();
        se.tool = Tool::Circle3;
        se.click(&cam, size, px(&cam, size, 0.0, 0.0), false, &ev);
        se.settle();
        assert!(se.step(false, &ev) && se.clicks.is_empty());
        assert_eq!(se.sketch, drawn);
        assert!(se.step(false, &ev));
        assert_eq!(se.sketch.curves.len(), 1);
        // a drag is one step however many places it goes through
        se.tool = Tool::Select;
        let held = se.sketch.clone();
        se.begin_drag(&cam, size, px(&cam, size, 5.0, 5.0));
        for x in 1..6 {
            se.drag_to(&cam, size, px(&cam, size, 5.0 - x as f64, 5.0), &ev);
            se.settle();
        }
        se.drag = None;
        se.settle();
        assert!(se.sketch != held && se.step(false, &ev));
        assert_eq!(se.sketch, held);
    }

    #[test]
    fn line_tool_closes_a_triangle_with_shared_points() {
        let (cam, size) = top_cam();
        let ev = Evaluated::default();
        let mut se = SketchEdit::new(FeatureId(1), Sketch2d::default(), Frame3::WORLD, true, true);
        se.opts = SnapOpts { grid: false, align: false, ..Default::default() };
        se.tool = Tool::Line;
        for (x, y) in [(0.0, 0.0), (20.0, 0.3), (10.0, 15.0), (0.0, 0.0)] {
            se.click(&cam, size, px(&cam, size, x, y), false, &ev);
        }
        assert_eq!(se.sketch.curves.len(), 3);
        assert_eq!(
            se.sketch.points.len(),
            3,
            "the last click snapped onto the first point"
        );
        assert!(se.chain.is_none(), "closing the loop ends the chain");
        // the nearly-horizontal first line was made horizontal
        assert!(
            se.sketch
                .constraints
                .iter()
                .any(|c| matches!(c.kind, Kind::Horizontal(_)))
        );
        let (regions, issues) = se.sketch.regions();
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(regions.len(), 1);
        assert!(
            (regions[0].area - 150.0).abs() < 1e-6,
            "{}",
            regions[0].area
        );
    }

    #[test]
    fn rectangle_circle_dimension_and_drag() {
        let (cam, size) = top_cam();
        let ev = Evaluated {
            default_length: 1.0,
            ..Default::default()
        };
        let mut se = SketchEdit::new(FeatureId(1), Sketch2d::default(), Frame3::WORLD, true, true);
        // free placement: this test is about dimensions and dragging
        se.opts = SnapOpts { objects: false, grid: false, angle: false, align: false, ..Default::default() };
        se.tool = Tool::Rectangle;
        se.click(&cam, size, px(&cam, size, -20.0, -10.0), false, &ev);
        se.click(&cam, size, px(&cam, size, 20.0, 10.0), false, &ev);
        se.tool = Tool::Circle;
        se.click(&cam, size, px(&cam, size, 0.0, 0.0), false, &ev);
        se.click(&cam, size, px(&cam, size, 5.0, 0.0), false, &ev);
        let (regions, _) = se.sketch.regions();
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].holes.len(), 1);
        // select the bottom edge and dimension it to 50
        se.tool = Tool::Select;
        se.click(&cam, size, px(&cam, size, 0.0, -10.0), false, &ev);
        assert_eq!(se.sel.len(), 1);
        let k = se.dimension_option().expect("a line gives a length");
        assert!(matches!(k, Kind::Length { .. }));
        assert_eq!(k.value_text(), Some("40 mm"));
        let id = se.add_constraint(k, &ev);
        if let Some(c) = se.sketch.constraints.iter_mut().find(|c| c.id == id) {
            *c.kind.value_text_mut().unwrap() = "50".into();
        }
        se.solve(&ev);
        assert!(se.report.as_ref().unwrap().ok());
        let (regions, _) = se.sketch.regions();
        let outer = regions[0].outer.polygon();
        let w = outer.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max)
            - outer.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
        assert!((w - 50.0).abs() < 1e-6, "{w}");
        // drag the circle's centre: it follows the cursor (it is unconstrained)
        se.sel.clear();
        se.begin_drag(&cam, size, px(&cam, size, 0.0, 0.0));
        assert!(se.drag.is_some());
        se.drag_to(&cam, size, px(&cam, size, 3.0, 2.0), &ev);
        let c = se
            .sketch
            .curves
            .iter()
            .find_map(|c| {
                if let Geom::Circle { c, .. } = c.geom {
                    Some(c)
                } else {
                    None
                }
            })
            .unwrap();
        let p = se.sketch.pos(c).unwrap();
        assert!(
            (p[0] - 3.0).abs() < 0.05 && (p[1] - 2.0).abs() < 0.05,
            "{p:?}"
        );
    }

    #[test]
    fn snapped_clicks_become_constraints() {
        let (cam, size) = top_cam();
        let ev = Evaluated::default();
        let mut se = SketchEdit::new(FeatureId(1), Sketch2d::default(), Frame3::WORLD, true, true);
        se.tool = Tool::Line;
        // 10 px per mm: the grid is 2 mm. Start a line near the origin, end it off-grid.
        se.click(&cam, size, px(&cam, size, 0.3, -0.2), false, &ev);
        se.click(&cam, size, px(&cam, size, 20.7, 0.4), false, &ev);
        se.escape();
        let pts: Vec<[f64; 2]> = se.sketch.points.iter().map(|p| [p.x, p.y]).collect();
        assert!(pts.contains(&[0.0, 0.0]), "{pts:?}");
        assert!(pts.contains(&[20.0, 0.0]), "{pts:?}");
        let origin = se.sketch.points.iter().find(|p| p.x == 0.0 && p.y == 0.0).unwrap();
        assert!(origin.fixed, "an origin snap uses the fixed origin point");
        assert!(se.sketch.constraints.iter().any(|c| matches!(c.kind, Kind::Horizontal(_))));
        // a second line from the first one's midpoint, straight up (angle snap 90°)
        let l1 = se.sketch.curves[0].id;
        se.click(&cam, size, px(&cam, size, 10.3, 0.2), false, &ev);
        se.click(&cam, size, px(&cam, size, 10.4, 12.1), false, &ev);
        se.escape();
        assert!(se.sketch.constraints.iter().any(|c| matches!(c.kind, Kind::Midpoint(_, l) if l == l1)), "{:?}", se.sketch.constraints);
        assert!(se.sketch.constraints.iter().any(|c| matches!(c.kind, Kind::Vertical(_))));
        // the midpoint follows when the first line grows
        let end = se.sketch.points.iter().find(|p| p.x == 20.0).unwrap().id;
        se.begin_drag(&cam, size, px(&cam, size, 20.0, 0.0));
        se.tool = Tool::Select;
        se.drag = Some(end);
        se.drag_to(&cam, size, px(&cam, size, 30.0, 0.0), &ev);
        let foot = se.sketch.curves[1].geom.clone();
        let Geom::Line { a, .. } = foot else { panic!() };
        let p = se.sketch.pos(a).unwrap();
        assert!((p[0] - 15.0).abs() < 1e-6 && p[1].abs() < 1e-6, "{p:?}");
        // a circle centred on a line end, and a line ending on its quadrant
        se.tool = Tool::Circle;
        se.click(&cam, size, px(&cam, size, 30.2, 0.1), false, &ev);
        se.click(&cam, size, px(&cam, size, 35.0, 0.0), false, &ev);
        let circle = se.sketch.curves.last().unwrap().id;
        assert!(matches!(se.sketch.curve(circle).unwrap().geom, Geom::Circle { c, .. } if c == end));
        se.tool = Tool::Line;
        se.click(&cam, size, px(&cam, size, 40.0, 20.0), false, &ev);
        se.click(&cam, size, px(&cam, size, 30.2, 5.1), false, &ev);
        assert!(se.sketch.constraints.iter().any(|c| matches!(c.kind, Kind::PointOnCurve(_, k) if k == circle)), "quadrant: on the circle");
        assert!(se.report.as_ref().is_some_and(|r| r.ok()));
    }

    #[test]
    fn constraint_options_follow_the_selection() {
        let mut se = SketchEdit::new(FeatureId(1), Sketch2d::default(), Frame3::WORLD, true, true);
        let (l1, a, _) = se.sketch.add_line_xy([0.0, 0.0], [10.0, 1.0]);
        let (l2, ..) = se.sketch.add_line_xy([0.0, 5.0], [10.0, 7.0]);
        se.sel = [l1, l2].into_iter().collect();
        let names: Vec<&str> = se.constraint_options().iter().map(|(n, _)| *n).collect();
        assert_eq!(names, vec!["Parallel", "Perpendicular", "Equal"]);
        se.sel = [a, l2].into_iter().collect();
        let names: Vec<&str> = se.constraint_options().iter().map(|(n, _)| *n).collect();
        assert!(names.contains(&"On curve") && names.contains(&"Midpoint"));
    }
}

/// Triangles covering sketch regions (holes left open), for shading closed profiles.
pub fn region_triangles(regions: &[construct_sketch::profile::Region]) -> Vec<[[f64; 2]; 3]> {
    use spade::{ConstrainedDelaunayTriangulation, Point2, Triangulation};
    let inside = |p: [f64; 2], poly: &[[f64; 2]]| {
        let mut c = false;
        let n = poly.len();
        for i in 0..n {
            let (a, b) = (poly[i], poly[(i + n - 1) % n]);
            if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
                c = !c;
            }
        }
        c
    };
    let mut out = vec![];
    for r in regions {
        let outer = r.outer.polygon();
        let holes: Vec<Vec<[f64; 2]>> = r.holes.iter().map(|h| h.polygon()).collect();
        let mut cdt: ConstrainedDelaunayTriangulation<Point2<f64>> = ConstrainedDelaunayTriangulation::new();
        for lp in std::iter::once(&outer).chain(holes.iter()) {
            let hs: Vec<_> = lp.iter().filter_map(|p| cdt.insert(Point2::new(p[0], p[1])).ok()).collect();
            for i in 0..hs.len() {
                let (a, b) = (hs[i], hs[(i + 1) % hs.len()]);
                if a != b && cdt.can_add_constraint(a, b) {
                    cdt.add_constraint(a, b);
                }
            }
        }
        for f in cdt.inner_faces() {
            let v = f.vertices().map(|v| {
                let p = v.position();
                [p.x, p.y]
            });
            let c = [(v[0][0] + v[1][0] + v[2][0]) / 3.0, (v[0][1] + v[1][1] + v[2][1]) / 3.0];
            if inside(c, &outer) && !holes.iter().any(|h| inside(c, h)) {
                out.push(v);
            }
        }
    }
    out
}

#[cfg(test)]
mod region_tests {
    use construct_sketch::Sketch2d;

    #[test]
    fn shading_covers_a_profile_minus_its_hole() {
        let mut s = Sketch2d::default();
        s.add_rectangle([0.0, 0.0], [20.0, 10.0]);
        s.add_circle([10.0, 5.0], 3.0);
        let (regions, _) = s.regions();
        let outer: Vec<_> = regions.iter().filter(|r| !r.holes.is_empty()).cloned().collect();
        let tris = super::region_triangles(&outer);
        let area: f64 = tris
            .iter()
            .map(|t| ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1])).abs() / 2.0)
            .sum();
        // the hole is a polygon inscribed in the circle, so a touch more area than exact
        let want = outer[0].area;
        assert!((area - want).abs() < 0.02 * want, "{area} vs {want}");
    }
}
