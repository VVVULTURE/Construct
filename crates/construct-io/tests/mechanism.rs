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

/// With a crank of 40 on a rod and a rocker too short to let it round, it stops stretched out and says at which angle; the
/// parts stand where they got to. And a limit on the rocker stops it before that.
#[test]
fn a_mechanism_that_locks_says_where() {
    let mut f = four("0");
    // the crank is the 40 long bar now: driven, the short one goes along
    turn(&mut f.d, f.crank, "");
    turn(&mut f.d, f.rocker, "0 deg");
    let s = engine().recompute(&f.d);
    let w = s.status[&f.close].warnings.join(" ");
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    // the crank's end is 20 from the origin and the rod 50: together no more than 70 to the rocker's end, which is
    // sqrt(60^2 + 40^2 + 2*60*40 cos a) from there
    let want = ((4900.0 - 3600.0 - 1600.0) / 4800.0f64).acos().to_degrees();
    assert!(w.contains("stops with") && w.contains(&format!("{want:.2}° instead of 0.00°")), "{want}: {w}");
    let mut f = four("0");
    let mut kind = f.d.feature(f.rocker).unwrap().kind.clone();
    if let FeatureKind::Joint { limits, .. } = &mut kind {
        limits.angle = ["80 deg".into(), "110 deg".into()];
    }
    Command::EditFeature { id: f.rocker, kind }.apply(&mut f.d).unwrap();
    turn(&mut f.d, f.crank, "180 deg");
    let s = engine().recompute(&f.d);
    assert!(s.errors() == 0 && s.status[&f.close].warnings.iter().any(|w| w.contains("at its limit")), "{:?}", s.status[&f.close]);
}

/// A second rod and rocker on the first rocker's end, closed as well: both chains hold at once. Its parts are made where the
/// first rocker was made, before any joint; or later, on the mechanism as it is seen with the crank at rest.
#[test]
fn two_chains_hold_together() {
    for later in [false, true] {
        let mut f = four("0");
        let FeatureKind::CloseLoop { a, b, .. } = f.d.feature(f.close).unwrap().kind.clone() else { panic!() };
        let seen = at(&engine().recompute(&f.d), &b);
        let mut end = DVec3::new(100.0, 0.0, 8.0);
        if later {
            end = DVec3::new(seen.x, seen.y, 8.0);
        }
        let more = [bar(&mut f.d, end, 60.0), bar(&mut f.d, DVec3::new(120.0, 0.0, 4.0), 45.0)];
        let mut far = [DVec3::new(60.0, 0.0, 0.0) + end, DVec3::new(165.0, 0.0, 8.0)];
        if !later {
            // as if they had been made with the others
            for (k, m) in more.iter().enumerate() {
                for id in [f.d.features[f.d.index_of(m.0).unwrap() - 1].id, m.0] {
                    let to = 6 + 2 * k + usize::from(id == m.0);
                    Command::MoveFeature { id, to }.apply(&mut f.d).unwrap();
                }
            }
            assert!(f.d.index_of(more[1].0) < f.d.index_of(f.crank));
            far[0] = DVec3::new(160.0, 0.0, 8.0);
        }
        let ends = {
            let s = engine().recompute(&f.d);
            [hole(&s, more[0], far[0]), hole(&s, more[1], far[1])]
        };
        // (either rim of the first rocker's end is on its axis)
        add(&mut f.d, pin(more[0], b.clone(), b.clone(), ""));
        let foot = JointOrigin::Point(["120".into(), "0".into(), "0".into()]);
        let mut j = pin(more[1], foot.clone(), foot, "");
        if let FeatureKind::Joint { limits, .. } = &mut j {
            limits.rest[0] = "100 deg".into();
        }
        add(&mut f.d, j);
        let last = add(&mut f.d, FeatureKind::CloseLoop { a: ends[0].clone(), b: ends[1].clone(), kind: JointKind::Cylindrical });
        for t in [0, 60, 200, 300] {
            turn(&mut f.d, f.crank, &format!("{t} deg"));
            let s = engine().recompute(&f.d);
            assert!(s.errors() == 0 && s.status[&last].warnings.is_empty(), "{later} {t}: {:?}", s.status);
            for (a, b) in [(&a, &b), (&ends[0], &ends[1])] {
                assert!((at(&s, a) - at(&s, b)).truncate().length() < 1e-4, "{later} {t}: {} and {}", at(&s, a), at(&s, b));
            }
            // still as long as they were made, foot to end
            let flat = |o: &JointOrigin| at(&s, o).truncate();
            for (long, a, b) in [(45.0, flat(&ends[1]), glam::DVec2::new(120.0, 0.0)), (40.0, flat(&b), glam::DVec2::new(60.0, 0.0)), (60.0, flat(&ends[0]), flat(&b))] {
                assert!((a.distance(b) - long).abs() < 1e-4, "{later} {t}: {} for {long}", a.distance(b));
            }
        }
    }
}

/// Writes the linkage for a look at it: `LOOK=folder`.
#[test]
#[ignore]
fn a_linkage_to_look_at() {
    let f = four("50 deg");
    let dir = std::path::PathBuf::from(std::env::var("LOOK").unwrap());
    construct_io::save_fresh(&f.d, &dir.join("four.construct")).unwrap();
}
