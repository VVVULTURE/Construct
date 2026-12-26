//! Lattice: a closed part made light by filling it with the walls of a surface that repeats
//! itself, under a solid skin.
//!
//! One field says how far every place is from the material, and one surface is taken from it, so
//! no solids are joined or cut. The space between the samples is divided into tetrahedra; a
//! surface through those always closes and never touches itself.

use super::*;

/// The surface whose walls fill the part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Gyroid,
    SchwarzP,
    Diamond,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Gyroid, Kind::SchwarzP, Kind::Diamond];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Gyroid => "Gyroid",
            Kind::SchwarzP => "Schwarz P",
            Kind::Diamond => "Diamond",
        }
    }

    /// The function that is zero on the surface, with its slope. It repeats every 2π.
    fn value(self, p: DVec3) -> (f64, DVec3) {
        let (s, c) = (DVec3::new(p.x.sin(), p.y.sin(), p.z.sin()), DVec3::new(p.x.cos(), p.y.cos(), p.z.cos()));
        match self {
            Kind::Gyroid => (s.x * c.y + s.y * c.z + s.z * c.x, DVec3::new(c.x * c.y - s.z * s.x, c.y * c.z - s.x * s.y, c.z * c.x - s.y * s.z)),
            Kind::SchwarzP => (c.x + c.y + c.z, -s),
            Kind::Diamond => (
                s.x * s.y * s.z + s.x * c.y * c.z + c.x * s.y * c.z + c.x * c.y * s.z,
                DVec3::new(
                    c.x * s.y * s.z + c.x * c.y * c.z - s.x * s.y * c.z - s.x * c.y * s.z,
                    s.x * c.y * s.z - s.x * s.y * c.z + c.x * c.y * c.z - c.x * s.y * s.z,
                    s.x * s.y * c.z - s.x * c.y * s.z - c.x * s.y * s.z + c.x * c.y * c.z,
                ),
            ),
        }
    }

    /// How far `p` is from the surface that repeats every `cell` mm, as far as `far`.
    fn distance(self, p: DVec3, cell: f64, far: f64) -> f64 {
        let k = std::f64::consts::TAU / cell;
        let mut q = p;
        for _ in 0..4 {
            let (v, g) = self.value(q * k);
            let g = g * k;
            // where the function has its peaks the surface is a long way off
            let step = g * (v / g.length_squared().max(1e-12));
            if step.length() > cell / 4.0 {
                return far;
            }
            q -= step;
        }
        p.distance(q).min(far)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub kind: Kind,
    /// After how many mm the pattern repeats.
    pub cell: f64,
    /// Thickness of its walls (mm).
    pub wall: f64,
    /// Thickness of the solid skin under the part's surface (mm); 0 leaves the pattern open.
    pub skin: f64,
    /// Distance between samples (mm): the finest detail there is. 0 takes half of the thinnest
    /// wall or skin.
    pub step: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { kind: Kind::Gyroid, cell: 10.0, wall: 1.2, skin: 1.2, step: 0.0 }
    }
}

/// The most samples a fill may take.
pub const MOST_SAMPLES: usize = 16_000_000;

#[derive(Debug, Clone)]
pub struct Filled {
    pub mesh: TriMesh,
    /// Loose crumbs of walls left out, cut off from the rest by the part's surface.
    pub crumbs: usize,
    /// Closed hollows inside that nothing can run out of.
    pub hollows: usize,
    pub step: f64,
}

/// Where the samples of a fill are: their distance, the first and how many there are each way.
struct Plan {
    step: f64,
    o: DVec3,
    n: [usize; 3],
}

/// What a fill of a mesh takes, or why there can be none.
fn plan(a: &Analysis, s: &Settings) -> Result<Plan, String> {
    if !(s.cell > 0.0 && s.cell.is_finite()) || !(s.wall > 0.0 && s.wall.is_finite()) {
        return Err("the lattice needs a cell size and a wall thickness above 0".into());
    }
    if !(s.skin >= 0.0 && s.skin.is_finite()) || !(s.step >= 0.0 && s.step.is_finite()) {
        return Err("the skin and the detail cannot be negative".into());
    }
    let thin = if s.skin > 0.0 { s.wall.min(s.skin) } else { s.wall };
    let step = if s.step > 0.0 { s.step } else { thin / 2.0 };
    if step > thin / 1.5 {
        return Err(format!("walls {thin} mm thick would break up at a detail of {step} mm: take {:.3} mm or finer", thin / 1.5));
    }
    if s.wall >= s.cell / 4.0 {
        return Err(format!("walls of {} mm leave no room in cells of {} mm: take cells over {} mm", s.wall, s.cell, s.wall * 4.0));
    }
    if a.triangles == 0 || !a.watertight() {
        return Err(format!("the part is not closed ({} open edges), so it has no inside to fill", a.boundary_edges + a.non_manifold_edges));
    }
    let size = a.bbox_max - a.bbox_min;
    // two samples to spare on every side, so that the outermost are all outside; off round
    // numbers, so that flat sides do not lie on samples
    let o = a.bbox_min - DVec3::splat(step * 2.37);
    let n = [size.x, size.y, size.z].map(|l| (l / step + 4.74).ceil() as usize + 1);
    let samples = n[0] as f64 * n[1] as f64 * n[2] as f64;
    if samples > MOST_SAMPLES as f64 {
        let up = |v: f64| (v * 100.0 - 1e-6).ceil() / 100.0;
        let fits = up(step * (samples / MOST_SAMPLES as f64).cbrt() * 1.02);
        return Err(format!("this takes {:.0} million samples, {} million are the most: take a detail of {fits:.2} mm and walls of {:.2} mm or more", samples / 1e6, MOST_SAMPLES / 1_000_000, up(fits * 1.5)));
    }
    Ok(Plan { step, o, n })
}

/// About how many triangles a [`fill`] would come to, in a small part of the time it takes. From
/// how much wall the pattern has in the part and how fine it is sampled. Against 432 fills of
/// blocks, rods and a ball it was mostly within a third; where a skin leaves little room for the pattern
/// it was from a third of the real number to three times that.
pub fn expected(mesh: &TriMesh, s: &Settings) -> Result<usize, String> {
    let a = analyse(mesh, 45.0);
    let step = plan(&a, s)?.step;
    // how the surface bends: over every edge in all, and where it is curved
    let w = mesh.welded(mesh.slack());
    let normal = |t: usize| {
        let [a, b, c] = w.tri(t);
        (b - a).cross(c - a)
    };
    let mut by_edge: HashMap<(u32, u32), usize> = HashMap::new();
    let (mut bend, mut round, mut curved) = (0.0, 0.0, vec![false; w.triangle_count()]);
    for t in 0..w.triangle_count() {
        for k in 0..3 {
            let (u, v) = (w.indices[3 * t + k], w.indices[3 * t + (k + 1) % 3]);
            let Some(q) = by_edge.insert((u.min(v), u.max(v)), t) else { continue };
            let (m, n) = (normal(t).normalize_or_zero(), normal(q).normalize_or_zero());
            if m == DVec3::ZERO || n == DVec3::ZERO {
                continue;
            }
            let angle = m.dot(n).clamp(-1.0, 1.0).acos();
            let of = |k: u32| DVec3::from(w.positions[k as usize].map(f64::from));
            let (long, other) = (of(u).distance(of(v)), w.indices[3 * q..3 * q + 3].iter().find(|c| **c != u && **c != v));
            let out = other.is_none_or(|c| m.dot(of(*c) - of(u)) <= 0.0);
            bend += if out { long * angle } else { -long * angle };
            if angle > 0.01 && angle < 0.6 {
                round += long * angle;
                (curved[t], curved[q]) = (true, true);
            }
        }
    }
    let wall_area = match s.kind {
        Kind::Gyroid => 3.09,
        Kind::SchwarzP => 2.35,
        Kind::Diamond => 3.84,
    };
    // on each square of the detail, by how much of a bend's repeat that is; from measured fills
    let dense = |repeat: f64| 7.0 * (5.3 * (step / repeat).sqrt() * (step / s.wall).powf(0.35)).tanh() / (step * step);
    let within = (a.volume - a.area * s.skin + bend * s.skin * s.skin * (2.0 / std::f64::consts::PI)).clamp(0.0, a.volume);
    let walls = 2.0 * wall_area * within / s.cell;
    let area: f64 = curved.iter().enumerate().filter(|(_, c)| **c).map(|(t, _)| normal(t).length() / 2.0).sum();
    // a skin has two sides; without one the outside is only what the walls show of it
    let sides = if s.skin > 0.0 { 2.0 } else { (wall_area * s.wall / s.cell).min(1.0) };
    let outside = if round > 0.0 { sides * area * dense(5.0 * area / round) } else { 0.0 };
    Ok((walls * dense(s.cell) + outside) as usize)
}

/// Fills a closed mesh with a lattice. Flat sides stay where they are; sharp edges come out
/// blunted by less than half the distance between samples.
pub fn fill(mesh: &TriMesh, s: &Settings) -> Result<Filled, String> {
    fill_until(mesh, s, &|| false)
}

/// Whether to give up, asked now and then, from several threads.
pub type Quit<'a> = &'a (dyn Fn() -> bool + Sync);

/// [`fill`], given up soon after `quit` says so.
pub fn fill_until(mesh: &TriMesh, s: &Settings, quit: Quit) -> Result<Filled, String> {
    let go_on = || if quit() { Err("stopped".to_string()) } else { Ok(()) };
    let Plan { step, o, n } = plan(&analyse(mesh, 45.0), s)?;
    let far = 2.0 * step;
    let deep = depth_until(mesh, o, step, n, s.skin + far, quit);
    go_on()?;
    let field: Vec<f32> = layers(n, quit, |i, j, k| {
        let d = deep[(k * n[1] + j) * n[0] + i] as f64;
        if d < -far {
            return far as f32;
        }
        let walls = s.kind.distance(o + DVec3::new(i as f64, j as f64, k as f64) * step, s.cell, far + s.wall) - s.wall / 2.0;
        let solid = if s.skin > 0.0 { walls.min(d - s.skin) } else { walls };
        solid.max(-d).clamp(-far, far) as f32
    });
    go_on()?;
    let whole = surface(&field, o, step, n, quit);
    go_on()?;
    let thinner = thin_out(whole, step, quit);
    go_on()?;
    let (mesh, crumbs, hollows) = tidy(thinner);
    if mesh.indices.is_empty() {
        return Err("nothing is left of the part: take smaller cells or a skin".into());
    }
    Ok(Filled { mesh, crumbs, hollows, step })
}

/// The closed surface where a field is zero, the material being where it is below: as fine as its
/// samples, with fewer corners where it is flat, and without loose crumbs. The outermost samples have
/// to be outside. Beside the mesh the crumbs left out and the closed hollows.
pub fn from_field(field: &[f32], o: DVec3, step: f64, n: [usize; 3]) -> (TriMesh, usize, usize) {
    tidy(thin_out(surface(field, o, step, n, &|| false), step, &|| false))
}

/// A value for every sample, worked out on all of the computer's processors.
fn layers(n: [usize; 3], quit: Quit, f: impl Fn(usize, usize, usize) -> f32 + Sync) -> Vec<f32> {
    let mut out = vec![0f32; n[0] * n[1] * n[2]];
    let threads = std::thread::available_parallelism().map_or(4, |t| t.get());
    let each = n[2].div_ceil(threads).max(1);
    let f = &f;
    std::thread::scope(|sc| {
        for (b, part) in out.chunks_mut(each * n[0] * n[1]).enumerate() {
            sc.spawn(move || {
                for (at, v) in part.iter_mut().enumerate() {
                    if at % 4096 == 0 && quit() {
                        return;
                    }
                    *v = f(at % n[0], at / n[0] % n[1], b * each + at / n[0] / n[1]);
                }
            });
        }
    });
    out
}

/// How deep inside the part every sample is, negative outside; right up to `far` either way.
pub fn depth(mesh: &TriMesh, o: DVec3, step: f64, n: [usize; 3], far: f64) -> Vec<f32> {
    depth_until(mesh, o, step, n, far, &|| false)
}

fn depth_until(mesh: &TriMesh, o: DVec3, step: f64, n: [usize; 3], far: f64, quit: Quit) -> Vec<f32> {
    let tris: Vec<[DVec3; 3]> = (0..mesh.triangle_count()).map(|t| mesh.tri(t)).collect();
    let cells = |lo: f64, hi: f64, a: usize| {
        let at = |v: f64| ((v - o[a]) / step).clamp(0.0, (n[a] - 1) as f64);
        (at(lo).floor() as usize, at(hi).ceil() as usize)
    };
    // every triangle tells the samples near it how far they are; the layers are shared out
    let mut d = vec![far as f32; n[0] * n[1] * n[2]];
    let each = n[2].div_ceil(std::thread::available_parallelism().map_or(4, |t| t.get())).max(1);
    std::thread::scope(|sc| {
        for (b, part) in d.chunks_mut(each * n[0] * n[1]).enumerate() {
            let (tris, cells) = (&tris, &cells);
            sc.spawn(move || {
                let (k0, k1) = (b * each, (b + 1) * each);
                for t in tris {
                    let lo = t[0].min(t[1]).min(t[2]) - DVec3::splat(far);
                    let hi = t[0].max(t[1]).max(t[2]) + DVec3::splat(far);
                    let (z0, z1) = cells(lo.z, hi.z, 2);
                    if z1 < k0 || z0 >= k1 {
                        continue;
                    }
                    let ((x0, x1), (y0, y1)) = (cells(lo.x, hi.x, 0), cells(lo.y, hi.y, 1));
                    let normal = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
                    for k in z0.max(k0)..=z1.min(k1 - 1).min(n[2] - 1) {
                        if quit() {
                            return;
                        }
                        for j in y0..=y1 {
                            for i in x0..=x1 {
                                let p = o + DVec3::new(i as f64, j as f64, k as f64) * step;
                                let v = &mut part[((k - k0) * n[1] + j) * n[0] + i];
                                if (p - t[0]).dot(normal).abs() < *v as f64 {
                                    *v = v.min(to_triangle(p, t) as f32);
                                }
                            }
                        }
                    }
                }
            });
        }
    });
    // inside or out: along each line of samples in x, by the surfaces crossed so far. The line is
    // a hair off the samples, so that it does not run along an edge of the part.
    let mut crossed: Vec<Vec<f64>> = vec![Vec::new(); n[1] * n[2]];
    let off = [step * 1.3e-5, step * 2.9e-5];
    for t in &tris {
        let lo = t[0].min(t[1]).min(t[2]);
        let hi = t[0].max(t[1]).max(t[2]);
        let ((y0, y1), (z0, z1)) = (cells(lo.y, hi.y, 1), cells(lo.z, hi.z, 2));
        let (u, v) = (t[1] - t[0], t[2] - t[0]);
        let area = u.y * v.z - u.z * v.y;
        if area == 0.0 {
            continue;
        }
        for k in z0..=z1 {
            for j in y0..=y1 {
                let (y, z) = (o.y + j as f64 * step + off[0] - t[0].y, o.z + k as f64 * step + off[1] - t[0].z);
                let (a, b) = ((y * v.z - z * v.y) / area, (u.y * z - u.z * y) / area);
                if a >= 0.0 && b >= 0.0 && a + b <= 1.0 {
                    crossed[k * n[1] + j].push(t[0].x + a * u.x + b * v.x);
                }
            }
        }
    }
    for (line, xs) in crossed.iter_mut().enumerate() {
        xs.sort_by(|a, b| a.total_cmp(b));
        let mut past = 0;
        for i in 0..n[0] {
            while xs.get(past).is_some_and(|x| *x <= o.x + i as f64 * step) {
                past += 1;
            }
            if past % 2 == 0 {
                d[line * n[0] + i] *= -1.0;
            }
        }
    }
    d
}

/// Distance from a place to a triangle.
fn to_triangle(p: DVec3, t: &[DVec3; 3]) -> f64 {
    let (u, v, w) = (t[1] - t[0], t[2] - t[0], p - t[0]);
    let (uu, uv, vv, wu, wv) = (u.dot(u), u.dot(v), v.dot(v), w.dot(u), w.dot(v));
    let den = uu * vv - uv * uv;
    let (a, b) = (vv * wu - uv * wv, uu * wv - uv * wu);
    if den > 0.0 && a >= 0.0 && b >= 0.0 && a + b <= den {
        return (w.dot(u.cross(v)) / den.sqrt()).abs();
    }
    (0..3)
        .map(|i| {
            let (a, e) = (t[i], t[(i + 1) % 3] - t[i]);
            (p - a - e * ((p - a).dot(e) / e.length_squared().max(1e-30)).clamp(0.0, 1.0)).length()
        })
        .fold(f64::INFINITY, f64::min)
}

/// The surface where the field is zero, the material being where it is below. Each cube of
/// samples is cut into the six tetrahedra round its long diagonal, the same way in every cube,
/// so neighbours share whole faces.
fn surface(field: &[f32], o: DVec3, step: f64, n: [usize; 3], quit: Quit) -> TriMesh {
    const CUBE: [[usize; 3]; 8] = [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0], [0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]];
    const TETS: [[usize; 4]; 6] = [[0, 1, 2, 6], [0, 2, 3, 6], [0, 3, 7, 6], [0, 7, 4, 6], [0, 4, 5, 6], [0, 5, 1, 6]];
    // never on a sample or right beside one, where triangles would shrink to nothing
    let least = (step * 0.02) as f32;
    let value = |c: usize| if field[c].abs() < least { if field[c] < 0.0 { -least } else { least } } else { field[c] };
    let mut out = TriMesh::default();
    // the corners made so far, by the two samples they lie between; only those of two layers
    let mut made: [HashMap<(usize, usize), u32>; 2] = Default::default();
    for k in 0..n[2] - 1 {
        if quit() {
            break;
        }
        made.swap(0, 1);
        made[1].clear();
        for j in 0..n[1] - 1 {
            for i in 0..n[0] - 1 {
                let at = CUBE.map(|c| ((k + c[2]) * n[1] + j + c[1]) * n[0] + i + c[0]);
                let v = at.map(value);
                let inside = v.iter().filter(|v| **v < 0.0).count();
                if inside == 0 || inside == 8 {
                    continue;
                }
                let mut corner = |a: usize, b: usize| -> u32 {
                    let (a, b) = if at[a] < at[b] { (a, b) } else { (b, a) };
                    let key = (at[a], at[b]);
                    // in the layer between, unless both samples are on the upper one; those on
                    // the lower one were made with the layer below
                    let low = CUBE[a][2] + CUBE[b][2] == 0;
                    if low && let Some(v) = made[0].get(&key) {
                        return *v;
                    }
                    *made[1].entry(key).or_insert_with(|| {
                        let t = (v[a] / (v[a] - v[b])) as f64;
                        let place = |c: usize| DVec3::new((i + CUBE[c][0]) as f64, (j + CUBE[c][1]) as f64, (k + CUBE[c][2]) as f64);
                        let p = o + place(a).lerp(place(b), t) * step;
                        out.positions.push(p.as_vec3().to_array());
                        out.positions.len() as u32 - 1
                    })
                };
                for t in TETS {
                    let (ins, outs): (Vec<usize>, Vec<usize>) = (0..4).partition(|c| v[t[*c]] < 0.0);
                    // seen from outside the corners run counter-clockwise for an even order of
                    // the four samples, in before out
                    let even = {
                        let order: Vec<usize> = ins.iter().chain(&outs).copied().collect();
                        (0..4).flat_map(|a| (a + 1..4).map(move |b| (a, b))).filter(|(a, b)| order[*a] > order[*b]).count() % 2 == 0
                    };
                    let mut add = |a: u32, b: u32, c: u32| out.indices.extend(if even { [a, b, c] } else { [a, c, b] });
                    match (&ins[..], &outs[..]) {
                        (&[a], &[b, c, d]) => {
                            let [x, y, z] = [b, c, d].map(|e| corner(t[a], t[e]));
                            add(x, y, z);
                        }
                        (&[a, b, c], &[d]) => {
                            let [x, y, z] = [a, b, c].map(|e| corner(t[e], t[d]));
                            add(x, y, z);
                        }
                        (&[a, b], &[c, d]) => {
                            let [ac, ad, bc, bd] = [(a, c), (a, d), (b, c), (b, d)].map(|(e, f)| corner(t[e], t[f]));
                            add(ac, ad, bd);
                            add(ac, bd, bc);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    out
}

/// Into how many slabs a mesh is cut at most, to thin them all at once.
const SLABS: f64 = 20.0;

/// Merges corners where the surface hardly changes by it: no place moves more than a twentieth of
/// the step, and what was closed stays closed. The mesh is shared out in slabs, one a thread;
/// corners between slabs wait for the second turn, when the slabs lie elsewhere.
fn thin_out(m: TriMesh, step: f64, quit: Quit) -> TriMesh {
    let mut at: Vec<DVec3> = m.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
    let mut tris: Vec<[u32; 3]> = m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    // how far the surface by each corner has moved so far, at the most
    let mut moved = vec![0.0f64; at.len()];
    let (lo, hi) = at.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.z), b.max(p.z)));
    // (never as many as there are processors: where a slab ends decides which corners go, and each computer would get another mesh)
    let thick = ((hi - lo) / SLABS).max(8.0 * step);
    for turn in 0..2 {
        let mut slabs: Vec<Vec<[u32; 3]>> = vec![];
        // the slab each corner is in; MAX - 1 for one that is in several
        let mut slab_of = vec![u32::MAX; at.len()];
        for t in &tris {
            let z = t.iter().map(|c| at[*c as usize].z).sum::<f64>() / 3.0;
            let s = ((z - lo) / thick + turn as f64 / 2.0).max(0.0) as usize;
            if slabs.len() <= s {
                slabs.resize(s + 1, vec![]);
            }
            slabs[s].push(*t);
            for c in t {
                let o = &mut slab_of[*c as usize];
                *o = if *o == u32::MAX || *o == s as u32 { s as u32 } else { u32::MAX - 1 };
            }
        }
        let (at_now, moved_now, slab_of) = (&at, &moved, &slab_of);
        let done: Vec<(Vec<u32>, Piece)> = std::thread::scope(|sc| {
            let work: Vec<_> = slabs
                .into_iter()
                .map(|mut tris| {
                    sc.spawn(move || {
                        let mut corners: Vec<u32> = tris.iter().flatten().copied().collect();
                        corners.sort_unstable();
                        corners.dedup();
                        for c in tris.iter_mut().flatten() {
                            *c = corners.binary_search(c).expect("listed above") as u32;
                        }
                        let fixed: Vec<bool> = corners.iter().map(|c| slab_of[*c as usize] == u32::MAX - 1).collect();
                        let piece = merge_corners(corners.iter().map(|c| at_now[*c as usize]).collect(), corners.iter().map(|c| moved_now[*c as usize]).collect(), tris, &fixed, step, quit);
                        (corners, piece)
                    })
                })
                .collect();
            work.into_iter().map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
        });
        tris.clear();
        for (corners, p) in done {
            for (i, c) in corners.iter().enumerate() {
                (at[*c as usize], moved[*c as usize]) = (p.at[i], p.moved[i]);
            }
            tris.extend(p.tris.iter().map(|t| t.map(|c| corners[c as usize])));
        }
    }
    let mut new = vec![u32::MAX; at.len()];
    let mut out = TriMesh::default();
    for c in tris.into_iter().flatten() {
        let i = &mut new[c as usize];
        if *i == u32::MAX {
            *i = out.positions.len() as u32;
            out.positions.push(at[c as usize].as_vec3().to_array());
        }
        out.indices.push(*i);
    }
    out
}

/// A part of a mesh whose corners are being merged.
struct Piece {
    at: Vec<DVec3>,
    moved: Vec<f64>,
    tris: Vec<[u32; 3]>,
}

/// Merges every corner that is not `fixed` along its shortest edges.
fn merge_corners(mut at: Vec<DVec3>, mut moved: Vec<f64>, mut tris: Vec<[u32; 3]>, fixed: &[bool], step: f64, quit: Quit) -> Piece {
    let most = step * 0.05;
    let n = at.len();
    let mut round: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (i, t) in tris.iter().enumerate() {
        t.iter().for_each(|c| round[*c as usize].push(i as u32));
    }
    let others = |tris: &[[u32; 3]], round: &[u32], c: u32| {
        let mut v: Vec<u32> = round.iter().flat_map(|t| tris[*t as usize]).filter(|x| *x != c).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    for _ in 0..2 {
        let mut merged = 0;
        for a in 0..n as u32 {
            if a % 1024 == 0 && quit() {
                break;
            }
            if fixed[a as usize] || round[a as usize].is_empty() {
                continue;
            }
            let near = others(&tris, &round[a as usize], a);
            let mut by: Vec<(f64, u32)> = near.iter().map(|b| (at[a as usize].distance_squared(at[*b as usize]), *b)).collect();
            by.sort_by(|x, y| x.0.total_cmp(&y.0));
            for (d, b) in by {
                if d > (3.0 * step).powi(2) {
                    break;
                }
                if fixed[b as usize] {
                    continue;
                }
                // the two sides of the edge, and no other corner in common: else it would pinch
                let theirs = others(&tris, &round[b as usize], b);
                if near.iter().filter(|x| theirs.binary_search(x).is_ok()).count() != 2 || near.len() + theirs.len() > 18 {
                    continue;
                }
                let (p, q) = (at[a as usize], at[b as usize]);
                let so_far = moved[a as usize].max(moved[b as usize]);
                // the triangles that stay, and how each of the places suits them
                let cost = |to: DVec3| {
                    let mut far = 0.0f64;
                    for t in round[a as usize].iter().chain(&round[b as usize]).map(|t| tris[*t as usize]) {
                        let old = t.map(|c| at[c as usize]);
                        let w = (old[1] - old[0]).cross(old[2] - old[0]).normalize_or_zero();
                        far = far.max((to - old[0]).dot(w).abs());
                        if far + so_far > most {
                            return f64::INFINITY;
                        }
                        if t.contains(&a) && t.contains(&b) {
                            continue;
                        }
                        let new = t.map(|c| if c == a || c == b { to } else { at[c as usize] });
                        let u = (new[1] - new[0]).cross(new[2] - new[0]);
                        // turned over, or drawn out to a splinter
                        let long = (0..3).map(|i| new[i].distance_squared(new[(i + 1) % 3])).fold(0.0, f64::max);
                        if u.dot(w) < 0.9 * u.length() || u.length() < 0.1 * long {
                            return f64::INFINITY;
                        }
                    }
                    far
                };
                let Some((c, to)) = [p, q, (p + q) / 2.0].map(|to| (cost(to), to)).into_iter().min_by(|x, y| x.0.total_cmp(&y.0)).filter(|c| c.0.is_finite()) else { continue };
                at[a as usize] = to;
                moved[a as usize] = so_far + c;
                for t in std::mem::take(&mut round[b as usize]) {
                    let tri = &mut tris[t as usize];
                    if tri.contains(&a) {
                        for c in *tri {
                            if c != b {
                                round[c as usize].retain(|x| *x != t);
                            }
                        }
                        *tri = [u32::MAX; 3];
                    } else {
                        tri.iter_mut().filter(|c| **c == b).for_each(|c| *c = a);
                        round[a as usize].push(t);
                    }
                }
                merged += 1;
                // its neighbours are others now: the next round goes on
                break;
            }
        }
        if merged * 50 < n {
            break;
        }
    }
    tris.retain(|t| t[0] != u32::MAX);
    Piece { at, moved, tris }
}

/// Leaves out loose crumbs and counts the closed hollows.
fn tidy(m: TriMesh) -> (TriMesh, usize, usize) {
    let mut up: Vec<u32> = (0..m.positions.len() as u32).collect();
    let root = |up: &mut [u32], mut x: u32| {
        while up[x as usize] != x {
            up[x as usize] = up[up[x as usize] as usize];
            x = up[x as usize];
        }
        x
    };
    for t in m.indices.chunks_exact(3) {
        for k in 1..3 {
            let (a, b) = (root(&mut up, t[0]), root(&mut up, t[k]));
            up[a as usize] = b;
        }
    }
    let mut volume: HashMap<u32, f64> = HashMap::new();
    for (i, t) in m.indices.chunks_exact(3).enumerate() {
        let [a, b, c] = m.tri(i);
        *volume.entry(root(&mut up, t[0])).or_default() += a.dot(b.cross(c)) / 6.0;
    }
    let most = volume.values().fold(0.0f64, |a, b| a.max(*b));
    // a crumb holds no hollow worth keeping: that would be smaller still
    let crumb = |v: f64| v > 0.0 && v < most * 1e-3;
    let crumbs = volume.values().filter(|v| crumb(**v)).count();
    let hollows = volume.values().filter(|v| **v < 0.0).count();
    if crumbs == 0 {
        return (m, 0, hollows);
    }
    let mut out = TriMesh::default();
    let mut new = vec![u32::MAX; m.positions.len()];
    for t in m.indices.chunks_exact(3) {
        if crumb(volume[&root(&mut up, t[0])]) {
            continue;
        }
        for c in t {
            let n = &mut new[*c as usize];
            if *n == u32::MAX {
                *n = out.positions.len() as u32;
                out.positions.push(m.positions[*c as usize]);
            }
            out.indices.push(*n);
        }
    }
    (out, crumbs, hollows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(lo: [f32; 3], hi: [f32; 3]) -> TriMesh {
        let p = |x: usize, y: usize, z: usize| [[lo[0], hi[0]][x], [lo[1], hi[1]][y], [lo[2], hi[2]][z]];
        TriMesh {
            positions: vec![p(0, 0, 0), p(1, 0, 0), p(1, 1, 0), p(0, 1, 0), p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)],
            indices: vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7],
        }
    }

    /// An L, 40 × 40 with arms 16 wide, 12 high: the side walls round the outline and its two
    /// ends in four triangles each.
    fn ell() -> TriMesh {
        let out = [[0.0, 0.0], [40.0, 0.0], [40.0, 16.0], [16.0, 16.0], [16.0, 40.0], [0.0, 40.0f32]];
        let mut m = TriMesh::default();
        for z in [0.0, 12.0] {
            m.positions.extend(out.map(|p| [p[0], p[1], z]));
        }
        for i in 0..6u32 {
            let j = (i + 1) % 6;
            m.indices.extend([i, j, j + 6, i, j + 6, i + 6]);
        }
        for [a, b, c] in [[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5u32]] {
            m.indices.extend([a, c, b, a + 6, b + 6, c + 6]);
        }
        m
    }

    fn sound(m: &TriMesh) -> Analysis {
        let a = analyse(m, 45.0);
        assert_eq!((a.boundary_edges, a.non_manifold_edges, a.inconsistent_edges, a.degenerate_triangles), (0, 0, 0, 0));
        assert!(a.volume > 0.0);
        a
    }

    /// The field of a function on a cube `size` wide about a middle, cut off at its sides.
    fn taken(size: f64, n: usize, f: impl Fn(DVec3) -> f64 + Sync) -> TriMesh {
        let step = size / n as f64;
        let o = DVec3::splat(-1.5 * step);
        let dims = [n + 4; 3];
        let field = layers(dims, &|| false, |i, j, k| {
            let p = o + DVec3::new(i as f64, j as f64, k as f64) * step;
            let side = (p - DVec3::splat(size / 2.0)).abs().max_element() - size / 2.0;
            f(p).max(side).clamp(-2.0 * step, 2.0 * step) as f32
        });
        surface(&field, o, step, dims, &|| false)
    }

    #[test]
    fn the_surface_of_a_ball_closes_in_on_the_ball() {
        let mut off = Vec::new();
        for n in [20, 40, 80] {
            let m = taken(24.0, n, |p| p.distance(DVec3::new(12.1, 11.8, 12.3)) - 9.0);
            let a = sound(&m);
            assert_eq!(a.components, 1);
            off.push(1.0 - a.volume / (4.0 / 3.0 * std::f64::consts::PI * 729.0));
        }
        // the error goes down with the square of the step
        assert!(off[0] > 0.0 && off[0] < 0.02 && (3.0..5.0).contains(&(off[0] / off[1])) && (3.0..5.0).contains(&(off[1] / off[2])), "{off:?}");
    }

    /// Merging leaves a good deal fewer triangles, all of them within a twentieth of the step of
    /// the ball they stand for, and the flat sides and corners of a cube where they were.
    #[test]
    fn merging_corners_keeps_the_shape() {
        let (mid, step) = (DVec3::new(12.1, 11.8, 12.3), 24.0 / 60.0);
        let whole = taken(24.0, 60, |p| p.distance(mid) - 9.0);
        let off = |m: &TriMesh| (0..m.triangle_count()).flat_map(|i| m.tri(i)).map(|p| (p.distance(mid) - 9.0).abs()).fold(0.0, f64::max);
        let m = thin_out(whole.clone(), step, &|| false);
        let (a, b) = (sound(&whole), sound(&m));
        println!("ball {} {} off {} {}", a.triangles, b.triangles, off(&whole), off(&m));
        assert!(b.triangles * 5 < a.triangles * 2 && off(&m) < off(&whole) + 0.05 * step && (b.volume / a.volume - 1.0).abs() < 2e-3);
        let whole = taken(24.0, 60, |_| -1.0);
        let m = thin_out(whole.clone(), step, &|| false);
        let (a, b) = (sound(&whole), sound(&m));
        println!("cube {} {}", a.triangles, b.triangles);
        assert!(b.triangles * 4 < a.triangles && (b.volume / a.volume - 1.0).abs() < 1e-4);
        assert!((a.bbox_min - b.bbox_min).length() < 1e-3 && (a.bbox_max - b.bbox_max).length() < 1e-3);
    }

    /// Each surface divides whole cells into equal halves: the space on its two sides is the
    /// same shape.
    #[test]
    fn each_surface_halves_its_cell() {
        for kind in Kind::ALL {
            let mut last = f64::INFINITY;
            for n in [16, 32, 64] {
                let m = taken(20.0, n, |p| {
                    let (v, g) = kind.value(p * std::f64::consts::TAU / 10.0);
                    v / (g.length() * std::f64::consts::TAU / 10.0).max(0.1)
                });
                let off = (sound(&m).volume / 8000.0 - 0.5).abs();
                assert!(off < last.max(1e-4), "{kind:?} {n}: {off} after {last}");
                last = off;
            }
            assert!(last < 2e-3, "{kind:?} {last}");
        }
    }

    /// Area of one cell's surface for a cell of edge 1, measured on a fine mesh, away from where
    /// the cube round it was cut off.
    fn area(kind: Kind) -> f64 {
        let m = taken(12.0, 120, |p| {
            let k = std::f64::consts::TAU / 10.0;
            let (v, g) = kind.value(p * k);
            v / (g.length() * k).max(0.1)
        });
        let all: f64 = (0..m.triangle_count())
            .map(|i| m.tri(i))
            .filter(|t| ((t[0] + t[1] + t[2]) / 3.0 - DVec3::splat(6.0)).abs().max_element() < 5.0)
            .map(|t| (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0)
            .sum();
        all / 100.0
    }

    /// Thin walls hold their thickness times the area of the surface.
    #[test]
    fn walls_are_as_thick_as_asked() {
        for kind in Kind::ALL {
            let (cell, wall) = (20.0, 0.8);
            let m = taken(cell, 100, |p| kind.distance(p, cell, 2.0) - wall / 2.0);
            let (got, want) = (sound(&m).volume / (wall * cell * cell), area(kind));
            println!("{kind:?}: {got} {want}");
            assert!((got / want - 1.0).abs() < 0.015, "{kind:?}: {got} {want}");
        }
    }

    #[test]
    fn a_filled_cube_is_closed_and_keeps_its_size() {
        let cube = boxed([0.0; 3], [40.0; 3]);
        for kind in Kind::ALL {
            let f = fill(&cube, &Settings { kind, cell: 10.0, wall: 1.5, skin: 1.5, step: 0.0 }).unwrap();
            println!("{kind:?}: {} triangles", f.mesh.triangle_count());
            let a = sound(&f.mesh);
            assert!((a.bbox_min - DVec3::ZERO).length() < 1e-3 && (a.bbox_max - DVec3::splat(40.0)).length() < 1e-3, "{a:?}");
            // the skin alone holds 40³ - 37³; the walls fill a part of the rest
            let skin = 64000.0 - 37f64.powi(3);
            let walls = (a.volume - skin) / 37f64.powi(3);
            let want = area(kind) * 0.15;
            assert!((walls / want - 1.0).abs() < 0.06, "{kind:?}: {walls} {want}");
            // the two sides of the surface, each closed in by the skin
            assert!(f.hollows >= 2 && f.crumbs == 0, "{kind:?} {} {}", f.hollows, f.crumbs);
            assert_eq!(a.components, f.hollows + 1);
        }
        let open = fill(&cube, &Settings { skin: 0.0, ..Settings::default() }).unwrap();
        sound(&open.mesh);
        assert_eq!(open.hollows, 0);
    }

    /// Nothing outside an L, also not in its inner corner, and a hollow part is filled only
    /// where it is solid.
    #[test]
    fn the_lattice_stays_inside_the_part() {
        let f = fill(&ell(), &Settings { cell: 8.0, wall: 1.0, skin: 1.0, ..Settings::default() }).unwrap();
        let a = sound(&f.mesh);
        assert!((a.bbox_max - DVec3::new(40.0, 40.0, 12.0)).length() < 1e-3);
        assert!(f.mesh.positions.iter().all(|p| p[0].min(p[1]) < 16.0 + 0.25));
        // without the skin the whole would be a third full, with it a good deal more
        assert!(a.volume < 0.75 * 12.0 * (1600.0 - 576.0), "{}", a.volume);
        let mut shell = boxed([0.0; 3], [30.0; 3]);
        let mut room = boxed([10.0; 3], [20.0; 3]);
        room.indices.chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
        shell.positions.extend(room.positions);
        shell.indices.extend(room.indices.iter().map(|i| i + 8));
        let f = fill(&shell, &Settings { cell: 8.0, wall: 1.0, skin: 1.0, ..Settings::default() }).unwrap();
        sound(&f.mesh);
        let within = |p: &[f32; 3]| p.iter().all(|v| *v > 10.0 + 0.25 && *v < 20.0 - 0.25);
        assert!(!f.mesh.positions.iter().any(within));
    }

    #[test]
    fn what_cannot_be_made_is_refused() {
        let cube = boxed([0.0; 3], [40.0; 3]);
        let no = |s: Settings, word: &str| {
            let e = fill(&cube, &s).map(|f| f.mesh.triangle_count()).unwrap_err();
            assert!(e.contains(word), "{e}");
        };
        let d = Settings::default;
        for v in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            no(Settings { cell: v, ..d() }, "above 0");
            no(Settings { wall: v, ..d() }, "above 0");
        }
        no(Settings { skin: -1.0, ..d() }, "negative");
        no(Settings { step: f64::NAN, ..d() }, "negative");
        no(Settings { step: 1.0, ..d() }, "0.800 mm or finer");
        no(Settings { wall: 3.0, ..d() }, "over 12 mm");
        no(Settings { step: 0.1, ..d() }, "million samples");
        // the detail it names does fit
        let e = fill(&cube, &Settings { wall: 0.3, skin: 0.3, cell: 10.0, ..d() }).map(|_| ()).unwrap_err();
        let of = |w: &str| e.split(w).nth(1).unwrap().split(' ').next().unwrap().parse::<f64>().unwrap();
        let (step, wall) = (of("detail of "), of("walls of "));
        assert!((41.0 / step).powi(3) < MOST_SAMPLES as f64 && step <= wall / 1.5 + 1e-9, "{e}");
        let mut open = cube.clone();
        open.indices.truncate(33);
        assert!(fill(&open, &d()).map(|_| ()).unwrap_err().contains("not closed"));
        assert!(fill(&TriMesh::default(), &d()).is_err());
    }

    /// The estimate against the real thing, for a block and a rod, open and with a skin.
    #[test]
    fn the_estimate_is_near_enough_to_ask() {
        let mut box_ = TriMesh::default();
        for i in 0..8 {
            box_.positions.push([i & 1, i >> 1 & 1, i >> 2].map(|b| 30.0 * b as f32));
        }
        box_.indices = vec![0, 2, 3, 0, 3, 1, 4, 5, 7, 4, 7, 6, 0, 1, 5, 0, 5, 4, 2, 6, 7, 2, 7, 3, 0, 4, 6, 0, 6, 2, 1, 3, 7, 1, 7, 5];
        for kind in Kind::ALL {
            for (cell, wall, skin) in [(6.0, 0.7, 0.0), (6.0, 0.7, 0.7), (10.0, 1.2, 0.0), (10.0, 1.2, 1.2)] {
                let s = Settings { kind, cell, wall, skin, step: 0.0 };
                let (e, n) = (expected(&box_, &s).unwrap() as f64, fill(&box_, &s).unwrap().mesh.triangle_count() as f64);
                assert!((0.6..1.5).contains(&(e / n)), "{s:?}: {e} for {n}");
            }
        }
        assert!(expected(&box_, &Settings { wall: 5.0, ..Default::default() }).is_err());
    }

    /// Asked to give up at any point, it does, and does little more before.
    #[test]
    fn a_lattice_can_be_given_up() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let part = boxed([0.0; 3], [30.0; 3]);
        let s = Settings { kind: Kind::Gyroid, cell: 10.0, wall: 1.0, skin: 1.0, step: 0.5 };
        let asked = AtomicUsize::new(0);
        fill_until(&part, &s, &|| { asked.fetch_add(1, Ordering::Relaxed); false }).unwrap();
        let all = asked.load(Ordering::Relaxed);
        assert!(all > 100, "{all}");
        // (as many at once as there are processors, or slabs to thin)
        let threads = std::thread::available_parallelism().map_or(4, |t| t.get()).max(SLABS as usize);
        for part_of in 0..10 {
            let after = all * part_of / 10;
            let asked = AtomicUsize::new(0);
            let r = fill_until(&part, &s, &|| asked.fetch_add(1, Ordering::Relaxed) >= after);
            assert_eq!(r.err().as_deref(), Some("stopped"));
            // each thread once more, and the steps between
            assert!(asked.load(Ordering::Relaxed) <= after + 2 * threads + 8, "{} {after}", asked.load(Ordering::Relaxed));
        }
    }
}
