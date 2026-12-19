//! Bodies laid out on the printer's bed: each stood on it, turned about the upright and kept
//! apart, then one mesh to slice.

use super::*;
use crate::nest::{NestPart, NestSettings, nest};

#[derive(Debug, Clone, PartialEq)]
pub struct PlateSettings {
    /// How many of each body.
    pub copies: usize,
    /// Gap between parts (mm).
    pub gap: f64,
    /// Turn each body to the way up that needs least support first.
    pub orient: bool,
}

impl Default for PlateSettings {
    fn default() -> Self {
        PlateSettings { copies: 1, gap: 5.0, orient: false }
    }
}

#[derive(Debug, Clone)]
pub struct Plate {
    /// Everything, in bed coordinates, standing on z = 0.
    pub mesh: TriMesh,
    /// Each copy placed: its body's name and the triangles it has in `mesh`.
    pub parts: Vec<(String, std::ops::Range<usize>)>,
    pub bed: [f64; 2],
}

/// Lays out `copies` of every body. Refused, naming what is left over, when they do not all fit.
pub fn arrange(bodies: &[(String, TriMesh)], s: &Settings, p: &PlateSettings) -> Result<Plate, String> {
    if !(p.gap >= 0.0 && p.gap.is_finite()) {
        return Err("the gap cannot be negative".into());
    }
    let parts: Vec<NestPart> = bodies
        .iter()
        .filter(|b| !b.1.indices.is_empty())
        .map(|(name, m)| {
            let mesh = match p.orient.then(|| construct_mesh::best_orientation(m, 45.0)).flatten() {
                Some(o) => construct_mesh::rotated(m, &o),
                None => m.clone(),
            };
            NestPart { name: name.clone(), mesh, qty: p.copies }
        })
        .collect();
    if parts.is_empty() || p.copies == 0 {
        return Err("nothing to print".into());
    }
    let n = nest(&parts, &NestSettings { sheet: s.bed, spacing: p.gap, ..Default::default() })?;
    if !n.unplaced.is_empty() {
        let left: Vec<String> = n.unplaced.iter().map(|(i, k)| if *k > 1 { format!("{k} × {}", parts[*i].name) } else { parts[*i].name.clone() }).collect();
        return Err(format!("the {} × {} mm bed has no room for {}", s.bed[0], s.bed[1], left.join(", ")));
    }
    let mut out = Plate { mesh: TriMesh::default(), parts: vec![], bed: s.bed };
    for pl in &n.placements {
        let m = &parts[pl.part].mesh;
        let floor = m.positions.iter().map(|q| q[2]).fold(f32::INFINITY, f32::min);
        let (base, first) = (out.mesh.positions.len() as u32, out.mesh.indices.len() / 3);
        out.mesh.positions.extend(m.positions.iter().map(|q| {
            let at = pl.apply(DVec2::new(q[0] as f64, q[1] as f64));
            [at.x as f32, at.y as f32, q[2] - floor]
        }));
        out.mesh.indices.extend(m.indices.iter().map(|i| i + base));
        out.parts.push((parts[pl.part].name.clone(), first..out.mesh.indices.len() / 3));
    }
    // the middle of it all over the middle of the bed, as the slicer puts it
    for k in 0..2 {
        let (lo, hi) = out.mesh.positions.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), q| (a.min(q[k]), b.max(q[k])));
        let by = s.bed[k] as f32 / 2.0 - (lo + hi) / 2.0;
        out.mesh.positions.iter_mut().for_each(|q| q[k] += by);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(at: [f32; 3], d: [f32; 3]) -> TriMesh {
        let positions = (0..8).map(|i| [at[0] + d[0] * (i & 1) as f32, at[1] + d[1] * (i >> 1 & 1) as f32, at[2] + d[2] * (i >> 2) as f32]).collect();
        TriMesh { positions, indices: vec![0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5] }
    }

    fn bounds(p: &Plate, i: usize) -> ([f32; 3], [f32; 3]) {
        let r = &p.parts[i].1;
        p.mesh.indices[r.start * 3..r.end * 3].iter().map(|k| p.mesh.positions[*k as usize]).fold(([f32::MAX; 3], [f32::MIN; 3]), |(a, b), q| (std::array::from_fn(|k| a[k].min(q[k])), std::array::from_fn(|k| b[k].max(q[k]))))
    }

    /// Bodies that stand in each other in the design come out apart, on the bed, as many as
    /// asked for, and slice together to the plastic they hold.
    #[test]
    fn bodies_are_laid_out_apart_on_the_bed() {
        let bodies = vec![("base".to_string(), block([0.0, 0.0, 30.0], [40.0, 20.0, 4.0])), ("pin".to_string(), block([5.0, 5.0, -10.0], [10.0, 10.0, 6.0]))];
        let s = Settings { bed: [120.0, 100.0], infill_density: 1.0, ..Default::default() };
        let p = arrange(&bodies, &s, &PlateSettings { copies: 3, gap: 5.0, orient: false }).unwrap();
        assert_eq!(p.parts.iter().filter(|x| x.0 == "pin").count(), 3);
        assert_eq!((p.parts.len(), p.mesh.indices.len()), (6, 6 * 36));
        for i in 0..6 {
            let (a, b) = bounds(&p, i);
            assert!(a[2] == 0.0 && a[0] >= 0.0 && a[1] >= 0.0 && b[0] <= 120.0 && b[1] <= 100.0, "{a:?} {b:?}");
            for j in 0..i {
                let (c, d) = bounds(&p, j);
                let apart = (0..2).map(|k| (c[k] - b[k]).max(a[k] - d[k]).max(0.0).powi(2)).sum::<f32>().sqrt();
                assert!(apart >= 5.0 - 1e-3, "{i} and {j} are {apart} apart");
            }
        }
        let mid: Vec<f32> = (0..2).map(|k| p.mesh.positions.iter().fold((f32::MAX, f32::MIN), |(a, b), q| (a.min(q[k]), b.max(q[k])))).map(|(a, b)| (a + b) / 2.0).collect();
        assert!((mid[0] - 60.0).abs() < 1e-3 && (mid[1] - 50.0).abs() < 1e-3, "{mid:?}");
        let (_, st) = gcode(&slice(&p.mesh, &s).unwrap());
        let want = 3.0 * (40.0 * 20.0 * 4.0 + 10.0 * 10.0 * 6.0);
        assert!((st.volume - want).abs() < want * 0.06, "{} of {want}", st.volume);
    }

    #[test]
    fn what_does_not_fit_is_named_and_orienting_lays_parts_down() {
        let tall = vec![("post".to_string(), block([0.0; 3], [10.0, 10.0, 60.0]))];
        let s = Settings { bed: [50.0, 50.0], ..Default::default() };
        let e = arrange(&tall, &s, &PlateSettings { copies: 20, ..Default::default() }).unwrap_err();
        assert!(e.contains("no room for") && e.contains("post"), "{e}");
        let s = Settings { bed: [100.0, 100.0], ..Default::default() };
        let top = |orient| bounds(&arrange(&tall, &s, &PlateSettings { orient, ..Default::default() }).unwrap(), 0).1[2];
        assert!((top(false) - 60.0).abs() < 1e-4 && (top(true) - 10.0).abs() < 1e-3, "{}", top(true));
        assert!(arrange(&[], &s, &Default::default()).is_err());
    }
}
