//! Geometric Pattern: many like objects laid out over a flat face, their size going from one to
//! another across it. Here is where each goes; the engine makes them.

use construct_geom::{PRegion, PSeg};
use glam::DVec2;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

/// More than this many are not made: each is at least a face, and later steps take long.
pub const MOST: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PatternObject {
    /// Its size is its diameter.
    #[default]
    Circle,
    /// Its size is a side.
    Square,
    /// Its size is from one flat side to the one across.
    Hexagon,
    /// Three equal sides; its size is one of them.
    Triangle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PatternLayout {
    /// Rows and columns.
    #[default]
    Rectangular,
    /// Rows set off by half, each with six neighbours at the spacing.
    Triangular,
    /// The corners of a honeycomb, each with three neighbours at the spacing.
    Hexagonal,
    /// Circles round the middle, about the spacing apart along them.
    Circular,
    /// Spokes from the middle.
    Radial,
}

/// By what the size goes from the first to the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PatternGrade {
    /// From the middle of the pattern to the farthest of it.
    #[default]
    Middle,
    /// From one side to the other, along the pattern's x.
    Along,
    /// From the rim of the face inwards.
    Rim,
}

/// What a pattern is laid out by, worked out.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub object: PatternObject,
    pub layout: PatternLayout,
    pub spacing: f64,
    /// Spokes of a radial layout.
    pub spokes: u32,
    pub sizes: [f64; 2],
    pub grade: PatternGrade,
    /// 1 changes evenly; more keeps the first size for longer.
    pub spread: f64,
    /// The whole pattern turned about its middle.
    pub angle: f64,
    /// Moved from the middle of the face, along the turned pattern.
    pub offset: DVec2,
    /// Each object turned to the middle, not along the pattern.
    pub facing: bool,
    /// Nothing nearer to the rim than this.
    pub margin: f64,
    /// Only objects that lie wholly on the face.
    pub whole: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub at: DVec2,
    pub size: f64,
    pub turn: f64,
}

type Side = (DVec2, DVec2);

fn off_side(p: DVec2, (a, b): Side) -> f64 {
    let d = b - a;
    p.distance(a + d * ((p - a).dot(d) / d.length_squared().max(1e-300)).clamp(0.0, 1.0))
}

fn cross(a: Side, b: Side) -> bool {
    let turn = |p: DVec2, q: DVec2, r: DVec2| (q - p).perp_dot(r - p);
    turn(a.0, a.1, b.0) * turn(a.0, a.1, b.1) < 0.0 && turn(b.0, b.1, a.0) * turn(b.0, b.1, a.1) < 0.0
}

/// Whether a place is inside an outline given as sides in any order, holes among them.
fn inside(p: DVec2, sides: &[Side]) -> bool {
    sides.iter().filter(|(a, b)| (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x)).count() % 2 == 1
}

impl PatternObject {
    /// Its corners; none for a circle.
    pub fn corners(self, o: &Placed) -> Vec<DVec2> {
        let (n, out, from) = match self {
            PatternObject::Circle => return vec![],
            PatternObject::Square => (4, o.size / 2f64.sqrt(), PI / 4.0),
            PatternObject::Hexagon => (6, o.size / 3f64.sqrt(), PI / 6.0),
            PatternObject::Triangle => (3, o.size / 3f64.sqrt(), PI / 2.0),
        };
        (0..n).map(|k| o.at + DVec2::from_angle(o.turn + from + TAU * f64::from(k) / f64::from(n)) * out).collect()
    }

    /// The circle round it.
    fn reach(self, size: f64) -> f64 {
        match self {
            PatternObject::Circle => size / 2.0,
            PatternObject::Square => size / 2f64.sqrt(),
            PatternObject::Hexagon | PatternObject::Triangle => size / 3f64.sqrt(),
        }
    }

    pub fn area(self, size: f64) -> f64 {
        size * size
            * match self {
                PatternObject::Circle => PI / 4.0,
                PatternObject::Square => 1.0,
                PatternObject::Hexagon => 3f64.sqrt() / 2.0,
                PatternObject::Triangle => 3f64.sqrt() / 4.0,
            }
    }

    pub fn region(self, o: &Placed, tag: u32) -> PRegion {
        let c = self.corners(o);
        let n = c.len();
        let outer = if n == 0 { vec![PSeg::Circle { c: o.at, r: o.size / 2.0, tag }] } else { (0..n).map(|k| PSeg::Line { a: c[k], b: c[(k + 1) % n], tag: tag + k as u32 }).collect() };
        PRegion { outer, holes: vec![] }
    }

    fn sides(self, o: &Placed) -> Vec<Side> {
        let c = self.corners(o);
        (0..c.len()).map(|k| (c[k], c[(k + 1) % c.len()])).collect()
    }

    /// Whether two of them touch or lie over each other.
    fn meet(self, a: &Placed, b: &Placed) -> bool {
        let d = a.at.distance(b.at);
        if d >= self.reach(a.size) + self.reach(b.size) + 1e-6 {
            return false;
        }
        if self == PatternObject::Circle {
            return true;
        }
        let (p, q) = (self.corners(a), self.corners(b));
        // convex: apart if one of the sides has the other wholly beyond it
        let apart = |p: &[DVec2], q: &[DVec2]| (0..p.len()).any(|i| { let (u, v) = (p[i], p[(i + 1) % p.len()]); let n = (v - u).normalize(); q.iter().all(|c| n.perp_dot(*c - u) < -1e-6) });
        !apart(&p, &q) && !apart(&q, &p)
    }
}

/// Where the objects go on a face with this outline: its sides, in any order, holes among them.
pub fn place(l: &Layout, outline: &[Side]) -> Result<Vec<Placed>, String> {
    if !(l.spacing > 1e-6) {
        return Err("the spacing has to be more than nothing".into());
    }
    if !(l.sizes.iter().all(|s| *s >= 0.0) && l.sizes.iter().any(|s| *s > 1e-6)) {
        return Err("the sizes must not be negative, nor both nothing".into());
    }
    if !(l.spread > 0.0 && l.spread <= 100.0) {
        return Err("the spread is a number over 0, 1 for an even change".into());
    }
    if l.margin < 0.0 {
        return Err("the distance from the rim must not be negative".into());
    }
    if outline.is_empty() {
        return Err("the face has no rim to lay a pattern out in".into());
    }
    let (cos, sin) = (l.angle.cos(), l.angle.sin());
    let x = DVec2::new(cos, sin);
    let y = DVec2::new(-sin, cos);
    // the box round the face, along the pattern
    let (mut lo, mut hi) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
    for p in outline.iter().flat_map(|s| [s.0, s.1]) {
        let q = DVec2::new(p.dot(x), p.dot(y));
        (lo, hi) = (lo.min(q), hi.max(q));
    }
    let middle = (lo + hi) / 2.0 + l.offset;
    let biggest = l.object.reach(l.sizes[0].max(l.sizes[1]));
    // as far as anything of it could touch the face
    let half = (hi - middle).max(middle - lo) + DVec2::splat(biggest);
    let far = half.length();
    let rows = |step: f64, half: f64| (half / step).ceil() as i64;
    // (looked at before a list is made of them)
    let about = match l.layout {
        PatternLayout::Radial => far / l.spacing * f64::from(l.spokes),
        _ => 4.0 * half.x * half.y / (l.spacing * l.spacing),
    };
    if about > 40.0 * MOST as f64 {
        return Err(format!("this comes to about {about:.0} objects, and at most {MOST} are made: take a larger spacing"));
    }
    let mut at: Vec<DVec2> = vec![];
    match l.layout {
        PatternLayout::Rectangular => {
            let (n, m) = (rows(l.spacing, half.x), rows(l.spacing, half.y));
            for j in -m..=m {
                at.extend((-n..=n).map(|i| DVec2::new(i as f64, j as f64) * l.spacing));
            }
        }
        PatternLayout::Triangular | PatternLayout::Hexagonal => {
            let comb = l.layout == PatternLayout::Hexagonal;
            let up = l.spacing * 3f64.sqrt() / 2.0;
            let (n, m) = (rows(l.spacing, half.x) + 1, rows(up, half.y));
            for j in -m..=m {
                for i in -n..=n {
                    // two of these three sorts make a honeycomb, the third is the middle of its cells
                    let slant = i - j.div_euclid(2);
                    if comb && (slant - j).rem_euclid(3) == 0 {
                        continue;
                    }
                    at.push(DVec2::new((i as f64 + j.rem_euclid(2) as f64 / 2.0) * l.spacing, j as f64 * up));
                }
            }
        }
        PatternLayout::Circular => {
            at.push(DVec2::ZERO);
            for k in 1..=rows(l.spacing, far) {
                let r = k as f64 * l.spacing;
                let n = (TAU * r / l.spacing).round() as i64;
                at.extend((0..n).map(|i| DVec2::from_angle(TAU * i as f64 / n as f64) * r));
            }
        }
        PatternLayout::Radial => {
            if l.spokes < 2 {
                return Err("a radial pattern has two spokes or more".into());
            }
            at.push(DVec2::ZERO);
            for k in 1..=rows(l.spacing, far) {
                at.extend((0..l.spokes).map(|i| DVec2::from_angle(TAU * f64::from(i) / f64::from(l.spokes)) * (k as f64 * l.spacing)));
            }
        }
    }
    let rim = |p: DVec2| outline.iter().map(|s| off_side(p, *s)).fold(f64::INFINITY, f64::min);
    // each with how far it is on its way from the first size to the second, not yet from 0 to 1
    let mut on: Vec<(DVec2, f64, f64)> = at
        .into_iter()
        .filter_map(|q| {
            let p = x * (middle.x + q.x) + y * (middle.y + q.y);
            let within = inside(p, outline);
            let rim = rim(p);
            if !within && (l.whole || rim > biggest) {
                return None;
            }
            let way = match l.grade {
                PatternGrade::Middle => q.length(),
                PatternGrade::Along => q.x,
                PatternGrade::Rim => if within { rim } else { 0.0 },
            };
            Some((q, if within { rim } else { -rim }, way))
        })
        .collect();
    // over the face, not over the objects on it: one more of them must not change the others
    let (first, last) = match l.grade {
        PatternGrade::Middle => (0.0, outline.iter().flat_map(|s| [s.0, s.1]).map(|p| DVec2::new(p.dot(x), p.dot(y)).distance(middle)).fold(0.0, f64::max)),
        PatternGrade::Along => (lo.x - middle.x, hi.x - middle.x),
        PatternGrade::Rim => (0.0, on.iter().map(|o| o.2).fold(0.0, f64::max)),
    };
    on.iter_mut().for_each(|o| o.2 = if last - first > 1e-9 { ((o.2 - first) / (last - first)).clamp(0.0, 1.0) } else { 0.0 });
    let mut out: Vec<Placed> = vec![];
    for (q, rim, t) in on {
        let size = l.sizes[0] + (l.sizes[1] - l.sizes[0]) * t.powf(l.spread);
        if size < 1e-3 {
            continue;
        }
        let turn = l.angle + if l.facing && q.length() > 1e-9 { q.to_angle() - PI / 2.0 } else { 0.0 };
        let o = Placed { at: x * (middle.x + q.x) + y * (middle.y + q.y), size, turn };
        let reach = l.object.reach(size);
        // a hair, so that nothing touches the rim
        let clear = l.margin.max(1e-6);
        if l.whole && rim < reach + clear {
            // too near for the circle round it: looked at by its sides
            let sides = l.object.sides(&o);
            let free = !sides.is_empty() && outline.iter().all(|s| sides.iter().all(|e| !cross(*e, *s) && off_side(e.0, *s) >= clear && off_side(s.0, *e) >= clear && off_side(s.1, *e) >= clear)) && !outline.iter().any(|s| contains(&sides, s.0));
            if !free {
                continue;
            }
        } else if !l.whole && rim < -reach {
            continue;
        }
        out.push(o);
        if out.len() > MOST {
            return Err(format!("this comes to more than {MOST} objects: take a larger spacing"));
        }
    }
    if out.is_empty() {
        return Err("nothing of the pattern fits on the face: take smaller objects, or let them run over the rim".into());
    }
    // none may run into another
    let cell = 2.0 * biggest + 1e-6;
    let key = |p: DVec2| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64);
    let mut there: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, o) in out.iter().enumerate() {
        let (a, b) = key(o.at);
        for d in 0..9 {
            if let Some(j) = there.get(&(a + d % 3 - 1, b + d / 3 - 1)).into_iter().flatten().find(|j| l.object.meet(&out[**j], o)) {
                return Err(format!("objects of {:.3} and {:.3} mm run into each other, {:.3} mm apart: take a larger spacing or smaller ones", out[*j].size, o.size, out[*j].at.distance(o.at)));
            }
        }
        there.entry((a, b)).or_default().push(i);
    }
    Ok(out)
}

fn contains(convex: &[Side], p: DVec2) -> bool {
    convex.iter().all(|(a, b)| (*b - *a).perp_dot(p - *a) >= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, h: f64) -> Vec<Side> {
        let c = [DVec2::ZERO, DVec2::new(w, 0.0), DVec2::new(w, h), DVec2::new(0.0, h)];
        (0..4).map(|i| (c[i], c[(i + 1) % 4])).collect()
    }

    fn plain() -> Layout {
        Layout { object: PatternObject::Circle, layout: PatternLayout::Rectangular, spacing: 10.0, spokes: 12, sizes: [4.0, 4.0], grade: PatternGrade::Middle, spread: 1.0, angle: 0.0, offset: DVec2::ZERO, facing: false, margin: 0.0, whole: true }
    }

    #[test]
    fn rows_fill_a_rectangle() {
        // 100 by 60, from its middle: 0, ±10 … ±40 by 0, ±10, ±20; those at ±50 and ±30 are on the rim
        let p = place(&plain(), &rect(100.0, 60.0)).unwrap();
        assert_eq!(p.len(), 9 * 5);
        assert!(p.iter().any(|o| o.at == DVec2::new(10.0, 10.0)));
        // over the rim as well: 11 by 7
        assert_eq!(place(&Layout { whole: false, ..plain() }, &rect(100.0, 60.0)).unwrap().len(), 77);
        // set off by half a step there are 10 by 5, and with 4 mm to the rim still, with 4 it is too near
        let half = Layout { offset: DVec2::new(5.0, 0.0), ..plain() };
        assert_eq!(place(&half, &rect(100.0, 60.0)).unwrap().len(), 50);
        assert_eq!(place(&Layout { margin: 2.9, ..half.clone() }, &rect(100.0, 60.0)).unwrap().len(), 50);
        assert_eq!(place(&Layout { margin: 3.1, ..half }, &rect(100.0, 60.0)).unwrap().len(), 40);
    }

    #[test]
    fn a_hole_in_the_face_is_kept_clear() {
        let mut o = rect(100.0, 60.0);
        o.extend(rect(20.0, 20.0).into_iter().map(|(a, b)| (a + DVec2::new(40.0, 20.0), b + DVec2::new(40.0, 20.0))));
        // the middle one and the eight on the rim of the hole are left out
        assert_eq!(place(&plain(), &o).unwrap().len(), 45 - 9);
    }

    #[test]
    fn neighbours_are_at_the_spacing() {
        for (layout, near) in [(PatternLayout::Rectangular, 4), (PatternLayout::Triangular, 6), (PatternLayout::Hexagonal, 3)] {
            for angle in [0.0, 0.3] {
                let p = place(&Layout { layout, angle, spacing: 5.0, sizes: [2.0; 2], ..plain() }, &rect(100.0, 100.0)).unwrap();
                let mid = DVec2::splat(50.0);
                for o in p.iter().filter(|o| o.at.distance(mid) < 25.0) {
                    let mut d: Vec<f64> = p.iter().map(|q| q.at.distance(o.at)).filter(|d| *d > 0.0).collect();
                    d.sort_by(f64::total_cmp);
                    assert!((0..near).all(|k| (d[k] - 5.0).abs() < 1e-9) && d[near] > 5.1, "{layout:?}: {:?}", &d[..near + 1]);
                }
            }
        }
    }

    #[test]
    fn sizes_go_from_one_to_the_other() {
        let l = Layout { sizes: [2.0, 8.0], ..plain() };
        let p = place(&l, &rect(100.0, 60.0)).unwrap();
        let of = |p: &[Placed], x: f64, y: f64| p.iter().find(|o| o.at.distance(DVec2::new(50.0 + x, 30.0 + y)) < 1e-9).unwrap().size;
        assert!((of(&p, 0.0, 0.0) - 2.0).abs() < 1e-12);
        assert!((of(&p, 30.0, 0.0) - (2.0 + 6.0 * 30.0 / 50f64.hypot(30.0))).abs() < 1e-9);
        // from side to side, squared
        let p = place(&Layout { grade: PatternGrade::Along, spread: 2.0, ..l.clone() }, &rect(100.0, 60.0)).unwrap();
        let step = of(&p, 0.0, 0.0);
        assert!((step - 3.5).abs() < 1e-9, "{step}");
        // from the rim: alike at the same distance from it
        let p = place(&Layout { grade: PatternGrade::Rim, ..l }, &rect(100.0, 60.0)).unwrap();
        assert!((of(&p, 40.0, 0.0) - of(&p, 0.0, 20.0)).abs() < 1e-9 && of(&p, 0.0, 0.0) > of(&p, 0.0, 10.0));
    }

    #[test]
    fn what_runs_into_another_is_refused() {
        assert!(place(&Layout { sizes: [10.5; 2], ..plain() }, &rect(100.0, 60.0)).unwrap_err().contains("run into each other"));
        // squares fit side by side where the circles round them would not
        let l = Layout { object: PatternObject::Square, sizes: [9.0; 2], ..plain() };
        let p = place(&l, &rect(100.0, 60.0)).unwrap();
        assert_eq!(p.len(), 45);
        // to 0.6 mm from the rim, though the circle round one reaches beyond it
        assert_eq!(place(&l, &rect(90.2, 50.2)).unwrap().len(), 45);
        assert_eq!(place(&l, &rect(88.9, 48.9)).unwrap().len(), 7 * 3);
        assert!(place(&Layout { angle: 0.0, facing: true, ..l }, &rect(100.0, 60.0)).is_err());
        for bad in [Layout { spacing: 0.0, ..plain() }, Layout { sizes: [0.0; 2], ..plain() }, Layout { spacing: 0.01, sizes: [0.005; 2], ..plain() }, Layout { sizes: [70.0; 2], spacing: 80.0, ..plain() }, Layout { spread: f64::NAN, ..plain() }] {
            assert!(place(&bad, &rect(100.0, 60.0)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn circles_and_spokes() {
        let l = Layout { layout: PatternLayout::Circular, spacing: 10.0, sizes: [3.0; 2], ..plain() };
        // round 100: 1 in the middle, then 6, 13, 19, 25 at 10 to 40
        assert_eq!(place(&l, &rect(100.0, 100.0)).unwrap().iter().filter(|o| o.at.distance(DVec2::splat(50.0)) < 41.0).count(), 1 + 6 + 13 + 19 + 25);
        let l = Layout { layout: PatternLayout::Radial, spokes: 8, object: PatternObject::Triangle, facing: true, ..l };
        let p = place(&l, &rect(100.0, 100.0)).unwrap();
        assert_eq!(p.len(), 1 + 8 * 4 + 4 * 2);
        // a corner of each looks away from the middle
        for o in &p[1..] {
            let out = (o.at - DVec2::splat(50.0)).normalize();
            assert!(PatternObject::Triangle.corners(o).iter().any(|c| (*c - o.at).normalize().dot(out) > 1.0 - 1e-9));
        }
    }

    #[test]
    fn regions_have_the_area_they_say() {
        for object in [PatternObject::Square, PatternObject::Hexagon, PatternObject::Triangle] {
            let c = object.corners(&Placed { at: DVec2::new(3.0, 4.0), size: 2.5, turn: 0.7 });
            let a: f64 = (0..c.len()).map(|i| c[i].perp_dot(c[(i + 1) % c.len()])).sum::<f64>() / 2.0;
            assert!((a - object.area(2.5)).abs() < 1e-12, "{object:?} {a}");
        }
    }
}
