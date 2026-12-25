use construct_model::command::History;
use construct_model::engine::{Engine, SceneBodyKind};
use construct_model::*;
use construct_script::{Done, Failed, Script};
use std::f64::consts::PI;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn engine() -> Engine {
    Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())))
}

fn run_on(doc: &Document, text: &str) -> Result<Done, Failed> {
    let s = Script::parse(text, "test").map_err(|why| Failed { why, line: None, printed: vec![] })?;
    s.run(&s.defaults(), doc, engine, &Arc::new(AtomicBool::new(false)))
}

/// Runs a script, applies what it gave as one step to the design, and says the volumes there.
fn build(doc: &mut Document, text: &str) -> (Vec<f64>, Vec<String>) {
    let done = run_on(doc, text).unwrap_or_else(|e| panic!("{e}"));
    let before = doc.clone();
    let mut h = History::new();
    h.apply_all(doc, "script", &done.commands).unwrap();
    let s = engine().recompute(doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let v = s.bodies.iter().map(|b| match &b.kind { SceneBodyKind::Solid { mass: Some(m), .. } => m.volume, _ => panic!() }).collect();
    let after = doc.clone();
    h.undo(doc).unwrap();
    assert_eq!(*doc, before, "one step");
    h.redo(doc).unwrap();
    assert_eq!(*doc, after);
    (v, done.printed)
}

fn why(text: &str) -> String {
    run_on(&Document::new("x"), text).unwrap_err().to_string()
}

fn near(got: &[f64], want: &[f64]) {
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6 * b.abs().max(1.0)), "{got:?}, not {want:?}");
}

#[test]
fn loops_conditions_and_questions() {
    let mut d = Document::new("x");
    let (v, said) = build(&mut d, r#"
        let plate = block(100, 20, 5);
        for i in 0..5 {
            let post = cylinder(2, 3 + i, [10 + 20 * i, 10, 5]);
            if i == 2 { cut(plate, cylinder(3, 5, [50, 10, 0])); }
            plate = join(plate, post);
        }
        fn top(b) { faces(b).filter(|f| f.kind == "flat" && f.normal[2] > 0.99) }
        print(`${top(plate).len()} ${bounds(plate)[1][2]}`);
    "#);
    // the third post is of 2 in a hole of 3: it stands alone on nothing, 5 high from the top
    near(&v, &[10000.0 - 45.0 * PI + 4.0 * PI * (3.0 + 4.0 + 5.0 + 6.0 + 7.0)]);
    assert_eq!(said, ["6 12.0"]);
}

#[test]
fn sketches_and_picked_edges() {
    let mut d = Document::new("x");
    let (v, said) = build(&mut d, r#"
        let s = sketch("XY");
        s.rect([0, 0], [40, 20]);
        s.circle([20, 10], 5);
        let b = extrude(s, 10);
        // a pocket in the top, drawn on the face
        let lid = faces(b).filter(|f| f.normal[2] > 0.9)[0];
        let t = sketch(lid);
        let at = on_face(lid, [5, 5, 10]);
        t.polygon([at, [at[0] + 4, at[1]], [at[0], at[1] + 3]]);
        extrude(t, -2, "cut", b);
        // a chamfer on the four upright edges
        chamfer(edges(b).filter(|e| e.kind == "line" && e.length == 10.0 && (e.start[0] == 0 || e.start[0] == 40)), 1);
        print(edges(b).filter(|e| e.kind == "circle").map(|e| e.radius));
        let r = sketch("XZ");
        r.rect([5, 0], [8, 4]);
        let ring = revolve(r, "Z", 360);
        shift(ring, [100, 0, 0]);
        turn(ring, "Z", 90);
        rename(ring, "Ring");
        print(name_of(ring));
        let c = centre(ring);
        print(c.map(|x| (x * 1000).round() / 1000));
    "#);
    near(&v, &[8000.0 - 250.0 * PI - 12.0 - 4.0 * 0.5 * 10.0, PI * (64.0 - 25.0) * 4.0]);
    assert!(said[0].starts_with("[5.0, 5.0"), "{said:?}");
    assert_eq!(said[1], "Ring");
    assert!(said[2].contains("100.0") && said[2].ends_with("2.0]"), "{said:?}");
}

#[test]
fn inputs_parameters_and_any_feature() {
    let text = "// name: Row\n// about: Some blocks\n// input n = 3 : How many\n// input w = 10 mm : Width\n
        param(\"w\", w);
        let k = value(n).to_int();
        for i in 0..k { block(\"w\", 5, 5, [i * 20, 0, 0]); }
        let f = feature(\"Pattern\", #{ bodies: [bodies()[0]], kind: #{ Linear: #{ axis: #{ Origin: \"Y\" }, count: 2, spacing: 30 } }, join: false });
        shell(bodies()[1], faces(bodies()[1]).filter(|f| f.normal[2] > 0.9), 1);
        command(#{ cmd: \"set_meta\", name: \"Row\", description: \"made\" });
        print(value(\"w / 4\") + value(\"30 deg\"));";
    let s = Script::parse(text, "file").unwrap();
    assert_eq!((s.name.as_str(), s.about.as_str()), ("Row", "Some blocks"));
    assert_eq!(s.inputs.iter().map(|i| (i.name.as_str(), i.label.as_str(), i.default.as_str())).collect::<Vec<_>>(), [("n", "How many", "3"), ("w", "Width", "10 mm")]);
    let mut d = Document::new("x");
    let (mut v, said) = build(&mut d, text);
    v.sort_by(f64::total_cmp);
    near(&v, &[250.0 - 8.0 * 3.0 * 4.0, 250.0, 250.0, 250.0]);
    assert_eq!(said, ["32.5"]);
    assert_eq!(d.meta.name, "Row");
    // the sizes hang on the parameter, not on what it was
    History::new().apply(&mut d, &construct_model::command::Command::SetParam { name: "w".into(), expr: "20 mm".into(), comment: String::new() }).unwrap();
    let s = engine().recompute(&d);
    assert_eq!(s.errors(), 0);
    // other values than those it comes with
    let two = Script::parse(text, "file").unwrap().run(&["2".into(), "1 in".into()], &Document::new("x"), engine, &Arc::new(AtomicBool::new(false))).unwrap();
    assert_eq!(two.commands.iter().filter(|c| matches!(c, command::Command::AddFeature { kind: FeatureKind::Primitive { .. }, .. })).count(), 2);
}

#[test]
fn numbers_are_in_the_unit_of_the_design() {
    let mut d = Document::new("x");
    d.units = construct_model::params::LengthUnit::Inch;
    let (v, said) = build(&mut d, r#"
        let b = block(1, 2, "25.4 mm");
        let s = sketch("XY", 1);
        s.circle([0.5, 1], 0.25);
        extrude(s, 1, "join", b);
        print(`${(volume(b) * 1e6).round()} ${bounds(b)[1]} ${(edges(b).filter(|e| e.kind == "circle")[0].radius * 1e6).round()}`);
    "#);
    near(&v, &[(2.0 + PI / 16.0) * 25.4f64.powi(3)]);
    assert_eq!(said, [format!("{:.1} [1.0, 2.0, 2.0] 250000.0", ((2.0 + PI / 16.0) * 1e6).round())]);
}

#[test]
fn what_fails_leaves_nothing_and_says_where() {
    // caught, the broken fillet is gone and the rest goes on
    let mut d = Document::new("x");
    let (v, said) = build(&mut d, r#"
        let b = block(10, 10, 10);
        for r in [50, 1] {
            try { fillet(edges(b).filter(|e| e.start[0] == 0 && e.end[0] == 0 && e.length == 10 && e.start[1] == 0 && e.end[1] == 0), r); } catch (e) { print(e); }
        }
    "#);
    near(&v, &[1000.0 - 10.0 * (1.0 - PI / 4.0)]);
    assert!(said.len() == 1 && said[0].starts_with("Fillet1: "), "{said:?}");
    let e = why("let a = block(1, 1, 1);\n\nfillet(edges(a), 5);\n");
    assert!(e.starts_with("line 3: Fillet1: "), "{e}");
    let e = why("fn f(x) {\n  block(x, 1, 1)\n}\nf(-1);");
    assert!(e.starts_with("line 4: ") && e.contains("(in f, line 2)"), "{e}");
    for (text, says) in [
        ("let x = ;", "line 1"),
        ("block(1, 1);", "block"),
        ("blok(1, 1, 1);", "blok"),
        ("sketch(\"XW\");", "no plane XW"),
        ("volume([9, 0]);", "no solid"),
        ("feature(\"Nothing\", #{});", "Nothing"),
        ("feature(\"Shell\", #{ thickness: 1 });", "body"),
        ("block(1, 1, 1, [0, 0]);", "three numbers"),
        ("let s = sketch(\"XY\"); s.rect([0, 0], [1, 1]); extrude(s, 1); s.circle([0, 0], 1);", "already"),
        ("let b = block(1,1,1); extrude(sketch(\"XY\"), 1, \"add\", b);", "\"join\""),
        ("let f = #{ a: 1 }; print(f.b);", "b"),
        ("throw \"enough\";", "enough"),
    ] {
        let e = why(text);
        assert!(e.contains(says), "{text}: {e}");
    }
    // a design that had an error before may still be worked on
    let mut d = Document::new("x");
    let sketch = FeatureId(1);
    d.features.clear();
    let mut h = History::new();
    h.apply(&mut d, &command::Command::AddFeature { name: None, index: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: Default::default(), projected: vec![] } }).unwrap();
    h.apply(&mut d, &command::Command::AddFeature { name: None, index: None, kind: FeatureKind::Extrude { sketch, profiles: vec![], extent: Extent::Distance("1".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None } }).unwrap();
    assert!(engine().recompute(&d).errors() > 0);
    assert_eq!(run_on(&d, "print(volume(block(1, 2, 3)));").unwrap().printed, ["6.0"]);
    assert_eq!(run_on(&d, "print(exact(ball(3)));").unwrap().printed, ["true"]);
}

/// Nothing outside of the design can be reached, and nothing takes the machine down.
#[test]
fn scripts_are_kept_in() {
    for (text, says) in [
        ("loop { }", "too long"),
        ("fn f(n) { f(n + 1) } f(0);", ""),
        ("let s = \"x\"; loop { s += s; }", ""),
        ("let a = [1]; loop { a += a; }", ""),
        ("let s = \"x\"; s.pad(1000000, \"y\"); let m = #{}; let i = 0; loop { m[`k${i}`] = s + i; i += 1; }", "too much memory"),
        ("let a = []; loop { a.push(1); }", "too large"),
        ("eval(\"1\");", "eval"),
        ("import \"a\" as b;", ""),
        ("open(\"a.txt\");", "open"),
        ("system(\"dir\");", "system"),
        ("timestamp();", "timestamp"),
        ("let x = 9223372036854775807 + 1;", "overflow"),
        ("let x = 1 / 0;", "zero"),
    ] {
        let e = why(text);
        assert!(e.contains(says), "{text}: {e}");
    }
    let deep = format!("let x = {}1{};", "(".repeat(100_000), ")".repeat(100_000));
    assert!(Script::parse(&deep, "x").is_err());
    let much = run_on(&Document::new("x"), "for i in 0..100000 { print(\"0123456789012345678901234567890123456789\"); }").unwrap();
    assert!(much.printed.len() < 30_000 && much.printed.last().unwrap().contains("left out"));
    // stopped from outside
    let stop = Arc::new(AtomicBool::new(false));
    let from = stop.clone();
    std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(100)); from.store(true, Ordering::Relaxed); });
    let e = Script::parse("print(1); loop { }", "x").unwrap().run(&[], &Document::new("x"), engine, &stop).unwrap_err();
    assert_eq!((e.why.as_str(), e.printed), ("stopped", vec!["1".to_string()]));
}

/// Every script that comes with the program runs and gives what it says.
#[test]
fn the_examples_run() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/addins");
    let mut n = 0;
    for p in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "rhai")) {
        let (v, said) = build(&mut Document::new("x"), &construct_script::read_file(&p).unwrap());
        assert!(!v.is_empty() && !said.is_empty(), "{}", p.display());
        n += 1;
    }
    assert!(n > 0);
    assert!(construct_script::read_file(std::path::Path::new("no such file")).is_err());
}

#[test]
fn lofts_sweeps_and_pipes() {
    let mut d = Document::new("x");
    let (v, _) = build(&mut d, r#"
        let low = sketch("XY"); low.rect([0, 0], [20, 10]);
        let high = sketch("XY", 12); high.rect([5, 2], [15, 8]);
        let a = loft([low, high]);
        // on from its top, and a loft off the side of another body
        let ring = sketch("XY", 20); ring.rect([5, 2], [15, 8]);
        loft([faces(a).filter(|f| f.normal[2] > 0.99)[0], ring], "join", a);
        let way = sketch("XZ"); way.line([100, 0], [100, 30]);
        let foot = sketch("XY"); foot.circle([100, 0], 3);
        sweep(foot, way);
        let bend = sketch("XZ"); bend.line([200, 0], [200, 30]); bend.arc([210, 30], 10, 90, 180);
        pipe(bend, 4);
        let bar = block(10, 10, 40, [295, -5, 0]);
        let through = sketch("XZ"); through.line([300, -5], [300, 45]);
        pipe(through, 4, "cut", bar);
    "#);
    // the frustum by Simpson's rule: 200, 120 at half height, 60
    let frustum = 12.0 / 6.0 * (200.0 + 4.0 * 15.0 * 8.0 + 60.0);
    near(&v, &[frustum + 480.0, 270.0 * PI, 4.0 * PI * (30.0 + 5.0 * PI), 4000.0 - 160.0 * PI]);
    assert!(why("loft([1, 2]);").contains("a sketch or a flat face"));
}
