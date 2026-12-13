//! Persistence and import/export round trips on real geometry.

use construct_io::*;
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, SceneBodyKind};
use construct_model::*;
use std::f64::consts::PI;

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| {
        Box::new(construct_kernel_ogeom::OgeomSession::new())
    }));
    wire_engine(&mut e);
    e
}

fn tmpdir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("construct-io-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn holed_box() -> Document {
    let mut doc = Document::new("holed box");
    let mut h = History::new();
    h.apply(
        &mut doc,
        &Command::SetParam {
            name: "size".into(),
            expr: "30 mm".into(),
            comment: "edge length".into(),
        },
    )
    .unwrap();
    let b = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Primitive {
                    kind: PrimitiveKind::Box {
                        x: "size".into(),
                        y: "size".into(),
                        z: "size / 3".into(),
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
    h.apply(
        &mut doc,
        &Command::AddFeature {
            name: None,
            kind: FeatureKind::Primitive {
                kind: PrimitiveKind::Cylinder {
                    radius: "5".into(),
                    height: "40".into(),
                },
                plane: PlaneRef::Origin(OriginPlane::XY),
                origin: ["15".into(), "15".into(), "-5".into()],
                op: BodyOp::Cut,
                targets: vec![BodyId(b, 0)],
            },
            index: None,
        },
    )
    .unwrap();
    doc
}

fn solid_volume(scene: &construct_model::engine::Scene) -> f64 {
    scene
        .bodies
        .iter()
        .map(|b| match &b.kind {
            SceneBodyKind::Solid { mass, .. } => mass.as_ref().unwrap().volume,
            _ => 0.0,
        })
        .sum()
}

#[test]
fn save_load_is_lossless_atomic_and_keeps_backup() {
    let d = tmpdir("save");
    let p = d.join("part.construct");
    let mut doc = holed_box();
    doc.attachments.insert(
        "note.stl".into(),
        construct_mesh::write_stl_binary(&construct_mesh::TriMesh::default(), "x"),
    );
    assert!(save(&doc, &p).unwrap().is_none());
    let back = load(&p).unwrap();
    assert_eq!(back, doc);
    assert_eq!(back.attachments, doc.attachments);
    // second save keeps the first as .bak
    doc.meta.description = "v2".into();
    let bak = save(&doc, &p).unwrap().expect("backup");
    assert_eq!(load(&bak).unwrap().meta.description, "");
    assert_eq!(load(&p).unwrap().meta.description, "v2");
    // no temp files left behind
    let names: Vec<String> = std::fs::read_dir(&d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    // geometry recomputed from the loaded file matches
    let v1 = solid_volume(&engine().recompute(&doc));
    let v2 = solid_volume(&engine().recompute(&back));
    assert!(
        (v1 - v2).abs() < 1e-9 && (v1 - (9000.0 - PI * 250.0)).abs() < 1e-6,
        "{v1} {v2}"
    );
}

#[test]
fn hostile_archives_are_refused() {
    assert!(from_bytes(b"not a zip").is_err());
    // a zip with an attachment name that tries to escape
    let mut doc = Document::new("evil");
    doc.attachments.insert("ok.stl".into(), vec![1, 2, 3]);
    let bytes = to_bytes(&doc).unwrap();
    let text = String::from_utf8_lossy(&bytes).to_string();
    assert!(text.contains("ok.stl"));
    let mut m = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    use std::io::Write;
    m.start_file("manifest.json", o).unwrap();
    m.write_all(br#"{"format":"construct","format_version":1,"writer":"x","attachments":["../../evil.txt"]}"#).unwrap();
    m.start_file("document.json", o).unwrap();
    m.write_all(Document::new("e").to_json().as_bytes())
        .unwrap();
    let evil = m.finish().unwrap().into_inner();
    let err = from_bytes(&evil).unwrap_err().to_string();
    assert!(err.contains("unsafe"), "{err}");
}

#[test]
fn mesh_exports_reimport_with_the_same_volume() {
    let d = tmpdir("mesh");
    let doc = holed_box();
    let mut e = engine();
    e.quality = construct_geom::Quality {
        chord: 0.01,
        angle: 0.1,
    };
    let scene = e.recompute(&doc);
    let exact = solid_volume(&scene);
    for (fmt, ext) in [
        (ExportFormat::StlBinary, "stl"),
        (ExportFormat::StlAscii, "stl"),
        (ExportFormat::Obj, "obj"),
        (ExportFormat::ThreeMf, "3mf"),
    ] {
        let bytes = export(&mut e, &scene, None, fmt).unwrap();
        let name = format!("out.{ext}");
        let m = decode_mesh(&name, &bytes).unwrap();
        let a = construct_mesh::analyse(
            &construct_mesh::TriMesh {
                positions: m.positions,
                indices: m.indices,
            },
            45.0,
        );
        assert!(a.watertight(), "{fmt:?}: {a:?}");
        assert_eq!(a.inconsistent_edges, 0, "{fmt:?}");
        // tessellation is within chord tolerance: volume within 0.5%
        assert!(
            (a.volume - exact).abs() / exact < 5e-3,
            "{fmt:?}: {} vs {exact}",
            a.volume
        );
        // import as a mesh body into a new document
        let p = d.join(&name);
        std::fs::write(&p, &bytes).unwrap();
        let mut d2 = Document::new("import");
        let mut h = History::new();
        h.apply_all(&mut d2, "import", &import_commands(&p).unwrap())
            .unwrap();
        let s2 = engine().recompute(&d2);
        assert_eq!(s2.errors(), 0, "{:?}", s2.status);
        assert!(matches!(s2.bodies[0].kind, SceneBodyKind::Mesh));
    }
}

#[test]
fn step_export_reimports_as_exact_solid() {
    let d = tmpdir("step");
    let doc = holed_box();
    let mut e = engine();
    let scene = e.recompute(&doc);
    let exact = solid_volume(&scene);
    let bytes = export(&mut e, &scene, None, ExportFormat::Step).unwrap();
    assert!(String::from_utf8_lossy(&bytes).starts_with("ISO-10303-21;"));
    let p = d.join("part.step");
    std::fs::write(&p, &bytes).unwrap();
    let mut d2 = Document::new("imported");
    let mut h = History::new();
    h.apply_all(&mut d2, "import", &import_commands(&p).unwrap())
        .unwrap();
    // the import survives a save/load cycle (the STEP is embedded)
    let p2 = d.join("imported.construct");
    save(&d2, &p2).unwrap();
    let d3 = load(&p2).unwrap();
    let s3 = engine().recompute(&d3);
    assert_eq!(s3.errors(), 0, "{:?}", s3.status);
    let v = solid_volume(&s3);
    assert!((v - exact).abs() / exact < 1e-9, "{v} vs {exact}");
    // and imported solids can be modelled on: fillet nothing, but cut a hole through
    let imp = d3.features[0].id;
    let mut d4 = d3.clone();
    Command::AddFeature {
        name: None,
        kind: FeatureKind::Primitive {
            kind: PrimitiveKind::Sphere { radius: "3".into() },
            plane: PlaneRef::Origin(OriginPlane::XY),
            origin: ["5".into(), "5".into(), "10".into()],
            op: BodyOp::Cut,
            targets: vec![BodyId(imp, 0)],
        },
        index: None,
    }
    .apply(&mut d4)
    .unwrap();
    let s4 = engine().recompute(&d4);
    assert_eq!(s4.errors(), 0, "{:?}", s4.status);
    let v4 = solid_volume(&s4);
    assert!((v4 - (exact - 2.0 / 3.0 * PI * 27.0)).abs() < 1e-6, "{v4}");
}

#[test]
fn iges_export_reimports_as_exact_solid() {
    let d = tmpdir("iges");
    let doc = holed_box();
    let mut e = engine();
    let scene = e.recompute(&doc);
    let exact = solid_volume(&scene);
    let bytes = export(&mut e, &scene, None, ExportFormat::Iges).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    // fixed 80-column records, start section first
    assert!(text.lines().next().is_some_and(|l| l.len() == 80 && l.as_bytes()[72] == b'S'), "{}", &text[..200.min(text.len())]);
    let p = d.join("part.igs");
    std::fs::write(&p, &bytes).unwrap();
    let mut d2 = Document::new("imported");
    let mut h = History::new();
    h.apply_all(&mut d2, "import", &import_commands(&p).unwrap()).unwrap();
    let s2 = engine().recompute(&d2);
    assert_eq!(s2.errors(), 0, "{:?}", s2.status);
    let v = solid_volume(&s2);
    assert!((v - exact).abs() / exact < 1e-9, "{v} vs {exact}");
}

#[test]
fn drawing_of_a_holed_box_has_true_size_views_and_hidden_hole() {
    let doc = holed_box();
    let mut e = engine();
    let scene = e.recompute(&doc);
    let spec = construct_drawing::Spec { scale: Some(1.0), ..Default::default() };
    let page = construct_io::drawing(&mut e, &scene, &spec).unwrap();
    use construct_drawing::{Item, Pen};
    let texts: Vec<String> = page.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None }).collect();
    // 30 × 10 front, 30 × 30 top, 30 × 10 right: overall dimensions read the model sizes
    assert_eq!(texts.iter().filter(|t| *t == "30").count(), 4, "{texts:?}");
    assert_eq!(texts.iter().filter(|t| *t == "10").count(), 2, "{texts:?}");
    // the through hole shows as hidden lines in the front and right views
    let hidden = page.items.iter().filter(|i| matches!(i, Item::Line { pen: Pen::Hidden, .. })).count();
    assert!(hidden >= 4, "hidden lines: {hidden}");
    let d = tmpdir("drawing");
    for ext in ["svg", "dxf", "pdf"] {
        let p = d.join(format!("box.{ext}"));
        let bytes = construct_io::drawing_bytes(&page, &p).unwrap();
        assert!(bytes.len() > 1000);
        if ext == "pdf" {
            construct_drawing::pdf::check(&bytes).unwrap();
        }
        std::fs::write(&p, bytes).unwrap();
    }
}

#[test]
fn stress_study_on_a_modelled_cantilever() {
    // a 100×10×10 box in aluminium, its -x face fixed, 100 N down on its +x face
    let mut doc = Document::new("beam");
    let mut h = History::new();
    let f = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Primitive {
                    kind: PrimitiveKind::Box { x: "100".into(), y: "10".into(), z: "10".into() },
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
    let body = BodyId(f, 0);
    h.apply(&mut doc, &Command::SetBodyMaterial { body, material: "Aluminium 6061".into() }).unwrap();
    let face = |n: &str| FaceRef { body, name: format!("{f}:{n}"), hint: None };
    doc.studies.push(StressStudy {
        name: "tip load".into(),
        body,
        cell: "1 mm".into(),
        material: String::new(),
        fixed: vec![face("-x")],
        loads: vec![StudyLoad::Force { faces: vec![face("+x")], force: ["0".into(), "0".into(), "-100".into()] }],
        delta_t: String::new(),
        thermal: None,
    });
    let mut e = engine();
    let scene = e.recompute(&doc);
    let r = construct_io::stress(&scene, &doc, &doc.studies[0]).unwrap();
    assert!(r.converged);
    // Timoshenko tip deflection for aluminium (E 68.9 GPa, ν 0.33)
    let (ee, nu) = (68_900.0, 0.33);
    let i = 1e4 / 12.0;
    let expect = 100.0 * 1e6 / (3.0 * ee * i) + 100.0 * 100.0 / (5.0 / 6.0 * ee / (2.0 * (1.0 + nu)) * 100.0);
    let tip: Vec<f64> = r.nodes.iter().zip(&r.displacement).filter(|(n, _)| n[0] == 100).map(|(_, d)| -d.z).collect();
    let mean = tip.iter().sum::<f64>() / tip.len() as f64;
    assert!((mean - expect).abs() / expect < 0.02, "{mean} vs {expect}");
    assert!((r.mass_g - 10_000.0 * 2.70 / 1000.0).abs() < 1e-9);
    // the study is saved with the document
    let d = tmpdir("study");
    let p = d.join("beam.construct");
    construct_io::save(&doc, &p).unwrap();
    assert_eq!(construct_io::load(&p).unwrap().studies, doc.studies);
}

#[test]
fn thermal_study_and_thermal_stress_on_a_modelled_bar() {
    // aluminium 100×10×10: −x held at 100 °C, 10 W into +x → +x at 100 + QL/(kA) = 159.88 °C
    let mut doc = Document::new("hot bar");
    let mut h = History::new();
    let f = h
        .apply(
            &mut doc,
            &Command::AddFeature {
                name: None,
                kind: FeatureKind::Primitive {
                    kind: PrimitiveKind::Box { x: "100".into(), y: "10".into(), z: "10".into() },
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
    let body = BodyId(f, 0);
    h.apply(&mut doc, &Command::SetBodyMaterial { body, material: "Aluminium 6061".into() }).unwrap();
    let face = |n: &str| FaceRef { body, name: format!("{f}:{n}"), hint: None };
    h.apply(
        &mut doc,
        &Command::SetThermalStudies {
            studies: vec![ThermalStudyDef {
                name: "heat".into(),
                body,
                cell: "2 mm".into(),
                material: String::new(),
                loads: vec![
                    ThermalLoadDef::Temperature { faces: vec![face("-x")], celsius: "100".into() },
                    ThermalLoadDef::HeatFlow { faces: vec![face("+x")], watts: "10".into() },
                ],
            }],
        },
    )
    .unwrap();
    let mut e = engine();
    let scene = e.recompute(&doc);
    let t = construct_io::thermal(&scene, &doc, &doc.thermal_studies[0]).unwrap();
    let want = 100.0 + 10.0 * 100.0 / (0.167 * 100.0);
    assert!((t.max - want).abs() < 1e-6 && (t.min - 100.0).abs() < 1e-9, "{} {}", t.min, t.max);
    // the same temperatures as a thermal-stress load: the −x end held, free to grow
    let st = StressStudy {
        name: "hot stress".into(),
        body,
        cell: "2 mm".into(),
        material: String::new(),
        fixed: vec![face("-x")],
        loads: vec![],
        delta_t: String::new(),
        thermal: Some(("heat".into(), "100".into())),
    };
    let r = construct_io::stress(&scene, &doc, &st).unwrap();
    // growth of the free end: α ∫ΔT dx = α · (ΔT_end / 2) · L (linear profile from 0)
    let grow = 23.6e-6 * (want - 100.0) / 2.0 * 100.0;
    let tip: Vec<f64> = r.nodes.iter().zip(&r.displacement).filter(|(n, _)| n[0] == 50).map(|(_, d)| d.x).collect();
    let mean = tip.iter().sum::<f64>() / tip.len() as f64;
    assert!((mean - grow).abs() / grow < 0.03, "{mean} vs {grow}");
    // a thermal study on another cell size is refused rather than mismatched
    let mut bad = st.clone();
    bad.cell = "1 mm".into();
    assert!(construct_io::stress(&scene, &doc, &bad).unwrap_err().contains("cell size"));
}

#[test]
fn bill_of_materials_groups_identical_parts_and_fills_the_drawing() {
    // a plate and three identical pins (one in brass, two in steel): three rows
    let mut doc = Document::new("bom");
    let mut h = History::new();
    let mut add = |doc: &mut Document, kind: FeatureKind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let bx = |x: &str, at: [&str; 3]| FeatureKind::Primitive {
        kind: PrimitiveKind::Box { x: x.into(), y: "20".into(), z: "5".into() },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: at.map(String::from),
        op: BodyOp::NewBody,
        targets: vec![],
    };
    let pin = |at: [&str; 3]| FeatureKind::Primitive {
        kind: PrimitiveKind::Cylinder { radius: "2".into(), height: "15".into() },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: at.map(String::from),
        op: BodyOp::NewBody,
        targets: vec![],
    };
    let plate = add(&mut doc, bx("60", ["0", "0", "0"]));
    let p1 = add(&mut doc, pin(["10", "10", "5"]));
    let p2 = add(&mut doc, pin(["30", "10", "5"]));
    let p3 = add(&mut doc, pin(["50", "10", "5"]));
    let mut hh = History::new();
    for (b, m) in [(plate, "Aluminium 6061"), (p1, "Steel"), (p2, "Steel"), (p3, "Brass")] {
        hh.apply(&mut doc, &Command::SetBodyMaterial { body: BodyId(b, 0), material: m.into() }).unwrap();
    }
    let mut e = engine();
    let scene = e.recompute(&doc);
    let rows = construct_io::bom(&scene, &doc);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!((rows[0].qty, rows[1].qty, rows[2].qty), (1, 2, 1));
    assert_eq!(rows[1].bodies, vec![BodyId(p1, 0), BodyId(p2, 0)]);
    let pin_v = PI * 4.0 * 15.0;
    assert!((rows[1].volume - pin_v).abs() < 1e-6);
    assert!((rows[1].mass_g.unwrap() - pin_v * 7.85 / 1000.0).abs() < 1e-9);
    assert!((rows[0].mass_g.unwrap() - 6000.0 * 2.70 / 1000.0).abs() < 1e-9);
    let csv = construct_io::bom_csv(&rows);
    assert_eq!(csv.lines().count(), 4);
    assert!(csv.lines().nth(2).unwrap().starts_with("2,"));
    // the drawing carries the table and one balloon per row
    let spec = construct_drawing::Spec { scale: Some(1.0), ..Default::default() };
    let page = construct_io::drawing_with_bom(&mut e, &scene, &doc, &spec).unwrap();
    use construct_drawing::Item;
    let texts: Vec<String> = page.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None }).collect();
    for t in ["ITEM", "Aluminium 6061", "Steel", "Brass", "16.2"] {
        assert!(texts.iter().any(|x| x == t), "{t} missing");
    }
    let d = tmpdir("bom");
    std::fs::write(d.join("bom.svg"), construct_drawing::to_svg(&page)).unwrap();
}

#[test]
fn auto_orientation_stands_a_mushroom_on_its_cap() {
    // a 10 × 10 × 30 stem under a 40 × 40 × 5 cap: as modelled the cap's underside (1500 mm²)
    // overhangs; upside down nothing does and the cap is the footprint
    let mut doc = Document::new("mushroom");
    let mut h = History::new();
    let mut add = |doc: &mut Document, kind: FeatureKind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let bx = |x: &str, z: &str, at: [&str; 3], op: BodyOp| FeatureKind::Primitive {
        kind: PrimitiveKind::Box { x: x.into(), y: x.into(), z: z.into() },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: at.map(String::from),
        op,
        targets: vec![],
    };
    add(&mut doc, bx("10", "30", ["15", "15", "0"], BodyOp::NewBody));
    add(&mut doc, bx("40", "5", ["0", "0", "30"], BodyOp::Join));
    let mut e = engine();
    let scene = e.recompute(&doc);
    let m = construct_io::print_mesh(&scene);
    let as_is = construct_mesh::orientation_of(&m, glam::DVec3::NEG_Z, 45.0);
    assert!((as_is.overhang_area - 1500.0).abs() < 1e-3, "{as_is:?}");
    let best = construct_mesh::best_orientation(&m, 45.0).unwrap();
    assert!(best.overhang_area < 1e-6 && (best.base_area - 1600.0).abs() < 1e-3, "{best:?}");
    assert!((best.down - glam::DVec3::Z).length() < 1e-9, "{best:?}");
    // turned that way it slices with the cap on the plate: the first layer is the cap's area
    let turned = construct_mesh::rotated(&m, &best);
    let a = construct_mesh::analyse(&turned, 45.0);
    assert!(a.overhang_area < 1e-6 && (a.bbox_max.z - a.bbox_min.z - 35.0).abs() < 1e-4);
}
