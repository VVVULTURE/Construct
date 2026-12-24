//! A milling setup from start to end: what there is before, the operations one after the other,
//! the programs, and what is left. Every program is followed as it is written, from what the
//! operations before have left, with the cutter each line is run with.
//!
//! All is given as the machine has it: Z up, and zero where it is set.

use super::*;
use cam::{CLEAR, Crash, Field, Machine, MillSettings, MoveKind, OpStats, Room, Shape, Toolpath};
use cam3d::Finish3d;
use std::fmt::Write as _;
use tools::{CutterKind, LibTool, Post};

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
    /// `stepover` is a share of the cutter's diameter.
    Clear { stepover: f64, stepdown: f64, leave: f64, bottom: Option<f64> },
    Walls { stepdown: f64, leave: f64, bottom: Option<f64> },
    /// Round holes that go through, up to `largest`; none: as wide as the drill.
    Drill { largest: Option<f64>, peck: f64 },
    Finish { stepover: f64, along_y: bool, tolerance: f64 },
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
    /// What to know before it is run.
    pub notes: Vec<String>,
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
fn plain(t: &str) -> String {
    t.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() && !"()%;".contains(c) { c } else { '_' }).take(100).collect()
}

/// The lines of an operation without what belongs to a whole program.
fn inner(code: &str) -> impl Iterator<Item = &str> {
    code.lines().skip_while(|l| !l.starts_with("G21 ")).skip(1).take_while(|l| *l != "M30")
}

/// Plans one operation: its lines, what they look like, and what they take.
fn plan_one(held: &Held, o: &Operation, stock: [DVec3; 2], part: [DVec3; 2]) -> Result<(String, Done, Vec<(DVec2, f64)>), String> {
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
    let room = |bottom: Option<f64>| Room { stock_min: down_to(bottom), stock_max: stock[1], fixtures: held.fixtures.as_ref(), rough: false, walls: None, drill: false };
    let (s, room) = match &o.kind {
        Kind::Clear { stepover, stepdown, leave, bottom } => (MillSettings { stepover: *stepover, stepdown: *stepdown, allowance: *leave, ..base }, Room { rough: true, ..room(*bottom) }),
        Kind::Walls { stepdown, leave, bottom } => (MillSettings { stepdown: *stepdown, ..base }, Room { walls: Some(*leave), ..room(*bottom) }),
        Kind::Drill { largest, peck } => {
            // a hole of the drill's own size may measure a little less or more in the mesh
            let most = largest.unwrap_or(c.diameter * 1.02 + 0.1);
            (MillSettings { stepdown: *peck, drill_max_diameter: most, tool: cam::Tool { flute_length: f64::INFINITY, ..base.tool.clone() }, ..base }, Room { drill: true, ..room(None) })
        }
        Kind::Finish { stepover, along_y, tolerance } => {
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
                ..Default::default()
            };
            let mut path = cam3d::finish_round(&held.part, held.fixtures.as_ref().map(|f| (f, CLEAR)), &f)?;
            path.top = path.top.max(top_of(held, stock));
            let (code, length) = cam3d::finish_gcode(&path);
            let lowest = path.lines.iter().flatten().map(|p| p.z).fold(f64::INFINITY, f64::min);
            let done = Done { op: 0, lines: path.lines, stats: OpStats { length, time_min: length / o.feed }, holes: 0, notes: too_short(o, stock[1].z - lowest) };
            return Ok((code, done, vec![]));
        }
    };
    let tp: Toolpath = cam::plan_in(&held.part, &s, &room)?;
    // a hole narrower than the drill is none for it
    let fits = |d: f64| d >= c.diameter - 0.02 * c.diameter - 0.1;
    let holes: Vec<(DVec2, f64)> = tp.holes.iter().filter(|h| fits(h.1)).map(|h| (h.0, h.1)).collect();
    let mut tp = tp;
    tp.passes.retain(|p| p.kind != MoveKind::Drill || holes.iter().any(|h| h.0 == p.pts[0]));
    if tp.passes.is_empty() {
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
            _ => p.pts.iter().chain(p.closed.then(|| &p.pts[0])).map(|q| q.extend(p.z)).collect(),
        })
        .collect();
    let lowest = tp.passes.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    let sum = stats.ops.iter().fold(OpStats::default(), |a, b| OpStats { length: a.length + b.length, time_min: a.time_min + b.time_min });
    Ok((code, Done { op: 0, lines, stats: sum, holes: holes.len(), notes: too_short(o, stock[1].z - lowest) }, holes))
}

/// The top of the stock and of what holds it.
fn top_of(held: &Held, stock: [DVec3; 2]) -> f64 {
    held.fixtures.iter().map(|f| bounds(f)[1].z).fold(stock[1].z, f64::max)
}

/// Works out a setup. `head` goes to the top of each program as comments: which setup it is,
/// where zero is, which way is up. An error says why no program may be written.
pub fn work(held: &Held, ops: &[Operation], wcs: u8, post: Post, head: &[String]) -> Result<Work, String> {
    if held.part.indices.is_empty() {
        return Err("there is no part to make".into());
    }
    if held.stock.indices.is_empty() {
        return Err("there is no stock".into());
    }
    if ops.is_empty() {
        return Err("there is nothing to do: no operation is on".into());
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
    for (i, o) in ops.iter().enumerate() {
        let (code, d, holes) = plan_one(held, o, stock, part).map_err(|e| format!("{}: {e}", o.name))?;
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
        for h in head {
            let _ = writeln!(o, "({})", plain(h));
        }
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

    let left = follow(held, ops, &drilled, &texts, stock)?;
    let programs = texts.into_iter().zip(runs).map(|((text, _), run)| Program { text, cutters: run.iter().map(|i| ops[*i].cutter.number).fold(vec![], |mut v, n| { if v.last() != Some(&n) { v.push(n); } v }), ops: run }).collect();
    Ok(Work { done, programs, left, stock, part })
}

/// Follows the programs through the stock, one after the other. An error says what must not
/// happen, and where.
fn follow(held: &Held, ops: &[Operation], drilled: &[Vec<(DVec2, f64)>], texts: &[(String, Vec<(usize, usize)>)], stock: [DVec3; 2]) -> Result<Left, String> {
    let finest = ops.iter().map(|o| o.cutter.diameter / 30.0).fold(f64::INFINITY, f64::min).max(0.05);
    // what stands beside the stock may be in the way as well
    let beside = if held.fixtures.is_some() { ops.iter().map(|o| o.cutter.diameter).fold(0.0, f64::max) + 2.0 * CLEAR } else { 0.0 };
    let (lo, hi) = (stock[0].truncate() - DVec2::splat(beside), stock[1].truncate() + DVec2::splat(beside));
    let size = hi - lo;
    let cell = finest.max((size.x * size.y / 6.0e6).sqrt());
    let dims = [(size.x / cell).ceil() as usize, (size.y / cell).ceil() as usize];
    let [nx, ny] = dims;
    // a hair smaller, as a wall right on the edge of a cell is a matter of the last digit
    let part = cam::tops(&held.part, lo, cell, dims);
    let holds = held.fixtures.as_ref().map(|f| cam::tops(f, lo, cell, dims));
    let material = cam::tops(&held.stock, lo, cell, dims);
    let floor = stock[0].z;
    let mut z: Vec<f64> = material.iter().map(|z| z.max(floor)).collect();
    // what holds the part is in the way like material, and comes off again at the end
    if let Some(h) = &holds {
        z.iter_mut().zip(h).for_each(|(z, h)| *z = z.max(*h));
    }
    let side = 2.0 * MillSettings::default().cell;
    let kept = cam::shrunk(&part, nx, ny, side / cell);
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
    let gripped = holds.as_ref().map(|h| cam::shrunk(h, nx, ny, side / cell));
    let top = z.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut field = Field { lo, cell, nx, ny, z, top };
    let mut gouge = 0.0f64;
    for (n, (text, from)) in texts.iter().enumerate() {
        let file = if texts.len() > 1 { format!("program {}, ", n + 1) } else { String::new() };
        let mut machine = Machine { at: DVec3::new(lo.x, lo.y, f64::INFINITY), rapid: true };
        let mut by = vec![0u32; nx * ny];
        let mut crashes: Vec<Crash> = Vec::new();
        let lines: Vec<&str> = text.lines().collect();
        for (k, line) in lines.iter().enumerate() {
            let op = from.iter().rev().find(|f| f.0 <= k + 1).map(|f| f.1);
            // before the first operation nothing moves
            let o = &ops[op.unwrap_or(from[0].1)];
            let tool = Shape { r: o.cutter.diameter / 2.0, ball: o.cutter.kind == CutterKind::BallEnd };
            if line.starts_with('%') || line.starts_with('O') {
                continue;
            }
            if tool.ball {
                // over a slope the ball touches beside its tip: in short steps
                let mut short = |m: &mut Machine, f: &mut Field| ball_line(m, f, k as u32 + 1, line, tool, &mut by, &mut crashes);
                short(&mut machine, &mut field)?;
            } else {
                machine.line(&mut field, k as u32 + 1, line, tool, &|_| None, &mut by, &mut crashes)?;
            }
            // looked at when an operation ends, so that its own exactness counts
            let ends = from.iter().any(|f| f.0 == k + 2) || k + 1 == lines.len();
            if !ends {
                continue;
            }
            let name = &o.name;
            if let Some(c) = crashes.iter().max_by(|a, b| a.depth.total_cmp(&b.depth)) {
                return Err(format!("{name}: {file}line {} ({}) is a rapid move {:.2} mm deep into {}", c.line, c.text, c.depth, if holds.is_some() { "the material or what holds it" } else { "the material" }));
            }
            // heights are written to a thousandth; a finish keeps to its own tolerance
            let deep = 6e-4 + if let Kind::Finish { tolerance, .. } = o.kind { tolerance + 0.01 } else { 0.0 };
            let worst = |what: &[f64]| {
                let holes = &drilled[op.unwrap_or(from[0].1)];
                (0..nx * ny)
                    .filter(|c| what[*c] > f64::NEG_INFINITY && what[*c] - field.z[*c] > deep)
                    .filter(|c| {
                        // a drill in a hole of its size may take a hair off the wall
                        let p = lo + DVec2::new(((c % nx) as f64 + 0.5) * cell, ((c / nx) as f64 + 0.5) * cell);
                        !holes.iter().any(|h| (h.0 - p).length() <= h.1.max(o.cutter.diameter) / 2.0 + 0.1)
                    })
                    .map(|c| (what[c] - field.z[c], c))
                    .max_by(|a, b| a.0.total_cmp(&b.0))
            };
            for (what, into) in [(Some(&kept), "the part"), (gripped.as_ref(), "what holds it")] {
                if let Some((d, c)) = what.and_then(|w| worst(w)) {
                    let at = by[c] as usize;
                    return Err(format!("{name}: {file}line {at} ({}) cuts {d:.2} mm into {into}", lines.get(at.wrapping_sub(1)).unwrap_or(&"").trim()));
                }
            }
            gouge = (0..nx * ny).filter(|c| kept[*c] > f64::NEG_INFINITY).map(|c| kept[c] - field.z[c]).fold(gouge, f64::max);
        }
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
        let left = field.z.iter().zip(&best).zip(&material).filter(|(_, m)| **m > floor).map(|((z, b), _)| z - b).fold(0.0, f64::max);
        uncut = Some(left);
    }
    if holds.is_some() {
        // nothing but stock is left
        field.z.iter_mut().zip(&material).for_each(|(z, m)| *z = z.min(m.max(floor)));
    }
    let rest = field.z.iter().zip(&part).filter(|(_, p)| **p > f64::NEG_INFINITY).map(|(z, p)| z - p).fold(0.0, f64::max);
    Ok(Left { field, low: floor, gouge, rest, uncut })
}

/// A line with a ball: in steps no longer than a cell.
fn ball_line(m: &mut Machine, f: &mut Field, n: u32, text: &str, tool: Shape, by: &mut [u32], crashes: &mut Vec<Crash>) -> Result<(), String> {
    // where it goes, by a machine without material
    let mut nothing = Field { lo: DVec2::ZERO, cell: 1.0, nx: 0, ny: 0, z: vec![], top: f64::NEG_INFINITY };
    let start = m.at;
    let mut ghost = Machine { at: start, rapid: m.rapid };
    ghost.line(&mut nothing, n, text, tool, &|_| None, &mut [], &mut vec![])?;
    let end = ghost.at;
    let level = (end.z - start.z).abs() < 1e-9;
    let steps = if level || !start.z.is_finite() || (end - start).truncate().length() < 1e-9 { 1 } else { ((end - start).truncate().length() / f.cell).ceil() as usize };
    let quick = if ghost.rapid { Shape { r: tool.r - 0.005, ..tool } } else { tool };
    for k in 0..steps {
        let at = |k: usize| if k == 0 { start } else if k == steps { end } else { start.lerp(end, k as f64 / steps as f64) };
        let deep = f.cut(at(k), at(k + 1), quick, n, by);
        if ghost.rapid && deep > 0.003 {
            crashes.push(Crash { line: n as usize, text: text.trim().into(), depth: deep });
        }
    }
    *m = ghost;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cutter(kind: CutterKind, diameter: f64, number: u32) -> LibTool {
        LibTool { name: format!("{diameter} mm"), kind, diameter, flutes: 2, flute_length: 40.0, stickout: 0.0, carbide: true, number }
    }
    fn op(name: &str, cutter: LibTool, kind: Kind) -> Operation {
        Operation { name: name.into(), cutter, rpm: 12000.0, feed: 800.0, plunge: 200.0, kind }
    }
    fn clear(d: f64, n: u32) -> Operation {
        op("Clear", cutter(CutterKind::FlatEnd, d, n), Kind::Clear { stepover: 0.4, stepdown: 2.0, leave: 0.3, bottom: None })
    }
    fn walls(d: f64, n: u32) -> Operation {
        op("Walls", cutter(CutterKind::FlatEnd, d, n), Kind::Walls { stepdown: 3.0, leave: 0.0, bottom: None })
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
        Held { part, stock, fixtures: None, clearance: 5.0, about: 0.0 }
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
        let finish = op("Over", cutter(CutterKind::BallEnd, 6.0, 2), Kind::Finish { stepover: 1.0, along_y: false, tolerance: 0.01 });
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
        let second = work(&Held { about: first.left.exact(), ..held(over(&part), over(&left)) }, &ops, 54, Post::Generic, &[]).unwrap();
        assert!(second.left.rest < 1e-3 && second.left.gouge < 1e-3, "{} {}", second.left.rest, second.left.gouge);
        // a stock without what the part needs is found out
        let e = why(work(&held(over(&part), over(&step())), &ops, 54, Post::Generic, &[]));
        assert!(e.contains("does not hold the whole part") || e.contains("not inside the stock"), "{e}");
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
                op("Clear", cutter(CutterKind::FlatEnd, d, 1), Kind::Clear { stepover: 0.25 + 0.25 * dice(4) as f64, stepdown: 0.8 + dice(4) as f64, leave: 0.1 * dice(5) as f64, bottom: None }),
                walls(3.0, 2),
                op("Over", cutter(ball, 4.0, 3), Kind::Finish { stepover: 0.8 + 0.4 * dice(3) as f64, along_y: dice(2) == 0, tolerance: 0.01 }),
            ];
            let post = Post::ALL[dice(Post::ALL.len() as u64) as usize];
            let fixtures = (!clamps.is_empty()).then(|| all(&clamps.iter().map(|c| block(c.0, c.1)).collect::<Vec<_>>()));
            let first = Held { fixtures, ..held(part.clone(), stock) };
            let w = work(&first, &ops, 54, post, &[]).unwrap_or_else(|e| panic!("setup {n}: {e}\n{boxes:?} {clamps:?} {ops:?}"));
            // over a clamp it goes in whole steps
            let (Kind::Clear { stepdown, .. }, Kind::Finish { stepover, .. }) = (&ops[0].kind, &ops[2].kind) else { unreachable!() };
            // where the clearing leaves something in a narrow place, the ball leaves ridges
            let ridge = 0.02 + 2.0 - (4.0 - stepover * stepover / 4.0).sqrt();
            assert!(w.left.uncut.unwrap() < if clamps.is_empty() { ridge } else { stepdown + 0.01 }, "setup {n}: {}\n{boxes:?} {clamps:?} {ops:?}", w.left.uncut.unwrap());
            let second = Held { about: w.left.exact(), ..held(over(&part), over(&w.left.mesh())) };
            let w = work(&second, &ops, 54, post, &[]).unwrap_or_else(|e| panic!("setup {n}, other side: {e}\n{boxes:?} {clamps:?} {ops:?}"));
            assert!(w.left.uncut.unwrap() < ridge, "setup {n}, other side: {}\n{boxes:?} {clamps:?} {ops:?}", w.left.uncut.unwrap());
        }
    }

    #[test]
    fn a_spoiled_program_is_found_out() {
        let stock = block(v(-4.0, -4.0, 0.0), v(44.0, 34.0, 13.0));
        let clamp = block(v(42.0, 12.0, 0.0), v(60.0, 18.0, 16.0));
        let h = Held { fixtures: Some(clamp), ..held(step(), stock.clone()) };
        let ops = [clear(6.0, 1), op("Over", cutter(CutterKind::BallEnd, 6.0, 2), Kind::Finish { stepover: 1.5, along_y: false, tolerance: 0.01 })];
        let text = work(&h, &ops, 54, Post::Generic, &[]).unwrap().programs[0].text.clone();
        let second = text.lines().position(|l| l.starts_with("(Over")).unwrap() + 1;
        let first = text.lines().position(|l| l.starts_with("(Clear")).unwrap() + 1;
        let tried = |t: String| follow(&h, &ops, &[vec![], vec![]], &[(t, vec![(first, 0), (second, 1)])], bounds(&stock)).map(|_| ());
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
            let e = tried(t).unwrap_err();
            assert!(e.contains(says), "{e}, not {says}");
        }
    }

    #[test]
    fn what_cannot_be_is_said() {
        let stock = block(v(-4.0, -4.0, 0.0), v(44.0, 34.0, 13.0));
        let h = held(step(), stock);
        let short = |o: Operation, flute, out| Operation { cutter: LibTool { flute_length: flute, stickout: out, ..o.cutter.clone() }, ..o };
        assert!(why(work(&h, &[], 54, Post::Generic, &[])).contains("no operation is on"));
        assert!(why(work(&h, &[short(clear(6.0, 1), 8.0, 0.0)], 54, Post::Generic, &[])).contains("Clear: the cut is 13.0 mm deep"));
        assert!(why(work(&h, &[op("Over", cutter(CutterKind::Drill, 6.0, 1), Kind::Clear { stepover: 0.4, stepdown: 2.0, leave: 0.0, bottom: None })], 54, Post::Generic, &[])).contains("cannot be done with a drill"));
        assert!(why(work(&held(step(), block(v(0.0, 0.0, 0.0), v(30.0, 30.0, 13.0))), &[clear(6.0, 1)], 54, Post::Generic, &[])).contains("not inside the stock"));
        let w = work(&h, &[short(clear(6.0, 1), 20.0, 10.0)], 54, Post::Generic, &[]).unwrap();
        assert!(w.done[0].notes.iter().any(|n| n.contains("10.0 mm out of its holder")), "{:?}", w.done[0].notes);
    }
}
