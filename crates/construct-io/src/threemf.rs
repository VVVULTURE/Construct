//! 3MF (3D Manufacturing Format) core-spec meshes: a zip with `3D/3dmodel.model` XML.
//!
//! The writer emits one object per body in millimetres. The reader takes the objects of the build,
//! those made of components too, also from other parts of the package, each part in its own unit
//! and placed by the transforms. Materials and other extensions are not read.

use construct_mesh::TriMesh;
use std::fmt::Write as _;
use std::io::{Read, Write};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn write(meshes: &[(String, TriMesh)]) -> Result<Vec<u8>, String> {
    let mut model = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n <metadata name=\"Application\">Construct</metadata>\n <resources>\n",
    );
    for (i, (name, m)) in meshes.iter().enumerate() {
        let _ = writeln!(
            model,
            "  <object id=\"{}\" type=\"model\" name=\"{}\">\n   <mesh>\n    <vertices>",
            i + 1,
            esc(name)
        );
        for p in &m.positions {
            let _ = writeln!(
                model,
                "     <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>",
                p[0], p[1], p[2]
            );
        }
        model.push_str("    </vertices>\n    <triangles>\n");
        for t in m.indices.chunks_exact(3) {
            let _ = writeln!(
                model,
                "     <triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>",
                t[0], t[1], t[2]
            );
        }
        model.push_str("    </triangles>\n   </mesh>\n  </object>\n");
    }
    model.push_str(" </resources>\n <build>\n");
    for i in 0..meshes.len() {
        let _ = writeln!(model, "  <item objectid=\"{}\"/>", i + 1);
    }
    model.push_str(" </build>\n</model>\n");
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let e = |e: zip::result::ZipError| e.to_string();
        z.start_file("[Content_Types].xml", o).map_err(e)?;
        z.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/></Types>\n").map_err(|e| e.to_string())?;
        z.start_file("_rels/.rels", o).map_err(e)?;
        z.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>\n").map_err(|e| e.to_string())?;
        z.start_file("3D/3dmodel.model", o).map_err(e)?;
        z.write_all(model.as_bytes()).map_err(|e| e.to_string())?;
        z.finish().map_err(e)?;
    }
    Ok(buf.into_inner())
}

/// Attribute value `name="…"` in a tag's text.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    loop {
        let i = rest.find(name)?;
        let before_ok = i == 0 || rest.as_bytes()[i - 1].is_ascii_whitespace();
        let after = &rest[i + name.len()..];
        let after_trim = after.trim_start();
        if before_ok && after_trim.starts_with('=') {
            let v = after_trim[1..].trim_start();
            let q = v.chars().next()?;
            if q == '"' || q == '\'' {
                let end = v[1..].find(q)?;
                return Some(&v[1..1 + end]);
            }
            return None;
        }
        rest = &rest[i + name.len()..];
    }
}

/// Most triangles, and most corners, that the copies on a plate may come to together: a few bytes
/// ask for one more copy.
const MAX_BUILT: usize = 100_000_000;

/// Where the tag that starts at `s` ends: at the first `>` outside quotes.
fn tag_end(text: &str, s: usize) -> Option<usize> {
    let mut quote = None;
    for (i, c) in text.as_bytes()[s..].iter().enumerate() {
        match (quote, c) {
            (Some(q), c) if q == c => quote = None,
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b'>') => return Some(s + i),
            _ => {}
        }
    }
    None
}

/// What stands in a comment is not there.
fn without_comments(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("<!--") {
        out += &rest[..i];
        rest = &rest[i + 4..];
        rest = &rest[rest.find("-->").ok_or("unterminated comment in 3MF")? + 3..];
    }
    Ok(out + rest)
}

fn parse_transform(t: &str) -> Result<[f64; 12], String> {
    let v: Option<Vec<f64>> = t.split_whitespace().map(|s| s.parse().ok().filter(|v: &f64| v.is_finite())).collect();
    v.and_then(|v| v.try_into().ok()).ok_or_else(|| format!("bad 3MF transform: {t}"))
}

/// Where an object's shape stands and which it is: the model part, its id, and its transform.
type Placed = (String, String, Option<[f64; 12]>);

/// What an object is made of: triangles of its own, or other objects.
#[derive(Default)]
struct Object {
    mesh: TriMesh,
    parts: Vec<Placed>,
}

/// One model part of the package.
struct Part {
    objects: std::collections::HashMap<String, Object>,
    items: Vec<Placed>,
}

/// `a` and then `b`; none is no change.
fn then(a: Option<[f64; 12]>, b: Option<[f64; 12]>) -> Option<[f64; 12]> {
    let (Some(a), Some(b)) = (a, b) else { return a.or(b) };
    let mut out = [0.0; 12];
    for r in 0..4 {
        for c in 0..3 {
            out[3 * r + c] = (0..3).map(|k| a[3 * r + k] * b[3 * k + c]).sum::<f64>() + if r == 3 { b[9 + c] } else { 0.0 };
        }
    }
    Some(out)
}

/// The name a part goes by in the package: no slash in front, and capitals do not count.
fn part_name(n: &str) -> String {
    n.trim_start_matches('/').to_ascii_lowercase()
}

/// Reads one model part, whose name is `here`; lengths come out in millimetres.
fn read_part(text: &str, here: &str) -> Result<Part, String> {
    let text = &without_comments(text)?;
    let scale = match text
        .find("<model")
        .and_then(|i| text[i..].find('>').map(|j| &text[i..i + j]))
        .and_then(|t| attr(t, "unit"))
    {
        None | Some("millimeter") => 1.0,
        Some("micron") => 0.001,
        Some("centimeter") => 10.0,
        Some("inch") => 25.4,
        Some("foot") => 304.8,
        Some("meter") => 1000.0,
        Some(u) => return Err(format!("unknown 3MF unit {u}")),
    };
    // an object used by a component or a build item
    let placed = |tag: &str| -> Result<Placed, String> {
        let id = attr(tag, "objectid").ok_or_else(|| format!("no objectid in <{tag}>"))?;
        let mut at = attr(tag, "transform").map(parse_transform).transpose()?;
        if let Some(t) = &mut at {
            t[9..].iter_mut().for_each(|v| *v *= scale);
        }
        // the production extension keeps objects in parts of their own
        let path = tag.split_whitespace().find_map(|w| w.split_once('=').map(|(k, _)| k).filter(|k| k.ends_with(":path"))).and_then(|k| attr(tag, k));
        Ok((path.map_or(here.to_string(), part_name), id.to_string(), at))
    };
    let mut part = Part { objects: Default::default(), items: vec![] };
    let mut cur: Option<(String, Object)> = None;
    let mut pos = 0;
    while let Some(i) = text[pos..].find('<') {
        let s = pos + i;
        let e = tag_end(text, s).ok_or("unterminated tag in 3MF")?;
        let tag = &text[s + 1..e];
        pos = e + 1;
        let tname = tag
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches('/');
        let local = tname.rsplit(':').next().unwrap_or(tname);
        match (local, &mut cur) {
            ("object", _) => {
                let id = attr(tag, "id").ok_or("a 3MF object has no id")?.to_string();
                cur = (!tag.ends_with('/')).then(|| (id, Object::default()));
            }
            ("/object", _) => part.objects.extend(cur.take()),
            ("vertex", Some((_, o))) => {
                let g = |n: &str| {
                    attr(tag, n)
                        .and_then(|v| v.parse::<f32>().ok())
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| format!("bad 3MF vertex: <{tag}>"))
                };
                o.mesh.positions.push([
                    g("x")? * scale as f32,
                    g("y")? * scale as f32,
                    g("z")? * scale as f32,
                ]);
            }
            ("triangle", Some((_, o))) => {
                let g = |n: &str| {
                    attr(tag, n)
                        .and_then(|v| v.parse::<u32>().ok())
                        .ok_or_else(|| format!("bad 3MF triangle: <{tag}>"))
                };
                o.mesh.indices.extend([g("v1")?, g("v2")?, g("v3")?]);
                if o.mesh.indices.len() / 3 > construct_mesh::MAX_TRIANGLES {
                    return Err("too many triangles".into());
                }
            }
            ("component", Some((_, o))) => o.parts.push(placed(tag)?),
            ("item", _) => part.items.push(placed(tag)?),
            _ => {}
        }
    }
    Ok(part)
}

/// Adds an object, and all it is made of, to `out`.
fn build(parts: &std::collections::HashMap<String, Part>, (path, id, at): &Placed, deep: u32, steps: &mut usize, out: &mut TriMesh) -> Result<(), String> {
    *steps += 1;
    if deep > 32 || *steps > 1_000_000 {
        return Err("the objects of the 3MF file are nested without end".into());
    }
    let o = parts.get(path).and_then(|p| p.objects.get(id)).ok_or_else(|| format!("the 3MF file uses object {id} of {path}, which is not there"))?;
    for (p, i, t) in &o.parts {
        build(parts, &(p.clone(), i.clone(), then(*t, *at)), deep + 1, steps, out)?;
    }
    let m = &o.mesh;
    if out.positions.len() + m.positions.len() > MAX_BUILT || (out.indices.len() + m.indices.len()) / 3 > MAX_BUILT {
        return Err("the copies in the 3MF file come to too many triangles".into());
    }
    let base = out.positions.len() as u32;
    let from = out.indices.len();
    for v in &m.positions {
        let v = match at {
            Some(t) => {
                let (x, y, zc) = (v[0] as f64, v[1] as f64, v[2] as f64);
                [
                    (x * t[0] + y * t[3] + zc * t[6] + t[9]) as f32,
                    (x * t[1] + y * t[4] + zc * t[7] + t[10]) as f32,
                    (x * t[2] + y * t[5] + zc * t[8] + t[11]) as f32,
                ]
            }
            None => *v,
        };
        out.positions.push(v);
    }
    for i in &m.indices {
        if *i as usize >= m.positions.len() {
            return Err(format!("3MF triangle index {i} out of range"));
        }
        out.indices.push(i + base);
    }
    // mirrored, the outside would face in
    let turned = at.is_some_and(|t| t[0] * (t[4] * t[8] - t[5] * t[7]) - t[1] * (t[3] * t[8] - t[5] * t[6]) + t[2] * (t[3] * t[7] - t[4] * t[6]) < 0.0);
    if turned {
        out.indices[from..].chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
    }
    Ok(())
}

pub fn read(bytes: &[u8]) -> Result<TriMesh, String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("not a 3MF file: {e}"))?;
    let names: Vec<String> = (0..z.len()).filter_map(|i| z.by_index(i).ok().and_then(|f| f.name().ok().map(|n| n.to_string()))).collect();
    let mut room = crate::MAX_ENTRY_BYTES;
    let mut text_of = |name: &str| -> Result<String, String> {
        let mut f = z.by_name(name).map_err(|e| e.to_string())?;
        if f.size() > room {
            return Err("the 3MF model is too large".into());
        }
        let mut text = String::new();
        (&mut f).take(room).read_to_string(&mut text).map_err(|e| format!("3MF model is not UTF-8 text: {e}"))?;
        room -= text.len() as u64;
        Ok(text)
    };
    // the package says which part is the model; the others only hold objects for it
    let root = names.iter().find(|n| part_name(n) == "_rels/.rels").map(|n| without_comments(&text_of(n)?)).transpose()?.and_then(|t| {
        let tags = t.split('<').filter(|t| t.starts_with("Relationship ") && attr(t, "Type").is_some_and(|k| k.ends_with("/3dmodel")));
        tags.filter_map(|t| attr(t, "Target").map(part_name)).next()
    });
    let models: Vec<&String> = names.iter().filter(|n| part_name(n).ends_with(".model") && part_name(n).starts_with("3d/")).collect();
    let main = models
        .iter()
        .find(|n| Some(part_name(n)) == root)
        .or_else(|| models.iter().find(|n| part_name(n) == "3d/3dmodel.model"))
        .or(models.first())
        .ok_or("the 3MF file has no 3D model part")?;
    let mut parts = std::collections::HashMap::new();
    let mut ask = vec![part_name(main)];
    while let Some(p) = ask.pop() {
        if parts.contains_key(&p) {
            continue;
        }
        let name = names.iter().find(|n| part_name(n) == p).ok_or_else(|| format!("the 3MF file has no part {p}, which its model uses"))?;
        let part = read_part(&text_of(name)?, &p)?;
        ask.extend(part.objects.values().flat_map(|o| &o.parts).chain(&part.items).map(|u| u.0.clone()));
        parts.insert(p, part);
    }
    let here = part_name(main);
    let mut items = std::mem::take(&mut parts.get_mut(&here).ok_or("the 3MF file has no 3D model part")?.items);
    // without a build section, take every object that no other is made of
    if items.is_empty() {
        let objects = &parts[&here].objects;
        items = objects.keys().filter(|k| !objects.values().flat_map(|o| &o.parts).any(|p| p.0 == here && p.1 == **k)).map(|k| (here.clone(), k.clone(), None)).collect();
        // the same order every time
        items.sort_by(|a, b| (a.1.len(), &a.1).cmp(&(b.1.len(), &b.1)));
    }
    let mut out = TriMesh::default();
    let mut steps = 0;
    for i in &items {
        build(&parts, i, 0, &mut steps, &mut out)?;
    }
    if out.indices.is_empty() {
        return Err("the 3MF file has no mesh".into());
    }
    if out.positions.iter().flatten().any(|v| !v.is_finite()) {
        return Err("the mesh has non-finite coordinates".into());
    }
    Ok(out)
}
