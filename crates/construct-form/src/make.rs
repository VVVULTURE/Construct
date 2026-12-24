//! Cages to begin with.

use super::*;
use std::f64::consts::TAU;

impl Cage {
    /// A box about the origin, standing on z = 0, its sides cut into so many faces.
    pub fn block(size: DVec3, cuts: [u32; 3]) -> Cage {
        let n = cuts.map(|c| c.max(1));
        let mut c = Cage::default();
        let mut index: HashMap<[u32; 3], u32> = HashMap::new();
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for end in [0, n[axis]] {
                for i in 0..n[u] {
                    for j in 0..n[v] {
                        let mut ring: Vec<u32> = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)]
                            .iter()
                            .map(|(a, b)| {
                                let mut k = [0; 3];
                                (k[axis], k[u], k[v]) = (end, *a, *b);
                                *index.entry(k).or_insert_with(|| {
                                    let part = |x: usize| f64::from(k[x]) / f64::from(n[x]);
                                    c.points.push(DVec3::new((part(0) - 0.5) * size.x, (part(1) - 0.5) * size.y, part(2) * size.z));
                                    c.points.len() as u32 - 1
                                })
                            })
                            .collect();
                        if end == 0 {
                            ring.reverse();
                        }
                        c.faces.push(ring);
                    }
                }
            }
        }
        c
    }

    /// A flat open piece on z = 0, facing up.
    pub fn plane(size: [f64; 2], cuts: [u32; 2]) -> Cage {
        let [n, m] = cuts.map(|c| c.max(1));
        let at = |i: u32, j: u32| i * (m + 1) + j;
        Cage {
            points: (0..=n).flat_map(|i| (0..=m).map(move |j| DVec3::new((f64::from(i) / f64::from(n) - 0.5) * size[0], (f64::from(j) / f64::from(m) - 0.5) * size[1], 0.0))).collect(),
            faces: (0..n).flat_map(|i| (0..m).map(move |j| vec![at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)])).collect(),
            creases: vec![],
        }
    }

    /// Rings of points one above the other, joined by faces, the ends closed or not.
    fn rings(rings: &[Vec<DVec3>], round: bool, ends: bool) -> Cage {
        let (n, m) = (rings[0].len() as u32, rings.len() as u32);
        let mut c = Cage { points: rings.concat(), ..Default::default() };
        for k in 0..if round { m } else { m - 1 } {
            let (a, b) = (k * n, (k + 1) % m * n);
            c.faces.extend((0..n).map(|i| vec![a + i, a + (i + 1) % n, b + (i + 1) % n, b + i]));
        }
        if ends && !round {
            c.faces.push((0..n).rev().collect());
            c.faces.push(((m - 1) * n..m * n).collect());
        }
        c
    }

    /// A round bar standing on z = 0, its surface through the radius at each side's corner, with
    /// flat ends and creased rims, or open.
    pub fn cylinder(radius: f64, height: f64, sides: u32, cuts: u32, closed: bool) -> Cage {
        let (n, m) = (sides.max(3), cuts.max(1));
        let out = radius * 6.0 / (4.0 + 2.0 * (TAU / f64::from(n)).cos());
        let ring = |z: f64| (0..n).map(|i| { let a = TAU * f64::from(i) / f64::from(n); DVec3::new(a.cos() * out, a.sin() * out, z) }).collect::<Vec<_>>();
        let mut c = Cage::rings(&(0..=m).map(|k| ring(height * f64::from(k) / f64::from(m))).collect::<Vec<_>>(), false, closed);
        if closed {
            c.creases = (0..n).flat_map(|i| [(edge(i, (i + 1) % n), SHARP), (edge(m * n + i, m * n + (i + 1) % n), SHARP)]).collect();
        }
        c
    }

    /// A ball about the origin out of a cube's six sides, its surface on the ball at every point.
    pub fn ball(radius: f64, cuts: u32) -> Cage {
        let mut c = Cage::block(DVec3::splat(2.0), [cuts.max(1); 3]);
        let on: Vec<DVec3> = c.points.iter().map(|p| {
            // even angles rather than even lengths
            let q = (*p - DVec3::Z).to_array().map(|x| (x * std::f64::consts::FRAC_PI_4).tan());
            DVec3::from(q).normalize() * radius
        }).collect();
        c.points.clone_from(&on);
        c.through(&on);
        c
    }

    /// A ring about z, its surface on it at every point.
    pub fn torus(radius: f64, thick: f64, round: u32, about: u32) -> Cage {
        let (n, m) = (round.max(3), about.max(3));
        let turn = |k: u32, of: u32| (TAU * f64::from(k) / f64::from(of)).sin_cos();
        let rings: Vec<Vec<DVec3>> = (0..n)
            .map(|i| {
                let (s, c) = turn(i, n);
                (0..m).map(|j| { let (t, b) = turn(j, m); let r = radius + thick * b; DVec3::new(r * c, r * s, thick * t) }).collect()
            })
            .collect();
        // round the ring the sections turn the other way
        let mut c = Cage::rings(&rings.iter().rev().cloned().collect::<Vec<_>>(), true, false);
        let on = c.points.clone();
        c.through(&on);
        c
    }

    /// A pipe along a line of places, with rounded ends, or going round where the line does.
    pub fn pipe(line: &[DVec3], radius: f64, sides: u32) -> Result<Cage, String> {
        let round = line.len() > 3 && line[0].distance(line[line.len() - 1]) < 1e-9;
        let line = if round { &line[1..] } else { line };
        let (n, m) = (sides.max(3), line.len());
        if m < 2 || line.windows(2).any(|w| w[0].distance(w[1]) < 1e-9) {
            return Err("a pipe needs two places apart, and none twice in turn".into());
        }
        let way = |k: usize| {
            let (a, b) = if round { (line[(k + m - 1) % m], line[(k + 1) % m]) } else { (line[k.saturating_sub(1)], line[(k + 1).min(m - 1)]) };
            (b - a).normalize_or_zero()
        };
        let out = radius * 6.0 / (4.0 + 2.0 * (TAU / f64::from(n)).cos());
        let mut side = way(0).any_orthonormal_vector();
        let mut frames = vec![];
        for k in 0..m {
            let w = way(k);
            if w == DVec3::ZERO {
                return Err("the pipe turns straight back".into());
            }
            // carried along without twisting more than it has to
            side = (side - w * side.dot(w)).try_normalize().unwrap_or_else(|| w.any_orthonormal_vector());
            frames.push((w, side));
        }
        if round {
            // what is left to turn when it comes back is spread along it
            let (w, s) = frames[0];
            let back = (side - w * side.dot(w)).normalize_or(s);
            let left = s.dot(back.cross(w)).atan2(s.dot(back));
            for (k, f) in frames.iter_mut().enumerate() {
                let a = -left * k as f64 / m as f64;
                f.1 = f.1 * a.cos() + f.0.cross(f.1) * a.sin();
            }
        }
        let rings: Vec<Vec<DVec3>> = line
            .iter()
            .zip(&frames)
            .map(|(p, (w, s))| {
                let t = w.cross(*s);
                (0..n).map(|i| { let (b, a) = (TAU * f64::from(i) / f64::from(n)).sin_cos(); *p + (*s * a + t * b) * out }).collect()
            })
            .collect();
        Ok(Cage::rings(&rings, round, true))
    }

    /// Moves the points so that the surface goes through the places given for them.
    pub fn through(&mut self, places: &[DVec3]) {
        let size = places.iter().map(|p| p.abs().max_element()).fold(1e-12, f64::max);
        for _ in 0..2000 {
            let now = self.surface_points();
            let mut worst = 0.0f64;
            for ((p, q), to) in self.points.iter_mut().zip(now).zip(places) {
                worst = worst.max((*to - q).abs().max_element());
                *p += (*to - q) * 1.5;
            }
            if worst < size * 1e-12 {
                break;
            }
        }
    }

    /// Where the surface is at each point of the cage.
    pub fn surface_points(&self) -> Vec<DVec3> {
        let all_four = self.faces.iter().all(|f| f.len() == 4);
        let mut p = if all_four { self.limit().0 } else { self.finer().limit().0 };
        p.truncate(self.points.len());
        p
    }
}
