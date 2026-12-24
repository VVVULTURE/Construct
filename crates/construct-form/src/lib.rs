//! Free-form shapes: a cage of points, edges and faces, and the smooth surface it stands for
//! (Catmull and Clark's subdivision, with creases as DeRose, Kass and Truong have them). The
//! surface is the limit of cutting the cage finer and finer; its places and slopes are had
//! exactly, without doing so.

use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod edges;
mod change;
mod lines;
mod carry;
mod make;
mod patch;
pub use make::Line;
use edges::HashMap;
pub use edges::Edges;
pub use patch::{Patch, Patches, patches};

/// An edge by its two points, the lower first.
pub type Edge = [u32; 2];

pub fn edge(a: u32, b: u32) -> Edge {
    if a < b { [a, b] } else { [b, a] }
}

/// A crease this strong stays sharp however fine the cage is cut.
pub const SHARP: f64 = 10.0;

/// A cage. Its faces go round counter-clockwise seen from outside.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cage {
    pub points: Vec<DVec3>,
    pub faces: Vec<Vec<u32>>,
    /// How sharp edges are: for how many cuts they stay so, up to 4, or [`SHARP`] for ever.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub creases: Vec<(Edge, f64)>,
}

/// How a cage hangs together.
pub struct Links {
    /// Each edge with the faces beside it.
    pub edges: Edges,
    /// The faces round each point, in order where they go round.
    pub round: Vec<Vec<u32>>,
}

impl Cage {
    /// What is wrong with it, if anything is: a surface needs every edge between two faces that
    /// run along it opposite ways, or at a rim, and at every point one round of faces.
    pub fn check(&self) -> Result<(), String> {
        let n = self.points.len() as u32;
        if self.faces.is_empty() {
            return Err("a form needs a face".into());
        }
        if let Some(p) = self.points.iter().position(|p| !p.is_finite() || p.abs().max_element() > 1e7) {
            return Err(format!("point {} lies nowhere", p + 1));
        }
        let mut ways: HashMap<(u32, u32), u32> = HashMap::default();
        for (k, f) in self.faces.iter().enumerate() {
            if f.len() < 3 || f.iter().any(|p| *p >= n) {
                return Err(format!("face {} does not go round three points or more", k + 1));
            }
            let mut own = f.clone();
            own.sort_unstable();
            own.dedup();
            if own.len() != f.len() {
                return Err(format!("face {} goes through a point twice", k + 1));
            }
            for i in 0..f.len() {
                if ways.insert((f[i], f[(i + 1) % f.len()]), k as u32).is_some() {
                    return Err(format!("two faces run the same way along the edge from point {} to {}", f[i] + 1, f[(i + 1) % f.len()] + 1));
                }
            }
        }
        let l = self.links();
        for (p, faces) in l.round.iter().enumerate() {
            let of: Vec<_> = self.faces.iter().filter(|f| f.contains(&(p as u32))).collect();
            if of.is_empty() {
                return Err(format!("point {} belongs to no face", p + 1));
            }
            if faces.len() != of.len() {
                return Err(format!("the faces at point {} hang together only there", p + 1));
            }
        }
        if let Some((e, s)) = self.creases.iter().find(|(e, s)| !l.edges.contains_key(e) || !((0.0..=4.0).contains(s) || *s == SHARP) || e[0] >= e[1]) {
            return Err(format!("the crease {}-{} of {s} is not one, or on no edge", e[0] + 1, e[1] + 1));
        }
        Ok(())
    }

    pub fn links(&self) -> Links {
        let sides: usize = self.faces.iter().map(Vec::len).sum();
        let mut edges: Vec<(Edge, u32)> = Vec::with_capacity(sides);
        // from a point, the face that leaves it towards another
        let mut out: HashMap<(u32, u32), u32> = HashMap::with_capacity_and_hasher(sides, Default::default());
        let mut any: Vec<Vec<u32>> = vec![vec![]; self.points.len()];
        for (k, f) in self.faces.iter().enumerate() {
            for i in 0..f.len() {
                let (a, b) = (f[i], f[(i + 1) % f.len()]);
                edges.push((edge(a, b), k as u32));
                out.insert((a, b), k as u32);
                any[a as usize].push(k as u32);
            }
        }
        let round = any
            .iter()
            .enumerate()
            .map(|(p, faces)| {
                let p = p as u32;
                let Some(&some) = faces.first() else { return vec![] };
                // back to the rim, if there is one, then round the other way
                let before = |f: u32| { let f = &self.faces[f as usize]; let i = f.iter().position(|x| *x == p).unwrap_or(0); f[(i + f.len() - 1) % f.len()] };
                let after = |f: u32| { let f = &self.faces[f as usize]; let i = f.iter().position(|x| *x == p).unwrap_or(0); f[(i + 1) % f.len()] };
                // the face on the right of a face at p: the one that runs back along its first edge
                let right = |f: u32| out.get(&(after(f), p)).copied();
                let left = |f: u32| out.get(&(p, before(f))).copied();
                let mut start = some;
                for _ in 0..faces.len() {
                    match right(start) {
                        Some(f) if f != some => start = f,
                        _ => break,
                    }
                }
                let mut all = vec![start];
                while let Some(f) = left(all[all.len() - 1]).filter(|f| *f != start && all.len() < faces.len()) {
                    all.push(f);
                }
                all
            })
            .collect();
        Links { edges: Edges::new(self.points.len(), edges), round }
    }

    /// The parts that hang together, each a cage of its own with the numbers its faces have here.
    pub fn pieces(&self) -> Vec<(Cage, Vec<u32>)> {
        let mut root: Vec<u32> = (0..self.points.len() as u32).collect();
        fn top(root: &mut [u32], mut p: u32) -> u32 {
            while root[p as usize] != p {
                root[p as usize] = root[root[p as usize] as usize];
                p = root[p as usize];
            }
            p
        }
        for f in &self.faces {
            let a = top(&mut root, f[0]);
            for p in f {
                let b = top(&mut root, *p);
                root[a.max(b) as usize] = a.min(b);
            }
        }
        let mut found: BTreeMap<u32, (Cage, Vec<u32>, HashMap<u32, u32>)> = BTreeMap::new();
        for (k, f) in self.faces.iter().enumerate() {
            let (c, of, to) = found.entry(top(&mut root, f[0])).or_default();
            let ring = f
                .iter()
                .map(|p| *to.entry(*p).or_insert_with(|| { c.points.push(self.points[*p as usize]); c.points.len() as u32 - 1 }))
                .collect();
            c.faces.push(ring);
            of.push(k as u32);
        }
        for (e, s) in &self.creases {
            if let Some((c, _, to)) = found.get_mut(&top(&mut root, e[0])) {
                c.creases.push((edge(to[&e[0]], to[&e[1]]), *s));
            }
        }
        found.into_values().map(|(c, of, _)| (c, of)).collect()
    }

    pub fn crease(&self, e: Edge) -> f64 {
        self.creases.iter().find(|c| c.0 == e).map_or(0.0, |c| c.1)
    }

    /// Whether it closes a space.
    pub fn is_closed(&self) -> bool {
        self.links().edges.values().all(|f| f.len() == 2)
    }

    /// The cage cut finer once: every face into four-sided ones, round a point in its middle. The
    /// surface stays the same.
    pub fn finer(&self) -> Cage {
        let l = self.links();
        let sharp: HashMap<Edge, f64> = self.creases.iter().copied().collect();
        // a rim stays where it is
        let hard = |e: &Edge| if l.edges[e].len() == 1 { SHARP } else { sharp.get(e).copied().unwrap_or(0.0) };
        let at = |p: u32| self.points[p as usize];
        let n = self.points.len();
        let middles: Vec<DVec3> = self.faces.iter().map(|f| f.iter().map(|p| at(*p)).sum::<DVec3>() / f.len() as f64).collect();
        let index = |e: &Edge| (n + self.faces.len() + l.edges.place(e).expect("an edge of a face")) as u32;
        let mut points = Vec::with_capacity(n + self.faces.len() + l.edges.len());
        for (p, faces) in l.round.iter().enumerate() {
            let here = self.points[p];
            let beside = neighbours(self, p as u32, faces);
            let mut hards: Vec<(f64, DVec3)> = beside.iter().map(|q| (hard(&edge(p as u32, *q)), at(*q))).filter(|h| h.0 > 0.0).collect();
            let smooth = || {
                let k = faces.len() as f64;
                let f = faces.iter().map(|f| middles[*f as usize]).sum::<DVec3>() / k;
                let r = beside.iter().map(|q| (at(*q) + here) / 2.0).sum::<DVec3>() / k;
                (f + r * 2.0 + here * (k - 3.0)) / k
            };
            hards.sort_by(|a, b| b.0.total_cmp(&a.0));
            let single = beside.len() != faces.len() && faces.len() == 1;
            points.push(match hards.len() {
                _ if single => here,
                0 | 1 => smooth(),
                2 => {
                    // sharp so far, and only partly in the last cut
                    let t = ((hards[0].0 + hards[1].0) / 2.0).min(1.0);
                    smooth_or(t, &smooth, (here * 6.0 + hards[0].1 + hards[1].1) / 8.0)
                }
                _ => {
                    let t = (hards.iter().map(|h| h.0).sum::<f64>() / hards.len() as f64).min(1.0);
                    smooth_or(t, &smooth, here)
                }
            });
        }
        points.extend(&middles);
        for (e, faces) in l.edges.iter() {
            let mid = (at(e[0]) + at(e[1])) / 2.0;
            let t = hard(e).min(1.0);
            points.push(if t >= 1.0 { mid } else { mid * t + (mid * 2.0 + faces.iter().map(|f| middles[*f as usize]).sum::<DVec3>()) / 4.0 * (1.0 - t) });
        }
        let mut faces = Vec::with_capacity(self.faces.iter().map(Vec::len).sum());
        for (k, f) in self.faces.iter().enumerate() {
            for i in 0..f.len() {
                let (before, here, after) = (f[(i + f.len() - 1) % f.len()], f[i], f[(i + 1) % f.len()]);
                faces.push(vec![here, index(&edge(here, after)), (n + k) as u32, index(&edge(before, here))]);
            }
        }
        let creases = self
            .creases
            .iter()
            .filter(|c| c.1 > 1.0)
            .flat_map(|(e, s)| {
                let left = if *s >= SHARP { *s } else { s - 1.0 };
                e.map(|p| (edge(p, index(e)), left))
            })
            .collect();
        Cage { points, faces, creases }
    }

    /// Where the surface is at each point of a cage of four-sided faces (one cut at least), and
    /// the way it looks there.
    pub fn limit(&self) -> (Vec<DVec3>, Vec<DVec3>) {
        let l = self.links();
        let sharp: HashMap<Edge, f64> = self.creases.iter().copied().collect();
        let mut all = (Vec::with_capacity(self.points.len()), Vec::with_capacity(self.points.len()));
        for (p, faces) in l.round.iter().enumerate() {
            let (q, n) = self.limit_at(p as u32, faces, &l, &sharp);
            all.0.push(q);
            all.1.push(n);
        }
        all
    }

    fn limit_at(&self, p: u32, faces: &[u32], l: &Links, sharp: &HashMap<Edge, f64>) -> (DVec3, DVec3) {
        let at = |p: u32| self.points[p as usize];
        let here = at(p);
        let beside = neighbours(self, p, faces);
        let hard: Vec<usize> = (0..beside.len()).filter(|i| { let e = edge(p, beside[*i]); l.edges[&e].len() == 1 || sharp.get(&e).is_some_and(|s| *s > 0.0) }).collect();
        let flat = || faces.iter().map(|f| face_normal(self, *f)).sum::<DVec3>().normalize_or_zero();
        let k = faces.len() as f64;
        match hard[..] {
            _ if faces.len() == 1 => (here, flat()),
            [] | [_] => {
                // across from p in each face
                let far: Vec<DVec3> = faces.iter().map(|f| { let f = &self.faces[*f as usize]; let i = f.iter().position(|x| *x == p).unwrap_or(0); at(f[(i + 2) % f.len()]) }).collect();
                let e = beside.iter().map(|q| at(*q)).sum::<DVec3>();
                let q = (here * k * k + e * 4.0 + far.iter().sum::<DVec3>()) / (k * (k + 5.0));
                let turn = std::f64::consts::TAU / k;
                let a = 1.0 + turn.cos() + (turn / 2.0).cos() * (2.0 * (9.0 + turn.cos())).sqrt();
                let slope = |shift: usize| -> DVec3 {
                    (0..faces.len())
                        .map(|i| {
                            let c = |j: usize| (turn * (j + faces.len() - shift % faces.len()) as f64).cos();
                            at(beside[i]) * (a * c(i)) + far[i] * (c(i) + c(i + 1))
                        })
                        .sum()
                };
                (q, slope(0).cross(slope(1)).normalize_or_zero())
            }
            [a, b] => ((at(beside[a]) + here * 4.0 + at(beside[b])) / 6.0, flat()),
            _ => (here, flat()),
        }
    }

    /// Triangles close to the surface, for show and for measuring: cut `cuts` times, each point
    /// where the surface is. With the face of this cage each belongs to.
    pub fn mesh(&self, cuts: u32) -> Mesh {
        let (mut fine, mut from) = (self.clone(), (0..self.faces.len() as u32).collect::<Vec<_>>());
        for _ in 0..cuts.max(1) {
            from = fine.faces.iter().zip(&from).flat_map(|(f, k)| std::iter::repeat_n(*k, f.len())).collect();
            fine = fine.finer();
        }
        let (points, normals) = fine.limit();
        let mut m = Mesh { points, normals, triangles: vec![], face: vec![] };
        for (f, k) in fine.faces.iter().zip(from) {
            // along the shorter way across
            let d = |a: u32, b: u32| m.points[a as usize].distance_squared(m.points[b as usize]);
            let [a, b, c, e] = [f[0], f[1], f[2], f[3]];
            m.triangles.extend(if d(a, c) <= d(b, e) { [[a, b, c], [a, c, e]] } else { [[a, b, e], [b, c, e]] });
            m.face.extend([k, k]);
        }
        m
    }
}

/// Triangles on the surface of a form.
#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub points: Vec<DVec3>,
    pub normals: Vec<DVec3>,
    pub triangles: Vec<[u32; 3]>,
    pub face: Vec<u32>,
}

impl Mesh {
    pub fn volume(&self) -> f64 {
        self.triangles.iter().map(|t| t.map(|p| self.points[p as usize])).map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum()
    }
}

fn smooth_or(t: f64, smooth: &dyn Fn() -> DVec3, hard: DVec3) -> DVec3 {
    if t >= 1.0 { hard } else { hard * t + smooth() * (1.0 - t) }
}

/// The points an edge goes to from `p`, in the order of the faces round it: the first belongs to
/// the first face, on its right. At a rim there is one more than there are faces.
fn neighbours(c: &Cage, p: u32, faces: &[u32]) -> Vec<u32> {
    let mut all = Vec::with_capacity(faces.len() + 1);
    let mut last = 0;
    for f in faces {
        let f = &c.faces[*f as usize];
        let i = f.iter().position(|x| *x == p).unwrap_or(0);
        all.push(f[(i + 1) % f.len()]);
        last = f[(i + f.len() - 1) % f.len()];
    }
    if all.first() != Some(&last) {
        all.push(last);
    }
    all
}

/// Square to a face, as long as twice its area.
fn face_normal(c: &Cage, f: u32) -> DVec3 {
    let f = &c.faces[f as usize];
    let at = |i: usize| c.points[f[i % f.len()] as usize];
    (0..f.len()).map(|i| (at(i) - at(0)).cross(at(i + 1) - at(0))).sum()
}

#[cfg(test)]
mod tests;
