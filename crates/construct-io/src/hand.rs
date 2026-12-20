//! Telling a part from its mirror image: both have the same volume and the same area.

use construct_geom::BodyMesh;
use glam::{DMat3, DVec3};
use std::sync::{Arc, Mutex, Weak};

/// Integrals over the inside of a mesh of 1, x, xx and xxx.
#[derive(Debug, Clone, Copy, Default)]
pub struct Moments {
    m0: f64,
    m1: [f64; 3],
    m2: [[f64; 3]; 3],
    m3: [[[f64; 3]; 3]; 3],
}

impl Moments {
    pub fn of(mesh: &BodyMesh) -> Moments {
        let mut o = Moments::default();
        let at = |i: u32| mesh.positions[i as usize].map(|v| v as f64);
        for t in mesh.indices.chunks_exact(3) {
            let v = [at(t[0]), at(t[1]), at(t[2])];
            // six times the volume of the tetrahedron from the origin, signed
            let d = DVec3::from(v[0]).dot(DVec3::from(v[1]).cross(DVec3::from(v[2]))) / 6.0;
            let s: [f64; 3] = std::array::from_fn(|i| v[0][i] + v[1][i] + v[2][i]);
            let p = |i: usize, j: usize| v.iter().map(|q| q[i] * q[j]).sum::<f64>();
            o.m0 += d;
            for i in 0..3 {
                o.m1[i] += d * s[i] / 4.0;
                for j in 0..3 {
                    o.m2[i][j] += d * (s[i] * s[j] + p(i, j)) / 20.0;
                    for k in 0..3 {
                        let q = v.iter().map(|q| q[i] * q[j] * q[k]).sum::<f64>();
                        o.m3[i][j][k] += d * (s[i] * s[j] * s[k] + s[i] * p(j, k) + s[j] * p(i, k) + s[k] * p(i, j) + 2.0 * q) / 120.0;
                    }
                }
            }
        }
        o
    }

    /// Those of a mesh, kept for as long as the mesh is: lists are made anew for every frame.
    pub fn kept(mesh: &Arc<BodyMesh>) -> Moments {
        static KEPT: Mutex<Vec<(Weak<BodyMesh>, Moments)>> = Mutex::new(Vec::new());
        let mut all = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = all.iter().find(|(w, _)| w.as_ptr() == Arc::as_ptr(mesh)) {
            return m.1;
        }
        all.retain(|(w, _)| w.strong_count() > 0);
        let m = Moments::of(mesh);
        all.push((Arc::downgrade(mesh), m));
        m
    }

    pub fn add(&mut self, o: &Moments) {
        self.m0 += o.m0;
        for i in 0..3 {
            self.m1[i] += o.m1[i];
            for j in 0..3 {
                self.m2[i][j] += o.m2[i][j];
                for k in 0..3 {
                    self.m3[i][j][k] += o.m3[i][j][k];
                }
            }
        }
    }

    /// The third moments seen from the centre of mass along the principal axes (a right-handed
    /// set), for a body of unit volume and unit size. None where two axes are alike.
    fn own(&self) -> Option<[[[f64; 3]; 3]; 3]> {
        if !(self.m0 > 0.0) {
            return None;
        }
        let c = self.m1.map(|v| v / self.m0);
        let m2 = |i: usize, j: usize| self.m2[i][j] / self.m0;
        let cen: [[f64; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| m2(i, j) - c[i] * c[j]));
        let m3: [[[f64; 3]; 3]; 3] = std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                std::array::from_fn(|k| self.m3[i][j][k] / self.m0 - c[i] * m2(j, k) - c[j] * m2(i, k) - c[k] * m2(i, j) + 2.0 * c[i] * c[j] * c[k])
            })
        });
        let (size, axes) = principal(cen);
        let r = (size[0] + size[1] + size[2]).sqrt();
        if size[0] - size[1] < 1e-3 * r * r || size[1] - size[2] < 1e-3 * r * r {
            return None;
        }
        let a = [axes[0], axes[1], axes[0].cross(axes[1])];
        Some(std::array::from_fn(|x| {
            std::array::from_fn(|y| {
                std::array::from_fn(|z| {
                    let mut t = 0.0;
                    for i in 0..3 {
                        for j in 0..3 {
                            for k in 0..3 {
                                t += a[x][i] * a[y][j] * a[z][k] * m3[i][j][k];
                            }
                        }
                    }
                    t / r.powi(3)
                })
            })
        }))
    }

    /// Whether `o`, a part of the same volume, is this one's mirror image and cannot be turned
    /// to lie on it. `volume` is the exact one; how far the mesh is from it says how far to
    /// trust small differences. Parts with two like principal axes are not told apart.
    pub fn is_mirror_of(&self, o: &Moments, volume: f64) -> bool {
        let (Some(a), Some(b)) = (self.own(), o.own()) else { return false };
        let (mut turned, mut mirrored) = (f64::MAX, f64::MAX);
        // each axis may point either way
        for n in 0..8u8 {
            let s: [f64; 3] = std::array::from_fn(|i| if n >> i & 1 == 1 { -1.0 } else { 1.0 });
            let mut off = 0.0;
            for i in 0..3 {
                for j in 0..3 {
                    for k in 0..3 {
                        off += (a[i][j][k] * s[i] * s[j] * s[k] - b[i][j][k]).powi(2);
                    }
                }
            }
            let best = if s[0] * s[1] * s[2] > 0.0 { &mut turned } else { &mut mirrored };
            *best = best.min(off.sqrt());
        }
        let coarse = (self.m0 / volume - 1.0).abs().max((o.m0 / volume - 1.0).abs());
        turned > (2.0 * coarse).max(1e-5) && mirrored < turned / 5.0
    }
}

/// The eigenvalues of a symmetric matrix from the largest down, with their unit vectors.
fn principal(mut m: [[f64; 3]; 3]) -> ([f64; 3], [DVec3; 3]) {
    let mut v = DMat3::IDENTITY;
    for _ in 0..50 {
        let (mut p, mut q) = (0, 1);
        for (i, j) in [(0, 2), (1, 2)] {
            if m[i][j].abs() > m[p][q].abs() {
                (p, q) = (i, j);
            }
        }
        if m[p][q].abs() <= 1e-15 * (m[0][0].abs() + m[1][1].abs() + m[2][2].abs()) {
            break;
        }
        // turns in the plane of the two axes until they no longer mix
        let t = 0.5 * (2.0 * m[p][q]).atan2(m[q][q] - m[p][p]);
        let (s, c) = t.sin_cos();
        for k in 0..3 {
            let (a, b) = (m[k][p], m[k][q]);
            (m[k][p], m[k][q]) = (c * a - s * b, s * a + c * b);
        }
        for k in 0..3 {
            let (a, b) = (m[p][k], m[q][k]);
            (m[p][k], m[q][k]) = (c * a - s * b, s * a + c * b);
        }
        let (a, b) = (v.col(p), v.col(q));
        *v.col_mut(p) = a * c - b * s;
        *v.col_mut(q) = a * s + b * c;
    }
    let mut o = [0, 1, 2];
    o.sort_by(|a, b| m[*b][*b].total_cmp(&m[*a][*a]));
    (o.map(|i| m[i][i]), o.map(|i| v.col(i)))
}
