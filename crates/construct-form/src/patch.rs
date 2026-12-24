//! The surface as bicubic spline patches, one for each face of the cage. Where four faces meet
//! at every corner of a face, and creases run straight on, its patch is the surface itself.
//! Elsewhere it goes through the surface at a grid of places, with its slopes there; how far it
//! is off between them can be asked. Patches beside each other have the same curve between them.

use super::*;

/// A bicubic patch over so many equal spans each way, its knots at the ends fourfold. Its first
/// way runs from the first corner of the face to the second.
#[derive(Debug, Clone)]
pub struct Patch {
    pub spans: usize,
    /// (spans + 3)² control points, the second way running fastest.
    pub net: Vec<DVec3>,
    /// The curves at its four sides, from corner to corner, and whether it runs along them.
    pub sides: [(usize, bool); 4],
    pub corners: [u32; 4],
    /// The face of the cage it belongs to.
    pub of: u32,
}

/// Patches with the curves and corners they share.
#[derive(Debug, Clone, Default)]
pub struct Patches {
    pub points: Vec<DVec3>,
    /// From corner to corner, with control points as a patch has them.
    pub curves: Vec<([u32; 2], Vec<DVec3>)>,
    pub faces: Vec<Patch>,
    /// Whether the surface bends sharply across a curve.
    pub sharp: Vec<bool>,
}

/// What a patch has to do at a grid place.
#[derive(Clone, Copy, Default)]
struct Node {
    p: DVec3,
    u: DVec3,
    v: DVec3,
    uv: DVec3,
}

/// How often the cage is cut at least; a patch has 2 to that many spans each way.
const CUTS: u32 = 3;

pub fn patches(cage: &Cage) -> Result<Patches, String> {
    cage.check()?;
    let four = cage.faces.iter().all(|f| f.len() == 4);
    let of: Vec<u32> = if four { (0..cage.faces.len() as u32).collect() } else { cage.faces.iter().enumerate().flat_map(|(k, f)| std::iter::repeat_n(k as u32, f.len())).collect() };
    let base = if four { cage.clone() } else { cage.finer() };
    let cuts = base.creases.iter().filter(|c| c.1 < SHARP).map(|c| c.1.ceil() as u32).fold(CUTS, u32::max);
    let m = 1usize << cuts;

    // the grid of points of the finer cages over each face
    let mut fine = base.clone();
    let mut grids: Vec<Vec<u32>> = base.faces.iter().map(|f| vec![f[0], f[3], f[1], f[2]]).collect();
    let mut cells: Vec<Vec<u32>> = (0..base.faces.len() as u32).map(|k| vec![k]).collect();
    for k in 0..cuts {
        let n = 1usize << k;
        let next = fine.finer();
        for (g, c) in grids.iter_mut().zip(&mut cells) {
            let mut g2 = vec![0; (2 * n + 1) * (2 * n + 1)];
            let mut c2 = vec![0; 4 * n * n];
            for i in 0..n {
                for j in 0..n {
                    let f = c[i * n + j];
                    // the four new faces of a face are where it was times four
                    for (a, b) in [(0, 0), (1, 0), (1, 1), (0, 1)] {
                        let p = g[(i + a) * (n + 1) + j + b];
                        let t = fine.faces[f as usize].iter().position(|x| *x == p).unwrap_or(0) as u32;
                        let child = 4 * f + t;
                        c2[(2 * i + a) * 2 * n + 2 * j + b] = child;
                        let ring = &next.faces[child as usize];
                        // [here, middle of the edge on, middle of the face, middle of the edge before]
                        g2[(2 * i + 2 * a) * (2 * n + 1) + 2 * j + 2 * b] = ring[0];
                        g2[(2 * i + 1) * (2 * n + 1) + 2 * j + 1] = ring[2];
                        let (along_u, along_v) = if (a == 0) == (b == 0) { (ring[1], ring[3]) } else { (ring[3], ring[1]) };
                        g2[(2 * i + 1) * (2 * n + 1) + 2 * j + 2 * b] = along_u;
                        g2[(2 * i + 2 * a) * (2 * n + 1) + 2 * j + 1] = along_v;
                    }
                }
            }
            (*g, *c) = (g2, c2);
        }
        fine = next;
    }

    let links = fine.links();
    let sharp: HashMap<Edge, f64> = fine.creases.iter().copied().collect();
    let hard = |a: u32, b: u32| { let e = edge(a, b); links.edges[&e].len() == 1 || sharp.contains_key(&e) };
    let hards = |p: u32| neighbours(&fine, p, &links.round[p as usize]).iter().filter(|q| hard(p, **q)).count();
    let at = |p: u32| fine.points[p as usize];

    // what each patch is to do at its grid places, and which corners need more thought
    let w = m + 3;
    let mut nodes: Vec<Vec<Node>> = Vec::with_capacity(grids.len());
    let mut odd: Vec<[bool; 4]> = Vec::with_capacity(grids.len());
    for (g, c) in grids.iter().zip(&cells) {
        let id = |i: usize, j: usize| g[i * (m + 1) + j];
        let mut e = vec![DVec3::ZERO; w * w];
        for i in 0..=m {
            for j in 0..=m {
                e[(i + 1) * w + j + 1] = at(id(i, j));
            }
        }
        // one row more on every side: from the face over there, or straight on at a sharp edge
        let mut rigid = [false; 4];
        for side in 0..4 {
            // a place on this side, and the one inside or outside of it, in the wide grid
            let place = |k: usize, d: isize| -> usize {
                let (i, j) = match side {
                    0 => (k as isize, -d),
                    1 => (m as isize + d, k as isize),
                    2 => (k as isize, m as isize + d),
                    _ => (-d, k as isize),
                };
                (i + 1) as usize * w + (j + 1) as usize
            };
            let on = |k: usize| match side { 0 => id(k, 0), 1 => id(m, k), 2 => id(k, m), _ => id(0, k) };
            let own = |k: usize| match side { 0 => c[k * m], 1 => c[(m - 1) * m + k], 2 => c[k * m + m - 1], _ => c[k] };
            rigid[side] = hard(on(0), on(1));
            for k in 0..m {
                let (a, b) = (on(k), on(k + 1));
                let over = links.edges[&edge(a, b)].iter().find(|f| **f != own(k)).filter(|_| !rigid[side]);
                for (p, q, k) in [(a, b, k), (b, a, k + 1)] {
                    e[place(k, 1)] = match over {
                        Some(f) => {
                            let f = &fine.faces[*f as usize];
                            let i = f.iter().position(|x| *x == p).unwrap_or(0);
                            at(if f[(i + 1) % 4] == q { f[(i + 3) % 4] } else { f[(i + 1) % 4] })
                        }
                        None => e[place(k, 0)] * 2.0 - e[place(k, -1)],
                    };
                }
            }
        }
        // and the corners of that, where the surface goes on evenly
        let mut strange = [false; 4];
        for (k, (i, j)) in [(0, 0), (m, 0), (m, m), (0, m)].into_iter().enumerate() {
            let p = id(i, j);
            let (before, after) = (rigid[(k + 3) % 4], rigid[k]);
            let (round, n) = (&links.round[p as usize], hards(p));
            let whole = neighbours(&fine, p, round).len() == round.len();
            let (a, b) = (if i == 0 { 0 } else { w - 1 }, if j == 0 { 0 } else { w - 1 });
            let (a1, b1) = (if i == 0 { 1 } else { w - 2 }, if j == 0 { 1 } else { w - 2 });
            let (a2, b2) = (if i == 0 { 2 } else { w - 3 }, if j == 0 { 2 } else { w - 3 });
            // the side with v fixed is 0 or 2: beyond it lies b
            let (hard_u, hard_v) = if k % 2 == 0 { (before, after) } else { (after, before) };
            let across = |f: u32| { let f = &fine.faces[f as usize]; let i = f.iter().position(|x| *x == p).unwrap_or(0); at(f[(i + 2) % 4]) };
            let own = c[(if i == 0 { 0 } else { m - 1 }) * m + if j == 0 { 0 } else { m - 1 }];
            let far = match (hard_u, hard_v) {
                (false, false) if n == 0 && whole && round.len() == 4 => {
                    let s = round.iter().position(|f| *f == own).unwrap_or(0);
                    Some(across(round[(s + 2) % 4]))
                }
                (true, true) if n >= 3 || round.len() == 1 => Some(at(p) * 4.0 - e[a1 * w + b2] * 2.0 - e[a2 * w + b1] * 2.0 + e[a2 * w + b2]),
                // straight on over the sharp side, when just one more face is this side of it
                (true, false) if n == 2 && side_faces(&fine, &links, p, own, &hard) == 2 => Some(e[a1 * w + b] * 2.0 - e[a2 * w + b]),
                (false, true) if n == 2 && side_faces(&fine, &links, p, own, &hard) == 2 => Some(e[a * w + b1] * 2.0 - e[a * w + b2]),
                _ => None,
            };
            strange[k] = far.is_none();
            e[a * w + b] = far.unwrap_or(at(p));
        }
        let mut all = Vec::with_capacity((m + 1) * (m + 1));
        for i in 1..=m + 1 {
            for j in 1..=m + 1 {
                let row = |f: &dyn Fn([DVec3; 3]) -> DVec3| [i - 1, i, i + 1].map(|a| f([e[a * w + j - 1], e[a * w + j], e[a * w + j + 1]]));
                let mean = |x: [DVec3; 3]| (x[0] + x[1] * 4.0 + x[2]) / 6.0;
                let slope = |x: [DVec3; 3]| (x[2] - x[0]) / 2.0;
                all.push(Node { p: mean(row(&mean)), u: slope(row(&mean)), v: mean(row(&slope)), uv: slope(row(&slope)) });
            }
        }
        nodes.push(all);
        odd.push(strange);
    }

    // corners where it does not go on evenly: the place is known, the slopes are taken from the
    // next places along the edges, the same for both patches at an edge
    let idx = |k: usize| [(0, 0), (m, 0), (m, m), (0, m)][k];
    let mut lines: HashMap<(u32, u32), DVec3> = HashMap::default();
    let mut limits: HashMap<u32, (DVec3, DVec3)> = HashMap::default();
    for ((g, n), o) in grids.iter().zip(&mut nodes).zip(&odd) {
        for k in (0..4).filter(|k| o[*k]) {
            let (i, j) = idx(k);
            let p = g[i * (m + 1) + j];
            let lim = *limits.entry(p).or_insert_with(|| fine.limit_at(p, &links.round[p as usize], &links, &sharp));
            n[i * (m + 1) + j].p = lim.0;
            let step = |x: usize, by: usize| if x == 0 { by } else { m - by };
            for (a, b) in [((step(i, 1), j), (step(i, 2), j)), ((i, step(j, 1)), (i, step(j, 2)))] {
                let next = g[a.0 * (m + 1) + a.1];
                let t = if hard(p, next) {
                    let on: Vec<u32> = neighbours(&fine, p, &links.round[p as usize]).into_iter().filter(|q| hard(p, *q)).collect();
                    match on[..] {
                        // through it without a corner
                        [x, y] => (at(next) - at(if x == next { y } else { x })) / 2.0,
                        _ => at(next) - at(p),
                    }
                } else {
                    (lim.0 * -3.0 + n[a.0 * (m + 1) + a.1].p * 4.0 - n[b.0 * (m + 1) + b.1].p) / 2.0
                };
                lines.insert((p, next), t);
            }
        }
    }
    let base_links = base.links();
    for (((g, c), n), o) in grids.iter().zip(&cells).zip(&mut nodes).zip(&odd) {
        for k in (0..4).filter(|k| o[*k]) {
            let (i, j) = idx(k);
            let p = g[i * (m + 1) + j];
            let own = c[(if i == 0 { 0 } else { m - 1 }) * m + if j == 0 { 0 } else { m - 1 }];
            let normal = plane_at(&fine, &links, p, own, &hard, &lines, limits[&p].1);
            let step = |x: usize, by: usize| if x == 0 { by } else { m - by };
            let way = |q: u32| {
                let t = lines[&(p, q)];
                if hard(p, q) { t } else { t - normal * t.dot(normal) }
            };
            let (su, sv) = (if i == 0 { 1.0 } else { -1.0 }, if j == 0 { 1.0 } else { -1.0 });
            let here = i * (m + 1) + j;
            n[here].u = way(g[step(i, 1) * (m + 1) + j]) * su;
            n[here].v = way(g[i * (m + 1) + step(j, 1)]) * sv;
            let (u1, u2) = (n[i * (m + 1) + step(j, 1)].u, n[i * (m + 1) + step(j, 2)].u);
            let (v1, v2) = (n[step(i, 1) * (m + 1) + j].v, n[step(i, 2) * (m + 1) + j].v);
            let one = (n[here].u * -3.0 + u1 * 4.0 - u2) / 2.0 * sv;
            let two = (n[here].v * -3.0 + v1 * 4.0 - v2) / 2.0 * su;
            n[here].uv = (one + two) / 2.0;
        }
    }

    let mut out = Patches { points: vec![DVec3::ZERO; base.points.len()], ..Default::default() };
    let mut found: HashMap<Edge, usize> = HashMap::default();
    for (k, (f, n)) in base.faces.iter().zip(&nodes).enumerate() {
        let net = through(n, m);
        let get = |i: usize, j: usize| net[i * w + j];
        for (c, (i, j)) in [(0, 0), (w - 1, 0), (w - 1, w - 1), (0, w - 1)].into_iter().enumerate() {
            out.points[f[c] as usize] = get(i, j);
        }
        let sides = std::array::from_fn(|s| {
            let (a, b) = (f[s], f[(s + 1) % 4]);
            let next = out.curves.len();
            let i = *found.entry(edge(a, b)).or_insert(next);
            if i == next {
                let line = (0..w).map(|t| match s { 0 => get(t, 0), 1 => get(w - 1, t), 2 => get(w - 1 - t, w - 1), _ => get(0, w - 1 - t) }).collect();
                out.curves.push(([a, b], line));
                out.sharp.push(base_links.edges[&edge(a, b)].len() == 2 && base.crease(edge(a, b)) >= SHARP);
            }
            (i, out.curves[i].0[0] == a)
        });
        out.faces.push(Patch { spans: m, net, sides, corners: [f[0], f[1], f[2], f[3]], of: of[k] });
    }
    Ok(out)
}

/// How many faces lie round a point between the sharp edges on both sides of one of them.
fn side_faces(c: &Cage, l: &Links, p: u32, own: u32, hard: &dyn Fn(u32, u32) -> bool) -> usize {
    sector(c, l, p, own, hard).len()
}

/// The faces round a point between the sharp edges on both sides of one, in turn; all of them
/// where none are sharp.
fn sector(c: &Cage, l: &Links, p: u32, own: u32, hard: &dyn Fn(u32, u32) -> bool) -> Vec<u32> {
    let round = &l.round[p as usize];
    let n = round.len();
    let first = |f: u32| { let f = &c.faces[f as usize]; let i = f.iter().position(|x| *x == p).unwrap_or(0); f[(i + 1) % f.len()] };
    let last = |f: u32| { let f = &c.faces[f as usize]; let i = f.iter().position(|x| *x == p).unwrap_or(0); f[(i + f.len() - 1) % f.len()] };
    let mut s = round.iter().position(|f| *f == own).unwrap_or(0);
    for _ in 0..n {
        if hard(p, first(round[s])) {
            break;
        }
        s = (s + n - 1) % n;
    }
    let mut all = vec![];
    for k in 0..n {
        let f = round[(s + k) % n];
        all.push(f);
        if hard(p, last(f)) {
            break;
        }
    }
    all
}

/// The way the surface looks at a point, for the faces on one side of its sharp edges.
fn plane_at(c: &Cage, l: &Links, p: u32, own: u32, hard: &dyn Fn(u32, u32) -> bool, lines: &HashMap<(u32, u32), DVec3>, smooth: DVec3) -> DVec3 {
    let round = neighbours(c, p, &l.round[p as usize]);
    if round.iter().filter(|q| hard(p, **q)).count() < 2 {
        return smooth;
    }
    let part = sector(c, l, p, own, hard);
    let ends = |f: u32| { let f = &c.faces[f as usize]; let i = f.iter().position(|x| *x == p).unwrap_or(0); (f[(i + 1) % f.len()], f[(i + f.len() - 1) % f.len()]) };
    let way = |q: u32| lines.get(&(p, q)).copied().unwrap_or(c.points[q as usize] - c.points[p as usize]).normalize_or_zero();
    let sum: DVec3 = part.iter().map(|f| { let (a, b) = ends(*f); way(a).cross(way(b)) }).sum();
    let (a, b) = (way(ends(part[0]).0), way(ends(part[part.len() - 1]).1));
    let flat = a.cross(b);
    if flat.length() > 1e-6 {
        return flat.normalize();
    }
    (sum - a * sum.dot(a)).normalize_or_zero()
}

/// The control points of the spline through values one span apart, with slopes at its ends.
fn spline(f: &[DVec3], start: DVec3, end: DVec3) -> Vec<DVec3> {
    let m = f.len() - 1;
    let mut c = vec![DVec3::ZERO; m + 3];
    (c[0], c[1]) = (f[0], f[0] + start / 3.0);
    (c[m + 2], c[m + 1]) = (f[m], f[m] - end / 3.0);
    let knot = |k: isize| k.clamp(0, m as isize) as f64;
    // how much of each of three neighbours there is at a knot
    let part = |k: usize| {
        let k = k as isize;
        let (a, b, t, d, e) = (knot(k - 2), knot(k - 1), knot(k), knot(k + 1), knot(k + 2));
        let l = (d - t) * (d - t) / ((d - a) * (d - b));
        let r = (t - b) * (t - b) / ((e - b) * (d - b));
        (l, 1.0 - l - r, r)
    };
    let mut up = vec![0.0; m + 1];
    let mut rest = vec![DVec3::ZERO; m + 1];
    for k in 1..m {
        let (l, d, r) = part(k);
        let mut v = f[k];
        let mut d = d;
        if k == 1 {
            v -= c[1] * l;
        } else {
            v -= rest[k - 1] * l;
            d -= up[k - 1] * l;
        }
        if k == m - 1 {
            v -= c[m + 1] * r;
        }
        up[k] = r / d;
        rest[k] = v / d;
    }
    for k in (1..m).rev() {
        c[k + 1] = if k == m - 1 { rest[k] } else { rest[k] - c[k + 2] * up[k] };
    }
    c
}

fn through(n: &[Node], m: usize) -> Vec<DVec3> {
    let w = m + 3;
    let get = |i: usize, j: usize| n[i * (m + 1) + j];
    // first along u in every line, then along v
    let rows: Vec<Vec<DVec3>> = (0..=m).map(|j| spline(&(0..=m).map(|i| get(i, j).p).collect::<Vec<_>>(), get(0, j).u, get(m, j).u)).collect();
    let [low, high] = [0, m].map(|j| spline(&(0..=m).map(|i| get(i, j).v).collect::<Vec<_>>(), get(0, j).uv, get(m, j).uv));
    (0..w).flat_map(|k| spline(&rows.iter().map(|r| r[k]).collect::<Vec<_>>(), low[k], high[k])).collect()
}

/// Which control points count at `t` in 0..spans, how much, and how much for the slope.
fn weights(spans: usize, t: f64) -> (usize, [f64; 4], [f64; 4]) {
    let k = (t.floor().max(0.0) as usize).min(spans - 1);
    let knot = |i: usize| (i as f64 - 3.0).clamp(0.0, spans as f64);
    let mut n = [1.0, 0.0, 0.0, 0.0];
    let mut low = n;
    for d in 1..=3 {
        low = n;
        let mut next = [0.0; 4];
        for i in 0..d {
            // of degree d - 1, number k + 4 - d + i
            let (a, b) = (knot(k + 4 - d + i), knot(k + 4 + i));
            let x = (t - a) / (b - a);
            next[i] += n[i] * (1.0 - x);
            next[i + 1] += n[i] * x;
        }
        n = next;
    }
    let mut s = [0.0; 4];
    for i in 0..3 {
        let g = 3.0 * low[i] / (knot(k + 4 + i) - knot(k + 1 + i));
        s[i] -= g;
        s[i + 1] += g;
    }
    (k, n, s)
}

impl Patch {
    /// The place at (u, v), each from 0 to the number of spans, and the slopes there.
    pub fn at(&self, u: f64, v: f64) -> (DVec3, DVec3, DVec3) {
        let w = self.spans + 3;
        let ((i, a, da), (j, b, db)) = (weights(self.spans, u), weights(self.spans, v));
        let sum = |a: &[f64; 4], b: &[f64; 4]| (0..4).map(|x| (0..4).map(|y| self.net[(i + x) * w + j + y] * (a[x] * b[y])).sum::<DVec3>()).sum::<DVec3>();
        (sum(&a, &b), sum(&da, &b), sum(&a, &db))
    }
}

impl Patches {
    /// How far the patches are from the surface at most, over places four times as close as
    /// those they go through.
    pub fn off(&self, cage: &Cage) -> f64 {
        let mut fine = if cage.faces.iter().all(|f| f.len() == 4) { cage.clone() } else { cage.finer() };
        let spans = self.faces.first().map_or(1, |f| f.spans);
        let cuts = spans.trailing_zeros() + 2;
        // each face of the cage with the place of its corners on the patch
        let mut on: Vec<(u32, [[f64; 2]; 4])> = (0..fine.faces.len() as u32).map(|k| (k, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]])).collect();
        for _ in 0..cuts {
            on = on
                .iter()
                .flat_map(|(k, c)| {
                    let mid = |a: [f64; 2], b: [f64; 2]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                    let middle = mid(c[0], c[2]);
                    let (k, c) = (*k, *c);
                    (0..4).map(move |i| (k, [c[i], mid(c[i], c[(i + 1) % 4]), middle, mid(c[(i + 3) % 4], c[i])]))
                })
                .collect();
            fine = fine.finer();
        }
        let (places, ways) = fine.limit();
        let sharp: std::collections::HashSet<u32> = fine.links().edges.iter().filter(|(_, f)| f.len() == 1).flat_map(|(e, _)| *e).chain(fine.creases.iter().flat_map(|c| c.0)).collect();
        let mut seen = vec![false; places.len()];
        let mut worst = 0.0f64;
        for (f, (k, c)) in fine.faces.iter().zip(&on) {
            for (p, t) in f.iter().zip(c) {
                if !std::mem::replace(&mut seen[*p as usize], true) {
                    let q = self.faces[*k as usize].at(t[0] * spans as f64, t[1] * spans as f64).0;
                    // sliding along the surface is no distance from it
                    let d = q - places[*p as usize];
                    worst = worst.max(if sharp.contains(p) { d.length() } else { d.dot(ways[*p as usize]).abs() });
                }
            }
        }
        worst
    }
}

impl Patches {
    /// The volume they close, or the part of it over the origin, by Gauss's rule in every span.
    pub fn volume(&self) -> f64 {
        let g = [(-0.774_596_669_241_483_4, 5.0 / 9.0), (0.0, 8.0 / 9.0), (0.774_596_669_241_483_4, 5.0 / 9.0)];
        let mut all = 0.0;
        for f in &self.faces {
            // twice as fine as the spans: the product has a higher degree than the rule takes
            for i in 0..2 * f.spans {
                for j in 0..2 * f.spans {
                    for (a, wa) in g {
                        for (b, wb) in g {
                            let (q, u, v) = f.at((i as f64 + 0.5 + a / 2.0) / 2.0, (j as f64 + 0.5 + b / 2.0) / 2.0);
                            all += q.dot(u.cross(v)) / 3.0 * wa * wb / 16.0;
                        }
                    }
                }
            }
        }
        all
    }
}
