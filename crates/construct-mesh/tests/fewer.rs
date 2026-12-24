//! Fewer triangles on meshes as they come out of files: open ones, ones that touch themselves in a
//! corner or along an edge, with triangles of no size, far from the origin. What must hold is
//! counted and measured here, apart from how the triangles are taken away.

use construct_mesh::TriMesh;
use construct_mesh::simplify::{Until, simplify};
use glam::DVec3;
use std::collections::{BTreeMap, BTreeSet};

struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn part(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Corners and triangles, a corner for each place.
#[derive(Clone, Default)]
struct Net {
    at: Vec<DVec3>,
    tris: Vec<[usize; 3]>,
}

impl Net {
    fn add(&mut self, o: &Net, by: DVec3) {
        let n = self.at.len();
        self.at.extend(o.at.iter().map(|p| *p + by));
        self.tris.extend(o.tris.iter().map(|t| t.map(|v| v + n)));
    }
    /// A surface over a grid; `round` joins its ends.
    fn over(nu: usize, nv: usize, round: [bool; 2], at: impl Fn(f64, f64) -> DVec3) -> Net {
        let (cu, cv) = (if round[0] { nu } else { nu + 1 }, if round[1] { nv } else { nv + 1 });
        let mut n = Net::default();
        for j in 0..cv {
            for i in 0..cu {
                n.at.push(at(i as f64 / nu as f64, j as f64 / nv as f64));
            }
        }
        let k = |i: usize, j: usize| (j % cv) * cu + i % cu;
        for j in 0..nv {
            for i in 0..nu {
                n.tris.extend([[k(i, j), k(i + 1, j), k(i + 1, j + 1)], [k(i, j), k(i + 1, j + 1), k(i, j + 1)]]);
            }
        }
        n
    }
    fn block(n: usize, size: DVec3) -> Net {
        let mut all = Net::default();
        for (o, x, y) in [(DVec3::ZERO, DVec3::Y, DVec3::X), (DVec3::Z, DVec3::X, DVec3::Y), (DVec3::ZERO, DVec3::X, DVec3::Z), (DVec3::Y, DVec3::Z, DVec3::X), (DVec3::ZERO, DVec3::Z, DVec3::Y), (DVec3::X, DVec3::Y, DVec3::Z)] {
            all.add(&Net::over(n, n, [false, false], |u, v| (o + x * u + y * v) * size), DVec3::ZERO);
        }
        all
    }
    fn mesh(&self) -> TriMesh {
        TriMesh { positions: self.at.iter().map(|p| p.as_vec3().to_array()).collect(), indices: self.tris.iter().flatten().map(|v| *v as u32).collect() }
    }
}

/// What a mesh is made of, by the places of its corners.
#[derive(Debug, PartialEq)]
struct Made {
    parts: usize,
    /// Corners less edges plus triangles.
    euler: i64,
    /// Edges with one triangle, and with more than two.
    open: usize,
    crowded: usize,
    /// Edges that two triangles run along the same way.
    against: usize,
    flat: usize,
    volume: f64,
    area: f64,
}

fn made(m: &TriMesh) -> Made {
    let mut seen = BTreeMap::new();
    let ids: Vec<usize> = m.positions.iter().map(|p| { let n = seen.len(); *seen.entry(p.map(|v| (v + 0.0).to_bits())).or_insert(n) }).collect();
    let mut edges: BTreeMap<(usize, usize), (usize, i64)> = BTreeMap::new();
    let mut root: Vec<usize> = (0..seen.len()).collect();
    fn top(root: &mut [usize], mut v: usize) -> usize {
        while root[v] != v {
            root[v] = root[root[v]];
            v = root[v];
        }
        v
    }
    let (mut volume, mut area, mut flat, mut tris) = (0.0, 0.0, 0, 0);
    let mut used = BTreeSet::new();
    for t in m.indices.chunks_exact(3) {
        let v = [0, 1, 2].map(|i| ids[t[i] as usize]);
        if v[0] == v[1] || v[1] == v[2] || v[2] == v[0] {
            flat += 1;
            continue;
        }
        tris += 1;
        used.extend(v);
        for i in 0..3 {
            let (a, b) = (v[i], v[(i + 1) % 3]);
            let e = edges.entry((a.min(b), a.max(b))).or_default();
            e.0 += 1;
            e.1 += if a < b { 1 } else { -1 };
            let (x, y) = (top(&mut root, a), top(&mut root, b));
            root[x] = y;
        }
        let [a, b, c] = [0, 1, 2].map(|i| DVec3::from(m.positions[t[i] as usize].map(f64::from)));
        let n = (b - a).cross(c - a);
        if n.length() < 1e-9 * (b - a).length().max((c - a).length()).powi(2) {
            flat += 1;
        }
        area += n.length() / 2.0;
        volume += a.dot(b.cross(c)) / 6.0;
    }
    let parts = used.iter().filter(|v| root[**v] == **v).count();
    Made {
        parts,
        euler: used.len() as i64 - edges.len() as i64 + tris,
        open: edges.values().filter(|e| e.0 == 1).count(),
        crowded: edges.values().filter(|e| e.0 > 2).count(),
        against: edges.values().filter(|e| e.0 == 2 && e.1 != 0).count(),
        flat,
        volume,
        area,
    }
}

/// How far a place is from a triangle: the least over its plane, if it is over the triangle, and
/// its edges.
fn far(p: DVec3, t: [DVec3; 3]) -> f64 {
    let edge = |a: DVec3, b: DVec3| { let d = b - a; (a + d * ((p - a).dot(d) / d.length_squared().max(1e-300)).clamp(0.0, 1.0)).distance(p) };
    let mut best = edge(t[0], t[1]).min(edge(t[1], t[2])).min(edge(t[2], t[0]));
    if let Some(n) = (t[1] - t[0]).cross(t[2] - t[0]).try_normalize()
        && (0..3).all(|i| (t[(i + 1) % 3] - t[i]).cross(p - t[i]).dot(n) >= 0.0)
    {
        best = best.min((p - t[0]).dot(n).abs());
    }
    best
}

fn tris(m: &TriMesh) -> Vec<[DVec3; 3]> {
    m.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|i| DVec3::from(m.positions[t[i] as usize].map(f64::from)))).collect()
}

/// The furthest of places on `a` from `b`.
fn off(d: &mut Dice, a: &TriMesh, b: &TriMesh, n: usize) -> f64 {
    let (a, b) = (tris(a), tris(b));
    (0..n)
        .map(|_| {
            let t = a[d.below(a.len())];
            let (mut u, mut v) = (d.part(), d.part());
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            let p = if d.below(4) == 0 { t[d.below(3)] } else { t[0] + (t[1] - t[0]) * u + (t[2] - t[0]) * v };
            b.iter().map(|t| far(p, *t)).fold(f64::INFINITY, f64::min)
        })
        .fold(0.0, f64::max)
}

/// Something of that sort, and what it is.
fn any(d: &mut Dice) -> (Net, String) {
    use std::f64::consts::TAU;
    let n = 4 + d.below(9);
    let size = DVec3::new(4.0 + 20.0 * d.part(), 4.0 + 20.0 * d.part(), 1.0 + 10.0 * d.part());
    let (a, b, c) = (d.part() * 9.0, d.part() * 9.0, d.part() * 2.0);
    let wave = move |u: f64, v: f64| DVec3::new(u * 30.0, v * 30.0, c * ((u * a).sin() + (v * b).cos()));
    let ring = |r: f64| move |u: f64, v: f64| { let (x, y) = (TAU * u, TAU * v); DVec3::new((10.0 + r * y.cos()) * x.cos(), (10.0 + r * y.cos()) * x.sin(), r * y.sin()) };
    let pipe = |u: f64, v: f64| DVec3::new(5.0 * (TAU * u).cos(), 5.0 * (TAU * u).sin(), 20.0 * v);
    let block = Net::block(n, size);
    let (mut net, what): (Net, &str) = match d.below(9) {
        0 => (block, "a block"),
        1 => (Net::over(4 * n, 2 * n, [true, true], ring(3.0)), "a ring"),
        2 => (Net::over(2 * n, 2 * n, [false, false], wave), "a wave"),
        3 => (Net::over(4 * n, n, [true, false], pipe), "a pipe"),
        // two that have only a corner in common, only an edge, or a piece of a side
        4 | 5 | 6 => {
            let mut two = block.clone();
            let (by, what) = match d.below(3) { 0 => (size, "two at a corner"), 1 => (size.with_x(0.0), "two at an edge"), _ => (size * DVec3::X, "two side by side") };
            two.add(&block, by);
            (two, what)
        }
        // a sheet that touches itself: two waves with one corner in common
        7 => {
            let mut two = Net::over(2 * n, 2 * n, [false, false], |u, v| DVec3::new(u * 30.0, v * 30.0, c * (u * a).sin() * v));
            let o = two.clone();
            two.add(&o, DVec3::new(-30.0, -30.0, 0.0) - (o.at[o.at.len() - 1] - DVec3::new(30.0, 30.0, 0.0)));
            (two, "two sheets at a corner")
        }
        // a very thin one
        _ => (Net::block(n, size.with_z(0.02)), "a thin one"),
    };
    let mut what = String::from(what);
    if d.below(3) == 0 {
        // holes in it
        for _ in 0..1 + d.below(6) {
            net.tris.swap_remove(d.below(net.tris.len()));
        }
        what += ", with holes";
    }
    if d.below(3) == 0 {
        // corners put into edges, on one side only: triangles of no size close the gap
        for _ in 0..1 + d.below(5) {
            let k = d.below(net.tris.len());
            let [a, b, c] = net.tris[k];
            let m = net.at.len();
            net.at.push((net.at[a] + net.at[b]) / 2.0);
            net.tris[k] = [a, m, c];
            net.tris.extend([[m, b, c], [a, b, m]]);
        }
        what += ", with triangles of no size";
    }
    if d.below(6) == 0 {
        let k = d.below(net.tris.len());
        let [a, b, _] = net.tris[k];
        net.tris.push([a, b, b]);
        what += ", with one that has two corners";
    }
    if d.below(4) == 0 {
        let by = [100.0, 3000.0, 1e5][d.below(3)];
        net.at.iter_mut().for_each(|p| *p += DVec3::splat(by));
        what += &format!(", {by} out");
    }
    (net, what)
}

#[test]
fn meshes_of_any_sort_stay_what_they_are() {
    let many = std::env::var("CONSTRUCT_MANY").map_or(250, |n| n.parse().unwrap());
    // (and some that once came out wrong)
    let seeds: Vec<u64> = match std::env::var("CONSTRUCT_SEED") { Ok(s) => vec![s.parse().unwrap()], Err(_) => (0..many).chain([309, 978, 1816, 2057, 6020]).collect() };
    let (mut worst, mut back, mut wrong) = (0.0f64, 0.0f64, vec![]);
    for seed in seeds {
        let d = &mut Dice(seed);
        let (net, what) = any(d);
        let m = net.mesh();
        // (what far out has become of it in short numbers is what counts)
        let was = made(&m);
        let long = net.at.iter().map(|p| (*p - net.at[0]).length()).fold(0.0, f64::max);
        let digit = net.at.iter().map(|p| p.abs().max_element()).fold(0.0, f64::max) * 2f64.powi(-23);
        let ask = [0.001, 0.01, 0.1, 0.5][d.below(4)];
        let until = if d.below(3) > 0 { Until::Off(ask) } else { Until::Left(m.triangle_count() / (2 + d.below(20))) };
        let s = simplify(&m, &[], until, &|| false).unwrap();
        let now = made(&s.mesh);
        let mut say = |w: String| wrong.push(format!("{seed}: {what}, {until:?}: {w}\n   {was:?}\n   {now:?}"));
        if (now.parts, now.euler, now.crowded, now.against) != (was.parts, was.euler, was.crowded, was.against) || (now.open == 0) != (was.open == 0) {
            say("it is another surface".into());
        }
        if now.flat > was.flat {
            say("new triangles of no size".into());
        }
        if let Until::Off(o) = until && s.off > o {
            say(format!("{} off", s.off));
        }
        let there = off(d, &m, &s.mesh, 300);
        let here = off(d, &s.mesh, &m, 300);
        let least = 4.0 * digit + 1e-5;
        if there > 2.2 * s.off + least || here > 3.0 * s.off + least {
            say(format!("said {:.5}, measured {there:.5} and {here:.5} back, of {long:.0}", s.off));
        }
        if s.off > least {
            (worst, back) = (worst.max(there / s.off), back.max(here / s.off));
        }
    }
    println!("FEWER: at most {worst:.2} times what was said, {back:.2} the other way; {} wrong", wrong.len());
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.iter().take(12).cloned().collect::<Vec<_>>().join("\n"));
}
