//! Orbit camera, Z up. Perspective or orthographic; wgpu clip space (depth 0..1).

use glam::{DMat4, DVec2, DVec3, DVec4};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub target: DVec3,
    pub distance: f64,
    /// Radians around Z, measured from +X.
    pub yaw: f64,
    /// Radians above the XY plane.
    pub pitch: f64,
    pub ortho: bool,
    pub fov_y: f64,
}

impl Default for Camera {
    fn default() -> Self {
        let mut c = Camera {
            target: DVec3::ZERO,
            distance: 200.0,
            yaw: 0.0,
            pitch: 0.0,
            ortho: false,
            fov_y: 35f64.to_radians(),
        };
        c.set_view(View::Iso);
        c
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    Iso,
}

impl View {
    pub const ALL: [View; 7] = [
        View::Front,
        View::Back,
        View::Left,
        View::Right,
        View::Top,
        View::Bottom,
        View::Iso,
    ];
    pub fn label(self) -> &'static str {
        match self {
            View::Front => "Front",
            View::Back => "Back",
            View::Left => "Left",
            View::Right => "Right",
            View::Top => "Top",
            View::Bottom => "Bottom",
            View::Iso => "Home (iso)",
        }
    }
}

/// Right-handed view matrix.
pub fn look_at_rh(eye: DVec3, target: DVec3, up: DVec3) -> DMat4 {
    let f = (target - eye).normalize();
    let s = f.cross(up).normalize_or(DVec3::X);
    let u = s.cross(f);
    DMat4::from_cols(
        DVec4::new(s.x, u.x, -f.x, 0.0),
        DVec4::new(s.y, u.y, -f.y, 0.0),
        DVec4::new(s.z, u.z, -f.z, 0.0),
        DVec4::new(-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
    )
}

/// Right-handed perspective projection to wgpu clip space (depth 0..1).
pub fn perspective_rh(fov_y: f64, aspect: f64, near: f64, far: f64) -> DMat4 {
    let h = 1.0 / (fov_y / 2.0).tan();
    let w = h / aspect;
    let r = far / (near - far);
    DMat4::from_cols(
        DVec4::new(w, 0.0, 0.0, 0.0),
        DVec4::new(0.0, h, 0.0, 0.0),
        DVec4::new(0.0, 0.0, r, -1.0),
        DVec4::new(0.0, 0.0, r * near, 0.0),
    )
}

/// Right-handed orthographic projection to wgpu clip space (depth 0..1).
pub fn orthographic_rh(l: f64, r: f64, b: f64, t: f64, near: f64, far: f64) -> DMat4 {
    DMat4::from_cols(
        DVec4::new(2.0 / (r - l), 0.0, 0.0, 0.0),
        DVec4::new(0.0, 2.0 / (t - b), 0.0, 0.0),
        DVec4::new(0.0, 0.0, 1.0 / (near - far), 0.0),
        DVec4::new(
            -(l + r) / (r - l),
            -(t + b) / (t - b),
            near / (near - far),
            1.0,
        ),
    )
}

const MAX_PITCH: f64 = 89.95 * std::f64::consts::PI / 180.0;

impl Camera {
    pub fn set_view(&mut self, v: View) {
        let d = |x: f64| x.to_radians();
        let (yaw, pitch) = match v {
            View::Front => (d(-90.0), 0.0),
            View::Back => (d(90.0), 0.0),
            View::Right => (0.0, 0.0),
            View::Left => (d(180.0), 0.0),
            View::Top => (d(-90.0), MAX_PITCH),
            View::Bottom => (d(-90.0), -MAX_PITCH),
            View::Iso => (d(-55.0), d(30.0)),
        };
        self.yaw = yaw;
        self.pitch = pitch;
    }

    /// Looks along `-n` (the camera sits on the `+n` side), keeping `x` pointing right where possible.
    pub fn look_along(&mut self, n: DVec3) {
        let n = n.normalize();
        self.pitch = n.z.clamp(-1.0, 1.0).asin().clamp(-MAX_PITCH, MAX_PITCH);
        self.yaw = if n.x.abs() + n.y.abs() < 1e-9 {
            -std::f64::consts::FRAC_PI_2
        } else {
            n.y.atan2(n.x)
        };
    }

    pub fn eye_dir(&self) -> DVec3 {
        DVec3::new(
            self.pitch.cos() * self.yaw.cos(),
            self.pitch.cos() * self.yaw.sin(),
            self.pitch.sin(),
        )
    }
    pub fn eye(&self) -> DVec3 {
        self.target + self.eye_dir() * self.distance
    }
    pub fn view(&self) -> DMat4 {
        look_at_rh(self.eye(), self.target, DVec3::Z)
    }
    pub fn proj(&self, aspect: f64) -> DMat4 {
        let near = (self.distance * 0.002).max(1e-4);
        let far = self.distance * 50.0 + 1e4;
        if self.ortho {
            let h = self.distance * (self.fov_y / 2.0).tan();
            let w = h * aspect;
            orthographic_rh(-w, w, -h, h, -far, far)
        } else {
            perspective_rh(self.fov_y, aspect, near, far)
        }
    }
    pub fn view_proj(&self, aspect: f64) -> DMat4 {
        self.proj(aspect) * self.view()
    }

    /// World point to pixel position inside a viewport of `size`; `None` behind the camera.
    pub fn project(&self, p: DVec3, size: DVec2) -> Option<DVec2> {
        let c = self.view_proj(size.x / size.y) * DVec4::new(p.x, p.y, p.z, 1.0);
        if c.w <= 1e-9 {
            return None;
        }
        let ndc = c.truncate() / c.w;
        Some(DVec2::new(
            (ndc.x + 1.0) * 0.5 * size.x,
            (1.0 - ndc.y) * 0.5 * size.y,
        ))
    }

    /// Ray through a pixel: origin and unit direction.
    pub fn ray(&self, px: DVec2, size: DVec2) -> (DVec3, DVec3) {
        let inv = self.view_proj(size.x / size.y).inverse();
        let ndc = DVec2::new(px.x / size.x * 2.0 - 1.0, 1.0 - px.y / size.y * 2.0);
        let a = inv * DVec4::new(ndc.x, ndc.y, 0.0, 1.0);
        let b = inv * DVec4::new(ndc.x, ndc.y, 1.0, 1.0);
        let (a, b) = (a.truncate() / a.w, b.truncate() / b.w);
        (a, (b - a).normalize())
    }

    pub fn orbit(&mut self, dx: f64, dy: f64) {
        self.yaw -= dx * 0.008;
        self.pitch = (self.pitch + dy * 0.008).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Pans so the scene follows the cursor by (dx, dy) pixels.
    pub fn pan(&mut self, dx: f64, dy: f64, viewport_h: f64) {
        let world_per_px = 2.0 * self.distance * (self.fov_y / 2.0).tan() / viewport_h;
        let fwd = -self.eye_dir();
        let right = fwd.cross(DVec3::Z).normalize_or(DVec3::X);
        let up = right.cross(fwd);
        self.target += (-right * dx + up * dy) * world_per_px;
    }

    /// Zooms toward the point under the cursor.
    pub fn zoom_at(&mut self, factor: f64, px: DVec2, size: DVec2) {
        let (o, d) = self.ray(px, size);
        // the point on the plane through the target facing the camera
        let n = self.eye_dir();
        let denom = d.dot(n);
        let anchor = if denom.abs() > 1e-9 {
            o + d * ((self.target - o).dot(n) / denom)
        } else {
            self.target
        };
        let new_dist = (self.distance * factor).clamp(1e-3, 1e7);
        let k = new_dist / self.distance;
        self.target = anchor + (self.target - anchor) * k;
        self.distance = new_dist;
    }

    #[cfg(test)]
    pub fn fit(&mut self, min: DVec3, max: DVec3) {
        self.fit_in(min, max, DVec2::ONE);
    }

    /// Brings a box into a view of that size, whichever of its sides is the shorter.
    pub fn fit_in(&mut self, min: DVec3, max: DVec3, size: DVec2) {
        if !min.is_finite() || !max.is_finite() {
            return;
        }
        let r = ((max - min).length() * 0.5).max(1.0);
        self.target = (min + max) * 0.5;
        let up = self.fov_y / 2.0;
        // before the first frame the view has no size
        let aspect = if size.min_element() > 0.0 { (size.x / size.y).min(1.0) } else { 1.0 };
        let half = if aspect < 1.0 { (up.tan() * aspect).atan() } else { up };
        self.distance = r / half.sin() * 1.1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_is_fitted_is_inside_whatever_the_view() {
        let (lo, hi) = (DVec3::new(-30.0, 0.0, 0.0), DVec3::new(40.0, 30.0, 14.0));
        for (w, h) in [(1400.0, 900.0), (600.0, 600.0), (800.0, 2000.0), (300.0, 1500.0)] {
            for (ortho, view) in [(false, View::Iso), (true, View::Iso), (false, View::Front), (true, View::Top)] {
                let mut c = Camera { ortho, ..Default::default() };
                c.set_view(view);
                c.fit_in(lo, hi, DVec2::new(w, h));
                for k in 0..8 {
                    let p = DVec3::new(if k & 1 == 0 { lo.x } else { hi.x }, if k & 2 == 0 { lo.y } else { hi.y }, if k & 4 == 0 { lo.z } else { hi.z });
                    let q = c.project(p, DVec2::new(w, h)).unwrap();
                    assert!(q.x > 0.0 && q.x < w && q.y > 0.0 && q.y < h, "{p} at {q} in {w} x {h}, {ortho} {view:?}");
                }
            }
        }
        // a wide view is as it always was
        let mut c = Camera::default();
        c.fit_in(lo, hi, DVec2::new(1400.0, 900.0));
        assert_eq!(c.distance, (hi - lo).length() * 0.5 / (c.fov_y / 2.0).sin() * 1.1);
    }

    #[test]
    fn project_and_ray_agree() {
        let mut c = Camera::default();
        c.fit(DVec3::ZERO, DVec3::splat(10.0));
        let size = DVec2::new(800.0, 600.0);
        let p = DVec3::new(3.0, 4.0, 5.0);
        let px = c.project(p, size).unwrap();
        let (o, d) = c.ray(px, size);
        let closest = o + d * (p - o).dot(d);
        assert!((closest - p).length() < 1e-6);
        c.ortho = true;
        let px = c.project(p, size).unwrap();
        let (o, d) = c.ray(px, size);
        assert!((o + d * (p - o).dot(d) - p).length() < 1e-6);
    }
}
