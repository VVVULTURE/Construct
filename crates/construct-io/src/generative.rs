//! From the studies in a design that make a shape to what construct-generative works out.

use construct_fea::Patch;
use construct_generative::{Build, Clear, Join, JoinCase, Joined, Light, Making, Milling, Place, Push, Room, Spot};
use construct_mesh::TriMesh;
use construct_model::engine::{Scene, SceneBody};
use construct_model::generative::{JoinPoint, JoinRoom, JoinSpot, JoinStudy, Made, Pad, Way, Wishes};
use construct_model::{BodyId, Document, FaceRef};
use construct_params::Dim;
use glam::DVec3;

/// Numbers of the expressions in a study, with what they are for in the words of a failure.
struct Numbers<'a>(&'a Scene);

impl Numbers<'_> {
    fn of(&self, what: &str, t: &str, d: Dim) -> Result<f64, String> {
        if t.trim().is_empty() {
            return Err(format!("{what} is not given"));
        }
        let v = self.0.params.eval_field(t, d).map_err(|e| format!("{what}: {e}"))?;
        if v.is_finite() { Ok(v) } else { Err(format!("{what} is no finite number")) }
    }
    fn maybe(&self, what: &str, t: &str, d: Dim) -> Result<Option<f64>, String> {
        if t.trim().is_empty() { Ok(None) } else { self.of(what, t, d).map(Some) }
    }
    fn three(&self, what: &str, t: &[String; 3], d: Dim) -> Result<DVec3, String> {
        let one = |i: usize| if t[i].trim().is_empty() { Ok(0.0) } else { self.of(&format!("{what} along {}", ["x", "y", "z"][i]), &t[i], d) };
        Ok(DVec3::new(one(0)?, one(1)?, one(2)?))
    }
}

/// Wishes with their numbers worked out; movement limits are left to the caller, who knows where.
pub struct Wished {
    pub light: Light,
    pub moves: Option<f64>,
}

/// Works out the numbers of some wishes.
pub fn wishes(scene: &Scene, w: &Wishes) -> Result<Wished, String> {
    let n = Numbers(scene);
    let side = |w: &Way| (w.axis as usize, w.up);
    let mut making = Making { mirror: w.mirror, ..Making::default() };
    match &w.made {
        Made::Any => {}
        Made::Printed { up, overhang } => making.print = Some(Build { axis: up.axis as usize, down: !up.up, overhang: n.of("the overhang", overhang, Dim::ANGLE)?.to_degrees() }),
        Made::Milled { from, radius } => making.mill = Some(Milling { sides: from.iter().map(side).collect(), radius: n.maybe("the tool radius", radius, Dim::LENGTH)?.unwrap_or(0.0) }),
        Made::Plate { axis } => making.plate = Some(*axis as usize),
    }
    let light = Light {
        safety: n.of("the safety factor", &w.safety, Dim::NONE)?,
        still: vec![],
        still_in: vec![],
        above: n.maybe("the lowest natural frequency", &w.above, Dim::NONE)?,
        making,
        member: n.of("the smallest thickness", &w.member, Dim::LENGTH)?,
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
    let mut cases = Vec::new();
    for (i, c) in s.cases.iter().enumerate() {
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
        cases.push(JoinCase { name, held, pushes, gravity });
    }
    // what a place lies against is in the way as well
    let mut clear: Vec<Clear> = Vec::new();
    for c in &s.clear {
        let b = body(scene, c.body, "a body to stay clear of")?;
        clear.push(Clear { name: b.name.clone(), body: mesh(b), distance: n.maybe("the distance to stay clear", &c.distance, Dim::LENGTH)?.unwrap_or(0.0) });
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
    let member = wished.light.member;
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
        None => (size.x * size.y * size.z / 40_000.0).cbrt().clamp(member / 4.0, member / 1.5),
    };
    let own = places.iter().enumerate().find_map(|(i, _)| if let JoinSpot::Body(b) = &s.places[i].spot { Some(*b) } else { None });
    let material = crate::fea_material(doc, own.unwrap_or(BodyId(construct_model::FeatureId(0), 0)), if s.material.is_empty() && own.is_none() { "Steel" } else { &s.material })?;
    let j = Join { places, cases, clear, room, material, cell, member };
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
