//! What ogeom leaves out of the annotations of a STEP file, taken from its text: the units of
//! single figures, the shape of tolerance zones, annotations on several faces; and what it
//! cannot write. How others write them was read off the AP242 test files of NIST (PMI
//! validation, from several CAD programs) and OpenCASCADE's source.

use construct_geom::{KResult, KernelError, StepNotes};
use std::collections::HashMap;

/// The statements of a file by their number.
struct File(HashMap<u64, String>);

/// Numbers named in a text.
fn refs(s: &str) -> Vec<u64> {
    let (mut out, mut quoted, mut at) = (vec![], false, 0);
    let b = s.as_bytes();
    while at < b.len() {
        match b[at] {
            b'\'' => quoted = !quoted,
            b'#' if !quoted => {
                let from = at + 1;
                while at + 1 < b.len() && b[at + 1].is_ascii_digit() {
                    at += 1;
                }
                out.extend(s[from..=at].parse::<u64>().ok());
            }
            _ => {}
        }
        at += 1;
    }
    out
}

/// What stands in the brackets after a name in a statement, parted at its commas.
fn args<'a>(s: &'a str, name: &str) -> Option<Vec<&'a str>> {
    let mark = format!("{name}(");
    let from = s.match_indices(&mark).map(|m| m.0).find(|i| {
        let before = s[..*i].chars().next_back();
        !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') && s[..*i].matches('\'').count() % 2 == 0
    })? + mark.len();
    let (mut depth, mut quoted, mut start, mut out) = (0, false, from, vec![]);
    for (i, c) in s[from..].char_indices() {
        let i = from + i;
        match c {
            '\'' => quoted = !quoted,
            _ if quoted => {}
            '(' => depth += 1,
            ')' if depth == 0 => {
                out.push(&s[start..i]);
                return Some(out);
            }
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    None
}

/// The names of the parts a statement has.
fn parts(s: &str) -> Vec<&str> {
    let (mut out, mut quoted, mut depth) = (vec![], false, 0);
    let whole = i32::from(s.starts_with('('));
    let mut start = whole as usize;
    for (i, c) in s.char_indices() {
        match c {
            '\'' => quoted = !quoted,
            _ if quoted => {}
            '(' => {
                if depth == whole && i > start {
                    out.push(&s[start..i]);
                }
                depth += 1;
            }
            ')' => {
                depth -= 1;
                if depth == whole {
                    start = i + 1;
                }
            }
            _ => {}
        }
    }
    out
}

impl File {
    fn new(text: &str) -> File {
        // without what is blank between them, and remarks
        let (mut all, mut one, mut quoted) = (HashMap::new(), String::new(), false);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\'' {
                quoted = !quoted;
            }
            match c {
                '/' if !quoted && chars.peek() == Some(&'*') => {
                    let mut last = ' ';
                    chars.next();
                    for c in chars.by_ref() {
                        if last == '*' && c == '/' {
                            break;
                        }
                        last = c;
                    }
                }
                ';' if !quoted => {
                    if let Some((id, what)) = one.strip_prefix('#').and_then(|s| s.split_once('='))
                        && let Ok(id) = id.parse()
                    {
                        all.insert(id, what.to_string());
                    }
                    one.clear();
                }
                // (a line may end in the middle of a text)
                '\n' | '\r' => {}
                c if c.is_whitespace() && !quoted => {}
                c => one.push(c),
            }
        }
        File(all)
    }

    fn get(&self, id: u64) -> &str {
        self.0.get(&id).map_or("", |s| s.as_str())
    }

    fn with(&self, name: &str) -> Vec<(u64, &str)> {
        let mut out: Vec<_> = self.0.iter().filter(|s| parts(s.1).contains(&name)).map(|s| (*s.0, s.1.as_str())).collect();
        out.sort_unstable_by_key(|s| s.0);
        out
    }

    /// A unit in mm or radians.
    fn unit(&self, id: u64, deep: u8) -> Option<f64> {
        let s = self.get(id);
        if deep == 0 {
            return None;
        }
        if let Some(a) = args(s, "CONVERSION_BASED_UNIT") {
            return self.figure(*refs(a.get(1)?).first()?, deep - 1).map(|f| f.0);
        }
        let a = args(s, "SI_UNIT")?;
        let much = match *a.first()? {
            "$" => 1.0,
            ".MILLI." => 1e-3,
            ".CENTI." => 1e-2,
            ".DECI." => 0.1,
            ".MICRO." => 1e-6,
            ".KILO." => 1e3,
            _ => return None,
        };
        match *a.get(1)? {
            ".METRE." => Some(much * 1e3),
            ".RADIAN." => Some(much),
            _ => None,
        }
    }

    /// A figure with its unit, in mm or radians, and that unit.
    fn figure(&self, id: u64, deep: u8) -> Option<(f64, f64)> {
        let s = self.get(id);
        let a = ["MEASURE_WITH_UNIT", "LENGTH_MEASURE_WITH_UNIT", "PLANE_ANGLE_MEASURE_WITH_UNIT"].iter().find_map(|n| args(s, n).filter(|a| a.len() == 2))?;
        let inner = a[0].split_once('(').map_or(a[0], |x| x.1).trim_end_matches(')');
        let unit = self.unit(*refs(a[1]).first()?, deep)?;
        Some((inner.parse::<f64>().ok()? * unit, unit))
    }
}

/// What a size says, in mm or radians.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SizeFigures {
    pub value: Option<f64>,
    /// How far over and under it may be.
    pub bounds: Option<(f64, f64)>,
    /// A class such as H7.
    pub class: Option<String>,
    /// Only for reference.
    pub aside: bool,
    /// The largest unit it is given in.
    pub unit: f64,
    /// What it has that is not known here.
    pub odd: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToleranceFigures {
    pub size: Option<f64>,
    pub round: bool,
    /// The datums it names, where that can be told: several that are one as `A-B`, and nothing for
    /// one that is not in a system of them, which ogeom reads.
    pub datums: Option<Vec<String>>,
    pub odd: Option<String>,
}

/// Whether words beside an annotation leave it what it is: how often there is such a thing, a
/// sign, the name of a face, a datum's letter.
fn says_nothing(words: &str) -> bool {
    let w = words.trim();
    let count = w.trim_end_matches('R').trim_end().trim_end_matches(['x', 'X']).trim_end();
    let name = w.strip_prefix('F').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || c == '.'));
    let sign = (w.starts_with("\\X2\\") && w.ends_with("\\X0\\") && w.len() == 12) || (w.starts_with("#{") && w.find('}') == Some(w.len() - 1)) || (w.starts_with("<!") && w.find('>') == Some(w.len() - 1));
    w.is_empty() || w == "/n" || count.bytes().all(|b| b.is_ascii_digit()) || name || sign || (w.len() == 1 && w.bytes().all(|b| b.is_ascii_uppercase()))
}

/// The words that stand with a feature and could change what is said of it: a file has them as
/// nothing but text, such as MAX, L1<>L2 or 4 COPLANAR SURFACES.
fn words(f: &File) -> HashMap<u64, String> {
    let texts: HashMap<u64, u64> = f.with("PROPERTY_DEFINITION").into_iter().filter(|s| args(s.1, "PROPERTY_DEFINITION").is_some_and(|a| a[0] == "'semantic text'")).filter_map(|s| Some((s.0, *refs(s.1).first()?))).collect();
    let mut out: HashMap<u64, Vec<String>> = HashMap::new();
    for (_, s) in f.with("PROPERTY_DEFINITION_REPRESENTATION") {
        let [text, list] = refs(s)[..] else { continue };
        let Some(on) = texts.get(&text) else { continue };
        let lines = refs(f.get(list)).into_iter().filter_map(|i| Some(args(f.get(i), "DESCRIPTIVE_REPRESENTATION_ITEM")?.get(1)?.trim_matches('\'').to_string()));
        out.entry(*on).or_default().extend(lines);
    }
    out.into_iter()
        // (some files hang the general notes on any feature)
        .filter(|(_, l)| !l.iter().any(|w| w.trim_start().starts_with("NOTES")))
        .filter_map(|(on, l)| {
            let l: Vec<&str> = l.iter().filter(|w| !says_nothing(w)).map(|w| w.trim()).collect();
            (!l.is_empty()).then(|| (on, format!("the words '{}' with it, which are only text", l.join(" "))))
        })
        .collect()
}

/// The figures of all sizes and tolerances in the order of their numbers, in which ogeom gives
/// them.
pub fn figures(text: &str) -> (Vec<SizeFigures>, Vec<ToleranceFigures>) {
    let f = File::new(text);
    let words = words(&f);
    let mut allowed: HashMap<u64, Vec<u64>> = HashMap::new();
    for (_, s) in f.with("PLUS_MINUS_TOLERANCE") {
        if let [range, dim] = refs(s)[..] {
            allowed.entry(dim).or_default().push(range);
        }
    }
    let sizes = f.with("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION").into_iter().map(|(_, s)| {
        let mut out = SizeFigures::default();
        let [dim, list] = refs(s)[..] else { return out };
        let (mut own, mut least, mut most, mut others) = (None, None, None, vec![]);
        for id in refs(f.get(list)) {
            let s = f.get(id);
            let Some((v, unit)) = f.figure(id, 4) else {
                if parts(s).iter().any(|p| p.ends_with("MEASURE_WITH_UNIT")) {
                    out.odd = Some("a unit that is not known here".into());
                }
                // a mark that makes it another kind of size, or several
                match args(s, "DESCRIPTIVE_REPRESENTATION_ITEM") {
                    Some(a) if a.get(1) == Some(&"'auxiliary'") => out.aside = true,
                    Some(a) if a.get(1).is_some_and(|w| says_nothing(w.trim_matches('\''))) => {}
                    Some(a) => out.odd = Some(format!("the mark {}", a.get(1).unwrap_or(&""))),
                    None if parts(s).contains(&"COMPOUND_REPRESENTATION_ITEM") => out.odd = Some("several marks".into()),
                    None => {}
                }
                continue;
            };
            out.unit = out.unit.max(unit);
            if refs(s).iter().any(|q| f.get(*q).starts_with("TYPE_QUALIFIER(")) {
                out.odd = Some("a qualifier such as a maximum".into());
            }
            match args(s, "REPRESENTATION_ITEM").and_then(|a| a.first().copied()).unwrap_or("") {
                "'nominal value'" => own = Some(v),
                "'upper limit'" => most = Some(v),
                "'lower limit'" => least = Some(v),
                _ => others.push(v),
            }
        }
        // files that do not say which is which
        others.sort_by(f64::total_cmp);
        match (own, &others[..]) {
            (None, [one]) => own = Some(*one),
            (None, [a, b]) if least.is_none() && most.is_none() => (least, most) = (Some(*a), Some(*b)),
            (None, [a, b, c]) if least.is_none() && most.is_none() => (least, own, most) = (Some(*a), Some(*b), Some(*c)),
            (_, []) => {}
            _ => out.odd = Some("more figures than are known here".into()),
        }
        if let (Some(a), Some(b)) = (least, most) {
            let v = own.unwrap_or((a + b) / 2.0);
            (own, out.bounds) = (Some(v), Some((b - v, a - v)));
        } else if least.is_some() || most.is_some() {
            out.odd = Some("a limit on one side only".into());
        }
        out.value = own;
        for range in allowed.get(&dim).into_iter().flatten() {
            let s = f.get(*range);
            if let Some(a) = args(s, "LIMITS_AND_FITS") {
                let class = format!("{}{}", a.first().unwrap_or(&"").trim_matches('\''), a.get(2).unwrap_or(&"").trim_matches('\''));
                if class.len() > 1 && class.ends_with(|c: char| c.is_ascii_digit()) { out.class = Some(class) } else { out.odd = Some("a fit that is not known here".into()) }
            } else if let [lower, upper] = refs(s)[..]
                && let (Some(l), Some(u)) = (f.figure(lower, 4), f.figure(upper, 4))
            {
                out.bounds = Some((u.0, l.0));
            } else {
                out.odd = Some("a tolerance that is not known here".into());
            }
        }
        if out.odd.is_none() {
            out.odd = std::iter::once(dim).chain(refs(f.get(dim))).find_map(|i| words.get(&i).cloned());
        }
        out
    });
    let zones = f.with("TOLERANCE_ZONE");
    let more: Vec<u64> = f.0.values().filter(|s| parts(s).iter().any(|p| p.ends_with("ZONE_DEFINITION") && *p != "TOLERANCE_ZONE_DEFINITION")).flat_map(|s| refs(s)).collect();
    // its own name among those of its parts, as ogeom takes it
    let general = ["GEOMETRIC_TOLERANCE", "PLUS_MINUS_TOLERANCE"];
    let own = |s: &str| parts(s).into_iter().find(|p| p.ends_with("_TOLERANCE") && !general.contains(p) && !p.starts_with("GEOMETRIC_TOLERANCE_WITH")).map(str::to_string);
    let mut all: Vec<(u64, &str, String)> = f.0.iter().filter_map(|s| Some((*s.0, s.1.as_str(), own(s.1)?))).collect();
    all.sort_unstable_by_key(|s| s.0);
    let tolerances = all.into_iter().map(|(id, s, name)| {
        let a = args(s, "GEOMETRIC_TOLERANCE").or_else(|| args(s, &name)).unwrap_or_default();
        let first = |i: usize| a.get(i).and_then(|a| refs(a).first().copied()).unwrap_or(0);
        let mut out = ToleranceFigures { size: f.figure(first(2), 4).map(|v| v.0), ..Default::default() };
        let odd = [("GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT", "it is for each so much of the face"), ("GEOMETRIC_TOLERANCE_WITH_DEFINED_AREA_UNIT", "it is for each so much of the face"), ("GEOMETRIC_TOLERANCE_WITH_MAXIMUM_TOLERANCE", "it has a largest value"), ("UNEQUALLY_DISPOSED_GEOMETRIC_TOLERANCE", "its zone lies more to one side"), ("MODIFIED_GEOMETRIC_TOLERANCE", "it has a modifier")];
        let known = ["GEOMETRIC_TOLERANCE", "GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE", "GEOMETRIC_TOLERANCE_WITH_MODIFIERS", &name];
        out.odd = odd.iter().find(|o| parts(s).contains(&o.0)).map(|o| o.1.to_string());
        if out.odd.is_none() && parts(s).iter().any(|p| !known.contains(p)) {
            out.odd = Some("it has something that is not known here".into());
        }
        let what = parts(f.get(first(3)));
        if what.iter().any(|p| p.starts_with("ALL_AROUND") || p.starts_with("BETWEEN")) {
            out.odd = Some("it goes all round, or from one place to another".into());
        }
        if let Some(w) = words.get(&first(3)).or_else(|| words.get(&id)).filter(|_| out.odd.is_none()) {
            out.odd = Some(format!("it has {w}"));
        }
        // its datums: in a system of them, or each by itself
        let named = args(s, "GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE").and_then(|d| d.first().copied()).or_else(|| a.get(4).copied()).unwrap_or("");
        let mut modified = false;
        out.datums = refs(named).into_iter().map(|d| {
            let Some(l) = args(f.get(d), "DATUM_SYSTEM") else { return Some(vec![String::new()]) };
            refs(l.get(4)?).into_iter().map(|c| {
                let a = args(f.get(c), "DATUM_REFERENCE_COMPARTMENT")?;
                modified |= a.get(5).is_some_and(|m| *m != "$");
                // (ogeom takes the first alone of several that are one datum: COMMON_DATUM_LIST)
                let letters = refs(a.get(4)?).into_iter().map(|e| {
                    let of = match args(f.get(e), "DATUM_REFERENCE_ELEMENT") {
                        Some(a) => {
                            modified |= a.get(5).is_some_and(|m| *m != "$");
                            *refs(a.get(4)?).first()?
                        }
                        None => e,
                    };
                    Some(args(f.get(of), "DATUM")?.get(4)?.trim_matches('\'').to_string()).filter(|l| !l.is_empty())
                });
                letters.collect::<Option<Vec<_>>>().map(|l| l.join("-")).filter(|l| !l.is_empty())
            }).collect::<Option<Vec<_>>>()
        }).collect::<Option<Vec<_>>>().map(|l| l.concat());
        if modified {
            out.odd = Some("it has modifiers that are not known here".into());
        }
        for (zone, z) in &zones {
            let Some(a) = args(z, "TOLERANCE_ZONE").filter(|a| a.len() == 6 && refs(a[4]).contains(&id)) else { continue };
            let form = refs(a[5]).first().map_or("", |i| f.get(*i));
            let is = |of: &[&str]| of.iter().any(|f| form.contains(f));
            out.round |= is(&["cylindrical or circular", "within a cylinder", "within a circle"]);
            if is(&["spher"]) {
                out.odd = Some("its zone is a ball".into());
            } else if !out.round && !is(&["between two"]) {
                out.odd = Some("its zone has a form that is not known here".into());
            }
            if more.contains(zone) {
                out.odd = Some("its zone stands out, or changes".into());
            }
        }
        out
    });
    (sizes.collect(), tolerances.collect())
}

/// The text with each annotation tied to its own faces and nothing else, where a file ties them
/// by way of others. ogeom does not read sets of faces, nor what is derived from others (the
/// middle of a hole); and it follows the ties of a whole and its parts both ways, by which one
/// hole of three gets the faces of all three.
pub fn tied(text: &str) -> Option<String> {
    let link = "SHAPE_ASPECT_RELATIONSHIP";
    if ![link, "SHAPE_ASPECT_DERIVING_RELATIONSHIP", "ITEM_IDENTIFIED_REPRESENTATION_USAGE"].iter().any(|n| text.contains(n)) {
        return None;
    }
    let f = File::new(text);
    let mut next = f.0.keys().max()?.checked_add(1).filter(|n| *n < 1 << 60)?;
    // what each has of its own, and its parts
    let mut own: HashMap<u64, Vec<(String, u64)>> = HashMap::new();
    for name in ["GEOMETRIC_ITEM_SPECIFIC_USAGE", "ITEM_IDENTIFIED_REPRESENTATION_USAGE"] {
        for (_, s) in f.with(name) {
            let Some(a) = args(s, name).filter(|a| a.len() == 5) else { continue };
            let Some(on) = refs(a[2]).first().copied() else { continue };
            own.entry(on).or_default().extend(refs(a[4]).into_iter().map(|i| (a[3].to_string(), i)));
        }
    }
    let mut parts_of: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut links = vec![];
    for name in [link, "SHAPE_ASPECT_DERIVING_RELATIONSHIP"] {
        for (id, s) in f.with(name) {
            links.push(id);
            let Some(a) = args(s, link).filter(|a| a.len() == 4).or_else(|| args(s, name)) else { continue };
            let [Some(whole), Some(part)] = [2, 3].map(|i| a.get(i).and_then(|a| refs(a).first().copied())) else { continue };
            // (a datum is the last of the chain from its feature: there it is the other way round)
            let (whole, part) = if parts(f.get(part)).contains(&"DATUM") { (part, whole) } else { (whole, part) };
            parts_of.entry(whole).or_default().push(part);
        }
    }
    let mut more = String::new();
    let mut wholes: Vec<u64> = parts_of.keys().chain(own.keys()).copied().collect();
    wholes.sort_unstable();
    wholes.dedup();
    for on in wholes {
        let (mut seen, mut at) = (vec![on], 0);
        while at < seen.len() {
            for p in parts_of.get(&seen[at]).into_iter().flatten() {
                if !seen.contains(p) {
                    seen.push(*p);
                }
            }
            at += 1;
        }
        let mut items: Vec<&(String, u64)> = seen.iter().filter_map(|a| own.get(a)).flatten().collect();
        items.sort_unstable();
        items.dedup();
        for (of, item) in items {
            more += &format!("#{next}=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#{on},{of},#{item});\n");
            next += 1;
        }
    }
    // without the ties themselves, which would be followed again
    let links: std::collections::HashSet<u64> = links.into_iter().collect();
    let mut out = String::with_capacity(text.len() + more.len());
    let end = text.rfind("ENDSEC")?;
    // (a statement begins at its number: a remark may stand before it, with any marks in it)
    let (mut one, mut number, mut quoted, mut remark, mut last) = (0, None, false, false, ' ');
    for (i, c) in text[..end].char_indices() {
        match c {
            '/' if remark && last == '*' => remark = false,
            _ if remark => {}
            '*' if !quoted && last == '/' => remark = true,
            '\'' => quoted = !quoted,
            '#' if !quoted && number.is_none() => number = Some(i + 1),
            ';' if !quoted => {
                let id = number.take().and_then(|n| text[n..i].split_once('=')).and_then(|s| s.0.trim().parse::<u64>().ok());
                if !id.is_some_and(|id| links.contains(&id)) {
                    out += &text[one..=i];
                }
                one = i + 1;
            }
            _ => {}
        }
        last = c;
    }
    Some(format!("{out}{}{more}{}", &text[one..end], &text[end..]))
}

/// Makes a file with annotations say it is AP242, which has them, where ogeom always says AP214;
/// the words are those OpenCASCADE writes (StepAP214_Protocol.cxx, STEPConstruct_ContextTool.cxx).
/// And writes what ogeom does not: which tolerances have a round zone, and the feature a datum
/// is of, by way of which others tie it to its face.
pub fn as_ap242(text: String, notes: &StepNotes) -> KResult<String> {
    let lost = |what: &str| KernelError::Failed(format!("the STEP file has no {what} where it was looked for"));
    let mut out = text;
    for (from, to) in [
        ("FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));", "FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {1 0 10303 442 1 1 4 }'));"),
        ("APPLICATION_CONTEXT('automotive design')", "APPLICATION_CONTEXT('Managed model based 3d engineering')"),
        ("APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2010,", "APPLICATION_PROTOCOL_DEFINITION('international standard','ap242_managed_model_based_3d_engineering',2013,"),
    ] {
        if out.matches(from).count() != 1 {
            return Err(lost("header"));
        }
        out = out.replacen(from, to, 1);
    }
    let f = File::new(&out);
    let mut next = f.0.keys().max().map_or(1, |m| m + 1);
    let mut more = String::new();
    for t in notes.tolerances.iter().filter(|t| t.round) {
        let name = format!("'{}'", t.name);
        let (id, on) = f.0.iter().find_map(|(id, s)| {
            let a = parts(s).into_iter().filter(|p| p.ends_with("_TOLERANCE")).filter_map(|p| args(s, p)).find(|a| a.len() > 3 && a[0] == name)?;
            Some((*id, *refs(a[3]).first()?))
        }).ok_or_else(|| lost("tolerance"))?;
        let of = args(f.get(on), "SHAPE_ASPECT").and_then(|a| a.get(2).copied()).ok_or_else(|| lost("feature"))?;
        more += &format!("#{next}=TOLERANCE_ZONE_FORM('cylindrical or circular');\n#{}=TOLERANCE_ZONE('','',{of},.F.,(#{id}),#{next});\n", next + 1);
        next += 2;
    }
    for (datum, s) in f.with("DATUM") {
        let of = args(s, "DATUM").and_then(|a| a.get(2).copied()).ok_or_else(|| lost("datum"))?;
        more += &format!("#{next}=DATUM_FEATURE('','',{of},.T.);\n#{}=SHAPE_ASPECT_RELATIONSHIP('','',#{next},#{datum});\n", next + 1);
        let (from, to) = (format!("GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#{datum},"), format!("GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#{next},"));
        if !out.contains(&from) {
            return Err(lost("face of a datum"));
        }
        out = out.replace(&from, &to);
        next += 2;
    }
    let end = out.rfind("ENDSEC;").ok_or_else(|| lost("end"))?;
    out.insert_str(end, &more);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Figures in their own units, whatever that of the shape is; and what would say something
    /// else without what is not known here is called odd.
    #[test]
    fn figures_have_their_own_units() {
        let text = "DATA;\n#1=(CONVERSION_BASED_UNIT('inch',#2)LENGTH_UNIT()NAMED_UNIT(#3));#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#4);
#4=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.)); /* a ; remark ' */ #5=(CONVERSION_BASED_UNIT('DEGREE',#6)NAMED_UNIT(#3)PLANE_ANGLE_UNIT());
#6=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925199433),#7);#7=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#10=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE(0.5),#1)REPRESENTATION_ITEM('nominal
 value'));
#11=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE(0.01),#1)REPRESENTATION_ITEM(''));
#12=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE(-2.0E-1),#4)REPRESENTATION_ITEM(''));
#13=(MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(90.),#5)PLANE_ANGLE_MEASURE_WITH_UNIT()REPRESENTATION_ITEM(''));
#14=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE(12.8),#4)REPRESENTATION_ITEM('upper limit'));
#15=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE(12.6),#4)REPRESENTATION_ITEM('lower limit'));
#16=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE(3.),#4)QUALIFIED_REPRESENTATION_ITEM((#17))REPRESENTATION_ITEM(''));#17=TYPE_QUALIFIER('maximum');
#20=SHAPE_DIMENSION_REPRESENTATION('',(#10),#99);#21=SHAPE_DIMENSION_REPRESENTATION('',(#13),#99);#22=SHAPE_DIMENSION_REPRESENTATION('',(#14,#10,#15),#99);#23=SHAPE_DIMENSION_REPRESENTATION('',(#16),#99);
#30=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#40,#20);#31=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#41,#21);#32=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#42,#22);#33=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#43,#23);
#50=TOLERANCE_VALUE(#12,#11);#51=PLUS_MINUS_TOLERANCE(#50,#40);#52=LIMITS_AND_FITS('H','hole','7','');#53=PLUS_MINUS_TOLERANCE(#52,#43);
#60=FLATNESS_TOLERANCE('it''s #1, (flat)','',#11,#70);#61=(GEOMETRIC_TOLERANCE('','',#12,#70)GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE((#80))POSITION_TOLERANCE());#62=(FLATNESS_TOLERANCE()GEOMETRIC_TOLERANCE('','',#11,#70)GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT(#10));
#70=SHAPE_ASPECT('','',#99,.T.);#71=TOLERANCE_ZONE_FORM('cylindrical or circular');#72=TOLERANCE_ZONE('','',#99,.F.,(#61),#71);
ENDSEC;";
        let (sizes, tolerances) = figures(text);
        let near = |a: Option<f64>, b: f64| assert!((a.unwrap() - b).abs() < 1e-9, "{a:?} {b}");
        assert_eq!((sizes.len(), tolerances.len()), (4, 3));
        near(sizes[0].value, 12.7);
        let b = sizes[0].bounds.unwrap();
        (near(Some(b.0), 0.254), near(Some(b.1), -0.2));
        near(sizes[1].value, std::f64::consts::FRAC_PI_2);
        near(sizes[2].value, 12.7);
        let b = sizes[2].bounds.unwrap();
        (near(Some(b.0), 0.1), near(Some(b.1), -0.1));
        assert!(sizes[..3].iter().all(|s| s.odd.is_none()) && sizes[3].odd.is_some());
        assert_eq!(sizes[3].class.as_deref(), Some("H7"));
        near(tolerances[0].size, 0.254);
        near(tolerances[1].size, -0.2);
        assert_eq!(tolerances.iter().map(|t| (t.round, t.odd.is_some())).collect::<Vec<_>>(), [(false, false), (true, false), (false, true)]);
    }

    /// What stands beside a figure only as a mark or as words, and changes what it says, is not
    /// lost without a word; nor a datum, nor what a common one has of its own.
    #[test]
    fn marks_and_words_are_not_lost() {
        let text = "DATA;
#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));#2=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE(5.),#1)REPRESENTATION_ITEM(''));
#3=DESCRIPTIVE_REPRESENTATION_ITEM('dimensional note','auxiliary');#4=DESCRIPTIVE_REPRESENTATION_ITEM('dimensional note','theoretical');
#5=SHAPE_DIMENSION_REPRESENTATION('',(#2,#3),#99);#6=SHAPE_DIMENSION_REPRESENTATION('',(#2,#4),#99);#7=SHAPE_DIMENSION_REPRESENTATION('',(#2),#99);
#10=DIMENSIONAL_SIZE(#20,'radius');#11=DIMENSIONAL_SIZE(#21,'radius');#12=DIMENSIONAL_SIZE(#22,'radius');
#14=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#10,#5);#15=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#10,#6);#16=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#11,#7);#17=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#12,#7);
#20=SHAPE_ASPECT('','',#99,.T.);#21=SHAPE_ASPECT('','',#99,.T.);#22=SHAPE_ASPECT('','',#99,.T.);
#30=PROPERTY_DEFINITION('semantic text','',#21);#31=DESCRIPTIVE_REPRESENTATION_ITEM('','2X');#32=DESCRIPTIVE_REPRESENTATION_ITEM('','MAX');#33=REPRESENTATION('',(#31,#32),#99);#34=PROPERTY_DEFINITION_REPRESENTATION(#30,#33);
#35=PROPERTY_DEFINITION('semantic text','',#22);#36=REPRESENTATION('',(#31),#99);#37=PROPERTY_DEFINITION_REPRESENTATION(#35,#36);
#40=FLATNESS_TOLERANCE('','',#2,#21);#41=FLATNESS_TOLERANCE('','',#2,#20);
#42=(GEOMETRIC_TOLERANCE('','',#2,#20)GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE((#50))POSITION_TOLERANCE());#43=(GEOMETRIC_TOLERANCE('','',#2,#20)GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE((#51))POSITION_TOLERANCE());
#44=(GEOMETRIC_TOLERANCE('','',#2,#20)NEW_KIND_OF_THING()POSITION_TOLERANCE());#45=POSITION_TOLERANCE('','',#2,#20);#46=TOLERANCE_ZONE_FORM('within a sphere');#47=TOLERANCE_ZONE('','',#99,.F.,(#45),#46);
#50=DATUM_SYSTEM('','',#99,.F.,(#52,#53));#51=DATUM_SYSTEM('','',#99,.F.,(#54));#52=DATUM_REFERENCE_COMPARTMENT('','',#99,.F.,#60,$);#53=DATUM_REFERENCE_COMPARTMENT('','',#99,.F.,COMMON_DATUM_LIST((#55,#57)),$);
#54=DATUM_REFERENCE_COMPARTMENT('','',#99,.F.,COMMON_DATUM_LIST((#55,#56)),$);#55=DATUM_REFERENCE_ELEMENT('','',#99,.F.,#60,$);#56=DATUM_REFERENCE_ELEMENT('','',#99,.F.,#61,(SIMPLE_DATUM_REFERENCE_MODIFIER(.MAXIMUM_MATERIAL_REQUIREMENT.)));#57=DATUM_REFERENCE_ELEMENT('','',#99,.F.,#61,$);#60=DATUM('','',#99,.F.,'A');#61=DATUM('','',#99,.F.,'B');
ENDSEC;";
        let (sizes, tolerances) = figures(text);
        assert_eq!(sizes.iter().map(|s| (s.aside, s.odd.is_some())).collect::<Vec<_>>(), [(true, false), (false, true), (false, true), (false, false)]);
        assert!(sizes[2].odd.as_ref().unwrap().contains("'MAX'"), "{:?}", sizes[2]);
        assert_eq!(tolerances.iter().map(|t| (t.datums.clone().unwrap(), t.odd.is_some())).collect::<Vec<_>>(), [(vec![], true), (vec![], false), (vec!["A".to_string(), "A-B".into()], false), (vec!["A-B".into()], true), (vec![], true), (vec![], true)]);
    }

    /// Each annotation gets the faces of what it is on: a set, a group with all its holes, one
    /// hole of the group with its own alone, what is derived from a hole, a datum by its feature.
    #[test]
    fn annotations_are_tied_to_their_own_faces() {
        let text = "DATA;\n#1=ADVANCED_FACE('a;b');\n#7=ITEM_IDENTIFIED_REPRESENTATION_USAGE('',$,#3,#4,SET_REPRESENTATION_ITEM((#1,#2)));
#10=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#20,#4,#11);#12=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#21,#4,#13);
#20=SHAPE_ASPECT('','',#99,.T.);#21=SHAPE_ASPECT('','',#99,.T.);#22=COMPOSITE_GROUP_SHAPE_ASPECT('','',#99,.T.);#23=CENTRE_OF_SYMMETRY('','',#99,.F.);#24=DATUM('','',#99,.F.,'A');
#30=SHAPE_ASPECT_RELATIONSHIP('','',#22,#20);
#31=SHAPE_ASPECT_RELATIONSHIP('','',#22,#21); /* the hole's; */ #32=SHAPE_ASPECT_DERIVING_RELATIONSHIP('','',#23,#21);#33=SHAPE_ASPECT_RELATIONSHIP('','',#20,#24);\nENDSEC;\nEND-ISO-10303-21;\n";
        let got = tied(text).unwrap();
        assert!(got.starts_with("DATA;\n#1=ADVANCED_FACE('a;b');") && got.ends_with("ENDSEC;\nEND-ISO-10303-21;\n") && !got.contains("RELATIONSHIP("), "{got}");
        let f = File::new(&got);
        let on = |id: u64| {
            let mut l: Vec<u64> = f.with("GEOMETRIC_ITEM_SPECIFIC_USAGE").iter().filter_map(|s| args(s.1, "GEOMETRIC_ITEM_SPECIFIC_USAGE")).filter(|a| a[2] == format!("#{id}")).flat_map(|a| refs(a[4])).collect();
            l.sort_unstable();
            l.dedup();
            l
        };
        assert_eq!([3, 20, 21, 22, 23, 24].map(on), [vec![1, 2], vec![11], vec![13], vec![11, 13], vec![13], vec![11]]);
        assert!(tied("DATA;\n#1=X();\nENDSEC;").is_none());
    }
}
