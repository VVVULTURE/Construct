//! The shapes a part swings in by itself, and how often a second, on elements that follow its surface.

use super::tet::{Ground, assemble, sums, weights};
use super::*;
use nalgebra::{DMatrix, SymmetricEigen};
use rayon::prelude::*;

/// What a part swings in.
#[derive(Debug, Clone)]
pub struct Swings {
    /// Times a second (Hz), the slowest first.
    pub often: Vec<f64>,
    /// How each node moves in it, the furthest by 1.
    pub shapes: Vec<Vec<DVec3>>,
    /// How heavy the part is in each (t): the sum of its mass by the square of how far that moves.
    pub mass: Vec<f64>,
    pub rounds: usize,
    pub converged: bool,
}

/// An element's mass spread over its nodes as its movement is, in t.
pub(crate) fn inertia(p: &[DVec3; 10], density: f64) -> SMatrix<f64, 30, 30> {
    let mut out = SMatrix::<f64, 30, 30>::zeros();
    for (l, w) in sums(p) {
        let part = tet::real_slopes(p, l).1 * w / 6.0 * density * 1e-9;
        let n = weights(l);
        for i in 0..10 {
            for j in 0..10 {
                (0..3).for_each(|a| out[(3 * i + a, 3 * j + a)] += part * n[i] * n[j]);
            }
        }
    }
    out
}

fn dot(a: &[DVec3], b: &[DVec3]) -> f64 {
    a.par_chunks(4096).zip(b.par_chunks(4096)).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.dot(*b)).sum::<f64>()).collect::<Vec<_>>().iter().sum()
}

/// Sums of the vectors with the weights in each column.
fn mixed(v: &[&Vec<DVec3>], by: &DMatrix<f64>) -> Vec<Vec<DVec3>> {
    (0..by.ncols())
        .map(|c| (0..v[0].len()).into_par_iter().map(|i| v.iter().enumerate().map(|(k, v)| v[i] * by[(k, c)]).sum()).collect())
        .collect()
}

/// The `count` slowest swings with some directions held (node, axis), or of a part that hangs free: then the six ways
/// it can move without bending are left out.
///
/// Knyazev's locally optimal block method (LOBPCG, 2001): in each round the best shapes there are in the last ones,
/// where they are off, and the way they came from.
pub(crate) fn swings(m: &TetMesh, material: &Material, held: &[(u32, usize)], count: usize) -> Result<Swings, String> {
    if count == 0 {
        return Err("ask for at least one shape".into());
    }
    if !(material.density > 0.0) {
        return Err("the material needs a density".into());
    }
    if m.least_form() <= 0.0 {
        return Err("an element is turned inside out".into());
    }
    let n = m.nodes.len();
    let mut fast = vec![[false; 3]; n];
    held.iter().for_each(|(n, a)| fast[*n as usize][*a] = true);
    let points: Vec<(DVec3, usize)> = held.iter().map(|(n, a)| (m.nodes[*n as usize], *a)).collect();
    // (how many ways it can still move as it is; a held part none)
    let loose = 6 - rigid(&points);
    let d = elasticity(material);
    let (lo, hi) = m.nodes.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |a, p| (a.0.min(*p), a.1.max(*p)));
    // a loose part has nothing that pushes back: a little of its mass does, and is taken off the result again
    let sound = (material.youngs / (material.density * 1e-9)).sqrt();
    let push = if loose == 0 { 0.0 } else { (0.3 * sound / (hi - lo).length()).powi(2) };
    let element = |t: usize| {
        let p = m.corners(&m.tets[t]);
        let k = tet::stiffness(&p, &d);
        if push > 0.0 { k + inertia(&p, material.density) * push } else { k }
    };
    doing(|| "setting up".into());
    let mass = assemble(m, |t| inertia(&m.corners(&m.tets[t]), material.density))?;
    let ground = Ground::new(m, fast.clone(), element)?;
    let free = |v: Vec<DVec3>| -> Vec<DVec3> { v.into_iter().zip(&fast).map(|(v, h)| DVec3::from_array([0, 1, 2].map(|a| if h[a] { 0.0 } else { v[a] }))).collect() };
    let stiff = |x: &[DVec3]| free(ground.times(x));
    let heavy = |x: &[DVec3]| free(mass.times(x));
    let many = count + loose;
    let block = (many + 4).max(many * 5 / 4);
    let degrees = 3 * n - held.len();
    if 4 * block > degrees {
        return Err("so many shapes need smaller elements".into());
    }
    // to begin with, the simplest movements there are: powers of the place along each axis
    let mid = (lo + hi) / 2.0;
    let half = ((hi - lo) / 2.0).max(DVec3::splat(1e-9));
    let mut powers: Vec<[i32; 3]> = (0..6).flat_map(|a| (0..6).flat_map(move |b| (0..6).map(move |c| [a, b, c]))).collect();
    powers.sort_by_key(|p| (p.iter().sum::<i32>(), *p));
    let mut x: Vec<Vec<DVec3>> = (0..block)
        .map(|j| {
            let p = powers[j / 3];
            let axis = [DVec3::X, DVec3::Y, DVec3::Z][j % 3];
            free(m.nodes.iter().map(|q| { let r = (*q - mid) / half; axis * (0..3).map(|k| (r[k] + 0.1 * (k + 1) as f64).powi(p[k])).product::<f64>() }).collect())
        })
        .collect();
    let mut kx: Vec<Vec<DVec3>> = x.iter().map(|x| stiff(x)).collect();
    let mut mx: Vec<Vec<DVec3>> = x.iter().map(|x| heavy(x)).collect();
    let (mut w, mut kw, mut mw): (Vec<Vec<DVec3>>, Vec<Vec<DVec3>>, Vec<Vec<DVec3>>) = Default::default();
    let (mut p, mut kp, mut mp) = (w.clone(), w.clone(), w.clone());
    let mut squares = vec![0.0; block];
    let (mut rounds, mut converged) = (0, false);
    // for how many rounds each has kept its measure
    let (mut last, mut still) = (vec![0.0f64; block], vec![0; block]);
    while rounds < 200 {
        go_on()?;
        // the best there are in all of these together
        let all: Vec<&Vec<DVec3>> = x.iter().chain(&w).chain(&p).collect();
        let kall: Vec<&Vec<DVec3>> = kx.iter().chain(&kw).chain(&kp).collect();
        let mall: Vec<&Vec<DVec3>> = mx.iter().chain(&mw).chain(&mp).collect();
        let s = all.len();
        let gram = |b: &[&Vec<DVec3>]| { let mut g = DMatrix::zeros(s, s); for i in 0..s { for j in i..s { let v = dot(all[i], b[j]); g[(i, j)] = v; g[(j, i)] = v; } } g };
        let (kg, mg) = (gram(&kall), gram(&mall));
        // each to the same measure, and what the others say already left out
        let size: Vec<f64> = (0..s).map(|i| 1.0 / mg[(i, i)].max(1e-300).sqrt()).collect();
        let scaled = |g: &DMatrix<f64>| DMatrix::from_fn(s, s, |i, j| g[(i, j)] * size[i] * size[j]);
        let e = SymmetricEigen::new(scaled(&mg));
        let keep: Vec<usize> = (0..s).filter(|i| e.eigenvalues[*i] > 1e-10).collect();
        if keep.len() < block {
            return Err("the shapes became too much alike; take another element size".into());
        }
        let basis = DMatrix::from_fn(s, keep.len(), |i, j| e.eigenvectors[(i, keep[j])] / e.eigenvalues[keep[j]].sqrt());
        let small = basis.transpose() * scaled(&kg) * &basis;
        let e = SymmetricEigen::new((&small + small.transpose()) * 0.5);
        let mut order: Vec<usize> = (0..keep.len()).collect();
        order.sort_by(|a, b| e.eigenvalues[*a].total_cmp(&e.eigenvalues[*b]));
        let best = DMatrix::from_fn(keep.len(), block, |i, j| e.eigenvectors[(i, order[j])]);
        (0..block).for_each(|j| squares[j] = e.eigenvalues[order[j]]);
        let mut by = &basis * best;
        for i in 0..s {
            (0..block).for_each(|j| by[(i, j)] *= size[i]);
        }
        // the way they came: the same without the part of the last shapes
        let mut came = by.clone();
        (0..block).for_each(|i| (0..block).for_each(|j| came[(i, j)] = 0.0));
        let next = [mixed(&all, &by), mixed(&kall, &by), mixed(&mall, &by)];
        let from = if s > block { [mixed(&all, &came), mixed(&kall, &came), mixed(&mall, &came)] } else { Default::default() };
        [x, kx, mx] = next;
        [p, kp, mp] = from;
        // where they are off
        let off: Vec<Vec<DVec3>> = (0..block).map(|j| kx[j].par_iter().zip(&mx[j]).map(|(k, m)| *k - *m * squares[j]).collect()).collect();
        rounds += 1;
        // (by its measure, as how far a slow swing of small elements is off never gets below what rounding leaves)
        for j in 0..block {
            still[j] = if (squares[j] - last[j]).abs() <= 1e-7 * (squares[j].abs() + push) { still[j] + 1 } else { 0 };
            last[j] = squares[j];
        }
        doing(|| format!("round {rounds}, {} of {many} shapes found", still[..many].iter().filter(|s| **s > 2).count()));
        converged = still[..many].iter().all(|s| *s > 2);
        if converged {
            break;
        }
        // guided towards nothing by the quick solver; only those that still need it
        w = (0..block).filter(|j| still[*j] < 4).map(|j| free(ground.ease(&off[j]))).collect();
        kw = w.iter().map(|w| stiff(w)).collect();
        mw = w.iter().map(|w| heavy(w)).collect();
    }
    let mut often = vec![];
    let mut shapes = vec![];
    let mut mass = vec![];
    for (j, s) in x.into_iter().enumerate().take(many).skip(loose) {
        let most = s.iter().map(|u| u.length()).fold(0.0, f64::max).max(1e-300);
        often.push((squares[j] - push).max(0.0).sqrt() / std::f64::consts::TAU);
        shapes.push(s.into_iter().map(|u| u / most).collect());
        // (each comes with a mass of 1 for its own measure)
        mass.push(1.0 / (most * most));
    }
    Ok(Swings { often, shapes, mass, rounds, converged })
}

/// How a held part goes under a load that comes at once or changes, put together from the shapes it swings in: each
/// follows the load by itself, exactly, however long it lasts. What the load does beyond these shapes is taken to
/// follow it at once, as at rest (`rest`). With how much of the load's work at rest the shapes take up.
pub(crate) fn by_shapes(m: &TetMesh, material: &Material, held: &[(u32, usize)], force: &[DVec3], rest: &[DVec3], what: &Event, count: usize) -> Result<(Course, f64), String> {
    let s = swings(m, material, held, count)?;
    if !s.converged {
        return Err("the shapes it swings in did not settle".into());
    }
    let part = super::large::Part::new(m, material, false, None);
    let rate: Vec<f64> = s.often.iter().map(|f| f * std::f64::consts::TAU).collect();
    // how strongly the load drives each, and how far it holds it at rest
    let drive: Vec<f64> = s.shapes.iter().zip(&s.mass).map(|(u, m)| dot(u, force) / m).collect();
    let work = dot(rest, force);
    let taken = drive.iter().zip(&rate).zip(&s.mass).map(|((d, w), m)| d * d * m / (w * w)).sum::<f64>() / work;
    let keep = what.keep.max(1);
    let times: Vec<f64> = (0..=keep).map(|k| what.lasts * k as f64 / keep as f64).collect();
    // the load bends at its own times, so they are stops on the way
    let mut stops: Vec<f64> = times.iter().copied().chain(what.load.iter().map(|l| l.0).filter(|t| *t > 0.0 && *t < what.lasts)).collect();
    stops.sort_by(f64::total_cmp);
    stops.dedup();
    let share = |t: f64| super::dynamic::share(&what.load, t);
    let mut now: Vec<(f64, f64)> = vec![(0.0, 0.0); rate.len()];
    let mut moments = vec![];
    let mut last = 0.0;
    for t in &stops {
        go_on()?;
        let (from, to) = (share(last), share(*t));
        let long = t - last;
        if long > 0.0 {
            let slope = (to - from) / long;
            for (((q, v), w), d) in now.iter_mut().zip(&rate).zip(&drive) {
                // q'' + w² q = d (from + slope t): a swing about a place that moves along with the load
                let (at, goes) = (d * from / (w * w), d * slope / (w * w));
                let (a, b) = (*q - at, (*v - goes) / w);
                let (sin, cos) = (w * long).sin_cos();
                (*q, *v) = (at + goes * long + a * cos + b * sin, goes + w * (b * cos - a * sin));
            }
        }
        last = *t;
        if !times.contains(t) {
            continue;
        }
        doing(|| format!("moment {} of {}", moments.len() + 1, times.len()));
        // the rest of the load at rest
        let beyond: Vec<f64> = now.iter().zip(&rate).zip(&drive).map(|((q, w), d)| q.0 - d * to / (w * w)).collect();
        let u: Vec<DVec3> = (0..m.nodes.len()).into_par_iter().map(|i| rest[i] * to + s.shapes.iter().zip(&beyond).map(|(s, b)| s[i] * *b).sum::<DVec3>()).collect();
        let v: Vec<DVec3> = (0..m.nodes.len()).into_par_iter().map(|i| s.shapes.iter().zip(&now).map(|(s, q)| s[i] * q.1).sum::<DVec3>()).collect();
        let kinetic: f64 = now.iter().zip(&s.mass).map(|(q, m)| 0.5 * m * q.1 * q.1).sum();
        let strained: f64 = now.iter().zip(&rate).zip(&s.mass).map(|((q, w), m)| 0.5 * m * (q.0 * w).powi(2)).sum::<f64>() + 0.5 * to * to * work * (1.0 - taken);
        let (stress, von_mises) = part.stresses(&u);
        moments.push(Moment { time: *t, displacement: u, velocity: v, stress, von_mises, energy: [kinetic, strained, kinetic + strained, 0.0], floor: 0.0 });
    }
    Ok((Course { moments, step: 0.0, longest: 0.0, steps: 0, energy_off: 0.0, notes: vec![] }, taken))
}

/// In how many of the six ways a stiff body can move the held directions stop it.
fn rigid(points: &[(DVec3, usize)]) -> usize {
    let mid = points.iter().map(|p| p.0).sum::<DVec3>() / points.len().max(1) as f64;
    let size = points.iter().map(|p| p.0.distance(mid)).fold(1e-9, f64::max);
    let mut g = SMatrix::<f64, 6, 6>::zeros();
    for (p, a) in points {
        let r = (*p - mid) / size;
        let e = [DVec3::X, DVec3::Y, DVec3::Z][*a];
        let turn = r.cross(e);
        let row = SVector::<f64, 6>::from([e.x, e.y, e.z, turn.x, turn.y, turn.z]);
        g += row * row.transpose();
    }
    let e = g.symmetric_eigenvalues();
    e.iter().filter(|v| **v > 1e-9 * e.max().max(1e-300)).count()
}

#[cfg(test)]
mod tests {
    use super::super::tet::tests::{held, mapped};
    use super::*;

    const STEEL: Material = Material { youngs: 200_000.0, poisson: 0.3, yield_strength: 250.0, density: 7.85, conductivity: 0.0, expansion: 0.0 };

    fn clamp(m: &TetMesh, on: impl Fn(DVec3) -> bool + Copy) -> Vec<(u32, usize)> {
        (0..3).flat_map(|a| held(m, a, on)).map(|h| (h.0, h.1)).collect()
    }

    /// A slender bar held at one end: β² / 2π √(E I / ρ A L⁴) with β = 1.8751, 4.6941, 7.8548, the roots of
    /// cos β cosh β = -1; and one that hangs free, with 4.7300 and 7.8532 of cos β cosh β = 1. The section is 3 by 2,
    /// so each comes twice, for either way.
    #[test]
    fn a_bar_swings_as_a_beam() {
        let (l, b, h) = (100.0, 3.0, 2.0);
        for (root, one) in [(1.875_104, -1.0), (4.694_091, -1.0), (7.854_757, -1.0), (4.730_041, 1.0), (7.853_205, 1.0f64)] {
            let r: f64 = root;
            assert!((r.cos() * r.cosh() - one).abs() < 2e-2 * r.cosh() * 1e-3, "{root}");
        }
        let m = mapped([30, 1, 1], |p| DVec3::new(l * p.x, b * p.y, h * p.z));
        let sound = (STEEL.youngs / (STEEL.density * 1e-9)).sqrt();
        let beam = |root: f64, thick: f64| root * root / std::f64::consts::TAU * sound * thick / 12f64.sqrt() / (l * l);
        for (name, fast, roots) in [("held", clamp(&m, |p| p.x < 1e-9), [1.875_104, 4.694_091]), ("free", vec![], [4.730_041, 7.853_205])] {
            let r = swings(&m, &STEEL, &fast, 4).unwrap();
            let mut right: Vec<f64> = roots.iter().flat_map(|k| [beam(*k, h), beam(*k, b)]).collect();
            right.sort_by(f64::total_cmp);
            println!("{name}: {:.1?} of {right:.1?} Hz, {} rounds", r.often, r.rounds);
            assert!(r.converged && r.often.iter().zip(&right).all(|(a, b)| (a / b - 1.0).abs() < 0.012));
            assert!(r.shapes.iter().all(|s| (s.iter().map(|u| u.length()).fold(0.0, f64::max) - 1.0).abs() < 1e-12));
        }
    }

    /// A block filled with elements by itself, held and free: a bar thick enough that the beam's figure is a little too
    /// high (Timoshenko: shear and the turning of the sections, about 1 % here), and stiffer elements are not needed.
    #[test]
    fn a_filled_bar_swings_too() {
        let part = super::super::fill::tests::block(DVec3::ZERO, DVec3::new(100.0, 10.0, 10.0));
        let mut s = Study::new(STEEL, 5.0);
        s.fixed = vec![(0..part.triangle_count()).map(|t| part.tri(t)).filter(|t| t.iter().all(|p| p.x < 1e-6)).collect()];
        let sound = (STEEL.youngs / (STEEL.density * 1e-9)).sqrt();
        let beam = |root: f64| root * root / std::f64::consts::TAU * sound * 10.0 / 12f64.sqrt() / 1e4;
        let (r, _, _) = solve_swings(&part, &s, 4).unwrap();
        println!("{:.1?} of {:.1} twice Hz, {} rounds", r.often, beam(1.875_104), r.rounds);
        assert!(r.converged && r.often[..2].iter().all(|f| (f / beam(1.875_104) - 0.995).abs() < 0.01));
        let (r, _, _) = solve_swings(&part, &Study { fixed: vec![], ..s }, 2).unwrap();
        // struck and hanging free: ASTM E1876, here from NPL's code of practice for elastic moduli, equations A1 and A3
        let (q, v) = (0.1f64, STEEL.poisson);
        let t1 = 1.0 + 6.585 * (1.0 + 0.0752 * v + 0.8109 * v * v) * q * q - 0.868 * q.powi(4) - 8.340 * (1.0 + 0.2023 * v + 2.173 * v * v) * q.powi(4) / (1.0 + 6.338 * (1.0 + 0.1408 * v + 1.536 * v * v) * q * q);
        let right = (STEEL.youngs * 10.0 * 1e3 / (0.9465 * STEEL.density * 1e-9 * 1e4 * 1e6 * t1)).sqrt();
        println!("free {:.1?} of {right:.1} twice Hz, {} rounds", r.often, r.rounds);
        assert!((right - 5013.1).abs() < 0.1 && r.converged && r.often.iter().all(|f| (f / right - 1.0).abs() < 0.002));
    }

    /// A cube that hangs free has many shapes at the same rate.
    #[test]
    fn an_even_cube_has_an_end() {
        let part = super::super::fill::tests::block(DVec3::ZERO, DVec3::splat(20.0));
        let (r, _, _) = solve_swings(&part, &Study::new(STEEL, 5.0), 6).unwrap();
        println!("{:.0?} Hz, {} rounds", r.often, r.rounds);
        assert!(r.converged && r.often.iter().all(|f| *f > 10_000.0));
    }

    /// A thin square plate whose edges cannot rise but can turn: (m² + n²) π / 2 √(D / ρ t) / a².
    #[test]
    fn a_plate_swings_as_kirchhoffs() {
        let (a, t) = (100.0, 1.0);
        let m = mapped([24, 24, 1], |p| DVec3::new(a * p.x, a * p.y, t * (p.z - 0.5)));
        let rim = |p: DVec3| p.z.abs() < 1e-9 && (p.x < 1e-9 || p.y < 1e-9 || p.x > a - 1e-9 || p.y > a - 1e-9);
        let mut fast: Vec<(u32, usize)> = held(&m, 2, rim).into_iter().map(|h| (h.0, h.1)).collect();
        // and nothing slides away
        fast.extend(held(&m, 0, |p| p.length() < 1e-9).into_iter().chain(held(&m, 1, |p| p.z.abs() < 1e-9 && p.y < 1e-9 && (p.x < 1e-9 || p.x > a - 1e-9))).map(|h| (h.0, h.1)));
        let r = swings(&m, &STEEL, &fast, 4).unwrap();
        let d = STEEL.youngs * t * t * t / (12.0 * (1.0 - 0.09));
        let one = std::f64::consts::FRAC_PI_2 * (d / (STEEL.density * 1e-9 * t)).sqrt() / (a * a);
        let right = [2.0, 5.0, 5.0, 8.0].map(|k| k * one);
        println!("{:.1?} of {right:.1?} Hz, {} rounds", r.often, r.rounds);
        assert!(r.converged && r.often.iter().zip(&right).all(|(a, b)| (a / b - 1.0).abs() < 0.02));
    }
}
