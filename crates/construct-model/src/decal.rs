//! Pictures seen in a render: again and again all over a body, and decals on single faces. They follow their face, as it is found
//! by name after every change.

use crate::{BodyId, Document};
use construct_geom::BodyMesh;
use glam::{DVec2, DVec3};
use serde::{Deserialize, Serialize};

/// How the names of embedded pictures begin, for faces and for bodies.
pub const PREFIX: &str = "decal-";
pub const BODY_PREFIX: &str = "picture-";
/// How wide a picture may be, in mm, and how far moved or turned.
const WIDTHS: std::ops::RangeInclusive<f64> = 0.01..=1e5;
const FAR: std::ops::RangeInclusive<f64> = -1e6..=1e6;

/// A picture all over a body in place of its colour, again and again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyPicture {
    /// The embedded file, a PNG or JPEG.
    pub picture: String,
    /// The width of one, in mm; the height follows from the picture.
    pub width: f64,
    /// Degrees it is turned to the left.
    #[serde(default)]
    pub angle: f64,
}

impl BodyPicture {
    /// Whether it can be drawn, as with a decal.
    pub fn check(&self) -> Result<(), String> {
        if !WIDTHS.contains(&self.width) || !FAR.contains(&self.angle) {
            return Err("a picture's width goes from 0.01 to 100000 mm, and its turn is a number of degrees".into());
        }
        Ok(())
    }
}

impl Document {
    fn pictures(&self) -> impl Iterator<Item = &String> {
        self.decals.iter().map(|d| &d.picture).chain(self.body_pictures.values().map(|p| &p.picture))
    }

    /// Makes a change, and drops the pictures embedded for what is gone after it.
    pub(crate) fn tidy_pictures(&mut self, change: impl FnOnce(&mut Document)) {
        let old: Vec<String> = self.pictures().filter(|p| p.starts_with(PREFIX) || p.starts_with(BODY_PREFIX)).cloned().collect();
        change(self);
        for p in old {
            if !self.pictures().any(|q| *q == p) {
                self.attachments.remove(&p);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decal {
    pub name: String,
    /// The embedded file, a PNG or JPEG.
    pub picture: String,
    pub body: BodyId,
    pub face: String,
    /// In mm; the height follows from the picture.
    pub width: f64,
    /// How far its middle is from the face's, to the right and up as seen from outside, in mm.
    #[serde(default)]
    pub at: [f64; 2],
    /// Degrees it is turned to the left.
    #[serde(default)]
    pub angle: f64,
    #[serde(default = "solid")]
    pub opacity: f64,
}

fn solid() -> f64 {
    1.0
}

/// A face unrolled, its 0 at its middle: flat, or round an axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FacePlace {
    /// The face's middle, or the axis level with it.
    pub origin: DVec3,
    /// To the right and up as seen from outside.
    pub across: DVec3,
    pub up: DVec3,
    /// Out of the face, or from the axis to it.
    pub out: DVec3,
    /// 0 for a flat one.
    pub radius: f64,
}

impl FacePlace {
    /// The point of the surface so far across and up from its 0.
    pub fn on(&self, q: DVec2) -> DVec3 {
        let (s, c) = if self.radius > 0.0 { (q.x / self.radius).sin_cos() } else { (0.0, 0.0) };
        let side = if self.radius > 0.0 { (self.across * s + self.out * c) * self.radius } else { self.across * q.x };
        self.origin + self.up * q.y + side
    }
}

impl Decal {
    /// Whether it can be drawn. Commands see to that, but a file may say anything.
    pub fn check(&self) -> Result<(), String> {
        let bad = |what: &str| Err(format!("decal '{}': {what}", self.name.trim()));
        if self.name.trim().is_empty() || self.name.chars().any(char::is_control) {
            return Err("a decal needs a name of one line".into());
        }
        if self.face.is_empty() {
            return bad("which face is it for?");
        }
        if !WIDTHS.contains(&self.width) {
            return bad("its width goes from 0.01 to 100000 mm");
        }
        if !self.at.iter().chain([&self.angle]).all(|v| FAR.contains(v)) || !(0.0..=1.0).contains(&self.opacity) {
            return bad("its place, turn or opacity is out of range (opacity goes from 0 to 1)");
        }
        Ok(())
    }
}

/// Those that are there already are let be, so that one from a damaged file is in nobody's way.
pub(crate) fn check(all: &[Decal], doc: &Document) -> Result<(), String> {
    for d in all.iter().filter(|d| !doc.decals.contains(d)) {
        d.check()?;
        if !doc.attachments.contains_key(&d.picture) {
            return Err(format!("decal '{}': the design has no file '{}'; attach it first", d.name.trim(), d.picture));
        }
    }
    Ok(())
}

/// Up on a surface facing `n`: up in the world, or to the back on one that lies.
fn up_on(n: DVec3) -> DVec3 {
    let up = if n.z.abs() < 0.99 { DVec3::Z } else { DVec3::Y };
    (up - n * up.dot(n)).normalize()
}

fn flat(origin: DVec3, out: DVec3) -> FacePlace {
    let up = up_on(out);
    FacePlace { origin, across: up.cross(out), up, out, radius: 0.0 }
}

/// Where a face is, from its triangles: a cylinder is unrolled, and any other shape is seen
/// straight on, which stretches a picture where it curves away.
pub fn place(mesh: &BodyMesh, face: u32) -> Option<FacePlace> {
    let tris: Vec<[usize; 3]> = mesh.indices.chunks_exact(3).zip(&mesh.tri_face).filter(|(_, f)| **f == face).map(|(t, _)| [0, 1, 2].map(|i| t[i] as usize)).collect();
    let at = |i: usize| DVec3::from(mesh.positions[i].map(f64::from));
    let (mut sum, mut area, mut middle) = (DVec3::ZERO, 0.0, DVec3::ZERO);
    for t in &tris {
        let [a, b, c] = t.map(at);
        let n = (b - a).cross(c - a) / 2.0;
        sum += n;
        area += n.length();
        middle += (a + b + c) / 3.0 * n.length();
    }
    if area < 1e-12 {
        return None;
    }
    let (mean, middle) = (sum / area, middle / area);
    // all of it facing one way
    if mean.length() > 1.0 - 1e-6 {
        return Some(flat(middle, mean.normalize()));
    }
    round(mesh, &tris, mean, middle).or_else(|| Some(flat(middle, if mean.length() > 0.05 { mean.normalize() } else { -DVec3::Y })))
}

/// The cylinder a face is on, if it is on one. Its points say so: the normals at the corners
/// will not do, as those on an edge are shared with the face beside it.
fn round(mesh: &BodyMesh, tris: &[[usize; 3]], mean: DVec3, middle: DVec3) -> Option<FacePlace> {
    let mut used: Vec<usize> = tris.iter().flatten().copied().collect();
    used.sort_unstable();
    used.dedup();
    let whole: Vec<DVec3> = used.iter().map(|i| DVec3::from(mesh.positions[*i].map(f64::from))).collect();
    // about their middle and of size 1, for the sums below
    let base = whole.iter().sum::<DVec3>() / whole.len() as f64;
    let size = whole.iter().map(|p| p.distance(base)).fold(0.0, f64::max);
    // fewer would lie on some cylinder by chance
    if whole.len() < 8 || size < 1e-9 {
        return None;
    }
    let on: Vec<DVec3> = whole.iter().map(|p| (*p - base) / size).collect();
    let normals: Vec<(DVec3, DVec3)> = tris
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| (DVec3::from(mesh.positions[i].map(f64::from)) - base) / size);
            ((a + b + c) / 3.0, (b - a).cross(c - a))
        })
        .collect();
    // the axis is about square to every triangle
    let mut m = nalgebra::Matrix3::<f64>::zeros();
    for (_, n) in normals.iter().filter(|(_, n)| n.length() > 1e-12) {
        let v = nalgebra::Vector3::new(n.x, n.y, n.z);
        m += v * v.transpose() / n.length();
    }
    let e = m.symmetric_eigen();
    let v = e.eigenvectors.column(e.eigenvalues.imin());
    let mut axis = DVec3::new(v[0], v[1], v[2]).normalize();
    let sides = |axis: DVec3| {
        let s = axis.any_orthonormal_vector();
        (s, axis.cross(s))
    };
    // a circle through the points as seen along it: x² + y² = 2ax + 2by + c
    let (s, t) = sides(axis);
    let mut ata = nalgebra::Matrix3::<f64>::zeros();
    let mut atb = nalgebra::Vector3::<f64>::zeros();
    for p in &on {
        let row = nalgebra::Vector3::new(2.0 * p.dot(s), 2.0 * p.dot(t), 1.0);
        ata += row * row.transpose();
        atb += row * (p.dot(s).powi(2) + p.dot(t).powi(2));
    }
    let c = ata.lu().solve(&atb)?;
    let mut centre = s * c[0] + t * c[1];
    let mut r = (c[2] + c[0] * c[0] + c[1] * c[1]).max(0.0).sqrt();
    // then the axis, the middle and the radius together, by least squares
    for _ in 0..12 {
        let (s, t) = sides(axis);
        let mut ata = nalgebra::Matrix5::<f64>::zeros();
        let mut atb = nalgebra::Vector5::<f64>::zeros();
        for p in &on {
            let d = *p - centre;
            let h = d.dot(axis);
            let u = (d - axis * h).normalize_or_zero();
            let row = nalgebra::Vector5::new(h * u.dot(s), h * u.dot(t), u.dot(s), u.dot(t), 1.0);
            ata += row * row.transpose();
            atb += row * ((d - axis * h).length() - r);
        }
        let x = ata.lu().solve(&atb)?;
        axis = (axis + s * x[0] + t * x[1]).normalize();
        centre += s * x[2] + t * x[3];
        r += x[4];
        if x.norm() < 1e-12 {
            break;
        }
    }
    // up, or for a lying one to the back or the right
    let main = if axis.z.abs() > 0.01 { axis.z } else if axis.y.abs() > 0.01 { axis.y } else { axis.x };
    axis *= main.signum();
    let flatten = |p: DVec3| p - axis * p.dot(axis);
    let off = on.iter().map(|p| (flatten(*p - centre).length() - r).abs()).fold(0.0, f64::max);
    if !(r.is_finite() && r > 1e-6 && r < 1e3 && off < 1e-4 * r.min(1.0)) {
        return None;
    }
    // every triangle faces away from the axis, or in a hole every one to it
    let away: Vec<f64> = normals.iter().filter(|(_, n)| n.length() > 1e-12).map(|(p, n)| flatten(*p - centre).normalize_or_zero().dot(n.normalize())).collect();
    let side = away.first()?.signum();
    if away.iter().any(|a| a * side < 0.8) {
        return None;
    }
    // the middle of a part of one; all round, the front
    let facing = flatten(mean);
    let front = if axis.y.abs() < 0.99 { -DVec3::Y } else { DVec3::Z };
    let n = if facing.length() > 0.05 { facing } else { flatten(front) }.normalize();
    let centre = base + centre * size;
    Some(FacePlace { origin: centre + axis * (middle - centre).dot(axis), across: axis.cross(n), up: axis, out: n * side, radius: r * size })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strip of a cylinder from one angle to another, facing out or in.
    fn strip(from: f64, to: f64, r: f64, inside: bool) -> BodyMesh {
        let mut m = BodyMesh::default();
        let n = 48;
        for i in 0..=n {
            let a = (from + (to - from) * i as f64 / n as f64).to_radians();
            let d = DVec3::new(a.cos(), a.sin(), 0.0);
            for z in [2.0, 8.0] {
                m.positions.push((d * r + DVec3::new(3.0, 4.0, z)).as_vec3().to_array());
                // as on a rim shared with an end
                m.normals.push([0.0, 0.0, 1.0]);
            }
        }
        for i in 0..n {
            let [a, b, c, d] = [2 * i, 2 * i + 2, 2 * i + 3, 2 * i + 1];
            m.indices.extend(if inside { [a, c, b, a, d, c] } else { [a, b, c, a, c, d] });
            m.tri_face.extend([0, 0]);
        }
        m
    }

    fn near(p: FacePlace, origin: [f64; 3], across: [f64; 3], up: [f64; 3], out: [f64; 3], radius: f64) {
        for (a, b) in [(p.origin, origin), (p.across, across), (p.up, up), (p.out, out)] {
            assert!((a - DVec3::from(b)).length() < 1e-3, "{p:?}: {a} for {b:?}");
        }
        assert!((p.radius - radius).abs() < 1e-3, "{p:?}");
    }

    #[test]
    fn faces_are_unrolled_from_their_middle() {
        // all round a shaft: from the front, where right is +x
        near(place(&strip(0.0, 360.0, 10.0, false), 0).unwrap(), [3.0, 4.0, 5.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0], 10.0);
        // a quarter of one, its middle at 45°
        let h = 0.5f64.sqrt();
        near(place(&strip(0.0, 90.0, 10.0, false), 0).unwrap(), [3.0, 4.0, 5.0], [-h, h, 0.0], [0.0, 0.0, 1.0], [h, h, 0.0], 10.0);
        // in a hole the wall seen from the front is the far one
        near(place(&strip(0.0, 360.0, 10.0, true), 0).unwrap(), [3.0, 4.0, 5.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], 10.0);
        assert!(place(&strip(0.0, 90.0, 10.0, false), 1).is_none());
        // a slanting shaft
        let mut slant = strip(0.0, 360.0, 10.0, false);
        let turn = glam::DQuat::from_rotation_y(0.5);
        for p in &mut slant.positions {
            *p = (turn * DVec3::from(p.map(f64::from))).as_vec3().to_array();
        }
        let p = place(&slant, 0).unwrap();
        near(p, (turn * DVec3::new(3.0, 4.0, 5.0)).to_array(), (turn * DVec3::X).to_array(), (turn * DVec3::Z).to_array(), [0.0, -1.0, 0.0], 10.0);
        // and back: 12.566 is a quarter of the way round one of radius 8
        let shaft = place(&strip(0.0, 360.0, 8.0, false), 0).unwrap();
        assert!((shaft.on(DVec2::new(4.0 * std::f64::consts::PI, 1.0)) - DVec3::new(11.0, 4.0, 6.0)).length() < 1e-3);
        // a cone is no cylinder: seen straight on
        let mut cone = strip(-20.0, 20.0, 10.0, false);
        for p in &mut cone.positions {
            if p[2] > 5.0 {
                (p[0], p[1]) = (3.0 + (p[0] - 3.0) * 0.5, 4.0 + (p[1] - 4.0) * 0.5);
            }
        }
        assert_eq!(place(&cone, 0).unwrap().radius, 0.0);
    }
}
