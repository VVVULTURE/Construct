//! Kernel bake-off: ogeom against the corpus in docs/KERNEL_BAKEOFF.md.
//! Every case prints PASS/FAIL with the measured value and the time taken.
use ogeom::core::Tolerances;
use ogeom::math::{Axis, Direction, Frame, Point, Vector};
use ogeom::mesh::Deflection;
use ogeom::topo::{Model, Shape, ShapeType, explore_unique};
use std::f64::consts::PI;
use std::time::Instant;

const T: Tolerances = Tolerances::millimetres();

fn vol(m: &Model, s: &Shape) -> f64 {
    ogeom::algo::volume_properties(m, s, Deflection::default(), T).map(|p| p.mass).unwrap_or(f64::NAN)
}
fn count(m: &Model, s: &Shape, t: ShapeType) -> usize {
    explore_unique(m, s, t).map(|v| v.len()).unwrap_or(0)
}
fn valid(m: &Model, s: &Shape) -> bool {
    ogeom::algo::check(m, s, T).map(|d| d.is_valid()).unwrap_or(false)
}
fn report(name: &str, t0: Instant, got: f64, want: f64, rel: f64, extra: String) {
    let ok = (got - want).abs() <= rel * want.abs().max(1e-9);
    println!(
        "{} {:<34} got {:>14.6} want {:>14.6} ({:>7.1} ms) {}",
        if ok { "PASS" } else { "FAIL" },
        name,
        got,
        want,
        t0.elapsed().as_secs_f64() * 1e3,
        extra
    );
}
fn edge_near(model: &Model, shape: &Shape, near: Point) -> Shape {
    use ogeom::geom::Curve3d as _;
    explore_unique(model, shape, ShapeType::Edge)
        .unwrap()
        .into_iter()
        .min_by(|a, b| {
            let mid = |e: &Shape| {
                let data = model.node(e).unwrap().data().as_edge().unwrap();
                let ogeom::topo::EdgeRepr::Curve3d { curve, range, .. } = data.curve3d().unwrap() else {
                    return f64::INFINITY;
                };
                model.geometry().curve(*curve).unwrap().point_at(f64::midpoint(range.0, range.1), T).unwrap().distance(near)
            };
            mid(a).partial_cmp(&mid(b)).unwrap_or(core::cmp::Ordering::Equal)
        })
        .unwrap()
}

fn main() {
    // 1. box minus through-cylinder
    let t0 = Instant::now();
    let mut m = Model::new();
    let b = ogeom::algo::make_box(&mut m, Frame::WORLD, (20.0, 20.0, 10.0), T).unwrap().shape;
    let ax = Frame::new(Point::new(10.0, 10.0, 0.0), Direction::Z, Direction::X, T).unwrap();
    let c = ogeom::algo::make_cylinder(&mut m, ax, 4.0, 10.0, T).unwrap().shape;
    let r = ogeom::boolean::cut(&mut m, &b, &c, T).unwrap();
    report("cut box-cylinder (coplanar caps)", t0, vol(&m, &r.shape), 4000.0 - PI * 160.0, 1e-3,
        format!("valid={} faces={}", valid(&m, &r.shape), count(&m, &r.shape, ShapeType::Face)));

    // 2. union of two boxes sharing a whole face (coplanar), should unify to 6 faces
    let t0 = Instant::now();
    let mut m = Model::new();
    let a = ogeom::algo::make_box(&mut m, Frame::WORLD, (10.0, 10.0, 10.0), T).unwrap().shape;
    let f2 = Frame::new(Point::new(10.0, 0.0, 0.0), Direction::Z, Direction::X, T).unwrap();
    let b2 = ogeom::algo::make_box(&mut m, f2, (10.0, 10.0, 10.0), T).unwrap().shape;
    let u = ogeom::boolean::fuse(&mut m, &a, &b2, T).unwrap();
    report("fuse boxes sharing a face", t0, vol(&m, &u.shape), 2000.0, 1e-6,
        format!("valid={} faces={}", valid(&m, &u.shape), count(&m, &u.shape, ShapeType::Face)));

    // 3. union with partially overlapping coplanar top faces (offset box)
    let t0 = Instant::now();
    let mut m = Model::new();
    let a = ogeom::algo::make_box(&mut m, Frame::WORLD, (10.0, 10.0, 10.0), T).unwrap().shape;
    let f3 = Frame::new(Point::new(5.0, 5.0, 0.0), Direction::Z, Direction::X, T).unwrap();
    let b3 = ogeom::algo::make_box(&mut m, f3, (10.0, 10.0, 10.0), T).unwrap().shape;
    let u = ogeom::boolean::fuse(&mut m, &a, &b3, T).unwrap();
    report("fuse overlapping coplanar boxes", t0, vol(&m, &u.shape), 1750.0, 1e-6,
        format!("valid={} faces={}", valid(&m, &u.shape), count(&m, &u.shape, ShapeType::Face)));

    // 4. tangent: cylinder touching a box face along a line, union
    let t0 = Instant::now();
    let mut m = Model::new();
    let a = ogeom::algo::make_box(&mut m, Frame::WORLD, (10.0, 10.0, 10.0), T).unwrap().shape;
    let f4 = Frame::new(Point::new(15.0, 5.0, 0.0), Direction::Z, Direction::X, T).unwrap();
    let cy = ogeom::algo::make_cylinder(&mut m, f4, 5.0, 10.0, T).unwrap().shape;
    match ogeom::boolean::fuse(&mut m, &a, &cy, T) {
        Ok(u) => report("fuse box + tangent cylinder", t0, vol(&m, &u.shape), 1000.0 + PI * 250.0, 1e-3,
            format!("valid={}", valid(&m, &u.shape))),
        Err(e) => println!("FAIL fuse box + tangent cylinder: {e}"),
    }

    // 5. boolean identity vol(A∪B)+vol(A∩B)=vol(A)+vol(B), sphere/box
    let t0 = Instant::now();
    let mut m = Model::new();
    let a = ogeom::algo::make_box(&mut m, Frame::WORLD, (10.0, 10.0, 10.0), T).unwrap().shape;
    let fs = Frame::new(Point::new(10.0, 10.0, 10.0), Direction::Z, Direction::X, T).unwrap();
    let s = ogeom::algo::make_sphere(&mut m, fs, 6.0, T).unwrap().shape;
    let un = ogeom::boolean::fuse(&mut m, &a, &s, T).unwrap().shape;
    let it = ogeom::boolean::common(&mut m, &a, &s, T).unwrap().shape;
    let lhs = vol(&m, &un) + vol(&m, &it);
    report("identity union+common (sphere)", t0, lhs, 1000.0 + 4.0 / 3.0 * PI * 216.0, 1e-3,
        format!("common={:.4} (exact {:.4})", vol(&m, &it), 4.0 / 3.0 * PI * 216.0 / 8.0));

    // 6. three fillets meeting at a corner
    let t0 = Instant::now();
    let mut m = Model::new();
    let blk = ogeom::algo::make_box(&mut m, Frame::WORLD, (20.0, 20.0, 10.0), T).unwrap().shape;
    let corner = [Point::new(10.0, 20.0, 10.0), Point::new(20.0, 10.0, 10.0), Point::new(20.0, 20.0, 5.0)]
        .map(|p| edge_near(&m, &blk, p));
    let rr = 2.0;
    match ogeom::fillet::BlendRequest::new().round(corner, rr).build(&mut m, &blk, T) {
        Ok(f) => {
            // Exact: three quarter-cylinder strips along edges of length (L-r) each, minus corner,
            // plus the sphere-octant corner. dV = (1-pi/4) r^2 * sum(L_i - 2r... ) handled numerically:
            // removed = (1-pi/4) r^2 (20-r + 20-r + 10-r) + (r^3 - pi r^3/6) - 3*(1-pi/4) r^3 ... use closed form:
            let k = 1.0 - PI / 4.0;
            let removed = k * rr * rr * ((20.0 - rr) + (20.0 - rr) + (10.0 - rr)) + (rr.powi(3) - PI / 6.0 * rr.powi(3));
            report("fillet 3 edges at a corner", t0, vol(&m, &f.shape), 4000.0 - removed, 1e-3,
                format!("valid={} faces={}", valid(&m, &f.shape), count(&m, &f.shape, ShapeType::Face)))
        }
        Err(e) => println!("FAIL fillet 3 edges: {e}"),
    }

    // 7. shell a box (remove top face), wall 1
    let t0 = Instant::now();
    let mut m = Model::new();
    let blk = ogeom::algo::make_box(&mut m, Frame::WORLD, (20.0, 20.0, 10.0), T).unwrap().shape;
    let faces = explore_unique(&m, &blk, ShapeType::Face).unwrap();
    // the top face: the one whose vertices are all at z=10
    let top = faces.iter().find(|f| {
        let vs = explore_unique(&m, f, ShapeType::Vertex).unwrap();
        vs.iter().all(|v| (m.node(v).unwrap().data().as_vertex().unwrap().point.z - 10.0).abs() < 1e-9)
    }).cloned();
    match top {
        Some(top) => match ogeom::offset::make_thick_solid(&mut m, &blk, &[top], 1.0, T) {
            Ok(sh) => report("shell box open top, wall 1 (inward)", t0, vol(&m, &sh.shape), 4000.0 - 18.0 * 18.0 * 9.0, 1e-3,
                format!("valid={}", valid(&m, &sh.shape))),
            Err(e) => println!("FAIL shell: {e}"),
        },
        None => println!("FAIL shell: could not find top face"),
    }

    // 8. extrude an L profile (sketch-like polygon) and revolve a rectangle
    let t0 = Instant::now();
    let mut m = Model::new();
    let pts = [(0.0, 0.0), (30.0, 0.0), (30.0, 10.0), (10.0, 10.0), (10.0, 25.0), (0.0, 25.0)]
        .map(|(x, y)| Point::new(x, y, 0.0));
    let w = ogeom::algo::make_polygon(&mut m, &pts, true, T).unwrap().shape;
    let pf = ogeom::algo::faces_from_planar_wires(&mut m, ogeom::math::Plane::XY, &[w], T);
    match pf {
        Ok(pf) => {
            let face = pf.faces[0].clone();
            let pr = ogeom::algo::make_prism(&mut m, &face, Vector::new(0.0, 0.0, 7.5), T).unwrap();
            report("extrude L profile by 7.5", t0, vol(&m, &pr.shape), (300.0 + 150.0) * 7.5, 1e-9,
                format!("history_generated={}", !pr.history.is_empty()));
        }
        Err(e) => println!("FAIL faces_from_planar_wires: {e}"),
    }
    let t0 = Instant::now();
    let mut m = Model::new();
    let pts = [(10.0, 0.0), (15.0, 0.0), (15.0, 8.0), (10.0, 8.0)].map(|(x, z)| Point::new(x, 0.0, z));
    let w = ogeom::algo::make_polygon(&mut m, &pts, true, T).unwrap().shape;
    let pf = ogeom::algo::faces_from_planar_wires(&mut m, ogeom::math::Plane::through(Point::ORIGIN, Direction::Y), &[w], T).unwrap();
    let rv = ogeom::algo::make_revolution(&mut m, &pf.faces[0], Axis::Z, 2.0 * PI, T).unwrap();
    report("revolve ring profile 360", t0, vol(&m, &rv.shape), PI * (225.0 - 100.0) * 8.0, 1e-3,
        format!("valid={}", valid(&m, &rv.shape)));

    // 9. STEP round trip with a filleted, drilled part
    let t0 = Instant::now();
    let mut m = Model::new();
    let blk = ogeom::algo::make_box(&mut m, Frame::WORLD, (20.0, 20.0, 10.0), T).unwrap().shape;
    let ax = Frame::new(Point::new(10.0, 10.0, 0.0), Direction::Z, Direction::X, T).unwrap();
    let c = ogeom::algo::make_cylinder(&mut m, ax, 4.0, 10.0, T).unwrap().shape;
    let part = ogeom::boolean::cut(&mut m, &blk, &c, T).unwrap().shape;
    let v0 = vol(&m, &part);
    let mut doc = ogeom::doc::Document::over(m);
    doc.add_part("part", part);
    let text = ogeom::io::write_step(&doc, T).unwrap();
    let back = ogeom::io::read_step(&text, T).unwrap();
    let d = &back.document;
    let root = d.roots()[0];
    let occ = &d.occurrences_of(root).unwrap()[0];
    report("STEP write+read drilled block", t0, vol(d.model(), &occ.shape), v0, 1e-6,
        format!("bytes={}", text.len()));

    // 10. history: does cut report the block's top face as modified?
    let mut m = Model::new();
    let blk = ogeom::algo::make_box(&mut m, Frame::WORLD, (20.0, 20.0, 10.0), T).unwrap().shape;
    let ax = Frame::new(Point::new(10.0, 10.0, -1.0), Direction::Z, Direction::X, T).unwrap();
    let c = ogeom::algo::make_cylinder(&mut m, ax, 4.0, 12.0, T).unwrap().shape;
    let in_faces = explore_unique(&m, &blk, ShapeType::Face).unwrap();
    let r = ogeom::boolean::cut(&mut m, &blk, &c, T).unwrap();
    let modified: usize = in_faces.iter().map(|f| r.history.modified(f).len()).sum();
    let generated: usize = explore_unique(&m, &c, ShapeType::Face).unwrap().iter().map(|f| r.history.generated(f).len() + r.history.modified(f).len()).sum();
    println!("{} history: box faces with modified images = {modified}, cylinder faces -> outputs = {generated}",
        if modified >= 2 && generated >= 1 { "PASS" } else { "FAIL" });

    // 11. performance: 20 successive cuts (drilling a plate)
    let t0 = Instant::now();
    let mut m = Model::new();
    let mut plate = ogeom::algo::make_box(&mut m, Frame::WORLD, (100.0, 50.0, 5.0), T).unwrap().shape;
    for i in 0..20 {
        let x = 5.0 + (i % 10) as f64 * 10.0;
        let y = if i < 10 { 15.0 } else { 35.0 };
        let f = Frame::new(Point::new(x, y, -1.0), Direction::Z, Direction::X, T).unwrap();
        let cy = ogeom::algo::make_cylinder(&mut m, f, 2.0, 7.0, T).unwrap().shape;
        plate = ogeom::boolean::cut(&mut m, &plate, &cy, T).unwrap().shape;
    }
    report("20 sequential drill cuts", t0, vol(&m, &plate), 25000.0 - 20.0 * PI * 4.0 * 5.0, 1e-3,
        format!("valid={}", valid(&m, &plate)));
}
