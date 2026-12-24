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

/// Whether the machine is after these lines as it was before them, and does nothing that was not
/// followed: says why not.
fn keeps(block: &str, at: At) -> Result<(), String> {
    let (mut relative, mut ends, mut changes) = (false, false, false);
    for line in block.lines() {
        let all = words(line)?;
        let has = |l: char, v: f64| all.iter().any(|w| w.0 == l && w.1 == v);
        let bad = |why: &str| Err(format!("{}: {why}", line.trim()));
        // to the machine's own places, whatever the zero is
        let home = has('G', 28.0) || has('G', 30.0) || has('G', 53.0);
        // (G4 waits for as long as P or X say)
        let moves = all.iter().any(|w| "XYZABCUVWIJKR".contains(w.0)) && !has('G', 4.0);
        if moves && !home {
            return bad("moves of your own only go to the machine's own places, with G28, G30 or G53, as nothing follows them");
        }
        if home && at == At::Spindle {
            return bad("no moves while the spindle starts or stops");
        }
        if ends && !all.is_empty() {
            return bad("this comes after the end of the program");
        }
        for (l, v) in &all {
            match (l, *v) {
                ('G', 90.0) => relative = false,
                ('G', 91.0) => relative = true,
                ('G', 0.0 | 1.0) if home => {}
                ('G', 4.0 | 9.0 | 17.0 | 21.0 | 28.0 | 30.0 | 40.0 | 49.0 | 53.0 | 61.0 | 64.0 | 80.0 | 94.0 | 98.0) => {}
                ('G', 43.0) if at == At::Change => {}
                ('G', g) => return bad(&format!("G{g} would change how the rest of the program is read")),
                ('M', 0.0 | 1.0) if at == At::Change => changes = true,
                ('M', 6.0) if at == At::Change => changes = true,
                ('M', 6.0) => return bad("a change of cutter has lines of its own"),
                ('M', 2.0 | 30.0) if at == At::End => ends = true,
                ('M', 2.0 | 30.0 | 99.0) => return bad("this ends the program"),
                ('M', 4.0) => return bad("this turns the cutter the wrong way round"),
                ('M', 3.0) => return bad("the program starts the spindle itself, with the speed of the step"),
                ('M', 5.0) if at == At::Spindle => return bad("the program stops the spindle itself"),
                _ => {}
            }
        }
    }
    if relative && at != At::End {
        return Err("after G91 there has to be a G90: the program counts from the zero".into());
    }
    if at == At::End && !ends {
        return Err("the program has to end with M30 or M2".into());
    }
    if at == At::Change && !changes {
        return Err("without M6, or M0 to wait while you do it, the machine goes on with the old cutter".into());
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
        let sample = Named { number: 1, name: "cutter".into(), diameter: 6.0 };
        for (what, text, at) in [("Start", &self.start, At::Start), ("Cutter change", &self.change, At::Change), ("Spindle on", &self.spindle_on, At::Spindle), ("Spindle off", &self.spindle_off, At::Spindle), ("End", &self.end, At::End)] {
            let text = fill(text, "design", &sample).map_err(|e| format!("{what}: {e}"))?;
            keeps(&text, at).map_err(|e| format!("{what}: {e}"))?;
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
            spindle_on: "G4 P2\nM8".into(),
            spindle_off: "M9".into(),
            end: "G53 G0 Z0\nM30".into(),
            comments: Comments::Semicolon,
            numbers: 5,
            ending: "tap".into(),
        };
        let t = p.write(PROGRAM, "Plate <1>", &cutters()).unwrap();
        let want = "%\nO0001 ; CONSTRUCT\n; generated\nN5 G21 G90 G17 G94\nN10 G54\n; FOR Plate <1>\nN15 G28 G91 Z0\nN20 G90\n; Clear: T3 6 mm\nN25 M5\nN30 T3\nN35 M0 ; put in 6 mm _long_, 6 mm\nN40 G43 H3\nN45 G0 Z10.000\nN50 M3 S12000\nN55 G4 P2\nN60 M8\nN65 G0 X1.000 Y2.000\nN70 G1 Z-1.000 F200 ; plunge\nN75 M9\nN80 M5\n; Walls: T4 3 mm\nN85 M5\nN90 T4\nN95 M0 ; put in 3 mm, 3 mm\nN100 G43 H4\nN105 G0 Z10.000\nN110 M3 S9000\nN115 G4 P2\nN120 M8\nN125 G1 X5.000 F300\nN130 M9\nN135 M5\nN140 G53 G0 Z0\nN145 M30\n%\n";
        assert_eq!(t, want);
        // without comments, and what the program does is as it was
        let bare = OwnPost { comments: Comments::None, numbers: 0, ..p.clone() }.write(PROGRAM, "Plate", &cutters()).unwrap();
        assert!(!bare.contains(['(', ';']) && bare.contains("G1 Z-1.000 F200\n"));
        assert!(p.write(PROGRAM, "Plate", &cutters()[..1]).unwrap_err().contains("cutter 4"));
        let back: OwnPost = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
        assert_eq!(serde_json::from_str::<OwnPost>("{\"name\":\"Short\"}").unwrap(), OwnPost { name: "Short".into(), ..Default::default() });
    }

    #[test]
    fn lines_the_check_could_not_follow_are_refused() {
        let mine = OwnPost { name: "Mine".into(), ..Default::default() };
        assert_eq!(mine.check(), Ok(()));
        let start = |t: &str| OwnPost { start: t.into(), ..mine.clone() }.check();
        for good in ["G28 G91 Z0\nG90", "G53 G0 Z0", "g4 x2", "G90G40G49G80", "(only words)", "M8 ; coolant", ""] {
            assert_eq!(start(good), Ok(()), "{good}");
        }
        for (bad, why) in [
            ("G0 X10 Y10", "own places"), ("X5", "own places"), ("G91", "G90"), ("G28 G91 Z0", "G90"), ("G20", "G20"), ("G55", "G55"), ("G92 Z0", "own places"),
            ("G18", "G18"), ("G95", "G95"), ("G68 R90", "own places"), ("G41 D1", "G41"), ("G1", "G1"), ("M30", "ends"), ("M99", "ends"), ("M4 S500", "wrong way"),
            ("M3 S500", "itself"), ("M6 T1", "of its own"), ("#100=5", "can be read"), ("G", "no number"), ("(open", "does not end"), ("M8 {speed}", "not one of"),
        ] {
            assert!(start(bad).is_err_and(|e| e.contains(why) && e.starts_with("Start")), "{bad}: {:?}", start(bad));
        }
        assert!(OwnPost { end: "G53 G0 Z0".into(), ..mine.clone() }.check().is_err());
        assert!(OwnPost { end: "M30\nM9".into(), ..mine.clone() }.check().is_err());
        assert!(OwnPost { change: "T{number}".into(), ..mine.clone() }.check().is_err());
        assert!(OwnPost { spindle_on: "G53 G0 Z0".into(), ..mine.clone() }.check().is_err());
        assert!(OwnPost { spindle_off: "M5".into(), ..mine.clone() }.check().is_err());
        assert!(OwnPost { name: "grbl".into(), ..mine.clone() }.check().is_err());
        assert!(OwnPost { ending: "n/c".into(), ..mine.clone() }.check().is_err());
    }
}
