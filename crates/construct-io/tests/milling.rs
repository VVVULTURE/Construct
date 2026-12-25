//! Milling setups of real designs, worked out to the programs and read back.

use construct_io::milling::{Milled, file_names, job};
use construct_model::command::{Command, History};
use construct_model::engine::Engine;
use construct_model::milling::*;
use construct_model::*;
use construct_slice::tools::Post;
use glam::DVec3;

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e
}

fn block(doc: &mut Document, h: &mut History, at: [&str; 3], size: [&str; 3], op: BodyOp, on: Option<BodyId>) -> BodyId {
    let [x, y, z] = size.map(String::from);
    let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x, y, z }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets: on.into_iter().collect() };
    BodyId(h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0)
}

/// A plate of 60 x 40 x 12 off the origin, with a pocket 4 deep from above and a step from below;
/// and a block beside it to hold it.
fn plate() -> (Document, History, BodyId, BodyId) {
    let (mut doc, mut h) = (Document::new("Plate"), History::new());
    h.apply(&mut doc, &Command::SetParam { name: "spare".into(), expr: "3 mm".into(), comment: String::new() }).unwrap();
    let a = block(&mut doc, &mut h, ["100", "50", "20"], ["60", "40", "12"], BodyOp::NewBody, None);
    block(&mut doc, &mut h, ["110", "60", "28"], ["30", "20", "4"], BodyOp::Cut, Some(a));
    block(&mut doc, &mut h, ["100", "50", "20"], ["15", "40", "5"], BodyOp::Cut, Some(a));
    let b = block(&mut doc, &mut h, ["80", "60", "0"], ["8", "20", "25"], BodyOp::NewBody, None);
    (doc, h, a, b)
}

fn cutter(number: u32, diameter: f64) -> Cutter {
    Cutter { name: format!("{diameter} mm"), diameter, flute_length: 30.0, number, ..Default::default() }
}

fn top(fixture: BodyId) -> MillSetup {
    let op = |id, name: &str, kind| MillOperation { id, name: name.into(), cutter: cutter(1, 6.0), kind, ..Default::default() };
    MillSetup {
        id: 1,
        name: "Top".into(),
        fixtures: vec![fixture],
        stock: Stock::Around { side: "spare".into(), above: "1 mm".into(), below: String::new() },
        operations: vec![op(1, "Clear", MillKind::Clear(Clear::default())), op(2, "Walls", MillKind::Walls(Walls::default()))],
        ..Default::default()
    }
}

fn bottom() -> MillSetup {
    MillSetup { id: 2, name: "Bottom".into(), stock: Stock::LeftBy(1), up: Up::Along { axis: OriginAxis::Z, against: true }, zero: Zero::Part([Side::Middle, Side::Middle, Side::High]), wcs: 55, fixtures: vec![], ..top(BodyId(FeatureId(0), 0)) }
}

fn mill(doc: &mut Document, h: &mut History, setups: Vec<MillSetup>, name: &str, post: Post) -> Result<Milled, String> {
    h.apply(doc, &Command::SetMillSetups { setups }).unwrap();
    let mut e = engine();
    let scene = e.recompute(doc);
    job(doc, &scene, &mut e, name)?.work(post)
}

fn lowest(text: &str) -> f64 {
    text.lines().filter(|l| l.starts_with("G1 ")).flat_map(|l| l.split_whitespace().filter_map(|w| w.strip_prefix('Z'))).map(|z| z.parse::<f64>().unwrap()).fold(f64::INFINITY, f64::min)
}

#[test]
fn both_sides_of_a_plate() {
    let (mut doc, mut h, _, clamp) = plate();
    // the block that holds it is no part, though it is shown and none was named
    let m = mill(&mut doc, &mut h, vec![top(clamp), bottom()], "top", Post::Generic).unwrap();
    let text = &m.work.programs[0].text;
    assert_eq!((m.work.part[1] - m.work.part[0]).round(), DVec3::new(60.0, 40.0, 12.0));
    // zero is the front left corner on top of a stock of 66 x 46 x 13
    assert!((m.to.transform_point3(DVec3::new(97.0, 47.0, 33.0))).length() < 1e-6);
    assert!((lowest(text) + 13.0).abs() < 1e-6, "{}", lowest(text));
    assert_eq!((m.zero.as_str(), m.up.as_str()), ("the front left corner of the stock, at the top", "+Z of the design"));
    assert!(text.contains("(Plate: Top)") && text.contains("(zero, G54: the front left corner of the stock, at the top)") && text.contains("(up: +Z of the design)") && text.contains("\nG54\n"), "{}", &text[..400]);
    // the step below is still full
    assert!((m.work.left.volume() - 60.0 * 40.0 * 12.0 + 30.0 * 20.0 * 4.0).abs() < 400.0, "{}", m.work.left.volume());

    let m = mill(&mut doc, &mut h, vec![top(clamp), bottom()], "Bottom", Post::Generic).unwrap();
    // X stays, Y and Z are turned over; zero is the middle of the part's underside
    assert!((m.to.transform_point3(DVec3::new(130.0, 70.0, 20.0))).length() < 1e-6);
    assert!((m.to.transform_vector3(DVec3::Y) + DVec3::Y).length() < 1e-9);
    assert_eq!((m.up.as_str(), m.right.as_str(), m.back.as_str()), ("-Z of the design", "+X of the design", "-Y of the design"));
    assert!(m.work.left.rest < 1e-3 && m.work.left.gouge < 1e-3, "{} {}", m.work.left.rest, m.work.left.gouge);
    assert!(m.work.programs[0].text.contains("\nG55\n"));

    // what is wrong with the first is wrong with the second
    let mut bad = top(clamp);
    bad.operations.iter_mut().for_each(|o| o.cutter.flute_length = 5.0);
    let e = mill(&mut doc, &mut h, vec![bad, bottom()], "Bottom", Post::Generic).unwrap_err();
    assert!(e.starts_with("Top: Clear: the cut is 13.0 mm deep"), "{e}");
}

#[test]
fn up_may_be_a_face_and_zero_a_point() {
    let (mut doc, mut h, plate, _) = plate();
    let mut e = engine();
    let scene = e.recompute(&doc);
    // the side of the plate that looks along +X
    let faces = &scene.body(plate).unwrap().face_names;
    let side = faces.iter().map(|n| FaceRef { body: plate, name: n.clone(), ..face_ref(plate, n) }).find(|f| e.flat_face(f).is_ok_and(|(c, n)| n.x > 0.99 && c.x > 159.0)).unwrap();
    let setup = |turned: &str| MillSetup {
        up: Up::Face(side.clone()),
        turned: turned.into(),
        bodies: vec![plate],
        zero: Zero::Point(AlignOn::Place { place: ["160", "50", "spare"].map(String::from) }),
        operations: vec![MillOperation { id: 1, name: "Round it".into(), cutter: Cutter { flute_length: 70.0, ..cutter(1, 8.0) }, kind: MillKind::Clear(Clear { bottom: "-10 mm".into(), ..Default::default() }), ..Default::default() }],
        fixtures: vec![],
        ..top(plate)
    };
    let m = mill(&mut doc, &mut h, vec![setup("")], "Top", Post::Generic).unwrap();
    assert!(m.to.transform_point3(DVec3::new(160.0, 50.0, 3.0)).length() < 1e-6);
    assert!((m.to.transform_vector3(DVec3::X) - DVec3::Z).length() < 1e-9);
    assert_eq!((m.up.as_str(), m.zero.as_str(), m.right.as_str(), m.back.as_str()), ("+X of the design, the way the face picked looks", "the point picked in the design", "+Y of the design", "+Z of the design"));
    assert!((lowest(&m.work.programs[0].text) + 10.0).abs() < 1e-6);
    let m = mill(&mut doc, &mut h, vec![setup("90 deg")], "Top", Post::Generic).unwrap();
    assert_eq!((m.right.as_str(), m.back.as_str()), ("+Z of the design", "-Y of the design"));

    // a face that is gone is no way up
    let mut gone = setup("");
    gone.up = Up::Face(FaceRef { name: "nothing".into(), ..face_ref(plate, "nothing") });
    let e = mill(&mut doc, &mut h, vec![gone], "Top", Post::Generic).unwrap_err();
    assert!(e.starts_with("Top: what is up: "), "{e}");
}

fn face_ref(body: BodyId, name: &str) -> FaceRef {
    serde_json::from_value(serde_json::json!({ "body": body, "name": name })).unwrap()
}

#[test]
fn a_sheet_says_where_zero_is_and_what_is_up() {
    let (mut doc, mut h, _, clamp) = plate();
    let mut s = top(clamp);
    s.operations[1].cutter = cutter(4, 4.0);
    s.operations.push(MillOperation { id: 9, name: "Not now".into(), off: true, ..Default::default() });
    let m = mill(&mut doc, &mut h, vec![s], "Top", Post::Grbl).unwrap();
    let files: Vec<String> = file_names(std::path::Path::new("a/plate.nc"), m.work.programs.len()).iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(files, ["plate-1.nc", "plate-2.nc"]);
    let html = m.sheet("Plate", Post::Grbl.label(), &files);
    for want in ["<h1>Plate: Top</h1>", "<td>G54</td>", "<td>the front left corner of the stock, at the top</td>", "<td>+Z of the design</td>", "<td>66.00 × 46.00 × 13.00 mm</td>", "<td>on top of the stock</td>", "<td>on the left side of the stock</td>", "<td>T4</td>", "<td>plate-2.nc</td>", "After a change of cutter set Z0 again", "or what holds it", "From the front"] {
        assert!(html.contains(want), "{want} not in {html}");
    }
    assert!(!html.contains("Not now") && !html.contains("NaN") && !html.contains("inf"));
    if let Some(to) = std::env::var_os("CONSTRUCT_SHEET") {
        std::fs::write(to, html).unwrap();
    }
}

#[test]
fn what_cannot_be_milled_is_said() {
    let (mut doc, mut h, plate, clamp) = plate();
    let mut says = |why: &str, name: &str, change: &dyn Fn(&mut MillSetup)| {
        let mut s = top(clamp);
        change(&mut s);
        let e = mill(&mut doc, &mut h, vec![s], name, Post::Generic).unwrap_err();
        assert!(e.contains(why), "{e}, not {why}");
    };
    says("there is no milling setup 'Side'; there are: Top", "Side", &|_| {});
    says("no operation is on", "Top", &|s| s.operations.iter_mut().for_each(|o| o.off = true));
    says("the part: body f77.0 is not there any more", "Top", &|s| s.bodies = vec![BodyId(FeatureId(77), 0)]);
    says("Clear: the stepdown is not given", "Top", &|s| s.operations[0].kind = MillKind::Clear(Clear { stepdown: String::new(), ..Default::default() }));
    says("Walls: the stepdown has to be more than 0", "Top", &|s| s.operations[1].kind = MillKind::Walls(Walls { stepdown: "spare - 3 mm".into(), ..Default::default() }));
    says("the part is not inside the stock", "Top", &|s| s.stock = Stock::Body(clamp_of(s)));
    says("the part is not inside the stock", "Top", &|s| s.stock = Stock::Cylinder { diameter: "50 mm".into(), height: "20 mm".into(), at: Side::Low });
    says("the stock's sizes have to be more than 0", "Top", &|s| s.stock = Stock::Box { size: ["70 mm".into(), "0 mm".into(), "20 mm".into()], at: Default::default() });
    says("rapid moves have to go over the stock", "Top", &|s| s.clearance = "0 mm".into());
    says("this version cannot read it", "Top", &|s| s.unread = Some(serde_json::json!({ "id": 1, "name": "Top" })));
    let _ = plate;
}

fn clamp_of(s: &mut MillSetup) -> BodyId {
    s.fixtures.remove(0)
}

/// Tabs from the design to the program: their sizes may name parameters, and a design without them is kept as before.
#[test]
fn tabs_come_from_the_design() {
    let (mut doc, mut h, _, clamp) = plate();
    let cut = |w: Walls| {
        let mut s = top(clamp);
        (s.fixtures, s.bodies) = (vec![], vec![plate().2]);
        s.stock = Stock::Around { side: "20 mm".into(), above: String::new(), below: String::new() };
        s.operations = vec![MillOperation { id: 1, name: "Out".into(), cutter: cutter(1, 6.0), kind: MillKind::Walls(w), ..Default::default() }];
        s
    };
    let four = Walls { tabs: 4, tab_width: "2 * spare".into(), tab_height: "2 mm".into(), ..Default::default() };
    let w = mill(&mut doc, &mut h, vec![cut(four.clone())], "Top", Post::Generic).unwrap().work;
    assert!(w.done[0].tabs.len() >= 4 && w.done[0].tabs.iter().all(|t| (t.width - 6.0).abs() < 1e-9), "{:?}", w.done[0].tabs);
    let mut e = |w: Walls| mill(&mut doc, &mut h, vec![cut(w)], "Top", Post::Generic).unwrap_err();
    assert!(e(Walls { tab_width: String::new(), ..four.clone() }).contains("Out: the width of the tabs is not given"));
    assert!(e(Walls { tab_height: "0 mm".into(), ..four.clone() }).contains("the height of the tabs has to be more than 0"));
    let text = |w: &Walls| serde_json::to_string(w).unwrap();
    assert!(!text(&Walls::default()).contains("tab") && serde_json::from_str::<Walls>(&text(&four)).unwrap() == four);
}

/// What the kernel makes round is round for a lathe, of any size: it is off by no more than its mesh may be.
#[test]
fn round_parts_are_round() {
    let mesh = |kinds: Vec<PrimitiveKind>| {
        let (mut doc, mut h) = (Document::new("Round"), History::new());
        for kind in kinds {
            let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
            h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap();
        }
        let mut e = engine();
        let scene = e.recompute(&doc);
        assert_eq!(scene.errors(), 0);
        (construct_io::print_mesh(&scene), e.quality.chord)
    };
    let mm = |v: f64| format!("{v} mm");
    for r in [1.5, 20.0, 300.0] {
        for kind in [PrimitiveKind::Cylinder { radius: mm(r), height: mm(2.0 * r) }, PrimitiveKind::Sphere { radius: mm(r) }, PrimitiveKind::Cone { r1: mm(r), r2: mm(r / 3.0), height: mm(r) }] {
            let (m, chord) = mesh(vec![kind.clone()]);
            let off = construct_slice::turn::off_round(&m, 0.01, chord + 0.005);
            assert!(off.is_none(), "{kind:?}: {off:?}");
        }
    }
    let (m, _) = mesh(vec![PrimitiveKind::Cylinder { radius: mm(20.0), height: mm(10.0) }, PrimitiveKind::Box { x: mm(60.0), y: mm(5.0), z: mm(5.0) }]);
    assert!(construct_slice::turn::off_round(&m, 0.05, 0.055).unwrap().0 > 20.0);
}
