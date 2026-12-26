//! What [`lightest`] left of a part, smooth: where material was taken away the surface follows the field
//! the design was cut from, and everywhere else the part's own faces, edges and holes stay as they are.
//!
//! The net is laid round "part and design" with a point in every cell the surface goes through. Each
//! point is then put on the surfaces near it: on one, on the edge between two, or in a corner of three.

use super::join::{Cells, Join, Joined, Room};
use super::smooth::{design_field, even, FINE, Judge, FINER, Grid, Leans, Smooth, Thicker, crossings, furthest, keeps, made, more_at, ridges, strengthen, thicken, struts, study};
use super::solid::{between, faces_round, onto};
use super::*;
use construct_mesh::compare::Surface;
use nalgebra::{Matrix3, Vector3};

/// Normals nearer together than this belong to one surface; else there is an edge between them.
const SAME: f64 = 0.85;
/// The design goes on outside of the part by so many cells, so that it is the part's skin that ends it.
const ON: usize = 3;
/// What is less than this beneath the skin is on it (steps): a cut that runs nearly along a face would fray.
const FRAY: f64 = 0.35;

/// The part's skin, and that of the regions nothing may be in.
struct Skins(Vec<(Surface, f64)>);

impl Skins {
    fn new(p: &Problem) -> Result<Skins, String> {
        let one = |m: &TriMesh, side: f64| Surface::new(m).map(|s| (s, side)).ok_or_else(|| "a body has no surface".to_string());
        Ok(Skins(std::iter::once(one(&p.part, 1.0)).chain(p.empty.iter().map(|m| one(m, -1.0))).collect::<Result<_, _>>()?))
    }

    /// The skin that ends the room next to a place: how far it is outside, where, and which way it looks.
    fn at(&self, p: DVec3, far: f64) -> Option<(f64, DVec3, DVec3)> {
        self.0.iter().filter_map(|(s, side)| s.nearest(p, far).map(|n| (n.off * side, n.at, n.normal * *side))).max_by(|a, b| a.0.total_cmp(&b.0))
    }
}

/// All that is needed to make the shape as full as is asked.
struct Shaper<'a> {
    l: &'a Light,
    o: &'a Outcome,
    g: Grid,
    skins: Skins,
    free: Vec<f32>,
    hold: Vec<f32>,
    /// How far it is out of what stays (mm), below 0 in it; for a print alone, which would lose what hangs.
    stays: Vec<f32>,
    own: f32,
}

impl<'a> Shaper<'a> {
    fn new(p: &Problem, l: &'a Light, o: &'a Outcome) -> Result<Shaper<'a>, String> {
        if o.field.len() != o.solid.len() {
            return Err("the design was kept without what a smooth shape is made from".into());
        }
        let g = Grid::round(o.origin, o.cell, o.dims);
        let far = 2.0 * o.cell;
        let mut hold = g.outside(&p.part, far);
        for m in &p.empty {
            hold.iter_mut().zip(g.outside(m, far)).for_each(|(a, b)| *a = a.max(-b));
        }
        // the design with room round it, where it goes on as it is at the part's skin
        let dims = o.dims.map(|d| d + 2 * ON);
        let c = Cells { origin: o.origin - ON as f64 * o.cell, cell: o.cell, dims };
        let of = Cells { origin: o.origin, cell: o.cell, dims: o.dims };
        let within = |e: usize| { let at = c.at(e); (0..3).all(|a| (ON..ON + o.dims[a]).contains(&at[a])).then(|| of.id(at.map(|v| v - ON))) };
        let mut known: Vec<bool> = (0..c.count()).map(|e| within(e).is_some_and(|e| o.part[e])).collect();
        let of_design = design_field(o);
        let mut field: Vec<f32> = (0..c.count()).map(|e| within(e).filter(|_| known[e]).map_or(0.0, |e| of_design[e])).collect();
        let step = [1, dims[0], dims[0] * dims[1]];
        if let Some(a) = l.making.plate {
            // one outline all the way through
            for e in (0..c.count()).filter(|e| c.at(*e)[a] == 0) {
                let line = (0..dims[a]).map(|i| e + i * step[a]);
                let in_it: Vec<f32> = line.clone().filter(|e| known[*e]).map(|e| field[e]).collect();
                if !in_it.is_empty() {
                    let v = in_it.iter().sum::<f32>() / in_it.len() as f32;
                    line.for_each(|e| (field[e], known[e]) = (v, true));
                }
            }
        }
        for _ in 0..ON {
            let more: Vec<(usize, f32)> = (0..field.len())
                .filter(|e| !known[*e])
                .filter_map(|e| {
                    let at = c.at(e);
                    let beside = (0..3).flat_map(|a| [(at[a] > 0).then(|| e - step[a]), (at[a] + 1 < dims[a]).then(|| e + step[a])]).flatten();
                    beside.filter(|q| known[*q]).map(|q| field[q]).reduce(f32::max).map(|v| (e, v))
                })
                .collect();
            for (e, v) in more {
                (field[e], known[e]) = (v, true);
            }
        }
        let scale = (l.member / PLATE) as f32;
        let mut free: Vec<f32> = g.sample(&field, c.origin, o.cell, dims).into_iter().map(|v| (0.5 - v) * scale).collect();
        if let Some(b) = l.making.print {
            struts(&mut free, b, o, &g);
        }
        for m in &p.solid {
            free.iter_mut().zip(g.outside(m, far)).for_each(|(a, b)| *a = a.min(b));
        }
        // so full that there is as much of it as of the cells
        let wanted = o.solid.iter().filter(|s| **s).count() * FINE.pow(3);
        let much = |by: f32| free.par_chunks(4096).zip(hold.par_chunks(4096)).map(|(f, h)| f.iter().zip(h).map(|(f, h)| (0.5 - (f - by).max(*h) / g.step as f32).clamp(0.0, 1.0) as f64).sum::<f64>()).collect::<Vec<_>>().iter().sum::<f64>();
        let (mut lo, mut hi) = (-o.cell as f32, o.cell as f32);
        for _ in 0..16 {
            let mid = (lo + hi) / 2.0;
            if much(mid) < wanted as f64 { lo = mid } else { hi = mid }
        }
        let stays = if l.making.print.is_some() && !o.kept_cells.is_empty() {
            // on past the skin, which ends it, as the design does
            let mut on: Vec<bool> = (0..c.count()).map(|e| within(e).is_some_and(|e| o.kept_cells[e])).collect();
            let part: Vec<bool> = (0..c.count()).map(|e| within(e).is_some_and(|e| o.part[e])).collect();
            let grown = near(&on, dims, ON as f64, true);
            on.iter_mut().zip(grown.iter().zip(&part)).for_each(|(o, (g, p))| *o |= *g && !p);
            g.sample(&on.iter().map(|b| *b as u8 as f32).collect::<Vec<_>>(), c.origin, o.cell, dims).into_iter().map(|v| (0.5 - v) * o.cell as f32).collect()
        } else {
            vec![f32::INFINITY; g.count()]
        };
        Ok(Shaper { l, o, skins: Skins::new(p)?, g, free, hold, stays, own: (lo + hi) / 2.0 })
    }

    fn shape(&self, fuller: f64, thicker: &[Thicker]) -> Result<TriMesh, String> {
        let g = &self.g;
        let level = self.own + fuller as f32;
        let c = g.cells();
        let cell = FINE as f64 * g.step;
        let before: Vec<f32> = self.free.par_iter().enumerate().map(|(e, v)| v - level - if thicker.is_empty() { 0.0 } else { more_at(thicker, c.middle(c.at(e)), cell) as f32 }).collect();
        // what stays is there in full, whether anything is beneath it or not
        let mut field: Vec<f32> = before.iter().zip(&self.stays).zip(&self.hold).map(|((a, s), b)| a.min(*s).max(*b)).collect();
        let none = vec![f32::INFINITY; g.count()];
        made(&mut field, self.l, g, &none, &self.stays, &self.hold, Smoothing::Even);
        // the design by itself: as it was where the printer or the tool changed nothing
        let design: Vec<f32> = before.iter().zip(&self.hold).zip(&field).map(|((a, h), f)| if (a.max(*h) - f).abs() < 1e-6 { *a } else { *f }).collect();
        let (raw, faces) = faces_round(&field, g, 1, 0.0);
        if faces.is_empty() {
            return Err("nothing is left of the part".into());
        }
        let put: Vec<[DVec3; 2]> = raw.par_iter().map(|p| self.put(*p, &design)).collect();
        // on edges and corners; where that folds the surface, only on the nearest surface, else as it was
        let mut how = vec![0u8; raw.len()];
        let mut mesh = TriMesh::default();
        for _ in 0..8 {
            let at: Vec<DVec3> = (0..raw.len()).map(|i| match how[i] { 0 => put[i][0], 1 => put[i][1], _ => raw[i] }).collect();
            mesh = triangles(&at, &faces);
            let bad = crossings(&mesh, g.step);
            if bad.is_empty() {
                break;
            }
            let mut changed = false;
            for (i, h) in how.iter_mut().enumerate().filter(|(_, h)| **h < 2) {
                if bad.iter().any(|b| b.distance(at[i]) < 1.5 * g.step) {
                    (*h, changed) = (*h + 1, true);
                }
            }
            if !changed {
                break;
            }
        }
        let mut mesh = without_films(without_crumbs(&mesh, (0.5 / FINE as f64 * self.l.member).powi(3), self.o));
        if let Some(b) = self.l.making.print {
            // the part's own faces stay where they are, and so does the underside of what stays and hangs: it is no arch
            let stays = |p: DVec3| self.stays[0].is_finite() && between(&self.stays, g, p).0 < 0.3 * cell;
            let fixed = |p| self.skins.at(p, 0.3 * g.step).is_some() || stays(p);
            let leans = Leans::new(b, self.o, &fixed);
            even(&mut mesh, &|p| p.dot(leans.up) <= leans.over || (leans.fixed)(p), g.step);
            ridges(&mut mesh, &leans, cell, g.step);
        }
        Ok(mesh)
    }

    /// A point of the net on the edge or corner it is at, and on the nearest surface alone.
    fn put(&self, p: DVec3, design: &[f32]) -> [DVec3; 2] {
        let (g, step) = (&self.g, self.g.step);
        let value = |p: DVec3| between(design, g, p);
        // where the surface ends at the skin, and where at the design
        let skin = |q: DVec3| self.skins.at(q, 2.0 * step).filter(|s| value(s.1).0 < 0.02 * step).map(|s| (s.1, s.2));
        let cut = |q: DVec3| {
            let at = onto(design, g, q);
            let (v, slope) = value(at);
            (v.abs() < 0.02 * step && slope.length() > 1e-3 && self.skins.at(at, 2.0 * step).is_none_or(|s| s.0 < 0.02 * step)).then(|| (at, slope.normalize()))
        };
        let one = match (skin(p), cut(p)) {
            (Some(a), Some(b)) => if a.0.distance(p) <= b.0.distance(p) { a.0 } else { b.0 },
            (Some(a), None) | (None, Some(a)) => a.0,
            (None, None) => p,
        };
        // onto the skin, if it is all but there or a little outside
        let near = |x: DVec3| self.skins.at(x, 2.0 * step).filter(|s| s.0 > -FRAY * step).map_or(x, |s| s.1);
        let one = near(if one.distance(p) < 1.2 * step { one } else { p });
        let mut planes: Vec<(DVec3, DVec3)> = Vec::new();
        for k in 0..27 {
            let q = p + DVec3::new((k % 3) as f64 - 1.0, (k / 3 % 3) as f64 - 1.0, (k / 9) as f64 - 1.0) * 0.5 * step;
            planes.extend([skin(q), cut(q)].into_iter().flatten().filter(|s| s.0.distance(p) < 0.95 * step));
        }
        let edge = planes.iter().any(|a| planes.iter().any(|b| a.1.dot(b.1) < SAME));
        if !edge {
            return [one, one];
        }
        let mut x = p;
        for _ in 0..4 {
            let (mut a, mut b) = (Matrix3::<f64>::identity() * (1e-3 * planes.len() as f64), Vector3::<f64>::zeros());
            for (at, n) in &planes {
                let v = Vector3::new(n.x, n.y, n.z);
                a += v * v.transpose();
                b += v * n.dot(*at - x);
            }
            let Some(d) = a.cholesky().map(|c| c.solve(&b)) else { return [one, one] };
            x += DVec3::new(d.x, d.y, d.z);
        }
        if x.distance(p) < 1.2 * step { [near(x), one] } else { [one, one] }
    }
}

/// Four-sided faces as triangles, cut along the way that bends less.
fn triangles(at: &[DVec3], faces: &[Vec<u32>]) -> TriMesh {
    let up = |t: [u32; 3]| { let [a, b, c] = t.map(|i| at[i as usize]); (b - a).cross(c - a) };
    let bend = |p: [[u32; 3]; 2]| { let [a, b] = p.map(up); if a.length().min(b.length()) < 1e-12 { -1.0 } else { a.normalize().dot(b.normalize()) } };
    let indices = faces
        .iter()
        .flat_map(|f| {
            let [a, b, c, d] = [f[0], f[1], f[2], f[3]];
            let ways = [[[a, b, c], [a, c, d]], [[a, b, d], [b, c, d]]];
            let k = usize::from(bend(ways[1]) > bend(ways[0]) + 1e-9);
            ways[k].into_iter().flatten()
        })
        .collect();
    TriMesh { positions: at.iter().map(|p| p.as_vec3().to_array()).collect(), indices }
}

/// The mesh without hollows smaller than `least` (mm³) and without loose pieces: those that no support, load or region
/// that has to stay is on. They carry nothing, and fall off when the part is made.
fn without_crumbs(m: &TriMesh, least: f64, o: &Outcome) -> TriMesh {
    let (of, volume) = pieces(m);
    let kept = |p: DVec3| {
        // a corner on the skin is beside its cell
        let c = (p - o.origin) / o.cell;
        let r = |a: usize| ((c[a] - 0.1).floor().max(0.0) as usize)..((c[a] + 0.1).floor() as i64 + 1).clamp(0, o.dims[a] as i64) as usize;
        r(2).any(|k| r(1).any(|j| r(0).any(|i| o.kept_cells[(k * o.dims[1] + j) * o.dims[0] + i])))
    };
    let at: Vec<DVec3> = m.positions.iter().map(|p| DVec3::from(p.map(f64::from))).collect();
    let mut stays: std::collections::BTreeSet<u32> = (0..at.len()).filter(|i| volume[&of[*i]] > 0.0 && kept(at[*i])).map(|i| of[i]).collect();
    // what has to stay can lie all within: then it is the largest
    if let (true, Some(most)) = (stays.is_empty(), volume.iter().max_by(|a, b| a.1.total_cmp(b.1))) {
        stays.insert(*most.0);
    }
    // a hollow goes with the piece it is in
    for (hollow, _) in volume.iter().filter(|v| *v.1 < -least) {
        let p = at[*hollow as usize];
        let mut round = std::collections::BTreeMap::<u32, f64>::new();
        for t in m.indices.chunks_exact(3).filter(|t| volume[&of[t[0] as usize]] > 0.0) {
            // the share of all directions the triangle takes up, seen from there (Van Oosterom and Strackee 1983)
            let [a, b, c] = [0, 1, 2].map(|i| at[t[i] as usize] - p);
            let (x, y, z) = (a.length(), b.length(), c.length());
            *round.entry(of[t[0] as usize]).or_default() += 2.0 * a.dot(b.cross(c)).same_atan2(x * y * z + a.dot(b) * z + b.dot(c) * x + c.dot(a) * y);
        }
        if round.iter().any(|(piece, v)| *v > std::f64::consts::TAU && stays.contains(piece)) {
            stays.insert(*hollow);
        }
    }
    let keep: Vec<bool> = of.iter().map(|p| stays.contains(p)).collect();
    let mut to = vec![u32::MAX; keep.len()];
    let mut positions = Vec::new();
    for i in (0..keep.len()).filter(|i| keep[*i]) {
        to[i] = positions.len() as u32;
        positions.push(m.positions[i]);
    }
    TriMesh { positions, indices: m.indices.chunks_exact(3).filter(|t| keep[t[0] as usize]).flatten().map(|i| to[*i as usize]).collect() }
}

/// The mesh without films: where members only just touch, two triangles can lie on each other back to back, with nothing between.
fn without_films(m: TriMesh) -> TriMesh {
    let at = |i: u32| m.positions[i as usize].map(|v| (v + 0.0).to_bits());
    // a triangle from its least corner on, and the same one seen from behind
    let from_least = |t: [[u32; 3]; 3]| { let k = (0..3).min_by_key(|k| t[*k]).unwrap_or(0); [t[k], t[(k + 1) % 3], t[(k + 2) % 3]] };
    let mut there: std::collections::HashMap<[[u32; 3]; 3], Vec<usize>> = Default::default();
    let mut gone = vec![false; m.indices.len() / 3];
    for (n, t) in m.indices.chunks_exact(3).enumerate() {
        let [a, b, c] = [at(t[0]), at(t[1]), at(t[2])];
        if let Some(other) = there.get_mut(&from_least([c, b, a])).and_then(Vec::pop) {
            (gone[n], gone[other]) = (true, true);
        } else {
            there.entry(from_least([a, b, c])).or_default().push(n);
        }
    }
    let mut left: Vec<u32> = m.indices.chunks_exact(3).zip(gone).filter(|(_, g)| !g).flat_map(|(t, _)| t.iter().copied()).collect();
    // corners in one place are one: moved each by itself the surface would tear there
    let (mut one, mut positions) = (std::collections::HashMap::<[u32; 3], u32>::new(), vec![]);
    for i in &mut left {
        *i = *one.entry(at(*i)).or_insert_with(|| { positions.push(m.positions[*i as usize]); positions.len() as u32 - 1 });
    }
    TriMesh { positions, indices: left.chunks_exact(3).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).flatten().copied().collect() }
}

/// For each corner the piece it is of, and the volume within each; below 0 for a hollow.
fn pieces(m: &TriMesh) -> (Vec<u32>, std::collections::BTreeMap<u32, f64>) {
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
    let of: Vec<u32> = (0..to.len() as u32).map(|i| root(&mut to, i)).collect();
    let mut volume = std::collections::BTreeMap::new();
    for t in m.indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|i| DVec3::from(m.positions[t[i] as usize].map(f64::from)));
        *volume.entry(of[t[0] as usize]).or_insert(0.0) += a.dot(b.cross(c)) / 6.0;
    }
    (of, volume)
}

/// A part without places is a join of nothing, in a room that is the part.
fn alone(p: &Problem, l: &Light, o: &Outcome) -> (Join, Joined) {
    let j = Join { places: vec![], cases: vec![], clear: vec![], room: Room::Body(p.part.clone()), material: p.material, cell: o.cell, member: l.member, along: false };
    let q = Joined { problem: p.clone(), origin: o.origin, dims: o.dims, places: vec![], clear: vec![false; o.solid.len()], bodies: vec![], notes: vec![] };
    (j, q)
}

/// Why there is no study on a part's surface.
enum Not {
    Stopped,
    Because(&'static str),
}

/// So often a part is made thicker in the places where a study on its surface finds too much stress.
const PLACES: usize = 5;

/// At most about so many corners of elements.
const CORNERS: f64 = 5e5;
/// How far a part moves is the same to a few percent by cubes and on its surface: with more between them something is missing.
const ALIKE: f64 = 0.2;
/// Where those do not fit, no more than this with smaller ones: that takes five minutes for each load case, once.
const MOST: f64 = 1e6;

/// Two triangles that meet at more than this (degrees) make an edge.
const EDGE: f64 = 30.0;

/// The edges of a finished part for its study. In a sharp inner corner the stress has no true value and is told apart; the user's own
/// part can have those. A crease the search left is none of that: what it shows is a peak that counts, so it is no edge here.
fn edges_for(mesh: &TriMesh, part: &TriMesh) -> Vec<[DVec3; 2]> {
    // each edge with whether it is an inner one
    let of = |m: &TriMesh| {
        let at = |i: u32| m.positions[i as usize].map(|v| (f64::from(v) * 1e4).round() as i64);
        let mut half: std::collections::HashMap<[[i64; 3]; 2], (DVec3, DVec3)> = Default::default();
        let mut out = vec![];
        for (n, t) in m.indices.chunks_exact(3).enumerate() {
            let p = m.tri(n);
            let up = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
            for k in 0..3 {
                let (a, b) = (at(t[k]), at(t[(k + 1) % 3]));
                let across = p[(k + 2) % 3];
                match half.remove(&[b, a]) {
                    None => { half.insert([a, b], (up, across)); }
                    Some((other, _)) if up == DVec3::ZERO || other == DVec3::ZERO => {}
                    Some((other, _)) if other.angle_between(up).to_degrees() > EDGE => out.push(([p[k], p[(k + 1) % 3]], other.dot(across - p[k]) > 0.0)),
                    Some(_) => {}
                }
            }
        }
        out
    };
    let own: Vec<[DVec3; 2]> = of(part).into_iter().filter(|e| e.1).map(|e| e.0).collect();
    let on = |p: DVec3| own.iter().any(|[a, b]| { let t = ((p - *a).dot(*b - *a) / (*b - *a).length_squared()).clamp(0.0, 1.0); p.distance(a.lerp(*b, t)) < 1e-3 });
    of(mesh).into_iter().filter(|([a, b], inner)| !inner || on(*a) && on(*b)).map(|e| e.0).collect()
}

/// How long the elements are to be (mm), where the part is not too large for that.
fn fine(l: &Light) -> f64 {
    l.member / if l.making.print.is_some() { 5.0 } else { 3.0 }
}

/// How long the elements are (mm): three through a member, seven corners for each cube of their size. On five parts of the search with
/// members of 3 mm the safety was the same to a tenth with elements a third smaller, also where they were made smaller still in places.
/// A print has kinks where one strut holds the next: there it took five to a member until the figure stayed.
fn sized(l: &Light, volume: f64) -> f64 {
    fine(l).max((7.0 * volume / CORNERS).cbrt())
}

/// Studies a finished part with elements that follow its surface. What the cubes tell as
/// well is taken from them: how far the places move that have a limit, and how it swings.
#[allow(clippy::type_complexity)]
fn judged(p: &Problem, l: &Light, mesh: &TriMesh, volume: f64, cubes: &[Checked], hot: &mut Vec<(DVec3, f64)>) -> Result<(Vec<Checked>, Vec<Option<(String, f64)>>), Not> {
    if cubes.iter().any(|c| !c.stress.is_finite()) {
        return Err(Not::Because("as it does not hang together"));
    }
    let size = sized(l, volume);
    let edges = edges_for(mesh, &p.part);
    let (mut out, mut apart) = (vec![], vec![]);
    for (c, by) in p.cases.iter().zip(cubes) {
        let mut study = construct_fea::Study::new(p.material, size);
        (study.fixed, study.sliding, study.loads, study.temperature) = (c.fixed.clone(), c.sliding.clone(), c.loads.clone(), c.heat.as_ref().map(|h| h.rise.clone()));
        // where the shape runs out into the part's own face it does so like a feather: less of it is on the safe side.
        // That no wall went that counts is seen by how far the part moves, see below
        study.feather = l.member * l.member;
        study.edges = Some(edges.clone());
        // smaller ones can fit where the first do not
        let mut found = None;
        for size in [size, (0.7 * size).max((7.0 * volume / MOST).cbrt())] {
            study.cell = size;
            match construct_fea::solve_on_surface(mesh, &study) {
                Err(e) if e == construct_fea::STOPPED => return Err(Not::Stopped),
                Err(_) => {}
                Ok(r) => {
                    found = Some(r);
                    break;
                }
            }
        }
        let Some(r) = found else { return Err(Not::Because("as elements did not fit into its surface")) };
        if (r.max_displacement / by.movement - 1.0).abs() > ALIKE {
            return Err(Not::Because("as a study on its surface moves otherwise than they do"));
        }
        let allowed = c.yields(&p.material) / l.asks().max(1e-9);
        let counts = |n: usize| r.elsewhere.as_ref().is_none_or(|e| e.away[n]);
        // a print can be weaker across its layers: pulled apart there it counts as that much more
        let layers = l.making.print.zip(l.making.across).map(|(b, share)| (b.axis, share));
        let pull = |n: usize| layers.map_or(0.0, |(a, share)| r.at.stress[n][a] / share);
        hot.extend((0..r.mesh.nodes.len()).filter(|n| counts(*n)).map(|n| (r.mesh.nodes[n], r.at.von_mises[n].max(pull(n)) / allowed)).filter(|h| h.1 > 0.99));
        let stress = r.elsewhere.as_ref().map_or(r.max_von_mises, |e| e.highest);
        let most = (0..r.mesh.nodes.len()).filter(|n| counts(*n)).map(pull).fold(0.0, f64::max);
        let across = layers.map(|(_, share)| most * share);
        apart.push(r.elsewhere.map(|e| (e.what.into(), r.max_von_mises)));
        out.push(Checked { stress, movement: r.max_displacement, safety: c.yields(&p.material) / stress.max(most), across, ..by.clone() });
    }
    Ok((out, apart))
}

/// Smooths what [`lightest`] left of a part, and works its figures out again.
pub fn smooth_part(p: &Problem, l: &Light, o: &Outcome, stop: &AtomicBool) -> Result<Smooth, String> {
    let shaper = Shaper::new(p, l, o)?;
    let (j, q) = alone(p, l, o);
    let volume_of = |m: &TriMesh| pieces(m).1.values().sum::<f64>();
    let made = strengthen(&j, &q, l, o, &|fuller, thicker| shaper.shape(fuller, thicker), &|m| (m, volume_of(m)), stop)?;
    let (mut mesh, fuller, mut checked, mut holds, mut short, mut thicker) = (made.part, made.fuller, made.checked, made.holds, made.short, made.thicker);
    let mut volume = volume_of(&mesh);
    let mut hot = vec![];
    let mut found = judged(p, l, &mesh, volume, &checked, &mut hot);
    // where it is too weak in some places only, it gets thicker there. Its figures go up and down on the way: the best counts
    let least = |c: &[Checked]| c.iter().map(|c| c.safety).fold(f64::INFINITY, f64::min) / l.asks();
    if holds && l.weighs.is_none() {
        let (mut there, mut at, mut still) = (thicker.clone(), hot, 0);
        for _ in 0..PLACES {
            let Ok((by, _)) = &found else { break };
            if keeps(l, by) || least(by) < 0.5 || !thicken(&mut there, std::mem::take(&mut at), o.cell) {
                break;
            }
            let Ok(next) = shaper.shape(fuller, &there) else { break };
            let much = volume_of(&next);
            match judged(p, l, &next, much, &checked, &mut at) {
                Err(Not::Stopped) => return Err(construct_fea::STOPPED.into()),
                Err(_) => break,
                Ok(new) => {
                    let had = found.as_ref().map_or(0.0, |f| least(&f.0));
                    // twice next to nothing gained: there is no room there, or it is the stress of what lies beside it
                    still = if least(&new.0) > had + 0.01 { 0 } else { still + 1 };
                    if least(&new.0) > had {
                        (found, mesh, volume, thicker) = (Ok(new), next, much, there.clone());
                    }
                    if at.is_empty() || still > 1 {
                        break;
                    }
                }
            }
        }
    }
    let judge = match found {
        Ok((by, apart)) => {
            // (one that the cubes find too weak is made stronger for them first)
            if holds && !keeps(l, &by) {
                (holds, short) = (false, by.iter().map(|c| c.safety).reduce(f64::min));
            }
            checked = by;
            Judge::Surface { apart, coarse: sized(l, volume) > 1.05 * fine(l) }
        }
        Err(Not::Stopped) => return Err(construct_fea::STOPPED.into()),
        Err(Not::Because(why)) => Judge::Cubes(why),
    };
    let on_it = matches!(judge, Judge::Surface { .. });
    let finer = if !on_it && o.solid.iter().filter(|s| **s).count() * 8 <= FINER { Some(study(&j, &q, l, o, &mesh, 2)?) } else { None };
    Ok(Smooth {
        judge,
        thicker,
        short,
        off: furthest(&mesh, o, &vec![false; o.solid.len()]),
        fuller,
        volume,
        mass: volume * p.material.density / 1000.0,
        hollows: pieces(&mesh).1.values().filter(|v| **v < 0.0).count(),
        crossings: crossings(&mesh, o.cell / FINE as f64).len(),
        finer_holds: if on_it { Some(holds) } else { finer.as_ref().map(|f| keeps(l, f)) },
        finer,
        checked,
        holds,
        mesh,
    })
}

/// The smooth part against the way it is made, see [`measure`].
pub fn measure_part(p: &Problem, l: &Light, o: &Outcome, mesh: &TriMesh) -> Vec<Measured> {
    let (j, q) = alone(p, l, o);
    measure(&j, &q, l, o, mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::*;
    use construct_mesh::analyse;

    fn light(making: Making, member: f64, steps: usize) -> Light {
        Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making, member, thickest: None, steps, threads: 8 }
    }

    fn made_smooth(name: &str, p: &Problem, l: &Light) -> (Lightest, Smooth) {
        let r = lightest(p, l, &AtomicBool::new(false), &mut |_| true).unwrap();
        let t = std::time::Instant::now();
        let s = smooth_part(p, l, &r.outcome, &AtomicBool::new(false)).unwrap();
        println!("{name}: cells {:.2} g safety {:.2}; smooth {:.2} g, {:.2} mm fuller, safety {:.2} (finer {:?}), {} triangles, {} hollows, {} crossings, up to {:.2} mm off, {:.1} s", r.mass, r.safety(), s.mass, s.fuller, s.checked[0].safety, s.finer.as_ref().map(|f| f[0].safety), s.mesh.triangle_count(), s.hollows, s.crossings, s.off, t.elapsed().as_secs_f64());
        for m in measure_part(p, l, &r.outcome, &s.mesh) {
            println!("  {}", m.said);
        }
        if let Ok(d) = std::env::var("OUT") {
            std::fs::write(format!("{d}/{name}.stl"), construct_mesh::write_stl_binary(&s.mesh, name)).unwrap();
        }
        assert!(analyse(&s.mesh, 45.0).watertight(), "{name} is not closed");
        assert_eq!(s.crossings, 0, "{name}");
        // nothing outside of the part, and what is all but on its skin is on it
        let skin = Surface::new(&p.part).unwrap();
        let far: Vec<f64> = s.mesh.positions.iter().filter_map(|q| skin.nearest(DVec3::from(q.map(f64::from)), p.cell)).map(|n| n.off).collect();
        let (out, on, about) = (far.iter().copied().fold(f64::MIN, f64::max), far.iter().filter(|d| d.abs() < 1e-4).count(), far.iter().filter(|d| d.abs() >= 1e-4 && **d > -0.1 * p.cell).count());
        println!("  furthest out {out:.6}, {on} corners on the skin, {about} just beneath it");
        assert!(out < 1e-3 && about * 20 < on, "{name}");
        (r, s)
    }

    /// A streak in the field that never became cells stays away, however full the part is made. (One that hangs on the part:
    /// a loose one is a crumb.)
    #[test]
    fn a_faint_streak_is_no_limb() {
        let mut p = arm(v(40.0, 8.0, 24.0), 1.0, &[]);
        p.cases = vec![crate::Case { name: "a".into(), weight: 1.0, fixed: vec![flat(v(0.0, 0.0, 16.0), v(0.0, 8.0, 24.0))], sliding: vec![], loads: vec![construct_fea::Load::Force { patch: flat(v(40.0, 0.0, 16.0), v(40.0, 8.0, 24.0)), force: v(0.0, 0.0, -300.0) }], heat: None }];
        let l = light(Making::default(), 3.0, 1);
        let mut o = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap().outcome;
        let at = |e: usize| [e % 40, e / 40 % 8, e / 320];
        o.solid = (0..o.solid.len()).map(|e| at(e)[2] >= 16).collect();
        o.kept_cells = (0..o.solid.len()).map(|e| at(e)[2] >= 16 && at(e)[0] == 0).collect();
        o.field = (0..o.solid.len()).map(|e| if at(e)[2] >= 16 { 1.0 } else { 0.0 }).collect();
        let plain = Shaper::new(&p, &l, &o).unwrap();
        let clean = [0.0, 1.0].map(|f| plain.shape(f, &[]).unwrap());
        (0..o.field.len()).filter(|e| { let [x, y, z] = at(*e); (18..22).contains(&x) && (2..6).contains(&y) && (4..16).contains(&z) }).for_each(|e| o.field[e] = 0.49);
        let streaked = Shaper::new(&p, &l, &o).unwrap();
        for (f, clean) in [0.0, 1.0].into_iter().zip(clean) {
            let m = streaked.shape(f, &[]).unwrap();
            let low = |m: &TriMesh| m.positions.iter().map(|p| p[2]).fold(f32::INFINITY, f32::min);
            println!("{f} fuller: down to {:.2} for {:.2}", low(&m), low(&clean));
            assert!(low(&m) > 14.0 && low(&m) > low(&clean) - 2.0);
        }
    }

    /// A held block with a hollow in it, a lump beside it that has a hollow too, and a small hollow: the block and its
    /// large hollow stay.
    #[test]
    fn what_floats_beside_the_part_is_left_out() {
        let cube = |lo: DVec3, size: f64, out: bool| {
            let mut m = block(lo, lo + size);
            if !out {
                m.indices.chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
            }
            m
        };
        let mut m = TriMesh::default();
        for one in [cube(DVec3::ZERO, 10.0, true), cube(DVec3::splat(3.0), 4.0, false), cube(DVec3::splat(0.5), 0.1, false), cube(v(14.0, 2.0, 2.0), 5.0, true), cube(v(15.0, 3.0, 3.0), 3.0, false)] {
            let from = m.positions.len() as u32;
            m.positions.extend(one.positions);
            m.indices.extend(one.indices.iter().map(|i| i + from));
        }
        let mut o = Outcome::of_cells(DVec3::ZERO, 1.0, [20, 10, 10], vec![true; 2000], vec![]);
        o.kept_cells = (0..2000).map(|e| e % 20 == 0).collect();
        let left = without_crumbs(&m, 0.01, &o);
        assert_eq!(pieces(&left).1.len(), 2);
        let volume = analyse(&left, 45.0).volume;
        assert!((volume - (1000.0 - 64.0)).abs() < 1e-3, "{volume}");
        // and with nothing named that has to stay, the largest does
        o.kept_cells = vec![false; 2000];
        assert_eq!(without_crumbs(&m, 0.01, &o).indices, left.indices);
    }

    /// A part that is not printed is judged by a study on its surface: it holds if that says so, and where it does not the search is told
    /// how far it is off.
    fn by_its_surface(s: &Smooth, asked: f64) {
        assert!(matches!(&s.judge, Judge::Surface { apart, coarse: false } if apart.len() == s.checked.len()) && s.finer.is_none() && s.finer_holds == Some(s.holds), "{:?}", s.judge);
        let least = s.checked.iter().map(|c| c.safety).fold(f64::INFINITY, f64::min);
        assert!(s.holds == (least >= asked) && (s.holds || s.short == Some(least)), "{least} {:?}", s.short);
        assert!(s.judge.said(&s.checked).starts_with("The figures are from a study that follows its surface, right to about a tenth."));
    }

    /// Of a block with a step the inner edge is an edge for the study, and so are all outer ones. A groove that the search left in it
    /// is a crease: a peak there counts.
    #[test]
    fn creases_of_the_search_are_no_edges() {
        let step = |groove: f64| {
            let line = [(0.0, 0.0), (15.0, 0.0), (16.0, groove), (17.0, 0.0), (30.0, 0.0), (30.0, 10.0), (10.0, 10.0), (10.0, 30.0), (0.0, 30.0)];
            let n = line.len() as u32;
            let mut m = TriMesh::default();
            [0.0f32, 20.0].iter().for_each(|y| line.iter().for_each(|(x, z)| m.positions.push([*x as f32, *y, *z as f32])));
            (0..n).for_each(|i| { let k = (i + 1) % n; m.indices.extend([i, k + n, k, i, i + n, k + n]); });
            for t in [[0, 1, 6], [1, 2, 6], [2, 3, 5], [2, 5, 6], [3, 4, 5], [0, 6, 7], [0, 7, 8]] {
                m.indices.extend([t[0], t[2], t[1]].map(|v: u32| v + n));
                m.indices.extend(t);
            }
            m
        };
        let along = |e: &[[DVec3; 2]], x: f64, z: f64| e.iter().filter(|e| e.iter().all(|p| (p.x - x).abs() < 1e-3 && (p.z - z).abs() < 1e-3)).count();
        let part = step(0.0);
        let e = edges_for(&step(2.0), &part);
        // the inner edge of the step, the outer ones, and of the groove its rims but not its bottom
        assert_eq!([along(&e, 10.0, 10.0), along(&e, 30.0, 0.0), along(&e, 15.0, 0.0), along(&e, 16.0, 2.0)], [1, 1, 1, 0]);
    }

    /// The area of a mesh that lies in a plane square to an axis.
    fn flat_area(m: &TriMesh, axis: usize, at: f64) -> f64 {
        (0..m.triangle_count()).map(|t| m.tri(t)).filter(|t| t.iter().all(|p| (p[axis] - at).abs() < 1e-4)).map(|t| (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0).sum()
    }

    #[test]
    fn a_thinned_arm_is_smooth_and_keeps_its_faces() {
        let p = arm(v(60.0, 20.0, 30.0), 2.0, &[v(0.0, 0.0, -3000.0)]);
        let (r, s) = made_smooth("arm", &p, &light(Making::default(), 5.0, 60));
        assert!(r.holds);
        by_its_surface(&s, 2.0);
        // the held face is still all there, with its corners
        assert!((flat_area(&s.mesh, 0, 0.0) - 600.0).abs() < 0.01, "{}", flat_area(&s.mesh, 0, 0.0));
        for c in [v(0.0, 0.0, 0.0), v(0.0, 20.0, 0.0), v(0.0, 0.0, 30.0), v(0.0, 20.0, 30.0)] {
            assert!(s.mesh.positions.iter().any(|q| DVec3::from(q.map(f64::from)).distance(c) < 1e-3), "{c}");
        }
        assert!(s.mass < 1.35 * r.mass);
    }

    /// A tube with 64 sides.
    fn tube(outer: f64, inner: f64, high: f64) -> TriMesh {
        let n = 64u32;
        let mut m = TriMesh::default();
        for i in 0..n {
            let (s, c) = (f64::from(i) * std::f64::consts::TAU / f64::from(n)).sin_cos();
            for (r, z) in [(outer, 0.0), (outer, high), (inner, 0.0), (inner, high)] {
                m.positions.push([(r * c) as f32, (r * s) as f32, z as f32]);
            }
        }
        for i in 0..n {
            let [a, b, c, d] = [0, 1, 2, 3].map(|k| i * 4 + k);
            let [e, f, g, h] = [0, 1, 2, 3].map(|k| (i + 1) % n * 4 + k);
            for q in [[a, e, f, b], [g, c, d, h], [b, f, h, d], [e, a, c, g]] {
                m.indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
            }
        }
        m
    }

    #[test]
    fn a_bore_stays_round_and_its_rims_sharp() {
        let part = tube(24.0, 8.0, 12.0);
        assert!(analyse(&part, 45.0).watertight() && analyse(&part, 45.0).volume > 0.0);
        let side = |r: f64, some: &dyn Fn(DVec3) -> bool| -> Patch { (0..part.triangle_count()).map(|t| part.tri(t)).filter(|t| t.iter().all(|p| (p.truncate().length() - r).abs() < 1e-3) && some((t[0] + t[1] + t[2]) / 3.0)).collect() };
        let (held, pushed) = (side(24.0, &|p| p.x < -16.0), side(8.0, &|p| p.x > 0.0));
        let p = Problem { part, ..arm(v(1.0, 1.0, 1.0), 1.5, &[v(0.0, 0.0, 0.0)]) };
        let mut p = p;
        p.cases[0].fixed = vec![held];
        p.cases[0].loads = vec![Load::Force { patch: pushed, force: v(4000.0, 0.0, 0.0) }];
        let (r, s) = made_smooth("bore", &p, &light(Making::default(), 4.0, 60));
        // the wall round the bore is a cell or two thick: there cubes see half of the stress, and only the study on the surface tells
        assert!(r.holds && r.safety() > 2.0 && !s.holds && s.checked[0].safety < 1.4);
        by_its_surface(&s, 2.0);
        // on the rim of the bore, where it is loaded: corners on the top, on the wall as well
        let rim: Vec<f64> = s.mesh.positions.iter().map(|q| DVec3::from(q.map(f64::from))).filter(|q| (q.z - 12.0).abs() < 0.2 && q.truncate().length() < 8.3 && q.x > 1.0).map(|q| (q.z - 12.0).abs()).collect();
        let sharp = rim.iter().filter(|d| **d < 1e-3).count();
        println!("  {sharp} of {} corners by the rim are on it", rim.len());
        assert!(sharp >= 12 && sharp * 10 >= rim.len() * 9);
    }

    /// A block of 40 x 20 x 40 with a round hole of 6 mm radius across it, along y.
    fn holed() -> TriMesh {
        let n = 64u32;
        let mut m = TriMesh::default();
        for i in 0..n {
            let (s, c) = (f64::from(i) * std::f64::consts::TAU / f64::from(n)).sin_cos();
            let far = 20.0 / c.abs().max(s.abs());
            for (r, y) in [(far, 0.0), (far, 20.0), (6.0, 0.0), (6.0, 20.0)] {
                m.positions.push([(20.0 + r * c) as f32, y as f32, (20.0 + r * s) as f32]);
            }
        }
        for i in 0..n {
            let [a, b, c, d] = [0, 1, 2, 3].map(|k| i * 4 + k);
            let [e, f, g, h] = [0, 1, 2, 3].map(|k| (i + 1) % n * 4 + k);
            for q in [[a, b, f, e], [g, h, d, c], [b, d, h, f], [e, g, c, a]] {
                m.indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
            }
        }
        m
    }

    /// The faces that are held and loaded are all there in the smooth part, by their areas, whether they hang or not; and what hangs is
    /// told. Of the top of the T there were 564 of 1200 mm².
    #[test]
    fn a_print_keeps_all_of_its_held_and_loaded_faces() {
        let print = |down| light(Making { print: Some(Build { axis: 2, down, overhang: 45.0 }), ..Default::default() }, 4.0, 40);
        let all = |s: &Smooth, axis: usize, at: f64, is: f64| { let a = flat_area(&s.mesh, axis, at); assert!((a / is - 1.0).abs() < 0.01, "{a} of {is}") };
        let supports = |p: &Problem, l: &Light, r: &Lightest, s: &Smooth| measure_part(p, l, &r.outcome, &s.mesh).iter().any(|m| m.supports && m.said.contains("NEEDS SUPPORTS"));
        let p = tee(2.0, Some(0.0), Some(38.0), v(0.0, 0.0, -2000.0));
        assert!(analyse(&p.part, 45.0).watertight() && (analyse(&p.part, 45.0).volume - 16800.0).abs() < 0.01);
        for down in [false, true] {
            let (r, s) = made_smooth(if down { "tee on its head" } else { "tee" }, &p, &print(down));
            all(&s, 2, 38.0, 1200.0);
            all(&s, 2, 0.0, 240.0);
            assert_eq!(supports(&p, &print(down), &r, &s), !down);
        }
        // a block held at one side
        let mut p = arm(v(60.0, 20.0, 30.0), 2.0, &[v(0.0, 0.0, 1.0)]);
        p.cases[0].fixed = vec![flat(v(60.0, 0.0, 0.0), v(60.0, 20.0, 30.0))];
        p.cases[0].loads = vec![Load::Force { patch: flat(v(0.0, 0.0, 0.0), v(0.0, 20.0, 30.0)), force: v(0.0, 0.0, -1000.0) }];
        let (r, s) = made_smooth("held at one side", &p, &print(false));
        all(&s, 0, 60.0, 600.0);
        all(&s, 0, 0.0, 600.0);
        assert!(r.holds && s.holds && !supports(&p, &print(false), &r, &s));
        // a bolt's hole across, held all round; its roof hangs
        let part = holed();
        assert!(analyse(&part, 45.0).watertight() && analyse(&part, 45.0).volume > 0.0);
        let wall = |m: &TriMesh| -> Patch { (0..m.triangle_count()).map(|t| m.tri(t)).filter(|t| t.iter().all(|p| ((p.x - 20.0).hypot(p.z - 20.0) - 6.0).abs() < 0.02)).collect() };
        let area = |p: &Patch| p.iter().map(|t| (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0).sum::<f64>();
        let hole = wall(&part);
        let is = area(&hole);
        assert!((is - 2.0 * std::f64::consts::PI * 6.0 * 20.0).abs() < 2.0);
        let mut p = Problem { part, ..arm(v(1.0, 1.0, 1.0), 2.0, &[v(0.0, 0.0, 1.0)]) };
        p.cases[0].fixed = vec![hole];
        p.cases[0].loads = vec![Load::Force { patch: flat(v(40.0, 0.0, 0.0), v(40.0, 20.0, 40.0)), force: v(0.0, 0.0, -1000.0) }];
        let (r, s) = made_smooth("a hole across", &p, &print(false));
        let there = area(&wall(&s.mesh));
        println!("  {there:.0} of {is:.0} mm² of the hole's wall");
        assert!(there > 0.97 * is && r.holds && s.holds);
        all(&s, 0, 40.0, 800.0);
        assert!(supports(&p, &print(false), &r, &s));
    }

    /// Two blocks with a film between them, of two triangles back to back: it goes, and the blocks stay as they are.
    #[test]
    fn a_film_without_anything_in_it_goes() {
        let one = block(DVec3::ZERO, v(4.0, 4.0, 4.0));
        let mut m = one.clone();
        let n = m.positions.len() as u32;
        m.positions.extend([[4.0, 0.0, 0.0], [4.0, 0.0, 4.0], [6.0, 0.0, 2.0]]);
        m.indices.extend([n, n + 1, n + 2, n + 2, n + 1, n]);
        assert!(!analyse(&m, 45.0).watertight() || m.triangle_count() == one.triangle_count() + 2);
        let clean = without_films(m);
        let same = |a: &TriMesh, b: &TriMesh| a.triangle_count() == b.triangle_count() && (0..a.triangle_count()).all(|t| a.tri(t) == b.tri(t));
        assert!(same(&clean, &one) && analyse(&clean, 45.0).watertight() && same(&without_films(one.clone()), &one));
        // two blocks that touch along an edge have its corners in common
        let two = block(v(4.0, 4.0, 0.0), v(8.0, 8.0, 4.0));
        let mut m = one.clone();
        let n = m.positions.len() as u32;
        m.positions.extend(&two.positions);
        m.indices.extend(two.indices.iter().map(|i| i + n));
        assert_eq!(without_films(m).positions.len(), 14);
    }

    /// A limit on the movement of a face counts for the smooth part as well.
    #[test]
    fn a_face_that_must_not_move_far_is_asked_again() {
        let size = v(50.0, 20.0, 20.0);
        let mut p = arm(size, 2.5, &[v(10_000.0, 0.0, 0.0)]);
        p.solid = vec![block(DVec3::ZERO, v(5.0, 20.0, 20.0)), block(v(45.0, 0.0, 0.0), size)];
        let end = flat(v(50.0, 0.0, 0.0), size);
        let l = Light { still: vec![(end, 0.02)], ..light(Making::default(), 5.0, 60) };
        let (r, s) = made_smooth("still", &p, &l);
        println!("  moves {:?} as cells, {:?} smooth, {:.5} at most by the study on its surface", r.checked[0].still, s.checked[0].still, s.checked[0].movement);
        by_its_surface(&s, 2.0);
        let still = &s.checked[0].still;
        // (the face that has the limit is the one that moves furthest)
        assert!(still.len() == 1 && (still[0] / r.checked[0].still[0] - 1.0).abs() < 0.25 && (s.checked[0].movement / still[0] - 1.0).abs() < 0.25);
        // the same shape, asked for more than it can
        let hard = Light { still: vec![(l.still[0].0.clone(), 0.5 * s.checked[0].still[0])], ..l.clone() };
        // (the movement alone: how strong it is the study on its surface says, see above)
        let far = |l: &Light| keeps(&Light { safety: 0.1, ..l.clone() }, &s.checked);
        assert!(far(&l) && !far(&hard));
    }

    /// Every way to make it is kept to by the smooth part as well, and a region that is to be empty is.
    #[test]
    #[ignore = "a minute optimised"]
    fn the_smooth_part_can_still_be_made() {
        let mut p = arm(v(60.0, 20.0, 30.0), 1.5, &[v(0.0, 0.0, -1500.0)]);
        p.empty = vec![block(v(24.0, -1.0, 11.0), v(36.0, 21.0, 19.0))];
        for (name, making) in [
            ("free", Making::default()),
            ("print", Making { print: Some(Build { axis: 2, down: false, overhang: 45.0 }), ..Default::default() }),
            ("print60", Making { print: Some(Build { axis: 2, down: false, overhang: 30.0 }), ..Default::default() }),
            ("mill", Making { mill: Some(Milling { from: vec![[0, 1, 0], [0, -1, 0]], radius: 3.0 }), ..Default::default() }),
            ("plate", Making { plate: Some(1), mill: Some(Milling { from: vec![[0, 1, 0]], radius: 3.0 }), ..Default::default() }),
        ] {
            let l = light(making, 4.0, 80);
            let (r, s) = made_smooth(name, &p, &l);
            assert!(r.holds, "{name}");
            by_its_surface(&s, 2.0);
            let skin = Surface::new(&p.empty[0]).unwrap();
            assert!(s.mesh.positions.iter().all(|q| skin.nearest(DVec3::from(q.map(f64::from)), 3.0).is_none_or(|n| n.off > -1e-3)), "{name} reaches into the empty region");
        }
    }
}
