//! construct animate: a storyboard of a design as a video.

use super::{engine, load, opt};
use construct_io::animation::{Film, Player, film, missing};
use std::path::Path;

pub fn run(args: &[String]) -> Result<(), String> {
    let p = args.get(1).ok_or("missing file")?;
    let doc = load(p)?;
    if doc.storyboards.is_empty() {
        return Err("the design has no storyboards".into());
    }
    let names = || doc.storyboards.iter().map(|s| format!("{} ({:.1} s, {} actions)", s.name, s.long(), s.actions.len())).collect::<Vec<_>>().join(", ");
    if args.iter().any(|a| a == "--list") {
        println!("{}", names());
        return Ok(());
    }
    let out = args.get(2).filter(|a| !a.starts_with("--")).ok_or("missing output: a .mp4, .webm or .gif file, or a folder for the pictures")?;
    let story = match opt(args, "--storyboard") {
        Some(n) => doc.storyboards.iter().find(|s| s.name.to_lowercase() == n.trim().to_lowercase()).ok_or_else(|| format!("no storyboard '{n}': {}", names()))?,
        None if doc.storyboards.len() > 1 => return Err(format!("--storyboard says which: {}", names())),
        None => &doc.storyboards[0],
    };
    let fps = opt(args, "--fps").map_or(Ok(30.0), |v| v.parse::<f64>().ok().filter(|f| (1.0..=120.0).contains(f)).ok_or("--fps is between 1 and 120"))?;
    let mut st = doc.rendering.as_ref().map(construct_io::render_settings).unwrap_or_default();
    (st.width, st.height) = (1280, 720);
    if let Some(v) = opt(args, "--size") {
        let (w, h) = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).filter(|(w, h): &(usize, usize)| (2..=8192).contains(w) && (2..=8192).contains(h)).ok_or("--size is WIDTHxHEIGHT, up to 8192 each")?;
        (st.width, st.height) = (w, h);
    }
    let mut gpu = if args.iter().any(|a| a == "--cpu") { None } else { construct_render::gpu::headless_device().map_err(|e| eprintln!("{e}; rendering on the CPU")).ok() };
    st.samples = if gpu.is_some() { 64 } else { 8 };
    if let Some(v) = opt(args, "--quality") {
        st.samples = construct_render::quality(&v).flatten().ok_or("--quality is draft, normal or excellent")? as usize;
    }
    if let Some(v) = opt(args, "--samples") {
        st.samples = v.parse::<usize>().map_err(|_| "--samples is a count")?.clamp(1, 65536);
    }
    let mut e = engine();
    let scene = e.recompute(&doc);
    for m in missing(&doc, &scene, story) {
        eprintln!("warning: {m}");
    }
    let (_, fitted) = construct_io::render_setup(&scene, &doc, "iso")?;
    let to = Film::create(Path::new(out), st.width, st.height, fps)?;
    let mut players = [Player::new(e, &doc, story)?];
    players[0].annotated = args.iter().any(|a| a == "--annotations");
    let t = std::time::Instant::now();
    let mut draw = |sc: &construct_render::Scene, c: &construct_render::Camera| {
        if let Some((dev, q, _)) = &gpu {
            match construct_render::gpu::render_gpu(dev, q, sc, c, &st) {
                Ok(img) => return Ok(img),
                Err(e) => eprintln!("the GPU failed: {e}; rendering on the CPU"),
            }
            gpu = None;
        }
        Ok(construct_render::render_scene(sc, c, &st, None))
    };
    let mut said = 0;
    let n = film(&mut players, to, fps, fitted.for_size(st.width, st.height), &mut draw, &mut |i, n| {
        if i * 10 / n.max(1) > said {
            said = i * 10 / n;
            eprintln!("{i} of {n}");
        }
        true
    })?;
    println!("made {out}: {} in {n} pictures of {}x{} at {fps} a second, {} samples each, in {:.1} s", story.name, st.width, st.height, st.samples, t.elapsed().as_secs_f64());
    Ok(())
}
