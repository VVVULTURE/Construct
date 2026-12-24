//! Skins out of several lines: one carried along another, or run through one after the other.

use super::*;
use crate::make::long;
use glam::DQuat;

impl Line {
    fn reversed(&self) -> Line {
        let turn = |i: usize| if self.round { (self.places.len() - i) % self.places.len() } else { self.places.len() - 1 - i };
        Line { places: (0..self.places.len()).map(|i| self.places[turn(i)]).collect(), corner: (0..self.places.len()).map(|i| self.corner[turn(i)]).collect(), round: self.round }
    }

    /// One that goes round, begun `by` places on.
    fn begun(&self, by: usize) -> Line {
        let mut l = self.clone();
        l.places.rotate_left(by);
        l.corner.rotate_left(by);
        l
    }

    /// `total` faces among pieces by their length, one each at least: the next always to where
    /// the faces are longest.
    fn shared(pieces: &[Vec<DVec3>], total: usize) -> Result<Vec<usize>, String> {
        Line::counts(pieces, 1)?;
        let mut n = vec![1usize; pieces.len()];
        for _ in pieces.len()..total {
            let long = |i: usize| long(&pieces[i]) / n[i] as f64;
            let k = (0..n.len()).max_by(|a, b| long(*a).total_cmp(&long(*b)).then(b.cmp(a))).unwrap_or(0);
            n[k] += 1;
        }
        Ok(n)
    }

    fn middle(&self) -> DVec3 {
        self.places.iter().sum::<DVec3>() / self.places.len() as f64
    }

    /// Lines with as many places each, that belong together in turn: each begins and runs so as
    /// to lie closest to the one before. Where all have as many pieces, those belong together
    /// too, so that corners meet corners.
    pub fn alike(all: &[Vec<Vec<DVec3>>], n: u32) -> Result<Vec<Line>, String> {
        let first = all.first().ok_or("no lines")?;
        let as_many = all.iter().all(|q| q.len() == first.len());
        // else each has as many faces in all, shared out among its own pieces
        let total = all.iter().map(Vec::len).max().unwrap_or(1).max(n as usize);
        let mut out: Vec<Line> = vec![];
        for p in all {
            let l = Line::with_counts(p, &if as_many { Line::counts(first, n)? } else { Line::shared(p, total)? })?;
            let Some(before) = out.last() else {
                out.push(l);
                continue;
            };
            if l.round != before.round {
                return Err("either all of the lines go round, or none".into());
            }
            let (a, b) = (before.middle(), l.middle());
            let off = |l: &Line| before.places.iter().zip(&l.places).map(|(p, q)| ((*p - a) - (*q - b)).length_squared()).sum::<f64>();
            let ways = [l.clone(), l.reversed()];
            let best = ways
                .iter()
                .flat_map(|l| (0..if l.round { l.places.len() } else { 1 }).map(|k| l.begun(k)))
                .map(|l| (off(&l) - 1e-9 * l.corner.iter().zip(&before.corner).filter(|(a, b)| **a && **b).count() as f64, l))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            out.extend(best.map(|b| b.1));
        }
        Ok(out)
    }
}

impl Cage {
    /// A line carried along another from where it is, square to it as it was at the start and
    /// turned no more than it has to; where the other has a corner, mitred there and sharp.
    pub fn swept(line: &Line, path: &Line, ends: bool) -> Result<Cage, String> {
        let mid = line.middle();
        let m = path.places.len();
        // from its end that is nearer, or from the nearest place where it goes round
        let path = if path.round {
            let k = (0..m).min_by(|a, b| path.places[*a].distance(mid).total_cmp(&path.places[*b].distance(mid))).unwrap_or(0);
            path.begun(k)
        } else if path.places[m - 1].distance(mid) < path.places[0].distance(mid) - 1e-9 {
            path.reversed()
        } else {
            path.clone()
        };
        let p = &path.places;
        let step = |a: usize, b: usize| (p[b % m] - p[a % m]).normalize_or_zero();
        // the way into each place and out of it
        let (mut ways, mut turn) = (vec![], vec![DQuat::IDENTITY]);
        for k in 0..m {
            let into = if k > 0 { step(k - 1, k) } else if path.round { step(m - 1, m) } else { step(0, 1) };
            let on = if k + 1 < m || path.round { step(k, k + 1) } else { into };
            if into == DVec3::ZERO || on == DVec3::ZERO || into.dot(on) < -0.999 {
                return Err("the path turns straight back or stands still".into());
            }
            ways.push((into, on));
        }
        let along = |k: usize| if path.corner[k] { ways[k].1 } else { (ways[k].0 + ways[k].1).normalize() };
        for k in 1..=m {
            // after a corner the way on counts, before it the way in
            let to = if k == m { if !path.round { break } else if path.corner[0] { ways[0].0 } else { along(0) } } else if path.corner[k] { ways[k].0 } else { along(k) };
            turn.push((DQuat::from_rotation_arc(along(k - 1), to) * turn[k - 1]).normalize());
            if k < m && path.corner[k] {
                turn[k] = (DQuat::from_rotation_arc(ways[k].0, ways[k].1) * turn[k]).normalize();
            }
        }
        // what is left to turn when it comes back is spread along the path
        let left = if path.round {
            let w = along(0);
            let back = if path.corner[0] { DQuat::from_rotation_arc(ways[0].0, ways[0].1) * turn[m] } else { turn[m] };
            let s = w.any_orthonormal_vector();
            let b = back * s;
            s.dot(b.cross(w)).atan2(s.dot(b))
        } else {
            0.0
        };
        let rows: Vec<Vec<DVec3>> = (0..m)
            .map(|k| {
                let (a, b) = ways[k];
                let q = DQuat::from_axis_angle(along(k), -left * k as f64 / m as f64) * turn[k];
                line.places
                    .iter()
                    .map(|x| {
                        let d = q * (*x - p[0]);
                        if !path.corner[k] || (!path.round && k == 0) {
                            return p[k] + d;
                        }
                        // on along the way out, back to the plane between the two ways
                        let n = a + b;
                        p[k] + d - b * (d.dot(n) / b.dot(n))
                    })
                    .collect()
            })
            .collect();
        let sharp: Vec<bool> = (0..m).map(|k| path.corner[k] && (path.round || k > 0)).collect();
        Cage::carried_over(&vec![line.corner.clone(); m], &sharp, line.round, &rows, path.round, ends)
    }

    /// A skin through lines that belong together (see [`Line::alike`]), with so many rows from
    /// each to the next.
    pub fn lofted(lines: &[Line], cuts: u32, round: bool, ends: bool) -> Result<Cage, String> {
        let m = lines.len();
        if m < if round { 3 } else { 2 } {
            return Err("a loft needs two lines, or three to come back to the first".into());
        }
        let cuts = cuts.max(1);
        let (mut rows, mut corners) = (vec![], vec![]);
        let at = |k: i64, i: usize| -> DVec3 {
            let n = m as i64;
            if round {
                lines[k.rem_euclid(n) as usize].places[i]
            } else if k < 0 {
                lines[0].places[i] * 2.0 - lines[1].places[i]
            } else if k >= n {
                lines[m - 1].places[i] * 2.0 - lines[m - 2].places[i]
            } else {
                lines[k as usize].places[i]
            }
        };
        for k in 0..if round { m } else { m - 1 } {
            let next = (k + 1) % m;
            for j in 0..cuts {
                let t = f64::from(j) / f64::from(cuts);
                let k = k as i64;
                rows.push((0..lines[0].places.len()).map(|i| {
                    let (a, b, c, d) = (at(k - 1, i), at(k, i), at(k + 1, i), at(k + 2, i));
                    (b * 2.0 + (c - a) * t + (a * 2.0 - b * 5.0 + c * 4.0 - d) * t * t + (b * 3.0 - a - c * 3.0 + d) * t * t * t) / 2.0
                }).collect::<Vec<_>>());
                // a corner of one line that the next has not goes out in the first face
                corners.push(if j == 0 { lines[k as usize].corner.clone() } else { lines[k as usize].corner.iter().zip(&lines[next].corner).map(|(a, b)| *a && *b).collect() });
            }
        }
        if !round {
            rows.push(lines[m - 1].places.clone());
            corners.push(lines[m - 1].corner.clone());
        }
        let sharp = vec![false; rows.len()];
        Cage::carried_over(&corners, &sharp, lines[0].round, &rows, round, ends)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn poly(p: &[[f64; 3]]) -> Vec<Vec<DVec3>> {
        (0..p.len()).map(|i| vec![p[i].into(), p[(i + 1) % p.len()].into()]).collect()
    }

    fn square(half: f64, z: f64) -> Vec<Vec<DVec3>> {
        poly(&[[-half, -half, z], [half, -half, z], [half, half, z], [-half, half, z]])
    }

    fn circle(r: f64, z: f64) -> Vec<Vec<DVec3>> {
        vec![(0..=360).map(|i| { let (s, c) = (f64::from(i % 360) * PI / 180.0).sin_cos(); DVec3::new(r * c, r * s, z) }).collect()]
    }

    fn open(p: &[[f64; 3]]) -> Vec<Vec<DVec3>> {
        p.windows(2).map(|w| vec![w[0].into(), w[1].into()]).collect()
    }

    fn sound(c: &Cage) -> f64 {
        c.check().unwrap();
        assert!(c.is_closed());
        c.mesh(4).volume()
    }

    #[test]
    fn carried_along_lines_with_corners() {
        let s = Line::along(&square(5.0, 0.0), 8).unwrap();
        let straight = Line::along(&open(&[[0.0, 0.0, 0.0], [0.0, 0.0, 20.0]]), 3).unwrap();
        assert!((sound(&Cage::swept(&s, &straight, true).unwrap()) - 2000.0).abs() < 1e-6);
        // the other way round it begins at the end that is nearer, too
        assert!((sound(&Cage::swept(&s, &straight.reversed(), true).unwrap()) - 2000.0).abs() < 1e-6);
        // round two corners, one out of the plane: mitred, so area times length
        let bent = Line::along(&open(&[[0.0, 0.0, 0.0], [0.0, 0.0, 30.0], [40.0, 0.0, 30.0], [40.0, 50.0, 30.0]]), 9).unwrap();
        let c = Cage::swept(&s, &bent, true).unwrap();
        assert!((sound(&c) - 100.0 * 120.0).abs() < 1e-5, "{}", c.mesh(4).volume());
        let far = c.points.iter().fold(DVec3::NEG_INFINITY, |a, b| a.max(*b));
        assert!(far.distance(DVec3::new(45.0, 50.0, 35.0)) < 1e-9, "{far}");
        // all round a frame, closed
        let frame = Line::along(&poly(&[[0.0, 0.0, 0.0], [0.0, 0.0, 60.0], [80.0, 0.0, 60.0], [80.0, 0.0, 0.0]]), 12).unwrap();
        let little = Line::along(&square(2.0, 0.0).iter().map(|p| p.iter().map(|q| *q + DVec3::Z * 20.0).collect()).collect::<Vec<_>>(), 4).unwrap();
        let c = Cage::swept(&little, &frame, true).unwrap();
        assert!((sound(&c) - 16.0 * 280.0).abs() < 1e-5, "{}", c.mesh(4).volume());
    }

    #[test]
    fn carried_along_curves() {
        let s = Line::along(&circle(3.0, 0.0), 12).unwrap();
        // a quarter of a circle of 40, begun square to the profile
        let arc = vec![(0..=90).map(|i| { let (b, a) = (f64::from(i) * PI / 180.0).sin_cos(); DVec3::new(40.0 - 40.0 * a, 0.0, 40.0 * b) }).collect::<Vec<_>>()];
        let c = Cage::swept(&s, &Line::along(&arc, 10).unwrap(), true).unwrap();
        // its rounded ends are taken in a little: a cap with soft edges
        let want = PI * 9.0 * PI * 20.0;
        assert!((sound(&c) / want - 1.0).abs() < 0.02, "{} {want}", c.mesh(4).volume());
        // a whole ring, and one that climbs and comes back, whose turning has to close
        let ring = |h: f64| vec![(0..=360).map(|i| { let (b, a) = (f64::from(i % 360) * PI / 180.0).sin_cos(); DVec3::new(40.0 - 40.0 * a, h * (2.0 * f64::from(i % 360) * PI / 180.0).sin(), 40.0 * b) }).collect::<Vec<_>>()];
        let c = Cage::swept(&s, &Line::along(&ring(0.0), 24).unwrap(), true).unwrap();
        assert!((sound(&c) / (PI * 9.0 * PI * 80.0) - 1.0).abs() < 0.01, "{}", c.mesh(4).volume());
        let q = Line::along(&square(3.0, 0.0), 4).unwrap();
        let c = Cage::swept(&q, &Line::along(&ring(12.0), 32).unwrap(), true).unwrap();
        sound(&c);
        // no face is turned over: each ring lies nearly as the one before
        let (rows, n) = (32, 4);
        assert_eq!(c.points.len(), rows * n);
        for k in 0..rows {
            let side = |k: usize| (c.points[(k % rows) * n + 1] - c.points[(k % rows) * n]).normalize();
            assert!(side(k).dot(side(k + 1)) > 0.9, "{k}: {}", side(k).dot(side(k + 1)));
        }
    }

    #[test]
    fn run_through_lines_in_turn() {
        // a frustum: h/3 (A + B + root AB)
        let l = Line::alike(&[square(5.0, 0.0), square(10.0, 30.0)], 8).unwrap();
        let c = Cage::lofted(&l, 2, false, true).unwrap();
        assert!((sound(&c) - 7000.0).abs() < 1e-6, "{}", c.mesh(4).volume());
        // begun at another corner and run the other way it is the same
        let turned: Vec<Vec<DVec3>> = poly(&[[10.0, 10.0, 30.0], [10.0, -10.0, 30.0], [-10.0, -10.0, 30.0], [-10.0, 10.0, 30.0]]);
        let l = Line::alike(&[square(5.0, 0.0), turned], 8).unwrap();
        assert!((sound(&Cage::lofted(&l, 1, false, true).unwrap()) - 7000.0).abs() < 1e-6);
        // from a square to a circle: between the two in size, through both
        let l = Line::alike(&[square(5.0, 0.0), circle(5.0, 20.0)], 16).unwrap();
        let c = Cage::lofted(&l, 3, false, true).unwrap();
        let v = sound(&c);
        assert!(v > PI * 25.0 * 20.0 && v < 2000.0, "{v}");
        // the ends are what was given: straight sides with corners, and round
        let m = c.mesh(4);
        let (mut low, mut high) = (0, 0);
        for p in &m.points {
            let q = *p;
            let side = q.x.abs().max(q.y.abs());
            if q.z < 1e-6 && side > 3.0 {
                assert!(side < 5.0 + 1e-5);
                low += usize::from(side > 5.0 - 1e-5);
            }
            if q.z > 20.0 - 1e-5 && q.truncate().length() > 4.9 {
                assert!(q.truncate().length() < 5.02);
                high += 1;
            }
        }
        assert!(low > 60 && high > 60, "{low} {high}");
        let corner = m.points.iter().map(|p| (p[0] - 5.0).hypot(p[1] - 5.0).hypot(p[2])).fold(f64::MAX, f64::min);
        assert!(corner < 1e-5, "{corner}");
        // the corner of the square goes to the circle at 45 degrees, not aslant
        for i in 0..16 {
            let (a, b) = (l[0].places[i].truncate().normalize(), l[1].places[i].truncate().normalize());
            assert!(a.dot(b) > 0.95, "{i} {a} {b}");
        }
        // a triangle into a square: sides and corners of both stay
        let l = Line::alike(&[poly(&[[-6.0, -4.0, 0.0], [6.0, -4.0, 0.0], [0.0, 7.0, 0.0]]), square(5.0, 10.0)], 12).unwrap();
        assert_eq!(l.iter().map(|l| (l.places.len(), l.corner.iter().filter(|c| **c).count())).collect::<Vec<_>>(), [(12, 3), (12, 4)]);
        sound(&Cage::lofted(&l, 2, false, true).unwrap());
        // open lines make an open skin, both kinds together none
        let line = |z: f64| open(&[[0.0, 0.0, z], [10.0, 0.0, z]]);
        let l = Line::alike(&[line(0.0), line(5.0), line(12.0)], 3).unwrap();
        assert!(!Cage::lofted(&l, 1, false, true).unwrap().is_closed());
        assert!(Line::alike(&[line(0.0), circle(5.0, 5.0)], 8).is_err());
        assert!(Cage::lofted(&l[..1], 1, false, true).is_err());
    }

    /// Three circles about a bent way, and round and back to the first.
    #[test]
    fn a_loft_that_closes() {
        let at = |a: f64| -> Vec<Vec<DVec3>> {
            let q = DQuat::from_axis_angle(DVec3::Y, a);
            circle(4.0, 0.0).iter().map(|p| p.iter().map(|x| q * (*x + DVec3::X * 30.0)).collect()).collect()
        };
        let l = Line::alike(&(0..6).map(|k| at(f64::from(k) * PI / 3.0)).collect::<Vec<_>>(), 12).unwrap();
        let c = Cage::lofted(&l, 3, true, true).unwrap();
        assert!((sound(&c) / (PI * 16.0 * 60.0 * PI) - 1.0).abs() < 0.03, "{}", c.mesh(4).volume());
    }
}
