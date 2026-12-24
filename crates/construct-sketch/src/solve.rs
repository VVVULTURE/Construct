//! The sketch constraint solver.
//!
//! Variables are the coordinates of free points and the radii of circles. Every constraint
//! contributes residual equations measured in millimetres. Levenberg–Marquardt steps with a
//! finite-difference Jacobian drive the residuals to zero; because each step is a damped
//! minimum-norm correction, under-constrained geometry moves as little as possible from where
//! it was, which keeps dragging and dimension edits predictable. At the solution the rank of
//! the Jacobian gives the remaining degrees of freedom, its null space tells which points are
//! fully determined, and constraints left with residuals are reported as conflicting.

use crate::{Handle, Geom, Id, Kind, Sketch2d, dist, point_line_signed};
use nalgebra::{DMatrix, DVector};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Residual below which a constraint counts as satisfied, in millimetres.
pub const SOLVED_TOL: f64 = 1e-7;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SolveStatus {
    /// Every degree of freedom is fixed and every constraint holds.
    FullyConstrained,
    /// Constraints hold; this many degrees of freedom remain.
    UnderConstrained(usize),
    /// Some constraints could not all be satisfied together.
    Conflicting,
    /// A dimension's expression could not be evaluated.
    InvalidDimension,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolveReport {
    pub status: SolveStatus,
    pub dof: usize,
    /// Constraints whose equations are still violated after solving.
    pub conflicting: Vec<Id>,
    /// Count of equations that are consistent but add no information (over-definition).
    pub redundant_equations: usize,
    /// Dimensions whose value expression failed, with the message.
    pub dimension_errors: Vec<(Id, String)>,
    /// Points whose position is fully determined by the constraints.
    pub determined_points: BTreeSet<Id>,
    pub iterations: usize,
    pub max_residual: f64,
}

impl SolveReport {
    pub fn ok(&self) -> bool {
        matches!(
            self.status,
            SolveStatus::FullyConstrained | SolveStatus::UnderConstrained(_)
        )
    }
}

/// Evaluates a dimension's text into millimetres (lengths) or radians (`angle == true`).
pub type DimEval<'a> = &'a dyn Fn(&str, bool) -> Result<f64, String>;

struct Layout {
    /// point id -> (index of x, index of y) in the variable vector, None when fixed
    pt: HashMap<Id, Option<(usize, usize)>>,
    fixed: HashMap<Id, [f64; 2]>,
    radius: HashMap<Id, usize>,
    #[allow(dead_code)]
    n: usize,
}

impl Layout {
    fn new(s: &Sketch2d) -> (Layout, Vec<f64>) {
        let mut x = Vec::new();
        let mut pt = HashMap::new();
        let mut fixed = HashMap::new();
        for p in &s.points {
            if p.fixed {
                pt.insert(p.id, None);
                fixed.insert(p.id, [p.x, p.y]);
            } else {
                pt.insert(p.id, Some((x.len(), x.len() + 1)));
                x.push(p.x);
                x.push(p.y);
            }
        }
        let mut radius = HashMap::new();
        for c in &s.curves {
            if let Geom::Circle { r, .. } | Geom::Ellipse { rb: r, .. } | Geom::EllipseArc { rb: r, .. } = c.geom {
                radius.insert(c.id, x.len());
                x.push(r);
            }
        }
        let n = x.len();
        (
            Layout {
                pt,
                fixed,
                radius,
                n,
            },
            x,
        )
    }
    fn p(&self, x: &[f64], id: Id) -> [f64; 2] {
        match self.pt.get(&id) {
            Some(Some((i, j))) => [x[*i], x[*j]],
            _ => self.fixed.get(&id).copied().unwrap_or([0.0, 0.0]),
        }
    }
}

/// One residual function per constraint row.
#[allow(dead_code)]
struct System<'s> {
    s: &'s Sketch2d,
    lay: Layout,
    /// (constraint id or 0 for implicit arc rows, residual evaluator)
    rows: Vec<(Id, Row)>,
}

enum Row {
    Eq(Box<dyn Fn(&Layout, &[f64]) -> f64>),
}

impl<'s> System<'s> {
    fn eval(&self, x: &[f64]) -> DVector<f64> {
        DVector::from_iterator(
            self.rows.len(),
            self.rows.iter().map(|(_, Row::Eq(f))| f(&self.lay, x)),
        )
    }
}

fn line_pts(s: &Sketch2d, id: Id) -> Option<(Id, Id)> {
    match s.curve(id)?.geom {
        Geom::Line { a, b } => Some((a, b)),
        _ => None,
    }
}

macro_rules! row {
    ($rows:expr, $cid:expr, |$lay:ident, $x:ident| $body:expr) => {
        $rows.push((
            $cid,
            Row::Eq(Box::new(move |$lay: &Layout, $x: &[f64]| $body)),
        ))
    };
}

/// Two points this far apart; none at all is being in one place.
fn span(rows: &mut Vec<(Id, Row)>, cid: Id, a: Id, b: Id, v: f64) {
    if v == 0.0 {
        row!(rows, cid, |l, x| l.p(x, a)[0] - l.p(x, b)[0]);
        row!(rows, cid, |l, x| l.p(x, a)[1] - l.p(x, b)[1]);
    } else {
        row!(rows, cid, |l, x| dist(l.p(x, a), l.p(x, b)) - v);
    }
}

/// Centre point id and a closure giving the radius for circles and arcs.
fn round_of(s: &Sketch2d, id: Id) -> Option<(Id, Radius)> {
    match s.curve(id)?.geom {
        Geom::Circle { c, .. } => Some((c, Radius::Var(id))),
        Geom::Arc { c, a, .. } => Some((c, Radius::Arc(c, a))),
        _ => None,
    }
}

/// Centre and the end of the major radius, for an ellipse or part of one.
fn oval(s: &Sketch2d, id: Id) -> Option<(Id, Id)> {
    match s.curve(id)?.geom {
        Geom::Ellipse { c, a, .. } | Geom::EllipseArc { c, a, .. } => Some((c, a)),
        _ => None,
    }
}

/// The curve with its points and, for an ellipse, its minor radius where the solver has them.
fn shape(g: &Geom, id: Id, l: &Layout, x: &[f64]) -> Option<crate::spline::Nurbs2> {
    g.nurbs_with(&|i| Some(l.p(x, i)), l.radius.get(&id).map(|i| x[*i]))
}

#[derive(Clone, Copy)]
enum Radius {
    Var(Id),
    Arc(Id, Id),
}

impl Radius {
    fn get(self, lay: &Layout, x: &[f64]) -> f64 {
        match self {
            Radius::Var(id) => lay.radius.get(&id).map(|i| x[*i]).unwrap_or(0.0),
            Radius::Arc(c, a) => dist(lay.p(x, c), lay.p(x, a)),
        }
    }
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn norm(a: [f64; 2]) -> f64 {
    dot(a, a).sqrt()
}

fn build<'s>(s: &'s Sketch2d, dims: &BTreeMap<Id, f64>) -> Result<System<'s>, String> {
    let (lay, _) = Layout::new(s);
    let mut rows: Vec<(Id, Row)> = Vec::new();
    // Implicit: arc end points stay on the arc's circle, or its ellipse.
    for c in &s.curves {
        if let Geom::Arc { c: cc, a, b } = c.geom {
            row!(rows, 0, |l, x| dist(l.p(x, a), l.p(x, cc))
                - dist(l.p(x, b), l.p(x, cc)));
        }
        if let Geom::EllipseArc { from, to, .. } = c.geom {
            on_curve(s, &mut rows, 0, from, c.id);
            on_curve(s, &mut rows, 0, to, c.id);
        }
    }
    for con in &s.constraints {
        if !con.driving {
            continue;
        }
        let cid = con.id;
        let bad = |what: &str| format!("constraint {cid}: {what}");
        match con.kind.clone() {
            Kind::Coincident(p, q) => {
                // point–point, or point on curve when one side is a curve
                if s.point(p).is_some() && s.point(q).is_some() {
                    row!(rows, cid, |l, x| l.p(x, p)[0] - l.p(x, q)[0]);
                    row!(rows, cid, |l, x| l.p(x, p)[1] - l.p(x, q)[1]);
                } else {
                    let (pt, cv) = if s.point(p).is_some() { (p, q) } else { (q, p) };
                    on_curve(s, &mut rows, cid, pt, cv)
                        .ok_or_else(|| bad("coincident needs a point"))?;
                }
            }
            Kind::PointOnCurve(p, c) => {
                on_curve(s, &mut rows, cid, p, c)
                    .ok_or_else(|| bad("point on curve needs a point and a curve"))?;
            }
            Kind::Horizontal(l) => {
                let (a, b) = line_pts(s, l).ok_or_else(|| bad("horizontal needs a line"))?;
                row!(rows, cid, |lay, x| lay.p(x, a)[1] - lay.p(x, b)[1]);
            }
            Kind::Vertical(l) => {
                let (a, b) = line_pts(s, l).ok_or_else(|| bad("vertical needs a line"))?;
                row!(rows, cid, |lay, x| lay.p(x, a)[0] - lay.p(x, b)[0]);
            }
            Kind::HorizontalPoints(a, b) => row!(rows, cid, |l, x| l.p(x, a)[1] - l.p(x, b)[1]),
            Kind::VerticalPoints(a, b) => row!(rows, cid, |l, x| l.p(x, a)[0] - l.p(x, b)[0]),
            Kind::Parallel(l1, l2) | Kind::Perpendicular(l1, l2) => {
                let par = matches!(con.kind, Kind::Parallel(..));
                let (a1, b1) = line_pts(s, l1).ok_or_else(|| bad("needs lines"))?;
                let (a2, b2) = line_pts(s, l2).ok_or_else(|| bad("needs lines"))?;
                row!(rows, cid, |l, x| {
                    let d1 = sub(l.p(x, b1), l.p(x, a1));
                    let d2 = sub(l.p(x, b2), l.p(x, a2));
                    let n1 = norm(d1).max(1e-12);
                    // scaled to a length: the sideways deviation of l2 over its own length
                    if par {
                        cross(d1, d2) / n1
                    } else {
                        dot(d1, d2) / n1
                    }
                });
            }
            Kind::Tangent(c1, c2) => tangent(s, &mut rows, cid, c1, c2)
                .ok_or_else(|| bad("tangent needs a line and a circle/arc, two circles/arcs, a spline, conic or ellipse and one of those, or any two curves joined at an end"))?,
            Kind::Curvature(c1, c2) => curvature(s, &mut rows, cid, c1, c2)
                .ok_or_else(|| bad("curvature needs two curves joined at an end, at least one of them a spline or conic"))?,
            Kind::Equal(c1, c2) => {
                if let (Some((a1, b1)), Some((a2, b2))) = (line_pts(s, c1), line_pts(s, c2)) {
                    row!(rows, cid, |l, x| dist(l.p(x, a1), l.p(x, b1))
                        - dist(l.p(x, a2), l.p(x, b2)));
                } else if let (Some((_, r1)), Some((_, r2))) = (round_of(s, c1), round_of(s, c2)) {
                    row!(rows, cid, |l, x| r1.get(l, x) - r2.get(l, x));
                } else if let (Some((p1, a1)), Some((p2, a2))) = (oval(s, c1), oval(s, c2)) {
                    let (r1, r2) = (Radius::Var(c1), Radius::Var(c2));
                    row!(rows, cid, |l, x| r1.get(l, x) - r2.get(l, x));
                    // where they do not share it, or have it mirrored
                    let same = |p: Id, q: Id| p == q || s.constraints.iter().any(|k| matches!(k.kind, Kind::Symmetric(u, v, _) if (u == p && v == q) || (u == q && v == p)));
                    if !(same(p1, p2) && same(a1, a2)) {
                        row!(rows, cid, |l, x| dist(l.p(x, p1), l.p(x, a1)) - dist(l.p(x, p2), l.p(x, a2)));
                    }
                } else {
                    return Err(bad("equal needs two lines, two circles/arcs or two ellipses"));
                }
            }
            Kind::Concentric(c1, c2) => {
                let (p1, _) =
                    round_of(s, c1).ok_or_else(|| bad("concentric needs circles/arcs"))?;
                let (p2, _) =
                    round_of(s, c2).ok_or_else(|| bad("concentric needs circles/arcs"))?;
                row!(rows, cid, |l, x| l.p(x, p1)[0] - l.p(x, p2)[0]);
                row!(rows, cid, |l, x| l.p(x, p1)[1] - l.p(x, p2)[1]);
            }
            Kind::Midpoint(p, ln) => {
                let (a, b) =
                    line_pts(s, ln).ok_or_else(|| bad("midpoint needs a point and a line"))?;
                row!(rows, cid, |l, x| l.p(x, p)[0]
                    - 0.5 * (l.p(x, a)[0] + l.p(x, b)[0]));
                row!(rows, cid, |l, x| l.p(x, p)[1]
                    - 0.5 * (l.p(x, a)[1] + l.p(x, b)[1]));
            }
            Kind::Symmetric(p, q, ln) => {
                let (a, b) = line_pts(s, ln).ok_or_else(|| bad("symmetric needs a line"))?;
                row!(rows, cid, |l, x| {
                    let m = [
                        (l.p(x, p)[0] + l.p(x, q)[0]) / 2.0,
                        (l.p(x, p)[1] + l.p(x, q)[1]) / 2.0,
                    ];
                    point_line_signed(m, l.p(x, a), l.p(x, b))
                });
                row!(rows, cid, |l, x| {
                    let d = sub(l.p(x, b), l.p(x, a));
                    dot(sub(l.p(x, q), l.p(x, p)), d) / norm(d).max(1e-12)
                });
            }
            Kind::Distance { a, b, .. } => {
                span(&mut rows, cid, a, b, dims[&cid]);
            }
            Kind::HorizontalDistance { a, b, .. } => {
                let v = dims[&cid];
                let now = s.pos(a).zip(s.pos(b)).map(|(a, b)| b[0] - a[0]);
                rows.push((cid, Row::Eq(to_side(now, v, move |l, x| l.p(x, b)[0] - l.p(x, a)[0]))));
            }
            Kind::VerticalDistance { a, b, .. } => {
                let v = dims[&cid];
                let now = s.pos(a).zip(s.pos(b)).map(|(a, b)| b[1] - a[1]);
                rows.push((cid, Row::Eq(to_side(now, v, move |l, x| l.p(x, b)[1] - l.p(x, a)[1]))));
            }
            Kind::PointLineDistance { p, l: ln, .. } => {
                let (a, b) = line_pts(s, ln).ok_or_else(|| bad("distance to line needs a line"))?;
                let v = dims[&cid];
                let now = s.pos(p).zip(s.pos(a)).zip(s.pos(b)).map(|((p, a), b)| point_line_signed(p, a, b));
                rows.push((cid, Row::Eq(to_side(now, v, move |l, x| point_line_signed(l.p(x, p), l.p(x, a), l.p(x, b))))));
            }
            Kind::Length { l: ln, .. } => {
                let (a, b) = line_pts(s, ln).ok_or_else(|| bad("length needs a line"))?;
                span(&mut rows, cid, a, b, dims[&cid]);
            }
            Kind::Radius { c, .. } | Kind::Diameter { c, .. } => {
                let k = if matches!(con.kind, Kind::Diameter { .. }) {
                    2.0
                } else {
                    1.0
                };
                // of an ellipse, the minor one
                let r = round_of(s, c).map(|r| r.1).or(oval(s, c).map(|_| Radius::Var(c))).ok_or_else(|| bad("radius needs a circle, arc or ellipse"))?;
                let v = dims[&cid];
                row!(rows, cid, |l, x| k * r.get(l, x) - v);
            }
            Kind::Angle { l1, l2, .. } => {
                let (a1, b1) = line_pts(s, l1).ok_or_else(|| bad("angle needs lines"))?;
                let (a2, b2) = line_pts(s, l2).ok_or_else(|| bad("angle needs lines"))?;
                let v = dims[&cid];
                // measured to the side the second line is on now, so that nothing breaks off
                // where the lines are parallel
                let whole = (0.0..=std::f64::consts::PI + 1e-12).contains(&v);
                let turn = |a1: Option<[f64; 2]>, b1: Option<[f64; 2]>, a2: Option<[f64; 2]>, b2: Option<[f64; 2]>| Some(cross(sub(b1?, a1?), sub(b2?, a2?)));
                let side = if turn(s.pos(a1), s.pos(b1), s.pos(a2), s.pos(b2)).is_some_and(|t| t < 0.0) { -1.0 } else { 1.0 };
                row!(rows, cid, |l, x| {
                    let d1 = sub(l.p(x, b1), l.p(x, a1));
                    let d2 = sub(l.p(x, b2), l.p(x, a2));
                    let len = norm(d2);
                    // unsigned angle between the lines' directions, as a length at l2's scale
                    let ang = cross(d1, d2).atan2(dot(d1, d2));
                    let off = if whole {
                        let off = side * ang - v;
                        off - std::f64::consts::TAU * (off / std::f64::consts::TAU).round()
                    } else {
                        ang.abs() - v
                    };
                    off * len.max(1.0)
                });
            }
        }
    }
    Ok(System { s, lay, rows })
}

/// Whether a relation (not a dimension) holds as the sketch is now. One that cannot even be
/// asked, such as curvature between curves that are not joined, does not.
pub(crate) fn holds(s: &Sketch2d, kind: &Kind) -> bool {
    if kind.is_dimension() {
        return true;
    }
    let id = Id::MAX;
    let mut one = s.clone();
    // joints may be coincidences
    one.constraints.retain(|c| matches!(c.kind, Kind::Coincident(..)));
    one.constraints.push(crate::Constraint { id, kind: kind.clone(), driving: true });
    let (_, x) = Layout::new(&one);
    build(&one, &BTreeMap::new()).is_ok_and(|sys| sys.rows.iter().filter(|r| r.0 == id).all(|(_, Row::Eq(f))| f(&sys.lay, &x).abs() < 1e-6))
}

/// How far a distance to one side is from the value wanted, to whichever side it is now. At
/// nought, and for a value of nought, that has a corner in it, where no step looks better than
/// another and the freedom left is counted wrong; there one side is taken.
fn to_side(now: Option<f64>, value: f64, d: impl Fn(&Layout, &[f64]) -> f64 + 'static) -> Box<dyn Fn(&Layout, &[f64]) -> f64> {
    if value == 0.0 || now.is_some_and(|n| n.abs() < 1e-9) {
        Box::new(move |l, x| d(l, x) - value)
    } else {
        Box::new(move |l, x| d(l, x).abs() - value)
    }
}

fn on_curve(s: &Sketch2d, rows: &mut Vec<(Id, Row)>, cid: Id, p: Id, c: Id) -> Option<()> {
    s.point(p)?;
    match s.curve(c)?.geom {
        Geom::Line { a, b } => row!(rows, cid, |l, x| point_line_signed(
            l.p(x, p),
            l.p(x, a),
            l.p(x, b)
        )),
        Geom::Circle { c: cc, .. } => {
            let r = Radius::Var(c);
            row!(rows, cid, |l, x| dist(l.p(x, p), l.p(x, cc)) - r.get(l, x))
        }
        Geom::Arc { c: cc, a, .. } => row!(rows, cid, |l, x| dist(l.p(x, p), l.p(x, cc))
            - dist(l.p(x, a), l.p(x, cc))),
        Geom::Ellipse { c: cc, a, .. } | Geom::EllipseArc { c: cc, a, .. } => {
            // implicit ellipse equation in the ellipse's own frame, scaled to a length
            let rb = Radius::Var(c);
            row!(rows, cid, |l, x| {
                let (pc, pa, q) = (l.p(x, cc), l.p(x, a), l.p(x, p));
                let ra = dist(pa, pc).max(1e-9);
                let u = [(pa[0] - pc[0]) / ra, (pa[1] - pc[1]) / ra];
                let d = sub(q, pc);
                let (lx, ly) = (dot(d, u), cross(u, d));
                let b = rb.get(l, x).abs().max(1e-9);
                ((lx / ra).powi(2) + (ly / b).powi(2)).sqrt() * ra.min(b) - ra.min(b)
            })
        }
        // how far the point is to the side of the curve at the nearest place on it; past an
        // open end, how far from that end
        ref g => {
            let g = g.clone();
            row!(rows, cid, |l, x| {
                let Some(n) = g.nurbs_with(&|i| Some(l.p(x, i)), None) else { return 0.0 };
                let q = l.p(x, p);
                let (u, at) = crate::meet::nearest(&n, q);
                let (v, d) = (sub(q, at), n.eval_d(u).1);
                let past = !n.is_closed() && ((u == n.domain().0 && dot(v, d) < 0.0) || (u == n.domain().1 && dot(v, d) > 0.0));
                if past { norm(v) } else { cross(d, v) / norm(d).max(1e-12) }
            })
        }
    }
    Some(())
}

/// Whether two points are one, or held together.
fn joined(s: &Sketch2d, p: Id, q: Id) -> bool {
    p == q || s.constraints.iter().any(|k| matches!(k.kind, Kind::Coincident(u, v) if (u == p && v == q) || (u == q && v == p)))
}

/// The ends at which two open curves are joined: of each, whether it is its last point.
pub fn joint(s: &Sketch2d, c1: Id, c2: Id) -> Option<(bool, bool)> {
    let ((a, b), (c, d)) = (s.curve(c1)?.geom.ends()?, s.curve(c2)?.geom.ends()?);
    [(a, c, false, false), (a, d, false, true), (b, c, true, false), (b, d, true, true)].into_iter().find(|j| joined(s, j.0, j.1)).map(|j| (j.2, j.3))
}

/// Which way a curve runs at its first or last point.
fn heading((g, id): (&Geom, Id), last: bool) -> Box<dyn Fn(&Layout, &[f64]) -> [f64; 2]> {
    match g.clone() {
        Geom::Line { a, b } => Box::new(move |l, x| sub(l.p(x, b), l.p(x, a))),
        Geom::Arc { c, a, b } => Box::new(move |l, x| {
            let r = sub(l.p(x, if last { b } else { a }), l.p(x, c));
            [-r[1], r[0]]
        }),
        g => Box::new(move |l, x| {
            let Some(n) = shape(&g, id, l, x) else { return [0.0; 2] };
            let end = if last { n.ctrl[n.ctrl.len() - 1] } else { n.ctrl[0] };
            let beside = |c: &&[f64; 2]| dist(**c, end) > 1e-9;
            match if last { n.ctrl.iter().rev().find(beside) } else { n.ctrl.iter().find(beside) } {
                Some(q) => if last { sub(end, *q) } else { sub(*q, end) },
                None => [0.0; 2],
            }
        }),
    }
}

/// The second curve carries on from the first where they are joined, without a turn.
fn no_turn(rows: &mut Vec<(Id, Row)>, cid: Id, (g1, last1): ((&Geom, Id), bool), (g2, last2): ((&Geom, Id), bool)) {
    let (h1, h2) = (heading(g1, last1), heading(g2, last2));
    row!(rows, cid, |l, x| {
        // the turn from coming in along one to going out along the other: nought only
        // where the second carries on from the first, not where it doubles back
        let (u, v) = (h1(l, x), h2(l, x));
        let way = if last1 == last2 { -1.0 } else { 1.0 };
        (way * cross(u, v)).atan2(way * dot(u, v))
    });
}

/// Tangent at the joined end and as sharply curved there on both sides.
fn curvature(s: &Sketch2d, rows: &mut Vec<(Id, Row)>, cid: Id, c1: Id, c2: Id) -> Option<()> {
    let (g1, g2) = (&s.curve(c1)?.geom, &s.curve(c2)?.geom);
    let stiff = |g: &Geom| matches!(g, Geom::Line { .. } | Geom::Arc { .. });
    let (last1, last2) = joint(s, c1, c2)?;
    if stiff(g1) && stiff(g2) {
        return None;
    }
    no_turn(rows, cid, ((g1, c1), last1), ((g2, c2), last2));
    // how sharply it bends, running through the joint from the first curve to the second
    let bend = |g: &Geom, id: Id, last: bool, on: bool| -> Box<dyn Fn(&Layout, &[f64]) -> f64> {
        let way = if on { 1.0 } else { -1.0 };
        match g.clone() {
            Geom::Line { .. } => Box::new(|_, _| 0.0),
            Geom::Arc { c, a, .. } => Box::new(move |l, x| way / dist(l.p(x, c), l.p(x, a)).max(1e-9)),
            g => Box::new(move |l, x| shape(&g, id, l, x).map_or(0.0, |n| way * n.end_curvature(last))),
        }
    };
    let (b1, b2) = (bend(g1, c1, last1, last1), bend(g2, c2, last2, !last2));
    // as a length: how far to the side of the tangent that puts the next control point
    let (lay, x0) = Layout::new(s);
    let handle = |g: &Geom, last: bool| {
        let n = if stiff(g) { None } else { g.nurbs_with(&|i| Some(lay.p(&x0, i)), None) }?;
        let m = n.ctrl.len();
        Some(if last { dist(n.ctrl[m - 1], n.ctrl[m - 2]) } else { dist(n.ctrl[0], n.ctrl[1]) }.max(1e-3))
    };
    let size = match (handle(g1, last1), handle(g2, last2)) {
        (Some(a), Some(b)) => a * b,
        (Some(a), None) | (None, Some(a)) => a * a,
        _ => return None,
    };
    row!(rows, cid, |l, x| (b1(l, x) - b2(l, x)) * size);
    Some(())
}

fn tangent(s: &Sketch2d, rows: &mut Vec<(Id, Row)>, cid: Id, c1: Id, c2: Id) -> Option<()> {
    let (g1, g2) = (&s.curve(c1)?.geom, &s.curve(c2)?.geom);
    let plain = |g: &Geom| matches!(g, Geom::Line { .. } | Geom::Circle { .. } | Geom::Arc { .. });
    if !(plain(g1) && plain(g2)) {
        if let Some((last1, last2)) = joint(s, c1, c2) {
            no_turn(rows, cid, ((g1, c1), last1), ((g2, c2), last2));
            return Some(());
        }
        let (bent, other) = match (plain(g1), plain(g2)) {
            (false, true) => (c1, c2),
            (true, false) => (c2, c1),
            _ => {
                let (g1, g2) = (g1.clone(), g2.clone());
                row!(rows, cid, |l, x| {
                    match (shape(&g1, c1, l, x), shape(&g2, c2, l, x)) {
                        (Some(a), Some(b)) => crate::meet::alongside(&a, &b).0,
                        _ => 0.0,
                    }
                });
                return Some(());
            }
        };
        let g = s.curve(bent)?.geom.clone();
        let (line, round) = (line_pts(s, other), round_of(s, other));
        row!(rows, cid, |l, x| {
            let Some(n) = shape(&g, bent, l, x) else { return 0.0 };
            // how far a place is to one side of the line, or outside the circle
            let off = |q: [f64; 2]| match (line, round) {
                (Some((a, b)), _) => {
                    let (a, b) = (l.p(x, a), l.p(x, b));
                    let d = sub(b, a);
                    let k = norm(d).max(1e-12);
                    (cross(d, sub(q, a)) / k, [-d[1] / k, d[0] / k])
                }
                (_, Some((c, r))) => {
                    let d = sub(q, l.p(x, c));
                    let k = norm(d).max(1e-12);
                    (k - r.get(l, x), [d[0] / k, d[1] / k])
                }
                _ => (0.0, [0.0; 2]),
            };
            crate::meet::touching(&n, off).unwrap_or_else(|| {
                // nowhere alongside yet: turn the end that is nearest to it towards it
                let (lo, hi) = n.domain();
                let end = |u: f64| {
                    let (q, d) = n.eval_d(u);
                    let (far, w) = off(q);
                    let lean = dot(w, d) / norm(d).max(1e-12);
                    (lean.abs(), lean * dist(n.eval(lo), n.eval(hi)) + lean.signum() * far.abs())
                };
                let (a, b) = (end(lo), end(hi));
                if a.0 < b.0 { a.1 } else { b.1 }
            })
        });
        return Some(());
    }
    let lay0 = Layout::new(s);
    let x0 = lay0.1;
    let lay0 = lay0.0;
    match (
        line_pts(s, c1),
        line_pts(s, c2),
        round_of(s, c1),
        round_of(s, c2),
    ) {
        (Some((a, b)), None, None, Some((cc, r))) | (None, Some((a, b)), Some((cc, r)), None) => {
            // where the line ends on the arc's end, tangency is "square to the radius there":
            // the distance form has zero slope at that touch point and would look redundant
            let arc = if line_pts(s, c1).is_some() { c2 } else { c1 };
            let end = match s.curve(arc).map(|c| &c.geom) {
                Some(Geom::Arc { a: ea, b: eb, .. }) => [(a, b, *ea), (a, b, *eb), (b, a, *ea), (b, a, *eb)]
                    .into_iter()
                    .find(|(p, _, e)| joined(s, *p, *e))
                    .map(|(p, q, _)| (p, q)),
                _ => None,
            };
            if let Some((p, q)) = end {
                row!(rows, cid, |l, x| {
                    let (pp, pq, pc) = (l.p(x, p), l.p(x, q), l.p(x, cc));
                    let (u, w) = ([pq[0] - pp[0], pq[1] - pp[1]], [pp[0] - pc[0], pp[1] - pc[1]]);
                    (u[0] * w[0] + u[1] * w[1]) / (u[0].hypot(u[1]).max(1e-12))
                });
                return Some(());
            }
            row!(rows, cid, |l, x| point_line_signed(
                l.p(x, cc),
                l.p(x, a),
                l.p(x, b)
            )
            .abs()
                - r.get(l, x));
        }
        (None, None, Some((p1, r1)), Some((p2, r2))) => {
            // internal or external tangency, chosen from the current configuration
            let d = dist(lay0.p(&x0, p1), lay0.p(&x0, p2));
            let internal = d < r1.get(&lay0, &x0).max(r2.get(&lay0, &x0));
            row!(rows, cid, |l, x| {
                let d = dist(l.p(x, p1), l.p(x, p2));
                if internal {
                    d - (r1.get(l, x) - r2.get(l, x)).abs()
                } else {
                    d - (r1.get(l, x) + r2.get(l, x))
                }
            });
        }
        _ => return None,
    }
    Some(())
}

fn jacobian(sys: &System, x: &[f64], r0: &DVector<f64>) -> DMatrix<f64> {
    let m = sys.rows.len();
    let n = x.len();
    let mut j = DMatrix::zeros(m, n);
    let mut xp = x.to_vec();
    for k in 0..n {
        let h = 1e-7 * x[k].abs().max(1.0);
        let old = xp[k];
        xp[k] = old + h;
        let rp = sys.eval(&xp);
        xp[k] = old - h;
        let rm = sys.eval(&xp);
        xp[k] = old;
        for i in 0..m {
            let d = (rp[i] - rm[i]) / (2.0 * h);
            j[(i, k)] = if d.is_finite() { d } else { 0.0 };
        }
    }
    let _ = r0;
    j
}

/// Levenberg–Marquardt on residuals `f`, starting at `x`. Returns iterations used.
fn lm(
    f: &dyn Fn(&[f64]) -> DVector<f64>,
    jac: &dyn Fn(&[f64], &DVector<f64>) -> DMatrix<f64>,
    x: &mut Vec<f64>,
    tol: f64,
) -> usize {
    let mut r = f(x);
    let mut cost = r.norm_squared();
    let mut lambda = 1e-6;
    let n = x.len();
    for it in 0..300 {
        if r.amax() < tol || n == 0 {
            return it;
        }
        let j = jac(x, &r);
        let jt = j.transpose();
        let a = &jt * &j;
        let g = &jt * &r;
        let mut accepted = false;
        while lambda < 1e14 {
            let mut m = a.clone();
            for i in 0..n {
                m[(i, i)] += lambda;
            }
            let step = match m.cholesky() {
                Some(ch) => ch.solve(&(-&g)),
                None => {
                    lambda *= 10.0;
                    continue;
                }
            };
            let xn: Vec<f64> = x.iter().zip(step.iter()).map(|(a, b)| a + b).collect();
            let rn = f(&xn);
            let cn = rn.norm_squared();
            if cn.is_finite() && cn < cost {
                *x = xn;
                r = rn;
                cost = cn;
                lambda = (lambda / 4.0).max(1e-12);
                accepted = true;
                break;
            }
            lambda *= 8.0;
        }
        if !accepted {
            return it;
        }
    }
    300
}

/// Evaluates each driving dimension's expression.
fn eval_dims(s: &Sketch2d, eval: DimEval) -> (BTreeMap<Id, f64>, Vec<(Id, String)>) {
    let mut vals = BTreeMap::new();
    let mut errs = Vec::new();
    for c in &s.constraints {
        if let Some(t) = c.kind.value_text() {
            if !c.driving {
                continue;
            }
            match eval(t, c.kind.is_angle()) {
                Ok(v) if v.is_finite() && (c.kind.is_angle() || v >= 0.0) => {
                    vals.insert(c.id, v);
                }
                Ok(v) => errs.push((c.id, format!("value {v} is not allowed here"))),
                Err(e) => errs.push((c.id, e)),
            }
        }
    }
    (vals, errs)
}

/// Solves the sketch in place.
pub fn solve(s: &mut Sketch2d, eval: DimEval) -> SolveReport {
    solve_carrying(s, eval, None)
}

/// Solves while pulling point `drag` toward `target` as closely as the constraints allow.
pub fn solve_drag(s: &mut Sketch2d, eval: DimEval, drag: Id, target: [f64; 2]) -> SolveReport {
    solve_carrying(s, eval, Some((drag, target)))
}

/// Solves, and takes the handles of splines along with the points they are at: a point that
/// moves keeps the direction and length of its handle wherever nothing else holds that.
fn solve_carrying(s: &mut Sketch2d, eval: DimEval, drag: Option<(Id, [f64; 2])>) -> SolveReport {
    let mut handles: Vec<(Handle, [f64; 2], [f64; 2])> = Vec::new();
    for c in &s.curves {
        if let Geom::Spline { handles: hs, .. } = &c.geom {
            handles.extend(hs.iter().filter_map(|h| Some((*h, s.pos(h.at)?, s.pos(h.tip)?))));
        }
    }
    let report = solve_inner(s, eval, drag);
    if handles.is_empty() || !report.ok() {
        return report;
    }
    let mut carried = s.clone();
    let mut any = false;
    for (h, at, tip) in handles {
        let (Some(now), Some(p)) = (s.pos(h.at), carried.point_mut(h.tip)) else { continue };
        let to = [tip[0] + now[0] - at[0], tip[1] + now[1] - at[1]];
        if dist(now, at) > 1e-9 && !p.fixed && drag.is_none_or(|d| d.0 != h.tip) && dist([p.x, p.y], to) > 1e-9 {
            (p.x, p.y) = (to[0], to[1]);
            any = true;
        }
    }
    if any {
        let again = solve_inner(&mut carried, eval, None);
        if again.ok() {
            *s = carried;
            return again;
        }
    }
    report
}

fn solve_inner(s: &mut Sketch2d, eval: DimEval, drag: Option<(Id, [f64; 2])>) -> SolveReport {
    let (dims, dimension_errors) = eval_dims(s, eval);
    // A dimension that failed to evaluate is left out; the rest still solve.
    let mut work = s.clone();
    for (id, _) in &dimension_errors {
        if let Some(c) = work.constraints.iter_mut().find(|c| c.id == *id) {
            c.driving = false;
        }
    }
    let sys = match build(&work, &dims) {
        Ok(sys) => sys,
        Err(msg) => {
            return SolveReport {
                status: SolveStatus::InvalidDimension,
                dof: 0,
                conflicting: vec![],
                redundant_equations: 0,
                dimension_errors: vec![(0, msg)],
                determined_points: BTreeSet::new(),
                iterations: 0,
                max_residual: f64::INFINITY,
            };
        }
    };
    let (_, mut x) = Layout::new(&work);
    // two points in one place have no direction to part in: give them one
    for c in work.constraints.iter().filter(|c| c.driving && dims.get(&c.id).is_some_and(|v| *v > 0.0)) {
        let ends = match c.kind {
            Kind::Distance { a, b, .. } => Some((a, b)),
            Kind::Length { l, .. } => line_pts(&work, l),
            _ => None,
        };
        if let Some((a, b)) = ends
            && dist(sys.lay.p(&x, a), sys.lay.p(&x, b)) < 1e-9
        {
            for (p, by) in [(b, 1e-3), (a, -1e-3)] {
                if let Some(Some((i, _))) = sys.lay.pt.get(&p) {
                    x[*i] += by;
                    break;
                }
            }
        }
    }
    let f = |x: &[f64]| sys.eval(x);
    let jac = |x: &[f64], r: &DVector<f64>| jacobian(&sys, x, r);
    let mut iterations = 0;
    if let Some((pid, target)) = drag
        && let Some(Some((ix, iy))) = sys.lay.pt.get(&pid).copied()
    {
        // Soft pull: hard rows plus weighted rows toward the target.
        let w = 0.5;
        let fd = |x: &[f64]| {
            let r = sys.eval(x);
            let mut v = r.as_slice().to_vec();
            v.push(w * (x[ix] - target[0]));
            v.push(w * (x[iy] - target[1]));
            DVector::from_vec(v)
        };
        let jd = |x: &[f64], _r: &DVector<f64>| {
            let r0 = sys.eval(x);
            let j = jacobian(&sys, x, &r0);
            let mut jj = DMatrix::zeros(j.nrows() + 2, j.ncols());
            jj.rows_mut(0, j.nrows()).copy_from(&j);
            jj[(j.nrows(), ix)] = w;
            jj[(j.nrows() + 1, iy)] = w;
            jj
        };
        iterations += lm(&fd, &jd, &mut x, 1e-12);
    }
    // Curvature joins get their directions right first: both at once can throw a gentle curve
    // into a hairpin, for the curvature means little before the direction is there.
    if drag.is_none() {
        let mut bends: Vec<usize> = vec![];
        for c in s.constraints.iter().filter(|c| matches!(c.kind, Kind::Curvature(..))) {
            bends.extend(sys.rows.iter().rposition(|(id, _)| *id == c.id));
        }
        if !bends.is_empty() {
            let fd = |x: &[f64]| { let mut r = f(x); bends.iter().for_each(|i| r[*i] = 0.0); r };
            let jd = |x: &[f64], r: &DVector<f64>| { let mut j = jac(x, r); bends.iter().for_each(|i| j.row_mut(*i).fill(0.0)); j };
            iterations += lm(&fd, &jd, &mut x, 1e-9);
        }
    }
    iterations += lm(&f, &jac, &mut x, 1e-11);
    let r = f(&x);
    let max_residual = if r.is_empty() { 0.0 } else { r.amax() };

    // Write back.
    for p in s.points.iter_mut() {
        if let Some(Some((i, j))) = sys.lay.pt.get(&p.id) {
            p.x = x[*i];
            p.y = x[*j];
        }
    }
    for c in s.curves.iter_mut() {
        if let Geom::Circle { r, .. } | Geom::Ellipse { rb: r, .. } | Geom::EllipseArc { rb: r, .. } = &mut c.geom
            && let Some(i) = sys.lay.radius.get(&c.id)
        {
            *r = x[*i].abs();
        }
    }

    // Diagnostics at the solution.
    let mut conflicting: Vec<Id> = Vec::new();
    for (i, (cid, _)) in sys.rows.iter().enumerate() {
        if r[i].abs() > SOLVED_TOL && *cid != 0 && !conflicting.contains(cid) {
            conflicting.push(*cid);
        }
    }
    let n = x.len();
    let (rank, null) = if sys.rows.is_empty() || n == 0 {
        (0, DMatrix::identity(n, n))
    } else {
        let j = jacobian(&sys, &x, &r);
        rank_and_null(&j)
    };
    let dof = n - rank;
    let redundant_equations = sys.rows.len().saturating_sub(rank);
    let mut determined_points = BTreeSet::new();
    for p in &s.points {
        match sys.lay.pt.get(&p.id) {
            Some(None) => {
                determined_points.insert(p.id);
            }
            Some(Some((i, j))) => {
                let free = (0..null.ncols())
                    .any(|k| null[(*i, k)].abs() > 1e-6 || null[(*j, k)].abs() > 1e-6);
                if !free {
                    determined_points.insert(p.id);
                }
            }
            None => {}
        }
    }
    let status = if !dimension_errors.is_empty() {
        SolveStatus::InvalidDimension
    } else if !conflicting.is_empty() {
        SolveStatus::Conflicting
    } else if dof == 0 {
        SolveStatus::FullyConstrained
    } else {
        SolveStatus::UnderConstrained(dof)
    };
    SolveReport {
        status,
        dof,
        conflicting,
        redundant_equations,
        dimension_errors,
        determined_points,
        iterations,
        max_residual,
    }
}

/// Numerical rank of `j` and an orthonormal basis of its null space (as columns).
fn rank_and_null(j: &DMatrix<f64>) -> (usize, DMatrix<f64>) {
    let n = j.ncols();
    // SVD of JᵀJ (n×n) is cheaper when there are more rows than columns and gives the same
    // right singular vectors.
    let a = j.transpose() * j;
    let svd = a.svd(false, true);
    let vt = svd.v_t.expect("requested V");
    let sv = &svd.singular_values;
    let smax = sv.iter().cloned().fold(0.0f64, f64::max);
    // singular values of JᵀJ are squares of J's
    let tol = (smax * 1e-16).max(1e-18) * 1e6;
    let mut null_cols = Vec::new();
    let mut rank = 0;
    for k in 0..sv.len() {
        if sv[k] > tol {
            rank += 1;
        } else {
            null_cols.push(vt.row(k).transpose());
        }
    }
    let null = if null_cols.is_empty() {
        DMatrix::zeros(n, 0)
    } else {
        DMatrix::from_columns(&null_cols)
    };
    (rank, null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind::*;

    fn mm(t: &str, angle: bool) -> Result<f64, String> {
        let t = t.trim();
        if angle {
            t.trim_end_matches("deg")
                .trim()
                .parse::<f64>()
                .map(|v| v.to_radians())
                .map_err(|e| e.to_string())
        } else {
            t.trim_end_matches("mm")
                .trim()
                .parse::<f64>()
                .map_err(|e| e.to_string())
        }
    }

    #[test]
    fn rectangle_fully_constrained() {
        let mut s = Sketch2d::default();
        let l = s.add_rectangle([1.0, 1.0], [9.0, 6.0]);
        let (a, _) = line_pts(&s, l[0]).unwrap();
        s.point_mut(a).unwrap().fixed = true;
        s.constrain(Length {
            l: l[0],
            value: "40 mm".into(),
        });
        s.constrain(Length {
            l: l[1],
            value: "25".into(),
        });
        let rep = solve(&mut s, &mm);
        assert_eq!(rep.status, SolveStatus::FullyConstrained, "{rep:?}");
        let (_, b) = line_pts(&s, l[1]).unwrap();
        let pb = s.pos(b).unwrap();
        assert!(
            (pb[0] - 41.0).abs() < 1e-8 && (pb[1] - 26.0).abs() < 1e-8,
            "{pb:?}"
        );
        assert_eq!(rep.determined_points.len(), 4);
    }

    #[test]
    fn under_constrained_reports_dof() {
        let mut s = Sketch2d::default();
        let l = s.add_rectangle([0.0, 0.0], [10.0, 5.0]);
        let rep = solve(&mut s, &mm);
        // 4 points × 2 = 8 vars, 4 constraints → 4 DOF (x, y, width, height)
        assert_eq!(rep.status, SolveStatus::UnderConstrained(4));
        s.constrain(Length {
            l: l[0],
            value: "10".into(),
        });
        assert_eq!(solve(&mut s, &mm).dof, 3);
    }

    #[test]
    fn conflicting_constraints_are_named() {
        let mut s = Sketch2d::default();
        let (l, a, _) = s.add_line_xy([0.0, 0.0], [10.0, 3.0]);
        s.point_mut(a).unwrap().fixed = true;
        s.constrain(Horizontal(l));
        s.constrain(Vertical(l));
        let len = s.constrain(Length {
            l,
            value: "10".into(),
        });
        let rep = solve(&mut s, &mm);
        assert_eq!(rep.status, SolveStatus::Conflicting);
        assert!(!rep.conflicting.is_empty());
        let _ = len;
    }

    #[test]
    fn triangle_by_distances_and_angle() {
        let mut s = Sketch2d::default();
        let ls = s.add_polygon(&[[0.0, 0.0], [3.5, 0.2], [0.3, 3.0]]);
        let (p0, p1) = line_pts(&s, ls[0]).unwrap();
        s.point_mut(p0).unwrap().fixed = true;
        s.constrain(Horizontal(ls[0]));
        s.constrain(Length {
            l: ls[0],
            value: "3".into(),
        });
        s.constrain(Length {
            l: ls[1],
            value: "5".into(),
        });
        s.constrain(Angle {
            l1: ls[0],
            l2: ls[2],
            value: "90 deg".into(),
        });
        let rep = solve(&mut s, &mm);
        assert_eq!(rep.status, SolveStatus::FullyConstrained, "{rep:?}");
        let (_, p2) = line_pts(&s, ls[1]).unwrap();
        let q = s.pos(p2).unwrap();
        assert!(
            (q[0] - 0.0).abs() < 1e-7 && (q[1] - 4.0).abs() < 1e-7,
            "{q:?} {:?}",
            s.pos(p1)
        );
    }

    #[test]
    fn circle_tangent_to_line_and_radius() {
        let mut s = Sketch2d::default();
        let (l, a, b) = s.add_line_xy([0.0, 0.0], [20.0, 0.0]);
        s.point_mut(a).unwrap().fixed = true;
        s.point_mut(b).unwrap().fixed = true;
        let (c, pc) = s.add_circle([10.0, 7.0], 3.0);
        s.point_mut(pc).unwrap().fixed = true;
        s.constrain(Tangent(l, c));
        let rep = solve(&mut s, &mm);
        assert!(rep.ok(), "{rep:?}");
        let Geom::Circle { r, .. } = s.curve(c).unwrap().geom else {
            panic!()
        };
        assert!((r - 7.0).abs() < 1e-8);
        assert_eq!(rep.status, SolveStatus::FullyConstrained);
    }

    #[test]
    fn arc_endpoints_stay_on_circle_and_symmetry() {
        let mut s = Sketch2d::default();
        let arc = s.add_arc([0.0, 0.0], 10.0, 0.0, 1.5);
        s.constrain(crate::Kind::Radius {
            c: arc,
            value: "12".into(),
        });
        let rep = solve(&mut s, &mm);
        assert!(rep.ok(), "{rep:?}");
        let Geom::Arc { c, a, b } = s.curve(arc).unwrap().geom else {
            panic!()
        };
        let (pc, pa, pb) = (s.pos(c).unwrap(), s.pos(a).unwrap(), s.pos(b).unwrap());
        assert!((dist(pc, pa) - 12.0).abs() < 1e-8 && (dist(pc, pb) - 12.0).abs() < 1e-8);

        let mut s = Sketch2d::default();
        let (ax, a0, a1) = s.add_line_xy([0.0, -5.0], [0.0, 5.0]);
        s.point_mut(a0).unwrap().fixed = true;
        s.point_mut(a1).unwrap().fixed = true;
        let p = s.add_point(3.0, 1.0);
        let q = s.add_point(-2.0, 1.5);
        s.point_mut(p).unwrap().fixed = true;
        s.constrain(Symmetric(p, q, ax));
        assert!(solve(&mut s, &mm).ok());
        let qq = s.pos(q).unwrap();
        assert!((qq[0] + 3.0).abs() < 1e-8 && (qq[1] - 1.0).abs() < 1e-8);
    }

    #[test]
    fn dimension_edit_resolves_and_keeps_topology() {
        let mut s = Sketch2d::default();
        let l = s.add_rectangle([0.0, 0.0], [10.0, 10.0]);
        let (a, _) = line_pts(&s, l[0]).unwrap();
        s.point_mut(a).unwrap().fixed = true;
        let w = s.constrain(Length {
            l: l[0],
            value: "10".into(),
        });
        s.constrain(Length {
            l: l[1],
            value: "10".into(),
        });
        solve(&mut s, &mm);
        if let Some(c) = s.constraints.iter_mut().find(|c| c.id == w) {
            *c.kind.value_text_mut().unwrap() = "55".into();
        }
        let rep = solve(&mut s, &mm);
        assert_eq!(rep.status, SolveStatus::FullyConstrained);
        let (_, b) = line_pts(&s, l[0]).unwrap();
        assert!((s.pos(b).unwrap()[0] - 55.0).abs() < 1e-8);
    }

    #[test]
    fn bad_dimension_expression_is_reported_not_fatal() {
        let mut s = Sketch2d::default();
        let (l, _, _) = s.add_line_xy([0.0, 0.0], [10.0, 0.0]);
        s.constrain(Length {
            l,
            value: "oops".into(),
        });
        let rep = solve(&mut s, &mm);
        assert_eq!(rep.status, SolveStatus::InvalidDimension);
        assert_eq!(rep.dimension_errors.len(), 1);
    }

    /// The handle of a spline goes where its point goes, is a point like any other to
    /// constraints, and goes away without the spline.
    #[test]
    fn handles_follow_their_points() {
        let mut s = Sketch2d::default();
        let (c, p) = s.add_spline(&[[0.0, 0.0], [20.0, 10.0], [40.0, 0.0], [60.0, 5.0]], false);
        let before = s.nurbs(c).unwrap();
        let tip = s.add_handle(c, p[1]).unwrap();
        assert!(s.add_handle(c, p[1]).is_err() && s.add_handle(c, tip).is_err());
        let after = s.nurbs(c).unwrap();
        assert!((0..=50).all(|k| dist(before.eval(k as f64 / 50.0), after.eval(k as f64 / 50.0)) < 1e-9));
        let way = |s: &Sketch2d| { let (a, b) = (s.pos(p[1]).unwrap(), s.pos(tip).unwrap()); [b[0] - a[0], b[1] - a[1]] };
        let was = way(&s);
        assert!(solve_drag(&mut s, &mm, p[1], [25.0, 18.0]).ok());
        assert!(dist(s.pos(p[1]).unwrap(), [25.0, 18.0]) < 1e-3 && dist(way(&s), was) < 1e-6, "{:?}", way(&s));
        // the end itself is dragged alone
        assert!(solve_drag(&mut s, &mm, tip, [35.0, 28.0]).ok());
        assert!(dist(s.pos(p[1]).unwrap(), [25.0, 18.0]) < 1e-3 && dist(way(&s), [10.0, 10.0]) < 1e-2);
        // a line on the handle takes a direction, and the curve with it
        let l = s.add_line(p[1], tip);
        s.constrain(Horizontal(l));
        assert!(solve(&mut s, &mm).ok());
        assert!(way(&s)[1].abs() < 1e-6);
        let n = s.nurbs(c).unwrap();
        let at = s.pos(p[1]).unwrap();
        let near = (0..=20000).map(|k| k as f64 / 20000.0).min_by(|a, b| dist(n.eval(*a), at).total_cmp(&dist(n.eval(*b), at))).unwrap();
        let d = n.eval_d(near).1;
        assert!((d[1] / d[0]).abs() < 1e-2, "{d:?}");
        s.constrain(Length { l, value: "12".into() });
        assert!(solve_drag(&mut s, &mm, p[1], [22.0, 5.0]).ok());
        assert!((way(&s)[0].abs() - 12.0).abs() < 1e-6 && way(&s)[1].abs() < 1e-6);
        // files keep it, and those from before have none
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Sketch2d>(&text).unwrap(), s);
        assert!(s.validate().is_ok());
        assert!(serde_json::from_str::<Geom>(r#"{"Spline":{"pts":[1,2],"closed":false}}"#).is_ok());
        // taken away, the line on it stays; with the spline the end goes too
        let mut o = s.clone();
        o.remove_handle(c, p[1]);
        assert!(o.curve(l).is_some() && o.splines_at(p[1]) == vec![(c, None)] && o.validate().is_ok());
        s.delete(&[l]);
        o = s.clone();
        o.remove_handle(c, p[1]);
        assert!(o.point(tip).is_none() && o.curve(c).is_some());
        o = s.clone();
        o.delete(&[tip]);
        assert!(o.point(tip).is_none() && o.curve(c).is_some() && o.validate().is_ok());
        s.delete(&[c]);
        assert!(s.points.is_empty());
    }

    #[test]
    fn drag_moves_free_point_minimally() {
        let mut s = Sketch2d::default();
        let (l, a, b) = s.add_line_xy([0.0, 0.0], [10.0, 0.0]);
        s.point_mut(a).unwrap().fixed = true;
        s.constrain(Length {
            l,
            value: "10".into(),
        });
        let rep = solve_drag(&mut s, &mm, b, [0.0, 20.0]);
        assert!(rep.ok());
        let pb = s.pos(b).unwrap();
        assert!(
            (pb[0]).abs() < 1e-3 && (pb[1] - 10.0).abs() < 1e-3,
            "{pb:?}"
        );
    }
}
