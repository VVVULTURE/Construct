//! Offline ray-traced renders of a model's display meshes.
//!
//! A small path tracer: triangles in a bounding-volume hierarchy, smooth normals within each
//! face, a sun with soft shadows, light from the sky gathered with one diffuse bounce, a
//! clear-coat highlight reflecting the sky, and a ground plane that catches shadows. Several
//! jittered samples per pixel smooth the edges and the noise. Deterministic: the same input
//! gives the same image.

use glam::Vec3;
use std::sync::atomic::{AtomicUsize, Ordering};

/// One body: triangles (indices into positions) and its colour (linear RGB, 0..1).
#[derive(Debug, Clone)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub color: [f32; 3],
}

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    /// Vertical field of view (radians), for perspective.
    pub fov_y: f32,
    /// Half the view height for an orthographic camera; `None` for perspective.
    pub ortho_half_height: Option<f32>,
}

impl Camera {
    /// An isometric-ish view (the app's home view) that fits the meshes.
    pub fn fit(meshes: &[Mesh], yaw_deg: f32, pitch_deg: f32) -> Camera {
        let (mn, mx) = bounds(meshes);
        let c = (mn + mx) / 2.0;
        let r = ((mx - mn).length() / 2.0).max(1e-3);
        let fov = 30f32.to_radians();
        let (y, p) = (yaw_deg.to_radians(), pitch_deg.to_radians());
        let dir = Vec3::new(p.cos() * y.cos(), p.cos() * y.sin(), p.sin());
        let d = r / (fov / 2.0).sin() * 1.08;
        Camera { eye: c + dir * d, target: c, up: Vec3::Z, fov_y: fov, ortho_half_height: None }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub width: usize,
    pub height: usize,
    /// Samples per pixel.
    pub samples: usize,
    /// Direction the sunlight comes from (towards the sun).
    pub sun: Vec3,
    pub sun_strength: f32,
    /// Angular radius of the sun (radians): larger gives softer shadows.
    pub sun_radius: f32,
    pub sky_top: Vec3,
    pub sky_horizon: Vec3,
    pub ground: bool,
    pub ground_color: Vec3,
    pub threads: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            width: 960,
            height: 640,
            samples: 16,
            sun: Vec3::new(-0.45, -0.6, 0.85).normalize(),
            sun_strength: 1.7,
            sun_radius: 0.06,
            sky_top: Vec3::new(0.30, 0.40, 0.58),
            sky_horizon: Vec3::new(0.70, 0.74, 0.80),
            ground: true,
            ground_color: Vec3::new(0.34, 0.35, 0.37),
            threads: std::thread::available_parallelism().map(|n| n.get().saturating_sub(1).max(1)).unwrap_or(2),
        }
    }
}

/// An 8-bit RGBA image, top row first.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.width + x) * 4;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2], self.rgba[i + 3]]
    }

    pub fn png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().map_err(|e| e.to_string())?;
            w.write_image_data(&self.rgba).map_err(|e| e.to_string())?;
        }
        Ok(out)
    }
}

pub fn bounds(meshes: &[Mesh]) -> (Vec3, Vec3) {
    let mut mn = Vec3::splat(f32::INFINITY);
    let mut mx = Vec3::splat(f32::NEG_INFINITY);
    for m in meshes {
        for p in &m.positions {
            let v = Vec3::from(*p);
            mn = mn.min(v);
            mx = mx.max(v);
        }
    }
    if !mn.is_finite() {
        return (Vec3::splat(-1.0), Vec3::splat(1.0));
    }
    (mn, mx)
}

// ---- scene and BVH ------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Tri {
    a: Vec3,
    e1: Vec3,
    e2: Vec3,
    na: Vec3,
    nb: Vec3,
    nc: Vec3,
    mesh: u32,
}

#[derive(Clone, Copy)]
struct Node {
    min: Vec3,
    max: Vec3,
    /// leaf: first triangle; inner: index of the left child (right = left + 1)
    first: u32,
    /// triangles in a leaf; 0 for an inner node
    count: u32,
}

pub struct Scene {
    tris: Vec<Tri>,
    nodes: Vec<Node>,
    colors: Vec<Vec3>,
    ground_z: f32,
    extent: f32,
}

struct Hit {
    t: f32,
    n: Vec3,
    color: Vec3,
}

impl Scene {
    pub fn new(meshes: &[Mesh]) -> Scene {
        let mut tris = vec![];
        for (mi, m) in meshes.iter().enumerate() {
            // smooth normals within a crease angle: each corner averages the (area-weighted)
            // normals of the triangles around its vertex that face nearly the same way, so
            // curved faces look round and sharp edges stay sharp
            let tri_n: Vec<Vec3> = m
                .indices
                .chunks_exact(3)
                .map(|t| {
                    let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(m.positions[i as usize]));
                    (b - a).cross(c - a)
                })
                .collect();
            let mut around: Vec<Vec<u32>> = vec![vec![]; m.positions.len()];
            for (ti, t) in m.indices.chunks_exact(3).enumerate() {
                for &i in t {
                    around[i as usize].push(ti as u32);
                }
            }
            let crease = 35f32.to_radians().cos();
            for (ti, t) in m.indices.chunks_exact(3).enumerate() {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(m.positions[i as usize]));
                let fnn = tri_n[ti].normalize_or_zero();
                if fnn == Vec3::ZERO {
                    continue;
                }
                let corner = |i: u32| {
                    let mut acc = Vec3::ZERO;
                    for &o in &around[i as usize] {
                        let n = tri_n[o as usize];
                        if n.normalize_or_zero().dot(fnn) >= crease {
                            acc += n;
                        }
                    }
                    let v = acc.normalize_or_zero();
                    if v == Vec3::ZERO { fnn } else { v }
                };
                tris.push(Tri { a, e1: b - a, e2: c - a, na: corner(t[0]), nb: corner(t[1]), nc: corner(t[2]), mesh: mi as u32 });
            }
        }
        let (mn, mx) = bounds(meshes);
        let mut s = Scene {
            tris,
            nodes: vec![],
            colors: meshes.iter().map(|m| Vec3::from(m.color)).collect(),
            ground_z: mn.z - (mx - mn).length() * 1e-4,
            extent: (mx - mn).length().max(1e-3),
        };
        s.build();
        s
    }

    fn build(&mut self) {
        let n = self.tris.len();
        self.nodes.clear();
        if n == 0 {
            return;
        }
        self.nodes.push(Node { min: Vec3::ZERO, max: Vec3::ZERO, first: 0, count: n as u32 });
        let mut stack = vec![0usize];
        while let Some(ni) = stack.pop() {
            let (first, count) = (self.nodes[ni].first as usize, self.nodes[ni].count as usize);
            let (mut mn, mut mx) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
            let (mut cmn, mut cmx) = (mn, mx);
            for t in &self.tris[first..first + count] {
                for p in [t.a, t.a + t.e1, t.a + t.e2] {
                    mn = mn.min(p);
                    mx = mx.max(p);
                }
                let c = t.a + (t.e1 + t.e2) / 3.0;
                cmn = cmn.min(c);
                cmx = cmx.max(c);
            }
            self.nodes[ni].min = mn;
            self.nodes[ni].max = mx;
            if count <= 4 {
                continue;
            }
            let ext = cmx - cmn;
            let axis = if ext.x >= ext.y && ext.x >= ext.z { 0 } else if ext.y >= ext.z { 1 } else { 2 };
            if ext[axis] < 1e-12 {
                continue;
            }
            let slice = &mut self.tris[first..first + count];
            let mid = count / 2;
            slice.select_nth_unstable_by(mid, |a, b| {
                let ca = (a.a + (a.e1 + a.e2) / 3.0)[axis];
                let cb = (b.a + (b.e1 + b.e2) / 3.0)[axis];
                ca.total_cmp(&cb)
            });
            let left = self.nodes.len();
            self.nodes.push(Node { min: Vec3::ZERO, max: Vec3::ZERO, first: first as u32, count: mid as u32 });
            self.nodes.push(Node { min: Vec3::ZERO, max: Vec3::ZERO, first: (first + mid) as u32, count: (count - mid) as u32 });
            self.nodes[ni].first = left as u32;
            self.nodes[ni].count = 0;
            stack.push(left);
            stack.push(left + 1);
        }
    }

    fn hit_box(o: Vec3, inv: Vec3, mn: Vec3, mx: Vec3, tmax: f32) -> bool {
        let t0 = (mn - o) * inv;
        let t1 = (mx - o) * inv;
        let lo = t0.min(t1).max_element().max(0.0);
        let hi = t0.max(t1).min_element().min(tmax);
        lo <= hi
    }

    fn tri_hit(t: &Tri, o: Vec3, d: Vec3) -> Option<(f32, f32, f32)> {
        let p = d.cross(t.e2);
        let det = t.e1.dot(p);
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let s = o - t.a;
        let u = s.dot(p) * inv;
        if !(0.0..=1.0).contains(&u) {
            return None;
        }
        let q = s.cross(t.e1);
        let v = d.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            return None;
        }
        let tt = t.e2.dot(q) * inv;
        (tt > 0.0).then_some((tt, u, v))
    }

    /// The nearest triangle along the ray (index, distance, barycentrics), via the BVH.
    fn trace_tri(&self, o: Vec3, d: Vec3, tmax: f32) -> Option<(usize, f32, f32, f32)> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv = Vec3::ONE / d;
        let mut best: Option<(usize, f32, f32, f32)> = None;
        let mut lim = tmax;
        let mut stack = [0u32; 64];
        let mut sp = 1;
        while sp > 0 {
            sp -= 1;
            let n = self.nodes[stack[sp] as usize];
            if !Self::hit_box(o, inv, n.min, n.max, lim) {
                continue;
            }
            if n.count > 0 {
                for i in n.first as usize..(n.first + n.count) as usize {
                    if let Some((t, u, v)) = Self::tri_hit(&self.tris[i], o, d)
                        && t < lim
                    {
                        lim = t;
                        best = Some((i, t, u, v));
                    }
                }
            } else if sp + 2 <= stack.len() {
                stack[sp] = n.first;
                stack[sp + 1] = n.first + 1;
                sp += 2;
            }
        }
        best
    }

    fn occluded(&self, o: Vec3, d: Vec3, tmax: f32) -> bool {
        self.trace_tri(o, d, tmax).is_some()
    }

    fn hit(&self, o: Vec3, d: Vec3, ground: bool, ground_color: Vec3) -> Option<Hit> {
        let mut best = self.trace_tri(o, d, f32::INFINITY).map(|(i, t, u, v)| {
            let tr = &self.tris[i];
            let mut n = (tr.na * (1.0 - u - v) + tr.nb * u + tr.nc * v).normalize_or_zero();
            let gn = tr.e1.cross(tr.e2).normalize_or_zero();
            // facing the viewer
            let gn = if gn.dot(d) > 0.0 { -gn } else { gn };
            if n.dot(gn) <= 0.0 {
                n = gn;
            }
            Hit { t, n, color: self.colors[tr.mesh as usize] }
        });
        if ground && d.z < -1e-6 {
            let t = (self.ground_z - o.z) / d.z;
            let p = o + d * t;
            let far = self.extent * 40.0;
            if t > 0.0 && best.as_ref().is_none_or(|h| t < h.t) && (p.x * p.x + p.y * p.y).sqrt() < far + o.truncate().length() {
                best = Some(Hit { t, n: Vec3::Z, color: ground_color });
            }
        }
        best
    }
}

// ---- shading --------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn basis(n: Vec3) -> (Vec3, Vec3) {
    let a = if n.x.abs() > 0.9 { Vec3::Y } else { Vec3::X };
    let t = n.cross(a).normalize();
    (t, n.cross(t))
}

fn cosine_dir(n: Vec3, r: &mut Rng) -> Vec3 {
    let (u1, u2) = (r.next(), r.next());
    let rr = u1.sqrt();
    let phi = std::f32::consts::TAU * u2;
    let (t, b) = basis(n);
    (t * (rr * phi.cos()) + b * (rr * phi.sin()) + n * (1.0 - u1).max(0.0).sqrt()).normalize()
}

fn sky(s: &Settings, d: Vec3) -> Vec3 {
    let h = d.z.clamp(-1.0, 1.0);
    if h < 0.0 {
        return s.sky_horizon * 0.55;
    }
    s.sky_horizon.lerp(s.sky_top, h.powf(0.6))
}

fn sun_sample(s: &Settings, r: &mut Rng) -> Vec3 {
    let (t, b) = basis(s.sun);
    let (u1, u2) = (r.next(), r.next());
    let rad = s.sun_radius * u1.sqrt();
    let phi = std::f32::consts::TAU * u2;
    (s.sun + t * (rad * phi.cos()) + b * (rad * phi.sin())).normalize()
}

fn shade(sc: &Scene, s: &Settings, o: Vec3, d: Vec3, r: &mut Rng) -> Vec3 {
    let Some(h) = sc.hit(o, d, s.ground, s.ground_color) else { return sky(s, d) };
    let p = o + d * h.t;
    let eps = sc.extent * 2e-5 + 1e-5;
    let po = p + h.n * eps;
    // sun
    let l = sun_sample(s, r);
    let ndl = h.n.dot(l).max(0.0);
    let direct = if ndl > 0.0 && !sc.occluded(po, l, f32::INFINITY) { ndl * s.sun_strength } else { 0.0 };
    // sky and one bounce
    let bd = cosine_dir(h.n, r);
    let indirect = match sc.hit(po, bd, s.ground, s.ground_color) {
        None => sky(s, bd),
        Some(h2) => {
            let p2 = po + bd * h2.t + h2.n * eps;
            let l2 = sun_sample(s, r);
            let lit = if h2.n.dot(l2) > 0.0 && !sc.occluded(p2, l2, f32::INFINITY) { h2.n.dot(l2) * s.sun_strength } else { 0.0 };
            h2.color * (lit + 0.25) * 0.8
        }
    };
    let mut c = h.color * (Vec3::splat(direct) + indirect);
    // clear coat: Schlick reflectance of the sky (not on the ground)
    if h.n != Vec3::Z || h.color != s.ground_color {
        let cos = (-d).dot(h.n).clamp(0.0, 1.0);
        let f = 0.04 + 0.96 * (1.0 - cos).powi(5);
        let rd = d - h.n * 2.0 * d.dot(h.n);
        let refl = if sc.occluded(po, rd, f32::INFINITY) { Vec3::splat(0.05) } else { sky(s, rd) };
        // the sun's own highlight
        let hl = (rd.dot(s.sun).max(0.0)).powf(400.0) * if direct > 0.0 { 6.0 } else { 0.0 };
        c = c * (1.0 - f) + (refl + Vec3::splat(hl)) * f;
    }
    c
}

fn tonemap(c: Vec3) -> [u8; 3] {
    // ACES fit (Narkowicz), then sRGB gamma
    let f = |x: f32| {
        let x = x * 0.8;
        ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
    };
    [c.x, c.y, c.z].map(|v| (f(v).powf(1.0 / 2.2) * 255.0 + 0.5) as u8)
}

/// Renders the meshes. `progress`, when given, counts finished rows (for a progress bar).
pub fn render(meshes: &[Mesh], cam: &Camera, s: &Settings, progress: Option<&AtomicUsize>) -> Image {
    let sc = Scene::new(meshes);
    render_scene(&sc, cam, s, progress)
}

pub fn render_scene(sc: &Scene, cam: &Camera, s: &Settings, progress: Option<&AtomicUsize>) -> Image {
    let (w, h) = (s.width.max(1), s.height.max(1));
    let fwd = (cam.target - cam.eye).normalize();
    let right = fwd.cross(cam.up).normalize_or(Vec3::X);
    let up = right.cross(fwd);
    let aspect = w as f32 / h as f32;
    let half_h = match cam.ortho_half_height {
        Some(hh) => hh,
        None => (cam.fov_y / 2.0).tan(),
    };
    let mut rgba = vec![0u8; w * h * 4];
    let threads = s.threads.clamp(1, 64);
    let rows: Vec<&mut [u8]> = rgba.chunks_mut(w * 4).collect();
    let mut buckets: Vec<Vec<(usize, &mut [u8])>> = (0..threads).map(|_| vec![]).collect();
    for (y, row) in rows.into_iter().enumerate() {
        buckets[y % threads].push((y, row));
    }
    std::thread::scope(|scope| {
        for bucket in buckets {
            scope.spawn(move || {
                for (y, row) in bucket {
                    for x in 0..w {
                        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ ((y as u64) << 32 | x as u64).wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
                        let mut acc = Vec3::ZERO;
                        let n = s.samples.max(1);
                        for k in 0..n {
                            // jittered within the pixel (stratified along a short sequence)
                            let jx = (k as f32 + rng.next()) / n as f32;
                            let jy = rng.next();
                            let sx = ((x as f32 + jx) / w as f32 * 2.0 - 1.0) * aspect * half_h;
                            let sy = (1.0 - (y as f32 + jy) / h as f32 * 2.0) * half_h;
                            let (o, d) = match cam.ortho_half_height {
                                Some(_) => (cam.eye + right * sx + up * sy, fwd),
                                None => (cam.eye, (fwd + right * sx + up * sy).normalize()),
                            };
                            acc += shade(sc, s, o, d, &mut rng);
                        }
                        let c = tonemap(acc / n as f32);
                        row[x * 4..x * 4 + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
                    }
                    if let Some(p) = progress {
                        p.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    Image { width: w, height: h, rgba }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(c: Vec3, s: f32) -> Mesh {
        let mut positions = vec![];
        let mut indices = vec![];
        // six faces, each with its own four corners (sharp edges)
        let faces = [
            (Vec3::X, Vec3::Y, Vec3::Z),
            (-Vec3::X, Vec3::Z, Vec3::Y),
            (Vec3::Y, Vec3::Z, Vec3::X),
            (-Vec3::Y, Vec3::X, Vec3::Z),
            (Vec3::Z, Vec3::X, Vec3::Y),
            (-Vec3::Z, Vec3::Y, Vec3::X),
        ];
        for (n, u, v) in faces {
            let base = positions.len() as u32;
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                positions.push((c + (n + u * a + v * b) * s / 2.0).to_array());
            }
            indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        Mesh { positions, indices, color: [0.7, 0.72, 0.78] }
    }

    #[test]
    fn bvh_finds_the_same_hits_as_brute_force() {
        let mut meshes = vec![];
        let mut r = Rng(12345);
        for _ in 0..40 {
            let c = Vec3::new(r.next() * 20.0, r.next() * 20.0, r.next() * 20.0);
            meshes.push(cube(c, 0.5 + r.next() * 2.0));
        }
        let sc = Scene::new(&meshes);
        for _ in 0..500 {
            let o = Vec3::new(r.next() * 30.0 - 5.0, r.next() * 30.0 - 5.0, 30.0);
            let d = (Vec3::new(r.next() * 20.0, r.next() * 20.0, 0.0) - o).normalize();
            let fast = sc.trace_tri(o, d, f32::INFINITY).map(|h| h.1);
            let slow = sc.tris.iter().filter_map(|t| Scene::tri_hit(t, o, d).map(|h| h.0)).min_by(|a, b| a.total_cmp(b));
            match (fast, slow) {
                (Some(a), Some(b)) => assert!((a - b).abs() < 1e-4, "{a} {b}"),
                (None, None) => {}
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_lit_cube_casts_a_shadow_and_the_sky_shows_behind() {
        let meshes = vec![cube(Vec3::new(0.0, 0.0, 5.0), 10.0)];
        // straight down from above: the cube in the middle, ground around it
        let cam = Camera { eye: Vec3::new(0.0, 0.0, 200.0), target: Vec3::ZERO, up: Vec3::Y, fov_y: 0.3, ortho_half_height: None };
        let s = Settings { width: 96, height: 96, samples: 8, sun: Vec3::new(1.0, 0.0, 1.0).normalize(), sun_radius: 0.01, threads: 4, ..Default::default() };
        let img = render(&meshes, &cam, &s, None);
        let lum = |p: [u8; 4]| p[0] as f32 + p[1] as f32 + p[2] as f32;
        // the sun is toward +x: the shadow falls on the -x side of the cube
        let w = img.width;
        let px_per_mm = w as f32 / (2.0 * 200.0 * (0.15f32).tan());
        let at = |x: f32| img.pixel((w as f32 / 2.0 + x * px_per_mm) as usize, w / 2);
        let shadow = lum(at(-8.0));
        let lit = lum(at(8.0));
        assert!(shadow < lit * 0.75, "shadow {shadow} lit {lit}");
        // a horizon view sees sky above the cube
        let cam2 = Camera { eye: Vec3::new(-100.0, 0.0, 5.0), target: Vec3::new(0.0, 0.0, 5.0), up: Vec3::Z, fov_y: 0.6, ortho_half_height: None };
        let img2 = render(&meshes, &cam2, &s, None);
        let top = img2.pixel(48, 1);
        assert!(top[2] > top[0], "the sky is bluish: {top:?}");
        // deterministic
        assert_eq!(render(&meshes, &cam, &s, None), img);
        assert!(img.png().unwrap().starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn progress_counts_every_row() {
        let meshes = vec![cube(Vec3::ZERO, 2.0)];
        let cam = Camera::fit(&meshes, -55.0, 30.0);
        let p = AtomicUsize::new(0);
        let s = Settings { width: 40, height: 30, samples: 1, threads: 3, ..Default::default() };
        let img = render(&meshes, &cam, &s, Some(&p));
        assert_eq!(p.load(Ordering::Relaxed), 30);
        // the fitted model fills the middle
        assert_ne!(img.pixel(20, 15), img.pixel(0, 0));
    }
}
