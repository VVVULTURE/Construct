use super::*;
use construct_fea::{Study, solve};

pub fn block(a: DVec3, b: DVec3) -> TriMesh {
    let p = |i: usize| [if i & 1 == 0 { a.x } else { b.x } as f32, if i & 2 == 0 { a.y } else { b.y } as f32, if i & 4 == 0 { a.z } else { b.z } as f32];
    TriMesh { positions: (0..8).map(p).collect(), indices: vec![0, 2, 3, 0, 3, 1, 4, 5, 7, 4, 7, 6, 0, 1, 5, 0, 5, 4, 2, 6, 7, 2, 7, 3, 0, 4, 6, 0, 6, 2, 1, 3, 7, 1, 7, 5] }
}

/// The rectangle from `a` to `b`, flat along one axis.
pub fn flat(a: DVec3, b: DVec3) -> Patch {
    let n = (0..3).find(|i| a[*i] == b[*i]).unwrap();
    let (mut c, mut d) = (a, a);
    c[(n + 1) % 3] = b[(n + 1) % 3];
    d[(n + 2) % 3] = b[(n + 2) % 3];
    vec![[a, c, b], [a, b, d]]
}

pub fn v(x: f64, y: f64, z: f64) -> DVec3 {
    DVec3::new(x, y, z)
}

pub const STEEL: Material = Material { youngs: 200_000.0, poisson: 0.29, yield_strength: 250.0, density: 7.85, conductivity: 50.0, expansion: 12e-6 };

fn case(name: &str, fixed: Vec<Patch>, loads: Vec<Load>) -> Case {
    Case { name: name.into(), weight: 1.0, fixed, sliding: vec![], loads, heat: None }
}

/// A block held at x = 0 with a force on its other end.
pub fn arm(size: DVec3, cell: f64, forces: &[DVec3]) -> Problem {
    let far = flat(v(size.x, 0.0, 0.0), size);
    let near = flat(DVec3::ZERO, v(0.0, size.y, size.z));
    let cases = forces.iter().enumerate().map(|(i, f)| case(&format!("{i}"), vec![near.clone()], vec![Load::Force { patch: far.clone(), force: *f }])).collect();
    Problem { part: block(DVec3::ZERO, size), material: STEEL, cell, cases, solid: vec![], apart: vec![], empty: vec![], together: vec![] }
}

fn go(p: &Problem, s: &Settings) -> Outcome {
    optimise(p, s, &AtomicBool::new(false), &mut |_| true).unwrap()
}

/// The solver against the plain one of construct-fea: whole and with every cell another.
#[test]
fn the_solver_finds_what_the_plain_one_does() {
    let p = arm(v(34.0, 10.0, 14.0), 2.0, &[v(30.0, -20.0, -100.0)]);
    let (mut m, _) = Model::new(&p, &Settings { member: 3.0, ..Default::default() }).unwrap();
    let ones = vec![1.0; m.cells.len()];
    let stop = AtomicBool::new(false);
    let (c, steps) = m.carry(&ones, &ones, 1e-11, &stop).unwrap();
    let mut study = Study::new(STEEL, 2.0);
    (study.fixed, study.loads, study.tolerance) = (p.cases[0].fixed.clone(), p.cases[0].loads.clone(), 1e-11);
    let r = solve(&p.part, &study).unwrap();
    let far = r.nodes.iter().zip(&r.displacement).map(|(n, d)| (0..3).map(|a| (m.cases[0].moved[m.shape.at(a, *n)] - d[a]).abs()).fold(0.0, f64::max)).fold(0.0, f64::max);
    assert!(far < 1e-8 * r.max_displacement, "{far} of {}", r.max_displacement);
    assert!(steps < 25, "{steps} steps, the plain one {}", r.iterations);
    // the energies add up to the work done
    let e: f64 = m.solvers[0].energies(&m.cases[0].moved).iter().sum();
    assert!((e - c[0]).abs() < 1e-8 * c[0], "{e} {}", c[0]);
    // K u from the cell's own matrix, for stiffnesses over six powers of ten
    let scale: Vec<f64> = (0..m.cells.len()).map(|e| 10f64.powi(-((e * 7 % 13) as i32) / 2)).collect();
    m.solvers[0].set(&scale);
    let g = construct_fea::grid_case(&p.part, &STEEL, 2.0, &p.cases[0].fixed, &[], &p.cases[0].loads).unwrap();
    let u = m.cases[0].moved.clone();
    let mut plain = vec![0.0; u.len()];
    for e in 0..scale.len() {
        let at = m.corner_rows(e);
        for r in 0..24 {
            plain[at[r / 3][r % 3]] += scale[e] * (0..24).map(|c| g.stiffness[r][c] * u[at[c / 3][c % 3]]).sum::<f64>();
        }
    }
    let mut fast = vec![0.0; u.len()];
    m.solvers[0].times(&u, &mut fast);
    let most = plain.iter().fold(0.0, |a: f64, b| a.max(b.abs()));
    for n in all_nodes(m.dims).filter(|n| n[0] > 0) {
        for a in 0..3 {
            let i = m.shape.at(a, n);
            assert!((plain[i] - fast[i]).abs() < 1e-12 * most, "{n:?} {} {}", plain[i], fast[i]);
        }
    }
    let f = m.cases[0].force.clone();
    let mut x = vec![0.0; u.len()];
    let (steps, there) = m.solvers[0].solve(&f, &mut x, 1e-8, 500, &stop);
    assert!(there, "{steps}");
}

/// Slopes against central differences, for each aim, with several cases, supports of their own,
/// regions, each kind of load and the part's weight, soft and sharp.
#[test]
fn slopes_agree_with_differences() {
    let size = v(12.0, 6.0, 8.0);
    let near = flat(DVec3::ZERO, v(0.0, 6.0, 8.0));
    let far = flat(v(12.0, 0.0, 0.0), size);
    let top = flat(v(0.0, 0.0, 8.0), size);
    let (push, press) = (Load::Force { patch: far.clone(), force: v(20.0, 5.0, -60.0) }, Load::Pressure { patch: top.clone(), pressure: 0.3 });
    let remote = Load::Remote { patch: far.clone(), force: v(0.0, 30.0, 0.0), at: v(20.0, 3.0, 9.0) };
    // so heavy that the weight is most of what it carries
    let own = Load::Gravity { acceleration: v(1e6, 0.0, -9.81e6) };
    let part = block(DVec3::ZERO, size);
    let of = |cases: Vec<Case>| Problem { part: part.clone(), material: STEEL, cell: 1.0, cases, solid: vec![], apart: vec![], empty: vec![], together: vec![] };
    let mut slides = case("slides", vec![], vec![push.clone()]);
    slides.sliding = vec![SlidingSupport::new(near.clone(), true, false, true), SlidingSupport::new(flat(DVec3::ZERO, v(12.0, 0.0, 8.0)), false, true, false)];
    let mut mixed = of(vec![case("a", vec![near.clone()], vec![push.clone()]), case("b", vec![far.clone()], vec![Load::Force { patch: near.clone(), force: v(0.0, 50.0, 10.0) }, own.clone()])]);
    mixed.cases[1].weight = 2.5;
    mixed.solid = vec![block(v(5.0, 2.0, 3.0), v(7.0, 4.0, 5.0))];
    mixed.empty = vec![block(v(8.0, -1.0, 2.0), v(10.0, 3.0, 9.0))];
    let all = [
        ("force", of(vec![case("", vec![near.clone()], vec![push])]), Aim::Sum),
        ("pressure", of(vec![case("", vec![near.clone()], vec![press])]), Aim::Sum),
        ("remote", of(vec![case("", vec![near.clone()], vec![remote])]), Aim::Sum),
        ("weight", of(vec![case("", vec![near], vec![own])]), Aim::Sum),
        ("sliding", of(vec![slides]), Aim::Sum),
        ("mixed", mixed.clone(), Aim::Sum),
        ("mixed, worst", mixed, Aim::Worst),
    ];
    let stop = AtomicBool::new(false);
    for (name, p, aim) in all {
        let (mut m, _) = Model::new(&p, &Settings { member: 1.5, aim, keep: 0.6, ..Default::default() }).unwrap();
        let x: Vec<f64> = (0..m.cells.len()).map(|e| if m.design[e] { 0.35 + 0.5 * ((e * 37 % 101) as f64 / 101.0) } else { 0.0 }).collect();
        let free: Vec<usize> = (0..x.len()).filter(|e| m.design[*e]).collect();
        for beta in [1.0, 8.0] {
            let w = m.worth(&x, beta, 1e-12, &stop).unwrap();
            let most = [&w.slope, &w.over_slope].map(|s| s.iter().fold(0.0, |a: f64, v| a.max(v.abs())));
            for n in 0..4 {
                let e = free[(n * 7919 + 31) % free.len()];
                let d = 1e-4;
                let at = |m: &mut Model, by: f64| {
                    let mut x = x.clone();
                    x[e] += by;
                    let w = m.worth(&x, beta, 1e-12, &stop).unwrap();
                    (w.value, w.over)
                };
                let (a, b) = (at(&mut m, d), at(&mut m, -d));
                for (what, by, slope, most) in [("value", (a.0 - b.0) / (2.0 * d), w.slope[e], most[0]), ("room", (a.1 - b.1) / (2.0 * d), w.over_slope[e], most[1])] {
                    // a slope that is nearly nothing is measured against the largest
                    assert!((by - slope).abs() < 1e-4 * slope.abs().max(0.01 * most), "{name}, {what}, sharp {beta}, cell {e}: {by} by differences, {slope}");
                }
            }
        }
    }
}

/// Two designs of the same room, the first with cells twice as large: how much of both together
/// is in both, and the part of each that is farther than a large cell from the other.
fn alike(a: &Outcome, b: &Outcome) -> (f64, f64) {
    let n = b.dims;
    assert_eq!(n, a.dims.map(|n| 2 * n));
    let fine: Vec<bool> = (0..b.solid.len()).map(|e| a.solid[((e / n[0] / n[1] / 2) * a.dims[1] + e / n[0] % n[1] / 2) * a.dims[0] + e % n[0] / 2]).collect();
    let count = |f: &dyn Fn(usize) -> bool| (0..fine.len()).filter(|e| f(*e)).count() as f64;
    let (by_a, by_b) = (near(&fine, n, 2.01, true), near(&b.solid, n, 2.01, true));
    let off = (count(&|e| fine[e] && !by_b[e]) / count(&|e| fine[e])).max(count(&|e| b.solid[e] && !by_a[e]) / count(&|e| b.solid[e]));
    (count(&|e| fine[e] && b.solid[e]) / count(&|e| fine[e] || b.solid[e]), off)
}

/// Holes through the solid: pieces and closed hollows less the Euler number of its cells.
fn holes(r: &Outcome) -> i64 {
    let [nx, ny, nz] = r.dims;
    // corners, edges, faces and cells, each at its place in a grid twice as fine
    let n = [2 * nx + 1, 2 * ny + 1, 2 * nz + 1];
    let mut there = vec![false; n[0] * n[1] * n[2]];
    for e in (0..r.solid.len()).filter(|e| r.solid[*e]) {
        let c = [e % nx, e / nx % ny, e / nx / ny];
        (0..27).for_each(|q| there[((2 * c[2] + q / 9) * n[1] + 2 * c[1] + q / 3 % 3) * n[0] + 2 * c[0] + q % 3] = true);
    }
    let euler: i64 = (0..there.len()).filter(|p| there[*p]).map(|p| if (p % n[0] % 2 + p / n[0] % n[1] % 2 + p / n[0] / n[1] % 2) % 2 == 0 { 1 } else { -1 }).sum();
    // the empty space, with a border so that what is open to the outside is one
    let wide = r.dims.map(|n| n + 2);
    let space: Vec<bool> = (0..wide[0] * wide[1] * wide[2])
        .map(|e| {
            let c = [e % wide[0], e / wide[0] % wide[1], e / wide[0] / wide[1]];
            (0..3).any(|a| c[a] == 0 || c[a] > r.dims[a]) || !r.solid[((c[2] - 1) * ny + c[1] - 1) * nx + c[0] - 1]
        })
        .collect();
    r.pieces as i64 + pieces(&space, wide).1 as i64 - 1 - euler
}

fn same_layout(size: DVec3, cell: f64, member: f64, keep: f64, common: f64, within: f64) {
    let s = Settings { member, keep, steps: 120, ..Default::default() };
    let [a, b] = [cell, cell / 2.0].map(|c| go(&arm(size, c, &[v(0.0, 0.0, -1000.0)]), &s));
    let ((both, off), h) = (alike(&a, &b), [holes(&a), holes(&b)]);
    println!("{cell} mm {:?} kept {:.4} {:?}; half of it {:?} kept {:.4} {:?}; {both:.3} in both, {off:.4} farther than a cell; holes {h:?}", a.compliance, a.kept, a.why, b.compliance, b.kept, b.why);
    // members a cell and a half thick are drawn with one or two: up to a third is in one only;
    // of members two cells thick, with half a cell more or less on each side, a fifth
    assert!(both > common && off < 0.02, "{both} {off}");
    assert_eq!(h[0], h[1]);
    // large cells are stiffer in themselves, so each is measured by its whole part
    let part = |o: &Outcome| o.compliance[0] / o.whole[0];
    assert!((part(&a) / part(&b) - 1.0).abs() < within, "{} {}", part(&a), part(&b));
}

#[test]
fn half_the_cell_gives_the_same_design() {
    same_layout(v(48.0, 16.0, 32.0), 4.0, 6.0, 0.4, 0.66, 0.15);
}

#[test]
#[ignore = "20 s optimised, minutes without: 54,000 cells"]
fn at_2_and_1_mm_the_design_is_the_same() {
    same_layout(v(60.0, 20.0, 40.0), 2.0, 4.0, 0.3, 0.8, 0.05);
}

/// A load straight down the middle of a block is the same from both sides: so is the design.
/// And with 1 thread or 8 it is the same to the last bit.
#[test]
fn a_design_is_as_even_as_its_problem_whatever_the_threads() {
    let p = arm(v(24.0, 12.0, 16.0), 1.0, &[v(0.0, 0.0, -1000.0)]);
    let s = Settings { member: 2.0, steps: 60, threads: 1, ..Default::default() };
    let one = go(&p, &s);
    let many = go(&p, &Settings { threads: 8, ..s });
    assert_eq!(one.density, many.density);
    assert_eq!(one.compliance, many.compliance);
    let at = |i: usize, j: usize, k: usize| one.density[(k * 12 + j) * 24 + i];
    let far = (0..24 * 12 * 16).map(|e| [e % 24, e / 24 % 12, e / 288]).map(|[i, j, k]| f64::abs(at(i, j, k) - at(i, 11 - j, k))).fold(0.0, f64::max);
    assert!(far < 1e-3, "{far}");
    assert_eq!(one.pieces, 1);
}

/// The same block turned a quarter round z, with its load.
#[test]
fn a_turned_problem_gets_the_turned_design() {
    let s = Settings { member: 2.0, steps: 60, ..Default::default() };
    let a = go(&arm(v(24.0, 8.0, 16.0), 1.0, &[v(0.0, 300.0, -1000.0)]), &s);
    // x to y, y to −x
    let near = flat(DVec3::ZERO, v(8.0, 0.0, 16.0));
    let far = flat(v(0.0, 24.0, 0.0), v(8.0, 24.0, 16.0));
    let p = Problem { part: block(DVec3::ZERO, v(8.0, 24.0, 16.0)), material: STEEL, cell: 1.0, cases: vec![case("", vec![near], vec![Load::Force { patch: far, force: v(-300.0, 0.0, -1000.0) }])], solid: vec![], apart: vec![], empty: vec![], together: vec![] };
    let b = go(&p, &s);
    let far = (0..a.density.len()).map(|e| [e % 24, e / 24 % 8, e / 192]).map(|[i, j, k]| f64::abs(a.density[(k * 8 + j) * 24 + i] - b.density[(k * 24 + i) * 8 + 7 - j])).fold(0.0, f64::max);
    assert!(far < 1e-3, "{far}");
    assert!((a.compliance[0] - b.compliance[0]).abs() < 1e-6 * a.compliance[0], "{:?} {:?}", a.compliance, b.compliance);
}

/// Down in one case and sideways in the other. For their sum it is one slanted load, and the
/// design for that carries each of them worse.
#[test]
fn two_cases_are_not_their_sum() {
    let (down, side) = (v(0.0, 0.0, -1000.0), v(0.0, 1000.0, 0.0));
    let size = v(24.0, 12.0, 12.0);
    let s = Settings { member: 2.0, steps: 35, keep: 0.4, ..Default::default() };
    let both = go(&arm(size, 1.0, &[down, side]), &s);
    let sum = go(&arm(size, 1.0, &[down + side]), &s);
    // the design for the sum, under each case by itself
    let two = arm(size, 1.0, &[down, side]);
    let (mut m, _) = Model::new(&two, &s).unwrap();
    let scale: Vec<f64> = sum.solid.iter().map(|s| if *s { 1.0 } else { EMPTY }).collect();
    let (each, _) = m.carry(&scale, &scale, 1e-8, &AtomicBool::new(false)).unwrap();
    println!("for both {:?} kept {}, for the sum {each:?} kept {}", both.compliance, both.kept, sum.kept);
    assert!((both.kept - sum.kept).abs() < 0.02);
    // square and with the same load each way, so alike in both
    assert!((both.compliance[0] / both.compliance[1] - 1.0).abs() < 0.02, "{:?}", both.compliance);
    assert!(each[0] + each[1] > 1.1 * (both.compliance[0] + both.compliance[1]), "{each:?} {:?}", both.compliance);
}

/// The finished shape as an ordinary stress study: the plain solver's work of the loads is the
/// compliance given with the design, but for the millionth of stiffness in the empty cells.
#[test]
fn a_study_of_the_finished_shape_gives_its_figure() {
    let p = arm(v(24.0, 8.0, 16.0), 1.0, &[v(200.0, 0.0, -1000.0)]);
    let r = go(&p, &Settings { member: 2.0, steps: 40, ..Default::default() });
    let mut study = Study::new(STEEL, 1.0);
    (study.fixed, study.loads, study.tolerance) = (p.cases[0].fixed.clone(), p.cases[0].loads.clone(), 1e-9);
    let shape = r.shape();
    let s = solve(&shape, &study).unwrap();
    let g = construct_fea::grid_case(&shape, &STEEL, 1.0, &study.fixed, &[], &study.loads).unwrap();
    assert_eq!(g.solid, r.solid);
    let work: f64 = s.nodes.iter().zip(&s.displacement).map(|(n, d)| d.dot(g.force[(n[2] * 9 + n[1]) * 25 + n[0]])).sum();
    println!("{work} by the study, {} with the design", r.compliance[0]);
    assert!((work / r.compliance[0] - 1.0).abs() < 1e-3, "{work} {}", r.compliance[0]);
}

#[test]
fn regions_stay_full_and_empty() {
    let mut p = arm(v(30.0, 10.0, 16.0), 1.0, &[v(0.0, 0.0, -1000.0)]);
    p.solid = vec![block(v(12.0, 3.0, 13.0), v(16.0, 7.0, 16.0))];
    p.empty = vec![block(v(8.0, -1.0, 5.0), v(18.0, 11.0, 11.0))];
    let r = go(&p, &Settings { member: 2.0, steps: 60, ..Default::default() });
    for (e, s) in r.solid.iter().enumerate() {
        let [i, j, k] = [e % 30, e / 30 % 10, e / 300];
        if (12..16).contains(&i) && (3..7).contains(&j) && k >= 13 {
            assert!(s, "{i} {j} {k}");
        }
        if (8..18).contains(&i) && (5..11).contains(&k) {
            assert!(!s, "{i} {j} {k}");
        }
    }
    // it is a part of the room left, 4,800 − 600 cells
    let count = r.solid.iter().filter(|s| **s).count() as f64;
    assert!((r.kept - count / 4200.0).abs() < 1e-12 && (r.kept - 0.3).abs() < 0.02, "{}", r.kept);
}

/// A wall that hangs by its foot under its own weight alone: what is far from the foot only
/// pulls, so material gathers near it, and the lighter part pulls less.
#[test]
fn own_weight_follows_the_design() {
    let foot = flat(DVec3::ZERO, v(0.0, 6.0, 20.0));
    let size = v(30.0, 6.0, 20.0);
    let g = Load::Gravity { acceleration: v(0.0, 0.0, -9810.0) };
    let mut p = arm(size, 1.0, &[v(0.0, 0.0, -1.0)]);
    p.cases = vec![case("", vec![foot], vec![g])];
    let r = go(&p, &Settings { member: 2.0, steps: 60, keep: 0.4, ..Default::default() });
    let half = |a: usize, b: usize| r.solid.iter().enumerate().filter(|(e, s)| **s && (a..b).contains(&(e % 30))).count();
    assert!(half(0, 10) > 3 * half(20, 30), "{} {}", half(0, 10), half(20, 30));
    let (mut m, _) = Model::new(&p, &Settings { member: 2.0, ..Default::default() }).unwrap();
    let whole = vec![1.0; m.cells.len()];
    let (c, _) = m.carry(&whole, &whole, 1e-9, &AtomicBool::new(false)).unwrap();
    println!("own weight: {:?} whole {c:?}", r.compliance);
    assert!(r.compliance[0] < c[0], "{:?} {c:?}", r.compliance);
}

/// No member comes out under the size asked for, also when the steps run out.
#[test]
fn members_keep_their_size() {
    keeps(2.0, 30);
}

#[test]
fn thicker_members_keep_their_size() {
    keeps(3.0, 60);
}

fn keeps(member: f64, steps: usize) {
    let p = arm(v(40.0, 8.0, 24.0), 1.0, &[v(0.0, 0.0, -1000.0)]);
    let r = go(&p, &Settings { member, steps, ..Default::default() });
    let thin = r.thinner_than(member);
    println!("{member}: {} of {} cells thinner; grey {:.3}, {:?} after {}", thin.len(), r.solid.iter().filter(|s| **s).count(), r.grey, r.why, r.steps);
    assert!(thin.is_empty(), "{thin:?}");
    assert!(r.grey < 0.1 && r.carries(), "{} {:?}", r.grey, r.compliance);
}

#[test]
fn in_little_room_members_are_less_than_a_cell_thinner() {
    let tight = go(&arm(v(24.0, 6.0, 24.0), 1.0, &[v(0.0, 0.0, -1000.0)]), &Settings { member: 4.0, keep: 0.4, steps: 60, ..Default::default() });
    println!("tight: {} mm of 4", tight.thinnest(4.0));
    assert!(tight.carries() && tight.thinnest(4.0) >= 3.0, "{} {:?}", tight.thinnest(4.0), tight.compliance);
}

#[test]
fn the_thinnest_member_is_measured() {
    // a bar of 2 by 8 cells is thinner than 5, and not than 2
    let solid: Vec<bool> = (0..20 * 20 * 20).map(|e| [e / 20 % 20, e / 400]).map(|[j, k]| (9..11).contains(&j) && (6..14).contains(&k)).collect();
    let o = Outcome { apart: vec![], may: vec![], origin: DVec3::ZERO, cell: 1.0, dims: [20; 3], density: vec![], field: vec![], solid, kept_cells: vec![false; 8000], part: vec![true; 8000], plate: None, kept: 0.0, compliance: vec![], whole: vec![], grey: 0.0, pieces: 1, steps: 0, why: Why::Settled };
    assert!(o.thinner_than(2.0).is_empty());
    // to a cell either way, as cells are all it has to measure with
    assert!((2.0..=3.0).contains(&o.thinnest(6.0)), "{}", o.thinnest(6.0));
    assert_eq!(o.thinner_than(5.0).len(), 20 * 2 * 8);
}

#[test]
fn it_stops_when_told_and_refuses_what_cannot_work() {
    let p = arm(v(20.0, 8.0, 12.0), 1.0, &[v(0.0, 0.0, -100.0)]);
    let s = Settings { member: 2.0, ..Default::default() };
    let mut heard = 0;
    let r = optimise(&p, &s, &AtomicBool::new(false), &mut |g| { heard = g.step; g.step < 3 }).unwrap();
    assert_eq!((r.why, r.steps, heard, r.compliance.len()), (Why::Stopped, 3, 3, 0));
    let r = optimise(&p, &s, &AtomicBool::new(true), &mut |_| true).unwrap();
    assert_eq!((r.why, r.steps), (Why::Stopped, 0));
    let r = go(&p, &Settings { steps: 4, ..s.clone() });
    assert_eq!((r.why, r.steps), (Why::StepLimit, 4));

    let no = |p: &Problem, s: &Settings| optimise(p, s, &AtomicBool::new(false), &mut |_| true).unwrap_err();
    let with = |f: &dyn Fn(&mut Problem)| { let mut p = p.clone(); f(&mut p); no(&p, &s) };
    for (why, said) in [
        ("load case", with(&|p| p.cases.clear())),
        ("no load", with(&|p| p.cases[0].loads.clear())),
        ("pulls nowhere", with(&|p| p.cases[0].loads = vec![Load::Force { patch: flat(v(20.0, 0.0, 0.0), v(20.0, 8.0, 12.0)), force: DVec3::ZERO }])),
        ("finite", with(&|p| p.cases[0].loads = vec![Load::Force { patch: flat(v(20.0, 0.0, 0.0), v(20.0, 8.0, 12.0)), force: v(f64::NAN, 0.0, 0.0) }])),
        ("fixed", with(&|p| p.cases[0].fixed.clear())),
        ("weight must", with(&|p| p.cases[0].weight = f64::NAN)),
        ("overlap", with(&|p| { p.solid = vec![block(v(5.0, 0.0, 0.0), v(9.0, 8.0, 8.0))]; p.empty = p.solid.clone(); })),
        ("free to", with(&|p| p.empty = vec![block(v(9.0, -1.0, -1.0), v(12.0, 9.0, 13.0))])),
        ("load acts", with(&|p| p.empty = vec![block(v(17.0, -1.0, -1.0), v(21.0, 9.0, 13.0))])),
        ("nothing to optimise", with(&|p| p.solid = vec![p.part.clone()])),
        ("at most 1", no(&p, &Settings { keep: 1.5, ..s.clone() })),
        ("at most 1", no(&p, &Settings { keep: f64::NAN, ..s.clone() })),
        ("already", no(&p, &Settings { keep: 0.05, ..s.clone() })),
        ("one and a half cells", no(&p, &Settings { member: 1.0, ..s.clone() })),
        ("one step", no(&p, &Settings { steps: 0, ..s.clone() })),
    ] {
        assert!(said.contains(why), "{why}: {said}");
    }
    // a hundredth more than what has to stay cannot reach from one end to the other
    let r = go(&p, &Settings { keep: 0.11, steps: 30, ..s.clone() });
    assert!(!r.carries() && r.pieces > 1, "{} {:?} {:?}", r.pieces, r.compliance, r.whole);
    // all of it is an answer too
    let r = go(&p, &Settings { keep: 1.0, ..s });
    // but the edges, which no ball reaches into
    assert!(r.kept > 0.97, "{}", r.kept);
}

/// The block of the work package. Run with `--ignored --nocapture`; CELL and MEMBER in mm.
#[test]
#[ignore = "a timing: run it by itself"]
fn block_timing() {
    let of = |name: &str, or: f64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let p = arm(v(60.0, 20.0, 40.0), of("CELL", 2.0), &[v(0.0, 0.0, -1000.0)]);
    let s = Settings { member: of("MEMBER", 4.0), steps: of("STEPS", 120.0) as usize, threads: of("THREADS", 8.0) as usize, ..Default::default() };
    let t = std::time::Instant::now();
    let r = optimise(&p, &s, &AtomicBool::new(false), &mut |g| {
        if g.step % 5 == 0 {
            println!("{:4} {:8.2}s {:10.4} kept {:.4} change {:.3} solves {}", g.step, t.elapsed().as_secs_f64(), g.compliance[0], g.kept, g.change, g.solves);
        }
        true
    })
    .unwrap();
    println!("{} cells, {:?} after {} steps, {:.2} s; compliance {:?}, kept {:.4}, grey {:.4}, {} pieces, {} cells thinner", r.solid.len(), r.why, r.steps, t.elapsed().as_secs_f64(), r.compliance, r.kept, r.grey, r.pieces, r.thinner_than(s.member).len());
    if let Ok(out) = std::env::var("OUT") {
        std::fs::write(out, r.solid.iter().map(|s| *s as u8).collect::<Vec<_>>()).unwrap();
    }
}

/// Told to stop at its last step, it has no figures to show, rather than half worked out ones.
#[test]
fn a_stop_at_the_very_end_gives_no_figures() {
    let p = arm(v(20.0, 6.0, 10.0), 1.0, &[v(0.0, 0.0, -100.0)]);
    let stop = AtomicBool::new(false);
    let r = optimise(&p, &Settings { member: 2.0, keep: 0.5, steps: 12, ..Default::default() }, &stop, &mut |g| { if g.step == 12 { stop.store(true, Relaxed) } true }).unwrap();
    assert_eq!((r.why, r.steps, r.compliance.len(), r.whole.len(), r.carries()), (Why::Stopped, 12, 0, 0, false));
}

/// A load on nothing but the support itself has no way through the part to look for.
#[test]
fn a_load_on_its_own_support_is_refused() {
    let wall = flat(DVec3::ZERO, v(0.0, 6.0, 10.0));
    let mut p = arm(v(20.0, 6.0, 10.0), 1.0, &[v(0.0, 0.0, -100.0)]);
    p.cases[0].loads = vec![Load::Force { patch: wall, force: v(0.0, 0.0, -100.0) }];
    let s = Settings { member: 2.0, keep: 0.5, steps: 12, ..Default::default() };
    assert!(optimise(&p, &s, &AtomicBool::new(false), &mut |_| true).unwrap_err().contains("only on what is held"));
    // with its own weight there is
    p.cases[0].loads.push(Load::Gravity { acceleration: v(0.0, 0.0, -9810.0) });
    assert!(go(&p, &s).compliance[0] > 0.0);
}

/// A step shows as many cells as it has material for, the fullest, and not those that have to stay nor
/// what lies against them and leads nowhere.
#[test]
fn a_step_shows_its_fullest_cells() {
    let look = |density: Vec<f32>, kept: usize| {
        let n = density.len();
        Look { origin: DVec3::ZERO, cell: 1.0, dims: [n, 1, 1], density: std::sync::Arc::new(density), kept: std::sync::Arc::new((0..n).map(|e| e == kept).collect()) }
    };
    let volume = |l: Look| construct_mesh::analyse(&l.shape(), 45.0).volume;
    // 0.4 + 0.3 + 0.2 + 0.1 = 1 cell beside the one that stays: the fullest, two cells away from that
    assert!((volume(look(vec![0.4, 0.1, 1.0, 0.3, 0.2], 2)) - 1.0).abs() < 1e-6);
    // full ones show as they are: with what leads to them, and without a lump on the other side
    assert!((volume(look(vec![1.0, 1.0, 1.0, 1.0, 0.0], 2)) - 2.0).abs() < 1e-6);
    assert!(look(vec![0.0, 1.0, 1.0, 1.0, 0.0], 2).shape().indices.is_empty());
    assert!(look(vec![0.0, 0.0, 1.0], 2).shape().indices.is_empty());
}

/// A T: a post of 12 x 20 x 30 under a plate of 60 x 20 x 8. `held` and `pushed` are heights of level faces, or None for the end of
/// one arm.
pub fn tee(cell: f64, held: Option<f64>, pushed: Option<f64>, force: DVec3) -> Problem {
    // its outline, seen along y, once round, and its two flat sides in triangles of the same corners
    let round = [[24.0, 0.0], [36.0, 0.0], [36.0, 30.0], [60.0, 30.0], [60.0, 38.0], [0.0, 38.0], [0.0, 30.0], [24.0, 30.0]];
    let mut part = TriMesh::default();
    for y in [0.0, 20.0] {
        part.positions.extend(round.map(|[x, z]| [x, y, z]));
    }
    for [a, b, c] in [[0u32, 1, 2], [0, 2, 7], [5, 6, 7], [5, 7, 2], [5, 2, 3], [5, 3, 4]] {
        part.indices.extend([a, b, c, a + 8, c + 8, b + 8]);
    }
    for k in 0..8u32 {
        let n = (k + 1) % 8;
        part.indices.extend([k, k + 8, n + 8, k, n + 8, n]);
    }
    let face = |at: Option<f64>| match at {
        None => vec![[v(60.0, 0.0, 30.0), v(60.0, 20.0, 30.0), v(60.0, 20.0, 38.0)], [v(60.0, 0.0, 30.0), v(60.0, 20.0, 38.0), v(60.0, 0.0, 38.0)]],
        Some(z) => { let (a, b) = if z > 0.0 { (0.0, 60.0) } else { (24.0, 36.0) }; vec![[v(a, 0.0, z), v(b, 0.0, z), v(b, 20.0, z)], [v(a, 0.0, z), v(b, 20.0, z), v(a, 20.0, z)]] }
    };
    Problem { part, cell, cases: vec![case("press", vec![face(held)], vec![Load::Force { patch: face(pushed), force }])], ..arm(v(1.0, 1.0, 1.0), cell, &[v(0.0, 0.0, 1.0)]) }
}

/// Whatever the way of making, no cell of a held or loaded face is missing in what is calculated: a printer's filter took the arms
/// of the T away, and the face on them, and all the load went on what was left over the post.
#[test]
fn nothing_of_what_is_held_or_loaded_is_ever_missing() {
    let print = |axis, down, overhang| Making { print: Some(Build { axis, down, overhang }), ..Default::default() };
    let mill = |sides: &[(usize, bool)], radius| Some(Milling::sides(sides, radius));
    let ways = [
        Making::default(),
        print(2, false, 45.0),
        print(2, true, 45.0),
        print(0, false, 60.0),
        print(1, true, 30.0),
        Making { mirror: [false, true, false], ..print(2, false, 45.0) },
        Making { plate: Some(1), ..Default::default() },
        Making { mill: mill(&[(2, true), (2, false)], 2.0), ..Default::default() },
        Making { plate: Some(1), mill: mill(&[(1, true)], 2.0), ..Default::default() },
        Making { mill: mill(&[(1, true), (1, false)], 0.0), ..Default::default() },
    ];
    let cases = [("all of the top", Some(0.0), Some(38.0), v(0.0, 0.0, -2000.0)), ("one arm", Some(0.0), None, v(0.0, 0.0, -200.0)), ("held at the top", Some(38.0), Some(0.0), v(0.0, 0.0, -2000.0))];
    for (name, held, pushed, force) in cases {
        let p = tee(2.0, held, pushed, force);
        for making in &ways {
            let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: making.clone(), member: 4.0, thickest: None, steps: 8, threads: 0 };
            let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
            let o = &r.outcome;
            // the user's body, cell by cell: the two layers under the top, over the foot, or at the end of the arm
            let body = construct_fea::cells_inside(&p.part, o.origin, o.cell, o.dims);
            let (mut all, mut there) = (0, 0);
            for e in (0..body.len()).filter(|e| body[*e]) {
                let at = o.origin + (DVec3::new((e % o.dims[0]) as f64, (e / o.dims[0] % o.dims[1]) as f64, (e / o.dims[0] / o.dims[1]) as f64) + 0.5) * o.cell;
                let near = |z: Option<f64>| match z { None => at.x > 58.0, Some(0.0) => at.z < 2.0, Some(z) => at.z > z - 2.0 };
                if near(held) || near(pushed) {
                    (all, there) = (all + 1, there + usize::from(o.solid[e]));
                }
            }
            assert!(all > 50 && there == all, "{name}, {making:?}: {there} of {all}");
            assert!(o.kept_cells.iter().zip(&o.solid).all(|(k, s)| !k || *s));
            // what the search adds by itself never hangs
            if let Some(b) = making.print {
                assert!(unheld(&o.solid, o.dims, b.axis, if b.down { -1 } else { 1 }, b.overhang).iter().all(|e| o.kept_cells[*e]), "{name} {making:?}");
            }
            // what hangs is told: on its foot the arms do, 24 x 20 mm each, where all of the top has to stay
            let told = measure_cells(o, &l).iter().any(|m| m.said.contains("hang in the air"));
            if making.print == Some(Build { axis: 2, down: false, overhang: 45.0 }) {
                let off = hanging(o, &l);
                match name {
                    "one arm" => assert!(off > 0.0 && off <= 100.0, "{off}"),
                    // at 45 degrees the post reaches 8 mm further out up to the kept layer, 8 mm over it, and no more
                    _ => assert!((640.0..=960.0).contains(&off), "{off}"),
                }
                assert!(told);
                // on its head nothing does, and that is found without a search
                assert!(other_ways_up(o, &l).contains(&(2, true)), "{name}");
                let all: Vec<_> = measure_cells(o, &l).into_iter().filter(|m| m.supports).map(|m| m.said).collect();
                assert!(all.iter().any(|s| s.contains("NEEDS SUPPORTS") && s.contains("-z") && s.contains(" at x ")), "{all:?}");
            } else if making.print.is_none() || making.print == Some(Build { axis: 2, down: true, overhang: 45.0 }) {
                assert!(!told, "{name} {making:?}");
            }
        }
    }
}

/// A loaded face that hangs, but with room beneath it, gets something put there: over a block that is solid down to the bed all of
/// its top is carried.
#[test]
fn what_can_be_carried_is() {
    let mut p = arm(v(40.0, 20.0, 30.0), 2.0, &[v(0.0, 0.0, 1.0)]);
    let level = |z: f64, a: f64, b: f64| vec![[v(a, 0.0, z), v(b, 0.0, z), v(b, 20.0, z)], [v(a, 0.0, z), v(b, 20.0, z), v(a, 20.0, z)]];
    p.cases = vec![case("press", vec![level(0.0, 0.0, 10.0)], vec![Load::Force { patch: level(30.0, 0.0, 40.0), force: v(0.0, 0.0, -500.0) }])];
    for (down, overhang) in [(false, 45.0), (false, 30.0), (false, 60.0)] {
        let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making { print: Some(Build { axis: 2, down, overhang }), ..Default::default() }, member: 4.0, thickest: None, steps: 60, threads: 0 };
        let r = lightest(&p, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        let o = &r.outcome;
        let top = (0..o.solid.len()).filter(|e| e / o.dims[0] / o.dims[1] == o.dims[2] - 1 && o.solid[*e]).count();
        println!("{overhang}: {:.1} g of {:.1}, safety {:.2}, {:?}", r.mass, 24000.0 * 7.85e-3, r.safety(), measure_cells(o, &l)[0].said);
        assert!(top == 200 && hanging(o, &l) == 0.0 && measure_cells(o, &l).iter().all(|m| m.keeps) && r.holds);
        assert!(r.mass < 0.6 * 24000.0 * 7.85e-3, "{}", r.mass);
    }
}

/// What is bridged, and what hangs: a roof over a channel 2 mm wide is held on both sides, one over 4 mm is not, and a shelf of
/// 2 mm hangs, however narrow.
#[test]
fn a_short_way_is_bridged_and_a_shelf_hangs() {
    let l = Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making { print: Some(Build { axis: 2, down: false, overhang: 0.0 }), ..Default::default() }, member: 3.0, thickest: None, steps: 1, threads: 1 };
    // cells of 1 mm, 10 x 5 x 4: solid but for `gap` in the two layers over the bed
    let off = |gap: std::ops::Range<usize>| {
        let solid: Vec<bool> = (0..200).map(|e| e / 50 == 0 && !gap.contains(&(e % 10)) || e / 50 == 1 && !gap.contains(&(e % 10)) || e / 50 >= 2).collect();
        let mut o = Outcome::of_cells(DVec3::ZERO, 1.0, [10, 5, 4], solid.clone(), vec![]);
        o.kept_cells = solid;
        hanging(&o, &l)
    };
    assert_eq!((off(4..6), off(3..7), off(8..10), off(0..0)), (0.0, 20.0, 10.0, 0.0));
}
