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
fn every_save_keeps_a_version_that_can_be_brought_back() {
    use construct_io::versions;
    let d = tmpdir("versions");
    let p = d.join("part.construct");
    // a file written before versions existed
    let mut doc = holed_box();
    let big: Vec<u8> = (0..200_000u32).flat_map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
    doc.attachments.insert("scan.stl".into(), big);
    std::fs::write(&p, to_bytes(&doc).unwrap()).unwrap();
    assert!(versions::list(&p).unwrap().is_empty());
    let first = doc.clone();
    let size = std::fs::metadata(&p).unwrap().len();
    doc.meta.description = "two".into();
    doc.features[0].name = "Base".into();
    save(&doc, &p).unwrap();
    // saving the same design again adds nothing
    save(&doc, &p).unwrap();
    let second = doc.clone();
    doc.attachments.clear();
    doc.features.pop();
    save(&doc, &p).unwrap();
    let v = versions::list(&p).unwrap();
    assert_eq!(v.iter().map(|x| x.id).collect::<Vec<_>>(), [1, 2, 3]);
    for (v, d) in v.iter().zip([&first, &second, &doc]) {
        let got = v.design().unwrap();
        assert_eq!((&got, &got.attachments), (d, &d.attachments));
    }
    assert_eq!(load(&p).unwrap(), doc);
    // the embedded file two versions share is stored once
    assert!(std::fs::metadata(&p).unwrap().len() < size + 20_000);
    // the old design still builds
    assert!((solid_volume(&engine().recompute(&v[0].design().unwrap())) - (9000.0 - PI * 250.0)).abs() < 1e-6);
    let c = versions::changes(&first, &second);
    assert!(c.iter().any(|l| l.starts_with("Renamed ") && l.ends_with(" to Base")), "{c:?}");
    assert!(versions::changes(&second, &doc).iter().any(|l| l.starts_with("Deleted ")));
    assert!(versions::changes(&doc, &doc).is_empty());
    // a milestone, then only the newest
    assert_eq!(versions::name(&p, 2, " Sent to print ").unwrap()[1].name, "Sent to print");
    assert!(versions::name(&p, 9, "x").is_err());
    assert_eq!(versions::list(&p).unwrap()[1].name, "Sent to print");
    assert_eq!(load(&p).unwrap(), doc);
    assert_eq!(versions::clear(&p).unwrap().len(), 1);
    assert_eq!((versions::list(&p).unwrap()[0].id, load(&p).unwrap()), (3, doc.clone()));
    // a recovery copy carries none
    let r = d.join("r.construct");
    construct_io::save_fresh(&doc, &r).unwrap();
    assert!(versions::list(&r).unwrap().is_empty());
}

#[test]
fn a_damaged_history_never_stops_a_save_or_gets_lost() {
    use construct_io::versions;
    use std::io::Write;
    let d = tmpdir("bad-history");
    let p = d.join("part.construct");
    let doc = holed_box();
    for bad in [r#"not json"#, r#"[{"id":1,"saved":0,"document":"history/7"}]"#, r#"[{"id":1,"saved":0,"document":"document.json","files":{"../x":"document.json"}}]"#, r#"[{"id":2,"saved":0,"document":"document.json"},{"id":2,"saved":0,"document":"document.json"}]"#] {
        let mut z = zip::ZipWriter::new_append(std::io::Cursor::new(to_bytes(&doc).unwrap())).unwrap();
        z.start_file("history.json", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(bad.as_bytes()).unwrap();
        let bytes = z.finish().unwrap().into_inner();
        std::fs::write(&p, &bytes).unwrap();
        // the design opens all the same
        assert_eq!(load(&p).unwrap(), doc);
        assert!(versions::list(&p).is_err(), "{bad}");
        save(&doc, &p).unwrap();
        assert_eq!(versions::list(&p).unwrap().len(), 1);
        let whole = (1..9).map(|n| d.join(format!("part.construct.history-{n}.bak"))).take_while(|p| p.exists()).last().unwrap();
        assert_eq!(std::fs::read(whole).unwrap(), bytes);
    }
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
    // its centre is marked from above, 3 mm past the rim, and its axis drawn from the sides
    let centres = |page: &construct_drawing::Page, kind: construct_drawing::ViewKind| {
        let v = *page.views.iter().find(|v| v.kind == kind).unwrap();
        let on = |p: &&glam::DVec2| p.cmpgt(v.at - 4.0).all() && p.cmplt(v.at + v.size + 4.0).all();
        let pts: Vec<_> = page.items.iter().filter_map(|i| if let Item::Line { pts, pen: Pen::Centre } = i { Some(pts) } else { None }).flatten().filter(on).map(|p| v.to_view(*p)).collect();
        pts.iter().fold(None, |m: Option<(glam::DVec2, glam::DVec2)>, p| Some(m.map_or((*p, *p), |(a, b)| (a.min(*p), b.max(*p)))))
    };
    use construct_drawing::ViewKind;
    let near = |got: Option<(glam::DVec2, glam::DVec2)>, lo: [f64; 2], hi: [f64; 2]| {
        let (a, b) = got.expect("centre lines");
        assert!(a.distance(lo.into()) < 1e-6 && b.distance(hi.into()) < 1e-6, "{a} {b}");
    };
    near(centres(&page, ViewKind::Top), [7.0, 7.0], [23.0, 23.0]);
    near(centres(&page, ViewKind::Front), [15.0, -3.0], [15.0, 13.0]);
    near(centres(&page, ViewKind::Right), [15.0, -3.0], [15.0, 13.0]);
    assert_eq!(centres(&page, ViewKind::Iso), None);
    // with hidden lines off the hole is only there from above; and they can be left off
    let bare = construct_io::drawing(&mut e, &scene, &construct_drawing::Spec { show_hidden: false, ..spec.clone() }).unwrap();
    near(centres(&bare, ViewKind::Top), [7.0, 7.0], [23.0, 23.0]);
    assert_eq!(centres(&bare, ViewKind::Front), None);
    let none = construct_io::drawing(&mut e, &scene, &construct_drawing::Spec { centres: false, ..spec.clone() }).unwrap();
    assert!(!none.items.iter().any(|i| matches!(i, Item::Line { pen: Pen::Centre, .. })));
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

/// A 60 × 40 × 20 block with a Ø10 hole down its middle and a separate plate behind it:
/// sections, a detail, and dimensions that follow the model.
fn d_front(d: &construct_model::drawing::Drawing) -> EdgeRef {
    let construct_model::drawing::DimKind::Between { a, .. } = &d.dims[3].kind else { panic!() };
    a.clone()
}

fn d_hole(d: &construct_model::drawing::Drawing) -> construct_model::drawing::PointRef {
    let construct_model::drawing::DimKind::Linear { b, .. } = &d.dims[2].kind else { panic!() };
    b.clone()
}

/// The thread of a hole is written where its diameter would be, also on a copy of it.
#[test]
fn drawings_name_the_thread_of_a_hole() {
    use construct_drawing::{Item, Tolerance, ViewKind};
    use construct_model::drawing::{DimKind, Drawing, DrawingDim};
    let (mut doc, mut h) = (Document::new("threads"), History::new());
    let mut add = |doc: &mut Document, kind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let o = || ["0".to_string(), "0".to_string(), "0".to_string()];
    let plate = add(&mut doc, FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "60".into(), y: "30".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: o(), op: BodyOp::NewBody, targets: vec![] });
    let body = BodyId(plate, 0);
    let mut s = construct_model::sketch::Sketch2d::default();
    s.add_point(15.0, 15.0);
    let sk = add(&mut doc, FeatureKind::Sketch { plane: PlaneRef::Face(FaceRef { body, name: format!("{plate}:+z"), hint: None }), sketch: s, projected: vec![] });
    let hole = |d: &str, thread: &str| FeatureKind::Hole {
        sketch: sk,
        place: None,
        points: vec![],
        kind: HoleKind::Counterbore { diameter: "12".into(), depth: "3".into() },
        diameter: d.into(),
        depth: HoleDepth::ThroughAll,
        tip_angle: String::new(),
        targets: vec![],
        thread: thread.into(),
    };
    let id = add(&mut doc, hole("7 mm", "M8x1"));
    add(&mut doc, FeatureKind::Pattern { bodies: vec![body], kind: PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::Y), spacing: "40".into(), count: "2".into(), second: None, spread: Default::default() }, join: false, skip: vec![] });
    let mut e = engine();
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let mut d = Drawing::new("Sheet 1", "threads");
    d.spec.dimensions = false;
    let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut Default::default()).unwrap();
    let rims = |r: f64| drawn.edges.iter().filter(move |x| x.info.circle.is_some_and(|c| (c.2 - r).abs() < 1e-9 && c.0.z.abs() < 10.5)).collect::<Vec<_>>();
    assert!(rims(3.5).iter().all(|x| x.thread.as_deref() == Some("M8x1")) && rims(6.0).iter().all(|x| x.thread.is_none()));
    let bodies: std::collections::BTreeSet<BodyId> = rims(3.5).iter().map(|x| x.body).collect();
    assert_eq!(bodies.len(), 2);
    let dim = |r: f64, tolerance| DrawingDim { view: ViewKind::Top, kind: DimKind::Round { edge: rims(r)[0].to_ref(), diameter: true, jog: false }, offset: [20.0, 20.0], prefix: "2x ".into(), suffix: " THRU".into(), tolerance };
    let mut said = |x: DrawingDim| {
        d.dims = vec![x];
        let (page, faults) = drawn.page(&d).unwrap();
        assert!(faults.is_empty(), "{faults:?}");
        page.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None }).find(|t| t.starts_with("2x")).unwrap()
    };
    assert_eq!(said(dim(3.5, None)), "2x M8x1 THRU");
    assert_eq!(said(dim(6.0, None)), "2x Ø12 THRU");
    assert_eq!(said(dim(3.5, Some(Tolerance::Equal(0.1)))), "2x Ø7 ±0.1 THRU");
    // a hole the thread does not fit, or a thread there is not, is said so
    for (w, t, why) in [("8", "M8", "needs a hole"), ("6", "M8", "needs a hole"), ("5", "M7.3", "no M7.3"), ("5", "6 mm", "not a metric thread"), ("5", "M6x", "not a metric thread")] {
        let mut bad = doc.clone();
        History::new().apply(&mut bad, &Command::EditFeature { id, kind: hole(w, t) }).unwrap();
        let s = e.recompute(&bad);
        assert!(s.status[&id].errors.iter().any(|m| m.contains(why)), "{w} {t}: {:?}", s.status[&id]);
    }
    // every size fits the hole it asks for and reads back from its own name
    for &(d, p) in construct_model::thread::SIZES {
        let t = construct_model::thread::Thread { diameter: d, pitch: p };
        assert_eq!(construct_model::thread::Thread::parse(&t.label()), Ok(t));
        t.check(t.drill()).unwrap();
    }
    assert_eq!(construct_model::thread::Thread::parse(" m10 × 1.5 ").unwrap().label(), "M10");
}

#[test]
fn a_saved_drawing_cuts_enlarges_and_follows_the_model() {
    // asking for the folder again empties it, and tests run side by side: one call, its own name
    let dir = tmpdir("saved-drawing");
    use construct_drawing::{AnnotationKind, DetailDef, DimDir, Item, SectionDef, ViewKind};
    use construct_model::drawing::{DimKind, Drawing, DrawingDim, DrawingNote, NoteAt, PointRef};
    let mut doc = Document::new("drawn");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "w".into(), expr: "60 mm".into(), comment: String::new() }).unwrap();
    let mut add = |kind, at: [&str; 3], op, targets| h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets }, index: None }).unwrap().feature.unwrap();
    let f = add(PrimitiveKind::Box { x: "w".into(), y: "40".into(), z: "20".into() }, ["0", "0", "0"], BodyOp::NewBody, vec![]);
    let body = BodyId(f, 0);
    add(PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() }, ["30", "20", "0"], BodyOp::Cut, vec![body]);
    add(PrimitiveKind::Box { x: "20".into(), y: "5".into(), z: "20".into() }, ["0", "50", "0"], BodyOp::NewBody, vec![]);
    let mut e = engine();
    let scene = e.recompute(&doc);
    let mut d = Drawing::new("Sheet 1", "drawn");
    d.spec.dimensions = false;
    // through the hole, seen from the front: a line across the top view, looked at from below it
    d.spec.sections = vec![SectionDef { name: 'A', of: ViewKind::Top, line: [[0.0, 20.0], [60.0, 20.0]], flip: true, half: false, uncut: false, steps: vec![], bend: None }];
    d.spec.details = vec![DetailDef { name: 'B', of: ViewKind::Section('A'), at: [30.0, 10.0], radius: 9.0, factor: 2.0 }];
    let mut cache = Default::default();
    let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut cache).unwrap();
    let cut = &drawn.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap();
    // the block is cut in two 25 × 20 areas either side of the hole; the plate is not cut
    let area = |l: &Vec<glam::DVec2>| (0..l.len()).map(|i| l[i].perp_dot(l[(i + 1) % l.len()])).sum::<f64>().abs() / 2.0;
    let areas: Vec<Vec<f64>> = cut.cut.iter().map(|b| b.iter().map(area).collect()).collect();
    assert_eq!(areas.iter().map(Vec::len).collect::<Vec<_>>(), vec![2, 0], "{areas:?}");
    assert!(areas[0].iter().all(|a| (a - 500.0).abs() < 1e-6), "{areas:?}");
    // drawn where the model is: x 0..60, z 0..20
    let xs = cut.curves.iter().flat_map(|c| &c.points).fold((f64::MAX, f64::MIN, f64::MAX, f64::MIN), |m, p| (m.0.min(p.x), m.1.max(p.x), m.2.min(p.y), m.3.max(p.y)));
    assert!((xs.0.abs() + (xs.1 - 60.0).abs() + xs.2.abs() + (xs.3 - 20.0).abs()) < 1e-6, "{xs:?}");
    // dimensions: the block's width at a corner pair, the hole, its place, front to back
    let near = |a: [f64; 3], b: [f64; 3]| {
        let (a, b) = (glam::DVec3::from(a), glam::DVec3::from(b));
        drawn.edges.iter().position(|x| x.ends().iter().any(|p| p.distance(a) < 1e-6) && x.ends().iter().any(|p| p.distance(b) < 1e-6) && x.straight()).unwrap()
    };
    let bottom = near([0.0, 0.0, 0.0], [60.0, 0.0, 0.0]);
    let at = |x: f64| drawn.edges[bottom].ends()[1].x == x;
    let (left, right) = (drawn.end_ref(bottom, at(0.0)), drawn.end_ref(bottom, at(60.0)));
    assert!(matches!(left, PointRef::Corner(..)) && drawn.point(&left).unwrap().x == 0.0 && drawn.point(&right).unwrap().x == 60.0);
    let hole = drawn.edges.iter().find(|x| x.info.circle.is_some_and(|c| c.0.z == 20.0)).unwrap().to_ref();
    // its rim is whatever arcs the kernel makes of it, together a whole circle
    let rim = drawn.round_length(drawn.find(&hole).unwrap());
    assert!((rim - 10.0 * PI).abs() < 1e-6, "{rim}: {:?}", drawn.edges.iter().filter(|x| x.info.circle.is_some()).map(|x| (&x.name, &x.info)).collect::<Vec<_>>());
    let ord = (left.clone(), right.clone());
    let back = drawn.edges[near([0.0, 40.0, 0.0], [60.0, 40.0, 0.0])].to_ref();
    let front = drawn.edges[bottom].to_ref();
    let dim = |view, kind| DrawingDim { view, kind, offset: [0.0, -15.0], prefix: String::new(), suffix: String::new(), tolerance: None };
    d.dims = vec![
        dim(ViewKind::Front, DimKind::Linear { a: left.clone(), b: right, dir: DimDir::Horizontal, jog: false }),
        dim(ViewKind::Top, DimKind::Round { edge: hole.clone(), diameter: true, jog: false }),
        dim(ViewKind::Top, DimKind::Linear { a: left, b: PointRef::Centre(hole), dir: DimDir::Horizontal, jog: false }),
        dim(ViewKind::Top, DimKind::Between { a: front, b: back, jog: false }),
        dim(ViewKind::Front, DimKind::Ordinate { origin: ord.1, at: ord.0, dir: DimDir::Horizontal }),
    ];
    d.dims[4].prefix = "ORD ".into();
    d.dims[1].tolerance = Some(construct_drawing::Tolerance::Fit { class: "H7".into(), figures: true });
    // a note half way along the front edge, a datum on the hole, a loose note
    let note = |t: &str| AnnotationKind::Note { text: t.into() };
    d.notes = vec![
        DrawingNote { at: NoteAt::Edge(ViewKind::Front, d_front(&d), 0.5), offset: [10.0, -10.0], kind: note("HALF WAY") },
        DrawingNote { at: NoteAt::Point(ViewKind::Top, d_hole(&d)), offset: [20.0, 20.0], kind: AnnotationKind::Datum { letter: "A".into() } },
        DrawingNote { at: NoteAt::Sheet, offset: [200.0, 60.0], kind: note("DEBURR ALL EDGES") },
    ];
    assert_eq!(construct_model::drawing::next_datum(&d), 'B');
    let texts = |p: &construct_drawing::Page| p.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None }).collect::<Vec<_>>();
    let (page, faults) = drawn.page(&d).unwrap();
    let t = texts(&page);
    assert!(faults.is_empty(), "{faults:?}");
    for want in ["60", "Ø10 H7", "+0.015", "30", "40", "ORD 60", "SECTION A-A"] {
        assert_eq!(t.iter().filter(|x| *x == want).count(), 1, "{want}: {t:?}");
    }
    std::fs::write(dir.join("section.svg"), construct_drawing::to_svg(&page)).unwrap();
    // the section through the hole shows its axis, and the detail of it the part in its circle
    for (kind, want) in [(ViewKind::Section('A'), (-3.0, 23.0)), (ViewKind::Detail('B'), (1.0, 19.0))] {
        let v = *page.views.iter().find(|v| v.kind == kind).unwrap();
        let on = |p: &&glam::DVec2| p.cmpgt(v.at - 4.0).all() && p.cmplt(v.at + v.size + 4.0).all();
        let pts: Vec<_> = page.items.iter().filter_map(|i| if let Item::Line { pts, pen: construct_drawing::Pen::Centre } = i { Some(pts) } else { None }).flatten().filter(on).map(|p| v.to_view(*p)).collect();
        let (lo, hi) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
        let past = if kind == ViewKind::Section('A') { 3.0 / v.scale - 3.0 } else { 0.0 };
        assert!(pts.iter().all(|p| (p.x - 30.0).abs() < 1e-6) && (lo - want.0 + past).abs() < 1e-6 && (hi - want.1 - past).abs() < 1e-6, "{kind:?} {lo} {hi} {pts:?}");
    }
    // saved and opened again, and wider: the dimensions read the new model
    h.apply(&mut doc, &Command::SetDrawings { drawings: vec![d.clone()] }).unwrap();
    let path = dir.join("drawn.construct");
    save(&doc, &path).unwrap();
    let mut doc = load(&path).unwrap();
    assert_eq!(doc.drawings, vec![d.clone()]);
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "w".into(), expr: "75 mm".into(), comment: String::new() }).unwrap();
    let scene = e.recompute(&doc);
    let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut Default::default()).unwrap();
    let (page, faults) = drawn.page(&d).unwrap();
    assert!(faults.is_empty() && texts(&page).contains(&"75".to_string()), "{faults:?} {:?}", texts(&page));
    // the note is still half way along the longer edge
    let front = page.views.iter().find(|v| v.kind == ViewKind::Front).unwrap();
    assert!(page.marks[0].anchor.distance(front.at + glam::DVec2::new(37.5 * front.scale, 0.0)) < 1e-9, "{:?} {front:?}", page.marks[0]);
    assert!(texts(&page).contains(&"DEBURR ALL EDGES".to_string()));
    // without the hole its dimensions are left out and named; the others stay
    let cyl = doc.features[1].id;
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![cyl], cascade: false }).unwrap();
    let scene = e.recompute(&doc);
    let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut Default::default()).unwrap();
    let (_, faults) = drawn.page(&d).unwrap();
    use construct_drawing::sheet::Part;
    assert_eq!(faults.iter().map(|f| f.0).collect::<Vec<_>>(), vec![Part::Dim(1), Part::Dim(2), Part::Mark(1)], "{faults:?}");
    // a line past the part is an error, and two things with one letter are refused
    d.spec.sections[0].line = [[0.0, 90.0], [60.0, 90.0]];
    assert!(construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut Default::default()).unwrap_err().contains("does not cross"));
    d.spec.details[0].name = 'A';
    assert!(h.apply(&mut doc, &Command::SetDrawings { drawings: vec![d] }).is_err());
}

/// An auxiliary view shows a slanted face at its true size, whole, with what is behind it dashed.
#[test]
fn a_slanted_face_is_seen_square_on() {
    use construct_drawing::{Item, Pen, SectionDef, ViewKind};
    use construct_model::drawing::Drawing;
    let mut doc = Document::new("wedge");
    let mut h = History::new();
    let mut add = |kind| h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    // a 40 × 30 right triangle, 10 thick: the slanted side is 50 long
    let mut s = construct_model::sketch::Sketch2d::default();
    let p = [[0.0, 0.0], [40.0, 0.0], [0.0, 30.0]].map(|[x, y]| s.add_point(x, y));
    for i in 0..3 {
        s.add_line(p[i], p[(i + 1) % 3]);
    }
    let sk = add(FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] });
    add(FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("10".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None });
    let mut e = engine();
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let mut d = Drawing::new("Sheet 1", "wedge");
    d.spec.dimensions = false;
    // half is of no account when nothing is cut
    d.spec.sections = vec![SectionDef { name: 'A', of: ViewKind::Top, line: [[40.0, 0.0], [0.0, 30.0]], flip: false, half: true, uncut: true, steps: vec![], bend: None }];
    let mut cache = Default::default();
    let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut cache).unwrap();
    let v = drawn.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap();
    assert!(v.cut.is_empty());
    // uprights as lengths along the slant from its (40, 0) end: the corner behind is 32 along
    let ax = construct_drawing::sheet::axes(&d.spec, v.kind).unwrap();
    let t0 = ax.project(glam::DVec3::new(40.0, 0.0, 0.0)).x;
    let uprights = |hidden: bool| {
        let mut got: Vec<f64> = v.curves.iter().filter(|c| c.hidden == hidden).filter(|c| c.points.iter().all(|p| (p.x - c.points[0].x).abs() < 1e-6)).map(|c| (c.points[0].x - t0).abs()).collect();
        got.sort_by(f64::total_cmp);
        got.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        got
    };
    let same = |a: Vec<f64>, b: &[f64]| assert!(a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6), "{a:?} {b:?}");
    same(uprights(false), &[0.0, 50.0]);
    same(uprights(true), &[32.0]);
    let (page, _) = drawn.page(&d).unwrap();
    let p = page.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap();
    let mut size = (p.size / p.scale).to_array();
    size.sort_by(f64::total_cmp);
    same(size.to_vec(), &[10.0, 50.0]);
    let says = |t: &str| page.items.iter().filter(|i| matches!(i, Item::Text { text, .. } if text == t)).count();
    assert_eq!((says("VIEW A"), says("A"), says("SECTION A-A")), (1, 1, 0));
    // hidden lines go with the others of the sheet
    let inside = |q: &glam::DVec2| q.cmpgt(p.at - 0.1).all() && q.cmplt(p.at + p.size + 0.1).all();
    let dashed = |page: &construct_drawing::Page| page.items.iter().filter(|i| matches!(i, Item::Line { pts, pen: Pen::Hidden } if pts.iter().all(inside))).count();
    assert!(dashed(&page) > 0);
    d.spec.show_hidden = false;
    assert_eq!(dashed(&drawn.page(&d).unwrap().0), 0);
    // cut open along the same line, from the same cache, it is a section
    d.spec.sections[0].uncut = false;
    d.spec.sections[0].half = false;
    d.spec.sections[0].line = [[20.0, 0.0], [0.0, 15.0]];
    let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut cache).unwrap();
    assert!(!drawn.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap().cut[0].is_empty());
}

/// Half sections, worked out by hand: only the quarter in front, on the side the line starts, is
/// taken away.
#[test]
fn a_half_section_shows_both_sides() {
    use construct_drawing::{Item, Pen, SectionDef, ViewKind};
    use construct_model::drawing::Drawing;
    let mut doc = Document::new("half");
    let mut h = History::new();
    let mut add = |kind, at: [&str; 3], op, targets| h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets }, index: None }).unwrap().feature.unwrap();
    let bx = |x: &str, y: &str, z: &str| PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() };
    let block = BodyId(add(bx("60", "40", "20"), ["0", "0", "0"], BodyOp::NewBody, vec![]), 0);
    add(PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() }, ["30", "20", "0"], BodyOp::Cut, vec![block]);
    // wholly in front of the plane, across where the cut stops
    add(bx("20", "5", "10"), ["20", "-10", "30"], BodyOp::NewBody, vec![]);
    // an L that meets the plane only on the side that stays: its front arm reaches over to x 4
    let l = BodyId(add(bx("41", "5", "10"), ["4", "10", "50"], BodyOp::NewBody, vec![]), 0);
    add(bx("10", "15", "10"), ["35", "15", "50"], BodyOp::Join, vec![l]);
    let mut e = engine();
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let mut d = Drawing::new("Sheet 1", "half");
    d.spec.dimensions = false;
    let area = |l: &Vec<glam::DVec2>| (0..l.len()).map(|i| l[i].perp_dot(l[(i + 1) % l.len()])).sum::<f64>().abs() / 2.0;
    let mut cache = Default::default();
    // cut away to the left of the middle, then to the right of it
    for (start, cut_x, uprights) in [
        (0.0, [0.0, 25.0], vec![0.0, 25.0, 60.0, 40.0, 45.0]),
        (60.0, [35.0, 60.0], vec![0.0, 35.0, 60.0, 20.0, 4.0]),
    ] {
        d.spec.sections = vec![SectionDef { name: 'A', of: ViewKind::Top, line: [[start, 20.0], [30.0, 20.0]], flip: true, half: true, uncut: false, steps: vec![], bend: None }];
        let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut cache).unwrap();
        let v = drawn.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap();
        // one of the two areas beside the hole
        let first: Vec<f64> = v.cut[0].iter().map(area).collect();
        assert!(first.len() == 1 && (first[0] - 500.0).abs() < 1e-6, "{first:?}");
        let xs = v.cut[0][0].iter().fold((f64::MAX, f64::MIN), |m, p| (m.0.min(p.x), m.1.max(p.x)));
        assert!((xs.0 - cut_x[0]).abs() < 1e-6 && (xs.1 - cut_x[1]).abs() < 1e-6, "{xs:?}");
        assert!(v.cut[1].is_empty());
        // the uprights on show, but for the one where the cut stops
        let mut got: Vec<f64> = Vec::new();
        for c in v.curves.iter().filter(|c| !c.hidden) {
            for w in c.points.windows(2).filter(|w| (w[0].x - w[1].x).abs() < 1e-6 && (w[0].y - w[1].y).abs() > 1e-6) {
                if (w[0].x - 30.0).abs() > 1e-6 && !got.iter().any(|g| (g - w[0].x).abs() < 1e-6) {
                    got.push(w[0].x);
                }
            }
        }
        let mut want = uprights.clone();
        // the L from the right: cut back to the middle, it meets the plane from 35 to 45
        if start == 60.0 {
            assert!((v.cut[2].iter().map(area).sum::<f64>() - 100.0).abs() < 1e-6, "{:?}", v.cut[2]);
            want.extend([35.0, 45.0]);
        } else {
            assert!(v.cut[2].is_empty());
        }
        for x in &got {
            assert!(want.iter().any(|w| (w - x).abs() < 1e-6), "{x} in {got:?}");
        }
        for x in &uprights {
            assert!(got.iter().any(|w| (w - x).abs() < 1e-6), "{x} not in {got:?}");
        }
        // on the sheet the middle is a centre line, with no edge on it
        let (page, faults) = drawn.page(&d).unwrap();
        assert!(faults.is_empty());
        let p = page.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap();
        let mid = p.to_sheet(glam::DVec2::new(30.0, 0.0)).x;
        let on = |want: Pen| page.items.iter().filter(|i| matches!(i, Item::Line { pts, pen, .. } if *pen == want && pts.iter().all(|q| (q.x - mid).abs() < 1e-4 && q.y > p.at.y - 4.0 && q.y < p.at.y + p.size.y + 4.0))).count();
        assert!(on(Pen::Centre) > 2 && on(Pen::Visible) == 0);
    }
    // the whole section again, from the same cache
    d.spec.sections[0].half = false;
    let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut cache).unwrap();
    assert_eq!(drawn.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap().cut[0].len(), 2);
}

/// A section through three holes that are not in line: each stretch is cut where the line runs
/// there, with no edge where it steps.
#[test]
fn an_offset_section_steps_across() {
    use construct_drawing::{Item, Pen, SectionDef, ViewKind};
    use construct_model::drawing::Drawing;
    let mut doc = Document::new("steps");
    let mut h = History::new();
    let mut add = |kind, at: [&str; 3], op, targets| h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets }, index: None }).unwrap().feature.unwrap();
    let bx = |x: &str, y: &str, z: &str| PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() };
    let pin = |r: &str, h: &str| PrimitiveKind::Cylinder { radius: r.into(), height: h.into() };
    let block = BodyId(add(bx("100", "60", "20"), ["0", "0", "0"], BodyOp::NewBody, vec![]), 0);
    add(pin("5", "20"), ["20", "15", "0"], BodyOp::Cut, vec![block]);
    add(pin("5", "20"), ["50", "45", "0"], BodyOp::Cut, vec![block]);
    add(pin("4", "12"), ["80", "20", "8"], BodyOp::Cut, vec![block]);
    // behind the line at either end, in front of it in the middle
    add(bx("80", "5", "10"), ["10", "25", "30"], BodyOp::NewBody, vec![]);
    // its front lies just where the middle is cut, but beside it
    add(bx("30", "5", "10"), ["0", "45", "50"], BodyOp::NewBody, vec![]);
    let mut e = engine();
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let mut d = Drawing::new("Sheet 1", "steps");
    d.spec.dimensions = false;
    let area = |l: &Vec<glam::DVec2>| (0..l.len()).map(|i| l[i].perp_dot(l[(i + 1) % l.len()])).sum::<f64>().abs() / 2.0;
    let mut cache = Default::default();
    // drawn from the left and from the right: the same section
    for (line, steps) in [([[0.0, 15.0], [30.0, 15.0]], vec![[35.0, 45.0], [65.0, 20.0]]), ([[100.0, 20.0], [70.0, 20.0]], vec![[65.0, 45.0], [35.0, 15.0]])] {
        d.spec.sections = vec![SectionDef { name: 'A', of: ViewKind::Top, line, flip: true, half: false, uncut: false, steps, bend: None }];
        let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut cache).unwrap();
        let v = drawn.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap();
        // 35 x 20 less the hole of 10, 30 x 20 less 10, and 35 x 20 less 8 x 12
        let within = |a: f64, b: f64| v.cut[0].iter().filter(|l| l.iter().all(|p| p.x > a - 1e-6 && p.x < b + 1e-6)).map(area).sum::<f64>();
        for (a, b, want) in [(0.0, 35.0, 500.0), (35.0, 65.0, 400.0), (65.0, 100.0, 604.0), (0.0, 100.0, 1504.0)] {
            assert!((within(a, b) - want).abs() < 1e-6, "{a} to {b}: {} for {want}", within(a, b));
        }
        assert_eq!(v.cut[0].len(), 5);
        assert!(v.cut[1].is_empty() && v.cut[2].is_empty());
        // the bar behind is seen on either side of the middle, not across it
        let bar = |x: f64| v.curves.iter().filter(|c| !c.hidden).any(|c| c.points.windows(2).any(|w| w.iter().all(|p| (p.y - 40.0).abs() < 1e-6) && w[0].x.min(w[1].x) < x && w[0].x.max(w[1].x) > x));
        assert!(bar(20.0) && bar(80.0) && !bar(50.0));
        let (page, faults) = drawn.page(&d).unwrap();
        assert!(faults.is_empty());
        let p = page.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap();
        // the sides of the holes are drawn, the steps are not
        let upright = |x: f64| {
            let x = p.to_sheet(glam::DVec2::new(x, 0.0)).x;
            page.items.iter().any(|i| matches!(i, Item::Line { pts, pen: Pen::Visible, .. } if pts.iter().all(|q| (q.x - x).abs() < 1e-4 && q.y > p.at.y - 1.0 && q.y < p.at.y + p.size.y + 1.0)))
        };
        for x in [0.0, 15.0, 25.0, 45.0, 55.0, 76.0, 84.0, 100.0] {
            assert!(upright(x), "nothing at {x}");
        }
        assert!(!upright(35.0) && !upright(65.0));
        // its line on the top view goes across at both steps
        let top = page.views.iter().find(|v| v.kind == ViewKind::Top).unwrap();
        for (x, low) in [(35.0, 15.0), (65.0, 20.0)] {
            let (a, b) = (top.to_sheet(glam::DVec2::new(x, low)), top.to_sheet(glam::DVec2::new(x, 45.0)));
            let drawn: f64 = page.items.iter().filter_map(|i| if let Item::Line { pts, .. } = i { Some(pts) } else { None }).filter(|l| l.len() == 2 && l.iter().all(|q| (q.x - a.x).abs() < 1e-6 && q.y > a.y - 1e-6 && q.y < b.y + 1e-6)).map(|l| l[0].distance(l[1])).sum();
            assert!(drawn > (b.y - a.y) * 0.6, "{drawn} of {}", b.y - a.y);
        }
        // a dimension can go on what is left, not on what is cut away
        let s = &d.spec.sections[0];
        assert!(s.takes(&d.spec, glam::DVec3::new(50.0, 25.0, 35.0)) && !s.takes(&d.spec, glam::DVec3::new(20.0, 25.0, 35.0)) && s.takes(&d.spec, glam::DVec3::new(20.0, 5.0, 0.0)));
    }
    let good = d.spec.sections[0].clone();
    let mut refuse = |s: SectionDef, why: &str| {
        let mut bad = d.clone();
        bad.spec.sections = vec![s];
        let e = History::new().apply(&mut doc, &Command::SetDrawings { drawings: vec![bad] }).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
    };
    refuse(SectionDef { steps: vec![[35.0, 15.0], [65.0, 45.0]], ..good.clone() }, "further along");
    refuse(SectionDef { steps: vec![[110.0, 15.0]], ..good.clone() }, "further along");
    refuse(SectionDef { steps: vec![[f64::NAN, 15.0]], ..good.clone() }, "further along");
    refuse(SectionDef { half: true, ..good.clone() }, "whole section");
    refuse(SectionDef { uncut: true, ..good }, "whole section");
}

/// A part from boxes and holes, worked out, with what a section of it needs.
fn machined(steps: &[(PrimitiveKind, [&str; 3], bool)]) -> (Document, Engine, construct_model::engine::Scene) {
    let (mut doc, mut h) = (Document::new("part"), History::new());
    let mut first = None;
    for (kind, at, own) in steps {
        let (op, targets) = match first {
            Some(b) if !own => (BodyOp::Cut, vec![b]),
            _ => (BodyOp::NewBody, vec![]),
        };
        let kind = FeatureKind::Primitive { kind: kind.clone(), plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets };
        let f = h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
        first.get_or_insert(BodyId(f, 0));
    }
    let mut e = engine();
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    (doc, e, scene)
}
fn a_box(x: &str, y: &str, z: &str) -> PrimitiveKind {
    PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() }
}
fn a_pin(r: &str, h: &str) -> PrimitiveKind {
    PrimitiveKind::Cylinder { radius: r.into(), height: h.into() }
}
fn ring_area(l: &[glam::DVec2]) -> f64 {
    (0..l.len()).map(|i| l[i].perp_dot(l[(i + 1) % l.len()])).sum::<f64>().abs() / 2.0
}
fn span(l: &[glam::DVec2], i: usize) -> [f64; 2] {
    l.iter().fold([f64::MAX, f64::MIN], |m, p| [m[0].min(p[i]), m[1].max(p[i])])
}

/// A line with a bend at the bore in the middle: the second leg runs 4 across for 3 down, so a
/// hole at (24, -18) is 30 from the middle, and the edge at (40, -30) is 50.
#[test]
fn an_aligned_section_turns_its_second_leg() {
    use construct_drawing::sheet::{self, DimDir};
    use construct_drawing::{Item, Pen, SectionDef, ViewKind};
    use construct_model::drawing::{DimKind, Drawing, DrawingDim, PointRef};
    let part = [
        (a_box("80", "80", "20"), ["-40", "-40", "0"], true),
        (a_pin("8", "20"), ["0", "0", "0"], false),
        (a_pin("5", "20"), ["-25", "0", "0"], false),
        (a_pin("4", "20"), ["24", "-18", "0"], false),
        // a pin of its own in that hole
        (a_pin("2", "20"), ["24", "-18", "0"], true),
    ];
    let (doc, mut e, scene) = machined(&part);
    let mut d = Drawing::new("Sheet 1", "aligned");
    d.spec.dimensions = false;
    let a = SectionDef { name: 'A', of: ViewKind::Top, line: [[-40.0, 0.0], [0.0, 0.0]], flip: true, half: false, uncut: false, steps: vec![], bend: Some([40.0, -30.0]) };
    d.spec.sections = vec![a.clone()];
    d.parts_list = true;
    d.balloon_views = vec![ViewKind::Section('A')];
    let mut cache = Default::default();
    let mut drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut cache).unwrap();
    let v = drawn.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap().clone();
    // before the bend 32 less a hole of 10, past it 42 less one of 8, all 20 high
    let mut spans: Vec<[f64; 2]> = v.cut[0].iter().map(|l| span(l, 0)).collect();
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let want = [[-40.0, -30.0], [-20.0, -8.0], [8.0, 26.0], [34.0, 50.0]];
    assert!(spans.len() == 4 && spans.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6), "{spans:?}");
    let total = |i: usize| v.cut[i].iter().map(|l| ring_area(l)).sum::<f64>();
    assert!((total(0) - 1120.0).abs() < 1e-6 && (total(1) - 80.0).abs() < 1e-6, "{} {}", total(0), total(1));
    assert!(v.cut.iter().flatten().all(|l| { let [a, b] = span(l, 1); a.abs() < 1e-6 && (b - 20.0).abs() < 1e-6 }));
    // the balloon of the pin points at it, past the bend
    let of_pin = drawn.ballooned.iter().position(|b| b.iter().any(|b| *b != scene.bodies[0].id)).unwrap();
    let at = drawn.balloons[of_pin].at;
    assert!((at.x * 0.8 - at.y * 0.6 - 30.0).abs() < 2.0 && at.truncate().distance(glam::DVec2::new(24.0, -18.0)) < 2.0, "{at}");
    // sizes along a leg are true; one round the bend is refused, but not a height
    let centre = |x: f64, y: f64, z: f64| {
        let e = drawn.edges.iter().find(|e| e.info.circle.is_some_and(|c| c.0.distance(glam::DVec3::new(x, y, z)) < 1e-6)).unwrap();
        PointRef::Centre(e.to_ref())
    };
    let dim = |a, b, dir| DrawingDim { view: ViewKind::Section('A'), kind: DimKind::Linear { a, b, dir, jog: false }, offset: [0.0, 30.0], prefix: String::new(), suffix: String::new(), tolerance: None };
    d.dims = vec![
        dim(centre(0.0, 0.0, 20.0), centre(24.0, -18.0, 20.0), DimDir::Horizontal),
        dim(centre(-25.0, 0.0, 20.0), centre(0.0, 0.0, 20.0), DimDir::Aligned),
        dim(centre(-25.0, 0.0, 20.0), centre(24.0, -18.0, 20.0), DimDir::Horizontal),
        dim(centre(-25.0, 0.0, 0.0), centre(24.0, -18.0, 20.0), DimDir::Vertical),
    ];
    drawn.balloons.clear();
    let (page, faults) = drawn.page(&d).unwrap();
    assert!(faults.len() == 1 && faults[0].0 == sheet::Part::Dim(2) && faults[0].1.contains("bend"), "{faults:?}");
    for t in ["30", "25", "20", "SECTION A-A"] {
        assert!(page.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == t)), "no {t}");
    }
    let p = page.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap();
    assert!((p.size / p.scale - glam::DVec2::new(90.0, 20.0)).length() < 1e-6, "{}", p.size / p.scale);
    // uprights on the sheet: sides of holes and ends, nothing where the halves meet but the
    // centre line of the bore
    let upright = |x: f64, want: Pen| {
        let x = p.to_sheet(glam::DVec2::new(x, 0.0)).x;
        page.items.iter().any(|i| matches!(i, Item::Line { pts, pen } if *pen == want && pts.iter().all(|q| (q.x - x).abs() < 1e-4 && q.y > p.at.y - 4.0 && q.y < p.at.y + p.size.y + 4.0)))
    };
    for x in [-40.0, -30.0, -20.0, -8.0, 8.0, 26.0, 34.0, 50.0] {
        assert!(upright(x, Pen::Visible), "nothing at {x}");
    }
    assert!(!upright(0.0, Pen::Visible));
    for x in [-25.0, 0.0, 30.0] {
        assert!(upright(x, Pen::Centre), "no centre line at {x}");
    }
    // on the top view its second arrow is square to the second leg, and points against the eye
    let top = page.views.iter().find(|v| v.kind == ViewKind::Top).unwrap();
    let (c, way) = (top.to_sheet(glam::DVec2::ZERO), glam::DVec2::new(0.8, -0.6));
    let heads: Vec<glam::DVec2> = page.items.iter().filter_map(|i| if let Item::Fill { pts } = i { Some((pts[0] - (pts[1] + pts[2]) / 2.0).normalize()) } else { None }).collect();
    assert!([glam::DVec2::Y, way.perp()].iter().all(|w| heads.iter().any(|h| h.distance(*w) < 1e-9)), "{heads:?}");
    let drawn_on = page.items.iter().filter_map(|i| if let Item::Line { pts, .. } = i { Some(pts) } else { None }).filter(|l| l.len() == 2 && l.iter().all(|q| (*q - c).perp_dot(way).abs() < 1e-6 && (*q - c).dot(way) > -1e-6)).map(|l| l[0].distance(l[1])).sum::<f64>();
    assert!(drawn_on > 50.0 * top.scale * 0.6, "{drawn_on}");
    // in front of either leg is cut away; between the two halves is not shown either
    let gone = |x: f64, y: f64| a.takes(&d.spec, glam::DVec3::new(x, y, 10.0));
    assert!(gone(0.0, -30.0) && gone(-20.0, -1.0) && gone(20.0, -20.0) && gone(10.0, 30.0));
    assert!(!gone(-20.0, 1.0) && !gone(20.0, 10.0) && !gone(24.0, -18.0));

    // up the view: 32 below the bore, then 3 across for 4 up, 42 past it, with no hole in either
    let up = SectionDef { line: [[0.0, -40.0], [0.0, 0.0]], bend: Some([30.0, 40.0]), ..a.clone() };
    for flip in [false, true] {
        d.dims.clear();
        d.spec.sections = vec![SectionDef { flip, ..up.clone() }];
        let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut cache).unwrap();
        let v = drawn.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap();
        let mut spans: Vec<[f64; 2]> = v.cut[0].iter().map(|l| span(l, 1)).collect();
        spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert!(spans.len() == 2 && spans.iter().flatten().zip([-40.0, -8.0, 8.0, 50.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{spans:?}");
        assert!((v.cut[0].iter().map(|l| ring_area(l)).sum::<f64>() - 1480.0).abs() < 1e-6);
        // the lines lie where the cut does; from the other side the corner of the plate at
        // (40, 40) stands behind the second leg, 0.6 x 40 + 0.8 x 40 along it
        let lines = v.curves.iter().flat_map(|c| c.points.iter().copied()).collect::<Vec<_>>();
        let cut = v.cut[0].concat();
        let end = if flip { 56.0 } else { 50.0 };
        for (got, want) in [(span(&lines, 0), span(&cut, 0)), (span(&lines, 1), [-40.0, end])] {
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "flip {flip}: {got:?} for {want:?}");
        }
    }

    let mut doc = doc;
    let mut refuse = |s: SectionDef, why: &str| {
        d.spec.sections = vec![s];
        let e = History::new().apply(&mut doc, &Command::SetDrawings { drawings: vec![d.clone()] }).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
    };
    refuse(SectionDef { bend: Some([-40.0, 0.0]), ..a.clone() }, "back on itself");
    refuse(SectionDef { bend: Some([0.0, 0.0]), ..a.clone() }, "ends where it bends");
    refuse(SectionDef { half: true, ..a.clone() }, "can have a bend");
    refuse(SectionDef { steps: vec![[-10.0, 5.0]], ..a.clone() }, "can have a bend");
    // sections saved before there were bends open as they were, and are written the same
    let old = r#"{"name":"A","of":"Top","line":[[0.0,20.0],[60.0,20.0]],"flip":true}"#;
    let s: SectionDef = serde_json::from_str(old).unwrap();
    assert!(s.bend.is_none() && serde_json::to_string(&s).unwrap() == old);
    let s: SectionDef = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
    assert_eq!(s, a);
}

/// A section drawn on a section cuts the whole part, also what the first one took away.
#[test]
fn a_section_of_a_section_cuts_the_whole_part() {
    use construct_drawing::sheet;
    use construct_drawing::{DetailDef, SectionDef, ViewKind};
    use construct_model::drawing::Drawing;
    // through the hole at y 20, and one 12 deep at y 8, in the half that A-A cuts away
    let part = [(a_box("60", "40", "20"), ["0", "0", "0"], true), (a_pin("5", "20"), ["15", "20", "0"], false), (a_pin("3", "12"), ["15", "8", "8"], false)];
    let (mut doc, mut e, scene) = machined(&part);
    let mut d = Drawing::new("Sheet 1", "twice");
    d.spec.dimensions = false;
    let s = |name, of, line| SectionDef { name, of, line, flip: false, half: false, uncut: false, steps: vec![], bend: None };
    let a = SectionDef { flip: true, ..s('A', ViewKind::Top, [[0.0, 20.0], [60.0, 20.0]]) };
    d.spec.sections = vec![a.clone(), s('B', ViewKind::Section('A'), [[15.0, 0.0], [15.0, 20.0]]), s('C', ViewKind::Section('B'), [[0.0, 10.0], [40.0, 10.0]])];
    d.spec.details = vec![DetailDef { name: 'D', of: ViewKind::Section('A'), at: [15.0, 5.0], radius: 4.0, factor: 2.0 }];
    let mut areas = |d: &Drawing| {
        let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, d, &mut Default::default()).unwrap();
        assert!(drawn.page(d).unwrap().1.is_empty());
        ['A', 'B', 'C'].map(|n| drawn.views.iter().find(|v| v.kind == ViewKind::Section(n)).unwrap().cut[0].iter().map(|l| ring_area(l)).sum::<f64>())
    };
    // A: 50 x 20. B at x 15: 40 x 20 less 10 x 20 and 6 x 12. C at height 10: the plate less
    // both holes, drawn as polygons within 0.02 of the circles
    let round = std::f64::consts::PI * (25.0 + 9.0);
    let check = |[a, b, c]: [f64; 3]| assert!((a - 1000.0).abs() < 1e-6 && (b - 528.0).abs() < 1e-6 && (c - (2400.0 + round)).abs() < 1.5, "{a} {b} {c}");
    // the outline and both holes come as loops of their own, so their areas add up here
    check(areas(&d));
    // turned round, everything drawn on A is still about the same place of the part
    let eyes = |d: &Drawing| ['B', 'C'].map(|n| sheet::axes(&d.spec, ViewKind::Section(n)).unwrap().eye);
    let detail = |d: &Drawing| { let ax = sheet::axes(&d.spec, ViewKind::Section('A')).unwrap(); ax.right * d.spec.details[0].at[0] + ax.up * d.spec.details[0].at[1] };
    let (was, at) = (eyes(&d), detail(&d));
    assert!(at.distance(glam::DVec3::new(15.0, 0.0, 5.0)) < 1e-9);
    sheet::flip(&mut d.spec, 'A').unwrap();
    assert!(!d.spec.sections[0].flip && d.spec.sections[1].line != [[15.0, 0.0], [15.0, 20.0]]);
    assert!(eyes(&d).iter().zip(was).all(|(a, b)| a.distance(b) < 1e-9) && detail(&d).distance(at) < 1e-9);
    check(areas(&d));
    sheet::flip(&mut d.spec, 'B').unwrap();
    assert!(eyes(&d)[0].distance(-was[0]) < 1e-9 && eyes(&d)[1].distance(was[1]) < 1e-9);
    check(areas(&d));
    // a section hangs only on one before it that is one plane
    let mut refuse = |sections: Vec<SectionDef>, why: &str| {
        let mut bad = Drawing::new("Sheet 1", "twice");
        bad.spec.sections = sections;
        let e = History::new().apply(&mut doc, &Command::SetDrawings { drawings: vec![bad] }).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
    };
    let on = |name, of| s(name, ViewKind::Section(of), [[15.0, 0.0], [15.0, 20.0]]);
    refuse(vec![on('B', 'A'), a.clone()], "no section A made before");
    refuse(vec![on('A', 'A')], "no section A made before");
    refuse(vec![on('A', 'B'), on('B', 'A')], "no section B made before");
    refuse(vec![SectionDef { line: [[0.0, 20.0], [30.0, 20.0]], bend: Some([50.0, 30.0]), ..a }, on('B', 'A')], "has a bend");
}

/// Half and offset sections along a line that goes up its view: cut where the line runs, not
/// square to it.
#[test]
fn half_and_offset_sections_run_up_a_view_too() {
    use construct_drawing::{Item, Pen, SectionDef, ViewKind};
    use construct_model::drawing::Drawing;
    let (doc, mut e, scene) = machined(&[(a_box("60", "40", "20"), ["0", "0", "0"], true)]);
    let mut d = Drawing::new("Sheet 1", "up");
    d.spec.dimensions = false;
    let s = |line, half, steps| SectionDef { name: 'A', of: ViewKind::Top, line, flip: false, half, uncut: false, steps, bend: None };
    let cases = [
        // from y 0 to 20 at x 30, and from 40 down to 25: 20 x 20 and 15 x 20
        (s([[30.0, 0.0], [30.0, 20.0]], true, vec![]), vec![[0.0, 20.0]], Some(20.0)),
        (s([[30.0, 40.0], [30.0, 25.0]], true, vec![]), vec![[25.0, 40.0]], Some(25.0)),
        // up at x 30, from y 25 on at x 45
        (s([[30.0, 0.0], [30.0, 15.0]], false, vec![[45.0, 25.0]]), vec![[0.0, 25.0], [25.0, 40.0]], None),
    ];
    for (s, want, middle) in cases {
        d.spec.sections = vec![s];
        for flip in [false, true] {
            d.spec.sections[0].flip = flip;
            let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut Default::default()).unwrap();
            let v = drawn.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap();
            let mut got: Vec<[f64; 2]> = v.cut[0].iter().map(|l| span(l, 1)).collect();
            got.sort_by(|a, b| a[0].total_cmp(&b[0]));
            assert!(got.len() == want.len() && got.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6), "{got:?} {want:?}");
            for l in &v.cut[0] {
                let [a, b] = span(l, 1);
                assert!((ring_area(l) - (b - a) * 20.0).abs() < 1e-6);
            }
            let (page, _) = drawn.page(&d).unwrap();
            let p = page.views.iter().find(|v| v.kind == ViewKind::Section('A')).unwrap();
            assert!((p.size / p.scale - glam::DVec2::new(20.0, 40.0)).length() < 1e-6);
            // the level line where the cut changes: a centre line in a half section, else none
            let level = |y: f64, want: Pen| {
                let y = p.to_sheet(glam::DVec2::new(0.0, y)).y;
                page.items.iter().any(|i| matches!(i, Item::Line { pts, pen } if *pen == want && pts.iter().all(|q| (q.y - y).abs() < 1e-4 && q.x > p.at.x - 4.0 && q.x < p.at.x + p.size.x + 4.0)))
            };
            let y = middle.unwrap_or(25.0);
            assert!(level(y, Pen::Centre) == middle.is_some() && !level(y, Pen::Visible) && level(0.0, Pen::Visible));
        }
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
        sliding: vec![],
        loads: vec![StudyLoad::Force { faces: vec![face("+x")], force: ["0".into(), "0".into(), "-100".into()] }],
        delta_t: String::new(),
        thermal: None,
        elements: Default::default(),
        beyond: Default::default(), event: None,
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
    // the same beam pushed end-on with 1 kN: Euler fixed–free π²EI/(4L²) = 14 166 N
    let mut push = doc.studies[0].clone();
    push.cell = "2.5 mm".into();
    push.loads = vec![StudyLoad::Force { faces: vec![face("+x")], force: ["-1000".into(), "0".into(), "0".into()] }];
    let b = construct_io::buckling(&scene, &doc, &push, 1).unwrap();
    let euler = std::f64::consts::PI.powi(2) * ee * i / (4.0 * 100.0f64.powi(2)) / 1000.0;
    assert!(b.converged && (b.factors[0] - euler).abs() / euler < 0.04, "{:?} vs {euler}", b.factors);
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
        sliding: vec![],
        loads: vec![],
        delta_t: String::new(),
        thermal: Some(("heat".into(), "100".into())),
        elements: Default::default(),
        beyond: Default::default(), event: None,
    };
    let r = construct_io::stress(&scene, &doc, &st).unwrap();
    // growth of the free end: α ∫ΔT dx = α · (ΔT_end / 2) · L (linear profile from 0)
    let grow = 23.6e-6 * (want - 100.0) / 2.0 * 100.0;
    let tip: Vec<f64> = r.nodes.iter().zip(&r.displacement).filter(|(n, _)| n[0] == 50).map(|(_, d)| d.x).collect();
    let mean = tip.iter().sum::<f64>() / tip.len() as f64;
    assert!((mean - grow).abs() / grow < 0.03, "{mean} vs {grow}");
    // its temperatures are on cubes: so is the study, and it says so
    let by = construct_io::stress_answer(&scene, &doc, &st).unwrap();
    assert!(by.kind == construct_fea::Kind::Cubes && by.notes[0].contains("heat study"), "{:?}", by.notes);
    assert_eq!(by.max_von_mises, r.max_von_mises);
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
    // a figure that is not exact is called so, in the list and in the drawing's table
    let mut near = scene.clone();
    for b in near.bodies.iter_mut().filter(|b| b.id == BodyId(p2, 0)) {
        if let construct_model::engine::SceneBodyKind::Solid { mass: Some(m), .. } = &mut b.kind {
            m.about = true;
        }
    }
    let about = construct_io::bom(&near, &doc);
    assert_eq!(about.iter().map(|r| r.about).collect::<Vec<_>>(), [false, true, false]);
    let lines: Vec<String> = construct_io::bom_csv(&about).lines().map(String::from).collect();
    assert!(lines[0].ends_with(",bodies,figures") && lines[1].ends_with(",exact") && lines[2].ends_with(",about"), "{lines:?}");
    assert!(!csv.contains("figures"));
    // two of the same shape from different vendors are two lines, with a column for what is told
    let prop = |n: &str, v: &str, listed| Property { name: n.into(), value: v.into(), listed };
    let mut told = doc.clone();
    let mut hp = History::new();
    let mut set = |d: &mut Document, b: FeatureId, p: Vec<Property>| hp.apply(d, &Command::SetBodyProperties { body: BodyId(b, 0), properties: p });
    set(&mut told, p1, vec![prop("Vendor", "Acme, Inc", true), prop("Note", "keep", false)]).unwrap();
    assert_eq!(construct_io::bom(&scene, &told).len(), 4);
    set(&mut told, p2, vec![prop("vendor", "Acme, Inc", true)]).unwrap();
    let r = construct_io::bom(&scene, &told);
    assert_eq!((r.len(), r[1].qty), (3, 2));
    set(&mut told, p2, vec![prop("Vendor", "Other", true), prop("Cost", "2", true)]).unwrap();
    let csv = construct_io::bom_csv(&construct_io::bom(&scene, &told));
    let l: Vec<&str> = csv.lines().collect();
    assert_eq!(l.len(), 5);
    assert_eq!(l[0], "item,name,material,qty,volume_mm3,mass_g,bodies,Vendor,Cost");
    assert!(l[1].ends_with(&format!("{},,", BodyId(plate, 0))), "{}", l[1]);
    assert!(l[2].ends_with(",\"Acme, Inc\",") && l[3].ends_with(",Other,2"), "{csv}");
    // in one component they are told together
    set(&mut told, p1, vec![prop("Vendor", "Acme", true)]).unwrap();
    told.components = vec![Component { name: "pair".into(), bodies: vec![BodyId(p1, 0), BodyId(p2, 0)], ..Default::default() }];
    let r = construct_io::bom(&scene, &told);
    assert_eq!(r[0].properties, [("Vendor".to_string(), "Acme + Other".to_string()), ("Cost".to_string(), "2".to_string())]);
    // the component's own word goes first; what it keeps to itself hides nothing
    told.components[0].properties = vec![prop("Finish", "Black", true), prop("vendor", "Us", true), prop("Cost", "secret", false)];
    let r = construct_io::bom(&scene, &told);
    assert_eq!(r[0].properties, [("Finish", "Black"), ("vendor", "Us"), ("Cost", "2")].map(|(a, b)| (a.to_string(), b.to_string())));
    let csv = construct_io::bom_csv(&r);
    assert!(csv.lines().next().unwrap().ends_with("bodies,Finish,vendor,Cost") && csv.lines().nth(1).unwrap().ends_with(",Black,Us,2"), "{csv}");
    let mut wrong = told.components.clone();
    wrong[0].properties.push(prop("finish", "Red", true));
    assert!(History::new().apply(&mut told.clone(), &Command::SetComponents { components: wrong }).is_err());
    for bad in [vec![prop(" ", "x", true)], vec![prop("A", "", true), prop("a ", "", true)], vec![prop("A", "two\nlines", true)]] {
        assert!(set(&mut told, p1, bad).is_err());
    }
    let back: Document = serde_json::from_str(&serde_json::to_string(&told).unwrap()).unwrap();
    assert_eq!(back, told);
    set(&mut told, p1, vec![]).unwrap();
    assert!(!told.body_properties.contains_key(&BodyId(p1, 0)));
    hp.undo(&mut told);
    assert_eq!(told.body_properties[&BodyId(p1, 0)], [prop("Vendor", "Acme", true)]);
    // parts that are not modelled end the list, with nothing to point at
    let screw = construct_model::ExtraPart { name: " M3 screw ".into(), material: "Steel".into(), qty: 8, mass_g: Some(0.75), properties: vec![prop("Vendor", "Acme", true), prop("Note", "quiet", false)] };
    let mut extra = doc.clone();
    let mut hx = History::new();
    let put = |p: Vec<construct_model::ExtraPart>| Command::SetExtraParts { parts: p };
    hx.apply(&mut extra, &put(vec![screw.clone(), construct_model::ExtraPart { name: "Glue".into(), ..Default::default() }])).unwrap();
    let r = construct_io::bom(&scene, &extra);
    assert_eq!((r.len(), r[3].item, r[3].qty, r[3].name.as_str(), r[3].bodies.len()), (5, 4, 8, "M3 screw", 0));
    assert_eq!(r[3].properties, [("Vendor".to_string(), "Acme".to_string())]);
    let csv = construct_io::bom_csv(&r);
    assert!(csv.contains("\n4,M3 screw,Steel,8,,0.7500,,Acme\n5,Glue,,1,,,,\n"), "{csv}");
    let sheet = construct_model::drawing::Drawing { parts_list: true, ..construct_model::drawing::Drawing::new("S", "T") };
    let drawn = construct_io::drawing::draw(&mut e, &scene, &extra, &sheet, &mut Default::default()).unwrap();
    assert_eq!((drawn.parts.len(), drawn.balloons.len(), drawn.ballooned.len()), (5, 3, 3));
    let back: Document = serde_json::from_str(&serde_json::to_string(&extra).unwrap()).unwrap();
    assert_eq!(back, extra);
    assert!(construct_io::versions::changes(&doc, &extra).iter().any(|c| c.contains("parts list")));
    type Spoil = fn(&mut construct_model::ExtraPart);
    let bad: [(Spoil, &str); 5] = [(|p| p.name = " ".into(), "name"), (|p| p.qty = 0, "quantity"), (|p| p.mass_g = Some(-1.0), "mass"), (|p| p.material = "a\nb".into(), "one line"), (|p| p.properties.push(construct_model::Property { name: "vendor".into(), ..Default::default() }), "two properties")];
    for (f, why) in bad {
        let mut p = screw.clone();
        f(&mut p);
        let e = hx.apply(&mut extra, &put(vec![p])).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
    }
    assert_eq!(extra.extra_parts.len(), 2);
    hx.undo(&mut extra);
    assert_eq!(extra, doc);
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
    // exploded: each part moves away from the volume-weighted centre, which stays put
    let off = construct_io::explode_offsets(&scene, Some(&doc), 1.5);
    assert_eq!(off.len(), 4);
    let vol = |b: FeatureId| match &scene.body(BodyId(b, 0)).unwrap().kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => (m.volume, m.centroid),
        _ => panic!(),
    };
    let moment = [plate, p1, p2, p3].iter().fold(glam::DVec3::ZERO, |a, b| a + off[&BodyId(*b, 0)] * vol(*b).0);
    assert!(moment.length() < 1e-6, "{moment}");
    // the pins stand on the plate, so they rise and the plate drops
    assert!(off[&BodyId(p1, 0)].z > 0.0 && off[&BodyId(plate, 0)].z < 0.0);
    // offsets are 1.5 × (part centre − whole centre): p1 and p3 sit symmetrically in x
    assert!((off[&BodyId(p1, 0)].x + off[&BodyId(p3, 0)].x - 2.0 * off[&BodyId(p2, 0)].x).abs() < 1e-6);
    // a component moves as one: pins 1 and 2 grouped share one offset
    let mut grouped = doc.clone();
    grouped.components = vec![Component { name: "pair".into(), bodies: vec![BodyId(p1, 0), BodyId(p2, 0)], ..Default::default() }];
    let og = construct_io::explode_offsets(&scene, Some(&grouped), 1.5);
    assert!((og[&BodyId(p1, 0)] - og[&BodyId(p2, 0)]).length() < 1e-12);
    let ex = construct_drawing::Spec { explode: 1.5, ..Default::default() };
    let page = construct_io::drawing_with_bom(&mut e, &scene, &doc, &ex).unwrap();
    let plain = construct_io::drawing_with_bom(&mut e, &scene, &doc, &construct_drawing::Spec::default()).unwrap();
    assert!(page.items != plain.items && page.scale <= plain.scale);
    std::fs::write(d.join("bom-exploded.svg"), construct_drawing::to_svg(&page)).unwrap();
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

#[test]
fn components_move_together_and_count_as_parts() {
    let mut doc = Document::new("components");
    let mut h = History::new();
    let mut add = |doc: &mut Document, kind: FeatureKind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let prim = |kind: PrimitiveKind, at: [&str; 3], op: BodyOp, targets: Vec<BodyId>| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets };
    let bx = |x: &str, y: &str, z: &str| PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() };
    let cyl = |r: &str, ht: &str| PrimitiveKind::Cylinder { radius: r.into(), height: ht.into() };
    let plate = add(&mut doc, prim(bx("60", "20", "10"), ["0", "0", "0"], BodyOp::NewBody, vec![]));
    let hole = add(&mut doc, prim(cyl("3", "30"), ["15", "10", "-5"], BodyOp::Cut, vec![BodyId(plate, 0)]));
    // two pin + washer pairs off to the side
    let pin1 = add(&mut doc, prim(cyl("3", "20"), ["100", "0", "0"], BodyOp::NewBody, vec![]));
    let wsh1 = add(&mut doc, prim(bx("10", "10", "1"), ["95", "-5", "15"], BodyOp::NewBody, vec![]));
    let pin2 = add(&mut doc, prim(cyl("3", "20"), ["150", "0", "0"], BodyOp::NewBody, vec![]));
    let wsh2 = add(&mut doc, prim(bx("10", "10", "1"), ["145", "-5", "15"], BodyOp::NewBody, vec![]));
    let mut hh = History::new();
    let comp = |n: &str, a: FeatureId, b: FeatureId| Component { name: n.into(), bodies: vec![BodyId(a, 0), BodyId(b, 0)], part_number: "P-100".into(), ..Default::default() };
    hh.apply(&mut doc, &Command::SetComponents { components: vec![comp("Pin A", pin1, wsh1), comp("Pin B", pin2, wsh2)] }).unwrap();
    // a body in two components is refused
    assert!(hh.apply(&mut doc, &Command::SetComponents { components: vec![comp("X", pin1, wsh1), comp("Y", pin1, wsh2)] }).is_err());
    let mut e = engine();
    let before = e.recompute(&doc);
    let centre = |s: &engine::Scene, f: FeatureId| match &s.body(BodyId(f, 0)).unwrap().kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => m.centroid,
        _ => panic!(),
    };
    let (p0, w0) = (centre(&before, pin1), centre(&before, wsh1));
    // seat pin A in the hole: its washer comes along
    let face = |b: FeatureId, n: String| FaceRef { body: BodyId(b, 0), name: n, hint: None };
    let mut h2 = History::new();
    h2.apply(
        &mut doc,
        &Command::AddFeature {
            name: None,
            kind: FeatureKind::Constrain {
                moving: BodyId(pin1, 0),
                constraints: vec![
                    AsmConstraint { kind: AsmKind::Mate, a: GeoRef::Face(face(pin1, format!("{pin1}:bottom"))), b: GeoRef::Face(face(plate, format!("{plate}:+z"))), value: String::new() },
                    AsmConstraint { kind: AsmKind::Concentric, a: GeoRef::Face(face(pin1, format!("{pin1}:side"))), b: GeoRef::Face(face(plate, format!("{hole}:side"))), value: String::new() },
                ],
            },
            index: None,
        },
    )
    .unwrap();
    let after = e.recompute(&doc);
    assert_eq!(after.errors(), 0, "{:?}", after.status);
    let (p1, w1) = (centre(&after, pin1), centre(&after, wsh1));
    assert!((p1.x - 15.0).abs() < 1e-6 && (p1.y - 10.0).abs() < 1e-6, "{p1}");
    // the washer moved the same way (and kept its place on the pin)
    assert!(((w1 - p1) - (w0 - p0)).length() < 1e-6, "{} vs {}", w1 - p1, w0 - p0);
    assert!((centre(&after, pin2) - centre(&before, pin2)).length() < 1e-9);
    // bill of materials: the plate, and the two identical pin components as one row of 2
    let rows = construct_io::bom(&after, &doc);
    assert_eq!(rows.len(), 2, "{rows:?}");
    let pins = rows.iter().find(|r| r.name == "Pin A").unwrap();
    assert_eq!(pins.qty, 2);
    assert_eq!(pins.bodies.len(), 4);
    // the part number is told, and another one makes another part
    assert_eq!(pins.properties, [("Part number".to_string(), "P-100".to_string())]);
    let mut other = doc.clone();
    other.components[1].part_number = "P-200".into();
    assert_eq!(construct_io::bom(&after, &other).iter().map(|r| r.qty).collect::<Vec<_>>(), [1, 1, 1]);
    assert!((pins.volume - (PI * 9.0 * 20.0 + 100.0)).abs() < 1e-6);
    // components survive saving
    let d = tmpdir("components");
    let p = d.join("c.construct");
    construct_io::save(&doc, &p).unwrap();
    assert_eq!(construct_io::load(&p).unwrap().components, doc.components);

    // pin 2 and its washer a component each, the washer's inside the pin's, in an assembly
    let part = |n: &str, parent: &str, b: &[FeatureId]| Component { name: n.into(), parent: parent.into(), bodies: b.iter().map(|b| BodyId(*b, 0)).collect(), ..Default::default() };
    let nested = vec![part("Kit", "", &[]), part("Washer", "Pin", &[wsh2]), part("Pin", "Kit", &[pin2])];
    hh.apply(&mut doc, &Command::SetComponents { components: nested.clone() }).unwrap();
    construct_io::save(&doc, &p).unwrap();
    assert_eq!(construct_io::load(&p).unwrap().components, nested);
    // every part is told by itself, and the assembly has no row of its own
    let rows = construct_io::bom(&after, &doc);
    let mut names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["Body1", "Pin", "Washer"], "{rows:?}");
    // moving the pin takes the washer inside it along; moving the washer leaves the pin
    for (moving, pin_goes) in [(pin2, true), (wsh2, false)] {
        let mut d = doc.clone();
        let on = if pin_goes { format!("{pin2}:bottom") } else { format!("{wsh2}:-z") };
        let kind = FeatureKind::Constrain { moving: BodyId(moving, 0), constraints: vec![AsmConstraint { kind: AsmKind::Mate, a: GeoRef::Face(face(moving, on)), b: GeoRef::Face(face(plate, format!("{plate}:+z"))), value: String::new() }] };
        History::new().apply(&mut d, &Command::AddFeature { name: None, kind, index: None }).unwrap();
        let s = e.recompute(&d);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let went = |b| centre(&s, b) - centre(&after, b);
        assert!(went(wsh2).length() > 1.0);
        assert!(if pin_goes { (went(pin2) - went(wsh2)).length() < 1e-6 } else { went(pin2).length() < 1e-9 }, "{} {}", went(pin2), went(wsh2));
    }
    // what cannot be is refused and changes nothing
    let set = |d: &mut Document, c: Vec<Component>| History::new().apply(d, &Command::SetComponents { components: c }).map(|_| ()).map_err(|e| e.to_string());
    for (bad, why) in [
        (vec![part("A", "B", &[]), part("B", "A", &[])], "inside itself"),
        (vec![part("A", "A", &[])], "inside itself"),
        (vec![part("A", "B", &[]), part("B", "C", &[]), part("C", "B", &[])], "inside itself"),
        (vec![part("A", "Nowhere", &[])], "which there is not"),
        (vec![part("A", "", &[]), part("A", "", &[])], "two components called A"),
        (vec![part(" ", "", &[])], "needs a name"),
    ] {
        assert!(set(&mut doc, bad).unwrap_err().contains(why), "{why}");
        assert_eq!(doc.components, nested);
    }
    // a file damaged into a loop neither hangs nor crashes
    let mut looped = doc.clone();
    looped.components[0].parent = "Washer".into();
    assert_eq!(looped.rigid_group(BodyId(pin2, 0)).len(), 2);
    construct_io::bom(&e.recompute(&looped), &looped);
    // renaming keeps what is inside; taking the middle one away leaves its things in the kit
    let mut c = nested.clone();
    component::rename(&mut c, "Pin", "Bolt");
    assert_eq!((c[1].parent.as_str(), c[2].name.as_str()), ("Bolt", "Bolt"));
    component::dissolve(&mut c, "Bolt").unwrap();
    assert_eq!(c, [part("Kit", "", &[pin2]), part("Washer", "Kit", &[wsh2])]);
    component::dissolve(&mut c, "Kit").unwrap();
    assert_eq!(c, [part("Washer", "", &[wsh2])]);
    component::put(&mut c, &[BodyId(wsh2, 0)], "");
    assert_eq!(c, [part("Washer", "", &[])]);
    assert!(component::dissolve(&mut c, "Kit").is_err());
}

#[test]
fn mesh_edit_fills_holes_in_an_imported_mesh_and_checks_its_input() {
    // an open-topped 10 mm cube as STL
    let s = 10.0f32;
    let positions = vec![[0., 0., 0.], [s, 0., 0.], [s, s, 0.], [0., s, 0.], [0., 0., s], [s, 0., s], [s, s, s], [0., s, s]];
    let indices = vec![0, 2, 1, 0, 3, 2, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
    let d = tmpdir("meshedit");
    let stl = d.join("open box.stl");
    std::fs::write(&stl, construct_mesh::write_stl_binary(&construct_mesh::TriMesh { positions, indices }, "open")).unwrap();
    let mut doc = Document::new("mesh edit");
    let mut h = History::new();
    for c in construct_io::import_commands(&stl).unwrap() {
        h.apply(&mut doc, &c).unwrap();
    }
    let imp = doc.features.last().unwrap().id;
    let body = BodyId(imp, 0);
    let mut e = engine();
    let mesh_of = |s: &engine::Scene| {
        let b = s.body(body).unwrap();
        construct_mesh::TriMesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone() }
    };
    let s0 = e.recompute(&doc);
    assert!(!construct_mesh::analyse(&mesh_of(&s0), 45.0).watertight());
    let fill = h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::MeshEdit { body, op: MeshOp::FillHoles }, index: None }).unwrap().feature.unwrap();
    let s1 = e.recompute(&doc);
    assert_eq!(s1.errors(), 0, "{:?}", s1.status);
    let a = construct_mesh::analyse(&mesh_of(&s1), 45.0);
    assert!(a.printable() && (a.volume - 1000.0).abs() < 1e-3, "{a:?}");
    // a second fill finds nothing and says so
    let again = h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::MeshEdit { body, op: MeshOp::FillHoles }, index: None }).unwrap().feature.unwrap();
    let s2 = e.recompute(&doc);
    assert!(s2.status[&again].errors.is_empty() && !s2.status[&again].warnings.is_empty());
    // smoothing takes expressions and refuses a bad factor
    let bad = h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::MeshEdit { body, op: MeshOp::Smooth { iterations: "3".into(), factor: "1.5".into() } }, index: None }).unwrap().feature.unwrap();
    let s3 = e.recompute(&doc);
    assert!(!s3.status[&bad].errors.is_empty());
    // an edit on a solid body is refused
    let b = h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "5".into(), y: "5".into(), z: "5".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["50".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] }, index: None }).unwrap().feature.unwrap();
    let on_solid = h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::MeshEdit { body: BodyId(b, 0), op: MeshOp::FillHoles }, index: None }).unwrap().feature.unwrap();
    let s4 = e.recompute(&doc);
    assert!(!s4.status[&on_solid].errors.is_empty());
    let _ = fill;
    // the edits survive a save
    let p = d.join("m.construct");
    construct_io::save(&doc, &p).unwrap();
    let back = construct_io::load(&p).unwrap();
    assert_eq!(back.features.len(), doc.features.len());
}

#[test]
fn curvature_and_draft_analysis() {
    let mut doc = Document::new("analysis");
    let mut h = History::new();
    let mut add = |doc: &mut Document, kind: PrimitiveKind, at: [&str; 3]| {
        h.apply(doc, &Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] }, index: None }).unwrap().feature.unwrap()
    };
    let cyl = add(&mut doc, PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() }, ["0", "0", "0"]);
    let sph = add(&mut doc, PrimitiveKind::Sphere { radius: "10".into() }, ["50", "0", "0"]);
    let bx = add(&mut doc, PrimitiveKind::Box { x: "10".into(), y: "10".into(), z: "10".into() }, ["100", "0", "0"]);
    let cone = add(&mut doc, PrimitiveKind::Cone { r1: "10".into(), r2: "5".into(), height: "10".into() }, ["150", "0", "0"]);
    let mut e = engine();
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0);
    let c = construct_io::curvature(&mut e, &scene, BodyId(cyl, 0), 6).unwrap();
    let side = c.iter().find(|f| f.face.ends_with(":side")).unwrap();
    // convex reads negative: the side bends at −1/5 one way and not at all the other
    assert!(side.samples > 0 && (side.min + 0.2).abs() < 1e-6 && side.max.abs() < 1e-6, "{side:?}");
    assert!((side.min_radius - 5.0).abs() < 1e-6);
    let s = construct_io::curvature(&mut e, &scene, BodyId(sph, 0), 6).unwrap();
    assert!(s.iter().all(|f| (f.min + 0.1).abs() < 1e-6 && (f.max + 0.1).abs() < 1e-6), "{s:?}");
    let b = construct_io::curvature(&mut e, &scene, BodyId(bx, 0), 4).unwrap();
    assert!(b.len() == 6 && b.iter().all(|f| f.min.abs() < 1e-9 && f.max.abs() < 1e-9 && f.min_radius.is_infinite()));
    // draft against +Z: box walls 0°, top +90°, bottom −90°
    let d = construct_io::draft_analysis(&scene, BodyId(bx, 0), glam::DVec3::Z).unwrap();
    let get = |n: &str| d.iter().find(|f| f.face.ends_with(n)).unwrap();
    assert!(get(":+z").min > 89.99 && get(":-z").max < -89.99);
    for w in [":+x", ":-x", ":+y", ":-y"] {
        assert!(get(w).min.abs() < 1e-6 && get(w).max.abs() < 1e-6, "{:?}", get(w));
    }
    assert!((d.iter().map(|f| f.area).sum::<f64>() - 600.0).abs() < 1e-6);
    // the cylinder's side has no draft anywhere
    let dc = construct_io::draft_analysis(&scene, BodyId(cyl, 0), glam::DVec3::Z).unwrap();
    let side = dc.iter().find(|f| f.face.ends_with(":side")).unwrap();
    assert!(side.min.abs() < 1e-3 && side.max.abs() < 1e-3, "{side:?}");
    // a cone narrowing upward 10 → 5 over 10: its side leans atan(5/10) = 26.57° toward +Z
    let dk = construct_io::draft_analysis(&scene, BodyId(cone, 0), glam::DVec3::Z).unwrap();
    let side = dk.iter().filter(|f| f.min > -89.0 && f.max < 89.0).max_by(|a, b| a.area.partial_cmp(&b.area).unwrap()).unwrap();
    let want = (0.5f64).atan().to_degrees();
    assert!((side.min - want).abs() < 1e-3 && (side.max - want).abs() < 1e-3, "{side:?} vs {want}");
}

#[test]
fn motion_study_finds_where_parts_collide() {
    // a 10 mm cube driven along x by `d` toward a block at x 30..40 (y and z overlap)
    let mut doc = Document::new("motion");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "d".into(), expr: "0 mm".into(), comment: "travel".into() }).unwrap();
    let prim = |x: &str, at: [&str; 3]| FeatureKind::Primitive { kind: PrimitiveKind::Box { x: x.into(), y: "10".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] };
    h.apply(&mut doc, &Command::AddFeature { name: None, kind: prim("10", ["d", "0", "0"]), index: None }).unwrap();
    h.apply(&mut doc, &Command::AddFeature { name: None, kind: prim("10", ["30", "0", "0"]), index: None }).unwrap();
    let mut e = engine();
    // d = 0, 5, …, 40: the cube's right face (10 + d) passes 30 after d = 20; it leaves the
    // block at d = 40 (touching, no shared volume)
    let st = construct_io::motion_study(&mut e, &doc, "d", 0.0, 40.0, "mm", 8, 0.0).unwrap();
    assert_eq!(st.len(), 9);
    let clash: Vec<bool> = st.iter().map(|s| s.clashes.iter().any(|c| c.volume > 0.0)).collect();
    assert_eq!(clash, vec![false, false, false, false, false, true, true, true, false], "{:?}", st.iter().map(|s| (&s.value, s.clashes.len())).collect::<Vec<_>>());
    // the overlap grows then shrinks: 500, 1000, 500 mm³ at d = 25, 30, 35
    let v: Vec<f64> = st[5..8].iter().map(|s| s.clashes[0].volume).collect();
    assert!((v[0] - 500.0).abs() < 1e-6 && (v[1] - 1000.0).abs() < 1e-6 && (v[2] - 500.0).abs() < 1e-6, "{v:?}");
    // with a 3 mm clearance: at d = 15 the gap is 5 (fine), at d = 18 it is 2 (reported)
    let st = construct_io::motion_study(&mut e, &doc, "d", 15.0, 18.0, "mm", 1, 3.0).unwrap();
    assert!(st[0].clashes.is_empty());
    assert!(st[1].clashes.iter().any(|c| c.volume == 0.0 && (c.distance - 2.0).abs() < 1e-6), "{:?}", st[1].clashes);
    // the document itself is untouched, and an unknown parameter is refused
    assert_eq!(doc.params.get("d").unwrap().expr, "0 mm");
    assert!(construct_io::motion_study(&mut e, &doc, "nope", 0.0, 1.0, "mm", 2, 0.0).is_err());
}

#[test]
fn mesh_to_brep_gives_a_solid_to_model_on() {
    // a 20 × 10 × 5 block as STL triangles, with an L-shaped notch so it is not convex
    let d = tmpdir("mesh2brep");
    let stl = d.join("block.stl");
    let s = |x: f32, y: f32, z: f32| [x, y, z];
    // the L prism: outline (0,0) (20,0) (20,10) (10,10) (10,5) (0,5) extruded 5 in z
    let outline = [(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0), (10.0, 5.0), (0.0, 5.0)];
    let mut positions = Vec::new();
    for z in [0.0, 5.0] {
        for (x, y) in outline {
            positions.push(s(x, y, z));
        }
    }
    let mut indices: Vec<u32> = vec![
        // bottom (normal −z): reversed fan of the outline split into two rectangles
        0, 4, 1, 0, 5, 4, 1, 3, 2, 1, 4, 3,
        // top (+z)
        6, 7, 10, 6, 10, 11, 7, 8, 9, 7, 9, 10,
    ];
    for i in 0..6u32 {
        let j = (i + 1) % 6;
        indices.extend([i, j, j + 6, i, j + 6, i + 6]);
    }
    std::fs::write(&stl, construct_mesh::write_stl_binary(&construct_mesh::TriMesh { positions, indices }, "L")).unwrap();
    let mut doc = Document::new("mesh to brep");
    let mut h = History::new();
    for c in construct_io::import_commands(&stl).unwrap() {
        h.apply(&mut doc, &c).unwrap();
    }
    let body = BodyId(doc.features.last().unwrap().id, 0);
    let conv = h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::MeshToBrep { body, merge_planar: true, level: false, large: None }, index: None }).unwrap().feature.unwrap();
    let mut e = engine();
    let sc = e.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let b = sc.body(body).unwrap();
    assert!(matches!(b.kind, engine::SceneBodyKind::Solid { .. }));
    // 8 faces: top, bottom and six walls
    assert_eq!(b.face_names.len(), 8, "{:?}", b.face_names);
    let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind else { panic!() };
    assert!((m.volume - 750.0).abs() < 1e-6, "{}", m.volume);
    // without merging, a face per triangle
    h.apply(&mut doc, &Command::EditFeature { id: conv, kind: FeatureKind::MeshToBrep { body, merge_planar: false, level: false, large: None } }).unwrap();
    let sc = e.recompute(&doc);
    assert_eq!(sc.body(body).unwrap().face_names.len(), 20);
    h.apply(&mut doc, &Command::EditFeature { id: conv, kind: FeatureKind::MeshToBrep { body, merge_planar: true, level: false, large: None } }).unwrap();
    // a real solid: drill it
    h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "2".into(), height: "20".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["15".into(), "5".into(), "-5".into()], op: BodyOp::Cut, targets: vec![body] }, index: None }).unwrap();
    let sc = e.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    let SceneBodyKind::Solid { mass: Some(m), .. } = &sc.body(body).unwrap().kind else { panic!() };
    assert!((m.volume - (750.0 - std::f64::consts::PI * 4.0 * 5.0)).abs() < 1e-6, "{}", m.volume);
}

/// An imported cube cut along a plane: into two bodies, or one side away, with its groups.
#[test]
fn a_mesh_is_cut_by_a_plane() {
    use construct_model::{KeepSide, MeshOp};
    let d = tmpdir("meshcut");
    let stl = d.join("cube.stl");
    let mut src = Document::new("cube");
    let mut h = History::new();
    let prim = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "10".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
    h.apply(&mut src, &Command::AddFeature { name: None, kind: prim, index: None }).unwrap();
    let mut e = engine();
    let (_, m) = construct_io::scene_meshes(&e.recompute(&src), None, true).remove(0);
    std::fs::write(&stl, construct_mesh::write_stl_binary(&m, "cube")).unwrap();
    let mut doc = Document::new("cut");
    let mut h = History::new();
    for c in construct_io::import_commands(&stl).unwrap() {
        h.apply(&mut doc, &c).unwrap();
    }
    let body = BodyId(doc.features.last().unwrap().id, 0);
    let edit = |op| FeatureKind::MeshEdit { body, op };
    h.apply(&mut doc, &Command::AddFeature { name: None, kind: edit(MeshOp::FaceGroups { angle: "25 deg".into() }), index: None }).unwrap();
    let cut = |offset: &str, keep| edit(MeshOp::PlaneCut { plane: PlaneRef::Origin(OriginPlane::XY), offset: offset.into(), keep, cap: true });
    let id = h.apply(&mut doc, &Command::AddFeature { name: None, kind: cut("3 mm", KeepSide::Both), index: None }).unwrap().feature.unwrap();
    let volume = |sc: &engine::Scene, b: BodyId| construct_io::scene_meshes(sc, Some(&[b]), false).first().map(|(_, m)| {
        assert!(construct_mesh::analyse(m, 45.0).watertight());
        (0..m.triangle_count()).map(|i| m.tri(i)).map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum::<f64>()
    });
    let near = |v: Option<f64>, want: f64| assert!(v.is_some_and(|v| (v - want).abs() < 1e-3), "{v:?} {want}");
    let sc = e.recompute(&doc);
    assert_eq!(sc.errors(), 0, "{:?}", sc.status);
    near(volume(&sc, body), 700.0);
    near(volume(&sc, BodyId(id, 0)), 300.0);
    // the top and four sides of the cube, and the cut
    let mut names = sc.body(body).unwrap().face_names.clone();
    names.sort();
    assert_eq!(names.len(), 6, "{names:?}");
    assert!(names.contains(&"g7".to_string()), "{names:?}");
    for (keep, v) in [(KeepSide::Above, 700.0), (KeepSide::Below, 300.0)] {
        h.apply(&mut doc, &Command::EditFeature { id, kind: cut("3 mm", keep) }).unwrap();
        let sc = e.recompute(&doc);
        near(volume(&sc, body), v);
        assert!(sc.body(BodyId(id, 0)).is_none());
    }
    // a plane that misses is an error, not an empty body
    h.apply(&mut doc, &Command::EditFeature { id, kind: cut("30 mm", KeepSide::Both) }).unwrap();
    assert!(e.recompute(&doc).status[&id].errors[0].contains("does not cut"));
}

/// A 48-sided cylinder (radius 5, height 10) as an STL: face groups, combining and deleting
/// them, a section taken as a sketch and extruded, and moving a mesh.
#[test]
fn mesh_face_groups_and_sections() {
    use construct_model::{Extent, ProjectRef};
    let n = 48u32;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    for z in [0.0f32, 10.0] {
        positions.extend((0..n).map(|i| (std::f64::consts::TAU * i as f64 / n as f64).sin_cos()).map(|(s, c)| [(5.0 * c) as f32, (5.0 * s) as f32, z]));
    }
    positions.extend([[0.0, 0.0, 0.0], [0.0, 0.0, 10.0]]);
    let indices: Vec<u32> = (0..n).flat_map(|i| { let j = (i + 1) % n; [i, j, n + j, i, n + j, n + i, 2 * n, j, i, 2 * n + 1, n + i, n + j] }).collect();
    let d = tmpdir("meshgroups");
    let stl = d.join("rod.stl");
    std::fs::write(&stl, construct_mesh::write_stl_binary(&construct_mesh::TriMesh { positions, indices }, "rod")).unwrap();
    let mut doc = Document::new("groups");
    let mut h = History::new();
    for c in construct_io::import_commands(&stl).unwrap() {
        h.apply(&mut doc, &c).unwrap();
    }
    let body = BodyId(doc.features.last().unwrap().id, 0);
    let mut e = engine();
    let add = |doc: &mut Document, h: &mut History, kind: FeatureKind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let edit = |op: MeshOp| FeatureKind::MeshEdit { body, op };
    let names = |s: &engine::Scene| s.body(body).unwrap().face_names.clone();
    assert_eq!(names(&e.recompute(&doc)), ["mesh"]);
    // combining before there are groups says what to do
    let early = add(&mut doc, &mut h, edit(MeshOp::CombineGroups { groups: vec![1, 2] }));
    assert!(e.recompute(&doc).status[&early].errors[0].contains("no face groups"));
    h.apply(&mut doc, &Command::EditFeature { id: early, kind: edit(MeshOp::FaceGroups { angle: "25 deg".into() }) }).unwrap();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert_eq!(names(&s), ["g1", "g2", "g3"]);
    // the section at mid height is one circle, and extrudes to an exact cylinder
    let section = |offset: &str| FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: Default::default(), projected: vec![ProjectRef::MeshSection { body, offset: offset.into(), tolerance: "0.01".into() }] };
    let sk = add(&mut doc, &mut h, section("5"));
    let ex = add(&mut doc, &mut h, FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("10".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let engine::SceneBodyKind::Solid { mass: Some(m), .. } = &s.body(BodyId(ex, 0)).unwrap().kind else { panic!() };
    assert!((m.volume - std::f64::consts::PI * 250.0).abs() < 1e-2, "{}", m.volume);
    // a cut above the part warns, and the extrude has nothing to work on
    h.apply(&mut doc, &Command::EditFeature { id: sk, kind: section("50") }).unwrap();
    let s = e.recompute(&doc);
    assert!(s.status[&sk].warnings.iter().any(|w| w.contains("does not reach")) && !s.status[&ex].errors.is_empty());
    h.apply(&mut doc, &Command::EditFeature { id: sk, kind: section("5") }).unwrap();
    // combine the side with one cap (the lowest number stays), then delete the other cap
    let c = add(&mut doc, &mut h, edit(MeshOp::CombineGroups { groups: vec![3, 1] }));
    assert_eq!(names(&e.recompute(&doc)), ["g1", "g2"]);
    let del = add(&mut doc, &mut h, edit(MeshOp::DeleteGroups { groups: vec![2] }));
    let s = e.recompute(&doc);
    assert_eq!(names(&s), ["g1"]);
    assert_eq!(s.body(body).unwrap().mesh.indices.len() / 3, 144);
    // a group that is not there
    h.apply(&mut doc, &Command::EditFeature { id: c, kind: edit(MeshOp::CombineGroups { groups: vec![1, 9] }) }).unwrap();
    assert!(e.recompute(&doc).status[&c].errors[0].contains("g9"));
    h.apply(&mut doc, &Command::EditFeature { id: c, kind: edit(MeshOp::CombineGroups { groups: vec![3, 1] }) }).unwrap();
    // smoothing keeps the groups; filling the hole rebuilds the mesh and says they are gone
    add(&mut doc, &mut h, edit(MeshOp::Smooth { iterations: "1".into(), factor: "0.3".into() }));
    assert_eq!(names(&e.recompute(&doc)), ["g1"]);
    let fill = add(&mut doc, &mut h, edit(MeshOp::FillHoles));
    let s = e.recompute(&doc);
    assert_eq!(names(&s), ["mesh"]);
    assert!(s.status[&fill].warnings.iter().any(|w| w.contains("groups are gone")));
    // meshes move and scale like any body
    let mv = add(&mut doc, &mut h, FeatureKind::Move { bodies: vec![body], translate: ["100".into(), "0".into(), "0".into()], axis: construct_model::OriginAxis::Z, angle: "90 deg".into() });
    add(&mut doc, &mut h, FeatureKind::Scale { bodies: vec![body], factor: "2".into(), point: ["100".into(), "0".into(), "0".into()], xyz: None });
    let s = e.recompute(&doc);
    assert!(s.status[&mv].ok(), "{:?}", s.status[&mv]);
    let xs = s.body(body).unwrap().mesh.positions.iter().map(|p| p[0]);
    let (low, high) = xs.fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)));
    assert!((low + high - 200.0).abs() < 0.05 && high - low > 18.0 && high - low < 20.1, "{low} {high}");
    // all of it survives a save
    let p = d.join("g.construct");
    construct_io::save(&doc, &p).unwrap();
    assert_eq!(construct_io::load(&p).unwrap().features, doc.features);
    let _ = del;
}

#[test]
fn materials_of_ones_own() {
    use construct_model::material::{Material, by_name};
    let mut doc = Document::new("materials");
    let mut h = History::new();
    let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "20".into(), z: "30".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let b = BodyId(h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0);
    let set = |name: &str, material: Option<Material>| Command::SetMaterial { name: name.into(), material };
    let alloy = Material { name: "Shop alloy".into(), density: 3.5, like: "Brass".into(), ..by_name("Steel").unwrap() };
    let of = |m: &str| Command::SetBodyMaterial { body: b, material: m.into() };
    // unknown until it is made, then as good as any in the library
    assert!(h.apply(&mut doc, &of("Shop alloy")).is_err());
    h.apply(&mut doc, &set("", Some(alloy.clone()))).unwrap();
    h.apply(&mut doc, &of("Shop alloy")).unwrap();
    let mut e = engine();
    let scene = e.recompute(&doc);
    // 6000 mm3 at 3.5 g/cm3
    let mass = |doc: &Document| construct_io::bom(&scene, doc)[0].mass_g.unwrap();
    assert!((mass(&doc) - 21.0).abs() < 1e-9);
    let brass = construct_io::material_look("Brass").unwrap();
    assert_eq!(construct_io::body_material_look(&doc, b).unwrap().0, brass.0);
    assert_eq!(construct_io::body_finish(&doc, b), brass.1);
    // a configuration and a study hold on to it as well
    h.apply(&mut doc, &Command::CaptureConfiguration { name: "Light".into() }).unwrap();
    let study = StressStudy { name: "Bend".into(), body: b, cell: "2".into(), material: "Shop alloy".into(), fixed: vec![], sliding: vec![], loads: vec![], delta_t: String::new(), thermal: None, elements: Default::default(), beyond: Default::default(), event: None };
    h.apply(&mut doc, &Command::SetStudies { studies: vec![study] }).unwrap();
    let d = tmpdir("materials");
    let p = d.join("m.construct");
    construct_io::save(&doc, &p).unwrap();
    assert_eq!(construct_io::load(&p).unwrap(), doc);
    // in use, so it stays; the message says where
    let e = h.apply(&mut doc, &set("Shop alloy", None)).unwrap_err().to_string();
    assert!(["body f1.0", "Bend", "configuration Light"].iter().all(|u| e.contains(u)), "{e}");
    // another name and weight reach everything made of it, and one undo takes both back
    let before = doc.clone();
    h.apply(&mut doc, &set("Shop alloy", Some(Material { name: "Alloy 2".into(), density: 4.0, ..alloy.clone() }))).unwrap();
    assert_eq!((doc.body_materials[&b].as_str(), doc.studies[0].material.as_str()), ("Alloy 2", "Alloy 2"));
    assert_eq!(doc.configurations[0].styles.as_ref().unwrap()[0].material.as_deref(), Some("Alloy 2"));
    assert!((mass(&doc) - 24.0).abs() < 1e-9 && doc.material("Shop alloy").is_none());
    h.undo(&mut doc);
    assert_eq!(doc, before);
    // what cannot be is refused
    for (m, why) in [
        (Material { name: "steel".into(), ..alloy.clone() }, "in the library"),
        (Material { name: "shop ALLOY".into(), ..alloy.clone() }, "already"),
        (Material { name: " ".into(), ..alloy.clone() }, "needs a name"),
        (Material { name: "N".into(), density: 0.0, ..alloy.clone() }, "density"),
        (Material { name: "N".into(), youngs: f64::NAN, ..alloy.clone() }, "stiffness"),
        (Material { name: "N".into(), poisson: 0.5, ..alloy.clone() }, "less than 0.5"),
        (Material { name: "N".into(), expansion: -1.0, ..alloy.clone() }, "expansion"),
        (Material { name: "N".into(), like: "Cheese".into(), ..alloy.clone() }, "not in the library"),
    ] {
        let e = h.apply(&mut doc, &set("", Some(m))).unwrap_err().to_string();
        assert!(e.contains(why), "{e} / {why}");
    }
    assert!(h.apply(&mut doc, &set("", None)).is_err() && h.apply(&mut doc, &set("Steel", None)).is_err());
    assert_eq!(doc, before);
    // nothing made of it any more: it can go
    for c in [of(""), Command::SetStudies { studies: vec![] }, Command::SetConfigurations { configurations: vec![] }, set("Shop alloy", None)] {
        h.apply(&mut doc, &c).unwrap();
    }
    assert!(doc.materials.is_empty());
}

/// A decal on a box's top and one round a shaft made by the kernel: where each is worked out by
/// hand, also after the box has grown, and what becomes of its file.
#[test]
fn decals_lie_on_their_faces_and_travel_in_the_file() {
    use construct_model::decal::Decal;
    // grey, 4 × 2 pixels
    let png = b"\x89PNG\x0d\x0a\x1a\x0a\x00\x00\x00\x0dIHDR\x00\x00\x00\x04\x00\x00\x00\x02\x08\x00\x00\x00\x00Z\xc3\x22\xbf\x00\x00\x00\x10IDATx\x9cc8q\xe2\xc4\x09\x06\x10\x01\x00\x1fJ\x06A\x11\xc8DZ\x00\x00\x00\x00IEND\xaeB`\x82".to_vec();
    let mut doc = Document::new("decals");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "tall".into(), expr: "30 mm".into(), comment: String::new() }).unwrap();
    let solid = |doc: &mut Document, h: &mut History, kind, at: [&str; 3]| {
        let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] };
        BodyId(h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0)
    };
    let b = solid(&mut doc, &mut h, PrimitiveKind::Box { x: "10".into(), y: "20".into(), z: "tall".into() }, ["0", "0", "0"]);
    let shaft = solid(&mut doc, &mut h, PrimitiveKind::Cylinder { radius: "8".into(), height: "40".into() }, ["100", "0", "0"]);
    let mut e = engine();
    let bare = doc.clone();
    let scene = e.recompute(&doc);
    let plain = construct_io::render_meshes(&scene, &doc);
    assert!(plain.len() == 2 && plain.iter().all(|m| m.layers.is_empty()));
    // the shaft's face that is not flat
    let s = scene.body(shaft).unwrap();
    let side = (0..s.face_names.len()).find(|f| construct_model::decal::place(&s.mesh, *f as u32).unwrap().radius > 0.0).unwrap();
    let on = |body, face: &str, at| Decal { name: "Badge".into(), picture: "decal-badge.png".into(), body, face: face.into(), width: 6.0, at, angle: 90.0, opacity: 0.5 };
    let decals = vec![on(b, &format!("{}:+z", b.0), [1.0, 2.0]), on(shaft, &s.face_names[side], [0.0, 0.0])];
    assert!(h.apply(&mut doc, &Command::SetDecals { decals: decals.clone() }).is_err(), "without its file");
    h.apply_all(&mut doc, "Decal", &[Command::Attach { name: "decal-badge.png".into(), bytes: png.clone() }, Command::SetDecals { decals }]).unwrap();
    let mut shown = |doc: &Document, z: f32| {
        let scene = e.recompute(doc);
        let m = construct_io::render_meshes(&scene, doc);
        // the box without its top, the top, then the shaft's ends and its side
        assert_eq!(m.iter().map(|m| m.layers.len()).collect::<Vec<_>>(), [0, 1, 0, 1]);
        assert!(m[1].positions.iter().all(|p| (p[2] - z).abs() < 1e-5));
        let (top, round) = (&m[1].layers[0], &m[3].layers[0]);
        let near = |a: glam::Vec3, b: [f32; 3]| assert!((a - glam::Vec3::from(b)).length() < 1e-3, "{a} for {b:?}");
        near(top.place.origin, [5.0, 10.0, z]);
        (near(top.place.across, [1.0, 0.0, 0.0]), near(top.place.up, [0.0, 1.0, 0.0]));
        assert_eq!((top.size.to_array(), top.at.to_array(), top.opacity, top.place.radius), ([6.0, 3.0], [1.0, 2.0], 0.5, 0.0));
        near(round.place.origin, [100.0, 0.0, 20.0]);
        (near(round.place.across, [1.0, 0.0, 0.0]), near(round.place.out, [0.0, -1.0, 0.0]));
        assert!((round.place.radius - 8.0).abs() < 1e-3);
        // a quarter round to the right, 12.566 along the surface
        let p = construct_io::decal_place(scene.body(shaft).unwrap(), &doc.decals[1]).unwrap().1;
        near(p.on(glam::DVec2::new(4.0 * std::f64::consts::PI, 3.0)).as_vec3(), [108.0, 0.0, 23.0]);
    };
    shown(&doc, 30.0);
    h.apply(&mut doc, &Command::SetParam { name: "tall".into(), expr: "45 mm".into(), comment: String::new() }).unwrap();
    shown(&doc, 45.0);
    let p = tmpdir("decals").join("d.construct");
    construct_io::save(&doc, &p).unwrap();
    let back = construct_io::load(&p).unwrap();
    assert!(back == doc && back.attachments["decal-badge.png"] == png);
    // a hole through a plate, whose rims the mesh shares with the plate
    let mut drilled = Document::new("hole");
    let mut plate = |kind, op, targets, at: [&str; 3]| Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets }, index: None }.apply(&mut drilled).unwrap().feature.unwrap();
    let f = plate(PrimitiveKind::Box { x: "30".into(), y: "30".into(), z: "10".into() }, BodyOp::NewBody, vec![], ["0", "0", "0"]);
    plate(PrimitiveKind::Cylinder { radius: "6".into(), height: "10".into() }, BodyOp::Cut, vec![BodyId(f, 0)], ["12", "15", "0"]);
    let s = engine().recompute(&drilled);
    let bored = s.body(BodyId(f, 0)).unwrap();
    let round: Vec<_> = (0..bored.face_names.len()).filter_map(|i| construct_model::decal::place(&bored.mesh, i as u32)).filter(|p| p.radius > 0.0).collect();
    assert_eq!(round.len(), 1, "{:?}", bored.face_names);
    assert!((round[0].radius - 6.0).abs() < 1e-3 && (round[0].origin - glam::DVec3::new(12.0, 15.0, 5.0)).length() < 1e-3 && (round[0].out - glam::DVec3::Y).length() < 1e-3, "{:?}", round[0]);
    // a design without any says nothing of them, so it is written as before
    assert!(!bare.to_json().contains("\"decals\":"));
    // a picture all over the box, which its red top and the shaft are without; it goes with a
    // copy of the box, and is there again after Bake
    let mut tiled = doc.clone();
    let red = construct_model::look::by_name("Gloss red").unwrap();
    let all_over = construct_model::decal::BodyPicture { picture: "picture-tile.png".into(), width: 8.0, angle: 90.0 };
    let set = |picture| Command::SetBodyPicture { body: b, picture };
    assert!(set(Some(all_over.clone())).apply(&mut tiled).is_err(), "without its file");
    for c in [
        Command::Attach { name: "picture-tile.png".into(), bytes: png.clone() },
        set(Some(all_over)),
        Command::SetFaceLook { body: b, face: format!("{}:+z", b.0), look: Some(red) },
        Command::SetComponents { components: vec![construct_model::Component { name: "Block".into(), bodies: vec![b], ..Default::default() }] },
        Command::PlaceComponent { component: "Block".into(), translate: ["0", "50", "0"].map(String::from), axis: construct_model::OriginAxis::Z, angle: "0".into() },
    ] {
        c.apply(&mut tiled).unwrap();
    }
    let mut e = engine();
    let scene = e.recompute(&tiled);
    let covers = |m: &[construct_render::Mesh]| m.iter().map(|m| m.cover.as_ref().map(|c| (c.size.to_array(), (c.angle.to_degrees() * 10.0).round()))).collect::<Vec<_>>();
    let is = Some(([8.0, 4.0], 900.0));
    let m = construct_io::render_meshes(&scene, &tiled);
    assert_eq!(covers(&m), [is, None, None, None, is, None]);
    assert_eq!(construct_io::from_bytes(&construct_io::to_bytes(&tiled).unwrap()).unwrap(), tiled);
    let cmds = construct_io::bake_commands(&mut e, &scene, &tiled).unwrap();
    History::new().apply_all(&mut tiled, "Bake", &cmds).unwrap();
    let m = construct_io::render_meshes(&engine().recompute(&tiled), &tiled);
    assert_eq!(covers(&m), [is, None, None, None, is, None]);
    // the file stays while the second body has it
    for body in tiled.body_pictures.keys().copied().collect::<Vec<_>>() {
        assert!(tiled.attachments.contains_key("picture-tile.png"));
        Command::SetBodyPicture { body, picture: None }.apply(&mut tiled).unwrap();
    }
    assert!(!tiled.attachments.contains_key("picture-tile.png"));
    // numbers in a file that no command would take: such a decal or picture is left out, and
    // is not in the way of the others
    let text = doc.to_json();
    let from = |key: &str, bad: &str| {
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let bad: serde_json::Value = serde_json::from_str(bad).unwrap();
        v["decals"][0][key] = bad.clone();
        v["body_pictures"] = serde_json::json!({ b.to_string(): { "picture": "decal-badge.png", "width": 5.0, "angle": 0.0 } });
        if key == "width" || key == "angle" {
            v["body_pictures"][b.to_string()][key] = bad;
        }
        let mut d = Document::from_json(&v.to_string()).unwrap();
        d.attachments = doc.attachments.clone();
        d
    };
    for (key, bad, covered) in [("width", "0", false), ("width", "-4", false), ("width", "1e-300", false), ("width", "1e300", false), ("angle", "1e300", false), ("opacity", "9", true), ("opacity", "-3", true), ("at", "[1e300, 0]", true)] {
        let mut d = from(key, bad);
        let m = construct_io::render_meshes(&engine().recompute(&d), &d);
        assert_eq!(m.iter().map(|m| m.layers.len()).sum::<usize>(), 1, "{key} {bad}");
        assert_eq!(m.iter().any(|m| m.cover.is_some()), covered, "{key} {bad}");
        let (damaged, mut other) = (d.decals[0].clone(), d.decals[1].clone());
        other.angle = 5.0;
        Command::SetDecals { decals: vec![damaged.clone(), other.clone()] }.apply(&mut d).unwrap();
        Command::SetDecals { decals: vec![other] }.apply(&mut d).unwrap();
        assert!(Command::SetDecals { decals: vec![damaged] }.apply(&mut d).is_err());
    }
    // a damaged picture is left out, and the rest is drawn
    let mut torn = doc.clone();
    torn.attachments.insert("decal-badge.png".into(), png[..40].to_vec());
    let m = construct_io::render_meshes(&engine().recompute(&torn), &torn);
    assert!(m.len() == 2 && m.iter().all(|m| m.layers.is_empty()));
    // the last one to use the file takes it along; undone, both are back
    let one = doc.decals[..1].to_vec();
    h.apply(&mut doc, &Command::SetDecals { decals: one }).unwrap();
    assert_eq!(doc.attachments.len(), 1);
    h.apply(&mut doc, &Command::SetDecals { decals: vec![] }).unwrap();
    assert!(doc.attachments.is_empty());
    h.undo(&mut doc);
    assert!(doc.decals.len() == 1 && doc.attachments["decal-badge.png"] == png);
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![b.0], cascade: true }).unwrap();
    assert!(doc.decals.is_empty());
}

#[test]
fn single_faces_have_appearances_of_their_own() {
    let mut doc = Document::new("faces");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "tall".into(), expr: "30 mm".into(), comment: String::new() }).unwrap();
    let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "20".into(), z: "tall".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let b = BodyId(h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0);
    let (red, gold) = (construct_model::look::by_name("Gloss red").unwrap(), construct_model::look::by_name("Gold").unwrap());
    let top = format!("{}:+z", b.0);
    let on = |face: &str, look: Option<&construct_model::look::Look>| Command::SetFaceLook { body: b, face: face.into(), look: look.cloned() };
    let mut e = engine();
    let plain = construct_io::render_meshes(&e.recompute(&doc), &doc);
    assert_eq!((plain.len(), plain[0].indices.len() / 3), (1, 12));
    h.apply(&mut doc, &Command::SetBodyLook { body: b, look: Some(gold.clone()) }).unwrap();
    h.apply(&mut doc, &on(&top, Some(&red))).unwrap();
    // the top's two triangles at its height in red, the other ten in gold, also once it is taller
    let mut shown = |doc: &Document, z: f32| {
        let m = construct_io::render_meshes(&e.recompute(doc), doc);
        let linear = |c: [f32; 3]| c.map(|v| v.powf(2.2));
        assert_eq!(m.iter().map(|m| m.indices.len() / 3).collect::<Vec<_>>(), [10, 2]);
        assert_eq!((m[0].color, m[0].finish), (linear(gold.rgb), construct_io::look_finish(&gold)));
        assert_eq!((m[1].color, m[1].finish), (linear(red.rgb), construct_io::look_finish(&red)));
        assert!(m[1].positions.len() == 4 && m[1].positions.iter().all(|p| (p[2] - z).abs() < 1e-5), "{:?}", m[1].positions);
        assert!(m.iter().all(|m| m.indices.iter().all(|i| (*i as usize) < m.positions.len())));
    };
    shown(&doc, 30.0);
    h.apply(&mut doc, &Command::SetParam { name: "tall".into(), expr: "45 mm".into(), comment: String::new() }).unwrap();
    shown(&doc, 45.0);
    let d = tmpdir("facelooks");
    let p = d.join("f.construct");
    construct_io::save(&doc, &p).unwrap();
    assert_eq!(construct_io::load(&p).unwrap(), doc);
    // a configuration brings it back
    h.apply(&mut doc, &Command::CaptureConfiguration { name: "Red top".into() }).unwrap();
    h.apply(&mut doc, &on(&top, None)).unwrap();
    assert!(doc.face_looks.is_empty());
    h.apply(&mut doc, &Command::ApplyConfiguration { name: "Red top".into() }).unwrap();
    shown(&doc, 45.0);
    // with the history baked, or done without from here on, the top is red still: the faces keep their names
    for direct in [false, true] {
        let mut d = doc.clone();
        let mut e = engine();
        let cmds = if direct {
            Command::SetDirect { on: true }.apply(&mut d).unwrap();
            let s = e.recompute(&d);
            construct_io::settle_commands(&mut e, &s, &d).unwrap().into_iter().collect()
        } else {
            let s = e.recompute(&d);
            construct_io::bake_commands(&mut e, &s, &d).unwrap()
        };
        History::new().apply_all(&mut d, "Bake", &cmds).unwrap();
        assert!(d.features.len() == 1 && matches!(d.features[0].kind, FeatureKind::Base { .. }) && d.face_looks == doc.face_looks && !d.face_looks.is_empty(), "{direct}: {:?}", d.features);
        shown(&d, 45.0);
        let p = p.with_file_name("baked.construct");
        construct_io::save(&d, &p).unwrap();
        shown(&construct_io::load(&p).unwrap(), 45.0);
    }
    // a colour out of range is refused, and one undo takes a look off again
    let before = doc.clone();
    let bad = construct_model::look::Look { rgb: [2.0, 0.0, 0.0], ..red.clone() };
    assert!(h.apply(&mut doc, &on(&top, Some(&bad))).is_err() && h.apply(&mut doc, &on("", Some(&red))).is_err());
    assert_eq!(doc, before);
    h.apply(&mut doc, &on(&format!("{}:+x", b.0), Some(&red))).unwrap();
    h.undo(&mut doc);
    assert_eq!(doc, before);
}

/// Arc length, chamfer and jogged radius dimensions read the model, and follow it.
#[test]
fn arc_and_chamfer_dimensions_follow_the_model() {
    use construct_drawing::{Item, ViewKind, sheet::Part};
    use construct_model::drawing::{DimKind, Drawing, DrawingDim};
    let mut doc = Document::new("arcs");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "r".into(), expr: "8 mm".into(), comment: String::new() }).unwrap();
    // a 60 × 40 plate whose corner at the far end is cut off 3 along and 5 up, with a quarter
    // circle taken out of its first corner, half of one out of its long side, and a hole
    let mut s = construct_model::sketch::Sketch2d::default();
    let p = [[0.0, 0.0], [60.0, 0.0], [60.0, 35.0], [57.0, 40.0], [0.0, 40.0]].map(|[x, y]| s.add_point(x, y));
    for i in 0..5 {
        s.add_line(p[i], p[(i + 1) % 5]);
    }
    let mut add = |doc: &mut Document, kind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let sk = add(&mut doc, FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] });
    let plate = add(&mut doc, FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("10".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None });
    for (x, y, r) in [("0", "0", "r"), ("30", "0", "5"), ("30", "25", "4")] {
        add(&mut doc, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: r.into(), height: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x, y, "0"].map(String::from), op: BodyOp::Cut, targets: vec![BodyId(plate, 0)] });
    }
    let mut e = engine();
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let mut d = Drawing::new("Sheet 1", "arcs");
    d.spec.dimensions = false;
    d.spec.decimals = 3;
    let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut Default::default()).unwrap();
    let round = |r: f64| drawn.edges.iter().find(|x| x.info.circle.is_some_and(|c| (c.2 - r).abs() < 1e-9 && c.0.z > 9.0)).unwrap().to_ref();
    let between = |a: [f64; 2], b: [f64; 2]| {
        let at = |x: &construct_io::drawing::DrawEdge, p: [f64; 2]| x.ends().iter().any(|q| q.distance(glam::DVec3::new(p[0], p[1], 10.0)) < 1e-6);
        drawn.edges.iter().find(|x| at(x, a) && at(x, b)).unwrap().to_ref()
    };
    let (slant, top, side) = (between([60.0, 35.0], [57.0, 40.0]), between([57.0, 40.0], [0.0, 40.0]), between([60.0, 0.0], [60.0, 35.0]));
    let dim = |kind| DrawingDim { view: ViewKind::Top, kind, offset: [18.0, 22.0], prefix: String::new(), suffix: String::new(), tolerance: None };
    d.dims = vec![
        dim(DimKind::Arc { edge: round(8.0) }),
        dim(DimKind::Arc { edge: round(5.0) }),
        dim(DimKind::Chamfer { edge: slant.clone(), base: top.clone() }),
        dim(DimKind::Chamfer { edge: slant, base: side }),
        dim(DimKind::Round { edge: round(8.0), diameter: false, jog: true }),
        dim(DimKind::Arc { edge: round(4.0) }),
        DrawingDim { view: ViewKind::Front, ..dim(DimKind::Arc { edge: round(8.0) }) },
    ];
    let texts = |p: &construct_drawing::Page| p.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None }).collect::<Vec<_>>();
    let (page, faults) = drawn.page(&d).unwrap();
    let t = texts(&page);
    // a quarter of 2π·8, half of 2π·5, and atan(5/3) = 59.036°
    for want in ["12.566", "15.708", "3 × 59.036°", "5 × 30.964°", "R8"] {
        assert_eq!(t.iter().filter(|x| *x == want).count(), 1, "{want}: {t:?}");
    }
    // a whole circle has no ends, and from the front the arc is a line
    assert_eq!(faults.iter().map(|f| f.0).collect::<Vec<_>>(), [Part::Dim(5), Part::Dim(6)], "{faults:?}");
    assert!(faults[0].1.contains("whole circle"));
    d.dims.truncate(5);
    h.apply(&mut doc, &Command::SetDrawings { drawings: vec![d.clone()] }).unwrap();
    let path = tmpdir("arcdims").join("a.construct");
    save(&doc, &path).unwrap();
    assert_eq!(load(&path).unwrap().drawings, vec![d.clone()]);
    h.apply(&mut doc, &Command::SetParam { name: "r".into(), expr: "12 mm".into(), comment: String::new() }).unwrap();
    let scene = e.recompute(&doc);
    let (page, faults) = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut Default::default()).unwrap().page(&d).unwrap();
    let t = texts(&page);
    assert!(faults.is_empty() && t.contains(&"18.85".to_string()) && t.contains(&"R12".to_string()), "{faults:?} {t:?}");
}

/// A broken shaft from the kernel: its views and section leave the same stretch out, and the
/// sizes are the true ones.
#[test]
fn a_long_part_is_drawn_broken() {
    use construct_drawing::sheet::{Along, BREAK, Break};
    use construct_drawing::{Item, Pen, SectionDef, ViewKind};
    use construct_model::drawing::{DimKind, Drawing, DrawingDim, PointRef};
    let mut doc = Document::new("bar");
    let mut h = History::new();
    let mut add = |kind, origin: [&str; 3], op, targets| {
        let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: origin.map(String::from), op, targets };
        h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
    };
    let bar = BodyId(add(PrimitiveKind::Box { x: "400".into(), y: "30".into(), z: "20".into() }, ["0", "0", "0"], BodyOp::NewBody, vec![]), 0);
    for x in ["20", "380"] {
        add(PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() }, [x, "15", "0"], BodyOp::Cut, vec![bar]);
    }
    let mut e = engine();
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let mut d = Drawing::new("Sheet 1", "bar");
    d.spec.centres = true;
    d.spec.sections = vec![SectionDef { name: 'A', of: ViewKind::Top, line: [[0.0, 15.0], [400.0, 15.0]], flip: false, half: false, uncut: false, steps: vec![], bend: None }];
    d.spec.breaks = vec![Break { along: Along::X, from: 60.0, to: 340.0 }];
    let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut Default::default()).unwrap();
    let hole = |x: f64| PointRef::Centre(drawn.edges.iter().find(|o| o.info.circle.is_some_and(|c| c.0.x == x && c.0.z > 19.0)).unwrap().to_ref());
    d.dims = vec![DrawingDim { view: ViewKind::Top, kind: DimKind::Linear { a: hole(20.0), b: hole(380.0), dir: construct_drawing::DimDir::Horizontal, jog: true }, offset: [0.0, 30.0], prefix: "C ".into(), suffix: String::new(), tolerance: None }];
    let (page, faults) = drawn.page(&d).unwrap();
    assert!(faults.is_empty(), "{faults:?}");
    let texts: Vec<&str> = page.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect();
    assert!(texts.contains(&"C 360") && texts.iter().filter(|t| **t == "400").count() == 2, "{texts:?}");
    for kind in [ViewKind::Front, ViewKind::Top, ViewKind::Section('A')] {
        let v = page.views.iter().find(|v| v.kind == kind).unwrap();
        assert!((v.size.x - 120.0 * page.scale - BREAK).abs() < 1e-6, "{v:?}");
        // outline, hatching and centre lines all stop at the break
        let inside = |p: &glam::DVec2| p.cmpge(v.at - 2.0).all() && p.cmple(v.at + v.size + 2.0).all();
        let mut seen = 0;
        for i in &page.items {
            let Item::Line { pts, pen } = i else { continue };
            // the cutting line and the break lines go across it
            if pts.len() == 6 || (*pen == Pen::Thin && kind != ViewKind::Section('A')) || !pts.iter().all(inside) {
                continue;
            }
            for w in pts.windows(2) {
                seen += 1;
                assert!((1..50).all(|s| !v.hides(v.to_view(w[0].lerp(w[1], f64::from(s) / 50.0)))), "{kind:?} {pen:?} {w:?}");
            }
        }
        assert!(seen > 10, "{kind:?} {seen}");
    }
    h.apply(&mut doc, &Command::SetDrawings { drawings: vec![d.clone()] }).unwrap();
    let p = tmpdir("broken").join("b.construct");
    save(&doc, &p).unwrap();
    assert_eq!(load(&p).unwrap().drawings, vec![d.clone()]);
    // two that overlap, one the wrong way round and a fifth are refused
    let mut refuse = |breaks: Vec<(f64, f64)>| {
        let mut x = d.clone();
        x.spec.breaks = breaks.into_iter().map(|(from, to)| Break { along: Along::X, from, to }).collect();
        h.apply(&mut doc, &Command::SetDrawings { drawings: vec![x] }).is_err()
    };
    assert!(refuse(vec![(60.0, 200.0), (150.0, 340.0)]) && refuse(vec![(200.0, 60.0)]));
    let many = |n: i32| (0..n).map(|i| (60.0 + 50.0 * f64::from(i), 90.0 + 50.0 * f64::from(i))).collect::<Vec<_>>();
    assert!(refuse(many(5)) && !refuse(many(4)));
}

/// A balloon that was moved stays with its part, also when the part gets another item number.
#[test]
fn moved_balloons_stay_with_their_part() {
    use construct_drawing::{Item, ViewKind};
    use construct_model::drawing::Drawing;
    let mut doc = Document::new("set");
    let mut h = History::new();
    let mut ids = vec![];
    for (x, size) in [("0", "10"), ("30", "12"), ("60", "12")] {
        let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: size.into(), y: "10".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x, "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
        ids.push(BodyId(h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0));
    }
    let vendor = |b: BodyId, v: &str| Command::SetBodyProperties { body: b, properties: vec![construct_model::Property { name: "Vendor".into(), value: v.into(), listed: true }] };
    h.apply(&mut doc, &vendor(ids[0], "ACME")).unwrap();
    let mut d = Drawing::new("Sheet 1", "set");
    d.parts_list = true;
    // by its second body, as if the two had been found alike later
    d.balloons = vec![construct_model::drawing::BalloonPlace { view: ViewKind::Iso, body: ids[2], offset: Some([40.0, -25.0]) }];
    h.apply(&mut doc, &Command::SetDrawings { drawings: vec![d.clone()] }).unwrap();
    let p = tmpdir("balloons").join("b.construct");
    save(&doc, &p).unwrap();
    assert_eq!(load(&p).unwrap(), doc);
    let mut e = engine();
    let mut look = |doc: &Document| {
        let scene = e.recompute(doc);
        let w = construct_io::drawing::draw(&mut e, &scene, doc, &d, &mut Default::default()).unwrap();
        let page = w.page(&d).unwrap().0;
        assert!(page.views.iter().any(|v| v.kind == ViewKind::Iso));
        let texts: Vec<String> = page.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None }).collect();
        let off: Vec<_> = page.balloons.iter().map(|b| b.centre - b.anchor).collect();
        (w.ballooned, off, texts)
    };
    let moved = glam::DVec2::new(40.0, -25.0);
    let (bodies, off, texts) = look(&doc);
    assert_eq!(bodies, [vec![ids[0]], vec![ids[1], ids[2]]]);
    // the other goes aside or further out by itself, to stay off the lines of the view
    assert!([14.0, 20.0, 28.0, 38.0, 50.0].iter().any(|l| (off[0].length() - l).abs() < 1e-9) && off[1].distance(moved) < 1e-9, "{off:?}");
    assert!(["VENDOR", "ACME"].iter().all(|t| texts.iter().filter(|x| x == t).count() == 1), "{texts:?}");
    // without the first part it is item 1
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![ids[0].0], cascade: false }).unwrap();
    let (bodies, off, texts) = look(&doc);
    assert_eq!(bodies, [vec![ids[1], ids[2]]]);
    assert!(off[0].distance(moved) < 1e-9 && !texts.contains(&"VENDOR".to_string()), "{off:?}");
}

/// A component placed again is one more of the same part, also after the original is changed;
/// one changed by itself is another part.
#[test]
fn placed_copies_count_as_the_same_part() {
    let mut doc = Document::new("count");
    let mut h = History::new();
    let bx = |x: &str, size: &str, op, targets| FeatureKind::Primitive { kind: PrimitiveKind::Box { x: size.into(), y: size.into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x, "0", "0"].map(String::from), op, targets };
    let mut add = |doc: &mut Document, kind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let b = BodyId(add(&mut doc, bx("0", "10", BodyOp::NewBody, vec![])), 0);
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetComponents { components: vec![construct_model::Component { name: "Foot".into(), bodies: vec![b], part_number: "F-1".into(), ..Default::default() }] }).unwrap();
    h.apply(&mut doc, &Command::SetBodyMaterial { body: b, material: "Steel".into() }).unwrap();
    for x in ["100", "200"] {
        h.apply(&mut doc, &Command::PlaceComponent { component: "Foot".into(), translate: [x, "0", "0"].map(String::from), axis: OriginAxis::Z, angle: "30 deg".into() }).unwrap();
    }
    let mut cut = |doc: &mut Document, x: &str, of: BodyId| h.apply(doc, &Command::AddFeature { name: None, kind: bx(x, "5", BodyOp::Cut, vec![of]), index: None }).unwrap().feature.unwrap();
    cut(&mut doc, "0", b);
    let p = tmpdir("placed").join("p.construct");
    save(&doc, &p).unwrap();
    let mut doc = load(&p).unwrap();
    let rows = |doc: &Document| -> Vec<(String, u32, i64)> { construct_io::bom(&engine().recompute(doc), doc).iter().map(|r| (r.name.clone(), r.qty, (r.volume * 1e3).round() as i64)).collect() };
    assert_eq!(rows(&doc), [("Foot".to_string(), 3, 750_000)]);
    let copy = doc.components[1].bodies[0];
    cut(&mut doc, "100", copy);
    let r = rows(&doc);
    assert!(r.len() == 2 && r[0].1 == 2 && r[0].2 == 750_000 && r[1].1 == 1 && r[1].2 < 750_000, "{r:?}");
}

/// A hole table lists the holes that open toward its view, however they were made, and nothing
/// else that is round.
#[test]
fn a_hole_table_finds_the_holes_of_a_view() {
    use construct_drawing::{AnnotationKind, Item, ViewKind};
    use construct_model::drawing::{Drawing, DrawingNote, NoteAt};
    let (mut doc, mut h) = (Document::new("holes"), History::new());
    let mut add = |doc: &mut Document, kind, at: [f64; 3], op, targets| h.apply(doc, &Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(|v| v.to_string()), op, targets }, index: None }).unwrap().feature.unwrap();
    let block = |x: &str, y: &str, z: &str| PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() };
    let round = |r: &str, h: &str| PrimitiveKind::Cylinder { radius: r.into(), height: h.into() };
    let cone = |a: &str, b: &str, h: &str| PrimitiveKind::Cone { r1: a.into(), r2: b.into(), height: h.into() };
    let plate = BodyId(add(&mut doc, block("120", "40", "20"), [0.0; 3], BodyOp::NewBody, vec![]), 0);
    for (kind, at) in [
        (round("5", "20"), [10.0, 10.0, 0.0]),
        (round("5", "20"), [10.0, 30.0, 0.0]),
        (round("3", "12"), [30.0, 30.0, 8.0]),
        // counterbored
        (round("3.3", "20"), [50.0, 10.0, 0.0]),
        (round("5.5", "5"), [50.0, 10.0, 15.0]),
        // countersunk
        (round("3", "20"), [70.0, 30.0, 0.0]),
        (cone("3", "6", "3"), [70.0, 30.0, 17.0]),
        // with a drill's point
        (round("4", "12"), [90.0, 10.0, 8.0]),
        (cone("0", "4", "2"), [90.0, 10.0, 6.0]),
        // from below only
        (round("2.5", "6"), [70.0, 10.0, 0.0]),
        // a slot
        (round("3", "20"), [104.0, 30.0, 0.0]),
        (round("3", "20"), [111.0, 30.0, 0.0]),
        (block("7", "6", "20"), [104.0, 27.0, 0.0]),
    ] {
        add(&mut doc, kind, at, BodyOp::Cut, vec![plate]);
    }
    // a stud
    add(&mut doc, round("4", "5"), [30.0, 10.0, 20.0], BodyOp::Join, vec![plate]);
    // a hollow box with a hole in its top and its bottom, one above the other
    let hollow = BodyId(add(&mut doc, block("30", "30", "30"), [150.0, 0.0, 0.0], BodyOp::NewBody, vec![]), 0);
    add(&mut doc, block("20", "20", "20"), [155.0, 5.0, 5.0], BodyOp::Cut, vec![hollow]);
    add(&mut doc, round("2", "30"), [165.0, 15.0, 0.0], BodyOp::Cut, vec![hollow]);
    let mut e = engine();
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    let mut d = Drawing::new("Sheet 1", "holes");
    d.spec.dimensions = false;
    let drawn = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut Default::default()).unwrap();
    assert!(drawn.holes.is_empty(), "looked for though nothing lists them");
    let zero = glam::DVec3::new(0.0, 0.0, 20.0);
    let i = drawn.edges.iter().position(|x| x.straight() && x.ends().contains(&zero)).unwrap();
    let corner = drawn.end_ref(i, drawn.edges[i].ends()[1] == zero);
    let mut table = |view, doc: &Document| {
        let scene = e.recompute(doc);
        d.notes = vec![DrawingNote { at: NoteAt::Point(view, corner.clone()), offset: [0.0, 90.0], kind: AnnotationKind::Holes }];
        let drawn = construct_io::drawing::draw(&mut e, &scene, doc, &d, &mut Default::default()).unwrap();
        let (page, faults) = drawn.page(&d).unwrap();
        // the cells, row by row, and the names beside the holes
        let Some(b) = page.marks.first().cloned() else { return (Vec::new(), Vec::new(), faults) };
        let texts: Vec<(glam::DVec2, String)> = page.items.iter().filter_map(|i| if let Item::Text { at, text, .. } = i { Some((*at, text.clone())) } else { None }).collect();
        let (mut cells, rest): (Vec<_>, Vec<_>) = texts.into_iter().partition(|t| (t.0 - b.centre).abs().cmple(b.half).all());
        cells.sort_by(|a, b| b.0.y.total_cmp(&a.0.y).then(a.0.x.total_cmp(&b.0.x)));
        let rows: Vec<String> = cells.chunks(4).map(|c| c.iter().map(|t| t.1.as_str()).collect::<Vec<_>>().join(" | ")).collect();
        let v = *page.views.iter().find(|v| v.kind == view).unwrap();
        (rows, rest.into_iter().map(|(p, t)| (v.to_view(p), t)).collect(), faults)
    };
    let (rows, names, faults) = table(ViewKind::Top, &doc);
    assert!(faults.is_empty(), "{faults:?}");
    assert_eq!(rows, [
        "HOLE | X | Y | SIZE",
        "A1 | 165 | 15 | Ø4 THRU",
        "B1 | 70 | 30 | Ø6 THRU, CSK Ø12 × 90°",
        "C1 | 30 | 30 | Ø6 × 12 DEEP",
        "D1 | 50 | 10 | Ø6.6 THRU, CBORE Ø11 × 5 DEEP",
        "E1 | 90 | 10 | Ø8 × 12 DEEP",
        "F1 | 10 | 30 | Ø10 THRU",
        "F2 | 10 | 10 | Ø10 THRU",
    ]);
    for (n, x, y) in [("A1", 165.0, 15.0), ("D1", 50.0, 10.0), ("F2", 10.0, 10.0)] {
        let at: Vec<_> = names.iter().filter(|t| t.1 == n).collect();
        assert!(at.len() == 1 && at[0].0.distance(glam::DVec2::new(x, y)) < 12.0, "{n}: {at:?}");
    }
    // none opens toward the front
    let (rows, _, faults) = table(ViewKind::Front, &doc);
    assert!(rows.is_empty() && faults.len() == 1 && faults[0].1.contains("no round hole"), "{faults:?}");
    // the hollow box gone, so is its hole
    doc.features.truncate(doc.features.len() - 3);
    let (rows, _, _) = table(ViewKind::Top, &doc);
    assert!(rows.len() == 7 && rows[1] == "A1 | 70 | 30 | Ø6 THRU, CSK Ø12 × 90°", "{rows:?}");
}

/// Combs, isocurves, inside radii and reach against values worked out by hand.
#[test]
fn inspect_analyses_agree_with_hand_figures() {
    use construct_io::analysis::{Ask, analyse};
    use glam::DVec3;
    let mut doc = Document::new("inspect");
    let mut h = History::new();
    let mut add = |doc: &mut Document, kind: FeatureKind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let prim = |kind, at: [&str; 3], op, targets| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets };
    let bx = |x: &str, y: &str, z: &str| PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() };
    let cyl = |r: &str, z: &str| PrimitiveKind::Cylinder { radius: r.into(), height: z.into() };
    // a 20 square plate, 2 thick, with a hole of radius 5 through its middle
    let plate = BodyId(add(&mut doc, prim(bx("20", "20", "2"), ["0", "0", "0"], BodyOp::NewBody, vec![])), 0);
    add(&mut doc, prim(cyl("5", "4"), ["10", "10", "-1"], BodyOp::Cut, vec![plate]));
    // a tube of radius 5 cut aslant: its rim is an ellipse
    let tube = BodyId(add(&mut doc, FeatureKind::SurfacePrimitive { kind: cyl("5", "20"), plane: PlaneRef::Origin(OriginPlane::XY), origin: ["100", "0", "0"].map(String::from) }), 0);
    let slant = add(&mut doc, FeatureKind::ConstructionPlaneBy { def: PlaneDef::ThreePoints(["95", "0", "8"].map(String::from), ["105", "0", "16"].map(String::from), ["95", "10", "8"].map(String::from)) });
    add(&mut doc, FeatureKind::Trim { body: tube, tool: TrimTool::Plane(PlaneRef::Construction(slant)), flip: false });
    // a block 30 x 20 x 10 with a pocket 20 x 10, 6 deep, its upright corners of radius 3
    let block = BodyId(add(&mut doc, prim(bx("30", "20", "10"), ["200", "0", "0"], BodyOp::NewBody, vec![])), 0);
    let pocket = BodyId(add(&mut doc, prim(bx("20", "10", "8"), ["205", "5", "4"], BodyOp::NewBody, vec![])), 0);
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let b = s.body(pocket).unwrap();
    let upright: Vec<EdgeRef> = b.mesh.edges.iter().zip(&b.edge_names).filter(|((_, p), _)| (p[0][2] - p[p.len() - 1][2]).abs() > 1.0).map(|(_, n)| EdgeRef { body: pocket, name: n.clone(), hint: None }).collect();
    assert_eq!(upright.len(), 4);
    add(&mut doc, FeatureKind::Fillet { edges: upright, radius: "3".into(), radius_end: String::new(), how: Default::default() });
    add(&mut doc, FeatureKind::Combine { target: block, tools: vec![pocket], op: BodyOp::Cut, keep_tools: false });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);

    // the ellipse has half axes b = 5 and a = 5 sqrt(1.64): it bends by a/b² at its ends and by
    // b/a² on its flanks, everywhere towards its middle (100, 0, 12)
    let t = s.body(tube).unwrap();
    let edges: Vec<(BodyId, String)> = t.mesh.edges.iter().zip(&t.edge_names).filter(|((_, p), _)| p.iter().all(|p| (p[2] as f64 - 8.0 - 0.8 * (p[0] as f64 - 95.0)).abs() < 1e-3)).map(|(_, n)| (tube, n.clone())).collect();
    assert!(!edges.is_empty());
    let side = |n: &str, b: BodyId| (b, s.body(b).unwrap().face_names.iter().find(|f| f.ends_with(n)).unwrap().clone());
    let f = analyse(&mut e, &s, &Ask { edges, edge_teeth: 97, ..Default::default() });
    assert!(f.notes.is_empty(), "{:?}", f.notes);
    let teeth: Vec<_> = f.edges.iter().flatten().collect();
    let (a, b2) = (5.0 * 1.64f64.sqrt(), 5.0);
    for (p, k) in &teeth {
        let q = *p - DVec3::new(100.0, 0.0, 12.0);
        // the curvature of an ellipse where its long side is at c and its short one at d
        let (c, d) = (q.dot(DVec3::new(1.0, 0.0, 0.8).normalize()), q.y);
        let want = 1.0 / (a * a * b2 * b2 * ((c / a / a).powi(2) + (d / b2 / b2).powi(2)).powf(1.5));
        assert!((k.length() - want).abs() < 1e-6 && k.dot(q) < 0.0, "{p} {k} {want}");
    }
    let most = teeth.iter().map(|t| t.1.length()).fold(0.0, f64::max);
    assert!((most - a / 25.0).abs() < 1e-3, "{most}");
    // straight edges have no teeth
    let line = s.body(plate).unwrap().edge_names.iter().zip(&s.body(plate).unwrap().mesh.edges).find(|(_, (_, p))| p.len() == 2).unwrap().0.clone();
    let f = analyse(&mut e, &s, &Ask { edges: vec![(plate, line)], edge_teeth: 5, ..Default::default() });
    assert!(f.edges[0].len() == 5 && f.edges[0].iter().all(|t| t.1.length() < 1e-12));

    // one line each way over the plate's top runs into the hole, so each is two pieces of 5
    let f = analyse(&mut e, &s, &Ask { faces: vec![side(":+z", plate)], lines: (1, 1), line_teeth: 2, ..Default::default() });
    let long: Vec<f64> = f.lines.iter().map(|l| (l[1].0 - l[0].0).length()).collect();
    assert!(long.len() == 4 && long.iter().all(|l| (l - 5.0).abs() < 1e-2), "{long:?}");
    // clear of the hole they are whole
    let f = analyse(&mut e, &s, &Ask { faces: vec![side(":+z", plate)], lines: (5, 0), line_teeth: 2, ..Default::default() });
    assert_eq!(f.lines.iter().filter(|l| ((l[1].0 - l[0].0).length() - 20.0).abs() < 1e-6).count(), 2, "{:?}", f.lines);
    // round the hole's wall, straight up one way and circles of radius 5 the other
    let hole = { let b = s.body(plate).unwrap(); b.face_names.iter().find(|n| !n.starts_with(&format!("{}:", plate.0))).unwrap().clone() };
    let f = analyse(&mut e, &s, &Ask { faces: vec![(plate, hole)], lines: (4, 3), line_teeth: 20, ..Default::default() });
    let ks: Vec<f64> = f.lines.iter().map(|l| l[7].1.length()).collect();
    assert_eq!((ks.iter().filter(|k| **k < 1e-9).count(), ks.iter().filter(|k| (**k - 0.2).abs() < 1e-9).count()), (4, 3), "{ks:?}");

    // inside radii: the hole's 5 and the pocket's 3; sharp round the pocket's floor, eight edges
    let f = analyse(&mut e, &s, &Ask { inside: true, ..Default::default() });
    assert!(f.notes.is_empty(), "{:?}", f.notes);
    let of = |b: BodyId| f.inside.iter().find(|i| i.body == b).unwrap();
    assert!((of(plate).tightest.unwrap() - 5.0).abs() < 1e-6 && of(plate).sharp.is_empty(), "{:?}", of(plate).sharp);
    assert!((of(block).tightest.unwrap() - 3.0).abs() < 1e-6 && of(block).sharp.len() == 8, "{:?}", of(block).sharp);
    let m = &s.body(block).unwrap().mesh;
    for i in &of(block).sharp {
        assert!(m.edges[*i].1.iter().all(|p| (p[2] - 4.0).abs() < 1e-4));
    }
    let mut round = 0;
    for (i, k) in of(block).corners.iter().enumerate() {
        let n = s.body(block).unwrap().face_names[m.tri_face[i / 3] as usize].clone();
        assert!(*k < 1e-6 || (*k - 1.0 / 3.0).abs() < 1e-6, "{n} {k}");
        round += usize::from(*k > 0.1);
    }
    assert!(round > 0 && round < m.indices.len());
}

/// Reach past another body, under its own overhang, on walls, round a ball and on a surface.
#[test]
fn reach_tells_what_is_covered() {
    use construct_io::analysis::reach;
    use glam::DVec3;
    let mut doc = Document::new("reach");
    let mut h = History::new();
    let mut add = |doc: &mut Document, kind: FeatureKind| BodyId(h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0);
    let prim = |kind, at: [&str; 3]| FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let bx = |x: &str, y: &str, z: &str| PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() };
    let floor = add(&mut doc, prim(bx("20", "20", "2"), ["0", "0", "0"]));
    let over = add(&mut doc, prim(bx("10", "10", "5"), ["3", "4", "10"]));
    let ball = add(&mut doc, prim(PrimitiveKind::Sphere { radius: "10".into() }, ["60", "10", "0"]));
    // a plate with two open holes, and a pin standing on its own
    let plate = add(&mut doc, prim(bx("30", "20", "12"), ["0", "100", "0"]));
    for (r, x) in [("5", "8"), ("3.3", "22")] {
        add(&mut doc, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: r.into(), height: "14".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x, "110", "-1"].map(String::from), op: BodyOp::Cut, targets: vec![plate] });
    }
    let flare = add(&mut doc, prim(bx("20", "20", "10"), ["0", "150", "0"]));
    add(&mut doc, FeatureKind::Primitive { kind: PrimitiveKind::Cone { r1: "5.7".into(), r2: "5".into(), height: "14".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["10", "160", "-2"].map(String::from), op: BodyOp::Cut, targets: vec![flare] });
    let pin = add(&mut doc, prim(PrimitiveKind::Cylinder { radius: "4".into(), height: "15".into() }, ["60", "110", "0"]));
    let sheet = add(&mut doc, FeatureKind::SurfacePrimitive { kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "8".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["90", "10", "0"].map(String::from) });
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let face = |r: &[construct_io::analysis::Reach], b: BodyId, n: &str| {
        let i = s.body(b).unwrap().face_names.iter().position(|f| f.ends_with(n)).unwrap();
        r.iter().find(|x| x.body == b).unwrap().faces[i]
    };
    let near = |(whole, got): (f64, f64), w: f64, g: f64, slack: f64| assert!((whole - w).abs() < w * 1e-2 + 1e-9 && (got - g).abs() <= slack, "{whole} {got}, not {w} {g}");
    let up = reach(&mut e, &s, DVec3::Z).unwrap();
    // the block stands over 100 of the floor's 400
    near(face(&up, floor, ":+z"), 400.0, 300.0, 4.0);
    near(face(&up, floor, ":-z"), 400.0, 0.0, 0.0);
    near(face(&up, over, ":+z"), 100.0, 100.0, 1e-6);
    near(face(&up, over, ":-z"), 100.0, 0.0, 0.0);
    for w in [":+x", ":-x", ":+y", ":-y"] {
        near(face(&up, floor, w), 40.0, 40.0, 1e-6);
        near(face(&up, over, w), 50.0, 50.0, 1e-6);
    }
    // round walls stand clear from either end, though their facets do not meet the rims'
    for (b, want) in [(plate, vec![2.0 * PI * 5.0 * 12.0, 2.0 * PI * 3.3 * 12.0]), (pin, vec![2.0 * PI * 4.0 * 15.0])] {
        for d in [DVec3::Z, -DVec3::Z] {
            let r = reach(&mut e, &s, d).unwrap();
            let r = r.iter().find(|x| x.body == b).unwrap();
            let round: Vec<(f64, f64)> = r.faces.iter().zip(&s.body(b).unwrap().face_names).filter(|(_, n)| n.ends_with(":side")).map(|(f, _)| *f).collect();
            assert_eq!(round.len(), want.len());
            for f in round {
                assert!(want.iter().any(|w| (f.0 - w).abs() < w * 0.01) && (f.0 - f.1).abs() < 1e-9, "{f:?} {want:?}");
            }
        }
    }
    for (d, open) in [(DVec3::Z, 0.0), (-DVec3::Z, 1.0)] {
        let r = reach(&mut e, &s, d).unwrap();
        let r = r.iter().find(|x| x.body == flare).unwrap();
        let wall = r.faces.iter().zip(&s.body(flare).unwrap().face_names).find(|(_, n)| !n.starts_with(&format!("{}:", flare.0))).unwrap().0;
        // the frustum's side: pi (r + R) times its slant height, between z 0 and 10
        let want = PI * (5.6 + 5.1) * (100.0f64 + 0.25).sqrt();
        assert!((wall.0 - want).abs() < want * 0.01 && (wall.1 - wall.0 * open).abs() < 1e-9, "{d} {wall:?} {want}");
    }
    let b = up.iter().find(|r| r.body == ball).unwrap();
    let (whole, got) = b.faces.iter().fold((0.0, 0.0), |a, f| (a.0 + f.0, a.1 + f.1));
    assert!((got / whole - 0.5).abs() < 0.02, "{got} of {whole}");
    // the pieces make up the whole body again
    let own: f64 = b.pieces.iter().map(|p| p.at).map(|t| (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0).sum();
    assert!((own - whole).abs() < 1e-6);
    let t = up.iter().find(|r| r.body == sheet).unwrap().faces[0];
    near(t, 80.0 * PI, t.0, 1e-9);
    // from below the floor hides the block's underside
    let down = reach(&mut e, &s, -DVec3::Z).unwrap();
    near(face(&down, over, ":-z"), 100.0, 0.0, 1e-9);
    near(face(&down, floor, ":-z"), 400.0, 400.0, 1e-6);
    // from the side each wall is clear, and the tube's far half is behind its near one
    let side = reach(&mut e, &s, DVec3::X).unwrap();
    near(face(&side, over, ":-x"), 50.0, 0.0, 0.0);
    let t = side.iter().find(|r| r.body == sheet).unwrap().faces[0];
    assert!((t.1 / t.0 - 0.5).abs() < 0.03, "{t:?}");
    assert!(reach(&mut e, &s, DVec3::ZERO).is_err());
}

/// A design derived with its place and parameters, then brought up to date with its file.
#[test]
fn derived_designs_follow_their_files() {
    use construct_io::Source;
    use construct_model::command::{Command, History};
    use construct_model::*;
    let dir = std::env::temp_dir().join(format!("construct-derive-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (gear, host_at) = (dir.join("my gear.construct"), dir.join("host.construct"));
    let set = |d: &mut Document, n: &str, e: &str| History::new().apply(d, &Command::SetParam { name: n.into(), expr: e.into(), comment: String::new() }).map(|_| ()).unwrap();
    let mut src = Document::new("gear");
    for (n, e) in [("side", "2 cm"), ("half", "side / 2"), ("tilt", "30 deg"), ("teeth", "12"), ("area", "side * side")] {
        set(&mut src, n, e);
    }
    let bx = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "side".into(), y: "10".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] };
    History::new().apply(&mut src, &Command::AddFeature { name: None, kind: bx, index: None }).unwrap();
    construct_io::save(&src, &gear).unwrap();

    // the host has a `side` of its own, so the other is called something else
    let mut host = Document::new("host");
    set(&mut host, "side", "7");
    let mut h = History::new();
    assert!(construct_io::derive_commands(&host, &gear, vec![], &["area".into()]).is_err(), "no unit to write an area in");
    let (cmds, said) = construct_io::derive_commands(&host, &gear, vec![], &["side".into(), "half".into(), "tilt".into(), "teeth".into()]).unwrap();
    assert!(said.is_empty(), "{said:?}");
    // an inch design is told that a bare number may mean something else there
    let inches = Document { units: construct_params::LengthUnit::Inch, ..Document::new("inches") };
    let (_, said) = construct_io::derive_commands(&inches, &gear, vec![], &["side".into(), "teeth".into()]).unwrap();
    assert!(said.len() == 1 && said[0].starts_with("teeth is 12 without a unit"), "{said:?}");
    h.apply_all(&mut host, "Derive", &cmds).unwrap();
    let value = |d: &Document, n: &str| d.params.evaluate(d.units).get(n).unwrap_or_else(|| panic!("no {n}")).value;
    assert_eq!((value(&host, "side"), value(&host, "my_gear_side"), value(&host, "half"), value(&host, "teeth")), (7.0, 20.0, 10.0, 12.0));
    assert!((value(&host, "tilt") - 30f64.to_radians()).abs() < 1e-15);
    let id = host.features[0].id;
    let FeatureKind::Derive { attachment, bodies, source, params, .. } = host.features[0].kind.clone() else { panic!() };
    // a quarter turn about z, then 100 along x and twice the derived side up
    let place = Some(Placed { translate: ["100".into(), "0".into(), "2 * my_gear_side".into()], axis: OriginAxis::Z, angle: "90 deg".into() });
    h.apply(&mut host, &Command::EditFeature { id, kind: FeatureKind::Derive { attachment, bodies, source, place, params, no_bodies: false } }).unwrap();
    let middle = |d: &Document| {
        let s = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(d);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        match &s.bodies[0].kind {
            construct_model::engine::SceneBodyKind::Solid { mass: Some(m), .. } => (m.volume, m.centroid),
            _ => panic!("no solid"),
        }
    };
    let (v, c) = middle(&host);
    // the 20 x 10 x 10 block's middle (10, 5, 5) goes to (-5, 10, 5), then to (95, 10, 45)
    assert!((v - 2000.0).abs() < 1e-6 && c.distance(glam::DVec3::new(95.0, 10.0, 45.0)) < 1e-9, "{v} {c}");
    h.apply(&mut host, &Command::RenameParam { from: "half".into(), to: "mid".into() }).unwrap();
    h.apply(&mut host, &Command::RemoveParam { name: "teeth".into() }).unwrap();
    construct_io::save(&host, &host_at).unwrap();

    let state = |d: &Document| construct_io::sources(d, Some(&host_at))[0].1.clone();
    assert_eq!(state(&host), Source::Same);
    // saved again as it is, it has not changed
    construct_io::save(&src, &gear).unwrap();
    assert_eq!(state(&host), Source::Same);
    set(&mut src, "side", "30");
    History::new().apply(&mut src, &Command::RemoveParam { name: "tilt".into() }).unwrap();
    construct_io::save(&src, &gear).unwrap();
    assert_eq!(state(&host), Source::Changed);
    let before = host.clone();
    let (cmds, notes) = construct_io::update_commands(&host, Some(&host_at), None).unwrap();
    h.apply_all(&mut host, "Update", &cmds).unwrap();
    assert_eq!(state(&host), Source::Same);
    // the renamed one follows, the deleted one stays away, one without a source keeps its value
    assert_eq!((value(&host, "side"), value(&host, "my_gear_side"), value(&host, "mid")), (7.0, 30.0, 15.0));
    assert!(host.params.get("teeth").is_none() && (value(&host, "tilt") - 30f64.to_radians()).abs() < 1e-15);
    assert!(notes.iter().any(|n| n.contains("tilt keeps its last value")), "{notes:?}");
    let (v, c) = middle(&host);
    assert!((v - 3000.0).abs() < 1e-6 && c.distance(glam::DVec3::new(95.0, 15.0, 65.0)) < 1e-9, "{v} {c}");
    h.undo(&mut host);
    assert_eq!(host, before);

    // both moved to another folder: the source is found beside the host
    let there = dir.join("moved");
    std::fs::create_dir_all(&there).unwrap();
    std::fs::rename(&gear, there.join("my gear.construct")).unwrap();
    assert!(matches!(state(&host), Source::Gone(_)));
    assert!(construct_io::update_commands(&host, Some(&host_at), None).unwrap().0.is_empty());
    assert_eq!(construct_io::sources(&host, Some(&there.join("host.construct")))[0].1, Source::Changed);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Analyses stay with the design, and only such as can be shown.
#[test]
fn analyses_are_kept_with_the_design() {
    use construct_model::command::{Command, History};
    use construct_model::{AnalysisKind as K, BodyId, Document, FeatureId, SavedAnalysis};
    use glam::DVec3;
    let mut d = Document::new("a");
    assert!(!d.to_json().contains("analyses"), "nothing is written for designs without any");
    let (mut h, b) = (History::new(), BodyId(FeatureId(1), 0));
    let put = |v: &[(&str, K)]| Command::SetAnalyses { analyses: v.iter().map(|(n, k)| SavedAnalysis { name: n.to_string(), kind: k.clone() }).collect() };
    let comb = |teeth, tallest| K::CurvatureComb { edges: vec![(b, "f1:+x&f1:+z".into())], teeth, tallest };
    let iso = |lines, u, v| K::Isocurves { faces: vec![(b, "f1:+z".into())], lines, u, v, combs: true, teeth: 9, tallest: 0.1 };
    let good = [
        (" Stripes ", K::Zebra),
        ("Room", K::EnvironmentMap),
        ("Mould", K::Draft { pull: -DVec3::Z, threshold: 1.5 }),
        ("Map", K::CurvatureMap { radius: 12.0 }),
        ("Tools", K::MinimumRadius { largest: 5.0, smallest: 5.0, sharp: false }),
        ("Reach", K::Accessibility { from: DVec3::new(0.6, 0.0, 0.8) }),
        ("Comb", comb(2, 100.0)),
        ("Lines", iso(20, false, true)),
    ];
    h.apply(&mut d, &put(&good)).unwrap();
    assert_eq!((d.analyses.len(), d.analyses[0].name.as_str()), (8, "Stripes"));
    let p = std::env::temp_dir().join(format!("construct-analyses-{}.construct", std::process::id()));
    construct_io::save(&d, &p).unwrap();
    assert_eq!(construct_io::load(&p).unwrap(), d);
    std::fs::remove_file(&p).unwrap();

    let before = d.clone();
    for bad in [
        ("", K::Zebra),
        ("two\nlines", K::Zebra),
        ("d", K::Draft { pull: DVec3::new(0.6, 0.0, 0.8), threshold: 1.0 }),
        ("d", K::Draft { pull: DVec3::Z, threshold: 46.0 }),
        ("d", K::Draft { pull: DVec3::Z, threshold: f64::NAN }),
        ("m", K::CurvatureMap { radius: 0.0 }),
        ("t", K::MinimumRadius { largest: 1.0, smallest: 2.0, sharp: true }),
        ("r", K::Accessibility { from: DVec3::ZERO }),
        ("c", comb(1, 5.0)),
        ("c", comb(101, 5.0)),
        ("c", comb(5, 0.0)),
        ("c", K::CurvatureComb { edges: vec![], teeth: 5, tallest: 5.0 }),
        ("i", iso(0, true, true)),
        ("i", iso(5, false, false)),
    ] {
        assert!(h.apply(&mut d, &put(std::slice::from_ref(&bad))).is_err(), "{bad:?}");
        assert_eq!(d, before);
    }
    assert!(h.apply(&mut d, &put(&[("Same", K::Zebra), ("same ", K::EnvironmentMap)])).is_err());
    h.undo(&mut d);
    assert!(d.analyses.is_empty());
}

/// Balloons on every kind of view point at places of their part that the view shows.
/// Sizes and symbols on the model say what it measures by hand, stand on it, follow it when it
/// changes, and say so when what they stood on is gone.
#[test]
fn annotations_on_the_model_follow_it() {
    use construct_drawing::AnnotationKind;
    use construct_model::callout::{Callout, On, Says, SizeOf};
    // 40 (w) x 20 x 10, a hole of 8 through it at x 10, y 5
    let mut doc = Document::new("mbd");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "w".into(), expr: "40 mm".into(), comment: String::new() }).unwrap();
    let mut add = |doc: &mut Document, kind, origin: [&str; 3], op, targets| {
        let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: origin.map(String::from), op, targets };
        h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
    };
    let body = BodyId(add(&mut doc, PrimitiveKind::Box { x: "w".into(), y: "20".into(), z: "10".into() }, ["0", "0", "0"], BodyOp::NewBody, vec![]), 0);
    add(&mut doc, PrimitiveKind::Cylinder { radius: "4".into(), height: "30".into() }, ["10", "5", "-10"], BodyOp::Cut, vec![body]);
    let mut e = engine();
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0, "{:?}", scene.status);
    // spots made as a click makes them: the face or edge found by where it is
    let b = scene.body(body).unwrap().clone();
    let mid = |ps: &mut dyn Iterator<Item = [f32; 3]>| { let b = ps.fold(([f32::MAX; 3], [f32::MIN; 3]), |b, p| (std::array::from_fn(|i| b.0[i].min(p[i])), std::array::from_fn(|i| b.1[i].max(p[i])))); glam::DVec3::from_array(std::array::from_fn(|i| f64::from(b.0[i] + b.1[i]) / 2.0)) };
    let face = |at: [f64; 3], p: [f64; 3]| {
        let i = (0..b.face_names.len()).find(|i| mid(&mut b.mesh.indices.chunks(3).zip(&b.mesh.tri_face).filter(|t| *t.1 as usize == *i).flat_map(|t| t.0.iter().map(|k| b.mesh.positions[*k as usize]).collect::<Vec<_>>())).distance(at.into()) < 1e-3).unwrap_or_else(|| panic!("no face round {at:?}"));
        scene.spot(body, true, i, p.into(), On::Face(FaceRef { body, name: b.face_names[i].clone(), hint: None })).unwrap()
    };
    let edge = |at: [f64; 3]| {
        let i = b.mesh.edges.iter().position(|x| mid(&mut x.1.iter().copied()).distance(at.into()) < 1e-3).unwrap_or_else(|| panic!("no edge round {at:?}"));
        scene.spot(body, false, i, at.into(), On::Edge(EdgeRef { body, name: b.edge_names[i].clone(), hint: None })).unwrap()
    };
    let (left, right, top, front) = (face([0.0, 10.0, 5.0], [0.0, 5.0, 5.0]), face([40.0, 10.0, 5.0], [40.0, 15.0, 7.5]), face([20.0, 10.0, 10.0], [30.0, 10.0, 10.0]), face([20.0, 0.0, 5.0], [20.0, 0.0, 5.0]));
    let wall = b.face_names.iter().position(|n| ![&left, &right, &top, &front].iter().any(|s| matches!(&s.on, On::Face(f) if f.name == *n)) && n.contains("side")).unwrap_or_else(|| panic!("{:?}", b.face_names));
    let hole = scene.spot(body, true, wall, [10.0, 9.0, 5.0].into(), On::Face(FaceRef { body, name: b.face_names[wall].clone(), hint: None })).unwrap();
    let size = |of, on: &[&construct_model::callout::Spot]| Callout { id: 0, on: on.iter().map(|s| (*s).clone()).collect(), says: Says::Size { of, prefix: String::new(), suffix: String::new(), tolerance: None }, offset: glam::DVec3::new(0.0, 0.0, 8.0) };
    let note = |on: &construct_model::callout::Spot| Callout { id: 0, on: vec![on.clone()], says: Says::Symbol(AnnotationKind::Datum { letter: "A".into() }), offset: glam::DVec3::Z };
    let all = vec![
        size(SizeOf::Distance, &[&left, &right]),
        size(SizeOf::Distance, &[&hole, &left]),
        size(SizeOf::Distance, &[&front, &hole]),
        size(SizeOf::Diameter, &[&hole]),
        size(SizeOf::Radius, &[&hole]),
        size(SizeOf::Length, &[&edge([20.0, 0.0, 10.0])]),
        size(SizeOf::Angle, &[&left, &top]),
        note(&top),
        size(SizeOf::Diameter, &[&top]),
    ];
    h.apply(&mut doc, &Command::SetCallouts { callouts: all.clone() }).unwrap();
    let mut placed = |doc: &Document| e.recompute(doc).callouts;
    let p = placed(&doc);
    let value = |p: &Result<construct_model::callout::Placed, String>| p.as_ref().unwrap_or_else(|e| panic!("{e}")).value;
    for (i, by_hand) in [40.0, 10.0, 5.0, 8.0, 4.0, 40.0, 90.0].into_iter().enumerate() {
        assert!((value(&p[i]).unwrap() - by_hand).abs() < 1e-6, "{i}: {:?}", p[i]);
    }
    let near = |a: glam::DVec3, b: [f64; 3]| assert!(a.distance(b.into()) < 1e-4, "{a} {b:?}");
    // the width begins where the left face was clicked and runs square across
    let span = p[0].as_ref().unwrap().span.unwrap();
    (near(span[0], [0.0, 5.0, 5.0]), near(span[1], [40.0, 5.0, 5.0]));
    let d = p[7].as_ref().unwrap();
    (near(d.tips[0], [30.0, 10.0, 10.0]), near(d.out, [0.0, 0.0, 1.0]));
    assert!(d.value.is_none() && p[8].as_ref().unwrap_err().contains("not round"), "{:?}", p[8]);
    // half as wide again: the size says so, and three quarters along the top is at 45 now
    h.apply(&mut doc, &Command::SetParam { name: "w".into(), expr: "60 mm".into(), comment: String::new() }).unwrap();
    let p = placed(&doc);
    assert!((value(&p[0]).unwrap() - 60.0).abs() < 1e-6 && (value(&p[1]).unwrap() - 10.0).abs() < 1e-6);
    near(p[7].as_ref().unwrap().tips[0], [45.0, 10.0, 10.0]);
    // in a STEP file: the sizes with what they allow, a datum and a tolerance to it, in mm; and
    // said of the others why not
    let control = |on: &construct_model::callout::Spot, tolerance: &str, diameter, datum: &str| Callout { id: 0, on: vec![on.clone()], says: Says::Symbol(AnnotationKind::FeatureControl { characteristic: construct_drawing::Characteristic::Position, tolerance: tolerance.into(), diameter, condition: None, datums: vec![datum.into()] }), offset: glam::DVec3::Z };
    let mut noted = doc.clone();
    noted.callouts = all[..8].to_vec();
    noted.callouts.extend([control(&hole, "0.01", true, "A"), control(&hole, "0.01", true, "B"), control(&hole, "wide", false, "A"), Callout { says: Says::Symbol(AnnotationKind::Note { text: "DRY".into() }), ..note(&top) }]);
    if let Says::Size { tolerance, .. } = &mut noted.callouts[3].says {
        *tolerance = Some(construct_drawing::sheet::Tolerance::Fit { class: "H7".into(), figures: false });
    }
    let mut e = engine();
    let scene = e.recompute(&noted);
    let (bytes, why) = export_noted(&mut e, &scene, &noted, None, ExportFormat::Step).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let count = |what: &str| text.matches(what).count();
    assert_eq!((count("=DIMENSIONAL_SIZE("), count("=DIMENSIONAL_LOCATION("), count("=ANGULAR_LOCATION("), count("=DATUM("), count("=TOLERANCE_ZONE(")), (3, 3, 1, 1, 1));
    // 60 wide; a hole of 8 H7 is 0 to 15 thousandths over; the tolerance
    let numbers: Vec<f64> = text.split("LENGTH_MEASURE(").skip(1).filter_map(|t| t.split(')').next()?.parse().ok()).collect();
    for want in [60.0, 10.0, 5.0, 8.0, 4.0, 0.015, 0.01] {
        assert!(numbers.iter().any(|n| (n - want).abs() < 1e-9), "{want}: {numbers:?}");
    }
    assert!(why.len() == 3 && why[0].contains("annotation 10") && why[0].contains("datum B") && why[1].contains("no figure") && why[2].contains("note"), "{why:?}");
    // read into another design they are on the same faces and say the same; once, not each time
    let mut other = Document::new("read");
    let dir = tmpdir("notes");
    std::fs::write(dir.join("noted.step"), &text).unwrap();
    let mut hist = History::new();
    hist.apply_all(&mut other, "import", &import_commands(&dir.join("noted.step")).unwrap()).unwrap();
    let mut read = engine();
    let offered = read.recompute(&other).offered.unwrap();
    assert!(offered.left.is_empty(), "{:?}", offered.left);
    assert_eq!((offered.feature, offered.callouts.len()), (other.features[0].id, 9));
    hist.apply(&mut other, &Command::SetCallouts { callouts: offered.callouts.clone() }).unwrap();
    let there = read.recompute(&other);
    assert!(there.offered.is_none());
    let stand: Vec<_> = there.callouts.iter().map(|p| p.as_ref().unwrap()).collect();
    near(stand[0].out, [0.0, 0.0, 1.0]);
    let says = |c: &Callout| if let Says::Size { of, tolerance, .. } = &c.says { (*of, tolerance.clone()) } else { panic!() };
    let mut was: Vec<_> = (0..7).map(|i| (says(&all[i]).0, value(&p[i]).unwrap())).collect();
    let mut now: Vec<_> = (2..9).map(|i| (says(&offered.callouts[i]).0, stand[i].value.unwrap())).collect();
    for l in [&mut was, &mut now] {
        l.sort_by(|a, b| (a.0 as u8).cmp(&(b.0 as u8)).then(a.1.total_cmp(&b.1)));
    }
    assert!(was.len() == 7 && was.iter().zip(&now).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-6), "{was:?} {now:?}");
    assert!(offered.callouts.iter().any(|c| matches!(&c.says, Says::Size { of: SizeOf::Diameter, tolerance: Some(construct_drawing::sheet::Tolerance::Deviations { upper, lower }), .. } if (upper - 0.015).abs() < 1e-9 && lower.abs() < 1e-9)));
    assert!(matches!(&offered.callouts[1].says, Says::Symbol(AnnotationKind::FeatureControl { characteristic: construct_drawing::Characteristic::Position, tolerance, diameter: true, datums, .. }) if tolerance == "0.01" && datums[..] == ["A".to_string()]));
    // a figure the model does not have is not believed, and one in another place of the file no
    // worse for blanks and line ends
    assert!(text.contains("LENGTH_MEASURE(60"));
    let wrong = text.replacen("LENGTH_MEASURE(60", "LENGTH_MEASURE(61", 1).replace("=TOLERANCE_ZONE(", "= TOLERANCE_ZONE\n (").replace("TOLERANCE(", "TOLERANCE (");
    assert_ne!(wrong, text);
    let mut other = Document::new("wrong");
    std::fs::write(dir.join("wrong.step"), &wrong).unwrap();
    History::new().apply_all(&mut other, "import", &import_commands(&dir.join("wrong.step")).unwrap()).unwrap();
    let o = engine().recompute(&other).offered.unwrap();
    assert!(o.callouts.len() == 8 && o.left.len() == 1 && o.left[0].contains("the file says 61, the model measures 60"), "{:?}", o.left);
    assert!(o.callouts.iter().any(|c| matches!(&c.says, Says::Symbol(AnnotationKind::FeatureControl { diameter: true, .. }))));
    // a depth that has the figure of the hole's diameter is not its diameter
    let deep = text.replacen(",'diameter')", ",'thickness')", 1);
    assert_ne!(deep, text);
    let mut other = Document::new("deep");
    std::fs::write(dir.join("deep.step"), &deep).unwrap();
    History::new().apply_all(&mut other, "import", &import_commands(&dir.join("deep.step")).unwrap()).unwrap();
    let o = engine().recompute(&other).offered.unwrap();
    assert!(o.callouts.len() == 8 && o.left.len() == 1 && o.left[0].starts_with("thickness"), "{:?}", o.left);
    // words beside a size change it: (60) and 60 MAX are no plain 60; 2X only counts
    for (words, there) in [(["(", ")"], false), (["", " MAX"], false), (["2X ", ""], true)] {
        let mut d = doc.clone();
        let at = d.callouts.iter().position(|c| matches!(c.says, Says::Size { .. })).unwrap();
        if let Says::Size { prefix, suffix, .. } = &mut d.callouts[at].says {
            (*prefix, *suffix) = (words[0].into(), words[1].into());
        }
        d.callouts = vec![d.callouts[at].clone()];
        let mut e = engine();
        let s = e.recompute(&d);
        let (bytes, left) = construct_io::export_noted(&mut e, &s, &d, None, ExportFormat::Step).unwrap();
        assert_eq!(String::from_utf8(bytes).unwrap().contains("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION("), there, "{words:?}");
        assert_eq!(left.len(), 1, "{left:?}");
    }
    // where the design is in inches so are its tolerances: a hundredth is 0.254 mm
    let mut inches = noted.clone();
    inches.units = construct_params::LengthUnit::Inch;
    inches.callouts = vec![note(&top), control(&top, "0.01", false, "A")];
    let whole = e.recompute(&inches);
    let (bytes, why) = export_noted(&mut e, &whole, &inches, None, ExportFormat::Step).unwrap();
    assert!(why.is_empty() && String::from_utf8(bytes).unwrap().contains("LENGTH_MEASURE(0.254)"), "{why:?}");
    let scene = e.recompute(&noted);
    let plain = export(&mut e, &scene, None, ExportFormat::Step).unwrap();
    assert!(String::from_utf8(plain).unwrap().contains("AUTOMOTIVE_DESIGN"));
    // the hole goes: what stood on it says so, the rest stays
    let cut = doc.features[1].id;
    h.apply(&mut doc, &Command::SuppressFeature { id: cut, suppressed: true }).unwrap();
    let p = placed(&doc);
    assert!(p[3].as_ref().unwrap_err().contains("gone") && p[1].is_err() && (value(&p[0]).unwrap() - 60.0).abs() < 1e-6, "{p:?}");
    // kept with the design; one without any says nothing of them
    let numbered: Vec<Callout> = (1..).zip(&all).map(|(id, c)| Callout { id, ..c.clone() }).collect();
    assert_eq!(Document::from_json(&doc.to_json()).unwrap().callouts, numbered);
    assert!(!Document::new("x").to_json().contains("callouts"));
    // an older version, which would drop them, refuses it
    let alone = Document { callouts: doc.callouts.clone(), ..Document::new("x") };
    assert_eq!((alone.format_needed(), Document::new("x").format_needed()), (2, 1));
    // what cannot be is refused
    for bad in [size(SizeOf::Distance, &[&left]), size(SizeOf::Diameter, &[&hole, &left]), Callout { offset: glam::DVec3::NAN, ..note(&top) }, Callout { says: Says::Symbol(AnnotationKind::Holes), ..note(&top) }] {
        assert!(h.apply(&mut doc, &Command::SetCallouts { callouts: vec![bad] }).is_err());
    }
}

/// The model's annotations go on the views that show them true, saying the same, clear of
/// each other and of what is there; a second time nothing is added, and they follow the design.
#[test]
fn annotations_of_the_model_go_on_a_sheet() {
    use construct_drawing::{AnnotationKind, Item, Tolerance, ViewKind};
    use construct_model::callout::{Callout, On, Says, SizeOf, Spot};
    use construct_model::drawing::{DimKind, Drawing};
    // 40 (w) x 20 x 10 with a hole of 8 through it
    let mut doc = Document::new("mbd");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "w".into(), expr: "40 mm".into(), comment: String::new() }).unwrap();
    let mut add = |doc: &mut Document, kind, origin: [&str; 3], op, targets| {
        let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: origin.map(String::from), op, targets };
        h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
    };
    let body = BodyId(add(&mut doc, PrimitiveKind::Box { x: "w".into(), y: "20".into(), z: "10".into() }, ["0", "0", "0"], BodyOp::NewBody, vec![]), 0);
    add(&mut doc, PrimitiveKind::Cylinder { radius: "4".into(), height: "30".into() }, ["10", "5", "-10"], BodyOp::Cut, vec![body]);
    let mut e = engine();
    let scene = e.recompute(&doc);
    let b = scene.body(body).unwrap().clone();
    let mid = |ps: Vec<[f32; 3]>| { let b = ps.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |b, p| (std::array::from_fn(|i| b.0[i].min(p[i])), std::array::from_fn(|i| b.1[i].max(p[i])))); glam::DVec3::from_array(std::array::from_fn(|i| f64::from(b.0[i] + b.1[i]) / 2.0)) };
    let mids: Vec<glam::DVec3> = (0..b.face_names.len()).map(|i| mid(b.mesh.indices.chunks(3).zip(&b.mesh.tri_face).filter(|t| *t.1 as usize == i).flat_map(|t| t.0.iter().map(|k| b.mesh.positions[*k as usize]).collect::<Vec<_>>()).collect())).collect();
    let face = |at: [f64; 3]| {
        let i = mids.iter().position(|m| m.distance(at.into()) < 0.05).unwrap_or_else(|| panic!("{at:?}: {mids:?}"));
        Spot { on: On::Face(FaceRef { body, name: b.face_names[i].clone(), hint: None }), at: glam::DVec3::splat(0.5) }
    };
    let edge = |at: [f64; 3]| {
        let i = b.mesh.edges.iter().position(|x| mid(x.1.clone()).distance(at.into()) < 1e-3).unwrap();
        Spot { on: On::Edge(EdgeRef { body, name: b.edge_names[i].clone(), hint: None }), at: glam::DVec3::splat(0.5) }
    };
    let (left, right, top, back, hole) = (face([0.0, 10.0, 5.0]), face([40.0, 10.0, 5.0]), face([20.0, 10.0, 10.0]), face([20.0, 20.0, 5.0]), face([10.0, 5.0, 5.0]));
    let size = |of, on: &[&Spot], tolerance| Callout { id: 0, on: on.iter().map(|s| (*s).clone()).collect(), says: Says::Size { of, prefix: String::new(), suffix: String::new(), tolerance }, offset: glam::DVec3::Z };
    let symbol = |on: &Spot, k| Callout { id: 0, on: vec![on.clone()], says: Says::Symbol(k), offset: glam::DVec3::Z };
    let callouts = vec![
        size(SizeOf::Distance, &[&left, &right], Some(Tolerance::Equal(0.1))),
        size(SizeOf::Distance, &[&hole, &back], None),
        size(SizeOf::Diameter, &[&hole], Some(Tolerance::Fit { class: "H7".into(), figures: false })),
        size(SizeOf::Length, &[&edge([0.0, 0.0, 5.0])], None),
        size(SizeOf::Angle, &[&left, &top], None),
        symbol(&top, AnnotationKind::Datum { letter: "A".into() }),
        symbol(&hole, AnnotationKind::Note { text: "REAM".into() }),
        // flat: it has no diameter
        size(SizeOf::Diameter, &[&top], None),
    ];
    h.apply(&mut doc, &Command::SetCallouts { callouts }).unwrap();
    let scene = e.recompute(&doc);
    let mut d = Drawing::new("Sheet", "Part");
    let sheet = |e: &mut Engine, scene: &construct_model::engine::Scene, doc: &Document, d: &Drawing| {
        let x = construct_io::drawing::draw(e, scene, doc, d, &mut construct_io::drawing::Cache::new()).unwrap();
        let (page, faults) = x.page(d).unwrap();
        assert!(faults.is_empty(), "{faults:?}");
        (x, page)
    };
    let (x, page) = sheet(&mut e, &scene, &doc, &d);
    let before = page.items.len();
    // those of a named view alone: the width, the datum and one that cannot be put; then the rest
    let mut some = d.clone();
    let t = x.take_some(&mut some, &page, Some(&[1, 6, 8]));
    assert_eq!((t.dims, t.notes, t.there, t.left.iter().map(|l| l.0).collect::<Vec<_>>()), (1, 1, 0, vec![7]), "{t:?}");
    assert!(matches!(&some.notes[0].kind, AnnotationKind::Datum { letter } if letter == "A"));
    let with = sheet(&mut e, &scene, &doc, &some).1;
    let t = x.take_some(&mut some, &with, None);
    assert_eq!((t.dims, t.notes, t.there), (4, 1, 2), "{t:?}");
    assert_eq!(x.take_some(&mut d.clone(), &page, Some(&[])), Default::default());
    let t = x.take(&mut d, &page);
    assert_eq!((t.dims, t.notes, t.there, t.left.len()), (5, 2, 0, 1), "{t:?}");
    assert!(t.left[0].0 == 7 && t.left[0].1.contains("not round"), "{t:?}");
    // where each is seen true: 40 across the front, 15 up the top view, the hole round from
    // above, the edge of 10 upright and the corner in front, the top as a line
    assert_eq!(d.dims.iter().map(|x| x.view).collect::<Vec<_>>(), [ViewKind::Front, ViewKind::Top, ViewKind::Top, ViewKind::Front, ViewKind::Front]);
    assert!(matches!(d.dims[2].kind, DimKind::Round { diameter: true, .. }) && matches!(d.dims[4].kind, DimKind::Angle { .. }));
    assert_eq!(d.notes.iter().map(|x| x.at.view()).collect::<Vec<_>>(), [Some(ViewKind::Front), Some(ViewKind::Top)]);
    let (x, page) = sheet(&mut e, &scene, &doc, &d);
    let texts = |p: &construct_drawing::Page| p.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None }).collect::<Vec<_>>();
    let all = texts(&page);
    for want in ["40 ±0.1", "15", "Ø8 H7", "10", "90°", "A", "REAM"] {
        assert!(all.iter().any(|t| t == want), "{want}: {all:?}");
    }
    assert!(page.items.len() > before);
    // none over another, nor over a view
    let boxes: Vec<_> = page.dims.iter().chain(&page.marks).map(|b| (b.centre - b.half, b.centre + b.half)).collect();
    let over = |a: &(glam::DVec2, glam::DVec2), b: &(glam::DVec2, glam::DVec2)| a.0.cmplt(b.1).all() && b.0.cmplt(a.1).all();
    for (i, a) in boxes.iter().enumerate() {
        assert!(boxes[i + 1..].iter().all(|b| !over(a, b)), "{boxes:?}");
        assert!(page.views.iter().all(|v| !over(a, &(v.at, v.at + v.size))), "{i}: {a:?}");
    }
    // once more: they are there
    let was = d.clone();
    let t = x.take(&mut d, &page);
    assert_eq!((t.dims, t.notes, t.there, t.left.len()), (0, 0, 7, 1));
    assert_eq!(d, was);
    // the design grows: they say so
    h.apply(&mut doc, &Command::SetParam { name: "w".into(), expr: "60 mm".into(), comment: String::new() }).unwrap();
    let scene = e.recompute(&doc);
    let (_, page) = sheet(&mut e, &scene, &doc, &d);
    assert!(texts(&page).iter().any(|t| t == "60 ±0.1"));
    // no view from above: the hole and what is measured to it are not true anywhere
    let mut d = Drawing::new("Sheet", "Part");
    d.spec.omit = vec![ViewKind::Top];
    let (x, page) = sheet(&mut e, &scene, &doc, &d);
    let t = x.take(&mut d, &page);
    assert!(t.left.iter().any(|l| l.0 == 2 && l.1.contains("no view")), "{t:?}");
    assert!(d.dims.iter().all(|x| x.view != ViewKind::Top));
}

/// A parts list on sheets of its own: every row once, going on from sheet to sheet, also when
/// one before it changes, and the balloons left where the parts are.
#[test]
fn a_parts_list_goes_on_over_sheets_of_its_own() {
    use construct_drawing::{Item, SheetSize, ViewKind as V};
    use construct_model::drawing::{Drawing, ListOn};
    let mut doc = Document::new("many");
    let mut h = History::new();
    for i in 0..30 {
        let kind = PrimitiveKind::Box { x: format!("{}", 5 + i), y: "10".into(), z: "10".into() };
        h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: [format!("{}", i * 50), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] }, index: None }).unwrap();
    }
    let mut e = engine();
    let scene = e.recompute(&doc);
    let mut main = Drawing::new("Sheet 1", "many");
    assert!(!serde_json::to_string(&main).unwrap().contains("\"list\""), "nothing is written for a list beside the views");
    (main.parts_list, main.list, main.balloon_views) = (true, ListOn::Elsewhere, vec![V::Top]);
    main.spec.sheet = SheetSize::A2;
    let alone = |name: &str| {
        let mut d = Drawing::new(name, "many");
        (d.parts_list, d.list, d.spec.sheet) = (true, ListOn::Alone, SheetSize::A4);
        d
    };
    let mut all = vec![main, alone("Parts list"), alone("Parts list 2")];
    let mut draw = |all: &[Drawing], i: usize| {
        let w = construct_io::drawing::draw(&mut e, &scene, &doc, &all[i], &mut Default::default()).unwrap();
        assert_eq!(w.parts.len(), 30);
        (w.rows(&all[i].spec, &all[..i]), w.page_after(&all[i], &all[..i]))
    };
    let items = |p: &construct_drawing::Page| {
        // the first column: the figures right under its heading
        let head = p.items.iter().find_map(|i| if let Item::Text { at, text, .. } = i { (text == "ITEM").then_some(at.x) } else { None });
        let mut n: Vec<u32> = p.items.iter().filter_map(|i| if let Item::Text { at, text, .. } = i { (Some(at.x) == head).then(|| text.parse().ok())? } else { None }).collect();
        n.sort();
        n
    };
    // 25 rows on an A4 sheet, and the others on the next
    let (rows, page) = draw(&all, 1);
    assert_eq!((rows, items(&page.unwrap().0)), (0..25, (1..=25).collect::<Vec<_>>()));
    let (rows, page) = draw(&all, 2);
    assert_eq!((rows, items(&page.unwrap().0)), (25..30, (26..=30).collect::<Vec<_>>()));
    // the sheet with the views has no list, but the balloons
    let page = draw(&all, 0).1.unwrap().0;
    assert!(items(&page).is_empty() && page.views.len() == 4 && page.balloons.len() == 30, "{}", page.balloons.len());
    // the first upright: 39 rows, all of them, and nothing for the second
    all[1].spec.portrait = true;
    assert_eq!(items(&draw(&all, 1).1.unwrap().0).len(), 30);
    let (rows, page) = draw(&all, 2);
    assert!(rows.is_empty() && page.unwrap_err().contains("nothing in the parts list"));
    // kept with the design
    h.apply(&mut doc, &Command::SetDrawings { drawings: all.clone() }).unwrap();
    assert_eq!(Document::from_json(&doc.to_json()).unwrap().drawings, all);
}

/// A view from a named view's direction on a sheet: its size by hand from several sides, its
/// place and its name, what it does not take, and a part that only it shows.
#[test]
fn a_drawing_shows_the_part_from_a_named_view() {
    use construct_drawing::{sheet::DetailDef, DimDir, Item, Pen, ViewKind as V};
    use construct_model::drawing::{DimKind, Drawing, DrawingDim};
    let mut doc = Document::new("named");
    let mut h = History::new();
    let mut add = |x: &str, y: &str, z: &str, at: [&str; 3]| BodyId(h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind: PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] }, index: None }).unwrap().feature.unwrap(), 0);
    let block = add("40", "20", "10", ["0", "0", "0"]);
    let mut e = engine();
    let scene = e.recompute(&doc);
    let mut d = Drawing::new("Sheet 1", "named");
    assert!(!serde_json::to_string(&d).unwrap().contains("\"named\":["), "nothing is written for a sheet without");
    let size = |e: &mut construct_model::engine::Engine, scene: &construct_model::engine::Scene, doc: &Document, azimuth: f64, elevation: f64| {
        let mut d = Drawing::new("Sheet 1", "named");
        let k = d.spec.add_named("a", azimuth, elevation).unwrap();
        let w = construct_io::drawing::draw(e, scene, doc, &d, &mut Default::default()).unwrap();
        w.views.iter().find(|v| v.kind == k).unwrap().curves.iter().flat_map(|c| &c.points).fold([f64::MAX, f64::MIN, f64::MAX, f64::MIN], |m, p| [m[0].min(p.x), m[1].max(p.x), m[2].min(p.y), m[3].max(p.y)])
    };
    let (sin, cos) = 30f64.to_radians().sin_cos();
    for (az, el, want) in [
        // from the front, behind, the right, above and below
        (-90.0, 0.0, [0.0, 40.0, 0.0, 10.0]),
        (90.0, 0.0, [-40.0, 0.0, 0.0, 10.0]),
        (0.0, 0.0, [0.0, 20.0, 0.0, 10.0]),
        (-90.0, 90.0, [0.0, 40.0, 0.0, 20.0]),
        (-90.0, -90.0, [0.0, 40.0, -20.0, 0.0]),
        // from the front and 30 degrees up: the top shows half its depth over the front
        (-90.0, 30.0, [0.0, 40.0, 0.0, 10.0 * cos + 20.0 * sin]),
    ] {
        let got = size(&mut e, &scene, &doc, az, el);
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5), "{az} {el}: {got:?} for {want:?}");
    }
    // a small block behind it, which none of the standard views shows but the one from above
    let mut add = |x: &str, y: &str, z: &str, at: [&str; 3]| BodyId(h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind: PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] }, index: None }).unwrap().feature.unwrap(), 0);
    let small = add("8", "4", "6", ["16", "30", "0"]);
    let scene = e.recompute(&doc);
    let k = d.spec.add_named(" From behind ", 90.0, 20.0).unwrap();
    let other = d.spec.add_named("Corner", -30.0, 25.0).unwrap();
    d.spec.details = vec![DetailDef { name: 'B', of: k, at: [-20.0, 5.0], radius: 4.0, factor: 2.0 }];
    d.parts_list = true;
    d.balloon_views = vec![V::Front, k];
    let w = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut Default::default()).unwrap();
    let on = |v: V| w.balloons.iter().zip(&w.ballooned).filter(|x| x.0.view == v).flat_map(|x| x.1.clone()).collect::<Vec<_>>();
    assert_eq!((on(V::Front), on(k)), (vec![block], vec![block, small]));
    // lengths are not taken in it
    let edge = w.edges.iter().position(|x| x.straight() && x.body == block && x.ends().iter().all(|p| p.y == 20.0 && p.z == 10.0)).unwrap();
    let (a, b) = (w.end_ref(edge, false), w.end_ref(edge, true));
    let dim = |view| DrawingDim { view, kind: DimKind::Linear { a: a.clone(), b: b.clone(), dir: DimDir::Horizontal, jog: false }, offset: [0.0, 12.0], prefix: String::new(), suffix: String::new(), tolerance: None };
    d.dims = vec![dim(V::Top), dim(k)];
    let (page, faults) = w.page(&d).unwrap();
    assert!(page.dims.len() == 1 && faults.len() == 1 && faults[0].1.contains("not true"), "{faults:?}");
    // every view is on the sheet and beside the others, with its name
    let size = d.spec.size();
    for (i, v) in page.views.iter().enumerate() {
        assert!(v.at.min_element() > 0.0 && (v.at + v.size).cmplt(size).all(), "{:?} at {}", v.kind, v.at);
        for o in &page.views[i + 1..] {
            assert!((v.at + v.size).cmple(o.at).any() || (o.at + o.size).cmple(v.at).any(), "{:?} on {:?}", v.kind, o.kind);
        }
    }
    let texts: Vec<&str> = page.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect();
    assert!(["FROM BEHIND", "CORNER"].iter().all(|t| texts.contains(t)) && texts.iter().any(|t| t.starts_with("DETAIL B")), "{texts:?}");
    // hidden lines are for the front, top and right views
    let v = *page.views.iter().find(|v| v.kind == other).unwrap();
    let inside = |p: &glam::DVec2| p.cmpge(v.at - 0.1).all() && p.cmple(v.at + v.size + 0.1).all();
    let pens = |pen: Pen| page.items.iter().filter(|i| matches!(i, Item::Line { pts, pen: q } if *q == pen && pts.iter().all(inside))).count();
    assert!(pens(Pen::Visible) > 9 && pens(Pen::Hidden) == 0);
    // kept with the design, and checked
    let set = |h: &mut History, doc: &mut Document, d: &Drawing| h.apply(doc, &Command::SetDrawings { drawings: vec![d.clone()] });
    set(&mut h, &mut doc, &d).unwrap();
    assert_eq!(Document::from_json(&doc.to_json()).unwrap().drawings, vec![d.clone()]);
    for (bad, why) in [
        (Box::new(|d: &mut Drawing| d.spec.named[1].id = 1) as Box<dyn Fn(&mut Drawing)>, "the number 1"),
        (Box::new(|d| d.spec.named[1].title = " ".into()), "a name"),
        (Box::new(|d| d.spec.named[1].elevation = f64::NAN), "height"),
        (Box::new(|d| drop(d.spec.named.remove(0))), "detail B"),
    ] {
        let mut x = d.clone();
        bad(&mut x);
        let e = set(&mut h, &mut doc, &x).unwrap_err().to_string();
        assert!(e.contains(why), "{e} without {why}");
    }
}

#[test]
fn balloons_point_at_what_a_view_shows() {
    use construct_drawing::sheet::{Along, Break, DetailDef, SectionDef};
    use construct_drawing::ViewKind as V;
    use construct_model::drawing::{BalloonPlace, Drawing};
    use glam::{DVec2, DVec3};
    let mut doc = Document::new("set");
    let mut h = History::new();
    let mut add = |kind: PrimitiveKind, at: [&str; 3], op, targets| BodyId(h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets }, index: None }).unwrap().feature.unwrap(), 0);
    let bx = |x: &str, y: &str, z: &str| PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() };
    let cy = |r: &str, h: &str| PrimitiveKind::Cylinder { radius: r.into(), height: h.into() };
    // a ring, whose middle is in its hole; a block in front of a taller one; a small block
    // shut up in a box with walls 4 thick
    let ring = add(cy("20", "5"), ["0", "0", "0"], BodyOp::NewBody, vec![]);
    add(cy("15", "9"), ["0", "0", "-2"], BodyOp::Cut, vec![ring]);
    let low = add(bx("20", "10", "10"), ["40", "-30", "0"], BodyOp::NewBody, vec![]);
    let tall = add(bx("20", "10", "30"), ["40", "0", "0"], BodyOp::NewBody, vec![]);
    let case = add(bx("24", "24", "24"), ["80", "0", "0"], BodyOp::NewBody, vec![]);
    add(bx("16", "16", "16"), ["84", "4", "4"], BodyOp::Cut, vec![case]);
    let core = add(bx("8", "8", "8"), ["88", "8", "8"], BodyOp::NewBody, vec![]);
    let mut e = engine();
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0);
    let mut d = Drawing::new("Sheet 1", "set");
    assert!(!serde_json::to_string(&d).unwrap().contains("balloon_views"), "nothing is written for the usual view");
    d.parts_list = true;
    let line = |y: f64| SectionDef { name: 'A', of: V::Top, line: [[-30.0, y], [120.0, y]], flip: true, half: false, uncut: false, steps: vec![], bend: None };
    d.spec.sections = vec![line(12.0)];
    d.spec.details = vec![DetailDef { name: 'B', of: V::Front, at: [50.0, 5.0], radius: 4.0, factor: 2.0 }];
    d.balloon_views = vec![V::Front, V::Top, V::Iso, V::Section('A'), V::Detail('B'), V::Section('Q'), V::Front];
    let mut cache = Default::default();
    let w = construct_io::drawing::draw(&mut e, &scene, &doc, &d, &mut cache).unwrap();
    let at = |w: &construct_io::drawing::Drawn, v: V, b: BodyId| {
        let all: Vec<DVec3> = w.balloons.iter().zip(&w.ballooned).filter(|x| x.0.view == v && x.1.contains(&b)).map(|x| x.0.at).collect();
        assert!(all.len() < 2, "two balloons for one part in {v:?}");
        all.first().copied()
    };
    // on the ring's top face, between its two rims, in the top view; its middle is empty
    let p = at(&w, V::Top, ring).unwrap();
    assert!((p.z - 5.0).abs() < 1e-3 && (15.0..20.0).contains(&p.truncate().length()), "{p}");
    // in front the low block hides the lower third of the tall one, and is itself pointed at
    let p = at(&w, V::Front, tall).unwrap();
    assert!((p.y - 0.0).abs() < 1e-3 && p.z > 10.0 && p.z < 30.0 && p.x > 40.0 && p.x < 60.0, "{p}");
    let p = at(&w, V::Front, low).unwrap();
    assert!((p.y + 30.0).abs() < 1e-3 && p.distance(DVec3::new(50.0, -30.0, 5.0)) < 1.0, "{p}");
    // the core shows only where the section opens the case
    for v in [V::Front, V::Top, V::Iso, V::Detail('B')] {
        assert!(at(&w, v, core).is_none(), "{v:?}");
    }
    let p = at(&w, V::Section('A'), core).unwrap();
    assert!((88.0..96.0).contains(&p.x) && (8.0..16.0).contains(&p.z), "{p}");
    assert!(w.unseen.is_empty());
    // the section looks along +y from y = 12: the low block and most of the ring are gone
    let ax = construct_drawing::sheet::axes(&d.spec, V::Section('A')).unwrap();
    assert!(ax.eye.distance(-DVec3::Y) < 1e-12, "{}", ax.eye);
    assert!(at(&w, V::Section('A'), low).is_none());
    assert!(at(&w, V::Section('A'), ring).is_some_and(|p| p.y > 12.0 - 1e-3));
    // the detail shows the low block alone, inside its circle
    let p = at(&w, V::Detail('B'), low).unwrap();
    assert!(DVec2::new(p.x, p.z).distance(DVec2::new(50.0, 5.0)) < 4.0);
    assert_eq!(w.balloons.iter().filter(|b| b.view == V::Detail('B')).count(), 1);
    assert_eq!(w.balloons.iter().map(|b| b.id).collect::<Vec<_>>(), (0..w.balloons.len()).collect::<Vec<_>>());

    // without the section the core has no balloon and that is told
    let mut plain = d.clone();
    plain.balloon_views = vec![V::Front];
    let p = construct_io::drawing::draw(&mut e, &scene, &doc, &plain, &mut cache).unwrap();
    let item = construct_io::bom(&scene, &doc).iter().find(|r| r.bodies == [core]).unwrap().item;
    assert_eq!(p.unseen, [item]);
    // a break that leaves the middle of the tall block out is not pointed into
    plain.spec.breaks = vec![Break { along: Along::Z, from: 12.0, to: 28.0 }];
    let p = construct_io::drawing::draw(&mut e, &scene, &doc, &plain, &mut cache).unwrap();
    let z = at(&p, V::Front, tall).unwrap().z;
    assert!((10.0..=12.0).contains(&z) || z >= 28.0, "{z}");
    // pulled apart, the isometric view points at where the parts went
    let mut apart = d.clone();
    apart.spec.explode = 1.0;
    let x = construct_io::drawing::draw(&mut e, &scene, &doc, &apart, &mut cache).unwrap();
    let off = construct_io::explode_offsets(&scene, Some(&doc), 1.0)[&low];
    let (p, q) = (at(&x, V::Iso, low).unwrap(), DVec3::new(50.0, -25.0, 5.0) + off);
    assert!((p - q).abs().cmple(DVec3::new(10.0, 5.0, 5.0) + 1e-3).all() && at(&x, V::Front, low) == at(&w, V::Front, low), "{p} {q}");

    // moved in one view and left out of another, by itself in the rest
    d.balloons = vec![BalloonPlace { view: V::Front, body: low, offset: Some([-25.0, 30.0]) }, BalloonPlace { view: V::Top, body: low, offset: None }];
    let page = w.page(&d).unwrap().0;
    let of = |v: V| {
        let i = w.balloons.iter().zip(&w.ballooned).position(|x| x.0.view == v && x.1.contains(&low)).unwrap();
        page.balloons.iter().find(|b| b.id == i).map(|b| b.centre - b.anchor)
    };
    assert!(of(V::Front).unwrap().distance(DVec2::new(-25.0, 30.0)) < 1e-9 && of(V::Top).is_none() && of(V::Iso).is_some());
    h.apply(&mut doc, &Command::SetDrawings { drawings: vec![d.clone()] }).unwrap();
    let p = tmpdir("balloon-views").join("b.construct");
    save(&doc, &p).unwrap();
    assert_eq!(load(&p).unwrap(), doc);
    // as written before other views had balloons
    let mut old = serde_json::to_value(Drawing::new("S", "T")).unwrap();
    old["balloons"] = serde_json::json!([[[3, 0], [40.0, -25.0]]]);
    let old: Drawing = serde_json::from_value(old).unwrap();
    assert_eq!(old.balloons, [BalloonPlace { view: V::Iso, body: BodyId(FeatureId(3), 0), offset: Some([40.0, -25.0]) }]);
    assert_eq!(old.balloon_views, [V::Iso]);
}

/// Own weight, sliding supports and forces at a distance, from the document to the answer.
#[test]
fn studies_take_weight_sliding_supports_and_far_forces() {
    let mut doc = Document::new("bar");
    let mut h = History::new();
    let kind = FeatureKind::Primitive {
        kind: PrimitiveKind::Box { x: "100".into(), y: "10".into(), z: "10".into() },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: ["0".into(), "0".into(), "0".into()],
        op: BodyOp::NewBody,
        targets: vec![],
    };
    let f = h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let body = BodyId(f, 0);
    let face = |n: &str| vec![FaceRef { body, name: format!("{f}:{n}"), hint: None }];
    let slide = |n: &str, hold| construct_model::SlidingFaces { faces: face(n), hold };
    let three = |x: &str, y: &str, z: &str| [x.to_string(), y.to_string(), z.to_string()];
    // hung by its left end, which may grow thinner: gravity along x, held at two sides
    let hang = StressStudy {
        name: "hang".into(),
        body,
        cell: "2.5 mm".into(),
        material: "Steel".into(),
        fixed: vec![],
        sliding: vec![slide("-x", [true, false, false]), slide("-y", [false, true, false]), slide("-z", [false, false, true])],
        loads: vec![StudyLoad::Gravity { acceleration: three("9.80665", "0", "0") }],
        delta_t: String::new(),
        thermal: None,
        elements: Default::default(),
        beyond: Default::default(), event: None,
    };
    let mut off = hang.clone();
    off.name = "arm".into();
    (off.fixed, off.sliding) = (face("-x"), vec![]);
    off.loads = vec![StudyLoad::Remote { faces: face("+x"), force: three("0", "0", "-50"), at: three("160 mm", "5 mm", "5 mm") }];
    h.apply(&mut doc, &Command::SetStudies { studies: vec![hang.clone(), off.clone()] }).unwrap();
    let d = tmpdir("loads");
    let p = d.join("s.construct");
    construct_io::save(&doc, &p).unwrap();
    assert_eq!(construct_io::load(&p).unwrap(), doc);
    let scene = engine().recompute(&doc);
    // ρ g L² / 2E, the stress falling from ρ g L to nothing
    let r = construct_io::stress(&scene, &doc, &hang).unwrap();
    let w = 7.85e-6 * 9.80665 * 100.0;
    let want = w * 100.0 / (2.0 * 200_000.0);
    assert!((r.max_displacement / want - 1.0).abs() < 0.01, "{} {want}", r.max_displacement);
    assert!((r.max_von_mises / w - 1.0).abs() < 0.03, "{} {w}", r.max_von_mises);
    // the far force bends the bar as itself and 60 mm of turning at its end
    let r = construct_io::stress(&scene, &doc, &off).unwrap();
    let ei = 200_000.0 * 1e4 / 12.0;
    let want = 50.0 * 1e6 / (3.0 * ei) + 50.0 * 60.0 * 1e4 / (2.0 * ei);
    assert!((r.max_displacement / want - 1.0).abs() < 0.03, "{} {want}", r.max_displacement);
    // held only along x the rest is free, and it says so
    let mut loose = hang.clone();
    loose.sliding.truncate(1);
    let e = construct_io::stress(&scene, &doc, &loose).unwrap_err();
    assert!(e.contains("slide along") && e.contains("turn about"), "{e}");
    loose.sliding.clear();
    assert!(construct_io::stress(&scene, &doc, &loose).is_err());
    // a study from before there were sliding supports
    let mut old = serde_json::to_value(&off).unwrap();
    assert!(old.as_object_mut().unwrap().get("sliding").is_none());
    assert_eq!(serde_json::from_value::<StressStudy>(old).unwrap(), off);
}

/// A lattice of a solid and of a mesh: a closed, lighter mesh in the body's place, which follows
/// its parameters, prints, and can be taken back.
#[test]
fn a_part_becomes_a_lattice() {
    use construct_model::{LatticeSurface, MeshOp};
    let mut doc = Document::new("lattice");
    let mut h = History::new();
    let mut e = engine();
    let add = |doc: &mut Document, h: &mut History, kind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    h.apply(&mut doc, &Command::SetParam { name: "wall".into(), expr: "1.5 mm".into(), comment: String::new() }).unwrap();
    let cyl = FeatureKind::Primitive {
        kind: PrimitiveKind::Cylinder { radius: "15".into(), height: "30".into() },
        plane: PlaneRef::Origin(OriginPlane::XY),
        origin: ["0".into(), "0".into(), "0".into()],
        op: BodyOp::NewBody,
        targets: vec![],
    };
    let body = BodyId(add(&mut doc, &mut h, cyl), 0);
    let op = |skin: &str, cell: &str| MeshOp::Lattice { surface: LatticeSurface::Gyroid, cell: cell.into(), wall: "wall".into(), skin: skin.into(), detail: String::new(), large: None };
    let f = add(&mut doc, &mut h, FeatureKind::MeshEdit { body, op: op("wall", "10 mm") });
    let look = |e: &mut Engine, doc: &Document| {
        let s = e.recompute(doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let b = s.body(body).unwrap();
        assert!(matches!(b.kind, SceneBodyKind::Mesh));
        assert_eq!(s.bodies.len(), 1);
        let a = construct_mesh::analyse(&construct_io::print_mesh(&s), 45.0);
        assert!(a.watertight() && a.inconsistent_edges == 0, "{a:?}");
        (a, s.status[&f].warnings.len())
    };
    let whole = std::f64::consts::PI * 225.0 * 30.0;
    let (a, warned) = look(&mut e, &doc);
    assert!(a.volume > 0.45 * whole && a.volume < 0.75 * whole, "{} of {whole}", a.volume);
    assert!((a.bbox_max - glam::DVec3::new(15.0, 15.0, 30.0)).abs().max_element() < 0.06);
    assert_eq!(warned, 1);
    // thinner walls by the parameter; no skin, so nothing closed in
    h.apply(&mut doc, &Command::SetParam { name: "wall".into(), expr: "1 mm".into(), comment: String::new() }).unwrap();
    let thin = look(&mut e, &doc).0.volume;
    assert!(thin < a.volume * 0.8, "{thin} {}", a.volume);
    h.apply(&mut doc, &Command::EditFeature { id: f, kind: FeatureKind::MeshEdit { body, op: op("0 mm", "10 mm") } }).unwrap();
    let (open, warned) = look(&mut e, &doc);
    assert!(open.volume < thin * 0.8 && warned == 0, "{} {thin}", open.volume);
    let d = tmpdir("lattice");
    let p = d.join("l.construct");
    construct_io::save(&doc, &p).unwrap();
    assert_eq!(construct_io::load(&p).unwrap(), doc);
    // walls too thick for the cells are refused with what would do
    h.apply(&mut doc, &Command::EditFeature { id: f, kind: FeatureKind::MeshEdit { body, op: op("0 mm", "3 mm") } }).unwrap();
    let s = e.recompute(&doc);
    assert!(s.status[&f].errors[0].contains("over 4 mm"), "{:?}", s.status[&f].errors);
    assert!(matches!(s.body(body).unwrap().kind, SceneBodyKind::Solid { .. }));
}

/// The mirror image of a component is a component that follows it, and another part unless it
/// can be turned to lie on the original.
#[test]
fn mirrored_components_are_parts_of_their_own() {
    let (mut doc, mut h) = (Document::new("hands"), History::new());
    fn add(doc: &mut Document, h: &mut History, at: [&str; 3], size: [&str; 3], op: BodyOp, targets: Vec<BodyId>) -> FeatureId {
        let [x, y, z] = size.map(String::from);
        let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x, y, z }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets };
        h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
    }
    // an angle bracket with a notch near one end: a left one; and a plain block
    let l = BodyId(add(&mut doc, &mut h, ["20", "0", "0"], ["40", "30", "5"], BodyOp::NewBody, vec![]), 0);
    add(&mut doc, &mut h, ["20", "0", "5"], ["5", "30", "25"], BodyOp::Join, vec![l]);
    add(&mut doc, &mut h, ["50", "0", "0"], ["10", "6", "5"], BodyOp::Cut, vec![l]);
    let block = BodyId(add(&mut doc, &mut h, ["100", "0", "0"], ["10", "8", "6"], BodyOp::NewBody, vec![]), 0);
    let part = |n: &str, no: &str, b| construct_model::Component { name: n.into(), part_number: no.into(), bodies: vec![b], ..Default::default() };
    h.apply(&mut doc, &Command::SetComponents { components: vec![part("Bracket", "B-1", l), part("Block", "", block)] }).unwrap();
    h.apply(&mut doc, &Command::SetBodyMaterial { body: l, material: "Steel".into() }).unwrap();
    let image = |p| FeatureKind::OccurrencePattern { bodies: vec![l, block], kind: PatternKind::Mirror { plane: PlaneRef::Origin(p) }, skip: vec![] };
    let m = h.apply(&mut doc, &Command::AddFeature { name: None, kind: image(OriginPlane::YZ), index: None }).unwrap().feature.unwrap();
    assert_eq!(doc.feature(m).unwrap().kind.type_name(), "Component Mirror");
    let told = |doc: &Document| doc.components.iter().map(|c| (c.name.clone(), c.part_number.clone())).collect::<Vec<_>>();
    let names = [("Bracket", "B-1"), ("Block", ""), ("Bracket (mirrored)", ""), ("Block (mirrored)", "")].map(|(a, b)| (a.to_string(), b.to_string()));
    assert_eq!(told(&doc), names);
    // without the number telling them apart: the brackets by their hands, the blocks together
    let rows = |doc: &Document| {
        let mut doc = doc.clone();
        doc.components[0].part_number.clear();
        let s = engine().recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        construct_io::bom(&s, &doc).iter().map(|r| (r.name.clone(), r.qty, r.volume.round())).collect::<Vec<_>>()
    };
    let want = |v: f64| vec![("Bracket".to_string(), 1, v), ("Block".to_string(), 2, 480.0), ("Bracket (mirrored)".to_string(), 1, v)];
    assert_eq!(rows(&doc), want(9450.0));
    // it follows a change to the original, also after saving
    add(&mut doc, &mut h, ["20", "0", "25"], ["5", "3", "5"], BodyOp::Cut, vec![l]);
    let p = tmpdir("hands").join("h.construct");
    save(&doc, &p).unwrap();
    assert_eq!(load(&p).unwrap(), doc);
    assert_eq!(rows(&doc), want(9375.0));
    assert_eq!(doc.body_materials[&BodyId(m, 0)], "Steel");
    // the image of the image is a Bracket again, whatever way it lies, and counts as one
    let kind = FeatureKind::OccurrencePattern { bodies: vec![BodyId(m, 0)], kind: PatternKind::Mirror { plane: PlaneRef::Origin(OriginPlane::XZ) }, skip: vec![] };
    let mut two = doc.clone();
    h.apply(&mut two, &Command::AddFeature { name: None, kind, index: None }).unwrap();
    assert_eq!(told(&two).last().unwrap().0, "Bracket:2");
    assert_eq!(rows(&two)[0], ("Bracket".to_string(), 2, 9375.0));
    // and one placed again and turned is still the same part as what it is a copy of
    h.apply(&mut two, &Command::PlaceComponent { component: "Bracket (mirrored)".into(), translate: ["0", "90", "10"].map(String::from), axis: OriginAxis::X, angle: "37 deg".into() }).unwrap();
    assert_eq!(told(&two).last().unwrap().0, "Bracket (mirrored):2");
    assert_eq!(rows(&two)[2], ("Bracket (mirrored)".to_string(), 2, 9375.0));
    // a mirror turned into a row and back renames what it lays
    let line = PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "2".into(), spacing: "-200".into(), second: None, spread: Default::default() };
    h.apply(&mut doc, &Command::EditFeature { id: m, kind: FeatureKind::OccurrencePattern { bodies: vec![l, block], kind: line, skip: vec![] } }).unwrap();
    assert_eq!(told(&doc)[2..], [("Bracket:2".to_string(), "B-1".to_string()), ("Block:2".to_string(), String::new())]);
    h.apply(&mut doc, &Command::EditFeature { id: m, kind: image(OriginPlane::YZ) }).unwrap();
    assert_eq!(told(&doc), names);
}

/// Round parts too are told apart by their hands only where they have one.
#[test]
fn left_and_right_round_parts() {
    let (mut doc, mut h) = (Document::new("round"), History::new());
    let mut add = |doc: &mut Document, kind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let cyl = |r: &str, hh: &str, at: [&str; 3], op, targets| FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: r.into(), height: hh.into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets };
    let plain = BodyId(add(&mut doc, cyl("10", "6", ["40", "0", "0"], BodyOp::NewBody, vec![])), 0);
    // the same with a hole off centre: it has a plane of symmetry
    let one = BodyId(add(&mut doc, cyl("11", "6", ["40", "40", "0"], BodyOp::NewBody, vec![])), 0);
    add(&mut doc, cyl("2", "6", ["46", "43", "0"], BodyOp::Cut, vec![one]));
    // and one with holes of two sizes and depths, round the middle: it has none
    let hand = BodyId(add(&mut doc, cyl("12", "6", ["40", "80", "0"], BodyOp::NewBody, vec![])), 0);
    add(&mut doc, cyl("2", "6", ["46", "80", "0"], BodyOp::Cut, vec![hand]));
    add(&mut doc, cyl("3", "3", ["40", "87", "3"], BodyOp::Cut, vec![hand]));
    add(&mut doc, FeatureKind::Mirror { bodies: vec![plain, one, hand], plane: PlaneRef::Origin(OriginPlane::YZ), join: false, gap: String::new() });
    let s = engine().recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert_eq!(construct_io::bom(&s, &doc).iter().map(|r| r.qty).collect::<Vec<_>>(), [2, 2, 1, 1]);
}

/// Meshes are placed, patterned, mirrored and moved with their component like solids, and the
/// copies follow what is done to the mesh they are of, also when it becomes a solid.
#[test]
fn meshes_are_placed_and_copied_like_solids() {
    let d = tmpdir("meshcopies");
    let mut e = engine();
    let mut h = History::new();
    let add = |doc: &mut Document, h: &mut History, kind: FeatureKind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let cube = |x: &str, at: [&str; 3]| FeatureKind::Primitive { kind: PrimitiveKind::Box { x: x.into(), y: "10".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let mut one = Document::new("cube");
    add(&mut one, &mut h, cube("10", ["0", "0", "0"]));
    let scene = e.recompute(&one);
    let stl = d.join("cube.stl");
    std::fs::write(&stl, export(&mut e, &scene, None, ExportFormat::StlBinary).unwrap()).unwrap();

    let mut doc = Document::new("meshes");
    let mut h = History::new();
    for c in construct_io::import_commands(&stl).unwrap() {
        h.apply(&mut doc, &c).unwrap();
    }
    let mesh = BodyId(doc.features.last().unwrap().id, 0);
    let solid = BodyId(add(&mut doc, &mut h, cube("10", ["20", "0", "0"])), 0);
    h.apply(&mut doc, &Command::SetComponents { components: vec![Component { name: "Mixed".into(), bodies: vec![mesh, solid], ..Default::default() }] }).unwrap();
    // volume, and the middle of the box round it, of a body of either kind
    let look = |s: &engine::Scene, b: BodyId| {
        let b = s.body(b).unwrap_or_else(|| panic!("no {b}"));
        let m = construct_mesh::TriMesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone() };
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for p in &m.positions {
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        (matches!(b.kind, SceneBodyKind::Mesh), construct_mesh::analyse(&m, 45.0).volume.round(), [0, 1, 2].map(|i| ((lo[i] + hi[i]) * 5.0).round() / 10.0))
    };
    let place = Command::PlaceComponent { component: "Mixed".into(), translate: ["100".into(), "0".into(), "0".into()], axis: OriginAxis::Z, angle: "90 deg".into() };
    let two = h.apply(&mut doc, &place).unwrap().feature.unwrap();
    let image = add(&mut doc, &mut h, FeatureKind::OccurrencePattern { bodies: vec![mesh, solid], kind: PatternKind::Mirror { plane: PlaneRef::Origin(OriginPlane::YZ) }, skip: vec![] });
    let row = PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::Z), count: "3".into(), spacing: "30".into(), second: None, spread: Default::default() };
    let plain = add(&mut doc, &mut h, FeatureKind::Pattern { bodies: vec![mesh], kind: row.clone(), skip: vec![], join: false });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert_eq!(look(&s, mesh), (true, 1000.0, [5.0, 5.0, 5.0]));
    assert_eq!(look(&s, BodyId(two, 0)), (true, 1000.0, [95.0, 5.0, 5.0]));
    assert_eq!(look(&s, BodyId(two, 1)), (false, 1000.0, [95.0, 25.0, 5.0]));
    // a mirror image is turned the right way out: its volume is not negative
    assert_eq!(look(&s, BodyId(image, 0)), (true, 1000.0, [-5.0, 5.0, 5.0]));
    assert_eq!(look(&s, BodyId(plain, 1)), (true, 1000.0, [5.0, 5.0, 65.0]));
    // a joint takes the mesh of its component along, an alignment one it is told to
    let base = BodyId(add(&mut doc, &mut h, cube("10", ["0", "200", "0"])), 0);
    let face = |s: &engine::Scene, b: BodyId, end: &str| FaceRef { body: b, name: s.body(b).unwrap().face_names.iter().find(|n| n.ends_with(end)).unwrap().clone(), hint: None };
    let s = e.recompute(&doc);
    let moving = BodyId(two, 1);
    let joint = |flip| FeatureKind::Joint {
        moving,
        on_moving: JointOrigin::Face(face(&s, moving, "-z")),
        target: JointOrigin::Face(face(&s, base, "+z")),
        kind: JointKind::Rigid,
        angle: String::new(),
        offset: String::new(),
        slide: Default::default(),
        tilt: String::new(),
        flip,
        limits: Default::default(),
        link: None,
        as_built: false,
        along: None,
    };
    let align = FeatureKind::Align { body: moving, with: vec![BodyId(two, 0)], from: AlignOn::Face(face(&s, moving, "-z")), to: AlignOn::Face(face(&s, base, "+z")), flush: false, slide: false, offset: String::new(), angle: String::new() };
    for kind in [align, joint(false)] {
        let mut doc = doc.clone();
        add(&mut doc, &mut History::new(), kind);
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let (m, b) = (look(&s, BodyId(two, 0)), look(&s, moving));
        assert!(m.0 && m.1 == 1000.0 && b.2 == [5.0, 205.0, 15.0] && m.2[2] == 15.0, "{m:?} {b:?}");
        let apart = (m.2[0] - b.2[0]).hypot(m.2[1] - b.2[1]);
        assert!((apart - 20.0).abs() < 0.11, "{apart}");
    }
    // cut in half, and then made solid, the copies are too; a plain pattern is as it was
    add(&mut doc, &mut h, FeatureKind::MeshEdit { body: mesh, op: MeshOp::PlaneCut { plane: PlaneRef::Origin(OriginPlane::XY), offset: "4".into(), keep: KeepSide::Below, cap: true } });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    for b in [mesh, BodyId(two, 0), BodyId(image, 0)] {
        assert_eq!((look(&s, b).0, look(&s, b).1), (true, 400.0), "{b}");
    }
    assert_eq!(look(&s, BodyId(plain, 0)).1, 1000.0);
    add(&mut doc, &mut h, FeatureKind::MeshToBrep { body: mesh, merge_planar: true, level: false, large: None });
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    for b in [mesh, BodyId(two, 0), BodyId(image, 0)] {
        assert_eq!((look(&s, b).0, look(&s, b).1), (false, 400.0), "{b}");
    }
    assert_eq!(s.bodies.len(), 9);
    // joining copies of a mesh is refused in words
    let f = add(&mut doc, &mut h, FeatureKind::Pattern { bodies: vec![BodyId(plain, 0)], kind: row, skip: vec![], join: true });
    let s = e.recompute(&doc);
    assert!(s.status[&f].errors.iter().any(|e| e.contains("turn Join off")), "{:?}", s.status[&f]);
}

/// Two joints on a timing of their own: one part turns out of the way while another slides
/// through where it stood.
#[test]
fn motion_studies_move_several_joints() {
    use construct_model::motion::{Key, MotionStudy, Track};
    use construct_model::{JointKind, JointLimits, JointMotion, JointOrigin};
    let (mut doc, mut h) = (Document::new("study"), History::new());
    let add = |doc: &mut Document, h: &mut History, kind| h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let bar = |x: &str, y: &str, at: [&str; 3]| FeatureKind::Primitive { kind: PrimitiveKind::Box { x: x.into(), y: y.into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] };
    // a gate along x from the origin, and a cube across its middle that comes down through where it was
    let gate = BodyId(add(&mut doc, &mut h, bar("40", "4", ["0", "0", "0"])), 0);
    let cube = BodyId(add(&mut doc, &mut h, bar("10", "10", ["20", "0", "0"])), 0);
    let point = |x: &str| JointOrigin::Point([x.into(), "0".into(), "0".into()]);
    let joint = |moving, kind, target| FeatureKind::Joint { moving, on_moving: point("0"), target, kind, angle: String::new(), offset: String::new(), slide: Default::default(), tilt: String::new(), flip: true, limits: JointLimits::default(), link: None, as_built: false, along: None };
    let turn = add(&mut doc, &mut h, joint(gate, JointKind::Revolute, point("0")));
    let rise = add(&mut doc, &mut h, joint(cube, JointKind::Slider, point("0")));
    h.apply(&mut doc, &Command::SetParam { name: "open".into(), expr: "90 deg".into(), comment: String::new() }).unwrap();
    let key = |step, value: &str| Key { step, value: value.into() };
    let turns = |keys| Track { joint: turn, motion: JointMotion::Angle, keys, smooth: false };
    let rises = |keys| Track { joint: rise, motion: JointMotion::Offset, keys, smooth: false };
    // the gate opens from step 10 to 30; the cube comes down from 20 between 20 and 60
    let study = MotionStudy { name: " Gate ".into(), steps: 60, seconds: 3.0, tracks: vec![turns(vec![key(10, "0 deg"), key(30, "open")]), rises(vec![key(20, "20 mm"), key(60, "0 mm")])] };
    h.apply(&mut doc, &Command::SetMotions { motions: vec![study.clone()] }).unwrap();
    h.apply(&mut doc, &Command::RenameParam { from: "open".into(), to: "wide".into() }).unwrap();
    assert!(h.apply(&mut doc, &Command::RemoveParam { name: "wide".into() }).is_err());
    let saved = construct_io::from_bytes(&construct_io::to_bytes(&doc).unwrap()).unwrap();
    let m = saved.motions[0].clone();
    assert!(m.name == "Gate" && m.tracks[0].keys[1].value == "wide");
    // where they are, worked out by hand: held before the first point and after the last
    let ev = saved.params.evaluate(saved.units);
    for (step, a, d) in [(0.0, 0.0, 20.0), (10.0, 0.0, 20.0), (15.0, 22.5, 20.0), (20.0, 45.0, 20.0), (30.0, 90.0, 15.0), (45.5, 90.0, 7.25), (60.0, 90.0, 0.0)] {
        let (x, y) = (m.tracks[0].at(step, &ev).unwrap().to_degrees(), m.tracks[1].at(step, &ev).unwrap());
        assert!((x - a).abs() < 1e-9 && (y - d).abs() < 1e-9, "{step}: {x} {y}");
    }
    let mut e = engine();
    let mut posed = saved.clone();
    m.pose(&mut posed, 45.5).unwrap();
    let sc = e.recompute(&posed);
    let mid = |b| { let construct_model::engine::SceneBodyKind::Solid { mass: Some(m), .. } = &sc.body(b).unwrap().kind else { panic!() }; m.centroid };
    // the gate's middle (20, 2) turned a quarter, the cube's 7.25 up
    assert!(mid(gate).distance(glam::DVec3::new(-2.0, 20.0, 5.0)) < 1e-9 && mid(cube).distance(glam::DVec3::new(25.0, 5.0, 12.25)) < 1e-9, "{} {}", mid(gate), mid(cube));
    // every 15th step and the last; told to stop, it does
    let run = |e: &mut construct_model::engine::Engine, m: &MotionStudy, every| construct_io::play_study(e, &saved, m, every, 0.0, &mut |_| true).unwrap();
    let st = run(&mut e, &m, 25);
    assert_eq!(st.iter().map(|s| s.value.as_str()).collect::<Vec<_>>(), ["step 0", "step 25", "step 50", "step 60"]);
    // the cube is above 10 until step 40; open, the gate shares x -4..0 with nothing of it
    assert!(st.iter().all(|s| s.clashes.iter().all(|c| c.volume < 1e-6)), "{st:?}");
    assert_eq!(construct_io::play_study(&mut e, &saved, &m, 1, 0.0, &mut |n| n < 3).unwrap().len(), 3);
    // with the gate left shut they run into each other: 10 x 4 x how far the cube is in
    let shut = MotionStudy { tracks: vec![m.tracks[1].clone()], ..m.clone() };
    let st = run(&mut e, &shut, 10);
    let v: Vec<f64> = st.iter().map(|s| s.clashes.iter().map(|c| c.volume).sum()).collect();
    for (got, want) in v.iter().zip([0.0, 0.0, 0.0, 0.0, 0.0, 200.0, 400.0]) {
        assert!((got - want).abs() < 1e-6, "{v:?}");
    }
    // refused, with a reason
    let bad = |t: Vec<Track>, of: &str| {
        let err = MotionStudy { tracks: t, ..m.clone() }.check(&saved).unwrap_err();
        assert!(err.contains(of), "{err}");
    };
    bad(vec![rises(vec![key(5, "1 mm"), key(5, "2 mm")])], "one after another");
    bad(vec![rises(vec![key(61, "1 mm")])], "up to step 60");
    bad(vec![rises(vec![])], "needs a point");
    bad(vec![rises(vec![key(0, "1 +")])], "step 0");
    bad(vec![Track { motion: JointMotion::Angle, ..rises(vec![key(0, "1")]) }], "does not turn");
    bad(vec![rises(vec![key(0, "1")]), rises(vec![key(0, "2")])], "twice");
    // a joint deleted takes its part along
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![turn], cascade: false }).unwrap();
    assert_eq!(doc.motions[0].tracks.len(), 1);
}

/// Every number comes back from a file as it was, to the last bit. Saving checks that and writes
/// nothing otherwise, so one number that did not made a design impossible to save.
#[test]
fn any_coordinate_can_be_saved() {
    let mut n = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        n ^= n << 13;
        n ^= n >> 7;
        n ^= n << 17;
        (n >> 11) as f64 / (1u64 << 53) as f64 * 200.0 - 100.0
    };
    let dir = tmpdir("numbers");
    let mut refused = 0;
    for i in 0..200 {
        let mut sketch = construct_model::sketch::Sketch2d::default();
        for _ in 0..5 {
            sketch.add_point(next(), next());
        }
        let mut doc = Document::new("numbers");
        let mut h = History::new();
        h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch, projected: vec![] }, index: None }).unwrap();
        let path = dir.join(format!("{i}.construct"));
        match construct_io::save(&doc, &path) {
            Ok(_) => assert_eq!(construct_io::load(&path).unwrap().to_json(), doc.to_json()),
            Err(_) => refused += 1,
        }
    }
    assert_eq!(refused, 0, "sketches of 200 with five points that could not be saved");
}

/// Windows marks a copy read-only like its file: the backup must not be what stops every save
/// after the mark has been taken off the file.
#[test]
#[allow(clippy::permissions_set_readonly_false)]
fn a_file_that_was_read_only_can_be_saved_again() {
    let dir = std::env::temp_dir().join(format!("construct-io-test-readonly-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("part.construct");
    let mut doc = Document::new("one");
    construct_io::save(&doc, &p).unwrap();
    let mark = |on: bool| {
        let mut m = std::fs::metadata(&p).unwrap().permissions();
        m.set_readonly(on);
        std::fs::set_permissions(&p, m).unwrap();
    };
    mark(true);
    doc.meta.name = "two".into();
    let r = construct_io::save(&doc, &p);
    if cfg!(windows) {
        assert!(r.is_err());
        assert_eq!(construct_io::load(&p).unwrap().meta.name, "one");
    }
    mark(false);
    construct_io::save(&doc, &p).unwrap();
    assert_eq!(construct_io::load(&p).unwrap().meta.name, "two");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design put into another as a component, with a part joined to a face of it: its own file is
/// changed so that bodies and faces come and go before the ones used here.
#[test]
fn an_inserted_design_keeps_what_is_built_on_it() {
    use construct_io::Source;
    use construct_model::command::{Command, History};
    use construct_model::engine::{Scene, SceneBodyKind};
    use construct_model::*;
    let dir = tmpdir("insert");
    let (part, host_at) = (dir.join("Motor mount.construct"), dir.join("host.construct"));
    let block = |at: [&str; 3], size: [&str; 3], op, targets| FeatureKind::Primitive { kind: PrimitiveKind::Box { x: size[0].into(), y: size[1].into(), z: size[2].into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets };
    let add = |d: &mut Document, kind, index| Command::AddFeature { name: None, kind, index }.apply(d).unwrap().feature.unwrap();
    // a foot, and an arm in a component of its own; a helper body that is hidden
    let mut src = Document::new("mount");
    let run = |d: &mut Document, c: Command| History::new().apply(d, &c).unwrap();
    let foot = add(&mut src, block(["0", "0", "0"], ["40", "20", "5"], BodyOp::NewBody, vec![]), None);
    let arm = add(&mut src, block(["0", "0", "5"], ["5", "20", "30"], BodyOp::NewBody, vec![]), None);
    let help = add(&mut src, block(["90", "0", "0"], ["1", "1", "1"], BodyOp::NewBody, vec![]), None);
    run(&mut src, Command::SetBodyVisible { body: BodyId(help, 0), visible: false });
    run(&mut src, Command::RenameBody { body: BodyId(arm, 0), name: "Upright".into() });
    let own = material::Material { name: "Mystery alloy".to_string().into(), ..src.material("Steel").unwrap() };
    run(&mut src, Command::SetMaterial { name: String::new(), material: Some(own.clone()) });
    run(&mut src, Command::SetBodyMaterial { body: BodyId(arm, 0), material: "Mystery alloy".into() });
    run(&mut src, Command::SetBodyColour { body: BodyId(foot, 0), rgb: [0.25, 0.5, 0.75] });
    run(&mut src, Command::SetComponents { components: vec![Component { name: "Arm".into(), part_number: "A-7".into(), bodies: vec![BodyId(arm, 0)], ..Default::default() }] });
    construct_io::save(&src, &part).unwrap();

    // the host has an Arm and another alloy of that name
    let mut host = Document::new("host");
    let mut h = History::new();
    let pin = add(&mut host, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "2".into(), height: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] }, None);
    run(&mut host, Command::SetComponents { components: vec![Component { name: "Arm".into(), bodies: vec![BodyId(pin, 0)], ..Default::default() }] });
    run(&mut host, Command::SetMaterial { name: String::new(), material: Some(material::Material { density: 1.0, ..own.clone() }) });
    let put = |host: &mut Document, h: &mut History, parent: &str, at: [&str; 3]| {
        let (cmds, name) = construct_io::insert_commands(host, &part, parent, at.map(String::from)).unwrap();
        h.apply_all(host, "Insert", &cmds).unwrap();
        let s = engine().recompute(host);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let components = host.take_in(s.bodies.iter().map(|b| b.id)).unwrap();
        h.amend(host, &Command::SetComponents { components }).unwrap();
        name
    };
    assert!(construct_io::insert_commands(&host, &part, "Nowhere", ["0", "0", "0"].map(String::from)).is_err());
    let name = put(&mut host, &mut h, "", ["100", "0", "0"]);
    assert_eq!(name, "Motor mount");
    let made = host.features.last().unwrap().id;
    let (b_foot, b_arm) = (BodyId(made, 1000), BodyId(made, 2000));
    let comp = |d: &Document, n: &str| d.components.iter().find(|c| c.name == n).cloned().unwrap_or_else(|| panic!("no {n}"));
    assert_eq!((comp(&host, "Motor mount").bodies, comp(&host, "Arm:2").bodies), (vec![b_foot], vec![b_arm]));
    assert_eq!((comp(&host, "Arm:2").parent.as_str(), comp(&host, "Arm:2").part_number.as_str()), ("Motor mount", "A-7"));
    assert_eq!((host.body_names[&b_arm].as_str(), host.body_materials[&b_arm].as_str(), host.body_appearance[&b_foot]), ("Upright", "Mystery alloy 2", [0.25, 0.5, 0.75]));
    assert_eq!(host.material("Mystery alloy 2").unwrap().density, own.density);
    let box_of = |s: &Scene, b: BodyId| match &s.body(b).unwrap_or_else(|| panic!("no {b}")).kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => (m.bbox_min.round(), m.bbox_max.round(), m.volume),
        _ => panic!(),
    };
    let v = glam::DVec3::new;
    let s = engine().recompute(&host);
    assert_eq!(s.bodies.len(), 3, "the hidden one stays where it is");
    assert_eq!((box_of(&s, b_foot).0, box_of(&s, b_arm).1), (v(100.0, 0.0, 0.0), v(105.0, 20.0, 35.0)));
    // the faces are called as in their own design
    let own_face = |s: &Scene, b: BodyId, end: &str| s.body(b).unwrap().face_names.iter().find(|n| n.ends_with(end)).cloned().unwrap_or_else(|| panic!("{:?}", s.body(b).unwrap().face_names));
    let top = own_face(&s, b_foot, &format!("/{foot}:+z"));
    assert_eq!(top, format!("{made}:1000/{foot}:+z"));
    // a pin stands on the foot's top, in the middle of it, by a joint
    let face = |b: BodyId, name: String| JointOrigin::Face(FaceRef { body: b, name, hint: None });
    let under = own_face(&s, BodyId(pin, 0), ":bottom");
    let joint = FeatureKind::Joint { moving: BodyId(pin, 0), on_moving: face(BodyId(pin, 0), under), target: face(b_foot, top), kind: JointKind::Rigid, angle: String::new(), offset: String::new(), slide: Default::default(), tilt: String::new(), flip: false, limits: Default::default(), link: None, as_built: false, along: None };
    h.apply(&mut host, &Command::AddFeature { name: None, kind: joint, index: None }).unwrap();
    let s = engine().recompute(&host);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert_eq!(box_of(&s, BodyId(pin, 0)).0, v(118.0, 8.0, 5.0));
    construct_io::save(&host, &host_at).unwrap();

    // in its own file: a body made first of all, a notch in the foot, a thicker foot, another colour
    assert_eq!(construct_io::sources(&host, Some(&host_at))[0].1, Source::Same);
    add(&mut src, block(["-50", "0", "0"], ["10", "10", "10"], BodyOp::NewBody, vec![]), Some(0));
    run(&mut src, Command::EditFeature { id: foot, kind: block(["0", "0", "0"], ["40", "20", "8"], BodyOp::NewBody, vec![]) });
    add(&mut src, block(["35", "0", "0"], ["5", "5", "8"], BodyOp::Cut, vec![BodyId(foot, 0)]), None);
    run(&mut src, Command::SetBodyColour { body: BodyId(foot, 0), rgb: [1.0, 0.0, 0.0] });
    construct_io::save(&src, &part).unwrap();
    // the arm was given another material here meanwhile, and keeps it
    run(&mut host, Command::SetBodyMaterial { body: b_arm, material: "Brass".into() });
    assert_eq!(construct_io::sources(&host, Some(&host_at))[0].1, Source::Changed);
    let (cmds, notes) = construct_io::update_commands(&host, Some(&host_at), None).unwrap();
    assert!(notes[0].contains("updated"), "{notes:?}");
    h.apply_all(&mut host, "Update", &cmds).unwrap();
    let s = engine().recompute(&host);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    assert!(s.status.values().all(|f| f.warnings.is_empty()), "{:?}", s.status);
    assert_eq!(s.bodies.len(), 4);
    assert!((box_of(&s, b_foot).2 - (40.0 * 20.0 * 8.0 - 5.0 * 5.0 * 8.0)).abs() < 1e-6);
    // the pin stands on the same face, where its middle is now: (800·20 - 25·37.5)/775 and so on
    let (lo, hi, _) = box_of(&s, BodyId(pin, 0));
    let m = match &s.body(BodyId(pin, 0)).unwrap().kind { SceneBodyKind::Solid { mass: Some(m), .. } => m.centroid, _ => panic!() };
    let at = v(100.0 + (800.0 * 20.0 - 25.0 * 37.5) / 775.0, (800.0 * 10.0 - 25.0 * 2.5) / 775.0, 13.0);
    assert!(m.distance(at) < 1e-6 && lo.z == 8.0 && hi.z == 18.0, "{m} for {at}");
    assert_eq!((host.body_appearance[&b_foot], host.body_materials[&b_arm].as_str()), ([1.0, 0.0, 0.0], "Brass"));
    // the new body comes into the component, and undone all is as before
    let new = host.take_in(s.bodies.iter().map(|b| b.id)).unwrap();
    assert_eq!(new.iter().find(|c| c.name == "Motor mount").unwrap().bodies.len(), 2);
    h.undo(&mut host);
    assert_eq!(construct_io::sources(&host, Some(&host_at))[0].1, Source::Changed);

    // once more, inside the first: its origin goes where that one goes
    let again = put(&mut host, &mut h, "Motor mount", ["0", "0", "50"]);
    assert_eq!((again.as_str(), comp(&host, "Motor mount:2").parent.as_str()), ("Motor mount:2", "Motor mount"));
    let first = comp(&host, "Motor mount").origin.unwrap();
    let kind = FeatureKind::ComponentOrigin { base: PlaneRef::Origin(OriginPlane::XZ), translate: ["0", "0", "0"].map(String::from), angle: "0".into() };
    h.apply(&mut host, &Command::EditFeature { id: first, kind }).unwrap();
    let s = engine().recompute(&host);
    // lying on xz, y goes up and z to the front
    let two = comp(&host, "Motor mount:2").bodies[0];
    assert_eq!((box_of(&s, two).0, box_of(&s, two).1), (v(0.0, -58.0, 0.0), v(40.0, -50.0, 20.0)));
    let back = construct_io::load(&{ construct_io::save(&host, &host_at).unwrap(); host_at.clone() }).unwrap();
    assert_eq!(back, host);
    // a design that inserts a design, in a third
    let mut third = Document::new("third");
    let (cmds, _) = construct_io::insert_commands(&third, &host_at, "", ["0", "0", "0"].map(String::from)).unwrap();
    History::new().apply_all(&mut third, "Insert", &cmds).unwrap();
    let t = engine().recompute(&third);
    assert_eq!((t.errors(), t.bodies.len()), (0, s.bodies.len()), "{:?}", t.status);
}

/// A mesh of a rod made lighter: by what may be lost, by number from an expression, with its
/// groups kept; what it did is told, and it survives a save.
#[test]
fn a_mesh_is_made_lighter() {
    let (n, m) = (96u32, 30u32);
    let at = |i: u32, k: u32| { let a = f64::from(i % n) / f64::from(n) * std::f64::consts::TAU; [(10.0 * a.cos()) as f32, (10.0 * a.sin()) as f32, k as f32] };
    let (mut positions, mut indices) = (vec![], vec![]);
    let mut tri = |t: [[f32; 3]; 3]| for p in t { indices.push(positions.len() as u32); positions.push(p); };
    for i in 0..n {
        for k in 0..m {
            tri([at(i, k), at(i + 1, k), at(i + 1, k + 1)]);
            tri([at(i, k), at(i + 1, k + 1), at(i, k + 1)]);
        }
        tri([[0.0; 3], at(i + 1, 0), at(i, 0)]);
        tri([[0.0, 0.0, m as f32], at(i, m), at(i + 1, m)]);
    }
    let d = tmpdir("lighter");
    let stl = d.join("rod.stl");
    std::fs::write(&stl, construct_mesh::write_stl_binary(&construct_mesh::TriMesh { positions, indices }, "rod")).unwrap();
    let (mut doc, mut h, mut e) = (Document::new("lighter"), History::new(), engine());
    for c in construct_io::import_commands(&stl).unwrap() {
        h.apply(&mut doc, &c).unwrap();
    }
    let body = BodyId(doc.features.last().unwrap().id, 0);
    let edit = |doc: &mut Document, h: &mut History, op| h.apply(doc, &Command::AddFeature { name: None, kind: FeatureKind::MeshEdit { body, op }, index: None }).unwrap().feature.unwrap();
    let light = |off: &str, left: &str| MeshOp::Simplify { off: off.into(), left: left.into() };
    let look = |s: &engine::Scene| {
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let b = s.body(body).unwrap();
        let a = construct_mesh::analyse(&construct_mesh::TriMesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone() }.welded(0.0), 45.0);
        assert!(a.watertight());
        (b.mesh.indices.len() / 3, a.volume, b.face_names.clone())
    };
    edit(&mut doc, &mut h, MeshOp::FaceGroups { angle: "40 deg".into() });
    let (all, volume, groups) = look(&e.recompute(&doc));
    assert_eq!((all, groups.len()), (5952, 3));
    let id = edit(&mut doc, &mut h, light("0.05 mm", ""));
    let s = e.recompute(&doc);
    let (few, v, kept) = look(&s);
    println!("{all} to {few}, volume {volume} {v}: {:?}", s.status[&id].notes);
    assert!(few < all / 15 && (v / volume - 1.0).abs() < 0.01 && kept == groups);
    assert!(s.status[&id].notes[0].starts_with(&format!("{all} triangles became {few}, at most 0.0")));
    h.apply(&mut doc, &Command::EditFeature { id, kind: FeatureKind::MeshEdit { body, op: light("", "2 * 500") } }).unwrap();
    assert!((998..=1000).contains(&look(&e.recompute(&doc)).0));
    let p = d.join("light.construct");
    construct_io::save(&doc, &p).unwrap();
    assert_eq!(construct_io::load(&p).unwrap().feature(id).unwrap().kind, doc.feature(id).unwrap().kind);
    for (off, left, say) in [("", "", "how many triangles"), ("-1 mm", "", "above nothing"), ("1 mm", "5", "how many triangles")] {
        h.apply(&mut doc, &Command::EditFeature { id, kind: FeatureKind::MeshEdit { body, op: light(off, left) } }).unwrap();
        assert!(e.recompute(&doc).status[&id].errors[0].contains(say));
    }
}

#[test]
fn releases_stay_with_their_version_and_have_a_revision_each() {
    use construct_drawing::{Revision, next_rev};
    use construct_io::versions;
    let p = tmpdir("releases").join("part.construct");
    let mut doc = holed_box();
    save(&doc, &p).unwrap();
    let rev = |r: &str| Revision { rev: r.into(), what: " first ".into(), by: "V".into(), date: "2026-12-24".into() };
    assert!(versions::release(&p, 1, rev(" ")).is_err());
    assert!(versions::release(&p, 7, rev("A")).is_err());
    versions::release(&p, 1, rev(" A ")).unwrap();
    // one revision for each version, one version for each revision
    assert!(versions::release(&p, 1, rev("B")).is_err());
    // it is still there after more saves than are kept
    for i in 0..versions::KEEP + 5 {
        doc.meta.description = format!("{i}");
        save(&doc, &p).unwrap();
    }
    let v = versions::list(&p).unwrap();
    assert_eq!((v[0].id, v[0].release.clone().unwrap()), (1, Revision { what: "first".into(), ..rev("A") }));
    assert_eq!(v.len(), versions::KEEP + 1);
    assert!(versions::release(&p, v[9].id, rev("a")).is_err());
    let v = versions::release(&p, v[9].id, rev("B")).unwrap();
    assert_eq!(versions::releases(&v).iter().map(|r| r.rev.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    assert_eq!(versions::releases(&versions::take_back(&p).unwrap()).len(), 1);
    assert_eq!(load(&p).unwrap(), doc);
    assert!(versions::take_back(&p).unwrap().iter().all(|v| v.release.is_none()));
    assert!(versions::take_back(&p).is_err());
    for (a, b) in [(None, "A"), (Some("A"), "B"), (Some("H"), "J"), (Some("P"), "R"), (Some("Z"), "AA"), (Some("AZ"), "BA"), (Some("ZZ"), "AAA"), (Some("9"), "10"), (Some("01"), "02"), (Some("x-1"), ""), (Some("i"), "J")] {
        assert_eq!(next_rev(a), b, "after {a:?}");
    }
}

#[test]
fn parts_get_the_next_free_number_and_equal_ones_the_same() {
    let mut doc = Document::new("n");
    let mut h = History::new();
    let mut cube = |x: f64, side: &str| {
        let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: side.into(), y: side.into(), z: side.into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x.to_string(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] };
        BodyId(h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0)
    };
    // two and two equal ones, one of the second pair numbered; one alone; a pair at odds with one bare
    let b: Vec<BodyId> = [(0.0, "5"), (10.0, "5"), (20.0, "6"), (30.0, "6"), (40.0, "7"), (50.0, "8"), (60.0, "8"), (70.0, "8")].map(|(x, s)| cube(x, s)).to_vec();
    let part = |n: &str, no: &str, b| construct_model::Component { name: n.into(), part_number: no.into(), bodies: vec![b], ..Default::default() };
    h.apply(&mut doc, &Command::SetComponents { components: vec![part("Foot", "", b[0]), part("Cap", "P-010", b[2]), part("X", "Q1", b[5]), part("Y", "Q2", b[6])] }).unwrap();
    let scene = engine().recompute(&doc);
    assert!(construct_io::number_parts(&scene, &doc, "P").is_err());
    let n = construct_io::number_parts(&scene, &doc, "P-009").unwrap();
    assert_eq!(n.unsure.len(), 1);
    h.apply_all(&mut doc, "Number parts", &n.cmds).unwrap();
    let of = |b: BodyId| doc.component_of(b).map(|c| c.part_number.clone()).unwrap_or_else(|| doc.body_properties.get(&b).and_then(|p| p.first()).map(|p| p.value.clone()).unwrap_or_default());
    // 010 is taken by the cap, so the lone one gets 011
    assert_eq!(b.iter().map(|b| of(*b)).collect::<Vec<_>>(), ["P-009", "P-009", "P-010", "P-010", "P-011", "Q1", "Q2", ""]);
    let rows = construct_io::bom(&scene, &doc);
    assert_eq!(rows.iter().map(|r| r.qty).collect::<Vec<_>>(), [2, 2, 1, 1, 1, 1]);
    // nothing more to do
    assert!(construct_io::number_parts(&scene, &doc, "P-009").unwrap().cmds.is_empty());
}

/// A design made with an older version opens without errors and with the shape it had there. (All lines of its top are
/// rounded, and the line where its hole closes on itself is among them: that one is left out, and told.)
#[test]
fn a_design_from_before_keeps_its_shape() {
    let doc = load(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/bracket.construct"))).unwrap();
    let scene = engine().recompute(&doc);
    assert_eq!(scene.errors(), 0);
    assert!((solid_volume(&scene) - 12307.666292).abs() < 1e-3, "{}", solid_volume(&scene));
}
