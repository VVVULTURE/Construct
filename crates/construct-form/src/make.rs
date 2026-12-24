//! Cages to begin with.

use super::*;
use std::f64::consts::TAU;

/// A line in space as so many places, some of them corners.
#[derive(Debug, Clone, Default)]
pub struct Line {
    pub places: Vec<DVec3>,
    pub corner: Vec<bool>,
    /// It ends where it begins (which is there once).
    pub round: bool,
}

pub(crate) fn long(p: &[DVec3]) -> f64 {
    p.windows(2).map(|w| w[0].distance(w[1])).sum()
}

impl Line {
    /// Some `n` places along pieces that follow each other, each given closely spaced; every end
    /// of a piece is one of them, a corner where the way turns by more than 20 degrees.
    pub fn along(pieces: &[Vec<DVec3>], n: u32) -> Result<Line, String> {
        Line::with_counts(pieces, &Line::counts(pieces, n)?)
    }

    /// How many faces each piece gets of `n` in all.
    pub(crate) fn counts(pieces: &[Vec<DVec3>], n: u32) -> Result<Vec<usize>, String> {
        let whole: f64 = pieces.iter().map(|p| long(p)).sum();
        if pieces.iter().any(|p| p.len() < 2) || !(whole > 1e-6) {
            return Err("the line has no length".into());
        }
        Ok(pieces.iter().map(|p| (long(p) / whole * f64::from(n)).round().max(1.0) as usize).collect())
    }

    /// The same with so many faces to each piece.
    pub(crate) fn with_counts(pieces: &[Vec<DVec3>], counts: &[usize]) -> Result<Line, String> {
        let mut l = Line::default();
        let ways: Vec<(DVec3, DVec3)> = pieces.iter().map(|p| ((p[1] - p[0]).normalize_or_zero(), (p[p.len() - 1] - p[p.len() - 2]).normalize_or_zero())).collect();
        l.round = pieces[0][0].distance(pieces[pieces.len() - 1][pieces[pieces.len() - 1].len() - 1]) < 1e-6;
        let bent = |a: DVec3, b: DVec3| a.dot(b) < 0.94;
        for (i, p) in pieces.iter().enumerate() {
            let all = long(p);
            let k = counts[i];
            let before = if i > 0 { Some(ways[i - 1].1) } else { l.round.then(|| ways[ways.len() - 1].1) };
            let (mut at, mut gone) = (0, 0.0);
            for j in 0..k {
                let want = all * j as f64 / k as f64;
                while at + 2 < p.len() && gone + p[at].distance(p[at + 1]) < want {
                    gone += p[at].distance(p[at + 1]);
                    at += 1;
                }
                let step = p[at].distance(p[at + 1]).max(1e-300);
                l.places.push(p[at].lerp(p[at + 1], ((want - gone) / step).clamp(0.0, 1.0)));
                l.corner.push(j == 0 && before.is_some_and(|w| bent(w, ways[i].0)));
            }
        }
        if !l.round {
            l.places.push(*pieces[pieces.len() - 1].last().unwrap_or(&DVec3::ZERO));
            l.corner.push(false);
        }
        if l.places.len() < if l.round { 3 } else { 2 } {
            return Err("the line needs more faces along it".into());
        }
        Ok(l)
    }
}

impl Cage {
    /// A box about the origin, standing on z = 0, its sides cut into so many faces.
    pub fn block(size: DVec3, cuts: [u32; 3]) -> Cage {
        let n = cuts.map(|c| c.max(1));
        let mut c = Cage::default();
        let mut index: HashMap<[u32; 3], u32> = HashMap::default();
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

    /// A line carried from place to place, its corners staying sharp, the ends closed (and sharp)
    /// if it goes round and that is wanted. The surface goes through every place.
    fn carried(line: &Line, rows: &[Vec<DVec3>], round: bool, ends: bool) -> Result<Cage, String> {
        Cage::carried_over(&vec![line.corner.clone(); rows.len()], &vec![false; rows.len()], line.round, rows, round, ends)
    }

    /// The same where each row has its own corners, and some rows are sharp all along.
    pub(crate) fn carried_over(corner: &[Vec<bool>], sharp: &[bool], closed: bool, rows: &[Vec<DVec3>], round: bool, ends: bool) -> Result<Cage, String> {
        let n = rows[0].len();
        let ends = ends && closed && !round;
        let mut c = Cage { points: rows.concat(), ..Default::default() };
        let at = |k: usize, i: usize| (k % rows.len() * n + i % n) as u32;
        let (along, across) = (if closed { n } else { n - 1 }, if round { rows.len() } else { rows.len() - 1 });
        for k in 0..across {
            c.faces.extend((0..along).map(|i| vec![at(k, i), at(k, i + 1), at(k + 1, i + 1), at(k + 1, i)]));
            // (a corner that ends here goes out within one face: without that edge its own row would
            // be rounded there)
            c.creases.extend((0..n).filter(|i| corner[k][*i] || corner[(k + 1) % rows.len()][*i]).map(|i| (edge(at(k, i), at(k + 1, i)), SHARP)));
        }
        for k in (0..rows.len()).filter(|k| sharp[*k]) {
            c.creases.extend((0..along).map(|i| (edge(at(k, i), at(k, i + 1)), SHARP)));
        }
        if ends {
            c.faces.push((0..n).rev().map(|i| at(0, i)).collect());
            c.faces.push((0..n).map(|i| at(rows.len() - 1, i)).collect());
            for k in [0, rows.len() - 1] {
                c.creases.extend((0..n).map(|i| (edge(at(k, i), at(k, i + 1)), SHARP)));
            }
        }
        // places that are one, as on the axis of a turn, are one point
        let mut into = BTreeMap::new();
        let mut seen: HashMap<[i64; 3], u32> = HashMap::default();
        for (p, k) in c.points.iter().zip(0..) {
            let first = *seen.entry(p.to_array().map(|v| (v * 1e6).round() as i64)).or_insert(k);
            if first != k {
                into.insert(k, first);
            }
        }
        if !into.is_empty() {
            c.joined(&into);
        }
        c.creases.sort_by_key(|a| a.0);
        c.creases.dedup_by_key(|a| a.0);
        c.check()?;
        if c.is_closed() && c.mesh(1).volume() < 0.0 {
            c.faces.iter_mut().for_each(|f| f.reverse());
        }
        let on = c.points.clone();
        c.through(&on);
        Ok(c)
    }

    /// A line drawn out along a way in so many rows.
    pub fn drawn(line: &Line, by: DVec3, cuts: u32, ends: bool) -> Result<Cage, String> {
        if by.length() < 1e-6 {
            return Err("give it a length".into());
        }
        let m = cuts.max(1);
        let rows: Vec<Vec<DVec3>> = (0..=m).map(|k| line.places.iter().map(|p| *p + by * (f64::from(k) / f64::from(m))).collect()).collect();
        Cage::carried(line, &rows, false, ends)
    }

    /// A line turned about an axis through a place, by an angle (once round at most).
    pub fn turned(line: &Line, o: DVec3, axis: DVec3, angle: f64, cuts: u32, ends: bool) -> Result<Cage, String> {
        let axis = axis.try_normalize().ok_or("the axis points nowhere")?;
        if angle.abs() < 1e-6 || angle.abs() > TAU + 1e-9 {
            return Err("turn it by more than nothing and once round at most".into());
        }
        let far = |p: DVec3| p - o - axis * (p - o).dot(axis);
        let out = line.places.iter().map(|p| far(*p)).max_by(|a, b| a.length().total_cmp(&b.length())).unwrap_or(DVec3::ZERO);
        if out.length() < 1e-6 {
            return Err("the line lies on the axis".into());
        }
        if line.places.iter().any(|p| far(*p).dot(out) < -1e-6 * out.length()) {
            return Err("the line crosses the axis it is turned about".into());
        }
        let whole = angle.abs() > TAU - 1e-9;
        let m = cuts.max(if whole { 3 } else { 1 });
        let rows: Vec<Vec<DVec3>> = (0..if whole { m } else { m + 1 })
            .map(|k| {
                let q = glam::DQuat::from_axis_angle(axis, angle * f64::from(k) / f64::from(m));
                line.places.iter().map(|p| if far(*p).length() < 1e-6 { *p - far(*p) } else { o + q * (*p - o) }).collect()
            })
            .collect();
        Cage::carried(line, &rows, whole, ends)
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
            if worst < size * 1e-11 {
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
