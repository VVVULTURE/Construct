//! The light of a picture for a view that is drawn, not traced.

use crate::{LIGHTS, Settings, lamps};
use glam::Vec3;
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
    lamps: [[f32; 4]; 2 * LIGHTS],
}

/// How large the buffer is that has the light and then the table.
pub const SIZE: u64 = (size_of::<Light>() + CELLS * 16) as u64;

/// The shader's functions; `live` is a uniform buffer at this place.
pub fn wgsl(group: u32, binding: u32) -> String {
    format!(
        "const LIVE_COLS: u32 = {COLS}u;\nconst LIVE_ROUGH: u32 = {ROUGH}u;\nconst LIVE_CELLS: u32 = {CELLS}u;\n@group({group}) @binding({binding}) var<uniform> live: Light;\n{}",
        include_str!("live.wgsl")
    )
}

impl Light {
    /// None: the view has a light of its own.
    pub const OFF: Light = Light { sky_top: [0.0; 4], sky_hor: [0.0; 4], sun: [0.0; 4], more: [0.0; 4], lamps: [[0.0; 4]; 2 * LIGHTS] };

    /// That of a picture of a model between two corners; `back` is how bright the background is
    /// shown, 0 to 1.
    pub fn new(s: &Settings, (least, most): (Vec3, Vec3), back: f32) -> Light {
        let mut out = Light {
            sky_top: s.sky_top.extend(back).to_array(),
            sky_hor: s.sky_horizon.extend(s.exposure).to_array(),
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
        out.more = [s.sun_radius, slant, n as f32, crate::untone(Vec3::splat(back)).x / s.exposure.max(1e-6)];
        out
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

#[cfg(test)]
mod tests {
    use super::*;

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
