//! A recompute that is stopped leaves nothing behind that a later one could stumble over.
use construct_kernel_ogeom::{OgeomSession, Stop};
use construct_model::command::Command;
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::*;

fn engine() -> Engine {
    Engine::new(Box::new(|| Box::new(OgeomSession::new())))
}

/// What there is to see of a design.
fn looks(s: &Scene) -> String {
    let mut t = String::new();
    for b in &s.bodies {
        if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind {
            t += &format!("{} {:.6e} {:.6e} ", b.id, m.volume, m.area);
        }
        let mut names = b.face_names.clone();
        names.sort();
        t += &format!("{} {names:?} {:?}\n", b.mesh.indices.len(), b.problems);
    }
    s.status.iter().for_each(|(f, st)| t += &format!("{f} {:?} {:?}\n", st.errors, st.warnings));
    t
}

fn design() -> Document {
    let mut doc = Document::new("x");
    let mut add = |kind| Command::AddFeature { name: None, kind, index: None }.apply(&mut doc).unwrap().feature.unwrap();
    let at = |v: [&str; 3]| v.map(String::from);
    let solid = |kind, origin, op, targets| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at(origin), op, targets };
    let plate = BodyId(add(solid(PrimitiveKind::Box { x: "60".into(), y: "40".into(), z: "10".into() }, ["0", "0", "0"], BodyOp::NewBody, vec![])), 0);
    add(solid(PrimitiveKind::Sphere { radius: "12".into() }, ["30", "20", "10"], BodyOp::Join, vec![plate]));
    let edge = |a: &str, b: &str| EdgeRef { body: plate, name: format!("{}:{a}&{}:{b}", plate.0, plate.0), hint: None };
    add(FeatureKind::Fillet { edges: vec![edge("+x", "+y"), edge("-x", "-y")], radius: "3".into(), radius_end: String::new(), how: Default::default() });
    let hole = add(solid(PrimitiveKind::Cylinder { radius: "2".into(), height: "40".into() }, ["6", "6", "-10"], BodyOp::Cut, vec![plate]));
    let kind = PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "5".into(), spacing: "11".into(), second: None, spread: Default::default() };
    add(FeatureKind::FeaturePattern { feature: hole, body: plate, kind, skip: vec![], faces: None, also: vec![] });
    add(FeatureKind::Shell { body: plate, open_faces: vec![], thickness: "1".into() });
    doc
}

#[test]
fn stopped_at_any_moment_the_next_one_comes_out_right() {
    let doc = design();
    let t = std::time::Instant::now();
    let right = looks(&engine().recompute(&doc));
    let mut whole = t.elapsed();
    let many = if std::env::var_os("CONSTRUCT_MANY").is_some() { 400 } else { 24 };
    let (mut e, mut stopped) = (engine(), 0);
    for n in 0..many {
        // all but some of it anew, so that it is stopped in every step
        if n % 3 == 0 {
            e.reset();
        }
        let mut part = doc.clone();
        part.features.truncate(n % doc.features.len());
        e.recompute(&part);
        let stop = Stop::default();
        e.stop = stop.asked();
        let after = whole.mul_f64((n * 37 % 100) as f64 / 90.0);
        let s = std::thread::scope(|sc| {
            sc.spawn(|| {
                std::thread::sleep(after);
                stop.stop();
            });
            stop.over(|| e.recompute(&doc))
        });
        if s.stopped {
            stopped += 1;
            assert!(s.bodies.is_empty() && s.status.is_empty());
        } else {
            assert_eq!(looks(&s), right, "round {n}: it was done before it was stopped");
            // (the first may have been slow because the computer was busy)
            whole = whole.mul_f64(0.8);
        }
        e.stop = Default::default();
        assert_eq!(looks(&e.recompute(&doc)), right, "round {n}, stopped after {after:?} of {whole:?}: {}", s.stopped);
    }
    println!("{stopped} of {many} stopped, {whole:?} for all of it");
    assert!(stopped > many / 4, "{stopped} of {many}");
}
