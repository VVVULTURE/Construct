//! Joints that work as one mechanism: a chain of them, closed, driven by one.

use construct_geom::*;
use construct_model::*;
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene};
use glam::DVec3;

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e
}

fn add(d: &mut Document, kind: FeatureKind) -> FeatureId {
    Command::AddFeature { name: None, kind, index: None }.apply(d).unwrap().feature.unwrap()
}

/// A flat bar with round ends and a hole in each, `long` between them, from `at` along x, 4 thick.
fn bar(d: &mut Document, at: DVec3, long: f64) -> BodyId {
    let mut s = sketch::Sketch2d::default();
    s.add_rectangle([-5.0, -5.0], [long + 5.0, 5.0]);
    for x in [0.0, long] {
        s.add_circle([x, 0.0], 2.0);
    }
    let sk = add(d, FeatureKind::Sketch { plane: PlaneRef::Fixed(Frame3 { origin: at, ..Frame3::WORLD }), sketch: s, projected: vec![] });
    let f = add(d, FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("4".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None });
    BodyId(f, 0)
}

/// The rim of a hole on top or below, whose middle is nearest to a point.
fn hole(s: &Scene, b: BodyId, near: DVec3) -> JointOrigin {
    let body = s.body(b).unwrap();
    let mid = |l: &[[f32; 3]]| l.iter().map(|p| DVec3::from(p.map(f64::from))).sum::<DVec3>() / l.len() as f64;
    let (i, _) = body.mesh.edges.iter().enumerate().filter(|(_, (_, l))| l.len() > 3).map(|(i, (_, l))| (i, mid(l).distance(near))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    JointOrigin::Circle(EdgeRef { body: b, name: body.edge_names[i].clone(), hint: None })
}

fn pin(moving: BodyId, on: JointOrigin, target: JointOrigin, angle: &str) -> FeatureKind {
    FeatureKind::Joint { moving, on_moving: on, target, kind: JointKind::Revolute, angle: angle.into(), offset: String::new(), slide: Default::default(), tilt: String::new(), flip: false, limits: Default::default(), link: None, as_built: true, along: None }
}

struct Four {
    d: Document,
    crank: FeatureId,
    rocker: FeatureId,
    close: FeatureId,
    parts: [BodyId; 3],
}

/// A crank of 20, a coupler of 50 and a rocker of 40 on ground 60 long, made flat on top of each other; the rocker and the
/// coupler are made where they meet, turned out of the ground's line by their joints' rest.
fn four(angle: &str) -> Four {
    let mut d = Document::new("four");
    let parts = [bar(&mut d, DVec3::ZERO, 20.0), bar(&mut d, DVec3::new(20.0, 0.0, 4.0), 50.0), bar(&mut d, DVec3::new(60.0, 0.0, 0.0), 40.0)];
    let s = engine().recompute(&d);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let foot = |x: f64| JointOrigin::Point([format!("{x}"), "0".into(), "0".into()]);
    let crank = add(&mut d, pin(parts[0], foot(0.0), foot(0.0), angle));
    add(&mut d, pin(parts[1], foot(0.0), hole(&s, parts[0], DVec3::new(20.0, 0.0, 4.0)), ""));
    let mut j = pin(parts[2], foot(60.0), foot(60.0), "");
    if let FeatureKind::Joint { limits, .. } = &mut j {
        limits.rest[0] = "100 deg".into();
    }
    let rocker = add(&mut d, j);
    let close = add(&mut d, FeatureKind::CloseLoop { a: hole(&s, parts[1], DVec3::new(70.0, 0.0, 4.0)), b: hole(&s, parts[2], DVec3::new(100.0, 0.0, 4.0)), kind: JointKind::Cylindrical });
    Four { d, crank, rocker, close, parts }
}

/// The middle of a hole now, by its name.
fn at(s: &Scene, o: &JointOrigin) -> DVec3 {
    let JointOrigin::Circle(e) = o else { panic!() };
    let b = s.body(e.body).unwrap();
    let l = &b.mesh.edges[b.edge_names.iter().position(|n| *n == e.name).unwrap()].1;
    // (the two farthest apart are across from each other, in a whole rim and in half of one)
    let p: Vec<DVec3> = l.iter().map(|p| DVec3::from(p.map(f64::from))).collect();
    let (a, b) = p.iter().flat_map(|a| p.iter().map(move |b| (*a, *b))).max_by(|x, y| x.0.distance(x.1).total_cmp(&y.0.distance(y.1))).unwrap();
    (a + b) / 2.0
}

fn turn(d: &mut Document, id: FeatureId, to: &str) {
    let mut kind = d.feature(id).unwrap().kind.clone();
    if let FeatureKind::Joint { angle, .. } = &mut kind {
        *angle = to.into();
    }
    Command::EditFeature { id, kind }.apply(d).unwrap();
}

#[test]
fn a_crank_turns_a_rocker() {
    let mut f = four("0");
    let mut e = engine();
    let FeatureKind::CloseLoop { a, b, .. } = f.d.feature(f.close).unwrap().kind.clone() else { panic!() };
    let volume = |s: &Scene| s.bodies.iter().map(|b| match &b.kind { construct_model::engine::SceneBodyKind::Solid { mass: Some(m), .. } => m.volume, _ => 0.0 }).sum::<f64>();
    let whole = volume(&e.recompute(&f.d));
    for t in [0.0, 30.0, 90.0, 200.0, 360.0, 500.0f64] {
        turn(&mut f.d, f.crank, &format!("{t} deg"));
        let s = e.recompute(&f.d);
        assert_eq!(s.errors(), 0, "{:?}", s.status[&f.close]);
        assert!(s.status[&f.close].warnings.is_empty(), "{t}: {:?}", s.status[&f.close]);
        // where the circles about both ends meet, above
        let t = t.to_radians();
        let c = DVec3::new(20.0 * t.cos(), 20.0 * t.sin(), 0.0);
        let to = DVec3::new(60.0, 0.0, 0.0) - c;
        let g = to.length();
        let along = (g * g + 2500.0 - 1600.0) / (2.0 * g);
        let u = to / g;
        let want = c + u * along + DVec3::new(-u.y, u.x, 0.0) * (2500.0 - along * along).sqrt();
        for o in [&a, &b] {
            let is = at(&s, o);
            assert!((is - want).truncate().length() < 1e-4 && (is.z - 4.0).abs() < 1e-4, "{is} for {want} at {}", t.to_degrees());
        }
        assert!((volume(&s) - whole).abs() < 1e-6 * whole);
    }
}

/// Blank everywhere it stays near where it was made, and tells that it can move. With every value given there is nothing to solve.
#[test]
fn what_is_free_is_told() {
    let mut f = four("");
    let s = engine().recompute(&f.d);
    assert!(s.errors() == 0 && s.status[&f.close].notes.iter().any(|n| n.contains("1 movement of the chain is held by nothing")), "{:?}", s.status[&f.close]);
    turn(&mut f.d, f.crank, "10 deg");
    turn(&mut f.d, f.rocker, "100 deg");
    let s = engine().recompute(&f.d);
    assert!(s.status[&f.close].errors.iter().any(|e| e.contains("cannot be brought together")), "{:?}", s.status[&f.close]);
    // a part that something else has moved after its joint
    turn(&mut f.d, f.rocker, "");
    let kind = FeatureKind::Move { bodies: vec![f.parts[2]], translate: ["1".into(), "0".into(), "0".into()], axis: OriginAxis::Z, angle: "0".into() };
    let i = f.d.index_of(f.close);
    Command::AddFeature { name: None, kind, index: i }.apply(&mut f.d).unwrap();
    let s = engine().recompute(&f.d);
    assert!(s.status[&f.close].errors.iter().any(|e| e.contains("was moved after it")), "{:?}", s.status[&f.close]);
}

/// Saved as format 7, read again, undone and redone.
#[test]
fn a_closed_chain_is_kept() {
    let f = four("70 deg");
    let dir = std::env::temp_dir().join(format!("construct-loop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("four.construct");
    construct_io::save_fresh(&f.d, &p).unwrap();
    let mut d = construct_io::load(&p).unwrap();
    assert_eq!(d.feature(f.close), f.d.feature(f.close));
    let place = |d: &Document| engine().recompute(d).body(f.parts[2]).unwrap().mesh.positions.clone();
    let was = place(&d);
    let mut h = History::default();
    let mut kind = d.feature(f.crank).unwrap().kind.clone();
    if let FeatureKind::Joint { angle, .. } = &mut kind {
        *angle = "90 deg".into();
    }
    h.apply(&mut d, &Command::EditFeature { id: f.crank, kind }).unwrap();
    assert!(place(&d) != was);
    h.undo(&mut d);
    assert!(place(&d) == was);
    let _ = std::fs::remove_dir_all(&dir);
}
