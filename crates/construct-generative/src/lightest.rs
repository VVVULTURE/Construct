//! The least material that is still strong enough: every stress stays below what is allowed in
//! every load case.
//!
//! The limit is put on the design as it will be. Beside it, the thinned design has to carry the
//! loads at all, however softly, so that members keep their size without every one of them
//! getting heavier. What is reported comes from an ordinary study of the finished shape; while
//! that misses the limit, the optimiser aims lower and goes on.

use super::*;

#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    /// The stress may be the yield stress divided by this.
    pub safety: f64,
    /// Places that may only move so far (mm), in any load case.
    pub still: Vec<(Patch, f64)>,
    /// How it will be made, and what has to be alike.
    pub making: Making,
    /// See [`Settings::member`].
    pub member: f64,
    pub steps: usize,
    pub threads: usize,
}

/// An ordinary study of the finished shape, for one case.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub name: String,
    /// The highest von Mises stress (MPa) and the largest movement (mm).
    pub stress: f64,
    pub movement: f64,
    pub safety: f64,
    /// How far each of [`Light::still`] moves (mm).
    pub still: Vec<f64>,
}

#[derive(Debug, Clone)]
pub struct Lightest {
    pub outcome: Outcome,
    /// Of the finished shape (g).
    pub mass: f64,
    /// Empty when it was stopped.
    pub checked: Vec<Checked>,
    /// The room is hardly thicker than a member in places it needs, so members there come out much
    /// heavier than the limits ask: smaller members help, or [`Making::plate`] if it is one.
    pub cramped: bool,
    /// Whether every case keeps the safety asked for and no place moves too far.
    pub holds: bool,
}

/// How many times the whole part's compliance the thinned design's may be. A small load is content
/// with next to nothing spread everywhere, which leaves no member when the design gets sharp.
const FLOOR: f64 = 100.0;
/// How sharp a design that missed a limit goes on.
const SOFTER: f64 = 8.0;
/// How many times as soft thinning may make the whole part before its room is called cramped.
const CRAMPED: f64 = 4.0;
/// What missing a limit by its whole size costs, in rooms full of material.
const PRICE: f64 = 100.0;
/// The furthest a cell goes in one step while the design is soft, and less as it gets sharper: with
/// more, the largest stress jumps about from cell to cell and the design never settles.
const REACH: f64 = 0.1;
/// Rounds of checking the finished shape and aiming better.
const ROUNDS: usize = 6;

pub fn lightest(p: &Problem, l: &Light, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Result<Lightest, String> {
    if !(l.safety.is_finite() && l.safety > 0.0) {
        return Err("the safety factor must be more than 0".into());
    }
    if !(p.material.yield_strength > 0.0) {
        return Err("the material needs a yield strength".into());
    }
    if l.still.iter().any(|(p, most)| p.is_empty() || !(most.is_finite() && *most > 0.0)) {
        return Err("a limit on movement needs a place and a distance above 0".into());
    }
    let pool = rayon::ThreadPoolBuilder::new().num_threads(l.threads).build().map_err(|e| format!("no threads to work on: {e}"))?;
    pool.install(|| run(p, l, stop, on))
}

/// A place that may only move so far.
struct Still {
    nodes: Vec<[usize; 3]>,
    most: f64,
}

struct Round {
    value: f64,
    slope: Vec<f64>,
    limits: Vec<(f64, Vec<f64>)>,
    compliance: Vec<f64>,
    solves: usize,
}

/// `aim` is what the gathered stress of each case is multiplied with.
fn look(m: &mut Model, x: &[f64], sharp: f64, allowed: f64, aim: &mut [f64], fresh: &[f64], still: &[Still], whole: &[f64], stop: &AtomicBool) -> Result<Round, String> {
    let soft = m.soft(x);
    let room = m.room as f64;
    let stiff = |m: &Model, d: &[f64]| -> (Vec<f64>, Vec<f64>) { d.iter().zip(&m.cells).map(|(v, c)| if *c == Cell::Off { (0.0, 0.0) } else { stiffness(*v) }).unzip() };
    let mut limits = Vec::new();
    let through = |m: &Model, by: Vec<f64>, step: &[f64]| m.back(&by.iter().zip(step).map(|(b, s)| b * s).collect::<Vec<_>>());

    let (even, even_slope) = m.density(&soft, sharp, EVEN);
    let (scale, scale_slope) = stiff(m, &even);
    let (compliance, mut solves) = m.carry(&scale, &even, 1e-6, stop)?;
    let kept: Vec<Vec<f64>> = m.cases.iter().map(|c| c.moved.clone()).collect();
    for n in 0..m.cases.len() {
        let s = m.stresses(n, &even, &scale_slope, allowed, 1e-5, stop)?;
        if s.value > 0.0 {
            // the gathered figure is somewhat above the largest stress: held to that, bit by bit
            aim[n] = 0.5 * aim[n] + 0.5 * s.most / s.value;
        }
        let by = aim[n] * fresh[n];
        limits.push((by * s.value - 1.0, through(m, s.slope.iter().map(|v| v * by).collect(), &even_slope)));
        for (q, place) in still.iter().enumerate() {
            let i = m.cases.len() + n * still.len() + q;
            let s = m.movements(n, &place.nodes, &even, &scale_slope, place.most, 1e-5, stop)?;
            if s.value > 0.0 {
                aim[i] = 0.5 * aim[i] + 0.5 * s.most / s.value;
            }
            let by = aim[i] * fresh[i];
            limits.push((by * s.value - 1.0, through(m, s.slope.iter().map(|v| v * by).collect(), &even_slope)));
        }
    }
    let (thin, thin_slope) = m.density(&soft, sharp, THIN);
    let (scale, scale_slope) = stiff(m, &thin);
    let (thinned, more) = m.carry(&scale, &thin, 1e-6, stop)?;
    solves += more;
    for n in 0..m.cases.len() {
        let a = through(m, m.worth_of(n, &scale_slope).iter().map(|v| v / thinned[n]).collect(), &thin_slope);
        limits.push(((thinned[n] / whole[n] / FLOOR).ln(), a));
    }
    m.cases.iter_mut().zip(kept).for_each(|(c, u)| c.moved = u);
    let slope = through(m, vec![1.0 / room; x.len()], &even_slope);
    Ok(Round { value: even.iter().sum::<f64>() / room, slope, limits, compliance, solves })
}

/// The compliances of the thinned design.
fn thinned(m: &mut Model, x: &[f64], sharp: f64, stop: &AtomicBool) -> Result<Vec<f64>, String> {
    let (thin, _) = m.density(&m.soft(x), sharp, THIN);
    let scale: Vec<f64> = thin.iter().zip(&m.cells).map(|(v, c)| if *c == Cell::Off { 0.0 } else { stiffness(*v).0 }).collect();
    Ok(m.carry(&scale, &thin, 1e-5, stop)?.0)
}

impl Model {
    /// The slopes of case `n`'s compliance by each cell's density.
    fn worth_of(&self, n: usize, scale_slope: &[f64]) -> Vec<f64> {
        let c = &self.cases[n];
        let e = self.solvers[c.solver].energies(&c.moved);
        (0..e.len())
            .map(|i| {
                let own = if c.own == DVec3::ZERO || self.cells[i] == Cell::Off { 0.0 } else { 2.0 * self.corner_rows(i).iter().map(|r| (0..3).map(|a| c.moved[r[a]] * c.own[a]).sum::<f64>()).sum::<f64>() };
                own - scale_slope[i] * e[i]
            })
            .collect()
    }
}

fn run(p: &Problem, l: &Light, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Result<Lightest, String> {
    let s = Settings { keep: 1.0, member: l.member, steps: l.steps, threads: l.threads, aim: Aim::Sum };
    let (mut m, origin) = Model::new(p, &s)?;
    m.make(&l.making)?;
    let allowed = p.material.yield_strength / l.safety;
    let free: Vec<usize> = (0..m.design.len()).filter(|e| m.design[*e]).collect();
    let whole = {
        let all: Vec<f64> = m.cells.iter().map(|c| (*c != Cell::Off) as u8 as f64).collect();
        m.carry(&all, &all, 1e-6, stop)?.0
    };
    let mut still = Vec::new();
    for (patch, most) in &l.still {
        // the nodes a support on it would hold
        let g = construct_fea::grid_case(&p.part, &p.material, p.cell, std::slice::from_ref(patch), &[], &[])?;
        let nodes: Vec<[usize; 3]> = all_nodes(m.dims).zip(&g.hold).filter(|(_, h)| **h != 0).map(|(n, _)| n).collect();
        // without weight more material never moves more, so the whole part says what can be had
        for (c, case) in m.cases.iter().zip(&p.cases).filter(|(c, _)| c.own == DVec3::ZERO) {
            let far = nodes.iter().map(|n| DVec3::from_array([0, 1, 2].map(|a| c.moved[m.shape.at(a, *n)])).length()).fold(0.0, f64::max);
            if far > *most {
                return Err(format!("load case {}: the whole part, with nothing taken away, already moves {far:.4} mm where {most} mm are allowed: allow more, or give it more room or a stiffer material", case.name));
            }
        }
        still.push(Still { nodes, most: *most });
    }
    // the whole part, thinned: what it loses says how much of the room is edge
    let full: Vec<f64> = m.design.iter().map(|d| *d as u8 as f64).collect();
    let cramped = thinned(&mut m, &full, SHARP, stop)?.iter().zip(&whole).any(|(a, b)| *a > CRAMPED * b);
    let mut x: Vec<f64> = m.design.iter().map(|d| if *d { 0.6 } else { 0.0 }).collect();
    let mut mma = mma::Mma::new(x.len());
    let count = m.cases.len() * (1 + still.len());
    let (mut aim, mut fresh) = (vec![1.0; count], vec![1.0; count]);
    let (mut sharp, mut steps, mut since) = (1.0f64, 0, 0);
    let mut had: Vec<f64> = vec![];
    let mut best: Option<Lightest> = None;
    let mut round = 0;
    let mut why = Why::StepLimit;
    // half of the steps at most to come to full and empty, the rest for checking and correcting
    let stage = (l.steps / (2 * SHARP.log2() as usize)).clamp(3, 25);
    let wait = (l.steps / 10).clamp(6, 40);
    while steps < l.steps {
        let w = look(&mut m, &x, sharp, allowed, &mut aim, &fresh, &still, &whole, stop)?;
        if stop.load(Relaxed) {
            why = Why::Stopped;
            break;
        }
        let limits: Vec<(f64, &[f64])> = w.limits.iter().map(|(g, d)| (*g, &d[..])).collect();
        let next = mma.next_many(&x, &w.slope, &limits, &free, PRICE, REACH / sharp.sqrt());
        let change = free.iter().map(|e| (next[*e] - x[*e]).abs()).fold(0.0, f64::max);
        let met = w.limits.iter().all(|g| g.0 < 0.01);
        (steps, since) = (steps + 1, since + 1);
        if !on(&Progress { step: steps, steps: l.steps, compliance: w.compliance, kept: w.value, change, solves: w.solves }) {
            why = Why::Stopped;
            break;
        }
        had.push(w.value);
        let steady = met && had.len() > 5 && (had[had.len() - 6] / w.value - 1.0).abs() < 5e-3;
        if sharp < SHARP {
            if since >= stage || since >= 5 && steady {
                // no further than the thinned design can take: a member that falls below the step
                // all at once has no slope left to come back by
                let mut by = SHARPER;
                if l.steps - steps > l.steps / 3 {
                    let now = thinned(&mut m, &x, sharp, stop)?;
                    while by > 1.05 && !stop.load(Relaxed) && thinned(&mut m, &x, sharp * by, stop)?.iter().zip(&now).any(|(a, b)| *a > WORSE * b) {
                        by = by.sqrt();
                    }
                }
                (sharp, since) = ((sharp * by).min(SHARP), 0);
                mma.forget();
                had.clear();
            }
        } else if steady || since >= wait || steps == l.steps {
            // the finished shape as it is now, in an ordinary study
            let found = check(p, l, &m, &x, sharp, origin, &whole, &still, steps)?;
            // in the order of `fresh`: the stresses, then each case's movements
            let stress: Vec<f64> = found.checked.iter().map(|c| c.stress / allowed).chain(found.checked.iter().flat_map(|c| c.still.iter().zip(&still).map(|(a, s)| a / s.most))).collect();
            let holds = found.holds;
            let lighter = best.as_ref().is_none_or(|b| (holds, -found.mass) > (b.holds, -b.mass));
            if lighter {
                best = Some(found);
            }
            round += 1;
            let worst = stress.iter().copied().fold(0.0, f64::max);
            // one that misses goes on as long as there are steps
            if holds && worst > 0.97 || round >= ROUNDS && best.as_ref().is_some_and(|b| b.holds) {
                why = Why::Settled;
                break;
            }
            fresh.iter_mut().zip(&stress).for_each(|(f, s)| *f *= (s / 0.985).clamp(0.8, 1.25));
            if !holds && l.steps - steps >= 3 * stage.max(5) + wait {
                // full and empty cells hardly change any more: soften it, or what is missing
                // where the stress is highest gets added everywhere else
                sharp = SOFTER;
                mma.forget();
            }
            since = 0;
            had.clear();
        }
        x = next;
    }
    let mut out = match best {
        Some(b) => b,
        None => check(p, l, &m, &x, sharp, origin, &whole, &still, steps)?,
    };
    (out.outcome.why, out.outcome.steps, out.cramped) = (why, steps, cramped);
    Ok(out)
}

fn check(p: &Problem, l: &Light, m: &Model, x: &[f64], sharp: f64, origin: DVec3, whole: &[f64], still: &[Still], steps: usize) -> Result<Lightest, String> {
    let soft = m.soft(x);
    let (density, _) = m.density(&soft, sharp, EVEN);
    let solid: Vec<bool> = density.iter().map(|d| *d >= 0.5).collect();
    let count = solid.iter().filter(|s| **s).count() as f64;
    let mut o = Outcome {
        origin,
        cell: p.cell,
        dims: m.dims,
        kept: count / m.room as f64,
        grey: density.iter().map(|d| 4.0 * d * (1.0 - d)).sum::<f64>() / m.room as f64,
        pieces: pieces(&solid, m.dims).1,
        density,
        solid,
        kept_cells: m.cells.iter().map(|c| *c == Cell::Kept).collect(),
        part: m.part.clone(),
        plate: l.making.plate,
        compliance: vec![],
        whole: whole.to_vec(),
        steps,
        why: Why::StepLimit,
    };
    let shape = o.shape();
    let mut checked = Vec::new();
    let mut mass = count * p.cell.powi(3) * p.material.density / 1000.0;
    for c in &p.cases {
        let mut study = construct_fea::Study::new(p.material, p.cell);
        (study.fixed, study.sliding, study.loads) = (c.fixed.clone(), c.sliding.clone(), c.loads.clone());
        // a shape in pieces cannot be studied: that is a design that does not carry
        let Ok(r) = construct_fea::solve(&shape, &study) else {
            checked.push(Checked { name: c.name.clone(), stress: f64::INFINITY, movement: f64::INFINITY, safety: 0.0, still: vec![f64::INFINITY; still.len()] });
            continue;
        };
        mass = r.mass_g;
        let far = |s: &Still| s.nodes.iter().filter_map(|n| r.nodes.iter().position(|q| q == n)).map(|i| r.displacement[i].length()).fold(0.0, f64::max);
        checked.push(Checked { name: c.name.clone(), stress: r.max_von_mises, movement: r.max_displacement, safety: p.material.yield_strength / r.max_von_mises, still: still.iter().map(far).collect() });
    }
    o.compliance = vec![];
    let holds = checked.iter().all(|c| c.safety >= l.safety && c.still.iter().zip(still).all(|(a, s)| *a <= s.most));
    Ok(Lightest { outcome: o, mass, checked, cramped: false, holds })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::*;

    /// 10,000 N along x between two 20 × 20 plates 50 mm apart, outside to outside, safety 2.
    pub fn tie(cell: f64) -> Problem {
        let size = v(50.0, 20.0, 20.0);
        let mut p = arm(size, cell, &[v(10_000.0, 0.0, 0.0)]);
        p.solid = vec![block(DVec3::ZERO, v(5.0, 20.0, 20.0)), block(v(45.0, 0.0, 0.0), size)];
        p
    }

    /// Allowed are 125 MPa, so 10,000 N need 80 mm² all the way: with less anywhere the design or
    /// its check would be wrong. How far above that the middle may be is `most`.
    fn tie_holds(cell: f64, steps: usize, most: f64) {
        let p = tie(cell);
        let l = Light { safety: 2.0, still: vec![], making: Making::default(), member: 4.0, steps, threads: 8 };
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        let o = &r.outcome;
        let nx = o.dims[0];
        let areas: Vec<f64> = (0..nx).map(|i| (0..o.solid.len()).filter(|e| e % nx == i && o.solid[*e]).count() as f64 * cell * cell).collect();
        let least = areas.iter().copied().fold(f64::INFINITY, f64::min);
        println!("{cell} mm: {:?} after {}, {:.2} g, {:?}, least area {least} mm², middle {}", o.why, o.steps, r.mass, r.checked, areas[nx / 2]);
        assert!(r.holds && r.checked[0].stress <= 125.0, "{:?}", r.checked);
        assert!(least >= 80.0, "{areas:?}");
        assert!(areas[nx / 2] <= most, "{areas:?}");
        // the mass is that of the cells
        assert!((r.mass - areas.iter().sum::<f64>() * cell * 7.85e-3).abs() < 1e-9 * r.mass, "{}", r.mass);
    }

    #[test]
    fn a_tie_is_as_thick_as_its_stress_asks() {
        tie_holds(2.5, 120, 125.0);
    }

    #[test]
    #[ignore = "a minute optimised"]
    fn a_tie_at_2_and_1_mm() {
        tie_holds(2.0, 300, 100.0);
        // 116 mm² where a design that misses is not softened before it goes on
        tie_holds(1.0, 300, 110.0);
    }

    #[test]
    fn a_shape_that_cannot_hold_is_not_said_to() {
        // the plates themselves see 25 MPa: at safety 12 nothing in this room is strong enough
        let r = lightest(&tie(2.5), &Light { safety: 12.0, still: vec![], making: Making::default(), member: 5.0, steps: 30, threads: 0 }, &AtomicBool::new(false), &mut |_| true).unwrap();
        assert!(!r.holds && r.checked[0].safety < 12.0, "{:?}", r.checked);
        let no = |l: Light| lightest(&tie(2.5), &l, &AtomicBool::new(false), &mut |_| true).unwrap_err();
        assert!(no(Light { safety: 0.0, still: vec![], making: Making::default(), member: 5.0, steps: 5, threads: 0 }).contains("safety factor"));
        assert!(no(Light { safety: f64::NAN, still: vec![], making: Making::default(), member: 5.0, steps: 5, threads: 0 }).contains("safety factor"));
    }

    /// Between the plates 40 mm of tie stretch by F·40/(E·A): for 0.0125 mm A is 160 mm², twice
    /// what the stress asks. What the plates give comes on top, so it has to be more.
    #[test]
    fn a_limit_on_movement_rules_where_it_is_the_tighter() {
        let mut p = tie(2.5);
        p.cases[0].loads = vec![Load::Force { patch: flat(v(50.0, 0.0, 0.0), v(50.0, 20.0, 20.0)), force: v(10_000.0, 0.0, 0.0) }];
        let end = flat(v(50.0, 0.0, 0.0), v(50.0, 20.0, 20.0));
        let l = Light { safety: 2.0, still: vec![(end.clone(), 0.0125)], making: Making::default(), member: 5.0, steps: 120, threads: 0 };
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        let o = &r.outcome;
        let middle = (0..o.solid.len()).filter(|e| e % 20 == 10 && o.solid[*e]).count() as f64 * 6.25;
        println!("{:?} {} {:?} middle {middle} mm²", o.why, o.steps, r.checked);
        assert!(r.holds && r.checked[0].still[0] <= 0.0125, "{:?}", r.checked);
        assert!((160.0..260.0).contains(&middle), "{middle}");
        // the full block stretches 10,000 · 50 / (200,000 · 400) = 0.00625 mm
        let e = lightest(&p, &Light { still: vec![(end, 0.005)], ..l }, &AtomicBool::new(false), &mut |_| true).unwrap_err();
        assert!(e.contains("already moves 0.006"), "{e}");
    }

    /// A plate 4 mm thick on a wall at x = 0, F = 2,000 N down along the wall at x = 40.
    pub fn bracket(cell: f64) -> Problem {
        let (size, h) = (v(44.0, 4.0, 100.0), 40.0);
        let mut p = arm(size, cell, &[v(0.0, 0.0, -2000.0)]);
        p.solid = vec![block(v(h - 4.0, 0.0, 46.0), v(h + 4.0, 4.0, 54.0))];
        p.cases[0].loads = vec![Load::Force { patch: flat(v(h + 4.0, 0.0, 46.0), v(h + 4.0, 4.0, 54.0)), force: v(0.0, 0.0, -2000.0) }];
        p
    }

    /// Two bars from the wall to the load and nothing else. In theory, with the wall free and bars
    /// thin, they stand at 45° and take 2·F·h/σ = 2 · 2,000 · 40/125 = 1,280 mm³.
    #[test]
    #[ignore = "half a minute optimised"]
    fn a_bracket_is_two_bars() {
        for (cell, member) in [(2.0, 4.0), (1.0, 4.0), (1.0, 3.0)] {
            let making = Making { plate: Some(1), ..Making::default() };
            let l = Light { safety: 2.0, still: vec![], making, member, steps: 200, threads: 8 };
            let r = lightest(&bracket(cell), &l, &AtomicBool::new(false), &mut |_| true).unwrap();
            let o = &r.outcome;
            let [nx, _, nz] = o.dims;
            // in each column clear of the wall and the pad, the runs of solid cells going up
            let runs: Vec<Vec<(f64, f64)>> = ((12.0 / cell) as usize..(28.0 / cell) as usize)
                .map(|i| {
                    let mut runs: Vec<(f64, f64)> = vec![];
                    for k in (0..nz).filter(|k| o.solid[k * o.dims[1] * nx + i]) {
                        match runs.last_mut() {
                            Some(r) if r.1 == k as f64 * cell => r.1 += cell,
                            _ => runs.push((k as f64 * cell, (k + 1) as f64 * cell)),
                        }
                    }
                    runs
                })
                .collect();
            assert!(runs.iter().all(|r| r.len() == 2), "{runs:?}");
            let lean = |b: usize| {
                let mid = |r: &Vec<(f64, f64)>| (r[b].0 + r[b].1) / 2.0;
                ((mid(&runs[runs.len() - 1]) - mid(&runs[0])) / ((runs.len() - 1) as f64 * cell)).atan().to_degrees()
            };
            let volume = r.mass / 7.85e-3;
            println!("cell {cell} member {member}: {:?} {} {:.1} MPa {:.2} g {volume:.0} mm³, bars at {:.1}° and {:.1}°, thinnest {}", o.why, o.steps, r.checked[0].stress, r.mass, lean(0), lean(1), o.thinnest(member));
            assert!(r.holds && !r.cramped && volume > 1280.0 && o.thinnest(member) >= member - cell);
            assert!((30.0..50.0).contains(&lean(0)) && (30.0..50.0).contains(&-lean(1)), "{} {}", lean(0), lean(1));
        }
    }

    /// Without a lower aim after the check this one ends at 126.1 MPa.
    #[test]
    fn a_shape_that_misses_is_corrected() {
        let p = arm(v(32.0, 10.0, 20.0), 2.0, &[v(0.0, 500.0, -1500.0)]);
        let l = Light { safety: 2.0, still: vec![], making: Making::default(), member: 4.0, steps: 100, threads: 0 };
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        assert!(r.holds && r.checked[0].stress <= 125.0, "{:?}", r.checked);
    }

    #[test]
    fn a_room_as_thin_as_its_members_is_called_cramped() {
        for (thick, cramped) in [(4.0, true), (12.0, false)] {
            let p = arm(v(30.0, thick, 24.0), 2.0, &[v(0.0, 0.0, -300.0)]);
            let l = Light { safety: 2.0, still: vec![], making: Making::default(), member: 4.0, steps: 12, threads: 0 };
            assert_eq!(lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap().cramped, cramped, "{thick}");
        }
    }

    /// 50 N are next to nothing for the block: it still has to hold together, with members of their size.
    #[test]
    fn a_small_load_still_gets_whole_members() {
        for (size, force) in [(v(24.0, 10.0, 16.0), 50.0)] {
            let l = Light { safety: 2.0, still: vec![], making: Making::default(), member: 3.0, steps: 40, threads: 0 };
            let r = lightest(&arm(size, 1.0, &[v(0.0, 0.0, -force)]), &l, &AtomicBool::new(false), &mut |_| true).unwrap();
            let o = &r.outcome;
            println!("{size} {force} N: thinnest {}, {:.2} g {:.0} MPa pieces {} {:?} {}", o.thinnest(3.0), r.mass, r.checked[0].stress, o.pieces, o.why, o.steps);
            assert!(r.holds && o.pieces == 1 && o.thinnest(3.0) >= 2.25, "{:?} {}", r.checked, o.thinnest(3.0));
        }
    }
}
