//! CPU picking against the display meshes.

use construct_model::engine::Scene;
use glam::{DVec2, DVec3};

use crate::camera::Camera;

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
        for (ti, t) in m.indices.chunks_exact(3).enumerate() {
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
                    let mut n = (bb - a).cross(c - a).normalize_or_zero();
                    // the stored normals point outward; align the triangle normal with them
                    let sn = v(m.normals[t[0] as usize])
                        + v(m.normals[t[1] as usize])
                        + v(m.normals[t[2] as usize]);
                    if n.dot(sn) < 0.0 {
                        n = -n;
                    }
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
fn closest_on_segment_to_ray(a: DVec3, b: DVec3, o: DVec3, d: DVec3) -> DVec3 {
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

/// The nearest visible edge within `tol_px` pixels of the cursor.
pub fn pick_edge(scene: &Scene, cam: &Camera, px: DVec2, size: DVec2, tol_px: f64) -> Option<Hit> {
    let (o, d) = cam.ray(px, size);
    let face_t = match pick_face(scene, o, d) {
        Some(Hit::Face { t, .. }) => t,
        _ => f64::INFINITY,
    };
    let mut best: Option<(f64, Hit)> = None;
    for (bi, b) in scene.bodies.iter().enumerate() {
        if !b.visible {
            continue;
        }
        for (ei, (_, pts)) in b.mesh.edges.iter().enumerate() {
            for w in pts.windows(2) {
                let (a3, b3) = (v(w[0]), v(w[1]));
                let (Some(a2), Some(b2)) = (cam.project(a3, size), cam.project(b3, size)) else {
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

/// What a window selection collects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinWhat {
    Bodies,
    Faces,
    Edges,
}

/// One item caught by a window selection: body index, face or edge index (None for a
/// body), and a hint point and direction on it.
#[derive(Debug, Clone, PartialEq)]
pub struct WinItem {
    pub body: usize,
    pub index: Option<usize>,
    pub point: DVec3,
    pub dir: DVec3,
}

/// Window selection between screen corners `a` and `b`. A window (`crossing` false) takes
/// items lying wholly inside; a crossing selection takes items with any part inside. Items
/// are judged by their display-mesh vertices (edges by their polyline points), so a long
/// triangle crossing the box with no vertex inside is not caught by a crossing selection.
pub fn window_pick(scene: &Scene, cam: &Camera, size: DVec2, a: DVec2, b: DVec2, crossing: bool, what: WinWhat) -> Vec<WinItem> {
    let (lo, hi) = (a.min(b), a.max(b));
    let inside = |p: DVec3| cam.project(p, size).is_some_and(|q| q.x >= lo.x && q.x <= hi.x && q.y >= lo.y && q.y <= hi.y);
    let caught = |pts: &mut dyn Iterator<Item = DVec3>| -> bool {
        let mut any = false;
        let mut all = true;
        let mut n = 0;
        for p in pts {
            n += 1;
            if inside(p) {
                any = true;
            } else {
                all = false;
            }
            if crossing && any {
                return true;
            }
            if !crossing && !all {
                return false;
            }
        }
        n > 0 && if crossing { any } else { all }
    };
    let mut out = Vec::new();
    for (bi, body) in scene.bodies.iter().enumerate() {
        if !body.visible {
            continue;
        }
        let m = &body.mesh;
        let pos = |k: u32| v(m.positions[k as usize]);
        match what {
            WinWhat::Bodies => {
                if caught(&mut m.positions.iter().map(|p| v(*p))) {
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
                    if ks.is_empty() || !caught(&mut ks.iter().map(|k| pos(*k))) {
                        continue;
                    }
                    let c = ks.iter().map(|k| pos(*k)).sum::<DVec3>() / ks.len() as f64;
                    let t = &ks[0..3];
                    let n = (pos(t[1]) - pos(t[0])).cross(pos(t[2]) - pos(t[0])).normalize_or_zero();
                    out.push(WinItem { body: bi, index: Some(fi), point: c, dir: n });
                }
            }
            WinWhat::Edges => {
                for (ei, (_, pts)) in m.edges.iter().enumerate() {
                    if pts.len() < 2 || !caught(&mut pts.iter().map(|p| v(*p))) {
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

#[cfg(test)]
mod tests {
    use super::*;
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
        // a box around the first cube's corners on screen
        let corners: Vec<DVec2> = (0..8)
            .map(|i| DVec3::new((i & 1) as f64 * 10.0, ((i >> 1) & 1) as f64 * 10.0, ((i >> 2) & 1) as f64 * 10.0))
            .map(|p| cam.project(p, size).unwrap())
            .collect();
        let lo = corners.iter().fold(DVec2::splat(f64::INFINITY), |a, b| a.min(*b)) - DVec2::splat(2.0);
        let hi = corners.iter().fold(DVec2::splat(f64::NEG_INFINITY), |a, b| a.max(*b)) + DVec2::splat(2.0);
        let w = window_pick(&scene, &cam, size, lo, hi, false, WinWhat::Bodies);
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!(scene.bodies[w[0].body].id, scene.bodies[0].id);
        assert!(scene.bodies[0].mesh.positions.iter().all(|p| p[0] <= 10.0 + 1e-4));
        assert_eq!(window_pick(&scene, &cam, size, lo, hi, false, WinWhat::Faces).len(), 6);
        assert_eq!(window_pick(&scene, &cam, size, lo, hi, false, WinWhat::Edges).len(), 12);
        // half the cube: a window catches less, a crossing still catches the body
        let mid = DVec2::new((lo.x + hi.x) / 2.0, hi.y);
        assert!(window_pick(&scene, &cam, size, lo, mid, false, WinWhat::Bodies).is_empty());
        let c = window_pick(&scene, &cam, size, lo, mid, true, WinWhat::Bodies);
        assert_eq!(c.len(), 1);
        let f_half = window_pick(&scene, &cam, size, lo, mid, false, WinWhat::Faces).len();
        assert!(f_half < 6);
        // an empty patch of screen far from both
        assert!(window_pick(&scene, &cam, size, DVec2::new(1.0, 1.0), DVec2::new(5.0, 5.0), true, WinWhat::Bodies).is_empty());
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
