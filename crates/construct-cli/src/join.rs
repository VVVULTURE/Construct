//! `construct join`: parts between places, from the studies saved in a design.

use crate::opt;
use construct_model::Document;
use construct_model::engine::Scene;
use construct_model::generative::Verdict;

pub fn run(args: &[String], scene: &Scene, doc: &Document) -> Result<(), String> {
    if doc.joins.is_empty() {
        return Err("the design has no study that joins places; add one with a set_joins command".into());
    }
    if args.iter().any(|a| a == "--all") {
        return all(args, scene, doc);
    }
    if let Some(f) = ["--csv", "--keep"].iter().find(|f| args.iter().any(|a| a == *f)) {
        return Err(format!("{f} goes with --all"));
    }
    let one = opt(args, "--study");
    let studies: Vec<_> = doc.joins.iter().filter(|j| one.as_ref().is_none_or(|n| *n == j.name)).collect();
    if studies.is_empty() {
        return Err(format!("there is no study called {}; the design has {}", one.unwrap_or_default(), doc.joins.iter().map(|j| j.name.as_str()).collect::<Vec<_>>().join(", ")));
    }
    let (out, solid) = (opt(args, "--shape"), opt(args, "--solid"));
    if (out.is_some() || solid.is_some()) && studies.len() > 1 {
        return Err("the design has several studies: name the one for --shape or --solid with --study".into());
    }
    if let Some(o) = [&out, &solid].into_iter().flatten().find(|o| std::path::Path::new(o).exists())
        && !args.iter().any(|a| a == "--overwrite")
    {
        return Err(format!("{o} exists; pass --overwrite to replace it"));
    }
    for s in studies {
        let (j, q, mut l) = construct_io::generative::join_study(scene, doc, s).map_err(|e| format!("{}: {e}", s.name))?;
        if let Some(n) = opt(args, "--iterations") {
            l.steps = n.parse().map_err(|_| format!("--iterations needs a count, not {n}"))?;
        }
        if let Some(n) = opt(args, "--threads") {
            l.threads = n.parse().map_err(|_| format!("--threads needs a count, not {n}"))?;
        }
        construct_io::generative::ready(s)?;
        println!("{}: made as {}", s.name, construct_io::generative::made_words(&s.wishes.made));
        println!("{}: {} places, {} load case{}, cells of {:.3} mm", s.name, j.places.len(), j.cases.len(), if j.cases.len() == 1 { "" } else { "s" }, j.cell);
        for n in &q.notes {
            println!("  note: {n}");
        }
        if args.iter().any(|a| a == "--check") {
            println!("  everything needed is there");
            continue;
        }
        let mut r = construct_generative::lightest(&q.problem, &l, &std::sync::atomic::AtomicBool::new(false), &mut |g| {
            eprint!("\rstep {} of at most {}, {:.1}% of the room ", g.step, g.steps, g.kept * 100.0);
            true
        })?;
        eprintln!();
        // with --cells the shape keeps the steps of its cells
        let smooth = if args.iter().any(|a| a == "--cells") { None } else { construct_io::generative::smooth_if(&j, &q, &l, &r, &Default::default())? };
        let cells = r.mass;
        if let Some(s) = &smooth {
            (r.mass, r.holds, r.checked) = (s.mass, s.holds, s.checked.clone());
        }
        let measured = match &smooth {
            Some(s) => construct_generative::measure(&j, &q, &l, &r.outcome, &s.mesh),
            None => construct_generative::measure_cells(&r.outcome, &l),
        };
        crate::lightest::tell(&r, &l, &measured);
        if let Some(s) = &smooth {
            let fuller = if s.fuller > 0.0 { format!("; made {:.2} mm fuller{}", s.fuller, if s.holds { " to keep the limits" } else { ", in vain" }) } else { String::new() };
            println!("  that is the smooth part, up to {:.2} mm from its cells, which weigh {cells:.2} g{fuller}", s.off);
            if let Some(f) = construct_io::generative::least_safety(s) {
                println!("  with cells half as large its safety is {f:.2}");
            }
            match Verdict::new(s.holds, s.finer_holds) {
                Verdict::CoarseOnly => println!("IT HOLDS WITH COARSE CELLS ONLY: with cells half as large the limits are not met; take a finer detail or ask for more safety"),
                Verdict::CoarseTried => println!("  it holds with these cells; finer ones would be too many and were not tried"),
                Verdict::Holds => println!("  it holds with both"),
                Verdict::No => {}
            }
            if s.crossings > 0 {
                println!("  note: its surface goes through itself in {} places; repair the mesh, or take a finer detail", s.crossings);
            }
            if s.hollows > 0 {
                println!("  it has {} closed hollow{} inside", s.hollows, if s.hollows == 1 { "" } else { "s" });
            }
            if s.mesh.triangle_count() > 500_000 {
                println!("  note: {} triangles; a coarser detail gives fewer", s.mesh.triangle_count());
            }
        }
        if let Some(o) = &solid {
            let p = construct_io::generative::into_solid(scene, doc, (s, &j, &q, &l), &r.outcome, args.iter().any(|a| a == "--keep-places"), &Default::default(), &|d| crate::engine().recompute(d))?;
            let f = &p.form;
            let mut doc = doc.clone();
            construct_model::command::History::new().apply_all(&mut doc, "solid", &p.steps).map_err(|e| e.to_string())?;
            construct_io::save(&doc, std::path::Path::new(o)).map_err(|e| format!("{o}: {e}"))?;
            let safety = |c: &[construct_generative::Checked]| c.iter().map(|c| c.safety).fold(f64::INFINITY, f64::min);
            println!("as a form of {} faces: {:.2} g, safety {:.2}{}, {}", f.cage.faces.len(), f.mass, safety(&f.checked), f.finer.as_ref().map_or(String::new(), |c| format!(", {:.2} with cells half as large", safety(c))), Verdict::new(f.holds, f.finer_holds).words());
            println!("  up to {:.2} mm from the smooth part", f.off);
            match &p.apart {
                None => println!("the design with the part and its places as one solid -> {o}"),
                Some(why) => println!("the design with the part as a solid beside its places -> {o}; they could not be joined: {why}"),
            }
        }
        if let Some(o) = &out {
            std::fs::write(o, construct_mesh::write_stl_binary(&smooth.map_or_else(|| q.new_part(&r.outcome), |s| s.mesh), "Construct joined places")).map_err(|e| e.to_string())?;
            println!("the new part between the places -> {o}; places that are bodies stay the bodies they are");
        }
    }
    Ok(())
}

/// Every combination of what the studies say is to be tried.
fn all(args: &[String], scene: &Scene, doc: &Document) -> Result<(), String> {
    use construct_io::generative::{made_words, outcomes_csv, stamp_now, time_a_step, work_out};
    let free = |flag: &str| -> Result<Option<String>, String> {
        let Some(o) = opt(args, flag) else { return Ok(None) };
        if std::path::Path::new(&o).exists() && !args.iter().any(|a| a == "--overwrite") {
            return Err(format!("{o} exists; pass --overwrite to replace it"));
        }
        Ok(Some(o))
    };
    let (csv, keep) = (free("--csv")?, free("--keep")?);
    let threads = opt(args, "--threads").map_or(Ok(0), |n| n.parse().map_err(|_| format!("--threads needs a count, not {n}")))?;
    let one = opt(args, "--study");
    let variants: Vec<_> = doc.joins.iter().filter(|j| one.as_ref().is_none_or(|n| *n == j.name)).flat_map(|j| j.variants()).collect();
    if variants.is_empty() {
        return Err(format!("there is no study called {}", one.unwrap_or_default()));
    }
    let stop = Default::default();
    // one that cannot be worked out has no steps to time
    match variants.iter().find_map(|v| time_a_step(scene, doc, v, threads, &stop).ok().map(|t| t * f64::from(v.wishes.steps))) {
        Some(t) => println!("{} combinations; the first steps, timed, make it {:.0} s or more, as steps get slower while the part gets thin", variants.len(), t * variants.len() as f64),
        None => println!("{} combinations", variants.len()),
    }
    let mut out = Vec::new();
    for (i, v) in variants.iter().enumerate() {
        let what = format!("{}: {}, {}, {}", v.name, if v.material.is_empty() { "own material" } else { &v.material }, made_words(&v.wishes.made), v.wishes.member);
        let Some(o) = work_out(scene, doc, v, threads, &stop, &mut |g| { eprint!("\r{} of {}: step {} of at most {} ", i + 1, variants.len(), g.step, g.steps); true }) else { continue };
        eprintln!();
        match o.worst() {
            _ if !o.failed.is_empty() => println!("{what}: no shape: {}", o.failed),
            Some((s, m)) => println!("{what}, {}: {:.2} g, safety {s:.2}, moves {m:.4} mm, {}, {:.0} s", o.asked(), o.mass, if o.holds { o.verdict().words() } else { "LIMITS NOT MET" }, o.seconds),
            None => println!("{what}: does not carry its loads"),
        }
        o.process.iter().for_each(|p| println!("  {p}"));
        out.push(o);
    }
    for (i, o) in out.iter().enumerate() {
        if let Some(b) = out.iter().position(|q| q.study == o.study && q.beats(o)) {
            println!("number {} is beaten in weight, safety and movement by number {}", i + 1, b + 1);
        }
    }
    if let Some(f) = csv {
        std::fs::write(&f, outcomes_csv(&out, &|o| stamp_now(scene, doc, o))).map_err(|e| format!("{f}: {e}"))?;
        println!("figures -> {f}");
    }
    if let Some(f) = keep {
        let mut doc = doc.clone();
        doc.outcomes.retain(|o| !out.iter().any(|n| (&n.study, &n.material, &n.wishes) == (&o.study, &o.material, &o.wishes)));
        doc.outcomes.extend(out);
        construct_io::save(&doc, std::path::Path::new(&f)).map_err(|e| format!("{f}: {e}"))?;
        println!("the design with its outcomes -> {f}");
    }
    Ok(())
}
