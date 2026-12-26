//! File I/O.
//!
//! **The native format** (`.construct`) is a zip archive:
//!
//! ```text
//! manifest.json        format name, version, writer, attachment list
//! document.json        the Document (parameters, sketches, timeline, …) as JSON
//! attachments/<name>   embedded imports, byte for byte
//! history.json         earlier versions (see `versions`), their content in history/<n>
//! ```
//!
//! It holds no geometry: opening a file replays the timeline. Saving is atomic: the archive
//! is written to a temporary file in the same folder, read back and checked, then moved over
//! the target; the previous file is kept as `<name>.construct.bak`.
//!
//! Imported files are data: nothing in them is ever executed.

mod hand;
pub mod addin;
pub mod labels;
pub mod named;
pub mod advice;
pub mod analysis;
pub mod animation;
pub mod drawing;
pub mod recognise;
pub mod organic;
pub mod scan;
pub mod taken;
mod stepnotes;
mod balloons;
mod holes;
pub mod generative;
pub mod threemf;
mod derive;
pub use derive::*;
pub mod versions;
mod numbers;
pub use numbers::*;

use std::collections::BTreeMap;
use construct_mesh::TriMesh;
use construct_model::engine::{Engine, MeshBody, Scene, SceneBodyKind};
use construct_model::{BodyId, Document};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const FORMAT_NAME: &str = "construct";
/// Largest single entry read from an archive (zip-bomb guard).
pub const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;
/// Most that all embedded files of an archive may come to together.
const MAX_FILES_BYTES: usize = 4 * 1024 * 1024 * 1024;
/// Most entries read from an archive.
pub const MAX_ENTRIES: usize = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub format_version: u32,
    pub writer: String,
    pub attachments: Vec<String>,
}

#[derive(Debug)]
pub enum IoError {
    Io(std::io::Error),
    Format(String),
}

impl std::fmt::Display for IoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IoError::Io(e) => write!(f, "{e}"),
            IoError::Format(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for IoError {}
impl From<std::io::Error> for IoError {
    fn from(e: std::io::Error) -> Self {
        IoError::Io(e)
    }
}
impl From<zip::result::ZipError> for IoError {
    fn from(e: zip::result::ZipError) -> Self {
        IoError::Format(format!("archive error: {e}"))
    }
}

fn fmt_err(s: impl Into<String>) -> IoError {
    IoError::Format(s.into())
}

/// Serialises a document to archive bytes.
pub fn to_bytes(doc: &Document) -> Result<Vec<u8>, IoError> {
    archive(doc, &[])
}

fn archive(doc: &Document, versions: &[versions::Version]) -> Result<Vec<u8>, IoError> {
    let json = doc.to_json();
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let manifest = Manifest {
            format: FORMAT_NAME.into(),
            format_version: doc.format_needed(),
            writer: format!("Construct {}", construct_model::version()),
            attachments: doc.attachments.keys().cloned().collect(),
        };
        z.start_file("manifest.json", opts)?;
        z.write_all(serde_json::to_string_pretty(&manifest).unwrap().as_bytes())?;
        z.start_file("document.json", opts)?;
        z.write_all(json.as_bytes())?;
        for (name, bytes) in &doc.attachments {
            z.start_file(format!("attachments/{name}"), opts)?;
            z.write_all(bytes)?;
        }
        versions::write(&mut z, doc, &json, versions)?;
        z.finish()?;
    }
    Ok(buf.into_inner())
}

fn read_entry<R: Read + std::io::Seek>(
    z: &mut zip::ZipArchive<R>,
    name: &str,
) -> Result<Vec<u8>, IoError> {
    let mut f = z
        .by_name(name)
        .map_err(|_| fmt_err(format!("the file has no {name}")))?;
    if f.size() > MAX_ENTRY_BYTES {
        return Err(fmt_err(format!(
            "{name} is larger than {MAX_ENTRY_BYTES} bytes"
        )));
    }
    let mut out = Vec::new();
    (&mut f).take(MAX_ENTRY_BYTES + 1).read_to_end(&mut out)?;
    if out.len() as u64 > MAX_ENTRY_BYTES {
        return Err(fmt_err(format!("{name} expands past the size limit")));
    }
    Ok(out)
}

fn safe_attachment_name(n: &str) -> bool {
    !n.is_empty()
        && !n.contains('/')
        && !n.contains('\\')
        && !n.starts_with('.')
        && !n.contains("..")
        && !n.contains(':')
}

/// Parses archive bytes into a document.
pub fn from_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    from_bytes_within(bytes, MAX_FILES_BYTES)
}

fn from_bytes_within(bytes: &[u8], most: usize) -> Result<Document, IoError> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| fmt_err(format!("not a Construct file: {e}")))?;
    if z.len() > MAX_ENTRIES {
        return Err(fmt_err("the archive has too many entries"));
    }
    let manifest: Manifest = serde_json::from_slice(&read_entry(&mut z, "manifest.json")?)
        .map_err(|e| fmt_err(format!("manifest.json is invalid: {e}")))?;
    if manifest.format != FORMAT_NAME {
        return Err(fmt_err(format!(
            "not a Construct file (format '{}')",
            manifest.format
        )));
    }
    let text = String::from_utf8(read_entry(&mut z, "document.json")?)
        .map_err(|_| fmt_err("document.json is not UTF-8"))?;
    let mut doc = Document::from_json(&text).map_err(fmt_err)?;
    let mut total = 0;
    for name in &manifest.attachments {
        // named again and again, it would be unpacked as often
        if doc.attachments.contains_key(name) {
            continue;
        }
        if !safe_attachment_name(name) {
            return Err(fmt_err(format!(
                "refusing attachment with unsafe name {name:?}"
            )));
        }
        let bytes = read_entry(&mut z, &format!("attachments/{name}"))?;
        total += bytes.len();
        if total > most {
            return Err(fmt_err("the embedded files expand past the size limit"));
        }
        doc.attachments.insert(name.clone(), bytes);
    }
    Ok(doc)
}

pub fn load(path: &Path) -> Result<Document, IoError> {
    let bytes = std::fs::read(path)?;
    from_bytes(&bytes)
}

/// Saves atomically, keeping the previous file as `.bak` and adding the design to the versions
/// kept in the file. Returns the backup path if one was made.
pub fn save(doc: &Document, path: &Path) -> Result<Option<PathBuf>, IoError> {
    let old = std::fs::read(path).ok();
    let secs = |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let old_time = std::fs::metadata(path).and_then(|m| m.modified()).map_or(0, secs);
    let versions = match versions::after_save(old.as_deref(), old_time, doc, &doc.to_json(), secs(std::time::SystemTime::now())) {
        Ok(v) => v,
        // a damaged history cannot be carried on: the file holding it is kept whole
        Err(_) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let free = (1..).map(|n| path.with_file_name(format!("{name}.history-{n}.bak"))).find(|p| !p.exists()).expect("some number is free");
            std::fs::copy(path, free)?;
            versions::after_save(None, 0, doc, &doc.to_json(), secs(std::time::SystemTime::now()))?
        }
    };
    save_with(doc, path, &versions)
}

/// Saves without any earlier versions, for a new file or a recovery copy.
pub fn save_fresh(doc: &Document, path: &Path) -> Result<Option<PathBuf>, IoError> {
    save_with(doc, path, &[])
}

fn save_with(doc: &Document, path: &Path, versions: &[versions::Version]) -> Result<Option<PathBuf>, IoError> {
    let bytes = archive(doc, versions)?;
    // Verify before touching anything on disk.
    check(&bytes, doc, versions)?;
    let mut backup = None;
    if path.exists() {
        let file = path.file_name().ok_or_else(|| fmt_err("no file name"))?.to_string_lossy();
        let bak = path.with_file_name(format!("{file}.bak"));
        // a backup of a file that was read-only at the time is so too, and could not be replaced
        if let Ok(mut m) = std::fs::metadata(&bak).map(|m| m.permissions())
            && m.readonly()
        {
            #[cfg(windows)]
            #[allow(clippy::permissions_set_readonly_false)]
            m.set_readonly(false);
            #[cfg(unix)]
            std::os::unix::fs::PermissionsExt::set_mode(&mut m, 0o644);
            std::fs::set_permissions(&bak, m)?;
        }
        std::fs::copy(path, &bak)?;
        backup = Some(bak);
    }
    replace_file(path, &bytes)?;
    Ok(backup)
}

fn check(bytes: &[u8], doc: &Document, versions: &[versions::Version]) -> Result<(), IoError> {
    let read = from_bytes(bytes)?;
    if read.to_json() != doc.to_json() || read.attachments != doc.attachments || versions::from_archive(bytes)? != versions {
        return Err(fmt_err(
            "internal error: the saved archive does not read back identically; nothing was written",
        ));
    }
    Ok(())
}

/// Writes a file in one step, so a failure leaves the old one as it was.
fn replace_file(path: &Path, bytes: &[u8]) -> Result<(), IoError> {
    let file = path.file_name().ok_or_else(|| fmt_err("no file name"))?.to_string_lossy();
    let tmp = path.with_file_name(format!(".{file}.tmp-{}", std::process::id()));
    let written = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    written.inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

// ---- meshes ------------------------------------------------------------------------------

/// Decodes an embedded mesh for the engine (STL, OBJ, 3MF).
pub fn decode_mesh(name: &str, bytes: &[u8]) -> Result<MeshBody, String> {
    let m = if name.to_ascii_lowercase().ends_with(".3mf") {
        threemf::read(bytes)?
    } else {
        construct_mesh::read_any(name, bytes)?
    };
    Ok(MeshBody {
        positions: m.positions,
        indices: m.indices,
        groups: vec![],
    })
}

/// An engine with the ogeom-independent pieces of I/O wired in.
pub fn wire_engine(e: &mut Engine) {
    e.mesh_decoder = Some(decode_mesh);
    e.scripts = Some(construct_script::SCRIPTS);
}

/// The scene's bodies as one mesh per body (visible ones only when `visible_only`).
pub fn scene_meshes(
    scene: &Scene,
    bodies: Option<&[BodyId]>,
    visible_only: bool,
) -> Vec<(String, TriMesh)> {
    scene
        .bodies
        .iter()
        .filter(|b| bodies.is_none_or(|ids| ids.contains(&b.id)))
        .filter(|b| !visible_only || b.visible)
        .map(|b| {
            (
                b.name.clone(),
                TriMesh {
                    positions: b.mesh.positions.clone(),
                    indices: b.mesh.indices.clone(),
                },
            )
        })
        .collect()
}

fn merged(meshes: &[(String, TriMesh)]) -> TriMesh {
    let mut out = TriMesh::default();
    for (_, m) in meshes {
        let base = out.positions.len() as u32;
        out.positions.extend_from_slice(&m.positions);
        out.indices.extend(m.indices.iter().map(|i| i + base));
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    StlBinary,
    StlAscii,
    Obj,
    ThreeMf,
    Step,
    Iges,
}

impl ExportFormat {
    pub fn from_path(p: &Path) -> Option<ExportFormat> {
        match p
            .extension()?
            .to_string_lossy()
            .to_ascii_lowercase()
            .as_str()
        {
            "stl" => Some(ExportFormat::StlBinary),
            "obj" => Some(ExportFormat::Obj),
            "3mf" => Some(ExportFormat::ThreeMf),
            "step" | "stp" => Some(ExportFormat::Step),
            "iges" | "igs" => Some(ExportFormat::Iges),
            _ => None,
        }
    }
}

/// The bodies with exact geometry to write, by name.
fn exact_bodies(scene: &Scene, bodies: Option<&[BodyId]>) -> Result<Vec<(String, construct_geom::BodyH)>, String> {
    let mut list = Vec::new();
    for b in &scene.bodies {
        if bodies.is_some_and(|ids| !ids.contains(&b.id)) || (bodies.is_none() && !b.visible) {
            continue;
        }
        match b.kind {
            SceneBodyKind::Solid { h, .. } | SceneBodyKind::Sheet { h, .. } => list.push((b.name.clone(), h)),
            SceneBodyKind::Mesh => {
                return Err(format!(
                    "{} is a mesh body; STEP and IGES export need solids",
                    b.name
                ));
            }
        }
    }
    if list.is_empty() {
        return Err("nothing to export".into());
    }
    Ok(list)
}

/// As `export`, with the design's annotations where the format has them, which is STEP; and which
/// of them are not in it, with why.
pub fn export_noted(engine: &mut Engine, scene: &Scene, doc: &Document, bodies: Option<&[BodyId]>, format: ExportFormat) -> Result<(Vec<u8>, Vec<String>), String> {
    if format != ExportFormat::Step || doc.callouts.is_empty() {
        return Ok((export(engine, scene, bodies, format)?, vec![]));
    }
    let list = exact_bodies(scene, bodies)?;
    let (notes, left) = stepnotes::of(engine, doc, &list.iter().map(|b| b.1).collect::<Vec<_>>());
    let text = engine.kernel().export_step_noted(&list, &notes).map_err(|e| e.to_string())?;
    Ok((text.into_bytes(), left))
}

/// Exports bodies to bytes. STEP needs the engine (exact B-rep); meshes use the scene's
/// tessellation (refine with `Engine::quality` before recomputing for finer output).
pub fn export(
    engine: &mut Engine,
    scene: &Scene,
    bodies: Option<&[BodyId]>,
    format: ExportFormat,
) -> Result<Vec<u8>, String> {
    if matches!(format, ExportFormat::Step | ExportFormat::Iges) {
        let list = exact_bodies(scene, bodies)?;
        let k = engine.kernel();
        return if format == ExportFormat::Step { k.export_step(&list) } else { k.export_iges(&list) }
            .map(String::into_bytes)
            .map_err(|e| e.to_string());
    }
    let meshes = scene_meshes(scene, bodies, bodies.is_none());
    if meshes.iter().all(|(_, m)| m.indices.is_empty()) {
        return Err("nothing to export (no tessellated bodies)".into());
    }
    Ok(match format {
        ExportFormat::StlBinary => construct_mesh::write_stl_binary(&merged(&meshes), "Construct"),
        ExportFormat::StlAscii => {
            construct_mesh::write_stl_ascii(&merged(&meshes), "construct").into_bytes()
        }
        ExportFormat::Obj => construct_mesh::write_obj(&merged(&meshes), "construct").into_bytes(),
        ExportFormat::ThreeMf => threemf::write(&meshes)?,
        ExportFormat::Step | ExportFormat::Iges => unreachable!(),
    })
}

/// The commands that import a file into a document: embed it, then add the import feature.
pub fn import_commands(path: &Path) -> Result<Vec<construct_model::command::Command>, String> {
    use construct_model::FeatureKind;
    use construct_model::command::Command;
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name: String = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "import".into());
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut name = name.trim_start_matches('.').to_string();
    // a file holding such a name is refused when it is opened
    while name.contains("..") {
        name = name.replace("..", ".");
    }
    let lower = name.to_ascii_lowercase();
    let kind = if lower.ends_with(".step") || lower.ends_with(".stp") || lower.ends_with(".iges") || lower.ends_with(".igs") {
        FeatureKind::ImportStep {
            attachment: name.clone(),
        }
    } else if lower.ends_with(".stl") || lower.ends_with(".obj") || lower.ends_with(".3mf") {
        // Validate now so a broken file is refused at import, not later.
        decode_mesh(&name, &bytes)?;
        FeatureKind::ImportMesh {
            attachment: name.clone(),
        }
    } else {
        return Err(format!(
            "{name}: unsupported import format (STEP, IGES, STL, OBJ and 3MF are supported)"
        ));
    };
    Ok(vec![
        Command::Attach { name, bytes },
        Command::AddFeature {
            name: None,
            kind,
            index: None,
        },
    ])
}

/// [`import_commands`] for a document that may hold another file of that name already, which
/// stays as it is.
pub fn import_commands_into(host: &Document, path: &Path) -> Result<Vec<construct_model::command::Command>, String> {
    use construct_model::FeatureKind;
    use construct_model::command::Command;
    let mut cmds = import_commands(path)?;
    let Some(Command::Attach { name, bytes }) = cmds.first() else { return Ok(cmds) };
    if host.attachments.get(name).is_none_or(|b| b == bytes) {
        return Ok(cmds);
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let free = (2..).map(|n| format!("{stem}-{n}.{ext}")).find(|n| !host.attachments.contains_key(n)).expect("some number is free");
    for c in &mut cmds {
        match c {
            Command::Attach { name, .. } => *name = free.clone(),
            Command::AddFeature { kind: FeatureKind::ImportStep { attachment } | FeatureKind::ImportMesh { attachment }, .. } => *attachment = free.clone(),
            _ => {}
        }
    }
    Ok(cmds)
}

/// One line of a bill of materials: identical visible solids (same material, volume and
/// area, and not each other's mirror image) counted together.
#[derive(Debug, Clone, PartialEq)]
pub struct BomRow {
    pub item: u32,
    pub name: String,
    pub material: String,
    pub qty: u32,
    /// Of one, mm³.
    pub volume: f64,
    /// Of one, grams (when the material is set).
    pub mass_g: Option<f64>,
    /// Whether volume and mass are not exact.
    pub about: bool,
    /// None for a part that is not modelled.
    pub bodies: Vec<BodyId>,
    /// Centroid of the first body.
    pub centroid: glam::DVec3,
    /// The properties meant for the list; those of a component's bodies together.
    pub properties: Vec<(String, String)>,
}

pub fn bom(scene: &Scene, doc: &Document) -> Vec<BomRow> {
    // parts: each component (its visible solids together), and each solid in none
    struct Unit {
        name: String,
        bodies: Vec<BodyId>,
        material: String,
        volume: f64,
        area: f64,
        mass: Option<f64>,
        about: bool,
        centroid: glam::DVec3,
        sig: Vec<(String, i64, i64)>,
        props: Vec<(String, Vec<String>)>,
        meshes: Vec<std::sync::Arc<construct_geom::BodyMesh>>,
    }
    let solid = |id: BodyId| {
        scene.body(id).filter(|b| b.visible).and_then(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { Some(m.clone()) } else { None })
    };
    let mut units: Vec<Unit> = Vec::new();
    let mut push = |name: String, number: &str, own: &[construct_model::Property], ids: Vec<BodyId>| {
        let mut u = Unit { name, bodies: vec![], material: String::new(), volume: 0.0, area: 0.0, mass: Some(0.0), about: false, centroid: glam::DVec3::ZERO, sig: vec![], props: vec![], meshes: vec![] };
        let mut mats: Vec<String> = Vec::new();
        for id in ids {
            let Some(m) = solid(id) else { continue };
            let mat = doc.body_materials.get(&id).cloned().unwrap_or_default();
            u.mass = match (u.mass, doc.material(&mat)) {
                (Some(acc), Some(mt)) => Some(acc + construct_model::material::mass_g(m.volume, mt.density)),
                _ => None,
            };
            if u.bodies.is_empty() {
                u.centroid = m.centroid;
            }
            u.volume += m.volume;
            u.about |= m.about;
            u.area += m.area;
            u.bodies.push(id);
            u.meshes.extend(scene.body(id).map(|b| b.mesh.clone()));
            // identical parts: same materials, volumes and areas (to a part in a million)
            u.sig.push((mat.clone(), (m.volume * 1e3).round() as i64, (m.area * 1e3).round() as i64));
            if !mats.contains(&mat) {
                mats.push(mat);
            }
            for p in doc.body_properties.get(&id).into_iter().flatten().filter(|p| p.listed) {
                match u.props.iter_mut().find(|(n, _)| n.to_lowercase() == p.name.to_lowercase()) {
                    Some((_, v)) if v.contains(&p.value) => {}
                    Some((_, v)) => v.push(p.value.clone()),
                    None => u.props.push((p.name.clone(), vec![p.value.clone()])),
                }
            }
        }
        if u.bodies.is_empty() {
            return;
        }
        // what is told about the component itself goes before what its bodies say
        for p in own.iter().rev().filter(|p| p.listed) {
            u.props.retain(|(n, _)| n.to_lowercase() != p.name.to_lowercase());
            u.props.insert(0, (p.name.clone(), vec![p.value.clone()]));
        }
        if !number.is_empty() {
            u.props.retain(|(n, _)| n.to_lowercase() != "part number");
            u.props.insert(0, ("Part number".into(), vec![number.into()]));
        }
        u.sig.sort();
        u.material = mats.join(" + ");
        units.push(u);
    };
    for c in &doc.components {
        push(c.name.clone(), &c.part_number, &c.properties, c.bodies.clone());
    }
    for b in &scene.bodies {
        if doc.component_of(b.id).is_none() {
            push(b.name.clone(), "", &[], vec![b.id]);
        }
    }
    let mut rows: Vec<BomRow> = Vec::new();
    type Told = (Vec<(String, i64, i64)>, Vec<(String, String)>, Vec<std::sync::Arc<construct_geom::BodyMesh>>);
    let mut sigs: Vec<Told> = Vec::new();
    let moments = |m: &[std::sync::Arc<construct_geom::BodyMesh>]| {
        let mut all = hand::Moments::default();
        m.iter().for_each(|m| all.add(&hand::Moments::kept(m)));
        all
    };
    for u in units {
        let properties: Vec<(String, String)> = u.props.into_iter().map(|(n, v)| (n, v.join(" + "))).collect();
        // parts bought or finished differently are listed apart, though they look the same
        let mut told: Vec<(String, String)> = properties.iter().map(|(n, v)| (n.to_lowercase(), v.clone())).collect();
        told.sort();
        let close = |(s, p, m): &Told| {
            *p == told && s.len() == u.sig.len()
                && s.iter().zip(&u.sig).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() <= (a.1.abs() / 1_000_000).max(1) && (a.2 - b.2).abs() <= (a.2.abs() / 1_000_000).max(1))
                // a left one is not a right one
                && !moments(&u.meshes).is_mirror_of(&moments(m), u.volume)
        };
        if let Some(i) = sigs.iter().position(close) {
            rows[i].qty += 1;
            rows[i].about |= u.about;
            rows[i].bodies.extend(u.bodies);
            continue;
        }
        let _ = u.area;
        rows.push(BomRow {
            item: rows.len() as u32 + 1,
            name: u.name,
            material: u.material,
            qty: 1,
            volume: u.volume,
            mass_g: u.mass,
            about: u.about,
            bodies: u.bodies,
            centroid: u.centroid,
            properties,
        });
        sigs.push((u.sig, told, u.meshes));
    }
    for p in &doc.extra_parts {
        rows.push(BomRow {
            item: rows.len() as u32 + 1,
            name: p.name.clone(),
            material: p.material.clone(),
            qty: p.qty,
            volume: 0.0,
            mass_g: p.mass_g,
            about: false,
            bodies: vec![],
            centroid: glam::DVec3::ZERO,
            properties: p.properties.iter().filter(|p| p.listed).map(|p| (p.name.clone(), p.value.clone())).collect(),
        });
    }
    rows
}

/// The BOM as CSV (RFC 4180 quoting).
pub fn bom_csv(rows: &[BomRow]) -> String {
    let q = |s: &str| if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
    // a column for each property there is
    let names = construct_drawing::property_names(rows.iter().map(|r| &r.properties[..]));
    let mut o = String::from("item,name,material,qty,volume_mm3,mass_g,bodies");
    // (the figures stay numbers: a column says which are not exact, where there are any)
    let some = rows.iter().any(|r| r.about);
    if some {
        o += ",figures";
    }
    names.iter().for_each(|n| o += &format!(",{}", q(n)));
    o.push('\n');
    for r in rows {
        o += &format!(
            "{},{},{},{},{},{},{}",
            r.item,
            q(&r.name),
            q(&r.material),
            r.qty,
            if r.bodies.is_empty() { String::new() } else { format!("{:.4}", r.volume) },
            r.mass_g.map(|m| format!("{m:.4}")).unwrap_or_default(),
            q(&r.bodies.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(" "))
        );
        if some {
            o += if r.about { ",about" } else { ",exact" };
        }
        for n in &names {
            o += &format!(",{}", q(construct_drawing::property(&r.properties, n)));
        }
        o.push('\n');
    }
    o
}

/// Projects the visible solids into the standard views and lays them out on a sheet.
pub fn drawing(engine: &mut Engine, scene: &Scene, spec: &construct_drawing::Spec) -> Result<construct_drawing::Page, String> {
    let offsets = if spec.explode != 0.0 { explode_offsets(scene, None, spec.explode) } else { BTreeMap::new() };
    drawing_at(engine, scene, spec, &offsets)
}

/// How far each visible solid moves in an exploded view: every rigid group (a component, or
/// a body in none) moves away from the centre of the whole by `factor` times its distance,
/// the centres being volume-weighted centroids.
pub fn explode_offsets(scene: &Scene, doc: Option<&Document>, factor: f64) -> BTreeMap<BodyId, glam::DVec3> {
    let mut groups: Vec<Vec<BodyId>> = Vec::new();
    let solids: Vec<(BodyId, f64, glam::DVec3)> = scene
        .bodies
        .iter()
        .filter(|b| b.visible)
        .filter_map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { Some((b.id, m.volume, m.centroid)) } else { None })
        .collect();
    for (id, _, _) in &solids {
        if groups.iter().any(|g| g.contains(id)) {
            continue;
        }
        // each component by itself, also those inside another
        let g = doc.and_then(|d| d.component_of(*id)).map_or_else(|| vec![*id], |c| c.bodies.clone());
        groups.push(g.into_iter().filter(|b| solids.iter().any(|s| s.0 == *b)).collect());
    }
    let centre = |ids: &[BodyId]| {
        let (v, m) = solids.iter().filter(|s| ids.contains(&s.0)).fold((0.0, glam::DVec3::ZERO), |(v, m), s| (v + s.1, m + s.2 * s.1));
        if v > 0.0 { m / v } else { glam::DVec3::ZERO }
    };
    let all: Vec<BodyId> = solids.iter().map(|s| s.0).collect();
    let c = centre(&all);
    let mut out = BTreeMap::new();
    for g in &groups {
        let d = (centre(g) - c) * factor;
        for id in g {
            out.insert(*id, d);
        }
    }
    out
}

fn drawing_at(engine: &mut Engine, scene: &Scene, spec: &construct_drawing::Spec, offsets: &BTreeMap<BodyId, glam::DVec3>) -> Result<construct_drawing::Page, String> {
    let mut views = drawing::views(engine, scene, spec, offsets, &mut BTreeMap::new())?;
    views.extend(spec.details.iter().map(|d| construct_drawing::ViewData { kind: construct_drawing::ViewKind::Detail(d.name), curves: vec![], cut: vec![] }));
    let mut spec = spec.clone();
    if spec.centres {
        spec.rounds = drawing::rounds(&drawing::edges(engine, scene, None)?);
    }
    Ok(construct_drawing::sheet::compose(&views, &spec)?.0)
}

/// A drawing with a parts list and item balloons from the document's bill of materials.
pub fn drawing_with_bom(engine: &mut Engine, scene: &Scene, doc: &Document, spec: &construct_drawing::Spec) -> Result<construct_drawing::Page, String> {
    let mut spec = spec.clone();
    let offsets = if spec.explode != 0.0 { explode_offsets(scene, Some(doc), spec.explode) } else { BTreeMap::new() };
    let c = drawing::parts(engine, scene, doc, &spec, &[construct_drawing::ViewKind::Iso], &offsets, &mut drawing::Cache::new())?;
    (spec.parts, spec.balloons) = (c.parts, c.balloons);
    drawing_at(engine, scene, &spec, &offsets)
}

/// The drawing as file bytes, by extension: .svg, .dxf or .pdf.
pub fn drawing_bytes(page: &construct_drawing::Page, path: &Path) -> Result<Vec<u8>, String> {
    match path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
        Some("svg") => Ok(construct_drawing::to_svg(page).into_bytes()),
        Some("dxf") => Ok(construct_drawing::to_dxf(page).into_bytes()),
        Some("pdf") => Ok(construct_drawing::pdf::to_pdf(page)),
        _ => Err("drawings are written as .svg, .dxf or .pdf".into()),
    }
}

/// One step of a motion study.
#[derive(Debug, Clone)]
pub struct MotionStep {
    /// The driving parameter's value, as an expression.
    pub value: String,
    /// Overlapping body pairs and their shared volume (mm³), and pairs closer than the
    /// clearance with their gap (mm).
    pub clashes: Vec<construct_model::engine::Interference>,
    /// Feature errors at this step (a joint at a limit, a failed solve, …).
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// Drives a parameter from `from` to `to` in `steps` equal steps (the parameter's unit is
/// `unit`, e.g. "deg" or "mm"), recomputing at each and checking every pair of bodies for
/// overlap and for gaps under `clearance`. The document is left as it was.
pub fn motion_study(engine: &mut Engine, doc: &Document, param: &str, from: f64, to: f64, unit: &str, steps: usize, clearance: f64) -> Result<Vec<MotionStep>, String> {
    if doc.params.get(param).is_none() {
        return Err(format!("no parameter named {param}"));
    }
    if steps == 0 || steps > 10_000 {
        return Err("steps must be between 1 and 10000".into());
    }
    let mut d = doc.clone();
    let mut out = Vec::with_capacity(steps + 1);
    for k in 0..=steps {
        let v = from + (to - from) * k as f64 / steps as f64;
        let value = format!("{v} {unit}").trim().to_string();
        let comment = d.params.get(param).map(|p| p.comment.clone()).unwrap_or_default();
        construct_model::command::Command::SetParam { name: param.into(), expr: value.clone(), comment }
            .apply(&mut d)
            .map_err(|e| format!("{param} = {value}: {e}"))?;
        out.push(motion_step(engine, &d, value, clearance)?);
    }
    Ok(out)
}

fn motion_step(engine: &mut Engine, d: &Document, value: String, clearance: f64) -> Result<MotionStep, String> {
    let scene = engine.recompute(d);
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for f in d.active() {
        if let Some(st) = scene.status.get(&f.id) {
            errors.extend(st.errors.iter().map(|e| format!("{}: {e}", f.name)));
            warnings.extend(st.warnings.iter().map(|e| format!("{}: {e}", f.name)));
        }
    }
    let clashes = if errors.is_empty() { engine.interference(&[], clearance)? } else { Vec::new() };
    Ok(MotionStep { value, clashes, errors, warnings })
}

/// The steps at which a motion study is checked: every so many, and its last.
pub fn study_steps(study: &construct_model::MotionStudy, every: u32) -> Vec<u32> {
    let mut v: Vec<u32> = (0..study.steps).step_by(every.max(1) as usize).collect();
    v.push(study.steps);
    v
}

/// Goes through a motion study as [`motion_study`] does through a parameter's range, at every
/// `every`-th step and the last. `go` is told how many are done and says whether to go on.
pub fn play_study(engine: &mut Engine, doc: &Document, study: &construct_model::MotionStudy, every: u32, clearance: f64, go: &mut dyn FnMut(usize) -> bool) -> Result<Vec<MotionStep>, String> {
    study.check(doc)?;
    let mut out = Vec::new();
    for k in study_steps(study, every) {
        let mut d = doc.clone();
        study.pose(&mut d, f64::from(k))?;
        out.push(motion_step(engine, &d, format!("step {k}"), clearance)?);
        if !go(out.len()) {
            break;
        }
    }
    Ok(out)
}

/// Curvature of one face: the smallest and largest principal curvatures over its samples
/// (1/mm; convex reads negative), and the tightest radius (mm; infinite when flat).
#[derive(Debug, Clone, PartialEq)]
pub struct FaceCurvature {
    pub face: String,
    pub min: f64,
    pub max: f64,
    pub min_radius: f64,
    pub samples: usize,
}

/// Curvature of every face of a body.
pub fn curvature(engine: &mut Engine, scene: &Scene, body: BodyId, density: usize) -> Result<Vec<FaceCurvature>, String> {
    let b = scene.body(body).ok_or_else(|| format!("body {body} is not in the model"))?;
    let mut out = Vec::new();
    for (i, fh) in b.mesh.faces.iter().enumerate() {
        let s = engine.kernel().face_curvature(*fh, density).map_err(|e| format!("{}: {e}", b.face_names[i]))?;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut kmax = 0.0f64;
        for (_, a, c) in &s {
            lo = lo.min(*a);
            hi = hi.max(*c);
            kmax = kmax.max(a.abs()).max(c.abs());
        }
        out.push(FaceCurvature {
            face: b.face_names[i].clone(),
            min: if s.is_empty() { 0.0 } else { lo },
            max: if s.is_empty() { 0.0 } else { hi },
            min_radius: if kmax > 1e-12 { 1.0 / kmax } else { f64::INFINITY },
            samples: s.len(),
        });
    }
    Ok(out)
}

/// Draft of one face against a pull direction: the smallest and largest angle (degrees)
/// between its surface and the pull, positive where it faces along the pull.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceDraft {
    pub face: String,
    pub min: f64,
    pub max: f64,
    pub area: f64,
}

/// Draft analysis of a body's faces from its tessellation: a face whose draft lies within
/// `limit` degrees of zero (either side) cannot release from a mould pulled along `pull`.
pub fn draft_analysis(scene: &Scene, body: BodyId, pull: glam::DVec3) -> Result<Vec<FaceDraft>, String> {
    let b = scene.body(body).ok_or_else(|| format!("body {body} is not in the model"))?;
    let d = pull.try_normalize().ok_or("the pull direction is zero")?;
    let mut out: Vec<FaceDraft> = b.face_names.iter().map(|n| FaceDraft { face: n.clone(), min: f64::INFINITY, max: f64::NEG_INFINITY, area: 0.0 }).collect();
    let p = |i: u32| {
        let v = b.mesh.positions[i as usize];
        glam::DVec3::new(v[0] as f64, v[1] as f64, v[2] as f64)
    };
    // the surface's own normals at the mesh vertices (facets of curved faces lean a little)
    let has_normals = b.mesh.normals.len() == b.mesh.positions.len();
    for (t, tri) in b.mesh.indices.chunks_exact(3).enumerate() {
        let c = (p(tri[1]) - p(tri[0])).cross(p(tri[2]) - p(tri[0]));
        let area = c.length() / 2.0;
        if area < 1e-12 {
            continue;
        }
        let f = &mut out[b.mesh.tri_face[t] as usize];
        // a vertex shared with a neighbouring face may carry that face's normal: use a vertex
        // normal only where it agrees with the facet's
        let facet = c / (2.0 * area);
        // (thin slivers along a rim lean further than the surface: when some of their vertex
        // normals agree, those stand for the triangle; the facet only when none does)
        let ns: Vec<glam::DVec3> = if has_normals {
            let ok: Vec<glam::DVec3> = tri
                .iter()
                .filter_map(|&i| {
                    let n = b.mesh.normals[i as usize];
                    glam::DVec3::new(n[0] as f64, n[1] as f64, n[2] as f64).try_normalize().filter(|n| n.dot(facet) > 20f64.to_radians().cos())
                })
                .collect();
            if ok.is_empty() { vec![facet] } else { ok }
        } else {
            vec![facet]
        };
        for n in ns {
            let ang = n.dot(d).clamp(-1.0, 1.0).asin().to_degrees();
            f.min = f.min.min(ang);
            f.max = f.max.max(ang);
        }
        f.area += area;
    }
    Ok(out.into_iter().filter(|f| f.area > 0.0).collect())
}

/// The visible bodies as one mesh (mm), for slicing.
pub fn print_mesh(scene: &Scene) -> TriMesh {
    merged(&scene_meshes(scene, None, true))
}

/// Triangles of named faces of one scene body.
/// Where a load that stands square to its faces goes: for each face its part of all their area, and the way that is square to
/// it, out of the part, turned about X, Y and Z (radians), in that order. A bent face has one way too, the middle of all its
/// ways; one that looks every way, as a whole round does, has none.
pub struct SquareTo {
    pub share: f64,
    pub area: f64,
    pub out: glam::DVec3,
    /// Whether the face is flat, so that `out` is square to all of it.
    pub flat: bool,
}

pub fn square_to(b: &construct_model::engine::SceneBody, faces: &[construct_model::FaceRef], turn: [f64; 3]) -> Result<Vec<SquareTo>, String> {
    let turned = glam::DQuat::from_rotation_z(turn[2]) * glam::DQuat::from_rotation_y(turn[1]) * glam::DQuat::from_rotation_x(turn[0]);
    let mut out = Vec::new();
    for f in faces {
        let (mut all, mut area) = (glam::DVec3::ZERO, 0.0);
        for [p, q, r] in face_patch(b, std::slice::from_ref(f))? {
            let n = (q - p).cross(r - p) / 2.0;
            all += n;
            area += n.length();
        }
        if area <= 0.0 || all.length() < 1e-3 * area {
            return Err(format!("face {} looks every way round, so that no one way is square to it: use a pressure, or give the force by X, Y and Z", f.name));
        }
        out.push(SquareTo { share: 0.0, area, out: turned * all.normalize(), flat: all.length() > (1.0 - 1e-6) * area });
    }
    let whole: f64 = out.iter().map(|s| s.area).sum();
    out.iter_mut().for_each(|s| s.share = s.area / whole);
    Ok(out)
}

fn face_patch(b: &construct_model::engine::SceneBody, faces: &[construct_model::FaceRef]) -> Result<construct_fea::Patch, String> {
    let pos = |i: u32| {
        let p = b.mesh.positions[i as usize];
        glam::DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)
    };
    let mut out = Vec::new();
    for f in faces {
        if f.body != b.id {
            return Err(format!("face {} is on another body", f.name));
        }
        let fi = b.face_names.iter().position(|n| *n == f.name).ok_or_else(|| format!("face {} is not on the body", f.name))?;
        for (t, tri) in b.mesh.indices.chunks_exact(3).enumerate() {
            if b.mesh.tri_face[t] as usize == fi {
                out.push([pos(tri[0]), pos(tri[1]), pos(tri[2])]);
            }
        }
    }
    Ok(out)
}

/// The edges of a solid's mesh where two of its faces meet at more than 5 degrees by the faces themselves, whatever the
/// angles between the triangles of one; nothing if the mesh does not tell its faces apart.
pub fn real_edges(m: &construct_geom::BodyMesh) -> Option<Vec<[glam::DVec3; 2]>> {
    use glam::DVec3;
    if m.tri_face.len() != m.indices.len() / 3 {
        return None;
    }
    // corners of different faces at one place
    let at = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
    let slack = 2.0 * f64::from(TriMesh { positions: m.positions.clone(), indices: m.indices.clone() }.slack()) + 1e-9;
    let cell = |p: DVec3| (p / (2.0 * slack)).floor().to_array().map(|v| v as i64);
    let mut by: std::collections::HashMap<[i64; 3], Vec<u32>> = Default::default();
    let mut place = vec![0u32; m.positions.len()];
    for i in 0..m.positions.len() as u32 {
        let (p, c) = (at(i), cell(at(i)));
        let old = (0..27).filter_map(|k| by.get(&[c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1])).flatten().copied().find(|j| at(*j).distance(p) <= slack);
        place[i as usize] = old.unwrap_or(i);
        if old.is_none() {
            by.entry(c).or_default().push(i);
        }
    }
    // which way each face looks at a corner: its triangles there by their angles, which evens out the facets of a round
    // one (a corner's own normal is no use: it can stand for several faces)
    let mut way: std::collections::HashMap<(u32, u32), DVec3> = Default::default();
    for (t, i) in m.indices.chunks_exact(3).enumerate() {
        let p = [0, 1, 2].map(|k| at(i[k]));
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        for k in 0..3 {
            let (a, b) = (p[(k + 1) % 3] - p[k], p[(k + 2) % 3] - p[k]);
            *way.entry((place[i[k] as usize], m.tri_face[t])).or_default() += n * a.angle_between(b);
        }
    }
    let way = |i: u32, f: u32| way.get(&(i, f)).map_or(DVec3::ZERO, |n| n.normalize_or_zero());
    type Side = (u32, DVec3);
    let mut sides: std::collections::BTreeMap<[u32; 2], Vec<Side>> = Default::default();
    for (t, i) in m.indices.chunks_exact(3).enumerate() {
        for k in 0..3 {
            let (a, b) = (i[k], i[(k + 1) % 3]);
            let (p, q) = (place[a as usize], place[b as usize]);
            if p != q {
                sides.entry([p.min(q), p.max(q)]).or_default().push((m.tri_face[t], (way(p, m.tri_face[t]) + way(q, m.tri_face[t])).normalize_or_zero()));
            }
        }
    }
    let real = |s: &[Side]| s.len() == 2 && s[0].0 != s[1].0 && s[0].1.dot(s[1].1) < 5f64.to_radians().cos();
    Some(sides.into_iter().filter(|s| real(&s.1)).map(|([a, b], _)| [at(a), at(b)]).collect())
}

/// What a study of a body takes for its material: the one named, else the body's own, else steel.
pub fn stress_material(doc: &Document, body: BodyId, name: &str) -> Result<construct_fea::Material, String> {
    fea_material(doc, body, name)
}

fn fea_material(doc: &Document, body: BodyId, name: &str) -> Result<construct_fea::Material, String> {
    let name = if name.is_empty() { doc.body_materials.get(&body).cloned().unwrap_or_else(|| "Steel".into()) } else { name.to_string() };
    let m = doc.material(&name).ok_or_else(|| format!("unknown material {name}"))?;
    Ok(construct_fea::Material { youngs: m.youngs, poisson: m.poisson, yield_strength: m.yield_strength, density: m.density, conductivity: m.conductivity, expansion: m.expansion })
}

/// Runs a steady-state thermal study on its body as the scene has it.
pub fn thermal(scene: &Scene, doc: &Document, study: &construct_model::ThermalStudyDef) -> Result<construct_fea::ThermalResults, String> {
    use construct_model::ThermalLoadDef as L;
    let b = scene.body(study.body).ok_or_else(|| format!("body {} is not in the model", study.body))?;
    let len = |t: &str| scene.params.eval_field(t, construct_params::Dim::LENGTH).map_err(|e| e.to_string());
    let num = |t: &str| scene.params.eval_field(t, construct_params::Dim::NONE).map_err(|e| e.to_string());
    let mut s = construct_fea::ThermalStudy::new(fea_material(doc, study.body, &study.material)?, len(&study.cell)?);
    for l in &study.loads {
        s.loads.push(match l {
            L::Temperature { faces, celsius } => construct_fea::ThermalLoad::Temperature { patch: face_patch(b, faces)?, celsius: num(celsius)? },
            L::HeatFlow { faces, watts } => construct_fea::ThermalLoad::HeatFlow { patch: face_patch(b, faces)?, watts: num(watts)? },
            L::Convection { faces, coefficient, ambient } => construct_fea::ThermalLoad::Convection { patch: face_patch(b, faces)?, coefficient: num(coefficient)?, ambient: num(ambient)? },
        });
    }
    let tm = TriMesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone() };
    construct_fea::thermal(&tm, &s)
}

/// The lowest natural frequencies of a study's body, held by the study's fixed faces (its loads
/// are ignored).
pub fn modes(scene: &Scene, doc: &Document, study: &construct_model::StressStudy, count: usize) -> Result<construct_fea::Modes, String> {
    let (s, tm) = fea_setup(scene, doc, study)?;
    construct_fea::modes(&tm, &s.material, s.cell, &s.fixed, &s.sliding, count)
}

/// Linear buckling of a stress study: load factors on its loads, lowest first.
pub fn buckling(scene: &Scene, doc: &Document, study: &construct_model::StressStudy, count: usize) -> Result<construct_fea::Buckling, String> {
    let (s, tm) = fea_setup(scene, doc, study)?;
    construct_fea::buckling(&tm, &s, count)
}

/// Topology optimisation of a stress study's body under its supports and loads.
pub fn topology(scene: &Scene, doc: &Document, study: &construct_model::StressStudy, t: &construct_fea::Topology) -> Result<construct_fea::TopologyResult, String> {
    let (s, tm) = fea_setup(scene, doc, study)?;
    construct_fea::topology(&tm, &s, t)
}

/// Where the named faces of a body are, for limits on places.
pub fn faces_of(scene: &Scene, body: BodyId, faces: &[construct_model::FaceRef]) -> Result<construct_fea::Patch, String> {
    face_patch(scene.body(body).ok_or_else(|| format!("body {body} is not in the model"))?, faces)
}

/// The studies of one body as load cases of a shape optimisation. What lies in the bodies
/// `solid` stays, and nothing is left in the bodies `empty`.
pub fn optimisation(scene: &Scene, doc: &Document, studies: &[construct_model::StressStudy], solid: &[BodyId], empty: &[BodyId]) -> Result<construct_generative::Problem, String> {
    let mut out: Option<construct_generative::Problem> = None;
    for st in studies {
        let (s, part) = fea_setup(scene, doc, st)?;
        let p = out.get_or_insert_with(|| construct_generative::Problem { part, material: s.material, cell: s.cell, cases: vec![], solid: vec![], apart: vec![], empty: vec![], together: vec![] });
        if st.body != studies[0].body || s.material != p.material || s.cell != p.cell {
            return Err(format!("{} and {} have to be about the same body, material and cell size to be optimised together", studies[0].name, st.name));
        }
        p.cases.push(construct_generative::Case { name: st.name.clone(), weight: 1.0, fixed: s.fixed, sliding: s.sliding, loads: s.loads, heat: s.temperature.map(|rise| construct_generative::Heat { rise, yield_strength: None }) });
    }
    let mut p = out.ok_or("there is no stress study to optimise for")?;
    for (to, bodies) in [(&mut p.solid, solid), (&mut p.empty, empty)] {
        for id in bodies {
            let b = scene.body(*id).ok_or_else(|| format!("body {id} is not in the model"))?;
            to.push(TriMesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone() });
        }
    }
    Ok(p)
}

/// Runs a stress study on its body as the scene has it.
/// Works a stress study out with the elements it asks for. Left to choose it takes those that follow the
/// surface, and cubes where they cannot be used; then a note says why.
pub fn stress_answer(scene: &Scene, doc: &Document, study: &construct_model::StressStudy) -> Result<construct_fea::Answer, String> {
    use construct_fea::Answer;
    use construct_model::StudyElements;
    if let Some(e) = &study.event {
        return happens(scene, doc, study, e);
    }
    let (s, tm) = fea_setup(scene, doc, study)?;
    let b = &study.beyond;
    if !b.is_none() {
        if study.elements == StudyElements::Cubes {
            return Err("large movement and yielding need elements that follow the surface: choose Best or On the surface".into());
        }
        let rise = if b.rise.trim().is_empty() { 0.0 } else { scene.params.eval_field(&b.rise, construct_params::Dim::NONE).map_err(|e| e.to_string())? };
        let how = construct_fea::Further { large: b.large, yielding: b.yields.then_some(rise), shares: if b.let_go { vec![1.0, 0.0] } else { vec![1.0] }, ..Default::default() };
        let (r, way) = construct_fea::solve_beyond(&tm, &s, &how)?;
        let mut a = Answer::of_way(r, way, b.yields)?;
        if b.large && s.loads.iter().any(|l| matches!(l, construct_fea::Load::Pressure { .. })) {
            a.notes.push("the pressure keeps the direction it had before the part moved; it does not turn with its face".into());
        }
        return Ok(a);
    }
    let cubes = || construct_fea::solve(&tm, &s).map(|r| Answer::of_cubes(&r));
    if study.elements == StudyElements::Cubes {
        return cubes();
    }
    match construct_fea::solve_finer(&tm, &s) {
        Ok(r) => Ok(Answer::of_surface(r)),
        Err(e) if study.elements == StudyElements::Surface || e == construct_fea::STOPPED => Err(e),
        // what is wrong with the study itself the cubes say as well
        Err(e) => cubes().map(|mut a| { a.notes.push(format!("made with cubes, as elements that follow the surface could not be used: {e}")); a }),
    }
}

/// How often a second a study's part swings by itself, the slowest first, and the shapes; its loads do not count, and
/// it may hang free.
pub fn swings(scene: &Scene, doc: &Document, study: &construct_model::StressStudy, count: usize) -> Result<(Vec<f64>, Vec<construct_fea::Moves>), String> {
    let mut study = study.clone();
    (study.loads, study.thermal) = (vec![], None);
    study.delta_t.clear();
    let (s, tm) = fea_setup_for(scene, doc, &study, false)?;
    let (s, mesh, size) = construct_fea::solve_swings(&tm, &s, count)?;
    if !s.converged {
        return Err("the shapes did not settle: take another element size".into());
    }
    Ok((s.often, construct_fea::Moves::of_tets(mesh, size, s.shapes)))
}

/// A study in time.
fn happens(scene: &Scene, doc: &Document, study: &construct_model::StressStudy, e: &construct_model::StudyEvent) -> Result<construct_fea::Answer, String> {
    use construct_model::Happens;
    if !study.beyond.is_none() {
        return Err("a study in time does not count yielding, and large movement by itself where a part falls: choose Neither there".into());
    }
    if study.elements == construct_model::StudyElements::Cubes {
        return Err("a study in time needs elements that follow the surface: choose Best or On the surface".into());
    }
    let num = |t: &str| scene.params.eval_field(t, construct_params::Dim::NONE).map_err(|e| e.to_string());
    let mut what = construct_fea::Event { lasts: if e.look.trim().is_empty() { 0.0 } else { num(&e.look)? * 1e-3 }, keep: 100, ..Default::default() };
    let mut study = study.clone();
    let mut hits = None;
    match &e.what {
        Happens::Sudden => {}
        Happens::Blow { lasts } => {
            let t = num(lasts)? * 1e-3;
            if !(t > 0.0) {
                return Err("say how long the blow lasts: above 0 ms".into());
            }
            what.load = vec![(0.0, 0.0), (0.5 * t, 1.0), (t, 0.0)];
        }
        Happens::Falls { height, down } => {
            let h = scene.params.eval_field(height, construct_params::Dim::LENGTH).map_err(|e| e.to_string())?;
            let down = glam::DVec3::new(num(&down[0])?, num(&down[1])?, num(&down[2])?).normalize_or_zero();
            if !(h > 0.0) || down == glam::DVec3::ZERO {
                return Err("a fall needs a height above 0 and a way down".into());
            }
            (study.fixed, study.sliding, study.loads) = (vec![], vec![], vec![]);
            // v = √(2 g h), and the floor right under the lowest place
            let v = (2.0 * 9806.65 * h).sqrt();
            let b = scene.body(study.body).ok_or_else(|| format!("body {} is not in the model", study.body))?;
            let low = b.mesh.positions.iter().map(|p| glam::DVec3::from(p.map(f64::from)).dot(down)).fold(f64::NEG_INFINITY, f64::max);
            (what.speed, what.floor, what.large) = (down * v, Some((down * low, -down)), true);
            hits = Some(v);
        }
    }
    let (s, tm) = fea_setup_for(scene, doc, &study, hits.is_none())?;
    Ok(construct_fea::Answer::of_course(construct_fea::solve_course(&tm, &s, &what)?, &s.material, hits))
}

/// The study as an input file of CalculiX, on the elements that follow the surface.
pub fn stress_calculix(scene: &Scene, doc: &Document, study: &construct_model::StressStudy) -> Result<String, String> {
    let (s, tm) = fea_setup(scene, doc, study)?;
    construct_fea::calculix(&tm, &s)
}

/// The same always with cubes, and all that is known of them.
pub fn stress(scene: &Scene, doc: &Document, study: &construct_model::StressStudy) -> Result<construct_fea::Results, String> {
    let (s, tm) = fea_setup(scene, doc, study)?;
    construct_fea::solve(&tm, &s)
}

/// What pushes on the part in a study, as the solver takes it.
pub fn stress_loads(scene: &Scene, doc: &Document, study: &construct_model::StressStudy) -> Result<Vec<construct_fea::Load>, String> {
    Ok(fea_setup(scene, doc, study)?.0.loads)
}

fn fea_setup(scene: &Scene, doc: &Document, study: &construct_model::StressStudy) -> Result<(construct_fea::Study, TriMesh), String> {
    fea_setup_for(scene, doc, study, true)
}

fn fea_setup_for(scene: &Scene, doc: &Document, study: &construct_model::StressStudy, held: bool) -> Result<(construct_fea::Study, TriMesh), String> {
    use construct_model::StudyLoad;
    let b = scene.body(study.body).ok_or_else(|| format!("body {} is not in the model", study.body))?;
    let len = |t: &str| scene.params.eval_field(t, construct_params::Dim::LENGTH).map_err(|e| e.to_string());
    let num = |t: &str| scene.params.eval_field(t, construct_params::Dim::NONE).map_err(|e| e.to_string());
    let mut s = construct_fea::Study::new(fea_material(doc, study.body, &study.material)?, len(&study.cell)?);
    let vec3 = |v: &[String; 3]| Ok::<_, String>(glam::DVec3::new(num(&v[0])?, num(&v[1])?, num(&v[2])?));
    if held && study.fixed.is_empty() && study.sliding.is_empty() {
        return Err("pick the faces held fixed".into());
    }
    if !study.fixed.is_empty() {
        s.fixed.push(face_patch(b, &study.fixed)?);
    }
    for h in &study.sliding {
        s.sliding.push(construct_fea::SlidingSupport::new(face_patch(b, &h.faces)?, h.hold[0], h.hold[1], h.hold[2]));
    }
    for l in &study.loads {
        if let StudyLoad::Square { faces, amount, pressure, turn } = l {
            let amount = num(amount)?;
            let mut by = [0.0; 3];
            for (v, t) in by.iter_mut().zip(turn).filter(|(_, t)| !t.trim().is_empty()) {
                *v = scene.params.eval_field(t, construct_params::Dim::ANGLE).map_err(|e| e.to_string())?;
            }
            if *pressure && by == [0.0; 3] {
                s.loads.push(construct_fea::Load::Pressure { patch: face_patch(b, faces)?, pressure: amount });
                continue;
            }
            for (f, to) in faces.iter().zip(square_to(b, faces, by)?) {
                if *pressure && !to.flat {
                    return Err(format!("face {} is bent, and a pressure can be turned only on flat faces: leave its angles blank, or use a force", f.name));
                }
                let force = -to.out * amount * if *pressure { to.area } else { to.share };
                s.loads.push(construct_fea::Load::Force { patch: face_patch(b, std::slice::from_ref(f))?, force });
            }
            continue;
        }
        s.loads.push(match l {
            StudyLoad::Square { .. } => continue,
            StudyLoad::Force { faces, force } => construct_fea::Load::Force { patch: face_patch(b, faces)?, force: vec3(force)? },
            StudyLoad::Pressure { faces, pressure } => construct_fea::Load::Pressure { patch: face_patch(b, faces)?, pressure: num(pressure)? },
            // the solver's acceleration is in mm/s²
            StudyLoad::Gravity { acceleration } => construct_fea::Load::Gravity { acceleration: vec3(acceleration)? * 1000.0 },
            StudyLoad::Remote { faces, force, at } => {
                let at = glam::DVec3::new(len(&at[0])?, len(&at[1])?, len(&at[2])?);
                construct_fea::Load::Remote { patch: face_patch(b, faces)?, force: vec3(force)?, at }
            }
        });
    }
    if let Some((name, reference)) = &study.thermal {
        let ts = doc.thermal_studies.iter().find(|t| t.name == *name).ok_or_else(|| format!("no thermal study named {name}"))?;
        if ts.body != study.body {
            return Err(format!("thermal study {name} is on another body"));
        }
        if (len(&ts.cell)? - s.cell).abs() > 1e-9 {
            return Err(format!("thermal study {name} uses another cell size; use the same for both"));
        }
        let tr = thermal(scene, doc, ts)?;
        s.temperature = Some(tr.field(num(reference)?));
    } else if !study.delta_t.trim().is_empty() {
        s.temperature = Some(construct_fea::TemperatureField::Uniform(num(&study.delta_t)?));
    }
    let tm = TriMesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone() };
    if matches!(b.kind, construct_model::engine::SceneBodyKind::Solid { .. }) {
        s.edges = real_edges(&b.mesh);
    }
    Ok((s, tm))
}

/// Default body colours (sRGB), the same order the app uses.
pub const BODY_PALETTE: [[f32; 3]; 6] = [
    [0.62, 0.66, 0.72],
    [0.55, 0.68, 0.58],
    [0.72, 0.62, 0.50],
    [0.58, 0.58, 0.74],
    [0.70, 0.56, 0.62],
    [0.56, 0.70, 0.72],
];

/// How a library material looks: its usual colour (sRGB) and finish.
pub fn material_look(name: &str) -> Option<([f32; 3], construct_render::Finish)> {
    use construct_render::{Finish, Pattern};
    let plastic = |r: f32| Finish { roughness: r, ..Finish::default() };
    let with = |f: Finish, pattern: Pattern| Finish { pattern, ..f };
    Some(match name {
        "Steel" => ([0.56, 0.57, 0.58], Finish::metal(0.3)),
        "Stainless steel 304" => ([0.66, 0.66, 0.67], with(Finish::metal(0.15), Pattern::Brushed)),
        "Aluminium 6061" | "Aluminium 7075" => ([0.82, 0.83, 0.85], with(Finish::metal(0.25), Pattern::Brushed)),
        "Titanium Ti-6Al-4V" => ([0.54, 0.52, 0.50], Finish::metal(0.3)),
        "Brass" => ([0.88, 0.72, 0.38], Finish::metal(0.15)),
        "Copper" => ([0.93, 0.58, 0.44], Finish::metal(0.15)),
        "Cast iron" => ([0.35, 0.35, 0.36], Finish::metal(0.6)),
        "PLA" => ([0.90, 0.90, 0.88], plastic(0.4)),
        "PETG" => ([0.80, 0.86, 0.90], plastic(0.2)),
        "ABS" => ([0.22, 0.22, 0.24], plastic(0.45)),
        "Nylon PA12" => ([0.84, 0.83, 0.80], plastic(0.7)),
        "Polycarbonate" => ([0.92, 0.95, 0.97], Finish::clear(0.85)),
        "Acetal (POM)" => ([0.93, 0.93, 0.91], plastic(0.35)),
        "HDPE" => ([0.92, 0.92, 0.90], plastic(0.5)),
        "Acrylic (PMMA)" => ([0.94, 0.97, 0.98], Finish::clear(0.92)),
        "TPU" => ([0.18, 0.18, 0.20], plastic(0.75)),
        "Resin (standard SLA)" => ([0.62, 0.64, 0.66], plastic(0.2)),
        "Oak" => ([0.56, 0.43, 0.31], with(plastic(0.7), Pattern::Wood)),
        "Plywood" => ([0.72, 0.62, 0.47], with(plastic(0.8), Pattern::Wood)),
        "Carbon fibre (CFRP)" => ([0.16, 0.16, 0.17], with(plastic(0.2), Pattern::Carbon)),
        "Glass" => ([0.86, 0.95, 0.93], Finish::clear(0.9)),
        "Concrete" => ([0.62, 0.61, 0.58], with(Finish::MATTE, Pattern::Speckle)),
        "Rubber" => ([0.12, 0.12, 0.13], Finish::MATTE),
        _ => return None,
    })
}

/// How a body looks from its material alone; one of the user's own looks as they said.
pub fn body_material_look(doc: &Document, body: construct_model::BodyId) -> Option<([f32; 3], construct_render::Finish)> {
    let m = doc.material(doc.body_materials.get(&body)?)?;
    material_look(&m.name).or_else(|| material_look(&m.like))
}

/// The finish of an appearance.
pub fn look_finish(l: &construct_model::look::Look) -> construct_render::Finish {
    let pattern = construct_render::Pattern::ALL.into_iter().find(|p| p.name() == l.texture).unwrap_or_default();
    construct_render::Finish { metal: l.surface.metal, roughness: l.surface.roughness, transmission: l.surface.clear, pattern }
}

/// A body's finish: its material's, unless it was given an appearance or a texture of its own.
pub fn body_finish(doc: &Document, body: construct_model::BodyId) -> construct_render::Finish {
    let mut f = body_material_look(doc, body).map(|l| l.1).unwrap_or_default();
    if let Some(s) = doc.body_finishes.get(&body) {
        (f.metal, f.roughness, f.transmission) = (s.metal, s.roughness, s.clear);
    }
    if let Some(t) = doc.body_textures.get(&body) {
        f.pattern = construct_render::Pattern::ALL.into_iter().find(|p| p.name() == t).unwrap_or_default();
    }
    f
}

/// Where a decal's face is, as the scene has it now; none once the face is gone.
pub fn decal_place(b: &construct_model::engine::SceneBody, d: &construct_model::decal::Decal) -> Option<(u32, construct_model::decal::FacePlace)> {
    let face = b.face_names.iter().position(|n| *n == d.face)? as u32;
    Some((face, construct_model::decal::place(&b.mesh, face)?))
}

/// Pictures read so far, by file; none for one that cannot be.
pub type Pictures = std::collections::HashMap<String, Option<std::sync::Arc<construct_render::Picture>>>;

fn picture(doc: &Document, file: &str, read: &mut Pictures) -> Option<std::sync::Arc<construct_render::Picture>> {
    read.entry(file.into()).or_insert_with(|| doc.attachments.get(file).and_then(|f| construct_render::Picture::read(f).ok()).map(std::sync::Arc::new)).clone()
}

/// The picture all over a body for a render, unless it is missing, cannot be read, or has
/// numbers from a file that no command would take.
fn body_cover(b: BodyId, doc: &Document, read: &mut Pictures) -> Option<construct_render::Cover> {
    let p = doc.body_pictures.get(&b).filter(|p| p.check().is_ok())?;
    let picture = picture(doc, &p.picture, read)?;
    let [w, h] = picture.size().map(|n| n as f64);
    Some(construct_render::Cover { size: glam::DVec2::new(p.width, p.width * h / w).as_vec2(), angle: p.angle.to_radians() as f32, picture })
}

/// A body's decals as layers for a render, by the face they are on; left out as above.
fn decal_layers(b: &construct_model::engine::SceneBody, doc: &Document, read: &mut Pictures) -> Vec<(u32, construct_render::Layer)> {
    let mut out = vec![];
    for d in doc.decals.iter().filter(|d| d.body == b.id && d.check().is_ok()) {
        let (Some((face, p)), Some(picture)) = (decal_place(b, d), picture(doc, &d.picture, read)) else { continue };
        let [w, h] = picture.size().map(|n| n as f64);
        out.push((
            face,
            construct_render::Layer {
                place: construct_render::Place { origin: p.origin.as_vec3(), across: p.across.as_vec3(), up: p.up.as_vec3(), out: p.out.as_vec3(), radius: p.radius as f32 },
                at: glam::DVec2::from(d.at).as_vec2(),
                angle: d.angle.to_radians() as f32,
                size: glam::DVec2::new(d.width, d.width * h / w).as_vec2(),
                opacity: d.opacity as f32,
                picture,
            },
        ));
    }
    out
}

/// The pictures on a body: all over it, and by face.
#[derive(Default)]
pub struct Pictured {
    pub cover: Option<construct_render::Cover>,
    pub layers: Vec<(u32, construct_render::Layer)>,
}

impl Pictured {
    pub fn of(b: &construct_model::engine::SceneBody, doc: &Document, read: &mut Pictures) -> Pictured {
        Pictured { cover: body_cover(b.id, doc, read), layers: decal_layers(b, doc, read) }
    }

    /// The face a triangle has decals of, if it has any: with one straight on, what faces the
    /// other way has none.
    pub fn laid(&self, face: Option<u32>, corners: [glam::Vec3; 3]) -> Option<u32> {
        let [p, q, r] = corners;
        let away = |l: &construct_render::Layer| l.place.radius == 0.0 && (q - p).cross(r - p).dot(l.place.out) <= 0.0;
        face.filter(|f| self.layers.iter().any(|(on, l)| on == f && !away(l)))
    }

    pub fn on(&self, laid: Option<u32>) -> Vec<construct_render::Layer> {
        self.layers.iter().filter(|(f, _)| Some(*f) == laid).map(|(_, l)| l.clone()).collect()
    }
}

/// The visible bodies of a scene as render meshes, in their appearance colours; faces with an
/// appearance of their own or decals are meshes of their own.
pub fn render_meshes(scene: &construct_model::engine::Scene, doc: &Document) -> Vec<construct_render::Mesh> {
    render_meshes_posed(scene, doc, &Default::default())
}

/// The same with the bodies where a pose of an animation has them, and in its colours.
pub fn render_meshes_posed(scene: &construct_model::engine::Scene, doc: &Document, pose: &construct_model::animation::Pose) -> Vec<construct_render::Mesh> {
    let linear = |srgb: [f32; 3]| srgb.map(|c| c.clamp(0.0, 1.0).powf(2.2));
    let mut out = Vec::new();
    let mut read = Default::default();
    for (i, b) in scene.bodies.iter().enumerate().filter(|(_, b)| pose.shown.get(&b.id).copied().unwrap_or(b.visible) && !b.mesh.indices.is_empty()) {
        let place = pose.places.get(&b.id).map_or(glam::Affine3A::IDENTITY, |p| p.as_affine3a());
        // an explicit colour wins; otherwise the material's own, otherwise the palette
        let srgb = doc.body_appearance.get(&b.id).copied().or(body_material_look(doc, b.id).map(|l| l.0)).unwrap_or(BODY_PALETTE[i % BODY_PALETTE.len()]);
        let tint = pose.colours.get(&b.id);
        let (color, finish) = (linear(animation::tinted(srgb, tint)), body_finish(doc, b.id));
        let pictured = Pictured::of(b, doc, &mut read);
        let cover = pictured.cover.clone();
        let own = doc.face_looks.get(&b.id);
        if own.is_none() && pictured.layers.is_empty() {
            out.push(construct_render::Mesh { positions: b.mesh.positions.clone(), indices: b.mesh.indices.clone(), color, finish, cover, layers: vec![], place });
            continue;
        }
        // the triangles of each appearance, the body's first
        type Part<'a> = (Option<&'a construct_model::look::Look>, Option<u32>, Vec<u32>);
        let mut parts: Vec<Part> = vec![(None, None, vec![])];
        for (t, tri) in b.mesh.indices.chunks_exact(3).enumerate() {
            let face = b.mesh.tri_face.get(t).copied();
            let look = face.and_then(|f| b.face_names.get(f as usize)).and_then(|n| own?.get(n));
            let laid = pictured.laid(face, [0, 1, 2].map(|i| glam::Vec3::from(b.mesh.positions[tri[i] as usize])));
            match parts.iter_mut().find(|p| p.0 == look && p.1 == laid) {
                Some(p) => p.2.extend_from_slice(tri),
                None => parts.push((look, laid, tri.to_vec())),
            }
        }
        for (look, laid, mut indices) in parts.into_iter().filter(|p| !p.2.is_empty()) {
            // only the points it uses
            let mut at = std::collections::HashMap::new();
            let mut positions = Vec::new();
            for k in &mut indices {
                *k = *at.entry(*k).or_insert_with(|| {
                    positions.push(b.mesh.positions[*k as usize]);
                    positions.len() as u32 - 1
                });
            }
            let (color, finish) = look.map_or((color, finish), |l| (linear(animation::tinted(l.rgb, tint)), look_finish(l)));
            out.push(construct_render::Mesh { positions, indices, color, finish, cover: cover.clone().filter(|_| look.is_none()), layers: pictured.on(laid), place });
        }
    }
    out
}

/// A render's settings as a design has them. The focal length is the camera's, not theirs.
pub fn render_settings(r: &construct_model::rendering::Rendering) -> construct_render::Settings {
    let rgb = |c: [u8; 3]| glam::Vec3::from(c.map(f32::from)) / 255.0;
    let (az, el) = (r.sun.azimuth.to_radians(), r.sun.elevation.to_radians());
    let light = |l: &construct_model::rendering::Light| construct_render::Light {
        azimuth: l.azimuth,
        elevation: l.elevation,
        distance: l.distance,
        radius: l.radius,
        strength: l.strength,
        color: construct_render::Light::linear(l.color),
    };
    construct_render::Settings {
        lights: std::array::from_fn(|i| r.lights.get(i).map(light)),
        ground: r.ground,
        ground_reflection: r.reflection,
        exposure: r.exposure,
        depth_of_field: r.blur,
        background: r.background.map(rgb),
        ..Default::default()
    }
    .with_environment(&construct_render::Environment::named(&r.environment).unwrap_or(construct_render::ENVIRONMENTS[0]))
    .with_sun(glam::Vec3::new(el.cos() * az.cos(), el.cos() * az.sin(), el.sin()), r.sun.strength)
}

/// Renders a document's visible bodies from a named view (iso, front, back, left, right,
/// top, bottom).
pub fn render_view(scene: &construct_model::engine::Scene, doc: &Document, view: &str, settings: &construct_render::Settings) -> Result<construct_render::Image, String> {
    let (meshes, cam) = render_setup(scene, doc, view)?;
    Ok(construct_render::render(&meshes, &cam, settings, None))
}

/// A small picture of a design for lists of files (the Home page): its visible bodies from
/// the home (isometric) view, path traced on the processor at a few samples, on a dark
/// backdrop. Recomputes the design with `engine`; an empty design is an error.
pub fn thumbnail(engine: &mut Engine, doc: &Document, width: usize, height: usize) -> Result<construct_render::Image, String> {
    wire_engine(engine);
    let scene = engine.recompute(doc);
    thumbnail_of(&scene, doc, width, height)
}

/// A thumbnail of an already computed scene (see `thumbnail`).
pub fn thumbnail_of(scene: &construct_model::engine::Scene, doc: &Document, width: usize, height: usize) -> Result<construct_render::Image, String> {
    let (meshes, mut cam) = render_setup(scene, doc, "iso")?;
    // the fitted view leaves a margin for big renders; a thumbnail fills its frame
    cam.fov_y *= 0.85;
    if let Some(h) = &mut cam.ortho_half_height {
        *h *= 0.85;
    }
    // a dark backdrop with no floor: light parts stand out, and it matches the app's cards
    let st = construct_render::Settings {
        width: width.max(8),
        height: height.max(8),
        samples: 6,
        ground: false,
        background: Some(glam::Vec3::new(0.15, 0.16, 0.19)),
        ..Default::default()
    };
    Ok(construct_render::render(&meshes, &cam, &st, None))
}

/// The visible bodies as render meshes and a camera fitted to them from a named view.
pub fn render_setup(scene: &construct_model::engine::Scene, doc: &Document, view: &str) -> Result<(Vec<construct_render::Mesh>, construct_render::Camera), String> {
    let meshes = render_meshes(scene, doc);
    if meshes.is_empty() {
        return Err("nothing visible to render".into());
    }
    let (yaw, pitch) = match view {
        "iso" | "home" => (-55.0, 30.0),
        "front" => (-90.0, 0.0),
        "back" => (90.0, 0.0),
        "right" => (0.0, 0.0),
        "left" => (180.0, 0.0),
        "top" => (-90.0, 89.5),
        "bottom" => (-90.0, -89.5),
        v => return Err(format!("unknown view {v} (iso, front, back, left, right, top, bottom)")),
    };
    let cam = construct_render::Camera::fit(&meshes, yaw, pitch);
    Ok((meshes, cam))
}

#[cfg(test)]
mod look_tests {
    /// A thumbnail shows the design: the right size, and a good share of its pixels differ
    /// from the empty backdrop; an empty design is refused.
    #[test]
    fn thumbnail_shows_the_design() {
        use construct_model::{command::Command, BodyOp, Document, FeatureKind, OriginPlane, PlaneRef, PrimitiveKind};
        let mut doc = Document::new("t");
        let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        assert!(super::thumbnail(&mut e, &doc, 64, 40).is_err());
        Command::AddFeature {
            name: None,
            kind: FeatureKind::Primitive {
                kind: PrimitiveKind::Box { x: "40".into(), y: "20".into(), z: "10".into() },
                plane: PlaneRef::Origin(OriginPlane::XY),
                origin: ["0".into(), "0".into(), "0".into()],
                op: BodyOp::NewBody,
                targets: vec![],
            },
            index: None,
        }
        .apply(&mut doc)
        .unwrap();
        let img = super::thumbnail(&mut e, &doc, 64, 40).unwrap();
        if let Ok(p) = std::env::var("CONSTRUCT_THUMB_DUMP") {
            std::fs::write(p, img.png().unwrap()).unwrap();
        }
        assert_eq!((img.width, img.height), (64, 40));
        // the backdrop is the top-left corner's colour; count pixels clearly unlike it
        let bg = img.pixel(0, 0);
        let differs = (0..40)
            .flat_map(|y| (0..64).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let p = img.pixel(x, y);
                (0..3).map(|c| (p[c] as i32 - bg[c] as i32).abs()).sum::<i32>() > 40
            })
            .count();
        assert!(differs > 64 * 40 / 6, "only {differs} pixels show the part");
    }

    /// Every library material has a render look, so a material never renders as the default grey.
    #[test]
    fn every_library_material_has_a_look() {
        for m in construct_model::material::LIBRARY {
            assert!(super::material_look(&m.name).is_some(), "{}", m.name);
        }
        // every texture name maps to a render pattern, and the names agree
        // the model's names for what a render knows, and its limits
        assert_eq!(construct_model::rendering::ENVIRONMENTS, construct_render::ENVIRONMENTS.map(|e| e.name));
        assert_eq!(construct_model::rendering::LIGHTS, construct_render::LIGHTS);
        let (sun, first) = (construct_model::rendering::Rendering::default().sun, construct_render::ENVIRONMENTS[0]);
        assert_eq!((sun.azimuth, sun.elevation, sun.strength), (first.sun_azimuth, first.sun_elevation, first.sun_strength));
        let light = construct_model::rendering::Rendering { lights: vec![Default::default()], ..Default::default() };
        let light = super::render_settings(&light).lights[0].unwrap();
        assert!(light == construct_render::Light::default() && light.is_valid());
        for t in construct_model::TEXTURES {
            assert!(construct_render::Pattern::ALL.iter().any(|p| p.name() == t), "{t}");
        }
    }

    /// A body's texture choice overrides its material's, survives saving, and an unknown
    /// name is refused.
    #[test]
    fn texture_overrides_the_material_and_round_trips() {
        use construct_model::{command::Command, BodyId, Document, FeatureId};
        use construct_render::Pattern;
        let mut doc = Document::new("t");
        let b = BodyId(FeatureId(1), 0);
        Command::SetBodyMaterial { body: b, material: "Oak".into() }.apply(&mut doc).unwrap();
        assert_eq!(super::body_finish(&doc, b).pattern, Pattern::Wood);
        Command::SetBodyTexture { body: b, texture: "Carbon fibre".into() }.apply(&mut doc).unwrap();
        assert_eq!(super::body_finish(&doc, b).pattern, Pattern::Carbon);
        Command::SetBodyTexture { body: b, texture: "None".into() }.apply(&mut doc).unwrap();
        assert_eq!(super::body_finish(&doc, b).pattern, Pattern::None);
        let back: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(back.body_textures.get(&b).map(String::as_str), Some("None"));
        Command::SetBodyTexture { body: b, texture: String::new() }.apply(&mut doc).unwrap();
        assert_eq!(super::body_finish(&doc, b).pattern, Pattern::Wood);
        assert!(Command::SetBodyTexture { body: b, texture: "Marble".into() }.apply(&mut doc).is_err());
        // a whole appearance covers the material's, and taken off leaves it as it was
        let oak = doc.clone();
        let gold = construct_model::look::by_name("Gold").unwrap();
        let mut h = construct_model::command::History::new();
        h.apply(&mut doc, &Command::SetBodyLook { body: b, look: Some(gold.clone()) }).unwrap();
        let f = super::body_finish(&doc, b);
        assert_eq!((f, doc.body_appearance[&b]), (super::look_finish(&gold), gold.rgb));
        assert!(f.metal == 1.0 && f.pattern == Pattern::None);
        let back: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(back, doc);
        // a drag joins the step it began with
        let red = construct_model::look::by_name("Gloss red").unwrap();
        h.amend(&mut doc, &Command::SetBodyLook { body: b, look: Some(red.clone()) }).unwrap();
        let bad = construct_model::look::Look { rgb: [2.0, 0.0, 0.0], ..red.clone() };
        assert!(h.amend(&mut doc, &Command::SetBodyLook { body: b, look: Some(bad) }).is_err());
        assert_eq!(doc.body_appearance[&b], red.rgb);
        assert_eq!(h.undo_len(), 1);
        h.undo(&mut doc);
        assert_eq!(doc, oak);
        h.redo(&mut doc);
        h.apply(&mut doc, &Command::SetBodyLook { body: b, look: None }).unwrap();
        assert_eq!(doc, oak);
    }
}

/// Puts the bodies as they are at the timeline's marker in the place of the features before it.
/// They keep their numbers and their faces the names, so that what comes after the marker, and
/// what is said of them, goes on fitting; sketches and planes stay where something after it reads
/// them. The design is worked out with it, and refused if a body comes out otherwise. `scene` is
/// what the engine worked out last, for this design.
pub fn bake_commands(engine: &mut Engine, scene: &Scene, doc: &Document) -> Result<Vec<construct_model::command::Command>, String> {
    use construct_model::command::Command;
    if scene.errors() > 0 {
        return Err("fix the features with errors first".into());
    }
    if let Some(m) = scene.bodies.iter().find(|b| matches!(b.kind, SceneBodyKind::Mesh)) {
        return Err(format!("{} is a mesh body; only solids and surfaces can be baked", m.name));
    }
    let ids: Vec<_> = scene.bodies.iter().map(|b| b.id).collect();
    if ids.is_empty() {
        return Err("there are no bodies to keep".into());
    }
    let (text, bodies) = engine.based(&ids)?;
    let mut key = "base.og".to_string();
    let mut n = 2;
    while doc.attachments.contains_key(&key) {
        key = format!("base-{n}.og");
        n += 1;
    }
    // what is read after the marker and has no body of its own stays
    let at = doc.active().len();
    let mut stays = std::collections::BTreeSet::new();
    let mut next: Vec<&construct_model::Feature> = doc.features[at..].iter().collect();
    while let Some(f) = next.pop() {
        for d in doc.needs(&f.kind) {
            if let Some(i) = doc.index_of(d).filter(|i| *i < at)
                && doc.features[i].kind.is_reference()
                && stays.insert(d)
            {
                next.push(&doc.features[i]);
            }
        }
    }
    let features: Vec<_> = doc.features[..at].iter().map(|f| f.id).filter(|f| !stays.contains(f)).collect();
    let bake = Command::Bake { attachment: key, bytes: text.into_bytes(), bodies, features, fixed: vec![] };
    checked(engine, doc, bake).map(|b| vec![b])
}

/// What working without history leaves in the timeline.
fn stays(f: &construct_model::Feature) -> bool {
    use construct_model::FeatureKind as K;
    f.kind.is_reference() || matches!(f.kind, K::Joint { .. } | K::CloseLoop { .. } | K::Constrain { .. })
}

/// Whether a design worked on without history has steps that would go into its base feature.
pub fn settles(doc: &Document) -> bool {
    doc.direct && doc.rollback.is_none() && doc.features.iter().any(|f| !stays(f) && !matches!(f.kind, construct_model::FeatureKind::Base { .. }))
}

/// The same for a design worked on without history: all that was done to bodies goes into the
/// base feature. Sketches, planes, axes, points and origins stay, where they are now, and so do
/// joints that leave the bodies where they are. None where there is nothing to put away.
pub fn settle_commands(engine: &mut Engine, scene: &Scene, doc: &Document) -> Result<Option<construct_model::command::Command>, String> {
    use construct_model::command::Command;
    use construct_model::{AlignOn, AxisDef, FeatureKind as K, PlaneRef, PointDef};
    if !settles(doc) || scene.errors() > 0 {
        return Ok(None);
    }
    if let Some(m) = scene.bodies.iter().find(|b| matches!(b.kind, SceneBodyKind::Mesh)) {
        return Err(format!("{} is a mesh body, which a base feature cannot have", m.name));
    }
    let ids: Vec<_> = scene.bodies.iter().map(|b| b.id).collect();
    let features: Vec<_> = doc.features.iter().filter(|f| !stays(f)).map(|f| f.id).collect();
    if ids.is_empty() {
        return Err("there are no bodies left to keep".into());
    }
    // what reads what goes, or something that does
    let mut loose: std::collections::BTreeSet<_> = features.iter().copied().collect();
    let mut fixed = vec![];
    for f in doc.features.iter().filter(|f| f.kind.is_reference()) {
        let reads = doc.needs(&f.kind).iter().any(|d| loose.contains(d));
        if !reads && !matches!(f.kind, K::ComponentOrigin { .. }) {
            continue;
        }
        loose.insert(f.id);
        let lost = || format!("{} is not there to be put where it is", f.name);
        let mm = |p: glam::DVec3| p.to_array().map(|v| format!("{v} mm"));
        let kind = match &f.kind {
            K::Sketch { sketch, projected, .. } => {
                let s = scene.sketches.get(&f.id).ok_or_else(lost)?;
                // what was projected into it is part of it from now
                let sketch = if projected.is_empty() { sketch.clone() } else { s.sketch.clone() };
                K::Sketch { plane: PlaneRef::Fixed(s.frame), sketch, projected: vec![] }
            }
            K::ConstructionPlane { .. } | K::ConstructionPlaneBy { .. } => K::ConstructionPlane { base: PlaneRef::Fixed(*scene.planes.get(&f.id).ok_or_else(lost)?), offset: "0 mm".into() },
            K::ConstructionAxis { .. } => {
                let (p, d) = scene.axes.get(&f.id).ok_or_else(lost)?;
                K::ConstructionAxis { def: AxisDef::TwoPoints(mm(*p), mm(*p + d.normalize() * 10.0)) }
            }
            K::ConstructionPoint { .. } => K::ConstructionPoint { def: PointDef::On(AlignOn::Place { place: mm(*scene.points.get(&f.id).ok_or_else(lost)?) }) },
            K::ComponentOrigin { .. } => K::ComponentOrigin { base: PlaneRef::Fixed(*scene.plane_copies.get(&(f.id, 1)).ok_or_else(lost)?), translate: ["0 mm", "0 mm", "0 mm"].map(String::from), angle: "0 deg".into() },
            _ => return Err(format!("{} cannot do without the history", f.name)),
        };
        fixed.push((f.id, kind));
    }
    let (text, bodies) = engine.based(&ids)?;
    let key = (1..).map(|n| if n == 1 { "base.og".to_string() } else { format!("base-{n}.og") }).find(|k| !doc.attachments.contains_key(k)).expect("there is a free name");
    checked(engine, doc, Command::Bake { attachment: key, bytes: text.into_bytes(), bodies, features, fixed }).map(Some)
}

/// Works the design out with a base feature in it, and refuses that if anything comes out otherwise.
fn checked(engine: &mut Engine, doc: &Document, bake: construct_model::command::Command) -> Result<construct_model::command::Command, String> {
    // the whole design before and after
    let whole = |doc: &Document| Document { rollback: None, ..doc.clone() };
    let (was, mut trial) = (whole(doc), doc.clone());
    bake.apply(&mut trial).map_err(|e| e.to_string())?;
    let trial = whole(&trial);
    let was = engine.recompute(&was);
    let called = |e: &Engine, s: &Scene| -> Vec<_> {
        let sorted = |v: Vec<String>| { let mut v = v; v.sort(); v };
        s.bodies.iter().map(|b| (b.id, sorted(e.face_names(b.id).into_values().collect()), sorted(e.edge_names(b.id).into_values().collect()))).collect()
    };
    let names = called(engine, &was);
    let now = engine.recompute(&trial);
    let broken = |s: &Scene, d: &Document| d.features.iter().find(|f| s.status.get(&f.id).is_some_and(|s| !s.errors.is_empty())).map(|f| f.name.clone());
    if let (Some(f), None) = (broken(&now, &trial), broken(&was, doc)) {
        return Err(format!("{f} would not work without the history"));
    }
    let size = |b: &construct_model::engine::SceneBody| match &b.kind {
        SceneBodyKind::Solid { mass, .. } => mass.as_ref().map_or(0.0, |m| m.volume),
        SceneBodyKind::Sheet { area, .. } => *area,
        SceneBodyKind::Mesh => 0.0,
    };
    let there = |b: &construct_model::engine::SceneBody| match &b.kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => Some((m.centroid, (m.bbox_max - m.bbox_min).length())),
        _ => None,
    };
    for b in &was.bodies {
        let same = now.body(b.id).is_some_and(|n| (size(n) - size(b)).abs() <= 1e-6 * size(b).abs());
        if !same {
            return Err(format!("{} would come out otherwise", b.name));
        }
        if let (Some((a, long)), Some((c, _))) = (there(b), now.body(b.id).and_then(there))
            && a.distance(c) > 1e-6 * (long + a.length())
        {
            return Err(format!("{} would come out elsewhere", b.name));
        }
    }
    if called(engine, &now) != names {
        return Err("other bodies or faces would come out".into());
    }
    Ok(bake)
}

#[cfg(test)]
mod size_tests {
    use super::*;

    #[test]
    fn embedded_files_have_a_limit_together() {
        let mut doc = Document::new("t");
        for n in ["a.stl", "b.stl"] {
            doc.attachments.insert(n.into(), vec![7; 1000]);
        }
        let bytes = to_bytes(&doc).unwrap();
        assert_eq!(from_bytes_within(&bytes, 2000).unwrap(), doc);
        assert!(from_bytes_within(&bytes, 1999).is_err());
    }
}

#[cfg(test)]
mod bake_tests {
    use super::*;
    use construct_model::command::{Command, History};

    #[test]
    fn baking_keeps_the_shape_and_drops_the_history() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/bracket.construct");
        let mut doc = load(&path).unwrap();
        let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        wire_engine(&mut e);
        let before = e.recompute(&doc);
        let vol = |s: &Scene| -> Vec<f64> {
            s.bodies.iter().filter_map(|b| match &b.kind { SceneBodyKind::Solid { mass: Some(m), .. } => Some(m.volume), _ => None }).collect()
        };
        let v0 = vol(&before);
        let first = before.bodies[0].id;
        let mut h = History::new();
        h.apply(&mut doc, &Command::SetBodyMaterial { body: first, material: "Brass".into() }).unwrap();
        let before = e.recompute(&doc);
        let cmds = bake_commands(&mut e, &before, &doc).unwrap();
        let n_params = doc.params.params.len();
        h.apply_all(&mut doc, "Bake", &cmds).unwrap();
        assert_eq!(doc.features.len(), 1);
        assert_eq!(doc.params.params.len(), n_params);
        // (what was read is of old rules, what is made of it of the newest)
        assert_eq!(doc.features[0].rules, construct_model::NO_MARKS);
        let after = e.recompute(&doc);
        assert_eq!(after.errors(), 0);
        let v1 = vol(&after);
        assert_eq!(v0.len(), v1.len());
        for (a, b) in v0.iter().zip(&v1) {
            assert!((a - b).abs() < a * 1e-3, "{a} vs {b}");
        }
        assert_eq!(doc.body_materials.get(&after.bodies[0].id).map(String::as_str), Some("Brass"));
        // a press-pull style edit works on the baked base: cut a hole through it
        let base = after.bodies[0].id;
        h.apply(&mut doc, &Command::AddFeature {
            name: None,
            kind: construct_model::FeatureKind::Primitive {
                kind: construct_model::PrimitiveKind::Cylinder { radius: "3 mm".into(), height: "200 mm".into() },
                plane: construct_model::PlaneRef::Origin(construct_model::OriginPlane::YZ),
                origin: ["20 mm".into(), "2 mm".into(), "-100 mm".into()],
                op: construct_model::BodyOp::Cut,
                targets: vec![base],
            },
            index: None,
        })
        .unwrap();
        let cut = e.recompute(&doc);
        assert_eq!(cut.errors(), 0);
        assert!(vol(&cut)[0] < v1[0]);
        // undo brings the history back in one step
        h.undo(&mut doc);
        h.undo(&mut doc);
        assert!(doc.features.len() > 1);
    }
}
