//! Cutting tools, starting speeds and feeds, and post-processors for milling.
//!
//! The library is a list of named cutters saved as JSON next to the app's settings. Speeds
//! and feeds are textbook starting points (surface speed per workpiece material, chip load
//! per tooth scaled by diameter); a machinist should adjust them to the machine. Posts turn
//! the generic G-code `mill_gcode` writes into what a controller family accepts.

use super::*;
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CutterKind {
    FlatEnd,
    BallEnd,
    Drill,
}

impl CutterKind {
    pub fn label(self) -> &'static str {
        match self {
            CutterKind::FlatEnd => "flat end mill",
            CutterKind::BallEnd => "ball end mill",
            CutterKind::Drill => "drill",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibTool {
    pub name: String,
    pub kind: CutterKind,
    pub diameter: f64,
    pub flutes: u32,
    pub flute_length: f64,
    /// Length out of the holder (mm): how deep it can reach.
    #[serde(default)]
    pub stickout: f64,
    /// Carbide (true) or high-speed steel.
    #[serde(default = "yes")]
    pub carbide: bool,
    /// Tool number in the machine's changer.
    #[serde(default = "one")]
    pub number: u32,
}

fn yes() -> bool {
    true
}
fn one() -> u32 {
    1
}

impl LibTool {
    pub fn cam_tool(&self) -> cam::Tool {
        cam::Tool { diameter: self.diameter, flutes: self.flutes, flute_length: self.flute_length }
    }
}

/// A starting library of common cutters.
pub fn builtin_library() -> Vec<LibTool> {
    let mut v = vec![];
    let mut n = 1;
    let mut add = |kind, d: f64, flutes, len: f64| {
        let name = match kind {
            CutterKind::FlatEnd => format!("{d} mm flat, {flutes} flute"),
            CutterKind::BallEnd => format!("{d} mm ball, {flutes} flute"),
            CutterKind::Drill => format!("{d} mm drill"),
        };
        v.push(LibTool { name, kind, diameter: d, flutes, flute_length: len, stickout: len + d * 2.0, carbide: true, number: n });
        n += 1;
    };
    for (d, f, l) in [(1.0, 2, 3.0), (2.0, 2, 6.0), (3.0, 2, 10.0), (4.0, 3, 12.0), (6.0, 3, 18.0), (8.0, 3, 22.0), (10.0, 3, 25.0), (12.0, 3, 30.0)] {
        add(CutterKind::FlatEnd, d, f, l);
    }
    for (d, l) in [(3.0, 10.0), (6.0, 18.0)] {
        add(CutterKind::BallEnd, d, 2, l);
    }
    for (d, l) in [(3.0, 30.0), (5.0, 50.0), (6.8, 60.0)] {
        add(CutterKind::Drill, d, 2, l);
    }
    v
}

/// Reads a library file; the built-in list when the file is missing.
pub fn load_library(path: &std::path::Path) -> Result<Vec<LibTool>, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(builtin_library()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Writes a library atomically (temporary file, then rename).
pub fn save_library(path: &std::path::Path, lib: &[LibTool]) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(lib).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// Workpiece materials with carbide surface speed (m/min) and a chip-load factor.
pub const WORK_MATERIALS: &[(&str, f64, f64)] = &[
    ("Aluminium", 250.0, 1.0),
    ("Brass", 180.0, 0.9),
    ("Copper", 150.0, 0.7),
    ("Mild steel", 100.0, 0.6),
    ("Stainless steel", 60.0, 0.45),
    ("Titanium", 45.0, 0.4),
    ("Plastic (acetal, nylon)", 250.0, 1.3),
    ("Acrylic", 200.0, 1.1),
    ("Hardwood", 400.0, 1.6),
    ("MDF / plywood", 450.0, 1.8),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeedsFeeds {
    pub rpm: f64,
    /// mm/min
    pub feed: f64,
    pub plunge: f64,
    /// Roughing depth of cut (mm).
    pub stepdown: f64,
    /// Fraction of the diameter.
    pub stepover: f64,
    /// The spindle's limit held the speed down.
    pub rpm_limited: bool,
}

/// Starting speeds and feeds for a cutter in a material on a spindle of `max_rpm`.
pub fn speeds_feeds(t: &LibTool, material: &str, max_rpm: f64) -> Option<SpeedsFeeds> {
    let &(_, vc, k) = WORK_MATERIALS.iter().find(|m| m.0 == material)?;
    let vc = if t.carbide { vc } else { vc * 0.35 };
    let d = t.diameter.max(0.1);
    let ideal = vc * 1000.0 / (std::f64::consts::PI * d);
    let rpm = ideal.min(max_rpm.max(1000.0)).round();
    // chip load grows roughly with diameter: ~0.01 mm/tooth at 1 mm to ~0.06 at 12 mm (aluminium)
    let chip = (0.006 + 0.0045 * d).min(0.08) * k;
    let flutes = t.flutes.max(1) as f64;
    let feed = (rpm * flutes * chip).round();
    let (stepdown, stepover) = match t.kind {
        CutterKind::FlatEnd => ((d * 0.5 * k.min(1.0)).max(0.1), 0.4),
        CutterKind::BallEnd => ((d * 0.25 * k.min(1.0)).max(0.05), 0.1),
        // pecking depth for drills
        CutterKind::Drill => (d * 1.0, 0.0),
    };
    Some(SpeedsFeeds { rpm, feed, plunge: (feed / 3.0).round(), stepdown: (stepdown * 100.0).round() / 100.0, stepover, rpm_limited: ideal > rpm + 0.5 })
}

/// Controller families the milling G-code can be written for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Post {
    /// As written: Fanuc-style words, parenthesised comments, G83 pecking.
    Generic,
    /// GRBL 1.1 (hobby routers): no canned cycles, so pecks become plain moves.
    Grbl,
    /// LinuxCNC: path blending tolerance, M2 at the end.
    LinuxCnc,
    /// Fanuc-style mills: % wrapped, program number, tool change and length offset.
    Fanuc,
}

impl Post {
    pub const ALL: [Post; 4] = [Post::Generic, Post::Grbl, Post::LinuxCnc, Post::Fanuc];
    pub fn label(self) -> &'static str {
        match self {
            Post::Generic => "Generic",
            Post::Grbl => "GRBL",
            Post::LinuxCnc => "LinuxCNC",
            Post::Fanuc => "Fanuc",
        }
    }
    pub fn parse(s: &str) -> Option<Post> {
        Post::ALL.into_iter().find(|p| p.label().eq_ignore_ascii_case(s))
    }
}

/// Goes with every program that waits in seconds: LinuxCNC (linuxcnc.org, G4: "the time in seconds") and GRBL (its
/// `mc_dwell`: "Execute dwell in seconds") read it so, Fanuc does not, see [`rewrite`].
pub(crate) const SECONDS: &str = "(G4 P counts seconds in here, as LinuxCNC and GRBL read it: a machine that counts thousandths, as Fanuc, would hardly wait)\n";
/// GRBL 1.1 has no G83 and no M6, and of G43 only G43.1 (its README and gcode.c).
const GENERIC: &str = "(Generic: for LinuxCNC, and for GRBL only without drilling and changes of cutter)\n";

impl Post {
    /// What has to be known where it is chosen; empty where the name says it all.
    pub fn says(self) -> &'static str {
        if self == Post::Generic { "for LinuxCNC, and for GRBL only without drilling and changes of cutter: waits are in seconds, which a Fanuc reads as thousandths" } else { "" }
    }
    /// What the first lines of a program say of it.
    pub(crate) fn head(self) -> String {
        if self == Post::Generic { format!("{GENERIC}{SECONDS}") } else { String::new() }
    }
}

fn word(line: &str, letter: char) -> Option<f64> {
    line.split_whitespace().find_map(|w| w.strip_prefix(letter).and_then(|v| v.parse().ok()))
}

/// Writes one line of generic milling G-code as a controller family reads it.
pub(crate) fn rewrite(line: &str, post: Post, o: &mut String) {
    let t = line.trim();
    if post == Post::Grbl && t.starts_with("G83") {
        // G83 X Y Z R Q F: peck down by Q, retract to R each time
        let (x, y, z, r, q, f) = (word(t, 'X'), word(t, 'Y'), word(t, 'Z'), word(t, 'R'), word(t, 'Q'), word(t, 'F'));
        if let (Some(x), Some(y), Some(z), Some(r), Some(q), Some(f)) = (x, y, z, r, q, f) {
            let _ = writeln!(o, "G0 X{x:.3} Y{y:.3}\nG0 Z{r:.3}");
            let mut depth = r;
            let q = q.max(0.05);
            while depth > z + 1e-9 {
                depth = (depth - q).max(z);
                let _ = writeln!(o, "G1 Z{depth:.3} F{f:.0}\nG0 Z{r:.3}");
            }
        }
    } else if let (Post::Fanuc, Some(s)) = (post, t.strip_prefix("G4 P").and_then(|s| s.parse::<f64>().ok())) {
        // P is in thousandths of a second there and takes no decimal point: G04 P1000 waits for one second
        // (mfgrobots.com, Fanuc G04 dwell)
        let _ = writeln!(o, "G4 P{:.0}", s * 1000.0);
    } else if post == Post::Grbl && t == "G80" {
        // no canned cycle to cancel
    } else {
        if post == Post::Fanuc { *o += &line.to_ascii_uppercase() } else { *o += line }
        o.push('\n');
    }
}

/// Rewrites generic milling G-code for a controller family.
pub fn post_process(gcode: &str, post: Post, tool_number: u32) -> String {
    let mut o = String::new();
    if post == Post::Fanuc {
        o += "%\nO0001 (CONSTRUCT)\n";
    }
    for line in gcode.lines() {
        let t = line.trim();
        if post == Post::Fanuc && t.starts_with("G21 G90") {
            o += line;
            o.push('\n');
            let _ = writeln!(o, "T{tool_number} M6\nG43 H{tool_number}");
        } else if post == Post::LinuxCnc && t == "M30" {
            o += "M2\n";
        } else {
            rewrite(line, post, &mut o);
            if t.starts_with("(generated by Construct") {
                o += &post.head();
            }
            if post == Post::LinuxCnc && t.starts_with("G21 G90") {
                o += "G64 P0.01\n";
            }
        }
    }
    if post == Post::Fanuc {
        o += "%\n";
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds_and_feeds_are_sane() {
        let lib = builtin_library();
        let six = lib.iter().find(|t| t.name == "6 mm flat, 3 flute").unwrap();
        let al = speeds_feeds(six, "Aluminium", 24000.0).unwrap();
        // 250 m/min on 6 mm is about 13,260 rpm; 3 flutes at ~0.033 mm/tooth ~ 1,300 mm/min
        assert!((al.rpm - 13263.0).abs() < 2.0, "{al:?}");
        assert!(al.feed > 1000.0 && al.feed < 1600.0, "{al:?}");
        assert!(!al.rpm_limited);
        // a slow spindle caps the speed and the feed follows it down
        let slow = speeds_feeds(six, "Aluminium", 10000.0).unwrap();
        assert!(slow.rpm_limited && slow.rpm == 10000.0 && slow.feed < al.feed);
        // stainless is slower and lighter than aluminium; HSS slower than carbide
        let ss = speeds_feeds(six, "Stainless steel", 24000.0).unwrap();
        assert!(ss.rpm < al.rpm / 3.0 && ss.stepdown < al.stepdown);
        let hss = LibTool { carbide: false, ..six.clone() };
        assert!(speeds_feeds(&hss, "Aluminium", 24000.0).unwrap().rpm < al.rpm / 2.0);
        assert!(speeds_feeds(six, "Unobtainium", 24000.0).is_none());
    }

    #[test]
    fn library_round_trips_and_missing_file_gives_builtins() {
        let dir = std::env::temp_dir().join(format!("construct-tools-{}", std::process::id()));
        let p = dir.join("tools.json");
        assert_eq!(load_library(&p).unwrap(), builtin_library());
        let mut lib = builtin_library();
        lib.push(LibTool { name: "My 5 mm O-flute".into(), kind: CutterKind::FlatEnd, diameter: 5.0, flutes: 1, flute_length: 17.0, stickout: 25.0, carbide: true, number: 20 });
        save_library(&p, &lib).unwrap();
        assert_eq!(load_library(&p).unwrap(), lib);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn posts_rewrite_for_their_controllers() {
        let g = "(generated)\nG21 G90 G17 G94\nG0 Z10.000\nM3 S12000\nG83 X5.000 Y5.000 Z-6.000 R1.000 Q2.500 F200\nG80\nG1 x1 Y2 F800\nG0 Z10.000\nM5\nM30\n";
        let grbl = post_process(g, Post::Grbl, 1);
        assert!(!grbl.contains("G83") && !grbl.contains("G80"));
        // pecks 1 -> -1.5 -> -4 -> -6, retracting to R each time
        assert!(grbl.contains("G1 Z-1.500 F200\nG0 Z1.000\nG1 Z-4.000 F200\nG0 Z1.000\nG1 Z-6.000 F200\nG0 Z1.000"), "{grbl}");
        let lcnc = post_process(g, Post::LinuxCnc, 1);
        assert!(lcnc.contains("G64 P0.01") && lcnc.trim_end().ends_with("M2"));
        let fanuc = post_process(g, Post::Fanuc, 3);
        assert!(fanuc.starts_with("%\nO0001") && fanuc.trim_end().ends_with('%'));
        assert!(fanuc.contains("T3 M6\nG43 H3") && fanuc.contains("G1 X1 Y2"));
        assert_eq!(post_process(g, Post::Generic, 1), g);
        // who it is for is in its first lines, and only there where it is not in the name
        let made = format!("(generated by Construct 1)\n{g}");
        let lines: Vec<String> = post_process(&made, Post::Generic, 1).lines().take(3).map(String::from).collect();
        assert!(lines[1].contains("LinuxCNC") && lines[1].contains("without drilling") && lines[2].contains("G4 P counts seconds"), "{lines:?}");
        assert!([Post::Grbl, Post::LinuxCnc, Post::Fanuc].iter().all(|p| !post_process(&made, *p, 1).to_lowercase().contains("generic") && p.says().is_empty()));
        // two seconds for the spindle to come up to its speed: in thousandths for Fanuc
        let waits = "G21 G90 G17 G94\nM3 S9000\nG4 P2\nM30\n";
        assert!(post_process(waits, Post::Fanuc, 1).contains("\nG4 P2000\n"));
        assert!([Post::Generic, Post::Grbl, Post::LinuxCnc].iter().all(|p| post_process(waits, *p, 1).contains("\nG4 P2\n")));
    }
}
