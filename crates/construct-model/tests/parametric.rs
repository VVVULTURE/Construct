//! End-to-end parametric tests on the real ogeom kernel.

use construct_geom::SurfaceKind;
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, SceneBodyKind};
use construct_model::sketch::{Kind, Sketch2d};
use construct_model::*;
use std::f64::consts::PI;

fn engine() -> Engine {
    Engine::new(Box::new(|| {
        Box::new(construct_kernel_ogeom::OgeomSession::new())
    }))
}

fn volume(scene: &engine::Scene, id: BodyId) -> f64 {
    match &scene.body(id).expect("body").kind {
        SceneBodyKind::Solid { mass, .. } => mass.as_ref().unwrap().volume,
        _ => panic!("not a solid"),
    }
}

/// A 40 x `w` rectangle driven by parameter `w`, with a hole of radius 5.
fn plate(doc: &mut Document, h: &mut History) -> (FeatureId, FeatureId) {
    h.apply(
        doc,
        &Command::SetParam {
            name: "w".into(),
            expr: "20 mm".into(),
            comment: String::new(),
        },
    )
    .unwrap();
    h.apply(
        doc,
        &Command::SetParam {
            name: "t".into(),
            expr: "w / 4".into(),
            comment: String::new(),
        },
    )
    .unwrap();
    let mut s = Sketch2d::default();
    let l = s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    let corner = match s.curve(l[0]).unwrap().geom {
        construct_model::sketch::Geom::Line { a, .. } => a,
        _ => unreachable!(),
    };
    s.point_mut(corner).unwrap().fixed = true;
    s.constrain(Kind::Length {
        l: l[0],
        value: "40".into(),
    });
    s.constrain(Kind::Length {
        l: l[1],
        value: "w".into(),
    });
    let (circ, cc) = s.add_circle([20.0, 10.0], 5.0);
    s.constrain(Kind::Radius {
        c: circ,
        value: "5".into(),
    });
    let _ = cc;
    let sk = h
        .apply(
            doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Sketch {
                    plane: PlaneRef::Origin(OriginPlane::XY),
                    sketch: s,
                    projected: vec![],
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let ex = h
        .apply(
            doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Extrude {
                    sketch: sk,
                    profiles: vec![],
                    extent: Extent::Distance("t".into()),
                    op: BodyOp::NewBody,
                    targets: vec![], taper: String::new(), faces: vec![], wall: None },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    (sk, ex)
}

#[test]
fn parameter_change_propagates_through_sketch_and_extrude() {
    let mut doc = Document::new("plate");
    let mut h = History::new();
    let (sk, ex) = plate(&mut doc, &mut h);
    let mut eng = engine();
    let scene = eng.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let body = BodyId(ex, 0);
    let v0 = volume(&scene, body);
    let exact0 = (800.0 - PI * 25.0) * 5.0;
    assert!((v0 - exact0).abs() < 1e-6, "{v0} vs {exact0}");
    assert!(matches!(
        scene.sketches[&sk].report.status,
        construct_model::sketch::SolveStatus::UnderConstrained(_)
            | construct_model::sketch::SolveStatus::FullyConstrained
    ));

    h.apply(
        &mut doc,
        &Command::SetParam {
            name: "w".into(),
            expr: "30 mm".into(),
            comment: String::new(),
        },
    )
    .unwrap();
    let scene = eng.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let v1 = volume(&scene, body);
    let exact1 = (1200.0 - PI * 25.0) * 7.5;
    assert!((v1 - exact1).abs() < 1e-6, "{v1} vs {exact1}");

    // undo restores the first value
    h.undo(&mut doc).unwrap();
    let scene = eng.recompute(&doc);
    assert!((volume(&scene, body) - exact0).abs() < 1e-6);
}

#[test]
fn fillet_reference_survives_upstream_edit() {
    let mut doc = Document::new("fillet");
    let mut h = History::new();
    let (_, ex) = plate(&mut doc, &mut h);
    let mut eng = engine();
    let scene = eng.recompute(&doc);
    let body = BodyId(ex, 0);
    // pick the vertical edge at the (40, 0) corner by name, as the GUI would
    let b = scene.body(body).unwrap();
    let idx = b
        .mesh
        .edges
        .iter()
        .position(|(_, pts)| {
            pts.iter()
                .all(|p| (p[0] - 40.0).abs() < 1e-4 && p[1].abs() < 1e-4)
        })
        .expect("corner edge");
    let name = b.edge_names[idx].clone();
    assert!(
        name.contains(":s") && name.contains('&'),
        "edge name {name}"
    );
    let fil = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Fillet {
                    edges: vec![EdgeRef {
                        body,
                        name: name.clone(),
                        hint: None,
                    }],
                    radius: "3".into(),
                    radius_end: String::new(), how: Default::default()
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let scene = eng.recompute(&doc);
    assert!(scene.status[&fil].ok(), "{:?}", scene.status[&fil]);
    let t = 5.0;
    let removed = (9.0 - PI * 9.0 / 4.0) * t;
    let exact = (800.0 - PI * 25.0) * t - removed;
    assert!(
        (volume(&scene, body) - exact).abs() < 1e-6,
        "{} vs {exact} names {:?}",
        volume(&scene, body),
        scene.body(body).unwrap().face_names
    );
    // incremental: only the fillet was recomputed
    assert_eq!(scene.stats.reused, 2);

    // widen the plate: the edge keeps its name (it comes from the same sketch line pair)
    h.apply(
        &mut doc,
        &Command::SetParam {
            name: "w".into(),
            expr: "28".into(),
            comment: String::new(),
        },
    )
    .unwrap();
    let scene = eng.recompute(&doc);
    assert!(
        scene.status[&fil].ok() && scene.status[&fil].warnings.is_empty(),
        "{:?}",
        scene.status[&fil]
    );
    let t = 7.0;
    let exact = (40.0 * 28.0 - PI * 25.0) * t - (9.0 - PI * 9.0 / 4.0) * t;
    assert!((volume(&scene, body) - exact).abs() < 1e-6);
}

#[test]
fn cut_join_shell_and_rollback() {
    let mut doc = Document::new("ops");
    let mut h = History::new();
    let bx = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Primitive {
                    kind: PrimitiveKind::Box {
                        x: "20".into(),
                        y: "20".into(),
                        z: "10".into(),
                    },
                    plane: PlaneRef::Origin(OriginPlane::XY),
                    origin: ["0".into(), "0".into(), "0".into()],
                    op: BodyOp::NewBody,
                    targets: vec![],
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let body = BodyId(bx, 0);
    let shell = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Shell {
                    body,
                    open_faces: vec![FaceRef {
                        body,
                        name: format!("{bx}:+z"),
                        hint: None,
                    }],
                    thickness: "1".into(),
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let cyl = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Primitive {
                    kind: PrimitiveKind::Cylinder {
                        radius: "3".into(),
                        height: "30".into(),
                    },
                    plane: PlaneRef::Origin(OriginPlane::YZ),
                    origin: ["10".into(), "5".into(), "-5".into()],
                    op: BodyOp::Cut,
                    targets: vec![],
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let mut eng = engine();
    let scene = eng.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    // shell: 4000 - 18*18*9 = 1084; the cylinder (axis X through y=10, z=5) removes two
    // 1 mm-thick discs from the x walls: 2 * pi * 9 * 1
    let v = volume(&scene, body);
    assert!((v - (1084.0 - 2.0 * PI * 9.0)).abs() < 1e-6, "{v}");
    assert_eq!(scene.bodies.len(), 1);
    // roll back to before the cut
    h.apply(&mut doc, &Command::SetRollback { at: Some(2) })
        .unwrap();
    let scene = eng.recompute(&doc);
    assert!((volume(&scene, body) - 1084.0).abs() < 1e-6);
    assert!(!scene.status.contains_key(&cyl));
    let _ = shell;
    // deleting the box is refused while the shell uses it; cascade deletes both
    h.apply(&mut doc, &Command::SetRollback { at: None })
        .unwrap();
    assert!(
        h.apply(
            &mut doc,
            &Command::DeleteFeatures {
                ids: vec![bx],
                cascade: false
            }
        )
        .is_err()
    );
    h.apply(
        &mut doc,
        &Command::DeleteFeatures {
            ids: vec![bx],
            cascade: true,
        },
    )
    .unwrap();
    assert_eq!(doc.features.len(), 1);
}

#[test]
fn sketch_on_face_revolve_pattern_mirror() {
    let mut doc = Document::new("misc");
    let mut h = History::new();
    let bx = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Primitive {
                    kind: PrimitiveKind::Box {
                        x: "30".into(),
                        y: "30".into(),
                        z: "10".into(),
                    },
                    plane: PlaneRef::Origin(OriginPlane::XY),
                    origin: ["0".into(), "0".into(), "0".into()],
                    op: BodyOp::NewBody,
                    targets: vec![],
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let body = BodyId(bx, 0);
    // a boss on the top face: the face frame origin is above the world origin
    let mut s = Sketch2d::default();
    s.add_circle([5.0, 5.0], 2.0);
    let sk = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Sketch {
                    plane: PlaneRef::Face(FaceRef {
                        body,
                        name: format!("{bx}:+z"),
                        hint: None,
                    }),
                    sketch: s,
                    projected: vec![],
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let boss = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Extrude {
                    sketch: sk,
                    profiles: vec![],
                    extent: Extent::Distance("4".into()),
                    op: BodyOp::Join,
                    targets: vec![body], taper: String::new(), faces: vec![], wall: None },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let mut eng = engine();
    let scene = eng.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let exact = 9000.0 + PI * 4.0 * 4.0;
    assert!((volume(&scene, body) - exact).abs() < 1e-6);
    let _ = boss;
    // a revolved ring on the XZ plane around Z, as a new body
    let mut r = Sketch2d::default();
    r.add_rectangle([50.0, 0.0], [54.0, 6.0]);
    let rs = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Sketch {
                    plane: PlaneRef::Origin(OriginPlane::XZ),
                    sketch: r,
                    projected: vec![],
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let rev = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Revolve {
                    sketch: rs,
                    profiles: vec![],
                    axis: AxisRef::Origin(OriginAxis::Z),
                    angle: "360 deg".into(),
                    op: BodyOp::NewBody,
                    targets: vec![], faces: vec![],
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    // pattern the box 3 times along X, 40 apart, as new bodies; mirror the ring across YZ
    let pat = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Pattern {
                    bodies: vec![body],
                    kind: PatternKind::Linear {
                        axis: AxisRef::Origin(OriginAxis::X),
                        count: "3".into(),
                        spacing: "40".into(),
                        second: None,
                        spread: Default::default(),
                    },
                    join: false,
                    skip: vec![],
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let mir = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Mirror {
                    bodies: vec![BodyId(rev, 0)],
                    plane: PlaneRef::Origin(OriginPlane::YZ),
                    join: false,
                    gap: String::new(),
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let scene = eng.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let ring = PI * (54.0f64.powi(2) - 50.0f64.powi(2)) * 6.0;
    assert!((volume(&scene, BodyId(rev, 0)) - ring).abs() / ring < 1e-6);
    assert!((volume(&scene, BodyId(pat, 1)) - exact).abs() < 1e-6);
    assert!((volume(&scene, BodyId(mir, 0)) - ring).abs() / ring < 1e-6);
    assert_eq!(scene.bodies.len(), 5);
    // the copy's top face is named under the pattern and is planar
    let copy = scene.body(BodyId(pat, 1)).unwrap();
    assert!(
        copy.face_names
            .iter()
            .any(|n| n.starts_with(&format!("{pat}.0.2/"))),
        "{:?}",
        copy.face_names
    );
    let SceneBodyKind::Solid { h: ch, .. } = copy.kind else {
        panic!()
    };
    let faces = eng.kernel().faces(ch).unwrap();
    assert!(
        faces
            .iter()
            .any(|f| eng.kernel().face_info(*f).unwrap().kind == SurfaceKind::Plane)
    );
}

#[test]
fn errors_are_reported_not_fatal() {
    let mut doc = Document::new("errors");
    let mut h = History::new();
    let (_, ex) = plate(&mut doc, &mut h);
    // a fillet on an edge name that does not exist
    let bad = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Fillet {
                    edges: vec![EdgeRef {
                        body: BodyId(ex, 0),
                        name: "nope".into(),
                        hint: None,
                    }],
                    radius: "1".into(),
                    radius_end: String::new(), how: Default::default()
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    // a later feature still computes
    let later = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Primitive {
                    kind: PrimitiveKind::Sphere { radius: "2".into() },
                    plane: PlaneRef::Origin(OriginPlane::XY),
                    origin: ["100".into(), "0".into(), "0".into()],
                    op: BodyOp::NewBody,
                    targets: vec![],
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap();
    let mut eng = engine();
    let scene = eng.recompute(&doc);
    assert!(!scene.status[&bad].ok());
    assert!(scene.status[&later].ok());
    assert_eq!(scene.bodies.len(), 2);
    // an expression error is a feature error, not a crash
    h.apply(
        &mut doc,
        &Command::SetParam {
            name: "w".into(),
            expr: "1 deg".into(),
            comment: String::new(),
        },
    )
    .unwrap();
    let scene = eng.recompute(&doc);
    assert!(scene.errors() > 0);
    // a forward reference is refused at the command level
    let err = h.apply(
        &mut doc,
        &Command::AddFeature {
            name: None,
            kind: FeatureKind::Extrude {
                sketch: FeatureId(999),
                profiles: vec![],
                extent: Extent::Distance("1".into()),
                op: BodyOp::NewBody,
                targets: vec![], taper: String::new(), faces: vec![], wall: None },
            index: None,
        },
    );
    assert!(err.is_err());
}

#[test]
fn json_round_trip_is_lossless_and_scripts_parse() {
    let mut doc = Document::new("rt");
    let mut h = History::new();
    let (_, pf) = plate(&mut doc, &mut h);
    // per-body maps (names, colours, materials) are written with string keys
    let b = BodyId(pf, 0);
    doc.body_names.insert(b, "Plate".into());
    doc.body_appearance.insert(b, [0.2, 0.4, 0.6]);
    h.apply(&mut doc, &Command::SetBodyMaterial { body: b, material: "Brass".into() }).unwrap();
    let text = doc.to_json();
    assert!(text.contains(&format!("\"{b}\"")), "{text}");
    let back = Document::from_json(&text).unwrap();
    assert_eq!(back, doc);
    let script = r#"[{"cmd":"set_param","name":"k","expr":"2 in"},{"cmd":"add_feature","kind":{"Primitive":{"kind":{"Sphere":{"radius":"k"}},"plane":{"Origin":"XY"},"origin":["0","0","0"],"op":"NewBody"}}}]"#;
    let cmds: Vec<Command> = serde_json::from_str(script).unwrap();
    let mut d2 = Document::new("s");
    for c in &cmds {
        c.apply(&mut d2).unwrap();
    }
    let scene = engine().recompute(&d2);
    let v = volume(&scene, BodyId(FeatureId(1), 0));
    let r = 50.8;
    assert!((v - 4.0 / 3.0 * PI * r * r * r).abs() / v < 1e-6);
    // newer format versions are refused with a clear message
    let newer = text.replacen("\"format_version\": 1", "\"format_version\": 99", 1);
    assert!(Document::from_json(&newer).unwrap_err().contains("newer"));
}

fn add(doc: &mut Document, h: &mut History, kind: FeatureKind) -> FeatureId {
    h.apply(
        doc,
        &Command::AddFeature {
            name: None,
            kind,
            index: None,
        },
    )
    .unwrap()
    .feature
    .unwrap()
}

fn bx(x: &str, y: &str, z: &str, at: [&str; 3]) -> FeatureKind {
    FeatureKind::Primitive {
        kind: PrimitiveKind::Box {
            x: x.into(),
            y: y.into(),
            z: z.into(),
        },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: at.map(String::from),
        op: BodyOp::NewBody,
        targets: vec![],
    }
}

#[test]
fn chamfer_combine_move_circular_pattern_extents_and_planes() {
    let mut doc = Document::new("more");
    let mut h = History::new();
    let a = add(&mut doc, &mut h, bx("20", "20", "20", ["0", "0", "0"]));
    let ba = BodyId(a, 0);
    // chamfer one top edge by 2: removes a 2x2/2 prism 20 long
    let ch = add(
        &mut doc,
        &mut h,
        FeatureKind::Chamfer {
            edges: vec![EdgeRef {
                body: ba,
                name: format!("{a}:+z&{a}:-y"),
                hint: None,
            }],
            distance: "2".into(),
            kind: ChamferType::Equal,
            second: String::new(),
            flip: false,
        },
    );
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!(
        (volume(&s, ba) - (8000.0 - 40.0)).abs() < 1e-6,
        "{}",
        volume(&s, ba)
    );
    let _ = ch;
    // a second box overlapping by 10 in x; combine-cut it out of the first, keeping the tool
    let b = add(&mut doc, &mut h, bx("20", "20", "20", ["10", "0", "0"]));
    let bb = BodyId(b, 0);
    add(
        &mut doc,
        &mut h,
        FeatureKind::Combine {
            target: ba,
            tools: vec![bb],
            op: BodyOp::Cut,
            keep_tools: true,
        },
    );
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    // remaining: x in [0,10] with the chamfer intact on that half
    assert!(
        (volume(&s, ba) - (4000.0 - 20.0)).abs() < 1e-6,
        "{}",
        volume(&s, ba)
    );
    assert!(s.body(bb).is_some(), "tool kept");
    // move the tool up 100 and rotate it 90 deg about Z: volume unchanged, bbox moved
    add(
        &mut doc,
        &mut h,
        FeatureKind::Move {
            bodies: vec![bb],
            translate: ["0".into(), "0".into(), "100".into()],
            axis: OriginAxis::Z,
            angle: "90 deg".into(),
        },
    );
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let SceneBodyKind::Solid { mass: Some(m), .. } = &s.body(bb).unwrap().kind else {
        panic!()
    };
    assert!((m.volume - 8000.0).abs() < 1e-6);
    assert!((m.bbox_min.z - 100.0).abs() < 1e-6, "{:?}", m.bbox_min);
    // circular pattern of a small block, 6 around Z
    let c = add(&mut doc, &mut h, bx("4", "4", "4", ["40", "0", "0"]));
    let p = add(
        &mut doc,
        &mut h,
        FeatureKind::Pattern {
            bodies: vec![BodyId(c, 0)],
            kind: PatternKind::Circular {
                axis: AxisRef::Origin(OriginAxis::Z),
                count: "6".into(),
                angle: "360 deg".into(),
                both: false,
            },
            join: false,
            skip: vec![],
        },
    );
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    for k in 0..5 {
        assert!((volume(&s, BodyId(p, k)) - 64.0).abs() < 1e-6, "copy {k}");
    }
    assert!(
        s.body(BodyId(p, 5)).is_none(),
        "count includes the original"
    );
    let SceneBodyKind::Solid { mass: Some(m3), .. } = &s.body(BodyId(p, 2)).unwrap().kind else {
        panic!()
    };
    assert!(
        m3.centroid.x < -30.0,
        "copy 3 sits opposite: {:?}",
        m3.centroid
    );
    // symmetric and two-sided extrudes from an offset construction plane
    let pl = add(
        &mut doc,
        &mut h,
        FeatureKind::ConstructionPlane {
            base: PlaneRef::Origin(OriginPlane::XY),
            offset: "-50".into(),
        },
    );
    let mut sk = Sketch2d::default();
    sk.add_rectangle([0.0, 0.0], [10.0, 10.0]);
    let skf = add(
        &mut doc,
        &mut h,
        FeatureKind::Sketch {
            plane: PlaneRef::Construction(pl),
            sketch: sk,
                    projected: vec![],
                },
    );
    let sym = add(
        &mut doc,
        &mut h,
        FeatureKind::Extrude {
            sketch: skf,
            profiles: vec![],
            extent: Extent::Symmetric("6".into()),
            op: BodyOp::NewBody,
            targets: vec![], taper: String::new(), faces: vec![], wall: None },
    );
    let two = add(
        &mut doc,
        &mut h,
        FeatureKind::Extrude {
            sketch: skf,
            profiles: vec![],
            extent: Extent::TwoSides("3".into(), "1".into()),
            op: BodyOp::NewBody,
            targets: vec![], taper: String::new(), faces: vec![], wall: None },
    );
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let SceneBodyKind::Solid { mass: Some(ms), .. } = &s.body(BodyId(sym, 0)).unwrap().kind else {
        panic!()
    };
    assert!(
        (ms.volume - 600.0).abs() < 1e-6
            && (ms.bbox_min.z + 53.0).abs() < 1e-6
            && (ms.bbox_max.z + 47.0).abs() < 1e-6,
        "{ms:?}"
    );
    let SceneBodyKind::Solid { mass: Some(mt), .. } = &s.body(BodyId(two, 0)).unwrap().kind else {
        panic!()
    };
    assert!(
        (mt.volume - 400.0).abs() < 1e-6
            && (mt.bbox_max.z + 47.0).abs() < 1e-6
            && (mt.bbox_min.z + 51.0).abs() < 1e-6,
        "{mt:?}"
    );
    // the plane offset is a parameterised expression: change it, everything follows
    h.apply(
        &mut doc,
        &Command::EditFeature {
            id: pl,
            kind: FeatureKind::ConstructionPlane {
                base: PlaneRef::Origin(OriginPlane::XY),
                offset: "-80".into(),
            },
        },
    )
    .unwrap();
    let s = eng.recompute(&doc);
    let SceneBodyKind::Solid { mass: Some(ms), .. } = &s.body(BodyId(sym, 0)).unwrap().kind else {
        panic!()
    };
    assert!((ms.bbox_min.z + 83.0).abs() < 1e-6);
}

fn solid(s: &engine::Scene, id: BodyId) -> construct_geom::MassProps {
    match &s.body(id).unwrap_or_else(|| panic!("no body {id}: {:?}", s.status)).kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => m.clone(),
        _ => panic!("not a solid"),
    }
}

fn sketch_on(doc: &mut Document, h: &mut History, plane: PlaneRef, s: Sketch2d) -> FeatureId {
    add(doc, h, FeatureKind::Sketch { plane, sketch: s, projected: vec![] })
}

#[test]
fn holes_simple_counterbore_countersink_and_tip() {
    let mut doc = Document::new("holes");
    let mut h = History::new();
    let b = add(&mut doc, &mut h, bx("60", "20", "10", ["0", "0", "0"]));
    let body = BodyId(b, 0);
    // three centre points on the top face
    let mut s = Sketch2d::default();
    let p1 = s.add_point(10.0, 10.0);
    let p2 = s.add_point(30.0, 10.0);
    let p3 = s.add_point(50.0, 10.0);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Face(FaceRef { body, name: format!("{b}:+z"), hint: None }), s);
    let hole = |pts: Vec<u32>, kind: HoleKind, depth: HoleDepth, tip: &str| FeatureKind::Hole { sketch: sk, place: None, points: pts, kind, diameter: "4".into(), depth, tip_angle: tip.into(), targets: vec![], thread: String::new() };
    add(&mut doc, &mut h, hole(vec![p1], HoleKind::Simple, HoleDepth::ThroughAll, ""));
    add(&mut doc, &mut h, hole(vec![p2], HoleKind::Counterbore { diameter: "8".into(), depth: "3".into() }, HoleDepth::Distance("6".into()), ""));
    add(&mut doc, &mut h, hole(vec![p3], HoleKind::Countersink { diameter: "8".into(), angle: "90 deg".into() }, HoleDepth::Distance("6".into()), "118 deg"));
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let through = PI * 4.0 * 10.0;
    let cbore = PI * 16.0 * 3.0 + PI * 4.0 * 3.0;
    // countersink: cone frustum from r=4 at the top to r=2 at depth 2 (90 deg), then the
    // cylinder down to 6, then a 118 deg drill point
    let cs = PI * 2.0 / 3.0 * (16.0 + 4.0 + 8.0) + PI * 4.0 * 4.0 + PI * 4.0 * (2.0 / (59f64.to_radians()).tan()) / 3.0;
    let v = solid(&s, body).volume;
    let exact = 12000.0 - through - cbore - cs;
    assert!((v - exact).abs() < 1e-6, "{v} vs {exact}");
}

#[test]
fn holes_on_a_face_without_a_sketch() {
    let mut doc = Document::new("holes");
    let mut h = History::new();
    let b = add(&mut doc, &mut h, bx("60", "20", "10", ["5", "7", "0"]));
    let body = BodyId(b, 0);
    let top = || FaceRef { body, name: format!("{b}:+z"), hint: None };
    let edge = |side: &str| {
        let mut n = [format!("{b}:{side}"), format!("{b}:+z")];
        n.sort();
        EdgeRef { body, name: n.join("&"), hint: None }
    };
    let hole = |at: HoleAt, d: &str| FeatureKind::Hole { sketch: FeatureId(0), place: Some(HolePlace { face: top(), at }), points: vec![], kind: HoleKind::Simple, diameter: d.into(), depth: HoleDepth::ThroughAll, tip_angle: String::new(), targets: vec![body], thread: String::new() };
    let from = |v: &[(&str, &str)]| HoleAt::FromEdges(v.iter().map(|(e, d)| FromEdge { edge: edge(e), distance: d.to_string() }).collect());
    h.apply(&mut doc, &Command::SetParam { name: "in_x".into(), expr: "8 mm".into(), comment: String::new() }).unwrap();
    let one = add(&mut doc, &mut h, hole(from(&[("-x", "in_x"), ("+y", "6")]), "4"));
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let area = |s: &engine::Scene| solid(s, body);
    let c = |s: &engine::Scene| (area(s).volume, area(s).centroid);
    // a hole takes its own mass from the middle of the box: that says where it is
    let place = |s: &engine::Scene, r: f64| {
        let (v, m) = c(s);
        let hole = PI * r * r * 10.0;
        assert!((v - (12000.0 - hole)).abs() < 1e-6, "{v}");
        (glam::DVec3::new(35.0, 17.0, 5.0) * 12000.0 - m * v) / hole
    };
    let at = |s: &engine::Scene, x: f64, y: f64| {
        let p = place(s, 2.0);
        assert!(p.distance(glam::DVec3::new(x, y, 5.0)) < 1e-6, "{p} not {x} {y}");
    };
    at(&s, 13.0, 21.0);
    // it follows the parameter, also a renamed one, and the box as that grows
    h.apply(&mut doc, &Command::RenameParam { from: "in_x".into(), to: "side".into() }).unwrap();
    h.apply(&mut doc, &Command::SetParam { name: "side".into(), expr: "50 mm".into(), comment: String::new() }).unwrap();
    at(&eng.recompute(&doc), 55.0, 21.0);
    // the other way round, from other edges; negative is outside, where nothing is cut
    let set = |doc: &mut Document, h: &mut History, k: FeatureKind| drop(h.apply(doc, &Command::EditFeature { id: one, kind: k }).unwrap());
    set(&mut doc, &mut h, hole(from(&[("-y", "3"), ("+x", "4")]), "4"));
    at(&eng.recompute(&doc), 61.0, 10.0);
    for (wrong, why) in [(from(&[("-x", "3"), ("+x", "4")]), "same way"), (from(&[("-x", "3")]), "two straight edges"), (HoleAt::Over(vec![]), "points")] {
        set(&mut doc, &mut h, hole(wrong, "4"));
        let s = eng.recompute(&doc);
        assert!(format!("{:?}", s.status[&one]).contains(why), "{why}: {:?}", s.status[&one]);
    }
    // over a construction point far above the face, which has to come before the hole
    let mut doc = Document::new("points");
    let mut h = History::new();
    assert_eq!(add(&mut doc, &mut h, bx("60", "20", "10", ["5", "7", "0"])), b);
    let spot = add(&mut doc, &mut h, FeatureKind::ConstructionPoint { def: PointDef::On(AlignOn::Place { place: ["25".into(), "12".into(), "40".into()] }) });
    let ho = add(&mut doc, &mut h, hole(HoleAt::Over(vec![AlignOn::Spot { spot }, AlignOn::Place { place: ["25".into(), "12".into(), "-3".into()] }]), "4"));
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    at(&s, 25.0, 12.0);
    assert!(doc.feature(ho).unwrap().kind.depends_on().contains(&spot));
    // concentric: a wider one half way down over the rim of the first
    let sb = s.body(body).unwrap();
    let rim = sb.edge_names.iter().find(|n| n.contains("+z") && n.contains(&format!("{ho}:"))).unwrap().clone();
    let FeatureKind::Hole { mut place, .. } = hole(HoleAt::Over(vec![AlignOn::Edge { edge: EdgeRef { body, name: rim, hint: None }, at: EdgeSpot::Middle }]), "8") else { unreachable!() };
    add(&mut doc, &mut h, FeatureKind::Hole { sketch: FeatureId(0), place: place.take(), points: vec![], kind: HoleKind::Simple, diameter: "8".into(), depth: HoleDepth::Distance("5".into()), tip_angle: String::new(), targets: vec![], thread: String::new() });
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let v = area(&s).volume;
    assert!((v - (12000.0 - PI * 4.0 * 5.0 - PI * 16.0 * 5.0)).abs() < 1e-6, "{v}");
}

/// On an L the distance from an inner edge goes into the arm beside it, however wide the arms
/// are, and a negative one the other way.
#[test]
fn holes_from_the_inner_edges_of_an_l() {
    let mut doc = Document::new("l");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "t".into(), expr: "20 mm".into(), comment: String::new() }).unwrap();
    let b = add(&mut doc, &mut h, bx("100", "100", "10", ["0", "0", "0"]));
    let body = BodyId(b, 0);
    let away = PrimitiveKind::Box { x: "200".into(), y: "200".into(), z: "10".into() };
    let c = add(&mut doc, &mut h, FeatureKind::Primitive { kind: away, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["t".into(), "t".into(), "0".into()], op: BodyOp::Cut, targets: vec![body] });
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let top = format!("{b}:+z");
    let edge = |side: &str| {
        let name = s.body(body).unwrap().edge_names.iter().find(|n| n.contains(&top) && n.contains(side)).unwrap();
        EdgeRef { body, name: name.clone(), hint: None }
    };
    let (inner, outer) = (edge(&format!("{c}:-x")), edge(&format!("{b}:+y")));
    let kind = |d: &str| FeatureKind::Hole {
        sketch: FeatureId(0),
        place: Some(HolePlace { face: FaceRef { body, name: top.clone(), hint: None }, at: HoleAt::FromEdges(vec![FromEdge { edge: inner.clone(), distance: d.into() }, FromEdge { edge: outer.clone(), distance: "10".into() }]) }),
        points: vec![], kind: HoleKind::Simple, diameter: "4".into(), depth: HoleDepth::ThroughAll, tip_angle: String::new(), targets: vec![body], thread: String::new(),
    };
    let ho = add(&mut doc, &mut h, kind("8"));
    for (t, d) in [(20.0, "8"), (38.19, "8"), (38.2, "8"), (90.0, "8"), (20.0, "-8")] {
        h.apply(&mut doc, &Command::SetParam { name: "t".into(), expr: format!("{t} mm"), comment: String::new() }).unwrap();
        h.apply(&mut doc, &Command::EditFeature { id: ho, kind: kind(d) }).unwrap();
        let s = eng.recompute(&doc);
        let l = (100.0 * t + (100.0 - t) * t) * 10.0;
        let v = solid(&s, body).volume;
        if d == "-8" {
            assert!((v - l).abs() < 1e-6, "nothing to cut there: {v}");
            continue;
        }
        assert_eq!(s.errors(), 0, "{t}: {:?}", s.status);
        let hole = PI * 4.0 * 10.0;
        assert!((v - (l - hole)).abs() < 1e-6, "{t}: {v} {l}");
        // the middle of the L without the hole, along x
        let x = (100.0 * t * t / 2.0 + (100.0 - t) * t * (t + 100.0) / 2.0) * 10.0;
        let at = (x - solid(&s, body).centroid.x * v) / hole;
        assert!((at - (t - 8.0)).abs() < 1e-6, "{t}: {at}");
    }
}

/// A joint changed after a study was made does not keep other studies from being edited.
#[test]
fn a_study_gone_wrong_leaves_the_others_alone() {
    let mut doc = Document::new("motion");
    let mut h = History::new();
    let a = add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"]));
    let j = add(&mut doc, &mut h, FeatureKind::Joint { moving: BodyId(a, 0), on_moving: JointOrigin::Point(["0", "0", "0"].map(String::from)), target: JointOrigin::Point(["0", "0", "0"].map(String::from)), kind: JointKind::Revolute, angle: String::new(), offset: String::new(), slide: Default::default(), tilt: String::new(), flip: false, limits: Default::default(), link: None, as_built: false, along: None });
    let study = |name: &str, joint, turns: bool| MotionStudy {
        name: name.into(),
        steps: 10,
        seconds: 2.0,
        tracks: vec![construct_model::motion::Track { joint, motion: if turns { JointMotion::Angle } else { JointMotion::Offset }, keys: vec![construct_model::motion::Key { step: 5, value: if turns { "30 deg" } else { "3" }.into() }], smooth: false }],
    };
    h.apply(&mut doc, &Command::SetMotions { motions: vec![study("one", j, true)] }).unwrap();
    let mut k = doc.feature(j).unwrap().kind.clone();
    let FeatureKind::Joint { kind, .. } = &mut k else { panic!() };
    *kind = JointKind::Slider;
    h.apply(&mut doc, &Command::EditFeature { id: j, kind: k }).unwrap();
    h.apply(&mut doc, &Command::SetMotions { motions: vec![study("one", j, true), study("two", j, false)] }).unwrap();
    // changed itself, it is checked again
    assert!(h.apply(&mut doc, &Command::SetMotions { motions: vec![study("three", j, true)] }).is_err());
    assert!(h.apply(&mut doc, &Command::SetMotions { motions: vec![study("one", j, true), study("one", j, true)] }).is_err());
}

#[test]
fn taper_draft_presspull_deleteface_split_scale() {
    let mut doc = Document::new("modify");
    let mut h = History::new();
    // tapered extrude of a 20 square by 10, walls leaning in 5 degrees
    let mut s = Sketch2d::default();
    s.add_rectangle([-10.0, -10.0], [10.0, 10.0]);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), s);
    let ex = add(&mut doc, &mut h, FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("10".into()), op: BodyOp::NewBody, targets: vec![], taper: "5 deg".into(), faces: vec![], wall: None });
    let mut eng = engine();
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let top = 20.0 - 20.0 * 5f64.to_radians().tan();
    let fr = 10.0 / 3.0 * (400.0 + top * top + 20.0 * top);
    assert!((solid(&sc, BodyId(ex, 0)).volume - fr).abs() < 1e-6);

    // a box: draft its +x face, press-pull its top, split it, scale the halves
    let b = add(&mut doc, &mut h, bx("20", "20", "20", ["100", "0", "0"]));
    let body = BodyId(b, 0);
    add(&mut doc, &mut h, FeatureKind::Draft { faces: vec![FaceRef { body, name: format!("{b}:+x"), hint: None }], plane: PlaneRef::Origin(OriginPlane::XY), angle: "10 deg".into(), flip: false });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let wedge = 0.5 * 20.0 * (20.0 * 10f64.to_radians().tan()) * 20.0;
    let v1 = 8000.0 - wedge;
    assert!((solid(&sc, body).volume - v1).abs() < 1e-6, "{}", solid(&sc, body).volume);
    add(&mut doc, &mut h, FeatureKind::PressPull { faces: vec![FaceRef { body, name: format!("{b}:-y"), hint: None }], distance: "5".into() });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let v2 = v1 * 25.0 / 20.0; // the drafted profile extended 5 in y
    assert!((solid(&sc, body).volume - v2).abs() < 1e-6, "{}", solid(&sc, body).volume);
    let pl = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "5".into() });
    let sp = add(&mut doc, &mut h, FeatureKind::Split { body, plane: PlaneRef::Construction(pl), tool: None });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let (up, low) = (solid(&sc, body).volume, solid(&sc, BodyId(sp, 0)).volume);
    assert!((up + low - v2).abs() < 1e-6, "{up} + {low} vs {v2}");
    assert!(solid(&sc, body).bbox_min.z > 4.999 && solid(&sc, BodyId(sp, 0)).bbox_max.z < 5.001);
    // scale the lower half by 2 about its corner: volume x8
    add(&mut doc, &mut h, FeatureKind::Scale { bodies: vec![BodyId(sp, 0)], factor: "2".into(), point: ["100".into(), "0".into(), "0".into()], xyz: None });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, BodyId(sp, 0)).volume - 8.0 * low).abs() < 1e-6 * low);
    // delete face: a box with a blind hole, delete the hole's two faces
    let c = add(&mut doc, &mut h, bx("10", "10", "10", ["0", "100", "0"]));
    let cb = BodyId(c, 0);
    let mut s = Sketch2d::default();
    s.add_point(5.0, 105.0);
    let top = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "10".into() });
    let hsk = sketch_on(&mut doc, &mut h, PlaneRef::Construction(top), s);
    let ho = add(&mut doc, &mut h, FeatureKind::Hole { sketch: hsk, place: None, points: vec![], kind: HoleKind::Simple, diameter: "4".into(), depth: HoleDepth::Distance("5".into()), tip_angle: String::new(), targets: vec![cb], thread: String::new() });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, cb).volume - (1000.0 - PI * 4.0 * 5.0)).abs() < 1e-6);
    let hole_faces: Vec<FaceRef> = sc.body(cb).unwrap().face_names.iter().filter(|n| n.starts_with(&format!("{ho}:"))).map(|n| FaceRef { body: cb, name: n.clone(), hint: None }).collect();
    assert_eq!(hole_faces.len(), 2, "{:?}", sc.body(cb).unwrap().face_names);
    add(&mut doc, &mut h, FeatureKind::DeleteFace { faces: hole_faces });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, cb).volume - 1000.0).abs() < 1e-6);
}

#[test]
fn loft_sweep_coil_thread_features() {
    let mut doc = Document::new("shapes");
    let mut h = History::new();
    // loft: 10 square on XY, 20 square on a plane 10 up, ruled = frustum
    let mut a = Sketch2d::default();
    a.add_rectangle([-5.0, -5.0], [5.0, 5.0]);
    let ska = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), a);
    let pl = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "10".into() });
    let mut b = Sketch2d::default();
    b.add_rectangle([-10.0, -10.0], [10.0, 10.0]);
    let skb = sketch_on(&mut doc, &mut h, PlaneRef::Construction(pl), b);
    let lo = add(&mut doc, &mut h, FeatureKind::Loft { sections: vec![LoftSection::of(ska, None), LoftSection::of(skb, None)], ruled: true, way: Default::default(), op: BodyOp::NewBody, targets: vec![] });
    // sweep: a radius-1 circle on a plane 100 to the side, along a path drawn on XZ
    let mut c = Sketch2d::default();
    c.add_circle([100.0, 0.0], 1.0);
    let skc = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), c);
    let mut p = Sketch2d::default();
    // XZ sketch: x = X, y = Z. Path: up from (100,0) by 10, then a quarter arc of radius 10
    let (l1, ..) = p.add_line_xy([100.0, 0.0], [100.0, 10.0]);
    let arc = p.add_arc([110.0, 10.0], 10.0, std::f64::consts::FRAC_PI_2, PI);
    let skp = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XZ), p);
    let sw = add(&mut doc, &mut h, FeatureKind::Sweep { sketch: skc, profiles: vec![], path: PathRef { sketch: skp, curves: vec![arc, l1], edges: vec![] }, way: Default::default(), op: BodyOp::NewBody, targets: vec![] });
    // coil: radius-1 disc 10 from Z on the XZ plane (x = X, y = Z), 3 turns of pitch 4
    let mut d = Sketch2d::default();
    d.add_circle([-200.0 + 210.0, 0.0], 1.0);
    let skd = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XZ), d);
    let co = add(&mut doc, &mut h, FeatureKind::Coil { sketch: skd, profiles: vec![], axis: AxisRef::Origin(OriginAxis::Z), pitch: "4".into(), turns: "3".into(), left_handed: false, taper: String::new(), op: BodyOp::NewBody, targets: vec![] });
    // thread a rod
    let rod = add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["300".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] });
    add(&mut doc, &mut h, FeatureKind::Thread { face: FaceRef { body: BodyId(rod, 0), name: format!("{rod}:side"), hint: None }, pitch: "1.5".into(), left_handed: false });
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let fr = 10.0 / 3.0 * (100.0 + 400.0 + 200.0);
    assert!((solid(&s, BodyId(lo, 0)).volume - fr).abs() < 1e-6);
    let swept = PI * (10.0 + PI * 10.0 / 2.0);
    assert!((solid(&s, BodyId(sw, 0)).volume - swept).abs() / swept < 1e-4, "{}", solid(&s, BodyId(sw, 0)).volume);
    let coil = PI * 2.0 * PI * 10.0 * 3.0;
    assert!((solid(&s, BodyId(co, 0)).volume - coil).abs() / coil < 1e-3, "{}", solid(&s, BodyId(co, 0)).volume);
    let v = solid(&s, BodyId(rod, 0)).volume;
    assert!(v < PI * 500.0 && v > 0.8 * PI * 500.0);
    // loft side faces are named from the first profile's curves
    assert!(s.body(BodyId(lo, 0)).unwrap().face_names.iter().filter(|n| n.contains(":s")).count() >= 4, "{:?}", s.body(BodyId(lo, 0)).unwrap().face_names);
}

#[test]
fn pipe_rib_material_and_inertia() {
    let mut doc = Document::new("pipe-rib");
    let mut h = History::new();
    // pipe: hollow, along a line 20 long on the XY plane
    let mut p = Sketch2d::default();
    p.add_line_xy([0.0, 0.0], [20.0, 0.0]);
    let skp = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), p);
    let pipe = add(&mut doc, &mut h, FeatureKind::Pipe { path: PathRef { sketch: skp, curves: vec![], edges: vec![] }, diameter: "4".into(), wall: "1".into(), op: BodyOp::NewBody, targets: vec![] });
    // rib: an L of two plates in the XZ plane, braced by a diagonal sketched on the XZ plane
    // (sketch x = X, sketch y = Z), 2 thick, centred on y = 0..10 → plates span y 0..10
    let base = add(&mut doc, &mut h, bx("40", "10", "5", ["100", "0", "0"]));
    let wall = add(&mut doc, &mut h, bx("5", "10", "40", ["100", "0", "0"]));
    add(&mut doc, &mut h, FeatureKind::Combine { target: BodyId(base, 0), tools: vec![BodyId(wall, 0)], op: BodyOp::Join, keep_tools: false });
    // rib plane: XZ offset to y = 5 (middle of the plates)
    let mid = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XZ), offset: "-5".into() });
    let mut r = Sketch2d::default();
    r.add_line_xy([105.0, 25.0], [125.0, 5.0]);
    let skr = sketch_on(&mut doc, &mut h, PlaneRef::Construction(mid), r);
    add(&mut doc, &mut h, FeatureKind::Rib { body: BodyId(base, 0), sketch: skr, curves: vec![], thickness: "2".into(), flip: false, web: false });
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let pv = solid(&s, BodyId(pipe, 0)).volume;
    assert!((pv - PI * (4.0 - 1.0) * 20.0).abs() < 1e-6, "pipe {pv}");
    // the rib fills the triangle under the diagonal between the plates: corner (105,5), legs 20
    let l_volume = 40.0 * 10.0 * 5.0 + 5.0 * 10.0 * 35.0;
    let rv = solid(&s, BodyId(base, 0)).volume;
    let tri = 0.5 * 20.0 * 20.0 * 2.0;
    assert!((rv - (l_volume + tri)).abs() < 1e-6, "rib {rv} vs {}", l_volume + tri);
    // materials: steel, mass and the inertia of a box about its centroid
    let b = add(&mut doc, &mut h, bx("10", "20", "30", ["0", "100", "0"]));
    h.apply(&mut doc, &Command::SetBodyMaterial { body: BodyId(b, 0), material: "Steel".into() }).unwrap();
    assert!(h.apply(&mut doc, &Command::SetBodyMaterial { body: BodyId(b, 0), material: "Unobtainium".into() }).is_err());
    let s = eng.recompute(&doc);
    let m = solid(&s, BodyId(b, 0));
    let mt = construct_model::material::by_name(&doc.body_materials[&BodyId(b, 0)]).unwrap();
    assert!((construct_model::material::mass_g(m.volume, mt.density) - 6000.0 * 7.85 / 1000.0).abs() < 1e-9);
    let i = construct_model::material::inertia_g_mm2(&m, mt.density);
    let mass = 47.1;
    let izz = mass * (100.0 + 400.0) / 12.0;
    assert!((i[2][2] - izz).abs() / izz < 1e-9, "{} vs {izz}", i[2][2]);
    assert!(i[0][1].abs() < 1e-6);
}

#[test]
fn contour_flange_and_unfold() {
    let mut doc = Document::new("sheet");
    let mut h = History::new();
    // an L: 50 along +x then 30 up +y, sheet 2 thick on the left, inner bend radius 1, 20 wide
    let mut s = Sketch2d::default();
    let a = s.add_point(0.0, 0.0);
    let b = s.add_point(50.0, 0.0);
    let c = s.add_point(50.0, 30.0);
    s.add_line(a, b);
    s.add_line(b, c);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), s);
    let fl = add(&mut doc, &mut h, FeatureKind::ContourFlange { sketch: sk, curves: vec![], thickness: "2".into(), bend_radius: "1".into(), width: "20".into(), flip: false, op: BodyOp::NewBody, targets: vec![] });
    let mut eng = engine();
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    // left turn: the chain is the outside (radius r + t = 3); straights lose 3 each at the bend
    let (t, r, w) = (2.0, 1.0, 20.0);
    let bend = std::f64::consts::FRAC_PI_2;
    let straight = (50.0 - 3.0) + (30.0 - 3.0);
    let folded = w * t * (straight + bend * (r + t / 2.0));
    let v = solid(&sc, BodyId(fl, 0)).volume;
    assert!((v - folded).abs() < 1e-6, "folded {v} vs {folded}");
    // unfold about the flange's big flat face on the x leg (the +y side face, z up: the inner
    // face of the x leg has normal +y)
    let names = sc.body(BodyId(fl, 0)).unwrap().face_names.clone();
    let fixed = names.iter().find(|n| {
        let fr = FaceRef { body: BodyId(fl, 0), name: (*n).clone(), hint: None };
        let _ = fr;
        n.contains(":s1")
    }).cloned().unwrap_or_else(|| panic!("{names:?}"));
    add(&mut doc, &mut h, FeatureKind::Unfold { face: FaceRef { body: BodyId(fl, 0), name: fixed, hint: None }, k_factor: "0.44".into() });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let flat = w * t * (straight + bend * (r + 0.44 * t));
    let m = solid(&sc, BodyId(fl, 0));
    assert!((m.volume - flat).abs() < 1e-6, "flat {} vs {flat}", m.volume);
    // flat: one extent is the thickness
    let e = m.bbox_max - m.bbox_min;
    let mut ext = [e.x, e.y, e.z];
    ext.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert!((ext[0] - t).abs() < 1e-6 && (ext[1] - w).abs() < 1e-6, "{ext:?}");
    assert!((ext[2] - (straight + bend * (r + 0.44 * t))).abs() < 1e-6, "{ext:?}");
}

#[test]
fn extrude_up_to_a_face() {
    let mut doc = Document::new("to face");
    let mut h = History::new();
    // a slab floating at z 30..40, its underside tilted by a 10 degree draft about y
    let slab = add(&mut doc, &mut h, bx("40", "40", "10", ["-20", "-20", "30"]));
    let mut s = Sketch2d::default();
    s.add_circle([0.0, 0.0], 5.0);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), s);
    let ex = add(&mut doc, &mut h, FeatureKind::Extrude {
        sketch: sk,
        profiles: vec![],
        extent: Extent::ToFace { face: FaceRef { body: BodyId(slab, 0), name: format!("{slab}:-z"), hint: None }, reverse: false },
        op: BodyOp::NewBody,
        targets: vec![],
        taper: String::new(), faces: vec![], wall: None });
    let mut eng = engine();
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let v = solid(&sc, BodyId(ex, 0)).volume;
    assert!((v - PI * 25.0 * 30.0).abs() < 1e-6, "{v}");
    // the limit moves with the slab: raise it 10
    let f = doc.features.iter().position(|f| f.id == slab).unwrap();
    let mut k = doc.features[f].kind.clone();
    if let FeatureKind::Primitive { origin, .. } = &mut k {
        origin[2] = "40".into();
    }
    h.apply(&mut doc, &Command::EditFeature { id: slab, kind: k }).unwrap();
    let sc = eng.recompute(&doc);
    assert!((solid(&sc, BodyId(ex, 0)).volume - PI * 25.0 * 40.0).abs() < 1e-6);
}

#[test]
fn construction_axes_and_planes() {
    let mut doc = Document::new("construction");
    let mut h = History::new();
    let s3 = |a: f64, b: f64, c: f64| [a.to_string(), b.to_string(), c.to_string()];
    // the Z axis as where XZ and YZ meet; revolve an XZ rectangle about it
    let ax = add(&mut doc, &mut h, FeatureKind::ConstructionAxis { def: AxisDef::PlanesIntersect(PlaneRef::Origin(OriginPlane::XZ), PlaneRef::Origin(OriginPlane::YZ)) });
    let mut s = Sketch2d::default();
    s.add_rectangle([5.0, 0.0], [10.0, 10.0]);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XZ), s);
    let rv = add(&mut doc, &mut h, FeatureKind::Revolve { sketch: sk, profiles: vec![], axis: AxisRef::Construction(ax), angle: "360 deg".into(), op: BodyOp::NewBody, targets: vec![], faces: vec![] });
    // a plane through three points at z = 50, and a plane midway between it and XY
    let p3 = add(&mut doc, &mut h, FeatureKind::ConstructionPlaneBy { def: PlaneDef::ThreePoints(s3(0.0, 0.0, 50.0), s3(1.0, 0.0, 50.0), s3(0.0, 1.0, 50.0)) });
    let mid = add(&mut doc, &mut h, FeatureKind::ConstructionPlaneBy { def: PlaneDef::Midplane(PlaneRef::Origin(OriginPlane::XY), PlaneRef::Construction(p3)) });
    // an axis through two points along x at y = 30, and a plane through it at 90 degrees from XY
    let ax2 = add(&mut doc, &mut h, FeatureKind::ConstructionAxis { def: AxisDef::TwoPoints(s3(0.0, 30.0, 0.0), s3(10.0, 30.0, 0.0)) });
    let ang = add(&mut doc, &mut h, FeatureKind::ConstructionPlaneBy { def: PlaneDef::AtAngle { axis: AxisRef::Construction(ax2), reference: PlaneRef::Origin(OriginPlane::XY), angle: "90 deg".into() } });
    let mut eng = engine();
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, BodyId(rv, 0)).volume - PI * 75.0 * 10.0).abs() < 1e-6);
    let (o, d) = sc.axes[&ax];
    assert!(o.length() < 1e-9 && (d.z.abs() - 1.0).abs() < 1e-12);
    assert!((sc.planes[&p3].origin.z - 50.0).abs() < 1e-12 && sc.planes[&p3].z().z.abs() > 1.0 - 1e-12);
    assert!((sc.planes[&mid].origin.z - 25.0).abs() < 1e-12);
    // the angled plane contains the axis (y = 30, any x) and stands vertical: normal along ±y
    let fr = sc.planes[&ang];
    assert!((fr.origin.y - 30.0).abs() < 1e-12 && fr.z().normalize().y.abs() > 1.0 - 1e-9, "{fr:?}");
}

/// Copies of a construction plane or axis: where they are, what stands on them, and that a copy
/// keeps its number.
#[test]
fn construction_planes_and_axes_repeat() {
    let mut doc = Document::new("planes");
    let mut h = History::new();
    let p = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "5".into() });
    let line = |count: &str, spacing: &str| PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::Z), count: count.into(), spacing: spacing.into(), second: None, spread: Default::default() };
    let rows = add(&mut doc, &mut h, FeatureKind::ConstructionPattern { of: p, kind: line("4", "20"), skip: vec![3] });
    // an upright axis at x = 30, four round the origin
    let z = |x: &str, z: &str| [x.to_string(), "0".to_string(), z.to_string()];
    let a = add(&mut doc, &mut h, FeatureKind::ConstructionAxis { def: AxisDef::TwoPoints(z("30", "0"), z("30", "1")) });
    let ring = add(&mut doc, &mut h, FeatureKind::ConstructionPattern { of: a, kind: PatternKind::Circular { axis: AxisRef::Origin(OriginAxis::Z), count: "4".into(), angle: "360 deg".into(), both: false }, skip: vec![] });
    // a rod on the fourth plane, at 65, and its copy about the second axis, at (0, 30)
    let mut s = Sketch2d::default();
    s.add_rectangle([2.0, 29.0], [5.0, 31.0]);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Copy(rows, 4), s);
    let rod = add(&mut doc, &mut h, FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("10".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None });
    let set = add(&mut doc, &mut h, FeatureKind::Pattern { bodies: vec![BodyId(rod, 0)], kind: PatternKind::Circular { axis: AxisRef::Copy(ring, 2), count: "2".into(), angle: "180 deg".into(), both: false }, join: false, skip: vec![] });
    let mut e = engine();
    let sc = e.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let levels: Vec<(u32, f64)> = sc.plane_copies.iter().filter(|(k, _)| k.0 == rows).map(|(k, f)| (k.1, f.origin.z)).collect();
    assert_eq!(levels, [(2, 25.0), (4, 65.0)]);
    let at: Vec<glam::DVec3> = (2..5).map(|n| sc.axis_copies[&(ring, n)].0).collect();
    for (got, want) in at.iter().zip([glam::DVec3::new(0.0, 30.0, 0.0), glam::DVec3::new(-30.0, 0.0, 0.0), glam::DVec3::new(0.0, -30.0, 0.0)]) {
        assert!(got.distance(want) < 1e-9, "{at:?}");
    }
    // 3 x 2 x 10 from z 65, and its copy on the other side of the axis
    let m = solid(&sc, BodyId(rod, 0));
    assert!((m.volume - 60.0).abs() < 1e-9 && m.centroid.distance(glam::DVec3::new(3.5, 30.0, 70.0)) < 1e-9, "{m:?}");
    let other = sc.bodies.iter().find(|b| b.id.0 == set).expect("no copy").id;
    let turned = solid(&sc, other);
    assert!(turned.centroid.distance(glam::DVec3::new(-3.5, 30.0, 70.0)) < 1e-6, "{turned:?}");
    // closer together: what stands on the fourth goes along; fewer of them: it says what is gone
    let mut again = |kind, skip| {
        h.apply(&mut doc, &Command::EditFeature { id: rows, kind: FeatureKind::ConstructionPattern { of: p, kind, skip } }).unwrap();
        e.recompute(&doc)
    };
    let sc = again(line("5", "10"), vec![]);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, BodyId(rod, 0)).centroid.z - 40.0).abs() < 1e-9);
    for sc in [again(line("3", "10"), vec![]), again(line("5", "10"), vec![4])] {
        assert!(format!("{:?}", sc.status[&sk]).contains("gives no plane number 4"), "{:?}", sc.status[&sk]);
    }
    // only planes and axes; and the plane stays while the pattern needs it
    let wrong = add(&mut doc, &mut h, FeatureKind::ConstructionPattern { of: sk, kind: line("3", "10"), skip: vec![] });
    assert!(format!("{:?}", e.recompute(&doc).status[&wrong]).contains("choose a construction plane"));
    assert!(h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![p], cascade: false }).is_err());
    let back: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(back, doc);
}

/// A plane square to a ring at its start, carried round the ring, turning with it.
#[test]
fn construction_planes_along_a_path() {
    let mut doc = Document::new("planes round a ring");
    let mut h = History::new();
    let s3 = |a: f64, b: f64, c: f64| [a.to_string(), b.to_string(), c.to_string()];
    let p = add(&mut doc, &mut h, FeatureKind::ConstructionPlaneBy { def: PlaneDef::ThreePoints(s3(50.0, 0.0, 0.0), s3(51.0, 0.0, 0.0), s3(50.0, 0.0, 1.0)) });
    let mut ring = Sketch2d::default();
    ring.add_circle([0.0, 0.0], 50.0);
    let ring = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), ring);
    let kind = PatternKind::Path { path: PathRef { sketch: ring, curves: vec![], edges: vec![] }, count: "4".into(), distance: String::new(), orient: true, run: Default::default() };
    let set = add(&mut doc, &mut h, FeatureKind::ConstructionPattern { of: p, kind, skip: vec![] });
    let sc = engine().recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    for (n, at, across) in [(2, glam::DVec3::Y, glam::DVec3::X), (3, -glam::DVec3::X, glam::DVec3::Y), (4, -glam::DVec3::Y, glam::DVec3::X)] {
        let f = sc.plane_copies[&(set, n)];
        assert!(f.origin.distance(at * 50.0) < 1e-6 && f.z().normalize().dot(across).abs() > 1.0 - 1e-9, "{n}: {f:?}");
    }
}

#[test]
fn thicken_offset_body_and_text() {
    let mut doc = Document::new("thicken");
    let mut h = History::new();
    let mut eng = engine();
    // thicken the top of a 10 mm cube by 2 mm (one side) and by 2 mm split both ways
    let b = add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"]));
    let top = FaceRef { body: BodyId(b, 0), name: format!("{b}:+z"), hint: None };
    let t1 = add(&mut doc, &mut h, FeatureKind::Thicken { faces: vec![top.clone()], thickness: "2".into(), symmetric: false, op: BodyOp::NewBody, targets: vec![] });
    let t2 = add(&mut doc, &mut h, FeatureKind::Thicken { faces: vec![top], thickness: "2".into(), symmetric: true, op: BodyOp::NewBody, targets: vec![] });
    // offset copies: a cube grown by 1 (rounded edges and corners) and one shrunk by 1
    let c1 = add(&mut doc, &mut h, bx("10", "10", "10", ["50", "0", "0"]));
    let c2 = add(&mut doc, &mut h, bx("10", "10", "10", ["100", "0", "0"]));
    let c3 = add(&mut doc, &mut h, bx("10", "10", "10", ["150", "0", "0"]));
    add(&mut doc, &mut h, FeatureKind::OffsetBody { body: BodyId(c1, 0), distance: "1".into(), rounded: true });
    add(&mut doc, &mut h, FeatureKind::OffsetBody { body: BodyId(c2, 0), distance: "-1".into(), rounded: true });
    add(&mut doc, &mut h, FeatureKind::OffsetBody { body: BodyId(c3, 0), distance: "1".into(), rounded: false });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let v = |id| solid(&sc, id).volume;
    assert!((v(BodyId(t1, 0)) - 200.0).abs() < 1e-6, "{}", v(BodyId(t1, 0)));
    assert!((v(BodyId(t2, 0)) - 200.0).abs() < 1e-6);
    // the one-sided sheet sits on the top face, the symmetric one straddles it
    let bb = |id: BodyId| solid(&sc, id).centroid;
    assert!((bb(BodyId(t1, 0)).z - 11.0).abs() < 1e-6 || (bb(BodyId(t1, 0)).z - 9.0).abs() < 1e-6);
    assert!((bb(BodyId(t2, 0)).z - 10.0).abs() < 1e-6);
    let grown = 1000.0 + 600.0 + 30.0 * PI + 4.0 / 3.0 * PI;
    assert!((v(BodyId(c1, 0)) - grown).abs() < 1e-3, "{} vs {grown}", v(BodyId(c1, 0)));
    assert!((v(BodyId(c2, 0)) - 512.0).abs() < 1e-6, "{}", v(BodyId(c2, 0)));
    assert!((v(BodyId(c3, 0)) - 1728.0).abs() < 1e-6, "{}", v(BodyId(c3, 0)));

    // text: embossed onto and engraved into a plate's top face
    let mut doc = Document::new("text");
    let mut h = History::new();
    let p = add(&mut doc, &mut h, bx("60", "20", "5", ["0", "0", "0"]));
    let base = solid(&eng.recompute(&doc), BodyId(p, 0)).volume;
    let face = PlaneRef::Face(FaceRef { body: BodyId(p, 0), name: format!("{p}:+z"), hint: None });
    let tx = add(
        &mut doc,
        &mut h,
        FeatureKind::Text { plane: face.clone(), text: "HI".into(), position: ["5".into(), "5".into()], height: "8".into(), stroke: "1".into(), depth: "1".into(), op: BodyOp::Join, targets: vec![BodyId(p, 0)] },
    );
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let embossed = solid(&sc, BodyId(p, 0)).volume;
    assert!(embossed > base + 10.0, "{embossed} vs {base}");
    assert_eq!(sc.bodies.len(), 1);
    // engrave instead: the same ink volume comes out of the plate
    if let FeatureKind::Text { depth, op, .. } = &mut doc.features.iter_mut().find(|f| f.id == tx).unwrap().kind {
        *depth = "-1".into();
        *op = BodyOp::Cut;
    }
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let engraved = solid(&sc, BodyId(p, 0)).volume;
    assert!(((base - engraved) - (embossed - base)).abs() < 1e-6, "{} vs {}", base - engraved, embossed - base);
}

#[test]
fn interference_and_clearance() {
    let mut doc = Document::new("interference");
    let mut h = History::new();
    // A and B overlap by 2×10×10; C sits 3 mm from B; D is far away
    let a = add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"]));
    let b = add(&mut doc, &mut h, bx("10", "10", "10", ["8", "0", "0"]));
    let c = add(&mut doc, &mut h, bx("10", "10", "10", ["21", "0", "0"]));
    let _d = add(&mut doc, &mut h, bx("10", "10", "10", ["200", "0", "0"]));
    let mut eng = engine();
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0);
    let found = eng.interference(&[], 0.0).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].a, found[0].b), (BodyId(a, 0), BodyId(b, 0)));
    assert!((found[0].volume - 200.0).abs() < 1e-6);
    let near = eng.interference(&[], 5.0).unwrap();
    assert_eq!(near.len(), 2, "{near:?}");
    let bc = near.iter().find(|x| x.b == BodyId(c, 0)).unwrap();
    assert!((bc.distance - 3.0).abs() < 1e-6 && bc.volume == 0.0, "{bc:?}");
}

#[test]
fn projected_face_outline_is_associative() {
    let mut doc = Document::new("project");
    let mut h = History::new();
    // a 20×20×10 box with a Ø10 hole through its middle
    h.apply(&mut doc, &Command::SetParam { name: "w".into(), expr: "20 mm".into(), comment: String::new() }).unwrap();
    let b = add(&mut doc, &mut h, bx("w", "20", "10", ["0", "0", "0"]));
    let body = BodyId(b, 0);
    add(
        &mut doc,
        &mut h,
        FeatureKind::Primitive {
            kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "10".into() },
            plane: PlaneRef::Origin(OriginPlane::XY),
            origin: ["w / 2".into(), "10".into(), "0".into()],
            op: BodyOp::Cut,
            targets: vec![body],
        },
    );
    // a sketch on a plane 30 mm up that only projects the box's top face, then extruded 5 mm
    let up = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "30".into() });
    let sk = add(
        &mut doc,
        &mut h,
        FeatureKind::Sketch { plane: PlaneRef::Construction(up), sketch: Sketch2d::default(), projected: vec![ProjectRef::Face(FaceRef { body, name: format!("{b}:+z"), hint: None })] },
    );
    let e = add(&mut doc, &mut h, FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("5".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None });
    let mut eng = engine();
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let v = solid(&sc, BodyId(e, 0)).volume;
    assert!((v - 5.0 * (400.0 - 25.0 * PI)).abs() < 1e-6, "{v}");
    // the projection follows the box when it is made wider
    h.apply(&mut doc, &Command::SetParam { name: "w".into(), expr: "30 mm".into(), comment: String::new() }).unwrap();
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let v = solid(&sc, BodyId(e, 0)).volume;
    assert!((v - 5.0 * (600.0 - 25.0 * PI)).abs() < 1e-6, "{v}");
    // and survives a JSON round trip
    let json = serde_json::to_string(&doc).unwrap();
    assert!(json.contains("projected"));
    let back: Document = serde_json::from_str(&json).unwrap();
    assert_eq!(back, doc);
}

/// The name of a body's circular edge lying in the plane z = z0 (from the display polylines).
fn circle_edge_at(sc: &engine::Scene, id: BodyId, z0: f32) -> String {
    let b = sc.body(id).unwrap();
    for (i, (_, pts)) in b.mesh.edges.iter().enumerate() {
        if pts.len() > 8 && pts.iter().all(|p| (p[2] - z0).abs() < 1e-4) {
            return b.edge_names[i].clone();
        }
    }
    panic!("no circular edge at z = {z0}");
}

#[test]
fn joints_place_and_move_bodies() {
    let mut doc = Document::new("joints");
    let mut h = History::new();
    // a 20×20×5 plate at x = 50 with a Ø6 hole through its middle, and a 10 mm cube
    let plate = add(&mut doc, &mut h, bx("20", "20", "5", ["50", "0", "0"]));
    add(
        &mut doc,
        &mut h,
        FeatureKind::Primitive {
            kind: PrimitiveKind::Cylinder { radius: "3".into(), height: "5".into() },
            plane: PlaneRef::Origin(OriginPlane::XY),
            origin: ["60".into(), "10".into(), "0".into()],
            op: BodyOp::Cut,
            targets: vec![BodyId(plate, 0)],
        },
    );
    let cube = add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"]));
    let face = |b: FeatureId, n: &str| JointOrigin::Face(FaceRef { body: BodyId(b, 0), name: format!("{b}:{n}"), hint: None });
    let j = add(
        &mut doc,
        &mut h,
        FeatureKind::Joint {
            moving: BodyId(cube, 0),
            on_moving: face(cube, "-z"),
            target: face(plate, "+z"),
            kind: JointKind::Rigid,
            angle: String::new(),
            offset: String::new(),
            slide: Default::default(),
            tilt: String::new(),
            flip: false,
            limits: Default::default(),
            link: None,
            as_built: false,
            along: None,
        },
    );
    let mut eng = engine();
    // to a face, an edge or a corner of its own it is refused, and only that step fails
    let mut own = doc.clone();
    let edge = construct_model::EdgeRef { body: BodyId(cube, 0), name: format!("{cube}:+x&{cube}:+z"), hint: None };
    for on in [face(cube, "+z"), JointOrigin::On(AlignOn::Edge { edge: edge.clone(), at: Default::default() }), JointOrigin::On(AlignOn::Corner { corner: edge.clone(), end: false })] {
        let FeatureKind::Joint { target, .. } = &mut own.features.iter_mut().find(|f| f.id == j).unwrap().kind else { panic!() };
        *target = on;
        let sc = eng.recompute(&own);
        assert!(sc.errors() == 1 && sc.status[&j].errors[0].contains("joined to itself"), "{:?}", sc.status);
        assert!((solid(&sc, BodyId(cube, 0)).bbox_max - glam::DVec3::splat(10.0)).length() < 1e-9);
    }
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let close = |a: glam::DVec3, b: glam::DVec3| (a - b).length() < 1e-6;
    let m = solid(&sc, BodyId(cube, 0));
    // the cube sits centred on the plate's top: the plate's face centroid is pulled off-centre
    // by nothing (the hole is in the middle), so the cube spans x 55..65, y 5..15, z 5..15
    assert!(close(m.bbox_min, glam::DVec3::new(55.0, 5.0, 5.0)) && close(m.bbox_max, glam::DVec3::new(65.0, 15.0, 15.0)), "{:?} {:?}", m.bbox_min, m.bbox_max);
    // a revolute joint turned 45° and lifted 3: the corners reach 5√2 from the axis
    if let FeatureKind::Joint { kind, angle, offset, .. } = &mut doc.features.iter_mut().find(|f| f.id == j).unwrap().kind {
        *kind = JointKind::Revolute;
        *angle = "45 deg".into();
        *offset = "3".into();
    }
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let m = solid(&sc, BodyId(cube, 0));
    let r = 5.0 * 2f64.sqrt();
    assert!(close(m.bbox_min, glam::DVec3::new(60.0 - r, 10.0 - r, 8.0)) && close(m.bbox_max, glam::DVec3::new(60.0 + r, 10.0 + r, 18.0)), "{:?} {:?}", m.bbox_min, m.bbox_max);
    assert!((m.volume - 1000.0).abs() < 1e-6);
    // limits: angle 0..30°, offset up to 2 → the 45° / 3 drive is held at 30° / 2, with warnings
    if let FeatureKind::Joint { limits, .. } = &mut doc.features.iter_mut().find(|f| f.id == j).unwrap().kind {
        limits.angle = ["0 deg".into(), "30 deg".into()];
        limits.offset = [String::new(), "2".into()];
    }
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert_eq!(sc.status[&j].warnings.len(), 2, "{:?}", sc.status[&j]);
    let m = solid(&sc, BodyId(cube, 0));
    // a 10 square turned 30°: half-width 5(cos 30° + sin 30°)
    let hw = 5.0 * (30f64.to_radians().cos() + 30f64.to_radians().sin());
    assert!(close(m.bbox_min, glam::DVec3::new(60.0 - hw, 10.0 - hw, 7.0)) && close(m.bbox_max, glam::DVec3::new(60.0 + hw, 10.0 + hw, 17.0)), "{:?} {:?}", m.bbox_min, m.bbox_max);
    // reversed limits are an error; clearing them frees the joint again
    if let FeatureKind::Joint { limits, .. } = &mut doc.features.iter_mut().find(|f| f.id == j).unwrap().kind {
        limits.angle = ["40 deg".into(), "10 deg".into()];
    }
    assert!(!eng.recompute(&doc).status[&j].errors.is_empty());
    if let FeatureKind::Joint { limits, .. } = &mut doc.features.iter_mut().find(|f| f.id == j).unwrap().kind {
        *limits = Default::default();
    }
    let sc = eng.recompute(&doc);
    assert!(sc.status[&j].warnings.is_empty());

    // a Ø6 pin, 10 long, seated in the hole by its bottom edge on the hole's top rim, pushed
    // 5 down so it passes through the plate
    let pin = add(
        &mut doc,
        &mut h,
        FeatureKind::Primitive {
            kind: PrimitiveKind::Cylinder { radius: "3".into(), height: "10".into() },
            plane: PlaneRef::Origin(OriginPlane::XY),
            origin: ["-40".into(), "0".into(), "0".into()],
            op: BodyOp::NewBody,
            targets: vec![],
        },
    );
    let sc = eng.recompute(&doc);
    let pin_edge = circle_edge_at(&sc, BodyId(pin, 0), 0.0);
    let rim = circle_edge_at(&sc, BodyId(plate, 0), 5.0);
    add(
        &mut doc,
        &mut h,
        FeatureKind::Joint {
            moving: BodyId(pin, 0),
            on_moving: JointOrigin::Circle(EdgeRef { body: BodyId(pin, 0), name: pin_edge, hint: None }),
            target: JointOrigin::Circle(EdgeRef { body: BodyId(plate, 0), name: rim, hint: None }),
            kind: JointKind::Cylindrical,
            angle: String::new(),
            offset: "-5".into(),
            slide: Default::default(),
            tilt: String::new(),
            flip: false,
            limits: Default::default(),
            link: None,
            as_built: false,
            along: None,
        },
    );
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let m = solid(&sc, BodyId(pin, 0));
    assert!((m.centroid.truncate() - glam::DVec2::new(60.0, 10.0)).length() < 1e-6, "{:?}", m.centroid);
    assert!((m.bbox_min.z - 0.0).abs() < 1e-6 && (m.bbox_max.z - 10.0).abs() < 1e-6, "{:?} {:?}", m.bbox_min, m.bbox_max);
    // the pin fills the hole exactly: no overlap with the plate
    let hits = eng.interference(&[BodyId(pin, 0), BodyId(plate, 0)], 0.0).unwrap();
    assert!(hits.is_empty(), "{hits:?}");
}

fn sheet_area(s: &engine::Scene, id: BodyId) -> f64 {
    match &s.body(id).unwrap_or_else(|| panic!("no body {id}: {:?}", s.status)).kind {
        SceneBodyKind::Sheet { area, .. } => *area,
        k => panic!("{id} is not a sheet: {k:?}"),
    }
}

/// The sides of the primitives as surfaces: exact areas, facing out, in place.
#[test]
fn surface_primitives() {
    use glam::DVec3;
    let (mut doc, mut h) = (Document::new("surface primitives"), History::new());
    let t = |s: &str| s.to_string();
    let k = |kind| FeatureKind::SurfacePrimitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["5".into(), "6".into(), "7".into()] };
    let f = add(&mut doc, &mut h, k(PrimitiveKind::Sphere { radius: t("3") }));
    let mut e = engine();
    let at = DVec3::new(5.0, 6.0, 7.0);
    let slant = (9.0f64 + 64.0).sqrt();
    for (kind, want, middle, faces) in [
        (PrimitiveKind::Box { x: t("4"), y: t("6"), z: t("8") }, 160.0, DVec3::new(2.0, 3.0, 4.0), 4),
        (PrimitiveKind::Cylinder { radius: t("3"), height: t("8") }, 48.0 * PI, DVec3::Z * 4.0, 1),
        (PrimitiveKind::Sphere { radius: t("3") }, 36.0 * PI, DVec3::ZERO, 1),
        (PrimitiveKind::Cone { r1: t("5"), r2: t("2"), height: t("8") }, PI * 7.0 * slant, DVec3::Z, 1),
        (PrimitiveKind::Cone { r1: t("3"), r2: t("0"), height: t("8") }, PI * 3.0 * slant, DVec3::Z, 1),
        (PrimitiveKind::Cone { r1: t("0"), r2: t("3"), height: t("8") }, PI * 3.0 * slant, DVec3::Z * 7.0, 1),
        (PrimitiveKind::Torus { major: t("10"), minor: t("3") }, 120.0 * PI * PI, DVec3::ZERO, 1),
    ] {
        let name = format!("{kind:?}");
        h.apply(&mut doc, &Command::EditFeature { id: f, kind: k(kind.clone()) }).unwrap();
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{name}: {:?}", s.status);
        let id = BodyId(f, 0);
        let area = sheet_area(&s, id);
        assert!((area - want).abs() < 1e-6 * want, "{name}: {area} {want}");
        let m = &s.body(id).unwrap().mesh;
        assert_eq!(m.faces.len(), faces, "{name}");
        for (p, n) in m.positions.iter().zip(&m.normals) {
            let (p, n) = (DVec3::from(p.map(f64::from)) - at, DVec3::from(n.map(f64::from)));
            let from = if matches!(kind, PrimitiveKind::Torus { .. }) { DVec3::new(p.x, p.y, 0.0).normalize() * 10.0 } else { middle };
            // the points of a cone's tip have no side to face
            assert!(n.dot(p - from) > -1e-6, "{name} faces in at {p}");
        }
    }
    for bad in [PrimitiveKind::Torus { major: t("3"), minor: t("3") }, PrimitiveKind::Cone { r1: t("0"), r2: t("0"), height: t("8") }, PrimitiveKind::Sphere { radius: t("0") }] {
        h.apply(&mut doc, &Command::EditFeature { id: f, kind: k(bad.clone()) }).unwrap();
        assert!(!e.recompute(&doc).status[&f].ok(), "{bad:?}");
    }
}

/// Boundary Patch closes a round opening of one edge exactly, and one that is not flat.
#[test]
fn boundary_patches_cap_round_and_bent_openings() {
    let (mut doc, mut h) = (Document::new("caps"), History::new());
    let tube = add(&mut doc, &mut h, FeatureKind::SurfacePrimitive { kind: PrimitiveKind::Cylinder { radius: "3".into(), height: "8".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "0".into()] });
    let cube = add(&mut doc, &mut h, bx("10", "10", "10", ["50", "0", "0"]));
    let mut e = engine();
    let s = e.recompute(&doc);
    let edges = |f: FeatureId, on: &dyn Fn([f32; 3]) -> bool| -> Vec<EdgeRef> {
        let b = s.body(BodyId(f, 0)).unwrap();
        b.mesh.edges.iter().zip(&b.edge_names).filter(|((_, p), _)| p.iter().all(|p| on(*p))).map(|(_, n)| EdgeRef { body: BodyId(f, 0), name: n.clone(), hint: None }).collect()
    };
    let rim = |z: f32| edges(tube, &|p| (p[2] - z).abs() < 1e-4);
    assert_eq!((rim(0.0).len(), rim(8.0).len()), (1, 1));
    let caps: Vec<BodyId> = [0.0, 8.0].map(|z| BodyId(add(&mut doc, &mut h, patch(rim(z), Meeting::Touch, vec![])), 0)).to_vec();
    // the six edges of the cube that touch neither of two opposite corners
    let off = |c: [f32; 3]| move |p: [f32; 3]| (0..3).any(|i| (p[i] - c[i]).abs() > 1e-4);
    let (a, b) = (off([50.0, 0.0, 0.0]), off([60.0, 10.0, 10.0]));
    let bent = edges(cube, &|p| a(p) && b(p));
    assert_eq!(bent.len(), 6);
    let bent = add(&mut doc, &mut h, patch(bent, Meeting::Touch, vec![]));
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    for c in &caps {
        assert!((sheet_area(&s, *c) - 9.0 * PI).abs() < 1e-9, "{}", sheet_area(&s, *c));
    }
    // each cap faces away from the tube
    for (c, up) in caps.iter().zip([-1.0, 1.0]) {
        assert!(s.body(*c).unwrap().mesh.normals.iter().all(|n| (n[2] - up).abs() < 1e-6));
    }
    // more than the loop seen along the cube's diagonal, less than the three faces it goes round
    let area = sheet_area(&s, BodyId(bent, 0));
    assert!(area > 100.0 * 3f64.sqrt() && area < 300.0, "{area}");
    // all three stitched are the solid cylinder
    add(&mut doc, &mut h, FeatureKind::Stitch { bodies: vec![BodyId(tube, 0), caps[0], caps[1]], tolerance: "0.001".into() });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!((solid(&s, BodyId(tube, 0)).volume - 72.0 * PI).abs() < 1e-6);
    // one straight edge closes nothing
    let one = edges(cube, &|p| p[1].abs() < 1e-4 && p[2].abs() < 1e-4);
    assert_eq!(one.len(), 1);
    let bad = add(&mut doc, &mut h, patch(one, Meeting::Touch, vec![]));
    assert!(e.recompute(&doc).status[&bad].errors[0].contains("rest of the edges"));
}

/// Offset surfaces against areas worked out by hand: flat, round, across a sharp edge and
/// along a rounded one.
#[test]
fn surfaces_stand_off_faces() {
    let mut doc = Document::new("offsets");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "gap".into(), expr: "5 mm".into(), comment: String::new() }).unwrap();
    let b = add(&mut doc, &mut h, bx("40", "30", "20", ["0", "0", "0"]));
    let c = add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "12".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["100".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] });
    let mut eng = engine();
    let s = eng.recompute(&doc);
    let names = |b| s.body(BodyId(b, 0)).unwrap().face_names.clone();
    let round = names(c).into_iter().find(|n| !n.ends_with("top") && !n.ends_with("bottom") && !n.contains(":+") && !n.contains(":-")).unwrap_or_else(|| panic!("{:?}", names(c)));
    let of = |b: FeatureId, n: &str| FaceRef { body: BodyId(b, 0), name: if n.starts_with(['+', '-']) { format!("{b}:{n}") } else { n.into() }, hint: None };
    let off = |faces: Vec<FaceRef>, d: &str| FeatureKind::OffsetSurface { faces, distance: d.into() };
    let top = |d: &str| off(vec![of(b, "+z")], d);
    let edge = |d: &str| off(vec![of(b, "+z"), of(b, "+x")], d);
    let f = add(&mut doc, &mut h, top("gap"));
    let mut check = |doc: &Document, want: f64, lo: [f64; 3], hi: [f64; 3]| {
        let s = eng.recompute(doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let body = s.body(BodyId(f, 0)).unwrap();
        assert!(body.problems.is_empty(), "{:?}", body.problems);
        assert!((sheet_area(&s, BodyId(f, 0)) - want).abs() < 1e-6, "{} {want}", sheet_area(&s, BodyId(f, 0)));
        let at = |g: fn(f64, f64) -> f64, from: f64| (0..3).map(|i| body.mesh.positions.iter().fold(from, |m, p| g(m, p[i] as f64))).collect::<Vec<_>>();
        let (a, z) = (at(f64::min, f64::MAX), at(f64::max, f64::MIN));
        assert!((0..3).all(|i| (a[i] - lo[i]).abs() < 1e-4 && (z[i] - hi[i]).abs() < 1e-4), "{a:?} {z:?}");
        // what it stands off is left as it was
        assert!((solid(&s, BodyId(b, 0)).volume - 24000.0).abs() < 1e-6);
        body.face_names.clone()
    };
    let one = check(&doc, 1200.0, [0.0, 0.0, 25.0], [40.0, 30.0, 25.0]);
    let mut set = |doc: &mut Document, k: FeatureKind| h.apply(doc, &Command::EditFeature { id: f, kind: k }).unwrap();
    set(&mut doc, top("-3"));
    // the same face by name, wherever it goes
    assert_eq!(check(&doc, 1200.0, [0.0, 0.0, 17.0], [40.0, 30.0, 17.0]), one);
    // two sides run on to meet outside the box, and are cut back inside it
    set(&mut doc, edge("gap"));
    let two = check(&doc, 30.0 * 45.0 + 30.0 * 25.0, [0.0, 0.0, 0.0], [45.0, 30.0, 25.0]);
    assert!(two.len() == 2 && two[0] != two[1], "{two:?}");
    set(&mut doc, edge("-gap"));
    let back = check(&doc, 30.0 * 35.0 + 30.0 * 15.0, [0.0, 0.0, 0.0], [35.0, 30.0, 15.0]);
    assert!(back.iter().all(|n| two.contains(n)), "{two:?} {back:?}");
    // a round side, out and in
    set(&mut doc, off(vec![of(c, &round)], "2"));
    check(&doc, 2.0 * PI * 7.0 * 12.0, [93.0, -7.0, 0.0], [107.0, 7.0, 12.0]);
    set(&mut doc, off(vec![of(c, &round)], "-2"));
    check(&doc, 2.0 * PI * 3.0 * 12.0, [97.0, -3.0, 0.0], [103.0, 3.0, 12.0]);
    // further in than its own radius, faces apart, and nowhere at all are refused
    for (k, why) in [(off(vec![of(c, &round)], "-6"), ""), (off(vec![of(b, "+z"), of(b, "-z")], "1"), "separate pieces"), (top("0"), "must not be zero")] {
        set(&mut doc, k);
        let s = engine().recompute(&doc);
        let e = &s.status[&f].errors;
        assert!(e.len() == 1 && e[0].contains(why) && s.body(BodyId(f, 0)).is_none(), "{e:?}");
    }
    // over a rounded edge: the top, the round and the side
    let mut d2 = Document::new("round");
    let mut h2 = History::new();
    let b = add(&mut d2, &mut h2, bx("40", "30", "20", ["0", "0", "0"]));
    let mut eng = engine();
    eng.recompute(&d2);
    let e = eng.edge_names(BodyId(b, 0)).into_values().find(|n| n.contains("+x") && n.contains("+z")).unwrap();
    let fi = add(&mut d2, &mut h2, FeatureKind::Fillet { edges: vec![EdgeRef { body: BodyId(b, 0), name: e, hint: None }], radius: "5".into(), radius_end: String::new(), how: Default::default() });
    let s = eng.recompute(&d2);
    let all = s.body(BodyId(b, 0)).unwrap().face_names.clone();
    let r = all.iter().find(|n| n.starts_with(&format!("{fi}:"))).unwrap_or_else(|| panic!("{all:?}"));
    let f = add(&mut d2, &mut h2, off(vec![FaceRef { body: BodyId(b, 0), name: format!("{b}:+z"), hint: None }, FaceRef { body: BodyId(b, 0), name: r.clone(), hint: None }, FaceRef { body: BodyId(b, 0), name: format!("{b}:+x"), hint: None }], "3"));
    let s = eng.recompute(&d2);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let want = 30.0 * (35.0 + 15.0 + PI / 2.0 * 8.0);
    assert!((sheet_area(&s, BodyId(f, 0)) - want).abs() < 1e-6, "{} {want}", sheet_area(&s, BodyId(f, 0)));
}

#[test]
fn solids_that_lie_on_each_other_are_not_stitched() {
    let (mut doc, mut h, mut eng) = (Document::new("t"), History::default(), engine());
    let large = add(&mut doc, &mut h, bx("20", "20", "20", ["0", "0", "0"]));
    let small = add(&mut doc, &mut h, bx("9", "9", "9", ["0", "0", "0"]));
    let sewn = add(&mut doc, &mut h, FeatureKind::Stitch { bodies: vec![BodyId(small, 0), BodyId(large, 0)], tolerance: "0.01".into() });
    let s = eng.recompute(&doc);
    assert!(s.status[&sewn].errors.iter().any(|e| e.contains("lie on each other")), "{:?}", s.status[&sewn]);
    // both are there as before
    assert!((solid(&s, BodyId(large, 0)).volume - 8000.0).abs() < 1e-6 && (solid(&s, BodyId(small, 0)).volume - 729.0).abs() < 1e-6);
}

#[test]
fn surfaces_extrude_revolve_patch_stitch_reverse() {
    let mut doc = Document::new("surfaces");
    let mut h = History::new();
    // an open L (30 + 20) extruded 10 as a surface: two faces, area 500, named by segment
    let mut l = Sketch2d::default();
    l.add_line_xy([0.0, 0.0], [30.0, 0.0]);
    l.add_line_xy([30.0, 0.0], [30.0, 20.0]);
    let skl = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), l);
    let ext = add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: skl, curves: vec![], distance: "10".into(), symmetric: false });
    // a closed cylinder surface: the profile 0,0 → 5,0 → 5,12 → 0,12 on XZ turned about Z
    let mut c = Sketch2d::default();
    c.add_line_xy([0.0, 0.0], [5.0, 0.0]);
    c.add_line_xy([5.0, 0.0], [5.0, 12.0]);
    c.add_line_xy([5.0, 12.0], [0.0, 12.0]);
    let skc = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XZ), c);
    let cyl = add(&mut doc, &mut h, FeatureKind::SurfaceRevolve { sketch: skc, curves: vec![], axis: AxisRef::Origin(OriginAxis::Z), angle: "360 deg".into() });
    // a box built from surfaces: four walls extruded from a square, a patch below and one on top
    let mut sq = Sketch2d::default();
    sq.add_rectangle([100.0, 0.0], [110.0, 10.0]);
    let sks = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), sq.clone());
    let walls = add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: sks, curves: vec![], distance: "8".into(), symmetric: false });
    let bottom = add(&mut doc, &mut h, FeatureKind::Patch { sketch: sks, profiles: vec![] });
    let up = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "8".into() });
    let skt = sketch_on(&mut doc, &mut h, PlaneRef::Construction(up), sq);
    let top = add(&mut doc, &mut h, FeatureKind::Patch { sketch: skt, profiles: vec![] });
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!((sheet_area(&s, BodyId(ext, 0)) - 500.0).abs() < 1e-6);
    let names = &s.body(BodyId(ext, 0)).unwrap().face_names;
    assert_eq!(names.len(), 2);
    let normal_sum = |s: &engine::Scene| {
        let m = &s.body(BodyId(ext, 0)).unwrap().mesh;
        m.normals.iter().fold([0.0f64; 3], |a, n| [a[0] + n[0] as f64, a[1] + n[1] as f64, a[2] + n[2] as f64])
    };
    let before = normal_sum(&s);
    assert!(names.iter().all(|n| n.starts_with(&format!("{ext}:s"))), "{names:?}");
    let cyl_area = 2.0 * PI * 25.0 + 2.0 * PI * 5.0 * 12.0;
    assert!((sheet_area(&s, BodyId(cyl, 0)) - cyl_area).abs() < 1e-6, "{}", sheet_area(&s, BodyId(cyl, 0)));
    assert!((sheet_area(&s, BodyId(walls, 0)) - 320.0).abs() < 1e-6);
    assert!((sheet_area(&s, BodyId(bottom, 0)) - 100.0).abs() < 1e-6);
    for b in [ext, cyl, walls, bottom, top] {
        let p = &s.body(BodyId(b, 0)).unwrap().problems;
        assert!(p.is_empty(), "{b}: {p:?}");
    }
    // stitching the closed cylinder surface makes a solid; so do the box's six faces
    let st1 = add(&mut doc, &mut h, FeatureKind::Stitch { bodies: vec![BodyId(cyl, 0)], tolerance: "0.001".into() });
    let st2 = add(&mut doc, &mut h, FeatureKind::Stitch { bodies: vec![BodyId(walls, 0), BodyId(bottom, 0), BodyId(top, 0)], tolerance: "0.001".into() });
    // stitching the open L leaves a surface, with a warning
    let st3 = add(&mut doc, &mut h, FeatureKind::Stitch { bodies: vec![BodyId(ext, 0)], tolerance: "0.001".into() });
    let rev = add(&mut doc, &mut h, FeatureKind::ReverseNormal { body: BodyId(ext, 0) });
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!((solid(&s, BodyId(cyl, 0)).volume - PI * 25.0 * 12.0).abs() < 1e-6);
    assert!((solid(&s, BodyId(walls, 0)).volume - 800.0).abs() < 1e-6, "{}", solid(&s, BodyId(walls, 0)).volume);
    assert!(s.body(BodyId(bottom, 0)).is_none() && s.body(BodyId(top, 0)).is_none());
    assert!(s.status[&st3].warnings.iter().any(|w| w.contains("open edges")), "{:?}", s.status[&st3]);
    assert!((sheet_area(&s, BodyId(ext, 0)) - 500.0).abs() < 1e-6);
    // reversed: the summed normals point the other way
    let after = normal_sum(&s);
    let dot = before[0] * after[0] + before[1] * after[1] + before[2] * after[2];
    assert!(dot < -0.5 * (before[0].powi(2) + before[1].powi(2) + before[2].powi(2)), "{before:?} {after:?}");
    let _ = (st1, st2, rev);
    // the stitched box is a real solid: a boolean cut through it works
    let cut = add(&mut doc, &mut h, bx("2", "2", "20", ["104", "4", "-5"]));
    add(&mut doc, &mut h, FeatureKind::Combine { target: BodyId(walls, 0), tools: vec![BodyId(cut, 0)], op: BodyOp::Cut, keep_tools: false });
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!((solid(&s, BodyId(walls, 0)).volume - (800.0 - 32.0)).abs() < 1e-6);
}

/// Surfaces trimmed by surfaces, against areas worked out by hand.
#[test]
fn surfaces_are_trimmed_by_surfaces() {
    let mut doc = Document::new("trims");
    let mut h = History::new();
    let plane = |p| PlaneRef::Origin(p);
    let mut wall = |doc: &mut Document, p: OriginPlane, s: Sketch2d| {
        let sk = sketch_on(doc, &mut h, plane(p), s);
        BodyId(add(doc, &mut h, FeatureKind::SurfaceExtrude { sketch: sk, curves: vec![], distance: "40".into(), symmetric: true }), 0)
    };
    let lines = |pts: &[[f64; 2]]| {
        let mut s = Sketch2d::default();
        let ids: Vec<_> = pts.iter().map(|p| s.add_point(p[0], p[1])).collect();
        ids.windows(2).for_each(|w| { s.add_line(w[0], w[1]); });
        s
    };
    let arc = |a: f64, b: f64| {
        let mut s = Sketch2d::default();
        s.add_arc([0.0, 0.0], 10.0, a.to_radians(), b.to_radians());
        s
    };
    // what cuts: upright through x 10, the same but too short, a round one of radius 10 past the
    // corner and one that stops short of the sides, one that folds, and a slope over a pin
    let upright = wall(&mut doc, OriginPlane::XY, lines(&[[10.0, -30.0], [10.0, 30.0]]));
    let short = wall(&mut doc, OriginPlane::XY, lines(&[[10.0, -30.0], [10.0, 8.0]]));
    let round = wall(&mut doc, OriginPlane::XY, arc(-20.0, 110.0));
    let inside = wall(&mut doc, OriginPlane::XY, arc(10.0, 80.0));
    let corner = wall(&mut doc, OriginPlane::XY, lines(&[[5.0, -30.0], [5.0, 12.0], [30.0, 12.0]]));
    let slope = wall(&mut doc, OriginPlane::XZ, lines(&[[-10.0, 2.0], [10.0, 10.0]]));
    // what is cut: a flat 20 square, an L of two walls, and the round side of a pin
    let mut sq = Sketch2d::default();
    sq.add_rectangle([0.0, 0.0], [20.0, 20.0]);
    let sq = sketch_on(&mut doc, &mut h, plane(OriginPlane::XY), sq);
    let flat = BodyId(add(&mut doc, &mut h, FeatureKind::Patch { sketch: sq, profiles: vec![] }), 0);
    let l = sketch_on(&mut doc, &mut h, plane(OriginPlane::XY), lines(&[[0.0, 0.0], [30.0, 0.0], [30.0, 20.0]]));
    let l = BodyId(add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: l, curves: vec![], distance: "10".into(), symmetric: false }), 0);
    let pin = sketch_on(&mut doc, &mut h, plane(OriginPlane::XZ), lines(&[[5.0, 0.0], [5.0, 12.0]]));
    let pin = BodyId(add(&mut doc, &mut h, FeatureKind::SurfaceRevolve { sketch: pin, curves: vec![], axis: AxisRef::Origin(OriginAxis::Z), angle: "360 deg".into() }), 0);
    let solid_one = BodyId(add(&mut doc, &mut h, bx("5", "5", "5", ["200", "0", "0"])), 0);
    let trim = |body, by, flip| FeatureKind::Trim { body, tool: TrimTool::Body(by), flip };
    let t = add(&mut doc, &mut h, trim(flat, upright, false));
    let mut eng = engine();
    let quarter = PI * 25.0;
    for (body, by, want) in [
        (flat, upright, [200.0, 200.0]),
        (l, upright, [100.0, 400.0]),
        (flat, round, [quarter, 400.0 - quarter]),
        (flat, corner, [15.0 * 12.0, 400.0 - 15.0 * 12.0]),
        (pin, slope, [2.0 * PI * 5.0 * 6.0, 2.0 * PI * 5.0 * 6.0]),
    ] {
        let mut got: Vec<f64> = [false, true]
            .map(|flip| {
                h.apply(&mut doc, &Command::EditFeature { id: t, kind: trim(body, by, flip) }).unwrap();
                let s = eng.recompute(&doc);
                assert_eq!(s.errors(), 0, "{body} {by} {:?}", s.status[&t]);
                assert!(s.body(body).unwrap().problems.is_empty());
                sheet_area(&s, body)
            })
            .to_vec();
        got.sort_by(f64::total_cmp);
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4), "{body} by {by}: {got:?} {want:?}");
    }
    // the pin keeps what is under the slope on one side: the side its normal points from
    for flip in [false, true] {
        h.apply(&mut doc, &Command::EditFeature { id: t, kind: trim(pin, slope, flip) }).unwrap();
        let s = eng.recompute(&doc);
        let n = s.body(slope).unwrap().mesh.normals[0];
        let top = s.body(pin).unwrap().mesh.positions.iter().fold(0.0f32, |m, p| m.max(p[2]));
        assert_eq!(top > 11.9, (n[2] > 0.0) == flip, "{n:?} {top}");
    }
    // cutters that stop inside, or do not meet it, itself, and a solid to be cut are refused
    for (body, by, why) in [(flat, short, "extend it"), (flat, inside, "extend it"), (pin, upright, "does not cross"), (flat, flat, "another body"), (solid_one, upright, "Split Body")] {
        h.apply(&mut doc, &Command::EditFeature { id: t, kind: trim(body, by, false) }).unwrap();
        let s = eng.recompute(&doc);
        let e = &s.status[&t].errors;
        assert!(e.len() == 1 && e[0].contains(why), "{body} by {by}: {e:?}");
    }
}

#[test]
fn boundary_patch_trim_and_unstitch() {
    let mut doc = Document::new("surfaces2");
    let mut h = History::new();
    // an open-topped box of surfaces: four walls 8 high on a 10 square, and a floor
    let mut sq = Sketch2d::default();
    sq.add_rectangle([0.0, 0.0], [10.0, 10.0]);
    let sks = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), sq);
    let walls = add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: sks, curves: vec![], distance: "8".into(), symmetric: false });
    let floor = add(&mut doc, &mut h, FeatureKind::Patch { sketch: sks, profiles: vec![] });
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    // the walls' four top edges, found by position
    let wb = s.body(BodyId(walls, 0)).unwrap();
    let top: Vec<EdgeRef> = wb
        .mesh
        .edges
        .iter()
        .zip(&wb.edge_names)
        .filter(|((_, pts), _)| pts.iter().all(|p| (p[2] - 8.0).abs() < 1e-4))
        .map(|(_, n)| EdgeRef { body: BodyId(walls, 0), name: n.clone(), hint: None })
        .collect();
    assert_eq!(top.len(), 4, "{:?}", wb.edge_names);
    let lid = add(&mut doc, &mut h, patch(top, Meeting::Touch, vec![]));
    add(&mut doc, &mut h, FeatureKind::Stitch { bodies: vec![BodyId(walls, 0), BodyId(floor, 0), BodyId(lid, 0)], tolerance: "0.001".into() });
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let v = solid(&s, BodyId(walls, 0)).volume;
    assert!((v - 800.0).abs() < 1e-3, "{v}");
    // unstitch a 10 × 20 × 30 box into six faces; trim the open L by planes and a box
    let b = add(&mut doc, &mut h, bx("10", "20", "30", ["50", "0", "0"]));
    let un = add(&mut doc, &mut h, FeatureKind::Unstitch { body: BodyId(b, 0) });
    let mut l = Sketch2d::default();
    l.add_line_xy([0.0, 50.0], [30.0, 50.0]);
    l.add_line_xy([30.0, 50.0], [30.0, 70.0]);
    let skl = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), l);
    let l1 = add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: skl, curves: vec![], distance: "10".into(), symmetric: false });
    let l2 = add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: skl, curves: vec![], distance: "10".into(), symmetric: false });
    let l3 = add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: skl, curves: vec![], distance: "10".into(), symmetric: false });
    let at4 = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "4".into() });
    add(&mut doc, &mut h, FeatureKind::Trim { body: BodyId(l1, 0), tool: TrimTool::Plane(PlaneRef::Construction(at4)), flip: false });
    add(&mut doc, &mut h, FeatureKind::Trim { body: BodyId(l2, 0), tool: TrimTool::Plane(PlaneRef::Construction(at4)), flip: true });
    let cutter = add(&mut doc, &mut h, bx("10", "10", "20", ["-1", "45", "-5"]));
    add(&mut doc, &mut h, FeatureKind::Trim { body: BodyId(l3, 0), tool: TrimTool::Body(BodyId(cutter, 0)), flip: false });
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let faces: Vec<f64> = (0..6).map(|i| sheet_area(&s, BodyId(un, i))).collect();
    let mut sorted = faces.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let want = [200.0, 200.0, 300.0, 300.0, 600.0, 600.0];
    assert!(sorted.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{faces:?}");
    assert!(s.body(BodyId(b, 0)).is_none());
    // below z = 4: 50 × 4; above: 50 × 6; the box (x −1..9) removes 9 of the first leg's 30
    assert!((sheet_area(&s, BodyId(l1, 0)) - 200.0).abs() < 1e-6, "{}", sheet_area(&s, BodyId(l1, 0)));
    assert!((sheet_area(&s, BodyId(l2, 0)) - 300.0).abs() < 1e-6, "{}", sheet_area(&s, BodyId(l2, 0)));
    assert!((sheet_area(&s, BodyId(l3, 0)) - 410.0).abs() < 1e-6, "{}", sheet_area(&s, BodyId(l3, 0)));
}

#[test]
fn assembly_constraints_seat_a_pin_in_a_hole() {
    let mut doc = Document::new("asm");
    let mut h = History::new();
    let cyl = |r: &str, ht: &str, at: [&str; 3], op: BodyOp, targets: Vec<BodyId>| FeatureKind::Primitive {
        kind: PrimitiveKind::Cylinder { radius: r.into(), height: ht.into() },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: [at[0].into(), at[1].into(), at[2].into()],
        op,
        targets,
    };
    let plate = add(&mut doc, &mut h, bx("40", "40", "10", ["0", "0", "0"]));
    let hole = add(&mut doc, &mut h, cyl("3", "30", ["20", "20", "-5"], BodyOp::Cut, vec![BodyId(plate, 0)]));
    // the pin starts off somewhere else, tipped over about x by 90 degrees
    let pin = add(&mut doc, &mut h, cyl("3", "20", ["100", "50", "7"], BodyOp::NewBody, vec![]));
    add(&mut doc, &mut h, FeatureKind::Move { bodies: vec![BodyId(pin, 0)], translate: ["0".into(), "0".into(), "0".into()], axis: OriginAxis::X, angle: "90 deg".into() });
    let face = |b: FeatureId, n: String| FaceRef { body: BodyId(b, 0), name: n, hint: None };
    let con = add(
        &mut doc,
        &mut h,
        FeatureKind::Constrain {
            moving: BodyId(pin, 0),
            constraints: vec![
                AsmConstraint { kind: AsmKind::Mate, a: GeoRef::Face(face(pin, format!("{pin}:bottom"))), b: GeoRef::Face(face(plate, format!("{plate}:+z"))), value: "2 mm".into() },
                AsmConstraint { kind: AsmKind::Concentric, a: GeoRef::Face(face(pin, format!("{pin}:side"))), b: GeoRef::Face(face(plate, format!("{hole}:side"))), value: String::new() },
            ],
        },
    );
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let m = solid(&s, BodyId(pin, 0));
    // seated 2 above the plate's top, standing on the hole's axis
    assert!((m.bbox_min.z - 12.0).abs() < 1e-6 && (m.bbox_max.z - 32.0).abs() < 1e-6, "{:?} {:?}", m.bbox_min, m.bbox_max);
    assert!((m.centroid.x - 20.0).abs() < 1e-6 && (m.centroid.y - 20.0).abs() < 1e-6, "{:?}", m.centroid);
    // the gap follows a parameter-style edit, and a conflicting constraint is reported
    let mut kind = doc.feature(con).unwrap().kind.clone();
    if let FeatureKind::Constrain { constraints, .. } = &mut kind {
        constraints[0].value = "0".into();
    }
    h.apply(&mut doc, &Command::EditFeature { id: con, kind: kind.clone() }).unwrap();
    let s = eng.recompute(&doc);
    assert!((solid(&s, BodyId(pin, 0)).bbox_min.z - 10.0).abs() < 1e-6);
    if let FeatureKind::Constrain { constraints, .. } = &mut kind {
        constraints.push(AsmConstraint { kind: AsmKind::Flush, a: GeoRef::Face(face(pin, format!("{pin}:bottom"))), b: GeoRef::Face(face(plate, format!("{plate}:+z"))), value: String::new() });
    }
    h.apply(&mut doc, &Command::EditFeature { id: con, kind }).unwrap();
    let s = eng.recompute(&doc);
    assert!(s.status[&con].errors.iter().any(|e| e.contains("cannot all hold")), "{:?}", s.status[&con]);
}

/// A linear pattern that runs two ways makes rows of copies.
#[test]
fn patterns_run_two_ways() {
    let (mut doc, mut h) = (Document::new("rows"), History::new());
    h.apply(&mut doc, &Command::SetParam { name: "rows".into(), expr: "3".into(), comment: String::new(), }).unwrap();
    let plate = BodyId(add(&mut doc, &mut h, bx("100", "100", "10", ["0", "0", "0"])), 0);
    let cut = add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "5".into(), y: "5".into(), z: "4".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["5".into(), "5".into(), "6".into()], op: BodyOp::Cut, targets: vec![plate] });
    let rows = |axis, skip: &[u32]| FeatureKind::FeaturePattern { also: vec![],
        feature: cut,
        body: plate,
        kind: PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "4".into(), spacing: "20".into(), second: Some(PatternRows { axis: AxisRef::Origin(axis), count: "rows".into(), spacing: "30".into(), spread: Default::default() }), spread: Default::default() },
        skip: skip.to_vec(),
        faces: None,
    };
    let p = add(&mut doc, &mut h, rows(OriginAxis::Y, &[]));
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!((volume(&s, plate) - (100000.0 - 12.0 * 100.0)).abs() < 1e-6);
    let at = &s.status[&p].copies;
    assert_eq!(at.len(), 11);
    // copy 7 is the third of the second row
    assert!(at[5].distance(glam::DVec3::new(47.5, 37.5, 8.0)) < 1e-3, "{}", at[5]);
    // without it, worked out by hand about the plate's middle
    h.apply(&mut doc, &Command::EditFeature { id: p, kind: rows(OriginAxis::Y, &[7]) }).unwrap();
    let m = solid(&e.recompute(&doc), plate);
    let (sx, sy) = (3.0 * (7.5 + 27.5 + 47.5 + 67.5) - 47.5, 4.0 * (7.5 + 37.5 + 67.5) - 37.5);
    assert!((m.volume - 98900.0).abs() < 1e-6);
    assert!((m.centroid.x - (5e6 - 100.0 * sx) / 98900.0).abs() < 1e-9 && (m.centroid.y - (5e6 - 100.0 * sy) / 98900.0).abs() < 1e-9, "{}", m.centroid);
    h.apply(&mut doc, &Command::EditFeature { id: p, kind: rows(OriginAxis::X, &[]) }).unwrap();
    assert!(e.recompute(&doc).status[&p].errors[0].contains("same line"));
}

/// Runs can go to both sides of the original, and be given by their whole length.
#[test]
fn patterns_run_to_both_sides_and_over_a_length() {
    let (mut doc, mut h) = (Document::new("spread"), History::new());
    let cube = add(&mut doc, &mut h, bx("2", "2", "2", ["9", "-1", "0"]));
    let mut e = engine();
    let mut at = |kind: PatternKind| -> Vec<[f64; 3]> {
        let (mut d, mut h) = (doc.clone(), History::new());
        let p = add(&mut d, &mut h, FeatureKind::Pattern { bodies: vec![BodyId(cube, 0)], kind, join: false, skip: vec![] });
        let back: Document = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);
        let s = e.recompute(&d);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let mut v: Vec<[f64; 3]> = s.bodies.iter().filter(|b| b.id.0 == p).map(|b| { let m = solid(&s, b.id); ((m.bbox_min + m.bbox_max) / 2.0).to_array() }).collect();
        v.iter_mut().flatten().for_each(|x| *x = (*x * 1e6).round() / 1e6 + 0.0);
        v
    };
    let line = |count: &str, spacing: &str, both, whole, second| PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: count.into(), spacing: spacing.into(), second, spread: Spread { both, whole } };
    let xs = |v: Vec<[f64; 3]>| v.iter().map(|c| c[0]).collect::<Vec<_>>();
    assert_eq!(xs(at(line("5", "10", true, false, None))), [20.0, 0.0, 30.0, -10.0]);
    // an even count has its odd one ahead
    assert_eq!(xs(at(line("4", "10", true, false, None))), [20.0, 0.0, 30.0]);
    assert_eq!(xs(at(line("5", "40", false, true, None))), [20.0, 30.0, 40.0, 50.0]);
    assert_eq!(xs(at(line("3", "40", true, true, None))), [30.0, -10.0]);
    assert!(at(line("1", "40", true, true, None)).is_empty());
    let rows = PatternRows { axis: AxisRef::Origin(OriginAxis::Y), count: "3".into(), spacing: "12".into(), spread: Spread { both: true, whole: true } };
    assert_eq!(at(line("2", "10", false, false, Some(rows))), [[20.0, 0.0, 1.0], [10.0, 6.0, 1.0], [20.0, 6.0, 1.0], [10.0, -6.0, 1.0], [20.0, -6.0, 1.0]]);
    let turn = PatternKind::Circular { axis: AxisRef::Origin(OriginAxis::Z), count: "3".into(), angle: "180 deg".into(), both: true };
    assert_eq!(at(turn), [[0.0, 10.0, 1.0], [0.0, -10.0, 1.0]]);
}

/// Faces can be repeated without the feature that made them: a hole, a pocket and a boss.
#[test]
fn faces_are_patterned_and_mirrored() {
    let (mut doc, mut h) = (Document::new("faces"), History::new());
    let plate = BodyId(add(&mut doc, &mut h, bx("100", "40", "10", ["-50", "0", "0"])), 0);
    let prim = |kind, at: [&str; 3], op| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets: vec![plate] };
    let hole = add(&mut doc, &mut h, prim(PrimitiveKind::Cylinder { radius: "2".into(), height: "10".into() }, ["-40", "20", "0"], BodyOp::Cut));
    let pocket = add(&mut doc, &mut h, prim(PrimitiveKind::Box { x: "10".into(), y: "8".into(), z: "3".into() }, ["20", "5", "7"], BodyOp::Cut));
    let boss = add(&mut doc, &mut h, prim(PrimitiveKind::Box { x: "6".into(), y: "6".into(), z: "5".into() }, ["30", "30", "10"], BodyOp::Join));
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let v0 = 40000.0 - 40.0 * PI - 240.0 + 180.0;
    assert!((volume(&s, plate) - v0).abs() < 1e-6);
    let of = |f: FeatureId| -> Vec<FaceRef> { s.body(plate).unwrap().face_names.iter().filter(|n| n.starts_with(&format!("{f}:"))).map(|n| FaceRef { body: plate, name: n.clone(), hint: None }).collect() };
    let (hf, pf, bf) = (of(hole), of(pocket), of(boss));
    assert_eq!((hf.len(), pf.len(), bf.len()), (1, 5, 5));
    let lin = PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "4".into(), spacing: "12".into(), second: None, spread: Default::default() };
    let p = add(&mut doc, &mut h, FeatureKind::FeaturePattern { also: vec![], feature: FeatureId(0), body: plate, kind: lin, skip: vec![3], faces: Some(hf.clone()) });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!((volume(&s, plate) - (v0 - 80.0 * PI)).abs() < 1e-6, "{}", volume(&s, plate));
    assert_eq!(s.status[&p].copies.len(), 3);
    // the pocket and the boss together, across the middle: x moments cancel but for the holes
    let both: Vec<FaceRef> = pf.iter().chain(&bf).cloned().collect();
    let m = add(&mut doc, &mut h, FeatureKind::FeatureMirror { also: vec![], feature: FeatureId(0), body: plate, plane: PlaneRef::Origin(OriginPlane::YZ), faces: Some(both) });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let b = solid(&s, plate);
    let v = 40000.0 - 120.0 * PI - 480.0 + 360.0;
    assert!((b.volume - v).abs() < 1e-6, "{}", b.volume);
    // holes at -40, -28 and -4
    assert!((b.centroid.x - 40.0 * PI * 72.0 / v).abs() < 1e-9, "{}", b.centroid);
    // the hole grows and its copies with it
    h.apply(&mut doc, &Command::EditFeature { id: hole, kind: prim(PrimitiveKind::Cylinder { radius: "3".into(), height: "10".into() }, ["-40", "20", "0"], BodyOp::Cut) }).unwrap();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!((volume(&s, plate) - (40000.0 - 270.0 * PI - 120.0)).abs() < 1e-6);
    // none picked, only the top of the boss, or on another body
    let top = FaceRef { body: plate, name: format!("{boss}:+z"), hint: None };
    for (faces, want) in [(vec![], "no faces"), (vec![top], "pick every face"), (vec![FaceRef { body: BodyId(pocket, 0), ..hf[0].clone() }], "not all on one body")] {
        h.apply(&mut doc, &Command::EditFeature { id: m, kind: FeatureKind::FeatureMirror { also: vec![], feature: FeatureId(0), body: plate, plane: PlaneRef::Origin(OriginPlane::YZ), faces: Some(faces) } }).unwrap();
        assert!(e.recompute(&doc).status[&m].errors[0].contains(want), "{want}");
    }
}

/// Copies can be left out of a pattern; the others keep their places, ids and names.
#[test]
fn pattern_copies_can_be_left_out() {
    let (mut doc, mut h) = (Document::new("skip"), History::new());
    let plate = BodyId(add(&mut doc, &mut h, bx("100", "40", "10", ["0", "0", "0"])), 0);
    let peg = BodyId(add(&mut doc, &mut h, bx("4", "4", "4", ["0", "60", "0"])), 0);
    let cut = add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "10".into(), z: "4".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["5".into(), "5".into(), "6".into()], op: BodyOp::Cut, targets: vec![plate] });
    let lin = || PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "4".into(), spacing: "20".into(), second: None, spread: Default::default() };
    let bodies = |skip: &[u32], join| FeatureKind::Pattern { bodies: vec![peg, plate], kind: lin(), join, skip: skip.to_vec() };
    let cuts = |skip: &[u32]| FeatureKind::FeaturePattern { also: vec![], feature: cut, body: plate, kind: lin(), skip: skip.to_vec(), faces: None };
    let c = add(&mut doc, &mut h, cuts(&[3]));
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    // pockets at 5, 25 and 65: copy 3 (45) is left out
    let m = solid(&s, plate);
    assert!((m.volume - (40000.0 - 3.0 * 400.0)).abs() < 1e-6);
    let want = (40000.0 * 50.0 - 400.0 * (10.0 + 30.0 + 70.0)) / 38800.0;
    assert!((m.centroid.x - want).abs() < 1e-9, "{}", m.centroid.x);
    let at = &s.status[&c].copies;
    assert_eq!(at.len(), 3);
    for (i, p) in at.iter().enumerate() {
        assert!(p.distance(glam::DVec3::new(30.0 + 20.0 * i as f64, 10.0, 8.0)) < 1e-3, "{p}");
    }
    let p = add(&mut doc, &mut h, bodies(&[], false));
    let ids = |s: &engine::Scene| s.bodies.iter().map(|b| b.id).filter(|b| b.0 == p).map(|b| b.1).collect::<Vec<_>>();
    let all = e.recompute(&doc);
    assert_eq!(ids(&all), [0, 1, 2, 3, 4, 5]);
    // without copy 3, and a number past the end, which counts for nothing
    h.apply(&mut doc, &Command::EditFeature { id: p, kind: bodies(&[3, 9], false) }).unwrap();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0);
    assert_eq!(ids(&s), [0, 2, 3, 5]);
    for k in [0, 2, 3, 5] {
        let (a, b) = (solid(&all, BodyId(p, k)), solid(&s, BodyId(p, k)));
        assert!(a.centroid.distance(b.centroid) < 1e-12);
        assert_eq!(all.body(BodyId(p, k)).unwrap().face_names, s.body(BodyId(p, k)).unwrap().face_names);
    }
    // joined: the peg and two of its three copies in one body
    h.apply(&mut doc, &Command::EditFeature { id: p, kind: FeatureKind::Pattern { bodies: vec![peg], kind: lin(), join: true, skip: vec![2] } }).unwrap();
    let s = e.recompute(&doc);
    let m = solid(&s, peg);
    assert!((m.volume - 3.0 * 64.0).abs() < 1e-9);
    assert!((m.centroid.x - (2.0 + 42.0 + 62.0) / 3.0).abs() < 1e-9);
}

#[test]
fn feature_pattern_repeats_a_cut_and_a_boss() {
    let mut doc = Document::new("feature pattern");
    let mut h = History::new();
    let plate = add(&mut doc, &mut h, bx("100", "40", "10", ["0", "0", "0"]));
    let body = BodyId(plate, 0);
    let with = |k: FeatureKind, op: BodyOp| match k {
        FeatureKind::Primitive { kind, plane, origin, .. } => FeatureKind::Primitive { kind, plane, origin, op, targets: vec![body] },
        _ => unreachable!(),
    };
    // a 10 × 10 × 4 pocket at x 5..15, then a 6 × 6 × 5 boss at x 5..11 on the far side
    let pocket = add(&mut doc, &mut h, with(bx("10", "10", "4", ["5", "5", "6"]), BodyOp::Cut));
    let boss = add(&mut doc, &mut h, with(bx("6", "6", "5", ["5", "28", "10"]), BodyOp::Join));
    let lin = |count: &str, spacing: &str| PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: count.into(), spacing: spacing.into(), second: None, spread: Default::default() };
    let pp = add(&mut doc, &mut h, FeatureKind::FeaturePattern { also: vec![], feature: pocket, body, kind: lin("4", "20 mm"), skip: vec![], faces: None });
    let bp = add(&mut doc, &mut h, FeatureKind::FeaturePattern { also: vec![], feature: boss, body, kind: lin("3", "30"), skip: vec![], faces: None });
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    // 40000 − 4 pockets of 400 + 3 bosses of 180
    let v = volume(&s, body);
    assert!((v - (40000.0 - 1600.0 + 540.0)).abs() < 1e-6, "{v}");
    let m = solid(&s, body);
    assert!((m.bbox_max.z - 15.0).abs() < 1e-3, "{}", m.bbox_max.z);
    // the plate grows: the pattern follows the edit (count is an expression)
    let mut h2 = History::new();
    let Some(f) = doc.feature(pp).cloned() else { panic!() };
    let FeatureKind::FeaturePattern { feature, body: b, .. } = f.kind else { panic!() };
    h2.apply(&mut doc, &Command::EditFeature { id: pp, kind: FeatureKind::FeaturePattern { also: vec![], feature, body: b, kind: lin("2", "20"), skip: vec![], faces: None } }).unwrap();
    let s = e.recompute(&doc);
    assert!((volume(&s, body) - (40000.0 - 800.0 + 540.0)).abs() < 1e-6);
    // a pattern of a later feature, or one that changed nothing, is an error
    let bad = add(&mut doc, &mut h2, FeatureKind::FeaturePattern { also: vec![], feature: bp, body, kind: lin("2", "20"), skip: vec![], faces: None });
    let s = e.recompute(&doc);
    assert!(s.status[&bad].errors.is_empty(), "patterning a pattern works: {:?}", s.status[&bad]);
    let other = add(&mut doc, &mut h2, bx("5", "5", "5", ["200", "0", "0"]));
    let none = add(&mut doc, &mut h2, FeatureKind::FeaturePattern { also: vec![], feature: other, body, kind: lin("2", "20"), skip: vec![], faces: None });
    let s = e.recompute(&doc);
    assert!(!s.status[&none].errors.is_empty());
}

#[test]
fn feature_mirror_copies_a_pocket_across_a_plane() {
    let mut doc = Document::new("feature mirror");
    let mut h = History::new();
    // a plate centred on x = 0; a 10 × 8 × 3 pocket at x 20..30
    let plate = add(&mut doc, &mut h, bx("100", "40", "10", ["-50", "0", "0"]));
    let body = BodyId(plate, 0);
    let pocket = add(
        &mut doc,
        &mut h,
        FeatureKind::Primitive {
            kind: PrimitiveKind::Box { x: "10".into(), y: "8".into(), z: "3".into() },
            plane: PlaneRef::Origin(OriginPlane::XY),
            origin: ["20", "5", "7"].map(String::from),
            op: BodyOp::Cut,
            targets: vec![body],
        },
    );
    add(&mut doc, &mut h, FeatureKind::FeatureMirror { also: vec![], feature: pocket, body, plane: PlaneRef::Origin(OriginPlane::YZ), faces: None });
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let m = solid(&s, body);
    assert!((m.volume - (40000.0 - 2.0 * 240.0)).abs() < 1e-6, "{}", m.volume);
    // symmetric again: the centroid is back on x = 0
    assert!(m.centroid.x.abs() < 1e-9, "{}", m.centroid);
}

#[test]
fn surface_loft_ruled_and_sweep() {
    let mut doc = Document::new("loft sweep");
    let mut h = History::new();
    let up = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "10".into() });
    // ruled loft between a radius-5 circle at z 0 and a radius-10 circle at z 10: a frustum's side
    let mut c1 = Sketch2d::default();
    c1.add_circle([0.0, 0.0], 5.0);
    let mut c2 = Sketch2d::default();
    c2.add_circle([0.0, 0.0], 10.0);
    let s1 = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), c1);
    let s2 = sketch_on(&mut doc, &mut h, PlaneRef::Construction(up), c2);
    let frustum = add(&mut doc, &mut h, FeatureKind::SurfaceLoft { sections: vec![(s1, vec![]), (s2, vec![])], ruled: true, closed: false, rails: vec![] });
    // ruled between two parallel 10 mm lines, 5 apart sideways and 10 up: a flat strip
    let mut l1 = Sketch2d::default();
    l1.add_line_xy([50.0, 0.0], [60.0, 0.0]);
    let mut l2 = Sketch2d::default();
    l2.add_line_xy([50.0, 5.0], [60.0, 5.0]);
    let sl1 = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), l1);
    let sl2 = sketch_on(&mut doc, &mut h, PlaneRef::Construction(up), l2);
    let strip = add(&mut doc, &mut h, FeatureKind::SurfaceLoft { sections: vec![(sl1, vec![]), (sl2, vec![])], ruled: true, closed: false, rails: vec![] });
    // a 10 mm line along Y swept along a quarter arc of radius 20 in the XZ plane
    let mut prof = Sketch2d::default();
    prof.add_line_xy([0.0, -5.0], [0.0, 5.0]);
    let sp = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), prof);
    let mut path = Sketch2d::default();
    path.add_arc([20.0, 0.0], 20.0, PI / 2.0, PI);
    let spath = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XZ), path);
    let swept = add(&mut doc, &mut h, FeatureKind::SurfaceSweep { sketch: sp, curves: vec![], path_sketch: spath, path_curves: vec![] });
    // smooth loft through three equal circles at z 0, 10, 20 (off to the side): a cylinder
    let up2 = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "20".into() });
    let ring = |doc: &mut Document, h: &mut History, plane: PlaneRef| {
        let mut c = Sketch2d::default();
        c.add_circle([-50.0, 0.0], 5.0);
        sketch_on(doc, h, plane, c)
    };
    let r0 = ring(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY));
    let r1 = ring(&mut doc, &mut h, PlaneRef::Construction(up));
    let r2 = ring(&mut doc, &mut h, PlaneRef::Construction(up2));
    let tube = add(&mut doc, &mut h, FeatureKind::SurfaceLoft { sections: vec![(r0, vec![]), (r1, vec![]), (r2, vec![])], ruled: false, closed: false, rails: vec![] });
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let side = PI * 15.0 * (25.0f64 + 100.0).sqrt();
    assert!((sheet_area(&s, BodyId(frustum, 0)) - side).abs() < 1e-4, "{} vs {side}", sheet_area(&s, BodyId(frustum, 0)));
    assert!((sheet_area(&s, BodyId(strip, 0)) - 10.0 * 125.0f64.sqrt()).abs() < 1e-6, "{}", sheet_area(&s, BodyId(strip, 0)));
    assert!((sheet_area(&s, BodyId(swept, 0)) - 10.0 * 10.0 * PI).abs() < 1e-3, "{}", sheet_area(&s, BodyId(swept, 0)));
    assert!((sheet_area(&s, BodyId(tube, 0)) - 2.0 * PI * 5.0 * 20.0).abs() < 1e-3, "{}", sheet_area(&s, BodyId(tube, 0)));
    for b in [frustum, strip, swept, tube] {
        let body = s.body(BodyId(b, 0)).unwrap();
        assert!(matches!(body.kind, SceneBodyKind::Sheet { .. }));
        assert!(body.problems.is_empty(), "{b}: {:?}", body.problems);
        assert!(body.face_names.iter().all(|n| n.starts_with(&format!("{b}:s"))), "{:?}", body.face_names);
    }
}

#[test]
fn configurations_switch_parameters_and_suppression() {
    let mut doc = Document::new("configs");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "side".into(), expr: "10 mm".into(), comment: "cube side".into() }).unwrap();
    let cube = add(&mut doc, &mut h, bx("side", "side", "side", ["0", "0", "0"]));
    let hole = add(
        &mut doc,
        &mut h,
        FeatureKind::Primitive {
            kind: PrimitiveKind::Cylinder { radius: "2".into(), height: "100".into() },
            plane: PlaneRef::Origin(OriginPlane::XY),
            origin: ["side/2".into(), "side/2".into(), "-10".into()],
            op: BodyOp::Cut,
            targets: vec![BodyId(cube, 0)],
        },
    );
    h.apply(&mut doc, &Command::CaptureConfiguration { name: "small".into() }).unwrap();
    h.apply(&mut doc, &Command::SetParam { name: "side".into(), expr: "20 mm".into(), comment: "cube side".into() }).unwrap();
    h.apply(&mut doc, &Command::SuppressFeature { id: hole, suppressed: true }).unwrap();
    h.apply(&mut doc, &Command::CaptureConfiguration { name: "large solid".into() }).unwrap();
    assert_eq!(doc.configurations.len(), 2);
    let mut e = engine();
    let body = BodyId(cube, 0);
    assert!((volume(&e.recompute(&doc), body) - 8000.0).abs() < 1e-6);
    h.apply(&mut doc, &Command::ApplyConfiguration { name: "small".into() }).unwrap();
    assert_eq!(doc.active_configuration.as_deref(), Some("small"));
    let v = volume(&e.recompute(&doc), body);
    assert!((v - (1000.0 - PI * 4.0 * 10.0)).abs() < 1e-6, "{v}");
    // the parameter keeps its comment
    assert_eq!(doc.params.get("side").unwrap().comment, "cube side");
    h.apply(&mut doc, &Command::ApplyConfiguration { name: "large solid".into() }).unwrap();
    assert!((volume(&e.recompute(&doc), body) - 8000.0).abs() < 1e-6);
    // one undo takes back the whole switch
    h.undo(&mut doc);
    assert_eq!(doc.active_configuration.as_deref(), Some("small"));
    assert!(!doc.feature(hole).unwrap().suppressed);
    // unknown names and parameters are refused
    assert!(h.apply(&mut doc, &Command::ApplyConfiguration { name: "nope".into() }).is_err());
    let bad = Configuration { name: "x".into(), params: vec![("nope".into(), "1".into())], suppressed: vec![], styles: None, joints: vec![] };
    assert!(h.apply(&mut doc, &Command::SetConfigurations { configurations: vec![bad] }).is_err());
    let dup = doc.configurations[0].clone();
    assert!(h.apply(&mut doc, &Command::SetConfigurations { configurations: vec![dup.clone(), dup] }).is_err());
    // they round-trip through JSON
    let j = serde_json::to_string(&doc).unwrap();
    let back: Document = serde_json::from_str(&j).unwrap();
    assert_eq!(back.configurations, doc.configurations);
}

/// Thin walls along outlines, round holes, along arcs and along open lines.
#[test]
fn thin_extrude_makes_walls_of_the_right_size() {
    let build = |s: Sketch2d| {
        let (mut doc, mut h) = (Document::new("walls"), History::new());
        h.apply(&mut doc, &Command::SetParam { name: "t".into(), expr: "2 mm".into(), comment: String::new() }).unwrap();
        let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), s);
        let ex = FeatureKind::Extrude {
            sketch: sk,
            profiles: vec![],
            extent: Extent::Distance("10".into()),
            op: BodyOp::NewBody,
            targets: vec![],
            taper: String::new(),
            faces: vec![],
            wall: Some(Wall { thickness: "t".into(), side: WallSide::Inside }),
        };
        let ex = add(&mut doc, &mut h, ex);
        (doc, h, ex)
    };
    let mut e = engine();
    let mut run = |doc: &Document, ex: FeatureId| -> Result<f64, String> {
        let s = e.recompute(doc);
        if s.errors() > 0 {
            return Err(format!("{:?}", s.status));
        }
        let b = s.body(BodyId(ex, 0)).unwrap();
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        Ok(solid(&s, b.id).volume)
    };
    let with = |doc: &Document, ex: FeatureId, t: &str, at: WallSide, lean: &str| {
        let mut d = doc.clone();
        let f = d.features.iter_mut().find(|f| f.id == ex).unwrap();
        let FeatureKind::Extrude { wall, taper, .. } = &mut f.kind else { panic!() };
        *wall = Some(Wall { thickness: t.into(), side: at });
        *taper = lean.into();
        d
    };
    use WallSide::{Centre, Inside, Outside};
    let near = |v: Result<f64, String>, want: f64| {
        let v = v.unwrap();
        assert!((v - want).abs() < 1e-6, "{v} is not {want}");
    };
    let chain = |pts: &[[f64; 2]]| {
        let mut s = Sketch2d::default();
        let ids: Vec<u32> = pts.iter().map(|p| s.add_point(p[0], p[1])).collect();
        ids.windows(2).for_each(|w| {
            s.add_line(w[0], w[1]);
        });
        s
    };

    // a 40 square with a 10 hole: one wall along the outline and one round the hole
    let mut s = Sketch2d::default();
    s.add_rectangle([0.0, 0.0], [40.0, 40.0]);
    s.add_circle([20.0, 20.0], 5.0);
    let (doc, mut h, ex) = build(s);
    near(run(&doc, ex), 10.0 * (1600.0 - 36.0 * 36.0 + PI * (49.0 - 25.0)));
    near(run(&with(&doc, ex, "t", Outside, ""), ex), 10.0 * (44.0 * 44.0 - 1600.0 + PI * (25.0 - 9.0)));
    near(run(&with(&doc, ex, "t", Centre, ""), ex), 10.0 * (42.0 * 42.0 - 38.0 * 38.0 + PI * (36.0 - 16.0)));
    for (t, at, why) in [("20", Inside, "vanish"), ("5", Outside, "vanish"), ("0", Inside, "positive"), ("-1", Inside, "positive")] {
        let r = run(&with(&doc, ex, t, at, ""), ex);
        assert!(r.as_ref().is_err_and(|m| m.contains(why)), "{t} {at:?}: {r:?}");
    }
    // a fillet on an outer corner stays on it when the wall changes side and thickness
    let edge = {
        let s = engine().recompute(&doc);
        let b = s.body(BodyId(ex, 0)).unwrap();
        let i = b.mesh.edges.iter().position(|(_, p)| p.iter().all(|q| q[0].abs() < 1e-6 && q[1].abs() < 1e-6)).unwrap();
        EdgeRef { body: b.id, name: b.edge_names[i].clone(), hint: None }
    };
    let mut round = doc.clone();
    add(&mut round, &mut h, FeatureKind::Fillet { edges: vec![edge], radius: "1".into(), radius_end: String::new(), how: Default::default() });
    let off = (1.0 - PI / 4.0) * 10.0;
    near(run(&round, ex), 10.0 * (1600.0 - 36.0 * 36.0 + PI * 24.0) - off);
    near(run(&with(&round, ex, "3", Centre, ""), ex), 10.0 * (43.0 * 43.0 - 37.0 * 37.0 + PI * (6.5 * 6.5 - 3.5 * 3.5)) - off);
    // the thickness follows its parameter through a rename
    let mut named = doc.clone();
    h.apply(&mut named, &Command::RenameParam { from: "t".into(), to: "skin".into() }).unwrap();
    h.apply(&mut named, &Command::SetParam { name: "skin".into(), expr: "1 mm".into(), comment: String::new() }).unwrap();
    near(run(&named, ex), 10.0 * (1600.0 - 38.0 * 38.0 + PI * (36.0 - 25.0)));
    let back: Document = serde_json::from_str(&serde_json::to_string(&named).unwrap()).unwrap();
    assert_eq!(back, named);

    // leaning sides: both faces of the wall lean into it
    let mut s = Sketch2d::default();
    s.add_rectangle([0.0, 0.0], [40.0, 40.0]);
    let (doc, _, ex) = build(s);
    let k = 20.0 * 5f64.to_radians().tan();
    let cone = |a: f64, b: f64| 10.0 / 3.0 * (a * a + b * b + a * b);
    near(run(&with(&doc, ex, "4", Inside, "5 deg"), ex), cone(40.0, 40.0 - k) - cone(32.0, 32.0 + k));
    let r = run(&with(&doc, ex, "4", Inside, "30 deg"), ex);
    assert!(r.as_ref().is_err_and(|m| m.contains("run into each other")), "the sides meet below the top: {r:?}");
    // as they do in a plain profile with a hole
    let mut ring = Sketch2d::default();
    ring.add_rectangle([0.0, 0.0], [40.0, 40.0]);
    ring.add_rectangle([4.0, 4.0], [36.0, 36.0]);
    let (mut plain, _, at) = build(ring);
    for (lean, fits) in [("5 deg", true), ("30 deg", false)] {
        let f = plain.features.iter_mut().find(|f| f.id == at).unwrap();
        let FeatureKind::Extrude { wall, taper, .. } = &mut f.kind else { panic!() };
        (*wall, *taper) = (None, lean.into());
        assert_eq!(run(&plain, at).is_ok(), fits, "{lean}");
    }

    // arcs: a half disc, whose corners the wall meets on an arc and a line
    let mut s = Sketch2d::default();
    let arc = s.add_arc([0.0, 0.0], 10.0, 0.0, PI);
    let (a, b) = s.curve(arc).unwrap().geom.ends().unwrap();
    s.add_line(b, a);
    let (doc, _, ex) = build(s);
    let cut = 64.0 * 0.25f64.acos() - 2.0 * 60f64.sqrt();
    near(run(&doc, ex), 10.0 * (50.0 * PI - cut));

    // an open L: the sharp corner belongs to the outside
    let (doc, _, ex) = build(chain(&[[0.0, 0.0], [30.0, 0.0], [30.0, 20.0]]));
    near(run(&doc, ex), 960.0);
    near(run(&with(&doc, ex, "t", Outside, ""), ex), 1040.0);
    near(run(&with(&doc, ex, "t", Centre, ""), ex), 1000.0);
    // a U 6 wide, whose legs a 6 wall would just touch
    let (doc, _, ex) = build(chain(&[[0.0, 0.0], [0.0, 20.0], [6.0, 20.0], [6.0, 0.0]]));
    near(run(&with(&doc, ex, "5", Centre, ""), ex), 2300.0);
    for t in ["6", "7"] {
        let r = run(&with(&doc, ex, t, Centre, ""), ex);
        assert!(r.as_ref().is_err_and(|m| m.contains("too thick")), "{t}: {r:?}");
    }
    // legs that lie over each other with their ends and their shoulders level
    let (doc, _, ex) = build(chain(&[[0.0, 0.0], [0.0, 20.0], [-20.0, 20.0], [-20.0, -20.0], [26.0, -20.0], [26.0, 20.0], [6.0, 20.0], [6.0, 0.0]]));
    near(run(&with(&doc, ex, "4", Centre, ""), ex), 40.0 * (20.0 + 20.0 + 40.0 + 46.0 + 40.0 + 20.0 + 20.0));
    let r = run(&with(&doc, ex, "8", Centre, ""), ex);
    assert!(r.as_ref().is_err_and(|m| m.contains("too thick")), "{r:?}");
    // two lines that cross make one body
    let mut s = chain(&[[-10.0, 0.0], [10.0, 0.0]]);
    let (p, q) = (s.add_point(0.0, -10.0), s.add_point(0.0, 10.0));
    s.add_line(p, q);
    let (doc, _, ex) = build(s);
    near(run(&with(&doc, ex, "t", Centre, ""), ex), 760.0);

    // on a face of a body, up to another face
    let (mut doc, mut h) = (Document::new("face"), History::new());
    let base = add(&mut doc, &mut h, bx("40", "40", "5", ["0", "0", "0"]));
    let lid = add(&mut doc, &mut h, bx("40", "40", "5", ["0", "0", "25"]));
    let face = |b: FeatureId, n: &str| FaceRef { body: BodyId(b, 0), name: format!("{b}:{n}"), hint: None };
    let kind = FeatureKind::Extrude {
        sketch: FeatureId(0),
        profiles: vec![],
        extent: Extent::ToFace { face: face(lid, "-z"), reverse: false },
        op: BodyOp::Join,
        targets: vec![BodyId(base, 0)],
        taper: String::new(),
        faces: vec![face(base, "+z")],
        wall: Some(Wall { thickness: "2".into(), side: Inside }),
    };
    add(&mut doc, &mut h, kind);
    near(run(&doc, base), 8000.0 + 304.0 * 20.0);
}

/// A configuration brings back materials and appearances, and that there were none.
#[test]
fn configurations_keep_materials_and_appearances() {
    let (mut doc, mut h) = (Document::new("styles"), History::new());
    let a = BodyId(add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"])), 0);
    let mut go = |d: &mut Document, c: Command| h.apply(d, &c).map(|_| ());
    let cap = |n: &str| Command::CaptureConfiguration { name: n.into() };
    let to = |n: &str| Command::ApplyConfiguration { name: n.into() };
    let mat = |b, m: &str| Command::SetBodyMaterial { body: b, material: m.into() };
    go(&mut doc, cap("plain")).unwrap();
    let plain = doc.clone();
    let gold = look::by_name("Gold").unwrap();
    go(&mut doc, mat(a, "Steel")).unwrap();
    go(&mut doc, Command::SetBodyLook { body: a, look: Some(gold.clone()) }).unwrap();
    go(&mut doc, cap("gold")).unwrap();
    go(&mut doc, Command::SetBodyTexture { body: a, texture: "Wood".into() }).unwrap();
    go(&mut doc, mat(a, "Brass")).unwrap();
    go(&mut doc, to("gold")).unwrap();
    assert_eq!((doc.body_materials[&a].as_str(), doc.body_appearance[&a], doc.body_finishes[&a], doc.body_textures[&a].as_str()), ("Steel", gold.rgb, gold.surface, "None"));
    // a body made since keeps its own when the first goes back to nothing
    let FeatureKind::Primitive { .. } = doc.features[0].kind else { panic!() };
    let late = doc.features[0].kind.clone();
    go(&mut doc, Command::AddFeature { name: None, kind: late, index: None }).unwrap();
    let b = BodyId(doc.features[1].id, 0);
    go(&mut doc, mat(b, "Brass")).unwrap();
    go(&mut doc, to("plain")).unwrap();
    assert!(doc.body_appearance.is_empty() && doc.body_finishes.is_empty() && doc.body_textures.is_empty());
    assert_eq!(doc.body_materials, std::collections::BTreeMap::from([(b, "Brass".to_string())]));
    // those saved before this leave everything alone
    let mut j = serde_json::to_value(&plain).unwrap();
    j["configurations"][0].as_object_mut().unwrap().remove("styles").unwrap();
    let mut old: Document = serde_json::from_value(j).unwrap();
    go(&mut old, mat(a, "Steel")).unwrap();
    go(&mut old, to("plain")).unwrap();
    assert_eq!(old.body_materials[&a], "Steel");
    // and one written by hand is checked
    let mut c = doc.configurations.clone();
    c[1].styles.as_mut().unwrap()[0].material = Some("Cheese".into());
    assert!(go(&mut doc, Command::SetConfigurations { configurations: c }).unwrap_err().to_string().contains("Cheese"));
}

#[test]
fn bend_a_flat_sheet_and_unfold_it_back() {
    // a 40 × 60 × 2 plate; bend 90° up along y = 30 with r = 3, k = 0.5
    let (t, r) = (2.0, 3.0);
    let mut doc = Document::new("bend");
    let mut h = History::new();
    let plate = add(&mut doc, &mut h, bx("40", "60", "2", ["0", "0", "0"]));
    let mut s = Sketch2d::default();
    let (ln, _, _) = s.add_line_xy([0.0, 30.0], [40.0, 30.0]);
    let sk = add(&mut doc, &mut h, FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] });
    let bend = |angle: &str, k: &str| FeatureKind::Bend { face: FaceRef { body: BodyId(plate, 0), name: format!("{plate}:+z"), hint: None }, sketch: sk, line: ln, angle: angle.into(), bend_radius: "3".into(), k_factor: k.into(), flip: false };
    let fb = add(&mut doc, &mut h, bend("90 deg", "0.5"));
    let mut eng = engine();
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let m = solid(&sc, BodyId(plate, 0));
    let ba = (r + 0.5 * t) * std::f64::consts::FRAC_PI_2;
    // with the neutral layer at mid-thickness the volume is kept
    // (the kernel integrates the curved bend to about 1e-9 relative)
    assert!((m.volume - 40.0 * 60.0 * 2.0).abs() < 4800.0 * 1e-8, "{}", m.volume);
    // the flange stands at y 33..35, from the bend's top (z = 5) up the rest of its length
    let top = 2.0 + r + (30.0 - ba);
    assert!((m.bbox_max.y - 35.0).abs() < 1e-6 && (m.bbox_max.z - top).abs() < 1e-6 && m.bbox_min.y.abs() < 1e-6 && m.bbox_min.z.abs() < 1e-6, "{:?} {:?} want z {top}", m.bbox_min, m.bbox_max);
    // unfolding about the base's bottom face gives the plate back
    let b = sc.body(BodyId(plate, 0)).unwrap();
    let mut area = vec![(0.0f64, glam::DVec3::ZERO); b.face_names.len()];
    for (k, tri) in b.mesh.indices.chunks_exact(3).enumerate() {
        let p = |i: u32| glam::DVec3::from_array(b.mesh.positions[i as usize].map(|v| v as f64));
        let c = (p(tri[1]) - p(tri[0])).cross(p(tri[2]) - p(tri[0]));
        let f = b.mesh.tri_face[k] as usize;
        area[f].0 += c.length() / 2.0;
        area[f].1 += c;
    }
    let bottom = (0..area.len()).filter(|&f| area[f].1.normalize().z < -0.999).max_by(|a, b| area[*a].0.total_cmp(&area[*b].0)).unwrap();
    let fixed = b.face_names[bottom].clone();
    add(&mut doc, &mut h, FeatureKind::Unfold { face: FaceRef { body: BodyId(plate, 0), name: fixed, hint: None }, k_factor: "0.5".into() });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let m = solid(&sc, BodyId(plate, 0));
    assert!((m.volume - 4800.0).abs() < 4800.0 * 1e-8, "{}", m.volume);
    let e = m.bbox_max - m.bbox_min;
    assert!((e.x - 40.0).abs() < 1e-6 && (e.y - 60.0).abs() < 1e-6 && (e.z - 2.0).abs() < 1e-6, "{e:?}");
    // a downward bend with k = 0.3 takes (r + 0.3 t)·θ and hangs below the plate
    let unfold = doc.features.last().unwrap().id;
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![unfold], cascade: false }).unwrap();
    h.apply(&mut doc, &Command::EditFeature { id: fb, kind: bend("-90 deg", "0.3") }).unwrap();
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let m = solid(&sc, BodyId(plate, 0));
    let ba = (r + 0.3 * t) * std::f64::consts::FRAC_PI_2;
    assert!((m.bbox_min.z - -(r + (30.0 - ba))).abs() < 1e-6 && (m.bbox_max.y - 35.0).abs() < 1e-6, "{:?}", m.bbox_min);
    // the flat side, a quarter of a ring, and what is left past it
    let want = 40.0 * (30.0 * t + std::f64::consts::FRAC_PI_4 * ((r + t) * (r + t) - r * r) + (30.0 - ba) * t);
    assert!((m.volume - want).abs() < want * 1e-8, "{} vs {want}", m.volume);
    // too short past the line, and a bend line off the sheet, are refused
    let mut long = bend("179 deg", "0.5");
    if let FeatureKind::Bend { bend_radius, .. } = &mut long {
        *bend_radius = "20".into();
    }
    h.apply(&mut doc, &Command::EditFeature { id: fb, kind: long }).unwrap();
    assert!(eng.recompute(&doc).errors() > 0);
}

/// A 20 mm cube at the origin cut by surfaces, a solid and faces of other bodies: each piece has
/// the volume worked out by hand, and a surface that stops short is refused.
#[test]
fn split_body_by_surfaces_solids_and_faces() {
    use construct_model::SplitTool;
    let cube = || {
        let (mut doc, mut h) = (Document::new("split"), History::new());
        let b = add(&mut doc, &mut h, bx("20", "20", "20", ["0", "0", "0"]));
        (doc, h, BodyId(b, 0))
    };
    let plane = PlaneRef::Origin(OriginPlane::XY);
    let wall = |doc: &mut Document, h: &mut History, pts: &[(f64, f64)]| {
        let mut s = Sketch2d::default();
        let ids: Vec<u32> = pts.iter().map(|p| s.add_point(p.0, p.1)).collect();
        for w in ids.windows(2) {
            s.add_line(w[0], w[1]);
        }
        let sk = sketch_on(doc, h, PlaneRef::Origin(OriginPlane::XY), s);
        add(doc, h, FeatureKind::SurfaceExtrude { sketch: sk, curves: vec![], distance: "60".into(), symmetric: true })
    };
    let split = |doc: &mut Document, h: &mut History, body, tool| BodyId(add(doc, h, FeatureKind::Split { body, plane: plane.clone(), tool: Some(tool) }), 0);
    let both = |sc: &construct_model::engine::Scene, a, b| {
        assert_eq!(sc.errors(), 0, "{:?}", sc.status);
        let mut v = [volume(sc, a), volume(sc, b)];
        v.sort_by(f64::total_cmp);
        v
    };
    // a bent wall of two flat faces: an L cut takes a 8 x 5 corner, 20 deep
    let (mut doc, mut h, body) = cube();
    let w = wall(&mut doc, &mut h, &[(-10.0, 5.0), (8.0, 5.0), (8.0, -10.0)]);
    let rest = split(&mut doc, &mut h, body, SplitTool::Body(BodyId(w, 0)));
    let sc = engine().recompute(&doc);
    let v = both(&sc, body, rest);
    assert!((v[0] - 800.0).abs() < 1e-6 && (v[1] - 7200.0).abs() < 1e-6, "{v:?}");
    assert!(sc.body(BodyId(w, 0)).is_some(), "the tool stays");

    // a wall ending inside the cube does not divide it, one beside it does not meet it
    for pts in [[(-10.0, 5.0), (12.0, 5.0)], [(-10.0, 25.0), (30.0, 25.0)]] {
        let (mut doc, mut h, body) = cube();
        let w = wall(&mut doc, &mut h, &pts);
        split(&mut doc, &mut h, body, SplitTool::Body(BodyId(w, 0)));
        let sc = engine().recompute(&doc);
        assert!(sc.errors() == 1 && format!("{:?}", sc.status).contains("does not cross the body, or stops inside it"), "{:?}", sc.status);
        assert!((volume(&sc, body) - 8000.0).abs() < 1e-9);
    }

    // a round pin: by the whole solid, and by its round face, which goes on past the pin's end
    for (tool, want) in [(None, 250.0 * PI), (Some(":side"), 500.0 * PI)] {
        let (mut doc, mut h, body) = cube();
        let pin = add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "10".into() }, plane: plane.clone(), origin: ["10".into(), "10".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] });
        let sc = engine().recompute(&doc);
        let pb = sc.body(BodyId(pin, 0)).unwrap();
        let tool = match tool {
            None => SplitTool::Body(BodyId(pin, 0)),
            Some(_) => {
                let round = (0..pb.face_names.len()).find(|&f| pb.mesh.tri_face.iter().zip(pb.mesh.indices.chunks_exact(3)).any(|(q, t)| *q as usize == f && { let z = |i: usize| pb.mesh.positions[t[i] as usize][2]; (z(0) - z(1)).abs().max((z(0) - z(2)).abs()) > 1.0 })).unwrap();
                SplitTool::Face(FaceRef { body: BodyId(pin, 0), name: pb.face_names[round].clone(), hint: None })
            }
        };
        let core = split(&mut doc, &mut h, body, tool);
        let sc = engine().recompute(&doc);
        let v = both(&sc, body, core);
        assert!((v[0] - want).abs() < 1e-6 && (v[0] + v[1] - 8000.0).abs() < 1e-6, "{v:?} {want}");
    }

    // an arc wall across the cube, and a flat face of another body, which counts as its plane
    let (mut doc, mut h, body) = cube();
    let mut s = Sketch2d::default();
    let a = 2.0f64.atan();
    s.add_arc([10.0, -30.0], 1125f64.sqrt(), a, PI - a);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), s);
    let w = add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: sk, curves: vec![], distance: "60".into(), symmetric: true });
    let low = split(&mut doc, &mut h, body, SplitTool::Body(BodyId(w, 0)));
    let sc = engine().recompute(&doc);
    let v = both(&sc, body, low);
    // under the circle of radius sqrt(15^2 + 30^2) about (10, -30), over y = 0, for x in 0..20
    let r2 = 1125.0f64;
    let under = 2.0 * 0.5 * (10.0 * (r2 - 100.0).sqrt() + r2 * (10.0 / r2.sqrt()).asin()) - 30.0 * 20.0;
    assert!((v[0] - 20.0 * under).abs() < 1e-6 && (v[0] + v[1] - 8000.0).abs() < 1e-6, "{v:?} {}", 20.0 * under);
    // arcs across the corner, through every quarter turn of their circle: 10 from it, 20 deep
    for (n, (cx, cy)) in [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)].into_iter().enumerate() {
        for lean in [0.0, 12.0] {
            let (mut doc, mut h, body) = cube();
            let mut s = Sketch2d::default();
            let mid = 45.0 + 90.0 * n as f64 + lean;
            s.add_arc([cx, cy], 10.0, (mid - 65.0f64).to_radians(), (mid + 65.0f64).to_radians());
            let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), s);
            let w = add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: sk, curves: vec![], distance: "60".into(), symmetric: true });
            let off = split(&mut doc, &mut h, body, SplitTool::Body(BodyId(w, 0)));
            let sc = engine().recompute(&doc);
            let v = both(&sc, body, off);
            assert!((v[0] - 500.0 * PI).abs() < 1e-6 && (v[0] + v[1] - 8000.0).abs() < 1e-6, "{n} {lean}: {v:?}");
        }
    }

    let (mut doc, mut h, body) = cube();
    let other = add(&mut doc, &mut h, bx("5", "5", "5", ["50", "50", "0"]));
    let low = split(&mut doc, &mut h, body, SplitTool::Face(FaceRef { body: BodyId(other, 0), name: format!("{other}:+z"), hint: None }));
    let v = both(&engine().recompute(&doc), body, low);
    assert!((v[0] - 2000.0).abs() < 1e-6 && (v[1] - 6000.0).abs() < 1e-6, "{v:?}");
}

/// The top of a 20 mm cube put on slanted, curved and flat surfaces above and below it.
#[test]
fn replace_face_puts_a_face_on_another_surface() {
    use construct_model::SplitTool;
    let start = || {
        let (mut doc, mut h) = (Document::new("replace"), History::new());
        let b = add(&mut doc, &mut h, bx("20", "20", "20", ["0", "0", "0"]));
        let top = FaceRef { body: BodyId(b, 0), name: format!("{b}:+z"), hint: None };
        (doc, h, BodyId(b, 0), top)
    };
    let sheet = |doc: &mut Document, h: &mut History, s: Sketch2d| {
        let sk = sketch_on(doc, h, PlaneRef::Origin(OriginPlane::XZ), s);
        SplitTool::Body(BodyId(add(doc, h, FeatureKind::SurfaceExtrude { sketch: sk, curves: vec![], distance: "60".into(), symmetric: true }), 0))
    };
    // a slope through the cube, then one clear above it: the mean height is its height at x = 10
    for (z0, z1, want) in [(10.0, 25.0, Some(17.5)), (30.0, 45.0, Some(37.5)), (-9.0, -5.0, None)] {
        let (mut doc, mut h, body, top) = start();
        let mut s = Sketch2d::default();
        let (a, b) = (s.add_point(-5.0, z0), s.add_point(25.0, z1));
        s.add_line(a, b);
        let with = sheet(&mut doc, &mut h, s);
        add(&mut doc, &mut h, FeatureKind::ReplaceFace { face: top, with, also: vec![] });
        let sc = engine().recompute(&doc);
        match want {
            Some(m) => {
                assert_eq!(sc.errors(), 0, "{:?}", sc.status);
                assert!((volume(&sc, body) - 400.0 * m).abs() < 1e-6, "{}", volume(&sc, body));
                assert_eq!(sc.body(body).unwrap().face_names.len(), 6);
            }
            // under the whole cube there is nothing to keep
            None => assert!(sc.errors() == 1 && (volume(&sc, body) - 8000.0).abs() < 1e-9),
        }
    }
    // an arch over it: the area under a circle of radius 40 about (10, -10), times the depth
    let (mut doc, mut h, body, top) = start();
    let mut s = Sketch2d::default();
    let a = (20.0f64 / 40.0).acos();
    s.add_arc([10.0, -10.0], 40.0, a, PI - a);
    let with = sheet(&mut doc, &mut h, s);
    add(&mut doc, &mut h, FeatureKind::ReplaceFace { face: top, with, also: vec![] });
    let sc = engine().recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let under = 10.0 * (1600.0f64 - 100.0).sqrt() + 1600.0 * (10.0f64 / 40.0).asin() - 200.0;
    assert!((volume(&sc, body) - 20.0 * under).abs() < 1e-6, "{} {}", volume(&sc, body), 20.0 * under);

    // on the level of another body's top, a leaning side goes on leaning up to it
    let (mut doc, mut h, body, top) = start();
    add(&mut doc, &mut h, FeatureKind::Draft { faces: vec![FaceRef { body, name: format!("{}:+x", body.0), hint: None }], plane: PlaneRef::Origin(OriginPlane::XY), angle: "10 deg".into(), flip: false });
    let other = add(&mut doc, &mut h, bx("5", "5", "30", ["50", "50", "0"]));
    let side = |n: &str| SplitTool::Face(FaceRef { body: BodyId(other, 0), name: format!("{other}:{n}"), hint: None });
    let r = add(&mut doc, &mut h, FeatureKind::ReplaceFace { face: top.clone(), with: side("+z"), also: vec![] });
    let mut e = engine();
    let sc = e.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let want = 20.0 * (20.0 * 30.0 - 450.0 * 10f64.to_radians().tan());
    assert!((volume(&sc, body) - want).abs() < 1e-6, "{} {want}", volume(&sc, body));
    // an upright face is no place for a level one
    h.apply(&mut doc, &Command::EditFeature { id: r, kind: FeatureKind::ReplaceFace { face: top, with: side("+x"), also: vec![] } }).unwrap();
    assert!(format!("{:?}", e.recompute(&doc).status).contains("square to each other"));
}

#[test]
fn blank_sheet_metal_fields_follow_the_rule() {
    use construct_model::sheetmetal::SheetRule;
    let mut doc = Document::new("rule");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "gauge".into(), expr: "2 mm".into(), comment: String::new() }).unwrap();
    let mut s = Sketch2d::default();
    let (a, b, c) = (s.add_point(0.0, 0.0), s.add_point(50.0, 0.0), s.add_point(50.0, 30.0));
    s.add_line(a, b);
    s.add_line(b, c);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), s);
    let flange = |t: &str, r: &str| FeatureKind::ContourFlange { sketch: sk, curves: vec![], thickness: t.into(), bend_radius: r.into(), width: "20".into(), flip: false, op: BodyOp::NewBody, targets: vec![] };
    let own = BodyId(add(&mut doc, &mut h, flange("2", "3")), 0);
    let ruled = BodyId(add(&mut doc, &mut h, flange("", " ")), 0);
    let mut e = engine();
    let sc = e.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    // both legs, and a quarter ring for the bend: the usual rule is 1.5 thick, 1.5 inside
    let fixed = volume(&sc, own);
    let usual = volume(&sc, ruled);
    let mut rule = |doc: &mut Document, t: &str, r: &str, k: &str| h.apply(doc, &Command::SetSheetRule { rule: Some(SheetRule { name: "Shop".into(), thickness: t.into(), bend_radius: r.into(), k_factor: k.into() }) });
    rule(&mut doc, "gauge", "3 mm", "0.5").unwrap();
    let sc = e.recompute(&doc);
    assert!((volume(&sc, ruled) - fixed).abs() < 1e-6 && (usual - fixed).abs() > 1.0 && volume(&sc, own) == fixed, "{} {fixed} {usual}", volume(&sc, ruled));
    // only what follows the rule is worked out again
    assert_eq!(sc.stats.computed, 1);
    assert!(rule(&mut doc, "2 +", "3", "0.5").is_err() && rule(&mut doc, "", "3", "0.5").is_err());
    // the rule's parameter: it drives the part, is renamed with it and cannot be taken away
    h.apply(&mut doc, &Command::RenameParam { from: "gauge".into(), to: "sheet".into() }).unwrap();
    assert_eq!(doc.sheet_rule.as_ref().unwrap().thickness, "sheet");
    assert!(h.apply(&mut doc, &Command::RemoveParam { name: "sheet".into() }).unwrap_err().to_string().contains("sheet metal rule"));
    h.apply(&mut doc, &Command::SetParam { name: "sheet".into(), expr: "1 mm".into(), comment: String::new() }).unwrap();
    let thin = volume(&e.recompute(&doc), ruled);
    assert!(thin < fixed * 0.55, "{thin} {fixed}");
    let back: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(back.sheet_rule, doc.sheet_rule);
    h.undo(&mut doc);
    h.undo(&mut doc);
    h.undo(&mut doc);
    assert!(doc.sheet_rule.is_none());
}

#[test]
fn edge_flange_on_a_plate_unfolds_to_the_full_length() {
    let (t, r, l) = (2.0, 2.0, 15.0);
    let mut doc = Document::new("edge flange");
    let mut h = History::new();
    let plate = add(&mut doc, &mut h, bx("40", "60", "2", ["0", "0", "0"]));
    let mut eng = engine();
    let sc = eng.recompute(&doc);
    // the top edge along y = 60
    let b = sc.body(BodyId(plate, 0)).unwrap();
    let on = |p: &[f32; 3], y: f32, z: f32| (p[1] - y).abs() < 1e-5 && (p[2] - z).abs() < 1e-5;
    let k = b.mesh.edges.iter().position(|(_, pts)| pts.iter().all(|p| on(p, 60.0, 2.0))).unwrap();
    let edge = EdgeRef { body: BodyId(plate, 0), name: b.edge_names[k].clone(), hint: None };
    add(&mut doc, &mut h, FeatureKind::EdgeFlange { edge, also: vec![], length: "15".into(), angle: "90 deg".into(), bend_radius: "2".into(), k_factor: "0.5".into(), insets: Default::default(), relief: Default::default() });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let m = solid(&sc, BodyId(plate, 0));
    let ba = (r + 0.5 * t) * std::f64::consts::FRAC_PI_2;
    let want = 40.0 * t * (60.0 + ba + l);
    assert!((m.volume - want).abs() < want * 1e-8, "{} vs {want}", m.volume);
    // the flange stands at y 62..64, its top 2 + r + L up
    assert!((m.bbox_max.y - (60.0 + r + t)).abs() < 1e-6 && (m.bbox_max.z - (t + r + l)).abs() < 1e-6, "{:?}", m.bbox_max);
    // unfolded about the plate's bottom, it is 60 + BA + L long
    let b = sc.body(BodyId(plate, 0)).unwrap();
    let mut area = vec![(0.0f64, glam::DVec3::ZERO); b.face_names.len()];
    for (q, tri) in b.mesh.indices.chunks_exact(3).enumerate() {
        let p = |i: u32| glam::DVec3::from_array(b.mesh.positions[i as usize].map(|v| v as f64));
        let c = (p(tri[1]) - p(tri[0])).cross(p(tri[2]) - p(tri[0]));
        let f = b.mesh.tri_face[q] as usize;
        area[f].0 += c.length() / 2.0;
        area[f].1 += c;
    }
    let bottom = (0..area.len()).filter(|&f| area[f].1.normalize().z < -0.999).max_by(|a, b| area[*a].0.total_cmp(&area[*b].0)).unwrap();
    add(&mut doc, &mut h, FeatureKind::Unfold { face: FaceRef { body: BodyId(plate, 0), name: b.face_names[bottom].clone(), hint: None }, k_factor: "0.5".into() });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let m = solid(&sc, BodyId(plate, 0));
    let e = m.bbox_max - m.bbox_min;
    assert!((e.y - (60.0 + ba + l)).abs() < 1e-6 && (e.z - t).abs() < 1e-6, "{e:?}");
}

#[test]
fn flanges_on_every_side_of_a_sheet() {
    let (t, r, k) = (2.0, 2.0, 0.5);
    let mut doc = Document::new("tray");
    let mut h = History::new();
    let plate = add(&mut doc, &mut h, bx("40", "60", "2", ["0", "0", "0"]));
    let body = BodyId(plate, 0);
    let mut eng = engine();
    let two = |a: &str, b: &str| [a.to_string(), b.to_string()];
    let flange = |side: &str, length: &str, angle: &str, insets: [String; 2], relief: [String; 2]| {
        let edge = EdgeRef { body, name: format!("{plate}:+z&{plate}:{side}"), hint: None };
        FeatureKind::EdgeFlange { edge, also: vec![], length: length.into(), angle: angle.into(), bend_radius: "2".into(), k_factor: "0.5".into(), insets, relief }
    };
    // the edge of either order of its two faces
    let put = |doc: &mut Document, h: &mut History, eng: &mut Engine, side: &str, length: &str, angle: &str, i: [String; 2], w: [String; 2]| {
        let names = eng.recompute(doc).body(body).unwrap().edge_names.clone();
        let mut kind = flange(side, length, angle, i, w);
        let FeatureKind::EdgeFlange { edge, .. } = &mut kind else { unreachable!() };
        let (a, b) = (format!("{plate}:+z"), format!("{plate}:{side}"));
        edge.name = names.iter().find(|n| **n == format!("{a}&{b}") || **n == format!("{b}&{a}")).unwrap_or_else(|| panic!("{side}: {names:?}")).clone();
        add(doc, h, kind)
    };
    let quarter = std::f64::consts::FRAC_PI_4 * ((r + t) * (r + t) - r * r);
    // all the way along one end, then both sides, held back from it, and the other end down
    put(&mut doc, &mut h, &mut eng, "+y", "15", "90 deg", two("", ""), two("", ""));
    let mut want = 40.0 * 60.0 * t + 40.0 * (quarter + 15.0 * t);
    let check = |doc: &Document, eng: &mut Engine, want: f64| {
        let sc = eng.recompute(doc);
        assert_eq!(sc.errors(), 0, "{:?}", sc.status);
        let m = solid(&sc, body);
        assert!((m.volume - want).abs() < want * 1e-8, "{} vs {want}", m.volume);
        let names = &sc.body(body).unwrap().face_names;
        assert_eq!(names.iter().collect::<std::collections::BTreeSet<_>>().len(), names.len(), "{names:?}");
        (m.bbox_min, m.bbox_max)
    };
    check(&doc, &mut eng, want);
    // +x: 5 from one end and 10 from the other, slots 3 wide and 4 deep beside it
    put(&mut doc, &mut h, &mut eng, "+x", "12", "90 deg", two("5", "10"), two("3", "4"));
    want += 45.0 * (quarter + 12.0 * t) - 2.0 * 3.0 * 4.0 * t;
    let (_, hi) = check(&doc, &mut eng, want);
    assert!((hi.x - (40.0 + r + t)).abs() < 1e-6, "{hi:?}");
    // -x: 1 from each end, the slot asked for is wider, so it takes the corner; as deep as the sheet is thick
    put(&mut doc, &mut h, &mut eng, "-x", "12", "90 deg", two("1", "1"), two("", ""));
    want += 58.0 * (quarter + 12.0 * t) - 2.0 * 1.0 * t * t;
    check(&doc, &mut eng, want);
    // -y: downward at 45 degrees, no slots
    put(&mut doc, &mut h, &mut eng, "-y", "10", "-45 deg", two("5", "5"), two("0", "0"));
    // (the corner slots of the side before took 2 off that edge)
    want += 28.0 * (quarter / 2.0 + 10.0 * t);
    let (lo, _) = check(&doc, &mut eng, want);
    let drop = (r + t) * (1.0 - 0.5f64.sqrt()) + 10.0 * 0.5f64.sqrt();
    assert!((lo.z + drop).abs() < 1e-6 + t, "{lo:?} {drop}");
    // laid flat again it is each side longer by its bend and flange
    let sc = eng.recompute(&doc);
    let bottom = sc.body(body).unwrap().face_names.iter().find(|n| **n == format!("{plate}:-z")).unwrap().clone();
    add(&mut doc, &mut h, FeatureKind::Unfold { face: FaceRef { body, name: bottom, hint: None }, k_factor: "0.5".into() });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let m = solid(&sc, body);
    let (e, ba) = (m.bbox_max - m.bbox_min, (r + k * t) * std::f64::consts::FRAC_PI_2);
    assert!((e - glam::DVec3::new(40.0 + 2.0 * (ba + 12.0), 60.0 + ba + 15.0 + ba / 2.0 + 10.0, t)).length() < 1e-6, "{e:?}");
    // what cannot be made is refused, and the sheet stays as it was
    for (i, w, why) in [(two("30", "30"), two("", ""), "nothing is left"), (two("-1", ""), two("", ""), "negative")] {
        let mut bad = Document::new("bad");
        let mut h = History::new();
        add(&mut bad, &mut h, bx("40", "60", "2", ["0", "0", "0"]));
        let id = put(&mut bad, &mut h, &mut eng, "+x", "12", "90 deg", i, w);
        let sc = eng.recompute(&bad);
        assert!(sc.status[&id].errors.iter().any(|e| e.contains(why)), "{why}: {:?}", sc.status[&id]);
    }
    // two whole ones meet at the corner of the sheet, and unfold; leaning in they collide
    for (angle, meets) in [("90 deg", true), ("135 deg", false)] {
        let mut doc = Document::new("corner");
        let mut h = History::new();
        add(&mut doc, &mut h, bx("40", "60", "2", ["0", "0", "0"]));
        put(&mut doc, &mut h, &mut eng, "+y", "15", angle, two("", ""), two("", ""));
        let id = put(&mut doc, &mut h, &mut eng, "+x", "12", angle, two("", ""), two("", ""));
        if !meets {
            let sc = eng.recompute(&doc);
            assert!(sc.status[&id].errors.iter().any(|e| e.contains("runs into")), "{:?}", sc.status[&id]);
            continue;
        }
        check(&doc, &mut eng, 4800.0 + 40.0 * (quarter + 30.0) + 60.0 * (quarter + 24.0));
        add(&mut doc, &mut h, FeatureKind::Unfold { face: FaceRef { body, name: format!("{plate}:-z"), hint: None }, k_factor: "0.5".into() });
        let sc = eng.recompute(&doc);
        assert_eq!(sc.errors(), 0, "{:?}", sc.status);
        let m = solid(&sc, body);
        let want = 4800.0 + 40.0 * t * (ba + 15.0) + 60.0 * t * (ba + 12.0);
        assert!((m.volume - want).abs() < want * 1e-8, "{} vs {want}", m.volume);
    }
}

#[test]
fn derive_brings_bodies_from_another_document() {
    // the source: a 20 × 20 × 10 block with a Ø6 hole, and a separate 10 mm cube
    let mut src = Document::new("source");
    let mut hs = History::new();
    hs.apply(&mut src, &Command::SetParam { name: "side".into(), expr: "20 mm".into(), comment: String::new() }).unwrap();
    let blk = add(&mut src, &mut hs, bx("side", "side", "10", ["0", "0", "0"]));
    add(
        &mut src,
        &mut hs,
        FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "3".into(), height: "30".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["10".into(), "10".into(), "-10".into()], op: BodyOp::Cut, targets: vec![BodyId(blk, 0)] },
    );
    add(&mut src, &mut hs, bx("10", "10", "10", ["50", "0", "0"]));
    let mut eng = engine();
    let ssc = eng.recompute(&src);
    assert_eq!(ssc.errors(), 0);
    let names: Vec<String> = ssc.bodies.iter().map(|b| b.name.clone()).collect();
    let embed = |doc: &mut Document, from: &Document, key: &str| {
        doc.attachments.insert(key.into(), serde_json::to_vec(&DerivedSource { document: from.clone(), attachments: from.attachments.clone() }).unwrap());
    };
    let mut host = Document::new("host");
    let mut hh = History::new();
    embed(&mut host, &src, "derive-source.json");
    let d = add(&mut host, &mut hh, FeatureKind::Derive { attachment: "derive-source.json".into(), bodies: vec![], source: "source.construct".into(), place: None, params: vec![], no_bodies: false });
    let sc = eng.recompute(&host);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let block = 4000.0 - PI * 9.0 * 10.0;
    let mut vols: Vec<f64> = sc.bodies.iter().map(|b| solid(&sc, b.id).volume).collect();
    vols.sort_by(f64::total_cmp);
    assert_eq!(vols.len(), 2);
    assert!((vols[0] - 1000.0).abs() < 1e-6 && (vols[1] - block).abs() < 1e-6, "{vols:?}");
    // the derived bodies are solids to model on: cut a corner off the block
    let blk_id = sc.bodies.iter().find(|b| (solid(&sc, b.id).volume - block).abs() < 1e-6).unwrap().id;
    add(&mut host, &mut hh, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "5".into(), y: "5".into(), z: "20".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["-1".into(), "-1".into(), "-5".into()], op: BodyOp::Cut, targets: vec![blk_id] });
    let sc = eng.recompute(&host);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, blk_id).volume - (block - 4.0 * 4.0 * 10.0)).abs() < 1e-6);
    // pick one body by name
    let only = names.iter().find(|n| **n != names[0]).unwrap().clone();
    hh.apply(&mut host, &Command::EditFeature { id: d, kind: FeatureKind::Derive { attachment: "derive-source.json".into(), bodies: vec![only.clone()], source: String::new(), place: None, params: vec![], no_bodies: false } }).unwrap();
    let sc = eng.recompute(&host);
    assert_eq!(sc.bodies.len(), 1, "{:?}", sc.status);
    hh.apply(&mut host, &Command::EditFeature { id: d, kind: FeatureKind::Derive { attachment: "derive-source.json".into(), bodies: vec!["nope".into()], source: String::new(), place: None, params: vec![], no_bodies: false } }).unwrap();
    assert!(eng.recompute(&host).errors() > 0);
    hh.apply(&mut host, &Command::EditFeature { id: d, kind: FeatureKind::Derive { attachment: "derive-source.json".into(), bodies: vec![], source: String::new(), place: None, params: vec![], no_bodies: false } }).unwrap();
    // updating the copy from a changed source changes the host
    hs.apply(&mut src, &Command::SetParam { name: "side".into(), expr: "30 mm".into(), comment: String::new() }).unwrap();
    embed(&mut host, &src, "derive-source.json");
    let sc = eng.recompute(&host);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!(sc.bodies.iter().any(|b| (solid(&sc, b.id).volume - (9000.0 - PI * 9.0 * 10.0 - 160.0)).abs() < 1e-6), "{:?}", sc.bodies.iter().map(|b| solid(&sc, b.id).volume).collect::<Vec<_>>());
    // a document deriving the host (which derives the source) works through both levels
    let mut outer = Document::new("outer");
    let mut ho = History::new();
    embed(&mut outer, &host, "derive-host.json");
    add(&mut outer, &mut ho, FeatureKind::Derive { attachment: "derive-host.json".into(), bodies: vec![], source: String::new(), place: None, params: vec![], no_bodies: false });
    let sc = eng.recompute(&outer);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert_eq!(sc.bodies.len(), 2);
    // a missing copy is an error, not a crash
    outer.attachments.clear();
    assert!(eng.recompute(&outer).errors() > 0);
}

/// Splines and ellipses become exact kernel edges: an ellipse extrudes to pi a b h, a closed
/// spline through points on a circle to nearly the cylinder, and an open spline closed by
/// two lines to a region whose area matches the sampled sketch area.
#[test]
fn spline_and_ellipse_profiles_extrude_exactly() {
    let mut doc = Document::new("splines");
    let mut h = History::default();
    let sketch = |doc: &mut Document, h: &mut History, s: Sketch2d| -> FeatureId {
        h.apply(
            doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Sketch {
                    plane: PlaneRef::Origin(OriginPlane::XY),
                    sketch: s,
                    projected: vec![],
                },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap()
    };
    let extrude = |doc: &mut Document, h: &mut History, sk: FeatureId| -> FeatureId {
        h.apply(
            doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Extrude {
                    sketch: sk,
                    profiles: vec![],
                    extent: Extent::Distance("10".into()),
                    op: BodyOp::NewBody,
                    targets: vec![],
                    taper: String::new(), faces: vec![], wall: None },
                index: None,
            },
        )
        .unwrap()
        .feature
        .unwrap()
    };
    // ellipse 20 x 8 (semi-axes), tilted
    let mut s = Sketch2d::default();
    let a = 30f64.to_radians();
    s.add_ellipse([0.0, 0.0], [20.0 * a.cos(), 20.0 * a.sin()], 8.0);
    let sk = sketch(&mut doc, &mut h, s);
    let e = extrude(&mut doc, &mut h, sk);
    // closed spline through 12 points on a circle of radius 10, off to the side
    let mut s = Sketch2d::default();
    let pts: Vec<[f64; 2]> = (0..12)
        .map(|i| {
            let t = i as f64 * std::f64::consts::TAU / 12.0;
            [60.0 + 10.0 * t.cos(), 10.0 * t.sin()]
        })
        .collect();
    s.add_spline(&pts, true);
    let sk = sketch(&mut doc, &mut h, s);
    let c = extrude(&mut doc, &mut h, sk);
    // open spline arch closed by a bottom line and two sides
    let mut s = Sketch2d::default();
    let (_, ids) = s.add_spline(&[[0.0, 40.0], [10.0, 55.0], [20.0, 58.0], [30.0, 52.0], [40.0, 40.0]], false);
    let b0 = s.add_point(0.0, 30.0);
    let b1 = s.add_point(40.0, 30.0);
    s.add_line(ids[4], b1);
    s.add_line(b1, b0);
    s.add_line(b0, ids[0]);
    let area = s.regions().0[0].area;
    let sk = sketch(&mut doc, &mut h, s);
    let arch = extrude(&mut doc, &mut h, sk);

    let mut eng = engine();
    let scene = eng.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let ve = volume(&scene, BodyId(e, 0));
    assert!((ve - PI * 20.0 * 8.0 * 10.0).abs() < 1e-3 * ve, "ellipse {ve}");
    let vc = volume(&scene, BodyId(c, 0));
    assert!((vc - PI * 100.0 * 10.0).abs() < 0.01 * vc, "closed spline {vc}");
    let va = volume(&scene, BodyId(arch, 0));
    assert!((va - area * 10.0).abs() < 2e-3 * va, "arch {va} vs {}", area * 10.0);
}

/// Unequal chamfers and a variable-radius fillet on a 20 mm cube's top front edge.
#[test]
fn unequal_chamfers_and_variable_fillet() {
    let edge = |f: FeatureId| vec![EdgeRef { body: BodyId(f, 0), name: format!("{f}:+z&{f}:-y"), hint: None }];
    let mut doc = Document::new("blends");
    let mut h = History::new();
    // two distances 2 and 5: removes a right triangle 2 x 5 / 2 along 20 mm
    let a = add(&mut doc, &mut h, bx("20", "20", "20", ["0", "0", "0"]));
    add(&mut doc, &mut h, FeatureKind::Chamfer { edges: edge(a), distance: "2".into(), kind: ChamferType::TwoDistances, second: "5".into(), flip: false });
    // the same, flipped: the same volume, the bevel the other way round
    let b = add(&mut doc, &mut h, bx("20", "20", "20", ["40", "0", "0"]));
    add(&mut doc, &mut h, FeatureKind::Chamfer { edges: edge(b), distance: "2".into(), kind: ChamferType::TwoDistances, second: "5".into(), flip: true });
    // distance 3 at 60 degrees: the other leg is 3 tan 60
    let c = add(&mut doc, &mut h, bx("20", "20", "20", ["80", "0", "0"]));
    add(&mut doc, &mut h, FeatureKind::Chamfer { edges: edge(c), distance: "3".into(), kind: ChamferType::DistanceAngle, second: "60 deg".into(), flip: false });
    // variable fillet 1 -> 4 along the edge
    let d = add(&mut doc, &mut h, bx("20", "20", "20", ["120", "0", "0"]));
    add(&mut doc, &mut h, FeatureKind::Fillet { edges: edge(d), radius: "1".into(), radius_end: "4".into(), how: Default::default() });
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let va = volume(&s, BodyId(a, 0));
    assert!((va - (8000.0 - 0.5 * 2.0 * 5.0 * 20.0)).abs() < 1e-6, "{va}");
    let vb = volume(&s, BodyId(b, 0));
    assert!((vb - va).abs() < 1e-6, "{vb}");
    // flipping moves the material: the centroids differ in y and z
    let cen = |id: BodyId| match &s.body(id).unwrap().kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => m.centroid,
        _ => panic!(),
    };
    let (ca, cb) = (cen(BodyId(a, 0)), cen(BodyId(b, 0)));
    assert!(((ca.y - cb.y).abs() + (ca.z - cb.z).abs()) > 1e-3, "{ca:?} {cb:?}");
    let vc = volume(&s, BodyId(c, 0));
    let leg = 3.0 * 60f64.to_radians().tan();
    assert!((vc - (8000.0 - 0.5 * 3.0 * leg * 20.0)).abs() < 1e-6, "{vc} vs {}", 8000.0 - 0.5 * 3.0 * leg * 20.0);
    // a round of radius r removes (1 - pi/4) r^2 per unit length; with r linear in length
    // the removed volume is (1 - pi/4) L (r0^2 + r0 r1 + r1^2) / 3
    let vd = volume(&s, BodyId(d, 0));
    let removed = (1.0 - PI / 4.0) * 20.0 * (1.0 + 4.0 + 16.0) / 3.0;
    assert!(((8000.0 - vd) - removed).abs() < 0.01 * removed, "removed {} vs {removed}", 8000.0 - vd);
}

/// Non-uniform scale: a cylinder r 5 h 10 scaled (2, 1, 3) becomes an elliptic cylinder of
/// semi-axes 10 and 5, height 30: volume x6 exactly, and its round face is no longer a
/// cylinder; a box scaled the same way keeps flat faces and its volume x6.
#[test]
fn non_uniform_scale() {
    let mut doc = Document::new("scale");
    let mut h = History::new();
    let cyl = add(&mut doc, &mut h, FeatureKind::Primitive {
        kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "10".into() },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: ["0".into(), "0".into(), "0".into()],
        op: BodyOp::NewBody,
        targets: vec![],
    });
    let b = add(&mut doc, &mut h, bx("10", "10", "10", ["40", "0", "0"]));
    add(&mut doc, &mut h, FeatureKind::Scale {
        bodies: vec![BodyId(cyl, 0), BodyId(b, 0)],
        factor: "1".into(),
        point: ["0".into(), "0".into(), "0".into()],
        xyz: Some(["2".into(), "1".into(), "3".into()]),
    });
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let vc = volume(&s, BodyId(cyl, 0));
    assert!((vc - PI * 10.0 * 5.0 * 30.0).abs() < 1e-4 * vc, "{vc}");
    let vb = volume(&s, BodyId(b, 0));
    assert!((vb - 6000.0).abs() < 1e-6, "{vb}");
    let SceneBodyKind::Solid { mass: Some(m), .. } = &s.body(BodyId(cyl, 0)).unwrap().kind else { panic!() };
    assert!((m.bbox_max.x - 10.0).abs() < 1e-3 && (m.bbox_max.y - 5.0).abs() < 1e-3 && (m.bbox_max.z - 30.0).abs() < 1e-3, "{:?}", m.bbox_max);
    // the box moved with the scale centre: x from 80 to 100
    let SceneBodyKind::Solid { mass: Some(mb), .. } = &s.body(BodyId(b, 0)).unwrap().kind else { panic!() };
    assert!((mb.bbox_min.x - 80.0).abs() < 1e-3 && (mb.bbox_max.x - 100.0).abs() < 1e-3, "{:?}", (mb.bbox_min, mb.bbox_max));
    // a zero factor is refused
    let mut d2 = doc.clone();
    if let Some(f) = d2.features.iter_mut().find(|f| matches!(f.kind, FeatureKind::Scale { .. })) {
        f.kind = FeatureKind::Scale { bodies: vec![BodyId(b, 0)], factor: "1".into(), point: ["0".into(), "0".into(), "0".into()], xyz: Some(["2".into(), "0".into(), "1".into()]) };
    }
    assert!(engine().recompute(&d2).errors() > 0);
}

/// Pattern along a path: round a circle with the copies turning with the path (the same as a
/// circular pattern), and along a line part of the way with the copies kept as they are.
#[test]
fn pattern_along_a_path() {
    let bbox = |s: &construct_model::engine::Scene, id: BodyId| match &s.body(id).unwrap().kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => (m.bbox_min, m.bbox_max),
        _ => panic!("{id:?}"),
    };
    let mut doc = Document::new("path pattern");
    let mut h = History::new();
    // a 20 x 10 block centred on the circle's start point (50, 0)
    let a = add(&mut doc, &mut h, bx("20", "10", "10", ["40", "-5", "0"]));
    let mut ring = Sketch2d::default();
    ring.add_circle([0.0, 0.0], 50.0);
    let rs = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), ring);
    let p = add(&mut doc, &mut h, FeatureKind::Pattern {
        bodies: vec![BodyId(a, 0)],
        kind: PatternKind::Path { path: PathRef { sketch: rs, curves: vec![], edges: vec![] }, count: "4".into(), distance: String::new(), orient: true, run: Default::default() },
        join: false,
        skip: vec![],
    });
    // a cube patterned 60 along a 100 line, 4 copies, kept square to the axes
    let b = add(&mut doc, &mut h, bx("10", "10", "10", ["0", "200", "0"]));
    let mut line = Sketch2d::default();
    line.add_line_xy([5.0, 205.0], [105.0, 205.0]);
    let ls = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), line);
    let q = add(&mut doc, &mut h, FeatureKind::Pattern {
        bodies: vec![BodyId(b, 0)],
        kind: PatternKind::Path { path: PathRef { sketch: ls, curves: vec![], edges: vec![] }, count: "4".into(), distance: "60".into(), orient: false, run: Default::default() },
        join: false,
        skip: vec![],
    });
    let s = engine().recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    // copy 1 of the ring is a quarter turn round: centred on (0, 50), 10 wide and 20 deep
    let (lo, hi) = bbox(&s, BodyId(p, 0));
    assert!((lo.x + 5.0).abs() < 1e-6 && (hi.x - 5.0).abs() < 1e-6 && (lo.y - 40.0).abs() < 1e-6 && (hi.y - 60.0).abs() < 1e-6, "{lo:?} {hi:?}");
    let (lo, hi) = bbox(&s, BodyId(p, 1));
    assert!((lo.x + 60.0).abs() < 1e-6 && (hi.x + 40.0).abs() < 1e-6, "{lo:?} {hi:?}");
    assert!(s.body(BodyId(p, 3)).is_none(), "the count includes the original");
    // the line copies sit 20, 40 and 60 along x
    for (k, dx) in [(0u32, 20.0), (1, 40.0), (2, 60.0)] {
        let (lo, hi) = bbox(&s, BodyId(q, k));
        assert!((lo.x - dx).abs() < 1e-6 && (hi.x - dx - 10.0).abs() < 1e-6 && (lo.y - 200.0).abs() < 1e-6, "{k}: {lo:?} {hi:?}");
    }
    // a distance past the path's end is refused
    let mut d2 = doc.clone();
    if let Some(FeatureKind::Pattern { kind: PatternKind::Path { distance, .. }, .. }) = d2.features.last_mut().map(|f| &mut f.kind) {
        *distance = "150".into();
    }
    assert!(engine().recompute(&d2).errors() > 0);
}

/// Surface Extend: a flat strip grown past its top edge; a quarter-cylinder sheet grown
/// naturally round the circle past its straight edge, and along its tangent past its top arc
/// (straight up the rulings); a tangent extension across the curved direction is refused
/// with a clear message rather than approximated.
#[test]
fn surface_extend_natural_and_tangent() {
    let edges_where = |s: &engine::Scene, id: BodyId, keep: &dyn Fn(&[[f32; 3]]) -> bool| -> Vec<EdgeRef> {
        let b = s.body(id).unwrap();
        b.mesh.edges.iter().zip(&b.edge_names).filter(|((_, pts), _)| keep(pts)).map(|(_, n)| EdgeRef { body: id, name: n.clone(), hint: None }).collect()
    };
    let mut doc = Document::new("extend");
    let mut h = History::new();
    // a 30 x 10 strip standing on the x axis
    let mut l = Sketch2d::default();
    l.add_line_xy([0.0, 0.0], [30.0, 0.0]);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), l);
    let strip = add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: sk, curves: vec![], distance: "10".into(), symmetric: false });
    // a quarter cylinder r 10, 20 tall, from (110,0) round to (100,10)
    let mut a = Sketch2d::default();
    a.add_arc([100.0, 0.0], 10.0, 0.0, std::f64::consts::FRAC_PI_2);
    let ska = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), a);
    let q1 = add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: ska, curves: vec![], distance: "20".into(), symmetric: false });
    let q2 = add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: ska, curves: vec![], distance: "20".into(), symmetric: false });
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let top = edges_where(&s, BodyId(strip, 0), &|p| p.iter().all(|p| (p[2] - 10.0).abs() < 1e-4));
    let side = edges_where(&s, BodyId(q1, 0), &|p| p.iter().all(|p| (p[0] - 100.0).abs() < 1e-3 && (p[1] - 10.0).abs() < 1e-3));
    let arc_top = edges_where(&s, BodyId(q2, 0), &|p| p.iter().all(|p| (p[2] - 20.0).abs() < 1e-4));
    assert_eq!((top.len(), side.len(), arc_top.len()), (1, 1, 1));
    add(&mut doc, &mut h, FeatureKind::Extend { edges: top, distance: "5".into(), natural: true });
    add(&mut doc, &mut h, FeatureKind::Extend { edges: side.clone(), distance: "5".into(), natural: true });
    add(&mut doc, &mut h, FeatureKind::Extend { edges: arc_top, distance: "5".into(), natural: false });
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!((sheet_area(&s, BodyId(strip, 0)) - 450.0).abs() < 1e-6, "{}", sheet_area(&s, BodyId(strip, 0)));
    let quarter = 0.5 * PI * 10.0 * 20.0;
    // round the circle: 5 of arc length over the 20 height
    let a1 = sheet_area(&s, BodyId(q1, 0));
    assert!((a1 - (quarter + 100.0)).abs() < 1e-6 * quarter, "{a1}");
    // up the rulings: the quarter arc's length times 5
    let a2 = sheet_area(&s, BodyId(q2, 0));
    assert!((a2 - quarter * 25.0 / 20.0).abs() < 1e-6 * quarter, "{a2}");
    // the natural extension stays on the circle: x reaches 100 - 10 sin(0.5 rad), y stays <= 10
    let m = &s.body(BodyId(q1, 0)).unwrap().mesh;
    let lo_x = m.positions.iter().map(|p| p[0] as f64).fold(f64::MAX, f64::min);
    let hi_y = m.positions.iter().map(|p| p[1] as f64).fold(f64::MIN, f64::max);
    assert!((lo_x - (100.0 - 10.0 * 0.5f64.sin())).abs() < 1e-3 && hi_y < 10.0 + 1e-3, "{lo_x} {hi_y}");
    let hi_z = s.body(BodyId(q2, 0)).unwrap().mesh.positions.iter().map(|p| p[2] as f64).fold(f64::MIN, f64::max);
    assert!((hi_z - 25.0).abs() < 1e-4, "{hi_z}");
    // tangent across the curved direction: refused, saying why
    let mut d2 = doc.clone();
    add(&mut d2, &mut h, FeatureKind::Extend { edges: side, distance: "5".into(), natural: false });
    let s2 = engine().recompute(&d2);
    let msg = format!("{:?}", s2.status);
    assert!(s2.errors() > 0 && msg.contains("use Natural"), "{msg}");
    // a solid's edge is refused
    let b = add(&mut doc, &mut h, bx("10", "10", "10", ["0", "50", "0"]));
    add(&mut doc, &mut h, FeatureKind::Extend { edges: vec![EdgeRef { body: BodyId(b, 0), name: format!("{b}:+z&{b}:-y"), hint: None }], distance: "5".into(), natural: true });
    assert!(eng.recompute(&doc).errors() > 0);
}

/// Split Face: a line across a box's top cuts it in two; a circle inside another box's top
/// cuts out a disc; the solids keep their volume and gain the faces.
#[test]
fn split_face_with_sketch_curves() {
    let mut doc = Document::new("split face");
    let mut h = History::new();
    let a = add(&mut doc, &mut h, bx("20", "20", "10", ["0", "0", "0"]));
    let b = add(&mut doc, &mut h, bx("20", "20", "10", ["50", "0", "0"]));
    // the sketch sits above both boxes: the curves are carried down onto the tops
    let up = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "30".into() });
    let mut s1 = Sketch2d::default();
    s1.add_line_xy([-5.0, 8.0], [25.0, 8.0]);
    let k1 = sketch_on(&mut doc, &mut h, PlaneRef::Construction(up), s1);
    let mut s2 = Sketch2d::default();
    s2.add_circle([60.0, 10.0], 4.0);
    let k2 = sketch_on(&mut doc, &mut h, PlaneRef::Construction(up), s2);
    add(&mut doc, &mut h, FeatureKind::SplitFace { faces: vec![FaceRef { body: BodyId(a, 0), name: format!("{a}:+z"), hint: None }], sketch: Some(k1), curves: vec![], way: CurveWay::Normal, by: None });
    add(&mut doc, &mut h, FeatureKind::SplitFace { faces: vec![FaceRef { body: BodyId(b, 0), name: format!("{b}:+z"), hint: None }], sketch: Some(k2), curves: vec![], way: CurveWay::Normal, by: None });
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    for id in [a, b] {
        let v = solid(&s, BodyId(id, 0)).volume;
        assert!((v - 4000.0).abs() < 1e-6, "{id}: {v}");
        assert_eq!(s.body(BodyId(id, 0)).unwrap().face_names.len(), 7, "{id}: {:?}", s.body(BodyId(id, 0)).unwrap().face_names);
    }
    // the top pieces' areas: 20 x 8 and 20 x 12; the disc pi 16 and the rest 400 - pi 16
    let areas = |id: FeatureId| -> Vec<f64> {
        let body = s.body(BodyId(id, 0)).unwrap();
        let m = &body.mesh;
        let mut per = vec![0.0f64; m.faces.len()];
        for (t, f) in m.indices.chunks(3).zip(&m.tri_face) {
            let p = |i: u32| glam::DVec3::from_array(m.positions[i as usize].map(|x| x as f64));
            let (p0, p1, p2) = (p(t[0]), p(t[1]), p(t[2]));
            if p0.z > 9.999 && p1.z > 9.999 && p2.z > 9.999 {
                per[*f as usize] += 0.5 * (p1 - p0).cross(p2 - p0).length();
            }
        }
        let mut v: Vec<f64> = per.into_iter().filter(|x| *x > 1e-6).collect();
        v.sort_by(|x, y| x.partial_cmp(y).unwrap());
        v
    };
    let ta = areas(a);
    assert!(ta.len() == 2 && (ta[0] - 160.0).abs() < 1e-3 && (ta[1] - 240.0).abs() < 1e-3, "{ta:?}");
    let tb = areas(b);
    assert!(tb.len() == 2 && (tb[0] - PI * 16.0).abs() < 0.05 * PI * 16.0 && (tb[0] + tb[1] - 400.0).abs() < 1e-3, "{tb:?}");
    // curves that miss the face are refused
    let mut s3 = Sketch2d::default();
    s3.add_line_xy([200.0, 0.0], [210.0, 0.0]);
    let k3 = sketch_on(&mut doc, &mut h, PlaneRef::Construction(up), s3);
    add(&mut doc, &mut h, FeatureKind::SplitFace { faces: vec![FaceRef { body: BodyId(a, 0), name: format!("{a}:-z"), hint: None }], sketch: Some(k3), curves: vec![], way: CurveWay::Normal, by: None });
    assert!(eng.recompute(&doc).errors() > 0);
}

/// Align: a cube's bottom mated onto a plate's top (centred, then offset 2), flush the other
/// way, and a side face mated with a 45 degree turn.
#[test]
fn align_faces_mate_flush_offset_and_turn() {
    let bb = |s: &engine::Scene, id: BodyId| match &s.body(id).unwrap().kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => (m.bbox_min, m.bbox_max),
        _ => panic!(),
    };
    let close = |a: glam::DVec3, b: [f64; 3]| (a - glam::DVec3::from_array(b)).length() < 1e-6;
    let fr = |f: FeatureId, n: &str| FaceRef { body: BodyId(f, 0), name: format!("{f}:{n}"), hint: None };
    let run = |from: &str, flush: bool, offset: &str, angle: &str| {
        let mut doc = Document::new("align");
        let mut h = History::new();
        let a = add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"]));
        let b = add(&mut doc, &mut h, bx("20", "20", "5", ["50", "50", "0"]));
        add(&mut doc, &mut h, FeatureKind::Align { body: BodyId(a, 0), with: vec![], from: AlignOn::Face(fr(a, from)), to: AlignOn::Face(fr(b, "+z")), slide: false, flush, offset: offset.into(), angle: angle.into() });
        let s = engine().recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let v = solid(&s, BodyId(a, 0)).volume;
        assert!((v - 1000.0).abs() < 1e-6);
        bb(&s, BodyId(a, 0))
    };
    let (lo, hi) = run("-z", false, "", "");
    assert!(close(lo, [55.0, 55.0, 5.0]) && close(hi, [65.0, 65.0, 15.0]), "{lo:?} {hi:?}");
    let (lo, hi) = run("-z", false, "2", "");
    assert!(close(lo, [55.0, 55.0, 7.0]) && close(hi, [65.0, 65.0, 17.0]), "{lo:?} {hi:?}");
    // flush: the cube's top lies in the plate's top plane, the cube below it
    let (lo, hi) = run("+z", true, "", "");
    assert!(close(lo, [55.0, 55.0, -5.0]) && close(hi, [65.0, 65.0, 5.0]), "{lo:?} {hi:?}");
    // a side face mated, turned 45 degrees about the plate's normal
    let (lo, hi) = run("+x", false, "", "45 deg");
    let r = 5.0 * 2f64.sqrt();
    assert!(close(lo, [60.0 - r, 60.0 - r, 5.0]) && close(hi, [60.0 + r, 60.0 + r, 15.0]), "{lo:?} {hi:?}");
    // a face on the moving body as the target is refused
    let mut doc = Document::new("bad");
    let mut h = History::new();
    let a = add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"]));
    add(&mut doc, &mut h, FeatureKind::Align { body: BodyId(a, 0), with: vec![], from: AlignOn::Face(fr(a, "-z")), to: AlignOn::Face(fr(a, "+z")), slide: false, flush: false, offset: String::new(), angle: String::new() });
    assert!(engine().recompute(&doc).errors() > 0);
}

/// Align by edges, corners, circles and axes, turning or only sliding.
#[test]
fn align_by_edges_corners_and_axes() {
    use glam::DVec3;
    let (mut doc, mut h) = (Document::new("align edges"), History::new());
    let bar = BodyId(add(&mut doc, &mut h, bx("30", "4", "2", ["0", "0", "0"])), 0);
    let plate = BodyId(add(&mut doc, &mut h, bx("60", "40", "10", ["100", "0", "0"])), 0);
    add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "3".into(), height: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["120".into(), "10".into(), "0".into()], op: BodyOp::Cut, targets: vec![plate] });
    let pin = BodyId(add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "3".into(), height: "16".into() }, plane: PlaneRef::Origin(OriginPlane::XZ), origin: ["0".into(), "60".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] }), 0);
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    // an edge by two points on it, and which of its ends is which
    let edge = |body: BodyId, on: &dyn Fn(DVec3) -> bool| {
        let b = s.body(body).unwrap();
        let (i, (_, p)) = b.mesh.edges.iter().enumerate().find(|(_, (_, p))| p.iter().all(|p| on(DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)))).unwrap();
        let first = p[0].map(f64::from);
        (EdgeRef { body, name: b.edge_names[i].clone(), hint: None }, DVec3::from(first))
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    let (long, long0) = edge(bar, &|p| near(p.y, 0.0) && near(p.z, 2.0));
    let (side, side0) = edge(plate, &|p| near(p.x, 100.0) && near(p.z, 10.0));
    let (rim, _) = edge(plate, &|p| near(p.z, 10.0) && near((p.x - 120.0).hypot(p.y - 10.0), 3.0));
    let of = |edge: &EdgeRef, at| AlignOn::Edge { edge: edge.clone(), at };
    let face = |b: BodyId, n: &str| AlignOn::Face(FaceRef { body: b, name: format!("{}:{n}", b.0), hint: None });
    let al = add(&mut doc, &mut h, FeatureKind::Align { body: bar, with: vec![], from: of(&long, EdgeSpot::Middle), to: of(&side, EdgeSpot::Middle), flush: false, slide: false, offset: String::new(), angle: String::new() });
    let mut go = |body, from, to, slide, offset: &str| {
        h.apply(&mut doc, &Command::EditFeature { id: al, kind: FeatureKind::Align { body, with: vec![], from, to, flush: false, slide, offset: offset.into(), angle: String::new() } }).unwrap();
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status[&al]);
        solid(&s, body)
    };
    // the bar's edge lies along the plate's, middles together: its own middle is 2 across and 1
    // off that edge, so is still sqrt(5) away, level with the edge's middle
    let m = go(bar, of(&long, EdgeSpot::Middle), of(&side, EdgeSpot::Middle), false, "");
    assert!((m.centroid.y - 20.0).abs() < 1e-9 && ((m.centroid.x - 100.0).hypot(m.centroid.z - 10.0) - 5f64.sqrt()).abs() < 1e-9, "{}", m.centroid);
    assert!(near(m.bbox_min.y, 5.0) && near(m.bbox_max.y, 35.0));
    // sliding only: corner to corner, the bar still along x
    let c = DVec3::new(15.0, 2.0, 1.0);
    for (from, p) in [(EdgeSpot::Start, 0), (EdgeSpot::End, 1)] {
        for (to, q) in [(EdgeSpot::Start, 0), (EdgeSpot::End, 1)] {
            let m = go(bar, of(&long, from), of(&side, to), true, "");
            let fits = [0.0, 30.0].iter().any(|x| [0.0, 40.0].iter().any(|y| m.centroid.distance(c + DVec3::new(100.0 - x, *y, 8.0)) < 1e-9));
            assert!(fits, "{p} {q}: {}", m.centroid);
        }
    }
    // the drawn edge starts where the edge does
    let m = go(bar, of(&long, EdgeSpot::Start), of(&side, EdgeSpot::Start), true, "");
    assert!(m.centroid.distance(c + side0 - long0) < 1e-3, "{}", m.centroid);
    // a lying pin stood in the hole by its round face: axes in line, middles together
    let wall = s.body(plate).unwrap().face_names.iter().find(|n| n.ends_with(":side")).unwrap().clone();
    let wall = || AlignOn::Face(FaceRef { body: plate, name: wall.clone(), hint: None });
    let m = go(pin, face(pin, "side"), wall(), false, "");
    assert!(m.centroid.distance(DVec3::new(120.0, 10.0, 5.0)) < 1e-9, "{}", m.centroid);
    assert!(near(m.bbox_min.z, -3.0) && near(m.bbox_max.z, 13.0) && near(m.bbox_max.x, 123.0));
    // its end 1 above the rim of the hole, and standing on the plate from there
    let m = go(pin, face(pin, "bottom"), of(&rim, EdgeSpot::Middle), false, "1");
    assert!(m.centroid.distance(DVec3::new(120.0, 10.0, 19.0)) < 1e-9, "{}", m.centroid);
    // a file from before edges could be picked
    let old: FeatureKind = serde_json::from_str(r#"{"Align":{"body":[1,0],"from":{"body":[1,0],"name":"1:-z"},"to":{"body":[2,0],"name":"2:+z"}}}"#).unwrap();
    assert!(matches!(old, FeatureKind::Align { from: AlignOn::Face(f), slide: false, .. } if f.name == "1:-z"));
}

/// A body put on a plane or axis of the design takes others along, all by the same motion.
#[test]
fn align_lands_on_planes_and_axes_and_takes_bodies_along() {
    use glam::DVec3;
    let mut doc = Document::new("align");
    let mut h = History::new();
    let a = BodyId(add(&mut doc, &mut h, bx("10", "20", "30", ["50", "60", "70"])), 0);
    let b = BodyId(add(&mut doc, &mut h, bx("4", "4", "4", ["60", "60", "70"])), 0);
    let c = BodyId(add(&mut doc, &mut h, bx("2", "2", "2", ["0", "0", "0"])), 0);
    let up = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "15".into() });
    let face = |b: BodyId, n: &str| AlignOn::Face(FaceRef { body: b, name: format!("{}:{n}", b.0), hint: None });
    let mut e = engine();
    let first = add(&mut doc, &mut h, FeatureKind::Align { body: a, with: vec![b], from: face(a, "-z"), to: AlignOn::Plane { plane: PlaneRef::Origin(OriginPlane::XY) }, flush: false, slide: false, offset: String::new(), angle: String::new() });
    let mut go = |from, to, with: Vec<BodyId>, flush, slide, offset: &str| {
        h.apply(&mut doc, &Command::EditFeature { id: first, kind: FeatureKind::Align { body: a, with, from, to, flush, slide, offset: offset.into(), angle: String::new() } }).unwrap();
        let s = e.recompute(&doc);
        let m = |b| solid(&s, b);
        let (ma, mb, mc) = (m(a), m(b), m(c));
        // what does not move stays
        assert!(mc.centroid.distance(DVec3::ONE) < 1e-9);
        (ma, mb, s.status[&first].clone())
    };
    let plane = |p| AlignOn::Plane { plane: PlaneRef::Origin(p) };
    // stood on XY about the origin: 55, 70, 70 goes to 0, so b goes from 62, 62, 72 to 7, -8, 2
    let (ma, mb, st) = go(face(a, "-z"), plane(OriginPlane::XY), vec![b], false, false, "");
    assert!(st.errors.is_empty(), "{st:?}");
    assert!(ma.centroid.distance(DVec3::new(0.0, 0.0, 15.0)) < 1e-9 && mb.centroid.distance(DVec3::new(7.0, -8.0, 2.0)) < 1e-9, "{} {}", ma.centroid, mb.centroid);
    // on a construction plane, 3 above it, alone
    let (ma, mb, _) = go(face(a, "-z"), AlignOn::Plane { plane: PlaneRef::Construction(up) }, vec![], false, false, "3");
    assert!(ma.centroid.distance(DVec3::new(0.0, 0.0, 33.0)) < 1e-9 && mb.centroid.distance(DVec3::new(62.0, 62.0, 72.0)) < 1e-9, "{} {}", ma.centroid, mb.centroid);
    // turned so its top looks along +x: the two keep their distance and stay level faces
    let was = DVec3::new(62.0, 62.0, 72.0).distance(DVec3::new(55.0, 70.0, 85.0));
    let (ma, mb, _) = go(face(a, "+z"), AlignOn::Axis { axis: AxisRef::Origin(OriginAxis::X) }, vec![b, b, a], true, false, "");
    assert!(ma.centroid.distance(DVec3::new(-15.0, 0.0, 0.0)) < 1e-9 && (mb.centroid.distance(ma.centroid) - was).abs() < 1e-9, "{} {}", ma.centroid, mb.centroid);
    assert!((mb.volume - 64.0).abs() < 1e-6 && (mb.bbox_max - mb.bbox_min - DVec3::splat(4.0)).length() < 1e-3);
    // slid only: the middle of its top to the origin
    let (ma, mb, _) = go(face(a, "+z"), plane(OriginPlane::YZ), vec![b], false, true, "");
    assert!(ma.centroid.distance(DVec3::new(0.0, 0.0, -15.0)) < 1e-9 && mb.centroid.distance(DVec3::new(7.0, -8.0, -28.0)) < 1e-9, "{} {}", ma.centroid, mb.centroid);
    // a plane does not move, and nothing lands on what goes along
    for (from, to, why) in [(plane(OriginPlane::XY), face(c, "+z"), "on the moving body"), (face(a, "-z"), face(b, "+z"), "another body")] {
        let (_, _, st) = go(from, to, vec![b], false, false, "");
        assert!(st.errors.iter().any(|e| e.contains(why)), "{why}: {st:?}");
    }
    // written and read again as it is
    for k in [plane(OriginPlane::XZ), AlignOn::Axis { axis: AxisRef::Origin(OriginAxis::Z) }, face(a, "-z")] {
        assert_eq!(serde_json::from_str::<AlignOn>(&serde_json::to_string(&k).unwrap()).unwrap(), k);
    }
}

/// Web: two separate lines sketched above a plate become two ribs at once, each grown down
/// to the plate (2 thick, 30 long, 15 tall).
#[test]
fn web_makes_a_rib_per_line() {
    let mut doc = Document::new("web");
    let mut h = History::new();
    let base = add(&mut doc, &mut h, bx("40", "30", "5", ["0", "0", "0"]));
    let up = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "20".into() });
    let mut w = Sketch2d::default();
    w.add_line_xy([12.0, 0.0], [12.0, 30.0]);
    w.add_line_xy([28.0, 0.0], [28.0, 30.0]);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Construction(up), w);
    add(&mut doc, &mut h, FeatureKind::Rib { body: BodyId(base, 0), sketch: sk, curves: vec![], thickness: "2".into(), flip: true, web: true });
    let s = engine().recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let v = solid(&s, BodyId(base, 0)).volume;
    assert!((v - (40.0 * 30.0 * 5.0 + 2.0 * 2.0 * 30.0 * 15.0)).abs() < 1e-6, "{v}");
    // as one Rib (not a web) the two separate lines do not make a chain: refused
    let mut d2 = doc.clone();
    if let Some(FeatureKind::Rib { web, .. }) = d2.features.last_mut().map(|f| &mut f.kind) {
        *web = false;
    }
    assert!(engine().recompute(&d2).errors() > 0);
}

/// More construction geometry: axis through a cylinder, axis normal to a face, tangent plane,
/// plane along a path, and the bisector midplane of two meeting planes.
#[test]
fn construction_tangent_path_axes_and_bisector() {
    let mut doc = Document::new("construct2");
    let mut h = History::new();
    let cyl = add(
        &mut doc,
        &mut h,
        FeatureKind::Primitive {
            kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() },
            plane: PlaneRef::Origin(OriginPlane::XY),
            origin: ["10".into(), "0".into(), "0".into()],
            op: BodyOp::NewBody,
            targets: vec![],
        },
    );
    let fr = |n: &str| FaceRef { body: BodyId(cyl, 0), name: format!("{cyl}:{n}"), hint: None };
    let through = add(&mut doc, &mut h, FeatureKind::ConstructionAxis { def: AxisDef::ThroughFace(fr("side")) });
    let normal = add(&mut doc, &mut h, FeatureKind::ConstructionAxis { def: AxisDef::NormalToFace(fr("top")) });
    let t0 = add(&mut doc, &mut h, FeatureKind::ConstructionPlaneBy { def: PlaneDef::Tangent { face: fr("side"), reference: PlaneRef::Origin(OriginPlane::XZ), angle: "0 deg".into() } });
    let t90 = add(&mut doc, &mut h, FeatureKind::ConstructionPlaneBy { def: PlaneDef::Tangent { face: fr("side"), reference: PlaneRef::Origin(OriginPlane::XZ), angle: "90 deg".into() } });
    let bis = add(&mut doc, &mut h, FeatureKind::ConstructionPlaneBy { def: PlaneDef::Midplane(PlaneRef::Origin(OriginPlane::XY), PlaneRef::Origin(OriginPlane::YZ)) });
    let mut p = Sketch2d::default();
    p.add_line_xy([0.0, 0.0], [20.0, 0.0]);
    let skp = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), p);
    let along = add(&mut doc, &mut h, FeatureKind::ConstructionPlaneBy { def: PlaneDef::AlongPath { path: PathRef { sketch: skp, curves: vec![], edges: vec![] }, at: "0.25".into() } });
    // a flat face is refused as a cylinder
    let bad = add(&mut doc, &mut h, FeatureKind::ConstructionAxis { def: AxisDef::ThroughFace(fr("top")) });
    let s = engine().recompute(&doc);
    assert!(!s.status[&bad].ok());
    assert_eq!(s.errors(), 1, "{:?}", s.status);
    let (o, d) = s.axes[&through];
    assert!((o.x - 10.0).abs() < 1e-9 && o.y.abs() < 1e-9 && (d.z.abs() - 1.0).abs() < 1e-9, "{o:?} {d:?}");
    let (o, d) = s.axes[&normal];
    assert!((o - glam::DVec3::new(10.0, 0.0, 20.0)).length() < 1e-9 && (d.z - 1.0).abs() < 1e-9, "{o:?} {d:?}");
    // tangent planes touch the cylinder 5 from its axis and contain the axis direction
    for (id, normal_axis) in [(t0, 1usize), (t90, 0)] {
        let f = s.planes[&id];
        let n = f.z().normalize();
        assert!((n.to_array()[normal_axis].abs() - 1.0).abs() < 1e-9, "{f:?}");
        let dist = (f.origin - glam::DVec3::new(10.0, 0.0, f.origin.z)).length();
        assert!((dist - 5.0).abs() < 1e-9 && (f.origin.z - 10.0).abs() < 1e-9, "{f:?}");
    }
    // XY and YZ meet along Y; the bisector's normal is half-way between Z and X
    let f = s.planes[&bis];
    let n = f.z().normalize();
    assert!(n.y.abs() < 1e-9 && (n.x.abs() - n.z.abs()).abs() < 1e-9 && f.origin.x.abs() < 1e-9 && f.origin.z.abs() < 1e-9, "{f:?}");
    // a quarter of the way along a 20 long line in x: at x = 5, square to x
    let f = s.planes[&along];
    assert!((f.origin - glam::DVec3::new(5.0, 0.0, 0.0)).length() < 1e-9 && (f.z().normalize().x.abs() - 1.0).abs() < 1e-9, "{f:?}");
}

/// Boundary Fill: overlapping tools make three cells; planes cut a ring and close off the
/// pocket inside it; cells are kept by number, joined to a target, and the tools removed.
#[test]
fn boundary_fill_cells_pockets_and_ops() {
    let mut eng = engine();
    let mut doc = Document::new("bfill");
    let mut h = History::new();
    let a = add(&mut doc, &mut h, bx("20", "20", "20", ["0", "0", "0"]));
    let b = add(&mut doc, &mut h, bx("20", "20", "20", ["10", "0", "0"]));
    let tools = vec![BodyId(a, 0), BodyId(b, 0)];
    let f = add(&mut doc, &mut h, FeatureKind::BoundaryFill { tools: tools.clone(), planes: vec![], cells: vec![2], op: BodyOp::NewBody, targets: vec![], remove_tools: false });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let cells = &sc.status[&f].cells;
    assert_eq!(cells.len(), 3, "{cells:?}");
    for (c, x) in cells.iter().zip([5.0, 15.0, 25.0]) {
        assert!((c.volume - 4000.0).abs() < 1e-6 && (c.centroid.x - x).abs() < 1e-6 && c.inside, "{c:?}");
    }
    let m = solid(&sc, BodyId(f, 0));
    assert!((m.volume - 4000.0).abs() < 1e-6 && (m.bbox_min.x - 10.0).abs() < 1e-6 && (m.bbox_max.x - 20.0).abs() < 1e-6, "{m:?}");
    assert!(sc.body(BodyId(a, 0)).is_some(), "tools kept");
    // a cell number that does not exist is refused, naming how many there are
    h.apply(&mut doc, &Command::EditFeature { id: f, kind: FeatureKind::BoundaryFill { tools: tools.clone(), planes: vec![], cells: vec![4], op: BodyOp::NewBody, targets: vec![], remove_tools: false } }).unwrap();
    let sc = eng.recompute(&doc);
    assert!(sc.status[&f].errors.iter().any(|e| e.contains("no cell 4") && e.contains("3 cells")), "{:?}", sc.status[&f]);
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![f], cascade: false }).unwrap();

    // a ring (30 x 30 x 10 with a 10 x 10 hole) and planes at z = 2 and z = 8
    let r = add(&mut doc, &mut h, bx("30", "30", "10", ["100", "0", "0"]));
    let hole = add(&mut doc, &mut h, bx("10", "10", "10", ["110", "10", "0"]));
    add(&mut doc, &mut h, FeatureKind::Combine { target: BodyId(r, 0), tools: vec![BodyId(hole, 0)], op: BodyOp::Cut, keep_tools: false });
    let p2 = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "2".into() });
    let p8 = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "8".into() });
    let ring = BodyId(r, 0);
    let planes = vec![PlaneRef::Construction(p2), PlaneRef::Construction(p8)];
    let kind = |cells: Vec<usize>, op: BodyOp, targets: Vec<BodyId>, remove_tools: bool| FeatureKind::BoundaryFill { tools: vec![ring], planes: planes.clone(), cells, op, targets, remove_tools };
    let f = add(&mut doc, &mut h, kind(vec![], BodyOp::NewBody, vec![], false));
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let cells = sc.status[&f].cells.clone();
    // three ring slices (z 0-2, 2-8, 8-10) and the pocket in the hole between the planes; the
    // hole above and below the planes is open, so it is no cell
    let got: Vec<(f64, f64, bool)> = cells.iter().map(|c| (c.centroid.z, c.volume, c.inside)).collect();
    let want = [(1.0, 1600.0, true), (5.0, 4800.0, true), (5.0, 600.0, false), (9.0, 1600.0, true)];
    assert_eq!(got.len(), 4, "{got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!((g.0 - w.0).abs() < 1e-6 && (g.1 - w.1).abs() < 1e-6 && g.2 == w.2, "{got:?}");
    }
    assert!(cells.iter().all(|c| (c.centroid.x - 115.0).abs() < 1e-6 && (c.centroid.y - 15.0).abs() < 1e-6));
    let total: f64 = (0..4).map(|k| solid(&sc, BodyId(f, k)).volume).sum();
    assert!((total - 8600.0).abs() < 1e-6, "{total}");
    // the pocket alone, joined to the ring: the ring with its hole plugged between the planes
    h.apply(&mut doc, &Command::EditFeature { id: f, kind: kind(vec![3], BodyOp::Join, vec![ring], false) }).unwrap();
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, ring).volume - 8600.0).abs() < 1e-6, "{}", solid(&sc, ring).volume);
    assert!(sc.body(BodyId(f, 0)).is_none());
    // the pocket as a new body, tool removed
    h.apply(&mut doc, &Command::EditFeature { id: f, kind: kind(vec![3], BodyOp::NewBody, vec![], true) }).unwrap();
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!(sc.body(ring).is_none(), "tool removed");
    let m = solid(&sc, BodyId(f, 0));
    assert!((m.volume - 600.0).abs() < 1e-6 && (m.bbox_min.z - 2.0).abs() < 1e-6 && (m.bbox_max.z - 8.0).abs() < 1e-6, "{m:?}");
    // removing a tool that is also the target is refused
    h.apply(&mut doc, &Command::EditFeature { id: f, kind: kind(vec![3], BodyOp::Join, vec![ring], true) }).unwrap();
    let sc = eng.recompute(&doc);
    assert!(sc.status[&f].errors.iter().any(|e| e.contains("both a tool")), "{:?}", sc.status[&f]);
}

/// Extrude and Revolve take flat faces as profiles: a face with a hole keeps its hole, joins its
/// own body by default, cuts inward, follows the face when the model changes, and refuses
/// curved faces.
#[test]
fn extrude_and_revolve_faces() {
    let mut eng = engine();
    let mut doc = Document::new("faces");
    let mut h = History::new();
    let a = add(&mut doc, &mut h, bx("30", "20", "10", ["0", "0", "0"]));
    let ba = BodyId(a, 0);
    // a 5 mm radius hole through it, and an unrelated later body (automatic Join must not take it)
    add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["10".into(), "10".into(), "0".into()], op: BodyOp::Cut, targets: vec![ba] });
    let far = BodyId(add(&mut doc, &mut h, bx("5", "5", "5", ["100", "0", "0"])), 0);
    let top_area = 600.0 - PI * 25.0;
    let face = |n: &str| FaceRef { body: ba, name: format!("{a}:{n}"), hint: None };
    let ex = |d: &str, op: BodyOp, faces: Vec<FaceRef>| FeatureKind::Extrude { sketch: FeatureId(0), profiles: vec![], extent: Extent::Distance(d.into()), op, targets: vec![], taper: String::new(), faces, wall: None };
    let f = add(&mut doc, &mut h, ex("4", BodyOp::Join, vec![face("+z")]));
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, ba).volume - top_area * 14.0).abs() < 1e-6, "{}", solid(&sc, ba).volume);
    assert!((solid(&sc, ba).bbox_max.z - 14.0).abs() < 1e-6);
    assert!((solid(&sc, far).volume - 125.0).abs() < 1e-9, "the other body is untouched");
    let (c, n) = sc.status[&f].anchor.unwrap();
    assert!((c.z - 10.0).abs() < 1e-6 && (n - glam::DVec3::Z).length() < 1e-9);
    let edit = |doc: &mut Document, h: &mut History, kind: FeatureKind| {
        h.apply(doc, &Command::EditFeature { id: f, kind }).unwrap();
    };
    // inward, cutting
    edit(&mut doc, &mut h, ex("-4", BodyOp::Cut, vec![face("+z")]));
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, ba).volume - top_area * 6.0).abs() < 1e-6, "{}", solid(&sc, ba).volume);
    // a new body from two faces at once: one body each
    edit(&mut doc, &mut h, ex("3", BodyOp::NewBody, vec![face("+x"), face("+z")]));
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, BodyId(f, 0)).volume - 600.0).abs() < 1e-6 && (solid(&sc, BodyId(f, 1)).volume - top_area * 3.0).abs() < 1e-6);
    // both joined to the body they are on
    edit(&mut doc, &mut h, ex("3", BodyOp::Join, vec![face("+x"), face("+z")]));
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, ba).volume - (top_area * 13.0 + 600.0)).abs() < 1e-6, "{}", solid(&sc, ba).volume);
    // the profile follows the model: a longer block
    h.apply(&mut doc, &Command::EditFeature { id: a, kind: bx("40", "20", "10", ["0", "0", "0"]) }).unwrap();
    edit(&mut doc, &mut h, ex("4", BodyOp::Join, vec![face("+z")]));
    let sc = eng.recompute(&doc);
    assert!((solid(&sc, ba).volume - (800.0 - PI * 25.0) * 14.0).abs() < 1e-6);
    // revolve the 20 x 10 end face (at x = 40) a quarter turn about its bottom edge
    let rv = add(&mut doc, &mut h, FeatureKind::Revolve { sketch: FeatureId(0), profiles: vec![], axis: AxisRef::Edge(EdgeRef { body: ba, name: format!("{a}:+x&{a}:-z"), hint: None }), angle: "90 deg".into(), op: BodyOp::NewBody, targets: vec![], faces: vec![face("+x")] });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    assert!((solid(&sc, BodyId(rv, 0)).volume - PI * 100.0 / 4.0 * 20.0).abs() < 1e-6, "{}", solid(&sc, BodyId(rv, 0)).volume);
    // the axis and the face's centre, for the angle handle on the canvas
    let (o, d, c) = sc.status[&rv].spin.unwrap();
    assert!((o.x - 40.0).abs() < 1e-9 && o.z.abs() < 1e-9 && (d.y.abs() - 1.0).abs() < 1e-9);
    assert!((c - glam::DVec3::new(40.0, 10.0, 5.0)).length() < 1e-6, "{c}");
    // a curved face is refused with what to use instead
    let hole = sc.body(ba).unwrap().face_names.iter().find(|n| !n.starts_with(&format!("{a}:"))).unwrap().clone();
    edit(&mut doc, &mut h, ex("3", BodyOp::Join, vec![FaceRef { body: ba, name: hole, hint: None }]));
    let sc = eng.recompute(&doc);
    assert!(sc.status[&f].errors.iter().any(|e| e.contains("curved")), "{:?}", sc.status[&f]);
    // nothing picked at all
    assert!(h.apply(&mut doc, &Command::EditFeature { id: f, kind: ex("3", BodyOp::Join, vec![]) }).is_err());
}

/// Joints that stop at contact: a slide onto a thin plate, a swing onto a post, parts that
/// already touch, and a motion that ends before anything is in the way.
#[test]
fn joints_stop_where_bodies_touch() {
    let point = || JointOrigin::Point(["0".into(), "0".into(), "0".into()]);
    let joint = |moving: BodyId, kind: JointKind, angle: &str, offset: &str, contact: bool| FeatureKind::Joint {
        moving,
        on_moving: point(),
        target: point(),
        kind,
        angle: angle.into(),
        offset: offset.into(),
        slide: Default::default(),
        tilt: String::new(),
        flip: true,
        limits: JointLimits { contact, ..Default::default() },
        link: None,
        as_built: false,
        along: None,
    };
    let mut eng = engine();
    let mut doc = Document::new("slide");
    let mut h = History::new();
    let cube = BodyId(add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"])), 0);
    // the floor touches the cube all along; the ceiling is 1 mm thick, 20 mm above it
    add(&mut doc, &mut h, bx("40", "40", "5", ["-10", "-10", "-5"]));
    let wall = add(&mut doc, &mut h, bx("5", "40", "90", ["10", "-10", "0"]));
    let ceiling = BodyId(add(&mut doc, &mut h, bx("20", "20", "1", ["-10", "-5", "30"])), 0);
    h.apply(&mut doc, &Command::RenameBody { body: ceiling, name: "Ceiling".into() }).unwrap();
    let j = add(&mut doc, &mut h, joint(cube, JointKind::Slider, "", "100", true));
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let z = solid(&sc, cube).bbox_min.z;
    assert!(z <= 20.0 + 1e-6 && z > 20.0 - 2e-4, "{z}");
    assert!(sc.status[&j].warnings[0].contains("Ceiling at 20.0") || sc.status[&j].warnings[0].contains("Ceiling at 19.999"), "{:?}", sc.status[&j].warnings);
    // short of it, and without contact, the values are taken as they are
    for (to, contact) in [("15", true), ("100", false)] {
        h.apply(&mut doc, &Command::EditFeature { id: j, kind: joint(cube, JointKind::Slider, "", to, contact) }).unwrap();
        let sc = eng.recompute(&doc);
        assert!(sc.status[&j].warnings.is_empty(), "{:?}", sc.status[&j]);
        assert!((solid(&sc, cube).bbox_min.z - to.parse::<f64>().unwrap()).abs() < 1e-6);
    }
    let _ = wall;

    // an arm 4 wide turning about z: its leading side is 4 from the axis, and first meets the
    // post's corner at (14, 20)
    let mut doc = Document::new("swing");
    let arm = BodyId(add(&mut doc, &mut h, bx("40", "4", "5", ["0", "0", "0"])), 0);
    add(&mut doc, &mut h, bx("4", "4", "20", ["10", "20", "-5"]));
    let j = add(&mut doc, &mut h, joint(arm, JointKind::Revolute, "170 deg", "", true));
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let want = 20f64.atan2(14.0) - (4.0 / 14f64.hypot(20.0)).asin();
    let c = solid(&sc, arm).centroid;
    let got = c.y.atan2(c.x) - 2f64.atan2(20.0);
    assert!((got - want).abs().to_degrees() < 0.01, "{} {}", got.to_degrees(), want.to_degrees());
    let post = doc.features[1].name.clone();
    assert_eq!(sc.status[&j].warnings, [format!("stopped by contact with {post} at 45.58°")]);
    // the other way round there is nothing until the far side of the post
    h.apply(&mut doc, &Command::EditFeature { id: j, kind: joint(arm, JointKind::Revolute, "-90 deg", "", true) }).unwrap();
    let sc = eng.recompute(&doc);
    assert!(sc.status[&j].warnings.is_empty(), "{:?}", sc.status[&j]);
    // and it survives a save
    assert_eq!(serde_json::from_str::<Document>(&serde_json::to_string(&doc).unwrap()).unwrap(), doc);
}

/// Motion values left blank put the joint at rest, and contact is looked for from there.
#[test]
fn joints_rest_where_they_are_told_to() {
    let point = || JointOrigin::Point(["0".into(), "0".into(), "0".into()]);
    let mut doc = Document::new("rest");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "home".into(), expr: "15 mm".into(), comment: String::new() }).unwrap();
    let cube = BodyId(add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"])), 0);
    let shelf = add(&mut doc, &mut h, bx("20", "20", "1", ["-10", "-5", "30"]));
    let joint = |offset: &str, min: &str, rest: &str, contact: bool| FeatureKind::Joint {
        moving: cube,
        on_moving: point(),
        target: point(),
        kind: JointKind::Cylindrical,
        angle: String::new(),
        offset: offset.into(),
        slide: Default::default(),
        tilt: String::new(),
        flip: true,
        limits: JointLimits { contact, offset: [min.into(), String::new()], rest: ["90 deg".into(), rest.into()], ..Default::default() },
        link: None,
        as_built: false,
        along: None,
    };
    let j = add(&mut doc, &mut h, joint("", "", "home", false));
    let mut eng = engine();
    let mut at = |doc: &Document| {
        let sc = eng.recompute(doc);
        let b = solid(&sc, cube);
        (b.bbox_min, sc.status[&j].clone())
    };
    // a quarter turn about z puts the cube on the other side of x = 0, 15 up
    let (p, st) = at(&doc);
    assert!(p.distance(glam::DVec3::new(-10.0, 0.0, 15.0)) < 1e-9 && st.warnings.is_empty() && st.errors.is_empty(), "{p} {st:?}");
    // a value wins over the rest; a renamed parameter is followed; a saved file keeps it
    let mut set = |doc: &mut Document, k| h.apply(doc, &Command::EditFeature { id: j, kind: k }).unwrap();
    set(&mut doc, joint("3", "", "home", false));
    assert!((at(&doc).0.z - 3.0).abs() < 1e-9);
    set(&mut doc, joint("", "", "home", false));
    h.apply(&mut doc, &Command::RenameParam { from: "home".into(), to: "park".into() }).unwrap();
    h.apply(&mut doc, &Command::SetParam { name: "park".into(), expr: "12 mm".into(), comment: String::new() }).unwrap();
    let doc2: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(doc2, doc);
    assert!((at(&doc2).0.z - 12.0).abs() < 1e-9);
    // from 45, above the shelf, down to 0 it stops on top of it; without a rest it is not met
    let mut set = |doc: &mut Document, k| h.apply(doc, &Command::EditFeature { id: j, kind: k }).unwrap();
    set(&mut doc, joint("0", "", "45", true));
    let (p, st) = at(&doc);
    assert!(p.z >= 31.0 - 1e-6 && p.z < 31.0 + 2e-4 && st.warnings[0].contains("stopped by contact"), "{p} {st:?}");
    set(&mut doc, joint("0", "", "", true));
    assert!(at(&doc).0.z.abs() < 1e-9);
    // blank is the nearest limit; a rest outside the limits is refused
    set(&mut doc, joint("", "5", "", false));
    assert!((at(&doc).0.z - 5.0).abs() < 1e-9);
    set(&mut doc, joint("", "5", "2", false));
    assert!(at(&doc).1.errors.iter().any(|e| e.contains("rest offset is outside")));
    let _ = shelf;
}

/// A joint as built leaves the body where it was made and moves it from there.
#[test]
fn joints_as_built_start_where_things_are() {
    use glam::DVec3;
    let (mut doc, mut h) = (Document::new("hinge"), History::new());
    // an arm with a pin hole near one end, over a plate
    let arm = BodyId(add(&mut doc, &mut h, bx("40", "10", "4", ["10", "0", "6"])), 0);
    add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "2".into(), height: "4".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["15".into(), "5".into(), "6".into()], op: BodyOp::Cut, targets: vec![arm] });
    let plate = BodyId(add(&mut doc, &mut h, bx("60", "60", "5", ["0", "-25", "0"])), 0);
    let mut eng = engine();
    let sc = eng.recompute(&doc);
    let b = sc.body(arm).unwrap();
    let rim = b.mesh.edges.iter().zip(&b.edge_names).find(|((_, p), _)| p.iter().all(|p| (p[2] - 10.0).abs() < 1e-4 && ((p[0] - 15.0).hypot(p[1] - 5.0) - 2.0).abs() < 1e-3)).map(|(_, n)| n.clone()).unwrap();
    let c0 = solid(&sc, arm).centroid;
    let joint = |target: JointOrigin, kind, angle: &str, offset: &str, flip, limits| FeatureKind::Joint {
        moving: arm,
        on_moving: JointOrigin::Point(["7".into(), "8".into(), "9".into()]),
        target,
        kind,
        angle: angle.into(),
        offset: offset.into(),
        slide: Default::default(),
        tilt: String::new(),
        flip,
        limits,
        link: None,
        as_built: true,
        along: None,
    };
    let hole = || JointOrigin::Circle(EdgeRef { body: arm, name: rim.clone(), hint: None });
    let side = || JointOrigin::Face(FaceRef { body: plate, name: format!("{}:+x", plate.0), hint: None });
    let j = add(&mut doc, &mut h, joint(hole(), JointKind::Revolute, "", "", false, Default::default()));
    let mut place = |doc: &Document| {
        let sc = eng.recompute(doc);
        assert_eq!(sc.errors(), 0, "{:?}", sc.status);
        let m = solid(&sc, arm);
        assert!((m.volume - (1600.0 - PI * 16.0)).abs() < 1e-6);
        (m.centroid, sc.joints[&j])
    };
    let near = |a: DVec3, b: DVec3| assert!(a.distance(b) < 1e-9, "{a} {b}");
    let (c, (o, z)) = place(&doc);
    near(c, c0);
    near(o, DVec3::new(15.0, 5.0, 10.0));
    near(z, DVec3::Z);
    let rest = |r: &str| JointLimits { rest: [r.into(), String::new()], ..Default::default() };
    let mut to = |doc: &mut Document, k| h.apply(doc, &Command::EditFeature { id: j, kind: k }).unwrap();
    let long = c0.x - 15.0;
    // a quarter turn about its own hole, the other way flipped, and the same from a rest angle
    to(&mut doc, joint(hole(), JointKind::Revolute, "90 deg", "", false, Default::default()));
    near(place(&doc).0, DVec3::new(15.0, 5.0 + long, c0.z));
    to(&mut doc, joint(hole(), JointKind::Revolute, "90 deg", "", true, Default::default()));
    let (c, (_, z)) = place(&doc);
    near(c, DVec3::new(15.0, 5.0 - long, c0.z));
    near(z, -DVec3::Z);
    to(&mut doc, joint(hole(), JointKind::Revolute, "", "", false, rest("90 deg")));
    near(place(&doc).0, DVec3::new(15.0, 5.0 + long, c0.z));
    // sliding square to a face of the other body, 12 of the 30 asked for
    let held = JointLimits { offset: [String::new(), "12".into()], ..Default::default() };
    to(&mut doc, joint(side(), JointKind::Slider, "", "30", false, held));
    near(place(&doc).0, c0 + DVec3::X * 12.0);
}

/// A pin in a slot turns and slides along it, as far as its limits let it.
#[test]
fn a_pin_slides_along_its_slot() {
    use glam::DVec3;
    let (mut doc, mut h) = (Document::new("slot"), History::new());
    let plate = BodyId(add(&mut doc, &mut h, bx("60", "60", "5", ["0", "0", "0"])), 0);
    let arm = BodyId(add(&mut doc, &mut h, bx("20", "4", "4", ["0", "-2", "100"])), 0);
    let mut eng = engine();
    let sc = eng.recompute(&doc);
    let edge = |from: [f32; 3], to: [f32; 3]| {
        let b = sc.body(plate).unwrap();
        let at = |p: &[f32; 3], q: [f32; 3]| (0..3).all(|i| (p[i] - q[i]).abs() < 1e-4);
        let n = b.mesh.edges.iter().zip(&b.edge_names).find(|((_, p), _)| { let (a, z) = (&p[0], &p[p.len() - 1]); (at(a, from) && at(z, to)) || (at(a, to) && at(z, from)) }).unwrap().1.clone();
        Some(EdgeRef { body: plate, name: n, hint: None })
    };
    let (up_y, up_z) = (edge([60.0, 0.0, 5.0], [60.0, 60.0, 5.0]), edge([60.0, 0.0, 0.0], [60.0, 0.0, 5.0]));
    let joint = |angle: &str, offset: &str, along: Option<EdgeRef>, as_built, flip| FeatureKind::Joint {
        moving: arm,
        on_moving: JointOrigin::Point(["0".into(), "0".into(), "100".into()]),
        target: JointOrigin::Point(["10".into(), "20".into(), "5".into()]),
        kind: JointKind::PinSlot,
        angle: angle.into(),
        offset: offset.into(),
        slide: Default::default(),
        tilt: String::new(),
        flip,
        limits: JointLimits { offset: ["0".into(), "30".into()], ..Default::default() },
        link: None,
        as_built,
        along,
    };
    let j = add(&mut doc, &mut h, joint("", "", None, false, true));
    let c0 = DVec3::new(10.0, 0.0, 102.0);
    for (k, want, warns) in [
        // the arm's middle is 10 along it and 2 up: along x, along y, turned and slid, held
        (joint("", "7", None, false, true), DVec3::new(27.0, 20.0, 7.0), 0),
        (joint("", "7", up_y.clone(), false, true), DVec3::new(20.0, 27.0, 7.0), 0),
        (joint("90 deg", "7", up_y.clone(), false, true), DVec3::new(10.0, 37.0, 7.0), 0),
        (joint("", "50", up_y.clone(), false, true), DVec3::new(20.0, 50.0, 7.0), 1),
        // from where it is: the slot, and the other way along it
        (joint("", "7", up_y.clone(), true, false), c0 + DVec3::Y * 7.0, 0),
        (joint("", "7", up_y.clone(), true, true), c0 - DVec3::Y * 7.0, 0),
    ] {
        h.apply(&mut doc, &Command::EditFeature { id: j, kind: k }).unwrap();
        let sc = eng.recompute(&doc);
        assert_eq!(sc.errors(), 0, "{:?}", sc.status);
        assert_eq!(sc.status[&j].warnings.len(), warns, "{:?}", sc.status[&j]);
        let c = solid(&sc, arm).centroid;
        assert!(c.distance(want) < 1e-9, "{c} {want}");
    }
    h.apply(&mut doc, &Command::EditFeature { id: j, kind: joint("", "7", up_z, false, true) }).unwrap();
    assert!(eng.recompute(&doc).status[&j].errors[0].contains("across it"));
}

/// Joints that drive others: a gear pair, a rack, and a driver stopped short by its limit.
#[test]
fn linked_joints_move_together() {
    use construct_model::{JointLink, JointMotion::{self, Angle, Offset}};
    let point = || JointOrigin::Point(["0".into(), "0".into(), "0".into()]);
    let joint = |moving: BodyId, angle: &str, limits: JointLimits, link: Option<JointLink>| FeatureKind::Joint {
        moving,
        on_moving: point(),
        target: point(),
        kind: JointKind::Cylindrical,
        angle: angle.into(),
        offset: String::new(),
        slide: Default::default(),
        tilt: String::new(),
        flip: true,
        limits,
        link,
        as_built: false,
        along: None,
    };
    let link = |joint: FeatureId, of: JointMotion, moves: &str, motion: JointMotion, by: &str| Some(JointLink { joint, of, moves: moves.into(), motion, by: by.into() });
    let (mut doc, mut h) = (Document::new("links"), History::new());
    h.apply(&mut doc, &Command::SetParam { name: "ratio".into(), expr: "-180 deg".into(), comment: String::new() }).unwrap();
    // three arms along x, one above another
    let arms: Vec<BodyId> = ["0", "10", "20"].iter().map(|z| BodyId(add(&mut doc, &mut h, bx("40", "4", "5", ["0", "-2", z])), 0)).collect();
    let rest = |r: &str| JointLimits { rest: [r.into(), String::new()], ..Default::default() };
    let drive = add(&mut doc, &mut h, joint(arms[0], "90 deg", rest("30 deg"), None));
    let gear = add(&mut doc, &mut h, joint(arms[1], "10 deg", Default::default(), link(drive, Angle, "360 deg", Angle, "ratio")));
    let rack = add(&mut doc, &mut h, joint(arms[2], "", Default::default(), link(gear, Angle, "360 deg", Offset, "36 mm")));
    let mut eng = engine();
    let mut pose = |doc: &Document| {
        let sc = eng.recompute(doc);
        assert_eq!(sc.errors(), 0, "{:?}", sc.status);
        arms.iter().map(|b| { let c = solid(&sc, *b).centroid; [c.y.atan2(c.x).to_degrees(), c.z] }).collect::<Vec<_>>()
    };
    let near = |got: Vec<[f64; 2]>, want: [[f64; 2]; 3]| assert!(got.iter().zip(&want).all(|(a, b)| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9), "{got:?} {want:?}");
    // the driver is 60 from its rest: the gear turns 30 back from its 10, and its -20 in all
    // moves the rack 2 down
    near(pose(&doc), [[90.0, 2.5], [-20.0, 12.5], [0.0, 20.5]]);
    // at rest nothing is pushed but by the gear's own 10
    h.apply(&mut doc, &Command::EditFeature { id: drive, kind: joint(arms[0], "", rest("30 deg"), None) }).unwrap();
    near(pose(&doc), [[30.0, 2.5], [10.0, 12.5], [0.0, 23.5]]);
    // held at 50 by a limit, the others follow where it is, not what was asked; names follow too
    h.apply(&mut doc, &Command::EditFeature { id: drive, kind: joint(arms[0], "90 deg", JointLimits { angle: [String::new(), "50 deg".into()], ..rest("30 deg") }, None) }).unwrap();
    h.apply(&mut doc, &Command::RenameParam { from: "ratio".into(), to: "back".into() }).unwrap();
    let doc: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    near(pose(&doc), [[50.0, 2.5], [0.0, 12.5], [0.0, 22.5]]);
    // not to itself or a later joint, not while it is missing, and not by nothing
    let mut d = doc.clone();
    for to in [gear, rack] {
        assert!(h.apply(&mut d, &Command::EditFeature { id: gear, kind: joint(arms[1], "", Default::default(), link(to, Angle, "1 deg", Angle, "1 deg")) }).is_err());
    }
    assert!(h.apply(&mut d, &Command::DeleteFeatures { ids: vec![drive], cascade: false }).is_err());
    h.apply(&mut d, &Command::EditFeature { id: gear, kind: joint(arms[1], "", Default::default(), link(drive, Angle, "0 deg", Angle, "1 deg")) }).unwrap();
    assert!(eng.recompute(&d).status[&gear].errors[0].contains("needs an amount"));
}

#[test]
fn measuring_is_exact() {
    use construct_model::measure::{Pick, Size};
    let mut doc = Document::new("measure");
    let mut h = History::new();
    let prim = |kind, at: [&str; 3], op, targets| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets };
    let cyl = |r: &str| PrimitiveKind::Cylinder { radius: r.into(), height: "20".into() };
    let a = BodyId(add(&mut doc, &mut h, bx("60", "40", "20", ["0", "0", "0"])), 0);
    let h1 = add(&mut doc, &mut h, prim(cyl("5"), ["15", "20", "0"], BodyOp::Cut, vec![a]));
    let h2 = add(&mut doc, &mut h, prim(cyl("3"), ["45", "20", "0"], BodyOp::Cut, vec![a]));
    let b = BodyId(add(&mut doc, &mut h, bx("10", "10", "10", ["63", "44", "20"])), 0);
    let mut e = engine();
    let sc = e.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let face = |b: BodyId, n: String| Pick::Face(FaceRef { body: b, name: n, hint: None });
    let edge = |b: BodyId, n: String| EdgeRef { body: b, name: n, hint: None };
    // the faces' names come from the scene, so a wrong guess fails here
    let names = &sc.body(a).unwrap().face_names;
    let wall = |f: FeatureId| names.iter().find(|n| n.starts_with(&format!("{f}:side"))).unwrap_or_else(|| panic!("{names:?}")).clone();
    let m = e.measure(&[face(a, wall(h1)), face(a, wall(h2))]).unwrap();
    let Size::Face(f) = &m.sizes[0] else { panic!() };
    assert!((f.axis.unwrap().2 - 5.0).abs() < 1e-9);
    // hole to hole: 30 between axes, 22 between the nearest walls
    assert!((m.axes.unwrap() - 30.0).abs() < 1e-9 && (m.gap.unwrap().0 - 22.0).abs() < 1e-6, "{m:?}");
    // a hole is one thing, whichever half of it is picked: below h1, 12 between centres
    let h3 = add(&mut doc, &mut h, prim(cyl("2"), ["15", "8", "0"], BodyOp::Cut, vec![a]));
    let sc = e.recompute(&doc);
    assert_eq!(sc.errors(), 0);
    let body = sc.body(a).unwrap();
    let walls = |f: FeatureId| body.face_names.iter().filter(|n| n.starts_with(&format!("{f}:side"))).cloned().collect::<Vec<_>>();
    let rims = |f: FeatureId| body.edge_names.iter().filter(|n| n.contains(&format!("{f}:side")) && n.contains("+z")).cloned().collect::<Vec<_>>();
    assert!(!walls(h1).is_empty() && !rims(h1).is_empty());
    for x in walls(h1) {
        for y in walls(h3) {
            let m = e.measure(&[face(a, x.clone()), face(a, y)]).unwrap();
            let Size::Face(f) = &m.sizes[0] else { panic!() };
            assert!((m.gap.unwrap().0 - 5.0).abs() < 1e-6 && (f.area - 200.0 * PI).abs() < 1e-6, "{m:?}");
        }
    }
    for x in rims(h1) {
        for y in rims(h3) {
            let m = e.measure(&[Pick::Edge(edge(a, x.clone())), Pick::Edge(edge(a, y))]).unwrap();
            let Size::Edge(i) = &m.sizes[0] else { panic!() };
            assert!((m.gap.unwrap().0 - 5.0).abs() < 1e-6 && (i.length - 10.0 * PI).abs() < 1e-9 && (m.centres.unwrap() - 12.0).abs() < 1e-9, "{m:?}");
        }
    }
    // a flat face against another and against itself turned
    let side = |n: &str| face(a, format!("{}:{n}", a.0));
    let m = e.measure(&[side("-x"), side("+x")]).unwrap();
    assert!((m.gap.unwrap().0 - 60.0).abs() < 1e-9 && m.angle.unwrap().abs() < 1e-9);
    let m = e.measure(&[side("-x"), side("+z")]).unwrap();
    assert!(m.gap.unwrap().0 < 1e-9 && (m.angle.unwrap() - 90.0).abs() < 1e-9);
    // an edge and a face, and the corner to corner diagonal between two bodies
    let top = edge(a, format!("{0}:+x&{0}:+z", a.0));
    let m = e.measure(&[Pick::Edge(top.clone()), side("-z")]).unwrap();
    let Size::Edge(i) = &m.sizes[0] else { panic!() };
    assert!((i.length - 40.0).abs() < 1e-9 && (m.gap.unwrap().0 - 20.0).abs() < 1e-9 && m.angle.unwrap().abs() < 1e-9);
    let low = edge(b, format!("{0}:-x&{0}:-z", b.0));
    let m = e.measure(&[Pick::Corner(top, glam::DVec3::new(60.0, 39.0, 20.0)), Pick::Corner(low, glam::DVec3::new(63.0, 45.0, 20.0))]).unwrap();
    assert!((m.gap.unwrap().0 - 5.0).abs() < 1e-9, "{m:?}");
    assert!(m.centres.is_none());
    let m = e.measure(&[Pick::Body(a), Pick::Body(b)]).unwrap();
    assert!((m.gap.unwrap().0 - 5.0).abs() < 1e-9, "{m:?}");
    // what is not there says so
    assert!(e.measure(&[side("nowhere")]).unwrap_err().contains("gone"));
    assert!(e.measure(&[Pick::Body(BodyId(FeatureId(99), 0))]).is_err() && e.measure(&[]).is_err());
}

#[test]
fn bosses_with_draft_ribs_and_holes() {
    let mut doc = Document::new("boss");
    let mut h = History::new();
    let b = add(&mut doc, &mut h, bx("80", "40", "5", ["0", "0", "0"]));
    let body = BodyId(b, 0);
    let mut s = Sketch2d::default();
    let p1 = s.add_point(20.0, 20.0);
    s.add_point(60.0, 20.0);
    let top = sketch_on(&mut doc, &mut h, PlaneRef::Face(FaceRef { body, name: format!("{b}:+z"), hint: None }), s);
    h.apply(&mut doc, &Command::SetParam { name: "tall".into(), expr: "20 mm".into(), comment: String::new() }).unwrap();
    let plain = Boss { diameter: "10".into(), height: "tall".into(), draft: String::new(), hole: None, ribs: None };
    let hole = |d: &str, depth: &str| Some(BossHole { diameter: d.into(), depth: depth.into() });
    let ribs = |n: &str, t: &str, l: &str, up: &str| Some(BossRibs { count: n.into(), thickness: t.into(), length: l.into(), height: up.into() });
    let mut eng = engine();
    let mut run = |points: Vec<u32>, shape: &Boss, sketch: FeatureId, flip: bool| {
        let mut d = doc.clone();
        let f = add(&mut d, &mut History::new(), FeatureKind::Boss { sketch, points, body, shape: shape.clone(), flip });
        let s = eng.recompute(&d);
        match s.errors() {
            0 => Ok(solid(&s, body).volume - 16000.0),
            _ => Err(s.status[&f].errors.join("; ")),
        }
    };
    let near = |v: Result<f64, String>, exact: f64| assert!((v.clone().unwrap() - exact).abs() < 1e-5, "{v:?} vs {exact}");
    let post = PI * 25.0 * 20.0;
    near(run(vec![p1], &plain, top, false), post);
    // with no points picked, one at each
    near(run(vec![], &plain, top, false), 2.0 * post);
    // a hole down to the part, part of the way, and on through the 5 mm plate
    for (depth, deep) in [("", 20.0), ("12", 12.0), ("25", 25.0)] {
        near(run(vec![p1], &Boss { hole: hole("4", depth), ..plain.clone() }, top, false), post - PI * 4.0 * deep);
    }
    // leaning 2 degrees: a cone frustum, 10 across at the top
    let foot = 5.0 + 20.0 * 2f64.to_radians().tan();
    near(run(vec![p1], &Boss { draft: "2 deg".into(), ..plain.clone() }, top, false), PI * 20.0 / 3.0 * (25.0 + 5.0 * foot + foot * foot));
    // a rib 2 thick from 6 mm out at the foot to 15 mm up: past the post it is the slope
    // 2.5 (11 - x) from the post's side s(y) = sqrt(25 - y^2) to 11, so 1.25 (11 - s)^2
    // summed over y from -1 to 1
    let across = 24f64.sqrt() + 25.0 * 0.2f64.asin();
    let rib = 1.25 * (2.0 * 121.0 - 22.0 * across + 50.0 - 2.0 / 3.0);
    for n in [1, 2, 3, 4] {
        near(run(vec![p1], &Boss { ribs: ribs(&n.to_string(), "2", "6", "15"), ..plain.clone() }, top, false), post + n as f64 * rib);
    }
    let all = Boss { hole: hole("4", "25"), ribs: ribs("4", "2", "6", "15"), ..plain.clone() };
    near(run(vec![], &all, top, false), 2.0 * (post + 4.0 * rib - PI * 4.0 * 25.0));
    // with draft the ribs still leave a sound solid
    assert!(run(vec![], &Boss { draft: "1 deg".into(), ..all.clone() }, top, false).unwrap() > 2.0 * post);

    // sizes that cannot be are refused
    for (bad, why) in [
        (Boss { diameter: "0".into(), ..plain.clone() }, "above zero"),
        (Boss { draft: "45 deg".into(), ..plain.clone() }, "less than 45"),
        (Boss { draft: "-1 deg".into(), ..plain.clone() }, "less than 45"),
        (Boss { hole: hole("10", ""), ..plain.clone() }, "as wide as the boss"),
        (Boss { ribs: ribs("4", "2", "6", "20"), ..plain.clone() }, "below the top"),
        (Boss { ribs: ribs("12", "3", "6", "15"), ..plain.clone() }, "too thick or too many"),
        (Boss { ribs: ribs("0", "2", "6", "15"), ..plain.clone() }, "count must be"),
    ] {
        let e = run(vec![p1], &bad, top, false).unwrap_err();
        assert!(e.contains(why), "{e} / {why}");
    }
    // one that would hang in the air
    let mut s = Sketch2d::default();
    s.add_point(20.0, 20.0);
    s.add_point(120.0, 20.0);
    let mut away = doc.clone();
    let ground = sketch_on(&mut away, &mut h, PlaneRef::Origin(OriginPlane::XY), s);
    let mut place = |points: Vec<u32>| {
        let mut d = away.clone();
        let f = add(&mut d, &mut History::new(), FeatureKind::Boss { sketch: ground, points, body, shape: plain.clone(), flip: true });
        let s = eng.recompute(&d);
        (s.status[&f].errors.join("; "), solid(&s, body).volume - 16000.0)
    };
    let (e, v) = place(vec![]);
    assert!(e.contains("does not stand on the body") && v.abs() < 1e-6, "{e} {v}");
    // under the plate, growing down
    let only = away.features.last().map(|f| if let FeatureKind::Sketch { sketch, .. } = &f.kind { sketch.points[0].id } else { 0 }).unwrap();
    let (e, v) = place(vec![only]);
    assert!(e.is_empty() && (v - post).abs() < 1e-5, "{e} {v}");

    // renaming a parameter reaches into it, and it survives being written down
    let f = add(&mut doc, &mut h, FeatureKind::Boss { sketch: top, points: vec![], body, shape: all, flip: false });
    h.apply(&mut doc, &Command::RenameParam { from: "tall".into(), to: "post_height".into() }).unwrap();
    let kind = &doc.feature(f).unwrap().kind;
    assert!(matches!(kind, FeatureKind::Boss { shape, .. } if shape.height == "post_height"));
    let text = serde_json::to_string(kind).unwrap();
    assert_eq!(&serde_json::from_str::<FeatureKind>(&text).unwrap(), kind);
}

#[test]
fn lips_and_the_grooves_they_go_into() {
    let mut doc = Document::new("lip");
    let mut h = History::new();
    let prim = |kind: PrimitiveKind, at: [&str; 3], cut: Option<BodyId>| FeatureKind::Primitive {
        kind,
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: at.map(String::from),
        op: if cut.is_some() { BodyOp::Cut } else { BodyOp::NewBody },
        targets: cut.into_iter().collect(),
    };
    let cuboid = |x: &str, y: &str, z: &str| PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() };
    // two halves of a case with walls 4 thick, one on the other at z = 20
    let mut half = |doc: &mut Document, z: &str, room: &str| {
        let b = BodyId(add(doc, &mut h, prim(cuboid("60", "40", "20"), ["0", "0", z], None)), 0);
        add(doc, &mut h, prim(cuboid("52", "32", "16"), ["4", "4", room], Some(b)));
        b
    };
    let (low, high) = (half(&mut doc, "0", "4"), half(&mut doc, "20", "20"));
    // a round cup standing apart
    let round = |r: &str, h: &str| PrimitiveKind::Cylinder { radius: r.into(), height: h.into() };
    let cup = BodyId(add(&mut doc, &mut h, prim(round("20", "10"), ["200", "0", "0"], None)), 0);
    add(&mut doc, &mut h, prim(round("16", "8"), ["200", "0", "2"], Some(cup)));
    // a block with two openings 3 apart
    let twin = BodyId(add(&mut doc, &mut h, prim(cuboid("43", "30", "10"), ["300", "0", "0"], None)), 0);
    for x in ["310", "323"] {
        add(&mut doc, &mut h, prim(cuboid("10", "10", "10"), [x, "10", "0"], Some(twin)));
    }
    let face = |b: BodyId, n: &str| FaceRef { body: b, name: format!("{}:{n}", b.0), hint: None };
    let lip = |f: FaceRef, outside: bool, groove: bool, w: &str, mate: Option<BodyId>| FeatureKind::Lip { face: f, outside, groove, width: w.into(), height: "2".into(), gap: "0.1".into(), mate };
    let mut eng = engine();
    let was = eng.recompute(&doc);
    assert_eq!(was.errors(), 0, "{:?}", was.status);
    let mut run = |kind: FeatureKind| {
        let mut d = doc.clone();
        let f = add(&mut d, &mut History::new(), kind);
        let s = eng.recompute(&d);
        let more = |b: BodyId| solid(&s, b).volume - solid(&was, b).volume;
        (s.status[&f].errors.join("; "), s.status[&f].warnings.join("; "), [low, high, cup, twin].map(more))
    };
    let mut good = |kind: FeatureKind, exact: [f64; 4]| {
        let what = format!("{kind:?}");
        let (e, w, v) = run(kind);
        assert!(e.is_empty() && w.is_empty(), "{e} {w} {what}");
        assert!(v.iter().zip(exact).all(|(a, b)| (a - b).abs() < 1e-5), "{v:?} vs {exact:?}");
    };
    // the rim itself can be extruded, though the middle of it lies in the opening
    let wall = |f: FaceRef| FeatureKind::Extrude { sketch: FeatureId(0), profiles: vec![], extent: Extent::Distance("5".into()), op: BodyOp::Join, targets: vec![], taper: String::new(), faces: vec![f], wall: None };
    good(wall(face(cup, "top")), [0.0, 0.0, PI * 144.0 * 5.0, 0.0]);
    good(wall(face(twin, "+z")), [0.0, 0.0, 0.0, (43.0 * 30.0 - 200.0) * 5.0]);
    // along the 52 x 32 opening: a lip 1.5 wide and 2 high, a groove 0.1 more each way
    let (raised, cut) = ((55.0 * 35.0 - 52.0 * 32.0) * 2.0, (55.2 * 35.2 - 52.0 * 32.0) * 2.1);
    good(lip(face(low, "+z"), false, false, "1.5", None), [raised, 0.0, 0.0, 0.0]);
    good(lip(face(low, "+z"), false, false, "1.5", Some(high)), [raised, -cut, 0.0, 0.0]);
    // the groove cut into a rim by itself, also one that faces down
    good(lip(face(low, "+z"), false, true, "1.5", None), [-cut, 0.0, 0.0, 0.0]);
    good(lip(face(high, "-z"), false, true, "1.5", None), [0.0, -cut, 0.0, 0.0]);
    // along the outside edge
    let (raised, cut) = ((2400.0 - 57.0 * 37.0) * 2.0, (2400.0 - 56.8 * 36.8) * 2.1);
    good(lip(face(low, "+z"), true, false, "1.5", Some(high)), [raised, -cut, 0.0, 0.0]);
    good(lip(face(cup, "top"), false, false, "1", None), [0.0, 0.0, PI * (17.0 * 17.0 - 256.0) * 2.0, 0.0]);
    good(lip(face(cup, "top"), true, false, "1", None), [0.0, 0.0, PI * (400.0 - 361.0) * 2.0, 0.0]);
    // round both openings
    good(lip(face(twin, "+z"), false, false, "1", None), [0.0, 0.0, 0.0, 2.0 * 44.0 * 2.0]);

    for (kind, why) in [
        (lip(face(low, "+z"), false, false, "4", None), "as wide as the rim"),
        (lip(face(low, "+z"), true, false, "4", None), "as wide as the rim"),
        (lip(face(low, "+z"), false, false, "3.95", Some(high)), "as wide as the rim"),
        (lip(face(cup, "top"), false, false, "5", None), "as wide as the rim"),
        (lip(face(twin, "+z"), false, false, "1.5", None), "as wide as the rim"),
        (lip(face(twin, "+z"), true, false, "11", None), "as wide as the rim"),
        (lip(face(low, "-z"), false, false, "1", None), "no opening"),
        (lip(face(low, "+z"), false, false, "0", None), "above zero"),
        (lip(face(low, "+z"), false, false, "1", Some(cup)), "does not sit on this rim"),
        (lip(face(low, "+z"), false, false, "1", Some(low)), "another body"),
        (lip(face(low, "+z"), false, true, "1", Some(high)), "both halves at once"),
        (lip(face(cup, "side"), false, false, "1", None), "curved"),
    ] {
        let (e, _, v) = run(kind);
        assert!(e.contains(why) && v.iter().all(|v| v.abs() < 1e-9), "{e} / {why} {v:?}");
    }
    // a groove with too little wall above it is made, with a warning
    let mut thin = doc.clone();
    add(&mut thin, &mut History::new(), prim(cuboid("54.5", "34.5", "20"), ["2.75", "2.75", "20"], Some(high)));
    let f = add(&mut thin, &mut History::new(), lip(face(low, "+z"), false, false, "1.5", Some(high)));
    let s = eng.recompute(&thin);
    assert!(s.status[&f].errors.is_empty() && s.status[&f].warnings.iter().any(|w| w.contains("not all in material")), "{:?}", s.status[&f]);
}

#[test]
fn snap_hooks_and_the_room_they_catch_in() {
    let mut doc = Document::new("snap");
    let mut h = History::new();
    let base = BodyId(add(&mut doc, &mut h, bx("60", "40", "5", ["0", "0", "0"])), 0);
    // two blocks beside a hook at (30, 20): one the way x points, one the way y points
    let by_x = BodyId(add(&mut doc, &mut h, bx("10", "40", "20", ["31.3", "0", "10"])), 0);
    let by_y = BodyId(add(&mut doc, &mut h, bx("60", "10", "20", ["0", "21.3", "40"])), 0);
    let mut s = Sketch2d::default();
    let here = s.add_point(30.0, 20.0);
    s.add_point(10.0, 20.0);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Face(FaceRef { body: base, name: format!("{}:+z", base.0), hint: None }), s);
    let plain = Snap { width: "6".into(), thickness: "2".into(), length: "12".into(), hook: "1".into(), tip: "3".into(), catch: String::new(), turn: String::new(), gap: "0.2".into() };
    let snap = |points: Vec<u32>, shape: Snap, mate: Option<BodyId>| FeatureKind::Snap { sketch: sk, points, body: base, shape, flip: false, mate };
    let mut eng = engine();
    let was = eng.recompute(&doc);
    assert_eq!(was.errors(), 0, "{:?}", was.status);
    let mut run = |kind: FeatureKind| {
        let mut d = doc.clone();
        let f = add(&mut d, &mut History::new(), kind);
        let s = eng.recompute(&d);
        (s.status[&f].errors.join("; "), [base, by_x, by_y].map(|b| solid(&s, b).volume - solid(&was, b).volume))
    };
    let mut good = |kind: FeatureKind, exact: [f64; 3]| {
        let what = format!("{kind:?}");
        let (e, v) = run(kind);
        assert!(e.is_empty() && v.iter().zip(exact).all(|(a, b)| (a - b).abs() < 1e-6), "{e} {v:?} vs {exact:?} {what}");
    };
    // an arm 2 x 15 with a hook of 1 x 3 / 2, 6 wide
    let one = (30.0 + 1.5) * 6.0;
    good(snap(vec![here], plain.clone(), None), [one, 0.0, 0.0]);
    good(snap(vec![], plain.clone(), None), [2.0 * one, 0.0, 0.0]);
    // a side that catches at 45 degrees moves the point of the hook up by 1: the same volume
    good(snap(vec![here], Snap { catch: "45 deg".into(), ..plain.clone() }, None), [one, 0.0, 0.0]);
    // room in the block from its side at 31.3 to 0.2 past the hook at 32, 0.2 more on every side
    let room = 0.9 * 3.4 * 6.4;
    good(snap(vec![here], plain.clone(), Some(by_x)), [one, -room, 0.0]);
    // turned to y, on an arm long enough for the block that is higher up
    let long = Snap { length: "45".into(), turn: "90 deg".into(), ..plain.clone() };
    good(snap(vec![here], long, Some(by_y)), [(2.0 * 48.0 + 1.5) * 6.0, 0.0, -room]);

    for (kind, why) in [
        (snap(vec![here], Snap { hook: "0".into(), ..plain.clone() }, None), "above zero"),
        (snap(vec![here], Snap { catch: "100 deg".into(), ..plain.clone() }, None), "at most 90"),
        (snap(vec![here], Snap { catch: "18 deg".into(), ..plain.clone() }, None), "slopes past the tip"),
        (snap(vec![here], Snap { gap: "-1".into(), ..plain.clone() }, None), "zero or more"),
        (snap(vec![here], plain.clone(), Some(by_y)), "does not reach"),
        // the second hook is nowhere near the block
        (snap(vec![], plain.clone(), Some(by_x)), "does not reach"),
        (snap(vec![here], plain.clone(), Some(base)), "another body"),
    ] {
        let (e, v) = run(kind);
        assert!(e.contains(why) && v.iter().all(|v| v.abs() < 1e-9), "{e} / {why} {v:?}");
    }
    // but with its middle, a third of the way up the hook's corners, higher
    for (catch, point) in [("", 0.0), ("45 deg", 1.0)] {
        let mut d = doc.clone();
        add(&mut d, &mut History::new(), snap(vec![here], Snap { catch: catch.into(), ..plain.clone() }, None));
        let (now, before) = (solid(&eng.recompute(&d), base), solid(&was, base));
        let moment = now.centroid * now.volume - before.centroid * before.volume;
        let exact = 180.0 * glam::DVec3::new(30.0, 20.0, 12.5) + 9.0 * glam::DVec3::new(31.0 + 1.0 / 3.0, 20.0, 17.0 + (point + 3.0) / 3.0);
        assert!((moment - exact).length() < 1e-5, "{moment} vs {exact}");
    }
    // bent by 1 at 12 from its foot, an arm 2 thick strains by 3 x 2 x 1 / (2 x 144)
    let n = plain.sizes(|t, _| t.parse().map_err(|_| t.to_string())).unwrap();
    assert!((n.strain() - 6.0 / 288.0).abs() < 1e-12);
}

/// A rest: inside the wall's outline the material runs from the lower of the skin and the
/// landing to the higher of them; inside that, only the landing is left of the two.
#[test]
fn rests_across_flat_and_sloping_walls() {
    use construct_model::WallSide::{self, *};
    let line = |s: &mut Sketch2d, c: [[f64; 2]; 4]| {
        let p = c.map(|c| s.add_point(c[0], c[1]));
        for i in 0..4 {
            s.add_line(p[i], p[(i + 1) % 4]);
        }
    };
    let mut eng = engine();
    // a box 60 x 40 with walls and a roof 2 thick, the roof's top at 20 + slope (x - 30); the
    // profile 20 x 10 over its middle, `up` from z = 20
    let mut lean = |draft: &str, slope: f64, floor: bool, up: f64, offset: &str, thickness: &str, side: WallSide, profile: [f64; 4], flip: bool| {
        let mut doc = Document::new("rest");
        let mut h = History::new();
        let roof = |x: f64| 20.0 + slope * (x - 30.0);
        let b = add(&mut doc, &mut h, bx("60", "40", "60", ["0", "0", "0"]));
        let body = BodyId(b, 0);
        let cut = |doc: &mut Document, h: &mut History, c: [[f64; 2]; 4], half: &str, op: BodyOp| {
            let mut s = Sketch2d::default();
            line(&mut s, c);
            let plane = add(doc, h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XZ), offset: "-20".into() });
            let sketch = sketch_on(doc, h, PlaneRef::Construction(plane), s);
            add(doc, h, FeatureKind::Extrude { sketch, profiles: vec![], extent: Extent::Symmetric(half.into()), op, targets: vec![body], taper: String::new(), faces: vec![], wall: None });
        };
        cut(&mut doc, &mut h, [[-1.0, roof(-1.0)], [61.0, roof(61.0)], [61.0, 70.0], [-1.0, 70.0]], "100", BodyOp::Cut);
        let foot = if floor { 2.0 } else { -1.0 };
        cut(&mut doc, &mut h, [[2.0, foot], [58.0, foot], [58.0, roof(58.0) - 2.0], [2.0, roof(2.0) - 2.0]], "36", BodyOp::Cut);
        let s = eng.recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let before = solid(&s, body).volume;
        // seen from below when flipped: x stays, y turns round
        let mut s = Sketch2d::default();
        let [x0, y0, x1, y1] = profile;
        line(&mut s, [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
        let plane = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: format!("{}", 20.0 + up) });
        let sketch = sketch_on(&mut doc, &mut h, PlaneRef::Construction(plane), s);
        let f = add(&mut doc, &mut h, FeatureKind::Rest { sketch, profiles: vec![], body, thickness: thickness.into(), side, offset: offset.into(), flip, draft: draft.into() });
        let s = eng.recompute(&doc);
        match s.errors() {
            0 => Ok(solid(&s, body).volume - before),
            _ => Err(s.status[&f].errors.join("; ")),
        }
    };
    let p = [20.0, 15.0, 40.0, 25.0];
    // walls that lean out by 10 degrees: over a rest that is sunk, and under one that is raised
    for floor in [false, true] {
        let by = 10f64.to_radians().tan();
        let sum = |a: f64, b: f64, f: &dyn Fn(f64) -> f64| (0..1000).map(|i| f(a + (b - a) * (i as f64 + 0.5) / 1000.0)).sum::<f64>() * (b - a) / 1000.0;
        let ring = |z: f64| 136.0 + 16.0 * z * by;
        let clear = |z: f64| (20.0 + 2.0 * z * by) * (10.0 + 2.0 * z * by);
        for (up, flip, wall) in [(-6.0, false, 4.0), (5.0, false, 3.0), (-8.0, true, 4.0)] {
            let got = lean("10 deg", 0.0, floor && !flip, up, "", "2", Outside, p, flip);
            let want = 672.0 + sum(0.0, wall, &ring) - sum(wall, wall + 2.0, &clear);
            assert!((got.clone().unwrap() - want).abs() < 1e-4, "{up} {flip}: {got:?} for {want}");
        }
        assert!(lean("10 deg", 0.25, floor, 0.0, "", "2", Inside, p, false).is_ok());
    }
    assert!(lean("70 deg", 0.0, true, -6.0, "", "2", Outside, p, false).unwrap_err().contains("0 to 60"));
    let mut run = |slope: f64, floor: bool, up: f64, offset: &str, thickness: &str, side: WallSide, profile: [f64; 4], flip: bool| lean("", slope, floor, up, offset, thickness, side, profile, flip);
    // what it should add: strips along x, summed by the midpoint rule
    let exact = |slope: f64, top: f64, t: f64, out: f64| {
        let (x0, x1, w) = (20.0 - out, 40.0 + out, 10.0 + 2.0 * out);
        let n = 400_000;
        let dx = (x1 - x0) / n as f64;
        (0..n).map(|i| {
            let x = x0 + (i as f64 + 0.5) * dx;
            let skin = slope * (x - 30.0);
            let round = top.max(skin) - (top - t).min(skin - 2.0) - 2.0;
            let inside = t - 2.0;
            let end = x < x0 + t || x > x1 - t;
            dx * if end { w * round } else { 2.0 * t * round + (w - 2.0 * t) * inside }
        }).sum::<f64>()
    };
    let near = |got: Result<f64, String>, want: f64| assert!((got.clone().unwrap() - want).abs() < 1e-2, "{got:?} vs {want}");
    for floor in [false, true] {
        // a landing 5 above a flat roof: 24 x 14 x 2, walls 3 up from the roof, 20 x 10 x 2 opened
        near(run(0.0, floor, 5.0, "", "2", Outside, p, false), 336.0 * 2.0 + 136.0 * 3.0 - 400.0);
        // sunk 6 below: the walls hang from the roof
        near(run(0.0, floor, -6.0, "", "2", Outside, p, false), 400.0 + 136.0 * 6.0 - 400.0);
        // across a slope: partly above the skin, partly below it
        for (side, out) in [(Inside, 0.0), (Outside, 2.0), (Centre, 1.0)] {
            near(run(0.25, floor, 0.0, "", "2", side, p, false), exact(0.25, 0.0, 2.0, out));
        }
        near(run(0.25, floor, 0.0, "1.5", "3", Inside, p, false), exact(0.25, 1.5, 3.0, 0.0));
    }
    // seen from below, the outside is under the roof: the landing's lower face is at the sketch
    near(run(0.0, false, -8.0, "", "2", Outside, p, true), 336.0 * 2.0 + 136.0 * 4.0 - 400.0);

    // what cannot be is refused
    for (got, why) in [
        (run(0.0, true, 5.0, "", "0", Outside, p, false), "above zero"),
        (run(0.0, true, 5.0, "", "6", Inside, p, false), "too thick"),
        (run(0.0, true, 5.0, "", "2", Outside, [50.0, 15.0, 70.0, 25.0], false), "all the way round"),
        (run(0.0, true, 5.0, "", "2", Outside, [100.0, 15.0, 120.0, 25.0], false), "all the way round"),
        (run(0.0, true, -40.0, "", "2", Outside, p, false), "beyond the next wall"),
    ] {
        assert!(got.as_ref().is_err_and(|e| e.contains(why)), "{got:?} without {why:?}");
    }
}

/// The same on a curved wall, with a straight and with a round profile, and what comes after it.
#[test]
fn rests_on_a_tube() {
    let mut doc = Document::new("tube");
    let mut h = History::new();
    // a tube along y, 40 across and 2 thick
    let cyl = |r: &str, long: &str, y: &str, op, targets| FeatureKind::Primitive {
        kind: PrimitiveKind::Cylinder { radius: r.into(), height: long.into() },
        plane: PlaneRef::Origin(OriginPlane::XZ),
        origin: ["0".into(), "0".into(), y.into()],
        op,
        targets,
    };
    let b = add(&mut doc, &mut h, cyl("20", "60", "-30", BodyOp::NewBody, vec![]));
    let body = BodyId(b, 0);
    add(&mut doc, &mut h, cyl("18", "80", "-40", BodyOp::Cut, vec![body]));
    let plane = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "18.5".into() });
    let mut eng = engine();
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let before = solid(&s, body).volume;
    assert!((before - PI * 76.0 * 60.0).abs() < 1e-6);
    let skin = |x: f64| ((400.0 - x * x).sqrt(), (324.0 - x * x).sqrt());
    // what a place under the wall, and one within it, adds: the landing is 16.5 to 18.5
    let round = |x: f64| { let (o, i) = skin(x); o.max(18.5) - i.min(16.5) - (o - i) };
    let inside = |x: f64| { let (o, i) = skin(x); 2.0 - (o - i) };

    let mut square = Sketch2d::default();
    square.add_rectangle([-8.0, -5.0], [8.0, 5.0]);
    let mut circle = Sketch2d::default();
    circle.add_circle([1.0, 0.0], 7.0);
    let n = 2000;
    let straight: f64 = (0..n * 10).map(|i| {
        let x = -8.0 + (i as f64 + 0.5) * 16.0 / (n * 10) as f64;
        (if x.abs() > 6.0 { 10.0 * round(x) } else { 4.0 * round(x) + 6.0 * inside(x) }) * 16.0 / (n * 10) as f64
    }).sum();
    let ring = |r0: f64, r1: f64, f: &dyn Fn(f64) -> f64| -> f64 {
        let (dr, da) = ((r1 - r0) / n as f64, 2.0 * PI / n as f64);
        (0..n).flat_map(|i| (0..n).map(move |j| (i, j))).map(|(i, j)| {
            let r = r0 + (i as f64 + 0.5) * dr;
            f(1.0 + r * ((j as f64 + 0.5) * da).cos()) * r * dr * da
        }).sum()
    };
    let bent = ring(0.0, 5.0, &inside) + ring(5.0, 7.0, &round);
    for (s, want) in [(square, straight), (circle, bent)] {
        let mut d = doc.clone();
        let mut h = History::new();
        let sketch = sketch_on(&mut d, &mut h, PlaneRef::Construction(plane), s);
        add(&mut d, &mut h, FeatureKind::Rest { sketch, profiles: vec![], body, thickness: "2".into(), side: WallSide::Inside, offset: String::new(), flip: false, draft: String::new() });
        let s = eng.recompute(&d);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let got = solid(&s, body).volume - before;
        assert!((got - want).abs() < 1e-2, "{got} vs {want}");
        // the landing is a flat face that can be picked: a hole through it takes 2 mm of depth
        let top = &s.body(body).unwrap().face_names;
        let mut p = Sketch2d::default();
        p.add_point(0.0, 0.0);
        let at = sketch_on(&mut d, &mut h, PlaneRef::Construction(plane), p);
        add(&mut d, &mut h, FeatureKind::Hole { sketch: at, place: None, points: vec![], kind: HoleKind::Simple, diameter: "3".into(), depth: HoleDepth::Distance("5".into()), tip_angle: String::new(), targets: vec![body], thread: String::new() });
        assert!(top.iter().collect::<std::collections::BTreeSet<_>>().len() == top.len(), "{top:?}");
        let s = eng.recompute(&d);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        assert!((solid(&s, body).volume - before - got + PI * 2.25 * 2.0).abs() < 1e-5);
    }
}

/// Placed copies follow their original through what comes before and after them, keep their own
/// place, and share what the original is made of.
#[test]
fn occurrences_follow_their_original() {
    let mut doc = Document::new("occurrences");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "w".into(), expr: "10 mm".into(), comment: String::new() }).unwrap();
    let b = add(&mut doc, &mut h, bx("w", "20", "30", ["0", "0", "0"]));
    let body = BodyId(b, 0);
    let steel = |b, m: &str| Command::SetBodyMaterial { body: b, material: m.into() };
    let copy = |bodies: Vec<BodyId>, x: &str, angle: &str| FeatureKind::Occurrence { bodies, translate: [x.into(), "0".into(), "0".into()], axis: OriginAxis::Z, angle: angle.into() };
    h.apply(&mut doc, &steel(body, "Steel")).unwrap();
    let a = BodyId(add(&mut doc, &mut h, copy(vec![body], "100", "0 deg")), 0);
    // a copy of the copy, turned a quarter: x, y go to -y, x and then 200 along
    let c = BodyId(add(&mut doc, &mut h, copy(vec![a], "200", "90 deg")), 0);
    let mut eng = engine();
    let mut look = |doc: &Document, want: &[(BodyId, f64, [f64; 3])]| {
        let s = eng.recompute(doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        assert_eq!(s.bodies.len(), want.len());
        for (id, v, c) in want {
            let m = solid(&s, *id);
            assert!((m.volume - v).abs() < 1e-6 && m.centroid.distance(glam::DVec3::from(*c)) < 1e-6, "{id}: {} {} for {v} {c:?}", m.volume, m.centroid);
        }
        s
    };
    look(&doc, &[(body, 6000.0, [5.0, 10.0, 15.0]), (a, 6000.0, [105.0, 10.0, 15.0]), (c, 6000.0, [190.0, 105.0, 15.0])]);
    // the original is changed before them
    h.apply(&mut doc, &Command::SetParam { name: "w".into(), expr: "12 mm".into(), comment: String::new() }).unwrap();
    look(&doc, &[(body, 7200.0, [6.0, 10.0, 15.0]), (a, 7200.0, [106.0, 10.0, 15.0]), (c, 7200.0, [190.0, 106.0, 15.0])]);
    // moving the original or a copy moves nothing else
    let mv = |b, y: &str, angle: &str| FeatureKind::Move { bodies: vec![b], translate: ["0".into(), y.into(), "0".into()], axis: OriginAxis::Z, angle: angle.into() };
    add(&mut doc, &mut h, mv(body, "-50", "180 deg"));
    add(&mut doc, &mut h, mv(a, "7", "0 deg"));
    look(&doc, &[(body, 7200.0, [-6.0, -60.0, 15.0]), (a, 7200.0, [106.0, 17.0, 15.0]), (c, 7200.0, [190.0, 106.0, 15.0])]);
    // a block on top of the original after all that, at one end of where it now stands: on the
    // body as it was made it is x 0 to 12, y 0 to 5, z 30 to 34, so 240 more
    let on = FeatureKind::Primitive {
        kind: PrimitiveKind::Box { x: "12".into(), y: "5".into(), z: "4".into() },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: ["-12".into(), "-55".into(), "30".into()],
        op: BodyOp::Join,
        targets: vec![body],
    };
    add(&mut doc, &mut h, on);
    let v = 7440.0;
    let (y, z) = ((7200.0 * 10.0 + 240.0 * 2.5) / v, (7200.0 * 15.0 + 240.0 * 32.0) / v);
    let all = [(body, v, [-6.0, -50.0 - y, z]), (a, v, [106.0, 7.0 + y, z]), (c, v, [200.0 - y, 106.0, z])];
    let s = look(&doc, &all);
    assert!(s.status.values().all(|s| s.warnings.is_empty()));
    // and the faces keep their names: the same in each, after what names the copy
    let names = |id: BodyId| s.body(id).unwrap().face_names.iter().cloned().collect::<std::collections::BTreeSet<_>>();
    for b in [a, c] {
        assert_eq!(names(body).iter().map(|n| format!("{}.{}/{n}", b.0, b.1)).collect::<std::collections::BTreeSet<_>>(), names(b));
    }

    // what it is made of and how it looks is the same thing for all, set on whichever
    assert_eq!(doc.body_materials.get(&c).map(String::as_str), Some("Steel"));
    h.apply(&mut doc, &steel(a, "Brass")).unwrap();
    assert!([body, a, c].iter().all(|b| doc.body_materials[b] == "Brass"));
    let red = construct_model::look::library()[0].1[0].look.clone();
    let top = names(c).into_iter().find(|n| n.ends_with("+z")).unwrap();
    h.apply(&mut doc, &Command::SetFaceLook { body: c, face: top, look: Some(red.clone()) }).unwrap();
    for b in [body, a, c] {
        let f: Vec<&String> = doc.face_looks[&b].keys().collect();
        assert!(f.len() == 1 && names(b).contains(f[0]), "{f:?}");
    }

    // a hole in one copy alone: that one is told to go its own way, the others are as before
    let alone = FeatureKind::Primitive {
        kind: PrimitiveKind::Box { x: "2".into(), y: "2".into(), z: "100".into() },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: ["105".into(), "16".into(), "-10".into()],
        op: BodyOp::Cut,
        targets: vec![a],
    };
    let cut = add(&mut doc, &mut h, alone);
    let s = eng.recompute(&doc);
    assert!(s.errors() == 0 && s.status[&cut].warnings.len() == 1 && s.status[&cut].warnings[0].contains("no longer follows"), "{:?}", s.status[&cut]);
    let one = solid(&s, a).volume;
    assert!((one - (v - 120.0)).abs() < 1e-6, "{one}");
    add(&mut doc, &mut h, FeatureKind::Primitive {
        kind: PrimitiveKind::Box { x: "2".into(), y: "2".into(), z: "100".into() },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: ["-7".into(), "-65".into(), "-10".into()],
        op: BodyOp::Cut,
        targets: vec![body],
    });
    let s = eng.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    for (b, want) in [(body, v - 120.0), (c, v - 120.0), (a, one)] {
        assert!((solid(&s, b).volume - want).abs() < 1e-6, "{b}: {}", solid(&s, b).volume);
    }
}

/// A component placed again brings the components inside it, and a joint moves only the one it
/// is on; taking the copy back takes its components too.
#[test]
fn components_placed_again() {
    let mut doc = Document::new("again");
    let mut h = History::new();
    let ids: Vec<BodyId> = ["0", "20", "40"].iter().map(|x| BodyId(add(&mut doc, &mut h, bx("10", "10", "10", [x, "0", "0"])), 0)).collect();
    let comp = |name: &str, bodies: Vec<BodyId>, parent: &str| Component { name: name.into(), bodies, part_number: if name == "Pin" { "P-1".into() } else { String::new() }, properties: if name == "Pin" { vec![Property { name: "Vendor".into(), value: "Acme".into(), listed: true }] } else { vec![] }, parent: parent.into(), ..Default::default() };
    let components = vec![comp("Arm", vec![ids[0]], ""), comp("Pin", vec![ids[1]], "Arm"), comp("Base", vec![ids[2]], "")];
    h.apply(&mut doc, &Command::SetComponents { components: components.clone() }).unwrap();
    let place = |c: &str, y: &str| Command::PlaceComponent { component: c.into(), translate: ["0".into(), y.into(), "0".into()], axis: OriginAxis::Z, angle: "0 deg".into() };
    assert!(h.apply(&mut doc, &place("Leg", "50")).is_err());
    let f = h.apply(&mut doc, &place("Arm", "50")).unwrap().feature.unwrap();
    let second = h.apply(&mut doc, &place("Arm:2", "50")).unwrap().feature.unwrap();
    let tree: Vec<(String, Vec<BodyId>, String, String)> = doc.components[3..].iter().map(|c| (c.name.clone(), c.bodies.clone(), c.part_number.clone(), c.parent.clone())).collect();
    let row = |n: &str, b, pn: &str, p: &str| (n.to_string(), vec![b], pn.to_string(), p.to_string());
    assert_eq!(tree, [
        row("Arm:2", BodyId(f, 0), "", ""), row("Pin:2", BodyId(f, 1), "P-1", "Arm:2"),
        row("Arm:3", BodyId(second, 0), "", ""), row("Pin:3", BodyId(second, 1), "P-1", "Arm:3"),
    ]);
    // the first face of the copied pin onto the top of the base: its arm goes along, 10 up
    let face = |b: BodyId, n: String| FaceRef { body: b, name: n, hint: None };
    let pin = BodyId(f, 1);
    let kind = FeatureKind::Align {
        body: pin,
        with: vec![],
        from: AlignOn::Face(face(pin, format!("{f}.1/{}:-z", ids[1].0))),
        to: AlignOn::Face(face(ids[2], format!("{}:+z", ids[2].0))),
        flush: false, slide: false, offset: String::new(), angle: String::new(),
    };
    add(&mut doc, &mut h, kind);
    let s = engine().recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let at = |b| solid(&s, b).centroid;
    assert!(at(pin).distance(glam::DVec3::new(45.0, 5.0, 15.0)) < 1e-6, "{}", at(pin));
    assert!(at(ids[1]).distance(glam::DVec3::new(25.0, 5.0, 5.0)) < 1e-6 && at(BodyId(second, 1)).distance(glam::DVec3::new(25.0, 105.0, 5.0)) < 1e-6);
    // a copy others are made of is not deleted under them; with them, all they brought goes
    assert!(h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![f], cascade: false }).is_err());
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![f], cascade: true }).unwrap();
    assert_eq!(doc.components, components);
}

/// The edge of a body that runs through a point, as its display shows it.
fn edge_at(sc: &engine::Scene, body: BodyId, p: [f64; 3]) -> EdgeRef {
    use glam::DVec3;
    let (b, p) = (sc.body(body).unwrap(), DVec3::from(p));
    let v = |q: [f32; 3]| DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64);
    let off = |pts: &[[f32; 3]]| {
        pts.windows(2).map(|w| {
            let (a, d) = (v(w[0]), v(w[1]) - v(w[0]));
            (a + d * ((p - a).dot(d) / d.length_squared().max(1e-30)).clamp(0.0, 1.0) - p).length()
        }).fold(f64::INFINITY, f64::min)
    };
    let hits: Vec<&String> = b.mesh.edges.iter().zip(&b.edge_names).filter(|((_, e), _)| off(e) < 1e-2).map(|(_, n)| n).collect();
    assert_eq!(hits.len(), 1, "edges at {p:?}: {hits:?} of {:?}", b.edge_names);
    EdgeRef { body, name: hits[0].clone(), hint: None }
}

/// The face of a body that a point lies inside.
fn face_at(sc: &engine::Scene, body: BodyId, p: [f64; 3]) -> FaceRef {
    use glam::DVec3;
    let (b, p) = (sc.body(body).unwrap(), DVec3::from(p));
    let m = &b.mesh;
    let v = |i: u32| { let q = m.positions[i as usize]; DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64) };
    let mut hits = std::collections::BTreeSet::new();
    for (k, t) in m.indices.chunks(3).enumerate() {
        let [a, b2, c] = [v(t[0]), v(t[1]), v(t[2])];
        let n = (b2 - a).cross(c - a).normalize_or_zero();
        if (p - a).dot(n).abs() < 0.02 && [(a, b2), (b2, c), (c, a)].iter().all(|(a, b)| (*b - *a).cross(p - *a).dot(n) > -1e-6) {
            hits.insert(m.tri_face[k] as usize);
        }
    }
    assert_eq!(hits.len(), 1, "faces at {p:?}: {hits:?}");
    FaceRef { body, name: b.face_names[*hits.first().unwrap()].clone(), hint: None }
}

/// Every way to rip a sheet, against volumes worked out by hand.
#[test]
fn rips_open_a_closed_sheet() {
    use construct_model::{RipAlong, RipPoint, RipSide, Wall, WallSide};
    let mut eng = engine();
    let polygon = |pts: &[[f64; 2]]| {
        let mut s = Sketch2d::default();
        let ids: Vec<_> = pts.iter().map(|p| s.add_point(p[0], p[1])).collect();
        for i in 0..ids.len() {
            s.add_line(ids[i], ids[(i + 1) % ids.len()]);
        }
        s
    };
    // a tube 50 long with walls 2 thick inside an outline
    let tube = |s: Sketch2d| {
        let mut doc = Document::new("tube");
        let mut h = History::new();
        let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), s);
        let wall = Some(Wall { thickness: "2".into(), side: WallSide::Inside });
        let ex = add(&mut doc, &mut h, FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("50".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall });
        (doc, h, BodyId(ex, 0))
    };
    // what a rip takes away: its volume and centroid, and the new state of the design
    type Took = (f64, glam::DVec3, Document, engine::Scene, FeatureId);
    let rip = |eng: &mut Engine, doc: &Document, body: BodyId, along: RipAlong, gap: &str, side: RipSide| -> Result<Took, String> {
        let was = solid(&eng.recompute(doc), body);
        let mut doc = doc.clone();
        let id = add(&mut doc, &mut History::new(), FeatureKind::Rip { along, gap: gap.into(), side });
        let sc = eng.recompute(&doc);
        if let Some(e) = sc.status[&id].errors.first() {
            return Err(e.clone());
        }
        let m = solid(&sc, body);
        assert!(sc.body(body).unwrap().problems.is_empty(), "{:?}", sc.body(body).unwrap().problems);
        let names = &sc.body(body).unwrap().face_names;
        assert_eq!(names.iter().collect::<std::collections::BTreeSet<_>>().len(), names.len(), "{names:?}");
        let v = was.volume - m.volume;
        Ok((v, (was.centroid * was.volume - m.centroid * m.volume) / v, doc, sc, id))
    };
    let near = |a: f64, b: f64, what: &str| assert!((a - b).abs() < 1e-5, "{what}: {a} vs {b}");
    let warned = |sc: &engine::Scene, id: FeatureId| sc.status[&id].warnings.iter().any(|w| w.contains("separate pieces"));
    let at = |edge: EdgeRef, at: &str| RipPoint { edge, at: at.into() };
    let quarter = std::f64::consts::FRAC_PI_4 * (16.0 - 4.0);

    // a 40 x 30 tube with its corners bent: outside radius 4, inside 2
    let (mut doc, mut h, body) = tube({
        let mut s = Sketch2d::default();
        let quarter = std::f64::consts::FRAC_PI_2;
        let mut ends = vec![];
        for (i, c) in [[36.0, 4.0], [36.0, 26.0], [4.0, 26.0], [4.0, 4.0]].into_iter().enumerate() {
            let a0 = quarter * (i as f64 - 1.0);
            let id = s.add_arc(c, 4.0, a0, a0 + quarter);
            ends.push(s.curve(id).unwrap().geom.ends().unwrap());
        }
        for i in 0..4 {
            s.add_line(ends[i].1, ends[(i + 1) % 4].0);
        }
        s
    });
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    near(solid(&sc, body).volume, 50.0 * (2.0 * 2.0 * (32.0 + 22.0) + 4.0 * quarter), "the tube");
    let (top, low) = (edge_at(&sc, body, [40.0, 15.0, 50.0]), edge_at(&sc, body, [40.0, 15.0, 0.0]));
    let across = |a: &str, b: &str| RipAlong::Points { from: at(top.clone(), a), to: at(low.clone(), b) };
    // a straight slot down the middle of a wall, 3 wide, and to either side of its line
    let mut ys = vec![];
    for side in [RipSide::Centre, RipSide::Side1, RipSide::Side2] {
        let (v, c, _, sc, id) = rip(&mut eng, &doc, body, across("", ""), "3", side).unwrap();
        near(v, 3.0 * 2.0 * 50.0, "slot");
        near(c.x, 39.0, "slot x");
        near(c.z, 25.0, "slot z");
        assert!(!warned(&sc, id));
        ys.push(c.y);
    }
    near(ys[0], 15.0, "centred");
    near((ys[1] - 15.0).abs(), 1.5, "to one side");
    near(ys[1] + ys[2], 30.0, "to the other");
    // ripped 5 from the end of its edges it lies flat, as long as its walls and bends together
    let (_, _, mut open, sc, _) = rip(&mut eng, &doc, body, across("", ""), "3", RipSide::Centre).unwrap();
    let far = face_at(&sc, body, [0.0, 15.0, 25.0]);
    add(&mut open, &mut History::new(), FeatureKind::Unfold { face: far, k_factor: "0.5".into() });
    let sc = eng.recompute(&open);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let m = solid(&sc, body);
    let long = 2.0 * (32.0 + 22.0) - 3.0 + 4.0 * std::f64::consts::FRAC_PI_2 * 3.0;
    assert!((m.bbox_max - m.bbox_min - glam::DVec3::new(2.0, long, 50.0)).length() < 1e-5, "{:?} {long}", m.bbox_max - m.bbox_min);
    near(m.volume, 2.0 * long * 50.0, "flat");
    // a slanting one: as long as the line between its ends, clean through both edges
    let (v, ..) = rip(&mut eng, &doc, body, across("3", "3"), "1", RipSide::Centre).unwrap();
    let (u, ..) = rip(&mut eng, &doc, body, across("3", "19"), "1", RipSide::Centre).unwrap();
    let (a, b) = (v / 2.0, u / 2.0);
    let slant = (50f64 * 50.0 + 16.0 * 16.0).sqrt();
    assert!([a, b].iter().any(|v| (v - 50.0).abs() < 1e-5) && [a, b].iter().any(|v| (v - slant).abs() < 1e-5), "{a} {b} {slant}");
    // along the line where a wall becomes its bend: into the wall, into the bend, or half and half
    let seam = edge_at(&sc_of(&mut eng, &doc), body, [40.0, 26.0, 25.0]);
    let part = |r: f64, w: f64| (w * (r * r - w * w).sqrt() + r * r * (w / r).asin()) / 2.0;
    let bend = |w: f64| part(4.0, w) - part(2.0, w);
    let mut got: Vec<f64> = [RipSide::Side1, RipSide::Side2].iter().map(|s| rip(&mut eng, &doc, body, RipAlong::Edge(seam.clone()), "1", *s).unwrap().0 / 50.0).collect();
    got.sort_by(f64::total_cmp);
    let mut want = vec![2.0, bend(1.0)];
    want.sort_by(f64::total_cmp);
    near(got[0], want[0], "seam");
    near(got[1], want[1], "seam");
    near(rip(&mut eng, &doc, body, RipAlong::Edge(seam.clone()), "1", RipSide::Centre).unwrap().0 / 50.0, 1.0 + bend(0.5), "seam centre");
    // the same line on the inside of the tube
    let inner = edge_at(&sc_of(&mut eng, &doc), body, [38.0, 26.0, 25.0]);
    for s in [RipSide::Side1, RipSide::Side2] {
        let v = rip(&mut eng, &doc, body, RipAlong::Edge(inner.clone()), "1", s).unwrap().0 / 50.0;
        assert!((v - 2.0).abs() < 1e-5 || (v - bend(1.0)).abs() < 1e-5, "{v}");
    }
    assert!(rip(&mut eng, &doc, body, RipAlong::Edge(seam.clone()), "5", RipSide::Centre).is_err_and(|e| e.contains("too wide for this bend")));
    // a whole wall, and a whole bend from either side
    let sc = eng.recompute(&doc);
    for (p, area) in [([40.0, 15.0, 25.0], 44.0), ([38.0, 15.0, 25.0], 44.0)] {
        near(rip(&mut eng, &doc, body, RipAlong::Face(face_at(&sc, body, p)), "", RipSide::Centre).unwrap().0 / 50.0, area, "wall");
    }
    let names = sc.body(body).unwrap().face_names.clone();
    let mut bends = 0;
    for n in &names {
        if let Ok((v, ..)) = rip(&mut eng, &doc, body, RipAlong::Face(FaceRef { body, name: n.clone(), hint: None }), "", RipSide::Centre) {
            bends += ((v / 50.0 - quarter).abs() < 1e-5) as usize;
        }
    }
    assert_eq!(bends, 8, "{names:?}");
    // what makes no sense is refused, and says why
    let end = face_at(&sc, body, [39.0, 15.0, 50.0]);
    let other = edge_at(&sc, body, [20.0, 30.0, 0.0]);
    let refused: [(RipAlong, &str, &str); 8] = [
        (RipAlong::Face(end), "", "not a side of the sheet"),
        (RipAlong::Edge(top.clone()), "1", "not a side of the sheet"),
        (across("", ""), "0", "wider than zero"),
        (across("", ""), "-1", "wider than zero"),
        (across("23", ""), "1", "past the end of the edge"),
        (RipAlong::Points { from: at(top.clone(), "2"), to: at(top.clone(), "9") }, "1", "along the edge it starts from"),
        (RipAlong::Points { from: at(top.clone(), ""), to: at(other, "") }, "1", "same face"),
        (RipAlong::Edge(EdgeRef { body, name: String::new(), hint: None }), "1", "pick the edge"),
    ];
    for (a, g, why) in refused {
        let e = rip(&mut eng, &doc, body, a, g, RipSide::Centre).err();
        assert!(e.as_ref().is_some_and(|e| e.contains(why)), "{why}: {e:?}");
    }
    // its numbers are parameters like any other, and it goes through JSON
    h.apply(&mut doc, &Command::SetParam { name: "slot".into(), expr: "2 mm".into(), comment: String::new() }).unwrap();
    let (v, _, out, ..) = rip(&mut eng, &doc, body, across("slot*2", "18 mm"), "slot", RipSide::Side1).unwrap();
    assert!(v > 199.9, "{v}");
    let back: Document = serde_json::from_str(&serde_json::to_string(&out).unwrap()).unwrap();
    assert_eq!(back.features, out.features);

    // sharp corners of 90, 60 and 120 degrees: the wall ends the gap away from the other one, and
    // both corners ripped leave two pieces
    let r3 = 3f64.sqrt();
    let tri = [[0.0, 0.0], [60.0, 0.0], [30.0, 30.0 * r3]];
    let hex = [[30.0, 0.0], [15.0, 15.0 * r3], [-15.0, 15.0 * r3], [-30.0, 0.0], [-15.0, -15.0 * r3], [15.0, -15.0 * r3]];
    let square = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]];
    for (outline, half) in [(&square[..], 45f64), (&tri[..], 30.0), (&hex[..], 60.0)] {
        let (doc, _, body) = tube(polygon(outline));
        let sc = eng.recompute(&doc);
        let middle = outline.iter().fold([0.0, 0.0], |m, p| [m[0] + p[0] / outline.len() as f64, m[1] + p[1] / outline.len() as f64]);
        let half = half.to_radians();
        let corner = |i: usize, inside: bool| {
            let (c, k) = (outline[i], if inside { 2.0 / half.sin() } else { 0.0 });
            // towards the middle of the angle
            let (a, b) = (outline[(i + 1) % outline.len()], outline[(i + outline.len() - 1) % outline.len()]);
            let d = |p: [f64; 2]| glam::DVec2::new(p[0] - c[0], p[1] - c[1]).normalize();
            let m = (d(a) + d(b)).normalize();
            [c[0] + m.x * k, c[1] + m.y * k, 25.0]
        };
        for inside in [false, true] {
            let e = edge_at(&sc, body, corner(1, inside));
            for side in [RipSide::Side1, RipSide::Side2, RipSide::Centre] {
                let (v, _, out, sc, id) = rip(&mut eng, &doc, body, RipAlong::Edge(e.clone()), "1", side).unwrap();
                // square through one wall; or along the mitre, whose slot is a parallelogram in
                // each wall, t / tan(half) longer on the outside
                let want = if side == RipSide::Centre { 2.0 * 2.0 * 0.5 / half.sin() } else { 2.0 };
                near(v / 50.0, want, &format!("corner {middle:?} {inside} {side:?}"));
                assert!(!warned(&sc, id));
                let second = edge_at(&sc, body, corner(3 % outline.len(), inside));
                let (.., sc, id) = rip(&mut eng, &out, body, RipAlong::Edge(second), "1", side).unwrap();
                assert!(warned(&sc, id), "{half} {inside} {side:?}: still joined");
            }
        }
    }

    // a round tube, straight along it
    let mut s = Sketch2d::default();
    s.add_circle([0.0, 0.0], 20.0);
    let (doc, _, body) = tube(s);
    let sc = eng.recompute(&doc);
    let (a, b) = (edge_at(&sc, body, [0.0, 20.0, 50.0]), edge_at(&sc, body, [0.0, 20.0, 0.0]));
    let lens = |w: f64| 2.0 * (part(20.0, w) - part(18.0, w));
    let (v, ..) = rip(&mut eng, &doc, body, RipAlong::Points { from: at(a.clone(), ""), to: at(b.clone(), "") }, "2", RipSide::Centre).unwrap();
    near(v / 50.0, lens(1.0), "round tube");
    let e = rip(&mut eng, &doc, body, RipAlong::Points { from: at(a, "3"), to: at(b, "9") }, "2", RipSide::Centre).err();
    assert!(e.is_some_and(|e| e.contains("straight along it")));
}

fn sc_of(eng: &mut Engine, doc: &Document) -> engine::Scene {
    eng.recompute(doc)
}

/// Two sheets apart, overlapping or at an angle, joined by a bend, against worked-out sizes.
#[test]
fn join_by_bend_meets_two_sheets() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let mut eng = engine();
    let at = |x: f64, y: f64, z: f64| [x.to_string(), y.to_string(), z.to_string()];
    let boxed = |s: [f64; 3], p: [String; 3]| FeatureKind::Primitive { kind: PrimitiveKind::Box { x: s[0].to_string(), y: s[1].to_string(), z: s[2].to_string() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: p, op: BodyOp::NewBody, targets: vec![] };
    let join = |eng: &mut Engine, doc: &Document, a: EdgeRef, b: EdgeRef, r: &str| -> Result<(Document, engine::Scene), String> {
        let mut doc = doc.clone();
        let id = add(&mut doc, &mut History::new(), FeatureKind::JoinByBend { a, b, bend_radius: r.into() });
        let sc = eng.recompute(&doc);
        match sc.status[&id].errors.first() {
            Some(e) => Err(e.clone()),
            None => Ok((doc, sc)),
        }
    };
    // a floor 30 wide and a wall: with a gap between, overlapping, or the wall wider and set over
    let bend = PI / 4.0 * (25.0 - 9.0);
    for (floor, wall, wide, shared) in [
        ((40.0, 30.0), ([50.0, 0.0, 20.0], [2.0, 30.0, 40.0]), 30.0, 30.0),
        ((80.0, 30.0), ([50.0, 0.0, -10.0], [2.0, 30.0, 70.0]), 30.0, 30.0),
        ((40.0, 30.0), ([50.0, 10.0, 20.0], [2.0, 45.0, 40.0]), 45.0, 20.0),
    ] {
        let mut doc = Document::new("corner");
        let mut h = History::new();
        let a = BodyId(add(&mut doc, &mut h, boxed([floor.0, floor.1, 2.0], at(0.0, 0.0, 0.0))), 0);
        let b = BodyId(add(&mut doc, &mut h, boxed(wall.1, at(wall.0[0], wall.0[1], wall.0[2]))), 0);
        let sc = eng.recompute(&doc);
        let y = wall.0[1] + wall.1[1] / 2.0;
        // whichever of the two edges of each end is picked
        for (za, xb) in [(2.0, 50.0), (0.0, 52.0), (2.0, 52.0)] {
            let (ea, eb) = (edge_at(&sc, a, [floor.0, 15.0, za]), edge_at(&sc, b, [xb, y, wall.0[2]]));
            let (mut out, done) = join(&mut eng, &doc, ea, eb, "3").unwrap();
            assert!(done.body(b).is_none(), "the second sheet is part of the first");
            let m = solid(&done, a);
            // the floor ends at 47, the wall starts at 5, and the bend fills the corner between
            let want = 47.0 * 30.0 * 2.0 + 55.0 * wide * 2.0 + bend * shared;
            assert!((m.volume - want).abs() < 1e-6 * want, "{} vs {want}", m.volume);
            assert!((m.bbox_max - glam::DVec3::new(52.0, 30f64.max(wall.0[1] + wall.1[1]), 60.0)).length() < 1e-5 && m.bbox_min.length() < 1e-5, "{m:?}");
            assert!(done.body(a).unwrap().problems.is_empty());
            let names = &done.body(a).unwrap().face_names;
            assert_eq!(names.iter().collect::<std::collections::BTreeSet<_>>().len(), names.len(), "{names:?}");
            // and it lies flat
            let under = face_at(&done, a, [20.0, 15.0, 0.0]);
            add(&mut out, &mut History::new(), FeatureKind::Unfold { face: under, k_factor: "0.5".into() });
            let flat = eng.recompute(&out);
            assert_eq!(flat.errors(), 0, "{:?}", flat.status);
            let m = solid(&flat, a);
            let allow = (3.0 + 0.5 * 2.0) * FRAC_PI_2;
            assert!((m.bbox_max.x - m.bbox_min.x - (47.0 + 55.0 + allow)).abs() < 1e-5, "{m:?}");
        }
    }
    // at other angles: the second sheet's middle runs away from the point (60, 1) at `deg`
    for deg in [30f64, 90.0, 135.0, -60.0] {
        let mut doc = Document::new("angle");
        let mut h = History::new();
        let a = BodyId(add(&mut doc, &mut h, boxed([40.0, 30.0, 2.0], at(0.0, 0.0, 0.0))), 0);
        let b = BodyId(add(&mut doc, &mut h, boxed([40.0, 30.0, 2.0], at(0.0, 0.0, -1.0))), 0);
        let phi = deg.to_radians();
        // turned about y from x towards z, its end 20 from where the middles meet
        let [x, y, z] = at(60.0 + 20.0 * phi.cos(), 0.0, 1.0 + 20.0 * phi.sin());
        add(&mut doc, &mut h, FeatureKind::Move { bodies: vec![b], translate: [x, y, z], axis: OriginAxis::Y, angle: format!("{} deg", -deg) });
        let sc = eng.recompute(&doc);
        assert_eq!(sc.errors(), 0, "{:?}", sc.status);
        let up = glam::DVec3::new(-phi.sin(), 0.0, phi.cos());
        let e = glam::DVec3::new(60.0 + 20.0 * phi.cos(), 15.0, 1.0 + 20.0 * phi.sin()) + up;
        let (_, done) = join(&mut eng, &doc, edge_at(&sc, a, [40.0, 15.0, 2.0]), edge_at(&sc, b, e.into()), "3").unwrap_or_else(|e| panic!("{deg}: {e}"));
        let back = 4.0 * (phi.abs() / 2.0).tan();
        let want = 30.0 * (2.0 * (60.0 - back + 60.0 - back) + phi.abs() / 2.0 * 16.0);
        let m = solid(&done, a);
        assert!((m.volume - want).abs() < 1e-6 * want, "{deg}: {} vs {want}", m.volume);
    }
    // what cannot be joined is refused, and says why
    let mut doc = Document::new("no");
    let mut h = History::new();
    let a = BodyId(add(&mut doc, &mut h, boxed([40.0, 30.0, 2.0], at(0.0, 0.0, 0.0))), 0);
    let wall = |s: [f64; 3], p: [f64; 3]| boxed(s, at(p[0], p[1], p[2]));
    let thick = BodyId(add(&mut doc, &mut h, wall([3.0, 30.0, 40.0], [50.0, 0.0, 20.0])), 0);
    let level = BodyId(add(&mut doc, &mut h, wall([40.0, 30.0, 2.0], [60.0, 0.0, 0.0])), 0);
    let aside = BodyId(add(&mut doc, &mut h, wall([2.0, 30.0, 40.0], [50.0, 40.0, 20.0])), 0);
    let across = BodyId(add(&mut doc, &mut h, wall([30.0, 2.0, 40.0], [50.0, 0.0, 20.0])), 0);
    let short = BodyId(add(&mut doc, &mut h, wall([2.0, 30.0, 40.0], [-9.0, 0.0, 20.0])), 0);
    let sc = eng.recompute(&doc);
    let ea = edge_at(&sc, a, [40.0, 15.0, 2.0]);
    let same = edge_at(&sc, a, [0.0, 15.0, 2.0]);
    let corner = edge_at(&sc, a, [40.0, 0.0, 1.0]);
    for (first, b, r, why) in [
        (&ea, edge_at(&sc, thick, [50.0, 15.0, 20.0]), "3", "differ in thickness"),
        (&ea, edge_at(&sc, level, [60.0, 15.0, 2.0]), "3", "parallel"),
        (&ea, edge_at(&sc, aside, [50.0, 55.0, 20.0]), "3", "opposite each other"),
        (&ea, edge_at(&sc, across, [65.0, 0.0, 20.0]), "3", "along the line"),
        (&ea, edge_at(&sc, short, [-9.0, 15.0, 20.0]), "3", "sheet"),
        (&ea, same, "3", "two different bodies"),
        (&corner, edge_at(&sc, aside, [50.0, 55.0, 20.0]), "3", "pick the edge at the end"),
        (&ea, edge_at(&sc, aside, [50.0, 55.0, 20.0]), "-1", "must not be negative"),
    ] {
        let e = join(&mut eng, &doc, first.clone(), b, r).err();
        assert!(e.as_ref().is_some_and(|e| e.contains(why)), "{why}: {e:?}");
    }
    // a blank radius is the sheet metal rule's
    let mut doc = Document::new("rule");
    let a = BodyId(add(&mut doc, &mut h, boxed([40.0, 30.0, 2.0], at(0.0, 0.0, 0.0))), 0);
    let b = BodyId(add(&mut doc, &mut h, wall([2.0, 30.0, 40.0], [50.0, 0.0, 20.0])), 0);
    let mut rule = construct_model::sheetmetal::SheetRule::default();
    rule.name = "Shop".into();
    rule.bend_radius = "5".into();
    h.apply(&mut doc, &Command::SetSheetRule { rule: Some(rule) }).unwrap();
    let sc = eng.recompute(&doc);
    let (_, done) = join(&mut eng, &doc, edge_at(&sc, a, [40.0, 15.0, 2.0]), edge_at(&sc, b, [50.0, 15.0, 20.0]), "").unwrap();
    let want = 30.0 * (2.0 * (45.0 + 53.0) + PI / 4.0 * (49.0 - 25.0));
    assert!((solid(&done, a).volume - want).abs() < 1e-6 * want);
}

/// What Convert to Sheet Metal finds out about a solid.
#[test]
fn a_solid_is_checked_as_a_sheet() {
    use construct_model::sheetmetal::SheetRule;
    let mut doc = Document::new("sheet?");
    let mut h = History::new();
    let mut eng = engine();
    let plate = BodyId(add(&mut doc, &mut h, bx("40", "60", "1.6", ["0", "0", "0"])), 0);
    let name = eng.recompute(&doc).body(plate).unwrap().edge_names.iter().find(|n| n.contains(":+z") && n.contains(":+x")).unwrap().clone();
    add(&mut doc, &mut h, FeatureKind::EdgeFlange { edge: EdgeRef { body: plate, name, hint: None }, also: vec![], length: "10".into(), angle: "90 deg".into(), bend_radius: "2".into(), k_factor: "0.5".into(), insets: Default::default(), relief: Default::default() });
    // two thicknesses in one body, and one with no bends that is no sheet at all
    let stepped = BodyId(add(&mut doc, &mut h, bx("40", "60", "2", ["100", "0", "0"])), 0);
    add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "60".into(), z: "5".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["100".into(), "0".into(), "0".into()], op: BodyOp::Join, targets: vec![stepped] });
    let rod = BodyId(add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["300".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] }), 0);
    let sc = eng.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let was = solid(&sc, plate).volume;
    let c = eng.check_sheet(&face_at(&sc, plate, [20.0, 30.0, 0.0])).unwrap();
    assert!((c.thickness - 1.6).abs() < 1e-9 && c.flat == Ok(1), "{c:?}");
    // the bend itself has the thickness too, but nothing is laid flat from it
    let bend = sc.body(plate).unwrap().face_names.clone().into_iter().filter_map(|n| eng.check_sheet(&FaceRef { body: plate, name: n, hint: None }).ok()).filter(|c| (c.thickness - 1.6).abs() < 1e-9 && c.flat.as_ref().is_err_and(|e| e.contains("flat face"))).count();
    assert_eq!(bend, 2);
    let on = face_at(&sc, stepped, [130.0, 30.0, 2.0]);
    let c = eng.check_sheet(&on).unwrap();
    assert!((c.thickness - 2.0).abs() < 1e-9 && c.flat.as_ref().is_err_and(|e| e.contains("even thickness")), "{c:?}");
    // Unfold says so too, and says nothing about a true sheet
    for (face, lost) in [(on, true), (face_at(&sc, plate, [20.0, 30.0, 0.0]), false)] {
        let mut doc = doc.clone();
        let id = add(&mut doc, &mut History::new(), FeatureKind::Unfold { face, k_factor: "0.3".into() });
        let sc = eng.recompute(&doc);
        assert!(sc.status[&id].errors.is_empty(), "{:?}", sc.status[&id]);
        assert_eq!(sc.status[&id].warnings.iter().any(|w| w.contains("not the whole body")), lost, "{:?}", sc.status[&id]);
    }
    eng.recompute(&doc);
    let side = sc.body(rod).unwrap().face_names.iter().find(|n| !n.contains(":+z") && !n.contains(":-z")).unwrap().clone();
    assert!(eng.check_sheet(&FaceRef { body: rod, name: side, hint: None }).is_err_and(|e| e.contains("not a sheet")));
    // looking changes nothing
    assert_eq!(solid(&eng.recompute(&doc), plate).volume, was);
    // the rule for it: as it is when it fits, else a copy that says what it is for
    let r = SheetRule::default();
    assert_eq!(r.with_thickness(Some(1.5), 1.5), r);
    let o = r.with_thickness(Some(1.5), 1.6);
    assert_eq!((o.name.as_str(), o.thickness.as_str(), &o.bend_radius), ("Steel 1.5 mm (1.6 mm thick)", "1.6 mm", &r.bend_radius));
}

/// The corner between two flanges closed, against worked-out volumes.
#[test]
fn corner_closure_runs_flanges_together() {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};
    let mut eng = engine();
    let quarter = FRAC_PI_4 * (16.0 - 4.0);
    // a sheet with an outline, 2 thick, and whole flanges on two sides of one corner
    let tray = |eng: &mut Engine, pts: &[[f64; 2]], angle: &str| {
        let mut s = Sketch2d::default();
        let ids: Vec<_> = pts.iter().map(|p| s.add_point(p[0], p[1])).collect();
        for i in 0..ids.len() {
            s.add_line(ids[i], ids[(i + 1) % ids.len()]);
        }
        let mut doc = Document::new("tray");
        let mut h = History::new();
        let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), s);
        let body = BodyId(add(&mut doc, &mut h, FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("2".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None }), 0);
        for (i, high) in [(0usize, "15"), (1, "12")] {
            let (p, q) = (pts[i], pts[i + 1]);
            let edge = edge_at(&eng.recompute(&doc), body, [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, 2.0]);
            add(&mut doc, &mut h, FeatureKind::EdgeFlange { edge, also: vec![], length: high.into(), angle: angle.into(), bend_radius: "2".into(), k_factor: "0.5".into(), insets: Default::default(), relief: Default::default() });
        }
        assert_eq!(eng.recompute(&doc).errors(), 0);
        (doc, body)
    };
    let close = |eng: &mut Engine, doc: &Document, [a, b]: [EdgeRef; 2], gap: &str, overlap: &str, flip: bool, relief: &str| -> Result<(Document, engine::Scene), String> {
        let mut doc = doc.clone();
        let id = add(&mut doc, &mut History::new(), FeatureKind::CornerClosure { a, b, gap: gap.into(), overlap: overlap.into(), flip, relief: relief.into() });
        let sc = eng.recompute(&doc);
        match sc.status[&id].errors.first() {
            Some(e) => Err(e.clone()),
            None => Ok((doc, sc)),
        }
    };
    let r3 = 3f64.sqrt();
    // corners of 90, 60 and 120 degrees at the middle point of each outline
    for (pts, deg) in [
        (vec![[0.0, 0.0], [40.0, 0.0], [40.0, 60.0], [0.0, 60.0]], 90f64),
        (vec![[0.0, 0.0], [60.0, 0.0], [30.0, 30.0 * r3]], 60.0),
        (vec![[0.0, 0.0], [40.0, 0.0], [60.0, 20.0 * r3], [0.0, 20.0 * r3]], 120.0),
    ] {
        let (doc, body) = tray(&mut eng, &pts, "90 deg");
        let sc = eng.recompute(&doc);
        let was = solid(&sc, body).volume;
        let phi = deg.to_radians();
        let way = |a: [f64; 2], b: [f64; 2]| (glam::DVec2::from(b) - glam::DVec2::from(a)).normalize();
        let (d0, d1) = (way(pts[0], pts[1]), way(pts[1], pts[2]));
        // the ends of the flanges: on the inner side, 2 out from the sheet, and the outer, 4 out
        let end = |out: f64, d: glam::DVec2, z: f64| { let p = glam::DVec2::from(pts[1]) + glam::DVec2::new(d.y, -d.x) * out; [p.x, p.y, z] };
        // how far each is from where their inner sides meet
        let room = 2.0 / (phi / 2.0).tan();
        let over = |f: f64| room + f * 2.0 / phi.sin();
        let under = room - (1.0 + 2.0 * (-phi.cos()).max(0.0)) / phi.sin();
        let alike = room - 1.0 / (2.0 * (phi / 2.0).sin());
        for side in [2.0, 4.0] {
            let ends = [edge_at(&sc, body, end(side, d0, 10.0)), edge_at(&sc, body, end(side, d1, 10.0))];
            for (overlap, flip, la, lb) in [("", false, alike, alike), ("1", false, over(1.0), under), ("0.5", false, over(0.5), under), ("1", true, under, over(1.0)), ("0", false, room, under)] {
                let (mut out, done) = close(&mut eng, &doc, ends.clone(), "1", overlap, flip, "").unwrap_or_else(|e| panic!("{deg} {side} {overlap}: {e}"));
                let want = was + 2.0 * (15.0 * la + 12.0 * lb);
                let m = solid(&done, body);
                assert!((m.volume - want).abs() < 1e-6 * want, "{deg} {overlap:?} {flip}: {} vs {want}", m.volume);
                assert!(done.body(body).unwrap().problems.is_empty());
                let under = face_at(&done, body, [30.0, 15.0, 0.0]);
                add(&mut out, &mut History::new(), FeatureKind::Unfold { face: under, k_factor: "0.5".into() });
                let flat = eng.recompute(&out);
                assert_eq!(flat.errors(), 0, "{:?}", flat.status);
                assert!((solid(&flat, body).volume - want).abs() < 1e-6 * want);
            }
        }
    }
    // relieved: the corner of the sheet and both bends cut back by 3
    for angle in ["90 deg", "-90 deg"] {
        let (doc, body) = tray(&mut eng, &[[0.0, 0.0], [40.0, 0.0], [40.0, 60.0], [0.0, 60.0]], angle);
        let sc = eng.recompute(&doc);
        let z = if angle.starts_with('-') { -8.0 } else { 10.0 };
        let ends = [edge_at(&sc, body, [40.0, -2.0, z]), edge_at(&sc, body, [42.0, 0.0, z])];
        let (mut out, done) = close(&mut eng, &doc, ends.clone(), "1", "", false, "3").unwrap();
        let ext = 2.0 - 0.5f64.sqrt();
        let want = solid(&sc, body).volume + 2.0 * 27.0 * ext - (3.0 * 3.0 * 2.0 + 2.0 * 3.0 * quarter);
        let m = solid(&done, body);
        assert!((m.volume - want).abs() < 1e-6 * want, "{} vs {want}", m.volume);
        // laid flat it is as long as before, with the corner gone
        let base = face_at(&done, body, [20.0, 30.0, if angle.starts_with('-') { 2.0 } else { 0.0 }]);
        add(&mut out, &mut History::new(), FeatureKind::Unfold { face: base, k_factor: "0.5".into() });
        let flat = eng.recompute(&out);
        assert_eq!(flat.errors(), 0, "{:?}", flat.status);
        let m = solid(&flat, body);
        assert!((m.volume - want).abs() < 1e-6 * want, "{} vs {want}", m.volume);
        let d = m.bbox_max - m.bbox_min;
        assert!((d - glam::DVec3::new(40.0 + 3.0 * FRAC_PI_2 + 12.0, 60.0 + 3.0 * FRAC_PI_2 + 15.0, 2.0)).length() < 1e-5, "{d:?}");
        // refused, and why
        let far = edge_at(&sc, body, [0.0, -2.0, z]);
        let none = EdgeRef { body, name: String::new(), hint: None };
        for (e, gap, over, cut, why) in [
            (ends.clone(), "0", "", "", "wider than zero"),
            (ends.clone(), "1", "1.2", "", "between 0"),
            (ends.clone(), "1", "", "-1", "not be negative"),
            (ends.clone(), "1", "", "100", "cuts the sheet apart"),
            ([ends[0].clone(), far], "1", "", "", "parallel"),
            ([ends[0].clone(), none], "1", "", "", "pick the upright edge"),
        ] {
            let e = close(&mut eng, &doc, e, gap, over, false, cut).err();
            assert!(e.as_ref().is_some_and(|e| e.contains(why)), "{why}: {e:?}");
        }
    }
    // flanges that lean do not end along the line where they would meet
    let (doc, body) = tray(&mut eng, &[[0.0, 0.0], [40.0, 0.0], [40.0, 60.0], [0.0, 60.0]], "45 deg");
    let sc = eng.recompute(&doc);
    let lean = |k: f64| (2.0 * 0.5f64.sqrt() + k, 2.0 + 2.0 - 2.0 * 0.5f64.sqrt() + k);
    let (o, z) = lean(3.0);
    let e = close(&mut eng, &doc, [edge_at(&sc, body, [40.0, -o, z]), edge_at(&sc, body, [40.0 + o, 0.0, z])], "1", "", false, "").err();
    assert!(e.as_ref().is_some_and(|e| e.contains("square to the sheet")), "{e:?}");
}

/// Bodies cut where they turn away from a direction, against worked-out areas and volumes.
#[test]
fn silhouette_split_parts_round_bodies() {
    use std::f64::consts::PI;
    let mut eng = engine();
    let prim = |kind: PrimitiveKind, at: [&str; 3], op: BodyOp, targets: Vec<BodyId>| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets };
    let axis = AxisRef::Origin;
    let split = |eng: &mut Engine, doc: &Document, body: BodyId, along: OriginAxis, faces_only: bool| -> Result<(engine::Scene, FeatureId), String> {
        let mut doc = doc.clone();
        let id = add(&mut doc, &mut History::new(), FeatureKind::SilhouetteSplit { body, along: axis(along), faces_only });
        let sc = eng.recompute(&doc);
        match sc.status[&id].errors.first() {
            Some(e) => Err(e.clone()),
            None => Ok((sc, id)),
        }
    };
    let ball = || PrimitiveKind::Sphere { radius: "10".into() };
    let rod = || PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() };
    let cone = || PrimitiveKind::Cone { r1: "8".into(), r2: "3".into(), height: "20".into() };
    let ring = || PrimitiveKind::Torus { major: "20".into(), minor: "5".into() };
    let whole = |k: &PrimitiveKind| match k {
        PrimitiveKind::Sphere { .. } => 4.0 / 3.0 * PI * 1000.0,
        PrimitiveKind::Cylinder { .. } => PI * 25.0 * 20.0,
        PrimitiveKind::Cone { .. } => PI * 20.0 / 3.0 * (64.0 + 24.0 + 9.0),
        _ => 2.0 * PI * PI * 20.0 * 25.0,
    };
    for (kind, along, halves) in [(ball(), OriginAxis::Z, true), (ball(), OriginAxis::X, true), (ball(), OriginAxis::Y, true), (rod(), OriginAxis::X, true), (rod(), OriginAxis::Y, true), (cone(), OriginAxis::Y, true), (ring(), OriginAxis::Z, true), (rod(), OriginAxis::Z, false)] {
        let what = format!("{kind:?} {along:?}");
        let mut doc = Document::new("round");
        let body = BodyId(add(&mut doc, &mut History::new(), prim(kind.clone(), ["0", "0", "0"], BodyOp::NewBody, vec![])), 0);
        let was = eng.recompute(&doc);
        let (faces, v, area) = (was.body(body).unwrap().face_names.len(), solid(&was, body).volume, solid(&was, body).area);
        assert!((v - whole(&kind)).abs() < 1e-6 * v, "{what}: {v}");
        if !halves {
            for only in [true, false] {
                let e = split(&mut eng, &doc, body, along, only).err();
                assert!(e.as_ref().is_some_and(|e| e.contains("turns away")), "{what}: {e:?}");
            }
            continue;
        }
        let (sc, _) = split(&mut eng, &doc, body, along, true).unwrap_or_else(|e| panic!("{what}: {e}"));
        let b = sc.body(body).unwrap();
        assert!(b.problems.is_empty() && b.face_names.len() > faces, "{what}: {:?} {:?}", b.face_names, b.problems);
        let m = solid(&sc, body);
        assert!((m.volume - v).abs() < 1e-6 * v && (m.area - area).abs() < 1e-6 * area, "{what}: {} {} vs {v} {area}", m.volume, m.area);
        // no face shows both its sides any more
        let i = match along { OriginAxis::X => 0, OriginAxis::Y => 1, OriginAxis::Z => 2 };
        for f in 0..b.face_names.len() {
            let mut seen = [false; 2];
            for (k, t) in b.mesh.indices.chunks(3).enumerate() {
                if b.mesh.tri_face[k] as usize == f {
                    let p = |j: usize| glam::DVec3::from(b.mesh.positions[t[j] as usize].map(f64::from));
                    let n = (p(1) - p(0)).cross(p(2) - p(0)).normalize_or_zero()[i];
                    seen[0] |= n > 0.2;
                    seen[1] |= n < -0.2;
                }
            }
            assert!(seen != [true; 2], "{what}: {}", b.face_names[f]);
        }
        let (sc, id) = split(&mut eng, &doc, body, along, false).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(sc.status[&id].warnings.is_empty(), "{what}: {:?}", sc.status[&id]);
        let (a, b) = (solid(&sc, body), solid(&sc, BodyId(id, 0)));
        assert!((a.volume - v / 2.0).abs() < 1e-6 * v && (b.volume - v / 2.0).abs() < 1e-6 * v, "{what}: {} {}", a.volume, b.volume);
        assert!(a.centroid[i] > b.centroid[i], "{what}: the half towards the direction keeps the body");
    }
    // a hollow ball: its halves are shells, with a warning about the hollow
    let mut doc = Document::new("hollow");
    let mut h = History::new();
    let body = BodyId(add(&mut doc, &mut h, prim(ball(), ["0", "0", "0"], BodyOp::NewBody, vec![])), 0);
    add(&mut doc, &mut h, prim(PrimitiveKind::Sphere { radius: "8".into() }, ["0", "0", "0"], BodyOp::Cut, vec![body]));
    let (sc, id) = split(&mut eng, &doc, body, OriginAxis::Z, false).unwrap();
    let want = 2.0 / 3.0 * PI * (1000.0 - 512.0);
    assert!((solid(&sc, body).volume - want).abs() < 1e-6 * want && (solid(&sc, BodyId(id, 0)).volume - want).abs() < 1e-6 * want);
    assert!(sc.status[&id].warnings.iter().any(|w| w.contains("hollow")));
    // two balls at different heights have no parting plane, but their faces can be split
    let mut doc = Document::new("step");
    let body = BodyId(add(&mut doc, &mut h, prim(ball(), ["0", "0", "0"], BodyOp::NewBody, vec![])), 0);
    add(&mut doc, &mut h, prim(ball(), ["12", "0", "4"], BodyOp::Join, vec![body]));
    assert!(split(&mut eng, &doc, body, OriginAxis::Z, false).is_err_and(|e| e.contains("one plane")));
    let was = solid(&eng.recompute(&doc), body).volume;
    let (sc, _) = split(&mut eng, &doc, body, OriginAxis::Z, true).unwrap();
    assert!((solid(&sc, body).volume - was).abs() < 1e-6 * was && sc.body(body).unwrap().face_names.len() >= 4);
    // and a box has nothing round
    let mut doc = Document::new("box");
    let body = BodyId(add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"])), 0);
    assert!(split(&mut eng, &doc, body, OriginAxis::Z, false).is_err_and(|e| e.contains("nothing round")));
}

/// Dividing faces leaves the volume and the outside as they were, whatever the shape and the
/// direction: the kernel's own splitter passed broken balls and rings as sound.
#[test]
fn silhouette_faces_stay_sound() {
    let mut eng = engine();
    let prim = |kind: PrimitiveKind, at: [&str; 3], op: BodyOp, targets: Vec<BodyId>| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets };
    let ball = || PrimitiveKind::Sphere { radius: "10".into() };
    let sbox = || PrimitiveKind::Box { x: "40".into(), y: "40".into(), z: "40".into() };
    let ring = || PrimitiveKind::Torus { major: "20".into(), minor: "5".into() };
    let rod = || PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() };
    let cone = || PrimitiveKind::Cone { r1: "8".into(), r2: "3".into(), height: "20".into() };
    let cbox = |x: &str, y: &str, z: &str| PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() };
    type Case = (&'static str, PrimitiveKind, Vec<(PrimitiveKind, [&'static str; 3], BodyOp)>, bool);
    let cases: Vec<Case> = vec![
        ("ring", ring(), vec![], false),
        ("half ring", ring(), vec![(cbox("60", "60", "60"), ["-30", "0", "-30"], BodyOp::Cut)], false),
        ("quarter ring", ring(), vec![(cbox("60", "60", "60"), ["-30", "0", "-30"], BodyOp::Cut), (cbox("60", "60", "60"), ["0", "-30", "-30"], BodyOp::Cut)], false),
        ("rod", rod(), vec![], false),
        ("rod flat", rod(), vec![(sbox(), ["2", "-20", "-5"], BodyOp::Cut)], false),
        ("rod notched", rod(), vec![(cbox("40", "40", "4"), ["2", "-20", "8"], BodyOp::Cut)], false),
        ("cone", cone(), vec![], false),
        ("cone notched", cone(), vec![(cbox("40", "40", "4"), ["2", "-20", "8"], BodyOp::Cut)], false),
        ("ball", ball(), vec![], false),
        ("ball cut above", ball(), vec![(sbox(), ["-20", "-20", "5"], BodyOp::Cut)], false),
        ("ball cut in front", ball(), vec![(sbox(), ["5", "-20", "-20"], BodyOp::Cut)], false),
        ("ball cut behind", ball(), vec![(sbox(), ["-45", "-20", "-20"], BodyOp::Cut)], false),
        ("ball with rod", ball(), vec![(PrimitiveKind::Cylinder { radius: "4".into(), height: "20".into() }, ["0", "0", "0"], BodyOp::Join)], false),
        ("hollow ball", ball(), vec![(PrimitiveKind::Sphere { radius: "8".into() }, ["0", "0", "0"], BodyOp::Cut)], false),
        ("rounded box", cbox("20", "16", "12"), vec![], true),
        ("bored ball", ball(), vec![(PrimitiveKind::Cylinder { radius: "3".into(), height: "40".into() }, ["0", "0", "-20"], BodyOp::Cut)], false),
    ];
    for (what, first, more, round) in cases {
        for (dn, dir) in [("x", ["1", "0"]), ("y", ["0", "1"]), ("z", ["0", "0"]), ("xy", ["1", "1"]), ("-x y", ["-3", "1"]), ("slant", ["1", "2"])] {
            let mut doc = Document::new("p");
            let mut h = History::new();
            let body = BodyId(add(&mut doc, &mut h, prim(first.clone(), ["0", "0", "0"], BodyOp::NewBody, vec![])), 0);
            if round {
                let sc = eng.recompute(&doc);
                let edges = sc.body(body).unwrap().edge_names.iter().map(|n| EdgeRef { body, name: n.clone(), hint: None }).collect();
                add(&mut doc, &mut h, FeatureKind::Fillet { edges, radius: "3".into(), radius_end: String::new(), how: Default::default() });
            }
            for (k, at, op) in &more { add(&mut doc, &mut h, prim(k.clone(), *at, op.clone(), vec![body])); }
            let was = solid(&eng.recompute(&doc), body);
            let along = match dn {
                "x" => AxisRef::Origin(OriginAxis::X),
                "y" => AxisRef::Origin(OriginAxis::Y),
                "z" => AxisRef::Origin(OriginAxis::Z),
                _ => {
                    let mut sk = Sketch2d::default();
                    let plane = if dn == "slant" { OriginPlane::XZ } else { OriginPlane::XY };
                    let a = sk.add_point(0.0, 0.0);
                    let b = sk.add_point(dir[0].parse().unwrap(), dir[1].parse().unwrap());
                    let l = sk.add_line(a, b);
                    let sid = add(&mut doc, &mut h, FeatureKind::Sketch { plane: PlaneRef::Origin(plane), sketch: sk, projected: Default::default() });
                    AxisRef::SketchLine { sketch: sid, curve: l }
                }
            };
            let id = add(&mut doc, &mut h, FeatureKind::SilhouetteSplit { body, along, faces_only: true });
            let sc = eng.recompute(&doc);
            let errors = sc.status[&id].errors.join(" ");
            let want = match (what, dn) {
                (w, "slant") if w.contains("ring") => "aslant",
                (w, "z") if w.starts_with("rod") || w.starts_with("cone") => "nothing to split",
                ("rounded box", "x" | "y" | "z") => "nothing to split",
                _ => "",
            };
            if !want.is_empty() {
                assert!(errors.contains(want), "{what} / {dn}: {errors}");
                continue;
            }
            assert!(errors.is_empty(), "{what} / {dn}: {errors}");
            let (m, b) = (solid(&sc, body), sc.body(body).unwrap());
            assert!(b.problems.is_empty(), "{what} / {dn}: {:?}", b.problems);
            assert!((m.volume - was.volume).abs() < 1e-6 * was.volume && (m.area - was.area).abs() < 1e-6 * was.area, "{what} / {dn}: {} {} vs {} {}", m.volume, m.area, was.volume, was.area);
            // outer and inner, front and back
            let n = b.face_names.len();
            match (what, dn) {
                ("ball", _) | ("ring", "z") => assert_eq!(n, 2, "{what} / {dn}"),
                ("ring", "y") | ("quarter ring", "x" | "y" | "z") => assert_eq!(n, 4, "{what} / {dn}"),
                _ => {}
            }
        }
    }
}

/// Faces split by planes, faces and bodies, and by curves carried three ways, against areas
/// worked out by hand.
#[test]
fn split_face_by_planes_faces_and_bodies() {
    let mut eng = engine();
    let mut h = History::new();
    let mut doc = Document::new("split face by");
    let a = BodyId(add(&mut doc, &mut h, bx("20", "20", "10", ["-5", "-8", "0"])), 0);
    let top = |b: BodyId| FaceRef { body: b, name: format!("{}:+z", b.0), hint: None };
    // the areas of a body's flat pieces at a height, smallest first
    let areas = |s: &engine::Scene, b: BodyId, z: f64| -> Vec<f64> {
        let m = &s.body(b).unwrap().mesh;
        let mut per = vec![0.0f64; m.faces.len()];
        for (t, f) in m.indices.chunks(3).zip(&m.tri_face) {
            let p = |i: usize| glam::DVec3::from_array(m.positions[t[i] as usize].map(f64::from));
            if (0..3).all(|i| (p(i).z - z).abs() < 1e-3) {
                per[*f as usize] += 0.5 * (p(1) - p(0)).cross(p(2) - p(0)).length();
            }
        }
        let mut v: Vec<f64> = per.into_iter().filter(|x| *x > 1e-6).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let close = |v: Vec<f64>, want: &[f64], tol: f64, what: &str| assert!(v.len() == want.len() && v.iter().zip(want).all(|(a, b)| (a - b).abs() < tol), "{what}: {v:?} vs {want:?}");
    let run = |eng: &mut Engine, doc: &Document, kind: FeatureKind| {
        let mut d = doc.clone();
        let id = add(&mut d, &mut History::new(), kind);
        let s = eng.recompute(&d);
        let e = s.status[&id].errors.join(" ");
        (s, e)
    };
    let by = |faces: Vec<FaceRef>, by: FaceCutter| FeatureKind::SplitFace { faces, sketch: None, curves: vec![], way: CurveWay::Normal, by: Some(by) };
    let mut good = |doc: &Document, kind: FeatureKind, b: BodyId, z: f64, want: &[f64], tol: f64, what: &str| {
        let was = solid(&eng.recompute(doc), b);
        let (s, e) = run(&mut eng, doc, kind);
        assert!(e.is_empty(), "{what}: {e}");
        assert!(s.body(b).unwrap().problems.is_empty(), "{what}: {:?}", s.body(b).unwrap().problems);
        let now = solid(&s, b);
        assert!((now.volume - was.volume).abs() < 1e-6 * was.volume && (now.area - was.area).abs() < 1e-6 * was.area, "{what}");
        close(areas(&s, b, z), want, tol, what);
        s.body(b).unwrap().face_names.len()
    };
    // the origin's YZ plane leaves 5 x 20 of the top on one side
    let n = good(&doc, by(vec![top(a)], FaceCutter::Plane(PlaneRef::Origin(OriginPlane::YZ))), a, 10.0, &[100.0, 300.0], 1e-3, "plane");
    assert_eq!(n, 7, "only the picked face is cut");
    // a solid standing in the top: its round side cuts out a disc
    let rod = BodyId(add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "4".into(), height: "20".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["5", "2", "5"].map(String::from), op: BodyOp::NewBody, targets: vec![] }), 0);
    good(&doc, by(vec![top(a)], FaceCutter::Body(rod)), a, 10.0, &[PI * 16.0, 400.0 - PI * 16.0], 1.5, "solid");
    let side = FaceRef { body: rod, name: format!("{}:side", rod.0), hint: None };
    good(&doc, by(vec![top(a)], FaceCutter::Face { face: side.clone(), extend: false }), a, 10.0, &[PI * 16.0, 400.0 - PI * 16.0], 1.5, "round face");
    // a face that stops inside the top cuts only when it goes on past its edges
    let small = BodyId(add(&mut doc, &mut h, bx("4", "4", "20", ["3", "0", "5"])), 0);
    let wall = FaceRef { body: small, name: format!("{}:-x", small.0), hint: None };
    let cut = |extend| by(vec![top(a)], FaceCutter::Face { face: wall.clone(), extend });
    good(&doc, cut(true), a, 10.0, &[160.0, 240.0], 1e-3, "extended face");
    // (the origin planes' axes: XZ is x and z, YZ is y and z)
    let (x, y, z) = (glam::DVec3::X, glam::DVec3::Y, glam::DVec3::Z);
    let [xz, yz] = [(x, z), (y, z)].map(|(x, y)| construct_geom::Frame3 { origin: glam::DVec3::ZERO, x, y });
    // the curves three ways: a line at y = 0, z = 20, drawn on the XZ plane
    let mut sk = Sketch2d::default();
    let (o, e) = (xz.to_local(glam::DVec3::new(-10.0, 0.0, 20.0)), xz.to_local(glam::DVec3::new(20.0, 0.0, 20.0)));
    sk.add_line_xy([o.x, o.y], [e.x, e.y]);
    let line = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XZ), sk);
    let mut sl = Sketch2d::default();
    let f = yz;
    let (o, e) = (f.to_local(glam::DVec3::ZERO), f.to_local(glam::DVec3::new(0.0, -1.0, 2.0)));
    let l = sl.add_line_xy([o.x, o.y], [e.x, e.y]);
    let slope = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::YZ), sl);
    let carried = |way| FeatureKind::SplitFace { faces: vec![top(a)], sketch: Some(line), curves: vec![], way, by: None };
    good(&doc, carried(CurveWay::Closest), a, 10.0, &[160.0, 240.0], 1e-3, "closest");
    good(&doc, carried(CurveWay::Along(AxisRef::Origin(OriginAxis::Z))), a, 10.0, &[160.0, 240.0], 1e-3, "along Z");
    // down the slope it lands 5 further on: 13 x 20 and 7 x 20
    good(&doc, carried(CurveWay::Along(AxisRef::SketchLine { sketch: slope, curve: l.0 })), a, 10.0, &[140.0, 260.0], 1e-3, "along a slope");
    // round faces by planes off their middle: a ball and a ring in two, a rod's side too
    for (kind, at, n) in [
        (PrimitiveKind::Sphere { radius: "10".into() }, "3", 2),
        (PrimitiveKind::Torus { major: "20".into(), minor: "5".into() }, "2", 2),
        (PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() }, "8", 4),
    ] {
        let mut d = Document::new("round");
        let b = BodyId(add(&mut d, &mut h, FeatureKind::Primitive { kind: kind.clone(), plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] }), 0);
        let pl = add(&mut d, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: at.into() });
        let name = if n == 4 { "side" } else { "surface" };
        let face = FaceRef { body: b, name: format!("{}:{name}", b.0), hint: None };
        let got = good(&d, by(vec![face], FaceCutter::Plane(PlaneRef::Construction(pl))), b, 999.0, &[], 1.0, "round");
        assert_eq!(got, n, "{kind:?}");
    }
    // what cannot be done is said
    let (_, e) = run(&mut eng, &doc, cut(false));
    assert!(e.contains("all the way"), "{e}");
    let (_, e) = run(&mut eng, &doc, by(vec![top(a)], FaceCutter::Body(a)));
    assert!(e.contains("another body"), "{e}");
    let (_, e) = run(&mut eng, &doc, by(vec![top(a)], FaceCutter::Face { face: side, extend: true }));
    assert!(e.contains("flat face"), "{e}");
    let (_, e) = run(&mut eng, &doc, carried(CurveWay::Normal));
    assert!(!e.is_empty(), "square to the sketch the line never meets the top");
    let (_, e) = run(&mut eng, &doc, by(vec![top(a)], FaceCutter::Face { face: top(a), extend: true }));
    assert!(!e.is_empty(), "a face does not split itself");
    // a body in two lumps, a ball in the middle of a ring, is divided lump by lump
    let mut d = Document::new("lumps");
    let round = |kind, op, targets| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op, targets };
    let b = BodyId(add(&mut d, &mut h, round(PrimitiveKind::Torus { major: "20".into(), minor: "5".into() }, BodyOp::NewBody, vec![])), 0);
    add(&mut d, &mut h, round(PrimitiveKind::Sphere { radius: "10".into() }, BodyOp::Join, vec![b]));
    let was = solid(&eng.recompute(&d), b);
    let (s, e) = run(&mut eng, &d, FeatureKind::SilhouetteSplit { body: b, along: AxisRef::Origin(OriginAxis::Z), faces_only: true });
    assert!(e.is_empty(), "{e}");
    let now = solid(&s, b);
    assert!(s.body(b).unwrap().problems.is_empty() && s.body(b).unwrap().face_names.len() == 4, "{:?}", s.body(b).unwrap().face_names);
    assert!((now.volume - was.volume).abs() < 1e-6 * was.volume && (now.area - was.area).abs() < 1e-6 * was.area);
    // designs saved before there was a choice still open
    let old: FeatureKind = serde_json::from_str(r#"{"SplitFace":{"faces":[],"sketch":7}}"#).unwrap();
    assert_eq!(old, FeatureKind::SplitFace { faces: vec![], sketch: Some(FeatureId(7)), curves: vec![], way: CurveWay::Normal, by: None });
}

/// Copies along a path from anywhere on it, either way, to both sides, and by their spacing.
#[test]
fn path_pattern_starts_flips_and_spaces() {
    let mut h = History::new();
    let mut doc = Document::new("along");
    let mut line = Sketch2d::default();
    line.add_line_xy([0.0, 0.0], [100.0, 0.0]);
    let line = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), line);
    let mut ring = Sketch2d::default();
    ring.add_circle([0.0, 300.0], 50.0);
    let ring = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), ring);
    let a = BodyId(add(&mut doc, &mut h, bx("2", "2", "2", ["39", "-1", "0"])), 0);
    let mut eng = engine();
    let mut run = |sketch, count: &str, distance: &str, orient, run: PathRun| -> Result<Vec<glam::DVec3>, String> {
        let mut d = doc.clone();
        let kind = PatternKind::Path { path: PathRef { sketch, curves: vec![], edges: vec![] }, count: count.into(), distance: distance.into(), orient, run };
        let id = add(&mut d, &mut History::new(), FeatureKind::Pattern { bodies: vec![a], kind, join: false, skip: vec![] });
        let s = eng.recompute(&d);
        match s.status[&id].errors.first() {
            Some(e) => Err(e.clone()),
            None => Ok((0..).map_while(|k| s.body(BodyId(id, k)).map(|_| solid(&s, BodyId(id, k)).centroid)).collect()),
        }
    };
    let at = |start: &str| PathRun { start: start.into(), ..Default::default() };
    // where the copies of a cube at x = 40 stand along the line
    for (what, count, distance, r, want) in [
        ("from 0.4 to the end", "4", "", at("0.4"), vec![60.0, 80.0, 100.0]),
        ("from 0.4 back to the start", "3", "", PathRun { flip: true, ..at("0.4") }, vec![20.0, 0.0]),
        ("extent", "4", "30", at("0.4"), vec![50.0, 60.0, 70.0]),
        ("spacing", "4", "15", PathRun { gaps: true, ..at("0.4") }, vec![55.0, 70.0, 85.0]),
        ("spacing, flipped", "3", "15", PathRun { gaps: true, flip: true, ..at("0.4") }, vec![25.0, 10.0]),
        ("both sides", "5", "20", PathRun { both: true, gaps: true, ..at("0.4") }, vec![60.0, 20.0, 80.0, 0.0]),
        // five over 80: the nearer end, 40 away, sets the step
        ("both sides, as far as it goes", "5", "", PathRun { both: true, ..at("0.4") }, vec![60.0, 20.0, 80.0, 0.0]),
        ("both sides, flipped", "4", "60", PathRun { both: true, flip: true, ..at("0.4") }, vec![20.0, 60.0, 0.0]),
    ] {
        let got = run(line, count, distance, false, r).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(got.len() == want.len() && got.iter().zip(&want).all(|(g, w)| (*g - glam::DVec3::new(*w, 0.0, 1.0)).length() < 1e-6), "{what}: {got:?} vs {want:?}");
    }
    // round a ring from a quarter of the way on, past its start: the moves go from the ring's
    // top (0, 350) to its left, bottom and right, or the other way round
    for (flip, want) in [(false, [[-50.0, -50.0], [0.0, -100.0], [50.0, -50.0]]), (true, [[50.0, -50.0], [0.0, -100.0], [-50.0, -50.0]])] {
        let got = run(ring, "4", "", false, PathRun { flip, ..at("0.25") }).unwrap();
        assert!(got.len() == 3 && got.iter().zip(want).all(|(g, [x, y])| (*g - glam::DVec3::new(40.0 + x, y, 1.0)).length() < 1e-6), "{got:?}");
    }
    // turning with it: a half turn about the ring's middle takes (40, 0) to (-40, 600)
    let got = run(ring, "2", "", true, at("0.25")).unwrap();
    assert!((got[0] - glam::DVec3::new(-40.0, 600.0, 1.0)).length() < 1e-6, "{got:?}");
    for (count, distance, r, says) in [
        ("4", "", at("1.2"), "0 to 1"),
        ("3", "", at("1"), "no path left"),
        ("3", "", PathRun { both: true, ..at("") }, "no path left"),
        ("3", "40", PathRun { gaps: true, ..at("0.4") }, "past the end"),
        ("4", "40", PathRun { gaps: true, ..at("0.4") }, "would span 120"),
    ] {
        let e = run(line, count, distance, false, r).err().unwrap_or_default();
        assert!(e.contains(says), "{says}: {e}");
    }
}

/// A component repeated in a pattern: its copies are components, follow the original, come
/// and go with the count, and take its material.
#[test]
fn component_pattern_follows_its_count() {
    let (mut doc, mut h) = (Document::new("rack"), History::new());
    let arm = BodyId(add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"])), 0);
    let pin = BodyId(add(&mut doc, &mut h, bx("4", "4", "20", ["3", "3", "10"])), 0);
    let base = BodyId(add(&mut doc, &mut h, bx("5", "5", "5", ["-50", "0", "0"])), 0);
    let comp = |n: &str, b, p: &str| construct_model::component::Component { name: n.into(), bodies: vec![b], part_number: format!("P-{n}"), properties: vec![Property { name: "Vendor".into(), value: n.into(), listed: true }], parent: p.into(), ..Default::default() };
    h.apply(&mut doc, &Command::SetComponents { components: vec![comp("Arm", arm, ""), comp("Pin", pin, "Arm"), comp("Base", base, "")] }).unwrap();
    let count = |expr: &str| Command::SetParam { name: "count".into(), expr: expr.into(), comment: String::new() };
    h.apply(&mut doc, &count("3")).unwrap();
    let kind = |skip| FeatureKind::OccurrencePattern {
        bodies: vec![arm, pin],
        kind: PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "count".into(), spacing: "30".into(), second: None, spread: Default::default() },
        skip,
    };
    let names = |d: &Document| -> Vec<String> { d.components.iter().map(|c| format!("{}<{}", c.name, c.parent)).collect() };
    let id = add(&mut doc, &mut h, kind(vec![]));
    assert_eq!(names(&doc), ["Arm<", "Pin<Arm", "Base<", "Arm:2<", "Pin:2<Arm:2", "Arm:3<", "Pin:3<Arm:3"]);
    assert_eq!(doc.components[4].part_number, "P-Pin");
    assert_eq!(doc.components[4].properties[0].value, "Pin");
    let b = |i: u32| BodyId(id, i);
    let mut eng = engine();
    let near = |s: &engine::Scene, b, x: f64, z: f64| assert!(solid(s, b).centroid.distance(glam::DVec3::new(x, 5.0, z)) < 1e-6, "{b:?} {}", solid(s, b).centroid);
    let s = eng.recompute(&doc);
    assert_eq!((s.errors(), s.bodies.len()), (0, 7), "{:?}", s.status);
    near(&s, b(0), 35.0, 5.0);
    near(&s, b(1), 35.0, 20.0);
    near(&s, b(2), 65.0, 5.0);
    near(&s, b(3), 65.0, 20.0);
    assert_eq!((doc.original(b(3)), doc.alike(pin)), (pin, vec![pin, b(1), b(3)]));
    // what is done to the original later is done to every copy
    let m = |d: &mut Document, h: &mut History| add(d, h, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "2".into(), y: "2".into(), z: "30".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["4", "4", "0"].map(String::from), op: BodyOp::Cut, targets: vec![pin] });
    m(&mut doc, &mut h);
    let s = eng.recompute(&doc);
    for p in [pin, b(1), b(3)] {
        assert!((solid(&s, p).volume - 240.0).abs() < 1e-6, "{p:?} {}", solid(&s, p).volume);
    }
    // looks and what else is told about the original go along, also to copies to come
    h.apply(&mut doc, &Command::SetBodyColour { body: pin, rgb: [0.9, 0.1, 0.1] }).unwrap();
    assert!(doc.body_appearance.contains_key(&b(3)));
    h.apply(&mut doc, &count("5")).unwrap();
    assert_eq!(names(&doc)[7..], ["Arm:4<", "Pin:4<Arm:4", "Arm:5<", "Pin:5<Arm:5"]);
    assert!(doc.body_appearance.contains_key(&b(7)));
    let s = eng.recompute(&doc);
    assert_eq!((s.errors(), s.bodies.len()), (0, 11));
    near(&s, b(6), 125.0, 5.0);
    // a copy's component taken apart by hand stays so when others come and go
    let mut cs = doc.components.clone();
    construct_model::component::dissolve(&mut cs, "Pin:2").unwrap();
    h.apply(&mut doc, &Command::SetComponents { components: cs }).unwrap();
    h.apply(&mut doc, &count("2")).unwrap();
    assert_eq!(names(&doc), ["Arm<", "Pin<Arm", "Base<", "Arm:2<"]);
    assert_eq!(eng.recompute(&doc).bodies.len(), 5);
    h.undo(&mut doc);
    assert_eq!(doc.components.len(), 10, "one step back brings them back");
    // leaving out the second copy, then the pattern deleted
    h.apply(&mut doc, &Command::EditFeature { id, kind: kind(vec![3]) }).unwrap();
    assert!(!names(&doc).iter().any(|n| n.contains(":3")) && names(&doc).iter().any(|n| n == "Pin:4<Arm:4"), "{:?}", names(&doc));
    let s = eng.recompute(&doc);
    assert!(s.errors() == 0 && s.body(b(2)).is_none() && s.body(b(4)).is_some());
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![id], cascade: true }).unwrap();
    assert_eq!(names(&doc), ["Arm<", "Pin<Arm", "Base<"]);
}

fn patch(edges: Vec<EdgeRef>, meet: Meeting, through: Vec<FeatureId>) -> FeatureKind {
    FeatureKind::BoundaryPatch { edges, meet, flip: false, own: vec![], through }
}

/// The edges of a body whose every point passes a test.
fn edges_on(s: &engine::Scene, body: BodyId, on: impl Fn([f32; 3]) -> bool) -> Vec<EdgeRef> {
    let b = s.body(body).unwrap();
    b.mesh.edges.iter().zip(&b.edge_names).filter(|((_, p), _)| p.iter().all(|p| on(*p))).map(|(_, n)| EdgeRef { body, name: n.clone(), hint: None }).collect()
}

/// A patch over the hole in a ball cut off flat: it lies flat, runs on from the ball, or bends
/// with it, and then it is the ball again; and it goes through points and curves given.
#[test]
fn patches_run_on_from_their_faces_and_pass_through_points() {
    let (mut doc, mut h) = (Document::new("dome"), History::new());
    // a ball of 10 as a surface, what stands above z 8 cut away: a rim of radius 6
    let ball = BodyId(add(&mut doc, &mut h, FeatureKind::SurfacePrimitive { kind: PrimitiveKind::Sphere { radius: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from) }), 0);
    let at8 = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "8".into() });
    add(&mut doc, &mut h, FeatureKind::Trim { body: ball, tool: TrimTool::Plane(PlaneRef::Construction(at8)), flip: false });
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let rim = edges_on(&s, ball, |p| (p[2] - 8.0).abs() < 1e-4);
    assert!(!rim.is_empty());
    // the highest point, and the steepest lean of the patch's rim off the ball's own
    let shape = |s: &engine::Scene, b: BodyId| {
        let m = &s.body(b).unwrap().mesh;
        let (mut top, mut off) = (f64::MIN, 0.0f64);
        for (p, n) in m.positions.iter().zip(&m.normals) {
            let (p, n) = (glam::Vec3::from(*p).as_dvec3(), glam::Vec3::from(*n).as_dvec3());
            top = top.max(p.z);
            if (p.z - 8.0).abs() < 1e-3 && (p.truncate().length() - 6.0).abs() < 2e-3 {
                off = off.max((n.normalize().dot(p.normalize()).abs().min(1.0)).acos());
            }
        }
        (top, off)
    };
    let id = add(&mut doc, &mut h, patch(rim.clone(), Meeting::Touch, vec![]));
    let b = BodyId(id, 0);
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!((sheet_area(&s, b) - 36.0 * PI).abs() < 1e-6);
    // no patch bends with the ball all the way round here, and it says so
    h.apply(&mut doc, &Command::EditFeature { id, kind: patch(rim.clone(), Meeting::Curvature, vec![]) }).unwrap();
    let s = e.recompute(&doc);
    assert!(s.status[&id].errors[0].contains("let it be tangent"), "{:?}", s.status[&id]);
    {
        let meet = Meeting::Tangent;
        h.apply(&mut doc, &Command::EditFeature { id, kind: patch(rim.clone(), meet, vec![]) }).unwrap();
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{meet:?} {:?}", s.status[&id]);
        assert!(s.status[&id].warnings.is_empty(), "{meet:?} {:?}", s.status[&id]);
        let (top, off) = shape(&s, b);
        assert!(off < 5e-3, "{meet:?} leaves the ball at {off}");
        // the least bent surface leaving the rim at the ball's slope, 6/8, is the paraboloid
        // 2.25 high
        assert!((top - 10.25).abs() < 0.01, "{top}");
        let want = 2.0 * PI * 64.0 / 3.0 * (1.5625f64.powf(1.5) - 1.0);
        assert!((sheet_area(&s, b) - want).abs() < 0.02, "{} for {want}", sheet_area(&s, b));
    }
    // closed up, the two hold the ball less its cap, and half of 36 pi times 2.25
    let sewn = add(&mut doc, &mut h, FeatureKind::Stitch { bodies: vec![ball, b], tolerance: "0.01".into() });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let want = 4000.0 * PI / 3.0 - PI * 4.0 * (30.0 - 2.0) / 3.0 + 18.0 * PI * 2.25;
    assert!((solid(&s, ball).volume - want).abs() < 0.05, "{} for {want}", solid(&s, ball).volume);
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![sewn], cascade: true }).unwrap();
    // an older design's yes or no still opens
    let old: FeatureKind = serde_json::from_value(serde_json::json!({"BoundaryPatch": {"edges": [], "tangent": true}})).unwrap();
    assert_eq!(old, patch(vec![], Meeting::Tangent, vec![]));

    // an open box 20 square: its lid goes through a point 5 up over its middle
    let cube = BodyId(add(&mut doc, &mut h, bx("20", "20", "10", ["50", "0", "0"])), 0);
    let s = e.recompute(&doc);
    let top = edges_on(&s, cube, |p| (p[2] - 10.0).abs() < 1e-4);
    assert_eq!(top.len(), 4);
    let at15 = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "15".into() });
    let mut sk = Sketch2d::default();
    sk.add_point(60.0, 10.0);
    let dot = sketch_on(&mut doc, &mut h, PlaneRef::Construction(at15), sk);
    let lid = add(&mut doc, &mut h, patch(top.clone(), Meeting::Touch, vec![dot]));
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let peak = |s: &engine::Scene| s.body(BodyId(lid, 0)).unwrap().mesh.positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max) as f64;
    assert!((peak(&s) - 15.0).abs() < 0.02, "{}", peak(&s));
    // a line 3 up across it lies in it
    let at13 = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "13".into() });
    let mut sk = Sketch2d::default();
    sk.add_line_xy([57.0, 10.0], [63.0, 10.0]);
    let rail = sketch_on(&mut doc, &mut h, PlaneRef::Construction(at13), sk);
    let index = doc.features.iter().position(|f| f.id == lid).unwrap();
    for (i, id) in [at13, rail].into_iter().enumerate() {
        h.apply(&mut doc, &Command::MoveFeature { id, to: index + i }).unwrap();
    }
    h.apply(&mut doc, &Command::EditFeature { id: lid, kind: patch(top.clone(), Meeting::Touch, vec![rail]) }).unwrap();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    for x in [57.5, 60.0, 62.5] {
        let m = &s.body(BodyId(lid, 0)).unwrap().mesh;
        let near = m.indices.chunks(3).filter_map(|t| {
            let [a, b, c] = [0, 1, 2].map(|i| glam::Vec3::from(m.positions[t[i] as usize]).as_dvec3());
            let at = glam::DVec2::new(x, 10.0);
            let w = |p: glam::DVec3, q: glam::DVec3| (q.truncate() - p.truncate()).perp_dot(at - p.truncate());
            let (u, v, k) = (w(b, c), w(c, a), w(a, b));
            let all = u + v + k;
            (all.abs() > 1e-12 && [u, v, k].iter().all(|q| q / all > -1e-9)).then(|| (a.z * u + b.z * v + c.z * k) / all)
        });
        let z = near.fold(f64::MIN, f64::max);
        assert!((z - 13.0).abs() < 0.03, "{x}: {z}");
    }
    // what lies outside the opening is refused by name
    let mut sk = Sketch2d::default();
    sk.add_point(90.0, 10.0);
    let far = sketch_on(&mut doc, &mut h, PlaneRef::Construction(at15), sk);
    let bad = add(&mut doc, &mut h, patch(top, Meeting::Touch, vec![far]));
    assert!(e.recompute(&doc).status[&bad].errors[0].contains("outside the opening"), "{:?}", e.recompute(&doc).status[&bad]);
}

/// Untrim against areas worked out by hand: holes, the outside, both, one hole of two, and round
/// faces.
#[test]
fn untrim_makes_faces_whole() {
    let (mut doc, mut h) = (Document::new("whole"), History::new());
    // an L, 30 by 20 with a 10 by 10 corner out, and two round holes of radius 2
    let mut sk = Sketch2d::default();
    let c = [[0.0, 0.0], [30.0, 0.0], [30.0, 10.0], [20.0, 10.0], [20.0, 20.0], [0.0, 20.0]];
    let ids: Vec<u32> = c.iter().map(|q| sk.add_point(q[0], q[1])).collect();
    for i in 0..6 {
        sk.add_line(ids[i], ids[(i + 1) % 6]);
    }
    for x in [5.0, 12.0] {
        sk.add_circle([x, 5.0], 2.0);
    }
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), sk);
    let outer = doc.features.len();
    let sheet = BodyId(add(&mut doc, &mut h, FeatureKind::Patch { sketch: sk, profiles: vec![] }), 0);
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{outer} {:?}", s.status);
    // the sketch's two discs are patched as well: take the face with the holes in it
    let b = s.body(sheet).unwrap();
    let l = face_at(&s, sheet, [1.0, 1.0, 0.0]);
    let others: Vec<FaceRef> = b.face_names.iter().filter(|n| **n != l.name).map(|n| FaceRef { body: sheet, name: n.clone(), hint: None }).collect();
    if !others.is_empty() {
        add(&mut doc, &mut h, FeatureKind::DeleteFace { faces: others });
    }
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let hole = 4.0 * PI;
    assert!((sheet_area(&s, sheet) - (500.0 - 2.0 * hole)).abs() < 1e-6, "{}", sheet_area(&s, sheet));
    let near = |x: f32| move |p: [f32; 3]| ((p[0] - x).hypot(p[1] - 5.0) - 2.0).abs() < 1e-3;
    let one = edges_on(&s, sheet, near(5.0));
    assert!(!one.is_empty());
    let kind = |what, edges: &[EdgeRef], distance: &str| FeatureKind::Untrim { faces: vec![l.clone()], what, edges: edges.to_vec(), distance: distance.into() };
    let id = add(&mut doc, &mut h, kind(UntrimLoops::All, &[], ""));
    for (what, edges, distance, want) in [
        (UntrimLoops::All, &[][..], "", 600.0),
        (UntrimLoops::Inside, &[], "", 500.0),
        (UntrimLoops::Outside, &[], "", 600.0 - 2.0 * hole),
        (UntrimLoops::All, &[], "5", 40.0 * 30.0),
        (UntrimLoops::Picked, &one[..], "", 500.0 - hole),
    ] {
        h.apply(&mut doc, &Command::EditFeature { id, kind: kind(what, edges, distance) }).unwrap();
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{what:?} {distance}: {:?}", s.status[&id]);
        assert!((sheet_area(&s, sheet) - want).abs() < 1e-6, "{what:?} {distance}: {} for {want}", sheet_area(&s, sheet));
        let b = s.body(sheet).unwrap();
        assert!(b.problems.is_empty() && b.face_names == [l.name.clone()], "{:?} {:?}", b.problems, b.face_names);
        assert!(b.mesh.normals.iter().all(|n| n[2] > 0.99), "{what:?} faces as it did");
    }
    // picked, and nothing picked yet: the face stays as it was, its openings there to click
    h.apply(&mut doc, &Command::EditFeature { id, kind: kind(UntrimLoops::Picked, &[], "") }).unwrap();
    let s = e.recompute(&doc);
    assert!(s.status[&id].errors[0].contains("click an edge") && (sheet_area(&s, sheet) - (500.0 - 2.0 * hole)).abs() < 1e-6);
    h.apply(&mut doc, &Command::EditFeature { id, kind: kind(UntrimLoops::All, &[], "") }).unwrap();
    // a tube of radius 5, 20 high, cut off aslant: whole again it is the tube up to its highest point
    let tube = BodyId(add(&mut doc, &mut h, FeatureKind::SurfacePrimitive { kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["100", "0", "0"].map(String::from) }), 0);
    let slant = add(&mut doc, &mut h, FeatureKind::ConstructionPlaneBy { def: PlaneDef::ThreePoints(["95", "0", "8"].map(String::from), ["105", "0", "16"].map(String::from), ["95", "10", "8"].map(String::from)) });
    add(&mut doc, &mut h, FeatureKind::Trim { body: tube, tool: TrimTool::Plane(PlaneRef::Construction(slant)), flip: false });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let cut = sheet_area(&s, tube);
    assert!((cut - 10.0 * PI * 12.0).abs() < 1e-3 || (cut - 10.0 * PI * 8.0).abs() < 1e-3, "{cut}");
    let wall = FaceRef { body: tube, name: s.body(tube).unwrap().face_names[0].clone(), hint: None };
    let up = s.body(tube).unwrap().mesh.positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max) as f64;
    let low = s.body(tube).unwrap().mesh.positions.iter().map(|p| p[2]).fold(f32::MAX, f32::min) as f64;
    let id = add(&mut doc, &mut h, FeatureKind::Untrim { faces: vec![wall.clone()], what: UntrimLoops::All, edges: vec![], distance: String::new() });
    for (d, more) in [("", 0.0), ("2", 4.0)] {
        h.apply(&mut doc, &Command::EditFeature { id, kind: FeatureKind::Untrim { faces: vec![wall.clone()], what: UntrimLoops::All, edges: vec![], distance: d.into() } }).unwrap();
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status[&id]);
        let want = 10.0 * PI * (up - low + more);
        assert!((sheet_area(&s, tube) - want).abs() < 1e-3, "{d}: {} for {want}", sheet_area(&s, tube));
        let m = &s.body(tube).unwrap().mesh;
        assert!(m.positions.iter().zip(&m.normals).all(|(p, n)| (p[0] - 100.0) * n[0] + p[1] * n[1] > 4.9), "it faces out, as before");
    }
    // a free-form sheet with a corner cut off is the whole sheet again, seen from the same side
    let ids: Vec<FeatureId> = [(0.0, 0.0, 3.0), (10.0, 4.0, 1.0), (20.0, 0.0, 2.0)].into_iter().map(|(y, z0, z1)| {
        let pl = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XZ), offset: format!("{y}") });
        let mut sk = Sketch2d::default();
        sk.add_line_xy([300.0, z0], [320.0, z1]);
        sketch_on(&mut doc, &mut h, PlaneRef::Construction(pl), sk)
    }).collect();
    let free = BodyId(add(&mut doc, &mut h, FeatureKind::SurfaceLoft { sections: ids.iter().map(|i| (*i, vec![])).collect(), ruled: false, closed: false, rails: vec![] }), 0);
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let full = sheet_area(&s, free);
    let up = |s: &engine::Scene| s.body(free).unwrap().mesh.normals.iter().all(|n| n[2] > 0.0);
    let (was_up, y) = (up(&s), s.body(free).unwrap().mesh.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max));
    let corner = BodyId(add(&mut doc, &mut h, bx("10", "14", "20", ["295", &format!("{}", y - 7.0), "-5"])), 0);
    add(&mut doc, &mut h, FeatureKind::Trim { body: free, tool: TrimTool::Body(corner), flip: false });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!(sheet_area(&s, free) < full - 30.0, "{} of {full}", sheet_area(&s, free));
    let f = FaceRef { body: free, name: s.body(free).unwrap().face_names[0].clone(), hint: None };
    let id = add(&mut doc, &mut h, FeatureKind::Untrim { faces: vec![f], what: UntrimLoops::All, edges: vec![], distance: String::new() });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status[&id]);
    assert!((sheet_area(&s, free) - full).abs() < 1e-4 && up(&s) == was_up, "{} for {full}", sheet_area(&s, free));
    assert!(s.body(free).unwrap().problems.is_empty());
    // a solid, and a face with nothing to fill, say so
    let cube = BodyId(add(&mut doc, &mut h, bx("5", "5", "5", ["200", "0", "0"])), 0);
    let s = e.recompute(&doc);
    let f = FaceRef { body: cube, name: s.body(cube).unwrap().face_names[0].clone(), hint: None };
    let bad = add(&mut doc, &mut h, FeatureKind::Untrim { faces: vec![f], what: UntrimLoops::All, edges: vec![], distance: String::new() });
    let none = add(&mut doc, &mut h, FeatureKind::Untrim { faces: vec![wall], what: UntrimLoops::Inside, edges: vec![], distance: String::new() });
    let s = e.recompute(&doc);
    assert!(s.status[&bad].errors[0].contains("solid") && s.status[&none].errors[0].contains("nothing to fill"), "{:?} {:?}", s.status[&bad], s.status[&none]);
}

/// Ruled surfaces against areas worked out by hand: round a square and an L, rounded and mitred,
/// leaned, on round and slanted rims, along a direction, and joined on.
#[test]
fn ruled_surfaces_stand_on_edges() {
    let (mut doc, mut h) = (Document::new("ruled"), History::new());
    let cube = BodyId(add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "0"])), 0);
    // an L of 20 with a 10 square out of its corner, 10 high
    let mut sk = Sketch2d::default();
    let c = [[40.0, 0.0], [60.0, 0.0], [60.0, 10.0], [50.0, 10.0], [50.0, 20.0], [40.0, 20.0]];
    let ids: Vec<u32> = c.iter().map(|q| sk.add_point(q[0], q[1])).collect();
    for i in 0..6 {
        sk.add_line(ids[i], ids[(i + 1) % 6]);
    }
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), sk);
    let sheet = BodyId(add(&mut doc, &mut h, FeatureKind::Patch { sketch: sk, profiles: vec![] }), 0);
    let tube = |doc: &mut Document, h: &mut History, x: &str| BodyId(add(doc, h, FeatureKind::SurfacePrimitive { kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x, "0", "0"].map(String::from) }), 0);
    let (round, cut) = (tube(&mut doc, &mut h, "100"), tube(&mut doc, &mut h, "130"));
    let slant = add(&mut doc, &mut h, FeatureKind::ConstructionPlaneBy { def: PlaneDef::ThreePoints(["125", "0", "8"].map(String::from), ["135", "0", "16"].map(String::from), ["125", "10", "8"].map(String::from)) });
    add(&mut doc, &mut h, FeatureKind::Trim { body: cut, tool: TrimTool::Plane(PlaneRef::Construction(slant)), flip: false });
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let top = edges_on(&s, cube, |p| (p[2] - 10.0).abs() < 1e-4);
    let front = edges_on(&s, cube, |p| (p[2] - 10.0).abs() < 1e-4 && p[1].abs() < 1e-4);
    let ell = edges_on(&s, sheet, |_| true);
    let rim = edges_on(&s, round, |p| (p[2] - 20.0).abs() < 1e-4);
    let bevel = edges_on(&s, cut, |p| (p[2] - 8.0 - 0.8 * (p[0] - 125.0)).abs() < 1e-3);
    assert_eq!((top.len(), front.len(), ell.len(), rim.len()), (4, 1, 6, 1));
    assert!(!bevel.is_empty());
    let kind = |edges: &[EdgeRef], way: RuledWay, d: &str, a: &str, flip, mitred| FeatureKind::Ruled { edges: edges.to_vec(), way, distance: d.into(), angle: a.into(), flip, mitred, join: false, sketch: None, curves: vec![] };
    use RuledWay::{Along, Normal, Tangent};
    let id = add(&mut doc, &mut h, kind(&top, Tangent, "5", "", false, false));
    let b = BodyId(id, 0);
    // square to a round wall cut aslant, at (5 cos a, 5 sin a, 4 cos a) and out from there
    let spiral = (0..20000).map(|i| {
        let a = (i as f64 + 0.5) / 20000.0 * 2.0 * PI;
        let (n, f) = (200, |q: f64| ((5.0 + q).powi(2) + (4.0 * a.sin()).powi(2)).sqrt());
        (0..n).map(|k| f((k as f64 + 0.5) / n as f64 * 3.0) * 3.0 / n as f64).sum::<f64>()
    }).sum::<f64>() * 2.0 * PI / 20000.0;
    let z = || Along(AxisRef::Origin(OriginAxis::Z));
    for (what, k, want, near) in [
        ("round the top, rounded", kind(&top, Tangent, "5", "", false, false), 200.0 + 25.0 * PI, 1e-6),
        ("round the top, mitred", kind(&top, Tangent, "5", "", false, true), 300.0, 1e-6),
        ("on up from the walls", kind(&top, Tangent, "5", "", true, false), 200.0, 1e-6),
        ("square to the top", kind(&top, Normal, "5", "", false, false), 200.0, 1e-6),
        ("leaned out, mitred", kind(&top, Normal, "5", "45 deg", false, true), 2.0 * (20.0 + 10.0 / 2f64.sqrt()) * 5.0, 1e-6),
        ("round an L, rounded", kind(&ell, Tangent, "2", "", false, false), 160.0 - 4.0 + 5.0 * PI, 1e-6),
        ("round an L, mitred", kind(&ell, Tangent, "2", "", false, true), 176.0, 1e-6),
        ("on up a tube", kind(&rim, Tangent, "3", "", false, false), 30.0 * PI, 1e-4),
        ("out from a tube", kind(&rim, Normal, "3", "", false, false), 39.0 * PI, 1e-4),
        ("a funnel on a tube", kind(&rim, Tangent, "3", "30 deg", false, false), 34.5 * PI, 1e-4),
        ("along an axis", kind(&front, z(), "5", "", false, false), 50.0, 1e-6),
        ("up a slanted rim", kind(&bevel, z(), "3", "", false, false), 30.0 * PI, 1e-3),
        ("out from a slanted rim", kind(&bevel, Normal, "3", "", false, false), spiral, 2e-3),
    ] {
        h.apply(&mut doc, &Command::EditFeature { id, kind: k }).unwrap();
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{what}: {:?}", s.status[&id]);
        assert!((sheet_area(&s, b) - want).abs() < near, "{what}: {} for {want}", sheet_area(&s, b));
        assert!(s.body(BodyId(id, 1)).is_none() && s.body(b).unwrap().problems.is_empty(), "{what}: {:?}", s.body(b).unwrap().problems);
        // round the flat tops it faces up, as they do; round the walls, outwards
        let up = s.body(b).unwrap().mesh.normals.iter().map(|n| n[2]).fold(f32::MAX, f32::min);
        match what {
            "round the top, rounded" | "round the top, mitred" | "round an L, rounded" | "round an L, mitred" => assert!(up > 0.99, "{what}: {up}"),
            "on up a tube" | "a funnel on a tube" | "up a slanted rim" => {
                let x = if what == "up a slanted rim" { 130.0 } else { 100.0 };
                let m = &s.body(b).unwrap().mesh;
                assert!(m.positions.iter().zip(&m.normals).all(|(p, n)| (p[0] - x) * n[0] + p[1] * n[1] > 0.0), "{what}");
            }
            _ => {}
        }
    }
    // what cannot be made says why
    for (k, why) in [
        (kind(&ell, Tangent, "11", "", false, false), "too long"),
        (kind(&front, Along(AxisRef::Origin(OriginAxis::X)), "5", "", false, false), "along an edge"),
        (kind(&rim, Normal, "6", "180 deg", false, false), "past the middle"),
        (kind(&rim, Tangent, "6", "-90 deg", false, false), "past the middle"),
        (FeatureKind::Ruled { edges: front.clone(), way: Normal, distance: "5".into(), angle: String::new(), flip: false, mitred: false, join: true, sketch: None, curves: vec![] }, "solid"),
    ] {
        h.apply(&mut doc, &Command::EditFeature { id, kind: k }).unwrap();
        let st = e.recompute(&doc).status[&id].clone();
        assert!(st.errors.first().is_some_and(|e| e.contains(why)), "{why}: {st:?}");
    }
    // two edges that do not meet are two bodies
    let ends = [edges_on(&s, cube, |p| (p[2] - 10.0).abs() < 1e-4 && p[1].abs() < 1e-4), edges_on(&s, cube, |p| (p[2] - 10.0).abs() < 1e-4 && (p[1] - 10.0).abs() < 1e-4)].concat();
    h.apply(&mut doc, &Command::EditFeature { id, kind: kind(&ends, Normal, "5", "", false, false) }).unwrap();
    let s = e.recompute(&doc);
    assert!(s.errors() == 0 && (0..2).all(|i| (sheet_area(&s, BodyId(id, i)) - 50.0).abs() < 1e-6), "{:?}", s.status[&id]);
    // joined to the sheet it stands on, the faces it had keep their names
    let was = s.body(sheet).unwrap().face_names.clone();
    let wall = edges_on(&s, sheet, |p| p[1].abs() < 1e-4);
    assert_eq!(wall.len(), 1);
    h.apply(&mut doc, &Command::EditFeature { id, kind: FeatureKind::Ruled { edges: wall, way: Normal, distance: "4".into(), angle: String::new(), flip: false, mitred: false, join: true, sketch: None, curves: vec![] } }).unwrap();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status[&id]);
    assert!((sheet_area(&s, sheet) - 380.0).abs() < 1e-6 && s.body(b).is_none(), "{}", sheet_area(&s, sheet));
    let names = &s.body(sheet).unwrap().face_names;
    assert!(names.len() == 2 && names.contains(&was[0]), "{was:?} {names:?}");
}

/// Several features mirrored and patterned in one step, in the order they were made in.
#[test]
fn several_features_repeat_together() {
    let (mut doc, mut h) = (Document::new("several"), History::new());
    let plate = add(&mut doc, &mut h, bx("100", "40", "10", ["-50", "0", "0"]));
    let body = BodyId(plate, 0);
    let on = |k: FeatureKind, op: BodyOp| match k {
        FeatureKind::Primitive { kind, plane, origin, .. } => FeatureKind::Primitive { kind, plane, origin, op, targets: vec![body] },
        _ => unreachable!(),
    };
    // a post of 10 x 10 x 5 on the plate, then a 4 x 4 hole down through it, 9 deep
    let post = add(&mut doc, &mut h, on(bx("10", "10", "5", ["20", "10", "10"]), BodyOp::Join));
    let hole = add(&mut doc, &mut h, on(bx("4", "4", "9", ["23", "13", "6"]), BodyOp::Cut));
    let m = add(&mut doc, &mut h, FeatureKind::FeatureMirror { feature: hole, also: vec![post, hole], body, plane: PlaneRef::Origin(OriginPlane::YZ), faces: None });
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let one = 500.0 - 144.0;
    let got = solid(&s, body);
    // picked the other way round: the hole still goes through the post it was made in
    assert!((got.volume - (40000.0 + 2.0 * one)).abs() < 1e-6, "{}", got.volume);
    assert!(got.centroid.x.abs() < 1e-9);
    assert!(doc.feature(m).unwrap().kind.depends_on().is_superset(&[plate, post, hole].into()));
    // rows of both, following the hole's depth
    let kind = PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "3".into(), spacing: "-20".into(), second: None, spread: Default::default() };
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![m], cascade: false }).unwrap();
    let m = add(&mut doc, &mut h, FeatureKind::FeaturePattern { feature: post, also: vec![hole], body, kind, faces: None, skip: vec![2] });
    h.apply(&mut doc, &Command::EditFeature { id: hole, kind: on(bx("4", "4", "7", ["23", "13", "8"]), BodyOp::Cut) }).unwrap();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert_eq!(s.status[&m].copies.len(), 2);
    assert!((volume(&s, body) - (40000.0 + 2.0 * (500.0 - 112.0))).abs() < 1e-6);
    let json = serde_json::to_string(&doc).unwrap();
    assert_eq!(serde_json::from_str::<Document>(&json).unwrap(), doc);
    // one that did nothing to the body is named
    let far = add(&mut doc, &mut h, bx("5", "5", "5", ["200", "0", "0"]));
    let bad = add(&mut doc, &mut h, FeatureKind::FeatureMirror { feature: post, also: vec![far], body, plane: PlaneRef::Origin(OriginPlane::YZ), faces: None });
    let s = e.recompute(&doc);
    assert!(s.status[&bad].errors[0].contains(&doc.feature(far).unwrap().name), "{:?}", s.status[&bad]);
}

/// Construction planes and axes have mirror images that other features can use.
#[test]
fn construction_planes_and_axes_are_mirrored() {
    let (mut doc, mut h) = (Document::new("planes"), History::new());
    let p = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "12".into() });
    let m = add(&mut doc, &mut h, FeatureKind::ConstructionPattern { of: p, kind: PatternKind::Mirror { plane: PlaneRef::Origin(OriginPlane::XY) }, skip: vec![] });
    let mut sk = Sketch2d::default();
    sk.add_rectangle([1.0, 2.0], [4.0, 8.0]);
    let image = sketch_on(&mut doc, &mut h, PlaneRef::Copy(m, 2), sk.clone());
    let there = sketch_on(&mut doc, &mut h, PlaneRef::Construction(p), sk);
    let out = |doc: &mut Document, h: &mut History, sketch| {
        BodyId(add(doc, h, FeatureKind::Extrude { sketch, profiles: vec![], extent: Extent::Distance("5".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None }), 0)
    };
    let (image, there) = (out(&mut doc, &mut h, image), out(&mut doc, &mut h, there));
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let (a, b) = (solid(&s, image), solid(&s, there));
    // the same sketch on it lies opposite the first one, 12 below the mirror
    let seen = |m: &construct_geom::MassProps| [m.centroid.x, m.centroid.y].map(|v| (v * 1e9).round());
    assert_eq!(seen(&a), seen(&b));
    assert!((s.plane_copies[&(m, 2)].origin.z + 12.0).abs() < 1e-12);
    assert!((a.bbox_min.z + 12.0).abs() < 1e-6 || (a.bbox_max.z + 12.0).abs() < 1e-6, "{a:?}");
    // an axis, in a plane that moves
    let x = add(&mut doc, &mut h, FeatureKind::ConstructionAxis { def: AxisDef::PlanesIntersect(PlaneRef::Construction(p), PlaneRef::Origin(OriginPlane::XZ)) });
    let base = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "20".into() });
    let mx = add(&mut doc, &mut h, FeatureKind::ConstructionPattern { of: x, kind: PatternKind::Mirror { plane: PlaneRef::Construction(base) }, skip: vec![] });
    assert!(doc.feature(mx).unwrap().kind.depends_on().is_superset(&[x, base].into()));
    assert!((e.recompute(&doc).axis_copies[&(mx, 2)].0.z - 28.0).abs() < 1e-12);
    h.apply(&mut doc, &Command::EditFeature { id: base, kind: FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "30".into() } }).unwrap();
    assert!((e.recompute(&doc).axis_copies[&(mx, 2)].0.z - 48.0).abs() < 1e-12);
}

/// A surface and its mirror image become one where they meet, a solid if that closes it, and
/// stay two where they do not meet.
#[test]
fn mirrored_surfaces_are_sewn() {
    let (mut doc, mut h) = (Document::new("sewn"), History::new());
    // a tube wall open at both ends and at x = 0: three sides of a rectangle, 8 high
    let mut sk = Sketch2d::default();
    let p = [[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]].map(|[x, y]| sk.add_point(x, y));
    for w in p.windows(2) {
        sk.add_line(w[0], w[1]);
    }
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), sk);
    let body = BodyId(add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: sk, curves: vec![], distance: "8".into(), symmetric: false }), 0);
    let mirror = |bodies: &[BodyId], plane: PlaneRef, gap: &str| FeatureKind::Mirror { bodies: bodies.to_vec(), plane, join: true, gap: gap.into() };
    let yz = PlaneRef::Origin(OriginPlane::YZ);
    let m = add(&mut doc, &mut h, mirror(&[body], yz.clone(), ""));
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert_eq!((s.bodies.len(), s.status[&m].warnings.len()), (1, 0), "{:?}", s.status[&m]);
    assert!((sheet_area(&s, body) - 640.0).abs() < 1e-9, "{}", sheet_area(&s, body));
    // 0.1 apart: too far to sew as it is, near enough if told so
    let off = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: yz, offset: "-0.05".into() });
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![m], cascade: false }).unwrap();
    let far = PlaneRef::Construction(off);
    let m = add(&mut doc, &mut h, mirror(&[body], far.clone(), ""));
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!(s.status[&m].warnings[0].contains("surface of its own"), "{:?}", s.status[&m]);
    assert_eq!(s.bodies.len(), 2);
    assert!((sheet_area(&s, body) - 320.0).abs() < 1e-9 && (sheet_area(&s, BodyId(m, 0)) - 320.0).abs() < 1e-9);
    h.apply(&mut doc, &Command::EditFeature { id: m, kind: mirror(&[body], far.clone(), "0.2") }).unwrap();
    let s = e.recompute(&doc);
    assert_eq!((s.errors(), s.bodies.len()), (0, 1), "{:?}", s.status);
    // and a gap that is no length is refused
    h.apply(&mut doc, &Command::EditFeature { id: m, kind: mirror(&[body], far, "3 deg") }).unwrap();
    assert!(!e.recompute(&doc).status[&m].errors.is_empty());
}

/// Half of a box's outside and its image close into a solid.
#[test]
fn a_mirrored_half_shell_becomes_a_solid() {
    let (mut doc, mut h) = (Document::new("half"), History::new());
    let half = add(&mut doc, &mut h, bx("10", "20", "8", ["0", "0", "0"]));
    let un = add(&mut doc, &mut h, FeatureKind::Unstitch { body: BodyId(half, 0) });
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    // every side but the one at x = 0
    let sides: Vec<BodyId> = s.bodies.iter().filter(|b| b.mesh.positions.iter().any(|p| p[0].abs() > 1e-6)).map(|b| b.id).collect();
    assert_eq!(sides.len(), 5, "{un}");
    let st = add(&mut doc, &mut h, FeatureKind::Stitch { bodies: sides.clone(), tolerance: "0.01".into() });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{st}: {:?}", s.status);
    let shell = sides[0];
    assert!((sheet_area(&s, shell) - 720.0).abs() < 1e-9);
    add(&mut doc, &mut h, FeatureKind::Mirror { bodies: vec![shell], plane: PlaneRef::Origin(OriginPlane::YZ), join: true, gap: String::new() });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let m = solid(&s, shell);
    assert!((m.volume - 3200.0).abs() < 1e-6 && m.centroid.x.abs() < 1e-9, "{m:?}");
}

/// A damaged file says so when it comes in, Repair mends it, and what is built on the mended
/// part goes on from there. Sound imports say nothing.
#[test]
fn a_damaged_import_is_repaired() {
    use construct_geom::KernelSession as _;
    use construct_kernel_ogeom::OgeomSession;
    let mut k = OgeomSession::new();
    let b = k.primitive(&construct_geom::Primitive::Box { dx: 20.0, dy: 20.0, dz: 20.0 }, &construct_geom::Frame3::WORLD).unwrap().body;
    let text = k.export_step(&[("cube".into(), b)]).unwrap();
    let faces: Vec<&str> = text.lines().filter(|l| l.contains("ADVANCED_FACE")).collect();
    let number = faces[0].split('=').next().unwrap();
    let missing = text.replace(&format!("CLOSED_SHELL('',({number},"), "CLOSED_SHELL('',(");
    let flipped = text.replace(faces[1], &faces[1].replace(".T.)", ".F.)"));
    assert!(missing != text && flipped != text);
    for (file, says) in [(&text, "nothing needed mending"), (&missing, "a flat opening closed"), (&flipped, "a face turned the right way out")] {
        let (mut doc, mut h) = (Document::new("t"), History::default());
        let mut eng = engine();
        doc.attachments.insert("part.step".into(), file.clone().into_bytes());
        let imp = add(&mut doc, &mut h, FeatureKind::ImportStep { attachment: "part.step".into() });
        let s = eng.recompute(&doc);
        let hurt = file != &text;
        assert_eq!(s.status[&imp].warnings.iter().any(|w| w.contains("came in damaged")), hurt, "{:?}", s.status[&imp]);
        assert_eq!(s.body(BodyId(imp, 0)).unwrap().problems.is_empty(), !hurt);
        let rep = add(&mut doc, &mut h, FeatureKind::Repair { bodies: vec![BodyId(imp, 0)], gap: "0.01 mm".into(), close: true });
        let cut = add(&mut doc, &mut h, FeatureKind::Primitive {
            kind: PrimitiveKind::Box { x: "10".into(), y: "10".into(), z: "30".into() },
            plane: PlaneRef::Origin(OriginPlane::XY),
            origin: ["5", "5", "-5"].map(String::from),
            op: BodyOp::Cut,
            targets: vec![BodyId(imp, 0)],
        });
        let s = eng.recompute(&doc);
        assert!(s.errors() == 0 && s.status[&rep].notes == [says] && s.status[&rep].warnings.is_empty(), "{:?}", s.status);
        let body = s.body(BodyId(imp, 0)).unwrap();
        assert!(body.problems.is_empty() && (solid(&s, BodyId(imp, 0)).volume - 6000.0).abs() < 1e-6, "{:?}", body.problems);
        assert!(s.status[&cut].ok());
        // the file kept with the design is what came in
        assert_eq!(doc.attachments["part.step"], file.as_bytes());
    }
    // left open on request, it says what is left
    let (mut doc, mut h) = (Document::new("t"), History::default());
    let mut eng = engine();
    doc.attachments.insert("part.step".into(), missing.into_bytes());
    let imp = add(&mut doc, &mut h, FeatureKind::ImportStep { attachment: "part.step".into() });
    let rep = add(&mut doc, &mut h, FeatureKind::Repair { bodies: vec![BodyId(imp, 0)], gap: "0".into(), close: false });
    let s = eng.recompute(&doc);
    assert!(s.status[&rep].warnings.iter().any(|w| w.contains("1 opening is left")), "{:?}", s.status[&rep]);
}

/// What a component is given after it was placed again turns up in its copies too, beside the
/// rest of each as it is beside the rest of the original.
#[test]
fn copies_get_what_their_original_is_given_later() {
    let (mut doc, mut h, mut eng) = (Document::new("late"), History::new(), engine());
    let comp = |name: &str, bodies: Vec<BodyId>, parent: &str| Component { name: name.into(), bodies, part_number: format!("{name}-1"), properties: vec![], parent: parent.into(), ..Default::default() };
    let at = |s: &engine::Scene, b: BodyId| { let m = solid(s, b); (m.volume, m.centroid) };
    let near = |s: &engine::Scene, b: BodyId, v: f64, c: [f64; 3]| {
        let (w, d) = at(s, b);
        assert!((v - w).abs() < 1e-6 && d.distance(glam::DVec3::from(c)) < 1e-6, "{b}: {w} {d} for {v} {c:?}");
    };
    let cube = |x: &str| bx("10", "10", "10", [x, "0", "0"]);
    let arm = BodyId(add(&mut doc, &mut h, cube("0")), 0);
    h.apply(&mut doc, &Command::SetComponents { components: vec![comp("Arm", vec![arm], "")] }).unwrap();
    // turned a quarter: x, y go to -y, x and then 100 along x
    let place = |c: &str| Command::PlaceComponent { component: c.into(), translate: ["100".into(), "0".into(), "0".into()], axis: OriginAxis::Z, angle: "90 deg".into() };
    let two = h.apply(&mut doc, &place("Arm")).unwrap().feature.unwrap();
    let three = h.apply(&mut doc, &place("Arm:2")).unwrap().feature.unwrap();
    // since then the original went 5 up and its first copy 7 along y
    let mv = |b, t: [&str; 3]| FeatureKind::Move { bodies: vec![b], translate: t.map(String::from), axis: OriginAxis::Z, angle: "0 deg".into() };
    add(&mut doc, &mut h, mv(arm, ["0", "0", "5"]));
    add(&mut doc, &mut h, mv(BodyId(two, 0), ["0", "7", "0"]));
    // a block beside the arm, put in place by a move before the arm is given it, and another
    // in a component of its own inside the arm
    let pad = BodyId(add(&mut doc, &mut h, bx("4", "4", "4", ["0", "0", "0"])), 0);
    add(&mut doc, &mut h, mv(pad, ["20", "0", "5"]));
    let cap = BodyId(add(&mut doc, &mut h, bx("2", "2", "2", ["0", "0", "15"])), 0);
    h.apply(&mut doc, &Command::SetBodyMaterial { body: pad, material: "Brass".into() }).unwrap();
    let before = doc.clone();
    let mut all = doc.components.clone();
    all[0].bodies.push(pad);
    all.push(comp("Cap", vec![cap], "Arm"));
    h.apply(&mut doc, &Command::SetComponents { components: all }).unwrap();
    let find = |doc: &Document, n: &str| doc.components.iter().find(|c| c.name == n).unwrap_or_else(|| panic!("no {n}: {:?}", doc.components)).clone();
    let (arm2, arm3, cap2, cap3) = (find(&doc, "Arm:2"), find(&doc, "Arm:3"), find(&doc, "Cap:2"), find(&doc, "Cap:3"));
    assert_eq!((arm2.bodies.len(), arm3.bodies.len(), doc.components.len()), (2, 2, 6));
    assert_eq!((cap2.parent.as_str(), cap3.parent.as_str(), cap2.part_number.as_str()), ("Arm:2", "Arm:3", "Cap-1"));
    let (pad2, pad3) = (arm2.bodies[1], arm3.bodies[1]);
    assert!([pad2, pad3].iter().all(|b| doc.original(*b) == pad && doc.body_materials[b] == "Brass"));
    let s = eng.recompute(&doc);
    assert!(s.errors() == 0 && s.status.values().all(|s| s.warnings.is_empty()) && s.bodies.len() == 9, "{:?}", s.status);
    // the pad stands at 22, 2, 7 on an arm 5 up; beside the arm as it was made that is z 2
    near(&s, pad, 64.0, [22.0, 2.0, 7.0]);
    near(&s, pad2, 64.0, [98.0, 29.0, 2.0]);
    near(&s, pad3, 64.0, [78.0, 98.0, 2.0]);
    near(&s, cap2.bodies[0], 8.0, [99.0, 8.0, 11.0]);
    near(&s, cap3.bodies[0], 8.0, [99.0, 99.0, 11.0]);
    // a joint or move of the copy takes it along, and what is done to the pad reaches all
    let cut = |t: BodyId, o: [&str; 3]| FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "2".into(), y: "4".into(), z: "4".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: o.map(String::from), op: BodyOp::Cut, targets: vec![t] };
    let c = add(&mut doc, &mut h, cut(pad, ["20", "0", "5"]));
    let s = eng.recompute(&doc);
    near(&s, pad, 32.0, [23.0, 2.0, 7.0]);
    near(&s, pad2, 32.0, [98.0, 30.0, 2.0]);
    near(&s, pad3, 32.0, [77.0, 98.0, 2.0]);
    // it is a body like any other for what comes after
    let own = add(&mut doc, &mut h, cut(pad3, ["75", "96", "0"]));
    let s = eng.recompute(&doc);
    assert!(s.errors() == 0 && s.status[&own].warnings.len() == 1, "{:?}", s.status);
    assert!(at(&s, pad3).0 < 31.0 && (at(&s, pad2).0 - 32.0).abs() < 1e-6);
    // saved and read again it is the same design
    let back: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(back.late, doc.late);
    assert!(!doc.late.is_empty());
    h.undo(&mut doc);
    h.undo(&mut doc);

    // taken out of the arm again the copies lose it, with the cap's component still there
    let mut all = doc.components.clone();
    all[0].bodies.retain(|b| *b != pad);
    h.apply(&mut doc, &Command::SetComponents { components: all }).unwrap();
    assert!(find(&doc, "Arm:2").bodies == [arm2.bodies[0]] && find(&doc, "Arm:3").bodies == [arm3.bodies[0]] && find(&doc, "Cap:3") == cap3);
    assert_eq!(eng.recompute(&doc).bodies.len(), 7);
    // deleted, the cap goes from every copy
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![cap.0], cascade: false }).unwrap();
    assert!(doc.late.is_empty() && !doc.components.iter().any(|c| c.name.starts_with("Cap:")), "{:?}", doc.components);
    let s = eng.recompute(&doc);
    assert!(s.errors() == 0 && s.bodies.len() == 4, "{:?}", s.status);
    while doc != before {
        assert!(h.undo(&mut doc).is_some());
    }
    let _ = (c, three);
}

/// The copies of a pattern too, those that come later and those that go.
#[test]
fn pattern_copies_get_what_their_original_is_given_later() {
    let (mut doc, mut h, mut eng) = (Document::new("late pattern"), History::new(), engine());
    let comp = |name: &str, bodies: Vec<BodyId>| Component { name: name.into(), bodies, ..Default::default() };
    let b = |doc: &mut Document, h: &mut History, at: [&str; 3]| BodyId(add(doc, h, bx("10", "10", "10", at)), 0);
    let foot = b(&mut doc, &mut h, ["0", "0", "0"]);
    h.apply(&mut doc, &Command::SetComponents { components: vec![comp("Foot", vec![foot])] }).unwrap();
    let row = |n: &str| FeatureKind::OccurrencePattern { bodies: vec![foot], kind: PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::Y), count: n.into(), spacing: "50".into(), second: None, spread: Default::default() }, skip: vec![3] };
    let p = add(&mut doc, &mut h, row("4"));
    let extra = b(&mut doc, &mut h, ["0", "0", "10"]);
    let mut all = doc.components.clone();
    all[0].bodies.push(extra);
    h.apply(&mut doc, &Command::SetComponents { components: all }).unwrap();
    let mut tops = |doc: &Document| {
        let s = eng.recompute(doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let mut v: Vec<i64> = s.bodies.iter().map(|b| solid(&s, b.id).centroid).filter(|c| c.z > 10.0).map(|c| c.y.round() as i64).collect();
        v.sort();
        assert!(doc.components.iter().all(|c| c.bodies.len() == 2 && c.bodies.iter().all(|b| s.body(*b).is_some())), "{:?}", doc.components);
        assert_eq!(doc.components.len(), v.len());
        v
    };
    assert_eq!(tops(&doc), [5, 55, 155]);
    h.apply(&mut doc, &Command::EditFeature { id: p, kind: row("6") }).unwrap();
    assert_eq!(tops(&doc), [5, 55, 155, 205, 255]);
    h.apply(&mut doc, &Command::EditFeature { id: p, kind: row("2") }).unwrap();
    assert_eq!(tops(&doc), [5, 55]);
    // a component put into its own copy's company does not go round for ever
    let mut all = doc.components.clone();
    all[1].parent = "Foot".into();
    h.apply(&mut doc, &Command::SetComponents { components: all }).unwrap();
    assert!(doc.components.len() == 2 && eng.recompute(&doc).bodies.len() == 4);
}

/// A body is slid, unturned, from a corner or face onto a corner, a point of a sketch or one
/// given by its coordinates, and turned onto a sketch's plane or one of its lines.
#[test]
fn align_lands_on_points_and_sketches() {
    use glam::DVec3;
    let (mut doc, mut h) = (Document::new("align points"), History::new());
    h.apply(&mut doc, &Command::SetParam { name: "far".into(), expr: "70 mm".into(), comment: String::new() }).unwrap();
    let bar = BodyId(add(&mut doc, &mut h, bx("30", "4", "2", ["0", "0", "0"])), 0);
    let post = BodyId(add(&mut doc, &mut h, bx("10", "10", "20", ["100", "50", "0"])), 0);
    // a line from (3, 4) to (3, 14) of a plane 25 up
    let mut sk = construct_sketch::Sketch2d::default();
    let (a, b) = (sk.add_point(3.0, 4.0), sk.add_point(3.0, 14.0));
    let line = sk.add_line(a, b);
    let up = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "25".into() });
    let sketch = add(&mut doc, &mut h, FeatureKind::Sketch { plane: PlaneRef::Construction(up), sketch: sk, projected: vec![] });
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    // the corner of a body at a place
    let corner = |body: BodyId, at: [f64; 3]| {
        let b = s.body(body).unwrap();
        let is = |p: &[f32; 3]| DVec3::from(p.map(f64::from)).distance(DVec3::from(at)) < 1e-4;
        let (i, end) = b.mesh.edges.iter().enumerate().find_map(|(i, (_, p))| if is(&p[0]) { Some((i, false)) } else { is(p.last().unwrap()).then_some((i, true)) }).unwrap();
        AlignOn::Corner { corner: EdgeRef { body, name: b.edge_names[i].clone(), hint: None }, end }
    };
    let face = |n: &str| AlignOn::Face(FaceRef { body: bar, name: format!("{}:{n}", bar.0), hint: None });
    let kind = |from: &AlignOn, to: AlignOn, offset: &str| FeatureKind::Align { body: bar, with: vec![], from: from.clone(), to, flush: false, slide: false, offset: offset.into(), angle: String::new() };
    let tip = corner(bar, [30.0, 4.0, 2.0]);
    let al = add(&mut doc, &mut h, kind(&tip, corner(post, [100.0, 50.0, 20.0]), ""));
    let place = |p: [&str; 3]| AlignOn::Place { place: p.map(String::from) };
    let point = |n| AlignOn::Sketch { sketch, point: Some(n) };
    let middle = |m: &construct_geom::MassProps| ((m.bbox_min + m.bbox_max) / 2.0, m.bbox_max - m.bbox_min);
    // the far top corner of the bar lies 15, 2, 1 from its middle
    let long = DVec3::new(30.0, 4.0, 2.0);
    for (from, to, offset, at) in [
        (tip.clone(), corner(post, [100.0, 50.0, 20.0]), "", [85.0, 48.0, 19.0]),
        (tip.clone(), point(b), "", [-12.0, 12.0, 24.0]),
        (tip.clone(), place(["far", "1", "-5"]), "", [55.0, -1.0, -6.0]),
        // the middle of the bottom on a point, 3 along the way the bottom looks
        (face("-z"), point(a), "3", [3.0, 4.0, 23.0]),
        // the corner on a plane's origin, and 2 above it
        (tip.clone(), AlignOn::Sketch { sketch, point: None }, "2", [-15.0, -2.0, 26.0]),
    ] {
        h.apply(&mut doc, &Command::EditFeature { id: al, kind: kind(&from, to.clone(), offset) }).unwrap();
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status[&al]);
        let (c, size) = middle(&solid(&s, bar));
        assert!(c.distance(DVec3::from(at)) < 1e-9 && size.distance(long) < 1e-9, "{to:?}: {c} {size}");
    }
    // faces do turn: the bar's end on the sketch's plane stands it up from there; along its
    // line the bar lies along y, the middles of the edge and the line's start together
    let mut turned = |from, to| {
        h.apply(&mut doc, &Command::EditFeature { id: al, kind: kind(&from, to, "") }).unwrap();
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status[&al]);
        middle(&solid(&s, bar))
    };
    let (c, size) = turned(face("-x"), AlignOn::Sketch { sketch, point: None });
    assert!(c.distance(DVec3::new(0.0, 0.0, 40.0)) < 1e-9 && (size.z - 30.0).abs() < 1e-9, "{c} {size}");
    let b = s.body(bar).unwrap();
    let i = b.mesh.edges.iter().position(|(_, p)| p.iter().all(|p| p[1].abs() < 1e-4 && p[2].abs() < 1e-4)).unwrap();
    let edge = AlignOn::Edge { edge: EdgeRef { body: bar, name: b.edge_names[i].clone(), hint: None }, at: EdgeSpot::Middle };
    let (c, size) = turned(edge, AlignOn::Axis { axis: AxisRef::SketchLine { sketch, curve: line } });
    assert!((c.y - 4.0).abs() < 1e-9 && (size.y - 30.0).abs() < 1e-9, "{c} {size}");
    // saved, read and dependent on what it stands on
    for to in [point(a), AlignOn::Sketch { sketch, point: None }, place(["far", "1", "2"]), tip.clone()] {
        let k = kind(&tip, to, "1");
        assert_eq!(serde_json::from_str::<FeatureKind>(&serde_json::to_string(&k).unwrap()).unwrap(), k);
    }
    let mut refused = |to, offset: &str, why: &str| {
        h.apply(&mut doc, &Command::EditFeature { id: al, kind: kind(&tip, to, offset) }).unwrap();
        let s = e.recompute(&doc);
        assert!(s.status[&al].errors.iter().any(|e| e.contains(why)), "{:?}", s.status[&al]);
    };
    refused(point(a), "3", "no direction");
    refused(point(99), "", "no longer exists");
    assert!(doc.dependents(sketch).contains(&al));
}

/// Only what stands on the face that is replaced changes: a taller part beside it stays.
#[test]
fn replace_face_leaves_the_rest_of_the_body_alone() {
    use construct_model::SplitTool;
    // a block 40 long and 10 high, with a tower to 30 on its far half
    let start = || {
        let (mut doc, mut h) = (Document::new("step"), History::new());
        let b = BodyId(add(&mut doc, &mut h, bx("40", "20", "10", ["0", "0", "0"])), 0);
        let mut t = bx("20", "20", "20", ["20", "0", "10"]);
        if let FeatureKind::Primitive { op, targets, .. } = &mut t {
            (*op, *targets) = (BodyOp::Join, vec![b]);
        }
        add(&mut doc, &mut h, t);
        (doc, h, b)
    };
    let on = |b: BodyId, n: &str| FaceRef { body: b, name: format!("{}:{n}", b.0), hint: None };
    // (past the tower's own top it gets a side of its own there)
    for (to, low) in [("15", 400.0 * 15.0), ("6", 400.0 * 6.0), ("45", 400.0 * 45.0)] {
        let (mut doc, mut h, b) = start();
        let mark = BodyId(add(&mut doc, &mut h, bx("5", "5", to, ["100", "0", "0"])), 0);
        let r = add(&mut doc, &mut h, FeatureKind::ReplaceFace { face: on(b, "+z"), with: SplitTool::Face(on(mark, "+z")), also: vec![] });
        let s = engine().recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status[&r]);
        assert!((volume(&s, b) - low - 400.0 * 30.0).abs() < 1e-6, "{to}: {}", volume(&s, b));
        assert_eq!(s.body(b).unwrap().face_names.len(), 8, "{:?}", s.body(b).unwrap().face_names);
    }
    // a slope from 5 to 15 over the step alone, as a surface: the mean height stays 10
    let (mut doc, mut h, b) = start();
    let mut s = Sketch2d::default();
    let (p, q) = (s.add_point(-5.0, 2.5), s.add_point(25.0, 17.5));
    s.add_line(p, q);
    let sk = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XZ), s);
    let w = BodyId(add(&mut doc, &mut h, FeatureKind::SurfaceExtrude { sketch: sk, curves: vec![], distance: "60".into(), symmetric: true }), 0);
    let r = add(&mut doc, &mut h, FeatureKind::ReplaceFace { face: on(b, "+z"), with: SplitTool::Body(w), also: vec![] });
    let mut e = engine();
    let s = e.recompute(&doc);
    assert!(s.errors() == 0 && (volume(&s, b) - 16000.0).abs() < 1e-6, "{} {:?}", volume(&s, b), s.status[&r]);
    assert!((solid(&s, b).centroid.z - (4000.0 * (100.0 + 100.0 / 12.0) / 20.0 + 12000.0 * 15.0) / 16000.0).abs() < 1e-6, "{}", solid(&s, b).centroid);

    // three posts of a plate, 20, 26 and 32 high, two of them put on a construction plane at 23
    let (mut doc, mut h) = (Document::new("posts"), History::new());
    let b = BodyId(add(&mut doc, &mut h, bx("60", "10", "5", ["0", "0", "0"])), 0);
    let posts: Vec<BodyId> = [("0", "15"), ("25", "21"), ("50", "27")].iter().map(|(x, z)| {
        let FeatureKind::Primitive { kind, plane, origin, .. } = bx("10", "10", z, [x, "0", "5"]) else { unreachable!() };
        BodyId(add(&mut doc, &mut h, FeatureKind::Primitive { kind, plane, origin, op: BodyOp::Join, targets: vec![b] }), 0)
    }).collect();
    let top = |i: usize| FaceRef { body: b, name: format!("{}:+z", posts[i].0), hint: None };
    let plane = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "23".into() });
    let with = || SplitTool::Plane(PlaneRef::Construction(plane));
    let r = add(&mut doc, &mut h, FeatureKind::ReplaceFace { face: top(0), with: with(), also: vec![top(1)] });
    let mut e = engine();
    let s = e.recompute(&doc);
    assert!(s.errors() == 0 && (volume(&s, b) - 3000.0 - 100.0 * (18.0 + 18.0 + 27.0)).abs() < 1e-6, "{} {:?}", volume(&s, b), s.status[&r]);
    h.apply(&mut doc, &Command::EditFeature { id: r, kind: FeatureKind::ReplaceFace { face: top(2), with: with(), also: vec![top(0), top(1)] } }).unwrap();
    let s = e.recompute(&doc);
    assert!(s.errors() == 0 && (volume(&s, b) - 3000.0 - 5400.0).abs() < 1e-6, "{} {:?}", volume(&s, b), s.status[&r]);
    assert!(doc.dependents(plane).contains(&r));
    // a body can be split by a plane given this way too
    add(&mut doc, &mut h, FeatureKind::Split { body: b, plane: PlaneRef::Origin(OriginPlane::YZ), tool: Some(with()) });
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![r], cascade: false }).unwrap();
    let s = e.recompute(&doc);
    assert!(s.errors() == 0 && (volume(&s, b) - 100.0 * (3.0 + 9.0)).abs() < 1e-6, "{} {:?}", volume(&s, b), s.status);
}

/// Construction points of every kind where they are worked out by hand, axes and planes
/// through them, and a body put on one.
#[test]
fn construction_points_and_what_goes_through_them() {
    use glam::DVec3;
    let (mut doc, mut h) = (Document::new("points"), History::new());
    h.apply(&mut doc, &Command::SetParam { name: "tall".into(), expr: "12 mm".into(), comment: String::new() }).unwrap();
    let body = BodyId(add(&mut doc, &mut h, bx("30", "20", "tall", ["0", "0", "0"])), 0);
    let of = |r: &str| FeatureKind::Primitive { kind: PrimitiveKind::Sphere { radius: r.into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["60", "5", "9"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let ball = BodyId(add(&mut doc, &mut h, of("6")), 0);
    let ring = BodyId(add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Torus { major: "8".into(), minor: "2".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["-40", "0", "3"].map(String::from), op: BodyOp::NewBody, targets: vec![] }), 0);
    let rod = BodyId(add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "4".into(), height: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "60", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] }), 0);
    let mut sk = Sketch2d::default();
    let (a, b, c) = (sk.add_point(0.0, 0.0), sk.add_point(30.0, 0.0), sk.add_point(30.0, 10.0));
    let l1 = sk.add_line(a, b);
    let l2 = sk.add_line(b, c);
    let sketch = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XZ), sk);
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let edge = |b: BodyId, on: &dyn Fn(DVec3) -> bool| {
        let sb = s.body(b).unwrap();
        let i = sb.mesh.edges.iter().position(|(_, p)| p.iter().all(|p| on(DVec3::from(p.map(f64::from))))).unwrap();
        (EdgeRef { body: b, name: sb.edge_names[i].clone(), hint: None }, DVec3::from(sb.mesh.edges[i].1[0].map(f64::from)))
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    let face = |b: BodyId, end: &str| AlignOn::Face(FaceRef { body: b, name: s.body(b).unwrap().face_names.iter().find(|n| n.ends_with(end)).unwrap().clone(), hint: None });
    let (long, first) = edge(body, &|p| near(p.y, 0.0) && near(p.z, 12.0));
    let (up, _) = edge(body, &|p| near(p.x, 30.0) && near(p.y, 20.0));
    let (rim, _) = edge(rod, &|p| near(p.z, 10.0));
    let line = |curve| AxisRef::SketchLine { sketch, curve };
    let org = PlaneRef::Origin;
    let AlignOn::Face(top) = face(body, "+z") else { unreachable!() };
    let AlignOn::Face(side) = face(body, "+x") else { unreachable!() };
    let ends = |at| AlignOn::Edge { edge: long.clone(), at };
    let path = |at: &str| PointDef::AlongPath { path: PathRef { sketch, curves: vec![], edges: vec![] }, at: at.into() };
    let typed = AlignOn::Place { place: ["tall / 2", "1", "2"].map(String::from) };
    let cases = [
        (PointDef::On(AlignOn::Corner { corner: long.clone(), end: false }), first),
        (PointDef::On(ends(EdgeSpot::Middle)), DVec3::new(15.0, 0.0, 12.0)),
        (PointDef::On(AlignOn::Edge { edge: rim, at: EdgeSpot::Middle }), DVec3::new(0.0, 60.0, 10.0)),
        (PointDef::On(face(body, "+z")), DVec3::new(15.0, 10.0, 12.0)),
        (PointDef::On(AlignOn::Face(FaceRef { body: ball, name: s.body(ball).unwrap().face_names[0].clone(), hint: None })), DVec3::new(60.0, 5.0, 9.0)),
        (PointDef::On(AlignOn::Face(FaceRef { body: ring, name: s.body(ring).unwrap().face_names[0].clone(), hint: None })), DVec3::new(-40.0, 0.0, 3.0)),
        (PointDef::On(AlignOn::Sketch { sketch, point: Some(c) }), DVec3::new(30.0, 0.0, 10.0)),
        (PointDef::On(typed.clone()), DVec3::new(6.0, 1.0, 2.0)),
        (PointDef::Axes(line(l1), line(l2)), DVec3::new(30.0, 0.0, 0.0)),
        (PointDef::Planes(PlaneRef::Face(top.clone()), PlaneRef::Face(side), org(OriginPlane::XZ)), DVec3::new(30.0, 0.0, 12.0)),
        (PointDef::Through(AxisRef::Edge(up.clone()), PlaneRef::Face(top)), DVec3::new(30.0, 20.0, 12.0)),
        (PointDef::Through(AxisRef::Edge(up.clone()), org(OriginPlane::XY)), DVec3::new(30.0, 20.0, 0.0)),
        // 32 of the 40 along the two lines
        (path("0.8"), DVec3::new(30.0, 0.0, 2.0)),
    ];
    let made: Vec<FeatureId> = cases.iter().map(|(def, _)| add(&mut doc, &mut h, FeatureKind::ConstructionPoint { def: def.clone() })).collect();
    let s1 = e.recompute(&doc);
    assert_eq!(s1.errors(), 0, "{:?}", s1.status);
    for (f, (def, at)) in made.iter().zip(&cases) {
        assert!(s1.points[f].distance(*at) < 1e-6, "{def:?}: {} for {at}", s1.points[f]);
        assert_eq!(serde_json::from_str::<PointDef>(&serde_json::to_string(def).unwrap()).unwrap(), *def);
    }
    // an axis and a plane through points of three kinds: the rod's rim centre, the ball's, a corner
    let spot = |i: usize| AlignOn::Spot { spot: made[i] };
    let ax = add(&mut doc, &mut h, FeatureKind::ConstructionAxis { def: AxisDef::Points(spot(2), spot(4)) });
    let pl = add(&mut doc, &mut h, FeatureKind::ConstructionPlaneBy { def: PlaneDef::Points(spot(2), typed.clone(), AlignOn::Corner { corner: up, end: true }) });
    let al = add(&mut doc, &mut h, FeatureKind::Align { body: rod, with: vec![], from: face(rod, "bottom"), to: spot(8), flush: false, slide: true, offset: String::new(), angle: String::new() });
    let s2 = e.recompute(&doc);
    assert_eq!(s2.errors(), 0, "{:?}", s2.status);
    let (o, d) = s2.axes[&ax];
    assert!(o.distance(cases[2].1) < 1e-9 && d.distance((cases[4].1 - cases[2].1).normalize()) < 1e-9);
    let n = s2.planes[&pl].z();
    for p in [cases[2].1, cases[7].1] {
        assert!((p - s2.planes[&pl].origin).dot(n).abs() < 1e-9);
    }
    assert!([0.0, 12.0].iter().any(|z| (DVec3::new(30.0, 20.0, *z) - s2.planes[&pl].origin).dot(n).abs() < 1e-9));
    assert!(solid(&s2, rod).centroid.distance(DVec3::new(30.0, 0.0, 5.0)) < 1e-6, "{}", solid(&s2, rod).centroid);
    assert!(doc.dependents(made[8]).contains(&al) && doc.dependents(made[4]).contains(&ax) && doc.dependents(sketch).contains(&made[12]));
    // they follow the body, and a parameter under another name
    h.apply(&mut doc, &Command::RenameParam { from: "tall".into(), to: "high".into() }).unwrap();
    h.apply(&mut doc, &Command::SetParam { name: "high".into(), expr: "16 mm".into(), comment: String::new() }).unwrap();
    let s3 = e.recompute(&doc);
    assert_eq!(s3.errors(), 0, "{:?}", s3.status);
    assert!(s3.points[&made[1]].distance(DVec3::new(15.0, 0.0, 16.0)) < 1e-6 && s3.points[&made[7]].distance(DVec3::new(8.0, 1.0, 2.0)) < 1e-9);
    // what has no point says why
    for (def, why) in [
        (PointDef::Axes(line(l1), AxisRef::Origin(OriginAxis::X)), "run the same way"),
        (PointDef::Axes(line(l2), AxisRef::Origin(OriginAxis::Y)), "30.0000 mm apart"),
        (PointDef::Planes(org(OriginPlane::XY), org(OriginPlane::XZ), org(OriginPlane::XY)), "do not meet in one point"),
        (PointDef::Through(line(l1), org(OriginPlane::XY)), "along the plane"),
        (PointDef::On(face(rod, "side")), "no one centre"),
        (PointDef::On(AlignOn::Plane { plane: org(OriginPlane::XY) }), "not a point"),
        (path("1.5"), "fraction"),
    ] {
        h.apply(&mut doc, &Command::EditFeature { id: made[0], kind: FeatureKind::ConstructionPoint { def } }).unwrap();
        let s = e.recompute(&doc);
        assert!(s.status[&made[0]].errors.iter().any(|e| e.contains(why)), "{why}: {:?}", s.status[&made[0]]);
    }
}

/// The axis of cones, balls and rings as well as cylinders, where the bodies were turned and
/// moved too, and a cube split by a ball and by a cone inside it.
#[test]
fn round_faces_of_every_kind_have_an_axis() {
    use construct_model::SplitTool;
    use glam::DVec3;
    let round = |kind, at: [&str; 3]| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let cone = || PrimitiveKind::Cone { r1: "6".into(), r2: "2".into(), height: "8".into() };
    let ball = || PrimitiveKind::Sphere { radius: "5".into() };
    for kind in [cone(), ball(), PrimitiveKind::Torus { major: "9".into(), minor: "2".into() }, PrimitiveKind::Cylinder { radius: "3".into(), height: "7".into() }] {
        let (mut doc, mut h) = (Document::new("axes"), History::new());
        let b = BodyId(add(&mut doc, &mut h, round(kind.clone(), ["10", "20", "30"])), 0);
        // a quarter turn about y takes (10, 20, 30) to (30, 20, -10)
        let turned = add(&mut doc, &mut h, FeatureKind::Move { bodies: vec![b], translate: ["1", "2", "3"].map(String::from), axis: OriginAxis::Y, angle: "90 deg".into() });
        let mut e = engine();
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let name = s.body(b).unwrap().face_names.iter().find(|n| !n.ends_with("top") && !n.ends_with("bottom")).unwrap().clone();
        let axis = FeatureKind::ConstructionAxis { def: AxisDef::ThroughFace(FaceRef { body: b, name, hint: None }) };
        let still = h.apply(&mut doc, &Command::AddFeature { name: None, kind: axis.clone(), index: Some(1) }).unwrap().feature.unwrap();
        let moved = add(&mut doc, &mut h, axis);
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{kind:?} {:?}", s.status);
        for (f, on, way) in [(still, DVec3::new(10.0, 20.0, 30.0), DVec3::Z), (moved, DVec3::new(31.0, 22.0, -7.0), DVec3::X)] {
            let (o, d) = s.axes[&f];
            assert!(d.cross(way).length() < 1e-9 && (o - on).cross(way).length() < 1e-6, "{kind:?}: {o} {d}");
        }
        let _ = turned;
    }
    // a cube of 20 round the origin's corner, and a ball or cone in the middle of it or of an edge
    let third = 1.0 / 3.0;
    for (kind, at, inside) in [
        (ball(), ["10", "10", "10"], Some(4.0 * third * PI * 125.0)),
        (ball(), ["20", "10", "10"], Some(2.0 * third * PI * 125.0)),
        (cone(), ["10", "10", "0"], None),
    ] {
        let (mut doc, mut h) = (Document::new("split"), History::new());
        let cube = BodyId(add(&mut doc, &mut h, bx("20", "20", "20", ["0", "0", "0"])), 0);
        let tool = BodyId(add(&mut doc, &mut h, round(kind.clone(), at)), 0);
        let mut e = engine();
        let s = e.recompute(&doc);
        let name = s.body(tool).unwrap().face_names.iter().find(|n| !n.ends_with("top") && !n.ends_with("bottom")).unwrap().clone();
        let f = add(&mut doc, &mut h, FeatureKind::Split { body: cube, plane: PlaneRef::Origin(OriginPlane::XY), tool: Some(SplitTool::Face(FaceRef { body: tool, name, hint: None })) });
        let s = e.recompute(&doc);
        match inside {
            Some(v) => {
                assert_eq!(s.errors(), 0, "{:?}", s.status);
                let got = [cube, BodyId(f, 0)].map(|b| volume(&s, b));
                assert!((got[1] - v).abs() < 1e-6 && (got[0] + got[1] - 8000.0).abs() < 1e-6, "{got:?} {v}");
            }
            // a cone whose tip would be inside the cube is too much for the kernel: said, not botched
            None => assert!(!s.status[&f].ok() && (volume(&s, cube) - 8000.0).abs() < 1e-9),
        }
    }
}

/// Joints attached to a corner, an edge's middle, typed and construction points, a ball and a
/// ring; a body put on a point stays upright, and a turn goes about the point.
#[test]
fn joints_attach_to_points_balls_and_rings() {
    use glam::DVec3;
    let origin = |a: [&str; 3]| a.map(String::from);
    let round = |kind, at| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: origin(at), op: BodyOp::NewBody, targets: vec![] };
    let (mut doc, mut h) = (Document::new("points"), History::new());
    let plate = add(&mut doc, &mut h, bx("20", "20", "5", ["50", "0", "0"]));
    let cube = add(&mut doc, &mut h, bx("10", "10", "10", ["0", "0", "20"]));
    let ball = add(&mut doc, &mut h, round(PrimitiveKind::Sphere { radius: "4".into() }, ["0", "70", "9"]));
    let ring = add(&mut doc, &mut h, round(PrimitiveKind::Torus { major: "9".into(), minor: "2".into() }, ["30", "70", "2"]));
    let dot = add(&mut doc, &mut h, FeatureKind::ConstructionPoint { def: PointDef::On(AlignOn::Place { place: origin(["5", "6", "40"]) }) });
    let edge = |b: FeatureId, n: &str| EdgeRef { body: BodyId(b, 0), name: n.split('&').map(|n| format!("{b}:{n}")).collect::<Vec<_>>().join("&"), hint: None };
    let on = |o: AlignOn| JointOrigin::On(o);
    let side = |s: &construct_model::engine::Scene, b: FeatureId| {
        let n = &s.body(BodyId(b, 0)).unwrap().face_names[0];
        JointOrigin::On(AlignOn::Face(FaceRef { body: BodyId(b, 0), name: n.clone(), hint: None }))
    };
    let mut e = engine();
    let before = e.recompute(&doc);
    assert_eq!(before.errors(), 0, "{:?}", before.status);
    // where the cube's lower front edge starts
    let low = edge(cube, "-y&-z");
    let b = before.body(BodyId(cube, 0)).unwrap();
    let low = EdgeRef { name: b.edge_names.iter().find(|n| **n == low.name || n.split('&').rev().collect::<Vec<_>>().join("&") == low.name).unwrap().clone(), ..low };
    let start = b.mesh.edges[b.edge_names.iter().position(|n| *n == low.name).unwrap()].1[0].map(f64::from);
    let up = edge(plate, "+x&+z");
    let p = before.body(BodyId(plate, 0)).unwrap();
    let up = EdgeRef { name: p.edge_names.iter().find(|n| **n == up.name || n.split('&').rev().collect::<Vec<_>>().join("&") == up.name).unwrap().clone(), ..up };
    let corner = || on(AlignOn::Corner { corner: low.clone(), end: false });
    let moved = |doc: &Document, h: &mut History, e: &mut Engine, moving: FeatureId, on_moving: JointOrigin, target: JointOrigin, kind, angle: &str| {
        let mut doc = doc.clone();
        let k = FeatureKind::Joint {
            moving: BodyId(moving, 0), on_moving, target, kind, angle: angle.into(), offset: String::new(), slide: Default::default(), tilt: String::new(),
            flip: false, limits: Default::default(), link: None, as_built: false, along: None,
        };
        let j = add(&mut doc, h, k);
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status[&j]);
        s
    };
    let boxed = |s: &construct_model::engine::Scene, b: FeatureId| { let m = solid(s, BodyId(b, 0)); (m.bbox_min, m.bbox_max) };
    let near = |got: (DVec3, DVec3), lo: DVec3, hi: DVec3| assert!(got.0.distance(lo) < 1e-5 && got.1.distance(hi) < 1e-5, "{got:?} is not {lo} {hi}");
    let (start, lo) = (DVec3::from(start), DVec3::new(0.0, 0.0, 20.0));
    // the corner goes to each kind of point and the cube stays as it stands
    let to = |p: DVec3| (lo + p - start, lo + p - start + DVec3::splat(10.0));
    for (target, p) in [
        (on(AlignOn::Spot { spot: dot }), DVec3::new(5.0, 6.0, 40.0)),
        (on(AlignOn::Place { place: origin(["1", "2", "3"]) }), DVec3::new(1.0, 2.0, 3.0)),
        (side(&before, ball), DVec3::new(0.0, 70.0, 9.0)),
        (side(&before, ring), DVec3::new(30.0, 70.0, 2.0)),
    ] {
        let s = moved(&doc, &mut h, &mut e, cube, corner(), target, JointKind::Rigid, "");
        let (a, b) = to(p);
        near(boxed(&s, cube), a, b);
    }
    // on a face it stands on that corner, on the middle of the plate
    let top = JointOrigin::Face(FaceRef { body: BodyId(plate, 0), name: format!("{plate}:+z"), hint: None });
    let s = moved(&doc, &mut h, &mut e, cube, corner(), top.clone(), JointKind::Rigid, "");
    let (a, b) = to(DVec3::new(60.0, 10.0, 5.0));
    let (lo2, hi2) = boxed(&s, cube);
    assert!((lo2.z - 5.0).abs() < 1e-6 && (hi2.z - 15.0).abs() < 1e-6 && (hi2 - lo2).distance(b - a) < 1e-6, "{lo2} {hi2}");
    // a half turn about the point takes the cube to the other side of it
    let s = moved(&doc, &mut h, &mut e, cube, corner(), on(AlignOn::Spot { spot: dot }), JointKind::Revolute, "180 deg");
    let (at, (a, b)) = (DVec3::new(5.0, 6.0, 40.0), to(DVec3::new(5.0, 6.0, 40.0)));
    let turn = |p: DVec3| DVec3::new(2.0 * at.x - p.x, 2.0 * at.y - p.y, p.z);
    near(boxed(&s, cube), turn(a).min(turn(b)), turn(a).max(turn(b)));
    // a ball's centre sits on the middle of the plate's edge, and follows the plate
    let s = moved(&doc, &mut h, &mut e, ball, side(&before, ball), on(AlignOn::Edge { edge: up.clone(), at: EdgeSpot::Middle }), JointKind::Ball, "30 deg");
    near(boxed(&s, ball), DVec3::new(66.0, 6.0, 1.0), DVec3::new(74.0, 14.0, 9.0));
    // the ring lies flat on the plate, its centre on the middle
    let s = moved(&doc, &mut h, &mut e, ring, side(&before, ring), top, JointKind::Revolute, "45 deg");
    near(boxed(&s, ring), DVec3::new(49.0, -1.0, 3.0), DVec3::new(71.0, 21.0, 7.0));
    // typed coordinates follow a parameter that is renamed
    let joint = FeatureKind::Joint { moving: BodyId(cube, 0), on_moving: corner(), target: on(AlignOn::Place { place: origin(["reach", "0", "0"]) }), kind: JointKind::Rigid, angle: String::new(), offset: String::new(), slide: Default::default(), tilt: String::new(), flip: false, limits: Default::default(), link: None, as_built: false, along: None };
    assert!(joint.expressions().contains(&"reach"));
    // a joint depends on its point, so one that is not there is refused
    let mut gone = joint;
    if let FeatureKind::Joint { target, .. } = &mut gone {
        *target = on(AlignOn::Spot { spot: FeatureId(99) });
    }
    assert!(h.apply(&mut doc, &Command::AddFeature { name: None, kind: gone, index: None }).is_err());
}

/// One feature flanges several edges: the same body as one feature for each makes, every face
/// with a name of its own, and an edge picked twice counts once.
#[test]
fn one_flange_feature_takes_several_edges() {
    let quarter = std::f64::consts::FRAC_PI_4 * 12.0;
    let mut eng = engine();
    for (length, insets, ok) in [("15", ["", ""], true), ("15", ["6", "6"], true), ("15", ["40", "6"], false)] {
        let (mut doc, mut h) = (Document::new("tray"), History::new());
        let plate = add(&mut doc, &mut h, bx("40", "60", "2", ["0", "0", "0"]));
        let body = BodyId(plate, 0);
        let names = eng.recompute(&doc).body(body).unwrap().edge_names.clone();
        let edge = |side: &str| {
            let (a, b) = (format!("{plate}:+z"), format!("{plate}:{side}"));
            EdgeRef { body, name: names.iter().find(|n| **n == format!("{a}&{b}") || **n == format!("{b}&{a}")).unwrap().clone(), hint: None }
        };
        let make = |edge, also| FeatureKind::EdgeFlange { edge, also, length: length.into(), angle: "90 deg".into(), bend_radius: "2".into(), k_factor: "0.5".into(), insets: insets.map(String::from), relief: Default::default() };
        let mut one = doc.clone();
        let f = add(&mut one, &mut h, make(edge("+x"), vec![edge("+y"), edge("-x"), edge("+x"), edge("-y")]));
        let s = eng.recompute(&one);
        if !ok {
            // refused as a whole: not some of the flanges
            assert!(s.status[&f].errors[0].contains("nothing is left"), "{:?}", s.status[&f]);
            assert!((solid(&s, body).volume - 4800.0).abs() < 1e-9);
            continue;
        }
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let m = solid(&s, body);
        let set = if insets[0].is_empty() { 0.0 } else { 12.0 };
        // the slots, 2 by 2, lie clear of each other
        let want = 4800.0 + (200.0 - 4.0 * set) * (quarter + 30.0) - if set > 0.0 { 8.0 * 8.0 } else { 0.0 };
        assert!((m.volume - want).abs() < want * 1e-8, "{} vs {want}", m.volume);
        let faces = &s.body(body).unwrap().face_names;
        assert_eq!(faces.iter().collect::<std::collections::BTreeSet<_>>().len(), faces.len(), "{faces:?}");
        for side in ["+x", "+y", "-x", "-y"] {
            add(&mut doc, &mut h, make(edge(side), vec![]));
        }
        let each = eng.recompute(&doc);
        assert_eq!(each.errors(), 0, "{:?}", each.status);
        let n = solid(&each, body);
        assert!((m.volume - n.volume).abs() < 1e-6 && (m.area - n.area).abs() < 1e-6 && m.bbox_min.distance(n.bbox_min) < 1e-6 && m.bbox_max.distance(n.bbox_max) < 1e-6);
        // and it lies flat again, every side longer by its bend and flange
        add(&mut one, &mut h, FeatureKind::Unfold { face: FaceRef { body, name: format!("{plate}:-z"), hint: None }, k_factor: "0.5".into() });
        let s = eng.recompute(&one);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let m = solid(&s, body);
        let more = 2.0 * (3.0 * std::f64::consts::FRAC_PI_2 + 15.0);
        assert!((m.bbox_max - m.bbox_min).distance(glam::DVec3::new(40.0 + more, 60.0 + more, 2.0)) < 1e-6, "{:?}", m.bbox_max - m.bbox_min);
    }
}

/// A wall of even thickness round an ellipse, made by offsetting it in the sketch.
#[test]
fn an_offset_ellipse_makes_a_solid() {
    let mut sk = Sketch2d::default();
    let (e, ..) = sk.add_ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
    let ring = sk.offset_curves(&[e], 1.5).unwrap();
    assert_eq!(ring.len(), 2);
    let want = sk.regions().0.iter().map(|r| r.area).fold(f64::INFINITY, f64::min);
    let (mut doc, mut h) = (Document::new("wall"), History::new());
    let s = sketch_on(&mut doc, &mut h, PlaneRef::Origin(OriginPlane::XY), sk.clone());
    let wall = sk.regions().0.iter().find(|r| !r.holes.is_empty()).unwrap().key.clone();
    let x = add(&mut doc, &mut h, FeatureKind::Extrude { sketch: s, profiles: vec![wall], extent: Extent::Distance("10".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None });
    let sc = engine().recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let m = solid(&sc, BodyId(x, 0));
    // the outline of the ellipse, and Steiner's rule for what lies within 1.5 outside it
    let n = construct_sketch::spline::ellipse([0.0, 0.0], [8.0, 0.0], 3.0).sample(2000);
    let round: f64 = n.windows(2).map(|w| (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1])).sum();
    let wall = round * 1.5 + PI * 2.25;
    assert!((m.volume - 10.0 * wall).abs() < 0.02, "{} {} {want}", m.volume, 10.0 * wall);
    assert!((m.bbox_max.x - 9.5).abs() < 1e-5 && (m.bbox_max.y - 4.5).abs() < 1e-5, "{:?}", m.bbox_max);
}

/// What a feature calls its faces comes from the design alone: done again after an undo, whatever
/// the kernel was asked for in between, they have the names they had.
#[test]
fn faces_made_from_several_are_named_the_same_again() {
    let mut doc = Document::new("again");
    let mut h = History::new();
    let b = add(&mut doc, &mut h, bx("40", "30", "20", ["0", "0", "0"]));
    let of = |n: &str| FaceRef { body: BodyId(b, 0), name: format!("{b}:{n}"), hint: None };
    let faces = vec![of("+z"), of("+x")];
    let kinds = [
        FeatureKind::Thicken { faces: faces.clone(), thickness: "2".into(), symmetric: false, op: BodyOp::NewBody, targets: vec![] },
        FeatureKind::Thicken { faces: faces.clone(), thickness: "2".into(), symmetric: true, op: BodyOp::NewBody, targets: vec![] },
        FeatureKind::OffsetSurface { faces, distance: "2".into() },
    ];
    for kind in kinds {
        let what = kind.type_name();
        let mut eng = engine();
        let f = add(&mut doc, &mut h, kind);
        let mut names = |doc: &Document| {
            let s = eng.recompute(doc);
            assert_eq!(s.errors(), 0, "{:?}", s.status);
            s.body(BodyId(f, 0)).map(|b| b.face_names.clone())
        };
        let first = names(&doc).unwrap();
        for from in ["+z", "+x"] {
            assert!(first.iter().any(|n| n.starts_with(&format!("{b}:{from}~{f}"))), "{what}: {first:?}");
        }
        for joined in [false, true, false] {
            if joined {
                // something joined to the box and taken back: from then on the kernel knows the
                // box's faces as shared, and copies them before it sews
                let ball = PrimitiveKind::Sphere { radius: "8".into() };
                add(&mut doc, &mut h, FeatureKind::Primitive { kind: ball, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "0".into()], op: BodyOp::Join, targets: vec![BodyId(b, 0)] });
                assert_eq!(names(&doc).unwrap(), first, "{what}");
                h.undo(&mut doc).unwrap();
            }
            h.undo(&mut doc).unwrap();
            assert!(names(&doc).is_none());
            h.redo(&mut doc).unwrap();
            assert_eq!(names(&doc).unwrap(), first, "{what}");
        }
        h.undo(&mut doc).unwrap();
    }
}

/// A cube of 20 mm in a row of `n`, so far from one to the next.
fn row(n: usize, gap: &str) -> (Document, BodyId) {
    let (mut doc, mut h) = (Document::new("row"), History::new());
    let b = add(&mut doc, &mut h, bx("20", "20", "20", ["0", "0", "0"]));
    let kind = PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: n.to_string(), spacing: gap.into(), second: None, spread: Default::default() };
    add(&mut doc, &mut h, FeatureKind::FeaturePattern { feature: b, body: BodyId(b, 0), kind, skip: vec![], faces: None, also: vec![] });
    (doc, BodyId(b, 0))
}

/// Every copy of a pattern makes faces nothing is known of. Each has a name of its own, which
/// means the same one in every engine.
#[test]
fn faces_of_a_pattern_have_names_of_their_own() {
    for (n, gap) in [(3, "20"), (3, "30"), (4, "15"), (5, "20"), (5, "30")] {
        let (doc, body) = row(n, gap);
        let named = || {
            let mut e = engine();
            let s = e.recompute(&doc);
            assert_eq!(s.errors(), 0, "{:?}", s.status);
            let (faces, edges) = (e.face_names(body), e.edge_names(body));
            let k = e.kernel();
            let at = |p: glam::DVec3| p.to_array().map(|v| (v * 1e3).round() as i64);
            let f: std::collections::BTreeMap<String, [i64; 3]> = faces.iter().map(|(h, n)| (n.clone(), at(k.face_sample(*h).unwrap().0))).collect();
            let g: std::collections::BTreeMap<String, [i64; 3]> = edges.iter().map(|(h, n)| (n.clone(), at(k.edge_info(*h).unwrap().mid))).collect();
            assert_eq!((f.len(), g.len()), (faces.len(), edges.len()), "{n} copies {gap} apart: {:?}", faces.values());
            (f, g)
        };
        let first = named();
        (0..8).for_each(|_| assert_eq!(named(), first, "{n} copies {gap} apart"));
    }
}

/// Names that were one of a kind before are what they were, for designs that go by them; and one
/// that several faces shared goes to that of them which was clicked.
#[test]
fn designs_from_before_find_the_faces_of_a_pattern() {
    let (doc, body) = row(4, "20");
    let mut e = engine();
    e.recompute(&doc);
    let mut now: Vec<String> = e.face_names(body).into_values().collect();
    now.sort();
    let before = "f1:+y f1:+z f1:-x f1:-y f1:-z f2:new#1 f2:new#1#1 f2:new#1#2 f2:new#2 f2:new#2#1 f2:new#2#2 f2:new#3 f2:new#3#1 f2:new#3#2 f2:new#4 f2:new#4#1 f2:new#4#2 f2:new#5";
    assert_eq!(now.join(" "), before.replace("f1:", &format!("{}:", body.0)).replace("f2:", &format!("{}:", FeatureId(body.0.0 + 1))));

    // in a row of three, the fronts of the second and of the third were both f2:new#1
    let (doc, body) = row(3, "20");
    let name = format!("{}:new#1", FeatureId(body.0.0 + 1));
    for x in [25.0, 35.0, 45.0, 55.0] {
        let hint = Hint { point: glam::DVec3::new(x, 0.0, 10.0), dir: glam::DVec3::NEG_Y, of: 9 };
        let mut doc = doc.clone();
        let f = add(&mut doc, &mut History::new(), FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XZ), sketch: Default::default(), projected: vec![ProjectRef::Face(FaceRef { body, name: name.clone(), hint: Some(hint) })] });
        for _ in 0..4 {
            let s = engine().recompute(&doc);
            assert!(s.status[&f].errors.is_empty() && s.status[&f].warnings.is_empty(), "{:?}", s.status[&f]);
            let middle = s.sketches[&f].sketch.points.iter().map(|p| p.x).sum::<f64>() / s.sketches[&f].sketch.points.len() as f64;
            assert!((middle.abs() - x).abs() < 10.0, "clicked at {x}, found at {middle}");
        }
    }
}

/// Surfaces within curves that cross: a saddle from four straight edges, a half pipe from two
/// lines and two arcs, a rail through the middle, a ring; and what cannot be.
#[test]
fn a_surface_follows_its_rails() {
    use glam::DVec3;
    let at = |doc: &mut Document, h: &mut History, plane: OriginPlane, offset: f64, draw: &dyn Fn(&mut Sketch2d)| {
        let p = add(doc, h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(plane), offset: offset.to_string() });
        let mut s = Sketch2d::default();
        draw(&mut s);
        sketch_on(doc, h, PlaneRef::Construction(p), s)
    };
    let rail = |sketch| PathRef { sketch, curves: vec![], edges: vec![] };
    let loft = |a: &[FeatureId], rails: &[FeatureId]| FeatureKind::SurfaceLoft { sections: a.iter().map(|s| (*s, vec![])).collect(), ruled: false, closed: false, rails: rails.iter().map(|r| rail(*r)).collect() };
    // where a point of each plane's sketch is
    let (mut doc, mut h) = (Document::new("rails"), History::new());
    let probe = [(DVec3::Y, DVec3::Z), (DVec3::X, DVec3::Z)].map(|(x, y)| construct_geom::Frame3 { origin: DVec3::ZERO, x, y });
    let to = |f: &construct_geom::Frame3, p: DVec3| { let d = p - f.origin; [d.dot(f.x), d.dot(f.y)] };
    let side = |f: usize, p: DVec3| probe[f].normalized().z().dot(p);
    let line = |doc: &mut Document, h: &mut History, f: usize, a: DVec3, b: DVec3| {
        let plane = [OriginPlane::YZ, OriginPlane::XZ][f];
        at(doc, h, plane, side(f, a), &|s| { s.add_line_xy(to(&probe[f], a), to(&probe[f], b)); })
    };
    // z = x/2 + y/2 - xy/10 over a square of 10
    let z = |x: f64, y: f64| x / 2.0 + y / 2.0 - x * y / 10.0;
    let c = |x: f64, y: f64| DVec3::new(x, y, z(x, y));
    let (a, b) = (line(&mut doc, &mut h, 0, c(0.0, 0.0), c(0.0, 10.0)), line(&mut doc, &mut h, 0, c(10.0, 0.0), c(10.0, 10.0)));
    let (u, v) = (line(&mut doc, &mut h, 1, c(0.0, 0.0), c(10.0, 0.0)), line(&mut doc, &mut h, 1, c(0.0, 10.0), c(10.0, 10.0)));
    let saddle = add(&mut doc, &mut h, loft(&[a, b], &[u, v]));
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let n = 400;
    let mut want = 0.0;
    for i in 0..n {
        for j in 0..n {
            let (x, y) = ((i as f64 + 0.5) * 10.0 / n as f64, (j as f64 + 0.5) * 10.0 / n as f64);
            want += (1.0 + (0.5 - y / 10.0).powi(2) + (0.5 - x / 10.0).powi(2)).sqrt() * (10.0 / n as f64).powi(2);
        }
    }
    let got = sheet_area(&s, BodyId(saddle, 0));
    assert!((got - want).abs() < 1e-4, "{got} {want}");
    for p in &s.body(BodyId(saddle, 0)).unwrap().mesh.positions {
        assert!((p[2] as f64 - z(p[0] as f64, p[1] as f64)).abs() < 1e-5, "{p:?}");
    }
    // a rail more, through the middle of the first two and up between them
    let mid = {
        let f = probe[1];
        let (p, q, m) = (to(&f, DVec3::new(0.0, 5.0, z(0.0, 5.0))), to(&f, DVec3::new(10.0, 5.0, z(10.0, 5.0))), to(&f, DVec3::new(5.0, 5.0, 6.0)));
        at(&mut doc, &mut h, OriginPlane::XZ, side(1, DVec3::new(0.0, 5.0, 0.0)), &|s| { s.add_spline(&[p, m, q], false); })
    };
    let saddle = add(&mut doc, &mut h, loft(&[a, b], &[u, mid, v]));
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let m = &s.body(BodyId(saddle, 0)).unwrap().mesh;
    let top = m.positions.iter().map(|p| p[2]).fold(0.0, f32::max);
    assert!((top - 6.0).abs() < 0.05, "{top}");
    // its outline is the same four edges
    let on = |p: &[f32; 3]| p[0].abs() < 1e-4 || (p[0] - 10.0).abs() < 1e-4 || p[1].abs() < 1e-4 || (p[1] - 10.0).abs() < 1e-4;
    assert!(m.positions.iter().filter(|p| on(p)).all(|p| (p[2] as f64 - z(p[0] as f64, p[1] as f64)).abs() < 1e-4 || (p[1] - 5.0).abs() > 1e-3));
    // a rail that passes the second line by
    let short = line(&mut doc, &mut h, 1, c(0.0, 0.0), DVec3::new(9.0, 0.0, 4.0));
    let saddle = add(&mut doc, &mut h, loft(&[a, b], &[u, v]));
    let told = |doc: &mut Document, e: &mut Engine, kind| { Command::EditFeature { id: saddle, kind }.apply(doc).unwrap(); let s = e.recompute(doc); s.status[&saddle].errors.join("; ") };
    let t = told(&mut doc, &mut e, loft(&[a, b], &[short, v]));
    assert!(t.contains("has to cross the outline"), "{t}");
    let FeatureKind::SurfaceLoft { sections, rails, .. } = loft(&[a, b], &[u, v]) else { unreachable!() };
    let t = told(&mut doc, &mut e, FeatureKind::SurfaceLoft { sections: sections.clone(), ruled: true, closed: false, rails });
    assert!(t.contains("neither ruled nor closed"), "{t}");
    let t = told(&mut doc, &mut e, FeatureKind::SurfaceLoft { sections, ruled: false, closed: true, rails: vec![] });
    assert!(t.contains("three sections"), "{t}");

    // four circles round an axis, closed: near a ring
    let (mut doc, mut h) = (Document::new("ring"), History::new());
    let mut secs = vec![];
    for (f, sign) in [(1, 1.0), (0, 1.0), (1, -1.0), (0, -1.0)] {
        let out = [DVec3::Y, DVec3::X][f] * 20.0 * sign;
        secs.push((at(&mut doc, &mut h, [OriginPlane::YZ, OriginPlane::XZ][f], 0.0, &|s| { s.add_circle(to(&probe[f], out), 5.0); }), vec![]));
    }
    let ring = add(&mut doc, &mut h, FeatureKind::SurfaceLoft { sections: secs, ruled: false, closed: true, rails: vec![] });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let (got, torus) = (sheet_area(&s, BodyId(ring, 0)), 4.0 * PI * PI * 100.0);
    assert!((got / torus - 1.0).abs() < 0.03, "{got} {torus}");
}

/// Two blocks, one turned so that a step between them is narrower than the wall: the hollow would
/// cross itself there, and was taken without a word.
#[test]
fn a_shell_whose_walls_run_into_each_other_is_refused() {
    for (turn, sound) in [("30 deg", false), ("20 deg", true)] {
        let (mut doc, mut h, mut e) = (Document::default(), History::new(), engine());
        let mut add = |kind| h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
        let block = |x: &str, y: &str, z: &str| FeatureKind::Primitive {
            kind: PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() },
            plane: PlaneRef::Origin(OriginPlane::XY),
            origin: ["0".into(), "0".into(), "0".into()],
            op: BodyOp::NewBody,
            targets: vec![],
        };
        let a = BodyId(add(block("20", "12", "10")), 0);
        let b = BodyId(add(block("14", "8", "9")), 0);
        add(FeatureKind::Move { bodies: vec![b], translate: ["8".into(), "5".into(), "-3".into()], axis: OriginAxis::Z, angle: turn.into() });
        add(FeatureKind::Combine { target: a, tools: vec![b], op: BodyOp::Join, keep_tools: false });
        let whole = volume(&e.recompute(&doc), a);
        let mut h = h;
        let shell = h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Shell { body: a, open_faces: vec![], thickness: "1".into() }, index: None }).unwrap().feature.unwrap();
        let scene = e.recompute(&doc);
        let said = scene.status.get(&shell).and_then(|s| s.errors.first().cloned());
        if sound {
            assert!(said.is_none() && volume(&scene, a) < 0.8 * whole, "{said:?}");
        } else {
            assert!(said.is_some_and(|e| e.contains("thinner wall")) && volume(&scene, a) == whole);
        }
    }
}

/// Offset Body asks as Shell does: a body whose faces run into each other is none. The volumes are
/// those of two blocks grown or shrunk and joined; turned by 30 degrees they leave a step of 0.07.
#[test]
fn an_offset_whose_faces_run_into_each_other_is_refused() {
    for (turn, distance, right) in [
        ("0 deg", "-1", Some(1744.0)),
        ("0 deg", "3", Some(8880.0)),
        ("20 deg", "-1", Some(1810.239)),
        ("20 deg", "1", Some(4590.086)),
        ("30 deg", "-1", None),
        ("30 deg", "1", None),
    ] {
        let (mut doc, mut h, mut e) = (Document::default(), History::new(), engine());
        let mut add = |kind| h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
        let block = |x: &str, y: &str, z: &str| FeatureKind::Primitive {
            kind: PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() },
            plane: PlaneRef::Origin(OriginPlane::XY),
            origin: ["0".into(), "0".into(), "0".into()],
            op: BodyOp::NewBody,
            targets: vec![],
        };
        let a = BodyId(add(block("20", "12", "10")), 0);
        let b = BodyId(add(block("14", "8", "9")), 0);
        add(FeatureKind::Move { bodies: vec![b], translate: ["8".into(), "5".into(), "-3".into()], axis: OriginAxis::Z, angle: turn.into() });
        add(FeatureKind::Combine { target: a, tools: vec![b], op: BodyOp::Join, keep_tools: false });
        let whole = volume(&e.recompute(&doc), a);
        let mut h = h;
        let off = h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::OffsetBody { body: a, distance: distance.into(), rounded: false }, index: None }).unwrap().feature.unwrap();
        let scene = e.recompute(&doc);
        let no = scene.status.get(&off).and_then(|s| s.errors.first().cloned());
        let now = volume(&scene, a);
        match right {
            Some(v) => assert!(no.is_none() && (now - v).abs() < 1e-3, "{turn} {distance}: {now} for {v}, {no:?}"),
            None => assert!(no.is_some_and(|e| e.contains("shorter one")) && now == whole, "{turn} {distance}: {now}"),
        }
    }
}

/// Draft asks as Shell does: the sides of a hollow block tilted until one runs through the other.
#[test]
fn a_draft_that_runs_faces_into_each_other_is_refused() {
    // (the block is 8 wide and 20 high: its sides meet at 11.3 degrees, those with a wall of 1 between
    // them at 3.0)
    for (hollow, room) in [(false, 11.0), (true, 2.9)] {
        for angle in [2.0f64, 5.0, 10.0, 20.0, -5.0, -20.0] {
            let (mut doc, mut h, mut e) = (Document::default(), History::new(), engine());
            let mut add = |kind| h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
            let b = add(FeatureKind::Primitive {
                kind: PrimitiveKind::Box { x: "8".into(), y: "12".into(), z: "20".into() },
                plane: PlaneRef::Origin(OriginPlane::XY),
                origin: ["0".into(), "0".into(), "0".into()],
                op: BodyOp::NewBody,
                targets: vec![],
            });
            let body = BodyId(b, 0);
            if hollow {
                add(FeatureKind::Shell { body, open_faces: vec![], thickness: "1".into() });
            }
            let whole = volume(&e.recompute(&doc), body);
            let faces = ["+x", "-x"].map(|s| FaceRef { body, name: format!("{b}:{s}"), hint: None }).to_vec();
            let draft = h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Draft { faces, plane: PlaneRef::Origin(OriginPlane::XY), angle: format!("{angle} deg"), flip: false }, index: None }).unwrap().feature.unwrap();
            let scene = e.recompute(&doc);
            let said = scene.status.get(&draft).and_then(|s| s.errors.first().cloned());
            let now = volume(&scene, body);
            if angle < room {
                let right = whole - 12.0 * 20.0 * 20.0 * angle.to_radians().tan();
                assert!(said.is_none() && (now - right).abs() < 1e-6, "{hollow} {angle}: {now} for {right}, {said:?}");
            } else {
                assert!(said.is_some_and(|e| e.contains("smaller angle")) && now == whole, "{hollow} {angle}: {now}");
            }
        }
    }
}

/// Both rims of a disc rounded in one step, where the kernel does one after the other: what comes
/// after finds each round by its name, whichever rim was clicked first, saved and opened, and with the
/// disc made larger or higher. (Two rounds of one size that just meet are one ring, and one face.)
#[test]
fn what_follows_both_rounds_of_a_disc_finds_them() {
    let mut seen = vec![];
    for turned in [false, true] {
        let (mut doc, mut h, mut e) = (Document::new("disc"), History::new(), engine());
        let set = |doc: &mut Document, h: &mut History, name: &str, to: &str| {
            h.apply(doc, &Command::SetParam { name: name.into(), expr: to.into(), comment: String::new() }).unwrap();
        };
        set(&mut doc, &mut h, "r", "10 mm");
        set(&mut doc, &mut h, "high", "4 mm");
        let d = add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "r".into(), height: "high".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] });
        let body = BodyId(d, 0);
        e.recompute(&doc);
        // (all but the seam)
        let mut rims: Vec<String> = e.edge_names(body).into_values().filter(|n| n.contains("top") || n.contains("bottom")).collect();
        rims.sort();
        assert_eq!(rims.len(), 2, "{rims:?}");
        if turned {
            rims.reverse();
        }
        let edge = |n: &String| vec![EdgeRef { body, name: n.clone(), hint: None }];
        let size = |n: &String| String::from(if n.contains("top") { "1.5" } else { "2.5" });
        let one = |how, radius: String| FeatureKind::Fillet { edges: edge(&rims[0]), radius, radius_end: String::new(), how };
        let how = RoundHow { sets: vec![RoundSet { edges: edge(&rims[1]), size: size(&rims[1]), kind: Default::default() }], ..Default::default() };
        let round = add(&mut doc, &mut h, one(how, size(&rims[0])));
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let mut names: Vec<String> = s.body(body).unwrap().face_names.iter().filter(|n| n.starts_with(&format!("{round}:"))).cloned().collect();
        names.sort();
        assert_eq!(names.len(), 2, "{names:?}");
        let of = |what: &str| names.iter().find(|n| n.contains(what)).unwrap_or_else(|| panic!("{what}: {names:?}")).clone();
        let (top, low) = (of("top"), of("bottom"));
        // a surface off the upper round, and a groove through the lower one whose edge is bevelled
        let sheet = add(&mut doc, &mut h, FeatureKind::OffsetSurface { faces: vec![FaceRef { body, name: top.clone(), hint: None }], distance: "1".into() });
        let groove = add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "3".into(), y: "60".into(), z: "1".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["-1.5".into(), "-30".into(), "0".into()], op: BodyOp::Cut, targets: vec![body] });
        e.recompute(&doc);
        let mut beside: Vec<String> = e.edge_names(body).into_values().filter(|n| n.contains(&low) && n.contains(&format!("{groove}:+z"))).collect();
        beside.sort();
        let bevel = add(&mut doc, &mut h, FeatureKind::Chamfer { edges: vec![EdgeRef { body, name: beside[0].clone(), hint: None }], distance: "0.2".into(), kind: Default::default(), second: String::new(), flip: false });
        for (size, high) in [("10 mm", "4 mm"), ("14 mm", "4 mm"), ("9 mm", "4 mm"), ("9 mm", "5 mm"), ("9 mm", "4 mm")] {
            set(&mut doc, &mut h, "r", size);
            set(&mut doc, &mut h, "high", high);
            let back: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
            for scene in [e.recompute(&doc), engine().recompute(&back)] {
                assert_eq!(scene.errors(), 0, "{turned} {size}: {:?}", scene.status);
                assert!(scene.status.values().all(|s| s.warnings.is_empty()), "{turned} {size}: {:?}", scene.status);
                let (b, off) = (scene.body(body).unwrap(), scene.body(BodyId(sheet, 0)).unwrap());
                assert!(b.problems.is_empty() && off.problems.is_empty());
                // the surface stands off the upper round, not the lower
                let low = off.mesh.positions.iter().fold(f32::MAX, |m, p| m.min(p[2]));
                assert!((low - if high == "5 mm" { 3.5 } else { 2.5 }).abs() < 1e-3, "{turned} {size} {high}: {low}");
                let mut faces = b.face_names.clone();
                faces.sort();
                assert!(faces.iter().any(|n| n.starts_with(&format!("{bevel}:"))), "{faces:?}");
                seen.push((turned, size, volume(&scene, body), sheet_area(&scene, BodyId(sheet, 0)), faces));
            }
        }
    }
    let half = seen.len() / 2;
    for (a, b) in seen[..half].iter().zip(&seen[half..]) {
        // (the second of two rounds that just meet is a hundred-millionth smaller)
        assert!((a.2 - b.2).abs() < 1e-5 && (a.3 - b.3).abs() < 1e-5 && a.4 == b.4, "{a:?}\n{b:?}");
    }
}

/// Two rounds of one size that just meet are one ring: it has one name, whichever rim came first, and
/// keeps it as the lower round's where the disc grows higher.
#[test]
fn two_rounds_in_one_ring_have_one_name() {
    let mut seen = vec![];
    for turned in [false, true] {
        let (mut doc, mut h, mut e) = (Document::new("ring"), History::new(), engine());
        h.apply(&mut doc, &Command::SetParam { name: "high".into(), expr: "4 mm".into(), comment: String::new() }).unwrap();
        let d = add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "10".into(), height: "high".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] });
        let body = BodyId(d, 0);
        e.recompute(&doc);
        let mut rims: Vec<String> = e.edge_names(body).into_values().filter(|n| n.contains("top") || n.contains("bottom")).collect();
        rims.sort();
        if turned {
            rims.reverse();
        }
        add(&mut doc, &mut h, FeatureKind::Fillet { edges: rims.iter().map(|n| EdgeRef { body, name: n.clone(), hint: None }).collect(), radius: "2".into(), radius_end: String::new(), how: Default::default() });
        for (high, many) in [("4 mm", 3), ("5 mm", 5), ("4 mm", 3)] {
            h.apply(&mut doc, &Command::SetParam { name: "high".into(), expr: high.into(), comment: String::new() }).unwrap();
            let s = e.recompute(&doc);
            assert_eq!(s.errors(), 0, "{:?}", s.status);
            let mut names = s.body(body).unwrap().face_names.clone();
            names.sort();
            assert_eq!(names.len(), many, "{names:?}");
            assert!(names.iter().any(|n| n.contains(":blend[") && n.contains("bottom")), "{names:?}");
            seen.push(names);
        }
    }
    assert_eq!(seen[..3], seen[3..]);
}

/// Delete Face asks as Draft does: a tilted wall of a notch taken away where a ball stands in the way
/// of its neighbours made it an unsound body.
#[test]
fn a_wall_whose_neighbours_run_into_others_stays() {
    use glam::DVec3;
    let (mut doc, mut h, mut e) = (Document::default(), History::new(), engine());
    let b = add(&mut doc, &mut h, bx("38.3", "17.3", "12.7", ["0", "0", "0"]));
    let body = BodyId(b, 0);
    let zero = || ["0".to_string(), "0".to_string(), "0".to_string()];
    let turned = |x: f64, y: f64, z: f64, a: f64| PlaneRef::Fixed(construct_geom::Frame3 { origin: DVec3::new(x, y, z), x: DVec3::new(a.cos(), a.sin(), 0.0), y: DVec3::new(-a.sin(), a.cos(), 0.0) });
    add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Sphere { radius: "5.1".into() }, plane: turned(3.2, 2.4, 6.8, 0.4), origin: zero(), op: BodyOp::Join, targets: vec![body] });
    let notch = add(&mut doc, &mut h, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "8.6".into(), y: "8.4".into(), z: "11.2".into() }, plane: turned(4.2, 5.1, 1.0, 0.8), origin: zero(), op: BodyOp::Cut, targets: vec![body] });
    let wall = || vec![FaceRef { body, name: format!("{notch}:-x"), hint: None }];
    add(&mut doc, &mut h, FeatureKind::Draft { faces: wall(), plane: turned(0.0, 0.0, 6.9, 0.0), angle: "7".into(), flip: false });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let whole = volume(&s, body);
    let gone = add(&mut doc, &mut h, FeatureKind::DeleteFace { faces: wall() });
    let s = e.recompute(&doc);
    assert!(s.body(body).unwrap().problems.is_empty(), "{:?}", s.body(body).unwrap().problems);
    assert!(s.status[&gone].errors.first().is_some_and(|t| t.contains("close the gap")) && volume(&s, body) == whole, "{:?}", s.status[&gone].errors);
}

/// Ruled on curves of a sketch: square to its plane, in it, leaned and one way along, on either side, against areas by hand.
#[test]
fn a_ruled_surface_stands_on_a_sketch() {
    use RuledWay::{Along, Normal, Tangent};
    let (mut doc, mut h) = (Document::new("ruled"), History::new());
    let plane = add(&mut doc, &mut h, FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: "10".into() });
    let mut ring = Sketch2d::default();
    ring.add_circle([0.0, 0.0], 5.0);
    let ring = sketch_on(&mut doc, &mut h, PlaneRef::Construction(plane), ring);
    let mut two = Sketch2d::default();
    let p: Vec<u32> = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [30.0, 0.0], [30.0, 7.0]].iter().map(|q| two.add_point(q[0], q[1])).collect();
    let (l1, l2) = (two.add_line(p[0], p[1]), two.add_line(p[1], p[2]));
    let alone = two.add_line(p[3], p[4]);
    let two = sketch_on(&mut doc, &mut h, PlaneRef::Construction(plane), two);
    let kind = |sketch, curves: &[u32], way: RuledWay, a: &str, flip, mitred| FeatureKind::Ruled { edges: vec![], way, distance: "3".into(), angle: a.into(), flip, mitred, join: false, sketch: Some(sketch), curves: curves.to_vec() };
    let id = add(&mut doc, &mut h, kind(ring, &[], Tangent, "", false, false));
    assert_eq!(doc.format_needed(), 9);
    assert!(doc.feature(id).unwrap().kind.depends_on().contains(&ring));
    let mut e = engine();
    let ell = [l1, l2];
    // the corner of the L on the outside is a quarter disc or a square, on the inside the strips meet
    for (what, k, want, z) in [
        ("a tube", vec![kind(ring, &[], Tangent, "", false, false)], 30.0 * PI, [10.0, 13.0]),
        ("a tube down", vec![kind(ring, &[], Tangent, "", true, false)], 30.0 * PI, [7.0, 10.0]),
        ("a disc round it or in it", vec![kind(ring, &[], Normal, "", false, false), kind(ring, &[], Normal, "", true, false)], 39.0 * PI + 21.0 * PI, [10.0, 10.0]),
        ("along z", vec![kind(ring, &[], Along(AxisRef::Origin(OriginAxis::Z)), "", false, false)], 30.0 * PI, [10.0, 13.0]),
        ("a wall on the L", vec![kind(two, &ell, Tangent, "", false, false)], 60.0, [10.0, 13.0]),
        ("beside the L, both sides, rounded", vec![kind(two, &ell, Normal, "", false, false), kind(two, &ell, Normal, "", true, false)], 60.0 + 9.0 * PI / 4.0 + 51.0, [10.0, 10.0]),
        ("beside the L, both sides, mitred", vec![kind(two, &ell, Normal, "", false, true), kind(two, &ell, Normal, "", true, true)], 69.0 + 51.0, [10.0, 10.0]),
        ("a dish and a hill, leaned to one side", vec![kind(ring, &[], Normal, "30 deg", false, false), kind(ring, &[], Normal, "30 deg", true, false)], 60.0 * PI, [10.0, 11.5]),
        ("one line of three", vec![kind(two, &[alone], Tangent, "30 deg", false, false)], 21.0, [10.0, 10.0 + 3.0 * (PI / 6.0).cos()]),
    ] {
        let mut sum = 0.0;
        for k in k {
            h.apply(&mut doc, &Command::EditFeature { id, kind: k }).unwrap();
            let s = e.recompute(&doc);
            assert_eq!((s.errors(), s.bodies.len()), (0, 1), "{what}: {:?}", s.status[&id]);
            let b = &s.bodies[0];
            assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
            sum += sheet_area(&s, b.id);
            let (lo, hi) = b.mesh.positions.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p[2]), h.max(p[2])));
            assert!((f64::from(lo) - z[0]).abs() < 1e-4 && (f64::from(hi) - z[1]).abs() < 1e-4, "{what}: {lo} {hi}");
        }
        assert!((sum - want).abs() < 1e-4, "{what}: {sum} for {want}");
    }
    // all of the curves: two surfaces, one for each chain
    h.apply(&mut doc, &Command::EditFeature { id, kind: kind(two, &[], Tangent, "", false, false) }).unwrap();
    let s = e.recompute(&doc);
    let all: f64 = s.bodies.iter().map(|b| sheet_area(&s, b.id)).sum();
    assert!(s.errors() == 0 && s.bodies.len() == 2 && (all - 81.0).abs() < 1e-6, "{all} {:?}", s.status[&id]);
    // joined to nothing: refused
    let mut k = kind(two, &[], Tangent, "", false, false);
    if let FeatureKind::Ruled { join, .. } = &mut k {
        *join = true;
    }
    h.apply(&mut doc, &Command::EditFeature { id, kind: k }).unwrap();
    assert!(e.recompute(&doc).status[&id].errors[0].contains("no surface to join"));
}
