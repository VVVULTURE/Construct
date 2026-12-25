//! The setup sheet of a milling job: what to clamp, where zero is, the cutter, and each step,
//! as a page to print and take to the machine.

use crate::cam::{MoveKind, MillStats, Simulation, Toolpath};
use crate::mill::{Held, Kind, Operation, Work};
use crate::report::{self, Table};
use std::fmt::Write;

/// What the toolpath itself does not know.
pub struct Job<'a> {
    pub design: &'a str,
    /// The cutter's number and name in the library; none for one typed in by hand.
    pub cutter: Option<(u32, &'a str)>,
    pub post: &'a str,
    pub simulation: Option<&'a Simulation>,
}

/// "5.00 mm from the left side of the stock", and the like.
fn from_side(inside: f64, side: &str) -> String {
    match inside {
        d if d.abs() < 5e-3 => format!("on the {side} of the stock"),
        d if d > 0.0 => format!("{d:.2} mm in from the {side} of the stock"),
        d => format!("{:.2} mm outside the {side} of the stock", -d),
    }
}

/// The stock and the paths seen from above, x to the right and y up.
fn plan_view(tp: &Toolpath) -> String {
    let (lo, hi) = (tp.stock_min, tp.stock_max);
    let pad = tp.settings.tool.diameter / 2.0 + 3.0;
    // zero is drawn even when it lies off the stock, unless that would shrink the stock to a dot
    let far = 2.0 * (hi - lo).truncate().max_element();
    let near = |v: f64, a: f64, b: f64| v > a - far && v < b + far;
    let zero = near(0.0, lo.x, hi.x) && near(0.0, lo.y, hi.y);
    let (mut x0, mut y0, mut x1, mut y1) = (lo.x, lo.y, hi.x, hi.y);
    if zero {
        (x0, y0, x1, y1) = (x0.min(0.0), y0.min(0.0), x1.max(0.0), y1.max(0.0));
    }
    let (w, h) = (x1 - x0 + 2.0 * pad, y1 - y0 + 2.0 * pad);
    let (px, py) = (|x: f64| x - x0 + pad, |y: f64| y1 - y + pad);
    let t = w.max(h) / 400.0;
    let mut o = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w:.2} {h:.2}\" style=\"width:100%;max-height:26rem\" fill=\"none\" stroke-width=\"{t:.3}\">\n");
    let _ = writeln!(o, "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"#eceff4\" stroke=\"#59616e\"/>", px(lo.x), py(hi.y), hi.x - lo.x, hi.y - lo.y);
    let mut drawn = std::collections::HashSet::new();
    for p in &tp.passes {
        let colour = match p.kind {
            MoveKind::Rough => "#d08a1e",
            MoveKind::Finish => "#1f8f4d",
            MoveKind::Drill => continue,
        };
        let mut d = String::new();
        let mut last = None;
        for q in &p.pts {
            // points closer than the line is wide add nothing to see
            if last.is_some_and(|l: glam::DVec2| (*q - l).length() < t) {
                continue;
            }
            let _ = write!(d, "{}{:.2} {:.2}", if last.is_none() { "M" } else { "L" }, px(q.x), py(q.y));
            last = Some(*q);
        }
        if p.closed {
            d.push('Z');
        }
        // the levels of a straight wall lie over one another
        if drawn.insert((p.kind as u8, d.clone())) {
            let _ = writeln!(o, "<path d=\"{d}\" stroke=\"{colour}\"/>");
        }
    }
    for (c, d, _) in &tp.holes {
        let _ = writeln!(o, "<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"{:.2}\" stroke=\"#a03ab0\" stroke-width=\"{:.3}\"/>", px(c.x), py(c.y), d / 2.0, 2.0 * t);
    }
    if zero {
        let a = 24.0 * t;
        let _ = writeln!(o, "<path d=\"M{x:.2} {y:.2}h{a:.2}M{x:.2} {y:.2}v-{a:.2}\" stroke=\"#c22\" stroke-width=\"{:.3}\"/><circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{:.2}\" fill=\"#c22\"/>", 2.5 * t, 4.0 * t, x = px(0.0), y = py(0.0));
    }
    o + "</svg>\n<p class=\"notes\">Seen from above, x to the right. Orange: roughing. Green: finishing. Purple: drilled holes. Red: X0 Y0.</p>\n"
}

/// The setup sheet as a web page.
pub fn setup_sheet(tp: &Toolpath, st: &MillStats, job: &Job) -> String {
    let s = &tp.settings;
    let (lo, hi) = (tp.stock_min, tp.stock_max);
    let size = hi - lo;
    let row = |a: &str, b: String| vec![a.to_string(), b];
    let deepest = tp.passes.iter().map(|p| p.z).fold(hi.z, f64::min);
    let mut tables: Vec<Table> = vec![
        (
            "Stock and zero".into(),
            vec![],
            vec![
                row("Stock, X × Y × Z", format!("{:.2} × {:.2} × {:.2} mm", size.x, size.y, size.z)),
                row("X0", from_side(-lo.x, "left side")),
                row("Y0", from_side(-lo.y, "front")),
                row("Z0", match hi.z {
                    z if z.abs() < 5e-3 => "on top of the stock".into(),
                    z if z > 0.0 => format!("{z:.2} mm below the top of the stock"),
                    z => format!("{:.2} mm above the top of the stock", -z),
                }),
                row("Rapid height", format!("Z {:.2}", hi.z + s.clearance)),
            ],
        ),
        (
            "Cutter".into(),
            vec![],
            vec![
                row("Cutter", job.cutter.map_or("not from the library".into(), |(n, name)| format!("T{n}, {name}"))),
                row("Size", format!("Ø{} mm, {} flutes, {} mm of flute", s.tool.diameter, s.tool.flutes, s.tool.flute_length)),
                row("Out of the holder", format!("{:.2} mm or more, the depth of the job", hi.z - deepest)),
            ],
        ),
    ];
    let mut steps = Vec::new();
    for (kind, name) in [(MoveKind::Rough, "Roughing"), (MoveKind::Finish, "Finishing walls"), (MoveKind::Drill, "Drilling")] {
        let (n, z) = tp.passes.iter().filter(|p| p.kind == kind).fold((0, f64::INFINITY), |(n, z), p| (n + 1, z.min(p.z)));
        if n == 0 {
            continue;
        }
        let op = st.ops[kind as usize];
        let feed = if kind == MoveKind::Drill { s.plunge_feed } else { s.feed };
        steps.push(vec![name.into(), n.to_string(), format!("{z:.2}"), format!("{:.0}", s.spindle_rpm), format!("{feed:.0}"), format!("{:.0}", op.length), format!("{:.1}", op.time_min)]);
    }
    tables.push(("Steps, in order".into(), ["Step", "Passes", "Down to Z", "rpm", "Feed, mm/min", "Cut, mm", "Minutes"].map(String::from).to_vec(), steps));
    if !tp.holes.is_empty() {
        let rows = tp.holes.iter().map(|(c, d, z)| vec![format!("{:.2}, {:.2}", c.x, c.y), format!("{d:.2}"), format!("{z:.2}")]).collect();
        tables.push(("Drilled holes".into(), ["X, Y", "Ø in the part", "Down to Z"].map(String::from).to_vec(), rows));
    }
    let mut notes = Vec::new();
    let odd = tp.holes.iter().filter(|h| (h.1 - s.tool.diameter).abs() > 0.1).count();
    if odd > 0 {
        notes.push(format!("CHECK: holes to drill that are not the size of this Ø{} mm cutter, which drills them all: {odd}.", s.tool.diameter));
    }
    if let Some(t) = tp.comes_loose() {
        notes.push(format!("Mind how the part is held: {t}."));
    }
    notes.push(match job.simulation {
        Some(m) if m.gouged_cells == 0 => format!("Simulated: no gouges; up to {:.3} mm of material left on the part.", m.max_rest),
        Some(m) => format!("CHECK: simulated, and it cuts into the part, up to {:.3} mm deep.", m.max_gouge),
        None => "Not simulated.".into(),
    });
    notes.push("Times are at the feeds above, without rapids, speeding up and slowing down, or cutter changes. Clamps are not in the job: keep them clear of the paths, which run past the sides of the stock.".into());
    let verdict = format!("{:.2} × {:.2} × {:.2} mm stock, Ø{} mm cutter, about {:.1} minutes of cutting ({} G-code)", size.x, size.y, size.z, s.tool.diameter, st.time_min, job.post);
    let notes: Vec<&str> = notes.iter().map(String::as_str).collect();
    report::html(&format!("{}: setup sheet", job.design), &verdict, &plan_view(tp), &tables, &notes)
}

/// What a sheet says of a setup besides the work itself.
pub struct Clamped<'a> {
    pub design: &'a str,
    pub setup: &'a str,
    pub wcs: u8,
    /// Where zero is, and which way of the design is up, to the right and to the back.
    pub zero: &'a str,
    pub up: &'a str,
    pub right: &'a str,
    pub back: &'a str,
    pub post: &'a str,
    pub files: &'a [String],
}

/// A setup from above and from the front: the stock, the part in it, what holds it, the paths,
/// and zero.
fn two_views(w: &Work, held: &Held) -> String {
    use glam::DVec3;
    let mut o = String::new();
    let clamps = held.fixtures.as_ref();
    let shapes = |m: &construct_mesh::TriMesh, up: usize, f: &dyn Fn(f64, f64) -> (f64, f64)| -> String {
        // its shadow, all triangles the same way round as others would make holes; of a mesh too
        // fine to print, the box
        let at = |p: [f32; 3]| f(p[0] as f64, p[up] as f64);
        if m.indices.len() <= 3 * 4000 {
            m.indices.chunks_exact(3).map(|t| { let [a, mut b, mut c] = [0, 1, 2].map(|k| at(m.positions[t[k] as usize])); if (b.0 - a.0) * (c.1 - a.1) < (b.1 - a.1) * (c.0 - a.0) { (b, c) = (c, b) }; format!("M{:.2} {:.2}L{:.2} {:.2}L{:.2} {:.2}Z", a.0, a.1, b.0, b.1, c.0, c.1) }).collect()
        } else {
            let (a, b) = m.positions.iter().map(|p| DVec3::from(p.map(f64::from))).fold((DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)), |(a, b), p| (a.min(p), b.max(p)));
            let (a, b) = (f(a.x, a[up]), f(b.x, b[up]));
            format!("M{:.2} {:.2}H{:.2}V{:.2}H{:.2}Z", a.0, a.1, b.0, b.1, a.0)
        }
    };
    for (up, title) in [(1, "From above: X to the right, Y to the back"), (2, "From the front: X to the right, Z up")] {
        let (mut lo, mut hi) = (w.stock[0], w.stock[1]);
        if let Some(c) = clamps {
            for p in &c.positions {
                (lo, hi) = (lo.min(DVec3::from(p.map(f64::from))), hi.max(DVec3::from(p.map(f64::from))));
            }
        }
        let widest = w.done.iter().flat_map(|d| d.lines.iter().flatten()).fold((lo, hi), |(a, b), p| (a.min(*p), b.max(*p)));
        (lo, hi) = widest;
        // zero is drawn even when it lies off the stock, unless all else would shrink to a dot
        let far = 2.0 * (hi - lo).max_element();
        let zero = [0, up].iter().all(|k| -lo[*k] > -far && -hi[*k] < far);
        if zero {
            (lo, hi) = (lo.min(DVec3::ZERO), hi.max(DVec3::ZERO));
        }
        let pad = 0.13 * (hi[0] - lo[0]).max(hi[up] - lo[up]);
        let (wide, high) = (hi[0] - lo[0] + 2.0 * pad, hi[up] - lo[up] + 2.0 * pad);
        let f = move |x: f64, y: f64| (x - lo[0] + pad, hi[up] - y + pad);
        let t = wide.max(high) / 400.0;
        let _ = writeln!(o, "<h3>{title}</h3>\n<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {wide:.2} {high:.2}\" style=\"width:100%;max-height:24rem\" fill=\"none\" stroke-width=\"{t:.3}\">");
        let _ = writeln!(o, "<path d=\"{}\" fill=\"#e3e7ee\" stroke=\"#e3e7ee\"/>", shapes(&held.stock, up, &f));
        let _ = writeln!(o, "<path d=\"{}\" fill=\"#b9c4d6\" stroke=\"#b9c4d6\"/>", shapes(&held.part, up, &f));
        if let Some(c) = clamps {
            let _ = writeln!(o, "<path d=\"{}\" fill=\"#8a5a44\" stroke=\"#8a5a44\" opacity=\"0.8\"/>", shapes(c, up, &f));
        }
        if up == 1 {
            let mut drawn = std::collections::HashSet::new();
            for (k, d) in w.done.iter().enumerate() {
                for l in &d.lines {
                    let (mut p, mut last) = (String::new(), None);
                    for q in l {
                        if last.is_some_and(|l: DVec3| (*q - l).truncate().length() < t) {
                            continue;
                        }
                        let c = f(q.x, q.y);
                        let _ = write!(p, "{}{:.2} {:.2}", if last.is_none() { "M" } else { "L" }, c.0, c.1);
                        last = Some(*q);
                    }
                    if drawn.insert(p.clone()) {
                        let _ = writeln!(o, "<path d=\"{p}\" stroke=\"{}\"/>", COLOURS[k % COLOURS.len()]);
                    }
                }
            }
        }
        if zero {
            let ((x, y), a) = (f(0.0, 0.0), 24.0 * t);
            let _ = writeln!(o, "<path d=\"M{x:.2} {y:.2}h{a:.2}M{x:.2} {y:.2}v-{a:.2}\" stroke=\"#c22\" stroke-width=\"{:.3}\"/><circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{:.2}\" fill=\"#c22\"/>", 2.5 * t, 4.0 * t);
            let name = if up == 1 { "Y" } else { "Z" };
            let _ = writeln!(o, "<g fill=\"#c22\" font-size=\"{:.2}\" font-family=\"sans-serif\"><text x=\"{:.2}\" y=\"{:.2}\">X</text><text x=\"{:.2}\" y=\"{:.2}\">{name}</text></g>", 14.0 * t, x + a + 2.0 * t, y + 5.0 * t, x - 5.0 * t, y - a - 2.0 * t);
        }
        o += "</svg>\n";
        if !zero {
            o += "<p class=\"notes\">Zero is too far away to be drawn.</p>\n";
        }
    }
    o + "<p class=\"notes\">Light: the stock. Blue grey: the part. Brown: what holds it. Red: zero, with the ways X and Y, or X and Z, go.</p>\n"
}

const COLOURS: [&str; 5] = ["#d08a1e", "#1f8f4d", "#a03ab0", "#1c6fb5", "#7a7a10"];

/// The sheet of a whole setup as a web page.
pub fn work_sheet(w: &Work, held: &Held, ops: &[Operation], c: &Clamped) -> String {
    let [lo, hi] = w.stock;
    let size = hi - lo;
    let row = |a: &str, b: String| vec![a.to_string(), b];
    let from_top = match hi.z {
        z if z.abs() < 5e-3 => "on top of the stock".into(),
        z if z > 0.0 => format!("{z:.2} mm below the top of the stock"),
        z => format!("{:.2} mm above the top of the stock", -z),
    };
    let mut tables: Vec<Table> = vec![(
        "Clamping and zero".into(),
        vec![],
        vec![
            row("Up", c.up.into()),
            row("To the right, X", c.right.into()),
            row("To the back, Y", c.back.into()),
            row("Zero, set in", format!("G{}", c.wcs)),
            row("Zero is", c.zero.into()),
            row("X0", from_side(-lo.x, "left side")),
            row("Y0", from_side(-lo.y, "front")),
            row("Z0", from_top),
            row("Stock, X × Y × Z", format!("{:.2} × {:.2} × {:.2} mm", size.x, size.y, size.z)),
        ],
    )];
    let mut seen: Vec<u32> = Vec::new();
    let mut cutters = Vec::new();
    for o in ops {
        let t = &o.cutter;
        if seen.contains(&t.number) {
            continue;
        }
        seen.push(t.number);
        // how deep any operation with it goes
        let deepest = w.done.iter().filter(|d| ops[d.op].cutter.number == t.number).flat_map(|d| d.lines.iter().flatten()).map(|p| p.z).fold(hi.z, f64::min);
        cutters.push(vec![format!("T{}", t.number), t.name.clone(), format!("{}, Ø{} mm", t.kind.label(), t.diameter), format!("{:.1} mm or more", hi.z - deepest)]);
    }
    tables.push(("Cutters".into(), ["Number", "Name", "Cutter", "Out of the holder"].map(String::from).to_vec(), cutters));
    let steps = w.done.iter().map(|d| {
        let o = &ops[d.op];
        let z = d.lines.iter().flatten().map(|p| p.z).fold(f64::INFINITY, f64::min);
        let file = w.programs.iter().position(|p| p.ops.contains(&d.op)).and_then(|k| c.files.get(k)).cloned().unwrap_or_default();
        vec![o.name.clone(), format!("T{}", o.cutter.number), format!("{z:.2}"), format!("{:.0}", o.rpm), format!("{:.0}", if matches!(o.kind, Kind::Drill { .. }) { o.plunge } else { o.feed }), format!("{:.1}", d.stats.time_min), file]
    });
    tables.push(("Steps, in order".into(), ["Step", "Cutter", "Down to Z", "rpm", "Feed, mm/min", "Minutes", "File"].map(String::from).to_vec(), steps.collect()));
    let mut notes: Vec<String> = w.done.iter().flat_map(|d| d.notes.iter().map(|n| format!("CHECK: {}: {n}.", ops[d.op].name))).collect();
    notes.extend(w.done.iter().filter_map(|d| Some(format!("{}: {}, measured from the program.", ops[d.op].name, d.load()?))));
    if w.programs.len() > 1 {
        notes.push("There is a file for each cutter. After a change of cutter set Z0 again; X0 and Y0 stay.".into());
    }
    notes.push(format!("The programs were followed line by line: no cut goes into the part{}, and no rapid move into material.", if held.fixtures.is_some() { " or what holds it" } else { "" }));
    notes.push(match (w.left.rest, w.left.uncut) {
        (r, _) if r < 0.01 => "No material is left on the part, seen from above.".into(),
        (r, Some(u)) if u < 0.05 => format!("Up to {r:.2} mm of material is left on the part, only where the cutter that clears does not get to: in inner corners and narrow places."),
        (r, Some(u)) => format!("CHECK: up to {r:.2} mm of material is left on the part, and up to {u:.2} mm where the cutter that clears could get to."),
        (r, None) => format!("Up to {r:.2} mm of material is left on the part."),
    });
    if held.fixtures.is_none() {
        notes.push("No clamps are given in the setup: keep them clear of the paths, which run past the sides of the stock.".into());
    }
    notes.push("The holder and the shank of the cutters are not looked at. Times are at the feeds above, without rapid moves and changes of cutter.".into());
    let minutes: f64 = w.done.iter().map(|d| d.stats.time_min).sum();
    let verdict = format!("{:.2} × {:.2} × {:.2} mm stock, {} up, zero at {}, about {minutes:.1} minutes of cutting ({} G-code)", size.x, size.y, size.z, c.up, c.zero, c.post);
    let notes: Vec<&str> = notes.iter().map(String::as_str).collect();
    report::html(&format!("{}: {}", c.design, c.setup), &verdict, &two_views(w, held), &tables, &notes)
}
