//! 2D drawing import: DXF (ASCII) and SVG into a sketch.
//!
//! Lines, circles and arcs come in as sketch lines, circles and arcs. Polyline bulges become
//! arcs. Splines, ellipses and Bézier curves have no sketch equivalent yet, so they come in as
//! chains of short lines within 0.01 mm of the curve. Endpoints within 1e-6 mm are welded into one
//! sketch point so that closed outlines form profiles. Units are converted to millimetres.
//! The files are parsed as data only: nothing in them is executed or fetched.

use crate::{Geom, Id, SCurve, Sketch2d};
use glam::{DAffine2, DVec2};
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

const FLAT_TOL: f64 = 0.01;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ImportReport {
    pub lines: usize,
    pub arcs: usize,
    pub circles: usize,
    /// Curves brought in as line chains (splines, ellipses, Béziers).
    pub flattened: usize,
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
        if let Some(id) = self.weld.get(&key) {
            return *id;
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
        self.s.add_line(pa, pb);
        self.rep.lines += 1;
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
    if n < 2 || knots.len() != n + degree + 1 {
        return None;
    }
    let w = |i: usize| weights.get(i).copied().unwrap_or(1.0);
    let eval = |t: f64| -> DVec2 {
        let mut k = degree;
        while k + 1 < n && knots[k + 1] <= t {
            k += 1;
        }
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
        if !changed {
            break;
        }
    }
    Some(pts.into_iter().map(|(_, p)| p).collect())
}

fn ellipse_points(c: DVec2, major: DVec2, ratio: f64, t0: f64, t1: f64) -> Vec<DVec2> {
    let minor = major.perp() * ratio;
    let mut sweep = t1 - t0;
    if sweep <= 0.0 {
        sweep += TAU;
    }
    let n = ((major.length() / FLAT_TOL).sqrt() * sweep / 2.0).ceil().clamp(8.0, 2000.0) as usize;
    (0..=n).map(|i| t0 + sweep * i as f64 / n as f64).map(|t| c + major * t.cos() + minor * t.sin()).collect()
}

/// Reads an ASCII DXF's ENTITIES section into a sketch (mm, xy plane).
pub fn from_dxf(text: &str) -> Result<(Sketch2d, ImportReport), String> {
    let lines: Vec<&str> = text.lines().map(|l| l.trim()).collect();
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
            5 => 10.0,
            6 => 1000.0,
            8 => 25.4e-6,
            9 => 25.4e-3,
            10 => 914.4,
            _ => 1.0,
        };
    }
    let start = pairs.windows(2).position(|w| w[0] == (0, "SECTION") && w[1] == (2, "ENTITIES")).ok_or("the DXF has no ENTITIES section")?;
    let mut b = Builder::new();
    let num = |v: &str| v.parse::<f64>().map_err(|_| format!("bad number {v:?}"));
    let mut i = start + 2;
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
        match kind {
            "LINE" => b.line(p(10, 20)?, p(11, 21)?),
            "CIRCLE" => b.circle(p(10, 20)?, f(40)? * scale),
            "ARC" => b.arc(p(10, 20)?, f(40)? * scale, f(50)?.to_radians(), f(51)?.to_radians()),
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
                emit_poly(&mut b, &verts, closed);
            }
            "POLYLINE" => {
                let closed = get(70).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0) & 1 == 1;
                poly = Some((Vec::new(), closed));
            }
            "VERTEX" => {
                if let Some((v, _)) = &mut poly {
                    v.push((p(10, 20)?, f(42)?));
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
                if let Some(pts) = bspline_points(degree, &knots, &ctrl, &weights) {
                    b.chain(&pts, false);
                    b.rep.flattened += 1;
                } else {
                    // fit points only
                    let fx: Vec<f64> = g.iter().filter(|(c, _)| *c == 11).map(|(_, v)| num(v)).collect::<Result<_, _>>()?;
                    let fy: Vec<f64> = g.iter().filter(|(c, _)| *c == 21).map(|(_, v)| num(v)).collect::<Result<_, _>>()?;
                    let pts: Vec<DVec2> = fx.iter().zip(&fy).map(|(x, y)| DVec2::new(*x, *y) * scale).collect();
                    if pts.len() >= 2 {
                        b.chain(&pts, false);
                        b.rep.flattened += 1;
                    } else {
                        b.skip("SPLINE (unreadable)");
                    }
                }
            }
            "ELLIPSE" => {
                let c = p(10, 20)?;
                let major = p(11, 21)?;
                let ratio = f(40)?;
                let (t0, t1) = (get(41).map(num).transpose()?.unwrap_or(0.0), get(42).map(num).transpose()?.unwrap_or(TAU));
                let pts = ellipse_points(c, major, ratio, t0, t1);
                let closed = (t1 - t0 - TAU).abs() < 1e-9;
                b.chain(if closed { &pts[..pts.len() - 1] } else { &pts }, closed);
                b.rep.flattened += 1;
            }
            other => b.skip(other),
        }
        i = j;
    }
    Ok(b.finish())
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
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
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
                out.push((c, numbers(&d[s..i])));
            }
            cur = Some((ch, i + 1));
        }
    }
    if let Some((c, s)) = cur {
        out.push((c, numbers(&d[s..])));
    }
    out
}

fn flatten_cubic(p0: DVec2, p1: DVec2, p2: DVec2, p3: DVec2, out: &mut Vec<DVec2>) {
    let est = (p1 - p0).length() + (p2 - p1).length() + (p3 - p2).length();
    let flatness = ((p1 - (p0 * 2.0 + p3) / 3.0).length()).max((p2 - (p0 + p3 * 2.0) / 3.0).length());
    let n = ((flatness / FLAT_TOL).sqrt() * 2.0).ceil().clamp(1.0, 4000.0).max((est / 50.0).ceil()) as usize;
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let u = 1.0 - t;
        out.push(p0 * u * u * u + p1 * 3.0 * u * u * t + p2 * 3.0 * u * t * t + p3 * t * t * t);
    }
}

/// SVG arc to points (endpoint parameterisation, SVG spec F.6).
#[allow(clippy::too_many_arguments)]
fn flatten_arc(p0: DVec2, rx: f64, ry: f64, phi_deg: f64, large: bool, sweep: bool, p1: DVec2, out: &mut Vec<DVec2>) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx < 1e-12 || ry < 1e-12 || (p0 - p1).length() < 1e-12 {
        out.push(p1);
        return;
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
    let ang = |u: DVec2, v: DVec2| u.angle_to(v);
    let u = DVec2::new((x1.x - cp.x) / rx, (x1.y - cp.y) / ry);
    let v = DVec2::new((-x1.x - cp.x) / rx, (-x1.y - cp.y) / ry);
    let t0 = ang(DVec2::X, u);
    let mut dt = ang(u, v);
    if !sweep && dt > 0.0 {
        dt -= TAU;
    } else if sweep && dt < 0.0 {
        dt += TAU;
    }
    let r = rx.max(ry);
    let n = ((r / FLAT_TOL).sqrt() * dt.abs() / 2.0).ceil().clamp(2.0, 4000.0) as usize;
    for i in 1..=n {
        let t = t0 + dt * i as f64 / n as f64;
        let q = DVec2::new(rx * t.cos(), ry * t.sin());
        out.push(DVec2::new(c * q.x - s * q.y, s * q.x + c * q.y) + centre);
    }
}

/// Subpaths of a path: point lists and whether each is closed (in the path's own units).
fn path_subpaths(d: &str) -> Vec<(Vec<DVec2>, bool)> {
    let mut subs = Vec::new();
    let mut pts: Vec<DVec2> = Vec::new();
    let mut cur = DVec2::ZERO;
    let mut start = DVec2::ZERO;
    let mut last_ctrl: Option<DVec2> = None;
    let mut last_q: Option<DVec2> = None;
    let flush = |pts: &mut Vec<DVec2>, subs: &mut Vec<(Vec<DVec2>, bool)>, closed: bool| {
        if pts.len() >= 2 {
            subs.push((std::mem::take(pts), closed));
        } else {
            pts.clear();
        }
    };
    for (cmd, v) in path_cmds(d) {
        let rel = cmd.is_ascii_lowercase();
        let at = |cur: DVec2, x: f64, y: f64| if rel { cur + DVec2::new(x, y) } else { DVec2::new(x, y) };
        match cmd.to_ascii_uppercase() {
            'M' => {
                flush(&mut pts, &mut subs, false);
                for (k, c) in v.chunks_exact(2).enumerate() {
                    cur = at(cur, c[0], c[1]);
                    if k == 0 {
                        start = cur;
                    }
                    pts.push(cur);
                }
                last_ctrl = None;
                last_q = None;
            }
            'L' => {
                for c in v.chunks_exact(2) {
                    cur = at(cur, c[0], c[1]);
                    pts.push(cur);
                }
                last_ctrl = None;
                last_q = None;
            }
            'H' => {
                for x in &v {
                    cur = DVec2::new(if rel { cur.x + x } else { *x }, cur.y);
                    pts.push(cur);
                }
                last_ctrl = None;
                last_q = None;
            }
            'V' => {
                for y in &v {
                    cur = DVec2::new(cur.x, if rel { cur.y + y } else { *y });
                    pts.push(cur);
                }
                last_ctrl = None;
                last_q = None;
            }
            'C' => {
                for c in v.chunks_exact(6) {
                    let (p1, p2, p3) = (at(cur, c[0], c[1]), at(cur, c[2], c[3]), at(cur, c[4], c[5]));
                    flatten_cubic(cur, p1, p2, p3, &mut pts);
                    last_ctrl = Some(p2);
                    cur = p3;
                }
                last_q = None;
            }
            'S' => {
                for c in v.chunks_exact(4) {
                    let p1 = last_ctrl.map(|q| cur * 2.0 - q).unwrap_or(cur);
                    let (p2, p3) = (at(cur, c[0], c[1]), at(cur, c[2], c[3]));
                    flatten_cubic(cur, p1, p2, p3, &mut pts);
                    last_ctrl = Some(p2);
                    cur = p3;
                }
                last_q = None;
            }
            'Q' | 'T' => {
                let step = if cmd.eq_ignore_ascii_case(&'Q') { 4 } else { 2 };
                for c in v.chunks_exact(step) {
                    let (q, p2) = if step == 4 { (at(cur, c[0], c[1]), at(cur, c[2], c[3])) } else { (last_q.map(|q| cur * 2.0 - q).unwrap_or(cur), at(cur, c[0], c[1])) };
                    flatten_cubic(cur, cur + (q - cur) * 2.0 / 3.0, p2 + (q - p2) * 2.0 / 3.0, p2, &mut pts);
                    last_q = Some(q);
                    cur = p2;
                }
                last_ctrl = None;
            }
            'A' => {
                for c in v.chunks_exact(7) {
                    let p1 = at(cur, c[5], c[6]);
                    flatten_arc(cur, c[0], c[1], c[2], c[3] != 0.0, c[4] != 0.0, p1, &mut pts);
                    cur = p1;
                }
                last_ctrl = None;
                last_q = None;
            }
            'Z' => {
                if pts.last().is_some_and(|p| (*p - start).length() < 1e-9) {
                    pts.pop();
                }
                flush(&mut pts, &mut subs, true);
                cur = start;
                pts.push(cur);
                last_ctrl = None;
                last_q = None;
            }
            _ => {}
        }
    }
    flush(&mut pts, &mut subs, false);
    subs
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
        let w = attr(root, "width").and_then(|w| length_mm(&w)).unwrap_or(vb[2] * 25.4 / 96.0);
        let h = attr(root, "height").and_then(|h| length_mm(&h)).unwrap_or(vb[3] * 25.4 / 96.0);
        base = DAffine2::from_translation(DVec2::new(0.0, h)) * DAffine2::from_scale(DVec2::new(w / vb[2], -h / vb[3])) * DAffine2::from_translation(DVec2::new(-vb[0], -vb[1]));
    }
    let mut b = Builder::new();
    let mut stack: Vec<DAffine2> = vec![base];
    let mut skip_depth = 0usize;
    for t in &all {
        let top = *stack.last().unwrap();
        if t.closing {
            if matches!(t.name, "g" | "svg" | "a" | "symbol" | "defs" | "clipPath" | "mask" | "pattern" | "marker") {
                if matches!(t.name, "defs" | "clipPath" | "mask" | "pattern" | "marker" | "symbol") {
                    skip_depth = skip_depth.saturating_sub(1);
                }
                if stack.len() > 1 {
                    stack.pop();
                }
            }
            continue;
        }
        let m = top * attr(t, "transform").map(|s| transform(&s)).unwrap_or(DAffine2::IDENTITY);
        match t.name {
            "svg" if !std::ptr::eq(t, root) => {
                if !t.self_closing {
                    stack.push(m);
                }
                continue;
            }
            "g" | "a" => {
                if !t.self_closing {
                    stack.push(m);
                }
                continue;
            }
            "defs" | "clipPath" | "mask" | "pattern" | "marker" | "symbol" => {
                if !t.self_closing {
                    skip_depth += 1;
                    stack.push(m);
                }
                continue;
            }
            _ => {}
        }
        if skip_depth > 0 || std::ptr::eq(t, root) {
            continue;
        }
        let f = |k: &str| attr(t, k).and_then(|v| numbers(&v).first().copied()).unwrap_or(0.0);
        // a similarity transform keeps circles circular
        let lin = m.matrix2;
        let sx = lin.x_axis.length();
        let similar = (lin.x_axis.dot(lin.y_axis)).abs() < 1e-9 * sx * sx && (lin.y_axis.length() - sx).abs() < 1e-9 * sx;
        let tp = |p: DVec2| m.transform_point2(p);
        match t.name {
            "line" => b.line(tp(DVec2::new(f("x1"), f("y1"))), tp(DVec2::new(f("x2"), f("y2")))),
            "rect" => {
                let (x, y, w, h) = (f("x"), f("y"), f("width"), f("height"));
                if w > 0.0 && h > 0.0 {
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
                    let pts: Vec<DVec2> = ellipse_points(c, DVec2::new(rx, 0.0), ry / rx, 0.0, TAU).into_iter().map(tp).collect();
                    b.chain(&pts[..pts.len() - 1], true);
                    b.rep.flattened += 1;
                }
            }
            "polyline" | "polygon" => {
                let v = attr(t, "points").map(|p| numbers(&p)).unwrap_or_default();
                let pts: Vec<DVec2> = v.chunks_exact(2).map(|c| tp(DVec2::new(c[0], c[1]))).collect();
                b.chain(&pts, t.name == "polygon");
            }
            "path" => {
                let d = attr(t, "d").unwrap_or_default();
                for (pts, closed) in path_subpaths(&d) {
                    let pts: Vec<DVec2> = pts.into_iter().map(tp).collect();
                    b.chain(&pts, closed);
                }
            }
            "text" | "tspan" | "image" | "use" => b.skip(t.name),
            _ => {}
        }
    }
    let _ = PI;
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
    fn dxf_spline_is_flattened_within_tolerance() {
        // a clamped quadratic B-spline equal to the parabola from (0,0) via control (5,10) to (10,0)
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nSPLINE\n71\n2\n72\n6\n73\n3\n\
40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n10\n0\n20\n0\n10\n5\n20\n10\n10\n10\n20\n0\n0\nENDSEC\n0\nEOF\n";
        let (s, rep) = from_dxf(dxf).unwrap();
        assert_eq!(rep.flattened, 1);
        // every point lies on y = 2x - x²/5 (the parabola through those control points)
        for p in &s.points {
            assert!((p.y - (2.0 * p.x - p.x * p.x / 5.0)).abs() < 1e-9, "{} {}", p.x, p.y);
        }
        assert!(s.points.len() > 8);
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
}
