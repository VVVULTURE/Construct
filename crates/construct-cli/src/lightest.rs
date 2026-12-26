//! `construct stress … --lightest S`: the least material that keeps a safety factor; `--strongest W`: the highest
//! safety factor for a weight.

use crate::opt;
use construct_io::generative::{MADE, made_of, making, thinnest_for};
use construct_model::generative::{Made, Wishes, Verdict};
use construct_generative::{Light, Most, Problem, Why, lightest};
use construct_model::engine::Scene;
use construct_model::{BodyId, Document, FaceRef, StressStudy};

/// The options with a value that only `--lightest`, `--strongest` and `--optimize … --member` know.
const VALUED: [&str; 15] = ["--made", "--strongest", "--yield-at", "--thickest", "--mill", "--above", "--print", "--lightest", "--member", "--still", "--mirror", "--plate", "--solid", "--empty", "--threads"];

pub fn run(args: &[String], scene: &Scene, doc: &Document, studies: &[StressStudy]) -> Result<(), String> {
    let (p, l) = read(args, scene, doc, studies)?;
    let out = opt(args, "--shape");
    if let Some(o) = &out
        && std::path::Path::new(o).exists()
        && !args.iter().any(|a| a == "--overwrite")
    {
        return Err(format!("{o} exists; pass --overwrite to replace it"));
    }
    let mut r = lightest(&p, &l, &std::sync::atomic::AtomicBool::new(false), &mut |g| {
        eprint!("\rstep {} of at most {}, {:.1}% kept ", g.step, g.steps, g.kept * 100.0);
        true
    })?;
    eprintln!();
    r.only_all_there();
    // with --cells the shape keeps the steps of its cells
    let smooth = if args.iter().any(|a| a == "--cells") { None } else { construct_io::generative::smooth_part_if(&p, &l, &mut r, &Default::default(), &mut |g| {
        eprint!("\rstronger where it became smooth: step {} of at most {} ", g.step, g.steps);
        true
    })? };
    let cells = r.mass;
    if let Some(s) = &smooth {
        (r.mass, r.holds, r.checked, r.judged) = (s.mass, s.holds, s.checked.clone(), s.judge.on_surface());
    }
    let measured = smooth.as_ref().map_or_else(|| construct_generative::measure_cells(&r.outcome, &l), |s| construct_generative::measure_part(&p, &l, &r.outcome, &s.mesh));
    tell(&r, &l, &measured);
    if let Some(s) = &smooth {
        tell_smooth(s, cells);
    }
    tell_supports(&measured);
    r.bent_words(&l).iter().for_each(|w| println!("NOTE: {w}"));
    if let Some(o) = out {
        std::fs::write(&o, construct_mesh::write_stl_binary(&smooth.map_or_else(|| r.outcome.shape(), |s| s.mesh), "Construct lightest shape")).map_err(|e| e.to_string())?;
        println!("shape -> {o} (import it as a mesh to model over it)");
    }
    Ok(())
}

/// Beside whether it holds: whether it can be printed without supports.
pub fn tell_supports(measured: &[construct_generative::Measured]) {
    if measured.iter().any(|m| m.supports) {
        println!("IT NEEDS SUPPORTS in the printer: what hangs, and where, is said under Printing above");
    }
}

/// What a smooth part is, beside the cells it was made from.
pub fn tell_smooth(s: &construct_generative::Smooth, cells: f64) {
    let fuller = if s.fuller > 0.0 { format!("; made {:.2} mm fuller{}", s.fuller, if s.holds { " to keep the limits" } else { ", in vain" }) } else { String::new() };
    println!("  that is the smooth part, up to {:.2} mm from its cells, which weigh {cells:.2} g{fuller}", s.off);
    println!("  {}", s.judge.said(&s.checked));
    if let Some(f) = construct_io::generative::least_safety(s) {
        println!("  with cells half as large its safety is {f:.2}");
    }
    match Verdict::new(s.holds, s.finer_holds) {
        Verdict::CoarseOnly => println!("IT HOLDS WITH COARSE CELLS ONLY: with cells half as large the limits are not met; take a finer detail or ask for more safety"),
        Verdict::CoarseTried => println!("  it holds with these cells; finer ones would be too many and were not tried"),
        Verdict::Holds if s.finer.is_none() => println!("  it holds"),
        Verdict::Holds => println!("  it holds with both"),
        Verdict::Unknown | Verdict::No => {}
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

/// Says what came out.
pub fn tell(r: &construct_generative::Lightest, l: &Light, measured: &[construct_generative::Measured]) {
    let o = &r.outcome;
    let why = if o.why == Why::Settled { "settled" } else { "stopped at the limit; more --iterations may make it better" };
    println!("{:.2} g, {:.1}% of the room; {} cells, {} steps ({why}), {} piece{}", r.mass, o.kept * 100.0, o.density.len(), o.steps, o.pieces, if o.pieces == 1 { "" } else { "s" });
    println!("the finished shape in a stress study:");
    for c in &r.checked {
        // (in pieces it goes off for miles)
        if !c.stress.is_finite() || c.safety < 1e-3 {
            println!("  {}: it does not carry this", c.name);
            continue;
        }
        let of = if l.weighs.is_some() { String::new() } else { format!(" of {}", l.safety) };
        println!("  {}: highest stress {:.1} MPa, safety {:.2}{of}, moves up to {:.4} mm", c.name, c.stress, c.safety, c.movement);
        if let Some(h) = c.heat_alone {
            println!("    the temperature alone makes {h:.1} MPa of that");
        }
        if let (Some(f), Some(above)) = (c.frequency, l.above) {
            println!("    lowest natural frequency {f:.0} Hz, asked for {above} or more");
        }
        for (far, (_, most)) in c.still.iter().zip(&l.still) {
            println!("    the place held to {most} mm moves {far:.4} mm");
        }
    }
    if !measured.iter().any(|m| m.thinnest.is_some()) {
        println!("  thinnest member, measured to about a cell: {} mm of the {} asked for", (o.thinnest(l.member) * 100.0).round() / 100.0, l.member);
    }
    for m in measured {
        println!("  {}", m.said);
    }
    if r.too_thick > 0 {
        println!("  {} cells are in places thicker than the {} mm asked for", r.too_thick, l.thickest.unwrap_or_default());
    }
    if r.apart {
        println!("  it is in {} pieces: something is not joined; more --iterations or a thinner smallest thickness may do", o.pieces);
    }
    if r.unreached > 0 {
        println!("  {} cells of the regions that stay empty are out of the tool's reach from these sides", r.unreached);
    }
    if let Some(m) = r.missing_words() {
        println!("  {m}");
    }
    if r.cramped {
        println!("  the room is hardly thicker than a member in places, which makes it heavier: allow thinner members, or use --made sheet or cnc2d if it can have one outline");
    }
    if !r.holds {
        println!("THE LIMITS ARE NOT MET: nothing that holds was found in this room. Give it more room, a stronger material, or milder limits");
    }
}

fn read(args: &[String], scene: &Scene, doc: &Document, studies: &[StressStudy]) -> Result<(Problem, Light), String> {
    if let Some(f) = ["--optimize", "--worst", "--modes", "--buckling"].iter().find(|f| args.iter().any(|a| a == *f)) {
        return Err(format!("{f} and the search for a part are two different questions: ask one at a time"));
    }
    if let Some(f) = VALUED.iter().find(|f| args.iter().any(|a| a == *f) && opt(args, f).is_none_or(|v| v.starts_with("--"))) {
        return Err(format!("{f} needs a value after it"));
    }
    let number = |flag: &str| opt(args, flag).map(|v| v.parse::<f64>().map_err(|_| format!("{flag} needs a number, not {v}"))).transpose();
    let count = |flag: &str, or: usize| opt(args, flag).map_or(Ok(or), |v| v.parse::<usize>().map_err(|_| format!("{flag} needs a count, not {v}")));
    let bodies = |flag: &str| opt(args, flag).map_or(Ok(vec![]), |v| v.split(',').map(|b| b.trim().parse()).collect::<Result<Vec<BodyId>, _>>());
    let axis = |c: char| "xyz".find(c.to_ascii_lowercase());
    // these had other numbers: a radius, and an angle from the way up
    if let Some(f) = ["--print", "--mill", "--plate"].iter().find(|f| args.iter().any(|a| a == *f)) {
        return Err(format!("{f} is written --made today, with diameters and with angles from the bed: {MADE}"));
    }
    let made = made_of(&opt(args, "--made").ok_or_else(|| format!("--made says how the part will be made, which has to be known first: {MADE}"))?)?;
    let mut mirror = [false; 3];
    for c in opt(args, "--mirror").unwrap_or_default().chars() {
        mirror[axis(c).ok_or("--mirror names the axes across which both sides are alike, e.g. y or yz")?] = true;
    }
    let making = making(scene, &Wishes { made: made.clone(), mirror, ..Default::default() })?;
    let mut still = Vec::new();
    for (i, _) in args.iter().enumerate().filter(|(_, a)| *a == "--still") {
        let (faces, most) = args.get(i + 1).and_then(|v| v.split_once('=')).ok_or("--still is like FACE=0.1, the most it may move in mm")?;
        let body = studies[0].body;
        let faces: Vec<FaceRef> = faces.split(',').map(|n| FaceRef { body, name: n.trim().into(), hint: None }).collect();
        still.push((construct_io::faces_of(scene, body, &faces)?, most.parse().map_err(|_| format!("--still needs a distance in mm, not {most}"))?));
    }
    let weighs = match opt(args, "--strongest") {
        Some(_) if args.iter().any(|a| a == "--lightest") => return Err("--lightest and --strongest are two different questions: ask one at a time".into()),
        Some(v) => {
            let (t, share) = v.strip_suffix('%').map_or((&v[..], false), |t| (t, true));
            let n: f64 = t.trim().parse().map_err(|_| format!("--strongest needs the most it may weigh, 120 for grams or 40% of the full room, not {v}"))?;
            Some(if share { Most::Share(n / 100.0) } else { Most::Grams(n) })
        }
        None => None,
    };
    let mut l = Light {
        safety: if weighs.is_some() { 0.0 } else { number("--lightest")?.ok_or("--lightest needs a safety factor, e.g. 2")? },
        weighs,
        once: false,
        still,
        still_in: vec![],
        above: number("--above")?,
        making,
        member: match number("--member")? {
            Some(m) => m,
            // no machine sets a limit: as thin as the cells can tell
            None if made == Made::Unrestricted => 0.0,
            None => return Err("--lightest and --strongest need --member, the smallest member size in mm".into()),
        },
        thickest: number("--thickest")?,
        steps: count("--iterations", 150)?,
        threads: count("--threads", 0)?,
    };
    let mut p = construct_io::optimisation(scene, doc, studies, &bodies("--solid")?, &bodies("--empty")?)?;
    if l.member <= 0.0 {
        l.member = thinnest_for(p.cell);
    }
    if let Some(y) = number("--yield-at")? {
        if p.cases.iter().all(|c| c.heat.is_none()) {
            return Err("--yield-at is the yield stress at a study's temperature, and none of them has one".into());
        }
        p.cases.iter_mut().filter_map(|c| c.heat.as_mut()).for_each(|h| h.yield_strength = Some(y));
    }
    Ok((p, l))
}

#[cfg(test)]
mod tests {
    use super::*;
    use construct_generative::{Build, Making, Milling};
    use construct_model::command::{Command, History};
    use construct_model::*;

    #[test]
    fn options_are_read_or_refused() {
        let mut doc = Document::new("tie");
        let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "50".into(), y: "20".into(), z: "20".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
        let f = History::new().apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
        let scene = crate::engine().recompute(&doc);
        let body = BodyId(f, 0);
        let face = |n: &str| FaceRef { body, name: format!("{f}:{n}"), hint: None };
        let st = StressStudy { name: "pull".into(), body, cell: "2.5".into(), material: "Steel".into(), fixed: vec![face("-x")], sliding: vec![], loads: vec![StudyLoad::Force { faces: vec![face("+x")], force: ["100", "0", "0"].map(String::from) }], delta_t: String::new(), thermal: None, elements: Default::default(), beyond: Default::default(), event: None };
        let get = |line: &str| read(&line.split(' ').map(String::from).collect::<Vec<_>>(), &scene, &doc, std::slice::from_ref(&st));
        let (p, l) = get(&format!("--lightest 2 --member 5 --mirror yZ --made sheet:x=0.2 --still {f}:+x=0.1 --still {f}:+y,{f}:-y=0.2 --iterations 70 --above 250")).unwrap();
        assert_eq!(l.above, Some(250.0));
        assert_eq!((l.safety, l.member, l.steps), (2.0, 5.0, 70));
        assert_eq!(l.making, Making { mirror: [false, true, true], plate: Some(0), mill: Some(Milling::sides(&[(0, true)], 0.1)), ..Making::default() });
        assert_eq!(l.still.iter().map(|(p, m)| (p.len(), *m)).collect::<Vec<_>>(), [(2, 0.1), (4, 0.2)]);
        assert_eq!(p.cases.len(), 1);
        assert_eq!(get("--lightest 2 --member 4 --made print:-y=30").unwrap().1.making.print, Some(Build { axis: 1, down: true, overhang: 60.0 }));
        assert_eq!(get("--lightest 2 --member 4 --made print:z=45,60%").unwrap().1.making.across, Some(0.6));
        assert_eq!(get("--lightest 2 --made unrestricted").unwrap().1.member, 3.75);
        assert_eq!(get("--lightest 2 --member 4 --made print:z=45").unwrap().1.making.print, Some(Build { axis: 2, down: false, overhang: 45.0 }));
        let l = get("--lightest 2 --member 4 --made cnc3:+z,-x=3 --thickest 12").unwrap().1;
        assert_eq!((l.making.mill, l.thickest), (Some(Milling::sides(&[(2, true), (0, false)], 1.5)), Some(12.0)));
        assert_eq!(get("--strongest 40 --made unrestricted").unwrap().1.weighs, Some(Most::Grams(40.0)));
        assert_eq!(get("--strongest 35% --member 4 --made cnc5=6").unwrap().1.weighs, Some(Most::Share(0.35)));
        // a study's temperature is a load as well
        let warm = StressStudy { delta_t: "60".into(), ..st.clone() };
        let line: Vec<String> = "--lightest 2 --member 4 --made mould:z --yield-at 180".split(' ').map(String::from).collect();
        let p = read(&line, &scene, &doc, &[warm, st.clone()]).unwrap().0;
        assert_eq!(p.cases.iter().map(|c| c.heat.as_ref().map(|h| (h.rise.clone(), h.yield_strength))).collect::<Vec<_>>(), [Some((construct_fea::TemperatureField::Uniform(60.0), Some(180.0))), None]);
        for (line, said) in [
            ("--lightest 2 --made cnc5=6", "--member"),
            ("--lightest 2 --member 4", "--made says how"),
            ("--lightest --member 4", "--lightest needs a value"),
            ("--lightest two --made unrestricted --member 4", "needs a number"),
            ("--lightest 2 --member 4 --made unrestricted --mirror q", "--mirror names"),
            ("--lightest 2 --member 4 --plate z", "is written --made"),
            ("--lightest 2 --member 4 --print z=45", "angles from the bed"),
            ("--lightest 2 --member 4 --made print:z=steep", "lowest angle"),
            ("--lightest 2 --member 4 --made print:z", "is one of"),
            ("--lightest 2 --member 4 --made print:z=45,60", "is one of"),
            ("--lightest 2 --member 4 --made cnc4:+x=6", "is one of"),
            ("--lightest 2 --member 4 --made cnc5", "is one of"),
            ("--lightest 2 --member 4 --made any", "is one of"),
            ("--lightest 2 --member 4 --mill +z=3", "with diameters"),
            ("--lightest 2 --member 4 --made cnc3:+z=thin", "diameter of the tool"),
            ("--lightest 2 --member 4 --made cnc3:+z=0", "more than 0"),
            ("--lightest 2 --member 4 --made unrestricted --still top", "--still is like"),
            ("--lightest 2 --member 4 --made unrestricted --still nowhere=1", "not on the body"),
            ("--lightest 2 --member 4 --made unrestricted --iterations -3", "needs a count"),
            ("--lightest 2 --member 4 --optimize 0.3", "one at a time"),
            ("--lightest 2 --strongest 40 --made unrestricted --member 4", "one at a time"),
            ("--strongest heavy --made unrestricted --member 4", "40% of the full room"),
            ("--strongest 40 --made mould:x", "--member"),
            ("--lightest 2 --member 4 --made unrestricted --yield-at 180", "none of them has one"),
        ] {
            let e = get(line).err().unwrap_or_else(|| panic!("{line} was taken"));
            assert!(e.contains(said), "{line}: {e}");
        }
    }
}
