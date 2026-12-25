//! What a body of bicubic patches weighs, from the patches themselves: by Gauss's rule in every
//! span, which leaves nothing out, and in a small part of the time a fine mesh takes.

use construct_geom::{MassProps, PatchFace, Patchwork};
use glam::DVec3;

/// Four places in a span and what they count, for a span one long.
const GAUSS: [(f64, f64); 4] = [(0.069_431_844_202_973_71, 0.173_927_422_568_726_93), (0.330_009_478_207_571_87, 0.326_072_577_431_273_07), (0.669_990_521_792_428_1, 0.326_072_577_431_273_07), (0.930_568_155_797_026_3, 0.173_927_422_568_726_93)];

/// How much each of the four control points of a span counts at `t`, and for the slope there.
pub(super) fn weights(spans: usize, span: usize, t: f64) -> ([f64; 4], [f64; 4]) {
    let knot = |i: usize| (i as f64 - 3.0).clamp(0.0, spans as f64);
    let mut n = [1.0, 0.0, 0.0, 0.0];
    let mut low = n;
    for d in 1..=3 {
        low = n;
        let mut next = [0.0; 4];
        for i in 0..d {
            let (a, b) = (knot(span + 4 - d + i), knot(span + 4 + i));
            let x = (t - a) / (b - a);
            next[i] += n[i] * (1.0 - x);
            next[i + 1] += n[i] * x;
        }
        n = next;
    }
    let mut s = [0.0; 4];
    for i in 0..3 {
        let g = 3.0 * low[i] / (knot(span + 4 + i) - knot(span + 1 + i));
        s[i] -= g;
        s[i + 1] += g;
    }
    (n, s)
}

fn place(f: &PatchFace, u: f64, v: f64) -> DVec3 {
    let ([m, n], w) = (f.spans, f.spans[1] + 3);
    let span = |t: f64, n: usize| (t.floor().max(0.0) as usize).min(n - 1);
    let (i, j) = (span(u, m), span(v, n));
    let ((a, _), (b, _)) = (weights(m, i, u), weights(n, j, v));
    (0..4).map(|x| (0..4).map(|y| f.net[(i + x) * w + j + y] * (a[x] * b[y])).sum::<DVec3>()).sum()
}

/// `None` where the patches close nothing.
pub fn weigh(of: &Patchwork) -> Option<MassProps> {
    // near the body, so that nothing is lost far from the origin
    let mid = of.points.iter().sum::<DVec3>() / of.points.len().max(1) as f64;
    let (mut area, mut volume, mut first, mut second, mut mixed) = (0.0, 0.0, DVec3::ZERO, DVec3::ZERO, DVec3::ZERO);
    // the furthest place so far each way, and on which face
    let mut far = [(f64::NEG_INFINITY, 0, 0.0, 0.0); 6];
    for (k, f) in of.faces.iter().enumerate() {
        let w = f.spans[1] + 3;
        let [along, over] = f.spans.map(|n| (0..n).flat_map(|s| GAUSS.map(|(t, g)| (s, t, g, weights(n, s, s as f64 + t)))).collect::<Vec<_>>());
        for (i, t, gu, (a, da)) in &along {
            // the lines across, first
            let row = |by: &[f64; 4]| -> Vec<DVec3> { (0..w).map(|j| (0..4).map(|x| (f.net[(i + x) * w + j] - mid) * by[x]).sum()).collect() };
            let (here, slope) = (row(a), row(da));
            for (j, s, gv, (b, db)) in &over {
                let sum = |r: &[DVec3], by: &[f64; 4]| (0..4).map(|y| r[j + y] * by[y]).sum::<DVec3>();
                let q = sum(&here, b);
                let n = sum(&slope, b).cross(sum(&here, db)) * (gu * gv);
                area += n.length();
                volume += q.dot(n) / 3.0;
                first += q * q * n / 2.0;
                second += q * q * q * n / 3.0;
                // yz, zx, xy
                mixed += DVec3::new(q.y * q.y * q.z * n.y, q.z * q.z * q.x * n.z, q.x * q.x * q.y * n.x) / 2.0;
                for (d, b) in far.iter_mut().enumerate() {
                    let v = if d < 3 { q[d] } else { -q[d - 3] };
                    if v > b.0 {
                        *b = (v, k, *i as f64 + t, *j as f64 + s);
                    }
                }
            }
        }
    }
    if volume < 0.0 {
        (volume, first, second, mixed) = (-volume, -first, -second, -mixed);
    }
    if volume < 1e-12 {
        return None;
    }
    // on from there to where it is furthest
    let reach = far.iter().enumerate().map(|(d, (_, k, u, v))| {
        let f = &of.faces[*k];
        let much = |u: f64, v: f64| { let q = place(f, u, v); if d < 3 { q[d] } else { -q[d - 3] } };
        let ([m, n], mut u, mut v, mut step) = (f.spans.map(|s| s as f64), *u, *v, 0.25);
        let mut best = much(u, v);
        while step > 1e-7 {
            let next = [(step, 0.0), (-step, 0.0), (0.0, step), (0.0, -step)].map(|(a, b)| ((u + a).clamp(0.0, m), (v + b).clamp(0.0, n))).map(|(a, b)| (much(a, b), a, b)).into_iter().max_by(|a, b| a.0.total_cmp(&b.0));
            match next {
                Some(n) if n.0 > best => (best, u, v) = n,
                _ => step /= 2.0,
            }
        }
        best
    }).collect::<Vec<f64>>();
    let c = first / volume;
    let s = second - c * c * volume;
    let m = mixed - DVec3::new(c.y * c.z, c.z * c.x, c.x * c.y) * volume;
    Some(MassProps {
        volume,
        area,
        centroid: c + mid,
        bbox_min: -DVec3::new(reach[3], reach[4], reach[5]),
        bbox_max: DVec3::new(reach[0], reach[1], reach[2]),
        inertia: [[s.y + s.z, -m.z, -m.y], [-m.z, s.x + s.z, -m.x], [-m.y, -m.x, s.x + s.y]],
        about: false,
    })
}
