//! From the studies in a design that make a shape to what construct-generative works out.

use construct_fea::Patch;
use construct_generative::{Progress, Why, Build, Clear, Heat, Join, JoinCase, Joined, Light, Lightest, Smooth, Smoothing, Solid, Making, Milling, Most, Place, Push, Room, Spot};
use construct_mesh::TriMesh;
use construct_model::command::Command;
use construct_model::engine::{Scene, SceneBody, SceneBodyKind};
use construct_model::generative::{AreaShape, CaseFigures, CellShape, JoinArea, JoinOutcome, JoinPoint, JoinRoom, JoinSpot, JoinStudy, Made, Pad, Smoothed, Way, Wishes};
use construct_model::{BodyId, BodyOp, Document, FaceRef, FeatureId, FeatureKind, OriginPlane, PlaneRef, PrimitiveKind};
use construct_params::Dim;
use glam::DVec3;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

/// Numbers of the expressions in a study, with what they are for in the words of a failure.
pub(crate) struct Numbers<'a>(pub(crate) &'a Scene);

impl Numbers<'_> {
    pub(crate) fn of(&self, what: &str, t: &str, d: Dim) -> Result<f64, String> {
        if t.trim().is_empty() {
            return Err(format!("{what} is not given"));
        }
        let v = self.0.params.eval_field(t, d).map_err(|e| format!("{what}: {e}"))?;
        if v.is_finite() { Ok(v) } else { Err(format!("{what} is no finite number")) }
    }
    pub(crate) fn maybe(&self, what: &str, t: &str, d: Dim) -> Result<Option<f64>, String> {
        if t.trim().is_empty() { Ok(None) } else { self.of(what, t, d).map(Some) }
    }
    pub(crate) fn three(&self, what: &str, t: &[String; 3], d: Dim) -> Result<DVec3, String> {
        let one = |i: usize| if t[i].trim().is_empty() { Ok(0.0) } else { self.of(&format!("{what} along {}", ["x", "y", "z"][i]), &t[i], d) };
        Ok(DVec3::new(one(0)?, one(1)?, one(2)?))
    }
}

/// Wishes with their numbers worked out; movement limits are left to the caller, who knows where.
pub struct Wished {
    pub light: Light,
    pub moves: Option<f64>,
}

/// The thinnest that cells of this size can tell (mm), which is the only limit where no machine sets one.
pub fn thinnest_for(cell: f64) -> f64 {
    1.5 * cell
}

/// The yield stress at a temperature (MPa), if one is given.
pub fn yields(scene: &Scene, t: &str) -> Result<Option<f64>, String> {
    Numbers(scene).maybe("the yield stress when it is warm", t, Dim::NONE)
}

/// The ways of making as they are written on a command line.
pub const MADE: &str = "cnc2d:+z=6 (one outline from one side, tool 6 mm across), cnc3:+z,-z=6 (from these sides), cnc4:x=6 (round x), cnc5=6 (from any side), print:+z=45 (up is +z, no wall lower than 45 degrees from the bed) or print:+z=45,60% (60 % as strong across its layers), sheet:z=0.2 (through z, a cut 0.2 mm wide), mould:z (two halves that open along z), unrestricted";

/// Reads such a way of making.
pub fn made_of(t: &str) -> Result<Made, String> {
    let wrong = || format!("{t}: how it is made is one of {MADE}");
    let (kind, rest) = t.split_at(t.find([':', '=']).unwrap_or(t.len()));
    let (of, size) = rest.split_once('=').map_or((rest, ""), |(a, b)| (a, b.trim()));
    let of = of.trim_start_matches(':');
    let axis = |t: &str| match t.trim() { "x" => Some(0u8), "y" => Some(1), "z" => Some(2), _ => None };
    let way = |t: &str| { let t = t.trim(); Some(Way { axis: axis(t.trim_start_matches(['+', '-']))?, up: !t.starts_with('-') }) };
    let some = |t: &str| if t.is_empty() { Err(wrong()) } else { Ok(t.to_string()) };
    Ok(match kind.trim() {
        "unrestricted" if rest.is_empty() => Made::Unrestricted,
        "mould" if size.is_empty() => Made::Mould { axis: axis(of).ok_or_else(wrong)? },
        "cnc2d" => Made::Flat { from: way(of).ok_or_else(wrong)?, tool: some(size)? },
        "cnc3" => Made::Milled { from: of.split(',').map(way).collect::<Option<Vec<_>>>().ok_or_else(wrong)?, tool: some(size)? },
        "cnc4" => Made::Turned { axis: axis(of).ok_or_else(wrong)?, tool: some(size)? },
        "cnc5" if of.is_empty() => Made::AnySide { tool: some(size)? },
        "sheet" => Made::Sheet { axis: axis(of).ok_or_else(wrong)?, cut: some(size)? },
        "print" => {
            let (lowest, across) = size.split_once(',').unwrap_or((size, ""));
            let across = across.trim();
            if !across.is_empty() && !across.ends_with('%') {
                return Err(wrong());
            }
            // a bare number is in degrees
            let lowest = some(lowest.trim())?;
            let lowest = if lowest.parse::<f64>().is_ok() { format!("{lowest} deg") } else { lowest };
            Made::Printed { up: way(of).ok_or_else(wrong)?, lowest, across: across.trim_end_matches('%').trim().into() }
        }
        _ => return Err(wrong()),
    })
}

/// What a way of making asks of the shape, in numbers.
pub fn making(scene: &Scene, w: &Wishes) -> Result<Making, String> {
    process(&Numbers(scene), w)
}

/// What a way of making asks of the shape. An old design's milling without a tool and its plate without a cut are taken as
/// they were; whether all that is asked for today is there says [`Made::missing`].
fn process(n: &Numbers, w: &Wishes) -> Result<Making, String> {
    let mut making = Making { mirror: w.mirror, ..Making::default() };
    let side = |w: &Way| (w.axis as usize, w.up);
    let half = |what: &str, t: &str| -> Result<f64, String> {
        match n.maybe(what, t, Dim::LENGTH)? {
            Some(d) if d <= 0.0 => Err(format!("{what} has to be more than 0")),
            d => Ok(d.unwrap_or(0.0) / 2.0),
        }
    };
    match &w.made {
        Made::Unset => return Err(w.made.missing().unwrap_or_default().into()),
        Made::Unrestricted => {}
        Made::Printed { up, lowest, across } => {
            let lowest = n.of("the lowest angle from the bed", lowest, Dim::ANGLE)?.to_degrees();
            making.print = Some(Build { axis: up.axis as usize, down: !up.up, overhang: ((90.0 - lowest) * 1e9).round() / 1e9 });
            making.across = n.maybe("the strength across the layers", across, Dim::NONE)?.map(|s| s / 100.0);
        }
        Made::Flat { from, tool } => {
            making.plate = Some(from.axis as usize);
            making.mill = Some(Milling::sides(&[side(from)], half("the diameter of the tool", tool)?));
        }
        Made::Milled { from, tool } => making.mill = Some(Milling::sides(&from.iter().map(side).collect::<Vec<_>>(), half("the diameter of the tool", tool)?)),
        Made::Turned { axis, tool } => making.mill = Some(Milling { from: construct_generative::round(*axis as usize), radius: half("the diameter of the tool", tool)? }),
        Made::AnySide { tool } => making.mill = Some(Milling { from: construct_generative::all_round(), radius: half("the diameter of the tool", tool)? }),
        Made::Sheet { axis, cut } => {
            making.plate = Some(*axis as usize);
            if !cut.trim().is_empty() {
                making.mill = Some(Milling::sides(&[(*axis as usize, true)], half("the width of the cut", cut)?));
            }
        }
        Made::Mould { axis } => making.mill = Some(Milling::sides(&[(*axis as usize, true), (*axis as usize, false)], 0.0)),
    }
    Ok(making)
}

/// The same as version 0.1.0 wrote it for its stamps, where nothing is in it that came later.
fn old_words(m: &Making) -> Option<String> {
    let mill = match &m.mill {
        None => "None".to_string(),
        Some(t) => {
            let sides: Option<Vec<(usize, bool)>> = t.from.iter().map(|d| { let a = (0..3).find(|a| d[*a] != 0)?; (d.iter().map(|v| v.abs()).sum::<i64>() == 1).then_some((a, d[a] > 0)) }).collect();
            format!("Some(Milling {{ sides: {:?}, radius: {:?} }})", sides?, t.radius)
        }
    };
    // (its angles had been to radians and back)
    let print = m.print.map(|b| Build { overhang: b.overhang.to_radians().to_degrees(), ..b });
    (m.across.is_none() && !(m.plate.is_some() && m.mill.is_some())).then(|| format!("Making {{ mirror: {:?}, plate: {:?}, print: {:?}, mill: {mill} }}", m.mirror, m.plate, print))
}

/// Works out the numbers of some wishes.
pub fn wishes(scene: &Scene, w: &Wishes) -> Result<Wished, String> {
    let n = Numbers(scene);
    let making = process(&n, w)?;
    // without any machine the part is as thin as the cells can tell: 0 stands for that until they are known
    let member = if w.made == Made::Unrestricted { n.maybe("the smallest thickness", &w.member, Dim::LENGTH)?.unwrap_or(0.0) } else { n.of("the smallest thickness", &w.member, Dim::LENGTH)? };
    let weighs = match (n.maybe("the most it may weigh", &w.weighs, Dim::NONE)?, n.maybe("the share of the room", &w.fills, Dim::NONE)?) {
        (Some(_), Some(_)) => return Err("the most it may weigh is given twice: in grams and as a share of the room".into()),
        (Some(g), None) => Some(Most::Grams(g)),
        (None, Some(s)) => Some(Most::Share(s / 100.0)),
        (None, None) => None,
    };
    let light = Light {
        weighs,
        once: false,
        safety: if weighs.is_some() { 0.0 } else { n.of("the safety factor", &w.safety, Dim::NONE)? },
        still: vec![],
        still_in: vec![],
        above: n.maybe("the lowest natural frequency", &w.above, Dim::NONE)?,
        making,
        member,
        thickest: n.maybe("the largest thickness", &w.thickest, Dim::LENGTH)?,
        steps: w.steps.max(1) as usize,
        threads: 0,
    };
    Ok(Wished { light, moves: n.maybe("the movement allowed", &w.moves, Dim::LENGTH)? })
}

fn body<'a>(scene: &'a Scene, id: BodyId, what: &str) -> Result<&'a SceneBody, String> {
    scene.body(id).ok_or_else(|| format!("{what}: its body {id} is not in the design any more; choose another"))
}

fn mesh(b: &SceneBody) -> TriMesh {
    TriMesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone() }
}

fn faces(scene: &Scene, f: &[FaceRef], what: &str) -> Result<Patch, String> {
    let mut out = Vec::new();
    for f in f {
        body(scene, f.body, what)?;
        out.extend(crate::faces_of(scene, f.body, std::slice::from_ref(f)).map_err(|e| format!("{what}: {e}; choose it again"))?);
    }
    Ok(out)
}

/// The middle of the box round some triangles: of a round face it is on the axis.
fn middle(p: &Patch) -> DVec3 {
    let (lo, hi) = p.iter().flatten().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), q| (a.min(*q), b.max(*q)));
    (lo + hi) / 2.0
}

/// A study that joins places, ready to be worked out: the join itself, and how it is to be done.
pub fn join_study(scene: &Scene, doc: &Document, s: &JoinStudy) -> Result<(Join, Joined, Light), String> {
    let (j, mut wished) = read(scene, doc, s)?;
    let joined = construct_generative::join(&j)?;
    if let Some(most) = wished.moves {
        // the solid regions of the problem are its places, in their order
        let mut pushed: Vec<usize> = j.cases.iter().flat_map(|c| c.pushes.iter().map(|p| p.0)).collect();
        pushed.sort_unstable();
        pushed.dedup();
        wished.light.still_in = pushed.iter().map(|i| (joined.problem.solid[*i].clone(), most)).collect();
    }
    Ok((j, joined, wished.light))
}

/// Loads for a join of which nobody says what it has to carry: every place is held in turn, and all others are pushed along x, y
/// and z and turned about them. All pushes are alike, and every turn is one such push at half the size of the whole. How
/// large they are does not matter to a part that is to be as strong as can be for its weight; they are so small that it holds.
fn made_up(places: &[Place], member: f64) -> Vec<JoinCase> {
    let push = 1e-3 * member.max(1.0).powi(2);
    let (lo, hi) = places.iter().flat_map(|p| construct_generative::extent_of(&p.spot)).fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), q| (a.min(q), b.max(q)));
    let arm = 0.5 * (hi - lo).length();
    let mut out = Vec::new();
    for (held, h) in places.iter().enumerate() {
        for (a, axis) in DVec3::AXES.into_iter().enumerate() {
            for turned in [false, true] {
                let (force, moment) = if turned { (DVec3::ZERO, axis * push * arm) } else { (axis * push, DVec3::ZERO) };
                let pushes = (0..places.len()).filter(|i| *i != held).map(|i| (i, Push::Force { force, at: None, moment })).collect();
                out.push(JoinCase { name: format!("{} held, {} {}", h.name, if turned { "turned about" } else { "pushed along" }, ["x", "y", "z"][a]), held: vec![(held, construct_fea::HOLD_ALL)], pushes, gravity: None, heat: None });
            }
        }
    }
    out
}

/// The shape of an area to keep out of, as the search and the view take it. A round one is a little larger than it is said
/// to be, by about a thousandth at most, so that nothing is within it anywhere.
pub fn area(scene: &Scene, a: &JoinArea) -> Result<TriMesh, String> {
    const ROUND: usize = 96;
    let n = Numbers(scene);
    let what = if a.name.trim().is_empty() { "an area" } else { a.name.trim() };
    let at = n.three(&format!("{what}: its middle"), &a.at, Dim::LENGTH)?;
    let long = |of: &str, t: &str| match n.of(&format!("{what}: its {of}"), t, Dim::LENGTH)? {
        v if v > 0.0 && v.is_finite() => Ok(v),
        _ => Err(format!("{what}: its {of} has to be more than 0")),
    };
    // rings of a radius and a height from the bottom up, turned round z; the first and the last are points
    let turned = |rings: &[(f64, f64)], axis: u8| {
        let mut m = TriMesh::default();
        let mut put = |p: DVec3| m.positions.push((at + match axis % 3 { 0 => DVec3::new(p.z, p.x, p.y), 1 => DVec3::new(p.y, p.z, p.x), _ => p }).as_vec3().to_array());
        for (r, z) in rings {
            for i in 0..ROUND {
                let (s, c) = (std::f64::consts::TAU * i as f64 / ROUND as f64).sin_cos();
                put(DVec3::new(r * c, r * s, *z));
            }
        }
        put(DVec3::Z * rings[0].1);
        put(DVec3::Z * rings[rings.len() - 1].1);
        let (last, ends) = ((rings.len() - 1) * ROUND, (rings.len() * ROUND) as u32);
        for i in 0..ROUND {
            let j = (i + 1) % ROUND;
            for k in 0..rings.len() - 1 {
                let [a, b, c, d] = [k * ROUND + i, k * ROUND + j, (k + 1) * ROUND + j, (k + 1) * ROUND + i].map(|v| v as u32);
                m.indices.extend([a, b, c, a, c, d]);
            }
            m.indices.extend([ends, j as u32, i as u32, ends + 1, (last + i) as u32, (last + j) as u32]);
        }
        m
    };
    let out = 1.0 / (std::f64::consts::PI / ROUND as f64).cos();
    Ok(match &a.shape {
        AreaShape::Box { size } => {
            let h = DVec3::new(long("size along x", &size[0])?, long("size along y", &size[1])?, long("size along z", &size[2])?) / 2.0;
            let p = |i: usize| (at + DVec3::from_array([0, 1, 2].map(|k| if i >> k & 1 == 0 { -h[k] } else { h[k] }))).as_vec3().to_array();
            TriMesh { positions: (0..8).map(p).collect(), indices: vec![0, 2, 3, 0, 3, 1, 4, 5, 7, 4, 7, 6, 0, 1, 5, 0, 5, 4, 2, 6, 7, 2, 7, 3, 0, 4, 6, 0, 6, 2, 1, 3, 7, 1, 7, 5] }
        }
        AreaShape::Cylinder { axis, radius, length } => {
            let (r, h) = (long("radius", radius)? * out, long("length", length)? / 2.0);
            turned(&[(r, -h), (r, h)], *axis)
        }
        AreaShape::Ball { radius } => {
            // rings from pole to pole, a whole step from them; the caps end in points
            let r = long("radius", radius)? * out * out;
            let rings: Vec<(f64, f64)> = (1..ROUND / 2).map(|k| { let (s, c) = (std::f64::consts::PI * k as f64 / (ROUND / 2) as f64).sin_cos(); (r * s, -r * c) }).collect();
            let mut m = turned(&rings, 2);
            let n = m.positions.len();
            for (i, z) in [(n - 2, -r), (n - 1, r)] {
                m.positions[i] = (at + DVec3::Z * z).as_vec3().to_array();
            }
            m
        }
    })
}

/// The same before anything is made of it: what it says, in numbers and meshes.
fn read(scene: &Scene, doc: &Document, s: &JoinStudy) -> Result<(Join, Wished), String> {
    let n = Numbers(scene);
    let mut wished = wishes(scene, &s.wishes)?;
    let mut places = Vec::new();
    for p in &s.places {
        let what = if p.name.trim().is_empty() { "a place" } else { p.name.as_str() };
        let spot = match &p.spot {
            JoinSpot::Body(id) => Spot::Body(mesh(body(scene, *id, what)?)),
            JoinSpot::Faces(f) => Spot::Faces(faces(scene, f, what)?),
            JoinSpot::Point { at, pad } => {
                let at = match at {
                    JoinPoint::At(t) => n.three(&format!("{what}: where it is"), t, Dim::LENGTH)?,
                    JoinPoint::Point(f) => *scene.points.get(f).ok_or_else(|| format!("{what}: its point {f} is not in the design any more; choose another"))?,
                    JoinPoint::Face(f) => middle(&faces(scene, std::slice::from_ref(f), what)?),
                };
                let len = |of: &str, t: &str| n.of(&format!("{what}: the pad's {of}"), t, Dim::LENGTH);
                match pad {
                    Pad::Ball { radius } => Spot::Ball { at, radius: len("radius", radius)? },
                    Pad::Disc { axis, radius, thickness, hole } => Spot::Disc { at, axis: DVec3::AXES[*axis as usize % 3], radius: len("radius", radius)?, thick: len("thickness", thickness)?, hole: n.maybe("the hole", hole, Dim::LENGTH)?.unwrap_or(0.0) },
                }
            }
        };
        places.push(Place { name: what.into(), spot });
    }
    let mut cases = if s.unloaded { made_up(&places, wished.light.member) } else { vec![] };
    wished.light.once = s.unloaded;
    for (i, c) in s.cases.iter().enumerate().filter(|_| !s.unloaded) {
        let name = if c.name.trim().is_empty() { format!("load case {}", i + 1) } else { c.name.clone() };
        let (mut held, mut pushes) = (Vec::new(), Vec::new());
        for a in &c.acts {
            let what = s.places.get(a.place).map_or("a place", |p| p.name.as_str());
            if a.hold != [false; 3] {
                held.push((a.place, (0..3).map(|k| (a.hold[k] as u8) << k).sum()));
            }
            if a.force.is_some() || a.moment.is_some() {
                let part = |of: &str, t: &Option<[String; 3]>, d: Dim| t.as_ref().map(|t| n.three(&format!("{what}: the {of}"), t, d)).transpose();
                pushes.push((a.place, Push::Force { force: part("force", &a.force, Dim::NONE)?.unwrap_or(DVec3::ZERO), at: part("force's point", &a.at, Dim::LENGTH)?, moment: part("moment", &a.moment, Dim::NONE)?.unwrap_or(DVec3::ZERO) }));
            }
            if let Some(p) = n.maybe(&format!("{what}: the pressure"), &a.pressure, Dim::NONE)? {
                pushes.push((a.place, Push::Pressure(p)));
            }
        }
        // m/s² there, mm/s² here
        let gravity = c.gravity.as_ref().map(|g| n.three("the weight", g, Dim::NONE)).transpose()?.map(|g| g * 1000.0);
        let yield_strength = n.maybe("the yield stress when it is warm", &c.yields, Dim::NONE)?;
        let heat = n.maybe("how much warmer it is", &c.rise, Dim::NONE)?.filter(|t| *t != 0.0).map(|t| Heat { rise: construct_fea::TemperatureField::Uniform(t), yield_strength });
        cases.push(JoinCase { name, held, pushes, gravity, heat });
    }
    // what a place lies against is in the way as well
    let mut clear: Vec<Clear> = Vec::new();
    for c in &s.clear {
        let b = body(scene, c.body, "a body to stay clear of")?;
        clear.push(Clear { name: b.name.clone(), body: mesh(b), distance: n.maybe("the distance to stay clear", &c.distance, Dim::LENGTH)?.unwrap_or(0.0) });
    }
    for a in &s.areas {
        clear.push(Clear { name: if a.name.trim().is_empty() { "an area to keep out of".into() } else { a.name.clone() }, body: area(scene, a)?, distance: 0.0 });
    }
    // by their ids: two bodies can have one name
    let mut known: Vec<BodyId> = s.clear.iter().map(|c| c.body).collect();
    for f in s.places.iter().flat_map(|p| if let JoinSpot::Faces(f) = &p.spot { &f[..] } else { &[] }) {
        if !known.contains(&f.body) {
            known.push(f.body);
            let b = body(scene, f.body, "a place")?;
            clear.push(Clear { name: b.name.clone(), body: mesh(b), distance: 0.0 });
        }
    }
    let mut member = wished.light.member;
    let (lo, hi) = places.iter().flat_map(|p| construct_generative::extent_of(&p.spot)).fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), q| (a.min(q), b.max(q)));
    let long = (hi - lo).max_element();
    let room = match &s.room {
        JoinRoom::Round(m) => Room::Round(n.maybe("the margin of the room", m, Dim::LENGTH)?.unwrap_or(member.max(0.1 * long))),
        JoinRoom::Body(id) => Room::Body(mesh(body(scene, *id, "the room")?)),
    };
    let size = match &room {
        Room::Round(m) => hi - lo + 2.0 * *m,
        Room::Body(b) => { let e = construct_generative::extent_of(&Spot::Body(b.clone())); e[1] - e[0] }
    };
    // cells for a room of some ten thousand, as far as the thickness allows them so large
    let cell = match n.maybe("the cell size", &s.cell, Dim::LENGTH)? {
        Some(c) => c,
        None if member <= 0.0 => (size.x * size.y * size.z / 40_000.0).cbrt(),
        None => (size.x * size.y * size.z / 40_000.0).cbrt().clamp(member / 4.0, member / 1.5),
    };
    if member <= 0.0 {
        member = thinnest_for(cell);
        wished.light.member = member;
    }
    let own = places.iter().enumerate().find_map(|(i, _)| if let JoinSpot::Body(b) = &s.places[i].spot { Some(*b) } else { None });
    let material = crate::fea_material(doc, own.unwrap_or(BodyId(construct_model::FeatureId(0), 0)), if s.material.is_empty() && own.is_none() { "Steel" } else { &s.material })?;
    Ok((Join { places, cases, clear, room, material, cell, member, along: s.places_too && matches!(s.wishes.made, Made::Printed { .. }) }, wished))
}

/// Something that stands for all a study is worked out from, the same in every run and version of the
/// program that reads it alike.
pub fn stamp(scene: &Scene, doc: &Document, s: &JoinStudy) -> Result<String, String> {
    let (j, w) = read(scene, doc, s)?;
    // FNV-1a, 64 bit
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    // what came later is left out where it is not used: the stamps in older files stay what they are
    let all = format!("{j:?}{:?}{:?}", w.light, w.moves).replace(", heat: None", "").replace(", weighs: None", "").replace(", along: false", "").replace(", once: false", "");
    let made = format!("{:?}", w.light.making);
    let all = old_words(&w.light.making).map_or(all.clone(), |old| all.replace(&made, &old));
    for b in all.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    Ok(format!("{h:016x}"))
}

/// The stamp a kept outcome would have if it were worked out now; none when its study is gone or
/// cannot be worked out any more.
pub fn stamp_now(scene: &Scene, doc: &Document, o: &JoinOutcome) -> Option<String> {
    let s = doc.joins.iter().find(|j| j.name == o.study)?;
    stamp(scene, doc, &JoinStudy { material: o.material.clone(), wishes: o.wishes.clone(), tries: Default::default(), ..s.clone() }).ok()
}

fn figures(j: &Join, checked: &[construct_generative::Checked]) -> Vec<CaseFigures> {
    let rise = |c: &JoinCase| match c.heat.as_ref()?.rise { construct_fea::TemperatureField::Uniform(t) => Some(t), _ => None };
    let there = |v: f64| v.is_finite().then_some(v);
    checked.iter().zip(&j.cases).map(|(c, of)| CaseFigures { rise: rise(of), heat_alone: c.heat_alone,  name: c.name.clone(), stress: there(c.stress), safety: there(c.stress).and(there(c.safety)), movement: there(c.stress).and(there(c.movement)), frequency: c.frequency }).collect()
}

/// The least safety of a smooth part by the study with cells half as large.
pub fn least_safety(s: &Smooth) -> Option<f64> {
    s.finer.as_ref()?.iter().map(|c| c.safety).reduce(f64::min)
}

/// Whether the figures of a smooth part are from a study that follows its surface.
fn on_surface(s: &Smooth) -> bool {
    s.judge.on_surface()
}

/// How often a design goes on that comes out a little too weak when it is made smooth.
const STRONGER: usize = 3;
/// So many times the safety asked for is more than has to be.
const SPARE: f64 = 1.15;
/// What is aimed at above it.
const MARGIN: f64 = 1.05;

/// The smooth part of a join, with figures of its own, see [`smooth_or_stronger`].
pub fn smooth_if(j: &Join, q: &Joined, l: &Light, r: &mut Lightest, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Result<Option<Smooth>, String> {
    smooth_or_stronger(&q.problem, l, r, &|r| {
        // as it will be read from the file, so that the shape made from that is the one looked at here
        let a = &r.outcome;
        let field = CellShape::new(a.origin.to_array(), a.cell, a.dims, &q.new_cells(a)).with_field(&a.field).field().ok_or("its shape cannot be kept")?;
        r.outcome.field = field;
        construct_generative::smooth(j, q, l, &r.outcome, stop)
    }, stop, on)
}

/// The same for a part that material was taken from.
pub fn smooth_part_if(p: &construct_generative::Problem, l: &Light, r: &mut Lightest, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Result<Option<Smooth>, String> {
    smooth_or_stronger(p, l, r, &|r| construct_generative::smooth_part(p, l, &r.outcome, stop), stop, on)
}

/// Makes a design smooth; none where the cells keep the limits and it would not, or where there is no part that carries. An
/// error only when stopped.
///
/// Smooth it can lack a few percent of strength in a place where it cannot get thicker. To make all of it fuller for that takes
/// far more than a design that is as much stronger, so the search goes on for one, and `r` is that design then.
#[allow(clippy::type_complexity)]
fn smooth_or_stronger(p: &construct_generative::Problem, l: &Light, r: &mut Lightest, make: &dyn Fn(&mut Lightest) -> Result<Smooth, String>, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Result<Option<Smooth>, String> {
    let mut best: Option<(Lightest, Smooth)> = None;
    let mut asks = l.safety;
    for n in 0..=STRONGER {
        if r.checked.iter().any(|c| !c.stress.is_finite()) {
            break;
        }
        let mut s = match make(r) {
            Err(e) if e == construct_fea::STOPPED => return Err(e),
            Err(_) => break,
            Ok(s) => s,
        };
        // (what is missing in the cells is missing in the smooth part as well)
        if r.too_much_missing() {
            (s.holds, s.finer_holds) = (false, s.finer_holds.map(|_| false));
        }
        let surface = on_surface(&s);
        let again = s.short.filter(|short| n < STRONGER && l.weighs.is_none() && *short > if on_surface(&s) { 0.5 } else { 0.7 } * l.safety);
        // where the study on the surface finds far more strength than was asked for, a lighter one will do
        let spare = (on_surface(&s) && s.holds && n < STRONGER && l.weighs.is_none()).then(|| s.checked.iter().map(|c| c.safety).fold(f64::INFINITY, f64::min)).filter(|f| *f > SPARE * l.safety && f.is_finite());
        // of those that hold the lightest, of the others the one that misses by least
        let worth = |s: &Smooth| if s.holds { (true, -s.mass) } else { (false, s.checked.iter().map(|c| c.safety).fold(f64::INFINITY, f64::min)) };
        if best.as_ref().is_none_or(|b| worth(&s) > worth(&b.1)) {
            best = Some((r.clone(), s));
        }
        let Some(has) = again.or(spare) else { break };
        // (what a study on the surface finds goes up and down by some percent from one shape to the next)
        asks *= (l.safety / has * if surface { MARGIN } else { 1.01 }).clamp(0.77, 1.3);
        match construct_generative::onward(p, &Light { safety: asks, ..l.clone() }, r, stop, on) {
            Ok(mut next) if next.holds => {
                next.only_all_there();
                *r = next;
            }
            Err(e) if e == construct_fea::STOPPED => return Err(e),
            _ => break,
        }
    }
    Ok(best.and_then(|(found, s)| {
        *r = found;
        as_cells_say(s, r)
    }))
}

/// What only the cells were asked for the smooth part has from them: one piece, nothing too thick, and
/// every pocket in reach.
fn as_cells_say(mut s: Smooth, r: &Lightest) -> Option<Smooth> {
    let fit = r.too_thick == 0 && r.unreached == 0 && !r.apart;
    s.holds &= fit;
    s.finer_holds = s.finer_holds.map(|h| h && fit);
    // (the cells do not say more than a study on the surface)
    (s.holds || !r.holds || on_surface(&s)).then_some(s)
}

/// Whether a study says how the part is made, with all numbers that takes. An outcome of an older version can be looked at
/// without them, but nothing new is worked out.
pub fn ready(s: &JoinStudy) -> Result<(), String> {
    if s.unloaded && s.wishes.fills.trim().is_empty() {
        return Err(format!("{}: say how much of its room the part may fill, as no loads are given", s.name));
    }
    if s.unloaded && !(s.wishes.moves.trim().is_empty() && s.wishes.above.trim().is_empty()) {
        return Err(format!("{}: without loads nobody knows how far it moves or how fast it swings: leave those limits out", s.name));
    }
    s.wishes.made.missing().map_or(Ok(()), |m| Err(format!("{}: {m}", s.name)))
}

/// Works out one variant of a study, see [`JoinStudy::variants`]. What goes wrong is told in the
/// outcome; only a stop gives none.
pub fn work_out(scene: &Scene, doc: &Document, s: &JoinStudy, threads: usize, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Option<JoinOutcome> {
    let from = Instant::now();
    let mut o = JoinOutcome { study: s.name.clone(), material: s.material.clone(), wishes: s.wishes.clone(), unloaded: s.unloaded, ..Default::default() };
    let r = ready(s).and_then(|()| stamp(scene, doc, s)).and_then(|t| {
        o.stamp = t;
        let (j, q, light) = join_study(scene, doc, s)?;
        let light = Light { threads, ..light };
        let mut r = construct_generative::lightest(&q.problem, &light, stop, on)?;
        let smooth = smooth_if(&j, &q, &light, &mut r, stop, on)?;
        let a = &r.outcome;
        let shape = CellShape::new(a.origin.to_array(), a.cell, a.dims, &q.new_cells(a)).with_field(&a.field);
        let measured = match &smooth {
            Some(m) => construct_generative::measure(&j, &q, &light, &r.outcome, &m.mesh),
            None => construct_generative::measure_cells(&r.outcome, &light),
        };
        Ok((j, r, shape, smooth, measured))
    });
    o.seconds = from.elapsed().as_secs_f64();
    match r {
        Err(e) if e == construct_fea::STOPPED => return None,
        Err(e) => o.failed = e,
        Ok((j, r, shape, smooth, measured)) => {
            o.process_off = measured.iter().any(|m| !m.keeps);
            o.supports = measured.iter().any(|m| m.supports);
            o.smoothing = 3;
            let thin = measured.iter().find_map(|m| m.thinnest);
            o.process = measured.into_iter().map(|m| m.said).collect();
            let a = &r.outcome;
            (o.holds, o.settled, o.steps, o.pieces) = (r.holds, a.why == Why::Settled, a.steps, a.pieces);
            o.volume = a.solid.iter().filter(|s| **s).count() as f64 * a.cell.powi(3);
            o.mass = o.volume * j.material.density / 1000.0;
            // of the finished surface; of the cells where there is none
            o.thinnest = thin.unwrap_or_else(|| a.thinnest(j.member));
            o.hanging = construct_generative::unheld(&a.solid, a.dims, 2, 1, 45.0).len();
            // of made-up loads no figure is told
            o.cases = if s.unloaded { vec![] } else { figures(&j, &r.checked) };
            o.shape = Some(shape);
            if let Some(m) = smooth {
                (o.mass, o.volume, o.holds) = (m.mass, m.volume, m.holds);
                if !s.unloaded {
                    o.cases = figures(&j, &m.checked);
                }
                o.smooth = Some(Smoothed { fuller: m.fuller, thicker: m.thicker.iter().map(|t| [t.at.x, t.at.y, t.at.z, t.by]).collect(), off: m.off, finer: least_safety(&m).filter(|_| !s.unloaded), finer_holds: m.finer_holds.filter(|_| !s.unloaded), judge: if s.unloaded { String::new() } else { m.judge.said(&m.checked) } });
            }
        }
    }
    Some(o)
}

/// Seconds a run takes for each step, by doing three of them. The steps get slower as the part gets
/// thin, so all of them take longer than this says.
pub fn time_a_step(scene: &Scene, doc: &Document, s: &JoinStudy, threads: usize, stop: &AtomicBool) -> Result<f64, String> {
    ready(s)?;
    let (_, q, light) = join_study(scene, doc, s)?;
    let mut at = Vec::new();
    // it ends as stopped, or with a shape if there were no more steps to do
    let r = construct_generative::lightest(&q.problem, &Light { threads, ..light }, stop, &mut |_| {
        at.push(Instant::now());
        at.len() < 4
    });
    match (r, &at[..]) {
        (_, [first, .., last]) => Ok((*last - *first).as_secs_f64() / (at.len() - 1) as f64),
        (Err(e), _) => Err(e),
        _ => Err("it has too few steps to time".into()),
    }
}

/// The new part of an outcome as a mesh: the smooth one it has the figures of, which takes the study
/// it was made for as it was then.
pub fn outcome_mesh(scene: &Scene, doc: &Document, o: &JoinOutcome) -> Result<TriMesh, String> {
    let Some(how) = &o.smooth else { return outcome_cells(o).ok_or_else(|| "its shape cannot be read".into()) };
    let (_, j, q, light, found) = again(scene, doc, o)?;
    construct_generative::smooth_mesh(&j, &q, &light, &found, how.fuller, &how.thicker.iter().map(|t| construct_generative::Thicker { at: DVec3::new(t[0], t[1], t[2]), by: t[3] }).collect::<Vec<_>>(), match o.smoothing { 0 => Smoothing::First, 1 => Smoothing::Ridged, 2 => Smoothing::Clean, _ => Smoothing::Even })
}

/// What an outcome of an older version has to say, and whether it must not be used as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Older {
    pub said: String,
    pub useless: bool,
}

/// Up to version 0.1.0.245 a print's search lost cells of its places that hang in the air. How much of a pad is missing is counted
/// in the cells that were kept; of bodies no cells are kept. A smooth part has its pads and bodies whole all the same, and its
/// figures are of that; one that is left in cells has not, and the figures are of what is left.
pub fn older(scene: &Scene, doc: &Document, o: &JoinOutcome) -> Option<Older> {
    if o.smoothing != 0 || !o.failed.is_empty() || !matches!(o.wishes.made, Made::Printed { .. }) {
        return None;
    }
    let lost = again(scene, doc, o).ok().map(|(_, j, q, _, found)| {
        let own = j.places.iter().zip(&q.places).zip(&q.bodies).filter(|p| !*p.1);
        own.map(|((p, cells), _)| (p.name.clone(), cells.iter().filter(|c| **c).count(), cells.iter().zip(&found.solid).filter(|c| *c.0 && !*c.1).count())).filter(|p| p.2 > 0).map(|(n, all, gone)| format!("{:.0} % of {n}", 100.0 * gone as f64 / all as f64)).collect::<Vec<_>>()
    });
    let which = lost.as_ref().filter(|l| !l.is_empty()).map(|l| l.join(", "));
    Some(match (&o.smooth, which) {
        (Some(_), Some(w)) => Older { said: format!("Worked out with an older version, whose search went by a print that lacked {w}. The finished part has all of it, and its figures are of that part. Worked out again it may get lighter."), useless: false },
        (Some(_), None) => return None,
        (None, Some(w)) => Older { said: format!("Worked out with an older version: {w} hangs in the air and is MISSING from this shape, and its figures are of what is left. Work it out again before you use it."), useless: true },
        (None, None) => Older { said: "Worked out with an older version, which could lose parts of places that hang in the air, and then its figures are not those of your part. Work it out again before you use it.".into(), useless: true },
    })
}

/// The stress in an outcome's new part `m`, see [`construct_generative::stress_of`].
pub fn outcome_stress(scene: &Scene, doc: &Document, o: &JoinOutcome, m: &TriMesh) -> Result<construct_fea::Field, String> {
    let (_, j, q, _, found) = again(scene, doc, o)?;
    construct_generative::stress_of(&j, &q, &found, m)
}

/// The new part of an outcome as a solid, see [`into_solid`]. Takes seconds.
pub fn outcome_solid(scene: &Scene, doc: &Document, o: &JoinOutcome, keep: bool, stop: &AtomicBool, look: &dyn Fn(&Document) -> Scene) -> Result<SolidPart, String> {
    let (s, j, q, light, found) = again(scene, doc, o)?;
    let mut p = into_solid(scene, doc, (&s, &j, &q, &light), &found, keep, stop, look)?;
    if let Some(o) = older(scene, doc, o) {
        p.measured.insert(0, construct_generative::Measured { said: o.said, off: 0.0, keeps: !o.useless, supports: false, thinnest: None });
    }
    Ok(p)
}

/// A new part as steps of a design, which were tried on it.
#[derive(Debug, Clone)]
pub struct SolidPart {
    pub steps: Vec<Command>,
    pub form: Solid,
    /// The form measured against the way it is made.
    pub measured: Vec<construct_generative::Measured>,
    /// Why it is not joined with its places: the new part, the pads and the places are bodies of their own then.
    pub apart: Option<String>,
}

/// Makes a form of what was found, tries its steps on the design, and takes another form if the kernel
/// cannot make one sound solid of it and its places, or with `keep` of copies of them. `look` works a design out.
pub fn into_solid(scene: &Scene, doc: &Document, (s, j, q, l): (&JoinStudy, &Join, &Joined, &Light), found: &construct_generative::Outcome, keep: bool, stop: &AtomicBool, look: &dyn Fn(&Document) -> Scene) -> Result<SolidPart, String> {
    // what comes out of the steps: the bodies that are not as they were, in one mesh
    let try_out = |steps: &[Command]| -> Result<TriMesh, String> {
        let mut d = doc.clone();
        construct_model::command::History::new().apply_all(&mut d, "solid", steps).map_err(|e| e.to_string())?;
        let sc = look(&d);
        let new = |f: &FeatureId| f.0 >= doc.next_feature;
        if let Some(e) = sc.status.iter().filter(|(f, _)| new(f)).find_map(|(_, s)| s.errors.first()) {
            return Err(e.clone());
        }
        // the place that keeps its number holds the result
        let old = |b: &SceneBody| scene.body(b.id).is_some_and(|a| !a.problems.is_empty());
        if let Some(p) = sc.bodies.iter().filter(|b| !old(b)).find_map(|b| b.problems.first()) {
            return Err(p.clone());
        }
        let mut out = TriMesh::default();
        for b in sc.bodies.iter().filter(|b| scene.body(b.id).is_none_or(|a| a.mesh.positions != b.mesh.positions)) {
            let first = out.positions.len() as u32;
            out.positions.extend(&b.mesh.positions);
            out.indices.extend(b.mesh.indices.iter().map(|i| i + first));
        }
        Ok(out)
    };
    let (mut why, mut apart) = (String::new(), None);
    for not in 0..=construct_generative::OTHERS {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(construct_fea::STOPPED.into());
        }
        let form = match construct_generative::solid(j, q, l, found, not, stop) {
            Ok(f) => f,
            Err(e) if e == construct_fea::STOPPED => return Err(e),
            Err(e) => {
                why = e;
                continue;
            }
        };
        let steps = solid_steps(scene, doc, s, j, form.cage.clone(), if keep { Places::Kept } else { Places::Joined });
        match try_out(&steps) {
            Ok(whole) => {
                let mut measured = construct_generative::measure(j, q, l, found, &form.mesh);
                // what is offered is one solid with its places: that is what will be printed
                if !keep {
                    measured.retain(|m| !m.said.contains("as one with its places"));
                    measured.extend(construct_generative::measure_one(&whole, l, j.cell));
                    measured.extend(construct_generative::with_places(j, q, l, found, true));
                }
                return Ok(SolidPart { steps, measured, form, apart: None });
            }
            Err(e) => why = e,
        }
        if apart.is_none() {
            let steps = solid_steps(scene, doc, s, j, form.cage.clone(), Places::Apart);
            if try_out(&steps).is_ok() {
                apart = Some((steps, form));
            }
        }
    }
    match apart {
        Some((steps, form)) => Ok(SolidPart { steps, measured: construct_generative::measure(j, q, l, found, &form.mesh), form, apart: Some(why) }),
        None => Err(why),
    }
}

type Again = (JoinStudy, Join, Joined, Light, construct_generative::Outcome);

/// What an outcome was made from, and it as it was found.
fn again(scene: &Scene, doc: &Document, o: &JoinOutcome) -> Result<Again, String> {
    if stamp_now(scene, doc, o).as_ref() != Some(&o.stamp) {
        return Err("the study or the design changed since, and the smooth shape is made from both: undo that, or work it out again".into());
    }
    let s = doc.joins.iter().find(|j| j.name == o.study).ok_or("its study is gone")?;
    let s = JoinStudy { material: o.material.clone(), wishes: o.wishes.clone(), tries: Default::default(), ..s.clone() };
    let (j, q, light) = join_study(scene, doc, &s)?;
    let shape = o.shape.as_ref().ok_or("it has no shape")?;
    let (Some(new), Some(field)) = (shape.cells(), shape.field()) else { return Err("its shape cannot be read".into()) };
    if new.len() != q.clear.len() || shape.dims != q.dims {
        return Err("its shape does not fit the study".into());
    }
    let solid = (0..new.len()).map(|e| new[e] || q.places.iter().zip(&q.bodies).any(|(p, b)| *b && p[e])).collect();
    let found = construct_generative::Outcome::of_cells(q.origin, j.cell, q.dims, solid, field);
    Ok((s, j, q, light, found))
}

/// What becomes of the bodies a new part lies between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Places {
    /// They and the new part become one body.
    Joined,
    /// They stay, and the new part is joined with copies of them.
    Kept,
    /// Nothing is joined.
    Apart,
}

/// The steps of a design that make a form found for a study into a solid: the form, the pads of points
/// with their exact sides and holes, and what `how` says of the places that are solids.
fn solid_steps(scene: &Scene, doc: &Document, s: &JoinStudy, j: &Join, cage: construct_form::Cage, how: Places) -> Vec<Command> {
    let mm = |v: f64| format!("{v} mm");
    let world = PlaneRef::Origin(OriginPlane::XY);
    let mut next = doc.next_feature;
    let mut out = Vec::new();
    let mut add = |name: &str, kind: FeatureKind| {
        out.push(Command::AddFeature { name: Some(name.into()), kind, index: None });
        next += 1;
        FeatureId(next - 1)
    };
    // each part of a form that hangs together is a body
    let parts = cage.pieces().len() as u32;
    let form = add("Joining part", FeatureKind::Form { cage, plane: world.clone(), op: BodyOp::NewBody, targets: vec![] });
    let mut bodies: Vec<BodyId> = (0..parts).map(|i| BodyId(form, i)).collect();
    // by place, the body its hole goes through
    let mut pads = std::collections::BTreeMap::new();
    for (n, p) in j.places.iter().enumerate() {
        match &p.spot {
            Spot::Ball { at, radius } => {
                let f = add(&format!("Pad: {}", p.name), FeatureKind::Primitive { kind: PrimitiveKind::Sphere { radius: mm(*radius) }, plane: world.clone(), origin: at.to_array().map(mm), op: BodyOp::NewBody, targets: vec![] });
                bodies.push(BodyId(f, 0));
            }
            Spot::Disc { at, axis, radius, thick, .. } => {
                let (plane, frame) = upright(*axis);
                let foot = *at - frame[2] * (thick / 2.0);
                let kind = PrimitiveKind::Cylinder { radius: mm(*radius), height: mm(*thick) };
                let f = add(&format!("Pad: {}", p.name), FeatureKind::Primitive { kind, plane: PlaneRef::Origin(plane), origin: frame.map(|a| mm(foot.dot(a))), op: BodyOp::NewBody, targets: vec![] });
                bodies.push(BodyId(f, 0));
                pads.insert(n, BodyId(f, 0));
            }
            Spot::Body(_) | Spot::Faces(_) => {}
        }
    }
    // the form with its pads, when they do not become part of a place
    if how == Places::Kept && bodies.len() > 1 {
        add("Pads joined", FeatureKind::Combine { target: bodies[0], tools: bodies.split_off(1), op: BodyOp::Join, keep_tools: false });
    }
    let solids = s.places.iter().filter_map(|p| if let JoinSpot::Body(id) = &p.spot { Some(*id) } else { None }).filter(|id| scene.body(*id).is_some_and(|b| matches!(b.kind, SceneBodyKind::Solid { .. })));
    let mut all: Vec<BodyId> = Vec::new();
    // a place keeps its number, or stays and the form takes copies of them all
    let (first, then): (Vec<BodyId>, Vec<BodyId>) = if how == Places::Kept { (bodies, solids.collect()) } else { (solids.collect(), bodies) };
    for b in first.into_iter().chain(then) {
        if !all.contains(&b) {
            all.push(b);
        }
    }
    let one = all.remove(0);
    if how != Places::Apart && !all.is_empty() {
        add("Joined", FeatureKind::Combine { target: one, tools: all, op: BodyOp::Join, keep_tools: how == Places::Kept });
    }
    // last, through what reached into the pads as well
    for (n, p) in j.places.iter().enumerate() {
        if let Spot::Disc { at, axis, hole, thick, .. } = &p.spot
            && *hole > 0.0
            && let Some(pad) = pads.get(&n)
        {
            let (plane, frame) = upright(*axis);
            let high = thick + 2.0;
            let foot = *at - frame[2] * (high / 2.0);
            let kind = PrimitiveKind::Cylinder { radius: mm(*hole), height: mm(high) };
            add(&format!("Hole: {}", p.name), FeatureKind::Primitive { kind, plane: PlaneRef::Origin(plane), origin: frame.map(|a| mm(foot.dot(a))), op: BodyOp::Cut, targets: vec![if how == Places::Apart { *pad } else { one }] });
        }
    }
    out
}

/// The plane an axis stands on, with that plane's x, y and upright.
fn upright(axis: DVec3) -> (OriginPlane, [DVec3; 3]) {
    match axis.abs().to_array() {
        [x, y, z] if x > y && x > z => (OriginPlane::YZ, [DVec3::Y, DVec3::Z, DVec3::X]),
        [_, y, z] if y > z => (OriginPlane::XZ, [DVec3::X, DVec3::Z, DVec3::NEG_Y]),
        _ => (OriginPlane::XY, [DVec3::X, DVec3::Y, DVec3::Z]),
    }
}

/// The same with the steps of its cells.
pub fn outcome_cells(o: &JoinOutcome) -> Option<TriMesh> {
    let s = o.shape.as_ref()?;
    Some(construct_generative::shape_of(DVec3::from_array(s.origin), s.cell, s.dims, &s.cells()?))
}

/// How a part is made, in a few words.
pub fn made_words(m: &Made) -> String {
    let side = |w: &Way| format!("{}{}", if w.up { "+" } else { "-" }, ["x", "y", "z"][w.axis as usize % 3]);
    let axis = |a: &u8| ["x", "y", "z"][*a as usize % 3];
    let tool = |t: &str| if t.trim().is_empty() { String::new() } else { format!(", tool {} across", t.trim()) };
    match m {
        Made::Unset => "way of making not chosen".into(),
        Made::Unrestricted => "unrestricted".into(),
        Made::Flat { from, tool: t } => format!("CNC 2D from {}{}", side(from), tool(t)),
        Made::Milled { from, tool: t } => format!("CNC 3 axis from {}{}", from.iter().map(side).collect::<Vec<_>>().join(" "), tool(t)),
        Made::Turned { axis: a, tool: t } => format!("CNC 4 axis round {}{}", axis(a), tool(t)),
        Made::AnySide { tool: t } => format!("CNC 5 axis{}", tool(t)),
        Made::Printed { up, lowest, across } => format!("3D print, {} up, lowest angle {}{}", side(up), lowest.trim(), if across.trim().is_empty() { String::new() } else { format!(", {} % strong across its layers", across.trim()) }),
        Made::Sheet { axis: a, cut } => format!("cut from a sheet through {}{}", axis(a), if cut.trim().is_empty() { String::new() } else { format!(", cut {} wide", cut.trim()) }),
        Made::Mould { axis: a } => format!("two-part mould opening along {}", axis(a)),
    }
}

/// Outcomes as CSV (RFC 4180 quoting). `now` gives the stamp a study's variant would have now.
pub fn outcomes_csv(all: &[JoinOutcome], now: &dyn Fn(&JoinOutcome) -> Option<String>) -> String {
    let quoted = |t: &str| if t.contains([',', '"', '\n', '\r']) { format!("\"{}\"", t.replace('"', "\"\"")) } else { t.to_string() };
    let mut out = String::from("study,material,made,smallest thickness,result,mass g,volume mm3,highest stress MPa,safety,movement mm,thinnest mm,hanging cells,pieces,steps,settled,seconds,up to date,beaten,smooth,safety with finer cells\r\n");
    for o in all {
        let stress = o.cases.iter().map(|c| c.stress).collect::<Option<Vec<_>>>().and_then(|v| v.into_iter().reduce(f64::max));
        let some = |v: Option<f64>| v.map_or(String::new(), |v| format!("{v:.6}"));
        let worst = o.worst();
        let result = if !o.failed.is_empty() { o.failed.clone() } else { o.result() };
        let shape = o.failed.is_empty();
        let yes = |b: bool| if b { "yes" } else { "no" }.to_string();
        let row = [
            o.study.clone(),
            if o.material.is_empty() { "as the first place, or Steel".into() } else { o.material.clone() },
            made_words(&o.wishes.made),
            o.wishes.member.clone(),
            result,
            some(shape.then_some(o.mass)),
            some(shape.then_some(o.volume)),
            some(stress),
            some(worst.map(|w| w.0)),
            some(worst.map(|w| w.1)),
            some(shape.then_some(o.thinnest)),
            if shape { o.hanging.to_string() } else { String::new() },
            if shape { o.pieces.to_string() } else { String::new() },
            o.steps.to_string(),
            yes(o.settled),
            format!("{:.1}", o.seconds),
            yes(now(o).as_ref() == Some(&o.stamp)),
            yes(all.iter().any(|q| q.study == o.study && q.beats(o))),
            yes(o.smooth.is_some()),
            some(o.smooth.as_ref().and_then(|s| s.finer)),
        ];
        out += &row.iter().map(|t| quoted(t)).collect::<Vec<_>>().join(",");
        out += "\r\n";
    }
    out
}
