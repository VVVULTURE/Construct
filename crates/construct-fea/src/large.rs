//! Static studies where the part moves so far that its shape changes the answer, or its metal yields. The load comes
//! on in steps; in each, Newton's way finds where forces balance, and a step that does not get there is cut.
//!
//! Strain is Green's, against the part as it was, so that turning makes none. Yielding is von Mises', the yield stress
//! rising in a straight line with the plastic strain. Its strain is taken off Green's: right for any turn, but for
//! strains of a few per cent, not for forming.

use super::tet::{at_nodes, balance, places, real_slopes, sums, weights};
use super::*;
use nalgebra::Matrix3;
use rayon::prelude::*;

type V6 = SVector<f64, 6>;

/// What a study takes into account beyond a linear one.
#[derive(Debug, Clone, PartialEq)]
pub struct Further {
    /// The change of shape while it moves.
    pub large: bool,
    /// Yielding above the material's yield strength, which rises by so many MPa for a plastic strain of 1.
    pub yielding: Option<f64>,
    /// The load goes to each of these shares of the whole in turn: `[1.0]` puts it on, `[1.0, 0.0]` takes it off again.
    pub shares: Vec<f64>,
    /// How many steps to begin with for the whole load.
    pub steps: usize,
}

impl Default for Further {
    fn default() -> Self {
        Further { large: true, yielding: None, shares: vec![1.0], steps: 10 }
    }
}

/// Where the part is at one share of the load.
#[derive(Debug, Clone)]
pub struct Stage {
    pub share: f64,
    pub displacement: Vec<DVec3>,
    /// xx, yy, zz, xy, yz, zx at every node (MPa), in the part as it has moved.
    pub stress: Vec<[f64; 6]>,
    pub von_mises: Vec<f64>,
    /// Plastic strain at every node, all of it added up.
    pub plastic: Vec<f64>,
    /// What the supports push with (N), at every node.
    pub reaction: Vec<DVec3>,
    pub iterations: usize,
}

/// All that was reached, and why it went no further if it did not.
#[derive(Debug, Clone)]
pub struct Way {
    pub stages: Vec<Stage>,
    pub gave_up: Option<String>,
}

/// Plastic strain so far at a place, and all of it added up.
#[derive(Debug, Clone, Copy, Default)]
struct Past {
    strain: V6,
    sum: f64,
}

struct Metal {
    d: M6,
    shear: f64,
    /// Yield strength and how it rises.
    yields: Option<(f64, f64)>,
}

fn deviator(s: &V6) -> V6 {
    let p = (s[0] + s[1] + s[2]) / 3.0;
    V6::new(s[0] - p, s[1] - p, s[2] - p, s[3], s[4], s[5])
}

fn mises(s: &V6) -> f64 {
    let d = deviator(s);
    (1.5 * (d[0] * d[0] + d[1] * d[1] + d[2] * d[2] + 2.0 * (d[3] * d[3] + d[4] * d[4] + d[5] * d[5]))).sqrt()
}

impl Metal {
    /// Stress for a strain, how it changes with it, and what is plastic then.
    fn stress(&self, strain: &V6, past: &Past) -> (V6, M6, Past) {
        let s = self.d * (strain - past.strain);
        let q = mises(&s);
        let Some((first, rise)) = self.yields.filter(|y| q > y.0 + y.1 * past.sum) else { return (s, self.d, *past) };
        let g = self.shear;
        // straight back to the yield stress (Simo and Hughes, Computational Inelasticity, box 3.2)
        let more = (q - first - rise * past.sum) / (3.0 * g + rise);
        let way = deviator(&s);
        let new = s - way * (3.0 * g * more / q);
        let flow = way * (1.5 * more / q);
        let strain = past.strain + V6::new(flow[0], flow[1], flow[2], 2.0 * flow[3], 2.0 * flow[4], 2.0 * flow[5]);
        let unit = way * (1.5f64.sqrt() / q);
        let mut d = self.d + unit * unit.transpose() * (6.0 * g * g * (more / q - 1.0 / (3.0 * g + rise)));
        let k = 6.0 * g * g * more / q;
        for i in 0..3 {
            for j in 0..3 {
                d[(i, j)] -= k * if i == j { 2.0 / 3.0 } else { -1.0 / 3.0 };
            }
            d[(i + 3, i + 3)] -= k / 2.0;
        }
        (new, d, Past { strain, sum: past.sum + more })
    }
}

/// What is worked out once for a place in an element: slopes and how much of the volume it stands for.
type Place = ([[f64; 3]; 10], f64);

pub(crate) struct Part<'a> {
    m: &'a TetMesh,
    metal: Metal,
    large: bool,
    /// The places each element is summed at, then the four where its stress is best if those are others.
    places: Vec<Vec<Place>>,
}

impl<'a> Part<'a> {
    pub fn new(m: &'a TetMesh, material: &Material, large: bool, yielding: Option<f64>) -> Part<'a> {
        let places: Vec<Vec<Place>> = m
            .tets
            .par_iter()
            .map(|t| {
                let p = m.corners(t);
                let own = sums(&p);
                let more = if own.len() == 4 { vec![] } else { places().map(|l| (l, 0.0)).to_vec() };
                own.into_iter().chain(more).map(|(l, w)| { let (g, det) = real_slopes(&p, l); (g, det * w / 6.0) }).collect()
            })
            .collect();
        Part { m, metal: Metal { d: elasticity(material), shear: material.youngs / (2.0 * (1.0 + material.poisson)), yields: yielding.map(|h| (material.yield_strength, h)) }, large, places }
    }

    /// Nothing plastic anywhere yet.
    fn fresh(&self) -> Vec<Vec<Past>> {
        self.places.iter().map(|p| vec![Past::default(); p.len()]).collect()
    }

    /// How stiff an element is against small movements from `u`.
    pub fn stiffness(&self, t: usize, u: &[DVec3]) -> SMatrix<f64, 30, 30> {
        self.element(t, u, &vec![Past::default(); self.places[t].len()], true).map_or_else(SMatrix::zeros, |e| e.1)
    }

    /// The forces with which a springy part holds against `u`; nothing if an element is turned inside out.
    pub fn forces(&self, u: &[DVec3]) -> Option<Vec<DVec3>> {
        let all: Option<Vec<_>> = (0..self.m.tets.len()).into_par_iter().map(|t| self.element(t, u, &[Past::default(); 18][..self.places[t].len()], false).map(|e| e.0)).collect();
        let mut f = vec![DVec3::ZERO; u.len()];
        for (t, own) in self.m.tets.iter().zip(all?) {
            t.iter().enumerate().for_each(|(i, n)| f[*n as usize] += DVec3::new(own[3 * i], own[3 * i + 1], own[3 * i + 2]));
        }
        Some(f)
    }

    /// Its stress at the nodes and von Mises' of it.
    pub fn stresses(&self, u: &[DVec3]) -> (Vec<[f64; 6]>, Vec<f64>) {
        let s = self.stage(0.0, u, &self.fresh(), vec![], 0);
        (s.stress, s.von_mises)
    }

    /// One element moved by `u`: its forces at the nodes, how they change, and what is plastic then.
    fn element(&self, t: usize, u: &[DVec3], past: &[Past], tangent: bool) -> Option<(SVector<f64, 30>, SMatrix<f64, 30, 30>, Vec<Past>)> {
        let mut f = SVector::<f64, 30>::zeros();
        let mut k = SMatrix::<f64, 30, 30>::zeros();
        let mut now = Vec::with_capacity(past.len());
        for ((g, part), past) in self.places[t].iter().zip(past) {
            let (way, strain) = self.strain(t, g, u)?;
            let (s, d, new) = self.metal.stress(&strain, past);
            now.push(new);
            if *part == 0.0 {
                continue;
            }
            // how the strain changes when a node moves
            let mut b = SMatrix::<f64, 6, 30>::zeros();
            for (n, g) in g.iter().enumerate() {
                for a in 0..3 {
                    let c = 3 * n + a;
                    for i in 0..3 {
                        b[(i, c)] = way[(a, i)] * g[i];
                    }
                    for (r, (i, j)) in [(3, (0, 1)), (4, (1, 2)), (5, (2, 0))] {
                        b[(r, c)] = way[(a, i)] * g[j] + way[(a, j)] * g[i];
                    }
                }
            }
            f += b.transpose() * s * *part;
            if !tangent {
                continue;
            }
            k += b.transpose() * (d * b) * *part;
            if self.large {
                let s = Matrix3::new(s[0], s[3], s[5], s[3], s[1], s[4], s[5], s[4], s[2]);
                let pull: Vec<nalgebra::Vector3<f64>> = g.iter().map(|g| s * nalgebra::Vector3::from(*g) * *part).collect();
                for (i, p) in pull.iter().enumerate() {
                    for (j, g) in g.iter().enumerate() {
                        let v = p.x * g[0] + p.y * g[1] + p.z * g[2];
                        (0..3).for_each(|a| k[(3 * i + a, 3 * j + a)] += v);
                    }
                }
            }
        }
        Some((f, k, now))
    }

    /// How the part there is turned and stretched, and its strain; nothing if it is turned inside out.
    fn strain(&self, t: usize, g: &[[f64; 3]; 10], u: &[DVec3]) -> Option<(Matrix3<f64>, V6)> {
        let mut h = Matrix3::<f64>::zeros();
        for (g, n) in g.iter().zip(&self.m.tets[t]) {
            let u = u[*n as usize].to_array();
            for a in 0..3 {
                for i in 0..3 {
                    h[(a, i)] += u[a] * g[i];
                }
            }
        }
        let (way, e) = if self.large { (h + Matrix3::identity(), (h + h.transpose() + h.transpose() * h) / 2.0) } else { (Matrix3::identity(), (h + h.transpose()) / 2.0) };
        (way.determinant() > 0.0 && e.iter().all(|v| v.is_finite())).then(|| (way, V6::new(e[(0, 0)], e[(1, 1)], e[(2, 2)], 2.0 * e[(0, 1)], 2.0 * e[(1, 2)], 2.0 * e[(2, 0)])))
    }

    /// The largest strain anywhere.
    fn stretch(&self, u: &[DVec3]) -> f64 {
        let most = |t: usize| self.places[t].iter().map(|(g, _)| self.strain(t, g, u).map_or(f64::INFINITY, |(_, e)| (0..6).map(|k| if k < 3 { e[k].abs() } else { e[k].abs() / 2.0 }).fold(0.0, f64::max))).fold(0.0, f64::max);
        (0..self.m.tets.len()).into_par_iter().map(most).reduce(|| 0.0, f64::max)
    }

    /// The forces with which all elements hold against `u`, and what is plastic then.
    fn holds(&self, u: &[DVec3], past: &[Vec<Past>]) -> Option<(Vec<DVec3>, Vec<Vec<Past>>)> {
        let all: Option<Vec<_>> = (0..self.m.tets.len()).into_par_iter().map(|t| self.element(t, u, &past[t], false).map(|e| (e.0, e.2))).collect();
        let mut f = vec![DVec3::ZERO; u.len()];
        let mut now = Vec::with_capacity(past.len());
        for (t, (own, p)) in self.m.tets.iter().zip(all?) {
            t.iter().enumerate().for_each(|(i, n)| f[*n as usize] += DVec3::new(own[3 * i], own[3 * i + 1], own[3 * i + 2]));
            now.push(p);
        }
        Some((f, now))
    }

    fn stage(&self, share: f64, u: &[DVec3], past: &[Vec<Past>], reaction: Vec<DVec3>, iterations: usize) -> Stage {
        let best: Vec<([(DVec3, [f64; 6]); 4], [(DVec3, [f64; 6]); 4])> = (0..self.m.tets.len())
            .into_par_iter()
            .map(|t| {
                let x = self.m.corners(&self.m.tets[t]);
                let from = self.places[t].len() - 4;
                let one = |q: usize| {
                    let (g, _) = &self.places[t][from + q];
                    let at: DVec3 = weights(places()[q]).iter().zip(x).map(|(w, x)| x * *w).sum();
                    let s = self.strain(t, g, u).map_or([0.0; 6], |(way, e)| {
                        let s = self.metal.stress(&e, &past[t][from + q]).0;
                        let s = way * Matrix3::new(s[0], s[3], s[5], s[3], s[1], s[4], s[5], s[4], s[2]) * way.transpose() / way.determinant();
                        [s[(0, 0)], s[(1, 1)], s[(2, 2)], s[(0, 1)], s[(1, 2)], s[(2, 0)]]
                    });
                    ((at, s), (at, [past[t][from + q].sum, 0.0, 0.0, 0.0, 0.0, 0.0]))
                };
                let q = [one(0), one(1), one(2), one(3)];
                (q.map(|q| q.0), q.map(|q| q.1))
            })
            .collect();
        let (stress, plastic): (Vec<_>, Vec<_>) = best.into_iter().unzip();
        let mut stress = at_nodes(self.m, &stress);
        let plastic = if self.metal.yields.is_some() { at_nodes(self.m, &plastic).into_iter().map(|p| p[0].max(0.0)).collect() } else { vec![0.0; u.len()] };
        // nowhere is the stress above that at which it yields, but between the places it is known at it may seem so
        if let Some((first, rise)) = self.metal.yields {
            for (s, p) in stress.iter_mut().zip(&plastic) {
                let v = V6::from(*s);
                let over = mises(&v) / (first + rise * p);
                if over > 1.0 {
                    *s = (v - deviator(&v) * (1.0 - 1.0 / over)).into();
                }
            }
        }
        Stage { share, displacement: u.to_vec(), von_mises: stress.iter().map(|s| mises(&V6::from(*s))).collect(), stress, plastic, reaction, iterations }
    }
}

/// So far may the part be stretched or sheared anywhere: beyond it taking plastic strain off Green's is no longer
/// right, and a part that gives way gets there however little the load grows.
const STRETCH: f64 = 0.05;
/// So near do the forces have to balance, by the largest there are; so often is a step tried, and so small may it get.
const BALANCED: f64 = 1e-6;
const TRIES: usize = 15;
const SMALLEST: f64 = 1.0 / 200.0;

/// Puts the load on in steps, with some of the movements given (node, axis, mm at the whole load) and forces at nodes
/// (N) that keep their direction. A stage for each step that was reached.
pub fn solve_steps(m: &TetMesh, material: &Material, given: &[(u32, usize, f64)], force: &[DVec3], how: &Further) -> Result<Way, String> {
    if how.yielding.is_some_and(|h| !(h >= 0.0 && h.is_finite())) || (how.yielding.is_some() && !(material.yield_strength > 0.0)) {
        return Err("yielding needs a yield strength above 0 and a rise that is not negative".into());
    }
    if m.least_form() <= 0.0 {
        return Err("an element is turned inside out".into());
    }
    let n = m.nodes.len();
    let part = Part::new(m, material, how.large, how.yielding);
    let mut past = part.fresh();
    let mut held = vec![[false; 3]; n];
    given.iter().for_each(|g| held[g.0 as usize][g.1] = true);
    let norm = |f: &[DVec3], at: bool| f.iter().zip(&held).map(|(f, h)| (0..3).filter(|a| h[*a] == at).map(|a| f[a] * f[a]).sum::<f64>()).sum::<f64>().sqrt();
    let mut u = vec![DVec3::ZERO; n];
    let mut way = Way { stages: vec![], gave_up: None };
    let mut share = 0.0f64;
    let mut most = 0.0f64;
    let mut step = 1.0 / how.steps.max(1) as f64;
    for goal in &how.shares {
        while (goal - share).abs() > 1e-12 {
            let left = goal - share;
            // (no crumb of a step at the end)
            let next = if left.abs() <= 1.001 * step { *goal } else { share + step * left.signum() };
            let k = way.stages.len() + 1;
            doing(|| if *goal >= share { format!("step {k}: {:.0} % of the load", 100.0 * next) } else { format!("step {k}: taking the load off, {:.0} % left", 100.0 * next) });
            let there = part.newton(&u, &past, given, force, next, &norm, most)?;
            let too_far = there.as_ref().is_some_and(|t| part.stretch(&t.0) > STRETCH);
            go_on()?;
            match there.filter(|_| !too_far) {
                Some((moved, now, reaction, tries, largest)) => {
                    (u, past, share, most) = (moved, now, next, largest);
                    way.stages.push(part.stage(share, &u, &past, reaction, tries));
                    if tries <= 6 {
                        step = (1.5 * step).min(1.0);
                    }
                }
                None => {
                    step = (step / 2.0).min(left.abs() / 2.0);
                    if step < SMALLEST {
                        way.gave_up = Some(if too_far {
                            format!("beyond {:.1} % of the load the part stretches by more than {:.0} %: it gives way there, or it is a softer thing than this way of working it out is good for", 100.0 * share, 100.0 * STRETCH)
                        } else {
                            format!("no balance was found beyond {:.1} % of the load, however small the step: the part may give way there", 100.0 * share)
                        });
                        return Ok(way);
                    }
                }
            }
        }
    }
    Ok(way)
}

type Reached = (Vec<DVec3>, Vec<Vec<Past>>, Vec<DVec3>, usize, f64);

impl Part<'_> {
    #[allow(clippy::too_many_arguments)]
    fn newton(&self, from: &[DVec3], past: &[Vec<Past>], given: &[(u32, usize, f64)], force: &[DVec3], share: f64, norm: &(dyn Fn(&[DVec3], bool) -> f64 + Sync), most: f64) -> Result<Option<Reached>, String> {
        let mut u = from.to_vec();
        let Some((mut own, _)) = self.holds(&u, past) else { return Ok(None) };
        let on: Vec<DVec3> = force.iter().map(|f| *f * share).collect();
        let mut first = f64::INFINITY;
        for k in 1..=TRIES {
            if stopped() {
                return Err(STOPPED.into());
            }
            let left: Vec<DVec3> = on.iter().zip(&own).map(|(a, b)| *a - *b).collect();
            let still: Vec<(u32, usize, f64)> = given.iter().map(|(n, a, v)| (*n, *a, v * share - u[*n as usize][*a])).collect();
            let turn = |t: usize| self.element(t, &u, &past[t], true).map_or_else(SMatrix::identity, |e| e.1);
            let (more, _, settled) = balance(self.m, &still, &left, turn, 1e-4, 3000, false)?;
            if !settled || more.iter().any(|v| !v.is_finite()) {
                return Ok(None);
            }
            u.iter_mut().zip(more).for_each(|(u, m)| *u += m);
            let Some((f, now)) = self.holds(&u, past) else { return Ok(None) };
            own = f;
            // (on its way it may go too far for once, but not by much: then the part is giving way)
            if self.stretch(&u) > 4.0 * STRETCH {
                return Ok(Some((u, now, own, k, f64::INFINITY)));
            }
            let left: Vec<DVec3> = on.iter().zip(&own).map(|(a, b)| *a - *b).collect();
            let largest = most.max(norm(&on, false)).max(norm(&left, true));
            let off = norm(&left, false);
            if off <= BALANCED * largest {
                return Ok(Some((u, now, left.into_iter().map(|f| -f).collect(), k, largest)));
            }
            first = first.min(off);
            if !off.is_finite() || off > 1e4 * first {
                return Ok(None);
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tet::tests::{held, mapped, sides_where};
    use super::*;

    const PLAIN: Material = Material { youngs: 200_000.0, poisson: 0.0, yield_strength: 250.0, density: 7.85, conductivity: 0.0, expansion: 0.0 };

    fn clamp(m: &TetMesh) -> Vec<(u32, usize, f64)> {
        (0..3).flat_map(|a| held(m, a, |p| p.x < 1e-9)).collect()
    }

    /// The change of stress is what the stress does when the strain changes a little, yielding or not.
    #[test]
    fn stress_changes_as_it_says() {
        let m = Material::STEEL;
        let metal = Metal { d: elasticity(&m), shear: m.youngs / 2.6, yields: Some((250.0, 2000.0)) };
        let past = Past { strain: V6::new(1e-3, -4e-4, -6e-4, 5e-4, 0.0, -3e-4), sum: 1.5e-3 };
        for e in [V6::new(1e-4, 0.0, 2e-4, 0.0, 1e-4, 0.0), V6::new(4e-3, -1e-3, 5e-4, 2e-3, -1e-3, 3e-3)] {
            let (s, d, now) = metal.stress(&e, &past);
            if now.sum > past.sum {
                assert!((mises(&s) - 250.0 - 2000.0 * now.sum).abs() < 1e-8);
                // no plastic change of volume
                assert!((now.strain[0] + now.strain[1] + now.strain[2] - past.strain[0] - past.strain[1] - past.strain[2]).abs() < 1e-15);
            }
            for j in 0..6 {
                let mut to = [e, e];
                to[0][j] += 1e-8;
                to[1][j] -= 1e-8;
                let by = (metal.stress(&to[0], &past).0 - metal.stress(&to[1], &past).0) / 2e-8;
                assert!((by - d.column(j)).norm() < 1e-4 * d.norm(), "{j}: {by} {}", d.column(j));
            }
        }
    }

    /// A slender beam bent far by a force at its end that keeps its direction, against the elastica (its
    /// equation EI θ'' = -P cos θ integrated by itself, to five digits).
    #[test]
    fn a_beam_bends_as_the_elastica() {
        let (l, h) = (100.0, 1.0);
        let m = mapped([40, 1, 1], |p| DVec3::new(l * p.x, h * p.y, h * p.z));
        let ei = PLAIN.youngs * h.powi(4) / 12.0;
        let end = sides_where(&m, |p| p.x > l - 1e-9);
        let load = 10.0 * ei / (l * l);
        let f = push_on(&m, &end, |_, _| DVec3::Z * load / (h * h));
        let way = solve_steps(&m, &PLAIN, &clamp(&m), &f, &Further { shares: vec![0.1, 0.2, 0.5, 1.0], ..Default::default() }).unwrap();
        assert!(way.gave_up.is_none());
        let tip = (0..m.nodes.len()).filter(|n| m.nodes[*n].x > l - 1e-9).collect::<Vec<_>>();
        for (k, across, back) in [(0.1, 0.3017, 0.0564), (0.2, 0.4935, 0.1606), (0.5, 0.7138, 0.3876), (1.0, 0.8106, 0.5550)] {
            let s = way.stages.iter().find(|s| (s.share - k).abs() < 1e-9).unwrap();
            let u = tip.iter().map(|n| s.displacement[*n]).sum::<DVec3>() / tip.len() as f64 / l;
            println!("{:.0}: across {:.4} of {across}, back {:.4} of {back}, {} tries", 10.0 * k, u.z, -u.x, s.iterations);
            assert!((u.z / across - 1.0).abs() < 0.01 && (-u.x / back - 1.0).abs() < 0.02 && u.y.abs() < 1e-3);
        }
    }

    /// Turned by 90 degrees nothing is strained; stretched and then turned, the stress turns along.
    #[test]
    fn turning_makes_no_stress() {
        let m = mapped([3, 2, 2], |p| DVec3::new(30.0 * p.x + p.y * p.z, 10.0 * p.y, 10.0 * p.z + p.x * p.x));
        let turn = glam::DMat3::from_rotation_z(std::f64::consts::FRAC_PI_2);
        for (stretch, right) in [(1.0, 0.0), (1.001, 200_000.0 * 0.001_000_5 * 1.001)] {
            // all is given but one node, which has to find its place
            let to = |p: DVec3| turn * DVec3::new(p.x * stretch, p.y, p.z);
            let inner = (0..m.nodes.len()).find(|n| !m.sides.iter().flatten().any(|k| *k as usize == *n)).unwrap();
            let u: Vec<DVec3> = m.nodes.iter().map(|p| to(*p) - *p).collect();
            let places: Vec<Vec<Place>> = m.tets.iter().map(|t| { let p = m.corners(t); sums(&p).into_iter().chain(places().map(|l| (l, 0.0))).map(|(l, w)| { let (g, d) = real_slopes(&p, l); (g, d * w / 6.0) }).collect() }).collect();
            let past: Vec<Vec<Past>> = places.iter().map(|p| vec![Past::default(); p.len()]).collect();
            let part = Part { m: &m, metal: Metal { d: elasticity(&PLAIN), shear: 100_000.0, yields: None }, large: true, places };
            let (f, _) = part.holds(&u, &past).unwrap();
            assert!(f[inner].length() < 1e-7, "{}", f[inner]);
            let s = part.stage(1.0, &u, &past, f.clone(), 0);
            for v in &s.stress {
                assert!((v[1] - right).abs() < 1e-7 && [0, 2, 3, 4, 5].iter().all(|k| v[*k].abs() < 1e-7), "{v:?} {right}");
            }
            assert!(stretch > 1.0 || f.iter().all(|f| f.length() < 1e-7));
        }
    }

    /// With a load so small that nothing changes by it, all as in the linear study.
    #[test]
    fn a_tiny_load_gives_the_linear_answer() {
        let m = mapped([6, 2, 2], |p| DVec3::new(30.0 * p.x, 6.0 * p.y, 5.0 * p.z));
        let f = push_on(&m, &sides_where(&m, |p| p.x > 30.0 - 1e-9), |_, _| DVec3::new(1e-3, 2e-3, -3e-3));
        let a = solve_tets(&m, &Material::STEEL, &clamp(&m), &f, 1e-11, 5000).unwrap();
        let b = solve_steps(&m, &Material::STEEL, &clamp(&m), &f, &Further { yielding: Some(1000.0), steps: 1, ..Default::default() }).unwrap();
        let most = a.displacement.iter().map(|u| u.length()).fold(0.0, f64::max);
        let b = b.stages.last().unwrap();
        assert!(a.displacement.iter().zip(&b.displacement).all(|(a, b)| a.distance(*b) < 1e-5 * most));
        assert!(a.von_mises.iter().zip(&b.von_mises).all(|(x, y)| (x - y).abs() < 1e-4 * a.von_mises.iter().copied().fold(0.0, f64::max)));
        assert!(b.plastic.iter().all(|p| *p == 0.0));
    }

    /// A narrow beam bent by moments at its ends until half its height yields, then let go. By hand: the stress runs
    /// straight up to the yield stress at the height y and stays there, so M / M_y = 1.5 - 0.5 (y / (h/2))², and
    /// y / (h/2) is the yield curvature over the curvature; let go, it springs back as a linear beam.
    #[test]
    fn a_beam_yields_and_keeps_its_bend() {
        let (l, w, h) = (6.0, 0.25, 1.0);
        let m = mapped([24, 1, 8], |p| DVec3::new(l * p.x, w * p.y, h * (p.z - 0.5)));
        let metal = PLAIN;
        let given: Vec<_> = held(&m, 0, |p| p.x < 1e-9).into_iter().chain(held(&m, 1, |p| p.x < 1e-9 && p.y < 1e-9 && p.z.abs() < 1e-9)).chain(held(&m, 2, |p| p.x < 1e-9 && p.z.abs() < 1e-9)).chain(held(&m, 1, |p| p.x > l - 1e-9 && p.y < 1e-9 && p.z.abs() < 1e-9)).collect();
        // the end is pushed with the stress it has: straight up to a quarter of the height, then even
        let f = push_on(&m, &sides_where(&m, |p| p.x > l - 1e-9), |p, _| DVec3::X * 250.0 * (4.0 * p.z / h).clamp(-1.0, 1.0));
        let moment: f64 = f.iter().zip(&m.nodes).map(|(f, p)| f.x * p.z).sum::<f64>() / (250.0 * w * h * h / 6.0);
        assert!((moment - 1.375).abs() < 1e-3, "{moment}");
        let way = solve_steps(&m, &metal, &given, &f, &Further { large: false, yielding: Some(0.0), shares: vec![1.0, 0.0], steps: 10 }).unwrap();
        assert!(way.gave_up.is_none(), "{:?}", way.gave_up);
        // curvature between two sections away from the ends, by the yield curvature
        let bend = |s: &Stage| {
            let slope = |x: f64| { let v: Vec<(f64, f64)> = (0..m.nodes.len()).filter(|n| (m.nodes[*n].x - x).abs() < 1e-9).map(|n| (m.nodes[n].z, s.displacement[n].x)).collect(); v.iter().map(|v| v.0 * v.1).sum::<f64>() / v.iter().map(|v| v.0 * v.0).sum::<f64>() };
            (slope(4.0) - slope(2.0)) / 2.0 / (2.0 * 250.0 / (metal.youngs * h))
        };
        let on = way.stages.iter().find(|s| s.share == 1.0).unwrap();
        let off = way.stages.last().unwrap();
        println!("bent {:.4} of 2, let go {:.4} of 0.625", bend(on), bend(off));
        assert!((bend(on) - 2.0).abs() < 0.04 && (bend(off) - 0.625).abs() < 0.03 && off.share == 0.0);
        let at = |s: &Stage, z: f64| { let v: Vec<f64> = (0..m.nodes.len()).filter(|n| { let p = m.nodes[*n]; (p.x - 3.0).abs() < 0.6 && (p.z - z).abs() < 1e-9 }).map(|n| s.stress[n][0]).collect(); v.iter().sum::<f64>() / v.len() as f64 };
        println!("on: {:.1} of 250, {:.1} of 125; off: {:.1} of -93.75, {:.1} of 39.1, {:.1} of -7.8", at(on, 0.5), at(on, 0.125), at(off, 0.5), at(off, 0.125), at(off, 0.375));
        assert!((at(on, 0.5) - 250.0).abs() < 5.0 && (at(on, 0.125) - 125.0).abs() < 5.0);
        // (between them the leftover stress has a sharp peak of 78 at a quarter of the height, which the nodes round off:
        // within 3 % of the yield stress)
        assert!((at(off, 0.5) + 93.75).abs() < 5.0 && (at(off, 0.125) - 39.06).abs() < 5.0 && (at(off, 0.375) + 7.8).abs() < 7.5);
    }

    /// A study of a part, from its surface: a block pulled past its yield strength. By hand: 260 MPa, so a plastic
    /// strain of 10 / 1000 where nothing holds it from thinning, and that much of its length stays when it is let go.
    #[test]
    fn a_study_goes_on_to_yield() {
        let part = super::super::fill::tests::block(DVec3::ZERO, DVec3::new(20.0, 5.0, 5.0));
        let end = |x: f64| -> Patch { (0..part.triangle_count()).map(|t| part.tri(t)).filter(|t| t.iter().all(|p| (p.x - x).abs() < 1e-6)).collect() };
        let side = |a: usize| -> Patch { (0..part.triangle_count()).map(|t| part.tri(t)).filter(|t| t.iter().all(|p| p[a].abs() < 1e-6)).collect() };
        let mut s = Study::new(Material::STEEL, 3.0);
        s.sliding = vec![SlidingSupport::new(end(0.0), true, false, false), SlidingSupport::new(side(1), false, true, false), SlidingSupport::new(side(2), false, false, true)];
        s.loads = vec![Load::Force { patch: end(20.0), force: DVec3::X * 260.0 * 25.0 }];
        let how = Further { large: false, yielding: Some(1000.0), shares: vec![1.0, 0.0], steps: 5 };
        let (r, way) = solve_beyond(&part, &s, &how).unwrap();
        let a = Answer::of_way(r, way, true).unwrap();
        let p = a.path.as_ref().unwrap();
        println!("{:?} {}", p.rows(), a.highest());
        // it thins by half of what it lengthens plastically
        let far = |long: f64, thin: f64| ((20.0 * long).powi(2) + 2.0 * (5.0 * thin).powi(2)).sqrt();
        assert!((p.linear - far(0.0013, 0.3 * 0.0013)).abs() < 1e-6 && p.reached == 1.0 && !p.gave_way);
        assert!((p.plastic.unwrap() - 0.01).abs() < 1e-6 && (a.max_von_mises - 260.0).abs() < 1e-3);
        assert!((a.max_displacement - far(0.01 + 0.0013, 0.005 + 0.3 * 0.0013)).abs() < 1e-5, "{}", a.max_displacement);
        assert_eq!(a.plain().unwrap(), "It moves 0.23 mm under the load. When the load is off, 0.20 mm of that stays: it does not spring back all the way.");
        let (left, stress) = p.left.unwrap();
        assert!((left - far(0.01, 0.005)).abs() < 1e-5 && stress < 1e-3, "{left} {stress}");
        // more than it can bear: with no rise it gives way at 250 of 260
        let (r, way) = solve_beyond(&part, &s, &Further { yielding: Some(0.0), ..how.clone() }).unwrap();
        let a = Answer::of_way(r, way, true).unwrap();
        let p = a.path.as_ref().unwrap();
        println!("{:?} {:?}", p.rows(), a.notes);
        assert!(p.gave_way && (p.reached - 250.0 / 260.0).abs() < 0.006 && a.notes.iter().any(|n| n.contains("of the load")) && a.plain().unwrap().contains("With more than that it gives way"));
        s.temperature = Some(TemperatureField::Uniform(10.0));
        assert!(solve_beyond(&part, &s, &how).err().unwrap().contains("temperatures"));
    }

    /// A long tube pressed from inside until its wall yields from the bore outwards (Timoshenko, Strength of Materials
    /// II, article 70, as in Ansys' verification case VM-WB-MECH-068: 4 and 8 in, 30e6 psi, 0.3, 30,000 psi; it
    /// yields first at 12,990 psi and gives way at 24,011). Between, against rings in one dimension worked out by
    /// themselves, whose yielded radius is that of p = Y / √3 (2 ln (c/a) + 1 - c²/b²).
    #[test]
    fn a_tube_yields_from_its_bore() {
        let metal = Material { youngs: 30e6, poisson: 0.3, yield_strength: 30_000.0, ..PLAIN };
        let m = mapped([10, 6, 1], |p| { let (r, t) = (4.0 + 4.0 * p.x, std::f64::consts::FRAC_PI_2 * p.y); DVec3::new(r * t.cos(), r * t.sin(), 0.4 * p.z) });
        let given: Vec<_> = held(&m, 0, |p| p.x < 1e-9).into_iter().chain(held(&m, 1, |p| p.y < 1e-9)).chain(held(&m, 2, |_| true)).collect();
        let bore = sides_where(&m, |p| p.x.hypot(p.y) < 4.0 + 1e-3);
        let f = push_on(&m, &bore, |_, out| -out * 25_000.0);
        let way = solve_steps(&m, &metal, &given, &f, &Further { large: false, yielding: Some(0.0), shares: [12_900.0, 18_000.0, 21_000.0, 23_000.0, 25_000.0].map(|p| p / 25_000.0).to_vec(), steps: 10 }).unwrap();
        let at = |p: f64| way.stages.iter().find(|s| (s.share * 25_000.0 - p).abs() < 1e-6).unwrap();
        assert!(at(12_900.0).plastic.iter().all(|p| *p < 1e-5));
        for (p, moves, outside, to) in [(18_000.0, 0.005_146, 0.003_199, 4.93), (21_000.0, 0.007_294, 0.004_381, 5.79), (23_000.0, 0.010_163, 0.005_892, 6.73)] {
            let s = at(p);
            let mean = |r: f64| { let v: Vec<f64> = (0..m.nodes.len()).filter(|n| (m.nodes[*n].x.hypot(m.nodes[*n].y) - r).abs() < 1e-6).map(|n| s.displacement[n].length()).collect(); v.iter().sum::<f64>() / v.len() as f64 };
            // yielded: the stress is at the yield strength
            let far = (0..m.nodes.len()).filter(|n| s.von_mises[*n] > 29_900.0).map(|n| m.nodes[n].truncate().length()).fold(0.0, f64::max);
            println!("{p}: bore {:.6} of {moves}, outside {:.6} of {outside}, yielded to {far:.2} of {to}, highest {:.0}", mean(4.0), mean(8.0), s.von_mises.iter().copied().fold(0.0, f64::max));
            assert!(s.von_mises.iter().all(|v| *v < 30_000.1));
            assert!((mean(4.0) / moves - 1.0).abs() < 0.02 && (mean(8.0) / outside - 1.0).abs() < 0.02 && (far - to).abs() < 0.41);
        }
        let last = way.stages.last().unwrap().share * 25_000.0;
        println!("{:?}, last {last:.0} of 24011", way.gave_up);
        assert!(way.gave_up.is_some_and(|g| g.contains("gives way")) && (last / 24_011.0 - 1.0).abs() < 0.02);
    }
}
