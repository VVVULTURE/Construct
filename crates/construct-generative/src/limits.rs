//! What a design has to stay within, and how each cell's density changes that.

use super::*;

/// How strongly the largest stresses count when all are gathered into one figure.
const POWER: i32 = 12;
/// How early a cell that fills up counts with its stress.
const EARLY: f64 = 0.1;

/// How much of its stress a cell of density `v` counts with, and the slope. An empty cell has to
/// count with none, or it could never be left empty where the strain is large; one that is half
/// full counts nearly fully, or half-full cells would be a way round the limit.
fn counts(v: f64) -> (f64, f64) {
    let d = v + EARLY * (1.0 - v);
    (v / d, EARLY / (d * d))
}

/// How full a ball of the largest thickness may be: with a twentieth empty a plate is four fifths of
/// it thick, and nothing reaches all of it.
const FULL: f64 = 0.95;

pub struct Limit {
    /// The gathered figure; never less than `most`.
    pub value: f64,
    /// The largest single one.
    pub most: f64,
    /// Slopes of the figure by each cell's density.
    pub slope: Vec<f64>,
}

impl Model {
    /// The von Mises stresses of case `n`, as parts of `allowed`, after [`Model::carry`] with
    /// the same densities.
    pub fn stresses(&mut self, n: usize, density: &[f64], scale_slope: &[f64], allowed: f64, tolerance: f64, stop: &AtomicBool) -> Result<Limit, String> {
        // of each cell: its share of the allowed stress when full, and that by each stress
        let c = &self.cases[n];
        let cells: Vec<(f64, [f64; 6])> = (0..density.len())
            .into_par_iter()
            .map(|e| {
                if density[e] <= 0.0 {
                    return (0.0, [0.0; 6]);
                }
                let rows = self.corner_rows(e);
                let s: [f64; 6] = std::array::from_fn(|r| (0..24).map(|q| self.stress[r][q] * c.moved[rows[q / 3][q % 3]]).sum());
                let vm = (0.5 * ((s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2)) + 3.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5])).sqrt();
                if vm <= 0.0 {
                    return (0.0, [0.0; 6]);
                }
                let sum = s[0] + s[1] + s[2];
                (vm / allowed, std::array::from_fn(|r| if r < 3 { (1.5 * s[r] - 0.5 * sum) / vm / allowed } else { 3.0 * s[r] / vm / allowed }))
            })
            .collect();
        let part = |e: usize| counts(density[e]).0 * cells[e].0;
        let most = (0..cells.len()).map(part).fold(0.0, f64::max);
        if most == 0.0 {
            return Ok(Limit { value: 0.0, most, slope: vec![0.0; density.len()] });
        }
        let value = most * (0..cells.len()).map(|e| (part(e) / most).powi(POWER)).sum::<f64>().same_powf(1.0 / f64::from(POWER));
        let share = |e: usize| (part(e) / value).powi(POWER - 1);
        // the forces that would move the part as the figure asks
        let mut pull = vec![0.0; self.shape.len()];
        for (e, (_, by)) in cells.iter().enumerate().filter(|(_, c)| c.0 > 0.0) {
            let w = share(e) * counts(density[e]).0;
            for (q, row) in self.corner_rows(e).iter().enumerate() {
                (0..3).for_each(|a| pull[row[a]] += w * (0..6).map(|r| by[r] * self.stress[r][3 * q + a]).sum::<f64>());
            }
        }
        let mut from = std::mem::take(&mut self.cases[n].back);
        let slope = self.answer(n, &pull, &mut from, density, scale_slope, tolerance, stop);
        self.cases[n].back = from;
        let mut slope = slope?;
        slope.iter_mut().enumerate().for_each(|(e, s)| *s += share(e) * counts(density[e]).1 * cells[e].0);
        Ok(Limit { value, most, slope })
    }

    /// How hard case `n` pulls the part apart across its layers, which lie across `axis`: the stress along that where it
    /// pulls, as parts of `allowed`, gathered like the others. After [`Model::carry`] with the same densities.
    pub fn across(&mut self, n: usize, axis: usize, density: &[f64], scale_slope: &[f64], allowed: f64, tolerance: f64, stop: &AtomicBool) -> Result<Limit, String> {
        let c = &self.cases[n];
        let row = self.stress[axis];
        let cells: Vec<f64> = (0..density.len())
            .into_par_iter()
            .map(|e| {
                if density[e] <= 0.0 {
                    return 0.0;
                }
                let rows = self.corner_rows(e);
                // what is warm and cannot grow is pressed
                let s = (0..24).map(|q| row[q] * c.moved[rows[q / 3][q % 3]]).sum::<f64>() - c.warm.as_ref().map_or(0.0, |w| w[e] * self.press);
                s.max(0.0) / allowed
            })
            .collect();
        let part = |e: usize| counts(density[e]).0 * cells[e];
        let most = (0..cells.len()).map(part).fold(0.0, f64::max);
        if most == 0.0 {
            return Ok(Limit { value: 0.0, most, slope: vec![0.0; density.len()] });
        }
        let value = most * (0..cells.len()).map(|e| (part(e) / most).powi(POWER)).sum::<f64>().same_powf(1.0 / f64::from(POWER));
        let share = |e: usize| (part(e) / value).powi(POWER - 1);
        let mut pull = vec![0.0; self.shape.len()];
        for e in (0..cells.len()).filter(|e| cells[*e] > 0.0) {
            let w = share(e) * counts(density[e]).0 / allowed;
            for (q, r) in self.corner_rows(e).iter().enumerate() {
                (0..3).for_each(|a| pull[r[a]] += w * row[3 * q + a]);
            }
        }
        let mut slope = self.answer(n, &pull, &mut vec![], density, scale_slope, tolerance, stop)?;
        slope.iter_mut().enumerate().for_each(|(e, s)| *s += share(e) * counts(density[e]).1 * cells[e]);
        Ok(Limit { value, most, slope })
    }

    /// How far the `nodes` move in case `n`, as parts of `allowed` (mm), gathered like the
    /// stresses.
    pub fn movements(&mut self, n: usize, nodes: &[[usize; 3]], density: &[f64], scale_slope: &[f64], allowed: f64, tolerance: f64, stop: &AtomicBool) -> Result<Limit, String> {
        let moved: Vec<DVec3> = nodes.iter().map(|at| DVec3::from_array([0, 1, 2].map(|a| self.cases[n].moved[self.shape.at(a, *at)])) / allowed).collect();
        let most = moved.iter().map(|u| u.length()).fold(0.0, f64::max);
        if most == 0.0 {
            return Ok(Limit { value: 0.0, most, slope: vec![0.0; density.len()] });
        }
        let value = most * moved.iter().map(|u| (u.length() / most).powi(POWER)).sum::<f64>().same_powf(1.0 / f64::from(POWER));
        let mut pull = vec![0.0; self.shape.len()];
        for (at, u) in nodes.iter().zip(&moved).filter(|(_, u)| **u != DVec3::ZERO) {
            let by = *u / u.length() * (u.length() / value).powi(POWER - 1) / allowed;
            (0..3).for_each(|a| pull[self.shape.at(a, *at)] = by[a]);
        }
        let slope = self.answer(n, &pull, &mut vec![], density, scale_slope, tolerance, stop)?;
        Ok(Limit { value, most, slope })
    }

    /// How full the fullest ball of `room` is, as a part of what it may be. What has to stay counts
    /// as empty: a member may be thicker by the skin it stands on.
    pub fn thickness(&self, room: &Filter, density: &[f64]) -> Limit {
        let own: Vec<f64> = density.iter().zip(&self.design).map(|(v, d)| if *d { *v } else { 0.0 }).collect();
        let full: Vec<f64> = room.apply(&own, &self.design).iter().map(|v| v / FULL).collect();
        let most = full.iter().copied().fold(0.0, f64::max);
        if most <= 0.0 {
            return Limit { value: 0.0, most: 0.0, slope: vec![0.0; density.len()] };
        }
        let value = most * full.iter().map(|v| (v / most).max(0.0).powi(POWER)).sum::<f64>().same_powf(1.0 / f64::from(POWER));
        let by: Vec<f64> = full.iter().map(|v| (v / value).max(0.0).powi(POWER - 1) / FULL).collect();
        Limit { value, most, slope: room.back(&by, &self.design) }
    }

    /// How `pull · u` of case `n` changes with each cell's density, through the stiffness and the
    /// part's weight.
    fn answer(&mut self, n: usize, pull: &[f64], back: &mut Vec<f64>, density: &[f64], scale_slope: &[f64], tolerance: f64, stop: &AtomicBool) -> Result<Vec<f64>, String> {
        let c = &self.cases[n];
        // `back` is where to start from, if it is anything
        back.resize(pull.len(), 0.0);
        let (_, there) = self.solvers[c.solver].solve(pull, back, tolerance, 2000, stop);
        if !there && !stop.load(Relaxed) {
            return Err("the solver did not converge; try a larger cell size".into());
        }
        // back · k u of each cell, from the energies of both together; made alike in size first
        let size = |v: &[f64]| v.iter().fold(0.0, |a: f64, b| a.max(b.abs()));
        let (a, b) = (size(&c.moved), size(back));
        if a == 0.0 || b == 0.0 {
            return Ok(vec![0.0; density.len()]);
        }
        let mix = |sign: f64| -> Vec<f64> { c.moved.iter().zip(&*back).map(|(u, v)| u / a + sign * v / b).collect() };
        let (plus, minus) = (self.solvers[c.solver].energies(&mix(1.0)), self.solvers[c.solver].energies(&mix(-1.0)));
        Ok((0..density.len())
            .map(|e| {
                let weight = if c.own == DVec3::ZERO || self.cells[e] == Cell::Off { 0.0 } else { self.corner_rows(e).iter().map(|r| (0..3).map(|a| back[r[a]] * c.own[a]).sum::<f64>()).sum() };
                // the heat's load hangs on the density like the stiffness
                let heat = match c.warm.as_ref().filter(|_| !self.cold).map(|w| w[e]) {
                    Some(t) if t != 0.0 => scale_slope[e] * t * self.corner_rows(e).iter().enumerate().map(|(q, r)| (0..3).map(|a| back[r[a]] * self.grow[3 * q + a]).sum::<f64>()).sum::<f64>(),
                    _ => 0.0,
                };
                weight + heat - scale_slope[e] * a * b * (plus[e] - minus[e]) / 4.0
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::*;

    /// The plain study's stresses, cell for cell, in a full part.
    #[test]
    fn stresses_are_those_of_a_study() {
        let p = arm(v(20.0, 6.0, 8.0), 1.0, &[v(300.0, 50.0, -200.0)]);
        let (mut m, _) = Model::new(&p, &Settings { member: 2.0, ..Default::default() }).unwrap();
        let ones = vec![1.0; m.cells.len()];
        let stop = AtomicBool::new(false);
        m.carry(&ones, &ones, 1e-11, &stop).unwrap();
        let l = m.stresses(0, &ones, &ones, 125.0, 1e-9, &stop).unwrap();
        let mut study = construct_fea::Study::new(STEEL, 1.0);
        (study.fixed, study.loads, study.tolerance) = (p.cases[0].fixed.clone(), p.cases[0].loads.clone(), 1e-11);
        let r = construct_fea::solve(&p.part, &study).unwrap();
        assert!((l.most * 125.0 / r.max_von_mises - 1.0).abs() < 1e-7, "{} {}", l.most * 125.0, r.max_von_mises);
        let sum: f64 = r.von_mises.iter().map(|s| (s / 125.0).powi(POWER)).sum();
        assert!((l.value / sum.powf(1.0 / f64::from(POWER)) - 1.0).abs() < 1e-7, "{} {sum}", l.value);
    }

    /// The gathered stress, and the gathered movement of a row of nodes, against central differences, with and without the part's weight.
    #[test]
    fn slopes_of_the_stress_agree_with_differences() {
        let size = v(12.0, 6.0, 8.0);
        let mut heavy = arm(size, 1.0, &[v(20.0, 5.0, -60.0)]);
        heavy.cases[0].loads.push(Load::Gravity { acceleration: v(1e6, 0.0, -9.81e6) });
        let stop = AtomicBool::new(false);
        // warmer at one end, held at the other, and pressed as well
        let mut warm = heavy.clone();
        let nodes: Vec<[usize; 3]> = all_nodes([12, 6, 8]).collect();
        let temperature = nodes.iter().map(|n| 30.0 + 8.0 * n[0] as f64 - 3.0 * n[2] as f64).collect();
        warm.cases[0].heat = Some(Heat { rise: TemperatureField::Nodes { nodes, temperature, reference: 20.0 }, yield_strength: None });
        for p in [arm(size, 1.0, &[v(20.0, 5.0, -60.0)]), heavy, warm] {
            let (mut m, _) = Model::new(&p, &Settings { member: 1.5, keep: 0.6, ..Default::default() }).unwrap();
            let x: Vec<f64> = (0..m.cells.len()).map(|e| if m.design[e] { 0.05 + 0.9 * ((e * 37 % 101) as f64 / 101.0) } else { 1.0 }).collect();
            let far: Vec<[usize; 3]> = (0..7).map(|j| [12, j, 3]).collect();
            for what in 0..5 {
            let of = |m: &mut Model, x: &[f64]| {
                let (scale, slope): (Vec<f64>, Vec<f64>) = x.iter().map(|v| stiffness(*v)).unzip();
                m.carry(&scale, x, 1e-12, &stop).unwrap();
                match what { 0 => m.stresses(0, x, &slope, 125.0, 1e-12, &stop), 1 => m.movements(0, &far, x, &slope, 0.01, 1e-12, &stop), a => m.across(0, a - 2, x, &slope, 40.0, 1e-12, &stop) }.unwrap()
            };
            let l = of(&mut m, &x);
            assert!(l.value >= l.most);
            let largest = l.slope.iter().fold(0.0, |a: f64, b| a.max(b.abs()));
            let free: Vec<usize> = (0..x.len()).filter(|e| m.design[*e]).collect();
            for n in 0..10 {
                let e = free[(n * 7919 + 31) % free.len()];
                let mut at = |by: f64| {
                    let mut x = x.clone();
                    x[e] += by;
                    of(&mut m, &x).value
                };
                // (heat strains more than the limit sees, so what the solver leaves over is larger beside it)
                let w = if p.cases[0].heat.is_some() { 3e-4 } else { 1e-5 };
                let by = (at(w) - at(-w)) / (2.0 * w);
                assert!((by - l.slope[e]).abs() < 1e-4 * l.slope[e].abs().max(0.01 * largest), "cell {e}: {by} by differences, {}", l.slope[e]);
            }
            }
        }
    }

    #[test]
    fn slopes_of_the_thickness_agree_with_differences() {
        let (m, _) = Model::new(&arm(v(12.0, 8.0, 8.0), 1.0, &[v(0.0, 0.0, -60.0)]), &Settings { member: 1.5, keep: 0.6, ..Default::default() }).unwrap();
        let room = Filter::ball(m.dims, 2.0);
        let x: Vec<f64> = (0..m.cells.len()).map(|e| 0.3 + 0.6 * ((e * 37 % 101) as f64 / 101.0)).collect();
        let l = m.thickness(&room, &x);
        for e in (0..x.len()).filter(|e| m.design[*e]).step_by(61) {
            let at = |by: f64| { let mut x = x.clone(); x[e] += by; m.thickness(&room, &x).value };
            let by = (at(1e-5) - at(-1e-5)) / 2e-5;
            assert!((by - l.slope[e]).abs() < 1e-7, "{e}: {by} {}", l.slope[e]);
        }
        // a full part is over it by what it may not be filled
        let full = m.thickness(&room, &vec![1.0; x.len()]);
        assert!((full.most - 1.0 / FULL).abs() < 1e-12, "{}", full.most);
    }
}
