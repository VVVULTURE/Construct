//! 2D drawing import: DXF (ASCII) and SVG into a sketch.
//!
//! Lines, circles and arcs come in as sketch lines, circles and arcs. Polyline bulges become
//! arcs. Splines, ellipses and Bézier curves come in exactly, as ellipses and NURBS curves; only
//! a damaged spline that cannot be held as one becomes a chain of short lines. Endpoints within 1e-6 mm are welded into one
//! sketch point so that closed outlines form profiles. Units are converted to millimetres.
//! The files are parsed as data only: nothing in them is executed or fetched.

use crate::spline::{Nurbs2, ellipse_arc};
use crate::{Geom, Id, SCurve, Sketch2d};
use glam::{DAffine2, DVec2};
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

const FLAT_TOL: f64 = 0.01;
/// Farthest a drawing may reach, in millimetres: past it places a micrometre apart are one.
const REACH: f64 = 1e12;
/// Most points a spline is put through exactly; the room it takes grows with their square.
const MAX_FIT: usize = 2000;
/// About as many points as a damaged spline is followed by.
const MAX_FLAT: usize = 200_000;

/// Refuses a drawing with places that are no numbers or out of all reach: a design holding one
/// could not be saved.
fn usable(s: &Sketch2d) -> Result<(), String> {
    let ok = |v: f64| v.abs() <= REACH;
    let sizes = s.curves.iter().all(|c| if let Geom::Circle { r, .. } | Geom::Ellipse { rb: r, .. } | Geom::EllipseArc { rb: r, .. } = c.geom { ok(r) } else { true });
    if sizes && s.points.iter().all(|p| ok(p.x) && ok(p.y)) { Ok(()) } else { Err("the drawing has places that are not numbers or are too far away".into()) }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ImportReport {
    pub lines: usize,
    pub arcs: usize,
    pub circles: usize,
    /// Splines, ellipses and Béziers.
    pub curves: usize,
    /// Damaged splines brought in as line chains.
    pub flattened: usize,
    /// The model space of a DXF held nothing to bring in, so this is its paper space.
    pub paper_space: bool,
    /// Entity or element kinds that were skipped, with counts.
    pub skipped: Vec<(String, usize)>,
}

struct Builder {
    s: Sketch2d,
    weld: HashMap<(i64, i64), Id>,
    rep: ImportReport,
    skipped: HashMap<String, usize>,
}

impl Builder {
    fn new() -> Self {
        Builder { s: Sketch2d::default(), weld: HashMap::new(), rep: ImportReport::default(), skipped: HashMap::new() }
    }
    fn pt(&mut self, p: DVec2) -> Id {
        let key = ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64);
        // in this cell or one beside it
        for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
            if let Some(id) = self.weld.get(&(key.0.saturating_add(dx), key.1.saturating_add(dy)))
                && self.s.pos(*id).is_some_and(|q| (DVec2::from(q) - p).length() < 1e-6)
            {
                return *id;
            }
        }
        let id = self.s.add_point(p.x, p.y);
        self.weld.insert(key, id);
        id
    }
    fn line(&mut self, a: DVec2, b: DVec2) {
        if (a - b).length() < 1e-9 {
            return;
        }
        let (pa, pb) = (self.pt(a), self.pt(b));
        if pa != pb {
            self.s.add_line(pa, pb);
            self.rep.lines += 1;
        }
    }
    fn circle(&mut self, c: DVec2, r: f64) {
        if r > 1e-9 {
            self.s.add_circle([c.x, c.y], r);
            self.rep.circles += 1;
        }
    }
    /// Counter-clockwise arc from a0 to a1 (radians).
    fn arc(&mut self, c: DVec2, r: f64, a0: f64, a1: f64) {
        if r <= 1e-9 {
            return;
        }
        let mut sweep = (a1 - a0).rem_euclid(TAU);
        if sweep < 1e-12 {
            sweep = TAU;
        }
        if (sweep - TAU).abs() < 1e-9 {
            return self.circle(c, r);
        }
        let pa = self.pt(c + r * DVec2::from_angle(a0));
        let pb = self.pt(c + r * DVec2::from_angle(a0 + sweep));
        let pc = self.s.add_point(c.x, c.y);
        let id = self.s.alloc();
        self.s.curves.push(SCurve { id, geom: Geom::Arc { c: pc, a: pa, b: pb }, construction: false });
        self.rep.arcs += 1;
    }
    fn ellipse(&mut self, c: DVec2, major: DVec2, minor: f64) {
        self.s.add_ellipse(c.into(), (c + major).into(), minor);
        self.rep.curves += 1;
    }
    /// Part of an ellipse with these semi-axes. Skewed ones, which are not its axes any more,
    /// make a free curve.
    fn oval(&mut self, c: DVec2, u: DVec2, v: DVec2, from: f64, turn: f64) {
        let n = ellipse_arc(c.into(), u.into(), v.into(), from, turn);
        let (a, b) = (u.length(), v.length());
        let (p, q) = (n.ctrl[0], n.ctrl[n.ctrl.len() - 1]);
        // counter-clockwise, whichever way it was drawn
        let (p, q) = if (turn > 0.0) == (u.perp_dot(v) > 0.0) { (p, q) } else { (q, p) };
        let (major, rb) = if a >= b { (u, b) } else { (v, a) };
        let same = crate::spline::ellipse_turn(c.into(), major.into(), rb, p, q).is_some_and(|(_, t)| (t - turn.abs()).abs() < 1e-6);
        if u.dot(v).abs() > 1e-9 * a * b || !same {
            self.curve(&n);
            return;
        }
        let (from, to) = (self.pt(p.into()), self.pt(q.into()));
        if from == to {
            self.curve(&n);
            return;
        }
        let [c, a] = [c, c + major].map(|q| self.s.add_point(q.x, q.y));
        let id = self.s.alloc();
        self.s.curves.push(SCurve { id, geom: Geom::EllipseArc { c, a, rb, from, to }, construction: false });
        self.rep.curves += 1;
    }
    /// A free curve, in two halves if it ends where it starts. False if it cannot be held.
    fn curve(&mut self, n: &Nurbs2) -> bool {
        let p = n.degree;
        let m = n.ctrl.len();
        let inner = |k: &&[f64]| k[0] > n.knots[p] && k[0] < n.knots[m];
        let sound = (1..=9).contains(&p)
            && m > p
            && n.knots.len() == m + p + 1
            && n.weights.len() == m
            && n.ctrl.iter().flatten().chain(&n.knots).all(|v| v.is_finite())
            && n.weights.iter().all(|w| w.is_finite() && *w > 0.0)
            && n.knots.windows(2).all(|w| w[0] <= w[1])
            && n.knots[p] < n.knots[m]
            && n.knots.chunk_by(|a, b| a == b).filter(inner).all(|k| k.len() <= p);
        if !sound {
            return false;
        }
        // whatever the knots are like at the ends, the curve is to start and end at a point
        let (lo, hi) = n.domain();
        let n = n.piece(lo, hi);
        let first = n.ctrl[0];
        let at_start = |q: &[f64; 2]| (q[0] - first[0]).hypot(q[1] - first[1]) < 1e-6;
        if n.ctrl.iter().all(at_start) {
            return true;
        }
        if p == 1 {
            let pts: Vec<DVec2> = n.ctrl.iter().map(|q| DVec2::from(*q)).collect();
            self.chain(&pts, false);
            return true;
        }
        let halves = if at_start(&n.ctrl[n.ctrl.len() - 1]) {
            let mid = n.knots.iter().copied().filter(|k| *k > lo && *k < hi).min_by(|a, b| (a - (lo + hi) / 2.0).abs().total_cmp(&(b - (lo + hi) / 2.0).abs())).unwrap_or((lo + hi) / 2.0);
            vec![n.piece(lo, mid), n.piece(mid, hi)]
        } else {
            vec![n]
        };
        for h in halves {
            let last = h.ctrl.len() - 1;
            let ctrl: Vec<Id> = h.ctrl.iter().enumerate().map(|(i, q)| if i == 0 || i == last { self.pt(DVec2::from(*q)) } else { self.s.add_point(q[0], q[1]) }).collect();
            let id = self.s.alloc();
            self.s.curves.push(SCurve { id, geom: Geom::Nurbs { ctrl, weights: h.weights, knots: h.knots, degree: h.degree }, construction: false });
        }
        self.rep.curves += 1;
        true
    }
    /// A spline through points.
    fn through(&mut self, pts: &[DVec2], closed: bool) -> bool {
        let mut ids: Vec<Id> = pts.iter().map(|p| self.pt(*p)).collect();
        ids.dedup();
        let round = ids.len() > 1 && ids[0] == ids[ids.len() - 1];
        if round {
            ids.pop();
        }
        let closed = closed || round;
        match ids.len() {
            0 | 1 => return false,
            2 => {
                self.s.add_line(ids[0], ids[1]);
                self.rep.lines += 1;
            }
            n if n > MAX_FIT => {
                self.chain(pts, closed);
                self.rep.flattened += 1;
            }
            _ => {
                let id = self.s.alloc();
                self.s.curves.push(SCurve { id, geom: Geom::Spline { pts: ids, closed, handles: vec![] }, construction: false });
                self.rep.curves += 1;
            }
        }
        true
    }
    fn chain(&mut self, pts: &[DVec2], closed: bool) {
        for w in pts.windows(2) {
            self.line(w[0], w[1]);
        }
        if closed && pts.len() > 2 {
            self.line(pts[pts.len() - 1], pts[0]);
        }
    }
    fn skip(&mut self, what: &str) {
        *self.skipped.entry(what.to_string()).or_default() += 1;
    }
    fn finish(mut self) -> (Sketch2d, ImportReport) {
        let mut sk: Vec<(String, usize)> = self.skipped.into_iter().collect();
        sk.sort();
        self.rep.skipped = sk;
        (self.s, self.rep)
    }
    /// A polyline segment with a DXF bulge (tan of a quarter of the included angle; positive
    /// is counter-clockwise).
    fn bulge(&mut self, p0: DVec2, p1: DVec2, b: f64) {
        if b.abs() < 1e-12 {
            return self.line(p0, p1);
        }
        let (p0, p1, b) = if b < 0.0 { (p1, p0, -b) } else { (p0, p1, b) };
        let chord = p1 - p0;
        let s = chord.length() / 2.0;
        if s < 1e-12 {
            return;
        }
        let h = b * s;
        let r = (s * s + h * h) / (2.0 * h);
        let left = chord.perp().normalize();
        let c = (p0 + p1) / 2.0 + left * (r - h);
        let (a0, a1) = ((p0 - c).to_angle(), (p1 - c).to_angle());
        self.arc(c, r, a0, a1);
    }
}

/// B-spline (optionally rational) evaluated by de Boor's algorithm into points.
fn bspline_points(degree: usize, knots: &[f64], ctrl: &[DVec2], weights: &[f64]) -> Option<Vec<DVec2>> {
    let n = ctrl.len();
    if !(1..=25).contains(&degree) || n <= degree || knots.len() != n + degree + 1 || !knots.windows(2).all(|w| w[0] <= w[1]) {
        return None;
    }
    let w = |i: usize| weights.get(i).copied().unwrap_or(1.0);
    let eval = |t: f64| -> DVec2 {
        let k = degree + knots[degree + 1..n].partition_point(|k| *k <= t);
        let mut d: Vec<(DVec2, f64)> = (0..=degree).map(|j| (ctrl[j + k - degree] * w(j + k - degree), w(j + k - degree))).collect();
        for r in 1..=degree {
            for j in (r..=degree).rev() {
                let i = j + k - degree;
                let den = knots[i + degree + 1 - r] - knots[i];
                let a = if den.abs() < 1e-15 { 0.0 } else { (t - knots[i]) / den };
                d[j] = (d[j - 1].0 * (1.0 - a) + d[j].0 * a, d[j - 1].1 * (1.0 - a) + d[j].1 * a);
            }
        }
        d[degree].0 / d[degree].1
    };
    let (t0, t1) = (knots[degree], knots[n]);
    // enough samples for the flattening tolerance: refine until the chord error is small
    let mut pts: Vec<(f64, DVec2)> = (0..=8 * n).map(|i| t0 + (t1 - t0) * i as f64 / (8 * n) as f64).map(|t| (t, eval(t))).collect();
    for _ in 0..8 {
        let mut out = vec![pts[0]];
        let mut changed = false;
        for w2 in pts.windows(2) {
            let tm = (w2[0].0 + w2[1].0) / 2.0;
            let pm = eval(tm);
            if (pm - (w2[0].1 + w2[1].1) / 2.0).length() > FLAT_TOL {
                out.push((tm, pm));
                changed = true;
            }
            out.push(w2[1]);
        }
        pts = out;
        if !changed || pts.len() > MAX_FLAT {
            break;
        }
    }
    Some(pts.into_iter().map(|(_, p)| p).collect())
}

/// Reads an ASCII DXF's ENTITIES section into a sketch (mm, xy plane).
pub fn from_dxf(text: &str) -> Result<(Sketch2d, ImportReport), String> {
    // some programs put a mark of its encoding first
    let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().map(|l| l.trim()).collect();
    if lines.len() < 2 {
        return Err("not a DXF file".into());
    }
    let mut pairs: Vec<(i32, &str)> = Vec::with_capacity(lines.len() / 2);
    for c in lines.chunks_exact(2) {
        let code: i32 = c[0].parse().map_err(|_| format!("not an ASCII DXF (bad group code {:?})", c[0]))?;
        pairs.push((code, c[1]));
    }
    // units: $INSUNITS
    let mut scale = 1.0;
    if let Some(i) = pairs.iter().position(|(c, v)| *c == 9 && *v == "$INSUNITS")
        && let Some((70, u)) = pairs.get(i + 1)
    {
        scale = match u.parse::<i32>().unwrap_or(4) {
            1 => 25.4,
            2 => 304.8,
            3 => 1_609_344.0,
            5 => 10.0,
            6 => 1000.0,
            7 => 1e6,
            8 => 25.4e-6,
            9 => 25.4e-3,
            10 => 914.4,
            11 => 1e-7,
            12 => 1e-6,
            13 => 1e-3,
            14 => 100.0,
            15 => 1e4,
            16 => 1e5,
            21 => 1_200_000.0 / 3937.0,
            _ => 1.0,
        };
    }
    let start = pairs.windows(2).position(|w| w[0] == (0, "SECTION") && w[1] == (2, "ENTITIES")).ok_or("the DXF has no ENTITIES section")?;
    let entities = &pairs[start + 2..];
    let mut b = read_entities(entities, scale, false)?;
    // a drawing made on the sheet alone
    if b.s.curves.is_empty() && b.s.points.is_empty() {
        let sheet = read_entities(entities, scale, true)?;
        if !(sheet.s.curves.is_empty() && sheet.s.points.is_empty()) {
            b = sheet;
            b.rep.paper_space = true;
        }
    }
    usable(&b.s)?;
    Ok(b.finish())
}

/// The entities up to the end of their section; those in paper space only where `paper` says so.
fn read_entities(pairs: &[(i32, &str)], scale: f64, paper: bool) -> Result<Builder, String> {
    let mut b = Builder::new();
    let num = |v: &str| v.parse::<f64>().ok().filter(|x| x.is_finite()).ok_or_else(|| format!("bad number {v:?}"));
    let mut i = 0;
    // entities: from each (0, KIND) to the next code 0
    let mut poly: Option<(Vec<(DVec2, f64)>, bool)> = None;
    while i < pairs.len() {
        let (code, kind) = pairs[i];
        if code != 0 {
            i += 1;
            continue;
        }
        if kind == "ENDSEC" {
            break;
        }
        let mut j = i + 1;
        while j < pairs.len() && pairs[j].0 != 0 {
            j += 1;
        }
        let g = &pairs[i + 1..j];
        let get = |c: i32| g.iter().find(|(k, _)| *k == c).map(|(_, v)| *v);
        let f = |c: i32| -> Result<f64, String> { get(c).map(num).unwrap_or(Ok(0.0)).map(|x| x) };
        let p = |cx: i32, cy: i32| -> Result<DVec2, String> { Ok(DVec2::new(f(cx)?, f(cy)?) * scale) };
        // drawn looking at it from below: what is given in the plane of the drawing is mirrored
        let under = f(230)? < 0.0;
        let face = |q: DVec2| if under { DVec2::new(-q.x, q.y) } else { q };
        // the frame and title of a sheet to print, not part of what is drawn
        if !paper && get(67) == Some("1") {
            if !matches!(kind, "VERTEX" | "SEQEND") {
                b.skip(&format!("{kind} (paper space)"));
            }
            i = j;
            continue;
        }
        match kind {
            "LINE" => b.line(p(10, 20)?, p(11, 21)?),
            "CIRCLE" => b.circle(face(p(10, 20)?), f(40)? * scale),
            "ARC" => {
                let (a0, a1) = (f(50)?.to_radians(), f(51)?.to_radians());
                let (a0, a1) = if under { (PI - a1, PI - a0) } else { (a0, a1) };
                b.arc(face(p(10, 20)?), f(40)? * scale, a0, a1);
            }
            "POINT" => {
                let q = p(10, 20)?;
                b.s.add_point(q.x, q.y);
            }
            "LWPOLYLINE" => {
                let closed = get(70).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0) & 1 == 1;
                let mut verts: Vec<(DVec2, f64)> = Vec::new();
                let mut x = None;
                for (c, v) in g {
                    match c {
                        10 => x = Some(num(v)?),
                        20 => {
                            if let Some(xv) = x.take() {
                                verts.push((DVec2::new(xv, num(v)?) * scale, 0.0));
                            }
                        }
                        42 => {
                            if let Some(last) = verts.last_mut() {
                                last.1 = num(v)?;
                            }
                        }
                        _ => {}
                    }
                }
                for v in &mut verts {
                    *v = (face(v.0), if under { -v.1 } else { v.1 });
                }
                emit_poly(&mut b, &verts, closed);
            }
            "POLYLINE" => {
                let closed = get(70).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0) & 1 == 1;
                poly = Some((Vec::new(), closed));
            }
            "VERTEX" => {
                // the points that only pull on a smoothed polyline are not on it
                let frame = get(70).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0) & 16 != 0;
                if let Some((v, _)) = &mut poly
                    && !frame
                {
                    v.push((face(p(10, 20)?), if under { -f(42)? } else { f(42)? }));
                }
            }
            "SEQEND" => {
                if let Some((v, closed)) = poly.take() {
                    emit_poly(&mut b, &v, closed);
                }
            }
            "SPLINE" => {
                let degree = get(71).and_then(|v| v.parse::<usize>().ok()).unwrap_or(3);
                let knots: Vec<f64> = g.iter().filter(|(c, _)| *c == 40).map(|(_, v)| num(v)).collect::<Result<_, _>>()?;
                let weights: Vec<f64> = g.iter().filter(|(c, _)| *c == 41).map(|(_, v)| num(v)).collect::<Result<_, _>>()?;
                let xs: Vec<f64> = g.iter().filter(|(c, _)| *c == 10).map(|(_, v)| num(v)).collect::<Result<_, _>>()?;
                let ys: Vec<f64> = g.iter().filter(|(c, _)| *c == 20).map(|(_, v)| num(v)).collect::<Result<_, _>>()?;
                let ctrl: Vec<DVec2> = xs.iter().zip(&ys).map(|(x, y)| DVec2::new(*x, *y) * scale).collect();
                let flags = get(70).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                let w = if weights.len() == ctrl.len() { weights.clone() } else { vec![1.0; ctrl.len()] };
                let whole = Nurbs2 { degree, knots: knots.clone(), ctrl: ctrl.iter().map(|q| (*q).into()).collect(), weights: w };
                if b.curve(&whole) {
                } else if let Some(pts) = bspline_points(degree, &knots, &ctrl, &weights).filter(|p| p.iter().all(|q| q.is_finite())) {
                    b.chain(&pts, false);
                    b.rep.flattened += 1;
                } else {
                    // fit points only
                    let fx: Vec<f64> = g.iter().filter(|(c, _)| *c == 11).map(|(_, v)| num(v)).collect::<Result<_, _>>()?;
                    let fy: Vec<f64> = g.iter().filter(|(c, _)| *c == 21).map(|(_, v)| num(v)).collect::<Result<_, _>>()?;
                    let pts: Vec<DVec2> = fx.iter().zip(&fy).map(|(x, y)| DVec2::new(*x, *y) * scale).collect();
                    if !b.through(&pts, flags & 1 == 1) {
                        b.skip("SPLINE (unreadable)");
                    }
                }
            }
            "ELLIPSE" => {
                let c = p(10, 20)?;
                let major = p(11, 21)?;
                let ratio = f(40)?;
                let (t0, t1) = (get(41).map(num).transpose()?.unwrap_or(0.0), get(42).map(num).transpose()?.unwrap_or(TAU));
                let turn = if t1 > t0 { t1 - t0 } else { t1 - t0 + TAU };
                if !(major.length() > 1e-9 && ratio > 1e-9 && turn.is_finite()) {
                    b.skip("ELLIPSE (without a size)");
                } else if turn > TAU - 1e-9 {
                    b.ellipse(c, major, major.length() * ratio);
                } else {
                    let minor = major.perp() * if under { -ratio } else { ratio };
                    b.oval(c, major, minor, t0, turn);
                }
            }
            other => b.skip(other),
        }
        i = j;
    }
    Ok(b)
}

fn emit_poly(b: &mut Builder, verts: &[(DVec2, f64)], closed: bool) {
    let n = verts.len();
    if n < 2 {
        return;
    }
    let segs = if closed { n } else { n - 1 };
    for k in 0..segs {
        let (p0, bulge) = verts[k];
        let p1 = verts[(k + 1) % n].0;
        b.bulge(p0, p1, bulge);
    }
}

/// Geometry projected from the model into a sketch (sketch coordinates).
#[derive(Debug, Clone, PartialEq)]
pub enum Proj {
    Line([f64; 2], [f64; 2]),
    Arc([f64; 2], f64, f64, f64),
    Circle([f64; 2], f64),
    Chain(Vec<[f64; 2]>),
}

/// First id given to projected geometry: far above anything a user's sketch allocates, so
/// the projected curves (rebuilt on every recompute) never collide with the user's ids.
pub const PROJECTED_ID_BASE: Id = 0x4000_0000;

/// Added to the ids of a sketch that Derive brings, so that they stay clear of what is drawn beside it and of what is projected.
pub const DERIVED_ID_BASE: Id = 0x2000_0000;

/// Adds another sketch as it was solved: fixed, without its constraints. A curve keeps its number whatever else changes there.
pub fn add_derived(s: &mut Sketch2d, from: &Sketch2d) -> Result<(), String> {
    let far = |i: Id| i.checked_add(DERIVED_ID_BASE).ok_or("a sketch was derived too many times over");
    let mut points = vec![];
    for p in &from.points {
        points.push(crate::SPoint { id: far(p.id)?, fixed: true, ..p.clone() });
    }
    let mut curves = vec![];
    for c in &from.curves {
        let mut c = c.clone();
        c.id = far(c.id)?;
        match &mut c.geom {
            Geom::Line { a, b } => (*a, *b) = (far(*a)?, far(*b)?),
            Geom::Circle { c, .. } => *c = far(*c)?,
            Geom::Arc { c, a, b } => (*c, *a, *b) = (far(*c)?, far(*a)?, far(*b)?),
            Geom::Spline { pts, handles, .. } => pts.iter_mut().chain(handles.iter_mut().flat_map(|h| [&mut h.at, &mut h.tip])).try_for_each(|p| far(*p).map(|q| *p = q))?,
            Geom::CpSpline { ctrl, .. } | Geom::Nurbs { ctrl, .. } => ctrl.iter_mut().try_for_each(|p| far(*p).map(|q| *p = q))?,
            Geom::Ellipse { c, a, .. } => (*c, *a) = (far(*c)?, far(*a)?),
            Geom::EllipseArc { c, a, from, to, .. } => (*c, *a, *from, *to) = (far(*c)?, far(*a)?, far(*from)?, far(*to)?),
            Geom::Conic { a, b, apex, .. } => (*a, *b, *apex) = (far(*a)?, far(*b)?, far(*apex)?),
        }
        curves.push(c);
    }
    s.points.extend(points);
    s.curves.extend(curves);
    Ok(())
}

/// Adds projected geometry to a solved sketch as fixed points and curves that take part in
/// profiles. Its ends are welded to each other and to the sketch's own points where they meet.
pub fn add_projected(s: &mut Sketch2d, items: &[Proj]) {
    let saved = s.next_id;
    s.next_id = s.next_id.max(PROJECTED_ID_BASE);
    let mut b = Builder { s: std::mem::take(s), weld: HashMap::new(), rep: ImportReport::default(), skipped: HashMap::new() };
    for p in &b.s.points {
        b.weld.insert(((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64), p.id);
    }
    let first = b.s.next_id;
    for it in items {
        match it {
            Proj::Line(a, c) => b.line(DVec2::from(*a), DVec2::from(*c)),
            Proj::Arc(c, r, a0, a1) => b.arc(DVec2::from(*c), *r, *a0, *a1),
            Proj::Circle(c, r) => b.circle(DVec2::from(*c), *r),
            Proj::Chain(v) => {
                let pts: Vec<DVec2> = v.iter().map(|q| DVec2::from(*q)).collect();
                b.chain(&pts, false);
            }
        }
    }
    for p in b.s.points.iter_mut().filter(|p| p.id > first) {
        p.fixed = true;
    }
    *s = b.s;
    // the stored sketch's counter is not advanced by projection
    let _ = saved;
}

// ---------------------------------------------------------------- SVG

/// A tag from an SVG file: name, attributes, and whether it opens a group.
struct Tag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, String)>,
    closing: bool,
    self_closing: bool,
}

fn tags(text: &str) -> Vec<Tag<'_>> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        if rest.starts_with("!--") {
            match rest.find("-->") {
                Some(j) => rest = &rest[j + 3..],
                None => break,
            }
            continue;
        }
        if rest.starts_with('!') || rest.starts_with('?') {
            match rest.find('>') {
                Some(j) => rest = &rest[j + 1..],
                None => break,
            }
            continue;
        }
        // find the end of the tag, skipping quoted values
        let mut end = None;
        let mut quote: Option<char> = None;
        for (k, ch) in rest.char_indices() {
            match (quote, ch) {
                (Some(q), c) if c == q => quote = None,
                (None, '"') | (None, '\'') => quote = Some(ch),
                (None, '>') => {
                    end = Some(k);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else { break };
        let body = &rest[..end];
        rest = &rest[end + 1..];
        let closing = body.starts_with('/');
        let self_closing = body.ends_with('/');
        let body = body.trim_start_matches('/').trim_end_matches('/');
        let name_end = body.find(|c: char| c.is_whitespace()).unwrap_or(body.len());
        let name = &body[..name_end];
        let name = name.rsplit(':').next().unwrap_or(name);
        let mut attrs = Vec::new();
        let mut a = &body[name_end..];
        loop {
            a = a.trim_start();
            let Some(eq) = a.find('=') else { break };
            let key = a[..eq].trim();
            let after = a[eq + 1..].trim_start();
            let Some(q) = after.chars().next() else { break };
            if q != '"' && q != '\'' {
                break;
            }
            let Some(close) = after[1..].find(q) else { break };
            attrs.push((key.rsplit(':').next().unwrap_or(key), after[1..1 + close].to_string()));
            a = &after[close + 2..];
        }
        out.push(Tag { name, attrs, closing, self_closing });
    }
    out
}

fn numbers(s: &str) -> Vec<f64> {
    numbers_of(s, false)
}

/// The numbers in a text. With `arcs` they are the sevens of a path's `A`, the fourth and fifth
/// of which are single digits that need nothing between them and the next number.
fn numbers_of(s: &str, arcs: bool) -> Vec<f64> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if arcs && matches!(out.len() % 7, 3 | 4) && matches!(c, b'0' | b'1') {
            out.push((c - b'0') as f64);
            i += 1;
            continue;
        }
        if c == b'-' || c == b'+' || c == b'.' || c.is_ascii_digit() {
            let start = i;
            i += 1;
            let mut dot = c == b'.';
            let mut exp = false;
            while i < b.len() {
                let d = b[i];
                if d.is_ascii_digit() {
                    i += 1;
                } else if d == b'.' && !dot && !exp {
                    dot = true;
                    i += 1;
                } else if (d == b'e' || d == b'E') && !exp {
                    exp = true;
                    i += 1;
                    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
                        i += 1;
                    }
                } else {
                    break;
                }
            }
            if let Ok(v) = s[start..i].parse() {
                out.push(v);
            }
        } else {
            i += 1;
        }
    }
    out
}

fn transform(s: &str) -> DAffine2 {
    let mut m = DAffine2::IDENTITY;
    let mut rest = s;
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim().trim_start_matches(',').trim();
        let Some(close) = rest[open..].find(')') else { break };
        let v = numbers(&rest[open + 1..open + close]);
        let t = match (name, v.as_slice()) {
            ("matrix", [a, b, c, d, e, f]) => DAffine2::from_cols_array(&[*a, *b, *c, *d, *e, *f]),
            ("translate", [x]) => DAffine2::from_translation(DVec2::new(*x, 0.0)),
            ("translate", [x, y]) => DAffine2::from_translation(DVec2::new(*x, *y)),
            ("scale", [k]) => DAffine2::from_scale(DVec2::splat(*k)),
            ("scale", [x, y]) => DAffine2::from_scale(DVec2::new(*x, *y)),
            ("rotate", [a]) => DAffine2::from_angle(a.to_radians()),
            ("rotate", [a, x, y]) => {
                DAffine2::from_translation(DVec2::new(*x, *y)) * DAffine2::from_angle(a.to_radians()) * DAffine2::from_translation(DVec2::new(-x, -y))
            }
            ("skewX", [a]) => DAffine2::from_cols_array(&[1.0, 0.0, a.to_radians().tan(), 1.0, 0.0, 0.0]),
            ("skewY", [a]) => DAffine2::from_cols_array(&[1.0, a.to_radians().tan(), 0.0, 1.0, 0.0, 0.0]),
            _ => DAffine2::IDENTITY,
        };
        m = m * t;
        rest = &rest[open + close + 1..];
    }
    m
}

/// Length in mm of an SVG length ("10mm", "2in", "96px", "100" = px at 96 dpi).
fn length_mm(s: &str) -> Option<f64> {
    let s = s.trim();
    let v = numbers(s).first().copied()?;
    let unit = s.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e' || c == 'E').trim();
    Some(match unit {
        "mm" => v,
        "cm" => v * 10.0,
        "in" => v * 25.4,
        "pt" => v * 25.4 / 72.0,
        "pc" => v * 25.4 / 6.0,
        "%" => return None,
        _ => v * 25.4 / 96.0,
    })
}

/// Splits a path's `d` into commands with their numbers.
fn path_cmds(d: &str) -> Vec<(char, Vec<f64>)> {
    let mut out = Vec::new();
    let mut cur: Option<(char, usize)> = None;
    for (i, ch) in d.char_indices() {
        if ch.is_ascii_alphabetic() && ch != 'e' && ch != 'E' {
            if let Some((c, s)) = cur {
                out.push((c, numbers_of(&d[s..i], matches!(c, 'a' | 'A'))));
            }
            cur = Some((ch, i + 1));
        }
    }
    if let Some((c, s)) = cur {
        out.push((c, numbers_of(&d[s..], matches!(c, 'a' | 'A'))));
    }
    out
}

/// A stretch of a path, from where the one before it ended, in the path's own units.
#[derive(Debug, Clone)]
enum Step {
    Line(DVec2),
    Curve(Nurbs2),
    /// Part of an ellipse: centre, half axes as vectors, where it starts and how far it turns.
    Arc { c: DVec2, u: DVec2, v: DVec2, from: f64, turn: f64, to: DVec2 },
}

fn bezier(p: &[DVec2]) -> Step {
    let (a, b) = (p[0], p[p.len() - 1]);
    let way = b - a;
    // one with its handles in order along the straight line between its ends is that line
    let l = way.length();
    let along: Vec<f64> = p.iter().map(|q| (*q - a).dot(way) / (l * l)).collect();
    if l > 0.0 && p.iter().all(|q| (*q - a).perp_dot(way).abs() < 1e-9 * l * l) && along.windows(2).all(|w| w[1] >= w[0] - 1e-9) {
        return Step::Line(b);
    }
    let n = p.len();
    let knots = [vec![0.0; n], vec![1.0; n]].concat();
    Step::Curve(Nurbs2 { degree: n - 1, knots, ctrl: p.iter().map(|q| (*q).into()).collect(), weights: vec![1.0; n] })
}

/// An SVG arc by its ends (SVG spec F.6).
fn svg_arc(p0: DVec2, rx: f64, ry: f64, phi_deg: f64, large: bool, sweep: bool, p1: DVec2) -> Step {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx < 1e-12 || ry < 1e-12 || (p0 - p1).length() < 1e-12 {
        return Step::Line(p1);
    }
    let phi = phi_deg.to_radians();
    let (c, s) = (phi.cos(), phi.sin());
    let d = (p0 - p1) / 2.0;
    let x1 = DVec2::new(c * d.x + s * d.y, -s * d.x + c * d.y);
    let lam = (x1.x / rx).powi(2) + (x1.y / ry).powi(2);
    if lam > 1.0 {
        rx *= lam.sqrt();
        ry *= lam.sqrt();
    }
    let num = (rx * rx * ry * ry - rx * rx * x1.y * x1.y - ry * ry * x1.x * x1.x).max(0.0);
    let den = rx * rx * x1.y * x1.y + ry * ry * x1.x * x1.x;
    let mut k = (num / den).sqrt();
    if large == sweep {
        k = -k;
    }
    let cp = DVec2::new(k * rx * x1.y / ry, -k * ry * x1.x / rx);
    let mid = (p0 + p1) / 2.0;
    let centre = DVec2::new(c * cp.x - s * cp.y, s * cp.x + c * cp.y) + mid;
    let u = DVec2::new((x1.x - cp.x) / rx, (x1.y - cp.y) / ry);
    let v = DVec2::new((-x1.x - cp.x) / rx, (-x1.y - cp.y) / ry);
    let from = DVec2::X.angle_to(u);
    let mut turn = u.angle_to(v);
    if !sweep && turn > 0.0 {
        turn -= TAU;
    } else if sweep && turn < 0.0 {
        turn += TAU;
    }
    Step::Arc { c: centre, u: DVec2::new(c, s) * rx, v: DVec2::new(-s, c) * ry, from, turn, to: p1 }
}

/// The stretches of a path, each with where it starts, in the path's own units.
fn path_steps(d: &str) -> Vec<(DVec2, Step)> {
    let mut out: Vec<(DVec2, Step)> = Vec::new();
    let mut cur = DVec2::ZERO;
    let mut start = DVec2::ZERO;
    // the handle that a smooth curve after a cubic or a quadratic one reflects
    let mut last_ctrl: Option<DVec2> = None;
    let mut last_q: Option<DVec2> = None;
    for (cmd, v) in path_cmds(d) {
        let rel = cmd.is_ascii_lowercase();
        let at = |cur: DVec2, x: f64, y: f64| if rel { cur + DVec2::new(x, y) } else { DVec2::new(x, y) };
        let upper = cmd.to_ascii_uppercase();
        let (mut cubic, mut quadratic) = (None, None);
        match upper {
            'M' => {
                let mut c = v.chunks_exact(2);
                let Some(p) = c.next() else { continue };
                cur = at(cur, p[0], p[1]);
                start = cur;
                for c in c {
                    let to = at(cur, c[0], c[1]);
                    out.push((cur, Step::Line(to)));
                    cur = to;
                }
            }
            'L' => {
                for c in v.chunks_exact(2) {
                    let to = at(cur, c[0], c[1]);
                    out.push((cur, Step::Line(to)));
                    cur = to;
                }
            }
            'H' | 'V' => {
                for x in &v {
                    let to = match (upper, rel) {
                        ('H', true) => DVec2::new(cur.x + x, cur.y),
                        ('H', false) => DVec2::new(*x, cur.y),
                        (_, true) => DVec2::new(cur.x, cur.y + x),
                        (_, false) => DVec2::new(cur.x, *x),
                    };
                    out.push((cur, Step::Line(to)));
                    cur = to;
                }
            }
            'C' | 'S' => {
                cubic = last_ctrl;
                for c in v.chunks_exact(if upper == 'C' { 6 } else { 4 }) {
                    let n = c.len();
                    let p1 = if upper == 'C' { at(cur, c[0], c[1]) } else { cubic.map_or(cur, |q| cur * 2.0 - q) };
                    let (p2, p3) = (at(cur, c[n - 4], c[n - 3]), at(cur, c[n - 2], c[n - 1]));
                    out.push((cur, bezier(&[cur, p1, p2, p3])));
                    cubic = Some(p2);
                    cur = p3;
                }
            }
            'Q' | 'T' => {
                quadratic = last_q;
                for c in v.chunks_exact(if upper == 'Q' { 4 } else { 2 }) {
                    let n = c.len();
                    let q = if upper == 'Q' { at(cur, c[0], c[1]) } else { quadratic.map_or(cur, |q| cur * 2.0 - q) };
                    let p2 = at(cur, c[n - 2], c[n - 1]);
                    out.push((cur, bezier(&[cur, q, p2])));
                    quadratic = Some(q);
                    cur = p2;
                }
            }
            'A' => {
                for c in v.chunks_exact(7) {
                    let p1 = at(cur, c[5], c[6]);
                    out.push((cur, svg_arc(cur, c[0], c[1], c[2], c[3] != 0.0, c[4] != 0.0, p1)));
                    cur = p1;
                }
            }
            'Z' => {
                out.push((cur, Step::Line(start)));
                cur = start;
            }
            _ => continue,
        }
        (last_ctrl, last_q) = (cubic, quadratic);
    }
    out
}

/// Puts a path into the sketch through the transform `m`.
fn put_path(b: &mut Builder, d: &str, m: &DAffine2, similar: bool) {
    let tp = |p: DVec2| m.transform_point2(p);
    for (start, s) in path_steps(d) {
        match s {
            Step::Line(p) => b.line(tp(start), tp(p)),
            Step::Curve(n) => {
                b.curve(&n.mapped(|q| tp(DVec2::from(q)).into()));
            }
            Step::Arc { c, u, v, from, turn, to } => {
                let (r, mid) = (u.length(), tp(c));
                if similar && (r - v.length()).abs() < 1e-9 * r {
                    let (p, q) = (tp(start) - mid, tp(to) - mid);
                    // counter-clockwise in the sketch, whichever way it was drawn
                    let left = (turn > 0.0) == (m.matrix2.determinant() > 0.0);
                    let (p, q) = if left { (p, q) } else { (q, p) };
                    b.arc(mid, p.length(), p.to_angle(), q.to_angle());
                } else {
                    let (u, v) = (m.transform_vector2(u), m.transform_vector2(v));
                    b.oval(mid, u, v, from, turn);
                }
            }
        }
    }
}

/// Reads the shapes of an SVG into a sketch (mm). SVG's y runs down the page; the sketch's runs
/// up, with the page's bottom-left corner at the origin.
pub fn from_svg(text: &str) -> Result<(Sketch2d, ImportReport), String> {
    let all = tags(text);
    let root = all.iter().find(|t| t.name == "svg" && !t.closing).ok_or("not an SVG file")?;
    let attr = |t: &Tag, k: &str| t.attrs.iter().find(|(a, _)| *a == k).map(|(_, v)| v.clone());
    // user units to mm: from width/height against the viewBox, else 96 px per inch
    let page_h = attr(root, "height").and_then(|h| length_mm(&h)).unwrap_or(0.0);
    let mut base = DAffine2::from_translation(DVec2::new(0.0, page_h)) * DAffine2::from_scale(DVec2::new(25.4 / 96.0, -25.4 / 96.0));
    if let Some(vb) = attr(root, "viewBox").map(|v| numbers(&v))
        && vb.len() == 4
        && vb[2] > 0.0
        && vb[3] > 0.0
    {
        let given = |k: &str| attr(root, k).and_then(|w| length_mm(&w)).filter(|v| *v > 0.0);
        // one size given alone says the other by the shape of the view box
        let (w, h) = match (given("width"), given("height")) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w / vb[2] * vb[3]),
            (None, Some(h)) => (h / vb[3] * vb[2], h),
            (None, None) => (vb[2] * 25.4 / 96.0, vb[3] * 25.4 / 96.0),
        };
        // a page of another shape shows it whole and unstretched, in the middle unless told where
        let fit = attr(root, "preserveAspectRatio").unwrap_or_default();
        let (mut sx, mut sy) = (w / vb[2], h / vb[3]);
        if !fit.contains("none") {
            let k = if fit.contains("slice") { sx.max(sy) } else { sx.min(sy) };
            (sx, sy) = (k, k);
        }
        let part = |min: &str, max: &str| if fit.contains(min) { 0.0 } else if fit.contains(max) { 1.0 } else { 0.5 };
        let at = DVec2::new((w - vb[2] * sx) * part("xMin", "xMax"), h - (h - vb[3] * sy) * part("YMin", "YMax"));
        base = DAffine2::from_translation(at) * DAffine2::from_scale(DVec2::new(sx, -sy)) * DAffine2::from_translation(DVec2::new(-vb[0], -vb[1]));
    }
    let mut b = Builder::new();
    // the transform, and whether what is inside is not drawn
    let mut stack: Vec<(DAffine2, bool)> = vec![(base, false)];
    for t in &all {
        let (top, inside_hidden) = *stack.last().unwrap();
        if t.closing {
            if matches!(t.name, "g" | "svg" | "a" | "symbol" | "defs" | "clipPath" | "mask" | "pattern" | "marker") {
                if stack.len() > 1 {
                    stack.pop();
                }
            }
            continue;
        }
        let m = top * attr(t, "transform").map(|s| transform(&s)).unwrap_or(DAffine2::IDENTITY);
        // a layer switched off, for one
        let off = attr(t, "display").is_some_and(|d| d.trim() == "none") || attr(t, "style").is_some_and(|s| s.split(';').filter_map(|p| p.split_once(':')).any(|(k, v)| k.trim() == "display" && v.trim().starts_with("none")));
        let hidden = inside_hidden || off;
        match t.name {
            "svg" if !std::ptr::eq(t, root) => {
                if !t.self_closing {
                    stack.push((m, hidden));
                }
                continue;
            }
            "g" | "a" => {
                if !t.self_closing {
                    stack.push((m, hidden));
                }
                continue;
            }
            "defs" | "clipPath" | "mask" | "pattern" | "marker" | "symbol" => {
                if !t.self_closing {
                    stack.push((m, true));
                }
                continue;
            }
            _ => {}
        }
        if hidden || std::ptr::eq(t, root) {
            continue;
        }
        let f = |k: &str| attr(t, k).and_then(|v| numbers(&v).first().copied()).unwrap_or(0.0);
        // a similarity transform keeps circles circular
        let lin = m.matrix2;
        let sx = lin.x_axis.length();
        if !(sx <= REACH && lin.y_axis.length() <= REACH) {
            return Err("the drawing is scaled out of all reach".into());
        }
        let similar = (lin.x_axis.dot(lin.y_axis)).abs() < 1e-9 * sx * sx && (lin.y_axis.length() - sx).abs() < 1e-9 * sx;
        let tp = |p: DVec2| m.transform_point2(p);
        match t.name {
            "line" => b.line(tp(DVec2::new(f("x1"), f("y1"))), tp(DVec2::new(f("x2"), f("y2")))),
            "rect" => {
                let (x, y, w, h) = (f("x"), f("y"), f("width"), f("height"));
                // one corner radius stands for both
                let (rx, ry) = (attr(t, "rx").filter(|v| v != "auto"), attr(t, "ry").filter(|v| v != "auto"));
                let first = |v: &Option<String>| v.as_ref().and_then(|v| numbers(v).first().copied());
                let (rx, ry) = (first(&rx).or(first(&ry)).unwrap_or(0.0).min(w / 2.0), first(&ry).or(first(&rx)).unwrap_or(0.0).min(h / 2.0));
                if w > 0.0 && h > 0.0 && rx > 0.0 && ry > 0.0 {
                    let (p, q) = (w - 2.0 * rx, h - 2.0 * ry);
                    let a = |x: f64, y: f64| format!("a{rx} {ry} 0 0 1 {} {}", x * rx, y * ry);
                    let d = format!("M{} {y}h{p}{}v{q}{}h{}{}v{}{}z", x + rx, a(1.0, 1.0), a(-1.0, 1.0), -p, a(-1.0, -1.0), -q, a(1.0, -1.0));
                    put_path(&mut b, &d, &m, similar);
                } else if w > 0.0 && h > 0.0 {
                    let pts = [DVec2::new(x, y), DVec2::new(x + w, y), DVec2::new(x + w, y + h), DVec2::new(x, y + h)].map(tp);
                    b.chain(&pts, true);
                }
            }
            "circle" | "ellipse" => {
                let c = DVec2::new(f("cx"), f("cy"));
                let (rx, ry) = if t.name == "circle" { (f("r"), f("r")) } else { (f("rx"), f("ry")) };
                if (rx - ry).abs() < 1e-12 && similar {
                    b.circle(tp(c), rx * sx);
                } else if rx > 0.0 && ry > 0.0 {
                    // a skewed ellipse is an ellipse still, about other axes
                    let (u, v) = (m.transform_vector2(DVec2::new(rx, 0.0)), m.transform_vector2(DVec2::new(0.0, ry)));
                    let a = 0.5 * (2.0 * u.dot(v)).atan2(u.dot(u) - v.dot(v));
                    let (p, q) = (u * a.cos() + v * a.sin(), v * a.cos() - u * a.sin());
                    let (p, q) = if p.length() >= q.length() { (p, q) } else { (q, p) };
                    if q.length() > 1e-9 {
                        b.ellipse(tp(c), p, q.length());
                    }
                }
            }
            "polyline" | "polygon" => {
                let v = attr(t, "points").map(|p| numbers(&p)).unwrap_or_default();
                let pts: Vec<DVec2> = v.chunks_exact(2).map(|c| tp(DVec2::new(c[0], c[1]))).collect();
                b.chain(&pts, t.name == "polygon");
            }
            "path" => {
                let d = attr(t, "d").unwrap_or_default();
                put_path(&mut b, &d, &m, similar);
            }
            "text" | "tspan" | "image" | "use" => b.skip(t.name),
            _ => {}
        }
    }
    usable(&b.s)?;
    Ok(b.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Seg;

    fn seg_area(sg: &Seg) -> f64 {
        match *sg {
            Seg::Line { a, b, .. } => (a[0] * b[1] - a[1] * b[0]) / 2.0,
            Seg::Arc { c, r, a0, a1, .. } => 0.5 * (r * r * (a1 - a0) + c[0] * r * (a1.sin() - a0.sin()) - c[1] * r * (a1.cos() - a0.cos())),
            Seg::Circle { r, .. } => PI * r * r,
            Seg::Spline { ref n, .. } => n.sample(64).windows(2).map(|w| (w[0][0] * w[1][1] - w[0][1] * w[1][0]) / 2.0).sum(),
        }
    }
    fn loop_area(l: &crate::Loop) -> f64 {
        l.segs.iter().map(seg_area).sum::<f64>().abs()
    }
    /// Total exact area of the sketch's regions (outer minus holes).
    fn area(s: &mut Sketch2d) -> f64 {
        s.regions().0.iter().map(|r| loop_area(&r.outer) - r.holes.iter().map(loop_area).sum::<f64>()).sum()
    }

    #[test]
    fn dxf_entities_and_units() {
        // a 40×20 rectangle as an LWPOLYLINE with one bulged (semicircular) end, in inches → mm
        // scaled: 1 in = 25.4 mm; plus a circle and a LINE/ARC outline
        let dxf = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
0\nLWPOLYLINE\n8\n0\n90\n4\n70\n1\n10\n0\n20\n0\n10\n40\n20\n0\n42\n1\n10\n40\n20\n20\n10\n0\n20\n20\n\
0\nCIRCLE\n8\n0\n10\n100\n20\n10\n40\n5\n\
0\nTEXT\n8\n0\n1\nhello\n\
0\nENDSEC\n0\nEOF\n";
        let (mut s, rep) = from_dxf(dxf).unwrap();
        assert_eq!((rep.lines, rep.arcs, rep.circles), (3, 1, 1), "{rep:?}");
        assert_eq!(rep.skipped, vec![("TEXT".to_string(), 1)]);
        // rectangle 40×20 plus a half disc of radius 10 bulging out, plus the circle
        let expect = 800.0 + PI * 100.0 / 2.0 + PI * 25.0;
        let a = area(&mut s);
        assert!((a - expect).abs() < 1e-6, "{a} vs {expect}");
    }

    #[test]
    fn dxf_splines_come_in_exactly() {
        // a clamped quadratic B-spline equal to the parabola from (0,0) via control (5,10) to (10,0)
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nSPLINE\n71\n2\n72\n6\n73\n3\n\
40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n10\n0\n20\n0\n10\n5\n20\n10\n10\n10\n20\n0\n0\nENDSEC\n0\nEOF\n";
        // y = 4x(1 - x/10), through those control points
        let on = |s: &Sketch2d| {
            let n = s.nurbs(s.curves[0].id).unwrap();
            assert!(n.sample(50).iter().all(|p| (p[1] - 2.0 * p[0] * (1.0 - p[0] / 10.0)).abs() < 1e-12));
        };
        let (s, rep) = from_dxf(dxf).unwrap();
        assert_eq!((rep.curves, rep.flattened, s.curves.len(), s.points.len()), (1, 0, 1, 3));
        s.validate().unwrap();
        on(&s);
        // knots that run on past the ends, as some programs write them: the same parabola over
        // [0, 1] with the polar form at (-1, 0), (0, 1), (1, 2) for its points
        let f = |a: f64, b: f64| [5.0 * (a + b), 10.0 * (a + b) - 20.0 * a * b];
        let pts = [f(-1.0, 0.0), f(0.0, 1.0), f(1.0, 2.0)];
        let knots: String = [-2.0, -1.0, 0.0, 1.0, 2.0, 3.0].iter().map(|k| format!("40\n{k}\n")).collect();
        let ctrl: String = pts.iter().map(|p| format!("10\n{}\n20\n{}\n", p[0], p[1])).collect();
        let (s, rep) = from_dxf(&format!("0\nSECTION\n2\nENTITIES\n0\nSPLINE\n71\n2\n{knots}{ctrl}0\nENDSEC\n0\nEOF\n")).unwrap();
        assert_eq!((rep.curves, rep.flattened), (1, 0));
        s.validate().unwrap();
        on(&s);
        let (a, b) = s.curves[0].geom.ends().unwrap();
        assert!(s.pos(a).unwrap()[0].abs() < 1e-12 && (s.pos(b).unwrap()[0] - 10.0).abs() < 1e-12);
        // through points only, closed
        let fit: String = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].iter().map(|p| format!("11\n{}\n21\n{}\n", p[0], p[1])).collect();
        let (mut s, rep) = from_dxf(&format!("0\nSECTION\n2\nENTITIES\n0\nSPLINE\n70\n1\n71\n3\n{fit}0\nENDSEC\n0\nEOF\n")).unwrap();
        assert!(rep.curves == 1 && matches!(s.curves[0].geom, Geom::Spline { closed: true, .. }));
        assert!(area(&mut s) > 100.0);
        // damaged ones do not stop the rest
        for bad in ["71\n2\n40\n0\n10\n5\n20\n5\n", "71\n3\n", "71\n2\n40\n0\n40\n0\n40\n0\n40\n0\n40\n0\n40\n0\n10\n0\n20\n0\n10\n1\n20\n1\n10\n2\n20\n0\n"] {
            let (s, rep) = from_dxf(&format!("0\nSECTION\n2\nENTITIES\n0\nSPLINE\n{bad}0\nLINE\n10\n0\n20\n0\n11\n9\n21\n0\n0\nENDSEC\n0\nEOF\n")).unwrap();
            assert!(rep.lines >= 1 && rep.curves == 0, "{rep:?}");
            s.validate().unwrap();
        }
    }

    #[test]
    fn dxf_ellipses_and_what_is_drawn_from_below() {
        let dxf = |e: &str| format!("0\nSECTION\n2\nENTITIES\n{e}0\nENDSEC\n0\nEOF\n");
        // a whole one; and the quarter from its major to its minor end with two lines to the centre
        let whole = "0\nELLIPSE\n10\n5\n20\n5\n11\n0\n21\n8\n40\n0.375\n41\n0\n42\n6.283185307179586\n";
        let (mut s, rep) = from_dxf(&dxf(whole)).unwrap();
        assert!(rep.curves == 1 && matches!(s.curves[0].geom, Geom::Ellipse { .. }));
        assert!((area(&mut s) - PI * 24.0).abs() < 1e-2);
        for (below, x) in [(false, 2.0), (true, 8.0)] {
            // major axis up, so the minor one is to the left, or to the right seen from below
            let quarter = format!("0\nELLIPSE\n10\n5\n20\n5\n11\n0\n21\n8\n40\n0.375\n41\n0\n42\n1.5707963267948966\n230\n{}\n0\nLINE\n10\n5\n20\n13\n11\n5\n21\n5\n0\nLINE\n10\n5\n20\n5\n11\n{x}\n21\n5\n", if below { -1 } else { 1 });
            let (mut s, rep) = from_dxf(&dxf(&quarter)).unwrap();
            assert_eq!((rep.curves, rep.lines), (1, 2));
            assert!((area(&mut s) - PI * 6.0).abs() < 1e-2, "{below}");
            assert!(s.curves.iter().any(|c| matches!(c.geom, Geom::EllipseArc { rb, .. } if (rb - 3.0).abs() < 1e-12)));
        }
        // an arc from 0 to 90 degrees seen from below runs from 90 to 180, about the other side
        let (s, _) = from_dxf(&dxf("0\nARC\n10\n10\n20\n0\n40\n5\n50\n0\n51\n90\n230\n-1\n")).unwrap();
        let Geom::Arc { c, a, b } = s.curves[0].geom else { panic!() };
        let at = |i| DVec2::from(s.pos(i).unwrap());
        assert!((at(c) - DVec2::new(-10.0, 0.0)).length() < 1e-9 && (at(a) - DVec2::new(-10.0, 5.0)).length() < 1e-9 && (at(b) - DVec2::new(-15.0, 0.0)).length() < 1e-9);
        // and a polyline bulging outwards still does
        let (mut s, _) = from_dxf(&dxf("0\nLWPOLYLINE\n90\n4\n70\n1\n210\n0\n220\n0\n230\n-1\n10\n0\n20\n0\n10\n40\n20\n0\n42\n1\n10\n40\n20\n20\n10\n0\n20\n20\n")).unwrap();
        assert!((area(&mut s) - 800.0 - PI * 50.0).abs() < 1e-6);
        assert!(s.points.iter().all(|p| p.x < 1e-9));
    }

    #[test]
    fn svg_curves_come_in_exactly() {
        let page = |d: &str| format!(r#"<svg width="100mm" height="100mm" viewBox="0 0 100 100">{d}</svg>"#);
        let read = |d: &str| {
            let (s, rep) = from_svg(&page(d)).unwrap();
            s.validate().unwrap();
            assert_eq!(rep.flattened, 0);
            (s, rep)
        };
        // a cubic and a quadratic on a base line each: 7200 times the integral of t2(1-t)2, and 2/3 of
        // the triangle
        let (mut s, rep) = read(r#"<path d="M10 50C10 30 30 30 30 50z M40 50q10 -20 20 0z"/>"#);
        assert_eq!((rep.curves, rep.lines), (2, 2));
        assert!((area(&mut s) - (240.0 + 400.0 / 3.0)).abs() < 0.2, "{}", area(&mut s));
        // smooth ones reflect the handle before them, and only one of their own kind
        let (s, _) = read(r#"<path d="M0 50c0 -10 10 -10 10 0s10 10 10 0"/>"#);
        let ends: Vec<_> = s.curves.iter().map(|c| s.nurbs(c.id).unwrap()).collect();
        let (u, v) = (ends[0].eval_d(1.0).1, ends[1].eval_d(0.0).1);
        assert!((u[0] - v[0]).abs() < 1e-9 && (u[1] - v[1]).abs() < 1e-9);
        // circular arcs are arcs, turned, mirrored and grown too; flags may run together
        for t in ["", r#"transform="rotate(30 50 50)""#, r#"transform="matrix(-1 0 0 1 100 0)""#] {
            for d in ["M30 50a10 10 0 0 1 20 0z", "M30 50a10 10 0 0120 0z", "M30 50a10 10 0 1120 0z", "M30 50A10 10 0 0 0 50 50z"] {
                let (mut s, rep) = read(&format!(r#"<path d="{d}" {t}/>"#));
                assert_eq!((rep.arcs, rep.lines, rep.curves), (1, 1, 0), "{d} {t}");
                assert!((area(&mut s) - PI * 50.0).abs() < 1e-6, "{d} {t}");
            }
        }
        // which side: sweep 1 goes over the top of the page
        let (s, _) = read(r#"<path d="M30 50a10 10 0 0120 0"/>"#);
        let Geom::Arc { c, a, b } = s.curves[0].geom else { panic!() };
        let (p, q) = (DVec2::from(s.pos(a).unwrap()) - DVec2::from(s.pos(c).unwrap()), DVec2::from(s.pos(b).unwrap()) - DVec2::from(s.pos(c).unwrap()));
        assert!(p.x > 9.9 && q.x < -9.9, "{p} {q}");
        // elliptical ones, also squeezed out of circles, hold their ellipse
        let (mut s, rep) = read(r#"<path d="M30 50a20 10 0 0 1 40 0z"/>"#);
        assert_eq!((rep.curves, rep.arcs), (1, 0));
        assert!((area(&mut s) - PI * 100.0).abs() < 1e-1);
        let (s, _) = read(r#"<path d="M0 0a10 10 0 0 1 20 0" transform="translate(30 50) scale(1 .5)"/>"#);
        for p in s.nurbs(s.curves[0].id).unwrap().sample(40) {
            assert!((((p[0] - 40.0) / 10.0).powi(2) + ((p[1] - 50.0) / 5.0).powi(2) - 1.0).abs() < 1e-12);
        }
        // a skewed circle is an ellipse of the same area
        let (s, _) = read(r#"<circle cx="20" cy="20" r="10" transform="skewX(30)"/>"#);
        let Geom::Ellipse { c, a, rb } = s.curves[0].geom else { panic!() };
        let ra = DVec2::from(s.pos(c).unwrap()).distance(DVec2::from(s.pos(a).unwrap()));
        assert!((ra * rb - 100.0).abs() < 1e-9 && ra > 12.0);
        let t = 30f64.to_radians().tan();
        for p in s.nurbs(s.curves[0].id).unwrap().sample(40) {
            let (x, y) = (p[0] - t * (100.0 - p[1]), 100.0 - p[1]);
            assert!(((x - 20.0).hypot(y - 20.0) - 10.0).abs() < 1e-9);
        }
        // rounded corners
        let (mut s, rep) = read(r#"<rect x="10" y="10" width="40" height="20" rx="5"/><rect x="60" y="60" width="10" height="10" rx="50"/>"#);
        assert_eq!((rep.lines, rep.arcs), (4, 8));
        assert!((area(&mut s) - (800.0 - (4.0 - PI) * 25.0 + PI * 25.0)).abs() < 1e-6);
        // a curve that is straight is a line, and one that comes back to its start is closed
        let (_, rep) = read(r#"<path d="M0 0C10 10 20 20 30 30"/>"#);
        assert_eq!((rep.lines, rep.curves), (1, 0));
        let (mut s, _) = read(r#"<path d="M50 50C10 10 90 10 50 50"/>"#);
        assert!(s.regions().0.len() == 1 && area(&mut s) > 100.0);
    }

    #[test]
    fn svg_shapes_paths_and_units() {
        // 100×50 mm page with a 100×50 viewBox: 1 unit = 1 mm, y flipped
        let svg = r#"<?xml version="1.0"?>
<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="50mm" viewBox="0 0 100 50">
  <!-- a comment with <rect> inside -->
  <defs><rect x="0" y="0" width="999" height="999"/></defs>
  <rect x="10" y="10" width="30" height="20"/>
  <g transform="translate(60 25)">
    <circle cx="0" cy="0" r="8"/>
  </g>
  <path d="M 70 40 h 20 v 5 h -20 z"/>
  <path d="M 0 0 A 5 5 0 0 1 10 0 Z" transform="translate(5 45)"/>
  <text x="0" y="0">ignored</text>
</svg>"#;
        let (mut s, rep) = from_svg(svg).unwrap();
        assert_eq!(rep.circles, 1);
        assert_eq!(rep.skipped, vec![("text".to_string(), 1)]);
        // rectangle 600 + circle π·64 + 20×5 strip 100 + a half disc of radius 5 (flattened)
        let a = area(&mut s);
        let expect = 600.0 + PI * 64.0 + 100.0 + PI * 25.0 / 2.0;
        assert!((a - expect).abs() < 0.2, "{a} vs {expect}");
        // the circle's centre is at (60, 50 - 25): y flipped
        let c = s.curves.iter().find_map(|c| if let Geom::Circle { c, r } = &c.geom { Some((*c, *r)) } else { None }).unwrap();
        let p = s.points.iter().find(|p| p.id == c.0).unwrap();
        assert!((p.x - 60.0).abs() < 1e-9 && (p.y - 25.0).abs() < 1e-9 && (c.1 - 8.0).abs() < 1e-9);
        // the rectangle's top-left (10,10) in SVG is at y = 40 in the sketch
        assert!(s.points.iter().any(|p| (p.x - 10.0).abs() < 1e-9 && (p.y - 40.0).abs() < 1e-9));
    }

    fn dxf(e: &str) -> String {
        format!("0\nSECTION\n2\nENTITIES\n{e}0\nENDSEC\n0\nEOF\n")
    }

    #[test]
    fn hostile_drawings_are_refused_not_followed() {
        // a degree the points are too few for, or that no number of points is enough for
        for (degree, knots) in [(5, 8), (usize::MAX, 2)] {
            let k: String = (0..knots).map(|k| format!("40\n{}\n", if k < knots / 2 { 0 } else { 1 })).collect();
            let (s, rep) = from_dxf(&dxf(&format!("0\nSPLINE\n71\n{degree}\n{k}10\n0\n20\n0\n10\n5\n20\n5\n"))).unwrap();
            assert!(s.curves.is_empty() && rep.skipped.len() == 1, "{degree}");
        }
        for v in ["nan", "inf", "1e999", "1e300", "-1e13"] {
            assert!(from_dxf(&dxf(&format!("0\nLINE\n10\n0\n20\n0\n11\n{v}\n21\n5\n"))).is_err(), "{v}");
            assert!(from_dxf(&dxf(&format!("0\nCIRCLE\n10\n{v}\n20\n0\n40\n5\n"))).is_err(), "{v}");
        }
        assert!(from_svg(r#"<svg><path d="M0 0L1e999 5"/></svg>"#).is_err());
        assert!(from_svg(r#"<svg><circle r="5" transform="scale(1e200)"/></svg>"#).is_err());
        // far away, but a place on earth in millimetres
        assert!(from_dxf(&dxf("0\nLINE\n10\n5e9\n20\n0\n11\n5.1e9\n21\n5\n")).is_ok());
        // more points to go through than can be solved for at once
        let fit: String = (0..5000).map(|i| format!("11\n{i}\n21\n{}\n", (i as f64).sin())).collect();
        let (s, rep) = from_dxf(&dxf(&format!("0\nSPLINE\n71\n3\n{fit}"))).unwrap();
        assert_eq!((rep.flattened, s.curves.len()), (1, 4999));
    }

    #[test]
    fn a_damaged_spline_is_followed_where_it_runs() {
        // a knot too many inside: the ends and the middle against the plain formula
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0];
        let k: String = knots.iter().map(|k| format!("40\n{k}\n")).collect();
        let p: String = [[0.0, 0.0], [5.0, 10.0], [10.0, 0.0], [10.0, 0.0], [15.0, -10.0], [20.0, 0.0]].iter().map(|p| format!("10\n{}\n20\n{}\n", p[0], p[1])).collect();
        let (s, rep) = from_dxf(&dxf(&format!("0\nSPLINE\n71\n2\n{k}{p}"))).unwrap();
        assert_eq!(rep.flattened, 1);
        for p in &s.points {
            let want = if p.x <= 10.0 { 2.0 * p.x * (1.0 - p.x / 10.0) } else { -2.0 * (p.x - 10.0) * (2.0 - p.x / 10.0) };
            assert!((p.y - want).abs() < 1e-9, "{p:?}");
        }
        assert!(s.points.iter().any(|p| p.x == 20.0));
    }

    #[test]
    fn dxf_units_marks_and_what_is_not_drawn() {
        let line = dxf("0\nLINE\n10\n0\n20\n0\n11\n1\n21\n0\n");
        for (unit, mm) in [(0, 1.0), (1, 25.4), (3, 1_609_344.0), (4, 1.0), (7, 1e6), (13, 1e-3), (14, 100.0), (15, 1e4), (16, 1e5)] {
            let (s, _) = from_dxf(&format!("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n{unit}\n0\nENDSEC\n{line}")).unwrap();
            assert!((s.points[1].x / mm - 1.0).abs() < 1e-12, "{unit}");
        }
        assert_eq!(from_dxf(&format!("\u{feff}{line}")).unwrap().1.lines, 1);
        // the frame of a sheet to print
        let (s, rep) = from_dxf(&dxf("0\nLINE\n67\n1\n10\n0\n20\n0\n11\n1\n21\n0\n0\nCIRCLE\n10\n0\n20\n0\n40\n5\n")).unwrap();
        assert_eq!((s.curves.len(), rep.skipped), (1, vec![("LINE (paper space)".to_string(), 1)]));
        // with nothing else there, the sheet itself
        let e = "0\nLINE\n67\n1\n10\n0\n20\n0\n11\n1\n21\n0\n";
        let (s, rep) = from_dxf(&dxf(&format!("{e}0\nTEXT\n1\nhello\n"))).unwrap();
        assert_eq!((s.curves.len(), rep.lines, rep.paper_space, rep.skipped), (1, 1, true, vec![("TEXT".to_string(), 1)]));
        let (_, rep) = from_dxf(&dxf(&format!("{e}0\nPOINT\n10\n5\n20\n5\n"))).unwrap();
        assert!(!rep.paper_space && rep.lines == 0);
        assert!(!from_dxf(&dxf("")).unwrap().1.paper_space);
        // a smoothed polyline: its frame (16) is not on it, its curve (8) is
        let v = |x: f64, y: f64, f: i32| format!("0\nVERTEX\n10\n{x}\n20\n{y}\n70\n{f}\n");
        let e = format!("0\nPOLYLINE\n66\n1\n70\n4\n{}{}{}{}{}{}0\nSEQEND\n", v(0.0, 0.0, 16), v(5.0, 50.0, 16), v(10.0, 0.0, 16), v(0.0, 0.0, 8), v(5.0, 25.0, 8), v(10.0, 0.0, 8));
        let (s, rep) = from_dxf(&dxf(&e)).unwrap();
        assert_eq!(rep.lines, 2);
        assert!(s.points.iter().all(|p| p.y <= 25.0));
    }

    #[test]
    fn svg_pages_keep_the_shape_of_what_is_on_them() {
        let size = |a: &str| {
            let (s, _) = from_svg(&format!(r#"<svg {a}><rect width="100" height="50"/></svg>"#)).unwrap();
            let range = |v: Vec<f64>| (v.iter().copied().fold(f64::MAX, f64::min), v.iter().copied().fold(f64::MIN, f64::max));
            (range(s.points.iter().map(|p| p.x).collect()), range(s.points.iter().map(|p| p.y).collect()))
        };
        let close = |a: ((f64, f64), (f64, f64)), b: ((f64, f64), (f64, f64))| [a.0.0 - b.0.0, a.0.1 - b.0.1, a.1.0 - b.1.0, a.1.1 - b.1.1].iter().all(|d| d.abs() < 1e-9);
        let vb = r#"viewBox="0 0 100 50""#;
        // one size given
        assert!(close(size(&format!(r#"width="200mm" {vb}"#)), ((0.0, 200.0), (0.0, 100.0))));
        assert!(close(size(&format!(r#"height="50mm" {vb}"#)), ((0.0, 100.0), (0.0, 50.0))));
        // a square page: in the middle, at the top, or stretched where that is asked for
        let sq = format!(r#"width="100mm" height="100mm" {vb}"#);
        assert!(close(size(&sq), ((0.0, 100.0), (25.0, 75.0))));
        assert!(close(size(&format!(r#"{sq} preserveAspectRatio="xMidYMin meet""#)), ((0.0, 100.0), (50.0, 100.0))));
        assert!(close(size(&format!(r#"{sq} preserveAspectRatio="none""#)), ((0.0, 100.0), (0.0, 100.0))));
        // layers and shapes switched off
        let (s, rep) = from_svg(r#"<svg><g style="fill:red; display : none"><g><rect width="5" height="5"/></g></g><rect display="none" width="5" height="5"/><circle r="4" style="display:inline"/></svg>"#).unwrap();
        assert_eq!((s.curves.len(), rep.lines, rep.circles), (1, 0, 1));
    }
}
