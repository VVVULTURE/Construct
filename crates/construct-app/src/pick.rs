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
}
