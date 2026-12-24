//! Finishing steep places in level rounds. Lines a stepover apart are far apart on a steep slope,
//! and never touch an upright wall that runs along them; rounds a stepover apart in height are
//! close together just there. Where which of the two goes is decided by how much the height the
//! cutter can reach changes within a stepover.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// What is to be gone over.
pub(crate) struct Ground<'a> {
    /// The lowest the tip can go at a place, over the part and what holds it; and if something
    /// holds it, over the part alone.
    pub drop: &'a (dyn Fn(DVec2) -> f64 + Sync),
    pub part: Option<&'a (dyn Fn(DVec2) -> f64 + Sync)>,
    /// The part's outline, and how far beyond it the cutter goes on its rounds.
    pub lo: DVec2,
    pub hi: DVec2,
    pub beyond: f64,
    /// From here down to there, and heights at which there is a level face.
    pub top: f64,
    pub floor: f64,
    pub faces: &'a [f64],
    pub stepover: f64,
    /// What is steeper than this is steep (rad).
    pub limit: f64,
    pub tolerance: f64,
    pub stop: &'a AtomicBool,
}

/// One way without lifting, and whether it goes on from the end of the one before.
pub(crate) struct Way {
    pub pts: Vec<DVec3>,
    pub joined: bool,
}

/// How far around a cell the height is looked at, in cells, and how far lines and rounds overlap.
const AROUND: usize = 2;
const OVER: usize = 1;

/// The heights over the part on a grid, and where it is steep.
pub(crate) struct Slopes {
    g: Grid,
    high: Vec<f64>,
    steep: Vec<bool>,
    gentle: Vec<bool>,
}

/// Whether anything within `n` cells is so.
fn grown(g: &Grid, what: &[bool], n: usize) -> Vec<bool> {
    let near = near(n);
    par_map(g.ny, |j| (0..g.nx).map(|i| near.iter().any(|(a, b)| beside(g, i, j, *a, *b).is_some_and(|k| what[k]))).collect::<Vec<_>>()).concat()
}

/// The cells within `n` of one.
fn near(n: usize) -> Vec<(isize, isize)> {
    let n = n as isize;
    (-n..=n).flat_map(|b| (-n..=n).map(move |a| (a, b))).filter(|(a, b)| a * a + b * b <= n * n).collect()
}

fn beside(g: &Grid, i: usize, j: usize, a: isize, b: isize) -> Option<usize> {
    let (i, j) = (i.checked_add_signed(a)?, j.checked_add_signed(b)?);
    (i < g.nx && j < g.ny).then(|| g.idx(i, j))
}

impl Slopes {
    pub(crate) fn new(w: &Ground) -> Slopes {
        let (o, size) = (w.lo - DVec2::splat(w.beyond), w.hi - w.lo + DVec2::splat(2.0 * w.beyond));
        let cell = (w.stepover / AROUND as f64).max((size.x * size.y / 4e6).sqrt());
        let g = Grid { o, cell, nx: (size.x / cell).ceil() as usize + 1, ny: (size.y / cell).ceil() as usize + 1 };
        let all = |f: &(dyn Fn(DVec2) -> f64 + Sync)| par_map(g.ny, |j| (0..g.nx).map(|i| if w.stop.load(Relaxed) { 0.0 } else { f(g.centre(i, j)) }).collect::<Vec<_>>()).concat();
        let high = all(w.drop);
        let part = w.part.map(all);
        let part = part.as_ref().unwrap_or(&high);
        let rise = 2.0 * AROUND as f64 * cell * w.limit.tan();
        let near = near(AROUND);
        let steep = par_map(g.ny, |j| {
            (0..g.nx)
                .map(|i| {
                    let k = g.idx(i, j);
                    // round a clamp there is nothing to finish
                    if high[k] > part[k] + 1e-6 {
                        return false;
                    }
                    let (l, h) = near.iter().filter_map(|(a, b)| beside(&g, i, j, *a, *b)).fold((f64::MAX, f64::MIN), |(l, h), k| (l.min(part[k]), h.max(part[k])));
                    h - l > rise
                })
                .collect::<Vec<_>>()
        })
        .concat();
        let gentle = grown(&g, &steep.iter().map(|s| !s).collect::<Vec<_>>(), OVER);
        Slopes { steep: grown(&g, &steep, OVER), gentle, high, g }
    }

    fn cell(&self, p: DVec2) -> usize {
        let q = ((p - self.g.o) / self.g.cell).max(DVec2::ZERO);
        self.g.idx((q.x as usize).min(self.g.nx - 1), (q.y as usize).min(self.g.ny - 1))
    }

    /// The parts of a line that lines are to go over.
    pub(crate) fn gentle(&self, line: &[DVec3]) -> Vec<Vec<DVec3>> {
        runs(line, |p| self.gentle[self.cell(p.truncate())])
    }

    /// The rounds at one height, with what is higher on the right: whole, or in the pieces that
    /// lie where it is steep. They have at least a
    /// point for every cell.
    fn round(&self, w: &Ground, z: f64) -> Vec<Round> {
        let g = &self.g;
        let over = |h: f64| h > z + 1e-5;
        let edge = |k: usize| k % g.nx == 0 || k % g.nx == g.nx - 1 || k / g.nx == 0 || k / g.nx == g.ny - 1;
        let side: Vec<f64> = self.high.iter().enumerate().map(|(k, h)| if over(*h) && !edge(k) { 1.0 } else { -1.0 }).collect();
        let mut out = Vec::new();
        for l in contours_whole(g, &side) {
            if !l.iter().any(|p| self.steep[self.cell(*p)]) {
                continue;
            }
            // which way it goes round: what is higher is to be on the right
            let half = |p: DVec2| {
                let q = (p - g.o) / g.cell - DVec2::splat(0.5);
                // each point lies halfway between two cells, one above the height and one not
                let half = if (q.x - q.x.round()).abs() > 0.25 { DVec2::X } else { DVec2::Y } * (0.5 * g.cell);
                if side[self.cell(p - half)] < 0.0 { half } else { -half }
            };
            let turn: f64 = (0..l.len()).map(|n| (l[(n + 1) % l.len()] - l[n]).perp_dot(half(l[n]))).sum();
            let line = l.iter().map(|p| p.extend(z));
            let line: Vec<DVec3> = if turn > 0.0 { line.rev().collect() } else { line.collect() };
            for r in bridged(line, |p| self.steep[self.cell(p.truncate())], 4.0 * w.stepover) {
                // the place between the two cells is found by halving
                let mut pts: Vec<DVec2> = Vec::with_capacity(r.pts.len());
                for p in &r.pts[..r.pts.len() - r.closed as usize] {
                    let (p, half) = (p.truncate(), half(p.truncate()));
                    let (mut low, mut top) = (p - half, p + half);
                    while (top - low).length() > 0.25 * w.tolerance {
                        let m = (low + top) / 2.0;
                        if over((w.drop)(m)) { top = m } else { low = m }
                    }
                    pts.push(low);
                }
                if r.closed {
                    pts.push(pts[0]);
                }
                let mut line = vec![pts[0].extend(z)];
                for p in pts.windows(2) {
                    between(w, g.cell, z, p[0], p[1], 6, &mut line);
                }
                out.push(Round { pts: line, closed: r.closed });
            }
        }
        out
    }

    /// All rounds, from the top down, in the order they are cut in.
    pub(crate) fn rounds(&self, w: &Ground) -> Vec<Way> {
        // down to the lowest, and right down to each level face
        let count = ((w.top - w.floor) / w.stepover).ceil().max(0.0) as usize;
        let mut at: Vec<f64> = w.faces.iter().copied().filter(|z| *z > w.floor + 1e-6 && *z < w.top).chain([w.floor]).collect();
        at.extend((1..count).map(|k| w.top - k as f64 * w.stepover).filter(|z| !w.faces.iter().chain([&w.floor]).any(|f| (f - z).abs() < 0.25 * w.stepover)).collect::<Vec<_>>());
        at.sort_by(|a, b| b.total_cmp(a));
        at.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        let levels = par_map(at.len(), |k| if w.stop.load(Relaxed) { vec![] } else { self.round(w, at[k]) });
        // so far apart two rounds can be, one above the other
        let reach = w.stepover * (1.0 / w.limit.tan()).max(1.0) + 2.0 * self.g.cell;
        order(levels, reach, w.stop)
    }
}

struct Round {
    pts: Vec<DVec3>,
    closed: bool,
}

/// The pieces of a closed line of which that is so, or that lie between two such with no more than
/// `gap` between them: where it is just about steep, a round is not to be cut to crumbs.
fn bridged(mut line: Vec<DVec3>, is: impl Fn(&DVec3) -> bool, gap: f64) -> Vec<Round> {
    // begun where one that is so follows on one that is not
    let n = line.len();
    let Some(start) = (0..n).find(|k| !is(&line[*k]) && is(&line[(k + 1) % n])) else {
        line.push(line[0]);
        return if is(&line[0]) { vec![Round { pts: line, closed: true }] } else { vec![] };
    };
    line.rotate_left((start + 1) % n);
    let mut out: Vec<Vec<DVec3>> = Vec::new();
    // what came since the last piece, and how long that is
    let (mut since, mut long): (Vec<DVec3>, f64) = (vec![], 0.0);
    for p in line {
        long += since.last().or(out.last().and_then(|o| o.last())).map_or(0.0, |q| (*q - p).length());
        since.push(p);
        if !is(&p) {
            continue;
        }
        match out.last_mut() {
            Some(o) if long <= gap => o.append(&mut since),
            _ => out.push(vec![p]),
        }
        (since, long) = (vec![], 0.0);
    }
    // and from the last one round to the first
    if let (Some(first), Some(last)) = (out.first().map(|o| o[0]), out.last().and_then(|o| o.last().copied())) {
        let ends: Vec<DVec3> = std::iter::once(last).chain(since.iter().copied()).chain([first]).collect();
        if ends.windows(2).map(|w| (w[1] - w[0]).length()).sum::<f64>() <= gap {
            let mut whole = out.pop().unwrap_or_default();
            whole.append(&mut since);
            if out.is_empty() {
                whole.push(first);
                return vec![Round { pts: whole, closed: true }];
            }
            whole.append(&mut out[0]);
            out[0] = whole;
        }
    }
    out.into_iter().filter(|o| o.len() > 1).map(|pts| Round { pts, closed: false }).collect()
}

/// The pieces of a line of which that is so.
fn runs(line: &[DVec3], is: impl Fn(&DVec3) -> bool) -> Vec<Vec<DVec3>> {
    line.chunk_by(|a, b| is(a) == is(b)).filter(|c| c.len() > 1 && is(&c[0])).map(|c| c.to_vec()).collect()
}

/// Puts in what is needed between two places of a round, and the second: where the straight way
/// between them goes into the part or keeps off it by more than half the tolerance.
fn between(w: &Ground, cell: f64, z: f64, a: DVec2, b: DVec2, depth: u32, out: &mut Vec<DVec3>) {
    let d = b - a;
    if depth > 0 && d.length() > w.tolerance {
        let (m, off) = ((a + b) / 2.0, d.perp().normalize());
        let over = |t: f64| (w.drop)(m + off * t) > z + 1e-5;
        // from the middle away from what is higher, or towards it
        let way = if over(0.0) { 1.0 } else { -1.0 };
        let mut far = 0.5 * w.tolerance;
        while far < 2.0 * cell && over(way * far) == over(0.0) {
            far *= 2.0;
        }
        if over(way * far) != over(0.0) {
            let (mut same, mut other) = (0.0, far);
            while other - same > 0.1 * w.tolerance {
                let t = (same + other) / 2.0;
                if over(way * t) == over(0.0) { same = t } else { other = t }
            }
            // (the free side of the two)
            let t = way * if way > 0.0 { other } else { same };
            if t.abs() > 0.5 * w.tolerance {
                let m = m + off * t;
                between(w, cell, z, a, m, depth - 1, out);
                between(w, cell, z, m, b, depth - 1, out);
                return;
            }
        } else if way > 0.0 {
            // no place beside it is free at this height: over it
            out.push(m.extend((w.drop)(m)));
        }
    }
    out.push(b.extend(z));
}

/// Puts rounds in order: none before all that stand over it are done, on down where the last one
/// ended if it can be, and otherwise the highest and nearest that is left.
fn order(levels: Vec<Vec<Round>>, reach: f64, stop: &AtomicBool) -> Vec<Way> {
    let key = |p: &DVec3| ((p.x / reach).floor() as i64, (p.y / reach).floor() as i64);
    let mut all: Vec<(usize, Option<Round>)> = Vec::new();
    let (mut after, mut waits): (Vec<Vec<usize>>, Vec<usize>) = (vec![], vec![]);
    let mut above: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (n, rounds) in levels.into_iter().enumerate() {
        let mut here: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for r in rounds {
            let id = all.len();
            let mut cells: Vec<(i64, i64)> = r.pts.iter().map(key).collect();
            cells.sort_unstable();
            cells.dedup();
            let mut over: Vec<usize> = cells.iter().flat_map(|(x, y)| (-1..=1).flat_map(move |a| (-1..=1).map(move |b| (x + a, y + b)))).filter_map(|c| above.get(&c)).flatten().copied().collect();
            over.sort_unstable();
            over.dedup();
            waits.push(over.len());
            after.push(vec![]);
            over.into_iter().for_each(|o| after[o].push(id));
            cells.into_iter().for_each(|c| here.entry(c).or_default().push(id));
            all.push((n, Some(r)));
        }
        above = here;
    }
    let mut out: Vec<Way> = Vec::with_capacity(all.len());
    let mut ready: Vec<usize> = (0..all.len()).filter(|k| waits[*k] == 0).collect();
    let mut last: Option<(usize, DVec2)> = None;
    while !ready.is_empty() && !stop.load(Relaxed) {
        let far = |p: &DVec3, e: DVec2| (p.truncate() - e).length_squared();
        // where on it to begin: anywhere on a whole one, at an end of a piece
        let begin = |r: &Round, e: DVec2| {
            let at = if r.closed { (0..r.pts.len()).min_by(|a, b| far(&r.pts[*a], e).total_cmp(&far(&r.pts[*b], e))).unwrap_or(0) } else if far(&r.pts[0], e) <= far(&r.pts[r.pts.len() - 1], e) { 0 } else { r.pts.len() - 1 };
            (at, far(&r.pts[at], e))
        };
        let round = |k: usize| all[k].1.as_ref().expect("each is cut once");
        let under = last.and_then(|(l, e)| after[l].iter().filter(|k| waits[**k] == 0 && all[**k].1.is_some()).map(|k| (*k, begin(round(*k), e))).filter(|(_, (_, d))| *d <= reach * reach).min_by(|a, b| a.1.1.total_cmp(&b.1.1)));
        let (k, at, joined) = match under {
            Some((k, (at, _))) => (k, at, true),
            None => {
                let e = last.map_or(DVec2::ZERO, |l| l.1);
                let first = |k: usize| far(&round(k).pts[0], e);
                let k = *ready.iter().min_by(|a, b| all[**a].0.cmp(&all[**b].0).then_with(|| first(**a).total_cmp(&first(**b)))).expect("one is ready");
                (k, begin(round(k), e).0, false)
            }
        };
        ready.retain(|r| *r != k);
        let mut r = all[k].1.take().expect("each is cut once");
        if r.closed {
            r.pts.pop();
            let n = r.pts.len();
            r.pts.rotate_left(at % n);
            r.pts.push(r.pts[0]);
        } else if at > 0 {
            r.pts.reverse();
        }
        for a in &after[k] {
            waits[*a] -= 1;
            if waits[*a] == 0 {
                ready.push(*a);
            }
        }
        last = r.pts.last().map(|p| (k, p.truncate()));
        out.push(Way { pts: r.pts, joined });
    }
    out
}

/// Puts the pieces of lines in order, given line by line: on to a neighbouring line where one of
/// its pieces begins or ends close by, and otherwise to the nearest that is left.
pub(crate) fn lines(of: Vec<Vec<Vec<DVec3>>>, stepover: f64) -> Vec<Way> {
    let mut left: Vec<(usize, Vec<DVec3>)> = of.into_iter().enumerate().flat_map(|(n, l)| l.into_iter().map(move |p| (n, p))).collect();
    let mut out: Vec<Way> = Vec::with_capacity(left.len());
    let mut last: Option<(usize, DVec2)> = None;
    while !left.is_empty() {
        let e = last.map_or(left[0].1[0].truncate(), |l| l.1);
        let ends = |p: &Vec<DVec3>| [p[0], p[p.len() - 1]].map(|q| (q.truncate() - e).length());
        let near = |k: &usize| { let [a, b] = ends(&left[*k].1); a.min(b) };
        let next = last.and_then(|(n, _)| (0..left.len()).filter(|k| left[*k].0.abs_diff(n) == 1 && near(k) <= 3.0 * stepover).min_by(|a, b| near(a).total_cmp(&near(b))));
        let k = next.or_else(|| (0..left.len()).min_by(|a, b| near(a).total_cmp(&near(b)))).expect("some are left");
        let [a, b] = ends(&left[k].1);
        let (n, mut pts) = left.swap_remove(k);
        if b < a {
            pts.reverse();
        }
        last = Some((n, pts[pts.len() - 1].truncate()));
        out.push(Way { pts, joined: next.is_some() });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cam3d::{Cutter, Finish3d, Path3d};

    /// A body turned about the z axis, from a profile of (radius, height) from the bottom up,
    /// beside it that far off.
    fn turned(profile: &[(f64, f64)], at: DVec2) -> TriMesh {
        let n = 360u32;
        let mut m = TriMesh::default();
        for (r, z) in profile {
            for i in 0..n {
                let a = i as f64 * std::f64::consts::TAU / n as f64;
                m.positions.push([(at.x + r * a.cos()) as f32, (at.y + r * a.sin()) as f32, *z as f32]);
            }
        }
        let ring = |k: u32, i: u32| k * n + i % n;
        for k in 0..profile.len() as u32 - 1 {
            for i in 0..n {
                m.indices.extend([ring(k, i), ring(k, i + 1), ring(k + 1, i + 1), ring(k, i), ring(k + 1, i + 1), ring(k + 1, i)]);
            }
        }
        for (k, up) in [(0, false), (profile.len() as u32 - 1, true)] {
            let c = m.positions.len() as u32;
            m.positions.push([at.x as f32, at.y as f32, profile[k as usize].1 as f32]);
            for i in 0..n {
                m.indices.extend(if up { [c, ring(k, i), ring(k, i + 1)] } else { [c, ring(k, i + 1), ring(k, i)] });
            }
        }
        m
    }

    /// What a ball of radius `r` leaves over places of a surface, or takes from it (below 0):
    /// measured from its middle along the ways, apart from how they were planned.
    fn left(p: &Path3d, r: f64, places: &[DVec3]) -> Vec<f64> {
        let ways: Vec<(DVec3, DVec3)> = p.lines.iter().flat_map(|l| l.windows(2).map(|w| (w[0] + DVec3::Z * r, w[1] + DVec3::Z * r))).collect();
        par_map(places.len(), |k| {
            let q = places[k];
            let near = ways.iter().map(|(a, b)| {
                let d = *b - *a;
                (*a + d * ((q - *a).dot(d) / d.length_squared().max(1e-18)).clamp(0.0, 1.0) - q).length_squared()
            });
            near.fold(f64::INFINITY, f64::min).sqrt() - r
        })
    }

    #[test]
    fn a_steep_cone_comes_out_as_smooth_as_a_shallow_one() {
        // on a plate, one of 75 degrees and one of 20, each with a flat top
        let up = |r: f64, h: f64, deg: f64| vec![(24.0, 0.0), (24.0, 2.0), (r, 2.0), (r - h / f64::tan(f64::to_radians(deg)), 2.0 + h)];
        for (deg, r, h) in [(75.0, 12.0, 20.0), (20.0, 20.0, 5.0)] {
            let mesh = turned(&up(r, h, deg), DVec2::ZERO);
            let s = |steep| Finish3d { cutter: Cutter::Ball, diameter: 6.0, stepover: 0.6, tolerance: 0.01, steep, ..Default::default() };
            let slope = f64::to_radians(deg);
            // all round and up the slope, off its lower edge by what the ball cannot get into
            let places: Vec<DVec3> = (0..4000).map(|k| { let (a, t) = (k as f64 * 2.399963, 3.2 / h + (1.0 - 3.4 / h) * (k as f64 / 4000.0)); let q = r - t * h / slope.tan(); DVec3::new(q * a.cos(), q * a.sin(), 2.0 + t * h) }).collect();
            let most = |steep| { let p = cam3d::finish(&mesh, &s(steep)).unwrap(); let l = left(&p, 3.0, &places); (l.iter().copied().fold(f64::MIN, f64::max), l.iter().copied().fold(f64::MAX, f64::min), p) };
            let (in_lines, _, plain) = most(None);
            let (both, deepest, p) = most(Some(45f64.to_radians()));
            let cuts = |p: &Path3d| p.lines.iter().flat_map(|l| l.windows(2)).map(|w| (w[1] - w[0]).length()).sum::<f64>();
            println!("STEEP {deg}: up to {in_lines:.3} mm left in lines, {both:.3} with rounds, {deepest:.4} the deepest; {} ways, {} lifts, {:.0} mm and {:.0} in lines", p.lines.len(), p.over.iter().filter(|o| !o.is_finite()).count(), cuts(&p), cuts(&plain));
            // rounds or lines at least so close together leave at most this, and the facets' sag
            let apart = 0.6 / if deg > 45.0 { slope.sin() } else { slope.cos() };
            assert!(both < apart * apart / 24.0 + 0.012, "{both}");
            assert!(deepest > -0.012, "{deepest}");
            assert!(deg < 45.0 || in_lines > 3.0 * both, "{in_lines} and {both}");
        }
    }

    #[test]
    fn a_round_goes_on_over_short_gaps() {
        // a square of 40 places a millimetre apart
        let line: Vec<DVec3> = (0..40).map(|k| { let t = (k % 10) as f64; let q = [(t, 0.0), (10.0, t), (10.0 - t, 10.0), (0.0, 10.0 - t)][k / 10]; DVec3::new(q.0, q.1, 0.0) }).collect();
        let cut = |gaps: &[std::ops::Range<usize>]| { let l = line.clone(); let out = bridged(l.clone(), |p| !gaps.iter().any(|g| g.contains(&l.iter().position(|q| q == p).unwrap())), 4.5); out.iter().map(|r| (r.pts.len(), r.closed)).collect::<Vec<_>>() };
        assert_eq!(cut(&[]), [(41, true)]);
        assert_eq!(cut(&[5..8, 20..22, 39..40]), [(41, true)]);
        // (from 5 to 9 are ten places without)
        assert_eq!(cut(&[5..15]), [(30, false)]);
        assert_eq!(cut(&[0..3, 5..15]), [(30, false)]);
        assert_eq!(cut(&[5..15, 25..35]), [(10, false), (10, false)]);
        assert_eq!(cut(&[0..40]), []);
        // a place alone is no way
        assert_eq!(cut(&[0..20, 21..40]), []);
    }

    #[test]
    fn none_is_cut_before_what_stands_over_it() {
        // two posts of unlike height, close together: their rounds become one lower down
        let mut mesh = turned(&[(20.0, 0.0), (6.0, 14.0), (5.0, 14.5)], DVec2::ZERO);
        let other = turned(&[(20.0, 0.0), (6.0, 9.0), (5.0, 9.5)], DVec2::new(22.0, 0.0));
        let n = mesh.positions.len() as u32;
        mesh.positions.extend(other.positions);
        mesh.indices.extend(other.indices.iter().map(|i| i + n));
        let s = Finish3d { cutter: Cutter::Ball, diameter: 4.0, stepover: 0.8, tolerance: 0.01, steep: Some(20f64.to_radians()), ..Default::default() };
        let p = cam3d::finish(&mesh, &s).unwrap();
        let rounds: Vec<&Vec<DVec3>> = p.lines.iter().filter(|l| l.iter().all(|q| (q.z - l[0].z).abs() < 1e-9) && l.len() > 8).collect();
        assert!(rounds.len() >= 15, "{}", rounds.len());
        for (k, r) in rounds.iter().enumerate() {
            for later in &rounds[k + 1..] {
                // whatever comes later does not stand close over it
                let over = later[0].z - r[0].z;
                let close = over > 1e-6 && over < 1.0 && later.iter().any(|q| r.iter().any(|t| (q.truncate() - t.truncate()).length() < 0.6));
                assert!(!close, "{} after {}", later[0].z, r[0].z);
            }
            // and they climb: what is higher is on the right
            let turn: f64 = r.windows(2).map(|w| w[0].truncate().perp_dot(w[1].truncate())).sum();
            assert!(r[0] != r[r.len() - 1] || turn < 0.0);
        }
    }
}
