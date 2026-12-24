//! Studies that join places, saved in a design and worked out from it.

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
        cases: vec![JoinLoads { name: "pull".into(), acts: vec![JoinAct { place: 0, hold: [true; 3], ..Default::default() }, JoinAct { place: 1, force: Some(three("10000", "0", "0")), ..Default::default() }], gravity: None }],
        room: JoinRoom::Round("5".into()),
        cell: "gap / 16".into(),
        wishes: Wishes { member: "5 mm".into(), steps: 40, ..Default::default() },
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
        ("x, y or z", no(&|j| j[0].wishes.made = Made::Plate { axis: 3 })),
    ] {
        assert!(e.contains(said), "{said}: {e}");
    }
    // the wishes for the lightest shape of a part likewise
    let study = LightestStudy { solid: vec![a], wishes: Wishes { member: "4 mm".into(), ..Default::default() }, ..Default::default() };
    h.apply(&mut doc, &Command::SetLightest { study: Some(study.clone()) }).unwrap();
    assert_eq!(doc.lightest, Some(study));
    h.undo(&mut doc).unwrap();
    assert_eq!(doc.lightest, None);
    let bad = LightestStudy { wishes: Wishes { member: "4 mm)".into(), ..Default::default() }, ..Default::default() };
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
    s.tries = Tries { materials: vec!["Steel".into(), "Aluminium 6061".into(), "Steel".into()], made: vec![Made::Any, Made::Plate { axis: 1 }], members: vec!["5 mm".into(), "6 mm".into()] };
    let v = s.variants();
    assert_eq!(v.len(), 2 * 2 * 2);
    assert!(v.iter().all(|v| v.tries.is_empty() && v.places == s.places) && (0..8).all(|i| !v[..i].contains(&v[i])));
    assert_eq!((v[7].material.as_str(), v[7].wishes.member.as_str(), &v[7].wishes.made), ("Aluminium 6061", "6 mm", &Made::Plate { axis: 1 }));
}

/// A pull needs an area of F/σ. Aluminium 7075 is stronger than steel and lighter, so it wins in
/// weight; what cannot be done says why, and all of it stays with the design.
#[test]
fn outcomes_are_compared_and_kept() {
    let (mut doc, mut h, _, _) = tie();
    let mut joins = doc.joins.clone();
    joins[0].tries = Tries { materials: vec!["Steel".into(), "Aluminium 7075".into()], made: vec![], members: vec!["5 mm".into(), "1 mm".into()] };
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
    assert!(lines[1].starts_with("Tie,Steel,any way,5 mm,holds,") && lines[2].contains("too coarse"), "{csv}");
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
    let with = |o: JoinOutcome, finer_holds| JoinOutcome { smooth: Some(Smoothed { fuller: 0.0, off: 0.0, finer: None, finer_holds }), ..o };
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
