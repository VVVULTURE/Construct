//! 2D sketches: points, lines, circles and arcs; geometric constraints and driving
//! dimensions; a numeric solver with degree-of-freedom and conflict reporting; and closed
//! profile/region extraction for solid features.
//!
//! Coordinates are in millimetres in the sketch plane. Which plane in 3D a sketch lies on is
//! the model's business, not this crate's.

mod cells;
pub mod profile;
pub mod solve;
pub mod tools;
pub mod import;
pub mod snap;
pub mod meet;
pub mod offset;
pub mod spline;

use serde::{Deserialize, Serialize};

pub use profile::{Loop, Region, Seg, SketchIssue};
pub use solve::{SolveReport, SolveStatus};

/// Identifier of a sketch point, curve or constraint, unique within its sketch.
pub type Id = u32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SPoint {
    pub id: Id,
    pub x: f64,
    pub y: f64,
    /// A fixed point is not moved by the solver (the `Fix` constraint).
    #[serde(default)]
    pub fixed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Geom {
    Line {
        a: Id,
        b: Id,
    },
    Circle {
        c: Id,
        r: f64,
    },
    /// Counter-clockwise from `a` to `b` around `c`; `|a-c| = |b-c|` is enforced implicitly.
    Arc {
        c: Id,
        a: Id,
        b: Id,
    },
    /// Fit-point spline: the smooth (cubic) curve through `pts` in order; closed splines
    /// return to the first point with a smooth join.
    Spline {
        pts: Vec<Id>,
        #[serde(default)]
        closed: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        handles: Vec<Handle>,
    },
    /// Full ellipse: centre `c`, `a` the end of the major radius, `rb` the minor radius.
    Ellipse {
        c: Id,
        a: Id,
        rb: f64,
    },
    /// Part of an ellipse, counter-clockwise from `from` to `to`, which are kept on it: centre
    /// `c`, `a` the end of the major radius, `rb` the minor radius.
    EllipseArc {
        c: Id,
        a: Id,
        rb: f64,
        from: Id,
        to: Id,
    },
    /// Control-point spline (B-spline): pulled towards `ctrl` but not through it, except at
    /// the ends of an open curve and at the seam of a closed one. `degree` is 1 to 5; a closed
    /// curve needs at least three points and none of them repeated.
    CpSpline {
        ctrl: Vec<Id>,
        closed: bool,
        degree: usize,
    },
    /// Conic arc from `a` to `b` whose end tangents meet at `apex`, with shape factor `rho`
    /// strictly between 0 and 1. Exactly one rational quadratic; see [`spline::conic`].
    Conic {
        a: Id,
        b: Id,
        apex: Id,
        rho: f64,
    },
    /// An open NURBS curve given whole: what is left of a spline or ellipse that was cut. Its
    /// ends are the first and last of `ctrl`.
    Nurbs {
        ctrl: Vec<Id>,
        weights: Vec<f64>,
        /// All of them: `ctrl.len() + degree + 1`, those at the ends repeated `degree + 1` times.
        knots: Vec<f64>,
        degree: usize,
    },
}

/// Holds a fit-point spline to a direction at one of its points `at`: the way to `tip`, a point
/// of the sketch like any other. The further it is, the longer the curve keeps to it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Handle {
    pub at: Id,
    pub tip: Id,
}

/// The handles of a spline as [`spline::fit_spline_with`] takes them.
fn handles_from(pts: &[Id], handles: &[Handle], pos: &dyn Fn(Id) -> Option<[f64; 2]>) -> Option<Vec<(usize, [f64; 2])>> {
    let one = |h: &Handle| {
        let (a, t) = (pos(h.at)?, pos(h.tip)?);
        Some((pts.iter().position(|p| *p == h.at)?, [t[0] - a[0], t[1] - a[1]]))
    };
    handles.iter().map(one).collect()
}

impl Geom {
    /// The exact curve of every kind but lines, circles and arcs, with its points where `pos`
    /// says they are and, for an ellipse or part of one, `minor`
    /// as its minor radius.
    pub(crate) fn nurbs_with(&self, pos: &dyn Fn(Id) -> Option<[f64; 2]>, minor: Option<f64>) -> Option<spline::Nurbs2> {
        let all = |ids: &[Id]| ids.iter().map(|i| pos(*i)).collect::<Option<Vec<[f64; 2]>>>();
        match self {
            Geom::Spline { pts, closed, handles } => spline::fit_spline_with(&all(pts)?, *closed, &handles_from(pts, handles, pos)?).ok(),
            Geom::Ellipse { c, a, rb } => {
                let (pc, pa) = (pos(*c)?, pos(*a)?);
                let rb = minor.unwrap_or(*rb);
                if dist(pc, pa) < 1e-9 || rb <= 0.0 {
                    return None;
                }
                Some(spline::ellipse(pc, [pa[0] - pc[0], pa[1] - pc[1]], rb))
            }
            Geom::EllipseArc { c, a, rb, from, to } => {
                let (pc, pa, p, q) = (pos(*c)?, pos(*a)?, pos(*from)?, pos(*to)?);
                let (u, rb) = ([pa[0] - pc[0], pa[1] - pc[1]], minor.unwrap_or(*rb));
                let (from, turn) = spline::ellipse_turn(pc, u, rb, p, q)?;
                let k = rb / u[0].hypot(u[1]);
                let mut n = spline::ellipse_arc(pc, u, [-u[1] * k, u[0] * k], from, turn);
                // it ends where its points are, to the last digit
                (n.ctrl[0], *n.ctrl.last_mut()?) = (p, q);
                Some(n)
            }
            Geom::CpSpline { ctrl, closed, degree } => spline::cp_spline(&all(ctrl)?, *closed, *degree).ok(),
            Geom::Conic { a, b, apex, rho } => spline::conic(pos(*a)?, pos(*apex)?, pos(*b)?, *rho).ok(),
            // one from a damaged file is no curve
            Geom::Nurbs { ctrl, weights, knots, degree } => sound(ctrl.len(), weights, knots, *degree).then_some(spline::Nurbs2 { degree: *degree, knots: knots.clone(), ctrl: all(ctrl)?, weights: weights.clone() }),
            Geom::Line { .. } | Geom::Circle { .. } | Geom::Arc { .. } => None,
        }
    }
    /// Whether the curve is a closed loop on its own (circle, ellipse, closed spline).
    pub fn is_closed(&self) -> bool {
        matches!(
            self,
            Geom::Circle { .. }
                | Geom::Ellipse { .. }
                | Geom::Spline { closed: true, .. }
                | Geom::CpSpline { closed: true, .. }
        )
    }
    /// End points of an open curve (lines, arcs, open splines, conics).
    pub fn ends(&self) -> Option<(Id, Id)> {
        match self {
            Geom::Line { a, b } | Geom::Arc { a, b, .. } => Some((*a, *b)),
            Geom::Spline { pts, closed: false, .. } if pts.len() >= 2 => Some((pts[0], pts[pts.len() - 1])),
            Geom::CpSpline { ctrl, closed: false, .. } if ctrl.len() >= 2 => Some((ctrl[0], ctrl[ctrl.len() - 1])),
            Geom::Conic { a, b, .. } => Some((*a, *b)),
            Geom::EllipseArc { from, to, .. } => Some((*from, *to)),
            Geom::Nurbs { ctrl, .. } if ctrl.len() >= 2 => Some((ctrl[0], ctrl[ctrl.len() - 1])),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SCurve {
    pub id: Id,
    pub geom: Geom,
    /// Construction curves guide constraints but never form profiles.
    #[serde(default)]
    pub construction: bool,
}

/// A constraint. Dimensional constraints carry an expression string evaluated against the
/// document's parameters before each solve, which is what makes sketches parametric.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Coincident(Id, Id),
    PointOnCurve(Id, Id),
    Horizontal(Id),
    Vertical(Id),
    HorizontalPoints(Id, Id),
    VerticalPoints(Id, Id),
    Parallel(Id, Id),
    Perpendicular(Id, Id),
    Tangent(Id, Id),
    /// Two curves joined at an end go on from one another with the same direction and the same
    /// curvature (G2).
    Curvature(Id, Id),
    Equal(Id, Id),
    Concentric(Id, Id),
    Midpoint(Id, Id),
    /// Points `p` and `q` mirror each other about line `l`.
    Symmetric(Id, Id, Id),
    Distance {
        a: Id,
        b: Id,
        value: String,
    },
    PointLineDistance {
        p: Id,
        l: Id,
        value: String,
    },
    HorizontalDistance {
        a: Id,
        b: Id,
        value: String,
    },
    VerticalDistance {
        a: Id,
        b: Id,
        value: String,
    },
    Length {
        l: Id,
        value: String,
    },
    Radius {
        c: Id,
        value: String,
    },
    Diameter {
        c: Id,
        value: String,
    },
    Angle {
        l1: Id,
        l2: Id,
        value: String,
    },
}

impl Kind {
    pub fn is_dimension(&self) -> bool {
        self.value_text().is_some()
    }
    pub fn value_text(&self) -> Option<&str> {
        match self {
            Kind::Distance { value, .. }
            | Kind::PointLineDistance { value, .. }
            | Kind::HorizontalDistance { value, .. }
            | Kind::VerticalDistance { value, .. }
            | Kind::Length { value, .. }
            | Kind::Radius { value, .. }
            | Kind::Diameter { value, .. }
            | Kind::Angle { value, .. } => Some(value),
            _ => None,
        }
    }
    pub fn value_text_mut(&mut self) -> Option<&mut String> {
        match self {
            Kind::Distance { value, .. }
            | Kind::PointLineDistance { value, .. }
            | Kind::HorizontalDistance { value, .. }
            | Kind::VerticalDistance { value, .. }
            | Kind::Length { value, .. }
            | Kind::Radius { value, .. }
            | Kind::Diameter { value, .. }
            | Kind::Angle { value, .. } => Some(value),
            _ => None,
        }
    }
    /// Whether the dimension is an angle (evaluated in radians) rather than a length.
    pub fn is_angle(&self) -> bool {
        matches!(self, Kind::Angle { .. })
    }
    /// Every sketch entity id this constraint refers to.
    pub fn refs(&self) -> Vec<Id> {
        use Kind::*;
        match self {
            Coincident(a, b)
            | PointOnCurve(a, b)
            | HorizontalPoints(a, b)
            | VerticalPoints(a, b)
            | Parallel(a, b)
            | Perpendicular(a, b)
            | Tangent(a, b)
            | Curvature(a, b)
            | Equal(a, b)
            | Concentric(a, b)
            | Midpoint(a, b) => vec![*a, *b],
            Horizontal(a) | Vertical(a) => vec![*a],
            Symmetric(a, b, c) => vec![*a, *b, *c],
            Distance { a, b, .. }
            | HorizontalDistance { a, b, .. }
            | VerticalDistance { a, b, .. } => vec![*a, *b],
            PointLineDistance { p, l, .. } => vec![*p, *l],
            Length { l, .. } => vec![*l],
            Radius { c, .. } | Diameter { c, .. } => vec![*c],
            Angle { l1, l2, .. } => vec![*l1, *l2],
        }
    }
    pub fn label(&self) -> &'static str {
        use Kind::*;
        match self {
            Coincident(..) => "Coincident",
            PointOnCurve(..) => "Point on curve",
            Horizontal(_) | HorizontalPoints(..) => "Horizontal",
            Vertical(_) | VerticalPoints(..) => "Vertical",
            Parallel(..) => "Parallel",
            Perpendicular(..) => "Perpendicular",
            Tangent(..) => "Tangent",
            Curvature(..) => "Curvature",
            Equal(..) => "Equal",
            Concentric(..) => "Concentric",
            Midpoint(..) => "Midpoint",
            Symmetric(..) => "Symmetric",
            Distance { .. } => "Distance",
            PointLineDistance { .. } => "Distance to line",
            HorizontalDistance { .. } => "Horizontal distance",
            VerticalDistance { .. } => "Vertical distance",
            Length { .. } => "Length",
            Radius { .. } => "Radius",
            Diameter { .. } => "Diameter",
            Angle { .. } => "Angle",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Constraint {
    pub id: Id,
    pub kind: Kind,
    /// A driven (reference) dimension only measures; it does not constrain.
    #[serde(default = "yes")]
    pub driving: bool,
}

fn yes() -> bool {
    true
}

/// A sketch's 2D content.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sketch2d {
    pub points: Vec<SPoint>,
    pub curves: Vec<SCurve>,
    pub constraints: Vec<Constraint>,
    pub next_id: Id,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SketchError {
    #[error("sketch entity {0} does not exist")]
    Missing(Id),
    #[error("entity {0} is not a {1}")]
    WrongKind(Id, &'static str),
    #[error("{0}")]
    Invalid(String),
}

impl Sketch2d {
    /// Allocates a fresh id.
    pub fn alloc(&mut self) -> Id {
        self.next_id += 1;
        self.next_id
    }

    pub fn add_point(&mut self, x: f64, y: f64) -> Id {
        let id = self.alloc();
        self.points.push(SPoint {
            id,
            x,
            y,
            fixed: false,
        });
        id
    }

    pub fn add_line(&mut self, a: Id, b: Id) -> Id {
        let id = self.alloc();
        self.curves.push(SCurve {
            id,
            geom: Geom::Line { a, b },
            construction: false,
        });
        id
    }

    /// Adds a line between two new points.
    pub fn add_line_xy(&mut self, a: [f64; 2], b: [f64; 2]) -> (Id, Id, Id) {
        let pa = self.add_point(a[0], a[1]);
        let pb = self.add_point(b[0], b[1]);
        (self.add_line(pa, pb), pa, pb)
    }

    pub fn add_circle(&mut self, c: [f64; 2], r: f64) -> (Id, Id) {
        let pc = self.add_point(c[0], c[1]);
        let id = self.alloc();
        self.curves.push(SCurve {
            id,
            geom: Geom::Circle { c: pc, r },
            construction: false,
        });
        (id, pc)
    }

    /// Adds a fit-point spline through new points. Returns the curve id and the point ids.
    pub fn add_spline(&mut self, pts: &[[f64; 2]], closed: bool) -> (Id, Vec<Id>) {
        let ids: Vec<Id> = pts.iter().map(|p| self.add_point(p[0], p[1])).collect();
        let id = self.alloc();
        self.curves.push(SCurve {
            id,
            geom: Geom::Spline { pts: ids.clone(), closed, handles: vec![] },
            construction: false,
        });
        (id, ids)
    }

    /// Gives a fit-point spline a handle at one of its points, along the curve as it is. Returns
    /// the point at the handle's end.
    pub fn add_handle(&mut self, curve: Id, at: Id) -> Result<Id, String> {
        let Some(Geom::Spline { pts, closed, handles }) = self.curve(curve).map(|c| &c.geom) else { return Err("only a spline through its points has handles".into()) };
        let i = pts.iter().position(|p| *p == at).ok_or("that is not a point of the spline")?;
        if handles.iter().any(|h| h.at == at) {
            return Err("the spline has a handle there already".into());
        }
        let read = || {
            let all: Vec<[f64; 2]> = pts.iter().map(|p| self.pos(*p)).collect::<Option<_>>()?;
            let h = spline::natural_handle(&all, *closed, &handles_from(pts, handles, &|p| self.pos(p))?, i)?;
            Some([all[i][0] + h[0], all[i][1] + h[1]])
        };
        let to = read().filter(|p| p.iter().all(|v| v.is_finite())).ok_or("the spline cannot be drawn as it is")?;
        let tip = self.add_point(to[0], to[1]);
        if let Some(SCurve { geom: Geom::Spline { handles, .. }, .. }) = self.curves.iter_mut().find(|c| c.id == curve) {
            handles.push(Handle { at, tip });
        }
        Ok(tip)
    }

    /// Takes the handle at a point of a spline away, and its end if nothing else is on it.
    pub fn remove_handle(&mut self, curve: Id, at: Id) {
        let Some(SCurve { geom: Geom::Spline { handles, .. }, .. }) = self.curves.iter_mut().find(|c| c.id == curve) else { return };
        let Some(i) = handles.iter().position(|h| h.at == at) else { return };
        let tip = handles.remove(i).tip;
        if !self.curves.iter().any(|c| curve_points(&c.geom).contains(&tip)) {
            self.delete(&[tip]);
        }
    }

    /// The splines that go through a point, and whether each has a handle there.
    pub fn splines_at(&self, at: Id) -> Vec<(Id, Option<Id>)> {
        let of = |c: &SCurve| match &c.geom {
            Geom::Spline { pts, handles, .. } if pts.contains(&at) => Some((c.id, handles.iter().find(|h| h.at == at).map(|h| h.tip))),
            _ => None,
        };
        self.curves.iter().filter_map(of).collect()
    }

    /// Adds a control-point spline of new points. Returns the curve id and the point ids.
    pub fn add_cp_spline(&mut self, pts: &[[f64; 2]], closed: bool, degree: usize) -> (Id, Vec<Id>) {
        let ids: Vec<Id> = pts.iter().map(|p| self.add_point(p[0], p[1])).collect();
        let id = self.alloc();
        self.curves.push(SCurve {
            id,
            geom: Geom::CpSpline { ctrl: ids.clone(), closed, degree },
            construction: false,
        });
        (id, ids)
    }

    /// Adds a conic arc from `a` through the apex to `b` with shape factor `rho`.
    /// Returns the curve id and the three point ids.
    pub fn add_conic(&mut self, a: [f64; 2], apex: [f64; 2], b: [f64; 2], rho: f64) -> (Id, Id, Id, Id) {
        let pa = self.add_point(a[0], a[1]);
        let pv = self.add_point(apex[0], apex[1]);
        let pb = self.add_point(b[0], b[1]);
        let id = self.alloc();
        self.curves.push(SCurve {
            id,
            geom: Geom::Conic { a: pa, b: pb, apex: pv, rho },
            construction: false,
        });
        (id, pa, pv, pb)
    }

    /// Adds an ellipse from its centre, the end of its major radius and its minor radius.
    pub fn add_ellipse(&mut self, c: [f64; 2], major_end: [f64; 2], rb: f64) -> (Id, Id, Id) {
        let pc = self.add_point(c[0], c[1]);
        let pa = self.add_point(major_end[0], major_end[1]);
        let id = self.alloc();
        self.curves.push(SCurve {
            id,
            geom: Geom::Ellipse { c: pc, a: pa, rb },
            construction: false,
        });
        (id, pc, pa)
    }

    /// The exact NURBS of a spline, ellipse, control-point spline or conic curve at the
    /// current point positions.
    pub fn nurbs(&self, id: Id) -> Option<spline::Nurbs2> {
        self.curve(id)?.geom.nurbs_with(&|i| self.pos(i), None)
    }

    /// The points between the ends of cut and offset splines that nothing else holds on to:
    /// they shape the curve from beside it and say nothing to somebody drawing.
    pub fn inner_points(&self) -> std::collections::BTreeSet<Id> {
        let mut inner = std::collections::BTreeSet::new();
        for c in &self.curves {
            if let Geom::Nurbs { ctrl, .. } = &c.geom
                && ctrl.len() > 2
            {
                inner.extend(&ctrl[1..ctrl.len() - 1]);
            }
        }
        if inner.is_empty() {
            return inner;
        }
        for c in &self.curves {
            match &c.geom {
                Geom::Nurbs { ctrl, .. } => ctrl.first().into_iter().chain(ctrl.last()).for_each(|p| { inner.remove(p); }),
                g => curve_points(g).iter().for_each(|p| { inner.remove(p); }),
            }
        }
        self.constraints.iter().flat_map(|c| c.kind.refs()).for_each(|p| { inner.remove(&p); });
        inner
    }

    /// Adds a counter-clockwise arc from angle `a0` to `a1` (radians).
    pub fn add_arc(&mut self, c: [f64; 2], r: f64, a0: f64, a1: f64) -> Id {
        let pc = self.add_point(c[0], c[1]);
        let pa = self.add_point(c[0] + r * a0.cos(), c[1] + r * a0.sin());
        let pb = self.add_point(c[0] + r * a1.cos(), c[1] + r * a1.sin());
        let id = self.alloc();
        self.curves.push(SCurve {
            id,
            geom: Geom::Arc {
                c: pc,
                a: pa,
                b: pb,
            },
            construction: false,
        });
        id
    }

    /// Adds an axis-aligned rectangle of four lines sharing corner points, with horizontal
    /// and vertical constraints. Returns the four line ids (bottom, right, top, left).
    pub fn add_rectangle(&mut self, p0: [f64; 2], p1: [f64; 2]) -> [Id; 4] {
        let (x0, x1) = (p0[0].min(p1[0]), p0[0].max(p1[0]));
        let (y0, y1) = (p0[1].min(p1[1]), p0[1].max(p1[1]));
        let a = self.add_point(x0, y0);
        let b = self.add_point(x1, y0);
        let c = self.add_point(x1, y1);
        let d = self.add_point(x0, y1);
        let l = [
            self.add_line(a, b),
            self.add_line(b, c),
            self.add_line(c, d),
            self.add_line(d, a),
        ];
        self.constrain(Kind::Horizontal(l[0]));
        self.constrain(Kind::Horizontal(l[2]));
        self.constrain(Kind::Vertical(l[1]));
        self.constrain(Kind::Vertical(l[3]));
        l
    }

    /// Adds a closed polyline through `pts` sharing endpoints. Returns line ids.
    pub fn add_polygon(&mut self, pts: &[[f64; 2]]) -> Vec<Id> {
        let ids: Vec<Id> = pts.iter().map(|p| self.add_point(p[0], p[1])).collect();
        (0..ids.len())
            .map(|i| self.add_line(ids[i], ids[(i + 1) % ids.len()]))
            .collect()
    }

    pub fn constrain(&mut self, kind: Kind) -> Id {
        let id = self.alloc();
        self.constraints.push(Constraint {
            id,
            kind,
            driving: true,
        });
        id
    }

    pub fn point(&self, id: Id) -> Option<&SPoint> {
        self.points.iter().find(|p| p.id == id)
    }
    pub fn point_mut(&mut self, id: Id) -> Option<&mut SPoint> {
        self.points.iter_mut().find(|p| p.id == id)
    }
    pub fn curve(&self, id: Id) -> Option<&SCurve> {
        self.curves.iter().find(|c| c.id == id)
    }
    pub fn constraint(&self, id: Id) -> Option<&Constraint> {
        self.constraints.iter().find(|c| c.id == id)
    }
    pub fn pos(&self, id: Id) -> Option<[f64; 2]> {
        self.point(id).map(|p| [p.x, p.y])
    }

    /// Checks every reference resolves to an entity of the right kind.
    pub fn validate(&self) -> Result<(), SketchError> {
        for c in &self.curves {
            let pts = match &c.geom {
                Geom::Circle { c, r } => {
                    if !(r.is_finite() && *r > 0.0) {
                        return Err(SketchError::Invalid(format!("circle {} has radius {r}", c)));
                    }
                    vec![*c]
                }
                Geom::Ellipse { rb, .. } | Geom::EllipseArc { rb, .. } if !(rb.is_finite() && *rb > 0.0) => {
                    return Err(SketchError::Invalid(format!("ellipse {} has minor radius {rb}", c.id)));
                }
                Geom::Spline { pts, closed, .. } if pts.len() < if *closed { 3 } else { 2 } => {
                    return Err(SketchError::Invalid(format!("spline {} has too few points", c.id)));
                }
                Geom::Spline { pts, handles, .. } if handles.iter().enumerate().any(|(i, h)| !pts.contains(&h.at) || pts.contains(&h.tip) || handles[..i].iter().any(|o| o.at == h.at)) => {
                    return Err(SketchError::Invalid(format!("spline {} has a handle at none of its points, or two at one", c.id)));
                }
                Geom::CpSpline { ctrl, closed, degree } => {
                    if !matches!(degree, 1..=spline::CP_MAX_DEGREE) {
                        return Err(SketchError::Invalid(format!(
                            "control-point spline {} has degree {degree}, which is not 1 to {}",
                            c.id,
                            spline::CP_MAX_DEGREE
                        )));
                    }
                    let need = if *closed { 3.max(*degree + 1) } else { *degree + 1 };
                    if ctrl.len() < need {
                        return Err(SketchError::Invalid(format!(
                            "control-point spline {} has too few points: it needs at least {need}",
                            c.id
                        )));
                    }
                    if *closed {
                        for i in 0..ctrl.len() {
                            for j in i + 1..ctrl.len() {
                                if let (Some(a), Some(b)) = (self.pos(ctrl[i]), self.pos(ctrl[j]))
                                    && dist(a, b) < 1e-9
                                {
                                    return Err(SketchError::Invalid(format!(
                                        "control-point spline {} repeats a point",
                                        c.id
                                    )));
                                }
                            }
                        }
                    }
                    ctrl.clone()
                }
                Geom::Conic { rho, .. } if !(rho.is_finite() && *rho > 0.0 && *rho < 1.0) => {
                    return Err(SketchError::Invalid(format!(
                        "conic {} has rho {rho}, which is not between 0 and 1",
                        c.id
                    )));
                }
                Geom::Conic { a, b, apex, .. } => {
                    if let (Some(p), Some(q), Some(r)) = (self.pos(*a), self.pos(*b), self.pos(*apex))
                        && ((q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])).abs() < 1e-12
                    {
                        return Err(SketchError::Invalid(format!("conic {} has its three points in a line", c.id)));
                    }
                    curve_points(&c.geom)
                }
                Geom::Nurbs { ctrl, weights, knots, degree } => {
                    if !sound(ctrl.len(), weights, knots, *degree) {
                        return Err(SketchError::Invalid(format!("curve {} is not a sound NURBS curve", c.id)));
                    }
                    ctrl.clone()
                }
                g => curve_points(g),
            };
            for p in pts {
                self.point(p).ok_or(SketchError::Missing(p))?;
            }
        }
        for c in &self.constraints {
            for r in c.kind.refs() {
                if self.point(r).is_none() && self.curve(r).is_none() {
                    return Err(SketchError::Missing(r));
                }
            }
        }
        Ok(())
    }

    /// Deletes entities and everything that depends on them (curves using a deleted point,
    /// constraints referring to a deleted entity). Points left unused by any curve are kept.
    pub fn delete(&mut self, ids: &[Id]) {
        let mut dead: std::collections::BTreeSet<Id> = ids.iter().copied().collect();
        // without the end of its handle a spline only loses the handle
        for c in &mut self.curves {
            if let Geom::Spline { handles, .. } = &mut c.geom {
                handles.retain(|h| !dead.contains(&h.tip));
            }
        }
        // a curve dies with any of its points; a curve's own centre/end points die with it
        // only if nothing else uses them.
        loop {
            let before = dead.len();
            for c in &self.curves {
                let pts = curve_points(&c.geom);
                if pts.iter().any(|p| dead.contains(p)) {
                    dead.insert(c.id);
                }
            }
            if dead.len() == before {
                break;
            }
        }
        let dead_curves: Vec<SCurve> = self
            .curves
            .iter()
            .filter(|c| dead.contains(&c.id))
            .cloned()
            .collect();
        self.curves.retain(|c| !dead.contains(&c.id));
        for c in dead_curves {
            for p in curve_points(&c.geom) {
                let used = self
                    .curves
                    .iter()
                    .any(|o| curve_points(&o.geom).contains(&p));
                if !used {
                    dead.insert(p);
                }
            }
        }
        self.points.retain(|p| !dead.contains(&p.id));
        self.constraints
            .retain(|c| !dead.contains(&c.id) && !c.kind.refs().iter().any(|r| dead.contains(r)));
    }

    /// Measures what a dimension constraint currently spans (mm or radians), regardless of
    /// its value: used for driven dimensions and to seed a new dimension's value.
    pub fn measure(&self, kind: &Kind) -> Option<f64> {
        let p = |id| self.pos(id);
        let line = |id| match self.curve(id)?.geom {
            Geom::Line { a, b } => Some((p(a)?, p(b)?)),
            _ => None,
        };
        let radius = |id| match self.curve(id)?.geom {
            // of an ellipse, the minor one: the major one is the distance between two points
            Geom::Circle { r, .. } | Geom::Ellipse { rb: r, .. } | Geom::EllipseArc { rb: r, .. } => Some(r),
            Geom::Arc { c, a, .. } => Some(dist(p(c)?, p(a)?)),
            _ => None,
        };
        match kind {
            Kind::Distance { a, b, .. } => Some(dist(p(*a)?, p(*b)?)),
            Kind::HorizontalDistance { a, b, .. } => Some((p(*b)?[0] - p(*a)?[0]).abs()),
            Kind::VerticalDistance { a, b, .. } => Some((p(*b)?[1] - p(*a)?[1]).abs()),
            Kind::PointLineDistance { p: q, l, .. } => {
                let (a, b) = line(*l)?;
                Some(point_line_signed(p(*q)?, a, b).abs())
            }
            Kind::Length { l, .. } => {
                let (a, b) = line(*l)?;
                Some(dist(a, b))
            }
            Kind::Radius { c, .. } => radius(*c),
            Kind::Diameter { c, .. } => radius(*c).map(|r| 2.0 * r),
            Kind::Angle { l1, l2, .. } => {
                let (a1, b1) = line(*l1)?;
                let (a2, b2) = line(*l2)?;
                let d1 = [b1[0] - a1[0], b1[1] - a1[1]];
                let d2 = [b2[0] - a2[0], b2[1] - a2[1]];
                Some(
                    (d1[0] * d2[1] - d1[1] * d2[0])
                        .atan2(d1[0] * d2[0] + d1[1] * d2[1])
                        .abs(),
                )
            }
            _ => None,
        }
    }
}

/// Whether these make a clamped NURBS curve of `n` control points that holds together.
fn sound(n: usize, weights: &[f64], knots: &[f64], p: usize) -> bool {
    (1..=9).contains(&p)
        && n > p
        && weights.len() == n
        && knots.len() == n + p + 1
        && weights.iter().all(|w| w.is_finite() && *w > 0.0)
        && knots.iter().all(|k| k.is_finite())
        && knots.windows(2).all(|w| w[0] <= w[1])
        && knots[0] == knots[p]
        && knots[n] == knots[n + p]
        && knots[p] < knots[n]
        // none so often that the curve comes apart
        && knots[p + 1..n].chunk_by(|a, b| a == b).all(|c| c.len() <= p && c[0] > knots[p] && c[0] < knots[n])
}

pub fn curve_points(g: &Geom) -> Vec<Id> {
    match g {
        Geom::Line { a, b } => vec![*a, *b],
        Geom::Circle { c, .. } => vec![*c],
        Geom::Arc { c, a, b } => vec![*c, *a, *b],
        Geom::Spline { pts, handles, .. } => pts.iter().copied().chain(handles.iter().map(|h| h.tip)).collect(),
        Geom::Ellipse { c, a, .. } => vec![*c, *a],
        Geom::EllipseArc { c, a, from, to, .. } => vec![*c, *a, *from, *to],
        Geom::CpSpline { ctrl, .. } | Geom::Nurbs { ctrl, .. } => ctrl.clone(),
        Geom::Conic { a, b, apex, .. } => vec![*a, *b, *apex],
    }
}

pub(crate) fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Signed distance from `p` to the infinite line through `a`, `b`.
pub(crate) fn point_line_signed(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-300);
    (d[0] * (p[1] - a[1]) - d[1] * (p[0] - a[0])) / l
}
