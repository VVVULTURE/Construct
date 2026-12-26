//! A static study with elements that follow the surface: the supports and loads of a [`Study`], put on
//! the real faces of the part.

use super::fill::{Filled, Surface};
use super::large::Part;
use super::tet::{pull_in, solve_warm};
use super::*;

/// What such a study found.
#[derive(Debug, Clone)]
pub struct SurfaceResults {
    pub mesh: TetMesh,
    pub at: TetResults,
    pub max_displacement: f64,
    pub max_von_mises: f64,
    pub safety_factor: f64,
    pub mass_g: f64,
    /// The fewest elements there are through a wall, where fewer than three are, and how much of the
    /// outside is so thin (0 to 1).
    pub thin: Option<(usize, f64)>,
    /// How long its elements are, about (mm), and whether some were made smaller where the stress was in doubt.
    pub size: f64,
    pub finer: bool,
    /// Why the highest stress can be far off, in a few words to stand beside it.
    pub doubt: Option<String>,
    /// Set where the highest stress has no true value. The safety factor goes by the highest elsewhere then.
    pub elsewhere: Option<Elsewhere>,
    /// What to know before the figures are relied on.
    pub notes: Vec<String>,
}

/// How a refusal ends that smaller elements would settle.
const SMALLER: &str = "take a smaller size";

/// More of the volume than this may not be missing (%), and from this on it is told.
const MISSED: f64 = 5.0;
const TOLD: f64 = 1.0;

/// A study put on its elements, ready to be worked out.
pub(crate) struct Ready {
    pub fill: Filled,
    /// How much of the part's volume the elements miss (%).
    missed: f64,
    /// Where a hole is missing in them, and how much of its surface.
    hole: Option<Missed>,
    /// The same for small pieces of thin walls: the largest, and all of them added up.
    wall: Option<(Missed, f64)>,
    /// Whether a side of an element runs through the part's inside, where a bit of a thin wall is missing: smaller
    /// elements beside it would take that for a crack.
    notched: bool,
    /// Node, direction and how far it is moved.
    pub given: Vec<(u32, usize, f64)>,
    pub force: Vec<DVec3>,
    /// How much warmer each node is.
    pub warm: Option<Vec<f64>>,
}

/// Fills the part with elements about `study.cell` long and puts supports and loads on their nodes.
pub(crate) fn ready(part: &TriMesh, study: &Study) -> Result<Ready, String> {
    ready_on(part, study, None)
}

fn ready_on(part: &TriMesh, study: &Study, made: Option<Filled>) -> Result<Ready, String> {
    ready_for(part, study, made, true)
}

/// `rests`: it has to be held so that it can lie still.
fn ready_for(part: &TriMesh, study: &Study, made: Option<Filled>, rests: bool) -> Result<Ready, String> {
    let m = &study.material;
    if !(m.youngs > 0.0 && m.poisson > -1.0 && m.poisson < 0.5) {
        return Err("the material needs E > 0 and -1 < ν < 0.5".into());
    }
    if rests && study.fixed.is_empty() && study.sliding.is_empty() {
        return Err("hold at least one face fixed: an unsupported part has no single answer".into());
    }
    let size = study.cell;
    let real = construct_mesh::analyse(part, 45.0).volume;
    // about seven nodes for each cube of that size
    if size > 0.0 && 7.0 * real / size.powi(3) > 2.5e6 {
        return Err(format!("this takes about {:.0} million nodes, 2.5 are the most: take a larger size", 7e-6 * real / size.powi(3)));
    }
    let fill = match made {
        Some(f) => f,
        None => {
            doing(|| format!("dividing the part into elements of {size:.2} mm"));
            Filled::new(part, size, study.edges.as_deref())?
        }
    };
    go_on()?;
    let mesh = &fill.mesh;
    // what is thinner than the elements can be missed without a trace
    let missed = 100.0 * (1.0 - mesh.volume() / real);
    if missed.abs() > MISSED {
        return Err(format!("elements of {size} mm {} {:.0} % of the part's volume: take a smaller size", if missed > 0.0 { "miss" } else { "add" }, missed.abs()));
    }
    go_on()?;
    let (hole, wall) = overlooked(part, mesh, size);
    // a small piece less makes the part a few per cent softer; more can leave nothing of the wall
    if let Some(((at, area), _)) = wall.filter(|w| w.0.1 > (0.25 * size * size).max(study.feather)) {
        return Err(format!("elements of {size} mm leave out a thin wall near ({:.1}, {:.1}, {:.1}), {area:.1} mm² of its surface: take a smaller size", at.x, at.y, at.z));
    }
    let skin = Surface::new(part, 1.5 * size);
    let notched = mesh.sides.iter().any(|s| {
        let p = s.map(|n| mesh.nodes[n as usize]);
        let mid = (p[3] + p[4] + p[5]) * (4.0 / 9.0) - (p[0] + p[1] + p[2]) / 9.0;
        let way = |a: DVec3, b: DVec3, c: DVec3| (b - a).cross(c - a).normalize_or_zero();
        skin.nearest_of(mid).is_none_or(|(q, t)| { let t = skin.tris[t]; q.distance(mid) > NOTCH * size && way(t[0], t[1], t[2]).dot(way(p[0], p[1], p[2])) < 0.5 })
    });
    // to a face a node belongs that lies on it, edges and all
    let near = 0.02 * size;
    let on = |patch: &Patch| { let s = Surface::of(patch.clone(), size); move |p: DVec3| s.nearest_of(p).is_some_and(|q| q.0.distance(p) < near) };
    let mut hold = vec![0u8; mesh.nodes.len()];
    let mut held = |patch: &Patch, bits: u8| {
        let on = on(patch);
        // by whole sides, so that a face beside it is not held along its edge alone
        let mut any = false;
        for s in mesh.sides.iter().filter(|s| s.iter().all(|n| on(mesh.nodes[*n as usize]))) {
            s.iter().for_each(|n| hold[*n as usize] |= bits);
            any = true;
        }
        any
    };
    for p in &study.fixed {
        if !held(p, HOLD_ALL) {
            return Err("no elements lie on a supported face; try a smaller size".into());
        }
    }
    for s in &study.sliding {
        if s.hold == 0 || s.hold & !HOLD_ALL != 0 {
            return Err("a sliding support holds x, y or z".into());
        }
        if !s.patch.is_empty() && !held(&s.patch, s.hold) {
            return Err("no elements lie on a supported face; try a smaller size".into());
        }
    }
    for s in &study.sliding {
        let Some(body) = &s.body else { continue };
        let inside = within(body, &mesh.nodes);
        if !inside.contains(&true) {
            return Err("no elements lie in a body that is held; try a smaller size".into());
        }
        hold.iter_mut().zip(inside).filter(|h| h.1).for_each(|h| *h.0 |= s.hold);
    }
    let points: Vec<(DVec3, usize)> = mesh.nodes.iter().zip(&hold).flat_map(|(p, h)| (0..3).filter(move |a| h >> a & 1 != 0).map(move |a| (*p, a))).collect();
    if rests && let Some(free) = left_free(&points) {
        return Err(format!("the supports still let the whole part {free}, so there is no single answer; hold it in those directions as well"));
    }
    // each body of its own has to be held: together they may seem to be
    let body = bodies(mesh);
    let many = body.iter().filter(|b| **b != u32::MAX).max().map_or(0, |b| b + 1);
    let apart = solids(part);
    if (many as usize) < apart {
        return Err(format!("elements of {size} mm join bodies of the part that lie apart, or leave one out: {many} where there are {apart}: {SMALLER}"));
    }
    let whole = super::fill::by_sides(&mesh.tets.iter().map(|t| [t[0], t[1], t[2], t[3]]).collect::<Vec<_>>()).iter().max().map_or(0, |p| p + 1);
    if whole > many {
        return Err(format!("elements of {size} mm leave {whole} pieces that hang together by an edge or a corner alone, where a wall or a gap of the part is narrower than they are: take a smaller size"));
    }
    for b in 0..many {
        let own: Vec<(DVec3, usize)> = (0..mesh.nodes.len()).filter(|n| body[*n] == b).flat_map(|n| (0..3).filter(|a| hold[n] >> a & 1 != 0).map(|a| (mesh.nodes[n], a)).collect::<Vec<_>>()).collect();
        if rests && many > 1 && (own.is_empty() || left_free(&own).is_some()) {
            return Err(format!("the part is {many} separate bodies, and one of them is not held: hold each, or join them"));
        }
    }
    let given: Vec<(u32, usize, f64)> = hold.iter().enumerate().flat_map(|(n, h)| (0..3).filter(move |a| h >> a & 1 != 0).map(move |a| (n as u32, a, 0.0))).collect();
    let mut force = vec![DVec3::ZERO; mesh.nodes.len()];
    let whole = Surface::new(part, 1.5 * size);
    for l in &study.loads {
        let more = match l {
            Load::Gravity { acceleration } => {
                if !acceleration.is_finite() {
                    return Err("a gravity acceleration must be a finite number".into());
                }
                let q = *acceleration * (m.density * 1e-9);
                pull_in(mesh, |_| q)
            }
            Load::Pressure { patch, pressure } => {
                let own = Loaded::new(mesh, &whole, patch, near)?;
                let p = *pressure;
                let mut of = (DVec3::ZERO, DVec3::ZERO, 0.0);
                for t in patch {
                    let n = (t[1] - t[0]).cross(t[2] - t[0]) / 2.0;
                    of = (of.0 - n * p, of.1 - ((t[0] + t[1] + t[2]) / 3.0).cross(n * p), of.2 + n.length() * p.abs());
                }
                own.righted(mesh, own.push(mesh, |_, out| -out * p), of.0, of.1, of.2)
            }
            Load::Force { patch, force } => {
                let own = Loaded::new(mesh, &whole, patch, near)?;
                let q = *force / own.area;
                let area = |t: &[DVec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0;
                let mid = patch.iter().map(|t| (t[0] + t[1] + t[2]) / 3.0 * area(t)).sum::<DVec3>() / patch.iter().map(area).sum::<f64>();
                own.righted(mesh, own.push(mesh, |_, _| q), *force, mid.cross(*force), force.length())
            }
            Load::Remote { patch, force, at } => Loaded::new(mesh, &whole, patch, near)?.spread(mesh, *force, Some(*at), DVec3::ZERO)?,
            Load::Moment { patch, moment } => Loaded::new(mesh, &whole, patch, near)?.spread(mesh, DVec3::ZERO, None, *moment)?,
            Load::Within { body, force, at, moment } => {
                let places: std::cell::RefCell<Vec<DVec3>> = Default::default();
                let first = pull_in(mesh, |p| { places.borrow_mut().push(p); DVec3::ZERO });
                drop(first);
                let inside = within(body, &places.into_inner());
                if !inside.contains(&true) {
                    return Err("no elements lie in a loaded body; try a smaller size".into());
                }
                // the same places come in the same order again
                let count = std::cell::Cell::new(0);
                let mine = |v: DVec3| { let i = count.get(); count.set(i + 1); if inside[i] { v } else { DVec3::ZERO } };
                let sum = |f: &dyn Fn(DVec3) -> DVec3| { count.set(0); pull_in(mesh, |p| mine(f(p))) };
                let even = Even::of(&|f| sum(f).into_iter().sum())?;
                let (q, w) = even.by(*force, Some(*at), *moment)?;
                sum(&|p| q + w.cross(p - even.mid))
            }
        };
        if more.iter().any(|f| !f.is_finite()) {
            return Err("a load must be a finite number".into());
        }
        force.iter_mut().zip(more).for_each(|(a, b)| *a += b);
    }
    let warm = match &study.temperature {
        None => None,
        Some(TemperatureField::Uniform(t)) => Some(vec![*t; mesh.nodes.len()]),
        Some(TemperatureField::Nodes { .. }) => return Err("the temperatures of a heat study are on its cells: take cells for this study as well".into()),
    };
    Ok(Ready { fill, missed, hole, wall, notched, given, force, warm })
}

/// Works a study out with elements about `study.cell` long.
pub fn solve_on_surface(part: &TriMesh, study: &Study) -> Result<SurfaceResults, String> {
    let r = ready(part, study)?;
    let at = r.solve(study)?;
    told(study, r, at)
}

/// The stress is in doubt from this share of the highest on, so often are elements halved there, and down to this
/// share of their size.
const DOUBT: f64 = 0.05;
const ROUNDS: usize = 3;
const LEAST: f64 = 0.2;
/// The highest stress is settled when the last halving of elements changed it by no more than this (%).
const SETTLED: f64 = 5.0;
/// How the note on walls with few elements begins.
const WALL: &str = "a wall has only";
/// So deep in the part, by their size, a side of an element that looks another way than the surface is a notch and
/// no roughness.
const NOTCH: f64 = 0.05;

/// The same, then with smaller elements where the stress is in doubt, and there only. Where walls are thinner than
/// the elements, smaller ones are taken from the start.
pub fn solve_finer(part: &TriMesh, study: &Study) -> Result<SurfaceResults, String> {
    refined(part, study, None).map(|r| r.0)
}

/// The linear study with its smaller elements, then on these the same with large movement or yielding.
pub fn solve_beyond(part: &TriMesh, study: &Study, how: &Further) -> Result<(SurfaceResults, Way), String> {
    if study.temperature.is_some() {
        return Err("large movement and yielding do not take temperatures yet: leave them out".into());
    }
    refined(part, study, Some(how)).and_then(|(r, w)| Ok((r, w.ok_or("no steps were made")?)))
}

/// The elements for a study: as large as asked for, or smaller where walls or gaps are thinner than those.
fn sized(study: &Study, make: impl Fn(&Study) -> Result<Ready, String>) -> Result<(Study, Ready), String> {
    let mut study = study.clone();
    let asked = study.cell;
    let mut r = make(&study);
    let good = |r: &Result<Ready, String>| r.as_ref().is_ok_and(|r| !r.notched);
    for k in 1..=3 {
        if good(&r) || r.as_ref().is_err_and(|e| !e.ends_with(SMALLER)) {
            break;
        }
        let next = Study { cell: asked / 1.5f64.powi(k), ..study.clone() };
        let made = make(&next);
        if good(&made) || made.is_ok() && r.is_err() {
            (r, study) = (made, next);
        } else if made.is_err_and(|e| !e.ends_with(SMALLER)) {
            // (what was wrong at first is said, not that so many small ones are too many)
            break;
        }
    }
    Ok((study, r?))
}

fn refined(part: &TriMesh, study: &Study, how: Option<&Further>) -> Result<(SurfaceResults, Option<Way>), String> {
    let asked = study.cell;
    let (study, mut r) = sized(study, |s| ready(part, s))?;
    doing(|| format!("solving {} elements", r.fill.mesh.tets.len()));
    let mut at = r.solve(&study)?;
    let mut finer = false;
    let mut high = vec![];
    // (beside a notch smaller elements would find the stress of a crack)
    for round in 1..=if r.notched { 0 } else { ROUNDS } {
        go_on()?;
        let (split, top) = r.in_doubt(&at, study.cell);
        high.push(top);
        if split.is_empty() || !at.converged || r.fill.mesh.nodes.len() > 1_500_000 {
            break;
        }
        doing(|| format!("smaller elements where the stress changes fast, round {round} of at most {ROUNDS}"));
        r = ready_on(part, &study, Some(r.fill.finer(&split)))?;
        go_on()?;
        at = r.solve(&study)?;
        finer = true;
    }
    if finer {
        high.push(r.in_doubt(&at, study.cell).1);
    }
    let way = how.map(|h| solve_steps(&r.fill.mesh, &study.material, &r.given, &r.force, h)).transpose()?;
    go_on()?;
    let mut r = told(&study, r, at)?;
    r.finer = finer;
    if let [.., (a, _), (b, p)] = high[..] && finer {
        let change = 100.0 * (b / a - 1.0);
        if change.abs() > SETTLED {
            r.notes.insert(0, format!("the highest stress near ({:.1}, {:.1}, {:.1}) still {} by {:.0} % when the elements there were made smaller, so it is not settled: take a smaller size", p.x, p.y, p.z, if change > 0.0 { "rose" } else { "fell" }, change.abs()));
            r.doubt = Some("can be far off: it is not settled".into());
        } else if b >= 0.99 * r.elsewhere.as_ref().map_or(r.max_von_mises, |e| e.highest) {
            // smaller elements where it is the highest did not change it: that tells more than how many a wall has
            r.doubt = None;
            r.notes.retain(|n| !n.starts_with(WALL));
        }
    }
    if study.cell < asked {
        r.notes.insert(0, format!("elements of {:.2} mm were taken, as those of {asked:.2} mm are too large for the thinnest walls or gaps", study.cell));
    }
    Ok((r, way))
}

/// So many thicknesses away from a held edge or a sharp inner corner its stress is gone. Measured on a bar and a plate,
/// held at one end and pulled or bent: from 0.4 on the stress is at most 4 % above that of the bar and the same for
/// elements of a sixth and a tenth of the thickness, where at the edge itself it goes from 62 to 97 % above it.
const AWAY: f64 = 0.5;

/// The highest stress is where it has no true value: where that is, and the highest away from there.
#[derive(Debug, Clone)]
pub struct Elsewhere {
    pub what: &'static str,
    pub highest: f64,
    pub at: DVec3,
    /// Which nodes lie away from such places.
    pub away: Vec<bool>,
}

/// The slowest shapes a part swings in by itself, from its surface, held as a study has it or free: with its elements.
pub fn solve_swings(part: &TriMesh, study: &Study, count: usize) -> Result<(Swings, TetMesh, f64), String> {
    let bare = Study { loads: vec![], temperature: None, ..study.clone() };
    let (study, r) = sized(&bare, |s| ready_for(part, s, None, false))?;
    let hold: Vec<(u32, usize)> = r.given.iter().map(|g| (g.0, g.1)).collect();
    let s = super::vibration::swings(&r.fill.mesh, &study.material, &hold, count)?;
    Ok((s, r.fill.mesh, study.cell))
}

/// From so many steps on a study in time goes by shapes if it can, and by how many.
const MANY_STEPS: f64 = 20_000.0;
const SHAPES: usize = 24;

/// What a study in time found.
#[derive(Debug, Clone)]
pub struct CourseResults {
    pub mesh: TetMesh,
    pub course: Course,
    pub size: f64,
    pub mass_g: f64,
    /// How far it moves when the load rests on it, and the time of its slowest swing by that (mm, s), if it is held.
    pub rest: Option<(f64, f64)>,
    /// How many shapes it was put together from, if it was, and how much of the load's work they take up.
    pub shapes: Option<(usize, f64)>,
    /// The moment of the highest stress, and whether that is where it has no true value.
    pub top: usize,
    pub elsewhere: Option<Elsewhere>,
    pub notes: Vec<String>,
}

/// Follows a part through an event, from its surface. With `lasts` of 0 it looks for two swings of a part that is held,
/// or for as long as sound takes ten times through one that is not.
pub fn solve_course(part: &TriMesh, study: &Study, what: &Event) -> Result<CourseResults, String> {
    if study.temperature.is_some() {
        return Err("a study in time does not take temperatures: leave them out".into());
    }
    let held = !study.fixed.is_empty() || !study.sliding.is_empty();
    if !held && what.floor.is_none() && what.speed == DVec3::ZERO && study.loads.is_empty() {
        return Err("nothing happens: give it a load, a speed or a fall".into());
    }
    let asked = study.cell;
    let (study, r) = sized(study, |s| ready_for(part, s, None, held))?;
    let m = &r.fill.mesh;
    let mut what = what.clone();
    let mut rest = None;
    let mut lies = vec![];
    if held && r.force.iter().any(|f| *f != DVec3::ZERO) {
        doing(|| "working out how it lies at rest".into());
        let at = r.solve(&study)?;
        // as if it swung in the shape it has at rest (Rayleigh)
        let mass = super::dynamic::masses(m, study.material.density);
        let (work, moved) = at.displacement.iter().zip(&r.force).zip(&mass).fold((0.0, 0.0), |a, ((u, f), m)| (a.0 + u.dot(*f), a.1 + m * u.length_squared()));
        rest = Some((at.displacement.iter().map(|u| u.length()).fold(0.0, f64::max), std::f64::consts::TAU * (moved / work).sqrt()));
        lies = at.displacement;
    }
    if what.lasts == 0.0 {
        let (lo, hi) = m.nodes.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |a, p| (a.0.min(*p), a.1.max(*p)));
        let sound = (study.material.youngs / (study.material.density * 1e-9)).sqrt();
        what.lasts = rest.map_or(10.0 * (hi - lo).length() / sound, |r| 2.0 * r.1);
    }
    let hold: Vec<(u32, usize)> = r.given.iter().map(|g| (g.0, g.1)).collect();
    // slow swings take so many steps that the shapes a held part swings in are quicker, and exact in time
    let can = rest.is_some() && what.floor.is_none() && !what.large && what.speed == DVec3::ZERO && what.damping == 0.0 && what.step.is_none();
    if what.by == By::Shapes && !can {
        return Err("by its shapes only a held part can be followed that a load moves, without floor or speed".into());
    }
    let mut notes = vec![];
    let mut shapes = None;
    let mut course = None;
    if can && what.by != By::Steps {
        let part = Part::new(m, &study.material, false, None);
        let still = vec![DVec3::ZERO; m.nodes.len()];
        let step = super::dynamic::longest(m, |t| part.stiffness(t, &still), &super::dynamic::masses(m, study.material.density));
        if what.by == By::Shapes || what.lasts / step > MANY_STEPS {
            let (c, taken) = super::vibration::by_shapes(m, &study.material, &hold, &r.force, &lies, &what, SHAPES)?;
            if taken < 0.98 {
                notes.push(format!("the {SHAPES} slowest shapes take up {:.0} % of what the load does; the rest is taken to follow the load at once, where in truth it swings as well: close to where the load acts the stress can be higher", 100.0 * taken));
            }
            (course, shapes) = (Some(c), Some((SHAPES, taken)));
        }
    }
    let course = match course {
        Some(c) => c,
        None => solve_event(m, &study.material, &hold, &r.force, &what)?,
    };
    notes.extend(course.notes.clone());
    if study.cell < asked {
        notes.push(format!("elements of {:.2} mm were taken, as those of {asked:.2} mm are too large for the thinnest walls or gaps", study.cell));
    }
    if course.energy_off > 0.05 {
        notes.push(format!("{:.0} % of the energy went amiss: take a shorter step or smaller elements before relying on this", 100.0 * course.energy_off));
    }
    let high = |k: &Moment| k.von_mises.iter().copied().fold(0.0, f64::max);
    let top = (0..course.moments.len()).max_by(|a, b| high(&course.moments[*a]).total_cmp(&high(&course.moments[*b]))).unwrap_or(0);
    let elsewhere = r.elsewhere(&course.moments[top].von_mises, study.cell);
    Ok(CourseResults { shapes, top, elsewhere, size: study.cell, mass_g: m.volume() * study.material.density / 1000.0, rest, notes, course, mesh: r.fill.mesh })
}

impl Ready {
    /// The nodes round the outline of what is held so that it cannot thin out. A face that is only kept from moving
    /// straight on, as in the middle of an even part, has no such edge.
    fn held_edge(&self) -> std::collections::BTreeSet<u32> {
        let m = &self.fill.mesh;
        let mut held = vec![0u8; m.nodes.len()];
        self.given.iter().for_each(|g| held[g.0 as usize] |= 1 << g.1);
        let fast = |s: &[u32; 6]| {
            let p = [0, 1, 2].map(|k| m.nodes[s[k] as usize]);
            let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero().to_array();
            let all = s.iter().fold(HOLD_ALL, |a, n| a & held[*n as usize]);
            (0..3).any(|a| all >> a & 1 != 0 && n[a].abs() < 0.9)
        };
        let on: std::collections::BTreeSet<u32> = m.sides.iter().filter(|s| fast(s)).flatten().copied().collect();
        m.sides.iter().filter(|s| !fast(s)).flatten().filter(|n| on.contains(n)).copied().collect()
    }

    /// If the highest stress is at a held edge or in a sharp inner corner, that and the highest elsewhere.
    fn elsewhere(&self, von_mises: &[f64], size: f64) -> Option<Elsewhere> {
        use rayon::prelude::*;
        let m = &self.fill.mesh;
        let edge = self.held_edge();
        let corner: std::collections::BTreeSet<u32> = m.sides.iter().flatten().filter(|n| self.fill.sharp.within(m.nodes[**n as usize], 1e-3 * size)).copied().collect();
        // how thick the part is there: straight in from the free sides beside it
        let tris: Vec<[DVec3; 3]> = m.sides.iter().map(|s| [0, 1, 2].map(|k| m.nodes[s[k] as usize])).collect();
        let through = |t: &[DVec3; 3]| {
            let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
            let from = (t[0] + t[1] + t[2]) / 3.0 - n * (1e-6 * size);
            tris.iter().filter_map(|t| ray(from, -n, t)).fold(f64::INFINITY, f64::min)
        };
        let of = |set: &std::collections::BTreeSet<u32>| -> Vec<(DVec3, f64)> {
            let beside: Vec<(&[u32; 6], &[DVec3; 3])> = m.sides.iter().zip(&tris).filter(|(s, _)| s.iter().any(|n| set.contains(n)) && !s.iter().all(|n| set.contains(n))).collect();
            let cell = |p: DVec3| (p / size).floor().to_array().map(|v| v as i64);
            // one look for each way the sides face in a place of an element's size, and the least of them there: the
            // slanted side of a blunt edge looks along the part
            let mut looks: std::collections::BTreeMap<([i64; 3], [i64; 3]), &[DVec3; 3]> = Default::default();
            beside.iter().for_each(|(_, t)| { let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero(); looks.entry((cell(t[0]), (n * 2.0).round().to_array().map(|v| v as i64))).or_insert(t); });
            let looks: Vec<([i64; 3], f64)> = looks.into_par_iter().map(|(k, t)| (k.0, through(t))).collect();
            let mut thick: std::collections::HashMap<[i64; 3], f64> = Default::default();
            looks.into_iter().for_each(|(k, v)| { let t = thick.entry(k).or_insert(f64::INFINITY); *t = t.min(v); });
            let least = |p: DVec3| { let c = cell(p); (0..27).filter_map(|k| thick.get(&[c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1])).copied().fold(f64::INFINITY, f64::min) };
            let nodes: std::collections::BTreeSet<u32> = beside.iter().flat_map(|(s, _)| s.iter()).filter(|n| set.contains(n)).copied().collect();
            nodes.into_iter().map(|n| m.nodes[n as usize]).map(|p| (p, least(p))).filter(|v| v.1.is_finite()).collect()
        };
        let (edge, corner) = (of(&edge), of(&corner));
        let near = |p: DVec3, from: &[(DVec3, f64)]| from.iter().any(|(q, thick)| q.distance(p) < AWAY * thick);
        let top = (0..m.nodes.len()).max_by(|a, b| von_mises[*a].total_cmp(&von_mises[*b]))?;
        let what = if near(m.nodes[top], &edge) { "at the held edge" } else if near(m.nodes[top], &corner) { "in a sharp inner corner" } else { return None };
        let away: Vec<bool> = m.nodes.par_iter().map(|p| !near(*p, &edge) && !near(*p, &corner)).collect();
        let n = (0..m.nodes.len()).filter(|n| away[*n]).max_by(|a, b| von_mises[*a].total_cmp(&von_mises[*b]))?;
        Some(Elsewhere { what, highest: von_mises[n], at: m.nodes[n], away })
    }

    fn solve(&self, study: &Study) -> Result<TetResults, String> {
        solve_warm(&self.fill.mesh, &study.material, &self.given, &self.force, self.warm.as_deref(), study.tolerance, study.max_iterations)
    }

    /// The elements whose stress is in doubt by more than a share of the highest, and that with its place. Where stress has no
    /// bounds, at sharp inner corners and round what is held, smaller elements would settle nothing: those are left.
    fn in_doubt(&self, at: &TetResults, size: f64) -> (Vec<usize>, (f64, DVec3)) {
        use rayon::prelude::*;
        let m = &self.fill.mesh;
        let mut round: std::collections::HashMap<[i64; 3], Vec<DVec3>> = Default::default();
        let cell = |p: DVec3| (p / size).floor().to_array().map(|v| v as i64);
        for n in self.held_edge() {
            let p = m.nodes[n as usize];
            round.entry(cell(p)).or_default().push(p);
        }
        let close = |p: DVec3| {
            let c = cell(p);
            self.fill.sharp.within(p, size) || (0..27).any(|k| round.get(&[c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1]).is_some_and(|v| v.iter().any(|q| q.distance(p) < size)))
        };
        let near: Vec<bool> = m.nodes.par_iter().map(|p| close(*p)).collect();
        let top = (0..m.nodes.len()).filter(|n| !near[*n]).map(|n| (at.von_mises[n], m.nodes[n])).fold((0.0, DVec3::ZERO), |a, b| if b.0 > a.0 { b } else { a });
        let high = top.0;
        let split = (0..m.tets.len())
            .into_par_iter()
            .filter(|t| {
                let t4 = &m.tets[*t][..4];
                let long = (0..6).map(|k| { let [a, b] = super::tet::MIDDLE[k]; m.nodes[t4[a] as usize].distance(m.nodes[t4[b] as usize]) }).fold(0.0, f64::max);
                at.doubt[*t] > DOUBT * high && long > 2.0 * LEAST * size && !t4.iter().any(|n| near[*n as usize] || self.fill.sharp.fine_enough(m.nodes[*n as usize], long))
            })
            .collect();
        (split, top)
    }
}

/// What a study found, with what to know of it.
fn told(study: &Study, r: Ready, at: TetResults) -> Result<SurfaceResults, String> {
    let elsewhere = r.elsewhere(&at.von_mises, study.cell);
    let Ready { fill, missed, hole, wall, .. } = r;
    let Filled { mesh, left, sharp, .. } = fill;
    let (m, size) = (&study.material, study.cell);
    let max_von_mises = at.von_mises.iter().copied().fold(0.0, f64::max);
    let few = thin(&mesh);
    let thin = few.as_ref().map(|t| (t.0, t.1));
    let mut notes = vec![];
    if !at.converged {
        notes.push("the solver did not settle, so these numbers cannot be trusted".into());
    }
    if let Some((least, share)) = thin {
        notes.push(format!("{WALL} {least} element{} through it, on {:.0} % of the outside: the stress there can be far off; take a smaller size", if least == 1 { "" } else { "s" }, (100.0 * share).max(1.0)));
    }
    let top = (0..mesh.nodes.len()).max_by(|a, b| at.von_mises[*a].total_cmp(&at.von_mises[*b]));
    // whether that, or the one that counts, is on such a wall
    let counts = elsewhere.as_ref().map_or(top, |e| (0..mesh.nodes.len()).find(|n| mesh.nodes[*n] == e.at));
    let there = counts.and_then(|n| mesh.sides.iter().filter(|s| s.contains(&(n as u32))).flat_map(|s| &s[..3]).filter_map(|v| few.as_ref()?.2[*v as usize]).min());
    let top = top.map(|n| mesh.nodes[n]);
    if let Some(p) = top.filter(|p| sharp.within(*p, 0.75 * size)) {
        notes.push(format!("the highest stress is in a sharp inner corner, at ({:.1}, {:.1}, {:.1}): there it rises with every smaller size and has no true value; give the corner its real radius to judge it", p.x, p.y, p.z));
    }
    if missed.abs() > TOLD {
        notes.push(format!("the elements have {:.1} % {} volume than the part; a smaller size follows it better", missed.abs(), if missed > 0.0 { "less" } else { "more" }));
    }
    if let Some(((at, _), area)) = wall {
        notes.push(format!("a piece of a thin wall is missing in the elements near ({:.1}, {:.1}, {:.1}), {area:.1} mm² of the surface in all: the part is stiffer than this, and the stress there can be far off; take a smaller size", at.x, at.y, at.z));
    }
    if let Some((at, area)) = hole {
        notes.push(format!("something smaller than the elements, such as a hole or a slot, is missing in them near ({:.1}, {:.1}, {:.1}), {area:.1} mm² of it: take a smaller size if it matters", at.x, at.y, at.z));
    }
    if left > 0 {
        notes.push(format!("at {left} places a sharp edge of the part is blunt in the elements; a smaller size follows it"));
    }
    Ok(SurfaceResults {
        size,
        finer: false,
        doubt: there.map(|least| format!("can be far off: the wall there is only {least} element{} thick", if least == 1 { "" } else { "s" })),
        max_displacement: at.displacement.iter().map(|u| u.length()).fold(0.0, f64::max),
        max_von_mises,
        safety_factor: m.yield_strength / elsewhere.as_ref().map_or(max_von_mises, |e| e.highest),
        elsewhere,
        mass_g: mesh.volume() * m.density / 1000.0,
        thin,
        notes,
        mesh,
        at,
    })
}

/// A place on the part's surface that the elements miss, and how much there (mm²).
type Missed = (DVec3, f64);

/// Where most of the part's own surface has no outside of an element beside it that looks the same way: there a
/// small hole or slot was filled in (the first), or a thin wall left out (the second, the most in one place and all of them added up). The volume hardly tells that.
fn overlooked(part: &TriMesh, m: &TetMesh, size: f64) -> (Option<Missed>, Option<(Missed, f64)>) {
    use rayon::prelude::*;
    let sides: Vec<[DVec3; 3]> = m.sides.iter().flat_map(|s| { let p = s.map(|n| m.nodes[n as usize]); [[p[0], p[3], p[5]], [p[3], p[1], p[4]], [p[5], p[4], p[2]], [p[3], p[4], p[5]]] }).collect();
    let skin = Surface::of(sides, 0.6 * size);
    let missed: Vec<(DVec3, f64, DVec3)> = (0..part.triangle_count())
        .into_par_iter()
        .flat_map_iter(|t| {
            let [a, b, c] = part.tri(t);
            let n = (b - a).cross(c - a);
            // places no further apart than half an element
            let many = ((a.distance(b).max(b.distance(c)).max(c.distance(a)) / (0.5 * size)).ceil() as usize).clamp(1, 400);
            let area = n.length() / 2.0 / (many * many) as f64;
            let n = n.normalize_or_zero();
            let mut out = vec![];
            for i in 0..many {
                for j in 0..many - i {
                    for turned in [false, true] {
                        if turned && i + j + 1 >= many {
                            continue;
                        }
                        let k = if turned { 2.0 / 3.0 } else { 1.0 / 3.0 };
                        let p = a + (b - a) * ((i as f64 + k) / many as f64) + (c - a) * ((j as f64 + k) / many as f64);
                        if n != DVec3::ZERO && !skin.faces(p, n, 0.25 * size) {
                            out.push((p, area, n));
                        }
                    }
                }
            }
            out
        })
        .collect();
    // a wall is missing where there is no element just beneath the surface, a hole where one lies over it
    let beneath: Vec<DVec3> = missed.iter().map(|m| m.0 - m.2 * (0.02 * size)).collect();
    let there = within_these(&skin.tris, &beneath);
    let of = |hole: bool, least: f64| -> Option<Missed> {
        // what lies together counts together; single specks are the roughness of a mesh
        let mut by: std::collections::BTreeMap<[i64; 3], (DVec3, f64)> = Default::default();
        let mine = || missed.iter().zip(&there).filter(|m| *m.1 == hole).map(|m| (m.0.0, m.0.1));
        for (p, a) in mine() {
            let to = by.entry((p / (3.0 * size)).floor().to_array().map(|v| v as i64)).or_default();
            *to = (to.0 + p * a, to.1 + a);
        }
        let (p, a) = by.into_values().max_by(|a, b| a.1.total_cmp(&b.1)).filter(|m| m.1 > least * size * size)?;
        // a place that is missed, not one between them
        mine().map(|m| m.0).min_by(|x, y| x.distance_squared(p / a).total_cmp(&y.distance_squared(p / a))).map(|p| (p, a))
    };
    let all: f64 = missed.iter().zip(&there).filter(|m| !m.1).map(|m| m.0.1).sum();
    (of(true, 0.25), of(false, 0.0).filter(|_| all > 0.04 * size * size).map(|w| (w, all)))
}

/// How many closed surfaces a part has with material inside, so bodies that lie apart.
fn solids(part: &TriMesh) -> usize {
    let m = part.welded(part.slack());
    let mut to: Vec<u32> = (0..m.positions.len() as u32).collect();
    let root = |to: &mut Vec<u32>, mut a: u32| {
        while to[a as usize] != a {
            to[a as usize] = to[to[a as usize] as usize];
            a = to[a as usize];
        }
        a
    };
    let real = |t: &&[u32]| t[0] != t[1] && t[1] != t[2] && t[0] != t[2];
    for t in m.indices.chunks_exact(3).filter(real) {
        for k in 1..3 {
            let (x, y) = (root(&mut to, t[0]), root(&mut to, t[k]));
            to[x.max(y) as usize] = x.min(y);
        }
    }
    // volume, and how often each edge is run along one way more than the other: a closed one has none left
    let mut each: std::collections::HashMap<u32, (f64, std::collections::HashMap<(u32, u32), i32>)> = Default::default();
    for t in m.indices.chunks_exact(3).filter(real) {
        let e = each.entry(root(&mut to, t[0])).or_default();
        let p = [0, 1, 2].map(|k| DVec3::from(m.positions[t[k] as usize].map(f64::from)));
        e.0 += p[0].dot(p[1].cross(p[2])) / 6.0;
        (0..3).for_each(|k| { let (a, b) = (t[k], t[(k + 1) % 3]); *e.1.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 } });
    }
    each.values().filter(|e| e.0 > 0.0 && e.1.values().all(|n| *n == 0)).count()
}

/// How far along `way` a line from `p` meets a triangle.
fn ray(p: DVec3, way: DVec3, t: &[DVec3; 3]) -> Option<f64> {
    let (a, b) = (t[1] - t[0], t[2] - t[0]);
    let h = way.cross(b);
    let d = a.dot(h);
    let s = p - t[0];
    let (u, q) = (s.dot(h) / d, s.cross(a));
    let (v, far) = (way.dot(q) / d, b.dot(q) / d);
    (d.abs() > 1e-300 && u >= -1e-9 && v >= -1e-9 && u + v <= 1.0 + 1e-9 && far > 1e-9).then_some(far)
}

/// Which body each node belongs to, by what hangs together through elements.
fn bodies(m: &TetMesh) -> Vec<u32> {
    let mut to: Vec<u32> = (0..m.nodes.len() as u32).collect();
    let root = |to: &mut Vec<u32>, mut a: u32| {
        while to[a as usize] != a {
            to[a as usize] = to[to[a as usize] as usize];
            a = to[a as usize];
        }
        a
    };
    let mut used = vec![false; to.len()];
    for t in &m.tets {
        for n in t {
            used[*n as usize] = true;
            let (x, y) = (root(&mut to, t[0]), root(&mut to, *n));
            to[x.max(y) as usize] = x.min(y);
        }
    }
    let mut number = std::collections::HashMap::new();
    (0..to.len() as u32).map(|n| if used[n as usize] { let r = root(&mut to, n); let next = number.len() as u32; *number.entry(r).or_insert(next) } else { u32::MAX }).collect()
}

/// Which places lie in a closed mesh, by how often a line from each goes through it.
pub(crate) fn within(body: &TriMesh, places: &[DVec3]) -> Vec<bool> {
    within_these(&(0..body.triangle_count()).map(|t| body.tri(t)).collect::<Vec<_>>(), places)
}

fn within_these(tris: &[[DVec3; 3]], places: &[DVec3]) -> Vec<bool> {
    use rayon::prelude::*;
    // a slant that no edge is likely to have
    let way = DVec3::new(0.571_93, 0.309_17, 0.759_81);
    places
        .par_iter()
        .map(|p| {
            tris.iter()
                .filter(|t| {
                    let (a, b) = (t[1] - t[0], t[2] - t[0]);
                    let h = way.cross(b);
                    let d = a.dot(h);
                    let s = *p - t[0];
                    let u = s.dot(h) / d;
                    let q = s.cross(a);
                    let v = way.dot(q) / d;
                    d != 0.0 && u >= 0.0 && v >= 0.0 && u + v <= 1.0 && b.dot(q) / d > 0.0
                })
                .count()
                % 2
                == 1
        })
        .collect()
}

/// The sides a face of the part is made of.
struct Loaded {
    sides: Vec<[u32; 6]>,
    area: f64,
}

impl Loaded {
    fn new(m: &TetMesh, whole: &Surface, patch: &Patch, near: f64) -> Result<Loaded, String> {
        let face = Surface::of(patch.clone(), 0.5f64.max(8.0 * near));
        let middle = |s: &[u32; 6]| { let p = [0, 1, 2].map(|k| m.nodes[s[k] as usize]); let q = [3, 4, 5].map(|k| m.nodes[s[k] as usize]); (q[0] + q[1] + q[2]) * (4.0 / 9.0) - (p[0] + p[1] + p[2]) / 9.0 };
        // the middle of a side lies on the face, or no further off it than the part's own surface is
        let sides: Vec<[u32; 6]> = m
            .sides
            .iter()
            .filter(|s| {
                let p = middle(s);
                let far = whole.nearest_of(p).map_or(0.0, |q| q.0.distance(p));
                face.nearest_of(p).is_some_and(|q| q.0.distance(p) <= far + near)
            })
            .copied()
            .collect();
        let area = push_on(m, &sides, |_, _| DVec3::X).iter().map(|f| f.x).sum();
        if sides.is_empty() || !(area > 0.0) {
            return Err("no elements lie on a loaded face; try a smaller size".into());
        }
        Ok(Loaded { sides, area })
    }

    fn push(&self, m: &TetMesh, q: impl Fn(DVec3, DVec3) -> DVec3) -> Vec<DVec3> {
        push_on(m, &self.sides, q)
    }

    /// Where an edge stayed blunt the elements have a little less of the face on one side: this puts right what that
    /// takes from the force and its moment about the origin. `most` is the whole load, to tell a little from a lot.
    fn righted(&self, m: &TetMesh, mut have: Vec<DVec3>, force: DVec3, moment: DVec3, most: f64) -> Vec<DVec3> {
        let (f, t) = have.iter().zip(&m.nodes).fold((DVec3::ZERO, DVec3::ZERO), |(f, t), (v, p)| (f + *v, t + p.cross(*v)));
        if (force - f).length() < 0.1 * most && let Ok(more) = self.spread(m, force - f, Some(DVec3::ZERO), moment - t) && more.iter().all(|v| v.is_finite()) {
            have.iter_mut().zip(more).for_each(|(a, b)| *a += b);
        }
        have
    }

    fn spread(&self, m: &TetMesh, force: DVec3, at: Option<DVec3>, moment: DVec3) -> Result<Vec<DVec3>, String> {
        let even = Even::of(&|f| self.push(m, |p, _| f(p)).into_iter().sum())?;
        let (q, w) = even.by(force, at, moment)?;
        Ok(self.push(m, |p, _| q + w.cross(p - even.mid)))
    }
}

/// What it takes to spread a force and a moment over something as evenly as can be: q + w × r.
struct Even {
    size: f64,
    mid: DVec3,
    inertia: nalgebra::Matrix3<f64>,
}

impl Even {
    /// `sum` adds up a function over it.
    #[allow(clippy::type_complexity)]
    fn of(sum: &dyn Fn(&dyn Fn(DVec3) -> DVec3) -> DVec3) -> Result<Even, String> {
        let size = sum(&|_| DVec3::X).x;
        if !(size > 0.0) {
            return Err("a load acts on nothing; try a smaller size".into());
        }
        let mid = sum(&|p| p) / size;
        let own = sum(&|p| (p - mid) * (p - mid));
        let mixed = sum(&|p| { let r = p - mid; DVec3::new(r.x * r.y, r.y * r.z, r.z * r.x) });
        let inertia = nalgebra::Matrix3::new(own.y + own.z, -mixed.x, -mixed.z, -mixed.x, own.x + own.z, -mixed.y, -mixed.z, -mixed.y, own.x + own.y);
        Ok(Even { size, mid, inertia })
    }

    fn by(&self, force: DVec3, at: Option<DVec3>, moment: DVec3) -> Result<(DVec3, DVec3), String> {
        let moment = moment + at.map_or(DVec3::ZERO, |at| (at - self.mid).cross(force));
        let w = self.inertia.try_inverse().ok_or("a load acts on too small a face for this size")? * nalgebra::Vector3::new(moment.x, moment.y, moment.z);
        Ok((force / self.size, DVec3::new(w.x, w.y, w.z)))
    }
}

/// Where walls have fewer than three elements through them: the fewest, the share of the outer corners, and how many
/// at each.
#[allow(clippy::type_complexity)]
fn thin(m: &TetMesh) -> Option<(usize, f64, Vec<Option<usize>>)> {
    let n = m.nodes.len();
    let mut out = vec![DVec3::ZERO; n];
    for s in &m.sides {
        let p = [0, 1, 2].map(|k| m.nodes[s[k] as usize]);
        let w = (p[1] - p[0]).cross(p[2] - p[0]);
        s[..3].iter().for_each(|v| out[*v as usize] += w);
    }
    let mut beside: Vec<Vec<u32>> = vec![vec![]; n];
    for t in &m.tets {
        t[..4].iter().for_each(|a| beside[*a as usize].extend(&t[..4]));
    }
    beside.iter_mut().for_each(|b| { b.sort_unstable(); b.dedup() });
    let across = |v: usize| -> Option<usize> {
        let up = out[v].normalize();
        let other = |w: u32| { let (p, o) = (m.nodes[w as usize] - m.nodes[v], out[w as usize]); o != DVec3::ZERO && o.normalize().dot(up) < -0.7 && p.normalize_or_zero().dot(up) < -0.7 };
        if beside[v].iter().any(|w| other(*w)) {
            return Some(1);
        }
        beside[v].iter().flat_map(|w| &beside[*w as usize]).any(|w| other(*w)).then_some(2)
    };
    let on = |v: &usize| out[*v] != DVec3::ZERO && !beside[*v].is_empty();
    let few: Vec<Option<usize>> = (0..n).map(|v| if on(&v) { across(v) } else { None }).collect();
    let share = few.iter().flatten().count() as f64 / (0..n).filter(on).count() as f64;
    few.iter().flatten().min().map(|k| (*k, share, few.clone()))
}

#[cfg(test)]
mod tests {
    use super::super::fill::{filled, tests::block};
    use super::*;

    fn faces(m: &TriMesh, on: impl Fn(DVec3) -> bool) -> Patch {
        (0..m.triangle_count()).map(|t| m.tri(t)).filter(|t| t.iter().all(|p| on(*p))).collect()
    }

    fn bar() -> (TriMesh, Study) {
        let b = block(DVec3::ZERO, DVec3::new(60.0, 10.0, 10.0));
        let mut s = Study::new(Material::STEEL, 4.0);
        // held so that it can thin out: the stress is the same everywhere
        s.sliding = vec![SlidingSupport::new(faces(&b, |p| p.x < 1e-6), true, false, false), SlidingSupport::new(faces(&b, |p| p.y < 1e-6), false, true, false), SlidingSupport::new(faces(&b, |p| p.z < 1e-6), false, false, true)];
        (b, s)
    }

    /// Pulled by 1000 N a bar of 10 × 10 has 10 MPa everywhere and grows by F L / E A; pressed on by 10 MPa
    /// the same the other way; warmed by 50 K and free it has none.
    #[test]
    fn a_bar_is_right_under_each_even_load() {
        let (b, s) = bar();
        let end = faces(&b, |p| p.x > 60.0 - 1e-6);
        for (load, pull) in [(Load::Force { patch: end.clone(), force: DVec3::X * 1000.0 }, 10.0), (Load::Pressure { patch: end.clone(), pressure: 10.0 }, -10.0)] {
            let r = solve_on_surface(&b, &Study { loads: vec![load], ..s.clone() }).unwrap();
            assert!(r.at.stress.iter().all(|s| (s[0] - pull).abs() < 1e-5 && s[1..].iter().all(|v| v.abs() < 1e-5)), "{:?}", r.at.stress[0]);
            assert!((r.max_displacement - (0.003f64.powi(2) + 2.0 * (0.3 * 0.0005f64).powi(2)).sqrt()).abs() < 1e-8, "{}", r.max_displacement);
            assert!((r.safety_factor - 25.0).abs() < 1e-4 && (r.mass_g - 47.1).abs() < 1e-6);
        }
        let r = solve_on_surface(&b, &Study { temperature: Some(TemperatureField::Uniform(50.0)), loads: vec![], ..s.clone() }).unwrap();
        // (von Mises alone would not see a stress that is alike all round)
        assert!(r.at.stress.iter().flatten().all(|s| s.abs() < 1e-4), "{:?}", r.at.stress[0]);
        // held at both ends it cannot grow along: E α ΔT = 120 MPa of pressure
        let mut both = Study { temperature: Some(TemperatureField::Uniform(50.0)), loads: vec![], ..s };
        both.sliding.push(SlidingSupport::new(end, true, false, false));
        let h = solve_on_surface(&b, &both).unwrap();
        assert!(h.at.stress.iter().all(|s| (s[0] + 120.0).abs() < 1e-4 && s[1..].iter().all(|v| v.abs() < 1e-4)), "{:?}", h.at.stress[0]);
        assert!((r.max_displacement - 12e-6 * 50.0 * DVec3::new(60.0, 10.0, 10.0).length()).abs() < 1e-7);
    }

    /// Hung up by one end under 1000 g it carries what hangs below: ρ a (L - x), 4.620 MPa at the top.
    #[test]
    fn a_hanging_bar_carries_its_own_weight() {
        let (b, s) = bar();
        // (if it thinned out, more so where it carries more, its held end could not stay flat)
        let material = Material { poisson: 0.0, ..Material::STEEL };
        let r = solve_on_surface(&b, &Study { material, loads: vec![Load::Gravity { acceleration: DVec3::X * 9_810_000.0 }], ..s }).unwrap();
        let off = r.mesh.nodes.iter().zip(&r.at.stress).map(|(p, s)| (s[0] - 7.85e-9 * 9.81e6 * (60.0 - p.x)).abs()).fold(0.0, f64::max);
        assert!(off < 1e-4 && (r.max_von_mises - 4.620_51).abs() < 1e-3, "{off} {}", r.max_von_mises);
    }

    /// The reactions are not asked: what is put on at the nodes has the force and the moment that were given.
    #[test]
    fn loads_have_the_force_and_moment_they_were_given() {
        let (b, _) = bar();
        let (mesh, _) = filled(&b, 4.0).unwrap();
        let whole = Surface::new(&b, 6.0);
        let own = Loaded::new(&mesh, &whole, &faces(&b, |p| p.x > 60.0 - 1e-6), 0.08).unwrap();
        assert!((own.area - 100.0).abs() < 1e-9);
        let (f, at, m) = (DVec3::new(10.0, -20.0, 30.0), DVec3::new(80.0, 3.0, -7.0), DVec3::new(100.0, 200.0, -50.0));
        let n = own.spread(&mesh, f, Some(at), m).unwrap();
        let (sum, about) = n.iter().zip(&mesh.nodes).fold((DVec3::ZERO, DVec3::ZERO), |(s, t), (f, p)| (s + *f, t + (*p - at).cross(*f)));
        assert!((sum - f).length() < 1e-9 && (about - m).length() < 1e-7, "{sum} {about}");
        let weight: DVec3 = pull_in(&mesh, |_| DVec3::Z * -2.0).into_iter().sum();
        assert!((weight.z + 2.0 * 6000.0).abs() < 1e-7);
        let inside = within(&block(DVec3::ZERO, DVec3::splat(1.0)), &[DVec3::splat(0.4), DVec3::new(0.4, 0.4, 1.2), DVec3::new(-0.2, 0.5, 0.5)]);
        assert_eq!(inside, [true, false, false]);
    }

    /// A pull or a push on a face acts at its middle, also where the elements have not all of it: a side less, and
    /// the bar would bend.
    #[test]
    fn a_blunt_edge_does_not_shift_a_load() {
        let (b, _) = bar();
        let (mesh, _) = filled(&b, 4.0).unwrap();
        let whole = Surface::new(&b, 6.0);
        let end = faces(&b, |p| p.x > 60.0 - 1e-6);
        let mut own = Loaded::new(&mesh, &whole, &end, 0.08).unwrap();
        let least = own.sides.iter().enumerate().max_by(|a, c| { let y = |s: &[u32; 6]| s[..3].iter().map(|n| mesh.nodes[*n as usize].y).sum::<f64>(); y(a.1).total_cmp(&y(c.1)) }).unwrap().0;
        own.sides.remove(least);
        own.area = push_on(&mesh, &own.sides, |_, _| DVec3::X).iter().map(|f| f.x).sum();
        let force = DVec3::X * 1000.0;
        let about = |n: &[DVec3]| n.iter().zip(&mesh.nodes).fold((DVec3::ZERO, DVec3::ZERO), |(s, t), (f, p)| (s + *f, t + (*p - DVec3::new(60.0, 5.0, 5.0)).cross(*f)));
        let before = own.push(&mesh, |_, _| force / own.area);
        assert!(own.area < 99.0 && about(&before).1.length() > 20.0);
        let (f, t) = about(&own.righted(&mesh, before, force, DVec3::new(60.0, 5.0, 5.0).cross(force), 1000.0));
        assert!((f - force).length() < 1e-9 && t.length() < 1e-7, "{f} {t}");
    }

    /// Round bodies with a known answer: a bar that is bent, M / W along it, as it lies along x and turned in space; and a ball-shaped
    /// hole in a block that is pulled, (27 - 15 ν) / (2 (7 - 5 ν)) times the stress far away (Southwell and Gough 1926, Goodier 1933).
    /// Elements that follow the surface have it to a few percent. Cubes do not, to either side: that is why they do not decide.
    #[test]
    fn round_bodies_have_the_stress_of_theory() {
        let made = |p: Vec<DVec3>, t: Vec<[u32; 3]>| TriMesh { positions: p.iter().map(|p| p.as_vec3().to_array()).collect(), indices: t.into_iter().flatten().collect() };
        let (r, long, force, n) = (5.0, 60.0, 100.0, 64u32);
        let mut p = vec![DVec3::ZERO, DVec3::X * long];
        for x in [0.0, long] {
            p.extend((0..n).map(|k| { let a = f64::from(k) / f64::from(n) * std::f64::consts::TAU; DVec3::new(x, r * a.cos(), r * a.sin()) }));
        }
        let t = (0..n).flat_map(|k| { let (a, b) = (2 + k, 2 + (k + 1) % n); [[0, b, a], [1, a + n, b + n], [a, b, b + n], [a, b + n, a + n]] }).collect();
        let bar = made(p, t);
        let mut cubes = vec![];
        for turn in [glam::DQuat::IDENTITY, glam::DQuat::from_rotation_z(0.35) * glam::DQuat::from_rotation_y(-0.55)] {
            let m = TriMesh { positions: bar.positions.iter().map(|p| (turn * DVec3::from(p.map(f64::from))).as_vec3().to_array()).collect(), indices: bar.indices.clone() };
            let along = |p: DVec3| (turn.inverse() * p).x;
            let mut s = Study::new(Material::STEEL, 2.5);
            s.fixed = vec![faces(&m, |p| along(p) < 1e-4)];
            s.loads = vec![Load::Remote { patch: faces(&m, |p| along(p) > long - 1e-4), force: turn * DVec3::Z * -force, at: turn * DVec3::X * long }];
            // away from both ends
            let share = |x: f64, v: f64| (x > 15.0 && x < 45.0).then(|| v / (force * (long - x) * 4.0 / (std::f64::consts::PI * r.powi(3))));
            let (on, c) = (solve_on_surface(&m, &s).unwrap(), solve(&m, &s).unwrap());
            let most = (0..on.mesh.nodes.len()).filter_map(|n| share(along(on.mesh.nodes[n]), on.at.von_mises[n])).fold(0.0, f64::max);
            cubes.push((0..c.elements.len()).filter_map(|e| share(along(c.element_centre(e)), c.von_mises[e])).fold(0.0, f64::max));
            println!("bar: {most:.3} of theory, cubes {:.3}", cubes[cubes.len() - 1]);
            assert!((most - 1.0).abs() < 0.02, "{most}");
        }
        assert!(cubes[0] < 0.85 && cubes[1] > 1.2 * cubes[0], "{cubes:?}");
        // a block of 40 with a hole of 5 round its middle
        let (half, r, u, w) = (20.0, 5.0, 48u32, 24u32);
        let mut p: Vec<DVec3> = (0..8).map(|i| DVec3::new(f64::from(i & 1), f64::from(i >> 1 & 1), f64::from(i >> 2)) * 2.0 * half - half).collect();
        let mut t: Vec<[u32; 3]> = vec![[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
        p.extend([DVec3::Z * r, DVec3::Z * -r]);
        p.extend((1..w).flat_map(|j| (0..u).map(move |i| { let (a, b) = (f64::from(i) / f64::from(u) * std::f64::consts::TAU, f64::from(j) / f64::from(w) * std::f64::consts::PI); r * DVec3::new(b.sin() * a.cos(), b.sin() * a.sin(), b.cos()) })));
        let at = |i: u32, j: u32| 10 + (j - 1) * u + i % u;
        for i in 0..u {
            t.extend([[8, at(i + 1, 1), at(i, 1)], [9, at(i, w - 1), at(i + 1, w - 1)]]);
            (1..w - 1).for_each(|j| t.extend([[at(i, j), at(i + 1, j), at(i + 1, j + 1)], [at(i, j), at(i + 1, j + 1), at(i, j + 1)]]));
        }
        let m = made(p, t);
        let mut s = Study::new(Material::STEEL, 2.0);
        s.sliding = (0..3).map(|a| SlidingSupport::new(faces(&m, |p| p[a] < 1e-4 - half), a == 0, a == 1, a == 2)).collect();
        s.loads = vec![Load::Force { patch: faces(&m, |p| p.x > half - 1e-4), force: DVec3::X * 100.0 * 4.0 * half * half }];
        let v = Material::STEEL.poisson;
        let (most, known) = (solve_on_surface(&m, &s).unwrap().at.stress.iter().map(|s| s[0]).fold(0.0, f64::max) / 100.0, (27.0 - 15.0 * v) / (2.0 * (7.0 - 5.0 * v)));
        println!("hole: {most:.3}, theory {known:.3}");
        // (the block is not endless, and the ball has flat sides)
        assert!(most / known > 0.98 && most / known < 1.06, "{most} {known}");
    }

    /// A block with a fin along its edge that ends in nothing, 1.5 mm out: a study refuses it, unless that much may be left out. Then it
    /// is the block without the fin.
    #[test]
    fn a_feather_can_be_left_out() {
        let line = [(0.0, 0.0), (30.0, 0.0), (30.0, 9.8), (31.5, 10.0), (0.0, 10.0)];
        let mut m = TriMesh::default();
        [0.0f32, 10.0].iter().for_each(|y| line.iter().for_each(|(x, z)| m.positions.push([*x as f32, *y, *z as f32])));
        for i in 0..5u32 {
            let k = (i + 1) % 5;
            m.indices.extend([i, k + 5, k, i, i + 5, k + 5]);
        }
        for t in [[0, 1, 2], [0, 2, 4], [2, 3, 4]] {
            m.indices.extend([t[0], t[2], t[1]].map(|v: u32| v + 5));
            m.indices.extend(t);
        }
        let mut s = Study::new(Material::STEEL, 2.0);
        s.fixed = vec![faces(&m, |p| p.x < 1e-6)];
        s.loads = vec![Load::Gravity { acceleration: DVec3::Z * -9810.0 }];
        assert!(solve_on_surface(&m, &s).unwrap_err().contains("leave out a thin wall"));
        s.feather = 40.0;
        let r = solve_on_surface(&m, &s).unwrap();
        let block = block(DVec3::ZERO, DVec3::new(30.0, 10.0, 10.0));
        let plain = solve_on_surface(&block, &Study { fixed: vec![faces(&block, |p| p.x < 1e-6)], ..s.clone() }).unwrap();
        // (how far it moves is told at the tip of what is left of the fin, 1.5 mm further out)
        println!("highest {:.4e}, the block {:.4e}", r.max_von_mises, plain.max_von_mises);
        assert!((r.max_von_mises / plain.max_von_mises - 1.0).abs() < 0.03);
    }

    /// A bar held at one end and bent, against the same study on cubes: both near F L³ / 3 E I + F L / κ G A.
    #[test]
    fn a_bent_bar_agrees_with_theory_and_cubes() {
        let b = block(DVec3::ZERO, DVec3::new(100.0, 10.0, 10.0));
        let mut s = Study::new(Material::STEEL, 2.5);
        s.fixed = vec![faces(&b, |p| p.x < 1e-6)];
        s.loads = vec![Load::Remote { patch: faces(&b, |p| p.x > 100.0 - 1e-6), force: DVec3::Z * -100.0, at: DVec3::new(100.0, 5.0, 5.0) }];
        let (r, c) = (solve_on_surface(&b, &s).unwrap(), solve(&b, &s).unwrap());
        let g = 200e3 / 2.6;
        let expected = 100.0 * 1e6 / (3.0 * 200e3 * 10_000.0 / 12.0) + 100.0 * 100.0 / (g * 100.0 * 10.0 * 1.3 / (12.0 + 3.3));
        println!("{:.5} and cubes {:.5} of {expected:.5} mm; highest {:.1} and cubes {:.1} MPa, 60 at the held end by the beam", r.max_displacement, c.max_displacement, r.max_von_mises, c.max_von_mises);
        assert!((r.max_displacement / expected - 1.0).abs() < 0.01);
        // (the held end is a little higher, as it cannot thin out)
        assert!((r.max_von_mises / 60.0 - 1.0).abs() < 0.1, "{}", r.max_von_mises);
        // half way along, on top, the beam has M / W = 5000 / 166.667 = 30 MPa
        let top = (0..r.mesh.nodes.len()).filter(|n| { let p = r.mesh.nodes[*n]; (p.x - 50.0).abs() < 1.5 && p.z > 10.0 - 1e-6 }).map(|n| r.at.stress[n][0] / (30.0 * (100.0 - r.mesh.nodes[n].x) / 50.0)).collect::<Vec<_>>();
        assert!(!top.is_empty() && top.iter().all(|t| (t - 1.0).abs() < 0.01), "{top:?}");
        assert!(r.notes.is_empty() && r.thin.is_none(), "{:?}", r.notes);
    }

    /// The quick solver against one that has nothing in common with it but the matrix: the same movement and
    /// stress, on a bent bar, a sheet, an angle with a sharp inner corner, and a shaft.
    #[test]
    fn the_quick_solver_gives_what_the_plain_one_does() {
        let sheet = block(DVec3::ZERO, DVec3::new(40.0, 20.0, 3.0));
        let shaft = super::super::fill::tests::turned(&[(0.5, 0.0), (10.0, 0.0), (10.0, 10.0), (6.0, 10.0), (6.0, 25.0), (0.5, 25.0)], 60);
        for (name, part, size) in [("bar", bar().0, 4.0), ("sheet", sheet, 1.5), ("angle", angle(), 3.0), ("shaft", shaft, 2.5)] {
            let (m, _) = filled(&part, size).unwrap();
            let low = m.nodes.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
            let given: Vec<_> = (0..m.nodes.len()).filter(|n| m.nodes[*n].z < low + 1e-6).flat_map(|n| (0..3).map(move |a| (n as u32, a, 0.0))).collect();
            let force = pull_in(&m, |p| DVec3::new(1e-3, 2e-3 * p.y, -1e-3));
            let by = |plain: bool| super::super::tet::solve_by(&m, &Material::STEEL, &given, &force, None, 1e-11, 20_000, plain).unwrap();
            let (q, p) = (by(false), by(true));
            let far = |f: &dyn Fn(&TetResults, usize) -> f64| { let most = (0..m.nodes.len()).map(|n| f(&p, n).abs()).fold(0.0, f64::max); (0..m.nodes.len()).map(|n| (f(&p, n) - f(&q, n)).abs()).fold(0.0, f64::max) / most };
            let (moves, stress) = (far(&|r, n| r.displacement[n].x + r.displacement[n].z), far(&|r, n| r.von_mises[n]));
            println!("{name}: {} nodes, {} steps and {}, movement apart by {moves:.1e}, stress by {stress:.1e}", m.nodes.len(), q.iterations, p.iterations);
            assert!(q.converged && p.converged && moves < 1e-7 && stress < 1e-7 && q.iterations * 3 < p.iterations);
        }
    }

    /// An angle of two legs, 30 × 20 × 30 and 10 thick, with a sharp corner within.
    fn angle() -> TriMesh {
        let line = [(0.0, 0.0), (30.0, 0.0), (30.0, 10.0), (10.0, 10.0), (10.0, 30.0), (0.0, 30.0)];
        let mut m = TriMesh::default();
        for y in [0.0f32, 20.0] {
            line.iter().for_each(|(x, z)| m.positions.push([*x as f32, y, *z as f32]));
        }
        for i in 0..6u32 {
            let k = (i + 1) % 6;
            m.indices.extend([i, k + 6, k, i, i + 6, k + 6]);
        }
        for t in [[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5]] {
            m.indices.extend([t[0], t[2], t[1]].map(|v: u32| v + 6));
            m.indices.extend(t);
        }
        assert!((construct_mesh::analyse(&m, 45.0).volume - 10_000.0).abs() < 1e-2);
        m
    }

    /// An angle pushed at the end of its leg: the highest stress is in its sharp inner corner, rises as the elements
    /// get smaller, and that is told; half way out it is that of the beam and stays. A bar has no such corner.
    #[test]
    fn a_sharp_inner_corner_is_told() {
        let part = angle();
        let study = |size: f64| {
            let mut s = Study::new(Material::STEEL, size);
            s.fixed = vec![faces(&part, |p| p.z < 1e-6)];
            s.loads = vec![Load::Force { patch: faces(&part, |p| p.z > 30.0 - 1e-6), force: DVec3::X * 1000.0 }];
            solve_on_surface(&part, &s).unwrap()
        };
        let (a, b) = (study(2.5), study(1.25));
        // 7 mm under the push, a third of the way down the leg of 20 × 10: M / W = 1000 × 7 / 333.33
        let beam = |r: &SurfaceResults| { let v: Vec<f64> = (0..r.mesh.nodes.len()).filter(|n| { let p = r.mesh.nodes[*n]; p.x > 10.0 - 1e-6 && (p.z - 23.0).abs() < 0.7 && (p.y - 10.0).abs() < 6.0 }).map(|n| r.at.stress[n][2] / (-1000.0 * (30.0 - r.mesh.nodes[n].z) / (20.0 * 100.0 / 6.0))).collect(); v.iter().sum::<f64>() / v.len() as f64 };
        println!("highest {:.1} and {:.1} MPa, the leg {:.3} and {:.3} of the beam", a.max_von_mises, b.max_von_mises, beam(&a), beam(&b));
        assert!(b.max_von_mises > 1.1 * a.max_von_mises);
        assert!([&a, &b].iter().all(|r| r.notes.iter().any(|n| n.contains("sharp inner corner, at (10.0, "))), "{:?}", b.notes);
        assert!((beam(&b) - 1.0).abs() < 0.05 && (beam(&a) - beam(&b)).abs() < 0.05);
    }

    /// A bar held fast at one end and pulled: the highest stress is at the held edge and has no true value, so it is
    /// told apart from the 10 MPa of the bar, and the safety factor goes by those. Held only straight on, the bar has
    /// no such edge, and nothing is said.
    #[test]
    fn a_held_edge_is_told_apart() {
        let part = block(DVec3::ZERO, DVec3::new(60.0, 10.0, 10.0));
        let mut s = Study::new(Material::STEEL, 2.5);
        s.fixed = vec![faces(&part, |p| p.x < 1e-6)];
        s.loads = vec![Load::Force { patch: faces(&part, |p| p.x > 60.0 - 1e-6), force: DVec3::X * 1000.0 }];
        for r in [solve_on_surface(&part, &s).unwrap(), solve_finer(&part, &s).unwrap()] {
            let e = r.elsewhere.clone().unwrap();
            println!("{:.2} {}, {:.2} at {}", r.max_von_mises, e.what, e.highest, e.at);
            assert!(e.what == "at the held edge" && r.max_von_mises > 13.0);
            // (half a thickness away up to 4 % of the edge's stress is left, see AWAY)
            assert!((e.highest - 10.0).abs() < 0.4 && e.at.x > 4.9 && (r.safety_factor - 250.0 / e.highest).abs() < 1e-9);
            // half a thickness of 10
            assert!(r.mesh.nodes.iter().zip(&e.away).all(|(p, a)| if p.x < 4.9 && [p.y, p.z].iter().any(|v| *v < 1e-6 || *v > 10.0 - 1e-6) { !a } else { p.x < 5.1 || *a }));
            let a = Answer::of_surface(r);
            assert!(a.highest().contains("at the held edge, where a finer study would only give more; ") && a.safety().contains("not counting that at the held edge"));
        }
        s.fixed.clear();
        s.sliding = vec![SlidingSupport::new(faces(&part, |p| p.x < 1e-6), true, false, false), SlidingSupport::new(faces(&part, |p| p.y < 1e-6), false, true, false), SlidingSupport::new(faces(&part, |p| p.z < 1e-6), false, false, true)];
        let r = ready(&part, &s).unwrap();
        assert!(r.held_edge().is_empty());
        let r = solve_finer(&part, &s).unwrap();
        assert!(r.elsewhere.is_none() && (r.max_von_mises - 10.0).abs() < 1e-4);
    }

    /// Two bodies, one held and both under their weight: no answer. Each held in part, so that only together
    /// they would seem to be held: none either.
    #[test]
    fn every_body_has_to_be_held() {
        let mut part = block(DVec3::ZERO, DVec3::splat(10.0));
        let other = block(DVec3::new(15.0, 0.0, 0.0), DVec3::new(25.0, 10.0, 10.0));
        part.positions.extend(other.positions);
        part.indices.extend(other.indices.iter().map(|i| i + 8));
        let mut s = Study::new(Material::STEEL, 4.0);
        s.loads = vec![Load::Gravity { acceleration: DVec3::Z * -9810.0 }];
        s.fixed = vec![faces(&part, |p| p.z < 1e-6 && p.x < 11.0)];
        assert!(solve_on_surface(&part, &s).unwrap_err().contains("2 separate bodies"));
        s.fixed = vec![];
        s.sliding = vec![SlidingSupport::new(faces(&part, |p| p.z < 1e-6 && p.x < 11.0), true, true, false), SlidingSupport::new(faces(&part, |p| p.z < 1e-6 && p.x > 11.0), false, false, true), SlidingSupport::new(faces(&part, |p| p.x < 1e-6), true, true, true)];
        assert!(solve_on_surface(&part, &s).unwrap_err().contains("2 separate bodies"));
        s.fixed = vec![faces(&part, |p| p.z < 1e-6)];
        assert!(solve_on_surface(&part, &s).unwrap().at.converged);
    }

    /// A plate with a hole of 0.8 right through: large elements close it without a word in the volume, and it is
    /// told where; small ones have it. Nothing is said of parts that are all there, sharp corner or round.
    #[test]
    fn a_hole_that_is_missed_is_told() {
        let plate = {
            // the hole as a square of 0.8 in the middle of a plate of 40 × 20 × 5
            let mut m = TriMesh::default();
            let (x, y) = ([0.0f32, 19.6, 20.4, 40.0], [0.0f32, 9.6, 10.4, 20.0]);
            for z in [0.0f32, 5.0] { for j in 0..4 { for i in 0..4 { m.positions.push([x[i], y[j], z]); } } }
            let mut four = |a: u32, b: u32, c: u32, d: u32| m.indices.extend([a, b, c, a, c, d]);
            for j in 0..3u32 { for i in 0..3u32 {
                if (i, j) != (1, 1) {
                    let a = 4 * j + i;
                    four(a, a + 4, a + 5, a + 1);
                    four(a + 16, a + 17, a + 21, a + 20);
                }
            } }
            for k in 0..3u32 {
                four(k, k + 1, k + 17, k + 16);
                four(13 + k, 12 + k, 28 + k, 29 + k);
                four(4 * k + 4, 4 * k, 4 * k + 16, 4 * k + 20);
                four(4 * k + 3, 4 * k + 7, 4 * k + 23, 4 * k + 19);
            }
            four(6, 5, 21, 22);
            four(9, 10, 26, 25);
            four(5, 9, 25, 21);
            four(10, 6, 22, 26);
            m
        };
        let a = construct_mesh::analyse(&plate, 45.0);
        assert!(a.watertight() && (a.volume - (4000.0 - 3.2)).abs() < 1e-2, "{a:?}");
        let of = |size: f64| overlooked(&plate, &filled(&plate, size).unwrap().0, size).0;
        let (at, area) = of(2.5).unwrap();
        assert!(at.distance(DVec3::new(20.0, 10.0, 2.5)) < 0.5 && (area - 16.0).abs() < 4.0, "{at} {area}");
        assert_eq!(of(0.5), None);
        for size in [6.0, 3.0] {
            assert_eq!(overlooked(&angle(), &filled(&angle(), size).unwrap().0, size), (None, None));
        }
        let shaft = super::super::fill::tests::turned(&[(0.5, 0.0), (10.0, 0.0), (10.0, 10.0), (6.0, 10.0), (6.0, 25.0), (0.5, 25.0)], 60);
        // (its bore of 0.5 is lost at first)
        assert!(overlooked(&shaft, &filled(&shaft, 2.5).unwrap().0, 2.5).0.is_some_and(|m| m.0.x.hypot(m.0.y) < 1.0));
        assert_eq!(overlooked(&shaft, &filled(&shaft, 0.5).unwrap().0, 0.5), (None, None));
    }

    #[test]
    fn thin_walls_are_told() {
        let study = |b: &TriMesh, size: f64| { let mut s = Study::new(Material::STEEL, size); s.fixed = vec![faces(b, |p| p.x < 1e-6)]; s.loads = vec![Load::Gravity { acceleration: DVec3::Z * -9810.0 }]; solve_on_surface(b, &s).unwrap() };
        let sheet = block(DVec3::ZERO, DVec3::new(40.0, 20.0, 3.0));
        let (coarse, fine) = (study(&sheet, 3.0), study(&sheet, 0.75));
        println!("{:?} {:?}", coarse.thin, fine.thin);
        assert!(coarse.thin.is_some_and(|t| t.0 == 1 && t.1 > 0.5) && coarse.notes[0].contains("through it"), "{:?}", coarse.notes);
        assert!(fine.thin.is_none(), "{:?}", fine.thin);
    }

    /// A thin fin on a block is lost between large elements: then there is no answer rather than a wrong one,
    /// and with small ones it is there.
    #[test]
    fn what_the_elements_miss_is_told() {
        // side by side, a hair apart or more: two closed bodies in one mesh
        let two = |gap: f64| {
            let mut part = block(DVec3::ZERO, DVec3::splat(20.0));
            let fin = block(DVec3::new(20.0 + gap, 0.0, 0.0), DVec3::new(59.5 + gap, 20.0, 1.0));
            let from = part.positions.len() as u32;
            part.positions.extend(fin.positions);
            part.indices.extend(fin.indices.iter().map(|i| i + from));
            part
        };
        let part = two(0.5);
        let mut s = Study::new(Material::STEEL, 8.0);
        s.fixed = vec![faces(&part, |p| p.z < 1e-6)];
        s.loads = vec![Load::Gravity { acceleration: DVec3::Z * -9810.0 }];
        let e = solve_on_surface(&part, &s).unwrap_err();
        assert!(e.contains("miss 9 %") && e.contains("smaller"), "{e}");
        // across a gap narrower than they are elements would join what is apart
        let e = solve_on_surface(&part, &Study { cell: 1.0, ..s.clone() }).unwrap_err();
        assert!(e.contains("join bodies of the part that lie apart"), "{e}");
        let part = two(3.0);
        let r = solve_on_surface(&part, &Study { cell: 1.0, fixed: vec![faces(&part, |p| p.z < 1e-6)], ..s }).unwrap();
        assert!((r.mass_g / (8790.0 * 7.85e-3) - 1.0).abs() < 1e-3, "{}", r.mass_g);
    }

    /// Smaller elements come where the stress changes fast, and the answer is that of small ones all over, of which
    /// it takes more than three times as many.
    #[test]
    fn smaller_elements_come_where_they_help() {
        // a bar held at one end with a notch half round on top: the stress is high in its ground alone
        let ring: Vec<(f32, f32)> = std::iter::once((0.0, 0.0)).chain([(60.0, 0.0), (60.0, 12.0)]).chain((0..=48).map(|k| { let a = std::f32::consts::PI * k as f32 / 48.0; (30.0 + 3.0 * a.cos(), 12.0 - 3.0 * a.sin()) })).chain([(0.0, 12.0)]).collect();
        let part = {
            let n = ring.len() as u32;
            let mut m = TriMesh::default();
            for y in [0.0, 6.0] { ring.iter().for_each(|p| m.positions.push([p.0, y, p.1])); }
            for k in 0..n { let l = (k + 1) % n; m.indices.extend([k, k + n, l + n, k, l + n, l]); }
            // the sides, from the two lower corners to the notch: seen from y = 0 the ring runs to the left
            let half = 3 + 24;
            let mut fan = |c: u32, from: u32, to: u32| for k in from..to { m.indices.extend([c, k, k + 1]); m.indices.extend([c + n, k + 1 + n, k + n]); };
            fan(1, 2, half);
            fan(0, half, n - 1);
            m.indices.extend([0, 1, half, n, half + n, 1 + n]);
            m
        };
        let a = construct_mesh::analyse(&part, 45.0);
        let hole = 48.0 / 2.0 * 9.0 * (std::f64::consts::PI / 48.0).sin();
        assert!(a.watertight() && (a.volume - 6.0 * (720.0 - hole)).abs() < 0.1, "{} {:?}", a.volume, a.watertight());
        let mut s = Study::new(Material::STEEL, 2.0);
        s.fixed = vec![faces(&part, |p| p.x < 1e-6)];
        s.loads = vec![Load::Force { patch: faces(&part, |p| p.x > 60.0 - 1e-6), force: DVec3::X * 1000.0 }];
        let even = |size: f64| solve_on_surface(&part, &Study { cell: size, ..s.clone() }).unwrap();
        let (first, fine, r) = (even(2.0), even(0.7), solve_finer(&part, &s).unwrap());
        println!("even {} elements {:.2} MPa, finer {} {:.2}, small all over {} {:.2}; moves {:.6} {:.6} {:.6}", first.mesh.tets.len(), first.max_von_mises, r.mesh.tets.len(), r.max_von_mises, fine.mesh.tets.len(), fine.max_von_mises, first.max_displacement, r.max_displacement, fine.max_displacement);
        assert!(r.finer && r.mesh.tets.len() * 3 < fine.mesh.tets.len());
        // (even ones give 60.2 to 60.6 from 1.4 down to 0.45)
        assert!((r.max_von_mises / 60.55 - 1.0).abs() < 0.02 && (fine.max_von_mises / 60.55 - 1.0).abs() < 0.01);
        assert!((r.max_displacement / fine.max_displacement - 1.0).abs() < 0.003);
        // small ones lie at the notch and nowhere far from it
        let small: Vec<DVec3> = r.mesh.tets.iter().filter(|t| (0..4).all(|k| (0..k).all(|j| r.mesh.nodes[t[j] as usize].distance(r.mesh.nodes[t[k] as usize]) < 1.1))).map(|t| r.mesh.nodes[t[0] as usize]).collect();
        assert!(small.len() > 100 && small.iter().filter(|p| (p.x - 30.0).abs() > 8.0).count() * 5 < small.len(), "{}", small.len());
    }

    /// Two blocks a little apart stay two: elements as large as the gap and larger would make them one, across whole
    /// sides, and pull on both.
    #[test]
    fn bodies_apart_are_not_joined() {
        let two = |gap: f64| {
            let mut part = block(DVec3::ZERO, DVec3::splat(20.0));
            let other = block(DVec3::new(20.0 + gap, 0.0, 0.0), DVec3::new(40.0 + gap, 20.0, 20.0));
            part.positions.extend(other.positions);
            part.indices.extend(other.indices.iter().map(|i| i + 8));
            part
        };
        assert_eq!((solids(&two(0.3)), solids(&block(DVec3::ZERO, DVec3::ONE)), solids(&angle())), (2, 1, 1));
        // a hollow is not a body
        let mut hollow = block(DVec3::ZERO, DVec3::splat(20.0));
        let inner = block(DVec3::splat(5.0), DVec3::splat(15.0));
        hollow.positions.extend(inner.positions);
        hollow.indices.extend(inner.indices.chunks_exact(3).flat_map(|t| [t[0] + 8, t[2] + 8, t[1] + 8]));
        assert_eq!(solids(&hollow), 1);
        let study = |part: &TriMesh, size: f64| {
            let mut s = Study::new(Material::STEEL, size);
            s.fixed = vec![faces(part, |p| p.z < 1e-6)];
            s.loads = vec![Load::Force { patch: faces(part, |p| p.x > 40.0), force: DVec3::X * 1000.0 }];
            solve_on_surface(part, &s)
        };
        for size in [5.0, 4.0, 3.0, 2.5] {
            let e = study(&two(0.3), size).unwrap_err();
            println!("{size}: {e}");
            assert!(e.contains("lie apart") || e.contains("narrower"), "{e}");
        }
        assert!(study(&two(8.0), 3.0).unwrap().at.converged);
    }

    /// Beside a hole a bar is thinner than its elements: they were left out there, and its halves turned on six nodes
    /// like a hinge. As a chain of two bars and the narrow piece (the hole square, 5 of 10) it lengthens by
    /// F / E (90 / 100 + 10 / 50); what turns moves far more.
    #[test]
    fn a_wall_thinner_than_the_elements_is_there() {
        let ring = |x0: f32, x1: f32, y0: f32, y1: f32| [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        let part = {
            let mut m = TriMesh::default();
            for z in [0.0, 10.0] { for r in [ring(0.0, 100.0, 0.0, 10.0), ring(45.0, 55.0, 2.5, 7.5)] { r.iter().for_each(|p| m.positions.push([p[0], p[1], z])); } }
            let mut four = |a: u32, b: u32, c: u32, d: u32| m.indices.extend([a, b, c, a, c, d]);
            for k in 0..4u32 {
                let n = (k + 1) % 4;
                four(k, k + 4, n + 4, n);
                four(k + 8, n + 8, n + 12, k + 12);
                four(k, n, n + 8, k + 8);
                four(k + 4, k + 12, n + 12, n + 4);
            }
            m
        };
        assert!((construct_mesh::analyse(&part, 45.0).volume - 9500.0).abs() < 0.1);
        let right = 1000.0 / 200_000.0 * (90.0 / 100.0 + 10.0 / 50.0);
        for size in [4.0, 3.5, 3.0, 2.6, 2.0, 1.8] {
            let mut s = Study::new(Material::STEEL, size);
            s.fixed = vec![faces(&part, |p| p.x < 1e-6)];
            s.loads = vec![Load::Force { patch: faces(&part, |p| p.x > 100.0 - 1e-6), force: DVec3::X * 1000.0 }];
            let r = solve_on_surface(&part, &s);
            println!("{size}: {:?}", r.as_ref().map(|r| (r.max_displacement / right, &r.notes)));
            match r {
                Ok(r) => {
                    let far = r.max_displacement / right - 1.0;
                    assert!(far.abs() < 0.06 || far < 0.12 && r.notes.iter().any(|n| n.contains("a piece of a thin wall is missing")), "{size}: {far} {:?}", r.notes)
                }
                Err(e) => assert!((e.contains("narrower") || e.contains("a thin wall near")) && size > 2.5, "{e}"),
            }
        }
    }

    #[test]
    fn studies_that_cannot_be_are_refused() {
        let (b, s) = bar();
        let no = |f: &dyn Fn(&mut Study)| { let mut s = s.clone(); f(&mut s); solve_on_surface(&b, &s).unwrap_err() };
        assert!(no(&|s| s.sliding.clear()).contains("hold at least one face"));
        assert!(no(&|s| s.sliding.truncate(1)).contains("no single answer"));
        assert!(no(&|s| s.material.poisson = 0.5).contains("material"));
        assert!(no(&|s| s.cell = 0.0).contains("size"));
        assert!(no(&|s| s.loads = vec![Load::Force { patch: vec![[DVec3::splat(500.0), DVec3::splat(501.0), DVec3::new(500.0, 501.0, 502.0)]], force: DVec3::X }]).contains("no elements lie on a loaded face"));
        assert!(no(&|s| s.loads = vec![Load::Gravity { acceleration: DVec3::splat(f64::NAN) }]).contains("finite"));
    }

    /// 100 × 20 × 20 with ever smaller elements: how long it takes, and that the steps hardly grow.
    #[test]
    #[ignore = "a measurement, a minute optimised"]
    fn large_studies_settle_in_few_steps() {
        let b = block(DVec3::ZERO, DVec3::new(100.0, 20.0, 20.0));
        let mut most = 0;
        for size in std::env::var("SIZE").ok().and_then(|s| s.parse().ok()).map_or(vec![3.0, 2.0, 1.4, 1.0], |s| vec![s]) {
            let mut s = Study::new(Material::STEEL, size);
            s.fixed = vec![faces(&b, |p| p.x < 1e-6)];
            s.loads = vec![Load::Gravity { acceleration: DVec3::Z * -9810.0 }];
            let t = std::time::Instant::now();
            filled(&b, size).unwrap();
            let fill = t.elapsed();
            let t = std::time::Instant::now();
            let r = solve_on_surface(&b, &s).unwrap();
            println!("{size} mm: {} nodes, {} elements, {} steps, {fill:.1?} to fill, {:.1?} in all, moves {:.6e}", r.mesh.nodes.len(), r.mesh.tets.len(), r.at.iterations, t.elapsed(), r.max_displacement);
            assert!(r.at.converged);
            most = most.max(r.at.iterations);
        }
        assert!(most < 60, "{most}");
    }
}
