//! CPU picking against the display meshes.

use construct_model::engine::Scene;
use glam::{DVec2, DVec3};

use crate::camera::Camera;
use crate::near::{Onto, near};

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Face {
        body: usize,
        face: usize,
        point: DVec3,
        normal: DVec3,
        t: f64,
    },
    Edge {
        body: usize,
        edge: usize,
        point: DVec3,
        dir: DVec3,
    },
}

fn v(p: [f32; 3]) -> DVec3 {
    DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)
}

/// Ray–triangle intersection (Möller–Trumbore); distance along the ray.
pub fn ray_tri(o: DVec3, d: DVec3, a: DVec3, b: DVec3, c: DVec3) -> Option<f64> {
    let e1 = b - a;
    let e2 = c - a;
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-14 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let w = d.dot(q) * inv;
    if w < 0.0 || u + w > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 0.0).then_some(t)
}

/// The nearest face under the ray.
pub fn pick_face(scene: &Scene, o: DVec3, d: DVec3) -> Option<Hit> {
    let mut best: Option<Hit> = None;
    for (bi, b) in scene.bodies.iter().enumerate() {
        if !b.visible {
            continue;
        }
        let m = &b.mesh;
        let boxes = near(m);
        if !boxes.whole.met(o, d) {
            continue;
        }
        for ti in boxes.triangles(o, d) {
            let Some(t) = m.indices.get(3 * ti..3 * ti + 3) else { break };
            let (a, bb, c) = (
                v(m.positions[t[0] as usize]),
                v(m.positions[t[1] as usize]),
                v(m.positions[t[2] as usize]),
            );
            if let Some(dist) = ray_tri(o, d, a, bb, c) {
                if best
                    .as_ref()
                    .is_none_or(|h| matches!(h, Hit::Face { t, .. } if dist < *t))
                {
                    // (triangles go round so that they look outward; a corner's normal may be that of
                    // another face)
                    let n = (bb - a).cross(c - a).normalize_or_zero();
                    best = Some(Hit::Face {
                        body: bi,
                        face: m.tri_face.get(ti).copied().unwrap_or(0) as usize,
                        point: o + d * dist,
                        normal: n,
                        t: dist,
                    });
                }
            }
        }
    }
    best
}

fn seg_dist_px(p: DVec2, a: DVec2, b: DVec2) -> (f64, f64) {
    let ab = b - a;
    let t = if ab.length_squared() > 0.0 {
        ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((a + ab * t - p).length(), t)
}

/// The point of segment `a`–`b` closest to the ray `o + t·d` (unit `d`).
pub fn closest_on_segment_to_ray(a: DVec3, b: DVec3, o: DVec3, d: DVec3) -> DVec3 {
    let u = b - a;
    let w = a - o;
    let (uu, ud, uw, dw) = (u.dot(u), u.dot(d), u.dot(w), d.dot(w));
    let den = uu - ud * ud;
    let s = if den.abs() < 1e-12 {
        0.0
    } else {
        ((ud * dw - uw) / den).clamp(0.0, 1.0)
    };
    a + u * s
}

/// How far a piece of an edge is from the cursor in pixels, and along its ray in space.
#[cfg(test)]
pub fn edge_near(cam: &Camera, size: DVec2, px: DVec2, o: DVec3, d: DVec3, a: [f32; 3], b: [f32; 3]) -> Option<(f64, f64)> {
    let (dist, _) = seg_dist_px(px, cam.project(v(a), size)?, cam.project(v(b), size)?);
    Some((dist, (closest_on_segment_to_ray(v(a), v(b), o, d) - o).dot(d)))
}

/// The nearest visible edge within `tol_px` pixels of the cursor.
pub fn pick_edge(scene: &Scene, cam: &Camera, px: DVec2, size: DVec2, tol_px: f64) -> Option<Hit> {
    let (o, d) = cam.ray(px, size);
    let face_t = match pick_face(scene, o, d) {
        Some(Hit::Face { t, .. }) => t,
        _ => f64::INFINITY,
    };
    let mut best: Option<(f64, Hit)> = None;
    let on = Onto { m: cam.view_proj(size.x / size.y), size };
    for (bi, b) in scene.bodies.iter().enumerate() {
        if !b.visible {
            continue;
        }
        let boxes = near(&b.mesh);
        if !on.close(&boxes.lines, px, tol_px) {
            continue;
        }
        for ei in boxes.edges(&on, px, tol_px) {
            let pts = &b.mesh.edges[ei].1;
            for w in pts.windows(2) {
                let (a3, b3) = (v(w[0]), v(w[1]));
                let (Some(a2), Some(b2)) = (on.at(a3), on.at(b3)) else {
                    continue;
                };
                let (dist, _) = seg_dist_px(px, a2, b2);
                if dist > tol_px || best.as_ref().is_some_and(|(bd, _)| dist >= *bd) {
                    continue;
                }
                let p3 = closest_on_segment_to_ray(a3, b3, o, d);
                // occluded if a face is clearly nearer along the ray
                let along = (p3 - o).dot(d);
                if along > face_t + 1e-3 * face_t.max(1.0) + 1e-3 {
                    continue;
                }
                best = Some((
                    dist,
                    Hit::Edge {
                        body: bi,
                        edge: ei,
                        point: p3,
                        dir: (b3 - a3).normalize_or_zero(),
                    },
                ));
            }
        }
    }
    best.map(|(_, h)| h)
}

/// Where the open edges of a body end, each place once, with an edge that ends there. The two
/// halves of a round rim meet at places that are no corners of the part.
pub fn corners(m: &construct_geom::BodyMesh, rims: &[Option<usize>]) -> Vec<(usize, DVec3)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (i, (_, line)) in m.edges.iter().enumerate().filter(|(i, _)| rims.get(*i).copied().flatten().is_none()) {
        let [a, .., z] = line.as_slice() else { continue };
        // one that closes on itself has no ends
        if v(*a).distance(v(*z)) < 1e-4 {
            continue;
        }
        out.extend([*a, *z].into_iter().filter(|p| seen.insert(p.map(|x| (x + 0.0).to_bits()))).map(|p| (i, v(p))));
    }
    out
}

/// Whether nothing stands before a point.
pub fn in_sight(scene: &Scene, cam: &Camera, size: DVec2, p: DVec3) -> bool {
    let Some(q) = cam.project(p, size) else { return false };
    let (o, d) = cam.ray(DVec2::new(q.x, q.y), size);
    let along = (p - o).dot(d);
    !matches!(pick_face(scene, o, d), Some(Hit::Face { t, .. }) if along > t + 1e-3 * t.max(1.0) + 1e-3)
}

/// The nearest corner of a body in sight within `tol_px` of a place on the screen: the body,
/// an edge that ends there, and where it is.
pub fn pick_vertex(scene: &Scene, cam: &Camera, px: DVec2, size: DVec2, tol_px: f64, rims: &dyn Fn(usize) -> std::sync::Arc<Vec<Option<usize>>>) -> Option<(usize, usize, DVec3)> {
    let mut near: Vec<(f64, (usize, usize, DVec3))> = Vec::new();
    let on = Onto { m: cam.view_proj(size.x / size.y), size };
    for (bi, b) in scene.bodies.iter().enumerate().filter(|(_, b)| b.visible && on.close(&crate::near::near(&b.mesh).lines, px, tol_px)) {
        for (ei, p) in corners(&b.mesh, &rims(bi)) {
            if let Some(q) = on.at(p) {
                let d = DVec2::new(q.x, q.y).distance(px);
                if d <= tol_px {
                    near.push((d, (bi, ei, p)));
                }
            }
        }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.into_iter().map(|n| n.1).find(|n| in_sight(scene, cam, size, n.2))
}

/// What a window selection collects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinWhat {
    Bodies,
    Faces,
    Edges,
    Vertices,
}

/// One item caught by a window selection: body index, face or edge index (None for a
/// body; for a corner an edge that ends there), and a hint point and direction on it.
#[derive(Debug, Clone, PartialEq)]
pub struct WinItem {
    pub body: usize,
    pub index: Option<usize>,
    pub point: DVec3,
    pub dir: DVec3,
}

/// A part of the screen drawn round what is to be selected.
#[derive(Debug, Clone)]
pub struct Region {
    pts: Vec<DVec2>,
    /// Takes what it touches, not only what lies wholly inside.
    pub crossing: bool,
}

fn cross(a: DVec2, b: DVec2) -> f64 {
    a.x * b.y - a.y * b.x
}

fn segments_cross(a: DVec2, b: DVec2, c: DVec2, d: DVec2) -> bool {
    if a.x.max(b.x) < c.x.min(d.x) || c.x.max(d.x) < a.x.min(b.x) || a.y.max(b.y) < c.y.min(d.y) || c.y.max(d.y) < a.y.min(b.y) {
        return false;
    }
    let (s1, s2) = (cross(b - a, c - a), cross(b - a, d - a));
    let (s3, s4) = (cross(d - c, a - c), cross(d - c, b - c));
    s1 * s2 < 0.0 && s3 * s4 < 0.0
}

impl Region {
    /// A box dragged from `a` to `b`: rightwards a window, leftwards a crossing selection.
    pub fn window(a: DVec2, b: DVec2) -> Region {
        Region { pts: vec![a, DVec2::new(b.x, a.y), b, DVec2::new(a.x, b.y)], crossing: b.x < a.x }
    }

    /// A loop drawn freely: clockwise a window, the other way round a crossing selection.
    pub fn freeform(pts: Vec<DVec2>) -> Region {
        let crossing = turn(&pts) < 0.0;
        Region { pts, crossing }
    }

    fn sides(&self) -> impl Iterator<Item = (DVec2, DVec2)> + '_ {
        (0..self.pts.len()).map(|i| (self.pts[i], self.pts[(i + 1) % self.pts.len()]))
    }

    pub fn holds(&self, p: DVec2) -> bool {
        self.sides().filter(|(a, b)| (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x)).count() % 2 == 1
    }

    fn cut_by(&self, a: DVec2, b: DVec2) -> bool {
        self.sides().any(|(c, d)| segments_cross(a, b, c, d))
    }

    /// Does it catch something made of these pieces: triangles, or the steps of a line? A
    /// piece is `None` when part of it is behind the camera.
    pub fn catches<const N: usize>(&self, pieces: impl Iterator<Item = [Option<DVec2>; N]>) -> bool {
        let mut any = false;
        for piece in pieces {
            let Some(p) = all(piece) else {
                if self.crossing {
                    continue;
                }
                return false;
            };
            any = true;
            let cut = || (0..if N == 3 { 3 } else { 1 }).any(|i| self.cut_by(p[i], p[(i + 1) % N]));
            if self.crossing {
                // a corner inside, a side across the line, or the whole loop inside the piece
                let round = || N == 3 && {
                    let q = self.pts[0];
                    let s = [0, 1, 2].map(|i| cross(p[(i + 1) % N] - p[i], q - p[i]));
                    s.iter().all(|v| *v > 0.0) || s.iter().all(|v| *v < 0.0)
                };
                if p.iter().any(|q| self.holds(*q)) || cut() || round() {
                    return true;
                }
            } else if !p.iter().all(|q| self.holds(*q)) || cut() {
                return false;
            }
        }
        any && !self.crossing
    }
}

/// Twice the area a closed line on the screen goes round, more than zero when clockwise.
pub fn turn(pts: &[DVec2]) -> f64 {
    (0..pts.len()).map(|i| cross(pts[i], pts[(i + 1) % pts.len()])).sum()
}

fn all<const N: usize>(p: [Option<DVec2>; N]) -> Option<[DVec2; N]> {
    p.iter().all(Option::is_some).then(|| p.map(Option::unwrap_or_default))
}

/// How the display meshes lie on the screen.
struct Screen {
    vp: glam::DMat4,
    size: DVec2,
    eye: DVec3,
    dir: DVec3,
    /// How far to come forward before something counts as hiding a line, of the distance.
    ortho: Option<f64>,
}

impl Screen {
    fn new(cam: &Camera, size: DVec2) -> Screen {
        Screen { vp: cam.view_proj(size.x / size.y), size, eye: cam.eye(), dir: cam.eye_dir(), ortho: cam.ortho.then_some(cam.distance) }
    }

    /// Where a point is, with its depth (less is nearer, and even across a flat face).
    fn at(&self, p: DVec3) -> Option<DVec3> {
        let c = self.vp * p.extend(1.0);
        (c.w > 1e-9).then(|| DVec3::new((c.x / c.w + 1.0) * 0.5 * self.size.x, (1.0 - c.y / c.w) * 0.5 * self.size.y, c.z / c.w))
    }

    fn px(&self, p: DVec3) -> Option<DVec2> {
        self.at(p).map(|q| q.truncate())
    }

    fn forward(&self, p: DVec3) -> DVec3 {
        match self.ortho {
            Some(d) => p + self.dir * d * 0.002,
            None => p + (self.eye - p) * 0.002,
        }
    }
}

/// What can be seen in a part of the screen: the nearest face at each pixel.
struct Seen {
    lo: DVec2,
    w: usize,
    h: usize,
    /// The nearest triangle's plane, by pixel.
    px: Vec<u32>,
    /// Each triangle's depth over the screen (`z = x * px + y * py + z0`), body, face.
    planes: Vec<(DVec3, u32, u32, bool)>,
}

impl Seen {
    fn new(scene: &Scene, on: &Screen, region: &Region) -> Seen {
        let lo = region.pts.iter().fold(DVec2::INFINITY, |a, b| a.min(*b)).max(DVec2::ZERO).floor();
        let hi = region.pts.iter().fold(DVec2::NEG_INFINITY, |a, b| a.max(*b)).min(on.size).ceil();
        let (w, h) = ((hi.x - lo.x).max(0.0) as usize + 1, (hi.y - lo.y).max(0.0) as usize + 1);
        let mut s = Seen { lo, w, h, px: vec![u32::MAX; w * h], planes: vec![] };
        for (bi, b) in scene.bodies.iter().enumerate().filter(|(_, b)| b.visible) {
            let m = &b.mesh;
            let at: Vec<Option<DVec3>> = m.positions.iter().map(|p| on.at(v(*p))).collect();
            for (ti, t) in m.indices.chunks_exact(3).enumerate() {
                let t = [t[0], t[1], t[2]].map(|k| k as usize);
                let (Some(a), Some(b), Some(c)) = (at[t[0]], at[t[1]], at[t[2]]) else { continue };
                let n = (b - a).cross(c - a);
                if n.z.abs() < 1e-12 {
                    continue;
                }
                let plane = DVec3::new(-n.x / n.z, -n.y / n.z, a.z + (n.x * a.x + n.y * a.y) / n.z);
                let p0 = v(m.positions[t[0]]);
                let to_eye = if on.ortho.is_some() { on.dir } else { on.eye - p0 };
                // (by the triangle: a corner's normal may be that of another face)
                let front = (v(m.positions[t[1]]) - p0).cross(v(m.positions[t[2]]) - p0).dot(to_eye) > 0.0;
                s.put([a, b, c].map(|q| q.truncate() - lo), (plane, bi as u32, m.tri_face.get(ti).copied().unwrap_or(0), front));
            }
        }
        s
    }

    fn depth(&self, i: u32, p: DVec2) -> f64 {
        let k = self.planes[i as usize].0;
        k.x * p.x + k.y * p.y + k.z
    }

    fn put(&mut self, t: [DVec2; 3], tri: (DVec3, u32, u32, bool)) {
        let lo = t[0].min(t[1]).min(t[2]).max(DVec2::ZERO);
        let hi = t[0].max(t[1]).max(t[2]).min(DVec2::new(self.w as f64, self.h as f64));
        let id = self.planes.len() as u32;
        self.planes.push(tri);
        let area = cross(t[1] - t[0], t[2] - t[0]);
        let (mut x0, mut y0) = ((lo.x - 0.5).ceil(), (lo.y - 0.5).ceil());
        (x0, y0) = (x0.max(0.0), y0.max(0.0));
        let mut y = y0;
        while y + 0.5 <= hi.y {
            let mut x = x0;
            while x + 0.5 <= hi.x {
                let p = DVec2::new(x + 0.5, y + 0.5);
                if (0..3).all(|i| cross(t[(i + 1) % 3] - t[i], p - t[i]) / area >= 0.0) {
                    let k = y as usize * self.w + x as usize;
                    let old = self.px[k];
                    let d = if old == u32::MAX { f64::NEG_INFINITY } else { self.depth(id, p + self.lo) - self.depth(old, p + self.lo) };
                    // where two faces meet, the one turned this way
                    if d < -1e-12 || (d <= 1e-12 && tri.3 && !self.planes[old as usize].3) {
                        self.px[k] = id;
                    }
                }
                x += 1.0;
            }
            y += 1.0;
        }
    }

    /// The faces seen inside the region, by body and face.
    fn faces(&self, region: &Region) -> std::collections::HashSet<(u32, u32)> {
        let mut out = std::collections::HashSet::new();
        for (k, i) in self.px.iter().enumerate().filter(|(_, i)| **i != u32::MAX) {
            let (_, b, f, _) = self.planes[*i as usize];
            if !out.contains(&(b, f)) && region.holds(self.lo + DVec2::new((k % self.w) as f64 + 0.5, (k / self.w) as f64 + 0.5)) {
                out.insert((b, f));
            }
        }
        out
    }

    /// Is any of a line inside the region in sight? It is tried at places along it.
    fn line(&self, pts: &[[f32; 3]], on: &Screen, region: &Region) -> bool {
        let long: f64 = pts.windows(2).map(|w| v(w[0]).distance(v(w[1]))).sum();
        (1..24).any(|k| {
            let mut left = long * k as f64 / 24.0;
            let Some(w) = pts.windows(2).find(|w| {
                let d = v(w[0]).distance(v(w[1]));
                let here = left <= d;
                if !here {
                    left -= d;
                }
                here
            }) else {
                return false;
            };
            let (a, b) = (v(w[0]), v(w[1]));
            let p = a + (b - a).normalize_or_zero() * left;
            let (Some(q), Some(near)) = (on.px(p), on.at(on.forward(p))) else { return false };
            if !region.holds(q) {
                return false;
            }
            let c = (q - self.lo).floor();
            // something clearly nearer, here or right beside it, hides it
            (-1..=1).all(|dy| {
                (-1..=1).all(|dx| {
                    let (x, y) = (c.x as i64 + dx, c.y as i64 + dy);
                    if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
                        return true;
                    }
                    let i = self.px[y as usize * self.w + x as usize];
                    i == u32::MAX || self.depth(i, q) >= near.z
                })
            })
        })
    }
}

/// What lies in a region of the screen (everything that is shown, without one). Unless
/// `through`, only what can be seen there.
pub fn region_pick(scene: &Scene, cam: &Camera, size: DVec2, region: Option<&Region>, through: bool, what: WinWhat) -> Vec<WinItem> {
    let on = Screen::new(cam, size);
    let seen = region.filter(|_| !through).map(|r| {
        let s = Seen::new(scene, &on, r);
        let f = s.faces(r);
        (s, f)
    });
    let mut out = Vec::new();
    for (bi, body) in scene.bodies.iter().enumerate().filter(|(_, b)| b.visible) {
        let m = &body.mesh;
        let pos = |k: u32| v(m.positions[k as usize]);
        let at: Vec<Option<DVec2>> = if region.is_some() { m.positions.iter().map(|p| on.px(v(*p))).collect() } else { vec![] };
        let tri = |t: &[u32]| [at[t[0] as usize], at[t[1] as usize], at[t[2] as usize]];
        match what {
            WinWhat::Bodies => {
                let hidden = seen.as_ref().is_some_and(|(_, f)| !f.iter().any(|x| x.0 == bi as u32));
                if !hidden && !m.indices.is_empty() && region.is_none_or(|r| r.catches(m.indices.chunks_exact(3).map(tri))) {
                    let c = m.positions.iter().map(|p| v(*p)).sum::<DVec3>() / m.positions.len().max(1) as f64;
                    out.push(WinItem { body: bi, index: None, point: c, dir: DVec3::Z });
                }
            }
            WinWhat::Faces => {
                let mut per_face: Vec<Vec<u32>> = vec![Vec::new(); m.faces.len()];
                for (ti, t) in m.indices.chunks_exact(3).enumerate() {
                    if let Some(f) = m.tri_face.get(ti).and_then(|f| per_face.get_mut(*f as usize)) {
                        f.extend_from_slice(t);
                    }
                }
                for (fi, ks) in per_face.iter().enumerate() {
                    let hidden = seen.as_ref().is_some_and(|(_, f)| !f.contains(&(bi as u32, fi as u32)));
                    if hidden || ks.is_empty() || !region.is_none_or(|r| r.catches(ks.chunks_exact(3).map(tri))) {
                        continue;
                    }
                    let c = ks.iter().map(|k| pos(*k)).sum::<DVec3>() / ks.len() as f64;
                    let t = &ks[0..3];
                    let n = (pos(t[1]) - pos(t[0])).cross(pos(t[2]) - pos(t[0])).normalize_or_zero();
                    out.push(WinItem { body: bi, index: Some(fi), point: c, dir: n });
                }
            }
            WinWhat::Vertices => {
                let rims = rims(&m.edges.iter().map(|e| e.1.as_slice()).collect::<Vec<_>>());
                for (ei, p) in corners(m, &rims) {
                    let caught = region.is_none_or(|r| on.px(p).is_some_and(|q| r.holds(q)));
                    if caught && (through || region.is_none() || in_sight(scene, cam, size, p)) {
                        out.push(WinItem { body: bi, index: Some(ei), point: p, dir: DVec3::Z });
                    }
                }
            }
            WinWhat::Edges => {
                for (ei, (_, pts)) in m.edges.iter().enumerate() {
                    if pts.len() < 2 || !region.is_none_or(|r| r.catches(pts.windows(2).map(|w| [on.px(v(w[0])), on.px(v(w[1]))]))) {
                        continue;
                    }
                    if let (Some((s, _)), Some(r)) = (&seen, region)
                        && !s.line(pts, &on, r)
                    {
                        continue;
                    }
                    let mid = pts.len() / 2;
                    let (p0, p1) = (v(pts[mid.saturating_sub(1)]), v(pts[mid.min(pts.len() - 1)]));
                    out.push(WinItem { body: bi, index: Some(ei), point: (p0 + p1) / 2.0, dir: (p1 - p0).normalize_or_zero() });
                }
            }
        }
    }
    out
}

/// The shown sketch curve within `tol_px` of a place on the screen, unless a face stands
/// before it.
pub fn pick_sketch(scene: &Scene, cam: &Camera, px: DVec2, size: DVec2, tol_px: f64, hidden: &dyn Fn(construct_model::FeatureId) -> bool) -> Option<construct_model::FeatureId> {
    let (o, d) = cam.ray(px, size);
    let on = Screen::new(cam, size);
    let face_t = match pick_face(scene, o, d) {
        Some(Hit::Face { t, .. }) => t,
        _ => f64::INFINITY,
    };
    let mut best = None;
    for (id, s) in scene.sketches.iter().filter(|(id, _)| !hidden(**id)) {
        for c in &s.sketch.curves {
            let pts: Vec<DVec3> = crate::sketcher::curve_poly(&s.sketch, c).iter().map(|p| s.frame.to_world(DVec2::new(p[0], p[1]))).collect();
            for w in pts.windows(2) {
                let (Some(a), Some(b)) = (on.px(w[0]), on.px(w[1])) else { continue };
                let (dist, _) = seg_dist_px(px, a, b);
                let along = (closest_on_segment_to_ray(w[0], w[1], o, d) - o).dot(d);
                if dist <= tol_px && best.is_none_or(|(b, _)| dist < b) && along <= face_t + 1e-3 * face_t.max(1.0) + 1e-3 {
                    best = Some((dist, *id));
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// What of sketches to look for.
#[derive(Debug, Clone, Copy)]
pub struct SketchWant {
    pub points: bool,
    pub lines: bool,
    /// Not only straight lines.
    pub all_curves: bool,
    /// Also what stands behind a face.
    pub through: bool,
}

/// A point or line of a shown sketch within `tol_px` of a place on the screen, unless a face
/// stands before it: the sketch, the point or else the curve, and where it is.
#[allow(clippy::type_complexity)]
pub fn pick_sketch_part(scene: &Scene, cam: &Camera, px: DVec2, size: DVec2, tol_px: f64, hidden: &dyn Fn(construct_model::FeatureId) -> bool, want: SketchWant) -> Option<(construct_model::FeatureId, Result<u32, u32>, Vec<DVec3>)> {
    let on = Screen::new(cam, size);
    let (mut point, mut line) = (None, None);
    for (id, s) in scene.sketches.iter().filter(|(id, _)| !hidden(**id)) {
        let world = |n: u32| s.sketch.pos(n).map(|p| s.frame.to_world(DVec2::new(p[0], p[1])));
        for p in s.sketch.points.iter().filter(|_| want.points) {
            let Some(w) = world(p.id) else { continue };
            let Some(d) = on.px(w).map(|q| q.distance(px)).filter(|d| *d <= tol_px) else { continue };
            if point.as_ref().is_none_or(|(b, _)| d < *b) && (want.through || in_sight(scene, cam, size, w)) {
                point = Some((d, (*id, Ok(p.id), vec![w])));
            }
        }
        let (o, dir) = cam.ray(px, size);
        for c in s.sketch.curves.iter().filter(|_| want.lines) {
            if !want.all_curves && !matches!(c.geom, construct_sketch::Geom::Line { .. }) {
                continue;
            }
            let pts: Vec<DVec3> = crate::sketcher::curve_poly(&s.sketch, c).iter().map(|p| s.frame.to_world(DVec2::new(p[0], p[1]))).collect();
            for l in pts.windows(2) {
                let (Some(p), Some(q)) = (on.px(l[0]), on.px(l[1])) else { continue };
                let (d, _) = seg_dist_px(px, p, q);
                if d <= tol_px && line.as_ref().is_none_or(|(b, _)| d < *b) && (want.through || in_sight(scene, cam, size, closest_on_segment_to_ray(l[0], l[1], o, dir))) {
                    line = Some((d, (*id, Err(c.id), pts.clone())));
                }
            }
        }
    }
    point.or(line).map(|f| f.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Corners on a rim are shared, and stand for one of the faces there only: what a click says
    /// of a face has to be its own.
    #[test]
    fn a_face_looks_out_of_the_body_wherever_it_is_hit() {
        use construct_model::{BodyId, BodyOp, Document, FeatureKind, OriginPlane, PlaneRef, PrimitiveKind};
        for kind in [
            PrimitiveKind::Cone { r1: "5".into(), r2: "2".into(), height: "9".into() },
            PrimitiveKind::Cone { r1: "2".into(), r2: "5".into(), height: "9".into() },
            PrimitiveKind::Cylinder { radius: "5".into(), height: "9".into() },
            PrimitiveKind::Box { x: "6".into(), y: "7".into(), z: "8".into() },
        ] {
            let mut doc = Document::new("t");
            let c = construct_model::command::Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind: kind.clone(), plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] }, index: None };
            let mut h = construct_model::command::History::new();
            let id = h.apply(&mut doc, &c).unwrap().feature.unwrap();
            // and one that is mirrored
            let c = construct_model::command::Command::AddFeature { name: None, kind: FeatureKind::Mirror { bodies: vec![BodyId(id, 0)], plane: PlaneRef::Origin(OriginPlane::YZ), join: false, gap: String::new() }, index: None };
            let other = h.apply(&mut doc, &c).unwrap().feature.unwrap();
            let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
            let s = e.recompute(&doc);
            for id in [id, other] {
            let m = &s.body(BodyId(id, 0)).unwrap().mesh;
            let mid = m.positions.iter().map(|p| v(*p)).sum::<DVec3>() / m.positions.len() as f64;
            // at the middle of each triangle, from outside
            for t in m.indices.chunks_exact(3) {
                let [a, b, c] = [0, 1, 2].map(|i| v(m.positions[t[i] as usize]));
                let out = (b - a).cross(c - a);
                if out.length() < 1e-3 {
                    continue;
                }
                let out = if out.dot((a + b + c) / 3.0 - mid) < 0.0 { -out } else { out }.normalize();
                let Some(Hit::Face { normal, .. }) = pick_face(&s, (a + b + c) / 3.0 + out * 50.0, -out) else { panic!("nothing is hit") };
                assert!(normal.dot(out) > 0.99, "{kind:?}: {normal:.3}, not {out:.3}");
            }
            }
        }
    }

    #[test]
    fn ray_hits_triangle() {
        let t = ray_tri(
            DVec3::new(0.2, 0.2, 5.0),
            DVec3::NEG_Z,
            DVec3::ZERO,
            DVec3::X,
            DVec3::Y,
        );
        assert!((t.unwrap() - 5.0).abs() < 1e-12);
        assert!(
            ray_tri(
                DVec3::new(2.0, 2.0, 5.0),
                DVec3::NEG_Z,
                DVec3::ZERO,
                DVec3::X,
                DVec3::Y
            )
            .is_none()
        );
    }
}

#[cfg(test)]
mod scene_tests {
    use super::*;
    use construct_model::command::Command;
    use construct_model::engine::Engine;
    use construct_model::*;

    #[test]
    fn picks_named_faces_and_edges_on_a_real_body() {
        let mut doc = Document::new("pick");
        Command::AddFeature {
            name: None,
            kind: FeatureKind::Primitive {
                kind: PrimitiveKind::Box {
                    x: "20".into(),
                    y: "20".into(),
                    z: "10".into(),
                },
                plane: PlaneRef::Origin(OriginPlane::XY),
                origin: ["0".into(), "0".into(), "0".into()],
                op: BodyOp::NewBody,
                targets: vec![],
            },
            index: None,
        }
        .apply(&mut doc)
        .unwrap();
        let mut e = Engine::new(Box::new(|| {
            Box::new(construct_kernel_ogeom::OgeomSession::new())
        }));
        let scene = e.recompute(&doc);
        // straight down onto the top face
        let Some(Hit::Face {
            body,
            face,
            point,
            normal,
            ..
        }) = pick_face(&scene, DVec3::new(5.0, 5.0, 50.0), DVec3::NEG_Z)
        else {
            panic!("no hit")
        };
        assert_eq!(scene.bodies[body].face_names[face], "f1:+z");
        assert!((point.z - 10.0).abs() < 1e-9 && normal.z > 0.99);
        // an edge: look at the top front edge from an iso camera
        let mut cam = Camera::default();
        cam.fit(DVec3::ZERO, DVec3::new(20.0, 20.0, 10.0));
        let size = DVec2::new(800.0, 600.0);
        let target = DVec3::new(10.0, 0.0, 10.0);
        let px = cam.project(target, size).unwrap();
        let Some(Hit::Edge {
            body, edge, point, ..
        }) = pick_edge(&scene, &cam, px, size, 6.0)
        else {
            panic!("no edge at {px:?}")
        };
        let name = &scene.bodies[body].edge_names[edge];
        assert_eq!(name, "f1:+z&f1:-y");
        assert!((point - target).length() < 0.5);
    }

    #[test]
    fn corners_are_picked_and_round_rims_have_none() {
        let mut doc = Document::new("corners");
        let add = |doc: &mut Document, kind, x: &str| {
            let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x.into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] };
            Command::AddFeature { name: None, kind, index: None }.apply(doc).unwrap();
        };
        add(&mut doc, PrimitiveKind::Box { x: "20".into(), y: "20".into(), z: "10".into() }, "0");
        add(&mut doc, PrimitiveKind::Cylinder { radius: "5".into(), height: "10".into() }, "60");
        let scene = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(&doc);
        assert_eq!(scene.errors(), 0);
        let rims_of = |b: usize| std::sync::Arc::new(rims(&scene.bodies[b].mesh.edges.iter().map(|e| e.1.as_slice()).collect::<Vec<_>>()));
        assert_eq!(corners(&scene.bodies[0].mesh, &rims_of(0)).len(), 8);
        assert_eq!(corners(&scene.bodies[1].mesh, &rims_of(1)).len(), 0);
        for ortho in [false, true] {
            let mut cam = Camera { ortho, ..Default::default() };
            cam.fit(DVec3::ZERO, DVec3::new(20.0, 20.0, 10.0));
            let size = DVec2::new(800.0, 600.0);
            let at = |p: DVec3| cam.project(p, size).map(|q| DVec2::new(q.x, q.y)).unwrap();
            let pick = |p: DVec2| pick_vertex(&scene, &cam, p, size, 7.0, &rims_of);
            let eye = cam.eye_dir();
            let far = corners(&scene.bodies[0].mesh, &rims_of(0)).into_iter().map(|c| c.1).min_by(|a, b| a.dot(eye).total_cmp(&b.dot(eye))).unwrap();
            for (_, c) in corners(&scene.bodies[0].mesh, &rims_of(0)) {
                let got = pick(at(c) + DVec2::new(3.0, -2.0));
                // the one farthest off is behind the box
                assert_eq!(got.map(|g| g.2), (c != far).then_some(c), "{c}");
            }
            assert_eq!(pick(at(DVec3::new(10.0, 10.0, 10.0))), None);
            let all = Region::window(DVec2::ZERO, size);
            for (through, n) in [(true, 8), (false, 7)] {
                assert_eq!(region_pick(&scene, &cam, size, Some(&all), through, WinWhat::Vertices).len(), n);
            }
        }
    }

    #[test]
    fn window_and_crossing_selection() {
        let mut doc = Document::new("win");
        for (x, name) in [(0.0, "a"), (40.0, "b")] {
            Command::AddFeature {
                name: Some(name.into()),
                kind: FeatureKind::Primitive {
                    kind: PrimitiveKind::Box { x: "10".into(), y: "10".into(), z: "10".into() },
                    plane: PlaneRef::Origin(OriginPlane::XY),
                    origin: [format!("{x}"), "0".into(), "0".into()],
                    op: BodyOp::NewBody,
                    targets: vec![],
                },
                index: None,
            }
            .apply(&mut doc)
            .unwrap();
        }
        let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        let scene = e.recompute(&doc);
        let mut cam = Camera::default();
        cam.fit(DVec3::ZERO, DVec3::new(50.0, 10.0, 10.0));
        let size = DVec2::new(800.0, 600.0);
        let pick = |s: &Scene, c: &Camera, a: DVec2, b: DVec2, crossing: bool, what: WinWhat| region_pick(s, c, size, Some(&Region { crossing, ..Region::window(a, b) }), true, what);
        // a box around the first cube's corners on screen
        let corners: Vec<DVec2> = (0..8)
            .map(|i| DVec3::new((i & 1) as f64 * 10.0, ((i >> 1) & 1) as f64 * 10.0, ((i >> 2) & 1) as f64 * 10.0))
            .map(|p| cam.project(p, size).unwrap())
            .collect();
        let lo = corners.iter().fold(DVec2::splat(f64::INFINITY), |a, b| a.min(*b)) - DVec2::splat(2.0);
        let hi = corners.iter().fold(DVec2::splat(f64::NEG_INFINITY), |a, b| a.max(*b)) + DVec2::splat(2.0);
        let w = pick(&scene, &cam, lo, hi, false, WinWhat::Bodies);
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!(scene.bodies[w[0].body].id, scene.bodies[0].id);
        assert!(scene.bodies[0].mesh.positions.iter().all(|p| p[0] <= 10.0 + 1e-4));
        assert_eq!(pick(&scene, &cam, lo, hi, false, WinWhat::Faces).len(), 6);
        assert_eq!(pick(&scene, &cam, lo, hi, false, WinWhat::Edges).len(), 12);
        // half the cube: a window catches less, a crossing still catches the body
        let mid = DVec2::new((lo.x + hi.x) / 2.0, hi.y);
        assert!(pick(&scene, &cam, lo, mid, false, WinWhat::Bodies).is_empty());
        let c = pick(&scene, &cam, lo, mid, true, WinWhat::Bodies);
        assert_eq!(c.len(), 1);
        let f_half = pick(&scene, &cam, lo, mid, false, WinWhat::Faces).len();
        assert!(f_half < 6);
        // an empty patch of screen far from both
        assert!(pick(&scene, &cam, DVec2::new(1.0, 1.0), DVec2::new(5.0, 5.0), true, WinWhat::Bodies).is_empty());
    }

    /// Two 10 mm cubes, the second 20 mm behind the first, seen square from the front.
    fn two_in_line() -> (std::sync::Arc<Scene>, Camera, DVec2) {
        let mut doc = Document::new("seen");
        for y in ["0", "30"] {
            let kind = FeatureKind::Primitive {
                kind: PrimitiveKind::Box { x: "10".into(), y: "10".into(), z: "10".into() },
                plane: PlaneRef::Origin(OriginPlane::XY),
                origin: ["0".into(), y.into(), "0".into()],
                op: BodyOp::NewBody,
                targets: vec![],
            };
            Command::AddFeature { name: None, kind, index: None }.apply(&mut doc).unwrap();
        }
        let scene = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(&doc);
        let mut cam = Camera { ortho: true, ..Default::default() };
        cam.set_view(crate::camera::View::Front);
        cam.fit(DVec3::ZERO, DVec3::new(10.0, 40.0, 10.0));
        (std::sync::Arc::new(scene), cam, DVec2::new(800.0, 600.0))
    }

    #[test]
    fn only_what_is_seen_is_selected() {
        let (scene, mut cam, size) = two_in_line();
        let names = |cam: &Camera, through, what| -> Vec<String> {
            let r = Region { crossing: false, ..Region::window(DVec2::splat(1.0), size - 1.0) };
            let mut n: Vec<String> = region_pick(&scene, cam, size, Some(&r), through, what)
                .iter()
                .map(|i| {
                    let b = &scene.bodies[i.body];
                    match what {
                        WinWhat::Vertices => unreachable!(),
                        WinWhat::Bodies => b.id.to_string(),
                        WinWhat::Faces => b.face_names[i.index.unwrap()].clone(),
                        WinWhat::Edges => b.edge_names[i.index.unwrap()].clone(),
                    }
                })
                .collect();
            n.sort();
            n
        };
        // from the front the first hides the second, and all of itself but one face
        assert_eq!(names(&cam, true, WinWhat::Bodies), ["f1.0", "f2.0"]);
        assert_eq!(names(&cam, false, WinWhat::Bodies), ["f1.0"]);
        assert_eq!(names(&cam, true, WinWhat::Faces).len(), 12);
        assert_eq!(names(&cam, false, WinWhat::Faces), ["f1:-y"]);
        assert_eq!(names(&cam, false, WinWhat::Edges).len(), 4, "{:?}", names(&cam, false, WinWhat::Edges));
        // from a corner each shows three faces and nine edges; the second is partly hidden
        for ortho in [true, false] {
            cam.ortho = ortho;
            cam.set_view(crate::camera::View::Iso);
            let f = names(&cam, false, WinWhat::Faces);
            assert_eq!(f, ["f1:+x", "f1:+z", "f1:-y", "f2:+x", "f2:+z", "f2:-y"], "{ortho}");
            let e = names(&cam, false, WinWhat::Edges);
            assert_eq!(e.len(), 18, "{ortho} {e:?}");
            assert!(!e.iter().any(|n| ["+y&", "-x&"].iter().any(|a| ["+y", "-x", "-z"].iter().any(|b| n.contains(a) && n.ends_with(b)))), "{e:?}");
        }
        // nothing to look through without a region: everything shown
        assert_eq!(region_pick(&scene, &cam, size, None, false, WinWhat::Edges).len(), 24);
    }

    #[test]
    fn loops_and_crossings() {
        let (scene, cam, size) = two_in_line();
        let at = |x: f64, z: f64| cam.project(DVec3::new(x, 0.0, z), size).unwrap();
        let faces = |r: &Region| region_pick(&scene, &cam, size, Some(r), false, WinWhat::Faces).len();
        // a small loop in the middle of the front face touches it with no corner inside
        let mut l = vec![at(4.0, 4.0), at(4.0, 6.0), at(6.0, 6.0), at(6.0, 4.0)];
        assert!(turn(&l) > 0.0, "up, right and down is clockwise");
        assert_eq!(faces(&Region::freeform(l.clone())), 0);
        l.reverse();
        assert_eq!(faces(&Region::freeform(l)), 1);
        // a thin box across it, with corners on neither side inside
        assert_eq!(faces(&Region::window(at(12.0, 5.2), at(-2.0, 4.8))), 1);
        assert_eq!(faces(&Region::window(at(-2.0, 4.8), at(12.0, 5.2))), 0);
        // a loop round it, and one with a bite out of it that all four corners miss
        let round = [(-1.0, -1.0), (-1.0, 11.0), (11.0, 11.0), (11.0, -1.0)];
        assert_eq!(faces(&Region::freeform(round.iter().map(|p| at(p.0, p.1)).collect())), 1);
        let mut bitten: Vec<DVec2> = round.iter().map(|p| at(p.0, p.1)).collect();
        bitten.insert(3, at(5.0, 5.0));
        bitten.insert(3, at(11.0, 6.0));
        bitten.insert(5, at(11.0, 4.0));
        assert_eq!(faces(&Region::freeform(bitten)), 0);
        // beside everything
        assert_eq!(faces(&Region::window(at(16.0, 8.0), at(14.0, 2.0))), 0);
    }
}

/// For each edge that is part of a circle the kernel made of two arcs, the other arc.
pub fn rims(edges: &[&[[f32; 3]]]) -> Vec<Option<usize>> {
    let mut out = vec![None; edges.len()];
    let key = |p: [f32; 3]| p.map(f32::to_bits);
    // two arcs of one circle meet at both ends, at the very same vertices
    let mut seen: std::collections::HashMap<_, Vec<usize>> = Default::default();
    for (i, e) in edges.iter().enumerate() {
        let [a, .., b] = e else { continue };
        let (a, b) = (key(*a), key(*b));
        if a == b || e.len() < 3 {
            continue;
        }
        seen.entry(if a < b { (a, b) } else { (b, a) }).or_default().push(i);
    }
    let v = |p: [f32; 3]| glam::Vec3::from(p).as_dvec3();
    for same in seen.values() {
        for (n, &i) in same.iter().enumerate() {
            for &j in &same[n + 1..] {
                let (p, m, q) = (v(edges[i][0]), v(edges[i][edges[i].len() / 2]), v(edges[i][edges[i].len() - 1]));
                let (ab, ac) = (m - p, q - p);
                let nrm = ab.cross(ac);
                let l2 = nrm.length_squared();
                if l2 < 1e-18 || out[i].is_some() || out[j].is_some() {
                    continue;
                }
                let c = p + (nrm.cross(ab) * ac.length_squared() + ac.cross(nrm) * ab.length_squared()) / (2.0 * l2);
                let r = p.distance(c);
                let n = nrm.normalize();
                // by the size of the arc: nearly straight edges fit a circle of any size
                let slack = 1e-3 * ac.length().max(ab.length()) + 1e-4;
                let on = |e: usize| edges[e].iter().all(|x| ((v(*x) - c).length() - r).abs() < slack && (v(*x) - c).dot(n).abs() < slack);
                // the other arc goes round the other side of the line between their ends
                let other = v(edges[j][edges[j].len() / 2]);
                let side = |x: glam::DVec3| ac.cross(x - p).dot(n);
                if on(i) && on(j) && side(m) * side(other) < 0.0 {
                    (out[i], out[j]) = (Some(j), Some(i));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod rim_tests {
    #[test]
    fn the_two_halves_of_a_rim_find_each_other() {
        let arc = |c: [f32; 3], r: f32, from: f32, to: f32| (0..=12).map(|i| { let a = (from + (to - from) * i as f32 / 12.0).to_radians(); [c[0] + r * a.cos(), c[1] + r * a.sin(), c[2]] }).collect::<Vec<_>>();
        let (a, mut b) = (arc([5.0, 5.0, 2.0], 3.0, 0.0, 180.0), arc([5.0, 5.0, 2.0], 3.0, 180.0, 360.0));
        // a D shape: the same ends, but one side straight; and a bulge of another radius
        (b[0], b[12]) = (a[12], a[0]);
        let flat: Vec<[f32; 3]> = vec![a[0], [5.0, 5.0, 2.0], a[12]];
        let other = arc([5.0, 5.0, 9.0], 3.0, 0.0, 180.0);
        assert_eq!(super::rims(&[&flat, &a, &other, &b]), vec![None, Some(3), None, Some(1)]);
        let mut oval = b.clone();
        oval[6][1] -= 1.0;
        assert_eq!(super::rims(&[&a, &oval]), vec![None, None]);
        assert_eq!(super::rims(&[]), vec![]);
    }
}
