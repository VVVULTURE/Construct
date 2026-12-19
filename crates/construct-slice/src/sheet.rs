//! The setup sheet of a milling job: what to clamp, where zero is, the cutter, and each step,
//! as a page to print and take to the machine.

use crate::cam::{MoveKind, MillStats, Simulation, Toolpath};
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
