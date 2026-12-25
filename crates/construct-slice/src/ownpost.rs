//! Posts of one's own. A program is made and followed as one of the families in [`tools`] writes
//! it; what is set here only goes round that: lines at its start and end, at a change of cutter
//! and round the spindle, how comments look, and line numbers. Lines that would leave the
//! machine in another state than the one the program was followed in are refused.

use crate::tools::Post;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Comments {
    /// (like this)
    #[default]
    Round,
    /// ; like this
    Semicolon,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnPost {
    pub name: String,
    /// Whose moves, holes and changes of cutter it takes.
    pub base: Post,
    /// After the units and the zero are set.
    pub start: String,
    /// In place of the change of cutter.
    pub change: String,
    /// After the spindle starts, as for coolant or to wait.
    pub spindle_on: String,
    /// Before it stops.
    pub spindle_off: String,
    /// In place of the program's end.
    pub end: String,
    pub comments: Comments,
    /// Lines are numbered N10, N20 … by this step; 0: not.
    pub numbers: u32,
    /// Of the file's name.
    pub ending: String,
    /// Lowest safe Z of the machine, in its own coordinates (mm): G53 does not go below it. Without it only Z0 is allowed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lowest_z: Option<f64>,
}

impl Default for OwnPost {
    fn default() -> OwnPost {
        OwnPost {
            name: String::new(),
            base: Post::Generic,
            start: String::new(),
            change: "T{number} M6\nG43 H{number}".into(),
            spindle_on: String::new(),
            spindle_off: String::new(),
            end: "M30".into(),
            comments: Comments::Round,
            numbers: 0,
            ending: "nc".into(),
            lowest_z: None,
        }
    }
}

/// A cutter as a program names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub number: u32,
    pub name: String,
    pub diameter: f64,
}

const WORDS: [&str; 4] = ["{design}", "{number}", "{name}", "{diameter}"];

/// The words of a line, without its comments: a letter and a number each.
fn words(line: &str) -> Result<Vec<(char, f64)>, String> {
    let mut out = vec![];
    let mut rest = line;
    loop {
        rest = rest.trim_start();
        let Some(c) = rest.chars().next() else { return Ok(out) };
        if c == ';' {
            return Ok(out);
        }
        if c == '(' {
            rest = &rest[rest.find(')').ok_or_else(|| format!("{line}: the comment does not end"))? + 1..];
            continue;
        }
        if !c.is_ascii_alphabetic() {
            return Err(format!("{line}: only words such as G28 or M8 can be read here"));
        }
        let number = rest[1..].trim_start();
        let n = number.find(|c: char| !(c.is_ascii_digit() || "+-.".contains(c))).unwrap_or(number.len());
        let v: f64 = number[..n].parse().map_err(|_| format!("{line}: {c} has no number"))?;
        out.push((c.to_ascii_uppercase(), v));
        rest = &number[n..];
    }
}

/// Where a block of own lines stands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum At {
    Start,
    Change,
    Spindle,
    End,
}

/// The machine as far as own lines can change it. A program counts on: places from the zero (G90), millimetres (G21), the
/// plane of X and Y (G17), feed by the minute (G94), its zero (G54 and so on), the length of the cutter that is in, the
/// spindle and the feed as the program set them. It says G0 or G1 on each line that moves, so which of the two is left on
/// makes no difference to it ([`OwnPost::write`] looks that this holds).
#[derive(Default)]
struct Machine {
    /// Counting from where it is (G91).
    relative: bool,
    /// Z has gone up to its own place in these lines, so that the other axes can move.
    up: bool,
    /// The cutter was changed, by M6, or M0 to do it by hand; its length was set.
    changed: bool,
    length: bool,
    ended: bool,
}

/// Goes through own lines as the machine would, line by line: only what is known here to leave it as the program was
/// followed is allowed, everything else is refused with its reason. `number` is that of the cutter that is put in, `lowest`
/// the [`OwnPost::lowest_z`] of the machine.
fn keeps(block: &str, at: At, base: Post, number: u32, lowest: Option<f64>) -> Result<(), String> {
    let mut m = Machine::default();
    for line in block.lines() {
        let all = words(line)?;
        if all.is_empty() {
            continue;
        }
        let bad = |why: &str| Err(format!("{}: {why}", line.trim()));
        if m.ended {
            return bad("this comes after the end of the program");
        }
        let has = |l: char, v: f64| all.iter().any(|w| w.0 == l && w.1 == v);
        let value = |l: char| all.iter().find(|w| w.0 == l).map(|w| w.1);
        for (k, w) in all.iter().enumerate() {
            if w.0 != 'G' && w.0 != 'M' && all[..k].iter().any(|v| v.0 == w.0) {
                return bad(&format!("{} stands there twice", w.0));
            }
        }
        // G90 and G91 count before the moves of their line, wherever they stand in it
        match (has('G', 90.0), has('G', 91.0)) {
            (true, true) => return bad("G90 and G91 cannot both be"),
            (true, _) => m.relative = false,
            (_, true) => m.relative = true,
            _ => {}
        }
        let home = has('G', 28.0) || has('G', 30.0);
        let own = has('G', 53.0);
        let wait = has('G', 4.0);
        let axes: Vec<(char, f64)> = all.iter().copied().filter(|w| "XYZABCUVW".contains(w.0) && !(wait && "XU".contains(w.0))).collect();
        if !axes.is_empty() && !home && !own {
            return bad("moves of your own only go to the machine's own places, with G28, G30 or G53, as nothing follows them");
        }
        if home || own {
            if home && own || has('G', 28.0) && has('G', 30.0) {
                return bad("one place at a time");
            }
            if at == At::Spindle {
                return bad("no moves while the spindle starts or stops");
            }
            if m.length {
                return bad("the machine has the cutter's length already: go to its places before G43");
            }
            let up = axes.iter().any(|a| a.0 == 'Z');
            if home {
                // "G28 axes makes a rapid move to the position specified by axes including any offsets", and only from there
                // home (LinuxCNC, G-codes, G28; GRBL's gcode.c takes the axes for "an intermediate target position" as well,
                // and so do Fanuc and Haas): counted from the zero that is a dive to the part
                if !axes.is_empty() && !m.relative {
                    return bad("without G91 it first goes to that place counted from the part's zero, at full speed, and only then home: write G91 G28 Z0, then G90");
                }
                if axes.iter().any(|a| a.1 != 0.0) {
                    return bad("with G91 it first goes as far as the axes say, at full speed: only 0 goes straight home");
                }
                if axes.is_empty() {
                    // LinuxCNC and GRBL then move all axes at once to the place that was stored
                    if !matches!(base, Post::LinuxCnc | Post::Grbl) {
                        return bad("say which axes go home, as in G91 G28 Z0: without them not every machine does the same");
                    }
                    if !m.up {
                        return bad("all axes move at once then: let Z go up first, with G91 G28 Z0");
                    }
                }
            } else {
                // one line only, whatever G90 and G91 say on some machines and not on others
                if m.relative {
                    return bad("G53 counts from the machine's own zero: write G90 before it");
                }
                if !has('G', 0.0) || has('G', 1.0) {
                    return bad("G53 goes with G0, on the same line: without it the machine takes the last kind of move, or none");
                }
                if axes.is_empty() {
                    return bad("G53 needs the axes that move");
                }
                // how far down the machine's own Z may go nobody can tell from here: many have 0 at the top, some at the table
                match (value('Z'), lowest) {
                    (Some(z), None) if z != 0.0 => return bad("how low this machine may go is not known here: only Z0, or set its lowest safe Z"),
                    (Some(z), Some(l)) if z < l => return bad(&format!("this is below the lowest safe Z of the machine, {l}")),
                    _ => {}
                }
            }
            if axes.iter().any(|a| a.0 != 'Z') && !m.up {
                return bad(if up { "all these axes move at once: let Z go up in a line before" } else { "let Z go up first: the cutter may be low" });
            }
            m.up |= up;
        }
        for (l, v) in &all {
            match (l, *v) {
                // what the program has on anyway
                ('G', 17.0 | 21.0 | 40.0 | 80.0 | 90.0 | 91.0 | 94.0) | ('G', 28.0 | 30.0 | 53.0) => {}
                ('G', 0.0) if own => {}
                // stops for a while, or exactly at a corner
                ('G', 4.0) => {
                    if !all.iter().any(|w| "PXU".contains(w.0) && w.1 > 0.0) {
                        return bad("G4 needs how long, as in G4 P2");
                    }
                    // without a point P counts thousandths of a second there: the cutter would go in before it turns
                    if base == Post::Fanuc && value('P').is_some_and(|p| p < 100.0) {
                        return bad("P counts thousandths of a second on such machines: G4 P2000 waits for two seconds");
                    }
                }
                ('G', 9.0 | 61.0) => {}
                // the way round corners: without P LinuxCNC cuts them as far as it likes, and the program was followed exactly
                ('G', 64.0) => {
                    if base == Post::LinuxCnc && value('P').is_none_or(|p| !(p > 0.0 && p <= 0.05)) {
                        return bad("G64 needs how far it may cut corners, at most 0.05 mm, as in G64 P0.01");
                    }
                }
                // (holes come up to where they began, as it is without a word)
                ('G', 98.0) => {}
                ('G', 49.0) if matches!(at, At::Start | At::End) => {}
                ('G', 49.0) if at == At::Change && !m.length => {}
                ('G', 49.0) => return bad("this takes the cutter's length away in the middle of the program"),
                ('G', 43.0) if at == At::Change => {
                    if !m.changed {
                        return bad("the length comes after the cutter: put M6 or M0 in a line before");
                    }
                    if value('H') != Some(f64::from(number)) {
                        return bad("the length has to be that of the cutter that is put in: G43 H{number}");
                    }
                    m.length = true;
                }
                ('G', 43.0) => return bad("a cutter's length is set at its change"),
                ('G', g) => return bad(&format!("G{g} is not known here to leave the machine as the program needs it")),
                ('M', 6.0) if at == At::Change => {
                    if m.length {
                        return bad("G43 comes after the change: this one has the length of the cutter before");
                    }
                    if !all.iter().any(|w| w.0 == 'T') && !m.changed && !block.lines().take_while(|b| *b != line).any(|b| words(b).is_ok_and(|w| w.iter().any(|w| w.0 == 'T'))) {
                        return bad("say which cutter: T{number} M6");
                    }
                    m.changed = true;
                }
                ('M', 6.0) => return bad("a change of cutter has lines of its own"),
                ('M', 0.0 | 1.0) => match at {
                    At::Change if m.length => return bad("after G43 the cutter stays as it is"),
                    // (M1 stops only if a switch at the machine says so)
                    At::Change => m.changed |= *v == 0.0,
                    At::Spindle => return bad("some machines stop the spindle here and go on without it"),
                    _ => {}
                },
                ('T', t) => {
                    if at != At::Change {
                        return bad("a change of cutter has lines of its own");
                    }
                    if t != f64::from(number) {
                        return bad("the cutter has to be the one the program needs next: T{number}");
                    }
                }
                ('H', _) if has('G', 43.0) => {}
                ('H', _) => return bad("H goes with G43"),
                ('M', 2.0 | 30.0) if at == At::End => m.ended = true,
                ('M', 2.0 | 30.0) => return bad("this ends the program"),
                ('M', 98.0 | 97.0 | 99.0) | ('O', _) => return bad("what another program does cannot be followed here"),
                ('M', 3.0) => return bad("the program starts the spindle itself, with the speed of the step"),
                ('M', 4.0) => return bad("this turns the cutter the wrong way round"),
                ('M', 5.0) if at == At::Spindle => return bad("the program stops the spindle itself"),
                ('M', 5.0) => {}
                // coolant
                ('M', 7.0 | 8.0 | 9.0) => {}
                ('M', n) => return bad(&format!("M{n} is not known here to leave the machine as the program needs it")),
                ('S' | 'F', _) => return bad("speed and feed are those of the step, and would stay as you set them"),
                ('P', _) if wait || has('G', 64.0) => {}
                ('N', _) => return bad("line numbers are set below, for the whole program"),
                (l, _) if axes.iter().any(|a| a.0 == *l) || wait && "XU".contains(*l) => {}
                (l, _) => return bad(&format!("{l} is not known here to leave the machine as the program needs it")),
            }
        }
    }
    if m.relative && at != At::End {
        return Err("after G91 there has to be a G90: the program counts from the zero".into());
    }
    if at == At::End && !m.ended {
        return Err("the program has to end with M30 or M2".into());
    }
    if at == At::Change && !m.changed {
        return Err("without M6, or M0 to wait while you do it, the machine goes on with the old cutter".into());
    }
    if at == At::Change && !m.length {
        return Err("without G43 H{number} the machine goes on with the length of the cutter before".into());
    }
    Ok(())
}

impl OwnPost {
    /// What is wrong with it, if anything.
    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("it needs a name".into());
        }
        if Post::parse(self.name.trim()).is_some() {
            return Err(format!("{} is one of those that are always there", self.name.trim()));
        }
        if self.ending.is_empty() || !self.ending.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err("the ending of the file's name is letters and digits, such as nc".into());
        }
        if self.lowest_z.is_some_and(|z| !z.is_finite()) {
            return Err("the lowest safe Z has to be a number".into());
        }
        // with two numbers, so that one written by hand is right for one of them at most
        for number in [23, 47] {
            let sample = Named { number, name: "cutter".into(), diameter: 6.0 };
            for (what, text, at) in [("Start", &self.start, At::Start), ("Cutter change", &self.change, At::Change), ("Spindle on", &self.spindle_on, At::Spindle), ("Spindle off", &self.spindle_off, At::Spindle), ("End", &self.end, At::End)] {
                // GRBL knows neither M6 nor lengths: programs for it have one cutter each, and these lines are never written
                if at == At::Change && self.base == Post::Grbl {
                    continue;
                }
                let text = fill(text, "design", &sample).map_err(|e| format!("{what}: {e}"))?;
                keeps(&text, at, self.base, number, self.lowest_z).map_err(|e| format!("{what}: {e}"))?;
            }
        }
        Ok(())
    }

    /// The program of the family [`OwnPost::base`] with what is set here. `cutters` are those it
    /// uses.
    pub fn write(&self, program: &str, design: &str, cutters: &[Named]) -> Result<String, String> {
        self.check()?;
        let first = cutters.first().cloned().unwrap_or(Named { number: 1, name: String::new(), diameter: 0.0 });
        let mut now = first;
        let mut out: Vec<String> = vec![];
        let lines: Vec<&str> = program.lines().collect();
        // the start goes after the zero, where the program names one
        let head = lines.iter().position(|l| matches!(l.trim(), "G54" | "G55" | "G56" | "G57" | "G58" | "G59")).or(lines.iter().position(|l| l.starts_with("G21 ")));
        let put = |out: &mut Vec<String>, text: &str, now: &Named| -> Result<(), String> {
            out.extend(fill(text, design, now)?.lines().map(str::trim_end).filter(|l| !l.is_empty()).map(String::from));
            Ok(())
        };
        // own lines leave G0 or G28 on: every move of the program has to say itself how it goes
        if let Some(l) = lines.iter().find(|l| words(l).is_ok_and(|w| w.iter().any(|w| "XYZ".contains(w.0)) && !w.iter().any(|w| w.0 == 'G' && matches!(w.1, 0.0..=3.0 | 81.0..=89.0)))) {
            return Err(format!("{}: this move does not say G0 or G1, so own lines cannot go round it", l.trim()));
        }
        let mut skip = false;
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim();
            if std::mem::take(&mut skip) && t.starts_with("G43 ") {
                continue;
            }
            let all: Vec<&str> = t.split_whitespace().collect();
            if let [n, "M6"] = all[..]
                && let Some(n) = n.strip_prefix('T').and_then(|n| n.parse::<u32>().ok())
            {
                now = cutters.iter().find(|c| c.number == n).cloned().ok_or_else(|| format!("nothing is known of cutter {n}"))?;
                put(&mut out, &self.change, &now)?;
                skip = true;
            } else if t == "M5" {
                put(&mut out, &self.spindle_off, &now)?;
                out.push(t.into());
            } else if t == "M30" || t == "M2" {
                put(&mut out, &self.end, &now)?;
            } else {
                out.push((*line).into());
                if t.starts_with("M3 ") || t == "M3" {
                    put(&mut out, &self.spindle_on, &now)?;
                }
            }
            if Some(i) == head {
                put(&mut out, &self.start, &now)?;
            }
        }
        let mut text = String::new();
        let mut n = 0u64;
        for l in &out {
            let Some(l) = self.commented(l) else { continue };
            let code = words(&l).is_ok_and(|w| w.first().is_some_and(|w| w.0 != 'O'));
            if self.numbers > 0 && code {
                n += u64::from(self.numbers);
                text += &format!("N{n} ");
            }
            text += &l;
            text.push('\n');
        }
        Ok(text)
    }

    /// A line with its comments as they are wanted; nothing where nothing is left.
    fn commented(&self, line: &str) -> Option<String> {
        if self.comments == Comments::Round || !line.contains('(') {
            return Some(line.into());
        }
        let (mut code, mut said, mut deep) = (String::new(), vec![String::new()], false);
        for c in line.chars() {
            match c {
                '(' => (deep, _) = (true, said.push(String::new())),
                ')' => deep = false,
                c if deep => said.last_mut()?.push(c),
                c => code.push(c),
            }
        }
        let said = said.concat();
        let code = code.trim_end();
        match (self.comments, code.trim().is_empty()) {
            (Comments::Semicolon, true) => Some(format!("; {said}")),
            (Comments::Semicolon, false) => Some(format!("{code} ; {said}")),
            (_, true) => None,
            (_, false) => Some(code.into()),
        }
    }
}

/// Puts the names in.
fn fill(text: &str, design: &str, c: &Named) -> Result<String, String> {
    let mut t = text.to_string();
    let plain = |t: &str| t.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() && !"(){}%;".contains(c) { c } else { '_' }).take(100).collect::<String>();
    for (w, by) in WORDS.iter().zip([plain(design), c.number.to_string(), plain(&c.name), c.diameter.to_string()]) {
        t = t.replace(w, &by);
    }
    if let Some(i) = t.find(['{', '}']) {
        let from = t[i..].split_whitespace().next().unwrap_or("{");
        return Err(format!("{from} is not one of {}", WORDS.join(", ")));
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: &str = "%\nO0001 (CONSTRUCT)\n(generated)\nG21 G90 G17 G94\nG54\n(Clear: T3 6 mm)\nT3 M6\nG43 H3\nG0 Z10.000\nM3 S12000\nG0 X1.000 Y2.000\nG1 Z-1.000 F200 (plunge)\nM5\n(Walls: T4 3 mm)\nT4 M6\nG43 H4\nG0 Z10.000\nM3 S9000\nG1 X5.000 F300\nM5\nM30\n%\n";

    fn cutters() -> Vec<Named> {
        vec![Named { number: 3, name: "6 mm (long)".into(), diameter: 6.0 }, Named { number: 4, name: "3 mm".into(), diameter: 3.0 }]
    }

    #[test]
    fn as_it_is_it_changes_nothing() {
        let p = OwnPost { name: "Mine".into(), ..Default::default() };
        assert_eq!(p.write(PROGRAM, "Plate", &cutters()).unwrap(), PROGRAM);
    }

    #[test]
    fn own_lines_stand_where_they_belong() {
        let p = OwnPost {
            name: "Mine".into(),
            base: Post::Fanuc,
            start: "(FOR {design})\nG28 G91 Z0\nG90".into(),
            change: "M5\nT{number}\nM0 (put in {name}, {diameter} mm)\nG43 H{number}".into(),
            spindle_on: "G4 P2000\nM8".into(),
            spindle_off: "M9".into(),
            end: "G53 G0 Z0\nM30".into(),
            comments: Comments::Semicolon,
            numbers: 5,
            ending: "tap".into(),
            lowest_z: None,
        };
        let t = p.write(PROGRAM, "Plate <1>", &cutters()).unwrap();
        let want = "%\nO0001 ; CONSTRUCT\n; generated\nN5 G21 G90 G17 G94\nN10 G54\n; FOR Plate <1>\nN15 G28 G91 Z0\nN20 G90\n; Clear: T3 6 mm\nN25 M5\nN30 T3\nN35 M0 ; put in 6 mm _long_, 6 mm\nN40 G43 H3\nN45 G0 Z10.000\nN50 M3 S12000\nN55 G4 P2000\nN60 M8\nN65 G0 X1.000 Y2.000\nN70 G1 Z-1.000 F200 ; plunge\nN75 M9\nN80 M5\n; Walls: T4 3 mm\nN85 M5\nN90 T4\nN95 M0 ; put in 3 mm, 3 mm\nN100 G43 H4\nN105 G0 Z10.000\nN110 M3 S9000\nN115 G4 P2000\nN120 M8\nN125 G1 X5.000 F300\nN130 M9\nN135 M5\nN140 G53 G0 Z0\nN145 M30\n%\n";
        assert_eq!(t, want);
        // without comments, and what the program does is as it was
        let bare = OwnPost { comments: Comments::None, numbers: 0, ..p.clone() }.write(PROGRAM, "Plate", &cutters()).unwrap();
        assert!(!bare.contains(['(', ';']) && bare.contains("G1 Z-1.000 F200\n"));
        assert!(p.write(PROGRAM, "Plate", &cutters()[..1]).unwrap_err().contains("cutter 4"));
        let back: OwnPost = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
        assert_eq!(serde_json::from_str::<OwnPost>("{\"name\":\"Short\"}").unwrap(), OwnPost { name: "Short".into(), ..Default::default() });
    }

    fn try_at(at: At, base: Post, text: &str) -> Result<(), String> {
        let p = OwnPost { name: "Mine".into(), base, ..Default::default() };
        match at {
            At::Start => OwnPost { start: text.into(), ..p },
            At::Change => OwnPost { change: text.into(), ..p },
            At::Spindle => OwnPost { spindle_on: text.into(), ..p },
            At::End => OwnPost { end: text.into(), ..p },
        }
        .check()
    }

    #[test]
    fn what_leaves_the_machine_as_it_was_is_allowed() {
        let all = Post::ALL;
        for (at, bases, text) in [
            (At::Start, &all[..], "G28 G91 Z0\nG90"), (At::Start, &all, "G91 G28 Z0\nG28 X0 Y0\nG90"), (At::Start, &all, "G91 G30 Z0\nG90"),
            (At::Start, &all, "G53 G0 Z0\nG53 G0 X-300 Y-20"), (At::Start, &all, "g4 x2"), (At::Start, &all[..3], "G4 P0.5"), (At::Start, &[Post::Fanuc], "G4 P500"), (At::Start, &all, "G90G40G49G80"),
            (At::Start, &all, "(only words)"), (At::Start, &all, "M8 ; coolant"), (At::Start, &all, ""), (At::Start, &all, "G64 P0.01"), (At::Start, &all, "G61"), (At::Start, &all, "M0"),
            (At::Start, &[Post::LinuxCnc, Post::Grbl], "G91 G28 Z0\nG28\nG90"), (At::Start, &[Post::Fanuc, Post::Generic], "G64"),
            (At::Change, &all, "T{number} M6\nG43 H{number}"), (At::Change, &all, "M5\nT{number}\nM0 (put in {name}, {diameter} mm)\nG43 H{number}"),
            (At::Change, &all, "M9\nG49\nG91 G28 Z0\nG90\nT{number}\nM6\nG43 H{number}\nM8"), (At::Change, &all, "T{number} M6\nG91 G28 Z0\nG90\nG43 H{number}"),
            (At::Spindle, &all[..3], "G4 P2\nM8"), (At::Spindle, &all, "G4 P2000\nM8"), (At::Spindle, &all, "G4 X2"), (At::Spindle, &all, "M9"), (At::Spindle, &all[..3], "M7\nG4 P1.5"),
            (At::End, &all, "M9\nG49\nG53 G0 Z0\nM30"), (At::End, &all, "G91 G28 Z0\nG28 X0 Y0\nM30"), (At::End, &all, "M5\nM2"), (At::End, &all, "M30 (done)"),
        ] {
            for base in bases {
                assert_eq!(try_at(at, *base, text), Ok(()), "{at:?} on {base:?}: {text}");
            }
        }
    }

    /// Each of these left the machine in another state than the program was followed in, or drove it where nobody looked.
    #[test]
    fn lines_the_check_could_not_follow_are_refused() {
        use At::*;
        for (at, base, text, why) in [
            // home by way of the part
            (Start, Post::LinuxCnc, "G28 Z0", "without G91"), (Start, Post::Fanuc, "G28 X0 Y0 Z0", "without G91"), (Start, Post::Grbl, "G30 Z0", "without G91"),
            (Start, Post::Generic, "G91\nG90 G28 Z0", "without G91"), (End, Post::Generic, "G28 Z0\nM30", "without G91"), (End, Post::Generic, "G91 G28 Z-50\nM30", "only 0"),
            (End, Post::Generic, "G91 G28 Z5\nM30", "only 0"), (Change, Post::Fanuc, "G28 Z0\nT{number} M6\nG43 H{number}", "without G91"),
            // sideways while the cutter may be low
            (Start, Post::Generic, "G91 G28 X0 Y0\nG90", "Z go up first"), (End, Post::Generic, "G91 G28 X0 Y0 Z0\nM30", "in a line before"), (End, Post::Generic, "G53 G0 X0\nM30", "Z go up first"),
            (Start, Post::LinuxCnc, "G28", "all axes move at once"), (Start, Post::Grbl, "G91 G30\nG90", "all axes move at once"), (Start, Post::Fanuc, "G91 G28 Z0\nG28\nG90", "which axes"),
            // places of the machine
            (Start, Post::Generic, "G53 Z0", "goes with G0"), (Start, Post::Generic, "G53 G1 F9000 Z0", "goes with G0"), (Start, Post::Generic, "G91 G53 G0 Z0\nG90", "write G90"),
            (Start, Post::Generic, "G53 G0", "needs the axes"), (Start, Post::Generic, "G53 G28 G91 Z0", "one place"), (Spindle, Post::Generic, "G53 G0 Z0", "no moves"), (Spindle, Post::Generic, "G91 G28 Z0\nG90", "no moves"),
            // moves of one's own
            (Start, Post::Generic, "G0 X10 Y10", "own places"), (Start, Post::Generic, "X5", "own places"), (Start, Post::Generic, "G92 Z0", "own places"), (Start, Post::Generic, "G68 R90", "G68"), (Start, Post::Generic, "G1", "G1"),
            // the cutter and its length
            (Change, Post::Fanuc, "T{number} M6", "length of the cutter before"), (Change, Post::Generic, "M0 (put it in)", "length of the cutter before"), (Change, Post::Fanuc, "T{number}", "old cutter"),
            (Change, Post::Fanuc, "T{number}\nM1\nG43 H{number}", "after the cutter"), (Change, Post::Fanuc, "T{number} M6\nG43 H9", "G43 H{number}"), (Change, Post::Fanuc, "T{number} M6\nG43 H23", "G43 H{number}"),
            (Change, Post::Fanuc, "T{number} M6\nG43", "G43 H{number}"), (Change, Post::Fanuc, "T7 M6\nG43 H{number}", "T{number}"), (Change, Post::Fanuc, "T47 M6\nG43 H{number}", "T{number}"),
            (Change, Post::Fanuc, "M6\nG43 H{number}", "say which"), (Change, Post::Fanuc, "G43 H{number}\nT{number} M6", "after the cutter"), (Change, Post::Fanuc, "M0\nG43 H{number}\nT{number} M6", "comes after the change"),
            (Change, Post::Fanuc, "T{number} M6\nG43 H{number}\nG49", "takes the cutter's length away"), (Change, Post::Fanuc, "T{number} M6\nG43 H{number}\nG91 G28 Z0\nG90", "before G43"),
            (Change, Post::Fanuc, "T{number} M6\nG43 H{number} Z100", "own places"), (Change, Post::Fanuc, "T{number} M6\nG43 H{number}\nM0", "stays as it is"), (Change, Post::Fanuc, "T{number} M6 M30\nG43 H{number}", "ends the program"),
            (Spindle, Post::Generic, "G49", "cutter's length away"), (Spindle, Post::Generic, "G43 H{number}", "at its change"), (Start, Post::Generic, "M6 T1", "of its own"), (Start, Post::Generic, "T1", "of its own"), (Start, Post::Generic, "H1", "goes with G43"),
            // speed, feed and the spindle
            (Spindle, Post::Generic, "F5000", "speed and feed"), (Spindle, Post::Generic, "S30000", "speed and feed"), (Start, Post::Generic, "M3 S500", "itself"), (Start, Post::Generic, "M4 S500", "wrong way"),
            (Spindle, Post::Generic, "M5", "itself"), (Spindle, Post::Generic, "M0", "go on without it"),
            // how the rest is read
            (Start, Post::Generic, "G91", "G90"), (Start, Post::Generic, "G28 G91 Z0", "G90"), (Start, Post::Generic, "G90 G91", "cannot both"), (Start, Post::Generic, "G20", "G20"), (Start, Post::Generic, "G55", "G55"),
            (Start, Post::Generic, "G18", "G18"), (Start, Post::Generic, "G95", "G95"), (Start, Post::Generic, "G99", "G99"), (Start, Post::Generic, "G41 D1", "G41"), (Start, Post::Generic, "G61.1", "G61.1"), (Start, Post::Generic, "G28.1", "G28.1"),
            (Start, Post::LinuxCnc, "G64", "how far"), (Start, Post::LinuxCnc, "G64 P1", "how far"), (Start, Post::Generic, "G4", "how long"), (Spindle, Post::Fanuc, "G4 P2", "thousandths"),
            // what is not known, and other programs
            (Start, Post::Generic, "M98 P100", "another program"), (Start, Post::Generic, "M97 P100", "another program"), (Spindle, Post::Generic, "M99", "another program"), (Start, Post::Generic, "O100", "another program"),
            (Start, Post::Generic, "M19", "M19"), (Start, Post::Generic, "M48", "M48"), (Start, Post::Generic, "P5", "P is not"), (Start, Post::Generic, "N10 M8", "line numbers"), (Start, Post::Generic, "Q1", "Q is not"),
            (Start, Post::Generic, "M30", "ends"), (End, Post::Generic, "G53 G0 Z0", "end with"), (End, Post::Generic, "M30\nM9", "after the end"),
            (Start, Post::Generic, "#100=5", "can be read"), (Start, Post::Generic, "$H", "can be read"), (Start, Post::Generic, "G", "no number"), (Start, Post::Generic, "(open", "does not end"), (Start, Post::Generic, "M8 {speed}", "not one of"),
            (Start, Post::Generic, "{design}", "no number"), (Start, Post::Generic, "G4 P1 P2", "twice"),
        ] {
            let r = try_at(at, base, text);
            assert!(r.as_ref().is_err_and(|e| e.contains(why)), "{at:?} on {base:?}: {text}: {r:?}");
        }
        // GRBL's programs have one cutter each: what stands for its change is never written
        assert_eq!(try_at(Change, Post::Grbl, "M6"), Ok(()));
        let mine = OwnPost { name: "Mine".into(), ..Default::default() };
        assert!(OwnPost { name: "grbl".into(), ..mine.clone() }.check().is_err());
        assert!(OwnPost { ending: "n/c".into(), ..mine.clone() }.check().is_err());
        // a program that leaves the kind of move to the line before
        assert!(mine.write("G21 G90 G17 G94\nG0 Z5\nX5\nM30\n", "d", &cutters()).unwrap_err().contains("does not say G0 or G1"));
    }

    /// How low the machine's own Z may go is what the one who has it says; where nothing is said only 0 will do.
    #[test]
    fn the_machines_own_z_goes_no_lower_than_is_said() {
        let with = |z: &str, lowest_z| OwnPost { name: "Mine".into(), end: format!("G53 G0 Z{z}\nG53 G0 X0 Y0\nM30"), lowest_z, ..Default::default() }.check();
        for (z, lowest, right) in [
            ("0", None, true), ("-0.0", None, true), ("-300", None, false), ("-1", None, false), ("5", None, false),
            ("-50", Some(-50.0), true), ("-50.001", Some(-50.0), false), ("-300", Some(-50.0), false), ("0", Some(-50.0), true), ("-5", Some(0.0), false),
            // a machine whose 0 is down at the table: going there is what must not be
            ("0", Some(80.0), false), ("120", Some(80.0), true),
        ] {
            assert_eq!(with(z, lowest).is_ok(), right, "Z{z} with {lowest:?}: {:?}", with(z, lowest));
        }
        assert!(with("-300", None).unwrap_err().contains("lowest safe Z") && with("-300", Some(-50.0)).unwrap_err().contains("-50"));
        assert!(with("0", Some(f64::NAN)).is_err());
        // it counts wherever such a line can stand
        let low = |p: OwnPost| OwnPost { name: "Mine".into(), lowest_z: Some(-50.0), ..p }.check().is_err_and(|e| e.contains("below the lowest"));
        assert!(low(OwnPost { start: "G53 G0 Z-60".into(), ..Default::default() }) && low(OwnPost { change: "G53 G0 Z-60\nT{number} M6\nG43 H{number}".into(), ..Default::default() }));
        // it is kept, and is not in the file where it is not set
        let p = OwnPost { name: "Mine".into(), lowest_z: Some(-50.0), ..Default::default() };
        let t = serde_json::to_string(&p).unwrap();
        assert!(serde_json::from_str::<OwnPost>(&t).unwrap() == p && t.contains("\"lowest_z\":-50") && !serde_json::to_string(&OwnPost::default()).unwrap().contains("lowest"));
    }

    /// Whatever is set, the program itself stands there line by line as it was, but for its change of cutter and its end.
    #[test]
    fn the_program_itself_is_left_alone() {
        let p = OwnPost { name: "Mine".into(), start: "G91 G28 Z0\nG90".into(), change: "M9\nT{number} M6\nG43 H{number}".into(), spindle_on: "M8".into(), spindle_off: "M9".into(), end: "M5\nM30".into(), ..Default::default() };
        let t = p.write(PROGRAM, "Plate", &cutters()).unwrap();
        let mut rest = t.lines();
        for l in PROGRAM.lines().filter(|l| !l.contains("M6") && !l.starts_with("G43") && *l != "M30") {
            assert!(rest.any(|r| r == l), "{l}");
        }
        assert_eq!((t.matches("G43 H3").count(), t.matches("G43 H4").count(), t.matches("T3 M6").count(), t.matches("T4 M6").count()), (1, 1, 1, 1));
    }
}
