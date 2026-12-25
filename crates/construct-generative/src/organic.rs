//! A closed mesh without corners to speak of, such as a scan or something sculpted, as a form: smooth
//! faces that become a solid and whose cage can be worked on.
//!
//! The net is laid round the mesh as round the outcome of a join (see `solid.rs`), over a field of how
//! far each place is from the mesh.

use super::smooth::{Grid, crossings};
use super::solid::{between, faces_round, onto};
use construct_form::Cage;
use construct_mesh::TriMesh;
use construct_mesh::compare::Surface;
use glam::DVec3;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone)]
pub struct Organic {
    pub cage: Cage,
    /// How far form and mesh are apart: the root of the mean square, and the most, both ways (mm).
    pub rms: f64,
    pub most: f64,
    /// Parts of the mesh smaller than two faces each way, which are left out.
    pub crumbs: usize,
    /// Holes of the mesh that were closed first, as a scan often has them.
    pub holes: usize,
}

/// Fewest and most faces along the longest side of the mesh.
pub const ACROSS: std::ops::RangeInclusive<usize> = 6..=100;
/// Forms of more faces than this are not made: a solid of them takes the kernel minutes.
pub const MOST: usize = 12_000;
/// Samples of the field along a face.
const EVERY: usize = 2;
/// How often the points are spread, and how often the form is moved towards them.
const TRIES: [(usize, usize); 5] = [(20, 3), (20, 1), (8, 1), (3, 1), (3, 0)];

/// Makes a form of a closed mesh, with about `across` faces along its longest side.
pub fn organic(mesh: &TriMesh, across: usize, stop: &AtomicBool) -> Result<Organic, String> {
    let quit = || if stop.load(Ordering::Relaxed) { Err(construct_fea::STOPPED.to_string()) } else { Ok(()) };
    if !ACROSS.contains(&across) {
        return Err(format!("from {} to {} faces along the longest side", ACROSS.start(), ACROSS.end()));
    }
    let mut mesh = construct_mesh::facing(&mesh.welded(mesh.slack()));
    let mut a = construct_mesh::analyse(&mesh, 45.0);
    let mut holes = 0;
    if !a.watertight() {
        (mesh, holes) = construct_mesh::fill_holes(&construct_mesh::repair(&mesh));
        mesh = construct_mesh::facing(&mesh);
        a = construct_mesh::analyse(&mesh, 45.0);
    }
    if !a.watertight() {
        return Err("the mesh is not closed, and its holes could not be closed here: mend it with Mesh Edit first".into());
    }
    let skin = Surface::new(&mesh).ok_or("the mesh has no surface")?;
    let (lo, hi) = (a.bbox_min, a.bbox_max);
    let step = (hi - lo).max_element() / across as f64 / EVERY as f64;
    // room for two faces round it
    let pad = 2 * EVERY;
    let n = (hi - lo).to_array().map(|w| ((w / step).ceil() as usize + 2 * pad).next_multiple_of(EVERY) + 1);
    let g = Grid { o: lo - DVec3::splat(pad as f64 * step), step, n };
    let field: Vec<f32> = construct_mesh::lattice::depth(&mesh, g.o, step, n, 4.0 * EVERY as f64 * step).into_iter().map(|d| -d).collect();
    quit()?;
    let (points, faces) = faces_round(&field, &g, EVERY, 0.0);
    if faces.len() > MOST {
        return Err(format!("this would be {} faces, and more than {MOST} take the kernel too long: ask for fewer along the longest side", faces.len()));
    }
    // what is smaller than two faces each way shrinks to nothing
    let least = (2.0 * EVERY as f64 * step).powi(3);
    let volume = |c: &Cage| c.faces.iter().map(|f| { let p = |i: usize| c.points[f[i] as usize]; p(0).dot(p(1).cross(p(2))) + p(0).dot(p(2).cross(p(3))) }).sum::<f64>() / 6.0;
    let whole = Cage { points, faces, creases: vec![] };
    if whole.faces.is_empty() {
        return Err("it is too thin everywhere for faces this large: ask for more along the longest side".into());
    }
    whole.check()?;
    let (mut net, mut crumbs) = (Cage::default(), 0);
    for (piece, _) in whole.pieces() {
        let v = volume(&piece);
        if v < 0.0 {
            return Err("it is hollow, and a form has no hollows: split it, or use Mesh to B-Rep".into());
        }
        if v < least {
            crumbs += 1;
            continue;
        }
        let from = net.points.len() as u32;
        net.points.extend(piece.points);
        net.faces.extend(piece.faces.into_iter().map(|f| f.into_iter().map(|p| p + from).collect()));
    }
    if net.faces.is_empty() {
        return Err("it is too thin everywhere for faces this large: ask for more along the longest side".into());
    }
    let mut beside: Vec<Vec<u32>> = vec![vec![]; net.points.len()];
    for f in &net.faces {
        (0..4).for_each(|i| beside[f[i] as usize].push(f[(i + 1) % 4]));
    }
    let mut best: Option<(usize, Organic)> = None;
    for (relax, fit) in TRIES {
        quit()?;
        let mut c = net.clone();
        for _ in 0..relax {
            c.points = c.points.par_iter().zip(&beside).map(|(p, b)| {
                let mean = b.iter().map(|q| c.points[*q as usize]).sum::<DVec3>() / b.len() as f64;
                let up = between(&field, &g, *p).1.normalize_or_zero();
                let along = (mean - *p) * 0.5;
                onto(&field, &g, *p + along - up * along.dot(up))
            }).collect();
        }
        // onto the mesh itself: the field is only about right between its samples
        let near = |p: DVec3| skin.nearest(p, 2.0 * EVERY as f64 * step).map_or(p, |n| n.at);
        let to: Vec<DVec3> = c.points.par_iter().map(|p| near(*p)).collect();
        c.points.clone_from(&to);
        for _ in 0..fit {
            let now = c.surface_points();
            c.points.iter_mut().zip(now).zip(&to).for_each(|((p, q), t)| *p += *t - q);
        }
        c.check()?;
        let m = c.mesh(3);
        let form = TriMesh { positions: m.points.iter().map(|p| p.as_vec3().to_array()).collect(), indices: m.triangles.concat() };
        let bad = crossings(&form, EVERY as f64 * step / 8.0).len();
        let back = Surface::new(&form).ok_or("the form has no surface")?;
        let far = |s: &Surface, p: DVec3| s.nearest(p, f64::INFINITY).map_or(0.0, |n| n.off.abs());
        let mut off: Vec<f64> = m.points.par_iter().map(|p| far(&skin, *p)).collect();
        // what of the mesh the form misses, but for the crumbs left out
        if crumbs == 0 {
            off.par_extend(mesh.positions.par_iter().map(|p| far(&back, DVec3::from(p.map(f64::from)))));
        }
        let rms = (off.iter().map(|d| d * d).sum::<f64>() / off.len() as f64).sqrt();
        let o = Organic { cage: c, rms, most: off.iter().copied().fold(0.0, f64::max), crumbs, holes };
        if best.as_ref().is_none_or(|(b, was)| (bad, o.rms) < (*b, was.rms)) {
            best = Some((bad, o));
        }
        if bad == 0 {
            break;
        }
    }
    match best {
        Some((0, o)) => Ok(o),
        _ => Err("a form of this mesh would go through itself: ask for more faces along the longest side, or smooth the mesh first".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What of a field is below 0, as a mesh.
    fn sculpted(lo: DVec3, hi: DVec3, step: f64, f: impl Fn(DVec3) -> f64) -> TriMesh {
        let n = ((hi - lo) / step).to_array().map(|v| v.ceil() as usize + 1);
        let v: Vec<f32> = (0..n[0] * n[1] * n[2]).map(|e| -f(lo + DVec3::new((e % n[0]) as f64, (e / n[0] % n[1]) as f64, (e / n[0] / n[1]) as f64) * step) as f32).collect();
        construct_mesh::lattice::from_field(&v, lo, step, n).0
    }

    fn made(m: &TriMesh, across: usize) -> Organic {
        organic(m, across, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn a_ball_and_a_ring_come_out_true() {
        let ball = sculpted(DVec3::splat(-12.0), DVec3::splat(12.0), 0.5, |p| p.length() - 10.0);
        let o = made(&ball, 12);
        println!("ball: {} faces, rms {:.4}, most {:.4}, volume {:.2}", o.cage.faces.len(), o.rms, o.most, o.cage.mesh(4).volume());
        assert!((o.cage.mesh(4).volume() / (4.0 / 3.0 * std::f64::consts::PI * 1000.0) - 1.0).abs() < 0.005);
        assert!(o.most < 0.1 && o.crumbs == 0);
        let ring = sculpted(DVec3::new(-20.0, -20.0, -6.0), DVec3::new(20.0, 20.0, 6.0), 0.5, |p| (p.truncate().length() - 14.0).hypot(p.z) - 4.0);
        let o = made(&ring, 30);
        println!("ring: {} faces, rms {:.4}, most {:.4}", o.cage.faces.len(), o.rms, o.most);
        assert!((o.cage.mesh(4).volume() / (2.0 * std::f64::consts::PI.powi(2) * 14.0 * 16.0) - 1.0).abs() < 0.005 && o.most < 0.15);
        // half as fine is much further off (and finer than this, the facets of the mesh itself are the limit)
        assert!(made(&ring, 15).rms > 3.0 * o.rms);
    }

    /// Three balls melted together, with a handle: noise of a scan is smoothed away.
    #[test]
    fn something_sculpted_with_noise_is_followed() {
        let f = |p: DVec3| {
            let d = [(DVec3::new(-8.0, 0.0, 0.0), 7.0), (DVec3::new(6.0, 2.0, 0.0), 9.0), (DVec3::new(2.0, 0.0, 11.0), 5.0)].map(|(c, r)| p.distance(c) - r);
            let k = 2.0;
            let melted = -k * d.iter().map(|d| (-d / k).exp()).sum::<f64>().ln();
            let handle = (((p.x - 14.0).hypot(p.z - 8.0) - 7.0).hypot(p.y)) - 2.2;
            melted.min(handle)
        };
        let mut m = sculpted(DVec3::new(-20.0, -12.0, -12.0), DVec3::new(26.0, 14.0, 20.0), 0.5, f);
        let mut x = 7u32;
        for v in m.positions.iter_mut().flatten() {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            *v += ((x >> 8) as f32 / 16_777_216.0 - 0.5) * 0.1;
        }
        let o = made(&m, 40);
        println!("sculpted: {} faces, rms {:.4}, most {:.4}", o.cage.faces.len(), o.rms, o.most);
        assert!(o.rms < 0.08 && o.most < 0.8);
        // the hole of the handle is still there: V - E + F of one hole is 0
        let edges = o.cage.faces.len() * 2;
        assert_eq!(o.cage.points.len() + o.cage.faces.len(), edges);
    }

    #[test]
    fn what_cannot_be_made_is_said() {
        let no = AtomicBool::new(false);
        let mut ball = sculpted(DVec3::splat(-12.0), DVec3::splat(12.0), 1.0, |p| p.length() - 10.0);
        assert!(organic(&ball, 3, &no).unwrap_err().contains("faces along"));
        assert!(organic(&ball, 95, &no).unwrap_err().contains("fewer"));
        assert_eq!(organic(&ball, 12, &AtomicBool::new(true)).unwrap_err(), construct_fea::STOPPED);
        let hollow = sculpted(DVec3::splat(-12.0), DVec3::splat(12.0), 0.5, |p| (p.length() - 8.0).abs() - 2.0);
        assert!(organic(&hollow, 24, &no).unwrap_err().contains("hollow"));
        let sheet = sculpted(DVec3::new(-20.0, -20.0, -2.0), DVec3::new(20.0, 20.0, 2.0), 0.25, |p| (p.x.abs() - 18.0).max(p.y.abs() - 18.0).max(p.z.abs() - 0.3));
        println!("{:?}", organic(&sheet, 8, &no).map(|o| (o.rms, o.most)));
        // a hole is closed, and told
        ball.indices.truncate(ball.indices.len() - 3);
        let o = organic(&ball, 12, &no).unwrap();
        assert!(o.holes == 1 && o.most < 0.3, "{} {}", o.holes, o.most);
        // three sides along one edge are no hole
        let n = ball.positions.len() as u32;
        ball.positions.push([0.0, 0.0, 30.0]);
        let (a, b) = (ball.indices[0], ball.indices[1]);
        ball.indices.extend([a, b, n]);
        println!("{:?}", organic(&ball, 12, &no).map(|o| (o.rms, o.most, o.holes)));
    }
}
