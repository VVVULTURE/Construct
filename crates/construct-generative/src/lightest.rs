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
    /// The same for all of the part in a closed mesh; they come after the others.
    pub still_in: Vec<(TriMesh, f64)>,
    /// The lowest natural frequency (Hz) on the supports of every case is to be this or more.
    pub above: Option<f64>,
    /// How it will be made, and what has to be alike.
    pub making: Making,
    /// See [`Settings::member`].
    pub member: f64,
    /// The largest thickness (mm), beside what has to stay: no ball of this diameter is all solid.
    pub thickest: Option<f64>,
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
    /// How far each of [`Light::still`], then each of [`Light::still_in`], moves (mm).
    pub still: Vec<f64>,
    /// The lowest natural frequency (Hz), where [`Light::above`] asks for one.
    pub frequency: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Lightest {
    pub outcome: Outcome,
    /// Of the finished shape (g).
    pub mass: f64,
    /// One for each case.
    pub checked: Vec<Checked>,
    /// The room is hardly thicker than a member in places it needs, so members there come out much
    /// heavier than the limits ask: smaller members help, or [`Making::plate`] if it is one.
    pub cramped: bool,
    /// Cells in places thicker than [`Light::thickest`]; 0 where nothing was asked.
    pub too_thick: usize,
    /// Empty cells no tool gets to: in regions that have to be empty.
    pub unreached: usize,
    /// It is in more pieces than its room: something that stays, or a place, is not joined.
    pub apart: bool,
    /// Whether every case keeps the safety asked for, no place moves too far and it is one piece.
    pub holds: bool,
}

/// How many times the whole part's compliance the thinned design's may be. A small load is content
/// with next to nothing spread everywhere, which leaves no member when the design gets sharp.
const FLOOR: f64 = 100.0;
/// How much worse one step may make a limit before it is taken back.
const JUMP: f64 = 0.5;
/// How sharp a design that missed a limit goes on.
const SOFTER: f64 = 8.0;
/// How many times as soft thinning may make the whole part before its room is called cramped.
const CRAMPED: f64 = 4.0;
/// The same for cases that only keep the design together.
const TOGETHER: f64 = 1000.0;
/// The same for a printed design as it comes out.
const PRINTED: f64 = 30.0;
/// Where the step of a design is put that is made thicker, lower and lower in the filtered field.
const THICKER: [f64; 7] = [0.46, 0.42, 0.38, 0.34, 0.3, 0.25, 0.2];
/// How exactly the loads and the pulls of the limits are solved on the way. The finished shape's
/// study is as exact as any.
const CARRY: f64 = 1e-4;
const ANSWER: f64 = 1e-3;
const ROUGH: f64 = 1e-2;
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
    if l.still.iter().any(|(p, _)| p.is_empty()) || l.still.iter().map(|s| s.1).chain(l.still_in.iter().map(|s| s.1)).any(|most| !(most.is_finite() && most > 0.0)) {
        return Err("a limit on movement needs a place and a distance above 0".into());
    }
    if let Some(t) = l.thickest
        && !(t.is_finite() && t >= 1.5 * l.member)
    {
        return Err(format!("the largest thickness has to be at least one and a half times the smallest member: {} mm", 1.5 * l.member));
    }
    if let Some(f) = l.above {
        if !(f.is_finite() && f > 0.0) {
            return Err("the lowest natural frequency must be more than 0 Hz".into());
        }
        if !(p.material.density > 0.0) {
            return Err("the material needs a density for its natural frequencies".into());
        }
    }
    let pool = rayon::ThreadPoolBuilder::new().num_threads(l.threads).build().map_err(|e| format!("no threads to work on: {e}"))?;
    pool.install(|| run(p, l, stop, on))
}

fn middle_of(m: &TriMesh) -> DVec3 {
    let at = |f: fn(f64, f64) -> f64, or: f64| DVec3::from_array([0, 1, 2].map(|a| m.positions.iter().map(|p| f64::from(p[a])).fold(or, f)));
    (at(f64::min, f64::INFINITY) + at(f64::max, f64::NEG_INFINITY)) / 2.0
}

/// A place that may only move so far.
struct Still {
    nodes: Vec<[usize; 3]>,
    most: f64,
}

/// The frequency asked for, the mass of a full cell (t), and for each set of supports a case on it
/// with its last mode shapes.
struct Above {
    asked: f64,
    cell_mass: f64,
    on: Vec<(usize, swing::Swing)>,
}

struct Round {
    value: f64,
    slope: Vec<f64>,
    limits: Vec<(f64, Vec<f64>)>,
    compliance: Vec<f64>,
    solves: usize,
}

/// Only the first `real` cases have limits of their own, the others only have to be carried. `aim` is
/// what the gathered stress of each case is multiplied with.
fn look(m: &mut Model, x: &[f64], sharp: f64, allowed: f64, aim: &mut [f64], fresh: &[f64], still: &[Still], above: &mut Option<Above>, within: Option<&Filter>, whole: &[f64], real: usize, stop: &AtomicBool) -> Result<Round, String> {
    let soft = m.soft(x);
    let room = m.room as f64;
    let stiff = |m: &Model, d: &[f64]| -> (Vec<f64>, Vec<f64>) { d.iter().zip(&m.cells).map(|(v, c)| if *c == Cell::Off { (0.0, 0.0) } else { stiffness(*v) }).unzip() };
    let mut limits = Vec::new();

    let made = m.shaped(&soft, sharp, false);
    let even = &made.density;
    let (scale, scale_slope) = stiff(m, even);
    let (compliance, mut solves) = m.carry(&scale, even, CARRY, stop)?;
    let worth: Vec<Vec<f64>> = if m.printed() { (0..m.cases.len()).map(|n| m.worth_of(n, &scale_slope)).collect() } else { vec![] };
    let kept: Vec<Vec<f64>> = m.cases.iter().map(|c| c.moved.clone()).collect();
    for n in 0..real {
        let s = m.stresses(n, even, &scale_slope, allowed, ANSWER, stop)?;
        if s.value > 0.0 {
            // the gathered figure is somewhat above the largest stress: held to that, bit by bit
            aim[n] = 0.5 * aim[n] + 0.5 * s.most / s.value;
        }
        let by = aim[n] * fresh[n];
        limits.push((by * s.value - 1.0, m.unshaped(&made, &s.slope.iter().map(|v| v * by).collect::<Vec<_>>())));
        for (q, place) in still.iter().enumerate() {
            let i = m.cases.len() + n * still.len() + q;
            let s = m.movements(n, &place.nodes, even, &scale_slope, place.most, ANSWER, stop)?;
            if s.value > 0.0 {
                aim[i] = 0.5 * aim[i] + 0.5 * s.most / s.value;
            }
            let by = aim[i] * fresh[i];
            limits.push((by * s.value - 1.0, m.unshaped(&made, &s.slope.iter().map(|v| v * by).collect::<Vec<_>>())));
        }
    }
    if let Some(above) = above {
        for (q, (n, from)) in above.on.iter_mut().enumerate() {
            let i = m.cases.len() * (1 + still.len()) + q;
            let s = m.swing(*n, from, even, &scale_slope, above.cell_mass, above.asked, 1e-5, stop)?;
            if s.value > 0.0 {
                aim[i] = 0.5 * aim[i] + 0.5 * s.most / s.value;
            }
            let by = aim[i] * fresh[i];
            limits.push((by * s.value - 1.0, m.unshaped(&made, &s.slope.iter().map(|v| v * by).collect::<Vec<_>>())));
        }
    }
    if let Some(room) = within {
        let s = m.thickness(room, even);
        let i = aim.len() - 1;
        if s.value > 0.0 {
            aim[i] = 0.5 * aim[i] + 0.5 * s.most / s.value;
        }
        let by = aim[i] * fresh[i];
        limits.push((by * s.value - 1.0, m.unshaped(&made, &s.slope.iter().map(|v| v * by).collect::<Vec<_>>())));
    }
    let thin = m.shaped(&soft, sharp, true);
    let (scale, scale_slope) = stiff(m, &thin.density);
    m.cases.iter_mut().filter(|c| !c.thinned.is_empty()).for_each(|c| c.moved.clone_from(&c.thinned));
    let (thinned, more) = m.carry(&scale, &thin.density, CARRY, stop)?;
    solves += more;
    for n in 0..m.cases.len() {
        let a = m.unshaped(&thin, &m.worth_of(n, &scale_slope).iter().map(|v| v / thinned[n]).collect::<Vec<_>>());
        let floor = if n < real { FLOOR } else { TOGETHER };
        limits.push(((thinned[n] / whole[n] / floor).ln(), a));
        if m.printed() {
            // the thinned one is not printed, so it says nothing about what has fallen off
            limits.push(((compliance[n] / whole[n] / PRINTED).ln(), m.unshaped(&made, &worth[n].iter().map(|v| v / compliance[n]).collect::<Vec<_>>())));
        }
    }
    m.cases.iter_mut().zip(kept).for_each(|(c, u)| c.thinned = std::mem::replace(&mut c.moved, u));
    let slope = m.unshaped(&made, &vec![1.0 / room; x.len()]);
    Ok(Round { value: even.iter().sum::<f64>() / room, slope, limits, compliance, solves })
}

/// The compliances of the thinned design.
fn thinned(m: &mut Model, x: &[f64], sharp: f64, stop: &AtomicBool) -> Result<Vec<f64>, String> {
    let thin = m.shaped(&m.soft(x), sharp, true).density;
    let scale: Vec<f64> = thin.iter().zip(&m.cells).map(|(v, c)| if *c == Cell::Off { 0.0 } else { stiffness(*v).0 }).collect();
    // from its own last movements, and roughly: it only has to tell a third more from less. What
    // the cases have stays as it was
    let kept: Vec<Vec<f64>> = m.cases.iter().map(|c| c.moved.clone()).collect();
    m.cases.iter_mut().filter(|c| !c.thinned.is_empty()).for_each(|c| c.moved.clone_from(&c.thinned));
    let out = m.carry(&scale, &thin, ROUGH, stop);
    m.cases.iter_mut().zip(kept).for_each(|(c, u)| c.moved = u);
    Ok(out?.0)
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
    // the nodes a support on each place would hold; what they are on has to be there
    let spots: Vec<(SlidingSupport, f64)> = l.still.iter().map(|(p, most)| (SlidingSupport::new(p.clone(), true, true, true), *most)).chain(l.still_in.iter().map(|(b, most)| (SlidingSupport::within(b.clone(), HOLD_ALL), *most))).collect();
    let places: Vec<Vec<u8>> = spots.iter().map(|(s, _)| Ok(construct_fea::grid_case(&p.part, &p.material, p.cell, &[], std::slice::from_ref(s), &[])?.hold)).collect::<Result<_, String>>()?;
    // a place nothing pulls at would be left loose, and then its limit says nothing: it gets a
    // small pull of its own, so that something joins it to what is held
    let mut all = p.clone();
    all.cases.extend(p.together.iter().cloned());
    if !places.is_empty() {
        let grids = p.cases.iter().map(|c| construct_fea::grid_case(&p.part, &p.material, p.cell, &c.fixed, &c.sliding, &c.loads)).collect::<Result<Vec<_>, _>>()?;
        for ((spot, _), hold) in spots.iter().zip(&places) {
            if !grids.is_empty() && !grids.iter().any(|g| (0..hold.len()).any(|n| hold[n] != 0 && (g.hold[n] != 0 || g.force[n] != DVec3::ZERO))) {
                let most = grids.iter().map(|g| g.force.iter().map(|f| f.length()).sum::<f64>()).fold(0.0, f64::max);
                let force = DVec3::splat(if most > 0.0 { 0.01 * most } else { 1.0 });
                let loads = vec![match &spot.body {
                    Some(body) => Load::Within { body: body.clone(), force, at: middle_of(body), moment: DVec3::ZERO },
                    None => Load::Force { patch: spot.patch.clone(), force },
                }];
                all.cases.push(Case { name: "to hold on to a place with a limit".into(), loads, ..p.cases[0].clone() });
            }
        }
    }
    let (mut m, origin) = Model::with(&all, &s, &places)?;
    let kept = Arc::new(m.cells.iter().map(|c| *c == Cell::Kept).collect::<Vec<bool>>());
    m.make(&l.making, p.cell)?;
    let allowed = p.material.yield_strength / l.safety;
    let free: Vec<usize> = (0..m.design.len()).filter(|e| m.design[*e]).collect();
    let whole = {
        let all: Vec<f64> = m.cells.iter().map(|c| (*c != Cell::Off) as u8 as f64).collect();
        m.carry(&all, &all, 1e-6, stop)?.0
    };
    let mut still = Vec::new();
    for (hold, (_, most)) in places.iter().zip(&spots) {
        let nodes: Vec<[usize; 3]> = all_nodes(m.dims).zip(hold).filter(|(_, h)| **h != 0).map(|(n, _)| n).collect();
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
    let mut above = l.above.map(|asked| {
        let on = (0..m.cases.len()).filter(|n| (0..*n).all(|q| m.cases[q].solver != m.cases[*n].solver)).map(|n| (n, swing::Swing::default())).collect();
        Above { asked, cell_mass: p.material.density * 1e-9 * p.cell.powi(3), on }
    });
    let room = l.thickest.map(|t| Filter::ball(m.dims, t / 2.0 / p.cell));
    let count = m.cases.len() * (1 + still.len()) + above.as_ref().map_or(0, |a| a.on.len()) + room.is_some() as usize;
    let (mut aim, mut fresh) = (vec![1.0; count], vec![1.0; count]);
    let (mut sharp, mut steps, mut since) = (1.0f64, 0, 0);
    let mut had: Vec<f64> = vec![];
    let mut best: Option<Lightest> = None;
    // the design a step ago with how far it was over its limits, and how much of a full step to go
    let (mut before, mut reach): (Option<(Vec<f64>, f64)>, f64) = (None, 1.0);
    let mut round = 0;
    let mut why = Why::StepLimit;
    // half of the steps at most to come to full and empty, the rest for checking and correcting
    let stage = (l.steps / (2 * SHARP.log2() as usize)).clamp(3, 25);
    let mut pause = stage;
    let mut lately = SHARPER;
    let wait = (l.steps / 10).clamp(6, 40);
    while steps < l.steps {
        let w = match look(&mut m, &x, sharp, allowed, &mut aim, &fresh, &still, &mut above, room.as_ref(), &whole, p.cases.len(), stop) {
            Ok(w) => Some(w),
            // a design in pieces can be more than the solver takes
            Err(_) if before.is_some() => None,
            Err(e) => return Err(e),
        };
        if stop.load(Relaxed) {
            why = Why::Stopped;
            break;
        }
        // a step that breaks something: back, and shorter ones from there
        let worst = w.as_ref().map_or(f64::INFINITY, |w| w.limits.iter().map(|l| l.0).fold(0.0, f64::max));
        if let Some((at, was)) = before.take()
            && worst > was + JUMP
        {
            x = at;
            reach *= 0.5;
            (steps, since) = (steps + 1, since + 1);
            mma.forget();
            if reach < 1e-3 {
                reach = 1.0;
            }
            continue;
        }
        let Some(w) = w else { return Err("the solver did not converge; try a larger cell size".into()) };
        reach = (reach * 1.1).min(1.0);
        let limits: Vec<(f64, &[f64])> = w.limits.iter().map(|(g, d)| (*g, &d[..])).collect();
        let next = mma.next_many(&x, &w.slope, &limits, &free, PRICE, reach * REACH / sharp.sqrt());
        let change = free.iter().map(|e| (next[*e] - x[*e]).abs()).fold(0.0, f64::max);
        let met = w.limits.iter().all(|g| g.0 < 0.01);
        (steps, since) = (steps + 1, since + 1);
        let now = m.shaped_at(&m.soft(&x), sharp, EVEN, false).density;
        if !on(&Progress { step: steps, steps: l.steps, compliance: w.compliance[..p.cases.len()].to_vec(), kept: w.value, change, solves: w.solves, look: Look::new(&m, origin, p.cell, &now, &kept) }) {
            why = Why::Stopped;
            break;
        }
        had.push(w.value);
        let steady = met && had.len() > 5 && (had[had.len() - 6] / w.value - 1.0).abs() < 5e-3;
        before = Some((x.clone(), worst));
        if sharp < SHARP {
            if since >= pause || since >= pause.min(5) && steady {
                // no further than the thinned design can take: a member that falls below the step
                // all at once has no slope left to come back by
                let mut by = (lately * lately).clamp(1.1, SHARPER);
                if l.steps - steps > l.steps / 4 {
                    let now = thinned(&mut m, &x, sharp, stop)?;
                    while by > 1.05 && !stop.load(Relaxed) && thinned(&mut m, &x, sharp * by, stop).map_or(true, |t| t.iter().zip(&now).any(|(a, b)| *a > WORSE * b)) {
                        by = by.sqrt();
                    }
                }
                // a small step needs a short rest, so that all of them fit
                lately = by;
                pause = ((stage as f64 * by.log2()).round() as usize).max(2);
                (sharp, since, before) = ((sharp * by).min(SHARP), 0, None);
                mma.forget();
                had.clear();
            }
        } else if steady || since >= wait || steps == l.steps {
            // the finished shape as it is now, in an ordinary study
            let found = check(p, l, &m, &x, sharp, (EVEN, 0.5), origin, &whole, &still, steps)?;
            // in the order of `fresh`: the stresses, each case's movements, the frequencies, the thickness
            let mut stress = vec![0.0; count];
            for (n, c) in found.checked.iter().enumerate() {
                stress[n] = c.stress / allowed;
                c.still.iter().zip(&still).enumerate().for_each(|(q, (a, s))| stress[m.cases.len() + n * still.len() + q] = a / s.most);
            }
            let first = m.cases.len() * (1 + still.len());
            if let Some(a) = &above {
                a.on.iter().enumerate().for_each(|(q, (n, _))| stress[first + q] = (a.asked / found.checked[*n].frequency.unwrap_or(0.0).max(0.1 * a.asked)).powi(2));
            }
            if room.is_some() {
                stress[count - 1] = if found.too_thick > 0 { 1.03 } else { 0.985 };
            }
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
            before = None;
            fresh.iter_mut().zip(&stress).for_each(|(f, s)| *f *= (s / 0.985).clamp(0.8, 1.25));
            if !holds && l.steps - steps >= 3 * stage.max(5) + wait {
                // full and empty cells hardly change any more: soften it, or what is missing
                // where the stress is highest gets added everywhere else
                (sharp, before) = (sharp.min(SOFTER), None);
                mma.forget();
            }
            since = 0;
            had.clear();
        }
        x = next;
    }
    let mut out = match best {
        Some(b) => b,
        None if why == Why::Stopped => return Err(construct_fea::STOPPED.into()),
        None => check(p, l, &m, &x, sharp, (EVEN, 0.5), origin, &whole, &still, steps)?,
    };
    if !out.holds && why == Why::StepLimit {
        // out of steps with cells still half full: counting more of them as full may do, and if
        // not, all of it a little thicker
        let fuller = [0.4, 0.3, 0.2, 0.1].map(|full| (EVEN, full)).into_iter().chain(THICKER.map(|at| (at, 0.5)));
        for (at, full) in fuller {
            let more = check(p, l, &m, &x, sharp, (at, full), origin, &whole, &still, steps)?;
            if more.holds {
                out = more;
                break;
            }
        }
    }
    out.outcome.whole.truncate(p.cases.len());
    (out.outcome.why, out.outcome.steps, out.cramped) = (why, steps, cramped);
    Ok(out)
}

/// Where two solid cells meet along an edge only, with nothing beside it, a study lets the edge
/// carry what a real part would break at. Both cells beside it are filled, where they may be.
fn fill_edges(solid: &mut [bool], m: &Model) {
    let n = m.dims;
    let step = [1, n[0], n[0] * n[1]];
    loop {
        let mut more: Vec<usize> = Vec::new();
        for e in 0..solid.len() {
            let at = [e % n[0], e / n[0] % n[1], e / n[0] / n[1]];
            for (a, b) in [(0, 1), (0, 2), (1, 2)] {
                if at[a] + 1 == n[a] || at[b] + 1 == n[b] {
                    continue;
                }
                let four = [e, e + step[a] + step[b], e + step[a], e + step[b]];
                let is = four.map(|q| solid[q]);
                if is == [true, true, false, false] || is == [false, false, true, true] {
                    more.extend(four.iter().filter(|q| !solid[**q] && m.cells[**q] != Cell::Off));
                }
            }
        }
        if more.is_empty() {
            return;
        }
        more.iter().for_each(|e| solid[*e] = true);
    }
}

fn check(p: &Problem, l: &Light, m: &Model, x: &[f64], sharp: f64, (at, full): (f64, f64), origin: DVec3, whole: &[f64], still: &[Still], steps: usize) -> Result<Lightest, String> {
    let soft = m.soft(x);
    let density = m.shaped_at(&soft, sharp, at, false).density;
    let mut solid: Vec<bool> = density.iter().map(|d| *d >= full).collect();
    fill_edges(&mut solid, m);
    if let Some(making::Maker::Mill(mill)) = &m.maker {
        // what no tool reaches stays; that can make new edges, and filling those new pockets
        loop {
            let left: Vec<bool> = mill.leave(&solid).iter().zip(&m.cells).map(|(s, c)| *s && *c != Cell::Off).collect();
            let done = left == solid;
            solid = left;
            fill_edges(&mut solid, m);
            if done {
                break;
            }
        }
    }
    loop {
        // crumbs that hang on nothing that has to stay carry nothing
        let (piece, count) = pieces(&solid, m.dims);
        let mut stays = vec![false; count];
        (0..solid.len()).filter(|e| solid[*e] && m.cells[*e] == Cell::Kept).for_each(|e| stays[piece[e] as usize] = true);
        // a crumb no tool reaches cannot be taken away either
        let milled = l.making.mill.is_some();
        let mut falls: Vec<usize> = (0..solid.len()).filter(|e| solid[*e] && !stays[piece[*e] as usize] && !milled).collect();
        if let Some(b) = l.making.print {
            // nor is there what a printer could not hold; without it more can have nothing beneath
            falls.extend(unheld(&solid, m.dims, b.axis, if b.down { -1 } else { 1 }, b.overhang));
        }
        if falls.is_empty() {
            break;
        }
        falls.iter().for_each(|e| solid[*e] = false);
    }
    let count = solid.iter().filter(|s| **s).count() as f64;
    let mut o = Outcome {
        origin,
        cell: p.cell,
        dims: m.dims,
        kept: count / m.room as f64,
        grey: density.iter().map(|d| 4.0 * d * (1.0 - d)).sum::<f64>() / m.room as f64,
        pieces: pieces(&solid, m.dims).1,
        density,
        field: field_of(&soft, &solid, at),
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
            checked.push(Checked { name: c.name.clone(), stress: f64::INFINITY, movement: f64::INFINITY, safety: 0.0, still: vec![f64::INFINITY; still.len()], frequency: l.above.map(|_| 0.0) });
            continue;
        };
        mass = r.mass_g;
        let frequency = match l.above {
            Some(_) => Some(construct_fea::modes(&shape, &p.material, p.cell, &c.fixed, &c.sliding, 1)?.frequencies[0]),
            None => None,
        };
        // the study's grid begins where the shape does, which may be further in than the room; a
        // place that is not there at all holds nothing still
        let off = ((r.origin - origin) / p.cell).round();
        let at: std::collections::HashMap<[i64; 3], usize> = r.nodes.iter().enumerate().map(|(i, n)| ([0, 1, 2].map(|a| n[a] as i64 + off[a] as i64), i)).collect();
        let far = |s: &Still| s.nodes.iter().filter_map(|n| at.get(&n.map(|v| v as i64))).map(|i| r.displacement[*i].length()).reduce(f64::max).unwrap_or(f64::INFINITY);
        checked.push(Checked { name: c.name.clone(), stress: r.max_von_mises, movement: r.max_displacement, safety: p.material.yield_strength / r.max_von_mises, still: still.iter().map(far).collect(), frequency });
    }
    o.compliance = vec![];
    let too_thick = l.thickest.map_or(0, |t| o.thicker_than(t).len());
    let unreached = l.making.mill.as_ref().map_or(0, |t| unreached(&o.solid, &o.part, o.dims, &t.sides, t.radius / p.cell).len());
    let apart = o.pieces > pieces(&m.cells.iter().map(|c| *c != Cell::Off).collect::<Vec<_>>(), m.dims).1;
    let holds = !apart && too_thick == 0 && unreached == 0 && checked.iter().all(|c| c.safety >= l.safety && c.still.iter().zip(still).all(|(a, s)| *a <= s.most) && l.above.is_none_or(|f| c.frequency.is_some_and(|c| c >= f)));
    Ok(Lightest { outcome: o, mass, checked, cramped: false, too_thick, unreached, apart, holds })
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
        let l = Light { safety: 2.0, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 4.0, thickest: None, steps, threads: 8 };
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
        let r = lightest(&tie(2.5), &Light { safety: 12.0, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 5.0, thickest: None, steps: 30, threads: 0 }, &AtomicBool::new(false), &mut |_| true).unwrap();
        assert!(!r.holds && r.checked[0].safety < 12.0, "{:?}", r.checked);
        let no = |l: Light| lightest(&tie(2.5), &l, &AtomicBool::new(false), &mut |_| true).unwrap_err();
        assert!(no(Light { safety: 0.0, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 5.0, thickest: None, steps: 5, threads: 0 }).contains("safety factor"));
        assert!(no(Light { safety: f64::NAN, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 5.0, thickest: None, steps: 5, threads: 0 }).contains("safety factor"));
    }

    /// Between the plates 40 mm of tie stretch by F·40/(E·A): for 0.0125 mm A is 160 mm², twice
    /// what the stress asks. What the plates give comes on top, so it has to be more.
    #[test]
    fn a_limit_on_movement_rules_where_it_is_the_tighter() {
        let mut p = tie(2.5);
        p.cases[0].loads = vec![Load::Force { patch: flat(v(50.0, 0.0, 0.0), v(50.0, 20.0, 20.0)), force: v(10_000.0, 0.0, 0.0) }];
        let end = flat(v(50.0, 0.0, 0.0), v(50.0, 20.0, 20.0));
        let l = Light { safety: 2.0, still: vec![(end.clone(), 0.0125)], still_in: vec![], above: None, making: Making::default(), member: 5.0, thickest: None, steps: 120, threads: 0 };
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
            let l = Light { safety: 2.0, still: vec![], still_in: vec![], above: None, making, member, thickest: None, steps: 200, threads: 8 };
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
        let l = Light { safety: 2.0, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 4.0, thickest: None, steps: 100, threads: 0 };
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        assert!(r.holds && r.checked[0].stress <= 125.0, "{:?}", r.checked);
    }

    #[test]
    fn a_room_as_thin_as_its_members_is_called_cramped() {
        for (thick, cramped) in [(4.0, true), (12.0, false)] {
            let p = arm(v(30.0, thick, 24.0), 2.0, &[v(0.0, 0.0, -300.0)]);
            let l = Light { safety: 2.0, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 4.0, thickest: None, steps: 12, threads: 0 };
            assert_eq!(lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap().cramped, cramped, "{thick}");
        }
    }

    /// 50 N are next to nothing for the block: it still has to hold together, with members of their size.
    #[test]
    fn a_small_load_still_gets_whole_members() {
        for (size, force) in [(v(24.0, 10.0, 16.0), 50.0)] {
            let l = Light { safety: 2.0, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 3.0, thickest: None, steps: 40, threads: 0 };
            let r = lightest(&arm(size, 1.0, &[v(0.0, 0.0, -force)]), &l, &AtomicBool::new(false), &mut |_| true).unwrap();
            let o = &r.outcome;
            println!("{size} {force} N: thinnest {}, {:.2} g {:.0} MPa pieces {} {:?} {}", o.thinnest(3.0), r.mass, r.checked[0].stress, o.pieces, o.why, o.steps);
            assert!(r.holds && o.pieces == 1 && o.thinnest(3.0) >= 2.25, "{:?} {}", r.checked, o.thinnest(3.0));
        }
    }

    /// A heavy pull makes one thick bar; where nothing may be thicker than 8 mm it takes several.
    #[test]
    fn nothing_is_thicker_than_asked() {
        let p = arm(v(32.0, 16.0, 24.0), 2.0, &[v(16_000.0, 0.0, 0.0)]);
        let l = Light { safety: 2.0, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 4.0, thickest: Some(8.0), steps: 80, threads: 0 };
        let free = lightest(&p, &Light { thickest: None, ..l.clone() }, &AtomicBool::new(false), &mut |_| true).unwrap();
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        println!("free: {} cells too thick, {:.2} g; asked: {} too thick, {:?} {:.2} g", free.outcome.thicker_than(8.0).len(), free.mass, r.too_thick, r.checked, r.mass);
        assert!(!free.outcome.thicker_than(8.0).is_empty());
        assert!(r.holds && r.outcome.thicker_than(8.0).is_empty(), "{:?} {}", r.checked, r.too_thick);
        assert!(lightest(&p, &Light { thickest: Some(5.0), ..l }, &AtomicBool::new(false), &mut |_| true).unwrap_err().contains("one and a half"));
    }

    /// A full bar 40 long and 8 thick swings at 0.5596 · √(E/ρ · t²/12)/L² = 4,078 Hz by beam
    /// theory, whatever its width. More takes less at its end, so 4,600 Hz are only there for a
    /// design that thins out towards it.
    #[test]
    fn a_frequency_above_the_full_parts_is_reached() {
        let p = arm(v(40.0, 8.0, 12.0), 2.0, &[v(0.0, 0.0, -50.0)]);
        let full = construct_fea::modes(&p.part, &STEEL, 2.0, &p.cases[0].fixed, &[], 1).unwrap().frequencies[0];
        assert!((full / 4078.0 - 1.0).abs() < 0.05, "{full}");
        let l = Light { safety: 2.0, still: vec![], still_in: vec![], above: Some(4600.0), making: Making::default(), member: 4.0, thickest: None, steps: 45, threads: 0 };
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        let on = |x: std::ops::Range<usize>| r.outcome.solid.iter().enumerate().filter(|(e, s)| **s && x.contains(&(e % 20))).count();
        println!("full {full:.0}; {:?} {:.2} g {:?} {}; half by the wall {} end {}", r.checked, r.mass, r.outcome.why, r.outcome.steps, on(0..10), on(10..20));
        assert!(r.holds && r.checked[0].frequency.unwrap() >= 4600.0, "{:?}", r.checked);
        assert!(on(0..10) > on(10..20));
        assert!(lightest(&p, &Light { above: Some(f64::NAN), ..l }, &AtomicBool::new(false), &mut |_| true).unwrap_err().contains("frequency"));
    }

    /// A limit on movement is judged by the place itself, wherever the finished shape begins: here
    /// the lowest 10 of 24 mm stay empty.
    #[test]
    fn a_place_moves_as_far_as_a_study_says() {
        let size = v(30.0, 6.0, 24.0);
        let mut p = arm(size, 1.0, &[v(0.0, 0.0, -300.0)]);
        let end = flat(v(30.0, 0.0, 12.0), v(30.0, 6.0, 16.0));
        p.cases[0].loads = vec![Load::Force { patch: end.clone(), force: v(0.0, 0.0, -300.0) }];
        p.empty = vec![block(v(-1.0, -1.0, -1.0), v(31.0, 7.0, 10.0))];
        let l = Light { safety: 1.5, still: vec![(end, 0.5)], still_in: vec![], above: None, making: Making::default(), member: 3.0, thickest: None, steps: 30, threads: 0 };
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        let mut study = construct_fea::Study::new(p.material, 1.0);
        (study.fixed, study.loads) = (p.cases[0].fixed.clone(), p.cases[0].loads.clone());
        let q = construct_fea::solve(&r.outcome.shape(), &study).unwrap();
        // a support takes the cells' faces up to 0.87 of a cell beside its place
        let far = (0..q.nodes.len()).filter(|n| { let at = q.node_position(*n); at.x > 29.9 && at.z > 10.9 && at.z < 17.1 }).map(|n| q.displacement[n].length()).fold(0.0, f64::max);
        assert!(far > 0.01 && (r.checked[0].still[0] / far - 1.0).abs() < 1e-6, "{} {far}", r.checked[0].still[0]);
        // on what stays empty nothing can be held still
        let low = flat(v(30.0, 0.0, 2.0), v(30.0, 6.0, 6.0));
        let e = lightest(&p, &Light { still: vec![(low, 0.5)], ..l }, &AtomicBool::new(false), &mut |_| true).unwrap_err();
        assert!(e.contains("stays empty"), "{e}");
    }

    /// A place that may only move so far has to be there, if nothing pulls at it either.
    #[test]
    fn a_place_with_a_limit_is_not_designed_away() {
        let mut p = arm(v(30.0, 6.0, 20.0), 1.0, &[v(0.0, 0.0, -300.0)]);
        p.cases[0].loads = vec![Load::Force { patch: flat(v(30.0, 0.0, 0.0), v(30.0, 6.0, 3.0)), force: v(0.0, 0.0, -300.0) }];
        let top = flat(v(24.0, 0.0, 20.0), v(30.0, 6.0, 20.0));
        let l = Light { safety: 1.5, still: vec![(top, 0.2)], still_in: vec![], above: None, making: Making::default(), member: 3.0, thickest: None, steps: 60, threads: 0 };
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        let o = &r.outcome;
        let there = (0..o.solid.len()).filter(|e| o.solid[*e] && e / 180 == 19 && e % 30 >= 24).count();
        println!("{:?} {:.2} g, {} pieces", r.checked, r.mass, o.pieces);
        assert!(there == 36 && r.holds && r.checked[0].still[0] > 0.0 && o.pieces == 1, "{there} {:?} {}", r.checked, o.pieces);
    }

    /// Stopped before any shape was studied there is none to show.
    #[test]
    fn a_stopped_search_says_nothing_about_strength() {
        let p = arm(v(20.0, 6.0, 10.0), 1.0, &[v(0.0, 0.0, -100.0)]);
        let l = Light { safety: 1.5, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 2.0, thickest: None, steps: 60, threads: 0 };
        assert_eq!(lightest(&p, &l, &AtomicBool::new(false), &mut |g| g.step < 3).unwrap_err(), construct_fea::STOPPED);
        assert_eq!(lightest(&p, &l, &AtomicBool::new(true), &mut |_| true).unwrap_err(), construct_fea::STOPPED);
    }
}
