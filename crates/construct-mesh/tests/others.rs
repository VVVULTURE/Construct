//! Meshes as other programs write them, damaged ones, and repairs that must not change a shape.

use construct_mesh::*;

/// Adds a cube of side `s` at `o`, its faces looking in where `hollow`.
fn cube(m: &mut TriMesh, o: [f32; 3], s: f32, hollow: bool) {
    let n = m.positions.len() as u32;
    for p in [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.], [0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]] {
        m.positions.push([0, 1, 2].map(|i| o[i] + s * p[i]));
    }
    for q in [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]] {
        for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
            let t = if hollow { [t[0], t[2], t[1]] } else { t };
            m.indices.extend(t.map(|i| i + n));
        }
    }
}

fn one() -> TriMesh {
    let mut m = TriMesh::default();
    cube(&mut m, [0.0; 3], 10.0, false);
    m
}

fn volume(m: &TriMesh) -> f64 {
    let a = analyse(m, 45.0);
    assert!(a.printable(), "{a:?}");
    a.volume
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-3 * b.abs(), "{a} is not {b}");
}

#[test]
fn a_hollow_stays_hollow() {
    let mut m = one();
    cube(&mut m, [2.0; 3], 6.0, true);
    near(volume(&m), 784.0);
    near(volume(&repair(&m)), 784.0);
    // a solid in the hollow, and one beside it all that is inside out
    cube(&mut m, [4.0; 3], 2.0, false);
    cube(&mut m, [20.0, 0.0, 0.0], 5.0, true);
    near(volume(&repair(&m)), 784.0 + 8.0 + 125.0);
    // the whole of it inside out is not a hollow
    let mut m = TriMesh::default();
    cube(&mut m, [0.0; 3], 10.0, true);
    near(volume(&repair(&m)), 1000.0);
}

/// A hollow part all of whose faces look the wrong way is that part, not a full one.
#[test]
fn a_hollow_part_inside_out_stays_hollow() {
    let mut m = TriMesh::default();
    cube(&mut m, [0.0; 3], 10.0, true);
    cube(&mut m, [2.0; 3], 6.0, false);
    near(volume(&repair(&m)), 784.0);
    // with a solid in the hollow, facing the wrong way too
    cube(&mut m, [4.0; 3], 2.0, true);
    near(volume(&repair(&m)), 792.0);
    near(volume(&facing(&m)), 792.0);
}

/// A second body that reaches into the hollow of a first does not fill what is left of it.
#[test]
fn a_hollow_that_another_body_reaches_into_stays() {
    let mut m = one();
    cube(&mut m, [2.0; 3], 6.0, true);
    cube(&mut m, [-5.0, -5.0, -5.0], 9.0, false);
    assert_eq!(facing(&m), m);
    near(volume(&repair(&m)), volume(&m));
}

/// Correct solids of any shape, with hollows and with edges four faces meet in, stay as they are,
/// and come back when they are turned inside out.
#[test]
fn a_correct_solid_is_left_alone() {
    let v = |m: &TriMesh| (0..m.triangle_count()).map(|t| m.tri(t)).map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum::<f64>();
    let mut r = 88172645463325252u64;
    for n in 0..3000 {
        let cells: Vec<bool> = (0..64).map(|_| { r ^= r << 13; r ^= r >> 7; r ^= r << 17; r % 100 < 55 }).collect();
        let full = |c: [i32; 3]| c.iter().all(|v| (0..4).contains(v)) && cells[(c[0] + 4 * c[1] + 16 * c[2]) as usize];
        let mut m = TriMesh::default();
        for i in (0..64i32).filter(|i| cells[*i as usize]) {
            let c = [i % 4, i / 4 % 4, i / 16];
            for (axis, side) in (0..6).map(|k| (k / 2, k as i32 % 2)) {
                let mut to = c;
                to[axis] += 2 * side - 1;
                if full(to) {
                    continue;
                }
                let at = |a: i32, b: i32| {
                    let mut p = c;
                    p[axis] += side;
                    p[(axis + 1) % 3] += a;
                    p[(axis + 2) % 3] += b;
                    p.map(|v| v as f32)
                };
                let first = m.positions.len() as u32;
                m.positions.extend([at(0, 0), at(1, 0), at(1, 1), at(0, 1)]);
                m.indices.extend(if side == 1 { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] }.map(|q| first + q));
            }
        }
        assert!(facing(&m) == m, "{n}");
        assert!((v(&repair(&m)) - v(&m)).abs() < 1e-3, "{n}");
        let mut out = m.clone();
        out.indices.chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
        assert!((v(&facing(&out)) - v(&m)).abs() < 1e-3, "{n}: {} for {}", v(&facing(&out)), v(&m));
    }
}

/// Only triangles that face the wrong way are turned; everything else is left as it is.
#[test]
fn facing_turns_triangles_and_nothing_else() {
    let mut m = one();
    cube(&mut m, [2.0; 3], 6.0, true);
    cube(&mut m, [10.0, 0.0, 0.0], 10.0, false);
    cube(&mut m, [26.0, 0.0, 0.0], 10.0, false);
    assert_eq!(facing(&m), m);
    // without welding: every triangle with corners of its own, two of them on one place
    let mut loose = TriMesh::default();
    for i in &m.indices {
        loose.positions.push(m.positions[*i as usize]);
        loose.indices.push(loose.indices.len() as u32);
    }
    loose.indices.extend([0, 0, 1]);
    assert_eq!(facing(&loose), loose);
    let mut bad = loose.clone();
    [3, 4, 20, 40].iter().for_each(|t| bad.indices.swap(3 * t + 1, 3 * t + 2));
    assert_eq!(facing(&bad), loose);
}

#[test]
fn an_open_box_is_not_turned_inside_out_by_where_it_stands() {
    for at in [100.0, 0.0, -100.0] {
        for side in 0..6 {
            for hollow in [false, true] {
                let mut m = TriMesh::default();
                cube(&mut m, [at, 0.0, 0.0], 10.0, hollow);
                m.indices.drain(side * 6..side * 6 + 6);
                let (closed, n) = fill_holes(&repair(&m));
                assert_eq!(n, 1);
                near(volume(&closed), 1000.0);
            }
        }
    }
}

#[test]
fn three_corners_in_a_line_do_not_open_a_mesh() {
    let mut m = one();
    m.positions.push([5.0, 0.0, 0.0]);
    let i = (0..12).find(|i| m.indices[3 * i..3 * i + 3] == [0, 1, 5]).unwrap();
    m.indices.splice(3 * i..3 * i + 3, [0, 8, 5, 8, 1, 5, 0, 1, 8]);
    near(volume(&m), 1000.0);
    let r = repair(&m);
    near(volume(&r), 1000.0);
    assert_eq!(analyse(&r, 45.0).degenerate_triangles, 0);
}

#[test]
fn corners_that_differ_in_the_last_bit_are_one() {
    for at in [0.0f32, 40.0, 100.0, 200.0, 500.0, 3000.0] {
        let mut m = TriMesh::default();
        cube(&mut m, [at; 3], 10.3, false);
        let mut loose = TriMesh::default();
        for (i, k) in m.indices.iter().enumerate() {
            let p = m.positions[*k as usize];
            loose.positions.push(p.map(|v| if i / 3 % 2 == 1 && v > 0.0 { f32::from_bits(v.to_bits() + 1) } else { v }));
            loose.indices.push(i as u32);
        }
        near(volume(&loose), 10.3f64.powi(3));
        let r = repair(&loose);
        assert_eq!(r.positions.len(), 8, "at {at}");
    }
    // and corners that are farther apart than the slack are two
    let m = TriMesh { positions: vec![[0.0; 3], [2.1e-5, 0.0, 0.0], [0.0, 1.0, 0.0]], indices: vec![0, 1, 2] };
    assert_eq!(m.welded(m.slack()).positions.len(), 3);
}

#[test]
fn stl_from_other_programs_is_read() {
    let (bin, text) = (write_stl_binary(&one(), "x"), write_stl_ascii(&one(), "part"));
    let mut more = bin.clone();
    more.extend([0, 0]);
    let mut named = more.clone();
    named[..5].copy_from_slice(b"solid");
    let mut latin = b"solid caf\xe9\n".to_vec();
    latin.extend(text.lines().skip(1).flat_map(|l| [l.as_bytes(), b"\n"].concat()));
    let minus = text.replacen("vertex 0e0 0e0 0e0", "vertex -0e0 0e0 -0e0", 2);
    for (what, b) in [
        ("two bytes too many", more),
        ("and a name like ASCII's", named),
        ("a name that is not UTF-8", latin),
        ("capitals", text.to_uppercase().into_bytes()),
        ("a byte order mark", format!("\u{feff}{text}").into_bytes()),
        ("two kinds of zero", minus.into_bytes()),
    ] {
        let m = read_stl(&b).unwrap_or_else(|e| panic!("{what}: {e}"));
        near(volume(&m), 1000.0);
        assert_eq!(m.positions.len(), 8, "{what}");
    }
}

#[test]
fn stl_that_is_cut_short_is_refused() {
    let (bin, text) = (write_stl_binary(&one(), "x"), write_stl_ascii(&one(), "part"));
    assert!(read_stl(&bin[..bin.len() - 50]).unwrap_err().contains("cut short"));
    for end in [text.rfind("vertex").unwrap(), text.rfind("endloop").unwrap(), text.rfind("endsolid").unwrap(), text.find("endfacet").unwrap() + 9] {
        assert!(read_stl(&text.as_bytes()[..end]).unwrap_err().contains("cut short"));
    }
    let mut none = bin[..84].to_vec();
    none[80..].fill(0);
    assert!(read_stl(&none).unwrap_err().contains("no triangles"));
}

#[test]
fn obj_from_other_programs_is_read() {
    let v = "v 0 0 0\nv 1 0 0\nv 0 1 0\n";
    for b in [format!("{v}f 1 2 \\\n3\n").into_bytes(), format!("\u{feff}{v}f 1 2 3\n").into_bytes(), [b"# caf\xe9\n", v.as_bytes(), b"f 1 2 3\n"].concat()] {
        assert_eq!(read_obj(&b).unwrap().indices, [0, 1, 2]);
    }
}

#[test]
fn a_polygon_with_a_dent_keeps_its_area() {
    // an L of area 5, from each of its corners on
    let v = "v 0 3 0\nv 0 0 0\nv 3 0 0\nv 3 1 0\nv 1 1 0\nv 1 3 0\n";
    for s in 0..6 {
        let f: Vec<String> = (0..6).map(|k| ((k + s) % 6 + 1).to_string()).collect();
        let m = read_obj(format!("{v}f {}\n", f.join(" ")).as_bytes()).unwrap();
        assert_eq!(m.triangle_count(), 4);
        near(analyse(&m, 45.0).area, 5.0);
        assert!((0..4).all(|i| { let t = m.tri(i); (t[1] - t[0]).cross(t[2] - t[0]).z > 0.0 }));
    }
}

/// An L-shaped bar without its lid, or a bar with both.
fn bar(lids: bool) -> TriMesh {
    let l = [[0., 3.], [0., 0.], [3., 0.], [3., 1.], [1., 1.], [1., 3.]];
    let mut t = String::new();
    for z in [0, 1] {
        l.iter().for_each(|p: &[f64; 2]| t += &format!("v {} {} {z}\n", p[0], p[1]));
    }
    (0..6).for_each(|i| t += &format!("f {} {} {} {}\n", i + 1, (i + 1) % 6 + 1, (i + 1) % 6 + 7, i + 7));
    t += "f 6 5 4 3 2 1\n";
    if lids {
        t += "f 7 8 9 10 11 12\n";
    }
    read_obj(t.as_bytes()).unwrap()
}

#[test]
fn a_hole_with_a_dent_is_filled_flat() {
    let (m, n) = fill_holes(&bar(false));
    assert_eq!(n, 1);
    near(volume(&m), 5.0);
    near(analyse(&m, 45.0).area, analyse(&bar(true), 45.0).area);
}

#[test]
fn holes_that_meet_at_a_corner_are_all_filled() {
    // a fan of eight on top of a box, of which every other is missing
    let c = [[0., 0.], [1., 0.], [2., 0.], [2., 1.], [2., 2.], [1., 2.], [0., 2.], [0., 1.]];
    let mut t = String::new();
    for z in [0, 1] {
        c.iter().for_each(|p: &[f64; 2]| t += &format!("v {} {} {z}\n", p[0], p[1]));
    }
    t += "v 1 1 0\nv 1 1 1\n";
    for i in 0..8 {
        let j = (i + 1) % 8;
        t += &format!("f {} {} {} {}\nf {} {} 17\n", i + 1, j + 1, j + 9, i + 9, j + 1, i + 1);
        if i % 2 == 0 {
            t += &format!("f {} {} 18\n", i + 9, j + 9);
        }
    }
    // the way round is taken from a hash map, so it is tried more than once
    for _ in 0..20 {
        let (m, n) = fill_holes(&read_obj(t.as_bytes()).unwrap());
        assert_eq!(n, 4);
        near(volume(&m), 4.0);
    }
}
