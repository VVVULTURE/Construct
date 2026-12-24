//! The example part filled with elements that follow its surface, and studied under its own weight.

use construct_fea::{Load, Material, SlidingSupport, Study, solve, solve_on_surface, tetrahedra};
use construct_model::engine::Engine;
use glam::DVec3;

#[test]
fn the_example_bracket_is_filled_and_studied() {
    let doc = construct_io::from_bytes(include_bytes!("../../../examples/bracket.construct")).unwrap();
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    let sc = e.recompute(&doc);
    let b = &sc.bodies[0].mesh;
    let part = construct_mesh::TriMesh { positions: b.positions.clone(), indices: b.indices.clone() }.welded(1e-4);
    let a = construct_mesh::analyse(&part, 45.0);
    assert!(a.watertight());
    for (size, off) in [(6.0, 0.02), (3.0, 0.002)] {
        let m = tetrahedra(&part, size).unwrap();
        println!("{size}: {} elements, volume {:.1} of {:.1}, form {:.2}", m.tets.len(), m.volume(), a.volume, m.least_form());
        assert!((m.volume() / a.volume - 1.0).abs() < off && m.least_form() > 0.0);
    }
    // stood on its lowest face, under a hundred times its weight: what it carries is that weight
    let low = a.bbox_min.z;
    let foot: Vec<[DVec3; 3]> = (0..part.triangle_count()).map(|t| part.tri(t)).filter(|t| t.iter().all(|p| p.z < low + 1e-3)).collect();
    let mut s = Study::new(Material::STEEL, 3.0);
    s.sliding = vec![SlidingSupport::new(foot, true, true, true)];
    s.loads = vec![Load::Gravity { acceleration: DVec3::Z * -981_000.0 }];
    let r = solve_on_surface(&part, &s).unwrap();
    let c = solve(&part, &Study { cell: 1.5, ..s.clone() }).unwrap();
    println!("moves {:.3e} and on cubes {:.3e} mm, highest {:.3} and {:.3} MPa, mass {:.2} and {:.2} g, {:?}", r.max_displacement, c.max_displacement, r.max_von_mises, c.max_von_mises, r.mass_g, c.mass_g, r.notes);
    assert!(r.at.converged && (r.max_displacement / c.max_displacement - 1.0).abs() < 0.1);
    assert!((r.mass_g / (a.volume * 7.85e-3) - 1.0).abs() < 0.002);
    // for a comparison with CalculiX, which is run by hand: the file, and the answer at each node
    if let Ok(to) = std::env::var("CCX_OUT") {
        std::fs::write(format!("{to}/bracket.inp"), construct_fea::calculix(&part, &s).unwrap()).unwrap();
        let own: String = r.at.displacement.iter().zip(&r.at.stress).map(|(u, v)| format!("{:e} {:e} {:e} {}\n", u.x, u.y, u.z, v.iter().map(|x| format!("{x:e}")).collect::<Vec<_>>().join(" "))).collect();
        std::fs::write(format!("{to}/bracket.own"), own).unwrap();
    }
}

/// A bar of 10 × 10, 60 long or as said, with a hole of 5 through its middle, pulled by 1000 N.
fn bar(cell: &str) -> (construct_model::Document, construct_model::engine::Scene) {
    bar_of(60, cell)
}

fn bar_of(long: u32, cell: &str) -> (construct_model::Document, construct_model::engine::Scene) {
    use construct_model::command::{Command, History};
    let text = r#"[
        {"cmd":"add_feature","kind":{"Primitive":{"kind":{"Box":{"x":"LONG","y":"10","z":"10"}},"plane":{"Origin":"XY"},"origin":["0","0","0"],"op":"NewBody","targets":[]}}},
        {"cmd":"add_feature","kind":{"Primitive":{"kind":{"Cylinder":{"radius":"2.5","height":"20"}},"plane":{"Origin":"XY"},"origin":["HALF","5","-5"],"op":"Cut","targets":[[1,0]]}}},
        {"cmd":"set_studies","studies":[{"name":"Pull","body":[1,0],"cell":"CELL","fixed":[{"body":[1,0],"name":"f1:-x"}],"loads":[{"Force":{"faces":[{"body":[1,0],"name":"f1:+x"}],"force":["1000","0","0"]}}]}]}]"#;
    let mut doc = construct_model::Document::new("bar");
    let all: Vec<Command> = serde_json::from_str(&text.replace("CELL", cell).replace("LONG", &long.to_string()).replace("HALF", &(long / 2).to_string())).unwrap();
    History::new().apply_all(&mut doc, "bar", &all).unwrap();
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    let sc = e.recompute(&doc);
    assert_eq!(sc.errors(), 0);
    (doc, sc)
}

/// A study of an earlier version says nothing of its elements, and takes the best there are; it can ask for
/// one kind; and where those on the surface cannot be, it says why it took cubes.
#[test]
fn a_study_takes_the_best_elements_it_can() {
    use construct_fea::Kind;
    use construct_model::StudyElements;
    let (doc, sc) = bar("1 mm");
    let mut st = doc.studies[0].clone();
    assert_eq!(st.elements, StudyElements::Auto);
    let text = serde_json::to_string(&st).unwrap();
    assert!(!text.contains("elements"), "a design is read by earlier versions as it was: {text}");
    let of = |st: &construct_model::StressStudy| construct_io::stress_answer(&sc, &doc, st);
    let best = of(&st).unwrap();
    // the net section carries 20 MPa, the hole makes 2.156 times that (Pilkey, as in tet.rs, d/D = 0.5)
    println!("{} {:.2} of 43.1 MPa, {:?}", best.made_with(), best.max_von_mises, best.notes);
    assert!(best.kind == Kind::Surface && (best.max_von_mises / 43.1 - 1.0).abs() < 0.12);
    assert!((best.mass_g / ((6000.0 - 62.5 * std::f64::consts::PI) * 7.85e-3) - 1.0).abs() < 0.005);
    st.elements = StudyElements::Cubes;
    let cubes = of(&st).unwrap();
    assert!(cubes.kind == Kind::Cubes && cubes.notes.is_empty());
    assert_eq!(cubes.max_von_mises, construct_io::stress(&sc, &doc, &st).unwrap().max_von_mises);
    assert!(serde_json::from_str::<construct_model::StressStudy>(&serde_json::to_string(&st).unwrap()).unwrap() == st);
    // larger than the part is thick: elements on the surface miss too much of it, cubes do not care
    let (doc, sc) = bar("9 mm");
    let mut st = doc.studies[0].clone();
    let of = |st: &construct_model::StressStudy| construct_io::stress_answer(&sc, &doc, st);
    st.elements = StudyElements::Surface;
    match of(&st) {
        Ok(a) => assert!(!a.notes.is_empty(), "so large elements are not right without a word"),
        Err(e) => {
            st.elements = StudyElements::Auto;
            let a = of(&st).unwrap();
            assert!(a.kind == Kind::Cubes && a.notes[0].contains(&e), "{:?}", a.notes);
        }
    }
    // what is wrong with the study is said whichever is asked for
    for e in [StudyElements::Auto, StudyElements::Cubes, StudyElements::Surface] {
        assert!(of(&construct_model::StressStudy { fixed: vec![], elements: e, ..st.clone() }).err().is_some_and(|e| e.contains("held fixed")));
    }
}

/// Beside its hole the bar is 2.5 thick. Elements of 3 once left that out: its halves turned on six nodes, it moved
/// 0.0094 mm where 0.00537 is right (with elements of 0.7 and by CalculiX with those of 1), and said 151 MPa.
/// Now each size gives the movement or no answer, with the place; and a study that may takes cubes then.
#[test]
fn walls_beside_a_hole_are_there_or_told() {
    use construct_model::StudyElements;
    let mut refused = 0;
    for cell in ["5 mm", "4 mm", "3.5 mm", "3 mm", "2.4 mm", "2 mm"] {
        let (doc, sc) = bar_of(100, cell);
        let mut st = doc.studies[0].clone();
        st.elements = StudyElements::Surface;
        match construct_io::stress_answer(&sc, &doc, &st) {
            Ok(a) => {
                println!("{cell}: moves {:.6} mm, {:.1} MPa", a.max_displacement, a.max_von_mises);
                assert!((a.max_displacement / 0.005_374 - 1.0).abs() < 0.03 && a.max_von_mises < 1.15 * 43.1, "{cell}: {} {}", a.max_displacement, a.max_von_mises);
            }
            Err(e) => {
                println!("{cell}: {e}");
                assert!(e.contains("leave out a thin wall near (") || e.contains("by an edge or a corner alone"), "{e}");
                refused += 1;
                if refused == 1 {
                    st.elements = StudyElements::Auto;
                    let a = construct_io::stress_answer(&sc, &doc, &st).unwrap();
                    assert!(a.kind == construct_fea::Kind::Cubes && a.notes[0].contains(&e), "{:?}", a.notes);
                }
            }
        }
    }
    assert!(refused < 5, "small elements are enough");
}
