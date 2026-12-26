//! Sketch editing tools: the commands a CAD sketcher offers beyond drawing single curves.
//! Each acts on a `Sketch2d` directly and adds constraints where they keep the design intent
//! (tangent fillets, equal polygon sides); the solver then keeps those relations when the
//! sketch is edited.

use crate::spline::Nurbs2;
use crate::*;
use std::f64::consts::{PI, TAU};

type P = [f64; 2];

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn len(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: P) -> P {
    let l = len(a);
    [a[0] / l, a[1] / l]
}
fn ang(c: P, p: P) -> f64 {
    (p[1] - c[1]).atan2(p[0] - c[0])
}
/// Angle `a` measured counter-clockwise from `from`, in [0, 2π).
fn ccw_from(from: f64, a: f64) -> f64 {
    (a - from).rem_euclid(TAU)
}

/// Centre of the circle through three points, or `None` if they are collinear.
pub fn circumcentre(a: P, b: P, c: P) -> Option<P> {
    let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    if d.abs() < 1e-12 {
        return None;
    }
    let (a2, b2, c2) = (dot(a, a), dot(b, b), dot(c, c));
    Some([
        (a2 * (b[1] - c[1]) + b2 * (c[1] - a[1]) + c2 * (a[1] - b[1])) / d,
        (a2 * (c[0] - b[0]) + b2 * (a[0] - c[0]) + c2 * (b[0] - a[0])) / d,
    ])
}

/// A curve's geometry resolved to coordinates.
#[derive(Debug, Clone, Copy)]
enum Prim {
    Line(P, P),
    Circle(P, f64),
    /// centre, radius, start angle, CCW sweep
    Arc(P, f64, f64, f64),
}

/// Whether a line or arc, offset to run between these two places, would run backwards.
fn turned_back(s: &Seg, from: P, to: P) -> bool {
    match s {
        Seg::Line { a, b, .. } => dot(sub(to, from), sub(*b, *a)) <= 0.0,
        Seg::Arc { c, a0, a1, .. } => {
            let now = if a1 > a0 { ccw_from(ang(*c, from), ang(*c, to)) } else { ccw_from(ang(*c, to), ang(*c, from)) };
            now > (a1 - a0).abs() + PI
        }
        _ => false,
    }
}

impl Prim {
    /// Parameter of a point on (or near) the curve: 0..1 along a line, CCW angle from the
    /// start for arcs and circles (from +x for circles).
    fn param(&self, p: P) -> f64 {
        match *self {
            Prim::Line(a, b) => dot(sub(p, a), sub(b, a)) / dot(sub(b, a), sub(b, a)),
            Prim::Circle(c, _) => ccw_from(0.0, ang(c, p)),
            Prim::Arc(c, _, s, _) => ccw_from(s, ang(c, p)),
        }
    }
    fn at(&self, t: f64) -> P {
        match *self {
            Prim::Line(a, b) => add(a, mul(sub(b, a), t)),
            Prim::Circle(c, r) => [c[0] + r * t.cos(), c[1] + r * t.sin()],
            Prim::Arc(c, r, s, _) => [c[0] + r * (s + t).cos(), c[1] + r * (s + t).sin()],
        }
    }
    fn span(&self) -> f64 {
        match *self {
            Prim::Line(..) => 1.0,
            Prim::Circle(..) => TAU,
            Prim::Arc(_, _, _, sw) => sw,
        }
    }
    fn on(&self, p: P, eps: f64) -> bool {
        match *self {
            Prim::Line(..) => {
                let t = self.param(p);
                (-1e-9..=1.0 + 1e-9).contains(&t) && len(sub(self.at(t), p)) < eps
            }
            Prim::Circle(c, r) => (len(sub(p, c)) - r).abs() < eps,
            Prim::Arc(c, r, _, sw) => {
                // a hair before the start is nearly a whole turn after it
                let (t, hair) = (self.param(p), (eps / r).max(1e-9));
                (len(sub(p, c)) - r).abs() < eps && (t <= sw + hair || t >= TAU - hair)
            }
        }
    }
}

/// How near to touching counts as touching, for rounds of this size.
fn touch(r: f64) -> f64 {
    1e-9_f64.max(r * 1e-12)
}

/// Intersections of the full (unbounded) supports: infinite lines and whole circles.
fn support_hits(p: &Prim, q: &Prim) -> Vec<P> {
    fn circle(p: &Prim) -> Option<(P, f64)> {
        match *p {
            Prim::Circle(c, r) | Prim::Arc(c, r, _, _) => Some((c, r)),
            Prim::Line(..) => None,
        }
    }
    match (p, q) {
        (Prim::Line(a, b), Prim::Line(c, d)) => {
            let (r, s) = (sub(*b, *a), sub(*d, *c));
            let den = cross(r, s);
            if den.abs() < 1e-12 {
                return vec![];
            }
            let t = cross(sub(*c, *a), s) / den;
            vec![add(*a, mul(r, t))]
        }
        (Prim::Line(a, b), o) | (o, Prim::Line(a, b)) => {
            let (c, r) = circle(o).unwrap();
            let d = unit(sub(*b, *a));
            let f = sub(*a, c);
            let bb = dot(f, d);
            // one that touches has one place, not two a hair apart or none, as rounding has it
            if (cross(d, f).abs() - r).abs() < touch(r) {
                return vec![add(*a, mul(d, -bb))];
            }
            let disc = bb * bb - (dot(f, f) - r * r);
            if disc < -1e-12 {
                return vec![];
            }
            let sq = disc.max(0.0).sqrt();
            let mut v = vec![add(*a, mul(d, -bb - sq))];
            if sq > 1e-12 {
                v.push(add(*a, mul(d, -bb + sq)));
            }
            v
        }
        _ => {
            let ((c0, r0), (c1, r1)) = (circle(p).unwrap(), circle(q).unwrap());
            let dv = sub(c1, c0);
            let d = len(dv);
            if d > 1e-9 && ((d - r0 - r1).abs() < touch(r0 + r1) || (d - (r0 - r1).abs()).abs() < touch(r0 + r1)) {
                return vec![add(c0, mul(dv, if d < r0.max(r1) && r0 < r1 { -r0 / d } else { r0 / d }))];
            }
            if d < 1e-12 || d > r0 + r1 + 1e-12 || d < (r0 - r1).abs() - 1e-12 {
                return vec![];
            }
            let a = (r0 * r0 - r1 * r1 + d * d) / (2.0 * d);
            let h = (r0 * r0 - a * a).max(0.0).sqrt();
            let m = add(c0, mul(dv, a / d));
            let n = [-dv[1] / d, dv[0] / d];
            let mut v = vec![add(m, mul(n, h))];
            if h > 1e-12 {
                v.push(add(m, mul(n, -h)));
            }
            v
        }
    }
}

impl Sketch2d {
    fn xy(&self, id: Id) -> Result<P, String> {
        self.pos(id).ok_or_else(|| format!("point {id} does not exist"))
    }

    fn prim(&self, curve: Id) -> Result<Prim, String> {
        let c = self.curve(curve).ok_or_else(|| format!("curve {curve} does not exist"))?;
        Ok(match c.geom {
            Geom::Line { a, b } => Prim::Line(self.xy(a)?, self.xy(b)?),
            Geom::Circle { c, r } => Prim::Circle(self.xy(c)?, r),
            Geom::Arc { c, a, b } => {
                let (cc, pa, pb) = (self.xy(c)?, self.xy(a)?, self.xy(b)?);
                let s = ang(cc, pa);
                let mut sw = ccw_from(s, ang(cc, pb));
                if sw < 1e-12 {
                    sw = TAU;
                }
                Prim::Arc(cc, len(sub(pa, cc)), s, sw)
            }
            _ => return Err("this tool works on lines, arcs and circles, not on splines, ellipses or conics".into()),
        })
    }

    fn push_curve(&mut self, geom: Geom, construction: bool) -> Id {
        let id = self.alloc();
        self.curves.push(SCurve { id, geom, construction });
        id
    }

    fn arc_by_points(&mut self, c: Id, a: Id, b: Id) -> Id {
        self.push_curve(Geom::Arc { c, a, b }, false)
    }

    /// Circle through three points. Returns the circle id.
    pub fn add_circle_3pt(&mut self, a: P, b: P, c: P) -> Result<Id, String> {
        let o = circumcentre(a, b, c).ok_or("the three points are in a line")?;
        Ok(self.add_circle(o, len(sub(a, o))).0)
    }

    /// Arc from `a` through `m` to `b`. Returns the arc id.
    pub fn add_arc_3pt(&mut self, a: P, m: P, b: P) -> Result<Id, String> {
        let o = circumcentre(a, m, b).ok_or("the three points are in a line")?;
        let pc = self.add_point(o[0], o[1]);
        let pa = self.add_point(a[0], a[1]);
        let pb = self.add_point(b[0], b[1]);
        // CCW from a to b passes through m, or else the arc runs the other way
        let (s, e, mm) = (ang(o, a), ang(o, b), ang(o, m));
        Ok(if ccw_from(s, mm) < ccw_from(s, e) { self.arc_by_points(pc, pa, pb) } else { self.arc_by_points(pc, pb, pa) })
    }

    /// Rectangle from its centre and one corner, with a construction diagonal whose midpoint is
    /// the centre. Returns the four sides (bottom, right, top, left).
    pub fn add_center_rectangle(&mut self, c: P, corner: P) -> [Id; 4] {
        let d = sub(corner, c);
        let l = self.add_rectangle(sub(c, d), add(c, d));
        let pc = self.add_point(c[0], c[1]);
        let (a, b) = match (self.curve(l[0]).map(|x| x.geom.clone()), self.curve(l[2]).map(|x| x.geom.clone())) {
            (Some(Geom::Line { a, .. }), Some(Geom::Line { a: c2, .. })) => (a, c2),
            _ => unreachable!(),
        };
        let diag = self.push_curve(Geom::Line { a, b }, true);
        self.constrain(Kind::Midpoint(pc, diag));
        l
    }

    /// Regular polygon with `n` sides around `c`. `inscribed`: the vertices lie on radius `r`;
    /// otherwise the sides touch it. Adds a construction circle with the vertices on it and
    /// equal sides. Returns the side ids.
    pub fn add_regular_polygon(&mut self, c: P, r: f64, n: usize, inscribed: bool, start_angle: f64) -> Result<Vec<Id>, String> {
        if !(3..=1000).contains(&n) || r <= 0.0 {
            return Err("a polygon needs 3 to 1000 sides and a positive radius".into());
        }
        let rv = if inscribed { r } else { r / (PI / n as f64).cos() };
        let off = if inscribed { 0.0 } else { PI / n as f64 };
        let pts: Vec<P> = (0..n).map(|i| {
            let a = start_angle + off + TAU * i as f64 / n as f64;
            [c[0] + rv * a.cos(), c[1] + rv * a.sin()]
        }).collect();
        let sides = self.add_polygon(&pts);
        let (circ, _) = self.add_circle(c, rv);
        if let Some(x) = self.curves.iter_mut().find(|x| x.id == circ) {
            x.construction = true;
        }
        for &s in &sides {
            if let Some(Geom::Line { a, .. }) = self.curve(s).map(|x| x.geom.clone()) {
                self.constrain(Kind::PointOnCurve(a, circ));
            }
        }
        for w in sides.windows(2) {
            self.constrain(Kind::Equal(w[0], w[1]));
        }
        Ok(sides)
    }

    /// Centre-to-centre slot of half-width `r`: two lines and two end arcs, tangent.
    /// Returns [line, arc, line, arc].
    pub fn add_slot(&mut self, c0: P, c1: P, r: f64) -> Result<[Id; 4], String> {
        let d = sub(c1, c0);
        if len(d) < 1e-9 || r <= 0.0 {
            return Err("a slot needs two different centres and a positive width".into());
        }
        let u = unit(d);
        let n = [-u[1], u[0]];
        let p = |c: P, k: f64| add(c, mul(n, k * r));
        let (q0, q1, q2, q3) = (p(c0, -1.0), p(c1, -1.0), p(c1, 1.0), p(c0, 1.0));
        let ids: Vec<Id> = [q0, q1, q2, q3].iter().map(|q| self.add_point(q[0], q[1])).collect();
        let pc0 = self.add_point(c0[0], c0[1]);
        let pc1 = self.add_point(c1[0], c1[1]);
        let l0 = self.add_line(ids[0], ids[1]);
        let a1 = self.arc_by_points(pc1, ids[1], ids[2]);
        let l1 = self.add_line(ids[2], ids[3]);
        let a0 = self.arc_by_points(pc0, ids[3], ids[0]);
        for (l, a) in [(l0, a1), (l1, a1), (l1, a0), (l0, a0)] {
            self.constrain(Kind::Tangent(l, a));
        }
        self.constrain(Kind::Equal(a0, a1));
        Ok([l0, a1, l1, a0])
    }

    /// The two lines meeting at `corner` (and their far ends' direction from it).
    fn corner_lines(&self, corner: Id) -> Result<[(Id, P); 2], String> {
        let p = self.xy(corner)?;
        let mut v = Vec::new();
        // construction lines that end there too, such as a diagonal, are no part of the corner
        // where two others make it
        let real = self.curves.iter().filter(|c| !c.construction && matches!(c.geom, Geom::Line { a, b } if a == corner || b == corner)).count() == 2;
        for c in self.curves.iter().filter(|c| !(real && c.construction)) {
            if let Geom::Line { a, b } = c.geom {
                if a == corner {
                    v.push((c.id, unit(sub(self.xy(b)?, p))));
                } else if b == corner {
                    v.push((c.id, unit(sub(self.xy(a)?, p))));
                }
            } else if curve_points(&c.geom).contains(&corner) && !matches!(c.geom, Geom::Circle { .. }) {
                return Err("fillet and chamfer work on corners between two lines".into());
            }
        }
        if v.len() != 2 {
            return Err(format!("point {corner} is not a corner of exactly two lines"));
        }
        Ok([v[0], v[1]])
    }

    /// Moves the end of `line` that is at `old` to the new point `new`.
    fn retarget(&mut self, line: Id, old: Id, new: Id) {
        if let Some(c) = self.curves.iter_mut().find(|c| c.id == line)
            && let Geom::Line { a, b } = &mut c.geom
        {
            if *a == old {
                *a = new;
            } else if *b == old {
                *b = new;
            }
        }
    }

    /// Drops a point no curve uses any more, with constraints on it.
    fn drop_if_unused(&mut self, p: Id) {
        if !self.curves.iter().any(|c| curve_points(&c.geom).contains(&p)) {
            self.points.retain(|x| x.id != p);
            self.constraints.retain(|c| !c.kind.refs().contains(&p));
        }
    }

    /// Rounds the corner between two lines with a tangent arc of radius `r` (expression text
    /// `value` becomes its Radius dimension). Returns the arc id.
    pub fn fillet_corner(&mut self, corner: Id, r: f64, value: &str) -> Result<Id, String> {
        let p = self.xy(corner)?;
        if !(r.is_finite() && r > 1e-9) {
            return Err("a fillet needs a radius greater than zero".into());
        }
        let [(l1, u1), (l2, u2)] = self.corner_lines(corner)?;
        let half = dot(u1, u2).clamp(-1.0, 1.0).acos() / 2.0;
        if half < 1e-6 || (PI / 2.0 - half) < 1e-6 {
            return Err("the lines are parallel at this corner".into());
        }
        let d = r / half.tan();
        let (len1, len2) = (self.line_len(l1)?, self.line_len(l2)?);
        if d >= len1 - 1e-9 || d >= len2 - 1e-9 {
            return Err(format!("radius {r} is too big for these lines"));
        }
        let t1 = add(p, mul(u1, d));
        let t2 = add(p, mul(u2, d));
        let c = add(p, mul(unit(add(u1, u2)), r / half.sin()));
        let (pt1, pt2, pc) = (self.add_point(t1[0], t1[1]), self.add_point(t2[0], t2[1]), self.add_point(c[0], c[1]));
        self.retarget(l1, corner, pt1);
        self.retarget(l2, corner, pt2);
        let arc = if cross(sub(t1, c), sub(t2, c)) > 0.0 { self.arc_by_points(pc, pt1, pt2) } else { self.arc_by_points(pc, pt2, pt1) };
        self.constrain(Kind::Tangent(l1, arc));
        self.constrain(Kind::Tangent(l2, arc));
        self.constrain(Kind::Radius { c: arc, value: value.to_string() });
        self.leave_corner(corner, [(l1, pt1), (l2, pt2)]);
        Ok(arc)
    }

    /// Cuts the corner between two lines with a line `d` back along each. Returns its id.
    pub fn chamfer_corner(&mut self, corner: Id, d: f64) -> Result<Id, String> {
        let p = self.xy(corner)?;
        let [(l1, u1), (l2, u2)] = self.corner_lines(corner)?;
        if d <= 0.0 || d >= self.line_len(l1)? - 1e-9 || d >= self.line_len(l2)? - 1e-9 {
            return Err(format!("chamfer {d} does not fit these lines"));
        }
        let (t1, t2) = (add(p, mul(u1, d)), add(p, mul(u2, d)));
        let (pt1, pt2) = (self.add_point(t1[0], t1[1]), self.add_point(t2[0], t2[1]));
        self.retarget(l1, corner, pt1);
        self.retarget(l2, corner, pt2);
        let l = self.add_line(pt1, pt2);
        self.leave_corner(corner, [(l1, pt1), (l2, pt2)]);
        Ok(l)
    }

    /// After a corner was cut off two lines, which now end at the points given: their lengths go
    /// on being measured to the corner, as they were, so that the shape keeps its size. The
    /// corner stays, where the lines would meet, if anything refers to it.
    fn leave_corner(&mut self, corner: Id, lines: [(Id, Id); 2]) {
        for (l, near) in lines {
            let Some(Geom::Line { a, b }) = self.curve(l).map(|c| c.geom.clone()) else { continue };
            let far = if a == near { b } else { a };
            for c in &mut self.constraints {
                if let Kind::Length { l: x, value } = &c.kind
                    && *x == l
                {
                    c.kind = Kind::Distance { a: far, b: corner, value: value.clone() };
                }
            }
            self.forget_length(l);
        }
        let held = self.point(corner).is_some_and(|p| p.fixed) || self.constraints.iter().any(|c| c.kind.refs().contains(&corner)) || self.curves.iter().any(|c| curve_points(&c.geom).contains(&corner));
        if held {
            for (l, _) in lines {
                self.constrain(Kind::PointOnCurve(corner, l));
            }
        } else {
            self.drop_if_unused(corner);
        }
    }

    fn line_len(&self, l: Id) -> Result<f64, String> {
        match self.prim(l)? {
            Prim::Line(a, b) => Ok(len(sub(b, a))),
            _ => Err(format!("curve {l} is not a line")),
        }
    }

    /// The curve a spline, ellipse or conic is, or that of a line, circle or arc (an arc as
    /// its whole circle).
    fn whole(&self, curve: Id) -> Option<Nurbs2> {
        match self.prim(curve) {
            Ok(Prim::Line(a, b)) => Some(meet::straight(a, b)),
            Ok(Prim::Circle(c, r) | Prim::Arc(c, r, ..)) => Some(meet::circle(c, r)),
            Err(_) => self.nurbs(curve),
        }
    }

    /// Where `me`, not necessarily a curve of the sketch, meets the curve `other`.
    fn meets(&self, me: &Prim, other: Id) -> Vec<P> {
        let hits = match self.prim(other) {
            Ok(o) => support_hits(me, &o).into_iter().filter(|h| o.on(*h, 1e-7)).collect(),
            Err(_) => {
                let Some(o) = self.nurbs(other) else { return vec![] };
                let a = match *me {
                    Prim::Line(a, b) => meet::straight(a, b),
                    Prim::Circle(c, r) | Prim::Arc(c, r, ..) => meet::circle(c, r),
                };
                meet::crossings(&a, &o).into_iter().map(|(u, _)| a.eval(u)).collect::<Vec<P>>()
            }
        };
        hits.into_iter().filter(|h| me.on(*h, 1e-7)).collect()
    }

    /// Where other curves cross `curve`, as sorted parameters strictly inside it.
    fn cuts_on(&self, curve: Id) -> Result<Vec<f64>, String> {
        let others: Vec<Id> = self.curves.iter().map(|o| o.id).filter(|o| *o != curve).collect();
        self.cuts_by(curve, &others)
    }

    /// The same as parts of the way along the curve, from 0 to 1; none on a curve that cannot be made.
    pub(crate) fn cuts_along(&self, curve: Id, others: &[Id]) -> Vec<f64> {
        let Ok(ts) = self.cuts_by(curve, others) else { return vec![] };
        let (lo, hi) = match (self.prim(curve), self.nurbs(curve)) {
            (Ok(p), _) => (0.0, p.span()),
            (_, Some(n)) => n.domain(),
            _ => return vec![],
        };
        ts.into_iter().map(|t| (t - lo) / (hi - lo)).collect()
    }

    fn cuts_by(&self, curve: Id, others: &[Id]) -> Result<Vec<f64>, String> {
        let others = others.iter().copied();
        let mut ts: Vec<f64> = match self.prim(curve) {
            Ok(me) => {
                let span = me.span();
                let inside = |t: &f64| matches!(me, Prim::Circle(..)) || (*t > 1e-9 && *t < span - 1e-9);
                // all the way round a circle is where it starts
                let from_start = |t: f64| if matches!(me, Prim::Circle(..)) && t > TAU - 1e-9 { 0.0 } else { t };
                others.flat_map(|o| self.meets(&me, o)).map(|h| from_start(me.param(h))).filter(inside).collect()
            }
            Err(_) => {
                let me = self.nurbs(curve).ok_or_else(|| format!("curve {curve} cannot be made"))?;
                let (lo, hi) = me.domain();
                let hair = 1e-9 * (hi - lo);
                let mut ts = Vec::new();
                for o in others {
                    let Some(n) = self.whole(o) else { continue };
                    let arc = self.prim(o).ok();
                    ts.extend(meet::crossings(&me, &n).into_iter().map(|c| c.0).filter(|u| arc.is_none_or(|a| a.on(me.eval(*u), 1e-7))));
                }
                if me.is_closed() {
                    // its two ends are one place
                    ts.iter_mut().filter(|u| **u > hi - hair).for_each(|u| *u = lo);
                } else {
                    ts.retain(|u| *u > lo + hair && *u < hi - hair);
                }
                ts
            }
        };
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        Ok(ts)
    }

    /// What was said about how long a curve is no longer holds once it is cut or made longer.
    fn forget_length(&mut self, curve: Id) {
        self.constraints.retain(|c| match &c.kind {
            Kind::Length { l, .. } => *l != curve,
            Kind::Midpoint(_, l) => *l != curve,
            Kind::Equal(a, b) if *a == curve || *b == curve => !matches!(self.curves.iter().find(|c| c.id == curve).map(|c| &c.geom), Some(Geom::Line { .. })),
            _ => true,
        });
    }

    /// `n` as a curve of the sketch from point `first` to point `last`: a conic where it comes
    /// from one.
    fn as_geom(&mut self, n: &Nurbs2, first: Id, last: Id, conic: bool) -> Geom {
        let mut ctrl = vec![first];
        for q in &n.ctrl[1..n.ctrl.len() - 1] {
            ctrl.push(self.add_point(q[0], q[1]));
        }
        ctrl.push(last);
        if conic && n.degree == 2 && ctrl.len() == 3 {
            let w = n.weights[1] / (n.weights[0] * n.weights[2]).sqrt();
            return Geom::Conic { a: first, b: last, apex: ctrl[1], rho: w / (1.0 + w) };
        }
        Geom::Nurbs { ctrl, weights: n.weights.clone(), knots: n.knots.clone(), degree: n.degree }
    }

    /// Puts pieces in the place of a spline, ellipse or conic. Each has the points it starts
    /// and ends at; the first keeps the curve's id.
    fn put_pieces(&mut self, curve: Id, pieces: Vec<(Nurbs2, Id, Id)>) -> Vec<Id> {
        let Some(old) = self.curve(curve).cloned() else { return vec![] };
        let conic = matches!(old.geom, Geom::Conic { .. });
        let mut out = Vec::new();
        for (n, first, last) in pieces {
            let g = match old.geom {
                Geom::Ellipse { c, a, rb } | Geom::EllipseArc { c, a, rb, .. } => Geom::EllipseArc { c, a, rb, from: first, to: last },
                _ => self.as_geom(&n, first, last, conic),
            };
            if out.is_empty() {
                if let Some(c) = self.curves.iter_mut().find(|c| c.id == curve) {
                    c.geom = g;
                }
                out.push(curve);
            } else {
                let oval = matches!(g, Geom::EllipseArc { .. });
                out.push(self.push_curve(g, old.construction));
                // still one ellipse
                if let (true, Some(&piece)) = (oval, out.last()) {
                    self.constrain(Kind::Equal(curve, piece));
                }
            }
        }
        for p in curve_points(&old.geom) {
            self.drop_if_unused(p);
        }
        out
    }

    /// A point of the sketch at parameter `u` of a curve.
    fn point_on(&mut self, n: &Nurbs2, u: f64) -> Id {
        let q = n.eval(u);
        self.add_point(q[0], q[1])
    }

    /// The other curve's own end where that is the place, else a new point kept on it.
    fn point_kept_on(&mut self, other: Id, at: P) -> Id {
        let shared = self.curve(other).and_then(|o| o.geom.ends()).and_then(|(p, q)| [p, q].into_iter().find(|e| self.pos(*e).is_some_and(|e| len(sub(e, at)) < 1e-7)));
        shared.unwrap_or_else(|| {
            let p = self.add_point(at[0], at[1]);
            self.constrain(Kind::PointOnCurve(p, other));
            p
        })
    }

    /// Extend for part of an ellipse: on along what is missing of it.
    fn extend_oval(&mut self, curve: Id, pick: P, (from, to): (Id, Id), (c, major, rb): (Id, Id, f64)) -> Result<(), String> {
        let last = len(sub(self.xy(to)?, pick)) < len(sub(self.xy(from)?, pick));
        let rest = Geom::EllipseArc { c, a: major, rb, from: to, to: from };
        let gap = rest.nurbs_with(&|i| self.pos(i), None).ok_or("there is nothing left of the ellipse to add")?;
        let gap = if last { gap } else { gap.reversed() };
        let (lo, hi) = gap.domain();
        let others = self.curves.iter().filter(|o| o.id != curve).filter_map(|o| Some((o.id, self.whole(o.id)?, self.prim(o.id).ok())));
        let next = others
            .flat_map(|(id, n, arc)| meet::crossings(&gap, &n).into_iter().map(move |x| (x.0, id, arc)))
            .filter(|(u, _, arc)| {
                let q = gap.eval(*u);
                *u > lo && *u < hi && len(sub(q, gap.ctrl[0])) > 1e-7 && len(sub(q, gap.ctrl[gap.ctrl.len() - 1])) > 1e-7 && arc.is_none_or(|x| x.on(q, 1e-7))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let (u, other, _) = next.ok_or("there is no curve in its way to extend to")?;
        let p = self.point_kept_on(other, gap.eval(u));
        if let Some(Geom::EllipseArc { from, to, .. }) = self.curves.iter_mut().find(|x| x.id == curve).map(|c| &mut c.geom) {
            *(if last { to } else { from }) = p;
        }
        self.drop_if_unused(if last { to } else { from });
        Ok(())
    }

    /// Extend for splines and conics: on as the last stretch runs.
    fn extend_spline(&mut self, curve: Id, pick: P, (a, b): (Id, Id)) -> Result<(), String> {
        let me = self.nurbs(curve).ok_or_else(|| format!("curve {curve} cannot be made"))?;
        let (first, end) = (me.ctrl[0], me.ctrl[me.ctrl.len() - 1]);
        let last = len(sub(end, pick)) < len(sub(first, pick));
        let me = if last { me } else { me.reversed() };
        let (lo, hi) = me.domain();
        let here = me.eval(hi);
        let reach = 4.0 * self.points.iter().map(|p| len(sub([p.x, p.y], here))).fold(1.0, f64::max);
        let others: Vec<(Id, Nurbs2, Option<Prim>)> = self.curves.iter().filter(|o| o.id != curve).filter_map(|o| Some((o.id, self.whole(o.id)?, self.prim(o.id).ok()))).collect();
        // further and further, so that the first curve in the way is met first
        let mut by = 0.25;
        while let Some(long) = me.continued(by).filter(|_| by < 5000.0) {
            let top = long.domain().1;
            let more = long.piece(hi, top);
            let hair = 1e-9 * (hi - lo);
            let next = others
                .iter()
                .flat_map(|(id, n, arc)| meet::crossings(&more, n).into_iter().map(move |c| (c.0, *id, arc)))
                .filter(|(u, _, arc)| *u > hi + hair && len(sub(more.eval(*u), here)) > 1e-7 && arc.as_ref().is_none_or(|x| x.on(more.eval(*u), 1e-7)))
                .min_by(|x, y| x.0.total_cmp(&y.0));
            if let Some((u, other, _)) = next {
                let p = self.point_kept_on(other, more.eval(u));
                let from = me.knots.iter().rev().copied().find(|k| *k < hi).unwrap_or(lo);
                let new = me.continued((u - hi) / (hi - from)).ok_or("the curve cannot be extended that far")?;
                self.put_pieces(curve, vec![if last { (new, a, p) } else { (new.reversed(), p, b) }]);
                return Ok(());
            }
            if more.sample(8).iter().any(|p| len(sub(*p, here)) > reach) {
                break;
            }
            by *= 1.5;
        }
        Err("there is no curve in its way to extend to".into())
    }

    fn trim_spline(&mut self, curve: Id, pick: P) -> Result<(), String> {
        let me = self.nurbs(curve).ok_or_else(|| format!("curve {curve} cannot be made"))?;
        let cuts = self.cuts_on(curve)?;
        let t = meet::nearest(&me, pick).0;
        let (lo, hi) = me.domain();
        let Some((a, b)) = self.curve(curve).and_then(|c| c.geom.ends()) else {
            // closed: what is left runs on from the far end of the gap to its near end
            if cuts.len() < 2 {
                self.delete(&[curve]);
                return Ok(());
            }
            let i = cuts.iter().position(|&x| x > t).unwrap_or(0);
            let (from, to) = (cuts[i], cuts[(i + cuts.len() - 1) % cuts.len()]);
            let n = if from < to {
                me.piece(from, to)
            } else if to > lo {
                me.piece(from, hi).then(&me.piece(lo, to))
            } else {
                me.piece(from, hi)
            };
            let (p, q) = (self.point_on(&me, from), self.point_on(&me, to));
            self.put_pieces(curve, vec![(n, p, q)]);
            return Ok(());
        };
        let mut left = Vec::new();
        if let Some(&u) = cuts.iter().rev().find(|&&x| x < t) {
            left.push((me.piece(lo, u), a, self.point_on(&me, u)));
        }
        if let Some(&u) = cuts.iter().find(|&&x| x > t) {
            left.push((me.piece(u, hi), self.point_on(&me, u), b));
        }
        if left.is_empty() {
            self.delete(&[curve]);
        } else {
            self.put_pieces(curve, left);
        }
        Ok(())
    }

    /// Removes the piece of `curve` around `pick` between its nearest crossings with other
    /// curves (or its ends). A curve that nothing crosses is deleted whole.
    pub fn trim(&mut self, curve: Id, pick: P) -> Result<(), String> {
        let before = self.clone();
        self.trim_only(curve, pick)?;
        self.mend(&before, curve);
        self.hold_cuts(&before, curve);
        Ok(())
    }

    /// Keeps the ends that trimming `curve` made at the curves that cut it, so that the shape
    /// stays closed when a dimension changes.
    fn hold_cuts(&mut self, before: &Sketch2d, curve: Id) {
        let mine = |id: Id| id == curve || before.curve(id).is_none();
        let ends: Vec<(Id, Id)> = self
            .curves
            .iter()
            .filter(|c| mine(c.id))
            .filter_map(|c| c.geom.ends().map(|(a, b)| (c.id, a, b)))
            .flat_map(|(c, a, b)| [(c, a), (c, b)])
            .filter(|(_, p)| before.point(*p).is_none())
            .collect();
        for (piece, p) in ends {
            let Some(at) = self.pos(p) else { continue };
            // which way a curve runs there, if it goes through there
            let way = |s: &Sketch2d, id: Id| {
                let n = s.whole(id)?;
                let (u, q) = meet::nearest(&n, at);
                let d = n.eval_d(u).1;
                let l = len(d);
                (len(sub(q, at)) < 1e-7 && s.prim(id).map_or(true, |x| x.on(at, 1e-7)) && l > 0.0).then(|| mul(d, 1.0 / l))
            };
            let through: Vec<Id> = self.curves.iter().map(|c| c.id).filter(|c| !mine(*c) && way(self, *c).is_some()).collect();
            let end = through.iter().filter_map(|c| self.curve(*c)?.geom.ends()).flat_map(|(a, b)| [a, b]).find(|e| self.pos(*e).is_some_and(|e| len(sub(e, at)) < 1e-7));
            if let Some(end) = end {
                self.join_points(p, end);
                continue;
            }
            // where they only touch, a place on both could be anywhere near
            let Some(run) = way(self, piece) else { continue };
            if let Some(other) = through.into_iter().find(|c| way(self, *c).is_some_and(|w| cross(run, w).abs() > 1e-3)) {
                self.constrain(Kind::PointOnCurve(p, other));
            }
        }
    }

    /// Puts point `to` in the place of `p`, which was just made, in curves and constraints.
    fn join_points(&mut self, p: Id, to: Id) {
        let put = |x: &mut Id| if *x == p { *x = to };
        for c in &mut self.curves {
            match &mut c.geom {
                Geom::Line { a, b } => [a, b].into_iter().for_each(put),
                Geom::Arc { a, b, .. } | Geom::Conic { a, b, .. } => [a, b].into_iter().for_each(put),
                Geom::EllipseArc { from, to, .. } => [from, to].into_iter().for_each(put),
                Geom::Nurbs { ctrl, .. } | Geom::CpSpline { ctrl, .. } => ctrl.iter_mut().for_each(put),
                Geom::Spline { pts, .. } => pts.iter_mut().for_each(put),
                Geom::Circle { .. } | Geom::Ellipse { .. } => {}
            }
        }
        for c in &mut self.constraints {
            if let Kind::PointOnCurve(x, _) = &mut c.kind {
                put(x);
            }
        }
        // a curve's own end is on it anyway
        let own: Vec<(Id, Id)> = self.curves.iter().filter_map(|c| c.geom.ends().map(|e| (c.id, e))).flat_map(|(c, (a, b))| [(a, c), (b, c)]).collect();
        self.constraints.retain(|c| !matches!(c.kind, Kind::PointOnCurve(x, l) | Kind::Coincident(x, l) if own.contains(&(x, l))));
        self.drop_if_unused(p);
    }

    /// After `curve` was cut or lengthened: what held for it and no longer does (its joint or a
    /// point on it went with another piece) goes over to the piece it holds for, or is dropped.
    /// Left alone, it would pull what is left out of shape or stop the whole sketch from solving.
    fn mend(&mut self, before: &Sketch2d, curve: Id) {
        if self.curve(curve).is_none() {
            return;
        }
        let pieces: Vec<Id> = self.curves.iter().map(|c| c.id).filter(|c| before.curve(*c).is_none()).collect();
        let mut kept = Vec::new();
        for c in std::mem::take(&mut self.constraints) {
            let was = before.constraint(c.id).is_some() && c.kind.refs().contains(&curve) && crate::solve::holds(before, &c.kind);
            if !was || crate::solve::holds(self, &c.kind) {
                kept.push(c);
                continue;
            }
            let on = |piece: Id| {
                let to = |x: Id| if x == curve { piece } else { x };
                Some(match c.kind {
                    Kind::Tangent(a, b) => Kind::Tangent(to(a), to(b)),
                    Kind::Curvature(a, b) => Kind::Curvature(to(a), to(b)),
                    Kind::PointOnCurve(p, x) => Kind::PointOnCurve(p, to(x)),
                    Kind::Coincident(a, b) => Kind::Coincident(to(a), to(b)),
                    _ => return None,
                })
            };
            if let Some(kind) = pieces.iter().filter_map(|p| on(*p)).find(|k| crate::solve::holds(self, k)) {
                kept.push(Constraint { kind, ..c });
            }
        }
        self.constraints = kept;
    }

    /// Keeps another piece of the same line or circle on it: `ends` are its points that are not
    /// held there by the first piece.
    fn keep_in_line(&mut self, first: Id, piece: Id, ends: &[Id]) {
        match self.curve(first).map(|c| &c.geom) {
            Some(Geom::Line { .. }) => ends.iter().for_each(|p| { self.constrain(Kind::PointOnCurve(*p, first)); }),
            Some(Geom::Arc { .. }) => { self.constrain(Kind::Equal(first, piece)); }
            _ => {}
        }
    }

    fn trim_only(&mut self, curve: Id, pick: P) -> Result<(), String> {
        let Ok(me) = self.prim(curve) else { return self.trim_spline(curve, pick) };
        let cuts = self.cuts_on(curve)?;
        let t = match me.param(pick) {
            // beside the gap of an arc: at the end that is nearer
            t if matches!(me, Prim::Arc(..)) && t > me.span() => if TAU - t < t - me.span() { 0.0 } else { me.span() },
            t => t.clamp(0.0, me.span()),
        };
        let geom = self.curve(curve).unwrap().geom.clone();
        if cuts.is_empty() || (matches!(me, Prim::Circle(..)) && cuts.len() < 2) {
            self.delete(&[curve]);
            return Ok(());
        }
        self.forget_length(curve);
        let new_pt = |s: &mut Sketch2d, t: f64| {
            let q = me.at(t);
            s.add_point(q[0], q[1])
        };
        match (me, geom) {
            (Prim::Circle(..), Geom::Circle { c, .. }) => {
                // the circle becomes the arc outside the picked gap
                let i = cuts.iter().position(|&x| x > t).unwrap_or(0);
                let hi = cuts[i];
                let lo = cuts[(i + cuts.len() - 1) % cuts.len()];
                let (pa, pb) = (new_pt(self, hi), new_pt(self, lo));
                let cur = self.curves.iter_mut().find(|x| x.id == curve).unwrap();
                cur.geom = Geom::Arc { c, a: pa, b: pb };
            }
            (_, Geom::Line { a, b }) | (_, Geom::Arc { a, b, .. }) => {
                let lo = cuts.iter().rev().find(|&&x| x < t).copied();
                let hi = cuts.iter().find(|&&x| x > t).copied();
                match (lo, hi) {
                    (None, Some(h)) => {
                        let p = new_pt(self, h);
                        self.set_end(curve, false, p);
                        self.drop_if_unused(a);
                    }
                    (Some(l), None) => {
                        let p = new_pt(self, l);
                        self.set_end(curve, true, p);
                        self.drop_if_unused(b);
                    }
                    (Some(l), Some(h)) => {
                        let (pl, ph) = (new_pt(self, l), new_pt(self, h));
                        self.set_end(curve, true, pl);
                        let g = match self.curve(curve).unwrap().geom {
                            Geom::Arc { c, .. } => Geom::Arc { c, a: ph, b },
                            _ => Geom::Line { a: ph, b },
                        };
                        let constr = self.curve(curve).unwrap().construction;
                        let other = self.push_curve(g, constr);
                        self.keep_in_line(curve, other, &[ph, b]);
                    }
                    (None, None) => self.delete(&[curve]),
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    /// Gives a line or arc another first or last point.
    fn set_end(&mut self, curve: Id, last: bool, p: Id) {
        if let Some(Geom::Line { a, b } | Geom::Arc { a, b, .. }) = self.curves.iter_mut().find(|x| x.id == curve).map(|c| &mut c.geom) {
            *(if last { b } else { a }) = p;
        }
    }

    /// Lengthens a line or arc at the end nearer to `pick` as far as the next curve in its way,
    /// and keeps that end on it.
    pub fn extend(&mut self, curve: Id, pick: P) -> Result<(), String> {
        let before = self.clone();
        self.extend_only(curve, pick)?;
        self.mend(&before, curve);
        Ok(())
    }

    fn extend_only(&mut self, curve: Id, pick: P) -> Result<(), String> {
        let Some((a, b)) = self.curve(curve).and_then(|c| c.geom.ends()) else {
            return Err("a closed curve has no end to extend".into());
        };
        if let Some(Geom::EllipseArc { c, a: major, rb, .. }) = self.curve(curve).map(|c| c.geom.clone()) {
            return self.extend_oval(curve, pick, (a, b), (c, major, rb));
        }
        let Ok(me) = self.prim(curve) else { return self.extend_spline(curve, pick, (a, b)) };
        let last = len(sub(me.at(me.span()), pick)) < len(sub(me.at(0.0), pick));
        let end = me.at(if last { me.span() } else { 0.0 });
        // as far as anything there is to reach
        let reach = self.points.iter().map(|p| len(sub([p.x, p.y], end))).fold(0.0, f64::max)
            + self.curves.iter().map(|c| if let Geom::Circle { r, .. } | Geom::Ellipse { rb: r, .. } | Geom::EllipseArc { rb: r, .. } = c.geom { r } else { 0.0 }).fold(0.0, f64::max);
        // a spline may swing out past its points
        let reach = 4.0 * reach + 1.0;
        let way = match me {
            Prim::Line(p, q) => {
                let d = unit(if last { sub(q, p) } else { sub(p, q) });
                Prim::Line(end, add(end, mul(d, reach)))
            }
            // what is missing of the circle, from this end on
            Prim::Arc(c, r, s, sw) => Prim::Arc(c, r, s + sw, TAU - sw),
            Prim::Circle(..) => return Err("a circle has no end to extend".into()),
        };
        // how far along a place is, from this end
        let far = |h: P| match way {
            Prim::Arc(_, _, _, sw) if !last => sw - way.param(h),
            _ => way.param(h),
        };
        let (near, span) = (if let Prim::Line(..) = way { 1e-7 / reach } else { 1e-9 }, way.span());
        let next = self
            .curves
            .iter()
            .filter(|o| o.id != curve)
            .flat_map(|o| self.meets(&way, o.id).into_iter().map(|h| (far(h), h, o.id)))
            .filter(|(t, ..)| *t > near && *t < span - near)
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let (_, at, other) = next.ok_or("there is no curve in its way to extend to")?;
        self.forget_length(curve);
        let p = self.point_kept_on(other, at);
        self.set_end(curve, last, p);
        self.drop_if_unused(if last { b } else { a });
        Ok(())
    }

    /// Splits `curve` at every crossing with other curves. Returns the pieces' ids.
    pub fn break_at_crossings(&mut self, curve: Id) -> Result<Vec<Id>, String> {
        let before = self.clone();
        let out = self.break_only(curve)?;
        self.mend(&before, curve);
        Ok(out)
    }

    fn break_only(&mut self, curve: Id) -> Result<Vec<Id>, String> {
        let cuts = self.cuts_on(curve)?;
        let Ok(me) = self.prim(curve) else {
            let me = self.nurbs(curve).ok_or_else(|| format!("curve {curve} cannot be made"))?;
            let (lo, hi) = me.domain();
            let ends = self.curve(curve).and_then(|c| c.geom.ends());
            if cuts.len() < if ends.is_some() { 1 } else { 2 } {
                return Ok(vec![curve]);
            }
            let pts: Vec<(f64, Id)> = cuts.iter().map(|&u| (u, self.point_on(&me, u))).collect();
            let mut pieces: Vec<(Nurbs2, Id, Id)> = pts.windows(2).map(|w| (me.piece(w[0].0, w[1].0), w[0].1, w[1].1)).collect();
            let (first, last) = (pts[0], pts[pts.len() - 1]);
            match ends {
                Some((a, b)) => {
                    pieces.insert(0, (me.piece(lo, first.0), a, first.1));
                    pieces.push((me.piece(last.0, hi), last.1, b));
                }
                None if first.0 > lo => pieces.push((me.piece(last.0, hi).then(&me.piece(lo, first.0)), last.1, first.1)),
                None => pieces.push((me.piece(last.0, hi), last.1, first.1)),
            }
            return Ok(self.put_pieces(curve, pieces));
        };
        let geom = self.curve(curve).unwrap().geom.clone();
        let constr = self.curve(curve).unwrap().construction;
        let mut out = vec![curve];
        match geom {
            Geom::Line { b, .. } | Geom::Arc { b, .. } => {
                let pts: Vec<Id> = cuts.iter().map(|&t| { let q = me.at(t); self.add_point(q[0], q[1]) }).collect();
                if pts.is_empty() {
                    return Ok(out);
                }
                self.forget_length(curve);
                let c = if let Geom::Arc { c, .. } = geom { Some(c) } else { None };
                self.set_end(curve, true, pts[0]);
                let mut ends = pts.clone();
                ends.push(b);
                for w in ends.windows(2) {
                    let g = match c { Some(c) => Geom::Arc { c, a: w[0], b: w[1] }, None => Geom::Line { a: w[0], b: w[1] } };
                    let piece = self.push_curve(g, constr);
                    // arcs that share their ends share their radius already
                    if c.is_none() {
                        self.keep_in_line(curve, piece, &w[1..]);
                    }
                    out.push(piece);
                }
            }
            Geom::Circle { c, .. } => {
                if cuts.len() < 2 {
                    return Ok(out);
                }
                let pts: Vec<Id> = cuts.iter().map(|&t| { let q = me.at(t); self.add_point(q[0], q[1]) }).collect();
                let cur = self.curves.iter_mut().find(|x| x.id == curve).unwrap();
                cur.geom = Geom::Arc { c, a: pts[0], b: pts[1] };
                for i in 1..pts.len() {
                    out.push(self.push_curve(Geom::Arc { c, a: pts[i], b: pts[(i + 1) % pts.len()] }, constr));
                }
            }
            // prim() has only these three
            _ => return Err("this curve cannot be broken at crossings".into()),
        }
        Ok(out)
    }

    /// Offsets a chain of connected curves, or one closed curve, by `d`; positive is to the
    /// left of the chain's direction as `Sketch2d::chain` orders it, so for a counter-clockwise
    /// closed loop positive offsets go inward. A circle, an ellipse or a closed spline alone
    /// grows by a positive one. Corners are joined by extending or trimming the offset curves
    /// to meet; splines go on straight from their ends. Splines, ellipses and conics are
    /// followed to within [`offset::TOL`] and stay where they are put. Returns the new curve ids in chain order.
    pub fn offset_curves(&mut self, curves: &[Id], d: f64) -> Result<Vec<Id>, String> {
        if d == 0.0 {
            return Err("the offset distance is zero".into());
        }
        let chain = self.chain(curves)?;
        if let [Seg::Circle { c, r, .. }] = chain.as_slice() {
            let nr = r + d;
            if nr <= 0.0 {
                return Err("the offset collapses the circle".into());
            }
            return Ok(vec![self.add_circle(*c, nr).0]);
        }
        if chain.iter().any(|s| matches!(s, Seg::Spline { .. })) {
            return self.offset_mixed(&chain, d);
        }
        let closed = len(sub(chain[0].start(), chain[chain.len() - 1].end())) < 1e-7;
        // offset supports
        let mut prims = Vec::new();
        for s in &chain {
            prims.push(match *s {
                Seg::Line { a, b, .. } => {
                    let u = unit(sub(b, a));
                    let n = [-u[1], u[0]];
                    (Prim::Line(add(a, mul(n, d)), add(b, mul(n, d))), true, 0.0)
                }
                Seg::Arc { c, r, a0, a1, .. } => {
                    // CCW travel has the centre on the left
                    let nr = if a1 > a0 { r - d } else { r + d };
                    if nr <= 1e-9 {
                        return Err("the offset collapses an arc".into());
                    }
                    (Prim::Circle(c, nr), a1 > a0, nr)
                }
                Seg::Circle { .. } => return Err("a circle can only be offset on its own".into()),
                Seg::Spline { .. } => unreachable!("offset_mixed takes these"),
            });
        }
        let n = chain.len();
        let start_of = |k: usize, prims: &Vec<(Prim, bool, f64)>| -> P {
            // the offset of the segment's own start point
            match (&chain[k], prims[k].0) {
                (Seg::Line { .. }, Prim::Line(a, _)) => a,
                (s, Prim::Circle(c, r)) => add(c, mul(unit(sub(s.start(), c)), r)),
                _ => unreachable!(),
            }
        };
        let end_of = |k: usize, prims: &Vec<(Prim, bool, f64)>| -> P {
            match (&chain[k], prims[k].0) {
                (Seg::Line { .. }, Prim::Line(_, b)) => b,
                (s, Prim::Circle(c, r)) => add(c, mul(unit(sub(s.end(), c)), r)),
                _ => unreachable!(),
            }
        };
        // joint k is between segment k-1 and k
        let mut joints: Vec<P> = Vec::new();
        for k in 0..=n {
            if (k == 0 || k == n) && !closed {
                joints.push(if k == 0 { start_of(0, &prims) } else { end_of(n - 1, &prims) });
                continue;
            }
            let (i, j) = ((k + n - 1) % n, k % n);
            let (e, s) = (end_of(i, &prims), start_of(j, &prims));
            if len(sub(e, s)) < 1e-7 {
                joints.push(e);
                continue;
            }
            let orig = chain[j].start();
            let hits = support_hits(&prims[i].0, &prims[j].0);
            let best = hits.into_iter().min_by(|a, b| len(sub(*a, orig)).partial_cmp(&len(sub(*b, orig))).unwrap());
            joints.push(best.ok_or("offset curves do not meet at a corner (try a smaller distance)")?);
        }
        if closed {
            joints[n] = joints[0];
        }
        for (k, s) in chain.iter().enumerate() {
            if turned_back(s, joints[k], joints[k + 1]) {
                return Err("the offset is larger than one of the sides can take; take a smaller distance".into());
            }
        }
        // a narrow place between two wide ones closes without any side turning back
        if closed {
            let near = |p: P| chain.iter().any(|s| s.distance(p) < d.abs() - 1e-6);
            let into = (0..n).any(|k| {
                let (a, b) = (joints[k], joints[k + 1]);
                (0..=32).map(|i| i as f64 / 32.0).any(|t| near(match (prims[k].0, prims[k].1) {
                    (Prim::Circle(c, r), left) => {
                        let (from, to) = (ang(c, a), ang(c, b));
                        let x = from + t * if left { ccw_from(from, to) } else { -ccw_from(to, from) };
                        [c[0] + r * x.cos(), c[1] + r * x.sin()]
                    }
                    _ => add(a, mul(sub(b, a), t)),
                }))
            });
            if into {
                return Err("the offset runs into itself; take a smaller distance".into());
            }
        }
        let mut pids: Vec<Id> = joints[..n].iter().map(|q| self.add_point(q[0], q[1])).collect();
        pids.push(if closed { pids[0] } else { let q = joints[n]; self.add_point(q[0], q[1]) });
        let mut out = Vec::new();
        for k in 0..n {
            let (pa, pb) = (pids[k], pids[k + 1]);
            out.push(match prims[k].0 {
                Prim::Line(..) => self.add_line(pa, pb),
                Prim::Circle(c, _) => {
                    let pc = self.add_point(c[0], c[1]);
                    if prims[k].1 { self.arc_by_points(pc, pa, pb) } else { self.arc_by_points(pc, pb, pa) }
                }
                _ => unreachable!(),
            });
        }
        Ok(out)
    }

    /// Adds an offset spline. Its points only mean anything together, so they are held.
    fn put_followed(&mut self, n: &Nurbs2, a: Id, b: Id) -> Id {
        let g = self.as_geom(n, a, b, false);
        for p in curve_points(&g) {
            if let Some(p) = self.point_mut(p) {
                p.fixed = true;
            }
        }
        self.push_curve(g, false)
    }

    /// Part of an ellipse, counter-clockwise from the angle of one place to that of another as
    /// seen from its centre.
    pub fn add_ellipse_arc(&mut self, c: P, major_end: P, rb: f64, from: P, to: P) -> Result<Id, String> {
        let u = sub(major_end, c);
        let ra = len(u);
        if !(ra > 1e-9 && rb > 1e-9) {
            return Err("an ellipse needs two radii".into());
        }
        if len(sub(from, c)) < 1e-9 || len(sub(to, c)) < 1e-9 {
            return Err("the start and the end cannot be the centre".into());
        }
        let Some((a, turn)) = crate::spline::ellipse_turn(c, u, rb, from, to).filter(|(_, t)| (1e-6..TAU - 1e-6).contains(t)) else {
            return Err("the start and the end are in the same direction".into());
        };
        let n = crate::spline::ellipse_arc(c, u, [-u[1] / ra * rb, u[0] / ra * rb], a, turn);
        let [c, a, from, to] = [c, major_end, n.ctrl[0], n.ctrl[n.ctrl.len() - 1]].map(|q| self.add_point(q[0], q[1]));
        Ok(self.push_curve(Geom::EllipseArc { c, a, rb, from, to }, false))
    }

    /// Whether these curves close into one shape whose positive offset goes inward: several run
    /// counter-clockwise, where one closed curve alone grows by a positive offset.
    pub fn offset_goes_inward(&self, curves: &[Id]) -> bool {
        let Ok(chain) = self.chain(curves) else { return false };
        if chain.len() < 2 || len(sub(chain[0].start(), chain[chain.len() - 1].end())) > 1e-6 {
            return false;
        }
        let p: Vec<P> = chain.iter().flat_map(|s| s.sample(48)).collect();
        (0..p.len()).map(|i| cross(p[i], p[(i + 1) % p.len()])).sum::<f64>() > 0.0
    }

    /// The offset of a chain with splines, ellipses or conics in it.
    fn offset_mixed(&mut self, chain: &[Seg], d: f64) -> Result<Vec<Id>, String> {
        let n = chain.len();
        if let [Seg::Spline { n: one, .. }] = chain
            && one.is_closed()
        {
            let o = offset::offset(one, if offset::turns_left(one) { -d } else { d })?;
            if offset::crosses_itself(&o.sample(16)) {
                return Err("the offset runs into itself; take a smaller distance".into());
            }
            // two halves, as no single free curve closes on itself
            let mid = o.knots.iter().copied().min_by(|a, b| (a - 0.5).abs().total_cmp(&(b - 0.5).abs())).filter(|k| *k > 0.1 && *k < 0.9).unwrap_or(0.5);
            let (a, b) = (self.point_on(&o, 0.0), self.point_on(&o, mid));
            let halves = [(o.piece(0.0, mid), a, b), (o.piece(mid, 1.0), b, a)];
            return Ok(halves.map(|(h, x, y)| self.put_followed(&h, x, y)).to_vec());
        }
        let closed = len(sub(chain[0].start(), chain[n - 1].end())) < 1e-6;
        // each on its own: the offset, and for lines and arcs what it lies on
        struct Part {
            at: Nurbs2,
            on: Option<Prim>,
            from: f64,
            to: f64,
            start: P,
            end: P,
        }
        let mut parts = Vec::new();
        for s in chain {
            let (at, on) = match s {
                Seg::Line { a, b, .. } => {
                    let u = unit(sub(*b, *a));
                    let (a, b) = (add(*a, mul([-u[1], u[0]], d)), add(*b, mul([-u[1], u[0]], d)));
                    (meet::straight(a, b), Some(Prim::Line(a, b)))
                }
                Seg::Arc { c, r, a0, a1, .. } => {
                    let nr = if a1 > a0 { r - d } else { r + d };
                    if nr <= 1e-9 {
                        return Err("the offset collapses an arc".into());
                    }
                    let way = |a: f64| [c[0] + nr * a.cos(), c[1] + nr * a.sin()];
                    // from its start all the way round, then cut at its end
                    let from = way(*a0);
                    let whole = spline::ellipse(*c, sub(from, *c), nr);
                    let whole = if a1 > a0 { whole } else { whole.mapped(|p| { let (u, v) = (unit(sub(from, *c)), sub(p, *c)); let along = dot(u, v); add(*c, sub(mul(u, 2.0 * along), v)) }) };
                    let to = meet::nearest(&whole, way(*a1)).0;
                    (whole.piece(whole.domain().0, to), Some(Prim::Circle(*c, nr)))
                }
                Seg::Spline { n, .. } => (offset::offset(n, d)?, None),
                Seg::Circle { .. } => return Err("a circle can only be offset on its own".into()),
            };
            let (from, to) = at.domain();
            let (start, end) = (at.eval(from), at.eval(to));
            parts.push(Part { at, on, from, to, start, end });
        }
        // what a part goes on along past its end or before its start
        let further = |p: &Part, end: bool| match p.on {
            Some(x) => x,
            None => {
                let (q, t) = p.at.eval_d(if end { p.at.domain().1 } else { p.at.domain().0 });
                Prim::Line(q, add(q, unit(t)))
            }
        };
        let small = || String::from("the offset curves do not meet at a corner; take a smaller distance");
        for k in if closed { 0 } else { 1 }..n {
            let (i, j) = ((k + n - 1) % n, k);
            let (e, s) = (parts[i].at.eval(parts[i].at.domain().1), parts[j].at.eval(parts[j].at.domain().0));
            let was = chain[j].start();
            let near = |p: &P, q: &P| len(sub(*p, was)).total_cmp(&len(sub(*q, was)));
            let p = if len(sub(e, s)) < 1e-7 {
                e
            } else if let Some((u, v, p)) = meet::crossings(&parts[i].at, &parts[j].at).into_iter().map(|(u, v)| (u, v, parts[i].at.eval(u))).min_by(|a, b| near(&a.2, &b.2)) {
                (parts[i].to, parts[j].from) = (u, v);
                p
            } else {
                // outside a corner: both go on until they meet
                let ways = (parts[i].at.eval_d(parts[i].at.domain().1).1, parts[j].at.eval_d(parts[j].at.domain().0).1);
                let ahead = |p: &P| {
                    let free = |x: &Part, way: P, from: P, sign: f64| matches!(x.on, Some(Prim::Circle(..))) || dot(sub(*p, from), way) * sign > -1e-7;
                    free(&parts[i], ways.0, e, 1.0) && free(&parts[j], ways.1, s, -1.0)
                };
                support_hits(&further(&parts[i], true), &further(&parts[j], false)).into_iter().filter(ahead).min_by(near).ok_or_else(small)?
            };
            parts[i].end = p;
            parts[j].start = p;
        }
        // the run of points it goes through, to see that it does not cross itself
        let mut trail: Vec<P> = vec![parts[0].start];
        for (x, s) in parts.iter().zip(chain) {
            if x.on.is_some() {
                if turned_back(s, x.start, x.end) {
                    return Err("the offset is larger than one of the sides can take; take a smaller distance".into());
                }
                if let (Some(Prim::Circle(c, r)), Seg::Arc { a0, a1, .. }) = (x.on, s) {
                    let (a, b) = (ang(c, x.start), ang(c, x.end));
                    let turn = if a1 > a0 { ccw_from(a, b) } else { -ccw_from(b, a) };
                    trail.extend((1..32).map(|i| { let a = a + turn * i as f64 / 32.0; [c[0] + r * a.cos(), c[1] + r * a.sin()] }));
                }
            } else {
                if x.to <= x.from {
                    return Err("the offset is larger than one of the curves can take; take a smaller distance".into());
                }
                trail.extend(x.at.piece(x.from, x.to).sample(16));
            }
            trail.push(x.end);
        }
        trail.dedup_by(|a, b| len(sub(*a, *b)) < 1e-7);
        if closed && trail.len() > 2 {
            let first = trail[0];
            *trail.last_mut().unwrap() = first;
        }
        let before: Vec<P> = chain.iter().flat_map(|s| s.sample(64)).chain([chain[n - 1].end()]).collect();
        if offset::crosses_itself(&trail) && !offset::crosses_itself(&before) {
            return Err("the offset runs into itself; take a smaller distance".into());
        }
        let mut ids: Vec<Id> = parts.iter().map(|x| self.add_point(x.start[0], x.start[1])).collect();
        ids.push(if closed { ids[0] } else { self.add_point(parts[n - 1].end[0], parts[n - 1].end[1]) });
        let mut out = Vec::new();
        for (k, (x, s)) in parts.iter().zip(chain).enumerate() {
            let (pa, pb) = (ids[k], ids[k + 1]);
            match (x.on, s) {
                (Some(Prim::Line(..)), _) => out.push(self.add_line(pa, pb)),
                (Some(Prim::Circle(c, _)), Seg::Arc { a0, a1, .. }) => {
                    let pc = self.add_point(c[0], c[1]);
                    out.push(if a1 > a0 { self.arc_by_points(pc, pa, pb) } else { self.arc_by_points(pc, pb, pa) });
                }
                _ => {
                    let (mut a, mut b) = (pa, pb);
                    let (p, q) = (x.at.eval(x.from), x.at.eval(x.to));
                    // straight on to a corner outside it
                    if len(sub(p, x.start)) > 1e-7 {
                        a = self.add_point(p[0], p[1]);
                        out.push(self.add_line(pa, a));
                    }
                    let on = len(sub(q, x.end)) > 1e-7;
                    if on {
                        b = self.add_point(q[0], q[1]);
                    }
                    out.push(self.put_followed(&x.at.piece(x.from, x.to), a, b));
                    if on {
                        out.push(self.add_line(b, pb));
                    }
                }
            }
        }
        Ok(out)
    }

    /// Mirrors curves about a line, adding Symmetric constraints between each point and its
    /// image. Returns the new curve ids.
    pub fn mirror_curves(&mut self, curves: &[Id], about: Id) -> Result<Vec<Id>, String> {
        let (la, lb) = match self.curve(about).map(|c| c.geom.clone()) {
            Some(Geom::Line { a, b }) => (self.xy(a)?, self.xy(b)?),
            _ => return Err("mirror about a line".into()),
        };
        let u = unit(sub(lb, la));
        let refl = |p: P| {
            let v = sub(p, la);
            let along = mul(u, dot(v, u));
            add(la, sub(mul(along, 2.0), v))
        };
        let mut map: std::collections::BTreeMap<Id, Id> = Default::default();
        let mut img = |s: &mut Sketch2d, p: Id| -> Result<Id, String> {
            if let Some(q) = map.get(&p) {
                return Ok(*q);
            }
            let r = refl(s.xy(p)?);
            let q = s.add_point(r[0], r[1]);
            s.constrain(Kind::Symmetric(p, q, about));
            map.insert(p, q);
            Ok(q)
        };
        let mut out = Vec::new();
        for &id in curves {
            if id == about {
                continue;
            }
            let c = self.curve(id).ok_or_else(|| format!("curve {id} does not exist"))?.clone();
            let g = match c.geom {
                Geom::Line { a, b } => Geom::Line { a: img(self, a)?, b: img(self, b)? },
                Geom::Circle { c: cc, r } => Geom::Circle { c: img(self, cc)?, r },
                // reflection reverses orientation
                Geom::Arc { c: cc, a, b } => Geom::Arc { c: img(self, cc)?, a: img(self, b)?, b: img(self, a)? },
                Geom::Spline { pts, closed, handles } => Geom::Spline {
                    pts: pts.iter().map(|p| img(self, *p)).collect::<Result<_, _>>()?,
                    closed,
                    handles: handles.iter().map(|h| Ok(Handle { at: img(self, h.at)?, tip: img(self, h.tip)? })).collect::<Result<_, String>>()?,
                },
                Geom::Ellipse { c: cc, a, rb } => Geom::Ellipse { c: img(self, cc)?, a: img(self, a)?, rb },
                Geom::EllipseArc { c: cc, a, rb, from, to } => Geom::EllipseArc { c: img(self, cc)?, a: img(self, a)?, rb, from: img(self, to)?, to: img(self, from)? },
                // reflection reverses orientation, so an open control-point spline runs back
                Geom::CpSpline { ctrl, closed, degree } => Geom::CpSpline {
                    ctrl: if closed {
                        ctrl.iter().map(|p| img(self, *p)).collect::<Result<_, _>>()?
                    } else {
                        ctrl.iter().rev().map(|p| img(self, *p)).collect::<Result<_, _>>()?
                    },
                    closed,
                    degree,
                },
                Geom::Nurbs { ctrl, weights, knots, degree } => Geom::Nurbs {
                    ctrl: ctrl.iter().map(|p| img(self, *p)).collect::<Result<_, _>>()?,
                    weights,
                    knots,
                    degree,
                },
                Geom::Conic { a, b, apex, rho } => Geom::Conic {
                    a: img(self, a)?,
                    b: img(self, b)?,
                    apex: img(self, apex)?,
                    rho,
                },
            };
            let round = matches!(g, Geom::Circle { .. } | Geom::Ellipse { .. } | Geom::EllipseArc { .. });
            let image = self.push_curve(g, c.construction);
            // the points of the others say how large they are
            if round {
                self.constrain(Kind::Equal(id, image));
            }
            out.push(image);
        }
        Ok(out)
    }

    /// Copies curves by each transform (an affine map of points). Returns the copies' ids.
    fn copy_curves(&mut self, curves: &[Id], f: &dyn Fn(P) -> P) -> Result<Vec<Id>, String> {
        let mut map: std::collections::BTreeMap<Id, Id> = Default::default();
        let mut out = Vec::new();
        for &id in curves {
            let c = self.curve(id).ok_or_else(|| format!("curve {id} does not exist"))?.clone();
            let mut img = |s: &mut Sketch2d, p: Id| -> Result<Id, String> {
                if let Some(q) = map.get(&p) {
                    return Ok(*q);
                }
                let r = f(s.xy(p)?);
                let q = s.add_point(r[0], r[1]);
                map.insert(p, q);
                Ok(q)
            };
            let g = match c.geom {
                Geom::Line { a, b } => Geom::Line { a: img(self, a)?, b: img(self, b)? },
                Geom::Circle { c: cc, r } => Geom::Circle { c: img(self, cc)?, r },
                Geom::Arc { c: cc, a, b } => Geom::Arc { c: img(self, cc)?, a: img(self, a)?, b: img(self, b)? },
                Geom::Spline { pts, closed, handles } => Geom::Spline {
                    pts: pts.iter().map(|p| img(self, *p)).collect::<Result<_, _>>()?,
                    closed,
                    handles: handles.iter().map(|h| Ok(Handle { at: img(self, h.at)?, tip: img(self, h.tip)? })).collect::<Result<_, String>>()?,
                },
                Geom::Ellipse { c: cc, a, rb } => Geom::Ellipse { c: img(self, cc)?, a: img(self, a)?, rb },
                Geom::EllipseArc { c: cc, a, rb, from, to } => Geom::EllipseArc { c: img(self, cc)?, a: img(self, a)?, rb, from: img(self, from)?, to: img(self, to)? },
                Geom::CpSpline { ctrl, closed, degree } => Geom::CpSpline {
                    ctrl: ctrl.iter().map(|p| img(self, *p)).collect::<Result<_, _>>()?,
                    closed,
                    degree,
                },
                Geom::Nurbs { ctrl, weights, knots, degree } => Geom::Nurbs {
                    ctrl: ctrl.iter().map(|p| img(self, *p)).collect::<Result<_, _>>()?,
                    weights,
                    knots,
                    degree,
                },
                Geom::Conic { a, b, apex, rho } => Geom::Conic {
                    a: img(self, a)?,
                    b: img(self, b)?,
                    apex: img(self, apex)?,
                    rho,
                },
            };
            out.push(self.push_curve(g, c.construction));
        }
        Ok(out)
    }

    /// Rectangular pattern: copies at (i·dx, j·dy) for i < nx, j < ny, except (0, 0).
    pub fn pattern_curves_rect(&mut self, curves: &[Id], dx: P, nx: usize, dy: P, ny: usize) -> Result<Vec<Id>, String> {
        if nx == 0 || ny == 0 || nx * ny > 10000 {
            return Err("pattern counts must be 1 or more, 10000 copies at most".into());
        }
        let mut out = Vec::new();
        for i in 0..nx {
            for j in 0..ny {
                if i == 0 && j == 0 {
                    continue;
                }
                let off = add(mul(dx, i as f64), mul(dy, j as f64));
                out.extend(self.copy_curves(curves, &|p| add(p, off))?);
            }
        }
        Ok(out)
    }

    /// Circular pattern of `n` instances (including the original) spread over `total` radians
    /// about `c`; a full turn spaces them evenly.
    pub fn pattern_curves_circular(&mut self, curves: &[Id], c: P, n: usize, total: f64) -> Result<Vec<Id>, String> {
        if !(2..=10000).contains(&n) {
            return Err("a circular pattern needs 2 to 10000 instances".into());
        }
        let step = if (total.abs() - TAU).abs() < 1e-9 { total / n as f64 } else { total / (n - 1) as f64 };
        let mut out = Vec::new();
        for k in 1..n {
            let a = step * k as f64;
            let (s, co) = a.sin_cos();
            out.extend(self.copy_curves(curves, &|p| {
                let v = sub(p, c);
                add(c, [v[0] * co - v[1] * s, v[0] * s + v[1] * co])
            })?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solve::SolveStatus;

    fn seg_area(sg: &Seg) -> f64 {
        match *sg {
            Seg::Line { a, b, .. } => cross(a, b) / 2.0,
            Seg::Arc { c, r, a0, a1, .. } => {
                0.5 * (r * r * (a1 - a0) + c[0] * r * (a1.sin() - a0.sin()) - c[1] * r * (a1.cos() - a0.cos()))
            }
            Seg::Circle { r, .. } => PI * r * r,
            Seg::Spline { ref n, .. } => n.sample(64).windows(2).map(|w| (w[0][0] * w[1][1] - w[0][1] * w[1][0]) / 2.0).sum(),
        }
    }
    fn loop_area(l: &crate::Loop) -> f64 {
        l.segs.iter().map(seg_area).sum::<f64>().abs()
    }
    /// Exact areas of the sketch's regions (outer minus holes).
    fn region_areas(s: &Sketch2d) -> Vec<f64> {
        s.regions().0.iter().map(|r| loop_area(&r.outer) - r.holes.iter().map(loop_area).sum::<f64>()).collect()
    }
    fn area(s: &Sketch2d) -> f64 {
        region_areas(s).iter().sum()
    }
    fn solves(s: &mut Sketch2d) -> bool {
        let mm = |t: &str, _a: bool| t.trim_end_matches(" mm").trim().parse::<f64>().map_err(|e| e.to_string());
        let rep = crate::solve::solve(s, &mm);
        !matches!(rep.status, SolveStatus::Conflicting | SolveStatus::InvalidDimension)
    }

    #[test]
    fn fillet_and_chamfer_corners() {
        let mut s = Sketch2d::default();
        let l = s.add_rectangle([0.0, 0.0], [20.0, 10.0]);
        let corner = match s.curve(l[0]).unwrap().geom { Geom::Line { b, .. } => b, _ => unreachable!() };
        s.fillet_corner(corner, 2.0, "2 mm").unwrap();
        let expect = 200.0 - (4.0 - PI);
        assert!((area(&s) - expect).abs() < 1e-9, "{}", area(&s));
        let c2 = match s.curve(l[2]).unwrap().geom { Geom::Line { b, .. } => b, _ => unreachable!() };
        s.chamfer_corner(c2, 3.0).unwrap();
        assert!((area(&s) - (expect - 4.5)).abs() < 1e-9);
        assert!(s.validate().is_ok());
        assert!(solves(&mut s));
        assert!((area(&s) - (expect - 4.5)).abs() < 1e-6, "after solve {}", area(&s));
    }

    #[test]
    fn slot_polygon_three_point_shapes() {
        let mut s = Sketch2d::default();
        s.add_slot([0.0, 0.0], [10.0, 0.0], 2.0).unwrap();
        assert!((area(&s) - (40.0 + PI * 4.0)).abs() < 1e-9, "{}", area(&s));
        let mut s = Sketch2d::default();
        s.add_regular_polygon([0.0, 0.0], 5.0, 6, false, 0.0).unwrap();
        // circumscribed hexagon about r=5: area 2·√3·r²
        assert!((area(&s) - 2.0 * 3f64.sqrt() * 25.0).abs() < 1e-9, "{}", area(&s));
        let mut s = Sketch2d::default();
        s.add_circle_3pt([1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]).unwrap();
        assert!((area(&s) - PI).abs() < 1e-9);
        let mut s = Sketch2d::default();
        let a = s.add_arc_3pt([1.0, 0.0], [0.0, -1.0], [-1.0, 0.0]).unwrap();
        // the arc must pass through (0,-1): it is the lower half
        let p = s.prim(a).unwrap();
        assert!(p.on([0.0, -1.0], 1e-9) && !p.on([0.0, 1.0], 1e-9));
        let mut s = Sketch2d::default();
        s.add_center_rectangle([5.0, 5.0], [8.0, 7.0]);
        assert!((area(&s) - 24.0).abs() < 1e-9);
        assert!(solves(&mut s));
    }

    #[test]
    fn trim_and_break() {
        // a plus sign: trimming the right arm of the horizontal leaves an L-free T
        let mut s = Sketch2d::default();
        let (h, ..) = s.add_line_xy([-10.0, 0.0], [10.0, 0.0]);
        let (v, ..) = s.add_line_xy([0.0, -10.0], [0.0, 10.0]);
        s.trim(h, [5.0, 0.0]).unwrap();
        assert!((s.line_len(h).unwrap() - 10.0).abs() < 1e-9);
        // trim the middle of a line crossed twice
        let (v2, ..) = s.add_line_xy([-5.0, -10.0], [-5.0, 10.0]);
        let (h2, ..) = s.add_line_xy([-20.0, 5.0], [20.0, 5.0]);
        let n = s.curves.len();
        s.trim(h2, [-2.0, 5.0]).unwrap();
        assert_eq!(s.curves.len(), n + 1);
        let _ = (v, v2);
        // circle crossed by a line: trimming the top leaves the lower arc
        let mut s = Sketch2d::default();
        let (c, _) = s.add_circle([0.0, 0.0], 5.0);
        s.add_line_xy([-10.0, 0.0], [10.0, 0.0]);
        s.trim(c, [0.0, 5.0]).unwrap();
        let p = s.prim(c).unwrap();
        assert!(p.on([0.0, -5.0], 1e-9) && !p.on([0.0, 5.0], 1e-9));
        // trimming the top half of the line too gives a closed half disc
        let l = s.curves.iter().find(|x| matches!(x.geom, Geom::Line { .. })).unwrap().id;
        s.trim(l, [8.0, 0.0]).unwrap();
        s.trim(l, [-8.0, 0.0]).unwrap();
        assert!((area(&s) - PI * 12.5).abs() < 1e-9, "{}", area(&s));
        // break a line crossed twice into three
        let mut s = Sketch2d::default();
        let (l, ..) = s.add_line_xy([0.0, 0.0], [30.0, 0.0]);
        s.add_line_xy([10.0, -1.0], [10.0, 1.0]);
        s.add_line_xy([20.0, -1.0], [20.0, 1.0]);
        assert_eq!(s.break_at_crossings(l).unwrap().len(), 3);
    }

    #[test]
    fn offset_mirror_pattern() {
        // offsetting a slot inward by 1 gives a slot of half-width 1
        let mut s = Sketch2d::default();
        let ids = s.add_slot([0.0, 0.0], [10.0, 0.0], 2.0).unwrap();
        let before = area(&s);
        let new = s.offset_curves(&ids, 1.0).unwrap();
        assert_eq!(new.len(), 4);
        let inner = 20.0 + PI;
        // the inner slot becomes a hole: the ring between them is the outer area minus it
        let regs = region_areas(&s);
        assert!(regs.iter().any(|a| (a - (before - inner)).abs() < 1e-6), "{regs:?}");
        // a square offset outward (negative for CCW) by 1 joins its corners sharply
        let mut s = Sketch2d::default();
        let sq = s.add_rectangle([0.0, 0.0], [10.0, 10.0]);
        let out = s.offset_curves(&sq, -1.0).unwrap();
        assert_eq!(out.len(), 4);
        let total = area(&s);
        assert!((total - 44.0).abs() < 1e-6, "ring between 12 and 10 squares: {total}");
        // mirror an arc+line about the y axis
        let mut s = Sketch2d::default();
        let (axis, ..) = s.add_line_xy([0.0, -10.0], [0.0, 10.0]);
        let arc = s.add_arc([5.0, 0.0], 2.0, 0.0, PI / 2.0);
        let m = s.mirror_curves(&[arc], axis).unwrap();
        let p = s.prim(m[0]).unwrap();
        assert!(p.on([-7.0, 0.0], 1e-9) && p.on([-5.0, 2.0], 1e-9) && !p.on([-3.0, 0.0], 1e-9));
        assert!(solves(&mut s));
        // patterns
        let mut s = Sketch2d::default();
        let (c, _) = s.add_circle([10.0, 0.0], 1.0);
        assert_eq!(s.pattern_curves_circular(&[c], [0.0, 0.0], 6, TAU).unwrap().len(), 5);
        assert_eq!(s.pattern_curves_rect(&[c], [5.0, 0.0], 3, [0.0, 5.0], 2).unwrap().len(), 5);
        assert!((area(&s) - 11.0 * PI).abs() < 1e-9);
    }
}

impl Sketch2d {
    /// AutoConstrain: adds the relations the drawing already nearly has (coincident ends,
    /// horizontal and vertical lines, tangent line-arc joins, equal radii, parallel and
    /// perpendicular lines), within `tol` mm and `tol_deg` degrees. Each is kept only if the
    /// solver confirms it removes a degree of freedom without conflict or redundancy, so the
    /// sketch is never over-constrained. Returns the added constraints (solved in place).
    pub fn auto_constrain(&mut self, eval: crate::solve::DimEval, tol: f64, tol_deg: f64) -> Vec<Id> {
        use crate::solve::{solve, SolveStatus};
        let tol = tol.max(1e-9);
        let ang = tol_deg.to_radians().max(1e-9);
        let base = solve(&mut self.clone(), eval);
        if matches!(base.status, SolveStatus::Conflicting | SolveStatus::InvalidDimension) {
            return Vec::new();
        }
        let has = |s: &Sketch2d, k: &Kind| s.constraints.iter().any(|c| &c.kind == k);
        let mut cands: Vec<Kind> = Vec::new();
        // coincident: curve end/centre points close together
        let mut owned: Vec<(Id, Id)> = Vec::new(); // (point, curve)
        let inner = self.inner_points();
        for c in &self.curves {
            for p in curve_points(&c.geom).into_iter().filter(|p| !inner.contains(p)) {
                owned.push((p, c.id));
            }
        }
        for i in 0..owned.len() {
            for j in i + 1..owned.len() {
                let ((p, cp), (q, cq)) = (owned[i], owned[j]);
                if p == q || cp == cq {
                    continue;
                }
                if let (Some(a), Some(b)) = (self.pos(p), self.pos(q))
                    && (a[0] - b[0]).hypot(a[1] - b[1]) < tol
                {
                    cands.push(Kind::Coincident(p, q));
                }
            }
        }
        let lines: Vec<(Id, P, P)> = self
            .curves
            .iter()
            .filter_map(|c| match c.geom {
                Geom::Line { a, b } => Some((c.id, self.pos(a)?, self.pos(b)?)),
                _ => None,
            })
            .collect();
        let dir = |a: P, b: P| (b[1] - a[1]).atan2(b[0] - a[0]);
        // the angle between two directions, folded to 0..90 degrees
        let fold = |t: f64| {
            let t = t.rem_euclid(PI);
            t.min(PI - t)
        };
        // tangent: a line whose end sits on an arc end, square to the radius there
        let rounds: Vec<(Id, P, f64, Vec<P>)> = self
            .curves
            .iter()
            .filter_map(|c| match c.geom {
                Geom::Circle { c: cc, r } => Some((c.id, self.pos(cc)?, r, vec![])),
                Geom::Arc { c: cc, a, b } => {
                    let (o, pa, pb) = (self.pos(cc)?, self.pos(a)?, self.pos(b)?);
                    Some((c.id, o, (pa[0] - o[0]).hypot(pa[1] - o[1]), vec![pa, pb]))
                }
                _ => None,
            })
            .collect();
        for &(l, a, b) in &lines {
            for (arc, o, r, ends) in &rounds {
                for e in ends {
                    for (p, q) in [(a, b), (b, a)] {
                        if (p[0] - e[0]).hypot(p[1] - e[1]) < tol {
                            let radial = dir(*o, p);
                            if (fold(dir(p, q) - radial) - PI / 2.0).abs() < ang && *r > tol {
                                cands.push(Kind::Tangent(l, *arc));
                            }
                        }
                    }
                }
            }
        }
        // after tangency, so a join keeps its tangent intent when a line is also level
        for &(l, a, b) in &lines {
            let t = dir(a, b);
            if fold(t) < ang {
                cands.push(Kind::Horizontal(l));
            } else if (fold(t) - PI / 2.0).abs() < ang {
                cands.push(Kind::Vertical(l));
            }
        }
        for i in 0..rounds.len() {
            for j in i + 1..rounds.len() {
                if (rounds[i].2 - rounds[j].2).abs() < tol {
                    cands.push(Kind::Equal(rounds[i].0, rounds[j].0));
                }
            }
        }
        for i in 0..lines.len() {
            for j in i + 1..lines.len() {
                let d = fold(dir(lines[i].1, lines[i].2) - dir(lines[j].1, lines[j].2));
                if d < ang {
                    cands.push(Kind::Parallel(lines[i].0, lines[j].0));
                } else if (d - PI / 2.0).abs() < ang {
                    cands.push(Kind::Perpendicular(lines[i].0, lines[j].0));
                }
            }
        }
        let mut added = Vec::new();
        let (mut dof, red) = (base.dof, base.redundant_equations);
        for k in cands.into_iter().take(400) {
            if has(self, &k) {
                continue;
            }
            let mut trial = self.clone();
            let id = trial.constrain(k);
            let rep = solve(&mut trial, eval);
            if rep.ok() && rep.dof < dof && rep.redundant_equations <= red && rep.max_residual < 1e-6 {
                dof = rep.dof;
                *self = trial;
                added.push(id);
            }
        }
        added
    }
}

#[cfg(test)]
mod auto_constrain_tests {
    use super::*;
    use crate::solve::{solve, SolveStatus};

    fn mm(t: &str, _: bool) -> Result<f64, String> {
        t.parse::<f64>().map_err(|e| e.to_string())
    }

    /// A hand-drawn, slightly crooked closed outline (four loose lines plus a tangent arc):
    /// AutoConstrain joins the ends, squares the lines and makes the arc tangent, leaving
    /// only position and size free; a second run adds nothing, and nothing conflicts.
    #[test]
    fn auto_constrain_cleans_up_a_rough_sketch() {
        let mut s = Sketch2d::default();
        // a loose rectangle-ish loop: ends 0.2 mm apart, lines 0.5 degree off
        s.add_line_xy([0.0, 0.0], [40.0, 0.3]);
        s.add_line_xy([40.1, 0.2], [40.2, 20.0]);
        s.add_line_xy([40.0, 20.1], [0.1, 19.8]);
        s.add_line_xy([0.0, 19.9], [-0.1, 0.1]);
        let before = solve(&mut s.clone(), &mm).dof;
        assert_eq!(before, 16);
        let added = s.auto_constrain(&mm, 0.5, 1.0);
        let rep = solve(&mut s, &mm);
        assert!(rep.ok(), "{rep:?}");
        assert_eq!(rep.redundant_equations, 0);
        // closed (4 coincidences) and squared (2 horizontal, 2 vertical): x, y, width, height
        assert_eq!(rep.status, SolveStatus::UnderConstrained(4), "{added:?}");
        assert!(s.auto_constrain(&mm, 0.5, 1.0).is_empty());
        // the loop is now exactly closed and square
        for c in &s.curves {
            if let Geom::Line { a, b } = c.geom {
                let (pa, pb) = (s.pos(a).unwrap(), s.pos(b).unwrap());
                assert!((pa[0] - pb[0]).abs() < 1e-7 || (pa[1] - pb[1]).abs() < 1e-7);
            }
        }

        // a line that runs into an arc end, nearly square to its radius, becomes tangent;
        // a far-off pair stays loose
        let mut t = Sketch2d::default();
        let arc = t.add_arc([0.0, 0.0], 10.0, 0.0, PI / 2.0);
        t.add_line_xy([0.05, 10.0], [-30.0, 10.3]);
        t.add_line_xy([50.0, 50.0], [60.0, 73.0]);
        let added = t.auto_constrain(&mm, 0.2, 1.0);
        let kinds: Vec<&Kind> = added.iter().map(|i| &t.constraint(*i).unwrap().kind).collect();
        assert!(kinds.iter().any(|k| matches!(k, Kind::Tangent(_, a) if *a == arc)), "{kinds:?}");
        assert!(kinds.iter().any(|k| matches!(k, Kind::Coincident(..))), "{kinds:?}");
        assert!(solve(&mut t, &mm).ok());
    }
}
