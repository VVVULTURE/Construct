//! The example part filled with elements that follow its surface, and studied under its own weight.

use construct_fea::{Load, Material, SlidingSupport, Study, solve, solve_on_surface, tetrahedra};
use construct_model::engine::Engine;
use glam::DVec3;

#[test]
fn the_example_bracket_is_filled_and_studied() {
    let doc = construct_io::from_bytes(include_bytes!("../../../examples/bracket.construct")).unwrap();
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    let sc = e.recompute(&doc);
    let b = &sc.bodies[0].mesh;
    let part = construct_mesh::TriMesh { positions: b.positions.clone(), indices: b.indices.clone() }.welded(1e-4);
    let a = construct_mesh::analyse(&part, 45.0);
    assert!(a.watertight());
    for (size, off) in [(6.0, 0.02), (3.0, 0.002)] {
        let m = tetrahedra(&part, size).unwrap();
        println!("{size}: {} elements, volume {:.1} of {:.1}, form {:.2}", m.tets.len(), m.volume(), a.volume, m.least_form());
        assert!((m.volume() / a.volume - 1.0).abs() < off && m.least_form() > 0.0);
    }
    // stood on its lowest face, under a hundred times its weight: what it carries is that weight
    let low = a.bbox_min.z;
    let foot: Vec<[DVec3; 3]> = (0..part.triangle_count()).map(|t| part.tri(t)).filter(|t| t.iter().all(|p| p.z < low + 1e-3)).collect();
    let mut s = Study::new(Material::STEEL, 3.0);
    s.sliding = vec![SlidingSupport::new(foot, true, true, true)];
    s.loads = vec![Load::Gravity { acceleration: DVec3::Z * -981_000.0 }];
    let r = solve_on_surface(&part, &s).unwrap();
    let c = solve(&part, &Study { cell: 1.5, ..s }).unwrap();
    println!("moves {:.3e} and on cubes {:.3e} mm, highest {:.3} and {:.3} MPa, mass {:.2} and {:.2} g, {:?}", r.max_displacement, c.max_displacement, r.max_von_mises, c.max_von_mises, r.mass_g, c.mass_g, r.notes);
    assert!(r.at.converged && (r.max_displacement / c.max_displacement - 1.0).abs() < 0.1);
    assert!((r.mass_g / (a.volume * 7.85e-3) - 1.0).abs() < 0.002);
}
