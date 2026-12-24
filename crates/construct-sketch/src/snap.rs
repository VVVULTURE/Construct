//! Snapping for interactive sketching: endpoints, centres, midpoints, quadrants,
//! intersections, points on curves, the sketch origin, alignment with existing points,
//! angle increments and a grid. Pure geometry in sketch coordinates, so it can be tested
//! without a viewport; the caller passes the local screen scale (pixels per millimetre).

use crate::meet;
use crate::spline::Nurbs2;
use crate::{Geom, Id, Kind, Sketch2d};
use std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SnapKind {
    /// An existing point (a line end, an arc end, a lone point).
    Point(Id),
    /// The centre point of a circle or arc.
    Center(Id),
    /// The middle of a line.
    Midpoint(Id),
    /// 0°/90°/180°/270° on a circle or arc; `horizontal` when level with the centre.
    Quadrant { curve: Id, center: Id, horizontal: bool },
    Intersection(Id, Id),
    OnCurve(Id),
    /// The sketch origin.
    Origin,
    /// A corner of the model lying in the sketch plane.
    ModelCorner,
    /// The middle of a straight model edge in the sketch plane.
    ModelMidpoint,
    /// On a model edge in the sketch plane.
    ModelEdge,
    /// A whole-number multiple of the angle step from the reference point (degrees).
    Angle(f64),
    /// Lined up with existing points (the guides say which).
    Aligned,
    Grid,
    Free,
}

impl SnapKind {
    pub fn label(&self) -> &'static str {
        match self {
            SnapKind::Point(_) => "Endpoint",
            SnapKind::Center(_) => "Center",
            SnapKind::Midpoint(_) => "Midpoint",
            SnapKind::Quadrant { .. } => "Quadrant",
            SnapKind::Intersection(..) => "Intersection",
            SnapKind::OnCurve(_) => "On curve",
            SnapKind::Origin => "Origin",
            SnapKind::ModelCorner => "Model corner",
            SnapKind::ModelMidpoint => "Edge midpoint",
            SnapKind::ModelEdge => "Model edge",
            SnapKind::Angle(_) => "Angle",
            SnapKind::Aligned => "Aligned",
            SnapKind::Grid => "Grid",
            SnapKind::Free => "",
        }
    }
    /// The existing point the snap lands on, if any.
    pub fn point(&self) -> Option<Id> {
        match self {
            SnapKind::Point(p) | SnapKind::Center(p) => Some(*p),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snap {
    pub p: [f64; 2],
    pub kind: SnapKind,
    /// Dashed guide lines to draw (from, to), in sketch coordinates.
    pub guides: Vec<([f64; 2], [f64; 2])>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapOpts {
    pub objects: bool,
    pub grid: bool,
    pub angle: bool,
    pub align: bool,
    pub grid_step: f64,
    pub angle_step_deg: f64,
    pub tol_px: f64,
}

impl Default for SnapOpts {
    fn default() -> Self {
        SnapOpts { objects: true, grid: true, angle: true, align: true, grid_step: 1.0, angle_step_deg: 15.0, tol_px: 9.0 }
    }
}

/// A "nice" grid step (1, 2 or 5 × 10ⁿ mm) whose cells are at least `min_px` wide.
pub fn grid_step(px_per_mm: f64, min_px: f64) -> f64 {
    if !(px_per_mm > 0.0) || !px_per_mm.is_finite() {
        return 1.0;
    }
    let raw = min_px / px_per_mm;
    let e = raw.log10().floor();
    let base = 10f64.powf(e);
    for m in [1.0, 2.0, 5.0, 10.0] {
        if base * m >= raw {
            return base * m;
        }
    }
    base * 10.0
}

enum Prim {
    Seg([f64; 2], [f64; 2]),
    /// centre, radius, optional counter-clockwise angle range (start, end > start)
    Circ([f64; 2], f64, Option<(f64, f64)>),
    Curve(Box<Nurbs2>),
}

impl Prim {
    /// As a curve; a part of a circle as the whole of it.
    fn curve(&self) -> Nurbs2 {
        match self {
            Prim::Seg(a, b) => meet::straight(*a, *b),
            Prim::Circ(c, r, _) => meet::circle(*c, *r),
            Prim::Curve(n) => (**n).clone(),
        }
    }
}

fn prim(s: &Sketch2d, g: &Geom) -> Option<Prim> {
    Some(match *g {
        Geom::Line { a, b } => Prim::Seg(s.pos(a)?, s.pos(b)?),
        Geom::Circle { c, r } => Prim::Circ(s.pos(c)?, r, None),
        Geom::Arc { c, a, b } => {
            let (pc, pa, pb) = (s.pos(c)?, s.pos(a)?, s.pos(b)?);
            let r = dist(pa, pc);
            let t0 = (pa[1] - pc[1]).atan2(pa[0] - pc[0]);
            let mut t1 = (pb[1] - pc[1]).atan2(pb[0] - pc[0]);
            while t1 <= t0 {
                t1 += TAU;
            }
            Prim::Circ(pc, r, Some((t0, t1)))
        }
        ref g => Prim::Curve(Box::new(g.nurbs_with(&|i| s.pos(i), None)?)),
    })
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn in_range(t: f64, range: Option<(f64, f64)>) -> bool {
    match range {
        None => true,
        Some((t0, t1)) => {
            let mut u = t;
            while u < t0 - 1e-9 {
                u += TAU;
            }
            while u > t0 + TAU {
                u -= TAU;
            }
            u <= t1 + 1e-9
        }
    }
}

fn nearest_on(p: &Prim, q: [f64; 2]) -> Option<[f64; 2]> {
    match *p {
        Prim::Seg(a, b) => {
            let d = [b[0] - a[0], b[1] - a[1]];
            let l2 = d[0] * d[0] + d[1] * d[1];
            if l2 < 1e-18 {
                return None;
            }
            let t = (((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0);
            Some([a[0] + d[0] * t, a[1] + d[1] * t])
        }
        Prim::Circ(c, r, range) => {
            let v = [q[0] - c[0], q[1] - c[1]];
            let l = v[0].hypot(v[1]);
            if l < 1e-12 {
                return None;
            }
            let t = v[1].atan2(v[0]);
            if !in_range(t, range) {
                return None;
            }
            Some([c[0] + v[0] / l * r, c[1] + v[1] / l * r])
        }
        Prim::Curve(ref n) => Some(meet::nearest(n, q).1),
    }
}

fn intersections(p: &Prim, q: &Prim) -> Vec<[f64; 2]> {
    match (p, q) {
        (Prim::Curve(_), _) | (_, Prim::Curve(_)) => {
            let there = |h: &[f64; 2], p: &Prim| if let Prim::Circ(c, _, range) = p { in_range((h[1] - c[1]).atan2(h[0] - c[0]), *range) } else { true };
            let a = p.curve();
            meet::crossings(&a, &q.curve()).into_iter().map(|(u, _)| a.eval(u)).filter(|h| there(h, p) && there(h, q)).collect()
        }
        (Prim::Seg(a, b), Prim::Seg(c, d)) => {
            let r = [b[0] - a[0], b[1] - a[1]];
            let s = [d[0] - c[0], d[1] - c[1]];
            let den = r[0] * s[1] - r[1] * s[0];
            if den.abs() < 1e-12 {
                return vec![];
            }
            let w = [c[0] - a[0], c[1] - a[1]];
            let t = (w[0] * s[1] - w[1] * s[0]) / den;
            let u = (w[0] * r[1] - w[1] * r[0]) / den;
            if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) {
                vec![[a[0] + r[0] * t, a[1] + r[1] * t]]
            } else {
                vec![]
            }
        }
        (Prim::Seg(a, b), Prim::Circ(c, rad, range)) | (Prim::Circ(c, rad, range), Prim::Seg(a, b)) => {
            let d = [b[0] - a[0], b[1] - a[1]];
            let f = [a[0] - c[0], a[1] - c[1]];
            let qa = d[0] * d[0] + d[1] * d[1];
            let qb = 2.0 * (f[0] * d[0] + f[1] * d[1]);
            let qc = f[0] * f[0] + f[1] * f[1] - rad * rad;
            let disc = qb * qb - 4.0 * qa * qc;
            if qa < 1e-18 || disc < 0.0 {
                return vec![];
            }
            let sq = disc.sqrt();
            let mut out = vec![];
            for t in [(-qb - sq) / (2.0 * qa), (-qb + sq) / (2.0 * qa)] {
                if (-1e-9..=1.0 + 1e-9).contains(&t) {
                    let p = [a[0] + d[0] * t, a[1] + d[1] * t];
                    if in_range((p[1] - c[1]).atan2(p[0] - c[0]), *range) {
                        out.push(p);
                    }
                }
            }
            out
        }
        (Prim::Circ(c1, r1, g1), Prim::Circ(c2, r2, g2)) => {
            let d = dist(*c1, *c2);
            if d < 1e-12 || d > r1 + r2 + 1e-12 || d < (r1 - r2).abs() - 1e-12 {
                return vec![];
            }
            let a = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
            let h = (r1 * r1 - a * a).max(0.0).sqrt();
            let u = [(c2[0] - c1[0]) / d, (c2[1] - c1[1]) / d];
            let m = [c1[0] + u[0] * a, c1[1] + u[1] * a];
            let mut out = vec![];
            for sgn in [1.0, -1.0] {
                let p = [m[0] - u[1] * h * sgn, m[1] + u[0] * h * sgn];
                let ok1 = in_range((p[1] - c1[1]).atan2(p[0] - c1[0]), *g1);
                let ok2 = in_range((p[1] - c2[1]).atan2(p[0] - c2[0]), *g2);
                if ok1 && ok2 && out.iter().all(|q: &[f64; 2]| dist(*q, p) > 1e-9) {
                    out.push(p);
                }
            }
            out
        }
    }
}

/// Model geometry in the sketch plane, in sketch coordinates: edge polylines (their ends are
/// corners) offered as snap targets alongside the sketch's own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelSnaps {
    pub edges: Vec<Vec<[f64; 2]>>,
}

/// Where a click at `cursor` should land. `reference` is the previous point of the shape
/// being drawn (for angle snaps); `px_per_mm` turns the pixel tolerance into millimetres.
pub fn snap(s: &Sketch2d, cursor: [f64; 2], px_per_mm: f64, reference: Option<[f64; 2]>, o: &SnapOpts) -> Snap {
    snap_with(s, &ModelSnaps::default(), cursor, px_per_mm, reference, o)
}

/// [`snap`], also snapping to model corners and edges lying in the sketch plane.
pub fn snap_with(s: &Sketch2d, model: &ModelSnaps, cursor: [f64; 2], px_per_mm: f64, reference: Option<[f64; 2]>, o: &SnapOpts) -> Snap {
    let inner = s.inner_points();
    let tol = o.tol_px / px_per_mm.max(1e-12);
    let free = Snap { p: cursor, kind: SnapKind::Free, guides: vec![] };
    if o.objects {
        // point-like snaps: the nearest within tolerance wins
        let mut best: Option<(f64, Snap)> = None;
        let offer = |d: f64, p: [f64; 2], kind: SnapKind, best: &mut Option<(f64, Snap)>| {
            if d <= tol && best.as_ref().is_none_or(|(bd, _)| d < *bd - 1e-12) {
                *best = Some((d, Snap { p, kind, guides: vec![] }));
            }
        };
        let centres: Vec<Id> = s
            .curves
            .iter()
            .filter_map(|c| match c.geom {
                Geom::Circle { c, .. } | Geom::Arc { c, .. } | Geom::Ellipse { c, .. } | Geom::EllipseArc { c, .. } => Some(c),
                _ => None,
            })
            .collect();
        for p in s.points.iter().filter(|p| !inner.contains(&p.id)) {
            let kind = if centres.contains(&p.id) { SnapKind::Center(p.id) } else { SnapKind::Point(p.id) };
            offer(dist([p.x, p.y], cursor), [p.x, p.y], kind, &mut best);
        }
        // the origin, unless a point already sits there (then that point is offered)
        if !s.points.iter().any(|p| p.x.abs() < 1e-9 && p.y.abs() < 1e-9) {
            offer(dist([0.0, 0.0], cursor), [0.0, 0.0], SnapKind::Origin, &mut best);
        }
        // curves near the cursor
        let near: Vec<(Id, Prim)> = s
            .curves
            .iter()
            .filter_map(|c| prim(s, &c.geom).map(|p| (c.id, p)))
            .filter(|(_, p)| nearest_on(p, cursor).is_some_and(|q| dist(q, cursor) <= tol * 2.0))
            .collect();
        for (id, p) in &near {
            match *p {
                Prim::Seg(a, b) => {
                    let m = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                    offer(dist(m, cursor), m, SnapKind::Midpoint(*id), &mut best);
                }
                Prim::Circ(c, r, range) => {
                    let center = s.curves.iter().find(|x| x.id == *id).and_then(|x| match x.geom {
                        Geom::Circle { c, .. } | Geom::Arc { c, .. } => Some(c),
                        _ => None,
                    });
                    if let Some(center) = center {
                        for k in 0..4 {
                            let t = k as f64 * TAU / 4.0;
                            if in_range(t, range) {
                                let q = [c[0] + r * t.cos(), c[1] + r * t.sin()];
                                offer(dist(q, cursor), q, SnapKind::Quadrant { curve: *id, center, horizontal: k % 2 == 0 }, &mut best);
                            }
                        }
                    }
                }
                Prim::Curve(_) => {}
            }
        }
        for i in 0..near.len() {
            for j in i + 1..near.len() {
                for q in intersections(&near[i].1, &near[j].1) {
                    offer(dist(q, cursor), q, SnapKind::Intersection(near[i].0, near[j].0), &mut best);
                }
            }
        }
        // model corners and straight-edge midpoints
        for e in &model.edges {
            if let (Some(a), Some(b)) = (e.first(), e.last()) {
                offer(dist(*a, cursor), *a, SnapKind::ModelCorner, &mut best);
                offer(dist(*b, cursor), *b, SnapKind::ModelCorner, &mut best);
                if e.len() == 2 {
                    let m = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                    offer(dist(m, cursor), m, SnapKind::ModelMidpoint, &mut best);
                }
            }
        }
        if let Some((_, sn)) = best {
            return sn;
        }
        // on a curve
        let on = near
            .iter()
            .filter_map(|(id, p)| nearest_on(p, cursor).map(|q| (dist(q, cursor), *id, q)))
            .filter(|(d, ..)| *d <= tol)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, id, q)) = on {
            return Snap { p: q, kind: SnapKind::OnCurve(id), guides: vec![] };
        }
        let on_model = model
            .edges
            .iter()
            .flat_map(|e| e.windows(2))
            .filter_map(|w| nearest_on(&Prim::Seg(w[0], w[1]), cursor))
            .map(|q| (dist(q, cursor), q))
            .filter(|(d, _)| *d <= tol)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, q)) = on_model {
            return Snap { p: q, kind: SnapKind::ModelEdge, guides: vec![] };
        }
    }
    // angle from the reference point
    if o.angle
        && let Some(r) = reference
    {
        let v = [cursor[0] - r[0], cursor[1] - r[1]];
        let len = v[0].hypot(v[1]);
        if len * px_per_mm > 2.0 * o.tol_px {
            let step = o.angle_step_deg.to_radians();
            let a = v[1].atan2(v[0]);
            let k = (a / step).round();
            let snapped = k * step;
            // within the tolerance measured sideways at the cursor
            if ((a - snapped) * len).abs() <= tol {
                // the cursor projected onto the snapped direction
                let len = v[0] * snapped.cos() + v[1] * snapped.sin();
                let len = if o.grid { (len / o.grid_step).round().max(1.0) * o.grid_step } else { len };
                let p = [r[0] + len * snapped.cos(), r[1] + len * snapped.sin()];
                let far = [r[0] + (len + 1e3) * snapped.cos(), r[1] + (len + 1e3) * snapped.sin()];
                let mut deg = snapped.to_degrees();
                if deg < 0.0 {
                    deg += 360.0;
                }
                return Snap { p, kind: SnapKind::Angle(deg.round() % 360.0), guides: vec![(r, far)] };
            }
        }
    }
    let mut out = free;
    // lined up with an existing point (and the origin)
    let mut guides = vec![];
    if o.align {
        let mut bx: Option<(f64, [f64; 2])> = None;
        let mut by: Option<(f64, [f64; 2])> = None;
        let corners = model.edges.iter().flat_map(|e| [e.first().copied(), e.last().copied()]).flatten();
        let anchors = s.points.iter().filter(|p| !inner.contains(&p.id)).map(|p| [p.x, p.y]).chain(std::iter::once([0.0, 0.0])).chain(corners);
        for q in anchors {
            let dx = (q[0] - cursor[0]).abs();
            let dy = (q[1] - cursor[1]).abs();
            if dx <= tol * 0.7 && bx.is_none_or(|(d, _)| dx < d) {
                bx = Some((dx, q));
            }
            if dy <= tol * 0.7 && by.is_none_or(|(d, _)| dy < d) {
                by = Some((dy, q));
            }
        }
        if let Some((_, q)) = bx {
            out.p[0] = q[0];
        }
        if let Some((_, q)) = by {
            out.p[1] = q[1];
        }
        for q in [bx.map(|v| v.1), by.map(|v| v.1)].into_iter().flatten() {
            guides.push((q, out.p));
        }
        if !guides.is_empty() {
            out.kind = SnapKind::Aligned;
        }
    }
    if o.grid {
        let g = o.grid_step;
        let aligned_x = guides.iter().any(|(q, p)| (q[0] - p[0]).abs() < 1e-12);
        let aligned_y = guides.iter().any(|(q, p)| (q[1] - p[1]).abs() < 1e-12);
        if !aligned_x {
            out.p[0] = (out.p[0] / g).round() * g;
        }
        if !aligned_y {
            out.p[1] = (out.p[1] / g).round() * g;
        }
        if guides.is_empty() {
            out.kind = SnapKind::Grid;
        }
        // guides end at the moved point
        for gl in &mut guides {
            gl.1 = out.p;
        }
    }
    out.guides = guides;
    out
}

/// Ties a newly made point to what it was snapped to, with constraints, so the snap
/// survives later edits. Returns the constraints added.
pub fn anchor(s: &mut Sketch2d, sn: &Snap, p: Id) -> Vec<Id> {
    let mut out = vec![];
    match sn.kind {
        SnapKind::Point(q) | SnapKind::Center(q) if q != p => out.push(s.constrain(Kind::Coincident(p, q))),
        SnapKind::Midpoint(l) => out.push(s.constrain(Kind::Midpoint(p, l))),
        SnapKind::OnCurve(c) => out.push(s.constrain(Kind::PointOnCurve(p, c))),
        SnapKind::Intersection(a, b) => {
            out.push(s.constrain(Kind::PointOnCurve(p, a)));
            out.push(s.constrain(Kind::PointOnCurve(p, b)));
        }
        SnapKind::Quadrant { curve, center, horizontal } => {
            out.push(s.constrain(Kind::PointOnCurve(p, curve)));
            out.push(s.constrain(if horizontal { Kind::HorizontalPoints(p, center) } else { Kind::VerticalPoints(p, center) }));
        }
        SnapKind::Origin => {
            let o = origin_point(s);
            if o != p {
                out.push(s.constrain(Kind::Coincident(p, o)));
            }
        }
        _ => {}
    }
    out
}

/// The fixed point at the sketch origin, made when missing.
pub fn origin_point(s: &mut Sketch2d) -> Id {
    if let Some(p) = s.points.iter().find(|p| p.fixed && p.x.abs() < 1e-12 && p.y.abs() < 1e-12) {
        return p.id;
    }
    let id = s.add_point(0.0, 0.0);
    if let Some(p) = s.point_mut(id) {
        p.fixed = true;
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> SnapOpts {
        SnapOpts { grid_step: 1.0, ..Default::default() }
    }

    #[test]
    fn grid_steps_are_round_numbers() {
        assert_eq!(grid_step(10.0, 15.0), 2.0);
        assert_eq!(grid_step(1.0, 15.0), 20.0);
        assert_eq!(grid_step(100.0, 15.0), 0.2);
        assert!((grid_step(3.0, 15.0) - 5.0).abs() < 1e-12);
    }

    #[test]
    fn snaps_to_ends_midpoints_centres_and_crossings() {
        let mut s = Sketch2d::default();
        let (l1, a, _) = s.add_line_xy([0.0, 0.0], [10.0, 0.0]);
        let (l2, ..) = s.add_line_xy([5.0, -5.0], [5.0, 5.0]);
        let (circ, c) = s.add_circle([20.0, 0.0], 4.0);
        let o = opts();
        // 10 px per mm: the tolerance is 0.9 mm
        assert_eq!(snap(&s, [0.3, 0.2], 10.0, None, &o).kind, SnapKind::Point(a));
        // the line midpoint is also the crossing of the two lines: either way (5, 0)
        let m = snap(&s, [5.2, 0.3], 10.0, None, &o);
        assert_eq!(m.p, [5.0, 0.0]);
        assert!(matches!(m.kind, SnapKind::Midpoint(_) | SnapKind::Intersection(..)), "{m:?}");
        let mid = snap(&s, [4.0, 0.5], 1.0, None, &SnapOpts { tol_px: 3.0, ..o });
        assert_eq!(mid.kind, SnapKind::Midpoint(l1));
        let cs = snap(&s, [20.4, 0.1], 10.0, None, &o);
        assert_eq!(cs.kind, SnapKind::Center(c));
        let q = snap(&s, [20.3, 4.2], 10.0, None, &o);
        assert_eq!((q.p, q.kind), ([20.0, 4.0], SnapKind::Quadrant { curve: circ, center: c, horizontal: false }));
        // a point on a line, away from its special points
        let on = snap(&s, [5.3, 3.2], 10.0, None, &SnapOpts { grid: false, ..o });
        assert_eq!(on.kind, SnapKind::OnCurve(l2));
        assert!((on.p[0] - 5.0).abs() < 1e-12 && (on.p[1] - 3.2).abs() < 1e-12);
        // anchoring keeps the snap through a solve
        let p = s.add_point(on.p[0], on.p[1]);
        assert_eq!(anchor(&mut s, &on, p).len(), 1);
    }

    #[test]
    fn line_circle_and_arc_crossings() {
        let mut s = Sketch2d::default();
        let (l, ..) = s.add_line_xy([-10.0, 3.0], [10.0, 3.0]);
        let (c, _) = s.add_circle([0.0, 0.0], 5.0);
        let sn = snap(&s, [4.1, 2.9], 10.0, None, &opts());
        assert_eq!(sn.kind, SnapKind::Intersection(l, c));
        assert!((sn.p[0] - 4.0).abs() < 1e-12 && (sn.p[1] - 3.0).abs() < 1e-12);
        // an arc over the top half only: no crossing below
        let mut s = Sketch2d::default();
        s.add_line_xy([-10.0, -3.0], [10.0, -3.0]);
        s.add_arc([0.0, 0.0], 5.0, 0.0, std::f64::consts::PI);
        let sn = snap(&s, [4.0, -3.0], 10.0, None, &SnapOpts { grid: false, ..opts() });
        assert!(!matches!(sn.kind, SnapKind::Intersection(..)), "{sn:?}");
    }

    #[test]
    fn model_corners_edges_and_midpoints() {
        let s = Sketch2d::default();
        let model = ModelSnaps { edges: vec![vec![[10.0, 10.0], [30.0, 10.0]], vec![[30.0, 10.0], [30.0, 25.0], [28.0, 30.0]]] };
        let o = SnapOpts { grid: false, ..opts() };
        let c = snap_with(&s, &model, [29.7, 10.4], 10.0, None, &o);
        assert_eq!((c.kind, c.p), (SnapKind::ModelCorner, [30.0, 10.0]));
        let m = snap_with(&s, &model, [20.3, 9.8], 10.0, None, &o);
        assert_eq!((m.kind, m.p), (SnapKind::ModelMidpoint, [20.0, 10.0]));
        let e = snap_with(&s, &model, [30.3, 18.0], 10.0, None, &o);
        assert_eq!((e.kind, e.p), (SnapKind::ModelEdge, [30.0, 18.0]));
        // lined up with a model corner
        let a = snap_with(&s, &model, [50.0, 30.05], 10.0, None, &o);
        assert_eq!((a.kind, a.p[1]), (SnapKind::Aligned, 30.0));
        // model snaps make no constraints (there is nothing in the sketch to tie to)
        let mut s2 = Sketch2d::default();
        let p = s2.add_point(30.0, 10.0);
        assert!(anchor(&mut s2, &c, p).is_empty());
    }

    #[test]
    fn angles_alignment_grid_and_origin() {
        let s = Sketch2d::default();
        let o = opts();
        // 44° from the reference at 10 mm: snaps to 45° with a whole length
        let r = [0.0, 0.0];
        let a = 44f64.to_radians();
        let sn = snap(&s, [10.2 * a.cos(), 10.2 * a.sin()], 10.0, Some(r), &o);
        assert_eq!(sn.kind, SnapKind::Angle(45.0));
        assert!((sn.p[0] - 10.0 * 45f64.to_radians().cos()).abs() < 1e-9);
        // the origin is a snap target in an empty sketch
        assert_eq!(snap(&s, [0.2, -0.3], 10.0, None, &o).kind, SnapKind::Origin);
        // far from everything: the grid
        let g = snap(&s, [12.34, 7.81], 10.0, None, &o);
        assert_eq!((g.kind, g.p), (SnapKind::Grid, [12.0, 8.0]));
        // level with an existing point
        let mut s = Sketch2d::default();
        s.add_point(30.0, 17.3);
        let al = snap(&s, [12.4, 17.35], 10.0, None, &o);
        assert_eq!(al.kind, SnapKind::Aligned);
        assert_eq!(al.p, [12.0, 17.3]);
        // the origin point made by an origin snap is fixed and shared
        let mut s = Sketch2d::default();
        let p = s.add_point(0.0, 0.0);
        let sn = Snap { p: [0.0, 0.0], kind: SnapKind::Origin, guides: vec![] };
        anchor(&mut s, &sn, p);
        let o1 = origin_point(&mut s);
        assert_eq!(o1, origin_point(&mut s));
        assert!(s.point(o1).unwrap().fixed);
    }
}
