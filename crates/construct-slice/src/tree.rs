//! Supports as trees: thin tips under what hangs over, which lean towards each other on their way
//! down, join into thicker branches and go round the part to the bed where there is a way.

use super::*;

/// How far a branch may lean from upright.
const LEAN: f64 = 40.0;
/// How much its radius grows on the way down, as an angle.
const TAPER: f64 = 2.0;
/// The thickest radius (mm).
const THICKEST: f64 = 3.0;
/// How far the foot of one spreads on the bed (mm).
const FOOT: f64 = 1.5;
/// From this radius on it gets a second wall (mm).
const TWO_WALLS: f64 = 2.0;
/// About the cell of the grid on which the ways are looked for (mm).
const COARSE: f64 = 0.4;
/// About the height of the slabs in which the ways are looked for (mm).
const SLAB: f64 = 1.0;
/// More than any way there is.
const NONE: f64 = 1e9;

/// A branch where it goes through one layer.
#[derive(Debug, Clone)]
pub(crate) struct Branch {
    pub at: DVec2,
    /// Its radius as it is drawn: wider under a dense layer and on the bed.
    pub r: f64,
    pub loops: usize,
    /// It squeezes past a wall, closer than supports usually stay.
    pub tight: bool,
    /// The radius it carries with, and what it is growing to.
    own: f64,
    full: f64,
    /// Height from its topmost tip (mm).
    down: f64,
    /// The branch it goes on as in the layer below; none where it stands on the bed or the part.
    to: Option<usize>,
    gone: bool,
}

pub(crate) struct Ground<'a> {
    pub g: &'a Grid,
    pub zs: &'a [(f64, f64)],
    pub part: &'a [Bits],
    /// Where no support may be.
    pub kept_out: &'a [Bits],
    /// Cells of each layer with something to carry right over them.
    pub needs: &'a [Bits],
}

/// How far a branch goes sideways from one layer to the next. What it leans, grows and spreads
/// together stays under a line's width, so that every line lies on the one below.
fn lean(h: f64, s: &Settings) -> f64 {
    (h * LEAN.to_radians().tan()).min(0.5 * s.line_width)
}

/// The ways round the part, on a coarse grid.
struct Ways {
    g: Grid,
    /// How far each cell is from the part or a place kept out, by layer.
    clear: Vec<Vec<f32>>,
    /// The slab of each layer, and the lowest layer of each slab.
    slab: Vec<usize>,
    first: Vec<usize>,
    /// By slab and size: how far it is to a place from where the bed can be reached.
    far: Vec<[Vec<f32>; SIZES]>,
}

const SIZES: usize = 3;

fn sizes(w: f64) -> [f64; SIZES] {
    [w, 1.5, THICKEST]
}

impl Ways {
    fn new(o: &Ground, s: &Settings) -> Ways {
        let step = (COARSE / o.g.cell).round().max(1.0) as usize;
        let g = Grid { o: o.g.o, cell: o.g.cell * step as f64, nx: o.g.nx.div_ceil(step), ny: o.g.ny.div_ceil(step) };
        let n = o.zs.len();
        let clear = par_map(n, |i| {
            let all: Bits = o.part[i].iter().zip(&o.kept_out[i]).map(|(a, b)| a | b).collect();
            let d = distance_inside(o.g, &all, false);
            let mut out = Vec::with_capacity(g.nx * g.ny);
            for j in 0..g.ny {
                for i in 0..g.nx {
                    let (x, y) = ((i * step + step / 2).min(o.g.nx - 1), (j * step + step / 2).min(o.g.ny - 1));
                    out.push(d[o.g.idx(x, y)].min(NONE) as f32);
                }
            }
            out
        });
        let (mut slab, mut first, mut top) = (Vec::with_capacity(n), vec![], 0.0);
        for (i, (z, _)) in o.zs.iter().enumerate() {
            if first.is_empty() || *z > top + 1e-9 {
                first.push(i);
                top = z + SLAB;
            }
            slab.push(first.len() - 1);
        }
        let mut w = Ways { g, clear, slab, first, far: vec![] };
        for b in 0..w.first.len() {
            let layers = w.first[b]..w.first.get(b + 1).copied().unwrap_or(n);
            let lean = layers.clone().map(|i| lean(o.zs[i].1, s)).sum::<f64>();
            let far = par_map(SIZES, |k| {
                let r = sizes(s.line_width)[k];
                let mut good = vec![0u64; (w.g.nx * w.g.ny).div_ceil(64)];
                let mut any = false;
                for c in 0..w.g.nx * w.g.ny {
                    let free = layers.clone().all(|i| f64::from(w.clear[i][c]) >= r + s.support_gap);
                    if free && on_bed(w.g.centre(c % w.g.nx, c / w.g.nx), r, s) && (b == 0 || f64::from(w.far[b - 1][k][c]) <= lean) {
                        set(&mut good, c);
                        any = true;
                    }
                }
                if !any {
                    return vec![NONE as f32; w.g.nx * w.g.ny];
                }
                // (from the middle of a cell to that of another)
                distance_inside(&w.g, &good, false).into_iter().map(|d| if d > 0.0 { (d + w.g.cell / 2.0) as f32 } else { 0.0 }).collect()
            });
            w.far.push(far.try_into().unwrap_or_else(|_| unreachable!("one for each size")));
        }
        w
    }

    /// A field at a place between the middles of the cells.
    fn at(&self, f: &[f32], p: DVec2) -> f64 {
        let q = (p - self.g.o) / self.g.cell - DVec2::splat(0.5);
        let (x, y) = (q.x.clamp(0.0, self.g.nx as f64 - 1.0), q.y.clamp(0.0, self.g.ny as f64 - 1.0));
        let (i, j) = (x as usize, y as usize);
        let (i2, j2) = ((i + 1).min(self.g.nx - 1), (j + 1).min(self.g.ny - 1));
        let (u, v) = (x - i as f64, y - j as f64);
        let f = |i: usize, j: usize| f64::from(f[self.g.idx(i, j)]);
        (f(i, j) * (1.0 - u) + f(i2, j) * u) * (1.0 - v) + (f(i, j2) * (1.0 - u) + f(i2, j2) * u) * v
    }

    fn fits(&self, layer: usize, p: DVec2, r: f64, s: &Settings) -> bool {
        on_bed(p, r, s) && self.at(&self.clear[layer], p) >= r + s.support_gap
    }

    /// How much further it is from a place in a layer to where the bed can be reached than a
    /// branch can lean on the way there: nothing where it gets there.
    fn missing(&self, layer: usize, p: DVec2, r: f64, zs: &[(f64, f64)], s: &Settings) -> f64 {
        let b = self.slab[layer];
        if b == 0 {
            return 0.0;
        }
        let k = sizes(s.line_width).iter().position(|x| *x >= r - 1e-9).unwrap_or(SIZES - 1);
        let lean = (self.first[b]..=layer).map(|i| lean(zs[i].1, s)).sum::<f64>();
        (self.at(&self.far[b - 1][k], p) - lean).max(0.0)
    }
}

fn on_bed(p: DVec2, r: f64, s: &Settings) -> bool {
    p.x >= r && p.y >= r && p.x <= s.bed[0] - r && p.y <= s.bed[1] - r
}

/// Where tips go under what a layer has to carry: on a lattice, and where that leaves something
/// further than `near` from every tip, also from those of the layers just over it.
fn tips(g: &Grid, needs: &Bits, spacing: f64, before: &[DVec2]) -> Vec<DVec2> {
    let near = 0.6 * spacing;
    let mut out: Vec<DVec2> = vec![];
    // by squares of the size of `near`, so that only the nine about a place are looked at
    let key = |p: DVec2| ((p.x / near).floor() as i64, (p.y / near).floor() as i64);
    let mut there: HashMap<(i64, i64), Vec<DVec2>> = HashMap::new();
    before.iter().for_each(|p| there.entry(key(*p)).or_default().push(*p));
    let row = spacing * 0.75f64.sqrt();
    let cells: Vec<usize> = needs.iter().enumerate().flat_map(|(w, b)| (0..64).filter(move |k| b >> k & 1 == 1).map(move |k| w * 64 + k)).collect();
    for lattice in [true, false] {
        for c in &cells {
            let p = g.centre(c % g.nx, c / g.nx);
            if lattice {
                let j = (p.y / row).round();
                let x = p.x / spacing - if j.rem_euclid(2.0) == 1.0 { 0.5 } else { 0.0 };
                let half = 0.5 * g.cell;
                let d = DVec2::new((x - x.round()) * spacing, p.y - j * row);
                if !(d.x > -half && d.x <= half && d.y > -half && d.y <= half) {
                    continue;
                }
            }
            let (x, y) = key(p);
            let close = (-1..=1).any(|i| (-1..=1).any(|j| there.get(&(x + i, y + j)).is_some_and(|v| v.iter().any(|q| q.distance(p) < near))));
            if !close {
                there.entry((x, y)).or_default().push(p);
                out.push(p);
            }
        }
    }
    out
}

/// The nearest other branch to each.
fn nearest(all: &[Branch]) -> Vec<Option<(usize, f64)>> {
    // sorted along x, so that few have to be looked at
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by(|a, b| all[*a].at.x.total_cmp(&all[*b].at.x).then(a.cmp(b)));
    let mut out = vec![None; all.len()];
    for (k, &a) in order.iter().enumerate() {
        let mut best: Option<(usize, f64)> = None;
        let mut look = |b: usize| {
            let far = best.map_or(f64::INFINITY, |x| x.1);
            if (all[b].at.x - all[a].at.x).abs() > far {
                return false;
            }
            let d = all[b].at.distance(all[a].at);
            if d < far || (d == far && best.is_some_and(|x| b < x.0)) {
                best = Some((b, d));
            }
            true
        };
        let _ = order[k + 1..].iter().all(|b| look(*b));
        let _ = order[..k].iter().rev().all(|b| look(*b));
        out[a] = best;
    }
    out
}

/// The branches in each layer.
pub(crate) fn grow(o: &Ground, s: &Settings) -> Vec<Vec<Branch>> {
    let n = o.zs.len();
    let w = s.line_width;
    let ways = Ways::new(o, s);
    let spacing = s.support_spacing.max(2.0 * w);
    let dense = s.support_interface_layers;
    let below = s.support_z_gap + dense;
    let cell = |p: DVec2| {
        let q = (p - o.g.o) / o.g.cell;
        o.g.idx((q.x.max(0.0) as usize).min(o.g.nx - 1), (q.y.max(0.0) as usize).min(o.g.ny - 1))
    };
    let mut layers: Vec<Vec<Branch>> = vec![vec![]; n];
    let mut live: Vec<Branch> = vec![];
    let mut recent: Vec<(f64, DVec2)> = vec![];
    for i in (0..n).rev() {
        let (z, h) = o.zs[i];
        if let Some(needs) = o.needs.get(i + below).filter(|b| b.iter().any(|x| *x != 0)) {
            recent.retain(|(t, _)| t - z < spacing);
            let before: Vec<DVec2> = recent.iter().map(|r| r.1).collect();
            for at in tips(o.g, needs, spacing, &before) {
                recent.push((z, at));
                // (the part itself may be between)
                if (i..=i + below).all(|k| !bit(&o.part[k], cell(at)) && !bit(&o.kept_out[k], cell(at))) {
                    live.push(Branch { at, r: w, loops: 1, tight: false, own: w, full: w, down: 0.0, to: None, gone: false });
                }
            }
        }
        for b in &mut live {
            b.r = b.own;
            b.loops = if b.own >= TWO_WALLS { 2 } else { 1 };
            // a dense layer lies on tips that touch each other
            let wide = 0.6 * spacing - b.down;
            if dense > 0 && wide > b.r {
                b.r = wide;
                b.loops = usize::MAX;
            }
            b.r += (FOOT - (z - h) / 2.0).max(0.0);
        }
        if i == 0 {
            layers[0] = live;
            break;
        }
        let lean = lean(h, s);
        let grows = (0.9 * w - lean - 0.5 * h).max(0.05 * w);
        let near = nearest(&live);
        let mut next: Vec<Branch> = vec![];
        // no more at a time than a line still lies on the one below, however it leans
        let slimmer = |r: f64| (r - (0.8 * w - lean).max(0.1 * w)).max(w);
        let mut done = vec![false; live.len()];
        let grown = |b: &Branch, full: f64| {
            let down = b.down + h;
            let full = full.max(w + down * TAPER.to_radians().tan()).min(THICKEST);
            Branch { own: full.min(b.own + grows), full, down, to: None, tight: false, ..b.clone() }
        };
        for a in 0..live.len() {
            if done[a] {
                continue;
            }
            // two that can meet in the next layer become one
            if let Some((b, d)) = near[a].filter(|(b, d)| !done[*b] && *d <= 2.0 * lean) {
                let (p, q) = (&live[a], &live[b]);
                // each can go as far as it may lean: the middle, drawn to the thicker one
                let t = (q.own / (p.own + q.own)).clamp((1.0 - lean / d.max(1e-12)).max(0.0), (lean / d.max(1e-12)).min(1.0));
                let at = p.at.lerp(q.at, t);
                let thick = if p.own >= q.own { p } else { q };
                let mut one = grown(&Branch { down: p.down.max(q.down), ..thick.clone() }, (p.full.powi(3) + q.full.powi(3)).cbrt());
                one.at = at;
                let fits = |r: f64| ways.fits(i - 1, at, r, s) && ways.missing(i - 1, at, r, o.zs, s) <= ways.missing(i, p.at, r, o.zs, s).max(ways.missing(i, q.at, r, o.zs, s));
                if let Some(r) = [one.own, thick.own, slimmer(thick.own)].into_iter().find(|r| fits(*r)) {
                    one.own = r;
                    (done[a], done[b]) = (true, true);
                    (live[a].to, live[b].to) = (Some(next.len()), Some(next.len()));
                    next.push(one);
                    continue;
                }
            }
            done[a] = true;
            let me = &live[a];
            let mut one = grown(me, me.full);
            // towards its neighbour, if they can meet before the bed
            let to = near[a].filter(|(_, d)| *d <= 2.0 * lean / h * z).map(|(b, d)| {
                let share = live[b].own / (me.own + live[b].own);
                (live[b].at - me.at) / d.max(1e-12) * lean.min(d * share)
            });
            let round = (0..16).map(|k| DVec2::from_angle(k as f64 * PI / 8.0) * lean);
            let steps: Vec<DVec2> = to.into_iter().chain([DVec2::ZERO]).chain(round).collect();
            let mut way = None;
            for r in [one.own, me.own, slimmer(me.own)] {
                // the first step from which the bed can be reached; else the one that comes closest
                let mut best: Option<(f64, DVec2)> = None;
                for v in &steps {
                    let at = me.at + *v;
                    if !ways.fits(i - 1, at, r, s) {
                        continue;
                    }
                    let m = ways.missing(i - 1, at, r, o.zs, s);
                    if best.is_none_or(|b| m < b.0 - 1e-9) {
                        best = Some((m, at));
                    }
                    if m == 0.0 {
                        break;
                    }
                }
                if let Some((m, at)) = best
                    && way.is_none_or(|(k, _, _): (f64, DVec2, f64)| m < k - 1e-9)
                {
                    way = Some((m, at, r));
                }
                if way.is_some_and(|x| x.0 == 0.0) {
                    break;
                }
            }
            if let Some((_, at, r)) = way {
                (one.at, one.own) = (at, r);
            } else if bit(&o.part[i - 1], cell(me.at)) {
                // it stands on the part
                continue;
            } else if bit(&o.kept_out[i - 1], cell(me.at)) {
                live[a].gone = true;
                continue;
            } else {
                (one.own, one.tight) = (slimmer(me.own), true);
                // away from the wall, if there is anywhere to go
                let room = |p: DVec2| if on_bed(p, w, s) { ways.at(&ways.clear[i - 1], p) } else { 0.0 };
                for v in &steps {
                    if room(me.at + *v) > room(one.at) + 1e-9 {
                        one.at = me.at + *v;
                    }
                }
            }
            live[a].to = Some(next.len());
            next.push(one);
        }
        layers[i] = std::mem::replace(&mut live, next);
    }
    // what stands on one that could not go on stands on nothing
    for i in 1..n {
        let (low, high) = layers.split_at_mut(i);
        for b in &mut high[0] {
            b.gone |= b.to.is_some_and(|t| low[i - 1][t].gone);
        }
    }
    // (the places in the layers count up to here)
    layers.iter_mut().for_each(|l| l.retain(|b| !b.gone));
    layers
}

/// Marks the cells the branches stand on.
pub(crate) fn cover(g: &Grid, branches: &[Branch], on: &mut Bits) {
    for b in branches {
        let (lo, hi) = ((b.at - g.o - DVec2::splat(b.r)) / g.cell, (b.at - g.o + DVec2::splat(b.r)) / g.cell);
        for j in lo.y.max(0.0) as usize..(hi.y.max(0.0) as usize + 1).min(g.ny) {
            for i in lo.x.max(0.0) as usize..(hi.x.max(0.0) as usize + 1).min(g.nx) {
                if g.centre(i, j).distance(b.at) <= b.r {
                    set(on, g.idx(i, j));
                }
            }
        }
    }
}

/// The lines of a layer's branches: a ring each, joined where they touch.
pub(crate) fn draw(g: &Grid, li: usize, branches: &[Branch], part: &[Bits], kept_out: &Bits, s: &Settings) -> Vec<Path> {
    let mut out = vec![];
    if branches.is_empty() {
        return out;
    }
    let w = s.line_width;
    let all: Bits = part[li].iter().zip(kept_out).map(|(a, b)| a | b).collect();
    let clear = distance_inside(g, &all, false);
    let stands_near = |c: usize| (1..=s.support_z_gap.min(li)).any(|k| bit(&part[li - k], c));
    for k in 0.. {
        let mut val = vec![-w; g.nx * g.ny];
        let mut any = false;
        for b in branches.iter().filter(|b| b.loops > k) {
            let (lo, hi) = ((b.at - g.o - DVec2::splat(b.r)) / g.cell, (b.at - g.o + DVec2::splat(b.r)) / g.cell);
            // (never on the rim of the grid, so that every line closes)
            let span = |a: f64, b: f64, n: usize| (a.floor().max(1.0) as usize)..((b.ceil().max(0.0) as usize + 1).min(n - 1));
            for j in span(lo.y, hi.y, g.ny) {
                for i in span(lo.x, hi.x, g.nx) {
                    let c = g.idx(i, j);
                    let room = clear[c] - if b.tight { 0.0 } else { s.support_gap };
                    let v = (b.r - g.centre(i, j).distance(b.at)).min(room) - (k as f64 + 0.5) * w;
                    if v > val[c] && !stands_near(c) {
                        val[c] = v;
                        any |= v > 0.0;
                    }
                }
            }
        }
        if !any {
            return out;
        }
        out.extend(contours(g, &val).into_iter().map(|pts| Path { kind: PathKind::Support, pts, closed: true, width: None }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxes(all: &[([f32; 3], [f32; 3])]) -> TriMesh {
        let mut m = TriMesh { positions: vec![], indices: vec![] };
        for (lo, hi) in all {
            let at = m.positions.len() as u32;
            m.positions.extend((0..8).map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 1 { hi[a] } else { lo[a] })));
            let f = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
            m.indices.extend(f.iter().flat_map(|q| [q[0], q[1], q[2], q[0], q[2], q[3]]).map(|i| i + at));
        }
        m
    }

    fn settings() -> Settings {
        Settings { supports: true, support_trees: true, ..Settings::default() }
    }

    /// Lays the lines of a layer on a grid, as wide as they are printed.
    fn laid(g: &Grid, paths: &[&Path], w: f64) -> Bits {
        let mut b = vec![0u64; (g.nx * g.ny).div_ceil(64)];
        for p in paths {
            let ends = p.pts.iter().zip(p.pts.iter().skip(1)).map(|(a, b)| (*a, *b)).chain(p.closed.then(|| (*p.pts.last().unwrap(), p.pts[0])));
            for (a, e) in ends {
                let r = p.width.unwrap_or(w) / 2.0;
                let steps = (a.distance(e) / g.cell).ceil().max(1.0) as usize;
                for k in 0..=steps {
                    let q = (a.lerp(e, k as f64 / steps as f64) - g.o) / g.cell;
                    let r = r / g.cell;
                    for j in (q.y - r) as usize..=(q.y + r) as usize {
                        for i in (q.x - r) as usize..=(q.x + r) as usize {
                            if DVec2::new(i as f64 + 0.5, j as f64 + 0.5).distance(q) <= r {
                                set(&mut b, g.idx(i, j));
                            }
                        }
                    }
                }
            }
        }
        b
    }

    /// What is wrong with the supports of a sliced part: lines in the air or in the part. And the
    /// places on the bed, how much material, and the furthest any place that hangs over is from
    /// a line right under it.
    fn look(sl: &Sliced) -> (usize, usize, usize, f64, f64) {
        let w = sl.settings.line_width;
        // (trees may stand beside the part)
        let (lo, hi) = (sl.min.truncate() - DVec2::splat(4.0), sl.max.truncate() + DVec2::splat(4.0));
        let size = (hi - lo) / 0.1;
        let g = Grid { o: lo, cell: 0.1, nx: size.x as usize, ny: size.y as usize };
        let of = |l: &Layer, support: bool| laid(&g, &l.paths.iter().filter(|p| (p.kind == PathKind::Support) == support).collect::<Vec<_>>(), w);
        let (mut air, mut inside, mut length, mut bridge) = (0, 0, 0.0, 0.0f64);
        let mut under: Option<(Bits, Bits)> = None;
        let mut far: f64 = 0.0;
        for l in &sl.layers {
            let (own, part) = (of(l, true), of(l, false));
            inside += (0..g.nx * g.ny).filter(|c| bit(&own, *c) && bit(&part, *c)).count();
            if let Some((s0, p0)) = &under {
                // every place of a line has something below within a line's width
                let all: Bits = s0.iter().zip(p0).map(|(a, b)| a | b).collect();
                let d = distance_inside(&g, &all, false);
                // ... but for short bridges where two rings become one: held on both sides of them
                let mut free: Bits = vec![0; own.len()];
                (0..g.nx * g.ny).filter(|c| bit(&own, *c) && d[*c] > w).for_each(|c| set(&mut free, c));
                for c in 0..g.nx * g.ny {
                    if !bit(&free, c) {
                        continue;
                    }
                    clear(&mut free, c);
                    let (mut piece, mut held, mut k) = (vec![c], vec![], 0);
                    while k < piece.len() {
                        for q in [piece[k] - 1, piece[k] + 1, piece[k] - g.nx, piece[k] + g.nx] {
                            if bit(&free, q) {
                                clear(&mut free, q);
                                piece.push(q);
                            } else if bit(&own, q) {
                                held.push(q);
                            }
                        }
                        k += 1;
                    }
                    let at = |c: usize| g.centre(c % g.nx, c / g.nx);
                    let long = piece.iter().map(|a| at(*a).distance(at(c))).fold(0.0, f64::max);
                    let apart = held.iter().map(|a| at(*a).distance(at(held[0]))).fold(0.0, f64::max);
                    bridge = bridge.max(long);
                    if long > 4.0 || held.is_empty() || (long > 0.6 && apart < 0.8 * long) {
                        println!("  hangs at z {:.2}, {}: {long:.2} long, held {apart:.2} apart", l.z, at(c));
                        air += piece.len();
                    }
                }
                far = (0..g.nx * g.ny).filter(|c| bit(&part, *c)).map(|c| d[c]).fold(far, f64::max);
            }
            for p in l.paths.iter().filter(|p| p.kind == PathKind::Support) {
                length += p.pts.windows(2).map(|q| q[0].distance(q[1])).sum::<f64>() + if p.closed { p.pts[0].distance(*p.pts.last().unwrap()) } else { 0.0 };
            }
            under = Some((own, part));
        }
        println!("  longest bridge {bridge:.2}");
        let feet = sl.layers[0].paths.iter().filter(|p| p.kind == PathKind::Support).count();
        (air, inside, feet, length, far)
    }

    /// A table: everything it carries is near a tip, nothing stands in the air, and it takes less
    /// than lines straight down.
    #[test]
    fn a_table_is_carried_by_trees_on_few_feet() {
        let m = boxes(&[([0.0, 0.0, 0.0], [6.0, 6.0, 20.0]), ([-20.0, -20.0, 20.0], [26.0, 26.0, 23.0])]);
        let sl = slice(&m, &settings()).unwrap();
        let (air, inside, feet, length, far) = look(&sl);
        println!("air {air} inside {inside} feet {feet} length {length:.0} far {far:.2}");
        let grid = look(&slice(&m, &Settings { support_trees: false, ..settings() }).unwrap());
        println!("lines straight down: {grid:?}");
        assert_eq!((air, inside), (0, 0));
        assert!(far < 1.3, "{far}");
        assert!(feet < 40 && length < 0.75 * grid.3);
    }

    /// Over a step of the part there is a way beside it to the bed, and it is taken; over a wide
    /// one there is none, and the tree stands on the part.
    #[test]
    fn trees_go_round_the_part_where_there_is_a_way() {
        for (step, side, on_bed) in [(8.0, 0.0, true), (60.0, 40.0, false)] {
            // an arm 30 mm up, over a step of the foot 5 mm high
            let m = boxes(&[([0.0, 0.0, 0.0], [6.0, 40.0, 33.0]), ([6.0, 0.0, 30.0], [16.0, 40.0, 33.0]), ([6.0 - side, -side, 0.0], [6.0 + step, 40.0 + side, 5.0])]);
            let sl = slice(&m, &settings()).unwrap();
            let (air, inside, feet, _, far) = look(&sl);
            println!("step {step}: air {air} inside {inside} feet {feet} far {far:.2}");
            assert_eq!((air, inside), (0, 0));
            assert!(far < 1.3 && (feet > 0) == on_bed);
        }
    }

    /// The other settings hold for trees as well.
    #[test]
    fn gaps_dense_layers_and_boxes_hold_for_trees() {
        let m = boxes(&[([0.0, 0.0, 0.0], [6.0, 20.0, 13.0]), ([6.0, 0.0, 10.0], [26.0, 20.0, 13.0])]);
        let layers = |s: &Settings| slice(&m, s).unwrap().layers.iter().map(|l| l.paths.iter().filter(|p| p.kind == PathKind::Support).count()).collect::<Vec<_>>();
        // 10 mm up in layers of 0.2 mm: 0 to 49 are below
        assert_eq!(layers(&settings()).iter().rposition(|k| *k > 0), Some(49));
        assert_eq!(layers(&Settings { support_z_gap: 2, ..settings() }).iter().rposition(|k| *k > 0), Some(47));
        // on dense layers, which lie on tips all over
        let dense = slice(&m, &Settings { support_interface_layers: 2, ..settings() }).unwrap();
        let (air, inside, _, _, far) = look(&dense);
        println!("dense: air {air} inside {inside} far {far:.2}");
        assert_eq!((air, inside), (0, 0));
        // lines go straight across in the topmost two, and rings are below
        let straight = |i: usize| dense.layers[i].paths.iter().filter(|p| p.kind == PathKind::Support).all(|p| !p.closed);
        assert!(straight(49) && straight(48) && !straight(47));
        // a box right through under the arm leaves no way down
        let keep = |min, max| Settings { blockers: vec![SupportBox { min, max }], ..settings() };
        let shut = keep([-50.0, -50.0, 4.0], [80.0, 80.0, 6.0]);
        assert!(layers(&shut).iter().all(|k| *k == 0));
        // one with a way beside it is gone round
        let round = slice(&m, &keep([10.0, 5.0, 2.0], [16.0, 15.0, 6.0])).unwrap();
        let (air, inside, feet, _, far) = look(&round);
        println!("round: air {air} inside {inside} feet {feet} far {far:.2}");
        assert!((air, inside) == (0, 0) && feet > 0 && far < 1.3);
    }

    /// A ball of 60 mm on a stem.
    fn ball() -> TriMesh {
        let (r, c, n) = (30.0f64, 70.0f64, 96);
        let low = -(1.0 - 25.0 / (r * r)).sqrt().asin();
        let mut line = vec![(0.0, 0.0), (25.0, 0.0), (25.0, 3.0), (5.0, 3.0)];
        line.extend((0..60).map(|k| low + (PI / 2.0 - low) * k as f64 / 60.0).map(|a| (r * a.cos(), c + r * a.sin())));
        line.push((0.0, c + r));
        let mut m = TriMesh { positions: vec![], indices: vec![] };
        for (r, z) in &line {
            m.positions.extend((0..n).map(|k| DVec2::from_angle(2.0 * PI * k as f64 / n as f64) * *r).map(|p| [p.x as f32, p.y as f32, *z as f32]));
        }
        for i in 0..line.len() as u32 - 1 {
            for k in 0..n {
                let (a, b) = (i * n + k, i * n + (k + 1) % n);
                m.indices.extend([a, b, b + n, a, b + n, a + n]);
            }
        }
        m
    }

    /// Slopes past the angle are carried all over, also with the gap beside the part: by lines
    /// as well as by trees.
    #[test]
    fn a_ball_is_carried_from_the_angle_on() {
        for trees in [false, true] {
            let sl = slice(&ball(), &Settings { support_trees: trees, ..settings() }).unwrap();
            let of = |l: &Layer| {
                let mine: Vec<&Path> = l.paths.iter().filter(|p| p.kind == PathKind::Support).collect();
                let length: f64 = mine.iter().map(|p| p.pts.windows(2).map(|q| q[0].distance(q[1])).sum::<f64>() + if p.closed { p.pts[0].distance(*p.pts.last().unwrap()) } else { 0.0 }).sum();
                (mine.len(), length.round())
            };
            println!("trees {trees}");
            for i in (0..sl.layers.len()).step_by(20) {
                println!("  z {:.1}: {:?}", sl.layers[i].z, of(&sl.layers[i]));
            }
            // the ball leans 50 degrees from upright where its height over the middle is -30 sin 50
            let end = 70.0 - 30.0 * 50f64.to_radians().sin();
            let top = sl.layers.iter().filter(|l| of(l).0 > 0).map(|l| l.z).fold(0.0, f64::max);
            let (air, inside, feet, length, far) = look(&sl);
            println!("top {top:.2} of {end:.2}; air {air} inside {inside} feet {feet} length {length:.0} far {far:.2}");
            // (the ball has a corner every 2.85 degrees: 0.96 mm in height there; and a layer)
            assert!((top - end).abs() < 1.2, "{top}");
            // (right under the slope they touch: a cell of a hundredth of a square mm here and there)
            assert!(air == 0 && inside < 10, "{air} {inside}");
        }
    }
}
