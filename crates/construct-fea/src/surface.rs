//! A static study with elements that follow the surface: the supports and loads of a [`Study`], put on
//! the real faces of the part.

use super::fill::{Sharp, Surface, filled};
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
    /// What to know before the figures are relied on.
    pub notes: Vec<String>,
}

/// More of the volume than this may not be missing (%), and from this on it is told.
const MISSED: f64 = 5.0;
const TOLD: f64 = 1.0;

/// A study put on its elements, ready to be worked out.
pub(crate) struct Ready {
    pub mesh: TetMesh,
    /// Places where a sharp edge stayed blunt.
    left: usize,
    /// How much of the part's volume the elements miss (%).
    missed: f64,
    /// Where a hole is missing in them, and how much of its surface.
    hole: Option<Missed>,
    /// The same for a small piece of a thin wall.
    wall: Option<Missed>,
    /// Node, direction and how far it is moved.
    pub given: Vec<(u32, usize, f64)>,
    pub force: Vec<DVec3>,
    /// How much warmer each node is.
    pub warm: Option<Vec<f64>>,
}

/// Fills the part with elements about `study.cell` long and puts supports and loads on their nodes.
pub(crate) fn ready(part: &TriMesh, study: &Study) -> Result<Ready, String> {
    let m = &study.material;
    if !(m.youngs > 0.0 && m.poisson > -1.0 && m.poisson < 0.5) {
        return Err("the material needs E > 0 and -1 < ν < 0.5".into());
    }
    if study.fixed.is_empty() && study.sliding.is_empty() {
        return Err("hold at least one face fixed: an unsupported part has no single answer".into());
    }
    let size = study.cell;
    let real = construct_mesh::analyse(part, 45.0).volume;
    // about seven nodes for each cube of that size
    if size > 0.0 && 7.0 * real / size.powi(3) > 2.5e6 {
        return Err(format!("this takes about {:.0} million nodes, 2.5 are the most: take a larger size", 7e-6 * real / size.powi(3)));
    }
    let (mesh, left) = filled(part, size)?;
    // what is thinner than the elements can be missed without a trace
    let missed = 100.0 * (1.0 - mesh.volume() / real);
    if missed.abs() > MISSED {
        return Err(format!("elements of {size} mm {} {:.0} % of the part's volume: take a smaller size", if missed > 0.0 { "miss" } else { "add" }, missed.abs()));
    }
    let (hole, wall) = overlooked(part, &mesh, size);
    // a small piece less makes the part a few per cent softer; more can leave nothing of the wall
    if let Some((at, area)) = wall.filter(|w| w.1 > 0.25 * size * size) {
        return Err(format!("elements of {size} mm leave out a thin wall near ({:.1}, {:.1}, {:.1}), {area:.1} mm² of its surface: take a smaller size", at.x, at.y, at.z));
    }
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
    if let Some(free) = left_free(&points) {
        return Err(format!("the supports still let the whole part {free}, so there is no single answer; hold it in those directions as well"));
    }
    // each body of its own has to be held: together they may seem to be
    let body = bodies(&mesh);
    let many = body.iter().filter(|b| **b != u32::MAX).max().map_or(0, |b| b + 1);
    let whole = super::fill::by_sides(&mesh.tets.iter().map(|t| [t[0], t[1], t[2], t[3]]).collect::<Vec<_>>()).iter().max().map_or(0, |p| p + 1);
    if whole > many {
        return Err(format!("elements of {size} mm leave {whole} pieces that hang together by an edge or a corner alone, where a wall or a gap of the part is narrower than they are: take a smaller size"));
    }
    for b in 0..many {
        let own: Vec<(DVec3, usize)> = (0..mesh.nodes.len()).filter(|n| body[*n] == b).flat_map(|n| (0..3).filter(|a| hold[n] >> a & 1 != 0).map(|a| (mesh.nodes[n], a)).collect::<Vec<_>>()).collect();
        if many > 1 && (own.is_empty() || left_free(&own).is_some()) {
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
                pull_in(&mesh, |_| q)
            }
            Load::Pressure { patch, pressure } => {
                let own = Loaded::new(&mesh, &whole, patch, near)?;
                let p = *pressure;
                own.push(&mesh, |_, out| -out * p)
            }
            Load::Force { patch, force } => {
                let own = Loaded::new(&mesh, &whole, patch, near)?;
                let q = *force / own.area;
                own.push(&mesh, |_, _| q)
            }
            Load::Remote { patch, force, at } => Loaded::new(&mesh, &whole, patch, near)?.spread(&mesh, *force, Some(*at), DVec3::ZERO)?,
            Load::Moment { patch, moment } => Loaded::new(&mesh, &whole, patch, near)?.spread(&mesh, DVec3::ZERO, None, *moment)?,
            Load::Within { body, force, at, moment } => {
                let places: std::cell::RefCell<Vec<DVec3>> = Default::default();
                let first = pull_in(&mesh, |p| { places.borrow_mut().push(p); DVec3::ZERO });
                drop(first);
                let inside = within(body, &places.into_inner());
                if !inside.contains(&true) {
                    return Err("no elements lie in a loaded body; try a smaller size".into());
                }
                // the same places come in the same order again
                let count = std::cell::Cell::new(0);
                let mine = |v: DVec3| { let i = count.get(); count.set(i + 1); if inside[i] { v } else { DVec3::ZERO } };
                let sum = |f: &dyn Fn(DVec3) -> DVec3| { count.set(0); pull_in(&mesh, |p| mine(f(p))) };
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
    Ok(Ready { mesh, left, missed, hole, wall, given, force, warm })
}

/// Works a study out with elements about `study.cell` long.
pub fn solve_on_surface(part: &TriMesh, study: &Study) -> Result<SurfaceResults, String> {
    let Ready { mesh, left, missed, hole, wall, given, force, warm } = ready(part, study)?;
    let (m, size) = (&study.material, study.cell);
    let at = solve_warm(&mesh, m, &given, &force, warm.as_deref(), study.tolerance, study.max_iterations)?;
    let max_von_mises = at.von_mises.iter().copied().fold(0.0, f64::max);
    let thin = thin(&mesh);
    let mut notes = vec![];
    if !at.converged {
        notes.push("the solver did not settle, so these numbers cannot be trusted".into());
    }
    if let Some((least, share)) = thin {
        notes.push(format!("a wall has only {least} element{} through it, on {:.0} % of the outside: the stress there can be far off; take a smaller size", if least == 1 { "" } else { "s" }, (100.0 * share).max(1.0)));
    }
    let top = (0..mesh.nodes.len()).max_by(|a, b| at.von_mises[*a].total_cmp(&at.von_mises[*b])).map(|n| mesh.nodes[n]);
    if let Some(p) = top.filter(|p| Sharp::of(part, 3.0 * size).within(*p, 0.75 * size)) {
        notes.push(format!("the highest stress is in a sharp inner corner, at ({:.1}, {:.1}, {:.1}): there it rises with every smaller size and has no true value; give the corner its real radius to judge it", p.x, p.y, p.z));
    }
    if missed.abs() > TOLD {
        notes.push(format!("the elements have {:.1} % {} volume than the part; a smaller size follows it better", missed.abs(), if missed > 0.0 { "less" } else { "more" }));
    }
    if let Some((at, area)) = wall {
        notes.push(format!("a piece of a thin wall is missing in the elements near ({:.1}, {:.1}, {:.1}), {area:.1} mm² of its surface: the part is stiffer than this, and the stress there can be far off; take a smaller size", at.x, at.y, at.z));
    }
    if let Some((at, area)) = hole {
        notes.push(format!("something smaller than the elements, such as a hole or a slot, is missing in them near ({:.1}, {:.1}, {:.1}), {area:.1} mm² of it: take a smaller size if it matters", at.x, at.y, at.z));
    }
    if left > 0 {
        notes.push(format!("at {left} places a sharp edge of the part is blunt in the elements; a smaller size follows it"));
    }
    Ok(SurfaceResults {
        max_displacement: at.displacement.iter().map(|u| u.length()).fold(0.0, f64::max),
        max_von_mises,
        safety_factor: m.yield_strength / max_von_mises,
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
/// small hole or slot was filled in (the first), or a thin wall left out (the second). The volume hardly tells that.
fn overlooked(part: &TriMesh, m: &TetMesh, size: f64) -> (Option<Missed>, Option<Missed>) {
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
    (of(true, 0.25), of(false, 0.04))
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
    let way = DVec3::new(0.577_21, 0.301_03, 0.759_81);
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

/// Where walls have fewer than three elements through them: the fewest, and the share of the outer corners.
fn thin(m: &TetMesh) -> Option<(usize, f64)> {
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
    let all: Vec<usize> = (0..n).filter(|v| out[*v] != DVec3::ZERO && !beside[*v].is_empty()).collect();
    let few: Vec<usize> = all.iter().filter_map(|v| across(*v)).collect();
    few.iter().min().map(|k| (*k, few.len() as f64 / all.len() as f64))
}

#[cfg(test)]
mod tests {
    use super::super::fill::tests::block;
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
        assert!(e.contains("a gap of the part is narrower"), "{e}");
        let part = two(3.0);
        let r = solve_on_surface(&part, &Study { cell: 1.0, fixed: vec![faces(&part, |p| p.z < 1e-6)], ..s }).unwrap();
        assert!((r.mass_g / (8790.0 * 7.85e-3) - 1.0).abs() < 1e-3, "{}", r.mass_g);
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
