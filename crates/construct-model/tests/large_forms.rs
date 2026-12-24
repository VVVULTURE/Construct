//! What a form of many faces costs, step by step.

use construct_form::Cage;
use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use construct_model::command::{Command, History};
use construct_model::engine::Engine;
use construct_model::*;
use std::time::Instant;

#[test]
#[ignore = "a measurement: cargo test -p construct-model --test large_forms -- --ignored --nocapture"]
fn what_a_large_form_costs() {
    for n in [6, 13, 29] {
        let c = Cage::ball(10.0, n);
        let mut t = Instant::now();
        let mut lap = || std::mem::replace(&mut t, Instant::now()).elapsed().as_secs_f64() * 1e3;
        let p = construct_form::patches(&c).unwrap();
        let patches = lap();
        let w = Patchwork { points: p.points, curves: p.curves.into_iter().map(|(e, c)| (e.map(|x| x as usize), c)).collect(), faces: p.faces.into_iter().map(|f| PatchFace { spans: [f.spans; 2], net: f.net, sides: f.sides }).collect() };
        lap();
        let mut k = OgeomSession::new();
        let out = k.patchwork(&w).unwrap();
        let made = lap();
        let samples: Vec<_> = k.faces(out.body).unwrap().into_iter().map(|f| k.face_sample(f).unwrap()).collect();
        let sampled = lap();
        let map = k.edge_face_map(out.body).unwrap();
        let mapped = lap();
        let infos: usize = map.iter().map(|(e, _)| k.edge_info(*e).unwrap()).count();
        let looked = lap();
        let m = k.tessellate(out.body, Quality::default()).unwrap();
        let meshed = lap();
        k.mass(out.body).unwrap();
        let weighed = lap();
        let bad = k.check(out.body).unwrap();
        let checked = lap();
        assert!(bad.is_empty());
        println!("{} faces, {} edges, {} triangles, ms: patches {patches:.0}, patchwork {made:.0}, samples of faces {sampled:.0}, edges and their faces {mapped:.0}, looking at edges {looked:.0}, mesh {meshed:.0}, mass {weighed:.0}, check {checked:.0}", samples.len(), infos, m.triangle_count());
        let (mut doc, mut h) = (Document::new("d"), History::new());
        let kind = FeatureKind::Form { cage: c, plane: PlaneRef::Origin(OriginPlane::XY), op: BodyOp::NewBody, targets: vec![] };
        h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap();
        let mut e = Engine::new(Box::new(|| Box::new(OgeomSession::new())));
        lap();
        assert_eq!(e.recompute(&doc).errors(), 0);
        let all = lap();
        h.apply(&mut doc, &Command::SetMeta { name: "e".into(), description: String::new() }).unwrap();
        lap();
        e.recompute(&doc);
        println!("  all of it by the engine {all:.0}, once more with nothing new {:.0}", lap());
    }
}
