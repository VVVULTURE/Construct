//! Times each stage of turning a mesh into a solid. `cargo run --release --example mesh2brep_bench -- N...`
use construct_geom::{KernelSession, Quality};
use glam::DVec3;
use std::time::Instant;

/// A closed sphere-like mesh (bumpy: no two triangles in one plane) with about `n` triangles.
fn ball(n: usize) -> (Vec<DVec3>, Vec<[usize; 3]>) {
    let rows = ((n as f64 / 4.0).sqrt() as usize).max(3);
    let cols = rows * 2;
    let mut p = vec![DVec3::new(0.0, 0.0, -50.0)];
    for r in 1..rows {
        let th = std::f64::consts::PI * r as f64 / rows as f64;
        for c in 0..cols {
            let ph = std::f64::consts::TAU * c as f64 / cols as f64;
            let rad = 50.0 + (5.0 * th).sin() * (4.0 * ph).cos() * th.sin();
            p.push(DVec3::new(rad * th.sin() * ph.cos(), rad * th.sin() * ph.sin(), -rad * th.cos()));
        }
    }
    p.push(DVec3::new(0.0, 0.0, 50.0));
    let at = |r: usize, c: usize| 1 + (r - 1) * cols + c % cols;
    let top = p.len() - 1;
    let mut t = Vec::new();
    for c in 0..cols {
        t.push([0, at(1, c + 1), at(1, c)]);
        t.push([top, at(rows - 1, c), at(rows - 1, c + 1)]);
        for r in 1..rows - 1 {
            t.push([at(r, c), at(r, c + 1), at(r + 1, c + 1)]);
            t.push([at(r, c), at(r + 1, c + 1), at(r + 1, c)]);
        }
    }
    (p, t)
}

/// The whole recompute the app runs for a conversion.
fn engine_run(n: usize, merge: bool) {
    use construct_model::{command::{Command, History}, engine::Engine, *};
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    e.mesh_decoder = Some(|name, _| {
        let (p, t) = ball(name.parse().unwrap());
        Ok(engine::MeshBody { positions: p.iter().map(|v| v.as_vec3().to_array()).collect(), indices: t.iter().flatten().map(|i| *i as u32).collect(), groups: vec![] })
    });
    let mut doc = Document::new("bench");
    doc.attachments.insert(n.to_string(), vec![0]);
    let mut h = History::new();
    let f = h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::ImportMesh { attachment: n.to_string() }, index: None }).unwrap().feature.unwrap();
    e.recompute(&doc);
    h.apply(&mut doc, &Command::AddFeature { name: None, kind: FeatureKind::MeshToBrep { body: BodyId(f, 0), merge_planar: merge, level: false, large: None }, index: None }).unwrap();
    let c = Instant::now();
    let sc = e.recompute(&doc);
    let b = &sc.bodies[0];
    println!("ENGINE {n} merge {merge}: {:.2} s, {} faces, errors {}, problems {}", c.elapsed().as_secs_f64(), b.face_names.len(), sc.errors(), b.problems.len());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "engine" {
        return engine_run(args[1].parse().unwrap(), args[2] == "true");
    }
    for n in std::env::args().skip(1).filter_map(|a| a.parse::<usize>().ok()) {
        let (p, t) = ball(n);
        println!("{} triangles", t.len());
        let tm = construct_mesh::TriMesh { positions: p.iter().map(|v| v.as_vec3().to_array()).collect(), indices: t.iter().flatten().map(|i| *i as u32).collect() };
        let c = Instant::now();
        let r = construct_mesh::repair(&tm);
        println!("  repair   {:8.2} s", c.elapsed().as_secs_f64());
        let c = Instant::now();
        let ok = construct_mesh::analyse(&r, 45.0).watertight();
        println!("  analyse  {:8.2} s  watertight {ok}", c.elapsed().as_secs_f64());
        // the part a GPU could take over: each triangle's plane and area, each edge's fold angle
        let c = Instant::now();
        let planes: Vec<(DVec3, f64, f64)> = t
            .iter()
            .map(|q| {
                let [a, b, d] = q.map(|i| p[i]);
                let n = (b - a).cross(d - a);
                let l = n.length();
                (n / l, (n / l).dot(a), l / 2.0)
            })
            .collect();
        let flat = (1..planes.len()).filter(|i| planes[*i].0.dot(planes[i - 1].0) > 1.0 - 1e-12).count();
        println!("  triangle maths {:.4} s ({flat} neighbours in one plane)", c.elapsed().as_secs_f64());
        for merge in [false, true] {
            let mut k = construct_kernel_ogeom::OgeomSession::new();
            let c = Instant::now();
            let out = k.mesh_to_brep(&p, &t, merge).unwrap();
            println!("  brep merge {merge:5} {:8.2} s  {} faces", c.elapsed().as_secs_f64(), out.lineage.faces.len());
            if !merge {
                let c = Instant::now();
                k.edge_face_map(out.body).unwrap();
                println!("  edge map {:8.2} s", c.elapsed().as_secs_f64());
                let c = Instant::now();
                for (f, _) in &out.lineage.faces {
                    let _ = k.face_sample(*f);
                }
                println!("  samples  {:8.2} s", c.elapsed().as_secs_f64());
                let c = Instant::now();
                k.mass(out.body).unwrap();
                println!("  mass     {:8.2} s", c.elapsed().as_secs_f64());
                let c = Instant::now();
                let m = k.tessellate(out.body, Quality::default()).unwrap();
                println!("  display  {:8.2} s  {} triangles", c.elapsed().as_secs_f64(), m.triangle_count());
                let c = Instant::now();
                let _ = k.check(out.body);
                println!("  check    {:8.2} s", c.elapsed().as_secs_f64());
            }
        }
    }
}
