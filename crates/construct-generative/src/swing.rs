//! The lowest natural frequencies of a design on the supports of a case, and how each cell's
//! density changes them.

use super::*;
use nalgebra::{DMatrix, SymmetricEigen};

/// How many modes are kept in view: when the lowest is raised the next ones become the lowest,
/// and modes in pairs have no slope of their own, only together.
const MODES: usize = 4;
/// Modes gathered into one figure count by this power.
const POWER: i32 = 6;

/// The shapes found last, to start from.
#[derive(Default)]
pub struct Swing {
    shapes: Vec<Vec<f64>>,
}

pub struct Swung {
    /// The lowest frequencies (Hz), to hold against a study's.
    #[cfg(test)]
    pub frequencies: Vec<f64>,
    /// (f/f0)² of the asked frequency f over the design's, gathered: 1 or less is good.
    pub value: f64,
    /// The same of the lowest alone.
    pub most: f64,
    pub slope: Vec<f64>,
}

impl Model {
    /// After [`Model::carry`] with the same densities. `cell_mass` is of a full cell (t, as N,
    /// mm and s go together).
    #[allow(clippy::too_many_arguments)]
    pub fn swing(&mut self, n: usize, from: &mut Swing, density: &[f64], scale_slope: &[f64], cell_mass: f64, asked: f64, tolerance: f64, stop: &AtomicBool) -> Result<Swung, String> {
        let len = self.shape.len();
        let mut mass = vec![0.0; len];
        for e in (0..density.len()).filter(|e| density[*e] > 0.0) {
            self.corner_rows(e).iter().for_each(|r| (0..3).for_each(|a| mass[r[a]] += density[e] * cell_mass / 8.0));
        }
        let solver = self.cases[n].solver;
        let free = self.solvers[solver].free().to_vec();
        let count = MODES + 2;
        if from.shapes.len() != count {
            // smooth shapes over the box, each another way
            from.shapes = (0..count)
                .map(|j| {
                    let mut v = vec![0.0; len];
                    for at in all_nodes(self.dims) {
                        let t = (at[0] as f64 * 0.37 + at[1] as f64 * 0.61 + at[2] as f64 * 0.83) * (j + 1) as f64 * 0.1;
                        for a in 0..3 {
                            v[self.shape.at(a, at)] = t.same_sin() + if a == j % 3 { 1.0 } else { 0.0 };
                        }
                    }
                    v
                })
                .collect();
        }
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let mut x = std::mem::take(&mut from.shapes);
        let (mut last, mut values) = (vec![0.0; MODES], vec![0.0; count]);
        for _ in 0..60 {
            let mut y = Vec::with_capacity(count);
            let mut ky = Vec::with_capacity(count);
            for (j, x) in x.iter().enumerate() {
                let f: Vec<f64> = x.iter().zip(&mass).zip(&free).map(|((x, m), f)| x * m * f).collect();
                // K⁻¹ M x is x over its value, once x is a mode
                let mut u: Vec<f64> = x.iter().map(|x| if values[j] > 0.0 { x / values[j] } else { 0.0 }).collect();
                let (_, there) = self.solvers[solver].solve(&f, &mut u, tolerance, 2000, stop);
                if stop.load(Relaxed) {
                    return Ok(Swung {
                        #[cfg(test)]
                        frequencies: vec![],
                        value: 0.0, most: 0.0, slope: vec![0.0; density.len()] });
                }
                if !there {
                    return Err("the solver did not converge; try a larger cell size".into());
                }
                let mut k = vec![0.0; len];
                self.solvers[solver].times(&u, &mut k);
                y.push(u);
                ky.push(k);
            }
            let kr = DMatrix::from_fn(count, count, |a, b| 0.5 * (dot(&y[a], &ky[b]) + dot(&y[b], &ky[a])));
            let mr = DMatrix::from_fn(count, count, |a, b| y[a].iter().zip(&y[b]).zip(&mass).map(|((a, b), m)| a * b * m).sum::<f64>());
            // alike in size, or the small ones drown
            let by: Vec<f64> = (0..count).map(|j| 1.0 / mr[(j, j)].max(1e-300).sqrt()).collect();
            let (kr, mr) = (DMatrix::from_fn(count, count, |a, b| kr[(a, b)] * by[a] * by[b]), DMatrix::from_fn(count, count, |a, b| mr[(a, b)] * by[a] * by[b]));
            let li = mr.cholesky().and_then(|c| c.l().try_inverse()).ok_or("the natural frequencies of the design cannot be told apart; try another cell size")?;
            let a = &li * kr * li.transpose();
            let eig = SymmetricEigen::new((&a + a.transpose()) * 0.5);
            let q = li.transpose() * &eig.eigenvectors;
            let mut order: Vec<usize> = (0..count).collect();
            order.sort_by(|a, b| eig.eigenvalues[*a].total_cmp(&eig.eigenvalues[*b]));
            x = order
                .iter()
                .map(|c| {
                    let mut v = vec![0.0; len];
                    y.iter().enumerate().for_each(|(j, y)| v.iter_mut().zip(y).for_each(|(v, y)| *v += q[(j, *c)] * by[j] * y));
                    v
                })
                .collect();
            values = order.iter().map(|c| eig.eigenvalues[*c]).collect();
            let settled = values.iter().zip(&last).take(MODES).all(|(a, b)| (a - b).abs() <= tolerance * a.abs());
            last.copy_from_slice(&values[..MODES]);
            if settled {
                break;
            }
        }
        if !(values[0] > 0.0) {
            return Err("the design is free to move: it has no natural frequency above 0".into());
        }
        // each mode has size 1 by the mass: its value goes with φ·(dK − λ dM)·φ
        let wanted = (2.0 * std::f64::consts::PI * asked).powi(2);
        let most = wanted / values[0];
        let value = most * values.iter().take(MODES).map(|v| (values[0] / v).powi(POWER)).sum::<f64>().same_powf(1.0 / f64::from(POWER));
        let mut slope = vec![0.0; density.len()];
        for (v, x) in values.iter().zip(&x).take(MODES) {
            let part = wanted / v;
            // d value / d λ of this one
            let by = -(part / value).powi(POWER - 1) * part / v;
            let e = self.solvers[solver].energies(x);
            slope.par_iter_mut().enumerate().filter(|(i, _)| self.cells[*i] != Cell::Off).for_each(|(i, s)| {
                let own = self.corner_rows(i).iter().map(|r| r.iter().map(|q| x[*q] * x[*q]).sum::<f64>()).sum::<f64>() * cell_mass / 8.0;
                *s += by * (scale_slope[i] * e[i] - v * own);
            });
        }
        from.shapes = x;
        Ok(Swung {
            #[cfg(test)]
            frequencies: values[..MODES].iter().map(|v| v.sqrt() / (2.0 * std::f64::consts::PI)).collect(), value, most, slope })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::*;

    const FULL: f64 = 7.85e-9;

    /// The frequencies of the full part are those of construct-fea.
    #[test]
    fn frequencies_are_those_of_a_study() {
        let p = arm(v(40.0, 6.0, 10.0), 2.0, &[v(0.0, 0.0, -100.0)]);
        let (mut m, _) = Model::new(&p, &Settings { member: 3.0, keep: 1.0, ..Default::default() }).unwrap();
        let ones = vec![1.0; m.cells.len()];
        let stop = AtomicBool::new(false);
        m.carry(&ones, &ones, 1e-9, &stop).unwrap();
        let s = m.swing(0, &mut Swing::default(), &ones, &ones, FULL * 8.0, 1000.0, 1e-10, &stop).unwrap();
        let r = construct_fea::modes(&p.part, &STEEL, 2.0, &p.cases[0].fixed, &[], 4).unwrap();
        println!("{:?} {:?}", s.frequencies, r.frequencies);
        for (a, b) in s.frequencies.iter().zip(&r.frequencies) {
            assert!((a / b - 1.0).abs() < 1e-6, "{:?} {:?}", s.frequencies, r.frequencies);
        }
        assert!((s.most - (1000.0 / r.frequencies[0]).powi(2)).abs() < 1e-5 * s.most);
    }

    /// Slopes against differences; in a square bar, whose lowest modes come in a pair.
    #[test]
    fn slopes_of_the_frequency_agree_with_differences() {
        let stop = AtomicBool::new(false);
        for size in [v(8.0, 4.0, 6.0), v(8.0, 4.0, 4.0)] {
            let (mut m, _) = Model::new(&arm(size, 1.0, &[v(0.0, 0.0, -10.0)]), &Settings { member: 1.5, keep: 1.0, ..Default::default() }).unwrap();
            let [nx, ny, nz] = m.dims;
            // alike when turned about its axis, so that the pair stays one
            let x: Vec<f64> = (0..m.cells.len())
                .map(|e| {
                    let (j, k) = (e / nx % ny, e / nx / ny);
                    let ring = (j.min(ny - 1 - j)) * 7 + k.min(nz - 1 - k) * 7;
                    if m.design[e] { 0.3 + 0.6 * (((e % nx) * 37 + ring * 11) % 101) as f64 / 101.0 } else { 1.0 }
                })
                .collect();
            let of = |m: &mut Model, x: &[f64]| {
                let (scale, slope): (Vec<f64>, Vec<f64>) = x.iter().map(|v| stiffness(*v)).unzip();
                m.carry(&scale, x, 1e-6, &stop).unwrap();
                m.swing(0, &mut Swing::default(), x, &slope, FULL, 5000.0, 1e-11, &stop).unwrap()
            };
            let s = of(&mut m, &x);
            println!("{:?}", s.frequencies);
            let largest = s.slope.iter().fold(0.0, |a: f64, b| a.max(b.abs()));
            let free: Vec<usize> = (0..x.len()).filter(|e| m.design[*e]).collect();
            for n in 0..3 {
                let e = free[(n * 7919 + 31) % free.len()];
                let mut at = |by: f64| { let mut x = x.clone(); x[e] += by; of(&mut m, &x).value };
                let by = (at(1e-4) - at(-1e-4)) / 2e-4;
                assert!((by - s.slope[e]).abs() < 1e-4 * s.slope[e].abs().max(0.01 * largest), "{size} {e}: {by} {}", s.slope[e]);
            }
        }
    }
}
