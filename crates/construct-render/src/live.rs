//! The light of a picture for a view that is drawn, not traced.

use crate::{LIGHTS, Settings, lamps};
use glam::{Mat4, Vec3};
use std::f32::consts::PI;
use std::sync::OnceLock;

/// Heights and roughnesses the sky is blurred for; one row more is what falls on a matt surface.
const COLS: usize = 65;
const ROUGH: usize = 16;
const CELLS: usize = (COLS * (ROUGH + 2)).div_ceil(2);

/// What live.wgsl reads: the light, and after it a table that is always the same.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Light {
    sky_top: [f32; 4],
    sky_hor: [f32; 4],
    sun: [f32; 4],
    more: [f32; 4],
    /// Its colour, and whether there is one.
    ground: [f32; 4],
    /// The light from below the horizon.
    low: [f32; 4],
    lamps: [[f32; 4]; 2 * LIGHTS],
}

/// How large the buffer is that has the light and then the table.
pub const SIZE: u64 = (size_of::<Light>() + CELLS * 16) as u64;

/// From so many directions it is seen what of the sky the model hides from itself, and from so
/// many places, shared among the sun and the lamps, what of them: each a map of depths. They are
/// side by side in two square textures.
pub const SKIES: usize = 64;
pub const NEAR: usize = 16;
/// How large such a texture is, and how many maps it has to a side: that of the sky, of the lights.
pub const MAPS: u32 = 2048;
pub const SIDES: [u32; 2] = [8, 4];

/// What casts shadows on the model, as live.wgsl reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Shades {
    /// Whether there are any, then how far off a surface they are looked for, for sky and lights,
    /// and how high the ground is.
    how: [f32; 4],
    /// The least and the most x and y of what shadows may lie on of it.
    floor: [f32; 4],
    /// The same of the model itself.
    foot: [f32; 4],
    /// The first map of the sun and of each lamp, and how many it has.
    runs: [[f32; 4]; LIGHTS + 1],
    /// Towards the sky, and how bright it is there.
    ways: [[f32; 4]; SKIES],
    /// What is seen from there: those of the sky, then those of the lights.
    pub views: [[[f32; 4]; 4]; SKIES + NEAR],
}

/// The shader's functions; `live` is a uniform buffer at this place, and after it are the shades,
/// the two textures of depths and what compares with them.
///
/// Without `shades` nothing looks for shadows.
pub fn wgsl(group: u32, binding: u32, shades: bool) -> String {
    format!(
        "const LIVE_SKIES: u32 = {SKIES}u;\nconst LIVE_MAPS: f32 = {MAPS}.0;\nconst LIVE_SIDES: vec2<f32> = vec2<f32>({}.0, {}.0);\nconst LIVE_VIEWS: u32 = {}u;\nconst LIVE_LAMPS: u32 = {LIGHTS}u;\n@group({group}) @binding({}) var<uniform> live_shades: Shades;\n@group({group}) @binding({}) var live_sky_maps: texture_depth_2d;\n@group({group}) @binding({}) var live_near_maps: texture_depth_2d;\n@group({group}) @binding({}) var live_nearer: sampler_comparison;\n",
        SIDES[0], SIDES[1], SKIES + NEAR, binding + 1, binding + 2, binding + 3, binding + 4
    ) + &format!(
        "const LIVE_SHADES: bool = {shades};\nconst LIVE_COLS: u32 = {COLS}u;\nconst LIVE_ROUGH: u32 = {ROUGH}u;\nconst LIVE_CELLS: u32 = {CELLS}u;\n@group({group}) @binding({binding}) var<uniform> live: Light;\n{}",
        include_str!("live.wgsl")
    )
}

impl Light {
    /// None: the view has a light of its own.
    pub const OFF: Light = Light { sky_top: [0.0; 4], sky_hor: [0.0; 4], sun: [0.0; 4], more: [0.0; 4], ground: [0.0; 4], low: [0.0; 4], lamps: [[0.0; 4]; 2 * LIGHTS] };

    /// That of a picture of a model between two corners; `back` is how bright the background is
    /// shown, 0 to 1.
    pub fn new(s: &Settings, (least, most): (Vec3, Vec3), back: f32) -> Light {
        let mut out = Light {
            sky_top: s.sky_top.extend(back).to_array(),
            sky_hor: s.sky_horizon.extend(s.exposure).to_array(),
            ground: s.ground_color.extend(f32::from(u8::from(s.ground))).to_array(),
            sun: s.sun.normalize_or_zero().extend(s.sun_strength).to_array(),
            ..Light::OFF
        };
        let mut n = 0;
        for l in lamps(s, (least + most) / 2.0, (most - least).length().max(1e-3)) {
            (out.lamps[2 * n], out.lamps[2 * n + 1]) = (l.at.extend(l.radius).to_array(), l.power.extend(0.0).to_array());
            n += 1;
        }
        // (the pictures aim at a disc one away, whose rim is further off)
        let r2 = s.sun_radius * s.sun_radius;
        let slant = if r2 > 1e-6 { 2.0 * ((1.0 + r2).sqrt() - 1.0) / r2 } else { 1.0 };
        out.low = if s.ground {
            // (what the open ground gives back of sky and sun; the mean of the sky over it, by the
            // cosine, is 2 / 2.6 of its top)
            let sky = s.sky_horizon.lerp(s.sky_top, 2.0 / 2.6);
            s.ground_color * (sky + s.sun_strength * slant * out.sun[2].max(0.0))
        } else {
            s.sky_horizon * 0.55
        }
        .extend(0.0)
        .to_array();
        out.more = [s.sun_radius, slant, n as f32, crate::untone(Vec3::splat(back)).x / s.exposure.max(1e-6)];
        out
    }

    /// Whether there is a ground for shadows to lie on.
    pub fn grounded(&self) -> bool {
        self.ground[3] > 0.0
    }
}

/// How much of what is seen round a direction at height `up` is above the horizon, and the mean
/// there of what the sky goes by, the height to the power of 0.6; seen by the cosine to the
/// power of `e`.
fn blurred(up: f32, e: f32) -> [f32; 2] {
    const RINGS: usize = 48;
    const ROUND: usize = 32;
    let flat = (1.0 - up * up).max(0.0).sqrt();
    let mut sum = [0.0f32; 2];
    for i in 0..RINGS {
        // rings of the same weight
        let cos = ((i as f32 + 0.5) / RINGS as f32).powf(1.0 / (e + 1.0));
        let (a, b) = (cos * up, (1.0 - cos * cos).max(0.0).sqrt() * flat);
        // the part of the ring that is above: to this angle on either side
        let to = if b <= a.abs() { if a >= 0.0 { PI } else { 0.0 } } else { (-a / b).acos() };
        sum[0] += to / PI;
        let high: f32 = (0..ROUND).map(|k| (a + b * (to * (k as f32 + 0.5) / ROUND as f32).cos()).max(0.0).powf(0.6)).sum();
        sum[1] += high / ROUND as f32 * to / PI;
    }
    sum.map(|s| s / RINGS as f32)
}

/// What follows the light in the buffer.
pub fn table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut out = Vec::with_capacity(CELLS * 4);
        for row in 0..ROUGH + 2 {
            for col in 0..COLS {
                // finest at the horizon
                let x = col as f32 / (COLS - 1) as f32 * 2.0 - 1.0;
                let up = x * x.abs();
                out.extend(match row {
                    0 => [if up > 0.0 { 1.0 } else if up < 0.0 { 0.0 } else { 0.5 }, up.max(0.0).powf(0.6)],
                    r if r <= ROUGH => {
                        let rough = r as f32 / ROUGH as f32;
                        blurred(up, 2.0 / (rough * rough) - 2.0)
                    }
                    _ => blurred(up, 1.0),
                });
            }
        }
        out.resize(CELLS * 4, 0.0);
        out
    })
}

/// Seen from far off, `d` being the way there: a box between two corners fills the view.
fn from_afar(d: Vec3, (least, most): (Vec3, Vec3)) -> Mat4 {
    let (x, y) = d.any_orthonormal_pair();
    let (c, half) = ((least + most) / 2.0, (most - least) / 2.0);
    // (and a little more, so that its rim is not at that of the map)
    let row = |a: Vec3| {
        let a = a / (half.dot(a.abs()) * 1.02).max(1e-6);
        a.extend(-a.dot(c))
    };
    let deep = row(-d) * 0.5;
    Mat4::from_cols(row(x), row(y), deep + glam::Vec4::W * 0.5, glam::Vec4::W).transpose()
}

/// Seen from near: a ball about `c` fills the view.
fn from_near(at: Vec3, c: Vec3, r: f32) -> Mat4 {
    let far = at.distance(c);
    let d = (c - at) / far;
    let (x, y) = d.any_orthonormal_pair();
    // (the edge of the ball is seen under the angle whose sine is r / far)
    let zoom = (far * far - r * r).max(1e-9).sqrt() / r;
    let row = |a: Vec3| a.extend(-a.dot(at));
    let (near, end) = ((far - r).max(far * 1e-3), far + r);
    let deep = row(d);
    Mat4::from_cols(row(x) * zoom, row(y) * zoom, (deep - glam::Vec4::W * near) * (end / (end - near)), deep).transpose()
}

/// What of the ground at a height the shadows of a box may lie on: under it, as far as each light
/// throws them, and round that as far as they are to be told from the sky's light.
fn floor(light: &Light, (least, most): (Vec3, Vec3), low: f32) -> [f32; 4] {
    let (c, tall) = ((least + most) / 2.0, most.z - low);
    let far = 12.0 * (most - least).length().max(1e-3);
    let mut b = (least.truncate(), most.truncate());
    let lamps = light.more[2] as usize;
    for k in (0..=lamps).filter(|k| *k > 0 || light.sun[3] > 0.0) {
        for i in 0..4 {
            let p = Vec3::new([least.x, most.x][i & 1], [least.y, most.y][i >> 1], most.z);
            // away from the light, so much to the side for each step down
            let away = if k == 0 { -Vec3::from_slice(&light.sun) } else { p - Vec3::from_slice(&light.lamps[2 * k - 2]) };
            let side = away.truncate() * (tall / (-away.z).max(1e-6));
            let q = p.truncate() + side.clamp_length_max(far);
            b = (b.0.min(q), b.1.max(q));
        }
    }
    let (lo, hi) = (b.0 - 5.0 * tall, b.1 + 5.0 * tall);
    let (lo, hi) = (lo.max(c.truncate() - far), hi.min(c.truncate() + far));
    [lo.x, lo.y, hi.x, hi.y]
}

impl Shades {
    /// None at all.
    pub const OFF: Shades = Shades { how: [0.0; 4], floor: [0.0; 4], foot: [0.0; 4], runs: [[0.0; 4]; LIGHTS + 1], ways: [[0.0; 4]; SKIES], views: [[[0.0; 4]; 4]; SKIES + NEAR] };

    /// Those of what stands between two corners, in a light.
    pub fn new(light: &Light, (least, most): (Vec3, Vec3)) -> Shades {
        let mut out = Shades::OFF;
        let (c, r) = ((least + most) / 2.0, ((most - least).length() / 2.0).max(1e-3));
        // about one and a half cells of a map
        let cell = |side: u32| 1.5 * 2.0 * r / (MAPS / side) as f32;
        // (a hair below, as in the pictures)
        let low = least.z - 2.0 * r * 1e-4;
        out.how = [1.0, cell(SIDES[0]), cell(SIDES[1]), low];
        out.floor = floor(light, (least, most), low);
        out.foot = [least.x, least.y, most.x, most.y];
        // evenly round the ball, on a spiral
        const TURN: f32 = 2.399_963_2;
        let mean = |c: [f32; 4]| (c[0] + c[1] + c[2]) / 3.0;
        for i in 0..SKIES {
            let z = 1.0 - (2 * i + 1) as f32 / SKIES as f32;
            let flat = (1.0 - z * z).sqrt();
            let d = Vec3::new((TURN * i as f32).cos() * flat, (TURN * i as f32).sin() * flat, z);
            let up = z.max(0.0).powf(0.6);
            let bright = if z > 0.0 { mean(light.sky_hor) * (1.0 - up) + mean(light.sky_top) * up } else { mean(light.low) };
            out.ways[i] = d.extend(bright).to_array();
            out.views[i] = from_afar(d, (least, most)).to_cols_array_2d();
        }
        let lamps = light.more[2] as usize;
        let lit: Vec<usize> = (0..=lamps).filter(|k| *k > 0 || light.sun[3] > 0.0).collect();
        let each = NEAR / lit.len().max(1);
        let mut next = 0;
        for k in lit {
            // across the disc that the pictures aim at
            let spot = |x: Vec3, y: Vec3, radius: f32, i: usize| {
                let (far, turn) = (radius * ((i as f32 + 0.5) / each as f32).sqrt(), TURN * i as f32);
                x * (far * turn.cos()) + y * (far * turn.sin())
            };
            let first = next;
            if k == 0 {
                let sun = Vec3::from_slice(&light.sun);
                let (x, y) = sun.any_orthonormal_pair();
                for i in 0..each {
                    out.views[SKIES + next] = from_afar((sun + spot(x, y, light.more[0], i)).normalize_or(Vec3::Z), (least, most)).to_cols_array_2d();
                    next += 1;
                }
            } else {
                let l = light.lamps[2 * k - 2];
                let at = Vec3::from_slice(&l);
                let to = (c - at).normalize_or(Vec3::NEG_Z);
                let (x, y) = to.any_orthonormal_pair();
                // (one that stands in the model sees it all round: it has no map, and no shadow)
                if at.distance(c) - l[3] < 1.05 * r {
                    continue;
                }
                for i in 0..each {
                    let from = at + spot(x, y, l[3], i);
                    out.views[SKIES + next] = from_near(from, c, r * 1.02).to_cols_array_2d();
                    next += 1;
                }
            }
            out.runs[k] = [first as f32, each as f32, 0.0, 0.0];
        }
        out
    }

    /// How many views there are, of the sky and of the lights: the rest see nothing.
    pub fn used(&self) -> [usize; 2] {
        [if self.how[0] > 0.0 { SKIES } else { 0 }, self.runs.iter().map(|r| (r[0] + r[1]) as usize).max().unwrap_or(0)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box fills the views of it, the nearer side of it is the nearer there, the sky's
    /// directions add up to nothing, and the light's maps are shared out.
    #[test]
    fn the_shades_see_the_whole_box() {
        let b = (Vec3::new(-10.0, 5.0, 0.0), Vec3::new(30.0, 25.0, 8.0));
        let light = Light { sun: [0.0, 0.0, 1.0, 2.0], more: [0.1, 1.0, 1.0, 0.0], lamps: { let mut l = [[0.0; 4]; 2 * LIGHTS]; l[0] = [40.0, -60.0, 50.0, 3.0]; l }, ..Light::OFF };
        let s = Shades::new(&light, b);
        assert_eq!(s.used(), [SKIES, 16]);
        assert_eq!((s.runs[0], s.runs[1]), ([0.0, 8.0, 0.0, 0.0], [8.0, 8.0, 0.0, 0.0]));
        assert!(s.ways.iter().map(|w| Vec3::from_slice(w)).sum::<Vec3>().length() < 0.5);
        let corners = |i: usize| Vec3::new([b.0.x, b.1.x][i & 1], [b.0.y, b.1.y][i >> 1 & 1], [b.0.z, b.1.z][i >> 2]);
        for (k, v) in s.views.iter().enumerate() {
            let m = Mat4::from_cols_array_2d(v);
            let p: Vec<Vec3> = (0..8).map(|i| m.project_point3(corners(i))).collect();
            assert!(p.iter().all(|p| p.x.abs() < 1.0 && p.y.abs() < 1.0 && p.z > 0.0 && p.z < 1.0), "{k}: {p:?}");
            if k < SKIES {
                assert!(p.iter().any(|p| p.x > 0.97) && p.iter().any(|p| p.y < -0.97));
                let d = Vec3::from_slice(&s.ways[k]);
                let c = (b.0 + b.1) / 2.0;
                assert!(m.project_point3(c + d).z < m.project_point3(c - d).z);
            }
        }
        // no sun and no lamp, and one amid the model
        assert_eq!(Shades::new(&Light::OFF, b).used(), [SKIES, 0]);
        let mut amid = light;
        amid.lamps[0] = [10.0, 15.0, 4.0, 1.0];
        assert_eq!(Shades::new(&amid, b).used(), [SKIES, 8]);
        const { assert!(size_of::<Shades>() <= 16384 && size_of::<Shades>() % 16 == 0) };
        assert_eq!(Shades::OFF.used(), [0, 0]);
    }

    /// Of a hemisphere about a direction at height h, by the cosine, (1 + h) / 2 is above the
    /// horizon; straight up the mean of z^0.6 is 2 / 2.6, and unweighted 1 / 1.6.
    #[test]
    fn the_blurred_sky_is_as_by_hand() {
        for h in [-1.0f32, -0.6, 0.0, 0.3, 1.0] {
            let got = blurred(h, 1.0);
            assert!((got[0] - (1.0 + h) / 2.0).abs() < 2e-3, "{h}: {got:?}");
        }
        assert!((blurred(1.0, 1.0)[1] - 2.0 / 2.6).abs() < 1e-3);
        assert!((blurred(1.0, 0.0)[1] - 1.0 / 1.6).abs() < 1e-3);
        assert_eq!(table().len(), CELLS * 4);
        assert_eq!(SIZE % 16, 0);
        // (what every device allows for one)
        const { assert!(SIZE <= 16384) };
    }
}
