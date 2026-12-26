//! Studies that join places, saved in a design and worked out from it.

mod cuts;

use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene};
use construct_model::generative::*;
use construct_model::*;

fn scene(doc: &Document) -> Scene {
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e.recompute(doc)
}

fn three(x: &str, y: &str, z: &str) -> [String; 3] {
    [x, y, z].map(String::from)
}

fn add(doc: &mut Document, h: &mut History, size: [&str; 3], at: [&str; 3]) -> BodyId {
    let [x, y, z] = size.map(String::from);
    let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x, y, z }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] };
    BodyId(h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0)
}

/// samples/tie: two plates 5 mm thick, `gap` apart, and a study that pulls them apart.
fn tie() -> (Document, History, BodyId, BodyId) {
    let (mut doc, mut h) = (Document::new("tie"), History::new());
    h.apply(&mut doc, &Command::SetParam { name: "gap".into(), expr: "40 mm".into(), comment: String::new() }).unwrap();
    let a = add(&mut doc, &mut h, ["5", "20", "20"], ["0", "0", "0"]);
    let b = add(&mut doc, &mut h, ["5", "20", "20"], ["5 mm + gap", "0", "0"]);
    let study = JoinStudy {
        name: "Tie".into(),
        places: vec![JoinPlace { name: "left".into(), spot: JoinSpot::Body(a) }, JoinPlace { name: "right".into(), spot: JoinSpot::Body(b) }],
        cases: vec![JoinLoads { name: "pull".into(), acts: vec![JoinAct { place: 0, hold: [true; 3], ..Default::default() }, JoinAct { place: 1, force: Some(three("10000", "0", "0")), ..Default::default() }], gravity: None, ..Default::default() }],
        room: JoinRoom::Round("5".into()),
        cell: "gap / 16".into(),
        wishes: Wishes { made: Made::Unrestricted, member: "5 mm".into(), steps: 40, ..Default::default() },
        ..Default::default()
    };
    h.apply(&mut doc, &Command::SetJoins { joins: vec![study] }).unwrap();
    (doc, h, a, b)
}

#[test]
fn a_saved_study_joins_its_places() {
    let (doc, _, _, _) = tie();
    let dir = std::env::temp_dir().join(format!("construct-join-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tie.construct");
    construct_io::save(&doc, &file).unwrap();
    let back = construct_io::load(&file).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(back.joins, doc.joins);
    let (j, q, l) = construct_io::generative::join_study(&scene(&back), &back, &back.joins[0]).unwrap();
    assert_eq!((j.cell, j.member, l.steps), (2.5, 5.0, 40));
    assert_eq!(q.dims, [24, 12, 12]);
    let r = construct_generative::lightest(&q.problem, &l, &Default::default(), &mut |_| true).unwrap();
    assert!(r.holds && r.outcome.pieces == 1, "{:?}", r.checked);
}

/// What the places are is read when it is worked out, not when it is saved.
#[test]
fn a_study_follows_its_bodies_and_says_when_one_is_gone() {
    let (mut doc, mut h, a, b) = tie();
    let run = |doc: &Document| construct_io::generative::join_study(&scene(doc), doc, &doc.joins[0]).map(|r| r.1.dims);
    h.apply(&mut doc, &Command::SetParam { name: "gap".into(), expr: "80 mm".into(), comment: String::new() }).unwrap();
    // the cells follow too: 100 mm of room by 5 mm
    let e = run(&doc).unwrap_err();
    assert!(e.contains("too coarse"), "{e}");
    let mut joins = doc.joins.clone();
    joins[0].cell = "2.5".into();
    h.apply(&mut doc, &Command::SetJoins { joins }).unwrap();
    assert_eq!(run(&doc).unwrap(), [40, 12, 12]);
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![b.0], cascade: true }).unwrap();
    let e = run(&doc).unwrap_err();
    assert!(e.contains("right") && e.contains("not in the design any more"), "{e}");
    let _ = a;
}

#[test]
fn a_study_is_changed_by_commands_that_can_be_undone() {
    let (mut doc, mut h, a, _) = tie();
    let one = doc.joins.clone();
    let mut two = one.clone();
    two[0].wishes.safety = "3".into();
    h.apply(&mut doc, &Command::SetJoins { joins: two.clone() }).unwrap();
    h.undo(&mut doc).unwrap();
    assert_eq!(doc.joins, one);
    h.redo(&mut doc).unwrap();
    assert_eq!(doc.joins, two);
    // a parameter keeps its users when it gets another name
    h.apply(&mut doc, &Command::RenameParam { from: "gap".into(), to: "span".into() }).unwrap();
    assert_eq!(doc.joins[0].cell.replace(' ', ""), "span/16");
    let mut no = |change: &dyn Fn(&mut Vec<JoinStudy>)| { let mut j = one.clone(); change(&mut j); h.apply(&mut doc, &Command::SetJoins { joins: j }).unwrap_err().to_string() };
    for (said, e) in [
        ("two studies", no(&|j| j.push(j[0].clone()))),
        ("needs a name", no(&|j| j[0].name = " ".into())),
        ("no place number 8", no(&|j| j[0].cases[0].acts[0].place = 7)),
        ("unknown material", no(&|j| j[0].material = "Cheese".into())),
        ("'2 +'", no(&|j| j[0].wishes.safety = "2 +".into())),
        ("x, y or z", no(&|j| j[0].wishes.made = Made::Sheet { axis: 3, cut: "0.2".into() })),
    ] {
        assert!(e.contains(said), "{said}: {e}");
    }
    // the wishes for the lightest shape of a part likewise
    let study = LightestStudy { solid: vec![a], wishes: Wishes { made: Made::Unrestricted, member: "4 mm".into(), ..Default::default() }, ..Default::default() };
    h.apply(&mut doc, &Command::SetLightest { study: Some(study.clone()) }).unwrap();
    assert_eq!(doc.lightest, Some(study));
    h.undo(&mut doc).unwrap();
    assert_eq!(doc.lightest, None);
    let bad = LightestStudy { wishes: Wishes { made: Made::Unrestricted, member: "4 mm)".into(), ..Default::default() }, ..Default::default() };
    assert!(h.apply(&mut doc, &Command::SetLightest { study: Some(bad) }).is_err());
}

/// A design from before there were such studies, and one with a study of which only little is said.
#[test]
fn old_designs_and_scripts_that_say_little_are_read() {
    let old = serde_json::to_value(Document::new("old")).unwrap();
    assert!(old.get("joins").is_none() && old.get("lightest").is_none());
    let doc: Document = serde_json::from_value(old).unwrap();
    assert!(doc.joins.is_empty() && doc.lightest.is_none());
    let c: Command = serde_json::from_str(r#"{"cmd":"set_joins","joins":[{"name":"J","places":[{"name":"p","spot":{"Point":{"at":{"At":["1","2","3"]},"pad":{"Ball":{"radius":"4"}}}}}]}]}"#).unwrap();
    let Command::SetJoins { joins } = c else { panic!() };
    assert_eq!((joins[0].wishes.clone(), &joins[0].room), (Wishes::default(), &JoinRoom::Round(String::new())));
}

/// A face gets a pad outside of what it belongs to, a point one round it, and a moment turns it.
#[test]
fn faces_and_points_are_places_too() {
    let (mut doc, mut h, a, b) = tie();
    let face = |b: BodyId, n: &str| FaceRef { body: b, name: format!("{}:{n}", b.0), hint: None };
    let mut j = doc.joins[0].clone();
    j.cell = "1.25".into();
    j.places = vec![
        JoinPlace { name: "wall".into(), spot: JoinSpot::Faces(vec![face(a, "+x")]) },
        JoinPlace { name: "middle".into(), spot: JoinSpot::Point { at: JoinPoint::Face(face(b, "-x")), pad: Pad::Disc { axis: 0, radius: "6".into(), thickness: "4".into(), hole: "2".into() } } },
    ];
    j.cases[0].acts[1] = JoinAct { place: 1, moment: Some(three("0", "1000", "0")), ..Default::default() };
    h.apply(&mut doc, &Command::SetJoins { joins: vec![j] }).unwrap();
    let sc = scene(&doc);
    let (j, q, _) = construct_io::generative::join_study(&sc, &doc, &doc.joins[0]).unwrap();
    let construct_generative::Spot::Disc { at, .. } = j.places[1].spot else { panic!() };
    assert!((at - glam::DVec3::new(45.0, 10.0, 10.0)).length() < 1e-6, "{at}");
    // the plate itself is in the way, and its pad lies outside, 2.5 mm deep
    let xs: Vec<f64> = (0..q.places[0].len()).filter(|e| q.places[0][*e]).map(|e| q.origin.x + ((e % q.dims[0]) as f64 + 0.5) * j.cell).collect();
    assert!(xs.iter().all(|x| (5.0..=7.5).contains(x)) && xs.len() == 2 * 16 * 16, "{}", xs.len());
    assert!(j.clear.iter().any(|c| c.distance == 0.0));
}

/// Two walls of one name, a place against each: both are in the way.
#[test]
fn bodies_of_one_name_are_all_kept_clear() {
    let (mut doc, mut h, a, b) = tie();
    for body in [a, b] {
        h.apply(&mut doc, &Command::RenameBody { body, name: "Wall".into() }).unwrap();
    }
    let face = |b: BodyId, n: &str| FaceRef { body: b, name: format!("{}:{n}", b.0), hint: None };
    let mut joins = doc.joins.clone();
    joins[0].places[0].spot = JoinSpot::Faces(vec![face(a, "+x")]);
    joins[0].places[1].spot = JoinSpot::Faces(vec![face(b, "-x")]);
    h.apply(&mut doc, &Command::SetJoins { joins }).unwrap();
    let sc = scene(&doc);
    let (j, q, _) = construct_io::generative::join_study(&sc, &doc, &doc.joins[0]).unwrap();
    assert_eq!(j.clear.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Wall", "Wall"]);
    // no cell of either plate may be filled
    for x in [2.5, 47.5] {
        let c = ((glam::DVec3::new(x, 10.0, 10.0) - q.origin) / j.cell).floor();
        let inside = (0..3).all(|k| c[k] >= 0.0 && (c[k] as usize) < q.dims[k]);
        assert!(!inside || q.clear[((c.z as usize) * q.dims[1] + c.y as usize) * q.dims[0] + c.x as usize], "{x}");
    }
}

fn keep(doc: &Document) -> Vec<JoinOutcome> {
    let sc = scene(doc);
    doc.joins[0].variants().iter().map(|v| construct_io::generative::work_out(&sc, doc, v, 0, &Default::default(), &mut |_| true).unwrap()).collect()
}

#[test]
fn every_combination_is_tried_once() {
    let (doc, _, _, _) = tie();
    let mut s = doc.joins[0].clone();
    assert_eq!(s.variants(), [s.clone()]);
    s.tries = Tries { materials: vec!["Steel".into(), "Aluminium 6061".into(), "Steel".into()], made: vec![Made::Unrestricted, Made::Sheet { axis: 1, cut: "0.2".into() }], members: vec!["5 mm".into(), "6 mm".into()], ..Default::default() };
    let v = s.variants();
    assert_eq!(v.len(), 2 * 2 * 2);
    assert!(v.iter().all(|v| v.tries.is_empty() && v.places == s.places) && (0..8).all(|i| !v[..i].contains(&v[i])));
    assert_eq!((v[7].material.as_str(), v[7].wishes.member.as_str(), &v[7].wishes.made), ("Aluminium 6061", "6 mm", &Made::Sheet { axis: 1, cut: "0.2".into() }));
}

/// A pull needs an area of F/σ. Aluminium 7075 is stronger than steel and lighter, so it wins in
/// weight; what cannot be done says why, and all of it stays with the design.
#[test]
fn outcomes_are_compared_and_kept() {
    let (mut doc, mut h, _, _) = tie();
    let mut joins = doc.joins.clone();
    joins[0].tries = Tries { materials: vec!["Steel".into(), "Aluminium 7075".into()], made: vec![], members: vec!["5 mm".into(), "1 mm".into()], ..Default::default() };
    h.apply(&mut doc, &Command::SetJoins { joins }).unwrap();
    let o = keep(&doc);
    assert_eq!(o.iter().map(|o| o.failed.contains("too coarse")).collect::<Vec<_>>(), [false, true, false, true]);
    let (steel, alu) = (&o[0], &o[2]);
    println!("{} g {:?}, {} g {:?}", steel.mass, steel.worst(), alu.mass, alu.worst());
    for (o, density, strength) in [(steel, 7.85, 250.0), (alu, 2.81, 503.0)] {
        // plates of 4,000 mm³ and 40 mm between of at least F/(σ/2)
        let least = 4000.0 + 40.0 * 10_000.0 / (strength / 2.0);
        assert!(o.holds && o.pieces == 1 && o.volume >= least, "{} {least}", o.volume);
        assert!((o.mass - o.volume * density / 1000.0).abs() < 1e-9);
        // the kept cells are the new part alone
        let s = o.shape.as_ref().unwrap();
        let new = s.cells().unwrap().iter().filter(|c| **c).count() as f64 * s.cell.powi(3);
        // the figures are those of the smooth part, which is closed and has about their volume
        println!("{new} cells, {} with the plates, {:?}", o.volume, o.smooth);
        assert!(o.smooth.is_some() && (o.volume / (new + 4000.0) - 1.0).abs() < 0.15, "{new} {}", o.volume);
        let m = construct_io::generative::outcome_mesh(&scene(&doc), &doc, o).unwrap();
        let a = construct_mesh::analyse(&m, 45.0);
        // it reaches into the plates by about a cell
        assert!(a.watertight() && a.volume > o.volume - 4000.0 && a.volume < o.volume, "{a:?} {}", o.volume);
    }
    assert!(alu.mass < steel.mass);
    assert!(!o[1].beats(steel) && !steel.beats(&o[1]));

    let before = construct_io::to_bytes(&doc).unwrap().len();
    h.apply(&mut doc, &Command::SetOutcomes { outcomes: o.clone() }).unwrap();
    let bytes = construct_io::to_bytes(&doc).unwrap();
    println!("the file: {before} {}", bytes.len());
    assert!(bytes.len() < before + 4000, "{before} {}", bytes.len());
    let back = construct_io::from_bytes(&bytes).unwrap();
    assert_eq!(back.outcomes, o);

    // up to date until something it was made of changes, and again when that is taken back
    let fresh = |doc: &Document| { let sc = scene(doc); doc.joins[0].variants().iter().zip(&o).map(|(v, o)| construct_io::generative::stamp(&sc, doc, v).unwrap() == o.stamp).collect::<Vec<_>>() };
    assert_eq!(fresh(&back), [true; 4]);
    h.apply(&mut doc, &Command::SetParam { name: "gap".into(), expr: "42 mm".into(), comment: String::new() }).unwrap();
    assert_eq!(fresh(&doc), [false; 4]);
    // the smooth shape is made from the study: not from another one, silently
    assert!(construct_io::generative::outcome_mesh(&scene(&doc), &doc, &o[0]).unwrap_err().contains("changed since"));
    assert!(construct_io::generative::outcome_cells(&o[0]).is_some());
    h.undo(&mut doc).unwrap();
    assert_eq!(fresh(&doc), [true; 4]);

    let csv = construct_io::generative::outcomes_csv(&o, &|o| Some(o.stamp.clone()));
    let lines: Vec<&str> = csv.split("\r\n").collect();
    assert_eq!((lines.len(), lines[5]), (6, ""));
    assert!(lines[1].starts_with("Tie,Steel,unrestricted,5 mm,holds,") && lines[2].contains("too coarse"), "{csv}");
}

/// How full the cells were is kept near the surface to a four-thousandth, and damage to it is seen.
#[test]
fn the_field_near_the_surface_is_kept() {
    let n = [20, 6, 5];
    let field: Vec<f32> = (0..600).map(|e| 1.0 - (e % 20) as f32 / 19.0).collect();
    let full: Vec<bool> = field.iter().map(|v| *v > 0.5).collect();
    let s = CellShape::new([0.0; 3], 1.0, n, &full).with_field(&field);
    for (e, (a, b)) in s.field().unwrap().iter().zip(&field).enumerate() {
        // cells 0 to 9 are full: those within three of cells 9 and 10 are kept
        let kept = (6..=13).contains(&(e % 20));
        assert!(if kept { (a - b).abs() <= 0.5 / 4095.0 + 1e-6 } else { *a == full[e] as u8 as f32 }, "{e}: {a} {b}");
    }
    let text = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<CellShape>(&text).unwrap(), s);
    let at = text.find("\"near\":\"").unwrap() + 8;
    for bad in [format!("{}{}", &text[..at], &text[at + 1..]), format!("{}*{}", &text[..at], &text[at + 1..]), format!("{}é{}", &text[..at], &text[at + 1..])] {
        assert!(serde_json::from_str::<CellShape>(&bad).unwrap().field().is_none(), "{bad}");
    }
}

#[test]
fn an_outcome_beats_another_only_if_it_is_nowhere_worse() {
    let o = |mass: f64, safety: f64, movement: f64| JoinOutcome { holds: true, mass, cases: vec![CaseFigures { stress: Some(1.0), safety: Some(safety), movement: Some(movement), ..Default::default() }], ..Default::default() };
    let a = o(10.0, 2.0, 0.1);
    assert!(a.beats(&o(11.0, 2.0, 0.1)) && a.beats(&o(10.0, 1.9, 0.1)) && a.beats(&o(10.0, 2.0, 0.2)));
    assert!(!a.beats(&a) && !a.beats(&o(11.0, 2.1, 0.1)) && !a.beats(&o(9.0, 1.0, 1.0)));
    let failed = JoinOutcome { holds: false, ..o(1.0, 9.0, 0.0) };
    assert!(!failed.beats(&a) && !a.beats(&failed));
    // what holds with coarse cells only beats nothing that holds with finer ones too, however light
    let with = |o: JoinOutcome, finer_holds| JoinOutcome { smooth: Some(Smoothed { fuller: 0.0, thicker: vec![], off: 0.0, finer: None, finer_holds, judge: String::new() }), ..o };
    let (sure, coarse) = (with(o(11.0, 2.0, 0.1), Some(true)), with(o(10.0, 2.0, 0.1), Some(false)));
    assert_eq!([sure.verdict(), coarse.verdict(), a.verdict(), failed.verdict()], [Verdict::Holds, Verdict::CoarseOnly, Verdict::CoarseTried, Verdict::No]);
    assert!(!coarse.beats(&sure) && !a.beats(&sure) && with(coarse.clone(), Some(true)).beats(&sure));
    assert!(construct_io::generative::outcomes_csv(&[coarse], &|_| None).contains(",holds with coarse cells only,"));
    // the worst of several cases counts
    let mut two = a.clone();
    two.cases.push(CaseFigures { stress: Some(1.0), safety: Some(1.5), movement: Some(0.05), ..Default::default() });
    assert_eq!(two.worst(), Some((1.5, 0.1)));
    assert!(a.beats(&two));
}

#[test]
fn cells_are_written_short_and_damage_is_seen() {
    let full: Vec<bool> = (0..60).map(|e| e % 7 < 3).collect();
    for f in [full, vec![true; 60], vec![false; 60]] {
        assert_eq!(CellShape::new([0.0; 3], 1.0, [3, 4, 5], &f).cells().unwrap(), f);
        assert!(CellShape::new([0.0; 3], 1.0, [3, 4, 5], &f).field().is_none(), "none was kept");
    }
    let shape = |runs: &str, dims: [usize; 3]| -> CellShape { serde_json::from_value(serde_json::json!({ "origin": [0, 0, 0], "cell": 1.0, "dims": dims, "runs": runs })).unwrap() };
    assert!(shape("3 5", [2, 2, 2]).cells().is_some());
    for s in [shape("3 4", [2, 2, 2]), shape("x", [2, 2, 2]), shape("", [2, 2, 2]), shape("ffffffffffffffff 9", [2, 2, 2]), shape("1", [usize::MAX, 2, 2])] {
        assert_eq!(s.cells(), None);
        let mut doc = Document::new("d");
        assert!(History::new().apply(&mut doc, &Command::SetOutcomes { outcomes: vec![JoinOutcome { shape: Some(s), ..Default::default() }] }).is_err());
    }
}

/// Timed by some steps of itself.
#[test]
fn a_step_is_timed() {
    let (doc, _, _, _) = tie();
    let t = construct_io::generative::time_a_step(&scene(&doc), &doc, &doc.joins[0], 0, &Default::default()).unwrap();
    assert!(t > 0.0 && t < 60.0, "{t}");
}

/// Works a study out as a form, adds its steps to the design and gives what comes of it.
fn made_solid(doc: &mut Document, h: &mut History, keep: bool) -> (construct_io::generative::SolidPart, Scene) {
    let study = doc.joins[0].clone();
    let sc = scene(doc);
    let (j, q, l) = construct_io::generative::join_study(&sc, doc, &study).unwrap();
    let r = construct_generative::lightest(&q.problem, &l, &Default::default(), &mut |_| true).unwrap();
    let t = std::time::Instant::now();
    let looks = std::cell::Cell::new(0);
    let p = construct_io::generative::into_solid(&sc, doc, (&study, &j, &q, &l), &r.outcome, keep, &Default::default(), &|d| { looks.set(looks.get() + 1); scene(d) }).unwrap();
    let f = &p.form;
    println!("cells {:.2} g, form {:.2} g, {} faces, off {:.2}, {:.1?} with {} tries, apart {:?}", r.mass, f.mass, f.cage.faces.len(), f.off, t.elapsed(), looks.get(), p.apart);
    h.apply_all(doc, "solid", &p.steps).unwrap();
    let sc = scene(doc);
    for (f, s) in &sc.status {
        assert!(s.errors.is_empty(), "{f}: {:?}", s.errors);
    }
    (p, sc)
}

fn volume(b: &construct_model::engine::SceneBody) -> f64 {
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let construct_model::engine::SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind else { panic!("no solid") };
    m.volume
}

/// The new part as a form of the design, joined with the bodies it lies between: one solid.
#[test]
fn a_joining_part_becomes_one_solid_with_its_places() {
    let (mut doc, mut h, a, _) = tie();
    let (f, sc) = made_solid(&mut doc, &mut h, false);
    assert!(f.form.holds && f.apart.is_none());
    let f = f.form;
    assert_eq!(sc.bodies.iter().map(|b| b.id).collect::<Vec<_>>(), [a]);
    let v = volume(&sc.bodies[0]);
    println!("{v} {}", f.volume);
    assert!((v / f.volume - 1.0).abs() < 0.02, "{v} {}", f.volume);
}

/// The places can stay as they are: then the solid has copies of them, and the study still fits.
#[test]
fn the_places_of_a_solid_can_be_kept() {
    let (mut doc, mut h, a, b) = tie();
    doc.joins[0].cell = "5".into();
    doc.joins[0].wishes = Wishes { made: Made::Unrestricted, member: "8 mm".into(), steps: 15, ..Default::default() };
    let sc = scene(&doc);
    let was = construct_io::generative::stamp(&sc, &doc, &doc.joins[0]).unwrap();
    let (p, sc) = made_solid(&mut doc, &mut h, true);
    assert_eq!((sc.bodies.len(), p.apart), (3, None));
    for id in [a, b] {
        assert!((volume(sc.body(id).unwrap()) - 2000.0).abs() < 1e-6);
    }
    let new = sc.bodies.iter().find(|s| s.id != a && s.id != b).unwrap();
    println!("{} {}", volume(new), p.form.volume);
    assert!((volume(new) / p.form.volume - 1.0).abs() < 0.05);
    assert_eq!(construct_io::generative::stamp(&sc, &doc, &doc.joins[0]).unwrap(), was);
}

/// Pads of points come out with their exact sides and holes, whichever way they look.
fn pads_are_exact(axis: u8, steps: u32) {
    let (mut doc, mut h) = (Document::new("pads"), History::new());
    let disc = |name: &str, at: [&str; 3]| JoinPlace { name: name.into(), spot: JoinSpot::Point { at: JoinPoint::At(at.map(String::from)), pad: Pad::Disc { axis, radius: "8".into(), thickness: "6".into(), hole: "3.3".into() } } };
    let study = JoinStudy {
        name: "Pads".into(),
        places: vec![disc("one", ["1", "2", "3"]), disc("two", ["41", "7", "5"])],
        cases: vec![JoinLoads { name: "a".into(), acts: vec![JoinAct { place: 0, hold: [true; 3], ..Default::default() }, JoinAct { place: 1, force: Some(three("300", "0", "-300")), ..Default::default() }], gravity: None, ..Default::default() }],
        room: JoinRoom::Round("5".into()),
        cell: "3".into(),
        wishes: Wishes { made: Made::Unrestricted, member: "6 mm".into(), steps, ..Default::default() },
        ..Default::default()
    };
    h.apply(&mut doc, &Command::SetJoins { joins: vec![study] }).unwrap();
    let (p, sc) = made_solid(&mut doc, &mut h, false);
    let f = p.form;
    assert_eq!((sc.bodies.len(), p.apart), (1, None));
    let v = volume(&sc.bodies[0]);
    println!("{axis}: {v} {}", f.volume);
    assert!((v / f.volume - 1.0).abs() < 0.05, "{v} {}", f.volume);
    // within its pad every corner of the mesh is outside the hole, and some lie on their walls
    let up = [glam::DVec3::X, glam::DVec3::Y, glam::DVec3::Z][axis as usize];
    for at in [glam::DVec3::new(1.0, 2.0, 3.0), glam::DVec3::new(41.0, 7.0, 5.0)] {
        let r: Vec<f64> = sc.bodies[0].mesh.positions.iter().map(|p| glam::DVec3::from(p.map(f64::from)) - at).filter(|d| d.dot(up).abs() < 3.01).map(|d| (d - up * d.dot(up)).length()).collect();
        println!("   nearest {:.4}, on the wall {}", r.iter().copied().fold(99.0, f64::min), r.iter().filter(|r| (**r - 3.3).abs() < 1e-3).count());
        assert!(r.iter().all(|r| *r > 3.299) && r.iter().filter(|r| (**r - 3.3).abs() < 1e-3).count() > 8);
    }
}

#[test]
#[ignore = "13 s without optimisation; along y is in the normal run"]
fn pads_of_a_solid_along_x() {
    pads_are_exact(0, 24);
}

#[test]
fn pads_of_a_solid_along_y() {
    pads_are_exact(1, 20);
}

#[test]
#[ignore = "11 s without optimisation; along y is in the normal run"]
fn pads_of_a_solid_along_z() {
    pads_are_exact(2, 30);
}

/// Where the kernel cannot join them the parts stay bodies of their own, and it is said why; a form it
/// finds a fault with is not used.
#[test]
fn a_solid_is_tried_before_it_is_used() {
    let (mut doc, _, _, _) = tie();
    doc.joins[0].cell = "5".into();
    doc.joins[0].wishes = Wishes { made: Made::Unrestricted, member: "8 mm".into(), steps: 15, ..Default::default() };
    let (study, sc) = (doc.joins[0].clone(), scene(&doc));
    let (j, q, l) = construct_io::generative::join_study(&sc, &doc, &study).unwrap();
    let r = construct_generative::lightest(&q.problem, &l, &Default::default(), &mut |_| true).unwrap();
    let make = |look: &dyn Fn(&Document) -> Scene| construct_io::generative::into_solid(&sc, &doc, (&study, &j, &q, &l), &r.outcome, false, &Default::default(), look);
    let fault = |sc: &mut Scene, f: FeatureId| sc.status.entry(f).or_default().errors.push("cannot be done".into());
    // the third new body is the one the others are joined to
    let joined = |d: &Document| d.features.iter().find(|f| matches!(f.kind, FeatureKind::Combine { .. })).map(|f| f.id);
    let form = |d: &Document| d.features.iter().find(|f| matches!(f.kind, FeatureKind::Form { .. })).map(|f| f.id).unwrap();
    let p = make(&|d| { let mut s = Scene::default(); if let Some(f) = joined(d) { fault(&mut s, f) }; s }).unwrap();
    assert_eq!(p.apart.as_deref(), Some("cannot be done"));
    assert_eq!(p.steps.len(), 1);
    // the first form is no good, the next is
    let looks = std::cell::Cell::new(0);
    let p = make(&|d| { looks.set(looks.get() + 1); let mut s = Scene::default(); if looks.get() < 3 { fault(&mut s, form(d)) }; s }).unwrap();
    assert_eq!((p.apart, p.steps.len(), looks.get()), (None, 2, 3));
    assert_eq!(make(&|d| { let mut s = Scene::default(); fault(&mut s, form(d)); s }).unwrap_err(), "cannot be done");
}

/// How many of different parts the kernel can make one solid of.
#[test]
#[ignore = "24 joins with the kernel, ten minutes optimised"]
fn many_parts_become_solids() {
    let (mut one, mut apart, mut none) = (0, vec![], vec![]);
    for n in 0..24 {
        let (mut doc, mut h) = (Document::new("many"), History::new());
        let t = |v: f64| format!("{v:.2}");
        let at = |i: usize| { let a = i as f64 * 2.1 + n as f64 * 0.37; [t(26.0 * a.cos()), t(26.0 * a.sin()), t((n * 7 + i * 5) as f64 % 17.0)] };
        let places: Vec<JoinPlace> = (0..2 + n % 3)
            .map(|i| {
                let p = at(i);
                let spot = match (n + i) % 3 {
                    0 => JoinSpot::Point { at: JoinPoint::At(p), pad: Pad::Ball { radius: "5".into() } },
                    1 => JoinSpot::Point { at: JoinPoint::At(p), pad: Pad::Disc { axis: (n % 3) as u8, radius: "8".into(), thickness: "6".into(), hole: "3.3".into() } },
                    _ => JoinSpot::Body(add(&mut doc, &mut h, ["10", "9", "8"], [&p[0], &p[1], &p[2]])),
                };
                JoinPlace { name: format!("p{i}"), spot }
            })
            .collect();
        let last = places.len() - 1;
        let mut acts: Vec<JoinAct> = (0..last).map(|place| JoinAct { place, hold: [true; 3], ..Default::default() }).collect();
        acts.push(JoinAct { place: last, force: Some(three("150", "0", "-300")), ..Default::default() });
        let study = JoinStudy { name: "Many".into(), places, cases: vec![JoinLoads { name: "a".into(), acts, gravity: None, ..Default::default() }], room: JoinRoom::Round("4".into()), cell: "2.5".into(), wishes: Wishes { made: Made::Unrestricted, member: "5 mm".into(), steps: 40, ..Default::default() }, ..Default::default() };
        h.apply(&mut doc, &Command::SetJoins { joins: vec![study.clone()] }).unwrap();
        let sc = scene(&doc);
        let (j, q, l) = construct_io::generative::join_study(&sc, &doc, &study).unwrap();
        let Ok(r) = construct_generative::lightest(&q.problem, &l, &Default::default(), &mut |_| true).inspect_err(|e| println!("{n}: {e}")) else { continue };
        let from = std::time::Instant::now();
        match construct_io::generative::into_solid(&sc, &doc, (&study, &j, &q, &l), &r.outcome, false, &Default::default(), &scene) {
            Ok(p) => {
                println!("{n}: {:.1} g, {} faces, off {:.2}, holds {} {}, {:.0?}: {}", p.form.mass, p.form.cage.faces.len(), p.form.off, r.holds, p.form.holds, from.elapsed(), p.apart.as_deref().unwrap_or("one solid"));
                match p.apart { None => one += 1, Some(w) => apart.push(format!("{n}: {w}")) }
            }
            Err(e) => none.push(format!("{n}: {e}")),
        }
    }
    println!("{one} one solid, {} apart, none {none:?}", apart.len());
    assert!(one >= 16, "{apart:?} {none:?}");
}

/// An outcome is out of date when its study has another stamp. This is the one version 0.1.0 made of the same design
/// before studies could have a temperature or a weight; and those have stamps of their own.
#[test]
fn the_stamp_of_an_older_design_stays() {
    let (doc, _, _, _) = tie();
    let of = |f: &dyn Fn(&mut JoinStudy)| { let mut d = doc.clone(); f(&mut d.joins[0]); construct_io::generative::stamp(&scene(&d), &d, &d.joins[0]).unwrap() };
    assert_eq!(of(&|_| ()), "47db435cf395e684");
    // as version 0.1.0 wrote these ways of making, and the stamps it made of them
    for (old, was) in OLD {
        let made: Made = serde_json::from_str(old).unwrap();
        assert_eq!(of(&|s| s.wishes.made = made.clone()), was, "{old} {made:?}");
    }
    // no warmer is no temperature
    assert_eq!(of(&|s| s.cases[0].rise = "0".into()), "47db435cf395e684");
    let all = [of(&|_| ()), of(&|s| s.cases[0].rise = "60".into()), of(&|s| (s.cases[0].rise, s.cases[0].yields) = ("60".into(), "200".into())), of(&|s| s.wishes.weighs = "60".into()), of(&|s| s.wishes.fills = "60".into())];
    assert!((0..5).all(|i| (0..i).all(|k| all[i] != all[k])), "{all:?}");
}

/// Warmer, and the strongest for its weight: asked for in the file and by expressions, kept with the outcome.
#[test]
fn a_join_is_asked_to_be_warm_or_strong() {
    let (mut doc, _, a, _) = tie();
    let base = JoinStudy { cell: "5".into(), wishes: Wishes { made: Made::Unrestricted, member: "8 mm".into(), steps: 25, ..Default::default() }, ..doc.joins[0].clone() };
    let mut run = |f: &dyn Fn(&mut JoinStudy)| {
        let mut s = base.clone();
        f(&mut s);
        doc.joins = vec![s.clone()];
        // the way through a file
        let text = serde_json::to_string(&doc.joins[0]).unwrap();
        assert_eq!(serde_json::from_str::<JoinStudy>(&text).unwrap(), s);
        (construct_io::generative::work_out(&scene(&doc), &doc, &s, 0, &Default::default(), &mut |_| true).unwrap(), text)
    };
    let (cold, text) = run(&|_| ());
    assert!(!["weighs", "fills", "rise", "yields"].iter().any(|w| text.contains(w)) && cold.cases[0].rise.is_none() && cold.cases[0].heat_alone.is_none());
    // what is held stands still, so the new part is pressed where it lies against it
    let (warm, _) = run(&|s| s.cases[0].rise = "gap / 2 mm".into());
    println!("{:?} {:?}", cold.cases, warm.cases);
    assert_eq!(warm.cases[0].rise, Some(20.0));
    assert!(warm.cases[0].heat_alone.is_some_and(|h| h > 1.0 && h < 200_000.0 * 12e-6 * 20.0 / 0.7));
    // a yield stress of its own counts in its place
    let (weak, _) = run(&|s| (s.cases[0].rise, s.cases[0].yields) = ("20".into(), "125".into()));
    let c = &weak.cases[0];
    assert!((c.safety.unwrap() * c.stress.unwrap() / 125.0 - 1.0).abs() < 1e-9);
    // the strongest: no safety factor is needed, and it is no heavier than asked
    let full = 60.0 * 30.0 * 30.0 * 7.85e-3;
    for (how, most) in [("g", 90.0), ("%", 0.25 * full)] {
        let (o, _) = run(&|s| { s.wishes.safety.clear(); if how == "g" { s.wishes.weighs = "90".into() } else { s.wishes.fills = "25".into() } });
        println!("{how}: {:.1} of {most:.1} g, {} {:?} {:?}", o.mass, o.failed, o.worst(), o.verdict());
        assert!(o.failed.is_empty() && o.holds && o.mass <= most * (1.0 + 1e-9) && o.mass > 0.85 * most, "{o:?}");
    }
    let (o, _) = run(&|s| (s.wishes.weighs, s.wishes.fills) = ("90".into(), "25".into()));
    assert!(o.failed.contains("given twice"));
    assert!(doc.joins[0].places.iter().any(|p| p.spot == JoinSpot::Body(a)));
}

/// Ways of making as version 0.1.0 wrote them, with the stamps it made of `tie` with each.
const OLD: [(&str, &str); 5] = [
    ("\"Any\"", "47db435cf395e684"),
    (r#"{"Printed":{"up":{"axis":2,"up":true},"overhang":"45 deg"}}"#, "56adf99062a92fa2"),
    (r#"{"Printed":{"up":{"axis":0,"up":false},"overhang":"60 deg"}}"#, "701ff0b12bd0e968"),
    (r#"{"Milled":{"from":[{"axis":2,"up":true},{"axis":2,"up":false}],"radius":"2 mm"}}"#, "e5e5bd124cdb5c1e"),
    (r#"{"Plate":{"axis":1}}"#, "fc09daf51153396a"),
];

/// An older design opens with what it said, in diameters and angles from the bed; and what it left open has to be given
/// before anything new is worked out.
#[test]
fn older_ways_of_making_are_read() {
    let read = |t: &str| serde_json::from_str::<Made>(t).unwrap();
    let z = |up| Way { axis: 2, up };
    assert_eq!(read(OLD[0].0), Made::Unrestricted);
    assert_eq!(read(OLD[1].0), Made::Printed { up: z(true), lowest: "45 deg".into(), across: String::new() });
    assert_eq!(read(OLD[3].0), Made::Milled { from: vec![z(true), z(false)], tool: "4 mm".into() });
    assert_eq!(read(OLD[4].0), Made::Sheet { axis: 1, cut: String::new() });
    let radius = |r: &str| read(&format!(r#"{{"Milled":{{"from":[{{"axis":2,"up":true}}],"radius":"{r}"}}}}"#));
    let tool = |t: &str| Made::Milled { from: vec![z(true)], tool: t.into() };
    assert_eq!([radius(""), radius("1.5"), radius("r + 1 mm")], [tool(""), tool("3"), tool("2 * (r + 1 mm)")]);
    let lean = |a: &str| match read(&format!(r#"{{"Printed":{{"up":{{"axis":2,"up":true}},"overhang":"{a}"}}}}"#)) { Made::Printed { lowest, .. } => lowest, _ => String::new() };
    assert_eq!([lean("60 deg"), lean("lean")], ["30 deg", "90 deg - (lean)"]);
    // what is written today is read as it is
    for m in [Made::Unset, Made::Unrestricted, tool("6 mm"), Made::Flat { from: z(true), tool: "6 mm".into() }, Made::Turned { axis: 0, tool: "6".into() }, Made::AnySide { tool: "6".into() }, Made::Printed { up: z(false), lowest: "30 deg".into(), across: "60".into() }, Made::Sheet { axis: 0, cut: "0.2".into() }, Made::Mould { axis: 1 }] {
        assert_eq!(serde_json::from_str::<Made>(&serde_json::to_string(&m).unwrap()).unwrap(), m);
    }
    assert_eq!([Made::Unset, tool(""), read(OLD[4].0), Made::Printed { up: z(true), lowest: String::new(), across: String::new() }, Made::Milled { from: vec![], tool: "6".into() }].map(|m| m.missing().is_some()), [true; 5]);
    assert!([Made::Unrestricted, tool("6"), Made::Mould { axis: 1 }].iter().all(|m| m.missing().is_none()));
}

/// Nothing is worked out before it is said how the part is made; with each way it is, and the outcome says how, and what
/// the finished part measures.
#[test]
fn every_way_of_making_is_asked_for_and_told() {
    let (mut doc, _, _, _) = tie();
    let run = |doc: &mut Document, made: Made, member: &str| {
        let s = JoinStudy { cell: "5".into(), wishes: Wishes { made, member: member.into(), steps: 12, ..Default::default() }, ..doc.joins[0].clone() };
        doc.joins = vec![s.clone()];
        construct_io::generative::work_out(&scene(doc), doc, &s, 0, &Default::default(), &mut |_| true).unwrap()
    };
    let z = Way { axis: 2, up: true };
    let printed = |lowest: &str, across: &str| Made::Printed { up: z, lowest: lowest.into(), across: across.into() };
    for (made, said) in [(Made::Unset, "choose how it will be made"), (Made::AnySide { tool: String::new() }, "diameter of the tool"), (Made::AnySide { tool: "0".into() }, "more than 0"), (printed("", ""), "lowest angle"), (printed("5 deg", ""), "Unrestricted"), (printed("91 deg", ""), "between 0"), (printed("45 deg", "120"), "share of the material"), (Made::Sheet { axis: 1, cut: String::new() }, "width of the cut")] {
        let o = run(&mut doc, made.clone(), "8 mm");
        assert!(o.failed.contains(said) && o.shape.is_none(), "{made:?}: {}", o.failed);
    }
    for (text, words, measured) in [
        ("cnc2d:+y=6", "CNC 2D from +y, tool 6 across", "straight along y"), ("cnc3:+z,-z=6", "CNC 3 axis from +z -z, tool 6 across", "a tool 6 mm across"), ("cnc4:x=6 mm", "CNC 4 axis round x, tool 6 mm across", "16 directions"),
        ("cnc5=6", "CNC 5 axis, tool 6 across", "26 directions"), ("print:+z=45,60%", "3D print, +z up, lowest angle 45 deg, 60 % strong across its layers", "45° from the bed"), ("sheet:y=0.2", "cut from a sheet through y, cut 0.2 wide", "straight along y"), ("mould:z", "two-part mould opening along z", "no draft"),
    ] {
        let made = construct_io::generative::made_of(text).unwrap();
        assert_eq!(construct_io::generative::made_words(&made), words);
        let o = run(&mut doc, made, "8 mm");
        println!("{text}: {:.1} g {:?} {:?}", o.mass, o.process, o.failed);
        assert!(o.failed.is_empty() && o.process.iter().any(|p| p.contains(measured)), "{text}: {} {:?}", o.failed, o.process);
        // kept with the design
        assert_eq!(serde_json::from_str::<construct_model::generative::JoinOutcome>(&serde_json::to_string(&o).unwrap()).unwrap(), o);
    }
    // without a machine nothing has to be said but how thick it came out, not even a thickness: it is what the cells can tell
    let o = run(&mut doc, Made::Unrestricted, "");
    assert!(o.failed.is_empty() && matches!(&o.process[..], [p] if p.starts_with("Its thinnest member is")), "{} {:?}", o.failed, o.process);
}

/// The volume of a mesh outside of boxes, in columns 0.2 mm apart along z.
fn outside(m: &construct_mesh::TriMesh, boxes: &[([f64; 3], [f64; 3])]) -> f64 {
    let (step, off) = (0.2, 0.0371);
    let mut columns = std::collections::BTreeMap::<(i64, i64), Vec<(f64, i32)>>::new();
    for t in 0..m.triangle_count() {
        let [a, b, c] = m.tri(t);
        let turn = |p: glam::DVec3, q: glam::DVec3, x: f64, y: f64| (q.x - p.x) * (y - p.y) - (q.y - p.y) * (x - p.x);
        let area = turn(a, b, c.x, c.y);
        if area == 0.0 {
            continue;
        }
        let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
        for i in ((lo.x - off) / step).ceil() as i64..=((hi.x - off) / step).floor() as i64 {
            for j in ((lo.y - off) / step).ceil() as i64..=((hi.y - off) / step).floor() as i64 {
                let (x, y) = (i as f64 * step + off, j as f64 * step + off);
                let w = [turn(b, c, x, y) / area, turn(c, a, x, y) / area, turn(a, b, x, y) / area];
                if w.iter().all(|w| *w >= 0.0) {
                    columns.entry((i, j)).or_default().push((w[0] * a.z + w[1] * b.z + w[2] * c.z, if area > 0.0 { -1 } else { 1 }));
                }
            }
        }
    }
    let mut sum = 0.0;
    for ((i, j), mut z) in columns {
        z.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (x, y) = (i as f64 * step + off, j as f64 * step + off);
        let mut deep = 0;
        for k in 0..z.len() - 1 {
            deep += z[k].1;
            if deep > 0 {
                let (from, to) = (z[k].0, z[k + 1].0);
                let hidden: f64 = boxes.iter().filter(|(l, h)| (l[0]..h[0]).contains(&x) && (l[1]..h[1]).contains(&y)).map(|(l, h)| (to.min(h[2]) - from.max(l[2])).max(0.0)).sum();
                sum += to - from - hidden;
            }
        }
    }
    sum * step * step
}

#[test]
fn what_is_outside_of_boxes_is_measured() {
    // a box of 10 by 10 by 10, a quarter of which is in another
    let m = construct_mesh::TriMesh { positions: (0..8).map(|i| [0, 1, 2].map(|k| if i >> k & 1 == 1 { 10.0 } else { 0.0 })).collect(), indices: vec![0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5] };
    assert!((construct_mesh::analyse(&m, 45.0).volume - 1000.0).abs() < 1e-6);
    assert!((outside(&m, &[]) - 1000.0).abs() < 1e-6 && (outside(&m, &[([5.0, -1.0, 5.0], [20.0, 20.0, 20.0])]) - 750.0).abs() < 1e-6);
}

/// A print that has to climb 20 mm in 44: made smooth it is no heavier than its cells, and both it and the solid keep the angle,
/// but for narrow strips where arches close. It came out at 298 g for 195 g of cells once, as all of it was made fuller for a few
/// places with too much stress, and the search shot far over for the same reason.
fn a_print_is_light(lowest: &str, most: f64, places_too: bool) {
    let (mut doc, mut h) = (Document::new("p"), History::new());
    let a = add(&mut doc, &mut h, ["6", "20", "10"], ["0", "0", "0"]);
    let b = add(&mut doc, &mut h, ["6", "20", "10"], ["50", "0", "20"]);
    let s = JoinStudy {
        name: "P".into(),
        places: vec![JoinPlace { name: "a".into(), spot: JoinSpot::Body(a) }, JoinPlace { name: "b".into(), spot: JoinSpot::Body(b) }],
        cases: vec![JoinLoads { name: "l".into(), acts: vec![JoinAct { place: 0, hold: [true; 3], ..Default::default() }, JoinAct { place: 1, force: Some(three("300", "0", "-1500")), ..Default::default() }], ..Default::default() }],
        room: JoinRoom::Round("5".into()),
        cell: "2".into(),
        wishes: Wishes { made: construct_io::generative::made_of(&format!("print:z={lowest}")).unwrap(), member: "4 mm".into(), steps: 250, ..Default::default() },
        places_too,
        ..Default::default()
    };
    doc.joins = vec![s.clone()];
    let sc = scene(&doc);
    let o = construct_io::generative::work_out(&sc, &doc, &s, 0, &Default::default(), &mut |_| true).unwrap();
    // the new part, and its two bodies of 1,200 mm³
    let cells = (o.shape.as_ref().unwrap().cells().unwrap().iter().filter(|c| **c).count() as f64 * 8.0 + 2400.0) * 7.85e-3;
    let how = o.smooth.clone().unwrap();
    println!("{lowest}: holds {}, cells {cells:.1} g, smooth {:.1} g, thicker in {} places, {:.0} s\n   {:?}", o.holds, o.mass, how.thicker.len(), o.seconds, o.process);
    assert!(o.holds && how.fuller == 0.0 && o.mass < 1.03 * cells && o.mass < most && !o.process_off);
    // the same shape again from what is kept, thicker places and all
    let bytes = serde_json::to_string(&o).unwrap();
    let back: JoinOutcome = serde_json::from_str(&bytes).unwrap();
    let mesh = construct_io::generative::outcome_mesh(&sc, &doc, &back).unwrap();
    let weight = |m: &construct_mesh::TriMesh| construct_mesh::analyse(m, 45.0).volume * 7.85e-3;
    // it reaches into the two bodies: what is outside them, and they, weigh what is told
    let whole = (outside(&mesh, &[([0.0, 0.0, 0.0], [6.0, 20.0, 10.0]), ([50.0, 0.0, 20.0], [56.0, 20.0, 30.0])]) + 2400.0) * 7.85e-3;
    println!("   mesh {:.2} g, outside the bodies and they {whole:.2} g, told {:.2} g", weight(&mesh), o.mass);
    assert!((whole - o.mass).abs() < 0.003 * o.mass, "{whole} {}", o.mass);
    let bare = JoinOutcome { smooth: Some(Smoothed { thicker: vec![], ..how.clone() }), ..back };
    assert_eq!(weight(&construct_io::generative::outcome_mesh(&sc, &doc, &bare).unwrap()) < weight(&mesh), !how.thicker.is_empty());
    doc.outcomes = vec![o.clone()];
    let p = construct_io::generative::outcome_solid(&sc, &doc, &o, false, &Default::default(), &|d| scene(d)).unwrap();
    println!("   solid {:.1} g {:?}", p.form.mass, p.measured);
    // the solid keeps the angle; that its places, which are not printed with it, would hang as one with it is told, and nothing else
    let (places, part): (Vec<_>, Vec<_>) = p.measured.iter().partition(|m| m.said.contains("as one with its places"));
    let (thin, part): (Vec<_>, Vec<_>) = part.into_iter().partition(|m| m.thinnest.is_some());
    // what the smooth part and the solid stand on is as thick as members have to be, but for the cell that smoothing can take
    let legs = [&mesh, &p.form.mesh].map(|m| cuts::thinnest_leg(m, -14.0, 28.0, 4.0));
    println!("   thinnest leg of the smooth part and of the solid {legs:?}, measured {:.1} and {thin:?}", o.thinnest);
    assert!(legs.iter().all(|l| l.is_none_or(|l| l.0 > 2.0)) && thin.len() == 1);
    // and nowhere, at no slant, is it thinner than smoothing and the measuring itself may take
    assert!(o.process.iter().any(|p| p.starts_with("Its thinnest member is")) && thin[0].keeps, "{} {thin:?}", o.thinnest);
    if places_too {
        assert!(places.iter().all(|m| !m.said.contains("hang in the air")), "{places:?}");
        return;
    }
    assert!(places.len() == 2 && places.iter().all(|m| m.supports));
    // (it is a cage of large faces and has no ridges: where arches close some patches of it are up to 3 mm wide, which is more than
    // counts as bridged. That is told as well)
    assert!(part.len() == 1 && part[0].off < 0.05 * construct_mesh::analyse(&p.form.mesh, 45.0).area, "{part:?}");
    assert!(p.form.holds && p.apart.is_none() && p.form.mass < 1.05 * cells);
}

#[test]
#[ignore = "a minute and a half optimised"]
fn a_print_from_30_degrees_is_light() {
    a_print_is_light("30", 80.0, false);
}

#[test]
#[ignore = "three minutes optimised"]
fn a_print_from_45_degrees_is_light() {
    a_print_is_light("45", 100.0, false);
}

#[test]
#[ignore = "three minutes optimised"]
fn a_print_with_its_places_stands_on_members() {
    a_print_is_light("45", 140.0, true);
}

#[test]
#[ignore = "three minutes optimised"]
fn a_print_from_60_degrees_is_light() {
    a_print_is_light("60", 110.0, false);
}

/// Results of searches that were kept with the program of e41c093 (0.1.0.240) open with the shape they had, to which their figures
/// belong, and say what their search lacked. New ones keep the new shape.
#[test]
fn kept_results_open_as_they_were() {
    let open = |n: &str| {
        let doc = construct_io::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(n)).unwrap();
        let sc = scene(&doc);
        (doc, sc)
    };
    let sizes = |m: &construct_mesh::TriMesh| { let a = construct_mesh::analyse(m, 45.0); (a.volume, a.area) };
    let (doc, sc) = open("kept-by-0.1.0.240.construct");
    let o = &doc.outcomes[0];
    assert!(o.smoothing == 0 && (o.mass - 91.54).abs() < 0.01 && construct_io::generative::stamp_now(&sc, &doc, o).as_ref() == Some(&o.stamp));
    let was = construct_io::generative::outcome_mesh(&sc, &doc, o).unwrap();
    // (to the last triangle, on every computer)
    assert!((sizes(&was).0 - 5252.9).abs() < 0.1 && (sizes(&was).1 - 4013.5).abs() < 0.1 && was.triangle_count() == 22186, "{:?} {}", sizes(&was), was.triangle_count());
    // its places are bodies: they are whole in the finished part, and no cells of them are kept to count
    assert_eq!(construct_io::generative::older(&sc, &doc, o), None);
    // marked as of the versions after that, it is made their way, and stays so when it is saved
    let new = JoinOutcome { smoothing: 1, ..o.clone() };
    let now = construct_io::generative::outcome_mesh(&sc, &doc, &new).unwrap();
    assert!((sizes(&now).0 - 5266.0).abs() < 0.1 && (sizes(&now).1 - 4070.2).abs() < 0.1, "{:?}", sizes(&now));
    // from 0.1.0.253 on there is as much of it as of its cells: faint streaks that fell off later had been counted as part of it, and
    // it came out thinner. Then the steps are evened out: as much of it, with less of a surface
    let [clean, even] = [2, 3].map(|smoothing| sizes(&construct_io::generative::outcome_mesh(&sc, &doc, &JoinOutcome { smoothing, ..o.clone() }).unwrap()));
    let cells = o.shape.as_ref().unwrap().cells().unwrap().iter().filter(|c| **c).count() as f64 * o.shape.as_ref().unwrap().cell.powi(3);
    println!("cells {cells:.1}, streaks counted {:.1}, clean {:.1}, even {:.1}", sizes(&now).0, clean.0, even.0);
    assert!((clean.0 - cells).abs() < 0.5 * (sizes(&now).0 - cells).abs(), "{cells} {clean:?}");
    assert!((even.0 / clean.0 - 1.0).abs() < 0.01 && even.1 < 0.97 * clean.1, "{clean:?} {even:?}");
    let text = serde_json::to_string(&new).unwrap();
    assert!(text.contains("smoothing") && !serde_json::to_string(o).unwrap().contains("smoothing") && serde_json::from_str::<JoinOutcome>(&text).unwrap() == new);
    // pads on points: of the foot's 200 cells the search had 37, of the top's 188
    let (doc, sc) = open("pads-by-0.1.0.240.construct");
    let o = &doc.outcomes[0];
    let a = construct_io::generative::older(&sc, &doc, o).unwrap();
    assert!(!a.useless && a.said.contains("lacked 82 % of foot, 6 % of top") && a.said.contains("The finished part has all of it"), "{}", a.said);
    // and it has: both pads are whole in it
    let (_, q, _) = construct_io::generative::join_study(&sc, &doc, &doc.joins[0]).unwrap();
    let there = construct_fea::cells_inside(&construct_io::generative::outcome_mesh(&sc, &doc, o).unwrap(), q.origin, q.problem.cell, q.dims);
    assert!(q.places.iter().all(|p| p.iter().zip(&there).all(|(p, t)| !p || *t)));
    // one that was left in cells has not, and must not be used
    let cells = JoinOutcome { smooth: None, ..o.clone() };
    let a = construct_io::generative::older(&sc, &doc, &cells).unwrap();
    assert!(a.useless && a.said.contains("82 % of foot, 6 % of top hangs in the air and is MISSING"), "{}", a.said);
    // when what it was made from is gone, nothing can be counted
    let gone = JoinOutcome { stamp: "0".into(), ..cells.clone() };
    assert!(construct_io::generative::older(&sc, &doc, &gone).unwrap().said.contains("Work it out again before you use it"));
    assert_eq!(construct_io::generative::older(&sc, &doc, &JoinOutcome { smoothing: 1, ..cells }), None);
}

/// Nobody says what it has to carry: four shapes to choose from, stiff every way, and no word of how strong they are.
fn joined_without_loads(cell: &str, steps: u32, which: &[usize]) {
    let (mut doc, _, _, _) = tie();
    let s = JoinStudy { unloaded: true, cases: vec![], cell: cell.into(), wishes: Wishes { made: Made::Milled { from: vec![Way { axis: 2, up: true }, Way { axis: 2, up: false }], tool: "6 mm".into() }, safety: String::new(), fills: "30".into(), member: "8 mm".into(), steps, ..Default::default() }, ..doc.joins[0].clone() };
    doc.joins = vec![s.clone()];
    let text = serde_json::to_string(&s).unwrap();
    assert!(serde_json::from_str::<JoinStudy>(&text).unwrap() == s && !serde_json::to_string(&JoinStudy::default()).unwrap().contains("unloaded"));
    let v = s.variants();
    assert_eq!(v.iter().map(|v| (v.wishes.fills.as_str(), v.wishes.member.as_str())).collect::<Vec<_>>(), [("30", "8 mm"), ("30", "4.8 mm"), ("16.5", "8 mm"), ("16.5", "4.8 mm")]);
    let sc = scene(&doc);
    // each place is held in turn, and pushed and turned along three axes: all alike, every turn a push at half the size of it all
    let (j, _, l) = construct_io::generative::join_study(&sc, &doc, &v[0]).unwrap();
    assert!(j.cases.len() == 12 && l.once && l.weighs == Some(construct_generative::Most::Share(0.3)));
    let size = |c: &construct_generative::JoinCase| match &c.pushes[0].1 { construct_generative::Push::Force { force, moment, .. } => (force.length(), moment.length()), _ => (0.0, 0.0) };
    let (f, m) = (size(&j.cases[0]).0, size(&j.cases[1]).1);
    assert!(f > 0.0 && (m / f - 0.5 * glam::DVec3::new(50.0, 20.0, 20.0).length()).abs() < 1e-9 && (0..12).all(|i| size(&j.cases[i]) == if i % 2 == 0 { (f, 0.0) } else { (0.0, m) }));
    let all: Vec<JoinOutcome> = which.iter().map(|i| construct_io::generative::work_out(&sc, &doc, &v[*i], 0, &Default::default(), &mut |_| true).unwrap()).collect();
    for o in &all {
        println!("{:.1} g {} {} | {} {:?}", o.mass, o.wishes.fills, o.wishes.member, o.verdict().words(), o.process);
        assert!(o.failed.is_empty() && o.holds && o.pieces == 1 && o.unloaded, "{}", o.failed);
        // no figure of a made-up load anywhere
        assert!(o.cases.is_empty() && o.worst().is_none() && o.verdict() == Verdict::Unknown && o.asked().starts_with("no loads were given"));
        assert!(o.smooth.as_ref().is_some_and(|s| s.finer.is_none() && s.finer_holds.is_none()) && !serde_json::to_string(o).unwrap().contains("safety\":2"));
        assert!(!all.iter().any(|q| q.beats(o)));
    }
    assert!(all.last().unwrap().mass < 0.8 * all[0].mass);
    // as stiff to the one side as to the other, as the places are alike: the shape is nearly the same turned round
    let c = all[0].shape.as_ref().unwrap();
    let (n, cells) = (c.dims, c.cells().unwrap());
    let differ = (0..cells.len()).filter(|e| { let (i, j, k) = (e % n[0], e / n[0] % n[1], e / n[0] / n[1]); cells[*e] != cells[(k * n[1] + j) * n[0] + n[0] - 1 - i] }).count();
    assert!(differ * 10 < cells.iter().filter(|c| **c).count(), "{differ}");
    // how much it may take has to be said, and how it is made
    let no = |f: &dyn Fn(&mut JoinStudy)| { let mut s = v[0].clone(); f(&mut s); construct_io::generative::work_out(&sc, &doc, &s, 0, &Default::default(), &mut |_| true).unwrap().failed };
    assert!(no(&|s| s.wishes.fills.clear()).contains("how much of its room") && no(&|s| s.wishes.moves = "1 mm".into()).contains("leave those limits out") && no(&|s| s.wishes.made = Made::Unset).contains("choose how it will be made"));
}

#[test]
fn places_are_joined_without_loads() {
    joined_without_loads("5", 60, &[0, 2]);
}

#[test]
#[ignore = "a minute and a half optimised"]
fn four_shapes_without_loads() {
    joined_without_loads("3.2", 30, &[0, 1, 2, 3]);
}

/// Two rods end to end with a third across between them: the new part goes from face to face round the third and keeps the
/// distance that is asked for. The third is a body of the design, or an area that is only said in the study.
fn goes_round(by_area: bool) {
    let (mut doc, mut h) = (Document::new("round"), History::new());
    let mut rod = |r: &str, long: &str, plane, at: [&str; 3]| {
        let kind = FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: r.into(), height: long.into() }, plane: PlaneRef::Origin(plane), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] };
        BodyId(h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0)
    };
    let (left, right) = (rod("8", "10", OriginPlane::YZ, ["0", "0", "-10"]), rod("8", "10", OriginPlane::YZ, ["0", "0", "60"]));
    let across = rod("10", "50", OriginPlane::XZ, ["30", "0", "-25"]);
    let face = |b: BodyId, end: &str| JoinSpot::Faces(vec![FaceRef { body: b, name: format!("{}:{end}", b.0), hint: None }]);
    let study = JoinStudy {
        name: "Round".into(),
        places: vec![JoinPlace { name: "left".into(), spot: face(left, "top") }, JoinPlace { name: "right".into(), spot: face(right, "bottom") }],
        cases: vec![JoinLoads { name: "push".into(), acts: vec![JoinAct { place: 0, hold: [true; 3], ..Default::default() }, JoinAct { place: 1, force: Some(three("0", "0", "-300")), ..Default::default() }], ..Default::default() }],
        room: JoinRoom::Round("20".into()),
        cell: "2.5".into(),
        wishes: Wishes { made: Made::Unrestricted, member: "6".into(), steps: 80, ..Default::default() },
        ..Default::default()
    };
    let sc = scene(&doc);
    let body = JoinStudy { clear: vec![JoinClear { body: across, distance: "2".into() }], ..study.clone() };
    let area = JoinStudy { areas: vec![JoinArea { name: "bolt".into(), at: three("30", "0", "0"), shape: AreaShape::Cylinder { axis: 1, radius: "10 + 2".into(), length: "50 + 2 * 2".into() } }], ..study.clone() };
    // how far a point is from the rod: known, and not asked of what made the part
    let off = |p: glam::DVec3| { let (r, l) = ((p.x - 30.0).hypot(p.z) - 10.0, p.y.abs() - 25.0); if r.max(l) < 0.0 { r.max(l) } else { r.max(0.0).hypot(l.max(0.0)) } };
    let nearest = |s: &JoinStudy| {
        let doc = Document { joins: vec![s.clone()], ..doc.clone() };
        let o = construct_io::generative::work_out(&sc, &doc, s, 0, &Default::default(), &mut |_| true).unwrap();
        let m = construct_io::generative::outcome_mesh(&sc, &doc, &o).unwrap();
        let a = construct_mesh::analyse(&m, 45.0);
        assert!(o.holds && a.watertight() && a.components == 1, "{o:?}");
        // over every triangle, and not only at its corners
        let near = (0..m.triangle_count()).flat_map(|t| { let [a, b, c] = m.tri(t); (0..=4).flat_map(move |i| (0..=4 - i).map(move |j| (a * f64::from(i) + b * f64::from(j) + c * f64::from(4 - i - j)) / 4.0)) }).map(off).fold(f64::INFINITY, f64::min);
        println!("{:.2} g, {near:.3} mm from it", o.mass);
        near
    };
    // the straight way from face to face goes through its middle
    assert!(off(glam::DVec3::X * 30.0) == -10.0);
    assert!((1.99..6.0).contains(&nearest(if by_area { &area } else { &body })));
}

#[test]
fn a_part_goes_round_an_area() {
    goes_round(true);
}

#[test]
#[ignore = "a minute optimised"]
fn a_part_goes_round_a_body() {
    goes_round(false);
}

/// Every kind of area has the size that is said, is closed, looks outwards, and holds all of the true shape.
#[test]
fn an_area_is_as_large_as_it_is_said_to_be() {
    let sc = scene(&Document::new("x"));
    let of = |shape| construct_io::generative::area(&sc, &JoinArea { name: "a".into(), at: three("10", "20", "30"), shape });
    let pi = std::f64::consts::PI;
    let cylinder = |axis| AreaShape::Cylinder { axis, radius: "5".into(), length: "12".into() };
    for (shape, volume, half) in [
        (AreaShape::Box { size: three("2", "4", "2 * 3") }, 48.0, [1.0, 2.0, 3.0]),
        (cylinder(0), pi * 300.0, [6.0, 5.0, 5.0]),
        (cylinder(1), pi * 300.0, [5.0, 6.0, 5.0]),
        (cylinder(2), pi * 300.0, [5.0, 5.0, 6.0]),
        (AreaShape::Ball { radius: "5".into() }, pi * 500.0 / 3.0, [5.0; 3]),
    ] {
        let m = of(shape.clone()).unwrap();
        let a = construct_mesh::analyse(&m, 45.0);
        assert!(a.watertight() && a.volume >= volume * (1.0 - 1e-6) && a.volume < volume * 1.004, "{shape:?}: {} for {volume}", a.volume);
        for k in 0..3 {
            let reach = m.positions.iter().map(|p| (f64::from(p[k]) - [10.0, 20.0, 30.0][k]).abs()).fold(0.0, f64::max);
            assert!((reach / half[k] - 1.0).abs() < 2e-3 && reach > half[k] - 1e-5, "{shape:?} {k}: {reach}");
        }
        // no corner and no middle of a side is within a round one
        if let AreaShape::Ball { .. } = shape {
            let least = (0..m.triangle_count()).map(|t| { let [a, b, c] = m.tri(t); ((a + b + c) / 3.0 - glam::DVec3::new(10.0, 20.0, 30.0)).length() }).fold(f64::INFINITY, f64::min);
            assert!(least > 4.999, "{least}");
        }
    }
    for bad in [AreaShape::Ball { radius: "0".into() }, AreaShape::Box { size: three("1", "-1", "1") }, AreaShape::Ball { radius: String::new() }] {
        assert!(of(bad).unwrap_err().starts_with("a: its "));
    }
}
