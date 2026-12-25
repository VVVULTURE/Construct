//! Imported meshes, some of whose faces look the wrong way, on every machine that goes by sections.
use construct_mesh::TriMesh;
use construct_slice::cam::{CutSettings, profile_cut};

/// Adds a cube; `turned` names the sides whose triangles face the wrong way: -z +z -y +x +y -x.
fn cube(m: &mut TriMesh, o: [f32; 3], s: f32, turned: &[usize]) {
    let n = m.positions.len() as u32;
    for p in [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.], [0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]] {
        m.positions.push([0, 1, 2].map(|i| o[i] + s * p[i]));
    }
    for (k, q) in [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]].iter().enumerate() {
        for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
            let t = if turned.contains(&k) { [t[0], t[2], t[1]] } else { t };
            m.indices.extend(t.map(|i| i + n));
        }
    }
}

const ALL: &[usize] = &[0, 1, 2, 3, 4, 5];

type Cubes = Vec<([f32; 3], f32, &'static [usize])>;

fn mesh(cubes: &Cubes) -> TriMesh {
    let mut m = TriMesh::default();
    cubes.iter().for_each(|(o, s, t)| cube(&mut m, *o, *s, t));
    m
}

/// The area cut out half way up, in mm², whichever way the faces look.
#[test]
fn faces_that_look_the_wrong_way_change_no_layer() {
    let z = [0.0; 3];
    let cases: Vec<(&str, f64, Cubes)> = vec![
        ("inside out", 100.0, vec![(z, 10.0, ALL)]),
        ("two sides turned", 100.0, vec![(z, 10.0, &[3, 5])]),
        ("a hollow", 64.0, vec![(z, 10.0, &[]), ([2.0; 3], 6.0, ALL)]),
        ("a hollow part inside out", 64.0, vec![(z, 10.0, ALL), ([2.0; 3], 6.0, &[])]),
        ("a hollow with a side turned, and the part's other side", 64.0, vec![(z, 10.0, &[3]), ([2.0; 3], 6.0, &[0, 1, 2, 3, 4])]),
        ("two cubes 5 apart, their far sides turned", 200.0, vec![(z, 10.0, &[5]), ([15.0, 0.0, 0.0], 10.0, &[3])]),
        ("two that overlap, one inside out", 160.0, vec![(z, 10.0, &[]), ([6.0, 0.0, 0.0], 10.0, ALL)]),
        ("two that touch", 200.0, vec![(z, 10.0, &[]), ([10.0, 0.0, 0.0], 10.0, &[])]),
    ];
    for (what, right, cubes) in &cases {
        let kerf = 0.02;
        let loops = profile_cut(&mesh(cubes), &CutSettings { kerf, z: Some(5.0), ..Default::default() }).unwrap().0;
        // what lies in another is a hole in it
        let round = |l: &[glam::DVec2]| (0..l.len()).map(|k| l[k].perp_dot(l[(k + 1) % l.len()])).sum::<f64>().abs() / 2.0;
        let has = |l: &[glam::DVec2], p: glam::DVec2| (0..l.len()).filter(|k| { let (a, b) = (l[*k], l[(k + 1) % l.len()]); (a.y <= p.y) != (b.y <= p.y) && a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y) < p.x }).count() % 2 == 1;
        let area: f64 = loops.iter().map(|l| if loops.iter().filter(|o| !std::ptr::eq(*o, l) && has(o, l[0])).count() % 2 == 1 { -round(l) } else { round(l) }).sum();
        assert!((area - right).abs() < 1.0, "{what}: {area} for {right}");
    }
}
