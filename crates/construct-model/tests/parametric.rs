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
                    targets: vec![],
                },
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
                    targets: vec![body],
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
                    targets: vec![],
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
                    },
                    join: false,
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
                targets: vec![],
            },
            index: None,
        },
    );
    assert!(err.is_err());
}

#[test]
fn json_round_trip_is_lossless_and_scripts_parse() {
    let mut doc = Document::new("rt");
    let mut h = History::new();
    plate(&mut doc, &mut h);
    let text = doc.to_json();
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
            },
            join: false,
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
            targets: vec![],
        },
    );
    let two = add(
        &mut doc,
        &mut h,
        FeatureKind::Extrude {
            sketch: skf,
            profiles: vec![],
            extent: Extent::TwoSides("3".into(), "1".into()),
            op: BodyOp::NewBody,
            targets: vec![],
        },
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
