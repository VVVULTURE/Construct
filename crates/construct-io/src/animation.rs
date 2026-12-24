//! Storyboards played: the scene, the look and the camera at a time, for the app's view and for
//! the frames of a video.

use construct_model::animation::{ActionKind, Pose, Storyboard};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::{BodyId, Document};
use glam::{DAffine3, DVec3};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `own` with a tint over it, both as they are seen (sRGB).
pub fn tinted(own: [f32; 3], tint: Option<&([f32; 3], f32)>) -> [f32; 3] {
    tint.map_or(own, |(c, much)| std::array::from_fn(|i| own[i] + (c[i] - own[i]) * much))
}

/// Where a body's middle is: its centre of mass, or the middle of the box round it.
pub fn middle(scene: &Scene, id: BodyId) -> DVec3 {
    let Some(b) = scene.body(id) else { return DVec3::ZERO };
    if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind {
        return m.centroid;
    }
    let (lo, hi) = b.mesh.positions.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| {
        let p = DVec3::from(p.map(f64::from));
        (lo.min(p), hi.max(p))
    });
    if lo.is_finite() { (lo + hi) / 2.0 } else { DVec3::ZERO }
}

/// A body's middle and how much of the whole it is.
pub fn weight(scene: &Scene, id: BodyId) -> (DVec3, f64) {
    let v = match scene.body(id).map(|b| &b.kind) {
        Some(SceneBodyKind::Solid { mass: Some(m), .. }) => m.volume,
        _ => 1e-6,
    };
    (middle(scene, id), v)
}

/// How all is at a time, with the bodies as this scene has them.
pub fn pose_at(scene: &Scene, s: &Storyboard, t: f64) -> Pose {
    s.at(t, &|b| middle(scene, b), None)
}

/// The scene with its bodies where a pose has them. What helps to construct is not on the stage.
pub fn staged(scene: &Scene, pose: &Pose) -> Scene {
    let mut out = Scene { bodies: scene.bodies.clone(), params: scene.params.clone(), status: scene.status.clone(), stats: scene.stats.clone(), ..Default::default() };
    for b in &mut out.bodies {
        if let Some(on) = pose.shown.get(&b.id) {
            b.visible = *on;
        }
        if let Some(to) = pose.places.get(&b.id).filter(|to| **to != DAffine3::IDENTITY) {
            let m = Arc::make_mut(&mut b.mesh);
            let point = |p: &mut [f32; 3]| *p = to.transform_point3(DVec3::from(p.map(f64::from))).as_vec3().to_array();
            m.positions.iter_mut().for_each(point);
            m.edges.iter_mut().flat_map(|e| &mut e.1).for_each(point);
            m.normals.iter_mut().for_each(|n| *n = to.transform_vector3(DVec3::from(n.map(f64::from))).as_vec3().to_array());
        }
    }
    out
}

/// The design with its joints where the motion studies of a pose have them, if it has any.
pub fn driven(doc: &Document, pose: &Pose) -> Result<Option<Document>, String> {
    if pose.motions.is_empty() {
        return Ok(None);
    }
    let mut d = doc.clone();
    for (name, along) in &pose.motions {
        let m = doc.motions.iter().find(|m| m.name == *name).ok_or_else(|| format!("the motion study '{name}' of the storyboard is gone"))?;
        m.pose(&mut d, along * f64::from(m.steps))?;
    }
    Ok(Some(d))
}

/// A storyboard with what is needed to show it at any time.
pub struct Player {
    engine: Engine,
    doc: Document,
    story: Storyboard,
    base: Scene,
    /// How far along the motion studies are in `base`.
    motions: Vec<(String, f64)>,
    /// The box round the design at rest: the ground and the grain of wood stay as they are there.
    rest: Option<(glam::Vec3, glam::Vec3)>,
    /// How it is at the time asked for last.
    now: Pose,
    /// Whether the annotations are to be in the pictures.
    pub annotated: bool,
    /// Their colours: as the first picture asks for, so that they do not change on the way.
    ink: Option<crate::labels::Ink>,
}

impl Player {
    pub fn new(mut engine: Engine, doc: &Document, story: &Storyboard) -> Result<Player, String> {
        story.check()?;
        let base = engine.recompute(doc);
        let meshes = crate::render_meshes(&base, doc);
        let rest = (!meshes.is_empty()).then(|| construct_render::bounds(&meshes));
        Ok(Player { engine, doc: doc.clone(), story: story.clone(), base, motions: vec![], rest, now: Pose::default(), annotated: false, ink: None })
    }

    /// The times of the frames of a video, the last one at the very end.
    pub fn times(&self, fps: f64) -> Vec<f64> {
        frame_times(self.story.long(), fps)
    }

    /// What is to be seen at a time: the scene for a render, and the view it is led to.
    pub fn scene(&mut self, t: f64) -> Result<(construct_render::Scene, Option<construct_render::Camera>), String> {
        let rest = self.rest;
        self.at(t).map(|(meshes, camera)| (construct_render::Scene::within(&meshes, rest), camera))
    }

    /// The meshes, each with its place, and the view.
    pub fn at(&mut self, t: f64) -> Result<(Vec<construct_render::Mesh>, Option<construct_render::Camera>), String> {
        let ways = pose_at(&self.base, &self.story, t).motions;
        if ways != self.motions {
            let doc = driven(&self.doc, &Pose { motions: ways.clone(), ..Default::default() })?.unwrap_or_else(|| self.doc.clone());
            self.base = self.engine.recompute(&doc);
            self.motions = ways;
        }
        let pose = pose_at(&self.base, &self.story, t);
        let out = (crate::render_meshes_posed(&self.base, &self.doc, &pose), pose.view.as_ref().map(crate::named::view_camera));
        self.now = pose;
        Ok(out)
    }

    /// Writes the annotations into a picture of the time asked for last, if they are to be in it.
    /// How many there are.
    pub fn annotate(&mut self, img: &mut construct_render::Image, traced: &construct_render::Scene, cam: &construct_render::Camera) -> usize {
        if !self.annotated {
            return 0;
        }
        let ink = *self.ink.get_or_insert_with(|| crate::labels::Ink::of(img));
        crate::labels::annotate(img, traced, cam, &self.base, &self.doc, self.now.view.as_ref().and_then(|v| v.shows.as_deref()), &self.now, ink)
    }
}

/// So many pictures a second over a time, one at its beginning and one at its end.
pub fn frame_times(long: f64, fps: f64) -> Vec<f64> {
    let n = (long * fps).round().max(1.0) as usize;
    (0..=n).map(|i| long * i as f64 / n as f64).collect()
}

/// What a storyboard needs that the design has no more, to be said before it is played.
pub fn missing(doc: &Document, scene: &Scene, s: &Storyboard) -> Vec<String> {
    let mut out = vec![];
    for (i, a) in s.actions.iter().enumerate() {
        let gone = a.kind.bodies().iter().filter(|b| scene.body(**b).is_none()).count();
        if gone > 0 {
            out.push(format!("action {} ({}): {gone} of its bodies {} gone", i + 1, a.kind.label(), if gone == 1 { "is" } else { "are" }));
        }
        if let ActionKind::Motion { study } = &a.kind
            && !doc.motions.iter().any(|m| m.name == *study)
        {
            out.push(format!("action {}: the motion study '{study}' is gone", i + 1));
        }
    }
    out
}

/// What a video is written as.
pub enum Film {
    /// Pictures of their own: frame_00000.png and on, in a folder.
    Frames(PathBuf, usize),
    Gif(construct_render::GifWriter),
    /// ffmpeg takes the pictures as they come and makes the file.
    Coded { run: std::process::Child, path: PathBuf, said: std::thread::JoinHandle<String>, size: (usize, usize) },
}

/// Whether ffmpeg can be run here: MP4 and WebM are made by it.
pub fn has_ffmpeg() -> bool {
    let mut c = std::process::Command::new("ffmpeg");
    c.arg("-version").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    quiet(&mut c);
    c.status().is_ok_and(|s| s.success())
}

/// No black window beside the app for it.
fn quiet(_c: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _c.creation_flags(0x0800_0000);
    }
}

impl Film {
    /// By the ending of `out`: .mp4 or .webm (with ffmpeg), .gif, else a folder for pictures.
    /// Nothing that is there is written over.
    pub fn create(out: &Path, w: usize, h: usize, fps: f64) -> Result<Film, String> {
        let ending = out.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !ending.is_empty() && out.exists() {
            return Err(format!("{} already exists; choose another name or move it", out.display()));
        }
        match ending.as_str() {
            "gif" => Ok(Film::Gif(construct_render::GifWriter::create(out, w, h, 800, fps as f32)?)),
            "mp4" | "webm" => {
                use std::process::{Command, Stdio};
                // both codecs take pictures of an even size with colour at half of it
                let (w, h) = (w & !1, h & !1);
                if w == 0 || h == 0 {
                    return Err("the pictures are too small for a video".into());
                }
                let mut c = Command::new("ffmpeg");
                c.args(["-hide_banner", "-loglevel", "error", "-n", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &format!("{fps}"), "-i", "-"]);
                c.args(if ending == "mp4" { &["-c:v", "libx264", "-crf", "18", "-pix_fmt", "yuv420p", "-movflags", "+faststart"][..] } else { &["-c:v", "libvpx-vp9", "-crf", "24", "-b:v", "0", "-pix_fmt", "yuv420p"][..] });
                c.arg(std::path::absolute(out).map_err(|e| e.to_string())?).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
                quiet(&mut c);
                let mut run = c.spawn().map_err(|e| format!("a .{ending} file is made by ffmpeg, which could not be started ({e}); install it, or write a .gif or pictures into a folder"))?;
                let mut err = run.stderr.take().expect("asked for");
                let said = std::thread::spawn(move || {
                    let mut s = String::new();
                    let _ = std::io::Read::read_to_string(&mut err, &mut s);
                    s
                });
                Ok(Film::Coded { run, path: out.into(), said, size: (w, h) })
            }
            "" => {
                std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
                if let Some(p) = std::fs::read_dir(out).map_err(|e| format!("{}: {e}", out.display()))?.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("frame_"))) {
                    return Err(format!("{} already exists; choose an empty folder or move the old frames", p.display()));
                }
                Ok(Film::Frames(out.into(), 0))
            }
            e => Err(format!("a video is written as .mp4, .webm, .gif or into a folder, not as .{e}")),
        }
    }

    pub fn add(&mut self, img: &construct_render::Image) -> Result<(), String> {
        match self {
            Film::Frames(dir, n) => {
                let p = dir.join(format!("frame_{n:05}.png"));
                *n += 1;
                std::fs::write(&p, img.png()?).map_err(|e| format!("{}: {e}", p.display()))
            }
            Film::Gif(g) => g.add(img),
            Film::Coded { run, size: (w, h), .. } => {
                use std::io::Write;
                let to = run.stdin.as_mut().expect("open until it is finished");
                img.rgba.chunks_exact(4 * img.width).take(*h).try_for_each(|row| to.write_all(&row[..4 * *w])).map_err(|e| format!("ffmpeg stopped: {e}"))
            }
        }
    }

    /// Closes the file. A video given up is taken away again, as half of one cannot be played.
    pub fn finish(self, whole: bool) -> Result<(), String> {
        let Film::Coded { mut run, path, said, .. } = self else { return Ok(()) };
        drop(run.stdin.take());
        if !whole {
            let _ = run.kill();
        }
        let ended = run.wait().map_err(|e| e.to_string())?;
        let said = said.join().unwrap_or_default();
        if !whole {
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
        if ended.success() { Ok(()) } else { Err(format!("ffmpeg could not make {}: {}", path.display(), said.trim())) }
    }
}

/// Draws storyboards, one after another, frame by frame into a video. `draw` makes a picture of a scene from a
/// camera, `otherwise` is where it is seen from as long as the storyboard does not say, and
/// `go_on` is told how many are done and says whether to. How many were made.
pub fn film(players: &mut [Player], mut to: Film, fps: f64, otherwise: construct_render::Camera, draw: &mut dyn FnMut(&construct_render::Scene, &construct_render::Camera) -> Result<construct_render::Image, String>, go_on: &mut dyn FnMut(usize, usize) -> bool) -> Result<usize, String> {
    let times: Vec<(usize, f64)> = players.iter().enumerate().flat_map(|(i, p)| p.times(fps).into_iter().map(move |t| (i, t))).collect();
    let mut one = |to: &mut Film, (i, t): (usize, f64)| {
        let (scene, camera) = players[i].scene(t)?;
        let camera = camera.unwrap_or(otherwise);
        let mut img = draw(&scene, &camera)?;
        players[i].annotate(&mut img, &scene, &camera);
        to.add(&img)
    };
    for (i, t) in times.iter().enumerate() {
        if !go_on(i, times.len()) {
            to.finish(false)?;
            return Ok(i);
        }
        if let Err(e) = one(&mut to, *t) {
            // what ffmpeg said tells more than that it stopped
            let why = to.finish(true).err();
            return Err(why.unwrap_or(e));
        }
    }
    go_on(times.len(), times.len());
    to.finish(true)?;
    Ok(times.len())
}
