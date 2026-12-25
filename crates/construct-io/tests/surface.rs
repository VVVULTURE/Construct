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
/// Now smaller ones are taken by themselves, with a note, and the stress at the hole is that of the handbook.
#[test]
fn walls_beside_a_hole_are_there() {
    for (cell, smaller) in [("3 mm", true), ("2.4 mm", false)] {
        let (doc, sc) = bar_of(100, cell);
        let mut st = doc.studies[0].clone();
        st.elements = construct_model::StudyElements::Surface;
        let a = construct_io::stress_answer(&sc, &doc, &st).unwrap();
        println!("{cell}: {}, moves {:.6} mm, {}, {:?}", a.made_with(), a.max_displacement, a.highest(), a.notes);
        assert!((a.max_displacement / 0.005_374 - 1.0).abs() < 0.005, "{cell}: {}", a.max_displacement);
        assert!((a.max_von_mises / 43.1 - 1.0).abs() < 0.05, "{cell}: {}", a.max_von_mises);
        assert_eq!(a.notes.iter().any(|n| n.contains("were taken, as those of")), smaller);
        // the highest is at the hole, half the bar away from what is held
        assert!(a.elsewhere.is_none(), "{}", a.highest());
        // settled, so no word of doubt though its wall is two elements thick
        assert!(a.doubt.is_none() && !a.notes.iter().any(|n| n.contains("through it")), "{:?}", a.notes);
    }
}

/// A cylinder that goes over into a cone by a slight edge of 15 degrees: by the model it is an edge, though the mesh's
/// triangles bend less there than an edge has to; and its round faces have none, however coarse. Elements that know
/// have their nodes on it.
#[test]
fn edges_are_those_of_the_model() {
    use construct_model::command::{Command, History};
    let text = r#"[
        {"cmd":"add_feature","kind":{"Primitive":{"kind":{"Cylinder":{"radius":"10","height":"10"}},"plane":{"Origin":"XY"},"origin":["0","0","0"],"op":"NewBody","targets":[]}}},
        {"cmd":"add_feature","kind":{"Primitive":{"kind":{"Cone":{"r1":"10","r2":"7.3205","height":"10"}},"plane":{"Origin":"XY"},"origin":["0","0","10"],"op":"Join","targets":[[1,0]]}}}]"#;
    let mut doc = construct_model::Document::new("edge");
    let all: Vec<Command> = serde_json::from_str(text).unwrap();
    History::new().apply_all(&mut doc, "edge", &all).unwrap();
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    let sc = e.recompute(&doc);
    assert_eq!(sc.errors(), 0);
    let b = &sc.bodies[0].mesh;
    let edges = construct_io::real_edges(b).unwrap();
    // three rims, all of each and nothing else
    let on = |r: f64, z: f64| edges.iter().filter(|e| e.iter().all(|p| (p.z - z).abs() < 1e-4 && (p.x.hypot(p.y) - r).abs() < 1e-3)).map(|e| e[0].distance(e[1])).sum::<f64>();
    let whole = |r: f64| std::f64::consts::TAU * r;
    println!("{} pieces: {:.2} {:.2} {:.2} of {:.2} {:.2} {:.2}", edges.len(), on(10.0, 0.0), on(10.0, 10.0), on(7.3205, 20.0), whole(10.0), whole(10.0), whole(7.3205));
    for (r, z) in [(10.0, 0.0), (10.0, 10.0), (7.3205, 20.0)] {
        assert!((on(r, z) / whole(r) - 1.0).abs() < 0.02);
    }
    assert!((edges.iter().map(|e| e[0].distance(e[1])).sum::<f64>() / (2.0 * whole(10.0) + whole(7.3205)) - 1.0).abs() < 0.02);
    // and what that does to the elements: how far sides cut across the edge
    let part = construct_mesh::TriMesh { positions: b.positions.clone(), indices: b.indices.clone() }.welded(1e-4);
    let foot: Vec<[DVec3; 3]> = (0..part.triangle_count()).map(|t| part.tri(t)).filter(|t| t.iter().all(|p| p.z < 1e-3)).collect();
    let mut s = Study::new(Material::STEEL, 2.5);
    s.fixed = vec![foot];
    s.loads = vec![Load::Gravity { acceleration: DVec3::Z * -9810.0 }];
    let across = |s: &Study| {
        let m = solve_on_surface(&part, s).unwrap().mesh;
        let nodes = m.nodes.iter().filter(|p| (p.z - 10.0).abs() < 1e-3 && (p.x.hypot(p.y) - 10.0).abs() < 0.06).count();
        let cut = m.sides.iter().filter(|s| { let z = [0, 1, 2].map(|k| { let p = m.nodes[s[k] as usize]; if p.x.hypot(p.y) > 7.4 { p.z - 10.0 } else { 0.0 } }); z.iter().any(|z| *z > 0.05) && z.iter().any(|z| *z < -0.05) }).count();
        (nodes, cut)
    };
    let (without, with) = (across(&s), across(&Study { edges: Some(edges), ..s.clone() }));
    println!("nodes on it and sides across it: {without:?} without, {with:?} with the model's edges");
    assert!(with.0 > 40 && with.1 * 3 < without.1, "{without:?} {with:?}");
}
