//! The new part as a cage: a form with smooth faces, that becomes a solid and can be worked on.
//!
//! The cage has a point in every cell the smooth surface goes through, and a face round every edge
//! between a sample inside and one outside: four cells meet there, so all its faces have four sides.
//! Its points are then spread evenly on the surface, and moved so that the form goes through them.

use super::smooth::{Exact, FINE, FINER, FULLER, Grid, Near, crossings, filled, keeps, shaper, study};
use super::*;
use construct_form::Cage;

/// The new part between places as a form.
#[derive(Debug, Clone)]
pub struct Solid {
    pub cage: Cage,
    /// Its surface in triangles.
    pub mesh: TriMesh,
    /// How much fuller than the cells it had to be made to keep the limits (mm).
    pub fuller: f64,
    /// With the places (mm³, g).
    pub volume: f64,
    pub mass: f64,
    /// The furthest it is from the smooth mesh, or that from it beside the places (mm).
    pub off: f64,
    /// How far it still reaches into a hole or a distance to stay clear (mm); 0 when nowhere.
    pub into: f64,
    /// A study of the form with the cells it was found with, by which it `holds`, and with cells half
    /// as large, unless there would be too many.
    pub checked: Vec<Checked>,
    pub finer: Option<Vec<Checked>>,
    pub holds: bool,
    /// Whether the finer study keeps the limits as well.
    pub finer_holds: Option<bool>,
}

/// A form reaching into a hole or distance by less than this is as good as beside it (mm).
const TOUCH: f64 = 0.01;
/// How often points are spread and the form is moved towards them: the next where the last goes through
/// itself.
const TRIES: [(usize, usize); 6] = [(20, 3), (20, 1), (8, 1), (3, 1), (3, 0), (0, 0)];

/// The field between its samples and its slope.
pub(crate) fn between(field: &[f32], g: &Grid, p: DVec3) -> (f64, DVec3) {
    let q = (p - g.o) / g.step;
    let at = [0, 1, 2].map(|a| (q[a].max(0.0) as usize).min(g.n[a] - 2));
    let t = [0, 1, 2].map(|a| (q[a] - at[a] as f64).clamp(0.0, 1.0));
    let (mut v, mut d) = (0.0, DVec3::ZERO);
    for c in 0..8usize {
        let on = [c & 1, c >> 1 & 1, c >> 2 & 1];
        let f = field[((at[2] + on[2]) * g.n[1] + at[1] + on[1]) * g.n[0] + at[0] + on[0]] as f64;
        let w = [0, 1, 2].map(|a| if on[a] == 1 { t[a] } else { 1.0 - t[a] });
        let s = [0, 1, 2].map(|a| if on[a] == 1 { 1.0 } else { -1.0 });
        v += f * w[0] * w[1] * w[2];
        d += f * DVec3::new(s[0] * w[1] * w[2], w[0] * s[1] * w[2], w[0] * w[1] * s[2]);
    }
    (v, d / g.step)
}

/// On the surface nearest to a place that is close to it.
pub(crate) fn onto(field: &[f32], g: &Grid, mut p: DVec3) -> DVec3 {
    let from = p;
    for _ in 0..6 {
        let (v, d) = between(field, g, p);
        p -= (d * (v / d.length_squared().max(1e-6))).clamp_length_max(0.5 * g.step);
    }
    // not off to another surface
    if p.distance(from) < 3.0 * g.step { p } else { from }
}

/// Points and faces of a cage round a field, from every `every`-th sample. They go round it so much
/// thicker (mm): a thin strut whose samples lie across from each other would be cut.
pub(crate) fn faces_round(field: &[f32], g: &Grid, every: usize, thick: f64) -> (Vec<DVec3>, Vec<Vec<u32>>) {
    let n = g.n.map(|n| (n - 1) / every + 1);
    let step = [1, n[0], n[0] * n[1]];
    let mut v: Vec<f32> = (0..n[0] * n[1] * n[2]).map(|e| field[((e / step[2] * every) * g.n[1] + e / step[1] % n[1] * every) * g.n[0] + e % n[0] * every] - thick as f32).collect();
    // the outermost samples may have been left out
    for (e, v) in v.iter_mut().enumerate() {
        let at = [e % n[0], e / step[1] % n[1], e / step[2]];
        if (0..3).any(|a| at[a] == 0 || at[a] == n[a] - 1) {
            *v = v.max(1e-3);
        }
    }
    // the edges of a cell: from which corner along which axis
    let edges: Vec<(usize, usize)> = (0..3).flat_map(|a| (0..8usize).filter(move |c| c >> a & 1 == 0).map(move |c| (c, a))).collect();
    let id = |c: usize, a: usize| edges.iter().position(|e| *e == (c, a)).unwrap_or(0);
    loop {
        let full = |e: usize| v[e] < 0.0;
        let mut points = Vec::new();
        // by cell, the point each of its edges belongs to
        let mut own = std::collections::HashMap::<usize, [u32; 12]>::new();
        for e in 0..v.len() {
            let at = [e % n[0], e / step[1] % n[1], e / step[2]];
            if (0..3).any(|a| at[a] + 1 >= n[a]) {
                continue;
            }
            let corner = |c: usize| e + (0..3).map(|a| (c >> a & 1) * step[a]).sum::<usize>();
            let inside = (0..8).filter(|c| full(corner(*c))).count();
            if inside == 0 || inside == 8 {
                continue;
            }
            let cut = |k: usize| { let (c, a) = edges[k]; full(corner(c)) != full(corner(c | 1 << a)) };
            let mut group: [usize; 12] = std::array::from_fn(|k| k);
            let mut join = |a: usize, b: usize| { let (x, y) = (group[a], group[b]); group.iter_mut().filter(|g| **g == x).for_each(|g| *g = y) };
            for a in 0..3 {
                let (b, d) = ((a + 1) % 3, (a + 2) % 3);
                for s in 0..2 {
                    let c = s << a;
                    // round the side: along b, along d at the far b, along b at the far d, along d
                    let ring = [id(c, b), id(c | 1 << b, d), id(c | 1 << d, b), id(c, d)];
                    let cuts: Vec<usize> = ring.into_iter().filter(|k| cut(*k)).collect();
                    if cuts.len() == 2 {
                        join(cuts[0], cuts[1]);
                    } else if cuts.len() == 4 {
                        // two full corners across from each other stay apart
                        if full(corner(c)) {
                            join(ring[0], ring[3]);
                            join(ring[1], ring[2]);
                        } else {
                            join(ring[0], ring[1]);
                            join(ring[2], ring[3]);
                        }
                    }
                }
            }
            let mut of = [u32::MAX; 12];
            for k in (0..12).filter(|k| cut(*k)) {
                if of[k] != u32::MAX {
                    continue;
                }
                let all: Vec<usize> = (0..12).filter(|m| cut(*m) && group[*m] == group[k]).collect();
                let sum: DVec3 = all
                    .iter()
                    .map(|m| {
                        let (c, a) = edges[*m];
                        let (x, y) = (v[corner(c)] as f64, v[corner(c | 1 << a)] as f64);
                        let mut p = DVec3::from_array([0, 1, 2].map(|b| (at[b] + (c >> b & 1)) as f64));
                        p[a] += x / (x - y);
                        p
                    })
                    .sum();
                all.iter().for_each(|m| of[*m] = points.len() as u32);
                points.push(g.o + sum / all.len() as f64 * g.step * every as f64);
            }
            own.insert(e, of);
        }
        let mut faces = Vec::new();
        for e in 0..v.len() {
            for a in 0..3 {
                if e / step[a] % n[a] + 1 >= n[a] || full(e) == full(e + step[a]) {
                    continue;
                }
                let (b, d) = ((a + 1) % 3, (a + 2) % 3);
                // the cells round it, counter-clockwise seen from its far end; it is this corner of each
                let ring = [(1, 1), (0, 1), (0, 0), (1, 0)].map(|(x, y)| own[&(e - x * step[b] - y * step[d])][id(x << b | y << d, a)]);
                faces.push(if full(e) { ring.to_vec() } else { ring.iter().rev().copied().collect() });
            }
        }
        // two faces along the same edge the same way: the surface touches itself there; that is filled
        let mut ways = std::collections::HashMap::<(u32, u32), usize>::new();
        for f in &faces {
            (0..4).for_each(|i| *ways.entry((f[i], f[(i + 1) % 4])).or_default() += 1);
        }
        let twice: std::collections::HashSet<u32> = ways.iter().filter(|w| *w.1 > 1).map(|w| w.0.0).collect();
        if twice.is_empty() {
            return (points, faces);
        }
        let mut fill: Vec<usize> = own.iter().filter(|(_, of)| of.iter().any(|p| twice.contains(p))).filter_map(|(e, _)| (0..8usize).map(|c| e + (0..3).map(|a| (c >> a & 1) * step[a]).sum::<usize>()).filter(|c| !full(*c)).min_by(|a, b| v[*a].total_cmp(&v[*b]).then(a.cmp(b)))).collect();
        fill.sort_unstable();
        fill.iter().for_each(|e| v[*e] = -1e-3);
    }
}

/// What is smaller than this (mm³) is not made a form of.
fn crumb(g: &Grid, every: usize) -> f64 {
    (2.0 * every as f64 * g.step).powi(3)
}

/// Which corners of a closed mesh belong to a part of it larger than `least`; hollows do not.
fn of_large_parts(m: &TriMesh, least: f64) -> Vec<bool> {
    let mut to: Vec<u32> = (0..m.positions.len() as u32).collect();
    fn root(to: &mut [u32], mut a: u32) -> u32 {
        while to[a as usize] != a {
            to[a as usize] = to[to[a as usize] as usize];
            a = to[a as usize];
        }
        a
    }
    for t in m.indices.chunks_exact(3) {
        for b in &t[1..] {
            let (x, y) = (root(&mut to, t[0]), root(&mut to, *b));
            to[x.max(y) as usize] = x.min(y);
        }
    }
    let mut volume = vec![0.0; to.len()];
    for t in m.indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|i| DVec3::from(m.positions[t[i] as usize].map(f64::from)));
        volume[root(&mut to, t[0]) as usize] += a.dot(b.cross(c)) / 6.0;
    }
    (0..to.len() as u32).map(|p| volume[root(&mut to, p) as usize] > least).collect()
}

/// The form through the smooth surface of a field.
///
/// Goes through the points about: quite through all of them it would swing between those that are close.
/// `relax` is how often they are spread, `fit` how often the form is moved towards them, and
/// `out` how far outside of the surface it is to run (mm).
fn cage(field: &[f32], g: &Grid, exact: &Exact, every: usize, (relax, fit): (usize, usize), out: f64, thick: f64) -> Result<Cage, String> {
    let (points, faces) = faces_round(field, g, every, thick);
    let mut c = Cage { points, faces, creases: vec![] };
    if !c.faces.is_empty() {
        c.check()?;
    }
    // neither hollows nor crumbs: a form without them is as good, and those shrink to nothing
    let least = crumb(g, every);
    let flat = |c: &Cage| c.faces.iter().map(|f| { let p = |i: usize| c.points[f[i] as usize]; p(0).dot(p(1).cross(p(2))) + p(0).dot(p(2).cross(p(3))) }).sum::<f64>() / 6.0;
    let mut all = Cage::default();
    for (piece, _) in c.pieces().into_iter().filter(|p| flat(&p.0) > least) {
        let from = all.points.len() as u32;
        all.points.extend(piece.points);
        all.faces.extend(piece.faces.into_iter().map(|f| f.into_iter().map(|p| p + from).collect()));
    }
    c = all;
    if c.faces.is_empty() {
        return Err("nothing is left of the part between its places".into());
    }
    let mut beside: Vec<Vec<u32>> = vec![vec![]; c.points.len()];
    for f in &c.faces {
        (0..4).for_each(|i| beside[f[i] as usize].push(f[(i + 1) % 4]));
    }
    // spread evenly, along the surface
    for _ in 0..relax {
        let moved: Vec<DVec3> = c.points.par_iter().zip(&beside).map(|(p, b)| {
            let mean = b.iter().map(|q| c.points[*q as usize]).sum::<DVec3>() / b.len() as f64;
            // only along the surface: on a thin strut the mean lies in its middle, and would wear it away
            let up = between(field, g, *p).1.normalize_or_zero();
            let along = (mean - *p) * 0.5;
            onto(field, g, *p + along - up * along.dot(up))
        }).collect();
        c.points = moved;
    }
    let up = c.limit().1;
    let mut to: Vec<DVec3> = c.points.iter().zip(up).map(|(p, n)| *p + n * out).collect();
    for round in 0..15 {
        c.points.clone_from(&to);
        for _ in 0..fit {
            let now = c.surface_points();
            c.points.iter_mut().zip(now).zip(&to).for_each(|((p, q), t)| *p += *t - q);
        }
        // out of where nothing may be: the corners of each face by the most that any of it is
        let m = c.mesh(2);
        let out: Vec<Option<DVec3>> = m.points.par_iter().map(|p| { let d = exact.beyond(*p); (d > 0.0).then(|| -exact.slope(&|p| exact.beyond(p), *p) * (d + 0.5 * TOUCH)) }).collect();
        if round == 14 || out.iter().flatten().all(|d| d.length() < TOUCH) {
            break;
        }
        let mut push = vec![DVec3::ZERO; to.len()];
        for (t, f) in m.triangles.iter().zip(&m.face) {
            for d in t.iter().filter_map(|p| out[*p as usize]) {
                for p in &c.faces[*f as usize] {
                    if d.length() > push[*p as usize].length() {
                        push[*p as usize] = d;
                    }
                }
            }
        }
        to.iter_mut().zip(push).for_each(|(t, p)| *t += p);
    }
    c.check()?;
    Ok(c)
}

/// A form with what tells how good it is.
struct Formed {
    cage: Cage,
    mesh: TriMesh,
    crossings: usize,
    into: f64,
    off: f64,
    thick: f64,
}

impl Formed {
    fn sound(&self) -> bool {
        self.crossings == 0 && self.into < 2.0 * TOUCH
    }

    fn better(&self, than: &Formed) -> bool {
        if self.sound() != than.sound() { self.sound() } else { self.off < than.off }
    }
}

/// How far the net goes round the surface (cells): enough that a thin strut is not cut, less where that
/// closes a narrow gap.
const THICK: [f64; 4] = [0.5, 0.25, 0.35, 0.0];
/// So many other forms there are for a part.
pub const OTHERS: usize = THICK.len() - 1;

/// The smooth part a form is made of, to be compared with.
struct Model<'a> {
    field: Vec<f32>,
    g: &'a Grid,
    exact: &'a Exact<'a>,
    cell: f64,
    near: Near,
    /// Its corners that are not in a place, without those of loose crumbs.
    beside: Vec<DVec3>,
}

impl<'a> Model<'a> {
    fn new(smooth: &TriMesh, g: &'a Grid, exact: &'a Exact<'a>, cell: f64, placed: &dyn Fn(DVec3) -> bool) -> Model<'a> {
        // stored corners may be there twice
        let smooth = &smooth.welded(smooth.slack());
        let large = of_large_parts(smooth, crumb(g, FINE));
        let beside = smooth.positions.iter().zip(large).filter(|p| p.1).map(|(p, _)| DVec3::from(p.map(f64::from))).filter(|p| !placed(*p)).collect();
        // how far it is, everywhere: the field it was taken from is flat in places
        Model { field: g.outside(smooth, 2.0 * cell), g, exact, cell, near: Near::new(smooth, g, 2.0 * cell), beside }
    }

    /// The first form for a thickness that is sound, or the best of them.
    fn formed(&self, thick: f64, out: f64) -> Result<Formed, String> {
        let mut best: Option<Formed> = None;
        for how in TRIES {
            let c = cage(&self.field, self.g, self.exact, FINE, how, out, thick * self.cell)?;
            let m = c.mesh(2);
            let mesh = TriMesh { positions: m.points.iter().map(|p| p.as_vec3().to_array()).collect(), indices: m.triangles.concat() };
            let into = m.points.par_iter().map(|p| self.exact.beyond(*p)).reduce(|| 0.0, f64::max);
            // both ways: what is missing is not seen from the form
            let form = Near::new(&mesh, self.g, 2.0 * self.cell);
            let far = |near: &Near, p: DVec3| near.outside(p).map_or(2.0 * self.cell, f64::abs);
            let there = m.points.par_iter().map(|p| far(&self.near, *p)).reduce(|| 0.0, f64::max);
            let back = self.beside.par_iter().map(|p| far(&form, *p)).reduce(|| 0.0, f64::max);
            let mut bad = crossings(&mesh, self.cell / 4.0).len();
            if bad == 0 {
                // twice as fine: a face can fold within itself
                let m = c.mesh(3);
                bad = crossings(&TriMesh { positions: m.points.iter().map(|p| p.as_vec3().to_array()).collect(), indices: m.triangles.concat() }, self.cell / 8.0).len();
            }
            let f = Formed { crossings: bad, cage: c, mesh, into, off: there.max(back), thick };
            let done = f.sound();
            if best.as_ref().is_none_or(|b| f.better(b)) {
                best = Some(f);
            }
            if done {
                break;
            }
        }
        best.ok_or_else(|| "nothing is left of the part".into())
    }

    fn best(&self, not: usize) -> Result<Formed, String> {
        let mut best: Option<Formed> = None;
        for thick in &THICK[not.min(OTHERS)..] {
            let f = self.formed(*thick, 0.0)?;
            let good = f.sound() && f.off < 0.5 * self.cell;
            if best.as_ref().is_none_or(|b| f.better(b)) {
                best = Some(f);
            }
            if good {
                break;
            }
        }
        best.ok_or_else(|| "nothing is left of the part".into())
    }
}

/// Makes a form of what [`lightest`] found for a [`join`], and works its figures out again. `not` leaves out
/// so many of the ways to lay its net, up to [`OTHERS`], when a form was no good for something else.
pub fn solid(j: &Join, q: &Joined, l: &Light, o: &Outcome, not: usize, stop: &AtomicBool) -> Result<Solid, String> {
    if l.making.plate.is_some() {
        return Err("a part cut from a plate has sharp edges, which a form has not: use its mesh".into());
    }
    let g = Grid::round(o.origin, o.cell, o.dims);
    let exact = Exact::new(j, &g, o.cell);
    let shape = shaper(j, q, l, o, false)?;
    let places: Vec<bool> = (0..o.solid.len()).map(|e| q.places.iter().any(|p| p[e])).collect();
    let placed = |p: DVec3| {
        let at = ((p - o.origin) / o.cell).floor();
        (0..3).all(|a| at[a] >= 0.0 && at[a] < o.dims[a] as f64) && places[((at.z as usize) * o.dims[1] + at.y as usize) * o.dims[0] + at.x as usize]
    };
    let mut last = None;
    for by in FULLER {
        if stop.load(Relaxed) {
            return Err(construct_fea::STOPPED.into());
        }
        let s = shape(by * o.cell)?.mesh;
        let model = Model::new(&s, &g, &exact, o.cell, &placed);
        let mut form = model.best(not)?;
        // a form cuts corners: it runs as much further out as its volume then lacks
        let wanted = construct_mesh::analyse(&s, 45.0).volume;
        let mut more = 0.0;
        for _ in 0..3 {
            let a = construct_mesh::analyse(&form.mesh, 45.0);
            let lacks = (wanted - a.volume) / a.area.max(1e-9);
            if lacks.abs() < 0.01 * o.cell {
                break;
            }
            more = (more + lacks).clamp(-0.2 * o.cell, 0.2 * o.cell);
            let next = model.formed(form.thick, more)?;
            if form.sound() && !next.sound() {
                // further out it closes a narrow gap on itself
                break;
            }
            form = next;
        }
        if !form.sound() {
            return Err("no form without faults was found for this shape: use its mesh, or take a finer detail".into());
        }
        let checked = study(j, q, l, o, &form.mesh, 1)?;
        let holds = keeps(l, &checked);
        last = Some((form, by * o.cell, checked, holds));
        if holds {
            break;
        }
    }
    let (form, fuller, checked, holds) = last.ok_or("nothing is left of the part")?;
    let Formed { cage, mesh, into, off, .. } = form;
    let finer = if o.solid.iter().filter(|s| **s).count() * 8 <= FINER { Some(study(j, q, l, o, &mesh, 2)?) } else { None };
    let (_, all, bodies) = filled(j, q, o, &mesh, 2);
    let new = all.iter().zip(&bodies).filter(|(a, b)| **a && !**b).count() as f64 * (o.cell / 2.0).powi(3);
    let volume = new + j.places.iter().map(|p| if let Spot::Body(m) = &p.spot { construct_mesh::analyse(m, 45.0).volume } else { 0.0 }).sum::<f64>();
    Ok(Solid { cage, fuller, volume, mass: volume * j.material.density / 1000.0, off, into, mesh, checked, finer_holds: finer.as_ref().map(|f| keeps(l, f)), finer, holds })
}

#[cfg(test)]
mod tests {
    use super::super::smooth::tests::*;
    use super::*;
    use crate::tests::*;

    /// A ball: all faces have four sides, it is closed, and has the ball's volume.
    #[test]
    fn a_ball_becomes_a_form() {
        let j = join_of(vec![], DVec3::ZERO);
        let g = Grid::round(DVec3::splat(-13.0), 2.0, [13; 3]);
        let at = |e: usize| g.o + DVec3::new((e % g.n[0]) as f64, (e / g.n[0] % g.n[1]) as f64, (e / g.n[0] / g.n[1]) as f64) * g.step;
        let field: Vec<f32> = (0..g.n[0] * g.n[1] * g.n[2]).map(|e| ((at(e) - DVec3::new(0.13, 0.27, -0.19)).length() - 10.0) as f32).collect();
        let c = cage(&field, &g, &Exact::new(&j, &g, 2.0), FINE, (20, 3), 0.0, 0.0).unwrap();
        let l = c.links();
        assert!(c.is_closed() && c.faces.iter().all(|f| f.len() == 4));
        assert_eq!(c.points.len() + c.faces.len() - l.edges.len(), 2);
        let m = c.mesh(2);
        let ball = 4000.0 / 3.0 * std::f64::consts::PI;
        let off = m.points.iter().map(|p| ((*p - DVec3::new(0.13, 0.27, -0.19)).length() - 10.0).abs()).fold(0.0, f64::max);
        println!("{} faces, volume {:.3} %, off {off:.4}", c.faces.len(), 100.0 * (m.volume() / ball - 1.0));
        assert!((m.volume() / ball - 1.0).abs() < 0.02 && off < 0.1, "{off}");
    }

    /// Two cubes apart and one hollow: only the large one counts, and what is hollow does not.
    #[test]
    fn crumbs_and_hollows_do_not_count() {
        let mut m = block(DVec3::ZERO, DVec3::splat(10.0));
        for (at, size, out) in [(v(20.0, 0.0, 0.0), 1.0, true), (v(2.0, 2.0, 2.0), 5.0, false)] {
            let c = block(at, at + size);
            let from = m.positions.len() as u32;
            m.positions.extend(c.positions);
            m.indices.extend(c.indices.chunks_exact(3).flat_map(|t| if out { [t[0], t[1], t[2]] } else { [t[0], t[2], t[1]] }).map(|p| p + from));
        }
        let m = m.welded(1e-6);
        let large = of_large_parts(&m, 8.0);
        assert!(m.positions.iter().zip(large).all(|(p, l)| l == p.iter().all(|c| *c == 0.0 || *c == 10.0)));
    }

    /// Thin struts, straight and slanted, two cells thick: every section of the form has the area of the strut.
    #[test]
    fn thin_struts_keep_their_thickness() {
        let j = join_of(vec![], DVec3::ZERO);
        for (way, radius) in [(v(1.0, 0.0, 0.0), 2.0), (v(1.0, 0.3, 0.2), 2.0), (v(1.0, 1.0, 1.0), 2.0), (v(1.0, 0.7, 0.0), 1.6)] {
            let g = Grid::round(DVec3::splat(-20.0), 2.0, [20; 3]);
            let way = way.normalize();
            let at = |e: usize| g.o + DVec3::new((e % g.n[0]) as f64, (e / g.n[0] % g.n[1]) as f64, (e / g.n[0] / g.n[1]) as f64) * g.step - v(0.3, 0.2, -0.4);
            let field: Vec<f32> = (0..g.n[0] * g.n[1] * g.n[2]).map(|e| { let p = at(e); let t = p.dot(way).clamp(-15.0, 15.0); ((p - way * t).length() - radius) as f32 }).collect();
            let exact = Exact::new(&j, &g, 2.0);
            let (smooth, _, _) = construct_mesh::lattice::from_field(&field, g.o, g.step, g.n);
            let model = Model::new(&smooth, &g, &exact, 2.0, &|_| false);
            let f = model.best(0).unwrap();
            if radius < 2.0 {
                // a net no thicker cuts it, and that is seen though all that is left of it is right
                let cut = model.formed(0.0, 0.0).unwrap().off;
                assert!(cut > 1.5, "{cut}");
            }
            println!("off {:.2}, net {} cells further out", f.off, f.thick);
            assert!(f.sound() && f.off < 1.0, "{}", f.off);
            let m = f.mesh;
            let areas: Vec<f64> = (-12..=12).map(|t| {
                let [above, _] = construct_mesh::cut::plane_cut(&m, v(0.3, 0.2, -0.4) + way * t as f64, way, true);
                above.mesh.indices.chunks_exact(3).zip(&above.from).filter(|t| t.1.is_none()).map(|(t, _)| { let [a, b, c] = [0, 1, 2].map(|i| DVec3::from(above.mesh.positions[t[i] as usize].map(f64::from))); (b - a).cross(c - a).length() / 2.0 }).sum()
            }).collect();
            let least = areas.iter().copied().fold(f64::INFINITY, f64::min) / (std::f64::consts::PI * radius * radius);
            println!("{way:.2} {radius}: least section {:.0} % of the strut's", least * 100.0);
            assert!(least > 0.8, "{areas:.1?}");
        }
    }

    #[test]
    fn a_tie_becomes_a_solid() {
        let j = join_of(vec![body("left", block(DVec3::ZERO, v(5.0, 20.0, 20.0))), body("right", block(v(45.0, 0.0, 0.0), v(50.0, 20.0, 20.0)))], v(10_000.0, 0.0, 0.0));
        let q = join(&j).unwrap();
        let l = light(&j, 80);
        let r = lightest(&q.problem, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        let from = std::time::Instant::now();
        let s = solid(&j, &q, &l, &r.outcome, 0, &AtomicBool::new(false)).unwrap();
        println!("cells {:.1} g; form {:.1} g {:?}, fuller {}, off {:.3}, into {:.3}, {} faces, crossings {}, holds {}, {:.1} s", r.mass, s.mass, s.checked[0].stress, s.fuller, s.off, s.into, s.cage.faces.len(), crossings(&s.mesh, 0.6).len(), s.holds, from.elapsed().as_secs_f64());
        assert!(s.holds && crossings(&s.mesh, 0.6).is_empty() && s.into < TOUCH && s.cage.is_closed());
        assert!((s.mass / r.mass - 1.0).abs() < 0.1 && s.off < 1.25);
    }
}
