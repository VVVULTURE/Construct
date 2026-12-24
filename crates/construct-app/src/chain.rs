//! Tangent chains: the edges that run on from one another without a corner, taken by one click.

use super::*;

/// Two edges run on where their ways differ by less than half a degree.
const ON: f32 = 0.99996;

/// The edges of a body that follow one without a corner, that one first. A chain ends where two
/// edges run on alike, unless only one of them bounds a face the chain runs along.
fn run(b: &construct_model::engine::SceneBody, from: usize) -> Vec<usize> {
    let m = &b.mesh;
    let v = |p: [f32; 3]| glam::Vec3::from(p);
    if m.ends.len() != m.edges.len() || m.edges.get(from).is_none_or(|e| e.1.len() < 2) {
        return vec![from];
    }
    // each end: where it is, and the way out of the edge there
    let tip = |i: usize, end: usize| {
        let l = &m.edges[i].1;
        if end == 0 { (v(l[0]), -v(m.ends[i][0])) } else { (v(l[l.len() - 1]), v(m.ends[i][1])) }
    };
    let size = m.positions.iter().map(|p| v(*p).abs().max_element()).fold(1.0, f32::max);
    let near = size * 1e-5;
    let faces = |i: usize| b.edge_names[i].split('&').map(|n| n.rsplit_once('#').map_or(n, |x| x.0)).collect::<Vec<_>>();
    let mut all = vec![from];
    for first in [1, 0] {
        let (mut at, mut end) = (from, first);
        loop {
            let (p, way) = tip(at, end);
            let next: Vec<(usize, usize)> = (0..m.edges.len())
                .filter(|i| *i != at && m.edges[*i].1.len() > 1)
                .flat_map(|i| [(i, 0), (i, 1)])
                .filter(|(i, e)| { let (q, w) = tip(*i, *e); q.distance(p) < near && w.dot(-way) > ON })
                .collect();
            let own = faces(at);
            let along: Vec<(usize, usize)> = next.iter().copied().filter(|(i, _)| faces(*i).iter().any(|f| own.contains(f))).collect();
            let (i, e) = match (&next[..], &along[..]) {
                ([one], _) | (_, [one]) => *one,
                _ => break,
            };
            if all.contains(&i) {
                break;
            }
            all.push(i);
            (at, end) = (i, 1 - e);
        }
    }
    all
}

/// The edge and those that run on from it.
pub(super) fn of(sc: &Scene, e: &EdgeRef) -> Vec<EdgeRef> {
    let Some(b) = sc.body(e.body) else { return vec![e.clone()] };
    let Some(k) = b.edge_names.iter().position(|n| *n == e.name) else { return vec![e.clone()] };
    let mut all: Vec<EdgeRef> = run(b, k).into_iter().map(|i| edge_ref(b, i)).collect();
    all[0] = e.clone();
    all
}

/// All of them with what runs on from each, none twice.
pub(super) fn all_of(sc: &Scene, edges: Vec<EdgeRef>) -> Vec<EdgeRef> {
    let mut v: Vec<EdgeRef> = vec![];
    for e in edges.iter().flat_map(|e| of(sc, e)) {
        if !v.iter().any(|x| x.body == e.body && x.name == e.name) {
            v.push(e);
        }
    }
    v
}

/// A click on one of them: all in, or if that one is in already, all out.
pub(super) fn toggle(into: &mut Vec<EdgeRef>, chain: Vec<EdgeRef>) {
    let same = |a: &EdgeRef, b: &EdgeRef| a.body == b.body && a.name == b.name;
    if into.iter().any(|x| same(x, &chain[0])) {
        into.retain(|x| !chain.iter().any(|c| same(c, x)));
    } else {
        for e in chain {
            if !into.iter().any(|x| same(x, &e)) {
                into.push(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use super::*;

    /// A slot 20 long and 10 wide with 6 of height, on whose top rim lines and arcs run on.
    fn slot() -> (Run, BodyId) {
        let mut r = Run::new();
        let mut s = construct_sketch::Sketch2d::default();
        s.add_slot([-10.0, 0.0], [10.0, 0.0], 5.0).unwrap();
        let sketch = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] }, index: None }).unwrap().feature.unwrap();
        let id = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Extrude { sketch, profiles: vec![], extent: Extent::Distance("6".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None }, index: None }).unwrap().feature.unwrap();
        r.shown();
        assert_eq!(r.a.scene.as_ref().unwrap().errors(), 0, "{:?}", r.a.scene.as_ref().unwrap().status);
        (r, BodyId(id, 0))
    }

    fn edges(r: &Run) -> usize {
        let Some(Dialog { kind: FeatureKind::Fillet { edges, .. }, .. }) = &r.a.dialog else { panic!() };
        edges.len()
    }

    #[test]
    fn one_click_takes_the_whole_rim() {
        let (mut r, id) = slot();
        let volume = |r: &Run| {
            let s = r.a.scene.as_ref().unwrap();
            assert_eq!(s.errors(), 0, "{:?}", s.status);
            if let SceneBodyKind::Solid { mass: Some(m), .. } = &s.body(id).unwrap().kind { m.volume } else { 0.0 }
        };
        r.a.run_tool("fillet");
        r.click_on(DVec3::new(2.0, -5.0, 6.0));
        assert_eq!(edges(&r), 4);
        r.shown();
        // two straight rounds of 20, and round the ends: the square's corner outside of the
        // quarter circle, by the way its middle goes (Pappus)
        let (q, pi) = (2.0f64, std::f64::consts::PI);
        let lost = q * q * (1.0 - pi / 4.0);
        let mid = 5.0 - q + q * (1.0 / 6.0) / (1.0 - pi / 4.0) / 1.0;
        let want = 6.0 * (200.0 + 25.0 * pi) - lost * (40.0 + 2.0 * pi * mid);
        assert!((volume(&r) - want).abs() < 0.02, "{} {want}", volume(&r));
        // without it, one edge at a time
        for _ in 0..4 {
            r.frame(vec![]);
        }
        r.a.dialog = None;
        r.a.want += 1;
        r.shown();
        r.a.run_tool("fillet");
        for _ in 0..4 {
            r.frame(vec![]);
        }
        r.click("tangent-chain");
        assert!(!r.a.ui_cfg.tangent_chain);
        r.click_on(DVec3::new(2.0, -5.0, 6.0));
        assert_eq!(edges(&r), 1);
        // picked before the tool, it is taken with what runs on as well
        r.a.dialog = None;
        r.a.want += 1;
        r.shown();
        r.a.ui_cfg.tangent_chain = true;
        r.click_on(DVec3::new(2.0, -5.0, 6.0));
        assert_eq!(r.a.sel.len(), 1);
        r.a.run_tool("fillet");
        assert_eq!(edges(&r), 4);
    }

    #[test]
    fn corners_end_a_chain() {
        let (r, id) = slot();
        let b = r.a.scene.as_ref().unwrap().body(id).unwrap().clone();
        // both rims are chains of four, the upright lines between flat and round stand alone
        let mut long: Vec<usize> = (0..b.mesh.edges.len()).map(|i| run(&b, i).len()).collect();
        long.sort_unstable();
        assert_eq!(long, [1, 1, 1, 1, 4, 4, 4, 4, 4, 4, 4, 4]);
        let mut r = Run::new();
        let id = BodyId(r.add("20"), 0);
        r.shown();
        let b = r.a.scene.as_ref().unwrap().body(id).unwrap().clone();
        assert!((0..12).all(|i| run(&b, i) == [i]));
        let mut v = vec![];
        let e = |i: usize| edge_ref(&b, i);
        toggle(&mut v, vec![e(0), e(1)]);
        toggle(&mut v, vec![e(1), e(2)]);
        assert_eq!(v.iter().map(|e| e.name.clone()).collect::<Vec<_>>(), [b.edge_names[0].clone()]);
    }

    /// Its rim rounded, then its top pushed up: the rim goes along, and every face and edge keeps
    /// its name, so that a chamfer made after it on the lower rim and one on the round still hold.
    #[test]
    fn a_pushed_part_keeps_its_names() {
        let (mut r, id) = slot();
        let rim = |r: &Run, z: f32| {
            let b = r.a.scene.as_ref().unwrap().body(id).unwrap();
            let i = b.mesh.edges.iter().position(|e| e.1.iter().all(|p| (p[2] - z).abs() < 1e-4)).unwrap();
            of(r.a.scene.as_ref().unwrap(), &edge_ref(b, i))
        };
        let look = |r: &Run| {
            let s = r.a.scene.as_ref().unwrap();
            assert_eq!(s.errors(), 0, "{:?}", s.status);
            let b = s.body(id).unwrap();
            let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind else { panic!() };
            let sorted = |v: &[String]| { let mut v = v.to_vec(); v.sort(); v };
            (m.volume, sorted(&b.face_names), sorted(&b.edge_names))
        };
        let add = |r: &mut Run, kind| { r.a.apply(Command::AddFeature { name: None, kind, index: None }).unwrap(); r.shown(); };
        let edges = rim(&r, 6.0);
        add(&mut r, FeatureKind::Fillet { edges, radius: "2".into(), radius_end: String::new(), how: Default::default() });
        let was = look(&r);
        let top = { let b = r.a.scene.as_ref().unwrap().body(id).unwrap(); let k = b.face_names.iter().position(|n| n.contains("end")).unwrap(); FaceRef { body: id, name: b.face_names[k].clone(), hint: None } };
        add(&mut r, FeatureKind::PressPull { faces: vec![top], distance: "3".into() });
        let is = look(&r);
        let by = 3.0 * (200.0 + 25.0 * std::f64::consts::PI);
        assert!((is.0 - was.0 - by).abs() < 1e-6 && is.1 == was.1 && is.2 == was.2, "{was:?} {is:?}");
        let edges = rim(&r, 0.0);
        assert_eq!(edges.len(), 4);
        add(&mut r, FeatureKind::Chamfer { edges, distance: "1".into(), kind: ChamferType::Equal, second: String::new(), flip: false });
        assert_eq!(look(&r).1.len(), was.1.len() + 4);
    }
}
