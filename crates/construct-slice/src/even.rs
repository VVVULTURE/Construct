//! Clearing with an even load. The cutter is driven in small steps over a map of what is still
//! there, with the material on its right (so it climbs). Before each step it is measured over what
//! angle its leading half would be in material, and only steps that stay within the limit are
//! made; of those the one furthest towards the material. What cannot be had within the limit,
//! such as the last of a narrow corner, is left.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// What is no thicker is no load (mm). What is measured counts from twice that, so that a height
/// written with three digits never lies between what was planned and what is measured.
pub const FILM: f64 = 0.005;

/// Where to clear, seen from above.
pub(crate) struct Area<'a> {
    pub g: &'a Grid,
    /// How far each cell is from what must not be cut, how far the cutter's middle has to stay
    /// off it, and how far inside where it may be otherwise (positive).
    pub to_part: &'a [f64],
    pub first: f64,
    pub limit: &'a [f64],
    pub r: f64,
    /// The angle of contact at most (rad).
    pub most: f64,
    pub stop: &'a AtomicBool,
}

/// One stretch of the way without lifting.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stretch {
    pub pts: Vec<DVec2>,
    /// Where the one before ends, if the straight way from there is clear.
    pub from: Option<DVec2>,
    /// It goes down into full material first, in a helix of that radius about the first point.
    pub helix: Option<f64>,
}

/// The angle of contact for a stepover as a share of the cutter's diameter, along a straight wall.
pub fn contact_of(stepover: f64) -> f64 {
    (1.0 - 2.0 * stepover.clamp(0.0, 1.0)).acos()
}

/// And back: the stepover along a straight wall that has this angle of contact.
pub fn stepover_of(contact: f64) -> f64 {
    (1.0 - contact.cos()) / 2.0
}

struct Drive<'a> {
    a: &'a Area<'a>,
    /// What is there, and which of it is still to be taken.
    solid: Bits,
    todo: Bits,
    /// What went since the last stretch began, and whether it was to be taken.
    gone: Vec<(usize, bool)>,
}

/// A place as the program can say it. The plan is made of such places only, or what goes and what
/// stays at the rim of a cut would not be what the program does.
fn said(p: DVec2) -> DVec2 {
    (p * 1000.0).round() / 1000.0
}

fn at(b: &Bits, k: usize) -> bool {
    b[k >> 6] >> (k & 63) & 1 == 1
}

impl Drive<'_> {
    fn cell(&self, p: DVec2) -> Option<usize> {
        // (cut off rather than rounded down, which is the same from zero on and much quicker)
        let q = (p - self.a.g.o) / self.a.g.cell;
        (q.x >= 0.0 && q.y >= 0.0 && (q.x as usize) < self.a.g.nx && (q.y as usize) < self.a.g.ny).then(|| self.a.g.idx(q.x as usize, q.y as usize))
    }

    /// How far inside its bounds the cutter's middle is there.
    fn room(&self, k: usize) -> f64 {
        (self.a.to_part[k] - self.a.first).min(self.a.limit[k])
    }

    fn free(&self, p: DVec2) -> bool {
        // between the middles of the cells, or a wall would be as rough as they are
        let g = self.a.g;
        let q = (p - g.o) / g.cell - DVec2::splat(0.5);
        let (i, j) = (q.x.floor(), q.y.floor());
        if i < 0.0 || j < 0.0 || i as usize + 1 >= g.nx || j as usize + 1 >= g.ny {
            return false;
        }
        let (u, v, k) = (q.x - i, q.y - j, g.idx(i as usize, j as usize));
        let (a, b, c, d) = (self.room(k), self.room(k + 1), self.room(k + g.nx), self.room(k + g.nx + 1));
        // (what is free as far as one can see has no room to reckon with)
        if a.min(b).min(c).min(d) > g.cell {
            return true;
        }
        (a * (1.0 - u) + b * u) * (1.0 - v) + (c * (1.0 - u) + d * u) * v >= 0.0
    }

    /// Whether the leading half is in material over no more than the limit, going that way.
    fn within(&self, p: DVec2, way: DVec2) -> bool {
        let out = self.a.r + 0.75 * self.a.g.cell;
        let n = (PI * out / (0.7 * self.a.g.cell)).ceil() as usize;
        let turn = DVec2::from_angle(PI / n as f64);
        // from its right side to its left
        let mut u = DVec2::from_angle(0.5 * PI / n as f64).rotate(DVec2::new(way.y, -way.x));
        let most = (self.a.most * n as f64 / PI) as usize;
        let mut hits = 0;
        for _ in 0..n {
            if self.cell(p + u * out).is_some_and(|k| at(&self.solid, k)) {
                hits += 1;
                if hits > most {
                    return false;
                }
            }
            u = turn.rotate(u);
        }
        true
    }

    /// Takes away what the cutter passes on a straight way, `wider` than it by that much. Gives how
    /// many cells of what was to be taken went.
    fn cut(&mut self, p: DVec2, q: DVec2, wider: f64) -> usize {
        let g = self.a.g;
        // (what is just at the rim counts as still there)
        let r = self.a.r + wider - 1e-9;
        let cells = |v: DVec2| ((v - g.o) / g.cell - DVec2::splat(0.5)).max(DVec2::ZERO);
        let (lo, hi) = (cells(p.min(q) - DVec2::splat(r)).ceil(), cells(p.max(q) + DVec2::splat(r)).floor());
        let d = q - p;
        let l2 = d.length_squared();
        let mut took = 0;
        for j in lo.y as usize..=(hi.y as usize).min(g.ny - 1) {
            let (from, to) = (g.idx(lo.x as usize, j), g.idx((hi.x as usize).min(g.nx - 1), j));
            let mut k = from;
            while k <= to {
                // most of what is under a cutter has gone before: on to the next that is there
                let rest = self.solid[k >> 6] >> (k & 63);
                if rest == 0 {
                    k = ((k >> 6) + 1) << 6;
                    continue;
                }
                k += rest.trailing_zeros() as usize;
                if k > to {
                    break;
                }
                let i = k - g.idx(0, j);
                k += 1;
                let k = k - 1;
                let c = g.centre(i, j) - p;
                let t = if l2 > 0.0 { (c.dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
                if (c - d * t).length_squared() > r * r {
                    continue;
                }
                self.solid[k >> 6] &= !(1 << (k & 63));
                let wanted = at(&self.todo, k);
                self.gone.push((k, wanted));
                if wanted {
                    self.todo[k >> 6] &= !(1 << (k & 63));
                    took += 1;
                }
            }
        }
        took
    }

    /// Whether the straight way is free and within the limit, looked at cell by cell.
    fn fits(&self, p: DVec2, q: DVec2) -> bool {
        let d = q - p;
        let n = (d.length() / self.a.g.cell).ceil();
        let way = d.normalize_or(DVec2::X);
        (1..=n as usize).all(|i| {
            let m = p + d * (i as f64 / n);
            self.free(m) && self.within(m, way)
        })
    }

    /// How far the cutter goes between two looks at where to go.
    fn step(&self) -> f64 {
        (2.0 * self.a.g.cell).max(self.a.r / 15.0)
    }

    /// Goes on from a place until there is nothing more to take within the limit. `way` has the
    /// material on its right.
    fn go(&mut self, mut p: DVec2, mut way: DVec2) -> (Vec<DVec2>, usize) {
        // (cells are as fine as the smallest cutter of a setup wants them: a large one goes over more)
        let step = self.step();
        let turn = |deg: f64| DVec2::from_angle(deg.to_radians());
        // so many steps may pass over what is gone already, and so many before the first bite
        let idle = (self.a.r / step).ceil() as usize + 2;
        let mut all = self.cut(p, p, 0.0);
        let (mut pts, mut none, mut kept) = (vec![p], 0, self.gone.len());
        loop {
            // from the right to the left, in steps of 8 degrees and then of 2
            let fits = |deg: f64| {
                let w = turn(deg).rotate(way);
                let q = said(p + w * step);
                self.fits(p, q).then_some((q, w))
            };
            let next = (0..20).map(|k| -30.0 + 8.0 * k as f64).find_map(|deg| {
                let far = fits(deg)?;
                Some(if deg > -30.0 { [6.0, 4.0, 2.0].iter().find_map(|less| fits(deg - less)).unwrap_or(far) } else { far })
            });
            let Some((q, w)) = next else { break };
            let took = self.cut(p, q, 0.0);
            (p, way) = (q, w);
            pts.push(p);
            all += took;
            if took == 0 {
                none += 1;
            } else {
                (none, kept) = (0, self.gone.len());
            }
            if none > if all == 0 { idle.min(10) } else { idle } || self.a.stop.load(Relaxed) {
                break;
            }
        }
        // the end that took nothing is not gone
        pts.truncate((pts.len() - none).max(1));
        self.back(kept);
        (pts, all)
    }

    /// Puts back what went, but for the first `kept` cells of it.
    fn back(&mut self, kept: usize) {
        for (k, wanted) in self.gone.drain(kept..) {
            set(&mut self.solid, k);
            if wanted {
                set(&mut self.todo, k);
            }
        }
    }
}

/// Works the distances to what is set out again round a box of cells where some went, as far as
/// they matter: up to a little over `r`.
fn near_anew(g: &Grid, bits: &Bits, to: &mut [f64], [i0, j0, i1, j1]: [usize; 4], r: f64) {
    let m = (r / g.cell).ceil() as usize + 6;
    let grown = |by: usize| [i0.saturating_sub(by), j0.saturating_sub(by), (i1 + by).min(g.nx - 1), (j1 + by).min(g.ny - 1)];
    let (inner, outer) = (grown(m), grown(2 * m));
    let part = Grid { o: g.o, cell: g.cell, nx: outer[2] - outer[0] + 1, ny: outer[3] - outer[1] + 1 };
    let mut there = vec![0u64; (part.nx * part.ny).div_ceil(64)];
    for j in outer[1]..=outer[3] {
        for i in outer[0]..=outer[2] {
            if at(bits, g.idx(i, j)) {
                set(&mut there, part.idx(i - outer[0], j - outer[1]));
            }
        }
    }
    let new = distance_inside(&part, &there, false);
    for j in inner[1]..=inner[3] {
        for i in inner[0]..=inner[2] {
            to[g.idx(i, j)] = new[part.idx(i - outer[0], j - outer[1])];
        }
    }
}

/// The ways that clear an area of what is `solid`, and what of that they take.
pub(crate) fn clear(a: &Area, solid: Bits) -> (Vec<Stretch>, Bits) {
    let g = a.g;
    // what no place of the cutter reaches is not to be taken, and is not in its way either
    let mut places = vec![0u64; solid.len()];
    (0..g.nx * g.ny).filter(|k| (a.to_part[*k] - a.first).min(a.limit[*k]) >= 0.0).for_each(|k| set(&mut places, k));
    let near = distance_inside(g, &places, false);
    let within = |by: f64| {
        let mut b = solid.clone();
        (0..g.nx * g.ny).filter(|k| near[*k] > a.r - by * g.cell).for_each(|k| b[k >> 6] &= !(1 << (k & 63)));
        b
    };
    // what only just can be reached is cut when the cutter comes by, but no way is made for it
    let reached = within(-1.0);
    let mut d = Drive { a, solid: reached.clone(), todo: within(0.5), gone: vec![] };
    // a bite of less is not worth a way
    let least = (0.05 * a.r / g.cell).powi(2) as usize + 4;
    let mut out: Vec<Stretch> = Vec::new();
    // places that led nowhere
    let mut dead = vec![0u64; places.len()];
    let half = 0.5 * g.cell;
    let (mut to_solid, mut to_todo) = (distance_inside(g, &d.solid, false), distance_inside(g, &d.todo, false));
    let mut box_of = None;
    'ways: while !a.stop.load(Relaxed) {
        // the distances change only near what went last
        for (k, _) in std::mem::take(&mut d.gone) {
            let (i, j) = (k % g.nx, k / g.nx);
            box_of = Some(box_of.map_or([i, j, i, j], |b: [usize; 4]| [b[0].min(i), b[1].min(j), b[2].max(i), b[3].max(j)]));
        }
        if let Some(b) = box_of.take() {
            near_anew(g, &d.solid, &mut to_solid, b, a.r);
            near_anew(g, &d.todo, &mut to_todo, b, a.r);
        }
        // the places where the cutter just touches something
        let mut begin: Vec<(usize, DVec2)> = (0..g.nx * g.ny)
            .filter(|k| to_todo[*k] + half <= a.r + 2.0 * g.cell && to_solid[*k] + half >= a.r && at(&places, *k) && !at(&dead, *k))
            .map(|k| (k, said(g.centre(k % g.nx, k / g.nx))))
            .filter(|(_, p)| d.free(*p))
            .collect();
        let here = out.last().and_then(|s| s.pts.last().copied());
        // the nearest first
        let far = |p: DVec2| here.map_or(0.0, |h| (p - h).length_squared());
        begin.sort_by(|x, y| far(x.1).total_cmp(&far(y.1)));
        // of places apart from each other the one from where most is taken for the way it is, with
        // the way there; the first that takes much will do
        let much = (12.0 * a.r * a.r * (1.0 - a.most.cos()) / (g.cell * g.cell)) as usize;
        let mut tried: Vec<DVec2> = Vec::new();
        let mut best: Option<(f64, DVec2, DVec2)> = None;
        for (k, p) in begin {
            if tried.len() >= 24 || at(&dead, k) || tried.iter().any(|q| (*q - p).length() < 0.7 * a.r) {
                continue;
            }
            // towards the material, and that to its right
            let mut to = DVec2::ZERO;
            let ring = a.r + 2.5 * g.cell;
            for i in 0..180 {
                let u = DVec2::from_angle(i as f64 * PI / 90.0);
                if d.cell(p + u * ring).is_some_and(|k| at(&d.solid, k)) {
                    to += u;
                }
            }
            let to = to.normalize_or(DVec2::X);
            let way = DVec2::new(-to.y, to.x);
            d.gone.clear();
            let from = here.filter(|h| d.fits(*h, p));
            let (pts, took) = d.go(p, way);
            if took >= much && tried.is_empty() {
                // it stands as it is (what the way there takes was in its way at most)
                if let Some(h) = from {
                    d.cut(h, p, 0.0);
                }
                out.push(Stretch { pts, from, helix: None });
                continue 'ways;
            }
            // all is as it was
            d.back(0);
            if took < least {
                // crumbs: not worth a way
                let (i, j) = (k % g.nx, k / g.nx);
                for j in j.saturating_sub(2)..=(j + 2).min(g.ny - 1) {
                    for i in i.saturating_sub(2)..=(i + 2).min(g.nx - 1) {
                        set(&mut dead, g.idx(i, j));
                    }
                }
                continue;
            }
            tried.push(p);
            let worth = took as f64 / (far(p).sqrt() + d.step() * pts.len() as f64);
            if best.is_none_or(|b| worth > b.0) {
                best = Some((worth, p, way));
            }
            if took >= much {
                break;
            }
        }
        if let Some((_, p, way)) = best {
            let from = here.filter(|h| d.fits(*h, p));
            if let Some(h) = from {
                d.cut(h, p, 0.0);
            }
            let (pts, _) = d.go(p, way);
            out.push(Stretch { pts, from, helix: None });
            continue;
        }
        // nothing can be begun from the side: down into the widest place
        let deep = (0..g.nx * g.ny).filter(|k| to_todo[*k] + half < a.r && at(&places, *k)).max_by(|x, y| d.room(*x).total_cmp(&d.room(*y)));
        d.gone.clear();
        let Some(k) = deep.filter(|k| d.room(*k) >= 0.2 * a.r) else { break };
        let (p, wide) = (said(g.centre(k % g.nx, k / g.nx)), d.room(k).min(0.8 * a.r));
        // (its turns are of straight pieces, and in so narrow a hole a hair makes many degrees)
        d.cut(p, p, wide - g.cell);
        out.push(Stretch { pts: vec![p], from: None, helix: Some(wide) });
    }
    (out, reached.iter().zip(&d.solid).map(|(a, b)| a & !b).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pocket (or what is outside of it) in a plate, and what the ways do to it, measured by
    /// another hand: the cutter as a polygon of points against the places it has been.
    fn tried(name: &str, r: f64, stepover: f64, inside: impl Fn(DVec2) -> bool, solid: impl Fn(DVec2) -> bool) -> (f64, f64, f64) {
        let g = Grid { o: DVec2::splat(-8.0), cell: 0.1, nx: 560, ny: 460 };
        let all = |f: &dyn Fn(DVec2) -> bool| { let mut b = vec![0u64; (g.nx * g.ny).div_ceil(64)]; (0..g.nx * g.ny).filter(|k| f(g.centre(k % g.nx, k / g.nx))).for_each(|k| set(&mut b, k)); b };
        let part = all(&|p| !inside(p));
        let to_part = distance_inside(&g, &part, false);
        let limit = vec![1e9; g.nx * g.ny];
        // as the planner does it: some cells below what is asked for
        let most = contact_of(stepover) - 2.5 / 30.0;
        let t = std::time::Instant::now();
        let a = Area { g: &g, to_part: &to_part, first: r + 0.2, limit: &limit, r, most, stop: &AtomicBool::new(false) };
        let start = all(&solid);
        let (ways, gone) = clear(&a, start.clone());
        let reach = distance_inside(&g, &all(&|p| { let q = ((p - g.o) / g.cell).floor(); to_part[g.idx(q.x as usize, q.y as usize)] >= r + 0.2 }), false);
        let mut left = start.clone();
        (0..g.nx * g.ny).filter(|k| at(&gone, *k) || reach[*k] > r - 0.2).for_each(|k| left[k >> 6] &= !(1 << (k & 63)));
        let took = t.elapsed();
        // again from the points alone
        let mut now = start.clone();
        let end = { let mut e = start.clone(); for s in &ways { let wide = s.helix.unwrap_or(0.0); for p in &s.pts { for k in 0..g.nx * g.ny { if at(&e, k) && (g.centre(k % g.nx, k / g.nx) - *p).length() <= r + wide { e[k >> 6] &= !(1 << (k & 63)); } } } } e };
        let (mut worst, mut long, mut sum) = (0.0f64, 0.0, 0.0);
        let clean = |now: &mut Bits, p: DVec2, r: f64| { let q = ((p - g.o) / g.cell).floor(); let n = (r / g.cell) as isize + 2; for j in -n..=n { for i in -n..=n { let (i, j) = (q.x as isize + i, q.y as isize + j); if i >= 0 && j >= 0 && (i as usize) < g.nx && (j as usize) < g.ny && (g.centre(i as usize, j as usize) - p).length() <= r { let k = g.idx(i as usize, j as usize); now[k >> 6] &= !(1 << (k & 63)); } } } };
        for s in &ways {
            clean(&mut now, s.pts[0], r + s.helix.unwrap_or(0.0));
            for w in s.pts.windows(2) {
                let way = (w[1] - w[0]).normalize();
                // only what is taken in the end is in the way
                let hit = (0..180).filter(|i| { let q = w[1] + DVec2::from_angle((*i as f64 - 89.5).to_radians()).rotate(way) * (r + 0.075); let c = ((q - g.o) / g.cell).floor(); c.x >= 0.0 && c.y >= 0.0 && (c.x as usize) < g.nx && (c.y as usize) < g.ny && { let k = g.idx(c.x as usize, c.y as usize); at(&now, k) && !at(&end, k) } }).count();
                worst = worst.max(hit as f64);
                sum += hit as f64 * (w[1] - w[0]).length();
                long += (w[1] - w[0]).length();
                clean(&mut now, w[1], r);
            }
        }
        let count = |b: &Bits| b.iter().map(|w| w.count_ones()).sum::<u32>() as f64 * g.cell * g.cell;
        println!("EVEN {name}: {} ways ({} helices, {} joined), {long:.0} mm, at most {worst:.0} and on average {:.0} of {:.0} degrees planned, {:.1} of {:.0} mm2 left, {took:?}", ways.len(), ways.iter().filter(|s| s.helix.is_some()).count(), ways.iter().filter(|s| s.from.is_some()).count(), sum / long, most.to_degrees(), count(&left), count(&start));
        (worst, contact_of(stepover).to_degrees(), count(&left))
    }

    #[test]
    fn the_load_stays_within_the_limit() {
        let boxed = |lo: [f64; 2], hi: [f64; 2]| move |p: DVec2| p.x > lo[0] && p.y > lo[1] && p.x < hi[0] && p.y < hi[1];
        let plate = boxed([0.0, 0.0], [40.0, 30.0]);
        for so in [0.1, 0.2, 0.4] {
            let island = |p: DVec2| plate(p) && (p - DVec2::new(24.0, 14.0)).length() > 5.0;
            for (name, worst) in [
                ("pocket", tried("pocket", 3.0, so, plate, plate)),
                ("with an island", tried("with an island", 3.0, so, island, plate)),
                ("outside", tried("outside", 3.0, so, |p| !boxed([8.0, 8.0], [30.0, 20.0])(p), plate)),
                ("slot of 9 mm", tried("slot of 9 mm", 3.0, so, boxed([0.0, 10.0], [40.0, 19.0]), plate)),
            ] {
                // (it counts in whole degrees; 6 mm² of 1200 may stay in corners)
                assert!(worst.0 <= worst.1 + 0.5 && worst.2 < 6.0, "{name} {so}: {worst:?}");
            }
        }
    }
}
