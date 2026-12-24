//! `construct join`: parts between places, from the studies saved in a design.

use crate::opt;
use construct_model::Document;
use construct_model::engine::Scene;

pub fn run(args: &[String], scene: &Scene, doc: &Document) -> Result<(), String> {
    if doc.joins.is_empty() {
        return Err("the design has no study that joins places; add one with a set_joins command".into());
    }
    let one = opt(args, "--study");
    let studies: Vec<_> = doc.joins.iter().filter(|j| one.as_ref().is_none_or(|n| *n == j.name)).collect();
    if studies.is_empty() {
        return Err(format!("there is no study called {}; the design has {}", one.unwrap_or_default(), doc.joins.iter().map(|j| j.name.as_str()).collect::<Vec<_>>().join(", ")));
    }
    let out = opt(args, "--shape");
    if out.is_some() && studies.len() > 1 {
        return Err("the design has several studies: name the one for --shape with --study".into());
    }
    if let Some(o) = &out
        && std::path::Path::new(o).exists()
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
        println!("{}: {} places, {} load case{}, cells of {:.3} mm", s.name, j.places.len(), j.cases.len(), if j.cases.len() == 1 { "" } else { "s" }, j.cell);
        for n in &q.notes {
            println!("  note: {n}");
        }
        if args.iter().any(|a| a == "--check") {
            println!("  everything needed is there");
            continue;
        }
        let r = construct_generative::lightest(&q.problem, &l, &std::sync::atomic::AtomicBool::new(false), &mut |g| {
            eprint!("\rstep {} of at most {}, {:.1}% of the room ", g.step, g.steps, g.kept * 100.0);
            true
        })?;
        eprintln!();
        crate::lightest::tell(&r, &l);
        if let Some(o) = &out {
            std::fs::write(o, construct_mesh::write_stl_binary(&q.new_part(&r.outcome), "Construct joined places")).map_err(|e| e.to_string())?;
            println!("the new part between the places -> {o}; places that are bodies stay the bodies they are");
        }
    }
    Ok(())
}
