//! What happens to a part in time: a load put on suddenly or changing, a start with some speed, a fall onto a hard
//! floor. Many small steps, each from the forces there are (central differences), no equations to solve; a step may
//! not be longer than sound takes through the smallest element.
//!
//! Units are mm, N, MPa and s, so mass is in tonnes (N s²/mm).

use super::large::Part;
use super::tet::{Blocks, assemble, sums, weights};
use super::*;
use rayon::prelude::*;

/// How an event is worked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum By {
    /// By shapes where that can be and steps would take long, else by steps.
    #[default]
    Fitting,
    /// Small steps in time: anything that can happen.
    Steps,
    /// The shapes the part swings in, for a held part under a load that comes at once or changes.
    Shapes,
}

/// What happens.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// How long to look (s).
    pub lasts: f64,
    /// How fast the part moves at the start (mm/s).
    pub speed: DVec3,
    /// The share of the load at times (s), straight between them and even beyond the last; empty for all of it at once.
    pub load: Vec<(f64, f64)>,
    /// A place on a hard floor and the way up from it. The part cannot get below, and slides on it freely.
    pub floor: Option<(DVec3, DVec3)>,
    /// The change of shape and turning count. Needed for what falls and tumbles; slower.
    pub large: bool,
    /// How much movement is lost to air and the like: speed falls by this share in a second (1/s).
    pub damping: f64,
    /// How many moments to keep.
    pub keep: usize,
    /// How it is worked out.
    pub by: By,
    /// A step size (s) in the place of the program's own. One that is too long is cut.
    pub step: Option<f64>,
}

impl Default for Event {
    fn default() -> Self {
        Event { lasts: 1e-3, speed: DVec3::ZERO, load: vec![], floor: None, large: false, damping: 0.0, keep: 100, by: By::Fitting, step: None }
    }
}

/// The part at one moment.
#[derive(Debug, Clone)]
pub struct Moment {
    pub time: f64,
    pub displacement: Vec<DVec3>,
    pub velocity: Vec<DVec3>,
    /// xx, yy, zz, xy, yz, zx at every node (MPa).
    pub stress: Vec<[f64; 6]>,
    pub von_mises: Vec<f64>,
    /// In the movement, in the strained material (with what it swallowed of the shortest waves), put in by the loads,
    /// and lost to floor and damping (mJ).
    pub energy: [f64; 4],
    /// What the floor pushes with (N).
    pub floor: f64,
}

#[derive(Debug, Clone)]
pub struct Course {
    pub moments: Vec<Moment>,
    /// The step taken (s), the longest that would be stable, and how many there were.
    pub step: f64,
    pub longest: f64,
    pub steps: usize,
    /// The largest error of the energy account, as a share of the most energy there was.
    pub energy_off: f64,
    pub notes: Vec<String>,
}

/// The mass at each node (t). A share of the whole element's by what each of its nodes has on the matrix's diagonal
/// (Hinton, Rock and Zienkiewicz, 1976): summing its rows instead would give the corners of these elements less than
/// nothing.
pub(crate) fn masses(m: &TetMesh, density: f64) -> Vec<f64> {
    let mut out = vec![0.0; m.nodes.len()];
    for t in &m.tets {
        let p = m.corners(t);
        let (mut own, mut whole) = ([0.0; 10], 0.0);
        for (l, w) in sums(&p) {
            let part = tet::real_slopes(&p, l).1 * w / 6.0;
            weights(l).iter().zip(&mut own).for_each(|(n, o)| *o += n * n * part);
            whole += part;
        }
        let all: f64 = own.iter().sum();
        t.iter().zip(own).for_each(|(n, o)| out[*n as usize] += density * 1e-9 * whole * o / all);
    }
    out
}

/// The longest stable step (s): two over the highest frequency there can be, which is no higher than that of the
/// stiffest element by itself with its nodes' share of the mass.
pub(crate) fn longest(m: &TetMesh, element: impl Fn(usize) -> SMatrix<f64, 30, 30> + Sync, mass: &[f64]) -> f64 {
    let mut round = vec![0.0f64; m.nodes.len()];
    let stiff: Vec<SMatrix<f64, 30, 30>> = (0..m.tets.len()).into_par_iter().map(&element).collect();
    // each node's mass is shared by its elements in the measure of their stiffness there
    let trace = |k: &SMatrix<f64, 30, 30>, i: usize| k[(3 * i, 3 * i)] + k[(3 * i + 1, 3 * i + 1)] + k[(3 * i + 2, 3 * i + 2)];
    m.tets.iter().zip(&stiff).for_each(|(t, k)| t.iter().enumerate().for_each(|(i, n)| round[*n as usize] += trace(k, i)));
    let most = m
        .tets
        .par_iter()
        .zip(&stiff)
        .map(|(t, k)| {
            let half: [f64; 10] = std::array::from_fn(|i| { let n = t[i] as usize; (round[n] / (mass[n] * trace(k, i))).sqrt() });
            SMatrix::<f64, 30, 30>::from_fn(|a, b| k[(a, b)] * half[a / 3] * half[b / 3]).symmetric_eigenvalues().max()
        })
        .reduce(|| 0.0, f64::max);
    2.0 / most.sqrt()
}

/// How much of critical damping the shortest wave has that the elements can carry. Nothing real is as short: without
/// it such waves run about for ever, and the first push of a floor came out twice as strong with coarse elements. Of a
/// wave a hundred times as long it is a hundredth of that.
const SWALLOWED: f64 = 0.1;

pub(crate) fn share(load: &[(f64, f64)], t: f64) -> f64 {
    match load {
        [] => 1.0,
        [first, ..] if t <= first.0 => first.1,
        _ => load.windows(2).find(|w| t < w[1].0).map_or(load[load.len() - 1].1, |w| w[0].1 + (w[1].1 - w[0].1) * (t - w[0].0) / (w[1].0 - w[0].0)),
    }
}

/// Follows a part through an event, with supports (node, axis) and forces at nodes (N).
pub fn solve_event(m: &TetMesh, material: &Material, held: &[(u32, usize)], force: &[DVec3], what: &Event) -> Result<Course, String> {
    if !(material.density > 0.0) {
        return Err("a study in time needs the material's density".into());
    }
    if !(what.lasts > 0.0 && what.lasts.is_finite()) {
        return Err("say how long to look: a time above 0".into());
    }
    if what.load.windows(2).any(|w| !(w[1].0 > w[0].0)) || what.load.iter().any(|l| !l.0.is_finite() || !l.1.is_finite()) {
        return Err("the times of the load have to follow each other".into());
    }
    if m.least_form() <= 0.0 {
        return Err("an element is turned inside out".into());
    }
    let n = m.nodes.len();
    let part = Part::new(m, material, what.large, None);
    let rest: Vec<DVec3> = vec![DVec3::ZERO; n];
    let stiff = |t: usize| part.stiffness(t, &rest);
    doing(|| "working out the step".into());
    let mass = masses(m, material.density);
    let longest = longest(m, stiff, &mass);
    let mut notes = vec![];
    // (a tenth less, as a strained part is a little stiffer; and damping takes its share)
    let own = 0.9 * longest * ((1.0 + SWALLOWED * SWALLOWED).sqrt() - SWALLOWED);
    let mut step = match what.step {
        Some(s) if !(s > 0.0) => return Err("a step has to be longer than 0".into()),
        Some(s) if s > own => {
            notes.push(format!("a step of {s:.3e} s would not be stable: {own:.3e} s was taken"));
            own
        }
        Some(s) => s,
        None => own,
    };
    let steps = (what.lasts / step).ceil() as usize;
    if steps > 5_000_000 {
        return Err(format!("this takes {:.0} million steps of {step:.1e} s: look for a shorter time, take larger elements, or work it out as a study at rest", steps as f64 * 1e-6));
    }
    step = what.lasts / steps as f64;
    let mut fast = vec![[false; 3]; n];
    held.iter().for_each(|(n, a)| fast[*n as usize][*a] = true);
    let free = |i: usize, v: DVec3| DVec3::from_array([0, 1, 2].map(|a| if fast[i][a] { 0.0 } else { v[a] }));
    let matrix: Option<Blocks> = if what.large { None } else { Some(assemble(m, stiff)?) };
    let holds = |u: &[DVec3], to: &mut Vec<DVec3>| -> Result<(), String> {
        match &matrix {
            Some(k) => k.times_into(u, to),
            None => *to = part.forces(u).ok_or("an element was turned inside out: the part is crushed there, which this cannot follow")?,
        }
        Ok(())
    };
    let moving = |v: &[DVec3]| v.par_chunks(4096).zip(mass.par_chunks(4096)).map(|(v, m)| v.iter().zip(m).map(|(v, m)| 0.5 * m * v.length_squared()).sum::<f64>()).collect::<Vec<_>>().iter().sum::<f64>();
    let up = what.floor.map(|(p, n)| (p, n.normalize_or_zero()));
    if up.is_some_and(|f| f.1 == DVec3::ZERO) {
        return Err("a floor needs a way up".into());
    }
    let mut u = rest.clone();
    let mut v: Vec<DVec3> = (0..n).map(|i| free(i, what.speed)).collect();
    let mut inner = rest.clone();
    holds(&u, &mut inner)?;
    // one step's work, by node: half way in speed, where it gets to, how fast it went, the forces there
    let (mut half, mut to, mut next) = (rest.clone(), rest.clone(), rest.clone());
    let mut ahead = rest.clone();
    let lag = SWALLOWED * longest / step;
    let inert = |i: usize| 0.5 * step / mass[i];
    const SOME: usize = 512;
    let (mut given, mut lost, mut strained) = (0.0, 0.0, 0.0);
    let start = moving(&v);
    let (mut most, mut off) = (start, 0.0f64);
    let mut moments = vec![];
    let keep = what.keep.clamp(1, steps);
    let moment = |time: f64, u: &[DVec3], v: &[DVec3], energy: [f64; 4], floor: f64| {
        let (stress, von_mises) = part.stresses(u);
        Moment { time, displacement: u.to_vec(), velocity: v.to_vec(), stress, von_mises, energy, floor }
    };
    moments.push(moment(0.0, &u, &v, [start, 0.0, 0.0, 0.0], 0.0));
    let began = std::time::Instant::now();
    for k in 0..steps {
        if stopped() {
            return Err(STOPPED.into());
        }
        if k % 200 == 100 {
            doing(|| {
                let left = began.elapsed().as_secs_f64() / k as f64 * (steps - k) as f64;
                let left = if left < 90.0 { format!("{left:.0} s") } else { format!("{:.0} minutes", left / 60.0) };
                format!("step {k} of {steps}, about {left} more")
            });
        }
        let t = k as f64 * step;
        // half a step of speed, a step of way, and with the forces there the other half
        let pull = share(&what.load, t);
        half.par_chunks_mut(SOME).zip(to.par_chunks_mut(SOME)).enumerate().for_each(|(c, (half, to))| {
            for (k, (half, to)) in half.iter_mut().zip(to).enumerate() {
                let i = SOME * c + k;
                *half = free(i, v[i] + (force[i] * pull - inner[i] - v[i] * (what.damping * mass[i])) * inert(i));
                *to = u[i] + *half * step;
            }
        });
        let mut stops = vec![];
        if let Some((p, n)) = up {
            // what would get below the floor is stopped on it
            for i in 0..to.len() {
                let below = (m.nodes[i] + to[i] - p).dot(n);
                if below < 0.0 {
                    to[i] -= free(i, n * below);
                    stops.push((i, v[i]));
                }
            }
        }
        // the forces are those a little ahead: that holds against speed of strain, and swallows the shortest waves
        ahead.par_iter_mut().zip(to.par_iter().zip(&u)).for_each(|(ahead, (to, from))| *ahead = *to + (*to - *from) * lag);
        holds(&ahead, &mut next)?;
        let then = share(&what.load, t + step);
        // the new speed, and what the loads and the material did on the way; summed in pieces of one size
        let did: Vec<[f64; 3]> = v
            .par_chunks_mut(SOME)
            .enumerate()
            .map(|(c, v)| {
                let mut sum = [0.0; 3];
                for (k, v) in v.iter_mut().enumerate() {
                    let i = SOME * c + k;
                    let way = to[i] - u[i];
                    sum[0] += force[i].dot(way);
                    sum[1] += 0.5 * (inner[i] + next[i]).dot(way);
                    sum[2] += mass[i] * v.length_squared();
                    *v = free(i, (way / step + (force[i] * then - next[i]) * inert(i)) / (1.0 + 0.5 * step * what.damping));
                    sum[2] += mass[i] * v.length_squared();
                }
                sum
            })
            .collect();
        let mut push = 0.0;
        if let Some((_, n)) = up {
            for (i, before) in stops {
                let went = (to[i] - u[i]) / step;
                // stopped in both halves of the step, as long as it would go on down
                push += mass[i] * (went - half[i]).dot(n) / step;
                let down = v[i].dot(n);
                if down < 0.0 {
                    push -= mass[i] * down / step;
                    v[i] -= free(i, n * down);
                }
                // what the other forces did on it and is not in its speed went into the floor
                let others = (force[i] * (pull + then) - inner[i] - next[i]) * 0.5;
                lost += others.dot(to[i] - u[i]) - 0.5 * mass[i] * (v[i].length_squared() - before.length_squared());
            }
        }
        given += 0.5 * (pull + then) * did.iter().map(|d| d[0]).sum::<f64>();
        strained += did.iter().map(|d| d[1]).sum::<f64>();
        lost += what.damping * step * 0.5 * did.iter().map(|d| d[2]).sum::<f64>();
        std::mem::swap(&mut u, &mut to);
        std::mem::swap(&mut inner, &mut next);
        let kinetic = moving(&v);
        if !kinetic.is_finite() {
            return Err(format!("the movement grew without bound after {t:.3e} s"));
        }
        most = most.max(kinetic + strained).max(given.abs());
        off = off.max((kinetic + strained + lost - given - start).abs());
        if (k + 1) * keep / steps != k * keep / steps {
            moments.push(moment((k + 1) as f64 * step, &u, &v, [kinetic, strained, given, lost], push));
        }
    }
    Ok(Course { moments, step, longest, steps, energy_off: if most > 0.0 { off / most } else { 0.0 }, notes })
}

#[cfg(test)]
mod tests {
    use super::super::tet::tests::{held, mapped, sides_where};
    use super::*;

    const STEEL: Material = Material { youngs: 200_000.0, poisson: 0.0, yield_strength: 250.0, density: 7.85, conductivity: 0.0, expansion: 0.0 };
    const LONG: f64 = 100.0;

    fn bar(n: u32) -> TetMesh {
        mapped([n, 1, 1], |p| DVec3::new(LONG * p.x, 2.0 * p.y, 2.0 * p.z))
    }

    fn sound() -> f64 {
        let c = (STEEL.youngs / (STEEL.density * 1e-9)).sqrt();
        assert!((c / 5.0475e6 - 1.0).abs() < 1e-4);
        c
    }

    fn mean(m: &TetMesh, u: &[DVec3], on: impl Fn(DVec3) -> bool) -> f64 {
        let v: Vec<f64> = (0..m.nodes.len()).filter(|n| on(m.nodes[*n])).map(|n| u[n].x).collect();
        v.iter().sum::<f64>() / v.len() as f64
    }

    #[test]
    fn the_mass_is_the_parts() {
        let m = bar(10);
        let all: f64 = masses(&m, 7.85).iter().sum();
        assert!((all / (400.0 * 7.85e-9) - 1.0).abs() < 1e-12 && masses(&m, 7.85).iter().all(|m| *m > 0.0));
    }

    /// A bar held at one end and suddenly pulled at the other: its end swings between nothing and twice what it moves
    /// at rest, once in 4 L / c, and no energy goes amiss over ten swings.
    #[test]
    fn a_sudden_load_moves_twice_as_far() {
        let m = bar(40);
        let fixed: Vec<(u32, usize)> = held(&m, 0, |p| p.x < 1e-9).into_iter().chain(held(&m, 1, |p| p.x < 1e-9)).chain(held(&m, 2, |p| p.x < 1e-9)).map(|h| (h.0, h.1)).collect();
        let f = push_on(&m, &sides_where(&m, |p| p.x > LONG - 1e-9), |_, _| DVec3::X * 10.0);
        let period = 4.0 * LONG / sound();
        assert!((period / 7.925e-5 - 1.0).abs() < 1e-3);
        let r = solve_event(&m, &STEEL, &fixed, &f, &Event { lasts: 10.0 * period, keep: 1000, ..Default::default() }).unwrap();
        let rest = 10.0 / STEEL.youngs * LONG;
        let tip: Vec<f64> = r.moments.iter().map(|k| mean(&m, &k.displacement, |p| p.x > LONG - 1e-9) / rest).collect();
        let (most, least) = (tip.iter().copied().fold(0.0, f64::max), tip.iter().skip(50).copied().fold(9.0, f64::min));
        // the swing's period from how it goes with a cosine of that period
        let phase = |t: f64| { let (mut c, mut s) = (0.0, 0.0); r.moments.iter().zip(&tip).for_each(|(k, u)| { let a = std::f64::consts::TAU * k.time / t; c += (u - 1.0) * a.cos(); s += (u - 1.0) * a.sin(); }); c.hypot(s) };
        let best = (0..401).map(|k| period * (0.98 + 1e-4 * k as f64)).max_by(|a, b| phase(*a).total_cmp(&phase(*b))).unwrap();
        println!("{} steps of {:.3e} s; swings from {least:.3} to {most:.3} of 0 to 2, period {:.4e} of {period:.4e} s, energy off by {:.1e}", r.steps, r.step, best, r.energy_off);
        assert!((most - 2.0).abs() < 0.06 && least.abs() < 0.06 && (best / period - 1.0).abs() < 0.005 && r.energy_off < 0.01);
        let half = &r.moments[50];
        assert!((half.time / period - 0.5).abs() < 1e-3 && (tip[50] - 2.0).abs() < 0.06);
    }

    /// The same bar thrown at a hard wall with 1 m/s: a front of ρ c v runs back through it.
    #[test]
    fn a_bar_that_hits_a_wall_feels_rho_c_v() {
        let m = bar(60);
        let c = sound();
        let right = STEEL.density * 1e-9 * c * 1000.0;
        assert!((right - 39.6).abs() < 0.05);
        // it is off the wall again after the front has gone there and back
        let r = solve_event(&m, &STEEL, &[], &vec![DVec3::ZERO; m.nodes.len()], &Event { lasts: 3.0 * LONG / c, speed: DVec3::X * -1000.0, floor: Some((DVec3::ZERO, DVec3::X)), keep: 60, ..Default::default() }).unwrap();
        let at = |k: &Moment, x: f64| { let v: Vec<f64> = (0..m.nodes.len()).filter(|n| (m.nodes[*n].x - x).abs() < 2.0).map(|n| k.stress[n][0]).collect(); v.iter().sum::<f64>() / v.len() as f64 };
        let mid = &r.moments[20];
        // (a kept moment is that of a whole step)
        assert!((mid.time * c / LONG - 1.0).abs() < 2.0 * r.step * c / LONG);
        let back = r.moments.last().unwrap();
        println!("behind the front {:.2} and {:.2} of -{right:.2} MPa, floor {:.1} of {:.1} N; at the end {:.0} mm/s, energy off by {:.1e}, lost {:.1e} of {:.1e}", at(mid, 20.0), at(mid, 60.0), mid.floor, 4.0 * right, mean(&m, &back.velocity, |_| true), r.energy_off, back.energy[3], r.moments[0].energy[0]);
        assert!((at(mid, 20.0) / -right - 1.0).abs() < 0.05 && (at(mid, 60.0) / -right - 1.0).abs() < 0.05);
        assert!(mean(&m, &back.velocity, |_| true) > 900.0 && back.floor == 0.0 && r.energy_off < 0.02);
        assert!((mid.floor / (4.0 * right) - 1.0).abs() < 0.05 && back.energy[3] < 0.03 * r.moments[0].energy[0], "only the nodes at its end stop dead");
    }

    /// How long it takes on elements that fill a part, which are not all well formed.
    #[test]
    #[ignore = "a measurement"]
    fn how_long_a_study_in_time_takes() {
        let part = super::super::fill::tests::block(DVec3::ZERO, DVec3::new(100.0, 10.0, 10.0));
        let end = |x: f64| -> Patch { (0..part.triangle_count()).map(|t| part.tri(t)).filter(|t| t.iter().all(|p| (p.x - x).abs() < 1e-6)).collect() };
        for size in [5.0, 3.0, 2.0] {
            for (name, held, what) in [
                ("bent suddenly", true, Event { lasts: 0.0, keep: 60, ..Default::default() }),
                ("falls", false, Event { lasts: 0.0, keep: 60, speed: DVec3::X * -2000.0, floor: Some((DVec3::ZERO, DVec3::X)), large: true, ..Default::default() }),
            ] {
                let mut s = Study::new(Material::STEEL, size);
                if held {
                    s.fixed = vec![end(0.0)];
                    s.loads = vec![Load::Force { patch: end(100.0), force: DVec3::Z * 100.0 }];
                }
                let from = std::time::Instant::now();
                let r = solve_course(&part, &s, &what).unwrap();
                let c = &r.course;
                println!("{size} mm {name}: {} elements, {} steps of {:.2e} s, {:.2e} s in all, took {:.1?}; at rest {:?}, moves {:.4}, highest {:.1} MPa, energy off {:.1e}", r.mesh.tets.len(), c.steps, c.step, c.step * c.steps as f64, from.elapsed(), r.rest, c.moments.iter().flat_map(|k| &k.displacement).map(|u| u.length()).fold(0.0, f64::max), c.moments.iter().flat_map(|k| &k.von_mises).copied().fold(0.0, f64::max), c.energy_off);
            }
        }
    }

    /// A held bar that a load bends at once, and by a blow: by small steps and by its shapes it goes the same way.
    #[test]
    fn steps_and_shapes_agree() {
        let part = super::super::fill::tests::block(DVec3::ZERO, DVec3::new(60.0, 10.0, 10.0));
        let end = |x: f64| -> Patch { (0..part.triangle_count()).map(|t| part.tri(t)).filter(|t| t.iter().all(|p| (p.x - x).abs() < 1e-6)).collect() };
        let mut s = Study::new(Material::STEEL, 5.0);
        s.fixed = vec![end(0.0)];
        s.loads = vec![Load::Force { patch: end(60.0), force: DVec3::Z * 200.0 }];
        for (name, load) in [("at once", vec![]), ("a blow", vec![(0.0, 0.0), (1e-4, 1.0), (2e-4, 0.0)])] {
            let of = |by: By| solve_course(&part, &s, &Event { lasts: 9e-4, keep: 90, load: load.clone(), by, ..Default::default() }).unwrap();
            let (a, b) = (of(By::Steps), of(By::Shapes));
            let tip = |r: &CourseResults| -> Vec<f64> { r.course.moments.iter().map(|k| { let v: Vec<f64> = (0..r.mesh.nodes.len()).filter(|n| r.mesh.nodes[*n].x > 60.0 - 1e-6).map(|n| k.displacement[n].z).collect(); v.iter().sum::<f64>() / v.len() as f64 }).collect() };
            let (x, y) = (tip(&a), tip(&b));
            let most = x.iter().copied().fold(0.0, f64::max);
            let apart = x.iter().zip(&y).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max) / most;
            let root = |k: &Moment, m: &TetMesh| { let v: Vec<f64> = (0..m.nodes.len()).filter(|n| { let p = m.nodes[*n]; (p.x - 15.0).abs() < 3.0 && p.z > 10.0 - 1e-6 }).map(|n| k.stress[n][0]).collect(); v.iter().sum::<f64>() / v.len() as f64 };
            let sa: Vec<f64> = a.course.moments.iter().map(|k| root(k, &a.mesh)).collect();
            let sb: Vec<f64> = b.course.moments.iter().map(|k| root(k, &b.mesh)).collect();
            let high = sa.iter().map(|v| v.abs()).fold(0.0, f64::max);
            let sapart = sa.iter().zip(&sb).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max) / high;
            println!("{name}: the end goes to {most:.4} and {:.4} mm, at worst {:.1} % apart; stress on top {high:.1} MPa, {:.1} % apart; shapes take up {:.2} %", y.iter().copied().fold(0.0, f64::max), 100.0 * apart, 100.0 * sapart, 100.0 * b.shapes.unwrap().1);
            assert!(apart < 0.02 && sapart < 0.05 && a.shapes.is_none());
        }
        assert!(solve_course(&part, &Study { fixed: vec![], ..s }, &Event { by: By::Shapes, lasts: 1e-4, ..Default::default() }).is_err());
    }

    /// A block that falls flat: at first its foot is pressed by ρ c v. The speed of sound c is that of a slim bar, whose
    /// sides give way, at least, and that of a wide body, whose sides cannot, at most; and it is
    /// off the floor when the front has gone up and come back. The highest stress does not hang on the elements.
    #[test]
    fn a_block_falls_flat() {
        let part = super::super::fill::tests::block(DVec3::ZERO, DVec3::new(40.0, 10.0, 10.0));
        let (v, m) = (4430.0, Material::STEEL);
        let rho = m.density * 1e-9;
        let wide = (m.youngs * (1.0 - m.poisson) / (rho * (1.0 + m.poisson) * (1.0 - 2.0 * m.poisson))).sqrt();
        let mut high = vec![];
        for size in [4.0, 2.5] {
            let r = solve_course(&part, &Study::new(m, size), &Event { lasts: 1.2e-5, keep: 200, speed: DVec3::Z * -v, floor: Some((DVec3::ZERO, DVec3::Z)), large: true, ..Default::default() }).unwrap();
            let c = &r.course;
            let early: Vec<f64> = c.moments.iter().filter(|k| k.time > 3e-7 && k.time < 8e-7).map(|k| k.floor).collect();
            let push = early.iter().sum::<f64>() / early.len() as f64;
            let last = c.moments.iter().rfind(|k| k.floor > 0.0).unwrap().time;
            high.push(c.moments.iter().flat_map(|k| &k.von_mises).copied().fold(0.0, f64::max));
            println!("{size} mm: floor {push:.0} of {:.0} N, off after {last:.2e} s, highest {:.0} MPa, energy off {:.1e}", rho * wide * v * 400.0, high[high.len() - 1], c.energy_off);
            let slim = (m.youngs / rho).sqrt();
            assert!(push > 0.98 * rho * slim * v * 400.0 && push < 1.02 * rho * wide * v * 400.0 && (3.4e-6..4.8e-6).contains(&last) && c.energy_off < 0.01);
        }
        assert!((high[0] / high[1] - 1.0).abs() < 0.08, "{high:?}");
    }

    /// Nothing but its weight: v = g t and g t² / 2, and nothing strained.
    #[test]
    fn it_falls_freely() {
        let m = bar(6);
        let g = -9806.65;
        let f: Vec<DVec3> = masses(&m, 7.85).iter().map(|m| DVec3::Z * (m * g)).collect();
        for large in [false, true] {
            let r = solve_event(&m, &STEEL, &[], &f, &Event { lasts: 2e-4, large, keep: 4, ..Default::default() }).unwrap();
            for k in &r.moments {
                assert!(k.displacement.iter().all(|u| (*u - DVec3::Z * (0.5 * g * k.time * k.time)).length() < 1e-9 * g.abs() * 4e-8 + 1e-15), "{}", k.time);
                assert!(k.von_mises.iter().all(|s| *s < 1e-5));
            }
        }
    }

    /// A step that is too long would blow up: it is cut and that is told. The one it finds is not far from the limit.
    #[test]
    fn too_long_a_step_is_cut() {
        let m = bar(10);
        let f = vec![DVec3::ZERO; m.nodes.len()];
        let r = solve_event(&m, &STEEL, &[], &f, &Event { lasts: 1e-5, step: Some(1e-3), speed: DVec3::X, ..Default::default() }).unwrap();
        assert!(r.step <= 0.9 * r.longest * 1.0001 && r.notes[0].contains("would not be stable"));
        assert!(solve_event(&m, &STEEL, &[], &f, &Event { step: Some(0.0), ..Default::default() }).is_err());
        assert!(solve_event(&m, &STEEL, &[], &f, &Event { lasts: 1e6, ..Default::default() }).unwrap_err().contains("million steps"));
        assert_eq!([0.0, 0.5, 1.5, 9.0].map(|t| share(&[(0.0, 0.0), (1.0, 1.0), (2.0, 0.0)], t)), [0.0, 0.5, 0.5, 0.0]);
    }
}
