//! A static study as an input file of CalculiX, the free finite element solver, to work the same elements,
//! supports and loads out a second time. Its ten-node tetrahedron C3D10 numbers its nodes as [`TetMesh`] does.

use super::surface::{Ready, ready};
use super::*;
use std::fmt::Write;

/// The study as [`solve_on_surface`] works it out, in mm, N and MPa: the loads as forces on the nodes.
/// The elements are all about as long as asked for, without the smaller ones of [`solve_finer`].
pub fn calculix(part: &TriMesh, study: &Study) -> Result<String, String> {
    let r = ready(part, study)?;
    Ok(written(&r, &study.material))
}

pub(crate) fn written(r: &Ready, m: &Material) -> String {
    let mut s = String::from("** A static study from Construct. Units: mm, N, MPa.\n** Supports hold nodes, loads are forces on nodes.\n*NODE, NSET=NALL\n");
    // (a number may have no more than 20 characters)
    for (n, p) in r.fill.mesh.nodes.iter().enumerate() {
        let _ = writeln!(s, "{}, {:.11e}, {:.11e}, {:.11e}", n + 1, p.x, p.y, p.z);
    }
    s += "*ELEMENT, TYPE=C3D10, ELSET=EALL\n";
    for (e, t) in r.fill.mesh.tets.iter().enumerate() {
        let _ = write!(s, "{}", e + 1);
        t.iter().for_each(|n| { let _ = write!(s, ", {}", n + 1); });
        s.push('\n');
    }
    let _ = writeln!(s, "*MATERIAL, NAME=PART\n*ELASTIC\n{:.11e}, {:.11e}", m.youngs, m.poisson);
    if r.warm.is_some() {
        let _ = writeln!(s, "*EXPANSION, ZERO=0\n{:.11e}", m.expansion);
    }
    s += "*SOLID SECTION, ELSET=EALL, MATERIAL=PART\n";
    if r.warm.is_some() {
        s += "*INITIAL CONDITIONS, TYPE=TEMPERATURE\nNALL, 0\n";
    }
    s += "*BOUNDARY\n";
    for (n, a, v) in &r.given {
        let _ = writeln!(s, "{}, {}, {}, {v:.11e}", n + 1, a + 1, a + 1);
    }
    s += "*STEP\n*STATIC\n";
    if let Some(w) = &r.warm {
        s += "*TEMPERATURE\n";
        for (n, t) in w.iter().enumerate() {
            let _ = writeln!(s, "{}, {t:.11e}", n + 1);
        }
    }
    if r.force.iter().any(|f| *f != DVec3::ZERO) {
        s += "*CLOAD\n";
        for (n, f) in r.force.iter().enumerate() {
            for (a, v) in f.to_array().into_iter().enumerate().filter(|v| v.1 != 0.0) {
                let _ = writeln!(s, "{}, {}, {v:.11e}", n + 1, a + 1);
            }
        }
    }
    s += "*NODE PRINT, NSET=NALL\nU\n*NODE FILE\nU\n*EL FILE\nS\n*END STEP\n";
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read back, the file has the elements, supports and forces of the study, each once.
    #[test]
    fn the_file_says_what_the_study_does() {
        let part = super::super::fill::tests::block(DVec3::ZERO, DVec3::new(30.0, 10.0, 10.0));
        let end = |x: f64| -> Patch { (0..part.triangle_count()).map(|t| part.tri(t)).filter(|t| t.iter().all(|p| (p.x - x).abs() < 1e-6)).collect() };
        let mut st = Study::new(Material::STEEL, 4.0);
        st.fixed = vec![end(0.0)];
        st.loads = vec![Load::Force { patch: end(30.0), force: DVec3::new(100.0, 0.0, -7.0) }];
        let plain = calculix(&part, &st).unwrap();
        assert!(!plain.contains("TEMPERATURE") && !plain.contains("EXPANSION"));
        st.temperature = Some(TemperatureField::Uniform(50.0));
        let text = calculix(&part, &st).unwrap();
        let r = ready(&part, &st).unwrap();
        let mut by: std::collections::HashMap<&str, Vec<Vec<f64>>> = Default::default();
        let mut card = "";
        for l in text.lines().filter(|l| !l.starts_with("**")) {
            assert!(l.len() <= 132 && l.split(',').all(|v| l.starts_with('*') || v.trim().len() <= 20), "{l}");
            match l.strip_prefix('*') {
                Some(c) => card = c.split(',').next().unwrap(),
                None => by.entry(card).or_default().push(l.split(',').map(|v| v.trim().parse().unwrap_or(f64::NAN)).collect()),
            }
        }
        assert_eq!((by["NODE"].len(), by["ELEMENT"].len(), by["BOUNDARY"].len()), (r.fill.mesh.nodes.len(), r.fill.mesh.tets.len(), r.given.len()));
        for (l, p) in by["NODE"].iter().zip(&r.fill.mesh.nodes) {
            assert!(DVec3::new(l[1], l[2], l[3]).distance(*p) < 1e-9);
        }
        for (l, t) in by["ELEMENT"].iter().zip(&r.fill.mesh.tets) {
            assert!(l[1..].iter().zip(t).all(|(a, b)| *a == (*b + 1) as f64) && l.len() == 11);
        }
        // held is just the end at x = 0, all ways
        assert!(by["BOUNDARY"].iter().all(|l| r.fill.mesh.nodes[l[0] as usize - 1].x.abs() < 1e-6 && l[1] == l[2] && l[3] == 0.0));
        assert_eq!(by["BOUNDARY"].len(), 3 * r.fill.mesh.nodes.iter().filter(|p| p.x.abs() < 1e-6).count());
        let mut sum = [0.0; 3];
        by["CLOAD"].iter().for_each(|l| sum[l[1] as usize - 1] += l[2]);
        assert!((sum[0] - 100.0).abs() < 1e-6 && sum[1].abs() < 1e-6 && (sum[2] + 7.0).abs() < 1e-6, "{sum:?}");
        assert_eq!((by["ELASTIC"][0].clone(), by["EXPANSION"][0][0]), (vec![200_000.0, 0.3], 12e-6));
        assert!(by["TEMPERATURE"].len() == r.fill.mesh.nodes.len() && by["TEMPERATURE"].iter().all(|l| l[1] == 50.0));
    }

    /// Beside a held edge, where stress has no bounds, that of the nodes further on is still right: a bar held at one
    /// end, pushed at the other and warmed. With elements of a third the size this program and CalculiX 2.24 both
    /// have about 79, 63 and 50 MPa at these places of its edge.
    #[test]
    fn a_held_edge_does_not_spoil_the_stress_beside_it() {
        let bar = super::super::fill::tests::block(DVec3::ZERO, DVec3::new(60.0, 10.0, 10.0));
        let end = |x: f64| -> Patch { (0..bar.triangle_count()).map(|t| bar.tri(t)).filter(|t| t.iter().all(|p| (p.x - x).abs() < 1e-6)).collect() };
        let mut st = Study::new(Material::STEEL, 3.0);
        st.fixed = vec![end(0.0)];
        st.loads = vec![Load::Force { patch: end(60.0), force: DVec3::new(0.0, 0.0, -100.0) }];
        st.temperature = Some(TemperatureField::Uniform(40.0));
        let r = solve_on_surface(&bar, &st).unwrap();
        for (x, right) in [(3.35, 79.0), (4.93, 63.0), (6.43, 50.0)] {
            let n = (0..r.mesh.nodes.len()).min_by(|a, b| { let far = |n: &usize| r.mesh.nodes[*n].distance(DVec3::new(x, 0.0, 10.0)); far(a).total_cmp(&far(b)) }).unwrap();
            println!("{}: {:.1} of {right} MPa", r.mesh.nodes[n], r.at.von_mises[n]);
            assert!(r.mesh.nodes[n].distance(DVec3::new(x, 0.0, 10.0)) < 0.1 && (r.at.von_mises[n] / right - 1.0).abs() < 0.15);
        }
    }

    /// Puts studies out for CalculiX to work out, with this program's answers beside them. `CCX_OUT` names the folder.
    #[test]
    #[ignore = "writes files for CalculiX, which is run by hand"]
    fn write_studies_for_calculix() {
        let to = std::path::PathBuf::from(std::env::var("CCX_OUT").expect("CCX_OUT names a folder"));
        let put = |name: &str, part: &TriMesh, st: &Study| {
            let r = ready(part, st).unwrap();
            std::fs::write(to.join(format!("{name}.inp")), written(&r, &st.material)).unwrap();
            let a = solve_on_surface(part, st).unwrap();
            let mut s = String::new();
            for (u, v) in a.at.displacement.iter().zip(&a.at.stress) {
                let _ = writeln!(s, "{:e} {:e} {:e} {:e} {:e} {:e} {:e} {:e} {:e}", u.x, u.y, u.z, v[0], v[1], v[2], v[3], v[4], v[5]);
            }
            std::fs::write(to.join(format!("{name}.own")), s).unwrap();
            println!("{name}: {} nodes, {} elements, {:.3} MPa", a.mesh.nodes.len(), a.mesh.tets.len(), a.max_von_mises);
        };
        let pick = |m: &TriMesh, f: &dyn Fn(DVec3) -> bool| -> Patch { (0..m.triangle_count()).map(|t| m.tri(t)).filter(|t| t.iter().all(|p| f(*p))).collect() };
        // a bar bent by a force at its end, once also warmed
        let bar = super::super::fill::tests::block(DVec3::ZERO, DVec3::new(60.0, 10.0, 10.0));
        let mut st = Study::new(Material::STEEL, 3.0);
        st.fixed = vec![pick(&bar, &|p| p.x < 1e-6)];
        st.loads = vec![Load::Force { patch: pick(&bar, &|p| p.x > 60.0 - 1e-6), force: DVec3::new(0.0, 0.0, -100.0) }];
        put("bar", &bar, &st);
        st.temperature = Some(TemperatureField::Uniform(40.0));
        put("warm", &bar, &st);
        // a tube under pressure from inside, held at its lower end
        let tube = super::super::fill::tests::turned(&[(10.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0)], 96);
        let mut st = Study::new(Material::STEEL, 2.0);
        st.fixed = vec![pick(&tube, &|p| p.z.abs() < 1e-6)];
        st.loads = vec![Load::Pressure { patch: pick(&tube, &|p| p.x.hypot(p.y) < 10.5), pressure: 100.0 }];
        put("tube", &tube, &st);
    }
}
