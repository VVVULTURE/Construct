//! Joining chosen places by a part that is not there yet: the room it may take, what has to stay
//! clear, and what it carries, as a problem for [`lightest`](crate::lightest).
//!
//! All of it is turned into cells first, so a face, a body and the pad of a point are the same
//! kind of thing from there on.

use super::*;

/// What a place is.
#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    /// Becomes part of the result as it is. Its holes stay open right through the room.
    Body(TriMesh),
    /// Faces of something else: the new part lies against them, with a pad half a member thick.
    /// The triangles look out of what they belong to.
    Faces(Patch),
    Ball { at: DVec3, radius: f64 },
    /// Round `axis` with its middle at `at`; `hole` is the radius of the hole through it, 0 for
    /// none, which stays open like that of a body.
    Disc { at: DVec3, axis: DVec3, radius: f64, thick: f64, hole: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: String,
    pub spot: Spot,
}

/// What pushes on a place.
#[derive(Debug, Clone, PartialEq)]
pub enum Push {
    /// A force (N) at a point, or through the middle of the place, and a moment (N·mm).
    Force { force: DVec3, at: Option<DVec3>, moment: DVec3 },
    /// A pressure (MPa) against the new part where it lies against faces.
    Pressure(f64),
}

/// What is held and pushed at one time. Places are by their number.
#[derive(Debug, Clone, PartialEq)]
pub struct JoinCase {
    pub name: String,
    pub held: Vec<(usize, construct_fea::Hold)>,
    pub pushes: Vec<(usize, Push)>,
    /// The acceleration that gives the part its weight (mm/s²).
    pub gravity: Option<DVec3>,
    /// How much warmer everything is than when it was joined. The new part and the places grow with it, but for those that
    /// are held: they stand still, as what they belong to is taken not to give way.
    pub heat: Option<Heat>,
}

/// Something nothing of the new part may come nearer than this (mm).
#[derive(Debug, Clone, PartialEq)]
pub struct Clear {
    pub name: String,
    pub body: TriMesh,
    pub distance: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Room {
    /// A box round all places, so much larger on every side (mm).
    Round(f64),
    Body(TriMesh),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Join {
    pub places: Vec<Place>,
    pub cases: Vec<JoinCase>,
    pub clear: Vec<Clear>,
    pub room: Room,
    pub material: Material,
    /// Cell size and smallest member (mm).
    pub cell: f64,
    pub member: f64,
    /// Places that are bodies are printed along with the new part, which then has to hold them up. Else they are parts that exist
    /// already.
    pub along: bool,
}

/// A problem made of places, and what to know about it.
#[derive(Debug, Clone)]
pub struct Joined {
    pub problem: Problem,
    pub origin: DVec3,
    pub dims: [usize; 3],
    /// Cells of each place.
    pub places: Vec<Vec<bool>>,
    /// Cells nothing may be in.
    pub clear: Vec<bool>,
    /// Which places are bodies of their own, that stay as they are.
    pub bodies: Vec<bool>,
    /// Not wrong, but worth knowing before a run.
    pub notes: Vec<String>,
}

impl Joined {
    /// What is new of a shape: all but the places that are bodies, whose exact form is better than
    /// their cells.
    pub fn new_part(&self, o: &Outcome) -> TriMesh {
        shape_of(o.origin, o.cell, o.dims, &self.new_cells(o))
    }

    /// The cells of that.
    pub fn new_cells(&self, o: &Outcome) -> Vec<bool> {
        (0..o.solid.len()).map(|e| o.solid[e] && !self.places.iter().zip(&self.bodies).any(|(p, b)| *b && p[e])).collect()
    }
}

/// More cells than this are refused: they take gigabytes and hours.
const MOST: usize = 3_000_000;
/// From so many on a run takes many minutes.
const MANY: usize = 300_000;

/// A grid of cells with ways to fill it.
pub(crate) struct Cells {
    pub origin: DVec3,
    pub cell: f64,
    pub dims: [usize; 3],
}

impl Cells {
    pub fn count(&self) -> usize {
        self.dims.iter().product()
    }

    pub fn at(&self, e: usize) -> [usize; 3] {
        [e % self.dims[0], e / self.dims[0] % self.dims[1], e / self.dims[0] / self.dims[1]]
    }

    pub fn id(&self, at: [usize; 3]) -> usize {
        (at[2] * self.dims[1] + at[1]) * self.dims[0] + at[0]
    }

    pub fn middle(&self, at: [usize; 3]) -> DVec3 {
        self.origin + (DVec3::from_array(at.map(|v| v as f64)) + 0.5) * self.cell
    }

    /// How far a cell reaches from its middle in a direction.
    fn towards(&self, way: DVec3) -> f64 {
        if way.length() > 0.0 { 0.5 * self.cell * (way.x.abs() + way.y.abs() + way.z.abs()) / way.length() } else { self.cell }
    }

    pub fn inside(&self, m: &TriMesh) -> Vec<bool> {
        construct_fea::cells_inside(m, self.origin, self.cell, self.dims)
    }

    fn mesh(&self, cells: &[bool]) -> TriMesh {
        shape_of(self.origin, self.cell, self.dims, cells)
    }

    /// Calls `f` for all cells with a middle nearer than `reach` to the box of a triangle.
    fn round(&self, t: &[DVec3; 3], reach: f64, mut f: impl FnMut(usize, DVec3)) {
        let lo = (t[0].min(t[1]).min(t[2]) - reach - self.origin) / self.cell - 0.5;
        let hi = (t[0].max(t[1]).max(t[2]) + reach - self.origin) / self.cell - 0.5;
        let range = |a: usize| (lo[a].ceil().max(0.0) as usize)..((hi[a].floor() + 1.0).clamp(0.0, self.dims[a] as f64) as usize);
        for k in range(2) {
            for j in range(1) {
                for i in range(0) {
                    f(self.id([i, j, k]), self.middle([i, j, k]));
                }
            }
        }
    }

    /// Cells that reach nearer than `distance` to a body or into it.
    fn near_body(&self, m: &TriMesh, distance: f64) -> Vec<bool> {
        let mut out = self.inside(m);
        for t in triangles(m) {
            self.round(&t, distance + self.cell, |e, c| {
                if !out[e] {
                    out[e] = cube_nearer(c, 0.499 * self.cell, &t, distance.max(1e-6 * self.cell));
                }
            });
        }
        out
    }

    /// The pad on the outer side of faces, `deep` thick.
    fn pad(&self, patch: &Patch, deep: f64) -> Vec<bool> {
        let mut out = vec![false; self.count()];
        for t in patch {
            let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
            self.round(t, deep + self.cell, |e, c| {
                let up = (c - t[0]).dot(n);
                // over the triangle itself, to a hundredth of a cell, and not beside it
                if up > 0.0 && up < deep && (construct_fea::nearest_on_triangle(c, t) - (c - n * up)).length() < 1e-2 * self.cell {
                    out[e] = true;
                }
            });
        }
        out
    }

    /// Those of some cells that lie in a cube of `n` cells which are all of them.
    fn opened(&self, cells: &[bool], n: usize) -> Vec<bool> {
        // sums of all cells before a corner, to count any box by its eight corners
        let sums = |v: &dyn Fn(usize) -> bool| {
            let w = self.dims.map(|d| d + 1);
            let mut s = vec![0i64; w[0] * w[1] * w[2]];
            for e in 0..self.count() {
                let [i, j, k] = self.at(e);
                let id = |i: usize, j: usize, k: usize| (k * w[1] + j) * w[0] + i;
                s[id(i + 1, j + 1, k + 1)] = v(e) as i64 + s[id(i, j + 1, k + 1)] + s[id(i + 1, j, k + 1)] + s[id(i + 1, j + 1, k)] - s[id(i, j, k + 1)] - s[id(i, j + 1, k)] - s[id(i + 1, j, k)] + s[id(i, j, k)];
            }
            s
        };
        let count = |s: &[i64], lo: [usize; 3], hi: [usize; 3]| {
            let w = self.dims.map(|d| d + 1);
            (0..8).map(|q| { let c = [0, 1, 2].map(|a| if q >> a & 1 == 1 { hi[a] } else { lo[a] }); (if (q as u32).count_ones() % 2 == 1 { 1 } else { -1 }) * s[(c[2] * w[1] + c[1]) * w[0] + c[0]] }).sum::<i64>()
        };
        let all = sums(&|e| cells[e]);
        let fits: Vec<bool> = (0..self.count()).map(|e| { let lo = self.at(e); let hi = lo.map(|v| v + n); (0..3).all(|a| hi[a] <= self.dims[a]) && count(&all, lo, hi) == (n * n * n) as i64 }).collect();
        let starts = sums(&|e| fits[e]);
        (0..self.count()).map(|e| { let c = self.at(e); count(&starts, c.map(|v| (v + 1).saturating_sub(n)), c.map(|v| v + 1)) > 0 }).collect()
    }

    /// By axis: the empty cells with some of the body on both sides along the two others. Those are
    /// in a hole along it.
    pub fn between(&self, body: &[bool]) -> [Vec<bool>; 3] {
        let n = self.dims;
        let step = [1, n[0], n[0] * n[1]];
        let sides: Vec<Vec<bool>> = (0..3)
            .map(|a| {
                let mut out = vec![false; body.len()];
                for first in (0..body.len()).filter(|e| e / step[a] % n[a] == 0) {
                    let line: Vec<usize> = (0..n[a]).map(|i| first + i * step[a]).collect();
                    if let (Some(lo), Some(hi)) = (line.iter().position(|e| body[*e]), line.iter().rposition(|e| body[*e])) {
                        line[lo..hi].iter().filter(|e| !body[**e]).for_each(|e| out[*e] = true);
                    }
                }
                out
            })
            .collect();
        [0, 1, 2].map(|a| (0..body.len()).map(|e| sides[(a + 1) % 3][e] && sides[(a + 2) % 3][e]).collect())
    }

    /// Cells that some of the way through a hole of a body lies in, by looking at the body four
    /// times as finely: whatever the cells, nothing new comes into the hole.
    fn way_through(&self, m: &TriMesh) -> Vec<bool> {
        const FINE: usize = 4;
        let mut out = vec![false; self.count()];
        let Some((lo, hi)) = extent(m.positions.iter().map(|p| DVec3::from(p.map(f64::from)))) else { return out };
        // only round the body, in whole cells of this grid
        let first = ((lo - self.origin) / self.cell).floor().max(DVec3::ZERO).to_array().map(|v| v as usize);
        let last = ((hi - self.origin) / self.cell).ceil().to_array().map(|v| v.max(0.0) as usize);
        let last = [0, 1, 2].map(|a| last[a].min(self.dims[a]).max(first[a] + 1).min(self.dims[a]));
        let fine = Cells { origin: self.origin + DVec3::from_array(first.map(|v| v as f64)) * self.cell, cell: self.cell / FINE as f64, dims: [0, 1, 2].map(|a| (last[a] - first[a]) * FINE) };
        if fine.count() == 0 {
            return out;
        }
        let body = fine.inside(m);
        let step = [1, self.dims[0], self.dims[0] * self.dims[1]];
        for (a, between) in fine.between(&body).iter().enumerate() {
            for q in (0..fine.count()).filter(|q| between[*q]) {
                let mut at = fine.at(q).map(|v| v / FINE);
                (0..3).for_each(|b| at[b] += first[b]);
                at[a] = 0;
                let line = self.id(at);
                if !out[line] || !out[line + (self.dims[a] - 1) * step[a]] {
                    (0..self.dims[a]).for_each(|i| out[line + i * step[a]] = true);
                }
            }
        }
        out
    }
}

/// Whether a cube of this half width comes nearer than `than` to a triangle. Going to and fro between
/// the nearest points of two convex bodies ends at their distance.
fn cube_nearer(middle: DVec3, half: f64, t: &[DVec3; 3], than: f64) -> bool {
    let mut p = middle;
    for _ in 0..200 {
        let q = construct_fea::nearest_on_triangle(p, t);
        let next = q.clamp(middle - half, middle + half);
        let far = (q - next).length();
        if far < than {
            return true;
        }
        // along the way between them the cube ends here: no point of the triangle is nearer
        let way = (q - next) / far;
        let nearest = t.iter().map(|c| (*c - next).dot(way)).fold(f64::INFINITY, f64::min);
        if nearest >= than {
            return false;
        }
        p = next;
    }
    // not proven either way: rather too near than too far
    true
}

fn triangles(m: &TriMesh) -> impl Iterator<Item = [DVec3; 3]> + '_ {
    m.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|i| DVec3::from(m.positions[t[i] as usize].map(f64::from))))
}

fn extent(points: impl Iterator<Item = DVec3>) -> Option<(DVec3, DVec3)> {
    points.fold(None, |a, p| Some(a.map_or((p, p), |(lo, hi): (DVec3, DVec3)| (lo.min(p), hi.max(p)))))
}

impl Spot {
    fn points(&self) -> Vec<DVec3> {
        match self {
            Spot::Body(m) => m.positions.iter().map(|p| DVec3::from(p.map(f64::from))).collect(),
            Spot::Faces(p) => p.iter().flatten().copied().collect(),
            Spot::Ball { at, radius } => vec![*at - *radius, *at + *radius],
            Spot::Disc { at, axis, radius, thick, .. } => {
                let n = axis.normalize_or_zero();
                let side = DVec3::from_array(n.to_array().map(|v| radius * (1.0 - v * v).max(0.0).sqrt())) + n.abs() * *thick / 2.0;
                vec![*at - side, *at + side]
            }
        }
    }

    fn check(&self) -> Result<(), String> {
        let ok = |v: f64| v.is_finite() && v > 0.0;
        match self {
            Spot::Body(m) if m.indices.is_empty() => Err("has no body".into()),
            Spot::Faces(p) if p.is_empty() => Err("has no faces".into()),
            Spot::Ball { radius, .. } if !ok(*radius) => Err("needs a pad with a radius above 0".into()),
            Spot::Disc { axis, .. } if !(axis.is_finite() && axis.length() > 1e-9) => Err("needs an axis for its pad".into()),
            Spot::Disc { radius, thick, hole, .. } if !ok(*radius) || !ok(*thick) || !(*hole >= 0.0 && hole < radius) => Err("needs a pad with a radius and a thickness above 0, and a hole smaller than it".into()),
            _ if self.points().iter().any(|p| !p.is_finite()) => Err("is not at a finite place".into()),
            _ => Ok(()),
        }
    }
}

/// The two ends of the box round a place.
pub fn extent_of(s: &Spot) -> Vec<DVec3> {
    extent(s.points().into_iter()).map_or(vec![], |(a, b)| vec![a, b])
}

fn names(all: &[usize], places: &[Place]) -> String {
    all.iter().map(|i| places[*i].name.as_str()).collect::<Vec<_>>().join(", ")
}

/// Turns places into a problem, or says what is missing or cannot work.
pub fn join(j: &Join) -> Result<Joined, String> {
    if j.places.len() < 2 {
        return Err("choose at least two places to join".into());
    }
    if !(j.cell.is_finite() && j.cell > 0.0) {
        return Err("the cell size must be positive".into());
    }
    if !(j.member.is_finite() && j.member >= 1.5 * j.cell * (1.0 - 1e-9)) {
        return Err(format!("the detail is too coarse for the smallest thickness: {} mm needs cells of {:.3} mm or less", j.member, j.member / 1.5));
    }
    for p in &j.places {
        p.spot.check().map_err(|e| format!("{} {e}", p.name))?;
    }
    if j.cases.is_empty() {
        return Err("give at least one load case".into());
    }
    for c in &j.cases {
        if c.held.iter().map(|h| h.0).chain(c.pushes.iter().map(|p| p.0)).any(|i| i >= j.places.len()) {
            return Err(format!("load case {} is about a place that is not there", c.name));
        }
        if c.held.iter().all(|h| h.1 == 0) {
            return Err(format!("load case {}: nothing is held", c.name));
        }
        if let Some(Heat { rise: TemperatureField::Nodes { .. }, .. }) = c.heat {
            return Err(format!("load case {}: a join takes one temperature for all of it", c.name));
        }
        if c.pushes.is_empty() && c.gravity.is_none() && c.heat.is_none() {
            return Err(format!("load case {}: nothing pushes on it", c.name));
        }
    }
    if j.clear.iter().any(|c| !(c.distance.is_finite() && c.distance >= 0.0)) {
        return Err("a distance to stay clear must be 0 or more".into());
    }

    let all = extent(j.places.iter().flat_map(|p| p.spot.points())).ok_or("the places are nowhere")?;
    let (lo, hi) = match &j.room {
        Room::Round(margin) if !(margin.is_finite() && *margin >= 0.0) => return Err("the margin of the room must be 0 or more".into()),
        Room::Round(margin) => (all.0 - *margin, all.1 + *margin),
        // the pads against faces may lie beside it
        Room::Body(m) => {
            let r = extent(m.positions.iter().map(|p| DVec3::from(p.map(f64::from)))).ok_or("the body for the room is empty")?;
            (r.0.min(all.0), r.1.max(all.1))
        }
    };
    let pad = (j.member / 2.0).max(j.cell);
    let (lo, hi) = if j.places.iter().any(|p| matches!(p.spot, Spot::Faces(_))) { (lo - pad, hi + pad) } else { (lo, hi) };
    let size = ((hi - lo) / j.cell - 1e-6).ceil().max(DVec3::ONE);
    let many = size.x * size.y * size.z;
    if !(many <= MOST as f64) {
        return Err(format!("the room has {:.0} million cells of {} mm, more than is sensible: use a coarser detail or a smaller room", many / 1e6, j.cell));
    }
    let g = Cells { origin: lo, cell: j.cell, dims: size.to_array().map(|v| v as usize) };
    let mut notes = Vec::new();
    if g.count() > MANY {
        notes.push(format!("{:.1} million cells: this will take long, a coarser detail is much quicker", g.count() as f64 / 1e6));
    }

    // what has to be clear
    let mut clear = vec![false; g.count()];
    let mut into = Vec::new();
    for c in &j.clear {
        into.push(g.inside(&c.body));
        clear.iter_mut().zip(g.near_body(&c.body, c.distance)).for_each(|(a, b)| *a |= b);
    }
    // the places
    let mut places: Vec<Vec<bool>> = Vec::new();
    for p in &j.places {
        let cells = match &p.spot {
            Spot::Body(m) => g.inside(m),
            Spot::Faces(f) => g.pad(f, pad),
            Spot::Ball { at, radius } => (0..g.count()).map(|e| (g.middle(g.at(e)) - *at).length() < *radius).collect(),
            Spot::Disc { at, axis, radius, thick, hole } => {
                let n = axis.normalize();
                (0..g.count())
                    .map(|e| {
                        let d = g.middle(g.at(e)) - *at;
                        let up = d.dot(n);
                        let out = (d - n * up).length();
                        // its hole is not to be any smaller
                        up.abs() < thick / 2.0 && out < *radius && (*hole <= 0.0 || out - g.towards(d - n * up) >= *hole)
                    })
                    .collect()
            }
        };
        if !cells.contains(&true) {
            return Err(format!("{} is too small for cells of {} mm: use a finer detail or a larger pad", p.name, j.cell));
        }
        let within = |m: &Vec<bool>| cells.iter().zip(m).filter(|c| *c.0 && *c.1).count();
        if let Some((c, _)) = j.clear.iter().zip(&into).find(|c| within(c.1) > 0) {
            return Err(format!("{} lies in {}, which has to stay clear", p.name, c.name));
        }
        places.push(cells);
    }
    for p in &j.places {
        let way = match &p.spot {
            Spot::Body(m) => g.way_through(m),
            Spot::Disc { at, axis, hole, .. } if *hole > 0.0 => {
                let n = axis.normalize();
                (0..g.count()).map(|e| { let d = g.middle(g.at(e)) - *at; let out = d - n * d.dot(n); out.length() - g.towards(out) < *hole }).collect()
            }
            _ => continue,
        };
        clear.iter_mut().zip(way).for_each(|(a, b)| *a |= b);
    }
    let taken: Vec<bool> = (0..g.count()).map(|e| places.iter().any(|p| p[e])).collect();
    clear.iter_mut().zip(&taken).for_each(|(c, t)| *c &= !t);

    let room = match &j.room {
        Room::Round(_) => vec![true; g.count()],
        Room::Body(m) => g.inside(m),
    };
    let mut may: Vec<bool> = (0..g.count()).map(|e| taken[e] || room[e] && !clear[e]).collect();
    // one that touches along an edge only is no way
    let (piece, _) = pieces(&may, g.dims);
    let of = |cells: &[bool]| { let mut v: Vec<u32> = cells.iter().zip(&piece).filter(|c| *c.0).map(|c| *c.1).collect(); v.sort_unstable(); v.dedup(); v };
    let first = of(&places[0]);
    let cut: Vec<usize> = (1..places.len()).filter(|i| !of(&places[*i]).iter().all(|p| first.contains(p))).collect();
    if first.len() > 1 {
        return Err(format!("there is no free way between the parts of {}: make the room larger or move what is in the way", j.places[0].name));
    }
    if !cut.is_empty() {
        return Err(format!("there is no free way from {} to {}: make the room larger or move what is in the way", j.places[0].name, names(&cut, &j.places)));
    }
    may.iter_mut().zip(&piece).for_each(|(m, p)| *m &= *p == first[0]);
    // is it wide enough for a member all the way?
    let wide = g.opened(&may, (j.member / j.cell).round().max(1.0) as usize);
    let (piece, _) = pieces(&(0..g.count()).map(|e| taken[e] || wide[e]).collect::<Vec<_>>(), g.dims);
    let start = (0..g.count()).find(|e| places[0][*e]).map(|e| piece[e]);
    let narrow: Vec<usize> = (1..places.len()).filter(|i| (0..g.count()).any(|e| places[*i][e] && Some(piece[e]) != start)).collect();
    if !narrow.is_empty() {
        notes.push(format!("the way from {} to {} is narrower than {} mm somewhere", j.places[0].name, names(&narrow, &j.places), j.member));
    }

    let meshes: Vec<TriMesh> = places.iter().map(|p| g.mesh(p)).collect();
    let mut cases = Vec::new();
    for c in &j.cases {
        let mut loads = Vec::new();
        for (i, push) in &c.pushes {
            let cells = &places[*i];
            let n = cells.iter().filter(|c| **c).count() as f64;
            let middle = (0..g.count()).filter(|e| cells[*e]).map(|e| g.middle(g.at(e))).sum::<DVec3>() / n;
            let (force, at, moment) = match push {
                Push::Force { force, at, moment } => (*force, at.unwrap_or(middle), *moment),
                Push::Pressure(p) => {
                    let Spot::Faces(faces) = &j.places[*i].spot else {
                        return Err(format!("{}: a pressure needs faces; give a force instead", j.places[*i].name));
                    };
                    // it presses the new part away from the faces it lies against
                    let mut sum = (DVec3::ZERO, DVec3::ZERO);
                    for t in faces {
                        let f = (t[1] - t[0]).cross(t[2] - t[0]) / 2.0 * *p;
                        sum.0 += f;
                        sum.1 += ((t[0] + t[1] + t[2]) / 3.0 - middle).cross(f);
                    }
                    (sum.0, middle, sum.1)
                }
            };
            loads.push(Load::Within { body: meshes[*i].clone(), force, at, moment });
        }
        if let Some(a) = c.gravity {
            loads.push(Load::Gravity { acceleration: a });
        }
        let sliding = c.held.iter().filter(|h| h.1 != 0).map(|(i, h)| SlidingSupport::within(meshes[*i].clone(), *h)).collect();
        cases.push(Case { name: c.name.clone(), weight: 1.0, fixed: vec![], sliding, loads, heat: c.heat.clone() });
    }
    // where one place alone is held, what is pushed can only be carried by joining it to that one;
    // of the groups that makes, one place of each is pulled at with the first held, a little, so
    // that all come to be one piece
    let mut group: Vec<usize> = (0..places.len()).collect();
    for c in &j.cases {
        let mut held = c.held.iter().filter(|h| h.1 != 0).map(|h| h.0);
        if let (Some(h), None) = (held.next(), held.next()) {
            for (i, _) in c.pushes.iter().filter(|p| match &p.1 { Push::Force { force, moment, .. } => *force != DVec3::ZERO || *moment != DVec3::ZERO, Push::Pressure(p) => *p != 0.0 }) {
                let (a, b) = (group[h], group[*i]);
                group.iter_mut().filter(|g| **g == b).for_each(|g| *g = a);
            }
        }
    }
    let loose: Vec<usize> = (1..places.len()).filter(|i| group[*i] != group[0] && (0..*i).all(|q| group[q] != group[*i])).collect();
    let most = j.cases.iter().map(|c| c.pushes.iter().map(|p| match &p.1 { Push::Force { force, .. } => force.length(), Push::Pressure(_) => 0.0 }).sum::<f64>()).fold(0.0, f64::max);
    let pull = if most > 0.0 && most.is_finite() { 0.01 * most } else { 1.0 };
    let together = (!loose.is_empty()).then(|| Case {
        name: "to join all places".into(),
        weight: 1.0,
        fixed: vec![],
        sliding: vec![SlidingSupport::within(meshes[0].clone(), HOLD_ALL)],
        loads: loose
            .iter()
            .map(|&i| {
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                let n = places[i].iter().filter(|c| **c).count() as f64;
                let middle = (0..g.count()).filter(|e| places[i][*e]).map(|e| g.middle(g.at(e))).sum::<DVec3>() / n;
                Load::Within { body: meshes[i].clone(), force: DVec3::new(side, 1.0, -side) * pull, at: middle, moment: DVec3::ZERO }
            })
            .collect(),
        heat: None,
    });
    let problem = Problem { part: g.mesh(&may), material: j.material, cell: j.cell, cases, apart: j.places.iter().zip(&meshes).filter(|p| matches!(p.0.spot, Spot::Body(_)) && !j.along).map(|p| p.1.clone()).collect(), solid: meshes, empty: vec![], together: together.into_iter().collect() };
    // the problem's own grid begins where its room does
    let first = [0, 1, 2].map(|a| (0..g.count()).filter(|e| may[*e]).map(|e| g.at(e)[a]).min().unwrap_or(0));
    let last = [0, 1, 2].map(|a| (0..g.count()).filter(|e| may[*e]).map(|e| g.at(e)[a]).max().unwrap_or(0));
    let small = Cells { origin: g.origin + DVec3::from_array(first.map(|v| v as f64)) * g.cell, cell: g.cell, dims: [0, 1, 2].map(|a| last[a] - first[a] + 1) };
    let part = |cells: &[bool]| -> Vec<bool> { (0..small.count()).map(|e| { let q = small.at(e); cells[g.id([0, 1, 2].map(|a| q[a] + first[a]))] }).collect() };
    Ok(Joined { problem, origin: small.origin, dims: small.dims, places: places.iter().map(|p| part(p)).collect(), clear: part(&clear), bodies: j.places.iter().map(|p| matches!(p.spot, Spot::Body(_))).collect(), notes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::*;

    fn body(name: &str, a: DVec3, b: DVec3) -> Place {
        Place { name: name.into(), spot: Spot::Body(block(a, b)) }
    }

    fn force(x: f64, y: f64, z: f64) -> Push {
        Push::Force { force: v(x, y, z), at: None, moment: DVec3::ZERO }
    }

    fn pull(held: &[usize], pushes: Vec<(usize, Push)>) -> JoinCase {
        JoinCase { name: "pull".into(), held: held.iter().map(|h| (*h, HOLD_ALL)).collect(), pushes, gravity: None, heat: None }
    }

    /// Two plates 40 mm apart, as in samples/tie.
    fn tie(cell: f64) -> Join {
        Join {
            along: false,
            places: vec![body("left", DVec3::ZERO, v(5.0, 20.0, 20.0)), body("right", v(45.0, 0.0, 0.0), v(50.0, 20.0, 20.0))],
            cases: vec![pull(&[0], vec![(1, force(10_000.0, 0.0, 0.0))])],
            clear: vec![],
            room: Room::Round(5.0),
            material: STEEL,
            cell,
            member: 2.0 * cell,
        }
    }

    fn light(j: &Join, steps: usize) -> Light {
        Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member: j.member, thickest: None, steps, threads: 0 }
    }

    /// Runs it and looks at what has to be so in every result: one piece, all places whole,
    /// nothing where it has to be clear.
    fn run(j: &Join, steps: usize) -> (Joined, Lightest) {
        let q = join(j).unwrap();
        let r = lightest(&q.problem, &light(j, steps), &AtomicBool::new(false), &mut |_| true).unwrap();
        let o = &r.outcome;
        println!("{} cells {:?} {} {:.2} g {:?} pieces {} notes {:?}", o.solid.len(), o.why, o.steps, r.mass, r.checked, o.pieces, q.notes);
        assert_eq!((o.dims, o.origin), (q.dims, q.origin));
        assert_eq!(o.pieces, 1);
        assert!(q.places.iter().all(|p| p.iter().zip(&o.solid).all(|(p, s)| !p || *s)), "a place is eaten away");
        assert!(q.clear.iter().zip(&o.solid).all(|(c, s)| !(*c && *s)), "something is where it has to be clear");
        assert_eq!(r.checked.len(), j.cases.len());
        (q, r)
    }

    /// The solid area across x (mm²), without the empty margins.
    fn areas(o: &Outcome) -> Vec<f64> {
        let nx = o.dims[0];
        (0..nx).map(|i| (0..o.solid.len()).filter(|e| e % nx == i && o.solid[*e]).count() as f64 * o.cell * o.cell).filter(|a| *a > 0.0).collect()
    }

    /// 10,000 N at 125 MPa need 80 mm² all the way, by hand.
    #[test]
    fn two_plates_get_a_tie_between_them() {
        let (_, r) = run(&tie(2.5), 40);
        let a = areas(&r.outcome);
        println!("{a:?}");
        assert!(r.holds && a.iter().all(|a| *a >= 80.0), "{a:?} {:?}", r.checked);
        assert_eq!((a.len(), a[0], a[19]), (20, 400.0, 400.0));
    }

    /// With the steps to settle it is one even bar. On cells of 2.5 mm the least is 81.25 mm².
    #[test]
    #[ignore = "half a minute optimised"]
    fn the_tie_between_two_plates_is_an_even_bar() {
        let (_, r) = run(&tie(2.5), 250);
        let a = areas(&r.outcome);
        println!("{a:?}");
        assert!(r.holds && r.outcome.why == Why::Settled && a[3..16].iter().all(|a| (80.0..=100.0).contains(a)), "{a:?} {:?}", r.checked);
    }

    #[test]
    fn how_near_a_cube_is() {
        let mut seed = 7u64;
        let mut some = || { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) as f64 / (1u64 << 31) as f64 * 4.0 - 2.0 };
        for n in 0..300 {
            let t = [0; 3].map(|_| v(some(), some(), some()));
            let mut far = f64::INFINITY;
            for a in 0..=60 {
                for b in 0..=60 - a {
                    let p = t[0] + (t[1] - t[0]) * (a as f64 / 60.0) + (t[2] - t[0]) * (b as f64 / 60.0);
                    far = far.min((p - p.clamp(DVec3::splat(-0.5), DVec3::splat(0.5))).length());
                }
            }
            // a sampled point is at most half a step of 4·√3/60 from the nearest one
            if far > 0.0 {
                assert!(cube_nearer(DVec3::ZERO, 0.5, &t, far + 1e-9), "{n}: {t:?} {far}");
            }
            if far > 0.12 {
                assert!(!cube_nearer(DVec3::ZERO, 0.5, &t, far - 0.12), "{n}: {t:?} {far}");
            }
        }
        // side by side it touches and does not reach in
        assert!(!cube_nearer(DVec3::ZERO, 0.499, &[v(-9.0, -9.0, 0.5), v(9.0, -9.0, 0.5), v(0.0, 9.0, 0.5)], 1e-6));
    }

    #[test]
    fn what_is_missing_or_cannot_work_is_said() {
        let t = tie(2.5);
        let no = |f: &dyn Fn(&mut Join)| { let mut j = t.clone(); f(&mut j); join(&j).unwrap_err() };
        let wall = |a: DVec3, b: DVec3| vec![Clear { name: "wall".into(), body: block(a, b), distance: 0.0 }];
        for (said, e) in [
            ("at least two", no(&|j| j.places.truncate(1))),
            ("nothing is held", no(&|j| j.cases[0].held.clear())),
            ("nothing pushes", no(&|j| j.cases[0].pushes.clear())),
            ("load case", no(&|j| j.cases.clear())),
            ("not there", no(&|j| j.cases[0].held[0].0 = 7)),
            ("too coarse", no(&|j| j.member = 3.0)),
            ("too small for cells", no(&|j| j.places[1].spot = Spot::Ball { at: v(41.3, 9.9, 9.9), radius: 0.1 })),
            ("radius above 0", no(&|j| j.places[1].spot = Spot::Ball { at: v(41.3, 9.9, 9.9), radius: 0.0 })),
            ("hole smaller", no(&|j| j.places[1].spot = Spot::Disc { at: v(45.0, 10.0, 10.0), axis: DVec3::X, radius: 5.0, thick: 5.0, hole: 6.0 })),
            ("right lies in wall", no(&|j| j.clear = wall(v(40.0, -5.0, -5.0), v(60.0, 25.0, 25.0)))),
            ("no free way from left to right", no(&|j| j.clear = wall(v(20.0, -50.0, -50.0), v(25.0, 50.0, 50.0)))),
            ("million cells", no(&|j| (j.cell, j.member) = (0.1, 1.0))),
            ("million cells", no(&|j| j.room = Room::Round(1e9))),
            ("margin", no(&|j| j.room = Room::Round(f64::NAN))),
            ("needs faces", no(&|j| j.cases[0].pushes = vec![(1, Push::Pressure(1.0))])),
        ] {
            assert!(e.contains(said), "{said}: {e}");
        }
        // held so that it can still slide: the solver's own words
        let mut j = t.clone();
        j.cases[0].held = vec![(0, 1)];
        let q = join(&j).unwrap();
        let e = lightest(&q.problem, &light(&j, 5), &AtomicBool::new(false), &mut |_| true).unwrap_err();
        assert!(e.contains("slide along y and z"), "{e}");
        // a gap of one cell is a way, but not one for a member
        j.cases[0].held = vec![(0, HOLD_ALL)];
        j.clear = vec![Clear { name: "a".into(), body: block(v(20.0, -50.0, -50.0), v(25.0, 10.0, 50.0)), distance: 0.0 }, Clear { name: "b".into(), body: block(v(20.0, 12.5, -50.0), v(25.0, 50.0, 50.0)), distance: 0.0 }];
        assert!(join(&j).unwrap().notes.iter().any(|n| n.contains("narrower")), "{:?}", join(&j).unwrap().notes);
        assert!(join(&t).unwrap().notes.is_empty());
    }

    /// A wall between the places with a way over it.
    #[test]
    fn it_goes_round_what_is_in_the_way_and_keeps_its_distance() {
        let mut j = tie(2.5);
        j.room = Room::Round(12.0);
        let wall = block(v(20.0, -20.0, -20.0), v(30.0, 40.0, 20.0));
        j.clear = vec![Clear { name: "wall".into(), body: wall.clone(), distance: 3.0 }];
        j.cases[0].pushes = vec![(1, force(1000.0, 0.0, 0.0))];
        let (q, r) = run(&j, 35);
        // by the corners of every cell, against the box itself
        let o = &r.outcome;
        for e in (0..o.solid.len()).filter(|e| o.solid[*e]) {
            let at = [e % o.dims[0], e / o.dims[0] % o.dims[1], e / o.dims[0] / o.dims[1]];
            let lo = o.origin + DVec3::from_array(at.map(|v| v as f64)) * o.cell;
            let away = (v(20.0, -20.0, -20.0) - (lo + o.cell)).max(lo - v(30.0, 40.0, 20.0)).max(DVec3::ZERO).length();
            assert!(away >= 3.0 - 1e-4, "{at:?} is {away} mm from the wall");
        }
        assert!(q.notes.is_empty() && r.holds, "{:?} {:?}", q.notes, r.checked);
    }

    /// Points only, one of three with nothing on it: it is joined all the same.
    #[test]
    fn points_are_joined_with_and_without_a_load() {
        let ball = |name: &str, at: DVec3| Place { name: name.into(), spot: Spot::Ball { at, radius: 5.0 } };
        let j = Join { places: vec![ball("a", DVec3::ZERO), ball("b", v(30.0, 0.0, 0.0)), ball("c", v(15.0, 0.0, 25.0))], cases: vec![pull(&[0], vec![(1, force(0.0, 0.0, -200.0))])], room: Room::Round(2.0), ..tie(2.5) };
        let (_, r) = run(&j, 60);
        assert!(r.holds, "{:?}", r.checked);
        let two = Join { places: j.places[..2].to_vec(), ..j };
        assert!(run(&two, 40).1.holds);
    }

    /// Places that touch are one already: nothing has to be added for the way between them.
    #[test]
    fn places_that_touch_need_nothing_between() {
        let mut j = tie(2.5);
        j.places[1] = body("right", v(5.0, 0.0, 0.0), v(10.0, 20.0, 20.0));
        let (_, r) = run(&j, 30);
        assert!(r.holds && r.mass < 1.1 * 4000.0 * 7.85e-3, "{}", r.mass);
    }

    /// The way through a ring's hole stays open to both ends of the room.
    #[test]
    fn holes_of_a_place_stay_open() {
        let mut j = tie(1.0);
        j.member = 3.0;
        j.places[1].spot = Spot::Disc { at: v(30.0, 10.0, 10.0), axis: DVec3::Z, radius: 8.0, thick: 6.0, hole: 4.0 };
        let q = join(&j).unwrap();
        let open = |x: f64, y: f64, z: f64| { let c = ((v(x, y, z) - q.origin) / 1.0).floor(); q.clear[((c.z as usize) * q.dims[1] + c.y as usize) * q.dims[0] + c.x as usize] };
        assert!([0.5, 6.5, 10.5, 14.5, 19.5].iter().all(|z| open(30.5, 10.5, *z)) && !open(30.5, 1.5, 10.5) && !open(20.5, 10.5, 10.5));
    }

    /// Against a face it gets a pad on the outer side, and a pressure pushes it off.
    #[test]
    fn a_face_gets_a_pad_and_its_pressure() {
        let mut j = tie(1.0);
        j.member = 4.0;
        // the face at x = 0 of something that lies behind it, looking along +x
        let face = vec![[v(0.0, 0.0, 0.0), v(0.0, 20.0, 0.0), v(0.0, 20.0, 20.0)], [v(0.0, 0.0, 0.0), v(0.0, 20.0, 20.0), v(0.0, 0.0, 20.0)]];
        j.places[0].spot = Spot::Faces(face);
        j.cases = vec![pull(&[1], vec![(0, Push::Pressure(2.0))])];
        let q = join(&j).unwrap();
        // 2 mm deep, 20 × 20
        assert_eq!(q.places[0].iter().filter(|c| **c).count(), 800);
        let Load::Within { force, moment, .. } = &q.problem.cases[0].loads[0] else { panic!() };
        assert!((*force - v(800.0, 0.0, 0.0)).length() < 1e-9 && moment.length() < 1e-6, "{force} {moment}");
    }

    /// Only what no load joins already is pulled at.
    #[test]
    fn only_loose_places_are_pulled_at() {
        let mut j = tie(2.5);
        let pulls = |j: &Join| join(j).unwrap().problem.together.first().map_or(0, |c| c.loads.len());
        assert_eq!(pulls(&j), 0);
        // both held, so the load may go to one of them only
        j.places.push(body("third", v(20.0, 0.0, 30.0), v(30.0, 20.0, 35.0)));
        j.cases = vec![pull(&[0, 1], vec![(2, force(0.0, 0.0, -100.0))])];
        assert_eq!(pulls(&j), 2);
        // one after the other held alone
        j.cases = vec![pull(&[0], vec![(2, force(0.0, 0.0, -100.0))]), pull(&[1], vec![(2, force(0.0, 0.0, -100.0))])];
        assert_eq!(pulls(&j), 0);
        j.cases[1].pushes[0].1 = force(0.0, 0.0, 0.0);
        assert_eq!(pulls(&j), 1);
    }

    /// The hole of a pad with a coarse grid that does not fit it: nothing new comes nearer to the
    /// axis than the hole is wide, and the new part does not have the pad in it.
    #[test]
    fn a_bolt_still_goes_through_its_hole() {
        // a square pad with a square hole of 6 × 6 through it, by eight blocks' outline
        let (mut positions, mut indices) = (vec![], vec![]);
        for (a, b) in [(v(0.0, 0.0, 0.0), v(16.0, 5.0, 8.0)), (v(0.0, 11.0, 0.0), v(16.0, 16.0, 8.0)), (v(0.0, 5.0, 0.0), v(5.0, 11.0, 8.0)), (v(11.0, 5.0, 0.0), v(16.0, 11.0, 8.0))] {
            let m = block(a, b);
            indices.extend(m.indices.iter().map(|i| i + positions.len() as u32));
            positions.extend(m.positions);
        }
        let pad = Place { name: "pad".into(), spot: Spot::Body(TriMesh { positions, indices }) };
        let j = Join { places: vec![pad, body("block", v(0.0, 0.0, 30.0), v(16.0, 16.0, 35.0))], cases: vec![pull(&[0], vec![(1, force(300.0, 0.0, -1000.0))])], room: Room::Round(3.3), cell: 2.3, member: 4.6, ..tie(2.5) };
        let q = join(&j).unwrap();
        let r = lightest(&q.problem, &light(&j, 40), &AtomicBool::new(false), &mut |_| true).unwrap();
        let new = q.new_part(&r.outcome);
        assert!(r.outcome.pieces == 1 && !new.indices.is_empty());
        let off = |p: &[f32; 3]| (p[0] - 8.0).abs().max((p[1] - 8.0).abs());
        assert!(new.positions.iter().all(|p| off(p) >= 3.0), "{:?}", new.positions.iter().map(off).fold(9.0, f32::min));
        assert!(q.new_part(&r.outcome).indices.len() < r.outcome.shape().indices.len());
    }

    /// Stopped long before anything is joined it does not say that it holds, whatever the stresses.
    #[test]
    fn a_shape_in_pieces_does_not_hold() {
        let ball = |name: &str, at: DVec3| Place { name: name.into(), spot: Spot::Ball { at, radius: 5.0 } };
        let j = Join { places: vec![ball("a", DVec3::ZERO), ball("b", v(30.0, 0.0, 0.0)), ball("c", v(15.0, 0.0, 25.0))], cases: vec![pull(&[0], vec![(1, force(0.0, 0.0, -200.0))])], room: Room::Round(2.0), ..tie(2.5) };
        let q = join(&j).unwrap();
        let mut some = 0;
        for steps in [1, 5, 10, 20] {
            let r = lightest(&q.problem, &light(&j, steps), &AtomicBool::new(false), &mut |_| true).unwrap();
            println!("{steps}: pieces {} apart {} holds {} {:?}", r.outcome.pieces, r.apart, r.holds, r.checked[0].stress);
            assert_eq!(r.apart, r.outcome.pieces > 1);
            assert!(!(r.apart && r.holds));
            some += r.apart as usize;
        }
        // with so few steps some are, or this shows nothing
        assert!(some > 0);
    }

    /// What is calculated is the new part and all of both blocks, by weight and cell by cell, however they are made and though the
    /// second block does not end on the grid of the cells: of 864 cells 117 were left for a print.
    #[test]
    fn the_places_are_whole_in_what_is_calculated() {
        let (a, b) = (block(DVec3::ZERO, v(12.0, 24.0, 12.0)), block(v(56.7, 0.3, 20.7), v(68.7, 24.3, 32.7)));
        let blocks = 2.0 * 12.0 * 24.0 * 12.0;
        let j = Join {
            places: vec![Place { name: "a".into(), spot: Spot::Body(a) }, Place { name: "b".into(), spot: Spot::Body(b) }],
            clear: vec![],
            cases: vec![JoinCase { name: "press".into(), held: vec![(0, HOLD_ALL)], pushes: vec![(1, force(0.0, 0.0, -400.0))], gravity: None, heat: None }],
            room: Room::Round(14.0),
            material: STEEL,
            cell: 2.0,
            member: 4.0,
            along: false,
        };
        let q = join(&j).unwrap();
        for making in [
            Making { print: Some(Build { axis: 2, down: false, overhang: 45.0 }), ..Default::default() },
            Making { print: Some(Build { axis: 0, down: true, overhang: 30.0 }), ..Default::default() },
            Making { mill: Some(Milling::sides(&[(1, true), (1, false)], 2.0)), ..Default::default() },
            Making::default(),
        ] {
            let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: making.clone(), member: 4.0, thickest: None, steps: 12, threads: 0 };
            let r = lightest(&q.problem, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
            let o = &r.outcome;
            assert!(q.places.iter().all(|p| p.iter().filter(|c| **c).count() == 432 && p.iter().zip(&o.solid).all(|(p, s)| !p || *s)), "{making:?}");
            let new = construct_mesh::analyse(&q.new_part(o), 45.0).volume;
            assert!((r.mass / (7.85e-3 * (blocks + new)) - 1.0).abs() < 1e-6, "{making:?}: {} g for {blocks} and {new} mm³", r.mass);
            // the new part holds itself while it is printed, without the blocks
            if let Some(b) = making.print {
                assert!(unheld(&o.made(), o.dims, b.axis, if b.down { -1 } else { 1 }, b.overhang).is_empty());
            }
        }
    }

    /// Two blocks side by side in the air, printed as one with the new part: by themselves 288 mm² of each hang, as wide as they are
    /// long. Told to print them too, the search holds both up.
    #[test]
    fn places_that_are_printed_too_are_held_up() {
        let blocks = [block(v(0.0, 0.0, 0.0), v(12.0, 24.0, 12.0)), block(v(56.0, 0.0, 20.0), v(68.0, 24.0, 32.0))];
        let of = |along| Join {
            along,
            places: blocks.iter().zip(["a", "b"]).map(|(m, n)| Place { name: n.into(), spot: Spot::Body(m.clone()) }).collect(),
            clear: vec![],
            cases: vec![JoinCase { name: "press".into(), held: vec![(0, HOLD_ALL)], pushes: vec![(1, force(0.0, 0.0, -400.0))], gravity: None, heat: None }],
            room: Room::Round(14.0),
            material: STEEL,
            cell: 2.0,
            member: 4.0,
        };
        let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making { print: Some(Build { axis: 2, down: false, overhang: 45.0 }), ..Default::default() }, member: 4.0, thickest: None, steps: 60, threads: 0 };
        let (j, q) = (of(false), join(&of(false)).unwrap());
        // nothing but the blocks: both undersides, 12 x 24 mm
        let only = Outcome::of_cells(q.origin, 2.0, q.dims, (0..q.clear.len()).map(|e| q.places.iter().any(|p| p[e])).collect(), vec![]);
        assert_eq!(places_hang(&j, &q, &l, &only), [("a".to_string(), 288.0), ("b".to_string(), 288.0)]);
        let find = |j: &Join, q: &Joined| lightest(&q.problem, &l, &AtomicBool::new(false), &mut |_| true).map(|r| { let m = with_places(j, q, &l, &r.outcome, true); (places_hang(j, q, &l, &r.outcome), m, r) }).unwrap();
        let (hang, said, _) = find(&j, &q);
        assert!(hang.iter().map(|h| h.1).sum::<f64>() > 288.0 && said.as_ref().is_some_and(|m| m.supports && m.said.contains("of a, ") && m.said.contains("of b hang")), "{hang:?} {said:?}");
        let part = with_places(&j, &q, &l, &only, false).unwrap();
        assert!(part.keeps && !part.supports && part.said.contains("by itself"));
        let (j, q) = (of(true), join(&of(true)).unwrap());
        let (hang, said, r) = find(&j, &q);
        println!("{:.1} g, safety {:.2}, {hang:?}", r.mass, r.safety());
        assert!(hang.is_empty() && said.is_none() && hanging(&r.outcome, &l) == 0.0 && r.holds);
        assert!(unheld(&r.outcome.solid, r.outcome.dims, 2, 1, 45.0).is_empty());
    }
}
