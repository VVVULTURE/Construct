//! A milling setup from start to end: what there is before, the operations one after the other,
//! the programs, and what is left. Every program is followed as it is written, from what the
//! operations before have left, with the cutter each line is run with.
//!
//! All is given as the machine has it: Z up, and zero where it is set.

use super::*;
use cam::{CLEAR, Crash, Field, Machine, MillSettings, MoveKind, OpStats, Room, Shape, Toolpath};
use cam3d::Finish3d;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use tabs::{Tab, Tabs};
use tools::{CutterKind, LibTool, Post};

/// What work that was stopped says.
pub const STOPPED: &str = "it was stopped";

/// What is on the machine.
#[derive(Debug, Clone)]
pub struct Held {
    pub part: TriMesh,
    pub stock: TriMesh,
    /// What holds it, all in one.
    pub fixtures: Option<TriMesh>,
    /// How far over all there is rapid moves go.
    pub clearance: f64,
    /// How far off the sides of the stock may be (mm): 0 for one that is given, `Left::exact`
    /// for what a setup before leaves.
    pub about: f64,
    /// For what a setup before leaves, `Left::cleared`.
    pub cleared: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Operation {
    pub name: String,
    pub cutter: LibTool,
    pub rpm: f64,
    /// mm a minute
    pub feed: f64,
    pub plunge: f64,
    pub kind: Kind,
}

/// Lengths in mm, heights over zero.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// `stepover` is a share of the cutter's diameter. With `even` the cutter is never in material
    /// over a larger angle than such a stepover has along a straight wall, but for the helix down.
    Clear { even: bool, stepover: f64, stepdown: f64, leave: f64, bottom: Option<f64> },
    /// With `tabs` the part stays on the stock round it.
    Walls { stepdown: f64, leave: f64, bottom: Option<f64>, tabs: Option<Tabs> },
    /// Round holes that go through, up to `largest`; none: as wide as the drill.
    Drill { largest: Option<f64>, peck: f64 },
    /// In lines, or in level rounds on what is steeper than `steep` (rad).
    Finish { stepover: f64, along_y: bool, tolerance: f64, steep: Option<f64> },
}

/// What one operation does.
#[derive(Debug, Clone)]
pub struct Done {
    /// Which of the operations.
    pub op: usize,
    /// Its moves that cut, to be looked at.
    pub lines: Vec<Vec<DVec3>>,
    pub stats: OpStats,
    pub holes: usize,
    /// Where it leaves tabs, over which it goes at `Tab::top`.
    pub tabs: Vec<Tab>,
    /// With an even load: over what angle the cutter was in material at most (rad), measured
    /// from the program.
    pub contact: Option<f64>,
    /// What to know before it is run.
    pub notes: Vec<String>,
}

impl Done {
    /// With an even load: how it was kept, in words.
    pub fn load(&self) -> Option<String> {
        self.contact.map(|c| format!("in material over {:.0} degrees of the cutter at most, but for the helix down", c.to_degrees()))
    }
}

/// One file for the machine.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub text: String,
    /// The operations in it, and the cutters by their numbers, in order.
    pub ops: Vec<usize>,
    pub cutters: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct Work {
    pub done: Vec<Done>,
    pub programs: Vec<Program>,
    pub left: Left,
    /// The least and the most of the stock, and of the part.
    pub stock: [DVec3; 2],
    pub part: [DVec3; 2],
}

/// What is left of the stock, from above.
#[derive(Debug, Clone)]
pub struct Left {
    field: Field,
    /// Where the stock ends below.
    low: f64,
    /// How much too deep it was cut into the part at most, and how much stands on it at most.
    pub gouge: f64,
    pub rest: f64,
    /// The most that stands where the thinnest cutter that clears could have taken it away, on
    /// the part or beside it; none if nothing is cleared.
    pub uncut: Option<f64>,
    /// All was cleared, and no more than this was left on walls on purpose (mm).
    pub cleared: Option<f64>,
}

fn bounds(m: &TriMesh) -> [DVec3; 2] {
    m.positions.iter().map(|p| DVec3::from(p.map(f64::from))).fold([DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)], |[a, b], p| [a.min(p), b.max(p)])
}

/// A closed mesh of a box.
pub fn block(lo: DVec3, hi: DVec3) -> TriMesh {
    let mut m = TriMesh::default();
    for z in [lo.z, hi.z] {
        for (x, y) in [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)] {
            m.positions.push([x as f32, y as f32, z as f32]);
        }
    }
    for q in [[0u32, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]] {
        m.indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
    }
    m
}

/// A closed mesh of a round bar that stands on `at`. It is a little wider than the bar at its
/// corners, never narrower.
pub fn bar(at: DVec3, diameter: f64, height: f64) -> TriMesh {
    const N: u32 = 96;
    let r = diameter / 2.0 / (PI / N as f64).cos();
    let mut m = TriMesh::default();
    for z in [at.z, at.z + height] {
        m.positions.push([at.x as f32, at.y as f32, z as f32]);
        for k in 0..N {
            let (s, c) = (2.0 * PI * k as f64 / N as f64).sin_cos();
            m.positions.push([(at.x + r * c) as f32, (at.y + r * s) as f32, z as f32]);
        }
    }
    let up = N + 1;
    for k in 0..N {
        let (a, b) = (1 + k, 1 + (k + 1) % N);
        m.indices.extend([0, b, a, up, up + a, up + b, a, b, up + b, a, up + b, up + a]);
    }
    m
}

impl Left {
    /// How many cells are taken together in the mesh: coarse enough to handle.
    fn by(&self) -> usize {
        ((self.field.nx * self.field.ny) as f64 / 250_000.0).sqrt().ceil().max(1.0) as usize
    }

    /// How exact the sides of the mesh are (mm).
    pub fn exact(&self) -> f64 {
        self.field.cell
    }

    /// The material as a mesh to start another setup from: no less than there is, and what lies
    /// under a ledge counts as full.
    pub fn mesh(&self) -> TriMesh {
        let Field { lo, cell, nx, ny, z, .. } = &self.field;
        // by the highest of the cells taken together
        let by = self.by();
        let (mx, my) = (nx.div_ceil(by), ny.div_ceil(by));
        let mut h = vec![f64::NEG_INFINITY; mx * my];
        for (k, z) in z.iter().enumerate() {
            let c = k / nx / by * mx + k % nx / by;
            h[c] = h[c].max(*z);
        }
        let step = cell * by as f64;
        // (the last ones end with the field)
        let end = *lo + DVec2::new(*nx as f64, *ny as f64) * *cell;
        let x = |i: usize| (lo.x + i as f64 * step).min(end.x);
        let y = |j: usize| (lo.y + j as f64 * step).min(end.y);
        let full = |i: usize, j: usize| h[j * mx + i] > self.low + 1e-6;
        let mut out = TriMesh::default();
        let mut quad = |p: [[f64; 3]; 4]| {
            let first = out.positions.len() as u32;
            out.positions.extend(p.map(|q| q.map(|v| v as f32)));
            out.indices.extend([0, 1, 2, 0, 2, 3].map(|k| first + k));
        };
        // tops and bottoms, level places in as few pieces as is easy
        let mut used = vec![false; mx * my];
        for j in 0..my {
            for i in 0..mx {
                if used[j * mx + i] || !full(i, j) {
                    continue;
                }
                let z = h[j * mx + i];
                let same = |i: usize, j: usize, used: &[bool]| !used[j * mx + i] && h[j * mx + i] == z;
                let mut e = i + 1;
                while e < mx && same(e, j, &used) {
                    e += 1;
                }
                let mut f = j + 1;
                while f < my && (i..e).all(|k| same(k, f, &used)) {
                    f += 1;
                }
                (j..f).for_each(|b| used[b * mx + i..b * mx + e].fill(true));
                let (x0, x1, y0, y1) = (x(i), x(e), y(j), y(f));
                quad([[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]]);
                quad([[x0, y0, self.low], [x0, y1, self.low], [x1, y1, self.low], [x1, y0, self.low]]);
            }
        }
        // walls where one stands higher than its neighbour
        let of = |i: isize, j: isize| if i < 0 || j < 0 || i as usize >= mx || j as usize >= my { self.low } else { h[j as usize * mx + i as usize].max(self.low) };
        for j in 0..my as isize {
            for i in 0..=mx as isize {
                let (a, b) = (of(i - 1, j), of(i, j));
                if a != b {
                    let (x, y0, y1) = (x(i as usize), y(j as usize), y(j as usize + 1));
                    let (z0, z1) = (a.min(b), a.max(b));
                    if a > b { quad([[x, y0, z0], [x, y1, z0], [x, y1, z1], [x, y0, z1]]) } else { quad([[x, y0, z0], [x, y0, z1], [x, y1, z1], [x, y1, z0]]) }
                }
            }
        }
        for j in 0..=my as isize {
            for i in 0..mx as isize {
                let (a, b) = (of(i, j - 1), of(i, j));
                if a != b {
                    let (y, x0, x1) = (y(j as usize), x(i as usize), x(i as usize + 1));
                    let (z0, z1) = (a.min(b), a.max(b));
                    if a > b { quad([[x0, y, z0], [x0, y, z1], [x1, y, z1], [x1, y, z0]]) } else { quad([[x0, y, z0], [x1, y, z0], [x1, y, z1], [x0, y, z1]]) }
                }
            }
        }
        out
    }

    pub fn volume(&self) -> f64 {
        self.field.z.iter().map(|z| (z - self.low).max(0.0)).sum::<f64>() * self.field.cell * self.field.cell
    }
}

/// How deep below the top of the stock a cutter may go without its holder or its shank coming
/// near the material.
fn too_short(op: &Operation, deep: f64) -> Vec<String> {
    let c = &op.cutter;
    let mut out = vec![];
    if deep > c.flute_length + 1e-6 {
        out.push(format!("goes {deep:.1} mm below the top of the stock, and the cutter's flutes are {:.1} mm long", c.flute_length));
    }
    if c.stickout > 0.0 && deep > c.stickout + 1e-6 {
        out.push(format!("goes {deep:.1} mm below the top of the stock, and the cutter stands {:.1} mm out of its holder", c.stickout));
    }
    out
}

/// What goes into a comment of a program: brackets would end it, and controllers read plain
/// letters only.
pub(crate) fn plain(t: &str) -> String {
    t.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() && !"()%;".contains(c) { c } else { '_' }).take(100).collect()
}

/// The lines of an operation without what belongs to a whole program.
fn inner(code: &str) -> impl Iterator<Item = &str> {
    code.lines().skip_while(|l| !l.starts_with("G21 ")).skip(1).take_while(|l| *l != "M30")
}

/// Plans one operation: its lines, what they look like, and what they take.
/// `whole`: nothing was cleared before it. With `there`, the material as it is by then, loops that would only cut air are left out.
fn plan_one(held: &Held, o: &Operation, whole: bool, stock: [DVec3; 2], part: [DVec3; 2], there: Option<&Field>, stop: &AtomicBool) -> Result<(String, Done, Vec<(DVec2, f64)>), String> {
    let c = &o.cutter;
    let needs = match &o.kind {
        Kind::Clear { .. } | Kind::Walls { .. } => c.kind == CutterKind::FlatEnd,
        Kind::Drill { .. } => c.kind == CutterKind::Drill,
        Kind::Finish { .. } => c.kind != CutterKind::Drill,
    };
    if !needs {
        return Err(format!("that cannot be done with a {}", c.kind.label()));
    }
    let base = MillSettings { tool: c.cam_tool(), spindle_rpm: o.rpm, feed: o.feed, plunge_feed: o.plunge, clearance: held.clearance, finish: false, drill_max_diameter: 0.0, ..Default::default() };
    let down_to = |bottom: Option<f64>| DVec3::new(stock[0].x, stock[0].y, bottom.unwrap_or(part[0].z).max(stock[0].z));
    let room = |bottom: Option<f64>| Room { stock_min: down_to(bottom), stock_max: stock[1], fixtures: held.fixtures.as_ref(), rough: false, walls: None, alone: false, drill: false, even: None, stop };
    let (s, room) = match &o.kind {
        Kind::Clear { even, stepover, stepdown, leave, bottom } => {
            // over more there is no load to keep even: the cutter would only turn on the spot
            if *even && *stepover > 0.5 {
                return Err(format!("an even load goes with a stepover of at most half the cutter, not {:.0} %", stepover * 100.0));
            }
            let even = match there.filter(|_| *even) {
                Some(t) => {
                    let most = even::contact_of(*stepover) - SPARE * t.cell / (c.diameter / 2.0);
                    if most < 0.1 {
                        return Err(format!("so little load cannot be kept to on this stock: it is looked at in cells of {:.2} mm. A larger stepover or cutter can", t.cell));
                    }
                    Some((most, t))
                }
                None => None,
            };
            let s = MillSettings { stepover: *stepover, stepdown: *stepdown, allowance: *leave, ..base };
            (s, Room { rough: true, even, ..room(*bottom) })
        }
        Kind::Walls { stepdown, leave, bottom, tabs } => (MillSettings { stepdown: *stepdown, ..base }, Room { walls: Some(*leave), alone: whole || tabs.is_some(), ..room(*bottom) }),
        Kind::Drill { largest, peck } => {
            // a hole of the drill's own size may measure a little less or more in the mesh
            let most = largest.unwrap_or(c.diameter * 1.02 + 0.1);
            (MillSettings { stepdown: *peck, drill_max_diameter: most, tool: cam::Tool { flute_length: f64::INFINITY, ..base.tool.clone() }, ..base }, Room { drill: true, ..room(None) })
        }
        Kind::Finish { stepover, along_y, tolerance, steep } => {
            let f = Finish3d {
                cutter: if c.kind == CutterKind::BallEnd { cam3d::Cutter::Ball } else { cam3d::Cutter::Flat },
                diameter: c.diameter,
                stepover: *stepover,
                along_y: *along_y,
                floor: part[0].z,
                feed: o.feed,
                plunge_feed: o.plunge,
                spindle_rpm: o.rpm,
                clearance: held.clearance,
                tolerance: *tolerance,
                steep: *steep,
                ..Default::default()
            };
            let mut path = cam3d::finish_round(&held.part, held.fixtures.as_ref().map(|f| (f, CLEAR)), &f, stop)?;
            path.top = path.top.max(top_of(held, stock));
            let (code, length) = cam3d::finish_gcode(&path);
            let lowest = path.lines.iter().flatten().map(|p| p.z).fold(f64::INFINITY, f64::min);
            let done = Done { op: 0, lines: path.lines, stats: OpStats { length, time_min: length / o.feed }, holes: 0, tabs: vec![], contact: None, notes: too_short(o, stock[1].z - lowest) };
            return Ok((code, done, vec![]));
        }
    };
    let tp: Toolpath = cam::plan_in(&held.part, &s, &room)?;
    // a hole narrower than the drill is none for it
    let fits = |d: f64| cam::drills(c.diameter, d);
    let holes: Vec<(DVec2, f64)> = tp.holes.iter().filter(|h| fits(h.1)).map(|h| (h.0, h.1)).collect();
    let mut tp = tp;
    tp.passes.retain(|p| p.kind != MoveKind::Drill || holes.iter().any(|h| h.0 == p.pts[0]));
    let mut notes = Vec::new();
    if let Kind::Walls { tabs: Some(t), bottom, .. } = &o.kind {
        if !(t.count > 0 && t.width > 0.0 && t.height > 0.0 && t.width.is_finite() && t.height.is_finite()) {
            return Err("tabs need a number, a width and a height over 0".into());
        }
        let foot = down_to(*bottom).z;
        if foot > stock[0].z + 1e-6 {
            notes.push(format!("leaves no tabs: under the cut {:.2} mm of the stock stay all over, and hold the part", foot - stock[0].z));
        } else if foot + t.height > stock[1].z - 1e-6 {
            return Err(format!("tabs {} mm high are as high as the stock", t.height));
        } else {
            let least = tp.hold(&held.part, t, foot)?;
            if tp.tabs.is_empty() {
                return Err("there is nothing to leave tabs at: it does not go all round the part down to the underside of the stock".into());
            }
            if let Some(n) = least {
                notes.push(format!("found places for {n} of {} tabs only", t.count));
            }
            notes.push(format!("leaves {} tab{} {} mm wide and {} mm high: cut them by hand, and hold the part when the last one goes", tp.tabs.len(), if tp.tabs.len() == 1 { "" } else { "s" }, t.width, t.height));
        }
    }
    let even = matches!(o.kind, Kind::Clear { even: true, .. });
    if even {
        // it goes only where there is something
        if tp.passes.is_empty() {
            notes.push("has nothing to take away within that load: the steps before have left nothing, or places too narrow for it".to_string());
        }
    } else if let Some(there) = there.filter(|_| !tp.passes.is_empty()) {
        let (mut there, tool) = (there.clone(), Shape { r: c.diameter / 2.0, ball: false });
        let mut by = vec![0; there.z.len()];
        tp.passes.retain(|p| {
            let ends = p.pts.iter().skip(1).chain(p.closed.then(|| &p.pts[0]));
            let took = p.pts.iter().zip(ends).map(|(a, b)| there.cut(a.extend(p.z), b.extend(p.z), tool, 0, &mut by)).fold(0.0, f64::max);
            took > 0.01
        });
        if tp.passes.is_empty() {
            notes.push("has nothing to take away: the steps before have left nothing it can reach".to_string());
        }
    } else if tp.passes.is_empty() {
        return Err(match &o.kind {
            Kind::Drill { .. } => format!("there is no upright round hole for a drill of {} mm", c.diameter),
            _ => "there is nothing for it to do".into(),
        });
    }
    let (code, stats) = cam::mill_gcode(&tp);
    let lines = tp
        .passes
        .iter()
        .map(|p| match p.kind {
            MoveKind::Drill => vec![p.pts[0].extend(stock[1].z), p.pts[0].extend(p.z)],
            _ if let Some((wide, _)) = p.helix => (0..=24).map(|k| (p.pts[0] + DVec2::from_angle(k as f64 * PI / 12.0) * wide).extend(p.z)).collect(),
            _ => tp.way(p),
        })
        .collect();
    let lowest = tp.passes.iter().map(|p| p.z).fold(stock[1].z, f64::min);
    notes.extend(too_short(o, stock[1].z - lowest));
    let sum = stats.ops.iter().fold(OpStats::default(), |a, b| OpStats { length: a.length + b.length, time_min: a.time_min + b.time_min });
    Ok((code, Done { op: 0, lines, stats: sum, holes: holes.len(), tabs: tp.tabs, contact: None, notes }, holes))
}

/// The top of the stock and of what holds it.
fn top_of(held: &Held, stock: [DVec3; 2]) -> f64 {
    held.fixtures.iter().map(|f| bounds(f)[1].z).fold(stock[1].z, f64::max)
}

/// Works out a setup. `head` goes to the top of each program as comments: which setup it is,
/// where zero is, which way is up. An error says why no program may be written. `stop`, set from
/// elsewhere, ends it soon with [`STOPPED`].
pub fn work(held: &Held, ops: &[Operation], wcs: u8, post: Post, head: &[String], stop: &AtomicBool) -> Result<Work, String> {
    if held.part.indices.is_empty() {
        return Err("there is no part to make".into());
    }
    if held.stock.indices.is_empty() {
        return Err("there is no stock".into());
    }
    if ops.is_empty() {
        return Err("there is nothing to do: no operation is on".into());
    }
    if !(held.clearance >= cam::OVER && held.clearance.is_finite()) {
        return Err(format!("rapid moves have to go at least {} mm over all there is, not {} mm", cam::OVER, held.clearance));
    }
    if !(54..=59).contains(&wcs) {
        return Err(format!("the machine's coordinate systems are G54 to G59, not G{wcs}"));
    }
    for (i, o) in ops.iter().enumerate() {
        let sizes = [o.cutter.diameter, o.cutter.flute_length, o.rpm, o.feed, o.plunge];
        if !sizes.iter().all(|v| *v > 0.0 && v.is_finite()) {
            return Err(format!("{}: the cutter's sizes and all speeds have to be positive", o.name));
        }
        if let Some(b) = ops[..i].iter().find(|b| b.cutter.number == o.cutter.number && b.cutter != o.cutter) {
            return Err(format!("{} and {} have different cutters with one number, {}: the machine would take the same for both", b.name, o.name, o.cutter.number));
        }
    }
    let (stock, part) = (bounds(&held.stock), bounds(&held.part));
    let near = 0.01 + held.about;
    let sides = [["left", "right"], ["front", "back"], ["bottom", "top"]];
    for (k, names) in sides.iter().enumerate() {
        for (out, name) in [stock[0][k] - part[0][k], part[1][k] - stock[1][k]].into_iter().zip(names) {
            if out > near {
                return Err(format!("the part is not inside the stock: it stands out {out:.2} mm at the {name}"));
            }
        }
    }

    let mut done = Vec::new();
    let mut codes = Vec::new();
    let mut drilled = Vec::new();
    // the material from step to step, for as long as a step may find some of it gone already
    let mut there: Option<Field> = None;
    let mut cleared = held.cleared;
    for (i, o) in ops.iter().enumerate() {
        let again = |o: &Operation, c: Option<f64>| matches!(o.kind, Kind::Clear { leave, .. } if c.is_some_and(|c| leave >= c));
        // slivers thinner than a cell go unseen: only what was meant to be left may be passed by
        let even = |o: &Operation| matches!(o.kind, Kind::Clear { even: true, .. });
        let rest = again(o, cleared) || even(o);
        if rest && there.is_none() {
            there = Some(grid(held, ops, stock).2);
        }
        let (code, d, holes) = plan_one(held, o, !ops[..i].iter().any(|b| matches!(b.kind, Kind::Clear { .. })), stock, part, there.as_ref().filter(|_| rest), stop).map_err(|e| if e == STOPPED { e } else { format!("{}: {e}", o.name) })?;
        if let Kind::Clear { leave, bottom: None, .. } = o.kind {
            cleared = Some(cleared.map_or(leave, |c| c.min(leave)));
        }
        if ops[i + 1..].iter().any(|o| again(o, cleared) || even(o)) {
            let f = there.get_or_insert_with(|| grid(held, ops, stock).2);
            let (mut by, mut m) = (vec![0; f.z.len()], Machine { at: DVec3::new(f.lo.x, f.lo.y, f64::INFINITY), rapid: true });
            let tool = Shape { r: o.cutter.diameter / 2.0, ball: o.cutter.kind == CutterKind::BallEnd };
            for l in inner(&code) {
                if stop.load(Relaxed) {
                    return Err(STOPPED.into());
                }
                m.line(f, 0, l, tool, &|_| None, &mut by, &mut vec![])?;
            }
        }
        codes.push(code);
        done.push(Done { op: i, ..d });
        drilled.push(holes);
    }

    // the programs: one, or where the machine cannot change cutters one for each
    let mut runs: Vec<Vec<usize>> = Vec::new();
    for i in 0..ops.len() {
        match runs.last_mut() {
            Some(r) if post != Post::Grbl || ops[r[r.len() - 1]].cutter.number == ops[i].cutter.number => r.push(i),
            _ => runs.push(vec![i]),
        }
    }
    let mut texts: Vec<(String, Vec<(usize, usize)>)> = Vec::new();
    for run in &runs {
        let mut o = String::new();
        // which operation each line belongs to, from its first line on
        let mut from = Vec::new();
        if post == Post::Fanuc {
            o += "%\nO0001 (CONSTRUCT)\n";
        }
        let _ = writeln!(o, "(generated by Construct {})", env!("CARGO_PKG_VERSION"));
        // the second line says whose it is, which programs are told apart by
        for h in head {
            let _ = writeln!(o, "({})", plain(h));
        }
        o += &post.head();
        if runs.len() > 1 {
            let _ = writeln!(o, "(program {} of {}: this machine has no cutter changer)", texts.len() + 1, runs.len());
        }
        let _ = writeln!(o, "G21 G90 G17 G94");
        if post == Post::LinuxCnc {
            o += "G64 P0.01\n";
        }
        let _ = writeln!(o, "G{wcs}");
        let several = run.iter().any(|i| ops[*i].cutter.number != ops[run[0]].cutter.number);
        let mut last = None;
        for i in run {
            from.push((o.lines().count() + 1, *i));
            let (op, c) = (&ops[*i], &ops[*i].cutter);
            let _ = writeln!(o, "({}: T{} {})", plain(&op.name), c.number, plain(&c.name));
            if last != Some(c.number) && (several || post == Post::Fanuc) {
                let _ = writeln!(o, "T{} M6\nG43 H{}", c.number, c.number);
            }
            last = Some(c.number);
            inner(&codes[*i]).for_each(|l| tools::rewrite(l, post, &mut o));
        }
        o += if post == Post::LinuxCnc { "M2\n" } else { "M30\n" };
        if post == Post::Fanuc {
            o += "%\n";
        }
        texts.push((if post == Post::Fanuc { o.to_ascii_uppercase() } else { o }, from));
    }

    let stands: Vec<Vec<Tab>> = done.iter().map(|d| d.tabs.clone()).collect();
    let (left, contacts, loose) = follow(held, ops, &drilled, &stands, &texts, stock, stop)?;
    let left = Left { cleared, ..left };
    done.iter_mut().zip(contacts).for_each(|(d, c)| d.contact = c);
    if let Some((op, note)) = loose {
        done[op].notes.push(note);
    }
    let programs = texts.into_iter().zip(runs).map(|((text, _), run)| Program { text, cutters: run.iter().map(|i| ops[*i].cutter.number).fold(vec![], |mut v, n| { if v.last() != Some(&n) { v.push(n); } v }), ops: run }).collect();
    Ok(Work { done, programs, left, stock, part })
}

/// How many cells there are to the radius of a cutter with an even load, where the stock is not too
/// large for that, and how many of them the planner stays below the limit: the program is rounded
/// and smoothed, and neither it nor the measuring sees less than a cell.
const EVEN: f64 = 30.0;
const SPARE: f64 = 2.5;

/// Goes the way of a line, if it is level and cuts, in steps of a cell, and gives over what angle
/// the leading half of the cutter was in material at most: in what goes by the end (`after`).
fn contact(m: &Machine, f: &Field, after: &[f64], n: u32, text: &str, tool: Shape) -> Result<f64, String> {
    let mut nothing = Field { lo: DVec2::ZERO, cell: 1.0, nx: 0, ny: 0, z: vec![], top: f64::NEG_INFINITY };
    let mut ghost = Machine { ..*m };
    ghost.line(&mut nothing, n, text, tool, &|_| None, &mut [], &mut vec![])?;
    let (a, b) = (m.at, ghost.at);
    let way = (b - a).truncate();
    if ghost.rapid || a.z != b.z || way.length() < 1e-9 {
        return Ok(0.0);
    }
    let steps = (way.length() / f.cell).ceil() as usize;
    let along = way.normalize();
    // just outside the cutter, from its right side over the front to its left
    let out = tool.r + 0.75 * f.cell;
    let points = (PI * out / (0.7 * f.cell)).ceil() as usize;
    let round: Vec<DVec2> = (0..points).map(|k| DVec2::from_angle(((k as f64 + 0.5) / points as f64 - 0.5) * PI).rotate(along) * out).collect();
    let mut most = 0;
    for k in 1..=steps {
        // (what goes on this very line lies behind)
        let p = a.lerp(b, k as f64 / steps as f64);
        let hits = round.iter().filter(|u| {
            // (cut off rather than rounded down, which is the same from zero on and much quicker)
            let q = (p.truncate() + **u - f.lo) / f.cell;
            q.x >= 0.0 && q.y >= 0.0 && (q.x as usize) < f.nx && (q.y as usize) < f.ny && {
                let c = q.y as usize * f.nx + q.x as usize;
                f.z[c] > p.z + 2.0 * even::FILM && after[c] <= p.z + 2.0 * even::FILM
            }
        });
        most = most.max(hits.count());
    }
    Ok(PI * most as f64 / points as f64)
}

/// The material and the machine as they are before a line, to measure from there on.
struct Mark {
    line: usize,
    machine: Machine,
    field: Field,
    helix: bool,
}

/// Whether a line is a comment that says so (some machines read capitals only).
fn says(line: &str, what: &str) -> bool {
    line.get(..what.len()).is_some_and(|l| l.eq_ignore_ascii_case(what))
}

/// Into full material there is no other way than a helix, in contact all round: whether a line
/// belongs to one, from whether the one before did.
fn in_helix(line: &str, before: bool) -> bool {
    says(line, "(helix") || before && !says(line, "(even load")
}

/// Measures the angle of contact over the lines of an operation, from each mark to the next at the
/// same time. Only what is gone `after` it is in the cutter's way, not what it goes past. Gives
/// the largest, or the first line with more than `asked`, or with something that cannot be read.
fn contacts(marks: Vec<Mark>, last: usize, lines: &[&str], after: &[f64], tool: Shape, asked: f64, stop: &AtomicBool) -> Result<f64, (Option<(usize, f64)>, String)> {
    let ends: Vec<usize> = marks.iter().skip(1).map(|m| m.line).chain([last]).collect();
    let part = |mut m: Mark, end: usize| {
        let mut by = vec![0u32; m.field.z.len()];
        let mut most = 0.0f64;
        for k in m.line..end {
            if stop.load(Relaxed) {
                return Err((None, STOPPED.into()));
            }
            let line = lines[k];
            if line.starts_with('%') || line.starts_with('O') {
                continue;
            }
            m.helix = in_helix(line, m.helix);
            if !m.helix {
                let now = contact(&m.machine, &m.field, after, k as u32 + 1, line, tool).map_err(|e| (None, e))?;
                if now > asked + 1e-9 {
                    return Err((Some((k, now)), String::new()));
                }
                most = most.max(now);
            }
            m.machine.line(&mut m.field, k as u32 + 1, line, tool, &|_| None, &mut by, &mut vec![]).map_err(|e| (None, e))?;
        }
        Ok(most)
    };
    let part = &part;
    std::thread::scope(|s| {
        let all: Vec<_> = marks.into_iter().zip(ends).map(|(m, end)| s.spawn(move || part(m, end))).collect();
        // (in the order of the lines, so that it is the first fault that is told)
        let all: Vec<_> = all.into_iter().map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect();
        all.into_iter().try_fold(0.0, |most: f64, one| Ok(most.max(one?)))
    })
}

/// The stock from above, in cells fit for the cutters, with room round it where something holds
/// it: how many cells, its height in each (`NEG_INFINITY` where there is none), and as material.
fn grid(held: &Held, ops: &[Operation], stock: [DVec3; 2]) -> ([usize; 2], Vec<f64>, Field) {
    // an angle of contact wants a closer look
    let finest = ops.iter().map(|o| o.cutter.diameter / if matches!(o.kind, Kind::Clear { even: true, .. }) { 2.0 * EVEN } else { 30.0 }).fold(f64::INFINITY, f64::min).max(0.05);
    // what stands beside the stock may be in the way as well
    let beside = if held.fixtures.is_some() { ops.iter().map(|o| o.cutter.diameter).fold(0.0, f64::max) + 2.0 * CLEAR } else { 0.0 };
    let (lo, hi) = (stock[0].truncate() - DVec2::splat(beside), stock[1].truncate() + DVec2::splat(beside));
    let size = hi - lo;
    let cell = finest.max((size.x * size.y / if ops.iter().any(|o| matches!(o.kind, Kind::Clear { even: true, .. })) { 3.0e6 } else { 6.0e6 }).sqrt());
    let dims = [(size.x / cell).ceil() as usize, (size.y / cell).ceil() as usize];
    let material = cam::tops(&held.stock, lo, cell, dims);
    let z: Vec<f64> = material.iter().map(|z| z.max(stock[0].z)).collect();
    let top = z.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    (dims, material, Field { lo, cell, nx: dims[0], ny: dims[1], z, top })
}

/// What a tab bridges, as it has to stand: from the wall over the cut and on into the stock beyond. A cell less at the sides.
fn bridge(f: &Field, t: &Tab) -> Vec<usize> {
    let far = t.half() + t.r + t.off + t.width;
    let (lo, hi) = (((t.at - DVec2::splat(far) - f.lo) / f.cell).floor().max(DVec2::ZERO), ((t.at + DVec2::splat(far) - f.lo) / f.cell).ceil());
    let mut out = Vec::new();
    for j in lo.y as usize..(hi.y.max(0.0) as usize).min(f.ny) {
        for i in lo.x as usize..(hi.x.max(0.0) as usize).min(f.nx) {
            let p = f.lo + DVec2::new(i as f64 + 0.5, j as f64 + 0.5) * f.cell - t.at;
            if p.dot(t.along).abs() < t.width / 2.0 - f.cell && p.dot(t.out) > f.cell - t.off && p.dot(t.out) < t.r + t.width / 2.0 {
                out.push(j * f.nx + i);
            }
        }
    }
    out
}

/// How many pieces of the part no clamp holds any more: neither it nor anything it hangs on touches one. `z` is what stands,
/// with what holds it (`grip`) in it.
fn cut_off(f: &Field, part: &[f64], material: &[f64], grip: &[f64], floor: f64) -> usize {
    let (nx, ny) = (f.nx, f.ny);
    let stands: Vec<bool> = (0..nx * ny).map(|c| f.z[c] > floor + 0.01 && material[c] > floor).collect();
    // a jaw stands beside the stock, a clamp on it; what only lies under it does not hold it
    let holds: Vec<f64> = grip.iter().map(|g| if *g > floor + 0.01 { 1.0 } else { 0.0 }).collect();
    let near = cam::spread(&holds, nx, ny, 2.0, false, 0.0);
    let mut seen = vec![false; nx * ny];
    let fill = |from: Vec<usize>, seen: &mut Vec<bool>| -> usize {
        let (mut todo, mut on) = (from, 0);
        while let Some(c) = todo.pop() {
            if seen[c] || !stands[c] {
                continue;
            }
            seen[c] = true;
            on += (part[c] > f64::NEG_INFINITY) as usize;
            let (i, j) = (c % nx, c / nx);
            for b in j.saturating_sub(1)..=(j + 1).min(ny - 1) {
                for a in i.saturating_sub(1)..=(i + 1).min(nx - 1) {
                    todo.push(b * nx + a);
                }
            }
        }
        on
    };
    fill((0..nx * ny).filter(|c| near[*c] > 0.0).collect(), &mut seen);
    // (a cell or two on an edge are no piece)
    let least = (1.0 / (f.cell * f.cell)).ceil().min(100.0) as usize;
    (0..nx * ny).filter(|c| part[*c] > f64::NEG_INFINITY && stands[*c] && !seen[*c]).collect::<Vec<_>>().into_iter().filter(|c| !seen[*c] && fill(vec![*c], &mut seen) >= least).count()
}

/// The lowest that stands of a tab.
fn stands_of(f: &Field, t: &Tab, stock: &[f64]) -> f64 {
    let cells = bridge(f, t);
    cells.iter().map(|c| f.z[*c].min(stock[*c])).min_by(f64::total_cmp).unwrap_or(f64::NEG_INFINITY)
}

/// An operation's place in the list, and what is to be known of it.
type Note = (usize, String);

/// Follows the programs through the stock, one after the other. An error says what must not
/// happen, and where.
fn follow(held: &Held, ops: &[Operation], drilled: &[Vec<(DVec2, f64)>], tabs: &[Vec<Tab>], texts: &[(String, Vec<(usize, usize)>)], stock: [DVec3; 2], stop: &AtomicBool) -> Result<(Left, Vec<Option<f64>>, Option<Note>), String> {
    let (dims, material, mut field) = grid(held, ops, stock);
    let ([nx, ny], lo, cell, floor) = (dims, field.lo, field.cell, stock[0].z);
    // a hair smaller, as a wall right on the edge of a cell is a matter of the last digit
    let part = cam::tops(&held.part, lo, cell, dims);
    let holds = held.fixtures.as_ref().map(|f| cam::tops(f, lo, cell, dims));
    // what holds the part is in the way like material, and comes off again at the end
    if let Some(h) = &holds {
        field.z.iter_mut().zip(h).for_each(|(z, h)| *z = z.max(*h));
        field.top = field.z.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    }
    let side = 2.0 * MillSettings::default().cell;
    let mut kept = cam::shrunk(&part, nx, ny, side / cell);
    // before anything is cut
    let loose = (side.max(1.5 * held.about) / cell).max(1.0);
    let missing = |part: &[f64], stock: &[f64]| part.iter().zip(stock).filter(|(p, _)| **p > f64::NEG_INFINITY).map(|(p, m)| p - m).fold(0.0, f64::max);
    let below = |m: &TriMesh| {
        let mut m = m.clone();
        m.positions.iter_mut().for_each(|p| p[2] = -p[2]);
        cam::tops(&m, lo, cell, dims)
    };
    let short = missing(&cam::shrunk(&part, nx, ny, loose), &material).max(missing(&cam::shrunk(&below(&held.part), nx, ny, loose), &below(&held.stock)));
    if short > 0.05 {
        return Err(if short.is_finite() { format!("the stock does not hold the whole part: up to {short:.2} mm are missing") } else { "the stock does not hold the whole part: some of it lies beside".into() });
    }
    // what little was missing before the first cut is no cut's doing
    kept.iter_mut().zip(&material).for_each(|(p, m)| *p = p.min(*m));
    let mut gripped = holds.as_ref().map(|h| cam::shrunk(h, nx, ny, side / cell));
    let mut gouge = 0.0f64;
    let mut contacts_of: Vec<Option<f64>> = vec![None; ops.len()];
    let mut loose: Option<Note> = None;
    for (n, (text, from)) in texts.iter().enumerate() {
        let file = if texts.len() > 1 { format!("program {}, ", n + 1) } else { String::new() };
        let mut machine = Machine { at: DVec3::new(lo.x, lo.y, f64::INFINITY), rapid: true };
        let (mut marks, mut helix): (Vec<Mark>, bool) = (Vec::new(), false);
        let mut by = vec![0u32; nx * ny];
        let mut crashes: Vec<Crash> = Vec::new();
        let lines: Vec<&str> = text.lines().collect();
        for (k, line) in lines.iter().enumerate() {
            if stop.load(Relaxed) {
                return Err(STOPPED.into());
            }
            let op = from.iter().rev().find(|f| f.0 <= k + 1).map(|f| f.1);
            // before the first operation nothing moves
            let o = &ops[op.unwrap_or(from[0].1)];
            let tool = Shape { r: o.cutter.diameter / 2.0, ball: o.cutter.kind == CutterKind::BallEnd };
            // (nothing to do there, but an operation may end with it)
            let line = if line.starts_with('%') || line.starts_with('O') { "" } else { *line };
            if op.is_some_and(|op| matches!(ops[op].kind, Kind::Clear { even: true, .. })) {
                let (first, last) = (from.iter().rev().find(|f| f.0 <= k + 1).map_or(0, |f| f.0 - 1), from.iter().find(|f| f.0 > k + 1).map_or(lines.len(), |f| f.0 - 1));
                // the longer it is the more at once, but a copy of the material is not for nothing
                let parts = ((last - first) / 500 + 1).min(std::thread::available_parallelism().map_or(1, |n| n.get())).min(8);
                if marks.is_empty() || k >= first + (last - first) * marks.len() / parts {
                    marks.push(Mark { line: k, machine: Machine { ..machine }, field: field.clone(), helix });
                }
                helix = in_helix(line, helix);
            }
            machine.line(&mut field, k as u32 + 1, line, tool, &|_| None, &mut by, &mut crashes)?;
            // looked at when an operation ends, so that its own exactness counts
            let ends = from.iter().any(|f| f.0 == k + 2) || k + 1 == lines.len();
            if !ends {
                continue;
            }
            if let (Some(op), Kind::Clear { stepover, .. }, false) = (op, &o.kind, marks.is_empty()) {
                let asked = even::contact_of(*stepover);
                let most = contacts(std::mem::take(&mut marks), k + 1, &lines, &field.z, tool, asked, stop).map_err(|(at, e)| match at {
                    Some((k, most)) => format!("{}: {file}line {} ({}) has the cutter in material over {:.0} degrees, and {:.0} were asked for", o.name, k + 1, lines[k].trim(), most.to_degrees(), asked.to_degrees()),
                    None => e,
                })?;
                contacts_of[op] = Some(contacts_of[op].unwrap_or(0.0).max(most));
            }
            let name = &o.name;
            if let Some(c) = crashes.iter().max_by(|a, b| a.depth.total_cmp(&b.depth)) {
                return Err(format!("{name}: {file}line {} ({}) is a rapid move {:.2} mm deep into {}", c.line, c.text, c.depth, if holds.is_some() { "the material or what holds it" } else { "the material" }));
            }
            // heights are written to a thousandth; a finish keeps to its own tolerance
            let deep = 6e-4 + if let Kind::Finish { tolerance, .. } = o.kind { tolerance + 0.01 } else { 0.0 };
            let worst = |what: &[f64], hair: bool| {
                let holes = &drilled[op.unwrap_or(from[0].1)];
                (0..nx * ny)
                    .filter(|c| what[*c] > f64::NEG_INFINITY && what[*c] - field.z[*c] > deep)
                    .filter(|c| {
                        // a drill in a hole of its size may take a hair off the wall, but off a clamp nothing
                        if !hair {
                            return true;
                        }
                        let p = lo + DVec2::new(((c % nx) as f64 + 0.5) * cell, ((c / nx) as f64 + 0.5) * cell);
                        !holes.iter().any(|h| (h.0 - p).length() <= h.1.max(o.cutter.diameter) / 2.0 + 0.1)
                    })
                    .map(|c| (what[c] - field.z[c], c))
                    .max_by(|a, b| a.0.total_cmp(&b.0))
            };
            for (what, into, hair) in [(Some(&kept), "the part", true), (gripped.as_ref(), "what holds it", false)] {
                if let Some((d, c)) = what.and_then(|w| worst(w, hair)) {
                    let at = by[c] as usize;
                    return Err(format!("{name}: {file}line {at} ({}) cuts {d:.2} mm into {into}", lines.get(at.wrapping_sub(1)).unwrap_or(&"").trim()));
                }
            }
            gouge = (0..nx * ny).filter(|c| kept[*c] > f64::NEG_INFINITY).map(|c| kept[c] - field.z[c]).fold(gouge, f64::max);
            // the tabs stand, those of the operations before as well
            let now = op.unwrap_or(from[0].1);
            for (of, t) in tabs[..=now].iter().enumerate().flat_map(|(of, l)| l.iter().map(move |t| (of, t))) {
                let stands = stands_of(&field, t, &material);
                if stands < t.top - 0.01 {
                    let at = format!("the tab at X{:.1} Y{:.1}", t.at.x, t.at.y);
                    return Err(if of == now {
                        format!("{name}: {at} has nothing to hang on: {}. An operation before took the stock round the part away, or there was none", if stands > floor + 0.01 { format!("the stock is only {:.2} mm high there", stands - floor) } else { "there is no stock left beside the cut".into() })
                    } else {
                        format!("{name}: {file}it cuts {at} away, which {} left standing", ops[of].name)
                    });
                }
            }
            if let (Some(h), None) = (&holds, &loose) {
                let pieces = cut_off(&field, &part, &material, h, floor);
                if pieces > 0 {
                    loose = Some((now, format!("cuts {} off from what is clamped: no clamp holds {} from then on. Tabs would, or hold it from below, with tape or vacuum", if pieces == 1 { "the part".to_string() } else { format!("{pieces} pieces of the part") }, if pieces == 1 { "it" } else { "them" })));
                }
            }
            // what this operation may take is not held against the next, which may take less
            for part in std::iter::once(&mut kept).chain(gripped.as_mut()) {
                part.iter_mut().zip(&field.z).for_each(|(p, z)| *p = p.min(*z));
            }
        }
    }
    for (n, (text, _)) in texts.iter().enumerate() {
        cam::turns(text).map_err(|e| if texts.len() > 1 { format!("program {}, {e}", n + 1) } else { e })?;
    }
    let thinnest = ops.iter().filter(|o| matches!(o.kind, Kind::Clear { .. })).map(|o| o.cutter.diameter / 2.0).fold(f64::INFINITY, f64::min);
    let mut uncut = None;
    if thinnest.is_finite() {
        let deepest = part.iter().copied().filter(|z| z.is_finite()).fold(f64::INFINITY, f64::min).min(bounds(&held.part)[0].z).max(floor);
        let mut solid: Vec<f64> = part.iter().map(|p| p.max(deepest)).collect();
        if let Some(f) = &held.fixtures {
            let far = cam::spread(&cam::tops(f, lo, cell, dims), nx, ny, CLEAR / cell + 1.0, false, f64::NEG_INFINITY);
            solid.iter_mut().zip(far).for_each(|(s, h)| *s = s.max(h + CLEAR));
        }
        let best = cam::reachable(&solid, nx, ny, thinnest / cell, side / cell, deepest);
        // tabs stand on purpose, and what was beside one was not in reach of the cutter
        let mut meant = vec![false; nx * ny];
        for t in tabs.iter().flatten() {
            for (c, m) in meant.iter_mut().enumerate() {
                let p = lo + DVec2::new((c % nx) as f64 + 0.5, (c / nx) as f64 + 0.5) * cell - t.at;
                *m |= p.dot(t.along).abs() < t.half() + cell && p.dot(t.out).abs() < t.off + t.r + t.width;
            }
        }
        let left = field.z.iter().zip(&best).zip(&material).zip(&meant).filter(|((_, m), on)| **m > floor && !**on).map(|(((z, b), _), _)| z - b).fold(0.0, f64::max);
        uncut = Some(left);
    }
    if holds.is_some() {
        // nothing but stock is left
        field.z.iter_mut().zip(&material).for_each(|(z, m)| *z = z.min(m.max(floor)));
    }
    let rest = field.z.iter().zip(&part).filter(|(_, p)| **p > f64::NEG_INFINITY).map(|(z, p)| z - p).fold(0.0, f64::max);
    Ok((Left { field, low: floor, gouge, rest, uncut, cleared: None }, contacts_of, loose))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(held: &Held, ops: &[Operation], wcs: u8, post: Post, head: &[String]) -> Result<Work, String> {
        super::work(held, ops, wcs, post, head, &AtomicBool::new(false))
    }

    fn cutter(kind: CutterKind, diameter: f64, number: u32) -> LibTool {
        LibTool { name: format!("{diameter} mm"), kind, diameter, flutes: 2, flute_length: 40.0, stickout: 0.0, carbide: true, number }
    }
    fn op(name: &str, cutter: LibTool, kind: Kind) -> Operation {
        Operation { name: name.into(), cutter, rpm: 12000.0, feed: 800.0, plunge: 200.0, kind }
    }
    fn clear(d: f64, n: u32) -> Operation {
        op("Clear", cutter(CutterKind::FlatEnd, d, n), Kind::Clear { even: false, stepover: 0.4, stepdown: 2.0, leave: 0.3, bottom: None })
    }
    fn walls(d: f64, n: u32) -> Operation {
        op("Walls", cutter(CutterKind::FlatEnd, d, n), Kind::Walls { stepdown: 3.0, leave: 0.0, bottom: None, tabs: None })
    }
    fn v(x: f64, y: f64, z: f64) -> DVec3 {
        DVec3::new(x, y, z)
    }
    fn all(parts: &[TriMesh]) -> TriMesh {
        let mut m = TriMesh::default();
        for p in parts {
            let first = m.positions.len() as u32;
            m.positions.extend(&p.positions);
            m.indices.extend(p.indices.iter().map(|i| i + first));
        }
        m
    }
    /// Turned half over about X, as a part is turned in a vice.
    fn over(m: &TriMesh) -> TriMesh {
        let mut m = m.clone();
        m.positions.iter_mut().for_each(|p| *p = [p[0], -p[1], -p[2]]);
        m
    }
    fn volume(m: &TriMesh) -> f64 {
        m.indices.chunks_exact(3).map(|t| { let [a, b, c] = [0, 1, 2].map(|k| DVec3::from(m.positions[t[k] as usize].map(f64::from))); a.dot(b.cross(c)) / 6.0 }).sum()
    }
    /// A step: 40 x 30, 5 high on the left and 12 on the right.
    fn step() -> TriMesh {
        all(&[block(v(0.0, 0.0, 0.0), v(20.0, 30.0, 5.0)), block(v(20.0, 0.0, 0.0), v(40.0, 30.0, 12.0))])
    }
    fn held(part: TriMesh, stock: TriMesh) -> Held {
        Held { part, stock, fixtures: None, clearance: 5.0, about: 0.0, cleared: None }
    }
    fn why(r: Result<Work, String>) -> String {
        r.map(|w| w.programs[0].text.clone()).unwrap_err()
    }
    /// Where a program goes: from, to, and whether it is a rapid move. Read by itself.
    fn moves(text: &str) -> Vec<(DVec3, DVec3, bool)> {
        let (mut at, mut rapid, mut out) = (v(0.0, 0.0, 1e3), true, vec![]);
        for l in text.lines().filter(|l| l.starts_with("G0 ") || l.starts_with("G1 ")) {
            rapid = l.starts_with("G0") || (rapid && !l.starts_with("G1"));
            let mut to = at;
            for w in l.split_whitespace().skip(1) {
                let n: f64 = w[1..].parse().unwrap();
                match &w[..1] { "X" => to.x = n, "Y" => to.y = n, "Z" => to.z = n, _ => {} }
            }
            out.push((at, to, rapid));
            at = to;
        }
        out
    }

    #[test]
    fn a_setup_leaves_the_part() {
        let stock = block(v(-4.0, -4.0, 0.0), v(44.0, 34.0, 13.0));
        let h = held(step(), stock);
        for post in Post::ALL {
            let w = work(&h, &[clear(6.0, 1), walls(6.0, 1)], 55, post, &["Setup 1 (top)".into()]).unwrap();
            assert!(w.left.gouge < 1e-3 && w.left.rest < 1e-3, "{:?} {}", w.left.gouge, w.left.rest);
            // and nothing round it, but for the corners of cells
            assert!((w.left.volume() - volume(&step())).abs() < 0.01 * volume(&step()), "{}", w.left.volume());
            let [p] = &w.programs[..] else { panic!("one cutter, one program") };
            assert!(p.text.contains("\nG55\n") && p.text.to_lowercase().contains("(setup 1 _top_)"), "{}", &p.text[..300]);
            assert_eq!((p.text.matches("M6").count(), p.text.matches("M30").count() + p.text.matches("M2\n").count()), ((post == Post::Fanuc) as usize, 1));
            assert_eq!((w.done.len(), p.ops.clone()), (2, vec![0, 1]));
        }
    }

    #[test]
    fn cutters_are_changed_or_get_a_file_each() {
        let hole = {
            // a plate with a square hole's worth of corners would do, a round one is wanted
            let mut m = TriMesh::default();
            let n = 64u32;
            for z in [0.0f32, 6.0] {
                for k in 0..n {
                    let (s, c) = (std::f32::consts::TAU * k as f32 / n as f32).sin_cos();
                    m.positions.push([15.0 + 2.5 * c, 15.0 + 2.5 * s, z]);
                    let f = 15.0 / c.abs().max(s.abs());
                    m.positions.push([15.0 + f * c, 15.0 + f * s, z]);
                }
            }
            for k in 0..n {
                let (a, b) = (2 * k, 2 * ((k + 1) % n));
                let up = 2 * n;
                m.indices.extend([a, b, b + 1, a, b + 1, a + 1, up + a, up + b + 1, up + b, up + a, up + a + 1, up + b + 1]);
                m.indices.extend([a, up + a, up + b, a, up + b, b, a + 1, b + 1, up + b + 1, a + 1, up + b + 1, up + a + 1]);
            }
            m
        };
        let h = held(hole, block(v(-3.0, -3.0, 0.0), v(33.0, 33.0, 6.5)));
        let ops = [clear(6.0, 1), op("Holes", cutter(CutterKind::Drill, 5.0, 7), Kind::Drill { largest: None, peck: 2.0 }), walls(6.0, 1)];
        let w = work(&h, &ops, 54, Post::LinuxCnc, &[]).unwrap();
        assert_eq!((w.programs.len(), w.programs[0].cutters.clone(), w.done[1].holes), (1, vec![1, 7, 1], 1));
        assert!(["T1 M6", "T7 M6", "G43 H7"].iter().all(|t| w.programs[0].text.contains(t)));
        assert!(w.left.rest < 1e-3, "{}", w.left.rest);
        // a machine without a changer gets three, each whole
        let w = work(&h, &ops, 54, Post::Grbl, &[]).unwrap();
        assert_eq!(w.programs.iter().map(|p| p.cutters[0]).collect::<Vec<_>>(), [1, 7, 1]);
        assert!(w.programs.iter().all(|p| p.text.contains("G21 G90") && p.text.ends_with("M30\n") && !p.text.contains(" M6") && !p.text.contains("G83")));
        // the machine tells cutters by their numbers
        let e = why(work(&h, &[clear(6.0, 1), walls(3.0, 1)], 54, Post::Fanuc, &[]));
        assert!(e.contains("different cutters with one number"), "{e}");
        let e = why(work(&h, &[op("Holes", cutter(CutterKind::Drill, 8.0, 7), Kind::Drill { largest: None, peck: 2.0 })], 54, Post::Fanuc, &[]));
        assert!(e.contains("Holes: there is no upright round hole for a drill of 8 mm"), "{e}");
    }

    #[test]
    fn the_cutter_keeps_clear_of_clamps() {
        let stock = block(v(-4.0, -4.0, 0.0), v(44.0, 34.0, 13.0));
        // one beside the stock and higher than it, one on it
        let clamps = [(v(-20.0, 10.0, 0.0), v(-4.5, 20.0, 30.0)), (v(42.0, 12.0, 0.0), v(60.0, 18.0, 16.0))];
        let h = Held { fixtures: Some(all(&clamps.map(|(a, b)| block(a, b)))), ..held(step(), stock) };
        let finish = op("Over", cutter(CutterKind::BallEnd, 6.0, 2), Kind::Finish { stepover: 1.0, along_y: false, tolerance: 0.01, steep: None });
        let w = work(&h, &[clear(6.0, 1), walls(6.0, 1), finish], 54, Post::Generic, &[]).unwrap();
        let mut near = f64::INFINITY;
        let text = &w.programs[0].text;
        let ball = moves(&text[..text.find("(Over").unwrap()]).len();
        for (k, (a, b, _)) in moves(text).into_iter().enumerate() {
            let n = ((b - a).length() / 0.2).ceil().max(1.0) as usize;
            for p in (0..=n).map(|k| a.lerp(b, k as f64 / n as f64)) {
                for (lo, hi) in clamps {
                    // how far the cutter's shaft, straight up from its tip, is from the clamp
                    let middle = p + v(0.0, 0.0, 3.0);
                    let out = (lo - middle).max(middle - hi).max(DVec3::ZERO);
                    if k >= ball {
                        near = near.min(out.length() - 3.0);
                        continue;
                    }
                    let out = (lo - p).max(p - hi).max(DVec3::ZERO);
                    near = near.min(if p.z >= hi.z { p.z - hi.z + out.truncate().length() } else { out.truncate().length() - 3.0 });
                }
            }
        }
        assert!(near > CLEAR - 0.15, "{near}");
        assert!(w.left.gouge < 0.02, "{}", w.left.gouge);
    }

    #[test]
    fn the_second_side_starts_from_what_the_first_left() {
        // a plate with a pocket from above and one from below
        let part = all(&[
            block(v(0.0, 0.0, 4.0), v(40.0, 30.0, 6.0)),
            block(v(0.0, 0.0, 6.0), v(10.0, 30.0, 10.0)),
            block(v(30.0, 0.0, 6.0), v(40.0, 30.0, 10.0)),
            block(v(0.0, 0.0, 0.0), v(40.0, 8.0, 4.0)),
            block(v(0.0, 22.0, 0.0), v(40.0, 30.0, 4.0)),
        ]);
        let ops = [clear(6.0, 1), walls(6.0, 1)];
        let first = work(&held(part.clone(), block(v(-4.0, -4.0, 0.0), v(44.0, 34.0, 11.0))), &ops, 54, Post::Generic, &[]).unwrap();
        let left = first.left.mesh();
        // closed, and as much as is there
        assert!((volume(&left) - first.left.volume()).abs() < 0.001 * first.left.volume(), "{} {}", volume(&left), first.left.volume());
        assert!(first.left.volume() > volume(&part) + 40.0 * 14.0 * 4.0 * 0.98);
        let second = work(&Held { about: first.left.exact(), cleared: first.left.cleared, ..held(over(&part), over(&left)) }, &ops, 54, Post::Generic, &[]).unwrap();
        assert!(second.left.rest < 1e-3 && second.left.gouge < 1e-3, "{} {}", second.left.rest, second.left.gouge);
        // a stock without what the part needs is found out
        let e = why(work(&held(over(&part), over(&step())), &ops, 54, Post::Generic, &[]));
        assert!(e.contains("does not hold the whole part") || e.contains("not inside the stock"), "{e}");
    }

    #[test]
    fn a_second_clearing_takes_only_the_rest() {
        // a pocket with a slot of 4 mm at its end
        let part = all(&[
            block(v(0.0, 0.0, 0.0), v(60.0, 30.0, 4.0)),
            block(v(0.0, 0.0, 4.0), v(60.0, 5.0, 10.0)),
            block(v(0.0, 25.0, 4.0), v(60.0, 30.0, 10.0)),
            block(v(0.0, 5.0, 4.0), v(5.0, 25.0, 10.0)),
            block(v(35.0, 5.0, 4.0), v(60.0, 13.0, 10.0)),
            block(v(35.0, 17.0, 4.0), v(60.0, 25.0, 10.0)),
            block(v(55.0, 13.0, 4.0), v(60.0, 17.0, 10.0)),
        ]);
        let h = held(part, block(v(-4.0, -4.0, 0.0), v(64.0, 34.0, 11.0)));
        let thin = |leave| op("Rest", cutter(CutterKind::FlatEnd, 3.0, 2), Kind::Clear { even: false, stepover: 0.4, stepdown: 2.0, leave, bottom: None });
        let minutes = |ops: &[Operation]| {
            let w = work(&h, ops, 54, Post::Generic, &[]).unwrap();
            assert!(w.left.uncut.unwrap() < 0.02 && w.left.gouge < 1e-3, "{:?}", w.left.uncut);
            (w.done[w.done.len() - 1].stats.time_min, w.left.rest)
        };
        let (alone, best) = minutes(&[thin(0.3)]);
        let (rest, same) = minutes(&[clear(8.0, 1), thin(0.3)]);
        assert!(rest < 0.2 * alone && (same - best).abs() < 1e-6, "{rest} of {alone} min; {same} and {best} left");
        // told to leave less than the one before, it goes everywhere: a sliver is too thin to see
        assert!(minutes(&[clear(8.0, 1), thin(0.29)]).0 > 0.9 * alone);
        // the same again has nothing to do, and says so
        let w = work(&h, &[thin(0.3), thin(0.3)], 54, Post::Generic, &[]).unwrap();
        assert!(w.done[1].lines.is_empty() && w.done[1].notes[0].contains("nothing to take away"), "{:?}", w.done[1].notes);
    }

    /// How long a large part takes: `cargo test --release -- --ignored how_long`.
    #[test]
    #[ignore]
    fn how_long_a_large_part_takes() {
        let mut parts = vec![block(v(0.0, 0.0, 0.0), v(400.0, 300.0, 10.0))];
        for k in 0..60 {
            let (x, y) = ((k % 10) as f64 * 40.0 + 5.0, (k / 10) as f64 * 50.0 + 5.0);
            parts.push(block(v(x, y, 10.0), v(x + 20.0, y + 30.0, 15.0 + (k % 7) as f64 * 2.0)));
        }
        let h = held(all(&parts), block(v(-5.0, -5.0, 0.0), v(405.0, 305.0, 30.0)));
        let t = std::time::Instant::now();
        let w = work(&h, &[clear(10.0, 1), walls(6.0, 2)], 54, Post::Generic, &[]).unwrap();
        println!("{:?}, {} lines", t.elapsed(), w.programs[0].text.lines().count());
        let t = std::time::Instant::now();
        let turned = Held { about: w.left.exact(), cleared: w.left.cleared, ..held(over(&h.part), over(&w.left.mesh())) };
        work(&turned, &[clear(10.0, 1), walls(6.0, 2)], 54, Post::Generic, &[]).unwrap();
        println!("the other side: {:?}", t.elapsed());
        // and one of very many triangles
        let hills = hills(400, 200.0);
        println!("{} triangles", hills.indices.len() / 3);
        let h = held(hills, block(v(-3.0, -3.0, 0.0), v(203.0, 203.0, 26.0)));
        let over = op("Over", cutter(CutterKind::BallEnd, 6.0, 3), Kind::Finish { stepover: 0.5, along_y: false, tolerance: 0.01, steep: None });
        let round = op("Round", over.cutter.clone(), Kind::Finish { stepover: 0.5, along_y: false, tolerance: 0.01, steep: Some(0.5) });
        for ops in [vec![clear(8.0, 1)], vec![walls(6.0, 2)], vec![over.clone()], vec![round], vec![clear(8.0, 1), walls(6.0, 2), over]] {
            let t = std::time::Instant::now();
            let w = work(&h, &ops, 54, Post::Generic, &[]).unwrap();
            println!("LONG {:?}: {:.1} s, {} lines", ops.iter().map(|o| &o.name).collect::<Vec<_>>(), t.elapsed().as_secs_f64(), w.programs[0].text.lines().count());
        }
    }

    /// Hills on a square of that side, on a flat bottom: `n` by `n` cells of two triangles.
    fn hills(n: u32, side: f64) -> TriMesh {
        let mut m = TriMesh::default();
        let at = |k: u32| k as f64 / n as f64;
        let high = |x: f64, y: f64| 14.0 + 5.0 * (x * 17.0).sin() * (y * 13.0).cos() + 3.0 * (x * 41.0 + y * 23.0).sin();
        for top in [false, true] {
            for j in 0..=n {
                for i in 0..=n {
                    m.positions.push([(at(i) * side) as f32, (at(j) * side) as f32, if top { high(at(i), at(j)) as f32 } else { 0.0 }]);
                }
            }
        }
        let (w, up) = (n + 1, (n + 1) * (n + 1));
        for j in 0..n {
            for i in 0..n {
                let (a, b, c, d) = (j * w + i, j * w + i + 1, (j + 1) * w + i + 1, (j + 1) * w + i);
                m.indices.extend([a, c, b, a, d, c, up + a, up + b, up + c, up + a, up + c, up + d]);
            }
        }
        for k in 0..n {
            for (a, b) in [(k, k + 1), (k * w + n, (k + 1) * w + n), (n * w + k + 1, n * w + k), ((k + 1) * w, k * w)] {
                m.indices.extend([a, b, up + b, a, up + b, up + a]);
            }
        }
        m
    }

    /// The angle of contact, worked out apart from all else: the places the cutter has been are
    /// kept as a list, and a point is in material when it is in the stock and near none of them.
    fn contacts(text: &str, r: f64, stock: [DVec3; 2]) -> Vec<f64> {
        let mut been: Vec<(DVec2, DVec2, f64)> = vec![];
        let mut all = vec![];
        // the helix is in full material by its nature: only what comes after counts
        let mut helix = false;
        let mut lines = text.lines().filter(|l| l.starts_with("G0 ") || l.starts_with("G1 ") || l.starts_with("(helix") || l.starts_with("(even"));
        for (a, b, rapid) in moves(text) {
            loop {
                let l = lines.next().unwrap();
                if l.starts_with('G') {
                    break;
                }
                helix = l.starts_with("(helix");
            }
            let way = (b - a).truncate();
            if !rapid && !helix && a.z == b.z && way.length() > 1e-6 {
                let (lo, hi) = (a.min(b).truncate() - DVec2::splat(2.1 * r), a.max(b).truncate() + DVec2::splat(2.1 * r));
                let been: Vec<_> = been.iter().filter(|(c, d, y)| *y <= a.z + 1e-6 && c.min(*d).cmple(hi).all() && c.max(*d).cmpge(lo).all()).collect();
                let near = |q: DVec2, z: f64, ahead: DVec2| been.iter().any(|(c, d, y)| { let l = *d - *c; let t = ((q - *c).dot(l) / l.length_squared().max(1e-12)).clamp(0.0, 1.0); *y <= z + 1e-6 && (*c + l * t - q).length() < r + 0.03 }) || (q - ahead).length() < r;
                let n = (way.length() / 1.0).ceil().max(1.0) as usize;
                for k in 1..=n {
                    let p = a.truncate() + way * (k as f64 / n as f64);
                    let hits = (0..90).filter(|i| { let u = DVec2::from_angle((*i as f64 * 2.0 - 89.0).to_radians()).rotate(way.normalize()); let q = p + u * (r + 0.06); q.x > stock[0].x && q.y > stock[0].y && q.x < stock[1].x && q.y < stock[1].y && !near(q, a.z, p) && ![0.02, 0.1].iter().all(|back| near(q, a.z, p - way.normalize() * *back)) }).count();
                    all.push(hits as f64 * 2.0);
                }
            }
            been.push((a.truncate(), b.truncate(), a.z.max(b.z)));
        }
        all
    }

    #[test]
    fn an_even_load_is_kept_and_clears_as_well() {
        let plate = all(&[
            block(v(0.0, 0.0, 0.0), v(50.0, 40.0, 3.0)),
            block(v(0.0, 0.0, 3.0), v(50.0, 6.0, 9.0)),
            block(v(0.0, 34.0, 3.0), v(50.0, 40.0, 9.0)),
            block(v(0.0, 6.0, 3.0), v(6.0, 34.0, 9.0)),
            block(v(44.0, 6.0, 3.0), v(50.0, 34.0, 9.0)),
            block(v(22.0, 16.0, 3.0), v(30.0, 24.0, 7.0)),
        ]);
        let stock = block(v(-6.0, -6.0, 0.0), v(56.0, 46.0, 10.0));
        let h = held(plate, stock.clone());
        for so in [0.15, 0.25] {
            let even = |even| op("Clear", cutter(CutterKind::FlatEnd, 6.0, 1), Kind::Clear { even, stepover: so, stepdown: 5.0, leave: 0.2, bottom: None });
            let t = std::time::Instant::now();
            let w = work(&h, &[even(true)], 54, Post::Generic, &[]).unwrap();
            let took = t.elapsed();
            let rounds = work(&h, &[even(false)], 54, Post::Generic, &[]).unwrap();
            let asked = crate::even::contact_of(so).to_degrees();
            let apart = contacts(&w.programs[0].text, 3.0, bounds(&stock));
            let worst = apart.iter().copied().fold(0.0, f64::max);
            let old = contacts(&rounds.programs[0].text, 3.0, bounds(&stock)).into_iter().fold(0.0, f64::max);
            let measured = w.done[0].contact.unwrap().to_degrees();
            println!("EVEN {so}: asked {asked:.0}, measured {measured:.0}, apart {worst:.0}, in rounds {old:.0} degrees; {:.1} min and {:.1} in rounds; left {:?} and {:?}; {took:?}", w.done[0].stats.time_min, rounds.done[0].stats.time_min, w.left.uncut, rounds.left.uncut);
            assert!(measured <= asked && measured > 0.7 * asked, "{measured} of {asked}");
            assert!(worst <= asked + 2.0 && (worst - measured).abs() < 6.0, "{worst}, not {measured}");
            assert!(old > 150.0 && rounds.done[0].contact.is_none(), "{old}");
            // it takes as much but for the last of the corners
            assert!(w.left.volume() - rounds.left.volume() < 40.0, "{} and {}", w.left.volume(), rounds.left.volume());
            // straight across the pocket is not within it, however little it is spoiled
            let text = &w.programs[0].text;
            let from = vec![(text.lines().position(|l| l.starts_with("(Clear")).unwrap() + 1, 0)];
            let tried = |t: String| follow(&h, &[even(true)], &[vec![]], &[vec![]], &[(t, from.clone())], bounds(&stock), &AtomicBool::new(false)).map(|f| f.1[0].unwrap());
            assert_eq!(tried(text.clone()), Ok(w.done[0].contact.unwrap()));
            let start = text.lines().position(|l| l.starts_with("(even load")).unwrap() + 1;
            let mut lines: Vec<&str> = text.lines().collect();
            lines.insert(start, "G1 X25.000 Y12.000");
            let e = tried(lines.join("\n")).unwrap_err();
            assert!(e.contains(&format!("line {} (G1 X25.000 Y12.000)", start + 1)) && e.contains(&format!("and {asked:.0} were asked for")), "{e}");
        }
    }

    #[test]
    fn a_smaller_cutter_with_an_even_load_takes_only_what_is_left() {
        let plate = all(&[
            block(v(0.0, 0.0, 0.0), v(40.0, 30.0, 3.0)),
            block(v(0.0, 0.0, 3.0), v(40.0, 6.0, 8.0)),
            block(v(0.0, 24.0, 3.0), v(40.0, 30.0, 8.0)),
            block(v(0.0, 6.0, 3.0), v(6.0, 24.0, 8.0)),
            block(v(34.0, 6.0, 3.0), v(40.0, 24.0, 8.0)),
        ]);
        let h = held(plate, block(v(0.0, 0.0, 0.0), v(40.0, 30.0, 8.0)));
        let even = |d, n| op(&format!("Clear {n}"), cutter(CutterKind::FlatEnd, d, n), Kind::Clear { even: true, stepover: 0.25, stepdown: 5.0, leave: 0.0, bottom: None });
        let one = work(&h, &[even(8.0, 1)], 54, Post::Generic, &[]).unwrap();
        let both = work(&h, &[even(8.0, 1), even(3.0, 2)], 54, Post::Generic, &[]).unwrap();
        let alone = work(&h, &[even(3.0, 2)], 54, Post::Generic, &[]).unwrap();
        // in the end there is the part, and in the four corners what a radius of 1.5 mm leaves
        let ideal = |r: f64| 40.0 * 30.0 * 8.0 - 28.0 * 18.0 * 5.0 + (4.0 - PI) * r * r * 5.0;
        let (first, last) = (one.left.volume() - ideal(4.0), both.left.volume() - ideal(1.5));
        println!("EVEN over the ideal: {first:.1} and {last:.1} mm3, {:.0} mm with the small one after the large, {:.0} alone", both.done[1].stats.length, alone.done[0].stats.length);
        assert!((0.0..40.0).contains(&first) && (-2.0..10.0).contains(&last), "{first} {last}");
        let long = |w: &Work, i: usize| w.done[i].stats.length;
        assert!(long(&both, 1) < 0.2 * long(&alone, 0), "{} and {}", long(&both, 1), long(&alone, 0));
        assert!(both.done.iter().all(|d| d.contact.unwrap() <= even::contact_of(0.25)));
        // down into the pocket in a helix on every machine, those with capitals only too
        for post in Post::ALL {
            let w = work(&h, &[even(8.0, 1)], 54, post, &[]).unwrap_or_else(|e| panic!("{post:?}: {e}"));
            assert!(w.programs[0].text.to_ascii_lowercase().contains("(helix down"), "{post:?}");
            assert_eq!(w.done[0].contact, one.done[0].contact, "{post:?}");
        }
    }

    #[test]
    fn a_film_is_no_load() {
        // a finish may leave a thousandth of a millimetre: the height as it is planned and as it is
        // written stand on either side of that
        let part = block(v(0.0, 0.0, 0.0), v(40.0, 30.0, 5.0004));
        let stock = all(&[block(v(0.0, 0.0, 0.0), v(40.0, 30.0, 5.0012)), block(v(0.0, 0.0, 5.0), v(20.0, 30.0, 8.0))]);
        let even = op("Clear", cutter(CutterKind::FlatEnd, 6.0, 1), Kind::Clear { even: true, stepover: 0.2, stepdown: 5.0, leave: 0.0, bottom: None });
        let w = work(&held(part, stock), &[even], 54, Post::Generic, &[]).unwrap();
        assert!(w.done[0].contact.unwrap() <= even::contact_of(0.2) && w.left.rest < 0.005, "{:?} {}", w.done[0].contact, w.left.rest);
    }

    #[test]
    fn round_stock_has_to_hold_the_corners() {
        let part = block(v(-10.0, -10.0, 0.0), v(10.0, 10.0, 8.0));
        let at = v(0.0, 0.0, 0.0);
        let w = work(&held(part.clone(), bar(at, 29.0, 9.0)), &[clear(6.0, 1), walls(6.0, 1)], 54, Post::Generic, &[]).unwrap();
        assert!((w.left.volume() - 3200.0).abs() < 80.0, "{}", w.left.volume());
        let e = why(work(&held(part, bar(at, 24.0, 9.0)), &[clear(6.0, 1)], 54, Post::Generic, &[]));
        assert!(e.contains("the stock does not hold the whole part"), "{e}");
    }

    /// Towers at random, clamps at random on the edges, both sides.
    #[test]
    fn setups_at_random() {
        let mut x = 11u64;
        let mut dice = |n: u64| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (x >> 33) % n
        };
        let count = if std::env::var_os("CONSTRUCT_MANY").is_some() { 300 } else { 8 };
        for n in 0..count {
            let mut boxes = vec![(v(0.0, 0.0, 4.0), v(40.0, 30.0, 7.0))];
            for _ in 0..dice(7) {
                let (a, b) = (dice(30) as f64, dice(20) as f64);
                let (c, d) = (a + 3.0 + dice(8) as f64, b + 3.0 + dice(8) as f64);
                boxes.push(if dice(2) == 0 { (v(a, b, 7.0), v(c, d, 7.5 + dice(6) as f64 * 0.7)) } else { (v(a, b, 0.5 + dice(5) as f64 * 0.7), v(c, d, 4.0)) });
            }
            let part = all(&boxes.iter().map(|b| block(b.0, b.1)).collect::<Vec<_>>());
            let [lo, hi] = bounds(&part);
            let (side, above) = (1.0 + dice(6) as f64, dice(5) as f64 * 0.8);
            let stock = block(lo - v(side, side, 0.4), hi + v(side, side, above));
            let clamps: Vec<_> = (0..dice(3)).map(|_| {
                let at = dice(25) as f64;
                let far = hi.x + side;
                // on the stock or beside it
                if dice(2) == 0 { (v(far - 2.0, at, hi.z + above), v(far + 20.0, at + 8.0, hi.z + above + dice(9) as f64 + 1.0)) } else { (v(-side - 20.0, at, -5.0), v(-side, at + 8.0, dice(25) as f64)) }
            }).collect();
            let d = [3.0, 6.0, 8.0][dice(3) as usize];
            let ball = if dice(2) == 0 { CutterKind::BallEnd } else { CutterKind::FlatEnd };
            let ops = [
                op("Clear", cutter(CutterKind::FlatEnd, d, 1), Kind::Clear { even: n % 3 == 1, stepover: (0.25 + 0.25 * dice(4) as f64) * if n % 3 == 1 { 0.5 } else { 1.0 }, stepdown: 0.8 + dice(4) as f64, leave: 0.1 * dice(5) as f64, bottom: None }),
                walls(3.0, 2),
                op("Over", cutter(ball, 4.0, 3), Kind::Finish { stepover: 0.8 + 0.4 * dice(3) as f64, along_y: dice(2) == 0, tolerance: 0.01, steep: (n % 2 == 0).then(|| (30.0 + 10.0 * dice(4) as f64).to_radians()) }),
            ];
            let post = Post::ALL[dice(Post::ALL.len() as u64) as usize];
            let fixtures = (!clamps.is_empty()).then(|| all(&clamps.iter().map(|c| block(c.0, c.1)).collect::<Vec<_>>()));
            let first = Held { fixtures, ..held(part.clone(), stock) };
            let w = work(&first, &ops, 54, post, &[]).unwrap_or_else(|e| panic!("setup {n}: {e}\n{boxes:?} {clamps:?} {ops:?}"));
            // over a clamp it goes in whole steps
            let (Kind::Clear { stepdown, .. }, Kind::Finish { stepover, .. }) = (&ops[0].kind, &ops[2].kind) else { unreachable!() };
            // where the clearing leaves something in a narrow place, the ball leaves ridges
            let ridge = 0.02 + 2.0 - (4.0 - stepover * stepover / 4.0).sqrt();
            // (with an even load the last of a corner stays, and what comes after goes round it)
            let even = n % 3 == 1;
            assert!(even || w.left.uncut.unwrap() < if clamps.is_empty() { ridge } else { stepdown + 0.01 }, "setup {n}: {}\n{boxes:?} {clamps:?} {ops:?}", w.left.uncut.unwrap());
            let second = Held { about: w.left.exact(), cleared: w.left.cleared, ..held(over(&part), over(&w.left.mesh())) };
            let w = work(&second, &ops, 54, post, &[]).unwrap_or_else(|e| panic!("setup {n}, other side: {e}\n{boxes:?} {clamps:?} {ops:?}"));
            assert!(even || w.left.uncut.unwrap() < ridge, "setup {n}, other side: {}\n{boxes:?} {clamps:?} {ops:?}", w.left.uncut.unwrap());
        }
    }

    #[test]
    fn a_spoiled_program_is_found_out() {
        let stock = block(v(-4.0, -4.0, 0.0), v(44.0, 34.0, 13.0));
        let clamp = block(v(42.0, 12.0, 0.0), v(60.0, 18.0, 16.0));
        let h = Held { fixtures: Some(clamp), ..held(step(), stock.clone()) };
        let ops = [clear(6.0, 1), op("Over", cutter(CutterKind::BallEnd, 6.0, 2), Kind::Finish { stepover: 1.5, along_y: false, tolerance: 0.01, steep: None })];
        let text = work(&h, &ops, 54, Post::Generic, &[]).unwrap().programs[0].text.clone();
        let second = text.lines().position(|l| l.starts_with("(Over")).unwrap() + 1;
        let first = text.lines().position(|l| l.starts_with("(Clear")).unwrap() + 1;
        let tried = |t: String| follow(&h, &ops, &[vec![], vec![]], &[vec![], vec![]], &[(t, vec![(first, 0), (second, 1)])], bounds(&stock), &AtomicBool::new(false)).map(|_| ());
        assert_eq!(tried(text.clone()), Ok(()));
        let put = |after: usize, line: &str| { let mut l: Vec<&str> = text.lines().collect(); l.insert(after, line); l.remove(after + 1); l.join("\n") };
        let plunge = text.lines().position(|l| l.starts_with("G1 Z")).unwrap();
        for (t, says) in [
            (put(plunge, "G0 Z2.000"), "Clear: line "),
            (put(plunge, "G1 X30.000 Y15.000 Z4.000"), "into the part"),
            (put(plunge, "G1 X44.000 Y15.000 Z14.000"), "into what holds it"),
            (put(second + 6, "G1 X30.000 Y15.000 Z11.900"), "Over: line "),
            (put(plunge, "G2 X30.000 Y15.000 I3 J3"), "G2 is not known"),
        ] {
            // some machines want a last line after the end, which must not hide the last operation
            for t in [t.clone(), format!("{t}\n%")] {
                let e = tried(t).expect_err(says);
                assert!(e.contains(says), "{e}, not {says}");
            }
        }
    }

    #[test]
    fn a_slope_is_cut_as_deep_as_the_cutter_goes() {
        // against the cutter put down at two thousand places of the way, one after the other
        for (ball, from, to) in [(false, v(5.0, 5.0, 8.0), v(15.0, 9.0, 2.0)), (true, v(5.0, 5.0, 8.0), v(15.0, 9.0, 2.0)), (true, v(15.0, 5.0, 1.0), v(12.0, 14.0, 9.0)), (false, v(15.0, 5.0, 1.0), v(12.0, 14.0, 9.0)), (true, v(5.0, 5.0, 3.0), v(15.0, 5.0, 3.0))] {
            let new = || Field { lo: DVec2::ZERO, cell: 0.2, nx: 100, ny: 100, z: vec![10.0; 10000], top: 10.0 };
            let (mut a, mut b, tool) = (new(), new(), Shape { r: 3.0, ball });
            a.cut(from, to, tool, 1, &mut vec![0; 10000]);
            for k in 0..=2000 {
                let p = from.lerp(to, k as f64 / 2000.0);
                b.cut(p, p, tool, 1, &mut vec![0; 10000]);
            }
            let most = a.z.iter().zip(&b.z).map(|(x, y)| y - x).fold(0.0, f64::max);
            let least = a.z.iter().zip(&b.z).map(|(x, y)| x - y).fold(0.0, f64::max);
            // (at the rim a place may be missed by the two thousand)
            assert!(least < 1e-9 && most < 0.1, "{ball} {from} {to}: {least} too high, {most} too deep");
            // it stays there: nothing is in the way of going straight up
            assert_eq!(a.cut(to, to.with_z(20.0), Shape { r: 2.995, ball }, 2, &mut vec![0; 10000]).max(0.0), 0.0);
        }
    }

    #[test]
    fn what_was_missing_before_is_no_cuts_doing() {
        // a stock that is 0.04 mm short over the step, as a finish before may leave it
        let stock = all(&[block(v(-4.0, -4.0, 0.0), v(20.0, 34.0, 4.96)), block(v(20.0, -4.0, 0.0), v(44.0, 34.0, 13.0))]);
        let w = work(&held(step(), stock), &[clear(6.0, 1), walls(6.0, 1)], 54, Post::Generic, &[]).unwrap();
        assert!(w.left.gouge < 1e-3, "{}", w.left.gouge);
        let stock = all(&[block(v(-4.0, -4.0, 0.0), v(20.0, 34.0, 4.9)), block(v(20.0, -4.0, 0.0), v(44.0, 34.0, 13.0))]);
        assert!(why(work(&held(step(), stock), &[clear(6.0, 1)], 54, Post::Generic, &[])).contains("up to 0.10 mm are missing"));
    }

    #[test]
    fn what_a_finish_may_take_is_not_held_against_the_next() {
        let h = held(step(), block(v(-4.0, -4.0, 0.0), v(44.0, 34.0, 13.0)));
        let over = op("Over", cutter(CutterKind::BallEnd, 6.0, 2), Kind::Finish { stepover: 1.0, along_y: false, tolerance: 0.01, steep: None });
        let ops = [over, walls(6.0, 1)];
        let first = work(&h, &ops, 54, Post::Generic, &[]).unwrap().programs[0].text.clone();
        // as if the finish had gone 0.01 mm too deep over the step, which it may
        let text = first.replace("Z12.0000", "Z11.9900");
        assert_ne!(first, text);
        let at = |what: &str| text.lines().position(|l| l.starts_with(what)).unwrap() + 1;
        let from = vec![(at("(Over"), 0), (at("(Walls"), 1)];
        let gouge = follow(&h, &ops, &[vec![], vec![]], &[vec![], vec![]], &[(text.clone(), from)], bounds(&h.stock), &AtomicBool::new(false)).unwrap().0.gouge;
        // (the tip of the ball passes a little beside the middle of a cell)
        assert!((0.008..0.0101).contains(&gouge), "{gouge}");
    }

    #[test]
    fn it_can_be_stopped_at_any_time() {
        let h = held(hills(60, 40.0), block(v(-3.0, -3.0, 0.0), v(43.0, 43.0, 26.0)));
        let over = op("Over", cutter(CutterKind::BallEnd, 6.0, 3), Kind::Finish { stepover: 0.4, along_y: false, tolerance: 0.01, steep: None });
        let even = op("Even", cutter(CutterKind::FlatEnd, 4.0, 4), Kind::Clear { even: true, stepover: 0.2, stepdown: 3.0, leave: 0.0, bottom: None });
        let ops = [clear(8.0, 1), clear(8.0, 1), even, walls(6.0, 2), over];
        let t = std::time::Instant::now();
        work(&h, &ops, 54, Post::Generic, &[]).unwrap();
        let whole = t.elapsed();
        for k in 0..12 {
            let stop = AtomicBool::new(false);
            let (r, late) = std::thread::scope(|s| {
                let run = s.spawn(|| super::work(&h, &ops, 54, Post::Generic, &[], &stop).map(|_| ()));
                std::thread::sleep(whole * k / 14);
                stop.store(true, Relaxed);
                let t = std::time::Instant::now();
                (run.join().unwrap(), t.elapsed())
            });
            // (a machine with much to do may be late to begin with)
            assert!(late < whole / 2 + std::time::Duration::from_millis(300), "{k}: {late:?} of {whole:?}");
            assert!(r.is_ok() || r == Err(STOPPED.into()), "{r:?}");
            assert!(k > 0 || r.is_err(), "it went on to the end");
        }
    }

    #[test]
    fn what_cannot_be_is_said() {
        let stock = block(v(-4.0, -4.0, 0.0), v(44.0, 34.0, 13.0));
        let h = held(step(), stock);
        let short = |o: Operation, flute, out| Operation { cutter: LibTool { flute_length: flute, stickout: out, ..o.cutter.clone() }, ..o };
        assert!(why(work(&h, &[], 54, Post::Generic, &[])).contains("no operation is on"));
        let even = |stepover| op("Even", cutter(CutterKind::FlatEnd, 6.0, 1), Kind::Clear { even: true, stepover, stepdown: 5.0, leave: 0.0, bottom: None });
        assert!(why(work(&h, &[even(0.6)], 54, Post::Generic, &[])).contains("Even: an even load goes with a stepover of at most half the cutter, not 60 %"));
        assert!(why(work(&h, &[even(0.001)], 54, Post::Generic, &[])).contains("so little load cannot be kept to on this stock"));
        assert!(work(&h, &[even(0.5)], 54, Post::Generic, &[]).is_ok());
        assert!(why(work(&h, &[short(clear(6.0, 1), 8.0, 0.0)], 54, Post::Generic, &[])).contains("Clear: the cut is 13.0 mm deep"));
        assert!(why(work(&h, &[op("Over", cutter(CutterKind::Drill, 6.0, 1), Kind::Clear { even: false, stepover: 0.4, stepdown: 2.0, leave: 0.0, bottom: None })], 54, Post::Generic, &[])).contains("cannot be done with a drill"));
        assert!(why(work(&held(step(), block(v(0.0, 0.0, 0.0), v(30.0, 30.0, 13.0))), &[clear(6.0, 1)], 54, Post::Generic, &[])).contains("not inside the stock"));
        let w = work(&h, &[short(clear(6.0, 1), 20.0, 10.0)], 54, Post::Generic, &[]).unwrap();
        assert!(w.done[0].notes.iter().any(|n| n.contains("10.0 mm out of its holder")), "{:?}", w.done[0].notes);
    }

    /// A clamp that is lower than the stock, on a ledge of the part: a drill whose middle clears it, but not its side, is
    /// not sent down there, and if it is, that is found out.
    #[test]
    fn a_drill_keeps_its_side_off_a_clamp() {
        // a ledge 5 high with a hole of 8 through it, beside a block 12 high
        let (hole, n) = (DVec2::new(10.0, 15.0), 48u32);
        let mut ledge = TriMesh::default();
        let rim = |k: u32| hole + DVec2::from_angle(k as f64 / n as f64 * 2.0 * PI) * 4.0;
        let out = |k: u32| { let d = DVec2::from_angle(k as f64 / n as f64 * 2.0 * PI); let t = (10.0 / d.x.abs().max(1e-9)).min(15.0 / d.y.abs().max(1e-9)); hole + d * t };
        for z in [0.0f32, 5.0] { for f in [&out as &dyn Fn(u32) -> DVec2, &rim] { (0..n).for_each(|k| { let p = f(k); ledge.positions.push([p.x as f32, p.y as f32, z]) }); } }
        for k in 0..n {
            let (a, b) = (k, (k + 1) % n);
            let mut four = |a: u32, b: u32, c: u32, d: u32| ledge.indices.extend([a, b, c, a, c, d]);
            four(a, b, b + 2 * n, a + 2 * n);
            four(b + n, a + n, a + 3 * n, b + 3 * n);
            four(b, a, a + n, b + n);
            four(a + 2 * n, b + 2 * n, b + 3 * n, a + 3 * n);
        }
        let part = all(&[ledge, block(v(20.0, 0.0, 0.0), v(40.0, 30.0, 12.0))]);
        // the clamp holds the ledge, 9 high, so many mm from the hole's middle
        let on = |far: f64| Held { fixtures: Some(block(v(0.0, 15.0 + far, 5.0), v(12.0, 30.0, 9.0))), stock: part.clone(), ..held(part.clone(), part.clone()) };
        let drill = op("Drill", cutter(CutterKind::Drill, 8.0, 5), Kind::Drill { largest: None, peck: 2.0 });
        assert_eq!(work(&on(6.0), &[drill.clone()], 54, Post::Generic, &[]).unwrap().done[0].holes, 1);
        let near = work(&on(2.5), &[drill.clone()], 54, Post::Generic, &[]);
        assert!(near.as_ref().is_err_and(|e| e.contains("no upright round hole")), "{:?}", near.map(|w| w.done[0].holes));
        // the program for the clamp that is far enough, run with the near one
        let w = work(&on(6.0), &[drill.clone()], 54, Post::Generic, &[]).unwrap();
        let texts = vec![(w.programs[0].text.clone(), vec![(w.programs[0].text.lines().position(|l| l.starts_with("(Drill")).unwrap() + 1, 0)])];
        let r = follow(&on(2.5), &[drill], &[vec![(hole, 8.0)]], &[vec![]], &texts, bounds(&part), &AtomicBool::new(false));
        assert!(r.as_ref().is_err_and(|e| e.contains("what holds it")), "{:?}", r.map(|_| ()));
    }

    fn cut_out(count: u32, width: f64, height: f64) -> Operation {
        op("Out", cutter(CutterKind::FlatEnd, 6.0, 1), Kind::Walls { stepdown: 2.0, leave: 0.0, bottom: None, tabs: (count > 0).then_some(Tabs { count, width, height }) })
    }
    /// A plate of 60 x 40 x 6 in a sheet 15 larger all round.
    fn sheet() -> Held {
        held(block(v(0.0, 0.0, 0.0), v(60.0, 40.0, 6.0)), block(v(-15.0, -15.0, 0.0), v(75.0, 55.0, 6.0)))
    }

    /// A plate cut out of a sheet stays on it by tabs of the size asked for.
    #[test]
    fn tabs_hold_what_is_cut_out() {
        let h = sheet();
        let run = |n| work(&h, &[cut_out(n, 5.0, 2.0)], 54, Post::Generic, &[]).unwrap();
        let (with, without) = (run(4), run(0));
        assert!(without.done[0].tabs.is_empty() && without.done[0].notes.is_empty());
        let tabs = &with.done[0].tabs;
        assert_eq!(tabs.len(), 4);
        for t in tabs {
            // on a side, the cutter's middle 3 mm off, and no nearer to a corner than half its way over
            let on = [(t.at.x, 60.0, t.at.y, 40.0), (t.at.y, 40.0, t.at.x, 60.0)].iter().any(|(a, long, b, wide)| *a > 5.4 && *a < long - 5.4 && ((b + 3.0).abs() < 0.03 || (b - wide - 3.0).abs() < 0.03));
            assert!(on && t.top == 2.0 && t.half() == 5.5, "{t:?}");
        }
        // round the plate, about a quarter of the way from one to the next
        let round = |p: DVec2| if p.y < 0.0 { p.x } else if p.x > 60.0 { 60.0 + p.y } else if p.y > 40.0 { 100.0 + 60.0 - p.x } else { 160.0 + 40.0 - p.y };
        let mut at: Vec<f64> = tabs.iter().map(|t| round(t.at)).collect();
        at.sort_by(f64::total_cmp);
        assert!((0..4).all(|k| ((at[(k + 1) % 4] - at[k]).rem_euclid(200.0) - 50.0).abs() < 16.0), "{at:?}");
        // what stands: over 5 + 6 mm of the cut's 6, less the half rounds of the cutter at both ends, 2 mm high
        let theory = 4.0 * ((5.0 + 6.0) * 6.0 - PI * 9.0) * 2.0;
        let more = with.left.volume() - without.left.volume();
        assert!((more / theory - 1.0).abs() < 0.02, "{more} {theory}");
        assert!(with.done[0].notes.iter().any(|n| n.contains("leaves 4 tabs 5 mm wide and 2 mm high")), "{:?}", with.done[0].notes);
        // all other ways are as they were: down to the bottom, over the tabs at their height
        let low = |w: &Work| w.done[0].lines.iter().flatten().map(|p| p.z).fold(f64::INFINITY, f64::min);
        assert!(low(&with) == 0.0 && with.done[0].lines.iter().flatten().any(|p| p.z == 2.0));
        // half as wide ones stand as well, and one alone
        assert_eq!(work(&h, &[cut_out(1, 2.5, 1.0)], 54, Post::Grbl, &[]).unwrap().done[0].tabs.len(), 1);
    }

    /// Where tabs cannot be, or would not hold, no program comes out, or it is told.
    #[test]
    fn tabs_that_would_not_hold_are_refused() {
        let h = sheet();
        let e = |h: &Held, ops: &[Operation]| why(work(h, ops, 54, Post::Generic, &[]));
        // cleared all round there is nothing to hang on
        assert!(e(&h, &[clear(6.0, 1), cut_out(4, 5.0, 2.0)]).contains("has nothing to hang on: there is no stock left"));
        // the same with a skin left that is too thin, but not with one as high as they are
        let skin = |z: f64| op("Skin", cutter(CutterKind::FlatEnd, 6.0, 1), Kind::Clear { even: false, stepover: 0.4, stepdown: 2.0, leave: 0.0, bottom: Some(z) });
        assert!(e(&h, &[skin(1.0), cut_out(4, 5.0, 2.0)]).contains("only 1.00 mm high"));
        assert_eq!(work(&h, &[skin(2.0), cut_out(4, 5.0, 2.0)], 54, Post::Generic, &[]).unwrap().done[1].tabs.len(), 4);
        // once more round the walls without them, and they are gone
        let again = Operation { name: "Again".into(), ..cut_out(0, 0.0, 0.0) };
        let gone = e(&h, &[cut_out(4, 5.0, 2.0), again]);
        assert!(gone.starts_with("Again: it cuts the tab at") && gone.contains("which Out left standing"), "{gone}");
        assert!(e(&h, &[cut_out(4, 60.0, 2.0)]).contains("no place for a tab"));
        assert!(e(&h, &[cut_out(4, 5.0, 6.0)]).contains("as high as the stock"));
        assert!(e(&h, &[cut_out(4, 0.0, 2.0)]).contains("over 0"));
        // a sheet that ends right beside the cut gives no hold
        assert!(e(&held(h.part.clone(), block(v(-7.0, -7.0, 0.0), v(67.0, 47.0, 6.0))), &[cut_out(4, 5.0, 2.0)]).contains("no place for a tab"));
        // on a thicker sheet none are needed
        let thick = work(&held(h.part.clone(), block(v(-15.0, -15.0, -2.0), v(75.0, 55.0, 6.0))), &[cut_out(4, 5.0, 2.0)], 54, Post::Generic, &[]).unwrap();
        assert!(thick.done[0].tabs.is_empty() && thick.done[0].notes[0].contains("2.00 mm of the stock stay"), "{:?}", thick.done[0].notes);
        // a program that forgets to go up over them is found out
        let w = work(&h, &[cut_out(4, 5.0, 2.0)], 54, Post::Generic, &[]).unwrap();
        let text = w.programs[0].text.replace("G1 Z2.000 F800\n", "");
        assert!(text != w.programs[0].text);
        let from = vec![(1 + text.lines().position(|l| l.starts_with("(Out")).unwrap(), 0)];
        let bad = follow(&h, &[cut_out(4, 5.0, 2.0)], &[vec![]], &[w.done[0].tabs.clone()], &[(text, from)], bounds(&h.stock), &AtomicBool::new(false)).map(|_| ()).unwrap_err();
        assert!(bad.contains("has nothing to hang on"), "{bad}");
    }

    /// Neither on a thin arm nor in a corner, on a gentle curve but not on a small round.
    #[test]
    fn tabs_go_where_the_part_can_bear_them() {
        let sheet = |lo: DVec3, hi: DVec3| block(lo - v(15.0, 15.0, 0.0), hi + v(15.0, 15.0, 0.0));
        // an arm 3 mm wide and 50 long on a block of 30 x 30
        let arm = all(&[block(v(0.0, 0.0, 0.0), v(30.0, 30.0, 6.0)), block(v(29.0, 13.0, 0.0), v(80.0, 16.0, 6.0))]);
        let w = work(&held(arm, sheet(DVec3::ZERO, v(80.0, 30.0, 6.0))), &[cut_out(3, 4.0, 2.0)], 54, Post::Generic, &[]).unwrap();
        assert!(w.done[0].tabs.len() == 3 && w.done[0].tabs.iter().all(|t| t.at.x < 33.1), "{:?}", w.done[0].tabs);
        // round ones: the way 3 mm off bends by (4 + 6)^2 / 8 r along a tab of 4, and may by 0.4
        let disc = |r: f64| work(&held(bar(DVec3::ZERO, 2.0 * r, 6.0), sheet(v(-r, -r, 0.0), v(r, r, 6.0))), &[cut_out(3, 4.0, 2.0)], 54, Post::Generic, &[]);
        let w = disc(50.0).unwrap();
        let turn: Vec<f64> = w.done[0].tabs.iter().map(|t| t.at.to_angle().to_degrees().rem_euclid(120.0)).collect();
        assert!(turn.len() == 3 && turn.iter().all(|a| { let d = (a - turn[0]).abs(); d.min(120.0 - d) < 3.0 }), "{turn:?}");
        assert!(why(disc(20.0)).contains("no place for a tab"));
    }

    /// Cut out with clamps on the sheet only, the part is loose: that is told, and not if tabs hold it.
    #[test]
    fn a_part_cut_off_from_its_clamps_is_told() {
        let clamps = all(&[block(v(-25.0, 10.0, 0.0), v(-9.0, 25.0, 12.0)), block(v(69.0, 10.0, 0.0), v(85.0, 25.0, 12.0))]);
        let h = Held { fixtures: Some(clamps), ..sheet() };
        let told = |h: &Held, n| work(h, &[cut_out(n, 5.0, 2.0)], 54, Post::Generic, &[]).unwrap().done[0].notes.iter().any(|n| n.contains("cuts the part off from what is clamped"));
        assert!(told(&h, 0) && !told(&h, 4));
        // with the cut a little above the underside it hangs on by that
        let up = work(&h, &[op("Out", cutter(CutterKind::FlatEnd, 6.0, 1), Kind::Walls { stepdown: 2.0, leave: 0.0, bottom: Some(0.3), tabs: None })], 54, Post::Generic, &[]).unwrap();
        assert!(up.done[0].notes.is_empty(), "{:?}", up.done[0].notes);
        // a clamp on the part itself holds it, a board under it does not
        let on = Held { fixtures: Some(block(v(20.0, 15.0, 6.0), v(40.0, 25.0, 12.0))), ..sheet() };
        assert!(!told(&on, 0));
        let board = Held { fixtures: Some(block(v(-20.0, -20.0, -10.0), v(80.0, 60.0, 0.0))), ..sheet() };
        assert!(told(&board, 0));
        // nobody said what holds it: nothing is known of it
        assert!(!told(&sheet(), 0));
    }

    /// Programs are told apart by their second line: it says which design and setup they are of, for every machine.
    #[test]
    fn the_second_line_says_whose_it_is() {
        for post in Post::ALL {
            let w = work(&sheet(), &[cut_out(0, 0.0, 0.0)], 54, post, &["Plate: Top".to_string(), "zero, G54: there".to_string()]).unwrap();
            let own: Vec<&str> = w.programs[0].text.lines().filter(|l| l.starts_with('(')).collect();
            assert!(own[1].eq_ignore_ascii_case("(Plate: Top)"), "{post:?}: {own:?}");
            assert_eq!(own.iter().any(|l| l.contains("Generic: for LinuxCNC")), post == Post::Generic);
        }
    }

    /// Cutting out goes along the part, not along the clamps and the edge of the sheet: a clamp milled round holds nothing.
    #[test]
    fn cutting_out_leaves_the_stock_under_the_clamps() {
        let clamps = all(&[block(v(-25.0, 10.0, 0.0), v(-9.0, 25.0, 12.0)), block(v(69.0, 10.0, 0.0), v(85.0, 25.0, 12.0))]);
        let h = Held { fixtures: Some(clamps), ..sheet() };
        let w = work(&h, &[cut_out(0, 0.0, 0.0)], 54, Post::Generic, &[]).unwrap();
        let out = w.done[0].lines.iter().flatten().filter(|p| p.x < -3.1 || p.x > 63.1 || p.y < -3.1 || p.y > 43.1).count();
        let round = 2.0 * (60.0 + 40.0) + 2.0 * PI * 3.0;
        println!("{out} places off the part, {:.0} mm for {:.0}", w.done[0].stats.length, 3.0 * round);
        assert!(out == 0 && w.done[0].stats.length < 3.0 * round + 40.0);
    }
}
