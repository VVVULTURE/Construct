//! The least material that is still strong enough: every stress stays below what is allowed in
//! every load case.
//!
//! The limit is put on the design as it will be. Beside it, the thinned design has to carry the
//! loads at all, however softly, so that members keep their size without every one of them
//! getting heavier. What is reported comes from an ordinary study of the finished shape; while
//! that misses the limit, the optimiser aims lower and goes on.

use super::*;

/// The most a part may weigh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Most {
    Grams(f64),
    /// Of what the room full of material weighs, with all that has to stay (0 to 1).
    Share(f64),
}

impl Light {
    /// The safety factor a part has to have to be said to hold: the one asked for, and 1 where only its weight is: below that it
    /// bends for good.
    pub fn asks(&self) -> f64 {
        if self.weighs.is_some() { 1.0 } else { self.safety }
    }
}

impl Most {
    /// In grams, where the full room weighs so much.
    pub fn grams(self, full: f64) -> f64 {
        match self {
            Most::Grams(g) => g,
            Most::Share(s) => s * full,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    /// The stress may be the yield stress divided by this. Not asked for where [`Light::weighs`] is given.
    pub safety: f64,
    /// The strongest part that weighs no more than this, in the place of the lightest that keeps a safety factor: the
    /// lowest safety factor of all cases is as high as can be. All other limits stay.
    pub weighs: Option<Most>,
    /// With [`Light::weighs`]: only the direct way is gone, which is as good where nobody asks how strong exactly.
    pub once: bool,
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
    /// The highest pull across the layers of a print (MPa), where its strength against that is known. The safety factor is the
    /// lower of both then.
    pub across: Option<f64>,
    /// What the temperature alone, without any load, makes of that stress (MPa), if the case has one.
    pub heat_alone: Option<f64>,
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
    /// The same but for the safety and the weight.
    pub rest: bool,
    /// What it may weigh (g); endless where nothing was asked.
    pub may: f64,
    /// Whether every case keeps the safety asked for, no place moves too far and it is one piece.
    pub holds: bool,
    /// The share of a held or loaded place that is not there, at the one that lacks most, once [`Lightest::only_all_there`] has looked.
    pub missing: f64,
    /// Its figures are those of the finished part, from a study whose elements follow its surface ([`Judge::Surface`](crate::Judge)).
    pub judged: bool,
    /// What the optimiser had then, to go on from.
    pub(crate) at: Vec<f64>,
    /// The figures before cells were put where the stress was too high, if some were.
    pub(crate) before: Option<Vec<Checked>>,
}

impl Lightest {
    /// How many times the stress that is shown a thin member can truly have where it is bent. A cube tells the stress of its
    /// middle, and the outermost of n across a member has its middle (n - 1) / n of the way out to the skin, where the stress is
    /// highest: a bar with 2, 3 and 6 across was found to have 2.1, 1.5 and 1.25 times what it showed.
    pub fn bent(&self, l: &Light) -> f64 {
        let n = (l.member / self.outcome.cell).max(1.5);
        n / (n - 1.0)
    }

    /// What to say of a part that holds by its cubes and might not by its true stress.
    pub fn bent_words(&self, l: &Light) -> Option<String> {
        let (by, safety) = (self.bent(l), self.safety());
        (self.holds && !self.judged && safety.is_finite() && safety / by < l.asks()).then(|| {
            let ask = if l.weighs.is_some() { String::new() } else { format!(", or ask for a safety of {:.1}", l.asks() * by) };
            format!("Its safety is not certain. It is worked out with cubes, about {:.0} across the thinnest member, and where such a member is bent the true stress can be {by:.1} times what they show: a safety of {:.2} in the place of {safety:.2}. Take a finer detail{ask}, and check the finished part in the Strength tab.", l.member / self.outcome.cell, safety / by)
        })
    }

    /// The lowest safety factor of all cases.
    pub fn safety(&self) -> f64 {
        self.checked.iter().map(|c| c.safety).fold(f64::INFINITY, f64::min)
    }

    /// How much of a held or loaded place is not there, at the place that lacks most: a print loses what hangs in the
    /// air. The loads are then on what is left of it.
    fn lost(&self) -> f64 {
        let o = &self.outcome;
        let (place, count) = pieces(&o.kept_cells, o.dims);
        let mut all = vec![(0u32, 0u32); count];
        for e in (0..o.solid.len()).filter(|e| o.kept_cells[*e]) {
            let a = &mut all[place[e] as usize];
            (a.0, a.1) = (a.0 + 1, a.1 + u32::from(!o.solid[e]));
        }
        all.iter().map(|(n, gone)| f64::from(*gone) / f64::from(*n)).fold(0.0, f64::max)
    }

    /// For a part that material was taken from: with much of a held or loaded place gone it does not hold, whatever
    /// its figures say.
    pub fn only_all_there(&mut self) {
        self.missing = self.lost();
        self.holds &= self.missing <= MISSING;
    }

    /// Whether so much of a held or loaded place is gone that the figures are not to be used.
    pub fn too_much_missing(&self) -> bool {
        self.missing > MISSING
    }

    /// What to say of what is missing.
    pub fn missing_words(&self) -> Option<String> {
        let share = (self.missing * 100.0).max(1.0);
        match self.missing {
            0.0 => None,
            _ if self.too_much_missing() => Some(format!("{share:.0} % of a held or loaded place hangs in the air and is missing from this shape: its figures are NOT those of your part. Print it another way up, allow a lower angle, or choose another process")),
            _ => Some(format!("{share:.0} % of a held or loaded place hangs in the air and is missing from this shape: the load is on the rest of it")),
        }
    }
}

/// How much of a held or loaded place may be missing before the answer is no. A choice, not a rule from anywhere: rims
/// that cannot be printed are a few per cent.
const MISSING: f64 = 0.1;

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
/// How strongly the worst case counts before the others, when the strongest part is looked for.
const WORST: i32 = 8;
/// How sharp a design is when its weight has come down to what is asked.
const FALLEN: f64 = 16.0;
/// Rounds of checking the finished shape and aiming better.
const ROUNDS: usize = 6;

pub fn lightest(p: &Problem, l: &Light, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Result<Lightest, String> {
    if let Some(w) = l.weighs {
        let (Most::Grams(v) | Most::Share(v)) = w;
        if !(v.is_finite() && v > 0.0) {
            return Err("the most it may weigh must be more than 0 g".into());
        }
        if matches!(w, Most::Share(s) if s > 1.0) {
            return Err("the most it may weigh is a share of the full room: no more than all of it".into());
        }
        if !(p.material.density > 0.0) {
            return Err("the material needs a density for a limit on the weight".into());
        }
    }
    if l.weighs.is_none() && !(l.safety.is_finite() && l.safety > 0.0) {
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
    pool.install(|| match l.weighs {
        Some(most) if !l.once => strongest(p, l, most, stop, on),
        _ => run(p, l, None, &mut None, stop, on),
    })
}

/// Goes on from a design that was found, with other limits: in half the steps of a new search.
pub fn onward(p: &Problem, l: &Light, from: &Lightest, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Result<Lightest, String> {
    let l = Light { steps: (l.steps / 2).max(1), ..l.clone() };
    let pool = rayon::ThreadPoolBuilder::new().num_threads(l.threads).build().map_err(|e| format!("no threads to work on: {e}"))?;
    pool.install(|| run(p, &l, Some(&from.at), &mut None, stop, on))
}

/// The strongest design seen that weighs no more than it may, with what the optimiser had then.
struct Champion {
    most: Most,
    best: Option<(Lightest, Vec<f64>)>,
}

impl Champion {
    fn see(&mut self, found: &Lightest, full: f64, x: &[f64]) {
        let fits = found.rest && found.mass <= self.most.grams(full) * (1.0 + 1e-9);
        let found = &Lightest { at: x.to_vec(), ..found.clone() };
        if fits && self.best.as_ref().is_none_or(|b| found.safety() > b.0.safety()) {
            self.best = Some((found.clone(), x.to_vec()));
        }
    }
}

/// How often the lightest is looked for with another safety factor, and how often the best goes on from where it is.
const AIMS: usize = 4;
const ONWARD: usize = 4;

/// The strongest for a weight. It is looked for directly first. That way and the one that takes away all a safety factor can
/// spare find different designs, and often the second the better one: so the lightest is looked for as well, for a safety
/// factor that is moved until it weighs what is allowed, and from the best of them all it goes on for as long as that helps.
fn strongest(p: &Problem, l: &Light, most: Most, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Result<Lightest, String> {
    let all = l.steps * (1 + AIMS) + l.steps / 2 * ONWARD;
    let mut done = 0;
    let mut halted = false;
    let mut champion = Some(Champion { most, best: None });
    let mut go = |l: &Light, start: Option<&[f64]>, champion: &mut Option<Champion>, done: &mut usize, halted: &mut bool| {
        let before = *done;
        let r = run(p, l, start, champion, stop, &mut |g| {
            *done = before + g.step;
            let more = on(&Progress { step: before + g.step, steps: all, ..g.clone() });
            *halted |= !more;
            more
        });
        *halted |= stop.load(Relaxed);
        r
    };
    let first = go(l, None, &mut champion, &mut done, &mut halted)?;
    let safety = |c: &Option<Champion>| c.as_ref().and_then(|c| c.best.as_ref()).map(|b| b.0.safety());
    let grams = first.may;
    // the lightest for a safety factor, which is moved until the weight is right
    let (mut low, mut high) = (0.0f64, f64::INFINITY);
    let mut aim = safety(&champion).unwrap_or(first.safety()).clamp(1e-3, 1e6);
    for _ in 0..AIMS {
        if halted || !(high / low > 1.02) {
            break;
        }
        let r = match go(&Light { weighs: None, safety: aim, ..l.clone() }, None, &mut champion, &mut done, &mut halted) {
            Ok(r) => r,
            Err(_) if halted || safety(&champion).is_some() => break,
            Err(e) => return Err(e),
        };
        let light = r.holds && r.mass <= grams * (1.0 + 1e-9);
        if light { low = low.max(aim) } else { high = high.min(aim) }
        // as much stronger as it may be heavier, but between those tried
        let next = aim * if r.holds { (grams / r.mass).clamp(0.7, 1.5) } else { 0.85 };
        aim = if next > low * 1.01 && next < high * 0.99 { next } else if high.is_finite() { (low.max(0.5 * high) * high).sqrt() } else { low * 1.1 };
    }
    // a step that is too long is tried once more as a short one
    let mut further = 1.06;
    for _ in 0..ONWARD {
        let Some((was, x)) = champion.as_ref().and_then(|c| c.best.as_ref()).map(|b| (b.0.safety(), b.1.clone())) else { break };
        if halted {
            break;
        }
        let more = Light { weighs: None, safety: further * was, steps: (l.steps / 2).max(1), ..l.clone() };
        let went = go(&more, Some(&x), &mut champion, &mut done, &mut halted).is_ok() && safety(&champion).is_some_and(|s| s > 1.005 * was);
        if !went {
            if further < 1.05 {
                break;
            }
            further = 1.025;
        }
    }
    let mut out = match champion.and_then(|c| c.best) {
        Some((r, _)) => r,
        None => first,
    };
    out.holds = out.rest && out.mass <= grams * (1.0 + 1e-9) && out.safety() >= l.asks();
    out.outcome.steps = done;
    out.outcome.why = if halted { Why::Stopped } else { Why::Settled };
    Ok(out)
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
    /// How much of the room is filled.
    kept: f64,
    /// The figure to make small, and its slopes.
    value: f64,
    slope: Vec<f64>,
    limits: Vec<(f64, Vec<f64>)>,
    compliance: Vec<f64>,
    solves: usize,
}

/// Only the first `real` cases have limits of their own, the others only have to be carried. `aim` is
/// what the gathered stress of each case is multiplied with.
fn look(m: &mut Model, x: &[f64], sharp: f64, allowed: &[f64], aim: &mut [f64], fresh: &[f64], still: &[Still], above: &mut Option<Above>, within: Option<&Filter>, whole: &[f64], real: usize, weighs: Option<f64>, across: Option<&(usize, Vec<f64>)>, stop: &AtomicBool) -> Result<Round, String> {
    let soft = m.soft(x);
    let room = m.room as f64;
    let stiff = |m: &Model, d: &[f64]| -> (Vec<f64>, Vec<f64>) { d.iter().zip(&m.cells).map(|(v, c)| if *c == Cell::Off { (0.0, 0.0) } else { stiffness(*v) }).unzip() };
    let mut limits = Vec::new();
    // for the strongest: the gathered stress of each case, which is no limit then
    let mut stresses: Vec<(f64, Vec<f64>)> = Vec::new();

    let made = m.shaped(&soft, sharp, false);
    let even = &made.density;
    let (scale, scale_slope) = stiff(m, even);
    // what a printed design has to carry as it comes out, it has to carry without the heat as well
    let warm = m.cases.iter().any(|c| c.warm.is_some());
    let without = if warm && m.printed() {
        let kept: Vec<Vec<f64>> = m.cases.iter().map(|c| c.moved.clone()).collect();
        let (compliance, solves) = m.carry_cold(&scale, even, CARRY, stop)?;
        let worth: Vec<Vec<f64>> = (0..m.cases.len()).map(|n| m.worth_of(n, &scale_slope)).collect();
        m.cases.iter_mut().zip(kept).for_each(|(c, u)| c.moved = u);
        Some((compliance, worth, solves))
    } else {
        None
    };
    let (compliance, mut solves) = m.carry(&scale, even, CARRY, stop)?;
    let (printed, worth) = match without {
        Some((c, w, more)) => {
            solves += more;
            (c, w)
        }
        None => (compliance.clone(), if m.printed() { (0..m.cases.len()).map(|n| m.worth_of(n, &scale_slope)).collect() } else { vec![] }),
    };
    let kept: Vec<Vec<f64>> = m.cases.iter().map(|c| c.moved.clone()).collect();
    for n in 0..real {
        let s = m.stresses(n, even, &scale_slope, allowed[n], ANSWER, stop)?;
        if s.value > 0.0 {
            // the gathered figure is somewhat above the largest stress: held to that, bit by bit
            aim[n] = 0.5 * aim[n] + 0.5 * s.most / s.value;
        }
        let by = aim[n] * fresh[n];
        let slope = m.unshaped(&made, &s.slope.iter().map(|v| v * by).collect::<Vec<_>>());
        if weighs.is_some() { stresses.push((by * s.value, slope)) } else { limits.push((by * s.value - 1.0, slope)) }
        if let Some((axis, allowed)) = across {
            let i = aim.len() - within.is_some() as usize - real + n;
            let s = m.across(n, *axis, even, &scale_slope, allowed[n], ANSWER, stop)?;
            if s.value > 0.0 {
                aim[i] = 0.5 * aim[i] + 0.5 * s.most / s.value;
            }
            let by = aim[i] * fresh[i];
            let slope = m.unshaped(&made, &s.slope.iter().map(|v| v * by).collect::<Vec<_>>());
            if weighs.is_some() { stresses.push((by * s.value, slope)) } else { limits.push((by * s.value - 1.0, slope)) }
        }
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
    // what stays has to be carried in the printer, all of it
    if let Some((less, slope)) = m.uncarried(&made) {
        limits.push((CARRIED.0 * (less - CARRIED.1), slope.iter().map(|v| CARRIED.0 * v).collect()));
    }
    let thin = m.shaped(&soft, sharp, true);
    let (scale, scale_slope) = stiff(m, &thin.density);
    m.cases.iter_mut().filter(|c| !c.thinned.is_empty()).for_each(|c| c.moved.clone_from(&c.thinned));
    let (thinned, more) = m.carry_cold(&scale, &thin.density, CARRY, stop)?;
    solves += more;
    // (a case of heat alone has nothing to carry)
    for n in (0..m.cases.len()).filter(|n| whole[*n] > 0.0) {
        let a = m.unshaped(&thin, &m.worth_of(n, &scale_slope).iter().map(|v| v / thinned[n]).collect::<Vec<_>>());
        let floor = if n < real { FLOOR } else { TOGETHER };
        limits.push(((thinned[n] / whole[n] / floor).same_ln(), a));
        if m.printed() {
            // the thinned one is not printed, so it says nothing about what has fallen off
            limits.push(((printed[n] / whole[n] / PRINTED).same_ln(), m.unshaped(&made, &worth[n].iter().map(|v| v / printed[n]).collect::<Vec<_>>())));
        }
    }
    m.cases.iter_mut().zip(kept).for_each(|(c, u)| c.thinned = std::mem::replace(&mut c.moved, u));
    let slope = m.unshaped(&made, &vec![1.0 / room; x.len()]);
    let kept = even.iter().sum::<f64>() / room;
    let Some(most) = weighs else { return Ok(Round { kept, value: kept, slope, limits, compliance, solves }) };
    limits.push((kept / most - 1.0, slope.iter().map(|v| v / most).collect()));
    // mostly the worst case, and its logarithm: a tenth less stress is worth the same however high it is
    let worst = stresses.iter().map(|s| s.0).fold(0.0, f64::max).max(1e-12);
    let value = worst * stresses.iter().map(|s| (s.0 / worst).powi(WORST)).sum::<f64>().same_powf(1.0 / f64::from(WORST));
    let mut slope = vec![0.0; x.len()];
    for (v, by) in &stresses {
        let share = (v / value).powi(WORST - 1) / value;
        slope.iter_mut().zip(by).for_each(|(s, b)| *s += share * b);
    }
    Ok(Round { kept, value: value.same_ln(), slope, limits, compliance, solves })
}

/// How little the weight may change in six steps for a design to be done.
const CALM: f64 = 0.02;
/// How often the search goes back to a design it could still study.
const BACK: usize = 8;

/// How much it counts that something of what stays has nothing beneath it, and the share that is left to the end, where it is
/// put right cell by cell. Half full cells carry half: it is met only as the design gets sharp.
const CARRIED: (f64, f64) = (1.0, 0.005);

/// The compliances of the thinned design.
fn thinned(m: &mut Model, x: &[f64], sharp: f64, stop: &AtomicBool) -> Result<Vec<f64>, String> {
    let thin = m.shaped(&m.soft(x), sharp, true).density;
    let scale: Vec<f64> = thin.iter().zip(&m.cells).map(|(v, c)| if *c == Cell::Off { 0.0 } else { stiffness(*v).0 }).collect();
    // from its own last movements, and roughly: it only has to tell a third more from less. What
    // the cases have stays as it was
    let kept: Vec<Vec<f64>> = m.cases.iter().map(|c| c.moved.clone()).collect();
    m.cases.iter_mut().filter(|c| !c.thinned.is_empty()).for_each(|c| c.moved.clone_from(&c.thinned));
    let out = m.carry_cold(&scale, &thin, ROUGH, stop);
    m.cases.iter_mut().zip(kept).for_each(|(c, u)| c.moved = u);
    Ok(out?.0)
}

impl Model {
    /// The same as [`Model::carry`] without the temperatures.
    fn carry_cold(&mut self, scale: &[f64], density: &[f64], tolerance: f64, stop: &AtomicBool) -> Result<(Vec<f64>, usize), String> {
        self.cold = true;
        let out = self.carry(scale, density, tolerance, stop);
        self.cold = false;
        out
    }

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

/// `start` is a design to go on from, in the place of a room that is evenly half full. Every design that is checked is shown to
/// `champion`.
fn run(p: &Problem, l: &Light, start: Option<&[f64]>, champion: &mut Option<Champion>, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Result<Lightest, String> {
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
    if m.cases.iter().all(|c| c.own == DVec3::ZERO && c.force.iter().all(|f| *f == 0.0)) {
        return Err("heat alone asks for no part at all: give a load that has to be carried as well".into());
    }
    let kept = Arc::new(m.cells.iter().map(|c| *c == Cell::Kept).collect::<Vec<bool>>());
    m.make(&l.making, p.cell)?;
    let allowed: Vec<f64> = p.cases.iter().map(|c| c.yields(&p.material) / if l.weighs.is_some() { 1.0 } else { l.safety }).collect();
    // the same across the layers of a print
    let across: Option<(usize, Vec<f64>)> = l.making.print.zip(l.making.across).map(|(b, share)| (b.axis, allowed.iter().map(|a| a * share).collect()));
    let free: Vec<usize> = (0..m.design.len()).filter(|e| m.design[*e]).collect();
    let whole = {
        let all: Vec<f64> = m.cells.iter().map(|c| (*c != Cell::Off) as u8 as f64).collect();
        m.carry_cold(&all, &all, 1e-6, stop)?.0
    };
    let mut still = Vec::new();
    for (hold, (_, most)) in places.iter().zip(&spots) {
        let nodes: Vec<[usize; 3]> = all_nodes(m.dims).zip(hold).filter(|(_, h)| **h != 0).map(|(n, _)| n).collect();
        // without weight or heat more material never moves more, so the whole part says what can be had
        for (c, case) in m.cases.iter().zip(&p.cases).filter(|(c, _)| c.own == DVec3::ZERO && c.warm.is_none()) {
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
    // the weight as a share of the room, and what has to stay whatever comes
    let full_mass = m.room as f64 * p.cell.powi(3) * p.material.density / 1000.0;
    let grams = l.weighs.map(|w| w.grams(full_mass));
    let share = grams.map(|w| w / full_mass);
    let stays = m.cells.iter().filter(|c| **c == Cell::Kept).count() as f64 / m.room as f64;
    if let (Some(w), Some(s)) = (grams, share)
        && s <= stays
    {
        return Err(format!("what has to stay on places, supports and loads weighs {:.1} g already, and nothing is left of {w:.1} g to join it with: allow more", stays * full_mass));
    }
    let mut x: Vec<f64> = match start {
        Some(x) => x.to_vec(),
        None => m.design.iter().map(|d| if *d { 0.6 } else { 0.0 }).collect(),
    };
    // the weight comes down to what is asked while the design gets sharp: one that begins as thin as that is grey
    // everywhere, and finds poorer ways
    let first = stays + 0.6 * (1.0 - stays);
    let falls = |sharp: f64, share: f64| share * (first / share).max(1.0).same_powf((1.0 - sharp.same_log2() / FALLEN.same_log2()).max(0.0));
    let mut mma = mma::Mma::new(x.len());
    let mut above = l.above.map(|asked| {
        let on = (0..m.cases.len()).filter(|n| (0..*n).all(|q| m.cases[q].solver != m.cases[*n].solver)).map(|n| (n, swing::Swing::default())).collect();
        Above { asked, cell_mass: p.material.density * 1e-9 * p.cell.powi(3), on }
    });
    let room = l.thickest.map(|t| Filter::ball(m.dims, t / 2.0 / p.cell));
    let count = m.cases.len() * (1 + still.len()) + above.as_ref().map_or(0, |a| a.on.len()) + across.as_ref().map_or(0, |_| p.cases.len()) + room.is_some() as usize;
    // how much lighter than asked it is aimed at, so that the finished one is not heavier
    let mut lean = 1.0;
    let (mut last_safety, mut idle) = (0.0f64, 0);
    let (mut aim, mut fresh) = (vec![1.0; count], vec![1.0; count]);
    let (mut sharp, mut steps, mut since) = (if start.is_some() { SOFTER } else { 1.0f64 }, 0, 0);
    let mut had: Vec<f64> = vec![];
    let mut best: Option<Lightest> = None;
    // the design a step ago with how far it was over its limits, and how much of a full step to go
    let (mut before, mut reach): (Option<(Vec<f64>, f64)>, f64) = (None, 1.0);
    // the last design that could be studied and how sharp it was, and how often it was gone back to
    let (mut good, mut back): (Option<(Vec<f64>, f64)>, usize) = (None, 0);
    let mut round = 0;
    let mut why = Why::StepLimit;
    // half of the steps at most to come to full and empty, the rest for checking and correcting
    let stage = (l.steps / (2 * SHARP.same_log2() as usize)).clamp(3, 25);
    let mut pause = stage;
    let mut lately = SHARPER;
    let wait = (l.steps / 10).clamp(6, 40);
    while steps < l.steps {
        let w = match look(&mut m, &x, sharp, &allowed, &mut aim, &fresh, &still, &mut above, room.as_ref(), &whole, p.cases.len(), share.map(|s| falls(sharp, s * lean)), across.as_ref(), stop) {
            Ok(w) => Some(w),
            // a design in pieces can be more than the solver takes
            Err(_) if before.is_some() => None,
            // Right after it was made sharper there is no step to take back. Then a design has come apart, with what is held in one
            // piece and what is loaded in the other, and only empty cells between them, a million times as soft: on from the last
            // that could be studied, softer. If that does not help either, that one is the answer, and is looked at as any other.
            Err(_) if good.is_some() && !stop.load(Relaxed) => {
                let (at, was) = good.clone().expect("there is one");
                if back >= BACK {
                    (x, sharp) = (at, was);
                    break;
                }
                (x, sharp, before) = (at, (was / SHARPER).max(1.0), None);
                (steps, since, back, reach) = (steps + 1, 0, back + 1, 1.0);
                had.clear();
                mma.forget();
                continue;
            }
            Err(e) => return Err(e),
        };
        if stop.load(Relaxed) {
            why = Why::Stopped;
            break;
        }
        // a step that breaks something: back, and shorter ones from there
        let worst = w.as_ref().map_or(f64::INFINITY, |w| w.limits.iter().map(|l| l.0).fold(0.0, f64::max) + if share.is_some() { w.value } else { 0.0 });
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
        good = Some((x.clone(), sharp));
        reach = (reach * 1.1).min(1.0);
        let limits: Vec<(f64, &[f64])> = w.limits.iter().map(|(g, d)| (*g, &d[..])).collect();
        let next = mma.next_many(&x, &w.slope, &limits, &free, PRICE, reach * REACH / sharp.sqrt());
        let change = free.iter().map(|e| (next[*e] - x[*e]).abs()).fold(0.0, f64::max);
        let met = w.limits.iter().all(|g| g.0 < 0.01);
        (steps, since) = (steps + 1, since + 1);
        let now = m.shaped_at(&m.soft(&x), sharp, EVEN, false).density;
        if !on(&Progress { step: steps, steps: l.steps, compliance: w.compliance[..p.cases.len()].to_vec(), kept: w.kept, change, solves: w.solves, look: Look::new(&m, origin, p.cell, &now, &kept) }) {
            why = Why::Stopped;
            break;
        }
        had.push(w.value);
        let gain = |was: f64| if share.is_some() { was - w.value } else { was / w.value - 1.0 };
        let steady = met && had.len() > 5 && gain(had[had.len() - 6]).abs() < 5e-3;
        before = Some((x.clone(), worst));
        if sharp < SHARP {
            if since >= pause || since >= pause.min(5) && steady {
                // no further than the thinned design can take: a member that falls below the step
                // all at once has no slope left to come back by
                let mut by = (lately * lately).clamp(1.1, SHARPER);
                if l.steps - steps > l.steps / 4 {
                    // (one that cannot be studied says nothing: as small a step as there is)
                    let now = thinned(&mut m, &x, sharp, stop).unwrap_or_default();
                    if now.is_empty() {
                        by = 1.1;
                    }
                    while !now.is_empty() && by > 1.05 && !stop.load(Relaxed) && thinned(&mut m, &x, sharp * by, stop).map_or(true, |t| t.iter().zip(&now).any(|(a, b)| *a > WORSE * b)) {
                        by = by.sqrt();
                    }
                }
                // a small step needs a short rest, so that all of them fit
                lately = by;
                pause = ((stage as f64 * by.same_log2()).round() as usize).max(2);
                (sharp, since, before) = ((sharp * by).min(SHARP), 0, None);
                mma.forget();
                had.clear();
            }
        } else if steady || since >= wait || steps == l.steps {
            // the finished shape as it is now, in an ordinary study
            let found = check(p, l, &m, &x, sharp, (EVEN, 0.5), origin, &whole, &still, steps)?;
            // in the order of `fresh`: the stresses, each case's movements, the frequencies, the thickness
            let mut stress = vec![0.0; count];
            // the search goes by its own design, not by the mended one
            let own = found.before.clone().unwrap_or_else(|| found.checked.clone());
            for (n, c) in own.iter().enumerate() {
                stress[n] = if share.is_some() { 0.985 } else { c.stress / allowed[n] };
                c.still.iter().zip(&still).enumerate().for_each(|(q, (a, s))| stress[m.cases.len() + n * still.len() + q] = a / s.most);
            }
            let first = m.cases.len() * (1 + still.len());
            if let Some((_, allowed)) = &across {
                let at = count - room.is_some() as usize - p.cases.len();
                own.iter().enumerate().for_each(|(n, c)| stress[at + n] = if share.is_some() { 0.985 } else { c.across.unwrap_or(0.0) / allowed[n] });
            }
            if let Some(a) = &above {
                a.on.iter().enumerate().for_each(|(q, (n, _))| stress[first + q] = (a.asked / found.checked[*n].frequency.unwrap_or(0.0).max(0.1 * a.asked)).powi(2));
            }
            if room.is_some() {
                stress[count - 1] = if found.too_thick > 0 { 1.03 } else { 0.985 };
            }
            if let Some(c) = champion {
                c.see(&found, full_mass, &x);
            }
            let holds = found.holds && found.before.is_none();
            let keeps = found.holds;
            let (heavy, safety) = (found.mass / grams.unwrap_or(f64::INFINITY), found.safety());
            let better = best.as_ref().is_none_or(|b| if share.is_some() { (keeps, safety) > (b.holds, b.safety()) } else { (keeps, -found.mass) > (b.holds, -b.mass) });
            if better {
                best = Some(Lightest { at: x.clone(), ..found });
            }
            round += 1;
            let worst = stress.iter().copied().fold(0.0, f64::max);
            if share.is_some() {
                // it uses what it may weigh, and two rounds more have not made it stronger
                idle = if holds && heavy > 0.97 && safety < 1.01 * last_safety { idle + 1 } else { 0 };
                if idle >= 2 {
                    why = Why::Settled;
                    break;
                }
                last_safety = last_safety.max(if holds { safety } else { 0.0 });
                lean *= (0.995 / heavy).clamp(0.9, 1.1);
            }
            // One that holds while its weight still swings, as it does after something was asked anew, is not the lightest yet: it is
            // kept, and the search goes on from here with nothing asked anew
            let calm = steady || had.len() > 5 && (had[had.len() - 6] / w.value - 1.0).abs() < CALM;
            if share.is_none() && holds && !calm && round < ROUNDS && l.steps - steps >= wait {
                since = 0;
                x = next;
                continue;
            }
            // one that misses goes on as long as there are steps
            if share.is_none() && holds && worst > 0.97 || round >= ROUNDS && best.as_ref().is_some_and(|b| b.holds) {
                why = Why::Settled;
                break;
            }
            before = None;
            fresh.iter_mut().zip(&stress).for_each(|(f, s)| *f *= (s / 0.985).clamp(0.8, 1.25));
            // (the strongest gets better by it as well: only the best is kept)
            if (!holds || share.is_some()) && l.steps - steps >= 3 * stage.max(5) + wait {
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
    // (one that keeps its weight and is too weak is not mended by either)
    if !out.holds && why == Why::StepLimit && grams.is_none_or(|w| out.mass > w) {
        // out of steps with cells still half full: counting more of them as full may do, and if
        // not, all of it a little thicker
        let fuller = [0.4, 0.3, 0.2, 0.1].map(|full| (EVEN, full)).into_iter().chain(THICKER.map(|at| (at, 0.5)));
        // one that may only weigh so much has to be less full instead
        let leaner = [0.6, 0.7, 0.8, 0.9].map(|full| (EVEN, full)).into_iter().chain(THICKER.map(|at| (1.0 - at, 0.5)));
        let ways: Vec<(f64, f64)> = if grams.is_some_and(|w| out.mass > w) { leaner.collect() } else { fuller.collect() };
        for (at, full) in ways {
            let more = check(p, l, &m, &x, sharp, (at, full), origin, &whole, &still, steps)?;
            if more.holds {
                out = more;
                break;
            }
        }
    }
    if out.at.is_empty() {
        out.at = x;
    }
    // (what a print has hanging there may be what holds something else up)
    if l.making.print.is_none() && why != Why::Stopped {
        for _ in 0..3 {
            let Some(less) = without_ends(p, l, &m, &out, origin, &whole, &still)? else { break };
            out = less;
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

/// The safety factor of a study, and the highest pull across the layers where a print's strength against that is known.
pub(crate) fn safety_of(r: &construct_fea::Results, yields: f64, by: &Making) -> (f64, Option<f64>) {
    let safety = yields / r.max_von_mises;
    match by.print.zip(by.across) {
        Some((b, share)) => {
            let pull = r.stress.iter().map(|s| s[b.axis]).fold(0.0, f64::max);
            (safety.min(share * yields / pull), Some(pull))
        }
        None => (safety, None),
    }
}

/// How often a finished design gets more cells round those with too much stress, and by how much heavier it may get by that.
const MENDED: usize = 10;
/// So often only the cells that touch those are added first, which is lighter where it does.
const GENTLE: usize = 6;
/// Below this share of the safety asked for a design is far off. Near to it the figures go up and down from round to round, and
/// some hold only after twelve. Of 252 that were mended 78 began far off, down to a sixth: the 48 that came to hold had no more than
/// two thirds of the cells with too much stress left after the first round, and had made more than a quarter of the way. The 30 that
/// did not come to hold had more such cells than before, every one.
pub(crate) const FAR: f64 = 0.8;
const STRIDE: f64 = 0.25;

/// Whether a round of mending one that is far off did too little to go on: the share of what is asked and how many places have too
/// much stress, before it and after.
pub(crate) fn creeps(had: f64, places: usize, has: f64, left: usize) -> bool {
    left > places || has - had < STRIDE * (1.0 - had)
}
const HEAVIER: f64 = 1.35;

/// Makes finished cells so that they can be made, as the way of making asks: no loose crumbs, nothing a printer cannot hold,
/// nothing a tool does not reach.
/// Gives the posts that were put beneath what stays, from middle to middle in cells; `wide` is half a member in cells.
fn tidy(solid: &mut Vec<bool>, m: &Model, l: &Light, wide: f64) -> Vec<[DVec3; 2]> {
    let (mut posts, mut thick) = (Vec::new(), std::collections::HashSet::new());
    // what stays is there, whatever makes the part
    solid.iter_mut().zip(&m.cells).for_each(|(s, c)| *s |= *c == Cell::Kept);
    fill_edges(solid, m);
    if l.making.mill.is_some() {
        // what no tool reaches stays; that can make new edges, and filling those new pockets
        loop {
            let left: Vec<bool> = m.leave(solid).unwrap_or_default().iter().zip(&m.cells).map(|(s, c)| *s && *c != Cell::Off || *c == Cell::Kept).collect();
            let done = left == *solid;
            *solid = left;
            fill_edges(solid, m);
            if done {
                break;
            }
        }
    }
    loop {
        // crumbs that hang on nothing that has to stay carry nothing
        let (piece, count) = pieces(solid, m.dims);
        let mut stays = vec![false; count];
        (0..solid.len()).filter(|e| solid[*e] && m.cells[*e] == Cell::Kept).for_each(|e| stays[piece[e] as usize] = true);
        // (one that a tool cut all round falls off, whether or not a tool would reach into it)
        let mut falls: Vec<usize> = (0..solid.len()).filter(|e| solid[*e] && !stays[piece[*e] as usize]).collect();
        if let Some(b) = l.making.print {
            // nor is there what a printer could not hold; without it more can have nothing beneath
            let made: Vec<bool> = solid.iter().zip(&m.apart).map(|(s, a)| *s && !a).collect();
            falls.extend(unheld(&made, m.dims, b.axis, if b.down { -1 } else { 1 }, b.overhang).into_iter().filter(|e| m.cells[*e] != Cell::Kept));
        }
        if falls.is_empty() {
            // the search has all but a cell or two of what stays carried: those get theirs here, now that all others are held
            let Some(b) = l.making.print else { break };
            let kept: Vec<bool> = m.own().iter().map(|o| *o == printing::Own::Carried).collect();
            let may: Vec<bool> = m.cells.iter().zip(&m.apart).map(|(c, a)| *c != Cell::Off && !a).collect();
            let was: Vec<bool> = solid.iter().zip(&m.apart).map(|(s, a)| *s && !a).collect();
            let mut made = was.clone();
            printing::Holds::new(m.dims, b.axis, if b.down { -1 } else { 1 }, b.overhang).carry(&mut made, &kept, &may, wide).into_iter().for_each(|p| posts.push(p.map(|e| middle(e, m.dims))));
            // what the printer needs beneath can have made a member narrow where it begins: it gets its thickness back
            let stays: Vec<bool> = m.cells.iter().map(|c| *c == Cell::Kept).collect();
            for e in super::measure::thin_cells(&made, m.dims, 2.0 * wide, &stays) {
                if !thick.contains(&e) {
                    thick.insert(e);
                    // where its middle lies between cells it goes to the side on which the least has to be added
                    let even = (2.0 * wide).round() as usize % 2 == 0;
                    let sides = (0..if even { 8 } else { 1 }).map(|s| middle(e, m.dims) + if even { DVec3::new((s % 2) as f64, (s / 2 % 2) as f64, (s / 4) as f64) - 0.5 } else { DVec3::ZERO });
                    // but in from the edge of the room, with as little of it as can be where nothing may be
                    let far = DVec3::from_array(m.dims.map(|n| n as f64)) - 0.5 - wide;
                    let sides = sides.map(|at| at.min(far).max(DVec3::splat(wide - 0.5)));
                    // (the eight cells round a corner are 0.87 from it)
                    let r = if even { wide.max(0.87) } else { wide };
                    let Some((_, at)) = sides.map(|at| ([ball(at, m.dims, r).filter(|q| !may[*q] && !made[*q]).count(), ball(at, m.dims, r).filter(|q| may[*q] && !made[*q]).count()], at)).reduce(|a, b| if b.0 < a.0 { b } else { a }) else { continue };
                    posts.push([at, at]);
                    ball(at, m.dims, r).filter(|q| may[*q]).for_each(|q| made[q] = true);
                }
            }
            if made == was {
                break;
            }
            solid.iter_mut().zip(made).for_each(|(s, m)| *s |= m);
            fill_edges(solid, m);
        }
        falls.iter().for_each(|e| solid[*e] = false);
    }
    posts
}

/// Cells with less than this share of the highest stress carry nothing worth having.
const IDLE: f64 = 0.02;

/// The design without what sticks out of it and carries nothing in any load case: limbs that end in the air, left over where the
/// search did not come to an end. None where there are none, or where the shape would be any worse for it by a study of its own.
fn without_ends(p: &Problem, l: &Light, m: &Model, out: &Lightest, origin: DVec3, whole: &[f64], still: &[Still]) -> Result<Option<Lightest>, String> {
    let o = &out.outcome;
    if out.checked.iter().any(|c| !c.stress.is_finite()) {
        return Ok(None);
    }
    let mut busy = vec![false; o.solid.len()];
    for c in &p.cases {
        let mut study = construct_fea::Study::new(p.material, p.cell);
        (study.fixed, study.sliding, study.loads) = (c.fixed.clone(), c.sliding.clone(), c.loads.clone());
        study.temperature = c.heat.as_ref().map(|h| o.rise_in(h));
        let r = construct_fea::solve(&o.shape(), &study)?;
        let first = ((r.origin - origin) / p.cell).round();
        for (at, _) in r.elements.iter().zip(&r.von_mises).filter(|e| *e.1 > IDLE * r.max_von_mises) {
            let q = [0, 1, 2].map(|a| at[a] + first[a] as usize);
            busy[(q[2] * m.dims[1] + q[1]) * m.dims[0] + q[0]] = true;
        }
    }
    // the skin and the core of what carries can be idle too: what is no further from it than half a member belongs to it
    let round = near(&busy, m.dims, l.member / 2.0 / p.cell + 0.5, true);
    let mut stays: Vec<bool> = (0..busy.len()).map(|e| busy[e] || round[e] || m.cells[e] == Cell::Kept).collect();
    // what has to be alike goes together or not at all
    if let Some(g) = &m.groups {
        let held: std::collections::HashSet<_> = (0..stays.len()).filter(|e| o.solid[*e] && stays[*e]).map(|e| g[e]).collect();
        (0..stays.len()).filter(|e| held.contains(&g[*e])).for_each(|e| stays[e] = true);
    }
    let mut solid: Vec<bool> = o.solid.iter().zip(&stays).map(|(s, k)| *s && *k).collect();
    if solid == o.solid {
        return Ok(None);
    }
    tidy(&mut solid, m, l, l.member / 2.0 / p.cell);
    if solid.iter().filter(|s| **s).count() >= o.solid.iter().filter(|s| **s).count() {
        return Ok(None);
    }
    // the smooth part is made from the field: what went has to go there too, or it would come back
    let soft: Vec<f64> = o.field.iter().enumerate().map(|(e, v)| if o.solid[e] && !solid[e] { 0.0 } else { f64::from(*v) }).collect();
    let (less, _) = look_at(p, l, m, &soft, &o.density, solid, 0.5, origin, whole, still, o.steps)?;
    let as_good = |a: f64, b: f64| a <= b * (1.0 + 1e-3);
    let good = less.checked.iter().zip(&out.checked).all(|(n, w)| as_good(w.safety, n.safety) && n.still.iter().zip(&w.still).zip(still).all(|((n, w), s)| as_good(*n, *w) || *n <= s.most) && (l.above.is_none() || as_good(w.frequency.unwrap_or(0.0), n.frequency.unwrap_or(0.0))));
    let good = good && less.outcome.pieces <= o.pieces && less.too_thick <= out.too_thick && less.unreached <= out.unreached && (less.holds || !out.holds);
    Ok(good.then(|| Lightest { at: out.at.clone(), before: out.before.clone(), missing: out.missing, ..less }))
}

/// Where the middle of a cell is, in cells from the middle of the first.
fn middle(e: usize, n: [usize; 3]) -> DVec3 {
    DVec3::new((e % n[0]) as f64, (e / n[0] % n[1]) as f64, (e / n[0] / n[1]) as f64)
}

/// The cells whose middle is no further than `r` from `at`.
fn ball(at: DVec3, n: [usize; 3], r: f64) -> impl Iterator<Item = usize> {
    let (lo, hi) = ((at - r).ceil().max(DVec3::ZERO), (at + r).floor());
    let range = move |a: usize| lo[a] as usize..((hi[a] + 1.0).max(0.0) as usize).min(n[a]);
    range(2).flat_map(move |k| range(1).flat_map(move |j| range(0).map(move |i| (k * n[1] + j) * n[0] + i))).filter(move |e| middle(*e, n).distance_squared(at) <= r * r + 1e-9)
}

/// The filtered field with posts in it as thick as a member, so that they come out of it as thick as any other when it is made smooth.
fn with_posts(soft: &[f64], posts: &[[DVec3; 2]], m: &Model, l: &Light, cell: f64, at: f64) -> Vec<f64> {
    let mut out = soft.to_vec();
    let n = m.dims;
    let (half, over) = (l.member / 2.0 / cell, l.member / PLATE / cell);
    for [p, q] in posts {
        let (p, q) = (*p, *q);
        let (lo, hi) = ((p.min(q) - half - 1.0).max(DVec3::ZERO), p.max(q) + half + 1.0);
        for k in lo.z.ceil() as usize..=(hi.z as usize).min(n[2] - 1) {
            for j in lo.y.ceil() as usize..=(hi.y as usize).min(n[1] - 1) {
                for i in lo.x.ceil() as usize..=(hi.x as usize).min(n[0] - 1) {
                    let c = DVec3::new(i as f64, j as f64, k as f64);
                    let t = ((c - p).dot(q - p) / (q - p).length_squared().max(1e-9)).clamp(0.0, 1.0);
                    let e = (k * n[1] + j) * n[0] + i;
                    out[e] = out[e].max(at + (half - (c - p.lerp(q, t)).length()) / over);
                }
            }
        }
    }
    out
}

/// The finished design in an ordinary study. Often it is only a few cells that have too much stress, and the search takes many
/// steps to give them more, and gives it to all others as well. So cells are put round them here, for as long as that helps. The
/// search goes on from what there was [`Lightest::before`].
fn check(p: &Problem, l: &Light, m: &Model, x: &[f64], sharp: f64, (at, full): (f64, f64), origin: DVec3, whole: &[f64], still: &[Still], steps: usize) -> Result<Lightest, String> {
    let soft = m.soft(x);
    let density = m.shaped_at(&soft, sharp, at, false).density;
    let mut solid: Vec<bool> = density.iter().map(|d| *d >= full).collect();
    let wide = l.member / 2.0 / p.cell;
    let mut posts = tidy(&mut solid, m, l, wide);
    let (first, mut hot) = look_at(p, l, m, &with_posts(&soft, &posts, m, l, p.cell, at), &density, solid.clone(), at, origin, whole, still, steps)?;
    if first.holds || l.weighs.is_some() || !first.rest {
        return Ok(first);
    }
    let mass = first.mass;
    let start = (solid.clone(), posts.clone(), hot.clone());
    // how much of what is asked the one before kept
    let kept = |c: &Lightest| c.safety() / l.asks();
    let far = kept(&first) < FAR;
    let mut had = kept(&first);
    let mut round = 0;
    while round < GENTLE + MENDED {
        let n = m.dims;
        // a little round them first; where that does not do in a few times, all round them, from the start
        if round == GENTLE {
            (solid, posts, hot) = start.clone();
            had = kept(&first);
        }
        let near = |d: i64| round >= GENTLE || (d % 3 - 1).abs() + (d / 3 % 3 - 1).abs() + (d / 9 - 1).abs() < 2;
        let was = solid.clone();
        let mut groups = std::collections::HashSet::new();
        for e in &hot {
            let at = [e % n[0], e / n[0] % n[1], e / n[0] / n[1]].map(|v| v as i64);
            for d in 0..27i64 {
                let q = [at[0] + d % 3 - 1, at[1] + d / 3 % 3 - 1, at[2] + d / 9 - 1];
                if near(d) && (0..3).all(|a| q[a] >= 0 && q[a] < n[a] as i64) {
                    let e = ((q[2] as usize) * n[1] + q[1] as usize) * n[0] + q[0] as usize;
                    if m.cells[e] != Cell::Off {
                        solid[e] = true;
                        m.groups.iter().for_each(|g| { groups.insert(g[e]); });
                    }
                }
            }
        }
        // what has to be alike gets as much
        if let Some(g) = &m.groups {
            (0..solid.len()).filter(|e| m.cells[*e] != Cell::Off && groups.contains(&g[*e])).for_each(|e| solid[e] = true);
        }
        posts.extend(tidy(&mut solid, m, l, wide));
        round += 1;
        if solid == was {
            if round <= GENTLE {
                round = GENTLE;
                continue;
            }
            break;
        }
        let (found, more) = look_at(p, l, m, &with_posts(&soft, &posts, m, l, p.cell, at), &density, solid.clone(), at, origin, whole, still, steps)?;
        if found.holds {
            return Ok(Lightest { before: Some(first.checked), ..found });
        }
        // one that is far off is mended in a few long strides or not at all: where the stress only moves on to others the whole is too thin
        if far && creeps(had, hot.len(), kept(&found), more.len()) {
            break;
        }
        had = kept(&found);
        if !found.rest || found.mass > HEAVIER * mass || more.is_empty() {
            if round <= GENTLE {
                round = GENTLE;
                continue;
            }
            break;
        }
        hot = more;
    }
    Ok(first)
}

/// A study of some finished cells, and those with too much stress.
#[allow(clippy::too_many_arguments)]
fn look_at(p: &Problem, l: &Light, m: &Model, soft: &[f64], density: &[f64], solid: Vec<bool>, at: f64, origin: DVec3, whole: &[f64], still: &[Still], steps: usize) -> Result<(Lightest, Vec<usize>), String> {
    let mut hot = Vec::new();
    let count = solid.iter().filter(|s| **s).count() as f64;
    let mut o = Outcome {
        origin,
        cell: p.cell,
        dims: m.dims,
        kept: count / m.room as f64,
        grey: density.iter().map(|d| 4.0 * d * (1.0 - d)).sum::<f64>() / m.room as f64,
        pieces: pieces(&solid, m.dims).1,
        density: density.to_vec(),
        field: field_of(soft, &solid, at),
        solid,
        kept_cells: m.cells.iter().map(|c| *c == Cell::Kept).collect(),
        may: m.cells.iter().map(|c| *c != Cell::Off).collect(),
        apart: if m.apart.contains(&true) { m.apart.clone() } else { vec![] },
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
        study.temperature = c.heat.as_ref().map(|h| o.rise_in(h));
        // a shape in pieces cannot be studied: that is a design that does not carry
        let Ok(r) = construct_fea::solve(&shape, &study) else {
            checked.push(Checked { name: c.name.clone(), stress: f64::INFINITY, movement: f64::INFINITY, safety: 0.0, across: None, heat_alone: None, still: vec![f64::INFINITY; still.len()], frequency: l.above.map(|_| 0.0) });
            continue;
        };
        mass = r.mass_g;
        let allowed = c.yields(&p.material) / l.asks();
        let first = ((r.origin - origin) / p.cell).round();
        for (e, at) in r.elements.iter().enumerate() {
            let pull = l.making.print.zip(l.making.across).map_or(0.0, |(b, share)| r.stress[e][b.axis] / share);
            if r.von_mises[e].max(pull) > allowed {
                let q = [0, 1, 2].map(|a| at[a] + first[a] as usize);
                hot.push((q[2] * m.dims[1] + q[1]) * m.dims[0] + q[0]);
            }
        }
        let (safety, across) = safety_of(&r, c.yields(&p.material), &l.making);
        let heat_alone = match &study.temperature {
            Some(_) => construct_fea::solve(&shape, &construct_fea::Study { loads: vec![], ..study }).ok().map(|r| r.max_von_mises),
            None => None,
        };
        let frequency = match l.above {
            Some(_) => Some(construct_fea::modes(&shape, &p.material, p.cell, &c.fixed, &c.sliding, 1)?.frequencies[0]),
            None => None,
        };
        // the study's grid begins where the shape does, which may be further in than the room; a
        // place that is not there at all holds nothing still
        let off = ((r.origin - origin) / p.cell).round();
        let at: std::collections::HashMap<[i64; 3], usize> = r.nodes.iter().enumerate().map(|(i, n)| ([0, 1, 2].map(|a| n[a] as i64 + off[a] as i64), i)).collect();
        let far = |s: &Still| s.nodes.iter().filter_map(|n| at.get(&n.map(|v| v as i64))).map(|i| r.displacement[*i].length()).reduce(f64::max).unwrap_or(f64::INFINITY);
        checked.push(Checked { name: c.name.clone(), stress: r.max_von_mises, movement: r.max_displacement, safety, across, heat_alone, still: still.iter().map(far).collect(), frequency });
    }
    o.compliance = vec![];
    let too_thick = l.thickest.map_or(0, |t| o.thicker_than(t).len());
    let unreached = l.making.mill.as_ref().map_or(0, |t| unreached(&o.solid, &o.part, o.dims, &t.from, t.radius / p.cell).len());
    let apart = o.pieces > pieces(&m.cells.iter().map(|c| *c != Cell::Off).collect::<Vec<_>>(), m.dims).1;
    let full = m.room as f64 * p.cell.powi(3) * p.material.density / 1000.0;
    let may = l.weighs.map_or(f64::INFINITY, |w| w.grams(full));
    let rest = !apart && too_thick == 0 && unreached == 0 && checked.iter().all(|c| c.stress.is_finite() && c.still.iter().zip(still).all(|(a, s)| *a <= s.most) && l.above.is_none_or(|f| c.frequency.is_some_and(|c| c >= f)));
    let holds = rest && mass <= may * (1.0 + 1e-9) && checked.iter().all(|c| c.safety >= l.asks());
    hot.sort_unstable();
    hot.dedup();
    Ok((Lightest { outcome: o, mass, checked, cramped: false, too_thick, unreached, apart, rest, may, holds, at: vec![], before: None, missing: 0.0, judged: false }, hot))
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
        let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 4.0, thickest: None, steps, threads: 8 };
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
        let r = lightest(&tie(2.5), &Light { safety: 12.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 5.0, thickest: None, steps: 30, threads: 0 }, &AtomicBool::new(false), &mut |_| true).unwrap();
        assert!(!r.holds && r.checked[0].safety < 12.0, "{:?}", r.checked);
        let no = |l: Light| lightest(&tie(2.5), &l, &AtomicBool::new(false), &mut |_| true).unwrap_err();
        assert!(no(Light { safety: 0.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 5.0, thickest: None, steps: 5, threads: 0 }).contains("safety factor"));
        assert!(no(Light { safety: f64::NAN, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 5.0, thickest: None, steps: 5, threads: 0 }).contains("safety factor"));
    }

    /// Between the plates 40 mm of tie stretch by F·40/(E·A): for 0.0125 mm A is 160 mm², twice
    /// what the stress asks. What the plates give comes on top, so it has to be more.
    #[test]
    fn a_limit_on_movement_rules_where_it_is_the_tighter() {
        let mut p = tie(2.5);
        p.cases[0].loads = vec![Load::Force { patch: flat(v(50.0, 0.0, 0.0), v(50.0, 20.0, 20.0)), force: v(10_000.0, 0.0, 0.0) }];
        let end = flat(v(50.0, 0.0, 0.0), v(50.0, 20.0, 20.0));
        let l = Light { safety: 2.0, weighs: None, once: false, still: vec![(end.clone(), 0.0125)], still_in: vec![], above: None, making: Making::default(), member: 5.0, thickest: None, steps: 120, threads: 0 };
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
            let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making, member, thickest: None, steps: 200, threads: 8 };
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

    /// A bar held at one end and pushed at the other: 6 F l / (b h^2) at its skin. What the cubes show, times what is said that it
    /// can be higher by, is that.
    #[test]
    fn a_bent_bar_has_the_stress_that_is_warned_of() {
        for (cell, across) in [(3.0, 2.0), (2.0, 3.0), (1.5, 4.0), (1.0, 6.0)] {
            let size = v(60.0, 6.0, 6.0);
            let mut study = construct_fea::Study::new(STEEL, cell);
            study.fixed = vec![flat(DVec3::ZERO, v(0.0, 6.0, 6.0))];
            study.loads = vec![Load::Force { patch: flat(v(60.0, 0.0, 0.0), size), force: v(0.0, 0.0, -60.0) }];
            let shown = construct_fea::solve(&block(DVec3::ZERO, size), &study).unwrap().max_von_mises;
            let mut r = lightest(&arm(v(12.0, 6.0, 6.0), 3.0, &[v(0.0, 0.0, -10.0)]), &safe(2.0, 6.0, 1), &AtomicBool::new(false), &mut |_| true).unwrap();
            r.outcome.cell = cell;
            let l = safe(2.0, 6.0, 1);
            let true_one = 6.0 * 60.0 * 60.0 / 216.0;
            println!("{across} across: {shown:.1} MPa shown, {:.1} warned of, {true_one:.1} true", shown * r.bent(&l));
            assert!((r.bent(&l) - across / (across - 1.0)).abs() < 1e-12 && (shown * r.bent(&l) / true_one - 1.0).abs() < 0.08);
            // it is said where it could be too weak, and only there
            r.holds = true;
            r.checked.iter_mut().for_each(|c| c.safety = 2.0 * r.outcome.cell);
            let words = r.bent_words(&l);
            assert_eq!(words.is_some(), 2.0 * cell / r.bent(&l) < 2.0, "{words:?}");
            r.holds = false;
            assert!(r.bent_words(&l).is_none());
        }
    }

    /// A beam from a wall that carries all of its load, with a limb hanging from its middle and one lying against it: both go, and what
    /// carries stays, cell for cell, no weaker than it was. Milled from any side it is the same.
    #[test]
    fn limbs_that_carry_nothing_are_cut_off() {
        for mill in [None, Some(Milling { from: super::super::milling::all_round(), radius: 1.0 })] {
            let mut p = arm(v(40.0, 8.0, 24.0), 1.0, &[]);
            let end = flat(v(40.0, 0.0, 16.0), v(40.0, 8.0, 24.0));
            p.cases = vec![Case { name: "a".into(), weight: 1.0, fixed: vec![flat(v(0.0, 0.0, 16.0), v(0.0, 8.0, 24.0))], sliding: vec![], loads: vec![Load::Force { patch: end, force: v(0.0, 0.0, -300.0) }], heat: None }];
            let l = Light { making: Making { mill, ..Default::default() }, ..safe(2.0, 3.0, 10) };
            let s = Settings { keep: 1.0, member: l.member, steps: 1, threads: 8, aim: Aim::Sum };
            let (mut m, origin) = Model::with(&p, &s, &[]).unwrap();
            m.make(&l.making, p.cell).unwrap();
            let at = |e: usize| [e % 40, e / 40 % 8, e / 320];
            let beam = |e: usize| at(e)[2] >= 16;
            let hangs = |e: usize| { let [x, y, z] = at(e); (18..22).contains(&x) && (2..6).contains(&y) && (4..16).contains(&z) };
            let foot = |e: usize| { let [x, y, z] = at(e); (18..34).contains(&x) && (2..6).contains(&y) && (4..8).contains(&z) };
            let mut solid: Vec<bool> = (0..40 * 8 * 24).map(|e| beam(e) || hangs(e) || foot(e)).collect();
            tidy(&mut solid, &m, &l, 1.5);
            let limb = |e: usize| (hangs(e) || foot(e)) && m.cells[e] != Cell::Kept;
            let soft: Vec<f64> = solid.iter().map(|s| *s as u8 as f64).collect();
            let (was, _) = look_at(&p, &l, &m, &soft, &soft, solid.clone(), 0.5, origin, &[], &[], 1).unwrap();
            let now = without_ends(&p, &l, &m, &was, origin, &[], &[]).unwrap().expect("something goes");
            let left = (0..solid.len()).filter(|e| now.outcome.solid[*e] && limb(*e)).count();
            println!("{:.2} g to {:.2}, safety {:.3} to {:.3}, {left} cells of the limb left", was.mass, now.mass, was.safety(), now.safety());
            assert!((0..solid.len()).filter(|e| solid[*e] && !limb(*e)).all(|e| now.outcome.solid[e]));
            // (a stub about as long as it is thick)
            assert!(left <= 16 * 5 && now.safety() >= was.safety() * 0.999);
            // nothing is left to go
            assert!(without_ends(&p, &l, &m, &now, origin, &[], &[]).unwrap().is_none_or(|n| n.mass < now.mass));
        }
    }

    /// Without a lower aim after the check this one ends at 126.1 MPa.
    #[test]
    fn a_shape_that_misses_is_corrected() {
        let p = arm(v(32.0, 10.0, 20.0), 2.0, &[v(0.0, 500.0, -1500.0)]);
        let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 4.0, thickest: None, steps: 100, threads: 0 };
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        assert!(r.holds && r.checked[0].stress <= 125.0, "{:?}", r.checked);
    }

    #[test]
    fn a_room_as_thin_as_its_members_is_called_cramped() {
        for (thick, cramped) in [(4.0, true), (12.0, false)] {
            let p = arm(v(30.0, thick, 24.0), 2.0, &[v(0.0, 0.0, -300.0)]);
            let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 4.0, thickest: None, steps: 12, threads: 0 };
            assert_eq!(lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap().cramped, cramped, "{thick}");
        }
    }

    /// 50 N are next to nothing for the block: it still has to hold together, with members of their size.
    #[test]
    fn a_small_load_still_gets_whole_members() {
        for (size, force) in [(v(24.0, 10.0, 16.0), 50.0)] {
            let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 3.0, thickest: None, steps: 40, threads: 0 };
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
        let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 4.0, thickest: Some(8.0), steps: 80, threads: 0 };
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
        let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: Some(4600.0), making: Making::default(), member: 4.0, thickest: None, steps: 45, threads: 0 };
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
        let l = Light { safety: 1.5, weighs: None, once: false, still: vec![(end, 0.5)], still_in: vec![], above: None, making: Making::default(), member: 3.0, thickest: None, steps: 30, threads: 0 };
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
        let l = Light { safety: 1.5, weighs: None, once: false, still: vec![(top, 0.2)], still_in: vec![], above: None, making: Making::default(), member: 3.0, thickest: None, steps: 60, threads: 0 };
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
        let l = Light { safety: 1.5, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member: 2.0, thickest: None, steps: 60, threads: 0 };
        assert_eq!(lightest(&p, &l, &AtomicBool::new(false), &mut |g| g.step < 3).unwrap_err(), construct_fea::STOPPED);
        assert_eq!(lightest(&p, &l, &AtomicBool::new(true), &mut |_| true).unwrap_err(), construct_fea::STOPPED);
    }

    /// A bar 100 long whose sides lie on frictionless planes, held along x at one or both ends, warmer by `rise`.
    fn warm_bar(both: bool, rise: f64, solid: Vec<TriMesh>, load: Load, cell: f64, wide: f64) -> Problem {
        let size = v(100.0, wide, wide);
        let part = block(DVec3::ZERO, size);
        let side = |a: usize, at: f64| -> Patch { (0..part.triangle_count()).map(|t| part.tri(t)).filter(|t| t.iter().all(|p| (p[a] - at).abs() < 1e-6)).collect() };
        let mut sliding = vec![SlidingSupport::new(side(0, 0.0), true, false, false), SlidingSupport::new(side(1, 0.0), false, true, false), SlidingSupport::new(side(2, 0.0), false, false, true)];
        if both {
            sliding.push(SlidingSupport::new(side(0, 100.0), true, false, false));
        }
        let heat = (rise != 0.0).then_some(Heat { rise: TemperatureField::Uniform(rise), yield_strength: None });
        Problem { part, material: STEEL, cell, cases: vec![Case { name: "warm".into(), weight: 1.0, fixed: vec![], sliding, loads: vec![load], heat }], solid, apart: vec![], empty: vec![], together: vec![] }
    }

    fn safe(safety: f64, member: f64, steps: usize) -> Light {
        Light { safety, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member, thickest: None, steps, threads: 8 }
    }

    /// Held at both ends it is pressed with E alpha dT, whatever its thickness: 240 MPa for 100 K. At safety 2 nothing
    /// helps, and that is said; for 40 K it is 96 of 125 MPa.
    #[test]
    fn no_material_helps_against_heat_between_two_walls() {
        let little = Load::Within { body: block(v(45.0, 0.0, 0.0), v(55.0, 20.0, 20.0)), force: v(100.0, 0.0, 0.0), at: v(50.0, 10.0, 10.0), moment: DVec3::ZERO };
        for (rise, holds) in [(100.0, false), (40.0, true)] {
            let r = lightest(&warm_bar(true, rise, vec![], little.clone(), 5.0, 20.0), &safe(2.0, 7.5, 40), &AtomicBool::new(false), &mut |_| true).unwrap();
            let alone = r.checked[0].heat_alone.unwrap();
            println!("{rise} K: {:?}, kept {:.2}", r.checked, r.outcome.kept);
            assert_eq!(r.holds, holds);
            // an even bar has it everywhere; one with a thinner place more there, never less
            assert!(alone > 0.999 * 200_000.0 * 12e-6 * rise && (!holds || alone < 125.0), "{alone}");
        }
        // the yield stress there is what is said
        let mut p = warm_bar(true, 40.0, vec![], little, 5.0, 20.0);
        p.cases[0].heat.as_mut().unwrap().yield_strength = Some(150.0);
        let r = lightest(&p, &safe(2.0, 7.5, 40), &AtomicBool::new(false), &mut |_| true).unwrap();
        assert!(!r.holds && (r.checked[0].safety * r.checked[0].stress / 150.0 - 1.0).abs() < 1e-9);
        // heat alone asks for nothing
        p.cases[0].loads.clear();
        assert!(lightest(&p, &safe(2.0, 7.5, 5), &AtomicBool::new(false), &mut |_| true).unwrap_err().contains("heat alone"));
    }

    /// Free to grow, heat does nothing: the same design as without.
    #[test]
    fn a_bar_that_can_grow_is_as_without_heat() {
        let pull = Load::Within { body: block(v(95.0, 0.0, 0.0), v(100.0, 20.0, 20.0)), force: v(10_000.0, 0.0, 0.0), at: v(97.5, 10.0, 10.0), moment: DVec3::ZERO };
        let [cold, warm] = [0.0, 200.0].map(|rise| lightest(&warm_bar(false, rise, vec![], pull.clone(), 5.0, 20.0), &safe(2.0, 7.5, 60), &AtomicBool::new(false), &mut |_| true).unwrap());
        println!("{:.2} g {:?}\n{:.2} g {:?}", cold.mass, cold.checked, warm.mass, warm.checked);
        assert!(cold.holds && warm.holds && warm.checked[0].heat_alone.unwrap() < 1e-3 && cold.checked[0].heat_alone.is_none());
        assert!((warm.mass / cold.mass - 1.0).abs() < 0.03 && (warm.checked[0].stress / cold.checked[0].stress - 1.0).abs() < 0.1);
    }

    /// A force F in the middle of a bar between two walls, that cannot leave either: the cells on its planes stay, s mm² all
    /// along. Its halves are as long as each other, so their stresses add up to -2 E alpha dT. The pressed half is at -125
    /// and the other, no thicker than it has to be, at 125 - 2 E alpha dT: with 50 MPa of heat that is 25, and both areas
    /// together are (F - 25 s) / 125 + s = F / 125 + 0.8 s. Without heat they are F / 125.
    #[test]
    #[ignore = "a minute optimised"]
    fn heat_and_a_force_add_up() {
        let force = 40_000.0;
        let push = Load::Within { body: block(v(45.0, 0.0, 0.0), v(55.0, 40.0, 40.0)), force: v(force, 0.0, 0.0), at: v(50.0, 20.0, 20.0), moment: DVec3::ZERO };
        for rise in [0.0, 50.0 / 2.4] {
            let r = lightest(&warm_bar(true, rise, vec![block(v(45.0, 0.0, 0.0), v(55.0, 40.0, 40.0))], push.clone(), 2.5, 40.0), &safe(2.0, 5.0, 200), &AtomicBool::new(false), &mut |_| true).unwrap();
            let o = &r.outcome;
            let area = |i: usize, c: &[bool]| (0..c.len()).filter(|e| e % o.dims[0] == i && c[*e]).count() as f64 * 6.25;
            let areas: Vec<f64> = (0..o.dims[0]).map(|i| area(i, &o.solid)).collect();
            let skin = area(9, &o.kept_cells);
            println!("{rise:.2} K: {:?} after {}, {:?}, skin {skin}: {areas:?}", o.why, o.steps, r.checked);
            assert!(r.holds);
            let both = areas[9] + areas[30];
            if rise == 0.0 {
                // alike, and hardly more than the skins
                assert!(both < 1.15 * 2.0 * skin && (areas[9] / areas[30] - 1.0).abs() < 0.1, "{both}");
            } else {
                // stress gathers where the bar leaves the plate, so more than by hand, but as it says: only the pressed half
                let least = force / 125.0 + 0.8 * skin;
                assert!(both >= least && both < 1.6 * least && areas[9] < 1.05 * skin, "{both} {least}");
            }
        }
    }

    fn strong(weighs: f64, member: f64, steps: usize) -> Light {
        Light { weighs: Some(Most::Grams(weighs)), ..safe(1.0, member, steps) }
    }

    /// A tie of an even section is the strongest: what its middle 40 mm may weigh gives the section, and that the stress,
    /// 10,000 N / 200 mm² = 50 MPa and a safety of 5. Stress gathers where it leaves the plates, so it comes to less.
    #[test]
    fn the_strongest_tie_for_its_weight() {
        let p = tie(2.5);
        let ends = 2.0 * 5.0 * 400.0 * 7.85e-3;
        let w = ends + 200.0 * 40.0 * 7.85e-3;
        let r = lightest(&p, &strong(w, 5.0, 100), &AtomicBool::new(false), &mut |_| true).unwrap();
        println!("{:.2} of {w:.2} g, safety {:.3}, {:?} after {}", r.mass, r.safety(), r.outcome.why, r.outcome.steps);
        assert!(r.holds && r.mass <= w * (1.0 + 1e-9) && r.mass > 0.95 * w && r.safety() > 3.4 && r.safety() < 5.0);
        // less than the plates weigh is no weight for a tie
        let no = |w: f64| lightest(&p, &strong(w, 5.0, 5), &AtomicBool::new(false), &mut |_| true).unwrap_err();
        assert!(no(30.0).contains("weighs") && no(0.0).contains("more than 0 g") && no(f64::NAN).contains("more than 0 g"));
        // half as much allowed movement as it needs is no design that holds, however strong
        let far = block(v(45.0, 0.0, 0.0), v(50.0, 20.0, 20.0));
        let tight = Light { still_in: vec![(far, 0.5 * r.checked[0].movement)], ..strong(w, 5.0, 30) };
        assert!(lightest(&p, &tight, &AtomicBool::new(false), &mut |_| true).map_or(true, |r| !r.holds));
    }

    /// A cantilever 10 wide and 30 high: at its root nothing is better than the full section, W = b h² / 6 = 1,500 mm³ under
    /// 1,000 N times 60 mm, 40 MPa, and as its cells tell the stress of their middles 27.5 / 30 of that: a safety of 6.82.
    /// Seven tenths of the weight do as well, as the moment gets less towards the end.
    #[test]
    #[ignore = "half a minute optimised"]
    fn the_strongest_cantilever_keeps_its_root() {
        let p = arm(v(60.0, 10.0, 30.0), 2.5, &[v(0.0, 0.0, -1000.0)]);
        let w = 0.7 * 60.0 * 10.0 * 30.0 * 7.85e-3;
        let r = lightest(&p, &strong(w, 5.0, 150), &AtomicBool::new(false), &mut |_| true).unwrap();
        let best = 250.0 * 1500.0 / 60_000.0 * 30.0 / 27.5;
        println!("{:.1} of {w:.1} g: safety {:.3} of {best:.3}", r.mass, r.safety());
        assert!(r.holds && r.mass <= w * (1.0 + 1e-9) && r.safety() > 0.95 * best && r.safety() < 1.02 * best);
    }

    /// Stopped while it looks for something better it still has the best until then, and says that it was stopped.
    #[test]
    fn the_strongest_so_far_is_kept() {
        let p = tie(5.0);
        let l = strong(90.0, 7.5, 20);
        let whole = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        println!("{:.1} g {:.2} {} {:?}", whole.mass, whole.safety(), whole.outcome.steps, whole.outcome.why);
        assert!(whole.holds && whole.outcome.steps > 40 && whole.outcome.why == Why::Settled);
        // the same weight as a share of the room, which is 50 by 20 by 20
        let same = lightest(&p, &Light { weighs: Some(Most::Share(90.0 / (50.0 * 400.0 * 7.85e-3))), ..l.clone() }, &AtomicBool::new(false), &mut |_| true).unwrap();
        assert_eq!(same.outcome.solid, whole.outcome.solid);
        // the steps are told as those of one run
        let mut steps = vec![];
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |g| { steps.push((g.step, g.steps)); g.step < 45 }).unwrap();
        assert!(r.holds && r.outcome.why == Why::Stopped && r.safety() <= whole.safety() + 1e-9 && steps.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 == w[1].1), "{steps:?}");
        assert_eq!(steps.last().unwrap().0, 45);
        // before anything was found there is nothing
        assert_eq!(lightest(&p, &l, &AtomicBool::new(false), &mut |g| g.step < 2).unwrap_err(), construct_fea::STOPPED);
    }

    /// Turned round: what the lightest for a safety factor weighs gives that factor again. From 4 % less to 28 % more was
    /// measured, eight of nine no more than 3 % less; the lightest itself weighs 2 % more or less from one factor to the next.
    #[test]
    #[ignore = "four minutes optimised"]
    fn the_strongest_for_what_the_lightest_weighs() {
        for (name, p) in [("tie", tie(2.5)), ("cantilever", arm(v(60.0, 10.0, 30.0), 2.5, &[v(0.0, 0.0, -1000.0)])), ("two ways", arm(v(60.0, 10.0, 30.0), 2.5, &[v(0.0, 0.0, -1000.0), v(4000.0, 300.0, 0.0)]))] {
            for safety in [1.5, 2.5, 3.5] {
                let l = lightest(&p, &safe(safety, 5.0, 150), &AtomicBool::new(false), &mut |_| true).unwrap();
                let r = lightest(&p, &strong(l.mass, 5.0, 150), &AtomicBool::new(false), &mut |_| true).unwrap();
                println!("{name} {safety}: lightest {:.1} g {:.3}; strongest {:.1} g {:.3}, {:.1} % {:?} {}", l.mass, l.safety(), r.mass, r.safety(), 100.0 * (r.safety() / l.safety() - 1.0), r.outcome.why, r.outcome.steps);
                assert!(l.holds && r.holds && r.mass <= l.mass * (1.0 + 1e-9) && r.safety() > 0.95 * l.safety());
            }
        }
    }

    /// A tie printed standing, pulled along the way up: with a strength of half across its layers it needs twice the section,
    /// 160 mm² in the place of 80. Printed lying its layers are not pulled apart, and half as strong is as good.
    #[test]
    fn a_print_is_weaker_across_its_layers() {
        let making = |axis: usize, across: Option<f64>| Making { print: Some(Build { axis, down: false, overhang: 45.0 }), across, ..Default::default() };
        let of = |axis, across| {
            let r = lightest(&tie(2.5), &Light { making: making(axis, across), ..safe(2.0, 5.0, 100) }, &AtomicBool::new(false), &mut |_| true).unwrap();
            let o = &r.outcome;
            let area = (0..o.solid.len()).filter(|e| e % o.dims[0] == 10 && o.solid[*e]).count() as f64 * 6.25;
            println!("up along {axis}, {across:?} across: {:.1} g, middle {area} mm², {:?} {:?}", r.mass, r.checked[0], o.why);
            assert!(r.holds);
            (area, r)
        };
        let (known, weak) = (of(0, Some(1.0)), of(0, Some(0.5)));
        let known = known.0;
        assert!(known < 160.0 && weak.0 >= 160.0 && weak.0 < 260.0, "{known} {}", weak.0);
        // 125 MPa halved, and the safety is that across the layers
        let c = &weak.1.checked[0];
        assert!(c.across.unwrap() <= 62.5 && (c.safety * c.across.unwrap() / 125.0 - 1.0).abs() < 1e-9);
        assert!(of(1, Some(0.5)).0 < 150.0);
        assert!(of(1, None).1.checked[0].across.is_none());
        let no = |across| lightest(&tie(2.5), &Light { making: across, ..safe(2.0, 5.0, 5) }, &AtomicBool::new(false), &mut |_| true).unwrap_err();
        assert!(no(making(0, Some(0.0))).contains("share") && no(making(0, Some(1.5))).contains("share") && no(Making { across: Some(0.5), ..Default::default() }).contains("only a print"));
    }

    /// A design with a few cells that have too much stress gets more round them, and is no other elsewhere. What has to be alike
    /// stays so, and what cannot be there is not.
    #[test]
    fn a_few_weak_cells_are_mended() {
        let p = tie(2.5);
        for making in [Making::default(), Making { mirror: [false, true, false], ..Default::default() }, Making { print: Some(Build { axis: 2, down: false, overhang: 45.0 }), ..Default::default() }] {
            let l = Light { making: making.clone(), ..safe(2.0, 5.0, 60) };
            let s = Settings { keep: 1.0, member: l.member, steps: l.steps, threads: 0, aim: Aim::Sum };
            let (mut m, origin) = Model::with(&p, &s, &[]).unwrap();
            m.make(&making, p.cell).unwrap();
            // a bar 4 cells wide and as high as the room, 200 mm² for the 80 it needs, with a notch down to 2 by 6 in its middle
            let n = m.dims;
            let x: Vec<f64> = (0..m.design.len()).map(|e| { let (i, j, k) = (e % n[0], e / n[0] % n[1], e / n[0] / n[1]); let notch = (9..11).contains(&i); if m.design[e] && if notch { (3..5).contains(&j) && k < 6 } else { (2..6).contains(&j) } { 1.0 } else { 0.0 } }).collect();
            let r = check(&p, &l, &m, &x, SHARP, (EVEN, 0.5), origin, &[1.0], &[], 1).unwrap();
            let own = r.before.clone().expect("it was mended");
            let first: Vec<bool> = m.shaped_at(&m.soft(&x), SHARP, EVEN, false).density.iter().map(|d| *d >= 0.5).collect();
            let more: Vec<usize> = (0..first.len()).filter(|e| r.outcome.solid[*e] && !first[*e]).collect();
            println!("{:.2} -> {:.2} with {} cells more", own[0].safety, r.safety(), more.len());
            assert!(own[0].safety < 2.0 && r.holds && r.safety() >= 2.0);
            // near the notch only, or beneath what is there
            assert!(!more.is_empty() && more.len() < 80 && more.iter().all(|e| (5..15).contains(&(e % n[0]))), "{more:?}");
            if making.mirror[1] {
                assert!((0..first.len()).all(|e| { let j = e / n[0] % n[1]; r.outcome.solid[e] == r.outcome.solid[e + (n[1] - 1 - j) * n[0] - j * n[0]] }));
            }
            if making.print.is_some() {
                assert!(unheld(&r.outcome.solid, n, 2, 1, 45.0).is_empty());
            }
        }
    }
}
