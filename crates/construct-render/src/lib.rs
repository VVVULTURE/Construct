//! Offline ray-traced renders of a model's display meshes.
//!
//! A small path tracer: triangles in a bounding-volume hierarchy, smooth normals within each
//! face, a sun with soft shadows, light from the sky gathered with one diffuse bounce, a
//! clear-coat highlight reflecting the sky, and a ground plane that catches shadows. Several
//! jittered samples per pixel smooth the edges and the noise. Deterministic: the same input
//! gives the same image.

use glam::{Affine3A, Vec3};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub mod cpu;
pub mod gpu;
pub mod live;
pub mod picture;
pub use picture::{Cover, Layer, Picture, Place};

/// Render quality, by Fusion's names: samples per pixel, or `None` to keep refining until
/// stopped (Infinite).
pub const QUALITY: [(&str, Option<u32>); 4] = [("Draft", Some(32)), ("Normal", Some(128)), ("Excellent", Some(512)), ("Infinite", None)];

/// The files of an `n`-frame turntable in `dir`: frame_000.png, frame_001.png, ...
pub fn turntable_paths(dir: &std::path::Path, n: usize) -> Vec<std::path::PathBuf> {
    (0..n).map(|i| dir.join(format!("frame_{i:03}.png"))).collect()
}

/// An animated GIF written a frame at a time (so a long turntable never sits in memory),
/// looping forever. Frames wider than `max_width` are scaled down to it (box filter).
pub struct GifWriter {
    enc: gif::Encoder<std::io::BufWriter<std::fs::File>>,
    width: usize,
    height: usize,
    delay_cs: u16,
}

impl GifWriter {
    /// A new GIF at `path` for frames of `w` x `h`, shown `fps` frames a second. Refuses to
    /// replace an existing file.
    pub fn create(path: &std::path::Path, w: usize, h: usize, max_width: usize, fps: f32) -> Result<GifWriter, String> {
        let k = w.div_ceil(max_width.max(1)).max(1);
        let (width, height) = ((w / k).max(1), (h / k).max(1));
        if width > 65535 || height > 65535 {
            return Err("the image is too large for a GIF".into());
        }
        let f = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut enc = gif::Encoder::new(std::io::BufWriter::new(f), width as u16, height as u16, &[]).map_err(|e| e.to_string())?;
        enc.set_repeat(gif::Repeat::Infinite).map_err(|e| e.to_string())?;
        Ok(GifWriter { enc, width, height, delay_cs: (100.0 / fps.clamp(1.0, 50.0)).round() as u16 })
    }

    /// Adds a frame (scaled to the GIF's size).
    pub fn add(&mut self, img: &Image) -> Result<(), String> {
        let mut px = img.scaled(self.width, self.height).rgba;
        let mut frame = gif::Frame::from_rgba_speed(self.width as u16, self.height as u16, &mut px, 10);
        frame.delay = self.delay_cs;
        self.enc.write_frame(&frame).map_err(|e| e.to_string())
    }
}

impl Image {
    /// This image box-filtered down to `w` x `h` (the same size returns a copy).
    pub fn scaled(&self, w: usize, h: usize) -> Image {
        if (w, h) == (self.width, self.height) {
            return self.clone();
        }
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            let (y0, y1) = (y * self.height / h, ((y + 1) * self.height / h).max(y * self.height / h + 1));
            for x in 0..w {
                let (x0, x1) = (x * self.width / w, ((x + 1) * self.width / w).max(x * self.width / w + 1));
                let mut acc = [0u32; 4];
                for yy in y0..y1.min(self.height) {
                    for xx in x0..x1.min(self.width) {
                        let p = self.pixel(xx, yy);
                        for c in 0..4 {
                            acc[c] += p[c] as u32;
                        }
                    }
                }
                let n = ((y1.min(self.height) - y0) * (x1.min(self.width) - x0)).max(1) as u32;
                for c in 0..4 {
                    rgba[(y * w + x) * 4 + c] = (acc[c] / n) as u8;
                }
            }
        }
        Image { width: w, height: h, rgba }
    }
}

/// The samples for a quality name (case ignored), with Infinite as `None`.
pub fn quality(name: &str) -> Option<Option<u32>> {
    QUALITY.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, s)| *s)
}

/// One body: triangles (indices into positions), its colour (linear RGB, 0..1) and finish.
#[derive(Debug, Clone)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub color: [f32; 3],
    pub finish: Finish,
    /// A picture all over it, in place of its colour.
    pub cover: Option<Cover>,
    /// Pictures on it, each over those before it.
    pub layers: Vec<Layer>,
    /// Where it is, from where it was made: its positions, patterns and pictures are as in the
    /// design, and go along when it moves.
    pub place: Affine3A,
}

/// How a surface reflects light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Finish {
    /// 0 for plastics, paint, wood; 1 for bare metal (reflections take the colour).
    pub metal: f32,
    /// 0 is a mirror, 1 fully blurred.
    pub roughness: f32,
    /// 0 opaque; above 0 lets light through tinted by the colour (glass, clear plastic).
    pub transmission: f32,
    /// A procedural texture laid over the colour and roughness.
    pub pattern: Pattern,
}

/// Procedural surface textures, worked out from the position on the surface (so they need
/// no UV mapping) at a scale tied to millimetres and the model's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pattern {
    #[default]
    None,
    /// Growth rings and fibres, the grain running along X.
    Wood,
    /// Fine streaks along X with varying roughness (brushed or machined metal).
    Brushed,
    /// A woven carbon-fibre cloth (plain weave), on whichever plane the face mostly lies.
    Carbon,
    /// Mottled grey with flecks (concrete, stone, cast surfaces).
    Speckle,
}

impl Pattern {
    pub const ALL: [Pattern; 5] = [Pattern::None, Pattern::Wood, Pattern::Brushed, Pattern::Carbon, Pattern::Speckle];
    pub fn name(self) -> &'static str {
        match self {
            Pattern::None => "None",
            Pattern::Wood => "Wood",
            Pattern::Brushed => "Brushed",
            Pattern::Carbon => "Carbon fibre",
            Pattern::Speckle => "Speckle",
        }
    }
    /// The id the shaders use (0 none .. 4 speckle).
    pub fn id(self) -> u32 {
        self as u32
    }
}

fn hash3(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(73856093) ^ (y as u32).wrapping_mul(19349663) ^ (z as u32).wrapping_mul(83492791);
    // pcg, as in the shader
    let s = h.wrapping_mul(747796405).wrapping_add(2891336453);
    let w = ((s >> ((s >> 28) + 4)) ^ s).wrapping_mul(277803737);
    h = (w >> 22) ^ w;
    (h >> 8) as f32 / 16777216.0
}

/// Smooth value noise in 0..1.
fn noise(p: Vec3) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let (x, y, z) = (i.x as i32, i.y as i32, i.z as i32);
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    l(
        l(l(hash3(x, y, z), hash3(x + 1, y, z), u.x), l(hash3(x, y + 1, z), hash3(x + 1, y + 1, z), u.x), u.y),
        l(l(hash3(x, y, z + 1), hash3(x + 1, y, z + 1), u.x), l(hash3(x, y + 1, z + 1), hash3(x + 1, y + 1, z + 1), u.x), u.y),
        u.z,
    )
}

fn fbm(p: Vec3) -> f32 {
    (noise(p) * 0.57 + noise(p * 2.03) * 0.29 + noise(p * 4.07) * 0.14).clamp(0.0, 1.0)
}

/// The colour and roughness of a patterned surface at `p` with normal `n`; `extent` is the
/// model's size (patterns grow on big models so they do not shimmer into grey).
pub fn pattern_shade(pattern: Pattern, p: Vec3, n: Vec3, color: Vec3, rough: f32, extent: f32) -> (Vec3, f32) {
    match pattern {
        Pattern::None => (color, rough),
        Pattern::Wood => {
            let ring = (extent / 45.0).max(1.2);
            let q = p / ring;
            let r = (q.y * q.y + q.z * q.z).sqrt() + 1.4 * fbm(Vec3::new(q.x * 0.08, q.y * 0.6, q.z * 0.6));
            let t = r.fract();
            let late = smooth(0.0, 0.12, t) * (1.0 - smooth(0.45, 0.8, t));
            let fibre = noise(Vec3::new(q.x * 0.15, q.y * 9.0, q.z * 9.0));
            (color * (1.12 - 0.42 * late) * (0.94 + 0.12 * fibre), rough)
        }
        Pattern::Brushed => {
            let w = (extent / 2500.0).max(0.01);
            let s = fbm(Vec3::new(p.x / (w * 300.0), p.y / w, p.z / w));
            (color * (0.95 + 0.1 * s), (rough * (0.75 + 0.5 * s)).clamp(0.02, 1.0))
        }
        Pattern::Carbon => {
            let cell = (extent / 60.0).max(3.0);
            let a = n.abs();
            let (u, v) = if a.z >= a.x && a.z >= a.y { (p.x, p.y) } else if a.y >= a.x { (p.x, p.z) } else { (p.y, p.z) };
            let (u, v) = (u / cell, v / cell);
            let across = (u.floor() as i64 + v.floor() as i64).rem_euclid(2) == 0;
            // each tow is brightest along its middle and dark at its edges and in the gaps
            // (`fract` would be below 0 left of the origin)
            let side = if across { v - v.floor() } else { u - u.floor() };
            let tow = (std::f32::consts::PI * side).sin();
            let sheen = if across { 1.0 } else { 0.72 };
            (color * (0.45 + 0.9 * tow * sheen), (rough * (1.6 - tow)).clamp(0.05, 1.0))
        }
        Pattern::Speckle => {
            let s = (extent / 400.0).max(0.15);
            let m = fbm(p / (s * 12.0));
            let fleck = if noise(p / s) > 0.84 { 0.78 } else { 1.0 };
            (color * (0.84 + 0.3 * m) * fleck, rough)
        }
    }
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Default for Finish {
    /// Glossy plastic.
    fn default() -> Self {
        Finish { metal: 0.0, roughness: 0.3, transmission: 0.0, pattern: Pattern::None }
    }
}

impl Finish {
    pub const MATTE: Finish = Finish { metal: 0.0, roughness: 0.85, transmission: 0.0, pattern: Pattern::None };
    pub fn metal(roughness: f32) -> Finish {
        Finish { metal: 1.0, roughness, transmission: 0.0, pattern: Pattern::None }
    }
    pub fn clear(tint: f32) -> Finish {
        Finish { metal: 0.0, roughness: 0.02, transmission: tint, pattern: Pattern::None }
    }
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

    /// This camera, which fits a picture as wide as high or wider, for one of `width` x `height`:
    /// farther away when that is upright, so the model's sides are not cut off.
    pub fn for_size(self, width: usize, height: usize) -> Camera {
        let aspect = width.max(1) as f32 / height.max(1) as f32;
        if aspect >= 1.0 {
            return self;
        }
        let half = self.fov_y / 2.0;
        let by = half.sin() / (aspect * half.tan()).atan().sin();
        Camera { eye: self.target + (self.eye - self.target) * by, ortho_half_height: self.ortho_half_height.map(|h| h / aspect), ..self }
    }

    /// Where the rays begin: at the eye, or for a parallel view, which has no place of its own,
    /// far enough back that nothing of the model lies behind.
    fn start(&self, fwd: Vec3, centre: Vec3, extent: f32) -> Vec3 {
        let back = 0.51 * extent - (centre - self.eye).dot(fwd);
        if self.ortho_half_height.is_some() && back > 0.0 { self.eye - fwd * back } else { self.eye }
    }

    /// Its ways ahead, right and up.
    fn ways(&self) -> (Vec3, Vec3, Vec3) {
        let fwd = (self.target - self.eye).normalize();
        let right = fwd.cross(self.up).normalize();
        (fwd, right, right.cross(fwd))
    }

    /// Where a place is in a picture of this size, in pixels from its upper left corner; none
    /// behind the eye.
    pub fn project(&self, p: Vec3, width: usize, height: usize) -> Option<glam::Vec2> {
        let (fwd, right, up) = self.ways();
        let d = p - self.eye;
        let half = match self.ortho_half_height {
            Some(h) => h,
            None if d.dot(fwd) > 1e-6 => d.dot(fwd) * (self.fov_y / 2.0).tan(),
            None => return None,
        };
        let (w, h) = (width as f32, height as f32);
        Some(glam::Vec2::new(w / 2.0 + d.dot(right) / half * h / 2.0, h / 2.0 - d.dot(up) / half * h / 2.0))
    }

    /// The camera carried `angle` radians round the vertical through its target (a turntable
    /// frame): same distance, same height.
    pub fn orbited(&self, angle: f32) -> Camera {
        let (s, c) = angle.sin_cos();
        let d = self.eye - self.target;
        let e = Vec3::new(d.x * c - d.y * s, d.x * s + d.y * c, d.z);
        Camera { eye: self.target + e, ..self.clone() }
    }
}

/// A lighting environment: sun, sky and ground (Fusion's environment library, in spirit).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Environment {
    pub name: &'static str,
    /// Sun direction: degrees round Z from +X, and above the horizon.
    pub sun_azimuth: f32,
    pub sun_elevation: f32,
    pub sun_strength: f32,
    /// Angular radius of the sun (radians): larger gives softer shadows.
    pub sun_radius: f32,
    pub sky_top: Vec3,
    pub sky_horizon: Vec3,
    pub ground_color: Vec3,
}

/// The built-in environments; the first is the default.
pub const ENVIRONMENTS: [Environment; 6] = [
    Environment {
        name: "Studio",
        sun_azimuth: -127.0,
        sun_elevation: 50.0,
        sun_strength: 1.7,
        sun_radius: 0.06,
        sky_top: Vec3::new(0.30, 0.40, 0.58),
        sky_horizon: Vec3::new(0.70, 0.74, 0.80),
        ground_color: Vec3::new(0.34, 0.35, 0.37),
    },
    Environment {
        name: "Sharp highlights",
        sun_azimuth: -140.0,
        sun_elevation: 35.0,
        sun_strength: 2.4,
        sun_radius: 0.012,
        sky_top: Vec3::new(0.10, 0.12, 0.16),
        sky_horizon: Vec3::new(0.45, 0.46, 0.50),
        ground_color: Vec3::new(0.22, 0.22, 0.23),
    },
    Environment {
        name: "Overcast",
        sun_azimuth: -110.0,
        sun_elevation: 70.0,
        sun_strength: 0.7,
        sun_radius: 0.45,
        sky_top: Vec3::new(0.78, 0.80, 0.84),
        sky_horizon: Vec3::new(0.86, 0.87, 0.89),
        ground_color: Vec3::new(0.42, 0.42, 0.42),
    },
    Environment {
        name: "Warm light",
        sun_azimuth: -150.0,
        sun_elevation: 22.0,
        sun_strength: 2.0,
        sun_radius: 0.05,
        sky_top: Vec3::new(0.42, 0.36, 0.30),
        sky_horizon: Vec3::new(0.95, 0.72, 0.48),
        ground_color: Vec3::new(0.40, 0.34, 0.28),
    },
    Environment {
        name: "Cool light",
        sun_azimuth: -60.0,
        sun_elevation: 55.0,
        sun_strength: 1.5,
        sun_radius: 0.08,
        sky_top: Vec3::new(0.22, 0.36, 0.62),
        sky_horizon: Vec3::new(0.62, 0.74, 0.90),
        ground_color: Vec3::new(0.30, 0.33, 0.37),
    },
    Environment {
        name: "Dark sky",
        sun_azimuth: -120.0,
        sun_elevation: 40.0,
        sun_strength: 2.2,
        sun_radius: 0.04,
        sky_top: Vec3::new(0.02, 0.02, 0.03),
        sky_horizon: Vec3::new(0.10, 0.10, 0.12),
        ground_color: Vec3::new(0.10, 0.10, 0.11),
    },
];

impl Environment {
    /// The environment named (any case), if built in.
    pub fn named(name: &str) -> Option<Environment> {
        ENVIRONMENTS.iter().copied().find(|e| e.name.eq_ignore_ascii_case(name.trim()))
    }

    /// The unit direction towards the sun.
    pub fn sun_dir(&self) -> Vec3 {
        let (az, el) = (self.sun_azimuth.to_radians(), self.sun_elevation.to_radians());
        Vec3::new(el.cos() * az.cos(), el.cos() * az.sin(), el.sin())
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// Lights besides the sun.
    pub lights: [Option<Light>; LIGHTS],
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
    /// How much the ground mirrors what stands on it (0 matte .. 1 polished).
    pub ground_reflection: f32,
    /// A plain backdrop (display colour, sRGB 0..1) seen behind the model instead of the sky;
    /// lighting still comes from the environment.
    pub background: Option<Vec3>,
    /// Brightness multiplier before tone mapping (1 = as lit).
    pub exposure: f32,
    /// Depth of field: the lens radius as a fraction of the focus distance (0 = everything
    /// sharp). Perspective views only.
    pub depth_of_field: f32,
    /// Distance from the eye that is in focus; `None` focuses on the camera's target.
    pub focus_distance: Option<f32>,
    pub threads: usize,
}

impl Settings {
    /// These settings with the sun moved to `dir` (towards the sun) at `strength`.
    pub fn with_sun(mut self, dir: Vec3, strength: f32) -> Settings {
        self.sun = dir.normalize_or(Vec3::Z);
        self.sun_strength = strength;
        self
    }

    /// These settings lit by `env`.
    pub fn with_environment(mut self, env: &Environment) -> Settings {
        self.sun = env.sun_dir();
        self.sun_strength = env.sun_strength;
        self.sun_radius = env.sun_radius;
        self.sky_top = env.sky_top;
        self.sky_horizon = env.sky_horizon;
        self.ground_color = env.ground_color;
        self
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            lights: [None; LIGHTS],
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
            ground_reflection: 0.0,
            background: None,
            exposure: 1.0,
            depth_of_field: 0.0,
            focus_distance: None,
            threads: std::thread::available_parallelism().map(|n| n.get().saturating_sub(1).max(1)).unwrap_or(2),
        }
    }
}

/// The most lights a render may have besides the sun.
pub const LIGHTS: usize = 4;

/// A round light aimed at the model from any side; it falls off with the square of the
/// distance and is not seen itself. Its place and size go by the model's, so it suits any.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    /// Degrees round Z from +X, and above the level of the model's middle.
    pub azimuth: f32,
    pub elevation: f32,
    /// From the model's middle, in lengths of the model's diagonal.
    pub distance: f32,
    /// Its radius, in the same measure: larger gives softer shadows.
    pub radius: f32,
    /// Linear RGB, 0..1.
    pub color: Vec3,
    /// How bright it is at the model's middle, on the scale of the sun's strength.
    pub strength: f32,
}

impl Default for Light {
    fn default() -> Self {
        Light { azimuth: 30.0, elevation: 35.0, distance: 1.5, radius: 0.2, color: Vec3::ONE, strength: 1.0 }
    }
}

impl Light {
    /// From azimuth, elevation, distance, radius and strength with commas between, and perhaps
    /// a colour as RRGGBB; `None` if that is not what it says or no light can be so.
    pub fn parse(text: &str) -> Option<Light> {
        let parts: Vec<&str> = text.split(',').map(str::trim).collect();
        let n: Vec<f32> = parts.iter().take(5).map(|p| p.parse().ok()).collect::<Option<_>>()?;
        let color = match parts.get(5).map(|c| c.trim_start_matches('#')) {
            None => Vec3::ONE,
            Some(c) if c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()) => {
                let v = u32::from_str_radix(c, 16).ok()?;
                Light::linear([(v >> 16) as u8, (v >> 8) as u8, v as u8])
            }
            Some(_) => return None,
        };
        let l = Light { azimuth: *n.first()?, elevation: *n.get(1)?, distance: *n.get(2)?, radius: *n.get(3)?, strength: *n.get(4)?, color };
        (parts.len() <= 6 && l.is_valid()).then_some(l)
    }

    /// A colour as shown on a screen, for `color`.
    pub fn linear(rgb: [u8; 3]) -> Vec3 {
        Vec3::from(rgb.map(|c| (c as f32 / 255.0).powf(2.2)))
    }

    /// Whether every number is one a render can use.
    pub fn is_valid(&self) -> bool {
        let all = [self.azimuth, self.elevation, self.distance, self.radius, self.strength, self.color.x, self.color.y, self.color.z];
        all.iter().all(|x| x.is_finite()) && self.distance > 0.0 && self.distance <= 100.0 && self.radius >= 0.0 && self.radius < self.distance && self.strength >= 0.0 && self.color.min_element() >= 0.0
    }

    /// Where it stands beside a model, its radius, and its strength times the distance squared.
    fn stand(&self, centre: Vec3, extent: f32) -> Lamp {
        let (az, el, far) = (self.azimuth.to_radians(), self.elevation.to_radians(), self.distance * extent);
        Lamp { at: centre + Vec3::new(el.cos() * az.cos(), el.cos() * az.sin(), el.sin()) * far, radius: self.radius * extent, power: self.color * (self.strength * far * far) }
    }
}

#[derive(Clone, Copy)]
struct Lamp {
    at: Vec3,
    radius: f32,
    power: Vec3,
}

impl Lamp {
    /// The way to it from `p`, how far it is, and how bright it is there facing it.
    fn seen(&self, p: Vec3) -> (Vec3, f32, Vec3) {
        let (to, far) = (self.at - p, self.at.distance(p));
        (to / far.max(1e-9), far, self.power / (far * far).max(self.radius * self.radius).max(1e-9))
    }
}

/// The lights that can be used, standing beside the model.
fn lamps(s: &Settings, centre: Vec3, extent: f32) -> impl Iterator<Item = Lamp> {
    s.lights.iter().flatten().filter(|l| l.is_valid()).map(move |l| l.stand(centre, extent))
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
            let v = m.place.transform_point3(Vec3::from(*p));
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
    finishes: Vec<Finish>,
    covers: Vec<Option<Cover>>,
    layers: Vec<Vec<Layer>>,
    /// From where each mesh is back to where it was made.
    homes: Vec<Affine3A>,
    ground_z: f32,
    extent: f32,
    centre: Vec3,
    /// The middle and the size of what there is, also where another size was given.
    all: (Vec3, f32),
    /// How far off a surface the next ray begins.
    eps: f32,
}

struct Hit {
    t: f32,
    n: Vec3,
    color: Vec3,
    finish: Finish,
    ground: bool,
    /// Not of the ground.
    mesh: usize,
}

impl Scene {
    pub fn new(meshes: &[Mesh]) -> Scene {
        Scene::within(meshes, None)
    }

    /// As `new`, but the ground, the lights and the grain of patterns go by a model between two
    /// corners, not by where the meshes are: so that they stay as they are while meshes move.
    pub fn within(meshes: &[Mesh], model: Option<(Vec3, Vec3)>) -> Scene {
        let mut tris = vec![];
        for (mi, m) in meshes.iter().enumerate() {
            let at: Vec<Vec3> = m.positions.iter().map(|p| m.place.transform_point3(Vec3::from(*p))).collect();
            // smooth normals within a crease angle: each corner averages the (area-weighted)
            // normals of the triangles around its vertex that face nearly the same way, so
            // curved faces look round and sharp edges stay sharp
            let tri_n: Vec<Vec3> = m
                .indices
                .chunks_exact(3)
                .map(|t| {
                    let [a, b, c] = [t[0], t[1], t[2]].map(|i| at[i as usize]);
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
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| at[i as usize]);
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
        let (least, most) = bounds(meshes);
        let (mn, mx) = model.unwrap_or((least, most));
        let size = |a: Vec3, b: Vec3| (b - a).length().max(1e-3);
        let mut s = Scene {
            tris,
            nodes: vec![],
            colors: meshes.iter().map(|m| Vec3::from(m.color)).collect(),
            finishes: meshes.iter().map(|m| m.finish).collect(),
            covers: meshes.iter().map(|m| m.cover.clone()).collect(),
            layers: meshes.iter().map(|m| m.layers.clone()).collect(),
            homes: meshes.iter().map(|m| m.place.inverse()).collect(),
            all: ((least + most) / 2.0, size(least, most)),
            ground_z: mn.z - (mx - mn).length() * 1e-4,
            extent: size(mn, mx),
            centre: (mn + mx) / 2.0,
            // far from the origin a place is only known to the last bit of its largest number
            eps: size(least, most) * 2e-5 + 1e-5 + least.abs().max(most.abs()).max_element() * 2.5e-7,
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

    /// How much light gets through along a ray: 1 when clear, 0 when blocked, between for
    /// light passing through clear bodies (tinted by their colour); nothing past `far` counts.
    fn transmittance(&self, o: Vec3, d: Vec3, eps: f32, far: f32) -> Vec3 {
        let (mut o, mut far) = (o, far);
        let mut tr = Vec3::ONE;
        for _ in 0..CLEAR {
            let Some((i, t, ..)) = self.trace_tri(o, d, far) else { return tr };
            let m = self.tris[i].mesh as usize;
            let f = self.finishes[m];
            if f.transmission <= 0.0 {
                return Vec3::ZERO;
            }
            // each surface crossed passes `transmission` of the light, coloured by the body
            tr *= self.colors[m].lerp(Vec3::ONE, 0.5) * f.transmission.sqrt();
            if tr.max_element() < 0.01 {
                return Vec3::ZERO;
            }
            o += d * (t + eps);
            far -= t + eps;
        }
        Vec3::ZERO
    }

    /// Whether some of the model is between the eye and a place on it.
    pub fn covers(&self, cam: &Camera, p: Vec3) -> bool {
        let d = if cam.ortho_half_height.is_some() { cam.ways().0 } else { (p - cam.eye).normalize_or_zero() };
        // (the place is on a face itself, and edges have two)
        let room = 2e-3 * self.all.1;
        let far = if cam.ortho_half_height.is_some() { 2.0 * self.all.1 + (p - self.all.0).length() } else { (p - cam.eye).length() };
        self.trace_tri(p - d * far, d, f32::INFINITY).is_some_and(|h| h.1 < far - room)
    }

    fn hit(&self, o: Vec3, d: Vec3, ground: bool, ground_color: Vec3) -> Option<Hit> {
        let mut best = self.trace_tri(o, d, f32::INFINITY).map(|(i, t, u, v)| {
            let tr = &self.tris[i];
            let mut n = (tr.na * (1.0 - u - v) + tr.nb * u + tr.nc * v).normalize_or_zero();
            let gn0 = tr.e1.cross(tr.e2).normalize_or_zero();
            let back = gn0.dot(d) > 0.0;
            // facing the viewer
            let gn = if back { -gn0 } else { gn0 };
            if back {
                n = -n;
            }
            if n.dot(gn) <= 0.0 {
                n = gn;
            }
            Hit { t, n, color: self.colors[tr.mesh as usize], finish: self.finishes[tr.mesh as usize], ground: false, mesh: tr.mesh as usize }
        });
        if ground && d.z < -1e-6 {
            let t = (self.ground_z - o.z) / d.z;
            let p = o + d * t;
            let far = self.extent * 40.0;
            if t > 0.0 && best.as_ref().is_none_or(|h| t < h.t) && (p.x * p.x + p.y * p.y).sqrt() < far + o.truncate().length() {
                best = Some(Hit { t, n: Vec3::Z, color: ground_color, finish: Finish::MATTE, ground: true, mesh: 0 });
            }
        }
        best
    }

    /// Where a place on a surface was when it was made, and its normal there.
    fn home(&self, h: &Hit, p: Vec3) -> (Vec3, Vec3) {
        let to = &self.homes[h.mesh];
        // square to the surface it stays with the inverse, turned over, of what moves the surface
        let [a, b, c] = to.matrix3.to_cols_array_2d().map(Vec3::from);
        let n = b.cross(c) * h.n.x + c.cross(a) * h.n.y + a.cross(b) * h.n.z;
        (to.transform_point3(p), (n * a.dot(b.cross(c)).signum()).normalize_or(h.n))
    }

    /// Puts the pictures at `p` over a hit's colour. Those that are laid on are paint, neither
    /// metal nor clear.
    fn lay(&self, h: &mut Hit, p: Vec3) {
        if h.ground {
            return;
        }
        if self.covers[h.mesh].is_none() && self.layers[h.mesh].is_empty() {
            return;
        }
        let (p, n) = self.home(h, p);
        if let Some(l) = &self.covers[h.mesh] {
            let c = l.colour(p, n);
            h.color = c.truncate() + h.color * (1.0 - c.w);
        }
        for l in &self.layers[h.mesh] {
            let c = l.colour(p);
            let rest = 1.0 - c.w;
            h.color = c.truncate() + h.color * rest;
            h.finish.metal *= rest;
            h.finish.transmission *= rest;
        }
    }
}

/// The most surfaces of clear bodies light goes through.
const CLEAR: u32 = 64;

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

/// What the lights besides the sun give at `p`, each from a point of its disc.
fn lamp_light(sc: &Scene, s: &Settings, p: Vec3, n: Vec3, eps: f32, r: &mut Rng) -> Vec3 {
    let mut sum = Vec3::ZERO;
    for l in lamps(s, sc.centre, sc.extent) {
        let (t, b) = basis(l.seen(p).0);
        let (rad, phi) = (l.radius * r.next().sqrt(), std::f32::consts::TAU * r.next());
        let (d, far, light) = Lamp { at: l.at + t * (rad * phi.cos()) + b * (rad * phi.sin()), ..l }.seen(p);
        let ndl = n.dot(d);
        if ndl > 0.0 {
            sum += sc.transmittance(p, d, eps, far) * light * ndl;
        }
    }
    sum
}

/// A direction around `r` spread by roughness (a cosine-power lobe).
fn glossy_dir(r: Vec3, n: Vec3, rough: f32, rng: &mut Rng) -> Vec3 {
    if rough < 0.01 {
        return r;
    }
    let e = 2.0 / (rough * rough).max(1e-4) - 2.0;
    let (u1, u2) = (rng.next(), rng.next());
    let cos_t = u1.powf(1.0 / (e + 1.0));
    let sin_t = (1.0 - cos_t * cos_t).max(0.0).sqrt();
    let phi = std::f32::consts::TAU * u2;
    let (t, b) = basis(r);
    let d = (t * (sin_t * phi.cos()) + b * (sin_t * phi.sin()) + r * cos_t).normalize();
    if d.dot(n) <= 0.0 { r } else { d }
}

/// Light arriving along a camera ray; `None` where a backdrop is set and the ray misses
/// everything (the backdrop is drawn as its own colour, not lit or tone mapped).
fn shade(sc: &Scene, s: &Settings, o: Vec3, d: Vec3, r: &mut Rng) -> Option<Vec3> {
    if s.background.is_some() && sc.hit(o, d, s.ground, s.ground_color).is_none() {
        return None;
    }
    Some(radiance(sc, s, o, d, r, 0, 0))
}

/// `depth` counts reflections, `clear` the surfaces of clear bodies gone straight through.
fn radiance(sc: &Scene, s: &Settings, o: Vec3, d: Vec3, r: &mut Rng, depth: u32, clear: u32) -> Vec3 {
    let Some(mut h) = sc.hit(o, d, s.ground, s.ground_color) else {
        return match s.background {
            // the backdrop through clear bodies
            Some(b) if depth == 0 => untone(b) / s.exposure.max(1e-6),
            _ => sky(s, d),
        };
    };
    let p = o + d * h.t;
    if h.finish.pattern != Pattern::None {
        let (at, n) = sc.home(&h, p);
        (h.color, h.finish.roughness) = pattern_shade(h.finish.pattern, at, n, h.color, h.finish.roughness, sc.extent);
    }
    sc.lay(&mut h, p);
    let eps = sc.eps;
    let po = p + h.n * eps;
    let f = h.finish;
    let deep = depth >= 3;
    // sun, through any clear bodies on the way
    let l = sun_sample(s, r);
    let ndl = h.n.dot(l).max(0.0);
    let sun = if ndl > 0.0 { sc.transmittance(po, l, eps, f32::INFINITY) * (ndl * s.sun_strength) } else { Vec3::ZERO };
    // diffuse: sky and one bounce (only from the first hit, to keep it quick)
    let mut diffuse_w = (1.0 - f.metal) * (1.0 - f.transmission);
    // the little that a clear body scatters, by chance behind the first few: it costs as much as a lot
    if f.transmission > 0.0 && depth + clear >= 3 && diffuse_w > 0.0 {
        let p = diffuse_w.max(0.1);
        diffuse_w = if r.next() < p { diffuse_w / p } else { 0.0 };
    }
    let mut c = Vec3::ZERO;
    if diffuse_w > 0.0 {
        let indirect = if deep {
            Vec3::splat(0.25)
        } else {
            let bd = cosine_dir(h.n, r);
            match sc.hit(po, bd, s.ground, s.ground_color) {
                None => sky(s, bd),
                Some(mut h2) => {
                    let on = po + bd * h2.t;
                    sc.lay(&mut h2, on);
                    let p2 = on + h2.n * eps;
                    let l2 = sun_sample(s, r);
                    let lit = if h2.n.dot(l2) > 0.0 { sc.transmittance(p2, l2, eps, f32::INFINITY) * (h2.n.dot(l2) * s.sun_strength) } else { Vec3::ZERO };
                    let lit = lit + lamp_light(sc, s, p2, h2.n, eps, r);
                    h2.color * (lit + Vec3::splat(0.25)) * 0.8
                }
            }
        };
        c += h.color * (sun + lamp_light(sc, s, po, h.n, eps, r) + indirect) * diffuse_w;
    }
    if h.ground {
        if s.ground_reflection > 0.0 && !deep {
            // a polished floor: a Fresnel-weighted mirror image over the shadowed ground
            let cos = (-d).dot(h.n).clamp(0.0, 1.0);
            let k = s.ground_reflection.clamp(0.0, 1.0);
            let fres = k * (0.04 + 0.96 * (1.0 - cos).powi(5)).max(0.35 * k);
            let rd = d - h.n * 2.0 * d.dot(h.n);
            let refl = radiance(sc, s, po, rd, r, depth + 1, clear);
            return c * (1.0 - fres) + refl * fres;
        }
        return c;
    }
    // reflection: Schlick Fresnel, coloured for metal, blurred by roughness
    let cos = (-d).dot(h.n).clamp(0.0, 1.0);
    let f0 = Vec3::splat(0.04).lerp(h.color, f.metal);
    let fres = f0 + (Vec3::ONE - f0) * (1.0 - cos).powi(5);
    let rd = d - h.n * 2.0 * d.dot(h.n);
    let gd = glossy_dir(rd, h.n, f.roughness, r);
    // through several clear surfaces either what is mirrored or what is behind, by chance, as both
    // at each of them would take for ever
    let (mirrored, behind) = if f.transmission > 0.0 && depth + clear >= 3 {
        let p = (fres.element_sum() / 3.0).clamp(0.05, 0.95);
        if r.next() < p { (1.0 / p, 0.0) } else { (0.0, 1.0 / (1.0 - p)) }
    } else {
        (1.0, 1.0)
    };
    let refl = if mirrored == 0.0 { Vec3::ZERO } else if deep { sky(s, gd) * 0.5 } else { radiance(sc, s, po, gd, r, depth + 1, clear) } * mirrored;
    // the sun's own highlight, wider when rough
    let shin = 2.0 / (f.roughness * f.roughness).max(2e-3);
    let hl = (rd.dot(s.sun).max(0.0)).powf(shin) * (shin + 2.0) / 8.0 * sun.max_element().min(s.sun_strength) * 0.25;
    let mut shine = Vec3::splat(hl);
    for l in lamps(s, sc.centre, sc.extent) {
        let (to, far, light) = l.seen(po);
        let hl = rd.dot(to).max(0.0).powf(shin) * (shin + 2.0) / 8.0 * 0.25;
        if hl > 1e-4 {
            shine += light * hl * sc.transmittance(po, to, eps, far);
        }
    }
    let spec = (refl + shine) * fres;
    // clear bodies: what lies behind, tinted, where the light is not reflected
    if f.transmission > 0.0 {
        let through = if behind == 0.0 { Vec3::ZERO } else if clear >= CLEAR { sky(s, d) } else { radiance(sc, s, p - h.n * eps, d, r, depth, clear + 1) } * behind;
        let tint = h.color.lerp(Vec3::ONE, 0.5);
        c += through * tint * f.transmission * (Vec3::ONE - fres);
        return c + spec;
    }
    c * (Vec3::ONE - fres * (1.0 - f.metal)) + spec
}

/// A camera ray through a thin lens of radius `r` focused at `focus` along `fwd` (a pinhole
/// when `r` is 0).
fn lens_ray(eye: Vec3, fwd: Vec3, right: Vec3, up: Vec3, d: Vec3, focus: f32, r: f32, rng: &mut Rng) -> (Vec3, Vec3) {
    if r <= 0.0 {
        return (eye, d);
    }
    let target = eye + d * (focus / d.dot(fwd));
    let (u1, u2) = (rng.next(), rng.next());
    let rr = r * u1.sqrt();
    let phi = std::f32::consts::TAU * u2;
    let o = eye + right * (rr * phi.cos()) + up * (rr * phi.sin());
    (o, (target - o).normalize())
}

fn tonemap(c: Vec3) -> [u8; 3] {
    // ACES fit (Narkowicz), then sRGB gamma
    let f = |x: f32| {
        let x = x * 0.8;
        ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
    };
    [c.x, c.y, c.z].map(|v| (f(v).powf(1.0 / 2.2) * 255.0 + 0.5) as u8)
}

/// The light that [`tonemap`] shows as this display colour.
fn untone(c: Vec3) -> Vec3 {
    let f = |v: f32| {
        let y = v.clamp(0.0, 1.0).powf(2.2);
        // y = x (2.51 x + 0.03) / (x (2.43 x + 0.59) + 0.14) solved for x
        let (a, b, c) = (2.51 - 2.43 * y, 0.03 - 0.59 * y, -0.14 * y);
        (-b + (b * b - 4.0 * a * c).sqrt()) / (2.0 * a) / 0.8
    };
    Vec3::new(f(c.x), f(c.y), f(c.z))
}

/// Renders the meshes. `progress`, when given, counts finished rows (for a progress bar).
pub fn render(meshes: &[Mesh], cam: &Camera, s: &Settings, progress: Option<&AtomicUsize>) -> Image {
    let sc = Scene::new(meshes);
    render_scene(&sc, cam, s, progress)
}

pub fn render_scene(sc: &Scene, cam: &Camera, s: &Settings, progress: Option<&AtomicUsize>) -> Image {
    let mut t = Tally::new(s);
    t.add(sc, cam, s, s.samples.clamp(1, u32::MAX as usize) as u32, progress, None);
    t.image(s)
}

/// The light gathered so far for every pixel of a picture.
struct Tally {
    width: usize,
    height: usize,
    /// The sum of what hit something, and how many samples missed everything.
    sum: Vec<(Vec3, u32)>,
    samples: u32,
}

impl Tally {
    fn new(s: &Settings) -> Tally {
        let (width, height) = (s.width.max(1), s.height.max(1));
        Tally { width, height, sum: vec![(Vec3::ZERO, 0); width * height], samples: 0 }
    }

    /// Adds `n` samples to every pixel; `false` when it was stopped before the end, and the
    /// tally is of no use any more.
    fn add(&mut self, sc: &Scene, cam: &Camera, s: &Settings, n: u32, progress: Option<&AtomicUsize>, stop: Option<&AtomicBool>) -> bool {
        let (w, h) = (self.width, self.height);
        let fwd = (cam.target - cam.eye).normalize();
        let right = fwd.cross(cam.up).normalize_or(Vec3::X);
        let up = right.cross(fwd);
        let start = cam.start(fwd, sc.all.0, sc.all.1);
        let aspect = w as f32 / h as f32;
        let half_h = match cam.ortho_half_height {
            Some(hh) => hh,
            None => (cam.fov_y / 2.0).tan(),
        };
        let focus = s.focus_distance.unwrap_or((cam.target - cam.eye).length()).max(1e-6);
        let lens_r = s.depth_of_field.max(0.0) * focus;
        let threads = s.threads.clamp(1, 64);
        let mut buckets: Vec<Vec<(usize, &mut [(Vec3, u32)])>> = (0..threads).map(|_| vec![]).collect();
        for (y, row) in self.sum.chunks_mut(w).enumerate() {
            buckets[y % threads].push((y, row));
        }
        // each round of samples has random numbers of its own
        let round = u64::from(self.samples).wrapping_mul(0xD6E8_FEB8_6659_FD93);
        let stopped = || stop.is_some_and(|s| s.load(Ordering::Relaxed));
        std::thread::scope(|scope| {
            for bucket in buckets {
                scope.spawn(move || {
                    for (y, row) in bucket {
                        if stopped() {
                            return;
                        }
                        for (x, (acc, misses)) in row.iter_mut().enumerate() {
                            let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ (((y as u64) << 32 | x as u64) ^ round).wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
                            for k in 0..n {
                                // jittered within the pixel (stratified along a short sequence)
                                let jx = (k as f32 + rng.next()) / n as f32;
                                let jy = rng.next();
                                let sx = ((x as f32 + jx) / w as f32 * 2.0 - 1.0) * aspect * half_h;
                                let sy = (1.0 - (y as f32 + jy) / h as f32 * 2.0) * half_h;
                                let (o, d) = match cam.ortho_half_height {
                                    Some(_) => (start + right * sx + up * sy, fwd),
                                    None => lens_ray(cam.eye, fwd, right, up, (fwd + right * sx + up * sy).normalize(), focus, lens_r, &mut rng),
                                };
                                match shade(sc, s, o, d, &mut rng) {
                                    Some(c) => *acc += c,
                                    None => *misses += 1,
                                }
                            }
                        }
                        if let Some(p) = progress {
                            p.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                });
            }
        });
        self.samples += n;
        !stopped()
    }

    fn image(&self, s: &Settings) -> Image {
        let n = self.samples.max(1);
        let bg = s.background.map(|b| [b.x, b.y, b.z].map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)).unwrap_or([0; 3]);
        let pixel = |(acc, misses): &(Vec3, u32)| {
            let hits = n - misses;
            let lit = if hits > 0 { tonemap(*acc / hits as f32 * s.exposure) } else { [0; 3] };
            // edge pixels blend the lit model with the backdrop, in display space
            let f = *misses as f32 / n as f32;
            let c: [u8; 3] = std::array::from_fn(|i| (lit[i] as f32 * (1.0 - f) + bg[i] as f32 * f + 0.5) as u8);
            [c[0], c[1], c[2], 255]
        };
        Image { width: self.width, height: self.height, rgba: self.sum.iter().flat_map(pixel).collect() }
    }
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
        Mesh { positions, indices, color: [0.7, 0.72, 0.78], finish: Finish::default(), cover: None, layers: vec![], place: Affine3A::IDENTITY }
    }

    /// One device for all tests: see [`gpu::headless_device`].
    fn device() -> Result<(wgpu::Device, wgpu::Queue, String), String> {
        static ONE: std::sync::OnceLock<Result<(wgpu::Device, wgpu::Queue, String), String>> = std::sync::OnceLock::new();
        ONE.get_or_init(gpu::headless_device).clone()
    }

    /// The mean colour of the picture's middle, on each tracer there is.
    fn middle(sc: &Scene, cam: &Camera, s: &Settings) -> Vec<[f32; 3]> {
        let mut all = vec![render_scene(sc, cam, s, None)];
        if let Ok((d, q, _)) = device() {
            all.push(gpu::render_gpu(&d, &q, sc, cam, s).unwrap());
        }
        let near = |im: &Image, c: usize| (25..35).flat_map(|y| (25..35).map(move |x| (x, y))).map(|(x, y)| im.pixel(x, y)[c] as f32).sum::<f32>() / 100.0;
        all.iter().map(|im| [0, 1, 2].map(|c| near(im, c))).collect()
    }

    fn on_magenta() -> Settings {
        Settings { width: 60, height: 60, samples: 64, ground: false, background: Some(Vec3::new(1.0, 0.0, 1.0)), ..Default::default() }
    }

    /// 20 x 20, a little thick, at a height: clear, or matte.
    fn slab(z: f32, clear: bool) -> Mesh {
        let mut m = cube(Vec3::ZERO, 2.0);
        m.positions.iter_mut().for_each(|p| *p = [p[0] * 10.0, p[1] * 10.0, z + p[2] * 0.2]);
        (m.color, m.finish) = ([1.0; 3], if clear { Finish::clear(1.0) } else { Finish::MATTE });
        m
    }

    const ABOVE: Camera = Camera { eye: Vec3::new(0.0, 0.0, 60.0), target: Vec3::ZERO, up: Vec3::Y, fov_y: 0.2, ortho_half_height: None };

    /// The weave goes on the same on both sides of the origin: it repeats every two cells of 3 mm.
    #[test]
    fn carbon_is_the_same_left_of_the_origin() {
        let at = |x: f32, y: f32| pattern_shade(Pattern::Carbon, Vec3::new(x, y, 0.0), Vec3::Z, Vec3::splat(0.5), 0.3, 10.0);
        for (x, y) in [(1.5, 1.0), (4.5, 1.0), (0.5, 5.0), (5.5, 2.5)] {
            let (a, b) = (at(x, y), at(x - 12.0, y - 6.0));
            assert!((a.0 - b.0).length() < 1e-4 && (a.1 - b.1).abs() < 1e-4 && b.0.min_element() > 0.0, "{x} {y}: {a:?} {b:?}");
        }
    }

    #[test]
    fn an_upright_picture_shows_the_whole_model() {
        let mut long = cube(Vec3::ZERO, 2.0);
        long.positions.iter_mut().for_each(|p| p[0] *= 50.0);
        let s = Settings { width: 40, height: 80, samples: 8, ..on_magenta() };
        let m = [long];
        for ortho in [None, Some(60.0)] {
            let cam = Camera { ortho_half_height: ortho, ..Camera::fit(&m, -90.0, 0.0) }.for_size(40, 80);
            let im = render(&m, &cam, &s, None);
            let seen = |x: usize| (0..80).any(|y| im.pixel(x, y) != [255, 0, 255, 255]);
            assert!(!seen(0) && !seen(39) && seen(4) && seen(35), "{ortho:?}");
        }
    }

    /// Four clear plates have eight surfaces: a lid beyond them still keeps the light away.
    #[test]
    fn nothing_shines_through_a_lid_behind_many_clear_plates() {
        for clear in [3, 4, 9] {
            let mut m: Vec<Mesh> = (0..clear).map(|k| slab(5.0 + k as f32, true)).collect();
            let through = |m: &[Mesh]| Scene::new(m).transmittance(Vec3::ZERO, Vec3::Z, 1e-3, f32::INFINITY);
            assert!((through(&m) - Vec3::ONE).length() < 1e-4, "{clear}");
            m.push(slab(20.0, false));
            assert_eq!(through(&m), Vec3::ZERO, "{clear}");
        }
    }

    /// Red stays red behind clear plates, and so does a backdrop, on both tracers.
    #[test]
    fn what_is_behind_clear_bodies_is_seen() {
        let mut red = slab(0.0, false);
        red.color = [0.8, 0.02, 0.02];
        for clear in [1, 2, 3, 6] {
            let mut m: Vec<Mesh> = (0..clear).map(|k| slab(5.0 + k as f32, true)).collect();
            for [r, g, b] in middle(&Scene::new(&m), &ABOVE, &on_magenta()) {
                assert!(r > 200.0 && b > 200.0 && g < 170.0, "backdrop behind {clear}: {r} {g} {b}");
            }
            m.push(red.clone());
            let all = middle(&Scene::new(&m), &ABOVE, &on_magenta());
            println!("red behind {clear}: {all:?}");
            for [r, g, b] in all {
                assert!(r > 180.0 && r > g + 50.0 && r > b + 50.0, "red behind {clear}: {r} {g} {b}");
            }
        }
        // a backdrop's light is shown as the backdrop's colour
        for c in [[0u8, 0, 0], [255, 0, 255], [30, 128, 200]] {
            let back = tonemap(untone(Vec3::from(c.map(|v| v as f32 / 255.0))));
            assert!((0..3).all(|i| back[i].abs_diff(c[i]) <= 1), "{c:?} {back:?}");
        }
    }

    /// Where a place is in a picture, by hand: 100 away with half a height of 50 there, 200 pixels
    /// high, 1 is 2 pixels; nearer it is more, in parallel it is not. And what hides it.
    #[test]
    fn places_are_found_in_a_picture() {
        let cam = Camera { eye: Vec3::new(0.0, -100.0, 0.0), target: Vec3::ZERO, up: Vec3::Z, fov_y: 2.0 * 0.5f32.atan(), ortho_half_height: None };
        let near = |a: Option<glam::Vec2>, x: f32, y: f32| assert!(a.unwrap().distance(glam::Vec2::new(x, y)) < 1e-3, "{a:?} {x} {y}");
        near(cam.project(Vec3::new(10.0, 0.0, 5.0), 300, 200), 170.0, 90.0);
        near(cam.project(Vec3::new(10.0, -50.0, 5.0), 300, 200), 190.0, 80.0);
        assert!(cam.project(Vec3::new(0.0, -101.0, 0.0), 300, 200).is_none());
        let flat = Camera { ortho_half_height: Some(50.0), ..cam };
        near(flat.project(Vec3::new(10.0, -50.0, 5.0), 300, 200), 170.0, 90.0);
        // a cube of 10 round the middle: its front is seen, its back is not, nor what is behind it
        let sc = Scene::new(&[cube(Vec3::ZERO, 10.0)]);
        for c in [cam, flat] {
            assert!(!sc.covers(&c, Vec3::new(1.0, -5.0, 1.0)) && sc.covers(&c, Vec3::new(1.0, 5.0, 1.0)) && sc.covers(&c, Vec3::new(0.0, 60.0, 0.0)));
            assert!(!sc.covers(&c, Vec3::new(20.0, 5.0, 0.0)) && !sc.covers(&c, Vec3::new(0.0, -20.0, 0.0)));
        }
    }

    /// A parallel view shows the same from however near.
    #[test]
    fn a_parallel_view_cuts_nothing_off() {
        let sc = Scene::new(&[cube(Vec3::ZERO, 10.0)]);
        let from = |d: f32| middle(&sc, &Camera { eye: Vec3::new(0.0, -d, 0.0), target: Vec3::ZERO, up: Vec3::Z, fov_y: 0.5, ortho_half_height: Some(8.0) }, &on_magenta());
        for (a, b) in from(40.0).into_iter().zip(from(3.0)) {
            assert!((0..3).all(|c| (a[c] - b[c]).abs() < 2.0), "{a:?} {b:?}");
        }
    }

    /// A part does not shade itself for being far from the origin.
    #[test]
    fn far_from_the_origin_a_part_looks_the_same() {
        let turn = glam::Quat::from_rotation_z(0.4) * glam::Quat::from_rotation_x(0.3);
        let at = |far: f32| {
            let mut m = [cube(Vec3::ZERO, 10.0)];
            m[0].positions.iter_mut().for_each(|p| *p = (turn * Vec3::from(*p) + Vec3::splat(far)).to_array());
            middle(&Scene::new(&m), &Camera::fit(&m, -100.0, 20.0), &on_magenta())
        };
        for (a, b) in at(0.0).into_iter().zip(at(10_000.0)) {
            assert!((0..3).all(|c| (a[c] - b[c]).abs() < 3.0), "{a:?} {b:?}");
        }
    }

    /// 4000 x 3000 takes more than the 128 MB a buffer has at the least: it is made or refused.
    #[test]
    fn a_large_picture_is_made_or_refused() {
        let Ok((d, q, _)) = device() else { return };
        let sc = Scene::new(&[cube(Vec3::ZERO, 2.0)]);
        let large = gpu::GpuTracer::new(&d, &q, &sc, 4000, 3000).map(|_| ());
        assert_eq!(large.is_ok(), 4000 * 3000 * 16 <= d.limits().max_storage_buffer_binding_size as u64, "{large:?}");
    }

    /// A light on an empty floor, on both tracers, against the square of the distance and the
    /// slant worked out by hand; then a block under the light, and one behind it.
    #[test]
    fn a_light_falls_off_with_the_square_of_the_distance() {
        // the block is 2 wide, its diagonal 2√3 and its middle at the origin
        let extent = 12f32.sqrt();
        let light = Light { azimuth: 0.0, elevation: 90.0, distance: 10.0 / extent, radius: 0.0, color: Vec3::new(1.0, 0.5, 0.25), strength: 2.0 };
        let grey = Vec3::splat(0.4);
        let s = Settings {
            lights: [Some(light), None, None, None],
            width: 65,
            height: 65,
            samples: 16,
            sun_strength: 0.0,
            sky_top: Vec3::ZERO,
            sky_horizon: Vec3::ZERO,
            ground_color: grey,
            ..Default::default()
        };
        // straight down, 32.5 to the edge: a pixel is 1 wide, the middle one at 0
        let cam = Camera { eye: Vec3::new(0.0, 0.0, 30.0), target: Vec3::ZERO, up: Vec3::Y, fov_y: 0.5, ortho_half_height: Some(32.5) };
        let gpu = device();
        let render = |sc: &Scene, s: &Settings| -> Vec<Image> {
            let mut all = vec![render_scene(sc, &cam, s, None)];
            if let Ok((d, q, _)) = &gpu {
                all.push(gpu::render_gpu(d, q, sc, &cam, s).unwrap());
            }
            all
        };
        let block = Scene::new(&[cube(Vec3::ZERO, 2.0)]);
        // the floor is 1 below the middle, so 11 below the light
        let floor = |x: f32, s: &Settings| {
            let d2 = x * x + 121.0;
            tonemap(grey * light.color * light.strength * 100.0 / d2 * (11.0 / d2.sqrt()) * s.exposure)
        };
        let close = |a: [u8; 4], b: [u8; 3], what: &str| assert!((0..3).all(|i| (a[i] as i32 - b[i] as i32).abs() <= 3), "{what}: {a:?} {b:?}");
        for im in render(&block, &s) {
            for x in [5usize, 11, 20] {
                close(im.pixel(32 + x, 32), floor(x as f32, &s), "beside the block");
                close(im.pixel(32, 32 - x), floor(x as f32, &s), "above it in the picture");
            }
        }
        // twice as far: half the slant's height and a quarter of the light are in the numbers
        // above; here a wide plate over the floor keeps the light off, and one over the light
        // does not
        let plate = |z: f32| {
            let mut m = cube(Vec3::ZERO, 2.0);
            m.positions.iter_mut().for_each(|p| *p = [p[0] * 4.0, p[1] * 4.0, p[2] * 0.1 + z]);
            m
        };
        for (z, dark) in [(5.0, true), (15.0, false)] {
            // seen from under the plate, so that it does not hide the floor
            let mut sc = Scene::new(&[plate(z)]);
            (sc.centre, sc.extent, sc.ground_z, sc.all) = (Vec3::ZERO, extent, -1.0, (Vec3::ZERO, extent));
            let cam = Camera { eye: Vec3::new(0.0, 0.0, 3.0), ..cam };
            let mut all = vec![render_scene(&sc, &cam, &s, None)];
            if let Ok((d, q, _)) = &gpu {
                all.push(gpu::render_gpu(d, q, &sc, &cam, &s).unwrap());
            }
            for im in all {
                // light comes back from the plate's underside only where the floor is lit
                let p = im.pixel(34, 32);
                if dark { assert!(p[0] <= 25, "in the shadow: {p:?}") } else { assert!(p[0] as i32 >= floor(2.0, &s)[0] as i32 - 3, "{p:?}") }
            }
        }
        assert_eq!(Light::parse("30, 35,1.5,0.2,1"), Some(Light::default()));
        assert_eq!(Light::parse("0,90,2,0,3,#ff0000").map(|l| l.color), Some(Vec3::X));
        for bad in ["", "1,2,3,4", "30,35,0,0,1", "30,35,1,2,1", "30,35,1.5,0.2,-1", "30,35,1.5,0.2,1,red", "30,35,1.5,0.2,1,ffffff,1", "nan,35,1.5,0.2,1"] {
            assert_eq!(Light::parse(bad), None, "{bad}");
        }
        // no light, or one that makes no sense, changes nothing
        let none = Settings { lights: [None; LIGHTS], ..s };
        let odd = Settings { lights: [Some(Light { distance: f32::NAN, ..light }), Some(Light { radius: 9.0, distance: 1.0, ..light }), None, None], ..s };
        assert_eq!(render(&block, &none), render(&block, &odd));
        assert!(render(&block, &none).iter().all(|i| i.pixel(43, 32)[..3] == [0, 0, 0]));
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
    fn clear_bodies_let_light_through_and_metal_tints_reflections() {
        // a slab above the ground, lit from straight above: its shadow is dark when opaque
        // and much lighter when it is glass
        let slab = |finish| {
            let mut m = cube(Vec3::new(0.0, 0.0, 30.0), 10.0);
            m.finish = finish;
            m
        };
        let floor = cube(Vec3::new(20.0, 20.0, -0.5), 1.0); // keeps the ground plane at z = -1
        let cam = Camera { eye: Vec3::new(0.0, 0.0, 300.0), target: Vec3::ZERO, up: Vec3::Y, fov_y: 0.25, ortho_half_height: None };
        let s = Settings { width: 64, height: 64, samples: 8, sun: Vec3::Z, sun_radius: 0.01, threads: 4, ..Default::default() };
        // light reaching the ground straight under the slab, seen from the side
        let under = |finish| {
            let sc = Scene::new(&[slab(finish), floor.clone()]);
            let o = Vec3::new(-100.0, 1.0, 20.0);
            let d = (Vec3::new(1.0, 1.0, -1.0) - o).normalize();
            let mut rng = Rng(77);
            (0..400).map(|_| shade(&sc, &s, o, d, &mut rng).unwrap()).sum::<Vec3>() / 400.0
        };
        let (glass, opaque) = (under(Finish::clear(0.95)), under(Finish::default()));
        assert!(glass.length() > opaque.length() * 1.5, "glass {glass} opaque {opaque}");
        // a gold mirror seen from above reflects a yellow sky; plastic of the same colour does
        // not tint its reflection
        let mut gold = cube(Vec3::ZERO, 40.0);
        gold.color = [1.0, 0.75, 0.2];
        gold.finish = Finish::metal(0.02);
        // the sun off to one side, so the mirror shows sky rather than the sun itself
        let side_sun = Settings { sun: Vec3::new(1.0, 0.0, 1.0).normalize(), ..s };
        let top = render(&[gold], &cam, &side_sun, None);
        let c = top.pixel(32, 32);
        assert!(c[0] as i32 > c[2] as i32 + 30, "gold reflects warm: {c:?}");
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

    #[test]
    fn environments_backdrop_exposure_reflections_and_turntable() {
        let meshes = vec![cube(Vec3::new(0.0, 0.0, 5.0), 10.0)];
        let cam = Camera::fit(&meshes, -55.0, 20.0);
        let base = Settings { width: 48, height: 32, samples: 4, threads: 4, ..Default::default() };
        let mean = |img: &Image| img.rgba.chunks(4).map(|p| p[0] as f64 + p[1] as f64 + p[2] as f64).sum::<f64>() / (img.width * img.height) as f64;
        // every environment is named, unit-sunned and renders; dark sky is darker than overcast
        let mut means = vec![];
        for e in ENVIRONMENTS {
            assert_eq!(Environment::named(&e.name.to_uppercase()), Some(e));
            assert!((e.sun_dir().length() - 1.0).abs() < 1e-5 && e.sun_dir().z > 0.0, "{}", e.name);
            means.push((e.name, mean(&render(&meshes, &cam, &base.clone().with_environment(&e), None))));
        }
        let m = |n: &str| means.iter().find(|x| x.0 == n).unwrap().1;
        assert!(m("Dark sky") < m("Overcast") * 0.75 && m("Sharp highlights") < m("Studio"), "{means:?}");
        assert_eq!(Settings::default().with_environment(&ENVIRONMENTS[0]).sun_strength, Settings::default().sun_strength);
        // a backdrop fills the corners exactly, with the ground off
        let bg = Settings { ground: false, background: Some(Vec3::new(1.0, 0.0, 1.0)), ..base.clone() };
        let img = render(&meshes, &cam, &bg, None);
        assert_eq!(img.pixel(0, 0), [255, 0, 255, 255]);
        assert_ne!(img.pixel(24, 16), [255, 0, 255, 255], "the model is lit, not backdrop");
        // exposure brightens
        let bright = Settings { exposure: 2.0, ..base.clone() };
        assert!(mean(&render(&meshes, &cam, &bright, None)) > mean(&render(&meshes, &cam, &base, None)) * 1.1);
        // a polished floor mirrors a red cube: the ground just in front of it turns red
        let mut red = cube(Vec3::new(0.0, 0.0, 5.0), 10.0);
        red.color = [0.9, 0.05, 0.05];
        let low = Camera { eye: Vec3::new(-60.0, 0.0, 3.0), target: Vec3::new(0.0, 0.0, 0.0), up: Vec3::Z, fov_y: 0.5, ortho_half_height: None };
        let plain = Settings { width: 64, height: 48, samples: 16, threads: 4, ..Default::default() };
        let polished = Settings { ground_reflection: 0.9, ..plain.clone() };
        let (a, b) = (render(&[red.clone()], &low, &plain, None), render(&[red], &low, &polished, None));
        let redness = |img: &Image| {
            // the band of floor just below the cube's base, in the middle of the frame
            (img.height * 3 / 4..img.height).map(|y| { let p = img.pixel(32, y); p[0] as f64 - p[2] as f64 }).sum::<f64>()
        };
        assert!(redness(&b) > redness(&a) + 50.0, "{} vs {}", redness(&b), redness(&a));
        // a turntable frame keeps distance and height, and four quarter turns come home
        let c4 = (0..4).fold(cam.clone(), |c, _| c.orbited(std::f32::consts::FRAC_PI_2));
        assert!((c4.eye - cam.eye).length() < 1e-3);
        let c1 = cam.orbited(std::f32::consts::FRAC_PI_2);
        assert!(((c1.eye - c1.target).length() - (cam.eye - cam.target).length()).abs() < 1e-3 && (c1.eye.z - cam.eye.z).abs() < 1e-4);
        assert!((c1.eye - cam.eye).length() > 1.0);
    }

    /// The GPU tracer against the CPU one on the same lit cube: both see the model in the
    /// same place, the shadow on the ground, similar brightness, an exact backdrop; more
    /// samples settle the noise. Skipped (with a note) where there is no GPU adapter.
    #[test]
    fn gpu_matches_cpu_and_converges() {
        let Ok((dev, q, name)) = device() else {
            eprintln!("no GPU adapter: GPU render test skipped");
            return;
        };
        eprintln!("GPU: {name}");
        let meshes = vec![cube(Vec3::new(0.0, 0.0, 5.0), 10.0)];
        let sc = Scene::new(&meshes);
        let cam = Camera::fit(&meshes, -60.0, 30.0);
        let s = Settings { width: 96, height: 64, samples: 64, ..Default::default() };
        let g = gpu::render_gpu(&dev, &q, &sc, &cam, &s).unwrap();
        let c = render_scene(&sc, &cam, &s, None);
        if let Ok(dir) = std::env::var("CONSTRUCT_RENDER_DUMP") {
            let _ = std::fs::write(format!("{dir}/gpu.png"), g.png().unwrap());
            let _ = std::fs::write(format!("{dir}/cpu.png"), c.png().unwrap());
        }
        let lum = |im: &Image, x: usize, y: usize| {
            let p = im.pixel(x, y);
            (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0
        };
        let mean = |im: &Image| {
            let mut t = 0.0;
            for y in 0..im.height {
                for x in 0..im.width {
                    t += lum(im, x, y);
                }
            }
            t / (im.width * im.height) as f32
        };
        let (mg, mc) = (mean(&g), mean(&c));
        assert!((mg - mc).abs() < 0.2 * mc, "GPU mean {mg} vs CPU {mc}");
        // the same pixels show the model: compare silhouettes against the sky (the sky is the
        // same colour in both), without the ground, whose colour is close to the horizon's
        let s0 = Settings { ground: false, ..s };
        let (g, c) = (gpu::render_gpu(&dev, &q, &sc, &cam, &s0).unwrap(), render_scene(&sc, &cam, &s0, None));
        let sky_px = c.pixel(0, 0);
        assert_eq!(g.pixel(0, 0)[3], 255);
        let differs = |im: &Image, x: usize, y: usize| {
            let p = im.pixel(x, y);
            (0..3).map(|i| (p[i] as i32 - sky_px[i] as i32).abs()).max().unwrap() > 24
        };
        let mut agree = 0;
        for y in 0..s.height {
            for x in 0..s.width {
                agree += (differs(&g, x, y) == differs(&c, x, y)) as usize;
            }
        }
        assert!(agree as f32 > 0.93 * (s.width * s.height) as f32, "silhouettes agree on {agree} pixels");
        // a backdrop is exact where the rays miss
        let sb = Settings { background: Some(Vec3::new(1.0, 0.0, 0.0)), ground: false, ..s };
        let gb = gpu::render_gpu(&dev, &q, &sc, &cam, &sb).unwrap();
        assert_eq!(&gb.pixel(0, 0)[..3], &[255, 0, 0]);
        // more samples: two renders with different sample counts converge (less noise)
        let noise = |n: usize| {
            let a = gpu::render_gpu(&dev, &q, &sc, &cam, &Settings { samples: n, ..s }).unwrap();
            let b = gpu::render_gpu(&dev, &q, &sc, &cam, &Settings { samples: 4 * n, ..s }).unwrap();
            let mut d = 0.0;
            for y in 0..s.height {
                for x in 0..s.width {
                    d += (lum(&a, x, y) - lum(&b, x, y)).abs();
                }
            }
            d / (s.width * s.height) as f32
        };
        let (n1, n2) = (noise(2), noise(32));
        assert!(n2 < n1 * 0.6, "noise {n1} -> {n2}");
        // progressive use, as the app drives it: samples add up, a restart starts again from
        // none and shows the new view
        let mut t = gpu::GpuTracer::new(&dev, &q, &sc, 48, 32).unwrap();
        t.restart(&cam, &s).unwrap();
        let fired = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let f2 = fired.clone();
        t.step(3).unwrap();
        t.step_then(5, move || f2.store(true, std::sync::atomic::Ordering::SeqCst)).unwrap();
        t.wait().unwrap();
        t.poll().unwrap();
        assert!(fired.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(t.samples(), 8);
        let before = t.read().unwrap();
        t.restart(&cam.orbited(std::f32::consts::PI), &s).unwrap();
        assert_eq!(t.samples(), 0);
        t.step(8).unwrap();
        let after = t.read().unwrap();
        assert_ne!(before.rgba, after.rgba);
        assert_eq!((after.width, after.height), (48, 32));
        // depth of field: focused on the cube, a far cube blurs (its edge spreads over more
        // pixels) while the near one stays put; the same on the CPU
        let two = vec![cube(Vec3::new(0.0, 0.0, 5.0), 10.0), cube(Vec3::new(40.0, 120.0, 5.0), 10.0)];
        let sc2 = Scene::new(&two);
        let cam2 = Camera { eye: Vec3::new(0.0, -60.0, 5.0), target: Vec3::new(0.0, 0.0, 5.0), up: Vec3::Z, fov_y: 0.5, ortho_half_height: None };
        let sharp = Settings { width: 96, height: 64, samples: 64, ground: false, background: Some(Vec3::ZERO), ..Default::default() };
        let blur = Settings { depth_of_field: 0.08, ..sharp };
        // grey pixels (partly covered) measure the blur along a row through the far cube's edge
        let soft = |im: &Image| (60..im.width).flat_map(|x| (20..44).map(move |y| (x, y))).filter(|&(x, y)| (25..200).contains(&im.pixel(x, y)[1])).count();
        for (a, b) in [
            (gpu::render_gpu(&dev, &q, &sc2, &cam2, &sharp).unwrap(), gpu::render_gpu(&dev, &q, &sc2, &cam2, &blur).unwrap()),
            (render_scene(&sc2, &cam2, &sharp, None), render_scene(&sc2, &cam2, &blur, None)),
        ] {
            if let Ok(dir) = std::env::var("CONSTRUCT_RENDER_DUMP") {
                let _ = std::fs::write(format!("{dir}/dof_a.png"), a.png().unwrap());
                let _ = std::fs::write(format!("{dir}/dof_b.png"), b.png().unwrap());
            }
            assert!(soft(&b) > 2 * soft(&a) + 4, "blurred edge {} vs sharp {}", soft(&b), soft(&a));
            // the focused cube's centre is the same colour either way
            let (pa, pb) = (a.pixel(48, 40), b.pixel(48, 40));
            assert!((0..3).all(|i| (pa[i] as i32 - pb[i] as i32).abs() < 12), "{pa:?} {pb:?}");
        }
        // patterns: a wood or carbon cube shows far more variation across a face than a plain
        // one, on both tracers
        let spread = |im: &Image| {
            let v: Vec<f32> = (30..66).flat_map(|x| (22..42).map(move |y| (x, y))).map(|(x, y)| lum(im, x, y)).collect();
            let m = v.iter().sum::<f32>() / v.len() as f32;
            (v.iter().map(|a| (a - m) * (a - m)).sum::<f32>() / v.len() as f32).sqrt()
        };
        let face_on = Camera { eye: Vec3::new(0.0, -40.0, 5.0), target: Vec3::new(0.0, 0.0, 5.0), up: Vec3::Z, fov_y: 0.5, ortho_half_height: None };
        let flat = Settings { width: 96, height: 64, samples: 64, ground: false, ..Default::default() };
        for pat in [Pattern::Wood, Pattern::Carbon] {
            let mut plain = cube(Vec3::new(0.0, 0.0, 5.0), 10.0);
            plain.color = [0.55, 0.42, 0.3];
            plain.finish = Finish::MATTE;
            let mut textured = plain.clone();
            textured.finish.pattern = pat;
            let (sp, st) = (Scene::new(&[plain]), Scene::new(&[textured]));
            for (a, b) in [
                (gpu::render_gpu(&dev, &q, &sp, &face_on, &flat).unwrap(), gpu::render_gpu(&dev, &q, &st, &face_on, &flat).unwrap()),
                (render_scene(&sp, &face_on, &flat, None), render_scene(&st, &face_on, &flat, None)),
            ] {
                assert!(spread(&b) > 2.0 * spread(&a) + 3.0, "{pat:?}: {} vs plain {}", spread(&b), spread(&a));
            }
        }
        // the quality presets
        assert_eq!(quality("excellent"), Some(Some(512)));
        assert_eq!(quality("Infinite"), Some(None));
        assert_eq!(quality("ultra"), None);
    }

    /// A picture on a metal cube, on both tracers: one all of a colour looks as a plain cube of
    /// that colour, one of four colours has each in its corner, and beside it nothing changes.
    #[test]
    fn a_picture_lies_on_a_surface_as_paint() {
        use picture::tests::picture;
        let gpu = device().map_err(|e| eprintln!("no GPU adapter: only the CPU was tested: {e}")).ok();
        let cam = Camera { eye: Vec3::new(0.0, -40.0, 0.0), target: Vec3::ZERO, up: Vec3::Z, fov_y: 0.5, ortho_half_height: Some(6.0) };
        let st = Settings { width: 60, height: 60, samples: 64, ground: false, ..Default::default() };
        let place = Place { origin: Vec3::new(0.0, -5.0, 0.0), across: Vec3::X, up: Vec3::Z, out: -Vec3::Y, radius: 0.0 };
        let steel = Finish::metal(0.4);
        let layer = |p: Picture, size: f32| Layer { picture: std::sync::Arc::new(p), place, at: glam::Vec2::ZERO, angle: 0.0, size: glam::Vec2::splat(size), opacity: 1.0 };
        let draw = |finish: Finish, color: [f32; 3], layers: Vec<Layer>, on_gpu: bool| {
            let sc = Scene::new(&[Mesh { color, finish, layers, ..cube(Vec3::ZERO, 10.0) }]);
            match &gpu {
                Some((d, q, _)) if on_gpu => gpu::render_gpu(d, q, &sc, &cam, &st).unwrap(),
                _ => render_scene(&sc, &cam, &st, None),
            }
        };
        for on_gpu in [false, true] {
            let bare = draw(steel, [0.7; 3], vec![], on_gpu);
            // the cube is 50 pixels wide, from 5 to 55
            let red = picture(3, 2, |_, _| [230, 40, 20, 255]);
            let c = [230.0, 40.0, 20.0].map(|v: f32| (v / 255.0).powf(2.2));
            let painted = draw(steel, [0.7; 3], vec![layer(red, 20.0)], on_gpu);
            let plain = draw(Finish { metal: 0.0, ..steel }, c, vec![], on_gpu);
            let most = painted.rgba.iter().zip(&plain.rgba).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(most <= 1, "{most} on the GPU: {on_gpu}");
            assert!(bare.rgba.iter().zip(&plain.rgba).any(|(a, b)| a.abs_diff(*b) > 50));
            // half as wide as the cube: from 17.5 to 42.5
            let four = picture(2, 2, |x, y| [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [0, 0, 0, 0]][x + 2 * y]);
            let im = draw(steel, [0.7; 3], vec![layer(four, 5.0)], on_gpu);
            for (x, y, most) in [(22, 22, 0), (37, 22, 1), (22, 37, 2)] {
                let p = im.pixel(x, y);
                assert!((0..3).all(|i| i == most || i32::from(p[most]) > i32::from(p[i]) + 60), "{x},{y}: {p:?} on the GPU: {on_gpu}");
            }
            // all over it: the metal stays metal, and each colour is where it was worked out
            let red = std::sync::Arc::new(picture(3, 2, |_, _| [230, 40, 20, 255]));
            let cover = |picture| Some(Cover { picture, size: glam::Vec2::splat(10.0), angle: 0.0 });
            let covered = |color: [f32; 3], cover: Option<Cover>| {
                let sc = Scene::new(&[Mesh { color, finish: steel, cover, ..cube(Vec3::ZERO, 10.0) }]);
                match &gpu {
                    Some((d, q, _)) if on_gpu => gpu::render_gpu(d, q, &sc, &cam, &st).unwrap(),
                    _ => render_scene(&sc, &cam, &st, None),
                }
            };
            let (a, b) = (covered([0.7; 3], cover(red)), covered(c, None));
            let most = a.rgba.iter().zip(&b.rgba).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(most <= 1, "{most} on the GPU: {on_gpu}");
            let four = std::sync::Arc::new(picture(2, 2, |x, y| [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [0, 0, 0, 0]][x + 2 * y]));
            let all = covered([0.7; 3], cover(four));
            // to the right of the middle and below it the picture begins at its top left
            for (x, y, most) in [(42, 42, 0), (17, 42, 1), (42, 17, 2)] {
                let p = all.pixel(x, y);
                assert!((0..3).all(|i| i == most || i32::from(p[most]) > i32::from(p[i]) + 60), "{x},{y}: {p:?} on the GPU: {on_gpu}");
            }
            // seen through where the picture is, and untouched beside it
            for (x, y) in [(38, 38), (10, 30), (30, 50), (50, 10), (15, 22)] {
                let (a, b) = (im.pixel(x, y), bare.pixel(x, y));
                assert!((0..3).all(|i| a[i].abs_diff(b[i]) <= 1), "{x},{y}: {a:?} {b:?} on the GPU: {on_gpu}");
            }
        }
    }

    /// A part that is moved and turned, and the camera and the sun with it, gives the picture of
    /// the part at rest: grain, picture and decal go along. And nothing given for the size keeps
    /// ground and grain where they are when another part goes away.
    #[test]
    fn a_part_takes_its_patterns_and_pictures_along() {
        use picture::tests::picture;
        let gpu = device().map_err(|e| eprintln!("no GPU adapter: only the CPU was tested: {e}")).ok();
        let four = std::sync::Arc::new(picture(2, 2, |x, y| [[250, 30, 20, 255], [30, 240, 20, 255], [20, 40, 230, 255], [200, 200, 20, 255]][x + 2 * y]));
        let layer = Layer { picture: four.clone(), place: Place { origin: Vec3::new(5.0, 0.0, 0.0), across: Vec3::Y, up: Vec3::Z, out: Vec3::X, radius: 0.0 }, at: glam::Vec2::ZERO, angle: 0.0, size: glam::Vec2::splat(6.0), opacity: 1.0 };
        let wood = Finish { pattern: Pattern::Wood, ..Finish::MATTE };
        let kinds = [
            Mesh { finish: wood, ..cube(Vec3::ZERO, 10.0) },
            Mesh { finish: Finish { pattern: Pattern::Carbon, ..Finish::MATTE }, layers: vec![layer], ..cube(Vec3::ZERO, 10.0) },
            Mesh { finish: Finish::MATTE, cover: Some(Cover { picture: four, size: glam::Vec2::splat(7.0), angle: 0.3 }), ..cube(Vec3::ZERO, 10.0) },
        ];
        // the sun alone, a point, as the sky does not turn
        let even = Vec3::ZERO;
        let st = Settings { width: 80, height: 60, samples: 16, ground: false, background: Some(Vec3::splat(0.2)), sky_top: even, sky_horizon: even, ground_color: even, sun: Vec3::new(0.7, 0.45, 0.55).normalize(), sun_strength: 2.5, sun_radius: 0.0, ..Default::default() };
        let cam = Camera { eye: Vec3::new(30.0, 16.0, 14.0), target: Vec3::ZERO, up: Vec3::Z, fov_y: 0.5, ortho_half_height: None };
        let turn = glam::Quat::from_axis_angle(Vec3::new(1.0, 2.0, -0.5).normalize(), 2.1);
        // mirrored, too
        for mirror in [1.0, -1.0] {
            let to = Affine3A::from_scale_rotation_translation(Vec3::new(mirror, 1.0, 1.0), turn, Vec3::new(13.0, -40.0, 8.0));
            let (m, v) = (|p: Vec3| to.transform_point3(p), |d: Vec3| to.transform_vector3(d));
            // in the mirrored picture each pixel is sampled at other places: enough of them
            let st = Settings { samples: if mirror > 0.0 { 16 } else { 512 }, ..st };
            let (cam2, st2) = (Camera { eye: m(cam.eye), target: m(cam.target), up: v(cam.up), ..cam }, Settings { sun: v(st.sun), ..st });
            for (k, part) in kinds.iter().enumerate() {
                let moved = Mesh { place: to, ..part.clone() };
                let box_of = Some((Vec3::splat(-5.0), Vec3::splat(5.0)));
                for on_gpu in [false, true] {
                    let draw = |mesh: &Mesh, cam: &Camera, st: &Settings| {
                        let sc = Scene::within(std::slice::from_ref(mesh), box_of);
                        let mut im = match &gpu {
                            Some((d, q, _)) if on_gpu => gpu::render_gpu(d, q, &sc, cam, st).unwrap(),
                            _ => render_scene(&sc, cam, st, None),
                        };
                        if mirror < 0.0 && cam.eye == cam2.eye {
                            // the camera is not mirrored: its picture is, left for right
                            let w = im.width * 4;
                            im.rgba = im.rgba.chunks(w).flat_map(|r| r.chunks(4).rev().flatten().copied().collect::<Vec<_>>()).collect();
                        }
                        im
                    };
                    let rest = draw(part, &cam, &st);
                    let there = draw(&moved, &cam2, &st2);
                    let others = |a: &Image, b: &Image| a.rgba.chunks(4).zip(b.rgba.chunks(4)).filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 6)).count();
                    let n = others(&rest, &there);
                    // as it would be if they stayed behind
                    let mut plain = part.clone();
                    plain.positions = part.positions.iter().map(|p| m(Vec3::from(*p)).to_array()).collect();
                    let behind = others(&draw(&plain, &cam2, &st2), &there);
                    eprintln!("part {k}, mirror {mirror}, card {on_gpu}: {n} of 4800 others, left behind {behind}");
                    assert!(n <= if mirror > 0.0 { 5 } else { 100 } && behind > 500, "part {k}: {n}, {behind}, on the GPU: {on_gpu}");
                }
            }
        }
        // one that goes away: the ground under the other stays, and its grain
        let (near, far) = (Mesh { finish: wood, ..cube(Vec3::new(0.0, 0.0, 5.0), 10.0) }, cube(Vec3::new(20.0, 0.0, 5.0), 10.0));
        let gone = Mesh { place: Affine3A::from_translation(Vec3::new(300.0, 0.0, -200.0)), ..far.clone() };
        let model = bounds(&[near.clone(), far.clone()]);
        assert_eq!(model, (Vec3::new(-5.0, -5.0, 0.0), Vec3::new(25.0, 5.0, 10.0)));
        let (a, b, c) = (Scene::new(&[near.clone(), far]), Scene::within(&[near.clone(), gone.clone()], Some(model)), Scene::new(&[near, gone]));
        assert_eq!((a.ground_z, a.extent, a.centre), (b.ground_z, b.extent, b.centre));
        assert!(c.ground_z < -190.0 && c.extent > 300.0 && b.all.1 > 300.0);
    }

    /// In the background the picture refines round by round to the samples asked for, which come
    /// to the same as all at once; one that is stopped stays as it is.
    #[test]
    fn the_processor_renders_round_by_round() {
        let meshes = vec![cube(Vec3::new(0.0, 0.0, 5.0), 10.0)];
        let cam = Camera::fit(&meshes, -60.0, 30.0);
        let s = Settings { width: 96, height: 64, samples: 200, ..Default::default() };
        let (tx, rx) = std::sync::mpsc::channel();
        let r = cpu::CpuRender::start(Scene::new(&meshes), cam, s, Some(200), move || { let _ = tx.send(()); }).unwrap();
        // the channel closes when it is done
        let rounds = rx.iter().count();
        assert!(rounds > 1 && r.samples() == 200, "{rounds} rounds, {} samples", r.samples());
        let (a, b) = (r.image().unwrap(), render(&meshes, &cam, &s, None));
        let apart = |a: &Image, b: &Image| a.rgba.iter().zip(&b.rgba).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.rgba.len() as f64;
        assert!(apart(&a, &b) < 1.0, "{}", apart(&a, &b));
        // as two halves that are not the same samples again: closer than the first round alone
        let few = render(&meshes, &cam, &Settings { samples: 2, ..s }, None);
        assert!(apart(&a, &b) < 0.4 * apart(&few, &b), "{} and {}", apart(&a, &b), apart(&few, &b));
        // on and on, until it is stopped
        let (tx, rx) = std::sync::mpsc::channel();
        let r = cpu::CpuRender::start(Scene::new(&meshes), cam, s, None, move || { let _ = tx.send(()); }).unwrap();
        (rx.recv().unwrap(), rx.recv().unwrap());
        r.stop();
        while rx.recv_timeout(std::time::Duration::from_secs(20)).is_ok() {}
        let n = r.samples();
        assert!(n >= 2 && r.image().is_some());
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(r.samples(), n);
    }

    /// A card that takes too long is an error that says so, and one that is only slow goes on.
    #[test]
    fn no_wait_is_without_an_end() {
        let Ok((dev, q, _)) = device() else { return eprintln!("no GPU adapter: not tested") };
        let meshes = vec![cube(Vec3::ZERO, 10.0)];
        let mut t = gpu::GpuTracer::new(&dev, &q, &Scene::new(&meshes), 1024, 1024).unwrap();
        t.restart(&Camera::fit(&meshes, -60.0, 30.0), &Settings { width: 1024, height: 1024, ..Default::default() }).unwrap();
        // (on a busy computer the card can be done before this goes on: then once more)
        let e = (0..50).find_map(|_| {
            t.step(16).unwrap();
            t.wait_at_most(std::time::Duration::ZERO).err()
        });
        let e = e.expect("the card was done at once fifty times");
        assert_eq!(e, "the graphics card has not answered for 0 seconds");
        t.wait().unwrap();
        assert_eq!(t.read().unwrap().rgba.len(), 4 << 20);
    }

    /// Drawn in pieces a picture is the same to the last bit as in one, also where one ends amid
    /// a picture and it is begun again; and the pieces go by how long they take.
    #[test]
    fn pieces_make_the_same_picture() {
        let Ok((dev, q, _)) = device() else { return eprintln!("no GPU adapter: not tested") };
        let meshes = vec![cube(Vec3::ZERO, 10.0)];
        let (cam, s) = (Camera::fit(&meshes, -60.0, 30.0), Settings { width: 101, height: 77, ..Default::default() });
        let mut t = gpu::GpuTracer::new(&dev, &q, &Scene::new(&meshes), 101, 77).unwrap();
        let mut picture = |much: u64| {
            t.restart(&cam, &s).unwrap();
            let mut n = 0;
            for spp in [3, 2] {
                t.much = much;
                while !t.piece(spp).unwrap() { n += 1 }
                n += 1;
            }
            assert_eq!(t.samples(), 5);
            (n, t.read().unwrap().rgba)
        };
        let whole = picture(1 << 26);
        // 8 rows at the least, so 10 pieces of 77; 16 rows of 101 with 3 samples are 4848
        let (small, some) = (picture(1), picture(4848));
        assert_eq!((whole.0, small.0, some.0), (2, 20, 5 + 4));
        assert!(whole.1 == small.1 && whole.1 == some.1);
        t.restart(&cam, &s).unwrap();
        t.much = 1;
        assert!(!t.piece(3).unwrap() && t.samples() == 0);
        assert!(picture_of(&mut t, &cam, &s) == whole.1);
        // twice as long as it should: half as much; at most twice as much
        t.much = 100_000;
        t.took(std::time::Duration::from_millis(160));
        assert_eq!(t.much, 50_000);
        t.took(std::time::Duration::from_millis(1));
        assert_eq!(t.much, 100_000);
    }

    fn picture_of(t: &mut gpu::GpuTracer, cam: &Camera, s: &Settings) -> Vec<u8> {
        t.restart(cam, s).unwrap();
        t.step(3).unwrap();
        t.step(2).unwrap();
        t.read().unwrap().rgba
    }

    /// A turntable GIF: frames added one at a time, scaled down to the width limit, looping;
    /// it decodes back to the same number of frames, and an existing file is not replaced.
    #[test]
    fn turntable_gif_streams_frames_and_scales_them() {
        let dir = std::env::temp_dir().join(format!("construct-gif-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("turntable.gif");
        let _ = std::fs::remove_file(&path);
        let meshes = vec![cube(Vec3::new(0.0, 0.0, 5.0), 10.0)];
        let sc = Scene::new(&meshes);
        let cam = Camera::fit(&meshes, -60.0, 30.0);
        let s = Settings { width: 120, height: 80, samples: 2, ..Default::default() };
        let mut g = GifWriter::create(&path, 120, 80, 60, 12.0).unwrap();
        for i in 0..3 {
            g.add(&render_scene(&sc, &cam.orbited(i as f32), &s, None)).unwrap();
        }
        drop(g);
        let mut opts = gif::DecodeOptions::new();
        opts.set_color_output(gif::ColorOutput::RGBA);
        let mut dec = opts.read_info(std::fs::File::open(&path).unwrap()).unwrap();
        assert_eq!((dec.width(), dec.height()), (60, 40));
        let mut n = 0;
        while let Some(f) = dec.read_next_frame().unwrap() {
            assert_eq!(f.delay, 8);
            n += 1;
        }
        assert_eq!(n, 3);
        assert!(GifWriter::create(&path, 120, 80, 60, 12.0).is_err());
        // box filtering keeps a flat colour flat
        let flat = Image { width: 4, height: 4, rgba: [10u8, 20, 30, 255].repeat(16) };
        assert_eq!(flat.scaled(2, 2).rgba, [10u8, 20, 30, 255].repeat(4));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod compile_time {
    /// How long the tracing program takes to be made ready on this device.
    #[test]
    #[ignore = "a measurement"]
    fn of_the_tracer() {
        let (dev, q, name) = crate::gpu::headless_device().unwrap();
        let sc = crate::Scene::new(&[]);
        let t = std::time::Instant::now();
        let g = crate::gpu::GpuTracer::new(&dev, &q, &sc, 16, 16);
        let _ = dev.poll(wgpu::PollType::wait_indefinitely());
        println!("{name}: {:.2} s, {}", t.elapsed().as_secs_f64(), g.is_ok());
    }

    /// How long the longest batch takes that is ever waited for, on a heavy scene: many small
    /// balls, a third of them clear, filling the picture.
    #[test]
    #[ignore = "a measurement"]
    fn of_the_longest_batch() {
        use crate::*;
        let (dev, q, name) = crate::gpu::headless_device().unwrap();
        let ball = |c: Vec3, clear: f32| {
            let (n, m) = (32u32, 24u32);
            let mut positions = vec![];
            for j in 0..=m {
                for i in 0..=n {
                    let (a, b) = (i as f32 / n as f32 * std::f32::consts::TAU, j as f32 / m as f32 * std::f32::consts::PI);
                    positions.push((c + Vec3::new(a.cos() * b.sin(), a.sin() * b.sin(), b.cos()) * 1.2).to_array());
                }
            }
            let indices = (0..m).flat_map(|j| (0..n).flat_map(move |i| { let k = j * (n + 1) + i; [k, k + n + 1, k + 1, k + 1, k + n + 1, k + n + 2] })).collect();
            Mesh { positions, indices, color: [0.7; 3], finish: Finish { transmission: clear, roughness: 0.1, ..Finish::default() }, cover: None, layers: vec![], place: glam::Affine3A::IDENTITY }
        };
        let meshes: Vec<Mesh> = (0..1000).map(|i| ball(Vec3::new((i % 10) as f32, (i / 10 % 10) as f32, (i / 100) as f32) * 2.0, if i % 3 == 0 { 0.9 } else { 0.0 })).collect();
        let sc = Scene::new(&meshes);
        let cam = Camera { eye: Vec3::new(26.0, -14.0, 22.0), target: Vec3::splat(9.0), up: Vec3::Z, fov_y: 0.6, ortho_half_height: None };
        println!("{name}, {} triangles", meshes.iter().map(|m| m.indices.len() / 3).sum::<usize>());
        for (w, h) in [(1280, 720), (3840, 2160), (7680, 4320), (8000, 8000)] {
            let per = (4_000_000 / (w * h) as usize).clamp(1, 16) as u32;
            let mut t = match crate::gpu::GpuTracer::new(&dev, &q, &sc, w, h) { Ok(t) => t, Err(e) => { println!("{w} x {h}: {e}"); continue } };
            t.restart(&cam, &Settings { width: w as usize, height: h as usize, ..Default::default() }).unwrap();
            t.step(1).unwrap();
            t.wait().unwrap();
            let all: Vec<f64> = (0..8).map(|_| { let s = std::time::Instant::now(); t.step(per).unwrap(); t.wait().unwrap(); s.elapsed().as_secs_f64() * 1e3 }).collect();
            let mut longest = 0.0f64;
            for _ in 0..2 {
                loop {
                    let s = std::time::Instant::now();
                    let done = t.piece(per).unwrap();
                    t.wait().unwrap();
                    longest = longest.max(s.elapsed().as_secs_f64() * 1e3);
                    t.took(s.elapsed());
                    if done { break }
                }
            }
            println!("longest piece {longest:.0} ms");
            println!("{w} x {h}, {per} samples: batches of {all:.0?} ms");
        }
    }
}
