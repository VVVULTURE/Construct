//! Imported meshes, some of whose faces look the wrong way, on every machine that goes by sections.
use construct_mesh::TriMesh;
use construct_slice::resin::{self, ResinSettings};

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

/// The area lit half way up, in mm², whichever way the faces look.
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
        let s = ResinSettings { resolution: [800, 400], pixel: 0.05, layer_height: 1.0, ..Default::default() };
        let j = resin::slice(&mesh(cubes), &s).unwrap();
        let area = j.layers[j.layers.len() / 2].area(0.05);
        assert!((area - right).abs() < 0.5, "{what}: {area} for {right}");
    }
}

/// The filament for two cubes whose far sides are turned is that for two right ones.
#[test]
fn nothing_is_printed_between_two_cubes() {
    let used = |a: &'static [usize], b: &'static [usize]| {
        let m = mesh(&vec![([0.0; 3], 10.0, a), ([15.0, 0.0, 0.0], 10.0, b)]);
        construct_slice::gcode(&construct_slice::slice(&m, &Default::default()).unwrap()).1.volume
    };
    let (right, turned) = (used(&[], &[]), used(&[5], &[3]));
    assert!((right / turned - 1.0).abs() < 1e-9, "{turned} for {right}");
}

/// A closed surface in another that faces out as well is filled, and said to be.
#[test]
fn a_solid_in_a_solid_is_named() {
    let z = [0.0; 3];
    let said = |cubes: Cubes| {
        let m = mesh(&cubes);
        let s = ResinSettings { resolution: [800, 400], pixel: 0.05, layer_height: 1.0, ..Default::default() };
        let (a, b) = (resin::slice(&m, &s).unwrap().inside_text, construct_slice::slice(&m, &Default::default()).unwrap().inside_text);
        assert_eq!(a, b);
        a.unwrap_or_default()
    };
    assert!(said(vec![(z, 10.0, &[]), ([2.0; 3], 6.0, &[])]).starts_with("a closed surface inside another"));
    assert!(said(vec![(z, 10.0, &[]), ([1.0; 3], 3.0, &[]), ([5.0; 3], 3.0, &[])]).starts_with("2 closed surfaces"));
    // a hollow, a solid in a hollow, bodies that overlap or touch, and a part inside out as a whole
    for cubes in [
        vec![(z, 10.0, &[][..]), ([2.0; 3], 6.0, ALL)],
        vec![(z, 10.0, &[][..]), ([2.0; 3], 6.0, ALL), ([4.0; 3], 2.0, &[][..])],
        vec![(z, 10.0, &[][..]), ([6.0, 0.0, 0.0], 10.0, &[][..])],
        vec![(z, 10.0, &[][..]), ([10.0, 0.0, 0.0], 10.0, &[][..])],
        vec![(z, 10.0, ALL), ([2.0; 3], 6.0, &[][..])],
    ] {
        assert_eq!(said(cubes), "");
    }
}
