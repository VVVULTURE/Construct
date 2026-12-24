//! A skin from one run of edges to another that goes on from the faces beside them.

use super::weigh::weights;
use super::*;
use construct_geom::{BlendSide, PatchFace, Patchwork};
use ogeom::geom::Surface as _;

/// Runs of edges closer than this at their ends follow each other.
const NEAR: f64 = 1e-5;
/// The most spans along one piece.
const MOST: usize = 128;

/// An edge as a run walks it.
struct Piece {
    seat: Seat,
    /// The run walks it from its end.
    back: bool,
    /// Where it begins and ends on the run, of 0 to 1.
    on: [f64; 2],
    /// At its two ends, the way the skin leaves: how much of the way off the face, and of the
    /// way along the edge, for the corner to its neighbour.
    lean: [(f64, f64); 2],
}

struct Run {
    pieces: Vec<Piece>,
    round: bool,
    meet: Meeting,
    weight: f64,
}

/// What a skin starts with at a place.
struct Start {
    at: DVec3,
    /// The way off the edge, one long unless it leans, and how it bends away from it.
    off: DVec3,
    bend: DVec3,
    normal: DVec3,
}

impl Seat {
    /// Where the edge is, the ways along it and off its face, the way the face looks, and the
    /// surface's slopes there.
    fn all(&self, f: f64) -> KResult<(DVec3, DVec3, DVec3, DVec3, [f64; 2])> {
        let (q, t, n) = self.at(f)?;
        let on = ogeom::algo::project_on_surface(&self.surface, p(q), 32, T).map_err(err)?.parameters;
        Ok((q, t, t.cross(n).normalize_or_zero(), n, [on.0, on.1]))
    }

    /// How the surface bends along a way in it: the part of its second derivative that stands
    /// off the surface.
    fn bend(&self, [a, b]: [f64; 2], n: DVec3, way: DVec3) -> KResult<DVec3> {
        let (du, dv) = self.surface.d1_at(a, b, T).map_err(err)?;
        let (uu, uv, vv) = self.surface.d2_at(a, b, T).map_err(err)?;
        let (du, dv) = (gv(du), gv(dv));
        let (e, f, g) = (du.dot(du), du.dot(dv), dv.dot(dv));
        let den = e * g - f * f;
        if den < 1e-24 {
            return Ok(DVec3::ZERO);
        }
        let (x, y) = (way.dot(du), way.dot(dv));
        let (s, t) = ((x * g - y * f) / den, (y * e - x * f) / den);
        Ok(n * (gv(uu) * (s * s) + gv(uv) * (2.0 * s * t) + gv(vv) * (t * t)).dot(n))
    }
}

impl Run {
    fn place(&self, s: f64) -> (usize, f64) {
        let s = if self.round { s.rem_euclid(1.0) } else { s.clamp(0.0, 1.0) };
        let k = self.pieces.iter().position(|q| s <= q.on[1]).unwrap_or(self.pieces.len() - 1);
        (k, ((s - self.pieces[k].on[0]) / (self.pieces[k].on[1] - self.pieces[k].on[0])).clamp(0.0, 1.0))
    }

    fn point(&self, s: f64) -> KResult<DVec3> {
        let (k, f) = self.place(s);
        let q = &self.pieces[k];
        Ok(q.seat.at(if q.back { 1.0 - f } else { f })?.0)
    }

    /// What the skin starts with on a piece, a fraction along it.
    fn start(&self, k: usize, f: f64) -> KResult<Start> {
        let q = &self.pieces[k];
        let (at, t, d, n, on) = q.seat.all(if q.back { 1.0 - f } else { f })?;
        if self.meet == Meeting::Touch {
            return Ok(Start { at, off: DVec3::ZERO, bend: DVec3::ZERO, normal: n });
        }
        let [(a0, b0), (a1, b1)] = q.lean;
        let off = d * (a0 + (a1 - a0) * f) + t * (b0 + (b1 - b0) * f);
        let bend = if self.meet == Meeting::Curvature { q.seat.bend(on, n, off)? } else { DVec3::ZERO };
        Ok(Start { at, off, bend, normal: n })
    }

    /// Begun at another place, and walked the other way round if asked.
    fn turned(&mut self, back: bool, from: f64) {
        if back {
            self.pieces.reverse();
            for q in &mut self.pieces {
                q.back = !q.back;
                q.on = [1.0 - q.on[1], 1.0 - q.on[0]];
                q.lean.reverse();
            }
        }
        if from > 0.0 {
            // (`from` is on a joint between two pieces)
            let k = self.pieces.iter().position(|q| q.on[1] > from + 1e-9).unwrap_or(0);
            let by = self.pieces[k].on[0];
            self.pieces.rotate_left(k);
            for q in &mut self.pieces {
                let long = q.on[1] - q.on[0];
                let a = (q.on[0] - by).rem_euclid(1.0);
                q.on = [if a > 1.0 - 1e-12 { 0.0 } else { a }, 0.0];
                q.on[1] = q.on[0] + long;
            }
        }
    }

    /// Cuts the piece at a place in two, unless there is a joint already.
    fn cut(&mut self, s: f64) {
        if self.pieces.iter().any(|q| (q.on[0] - s).abs() < 1e-7 || (q.on[1] - s).abs() < 1e-7) {
            return;
        }
        let (k, f) = self.place(s);
        let q = &mut self.pieces[k];
        let (from, to) = q.seat.range;
        let at = from + (to - from) * if q.back { 1.0 - f } else { f };
        let mid = [q.lean[0].0 + (q.lean[1].0 - q.lean[0].0) * f, q.lean[0].1 + (q.lean[1].1 - q.lean[0].1) * f];
        let half = |lo: f64, hi: f64| Seat { edge: q.seat.edge.clone(), surface: q.seat.surface.clone(), curve: q.seat.curve.clone(), range: (lo, hi), ahead: q.seat.ahead, side: q.seat.side };
        let (a, b) = if q.back { (half(at, to), half(from, at)) } else { (half(from, at), half(at, to)) };
        let first = Piece { seat: a, back: q.back, on: [q.on[0], s], lean: [q.lean[0], (mid[0], mid[1])] };
        let second = Piece { seat: b, back: q.back, on: [s, q.on[1]], lean: [(mid[0], mid[1]), q.lean[1]] };
        self.pieces.splice(k..=k, [first, second]);
    }

    /// At each corner of the run, one way for both pieces to leave that lies in both faces.
    fn lean(&mut self) -> KResult<()> {
        if self.meet == Meeting::Touch {
            return Ok(());
        }
        let n = self.pieces.len();
        for k in 0..if self.round { n } else { n - 1 } {
            let o = (k + 1) % n;
            let end = |q: &Piece, f: f64| q.seat.all(if q.back { 1.0 - f } else { f });
            let ((_, t1, d1, n1, _), (_, t2, d2, n2, _)) = (end(&self.pieces[k], 1.0)?, end(&self.pieces[o], 0.0)?);
            let line = n1.cross(n2);
            let mut way = DVec3::ZERO;
            if line.length() > 1e-5 {
                let l = line.normalize();
                let l = if l.dot(d1 + d2) < 0.0 { -l } else { l };
                if l.dot(d1) > 0.1 && l.dot(d2) > 0.1 {
                    way = l * 2.0 / (l.dot(d1) + l.dot(d2));
                }
            }
            if way == DVec3::ZERO && line.length() < 0.02 && d1.dot(d2) > -0.9 {
                way = (d1 + d2) / (1.0 + d1.dot(d2));
            }
            if way == DVec3::ZERO {
                return Err(KernelError::Invalid("at a corner of the edges the faces beside them do not go on the same way; let the skin only touch that side, or take the edges in two goes".into()));
            }
            self.pieces[k].lean[1] = (way.dot(d1), way.dot(t1));
            self.pieces[o].lean[0] = (way.dot(d2), way.dot(t2));
        }
        Ok(())
    }
}

/// Control points of a cubic spline over so many equal spans through places, with the slopes at
/// its ends; for several such lines at once.
fn through(rows: &[Vec<DVec3>], from: &[DVec3], to: &[DVec3]) -> Vec<Vec<DVec3>> {
    let n = rows.len() - 1;
    let size = n + 3;
    let mut a = vec![vec![0.0; size]; size];
    let mut b: Vec<&[DVec3]> = vec![];
    for (i, r) in rows.iter().enumerate() {
        let k = i.min(n - 1);
        let (w, _) = weights(n, k, i as f64);
        (0..4).for_each(|x| a[i][k + x] = w[x]);
        b.push(r);
    }
    for (i, (k, t, r)) in [(0, 0.0, from), (n - 1, n as f64, to)].into_iter().enumerate() {
        let (_, w) = weights(n, k, t);
        (0..4).for_each(|x| a[n + 1 + i][k + x] = w[x]);
        b.push(r);
    }
    let mut b: Vec<Vec<DVec3>> = b.into_iter().map(<[DVec3]>::to_vec).collect();
    for c in 0..size {
        let best = (c..size).max_by(|x, y| a[*x][c].abs().total_cmp(&a[*y][c].abs())).unwrap_or(c);
        a.swap(c, best);
        b.swap(c, best);
        for r in c + 1..size {
            let m = a[r][c] / a[c][c];
            if m != 0.0 {
                let (up, low) = a.split_at_mut(r);
                (c..size).for_each(|x| low[0][x] -= m * up[c][x]);
                let (up, low) = b.split_at_mut(r);
                low[0].iter_mut().zip(&up[c]).for_each(|(l, u)| *l -= *u * m);
            }
        }
    }
    for c in (0..size).rev() {
        for x in c + 1..size {
            let (low, up) = b.split_at_mut(x);
            let m = a[c][x];
            low[c].iter_mut().zip(&up[0]).for_each(|(l, u)| *l -= *u * m);
        }
        b[c].iter_mut().for_each(|v| *v /= a[c][c]);
    }
    b
}

/// The control points across, from one start to the other: one cubic span, or three where a side
/// is to bend as its face does, since three points on each side then have their own say.
fn across(a: &Start, b: &Start, weight: [f64; 2], meet: [Meeting; 2]) -> KResult<Vec<DVec3>> {
    let gap = b.at - a.at;
    let long = gap.length();
    if long < 1e-6 {
        return Err(KernelError::Invalid("the two sides touch each other; leave out what they share".into()));
    }
    let touch = meet.map(|m| m == Meeting::Touch);
    // slopes at the ends, for one span; one that is free is taken so that it bends nowhere there
    let (mut u, mut v) = (a.off * (long * weight[0]), -b.off * (long * weight[1]));
    match touch {
        [true, true] => (u, v) = (gap, gap),
        [true, false] => u = (gap * 3.0 - v) / 2.0,
        [false, true] => v = (gap * 3.0 - u) / 2.0,
        _ => {}
    }
    if !meet.contains(&Meeting::Curvature) {
        return Ok(vec![a.at, a.at + u / 3.0, b.at - v / 3.0, b.at]);
    }
    let own = [gap * 6.0 - u * 4.0 - v * 2.0, -gap * 6.0 + u * 2.0 + v * 4.0];
    let second = [(a, weight[0], own[0]), (b, weight[1], own[1])].map(|(s, w, own)| s.bend * (long * w).powi(2) + own);
    let second = [0, 1].map(|i| if meet[i] == Meeting::Curvature { [a, b][i].bend * (long * weight[i]).powi(2) } else { second[i] }.map(|x| x / 9.0));
    let (u, v) = (u / 3.0, v / 3.0);
    // (knots 0 0 0 0 1 2 3 3 3 3)
    let c1 = a.at + u / 3.0;
    let c2 = c1 + (u + second[0] / 2.0) * (2.0 / 3.0);
    let c4 = b.at - v / 3.0;
    let c3 = c4 - (v - second[1] / 2.0) * (2.0 / 3.0);
    Ok(vec![a.at, c1, c2, c3, c4, b.at])
}

/// Whether the line from `a` to `b` goes through the inside of a triangle.
fn through_inside(a: DVec3, b: DVec3, t: &[DVec3; 3]) -> bool {
    let n = (t[1] - t[0]).cross(t[2] - t[0]);
    let (x, y) = ((a - t[0]).dot(n), (b - t[0]).dot(n));
    if x * y >= 0.0 {
        return false;
    }
    let p = a + (b - a) * (x / (x - y));
    (0..3).all(|i| (t[(i + 1) % 3] - t[i]).cross(p - t[i]).dot(n) > 1e-3 * n.length_squared())
}

impl OgeomSession {
    /// Whether a surface passes through itself, as far as coarse triangles of it tell.
    fn meets_itself(&mut self, body: BodyH) -> KResult<bool> {
        let (lo, hi) = self.bounds(body)?;
        let m = self.tessellate(body, Quality { chord: (hi - lo).length() / 200.0, angle: 0.3 })?;
        let at = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
        let mut all: Vec<([DVec3; 3], DVec3, DVec3)> = m.indices.chunks_exact(3).map(|t| [at(t[0]), at(t[1]), at(t[2])]).map(|t| (t, t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]))).collect();
        // swept along x, so that only what lies side by side is looked at
        all.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
        for (i, (s, lo, hi)) in all.iter().enumerate() {
            for (t, from, to) in all[i + 1..].iter().take_while(|o| o.1.x <= hi.x) {
                if from.y > hi.y || to.y < lo.y || from.z > hi.z || to.z < lo.z {
                    continue;
                }
                if (0..3).any(|k| through_inside(s[k], s[(k + 1) % 3], t) || through_inside(t[k], t[(k + 1) % 3], s)) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The edges of one side in turn, the first walked with its face on the right.
    fn run(&mut self, side: &BlendSide) -> KResult<Run> {
        let bad = |t: &str| KernelError::Invalid(t.into());
        if side.edges.is_empty() {
            return Err(bad("pick the edges of both sides"));
        }
        if !(side.weight > 0.0 && side.weight.is_finite()) {
            return Err(bad("a weight must be above nothing"));
        }
        let faces = self.beside(&side.edges)?;
        let mut rest = Vec::new();
        for (e, f) in side.edges.iter().zip(faces) {
            let seat = self.seat(e.edge, f.ok_or_else(|| bad("an edge of a side has no face to go on from"))?)?;
            let ends = [seat.at(0.0)?.0, seat.at(1.0)?.0];
            let long: f64 = (0..32).map(|i| Ok(seat.at(f64::from(i) / 32.0)?.0.distance(seat.at(f64::from(i + 1) / 32.0)?.0))).sum::<KResult<f64>>()?;
            rest.push((seat, ends, long));
        }
        let (seat, ends, long) = rest.remove(0);
        // the face on the right, so that the skin looks the way the face does
        let back = seat.ahead > 0.0;
        let mut tips = if back { [ends[1], ends[0]] } else { ends };
        let mut line = std::collections::VecDeque::from([(seat, back, long)]);
        while !rest.is_empty() {
            let found = rest.iter().enumerate().find_map(|(i, (_, e, _))| (0..2).find_map(|tip| (0..2).find(|x| e[*x].distance(tips[tip]) < NEAR).map(|x| (i, tip, x))));
            let (i, tip, x) = found.ok_or_else(|| bad("the edges of a side do not follow each other"))?;
            let (seat, e, long) = rest.swap_remove(i);
            tips[tip] = e[1 - x];
            // at the far tip it is walked from the end that touches, at the near one towards it
            if tip == 1 { line.push_back((seat, x == 1, long)) } else { line.push_front((seat, x == 0, long)) }
        }
        let all: f64 = line.iter().map(|l| l.2).sum();
        let mut at = 0.0;
        let pieces = line.into_iter().map(|(seat, back, long)| { let on = [at / all, (at + long) / all]; at += long; Piece { seat, back, on, lean: [(1.0, 0.0); 2] } }).collect();
        let mut run = Run { pieces, round: tips[0].distance(tips[1]) < NEAR, meet: side.meet, weight: side.weight };
        run.lean()?;
        Ok(run)
    }

    pub(super) fn blend_edges(&mut self, sides: [&BlendSide; 2]) -> KResult<OpOut> {
        let bad = |t: &str| KernelError::Invalid(t.into());
        let (mut a, mut b) = (self.run(sides[0])?, self.run(sides[1])?);
        if a.round != b.round {
            return Err(bad("either the edges of both sides go round, or of none"));
        }
        // which places belong together: such that the lines across are short as a whole
        let look = |r: &Run| (0..48).map(|i| r.point(f64::from(i) / if r.round { 48.0 } else { 47.0 })).collect::<KResult<Vec<_>>>();
        let mine = look(&a)?;
        let mean = |v: &[DVec3]| v.iter().sum::<DVec3>() / v.len() as f64;
        let mid = mean(&mine);
        let off = |r: &Run, back: bool, from: f64| -> KResult<f64> {
            let to = (0..mine.len()).map(|i| { let s = i as f64 / if r.round { 48.0 } else { 47.0 }; r.point(if back { 1.0 - s - if r.round { 1.0 - from } else { 0.0 } } else { s + from }) }).collect::<KResult<Vec<_>>>()?;
            // (rings by their shape, so that one beside the other is not turned)
            let shift = if r.round { mean(&to) - mid } else { DVec3::ZERO };
            Ok(mine.iter().zip(&to).map(|(p, q)| (*q - *p - shift).length_squared()).sum())
        };
        let same = a.pieces.len() == b.pieces.len();
        let mut best = (f64::INFINITY, false, 0.0);
        let mut try_at = |back: bool, from: f64| -> KResult<f64> {
            let o = off(&b, back, from)?;
            if o < best.0 * (1.0 - 1e-9) {
                best = (o, back, from);
            }
            Ok(o)
        };
        if !a.round {
            for back in [false, true] {
                try_at(back, 0.0)?;
            }
        } else if same && a.pieces.len() > 1 {
            for back in [false, true] {
                for q in &b.pieces {
                    try_at(back, q.on[0])?;
                }
            }
        } else {
            for back in [false, true] {
                let mut from = (f64::INFINITY, 0.0);
                for k in 0..48 {
                    let s = f64::from(k) / 48.0;
                    let o = try_at(back, s)?;
                    if o < from.0 {
                        from = (o, s);
                    }
                }
                let (mut lo, mut hi) = (from.1 - 1.0 / 48.0, from.1 + 1.0 / 48.0);
                for _ in 0..60 {
                    let (x, y) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
                    if try_at(back, x.rem_euclid(1.0))? < try_at(back, y.rem_euclid(1.0))? { hi = y } else { lo = x }
                }
            }
        }
        let (_, back, from) = best;
        // a start at the other run's joint where there is one near
        let from = b.pieces.iter().map(|q| q.on[0]).find(|s| { let d = (s - from).abs(); d.min(1.0 - d) < 1e-6 }).unwrap_or(from);
        if from > 0.0 {
            b.cut(from);
        }
        b.turned(back, if back && from > 0.0 { 1.0 - from } else { from });
        if a.pieces.len() == b.pieces.len() && same {
            // corner to corner
            for (p, q) in a.pieces.iter_mut().zip(&mut b.pieces) {
                q.on = p.on;
            }
        } else {
            let (of_a, of_b): (Vec<f64>, Vec<f64>) = (a.pieces.iter().map(|q| q.on[0]).collect(), b.pieces.iter().map(|q| q.on[0]).collect());
            of_b.iter().for_each(|s| a.cut(*s));
            of_a.iter().for_each(|s| b.cut(*s));
        }
        if a.round && a.pieces.len() == 1 {
            a.cut(0.5);
            b.cut(0.5);
        }
        if a.pieces.len() != b.pieces.len() {
            return Err(KernelError::Failed("the two sides could not be matched".into()));
        }
        let n = a.pieces.len();
        let (weight, meet) = ([a.weight, b.weight], [a.meet, b.meet]);
        let (mut of, mut apart, mut angle) = (Patchwork::default(), 0.0f64, 0.0f64);
        let ups = if meet.contains(&Meeting::Curvature) { 3 } else { 1 };
        let mut sides: Vec<Vec<DVec3>> = vec![];
        for k in 0..n {
            let line = |f: f64| -> KResult<(Vec<DVec3>, [Start; 2])> {
                let (p, q) = (a.start(k, f)?, b.start(k, f)?);
                Ok((across(&p, &q, weight, meet)?, [p, q]))
            };
            // the slopes at the ends, from places close by
            let slope = |at: f64, h: f64| -> KResult<Vec<DVec3>> {
                let f = (0..5).map(|i| line(at + h * f64::from(i)).map(|l| l.0)).collect::<KResult<Vec<_>>>()?;
                Ok((0..ups + 3).map(|j| (f[0][j] * -25.0 + f[1][j] * 48.0 - f[2][j] * 36.0 + f[3][j] * 16.0 - f[4][j] * 3.0) / (12.0 * h)).collect())
            };
            let (from, to) = (slope(0.0, 1e-3)?, slope(1.0, -1e-3)?);
            let mut spans = 1;
            let net = loop {
                let m = spans as f64;
                let rows = (0..=spans).map(|i| line(i as f64 / m).map(|l| l.0)).collect::<KResult<Vec<_>>>()?;
                let by = |v: &[DVec3]| v.iter().map(|d| *d / m).collect::<Vec<_>>();
                let net = through(&rows, &by(&from), &by(&to));
                let (mut far, mut turn) = (0.0f64, 0.0f64);
                for i in 0..spans {
                    for t in [0.25, 0.5, 0.75] {
                        let (w, _) = weights(spans, i, i as f64 + t);
                        let here = |j: usize| (0..4).map(|x| net[i + x][j] * w[x]).sum::<DVec3>();
                        let (_, ends) = line((i as f64 + t) / m)?;
                        let last = ups + 2;
                        for (e, (s, (edge, next))) in ends.iter().zip([(0, 1), (last, last - 1)]).enumerate() {
                            far = far.max(here(edge).distance(s.at));
                            if meet[e] != Meeting::Touch {
                                turn = turn.max((here(next) - here(edge)).normalize_or_zero().dot(s.normal).abs());
                            }
                        }
                    }
                }
                if far < 2e-7 && turn < 1e-5 || spans >= MOST {
                    (apart, angle) = (apart.max(far), angle.max(turn));
                    break net;
                }
                spans *= 2;
            };
            // the line across at a joint is one for both
            sides.push(net[0].clone());
            if k + 1 == n && !a.round {
                sides.push(net[spans + 2].clone());
            }
            of.faces.push(PatchFace { spans: [spans, ups], net: net.concat(), sides: [(0, true); 4] });
        }
        let lines = sides.len();
        for s in &sides {
            of.points.extend([s[0], s[s.len() - 1]]);
        }
        for (k, s) in sides.into_iter().enumerate() {
            of.curves.push(([2 * k, 2 * k + 1], s));
        }
        for k in 0..n {
            let next = (k + 1) % lines;
            let f = &mut of.faces[k];
            let w = f.spans[1] + 3;
            // to the last bit the same line on both faces
            let other = of.curves[next].1.clone();
            let at = f.net.len() - w;
            f.net[at..].copy_from_slice(&other);
            let rim = |j: usize| (0..f.spans[0] + 3).map(|i| f.net[i * w + j]).collect::<Vec<_>>();
            let (low, high) = (rim(0), rim(w - 1));
            let c = of.curves.len();
            of.curves.push(([2 * k, 2 * next], low));
            of.curves.push(([2 * k + 1, 2 * next + 1], high));
            of.faces[k].sides = [(c, true), (next, true), (c + 1, false), (k, false)];
        }
        let mut out = self.patchwork(&of)?;
        for (i, f) in out.lineage.faces.iter_mut().enumerate() {
            f.1 = vec![Parent::Role(if i == 0 { "blend".into() } else { format!("blend{i}") })];
        }
        if !self.check(out.body)?.is_empty() {
            return Err(bad("a skin between these edges would fold over at its rim. Take the other face at one side, less weight, or edges that lie across from each other"));
        }
        if self.meets_itself(out.body)? {
            out.warnings.push("the skin passes through itself; the other face at one side or less weight can mend that".into());
        }
        if apart > 1e-5 {
            out.warnings.push(format!("the skin stands up to {apart:.5} mm off its edges"));
        }
        if angle > 1e-3 {
            out.warnings.push(format!("the skin leaves its faces at up to {:.2} degrees", angle.to_degrees()));
        }
        Ok(out)
    }
}
