//! Application state and UI.

use crate::camera::{Camera, View};
use crate::gpu::{DrawData, Marked, Top, ViewportCallback, Vtx};
use crate::pick::{self, Hit};
use crate::workspace::Space;
use crate::sketcher::{self, SketchEdit, Tool};
use crate::worker::{Done, Job, Worker};
use construct_io::ExportFormat;
use construct_model::command::{Command, History};
use construct_model::engine::{Scene, SceneBody, SceneBodyKind};
use construct_model::sketch::Sketch2d;
use construct_model::*;
use egui::{Color32, Pos2, RichText};
use glam::{DVec2, DVec3};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

#[path = "sim.rs"]
mod sim;
#[path = "light.rs"]
mod light;
#[path = "millui.rs"]
mod millui;
#[path = "direct.rs"]
mod direct;
#[path = "finder.rs"]
mod finder;
#[path = "inplace.rs"]
mod inplace;
#[path = "blendui.rs"]
mod blendui;
#[path = "chain.rs"]
mod chain;
#[path = "roundui.rs"]
mod roundui;
#[path = "printing.rs"]
mod printing;
#[path = "gradedui.rs"]
mod gradedui;
#[path = "customui.rs"]
mod customui;
#[path = "joinui.rs"]
mod joinui;
#[path = "generative.rs"]
mod generative;
#[path = "outcomes.rs"]
mod outcomes;
#[path = "tries.rs"]
mod tries;
#[path = "motion.rs"]
mod motion;
#[path = "animate.rs"]
mod animate;
#[path = "partslist.rs"]
mod partslist;
#[path = "select.rs"]
mod select;
#[path = "hold.rs"]
mod hold;
#[path = "boundary.rs"]
mod boundary;
#[path = "sheetrule.rs"]
mod sheetrule;
#[path = "measure.rs"]
mod measure;
#[path = "views.rs"]
mod views;
#[path = "callouts.rs"]
mod callouts;
#[path = "analyse.rs"]
mod analyse;
#[path = "comps.rs"]
mod comps;
#[path = "labels.rs"]
mod labels;
#[path = "paths.rs"]
mod paths;
#[path = "points.rs"]
mod points;
#[path = "parts.rs"]
mod parts;
#[path = "holeui.rs"]
mod holeui;
pub use parts::Part;
#[path = "mats.rs"]
mod mats;
#[path = "props.rs"]
mod props;
#[path = "configs.rs"]
mod configs;
#[path = "forms.rs"]
mod forms;
#[path = "card.rs"]
mod card;
pub use card::Kept;
#[path = "pictured.rs"]
mod pictured;
#[path = "decals.rs"]
mod decals;
#[path = "lights.rs"]
mod lights;
#[path = "slow.rs"]
mod slow;
#[path = "script.rs"]
mod script;
#[path = "looks.rs"]
mod looks;
#[path = "stop.rs"]
mod stop;
#[path = "drawsheet.rs"]
mod drawsheet;
#[cfg(test)]
#[path = "frames.rs"]
mod frames;
#[cfg(test)]
#[path = "logic.rs"]
mod logic;
#[cfg(test)]
#[path = "sessions.rs"]
mod sessions;
/// In a test no window of the system opens: every file dialog is cancelled at once.
#[cfg(test)]
pub(crate) use sessions::rfd;

#[derive(Debug, Clone, PartialEq)]
pub enum Sel {
    Face {
        body: BodyId,
        name: String,
        hint: Hint,
    },
    Edge {
        body: BodyId,
        name: String,
        hint: Hint,
    },
    Body(BodyId),
    Feature(FeatureId),
    /// A corner, with an edge that ends there.
    Vertex { edge: EdgeRef, at: DVec3 },
    /// A profile, point or curve of a sketch.
    Sketched { sketch: FeatureId, part: Part },
}

impl Sel {
    /// The same thing, wherever on it was clicked.
    fn same(&self, o: &Sel) -> bool {
        match (self, o) {
            (Sel::Face { body: a, name: n, .. }, Sel::Face { body: b, name: m, .. }) | (Sel::Edge { body: a, name: n, .. }, Sel::Edge { body: b, name: m, .. }) => a == b && n == m,
            (Sel::Vertex { edge: a, at: p }, Sel::Vertex { edge: b, at: q }) => a.body == b.body && p.distance(*q) < 1e-6,
            _ => self == o,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    None,
    Profiles,
    Edges,
    /// The edges of the second side of a blend.
    Edges2,
    /// The edges of a fillet's further set, by its number.
    RoundSet(u8),
    OpenFaces,
    Bodies,
    Targets,
    Target,
    Tools,
    PlaneFace,
    AxisEdge,
    /// The second direction of a linear pattern.
    AxisEdge2,
    /// Faces of any body (draft, press-pull, delete face).
    Faces,
    /// One cylindrical face (thread).
    Face,
    /// One body (split).
    Body,
    /// Align's target face (on another body).
    ToFace,
    /// A joint's origin on the moving body (a planar face or circular edge).
    JointA,
    /// A joint's origin on the other body.
    JointB,
    /// An assembly constraint's item on the moving body, by constraint index.
    ConA(u8),
    /// An assembly constraint's fixed item.
    ConB(u8),
    /// A point, line or plane that construction geometry goes through, by its number.
    Spot(u8),
    /// A path of sketch curves (see `paths`).
    Curves(u8),
}

#[derive(Clone)]
struct Dialog {
    edit: Option<FeatureId>,
    name: String,
    kind: FeatureKind,
    field: Field,
    /// Opening the dialog also made something (a sketch before it, or the copy it places);
    /// cancelling undoes that, while it is the last thing done: the history's revision after it.
    made_sketch: Option<u64>,
    /// How many triangles it would come to, where that has to be allowed, as it was then.
    many: Option<(FeatureKind, usize)>,
}

impl Dialog {
    /// The step but for whether it may come to many triangles.
    fn plain(&self) -> FeatureKind {
        let mut k = self.kind.clone();
        if let Some(l) = k.large_mut() {
            *l = None;
        }
        k
    }
}


enum Confirm {
    Discard(Box<dyn FnOnce(&mut App)>),
}

pub struct App {
    doc: Document,
    hist: History,
    path: Option<PathBuf>,
    saved_revision: u64,
    /// The sketch being edited as it went into the file last, when it was saved meanwhile.
    saved_sketch: Option<construct_sketch::Sketch2d>,
    worker: Worker,
    stopping: stop::Stopping,
    sent: u64,
    want: u64,
    /// The first of these that is of the design now open.
    first: u64,
    scene: Option<Box<Scene>>,
    scene_rev: u64,
    cam: Camera,
    fitted: bool,
    sel: Vec<Sel>,
    hover: Option<Hit>,
    dialog: Option<Dialog>,
    sketch: Option<SketchEdit>,
    pick_sketch_plane: bool,
    pub ui_cfg: crate::workspace::UiSettings,
    customize: bool,
    /// The preferences window is open.
    pub(crate) prefs: bool,
    /// A preference was changed and is not saved yet.
    pub(crate) prefs_changed: bool,
    /// The interface size last applied.
    pub(crate) scale_set: f32,
    capture: Option<PathBuf>,
    capture_pending: bool,
    capture_slot: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<egui::ColorImage>>>>,
    viewport_rect: egui::Rect,
    draw: Arc<DrawData>,
    draw_key: u64,
    /// What lies over that: marked faces and edges, and the grid.
    top: Arc<Top>,
    /// How the bodies stand on the stage; empty where the design has them.
    stand: Arc<crate::gpu::Stand>,
    top_key: u64,
    /// What the bodies and construction geometry were by the scene's revision, with the meshes
    /// it was taken from, so that none makes room for another at its address.
    drawn_of: Option<(u64, u64, Vec<Arc<construct_geom::BodyMesh>>)>,
    /// Where each body's triangles are among those drawn: how many vertices come before them,
    /// plain and with pictures, and which of its triangles have some.
    spots: std::collections::HashMap<BodyId, Spot>,
    /// Counts the toolpaths shown.
    cam_rev: u64,
    show_grid: bool,
    show_sketches: bool,
    /// The right-click marking menu: where it opened.
    radial: Option<egui::Pos2>,
    last_tool: Option<&'static str>,
    raytrace: RayTrace,
    sheet: drawsheet::SheetUi,
    looks: looks::LooksUi,
    decals: decals::DecalsUi,
    pictured: pictured::Shown,
    props: props::PropsUi,
    naming: Option<comps::Naming>,
    /// The only bodies on show for now; the design keeps its own shown and hidden.
    isolated: Option<comps::Isolated>,
    /// The origin of the component that is worked in.
    active: Option<FeatureId>,
    mats: mats::MatsUi,
    /// The visible model's size (bounding box diagonal), for texture scale.
    model_extent: f32,
    /// The corners of what is shown.
    model_box: (glam::Vec3, glam::Vec3),
    /// The window's GPU (shared by the in-canvas renderer).
    wgpu: Option<egui_wgpu::RenderState>,
    watch: card::Watch,
    slow: slow::Slow,
    clock: Arc<crate::clock::Asked>,
    started: Instant,
    camlib: CamLib,
    confirm_bake: bool,
    /// The state whose last step was asked to go into the base feature.
    settling: Option<u64>,
    addins: Vec<Result<construct_io::addin::AddIn, (std::path::PathBuf, String)>>,
    addin_open: Option<(construct_io::addin::AddIn, Vec<String>)>,
    /// Scripts in the add-ins folder.
    scripts: Vec<PathBuf>,
    script: script::ScriptUi,
    /// Shading triangles of each shown sketch's profiles, keyed by the solved sketch.
    profile_tris: std::collections::BTreeMap<FeatureId, (usize, Arc<Vec<[[f64; 2]; 3]>>)>,
    overhang_view: bool,
    overhang_deg: f32,
    print_settings: construct_slice::Settings,
    profile_name: String,
    rule_ui: sheetrule::RuleUi,
    parts: partslist::PartsUi,
    finder: finder::Finder,
    /// The designs put aside while a part of the last of them is worked on.
    outer: Vec<inplace::Outer>,
    motion: motion::MotionUi,
    stage: animate::Stage,
    convert: Option<sheetrule::ConvertUi>,
    mill_settings: construct_slice::cam::MillSettings,
    cam_preview: Option<construct_slice::cam::Toolpath>,
    mills: millui::Mills,
    sim_rx: Option<std::sync::mpsc::Receiver<Result<construct_slice::cam::Simulation, String>>>,
    /// The last stock simulation, with the settings and the model (`scene_rev`) it was run for.
    simulated: Option<(construct_slice::cam::MillSettings, u64, Option<construct_slice::cam::Simulation>)>,
    cut_kerf: f64,
    /// While sketching: clicks project body faces and edges into the sketch.
    project_mode: bool,
    sim: sim::SimUi,
    /// The mouse, while it is held by the view cube.
    cube_hold: Option<hold::Hold>,
    study_draft: Option<StressStudy>,
    stress_rx: Option<std::sync::mpsc::Receiver<Result<construct_fea::Answer, String>>>,
    buckle_rx: Option<std::sync::mpsc::Receiver<Result<Vec<f64>, String>>>,
    buckle_factors: Vec<f64>,
    stress_result: Option<std::sync::Arc<construct_fea::Answer>>,
    stress_view: bool,
    auto_orient: bool,
    /// Lay the bodies out on the bed instead of printing them where they stand.
    arrange: bool,
    plate_settings: construct_slice::plate::PlateSettings,
    /// The layout being worked out, and the one last shown.
    plating: Option<std::sync::mpsc::Receiver<Result<construct_slice::plate::Plate, String>>>,
    plate: Option<construct_slice::plate::Plate>,
    thermal_draft: Option<ThermalStudyDef>,
    thermal_rx: Option<std::sync::mpsc::Receiver<Result<construct_fea::ThermalResults, String>>>,
    thermal_result: Option<std::sync::Arc<construct_fea::ThermalResults>>,
    thermal_view: bool,
    clearance: f64,
    interference: Option<Vec<String>>,
    interference_rx: Option<std::sync::mpsc::Receiver<Result<Vec<String>, String>>>,
    slicing: Option<std::sync::mpsc::Receiver<Result<(String, construct_slice::Stats, Option<String>), String>>>,
    section: Option<f32>,
    log: Vec<(String, bool)>,
    show_params: bool,
    configs: configs::ConfigUi,
    form: forms::FormUi,
    new_param: (String, String),
    renaming: Option<(FeatureId, String)>,
    /// The timeline's drag and playback state.
    play: Option<JointPlay>,
    tl: TimelineUi,
    /// The command search box (S), when open: the query and the highlighted result.
    cmd_search: Option<(String, usize)>,
    /// The Home page (recent designs) is showing instead of the design.
    pub home: bool,
    home_ui: HomeUi,
    /// Events queued by scripted input for the coming frames.
    script_events: std::collections::VecDeque<Vec<egui::Event>>,
    script_last: egui::Pos2,
    /// Modifier keys a script holds down.
    script_held: egui::Modifiers,
    script_resume: Option<Instant>,
    script_solving: bool,
    /// Edges to draw of bodies with very many, by body, with the mesh they are for.
    /// How large each body's row in the browser is, by what it says, at this scale.
    row_sizes: (f32, std::collections::HashMap<String, egui::Vec2>),
    folds: std::cell::RefCell<std::collections::HashMap<BodyId, (Arc<construct_geom::BodyMesh>, Arc<Vec<bool>>)>>,
    /// For each body's edges, the other half of the circle it is half of.
    rims: std::cell::RefCell<std::collections::HashMap<BodyId, (Arc<construct_geom::BodyMesh>, Arc<Vec<Option<usize>>>)>>,
    /// A tool chosen before anything it can use was selected, and what to click for it.
    waiting: Option<(String, String)>,
    /// A canvas handle being dragged.
    handle_drag: Option<HandleDrag>,
    /// Canvas handles as last drawn (scripted input targets "handle:KEY").
    handle_rects: std::collections::HashMap<String, egui::Rect>,
    /// The slicers installed here, once looked for.
    slicers: Option<Vec<(String, PathBuf)>>,
    /// Command search rows as last drawn (scripted input targets "row:N").
    search_rows: Vec<egui::Rect>,
    confirm: Option<Confirm>,
    /// The version history window, when open.
    pub(crate) versions: Option<crate::versions::Versions>,
    printing: Option<printing::Printing>,
    /// What is being sliced is for a printer, not for a file.
    slice_to_printer: bool,
    last_autosave: Instant,
    recovery: crate::recovery::Copies,
    /// The revision of the design in the recovery copy.
    copied: Option<u64>,
    /// The file that recovered work was open from. It is not the file of this design.
    came_from: Option<PathBuf>,
    /// Copies left by an app that did not end well, for the Home page, and the one asked about.
    left: Vec<crate::recovery::Left>,
    deleting: Option<PathBuf>,
    /// The window with the text field being typed in, as the last frame ended.
    typing_in: Option<egui::LayerId>,
    /// The title the window was given.
    titled: String,
    /// When something was last done.
    busy_at: Instant,
    export_chord: f64,
    allow_close: bool,
    viewport_size: DVec2,
    measuring: measure::MeasureUi,
    callouts: callouts::CalloutUi,
    ana: analyse::AnaUi,
    /// The named view being renamed, and what is typed.
    view_naming: Option<(String, String)>,
    /// Where a window selection drag started (screen points).
    win_start: Option<Pos2>,
    select: select::SelectUi,
    /// The sketch or construction plane under the pointer.
    over_feature: Option<FeatureId>,
    /// The part of a sketch under the pointer.
    over_part: Option<Sel>,
    over_vertex: Option<Sel>,
    /// Part of a sketch the open Align dialog would land on by a click, and where it is.
    over_land: Option<(AlignOn, Vec<DVec3>)>,
    /// How derived designs stand to their files, when that was last looked at, and at what.
    derived: Vec<(FeatureId, construct_io::Source)>,
    derived_at: Option<Instant>,
    derived_key: u64,
    /// The parameters of the derived design whose dialog is open: its copy, the copy's size,
    /// names and values.
    derived_params: Option<(String, usize, Vec<(String, String)>)>,
    /// Automation for documentation/testing: (output path, frames to wait, actions done).
    pub shot: Option<Shot>,
}

/// One step of scripted input (screenshot mode `--input FILE`). Targets are screen points
/// `[x, y]` or named places the UI records: "marker" (the timeline's history marker),
/// "cell:N" (timeline feature N, from 0), "gap:N" (the gap before timeline feature N).
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputStep {
    Move(Target),
    Down(Target),
    Up(Target),
    /// Press and release (one frame each).
    Click(Target),
    DoubleClick(Target),
    /// Right-click.
    Context(Target),
    /// Drag with the middle button from one place to another.
    Middle(Target, Target),
    /// A key by egui name, e.g. "Delete".
    Key(String),
    /// Hold modifier keys from here on: "Shift", "Ctrl", "Ctrl+Shift", or "" to let go.
    Hold(String),
    /// Typed text (into whatever has keyboard focus).
    Text(String),
    /// Ctrl+A (select all), then the text.
    Replace(String),
    /// Start a toolbar command by its key, e.g. "extrude".
    Tool(String),
    /// Turn the wheel where the pointer is, in points (negative: down a panel).
    Scroll(f32),
    /// The graphics card is lost, as when its driver starts anew.
    LoseCard,
    /// Let frames pass.
    Wait(u32),
    /// Let real time pass (milliseconds): clicks further apart than egui's double-click
    /// window (0.3 s) count separately, as a person's would.
    Pause(u64),
    /// Wait until no study is being solved (at most this many seconds).
    Solve(u64),
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(untagged)]
pub enum Target {
    At([f32; 2]),
    Named(String),
}

pub struct Shot {
    pub path: PathBuf,
    pub frames: u32,
    pub edit: Option<u32>,
    pub tool: Option<String>,
    pub make: bool,
    pub select_body: bool,
    /// A pretend pointer position (screen points) for showing hover feedback.
    pub hover: Option<egui::Pos2>,
    pub sketch_tool: Option<String>,
    pub radial: Option<egui::Pos2>,
    pub space: Option<String>,
    /// Visual style index and zebra stripes for the shot.
    pub style: Option<u8>,
    pub zebra: bool,
    /// A toolbar dropdown to show open, by its group name (e.g. INSPECT).
    pub menu: Option<String>,
    /// Analysis shading for the shot: 1 draft, 2 curvature map.
    pub analysis: Option<u8>,
    /// Start of a pretend selection window (screen points); `hover` is its other corner.
    pub window: Option<egui::Pos2>,
    /// Start an in-canvas render at this quality (Draft, Normal, ...) and wait for it.
    pub render: Option<String>,
    /// Scripted input replayed one step per frame once the design has loaded.
    pub input: Vec<InputStep>,
    pub input_ready: bool,
    pub requested: bool,
    pub image: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<egui::ColorImage>>>>,
}

const PALETTE: [[f32; 3]; 6] = [
    [0.62, 0.66, 0.72],
    [0.55, 0.68, 0.58],
    [0.72, 0.62, 0.50],
    [0.58, 0.58, 0.74],
    [0.70, 0.56, 0.62],
    [0.56, 0.70, 0.72],
];
const SEL: [f32; 3] = [1.0, 0.62, 0.15];
const HOVER: [f32; 3] = [0.95, 0.85, 0.45];

/// Where a body's triangles are among those drawn.
struct Spot {
    /// The first vertex of those without pictures, and of those with.
    plain: u32,
    pictured: u32,
    /// In the colours of a study or an analysis, which nothing is marked over.
    painted: bool,
    /// Which triangles have pictures; empty: none.
    has: Vec<bool>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, open: Option<PathBuf>) -> Self {
        if let Some(rs) = cc.wgpu_render_state.as_ref() {
            crate::gpu::init(rs);
        }
        apply_style(&cc.egui_ctx);
        let ui_cfg = crate::workspace::UiSettings::load();
        let mut app = App {
            worker: Worker::spawn(cc.egui_ctx.clone()),
            wgpu: cc.wgpu_render_state.clone(),
            watch: cc.wgpu_render_state.as_ref().map(|rs| card::Watch::over(rs, &cc.egui_ctx)).unwrap_or_default(),
            print_settings: ui_cfg.print_settings(),
            ui_cfg,
            camlib: CamLib::load(),
            home_ui: HomeUi::new(crate::home::data_dir()),
            addins: addin_dir().map(|d| construct_io::addin::scan(&d)).unwrap_or_default(),
            scripts: addin_dir().map(|d| script::scan(&d)).unwrap_or_default(),
            recovery: crate::recovery::Copies::new(crate::home::data_dir().map(|d| d.join("recovery")), std::env::temp_dir().join("construct-recovery")),
            ..App::blank()
        };
        app.ui_cfg.allowed_scripts.iter().for_each(|t| construct_script::allow(t));
        app.start_design();
        app.left = app.recovery.left();
        if let Some(p) = open {
            app.open_path(p);
            if !app.left.is_empty() {
                // only the last thing said is on show
                let note = app.doc.unknown_note().map_or(String::new(), |n| n + " ");
                app.info(format!("{note}There is unsaved work from last time: see the Home page."));
            }
        } else if !app.left.is_empty() || !app.home_ui.recent.items.is_empty() {
            app.home = true;
        }
        app
    }

    /// With an empty design and nothing of this computer: no settings read, no worker started.
    fn blank() -> App {
        App {
            doc: Document::new("Untitled"),
            hist: History::new(),
            path: None,
            saved_revision: 0,
            saved_sketch: None,
            worker: Worker::idle(),
            stopping: Default::default(),
            sent: 0,
            want: 1,
            first: 1,
            scene: None,
            scene_rev: 0,
            watch: Default::default(),
            slow: Default::default(),
            clock: Default::default(),
            started: Instant::now(),
            cam: Camera::default(),
            fitted: false,
            sel: vec![],
            hover: None,
            dialog: None,
            sketch: None,
            pick_sketch_plane: false,
            ui_cfg: Default::default(),
            customize: false,
            prefs: false,
            prefs_changed: false,
            scale_set: 1.0,
            capture: None,
            capture_pending: false,
            capture_slot: Default::default(),
            viewport_rect: egui::Rect::NOTHING,
            draw: Arc::new(DrawData::default()),
            draw_key: 0,
            top: Default::default(),
            stand: Default::default(),
            top_key: 0,
            drawn_of: None,
            spots: Default::default(),
            cam_rev: 0,
            show_grid: true,
            show_sketches: true,
            radial: None,
            last_tool: None,
            raytrace: RayTrace::default(),
            sheet: Default::default(),
            looks: Default::default(),
            decals: Default::default(),
            pictured: Default::default(),
            props: Default::default(),
            naming: None,
            isolated: None,
            active: None,
            mats: Default::default(),
            wgpu: None,
            model_extent: 100.0,
            model_box: (glam::Vec3::splat(-30.0), glam::Vec3::splat(30.0)),
            camlib: CamLib::of(None),
            confirm_bake: false,
            settling: None,
            addins: vec![],
            addin_open: None,
            scripts: vec![],
            script: Default::default(),
            profile_tris: Default::default(),
            overhang_view: false,
            overhang_deg: 45.0,
            print_settings: crate::workspace::UiSettings::default().print_settings(),
            profile_name: String::new(),
            rule_ui: Default::default(),
            parts: Default::default(),
            finder: Default::default(),
            outer: vec![],
            motion: Default::default(),
            stage: Default::default(),
            convert: None,
            mill_settings: construct_slice::cam::MillSettings::default(),
            cam_preview: None,
            mills: Default::default(),
            sim_rx: None,
            simulated: None,
            cut_kerf: 0.2,
            project_mode: false,
            sim: Default::default(),
            cube_hold: None,
            study_draft: None,
            stress_rx: None,
            buckle_rx: None,
            buckle_factors: Vec::new(),
            stress_result: None,
            stress_view: true,
            auto_orient: false,
            arrange: false,
            plate_settings: Default::default(),
            plating: None,
            plate: None,
            thermal_draft: None,
            thermal_rx: None,
            thermal_result: None,
            thermal_view: true,
            clearance: 0.0,
            interference: None,
            interference_rx: None,
            slicing: None,
            section: None,
            log: vec![(
                "Welcome to Construct. Start with Sketch or a primitive.".into(),
                false,
            )],
            show_params: false,
            configs: Default::default(),
            form: Default::default(),
            new_param: (String::new(), String::new()),
            renaming: None,
            play: None,
            tl: TimelineUi::default(),
            home: false,
            home_ui: HomeUi::new(None),
            cmd_search: None,
            script_events: Default::default(),
            script_last: egui::Pos2::ZERO,
            script_held: egui::Modifiers::NONE,
            script_resume: None,
            script_solving: false,
            row_sizes: Default::default(),
            folds: Default::default(),
            rims: Default::default(),
            waiting: None,
            handle_drag: None,
            handle_rects: Default::default(),
            slicers: None,
            search_rows: vec![],
            confirm: None,
            versions: None,
            printing: None,
            slice_to_printer: false,
            last_autosave: Instant::now(),
            recovery: crate::recovery::Copies::new(None, PathBuf::new()),
            copied: None,
            came_from: None,
            left: vec![],
            deleting: None,
            typing_in: None,
            titled: String::new(),
            busy_at: Instant::now(),
            export_chord: 0.01,
            allow_close: false,
            viewport_size: DVec2::new(800.0, 600.0),
            measuring: Default::default(),
            callouts: Default::default(),
            ana: Default::default(),
            view_naming: None,
            win_start: None,
            select: Default::default(),
            over_feature: None,
            over_part: None,
            over_vertex: None,
            over_land: None,
            derived: vec![],
            derived_at: None,
            derived_key: 0,
            derived_params: None,
            shot: None,
        }
    }

    /// A body's colour (sRGB): the one picked for it, else its material's, else the palette's.
    fn body_colour(&self, id: BodyId, index: usize) -> [f32; 3] {
        let own = self.doc
            .body_appearance
            .get(&id)
            .copied()
            .or_else(|| construct_io::body_material_look(&self.doc, id).map(|l| l.0))
            .unwrap_or(PALETTE[index % PALETTE.len()]);
        self.stage.tint(id, own)
    }

    pub(crate) fn info(&mut self, m: impl Into<String>) {
        self.log.push((m.into(), false));
    }
    pub(crate) fn error(&mut self, m: impl Into<String>) {
        self.log.push((m.into(), true));
    }

    fn dirty(&self) -> bool {
        self.hist.revision != self.saved_revision || self.sketch.as_ref().is_some_and(|se| se.sketch != *self.saved_sketch.as_ref().unwrap_or(&se.original))
    }

    /// The design as it is on screen: with what was drawn so far in the sketch being edited.
    fn doc_now(&self) -> std::borrow::Cow<'_, Document> {
        with_sketch(&self.doc, self.sketch.as_ref().map(|se| (se.fid, &se.sketch)))
    }

    fn title(&self) -> String {
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".into());
        format!(
            "{}{} — Construct",
            name,
            if self.dirty() { " •" } else { "" }
        )
    }

    fn apply(&mut self, cmd: Command) -> Option<construct_model::command::Applied> {
        self.stop_joint();
        if let (Some(se), Command::DeleteFeatures { .. }) = (&self.sketch, &cmd) {
            let mut after = self.doc.clone();
            if cmd.apply(&mut after).is_ok() && after.feature(se.fid).is_none() {
                self.error("The sketch being drawn would go too: finish or cancel it first.");
                return None;
            }
        }
        match self.hist.apply(&mut self.doc, &cmd) {
            Ok(a) => {
                if let (Command::AddFeature { .. }, Some(id)) = (&cmd, a.feature) {
                    self.made_here(id);
                }
                self.want += 1;
                self.drop_lost();
                Some(a)
            }
            Err(e) => {
                self.error(format!("{}: {e}", cmd.label()));
                None
            }
        }
    }

    /// The document as it should be shown: with the open dialog's draft applied.
    /// Moves a joint back and forth on screen; the design stays as it is. A linked joint moves
    /// with the one that drives it, so that one is played.
    fn play_joint(&mut self, id: FeatureId) {
        let mut id = id;
        while let Some(FeatureKind::Joint { link: Some(l), .. }) = self.doc.feature(id).map(|f| &f.kind) {
            id = l.joint;
        }
        let Some(FeatureKind::Joint { kind, .. }) = self.doc.feature(id).map(|f| &f.kind) else { return };
        let turns = match kind {
            JointKind::Rigid => return self.info("A rigid joint does not move."),
            JointKind::Slider => false,
            _ => true,
        };
        let Some((from, to, round)) = self.joint_range(id, turns) else { return };
        self.play = Some(JointPlay { joint: id, turns, from, to, round, since: Instant::now(), at: from });
        self.want += 1;
    }

    /// From where to where a joint can turn or slide, and whether round and round.
    fn joint_range(&self, id: FeatureId, turns: bool) -> Option<(f64, f64, bool)> {
        let (Some(s), Some(FeatureKind::Joint { moving, limits, .. })) = (&self.scene, self.doc.feature(id).map(|f| &f.kind)) else { return None };
        let dim = if turns { construct_params::Dim::ANGLE } else { construct_params::Dim::LENGTH };
        let at = |t: &str| if t.trim().is_empty() { None } else { s.params.eval_field(t, dim).ok() };
        let pair = if turns { &limits.angle } else { &limits.offset };
        // a slide with no end goes as far as the part is long
        let size = s.body(*moving).and_then(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { Some((m.bbox_max - m.bbox_min).max_element()) } else { None }).unwrap_or(50.0);
        Some(play_range([at(&pair[0]), at(&pair[1])], at(&limits.rest[if turns { 0 } else { 1 }]), if turns { std::f64::consts::TAU } else { size }, turns))
    }

    /// Whether a joint or a motion study is moving on screen.
    fn playing(&self) -> bool {
        self.play.is_some() || self.motion.runs() || self.stage.runs()
    }

    /// Lets go of what is selected of features that are no more: a new one can get the same number.
    fn drop_lost(&mut self) {
        let doc = &self.doc;
        self.sel.retain(|s| {
            let of = match s {
                Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Body(body) => body.0,
                Sel::Vertex { edge, .. } => edge.body.0,
                Sel::Feature(f) | Sel::Sketched { sketch: f, .. } => *f,
            };
            doc.feature(doc.maker(of)).is_some()
        });
    }

    fn stop_joint(&mut self) {
        if self.play.take().is_some() {
            self.want += 1;
        }
    }

    /// What is playing, over the bottom of the view, with a button to stop it.
    fn play_bar(&mut self, ctx: &egui::Context) {
        let Some(p) = &self.play else { return };
        let Some(name) = self.doc.feature(p.joint).map(|f| f.name.clone()) else { return self.stop_joint() };
        let at = if p.turns { format!("{:.1}°", p.at.to_degrees()) } else { sketcher::fmt_len(p.at) };
        let mut stop = self.dialog.is_some() || self.sketch.is_some();
        let pos = self.viewport_rect.center_bottom() - egui::vec2(0.0, 62.0);
        let mut rect = egui::Rect::NOTHING;
        egui::Area::new(egui::Id::unique("joint-play")).pivot(egui::Align2::CENTER_BOTTOM).fixed_pos(pos).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("{name} at {at}"));
                    let r = ui.button("Stop");
                    rect = r.rect;
                    stop |= r.clicked();
                });
            });
        });
        self.mark_handles(vec![("joint-stop".into(), rect)]);
        if stop || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.stop_joint();
        }
        ctx.request_repaint();
    }

    fn shown_doc(&self) -> Document {
        let mut d = self.doc.clone();
        if let Some(i) = &self.isolated {
            i.over(&mut d.hidden_bodies);
        }
        // what comes to very many triangles is made when OK is pressed, not as a preview the moment it is allowed
        let held = |dl: &Dialog| dl.kind.is_large() && dl.edit.and_then(|id| self.doc.feature(id)).is_none_or(|f| f.kind != dl.kind);
        if let Some(dl) = self.dialog.as_ref().filter(|dl| !held(dl) && self.stopping.still.as_ref() != Some(&dl.kind) && !(dl.edit.is_none() && picks_openings(dl))) {
            let cmd = match dl.edit {
                Some(id) if picks_openings(dl) => Command::SuppressFeature { id, suppressed: true },
                Some(id) => Command::EditFeature {
                    id,
                    kind: dl.kind.clone(),
                },
                None => Command::AddFeature {
                    name: Some(dl.name.clone()),
                    kind: dl.kind.clone(),
                    index: None,
                },
            };
            let _ = cmd.apply(&mut d);
        }
        if let Some(p) = &self.play
            && let Some(FeatureKind::Joint { angle, offset, .. }) = d.feature_mut(p.joint).map(|f| &mut f.kind)
        {
            if p.turns {
                *angle = format!("{:.9} deg", p.at.to_degrees());
            } else {
                *offset = format!("{:.9} mm", p.at);
            }
        }
        self.pose_motion(&mut d);
        self.pose_stage(&mut d);
        // the history marker while it is dragged or played
        if let Some(at) = self.tl.preview {
            d.rollback = (at < d.features.len()).then_some(at);
        }
        if let Some(se) = &self.sketch
            && let Some(f) = d.feature_mut(se.fid)
            && let FeatureKind::Sketch { sketch, .. } = &mut f.kind
        {
            *sketch = se.sketch.clone();
        }
        d
    }

    fn pump(&mut self) {
        while let Ok(d) = self.worker.rx.try_recv() {
            match d {
                Done::Scene { rev, scene } => {
                    if rev >= self.scene_rev.max(self.first) {
                        self.scene_rev = rev;
                        if let Some(se) = &mut self.sketch {
                            if let Some(s) = scene.sketches.get(&se.fid) {
                                se.frame = s.frame;
                                se.frame_exact = true;
                            }
                            se.model = model_snaps(&scene, &se.frame);
                        }
                        self.scene = Some(scene);
                        self.callouts_offered();
                        if !self.fitted {
                            self.fit();
                        }
                        // (whatever changes the dialog or the marker asks anew)
                        self.stopping.stray = rev != self.want || self.dialog.is_some() || self.tl.preview.is_some();
                        if rev == self.want {
                            self.all_shown();
                        }
                    }
                }
                Done::Stopped { rev } => self.work_stopped(rev),
                Done::Sheet { face, result } => self.sheet_checked(face, result),
                Done::Milling { number, result } => self.mills_given(number, result),
                Done::Settled { rev, result } => self.settled(rev, result),
                Done::Measured { number, result } => self.measured(number, result),
                Done::Analysed { number, result } => self.analysed(number, result),
                Done::Message(Ok(m)) => self.info(m),
                Done::Message(Err(m)) => self.error(m),
            }
        }
        if self.sent == self.want && self.scene_rev == self.want {
            self.motion_on();
            if self.dialog.is_none() && self.sketch.is_none() && !self.playing() {
                self.take_in();
                self.settle();
            }
        }
        // the next place of a playing joint, once the last one is on screen
        if self.sent == self.want && self.scene_rev == self.want
            && let Some(p) = &mut self.play
        {
            p.at = play_at(p.from, p.to, p.round, p.since.elapsed().as_secs_f64());
            self.want += 1;
        }
        if self.sent != self.want {
            self.sent = self.want;
            self.worker.send(Job::Recompute {
                rev: self.want,
                doc: Box::new(self.shown_doc()),
            });
        }
    }

    fn fit(&mut self) {
        let Some(s) = &self.scene else { return };
        let (mut mn, mut mx) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
        for b in s.bodies.iter().filter(|b| b.visible) {
            for p in &b.mesh.positions {
                let v = DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64);
                mn = mn.min(v);
                mx = mx.max(v);
            }
        }
        if mn.is_finite() {
            self.cam.fit_in(mn, mx, self.viewport_size);
            self.fitted = true;
        } else {
            self.cam.fit_in(DVec3::splat(-50.0), DVec3::splat(50.0), self.viewport_size);
        }
    }

    // ---- files ------------------------------------------------------------------------------

    fn guard(&mut self, then: impl FnOnce(&mut App) + 'static) {
        if self.dirty() {
            self.confirm = Some(Confirm::Discard(Box::new(then)));
        } else {
            then(self);
        }
    }

    /// Another design. All there is of the one before goes, by starting from a blank app: only what
    /// is named here outlasts a design, so that nothing has to be remembered to be forgotten.
    fn reset_doc(&mut self, doc: Document, path: Option<PathBuf>) {
        self.recovery.forget();
        // of no use to anyone any more
        self.worker.stop(self.sent);
        let old = std::mem::replace(self, App::blank());
        // drawing a sketch turned this on
        let cam = Camera { ortho: old.cam.ortho && old.sketch.is_none(), ..old.cam };
        let raytrace = RayTrace { session: None, ..old.raytrace };
        let (want, first) = (old.want + 1, old.want + 1);
        *self = App {
            doc,
            path,
            want,
            first,
            cam,
            raytrace,
            // the program's own, its settings and its windows
            worker: old.worker, sent: old.sent, scene_rev: old.scene_rev, wgpu: old.wgpu, watch: old.watch, recovery: old.recovery, shot: old.shot, log: old.log,
            ui_cfg: old.ui_cfg, customize: old.customize, prefs: old.prefs, prefs_changed: old.prefs_changed, scale_set: old.scale_set,
            show_params: old.show_params, home: old.home, home_ui: old.home_ui, left: old.left, deleting: old.deleting, confirm: old.confirm,
            allow_close: old.allow_close, last_autosave: old.last_autosave, titled: old.titled, busy_at: old.busy_at, last_tool: old.last_tool,
            addins: old.addins, scripts: old.scripts, script: old.script.without_run(), camlib: old.camlib, slicers: old.slicers, viewport_rect: old.viewport_rect, viewport_size: old.viewport_size,
            cube_hold: old.cube_hold, show_grid: old.show_grid, show_sketches: old.show_sketches, overhang_view: old.overhang_view,
            overhang_deg: old.overhang_deg, print_settings: old.print_settings, profile_name: old.profile_name, mill_settings: old.mill_settings,
            cut_kerf: old.cut_kerf, auto_orient: old.auto_orient, arrange: old.arrange, plate_settings: old.plate_settings, clearance: old.clearance,
            export_chord: old.export_chord, stress_view: old.stress_view, thermal_view: old.thermal_view, script_events: old.script_events,
            script_last: old.script_last, script_held: old.script_held, script_resume: old.script_resume, script_solving: old.script_solving,
            ..App::blank()
        };
        // which windows and tabs are open, and numbers that tell a late answer from a new one
        (self.rule_ui.open, self.parts.open, self.motion.open, self.sim.tab) = (old.rule_ui.open, old.parts.open, old.motion.open, old.sim.tab);
        (self.measuring.number, self.ana.number) = (old.measuring.number, old.ana.number);
    }

    fn open_path(&mut self, p: PathBuf) {
        match construct_io::load(&p) {
            Ok(d) => {
                self.info(format!("Opened {}", p.display()));
                self.home_ui.used(&p, &d.meta.name);
                let note = d.unknown_note();
                self.reset_doc(d, Some(p));
                if let Some(n) = note {
                    self.info(n);
                }
                self.home = false;
            }
            Err(e) => self.error(format!("Could not open {}: {e}", p.display())),
        }
    }

    /// The file the design is saved in.
    pub(crate) fn file(&self) -> Option<PathBuf> {
        self.path.clone()
    }

    /// Where a window's buttons are, for scripted input.
    pub(crate) fn mark_handles(&mut self, marks: Vec<(String, egui::Rect)>) {
        self.handle_rects.extend(marks);
    }

    /// Puts an earlier version on screen as an unsaved change of the same file.
    pub(crate) fn open_version(&mut self, id: u32, d: Document) {
        self.guard(move |a| {
            let p = a.path.clone();
            a.reset_doc(d, p);
            a.saved_revision = u64::MAX;
            a.info(format!("Version {id} is on screen. Save to make it the newest version."));
        });
    }

    /// Starts the untouched first design over in the chosen unit.
    pub fn start_design(&mut self) {
        if self.path.is_none() && self.doc.features.is_empty() {
            self.doc = self.ui_cfg.new_design();
        }
    }

    fn save_to(&mut self, p: PathBuf) -> bool {
        // a design saved over another one does not take on its versions
        let same = self.path.as_ref().or(self.came_from.as_ref()).is_some_and(|o| crate::home::same_file(o, &p));
        let doc = self.doc_now();
        let saved = if same || !p.exists() { construct_io::save(&doc, &p) } else { construct_io::save_fresh(&doc, &p) };
        match saved {
            Ok(_) => {
                self.saved_revision = self.hist.revision;
                self.saved_sketch = self.sketch.as_ref().map(|se| se.sketch.clone());
                self.info(format!("Saved {}", p.display()));
                self.home_ui.used(&p, &self.doc.meta.name);
                // a fresh thumbnail of what was saved, drawn in the background
                if let Some(sc) = &self.scene
                    && let Ok(setup) = construct_io::render_setup(sc, &self.doc, "iso")
                {
                    self.home_ui.thumb_from_meshes(&p, setup);
                }
                (self.path, self.came_from) = (Some(p), None);
                if self.versions.is_some() {
                    self.open_versions();
                }
                true
            }
            Err(e) => {
                self.error(format!("Save failed, nothing was overwritten: {e}"));
                false
            }
        }
    }

    /// Where a design without a file would go: recovered work beside the file it came from.
    fn save_place(&self) -> (Option<PathBuf>, String) {
        let from = self.came_from.as_deref();
        let name = from.and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
        (from.and_then(Path::parent).map(Path::to_path_buf), name.unwrap_or_else(|| format!("{}.construct", self.doc.meta.name)))
    }

    fn save(&mut self, as_new: bool) {
        let target = if as_new || self.path.is_none() {
            let (folder, name) = self.save_place();
            let mut f = rfd::FileDialog::new().add_filter("Construct document", &["construct"]).set_file_name(name);
            if let Some(d) = folder {
                f = f.set_directory(d);
            }
            f.save_file()
        } else {
            self.path.clone()
        };
        if let Some(mut p) = target {
            if p.extension().is_none() {
                p.set_extension("construct");
            }
            self.save_to(p);
        }
    }

    fn autosave(&mut self) {
        if !self.dirty() {
            self.recovery.forget();
            self.copied = None;
            return;
        }
        let due = self.last_autosave.elapsed().as_secs() >= 60 * self.ui_cfg.recovery_minutes.max(1) as u64;
        // a replay is nobody's work
        if !due || self.shot.is_some() || self.allow_close {
            return;
        }
        self.last_autosave = Instant::now();
        let now = self.sketch.is_none().then_some(self.hist.revision);
        if now.is_some() && now == self.copied {
            return;
        }
        match self.recovery.write(&with_sketch(&self.doc, self.sketch.as_ref().map(|se| (se.fid, &se.sketch))), self.path.as_deref().or(self.came_from.as_deref())) {
            Ok(()) => self.copied = now,
            Err(e) => self.error(format!("No recovery copy could be written: {e}")),
        }
    }

    /// Goes on with work that was left unsaved.
    fn recover(&mut self, i: usize) {
        let l = self.left.remove(i);
        match construct_io::load(&l.at) {
            Ok(d) => {
                let note = d.unknown_note();
                self.reset_doc(d, None);
                self.saved_revision = u64::MAX;
                self.came_from = l.of.clone();
                self.info(match &l.of {
                    Some(p) => format!("This is what was not saved of {}. That file is as it was: save to keep this.", p.display()),
                    None => "This is what was not saved. Save to keep it.".into(),
                });
                if let Some(n) = note {
                    self.info(n);
                }
                self.left.extend(self.recovery.take_over(l));
                self.home = false;
            }
            Err(e) => {
                self.error(format!("Could not open {}: {e}", l.at.display()));
                self.left.insert(i, l);
            }
        }
    }

    /// The Home page's list of work that was left unsaved.
    fn left_ui(&mut self, ui: &mut egui::Ui) {
        if self.left.is_empty() {
            return;
        }
        let (mut open, mut delete, mut marks) = (None, None, vec![]);
        ui.label(RichText::new("Work that was not saved").size(15.0).color(Color32::from_rgb(255, 200, 90)));
        for (i, l) in self.left.iter().enumerate() {
            ui.horizontal(|ui| {
                let b = ui.add_enabled(l.name.is_ok(), egui::Button::new("Open"));
                marks.push((format!("left-open{i}"), b.rect));
                if b.clicked() {
                    open = Some(i);
                }
                let sure = self.deleting.as_ref() == Some(&l.at);
                let b = ui.button(if sure { "Delete for good" } else { "Delete" });
                marks.push((format!("left-delete{i}"), b.rect));
                if b.clicked() && sure {
                    delete = Some(i);
                } else if b.clicked() {
                    self.deleting = Some(l.at.clone());
                }
                match &l.name {
                    Ok(n) => ui.label(n),
                    Err(e) => ui.colored_label(Color32::from_rgb(255, 110, 100), e),
                };
                ui.label(RichText::new(crate::home::when(l.time)).weak());
                if let Some(p) = &l.of {
                    ui.label(RichText::new(p.display().to_string()).weak());
                }
            });
        }
        ui.add_space(12.0);
        self.mark_handles(marks);
        if let Some(i) = delete {
            crate::recovery::Copies::delete(self.left.remove(i));
        }
        if let Some(i) = open {
            self.guard(move |a| a.recover(i));
        }
    }

    fn import(&mut self) {
        let Some(p) = rfd::FileDialog::new()
            .add_filter("STEP, IGES, STL, OBJ, 3MF", &["step", "stp", "iges", "igs", "stl", "obj", "3mf"])
            .pick_file()
        else {
            return;
        };
        self.import_file(&p);
    }

    fn import_file(&mut self, p: &std::path::Path) {
        match construct_io::import_commands_into(&self.doc, p) {
            Ok(cmds) => match self.hist.apply_all(&mut self.doc, "Import", &cmds) {
                Ok(_) => {
                    self.callouts.awaits = self.doc.features.last().map(|f| f.id);
                    self.want += 1;
                    self.fitted = false;
                    self.info(format!("Imported {}", p.display()));
                }
                Err(e) => self.error(e.to_string()),
            },
            Err(e) => self.error(e),
        }
    }

    fn export(&mut self, fmt: ExportFormat) {
        let (name, exts): (&str, &[&str]) = match fmt {
            ExportFormat::StlBinary | ExportFormat::StlAscii => ("STL", &["stl"]),
            ExportFormat::Obj => ("OBJ", &["obj"]),
            ExportFormat::ThreeMf => ("3MF", &["3mf"]),
            ExportFormat::Step => ("STEP", &["step", "stp"]),
            ExportFormat::Iges => ("IGES", &["igs", "iges"]),
        };
        let Some(p) = rfd::FileDialog::new()
            .add_filter(name, exts)
            .set_file_name(format!("{}.{}", self.doc.meta.name, exts[0]))
            .save_file()
        else {
            return;
        };
        self.info(format!("Exporting {}…", p.display()));
        self.worker.send(Job::Export {
            doc: Box::new(self.doc.clone()),
            path: p,
            format: fmt,
            chord: self.export_chord,
            open_with: None,
        });
        self.want += 1; // the worker resets its session after export
    }

    /// The visible solids as a 3MF, opened in the chosen slicer.
    fn send_to_slicer(&mut self, program: PathBuf) {
        match crate::slicer::print_file(&self.doc.meta.name) {
            Err(e) => self.error(e),
            Ok(path) => {
                self.info(format!("Sending to {}…", program.file_stem().unwrap_or_default().to_string_lossy()));
                self.worker.send(Job::Export { doc: Box::new(self.doc.clone()), path, format: ExportFormat::ThreeMf, chord: self.export_chord, open_with: Some(program) });
                self.want += 1;
            }
        }
    }

    /// The button that sends the print to a slicer, and the choice of which.
    fn slicer_ui(&mut self, ui: &mut egui::Ui) {
        // looked for once: it reads folders
        if self.slicers.is_none() {
            let mut found = crate::slicer::installed();
            if let Some(p) = std::env::var_os("CONSTRUCT_SLICER").map(PathBuf::from) {
                found.insert(0, (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p));
            }
            self.slicers = Some(found);
        }
        let found = self.slicers.clone().unwrap_or_default();
        let chosen = self.ui_cfg.slicer.clone().filter(|p| p.is_file()).map(|p| (found.iter().find(|f| f.1 == p).map(|f| f.0.clone()).unwrap_or_else(|| p.file_stem().unwrap_or_default().to_string_lossy().into_owned()), p));
        let now = chosen.or_else(|| found.first().cloned());
        let any = self.scene.as_ref().is_some_and(|s| s.bodies.iter().any(|b| b.visible));
        ui.horizontal(|ui| {
            if let Some((name, program)) = &now {
                let r = ui.add_enabled(any, egui::Button::new(format!("Send to {name}"))).on_hover_text(format!("Exports the visible bodies as 3MF and opens them in {}", program.display()));
                self.handle_rects.insert("slicer-send".into(), r.rect);
                if r.clicked() {
                    self.send_to_slicer(program.clone());
                }
            } else {
                ui.label("No slicer found.");
            }
            ui.menu_button(if now.is_some() { "Change" } else { "Choose…" }, |ui| {
                let mut pick = None;
                for (name, program) in &found {
                    if ui.button(name).on_hover_text(program.display().to_string()).clicked() {
                        pick = Some(program.clone());
                    }
                }
                if ui.button("Other program…").clicked() {
                    let mut f = rfd::FileDialog::new().set_title("The slicer's program");
                    if cfg!(windows) {
                        f = f.add_filter("Program", &["exe"]);
                    }
                    pick = f.pick_file();
                    ui.close();
                }
                if pick.is_some() {
                    self.ui_cfg.slicer = pick;
                    self.save_ui();
                    ui.close();
                }
            });
        });
    }

    // ---- tools ------------------------------------------------------------------------------

    /// The selected sketch, or that of a selected part; else the newest.
    fn last_sketch(&self) -> Option<FeatureId> {
        self.sel_sketch().or_else(|| self.newest_sketch())
    }

    fn newest_sketch(&self) -> Option<FeatureId> {
        self.doc
            .active()
            .iter()
            .rev()
            .find(|f| matches!(f.kind, FeatureKind::Sketch { .. }))
            .map(|f| f.id)
    }

    fn sel_edges(&self) -> Vec<EdgeRef> {
        self.sel
            .iter()
            .filter_map(|s| {
                if let Sel::Edge { body, name, hint } = s {
                    Some(EdgeRef {
                        body: *body,
                        name: name.clone(),
                        hint: Some(*hint),
                    })
                } else {
                    None
                }
            })
            .collect()
    }
    fn sel_faces(&self) -> Vec<FaceRef> {
        self.sel
            .iter()
            .filter_map(|s| {
                if let Sel::Face { body, name, hint } = s {
                    Some(FaceRef {
                        body: *body,
                        name: name.clone(),
                        hint: Some(*hint),
                    })
                } else {
                    None
                }
            })
            .collect()
    }
    fn sel_bodies(&self) -> Vec<BodyId> {
        let mut v: Vec<BodyId> = Vec::new();
        for s in &self.sel {
            let b = match s {
                Sel::Body(b) => *b,
                Sel::Face { body, .. } | Sel::Edge { body, .. } => *body,
                Sel::Vertex { edge, .. } => edge.body,
                _ => continue,
            };
            if !v.contains(&b) {
                v.push(b);
            }
        }
        v
    }

    /// A selected sketch, or that of a selected part.
    fn sel_sketch(&self) -> Option<FeatureId> {
        self.sel.iter().find_map(|s| match s {
            Sel::Feature(f) | Sel::Sketched { sketch: f, .. } if matches!(self.doc.feature(*f).map(|x| &x.kind), Some(FeatureKind::Sketch { .. })) => Some(*f),
            _ => None,
        })
    }

    /// The newest sketch no other feature uses yet.
    fn fresh_sketch(&self) -> Option<FeatureId> {
        let used: std::collections::BTreeSet<FeatureId> = self.doc.active().iter().flat_map(|f| f.kind.depends_on()).collect();
        self.doc.active().iter().rev().find(|f| matches!(f.kind, FeatureKind::Sketch { .. }) && !used.contains(&f.id)).map(|f| f.id)
    }

    /// The sketch a Hole would use: the selected one, else the newest unused one, if it has
    /// points that can be hole centres (points that are not part of a curve).
    fn hole_sketch(&self) -> Option<FeatureId> {
        self.sel_sketch().or_else(|| self.fresh_sketch()).filter(|id| match self.doc.feature(*id).map(|f| &f.kind) {
            Some(FeatureKind::Sketch { sketch, .. }) => {
                let used: std::collections::BTreeSet<u32> = sketch.curves.iter().flat_map(|c| construct_sketch::curve_points(&c.geom)).collect();
                !self.sel_points(*id).is_empty() || sketch.points.iter().any(|p| !used.contains(&p.id))
            }
            _ => false,
        })
    }

    /// True when every triangle of the face looks the way it was clicked (a flat face).
    fn face_is_flat(&self, f: &FaceRef) -> bool {
        let Some(sc) = &self.scene else { return false };
        sc.bodies.iter().find(|b| b.id == f.body).is_some_and(|b| b.face_names.iter().position(|n| *n == f.name).is_some_and(|i| mesh_face_is_flat(&b.mesh, i as u32)))
    }

    /// The selected edges, and every edge round the selected faces.
    fn sel_edges_and_outlines(&self) -> Vec<EdgeRef> {
        let mut v = self.sel_edges();
        if let Some(sc) = &self.scene {
            for f in self.sel_faces() {
                for e in face_outline(sc, f.body, &f.name) {
                    if !v.iter().any(|x| x.body == e.body && x.name == e.name) {
                        v.push(e);
                    }
                }
            }
        }
        v
    }

    /// The same with what runs on from each edge, where that is wanted.
    fn sel_edges_chained(&self) -> Vec<EdgeRef> {
        let v = self.sel_edges_and_outlines();
        match &self.scene {
            Some(sc) if self.ui_cfg.tangent_chain => chain::all_of(sc, v),
            _ => v,
        }
    }

    /// The tool was chosen before anything it can use: hold it until something is clicked.
    /// What a click on a face means to a tool that takes a surface: the whole of a surface body,
    /// or that face of a solid.
    fn surface_of(&self, f: FaceRef) -> SplitTool {
        match self.scene.as_ref().and_then(|s| s.body(f.body)) {
            Some(b) if matches!(b.kind, SceneBodyKind::Sheet { .. }) => SplitTool::Body(f.body),
            _ => SplitTool::Face(f),
        }
    }

    fn wait_for(&mut self, tool: &str, what: &str) {
        self.sel.clear();
        self.waiting = Some((tool.to_string(), format!("Click {what}")));
        self.info(format!("Click {what}."));
    }

    /// Starts the held tool once something is selected.
    fn feed_waiting(&mut self) {
        if self.dialog.is_some() || self.sketch.is_some() {
            self.waiting = None;
        } else if !self.sel.is_empty()
            && let Some((t, what)) = self.waiting.take()
        {
            // the request has been answered
            if self.log.last().is_some_and(|l| l.0.trim_end_matches('.') == what) {
                self.log.pop();
            }
            self.start_tool(&t);
        }
    }

    /// A hole where a flat face was clicked: a sketch on the face holding the centre point, then
    /// the Hole dialog (cancelling it takes the sketch away again).
    fn hole_on_face(&mut self, f: FaceRef) {
        let body = f.body;
        if let Some(place) = self.hole_beside(&f) {
            let field = if matches!(place.at, HoleAt::Over(_)) { Field::Tools } else { Field::Edges };
            return self.open_dialog(Self::first_hole(FeatureId(0), Some(place), vec![body]), field);
        }
        if let Some(sk) = self.point_on_face(f) {
            self.open_dialog(Self::first_hole(sk, None, vec![body]), Field::Targets);
            if let Some(d) = &mut self.dialog {
                d.made_sketch = Some(self.hist.revision);
            }
        }
    }

    /// A boss where a flat face was clicked, as with a hole.
    fn boss_on_face(&mut self, f: FaceRef) {
        let body = f.body;
        if let Some(sk) = self.point_on_face(f) {
            self.open_dialog(FeatureKind::Boss { sketch: sk, points: vec![], body, shape: first_boss(), flip: false }, Field::Body);
            if let Some(d) = &mut self.dialog {
                d.made_sketch = Some(self.hist.revision);
            }
        }
    }

    /// Whether the last thing done is what was made for this dialog.
    fn made_last(&self, d: &Dialog) -> bool {
        d.made_sketch == Some(self.hist.revision)
    }

    /// Takes back what was made for a dialog. Whether that could be done.
    fn unmake(&mut self, d: &Dialog) -> bool {
        let last = self.made_last(d);
        if last {
            self.undo();
        } else if d.made_sketch.is_some() {
            self.info("Something else was changed meanwhile, so what was made for this stays in the timeline.");
        }
        last
    }

    /// A new sketch on a flat face with a point where it was clicked.
    fn point_on_face(&mut self, f: FaceRef) -> Option<FeatureId> {
        self.point_on_face_at(f, None)
    }

    /// The same, at a place in the timeline.
    fn point_on_face_at(&mut self, f: FaceRef, index: Option<usize>) -> Option<FeatureId> {
        let h = f.hint?;
        let q = construct_model::engine::face_frame(h.point, h.dir).to_local(h.point);
        let mut sketch = Sketch2d::default();
        sketch.add_point(snap_length(q.x), snap_length(q.y));
        self.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Face(f), sketch, projected: vec![] }, index }).and_then(|a| a.feature)
    }

    fn open_dialog(&mut self, mut kind: FeatureKind, field: Field) {
        if self.sketch.is_some() {
            self.error("Finish the sketch first.");
            return;
        }
        self.use_parts(&mut kind);
        kind = self.at_home(kind);
        let name = self.doc.next_name(kind.type_name());
        self.dialog = Some(Dialog {
            edit: None,
            name,
            kind,
            field,
            made_sketch: None,
            many: None,
        });
        self.want += 1;
    }

    fn start_tool(&mut self, t: &str) {
        let z3 = || ["0".to_string(), "0".to_string(), "0".to_string()];
        self.waiting = None;
        // a selected flat face: shapes are built on it, where it was clicked
        let flat = self.sel_faces().into_iter().find(|f| self.face_is_flat(f));
        // or a selected construction plane
        let on = flat.clone().map(PlaneRef::Face).or_else(|| self.sel_plane()).unwrap_or(PlaneRef::Origin(OriginPlane::XY));
        let on_op = if flat.is_some() { BodyOp::Join } else { BodyOp::NewBody };
        let on_at = flat.as_ref().map(clicked_place).unwrap_or_else(z3);
        let on_bodies: Vec<BodyId> = flat.iter().map(|f| f.body).collect();
        match t {
            "form" => self.new_form(on, on_op, on_bodies),
            "sketch" => {
                if self.sketch.is_some() {
                    return;
                }
                if let Some(f) = flat
                    && let Some(h) = f.hint
                {
                    let fr = construct_model::engine::face_frame(h.point, h.dir);
                    self.sel.clear();
                    self.begin_sketch(PlaneRef::Face(f), fr);
                    return;
                }
                if let Some(p) = self.sel_plane()
                    && let Some(fr) = self.frame_of(&p)
                {
                    self.sel.clear();
                    self.begin_sketch(p, fr);
                    return;
                }
                self.pick_sketch_plane = true;
                self.info("Pick a plane: click a planar face or a construction plane, or choose one in the browser (left).");
            }
            "extrude" | "revolve" => {
                // the selected faces or sketch; else a sketch nothing uses yet; else ask
                let drawn = self.sketches_with(|p| matches!(p, Part::Profile(_)));
                let faces = if drawn.is_empty() { self.sel_faces() } else { vec![] };
                let sketch = if let Some(s) = drawn.first() { *s } else if faces.is_empty() { self.sel_sketch().or_else(|| self.fresh_sketch()).unwrap_or(FeatureId(0)) } else { FeatureId(0) };
                let op = if faces.is_empty() { BodyOp::NewBody } else { BodyOp::Join };
                let kind = if t == "extrude" {
                    FeatureKind::Extrude { sketch, profiles: vec![], extent: Extent::Distance("10 mm".into()), op, targets: vec![], taper: String::new(), faces, wall: None }
                } else {
                    FeatureKind::Revolve { sketch, profiles: vec![], axis: AxisRef::Origin(OriginAxis::Z), angle: "360 deg".into(), op, targets: vec![], faces }
                };
                self.open_dialog(kind, Field::Profiles);
            }
            key @ ("surf_box" | "surf_cylinder" | "surf_sphere" | "surf_cone" | "surf_torus") => {
                let mm = |s: &str| format!("{s} mm");
                let kind = match key {
                    "surf_box" => PrimitiveKind::Box { x: mm("20"), y: mm("20"), z: mm("20") },
                    "surf_cylinder" => PrimitiveKind::Cylinder { radius: mm("10"), height: mm("20") },
                    "surf_sphere" => PrimitiveKind::Sphere { radius: mm("10") },
                    "surf_cone" => PrimitiveKind::Cone { r1: mm("10"), r2: mm("4"), height: mm("20") },
                    _ => PrimitiveKind::Torus { major: mm("20"), minor: mm("5") },
                };
                self.open_dialog(FeatureKind::SurfacePrimitive { kind, plane: on.clone(), origin: on_at.clone() }, Field::PlaneFace)
            }
            "box" => self.open_dialog(
                FeatureKind::Primitive {
                    kind: PrimitiveKind::Box {
                        x: "20 mm".into(),
                        y: "20 mm".into(),
                        z: "20 mm".into(),
                    },
                    plane: on.clone(),
                    origin: on_at.clone(),
                    op: on_op,
                    targets: on_bodies.clone(),
                },
                Field::PlaneFace,
            ),
            "cylinder" => self.open_dialog(
                FeatureKind::Primitive {
                    kind: PrimitiveKind::Cylinder {
                        radius: "10 mm".into(),
                        height: "20 mm".into(),
                    },
                    plane: on.clone(),
                    origin: on_at.clone(),
                    op: on_op,
                    targets: on_bodies.clone(),
                },
                Field::PlaneFace,
            ),
            "sphere" => self.open_dialog(
                FeatureKind::Primitive {
                    kind: PrimitiveKind::Sphere {
                        radius: "10 mm".into(),
                    },
                    plane: on.clone(),
                    origin: on_at.clone(),
                    op: on_op,
                    targets: on_bodies.clone(),
                },
                Field::PlaneFace,
            ),
            "cone" => self.open_dialog(
                FeatureKind::Primitive {
                    kind: PrimitiveKind::Cone {
                        r1: "10 mm".into(),
                        r2: "4 mm".into(),
                        height: "20 mm".into(),
                    },
                    plane: on.clone(),
                    origin: on_at.clone(),
                    op: on_op,
                    targets: on_bodies.clone(),
                },
                Field::PlaneFace,
            ),
            "torus" => self.open_dialog(
                FeatureKind::Primitive {
                    kind: PrimitiveKind::Torus {
                        major: "20 mm".into(),
                        minor: "5 mm".into(),
                    },
                    plane: on.clone(),
                    origin: on_at.clone(),
                    op: on_op,
                    targets: on_bodies.clone(),
                },
                Field::PlaneFace,
            ),
            "fillet" => self.open_dialog(
                FeatureKind::Fillet {
                    edges: self.sel_edges_chained(),
                    radius: "2 mm".into(),
                    radius_end: String::new(), how: Default::default()
                },
                Field::Edges,
            ),
            "chamfer" => self.open_dialog(
                FeatureKind::Chamfer {
                    edges: self.sel_edges_chained(),
                    distance: "1 mm".into(),
                    kind: ChamferType::Equal,
                    second: String::new(),
                    flip: false,
                },
                Field::Edges,
            ),
            "shell" => {
                let faces = self.sel_faces();
                let body = faces
                    .first()
                    .map(|f| f.body)
                    .or_else(|| self.sel_bodies().first().copied());
                match body {
                    Some(b) => self.open_dialog(
                        FeatureKind::Shell {
                            body: b,
                            open_faces: faces,
                            thickness: "1 mm".into(),
                        },
                        Field::OpenFaces,
                    ),
                    None => self.wait_for(t, "the face to remove"),
                }
            }
            "bfill" => self.open_dialog(
                FeatureKind::BoundaryFill { tools: self.sel_bodies(), planes: vec![], cells: vec![], op: BodyOp::NewBody, targets: vec![], remove_tools: false },
                Field::Tools,
            ),
            "combine" => {
                let b = self.sel_bodies();
                match b.first() {
                    Some(t) => self.open_dialog(
                        FeatureKind::Combine {
                            target: *t,
                            tools: b[1..].to_vec(),
                            op: BodyOp::Join,
                            keep_tools: false,
                        },
                        Field::Tools,
                    ),
                    None => self.wait_for(t, "the target body"),
                }
            }
            "align" => {
                let mut picked: Vec<AlignOn> = self.sel.iter().cloned().filter_map(|s| align_pick(Some(s), self.scene.as_deref())).collect();
                // a sketch among them is only something to land on
                let sketch = |f: &FeatureId| matches!(self.doc.feature(*f).map(|f| &f.kind), Some(FeatureKind::Sketch { .. }));
                picked.extend(self.sel.iter().filter_map(|s| match s {
                    Sel::Feature(f) if sketch(f) => Some(AlignOn::Sketch { sketch: *f, point: None }),
                    _ => None,
                }));
                let none = || AlignOn::Face(FaceRef { body: BodyId(FeatureId(0), 0), name: String::new(), hint: None });
                let from = if picked.first().is_some_and(|p| p.body().is_some()) { picked.remove(0) } else { none() };
                let to = picked.into_iter().next().unwrap_or_else(none);
                let field = if from.name().is_empty() { Field::Face } else { Field::ToFace };
                self.open_dialog(FeatureKind::Align { body: from.body().unwrap_or(BodyId(FeatureId(0), 0)), with: vec![], from, to, flush: false, slide: false, offset: "0 mm".into(), angle: "0 deg".into() }, field);
            }
            "move" => self.open_dialog(
                FeatureKind::Move {
                    bodies: self.sel_bodies(),
                    translate: z3(),
                    axis: OriginAxis::Z,
                    angle: "0 deg".into(),
                },
                Field::Bodies,
            ),
            "mirror" => self.open_dialog(
                FeatureKind::Mirror {
                    bodies: self.sel_bodies(),
                    plane: PlaneRef::Origin(OriginPlane::YZ),
                    join: false,
                    gap: String::new(),
                },
                if self.sel_bodies().is_empty() { Field::Bodies } else { Field::PlaneFace },
            ),
            "pattern" => self.open_dialog(
                FeatureKind::Pattern {
                    bodies: self.sel_bodies(),
                    kind: PatternKind::Linear {
                        axis: AxisRef::Origin(OriginAxis::X),
                        count: "3".into(),
                        spacing: "30 mm".into(),
                        second: None,
                        spread: Default::default(),
                    },
                    join: false,
                    skip: vec![],
                },
                Field::Bodies,
            ),
            "circpattern" => self.open_dialog(
                FeatureKind::Pattern {
                    bodies: self.sel_bodies(),
                    kind: PatternKind::Circular { axis: AxisRef::Origin(OriginAxis::Z), count: "6".into(), angle: "360 deg".into(), both: false },
                    join: false,
                    skip: vec![],
                },
                Field::Bodies,
            ),
            "pathpattern" => match self.last_sketch() {
                Some(sk) => self.open_dialog(
                    FeatureKind::Pattern {
                        bodies: self.sel_bodies(),
                        kind: PatternKind::Path { path: PathRef { sketch: sk, curves: vec![] }, count: "5".into(), distance: String::new(), orient: true, run: Default::default() },
                        join: false,
                        skip: vec![],
                    },
                    Field::Bodies,
                ),
                None => self.error("Pattern on Path needs a sketch with the path (lines, arcs or a spline)."),
            },
            "planepattern" => {
                // the selected one, else the last made
                let sel = self.sel.iter().find_map(|s| if let Sel::Feature(f) = s { self.doc.feature(*f) } else { None }).filter(|f| is_construction(f));
                match sel.or_else(|| self.doc.active().iter().rev().find(|f| is_construction(f))).map(|f| f.id) {
                    Some(of) => {
                        // planes one above the other, axes side by side
                        let s = self.scene.as_ref();
                        let n = s.and_then(|s| s.planes.get(&of).map(|f| f.z().abs()).or_else(|| s.axes.get(&of).map(|a| DVec3::ONE - a.1.abs()))).unwrap_or(DVec3::X);
                        let way = if n.x >= n.y.max(n.z) - 1e-9 { OriginAxis::X } else if n.y >= n.z { OriginAxis::Y } else { OriginAxis::Z };
                        self.open_dialog(
                        FeatureKind::ConstructionPattern { of, kind: PatternKind::Linear { axis: AxisRef::Origin(way), count: "3".into(), spacing: "20 mm".into(), second: None, spread: Default::default() }, skip: vec![] },
                        Field::None,
                        )
                    }
                    None => self.error("Make a construction plane or axis first, to repeat it."),
                }
            }
            "plane" => self.open_dialog(
                FeatureKind::ConstructionPlane {
                    base: on,
                    offset: "10 mm".into(),
                },
                Field::PlaneFace,
            ),
            "geopattern" => match flat {
                Some(face) => self.open_dialog(Self::first_graded(face), Field::Face),
                None => self.wait_for(t, "the flat face to lay the pattern out on"),
            },
            "lip" => match flat {
                Some(face) => {
                    let mate = self.sel_bodies().into_iter().find(|b| *b != face.body);
                    self.open_dialog(FeatureKind::Lip { face, outside: false, groove: false, width: "1 mm".into(), height: "2 mm".into(), gap: "0.1 mm".into(), mate }, Field::Face)
                }
                None => self.wait_for(t, "the flat rim that gets the lip"),
            },
            "boss" if flat.is_some() => self.boss_on_face(flat.unwrap()),
            "snap" if flat.is_some() => {
                let f = flat.unwrap();
                let body = f.body;
                if let Some(sk) = self.point_on_face(f) {
                    self.open_dialog(FeatureKind::Snap { sketch: sk, points: vec![], body, shape: first_snap(), flip: false, mate: None }, Field::Tools);
                    if let Some(d) = &mut self.dialog {
                        d.made_sketch = Some(self.hist.revision);
                    }
                }
            }
            "snap" => match (self.hole_sketch(), self.sel_bodies().first().copied()) {
                (Some(sk), Some(body)) => self.open_dialog(FeatureKind::Snap { sketch: sk, points: vec![], body, shape: first_snap(), flip: false, mate: None }, Field::Tools),
                _ => self.wait_for(t, "a flat face where the hook stands (or select a body after sketching points on it)"),
            },
            "boss" => match (self.hole_sketch(), self.sel_bodies().first().copied().or_else(|| self.scene.as_ref().and_then(|s| s.bodies.first().map(|b| b.id)))) {
                (Some(sk), Some(body)) => self.open_dialog(FeatureKind::Boss { sketch: sk, points: vec![], body, shape: first_boss(), flip: false }, Field::Body),
                (_, None) => self.error("Boss needs a body to stand on."),
                _ => self.wait_for(t, "a flat face where the boss goes (or first sketch points for the centres)"),
            },
            "hole" if flat.is_some() => self.hole_on_face(flat.unwrap()),
            "hole" if self.hole_sketch().is_none() => self.wait_for(t, "a flat face where the hole goes (or first sketch points for the centres)"),
            "hole" => match self.hole_sketch() {
                Some(sk) => self.open_dialog(Self::first_hole(sk, None, vec![]), Field::Targets),
                None => self.error("Hole needs a sketch with points for the hole centres: sketch on the face and place points (P)."),
            },
            "draft" => self.open_dialog(
                FeatureKind::Draft { faces: self.sel_faces(), plane: PlaneRef::Origin(OriginPlane::XY), angle: "3 deg".into(), flip: false },
                Field::Faces,
            ),
            "constrain" => match self.sel_bodies().first().copied().or_else(|| self.sel_faces().first().map(|f| f.body)) {
                Some(b) => self.open_dialog(
                    FeatureKind::Constrain {
                        moving: b,
                        constraints: vec![AsmConstraint { kind: AsmKind::Mate, a: GeoRef::Plane(PlaneRef::Origin(OriginPlane::XY)), b: GeoRef::Plane(PlaneRef::Origin(OriginPlane::XY)), value: String::new() }],
                    },
                    Field::ConA(0),
                ),
                None => self.wait_for(t, "the body to move"),
            },
            "component" => self.new_component(),
            "occurrence" => self.place_again(),
            "joint" | "asbuilt" => {
                let as_built = t == "asbuilt";
                let moving = self.sel_bodies().first().copied().or_else(|| self.sel_faces().first().map(|f| f.body));
                // what was picked first is what moves, the second where it goes
                let [a, to] = self.sel_spots::<2>();
                let on = |o: AlignOn| if o.name().is_empty() { JointOrigin::Point(z3()) } else { JointOrigin::On(o) };
                let a = if moving.is_some() && a.body() == moving { a } else { points::no_spot() };
                let to = if a.name().is_empty() || to.body() == moving { points::no_spot() } else { to };
                let field = match (a.name().is_empty(), to.name().is_empty()) {
                    (true, _) if !as_built => Field::JointA,
                    (false, false) => Field::None,
                    (false, true) if as_built => Field::None,
                    _ => Field::JointB,
                };
                let (on_moving, target) = if as_built { (JointOrigin::Point(z3()), on(a)) } else { (on(a), on(to)) };
                match moving {
                    Some(b) => self.open_dialog(
                        FeatureKind::Joint {
                            moving: b,
                            on_moving,
                            target,
                            kind: if as_built { JointKind::Revolute } else { JointKind::Rigid },
                            angle: String::new(),
                            offset: String::new(),
                            slide: Default::default(),
                            tilt: String::new(),
                            flip: false,
                            limits: Default::default(),
                            link: None,
                            as_built,
                            along: None,
                        },
                        field,
                    ),
                    None => self.wait_for(t, "the body to move"),
                }
            }
            "thicken" => self.open_dialog(
                FeatureKind::Thicken { faces: self.sel_faces(), thickness: "2 mm".into(), symmetric: false, op: BodyOp::NewBody, targets: vec![] },
                Field::Faces,
            ),
            "surf_offset" => self.open_dialog(FeatureKind::OffsetSurface { faces: self.sel_faces(), distance: "5 mm".into() }, Field::Faces),
            "offsetbody" => match self.sel_bodies().first() {
                Some(b) => self.open_dialog(FeatureKind::OffsetBody { body: *b, distance: "1 mm".into(), rounded: true }, Field::Body),
                None => self.wait_for(t, "the body to offset"),
            },
            "text" => {
                let plane = self.sel_faces().into_iter().next().map(PlaneRef::Face).unwrap_or(PlaneRef::Origin(OriginPlane::XY));
                let on_face = matches!(plane, PlaneRef::Face(_));
                self.open_dialog(
                    FeatureKind::Text {
                        plane,
                        text: "Construct".into(),
                        position: [on_at[0].clone(), on_at[1].clone()],
                        height: "8 mm".into(),
                        stroke: "1 mm".into(),
                        depth: "1 mm".into(),
                        op: if on_face { BodyOp::Join } else { BodyOp::NewBody },
                        targets: on_bodies,
                    },
                    Field::PlaneFace,
                )
            }
            "presspull" => self.open_dialog(FeatureKind::PressPull { faces: self.sel_faces(), distance: "5 mm".into() }, Field::Faces),
            "replaceface" => {
                let mut f = self.sel_faces().into_iter();
                match f.next() {
                    Some(face) => {
                        let with = f.next().map_or(SplitTool::Body(BodyId(FeatureId(0), 0)), |t| self.surface_of(t));
                        self.open_dialog(FeatureKind::ReplaceFace { face, with, also: vec![] }, Field::Tools)
                    }
                    None => self.wait_for(t, "the flat face to replace"),
                }
            }
            "deleteface" => self.open_dialog(FeatureKind::DeleteFace { faces: self.sel_faces() }, Field::Faces),
            "thread" => match self.sel_faces().into_iter().next() {
                Some(f) => self.open_dialog(FeatureKind::Thread { face: f, pitch: "1.5 mm".into(), left_handed: false }, Field::Face),
                None => self.wait_for(t, "the cylindrical face to thread"),
            },
            "silhouette" => match self.sel_bodies().first() {
                Some(b) => self.open_dialog(FeatureKind::SilhouetteSplit { body: *b, along: AxisRef::Origin(OriginAxis::Z), faces_only: false }, Field::Body),
                None => self.wait_for(t, "the body to split"),
            },
            "splitface" => {
                // a sketch if there is one, else a plane
                let sketch = self.last_sketch();
                let by = sketch.is_none().then_some(FaceCutter::Plane(PlaneRef::Origin(OriginPlane::XY)));
                self.open_dialog(FeatureKind::SplitFace { faces: self.sel_faces(), sketch, curves: vec![], way: CurveWay::Normal, by }, Field::Faces)
            }
            "split" => match self.sel_bodies().first() {
                Some(b) => {
                    // a second body picked first is what cuts
                    let tool = self.sel_bodies().get(1).map(|t| SplitTool::Body(*t));
                    let f = if tool.is_some() { Field::Tools } else { Field::PlaneFace };
                    self.open_dialog(FeatureKind::Split { body: *b, plane: PlaneRef::Origin(OriginPlane::XY), tool }, f)
                }
                None => self.wait_for(t, "the body to split"),
            },
            "scale" => self.open_dialog(
                FeatureKind::Scale { bodies: self.sel_bodies(), factor: "2".into(), point: z3(), xyz: None },
                Field::Bodies,
            ),
            "loft" => {
                let sk: Vec<FeatureId> = self.doc.active().iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| f.id).collect();
                let faces: Vec<FaceRef> = self.sel_faces().into_iter().filter(|f| self.face_is_flat(f)).collect();
                if sk.len() + faces.len() < 2 {
                    self.error("Loft needs two or more profiles: sketches with one closed profile each, or flat faces selected before.");
                } else {
                    // the profiles, faces or sketches selected, in that order; else the two newest
                    let mut sections: Vec<LoftSection> = self.sel.iter().filter_map(|s| match s {
                        Sel::Face { body, name, .. } => faces.iter().find(|f| f.body == *body && f.name == *name).cloned().map(LoftSection::on),
                        Sel::Sketched { sketch, part: Part::Profile(k) } => Some(LoftSection::of(*sketch, Some(k.clone()))),
                        Sel::Feature(f) if sk.contains(f) => Some(LoftSection::of(*f, None)),
                        _ => None,
                    }).collect();
                    // one alone goes with the newest sketch
                    if sections.len() == 1 && let Some(s) = sk.iter().rev().find(|s| sections[0].face.is_some() || sections[0].sketch != **s) {
                        sections.push(LoftSection::of(*s, None));
                    } else if sections.len() < 2 {
                        sections = sk[sk.len() - 2..].iter().map(|s| LoftSection::of(*s, None)).collect();
                    }
                    let op = if sections.iter().any(|s| s.face.is_some()) { BodyOp::Join } else { BodyOp::NewBody };
                    self.open_dialog(FeatureKind::Loft { sections, ruled: false, way: Default::default(), op, targets: vec![] }, Field::Profiles);
                }
            }
            "sweep" => {
                let sk: Vec<FeatureId> = self.doc.active().iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| f.id).collect();
                if sk.len() < 2 {
                    self.error("Sweep needs a profile sketch and a path sketch.");
                } else {
                    let (mut prof, mut path) = (sk[sk.len() - 2], sk[sk.len() - 1]);
                    // what is selected: a profile, and then a path or a whole sketch for it
                    if let Some(p) = self.sketches_with(|p| matches!(p, Part::Profile(_))).first() {
                        prof = *p;
                        path = sk.iter().rev().copied().find(|s| s != p).unwrap_or(path);
                    }
                    let whole = self.sel.iter().filter_map(|s| if let Sel::Feature(f) = s { sk.contains(f).then_some(*f) } else { None }).find(|f| *f != prof);
                    if let Some(p) = self.sketches_with(|p| matches!(p, Part::Curve(_))).first().copied().or(whole) {
                        path = p;
                        if prof == path {
                            prof = sk.iter().rev().copied().find(|s| *s != path).unwrap_or(prof);
                        }
                    }
                    self.open_dialog(FeatureKind::Sweep { sketch: prof, profiles: vec![], path: PathRef { sketch: path, curves: vec![] }, way: Default::default(), op: BodyOp::NewBody, targets: vec![] }, Field::Profiles);
                }
            }
            "mesh2brep" => {
                let mesh = self.sel_bodies().into_iter().find(|b| self.scene.as_ref().and_then(|s| s.body(*b)).is_some_and(|x| matches!(x.kind, SceneBodyKind::Mesh)));
                match mesh {
                    Some(body) => self.open_dialog(FeatureKind::MeshToBrep { body, merge_planar: true, level: true, large: None }, Field::Body),
                    None => self.wait_for(t, "a closed mesh body"),
                }
            }
            "facegroups" | "combinegroups" | "deletegroups" | "meshsection" | "meshcut" => {
                // a mesh picked beforehand, by itself or by its groups; else the only one there is
                let is_mesh = |b: &BodyId| self.scene.as_ref().and_then(|s| s.body(*b)).is_some_and(|x| matches!(x.kind, SceneBodyKind::Mesh));
                let all: Vec<BodyId> = self.scene.iter().flat_map(|s| &s.bodies).filter(|b| b.visible && matches!(b.kind, SceneBodyKind::Mesh)).map(|b| b.id).collect();
                let Some(body) = self.sel_bodies().into_iter().find(is_mesh).or(if all.len() == 1 { Some(all[0]) } else { None }) else {
                    return self.wait_for(t, "a mesh body");
                };
                let groups: Vec<u32> = self.sel.iter().filter_map(|s| if let Sel::Face { body: b, name, .. } = s && *b == body { group_number(name) } else { None }).collect();
                match t {
                    "meshsection" => {
                        let plane = PlaneRef::Origin(OriginPlane::XY);
                        let offset = self.scene.as_ref().and_then(|s| middle_offset(s, body, &plane)).unwrap_or_else(|| "0 mm".into());
                        self.open_dialog(FeatureKind::Sketch { plane, sketch: Sketch2d::default(), projected: vec![ProjectRef::MeshSection { body, offset, tolerance: "0.05 mm".into() }] }, Field::Body);
                    }
                    "meshcut" => {
                        let plane = PlaneRef::Origin(OriginPlane::XY);
                        let offset = self.scene.as_ref().and_then(|s| middle_offset(s, body, &plane)).unwrap_or_else(|| "0 mm".into());
                        self.open_dialog(FeatureKind::MeshEdit { body, op: MeshOp::PlaneCut { plane, offset, keep: KeepSide::Both, cap: true } }, Field::PlaneFace);
                    }
                    "facegroups" => self.open_dialog(FeatureKind::MeshEdit { body, op: MeshOp::FaceGroups { angle: "25 deg".into() } }, Field::Body),
                    "combinegroups" => self.open_dialog(FeatureKind::MeshEdit { body, op: MeshOp::CombineGroups { groups } }, Field::Faces),
                    _ => self.open_dialog(FeatureKind::MeshEdit { body, op: MeshOp::DeleteGroups { groups } }, Field::Faces),
                }
            }
            "lattice" => {
                let fits = |b: &&construct_model::engine::SceneBody| b.visible && matches!(b.kind, SceneBodyKind::Solid { .. } | SceneBodyKind::Mesh);
                let picked = self.sel_bodies();
                let found = self.scene.as_ref().and_then(|s| {
                    let mut all = s.bodies.iter().filter(fits);
                    match (s.bodies.iter().filter(fits).find(|b| picked.contains(&b.id)), all.next(), all.next()) {
                        (Some(b), ..) | (None, Some(b), None) => Some((b.id, lattice_sizes(&b.mesh.positions))),
                        _ => None,
                    }
                });
                match found {
                    Some((body, (cell, wall))) => {
                        let op = MeshOp::Lattice { surface: Default::default(), cell, wall: wall.clone(), skin: wall, detail: String::new(), large: None };
                        self.open_dialog(FeatureKind::MeshEdit { body, op }, Field::Body)
                    }
                    None => self.wait_for(t, "the part to fill"),
                }
            }
            "meshedit" => {
                let mesh = self.sel_bodies().into_iter().find(|b| self.scene.as_ref().and_then(|s| s.body(*b)).is_some_and(|x| matches!(x.kind, SceneBodyKind::Mesh)));
                match mesh {
                    Some(body) => self.open_dialog(FeatureKind::MeshEdit { body, op: MeshOp::FillHoles }, Field::Body),
                    None => self.wait_for(t, "an imported mesh body"),
                }
            }
            "surf_loft" | "surf_sweep" => {
                let sk: Vec<FeatureId> = self.doc.active().iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| f.id).collect();
                if sk.len() < 2 {
                    self.error("This needs two sketches (two sections, or a profile and a path).");
                } else if t == "surf_loft" {
                    let sections = sk[sk.len() - 2..].iter().map(|s| (*s, vec![])).collect();
                    self.open_dialog(FeatureKind::SurfaceLoft { sections, ruled: false, closed: false, rails: vec![] }, Field::None);
                } else {
                    self.open_dialog(FeatureKind::SurfaceSweep { sketch: sk[sk.len() - 2], curves: vec![], path_sketch: sk[sk.len() - 1], path_curves: vec![] }, Field::None);
                }
            }
            "surf_extrude" => match self.last_sketch() {
                Some(sk) => self.open_dialog(FeatureKind::SurfaceExtrude { sketch: sk, curves: vec![], distance: "20 mm".into(), symmetric: false }, Field::None),
                None => self.error("Surface extrude needs a sketch."),
            },
            "surf_revolve" => match self.last_sketch() {
                Some(sk) => self.open_dialog(FeatureKind::SurfaceRevolve { sketch: sk, curves: vec![], axis: AxisRef::Origin(OriginAxis::Z), angle: "360 deg".into() }, Field::None),
                None => self.error("Surface revolve needs a sketch."),
            },
            "patch" => match self.last_sketch() {
                Some(sk) => self.open_dialog(FeatureKind::Patch { sketch: sk, profiles: vec![] }, Field::Profiles),
                None => self.error("Patch needs a sketch with a closed profile."),
            },
            "stitch" => self.open_dialog(FeatureKind::Stitch { bodies: self.sel_bodies(), tolerance: "0.01 mm".into() }, Field::Bodies),
            "repair" => {
                // a damaged body is the likely one where nothing is picked
                let mut bodies = self.sel_bodies();
                if bodies.is_empty() {
                    bodies.extend(self.scene.iter().flat_map(|s| &s.bodies).find(|b| !b.problems.is_empty()).map(|b| b.id));
                }
                self.open_dialog(FeatureKind::Repair { bodies, gap: "0.01 mm".into(), close: true }, Field::Bodies)
            }
            "boundary_patch" => self.open_dialog(FeatureKind::BoundaryPatch { edges: self.sel_edges(), meet: Meeting::Touch, flip: false, own: vec![], through: vec![] }, Field::Edges),
            "extend" => self.open_dialog(FeatureKind::Extend { edges: self.sel_edges(), distance: "10 mm".into(), natural: true }, Field::Edges),
            "blend" => {
                let (from, to) = blendui::sides(self.sel_edges());
                let field = if to.is_empty() { Field::Edges } else { Field::Edges2 };
                self.open_dialog(FeatureKind::Blend { from, to, meet: [Meeting::Tangent; 2], flip: [false; 2], weight: ["1", "1"].map(String::from) }, field);
            }
            "ruled" => self.open_dialog(FeatureKind::Ruled { edges: self.sel_edges_and_outlines(), way: RuledWay::Tangent, distance: "10 mm".into(), angle: "0 deg".into(), flip: false, mitred: false, join: false }, Field::Edges),
            "untrim" => self.open_dialog(FeatureKind::Untrim { faces: self.sel_faces(), what: UntrimLoops::All, edges: vec![], distance: "0 mm".into() }, Field::Faces),
            "trim" => match self.sel_bodies().first().copied() {
                Some(b) => self.open_dialog(FeatureKind::Trim { body: b, tool: TrimTool::Plane(PlaneRef::Origin(OriginPlane::XY)), flip: false }, Field::PlaneFace),
                None => self.wait_for(t, "the surface to trim"),
            },
            "unstitch" => match self.sel_bodies().first().copied() {
                Some(b) => self.open_dialog(FeatureKind::Unstitch { body: b }, Field::Body),
                None => self.wait_for(t, "the body to unstitch"),
            },
            key @ ("facepattern" | "facemirror") => {
                let faces = self.sel_faces();
                let (feature, body) = (FeatureId(0), faces.first().map_or(BodyId(FeatureId(0), 0), |f| f.body));
                let faces = Some(faces);
                self.open_dialog(
                    if key == "facemirror" {
                        FeatureKind::FeatureMirror { feature, body, plane: PlaneRef::Origin(OriginPlane::YZ), faces, also: vec![] }
                    } else {
                        FeatureKind::FeaturePattern { feature, body, kind: PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "3".into(), spacing: "20 mm".into(), second: None, spread: Default::default() }, skip: vec![], faces, also: vec![] }
                    },
                    Field::Faces,
                )
            }
            key @ ("featpattern" | "featmirror") => {
                // the most recent solid-changing feature, on the selected body (or the first)
                let body = self.sel_bodies().first().copied().or_else(|| self.scene.as_ref().and_then(|s| s.bodies.first().map(|b| b.id)));
                // features picked first are all repeated
                let mut picked: Vec<FeatureId> = self.sel.iter().filter_map(|s| if let Sel::Feature(f) = s { Some(*f) } else { None }).filter(|f| self.doc.feature(*f).is_some_and(|f| !matches!(f.kind, FeatureKind::Sketch { .. }) && !is_construction(f))).collect();
                picked.sort_by_key(|f| self.doc.index_of(*f));
                let src = self
                    .doc
                    .active()
                    .iter()
                    .rev()
                    .find(|f| !matches!(f.kind, FeatureKind::Sketch { .. } | FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionPlaneBy { .. } | FeatureKind::ConstructionAxis { .. } | FeatureKind::ConstructionPoint { .. } | FeatureKind::ConstructionPattern { .. }))
                    .map(|f| f.id);
                let src = picked.first().copied().or(src);
                let also: Vec<FeatureId> = picked.into_iter().skip(1).collect();
                match (src, body) {
                    (Some(feature), Some(body)) => self.open_dialog(
                        if key == "featmirror" {
                            FeatureKind::FeatureMirror { feature, body, plane: PlaneRef::Origin(OriginPlane::YZ), faces: None, also }
                        } else {
                            FeatureKind::FeaturePattern { feature, body, kind: PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "3".into(), spacing: "20 mm".into(), second: None, spread: Default::default() }, skip: vec![], faces: None, also }
                        },
                        Field::Body,
                    ),
                    _ => self.error("This needs a body and an earlier feature that changed it."),
                }
            }
            "reverse" => match self.sel_bodies().first().copied() {
                Some(b) => self.open_dialog(FeatureKind::ReverseNormal { body: b }, Field::Body),
                None => self.wait_for(t, "a surface body"),
            },
            "rest" => match (self.sel_sketch().or_else(|| self.last_sketch()), self.sel_bodies().first().copied().or_else(|| self.scene.as_ref().and_then(|s| s.bodies.first().map(|b| b.id)))) {
                (Some(sketch), Some(body)) => self.open_dialog(
                    FeatureKind::Rest { sketch, profiles: vec![], body, thickness: "2 mm".into(), side: Default::default(), offset: String::new(), flip: false },
                    Field::Body,
                ),
                _ => self.error("Rest needs a thin-walled body and a sketch with a closed profile over the wall."),
            },
            "emboss" => {
                let drawn = self.sketches_with(|p| matches!(p, Part::Profile(_)));
                match drawn.first().copied().or_else(|| self.sel_sketch()).or_else(|| self.fresh_sketch()).or_else(|| self.last_sketch()) {
                    Some(sketch) => {
                        let faces = self.sel_faces();
                        let flip = faces.first().is_some_and(|f| self.behind(sketch, f));
                        self.open_dialog(FeatureKind::Emboss { sketch, profiles: vec![], faces, depth: "1 mm".into(), flip, shift: Default::default(), turn: String::new() }, Field::Faces);
                    }
                    None => self.error("Emboss needs a sketch with a closed profile in front of the faces."),
                }
            }
            "rib" => match (self.last_sketch(), self.sel_bodies().first().copied().or_else(|| self.scene.as_ref().and_then(|s| s.bodies.first().map(|b| b.id)))) {
                (Some(sk), Some(body)) => self.open_dialog(FeatureKind::Rib { body, sketch: sk, curves: vec![], thickness: "2 mm".into(), flip: false, web: false }, Field::Body),
                _ => self.error("Rib needs a body and a sketch with an open line or chain across it."),
            },
            "web" => match (self.last_sketch(), self.sel_bodies().first().copied().or_else(|| self.scene.as_ref().and_then(|s| s.bodies.first().map(|b| b.id)))) {
                (Some(sk), Some(body)) => self.open_dialog(FeatureKind::Rib { body, sketch: sk, curves: vec![], thickness: "2 mm".into(), flip: false, web: true }, Field::Body),
                _ => self.error("Web needs a body and a sketch with open lines across it (each becomes a rib)."),
            },
            "point" => {
                let [on] = self.sel_spots();
                let field = Self::next_spot(std::slice::from_ref(&on));
                self.open_dialog(FeatureKind::ConstructionPoint { def: PointDef::On(on) }, field);
            }
            "axis_points" => {
                let at: [AlignOn; 2] = self.sel_spots();
                let field = Self::next_spot(&at);
                let [a, b] = at;
                self.open_dialog(FeatureKind::ConstructionAxis { def: AxisDef::Points(a, b) }, field);
            }
            "axis" => self.open_dialog(FeatureKind::ConstructionAxis { def: AxisDef::PlanesIntersect(PlaneRef::Origin(OriginPlane::XZ), PlaneRef::Origin(OriginPlane::YZ)) }, Field::None),
            "plane_angle" => self.open_dialog(
                FeatureKind::ConstructionPlaneBy { def: PlaneDef::AtAngle { axis: AxisRef::Origin(OriginAxis::Z), reference: PlaneRef::Origin(OriginPlane::XZ), angle: "45 deg".into() } },
                Field::AxisEdge,
            ),
            "plane_3pt" => {
                let at: [AlignOn; 3] = self.sel_spots();
                let field = Self::next_spot(&at);
                let [a, b, c] = at;
                self.open_dialog(FeatureKind::ConstructionPlaneBy { def: PlaneDef::Points(a, b, c) }, field);
            }
            "plane_tangent" => {
                let face = self.sel_faces().first().cloned().unwrap_or(FaceRef { body: BodyId(FeatureId(0), 0), name: String::new(), hint: None });
                self.open_dialog(FeatureKind::ConstructionPlaneBy { def: PlaneDef::Tangent { face, reference: PlaneRef::Origin(OriginPlane::XZ), angle: "0 deg".into() } }, Field::Face);
            }
            "plane_path" => match self.last_sketch() {
                Some(sk) => self.open_dialog(FeatureKind::ConstructionPlaneBy { def: PlaneDef::AlongPath { path: PathRef { sketch: sk, curves: vec![] }, at: "0.5".into() } }, Field::None),
                None => self.error("Plane Along Path needs a sketch with a line, arc or spline chain."),
            },
            "axis_cyl" => {
                let face = self.sel_faces().first().cloned().unwrap_or(FaceRef { body: BodyId(FeatureId(0), 0), name: String::new(), hint: None });
                self.open_dialog(FeatureKind::ConstructionAxis { def: AxisDef::ThroughFace(face) }, Field::Face);
            }
            "axis_normal" => {
                let face = self.sel_faces().first().cloned().unwrap_or(FaceRef { body: BodyId(FeatureId(0), 0), name: String::new(), hint: None });
                self.open_dialog(FeatureKind::ConstructionAxis { def: AxisDef::NormalToFace(face) }, Field::Face);
            }
            "midplane" => {
                let mut f = self.sel_faces().into_iter().map(PlaneRef::Face);
                let xy = || PlaneRef::Origin(OriginPlane::XY);
                let (a, b) = (f.next().unwrap_or_else(xy), f.next().unwrap_or_else(xy));
                self.open_dialog(FeatureKind::ConstructionPlaneBy { def: PlaneDef::Midplane(a, b) }, Field::PlaneFace);
            }
            "flange" => match self.last_sketch() {
                Some(sk) => self.open_dialog(FeatureKind::ContourFlange { sketch: sk, curves: vec![], thickness: String::new(), bend_radius: String::new(), width: "20 mm".into(), flip: false, op: BodyOp::NewBody, targets: vec![] }, Field::None),
                None => self.error("Contour Flange needs a sketch with an open chain of lines."),
            },
            "edge_flange" => match self.sel_edges().split_first() {
                Some((e, also)) => self.open_dialog(FeatureKind::EdgeFlange { edge: e.clone(), also: also.to_vec(), length: "10 mm".into(), angle: "90 deg".into(), bend_radius: String::new(), k_factor: String::new(), insets: Default::default(), relief: Default::default() }, Field::AxisEdge),
                None => self.wait_for(t, "a straight edge of a sheet"),
            },
            "to_sheet" => match self.sel_faces().into_iter().next() {
                Some(f) => self.convert_to_sheet(f),
                None => self.wait_for(t, "a wide face of the solid"),
            },
            "join_bend" => {
                let mut edges = self.sel_edges().into_iter();
                let Some(a) = edges.next() else { return self.wait_for(t, "the end edge of a flat sheet") };
                let b = edges.next().unwrap_or(EdgeRef { body: a.body, name: String::new(), hint: None });
                self.open_dialog(FeatureKind::JoinByBend { a, b, bend_radius: String::new() }, Field::AxisEdge2);
            }
            "corner" => {
                let mut edges = self.sel_edges().into_iter();
                let Some(a) = edges.next() else { return self.wait_for(t, "the upright edge at the end of a flange") };
                let b = edges.next().unwrap_or(EdgeRef { body: a.body, name: String::new(), hint: None });
                self.open_dialog(FeatureKind::CornerClosure { a, b, gap: "1 mm".into(), overlap: String::new(), flip: false, relief: String::new() }, Field::AxisEdge2);
            }
            "rip" => {
                let (mut edges, face) = (self.sel_edges().into_iter(), self.sel_faces().into_iter().next());
                let (along, field) = match (edges.next(), edges.next(), face) {
                    (Some(from), Some(to), _) => (RipAlong::Points { from: RipPoint { edge: from, at: String::new() }, to: RipPoint { edge: to, at: String::new() } }, Field::AxisEdge2),
                    (Some(e), ..) => (RipAlong::Edge(e), Field::AxisEdge),
                    (_, _, Some(f)) => (RipAlong::Face(f), Field::Face),
                    _ => return self.wait_for(t, "a wall to take out, or an edge to rip along"),
                };
                self.open_dialog(FeatureKind::Rip { along, gap: "1 mm".into(), side: RipSide::Centre }, field);
            }
            "bend" => match (self.sel_faces().into_iter().next(), self.last_sketch()) {
                (Some(f), Some(sk)) => {
                    let line = self.doc.features.iter().find(|x| x.id == sk).and_then(|x| match &x.kind {
                        FeatureKind::Sketch { sketch, .. } => sketch.curves.iter().find(|c| !c.construction && matches!(c.geom, construct_model::sketch::Geom::Line { .. })).map(|c| c.id),
                        _ => None,
                    });
                    match line {
                        Some(line) => self.open_dialog(FeatureKind::Bend { face: f, sketch: sk, line, angle: "90 deg".into(), bend_radius: String::new(), k_factor: String::new(), flip: false }, Field::Face),
                        None => self.error("Bend needs a sketch with a straight line on the sheet's face."),
                    }
                }
                (None, Some(_)) => self.wait_for(t, "the sheet's face with the bend line on it"),
                _ => self.error("Bend needs a sketch with the bend line on the sheet's face."),
            },
            "unfold" => match self.sel_faces().into_iter().next() {
                Some(f) => self.open_dialog(FeatureKind::Unfold { face: f, k_factor: String::new() }, Field::Face),
                None => self.wait_for(t, "the flat face of the sheet that stays put"),
            },
            "pipe" => match self.last_sketch() {
                Some(sk) => self.open_dialog(FeatureKind::Pipe { path: PathRef { sketch: sk, curves: vec![] }, diameter: "5 mm".into(), wall: String::new(), op: BodyOp::NewBody, targets: vec![] }, Field::None),
                None => self.error("Pipe needs a sketch with a path of lines and arcs."),
            },
            "coil" => match self.last_sketch() {
                Some(s) => self.open_dialog(
                    FeatureKind::Coil { sketch: s, profiles: vec![], axis: AxisRef::Origin(OriginAxis::Z), pitch: "5 mm".into(), turns: "5".into(), left_handed: false, taper: String::new(), op: BodyOp::NewBody, targets: vec![] },
                    Field::Profiles,
                ),
                None => self.error("Coil needs a sketch with a closed profile (e.g. a circle) beside the axis."),
            },
            _ => {}
        }
    }

    /// The construction plane selected in the browser or the timeline.
    fn sel_plane(&self) -> Option<PlaneRef> {
        let s = self.scene.as_ref()?;
        self.sel.iter().find_map(|x| if let Sel::Feature(f) = x { s.planes.contains_key(f).then_some(PlaneRef::Construction(*f)) } else { None })
    }

    /// Where a plane that is not a face lies.
    fn frame_of(&self, p: &PlaneRef) -> Option<construct_geom::Frame3> {
        let s = self.scene.as_ref()?;
        let through = |x, y| construct_geom::Frame3 { origin: DVec3::ZERO, x, y };
        match p {
            PlaneRef::Origin(OriginPlane::XY) => Some(construct_geom::Frame3::WORLD),
            PlaneRef::Origin(OriginPlane::XZ) => Some(through(DVec3::X, DVec3::Z)),
            PlaneRef::Origin(OriginPlane::YZ) => Some(through(DVec3::Y, DVec3::Z)),
            PlaneRef::Fixed(f) => Some(*f),
            PlaneRef::Construction(id) => s.planes.get(id).copied(),
            PlaneRef::Copy(id, n) => s.plane_copies.get(&(*id, *n)).copied(),
            PlaneRef::Face(_) => None,
        }
    }

    /// Is a plane being asked for: for a new sketch, or by the open dialog?
    fn wants_plane(&self) -> bool {
        self.pick_sketch_plane || self.dialog.as_ref().is_some_and(|d| d.field == Field::PlaneFace || d.field == Field::Tools && matches!(d.kind, FeatureKind::ReplaceFace { .. }) || matches!(d.field, Field::Spot(i) if matches!(points::slot(&mut d.kind.clone(), i), Some(points::Slot::Plane(_)))))
    }

    /// The origin whose planes are on show because one is asked for, in a component.
    fn home_planes(&self) -> Option<FeatureId> {
        self.wants_plane().then(|| self.working_in()?.origin).flatten()
    }

    /// A plane was clicked in the browser or on the canvas: what asks for one takes it.
    fn take_plane(&mut self, p: PlaneRef) -> bool {
        if self.pick_sketch_plane {
            let Some(fr) = self.frame_of(&p) else { return false };
            self.begin_sketch(p, fr);
            return true;
        }
        // a feature can only stand on what comes before it
        let before = match &p {
            PlaneRef::Construction(_) | PlaneRef::Copy(..) => CONSTRUCTION.with(|c| c.borrow().0.iter().any(|x| x.0 == p)),
            _ => true,
        };
        let Some(d) = &mut self.dialog else { return false };
        if !before {
            self.error("That plane comes after this feature in the timeline.");
            return true;
        }
        if let Field::Spot(i) = d.field
            && matches!(points::slot(&mut d.kind, i), Some(points::Slot::Plane(_)))
        {
            self.land(AlignOn::Plane { plane: p });
            return true;
        }
        match &mut d.kind {
            FeatureKind::Mirror { plane, .. }
            | FeatureKind::FeatureMirror { plane, .. }
            | FeatureKind::OccurrencePattern { kind: PatternKind::Mirror { plane }, .. }
            | FeatureKind::ConstructionPattern { kind: PatternKind::Mirror { plane }, .. }
            | FeatureKind::ConstructionPlane { base: plane, .. }
            | FeatureKind::ComponentOrigin { base: plane, .. }
            | FeatureKind::Insert { on: plane, .. }
            | FeatureKind::Custom { on: plane, .. }
            | FeatureKind::SurfacePrimitive { plane, .. }
            | FeatureKind::Split { plane, tool: None, .. }
            | FeatureKind::SplitFace { by: Some(FaceCutter::Plane(plane)), .. }
            | FeatureKind::Trim { tool: TrimTool::Plane(plane), .. }
            | FeatureKind::Text { plane, .. }
            | FeatureKind::MeshEdit { op: MeshOp::PlaneCut { plane, .. }, .. }
            | FeatureKind::Sketch { plane, .. }
            | FeatureKind::Draft { plane, .. }
            | FeatureKind::Form { plane, .. }
            | FeatureKind::Primitive { plane, .. } => {
                *plane = p;
                self.want += 1;
                true
            }
            FeatureKind::ReplaceFace { with, .. } => {
                *with = SplitTool::Plane(p);
                self.want += 1;
                true
            }
            _ => false,
        }
    }

    /// The construction plane at a place on the canvas, unless something stands before it.
    fn seen_plane(&self, px: DVec2, size: DVec2) -> Option<(PlaneRef, construct_geom::Frame3)> {
        let s = self.scene.as_ref()?;
        let (o, v) = self.cam.ray(px, size);
        let e = f64::from(self.model_extent) / 2.0 * PLANE_SIZE;
        let (p, fr, t) = shown_planes(s, &self.doc, self.home_planes())
            .filter_map(|(p, fr)| {
                let t = (fr.origin - o).dot(fr.z()) / v.dot(fr.z());
                let d = o + v * t - fr.origin;
                (t.is_finite() && t > 0.0 && d.dot(fr.x).abs() <= e && d.dot(fr.y).abs() <= e).then_some((p, fr, t))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        let first = match pick::pick_face(s, o, v) {
            Some(Hit::Face { point, .. }) => (point - o).dot(v) / v.length_squared(),
            _ => f64::INFINITY,
        };
        (t <= first).then_some((p, fr))
    }

    fn begin_sketch(&mut self, plane: PlaneRef, frame_guess: construct_geom::Frame3) {
        self.pick_sketch_plane = false;
        let kind = FeatureKind::Sketch {
            plane,
            sketch: Sketch2d::default(),
            projected: vec![],
        };
        if let Some(a) = self.apply(Command::AddFeature {
            name: None,
            kind,
            index: None,
        }) && let Some(fid) = a.feature
        {
            self.enter_sketch(fid, Sketch2d::default(), frame_guess, false, true);
        }
    }

    /// A DXF or SVG drawn into a new sketch on the selected planar face, or the XY plane.
    fn import_sketch(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("2D drawing", &["dxf", "svg"]).pick_file() else { return };
        let text = match std::fs::read(&path) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => return self.error(format!("{}: {e}", path.display())),
        };
        let svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        let r = if svg { construct_sketch::import::from_svg(&text) } else { construct_sketch::import::from_dxf(&text) };
        match r {
            Err(e) => self.error(format!("{}: {e}", path.display())),
            Ok((sketch, rep)) => {
                let plane = self.sel_faces().into_iter().next().map(PlaneRef::Face).unwrap_or(PlaneRef::Origin(OriginPlane::XY));
                let name = path.file_stem().map(|s| s.to_string_lossy().into_owned());
                if self.apply(Command::AddFeature { name, kind: self.at_home(FeatureKind::Sketch { plane, sketch, projected: vec![] }), index: None }).is_some() {
                    let skipped: Vec<String> = rep.skipped.iter().map(|(k, n)| format!("{n} {k}")).collect();
                    self.info(format!(
                        "imported {}{} lines, {} arcs, {} circles, {} splines and ellipses{}{}",
                        if rep.paper_space { "from the paper space, as the model space is empty: " } else { "" },
                        rep.lines,
                        rep.arcs,
                        rep.circles,
                        rep.curves,
                        if rep.flattened == 0 { String::new() } else { format!(", {} damaged splines as line chains", rep.flattened) },
                        if skipped.is_empty() { String::new() } else { format!("; skipped {}", skipped.join(", ")) }
                    ));
                }
            }
        }
    }

    fn enter_sketch(
        &mut self,
        fid: FeatureId,
        sk: Sketch2d,
        frame: construct_geom::Frame3,
        exact: bool,
        is_new: bool,
    ) {
        let mut se = SketchEdit::new(fid, sk, frame, exact, is_new);
        if let Some(s) = &self.scene {
            se.solve(&s.params);
            se.model = model_snaps(s, &frame);
        }
        se.take_as_settled();
        self.cam.look_along(frame.z());
        self.cam.ortho = true;
        self.saved_sketch = None;
        self.sketch = Some(se);
        self.sel.clear();
    }

    fn edit_feature(&mut self, id: FeatureId) {
        let Some(f) = self.doc.feature(id).cloned() else {
            return;
        };
        if self.sketch.is_some() || self.dialog.is_some() {
            self.error("Finish the current command first.");
            return;
        }
        match f.kind {
            FeatureKind::Sketch { sketch, .. } => {
                let frame = self
                    .scene
                    .as_ref()
                    .and_then(|s| s.sketches.get(&id))
                    .map(|s| s.frame);
                match frame {
                    Some(fr) => self.enter_sketch(id, sketch, fr, true, false),
                    None => self.error(
                        "This sketch's plane is not available (see its error in the timeline).",
                    ),
                }
            }
            kind => {
                let field = match &kind {
                    FeatureKind::Extrude { .. } | FeatureKind::Revolve { .. } | FeatureKind::Loft { .. } => Field::Profiles,
                    FeatureKind::Fillet { how, .. } if !how.full.is_empty() => Field::Faces,
                    FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. } | FeatureKind::BoundaryPatch { .. } | FeatureKind::Ruled { .. } | FeatureKind::Extend { .. } | FeatureKind::Blend { .. } => Field::Edges,
                    FeatureKind::Trim { .. } | FeatureKind::Unstitch { .. } => Field::Body,
                    FeatureKind::Shell { .. } => Field::OpenFaces,
                    FeatureKind::Combine { .. } | FeatureKind::BoundaryFill { .. } => Field::Tools,
                    FeatureKind::Move { .. }
                    | FeatureKind::Mirror { .. }
                    | FeatureKind::Pattern { .. }
                    | FeatureKind::OccurrencePattern { .. }
                    | FeatureKind::Scale { .. }
                    | FeatureKind::Stitch { .. }
                    | FeatureKind::Repair { .. } => Field::Bodies,
                    FeatureKind::Patch { .. } => Field::Profiles,
                    FeatureKind::FeaturePattern { faces: Some(_), .. } | FeatureKind::FeatureMirror { faces: Some(_), .. } => Field::Faces,
                    FeatureKind::Boss { .. } | FeatureKind::Rest { .. } | FeatureKind::ReverseNormal { .. } | FeatureKind::FeaturePattern { .. } | FeatureKind::FeatureMirror { .. } => Field::Body,
                    FeatureKind::Draft { .. } | FeatureKind::PressPull { .. } | FeatureKind::MoveFaces { .. } | FeatureKind::DeleteFace { .. } | FeatureKind::SplitFace { .. } | FeatureKind::Untrim { .. } | FeatureKind::Emboss { .. } => Field::Faces,
                    FeatureKind::Thread { .. } | FeatureKind::Lip { .. } | FeatureKind::GeometricPattern { .. } | FeatureKind::Rip { along: RipAlong::Face(_), .. } => Field::Face,
                    FeatureKind::Rip { .. } | FeatureKind::JoinByBend { .. } | FeatureKind::CornerClosure { .. } => Field::AxisEdge,
                    FeatureKind::ReplaceFace { .. } | FeatureKind::Snap { .. } => Field::Tools,
                    FeatureKind::Split { .. } => Field::PlaneFace,
                    FeatureKind::Sweep { .. } | FeatureKind::Coil { .. } => Field::Profiles,
                    FeatureKind::Hole { place: Some(HolePlace { at: HoleAt::FromEdges(_), .. }), .. } => Field::Edges,
                    FeatureKind::Hole { place: Some(_), .. } => Field::Tools,
                    FeatureKind::Hole { .. } => Field::Targets,
                    _ => Field::None,
                };
                if matches!(kind, FeatureKind::Form { .. }) {
                    self.edit_form();
                }
                self.dialog = Some(Dialog {
                    edit: Some(id),
                    name: f.name,
                    kind,
                    field,
                    made_sketch: None,
                    many: None,
                });
                self.want += 1;
            }
        }
    }

    fn finish_sketch(&mut self, keep: bool) {
        let Some(se) = self.sketch.take() else { return };
        if keep && se.changed()
            && let Some(FeatureKind::Sketch { plane, projected, .. }) = self.doc.feature(se.fid).map(|f| f.kind.clone())
            && self.apply(Command::EditFeature { id: se.fid, kind: FeatureKind::Sketch { plane, sketch: se.sketch.clone(), projected } }).is_none()
        {
            // refused: what was drawn is still there to be put right
            self.sketch = Some(se);
            return;
        }
        if self.saved_sketch.take().is_some() {
            // the file has the sketch as it was on the way, not as it was before or is now
            self.saved_revision = u64::MAX;
        }
        self.project_mode = false;
        self.cam.ortho = false;
        if !keep && se.is_new && se.original.points.is_empty() {
            // a brand-new sketch that was cancelled: take the empty feature back out (projecting
            // into it may have added edits since, so delete it rather than undo one step)
            self.apply(Command::DeleteFeatures { ids: vec![se.fid], cascade: true });
        }
        self.want += 1;
    }

    fn commit_dialog(&mut self) {
        if let Some(Dialog { kind: FeatureKind::Extrude { sketch, faces, .. } | FeatureKind::Revolve { sketch, faces, .. }, .. }) = &self.dialog
            && faces.is_empty()
            && sketch.0 == 0
        {
            self.error("Click a flat face or a sketch profile first.");
            return;
        }
        if let Some(Dialog { kind: FeatureKind::Hole { place: Some(p), .. }, .. }) = &self.dialog {
            let missing = match &p.at {
                _ if p.face.name.is_empty() => "Click the flat face the hole goes into first.",
                HoleAt::FromEdges(v) if v.len() < 2 => "Click two straight edges to measure from first.",
                HoleAt::Over(v) if v.is_empty() => "Click the points the holes go over first.",
                _ => "",
            };
            if !missing.is_empty() {
                return self.error(missing);
            }
        }
        if self.dialog.as_ref().is_some_and(|d| d.name.trim().is_empty()) {
            return self.error("Give it a name first.");
        }
        // the dialog has said how many triangles it comes to: OK allows them, and does so when it
        // is pressed before that is known
        let known = self.scene_rev == self.want;
        if let Some(d) = self.dialog.as_mut().filter(|d| !known || d.many.as_ref().is_some_and(|m| m.0 == d.plain()))
            && let Some(l) = d.kind.large_mut()
        {
            *l = Some(true);
        }
        self.stopping.still = None;
        let Some(d) = self.dialog.take() else { return };
        // refused, it stays open with all that was put in
        let back = d.clone();
        // one step with what was made for it, unless something else was done since
        let one = self.made_last(&d);
        let rename = d.edit.filter(|id| self.doc.feature(*id).is_some_and(|f| f.name != d.name)).map(|id| Command::RenameFeature { id, name: d.name.clone() });
        let cmd = match d.edit {
            Some(id) => Command::EditFeature { id, kind: d.kind },
            None => Command::AddFeature {
                name: Some(d.name),
                kind: d.kind,
                index: None,
            },
        };
        // saying where something just placed goes is part of placing it
        let (derived, notes) = match &cmd {
            Command::EditFeature { kind: FeatureKind::Derive { attachment, source, params, .. }, .. } => construct_io::embedded(&self.doc, attachment).map(|s| construct_io::parameter_commands(&self.doc, &s, source, params, true)).unwrap_or_default(),
            _ => Default::default(),
        };
        let done = if d.edit.is_some() {
            self.stop_joint();
            let all: Vec<Command> = std::iter::once(cmd.clone()).chain(rename).collect();
            let r = if one { all.iter().try_for_each(|c| self.hist.amend(&mut self.doc, c).map(|_| ())) } else { self.hist.apply_all(&mut self.doc, &cmd.label(), &all).map(|_| ()) };
            r.map_err(|e| self.error(format!("{}: {e}", cmd.label()))).is_ok()
        } else {
            self.apply(cmd).is_some()
        };
        if done {
            for c in &derived {
                if let Err(e) = self.hist.amend(&mut self.doc, c) {
                    self.error(format!("{}: {e}", c.label()));
                }
            }
            if !notes.is_empty() {
                self.info(notes.join("; "));
            }
            self.sel.clear();
        } else {
            self.dialog = Some(back);
        }
        self.want += 1;
    }

    // ---- viewport ---------------------------------------------------------------------------

    fn body_index(&self, id: BodyId) -> Option<usize> {
        self.scene.as_ref()?.bodies.iter().position(|b| b.id == id)
    }

    fn hit_to_sel(&self, h: &Hit) -> Option<Sel> {
        let s = self.scene.as_ref()?;
        match h {
            Hit::Face {
                body,
                face,
                point,
                normal,
                ..
            } => {
                let b = &s.bodies[*body];
                Some(Sel::Face {
                    body: b.id,
                    name: b.face_names.get(*face)?.clone(),
                    hint: Hint {
                        of: construct_model::naming::pieces(&b.face_names, b.face_names.get(*face)?),
                        point: *point,
                        dir: *normal,
                    },
                })
            }
            Hit::Edge {
                body,
                edge,
                point,
                dir,
            } => {
                let b = &s.bodies[*body];
                // either half of a round rim stands for the whole of it
                let edge = self.rims_of(b.id, &b.mesh).get(*edge).copied().flatten().map_or(*edge, |o| o.min(*edge));
                Some(Sel::Edge {
                    body: b.id,
                    name: b.edge_names.get(edge)?.clone(),
                    hint: Hint {
                        of: construct_model::naming::pieces(&b.edge_names, b.edge_names.get(edge)?),
                        point: *point,
                        dir: *dir,
                    },
                })
            }
        }
    }

    fn toggle_sel(&mut self, s: Sel, additive: bool) {
        if let Some(i) = self.sel.iter().position(|x| x.same(&s)) {
            self.sel.remove(i);
        } else {
            if !additive {
                self.sel.clear();
            }
            self.sel.push(s);
        }
    }

    /// A click in the viewport while a feature dialog is collecting references.
    /// A click while an Extrude or Revolve asks for its profile: whichever is in front, a flat
    /// face or a sketch profile. Faces the preview itself made do not count as picks.
    fn pick_profile(&mut self, hit: Option<Hit>, px: DVec2) {
        let Some(sc) = self.scene.clone() else { return };
        let Some(d) = &self.dialog else { return };
        let own = d.edit.unwrap_or(FeatureId(self.doc.next_feature));
        let (FeatureKind::Extrude { sketch, .. } | FeatureKind::Revolve { sketch, .. }) = &d.kind else { return };
        let current = *sketch;
        let face = match (&hit, hit.as_ref().and_then(|h| self.hit_to_sel(h))) {
            (Some(Hit::Face { t, .. }), Some(Sel::Face { body, name, hint })) if body.0 != own && !name.starts_with(&format!("{own}:")) => Some((*t, FaceRef { body, name, hint: Some(hint) })),
            _ => None,
        };
        // the nearest sketch profile under the pointer; the dialog's own sketch first
        let (o, dir) = self.cam.ray(px, self.viewport_size);
        let mut region: Option<(f64, FeatureId, String)> = None;
        let others = sc.sketches.keys().copied().filter(|k| *k != current && !self.doc.hidden_sketches.contains(k));
        for id in std::iter::once(current).chain(others) {
            let Some(ss) = sc.sketches.get(&id) else { continue };
            let Some((t, key)) = region_under_ray(ss, o, dir) else { continue };
            if region.as_ref().is_none_or(|r| r.1 != current && t < r.0 - 1e-6) {
                region = Some((t, id, key));
            }
        }
        // a face in front of the sketch plane hides the profile behind it
        if let (Some((tf, _)), Some((tr, ..))) = (&face, &region)
            && *tf < *tr - 1e-4 * (1.0 + tr.abs())
        {
            region = None;
        }
        let flat = face.as_ref().is_some_and(|(_, f)| self.face_is_flat(f));
        let Some(d) = &mut self.dialog else { return };
        let (FeatureKind::Extrude { sketch, profiles, faces, op, .. } | FeatureKind::Revolve { sketch, profiles, faces, op, .. }) = &mut d.kind else { return };
        if let Some((_, id, key)) = region {
            if !faces.is_empty() || *sketch != id {
                if !faces.is_empty() && *op == BodyOp::Join && d.edit.is_none() {
                    *op = BodyOp::NewBody;
                }
                faces.clear();
                *sketch = id;
                *profiles = vec![key];
            } else if let Some(i) = profiles.iter().position(|x| *x == key) {
                profiles.remove(i);
            } else {
                profiles.push(key);
            }
        } else if let Some((_, f)) = face {
            if !flat {
                self.error("That face is curved: pick a flat face (Press Pull and Thicken take curved ones).");
                return;
            }
            // the first face replaces the sketch, and joins its own body
            if faces.is_empty() && d.edit.is_none() && *op == BodyOp::NewBody {
                *op = BodyOp::Join;
            }
            match faces.iter().position(|x| x.body == f.body && x.name == f.name) {
                Some(i) => {
                    faces.remove(i);
                }
                None => faces.push(f),
            }
            profiles.clear();
            *sketch = FeatureId(0);
        } else {
            return;
        }
        // the dialog highlights its own picks; what was selected before it no longer counts
        self.sel.clear();
        self.want += 1;
    }

    fn dialog_pick(&mut self, hit: Option<Hit>, px: DVec2) {
        if let Some(s) = hit.as_ref().and_then(|h| self.hit_to_sel(h))
            && self.flanged_again(&s)
        {
            return;
        }
        let Some(d) = &self.dialog else { return };
        let field = d.field;
        if field != Field::None && hit.as_ref().and_then(|h| self.hit_to_sel(h)).is_some_and(|s| self.own_result(&s)) {
            return self.info("That is what this feature makes: it cannot also be made from it.");
        }
        if field == Field::Profiles && matches!(d.kind, FeatureKind::Extrude { .. } | FeatureKind::Revolve { .. }) {
            self.pick_profile(hit, px);
            return;
        }
        if field == Field::Profiles && matches!(d.kind, FeatureKind::Loft { .. }) {
            return self.pick_section(hit, px);
        }
        if matches!(field, Field::Curves(_)) {
            return self.pick_path(px);
        }
        let sel = hit.as_ref().and_then(|h| self.hit_to_sel(h));
        self.dialog_take(sel, px);
    }

    /// Does a face lie behind a sketch, against its normal? On its plane: does it look the same way?
    fn behind(&self, sketch: FeatureId, f: &FaceRef) -> bool {
        let frame = self.scene.as_ref().and_then(|s| s.sketches.get(&sketch)).map(|s| s.frame);
        let (Some(fr), Some(h)) = (frame, f.hint) else { return false };
        let way = (h.point - fr.origin).dot(fr.z());
        if way.abs() > 1e-6 { way < 0.0 } else { h.dir.dot(fr.z()) > 0.0 }
    }

    /// Is it part of a body the open dialog's feature itself makes (its preview)?
    fn own_result(&self, s: &Sel) -> bool {
        let Some(d) = &self.dialog else { return false };
        let own = d.edit.unwrap_or(FeatureId(self.doc.next_feature));
        // where a body is asked for, a new face on it still means the body
        let whole = matches!(d.field, Field::Body | Field::Bodies | Field::Targets | Field::Tools) && !(d.field == Field::Tools && matches!(d.kind, FeatureKind::Hole { .. }));
        let made = |name: &str| !whole && name.split('&').any(|n| n.starts_with(&format!("{own}:")));
        match s {
            Sel::Face { body, name, .. } | Sel::Edge { body, name, .. } => body.0 == own || made(name),
            Sel::Body(body) => body.0 == own,
            _ => false,
        }
    }

    /// A chosen flange edge clicked again is the line where the flange now starts.
    fn flanged_again(&mut self, s: &Sel) -> bool {
        let Sel::Edge { body, hint, .. } = s else { return false };
        if !self.own_result(s) {
            return false;
        }
        let Some(Dialog { kind: FeatureKind::EdgeFlange { edge, also, .. }, field: Field::AxisEdge, .. }) = &mut self.dialog else { return false };
        let on = |e: &EdgeRef| e.body == *body && e.hint.is_some_and(|h| h.dir.cross(hint.dir).length() < 1e-4 && (h.point - hint.point).cross(hint.dir).length() < 1e-3);
        if let Some(i) = also.iter().position(on) {
            also.remove(i);
        } else if on(edge) && !also.is_empty() {
            *edge = also.remove(0);
        } else {
            return false;
        }
        self.want += 1;
        true
    }

    /// A body clicked in the browser while a dialog is open: it goes to the dialog, as one
    /// clicked in the view does. Whether the dialog was asking for something.
    fn dialog_body(&mut self, b: BodyId) -> bool {
        let asking = self.dialog.as_ref().is_some_and(|d| !matches!(d.field, Field::None | Field::Profiles));
        if asking && self.own_result(&Sel::Body(b)) {
            self.info("That is what this feature makes: it cannot also be made from it.");
        } else if asking {
            self.dialog_take(Some(Sel::Body(b)), DVec2::ZERO);
        }
        asking
    }

    /// Gives what was picked to the dialog's active field.
    fn dialog_take(&mut self, sel: Option<Sel>, px: DVec2) {
        let Some(field) = self.dialog.as_ref().map(|d| d.field) else { return };
        let surface = match &sel {
            Some(Sel::Face { body, name, hint }) => Some(self.surface_of(FaceRef { body: *body, name: name.clone(), hint: Some(hint.clone()) })),
            Some(Sel::Body(b)) => Some(SplitTool::Body(*b)),
            _ => None,
        };
        let scene = self.scene.as_deref();
        if matches!(field, Field::Spot(_)) {
            if let Some(on) = align_pick(sel, scene) {
                self.land(on);
            }
            return;
        }
        if self.hole_take(&sel) {
            return;
        }
        // the first face says which way a new emboss goes
        if field == Field::Faces
            && let Some(Sel::Face { body, name, hint }) = &sel
            && let Some(Dialog { kind: FeatureKind::Emboss { sketch, faces, .. }, edit: None, .. }) = &self.dialog
            && faces.is_empty()
        {
            let way = self.behind(*sketch, &FaceRef { body: *body, name: name.clone(), hint: Some(*hint) });
            if let Some(Dialog { kind: FeatureKind::Emboss { flip, .. }, .. }) = &mut self.dialog {
                *flip = way;
            }
        }
        let scene = self.scene.as_deref();
        let d = self.dialog.as_mut().unwrap();
        let toggle = |v: &mut Vec<BodyId>, b: BodyId| {
            if let Some(i) = v.iter().position(|x| *x == b) {
                v.remove(i);
            } else {
                v.push(b);
            }
        };
        let body_of = |s: &Option<Sel>| match s {
            Some(Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Body(body)) => Some(*body),
            _ => None,
        };
        // a new shape or text put on a flat face: built where it was clicked, joined to that body
        if field == Field::PlaneFace
            && d.edit.is_none()
            && let Some(Sel::Face { body, name, hint }) = &sel
        {
            let at = clicked_place(&FaceRef { body: *body, name: name.clone(), hint: Some(*hint) });
            match &mut d.kind {
                FeatureKind::SurfacePrimitive { origin, .. } => *origin = at,
                FeatureKind::Primitive { origin, op, targets, .. } => {
                    *origin = at;
                    (*op, *targets) = (BodyOp::Join, vec![*body]);
                }
                FeatureKind::Text { position, op, targets, .. } => {
                    *position = [at[0].clone(), at[1].clone()];
                    (*op, *targets) = (BodyOp::Join, vec![*body]);
                }
                _ => {}
            }
        }
        let outlines = matches!(d.kind, FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. });
        let chained = self.ui_cfg.tangent_chain && !matches!(d.kind, FeatureKind::Untrim { .. });
        let own = format!("{}:", d.edit.unwrap_or(FeatureId(self.doc.next_feature)));
        match (&mut d.kind, field) {
            (
                FeatureKind::Sweep {
                    sketch, profiles, ..
                }
                | FeatureKind::Coil {
                    sketch, profiles, ..
                }
                | FeatureKind::Rest { sketch, profiles, .. }
                | FeatureKind::Emboss { sketch, profiles, .. }
                | FeatureKind::Patch { sketch, profiles },
                Field::Profiles,
            ) => {
                let Some(sc) = scene else { return };
                let Some(ss) = sc.sketches.get(sketch) else {
                    return;
                };
                let (o, dir) = self.cam.ray(px, self.viewport_size);
                let n = ss.frame.z();
                let den = dir.dot(n);
                if den.abs() < 1e-9 {
                    return;
                }
                let p = ss
                    .frame
                    .to_local(o + dir * ((ss.frame.origin - o).dot(n) / den));
                // the smallest region containing the point
                let mut best: Option<(f64, String)> = None;
                for r in &ss.regions {
                    if construct_sketch::profile::point_in_polygon([p.x, p.y], &r.outer.polygon())
                        && !r.holes.iter().any(|h| {
                            construct_sketch::profile::point_in_polygon([p.x, p.y], &h.polygon())
                        })
                        && best.as_ref().is_none_or(|(a, _)| r.area < *a)
                    {
                        best = Some((r.area, r.key.clone()));
                    }
                }
                if let Some((_, k)) = best {
                    if profiles.is_empty() {
                        profiles.push(k);
                    } else if let Some(i) = profiles.iter().position(|x| *x == k) {
                        profiles.remove(i);
                    } else {
                        profiles.push(k);
                    }
                }
            }
            (
                FeatureKind::Extrude { targets, .. }
                | FeatureKind::Revolve { targets, .. }
                | FeatureKind::Hole { targets, .. }
                | FeatureKind::Loft { targets, .. }
                | FeatureKind::Sweep { targets, .. }
                | FeatureKind::Coil { targets, .. }
                | FeatureKind::Thicken { targets, .. }
                | FeatureKind::Text { targets, .. },
                Field::Targets,
            ) => {
                if let Some(b) = body_of(&sel) {
                    toggle(targets, b);
                }
            }
            (FeatureKind::Joint { along, .. }, Field::AxisEdge) => {
                if let Some(Sel::Edge { body, name, hint }) = sel {
                    *along = Some(EdgeRef { body, name, hint: Some(hint) });
                }
            }
            (FeatureKind::JoinByBend { a, b, .. } | FeatureKind::CornerClosure { a, b, .. }, f @ (Field::AxisEdge | Field::AxisEdge2)) => {
                if let Some(Sel::Edge { body, name, hint }) = sel {
                    *if f == Field::AxisEdge { a } else { b } = EdgeRef { body, name, hint: Some(hint) };
                }
            }
            (FeatureKind::Rip { along, .. }, f) => match (along, f, sel) {
                (RipAlong::Face(face), Field::Face, Some(Sel::Face { body, name, hint })) => *face = FaceRef { body, name, hint: Some(hint) },
                (RipAlong::Edge(edge), Field::AxisEdge, Some(Sel::Edge { body, name, hint })) => *edge = EdgeRef { body, name, hint: Some(hint) },
                (RipAlong::Points { from, to }, Field::AxisEdge | Field::AxisEdge2, Some(Sel::Edge { body, name, hint })) => {
                    let edge = EdgeRef { body, name, hint: Some(hint) };
                    if f == Field::AxisEdge {
                        from.edge = edge;
                        // the other end is what comes next
                        if to.edge.name.is_empty() {
                            to.edge.body = body;
                            d.field = Field::AxisEdge2;
                        }
                    } else {
                        to.edge = edge;
                    }
                }
                _ => {}
            },
            (FeatureKind::EdgeFlange { edge, also, .. }, Field::AxisEdge) => {
                if let Some(Sel::Edge { body, name, hint }) = sel {
                    let same = |e: &EdgeRef| e.body == body && e.name == name;
                    if same(edge) {
                        // the last one stays
                        if !also.is_empty() {
                            *edge = also.remove(0);
                        }
                    } else if let Some(i) = also.iter().position(same) {
                        also.remove(i);
                    } else {
                        also.push(EdgeRef { body, name, hint: Some(hint) });
                    }
                }
            }
            (FeatureKind::Fillet { edges, how, .. }, Field::Edges | Field::RoundSet(_)) if !how.sets.is_empty() => {
                roundui::pick(edges, how, field, roundui::clicked(scene, sel, &own, chained));
            }
            (
                FeatureKind::Fillet { edges, .. }
                | FeatureKind::Chamfer { edges, .. }
                | FeatureKind::BoundaryPatch { edges, .. }
                | FeatureKind::Extend { edges, .. }
                | FeatureKind::Ruled { edges, .. }
                | FeatureKind::Untrim { edges, .. },
                Field::Edges,
            ) => {
                // a face stands for the edges round it, as when it is selected beforehand
                if outlines
                    && let Some(Sel::Face { body, name, .. }) = &sel
                    && let Some(sc) = scene
                {
                    // not the edges its own preview made
                    let mut all = face_outline(sc, *body, name);
                    all.retain(|e| !e.name.split('&').any(|n| n.starts_with(&own)));
                    let has = |v: &[EdgeRef], e: &EdgeRef| v.iter().any(|x| x.body == e.body && x.name == e.name);
                    if all.iter().all(|e| has(edges, e)) {
                        edges.retain(|e| !has(&all, e));
                    } else {
                        for e in all {
                            if !has(edges, &e) {
                                edges.push(e);
                            }
                        }
                    }
                }
                if let Some(Sel::Edge { body, name, hint }) = sel {
                    let e = EdgeRef { body, name, hint: Some(hint) };
                    chain::toggle(edges, scene.filter(|_| chained).map_or_else(|| vec![e.clone()], |s| chain::of(s, &e)));
                }
            }
            (FeatureKind::Blend { from, to, .. }, Field::Edges | Field::Edges2) => {
                if let Some(Sel::Edge { body, name, hint }) = sel {
                    let e = EdgeRef { body, name, hint: Some(hint) };
                    let all = scene.filter(|_| chained).map_or_else(|| vec![e.clone()], |s| chain::of(s, &e));
                    blendui::pick(from, to, &mut d.field, all);
                }
            }
            (
                FeatureKind::Shell {
                    body: sb,
                    open_faces,
                    ..
                },
                Field::OpenFaces,
            ) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    if open_faces.is_empty() {
                        *sb = body;
                    }
                    if body == *sb {
                        match open_faces.iter().position(|f| f.name == name) {
                            Some(i) => {
                                open_faces.remove(i);
                            }
                            None => open_faces.push(FaceRef {
                                body,
                                name,
                                hint: Some(hint),
                            }),
                        }
                    }
                }
            }
            (FeatureKind::Combine { target, .. }, Field::Target) => {
                if let Some(b) = body_of(&sel) {
                    *target = b;
                }
            }
            (FeatureKind::BoundaryFill { tools, .. }, Field::Tools) => {
                if let Some(b) = body_of(&sel) {
                    toggle(tools, b);
                }
            }
            (FeatureKind::BoundaryFill { targets, .. }, Field::Targets) => {
                if let Some(b) = body_of(&sel) {
                    toggle(targets, b);
                }
            }
            (FeatureKind::BoundaryFill { planes, .. }, Field::PlaneFace) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    let p = PlaneRef::Face(FaceRef { body, name, hint: Some(hint) });
                    match planes.iter().position(|q| matches!((q, &p), (PlaneRef::Face(a), PlaneRef::Face(b)) if a.body == b.body && a.name == b.name)) {
                        Some(i) => {
                            planes.remove(i);
                        }
                        None => planes.push(p),
                    }
                }
            }
            (FeatureKind::Combine { tools, target, .. }, Field::Tools) => {
                if let Some(b) = body_of(&sel)
                    && b != *target
                {
                    toggle(tools, b);
                }
            }
            // a component comes and goes whole
            (FeatureKind::OccurrencePattern { bodies, .. }, Field::Bodies) => {
                if let Some(b) = body_of(&sel) {
                    let group = self.doc.rigid_group(b);
                    if bodies.contains(&b) {
                        bodies.retain(|x| !group.contains(x));
                    } else {
                        bodies.retain(|x| !group.contains(x));
                        bodies.extend(group);
                    }
                }
            }
            (
                FeatureKind::Move { bodies, .. }
                | FeatureKind::Occurrence { bodies, .. }
                | FeatureKind::Mirror { bodies, .. }
                | FeatureKind::Pattern { bodies, .. },
                Field::Bodies,
            ) => {
                if let Some(b) = body_of(&sel) {
                    toggle(bodies, b);
                }
            }
            (
                FeatureKind::Mirror { plane, .. }
                | FeatureKind::FeatureMirror { plane, .. }
                | FeatureKind::OccurrencePattern { kind: PatternKind::Mirror { plane }, .. }
                | FeatureKind::ConstructionPattern { kind: PatternKind::Mirror { plane }, .. }
                | FeatureKind::ConstructionPlane { base: plane, .. },
                Field::PlaneFace,
            )
            | (FeatureKind::Form { plane, .. } | FeatureKind::Primitive { plane, .. } | FeatureKind::Custom { on: plane, .. } | FeatureKind::SurfacePrimitive { plane, .. }, Field::PlaneFace) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    *plane = PlaneRef::Face(FaceRef {
                        body,
                        name,
                        hint: Some(hint),
                    });
                }
            }
            (
                FeatureKind::ConstructionPlaneBy { def: PlaneDef::Midplane(plane, _) }
                | FeatureKind::ConstructionAxis { def: AxisDef::PlanesIntersect(plane, _) },
                Field::PlaneFace,
            ) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    *plane = PlaneRef::Face(FaceRef { body, name, hint: Some(hint) });
                }
            }
            (
                FeatureKind::SilhouetteSplit { along: axis, .. }
                | FeatureKind::Ruled { way: RuledWay::Along(axis), .. }
                | FeatureKind::SplitFace { way: CurveWay::Along(axis), .. }
                | FeatureKind::ConstructionAxis { def: AxisDef::Along(axis) }
                | FeatureKind::ConstructionPlaneBy { def: PlaneDef::AtAngle { axis, .. } },
                Field::AxisEdge,
            ) => {
                if let Some(Sel::Edge { body, name, hint }) = sel {
                    *axis = AxisRef::Edge(EdgeRef { body, name, hint: Some(hint) });
                }
            }
            (
                FeatureKind::Pattern { kind: PatternKind::Linear { second: Some(PatternRows { axis, .. }), .. }, .. }
                | FeatureKind::OccurrencePattern { kind: PatternKind::Linear { second: Some(PatternRows { axis, .. }), .. }, .. }
                | FeatureKind::ConstructionPattern { kind: PatternKind::Linear { second: Some(PatternRows { axis, .. }), .. }, .. }
                | FeatureKind::FeaturePattern { kind: PatternKind::Linear { second: Some(PatternRows { axis, .. }), .. }, .. },
                Field::AxisEdge2,
            ) => {
                if let Some(Sel::Edge { body, name, hint }) = sel {
                    *axis = AxisRef::Edge(EdgeRef { body, name, hint: Some(hint) });
                }
            }
            (FeatureKind::Revolve { axis, .. }, Field::AxisEdge)
            | (
                FeatureKind::Pattern {
                    kind: PatternKind::Linear { axis, .. } | PatternKind::Circular { axis, .. },
                    ..
                }
                | FeatureKind::OccurrencePattern {
                    kind: PatternKind::Linear { axis, .. } | PatternKind::Circular { axis, .. },
                    ..
                }
                | FeatureKind::ConstructionPattern {
                    kind: PatternKind::Linear { axis, .. } | PatternKind::Circular { axis, .. },
                    ..
                }
                | FeatureKind::FeaturePattern {
                    kind: PatternKind::Linear { axis, .. } | PatternKind::Circular { axis, .. },
                    ..
                },
                Field::AxisEdge,
            ) => {
                if let Some(Sel::Edge { body, name, hint }) = sel {
                    *axis = AxisRef::Edge(EdgeRef {
                        body,
                        name,
                        hint: Some(hint),
                    });
                }
            }
            (FeatureKind::FeaturePattern { faces: Some(faces), body: on, .. } | FeatureKind::FeatureMirror { faces: Some(faces), body: on, .. }, Field::Faces) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    match faces.iter().position(|f| f.body == body && f.name == name) {
                        Some(i) => {
                            faces.remove(i);
                        }
                        None => {
                            // faces of one body: one on another starts again there
                            faces.retain(|f| f.body == body);
                            *on = body;
                            faces.push(FaceRef { body, name, hint: Some(hint) });
                        }
                    }
                }
            }
            (
                FeatureKind::Draft { faces, .. }
                | FeatureKind::PressPull { faces, .. }
                | FeatureKind::MoveFaces { faces, .. }
                | FeatureKind::DeleteFace { faces }
                | FeatureKind::Thicken { faces, .. }
                | FeatureKind::OffsetSurface { faces, .. }
                | FeatureKind::SplitFace { faces, .. }
                | FeatureKind::Untrim { faces, .. }
                | FeatureKind::Emboss { faces, .. }
                | FeatureKind::Fillet { how: construct_model::RoundHow { full: faces, .. }, .. },
                Field::Faces,
            ) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    match faces.iter().position(|f| f.body == body && f.name == name) {
                        Some(i) => {
                            faces.remove(i);
                        }
                        None => faces.push(FaceRef { body, name, hint: Some(hint) }),
                    }
                }
            }
            (FeatureKind::MeshEdit { body, op: MeshOp::CombineGroups { groups } | MeshOp::DeleteGroups { groups } }, Field::Faces) => {
                if let Some(Sel::Face { body: b, name, .. }) = sel
                    && b == *body
                    && let Some(g) = group_number(&name)
                {
                    match groups.iter().position(|x| *x == g) {
                        Some(i) => {
                            groups.remove(i);
                        }
                        None => groups.push(g),
                    }
                }
            }
            (FeatureKind::Sketch { projected, .. }, Field::Body) => {
                if let Some(b) = body_of(&sel) {
                    for p in projected {
                        if let ProjectRef::MeshSection { body, .. } = p {
                            *body = b;
                        }
                    }
                }
            }
            (FeatureKind::Sketch { plane, .. }, Field::PlaneFace) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    *plane = PlaneRef::Face(FaceRef { body, name, hint: Some(hint) });
                }
            }
            (FeatureKind::Extrude { extent: Extent::ToFace { face, .. }, .. }, Field::Face) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    *face = FaceRef { body, name, hint: Some(hint) };
                }
            }
            (FeatureKind::ReplaceFace { with, .. }, Field::Tools) => {
                if let Some(t) = surface {
                    *with = t;
                }
            }
            (FeatureKind::Lip { face: FaceRef { body, .. }, mate, .. }, Field::Body) | (FeatureKind::Snap { body, mate, .. }, Field::Tools) => {
                // clicking it again takes it out
                if let Some(b) = body_of(&sel).filter(|b| b != body) {
                    *mate = Some(b).filter(|b| *mate != Some(*b));
                }
            }
            (FeatureKind::Lip { face, .. } | FeatureKind::GeometricPattern { face, .. } | FeatureKind::Thread { face, .. } | FeatureKind::Unfold { face, .. } | FeatureKind::Bend { face, .. }, Field::Face) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    *face = FaceRef { body, name, hint: Some(hint) };
                }
            }
            (FeatureKind::ReplaceFace { face, also, .. }, Field::Face) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    let is = |f: &FaceRef| f.body == body && f.name == name;
                    if let Some(i) = also.iter().position(is) {
                        also.remove(i);
                    } else if !is(face) {
                        also.push(FaceRef { body, name, hint: Some(hint) });
                    } else if !also.is_empty() {
                        *face = also.remove(0);
                    }
                }
            }
            (FeatureKind::Align { body, with, .. }, Field::Bodies) => {
                if let Some(b) = body_of(&sel)
                    && b != *body
                {
                    toggle(with, b);
                }
            }
            (FeatureKind::Align { body: moving, with, from, to, .. }, Field::Face) => {
                if let Some(on) = align_pick(sel, scene)
                    && let Some(b) = on.body()
                {
                    *moving = b;
                    with.retain(|w| *w != b);
                    *from = on;
                    if to.name().is_empty() {
                        d.field = Field::ToFace;
                    }
                }
            }
            (
                FeatureKind::ConstructionPlaneBy { def: PlaneDef::Tangent { face, .. } }
                | FeatureKind::ConstructionAxis { def: AxisDef::ThroughFace(face) | AxisDef::NormalToFace(face) },
                Field::Face,
            ) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    *face = FaceRef { body, name, hint: Some(hint) };
                }
            }
            (FeatureKind::Align { to, .. }, Field::ToFace) => {
                if let Some(on) = align_pick(sel, scene) {
                    *to = on;
                }
            }
            (FeatureKind::Scale { bodies, .. } | FeatureKind::Stitch { bodies, .. } | FeatureKind::Repair { bodies, .. }, Field::Bodies) => {
                if let Some(b) = body_of(&sel) {
                    toggle(bodies, b);
                }
            }
            (FeatureKind::Joint { on_moving: o, target, .. }, Field::JointA) => {
                if let Some(on) = align_pick(sel, scene) {
                    *o = JointOrigin::On(on);
                    if matches!(target, JointOrigin::Point(_)) {
                        d.field = Field::JointB;
                    }
                }
            }
            (FeatureKind::Joint { target: o, .. }, Field::JointB) => {
                if let Some(on) = align_pick(sel, scene) {
                    *o = JointOrigin::On(on);
                }
            }
            (FeatureKind::Joint { moving: body, .. } | FeatureKind::Constrain { moving: body, .. }, Field::Body) => {
                if let Some(b) = body_of(&sel) {
                    *body = b;
                }
            }
            (FeatureKind::Constrain { constraints, .. }, Field::ConA(i) | Field::ConB(i)) => {
                let g = match sel {
                    Some(Sel::Face { body, name, hint }) => Some(GeoRef::Face(FaceRef { body, name, hint: Some(hint) })),
                    Some(Sel::Edge { body, name, hint }) => Some(GeoRef::Edge(EdgeRef { body, name, hint: Some(hint) })),
                    _ => None,
                };
                if let (Some(g), Some(c)) = (g, constraints.get_mut(i as usize)) {
                    if matches!(field, Field::ConA(_)) {
                        c.a = g;
                    } else {
                        c.b = g;
                    }
                }
            }
            (FeatureKind::SplitFace { by: Some(FaceCutter::Face { face: f, .. }), .. } | FeatureKind::Split { tool: Some(SplitTool::Face(f)), .. }, Field::Tools) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    *f = FaceRef { body, name, hint: Some(hint) };
                }
            }
            (FeatureKind::SplitFace { by: Some(FaceCutter::Body(body)), .. } | FeatureKind::Split { tool: Some(SplitTool::Body(body)), .. } | FeatureKind::Trim { tool: TrimTool::Body(body), .. }, Field::Tools) => {
                if let Some(b) = body_of(&sel) {
                    *body = b;
                }
            }
            // a click on another surface trims by it, on a flat face of a solid by its plane
            (FeatureKind::Trim { body, tool, .. }, Field::PlaneFace) if matches!(&surface, Some(SplitTool::Body(b)) if b != body) => {
                if let Some(SplitTool::Body(b)) = surface {
                    *tool = TrimTool::Body(b);
                    d.field = Field::Tools;
                }
            }
            (FeatureKind::Trim { body, .. }, Field::PlaneFace | Field::Tools) if body_of(&sel) == Some(*body) => {}
            (FeatureKind::Trim { tool: TrimTool::Plane(plane), .. }, Field::PlaneFace) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    *plane = PlaneRef::Face(FaceRef { body, name, hint: Some(hint) });
                }
            }
            (
                FeatureKind::Split { body, .. }
                | FeatureKind::SilhouetteSplit { body, .. }
                | FeatureKind::Boss { body, .. }
                | FeatureKind::Rest { body, .. }
                | FeatureKind::Snap { body, .. }
                | FeatureKind::Rib { body, .. }
                | FeatureKind::OffsetBody { body, .. }
                | FeatureKind::ReverseNormal { body }
                | FeatureKind::FeaturePattern { body, .. }
                | FeatureKind::FeatureMirror { body, .. }
                | FeatureKind::MeshEdit { body, .. }
                | FeatureKind::MeshToBrep { body, .. }
                | FeatureKind::Trim { body, .. }
                | FeatureKind::Unstitch { body },
                Field::Body,
            ) => {
                if let Some(b) = body_of(&sel) {
                    *body = b;
                }
            }
            (FeatureKind::SplitFace { by: Some(FaceCutter::Plane(plane)), .. } | FeatureKind::Draft { plane, .. } | FeatureKind::Split { plane, .. } | FeatureKind::Text { plane, .. } | FeatureKind::MeshEdit { op: MeshOp::PlaneCut { plane, .. }, .. }, Field::PlaneFace) => {
                if let Some(Sel::Face { body, name, hint }) = sel {
                    *plane = PlaneRef::Face(FaceRef { body, name, hint: Some(hint) });
                }
            }
            (FeatureKind::Coil { axis, .. }, Field::AxisEdge) => {
                if let Some(Sel::Edge { body, name, hint }) = sel {
                    *axis = AxisRef::Edge(EdgeRef { body, name, hint: Some(hint) });
                }
            }
            _ => return,
        }
        self.want += 1;
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        let (rect, resp) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let size = DVec2::new(rect.width().max(1.0) as f64, rect.height().max(1.0) as f64);
        self.viewport_size = size;
        self.raytrace.follow(&self.doc, &mut self.cam);
        let local = |p: Pos2| DVec2::new((p.x - rect.min.x) as f64, (p.y - rect.min.y) as f64);
        let (scroll, modifiers, pointer, primary_down, middle_down, secondary_down, delta) = ui
            .input(|i| {
                (
                    i.smooth_scroll_delta().y,
                    i.modifiers,
                    self.shot.as_ref().and_then(|s| s.hover).or(i.pointer.hover_pos()),
                    i.pointer.primary_down(),
                    i.pointer.middle_down(),
                    i.pointer.secondary_down(),
                    i.pointer.delta(),
                )
            });
        // nothing lights up behind a window or a menu
        let seen = pointer.filter(|p| self.shot.as_ref().is_some_and(|s| s.hover.is_some()) || ui.ctx().layer_id_at(*p).is_none_or(|l| l == ui.layer_id()));
        let ev = self
            .scene
            .as_ref()
            .map(|s| s.params.clone())
            .unwrap_or_default();
        // navigation: middle-drag orbit (shift: pan; the other way round if so chosen), right-drag pan, wheel zoom; left-drag orbits when nothing else uses it
        if resp.hovered()
            && scroll != 0.0
            && let Some(p) = pointer
        {
            self.cam
                .zoom_at(self.ui_cfg.zoom_by(scroll), local(p), size);
        }
        let sketch_drag = self.sketch.as_ref().is_some_and(|s| s.drag.is_some());
        // a left-drag that starts on empty space draws a selection window (Fusion), unless
        // the user chose left-drag orbiting
        let free = self.sketch.is_none() && self.dialog.is_none() && !self.pick_sketch_plane && !self.measuring.on && self.select.boundary.is_none();
        if resp.drag_started_by(egui::PointerButton::Primary)
            && free
            && self.ui_cfg.window_select
            && let Some(from) = ui.input(|i| i.pointer.press_origin())
        {
            match self.ui_cfg.sel_mode {
                // loops and painting start anywhere, boxes on empty space
                select::FREEFORM => self.select.path = vec![local(from)],
                select::PAINT => {
                    if !(modifiers.shift || modifiers.ctrl) {
                        self.sel.clear();
                    }
                    self.select.paint = Some(local(from));
                }
                _ if self.hover.is_none() => self.win_start = Some(from),
                _ => {}
            }
        }
        let drawing = self.win_start.is_some() || self.select.paint.is_some() || !self.select.path.is_empty();
        if let Some(p) = pointer.filter(|_| primary_down) {
            if self.select.path.last().is_some_and(|l| l.distance(local(p)) >= 3.0) {
                self.select.path.push(local(p));
            }
            self.paint_to(local(p), size);
        }
        if resp.dragged() {
            let (dx, dy) = (delta.x as f64, delta.y as f64);
            if middle_down && modifiers.shift == self.ui_cfg.middle_pans
                || (primary_down && self.sketch.is_none() && !sketch_drag && !drawing)
            {
                self.cam.orbit(dx, dy);
            } else if middle_down || secondary_down {
                self.cam.pan(dx, dy, size.y);
            }
        }
        // a running render holds the view where it started
        if let Some(c) = self.raytrace.session.as_ref().filter(|s| s.running).map(|s| s.cam) {
            self.cam = c;
        }
        if let Some(a) = self.win_start
            && (resp.drag_stopped() || !primary_down)
        {
            self.win_start = None;
            if let Some(b) = pointer {
                self.select_region(&pick::Region::window(local(a), local(b)), size, modifiers);
            }
        }
        if resp.drag_stopped() || !primary_down {
            self.select.paint = None;
            let path = std::mem::take(&mut self.select.path);
            if path.len() > 2 {
                self.select_region(&pick::Region::freeform(path), size, modifiers);
            }
        }
        self.over_feature = None;
        self.over_part = None;
        self.over_vertex = None;
        self.over_land = None;
        // sketch interaction
        if self.sketch.is_some() && self.project_mode {
            self.hover = seen.filter(|p| rect.contains(*p)).and_then(|p| {
                let lp = local(p);
                let s = self.scene.as_ref()?;
                pick::pick_edge(s, &self.cam, lp, size, 6.0).or_else(|| {
                    let (o, d) = self.cam.ray(lp, size);
                    pick::pick_face(s, o, d)
                })
            });
            if resp.clicked() {
                let hit = self.hover.clone();
                let fid = self.sketch.as_ref().map(|se| se.fid);
                let r = match hit.as_ref().and_then(|h| self.hit_to_sel(h)) {
                    Some(Sel::Face { body, name, hint }) => Some(ProjectRef::Face(FaceRef { body, name, hint: Some(hint) })),
                    Some(Sel::Edge { body, name, hint }) => Some(ProjectRef::Edge(EdgeRef { body, name, hint: Some(hint) })),
                    _ => None,
                };
                if let (Some(fid), Some(r)) = (fid, r)
                    && let Some(FeatureKind::Sketch { plane, sketch, mut projected }) = self.doc.feature(fid).map(|f| f.kind.clone())
                {
                    if !projected.contains(&r) {
                        projected.push(r);
                        self.apply(Command::EditFeature { id: fid, kind: FeatureKind::Sketch { plane, sketch, projected } });
                    }
                }
            }
        } else if let Some(se) = &mut self.sketch {
            if resp.drag_started_by(egui::PointerButton::Primary)
                && let Some(p) = ui.input(|i| i.pointer.press_origin())
            {
                se.begin_drag(&self.cam, size, local(p));
            }
            if resp.dragged_by(egui::PointerButton::Primary)
                && let Some(p) = pointer
            {
                se.drag_to(&self.cam, size, local(p), &ev);
            }
            if resp.drag_stopped() {
                se.drag = None;
            }
            if resp.clicked()
                && let Some(p) = resp.interact_pointer_pos()
            {
                if let Some(cid) = sketcher::pick_constraint(se, &self.cam, size, local(p)) {
                    if !modifiers.shift {
                        se.sel.clear();
                    }
                    se.sel.insert(cid);
                    if let Some(v) = se.sketch.constraint(cid).and_then(|c| c.kind.value_text()) {
                        se.dim_edit = Some((cid, v.to_string()));
                    }
                } else {
                    se.click(&self.cam, size, local(p), modifiers.shift, &ev);
                }
            }
            if resp.secondary_clicked() {
                se.chain = None;
                se.clicks.clear();
            }
        } else {
            // hover + pick
            if resp.secondary_clicked() && self.dialog.is_none() {
                self.radial = resp.interact_pointer_pos();
            }
            self.hover = seen.filter(|p| rect.contains(*p)).and_then(|p| {
                let lp = local(p);
                let s = self.scene.as_ref()?;
                if self.dialog.is_none() {
                    return self.free_hit(lp, size);
                }
                let edge_first = matches!(
                    self.dialog.as_ref().map(|d| d.field),
                    Some(Field::Edges | Field::Edges2 | Field::RoundSet(_) | Field::AxisEdge | Field::AxisEdge2 | Field::JointA | Field::JointB | Field::Spot(_))
                ) || self.dialog.as_ref().is_some_and(|d| d.field == Field::Tools && matches!(d.kind, FeatureKind::Hole { .. })) || self.dialog.as_ref().is_some_and(|d| matches!(d.kind, FeatureKind::Align { .. }));
                let e = if edge_first {
                    pick::pick_edge(s, &self.cam, lp, size, 6.0)
                } else {
                    None
                };
                e.or_else(|| {
                    let (o, d) = self.cam.ray(lp, size);
                    pick::pick_face(s, o, d)
                })
            });
            let idle = free && !drawing && self.sim.pick.is_none() && self.looks.brush.is_none();
            self.over_vertex = seen.filter(|p| idle && rect.contains(*p)).and_then(|p| self.free_vertex(local(p), size));
            if self.over_vertex.is_some() {
                self.hover = None;
            }
            if let Some((sketch, curve)) = seen.filter(|p| rect.contains(*p)).and_then(|p| self.path_curve(local(p))) {
                self.over_part = Some(Sel::Sketched { sketch, part: Part::Curve(curve) });
                self.hover = None;
            }
            self.over_land = None;
            let wanted = self.wanted();
            if let (Some(w), Some(p)) = (&wanted, seen.filter(|p| rect.contains(*p))) {
                self.seek(w, local(p), size);
            }
            if let Some(p) = seen.filter(|p| idle && self.over_vertex.is_none() && rect.contains(*p)).map(local) {
                // a point or line of a sketch, a whole sketch, a profile, then a plane
                self.over_part = self.free_part(p, size, &self.hover);
                if self.over_part.is_none() {
                    self.over_feature = self.free_feature(p, size, &self.hover);
                    let plane = |f: &FeatureId| self.scene.as_ref().is_some_and(|s| !s.points.contains_key(f) && !s.sketches.contains_key(f));
                    if self.over_feature.as_ref().is_none_or(plane) {
                        self.over_part = self.free_profile(p, size, &self.hover);
                    }
                }
                if self.over_part.is_some() {
                    self.over_feature = None;
                    self.hover = None;
                }
            }
            if resp.clicked()
                && let Some(p) = resp.interact_pointer_pos()
            {
                let hit = self.hover.clone();
                let plane = if self.wants_plane() { self.seen_plane(local(p), size) } else { None };
                if plane.is_some_and(|x| self.take_plane(x.0)) {
                } else if let Some((on, _)) = self.over_land.take() {
                    self.land(on);
                } else if wanted.is_some() && self.over_vertex.is_some() {
                    let corner = self.over_vertex.take();
                    self.dialog_take(corner, local(p));
                } else if self.pick_sketch_plane {
                    if let Some(Hit::Face { point, normal, .. }) = &hit
                        && let Some(Sel::Face { body, name, hint }) =
                            hit.as_ref().and_then(|h| self.hit_to_sel(h))
                    {
                        let fr = construct_model::engine::face_frame(*point, *normal);
                        self.begin_sketch(
                            PlaneRef::Face(FaceRef {
                                body,
                                name,
                                hint: Some(hint),
                            }),
                            fr,
                        );
                    }
                } else if self.measuring.on {
                    self.measure_click(&hit, local(p), size);
                } else if self.form_open() && self.dialog.as_ref().is_some_and(|d| d.field == Field::None) {
                    self.form_click(local(p), size, resp.double_clicked(), modifiers.shift || modifiers.ctrl);
                } else if self.dialog.is_some() {
                    self.dialog_pick(hit, local(p));
                } else if self.select.boundary.is_some() {
                    self.bound_click(&hit);
                } else if self.sim_click(&hit) || self.mills_click(&hit) || self.look_click(&hit) {
                } else if let Some(x) = self.over_part.take() {
                    self.toggle_sel(x, modifiers.shift || modifiers.ctrl);
                } else if let Some(f) = self.over_feature {
                    self.toggle_sel(Sel::Feature(f), modifiers.shift || modifiers.ctrl);
                } else {
                    match self.over_vertex.clone().or_else(|| hit.as_ref().and_then(|h| self.hit_to_sel(h))) {
                        // a double-click selects the whole body
                        Some(s) => self.click_select(s, resp.double_clicked(), modifiers.shift || modifiers.ctrl),
                        None => {
                            if !modifiers.shift {
                                self.sel.clear();
                            }
                        }
                    }
                }
            }
        }

        // GPU draw
        self.rebuild_draw();
        let aspect = size.x / size.y;
        let vp = self.cam.view_proj(aspect).as_mat4();
        let eye = self.cam.eye().as_vec3();
        let light = (self.cam.eye_dir() + DVec3::new(0.3, 0.2, 0.8))
            .normalize()
            .as_vec3();
        self.viewport_rect = rect;
        self.mind_shadows(ui.ctx());
        paint_background(ui.painter(), rect, self.ui_cfg.background);
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            ViewportCallback {
                data: self.draw.clone(),
                top: self.top.clone(),
                stand: self.stand.clone(),
                vp,
                eye,
                light,
                style: crate::gpu::Style::from_u8(self.ui_cfg.visual_style),
                zebra: self.ui_cfg.zebra,
                finishes: self.ui_cfg.finishes,
                analysis: self.ui_cfg.analysis,
                ana: self.analysis_uniform(),
                extent: self.model_extent,
                flat: self.flat_view(),
                live: self.live_light(),
                shadows: self.shadows_now(),
                clock: self.clock.clone(),
            },
        ));

        self.paint_render(ui, rect);

        // overlays
        let painter = ui.painter().with_clip_rect(rect);
        // finished sketches stay visible (each can be hidden in the browser)
        if self.show_sketches
            && let Some(s) = &self.scene
        {
            for (fid, ss) in &s.sketches {
                let key = Arc::as_ptr(ss) as usize;
                if self.profile_tris.get(fid).is_none_or(|(k, _)| *k != key) {
                    self.profile_tris.insert(*fid, (key, Arc::new(sketcher::region_triangles(&ss.regions))));
                }
            }
        }
        if self.show_sketches
            && let Some(s) = &self.scene
        {
            let editing = self.sketch.as_ref().map(|se| se.fid);
            for (fid, ss) in &s.sketches {
                if Some(*fid) == editing || self.doc.hidden_sketches.contains(fid) {
                    continue;
                }
                let Some((_, tris)) = self.profile_tris.get(fid) else { continue };
                let mut m = egui::Mesh::default();
                let fill = Color32::from_rgba_unmultiplied(80, 150, 240, 38);
                for t in tris.iter() {
                    let q: Vec<Pos2> = t.iter().filter_map(|p| self.cam.project(ss.frame.to_world(DVec2::new(p[0], p[1])), size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32))).collect();
                    if q.len() == 3 {
                        let i = m.vertices.len() as u32;
                        for v in q {
                            m.colored_vertex(v, fill);
                        }
                        m.add_triangle(i, i + 1, i + 2);
                    }
                }
                painter.add(egui::Shape::mesh(m));
            }
            let to_px = |w: DVec3| self.cam.project(w, size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
            for (fid, ss) in &s.sketches {
                if Some(*fid) == editing || self.doc.hidden_sketches.contains(fid) {
                    continue;
                }
                let selected = self.over_feature == Some(*fid) || self.sel.iter().any(|x| matches!(x, Sel::Feature(f) if f == fid));
                for c in &ss.sketch.curves {
                    let pts: Vec<Pos2> = sketcher::curve_poly(&ss.sketch, c)
                        .iter()
                        .filter_map(|p| to_px(ss.frame.to_world(DVec2::new(p[0], p[1]))))
                        .collect();
                    let col = if selected {
                        Color32::from_rgb(255, 176, 60)
                    } else if c.construction {
                        Color32::from_rgba_unmultiplied(230, 150, 70, 150)
                    } else {
                        Color32::from_rgb(110, 175, 255)
                    };
                    if c.construction {
                        for w in pts.windows(2).step_by(2) {
                            painter.line_segment([w[0], w[1]], egui::Stroke::new(1.0, col));
                        }
                    } else {
                        painter.line(pts, egui::Stroke::new(if selected { 2.2 } else { 1.5 }, col));
                    }
                }
                for p in &ss.sketch.points {
                    let lone = !ss.sketch.curves.iter().any(|c| sketcher::curve_points(&c.geom).contains(&p.id));
                    if (lone || p.fixed)
                        && let Some(q) = to_px(ss.frame.to_world(DVec2::new(p.x, p.y)))
                    {
                        painter.circle_filled(q, 2.5, Color32::from_rgb(110, 175, 255));
                    }
                }
            }
        }
        if let Some(se) = &self.sketch {
            se.draw(
                &painter,
                &self.cam,
                size,
                rect.min,
                pointer.filter(|p| rect.contains(*p)).map(local),
            );
        } else if let (Some(s), Some(d)) = (&self.scene, &self.dialog) {
            // profiles of the sketch being extruded/revolved
            if let FeatureKind::Extrude {
                sketch, profiles, ..
            }
            | FeatureKind::Revolve {
                sketch, profiles, ..
            }
            | FeatureKind::Sweep {
                sketch, profiles, ..
            }
            | FeatureKind::Coil {
                sketch, profiles, ..
            }
            | FeatureKind::Rest { sketch, profiles, .. }
            | FeatureKind::Emboss { sketch, profiles, .. }
            | FeatureKind::Patch { sketch, profiles } = &d.kind
                && let Some(ss) = s.sketches.get(sketch)
            {
                for r in &ss.regions {
                    let on = profiles.is_empty() || profiles.contains(&r.key);
                    let col = if on {
                        Color32::from_rgb(255, 160, 40)
                    } else {
                        Color32::from_rgb(120, 170, 255)
                    };
                    for lp in std::iter::once(&r.outer).chain(r.holes.iter()) {
                        let mut pts: Vec<Pos2> = lp
                            .polygon()
                            .iter()
                            .filter_map(|p| {
                                self.cam
                                    .project(ss.frame.to_world(DVec2::new(p[0], p[1])), size)
                                    .map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32))
                            })
                            .collect();
                        if let Some(f) = pts.first().copied() {
                            pts.push(f);
                        }
                        painter.line(pts, egui::Stroke::new(if on { 2.5 } else { 1.2 }, col));
                    }
                }
            }
        }
        self.measure_marks(&painter, rect, size);
        self.callout_canvas(ui, &painter, rect, size);
        self.extrude_handle(ui, &painter, rect, size);
        self.presspull_handle(ui, &painter, rect, size);
        self.move_handles(ui, &painter, rect, size);
        self.stage_handles(ui, &painter, rect, size);
        self.revolve_handle(ui, &painter, rect, size);
        self.cell_badges(ui, &painter, rect, size);
        self.copy_badges(ui, &painter, rect, size);
        self.blend_handle(ui, &painter, rect, size);
        self.shell_handle(ui, &painter, rect, size);
        self.section_handle(ui, &painter, rect, size);
        self.view_cube(ui, &painter, rect);
        self.nav_bar(ui, rect);
        if let Some(c) = self.raytrace.session.as_ref().filter(|s| s.running).map(|s| s.cam) {
            self.cam = c;
        }
        self.analysis_panel(ui, rect);
        let ptr = self.shot.as_ref().and_then(|s| s.hover).or(ui.input(|i| i.pointer.hover_pos()));
        if let (Some(a), Some(b)) = (self.win_start, ptr) {
            let r = egui::Rect::from_two_pos(a, b);
            if b.x >= a.x {
                // window: wholly-inside items, solid blue
                painter.rect(r, 0.0, Color32::from_rgba_unmultiplied(40, 120, 220, 40), egui::Stroke::new(1.0, Color32::from_rgb(80, 160, 255)), egui::StrokeKind::Inside);
            } else {
                // crossing: anything touched, dashed green
                painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(60, 190, 110, 36));
                let c = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                for w in c.windows(2) {
                    painter.extend(egui::Shape::dashed_line(&[w[0], w[1]], egui::Stroke::new(1.0, Color32::from_rgb(90, 220, 140)), 6.0, 4.0));
                }
            }
        }
        if self.select.path.len() > 1 {
            let at: Vec<Pos2> = self.select.path.iter().map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32)).collect();
            let back = [at[at.len() - 1], at[0]];
            if pick::turn(&self.select.path) >= 0.0 {
                let line = egui::Stroke::new(1.5, Color32::from_rgb(80, 160, 255));
                painter.add(egui::Shape::line(at, line));
                painter.line_segment(back, egui::Stroke::new(0.8, line.color));
            } else {
                let line = egui::Stroke::new(1.5, Color32::from_rgb(90, 220, 140));
                painter.extend(egui::Shape::dashed_line(&at, line, 6.0, 4.0));
                painter.extend(egui::Shape::dashed_line(&back, egui::Stroke::new(0.8, line.color), 6.0, 4.0));
            }
        }
        self.draw_vertices(&painter, rect, size);
        self.boundary_canvas(ui, &painter, rect, size);
        self.form_canvas(ui, &painter, rect, size);
        self.radial_menu(ui);
        self.feed_waiting();
        self.sim_arrows(&painter);
        self.generative_canvas(ui, &painter, rect, size);
        if let Some(t) = self.sim_prompt().or_else(|| self.mills_prompt()) {
            painter.text(rect.center_top() + egui::vec2(0.0, 18.0), egui::Align2::CENTER_CENTER, t, egui::FontId::proportional(15.0), Color32::from_rgb(255, 220, 120));
        }
        if let Some((_, what)) = &self.waiting {
            painter.text(
                rect.center_top() + egui::vec2(0.0, 18.0),
                egui::Align2::CENTER_CENTER,
                format!("{what}  (Esc cancels)"),
                egui::FontId::proportional(15.0),
                Color32::from_rgb(255, 220, 120),
            );
        }
        self.decal_outline(&painter, rect, size);
        self.light_marks(ui, &painter, rect, size);
        // construction planes that are selected, or would be by a click
        if let Some(s) = &self.scene {
            for (p, fr) in shown_planes(s, &self.doc, self.home_planes()) {
                let (PlaneRef::Construction(f) | PlaneRef::Copy(f, _)) = p else { continue };
                if self.over_feature == Some(f) || self.sel.contains(&Sel::Feature(f)) {
                    let c = plane_corners(&fr, f64::from(self.model_extent) / 2.0);
                    let at: Vec<Pos2> = c.iter().filter_map(|p| self.cam.project(*p, size)).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32)).collect();
                    if at.len() == 4 {
                        painter.add(egui::Shape::closed_line(at, egui::Stroke::new(2.0, Color32::from_rgb(255, 170, 60))));
                    }
                }
            }
        }
        // the construction plane a click would take
        if self.wants_plane()
            && let Some(q) = ui.ctx().pointer_hover_pos().filter(|q| rect.contains(*q))
            && let Some((_, fr)) = self.seen_plane(DVec2::new(f64::from(q.x - rect.min.x), f64::from(q.y - rect.min.y)), size)
        {
            let c = plane_corners(&fr, f64::from(self.model_extent) / 2.0);
            let at: Vec<egui::Pos2> = c.iter().filter_map(|p| self.cam.project(*p, size)).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32)).collect();
            if at.len() == 4 {
                painter.add(egui::Shape::closed_line(at, egui::Stroke::new(2.5, Color32::from_rgb(255, 170, 60))));
            }
        }
        if self.pick_sketch_plane {
            painter.text(
                rect.center_top() + egui::vec2(0.0, 18.0),
                egui::Align2::CENTER_CENTER,
                "Select a planar face or a construction plane, or one in the browser  (Esc cancels)",
                egui::FontId::proportional(15.0),
                Color32::from_rgb(255, 220, 120),
            );
        }
        if self.scene.is_none() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Computing…",
                egui::FontId::proportional(16.0),
                Color32::GRAY,
            );
        }
    }

    /// A Fusion-style arrow on the canvas that sets a distance by dragging. It starts at
    /// `base` (the geometry where it is now) along `dir`; dragging changes the value by how
    /// far the pointer moves along that line, from where the drag began (so it never jumps
    /// while the preview recomputes). Returns the new value while dragging.
    #[allow(clippy::too_many_arguments)]
    fn linear_handle(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2, key: &str, base: DVec3, dir: DVec3, value: f64, col: Color32, label: bool) -> Option<f64> {
        self.scaled_handle(ui, painter, rect, size, key, base, dir, value, col, label, 1.0)
    }

    /// `linear_handle` whose label says the value `times` over: the whole width for an arrow
    /// that moves half of it.
    #[allow(clippy::too_many_arguments)]
    fn scaled_handle(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2, key: &str, base: DVec3, dir: DVec3, value: f64, col: Color32, label: bool, times: f64) -> Option<f64> {
        let dir = dir.normalize_or_zero();
        if dir == DVec3::ZERO {
            return None;
        }
        // while dragging, draw from where the drag began, moved by the change so far
        let drag = self.handle_drag.as_ref().filter(|d| d.key == key).cloned();
        let base = match &drag {
            Some(d) => d.base + d.dir * (value - d.v0),
            None => base,
        };
        let to = |w: DVec3| self.cam.project(w, size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
        let b = to(base)?;
        // a fixed on-screen length: 70 px along the direction
        let probe = to(base + dir)?;
        let per = (probe - b).length() as f64;
        if per < 1e-6 {
            return None;
        }
        let t = to(base + dir * (70.0 / per))?;
        let handle = egui::Rect::from_center_size(t, egui::vec2(22.0, 22.0));
        let resp = ui.interact(handle, egui::Id::unique(("canvas-handle", key)), egui::Sense::drag());
        self.handle_rects.insert(key.to_string(), handle);
        let hot = resp.hovered() || resp.dragged();
        let c = if hot { Color32::from_rgb(255, 196, 90) } else { col };
        painter.line_segment([b, t], egui::Stroke::new(2.0, c));
        painter.circle(b, 3.0, c, egui::Stroke::NONE);
        let u = (t - b).normalized();
        let n = egui::vec2(-u.y, u.x);
        painter.add(egui::Shape::convex_polygon(vec![t + u * 9.0, t - u * 3.0 + n * 6.0, t - u * 3.0 - n * 6.0], c, egui::Stroke::new(1.0, Color32::from_rgb(20, 22, 28))));
        if label || hot {
            let text = format!("{} mm", fmt_step((value * times * 100.0).round() / 100.0));
            let galley = painter.layout_no_wrap(text, egui::FontId::proportional(12.5), Color32::from_rgb(235, 238, 244));
            let at = t + n * 16.0 + egui::vec2(6.0, -8.0);
            let bg = egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(6.0, 3.0));
            painter.rect_filled(bg, 4.0, Color32::from_rgba_unmultiplied(28, 30, 36, 230));
            painter.rect_stroke(bg, 4.0, egui::Stroke::new(1.0, c), egui::StrokeKind::Outside);
            painter.galley(at, galley, Color32::WHITE);
        }
        if hot {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let param = |cam: &crate::camera::Camera, p: egui::Pos2, base: DVec3| -> Option<f64> {
            let (o, v) = cam.ray(DVec2::new((p.x - rect.min.x) as f64, (p.y - rect.min.y) as f64), size);
            line_param_nearest_ray(base, dir, o, v)
        };
        if resp.drag_started()
            && let Some(p) = resp.interact_pointer_pos()
            && let Some(t0) = param(&self.cam, p, base)
        {
            self.handle_drag = Some(HandleDrag { key: key.to_string(), base, dir, side: DVec3::ZERO, v0: value, t0 });
            return None;
        }
        if resp.drag_stopped() {
            self.handle_drag = None;
            return None;
        }
        if resp.dragged()
            && let Some(d) = drag
            && let Some(p) = resp.interact_pointer_pos()
            && let Some(tt) = param(&self.cam, p, d.base)
        {
            return Some(snap_length(d.v0 + (tt - d.t0)));
        }
        None
    }

    /// A ring on the canvas that sets an angle by dragging its knob round `axis`. `side`
    /// reaches from `centre` to where the knob is at 0 degrees. Returns the new value in whole
    /// degrees while dragging. Not shown when the ring is seen edge on.
    #[allow(clippy::too_many_arguments)]
    fn angle_handle(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2, key: &str, centre: DVec3, axis: DVec3, side: DVec3, value: f64) -> Option<f64> {
        // while dragging, keep the ring where the drag began
        let drag = self.handle_drag.as_ref().filter(|d| d.key == key).cloned();
        let (centre, axis, side) = match &drag {
            Some(d) => (d.base, d.dir, d.side),
            None => (centre, axis.normalize_or_zero(), side),
        };
        if side.length() < 1e-9 {
            return None;
        }
        let (_, v) = self.cam.ray(self.cam.project(centre, size)?, size);
        if v.dot(axis).abs() < 0.05 && drag.is_none() {
            return None;
        }
        let at = |deg: f64| self.cam.project(centre + glam::DQuat::from_axis_angle(axis, deg.to_radians()) * side, size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
        let knob = at(value)?;
        let handle = egui::Rect::from_center_size(knob, egui::vec2(22.0, 22.0));
        let resp = ui.interact(handle, egui::Id::unique(("canvas-handle", key)), egui::Sense::drag());
        self.handle_rects.insert(key.to_string(), handle);
        let hot = resp.hovered() || resp.dragged();
        let c = if hot { Color32::from_rgb(255, 196, 90) } else { Color32::from_rgb(70, 165, 255) };
        let ring: Vec<egui::Pos2> = (0..=72).filter_map(|i| at(i as f64 * 5.0)).collect();
        painter.add(egui::Shape::line(ring, egui::Stroke::new(1.0, c.gamma_multiply(0.45))));
        // the angle turned so far
        let n = ((value.abs() / 5.0).ceil() as usize).clamp(1, 72);
        let arc: Vec<egui::Pos2> = (0..=n).filter_map(|i| at(value * i as f64 / n as f64)).collect();
        painter.add(egui::Shape::line(arc, egui::Stroke::new(2.5, c)));
        if let Some(z) = at(0.0) {
            painter.circle(z, 3.0, c, egui::Stroke::NONE);
        }
        painter.circle(knob, 6.5, c, egui::Stroke::new(1.0, Color32::from_rgb(20, 22, 28)));
        let galley = painter.layout_no_wrap(format!("{}°", fmt_step((value * 100.0).round() / 100.0)), egui::FontId::proportional(12.5), Color32::from_rgb(235, 238, 244));
        let to = knob + egui::vec2(16.0, -24.0);
        let bg = egui::Rect::from_min_size(to, galley.size()).expand2(egui::vec2(6.0, 3.0));
        painter.rect_filled(bg, 4.0, Color32::from_rgba_unmultiplied(28, 30, 36, 230));
        painter.rect_stroke(bg, 4.0, egui::Stroke::new(1.0, c), egui::StrokeKind::Outside);
        painter.galley(to, galley, Color32::WHITE);
        if hot {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let angle = |cam: &crate::camera::Camera, p: egui::Pos2| {
            let (o, v) = cam.ray(DVec2::new((p.x - rect.min.x) as f64, (p.y - rect.min.y) as f64), size);
            ring_angle(centre, axis, side, o, v)
        };
        if resp.drag_started()
            && let Some(p) = resp.interact_pointer_pos()
            && let Some(t0) = angle(&self.cam, p)
        {
            self.handle_drag = Some(HandleDrag { key: key.to_string(), base: centre, dir: axis, side, v0: value, t0 });
            return None;
        }
        if resp.drag_stopped() {
            self.handle_drag = None;
            return None;
        }
        if resp.dragged()
            && let Some(d) = drag
            && let Some(p) = resp.interact_pointer_pos()
            && let Some(t) = angle(&self.cam, p)
        {
            return Some(nearest_turn(d.v0 + t - d.t0, value));
        }
        None
    }

    /// Revolve: a knob on the circle the profile's centre travels.
    fn revolve_handle(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(d) = &self.dialog else { return };
        let FeatureKind::Revolve { angle, .. } = &d.kind else { return };
        let Some(sc) = &self.scene else { return };
        let id = d.edit.unwrap_or(FeatureId(self.doc.next_feature));
        let Some((o, dir, start)) = sc.status.get(&id).and_then(|s| s.spin) else { return };
        let Ok(val) = sc.params.eval_field(angle, construct_params::Dim::ANGLE) else { return };
        let centre = o + dir * (start - o).dot(dir);
        if let Some(nv) = self.angle_handle(ui, painter, rect, size, "revolve", centre, dir, start - centre, val.to_degrees()) {
            // 0 degrees makes nothing, and a full turn is the most there is
            let nv = if nv == 0.0 { 1.0 } else { nv.clamp(-360.0, 360.0) };
            let text = format!("{} deg", fmt_step(nv));
            if let Some(dl) = &mut self.dialog
                && let FeatureKind::Revolve { angle, .. } = &mut dl.kind
                && *angle != text
            {
                *angle = text;
                self.want += 1;
            }
        }
    }

    /// Press Pull: an arrow on the (first) face along its outward normal.
    fn presspull_handle(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(d) = &self.dialog else { return };
        let FeatureKind::PressPull { faces, distance } = &d.kind else { return };
        let Some(f) = faces.first().cloned() else { return };
        let Some(sc) = &self.scene else { return };
        let Ok(val) = sc.params.eval_field(distance, construct_params::Dim::LENGTH) else { return };
        let Some((c, n)) = face_centre_normal(sc, f.body, &f.name) else { return };
        if let Some(nv) = self.linear_handle(ui, painter, rect, size, "presspull", c, n, val, Color32::from_rgb(70, 165, 255), true) {
            let text = format!("{} mm", fmt_step(nv));
            if let Some(dl) = &mut self.dialog
                && let FeatureKind::PressPull { distance, .. } = &mut dl.kind
                && *distance != text
            {
                *distance = text;
                self.want += 1;
            }
        }
    }

    /// Fillet radius / chamfer distance: an arrow on the first edge's round (or bevel) face in
    /// the preview, pointing into the material; dragging it in makes the blend bigger.
    fn blend_handle(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(d) = &self.dialog else { return };
        let (edges, expr, key) = match &d.kind {
            FeatureKind::Fillet { edges, radius, how, .. } if how.kind == construct_model::RoundKind::Radius && how.full.is_empty() && d.field != Field::Faces => (edges, radius, "fillet"),
            FeatureKind::Chamfer { edges, distance, .. } => (edges, distance, "chamfer"),
            _ => return,
        };
        let Some(e) = edges.first().cloned() else { return };
        let id = d.edit.unwrap_or(FeatureId(self.doc.next_feature));
        let Some(sc) = &self.scene else { return };
        let Ok(val) = sc.params.eval_field(expr, construct_params::Dim::LENGTH) else { return };
        let face = format!("{id}:blend[{}]", e.name);
        // while dragging, the drag's own line is used, so a failed preview does not stop it
        let (c, n) = match face_centre_normal(sc, e.body, &face) {
            Some(x) => x,
            None if self.handle_drag.as_ref().is_some_and(|h| h.key == key) => {
                let h = self.handle_drag.as_ref().unwrap();
                (h.base, -h.dir)
            }
            None => return,
        };
        if let Some(nv) = self.linear_handle(ui, painter, rect, size, key, c, -n, val, Color32::from_rgb(70, 165, 255), true) {
            let nv = nv.max(0.1);
            let text = format!("{} mm", fmt_step(nv));
            if let Some(dl) = &mut self.dialog {
                let slot = match &mut dl.kind {
                    FeatureKind::Fillet { radius, .. } => radius,
                    FeatureKind::Chamfer { distance, .. } => distance,
                    _ => return,
                };
                if *slot != text {
                    *slot = text;
                    self.want += 1;
                }
            }
        }
    }

    /// Shell thickness: an arrow on the largest inner wall face in the preview, pointing into
    /// the hollow; dragging it in makes the walls thicker.
    fn shell_handle(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(d) = &self.dialog else { return };
        let FeatureKind::Shell { body, thickness, .. } = &d.kind else { return };
        let body = *body;
        let id = d.edit.unwrap_or(FeatureId(self.doc.next_feature));
        let Some(sc) = &self.scene else { return };
        let Ok(val) = sc.params.eval_field(thickness, construct_params::Dim::LENGTH) else { return };
        let dragging = self.handle_drag.as_ref().filter(|h| h.key == "shell").map(|h| (h.base, h.dir));
        let inner = shell_inner_wall(sc, body, id, val);
        let Some((c, n)) = inner.or(dragging) else { return };
        if let Some(nv) = self.linear_handle(ui, painter, rect, size, "shell", c, n, val, Color32::from_rgb(70, 165, 255), true) {
            let text = format!("{} mm", fmt_step(nv.max(0.1)));
            if let Some(dl) = &mut self.dialog
                && let FeatureKind::Shell { thickness, .. } = &mut dl.kind
                && *thickness != text
            {
                *thickness = text;
                self.want += 1;
            }
        }
    }

    /// Mesh Section: the cut drawn at its height, with an arrow that moves it.
    fn section_handle(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(d) = &self.dialog else { return };
        let (body, offset) = match &d.kind {
            FeatureKind::Sketch { projected, .. } => match projected.iter().find(|p| matches!(p, ProjectRef::MeshSection { .. })) {
                Some(ProjectRef::MeshSection { body, offset, .. }) => (body, offset),
                _ => return,
            },
            FeatureKind::MeshEdit { body, op: MeshOp::PlaneCut { offset, .. } } => (body, offset),
            _ => return,
        };
        let id = d.edit.unwrap_or(FeatureId(self.doc.next_feature));
        let Some(sc) = &self.scene else { return };
        let Ok(val) = sc.params.eval_field(offset, construct_params::Dim::LENGTH) else { return };
        let Some(frame) = sc.sketches.get(&id).map(|s| s.frame).or_else(|| sc.status.get(&id)?.plane) else { return };
        let (mut low, mut high) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
        // the half a cut makes counts too
        for p in sc.bodies.iter().filter(|b| b.id == *body || b.id.0 == id).flat_map(|b| &b.mesh.positions) {
            let q = frame.to_local(DVec3::from(p.map(|v| v as f64)));
            low = low.min(DVec2::new(q.x, q.y));
            high = high.max(DVec2::new(q.x, q.y));
        }
        if !low.is_finite() {
            return;
        }
        let up = frame.z() * val;
        let corners = [low, DVec2::new(high.x, low.y), high, DVec2::new(low.x, high.y), low];
        let outline: Vec<egui::Pos2> = corners.iter().filter_map(|c| self.cam.project(frame.to_world(*c) + up, size)).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32)).collect();
        painter.add(egui::Shape::line(outline, egui::Stroke::new(1.5, Color32::from_rgb(242, 153, 51))));
        let centre = frame.to_world((low + high) / 2.0) + up;
        if let Some(nv) = self.linear_handle(ui, painter, rect, size, "section", centre, frame.z(), val, Color32::from_rgb(70, 165, 255), true) {
            let text = format!("{} mm", fmt_step(nv));
            let offset = self.dialog.as_mut().and_then(|d| match &mut d.kind {
                FeatureKind::Sketch { projected, .. } => projected.iter_mut().find_map(|p| if let ProjectRef::MeshSection { offset, .. } = p { Some(offset) } else { None }),
                FeatureKind::MeshEdit { op: MeshOp::PlaneCut { offset, .. }, .. } => Some(offset),
                _ => None,
            });
            if let Some(offset) = offset
                && *offset != text
            {
                *offset = text;
                self.want += 1;
            }
        }
    }

    /// Patterns: a numbered badge on each copy; click one to leave it out or put it back.
    fn copy_badges(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(d) = &self.dialog else { return };
        // a mirror has only its one copy
        if matches!(d.kind, FeatureKind::OccurrencePattern { kind: PatternKind::Mirror { .. }, .. } | FeatureKind::ConstructionPattern { kind: PatternKind::Mirror { .. }, .. }) {
            return;
        }
        let (FeatureKind::Pattern { skip, .. } | FeatureKind::OccurrencePattern { skip, .. } | FeatureKind::ConstructionPattern { skip, .. } | FeatureKind::FeaturePattern { skip, .. }) = &d.kind else { return };
        let id = d.edit.unwrap_or(FeatureId(self.doc.next_feature));
        let Some(at) = self.scene.as_ref().and_then(|s| s.status.get(&id)).map(|s| s.copies.clone()) else { return };
        if at.len() > MAX_BADGES {
            return;
        }
        let out = skip.clone();
        let mut clicked = None;
        let mut placed: Vec<egui::Pos2> = Vec::new();
        for (i, c) in at.iter().enumerate() {
            let n = i as u32 + 2;
            let Some(q) = self.cam.project(*c, size) else { continue };
            let mut p = rect.min + egui::vec2(q.x as f32, q.y as f32);
            // copies turned about their own middle side by side
            while placed.iter().any(|o| o.distance(p) < 4.0) {
                p.x += 22.0;
            }
            placed.push(p);
            if !rect.contains(p) {
                continue;
            }
            let r = egui::Rect::from_center_size(p, egui::vec2(20.0, 20.0));
            let resp = ui.interact(r, egui::Id::unique(("pattern-copy", n)), egui::Sense::click()).on_hover_text(if out.contains(&n) { "Left out: click to put it back" } else { "Click to leave this copy out" });
            self.handle_rects.insert(format!("copy{n}"), r);
            let fill = if out.contains(&n) { Color32::from_rgb(70, 74, 84) } else { Color32::from_rgb(40, 130, 210) };
            let ring = if resp.hovered() { Color32::WHITE } else { Color32::from_rgb(20, 22, 28) };
            painter.circle(p, 9.0, fill, egui::Stroke::new(1.5, ring));
            painter.text(p, egui::Align2::CENTER_CENTER, n.to_string(), egui::FontId::proportional(11.0), if out.contains(&n) { Color32::GRAY } else { Color32::WHITE });
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                clicked = Some(n);
            }
        }
        if let Some(n) = clicked
            && let Some(dl) = &mut self.dialog
            && let FeatureKind::Pattern { skip, .. } | FeatureKind::OccurrencePattern { skip, .. } | FeatureKind::ConstructionPattern { skip, .. } | FeatureKind::FeaturePattern { skip, .. } = &mut dl.kind
        {
            match skip.iter().position(|k| *k == n) {
                Some(i) => {
                    skip.remove(i);
                }
                None => {
                    skip.push(n);
                    skip.sort_unstable();
                }
            }
            self.want += 1;
        }
    }

    /// Boundary Fill: a numbered badge at each cell's centre; click one to keep or drop it.
    fn cell_badges(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(d) = &self.dialog else { return };
        let FeatureKind::BoundaryFill { cells, .. } = &d.kind else { return };
        let id = d.edit.unwrap_or(FeatureId(self.doc.next_feature));
        let Some(found) = self.scene.as_ref().and_then(|s| s.status.get(&id)).map(|s| s.cells.clone()) else { return };
        let kept = cells.clone();
        let mut clicked = None;
        let mut placed = Vec::new();
        for (i, c) in found.iter().enumerate() {
            let n = i + 1;
            let Some(q) = self.cam.project(c.centroid, size) else { continue };
            let mut p = rect.min + egui::vec2(q.x as f32, q.y as f32);
            // cells with the same centre (a pocket inside a ring) side by side
            while placed.iter().any(|o: &egui::Pos2| o.distance(p) < 22.0) {
                p.x += 24.0;
            }
            placed.push(p);
            if !rect.contains(p) {
                continue;
            }
            let on = kept.is_empty() || kept.contains(&n);
            let r = egui::Rect::from_center_size(p, egui::vec2(22.0, 22.0));
            let resp = ui.interact(r, egui::Id::unique(("bfill-cell", n)), egui::Sense::click());
            self.handle_rects.insert(format!("cell{n}"), r);
            let fill = if on { Color32::from_rgb(240, 140, 40) } else { Color32::from_rgb(70, 74, 84) };
            let ring = if resp.hovered() { Color32::WHITE } else { Color32::from_rgb(20, 22, 28) };
            painter.circle(p, 10.0, fill, egui::Stroke::new(1.5, ring));
            painter.text(p, egui::Align2::CENTER_CENTER, n.to_string(), egui::FontId::proportional(12.0), Color32::WHITE);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                clicked = Some(n);
            }
        }
        if let Some(n) = clicked
            && let Some(dl) = &mut self.dialog
            && let FeatureKind::BoundaryFill { cells, .. } = &mut dl.kind
            && toggle_cell(cells, n, found.len())
        {
            self.want += 1;
        }
    }

    /// Move: red, green and blue arrows along X, Y and Z from the bodies' centre.
    fn move_handles(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(d) = &self.dialog else { return };
        let none = vec![];
        let (bodies, translate, about, angle) = match &d.kind {
            FeatureKind::Move { bodies, translate, axis, angle } | FeatureKind::Occurrence { bodies, translate, axis, angle } => (bodies, translate, axis, angle),
            FeatureKind::MoveFaces { translate, axis, angle, .. } => (&none, translate, axis, angle),
            _ => return,
        };
        let Some(sc) = &self.scene else { return };
        // faces turn about their own middle, bodies about the origin
        let own = matches!(d.kind, FeatureKind::MoveFaces { .. }).then(|| sc.status.get(&d.edit.unwrap_or(FeatureId(self.doc.next_feature))).and_then(|s| s.anchor)).flatten().map(|a| a.0);
        let (mut mn, mut mx) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
        for b in sc.bodies.iter().filter(|b| bodies.contains(&b.id)) {
            for p in &b.mesh.positions {
                let v = DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64);
                mn = mn.min(v);
                mx = mx.max(v);
            }
        }
        if !mn.is_finite() && own.is_none() {
            return;
        }
        let turn = sc.params.eval_field(angle, construct_params::Dim::ANGLE).ok();
        let about = *about;
        let vals: Vec<f64> = translate.iter().map(|e| sc.params.eval_field(e, construct_params::Dim::LENGTH).unwrap_or(0.0)).collect();
        let mut centre = own.map_or((mn + mx) * 0.5, |m| m + DVec3::new(vals[0], vals[1], vals[2]));
        if matches!(d.kind, FeatureKind::Occurrence { .. }) {
            // the bodies stay: the arrows are for the copies
            let along = match about { OriginAxis::X => DVec3::X, OriginAxis::Y => DVec3::Y, OriginAxis::Z => DVec3::Z };
            centre = glam::DQuat::from_axis_angle(along, turn.unwrap_or(0.0)) * centre + DVec3::new(vals[0], vals[1], vals[2]);
        }
        let axes = [
            ("move-x", DVec3::X, Color32::from_rgb(235, 80, 70)),
            ("move-y", DVec3::Y, Color32::from_rgb(90, 200, 90)),
            ("move-z", DVec3::Z, Color32::from_rgb(70, 140, 255)),
        ];
        for (i, (key, dir, col)) in axes.into_iter().enumerate() {
            if let Some(nv) = self.linear_handle(ui, painter, rect, size, key, centre, dir, vals[i], col, false) {
                let text = format!("{} mm", fmt_step(nv));
                if let Some(dl) = &mut self.dialog
                    && let FeatureKind::Move { translate, .. } | FeatureKind::Occurrence { translate, .. } | FeatureKind::MoveFaces { translate, .. } = &mut dl.kind
                    && translate[i] != text
                {
                    translate[i] = text;
                    self.want += 1;
                }
            }
        }
        // the rotation ring, about the axis through the (moved) origin, level with the bodies
        let Some(turn) = turn else { return };
        let (axis, side) = match about {
            OriginAxis::X => (DVec3::X, DVec3::new(0.0, 1.0, 1.0)),
            OriginAxis::Y => (DVec3::Y, DVec3::new(1.0, 0.0, 1.0)),
            OriginAxis::Z => (DVec3::Z, DVec3::new(1.0, 1.0, 0.0)),
        };
        let pivot = own.unwrap_or(DVec3::ZERO) + DVec3::new(vals[0], vals[1], vals[2]);
        let hub = pivot + axis * (centre - pivot).dot(axis);
        // as wide as the bodies are far from the axis, and at least 110 px on screen
        let Some(px) = self.cam.project(hub, size) else { return };
        let ((o, v), (o2, v2)) = (self.cam.ray(px, size), self.cam.ray(px + DVec2::X, size));
        let depth = (hub - o).dot(v);
        let per = (o2 + v2 * (depth / v2.dot(v)) - (o + v * depth)).length();
        let radius = (centre - hub).length().max(110.0 * per);
        if let Some(nv) = self.angle_handle(ui, painter, rect, size, "move-turn", hub, axis, side.normalize() * radius, turn.to_degrees()) {
            let text = format!("{} deg", fmt_step(nv));
            if let Some(dl) = &mut self.dialog
                && let FeatureKind::Move { angle, .. } | FeatureKind::Occurrence { angle, .. } | FeatureKind::MoveFaces { angle, .. } = &mut dl.kind
                && *angle != text
            {
                *angle = text;
                self.want += 1;
            }
        }
    }

    /// Fusion-style distance arrow for an Extrude dialog: drag its head to set the distance.
    fn extrude_handle(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Some(d) = &self.dialog else { return };
        let FeatureKind::Extrude { sketch, profiles, extent, faces, wall, .. } = &d.kind else { return };
        let (expr, sym) = match extent {
            Extent::Distance(e) => (e.clone(), false),
            Extent::Symmetric(e) => (e.clone(), true),
            Extent::TwoSides(e, _) => (e.clone(), false),
            Extent::ToFace { .. } => return,
        };
        let Some(sc) = &self.scene else { return };
        let (base, dir) = if faces.is_empty() {
            let Some(ss) = sc.sketches.get(sketch) else { return };
            // area-weighted centre of the chosen profiles
            let (mut cx, mut cy, mut a) = (0.0, 0.0, 0.0);
            for rg in ss.regions.iter().filter(|r| profiles.is_empty() || profiles.contains(&r.key)) {
                cx += rg.centroid[0] * rg.area;
                cy += rg.centroid[1] * rg.area;
                a += rg.area;
            }
            if a <= 0.0 && wall.is_some() {
                // open lines: amid their ends
                for p in ss.sketch.curves.iter().filter(|c| !c.construction).filter_map(|c| c.geom.ends()).flat_map(|(p, q)| [p, q]).filter_map(|p| ss.sketch.pos(p)) {
                    (cx, cy, a) = (cx + p[0], cy + p[1], a + 1.0);
                }
            }
            if a <= 0.0 {
                return;
            }
            (ss.frame.to_world(DVec2::new(cx / a, cy / a)), ss.frame.z())
        } else {
            // the face as it was before the preview moved it
            let id = d.edit.unwrap_or(FeatureId(self.doc.next_feature));
            let Some(x) = sc.status.get(&id).and_then(|s| s.anchor) else { return };
            x
        };
        let Ok(val) = sc.params.eval_field(&expr, construct_params::Dim::LENGTH) else { return };
        let reach = if sym { val / 2.0 } else { val };
        let tip = base + dir * reach;
        let to = |w: DVec3| self.cam.project(w, size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
        let (Some(b), Some(t)) = (to(base), to(tip)) else { return };
        let handle = egui::Rect::from_center_size(t, egui::vec2(22.0, 22.0));
        let resp = ui.interact(handle, egui::Id::unique("extrude-handle"), egui::Sense::drag());
        self.handle_rects.insert("extrude".into(), handle);
        let hot = resp.hovered() || resp.dragged();
        let col = if hot { Color32::from_rgb(255, 196, 90) } else { Color32::from_rgb(70, 165, 255) };
        painter.line_segment([b, t], egui::Stroke::new(2.0, col));
        painter.circle(b, 3.0, col, egui::Stroke::NONE);
        // arrow head pointing along the extrusion
        let dv = t - b;
        let u = if dv.length() > 1e-3 { dv.normalized() } else { egui::vec2(0.0, -1.0) * reach.signum() as f32 };
        let n = egui::vec2(-u.y, u.x);
        painter.add(egui::Shape::convex_polygon(vec![t + u * 9.0, t - u * 3.0 + n * 6.0, t - u * 3.0 - n * 6.0], col, egui::Stroke::new(1.0, Color32::from_rgb(20, 22, 28))));
        // the value box beside it
        let label = format!("{} mm", fmt_step((val * 100.0).round() / 100.0));
        let galley = painter.layout_no_wrap(label, egui::FontId::proportional(12.5), Color32::from_rgb(235, 238, 244));
        let at = t + n * 16.0 + egui::vec2(6.0, -8.0);
        let bg = egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(6.0, 3.0));
        painter.rect_filled(bg, 4.0, Color32::from_rgba_unmultiplied(28, 30, 36, 230));
        painter.rect_stroke(bg, 4.0, egui::Stroke::new(1.0, col), egui::StrokeKind::Outside);
        painter.galley(at, galley, Color32::WHITE);
        if hot {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if resp.dragged()
            && let Some(p) = resp.interact_pointer_pos()
        {
            // closest point on the extrusion line to the cursor ray
            let (o, v) = self.cam.ray(DVec2::new((p.x - rect.min.x) as f64, (p.y - rect.min.y) as f64), size);
            let w0 = base - o;
            let (aa, bb, cc, dd, ee) = (dir.dot(dir), dir.dot(v), v.dot(v), dir.dot(w0), v.dot(w0));
            let den = aa * cc - bb * bb;
            if den.abs() > 1e-12 {
                let tt = (bb * ee - cc * dd) / den;
                // whole tenths of a millimetre (whole millimetres beyond 50)
                let step = if tt.abs() > 50.0 { 1.0 } else { 0.1 };
                let mut nv = (tt / step).round() * step;
                if sym {
                    nv = (2.0 * nv).abs();
                }
                if nv.abs() < 1e-9 {
                    nv = if tt >= 0.0 { step } else { -step };
                }
                let text = format!("{} mm", fmt_step(nv));
                if let Some(dl) = &mut self.dialog
                    && let FeatureKind::Extrude { extent, faces, op, .. } = &mut dl.kind
                {
                    if !faces.is_empty() && matches!(extent, Extent::Distance(_)) {
                        *op = face_op(*op, nv);
                    }
                    match extent {
                        Extent::Distance(e) | Extent::Symmetric(e) | Extent::TwoSides(e, _) if *e != text => {
                            *e = text;
                            self.want += 1;
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// The view cube: the model's orientation as a labelled cube (click a face for that view,
    /// drag it to orbit), the home view above it, and the axis tripod at its corner.
    /// Surface finish of a body for the viewport: from its physical material, else glossy
    /// plastic.
    fn body_finish(&self, id: BodyId) -> [f32; 3] {
        Self::finish_parts(construct_io::body_finish(&self.doc, id))
    }

    fn finish_parts(f: construct_render::Finish) -> [f32; 3] {
        // the texture pattern rides on the clear amount, in steps of 2 (the shader splits them)
        [f.metal, f.roughness, f.transmission.min(0.99) + 2.0 * f.pattern.id() as f32]
    }

    /// Visual style, material finishes and zebra choices. Returns true when one changed.
    fn style_menu(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        for (st, label) in crate::gpu::Style::ALL {
            changed |= ui.radio_value(&mut self.ui_cfg.visual_style, st.index(), label).changed();
        }
        ui.separator();
        let card = self.may_light();
        changed |= ui
            .checkbox(&mut self.ui_cfg.finishes, "Material finishes")
            .on_hover_text("Shade metals, plastics and glass by their material, with studio reflections")
            .changed();
        changed |= ui
            .add_enabled(self.ui_cfg.finishes && card, egui::Checkbox::new(&mut self.ui_cfg.live_light, "Light of the render"))
            .on_disabled_hover_text(if card { "Needs Material finishes" } else { "Needs a graphics card" })
            .on_hover_text("Shade materials as the ray-traced picture does, in the environment, sun, lights and exposure set for it, but without its mirrored parts")
            .changed();
        let shadows = ui
            .add_enabled(self.ui_cfg.finishes && card && self.ui_cfg.live_light, egui::Checkbox::new(&mut self.ui_cfg.live_shadows, "Shadows in that light"))
            .on_hover_text("The model casts soft shadows on itself and on the ground, and corners that see less of the sky are darker")
            .changed();
        // (switched on by hand they are wanted, however long they take)
        self.ui_cfg.live_shadows_kept |= shadows && self.ui_cfg.live_shadows;
        changed |= shadows;
        if ui
            .checkbox(&mut self.ui_cfg.zebra, "Zebra stripes")
            .on_hover_text("Reflection stripes: they kink where faces meet without tangency and jump where curvature jumps")
            .changed()
        {
            changed = true;
            if self.ui_cfg.zebra {
                self.ui_cfg.analysis = 0;
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Analysis");
            for (a, l) in [(0u8, "None"), (1, "Draft"), (2, "Curvature"), (3, "Environment"), (4, "Tool radius"), (5, "Reach")] {
                if ui.selectable_value(&mut self.ui_cfg.analysis, a, l).changed() {
                    changed = true;
                    if a != 0 {
                        self.ui_cfg.zebra = false;
                    }
                }
            }
        });
        changed
    }

    /// The analysis shader's parameters for the current mode.
    fn analysis_uniform(&self) -> [f32; 4] {
        match self.ui_cfg.analysis {
            1 => {
                let d = draft_dir_vec(self.ui_cfg.draft_dir);
                [d[0], d[1], d[2], self.ui_cfg.draft_angle.to_radians().sin()]
            }
            2 => [0.0, 0.0, 0.0, self.ui_cfg.curv_radius.max(1e-3)],
            _ => [0.0; 4],
        }
    }

    /// Turns an analysis on (or off when it is the one shown); zebra and the colour
    /// analyses exclude each other, as each repaints the bodies.
    fn toggle_analysis(&mut self, k: &str) {
        match k {
            "zebra" => {
                self.ui_cfg.zebra = !self.ui_cfg.zebra;
                if self.ui_cfg.zebra {
                    self.ui_cfg.analysis = 0;
                }
            }
            "combana" | "isoana" => self.toggle_lines(k == "combana"),
            "draftana" | "curvana" | "envana" | "toolana" | "reachana" | "adviceana" => {
                let a = analysis_of(k);
                self.ui_cfg.analysis = if self.ui_cfg.analysis == a { 0 } else { a };
                if self.ui_cfg.analysis != 0 {
                    self.ui_cfg.zebra = false;
                }
            }
            _ => {}
        }
        self.save_ui();
    }

    /// Fusion's navigation bar: a strip at the bottom of the viewport with view and display
    /// controls.
    fn nav_bar(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let items: [(&str, &str, bool); 6] = [
            ("fit", "Fit all (F)", false),
            ("nav_home", "Home view", false),
            ("nav_ortho", if self.cam.ortho { "Orthographic: click for perspective" } else { "Perspective: click for orthographic" }, self.cam.ortho),
            ("nav_style", "Display settings: visual style, finishes, zebra", false),
            ("zebra", "Zebra analysis", self.ui_cfg.zebra),
            ("grid", "Ground grid", self.show_grid),
        ];
        let w = items.len() as f32 * 34.0 + 14.0;
        let bar = egui::Rect::from_center_size(rect.center_bottom() + egui::vec2(0.0, -26.0), egui::vec2(w, 34.0));
        let p = ui.painter_at(rect);
        p.rect_filled(bar, 8.0, Color32::from_rgba_unmultiplied(30, 33, 40, 228));
        p.rect_stroke(bar, 8.0, egui::Stroke::new(1.0, Color32::from_rgb(70, 76, 88)), egui::StrokeKind::Inside);
        let mut save = false;
        for (i, (icon, tip, on)) in items.iter().enumerate() {
            let r = egui::Rect::from_min_size(bar.min + egui::vec2(7.0 + i as f32 * 34.0, 3.0), egui::vec2(28.0, 28.0));
            let resp = ui.interact(r, ui.scope_id().with(("nav", i)), egui::Sense::click()).on_hover_text(*tip);
            if *on {
                p.rect_filled(r, 5.0, Color32::from_rgb(0, 92, 160));
            } else if resp.hovered() {
                p.rect_filled(r, 5.0, Color32::from_rgb(56, 61, 72));
            }
            crate::icons::paint(&p, r.shrink(4.0), icon);
            if i == 3 {
                egui::Popup::menu(&resp).show(|ui| {
                    ui.set_min_width(220.0);
                    ui.label(RichText::new("Visual style").strong());
                    save |= self.style_menu(ui);
                });
            }
            if resp.clicked() {
                match i {
                    0 => self.fit(),
                    1 => self.cam.set_view(View::Iso),
                    2 => self.cam.ortho = !self.cam.ortho,
                    4 => self.toggle_analysis("zebra"),
                    5 => self.show_grid = !self.show_grid,
                    _ => {}
                }
            }
        }
        if save {
            self.save_ui();
        }
    }

    fn view_cube(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect) {
        let c = rect.right_top() + egui::vec2(-70.0, 72.0);
        let half = 31.0f32;
        let area = egui::Rect::from_center_size(c, egui::vec2(126.0, 126.0));
        let resp = ui.interact(area, egui::Id::unique("view-cube"), egui::Sense::click_and_drag());
        let view = self.cam.view();
        let to_scr = |v: DVec3| {
            let q = view.transform_vector3(v);
            (c + egui::vec2(q.x as f32 * half, -q.y as f32 * half), q.z)
        };
        // faces: normal, label, the view it stands for
        let faces = [
            (DVec3::NEG_Y, "FRONT", View::Front),
            (DVec3::Y, "BACK", View::Back),
            (DVec3::X, "RIGHT", View::Right),
            (DVec3::NEG_X, "LEFT", View::Left),
            (DVec3::Z, "TOP", View::Top),
            (DVec3::NEG_Z, "BOTTOM", View::Bottom),
        ];
        let hover = resp.hover_pos();
        type CubeFace = (f64, Vec<egui::Pos2>, &'static str, View, [egui::Vec2; 2]);
        let mut drawn: Vec<CubeFace> = vec![];
        for (n, label, v) in faces {
            let nz = view.transform_vector3(n).z;
            if nz <= 1e-3 {
                continue;
            }
            let (u, w) = cube_label_axes(n);
            let pts: Vec<egui::Pos2> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].iter().map(|(a, b)| to_scr(n + u * *a + w * *b).0).collect();
            let axes = [to_scr(u).0 - c, to_scr(w).0 - c];
            drawn.push((nz, pts, label, v, axes));
        }
        drawn.sort_by(|a, b| a.0.total_cmp(&b.0));
        let inside = |p: egui::Pos2, poly: &[egui::Pos2]| {
            let mut sign = 0.0f32;
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                let cr = (b - a).x * (p - a).y - (b - a).y * (p - a).x;
                if cr.abs() < 1e-6 {
                    continue;
                }
                if sign == 0.0 {
                    sign = cr.signum();
                } else if cr.signum() != sign {
                    return false;
                }
            }
            true
        };
        let hovered_face = hover.and_then(|h| drawn.iter().rev().find(|(_, poly, ..)| inside(h, poly)).map(|f| f.3));
        // the tripod from the cube's back-left-bottom corner
        let corner = DVec3::new(-1.0, -1.0, -1.0);
        let (o, _) = to_scr(corner);
        for (d, col, l) in [
            (DVec3::X, Color32::from_rgb(230, 80, 80), "X"),
            (DVec3::Y, Color32::from_rgb(90, 210, 90), "Y"),
            (DVec3::Z, Color32::from_rgb(90, 140, 255), "Z"),
        ] {
            let (e, _) = to_scr(corner + d * 2.6);
            painter.line_segment([o, e], egui::Stroke::new(2.0, col));
            painter.text(e + (e - o).normalized() * 7.0, egui::Align2::CENTER_CENTER, l, egui::FontId::proportional(11.0), col);
        }
        for (nz, poly, label, v, [right, up]) in &drawn {
            let shade = (150.0 + 70.0 * *nz as f32) as u8;
            let fill = if Some(*v) == hovered_face { Color32::from_rgb(90, 160, 235) } else { Color32::from_rgba_unmultiplied(shade, shade.saturating_add(4), shade.saturating_add(12), 235) };
            painter.add(egui::Shape::convex_polygon(poly.clone(), fill, egui::Stroke::new(1.0, Color32::from_rgb(70, 76, 90))));
            // the label lies in the wall: drawn in the wall's own axes, so it turns, skews and
            // foreshortens with it (too edge-on to read below this)
            if *nz > 0.08 {
                let ctr = poly.iter().fold(egui::Vec2::ZERO, |a, p| a + p.to_vec2()) / 4.0;
                for line in cube_label_strokes(label) {
                    let pts: Vec<egui::Pos2> = line.iter().map(|[x, y]| (ctr + *right * *x + *up * *y).to_pos2()).collect();
                    painter.add(egui::Shape::line(pts, egui::Stroke::new(1.5, Color32::from_rgb(32, 36, 46))));
                }
            }
        }
        // home
        let home = egui::Rect::from_center_size(c + egui::vec2(-58.0, -56.0), egui::vec2(18.0, 18.0));
        let hr = ui.interact(home, egui::Id::unique("view-home"), egui::Sense::click()).on_hover_text("Home view (fit all)");
        let hc = if hr.hovered() { Color32::from_rgb(120, 190, 255) } else { Color32::from_rgb(170, 178, 192) };
        let hp = |x: f32, y: f32| home.min + egui::vec2(x * 18.0, y * 18.0);
        painter.add(egui::Shape::closed_line(vec![hp(0.15, 0.5), hp(0.5, 0.15), hp(0.85, 0.5), hp(0.75, 0.5), hp(0.75, 0.85), hp(0.25, 0.85), hp(0.25, 0.5)], egui::Stroke::new(1.5, hc)));
        if hr.clicked() {
            self.cam.set_view(View::Iso);
            self.fit();
        }
        // replayed input and fingers have no pointer to hold
        let holds = self.shot.is_none() && !ui.input(|i| i.any_touches());
        let by = hold::dragged(&mut self.cube_hold, ui, &resp, holds);
        if resp.dragged() {
            self.cam.orbit(by.x as f64, by.y as f64);
        } else if resp.clicked()
            && let Some(v) = hovered_face
        {
            self.cam.set_view(v);
        }
        if resp.dragged() && self.cube_hold.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        } else if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    /// Frames follow each other while something is done and for a moment after; then two a second
    /// do, for recovery copies, files changed by others and results still being worked out.
    fn stay_awake(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| !i.events.is_empty() || i.pointer.any_down()) || self.want != self.scene_rev {
            self.busy_at = Instant::now();
        }
        if self.busy_at.elapsed().as_secs_f32() < 1.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    /// Gives the mouse back once the button is up, or the user has gone to another window.
    fn free_the_mouse(&mut self, ctx: &egui::Context) {
        let (down, here) = ctx.input(|i| (i.pointer.primary_down(), i.focused));
        if (!down || !here) && let Some(h) = self.cube_hold.take() {
            h.release(here).into_iter().for_each(|t| ctx.send_viewport_cmd(t));
        }
    }

    fn sel_matches_face(&self, body: BodyId, name: &str) -> bool {
        self.is_measured(body, name, true) || self.sel.iter().any(|s| {
            matches!(s, Sel::Face { body: b, name: n, .. } if *b == body && n == name)
                || matches!(s, Sel::Body(b) if *b == body)
        }) || self.dialog.as_ref().is_some_and(|d| match &d.kind {
            FeatureKind::Shell { open_faces, .. } => {
                open_faces.iter().any(|f| f.body == body && f.name == name)
            }
            FeatureKind::Move { bodies, .. }
            | FeatureKind::Occurrence { bodies, .. }
            | FeatureKind::Mirror { bodies, .. }
            | FeatureKind::OccurrencePattern { bodies, .. }
            | FeatureKind::Pattern { bodies, .. } => bodies.contains(&body),
            FeatureKind::FeaturePattern { faces: Some(faces), .. } | FeatureKind::FeatureMirror { faces: Some(faces), .. } => faces.iter().any(|f| f.body == body && f.name == name),
            FeatureKind::FeaturePattern { body: b, .. } | FeatureKind::FeatureMirror { body: b, .. } => *b == body,
            FeatureKind::Combine { target, tools, .. } => *target == body || tools.contains(&body),
            FeatureKind::BoundaryFill { tools, targets, .. } => tools.contains(&body) || targets.contains(&body),
            FeatureKind::Extrude { targets, faces, .. } | FeatureKind::Revolve { targets, faces, .. } => {
                targets.contains(&body) || faces.iter().any(|f| f.body == body && f.name == name)
            }
            FeatureKind::Hole { targets, place: None, .. }
            | FeatureKind::Sweep { targets, .. }
            | FeatureKind::Coil { targets, .. } => targets.contains(&body),
            FeatureKind::Loft { targets, sections, .. } => targets.contains(&body) || sections.iter().filter_map(|s| s.face.as_ref()).any(|f| f.body == body && f.name == name),
            FeatureKind::Fillet { how, .. } => how.full.iter().any(|f| f.body == body && f.name == name),
            FeatureKind::Draft { faces, .. } | FeatureKind::PressPull { faces, .. } | FeatureKind::MoveFaces { faces, .. } | FeatureKind::DeleteFace { faces } | FeatureKind::SplitFace { faces, .. } | FeatureKind::Untrim { faces, .. } | FeatureKind::Emboss { faces, .. } => {
                faces.iter().any(|f| f.body == body && f.name == name)
            }
            FeatureKind::Hole { place: Some(p), .. } => p.face.body == body && p.face.name == name,
            FeatureKind::Lip { mate: Some(m), .. } | FeatureKind::Snap { mate: Some(m), .. } if *m == body => true,
            FeatureKind::Lip { face, .. } | FeatureKind::GeometricPattern { face, .. } | FeatureKind::Thread { face, .. } | FeatureKind::Unfold { face, .. } | FeatureKind::Bend { face, .. } => face.body == body && face.name == name,
            FeatureKind::ReplaceFace { face, also, .. } => also.iter().chain([face]).any(|f| f.body == body && f.name == name),
            FeatureKind::Rip { along: RipAlong::Face(f), .. } => f.body == body && f.name == name,
            FeatureKind::Align { with, from, to, .. } => with.contains(&body) || [from, to].into_iter().any(|o| matches!(o, AlignOn::Face(f) if f.body == body && f.name == name)),
            FeatureKind::Joint { on_moving, target, .. } => [on_moving, target].into_iter().any(|o| matches!(o, JointOrigin::On(AlignOn::Face(f)) | JointOrigin::Face(f) if f.body == body && f.name == name)),
            FeatureKind::Split { body: b, .. } | FeatureKind::SilhouetteSplit { body: b, .. } => *b == body,
            FeatureKind::Scale { bodies, .. } | FeatureKind::Stitch { bodies, .. } | FeatureKind::Repair { bodies, .. } => bodies.contains(&body),
            FeatureKind::ReverseNormal { body: b } => *b == body,
            FeatureKind::MeshEdit { body: b, op: MeshOp::CombineGroups { groups } | MeshOp::DeleteGroups { groups } } => *b == body && group_number(name).is_some_and(|g| groups.contains(&g)),
            _ => false,
        })
    }

    fn sel_matches_edge(&self, body: BodyId, name: &str) -> bool {
        self.is_measured(body, name, false) || self.sel
            .iter()
            .any(|s| matches!(s, Sel::Edge { body: b, name: n, .. } if *b == body && n == name))
            || self.dialog.as_ref().is_some_and(|d| match &d.kind {
                FeatureKind::Fillet { edges, how, .. } => edges.iter().chain(how.sets.iter().flat_map(|s| &s.edges)).any(|e| e.body == body && e.name == name),
                FeatureKind::Chamfer { edges, .. } | FeatureKind::BoundaryPatch { edges, .. } | FeatureKind::Extend { edges, .. } | FeatureKind::Ruled { edges, .. } | FeatureKind::Untrim { edges, .. } => {
                    edges.iter().any(|e| e.body == body && e.name == name)
                }
                FeatureKind::Blend { from, to, .. } => from.iter().chain(to).any(|e| e.body == body && e.name == name),
                FeatureKind::EdgeFlange { edge, also, .. } => also.iter().chain([edge]).any(|e| e.body == body && e.name == name),
                FeatureKind::Hole { place: Some(p), .. } => match &p.at {
                    HoleAt::FromEdges(v) => v.iter().any(|e| e.edge.body == body && e.edge.name == name),
                    HoleAt::Over(v) => v.iter().any(|o| matches!(o, AlignOn::Edge { edge, .. } if edge.body == body && edge.name == name)),
                },
                FeatureKind::Rip { along: RipAlong::Edge(edge), .. } => edge.body == body && edge.name == name,
                FeatureKind::JoinByBend { a, b, .. } | FeatureKind::CornerClosure { a, b, .. } => [a, b].into_iter().any(|e| e.body == body && e.name == name),
                FeatureKind::Rip { along: RipAlong::Points { from, to }, .. } => [from, to].into_iter().any(|p| p.edge.body == body && p.edge.name == name),
                FeatureKind::Align { from, to, .. } => [from, to].into_iter().any(|o| matches!(o, AlignOn::Edge { edge, .. } if edge.body == body && edge.name == name)),
                FeatureKind::Joint { on_moving, target, .. } => [on_moving, target].into_iter().any(|o| matches!(o, JointOrigin::On(AlignOn::Edge { edge, .. }) | JointOrigin::Circle(edge) if edge.body == body && edge.name == name)),
                FeatureKind::Revolve {
                    axis: AxisRef::Edge(e),
                    ..
                } => e.body == body && e.name == name,
                _ => false,
            })
    }

    /// For a body with very many edges (a converted mesh), which of them to draw: those where
    /// the surface folds. All of them would paint it black.
    fn folds_of(&self, id: BodyId, m: &Arc<construct_geom::BodyMesh>) -> Option<Arc<Vec<bool>>> {
        if m.edges.len() < 20_000 {
            return None;
        }
        let mut kept = self.folds.borrow_mut();
        match kept.get(&id) {
            Some((of, f)) if Arc::ptr_eq(of, m) => Some(f.clone()),
            _ => {
                let f = Arc::new(fold_edges(m, 25f64.to_radians()));
                kept.insert(id, (m.clone(), f.clone()));
                Some(f)
            }
        }
    }

    fn rims_of(&self, id: BodyId, m: &Arc<construct_geom::BodyMesh>) -> Arc<Vec<Option<usize>>> {
        let mut kept = self.rims.borrow_mut();
        if let Some((of, r)) = kept.get(&id)
            && Arc::ptr_eq(of, m)
        {
            return r.clone();
        }
        let r = Arc::new(pick::rims(&m.edges.iter().map(|e| e.1.as_slice()).collect::<Vec<_>>()));
        kept.insert(id, (m.clone(), r.clone()));
        r
    }

    /// What the shader knows the pictures on a triangle by, and what goes over them; none where
    /// there are no pictures, or a colour of another meaning.
    fn picture_on(&self, b: &construct_model::engine::SceneBody, (on, surfaces): &(construct_io::Pictured, std::collections::HashMap<(Option<u32>, bool), u32>), ti: usize, t: &[u32], back: bool) -> Option<(u32, [u8; 4])> {
        let face = b.mesh.tri_face.get(ti).copied();
        let name = face.and_then(|f| b.face_names.get(f as usize));
        let laid = on.laid(face, [0, 1, 2].map(|i| glam::Vec3::from(b.mesh.positions[t[i] as usize])));
        let covered = on.cover.is_some() && !name.is_some_and(|n| self.doc.face_looks.get(&b.id).is_some_and(|l| l.contains_key(n)));
        let surface = *surfaces.get(&(laid, covered))?;
        if self.overhang_view || name.is_some_and(|n| self.sim_face(b.id, n).is_some()) {
            return None;
        }
        let over = |c: [f32; 3], much: u8| {
            let [r, g, b] = c.map(|v| (v * 255.0) as u8);
            [r, g, b, much]
        };
        Some((surface, if back { over([0.27, 0.29, 0.33], 178) } else { [0; 4] }))
    }

    fn rebuild_draw(&mut self) {
        // on the stage the bodies are drawn as the design has them, each at its place
        let rest = if self.stage.quick { self.stage.rest.take() } else { None };
        let Some((rev, rest)) = rest else { return self.rebuild_drawn() };
        let posed = self.scene.replace(rest);
        self.rebuild_drawn();
        self.stage.rest = std::mem::replace(&mut self.scene, posed).map(|s| (rev, s));
    }

    fn rebuild_drawn(&mut self) {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.drawn_of().hash(&mut h);
        format!("{}{}{}{:?}", self.ui_cfg.visual_style, self.overhang_view, self.overhang_deg, self.section).hash(&mut h);
        self.cam_rev.hash(&mut h);
        self.mills_key().hash(&mut h);
        // (bodies that only stand elsewhere are drawn as they are, where they stand)
        (self.stage.on, if self.stage.quick { 0 } else { self.stage.count }).hash(&mut h);
        self.ui_cfg.space.hash(&mut h);
        self.generative_key().hash(&mut h);
        self.sim_key().hash(&mut h);
        format!("{:?}{:?}{:?}{:?}{:?}{:?}{:?}", self.doc.face_looks, self.doc.body_appearance, self.doc.materials, self.doc.body_materials, self.doc.body_textures, self.doc.body_finishes, self.doc.hidden_sketches).hash(&mut h);
        format!("{:?}{:?}", self.doc.decals, self.doc.body_pictures).hash(&mut h);
        self.ana_key().hash(&mut h);
        (self.active, self.home_planes(), self.outer.len()).hash(&mut h);
        let key = h.finish();
        if key == self.draw_key {
            return self.rebuild_top();
        }
        self.draw_key = key;
        self.top_key = 0;
        let mut spots = std::collections::HashMap::new();
        let (mut tris, mut with_pictures): (Vec<Vtx>, Vec<crate::gpu::PicVtx>) = Default::default();
        let mut dd = DrawData {
            rev: key,
            ..Default::default()
        };
        if let Some(s) = &self.scene {
            // where the graphics device cannot show pictures, those faces are drawn as the others
            if self.wgpu.as_ref().is_none_or(|w| crate::gpu::shows_pictures(&w.device)) {
                let most = self.wgpu.as_ref().map_or(usize::MAX, |w| w.device.limits().max_storage_buffer_binding_size as usize);
                self.pictured.update(&self.doc, s, self.scene_rev, most);
            }
            (dd.rows, dd.pixels) = (self.pictured.rows.clone(), self.pictured.pixels.clone());
            let hangs = self.overhangs();
            tris.reserve_exact(s.bodies.iter().filter(|b| b.visible && self.pictured.body(b.id).is_none()).map(|b| b.mesh.indices.len()).sum());
            for (bi, b) in s.bodies.iter().enumerate() {
                let from = [tris.len(), with_pictures.len(), dd.edges.len()];
                dd.parts.push(from.map(|n| n as u32..n as u32));
                dd.boxes.push(b.visible.then(|| crate::gpu::box_of(&b.mesh.positions)).flatten());
                if !b.visible {
                    continue;
                }
                let base = self.body_colour(b.id, bi);
                let looks = self.doc.face_looks.get(&b.id);
                let face_col: Vec<[f32; 3]> = (0..b.mesh.faces.len())
                    .map(|fi| {
                        if let Some(c) = self.sim_face(b.id, &b.face_names[fi]) {
                            c
                        } else if let Some(g) = group_number(&b.face_names[fi]).filter(|_| matches!(b.kind, SceneBodyKind::Mesh)) {
                            group_colour(g)
                        } else {
                            looks.and_then(|l| l.get(&b.face_names[fi])).map_or(base, |l| self.stage.tint(b.id, l.rgb))
                        }
                    })
                    .collect();
                let m = &b.mesh;
                let normals = if matches!(b.kind, SceneBodyKind::Mesh) { construct_mesh::groups::corner_normals(&m.positions, &m.indices, 30.0) } else { face_normals(m) };
                let through = self.seen_through(b.id);
                let fin = if through { generative::SEEN_THROUGH } else { self.body_finish(b.id) };
                let face_fin: Vec<[f32; 3]> = b.face_names.iter().map(|n| looks.filter(|_| !through).and_then(|l| l.get(n)).map_or(fin, |l| Self::finish_parts(construct_io::look_finish(l)))).collect();
                // a study's answer is painted over the whole part
                let painted = self.sim_paint(b.id, m, &normals).or_else(|| self.ana_paint(b.id, m, &normals));
                let sharp = self.ana_sharp(b.id);
                let back = self.stands_back(b.id);
                let mut spot = Spot { plain: tris.len() as u32, pictured: with_pictures.len() as u32, painted: painted.is_some(), has: vec![] };
                if let Some(v) = &painted {
                    tris.extend_from_slice(v);
                }
                let own = if painted.is_some() { &[][..] } else { &m.indices[..] };
                let pictured = self.pictured.body(b.id);
                let colour_of = |fi: usize, t: &[u32]| {
                    let col = if hangs.as_ref().is_some_and(|f| f(m, t)) { [0.92, 0.25, 0.22] } else { face_col.get(fi).copied().unwrap_or(base) };
                    if back { [0, 1, 2].map(|c| col[c] * 0.3 + [0.27, 0.29, 0.33][c] * 0.7) } else { col }
                };
                // without pictures it is the same for all, on several cores
                let own = if pictured.is_none() {
                    let from = tris.len();
                    tris.resize(from + own.len() / 3 * 3, bytemuck::Zeroable::zeroed());
                    construct_mesh::groups::in_pieces(&mut tris[from..], 3, |at, some| {
                        for (i, to) in some.chunks_exact_mut(3).enumerate() {
                            let ti = at / 3 + i;
                            let t = &own[3 * ti..3 * ti + 3];
                            let fi = m.tri_face.get(ti).copied().unwrap_or(0) as usize;
                            let col = colour_of(fi, t);
                            let fin = face_fin.get(fi).copied().unwrap_or(fin);
                            for (j, v) in to.iter_mut().enumerate() {
                                *v = Vtx { pos: m.positions[t[j] as usize], nrm: normals[ti * 3 + j], col, fin };
                            }
                        }
                    });
                    &[][..]
                } else {
                    own
                };
                for (ti, t) in own.chunks_exact(3).enumerate() {
                    let fi = m.tri_face.get(ti).copied().unwrap_or(0) as usize;
                    let col = colour_of(fi, t);
                    if let Some((on, tint)) = pictured.and_then(|p| self.picture_on(b, p, ti, t, back)) {
                        if spot.has.is_empty() {
                            spot.has = vec![false; own.len() / 3];
                        }
                        spot.has[ti] = true;
                        for (j, k) in t.iter().enumerate() {
                            let own = looks.and_then(|l| l.get(&b.face_names[fi])).map_or(base, |l| self.stage.tint(b.id, l.rgb));
                            let vtx = Vtx { pos: m.positions[*k as usize], nrm: normals[ti * 3 + j], col: own, fin: face_fin.get(fi).copied().unwrap_or(fin) };
                            with_pictures.push(crate::gpu::PicVtx { vtx, on, tint });
                        }
                        continue;
                    }
                    for (j, k) in t.iter().enumerate() {
                        tris.push(Vtx {
                            pos: m.positions[*k as usize],
                            nrm: normals[ti * 3 + j],
                            col,
                            fin: face_fin.get(fi).copied().unwrap_or(fin),
                        });
                    }
                }
                // which are clear; not where colours tell something else
                let glass = |f: &[f32; 3]| f[2] - 2.0 * (f[2] * 0.5 + 0.01).floor() > 0.001;
                if !spot.painted && hangs.is_none() && (through || !matches!(self.ui_cfg.space, Space::Simulation | Space::Generative)) && (glass(&fin) || face_fin.iter().any(glass)) {
                    let mut at = [spot.plain, spot.pictured];
                    for ti in 0..m.indices.len() / 3 {
                        let kind = usize::from(spot.has.get(ti).copied().unwrap_or(false));
                        let from = at[kind];
                        at[kind] += 3;
                        if glass(face_fin.get(m.tri_face.get(ti).copied().unwrap_or(0) as usize).unwrap_or(&fin)) {
                            match dd.clear[kind].last_mut() {
                                Some(r) if r.end == from => r.end += 3,
                                _ => dd.clear[kind].push(from..from + 3),
                            }
                        }
                    }
                }
                spots.insert(b.id, spot);
                if crate::gpu::Style::from_u8(self.ui_cfg.visual_style).edges() {
                    let folds = self.folds_of(b.id, m);
                    for (ei, (_, pts)) in m.edges.iter().enumerate() {
                        if folds.as_ref().is_some_and(|f| !f[ei]) {
                            continue;
                        }
                        let col = if sharp.is_some_and(|s| s.contains(&ei)) {
                            [1.0, 0.1, 0.1]
                        } else {
                            if self.ui_cfg.visual_style == crate::gpu::Style::Wireframe.index() { [0.78, 0.82, 0.88] } else { [0.08, 0.08, 0.1] }
                        };
                        for w in pts.windows(2) {
                            dd.edges.push(Vtx {
                                pos: w[0],
                                nrm: [0.0; 3], fin: crate::gpu::NO_FINISH,
                                col,
                            });
                            dd.edges.push(Vtx {
                                pos: w[1],
                                nrm: [0.0; 3], fin: crate::gpu::NO_FINISH,
                                col,
                            });
                        }
                    }
                }
                let to = [tris.len(), with_pictures.len(), dd.edges.len()];
                dd.parts.last_mut().expect("just put there").iter_mut().zip(to).for_each(|(r, n)| r.end = n as u32);
            }
            self.draw_around(&mut tris, &mut dd);
            // section curves (Make workspace)
            if let Some(z) = self.section {
                for b in s.bodies.iter().filter(|b| b.visible) {
                    let tm = construct_mesh::TriMesh {
                        positions: b.mesh.positions.clone(),
                        indices: b.mesh.indices.clone(),
                    };
                    for pl in construct_mesh::section_z(&tm, z as f64) {
                        for w in pl.windows(2) {
                            dd.xray_lines.push(Vtx {
                                pos: [w[0][0] as f32, w[0][1] as f32, z],
                                nrm: [0.0; 3], fin: crate::gpu::NO_FINISH,
                                col: [1.0, 0.85, 0.2],
                            });
                            dd.xray_lines.push(Vtx {
                                pos: [w[1][0] as f32, w[1][1] as f32, z],
                                nrm: [0.0; 3], fin: crate::gpu::NO_FINISH,
                                col: [1.0, 0.85, 0.2],
                            });
                        }
                    }
                }
            }
            self.mills_draw(&mut dd);
            self.generative_draw(&mut dd, &mut tris);
            // CAM toolpath preview
            if let Some(tp) = &self.cam_preview {
                for p in &tp.passes {
                    let col = match p.kind {
                        construct_slice::cam::MoveKind::Rough => [0.95, 0.65, 0.2],
                        construct_slice::cam::MoveKind::Finish => [0.3, 0.9, 0.4],
                        construct_slice::cam::MoveKind::Drill => [0.9, 0.3, 0.9],
                    };
                    if p.kind == construct_slice::cam::MoveKind::Drill {
                        let c = p.pts[0];
                        for z in [p.z, tp.stock_max.z + 2.0] {
                            dd.lines.push(Vtx { pos: [c.x as f32, c.y as f32, z as f32], nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col });
                        }
                        continue;
                    }
                    let n = p.pts.len();
                    let segs = if p.closed { n } else { n.saturating_sub(1) };
                    for i in 0..segs {
                        for q in [p.pts[i], p.pts[(i + 1) % n]] {
                            dd.lines.push(Vtx { pos: [q.x as f32, q.y as f32, p.z as f32], nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col });
                        }
                    }
                }
            }
            // joints: a short axis line at each joint origin
            for (o, d) in s.joints.values() {
                for p in [*o - *d * 8.0, *o + *d * 8.0] {
                    dd.lines.push(Vtx { pos: p.as_vec3().to_array(), nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col: [0.95, 0.85, 0.2] });
                }
            }
            // construction geometry is drawn in proportion to the model
            let (mut mn, mut mx) = (glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY);
            for p in s.bodies.iter().filter(|b| b.visible).flat_map(|b| b.mesh.positions.iter()) {
                mn = mn.min(glam::Vec3::from_array(*p));
                mx = mx.max(glam::Vec3::from_array(*p));
            }
            let half = if mn.is_finite() { ((mx - mn).length() as f64 * 0.5).max(1e-3) } else { 50.0 };
            self.model_extent = (half * 2.0) as f32;
            if mn.is_finite() {
                self.model_box = (mn, mx);
            }
            self.ana_lines(&mut dd, half * 2.0);
            // construction axes
            for (_, (o, d)) in s.axes.iter().chain(s.axis_copies.iter().map(|(k, a)| (&k.0, a))).filter(|(id, _)| !self.doc.hidden_sketches.contains(id)) {
                for p in [*o - *d * half * 1.5, *o + *d * half * 1.5] {
                    dd.lines.push(Vtx { pos: p.as_vec3().to_array(), nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col: [0.3, 0.8, 0.9] });
                }
            }
            // construction planes
            for (_, fr) in shown_planes(s, &self.doc, self.home_planes()) {
                let c = plane_corners(&fr, half);
                for i in [0, 1, 2, 0, 2, 3] {
                    dd.glass.push(Vtx { pos: c[i].as_vec3().to_array(), nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col: [0.95, 0.65, 0.2] });
                }
                for i in 0..4 {
                    for p in [c[i], c[(i + 1) % 4]] {
                        dd.lines.push(Vtx {
                            pos: p.as_vec3().to_array(),
                            nrm: [0.0; 3], fin: crate::gpu::NO_FINISH,
                            col: [0.9, 0.7, 0.3],
                        });
                    }
                }
            }
        }
        (dd.tris, dd.pictured) = (tris.into(), with_pictures.into());
        self.spots = spots;
        self.draw = Arc::new(dd);
        self.rebuild_top();
    }

    /// Whether a triangle hangs over too far to be printed, while that is shown.
    fn overhangs(&self) -> Option<impl Fn(&construct_geom::BodyMesh, &[u32]) -> bool + use<>> {
        let s = self.scene.as_ref().filter(|_| self.overhang_view)?;
        let bed = s.bodies.iter().filter(|b| b.visible).flat_map(|b| b.mesh.positions.iter().map(|p| p[2])).fold(f32::INFINITY, f32::min);
        let limit = (self.overhang_deg as f64).to_radians().sin();
        Some(move |m: &construct_geom::BodyMesh, t: &[u32]| {
            let p = |k: u32| glam::Vec3::from(m.positions[k as usize]);
            let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).normalize_or_zero();
            let on_bed = t.iter().all(|k| (m.positions[*k as usize][2] - bed).abs() < 1e-3);
            (n.z as f64) < -limit && !on_bed
        })
    }

    /// What the drawn geometry is made of: the same number while that is the same, whatever else
    /// of the design has changed.
    fn drawn_of(&mut self) -> u64 {
        if let Some((rev, k, _)) = &self.drawn_of
            && *rev == self.scene_rev
        {
            return *k;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut meshes = vec![];
        if let Some(s) = &self.scene {
            for b in &s.bodies {
                (b.id, b.visible, matches!(b.kind, SceneBodyKind::Mesh), Arc::as_ptr(&b.mesh) as usize, &b.face_names, &b.edge_names).hash(&mut h);
                meshes.push(b.mesh.clone());
            }
            format!("{:?}{:?}{:?}{:?}{:?}", s.axes, s.axis_copies, s.planes, s.plane_copies, s.joints).hash(&mut h);
        }
        format!("{:?}", self.doc.components).hash(&mut h);
        let k = h.finish();
        self.drawn_of = Some((self.scene_rev, k, meshes));
        k
    }

    /// Marks what is selected and pointed at, and lays the grid under the view.
    fn rebuild_top(&mut self) {
        // the grid's step, and the crossing nearest the middle
        let grid = self.show_grid.then(|| {
            let step = 10f64.powf((self.cam.distance / 10.0).log10().floor()).max(0.01);
            [step, (self.cam.target.x / step).round(), (self.cam.target.y / step).round()].map(f64::to_bits)
        });
        let hover = match &self.hover {
            Some(Hit::Face { body, face, .. }) => Some((true, *body, *face)),
            Some(Hit::Edge { body, edge, .. }) => Some((false, *body, *edge)),
            None => None,
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.draw_key, grid, hover).hash(&mut h);
        // (a form marks nothing, and may be long)
        format!("{:?}{:?}", self.sel, self.dialog.as_ref().map(|d| &d.kind).filter(|k| !matches!(k, FeatureKind::Form { .. }))).hash(&mut h);
        self.measuring.on.then(|| format!("{:?}", self.measuring.picks)).hash(&mut h);
        let key = h.finish().max(1);
        if key == self.top_key {
            return;
        }
        self.top_key = key;
        let mut dd = Top { rev: key, colours: [SEL, HOVER], ..Default::default() };
        if let Some(s) = &self.scene {
            let hangs = self.overhangs();
            for (bi, b) in s.bodies.iter().enumerate() {
                let Some(spot) = self.spots.get(&b.id).filter(|_| b.visible) else { continue };
                let m = &b.mesh;
                // which colour each face has, if one; a study's colours stay
                let marks: Vec<Option<usize>> = b.face_names.iter().enumerate().map(|(fi, n)| {
                    let own = if self.sel_matches_face(b.id, n) { 0 } else if hover == Some((true, bi, fi)) { 1 } else { return None };
                    self.sim_face(b.id, n).is_none().then_some(own)
                }).collect();
                if !spot.painted && marks.iter().any(Option::is_some) {
                    // by colour, and plain or with pictures
                    let mut runs: [[Vec<std::ops::Range<u32>>; 2]; 2] = Default::default();
                    let mut at = [spot.plain, spot.pictured];
                    for (ti, t) in m.indices.chunks_exact(3).enumerate() {
                        let kind = usize::from(spot.has.get(ti).copied().unwrap_or(false));
                        let from = at[kind];
                        at[kind] += 3;
                        let Some(Some(c)) = marks.get(m.tri_face.get(ti).copied().unwrap_or(0) as usize) else { continue };
                        if hangs.as_ref().is_some_and(|f| f(m, t)) {
                            continue;
                        }
                        match runs[*c][kind].last_mut() {
                            Some(r) if r.end == from => r.end += 3,
                            _ => runs[*c][kind].push(from..from + 3),
                        }
                    }
                    for (colour, kinds) in runs.into_iter().enumerate() {
                        for (kind, runs) in kinds.into_iter().enumerate().filter(|k| !k.1.is_empty()) {
                            dd.marked.push(Marked { pictured: kind == 1, colour, runs, body: bi });
                        }
                    }
                }
                if crate::gpu::Style::from_u8(self.ui_cfg.visual_style).edges() {
                    let mut own: Vec<(usize, [f32; 3])> = b.edge_names.iter().enumerate().filter(|(_, n)| self.sel_matches_edge(b.id, n)).map(|(e, _)| (e, SEL)).collect();
                    if let Some((false, body, e)) = hover
                        && body == bi
                    {
                        own.insert(0, (e, HOVER));
                    }
                    if own.is_empty() {
                        continue;
                    }
                    // both halves of a round rim; what is selected over what is pointed at
                    let rims = self.rims_of(b.id, m);
                    for (e, col) in own {
                        for (ei, (_, pts)) in m.edges.iter().enumerate().filter(|(ei, _)| *ei == e || rims[*ei] == Some(e)) {
                            debug_assert!(ei < b.edge_names.len());
                            let from = dd.edges.len() as u32;
                            dd.edges.extend(pts.windows(2).flat_map(|w| [w[0], w[1]]).map(|pos| Vtx { pos, nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col }));
                            dd.edges_of.push((from..dd.edges.len() as u32, bi as u32));
                        }
                    }
                }
            }
        }
        if self.show_grid {
            let step = 10f64
                .powf((self.cam.distance / 10.0).log10().floor())
                .max(0.01);
            let n = 20;
            let ext = step * n as f64;
            let c = |v: f64| (v / step).round() * step;
            let (cx, cy) = (c(self.cam.target.x), c(self.cam.target.y));
            for i in -n..=n {
                let o = i as f64 * step;
                let g = [0.27f32, 0.28, 0.32];
                // not where the axes are: of two lines in one place either may be seen
                let (x, y) = (cx + o, cy + o);
                let along = [(x, [[x, cy - ext], [x, cy + ext]]), (y, [[cx - ext, y], [cx + ext, y]])];
                for (_, ends) in along.into_iter().filter(|l| l.0.abs() > step / 2.0) {
                    dd.lines.extend(ends.map(|p| Vtx { pos: [p[0] as f32, p[1] as f32, 0.0], nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col: g }));
                }
            }
            let big = (ext * 1.2) as f32;
            let reach = |c: f64| ((c - ext).min(-ext * 1.2) as f32, (c + ext).max(ext * 1.2) as f32);
            let ((x0, x1), (y0, y1)) = (reach(cx), reach(cy));
            for (a, b, col) in [
                ([x0, 0.0, 0.0], [x1, 0.0, 0.0], [0.75, 0.3, 0.3]),
                ([0.0, y0, 0.0], [0.0, y1, 0.0], [0.3, 0.7, 0.3]),
                ([0.0, 0.0, 0.0], [0.0, 0.0, big / 2.0], [0.35, 0.45, 0.85]),
            ] {
                dd.lines.push(Vtx {
                    pos: a,
                    nrm: [0.0; 3], fin: crate::gpu::NO_FINISH,
                    col,
                });
                dd.lines.push(Vtx {
                    pos: b,
                    nrm: [0.0; 3], fin: crate::gpu::NO_FINISH,
                    col,
                });
            }
        }
        self.top = Arc::new(dd);
    }
}

// ---- panels ----------------------------------------------------------------------------------

/// A sheet metal field: blank takes the design's rule, and shows what that is.
fn rule_field(ui: &mut egui::Ui, label: &str, text: &mut String, rule: &str, scene: Option<&Scene>, dim: construct_params::Dim) -> bool {
    if !text.trim().is_empty() {
        return expr_field(ui, label, text, scene, dim);
    }
    ui.horizontal(|ui| {
        ui.label(label);
        let r = ui.add(egui::TextEdit::singleline(text).desired_width(120.0).hint_text(rule));
        ui.label(RichText::new("from the rule").weak()).on_hover_text("left blank, it follows the design's sheet metal rule (Rule on the toolbar)");
        r.changed()
    })
    .inner
}

/// A field that may be left blank, with what that means.
fn blank_field(ui: &mut egui::Ui, label: &str, text: &mut String, scene: Option<&Scene>, dim: construct_params::Dim, blank: &str) -> bool {
    if !text.trim().is_empty() {
        return expr_field(ui, label, text, scene, dim);
    }
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::TextEdit::singleline(text).desired_width(120.0).hint_text(blank)).changed()
    })
    .inner
}

/// The boss a new one starts as.
fn first_boss() -> Boss {
    Boss { diameter: "6 mm".into(), height: "10 mm".into(), draft: String::new(), hole: Some(BossHole { diameter: "3 mm".into(), depth: String::new() }), ribs: None }
}

/// The snap hook a new one starts as.
fn first_snap() -> Snap {
    Snap { width: "5 mm".into(), thickness: "1.5 mm".into(), length: "12 mm".into(), hook: "1 mm".into(), tip: "3 mm".into(), catch: String::new(), turn: String::new(), gap: "0.2 mm".into() }
}

/// A field that may be left empty; `none` says what that means.
fn optional_field(ui: &mut egui::Ui, label: &str, text: &mut String, none: &str, scene: Option<&Scene>, dim: construct_params::Dim) -> bool {
    if !text.trim().is_empty() {
        return expr_field(ui, label, text, scene, dim);
    }
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::TextEdit::singleline(text).desired_width(120.0).hint_text(none)).changed()
    })
    .inner
}

fn expr_field(
    ui: &mut egui::Ui,
    label: &str,
    text: &mut String,
    scene: Option<&Scene>,
    dim: construct_params::Dim,
) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        let r = ui.add(egui::TextEdit::singleline(text).desired_width(120.0));
        if let Some(s) = scene
            && !(label.contains("Taper") && text.trim().is_empty())
        {
            match s.params.eval_field(text, dim) {
                Ok(v) => {
                    let shown = if dim == construct_params::Dim::ANGLE {
                        format!("{:.4}°", v.to_degrees())
                    } else if dim == construct_params::Dim::LENGTH {
                        sketcher::fmt_len(v)
                    } else {
                        format!("{v}")
                    };
                    ui.label(RichText::new(format!("= {shown}")).weak());
                }
                Err(e) => {
                    ui.label(RichText::new("!").color(Color32::from_rgb(255, 110, 90)))
                        .on_hover_text(e.to_string());
                }
            }
        }
        r.changed()
    })
    .inner
}

/// How large a construction plane is drawn, of half the model's extent.
const PLANE_SIZE: f64 = 0.6;

/// The construction planes on show, with those patterns make.
fn shown_planes<'a>(s: &'a Scene, doc: &'a Document, also: Option<FeatureId>) -> impl Iterator<Item = (PlaneRef, construct_geom::Frame3)> + use<'a> {
    let own = s.planes.iter().map(|(id, f)| (*id, PlaneRef::Construction(*id), *f));
    let copies = s.plane_copies.iter().map(|(k, f)| (k.0, PlaneRef::Copy(k.0, k.1), *f));
    own.chain(copies).filter(move |x| also == Some(x.0) || !doc.hidden_sketches.contains(&x.0)).map(|x| (x.1, x.2))
}

fn plane_corners(fr: &construct_geom::Frame3, half: f64) -> [DVec3; 4] {
    let (x, y) = (fr.x * half * PLANE_SIZE, fr.y * half * PLANE_SIZE);
    [fr.origin + x + y, fr.origin + x - y, fr.origin - x - y, fr.origin - x + y]
}

/// A construction plane or axis, which a pattern can repeat.
fn is_construction(f: &construct_model::Feature) -> bool {
    matches!(f.kind, FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionPlaneBy { .. } | FeatureKind::ConstructionAxis { .. })
}

fn plane_label(p: &PlaneRef) -> String {
    match p {
        PlaneRef::Origin(o) => format!("{o:?} plane"),
        PlaneRef::Face(f) => labels::face(&f.name),
        PlaneRef::Fixed(_) => "where it was".into(),
        PlaneRef::Construction(id) => labels::feature(&id.to_string()),
        PlaneRef::Copy(id, n) => CONSTRUCTION.with(|c| c.borrow().0.iter().find(|x| x.0 == *p).map(|x| x.1.clone())).unwrap_or_else(|| format!("plane {n} of {id}")),
    }
}

thread_local! {
    /// The document's construction planes and axes, for the pickers (set each frame).
    static CONSTRUCTION: std::cell::RefCell<(Vec<(PlaneRef, String)>, Vec<(AxisRef, String)>)> = Default::default();
}

fn axis_label(a: &AxisRef) -> String {
    match a {
        AxisRef::Construction(id) => labels::feature(&id.to_string()),
        AxisRef::Copy(id, n) => CONSTRUCTION.with(|c| c.borrow().1.iter().find(|x| x.0 == *a).map(|x| x.1.clone())).unwrap_or_else(|| format!("axis {n} of {id}")),
        AxisRef::Origin(o) => format!("{o:?} axis"),
        AxisRef::SketchLine { curve, .. } => format!("sketch line {curve}"),
        AxisRef::Edge(e) => labels::edge(&e.name),
    }
}

impl App {
    fn dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialog.take() else {
            return;
        };
        let upto = d.edit.and_then(|e| self.doc.index_of(e)).unwrap_or(self.doc.features.len());
        let (mut planes, mut axes) = (Vec::new(), Vec::new());
        for f in &self.doc.features[..upto] {
            match f.kind {
                FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionPlaneBy { .. } => planes.push((PlaneRef::Construction(f.id), f.name.clone())),
                FeatureKind::ConstructionAxis { .. } => axes.push((AxisRef::Construction(f.id), f.name.clone())),
                FeatureKind::ConstructionPattern { .. } => {
                    if let Some(s) = &self.scene {
                        planes.extend(s.plane_copies.keys().filter(|k| k.0 == f.id).map(|k| (PlaneRef::Copy(k.0, k.1), format!("{} {}", f.name, k.1))));
                        axes.extend(s.axis_copies.keys().filter(|k| k.0 == f.id).map(|k| (AxisRef::Copy(k.0, k.1), format!("{} {}", f.name, k.1))));
                    }
                }
                FeatureKind::ComponentOrigin { .. } => {
                    let name = self.doc.origin_of(f.id).map_or(&f.name, |c| &c.name);
                    planes.extend(comps::ORIGIN_PLANES.iter().zip(1..).map(|(l, n)| (PlaneRef::Copy(f.id, n), format!("{name} {l}"))));
                    axes.extend(["X", "Y", "Z"].iter().zip(1..).map(|(l, n)| (AxisRef::Copy(f.id, n), format!("{name} {l}"))));
                }
                _ => {}
            }
        }
        CONSTRUCTION.with(|c| *c.borrow_mut() = (planes, axes));
        labels::set_features(&self.doc);
        let mut ok = false;
        let mut split_marks: Vec<(String, egui::Rect)> = Vec::new();
        let mut scripted = customui::Asked::default();
        let mut chained = self.ui_cfg.tangent_chain;
        let (faces_picked, bodies_picked) = (self.sel_faces(), self.sel_bodies());
        let mut form = std::mem::take(&mut self.form);
        let mut cancel = false;
        let mut changed = false;
        let scene = self.scene.clone();
        let sc = scene.as_deref();
        let sketches: Vec<(FeatureId, String)> = self
            .doc
            .active()
            .iter()
            .filter(|f| matches!(f.kind, FeatureKind::Sketch { .. }))
            .map(|f| (f.id, f.name.clone()))
            .collect();
        // each sketch's straight lines (for picking a bend line)
        let rule = self.doc.sheet_rule.clone().unwrap_or_default();
        let sketch_lines: Vec<(FeatureId, Vec<u32>)> = self
            .doc
            .features
            .iter()
            .filter_map(|f| match &f.kind {
                FeatureKind::Sketch { sketch, .. } => Some((f.id, sketch.curves.iter().filter(|c| !c.construction && matches!(c.geom, construct_model::sketch::Geom::Line { .. })).map(|c| c.id).collect())),
                _ => None,
            })
            .collect();
        let mut hole_to = None;
        let body_label = |b: &BodyId| {
            sc.and_then(|s| s.body(*b))
                .map(|x| x.name.clone())
                .unwrap_or_else(|| b.to_string())
        };
        let spot_label = |o: &AlignOn| match o {
            o if o.name().is_empty() => "(click a face, edge or corner)".to_string(),
            AlignOn::Face(f) => labels::face(&f.name),
            AlignOn::Edge { edge, .. } => labels::edge(&edge.name),
            AlignOn::Plane { plane } => plane_label(plane),
            AlignOn::Axis { axis } => axis_label(axis),
            AlignOn::Corner { corner, .. } => format!("a corner of {}", body_label(&corner.body)),
            AlignOn::Sketch { sketch, point } => {
                let name = self.doc.feature(*sketch).map_or_else(|| sketch.to_string(), |f| f.name.clone());
                if point.is_some() { format!("a point of {name}") } else { format!("the plane of {name}") }
            }
            AlignOn::Place { .. } => "a point".into(),
            AlignOn::Spot { spot } => self.doc.feature(*spot).map_or_else(|| spot.to_string(), |f| f.name.clone()),
        };
        let title = format!(
            "{} {}",
            if d.edit.is_some() { "Edit" } else { "New" },
            d.kind.type_name()
        );
        let window = egui::Window::new(title)
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0, 278.0))
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut d.name);
                });
                if matches!(d.kind, FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. } | FeatureKind::BoundaryPatch { .. } | FeatureKind::Extend { .. } | FeatureKind::Ruled { .. } | FeatureKind::Blend { .. }) {
                    let r = ui.checkbox(&mut chained, "Tangent chain").on_hover_text("A click on an edge takes those that run on from it without a corner as well");
                    split_marks.push(("tangent-chain".into(), r.rect));
                }
                ui.separator();
                use construct_params::Dim;
                let mut kind = d.kind.clone();
                let placed = matches!(kind, FeatureKind::Occurrence { .. });
                // what a new move takes
                if d.edit.is_none() && let FeatureKind::Move { translate, axis, angle, .. } | FeatureKind::MoveFaces { translate, axis, angle, .. } = &kind {
                    let faces = matches!(kind, FeatureKind::MoveFaces { .. });
                    let mut to = None;
                    ui.horizontal(|ui| {
                        ui.label("Move");
                        for (n, l, tip) in [(false, "Bodies", "whole bodies, turned about an axis through the origin"), (true, "Faces", "faces of a solid, turned about their middle; what is beside them follows")] {
                            let r = ui.selectable_label(faces == n, l).on_hover_text(tip);
                            split_marks.push((format!("move-{}", l.to_lowercase()), r.rect));
                            if r.clicked() && faces != n {
                                to = Some(n);
                            }
                        }
                    });
                    if let Some(n) = to {
                        let (translate, axis, angle) = (translate.clone(), *axis, angle.clone());
                        d.kind = if n { FeatureKind::MoveFaces { faces: faces_picked.clone(), translate, axis, angle } } else { FeatureKind::Move { bodies: bodies_picked.clone(), translate, axis, angle } };
                        d.field = if n { Field::Faces } else { Field::Bodies };
                        kind = d.kind.clone();
                        changed = true;
                    }
                }
                // what a new mirror takes
                let mirrors = match &kind {
                    FeatureKind::Mirror { plane, .. } => Some((0, plane.clone())),
                    FeatureKind::OccurrencePattern { kind: PatternKind::Mirror { plane }, .. } => Some((1, plane.clone())),
                    FeatureKind::ConstructionPattern { kind: PatternKind::Mirror { plane }, .. } => Some((2, plane.clone())),
                    _ => None,
                };
                if d.edit.is_none() && let Some((was, plane)) = &mirrors {
                    let last = self.doc.active().iter().rev().find(|f| is_construction(f)).map(|f| f.id);
                    ui.horizontal(|ui| {
                        ui.label("Mirror");
                        for (n, l, tip) in [(0, "Bodies", "copies of their own; they can be joined to the original"), (1, "Components", "whole components; the image follows every change to the original"), (2, "Planes, axes", "a construction plane or axis")] {
                            let r = ui.add_enabled(n != 2 || last.is_some(), egui::Button::selectable(*was == n, l)).on_hover_text(tip).on_disabled_hover_text("make a construction plane or axis first");
                            split_marks.push((format!("mirror-{n}"), r.rect));
                            if !r.clicked() || *was == n {
                                continue;
                            }
                            changed = true;
                            let bodies = match &kind {
                                FeatureKind::Mirror { bodies, .. } | FeatureKind::OccurrencePattern { bodies, .. } => bodies.clone(),
                                _ => vec![],
                            };
                            d.field = if n == 2 || !bodies.is_empty() { Field::PlaneFace } else { Field::Bodies };
                            let image = PatternKind::Mirror { plane: plane.clone() };
                            kind = match n {
                                0 => FeatureKind::Mirror { bodies, plane: plane.clone(), join: false, gap: String::new() },
                                1 => {
                                    let mut whole: Vec<BodyId> = Vec::new();
                                    for b in bodies.into_iter().flat_map(|b| self.doc.rigid_group(b)) {
                                        if !whole.contains(&b) {
                                            whole.push(b);
                                        }
                                    }
                                    FeatureKind::OccurrencePattern { bodies: whole, kind: image, skip: vec![] }
                                }
                                _ => FeatureKind::ConstructionPattern { of: last.unwrap_or(FeatureId(0)), kind: image, skip: vec![] },
                            };
                        }
                    });
                }
                // what a new pattern repeats
                if d.edit.is_none() && mirrors.is_none() && matches!(kind, FeatureKind::Pattern { .. } | FeatureKind::OccurrencePattern { .. }) {
                    ui.horizontal(|ui| {
                        ui.label("Repeat");
                        let was = matches!(kind, FeatureKind::OccurrencePattern { .. });
                        for (comps, l, tip) in [(false, "Bodies", "copies of their own; they can be joined to the original"), (true, "Components", "whole components, each copy following every change to the original")] {
                            let r = ui.selectable_label(was == comps, l).on_hover_text(tip);
                            split_marks.push((format!("repeat-{}", l.to_lowercase()), r.rect));
                            if r.clicked() && was != comps {
                                changed = true;
                                d.field = Field::Bodies;
                                kind = match kind.clone() {
                                    FeatureKind::Pattern { bodies, kind, skip, .. } => {
                                        let mut whole: Vec<BodyId> = Vec::new();
                                        for b in bodies.into_iter().flat_map(|b| self.doc.rigid_group(b)) {
                                            if !whole.contains(&b) {
                                                whole.push(b);
                                            }
                                        }
                                        FeatureKind::OccurrencePattern { bodies: whole, kind, skip }
                                    }
                                    FeatureKind::OccurrencePattern { bodies, kind, skip } => FeatureKind::Pattern { bodies, kind, skip, join: false },
                                    k => k,
                                };
                            }
                        }
                    });
                }
                match &mut kind {
                    FeatureKind::Extrude {
                        sketch,
                        profiles,
                        extent,
                        op,
                        targets, taper, faces, wall,
                    } => {
                        changed |= profile_ui(ui, sketch, profiles, faces, &sketches, &mut d);
                        let mut mode = match extent {
                            Extent::Distance(_) => 0,
                            Extent::Symmetric(_) => 1,
                            Extent::TwoSides(..) => 2,
                            Extent::ToFace { .. } => 3,
                        };
                        ui.horizontal(|ui| {
                            ui.label("Direction");
                            for (i, l) in ["One side", "Symmetric", "Two sides", "To face"].iter().enumerate()
                            {
                                if ui.selectable_value(&mut mode, i, *l).changed() {
                                    changed = true;
                                }
                            }
                        });
                        let cur = match extent {
                            Extent::Distance(a) | Extent::Symmetric(a) => a.clone(),
                            Extent::TwoSides(a, _) => a.clone(),
                            Extent::ToFace { .. } => "10 mm".into(),
                        };
                        *extent = match (mode, &*extent) {
                            (0, Extent::Distance(_))
                            | (1, Extent::Symmetric(_))
                            | (2, Extent::TwoSides(..))
                            | (3, Extent::ToFace { .. }) => extent.clone(),
                            (3, _) => {
                                d.field = Field::Face;
                                Extent::ToFace { face: FaceRef { body: BodyId(FeatureId(0), 0), name: String::new(), hint: None }, reverse: false }
                            }
                            (0, _) => Extent::Distance(cur),
                            (1, _) => Extent::Symmetric(cur),
                            _ => Extent::TwoSides(cur.clone(), cur),
                        };
                        match extent {
                            Extent::Distance(a) => {
                                if expr_field(ui, "Distance", a, sc, Dim::LENGTH) {
                                    changed = true;
                                    if !faces.is_empty()
                                        && let Some(Ok(v)) = sc.map(|s| s.params.eval_field(a, Dim::LENGTH))
                                    {
                                        *op = face_op(*op, v);
                                    }
                                }
                            }
                            Extent::Symmetric(a) => {
                                changed |= expr_field(ui, "Total", a, sc, Dim::LENGTH)
                            }
                            Extent::TwoSides(a, b) => {
                                changed |= expr_field(ui, "Side 1", a, sc, Dim::LENGTH);
                                changed |= expr_field(ui, "Side 2", b, sc, Dim::LENGTH);
                            }
                            Extent::ToFace { face, reverse } => {
                                field_btn(ui, Field::Face, format!("To face: {}", if face.name.is_empty() { "(pick one)" } else { face.name.as_str() }), &mut d);
                                changed |= ui.checkbox(reverse, "Opposite direction").changed();
                            }
                        }
                        changed |= op_combo(ui, op);
                        changed |= expr_field(ui, "Taper angle", taper, sc, Dim::ANGLE);
                        let mut thin = wall.is_some();
                        let r = ui.checkbox(&mut thin, "Thin wall").on_hover_text("make a wall along the profile instead of filling it; works along open lines too");
                        split_marks.push(("wall".into(), r.rect));
                        if r.changed() {
                            *wall = thin.then(|| construct_model::Wall { thickness: "2 mm".into(), side: Default::default() });
                            changed = true;
                        }
                        if let Some(w) = wall {
                            use construct_model::WallSide as Side;
                            changed |= expr_field(ui, "Wall thickness", &mut w.thickness, sc, Dim::LENGTH);
                            ui.horizontal(|ui| {
                                for (v, t, tip) in [
                                    (Side::Inside, "Inside", "in the profile's material; on open lines, the left of their direction"),
                                    (Side::Outside, "Outside", "outside the profile's material; on open lines, the right of their direction"),
                                    (Side::Centre, "Centre", "half on either side"),
                                ] {
                                    let r = ui.selectable_value(&mut w.side, v, t).on_hover_text(tip);
                                    split_marks.push((format!("wall-{v:?}"), r.rect));
                                    changed |= r.changed();
                                }
                            });
                        }
                        if *op != BodyOp::NewBody {
                            field_btn(
                                ui,
                                Field::Targets,
                                format!(
                                    "Bodies: {}",
                                    if targets.is_empty() {
                                        "automatic".into()
                                    } else {
                                        targets
                                            .iter()
                                            .map(body_label)
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    }
                                ),
                                &mut d,
                            );
                        }
                    }
                    FeatureKind::Revolve {
                        sketch,
                        profiles,
                        axis,
                        angle,
                        op,
                        targets,
                        faces,
                    } => {
                        changed |= profile_ui(ui, sketch, profiles, faces, &sketches, &mut d);
                        changed |= axis_ui(ui, axis, &mut d.field, Field::AxisEdge);
                        changed |= expr_field(ui, "Angle", angle, sc, Dim::ANGLE);
                        changed |= op_combo(ui, op);
                        if *op != BodyOp::NewBody {
                            field_btn(
                                ui,
                                Field::Targets,
                                format!(
                                    "Bodies: {}",
                                    if targets.is_empty() {
                                        "automatic".into()
                                    } else {
                                        targets.len().to_string()
                                    }
                                ),
                                &mut d,
                            );
                        }
                    }
                    FeatureKind::SurfacePrimitive { kind: pk, plane, origin } => {
                        changed |= primitive_ui(ui, pk, sc);
                        changed |= plane_ui(ui, plane, &mut d.field);
                        ui.label("Position on the plane");
                        for (l, t) in ["X", "Y", "Offset"].iter().zip(origin.iter_mut()) {
                            changed |= expr_field(ui, l, t, sc, Dim::LENGTH);
                        }
                        if matches!(pk, PrimitiveKind::Box { .. } | PrimitiveKind::Cylinder { .. } | PrimitiveKind::Cone { .. }) {
                            ui.label(RichText::new("The sides only, open at the ends. Boundary Patch closes them.").weak().small());
                        }
                    }
                    FeatureKind::Form { cage, plane, op, .. } => {
                        changed |= forms::panel(ui, &mut form, cage, &mut split_marks);
                        ui.separator();
                        changed |= plane_ui(ui, plane, &mut d.field);
                        changed |= op_combo(ui, op);
                    }
                    FeatureKind::Primitive {
                        kind: pk,
                        plane,
                        origin,
                        op,
                        targets: _,
                    } => {
                        changed |= primitive_ui(ui, pk, sc);
                        changed |= plane_ui(ui, plane, &mut d.field);
                        ui.label("Position on the plane");
                        for (l, t) in ["X", "Y", "Offset"].iter().zip(origin.iter_mut()) {
                            changed |= expr_field(ui, l, t, sc, Dim::LENGTH);
                        }
                        changed |= op_combo(ui, op);
                    }
                    FeatureKind::Fillet { edges, radius, radius_end, how } => changed |= roundui::ui(ui, &mut d, (edges, radius, radius_end, how), sc, &mut split_marks),
                    FeatureKind::Extend { edges, distance, natural } => {
                        field_btn(ui, Field::Edges, format!("Free edges: {}", edges.len()), &mut d);
                        changed |= expr_field(ui, "Distance", distance, sc, Dim::LENGTH);
                        ui.horizontal(|ui| {
                            ui.label("Extend type");
                            changed |= ui.selectable_value(natural, true, "Natural").on_hover_text("The surface continues as itself").changed();
                            changed |= ui.selectable_value(natural, false, "Tangent").on_hover_text("The surface runs on straight along its tangent").changed();
                        });
                    }
                    FeatureKind::Chamfer { edges, distance, kind, second, flip } => {
                        field_btn(ui, Field::Edges, format!("Edges: {}", edges.len()), &mut d);
                        ui.horizontal(|ui| {
                            ui.label("Chamfer type");
                            for (k, l) in [(ChamferType::Equal, "Equal"), (ChamferType::TwoDistances, "Two distances"), (ChamferType::DistanceAngle, "Distance and angle")] {
                                if ui.selectable_value(kind, k, l).clicked() {
                                    *second = match k {
                                        ChamferType::Equal => String::new(),
                                        ChamferType::TwoDistances => distance.clone(),
                                        ChamferType::DistanceAngle => "45 deg".into(),
                                    };
                                    changed = true;
                                }
                            }
                        });
                        match kind {
                            ChamferType::Equal => changed |= expr_field(ui, "Distance", distance, sc, Dim::LENGTH),
                            ChamferType::TwoDistances => {
                                changed |= expr_field(ui, "Distance 1", distance, sc, Dim::LENGTH);
                                changed |= expr_field(ui, "Distance 2", second, sc, Dim::LENGTH);
                            }
                            ChamferType::DistanceAngle => {
                                changed |= expr_field(ui, "Distance", distance, sc, Dim::LENGTH);
                                changed |= expr_field(ui, "Angle", second, sc, Dim::ANGLE);
                            }
                        }
                        if *kind != ChamferType::Equal {
                            changed |= ui.checkbox(flip, "Flip (swap the faces)").changed();
                        }
                    }
                    FeatureKind::Shell {
                        body,
                        open_faces,
                        thickness,
                    } => {
                        ui.label(format!("Body: {}", body_label(body)));
                        field_btn(
                            ui,
                            Field::OpenFaces,
                            format!("Faces to remove: {}", open_faces.len()),
                            &mut d,
                        );
                        changed |= expr_field(ui, "Thickness (inside)", thickness, sc, Dim::LENGTH);
                    }
                    FeatureKind::Combine {
                        target,
                        tools,
                        op,
                        keep_tools,
                    } => {
                        field_btn(
                            ui,
                            Field::Target,
                            format!("Target: {}", body_label(target)),
                            &mut d,
                        );
                        field_btn(
                            ui,
                            Field::Tools,
                            format!(
                                "Tools: {}",
                                tools.iter().map(body_label).collect::<Vec<_>>().join(", ")
                            ),
                            &mut d,
                        );
                        changed |= op_combo(ui, op);
                        changed |= ui.checkbox(keep_tools, "Keep tool bodies").changed();
                    }
                    FeatureKind::BoundaryFill { tools, planes, cells, op, targets, remove_tools } => {
                        field_btn(ui, Field::Tools, format!("Tools: {}", if tools.is_empty() { "click bodies".into() } else { tools.iter().map(body_label).collect::<Vec<_>>().join(", ") }), &mut d);
                        changed |= planes_ui(ui, planes, &mut d.field);
                        // the cells the preview found
                        let id = d.edit.unwrap_or(FeatureId(self.doc.next_feature));
                        let found = sc.and_then(|s| s.status.get(&id)).map(|s| s.cells.clone()).unwrap_or_default();
                        if found.is_empty() {
                            ui.label(RichText::new("No cells yet: pick tool bodies (and planes) that enclose space.").weak());
                        } else {
                            ui.horizontal(|ui| {
                                ui.label(format!("Cells ({} found)", found.len()));
                                if ui.small_button("All").clicked() && !cells.is_empty() {
                                    cells.clear();
                                    changed = true;
                                }
                            });
                            ui.label(RichText::new("Tick cells here or click their numbers on the canvas.").weak().small());
                            egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                                for (i, c) in found.iter().enumerate() {
                                    let n = i + 1;
                                    let mut on = cells.is_empty() || cells.contains(&n);
                                    let text = format!(
                                        "{n}  {}  {} mm³  at ({}, {}, {})",
                                        if c.inside { "inside" } else { "pocket" },
                                        fmt_step((c.volume * 100.0).round() / 100.0),
                                        fmt_step((c.centroid.x * 100.0).round() / 100.0),
                                        fmt_step((c.centroid.y * 100.0).round() / 100.0),
                                        fmt_step((c.centroid.z * 100.0).round() / 100.0)
                                    );
                                    if ui.checkbox(&mut on, text).changed() {
                                        changed |= toggle_cell(cells, n, found.len());
                                    }
                                }
                            });
                        }
                        changed |= op_combo(ui, op);
                        if *op != BodyOp::NewBody {
                            field_btn(ui, Field::Targets, format!("Bodies: {}", if targets.is_empty() { "automatic".into() } else { targets.iter().map(body_label).collect::<Vec<_>>().join(", ") }), &mut d);
                        }
                        changed |= ui.checkbox(remove_tools, "Remove tools").changed();
                    }
                    FeatureKind::Move {
                        bodies,
                        translate,
                        axis,
                        angle,
                    }
                    | FeatureKind::Occurrence { bodies, translate, axis, angle } => {
                        let text = format!("Bodies: {}", bodies.iter().map(body_label).collect::<Vec<_>>().join(", "));
                        if placed && d.edit.is_some() {
                            // the components made for the copies go by their order
                            ui.label(text);
                        } else {
                            field_btn(ui, Field::Bodies, text, &mut d);
                        }
                        if placed {
                            ui.label(RichText::new("Follows its original: change that, and this changes.").small().weak());
                        }
                        for (l, t) in ["ΔX", "ΔY", "ΔZ"].iter().zip(translate.iter_mut()) {
                            changed |= expr_field(ui, l, t, sc, Dim::LENGTH);
                        }
                        ui.horizontal(|ui| {
                            ui.label("Rotate about");
                            for a in [OriginAxis::X, OriginAxis::Y, OriginAxis::Z] {
                                changed |= ui.selectable_value(axis, a, format!("{a:?}")).changed();
                            }
                        });
                        changed |= expr_field(ui, "Angle", angle, sc, Dim::ANGLE);
                    }
                    FeatureKind::ComponentOrigin { base, translate, angle } => {
                        changed |= plane_ui(ui, base, &mut d.field);
                        for (l, t) in ["Along X", "Along Y", "Away from it"].iter().zip(translate.iter_mut()) {
                            changed |= expr_field(ui, l, t, sc, Dim::LENGTH);
                        }
                        changed |= expr_field(ui, "Turned", angle, sc, Dim::ANGLE);
                        ui.label(RichText::new("What was made on its planes goes along.").small().weak());
                    }
                    FeatureKind::Mirror {
                        bodies,
                        plane,
                        join,
                        gap,
                    } => {
                        field_btn(
                            ui,
                            Field::Bodies,
                            format!(
                                "Bodies: {}",
                                bodies.iter().map(body_label).collect::<Vec<_>>().join(", ")
                            ),
                            &mut d,
                        );
                        changed |= plane_ui(ui, plane, &mut d.field);
                        let r = ui.checkbox(join, "Join to original");
                        split_marks.push(("mirror-join".into(), r.rect));
                        changed |= r.changed();
                        let sheets = sc.is_some_and(|s| s.bodies.iter().any(|b| bodies.contains(&b.id) && matches!(b.kind, SceneBodyKind::Sheet { .. })));
                        if *join && sheets {
                            let mut g = if gap.is_empty() { "0.01 mm".to_string() } else { gap.clone() };
                            if expr_field(ui, "Sew within", &mut g, sc, Dim::LENGTH) {
                                *gap = g;
                                changed = true;
                            }
                            ui.label(RichText::new("Surfaces are sewn where their edges meet, and become a solid if that closes them.").weak().small());
                        }
                    }
                    FeatureKind::Pattern {
                        bodies,
                        kind: pk,
                        join,
                        skip,
                    } => {
                        field_btn(
                            ui,
                            Field::Bodies,
                            format!(
                                "Bodies: {}",
                                bodies.iter().map(body_label).collect::<Vec<_>>().join(", ")
                            ),
                            &mut d,
                        );
                        changed |= pattern_kind_ui(ui, pk, &mut d.field, sc, &sketches, &mut split_marks);
                        let made = sc.and_then(|s| s.status.get(&d.edit.unwrap_or(FeatureId(self.doc.next_feature)))).map_or(0, |s| s.copies.len());
                        changed |= left_out_ui(ui, skip, made);
                        changed |= ui.checkbox(join, "Join to original").changed();
                    }
                    FeatureKind::ConstructionPattern { of, kind: pk, skip } => {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Repeat");
                            for f in self.doc.features[..upto].iter().filter(|f| is_construction(f)) {
                                let r = ui.selectable_label(*of == f.id, &f.name);
                                split_marks.push((format!("repeat-{}", f.name), r.rect));
                                if r.clicked() && *of != f.id {
                                    *of = f.id;
                                    changed = true;
                                }
                            }
                        });
                        changed |= pattern_kind_ui(ui, pk, &mut d.field, sc, &sketches, &mut split_marks);
                        let made = sc.and_then(|s| s.status.get(&d.edit.unwrap_or(FeatureId(self.doc.next_feature)))).map_or(0, |s| s.copies.len());
                        if mirrors.is_none() {
                            changed |= left_out_ui(ui, skip, made);
                        }
                    }
                    FeatureKind::OccurrencePattern { bodies, kind: pk, skip } => {
                        let mut names: Vec<String> = Vec::new();
                        for b in bodies.iter() {
                            let n = self.doc.component_of(*b).map_or_else(|| body_label(b), |c| c.name.clone());
                            if !names.contains(&n) {
                                names.push(n);
                            }
                        }
                        let l = if names.is_empty() { format!("Click the components to {}", if mirrors.is_some() { "mirror" } else { "repeat" }) } else { format!("Components: {}", names.join(", ")) };
                        field_btn(ui, Field::Bodies, l, &mut d);
                        changed |= pattern_kind_ui(ui, pk, &mut d.field, sc, &sketches, &mut split_marks);
                        let made = sc.and_then(|s| s.status.get(&d.edit.unwrap_or(FeatureId(self.doc.next_feature)))).map_or(0, |s| s.copies.len());
                        if mirrors.is_none() {
                            changed |= left_out_ui(ui, skip, made);
                        }
                        ui.label(RichText::new(if mirrors.is_some() { "The image follows what is done to the original. It is another part: give it a part number of its own." } else { "Every copy follows what is done to the original." }).weak().small());
                    }
                    FeatureKind::FeaturePattern { feature, body, faces, also, .. } | FeatureKind::FeatureMirror { feature, body, faces, also, .. } => {
                        // earlier features of the timeline, by name
                        let earlier: Vec<(FeatureId, String)> = self
                            .doc
                            .active()
                            .iter()
                            .take_while(|f| Some(f.id) != d.edit)
                            .filter(|f| !matches!(f.kind, FeatureKind::Sketch { .. }))
                            .map(|f| (f.id, format!("{} ({})", f.name, f.kind.type_name())))
                            .collect();
                        let cur = earlier.iter().find(|(i, _)| i == feature).map(|(_, n)| n.clone()).unwrap_or_else(|| feature.to_string());
                        let picked = faces.is_some();
                        if let Some(f) = faces {
                            let n = if f.is_empty() { "click the faces of a hole, pocket or boss".to_string() } else { f.len().to_string() };
                            field_btn(ui, Field::Faces, format!("Faces: {n}"), &mut d);
                        } else {
                        ui.horizontal(|ui| {
                            ui.label("Feature");
                            egui::ComboBox::from_id_salt("featpattern-src").selected_text(cur).show_ui(ui, |ui| {
                                for (id, n) in &earlier {
                                    changed |= ui.selectable_value(feature, *id, n).changed();
                                }
                            });
                        });
                        also.retain(|f| f != feature);
                        let mut gone = None;
                        for (i, f) in also.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label("and").on_hover_text("repeated in the order of the timeline");
                                ui.label(earlier.iter().find(|(id, _)| id == f).map_or_else(|| f.to_string(), |(_, n)| n.clone()));
                                let r = ui.small_button("×").on_hover_text("leave it out");
                                split_marks.push((format!("also-out{i}"), r.rect));
                                if r.clicked() {
                                    gone = Some(i);
                                }
                            });
                        }
                        if let Some(i) = gone {
                            also.remove(i);
                            changed = true;
                        }
                        let more: Vec<&(FeatureId, String)> = earlier.iter().filter(|(id, _)| id != feature && !also.contains(id)).collect();
                        if !more.is_empty() {
                            let r = ui.menu_button("Add a feature…", |ui| {
                                for (id, n) in more {
                                    let r = ui.button(n);
                                    split_marks.push((format!("also-{id}"), r.rect));
                                    if r.clicked() {
                                        also.push(*id);
                                        changed = true;
                                        ui.close();
                                    }
                                }
                            });
                            split_marks.push(("also-add".into(), r.response.rect));
                        }
                        field_btn(ui, Field::Body, format!("Body: {}", body_label(body)), &mut d);
                        }
                        match &mut kind {
                            FeatureKind::FeaturePattern { kind: pk, skip, .. } => {
                                changed |= pattern_kind_ui(ui, pk, &mut d.field, sc, &sketches, &mut split_marks);
                                let made = sc.and_then(|s| s.status.get(&d.edit.unwrap_or(FeatureId(self.doc.next_feature)))).map_or(0, |s| s.copies.len());
                                changed |= left_out_ui(ui, skip, made);
                                ui.label(RichText::new(if picked { "Repeats the hole, pocket or boss the faces form." } else { "Repeats the material the features added and removed." }).weak().small());
                            }
                            FeatureKind::FeatureMirror { plane, .. } => {
                                changed |= plane_ui(ui, plane, &mut d.field);
                                ui.label(RichText::new(if picked { "Mirrors the hole, pocket or boss the faces form." } else { "Mirrors the material the features added and removed." }).weak().small());
                            }
                            _ => {}
                        }
                    }
                    FeatureKind::ConstructionPlane { base, offset } => {
                        changed |= plane_ui(ui, base, &mut d.field);
                        changed |= expr_field(ui, "Offset", offset, sc, Dim::LENGTH);
                    }
                    FeatureKind::Sketch { plane, projected, .. } if projected.iter().any(|p| matches!(p, ProjectRef::MeshSection { .. })) => {
                        for p in projected.iter_mut() {
                            let ProjectRef::MeshSection { body, offset, tolerance } = p else { continue };
                            field_btn_for(ui, Field::Body, format!("Mesh: {}", body_label(body)), &mut d.field);
                            if plane_ui(ui, plane, &mut d.field) {
                                if let Some(o) = sc.and_then(|s| middle_offset(s, *body, plane)) {
                                    *offset = o;
                                }
                                changed = true;
                            }
                            changed |= expr_field(ui, "Cut height", offset, sc, Dim::LENGTH);
                            changed |= expr_field(ui, "Fit within", tolerance, sc, Dim::LENGTH);
                            ui.label(RichText::new("The outline is drawn on the plane itself. It follows the mesh, and works like any sketch: extrude it, or open it to draw more.").weak().small());
                        }
                    }
                    FeatureKind::Sketch { .. }
                    | FeatureKind::Base { .. }
                    | FeatureKind::ImportStep { .. }
                    | FeatureKind::ImportMesh { .. } => {
                        ui.label("Nothing to edit here.");
                    }
                    k @ FeatureKind::Custom { .. } => {
                        let window = self.script.open.then(|| self.script.text());
                        changed |= customui::ui(ui, k, sc, window, &mut scripted, &mut split_marks);
                        if let FeatureKind::Custom { on, op, .. } = k {
                            ui.label("Stands on");
                            changed |= plane_ui(ui, on, &mut d.field);
                            changed |= op_combo(ui, op);
                        }
                    }
                    FeatureKind::Insert { source, on, .. } => {
                        ui.label(format!("From: {source}"));
                        ui.label("Stands on");
                        changed |= plane_ui(ui, on, &mut d.field);
                    }
                    FeatureKind::Derive { bodies, source, place, params, attachment } => {
                        ui.label(format!("From: {source}"));
                        ui.label("Bodies");
                        // as typed for as long as it is being typed: a comma at the end is on its way to
                        // another name
                        let typed = egui::Id::unique("derive-bodies");
                        let mut list = ui.data(|d| d.get_temp::<String>(typed)).unwrap_or_else(|| bodies.join(", "));
                        let r = ui.add(egui::TextEdit::singleline(&mut list).hint_text("all bodies")).on_hover_text("names of the bodies to bring, separated by commas");
                        split_marks.push(("derive-bodies".into(), r.rect));
                        if r.changed() {
                            *bodies = list.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                            changed = true;
                        }
                        if r.has_focus() {
                            ui.data_mut(|d| d.insert_temp(typed, list));
                        } else {
                            ui.data_mut(|d| d.remove::<String>(typed));
                        }
                        let mut p = place.clone().unwrap_or_default();
                        let mut moved = false;
                        for (l, t) in ["ΔX", "ΔY", "ΔZ"].iter().zip(p.translate.iter_mut()) {
                            moved |= expr_field(ui, l, t, sc, Dim::LENGTH);
                        }
                        ui.horizontal(|ui| {
                            ui.label("Rotate about");
                            for a in [OriginAxis::X, OriginAxis::Y, OriginAxis::Z] {
                                moved |= ui.selectable_value(&mut p.axis, a, format!("{a:?}")).changed();
                            }
                        });
                        moved |= expr_field(ui, "Angle", &mut p.angle, sc, Dim::ANGLE);
                        if moved {
                            *place = Some(p);
                            changed = true;
                        }
                        let key = attachment.clone();
                        let same = self.derived_params.as_ref().is_some_and(|(k, n, _)| *k == key && Some(*n) == self.doc.attachments.get(&key).map(Vec::len));
                        if !same {
                            let list = construct_io::embedded(&self.doc, &key).map(|s| construct_io::parameters(&s)).unwrap_or_default();
                            self.derived_params = Some((key.clone(), self.doc.attachments.get(&key).map_or(0, Vec::len), list));
                        }
                        let list = self.derived_params.as_ref().map(|l| &l.2[..]).unwrap_or_default();
                        if !list.is_empty() {
                            ui.separator();
                            ui.label("Parameters to bring along");
                            egui::ScrollArea::vertical().id_salt("derived-params").max_height(160.0).show(ui, |ui| {
                                for (name, value) in list {
                                    let at = params.iter().position(|p| p.from == *name);
                                    let (mut on, to) = (at.is_some(), at.map(|i| params[i].to.clone()).filter(|t| t != name));
                                    let r = ui.checkbox(&mut on, format!("{name} = {value}{}", to.map(|t| format!("  as {t}")).unwrap_or_default()));
                                    split_marks.push((format!("bring-{name}"), r.rect));
                                    if r.changed() {
                                        match at {
                                            Some(i) => drop(params.remove(i)),
                                            None => params.push(DerivedParam { from: name.clone(), to: construct_io::free_name(&self.doc, params, source, name) }),
                                        }
                                    }
                                }
                            });
                            ui.label(RichText::new("One no longer ticked stays here as a parameter of its own.").weak().small());
                        }
                    }
                    FeatureKind::Hole { sketch, place, kind, diameter, depth, tip_angle, thread, .. } => {
                        let (c, to) = holeui::place_ui(ui, place, &mut d.field, sc, &spot_label, &mut split_marks);
                        changed |= c;
                        hole_to = to;
                        if place.is_none() {
                            changed |= sketch_combo(ui, sketch, &sketches);
                        }
                        changed |= holeui::shape_ui(ui, kind, diameter, sc, self.doc.units, &mut split_marks);
                        let r = egui::ComboBox::from_label("Thread").height(420.0).selected_text(if thread.is_empty() { "(none)" } else { thread.as_str() }).show_ui(ui, |ui| {
                            changed |= ui.selectable_value(thread, String::new(), "(none)").changed();
                            for &(d, pitch) in construct_model::thread::SIZES {
                                let t = construct_model::thread::Thread { diameter: d, pitch };
                                let r = ui.selectable_label(*thread == t.label(), t.label());
                                split_marks.push((format!("thread-{}", t.label()), r.rect));
                                if r.clicked() {
                                    *thread = t.label();
                                    *diameter = format!("{} mm", t.drill());
                                    changed = true;
                                }
                            }
                        });
                        r.response.clone().on_hover_text("sets the diameter to the hole for tapping it; drawings name the thread");
                        split_marks.push(("thread".into(), r.response.rect));
                        changed |= expr_field(ui, "Diameter", diameter, sc, Dim::LENGTH);
                        let mut thru = matches!(depth, HoleDepth::ThroughAll);
                        if ui.checkbox(&mut thru, "Through all").changed() {
                            *depth = if thru { HoleDepth::ThroughAll } else { HoleDepth::Distance("10 mm".into()) };
                            changed = true;
                        }
                        if let HoleDepth::Distance(t) = depth {
                            changed |= expr_field(ui, "Depth", t, sc, Dim::LENGTH);
                        }
                        changed |= expr_field(ui, "Tip angle", tip_angle, sc, Dim::ANGLE);
                        field_btn(ui, Field::Targets, "Bodies to cut (default: all)".into(), &mut d);
                    }
                    FeatureKind::Align { with, from, to, flush, slide, offset, angle, .. } => {
                        for (field, what, key, on) in [(Field::Face, "Move", "align-from", &mut *from), (Field::ToFace, "Onto", "align-to", &mut *to)] {
                            field_btn(ui, field, format!("{what}: {}", spot_label(on)), &mut d);
                            changed |= points::ends_ui(ui, key, on, sc, &mut split_marks);
                        }
                        let mut lands: Vec<(String, AlignOn)> = [OriginPlane::XY, OriginPlane::XZ, OriginPlane::YZ].map(|p| (format!("{p:?}"), AlignOn::Plane { plane: PlaneRef::Origin(p) })).to_vec();
                        lands.extend([OriginAxis::X, OriginAxis::Y, OriginAxis::Z].map(|a| (format!("{a:?}"), AlignOn::Axis { axis: AxisRef::Origin(a) })));
                        CONSTRUCTION.with(|c| {
                            let c = c.borrow();
                            lands.extend(c.0.iter().map(|(p, n)| (n.clone(), AlignOn::Plane { plane: p.clone() })));
                            lands.extend(c.1.iter().map(|(a, n)| (n.clone(), AlignOn::Axis { axis: a.clone() })));
                        });
                        if let Some(s) = sc {
                            lands.extend(s.sketches.keys().filter(|f| self.doc.index_of(**f).is_some_and(|i| i < upto)).filter_map(|f| Some((self.doc.feature(*f)?.name.clone(), AlignOn::Sketch { sketch: *f, point: None }))));
                        }
                        if let Some(s) = sc {
                            lands.extend(s.points.keys().filter(|f| self.doc.index_of(**f).is_some_and(|i| i < upto)).filter_map(|f| Some((self.doc.feature(*f)?.name.clone(), AlignOn::Spot { spot: *f }))));
                        }
                        let typed = if let AlignOn::Place { .. } = to { to.clone() } else { AlignOn::Place { place: ["0 mm"; 3].map(String::from) } };
                        lands.push(("Point".into(), typed));
                        ui.horizontal_wrapped(|ui| {
                            ui.label("   or onto");
                            for (name, on) in lands {
                                let r = ui.selectable_label(*to == on, &name);
                                split_marks.push((format!("align-{name}"), r.rect));
                                if r.clicked() {
                                    changed |= *to != on;
                                    *to = on;
                                }
                            }
                        });
                        if let AlignOn::Place { place } = to {
                            for (axis, v) in ["X", "Y", "Z"].into_iter().zip(place) {
                                changed |= expr_field(ui, axis, v, sc, Dim::LENGTH);
                            }
                        }
                        let text = if with.is_empty() { "Take along: (click bodies)".into() } else { format!("Take along: {}", with.iter().map(body_label).collect::<Vec<_>>().join(", ")) };
                        let r = ui.selectable_label(d.field == Field::Bodies, text).on_hover_text("bodies that move with it, keeping their places to it");
                        if r.clicked() {
                            d.field = Field::Bodies;
                        }
                        split_marks.push(("align-with".into(), r.rect));
                        // a point has no direction to turn by
                        let points = from.is_point() || to.is_point();
                        if !points {
                            let r = ui.checkbox(slide, "Slide only (do not turn)");
                            split_marks.push(("align-slide".into(), r.rect));
                            changed |= r.changed();
                        }
                        let slides = *slide || points;
                        if !slides {
                            ui.horizontal(|ui| {
                                ui.label("Direction");
                                changed |= ui.selectable_value(flush, false, "Mate (face to face)").changed();
                                changed |= ui.selectable_value(flush, true, "Flush (same way)").changed();
                            });
                        }
                        if !(from.is_point() && to.is_point()) {
                            changed |= expr_field(ui, "Offset", offset, sc, Dim::LENGTH);
                        }
                        if !slides {
                            changed |= expr_field(ui, "Angle", angle, sc, Dim::ANGLE);
                        }
                        ui.label(RichText::new(if slides { "The moving body slides so the two points meet." } else { "The moving body turns so the two line up, and slides so their middles meet." }).small().weak());
                    }
                    FeatureKind::SplitFace { faces, sketch, way, by, .. } => {
                        field_btn(ui, Field::Faces, format!("Faces to split: {}", faces.len()), &mut d);
                        ui.horizontal(|ui| {
                            ui.label("Split with");
                            let was = match by { None => 0, Some(FaceCutter::Plane(_)) => 1, Some(FaceCutter::Face { .. }) => 2, Some(FaceCutter::Body(_)) => 3 };
                            for (i, l, tip) in [
                                (0, "Sketch", "all the curves of a sketch"),
                                (1, "Plane", "an origin plane, a construction plane or the plane of a flat face"),
                                (2, "Face", "one face, where it crosses them"),
                                (3, "Body", "a surface or another solid, where it crosses them"),
                            ] {
                                let r = ui.selectable_label(was == i, l).on_hover_text(tip);
                                split_marks.push((format!("splitface-{}", l.to_lowercase()), r.rect));
                                if r.clicked() && was != i {
                                    changed = true;
                                    let none = BodyId(FeatureId(0), 0);
                                    (*by, d.field) = match i {
                                        0 => (None, Field::Faces),
                                        1 => (Some(FaceCutter::Plane(PlaneRef::Origin(OriginPlane::XY))), Field::PlaneFace),
                                        2 => (Some(FaceCutter::Face { face: FaceRef { body: none, name: String::new(), hint: None }, extend: false }), Field::Tools),
                                        _ => (Some(FaceCutter::Body(none)), Field::Tools),
                                    };
                                }
                            }
                        });
                        match by {
                            None => {
                                let mut id = sketch.unwrap_or(FeatureId(0));
                                if sketch_combo(ui, &mut id, &sketches) {
                                    *sketch = Some(id);
                                    changed = true;
                                }
                                ui.label("Curves go onto the faces");
                                ui.horizontal(|ui| {
                                    for (l, w, tip) in [
                                        ("Square", CurveWay::Normal, "square to the sketch"),
                                        ("Along", CurveWay::Along(AxisRef::Origin(OriginAxis::Z)), "along an axis or an edge"),
                                        ("Closest", CurveWay::Closest, "each point to the nearest one on the face"),
                                    ] {
                                        let on = std::mem::discriminant(way) == std::mem::discriminant(&w);
                                        let r = ui.selectable_label(on, l).on_hover_text(tip);
                                        split_marks.push((format!("way-{}", l.to_lowercase()), r.rect));
                                        if r.clicked() && !on {
                                            *way = w;
                                            changed = true;
                                        }
                                    }
                                });
                                if let CurveWay::Along(a) = way {
                                    changed |= axis_ui(ui, a, &mut d.field, Field::AxisEdge);
                                }
                            }
                            Some(FaceCutter::Plane(p)) => changed |= plane_ui(ui, p, &mut d.field),
                            Some(FaceCutter::Body(b)) if b.0.0 == 0 => field_btn(ui, Field::Tools, "Click the surface or solid to split with".into(), &mut d),
                            Some(FaceCutter::Body(b)) => field_btn(ui, Field::Tools, format!("Splitting body: {}", body_label(b)), &mut d),
                            Some(FaceCutter::Face { face, extend }) => {
                                let l = if face.name.is_empty() { "Click the face to split with".into() } else { format!("Splitting face: {}", labels::face(&face.name)) };
                                field_btn(ui, Field::Tools, l, &mut d);
                                let r = ui.checkbox(extend, "Extend past its edges").on_hover_text("for a flat face");
                                split_marks.push(("splitface-extend".into(), r.rect));
                                changed |= r.changed();
                            }
                        }
                    }
                    FeatureKind::Draft { faces, plane, angle, flip } => {
                        field_btn(ui, Field::Faces, format!("Faces: {}", faces.len()), &mut d);
                        changed |= plane_ui(ui, plane, &mut d.field);
                        changed |= expr_field(ui, "Angle", angle, sc, Dim::ANGLE);
                        changed |= ui.checkbox(flip, "Flip pull direction").changed();
                    }
                    FeatureKind::MoveFaces { faces, translate, axis, angle } => {
                        field_btn(ui, Field::Faces, format!("Faces: {}", faces.len()), &mut d);
                        for (l, t) in ["ΔX", "ΔY", "ΔZ"].iter().zip(translate.iter_mut()) {
                            changed |= expr_field(ui, l, t, sc, Dim::LENGTH);
                        }
                        ui.horizontal(|ui| {
                            ui.label("Turn about");
                            for a in [OriginAxis::X, OriginAxis::Y, OriginAxis::Z] {
                                changed |= ui.selectable_value(axis, a, format!("{a:?}")).changed();
                            }
                        });
                        changed |= expr_field(ui, "Angle", angle, sc, Dim::ANGLE);
                    }
                    FeatureKind::PressPull { faces, distance } => {
                        field_btn(ui, Field::Faces, format!("Faces: {}", faces.len()), &mut d);
                        changed |= expr_field(ui, "Distance", distance, sc, Dim::LENGTH);
                    }
                    FeatureKind::ReplaceFace { face, with, also } => {
                        let l = if also.is_empty() { format!("Face: {}", labels::face(&face.name)) } else { format!("Faces: {}", also.len() + 1) };
                        let r = ui.selectable_label(d.field == Field::Face, l).on_hover_text("click more flat faces to put them on it too, or one again to take it out");
                        split_marks.push(("replace-faces".into(), r.rect));
                        if r.clicked() {
                            d.field = Field::Face;
                        }
                        let l = match with {
                            SplitTool::Body(b) if b.0.0 == 0 => "Click the surface, face or plane it should lie on".into(),
                            SplitTool::Body(b) => format!("Replace with: {}", body_label(b)),
                            SplitTool::Face(f) => format!("Replace with: face {} of {}", f.name, body_label(&f.body)),
                            SplitTool::Plane(p) => format!("Replace with: {}", plane_label(p)),
                        };
                        field_btn(ui, Field::Tools, l, &mut d);
                        let mut lands: Vec<(String, PlaneRef)> = [OriginPlane::XY, OriginPlane::XZ, OriginPlane::YZ].map(|p| (format!("{p:?}"), PlaneRef::Origin(p))).to_vec();
                        CONSTRUCTION.with(|c| lands.extend(c.borrow().0.iter().map(|(p, n)| (n.clone(), p.clone()))));
                        ui.horizontal_wrapped(|ui| {
                            ui.label("   or");
                            for (name, p) in lands {
                                let on = SplitTool::Plane(p);
                                let r = ui.selectable_label(*with == on, &name);
                                split_marks.push((format!("replace-{name}"), r.rect));
                                if r.clicked() {
                                    changed |= *with != on;
                                    *with = on;
                                }
                            }
                        });
                        ui.label(RichText::new("The sides are extended or cut back to meet it.").small().weak());
                    }
                    FeatureKind::DeleteFace { faces } => {
                        field_btn(ui, Field::Faces, format!("Faces: {}", faces.len()), &mut d);
                    }
                    FeatureKind::Thread { face, pitch, left_handed } => {
                        field_btn(ui, Field::Face, format!("Face: {}", labels::face(&face.name)), &mut d);
                        changed |= expr_field(ui, "Pitch", pitch, sc, Dim::LENGTH);
                        changed |= ui.checkbox(left_handed, "Left-handed").changed();
                    }
                    FeatureKind::Constrain { moving, constraints } => {
                        let lab = |g: &GeoRef| match g {
                            GeoRef::Face(f) => labels::face(&f.name),
                            GeoRef::Edge(e) => labels::edge(&e.name),
                            GeoRef::Plane(p) => format!("plane {p:?}"),
                            GeoRef::Axis(a) => format!("axis {a:?}"),
                        };
                        field_btn(ui, Field::Body, format!("Moving body: {}", body_label(moving)), &mut d);
                        let mut remove = None;
                        for (i, c) in constraints.iter_mut().enumerate() {
                            ui.separator();
                            ui.horizontal(|ui| {
                                egui::ComboBox::from_id_salt(("asm_kind", i)).selected_text(format!("{:?}", c.kind)).show_ui(ui, |ui| {
                                    for k in AsmKind::ALL {
                                        changed |= ui.selectable_value(&mut c.kind, k, format!("{k:?}")).changed();
                                    }
                                });
                                if ui.small_button("×").clicked() {
                                    remove = Some(i);
                                }
                            });
                            field_btn(ui, Field::ConA(i as u8), format!("Moving: {}", lab(&c.a)), &mut d);
                            field_btn(ui, Field::ConB(i as u8), format!("To: {}", lab(&c.b)), &mut d);
                            match c.kind {
                                AsmKind::Mate | AsmKind::Flush => changed |= expr_field(ui, "Gap", &mut c.value, sc, Dim::LENGTH),
                                AsmKind::Angle => changed |= expr_field(ui, "Angle", &mut c.value, sc, Dim::ANGLE),
                                _ => {}
                            }
                        }
                        if let Some(i) = remove {
                            constraints.remove(i);
                            changed = true;
                        }
                        if constraints.len() < 6 && ui.button("+ Constraint").clicked() {
                            constraints.push(AsmConstraint { kind: AsmKind::Mate, a: GeoRef::Plane(PlaneRef::Origin(OriginPlane::XY)), b: GeoRef::Plane(PlaneRef::Origin(OriginPlane::XY)), value: String::new() });
                            d.field = Field::ConA((constraints.len() - 1) as u8);
                        }
                    }
                    FeatureKind::Joint { moving, on_moving, target, kind, angle, offset, slide, tilt, flip, limits, link, as_built, along } => {
                        let lab = |o: &JointOrigin| match o {
                            JointOrigin::Face(f) => labels::face(&f.name),
                            JointOrigin::Circle(e) => labels::edge(&e.name),
                            JointOrigin::On(o) => spot_label(o),
                            JointOrigin::Origin(o) => format!("origin of {}", self.doc.origin_of(*o).map_or("a component", |c| &c.name)),
                            JointOrigin::Point(_) => "point (click a face, edge or corner)".to_string(),
                        };
                        field_btn(ui, Field::Body, format!("Moving body: {}", body_label(moving)), &mut d);
                        if *as_built {
                            field_btn(ui, Field::JointB, format!("Moves about: {}", lab(target)), &mut d);
                        } else {
                            field_btn(ui, Field::JointA, format!("On it: {}", lab(on_moving)), &mut d);
                            if let JointOrigin::On(on) = on_moving {
                                changed |= points::ends_ui(ui, "joint-on", on, sc, &mut split_marks);
                            }
                            field_btn(ui, Field::JointB, format!("To: {}", lab(target)), &mut d);
                        }
                        if let JointOrigin::On(on) = target {
                            changed |= points::ends_ui(ui, "joint-to", on, sc, &mut split_marks);
                        }
                        if ui.checkbox(as_built, "As built (leave the body where it is)").changed() {
                            changed = true;
                            if *as_built && *kind == JointKind::Rigid {
                                *kind = JointKind::Revolute;
                            }
                            d.field = Field::JointB;
                        }
                        if let JointOrigin::Point(p) = target {
                            for (l, v) in ["X", "Y", "Z"].iter().zip(p.iter_mut()) {
                                changed |= expr_field(ui, l, v, sc, Dim::LENGTH);
                            }
                        }
                        let r = egui::ComboBox::from_label("Type").selected_text(kind.label()).show_ui(ui, |ui| {
                            for k in JointKind::ALL {
                                let r = ui.selectable_value(kind, k, k.label());
                                split_marks.push((format!("joint-type-{k:?}"), r.rect));
                                changed |= r.changed();
                            }
                        });
                        split_marks.push(("joint-type".into(), r.response.rect));
                        if *kind == JointKind::PinSlot {
                            let t = along.as_ref().map_or("pick a straight edge".to_string(), |e| labels::edge(&e.name));
                            let r = ui.selectable_label(d.field == Field::AxisEdge, format!("Slot along: {t}"));
                            split_marks.push(("joint-slot".into(), r.rect));
                            if r.clicked() {
                                d.field = Field::AxisEdge;
                            }
                        }
                        changed |= blank_field(ui, "Angle", angle, sc, Dim::ANGLE, "at rest");
                        changed |= blank_field(ui, if *kind == JointKind::PinSlot { "Along the slot" } else { "Offset" }, offset, sc, Dim::LENGTH, "at rest");
                        if *kind == JointKind::Planar {
                            changed |= blank_field(ui, "Slide X", &mut slide[0], sc, Dim::LENGTH, "none");
                            changed |= blank_field(ui, "Slide Y", &mut slide[1], sc, Dim::LENGTH, "none");
                        }
                        if *kind == JointKind::Ball {
                            changed |= blank_field(ui, "Tilt", tilt, sc, Dim::ANGLE, "none");
                        }
                        let moved = [&*angle, &*offset].iter().any(|t| !t.trim().is_empty());
                        ui.horizontal(|ui| {
                            let r = ui.add_enabled(moved, egui::Button::new("Back to rest")).on_hover_text("Clears the angle and offset, which puts the joint at its rest position");
                            split_marks.push(("joint-rest".into(), r.rect));
                            if r.clicked() {
                                angle.clear();
                                offset.clear();
                                changed = true;
                            }
                            let r = ui.add_enabled(moved, egui::Button::new("Rest here")).on_hover_text("Makes this angle and offset the rest position");
                            split_marks.push(("joint-rest-here".into(), r.rect));
                            if r.clicked() {
                                for (v, rest) in [&mut *angle, &mut *offset].into_iter().zip(limits.rest.iter_mut()) {
                                    if !v.trim().is_empty() {
                                        *rest = std::mem::take(v);
                                    }
                                }
                                changed = true;
                            }
                        });
                        changed |= ui.checkbox(flip, if *as_built { "Turn and slide the other way" } else { "Flip (align instead of mate)" }).changed();
                        changed |= ui.checkbox(&mut limits.contact, "Stop where it touches another body").on_hover_text("Follows the motion from rest to these values and stops at the first contact").changed();
                        let r = ui.collapsing("Rest and limits", |ui| {
                            changed |= blank_field(ui, "Rest angle", &mut limits.rest[0], sc, Dim::ANGLE, "none");
                            changed |= blank_field(ui, "Rest offset", &mut limits.rest[1], sc, Dim::LENGTH, "none");
                            if *kind != JointKind::Slider {
                                changed |= blank_field(ui, "Angle min", &mut limits.angle[0], sc, Dim::ANGLE, "free");
                                changed |= blank_field(ui, "Angle max", &mut limits.angle[1], sc, Dim::ANGLE, "free");
                            }
                            if matches!(kind, JointKind::Slider | JointKind::Cylindrical | JointKind::PinSlot) {
                                changed |= blank_field(ui, "Offset min", &mut limits.offset[0], sc, Dim::LENGTH, "free");
                                changed |= blank_field(ui, "Offset max", &mut limits.offset[1], sc, Dim::LENGTH, "free");
                            }
                        });
                        split_marks.push(("joint-limits".into(), r.header_response.rect));
                        // only joints before this one can drive it
                        let before = d.edit.and_then(|id| self.doc.index_of(id)).unwrap_or(self.doc.features.len());
                        let others: Vec<(FeatureId, &str, bool)> = self.doc.features[..before].iter().filter_map(|f| if let FeatureKind::Joint { kind, .. } = &f.kind { Some((f.id, f.name.as_str(), *kind == JointKind::Slider)) } else { None }).collect();
                        if !others.is_empty() || link.is_some() {
                            use construct_model::{JointLink, JointMotion};
                            let amount = |m: JointMotion| if m == JointMotion::Angle { "360 deg" } else { "10 mm" }.to_string();
                            let name = |id: FeatureId| others.iter().find(|o| o.0 == id).map_or("a joint that is gone", |o| o.1);
                            let r = egui::ComboBox::from_label("Driven by").selected_text(link.as_ref().map_or("nothing", |l| name(l.joint))).show_ui(ui, |ui| {
                                if ui.selectable_label(link.is_none(), "nothing").clicked() {
                                    (*link, changed) = (None, true);
                                }
                                for (id, n, slides) in &others {
                                    let r = ui.selectable_label(link.as_ref().is_some_and(|l| l.joint == *id), *n);
                                    split_marks.push((format!("joint-link-{n}"), r.rect));
                                    if r.clicked() {
                                        let m = |s: bool| if s { JointMotion::Offset } else { JointMotion::Angle };
                                        let (of, motion) = (m(*slides), m(*kind == JointKind::Slider));
                                        (*link, changed) = (Some(JointLink { joint: *id, of, moves: amount(of), motion, by: amount(motion) }), true);
                                    }
                                }
                            });
                            split_marks.push(("joint-link".into(), r.response.rect));
                        }
                        if let Some(l) = link {
                            use construct_model::JointMotion;
                            for (what, m, text) in [("When it", &mut l.of, &mut l.moves), ("this one", &mut l.motion, &mut l.by)] {
                                ui.horizontal(|ui| {
                                    ui.label(what);
                                    for (k, t) in [(JointMotion::Angle, "turns"), (JointMotion::Offset, "slides")] {
                                        if ui.selectable_label(*m == k, t).clicked() && *m != k {
                                            *m = k;
                                            *text = if k == JointMotion::Angle { "360 deg" } else { "10 mm" }.into();
                                            changed = true;
                                        }
                                    }
                                });
                                changed |= expr_field(ui, "    by", text, sc, if *m == JointMotion::Angle { Dim::ANGLE } else { Dim::LENGTH });
                            }
                            ui.label(RichText::new("Measured from where each one rests. A minus sign goes the other way.").small().weak());
                        }
                    }
                    FeatureKind::Thicken { faces, thickness, symmetric, op, .. } => {
                        field_btn(ui, Field::Faces, format!("Faces: {}", faces.len()), &mut d);
                        changed |= expr_field(ui, "Thickness", thickness, sc, Dim::LENGTH);
                        changed |= ui.checkbox(symmetric, "Both sides (half each way)").changed();
                        changed |= op_combo(ui, op);
                        if *op != BodyOp::NewBody {
                            field_btn(ui, Field::Targets, "Bodies (default: automatic)".into(), &mut d);
                        }
                    }
                    FeatureKind::OffsetSurface { faces, distance } => {
                        field_btn(ui, Field::Faces, format!("Faces: {}", faces.len()), &mut d);
                        changed |= expr_field(ui, "Distance", distance, sc, Dim::LENGTH);
                        ui.label(RichText::new("A negative distance goes the other way.").small().weak());
                    }
                    FeatureKind::OffsetBody { body, distance, rounded } => {
                        field_btn(ui, Field::Body, format!("Body: {}", body_label(body)), &mut d);
                        changed |= expr_field(ui, "Distance (negative shrinks)", distance, sc, Dim::LENGTH);
                        changed |= ui.checkbox(rounded, "Round opened edges").changed();
                    }
                    FeatureKind::Text { plane, text, position, height, stroke, depth, op, .. } => {
                        changed |= plane_ui(ui, plane, &mut d.field);
                        ui.horizontal(|ui| {
                            ui.label("Text");
                            changed |= ui.text_edit_singleline(text).changed();
                        });
                        changed |= expr_field(ui, "X", &mut position[0], sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Y", &mut position[1], sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Height", height, sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Stroke width", stroke, sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Depth (negative goes in)", depth, sc, Dim::LENGTH);
                        changed |= op_combo(ui, op);
                        if *op != BodyOp::NewBody {
                            field_btn(ui, Field::Targets, "Bodies (default: automatic)".into(), &mut d);
                        }
                    }
                    FeatureKind::SilhouetteSplit { body, along, faces_only } => {
                        field_btn(ui, Field::Body, format!("Body: {}", body_label(body)), &mut d);
                        ui.label("Seen along");
                        changed |= axis_ui(ui, along, &mut d.field, Field::AxisEdge);
                        ui.horizontal(|ui| {
                            for (v, t, tip) in [(false, "Two bodies", "cut through at the parting line, which must lie in one plane"), (true, "Faces only", "the body stays one; its faces are divided")] {
                                let r = ui.selectable_value(faces_only, v, t).on_hover_text(tip);
                                split_marks.push((format!("silhouette-{t}"), r.rect));
                                changed |= r.changed();
                            }
                        });
                    }
                    FeatureKind::Split { body, plane, tool } => {
                        field_btn(ui, Field::Body, format!("Body: {}", body_label(body)), &mut d);
                        ui.horizontal(|ui| {
                            ui.label("Split with");
                            let was = match tool { None | Some(SplitTool::Plane(_)) => 0, Some(SplitTool::Body(_)) => 1, Some(SplitTool::Face(_)) => 2 };
                            for (i, l, tip) in [
                                (0, "Plane", "an origin plane, a construction plane or a flat face"),
                                (1, "Body", "a surface right across the body, or another solid"),
                                (2, "Face", "one face of another body; flat and closed round faces go on past their edges"),
                            ] {
                                let r = ui.selectable_label(was == i, l).on_hover_text(tip);
                                split_marks.push((format!("split-{}", l.to_lowercase()), r.rect));
                                if r.clicked() && was != i {
                                    changed = true;
                                    (*tool, d.field) = match i {
                                        0 => (None, Field::PlaneFace),
                                        1 => (Some(SplitTool::Body(BodyId(FeatureId(0), 0))), Field::Tools),
                                        _ => (Some(SplitTool::Face(FaceRef { body: BodyId(FeatureId(0), 0), name: String::new(), hint: None })), Field::Tools),
                                    };
                                }
                            }
                        });
                        match tool {
                            None => changed |= plane_ui(ui, plane, &mut d.field),
                            Some(SplitTool::Plane(p)) => changed |= plane_ui(ui, p, &mut d.field),
                            Some(SplitTool::Body(b)) if b.0.0 == 0 => field_btn(ui, Field::Tools, "Click the surface or solid to split with".into(), &mut d),
                            Some(SplitTool::Body(b)) => field_btn(ui, Field::Tools, format!("Splitting body: {}", body_label(b)), &mut d),
                            Some(SplitTool::Face(f)) if f.name.is_empty() => field_btn(ui, Field::Tools, "Click the face to split with".into(), &mut d),
                            Some(SplitTool::Face(f)) => field_btn(ui, Field::Tools, format!("Splitting face: {}", labels::face(&f.name)), &mut d),
                        }
                    }
                    FeatureKind::Scale { bodies, factor, point, xyz } => {
                        field_btn(ui, Field::Bodies, format!("Bodies: {}", bodies.len()), &mut d);
                        ui.horizontal(|ui| {
                            ui.label("Scale type");
                            if ui.selectable_label(xyz.is_none(), "Uniform").clicked() && xyz.is_some() {
                                *xyz = None;
                                changed = true;
                            }
                            if ui.selectable_label(xyz.is_some(), "Non-uniform").clicked() && xyz.is_none() {
                                *xyz = Some([factor.clone(), factor.clone(), factor.clone()]);
                                changed = true;
                            }
                        });
                        match xyz {
                            None => changed |= expr_field(ui, "Factor", factor, sc, Dim::NONE),
                            Some(v) => {
                                for (l, t) in ["X factor", "Y factor", "Z factor"].iter().zip(v.iter_mut()) {
                                    changed |= expr_field(ui, l, t, sc, Dim::NONE);
                                }
                            }
                        }
                        ui.label("Scale about");
                        for (l, v) in ["X", "Y", "Z"].iter().zip(point.iter_mut()) {
                            changed |= expr_field(ui, l, v, sc, Dim::LENGTH);
                        }
                    }
                    FeatureKind::Loft { sections, ruled, way, op, .. } => {
                        let (count, mut gone) = (sections.len(), None);
                        for (i, sec) in sections.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                if let Some(f) = &sec.face {
                                    ui.label(labels::face(&f.name)).on_hover_text(body_label(&f.body));
                                } else if sketch_combo(ui, &mut sec.sketch, &sketches) {
                                    sec.profile = None;
                                    changed = true;
                                }
                                if sec.profile.is_some() {
                                    ui.label("one profile").on_hover_text("only the profile that was clicked");
                                }
                                let r = ui.add_enabled(count > 2, egui::Button::new("×").small()).on_hover_text("leave it out");
                                split_marks.push((format!("loft-out-{i}"), r.rect));
                                if r.clicked() {
                                    gone = Some(i);
                                }
                            });
                        }
                        if let Some(i) = gone {
                            sections.remove(i);
                            changed = true;
                        }
                        let r = ui.selectable_label(d.field == Field::Profiles, "Click profiles or flat faces in the view").on_hover_text("each click puts the profile or face in the loft, changes which profile of a sketch is used, or takes it out again");
                        split_marks.push(("loft-pick".into(), r.rect));
                        if r.clicked() {
                            d.field = Field::Profiles;
                        }
                        if ui.button("Add section").clicked()
                            && let Some((id, _)) = sketches.last()
                        {
                            sections.push(LoftSection::of(*id, None));
                            changed = true;
                        }
                        changed |= ui.checkbox(ruled, "Ruled (straight sides)").changed();
                        let faces = [sections.first(), sections.last()].map(|s| s.is_some_and(|s| s.face.is_some()));
                        changed |= paths::loft_ui(&self.doc, sc, ui, way, *ruled, faces, &mut d.field, &mut split_marks);
                        changed |= op_combo(ui, op);
                    }
                    FeatureKind::Sweep { sketch, profiles, path, way, op, .. } => {
                        changed |= sketch_combo(ui, sketch, &sketches);
                        field_btn(ui, Field::Profiles, format!("Profiles: {}", if profiles.is_empty() { "all".to_string() } else { profiles.len().to_string() }), &mut d);
                        let r = ui.selectable_label(d.field == Field::Curves(paths::PATH), format!("Path: {}", paths::path_name(&self.doc, path))).on_hover_text("click, then click a curve in the view");
                        split_marks.push(("path-path".into(), r.rect));
                        if r.clicked() {
                            d.field = Field::Curves(paths::PATH);
                        }
                        changed |= paths::sweep_ui(&self.doc, sc, ui, way, &mut d.field, &mut split_marks);
                        changed |= op_combo(ui, op);
                    }
                    FeatureKind::MeshToBrep { body, merge_planar, level, .. } => {
                        field_btn(ui, Field::Body, format!("Mesh: {}", body_label(body)), &mut d);
                        changed |= ui.checkbox(merge_planar, "Merge faces on the same plane").changed();
                        if *merge_planar {
                            changed |= ui.checkbox(level, "Level flat faces the file has rounded").on_hover_text("Puts the corners of flat faces exactly into one plane, moving them by far less than a thousandth of a millimetre for most files. Without it slanted faces stay triangles.").changed();
                        }
                    }
                    FeatureKind::MeshEdit { body, op: MeshOp::Lattice { surface, cell, wall, skin, detail, .. } } => {
                        use construct_model::LatticeSurface as L;
                        field_btn(ui, Field::Body, format!("Part: {}", body_label(body)), &mut d);
                        ui.horizontal(|ui| {
                            ui.label("Pattern");
                            for (k, l) in [(L::Gyroid, "Gyroid"), (L::SchwarzP, "Schwarz P"), (L::Diamond, "Diamond")] {
                                changed |= ui.selectable_value(surface, k, l).changed();
                            }
                        });
                        changed |= expr_field(ui, "Repeats every", cell, sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Wall thickness", wall, sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Solid skin (0: open)", skin, sc, Dim::LENGTH);
                        let mut own = !detail.trim().is_empty();
                        if ui.checkbox(&mut own, "Choose the detail").on_hover_text("the finest size made; half of the thinnest wall when left out").changed() {
                            *detail = if own { format!("{wall} / 2") } else { String::new() };
                            changed = true;
                        }
                        if own {
                            changed |= expr_field(ui, "Detail", detail, sc, Dim::LENGTH);
                        }
                        ui.label(RichText::new("The part becomes a mesh, ready to print. Sharp edges come out blunted by less than half the detail.").weak().small());
                    }
                    FeatureKind::MeshEdit { body, op } => {
                        field_btn(ui, Field::Body, format!("Mesh: {}", body_label(body)), &mut d);
                        let cur = match op {
                            MeshOp::Repair => 0,
                            MeshOp::FillHoles => 1,
                            MeshOp::Smooth { .. } => 2,
                            MeshOp::Reduce { .. } | MeshOp::Simplify { .. } => 3,
                            MeshOp::FaceGroups { .. } => 4,
                            MeshOp::CombineGroups { .. } => 5,
                            MeshOp::DeleteGroups { .. } => 6,
                            MeshOp::PlaneCut { .. } => 7,
                            MeshOp::Lattice { .. } => unreachable!("has a dialog of its own"),
                        };
                        let mut pick = cur;
                        ui.horizontal_wrapped(|ui| {
                            for (i, l) in ["Repair", "Fill holes", "Smooth", "Reduce", "Face groups", "Combine groups", "Delete groups", "Plane cut"].iter().enumerate() {
                                let r = ui.selectable_value(&mut pick, i, *l);
                                split_marks.push((format!("mesh-op{i}"), r.rect));
                            }
                        });
                        if pick != cur {
                            *op = match pick {
                                0 => MeshOp::Repair,
                                1 => MeshOp::FillHoles,
                                2 => MeshOp::Smooth { iterations: "5".into(), factor: "0.5".into() },
                                3 => MeshOp::Simplify { off: "0.05 mm".into(), left: String::new() },
                                4 => MeshOp::FaceGroups { angle: "25 deg".into() },
                                5 => MeshOp::CombineGroups { groups: vec![] },
                                6 => MeshOp::DeleteGroups { groups: vec![] },
                                _ => {
                                    let plane = PlaneRef::Origin(OriginPlane::XY);
                                    let offset = sc.and_then(|s| middle_offset(s, *body, &plane)).unwrap_or_else(|| "0 mm".into());
                                    MeshOp::PlaneCut { plane, offset, keep: KeepSide::Both, cap: true }
                                }
                            };
                            d.field = match pick {
                                5 | 6 => Field::Faces,
                                7 => Field::PlaneFace,
                                _ => Field::Body,
                            };
                            changed = true;
                        }
                        // how much is left out: by what may be lost, by number, or as on a grid
                        if cur == 3 && pick == 3 {
                            let now = match op {
                                MeshOp::Simplify { left, .. } if left.trim().is_empty() => 0,
                                MeshOp::Simplify { .. } => 1,
                                _ => 2,
                            };
                            let mut way = now;
                            ui.horizontal(|ui| {
                                for (i, (l, tip)) in [("Deviation", "As few triangles as stay within a distance of the mesh"), ("Triangles", "So many, the least harmful taken out first"), ("On a grid", "Corners closer together than a size become one: quick and rough")].iter().enumerate() {
                                    let r = ui.selectable_value(&mut way, i, *l).on_hover_text(*tip);
                                    split_marks.push((format!("mesh-reduce{i}"), r.rect));
                                }
                            });
                            if way != now {
                                // half of what is there now
                                let half = sc.and_then(|s| s.body(*body)).map_or(1000, |b| b.mesh.indices.len() / 6);
                                *op = match way {
                                    0 => MeshOp::Simplify { off: "0.05 mm".into(), left: String::new() },
                                    1 => MeshOp::Simplify { off: String::new(), left: half.to_string() },
                                    _ => MeshOp::Reduce { cell: "1 mm".into() },
                                };
                                changed = true;
                            }
                        }
                        match op {
                            MeshOp::Simplify { off, left } => {
                                if left.trim().is_empty() && !off.trim().is_empty() {
                                    changed |= expr_field(ui, "At most off by", off, sc, Dim::LENGTH);
                                } else {
                                    changed |= expr_field(ui, "Triangles left", left, sc, Dim::NONE);
                                }
                            }
                            MeshOp::Smooth { iterations, factor } => {
                                changed |= expr_field(ui, "Passes", iterations, sc, Dim::NONE);
                                changed |= expr_field(ui, "Factor (0–1)", factor, sc, Dim::NONE);
                            }
                            MeshOp::Reduce { cell } => {
                                changed |= expr_field(ui, "Merge within", cell, sc, Dim::LENGTH);
                            }
                            MeshOp::FaceGroups { angle } => {
                                changed |= expr_field(ui, "Split at edges sharper than", angle, sc, Dim::ANGLE);
                                if let Some(b) = sc.and_then(|s| s.body(*body)).filter(|b| b.face_names.iter().all(|n| group_number(n).is_some())) {
                                    ui.label(format!("{} groups", b.face_names.len()));
                                }
                            }
                            MeshOp::PlaneCut { plane, offset, keep, cap } => {
                                let before = plane.clone();
                                changed |= plane_ui(ui, plane, &mut d.field);
                                if *plane != before
                                    && let Some(m) = sc.and_then(|s| middle_offset(s, *body, plane))
                                {
                                    *offset = m;
                                }
                                changed |= expr_field(ui, "Offset", offset, sc, Dim::LENGTH);
                                ui.horizontal(|ui| {
                                    ui.label("Keep");
                                    for (k, l) in [(KeepSide::Both, "Both sides"), (KeepSide::Above, "Above"), (KeepSide::Below, "Below")] {
                                        changed |= ui.selectable_value(keep, k, l).changed();
                                    }
                                });
                                changed |= ui.checkbox(cap, "Close the cut with a flat face").changed();
                                ui.label(RichText::new("Drag the arrow to move the cut.").weak().small());
                            }
                            MeshOp::CombineGroups { groups } | MeshOp::DeleteGroups { groups } => {
                                field_btn_for(ui, Field::Faces, format!("Groups: {}", groups.len()), &mut d.field);
                                ui.label(RichText::new("Click groups on the mesh; click one again to take it out.").weak().small());
                            }
                            _ => {}
                        }
                    }
                    FeatureKind::SurfaceLoft { sections, ruled, closed, rails } => {
                        field_btn(ui, Field::Curves(paths::SECTIONS), format!("Sections: {}", sections.len()), &mut d);
                        let mut drop = None;
                        for (i, sec) in sections.iter_mut().enumerate() {
                            ui.push_id(("surf-loft-sec", i), |ui| {
                                ui.horizontal(|ui| {
                                    if sketch_combo(ui, &mut sec.0, &sketches) {
                                        sec.1.clear();
                                        changed = true;
                                    }
                                    if !sec.1.is_empty() {
                                        ui.label(RichText::new(format!("{} curve{}", sec.1.len(), if sec.1.len() == 1 { "" } else { "s" })).weak());
                                    }
                                    if ui.small_button("×").on_hover_text("remove this section").clicked() {
                                        drop = Some(i);
                                    }
                                });
                            });
                        }
                        if let Some(i) = drop
                            && sections.len() > 2
                        {
                            sections.remove(i);
                            changed = true;
                        }
                        if ui.button("Add section").clicked()
                            && let Some((id, _)) = sketches.last()
                        {
                            sections.push((*id, vec![]));
                            changed = true;
                        }
                        changed |= ui.checkbox(ruled, "Ruled (straight between sections)").changed();
                        changed |= paths::rails_ui(ui, rails, closed, ruled, sections.len(), &mut d.field, &mut split_marks);
                        ui.label(RichText::new("With Sections or Rails chosen, click curves in the view; again takes one out. Two curves and two rails that meet at their ends make a surface within four edges.").weak().small());
                    }
                    FeatureKind::SurfaceSweep { sketch, path_sketch, .. } => {
                        ui.push_id("surf-sweep-prof", |ui| changed |= sketch_combo(ui, sketch, &sketches));
                        ui.label("Path sketch:");
                        ui.push_id("surf-sweep-path", |ui| changed |= sketch_combo(ui, path_sketch, &sketches));
                    }
                    FeatureKind::SurfaceExtrude { sketch, curves, distance, symmetric } => {
                        changed |= sketch_combo(ui, sketch, &sketches);
                        ui.label(format!("Curves: {}", if curves.is_empty() { "all".to_string() } else { curves.len().to_string() }));
                        changed |= expr_field(ui, "Distance", distance, sc, Dim::LENGTH);
                        changed |= ui.checkbox(symmetric, "Symmetric").changed();
                    }
                    FeatureKind::SurfaceRevolve { sketch, curves, axis, angle } => {
                        changed |= sketch_combo(ui, sketch, &sketches);
                        ui.label(format!("Curves: {}", if curves.is_empty() { "all".to_string() } else { curves.len().to_string() }));
                        changed |= axis_ui(ui, axis, &mut d.field, Field::AxisEdge);
                        changed |= expr_field(ui, "Angle", angle, sc, Dim::ANGLE);
                    }
                    FeatureKind::Patch { sketch, profiles } => {
                        changed |= sketch_combo(ui, sketch, &sketches);
                        field_btn(ui, Field::Profiles, format!("Profiles: {}", if profiles.is_empty() { "all".into() } else { profiles.len().to_string() }), &mut d);
                    }
                    FeatureKind::Stitch { bodies, tolerance } => {
                        field_btn(ui, Field::Bodies, format!("Surfaces: {}", bodies.len()), &mut d);
                        changed |= expr_field(ui, "Tolerance", tolerance, sc, Dim::LENGTH);
                        ui.label(RichText::new("A closed result becomes a solid.").weak().small());
                    }
                    FeatureKind::Repair { bodies, gap, close } => {
                        field_btn(ui, Field::Bodies, if bodies.is_empty() { "Click the body to repair".into() } else { format!("Bodies: {}", bodies.len()) }, &mut d);
                        changed |= expr_field(ui, "Sew gaps up to", gap, sc, Dim::LENGTH);
                        let r = ui.checkbox(close, "Close flat openings").on_hover_text("Puts a flat face over every opening whose edges lie in one plane");
                        split_marks.push(("repair-close".into(), r.rect));
                        changed |= r.changed();
                        ui.label(RichText::new("Several surfaces are taken as the skin of one part.").weak().small());
                    }
                    FeatureKind::ReverseNormal { body } | FeatureKind::Unstitch { body } => {
                        field_btn(ui, Field::Body, format!("Body: {}", body_label(body)), &mut d);
                    }
                    FeatureKind::Blend { from, to, meet, flip, weight } => {
                        for (i, (edges, field)) in [(&*from, Field::Edges), (&*to, Field::Edges2)].into_iter().enumerate() {
                            let which = ["First side", "Second side"][i];
                            field_btn(ui, field, if edges.is_empty() { format!("{which}: click its edges") } else { format!("{which}: {} edge{}", edges.len(), if edges.len() == 1 { "" } else { "s" }) }, &mut d);
                            changed |= blendui::ui(ui, i, meet, flip, weight, sc, &mut split_marks);
                        }
                    }
                    FeatureKind::Ruled { edges, way, distance, angle, flip, mitred, join } => {
                        field_btn(ui, Field::Edges, if edges.is_empty() { "Click the edges to stand on".into() } else { format!("Edges: {}", edges.len()) }, &mut d);
                        ui.horizontal(|ui| {
                            ui.label("Leaves them");
                            for (w, t, tip) in [(RuledWay::Tangent, "Tangent", "On from the edges' faces"), (RuledWay::Normal, "Normal", "Square to the edges' faces"), (RuledWay::Along(AxisRef::Origin(OriginAxis::Z)), "Direction", "One way all along")] {
                                let on = std::mem::discriminant(way) == std::mem::discriminant(&w);
                                let r = ui.selectable_label(on, t).on_hover_text(tip);
                                split_marks.push((format!("ruled-{}", t.to_lowercase()), r.rect));
                                if r.clicked() && !on {
                                    *way = w;
                                    d.field = Field::Edges;
                                    changed = true;
                                }
                            }
                        });
                        if let RuledWay::Along(a) = way {
                            changed |= axis_ui(ui, a, &mut d.field, Field::AxisEdge);
                        }
                        changed |= expr_field(ui, "Distance", distance, sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Angle", angle, sc, Dim::ANGLE);
                        for (v, t, key, tip) in [(flip, "Other face", "ruled-flip", "At edges of two faces, measured from the other one"), (mitred, "Mitred corners", "ruled-mitred", "Run on to a sharp corner instead of rounding it"), (join, "Join to the surface", "ruled-join", "Add it to the surface whose free edges it stands on")] {
                            let r = ui.checkbox(v, t).on_hover_text(tip);
                            split_marks.push((key.into(), r.rect));
                            changed |= r.changed();
                        }
                    }
                    FeatureKind::Untrim { faces, what, edges, distance } => {
                        let was = d.field;
                        field_btn(ui, Field::Faces, if faces.is_empty() { "Click the faces to make whole".into() } else { format!("Faces: {}", faces.len()) }, &mut d);
                        ui.horizontal(|ui| {
                            ui.label("Fill");
                            for (w, t, key, tip) in [(UntrimLoops::All, "All", "untrim-all", "Holes and the outside"), (UntrimLoops::Inside, "Holes", "untrim-holes", "The holes only"), (UntrimLoops::Outside, "Outside", "untrim-outside", "Take the outside back to the rectangle round it"), (UntrimLoops::Picked, "Picked", "untrim-picked", "Only the openings whose edges you click")] {
                                let r = ui.selectable_value(what, w, t).on_hover_text(tip);
                                split_marks.push((key.into(), r.rect));
                                if r.changed() {
                                    edges.clear();
                                    changed = true;
                                }
                                if r.clicked() {
                                    d.field = if w == UntrimLoops::Picked { Field::Edges } else { Field::Faces };
                                }
                            }
                        });
                        if *what == UntrimLoops::Picked {
                            field_btn(ui, Field::Edges, if edges.is_empty() { "Click an edge of each opening".into() } else { format!("Openings: {}", edges.len()) }, &mut d);
                            if d.field == Field::Edges {
                                ui.label(RichText::new("Press OK, or Faces above, to see them filled.").weak().small());
                            }
                        }
                        changed |= d.field != was;
                        if *what != UntrimLoops::Inside {
                            changed |= expr_field(ui, "Grow outside by", distance, sc, Dim::LENGTH);
                        }
                    }
                    FeatureKind::BoundaryPatch { edges, meet, flip, own, through } => {
                        field_btn(ui, Field::Edges, format!("Edges: {}", edges.len()), &mut d);
                        const WAYS: [(Meeting, &str, &str); 3] = [(Meeting::Touch, "Touch", "Only meets the edges (G0)"), (Meeting::Tangent, "Tangent", "Runs on from the edges' faces without a crease (G1)"), (Meeting::Curvature, "Curvature", "Runs on from the edges' faces, bent there as they are (G2)")];
                        // a way of its own for an edge that is no longer picked goes with it
                        own.retain(|o| edges.iter().any(|e| e.body == o.edge.body && e.name == o.edge.name));
                        let mut each = !own.is_empty();
                        let r = ui.checkbox(&mut each, "Each edge its own way");
                        split_marks.push(("patch-each".into(), r.rect));
                        if r.changed() {
                            changed = true;
                            *own = if each { edges.iter().map(|e| EdgeMeeting { edge: e.clone(), how: *meet, flip: *flip }).collect() } else { vec![] };
                        }
                        let mut row = |ui: &mut egui::Ui, label: String, how: &mut Meeting, other: &mut bool, key: &str| {
                            ui.horizontal(|ui| {
                                ui.label(label);
                                for (w, t, tip) in WAYS {
                                    let r = ui.selectable_value(how, w, t).on_hover_text(tip);
                                    split_marks.push((format!("{key}-{}", t.to_lowercase()), r.rect));
                                    changed |= r.changed();
                                }
                                if *how != Meeting::Touch {
                                    let r = ui.checkbox(other, "Other face").on_hover_text("Where the edge has two faces, run on from the other one");
                                    split_marks.push((format!("{key}-flip"), r.rect));
                                    changed |= r.changed();
                                }
                            });
                        };
                        if each {
                            for e in edges.iter().filter(|e| !own.iter().any(|o| o.edge.body == e.body && o.edge.name == e.name)).cloned().collect::<Vec<_>>() {
                                own.push(EdgeMeeting { edge: e, how: *meet, flip: *flip });
                            }
                            for (i, o) in own.iter_mut().enumerate() {
                                row(ui, format!("Edge {}", i + 1), &mut o.how, &mut o.flip, &format!("patch-{}", i + 1));
                            }
                        } else {
                            row(ui, "Edges".into(), meet, flip, "patch");
                        }
                        if !sketches.is_empty() {
                            ui.label("Passes through the curves and loose points of:");
                            for (id, name) in &sketches {
                                let mut on = through.contains(id);
                                let r = ui.checkbox(&mut on, name);
                                split_marks.push((format!("patch-through-{}", id.0), r.rect));
                                if r.changed() {
                                    changed = true;
                                    if on { through.push(*id) } else { through.retain(|t| t != id) }
                                }
                            }
                        }
                    }
                    FeatureKind::Trim { body, tool, flip } => {
                        field_btn(ui, Field::Body, format!("Surface: {}", body_label(body)), &mut d);
                        let mut by_plane = matches!(tool, TrimTool::Plane(_));
                        ui.horizontal(|ui| {
                            changed |= ui.radio_value(&mut by_plane, true, "Plane").changed();
                            changed |= ui.radio_value(&mut by_plane, false, "Surface or body").changed();
                        });
                        match (by_plane, &*tool) {
                            (true, TrimTool::Body(_)) => *tool = TrimTool::Plane(PlaneRef::Origin(OriginPlane::XY)),
                            (false, TrimTool::Plane(_)) => *tool = TrimTool::Body(*body),
                            _ => {}
                        }
                        match tool {
                            TrimTool::Plane(plane) => changed |= plane_ui(ui, plane, &mut d.field),
                            TrimTool::Body(b) => field_btn(ui, Field::Tools, format!("Cutting surface or body: {}", body_label(b)), &mut d),
                        }
                        changed |= ui.checkbox(flip, "Keep the other side").changed();
                    }
                    k @ FeatureKind::GeometricPattern { .. } => {
                        if let FeatureKind::GeometricPattern { face, .. } = &*k {
                            field_btn(ui, Field::Face, format!("Face: {} of {}", face.name, body_label(&face.body)), &mut d);
                        }
                        changed |= gradedui::ui(ui, k, sc, &mut split_marks);
                    }
                    FeatureKind::Lip { face, outside, groove, width, height, gap, mate } => {
                        field_btn(ui, Field::Face, format!("Rim: {} of {}", face.name, body_label(&face.body)), &mut d);
                        ui.horizontal(|ui| {
                            for (v, t, key) in [(false, "Lip", "lip-raise"), (true, "Groove in this rim", "lip-groove")] {
                                let r = ui.selectable_value(groove, v, t);
                                split_marks.push((key.into(), r.rect));
                                if r.changed() {
                                    changed = true;
                                    *mate = None;
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Along");
                            for (v, t, key) in [(false, "the inside edge", "lip-inside"), (true, "the outside edge", "lip-outside")] {
                                let r = ui.selectable_value(outside, v, t);
                                split_marks.push((key.into(), r.rect));
                                changed |= r.changed();
                            }
                        });
                        changed |= expr_field(ui, "Lip width", width, sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Lip height", height, sc, Dim::LENGTH);
                        if !*groove {
                            let r = ui.selectable_label(d.field == Field::Body, format!("Groove in: {}", mate.as_ref().map_or("(click the other half)".into(), &body_label))).on_hover_text("the body that sits on this rim; click it again to leave it out");
                            split_marks.push(("lip-mate".into(), r.rect));
                            if r.clicked() {
                                d.field = Field::Body;
                            }
                        }
                        if *groove || mate.is_some() {
                            changed |= expr_field(ui, "Gap", gap, sc, Dim::LENGTH);
                            ui.label(RichText::new("The groove is this much wider and deeper than the lip.").small().weak());
                        }
                    }
                    FeatureKind::Snap { sketch, body, shape, flip, mate, .. } => {
                        field_btn(ui, Field::Body, format!("Body: {}", body_label(body)), &mut d);
                        changed |= sketch_combo(ui, sketch, &sketches);
                        for (label, text) in [("Arm length", &mut shape.length), ("Arm thickness", &mut shape.thickness), ("Width", &mut shape.width), ("Hook depth", &mut shape.hook), ("Tip height", &mut shape.tip)] {
                            changed |= expr_field(ui, label, text, sc, Dim::LENGTH);
                        }
                        changed |= optional_field(ui, "Catch angle", &mut shape.catch, "90 deg", sc, Dim::ANGLE);
                        ui.horizontal(|ui| {
                            changed |= optional_field(ui, "Turn", &mut shape.turn, "0 deg", sc, Dim::ANGLE);
                            let r = ui.button("+90°").on_hover_text("turn the hook a quarter round");
                            split_marks.push(("snap-turn".into(), r.rect));
                            if r.clicked() {
                                let now = if shape.turn.trim().is_empty() { Some(0.0) } else { sc.and_then(|s| s.params.eval_field(&shape.turn, Dim::ANGLE).ok()) };
                                if let Some(a) = now {
                                    shape.turn = format!("{} deg", ((a.to_degrees() + 90.0) * 1e6).round().rem_euclid(360e6) / 1e6);
                                    changed = true;
                                }
                            }
                        });
                        let r = ui.checkbox(flip, "Other side of the sketch");
                        changed |= r.changed();
                        let r = ui.selectable_label(d.field == Field::Tools, format!("Catches in: {}", mate.as_ref().map_or("(click the other half)".into(), &body_label))).on_hover_text("the body to cut room for the hook from; click it again to leave it out");
                        split_marks.push(("snap-mate".into(), r.rect));
                        if r.clicked() {
                            d.field = Field::Tools;
                        }
                        if mate.is_some() {
                            changed |= expr_field(ui, "Gap", &mut shape.gap, sc, Dim::LENGTH);
                        }
                        if let Some(n) = sc.and_then(|s| shape.sizes(|t, a| s.params.eval_field(t, if a { Dim::ANGLE } else { Dim::LENGTH }).map_err(|e| e.to_string())).ok()).filter(|n| n.check().is_ok()) {
                            ui.label(format!("Strain as it snaps in: {:.1} %", n.strain() * 100.0)).on_hover_text("at the foot of the arm, bent by the depth of the hook: 1.5 × thickness × hook / length². Compare it with what your plastic allows; a longer or thinner arm strains less.");
                        }
                    }
                    FeatureKind::Boss { sketch, body, shape, flip, .. } => {
                        field_btn(ui, Field::Body, format!("Body: {}", body_label(body)), &mut d);
                        changed |= sketch_combo(ui, sketch, &sketches);
                        changed |= expr_field(ui, "Diameter", &mut shape.diameter, sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Height", &mut shape.height, sc, Dim::LENGTH);
                        changed |= optional_field(ui, "Draft", &mut shape.draft, "straight", sc, Dim::ANGLE);
                        let mut on = shape.hole.is_some();
                        let r = ui.checkbox(&mut on, "Hole");
                        split_marks.push(("boss-hole".into(), r.rect));
                        if r.changed() {
                            shape.hole = on.then(|| BossHole { diameter: "3 mm".into(), depth: String::new() });
                            changed = true;
                        }
                        if let Some(h) = &mut shape.hole {
                            ui.indent("boss-hole", |ui| {
                                changed |= expr_field(ui, "Diameter", &mut h.diameter, sc, Dim::LENGTH);
                                changed |= optional_field(ui, "Depth", &mut h.depth, "height of the boss", sc, Dim::LENGTH);
                            });
                        }
                        let mut on = shape.ribs.is_some();
                        let r = ui.checkbox(&mut on, "Ribs");
                        split_marks.push(("boss-ribs".into(), r.rect));
                        if r.changed() {
                            shape.ribs = on.then(|| BossRibs { count: "4".into(), thickness: "1 mm".into(), length: "3 mm".into(), height: "6 mm".into() });
                            changed = true;
                        }
                        if let Some(r) = &mut shape.ribs {
                            ui.indent("boss-ribs", |ui| {
                                changed |= expr_field(ui, "Count", &mut r.count, sc, Dim::NONE);
                                changed |= expr_field(ui, "Thickness", &mut r.thickness, sc, Dim::LENGTH);
                                changed |= expr_field(ui, "Reach", &mut r.length, sc, Dim::LENGTH);
                                changed |= expr_field(ui, "Height", &mut r.height, sc, Dim::LENGTH);
                            });
                        }
                        let r = ui.checkbox(flip, "Other side of the sketch");
                        split_marks.push(("boss-flip".into(), r.rect));
                        changed |= r.changed();
                    }
                    FeatureKind::Rest { sketch, profiles, body, thickness, side, offset, flip } => {
                        use construct_model::WallSide as Side;
                        field_btn(ui, Field::Body, format!("Body: {}", body_label(body)), &mut d);
                        let old = *sketch;
                        changed |= sketch_combo(ui, sketch, &sketches);
                        if *sketch != old {
                            profiles.clear();
                        }
                        field_btn(ui, Field::Profiles, if profiles.is_empty() { "Profiles: all".into() } else { format!("Profiles: {}", profiles.len()) }, &mut d);
                        changed |= expr_field(ui, "Thickness", thickness, sc, Dim::LENGTH);
                        ui.horizontal(|ui| {
                            for (v, t, tip) in [(Side::Inside, "Inside", "walls within the profile"), (Side::Outside, "Outside", "walls around the profile, which is the clear opening"), (Side::Centre, "Both", "half on either side")] {
                                let r = ui.selectable_value(side, v, t).on_hover_text(tip);
                                split_marks.push((format!("rest-{t}"), r.rect));
                                changed |= r.changed();
                            }
                        });
                        changed |= optional_field(ui, "Offset", offset, "on the sketch", sc, Dim::LENGTH);
                        let r = ui.checkbox(flip, "Outside is on the other side of the sketch");
                        split_marks.push(("rest-flip".into(), r.rect));
                        changed |= r.changed();
                    }
                    FeatureKind::Emboss { sketch, profiles, faces, depth, flip, shift, turn } => {
                        let old = *sketch;
                        changed |= sketch_combo(ui, sketch, &sketches);
                        if *sketch != old {
                            profiles.clear();
                        }
                        field_btn(ui, Field::Profiles, if profiles.is_empty() { "Profiles: all".into() } else { format!("Profiles: {}", profiles.len()) }, &mut d);
                        field_btn(ui, Field::Faces, format!("Faces: {}", faces.len()), &mut d);
                        changed |= expr_field(ui, "Depth", depth, sc, Dim::LENGTH);
                        ui.label(RichText::new("A negative depth sinks the profiles in.").small().weak());
                        let r = ui.checkbox(flip, "The faces are on the other side of the sketch");
                        split_marks.push(("emboss-flip".into(), r.rect));
                        changed |= r.changed();
                        let [x, y] = shift;
                        changed |= optional_field(ui, "Move across", x, "not moved", sc, Dim::LENGTH);
                        changed |= optional_field(ui, "Move up", y, "not moved", sc, Dim::LENGTH);
                        changed |= optional_field(ui, "Turn", turn, "not turned", sc, Dim::ANGLE);
                    }
                    FeatureKind::Rib { body, sketch, curves, thickness, flip, web } => {
                        field_btn(ui, Field::Body, format!("Body: {}", body_label(body)), &mut d);
                        ui.horizontal(|ui| {
                            ui.label("Type");
                            changed |= ui.selectable_value(web, false, "Rib (one chain)").changed();
                            changed |= ui.selectable_value(web, true, "Web (each line a rib)").changed();
                        });
                        changed |= sketch_combo(ui, sketch, &sketches);
                        ui.label(format!("Curves: {}", if curves.is_empty() { "all".to_string() } else { curves.len().to_string() }));
                        changed |= expr_field(ui, "Thickness", thickness, sc, Dim::LENGTH);
                        changed |= ui.checkbox(flip, "Grow along the sketch normal").changed();
                    }
                    FeatureKind::ConstructionAxis { def } => {
                        let mut mode = match def {
                            AxisDef::TwoPoints(..) => 0,
                            AxisDef::Along(_) => 1,
                            AxisDef::PlanesIntersect(..) => 2,
                            AxisDef::ThroughFace(_) => 3,
                            AxisDef::NormalToFace(_) => 4,
                            AxisDef::Points(..) => 5,
                        };
                        // points typed before they could be picked go on as they are
                        let names = ["Two typed points", "Along edge/axis", "Two planes", "Through cylinder/cone", "Normal to face", "Two points"];
                        egui::ComboBox::from_label("Type")
                            .selected_text(names[mode])
                            .show_ui(ui, |ui| {
                                for (i, l) in names.iter().enumerate().skip(1) {
                                    changed |= ui.selectable_value(&mut mode, i, *l).changed();
                                }
                            });
                        let none = || FaceRef { body: BodyId(FeatureId(0), 0), name: String::new(), hint: None };
                        match (mode, &*def) {
                            (0, AxisDef::TwoPoints(..)) | (1, AxisDef::Along(_)) | (2, AxisDef::PlanesIntersect(..)) | (3, AxisDef::ThroughFace(_)) | (4, AxisDef::NormalToFace(_)) | (5, AxisDef::Points(..)) => {}
                            (5, _) => {
                                *def = AxisDef::Points(points::no_spot(), points::no_spot());
                                d.field = Field::Spot(0);
                            }
                            (1, _) => *def = AxisDef::Along(AxisRef::Origin(OriginAxis::Z)),
                            (3, _) => {
                                *def = AxisDef::ThroughFace(none());
                                d.field = Field::Face;
                            }
                            (4, _) => {
                                *def = AxisDef::NormalToFace(none());
                                d.field = Field::Face;
                            }
                            _ => *def = AxisDef::PlanesIntersect(PlaneRef::Origin(OriginPlane::XZ), PlaneRef::Origin(OriginPlane::YZ)),
                        }
                        match def {
                            AxisDef::ThroughFace(f) => {
                                field_btn(ui, Field::Face, format!("Cylinder/cone face: {}", if f.name.is_empty() { "(pick one)" } else { f.name.as_str() }), &mut d);
                            }
                            AxisDef::NormalToFace(f) => {
                                field_btn(ui, Field::Face, format!("Flat face: {}", if f.name.is_empty() { "(pick one)" } else { f.name.as_str() }), &mut d);
                            }
                            AxisDef::TwoPoints(a, b) => {
                                for (l, p) in [("From", a), ("To", b)] {
                                    ui.label(l);
                                    for (c, v) in ["X", "Y", "Z"].iter().zip(p.iter_mut()) {
                                        changed |= expr_field(ui, c, v, sc, Dim::LENGTH);
                                    }
                                }
                            }
                            AxisDef::Points(a, b) => {
                                for (i, (l, on)) in [("From", a), ("To", b)].into_iter().enumerate() {
                                    let what = spot_label(on);
                                    changed |= points::spot_ui(ui, l, i as u8, on, what, &mut d.field, sc, &mut split_marks);
                                }
                            }
                            AxisDef::Along(a) => changed |= axis_ui(ui, a, &mut d.field, Field::AxisEdge),
                            AxisDef::PlanesIntersect(p, q) => {
                                changed |= plane_ui(ui, p, &mut d.field);
                                changed |= points::plane_slot_ui(ui, 1, q, &mut d.field);
                            }
                        }
                    }
                    FeatureKind::ConstructionPoint { def } => {
                        let names = ["Corner, edge or centre", "Two lines", "Three planes", "Line and plane", "Along a path"];
                        let mode = match def {
                            PointDef::On(_) => 0,
                            PointDef::Axes(..) => 1,
                            PointDef::Planes(..) => 2,
                            PointDef::Through(..) => 3,
                            PointDef::AlongPath { .. } => 4,
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Point at");
                            for (i, l) in names.into_iter().enumerate() {
                                let r = ui.selectable_label(mode == i, l);
                                split_marks.push((format!("point-{i}"), r.rect));
                                if !r.clicked() || mode == i {
                                    continue;
                                }
                                let (x, z) = (AxisRef::Origin(OriginAxis::X), AxisRef::Origin(OriginAxis::Z));
                                let o = PlaneRef::Origin;
                                (*def, d.field) = match i {
                                    0 => (PointDef::On(points::no_spot()), Field::Spot(0)),
                                    1 => (PointDef::Axes(x, z), Field::Spot(0)),
                                    2 => (PointDef::Planes(o(OriginPlane::XY), o(OriginPlane::XZ), o(OriginPlane::YZ)), Field::Spot(0)),
                                    3 => (PointDef::Through(z, o(OriginPlane::XY)), Field::Spot(0)),
                                    _ => (PointDef::AlongPath { path: PathRef { sketch: sketches.last().map_or(FeatureId(0), |s| s.0), curves: vec![] }, at: "0.5".into() }, Field::None),
                                };
                                changed = true;
                            }
                        });
                        match def {
                            PointDef::On(on) => {
                                let what = spot_label(on);
                                changed |= points::spot_ui(ui, "On", 0, on, what, &mut d.field, sc, &mut split_marks);
                            }
                            PointDef::Axes(a, b) => {
                                changed |= axis_ui(ui, a, &mut d.field, Field::Spot(0));
                                changed |= axis_ui(ui, b, &mut d.field, Field::Spot(1));
                                ui.label(RichText::new("The two lines have to meet.").small().weak());
                            }
                            PointDef::Planes(a, b, c) => {
                                for (i, p) in [a, b, c].into_iter().enumerate() {
                                    changed |= points::plane_slot_ui(ui, i as u8, p, &mut d.field);
                                }
                            }
                            PointDef::Through(a, p) => {
                                changed |= axis_ui(ui, a, &mut d.field, Field::Spot(0));
                                changed |= points::plane_slot_ui(ui, 1, p, &mut d.field);
                            }
                            PointDef::AlongPath { path, at } => {
                                changed |= sketch_combo(ui, &mut path.sketch, &sketches);
                                changed |= expr_field(ui, "Position (0 start .. 1 end)", at, sc, Dim::NONE);
                            }
                        }
                    }
                    FeatureKind::ConstructionPlaneBy { def } => {
                        match def {
                            PlaneDef::Points(a, b, c) => {
                                for (i, (l, on)) in [("Point 1", a), ("Point 2", b), ("Point 3", c)].into_iter().enumerate() {
                                    let what = spot_label(on);
                                    changed |= points::spot_ui(ui, l, i as u8, on, what, &mut d.field, sc, &mut split_marks);
                                }
                            }
                            PlaneDef::ThreePoints(a, b, c) => {
                                for (l, p) in [("Point 1", a), ("Point 2", b), ("Point 3", c)] {
                                    ui.label(l);
                                    for (cc, v) in ["X", "Y", "Z"].iter().zip(p.iter_mut()) {
                                        changed |= expr_field(ui, cc, v, sc, Dim::LENGTH);
                                    }
                                }
                            }
                            PlaneDef::AtAngle { axis, reference, angle } => {
                                changed |= axis_ui(ui, axis, &mut d.field, Field::AxisEdge);
                                ui.label("Measured from");
                                let mut f2 = Field::None;
                                changed |= plane_ui(ui, reference, &mut f2);
                                changed |= expr_field(ui, "Angle", angle, sc, Dim::ANGLE);
                            }
                            PlaneDef::Midplane(p, q) => {
                                changed |= plane_ui(ui, p, &mut d.field);
                                changed |= points::plane_slot_ui(ui, 1, q, &mut d.field);
                                ui.label(RichText::new("Parallel planes: halfway between. Planes that meet: the bisector through their line.").small().weak());
                            }
                            PlaneDef::Tangent { face, reference, angle } => {
                                field_btn(ui, Field::Face, format!("Cylinder face: {}", if face.name.is_empty() { "(pick one)" } else { face.name.as_str() }), &mut d);
                                ui.label("Touching on the side facing");
                                let mut f2 = Field::None;
                                changed |= plane_ui(ui, reference, &mut f2);
                                changed |= expr_field(ui, "Angle round the axis", angle, sc, Dim::ANGLE);
                            }
                            PlaneDef::AlongPath { path, at } => {
                                changed |= sketch_combo(ui, &mut path.sketch, &sketches);
                                changed |= expr_field(ui, "Position (0 start .. 1 end)", at, sc, Dim::NONE);
                                ui.label(RichText::new("The plane is square to the path there, so a profile sketched on it can be swept.").small().weak());
                            }
                        }
                    }
                    FeatureKind::ContourFlange { sketch, thickness, bend_radius, width, flip, op, .. } => {
                        changed |= sketch_combo(ui, sketch, &sketches);
                        ui.label("An open chain of lines; bends are added at its corners.");
                        changed |= rule_field(ui, "Thickness", thickness, &rule.thickness, sc, Dim::LENGTH);
                        changed |= rule_field(ui, "Bend radius (inner)", bend_radius, &rule.bend_radius, sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Width", width, sc, Dim::LENGTH);
                        changed |= ui.checkbox(flip, "Thickness on the other side").changed();
                        changed |= op_combo(ui, op);
                    }
                    FeatureKind::Unfold { face, k_factor } => {
                        field_btn(ui, Field::Face, format!("Fixed face: {}", labels::face(&face.name)), &mut d);
                        changed |= rule_field(ui, "K-factor", k_factor, &rule.k_factor, sc, Dim::NONE);
                    }
                    FeatureKind::EdgeFlange { edge, also, length, angle, bend_radius, k_factor, insets, relief } => {
                        field_btn(ui, Field::AxisEdge, if also.is_empty() { format!("Edge: {}", labels::edge(&edge.name)) } else { format!("Edges: {}", also.len() + 1) }, &mut d);
                        changed |= expr_field(ui, "Length (past the bend)", length, sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Angle (+ out of the sheet's face)", angle, sc, Dim::ANGLE);
                        changed |= rule_field(ui, "Bend radius (inner)", bend_radius, &rule.bend_radius, sc, Dim::LENGTH);
                        changed |= rule_field(ui, "K-factor", k_factor, &rule.k_factor, sc, Dim::NONE);
                        let mut part = insets.iter().any(|s| !s.trim().is_empty());
                        let r = ui.checkbox(&mut part, "Set in from the ends").on_hover_text("leave room for the flanges beside it, or make it narrower than the edge");
                        split_marks.push(("flange-part".into(), r.rect));
                        if r.changed() {
                            *insets = if part { ["5 mm".into(), "5 mm".into()] } else { Default::default() };
                            if !part {
                                *relief = Default::default();
                            }
                            changed = true;
                        }
                        if part {
                            changed |= expr_field(ui, "From one end", &mut insets[0], sc, Dim::LENGTH);
                            changed |= expr_field(ui, "From the other end", &mut insets[1], sc, Dim::LENGTH);
                            changed |= blank_field(ui, "Relief width", &mut relief[0], sc, Dim::LENGTH, "the sheet's thickness");
                            changed |= blank_field(ui, "Relief depth", &mut relief[1], sc, Dim::LENGTH, "the sheet's thickness");
                        }
                    }
                    FeatureKind::JoinByBend { a, b, bend_radius } => {
                        for (f, what, e) in [(Field::AxisEdge, "First sheet", &*a), (Field::AxisEdge2, "Second sheet", &*b)] {
                            let l = if e.name.is_empty() { "(click its end edge)".into() } else { format!("{} of {}", e.name, body_label(&e.body)) };
                            field_btn(ui, f, format!("{what}: {l}"), &mut d);
                        }
                        changed |= rule_field(ui, "Bend radius (inner)", bend_radius, &rule.bend_radius, sc, Dim::LENGTH);
                        ui.label(RichText::new("Both are extended or cut back to the bend, and become one body.").small().weak());
                    }
                    FeatureKind::CornerClosure { a, b, gap, overlap, flip, relief } => {
                        for (f, what, e) in [(Field::AxisEdge, "First flange", &*a), (Field::AxisEdge2, "Second flange", &*b)] {
                            let l = if e.name.is_empty() { "(click the edge at its end)".into() } else { e.name.clone() };
                            field_btn(ui, f, format!("{what}: {l}"), &mut d);
                        }
                        let over = !overlap.trim().is_empty();
                        ui.horizontal(|ui| {
                            for (v, t, tip) in [(false, "Symmetric", "both flanges end alike"), (true, "Overlap", "one flange covers the end of the other")] {
                                let r = ui.selectable_label(over == v, t).on_hover_text(tip);
                                split_marks.push((format!("corner-{t}"), r.rect));
                                if r.clicked() && over != v {
                                    *overlap = if v { "1".into() } else { String::new() };
                                    changed = true;
                                }
                            }
                        });
                        changed |= expr_field(ui, "Gap", gap, sc, Dim::LENGTH);
                        if over {
                            changed |= expr_field(ui, "Overlap (0 to 1)", overlap, sc, Dim::NONE);
                            let r = ui.checkbox(flip, "The second covers the first");
                            split_marks.push(("corner-flip".into(), r.rect));
                            changed |= r.changed();
                        }
                        let mut cut = !relief.trim().is_empty();
                        let r = ui.checkbox(&mut cut, "Relieve the corner").on_hover_text("cut back the corner of the sheet and the ends of both bends, so that they do not tear");
                        split_marks.push(("corner-relief".into(), r.rect));
                        if r.changed() {
                            *relief = if cut { "2 mm".into() } else { String::new() };
                            changed = true;
                        }
                        if cut {
                            changed |= expr_field(ui, "Relief size", relief, sc, Dim::LENGTH);
                        }
                    }
                    FeatureKind::Rip { along, gap, side } => {
                        let body = along.body();
                        let none = || EdgeRef { body, name: String::new(), hint: None };
                        let way = match along {
                            RipAlong::Face(_) => 0,
                            RipAlong::Edge(_) => 1,
                            RipAlong::Points { .. } => 2,
                        };
                        ui.horizontal(|ui| {
                            for (i, t, tip) in [(0, "Face", "take out a whole wall or bend"), (1, "Edge", "a slot along an edge between two walls, or where a wall becomes a bend"), (2, "Points", "a slot from one outer edge of a wall to another")] {
                                let r = ui.selectable_label(way == i, t).on_hover_text(tip);
                                split_marks.push((format!("rip-{t}"), r.rect));
                                if r.clicked() && way != i {
                                    changed = true;
                                    (*along, d.field) = match i {
                                        0 => (RipAlong::Face(FaceRef { body, name: String::new(), hint: None }), Field::Face),
                                        1 => (RipAlong::Edge(none()), Field::AxisEdge),
                                        _ => {
                                            let end = || RipPoint { edge: none(), at: String::new() };
                                            (RipAlong::Points { from: end(), to: end() }, Field::AxisEdge)
                                        }
                                    };
                                }
                            }
                        });
                        let lab = |n: &str, what: &str| if n.is_empty() { format!("(click {what})") } else { n.to_string() };
                        match along {
                            RipAlong::Face(f) => field_btn(ui, Field::Face, format!("Face: {}", lab(&f.name, "the wall to take out")), &mut d),
                            RipAlong::Edge(e) => field_btn(ui, Field::AxisEdge, format!("Edge: {}", lab(&e.name, "the edge to rip along")), &mut d),
                            RipAlong::Points { from, to } => {
                                for (f, what, p) in [(Field::AxisEdge, "From", from), (Field::AxisEdge2, "To", to)] {
                                    field_btn(ui, f, format!("{what}: {}", lab(&p.edge.name, "an outer edge")), &mut d);
                                    changed |= blank_field(ui, "   along the edge", &mut p.at, sc, Dim::LENGTH, "its middle");
                                }
                            }
                        }
                        if !matches!(along, RipAlong::Face(_)) {
                            changed |= expr_field(ui, "Gap", gap, sc, Dim::LENGTH);
                            ui.horizontal(|ui| {
                                ui.label("Slot");
                                for (v, t) in [(RipSide::Centre, "Centred"), (RipSide::Side1, "One side"), (RipSide::Side2, "Other side")] {
                                    let r = ui.selectable_value(side, v, t);
                                    split_marks.push((format!("rip-{v:?}"), r.rect));
                                    changed |= r.changed();
                                }
                            });
                        }
                    }
                    FeatureKind::Bend { face, sketch, line, angle, bend_radius, k_factor, flip } => {
                        field_btn(ui, Field::Face, format!("Sheet face: {}", labels::face(&face.name)), &mut d);
                        ui.label("Bend line sketch:");
                        changed |= sketch_combo(ui, sketch, &sketches);
                        let lines = sketch_lines.iter().find(|(id, _)| id == sketch).map(|(_, l)| l.clone()).unwrap_or_default();
                        egui::ComboBox::from_label("Bend line").selected_text(format!("line {line}")).show_ui(ui, |ui| {
                            for l in &lines {
                                changed |= ui.selectable_value(line, *l, format!("line {l}")).changed();
                            }
                        });
                        changed |= expr_field(ui, "Angle (+ up, - down)", angle, sc, Dim::ANGLE);
                        changed |= rule_field(ui, "Bend radius (inner)", bend_radius, &rule.bend_radius, sc, Dim::LENGTH);
                        changed |= rule_field(ui, "K-factor", k_factor, &rule.k_factor, sc, Dim::NONE);
                        changed |= ui.checkbox(flip, "Bend the other side").changed();
                    }
                    FeatureKind::Pipe { path, diameter, wall, op, .. } => {
                        ui.label("Path sketch (all its curves unless listed):");
                        changed |= sketch_combo(ui, &mut path.sketch, &sketches);
                        changed |= expr_field(ui, "Diameter", diameter, sc, Dim::LENGTH);
                        let mut hollow = !wall.is_empty();
                        if ui.checkbox(&mut hollow, "Hollow").changed() {
                            *wall = if hollow { "1 mm".into() } else { String::new() };
                            changed = true;
                        }
                        if hollow {
                            changed |= expr_field(ui, "Wall", wall, sc, Dim::LENGTH);
                        }
                        changed |= op_combo(ui, op);
                    }
                    FeatureKind::Coil { sketch, axis, pitch, turns, left_handed, taper, op, .. } => {
                        changed |= sketch_combo(ui, sketch, &sketches);
                        changed |= axis_ui(ui, axis, &mut d.field, Field::AxisEdge);
                        changed |= expr_field(ui, "Pitch", pitch, sc, Dim::LENGTH);
                        changed |= expr_field(ui, "Turns", turns, sc, Dim::NONE);
                        let mut lean = if taper.trim().is_empty() { "0 deg".to_string() } else { taper.clone() };
                        if expr_field(ui, "Leans outwards", &mut lean, sc, Dim::ANGLE) {
                            *taper = lean;
                            changed = true;
                        }
                        changed |= ui.checkbox(left_handed, "Left-handed").changed();
                        changed |= op_combo(ui, op);
                    }
                }
                if kind != d.kind {
                    d.kind = kind;
                    changed = true;
                }
                // allowed is what was asked about, not what it is changed to after that
                if d.many.as_ref().is_some_and(|m| m.0 != d.plain()) {
                    d.many = None;
                    if d.kind.is_large() && let Some(l) = d.kind.large_mut() {
                        *l = Some(false);
                        changed = true;
                    }
                }
                let made = sc.filter(|_| self.scene_rev == self.want).and_then(|s| s.status.get(&d.edit.unwrap_or(FeatureId(self.doc.next_feature))));
                if let Some(n) = made.and_then(|s| s.triangles) {
                    d.many = Some((d.plain(), n));
                }
                if let Some((_, n)) = d.many {
                    let r = ui.colored_label(Color32::from_rgb(240, 200, 90), format!("{} triangles: not shown beforehand. OK makes it all the same; that can take minutes, and what comes after it is slow. Or make it lighter.", grouped(n)));
                    split_marks.push(("dialog-large".into(), r.rect));
                }
                // live status of the preview
                if let Some(s) = sc.filter(|_| d.many.is_none() && (!d.kind.is_large() || d.edit.is_some())) {
                    let id = d.edit.or_else(|| Some(FeatureId(self.doc.next_feature)));
                    if let Some(st) = id.and_then(|i| s.status.get(&i)) {
                        for e in &st.errors {
                            let r = ui.colored_label(Color32::from_rgb(255, 110, 90), format!("! {e}"));
                            if !st.details.is_empty() {
                                r.on_hover_text(format!("In the kernel's words:\n{}", st.details.join("\n")));
                            }
                        }
                        for w in &st.warnings {
                            ui.colored_label(Color32::from_rgb(240, 200, 90), format!("• {w}"));
                        }
                        for n in &st.notes {
                            ui.label(format!("• {n}"));
                        }
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("  OK  ").clicked() {
                        ok = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        let asked = self.confirm.is_some();
        // Enter in a number ends the typing, and not the form with it
        let typed = std::mem::replace(&mut form.typing, ctx.egui_wants_keyboard_input());
        if ctx.input(|i| i.key_pressed(egui::Key::Enter)) && !ctx.egui_wants_keyboard_input() && !asked && !(typed && matches!(d.kind, FeatureKind::Form { .. })) {
            ok = true;
        }
        if let Some(w) = &window {
            self.handle_rects.insert("dialog".into(), w.response.rect);
        }
        // Escape in a text field of another window is for that one
        let here = self.typing_in.is_none() || self.typing_in == window.as_ref().map(|w| w.response.layer_id);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && here && !asked {
            cancel = !matches!(d.kind, FeatureKind::Form { .. }) || !form.escape();
        }
        if changed {
            self.want += 1;
        }
        self.form = form;
        if cancel {
            self.want += 1;
            self.unmake(&d);
            return;
        }
        self.mark_handles(split_marks);
        if chained != self.ui_cfg.tangent_chain {
            self.ui_cfg.tangent_chain = chained;
            self.save_ui();
        }
        let loft = std::mem::take(&mut self.form.make);
        if let FeatureKind::Custom { script, .. } = &mut d.kind {
            if scripted.take {
                *script = self.script.text().into();
            }
            if scripted.take || scripted.allow {
                self.allow_script(script);
            }
            if scripted.show {
                self.script.put(script.clone(), None);
            }
        }
        self.dialog = Some(d);
        if loft {
            self.form_over_lines("form_loft");
        }
        if let Some(to) = hole_to {
            return self.switch_hole(to);
        }
        if ok {
            self.commit_dialog();
        }
    }

    fn sketch_panel(&mut self, ui: &mut egui::Ui) {
        let ev = self
            .scene
            .as_ref()
            .map(|s| s.params.clone())
            .unwrap_or_default();
        let mut finish: Option<bool> = None;
        // projected geometry (kept on the feature, recomputed with the model)
        if let Some(fid) = self.sketch.as_ref().map(|se| se.fid) {
            let n = match self.doc.feature(fid).map(|f| &f.kind) {
                Some(FeatureKind::Sketch { projected, .. }) => projected.len(),
                _ => 0,
            };
            ui.horizontal(|ui| {
                ui.toggle_value(&mut self.project_mode, "Project")
                    .on_hover_text("Click faces (their outlines) or edges of bodies to project them into this sketch. They follow the model.");
                ui.label(format!("{n} projected"));
                if n > 0
                    && ui.button("Clear").clicked()
                    && let Some(FeatureKind::Sketch { plane, sketch, .. }) = self.doc.feature(fid).map(|f| f.kind.clone())
                {
                    self.apply(Command::EditFeature { id: fid, kind: FeatureKind::Sketch { plane, sketch, projected: vec![] } });
                }
            });
        }
        let Some(se) = &mut self.sketch else { return };
        ui.heading("Sketch");
        egui::Grid::new("sketch-tools").num_columns(3).spacing([4.0, 4.0]).show(ui, |ui| {
            for (i, (t, l, k)) in Tool::ALL.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(88.0, 30.0), egui::Sense::click());
                let on = se.tool == *t;
                let p = ui.painter();
                if on {
                    p.rect_filled(rect, 5.0, Color32::from_rgb(0, 92, 160));
                } else if resp.hovered() {
                    p.rect_filled(rect, 5.0, Color32::from_rgb(56, 61, 72));
                }
                crate::icons::paint(p, egui::Rect::from_min_size(rect.min + egui::vec2(4.0, 4.0), egui::vec2(22.0, 22.0)), sketch_icon(*t));
                p.text(rect.min + egui::vec2(30.0, 15.0), egui::Align2::LEFT_CENTER, *l, egui::FontId::proportional(12.0), Color32::from_rgb(224, 228, 236));
                let resp = resp.on_hover_text(if *k == "-" { l.to_string() } else { format!("{l} ({k})") });
                if resp.clicked() {
                    se.tool = *t;
                    se.chain = None;
                    se.clicks.clear();
                }
                if i % 3 == 2 {
                    ui.end_row();
                }
            }
        });
        ui.add_space(4.0);
        let cfg = &mut self.ui_cfg;
        let mut snap_changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Snap").strong());
            snap_changed |= ui.toggle_value(&mut cfg.snap_objects, "Points").on_hover_text("ends, midpoints, centres, quadrants, crossings, curves, origin").changed();
            snap_changed |= ui.toggle_value(&mut cfg.snap_grid, "Grid").on_hover_text("round to the grid (it refines as you zoom)").changed();
            snap_changed |= ui.toggle_value(&mut cfg.snap_angle, "Angles").on_hover_text("lines snap to multiples of the angle step").changed();
            snap_changed |= ui.toggle_value(&mut cfg.snap_align, "Align").on_hover_text("line up with existing points (dashed guides)").changed();
            egui::ComboBox::from_id_salt("angle-step")
                .width(58.0)
                .selected_text(format!("{}°", cfg.angle_step))
                .show_ui(ui, |ui| {
                    for a in [5.0, 15.0, 30.0, 45.0, 90.0] {
                        snap_changed |= ui.selectable_value(&mut cfg.angle_step, a, format!("{a}°")).changed();
                    }
                });
            snap_changed |= ui.toggle_value(&mut cfg.sketch_grid, "Show grid").changed();
        });
        ui.label(RichText::new(format!("grid {} mm · hold Alt to place freely", fmt_step(se.opts.grid_step))).small().weak());
        if snap_changed {
            se.opts = snap_opts(cfg);
            if self.shot.is_none() {
                let _ = cfg.save();
            }
        }
        let Some(se) = &mut self.sketch else { return };
        ui.separator();
        ui.label(RichText::new("Constraints (select geometry first)").weak());
        let opts = se.constraint_options();
        ui.horizontal_wrapped(|ui| {
            for (l, k) in opts {
                if ui.button(l).clicked() {
                    se.add_constraint(k, &ev);
                    se.sel.clear();
                }
            }
            if let Some(k) = se.dimension_option()
                && ui.button("Dimension (D)").clicked()
            {
                let id = se.add_constraint(k.clone(), &ev);
                se.dim_edit = Some((id, k.value_text().unwrap_or("").to_string()));
                se.sel.clear();
            }
            if ui.button("Fix/unfix").clicked() {
                se.toggle_fix(&ev);
            }
            if ui.button("Construction (X)").clicked() {
                se.toggle_construction();
            }
            if let Some(add) = se.handle_option() {
                let b = ui
                    .button(if add { "Add tangent handle" } else { "Remove tangent handle" })
                    .on_hover_text("holds the spline to a direction at this point: drag the square end, further out to keep to it longer");
                self.handle_rects.insert("sketch-tangent-handle".into(), b.rect);
                if b.clicked() {
                    se.toggle_handles(&ev);
                }
            }
            if ui.button("Delete").clicked() {
                se.delete_selection(&ev);
            }
            if ui
                .button("AutoConstrain")
                .on_hover_text("add the relations the drawing nearly has: joined ends, horizontal/vertical, tangent, equal radii, parallel, perpendicular (never over-constrains)")
                .clicked()
            {
                se.auto_constrain(&ev);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Value");
            ui.add(egui::TextEdit::singleline(&mut se.tool_value).desired_width(70.0))
                .on_hover_text("fillet radius, chamfer and offset distance (an expression)");
            let way = "by the value, for curves that join end to end. Closed shapes go outward with Offset and inward with Offset (other side)";
            let o = ui.button("Offset").on_hover_text(way);
            let other = ui.button("Offset (other side)").on_hover_text(way);
            self.handle_rects.insert("sketch-offset".into(), o.rect);
            self.handle_rects.insert("sketch-offset-other".into(), other.rect);
            if o.clicked() || other.clicked() {
                se.offset_selection(&ev, other.clicked());
            }
            if ui.button("Mirror").on_hover_text("select curves, then the mirror line last").clicked() {
                se.mirror_selection(&ev);
            }
            ui.add(egui::DragValue::new(&mut se.polygon_sides).range(3..=64).prefix("sides "));
            ui.checkbox(&mut se.polygon_inscribed, "inscribed");
            if ui.button("Circular pattern").on_hover_text("copies of the selected curves around the selected point (or the origin); count = sides").clicked() {
                let n = se.polygon_sides;
                se.pattern_selection(&ev, n);
            }
        });

        // the shape of the conic or control-point spline picked, or of the next one drawn
        use construct_sketch::Geom;
        let picked = se.sketch.curves.iter().find(|c| se.sel.contains(&c.id) && matches!(c.geom, Geom::Conic { .. } | Geom::CpSpline { .. })).map(|c| (c.id, c.geom.clone()));
        let (mut rho, mut degree) = match (&picked, se.tool) {
            (Some((_, Geom::Conic { rho, .. })), _) => (Some(*rho), None),
            (Some((_, Geom::CpSpline { degree, .. })), _) => (None, Some(*degree)),
            (_, sketcher::Tool::Conic) => (Some(se.conic_rho), None),
            (_, sketcher::Tool::ControlSpline) => (None, Some(se.cp_degree)),
            _ => (None, None),
        };
        let mut reshaped = false;
        let mut mark = None;
        if let Some(r) = &mut rho {
            ui.horizontal(|ui| {
                ui.label("Rho");
                let d = ui.add(egui::DragValue::new(r).range(0.05..=0.95).speed(0.005).max_decimals(3)).on_hover_text("how far the curve reaches to the corner: under 0.5 part of an ellipse, 0.5 a parabola, over it a hyperbola");
                mark = Some(("sketch-rho".to_string(), d.rect));
                reshaped = d.changed();
            });
        }
        if let Some(n) = &mut degree {
            let most = match &picked {
                Some((_, Geom::CpSpline { ctrl, .. })) => (ctrl.len() - 1).min(construct_sketch::spline::CP_MAX_DEGREE),
                _ => construct_sketch::spline::CP_MAX_DEGREE,
            };
            ui.horizontal(|ui| {
                ui.label("Degree");
                let d = ui.add(egui::DragValue::new(n).range(1..=most)).on_hover_text("1 follows the points straight; a higher degree is smoother and keeps further away from them");
                mark = Some(("sketch-degree".to_string(), d.rect));
                reshaped = d.changed();
            });
        }
        if reshaped {
            match &picked {
                Some((id, _)) => {
                    let id = *id;
                    se.reshape(id, rho, degree, &ev);
                }
                None => (se.conic_rho, se.cp_degree) = (rho.unwrap_or(se.conic_rho), degree.unwrap_or(se.cp_degree)),
            }
        }

        if let Some((cid, text)) = &mut se.dim_edit {
            let cid = *cid;
            ui.separator();
            ui.label("Dimension value (expression)");
            let r = ui.text_edit_singleline(text);
            r.request_focus();
            let dim = if se.sketch.constraint(cid).is_some_and(|c| c.kind.is_angle()) {
                construct_params::Dim::ANGLE
            } else {
                construct_params::Dim::LENGTH
            };
            match ev.eval_field(text, dim) {
                Ok(v) => {
                    ui.label(
                        RichText::new(format!(
                            "= {}",
                            if dim == construct_params::Dim::ANGLE {
                                format!("{:.4}°", v.to_degrees())
                            } else {
                                sketcher::fmt_len(v)
                            }
                        ))
                        .weak(),
                    );
                }
                Err(e) => {
                    ui.colored_label(Color32::from_rgb(255, 110, 90), e.to_string());
                }
            }
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let t = text.clone();
                if let Some(c) = se.sketch.constraints.iter_mut().find(|c| c.id == cid)
                    && let Some(v) = c.kind.value_text_mut()
                {
                    *v = t;
                }
                se.dim_edit = None;
                se.solve(&ev);
            }
        }
        ui.separator();
        if let Some(r) = &se.report {
            let (txt, col) = match &r.status {
                construct_sketch::SolveStatus::FullyConstrained => (
                    "Fully constrained".to_string(),
                    Color32::from_rgb(120, 220, 120),
                ),
                construct_sketch::SolveStatus::UnderConstrained(n) => (
                    format!("{n} degrees of freedom left"),
                    Color32::from_rgb(120, 180, 255),
                ),
                construct_sketch::SolveStatus::Conflicting => (
                    format!("Conflicting constraints: {:?}", r.conflicting),
                    Color32::from_rgb(255, 110, 90),
                ),
                construct_sketch::SolveStatus::InvalidDimension => (
                    "A dimension's value is invalid".into(),
                    Color32::from_rgb(255, 110, 90),
                ),
            };
            ui.colored_label(col, txt);
            if r.redundant_equations > 0 {
                ui.label(
                    RichText::new(format!(
                        "{} redundant constraint equation(s)",
                        r.redundant_equations
                    ))
                    .weak(),
                );
            }
        }
        let (regions, issues) = se.sketch.regions();
        ui.label(format!("{} closed profile(s)", regions.len()));
        for i in issues.iter().take(4) {
            ui.label(
                RichText::new(i.to_string())
                    .color(Color32::from_rgb(240, 200, 90))
                    .small(),
            );
        }
        if let Some(m) = se.message.take() {
            self.log.push((m, true));
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Finish sketch").clicked() {
                finish = Some(true);
            }
            if ui.button("Cancel").clicked() {
                finish = Some(false);
            }
        });
        ui.label(RichText::new("Left-click: draw/select · drag a point to move it · right-click: end line · middle-drag: orbit · right-drag: pan · wheel: zoom").weak().small());
        if let Some(k) = finish {
            self.finish_sketch(k);
        }
        self.mark_handles(mark.into_iter().collect());
    }

    fn browser(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(&self.doc.meta.name);
        });
        ui.horizontal(|ui| {
            ui.label("Units");
            let mut u = self.doc.units;
            egui::ComboBox::from_id_salt("units")
                .selected_text(u.symbol())
                .show_ui(ui, |ui| {
                    for x in construct_params::LengthUnit::ALL {
                        ui.selectable_value(&mut u, x, x.symbol());
                    }
                });
            if u != self.doc.units {
                self.apply(Command::SetUnits { units: u });
            }
        });
        ui.separator();
        self.derived_ui(ui);
        self.views_folder(ui);
        self.callouts_folder(ui);
        egui::CollapsingHeader::new("Origin")
            .default_open(true)
            .show(ui, |ui| {
                for (p, l) in [
                    (OriginPlane::XY, "XY plane"),
                    (OriginPlane::XZ, "XZ plane"),
                    (OriginPlane::YZ, "YZ plane"),
                ] {
                    let r = ui.horizontal(|ui| {
                        small_icon(ui, "plane");
                        ui.selectable_label(false, l)
                    }).inner;
                    if r.clicked() {
                        self.take_plane(PlaneRef::Origin(p));
                    }
                }
            });
        if let Some(s) = self.scene.clone() {
            self.components_ui(ui, &s);
            let folder = |want: fn(&FeatureKind) -> Option<&'static str>| -> Vec<(FeatureId, String, &'static str)> {
                self.doc.active().iter().filter_map(|f| want(&f.kind).map(|icon| (f.id, f.name.clone(), icon))).collect()
            };
            let sk = folder(|k| matches!(k, FeatureKind::Sketch { .. }).then_some("sketch"));
            let con = folder(|k| match k {
                FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionPlaneBy { .. } => Some("plane"),
                FeatureKind::ConstructionAxis { .. } => Some("axis"),
                FeatureKind::ConstructionPoint { .. } => Some("point"),
                FeatureKind::ConstructionPattern { kind: PatternKind::Mirror { .. }, .. } => Some("mirror"),
                FeatureKind::ConstructionPattern { .. } => Some("planepattern"),
                _ => None,
            });
            for (title, items) in [("Sketches", sk), ("Construction", con)] {
                if title == "Construction" && items.is_empty() {
                    continue;
                }
                egui::CollapsingHeader::new(format!("{title} ({})", items.len())).id_salt(title)
                .default_open(true)
                .show(ui, |ui| {
                    for (id, name, icon) in items {
                        ui.horizontal(|ui| {
                            let mut vis = !self.doc.hidden_sketches.contains(&id);
                            let changed = eye_toggle(ui, &mut vis).changed();
                            small_icon(ui, icon);
                            if changed {
                                self.apply(Command::SetSketchVisible { sketch: id, visible: vis });
                            }
                            let on = self.sel.contains(&Sel::Feature(id));
                            let r = ui.selectable_label(on, &name).on_hover_text("click to highlight · double-click to edit");
                            self.handle_rects.insert(format!("browser-{name}"), r.rect);
                            if r.clicked() && s.points.contains_key(&id) && self.wanted().is_some() {
                                self.land(AlignOn::Spot { spot: id });
                            } else if r.clicked() && s.planes.contains_key(&id) && (self.pick_sketch_plane || self.dialog.is_some()) {
                                self.take_plane(PlaneRef::Construction(id));
                            } else if r.double_clicked() {
                                self.edit_feature(id);
                            } else if r.clicked() {
                                self.sel = vec![Sel::Feature(id)];
                            }
                        });
                        // the planes a pattern makes, while one is asked for
                        if self.wants_plane() {
                            for n in s.plane_copies.keys().filter(|k| k.0 == id).map(|k| k.1) {
                                let r = ui.indent(("copy", id, n), |ui| ui.selectable_label(false, format!("{name} {n}"))).inner;
                                self.handle_rects.insert(format!("browser-{name} {n}"), r.rect);
                                if r.clicked() {
                                    self.take_plane(PlaneRef::Copy(id, n));
                                }
                            }
                        }
                    }
                });
            }
        }
        self.analysis_folder(ui);
        ui.separator();
        let b = ui.button("Parameters…");
        self.mark_handles(vec![("params".into(), b.rect)]);
        if b.clicked() {
            self.show_params = !self.show_params;
        }
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        let Some(s) = self.scene.clone() else { return };
        if self.measuring.on {
            self.measure_panel(ui);
            return;
        }
        if self.callout_panel(ui) {
            return;
        }
        if self.sel.is_empty() {
            ui.label(
                RichText::new(
                    "Select a face, edge, vertex or body to inspect it. Double-click selects a whole body.",
                )
                .weak(),
            );
            return;
        }
        self.measure_table(ui);
        labels::set_features(&self.doc);
        for sel in self.sel.clone() {
            match &sel {
                Sel::Body(b) => {
                    if let Some(body) = s.body(*b) {
                        ui.strong(&body.name);
                        if let SceneBodyKind::Sheet { area, .. } = &body.kind {
                            ui.label(format!("Surface, area {area:.4} mm²"));
                        }
                        if let SceneBodyKind::Solid { mass: Some(m), .. } = &body.kind {
                            ui.label(format!("Volume {:.4} mm³", m.volume));
                            ui.label(format!("Area {:.4} mm²", m.area));
                            ui.label(format!(
                                "Centroid {:.3}, {:.3}, {:.3}",
                                m.centroid.x, m.centroid.y, m.centroid.z
                            ));
                            let e = m.bbox_max - m.bbox_min;
                            ui.label(format!("Size {:.3} × {:.3} × {:.3}", e.x, e.y, e.z));
                            let cur = self.doc.body_materials.get(b).cloned().unwrap_or_default();
                            let mut pick = cur.clone();
                            // one for each body when several are selected
                            let mut marks = Vec::new();
                            let shown = ui.push_id(b, |ui| egui::ComboBox::from_label("Material")
                                .selected_text(if cur.is_empty() { "(none)" } else { cur.as_str() })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut pick, String::new(), "(none)");
                                    for mt in self.materials() {
                                        let r = ui.selectable_value(&mut pick, mt.name.to_string(), format!("{} ({} g/cm³)", mt.name, mt.density));
                                        marks.push((format!("material-{}", mt.name), r.rect));
                                    }
                                }));
                            marks.push(("material".into(), shown.inner.response.rect));
                            self.mark_handles(marks);
                            if pick != cur {
                                self.set_material(*b, &pick);
                            }
                            self.materials_button(ui);
                            if let Some(mt) = self.doc.material(&cur) {
                                ui.label(format!("Mass {:.3} g", construct_model::material::mass_g(m.volume, mt.density)));
                                let i = construct_model::material::inertia_g_mm2(m, mt.density);
                                ui.label(RichText::new(format!("Inertia about centroid (g·mm²)\nIxx {:.4e}  Iyy {:.4e}  Izz {:.4e}\nIxy {:.4e}  Iyz {:.4e}  Ixz {:.4e}", i[0][0], i[1][1], i[2][2], i[0][1], i[1][2], i[0][2])).small());
                            }
                        } else {
                            ui.label(format!(
                                "Mesh body, {} triangles",
                                body.mesh.triangle_count()
                            ));
                        }
                        if body.problems.is_empty() {
                            ui.colored_label(Color32::from_rgb(120, 220, 120), "Valid solid");
                        } else {
                            ui.colored_label(
                                Color32::from_rgb(255, 110, 90),
                                format!("{} validity problem(s)", body.problems.len()),
                            )
                            .on_hover_text(format!("{}\n\nRepair, under MODIFY, can mend much of this.", body.problems.join("\n")));
                        }
                        // what is typed stays until the field is left; Escape gives the old name back
                        let typed = egui::Id::unique(("body-name", *b));
                        let mut name = ui.data(|d| d.get_temp::<String>(typed)).unwrap_or_else(|| body.name.clone());
                        ui.horizontal(|ui| {
                            ui.label("Name");
                            let r = ui.text_edit_singleline(&mut name);
                            self.mark_handles(vec![("body-name".into(), r.rect)]);
                            if r.has_focus() {
                                ui.data_mut(|d| d.insert_temp(typed, name.clone()));
                            } else {
                                ui.data_mut(|d| d.remove::<String>(typed));
                            }
                            if r.lost_focus() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) && !name.trim().is_empty() && name != body.name {
                                self.apply(Command::RenameBody {
                                    body: *b,
                                    name: name.clone(),
                                });
                            }
                        });
                        self.end_drag(ui);
                        let mut col = self.body_colour(*b, self.body_index(*b).unwrap_or(0));
                        ui.horizontal(|ui| {
                            ui.label("Colour");
                            if looks::colour_button(ui, &mut col).changed() {
                                self.apply_drag(ui, Command::SetBodyColour { body: *b, rgb: col });
                            }
                        });
                        self.props_ui(ui, *b);
                    }
                }
                Sel::Face { body, name, hint } => {
                    ui.strong("Face");
                    ui.label(labels::face(name)).on_hover_text(name);
                    ui.label(format!(
                        "on {}",
                        s.body(*body).map(|b| b.name.as_str()).unwrap_or("?")
                    ));
                    ui.label(format!(
                        "normal {:.3}, {:.3}, {:.3}",
                        hint.dir.x, hint.dir.y, hint.dir.z
                    ));
                }
                Sel::Edge { name, body, .. } => {
                    ui.strong("Edge");
                    ui.label(labels::edge(name)).on_hover_text(name);
                    ui.label(format!("on {}", s.body(*body).map(|b| b.name.as_str()).unwrap_or("?")));
                }
                Sel::Vertex { edge, at } => {
                    ui.strong("Vertex");
                    // one or two are measured above
                    if self.sel.len() > 2 {
                        ui.label(self.point_text(*at));
                    }
                    ui.label(format!("on {}", s.body(edge.body).map(|b| b.name.as_str()).unwrap_or("?")));
                }
                Sel::Feature(_) => {}
                Sel::Sketched { sketch, part } => self.part_info(ui, *sketch, part),
            }
            ui.separator();
        }
    }

    /// Saved print settings, and filaments that set temperatures and speed.
    fn profiles_ui(&mut self, ui: &mut egui::Ui) {
        let mut marks = Vec::new();
        let names: Vec<String> = self.ui_cfg.print_profiles.iter().map(|p| p.name.clone()).collect();
        let changed = self.ui_cfg.print_settings() != self.print_settings;
        let mut pick = None;
        ui.horizontal(|ui| {
            ui.label("Profile");
            let now = self.ui_cfg.print_profile.clone();
            let shown = now.clone().unwrap_or_else(|| "Standard".into()) + if changed { " (changed)" } else { "" };
            let r = egui::ComboBox::from_id_salt("print-profile").selected_text(shown).show_ui(ui, |ui| {
                for n in std::iter::once(None).chain(names.iter().cloned().map(Some)) {
                    if ui.selectable_label(n == now, n.as_deref().unwrap_or("Standard")).clicked() {
                        pick = Some(n);
                    }
                }
            });
            marks.push(("print-profile".into(), r.response.rect));
            if now.is_some() && ui.button("×").on_hover_text("delete this profile").clicked() {
                self.ui_cfg.print_profiles.retain(|p| Some(&p.name) != now.as_ref());
                pick = Some(None);
            }
        });
        if let Some(n) = pick {
            self.ui_cfg.print_profile = n;
            self.print_settings = self.ui_cfg.print_settings();
            self.save_ui();
        }
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.profile_name).desired_width(130.0).hint_text("printer, material…"));
            marks.push(("print-name".into(), r.rect));
            let name = self.profile_name.trim().to_string();
            let r = ui.add_enabled(!name.is_empty() && name != "Standard", egui::Button::new("Save profile"));
            marks.push(("print-save".into(), r.rect));
            if r.clicked() {
                self.ui_cfg.keep_profile(&name, self.print_settings.clone());
                self.profile_name.clear();
                self.save_ui();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Filament");
            for f in construct_slice::FILAMENTS {
                let ps = &mut self.print_settings;
                let r = ui.selectable_label((ps.nozzle_temp, ps.bed_temp, ps.print_speed) == (f.1, f.2, f.3), f.0).on_hover_text(format!("nozzle {} °C, bed {} °C, {} mm/s: usual starting values", f.1, f.2, f.3));
                marks.push((format!("print-{}", f.0), r.rect));
                if r.clicked() {
                    ps.set_filament(f.0);
                }
            }
        });
        self.mark_handles(marks);
    }

    fn make_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (i, (icon, l)) in [("print", "Additive"), ("mill", "Subtractive")].iter().enumerate() {
                let on = self.camlib.tab == i as u8;
                let r = ui.add(egui::Button::selectable(on, format!("    {l}")).min_size(egui::vec2(120.0, 28.0)));
                crate::icons::paint(ui.painter(), egui::Rect::from_min_size(r.rect.min + egui::vec2(6.0, 5.0), egui::vec2(18.0, 18.0)), icon);
                if r.clicked() {
                    self.camlib.tab = i as u8;
                }
            }
        });
        ui.separator();
        if self.camlib.tab == 1 {
            ui.heading("Make · Mill");
            let Some(s) = self.scene.clone() else { return };
            self.mills_ui(ui, &s);
            ui.separator();
            egui::CollapsingHeader::new("Without a setup").default_open(self.doc.mill_setups.is_empty()).show(ui, |ui| {
                ui.label(RichText::new("2.5D roughing, wall finishing and drilling with one cutter, Z up and zero at the design's origin. These settings are not kept with the design.").weak().small());
                let r = ui.button("Keep as a setup").on_hover_text("a setup in the design with this stock, cutter and these speeds");
                sim::mark(ui, "mill-keep", &r);
                if r.clicked() {
                    self.keep_as_setup();
                }
                self.mill_ui(ui, &s);
            });
            return;
        }
        ui.heading("Make · 3D print");
        ui.label(
            RichText::new("Checks run on the display tessellation of each visible body.")
                .weak()
                .small(),
        );
        ui.add(egui::Slider::new(&mut self.overhang_deg, 20.0..=80.0).text("overhang limit °"));
        ui.checkbox(&mut self.overhang_view, "Show overhangs in red");
        let Some(s) = self.scene.clone() else { return };
        for b in s.bodies.iter().filter(|b| b.visible) {
            let tm = construct_mesh::TriMesh {
                positions: b.mesh.positions.clone(),
                indices: b.mesh.indices.clone(),
            };
            let a = construct_mesh::analyse(&tm, self.overhang_deg as f64);
            ui.separator();
            ui.strong(&b.name);
            let ok = |ui: &mut egui::Ui, good: bool, t: &str| {
                ui.colored_label(
                    if good {
                        Color32::from_rgb(120, 220, 120)
                    } else {
                        Color32::from_rgb(255, 110, 90)
                    },
                    format!("{} {t}", if good { "OK" } else { "NO" }),
                );
            };
            ok(ui, a.watertight(), "watertight");
            ok(ui, a.inconsistent_edges == 0, "consistent orientation");
            ok(ui, a.components == 1, &format!("{} shell(s)", a.components));
            ui.label(format!(
                "volume {:.2} mm³ · {} triangles",
                a.volume, a.triangles
            ));
            ui.label(format!("overhang area {:.1} mm²", a.overhang_area));
            let e = a.bbox_max - a.bbox_min;
            ui.label(format!(
                "footprint {:.1} × {:.1} mm, height {:.1} mm",
                e.x, e.y, e.z
            ));
        }
        ui.separator();
        let mut on = self.section.is_some();
        if ui.checkbox(&mut on, "Layer section preview").changed() {
            self.section = if on { Some(0.2) } else { None };
        }
        if let Some(z) = &mut self.section {
            let top = s
                .bodies
                .iter()
                .filter(|b| b.visible)
                .flat_map(|b| b.mesh.positions.iter().map(|p| p[2]))
                .fold(1.0f32, f32::max);
            ui.add(egui::Slider::new(z, 0.0..=top).text("Z (mm)"));
        }
        ui.separator();
        ui.add(
            egui::Slider::new(&mut self.export_chord, 0.002..=0.2)
                .logarithmic(true)
                .text("export chord (mm)"),
        );
        ui.horizontal(|ui| {
            if ui.button("Export 3MF…").clicked() {
                self.export(ExportFormat::ThreeMf);
            }
            if ui.button("Export STL…").clicked() {
                self.export(ExportFormat::StlBinary);
            }
        });
        self.slicer_ui(ui);
        ui.separator();
        ui.strong("Slice (FFF, Marlin G-code)");
        self.profiles_ui(ui);
        let ps = &mut self.print_settings;
        ui.add(egui::Slider::new(&mut ps.layer_height, 0.05..=0.4).text("layer height mm"));
        ui.add(egui::Slider::new(&mut ps.line_width, 0.2..=1.0).text("line width mm"));
        ui.add(egui::Slider::new(&mut ps.perimeters, 1..=6).text("perimeters"));
        let mut infill = ps.infill_density * 100.0;
        if ui.add(egui::Slider::new(&mut infill, 0.0..=100.0).text("infill %")).changed() {
            ps.infill_density = infill / 100.0;
        }
        ui.add(egui::Slider::new(&mut ps.top_layers, 0..=10).text("top layers"));
        ui.add(egui::Slider::new(&mut ps.bottom_layers, 0..=10).text("bottom layers"));
        let r = ui.checkbox(&mut ps.supports, "supports");
        let mark = vec![("print-supports".to_string(), r.rect)];
        if ps.supports {
            ui.indent("supports", |ui| {
                ui.add(egui::Slider::new(&mut ps.support_spacing, 0.5..=6.0).text("line spacing mm"));
                ui.add(egui::Slider::new(&mut ps.support_z_gap, 0..=3).text("empty layers to the part")).on_hover_text("a gap makes the support easier to break off, and the side over it rougher");
                ui.add(egui::Slider::new(&mut ps.support_interface_layers, 0..=6).text("dense layers on top")).on_hover_text("closer lines right under the part, for a smoother side");
                if ps.support_interface_layers > 0 {
                    ui.add(egui::Slider::new(&mut ps.support_interface_spacing, 0.4..=3.0).text("their spacing mm"));
                }
            });
        }
        self.mark_handles(mark);
        ui.checkbox(&mut self.auto_orient, "auto-orient (least support, then widest base)");
        let ps = &mut self.print_settings;
        ui.add(egui::Slider::new(&mut ps.nozzle_temp, 150.0..=300.0).text("nozzle °C"));
        ui.add(egui::Slider::new(&mut ps.bed_temp, 0.0..=120.0).text("bed °C"));
        ui.horizontal(|ui| {
            ui.label("bed");
            ui.add(egui::DragValue::new(&mut ps.bed[0]).suffix(" mm"));
            ui.label("×");
            ui.add(egui::DragValue::new(&mut ps.bed[1]).suffix(" mm"));
        });
        self.plate_ui(ui, &s);
        if let Some(rx) = &self.slicing {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("slicing…");
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            if let Ok(r) = rx.try_recv() {
                self.slicing = None;
                match r {
                    Err(e) => self.error(e),
                    Ok((g, st, left)) if self.slice_to_printer => {
                        let about = format!("{} layers, {:.2} m of filament ({:.1} cm³), about {:.0} min", st.layers, st.filament_length / 1000.0, st.volume / 1000.0, st.time / 60.0);
                        self.printing = Some(printing::Printing::new(&self.doc.meta.name, g, about, left));
                    }
                    Ok((g, st, left)) => {
                        self.save_gcode(g, st);
                        if let Some(t) = left {
                            self.error(t);
                        }
                    }
                }
            }
        } else {
            let mut marks = vec![];
            ui.horizontal(|ui| {
                let file = ui.button("Slice to G-code…").on_hover_text("Saves the program for the printer as a file");
                let send = ui.button("Slice and send to printer…").on_hover_text("OctoPrint, Klipper or PrusaLink on your network. You see what it is before anything is sent");
                marks.push(("slice-send".into(), send.rect));
                if file.clicked() || send.clicked() {
                    self.slice_to_printer = send.clicked();
                    self.slice_start(&s);
                }
            });
            self.mark_handles(marks);
        }
    }

    /// Laying the bodies out on the bed, with a plan of it.
    fn plate_ui(&mut self, ui: &mut egui::Ui, s: &Scene) {
        let mut marks = Vec::new();
        let r = ui.checkbox(&mut self.arrange, "arrange the bodies on the bed").on_hover_text("Lays each visible body flat on the bed, apart from the others, instead of printing them where they stand in the design");
        marks.push(("plate-arrange".into(), r.rect));
        if !self.arrange {
            self.mark_handles(marks);
            return;
        }
        let before = (self.plate_settings.clone(), r.changed());
        ui.horizontal(|ui| {
            ui.label("copies");
            let r = ui.add(egui::DragValue::new(&mut self.plate_settings.copies).range(1..=100));
            marks.push(("plate-copies".into(), r.rect));
            ui.label("gap");
            ui.add(egui::DragValue::new(&mut self.plate_settings.gap).range(0.0..=50.0).speed(0.1).suffix(" mm"));
            let r = ui.add_enabled(self.plating.is_none(), egui::Button::new("Show"));
            marks.push(("plate-show".into(), r.rect));
            if r.clicked() {
                let (bodies, set, mut ps) = (construct_io::scene_meshes(s, None, true), self.print_settings.clone(), self.plate_settings.clone());
                ps.orient = self.auto_orient;
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || drop(tx.send(construct_slice::plate::arrange(&bodies, &set, &ps))));
                self.plating = Some(rx);
            }
        });
        if before != (self.plate_settings.clone(), false) {
            self.plate = None;
        }
        self.mark_handles(marks);
        if let Some(rx) = &self.plating {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            if let Ok(r) = rx.try_recv() {
                self.plating = None;
                match r {
                    Ok(p) => self.plate = Some(p),
                    Err(e) => self.error(e),
                }
            }
        }
        let Some(p) = &self.plate else { return };
        let w = ui.available_width().min(260.0);
        let k = w / p.bed[0] as f32;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, p.bed[1] as f32 * k), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, Color32::from_rgb(46, 49, 56));
        let at = |i: u32| {
            let q = p.mesh.positions[i as usize];
            egui::pos2(rect.left() + q[0] * k, rect.bottom() - q[1] * k)
        };
        for (n, (_, tris)) in p.parts.iter().enumerate() {
            let ink = [Color32::from_rgb(96, 160, 224), Color32::from_rgb(120, 190, 130), Color32::from_rgb(224, 160, 90), Color32::from_rgb(180, 140, 215)][n % 4];
            let mut m = egui::Mesh::default();
            for t in p.mesh.indices[tris.start * 3..tris.end * 3].chunks_exact(3) {
                for i in t {
                    m.indices.push(m.vertices.len() as u32);
                    m.colored_vertex(at(*i), ink);
                }
            }
            painter.add(m);
        }
        ui.label(RichText::new(format!("{} on the bed, seen from above", if p.parts.len() == 1 { "1 part".into() } else { format!("{} parts", p.parts.len()) })).weak().small());
    }

    fn slice_start(&mut self, s: &Scene) {
        {
            let mesh = construct_io::print_mesh(&s);
            let settings = self.print_settings.clone();
            let orient = self.auto_orient;
            let lay = self.arrange.then(|| (construct_io::scene_meshes(s, None, true), construct_slice::plate::PlateSettings { orient, ..self.plate_settings.clone() }));
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mesh = match lay {
                    Some((bodies, ps)) => construct_slice::plate::arrange(&bodies, &settings, &ps).map(|p| p.mesh),
                    None => Ok(match orient.then(|| construct_mesh::best_orientation(&mesh, 45.0)).flatten() {
                        Some(o) => construct_mesh::rotated(&mesh, &o),
                        None => mesh,
                    }),
                };
                let r = mesh.and_then(|m| construct_slice::slice(&m, &settings)).map(|sl| {
                    let (g, st) = construct_slice::gcode(&sl);
                    let said: Vec<String> = sl.left_out_text().into_iter().chain(sl.inside_text).collect();
                    (g, st, (!said.is_empty()).then(|| said.join("; ")))
                });
                let _ = tx.send(r);
            });
            self.slicing = Some(rx);
        }
    }

    /// Cutter library, starting speeds and feeds, and the post-processor.
    fn cam_library_ui(&mut self, ui: &mut egui::Ui) {
        use construct_slice::tools::{Post, WORK_MATERIALS, speeds_feeds};
        let lib = &mut self.camlib;
        let mut picked = None;
        ui.horizontal(|ui| {
            ui.label("Cutter");
            egui::ComboBox::from_id_salt("cam_tool")
                .width(190.0)
                .selected_text(lib.selected.and_then(|i| lib.tools.get(i)).map(|t| t.name.as_str()).unwrap_or("Custom"))
                .show_ui(ui, |ui| {
                    for (i, t) in lib.tools.iter().enumerate() {
                        if ui.selectable_label(lib.selected == Some(i), &t.name).on_hover_text(format!("T{} · {} · Ø{} mm · {} flutes · {} mm flutes", t.number, t.kind.label(), t.diameter, t.flutes, t.flute_length)).clicked() {
                            picked = Some(i);
                        }
                    }
                });
        });
        if let Some(i) = picked {
            lib.selected = Some(i);
            self.mill_settings.tool = lib.tools[i].cam_tool();
        }
        ui.horizontal(|ui| {
            ui.label("Material");
            egui::ComboBox::from_id_salt("cam_work").width(150.0).selected_text(WORK_MATERIALS[lib.material].0).show_ui(ui, |ui| {
                for (i, m) in WORK_MATERIALS.iter().enumerate() {
                    ui.selectable_value(&mut lib.material, i, m.0);
                }
            });
            ui.label("max rpm");
            ui.add(egui::DragValue::new(&mut lib.max_rpm).range(1000.0..=60000.0).speed(100.0));
        });
        let tool = lib.selected.and_then(|i| lib.tools.get(i)).cloned();
        ui.horizontal(|ui| {
            if ui.add_enabled(tool.is_some(), egui::Button::new("Set speeds & feeds")).on_hover_text("Starting values for the cutter and material; adjust for your machine").clicked()
                && let Some(t) = &tool
                && let Some(sf) = speeds_feeds(t, WORK_MATERIALS[lib.material].0, lib.max_rpm)
            {
                let m = &mut self.mill_settings;
                m.spindle_rpm = sf.rpm;
                m.feed = sf.feed;
                m.plunge_feed = sf.plunge;
                m.stepdown = sf.stepdown;
                if sf.stepover > 0.0 {
                    m.stepover = sf.stepover;
                }
                lib.note = format!("{:.0} rpm{}, {:.0} mm/min, {} mm deep", sf.rpm, if sf.rpm_limited { " (spindle limit)" } else { "" }, sf.feed, sf.stepdown);
            }
            ui.label("Post");
            egui::ComboBox::from_id_salt("cam_post").selected_text(lib.post.label()).show_ui(ui, |ui| {
                for p in Post::ALL {
                    ui.selectable_value(&mut lib.post, p, p.label());
                }
            });
        });
        if !lib.note.is_empty() {
            ui.label(RichText::new(&lib.note).small().weak());
        }
        let mut save_err = None;
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut lib.new_name).hint_text("name").desired_width(120.0));
            if ui.add_enabled(!lib.new_name.trim().is_empty(), egui::Button::new("Save cutter")).on_hover_text("Add the current tool settings to the library").clicked() {
                let t = &self.mill_settings.tool;
                let name = lib.new_name.trim().to_string();
                let number = lib.tools.iter().map(|t| t.number).max().unwrap_or(0) + 1;
                let entry = construct_slice::tools::LibTool { name: name.clone(), kind: construct_slice::tools::CutterKind::FlatEnd, diameter: t.diameter, flutes: t.flutes, flute_length: t.flute_length, stickout: t.flute_length + t.diameter * 2.0, carbide: true, number };
                match lib.tools.iter().position(|x| x.name == name) {
                    Some(i) => {
                        lib.tools[i] = construct_slice::tools::LibTool { number: lib.tools[i].number, ..entry };
                        lib.selected = Some(i);
                    }
                    None => {
                        lib.tools.push(entry);
                        lib.selected = Some(lib.tools.len() - 1);
                    }
                }
                lib.new_name.clear();
                save_err = lib.save().err();
            }
        });
        if let Some(e) = save_err {
            self.error(format!("Could not save the tool library: {e}"));
        }
    }

    fn save_setup_sheet(&mut self, s: &Scene) {
        let tp = match construct_slice::cam::plan(&construct_io::print_mesh(s), &self.mill_settings) {
            Ok(tp) => tp,
            Err(e) => return self.error(e),
        };
        let (_, st) = construct_slice::cam::mill_gcode(&tp);
        // only what still holds: the cutter as the library has it, the simulation of this very job
        let cutter = self.camlib.selected.and_then(|i| self.camlib.tools.get(i)).filter(|t| t.cam_tool() == self.mill_settings.tool);
        let simulation = self.simulated.as_ref().filter(|(m, rev, _)| *m == self.mill_settings && *rev == self.scene_rev).and_then(|x| x.2.as_ref());
        let job = construct_slice::sheet::Job { design: &self.doc.meta.name, cutter: cutter.map(|t| (t.number, t.name.as_str())), post: self.camlib.post.label(), simulation };
        let page = construct_slice::sheet::setup_sheet(&tp, &st, &job);
        // a scripted run saves beside its picture instead of opening a window
        let path = match &self.shot {
            Some(p) => Some(p.path.with_extension("html")),
            None => rfd::FileDialog::new().add_filter("Web page", &["html"]).set_file_name(format!("{} - setup sheet.html", self.doc.meta.name)).save_file(),
        };
        if let Some(p) = path {
            match std::fs::write(&p, page) {
                Ok(()) => self.info(format!("Saved {}", p.display())),
                Err(e) => self.error(format!("{}: {e}", p.display())),
            }
        }
        self.cam_rev += 1;
        self.cam_preview = Some(tp);
    }

    fn mill_ui(&mut self, ui: &mut egui::Ui, s: &Scene) {
        ui.strong("Tool, material and post");
        self.cam_library_ui(ui);
        let m = &mut self.mill_settings;
        ui.add(egui::Slider::new(&mut m.tool.diameter, 0.5..=25.0).text("tool Ø mm"));
        ui.add(egui::Slider::new(&mut m.tool.flute_length, 2.0..=80.0).text("flute length mm"));
        let mut so = m.stepover * 100.0;
        if ui.add(egui::Slider::new(&mut so, 5.0..=100.0).text("stepover % of Ø")).changed() {
            m.stepover = so / 100.0;
        }
        ui.add(egui::Slider::new(&mut m.stepdown, 0.1..=10.0).text("stepdown mm"));
        ui.add(egui::Slider::new(&mut m.allowance, 0.0..=2.0).text("roughing allowance mm"));
        ui.checkbox(&mut m.finish, "finishing pass on walls");
        ui.add(egui::Slider::new(&mut m.stock_margin, 0.0..=30.0).text("stock margin mm"));
        ui.add(egui::Slider::new(&mut m.stock_top, 0.0..=10.0).text("stock above part mm"));
        ui.add(egui::Slider::new(&mut m.drill_max_diameter, 0.0..=25.0).text("drill holes up to Ø mm"));
        ui.add(egui::Slider::new(&mut m.spindle_rpm, 1000.0..=30000.0).text("spindle rpm"));
        ui.add(egui::Slider::new(&mut m.feed, 50.0..=5000.0).text("feed mm/min"));
        ui.add(egui::Slider::new(&mut m.plunge_feed, 20.0..=2000.0).text("plunge mm/min"));
        ui.horizontal(|ui| {
            if ui.button("Preview toolpaths").clicked() {
                match construct_slice::cam::plan(&construct_io::print_mesh(s), &self.mill_settings) {
                    Ok(tp) => {
                        let (_, st) = construct_slice::cam::mill_gcode(&tp);
                        self.info(format!("{} passes, {} holes, about {:.1} min", tp.passes.len(), tp.holes.len(), st.time_min));
                        self.cam_rev += 1;
                        self.cam_preview = Some(tp);
                    }
                    Err(e) => self.error(e),
                }
            }
            let b = ui.add_enabled(self.sim_rx.is_none(), egui::Button::new("Simulate stock")).on_hover_text("cut the stock along the toolpath and look for gouges and material left");
            sim::mark(ui, "cam-sim", &b);
            if b.clicked() {
                let mesh = construct_io::print_mesh(s);
                let ms = self.mill_settings.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let r = construct_slice::cam::plan(&mesh, &ms).and_then(|tp| construct_slice::cam::simulate(&mesh, &tp, (ms.tool.diameter / 30.0).max(0.05), 2.0 * ms.cell));
                    let _ = tx.send(r);
                });
                self.sim_rx = Some(rx);
                self.simulated = Some((self.mill_settings.clone(), self.scene_rev, None));
            }
            if self.cam_preview.is_some() && ui.button("Hide").clicked() {
                self.cam_rev += 1;
                self.cam_preview = None;
            }
            if ui.button("Save G-code…").clicked() {
                let mesh = construct_io::print_mesh(s);
                match construct_slice::cam::plan(&mesh, &self.mill_settings) {
                    Ok(tp) => {
                        let (g, st) = construct_slice::cam::mill_gcode(&tp);
                        let number = self.camlib.selected.and_then(|i| self.camlib.tools.get(i)).map(|t| t.number).unwrap_or(1);
                        let g = construct_slice::tools::post_process(&g, self.camlib.post, number);
                        // the program as it will be written, followed as the machine would
                        let bad = construct_slice::cam::check(&mesh, &tp, &g).map_or_else(Some, |sim| sim.fault());
                        if let Some(why) = bad {
                            self.error(format!("Not saved, as it must not be run: {why}"));
                        } else if let Some(p) = rfd::FileDialog::new().add_filter("G-code", &["nc", "gcode", "tap"]).set_file_name(format!("{}.nc", self.doc.meta.name)).save_file() {
                            match std::fs::write(&p, g) {
                                Ok(()) => self.info(format!("cutting {:.0} mm, about {:.1} min: {}", st.cutting_length, st.time_min, p.display())),
                                Err(e) => self.error(format!("{}: {e}", p.display())),
                            }
                        }
                        self.cam_rev += 1;
                        self.cam_preview = Some(tp);
                    }
                    Err(e) => self.error(e),
                }
            }
        });
        let b = ui.button("Setup sheet…").on_hover_text("a page for the machine: the stock, where zero is, the cutter, and each step with its time");
        sim::mark(ui, "cam-sheet", &b);
        self.take_marks(ui);
        if b.clicked() {
            self.save_setup_sheet(s);
        }
        if let Some(rx) = &self.sim_rx {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("simulating…");
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            if let Ok(r) = rx.try_recv() {
                self.sim_rx = None;
                match r {
                    Ok(sim) => {
                        let msg = format!(
                            "{:.0} mm³ removed; {}; up to {:.3} mm left on the part (mean {:.3}); of what this cutter can reach {:.0} mm³ left, up to {:.3} mm",
                            sim.removed_volume,
                            if sim.gouged_cells == 0 { "no gouges".to_string() } else { format!("GOUGES in {} cells, up to {:.3} mm", sim.gouged_cells, sim.max_gouge) },
                            sim.max_rest,
                            sim.mean_rest,
                            sim.uncut_volume,
                            sim.max_uncut
                        );
                        if sim.gouged_cells == 0 {
                            self.info(msg);
                        } else {
                            self.error(msg);
                        }
                        if let Some(x) = &mut self.simulated {
                            x.2 = Some(sim);
                        }
                    }
                    Err(e) => self.error(e),
                }
            }
        }
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(&mut self.cut_kerf).range(0.0..=5.0).speed(0.01).prefix("kerf ").suffix(" mm"));
            if ui.button("Profile cut G-code (laser/waterjet)…").clicked() {
                let c = construct_slice::cam::CutSettings { kerf: self.cut_kerf, ..Default::default() };
                let mesh = construct_io::print_mesh(s);
                let job = construct_slice::cam::profile_cut(&mesh, &c).and_then(|j| construct_slice::check::cut(&mesh, &c, &j.1).map(|_| j).map_err(|e| format!("not written: {e}")));
                match job {
                    Ok((loops, g, len)) => {
                        let small = construct_slice::cam::cut_left_out(&mesh, &c, &loops);
                        if let Some((at, size)) = small.first() {
                            self.error(format!("not cut: {} too small for this cut; the first is {size:.2} mm large at x {:.2}, y {:.2}", if small.len() == 1 { "1 place".into() } else { format!("{} places", small.len()) }, at.x, at.y));
                        }
                        if let Some(p) = rfd::FileDialog::new().add_filter("G-code", &["nc", "gcode"]).set_file_name(format!("{}-cut.nc", self.doc.meta.name)).save_file() {
                            match std::fs::write(&p, g) {
                                Ok(()) => self.info(format!("{} contours, {len:.0} mm of cut: {}", loops.len(), p.display())),
                                Err(e) => self.error(format!("{}: {e}", p.display())),
                            }
                        }
                    }
                    Err(e) => self.error(e),
                }
            }
        });
        ui.label(RichText::new("Check toolpaths in a simulator before cutting: no machine has run them yet.").weak().small());
    }

    fn save_gcode(&mut self, g: String, st: construct_slice::Stats) {
        {
            {
                {
                    if let Some(p) = rfd::FileDialog::new().add_filter("G-code", &["gcode"]).set_file_name(format!("{}.gcode", self.doc.meta.name)).save_file() {
                        match std::fs::write(&p, g) {
                            Ok(()) => self.info(format!(
                                "{} layers, {:.2} m filament ({:.1} cm³), about {:.0} min: {}",
                                st.layers, st.filament_length / 1000.0, st.volume / 1000.0, st.time / 60.0, p.display()
                            )),
                            Err(e) => self.error(format!("{}: {e}", p.display())),
                        }
                    }
                }
            }
        }
    }

    fn params_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_params;
        let s = self.scene.clone();
        let mut cmds: Vec<Command> = vec![];
        let mut marks = vec![];
        egui::Window::new("Parameters").open(&mut open).default_width(520.0).show(ctx, |ui| {
            // configurations: named parameter values and suppression
            ui.horizontal(|ui| {
                ui.label("Configuration");
                let cur = self.doc.active_configuration.clone().unwrap_or_else(|| "(none)".into());
                egui::ComboBox::from_id_salt("config-pick").selected_text(cur).show_ui(ui, |ui| {
                    for c in &self.doc.configurations {
                        if ui.selectable_label(self.doc.active_configuration.as_deref() == Some(c.name.as_str()), &c.name).clicked() {
                            cmds.push(Command::ApplyConfiguration { name: c.name.clone() });
                        }
                    }
                });
                let id = egui::Id::unique("construct-config-name");
                let mut name = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
                ui.add(egui::TextEdit::singleline(&mut name).hint_text("name").desired_width(110.0));
                if ui.add_enabled(!name.trim().is_empty(), egui::Button::new("Capture")).on_hover_text("save the current parameters, suppressed features, materials and appearances under this name").clicked() {
                    cmds.push(Command::CaptureConfiguration { name: name.trim().to_string() });
                    name.clear();
                }
                ui.data_mut(|d| d.insert_temp(id, name));
                if let Some(a) = self.doc.active_configuration.clone()
                    && ui.small_button("Delete").on_hover_text(format!("delete configuration {a}")).clicked()
                {
                    let rest: Vec<_> = self.doc.configurations.iter().filter(|c| c.name != a).cloned().collect();
                    cmds.push(Command::SetConfigurations { configurations: rest });
                }
                if ui.button("Table…").on_hover_text("all configurations side by side").clicked() {
                    self.configs.open = true;
                }
            });
            ui.separator();
            egui::Grid::new("params").striped(true).num_columns(4).show(ui, |ui| {
                ui.strong("Name");
                ui.strong("Expression");
                ui.strong("Value");
                ui.strong("Comment");
                ui.end_row();
                for p in self.doc.params.params.clone() {
                    ui.label(&p.name);
                    let id = egui::Id::unique(("construct-param-expr", &p.name));
                    let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| p.expr.clone());
                    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(140.0));
                    if r.changed() {
                        ui.data_mut(|d| d.insert_temp(id, text.clone()));
                    }
                    if r.lost_focus() {
                        ui.data_mut(|d| d.remove::<String>(id));
                        if text != p.expr {
                            cmds.push(Command::SetParam { name: p.name.clone(), expr: text, comment: p.comment.clone() });
                        }
                    }
                    match s.as_ref().and_then(|s| s.params.values.get(&p.name)) {
                        Some(Ok(q)) => ui.label(q.display(self.doc.units)),
                        Some(Err(e)) => ui.colored_label(Color32::from_rgb(255, 110, 90), e.to_string()),
                        None => ui.label("…"),
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&p.comment).weak());
                        if ui.small_button("x").on_hover_text("remove").clicked() {
                            cmds.push(Command::RemoveParam { name: p.name.clone() });
                        }
                    });
                    ui.end_row();
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                marks.push(("param-name".into(), ui.add(egui::TextEdit::singleline(&mut self.new_param.0).hint_text("name").desired_width(90.0)).rect));
                marks.push(("param-expr".into(), ui.add(egui::TextEdit::singleline(&mut self.new_param.1).hint_text("expression, e.g. 20 mm").desired_width(160.0)).rect));
                let add = ui.button("Add");
                marks.push(("param-add".into(), add.rect));
                if add.clicked() && !self.new_param.0.is_empty() {
                    cmds.push(Command::SetParam { name: self.new_param.0.trim().into(), expr: self.new_param.1.trim().into(), comment: String::new() });
                    self.new_param = (String::new(), String::new());
                }
            });
            ui.label(RichText::new("Use parameter names in any dimension or feature field, e.g. `width / 2 + 3 mm`.").weak().small());
        });
        self.mark_handles(marks);
        self.show_params = open;
        for c in cmds {
            self.apply(c);
        }
    }

    /// The Home page: recent designs as cards with a picture of each; double-click opens,
    /// right-click for more.
    fn home_page(&mut self, ui: &mut egui::Ui) {
        let mut open: Option<PathBuf> = None;
        let mut act: Option<(PathBuf, &'static str)> = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Home").size(24.0).strong());
            ui.add_space(16.0);
            if ui.button("New design").clicked() {
                self.guard(|a| {
                    a.reset_doc(a.ui_cfg.new_design(), None);
                    a.home = false;
                });
            }
            if ui.button("Open…").clicked() {
                self.guard(|a| {
                    if let Some(p) = rfd::FileDialog::new().add_filter("Construct document", &["construct"]).pick_file() {
                        a.open_path(p);
                    }
                });
            }
            if ui.button("Back to the design").on_hover_text(format!("{}", self.doc.meta.name)).clicked() {
                self.home = false;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.home_ui.search).hint_text("Search designs").desired_width(220.0));
            });
        });
        ui.add_space(10.0);
        self.left_ui(ui);
        let q = self.home_ui.search.trim().to_lowercase();
        let items: Vec<crate::home::Recent> = self
            .home_ui
            .recent
            .items
            .iter()
            .filter(|r| q.is_empty() || r.name.to_lowercase().contains(&q) || r.path.to_string_lossy().to_lowercase().contains(&q))
            .cloned()
            .collect();
        ui.label(RichText::new(format!("Recent designs ({})", items.len())).size(15.0).color(Color32::from_rgb(190, 196, 208)));
        ui.add_space(6.0);
        self.home_ui.cards.clear();
        if self.home_ui.recent.items.is_empty() {
            ui.add_space(30.0);
            ui.label(RichText::new("No recent designs yet. Designs you open or save appear here.").weak());
            return;
        }
        let ctx = ui.ctx().clone();
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(14.0, 14.0);
                for r in &items {
                    let exists = r.path.is_file();
                    let tex = if exists { self.home_ui.thumb(&ctx, &r.path) } else { None };
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(HOME_CARD.x, HOME_CARD.y), egui::Sense::click());
                    self.home_ui.cards.push((r.path.clone(), rect));
                    let selected = self.home_ui.selected.as_deref() == Some(r.path.as_path());
                    paint_home_card(ui, rect, r, tex.as_ref(), exists, resp.hovered(), selected, self.home_ui.busy(&r.path));
                    let resp = resp.on_hover_text(r.path.display().to_string());
                    if resp.clicked() {
                        self.home_ui.selected = Some(r.path.clone());
                    }
                    if resp.double_clicked() {
                        if exists {
                            open = Some(r.path.clone());
                        } else {
                            self.error(format!("{} no longer exists", r.path.display()));
                        }
                    }
                    resp.context_menu(|ui| {
                        self.home_ui.selected = Some(r.path.clone());
                        let items: [(&'static str, &str, bool); 6] = [
                            ("open", "Open", exists),
                            ("reveal", "Open containing folder", exists),
                            ("copy", "Copy path", true),
                            ("dup", "Duplicate", exists),
                            ("rename", "Rename…", exists),
                            ("remove", "Remove from list", true),
                        ];
                        for (k, l, on) in items {
                            let b = ui.add_enabled(on, egui::Button::new(l));
                            self.home_ui.menu_items.insert(k, b.rect);
                            if b.clicked() {
                                act = Some((r.path.clone(), k));
                                ui.close();
                            }
                        }
                    });
                }
            });
        });
        if let Some(p) = open {
            self.guard(move |a| a.open_path(p));
        }
        if let Some((p, k)) = act {
            match k {
                "open" => self.guard(move |a| a.open_path(p)),
                "reveal" => {
                    if let Err(e) = crate::home::reveal(&p) {
                        self.error(format!("Could not show the folder: {e}"));
                    }
                }
                "copy" => {
                    ctx.copy_text(p.display().to_string());
                    self.info(format!("Copied {}", p.display()));
                }
                "dup" => match crate::home::duplicate(&p) {
                    Ok(to) => {
                        let name = self.home_ui.recent.items.iter().find(|r| r.path == p).map(|r| r.name.clone()).unwrap_or_default();
                        self.home_ui.used(&to, &name);
                        self.info(format!("Duplicated to {}", to.display()));
                    }
                    Err(e) => self.error(format!("Could not duplicate: {e}")),
                },
                "rename" => {
                    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    self.home_ui.renaming = Some((p, stem, None));
                }
                "remove" => {
                    self.home_ui.recent.remove(&p);
                    self.home_ui.save();
                    // its cached picture goes too (only the cache: the design is untouched)
                    if let Some(d) = &self.home_ui.dir {
                        let _ = std::fs::remove_file(crate::home::thumb_path(d, &p));
                    }
                    self.home_ui.thumbs.remove(&p);
                    self.info(format!("Removed {} from the list (the file is untouched)", p.display()));
                }
                _ => {}
            }
        }
    }

    /// The Home page's rename window.
    fn home_windows(&mut self, ctx: &egui::Context) {
        let Some((p, mut name, mut err)) = self.home_ui.renaming.take() else { return };
        let mut keep = true;
        let mut go = false;
        egui::Window::new("Rename design file").collapsible(false).resizable(false).show(ctx, |ui| {
            ui.label(RichText::new(p.display().to_string()).small().weak());
            let r = ui.text_edit_singleline(&mut name);
            r.request_focus();
            if let Some(e) = &err {
                ui.colored_label(Color32::from_rgb(255, 110, 100), e);
            }
            ui.horizontal(|ui| {
                go |= ui.button("Rename").clicked();
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
            go |= ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                keep = false;
            }
        });
        if go {
            match crate::home::rename(&p, &name) {
                Ok(to) => {
                    self.home_ui.renamed(&p, &to);
                    if self.path.as_deref().is_some_and(|cur| cur == p) {
                        self.path = Some(to.clone());
                    }
                    self.info(format!("Renamed to {}", to.display()));
                    keep = false;
                }
                Err(e) => err = Some(e),
            }
        }
        if keep {
            self.home_ui.renaming = Some((p, name, err));
        }
    }

    /// The command search box: type to find any command in any workspace; arrows move,
    /// Enter runs, Escape or a click outside closes.
    fn command_search(&mut self, ctx: &egui::Context) {
        let Some((mut query, mut sel)) = self.cmd_search.take() else { return };
        let space = self.ui_cfg.space;
        let results = crate::workspace::search(&query, space, 12);
        let (down, up, enter, esc) = ctx.input_mut(|i| {
            use egui::{Key, Modifiers};
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if down {
            sel += 1;
        }
        if up {
            sel = sel.saturating_sub(1);
        }
        sel = sel.min(results.len().saturating_sub(1));
        let mut keep = !esc;
        let mut run: Option<crate::workspace::Found> = None;
        let screen = ctx.content_rect();
        let area = egui::Area::new(egui::Id::unique("command_search"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(screen.center().x - 230.0, screen.top() + 140.0))
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                    ui.set_width(460.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut query).hint_text("Search commands (Enter runs, Esc closes)").desired_width(f32::INFINITY));
                    r.request_focus();
                    if r.changed() {
                        sel = 0;
                    }
                    ui.add_space(4.0);
                    if results.is_empty() {
                        ui.label(RichText::new("No command matches").weak());
                    }
                    self.search_rows.clear();
                    for (i, f) in results.iter().enumerate() {
                        let Some(t) = crate::workspace::tool(f.key) else { continue };
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
                        self.search_rows.push(rect);
                        let p = ui.painter();
                        if i == sel || resp.hovered() {
                            p.rect_filled(rect, 4.0, if i == sel { Color32::from_rgb(0, 92, 160) } else { Color32::from_rgb(56, 62, 74) });
                        }
                        crate::icons::paint(p, egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 3.0), egui::vec2(22.0, 22.0)), f.key);
                        p.text(rect.min + egui::vec2(36.0, 14.0), egui::Align2::LEFT_CENTER, t.label, egui::FontId::proportional(13.5), Color32::from_rgb(232, 236, 244));
                        let hint = if f.space == space { f.group.to_string() } else { format!("{} › {}", f.space.label(), f.group) };
                        p.text(rect.right_center() - egui::vec2(8.0, 0.0), egui::Align2::RIGHT_CENTER, hint, egui::FontId::proportional(11.0), Color32::from_rgb(150, 158, 172));
                        if resp.on_hover_text(t.tip).clicked() {
                            run = Some(*f);
                        }
                    }
                });
            });
        let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p)));
        if outside {
            keep = false;
        }
        if enter {
            run = results.get(sel).copied();
        }
        if let Some(f) = run {
            keep = false;
            if f.space != self.ui_cfg.space {
                self.ui_cfg.space = f.space;
                self.info(format!("{} workspace", f.space.label()));
            }
            if (self.sketch.is_none() && self.dialog.is_none()) || self.always_enabled(f.key) {
                self.run_tool(f.key);
            } else {
                self.error("Finish or cancel the current command first".to_string());
            }
        }
        if keep {
            self.cmd_search = Some((query, sel));
        }
    }

    /// Sets the shown rollback position without recording it (marker drag and playback
    /// preview it live; the final position is applied once, as one undo step).
    fn preview_rollback(&mut self, at: Option<usize>) {
        if self.tl.preview != at {
            self.tl.preview = at;
            self.want += 1;
        }
    }

    /// Applies a rollback position (marker index 0..=n; n is the end).
    fn roll_to(&mut self, at: usize) {
        let n = self.doc.features.len();
        let cur = self.doc.rollback.unwrap_or(n);
        self.tl.preview = None;
        self.want += 1;
        if at.min(n) != cur {
            self.apply(Command::SetRollback { at: (at < n).then_some(at) });
        }
    }

    /// Fusion-style timeline along the bottom: playback controls, then every feature as a
    /// small icon of the tool that made it, and the rollback marker, which drags like a
    /// slider. Drag a feature to reorder it; double-click to edit; right-click for more.
    fn timeline(&mut self, ui: &mut egui::Ui) {
        let status = self.scene.as_ref().map(|s| s.status.clone()).unwrap_or_default();
        let n = self.doc.features.len();
        let active = self.doc.rollback.unwrap_or(n);
        // playback: one step every 0.35 s, shown as a preview, applied when it stops
        if let Some(next) = self.tl.playing {
            let now = ui.input(|i| i.time);
            if now >= next {
                let cur = self.tl.preview.unwrap_or(active);
                if cur >= n {
                    self.tl.playing = None;
                    self.roll_to(n);
                } else {
                    self.preview_rollback(Some(cur + 1));
                    self.tl.playing = Some(now + 0.35);
                }
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        let shown = self.tl.preview.unwrap_or(active).min(n);
        // in a component, its own part of the history
        let of = self.working_in().map(|c| c.name.clone());
        let own: Vec<usize> = (0..n).filter(|i| of.as_ref().is_none_or(|c| self.doc.is_part_of(self.doc.features[*i].id, c))).collect();
        // the gap before the `k`th of those on show, in the whole history
        let gap = |k: usize| own.get(k).copied().unwrap_or(n);
        let before = |i: usize| own.partition_point(|x| *x < i);
        let mut action: Option<(FeatureId, &'static str)> = None;
        let mut tl_items: Vec<(String, egui::Rect)> = Vec::new();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if self.doc.direct {
                ui.label(RichText::new("Without history").strong()).on_hover_text("What is done to bodies goes into the base feature and is not kept as steps.");
                ui.add_space(4.0);
                let r = ui.button("Keep history").on_hover_text("From now on every step is kept in the timeline again");
                tl_items.push(("tl-history".into(), r.rect));
                if r.clicked() {
                    self.set_direct(false);
                }
                ui.add_space(8.0);
            }
            let playing = self.tl.playing.is_some();
            self.tl.buttons.clear();
            for (k, tip) in [
                (TlButton::Start, "Go to start"),
                (TlButton::Back, "Step back one feature"),
                (if playing { TlButton::Pause } else { TlButton::Play }, if playing { "Stop playback" } else { "Play the history forward" }),
                (TlButton::Forward, "Step forward one feature"),
                (TlButton::End, "Go to end"),
            ] {
                let br = timeline_button(ui, k);
                self.tl.buttons.push(br.rect);
                if br.on_hover_text(tip).clicked() {
                    let cur = self.tl.preview.unwrap_or(active);
                    match k {
                        TlButton::Start => self.roll_to(0),
                        TlButton::Back => self.roll_to(gap(before(cur).saturating_sub(1)).min(cur)),
                        TlButton::Forward => self.roll_to(if before(cur) + 1 >= own.len() { n } else { gap(before(cur) + 1) }),
                        TlButton::End => self.roll_to(n),
                        TlButton::Play => {
                            // from the end, play from the start
                            if cur >= n {
                                self.preview_rollback(Some(0));
                            }
                            self.tl.playing = Some(ui.input(|i| i.time) + 0.35);
                        }
                        TlButton::Pause => {
                            self.tl.playing = None;
                            self.roll_to(cur);
                        }
                    }
                    if !matches!(k, TlButton::Play | TlButton::Pause) {
                        self.tl.playing = None;
                    }
                }
            }
            let (sep, _) = ui.allocate_exact_size(egui::vec2(9.0, TL_CELL), egui::Sense::hover());
            ui.painter().rect_filled(egui::Rect::from_center_size(sep.center(), egui::vec2(1.0, TL_CELL - 6.0)), 0.0, Color32::from_rgb(70, 74, 84));
            egui::ScrollArea::horizontal().id_salt("timeline_track").show(ui, |ui| {
                let left = ui.cursor().min.x + 2.0;
                let width = own.len() as f32 * TL_PITCH + TL_MARKER + 8.0;
                let (track, _) = ui.allocate_exact_size(egui::vec2(width, TL_CELL + 6.0), egui::Sense::hover());
                let top = track.min.y + 3.0;
                let pointer = ui.input(|i| i.pointer.interact_pos());
                let skip = may_skip(ui);
                self.tl.cells.clear();
                self.tl.left = left;
                let marker = before(shown);
                for (k, i) in own.iter().copied().enumerate() {
                    let x = tl_cell_x(left, k, marker);
                    let rect = egui::Rect::from_min_size(egui::pos2(x, top), egui::vec2(TL_CELL, TL_CELL));
                    self.tl.cells.push(rect);
                    // those far out of sight cost as much as those in it
                    if skip && !ui.is_rect_visible(rect.expand(3.0 * TL_CELL)) && self.tl.moving.is_none_or(|m| m.0 != self.doc.features[i].id) {
                        continue;
                    }
                    let f = &self.doc.features[i].clone();
                    let r = ui.interact(rect, ui.scope_id().with(("tl", f.id)), egui::Sense::click_and_drag());
                    let st = status.get(&f.id);
                    let state = if st.is_some_and(|s| !s.ok()) {
                        CellState::Error
                    } else if st.is_some_and(|s| !s.warnings.is_empty()) {
                        CellState::Warning
                    } else {
                        CellState::Ok
                    };
                    let selected = self.sel.contains(&Sel::Feature(f.id));
                    let dragging = self.tl.moving.is_some_and(|(id, _)| id == f.id);
                    let out = self.scene.as_ref().and_then(|s| s.ruled.out.get(&f.id));
                    paint_timeline_cell(ui.painter(), rect, feature_icon(&f.kind), selected, r.hovered() || dragging, i >= shown, f.suppressed || out.is_some(), state);
                    let mut tip = format!("{}  ({})", f.name, f.kind.type_name());
                    if f.suppressed {
                        tip.push_str("\nsuppressed");
                    }
                    if let Some(rule) = out {
                        tip.push_str(&format!("\nleft out by {rule} (see Configurations)"));
                    }
                    if let Some(s) = st {
                        for e in &s.errors {
                            tip.push_str(&format!("\nerror: {e}"));
                        }
                        for w in &s.warnings {
                            tip.push_str(&format!("\nwarning: {w}"));
                        }
                        for n in &s.notes {
                            tip.push_str(&format!("\n{n}"));
                        }
                    }
                    tip.push_str("\ndouble-click to edit · drag to reorder · right-click for more");
                    let r = r.on_hover_text(tip);
                    if r.clicked() {
                        if ui.input(|i| i.modifiers.command || i.modifiers.shift) {
                            if let Some(k) = self.sel.iter().position(|s| *s == Sel::Feature(f.id)) {
                                self.sel.remove(k);
                            } else {
                                self.sel.push(Sel::Feature(f.id));
                            }
                        } else {
                            self.sel = vec![Sel::Feature(f.id)];
                        }
                    }
                    if r.double_clicked() {
                        action = Some((f.id, "edit"));
                    }
                    if r.dragged()
                        && let Some(p) = pointer
                    {
                        self.tl.moving = Some((f.id, tl_slot(left, p.x, own.len(), marker)));
                    }
                    if r.drag_stopped()
                        && let Some((id, slot)) = self.tl.moving.take()
                        && let Some(to) = tl_move_target(i, if slot == before(i) + 1 { i + 1 } else if slot == own.len() { own.last().map_or(n, |l| l + 1) } else { gap(slot) })
                    {
                        self.apply(Command::MoveFeature { id, to });
                    }
                    r.context_menu(|ui| {
                        let items: [(&'static str, &str); 7] = [
                            ("edit", "Edit Feature"),
                            ("rename", "Rename"),
                            (if f.suppressed { "unsuppress" } else { "suppress" }, if f.suppressed { "Unsuppress Feature" } else { "Suppress Feature" }),
                            ("rollto", "Roll History Marker Here"),
                            ("rollbefore", "Roll History Marker Before This"),
                            ("delete", "Delete"),
                            ("delete_all", "Delete With Dependents"),
                        ];
                        let play = matches!(f.kind, FeatureKind::Joint { .. }).then_some(("play", "Play Motion"));
                        for (k, l) in play.into_iter().chain(items) {
                            let r = ui.button(l);
                            tl_items.push((format!("tl-{k}"), r.rect));
                            if r.clicked() {
                                action = Some((f.id, k));
                                ui.close();
                            }
                        }
                    });
                }
                // the insertion line while reordering
                if let Some((_, slot)) = self.tl.moving {
                    let x = tl_cell_x(left, slot, marker) - 1.0;
                    ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(x - 1.5, top - 2.0), egui::vec2(3.0, TL_CELL + 4.0)), 1.0, Color32::from_rgb(80, 170, 255));
                }
                // the rollback marker: drag it like a slider
                let mx = left + marker as f32 * TL_PITCH;
                let mrect = egui::Rect::from_min_size(egui::pos2(mx, top - 2.0), egui::vec2(TL_MARKER, TL_CELL + 4.0));
                self.tl.marker = Some(mrect);
                let mr = ui.interact(mrect.expand2(egui::vec2(3.0, 0.0)), ui.scope_id().with("tl_marker"), egui::Sense::drag());
                paint_timeline_marker(ui.painter(), mrect, mr.hovered() || mr.dragged());
                let mr = mr.on_hover_cursor(egui::CursorIcon::ResizeHorizontal).on_hover_text("History marker: drag to roll the design back or forward");
                if mr.dragged()
                    && let Some(p) = pointer
                {
                    self.tl.playing = None;
                    let at = gap(tl_marker_index(left, p.x, own.len()));
                    self.preview_rollback(Some(at));
                }
                if mr.drag_stopped() {
                    let at = self.tl.preview.unwrap_or(active);
                    self.roll_to(at);
                }
            });
        });
        self.mark_handles(tl_items);
        if let Some((id, a)) = action {
            match a {
                "edit" => self.edit_feature(id),
                "play" => self.play_joint(id),
                "rename" => self.renaming = self.doc.feature(id).map(|f| (id, f.name.clone())),
                "suppress" => {
                    self.apply(Command::SuppressFeature { id, suppressed: true });
                }
                "unsuppress" => {
                    self.apply(Command::SuppressFeature { id, suppressed: false });
                }
                "rollto" => {
                    let i = self.doc.index_of(id).unwrap_or(0);
                    self.roll_to(i + 1);
                }
                "rollbefore" => {
                    let i = self.doc.index_of(id).unwrap_or(0);
                    self.roll_to(i);
                }
                "delete" => {
                    self.apply(Command::DeleteFeatures { ids: vec![id], cascade: false });
                }
                "delete_all" => {
                    self.apply(Command::DeleteFeatures { ids: vec![id], cascade: true });
                }
                _ => {}
            }
        }
    }

    /// Fusion-style command bar: the workspace switcher on the left, then each dropdown group
    /// with its pinned tools above its name. Wraps instead of running off the window.
    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let space = self.ui_cfg.space;
        let enabled = self.sketch.is_none() && self.dialog.is_none();
        let mut picked: Option<&'static str> = None;
        let mut save = false;
        ui.horizontal(|ui| {
            self.workspace_switcher(ui);
            ui.add_space(4.0);
            let (sep, _) = ui.allocate_exact_size(egui::vec2(1.0, 52.0), egui::Sense::hover());
            ui.painter().rect_filled(sep, 0.0, Color32::from_rgb(56, 60, 70));
            ui.add_space(4.0);
            if self.form_open() {
                ui.horizontal_wrapped(|ui| self.form_bar(ui));
                return;
            }
            ui.horizontal_wrapped(|ui| {
                for (gname, tools) in crate::workspace::groups(space) {
                    let bar: Vec<&'static str> = tools.iter().copied().filter(|k| self.ui_cfg.on_bar(space, k)).collect();
                    // a group that does not fit in what is left of the row starts the next one;
                    // its width is the last frame's, or at least its title's
                    let key = egui::Id::unique(("toolbar-group", space.key(), gname, bar.len(), self.ui_cfg.icon_labels));
                    let text = ui.painter().layout_no_wrap(format!("{gname}     "), egui::FontId::proportional(11.0), Color32::WHITE).size().x;
                    let need = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0).max(text + 2.0 * ui.spacing().button_padding.x);
                    if need > ui.available_size_before_wrap().x {
                        ui.end_row();
                    }
                    let group = ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if bar.is_empty() {
                                // keep the group's title in line with its neighbours'
                                ui.allocate_exact_size(egui::vec2(30.0, 46.0), egui::Sense::hover());
                            }
                            for k in &bar {
                                let active = self.tool_active(k);
                                let r = tool_button(ui, k, enabled || self.always_enabled(k), active, self.ui_cfg.icon_labels);
                                if r.clicked() {
                                    picked = Some(k);
                                }
                                r.context_menu(|ui| {
                                    if ui.button("Remove from toolbar").clicked() {
                                        self.ui_cfg.set_on_bar(space, k, false);
                                        save = true;
                                        ui.close();
                                    }
                                    if ui.button("Customize…").clicked() {
                                        self.customize = true;
                                        ui.close();
                                    }
                                });
                            }
                        });
                        let title = RichText::new(format!("{gname}     ")).size(11.0).strong().color(Color32::from_rgb(170, 178, 192));
                        let mr = ui.menu_button(title, |ui| {
                            ui.set_min_width(250.0);
                            for k in tools.iter().copied() {
                                if !self.ui_cfg.in_menu(space, k) {
                                    continue;
                                }
                                let pinned = self.ui_cfg.on_bar(space, k);
                                match menu_row(ui, k, pinned, enabled || self.always_enabled(k)) {
                                    MenuRow::Run => {
                                        picked = Some(k);
                                        ui.close();
                                    }
                                    MenuRow::Pin => {
                                        self.ui_cfg.set_on_bar(space, k, !pinned);
                                        save = true;
                                    }
                                    MenuRow::None => {}
                                }
                            }
                            ui.separator();
                            if ui.button("Customize toolbar and menus…").clicked() {
                                self.customize = true;
                                ui.close();
                            }
                        });
                        caret(ui.painter(), mr.response.rect);
                        // screenshot mode: show this dropdown as if it were open
                        if self.shot.as_ref().and_then(|s| s.menu.as_deref()) == Some(gname) {
                            egui::Area::new(ui.scope_id().with(("shotmenu", gname)))
                                .fixed_pos(mr.response.rect.left_bottom() + egui::vec2(0.0, 2.0))
                                .order(egui::Order::Foreground)
                                .show(ui.ctx(), |ui| {
                                    egui::Frame::menu(ui.style()).show(ui, |ui| {
                                        ui.set_width(250.0);
                                        for k in tools.iter().copied().filter(|k| self.ui_cfg.in_menu(space, k)) {
                                            menu_row(ui, k, self.ui_cfg.on_bar(space, k), enabled || self.always_enabled(k));
                                        }
                                    });
                                });
                        }
                    });
                    ui.data_mut(|d| d.insert_temp(key, group.response.rect.width()));
                    let (sep, _) = ui.allocate_exact_size(egui::vec2(1.0, 52.0), egui::Sense::hover());
                    ui.painter().rect_filled(sep.shrink2(egui::vec2(0.0, 6.0)), 0.0, Color32::from_rgb(52, 56, 64));
                }
                save |= self.select_group(ui);
            });
        });
        if save {
            self.save_ui();
        }
        if let Some(k) = picked {
            self.run_tool(k);
        }
    }

    /// The SELECT dropdown at the end of the toolbar: selection priority, filters and how a
    /// left-drag behaves. Returns true when a setting changed.
    fn select_group(&mut self, ui: &mut egui::Ui) -> bool {
        let mut save = false;
        ui.vertical(|ui| {
            let (r, resp) = ui.allocate_exact_size(egui::vec2(56.0, 46.0), egui::Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 5.0, Color32::from_rgb(56, 61, 72));
            }
            let icon = match self.ui_cfg.sel_priority {
                select::BODY => "box",
                select::COMPONENT => "component",
                _ => "sk_select",
            };
            crate::icons::paint(ui.painter(), egui::Rect::from_center_size(r.center() - egui::vec2(0.0, 6.0), egui::vec2(26.0, 26.0)), icon);
            if self.ui_cfg.icon_labels {
                ui.painter().text(r.center_bottom() - egui::vec2(0.0, 6.0), egui::Align2::CENTER_CENTER, "Select", egui::FontId::proportional(10.5), Color32::from_rgb(200, 206, 216));
            }
            let resp = resp.on_hover_text("Selection priority and filters");
            let title = RichText::new("SELECT     ").size(11.0).strong().color(Color32::from_rgb(170, 178, 192));
            // it stays open while things are ticked and typed in it
            let stay = egui::PopupCloseBehavior::CloseOnClickOutside;
            let (mr, _) = egui::containers::menu::MenuButton::new(title).config(egui::containers::menu::MenuConfig::new().close_behavior(stay)).ui(ui, |ui| {
                ui.set_min_width(260.0);
                save |= self.select_menu(ui);
            });
            caret(ui.painter(), mr.rect);
            egui::Popup::menu(&resp).close_behavior(stay).show(|ui| {
                ui.set_min_width(260.0);
                save |= self.select_menu(ui);
            });
        });
        save
    }

    /// Tools that work while a sketch or dialog is open.
    fn always_enabled(&self, k: &str) -> bool {
        matches!(k, "measure" | "params" | "configs" | "fit" | "capture" | "scene" | "appearance" | "zebra" | "draftana" | "curvana" | "envana" | "combana" | "isoana" | "toolana" | "reachana" | "adviceana")
    }

    fn tool_active(&self, k: &str) -> bool {
        match k {
            "measure" => self.measuring.on,
            "params" => self.show_params,
            "configs" => self.configs.open,
            "sheet_rule" => self.rule_ui.open,
            "parts" => self.parts.open,
            "motion" => self.motion.open,
            "zebra" => self.ui_cfg.zebra,
            "combana" => self.ana.comb,
            "isoana" => self.ana.iso,
            "draftana" | "curvana" | "envana" | "toolana" | "reachana" | "adviceana" => self.ui_cfg.analysis == analysis_of(k),
            _ => false,
        }
    }

    fn workspace_switcher(&mut self, ui: &mut egui::Ui) {
        let space = self.ui_cfg.space;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(150.0, 52.0), egui::Sense::click());
        let hov = resp.hovered();
        ui.painter().rect_filled(rect, 6.0, if hov { Color32::from_rgb(52, 56, 66) } else { Color32::from_rgb(42, 45, 53) });
        ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(1.0, Color32::from_rgb(64, 69, 80)), egui::StrokeKind::Inside);
        let ir = egui::Rect::from_min_size(rect.min + egui::vec2(8.0, 10.0), egui::vec2(32.0, 32.0));
        crate::icons::paint(ui.painter(), ir, space.key());
        ui.painter().text(
            egui::pos2(ir.max.x + 8.0, rect.center().y - 7.0),
            egui::Align2::LEFT_CENTER,
            space.label(),
            // the longest names end before the arrow
            egui::FontId::proportional(if space.label().len() > 10 { 11.5 } else { 13.5 }),
            Color32::from_rgb(232, 236, 242),
        );
        ui.painter().text(
            egui::pos2(ir.max.x + 8.0, rect.center().y + 9.0),
            egui::Align2::LEFT_CENTER,
            "workspace",
            egui::FontId::proportional(10.5),
            Color32::from_rgb(140, 148, 162),
        );
        caret(ui.painter(), rect.shrink2(egui::vec2(4.0, 0.0)));
        let resp = resp.on_hover_text("Switch workspace: each has its own toolbar and menus");
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_min_width(290.0);
            for sp in Space::ALL {
                let (r, row) = ui.allocate_exact_size(egui::vec2(290.0, 40.0), egui::Sense::click());
                if row.hovered() || sp == space {
                    ui.painter().rect_filled(r, 4.0, if sp == space { Color32::from_rgb(0, 96, 168) } else { Color32::from_rgb(56, 60, 70) });
                }
                crate::icons::paint(ui.painter(), egui::Rect::from_min_size(r.min + egui::vec2(6.0, 6.0), egui::vec2(28.0, 28.0)), sp.key());
                ui.painter().text(r.min + egui::vec2(44.0, 12.0), egui::Align2::LEFT_CENTER, sp.label(), egui::FontId::proportional(13.0), Color32::from_rgb(235, 238, 244));
                ui.painter().text(r.min + egui::vec2(44.0, 28.0), egui::Align2::LEFT_CENTER, sp.blurb(), egui::FontId::proportional(10.5), Color32::from_rgb(150, 158, 172));
                if row.clicked() {
                    self.set_space(sp);
                    ui.close();
                }
            }
        });
    }

    fn set_space(&mut self, sp: Space) {
        if self.ui_cfg.space != sp {
            self.ui_cfg.space = sp;
            self.sim.pick = None;
            self.mills_leave();
            self.looks.brush = None;
            self.overhang_view = sp == Space::Manufacture && self.overhang_view;
            self.save_ui();
        }
    }

    pub(crate) fn save_ui(&mut self) {
        if self.shot.is_some() {
            return;
        }
        if let Err(e) = self.ui_cfg.save() {
            self.error(format!("Could not save the toolbar settings: {e}"));
        }
    }

    /// Runs a toolbar/menu command.
    fn run_tool(&mut self, k: &str) {
        match k {
            k if k.starts_with("anim_") => {
                if let Some(t) = crate::workspace::tool(k) {
                    self.stage_tool(t.key);
                }
            }
            "measure" => {
                self.measuring.on = !self.measuring.on;
                self.measuring.picks.clear();
            }
            "params" => self.show_params = !self.show_params,
            "configs" => self.configs.open = !self.configs.open,
            "sheet_rule" => self.rule_ui.open = !self.rule_ui.open,
            "parts" => self.parts.open = !self.parts.open,
            "motion" => self.motion.open = !self.motion.open,
            "versions" => self.open_versions(),
            "prefs" => self.prefs = true,
            "zebra" | "draftana" | "curvana" | "envana" | "combana" | "isoana" | "toolana" | "reachana" | "adviceana" => self.toggle_analysis(k),
            "import" => self.import(),
            "derive" => self.derive_from_file(),
            "insert_design" => {
                if let Some(p) = rfd::FileDialog::new().add_filter("Construct", &["construct"]).pick_file() {
                    self.insert_design(&p);
                }
            }
            "bake" => self.confirm_bake = true,
            "findfeat" => self.find_features(),
            "direct" => self.set_direct(!self.doc.direct),
            "import_sketch" => self.import_sketch(),
            "export_drawing" => self.export_drawing(0.0),
            "export_exploded" => self.export_drawing(1.0),
            "draw_dim" | "draw_arc" | "draw_chamfer" | "draw_jog" | "draw_break" | "draw_chain" | "draw_baseline" | "draw_ordinate" | "draw_section" | "draw_offset" | "draw_aligned" | "draw_aux" | "draw_detail" | "draw_note" | "draw_table" | "draw_holes" | "draw_frame" | "draw_datum" | "draw_texture" | "draw_weld" | "draw_revision" => self.sheet_tool(k),
            "fit" => self.fit(),
            "m_size" | "m_frame" | "m_datum" | "m_texture" | "m_weld" | "m_note" => self.callout_tool(k),
            "joinplaces" => self.set_space(Space::Generative),
            "gen_bodies" | "gen_faces" | "gen_point" | "gen_clear" => {
                self.set_space(Space::Generative);
                self.sim.join.press(k);
            }
            "stress" | "thermal" | "interference" | "lightest" => {
                self.set_space(Space::Simulation);
                self.sim.pick = None;
                self.sim.tab = ["stress", "thermal", "interference", "lightest"].iter().position(|x| *x == k).unwrap_or(0) as u8;
            }
            "print" | "mill" => {
                self.set_space(Space::Manufacture);
                self.camlib.tab = (k == "mill") as u8;
            }
            "appearance" | "scene" => self.set_space(Space::Render),
            "capture" => {
                if let Some(p) = rfd::FileDialog::new().add_filter("PNG image", &["png"]).set_file_name("render.png").save_file() {
                    self.capture = Some(p);
                }
            }
            _ => {
                self.last_tool = crate::workspace::tool(k).map(|t| t.key);
                self.start_tool(k);
            }
        }
    }

    /// The right-click marking menu: eight commands around the pointer, the last one used on top.
    fn radial_menu(&mut self, ui: &mut egui::Ui) {
        let Some(c) = self.radial else { return };
        let repeat = self.last_tool.unwrap_or("sketch");
        let items: [(&str, &str); 8] = [
            (repeat, "Repeat"),
            ("extrude", ""),
            ("fillet", ""),
            ("presspull", ""),
            ("fit", ""),
            ("measure", ""),
            ("move", ""),
            ("sketch", ""),
        ];
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("radial")));
        p.add(egui::Shape::ellipse_filled(c, egui::vec2(150.0, 104.0), Color32::from_rgba_unmultiplied(20, 22, 28, 80)));
        p.circle(c, 14.0, Color32::from_rgba_unmultiplied(40, 44, 52, 230), egui::Stroke::new(1.0, Color32::from_rgb(90, 96, 110)));
        let mut picked = None;
        for (i, (k, tag)) in items.iter().enumerate() {
            let Some(t) = crate::workspace::tool(k) else { continue };
            let a = (i as f32) * std::f32::consts::TAU / 8.0 - std::f32::consts::FRAC_PI_2;
            let at = c + egui::vec2(a.cos() * 118.0, a.sin() * 78.0);
            let text = if tag.is_empty() { t.label.to_string() } else { format!("{tag} {}", t.label) };
            let galley = p.layout_no_wrap(text, egui::FontId::proportional(12.5), Color32::from_rgb(232, 236, 242));
            let w = galley.size().x + 34.0;
            let rect = egui::Rect::from_center_size(at, egui::vec2(w, 28.0));
            let resp = ui.interact(rect, egui::Id::unique(("radial-item", i)), egui::Sense::click());
            let bg = if resp.hovered() { Color32::from_rgb(0, 104, 184) } else { Color32::from_rgba_unmultiplied(44, 48, 57, 245) };
            p.rect(rect, 14.0, bg, egui::Stroke::new(1.0, Color32::from_rgb(78, 84, 98)), egui::StrokeKind::Inside);
            crate::icons::paint(&p, egui::Rect::from_min_size(rect.min + egui::vec2(7.0, 4.0), egui::vec2(20.0, 20.0)), k);
            p.galley(rect.min + egui::vec2(29.0, 14.0 - galley.size().y / 2.0), galley, Color32::WHITE);
            if resp.hovered() {
                p.line_segment([c, at], egui::Stroke::new(1.5, Color32::from_rgb(0, 140, 230)));
            }
            if resp.clicked() {
                picked = Some(*k);
            }
        }
        let close = ui.input(|i| i.key_pressed(egui::Key::Escape) || (i.pointer.button_clicked(egui::PointerButton::Primary) && picked.is_none()));
        if let Some(k) = picked {
            self.radial = None;
            self.run_tool(k);
        } else if close {
            self.radial = None;
        }
    }

    fn bake_window(&mut self, ctx: &egui::Context) {
        let mut close = false;
        let mut go = false;
        egui::Window::new("Bake history").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            let (at, all) = (self.doc.active().len(), self.doc.features.len());
            if at < all {
                ui.label(format!("Replace the {at} features before the timeline's marker with their bodies as they are there.\nThe {} after it stay and go on working.", all - at));
            } else {
                ui.label("Replace every feature in the timeline with the bodies as they are now.");
            }
            ui.label("Bodies, faces and edges keep their names, and with them their looks, materials,\ncomponents, studies and annotations. Undo (Ctrl+Z) brings the history back.");
            ui.horizontal(|ui| {
                go = ui.button("Bake").clicked();
                close = ui.button("Cancel").clicked();
            });
        });
        if go && (self.sketch.is_some() || self.dialog.is_some()) {
            self.error("Finish the current command first.");
        } else if go {
            close = true;
            let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
            construct_io::wire_engine(&mut e);
            let sc = e.recompute(&self.doc);
            let n = self.doc.features.len();
            let cmds = construct_io::bake_commands(&mut e, &sc, &self.doc);
            match cmds.and_then(|c| self.hist.apply_all(&mut self.doc, "Bake history", &c).map_err(|e| e.to_string())) {
                Ok(_) => {
                    self.sel.clear();
                    self.want += 1;
                    self.info(format!("{} features baked into one base feature", n + 1 - self.doc.features.len()));
                }
                Err(e) => self.error(format!("Bake history: {e}")),
            }
        }
        if close {
            self.confirm_bake = false;
        }
    }

    fn derive_from_file(&mut self) {
        if let Some(p) = rfd::FileDialog::new().add_filter("Construct", &["construct"]).pick_file() {
            self.derive_from(&p);
        }
    }

    /// Derives a design and opens the dialog on what came, to choose bodies, place and
    /// parameters; Cancel takes all of it back.
    fn derive_from(&mut self, p: &Path) {
        if let (Ok(a), Some(Ok(b))) = (std::fs::canonicalize(p), self.path.as_ref().map(std::fs::canonicalize))
            && a == b
        {
            return self.error("A design cannot be derived into itself.");
        }
        let cmds = match construct_io::derive_commands(&self.doc, p, vec![], &[]) {
            Ok(c) => c.0,
            Err(e) => return self.error(e),
        };
        match self.hist.apply_all(&mut self.doc, "Derive", &cmds) {
            Ok(_) => {
                self.want += 1;
                self.fitted = false;
                if let Some(id) = self.doc.features.iter().rev().find(|f| matches!(f.kind, FeatureKind::Derive { .. })).map(|f| f.id) {
                    self.edit_feature(id);
                    if let Some(d) = &mut self.dialog {
                        d.made_sketch = Some(self.hist.revision);
                    }
                }
            }
            Err(e) => self.error(e.to_string()),
        }
    }

    /// Puts another design into this one as a component, in the one that is worked in, and asks
    /// where its origin goes; Cancel takes all of it back.
    pub(crate) fn insert_design(&mut self, p: &Path) {
        if let (Ok(a), Some(Ok(b))) = (std::fs::canonicalize(p), self.path.as_ref().map(std::fs::canonicalize))
            && a == b
        {
            return self.error("A design cannot be inserted into itself.");
        }
        let parent = self.working_in().map(|c| c.name.clone()).unwrap_or_default();
        let (cmds, name) = match construct_io::insert_commands(&self.doc, p, &parent, ["0", "0", "0"].map(|v| format!("{v} mm"))) {
            Ok(c) => c,
            Err(e) => return self.error(e),
        };
        match self.hist.apply_all(&mut self.doc, &format!("Insert {name}"), &cmds) {
            Ok(_) => {
                self.want += 1;
                self.fitted = false;
                if let Some(o) = self.doc.components.iter().find(|c| c.name == name).and_then(|c| c.origin) {
                    self.edit_feature(o);
                    if let Some(d) = &mut self.dialog {
                        d.made_sketch = Some(self.hist.revision);
                    }
                }
                self.info(format!("{name} came in as a component. Say where its origin goes, or leave it here and join it."));
            }
            Err(e) => self.error(e.to_string()),
        }
    }

    /// Looks now and then whether the files designs were derived from have changed.
    fn watch_sources(&mut self) {
        if self.derived_at.is_some_and(|t| t.elapsed().as_secs_f32() < 2.0) {
            return;
        }
        self.derived_at = Some(Instant::now());
        let mut h = std::hash::DefaultHasher::new();
        let mut any = false;
        for f in &self.doc.features {
            if let Some((attachment, source)) = f.kind.external() {
                any = true;
                let host = self.path.as_deref().or(self.came_from.as_deref());
                let p = construct_io::may_look(host, source).then(|| construct_io::find_source(host, source)).flatten();
                let time = p.as_ref().and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok());
                (f.id, source, p, time, self.doc.attachments.get(attachment)).hash(&mut h);
            }
        }
        let key = h.finish();
        if any && key == self.derived_key {
            return;
        }
        self.derived_key = key;
        self.derived = if any { construct_io::sources(&self.doc, self.path.as_deref().or(self.came_from.as_deref())) } else { vec![] };
    }

    /// Brings derived designs up to date with their files, as one step that can be undone.
    fn update_derived(&mut self, only: Option<FeatureId>) {
        match construct_io::update_commands(&self.doc, self.path.as_deref().or(self.came_from.as_deref()), only) {
            Ok((cmds, notes)) => {
                if !cmds.is_empty() {
                    if let Err(e) = self.hist.apply_all(&mut self.doc, "Update from source", &cmds) {
                        return self.error(e.to_string());
                    }
                    self.want += 1;
                    self.derived_at = None;
                }
                self.info(notes.join("; "));
            }
            Err(e) => self.error(e),
        }
    }

    /// Which derived designs have changed in their own files, with a button to take that over.
    fn derived_ui(&mut self, ui: &mut egui::Ui) {
        self.watch_sources();
        let rows: Vec<(FeatureId, String, construct_io::Source)> = self.derived.iter().filter(|s| s.1 != construct_io::Source::Same).filter_map(|(id, s)| Some((*id, self.doc.feature(*id)?.name.clone(), s.clone()))).collect();
        for (id, name, s) in rows {
            ui.horizontal(|ui| {
                small_icon(ui, "derive");
                match s {
                    construct_io::Source::Changed => {
                        ui.colored_label(Color32::from_rgb(255, 200, 90), format!("{name} has changed"));
                        let r = ui.add_enabled(self.dialog.is_none() && self.sketch.is_none(), egui::Button::new("Update")).on_hover_text("Takes over the design it was derived from as it is now; can be undone");
                        self.handle_rects.insert(format!("update-{name}"), r.rect);
                        if r.clicked() {
                            self.update_derived(Some(id));
                        }
                    }
                    construct_io::Source::Unseen => {
                        ui.label(RichText::new(format!("{name}: source not looked at")).weak()).on_hover_text("Its source is on another computer. Construct does not go there by itself; Update does.");
                        let r = ui.add_enabled(self.dialog.is_none() && self.sketch.is_none(), egui::Button::new("Update")).on_hover_text("Looks at the source on the other computer and takes it over if it has changed; can be undone");
                        self.handle_rects.insert(format!("update-{name}"), r.rect);
                        if r.clicked() {
                            self.update_derived(Some(id));
                        }
                    }
                    construct_io::Source::Gone(why) => {
                        ui.label(RichText::new(format!("{name}: source not found")).weak()).on_hover_text(format!("{why}. The copy in this design goes on working."));
                    }
                    construct_io::Source::Same => {}
                }
            });
        }
    }

    /// Which tools sit on the toolbar and in the menus of the current workspace.
    fn addins_menu(&mut self, ui: &mut egui::Ui) {
        if ui.button("Script…").on_hover_text("Write or open a script that builds things, with loops and conditions").clicked() {
            self.script.open = true;
            ui.close();
        }
        ui.separator();
        if self.addins.is_empty() && self.scripts.is_empty() {
            ui.label(RichText::new("No add-ins yet.").weak());
        }
        let mut show = None;
        for p in &self.scripts {
            if ui.button(format!("{}…", p.file_stem().unwrap_or_default().to_string_lossy())).on_hover_text("Opens in the Script window").clicked() {
                show = Some(p.clone());
                ui.close();
            }
        }
        let mut open = None;
        for a in &self.addins {
            match a {
                Ok(a) => {
                    let r = ui.button(&a.name);
                    let r = if a.description.is_empty() { r } else { r.on_hover_text(&a.description) };
                    if r.clicked() {
                        open = Some(a.clone());
                        ui.close();
                    }
                }
                Err((p, e)) => {
                    ui.label(RichText::new(format!("{} (not usable)", p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default())).color(Color32::from_rgb(230, 150, 90)))
                        .on_hover_text(e);
                }
            }
        }
        ui.separator();
        if ui.button("Run a script file…").clicked() {
            ui.close();
            if let Some(p) = rfd::FileDialog::new().add_filter("Construct script or add-in", &["rhai", "json"]).pick_file() {
                if script::is_script(&p) {
                    show = Some(p);
                } else { match construct_io::addin::AddIn::load(&p) {
                    Ok(a) => open = Some(a),
                    Err(e) => self.error(format!("{}: {e}", p.display())),
                } }
            }
        }
        if let Some(p) = show {
            self.open_script(p);
        }
        if let Some(d) = addin_dir() {
            if ui.button("Open add-ins folder").clicked() {
                ui.close();
                let _ = std::fs::create_dir_all(&d);
                ui.ctx().open_url(egui::OpenUrl::new_tab(format!("file:///{}", d.display().to_string().replace('\\', "/"))));
            }
            if ui.button("Reload").clicked() {
                self.addins = construct_io::addin::scan(&d);
                self.scripts = script::scan(&d);
            }
        }
        ui.label(RichText::new("Add-ins (.json) are lists of commands and scripts (.rhai) small programs. Neither can reach files or the network, and each run is one undo step.").small().weak());
        if let Some(a) = open {
            let v = a.defaults();
            if a.inputs.is_empty() {
                self.run_addin(&a, &v);
            } else {
                self.addin_open = Some((a, v));
            }
        }
    }

    fn addin_window(&mut self, ctx: &egui::Context) {
        let Some((a, mut vals)) = self.addin_open.take() else { return };
        let mut keep = true;
        let mut run = false;
        egui::Window::new(&a.name).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            if !a.description.is_empty() {
                ui.label(&a.description);
            }
            egui::Grid::new("addin_inputs").num_columns(2).show(ui, |ui| {
                for (inp, v) in a.inputs.iter().zip(vals.iter_mut()) {
                    ui.label(if inp.label.is_empty() { &inp.name } else { &inp.label });
                    ui.text_edit_singleline(v);
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                run = ui.button("Run").clicked();
                keep = !ui.button("Cancel").clicked();
            });
        });
        if run {
            if self.run_addin(&a, &vals) {
                return;
            }
        }
        if keep {
            self.addin_open = Some((a, vals));
        }
    }

    /// Applies an add-in's commands as one step; nothing changes if any is refused.
    fn run_addin(&mut self, a: &construct_io::addin::AddIn, vals: &[String]) -> bool {
        let cmds = match a.commands(vals) {
            Ok(c) => c,
            Err(e) => {
                self.error(format!("{}: {e}", a.name));
                return false;
            }
        };
        match self.hist.apply_all(&mut self.doc, &a.name, &cmds) {
            Ok(_) => {
                self.want += 1;
                self.info(format!("{}: {} commands", a.name, cmds.len()));
                true
            }
            Err(e) => {
                self.error(format!("{} refused, nothing changed: {e}", a.name));
                false
            }
        }
    }

    fn customize_window(&mut self, ctx: &egui::Context) {
        let space = self.ui_cfg.space;
        let mut open = self.customize;
        let mut save = false;
        egui::Window::new(format!("Customize · {}", space.label()))
            .open(&mut open)
            .default_width(420.0)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(RichText::new("Tick a tool to keep it in its dropdown, or pin it to the toolbar above. Saved for next time.").small());
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
                    for (gname, tools) in crate::workspace::groups(space) {
                        ui.add_space(4.0);
                        ui.strong(*gname);
                        egui::Grid::new(format!("cust-{gname}")).num_columns(3).spacing([14.0, 2.0]).striped(true).show(ui, |ui| {
                            for k in tools.iter().copied() {
                                let Some(t) = crate::workspace::tool(k) else { continue };
                                ui.horizontal(|ui| {
                                    let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
                                    crate::icons::paint(ui.painter(), r, k);
                                    ui.label(t.label);
                                });
                                let mut m = self.ui_cfg.in_menu(space, k);
                                if ui.checkbox(&mut m, "in menu").changed() {
                                    self.ui_cfg.set_in_menu(space, k, m);
                                    save = true;
                                }
                                let mut b = self.ui_cfg.on_bar(space, k);
                                if ui.checkbox(&mut b, "on toolbar").changed() {
                                    self.ui_cfg.set_on_bar(space, k, b);
                                    save = true;
                                }
                                ui.end_row();
                            }
                        });
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut self.ui_cfg.icon_labels, "Show names under toolbar icons").changed() {
                        save = true;
                    }
                    if ui.button("Reset this workspace").clicked() {
                        self.ui_cfg.reset(space);
                        save = true;
                    }
                });
            });
        self.customize = open;
        if save {
            self.save_ui();
        }
    }

    fn render_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Render");
        let mut save = false;
        egui::CollapsingHeader::new(RichText::new("Viewport display").strong()).default_open(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, l) in ["Dark studio", "Light studio", "Flat"].iter().enumerate() {
                    save |= ui.selectable_value(&mut self.ui_cfg.background, i as u8, *l).changed();
                }
            });
            save |= self.style_menu(ui);
            ui.checkbox(&mut self.show_grid, "Ground grid");
            ui.checkbox(&mut self.show_sketches, "Sketches");
            ui.checkbox(&mut self.cam.ortho, "Orthographic camera");
        });
        if save {
            self.save_ui();
        }
        ui.separator();
        ui.strong("Appearance");
        self.looks_ui(ui);
        ui.separator();
        ui.strong("Picture on a body");
        self.body_picture_ui(ui);
        ui.separator();
        ui.strong("Decals");
        self.decals_ui(ui);
        ui.separator();
        ui.strong("Bodies");
        let bodies: Vec<(BodyId, String, [f32; 3])> = self
            .scene
            .as_ref()
            .map(|s| s.bodies.iter().enumerate().map(|(i, b)| (b.id, b.name.clone(), self.body_colour(b.id, i))).collect())
            .unwrap_or_default();
        if bodies.is_empty() {
            ui.label(RichText::new("No bodies yet.").weak());
        }
        for (id, name, mut rgb) in bodies {
            ui.horizontal(|ui| {
                if looks::colour_button(ui, &mut rgb).changed() {
                    self.apply_drag(ui, Command::SetBodyColour { body: id, rgb });
                }
                ui.label(name);
                let cur = self.doc.body_materials.get(&id).cloned().unwrap_or_default();
                let mut pick = None;
                egui::ComboBox::from_id_salt(("rt_mat", id))
                    .width(130.0)
                    .selected_text(if cur.is_empty() { "Plastic (default)" } else { cur.as_str() })
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(cur.is_empty(), "Plastic (default)").clicked() {
                            pick = Some(String::new());
                        }
                        for m in self.materials() {
                            if ui.selectable_label(cur == m.name, m.name.as_ref()).clicked() {
                                pick = Some(m.name.to_string());
                            }
                        }
                    });
                if let Some(m) = pick
                    && m != cur
                {
                    self.set_material(id, &m);
                }
                // the texture: the material's own unless chosen
                let tex = self.doc.body_textures.get(&id).cloned().unwrap_or_default();
                let mut tpick = None;
                egui::ComboBox::from_id_salt(("rt_tex", id))
                    .width(90.0)
                    .selected_text(if tex.is_empty() { "Texture: auto" } else { tex.as_str() })
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(tex.is_empty(), "From material").clicked() {
                            tpick = Some(String::new());
                        }
                        for t in construct_model::TEXTURES {
                            if ui.selectable_label(tex == t, t).clicked() {
                                tpick = Some(t.to_string());
                            }
                        }
                    });
                if let Some(t) = tpick
                    && t != tex
                {
                    self.apply(Command::SetBodyTexture { body: id, texture: t });
                }
            });
        }
        ui.label(RichText::new("The material also sets mass and strength. A body looks like its material until it is given an appearance.").small().weak());
        ui.separator();
        ui.strong("Image");
        ui.label(RichText::new("Saves exactly what the viewport shows, at screen resolution.").small().weak());
        if ui.button("Capture image…").clicked() {
            self.run_tool("capture");
        }
        ui.separator();
        self.raytrace_ui(ui);
    }

    /// The in-canvas render: set up the view, then Start; the GPU refines the image in the
    /// viewport until the chosen quality is reached (or, for Infinite, until Stop).
    fn raytrace_ui(&mut self, ui: &mut egui::Ui) {
        ui.strong("Render");
        let on = if self.card().is_some() { "graphics card" } else { "processor, which takes longer than a graphics card would" };
        ui.label(RichText::new(format!("Path traced on the {on}. Orbit, pan and zoom (or use the view cube) to frame the shot, then press Start.")).small().weak());
        let running = self.raytrace.session.as_ref().is_some_and(|s| s.running);
        self.end_drag(ui);
        let mut focal = self.doc.rendering.as_ref().and_then(|r| r.focal);
        let before = self.raytrace.kept(focal);
        let rt = &mut self.raytrace;
        let cam = &mut self.cam;
        ui.add_enabled_ui(!running, |ui| {
            ui.horizontal(|ui| {
                ui.label("Size");
                egui::ComboBox::from_id_salt("rt_size")
                    .selected_text(RT_SIZES[rt.size].0)
                    .show_ui(ui, |ui| {
                        for (i, s) in RT_SIZES.iter().enumerate() {
                            ui.selectable_value(&mut rt.size, i, s.0);
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label("Quality");
                for (i, (l, n)) in construct_render::QUALITY.iter().enumerate() {
                    let tip = match n {
                        Some(n) => format!("{n} samples per pixel"),
                        None => "Keeps refining until you press Stop".to_string(),
                    };
                    ui.selectable_value(&mut rt.quality, i, *l).on_hover_text(tip);
                }
            });
            ui.horizontal(|ui| {
                ui.label("Environment");
                let before = rt.env;
                egui::ComboBox::from_id_salt("rt_env")
                    .selected_text(construct_render::ENVIRONMENTS[rt.env].name)
                    .show_ui(ui, |ui| {
                        for (i, e) in construct_render::ENVIRONMENTS.iter().enumerate() {
                            ui.selectable_value(&mut rt.env, i, e.name);
                        }
                    });
                if rt.env != before {
                    // the environment brings its own sun; the sliders below fine-tune it
                    let e = construct_render::ENVIRONMENTS[rt.env];
                    rt.sun_az = e.sun_azimuth;
                    rt.sun_el = e.sun_elevation;
                    rt.sun_strength = e.sun_strength;
                }
            });
            // a mark that was clicked is shown in here
            let show = std::mem::take(&mut rt.show_light);
            let head = egui::CollapsingHeader::new("Scene settings").default_open(false).open(show.then_some(true)).show(ui, |ui| {
                // a value past the end of a slider stays as it is until it is moved: looking changes nothing
                let edits = egui::SliderClamping::Edits;
                ui.add(egui::Slider::new(&mut rt.sun_az, -180.0..=180.0).clamping(edits).text("Sun direction °"));
                ui.add(egui::Slider::new(&mut rt.sun_el, 5.0..=90.0).clamping(edits).text("Sun height °"));
                ui.add(egui::Slider::new(&mut rt.sun_strength, 0.2..=4.0).clamping(edits).text("Sun brightness"));
                ui.add(egui::Slider::new(&mut rt.exposure, 0.25..=4.0).clamping(edits).logarithmic(true).text("Exposure"));
                ui.checkbox(&mut rt.ground, "Ground plane and shadow");
                ui.add_enabled(rt.ground, egui::Slider::new(&mut rt.ground_reflection, 0.0..=1.0).clamping(edits).text("Ground reflections"));
                ui.separator();
                lights::lights_ui(ui, &mut rt.lights, &mut rt.light, show, &mut self.handle_rects);
                ui.separator();
                ui.horizontal(|ui| {
                    ui.checkbox(&mut rt.solid_bg, "Solid background");
                    ui.add_enabled_ui(rt.solid_bg, |ui| ui.color_edit_button_srgba(&mut rt.bg));
                });
                ui.separator();
                ui.label(RichText::new("Camera").strong());
                // focal length on a 35 mm frame (24 mm tall): the viewport follows it too
                let mut mm = focal_length_mm(cam.fov_y);
                ui.add_enabled_ui(!cam.ortho, |ui| {
                    if ui.add(egui::Slider::new(&mut mm, 14.0..=300.0).clamping(edits).logarithmic(true).suffix(" mm").text("Focal length")).changed() {
                        cam.fov_y = fov_for_focal_length(mm);
                        focal = Some(mm as f32);
                    }
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut rt.dof, "Depth of field").on_hover_text("Focused on the point the view orbits around: orbit or zoom to that point first");
                        ui.add_enabled(rt.dof, egui::Slider::new(&mut rt.dof_amount, 0.002..=0.15).clamping(edits).logarithmic(true).text("Blur"));
                    });
                });
                if cam.ortho {
                    ui.label(RichText::new("Orthographic view: switch to perspective (navigation bar) for focal length and depth of field.").small().weak());
                }
            });
            self.handle_rects.insert("render-scene".into(), head.header_response.rect);
        });
        let now = self.raytrace.kept(focal);
        if now != before {
            self.apply_drag(ui, Command::SetRendering { rendering: Some(now.clone()) });
            // if it was refused the design has another, which is then taken over again
            self.raytrace.seen = Some(now);
        }
        ui.add_space(4.0);
        let mut start = false;
        let mut save = false;
        let mut clear = false;
        match &mut self.raytrace.session {
            Some(s) if s.running => {
                let n = s.by.samples();
                match s.target {
                    Some(t) => {
                        ui.add(egui::ProgressBar::new(n as f32 / t.max(1) as f32).text(format!("{n} / {t} samples")));
                    }
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(format!("{n} samples (Infinite)"));
                        });
                    }
                }
                let r = icon_button(ui, "Stop", false);
                self.handle_rects.insert("render-stop".into(), r.rect);
                if r.clicked() {
                    s.stop();
                }
                ui.label(RichText::new("The view stays where it is until you stop.").small().weak());
            }
            other => {
                let r = icon_button(ui, "Start render", true);
                self.handle_rects.insert("render-start".into(), r.rect);
                if r.clicked() {
                    start = true;
                }
                if let Some(s) = other {
                    let (w, h) = s.by.size();
                    ui.label(RichText::new(format!("{w}×{h}, {} samples in {:.1} s. Moving the view returns to the live preview.", s.by.samples(), s.secs)).small().weak());
                    ui.horizontal(|ui| {
                        save = ui.button("Save image…").clicked();
                        clear = ui.button("Clear").clicked();
                    });
                }
            }
        }
        if start {
            let ctx = ui.ctx().clone();
            self.start_render(&ctx);
        }
        if clear {
            self.drop_render();
        }
        if save
            && let Some(s) = &self.raytrace.session
            && let Some(p) = rfd::FileDialog::new().add_filter("PNG image", &["png"]).set_file_name("render.png").save_file()
        {
            // the system dialog has already asked before replacing an existing file
            match s.by.read().and_then(|mut img| {
                self.annotate_picture(std::sync::Arc::make_mut(&mut img), &self.render_camera_of(&s.cam));
                img.png()
            }).and_then(|b| std::fs::write(&p, b).map_err(|e| e.to_string())) {
                Ok(()) => self.info(format!("Saved {}", p.display())),
                Err(e) => self.error(format!("Could not save: {e}")),
            }
        }
        self.annotated_ui(ui);
        self.turntable_ui(ui);
    }

    /// The renderer's camera for the current view.
    fn render_camera(&self) -> construct_render::Camera {
        self.render_camera_of(&self.cam)
    }

    fn render_camera_of(&self, c: &Camera) -> construct_render::Camera {
        let v = |d: glam::DVec3| glam::Vec3::new(d.x as f32, d.y as f32, d.z as f32);
        construct_render::Camera {
            eye: v(c.eye()),
            target: v(c.target),
            up: glam::Vec3::Z,
            fov_y: c.fov_y as f32,
            ortho_half_height: c.ortho.then(|| (c.distance * (c.fov_y / 2.0).tan()) as f32),
        }
    }

    /// The image size for the chosen option: the viewport's own pixels, or a fixed size.
    fn render_size(&self, ctx: &egui::Context) -> (u32, u32) {
        match RT_SIZES[self.raytrace.size].1 {
            (0, 0) => {
                let ppp = ctx.pixels_per_point();
                ((self.viewport_rect.width() * ppp).round().max(16.0) as u32, (self.viewport_rect.height() * ppp).round().max(16.0) as u32)
            }
            (w, h) => (w as u32, h as u32),
        }
    }

    /// Uploads the visible bodies to the GPU and starts refining from the current view.
    fn start_render(&mut self, ctx: &egui::Context) {
        let meshes = self.scene.as_ref().map(|sc| construct_io::render_meshes(sc, &self.doc)).unwrap_or_default();
        if meshes.is_empty() {
            self.error("Nothing visible to render.".to_string());
            return;
        }
        self.drop_render();
        let (w, h) = self.render_size(ctx);
        let st = self.raytrace.settings(w as usize, h as usize);
        let sc = construct_render::Scene::new(&meshes);
        let mut by = None;
        if let Some(rs) = self.card() {
            match construct_render::gpu::GpuTracer::new(&rs.device, &rs.queue, &sc, w, h).and_then(|mut t| t.restart(&self.render_camera(), &st).map(|()| t)) {
                Ok(tracer) => {
                    let view = tracer.texture().create_view(&Default::default());
                    let tex = rs.renderer.write().register_native_texture(&rs.device, &view, egui_wgpu::wgpu::FilterMode::Linear);
                    by = Some(Tracing::Card { tracer: Box::new(tracer), tex, idle: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)), since: std::time::Instant::now() });
                }
                // the model may be too much for this card, and the next one not
                Err(e) => self.error(format!("The graphics card could not render this, so the processor does: {e}")),
            }
        }
        let target = construct_render::QUALITY[self.raytrace.quality].1;
        let by = match by {
            Some(by) => by,
            None => {
                let c2 = ctx.clone();
                match construct_render::cpu::CpuRender::start(sc, self.render_camera(), st, target, move || c2.request_repaint()) {
                    Ok(render) => Tracing::Processor { render, shown: None },
                    Err(e) => return self.error(format!("Could not start the render: {e}")),
                }
            }
        };
        self.raytrace.session = Some(RenderSession { by, cam: self.cam, target, running: true, started: std::time::Instant::now(), secs: 0.0 });
    }

    /// The graphics card, if there is one that renders. On OpenGL the window has it without the
    /// means to compute.
    fn card(&self) -> Option<egui_wgpu::RenderState> {
        self.wgpu.as_ref().filter(|rs| self.raytrace.failed.is_none() && construct_render::gpu::can_trace(&rs.adapter) && rs.device.limits().max_compute_workgroups_per_dimension > 0).cloned()
    }

    /// The graphics card failed: from here on renders are made on the processor.
    fn no_card(&mut self, why: String) {
        self.error(format!("The graphics card could not render, so the processor does: {why}"));
        self.raytrace.failed = Some(why);
    }

    fn drop_render(&mut self) {
        if let Some(RenderSession { by: Tracing::Card { tex, .. }, .. }) = self.raytrace.session.take()
            && let Some(rs) = &self.wgpu
        {
            rs.renderer.write().free_texture(&tex);
        }
    }

    /// Each frame: queue more samples while rendering (one batch at a time, so the GPU never
    /// falls behind the window), keep the view fixed meanwhile, and drop a finished render
    /// once the view moves.
    fn drive_render(&mut self, ctx: &egui::Context) {
        let in_render = self.ui_cfg.space == Space::Render;
        let Some(s) = &mut self.raytrace.session else { return };
        s.take_over(ctx);
        if !s.running {
            if self.cam != s.cam || !in_render {
                self.drop_render();
            }
            return;
        }
        if !in_render {
            s.stop();
            return;
        }
        self.cam = s.cam;
        let left = s.target.map(|t| t.saturating_sub(s.by.samples()));
        let mut failed = None;
        match &mut s.by {
            Tracing::Processor { .. } => {
                if left == Some(0) {
                    s.stop();
                }
                // the seconds go on between two rounds
                return ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Tracing::Card { tracer, idle, since, .. } => {
                failed = failed.or(tracer.poll().err());
                if failed.is_none() && idle.load(std::sync::atomic::Ordering::Acquire) {
                    if left == Some(0) {
                        s.stop();
                    } else {
                        let (w, h) = tracer.size();
                        let per = (3_000_000 / (w * h).max(1)).clamp(1, 16);
                        let spp = left.map_or(per, |l| per.min(l));
                        idle.store(false, std::sync::atomic::Ordering::Release);
                        *since = std::time::Instant::now();
                        let flag = idle.clone();
                        let c2 = ctx.clone();
                        failed = tracer
                            .step_then(spp, move || {
                                flag.store(true, std::sync::atomic::Ordering::Release);
                                c2.request_repaint();
                            })
                            .err();
                    }
                } else if failed.is_none() && since.elapsed() > construct_render::gpu::PATIENCE {
                    failed = Some(construct_render::gpu::no_answer(construct_render::gpu::PATIENCE));
                }
            }
        }
        if let Some(e) = failed {
            self.no_card(e);
            self.start_render(ctx);
        }
        ctx.request_repaint();
    }

    /// The render, drawn over the viewport (letterboxed to its size), with its status.
    fn paint_render(&self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(s) = &self.raytrace.session else { return };
        if self.ui_cfg.space != Space::Render {
            return;
        }
        let (w, h) = s.by.size();
        let aspect = w as f32 / h as f32;
        let fit = if rect.width() / rect.height() > aspect {
            egui::Rect::from_center_size(rect.center(), egui::vec2(rect.height() * aspect, rect.height()))
        } else {
            egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width(), rect.width() / aspect))
        };
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(rect, 0.0, Color32::from_rgb(24, 25, 29));
        if let Some(tex) = s.by.texture() {
            p.image(tex, fit, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        let n = s.by.samples();
        let text = if s.running {
            match s.target {
                Some(t) => format!("Rendering  {n} / {t} samples  ·  {:.1} s  ·  Stop to move the view", s.started.elapsed().as_secs_f64()),
                None => format!("Rendering  {n} samples (Infinite)  ·  {:.1} s  ·  Stop when it looks right", s.started.elapsed().as_secs_f64()),
            }
        } else {
            format!("Rendered  {n} samples in {:.1} s  ·  move the view to return to the live preview", s.secs)
        };
        let galley = p.layout_no_wrap(text, egui::FontId::proportional(13.0), Color32::from_gray(235));
        let at = rect.left_top() + egui::vec2(12.0, 10.0);
        p.rect_filled(egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(8.0, 4.0)), 6.0, Color32::from_black_alpha(170));
        p.galley(at, galley, Color32::WHITE);
    }

    /// Turntable: frames orbiting the model, rendered on the GPU into one chosen folder
    /// (frame_000.png, frame_001.png, ...).
    fn turntable_ui(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.strong("Turntable");
        ui.label(RichText::new("The camera circles the model from the current view; every frame goes into the folder you choose. Infinite quality renders turntable frames at Excellent.").small().weak());
        if let Some(job) = &self.raytrace.turntable {
            let done = job.progress.load(std::sync::atomic::Ordering::Relaxed);
            ui.add(egui::ProgressBar::new(done as f32 / job.frames.max(1) as f32).text(format!("{} {done} of {}", if job.views { "view" } else { "frame" }, job.frames)));
            if ui.button("Cancel").clicked() {
                job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            if job.handle.as_ref().is_some_and(|h| h.is_finished()) {
                let job = self.raytrace.turntable.take().unwrap();
                let what = if job.views { "Named views" } else { "Turntable" };
                match job.handle.map(|h| h.join()) {
                    Some(Ok(Ok(msg))) => self.info(msg),
                    Some(Ok(Err(e))) => self.error(format!("{what} stopped: {e}")),
                    _ => self.error(format!("{what}: the render failed.")),
                }
            }
            return;
        }
        let running = self.raytrace.session.as_ref().is_some_and(|s| s.running);
        ui.horizontal(|ui| {
            ui.label("Frames");
            for n in [12usize, 24, 36, 72] {
                ui.selectable_value(&mut self.raytrace.turntable_frames, n, n.to_string());
            }
        });
        ui.checkbox(&mut self.raytrace.turntable_gif, "Also save turntable.gif (loops, up to 800 px wide)");
        if ui.add_enabled(!running, egui::Button::new("Render turntable to folder…")).clicked()
            && let Some(dir) = rfd::FileDialog::new().set_title("Folder for the turntable frames").pick_folder()
        {
            self.render_to(ui.ctx(), dir, false);
        }
        if !self.doc.named_views.is_empty() {
            let r = ui.add_enabled(!running, egui::Button::new("Render all named views to folder…")).on_hover_text("a picture of each, by its name, at the size and quality chosen above");
            self.handle_rects.insert("render-views".into(), r.rect);
            if r.clicked()
                && let Some(dir) = rfd::FileDialog::new().set_title("Folder for a picture of each named view").pick_folder()
            {
                self.render_to(ui.ctx(), dir, true);
            }
        }
    }

    /// Renders the frames of a turntable, or a picture of each named view, into a folder in the
    /// background.
    fn render_to(&mut self, ctx: &egui::Context, dir: PathBuf, views: bool) {
        {
            let meshes = self.scene.as_ref().map(|sc| construct_io::render_meshes(sc, &self.doc)).unwrap_or_default();
            if meshes.is_empty() {
                self.error("Nothing visible to render.".to_string());
                return;
            }
            let cam = self.render_camera();
            let (cams, paths): (Vec<_>, _) = if views {
                let all = &self.doc.named_views;
                (all.iter().map(construct_io::named::view_camera).collect(), construct_io::named::view_files(all, &dir))
            } else {
                let n = self.raytrace.turntable_frames;
                ((0..n).map(|i| cam.orbited(std::f32::consts::TAU * i as f32 / n as f32)).collect(), construct_render::turntable_paths(&dir, n))
            };
            let n = cams.len();
            // what of the annotations each picture has
            let shown = self.raytrace.annotated.then(|| self.scene.clone()).flatten().map(|s| {
                let own = self.callouts_chosen();
                let each: Vec<_> = (0..n).map(|i| if views { self.doc.named_views[i].shows.clone() } else { own.clone() }).collect();
                (s, self.doc.clone(), each)
            });
            let (name, what) = if views { ("Named views", "named views") } else { ("Turntable", "turntable frames") };
            let gif_path = (self.raytrace.turntable_gif && !views).then(|| dir.join("turntable.gif"));
            // never replace earlier frames silently
            if let Some(p) = paths.iter().chain(gif_path.iter()).find(|p| p.exists()) {
                self.error(format!("{} already exists; choose an empty folder or move the old {}", p.display(), if views { "pictures" } else { "frames" }));
                return;
            }
            let (w, h) = self.render_size(ctx);
            let mut st = self.raytrace.settings(w as usize, h as usize);
            st.samples = construct_render::QUALITY[self.raytrace.quality].1.unwrap_or(512) as usize;
            let mut gpu = self.card().map(|rs| (rs.device, rs.queue));
            let progress = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (p2, c2) = (progress.clone(), cancel.clone());
            let handle = std::thread::Builder::new()
                .name("turntable".into())
                .spawn(move || -> Result<String, String> {
                    let sc = construct_render::Scene::new(&meshes);
                    let mut gif = match &gif_path {
                        Some(g) => Some(construct_render::GifWriter::create(g, st.width, st.height, 800, 12.0)?),
                        None => None,
                    };
                    let mut ink = None;
                    for (i, (path, c)) in paths.iter().zip(&cams).enumerate() {
                        if c2.load(std::sync::atomic::Ordering::Relaxed) {
                            return Ok(format!("{name} cancelled after {i} of {n} {what} in {}", dir.display()));
                        }
                        // a card that fails leaves the rest of the frames to the processor
                        let by_card = gpu.as_ref().map(|(d, q)| construct_render::gpu::render_gpu(d, q, &sc, c, &st));
                        let mut img = match by_card {
                            Some(Ok(img)) => img,
                            _ => {
                                gpu = None;
                                construct_render::render_scene(&sc, c, &st, None)
                            }
                        };
                        if let Some((s, doc, each)) = &shown {
                            let ink = *ink.get_or_insert_with(|| construct_io::labels::Ink::of(&img));
                            construct_io::labels::annotate(&mut img, &sc, c, s, doc, each[i].as_deref(), &Default::default(), ink);
                        }
                        std::fs::write(path, img.png()?).map_err(|e| format!("{}: {e}", path.display()))?;
                        if let Some(g) = &mut gif {
                            g.add(&img)?;
                        }
                        p2.store(i + 1, std::sync::atomic::Ordering::Relaxed);
                    }
                    Ok(format!("Saved {n} {what} to {}", dir.display()))
                })
                .ok();
            self.raytrace.turntable = Some(TurnJob { progress, frames: n, views, cancel, handle });
        }
    }

    /// Saves a pending viewport capture once the screenshot arrives.
    fn drive_capture(&mut self, ctx: &egui::Context) {
        let img = self.capture_slot.lock().ok().and_then(|mut g| g.take());
        if let Some(img) = img
            && let Some(path) = self.capture.take()
        {
            let ppp = ctx.pixels_per_point();
            let r = self.viewport_rect;
            let (x0, y0) = ((r.min.x * ppp).max(0.0) as usize, (r.min.y * ppp).max(0.0) as usize);
            let (w, h) = (img.resolution()[0], img.resolution()[1]);
            let (x1, y1) = (((r.max.x * ppp) as usize).min(w), ((r.max.y * ppp) as usize).min(h));
            let res = (|| -> Result<(), String> {
                if x1 <= x0 || y1 <= y0 {
                    return Err("the viewport is empty".into());
                }
                let mut bytes = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
                for y in y0..y1 {
                    for x in x0..x1 {
                        bytes.extend_from_slice(&img.pixels()[y * w + x].to_array());
                    }
                }
                let f = std::fs::File::create(&path).map_err(|e| e.to_string())?;
                let mut enc = png::Encoder::new(std::io::BufWriter::new(f), (x1 - x0) as u32, (y1 - y0) as u32);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header().map_err(|e| e.to_string())?.write_image_data(&bytes).map_err(|e| e.to_string())
            })();
            match res {
                Ok(()) => self.info(format!("Image saved to {}", path.display())),
                Err(e) => self.error(format!("Could not save the image: {e}")),
            }
        } else if self.capture.is_some() && !self.capture_requested() {
            let slot = self.capture_slot.clone();
            let c2 = ctx.clone();
            *self.capture_slot.lock().unwrap() = None;
            self.capture_pending = true;
            ctx.request_screenshot(move |img| {
                if let Ok(mut g) = slot.lock() {
                    *g = Some(img);
                }
                c2.request_repaint();
            });
        }
        if self.capture.is_none() {
            self.capture_pending = false;
        }
    }

    fn capture_requested(&self) -> bool {
        self.capture_pending
    }

    fn menu(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            let (hr, hresp) = ui.allocate_exact_size(egui::vec2(24.0, 20.0), egui::Sense::click());
            if self.home || hresp.hovered() {
                ui.painter().rect_filled(hr, 4.0, if self.home { Color32::from_rgb(0, 92, 160) } else { Color32::from_rgb(58, 63, 74) });
            }
            crate::icons::paint(ui.painter(), egui::Rect::from_center_size(hr.center(), egui::vec2(16.0, 16.0)), "nav_home");
            self.home_ui.button = Some(hr);
            if hresp.on_hover_text(if self.home { "Back to the design" } else { "Home: recent designs" }).clicked() {
                self.home = !self.home;
            }
            ui.menu_button("File", |ui| {
                if ui.button("Home (recent designs)").clicked() {
                    ui.close();
                    self.home = true;
                }
                if ui.button("New").clicked() {
                    ui.close();
                    self.guard(|a| {
                        a.reset_doc(a.ui_cfg.new_design(), None);
                        a.home = false;
                    });
                }
                if ui.button("Open…").clicked() {
                    ui.close();
                    self.guard(|a| {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("Construct document", &["construct"])
                            .pick_file()
                        {
                            a.open_path(p);
                        }
                    });
                }
                if ui.button("Save   Ctrl+S").clicked() {
                    ui.close();
                    self.save(false);
                }
                if ui.button("Save as…").clicked() {
                    ui.close();
                    self.save(true);
                }
                if ui.add_enabled(self.path.is_some(), egui::Button::new("Version history…")).on_hover_text("every save keeps a version: look at them, name them, bring one back").clicked() {
                    ui.close();
                    self.open_versions();
                }
                ui.separator();
                if ui.button("Import STEP / IGES / STL / OBJ / 3MF…").clicked() {
                    ui.close();
                    self.import();
                }
                if ui.button("Insert a Construct design…").clicked() {
                    self.run_tool("insert_design");
                    ui.close();
                }
                if ui.button("Derive from a Construct design…").clicked() {
                    ui.close();
                    self.derive_from_file();
                }
                if ui.button("Import DXF / SVG as sketch…").clicked() {
                    ui.close();
                    self.import_sketch();
                }
                if ui.button("Export drawing (SVG / DXF / PDF)…").clicked() {
                    ui.close();
                    self.export_drawing(0.0);
                }
                if ui.button("Export exploded drawing…").on_hover_text("the isometric view with the parts pulled apart").clicked() {
                    ui.close();
                    self.export_drawing(1.0);
                }
                ui.menu_button("Export", |ui| {
                    for (l, f) in [
                        ("STEP (exact)…", ExportFormat::Step),
                        ("IGES (exact)…", ExportFormat::Iges),
                        ("3MF…", ExportFormat::ThreeMf),
                        ("STL (binary)…", ExportFormat::StlBinary),
                        ("STL (ASCII)…", ExportFormat::StlAscii),
                        ("OBJ…", ExportFormat::Obj),
                    ] {
                        if ui.button(l).clicked() {
                            ui.close();
                            self.export(f);
                        }
                    }
                });
                ui.separator();
                if ui.button("Quit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Edit", |ui| {
                if ui.button("Preferences…").clicked() {
                    ui.close();
                    self.prefs = true;
                }
                ui.separator();
                let edit = |can: bool| can.then(|| "sketch edit".to_string());
                let u = match &self.sketch {
                    Some(se) => edit(se.can_undo()),
                    None => self.dialog.as_ref().map(|d| d.name.clone()).or_else(|| self.hist.can_undo().map(|s| s.to_string())),
                };
                if ui
                    .add_enabled(
                        u.is_some(),
                        egui::Button::new(format!("Undo {}   Ctrl+Z", u.unwrap_or_default())),
                    )
                    .clicked()
                {
                    self.undo();
                    ui.close();
                }
                let r = match &self.sketch {
                    Some(se) => edit(se.can_redo()),
                    None => self.hist.can_redo().filter(|_| self.dialog.is_none()).map(|s| s.to_string()),
                };
                if ui
                    .add_enabled(
                        r.is_some(),
                        egui::Button::new(format!("Redo {}   Ctrl+Y", r.unwrap_or_default())),
                    )
                    .clicked()
                {
                    self.redo();
                    ui.close();
                }
                if ui.button("Parameters…").clicked() {
                    self.show_params = true;
                    ui.close();
                }
            });
            ui.menu_button("View", |ui| {
                for v in View::ALL {
                    if ui.button(v.label()).clicked() {
                        self.cam.set_view(v);
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Fit all   F").clicked() {
                    self.fit();
                    ui.close();
                }
                ui.checkbox(&mut self.cam.ortho, "Orthographic");
                ui.menu_button("Visual style", |ui| {
                    if self.style_menu(ui) {
                        self.save_ui();
                    }
                });
                ui.checkbox(&mut self.show_grid, "Grid");
                ui.checkbox(&mut self.show_sketches, "Sketches");
            });
            ui.menu_button("Add-ins", |ui| {
                self.addins_menu(ui);
            });
            ui.menu_button("Help", |ui| {
                ui.label(format!(
                    "Construct {} — GPL-3.0-or-later",
                    env!("CARGO_PKG_VERSION")
                ));
                ui.label("Geometry kernel: ogeom 0.24.3 (LGPL-2.1)");
                ui.label(if self.ui_cfg.middle_pans { "Mouse: middle or right-drag pan · shift+middle orbit · wheel zoom" } else { "Mouse: middle-drag orbit · shift+middle or right-drag pan · wheel zoom" });
                ui.label("Left-drag on empty space: drag right for a window selection, left for a crossing selection (Select menu: or orbit instead).");
                ui.label("Keys: S command search (S then Enter starts a sketch) · E extrude · F fit · Del delete · Esc cancel");
                ui.label("Right-click the model for the marking menu (repeat last command). Alt while sketching places points freely.");
            });
        });
    }

    /// Undoes or redoes an edit inside the open sketch.
    fn sketch_step(&mut self, forward: bool) {
        let ev = self.scene.as_ref().map(|s| s.params.clone()).unwrap_or_default();
        let Some(se) = &mut self.sketch else { return };
        let done = se.step(forward, &ev);
        self.info(match (done, forward) {
            (true, false) => "Undid the last sketch edit",
            (true, true) => "Redid the sketch edit",
            (false, false) => "Nothing to undo in this sketch; finish or cancel it to undo features",
            (false, true) => "Nothing to redo in this sketch",
        });
    }

    fn undo(&mut self) {
        if self.sketch.is_some() {
            self.sketch_step(false);
            return;
        }
        if self.form_open() && self.form_step(false) {
            return;
        }
        // the dialog is the last thing done, with what was made for it
        if let Some(d) = self.dialog.take() {
            self.want += 1;
            if !self.unmake(&d) {
                self.info(format!("Cancelled {}", d.name));
            }
            return;
        }
        if let Some(l) = self.hist.undo(&mut self.doc) {
            self.info(format!("Undid {l}"));
            self.want += 1;
            self.drop_lost();
        }
    }
    fn redo(&mut self) {
        if self.sketch.is_some() {
            self.sketch_step(true);
            return;
        }
        if self.form_open() && self.form_step(true) {
            return;
        }
        if self.dialog.is_some() {
            return self.info("Finish or cancel the open dialog first.");
        }
        if let Some(l) = self.hist.redo(&mut self.doc) {
            self.info(format!("Redid {l}"));
            self.want += 1;
            self.drop_lost();
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // Escape has left the text field by now, and that is all it was for
        let left = self.typing_in.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if ctx.egui_wants_keyboard_input() || left || self.confirm.is_some() {
            return;
        }
        let ev = self
            .scene
            .as_ref()
            .map(|s| s.params.clone())
            .unwrap_or_default();
        let (z, y, s, keys) = ctx.input_mut(|i| {
            use egui::{Key, KeyboardShortcut, Modifiers};
            let z = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Z));
            let y = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Y));
            let s = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::S));
            let keys: Vec<Key> = [
                Key::Escape,
                Key::Delete,
                Key::F,
                Key::S,
                Key::E,
                Key::L,
                Key::R,
                Key::C,
                Key::A,
                Key::P,
                Key::D,
                Key::X,
                Key::V,
                Key::Enter,
                Key::Num1,
                Key::Num2,
                Key::Num3,
            ]
            .into_iter()
            .filter(|k| i.key_pressed(*k) && i.modifiers.is_none())
            .collect();
            (z, y, s, keys)
        });
        if s {
            self.save(false);
        }
        // the design is out of sight behind the Home page
        if self.home {
            return;
        }
        if z {
            self.undo();
        }
        if y {
            self.redo();
        }
        use egui::Key;
        let mut fit = false;
        if let Some(se) = &mut self.sketch {
            for k in keys {
                match k {
                    Key::Escape => {
                        if !se.escape() {
                            self.finish_sketch(true);
                            return;
                        }
                    }
                    Key::Delete => {
                        se.delete_selection(&ev);
                    }
                    Key::L => se.tool = Tool::Line,
                    Key::R => se.tool = Tool::Rectangle,
                    Key::C => se.tool = Tool::Circle,
                    Key::A => se.tool = Tool::Arc,
                    Key::P => se.tool = Tool::Point,
                    Key::S => se.tool = Tool::Select,
                    Key::X => {
                        se.toggle_construction();
                    }
                    Key::D => {
                        if let Some(kd) = se.dimension_option() {
                            let id = se.add_constraint(kd.clone(), &ev);
                            se.dim_edit = Some((id, kd.value_text().unwrap_or("").to_string()));
                            se.sel.clear();
                        }
                    }
                    Key::F => fit = true,
                    Key::Enter => {
                        se.finish_spline(&ev, false);
                    }
                    _ => {}
                }
            }
            if fit {
                self.fit();
            }
            return;
        }
        let on_sheet = self.sheet_shown();
        if !on_sheet && !self.home && self.dialog.is_none() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::A)) {
            self.select_all();
        }
        for k in keys {
            // a tool that waits for a pick is left first, whatever the sheet does with the key
            let asked = k == Key::Escape && (self.waiting.is_some() || self.pick_sketch_plane || self.measuring.on);
            if on_sheet && !asked && self.sheet_key(k) {
                continue;
            }
            if self.select.boundary.is_some() && matches!(k, Key::Escape | Key::Enter) {
                self.close_boundary(k == Key::Enter);
                continue;
            }
            match k {
                Key::Escape => {
                    self.pick_sketch_plane = false;
                    self.waiting = None;
                    self.sim.pick = None;
                    if self.mills_leave() {
                        continue;
                    }
                    self.sim.join.stop_picking();
                    self.measuring.on = false;
                    if self.looks.brush.take().is_none() && self.dialog.is_none() {
                        self.sel.clear();
                    }
                }
                Key::Delete if self.form_open() => self.form_delete(),
                Key::Delete if self.stage_delete() => {}
                Key::Delete if self.sel.is_empty() && self.callout_delete() => {}
                Key::Delete => {
                    let ids: Vec<FeatureId> = self
                        .sel
                        .iter()
                        .filter_map(|s| {
                            if let Sel::Feature(f) = s {
                                Some(*f)
                            } else {
                                None
                            }
                        })
                        .collect();
                    if !ids.is_empty() {
                        self.apply(Command::DeleteFeatures {
                            ids,
                            cascade: false,
                        });
                        self.sel.clear();
                    }
                }
                Key::F => self.fit(),
                Key::V if !self.home && !on_sheet => self.toggle_shown(),
                Key::Num1 | Key::Num2 | Key::Num3 if self.dialog.is_none() && !self.home && !on_sheet => {
                    let (mode, what) = match k {
                        Key::Num1 => (select::WINDOW, "draws a window"),
                        Key::Num2 => (select::FREEFORM, "draws a freeform loop"),
                        _ => (select::PAINT, "paints over things"),
                    };
                    (self.ui_cfg.window_select, self.ui_cfg.sel_mode) = (true, mode);
                    self.save_ui();
                    self.info(format!("To select, a left-drag {what}."));
                }
                // Fusion's S: the command search, with Sketch on top (S, Enter starts a sketch)
                Key::S if self.dialog.is_none() && !self.home => self.cmd_search = Some((String::new(), 0)),
                Key::E if self.dialog.is_none() => self.start_tool("extrude"),
                _ => {}
            }
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(s) = &self.scene {
                // what an open dialog only tries out says in the dialog what it lacks
                let tried = self.dialog.as_ref().map(|d| d.edit.unwrap_or(FeatureId(self.doc.next_feature)));
                let errs = s.errors() - tried.and_then(|id| s.status.get(&id)).map_or(0, |t| t.errors.len());
                ui.label(format!(
                    "ogeom · recompute {:.0} ms ({} computed, {} reused)",
                    s.stats.millis, s.stats.computed, s.stats.reused
                ));
                if errs > 0 {
                    ui.colored_label(
                        Color32::from_rgb(255, 110, 90),
                        format!("{errs} feature error(s) — hover the red timeline items"),
                    );
                }
                if let Some(why) = s.ruled.told().next() {
                    ui.colored_label(Color32::from_rgb(240, 170, 80), why).on_hover_text("a rule of this design, under Modify > Configurations");
                }
            }
            self.stop_ui(ui);
            ui.separator();
            if let Some((m, err)) = self.log.last() {
                ui.colored_label(
                    if *err {
                        Color32::from_rgb(255, 110, 90)
                    } else {
                        Color32::from_gray(190)
                    },
                    m,
                );
            }
        });
    }
}

/// The sizes of a primitive.
fn primitive_ui(ui: &mut egui::Ui, pk: &mut PrimitiveKind, sc: Option<&Scene>) -> bool {
    use construct_params::Dim;
    let mut changed = false;
    match pk {
        PrimitiveKind::Box { x, y, z } => {
            changed |= expr_field(ui, "Length", x, sc, Dim::LENGTH);
            changed |= expr_field(ui, "Width", y, sc, Dim::LENGTH);
            changed |= expr_field(ui, "Height", z, sc, Dim::LENGTH);
        }
        PrimitiveKind::Cylinder { radius, height } => {
            changed |= expr_field(ui, "Radius", radius, sc, Dim::LENGTH);
            changed |= expr_field(ui, "Height", height, sc, Dim::LENGTH);
        }
        PrimitiveKind::Sphere { radius } => {
            changed |= expr_field(ui, "Radius", radius, sc, Dim::LENGTH)
        }
        PrimitiveKind::Cone { r1, r2, height } => {
            changed |= expr_field(ui, "Base radius", r1, sc, Dim::LENGTH);
            changed |= expr_field(ui, "Top radius", r2, sc, Dim::LENGTH);
            changed |= expr_field(ui, "Height", height, sc, Dim::LENGTH);
        }
        PrimitiveKind::Torus { major, minor } => {
            changed |= expr_field(ui, "Major radius", major, sc, Dim::LENGTH);
            changed |= expr_field(ui, "Minor radius", minor, sc, Dim::LENGTH);
        }
    }
    changed
}

/// While the openings of a surface are picked it is shown with all of them open: filling one
/// would take its edges away, and the edges left would go by other names.
fn picks_openings(d: &Dialog) -> bool {
    d.field == Field::Edges && matches!(d.kind, FeatureKind::Untrim { what: UntrimLoops::Picked, .. })
}

/// What Align takes from a click.
fn align_pick(sel: Option<Sel>, scene: Option<&Scene>) -> Option<AlignOn> {
    match sel {
        Some(Sel::Vertex { edge, at }) => {
            let b = scene?.body(edge.body)?;
            let line = &b.mesh.edges.get(b.edge_names.iter().position(|n| *n == edge.name)?)?.1;
            let far = |p: Option<&[f32; 3]>| p.map(|p| DVec3::from(p.map(f64::from)).distance(at));
            Some(AlignOn::Corner { end: far(line.last())? < far(line.first())?, corner: edge })
        }
        Some(Sel::Sketched { sketch, part: Part::Point(p) }) => Some(AlignOn::Sketch { sketch, point: Some(p) }),
        Some(Sel::Sketched { sketch, part: Part::Curve(c) }) => {
            let line = scene?.sketches.get(&sketch)?.sketch.curves.iter().any(|x| x.id == c && matches!(x.geom, construct_sketch::Geom::Line { .. }));
            line.then_some(AlignOn::Axis { axis: AxisRef::SketchLine { sketch, curve: c } })
        }
        Some(Sel::Face { body, name, hint }) => Some(AlignOn::Face(FaceRef { body, name, hint: Some(hint) })),
        Some(Sel::Edge { body, name, hint }) => Some(AlignOn::Edge { edge: EdgeRef { body, name, hint: Some(hint) }, at: EdgeSpot::Middle }),
        _ => None,
    }
}

/// Patterns with more copies than this have no badges on the canvas.
const MAX_BADGES: usize = 200;

/// The copies a pattern leaves out, of `count` copies beside the original.
fn left_out_ui(ui: &mut egui::Ui, skip: &mut Vec<u32>, count: usize) -> bool {
    let mut changed = false;
    if !skip.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Left out: {}", skip.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")));
            if ui.small_button("Put all back").clicked() {
                skip.clear();
                changed = true;
            }
        });
    }
    if (1..=MAX_BADGES).contains(&count) {
        ui.label(RichText::new("Click a copy's number on the canvas to leave it out.").weak().small());
    }
    changed
}

/// Both sides or one, and whether the length is a step or the whole run.
fn spread_ui(ui: &mut egui::Ui, s: &mut construct_model::Spread, tag: &str, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        for (v, t, k, tip) in [
            (&mut s.both, "Both sides", "both", "copies go to each side of the original in turn"),
            (&mut s.whole, "Over the whole length", "whole", "the spacing is the distance from the first copy to the last"),
        ] {
            let r = ui.checkbox(v, t).on_hover_text(tip);
            changed |= r.changed();
            marks.push((format!("{tag}-{k}"), r.rect));
        }
    });
    changed
}

fn pattern_kind_ui(ui: &mut egui::Ui, pk: &mut PatternKind, field: &mut Field, sc: Option<&Scene>, sketches: &[(FeatureId, String)], marks: &mut Vec<(String, egui::Rect)>) -> bool {
    use construct_params::Dim;
    let mut changed = false;
    if let PatternKind::Mirror { plane } = pk {
        return plane_ui(ui, plane, field);
    }
    let cur = match pk {
        PatternKind::Mirror { .. } => 3,
        PatternKind::Linear { .. } => 0,
        PatternKind::Circular { .. } => 1,
        PatternKind::Path { .. } => 2,
    };
    let mut want = cur;
    ui.horizontal(|ui| {
        ui.label("Type");
        ui.selectable_value(&mut want, 0, "Linear");
        ui.selectable_value(&mut want, 1, "Circular");
        ui.add_enabled_ui(!sketches.is_empty(), |ui| ui.selectable_value(&mut want, 2, "Path"))
            .inner
            .on_disabled_hover_text("Draw a sketch with the path first");
    });
    if want != cur {
        changed = true;
        *pk = match want {
            1 => PatternKind::Circular { axis: AxisRef::Origin(OriginAxis::Z), count: "6".into(), angle: "360 deg".into(), both: false },
            2 => PatternKind::Path {
                path: PathRef { sketch: sketches.last().map(|s| s.0).unwrap_or(FeatureId(0)), curves: vec![] },
                count: "5".into(),
                distance: String::new(),
                orient: true,
                run: Default::default(),
            },
            _ => PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "3".into(), spacing: "30 mm".into(), second: None, spread: Default::default() },
        };
    }
    match pk {
        PatternKind::Linear { axis, count, spacing, second, spread } => {
            changed |= axis_ui(ui, axis, field, Field::AxisEdge);
            changed |= expr_field(ui, "Count", count, sc, Dim::NONE);
            changed |= expr_field(ui, if spread.whole { "Length" } else { "Spacing" }, spacing, sc, Dim::LENGTH);
            changed |= spread_ui(ui, spread, "pattern", marks);
            let mut two = second.is_some();
            let r = ui.checkbox(&mut two, "Second direction");
            marks.push(("pattern-rows".into(), r.rect));
            if r.changed() {
                // the first that is not the way the copies already run
                let a = if *axis == AxisRef::Origin(OriginAxis::Y) { OriginAxis::X } else { OriginAxis::Y };
                *second = two.then(|| PatternRows { axis: AxisRef::Origin(a), count: "2".into(), spacing: spacing.clone(), spread: Default::default() });
                if !two && *field == Field::AxisEdge2 {
                    *field = Field::AxisEdge;
                }
                changed = true;
            }
            if let Some(s) = second {
                ui.push_id("second", |ui| {
                    changed |= axis_ui(ui, &mut s.axis, field, Field::AxisEdge2);
                    changed |= expr_field(ui, "Rows", &mut s.count, sc, Dim::NONE);
                    changed |= expr_field(ui, if s.spread.whole { "Length across" } else { "Row spacing" }, &mut s.spacing, sc, Dim::LENGTH);
                    changed |= spread_ui(ui, &mut s.spread, "rows", marks);
                });
            }
        }
        PatternKind::Circular { axis, count, angle, both } => {
            changed |= axis_ui(ui, axis, field, Field::AxisEdge);
            changed |= expr_field(ui, "Count", count, sc, Dim::NONE);
            changed |= expr_field(ui, "Total angle", angle, sc, Dim::ANGLE);
            let r = ui.checkbox(both, "Both sides").on_hover_text("copies go to each side of the original in turn");
            changed |= r.changed();
            marks.push(("pattern-both".into(), r.rect));
        }
        PatternKind::Path { path, count, distance, orient, run } => {
            ui.label("Path sketch (all its curves, as one chain):");
            changed |= sketch_combo(ui, &mut path.sketch, sketches);
            changed |= expr_field(ui, "Count", count, sc, Dim::NONE);
            let mut whole = distance.is_empty();
            let r = ui.checkbox(&mut whole, "As far as the path goes");
            marks.push(("path-whole".into(), r.rect));
            if r.changed() {
                *distance = if whole { String::new() } else { "50 mm".into() };
                changed = true;
            }
            if !whole {
                ui.horizontal(|ui| {
                    for (v, l, tip) in [(false, "Extent", "from the first copy to the last"), (true, "Spacing", "from each copy to the next")] {
                        let r = ui.selectable_value(&mut run.gaps, v, l).on_hover_text(tip);
                        marks.push((format!("path-{}", l.to_lowercase()), r.rect));
                        changed |= r.changed();
                    }
                });
                changed |= expr_field(ui, if run.gaps { "Spacing" } else { "Distance" }, distance, sc, Dim::LENGTH);
            }
            let mut start = if run.start.is_empty() { "0".to_string() } else { run.start.clone() };
            if expr_field(ui, "Start (0 to 1)", &mut start, sc, Dim::NONE) {
                run.start = if start.trim() == "0" { String::new() } else { start };
                changed = true;
            }
            ui.horizontal(|ui| {
                for (v, l, k, tip) in [
                    (&mut run.flip, "Flip", "flip", "towards the start of the path"),
                    (&mut run.both, "Both sides", "both", "copies go to each side of the original in turn"),
                ] {
                    let r = ui.checkbox(v, l).on_hover_text(tip);
                    changed |= r.changed();
                    marks.push((format!("path-{k}"), r.rect));
                }
            });
            ui.horizontal(|ui| {
                ui.label("Orientation");
                changed |= ui.selectable_value(orient, false, "Identical").changed();
                changed |= ui.selectable_value(orient, true, "Path direction").changed();
            });
        }
        PatternKind::Mirror { .. } => {}
    }
    changed
}

/// The number in a mesh face group's name ("g3").
fn group_number(name: &str) -> Option<u32> {
    name.strip_prefix('g')?.parse().ok()
}

/// A muted colour for a face group, far from those of the groups numbered next to it.
fn group_colour(g: u32) -> [f32; 3] {
    let h = (g as f32 * 0.618_034).fract();
    let c = egui::ecolor::Hsva::new(h, 0.42, 0.72, 1.0).to_rgb();
    [c[0], c[1], c[2]]
}

/// Half way through a body from an origin plane, as an offset along the plane's normal.
fn middle_offset(s: &Scene, body: BodyId, plane: &PlaneRef) -> Option<String> {
    let n = match plane {
        PlaneRef::Origin(OriginPlane::XY) => DVec3::Z,
        PlaneRef::Origin(OriginPlane::XZ) => DVec3::NEG_Y,
        PlaneRef::Origin(OriginPlane::YZ) => DVec3::X,
        _ => return None,
    };
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in &s.body(body)?.mesh.positions {
        let d = DVec3::from(p.map(|v| v as f64)).dot(n);
        low = low.min(d);
        high = high.max(d);
    }
    low.is_finite().then(|| format!("{} mm", fmt_step(((low + high) * 50.0).round() / 100.0)))
}

/// The triangles a Mesh to B-Rep would convert, when there are enough to warn about.
/// A lattice that suits a part: how often it repeats and how thick its walls are, some cells
/// across the part's thinnest way and no finer than is made quickly.
fn lattice_sizes(positions: &[[f32; 3]]) -> (String, String) {
    let (lo, hi) = positions.iter().fold((glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY), |(a, b), p| (a.min((*p).into()), b.max((*p).into())));
    let e = (hi - lo).as_dvec3();
    if !(e.min_element() > 0.0 && e.is_finite()) {
        return ("10 mm".into(), "1.2 mm".into());
    }
    let cell = (e.min_element() / 3.0).min(e.max_element() / 6.0);
    let wall = (cell * 0.12).max(2.0 * (e.x * e.y * e.z / 2.0e6).cbrt());
    let neat = |v: f64| {
        let step = 10f64.powf(v.log10().floor() - 1.0);
        let digits = (-step.log10().round()).max(0.0) as usize;
        format!("{:.*} mm", digits, (v / step).ceil() * step)
    };
    (neat(cell.max(wall * 6.0)), neat(wall))
}

/// 1234567 as "1,234,567".
fn grouped(n: usize) -> String {
    let t = n.to_string();
    let mut out = String::new();
    for (i, c) in t.chars().enumerate() {
        if i > 0 && (t.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Pulling a face out of its body adds to it and pushing it in cuts, as in Fusion; a New Body
/// or Intersect choice stays.
fn face_op(op: BodyOp, distance: f64) -> BodyOp {
    match op {
        BodyOp::Join if distance < 0.0 => BodyOp::Cut,
        BodyOp::Cut if distance > 0.0 => BodyOp::Join,
        o => o,
    }
}

/// Where a flat face was clicked, in the face's own coordinates (as a sketch on it has them).
fn clicked_place(f: &FaceRef) -> [String; 3] {
    let Some(h) = f.hint else { return ["0".into(), "0".into(), "0".into()] };
    let q = construct_model::engine::face_frame(h.point, h.dir).to_local(h.point);
    [format!("{} mm", fmt_step(snap_length(q.x))), format!("{} mm", fmt_step(snap_length(q.y))), "0".into()]
}

/// A dialog's pick field: click it, then pick in the viewport.
fn field_btn(ui: &mut egui::Ui, f: Field, label: String, d: &mut Dialog) {
    field_btn_for(ui, f, label, &mut d.field);
}

fn field_btn_for(ui: &mut egui::Ui, f: Field, label: String, field: &mut Field) {
    if ui.selectable_label(*field == f, label).on_hover_text("click, then pick in the viewport").clicked() {
        *field = f;
    }
}

/// The profile part of the Extrude and Revolve dialogs: faces, or a sketch and its profiles.
fn profile_ui(ui: &mut egui::Ui, sketch: &mut FeatureId, profiles: &mut Vec<String>, faces: &mut Vec<FaceRef>, sketches: &[(FeatureId, String)], d: &mut Dialog) -> bool {
    let mut changed = false;
    let text = if !faces.is_empty() {
        format!("Profiles: {} face{}", faces.len(), if faces.len() == 1 { "" } else { "s" })
    } else if sketch.0 == 0 {
        "Profiles: none yet".into()
    } else if profiles.is_empty() {
        "Profiles: all".into()
    } else {
        format!("Profiles: {}", profiles.len())
    };
    field_btn(ui, Field::Profiles, text, d);
    if faces.is_empty() && sketch.0 == 0 {
        ui.colored_label(Color32::from_rgb(255, 200, 90), "Click a flat face or a sketch profile in the view.");
    }
    if !sketches.is_empty() && sketch_combo(ui, sketch, sketches) {
        faces.clear();
        profiles.clear();
        changed = true;
    }
    changed
}

/// The sketch profile a ray meets, smallest first when nested, and how far along the ray.
fn region_under_ray(ss: &construct_model::engine::SolvedSketch, o: DVec3, dir: DVec3) -> Option<(f64, String)> {
    use construct_sketch::profile::point_in_polygon;
    let den = dir.dot(ss.frame.z());
    if den.abs() < 1e-9 {
        return None;
    }
    let t = (ss.frame.origin - o).dot(ss.frame.z()) / den;
    if t <= 0.0 {
        return None;
    }
    let p = ss.frame.to_local(o + dir * t);
    ss.regions
        .iter()
        .filter(|r| point_in_polygon([p.x, p.y], &r.outer.polygon()) && !r.holes.iter().any(|h| point_in_polygon([p.x, p.y], &h.polygon())))
        .min_by(|a, b| a.area.total_cmp(&b.area))
        .map(|r| (t, r.key.clone()))
}

/// Every edge round a face, with repair hints. Edge names join their two faces' names with `&`
/// (and `#n` when several edges join the same two).
/// An edge of a body by its number, with where and which way it runs in its middle.
fn edge_ref(b: &construct_model::engine::SceneBody, i: usize) -> EdgeRef {
    let name = b.edge_names[i].clone();
    let hint = b.mesh.edges.get(i).filter(|e| e.1.len() > 1).map(|(_, pts)| {
        let p = |k: usize| DVec3::from(pts[k].map(|v| v as f64));
        let m = (pts.len() - 1) / 2;
        Hint { point: (p(m) + p(m + 1)) * 0.5, dir: (p(m + 1) - p(m)).normalize_or_zero(), of: construct_model::naming::pieces(&b.edge_names, &name) }
    });
    EdgeRef { body: b.id, name, hint }
}

fn face_outline(sc: &Scene, body: BodyId, face: &str) -> Vec<EdgeRef> {
    let Some(b) = sc.bodies.iter().find(|b| b.id == body) else { return vec![] };
    (0..b.edge_names.len()).filter(|i| edge_is_on_face(&b.edge_names[*i], face)).map(|i| edge_ref(b, i)).collect()
}

fn edge_is_on_face(edge: &str, face: &str) -> bool {
    let Some((a, b)) = edge.split_once('&') else { return false };
    // the second name may carry the edge's own "#n" after the face's
    a == face || b == face || b.rsplit_once('#').is_some_and(|(x, n)| x == face && n.chars().all(|c| c.is_ascii_digit()))
}

/// True when a face's triangles all look the same way.
fn mesh_face_is_flat(m: &construct_geom::BodyMesh, fi: u32) -> bool {
    let Some((_, _, n)) = face_area_centre_normal(m, fi) else { return false };
    m.indices.chunks_exact(3).enumerate().filter(|(i, _)| m.tri_face.get(*i) == Some(&fi)).all(|(_, t)| {
        let p = |k: u32| DVec3::from(m.positions[k as usize].map(|v| v as f64));
        let cr = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
        cr.length() < 1e-9 || cr.normalize().dot(n) > 1.0 - 1e-6
    })
}

fn sketch_combo(ui: &mut egui::Ui, sketch: &mut FeatureId, list: &[(FeatureId, String)]) -> bool {
    let before = *sketch;
    // a dialog may have several of these
    let id = ui.next_auto_id();
    let cur = list
        .iter()
        .find(|(i, _)| i == sketch)
        .map(|(_, n)| n.clone())
        .unwrap_or_else(|| if sketch.0 == 0 { "none".into() } else { sketch.to_string() });
    ui.horizontal(|ui| {
        ui.label("Sketch");
        egui::ComboBox::from_id_salt(("sketch-pick", id))
            .selected_text(cur)
            .show_ui(ui, |ui| {
                for (id, n) in list {
                    ui.selectable_value(sketch, *id, n);
                }
            });
    });
    before != *sketch
}

fn op_combo(ui: &mut egui::Ui, op: &mut BodyOp) -> bool {
    let before = *op;
    ui.horizontal(|ui| {
        ui.label("Operation");
        for o in BodyOp::ALL {
            ui.selectable_value(op, o, o.label());
        }
    });
    before != *op
}

/// Ticks or unticks Boundary Fill cell `n` of `count`; an empty list means every cell. The
/// last ticked cell cannot be unticked. Returns true when the list changed.
fn toggle_cell(cells: &mut Vec<usize>, n: usize, count: usize) -> bool {
    let mut on: Vec<usize> = if cells.is_empty() { (1..=count).collect() } else { cells.clone() };
    match on.iter().position(|&k| k == n) {
        Some(i) if on.len() > 1 => {
            on.remove(i);
        }
        Some(_) => return false,
        None => {
            on.push(n);
            on.sort_unstable();
        }
    }
    *cells = if on.len() == count && (1..=count).all(|k| on.contains(&k)) { vec![] } else { on };
    true
}

/// Several planes: origin and construction planes toggle; "face…" then picks planar faces.
fn planes_ui(ui: &mut egui::Ui, planes: &mut Vec<PlaneRef>, field: &mut Field) -> bool {
    let before = planes.clone();
    ui.horizontal_wrapped(|ui| {
        ui.label("Planes");
        let have = planes.clone();
        let mut flip = |p: PlaneRef, on: bool| {
            if on {
                planes.retain(|q| *q != p);
            } else {
                planes.push(p);
            }
        };
        for p in [OriginPlane::XY, OriginPlane::XZ, OriginPlane::YZ] {
            let pr = PlaneRef::Origin(p);
            let on = have.contains(&pr);
            if ui.selectable_label(on, format!("{p:?}")).clicked() {
                flip(pr, on);
            }
        }
        CONSTRUCTION.with(|c| {
            for (pr, name) in &c.borrow().0 {
                let on = have.contains(pr);
                if ui.selectable_label(on, name).clicked() {
                    flip(pr.clone(), on);
                }
            }
        });
        if ui.selectable_label(*field == Field::PlaneFace, "face…").on_hover_text("then click planar faces").clicked() {
            *field = Field::PlaneFace;
        }
    });
    let faces = planes.iter().filter(|p| matches!(p, PlaneRef::Face(_))).count();
    if faces > 0 {
        ui.label(RichText::new(format!("{faces} face plane(s)")).weak().small());
    }
    before != *planes
}

fn plane_ui(ui: &mut egui::Ui, plane: &mut PlaneRef, field: &mut Field) -> bool {
    let before = plane.clone();
    ui.horizontal(|ui| {
        ui.label("Plane");
        for p in [OriginPlane::XY, OriginPlane::XZ, OriginPlane::YZ] {
            if ui
                .selectable_label(*plane == PlaneRef::Origin(p), format!("{p:?}"))
                .clicked()
            {
                *plane = PlaneRef::Origin(p);
            }
        }
        CONSTRUCTION.with(|c| {
            for (pr, name) in &c.borrow().0 {
                if ui.selectable_label(plane == pr, name).clicked() {
                    *plane = pr.clone();
                }
            }
        });
        if ui
            .selectable_label(*field == Field::PlaneFace, "face…")
            .on_hover_text("then click a planar face")
            .clicked()
        {
            *field = Field::PlaneFace;
        }
    });
    if matches!(plane, PlaneRef::Face(_)) {
        ui.label(RichText::new(plane_label(plane)).weak().small());
    }
    before != *plane
}

fn axis_ui(ui: &mut egui::Ui, axis: &mut AxisRef, field: &mut Field, edge: Field) -> bool {
    let before = axis.clone();
    ui.horizontal(|ui| {
        ui.label("Axis");
        for a in [OriginAxis::X, OriginAxis::Y, OriginAxis::Z] {
            if ui
                .selectable_label(*axis == AxisRef::Origin(a), format!("{a:?}"))
                .clicked()
            {
                *axis = AxisRef::Origin(a);
            }
        }
        CONSTRUCTION.with(|c| {
            for (ar, name) in &c.borrow().1 {
                if ui.selectable_label(axis == ar, name).clicked() {
                    *axis = ar.clone();
                }
            }
        });
        if ui
            .selectable_label(*field == edge, "edge…")
            .on_hover_text("then click a straight or circular edge")
            .clicked()
        {
            *field = edge;
        }
    });
    if matches!(axis, AxisRef::Edge(_)) {
        ui.label(RichText::new(axis_label(axis)).weak().small());
    }
    before != *axis
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // a replay gets its input from its script alone, never from the person at the computer
        if self.shot.is_some() {
            use egui::Event as E;
            raw.focused = true;
            raw.events.retain(|e| !matches!(e, E::Key { .. } | E::Text(_) | E::Paste(_) | E::Copy | E::Cut | E::Ime(_) | E::PointerMoved(_) | E::PointerButton { .. } | E::MouseMoved(_) | E::MouseWheel { .. } | E::PointerGone | E::Touch { .. } | E::Zoom(_) | E::WindowFocused(_)));
        }
        if let Some(ev) = self.script_events.pop_front() {
            raw.events.extend(ev);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.pump();
        self.measure_pump();
        self.stage_on(&ctx);
        self.play_bar(&ctx);
        self.drive_render(&ctx);
        self.mind_card();
        self.drive_shot(&ctx);
        self.autosave();
        self.stay_awake(&ctx);
        // every command to the window asks for another frame, so only when it changes
        let title = self.title();
        if self.titled != title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.titled = title;
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.dirty() && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm = Some(Confirm::Discard(Box::new(|a: &mut App| {
                a.allow_close = a.script.may_close();
                a.saved_revision = a.hist.revision;
                a.recovery.forget();
            })));
        } else if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && !self.script.may_close() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.shortcuts(&ctx);
        if let Some(se) = &mut self.sketch {
            se.settle();
            let gs = se.opts.grid_step;
            se.opts = snap_opts(&self.ui_cfg);
            se.opts.grid_step = gs;
            se.show_grid = self.ui_cfg.sketch_grid;
            if ctx.input(|i| i.modifiers.alt) {
                se.opts.objects = false;
                se.opts.grid = false;
                se.opts.angle = false;
                se.opts.align = false;
            }
        }
        egui::Panel::top("menu")
            .frame(egui::Frame::new().fill(Color32::from_rgb(30, 32, 38)).inner_margin(egui::Margin::symmetric(8, 4)))
            .show(ui, |ui| {
                self.menu(ui);
                if !self.home {
                    ui.add_space(2.0);
                    self.toolbar(ui);
                }
                ui.add_space(2.0);
            });
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        self.free_the_mouse(&ctx);
        self.home_ui.pump(&ctx);
        if self.home {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(28, 30, 35)).inner_margin(egui::Margin::same(18))).show(ui, |ui| self.home_page(ui));
            self.home_windows(&ctx);
        } else {
        if self.ui_cfg.space == Space::Animation && self.sketch.is_none() {
            egui::Panel::bottom("storyboard").exact_size(178.0).show(ui, |ui| self.stage_timeline(ui));
        } else {
            egui::Panel::bottom("timeline").show(ui, |ui| self.timeline(ui));
        }
        egui::Panel::left("browser")
            .default_size(220.0)
            .min_size(180.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.browser(ui));
            });
        egui::Panel::right("inspector")
            .default_size(300.0)
            .min_size(260.0)
            .show(ui, |ui| {
                // as wide as it was left, whatever is in it: the view beside it must not shift
                egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                    if self.sketch.is_some() {
                        self.sketch_panel(ui);
                    } else {
                        match self.ui_cfg.space {
                            Space::Manufacture => self.make_panel(ui),
                            Space::Simulation => {
                                self.simulation_panel(ui);
                            }
                            Space::Generative => self.generative_panel(ui),
                            Space::Render => self.render_panel(ui),
                            Space::Animation => self.stage_panel(ui),
                            Space::Drawing => self.drawing_panel(ui),
                            _ => self.inspector(ui),
                        }
                    }
                });
            });
        egui::CentralPanel::no_frame().show(ui, |ui| if self.sheet_shown() { self.sheet_view(ui) } else { self.stage_view(ui) });
        }
        self.dialog_ui(&ctx);
        self.command_search(&ctx);
        if self.addin_open.is_some() {
            self.addin_window(&ctx);
        }
        self.script_window(&ctx);
        if self.confirm_bake {
            self.bake_window(&ctx);
        }
        if self.versions.is_some() {
            self.versions_window(&ctx);
        }
        self.printing_window(&ctx);
        self.prefs_window(&ctx);
        self.rule_window(&ctx);
        self.convert_window(&ctx);
        self.component_window(&ctx);
        self.boundary_window(&ctx);
        self.parts_window(&ctx);
        self.finder_window(&ctx);
        self.place_bar(&ctx);
        self.motion_window(&ctx);
        self.materials_window(&ctx);
        if self.customize {
            self.customize_window(&ctx);
        }
        self.drive_capture(&ctx);
        if self.show_params {
            self.params_window(&ctx);
        }
        self.configs_window(&ctx);
        if let Some((id, mut name)) = self.renaming.take() {
            let mut keep = true;
            egui::Window::new("Rename feature")
                .collapsible(false)
                .show(&ctx, |ui| {
                    let r = ui.text_edit_singleline(&mut name);
                    r.request_focus();
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.apply(Command::RenameFeature {
                            id,
                            name: name.clone(),
                        });
                        keep = false;
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        keep = false;
                    }
                });
            if keep {
                self.renaming = Some((id, name));
            }
        }
        if let Some(Confirm::Discard(then)) = self.confirm.take() {
            let mut choice = None;
            egui::Modal::new(egui::Id::unique("construct-confirm")).show(&ctx, |ui| {
                ui.heading("Unsaved changes");
                ui.label("Save your changes first?");
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        choice = Some(0);
                    }
                    if ui.button("Discard").clicked() {
                        choice = Some(1);
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(2);
                    }
                });
            });
            match choice {
                Some(0) => {
                    self.save(false);
                    if !self.dirty() {
                        then(self);
                    }
                }
                Some(1) => then(self),
                Some(2) => {}
                _ => self.confirm = Some(Confirm::Discard(then)),
            }
        }
        if self.want != self.scene_rev {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        let field = ctx.memory(|m| m.focused()).filter(|_| ctx.egui_wants_keyboard_input());
        self.typing_in = field.and_then(|id| ctx.read_response(id)).map(|r| r.layer_id);
    }
}

impl App {
    /// Scripted screenshot: waits for the scene, applies the requested state, captures one
    /// frame to PNG and closes. Used to document and check the real UI.
    /// The point a scripted-input target names.
    fn script_point(&self, t: &Target) -> Option<egui::Pos2> {
        // "name@dx,dy": a named place moved by an offset in points
        if let Target::Named(n) = t
            && let Some((name, off)) = n.split_once('@')
        {
            let (dx, dy) = off.split_once(',')?;
            let p = self.script_point(&Target::Named(name.to_string()))?;
            return Some(p + egui::vec2(dx.trim().parse().ok()?, dy.trim().parse().ok()?));
        }
        match t {
            Target::At([x, y]) => Some(egui::pos2(*x, *y)),
            Target::Named(n) => {
                if n == "marker" {
                    return self.tl.marker.map(|r| r.center());
                }
                if let Some(i) = n.strip_prefix("row:").and_then(|i| i.parse::<usize>().ok()) {
                    return self.search_rows.get(i).map(|r| r.center());
                }
                if n.starts_with("sheet:") || n.starts_with("balloon:") || n.starts_with("view:") {
                    return self.sheet_target(n);
                }
                // a point of the design, where it is drawn on screen
                if let Some(w) = n.strip_prefix("world:") {
                    let mut it = w.split(' ').map(|v| v.parse::<f64>());
                    let p = DVec3::new(it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?);
                    let q = self.cam.project(p, self.viewport_size)?;
                    return Some(self.viewport_rect.min + egui::vec2(q.x as f32, q.y as f32));
                }
                if let Some(k) = n.strip_prefix("handle:") {
                    return self.handle_rects.get(k).map(|r| r.center());
                }
                if n == "home" {
                    return self.home_ui.button.map(|r| r.center());
                }
                if let Some(k) = n.strip_prefix("item:") {
                    return self.home_ui.menu_items.get(k).map(|r| r.center());
                }
                if let Some(i) = n.strip_prefix("card:").and_then(|i| i.parse::<usize>().ok()) {
                    return self.home_ui.cards.get(i).map(|(_, r)| r.center());
                }
                if let Some(b) = ["start", "back", "play", "forward", "end"].iter().position(|k| n == k) {
                    return self.tl.buttons.get(b).map(|r| r.center());
                }
                let (k, i) = n.split_once(':')?;
                let i: usize = i.parse().ok()?;
                match k {
                    "cell" => self.tl.cells.get(i).map(|r| r.center()),
                    "gap" => {
                        let y = self.tl.cells.first()?.center().y;
                        let x = self.tl.cells.get(i).map(|r| r.left() + 1.0).or_else(|| self.tl.cells.last().map(|r| r.right() + 4.0))?;
                        Some(egui::pos2(x, y))
                    }
                    _ => None,
                }
            }
        }
    }

    /// The frames of events one scripted step makes (a drag moves in several frames).
    fn script_step(&mut self, step: InputStep) -> Vec<Vec<egui::Event>> {
        use egui::{Event, Key, Modifiers, PointerButton};
        let held = self.script_held;
        let btn = |pos, button, pressed| Event::PointerButton { pos, button, pressed, modifiers: held };
        let pt = |t: &Target| {
            let p = self.script_point(t);
            if p.is_none() {
                eprintln!("scripted input: no such target {t:?}");
            }
            p
        };
        match step.clone() {
            InputStep::Move(t) => {
                let Some(p) = pt(&t) else { return vec![] };
                // glide there in steps, so drags register as motion
                let from = self.script_last;
                self.script_last = p;
                (1..=6).map(|k| vec![Event::PointerMoved(from + (p - from) * (k as f32 / 6.0))]).collect()
            }
            InputStep::Down(t) => {
                let Some(p) = pt(&t) else { return vec![] };
                self.script_last = p;
                vec![vec![Event::PointerMoved(p)], vec![btn(p, PointerButton::Primary, true)]]
            }
            InputStep::Up(t) => {
                let Some(p) = pt(&t) else { return vec![] };
                self.script_last = p;
                vec![vec![Event::PointerMoved(p)], vec![btn(p, PointerButton::Primary, false)], vec![]]
            }
            InputStep::Click(t) | InputStep::Context(t) | InputStep::DoubleClick(t) => {
                let Some(p) = pt(&t) else { return vec![] };
                self.script_last = p;
                let b = if matches!(step, InputStep::Context(_)) { PointerButton::Secondary } else { PointerButton::Primary };
                let mut v = vec![vec![Event::PointerMoved(p)], vec![btn(p, b, true)], vec![btn(p, b, false)]];
                if matches!(step, InputStep::DoubleClick(_)) {
                    v.push(vec![btn(p, b, true)]);
                    v.push(vec![btn(p, b, false)]);
                }
                v.push(vec![]);
                v
            }
            InputStep::Middle(a, b) => {
                let (Some(a), Some(b)) = (pt(&a), pt(&b)) else { return vec![] };
                self.script_last = b;
                let mut v = vec![vec![Event::PointerMoved(a)], vec![btn(a, PointerButton::Middle, true)]];
                v.extend((1..=6).map(|k| vec![Event::PointerMoved(a + (b - a) * (k as f32 / 6.0))]));
                v.extend([vec![btn(b, PointerButton::Middle, false)], vec![]]);
                v
            }
            InputStep::Key(k) => {
                // "Ctrl+S" style: Ctrl (the command key) held with the key
                let (mods, name) = match k.strip_prefix("Ctrl+") {
                    Some(rest) => (Modifiers::COMMAND, rest.to_string()),
                    None => (Modifiers::NONE, k.clone()),
                };
                let Some(key) = Key::from_name(&name) else {
                    eprintln!("scripted input: unknown key {k}");
                    return vec![];
                };
                let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods };
                vec![vec![ev(true)], vec![ev(false)], vec![]]
            }
            InputStep::Hold(k) => {
                let mut m = Modifiers::NONE;
                for part in k.split('+').filter(|p| !p.is_empty()) {
                    m = m | match part {
                        "Shift" => Modifiers::SHIFT,
                        "Ctrl" => Modifiers::CTRL | Modifiers::COMMAND,
                        "Alt" => Modifiers::ALT,
                        _ => {
                            eprintln!("scripted input: unknown modifier {part}");
                            return vec![];
                        }
                    };
                }
                self.script_held = m;
                vec![vec![Event::ModifiersChanged(m)], vec![]]
            }
            InputStep::Text(t) => vec![vec![Event::Text(t)], vec![]],
            InputStep::Replace(t) => {
                let all = |pressed| Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND };
                vec![vec![all(true)], vec![all(false)], vec![Event::Text(t)], vec![]]
            }
            InputStep::Tool(k) => {
                // the file window cannot be driven, so the file is named here
                match k.strip_prefix("derive ") {
                    Some(p) => self.derive_from(Path::new(p)),
                    None => self.run_tool(&k),
                }
                vec![vec![]]
            }
            InputStep::Scroll(by) => {
                let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, by), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE };
                // the panel glides to its place over some frames
                std::iter::once(vec![wheel]).chain((0..30).map(|_| vec![])).collect()
            }
            InputStep::Wait(n) => (0..n).map(|_| vec![]).collect(),
            InputStep::Pause(ms) => {
                self.script_resume = Some(Instant::now() + std::time::Duration::from_millis(ms));
                vec![vec![]]
            }
            InputStep::LoseCard => {
                if let Some(rs) = &self.wgpu {
                    rs.device.destroy();
                }
                vec![vec![]]
            }
            InputStep::Solve(s) => {
                self.script_resume = Some(Instant::now() + std::time::Duration::from_secs(s));
                self.script_solving = true;
                vec![vec![]]
            }
        }
    }

    fn drive_shot(&mut self, ctx: &egui::Context) {
        let Some(shot) = &mut self.shot else { return };
        ctx.request_repaint();
        // capture result?
        let img = shot.image.lock().ok().and_then(|mut g| g.take());
        if let Some(img) = img {
            let path = shot.path.clone();
            let r = (|| -> Result<(), String> {
                let f = std::fs::File::create(&path).map_err(|e| e.to_string())?;
                let mut enc = png::Encoder::new(
                    std::io::BufWriter::new(f),
                    img.resolution()[0] as u32,
                    img.resolution()[1] as u32,
                );
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut w = enc.write_header().map_err(|e| e.to_string())?;
                let bytes: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_array()).collect();
                w.write_image_data(&bytes).map_err(|e| e.to_string())
            })();
            match r {
                Ok(()) => {
                    println!("screenshot written to {}", path.display());
                    // what the scripted input did to the design, for the test to check
                    let names: Vec<String> = self.doc.features.iter().map(|f| if f.suppressed { format!("~{}", f.name) } else { f.name.clone() }).collect();
                    let looks = |id: &BodyId| (self.doc.body_appearance.get(id).map(|c| c.map(|v| (v * 255.0).round() as u8)), self.doc.body_finishes.get(id), self.doc.body_textures.get(id));
                    self.print_analysis();
                    println!("props: {:?}", self.doc.body_properties.iter().map(|(b, p)| (b.to_string(), p)).collect::<Vec<_>>());
                    println!("looks: {:?}", self.doc.body_appearance.keys().map(|k| (k.to_string(), looks(k))).collect::<Vec<_>>());
                    println!("timeline: {names:?} marker {:?} undo steps {}", self.doc.rollback, self.hist.undo_len());
                    println!("play: {:?}", self.play.as_ref().map(|p| (p.joint, p.from, p.to, p.round)));
                    self.motion_report();
                    self.stage_report();
                    println!("plate: {:?}", self.plate.as_ref().map(|p| p.parts.iter().map(|x| &x.0).collect::<Vec<_>>()));
                    println!("rule: {:?} mine {:?}", self.doc.sheet_rule, self.ui_cfg.sheet_rules);
                    println!("print: {:?} nozzle {} profiles {:?}", self.ui_cfg.print_profile, self.print_settings.nozzle_temp, self.ui_cfg.print_profiles.iter().map(|p| (&p.name, p.settings.nozzle_temp)).collect::<Vec<_>>());
                    println!("dialog: {}", self.dialog.as_ref().map(|d| serde_json::to_string(&d.kind).unwrap_or_default()).unwrap_or_else(|| "none".into()));
                    if matches!(self.ui_cfg.space, Space::Simulation | Space::Generative) {
                        self.sim_report();
                    }
                    self.measure_report();
                    if self.ui_cfg.space == Space::Drawing {
                        self.sheet_report();
                    }
                    println!("view: from {:.3} units {} scale {}", self.cam.eye_dir(), self.doc.units.symbol(), ctx.zoom_factor());
                    println!("faces: {:?}", self.doc.face_looks.iter().map(|(b, f)| (b.to_string(), f.iter().map(|(n, l)| (n, l.rgb.map(|v| (v * 255.0).round() as u8), l.surface.metal)).collect::<Vec<_>>())).collect::<Vec<_>>());
                    println!("parts: {:?}", self.doc.extra_parts);
                    if let Some(se) = &self.sketch {
                        println!("sketch: {} points, {:?} said {:?}", se.sketch.points.len(), se.sketch.curves.iter().map(|c| &c.geom).collect::<Vec<_>>(), se.message);
                    }
                    println!("planes: points {:?} {:?} sketches on {:?} drawing one {}", self.scene.iter().flat_map(|s| s.points.iter()).map(|(f, p)| (f.0, [p.x, p.y, p.z].map(|v| (v * 1e4).round() / 1e4))).collect::<Vec<_>>(), self.scene.iter().flat_map(|s| shown_planes(s, &self.doc, self.home_planes())).map(|(p, f)| (plane_label(&p), f.origin.to_array())).collect::<Vec<_>>(), self.doc.features.iter().filter_map(|f| if let FeatureKind::Sketch { plane, .. } = &f.kind { Some(plane_label(plane)) } else { None }).collect::<Vec<_>>(), self.sketch.is_some());
                    println!("derived: {:?} params {:?}", self.derived, self.doc.params.params.iter().map(|p| format!("{} = {} ({})", p.name, p.expr, p.comment)).collect::<Vec<_>>());
                    println!("materials: {:?} {:?} known {:?}", self.doc.materials.iter().map(|m| (&m.name, m.density, m.expansion, &m.like)).collect::<Vec<_>>(), self.doc.body_materials, self.ui_cfg.materials.iter().map(|m| &m.name).collect::<Vec<_>>());
                    println!("components: {:?}", self.doc.components.iter().map(|c| format!("{} in [{}] {:?} {} {:?}", c.name, c.parent, c.bodies.iter().map(|b| b.to_string()).collect::<Vec<_>>(), c.part_number, c.properties.iter().map(|p| (&p.name, &p.value, p.listed)).collect::<Vec<_>>())).collect::<Vec<_>>());
                    println!("shown: {:?} selected {}", self.scene.iter().flat_map(|s| &s.bodies).filter(|b| b.visible).map(|b| b.id.to_string()).collect::<Vec<_>>(), self.sel.len());
                    println!("picked: {:?}", self.sel.iter().map(|s| match s {
                        Sel::Face { body, name, .. } => format!("face {body} {name}"),
                        Sel::Edge { body, name, .. } => format!("edge {body} {name}"),
                        Sel::Body(b) => format!("body {b}"),
                        Sel::Feature(f) => format!("feature {f}"),
                        Sel::Sketched { sketch, part } => format!("{part:?} of {sketch}"),
                        Sel::Vertex { edge, at } => format!("vertex {} {at}", edge.body),
                    }).collect::<Vec<_>>());
                    println!("waiting: {:?}", self.waiting.as_ref().map(|w| &w.1));
                    for b in self.scene.iter().flat_map(|s| &s.bodies) {
                        if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind {
                            println!("body {}: volume {:.3}", b.id, m.volume);
                        }
                        if let SceneBodyKind::Sheet { area, .. } = &b.kind {
                            println!("body {}: area {area:.3}", b.id);
                        }
                    }
                    println!("workspace: {}", self.ui_cfg.space.label());
                    println!("home: shown {} open {:?} recent {:?}", self.home, self.path.as_ref().and_then(|p| p.file_name()), self.home_ui.recent.items.iter().map(|r| r.path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()).collect::<Vec<_>>());
                }
                Err(e) => eprintln!("screenshot failed: {e}"),
            }
            self.allow_close = true;
            self.saved_revision = self.hist.revision;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // a playing joint is never done; what is on screen will do
        if self.scene.is_none() || (self.want != self.scene_rev && self.play.is_none() && !self.motion.runs()) {
            return;
        }
        if shot.frames == 30 {
            if let Some(id) = shot.edit.take() {
                self.edit_feature(FeatureId(id));
            }
            let shot = self.shot.as_mut().unwrap();
            if let Some(t) = shot.tool.take() {
                let make = shot.make;
                self.start_tool(&t);
                let _ = make;
            }
            let shot = self.shot.as_mut().unwrap();
            if let Some(st) = shot.style.take() {
                self.ui_cfg.visual_style = st;
            }
            if shot.zebra {
                self.ui_cfg.zebra = true;
            }
            if let Some(a) = shot.analysis.take() {
                self.ui_cfg.analysis = a;
            }
            if let Some(w) = shot.window.take() {
                self.win_start = Some(w);
            }
            if let Some(sp) = shot.space.take() {
                // "mill" opens Manufacture on its subtractive tab
                let key = if sp == "mill" { "manufacture" } else { sp.as_str() };
                if let Some(s) = Space::ALL.into_iter().find(|s| s.key() == key) {
                    self.ui_cfg.space = s;
                }
                if sp == "mill" {
                    self.camlib.tab = 1;
                    self.camlib.selected = Some(4);
                }
            }
            let shot = self.shot.as_mut().unwrap();
            if let Some(t) = shot.sketch_tool.take()
                && let Some(se) = &mut self.sketch
                && let Some((tool, ..)) = Tool::ALL.iter().find(|(_, l, _)| l.to_lowercase() == t.to_lowercase())
            {
                se.tool = *tool;
            }
            let shot = self.shot.as_mut().unwrap();
            if let Some(q) = &shot.render {
                // the Render workspace now; the render a few frames later, once its panels
                // have settled the viewport's size
                self.ui_cfg.space = Space::Render;
                if let Some(i) = construct_render::QUALITY.iter().position(|(n, _)| n.eq_ignore_ascii_case(q)) {
                    self.raytrace.quality = i;
                }
            }
            let shot = self.shot.as_mut().unwrap();
            if let Some(p) = shot.radial.take() {
                self.radial = Some(p);
                self.last_tool = Some("fillet");
            }
            let shot = self.shot.as_mut().unwrap();
            if shot.make {
                self.ui_cfg.space = Space::Manufacture;
                self.overhang_view = true;
            }
            if shot.select_body
                && let Some(b) = self
                    .scene
                    .as_ref()
                    .and_then(|s| s.bodies.first())
                    .map(|b| b.id)
            {
                self.sel = vec![Sel::Body(b)];
            }
        }
        let shot = self.shot.as_mut().unwrap();
        if shot.frames <= 20 {
            shot.input_ready = true;
        }
        // scripted input: one step a frame, each once the model has caught up
        if self.script_solving && !self.solving() && self.sim_rx.is_none() {
            (self.script_solving, self.script_resume) = (false, None);
        }
        let shot = self.shot.as_mut().unwrap();
        let paused = self.script_resume.is_some_and(|t| Instant::now() < t);
        if shot.input_ready && self.script_events.is_empty() && !shot.input.is_empty() && !paused {
            let step = shot.input.remove(0);
            shot.frames = shot.frames.max(15);
            let events = self.script_step(step);
            self.script_events.extend(events);
        }
        let shot = self.shot.as_mut().unwrap();
        if !shot.input.is_empty() || !self.script_events.is_empty() {
            shot.frames = shot.frames.max(15);
        }
        if shot.frames == 25
            && shot.render.take().is_some()
        {
            self.start_render(ctx);
        }
        // a render with a sample target is waited for
        let waiting = self.raytrace.session.as_ref().is_some_and(|s| s.running && s.target.is_some());
        let shot = self.shot.as_mut().unwrap();
        if waiting {
            shot.frames = shot.frames.max(2);
        } else if shot.frames > 0 {
            shot.frames -= 1;
        } else if !shot.requested {
            shot.requested = true;
            let slot = shot.image.clone();
            let c2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                if let Ok(mut g) = slot.lock() {
                    *g = Some(img);
                }
                c2.request_repaint();
            });
        }
    }
}

/// The app's look: a calm dark theme with a blue accent, rounded controls and soft shadows.
fn apply_style(ctx: &egui::Context) {
    // drawn for a dark window; following a light system theme leaves half of it white
    ctx.set_theme(egui::Theme::Dark);
    let mut style = (*ctx.global_style()).clone();
    let mut v = egui::Visuals::dark();
    let rgb = Color32::from_rgb;
    v.panel_fill = rgb(34, 36, 42);
    v.window_fill = rgb(40, 43, 50);
    v.extreme_bg_color = rgb(24, 26, 31);
    v.faint_bg_color = rgb(39, 42, 49);
    v.selection.bg_fill = rgb(0, 112, 196);
    v.selection.stroke = egui::Stroke::new(1.0, rgb(200, 228, 255));
    v.hyperlink_color = rgb(100, 180, 255);
    v.window_stroke = egui::Stroke::new(1.0, rgb(60, 64, 74));
    v.window_corner_radius = egui::CornerRadius::same(8);
    v.menu_corner_radius = egui::CornerRadius::same(6);
    v.window_shadow = egui::epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(110) };
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(100) };
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = rgb(34, 36, 42);
    w.noninteractive.bg_stroke = egui::Stroke::new(1.0, rgb(52, 56, 64));
    w.noninteractive.fg_stroke = egui::Stroke::new(1.0, rgb(196, 202, 212));
    for (st, bg, fg) in [
        (&mut w.inactive, rgb(48, 51, 59), rgb(214, 219, 228)),
        (&mut w.hovered, rgb(62, 67, 78), rgb(240, 243, 248)),
        (&mut w.active, rgb(0, 104, 184), rgb(255, 255, 255)),
        (&mut w.open, rgb(56, 60, 70), rgb(240, 243, 248)),
    ] {
        st.bg_fill = bg;
        st.weak_bg_fill = bg;
        st.fg_stroke = egui::Stroke::new(1.0, fg);
        st.corner_radius = egui::CornerRadius::same(4);
    }
    w.inactive.bg_stroke = egui::Stroke::new(1.0, rgb(60, 64, 74));
    w.hovered.bg_stroke = egui::Stroke::new(1.0, rgb(90, 140, 200));
    style.visuals = v;
    style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    style.spacing.button_padding = egui::vec2(8.0, 3.0);
    style.spacing.menu_margin = egui::Margin::same(6);
    style.spacing.window_margin = egui::Margin::same(10);
    style.spacing.interact_size.y = 22.0;
    use egui::{FontId, TextStyle};
    style.text_styles.insert(TextStyle::Heading, FontId::proportional(17.0));
    style.text_styles.insert(TextStyle::Body, FontId::proportional(13.5));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(13.5));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(11.0));
    ctx.set_global_style(style);
}

/// The viewport backdrop: 0 dark studio gradient, 1 light studio gradient, 2 flat.
/// The colours of a background, at the top and at the bottom.
fn background(kind: u8) -> (Color32, Color32) {
    match kind {
        1 => (Color32::from_rgb(232, 236, 242), Color32::from_rgb(178, 188, 202)),
        2 => (Color32::from_rgb(38, 40, 46), Color32::from_rgb(38, 40, 46)),
        _ => (Color32::from_rgb(62, 67, 78), Color32::from_rgb(24, 26, 31)),
    }
}

fn paint_background(p: &egui::Painter, rect: egui::Rect, kind: u8) {
    let (top, bottom) = background(kind);
    let mut m = egui::Mesh::default();
    m.colored_vertex(rect.left_top(), top);
    m.colored_vertex(rect.right_top(), top);
    m.colored_vertex(rect.right_bottom(), bottom);
    m.colored_vertex(rect.left_bottom(), bottom);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(egui::Shape::mesh(m));
}

/// A toolbar button: a hand-drawn icon (and optionally its name), highlighted when active.
/// How wide a tool's button is: as its name needs, where names are shown.
fn tool_width(ui: &egui::Ui, key: &str, label: bool) -> f32 {
    if !label {
        return 34.0;
    }
    let name = crate::workspace::tool(key).map_or("", |t| t.label);
    let wide = ui.painter().layout_no_wrap(name.to_string(), egui::FontId::proportional(10.0), Color32::WHITE).size().x;
    (wide + 6.0).ceil().max(52.0)
}

fn tool_button(ui: &mut egui::Ui, key: &str, enabled: bool, active: bool, label: bool) -> egui::Response {
    let t = crate::workspace::tool(key);
    let size = egui::vec2(tool_width(ui, key, label), if label { 46.0 } else { 34.0 });
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let p = ui.painter();
    if active {
        p.rect_filled(rect, 5.0, Color32::from_rgb(0, 92, 160));
    } else if enabled && resp.is_pointer_button_down_on() {
        p.rect_filled(rect, 5.0, Color32::from_rgb(70, 76, 90));
    } else if enabled && resp.hovered() {
        p.rect_filled(rect, 5.0, Color32::from_rgb(56, 61, 72));
        p.rect_stroke(rect, 5.0, egui::Stroke::new(1.0, Color32::from_rgb(78, 120, 170)), egui::StrokeKind::Inside);
    }
    let ir = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.min.y + 17.0), egui::vec2(26.0, 26.0));
    let mut pp = p.clone();
    if !enabled {
        pp.set_opacity(0.35);
    }
    crate::icons::paint(&pp, ir, key);
    if label && let Some(t) = t {
        pp.text(egui::pos2(rect.center().x, rect.max.y - 7.0), egui::Align2::CENTER_CENTER, t.label, egui::FontId::proportional(10.0), Color32::from_rgb(196, 202, 212));
    }
    match t {
        Some(t) => resp.on_hover_ui(|ui| {
            ui.strong(t.label);
            ui.label(t.tip);
            if !enabled {
                ui.label(RichText::new("Finish the sketch or dialog first.").small().weak());
            }
        }),
        None => resp,
    }
}

enum MenuRow {
    None,
    Run,
    Pin,
}

/// A dropdown row: icon, name, and a pin that puts the tool on (or takes it off) the toolbar.
fn menu_row(ui: &mut egui::Ui, key: &str, pinned: bool, enabled: bool) -> MenuRow {
    let Some(t) = crate::workspace::tool(key) else { return MenuRow::None };
    let w = ui.available_width().max(250.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 28.0), egui::Sense::click());
    let pin_rect = egui::Rect::from_min_max(egui::pos2(rect.max.x - 28.0, rect.min.y), rect.max);
    let pin = ui.interact(pin_rect, resp.id.with("pin"), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() || pin.hovered() {
        p.rect_filled(rect, 4.0, Color32::from_rgb(56, 62, 74));
    }
    let mut pp = p.clone();
    if !enabled {
        pp.set_opacity(0.4);
    }
    crate::icons::paint(&pp, egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 3.0), egui::vec2(22.0, 22.0)), key);
    pp.text(rect.min + egui::vec2(36.0, 14.0), egui::Align2::LEFT_CENTER, t.label, egui::FontId::proportional(13.0), Color32::from_rgb(226, 230, 238));
    // the pin
    let c = pin_rect.center();
    let col = if pinned { Color32::from_rgb(80, 170, 255) } else if pin.hovered() { Color32::from_rgb(180, 186, 198) } else { Color32::from_rgb(92, 98, 112) };
    p.circle(c + egui::vec2(0.0, -3.0), 4.0, if pinned { col } else { Color32::TRANSPARENT }, egui::Stroke::new(1.4, col));
    p.line_segment([c + egui::vec2(0.0, 1.0), c + egui::vec2(0.0, 8.0)], egui::Stroke::new(1.4, col));
    let pin = pin.on_hover_text(if pinned { "Unpin from the toolbar" } else { "Pin to the toolbar" });
    if pin.clicked() {
        return MenuRow::Pin;
    }
    let resp = resp.on_hover_text(t.tip);
    if resp.clicked() && enabled {
        return MenuRow::Run;
    }
    MenuRow::None
}

fn snap_opts(c: &crate::workspace::UiSettings) -> construct_sketch::snap::SnapOpts {
    construct_sketch::snap::SnapOpts {
        objects: c.snap_objects,
        grid: c.snap_grid,
        angle: c.snap_angle,
        align: c.snap_align,
        angle_step_deg: c.angle_step,
        ..Default::default()
    }
}

/// A normal per triangle corner that never smooths across a face boundary. The kernel's
/// mesh shares vertices between faces, so a cylinder's rim vertex carries the side's normal
/// and the flat cap shaded from it shows a fan of false gradients. Each corner keeps the
/// kernel's (analytic) normal when it agrees with its own face's local surface, and takes the
/// face-local average of triangle normals otherwise.
fn face_normals(m: &construct_geom::BodyMesh) -> Vec<[f32; 3]> {
    use glam::Vec3;
    let p = |k: u32| Vec3::from(m.positions[k as usize]);
    // nearly every vertex is of one face: its sum is with the vertex, those of others apart
    let mut own = vec![(u32::MAX, Vec3::ZERO); m.positions.len()];
    let mut acc: std::collections::HashMap<(u32, u32), Vec3> = std::collections::HashMap::new();
    for (ti, t) in m.indices.chunks_exact(3).enumerate() {
        let f = m.tri_face.get(ti).copied().unwrap_or(0);
        let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])); // area-weighted
        for k in t {
            let o = &mut own[*k as usize];
            if o.0 == u32::MAX || o.0 == f {
                *o = (f, o.1 + n);
            } else {
                *acc.entry((*k, f)).or_insert(Vec3::ZERO) += n;
            }
        }
    }
    let cos_limit = 35f32.to_radians().cos();
    let mut out = vec![[0.0; 3]; m.indices.len() / 3 * 3];
    construct_mesh::groups::in_pieces(&mut out, 3, |from, some| {
        for (c, to) in some.iter_mut().enumerate() {
            let k = &m.indices[from + c];
            let f = m.tri_face.get((from + c) / 3).copied().unwrap_or(0);
            let o = own[*k as usize];
            let local = if o.0 == f { o.1 } else { acc.get(&(*k, f)).copied().unwrap_or(Vec3::Z) }.normalize_or_zero();
            let orig = m.normals.get(*k as usize).map(|n| Vec3::from(*n)).unwrap_or(local);
            let n = if local == Vec3::ZERO || orig.dot(local).abs() >= cos_limit { orig } else { local };
            *to = n.to_array();
        }
    });
    out
}

/// Which of a mesh's edges have faces on their two sides turned by more than `angle` from each
/// other. An edge with a face on one side only counts as a fold.
fn fold_edges(m: &construct_geom::BodyMesh, angle: f64) -> Vec<bool> {
    type End = [i32; 3];
    // places equal to within rounding get the same key
    let grid = m.positions.iter().flatten().fold(0f32, |a, v| a.max(v.abs())).max(1e-6) * 1e-6;
    let key = |a: [f32; 3], b: [f32; 3]| -> (End, End) {
        let (a, b) = (a.map(|v| (v / grid).round() as i32), b.map(|v| (v / grid).round() as i32));
        if a < b { (a, b) } else { (b, a) }
    };
    let mut sides: std::collections::HashMap<(End, End), (DVec3, Option<DVec3>)> = std::collections::HashMap::with_capacity(m.indices.len() / 2);
    for t in m.indices.chunks_exact(3) {
        let q = [0, 1, 2].map(|i| m.positions[t[i] as usize]);
        let p = q.map(|v| DVec3::from(v.map(|x| x as f64)));
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        for i in 0..3 {
            sides.entry(key(q[i], q[(i + 1) % 3])).and_modify(|s| s.1 = Some(n)).or_insert((n, None));
        }
    }
    let limit = angle.cos();
    m.edges
        .iter()
        .map(|(_, pts)| match (pts.first(), pts.last()) {
            (Some(a), Some(b)) => sides.get(&key(*a, *b)).is_some_and(|(n, k)| k.is_none_or(|k| n.dot(k) <= limit)),
            _ => false,
        })
        .collect()
}

/// Where a canvas handle's drag began.
#[derive(Clone)]
struct HandleDrag {
    key: String,
    base: DVec3,
    dir: DVec3,
    /// Rotation handles: where 0° is, from `base`.
    side: DVec3,
    v0: f64,
    t0: f64,
}

/// The angle in degrees (-180 to 180) about `axis` through `centre`, from the direction
/// `side`, of the point where the ray `o + s * v` meets the ring's plane. None when the plane is
/// seen edge on or lies behind.
fn ring_angle(centre: DVec3, axis: DVec3, side: DVec3, o: DVec3, v: DVec3) -> Option<f64> {
    let den = v.dot(axis);
    if den.abs() < 0.05 {
        return None;
    }
    let s = (centre - o).dot(axis) / den;
    if s < 0.0 {
        return None;
    }
    let q = o + v * s - centre;
    let x = side.normalize_or_zero();
    let (a, b) = (q.dot(x), q.dot(axis.cross(x)));
    (a.hypot(b) > 1e-9).then(|| b.atan2(a).to_degrees())
}

/// `angle` by whole turns to the one nearest `near`, in whole degrees.
fn nearest_turn(angle: f64, near: f64) -> f64 {
    let r = (angle + 360.0 * ((near - angle) / 360.0).round()).round();
    // no "-0"
    if r == 0.0 { 0.0 } else { r }
}

/// The parameter along the line `base + t * dir` (unit dir) of its point nearest the ray
/// `o + s * v`; None when they are parallel.
fn line_param_nearest_ray(base: DVec3, dir: DVec3, o: DVec3, v: DVec3) -> Option<f64> {
    let w0 = base - o;
    let (a, b, c, d, e) = (dir.dot(dir), dir.dot(v), v.dot(v), dir.dot(w0), v.dot(w0));
    let den = a * c - b * b;
    (den.abs() > 1e-12).then(|| (b * e - c * d) / den)
}

/// Dragged lengths in whole tenths of a millimetre, whole millimetres beyond 50.
fn snap_length(v: f64) -> f64 {
    let step = if v.abs() > 50.0 { 1.0 } else { 0.1 };
    let r = (v / step).round() * step;
    // no "-0"
    if r == 0.0 { 0.0 } else { r }
}

/// The reading directions (right, up) of the label on the view cube's wall with outward normal
/// `n`, as seen from outside: right x up = n.
fn cube_label_axes(n: DVec3) -> (DVec3, DVec3) {
    let up = if n.z > 0.5 {
        DVec3::Y
    } else if n.z < -0.5 {
        DVec3::NEG_Y
    } else {
        DVec3::Z
    };
    (up.cross(n), up)
}

/// The strokes of a view cube label, centred, in the wall's units (the wall spans -1..1 each
/// way). Strokes rather than font glyphs: they stay sharp at this size however they are skewed.
fn cube_label_strokes(text: &str) -> Vec<Vec<[f32; 2]>> {
    const H: f32 = 0.42; // capital height
    const GAP: f32 = 0.11;
    let glyphs: Vec<(f32, &[&[[f32; 2]]])> = text.chars().map(cube_glyph).collect();
    let total: f32 = glyphs.iter().map(|g| g.0 * H).sum::<f32>() + GAP * (glyphs.len().max(1) - 1) as f32;
    let fit = (1.7 / total).min(1.0); // a long word shrinks to stay on its wall
    let mut x = -total / 2.0;
    let mut out = Vec::new();
    for (w, lines) in glyphs {
        for l in lines {
            out.push(l.iter().map(|[a, b]| [(x + a * w * H) * fit, (b - 0.5) * H * fit]).collect());
        }
        x += w * H + GAP;
    }
    out
}

/// A capital letter as strokes in a unit box, and its width over its height.
fn cube_glyph(c: char) -> (f32, &'static [&'static [[f32; 2]]]) {
    match c {
        'A' => (0.66, &[&[[0.0, 0.0], [0.5, 1.0], [1.0, 0.0]], &[[0.19, 0.38], [0.81, 0.38]]]),
        'B' => (0.56, &[&[[0.0, 0.0], [0.0, 1.0], [0.65, 1.0], [0.92, 0.9], [0.92, 0.64], [0.65, 0.53], [0.0, 0.53]], &[[0.65, 0.53], [1.0, 0.4], [1.0, 0.12], [0.7, 0.0], [0.0, 0.0]]]),
        'C' => (0.6, &[&[[1.0, 0.82], [0.75, 1.0], [0.3, 1.0], [0.0, 0.75], [0.0, 0.25], [0.3, 0.0], [0.75, 0.0], [1.0, 0.18]]]),
        'E' => (0.5, &[&[[1.0, 1.0], [0.0, 1.0], [0.0, 0.0], [1.0, 0.0]], &[[0.0, 0.52], [0.85, 0.52]]]),
        'F' => (0.5, &[&[[1.0, 1.0], [0.0, 1.0], [0.0, 0.0]], &[[0.0, 0.5], [0.85, 0.5]]]),
        'G' => (0.64, &[&[[1.0, 0.82], [0.75, 1.0], [0.3, 1.0], [0.0, 0.75], [0.0, 0.25], [0.3, 0.0], [0.75, 0.0], [1.0, 0.18], [1.0, 0.46], [0.58, 0.46]]]),
        'H' => (0.6, &[&[[0.0, 0.0], [0.0, 1.0]], &[[1.0, 0.0], [1.0, 1.0]], &[[0.0, 0.52], [1.0, 0.52]]]),
        'I' => (0.0, &[&[[0.0, 0.0], [0.0, 1.0]]]),
        'K' => (0.58, &[&[[0.0, 0.0], [0.0, 1.0]], &[[1.0, 1.0], [0.0, 0.36]], &[[0.32, 0.57], [1.0, 0.0]]]),
        'L' => (0.48, &[&[[0.0, 1.0], [0.0, 0.0], [1.0, 0.0]]]),
        'M' => (0.74, &[&[[0.0, 0.0], [0.0, 1.0], [0.5, 0.25], [1.0, 1.0], [1.0, 0.0]]]),
        'N' => (0.62, &[&[[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]]]),
        'O' => (0.68, &[&[[0.3, 0.0], [0.0, 0.25], [0.0, 0.75], [0.3, 1.0], [0.7, 1.0], [1.0, 0.75], [1.0, 0.25], [0.7, 0.0], [0.3, 0.0]]]),
        'P' => (0.54, &[&[[0.0, 0.0], [0.0, 1.0], [0.68, 1.0], [1.0, 0.87], [1.0, 0.6], [0.68, 0.46], [0.0, 0.46]]]),
        'R' => (0.56, &[&[[0.0, 0.0], [0.0, 1.0], [0.68, 1.0], [1.0, 0.87], [1.0, 0.62], [0.68, 0.49], [0.0, 0.49]], &[[0.55, 0.49], [1.0, 0.0]]]),
        'T' => (0.56, &[&[[0.0, 1.0], [1.0, 1.0]], &[[0.5, 1.0], [0.5, 0.0]]]),
        _ => (0.3, &[]),
    }
}

/// The largest flat inner wall a Shell feature made: a face new in `fid` that looks away from an
/// original face one wall `thickness` behind it (which the rim round an opening does not).
fn shell_inner_wall(sc: &Scene, body: BodyId, fid: FeatureId, thickness: f64) -> Option<(DVec3, DVec3)> {
    let b = sc.bodies.iter().find(|b| b.id == body)?;
    let tag = format!("{fid}:");
    let info: Vec<(bool, f64, DVec3, DVec3)> = (0..b.face_names.len())
        .filter_map(|i| face_area_centre_normal(&b.mesh, i as u32).map(|(a, c, n)| (b.face_names[i].starts_with(&tag), a, c, n)))
        .collect();
    let mut best: Option<(f64, DVec3, DVec3)> = None;
    for &(_, area, c, n) in info.iter().filter(|f| f.0) {
        let backed = info.iter().any(|&(new, _, c2, n2)| !new && n2.dot(n) < -0.999 && ((c - c2).dot(n) - thickness).abs() < 1e-3 * (1.0 + thickness));
        if backed && best.is_none_or(|x| area > x.0) {
            best = Some((area, c, n));
        }
    }
    best.map(|(_, c, n)| (c, n))
}

/// A named face's area-weighted centre and outward normal in a scene.
fn face_centre_normal(sc: &Scene, body: BodyId, name: &str) -> Option<(DVec3, DVec3)> {
    let b = sc.bodies.iter().find(|b| b.id == body)?;
    let fi = b.face_names.iter().position(|n| n == name)? as u32;
    face_area_centre_normal(&b.mesh, fi).map(|(_, c, n)| (c, n))
}

/// The area, area-weighted centre and mean outward normal of face `fi` of a body mesh.
fn face_area_centre_normal(m: &construct_geom::BodyMesh, fi: u32) -> Option<(f64, DVec3, DVec3)> {
    let (mut c, mut n, mut area) = (DVec3::ZERO, DVec3::ZERO, 0.0);
    for (ti, t) in m.indices.chunks_exact(3).enumerate() {
        if m.tri_face.get(ti) != Some(&fi) {
            continue;
        }
        let p = |k: u32| DVec3::from(m.positions[k as usize].map(|v| v as f64));
        let (a, bb, cc) = (p(t[0]), p(t[1]), p(t[2]));
        let cr = (bb - a).cross(cc - a);
        let ar = cr.length() * 0.5;
        c += (a + bb + cc) / 3.0 * ar;
        n += cr;
        area += ar;
    }
    (area > 0.0).then(|| (area, c / area, n.normalize_or_zero()))
}

fn fmt_step(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn sketch_icon(t: Tool) -> &'static str {
    match t {
        Tool::Select => "sk_select",
        Tool::Line => "sk_line",
        Tool::Rectangle => "sk_rect",
        Tool::CenterRect => "sk_crect",
        Tool::Circle => "sk_circle",
        Tool::Circle3 => "sk_circle3",
        Tool::Arc => "sk_arc",
        Tool::Arc3 => "sk_arc3",
        Tool::Polygon => "sk_polygon",
        Tool::Slot => "sk_slot",
        Tool::Spline => "sk_spline",
        Tool::ControlSpline => "sk_cpspline",
        Tool::Conic => "sk_conic",
        Tool::Ellipse => "sk_ellipse",
        Tool::EllipseArc => "sk_ellipse_arc",
        Tool::Point => "sk_point",
        Tool::Fillet => "sk_fillet",
        Tool::Chamfer => "sk_chamfer",
        Tool::Trim => "sk_trim",
        Tool::Break => "sk_break",
        Tool::Extend => "sk_extend",
    }
}

/// A small down-pointing triangle at the right end of a dropdown control.
fn caret(p: &egui::Painter, r: egui::Rect) {
    let c = egui::pos2(r.max.x - 11.0, r.center().y + 1.0);
    p.add(egui::Shape::convex_polygon(
        vec![c + egui::vec2(-4.0, -2.5), c + egui::vec2(4.0, -2.5), c + egui::vec2(0.0, 2.5)],
        Color32::from_rgb(170, 178, 192),
        egui::Stroke::NONE,
    ));
}

/// The icon key for a feature kind (timeline, browser).
fn feature_icon(k: &FeatureKind) -> &'static str {
    use construct_model::PrimitiveKind as P;
    match k {
        FeatureKind::Sketch { projected, .. } if projected.iter().any(|p| matches!(p, construct_model::ProjectRef::MeshSection { .. })) => "meshsection",
        FeatureKind::Sketch { .. } => "sketch",
        FeatureKind::Extend { .. } => "extend",
        FeatureKind::Untrim { .. } => "untrim",
        FeatureKind::Blend { .. } => "blend",
        FeatureKind::Ruled { .. } => "ruled",
        FeatureKind::SplitFace { .. } => "splitface",
        FeatureKind::Align { .. } => "align",
        FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionPlaneBy { .. } => "plane",
        FeatureKind::ConstructionAxis { .. } => "axis",
        FeatureKind::ConstructionPoint { .. } => "point",
        FeatureKind::ComponentOrigin { .. } => "component",
        FeatureKind::ConstructionPattern { kind: PatternKind::Mirror { .. }, .. } | FeatureKind::OccurrencePattern { kind: PatternKind::Mirror { .. }, .. } => "mirror",
        FeatureKind::ConstructionPattern { .. } => "planepattern",
        FeatureKind::Primitive { kind, .. } | FeatureKind::SurfacePrimitive { kind, .. } => match kind {
            P::Box { .. } => "box",
            P::Cylinder { .. } => "cylinder",
            P::Sphere { .. } => "sphere",
            P::Cone { .. } => "cone",
            P::Torus { .. } => "torus",
        },
        FeatureKind::Extrude { .. } => "extrude",
        FeatureKind::Revolve { .. } => "revolve",
        FeatureKind::Fillet { .. } => "fillet",
        FeatureKind::Chamfer { .. } => "chamfer",
        FeatureKind::Shell { .. } => "shell",
        FeatureKind::Combine { .. } => "combine",
        FeatureKind::BoundaryFill { .. } => "bfill",
        FeatureKind::Move { .. } => "move",
        FeatureKind::Occurrence { .. } => "occurrence",
        FeatureKind::Mirror { .. } => "mirror",
        FeatureKind::Pattern { .. } | FeatureKind::OccurrencePattern { .. } => "pattern",
        FeatureKind::FeaturePattern { faces: Some(_), .. } => "facepattern",
        FeatureKind::FeatureMirror { faces: Some(_), .. } => "facemirror",
        FeatureKind::FeaturePattern { .. } => "featpattern",
        FeatureKind::FeatureMirror { .. } => "featmirror",
        FeatureKind::SurfaceLoft { .. } => "surf_loft",
        FeatureKind::MeshEdit { op: MeshOp::FaceGroups { .. }, .. } => "facegroups",
        FeatureKind::MeshEdit { op: MeshOp::CombineGroups { .. }, .. } => "combinegroups",
        FeatureKind::MeshEdit { op: MeshOp::DeleteGroups { .. }, .. } => "deletegroups",
        FeatureKind::MeshEdit { op: MeshOp::PlaneCut { .. }, .. } => "meshcut",
        FeatureKind::MeshEdit { op: MeshOp::Lattice { .. }, .. } => "lattice",
        FeatureKind::MeshEdit { .. } => "meshedit",
        FeatureKind::SurfaceSweep { .. } => "surf_sweep",
        FeatureKind::Boss { .. } => "boss",
        FeatureKind::Rest { .. } => "rest",
        FeatureKind::Emboss { .. } => "emboss",
        FeatureKind::Snap { .. } => "snap",
        FeatureKind::Lip { .. } => "lip",
        FeatureKind::GeometricPattern { .. } => "geopattern",
        FeatureKind::Hole { .. } => "hole",
        FeatureKind::Draft { .. } => "draft",
        FeatureKind::Loft { .. } => "loft",
        FeatureKind::Sweep { .. } => "sweep",
        FeatureKind::Coil { .. } => "coil",
        FeatureKind::Thread { .. } => "thread",
        FeatureKind::PressPull { .. } => "presspull",
        FeatureKind::MoveFaces { .. } => "move",
        FeatureKind::DeleteFace { .. } => "deleteface",
        FeatureKind::ReplaceFace { .. } => "replaceface",
        FeatureKind::Split { .. } => "split",
        FeatureKind::SilhouetteSplit { .. } => "silhouette",
        FeatureKind::Scale { .. } => "scale",
        FeatureKind::Rib { web: true, .. } => "web",
        FeatureKind::Rib { .. } => "rib",
        FeatureKind::SurfaceExtrude { .. } => "surf_extrude",
        FeatureKind::SurfaceRevolve { .. } => "surf_revolve",
        FeatureKind::Patch { .. } => "patch",
        FeatureKind::Stitch { .. } => "stitch",
        FeatureKind::Repair { .. } => "repair",
        FeatureKind::ReverseNormal { .. } => "reverse",
        FeatureKind::BoundaryPatch { .. } => "boundary_patch",
        FeatureKind::Trim { .. } => "trim",
        FeatureKind::Unstitch { .. } => "unstitch",
        FeatureKind::Constrain { .. } => "constrain",
        FeatureKind::ContourFlange { .. } => "flange",
        FeatureKind::Unfold { .. } => "unfold",
        FeatureKind::Bend { .. } => "bend",
        FeatureKind::EdgeFlange { .. } => "edge_flange",
        FeatureKind::Rip { .. } => "rip",
        FeatureKind::JoinByBend { .. } => "join_bend",
        FeatureKind::CornerClosure { .. } => "corner",
        FeatureKind::Pipe { .. } => "pipe",
        FeatureKind::Form { .. } => "form",
        FeatureKind::Thicken { .. } => "thicken",
        FeatureKind::Joint { .. } => "joint",
        FeatureKind::OffsetBody { .. } => "offsetbody",
        FeatureKind::OffsetSurface { .. } => "surf_offset",
        FeatureKind::Text { .. } => "text",
        FeatureKind::Base { .. } => "bake",
        FeatureKind::ImportStep { .. } | FeatureKind::ImportMesh { .. } => "import",
        FeatureKind::Derive { .. } => "derive",
        FeatureKind::Insert { .. } => "insert_design",
        FeatureKind::Custom { .. } => "custom",
        FeatureKind::MeshToBrep { .. } => "mesh2brep",
    }
}

const HOME_CARD: egui::Vec2 = egui::vec2(232.0, 206.0);
const THUMB_W: usize = 464;
const THUMB_H: usize = 290;

enum Thumb {
    /// Being drawn in the background.
    Busy,
    Ready(egui::TextureHandle),
    Failed,
}

/// The Home page's state: the recent list, thumbnail textures and background thumbnail work.
struct HomeUi {
    recent: crate::home::RecentList,
    dir: Option<PathBuf>,
    thumbs: std::collections::HashMap<PathBuf, Thumb>,
    tx: std::sync::mpsc::Sender<(PathBuf, Result<(), String>)>,
    rx: std::sync::mpsc::Receiver<(PathBuf, Result<(), String>)>,
    /// One background thumbnail at a time; the rest wait here.
    queue: Vec<PathBuf>,
    running: bool,
    search: String,
    selected: Option<PathBuf>,
    renaming: Option<(PathBuf, String, Option<String>)>,
    /// Card rectangles drawn this frame (scripted input targets "card:N").
    cards: Vec<(PathBuf, egui::Rect)>,
    button: Option<egui::Rect>,
    /// Right-click menu items as last drawn (scripted input targets "item:KEY").
    menu_items: std::collections::HashMap<&'static str, egui::Rect>,
}

impl HomeUi {
    fn new(dir: Option<PathBuf>) -> HomeUi {
        let recent = dir.as_deref().map(crate::home::RecentList::load).unwrap_or_default();
        let (tx, rx) = std::sync::mpsc::channel();
        HomeUi { recent, dir, thumbs: Default::default(), tx, rx, queue: vec![], running: false, search: String::new(), selected: None, renaming: None, cards: vec![], button: None, menu_items: Default::default() }
    }

    fn save(&self) {
        if let Some(d) = &self.dir {
            let _ = self.recent.save(d);
        }
    }

    /// A design was opened or saved.
    fn used(&mut self, p: &Path, name: &str) {
        self.recent.touch(p, name);
        self.save();
    }

    fn renamed(&mut self, from: &Path, to: &Path) {
        self.recent.renamed(from, to);
        self.save();
        if let Some(d) = &self.dir {
            let (a, b) = (crate::home::thumb_path(d, from), crate::home::thumb_path(d, to));
            let _ = std::fs::rename(a, b);
        }
        self.thumbs.remove(from);
        self.thumbs.remove(to);
        if self.selected.as_deref() == Some(from) {
            self.selected = Some(to.to_path_buf());
        }
    }

    fn busy(&self, p: &Path) -> bool {
        matches!(self.thumbs.get(p), Some(Thumb::Busy))
    }

    /// A design's picture: from the cache when fresh, else drawn in the background.
    fn thumb(&mut self, ctx: &egui::Context, p: &Path) -> Option<egui::TextureHandle> {
        match self.thumbs.get(p) {
            Some(Thumb::Ready(t)) => return Some(t.clone()),
            Some(Thumb::Busy) | Some(Thumb::Failed) => return None,
            None => {}
        }
        let dir = self.dir.clone()?;
        let tp = crate::home::thumb_path(&dir, p);
        if crate::home::thumb_fresh(&tp, p)
            && let Some(img) = load_png(&tp)
        {
            let t = ctx.load_texture(format!("thumb:{}", p.display()), img, egui::TextureOptions::LINEAR);
            self.thumbs.insert(p.to_path_buf(), Thumb::Ready(t.clone()));
            return Some(t);
        }
        self.thumbs.insert(p.to_path_buf(), Thumb::Busy);
        self.queue.push(p.to_path_buf());
        None
    }

    /// A thumbnail from meshes already prepared (just saved): drawn in the background.
    fn thumb_from_meshes(&mut self, p: &Path, setup: (Vec<construct_render::Mesh>, construct_render::Camera)) {
        let Some(dir) = self.dir.clone() else { return };
        let (tx, p) = (self.tx.clone(), p.to_path_buf());
        self.thumbs.insert(p.clone(), Thumb::Busy);
        std::thread::spawn(move || {
            let (meshes, mut cam) = setup;
            cam.fov_y *= 0.85;
            let st = construct_render::Settings { width: THUMB_W, height: THUMB_H, samples: 6, ground: false, background: Some(glam::Vec3::new(0.15, 0.16, 0.19)), threads: 2, ..Default::default() };
            let img = construct_render::render(&meshes, &cam, &st, None);
            let r = img.png().map_err(|e| e.to_string()).and_then(|b| crate::home::write_thumb(&dir, &p, &b).map(|_| ()));
            let _ = tx.send((p, r));
        });
    }

    /// Starts queued thumbnail work and takes finished results.
    fn pump(&mut self, ctx: &egui::Context) {
        while let Ok((p, r)) = self.rx.try_recv() {
            self.running = false;
            match r {
                // loaded from the cache on the next draw
                Ok(()) => {
                    self.thumbs.remove(&p);
                }
                Err(_) => {
                    self.thumbs.insert(p, Thumb::Failed);
                }
            }
            ctx.request_repaint();
        }
        if self.running || self.queue.is_empty() {
            if self.running {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            return;
        }
        let Some(dir) = self.dir.clone() else { return };
        let p = self.queue.remove(0);
        self.running = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            // reading a design only parses it: nothing in the file is run
            let r = construct_io::load(&p).map_err(|e| e.to_string()).and_then(|doc| {
                let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
                let img = construct_io::thumbnail(&mut e, &doc, THUMB_W, THUMB_H)?;
                let png = img.png().map_err(|e| e.to_string())?;
                crate::home::write_thumb(&dir, &p, &png).map(|_| ())
            });
            let _ = tx.send((p, r));
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

fn load_png(p: &Path) -> Option<egui::ColorImage> {
    let f = std::fs::File::open(p).ok()?;
    let mut r = png::Decoder::new(std::io::BufReader::new(f)).read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let size = [info.width as usize, info.height as usize];
    match info.color_type {
        png::ColorType::Rgba => Some(egui::ColorImage::from_rgba_unmultiplied(size, &buf)),
        png::ColorType::Rgb => Some(egui::ColorImage::from_rgb(size, &buf)),
        _ => None,
    }
}

/// One design on the Home page: its picture, name, and when it was last used.
#[allow(clippy::too_many_arguments)]
fn paint_home_card(ui: &egui::Ui, rect: egui::Rect, r: &crate::home::Recent, tex: Option<&egui::TextureHandle>, exists: bool, hovered: bool, selected: bool, busy: bool) {
    let p = ui.painter();
    let bg = if hovered { Color32::from_rgb(48, 52, 62) } else { Color32::from_rgb(40, 43, 51) };
    p.rect_filled(rect, 8.0, bg);
    if selected {
        p.rect_stroke(rect, 8.0, egui::Stroke::new(2.0, Color32::from_rgb(40, 140, 230)), egui::StrokeKind::Inside);
    }
    let pic = egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 6.0), egui::vec2(rect.width() - 12.0, (rect.width() - 12.0) * THUMB_H as f32 / THUMB_W as f32));
    p.rect_filled(pic, 6.0, Color32::from_rgb(38, 41, 49));
    match tex {
        Some(t) => {
            p.add(egui::Shape::image(t.id(), pic, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE));
        }
        None => {
            let msg = if !exists { "File not found" } else if busy { "Drawing preview…" } else { "No preview" };
            p.text(pic.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(13.0), Color32::from_gray(130));
        }
    }
    let name = if r.name.is_empty() { r.path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default() } else { r.name.clone() };
    let file = r.path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let col = if exists { Color32::from_rgb(230, 234, 242) } else { Color32::from_gray(140) };
    let clip = p.with_clip_rect(rect.shrink(6.0));
    clip.text(egui::pos2(rect.left() + 10.0, pic.bottom() + 9.0), egui::Align2::LEFT_TOP, name, egui::FontId::proportional(15.0), col);
    clip.text(egui::pos2(rect.left() + 10.0, pic.bottom() + 30.0), egui::Align2::LEFT_TOP, format!("{file} · {}", crate::home::when(r.used)), egui::FontId::proportional(11.5), Color32::from_gray(150));
}

const TL_CELL: f32 = 26.0;
const TL_PITCH: f32 = 28.0;
const TL_MARKER: f32 = 10.0;

/// The left edge of timeline cell `i` when the marker sits at `marker` (cells after the
/// marker shift right to make room for it).
fn tl_cell_x(left: f32, i: usize, marker: usize) -> f32 {
    left + i as f32 * TL_PITCH + if i >= marker { TL_MARKER + 2.0 } else { 0.0 }
}

/// The marker position (0..=n) nearest pointer x.
fn tl_marker_index(left: f32, x: f32, n: usize) -> usize {
    (((x - left) / TL_PITCH).round().max(0.0) as usize).min(n)
}

/// The gap (0..=n) a dragged feature would drop into, with the marker at `marker`.
fn tl_slot(left: f32, x: f32, n: usize, marker: usize) -> usize {
    // past the marker the cells sit one marker-width further right
    let x = if x > left + marker as f32 * TL_PITCH + TL_MARKER / 2.0 { x - (TL_MARKER + 2.0) } else { x };
    (((x - left) / TL_PITCH).round().max(0.0) as usize).min(n)
}

/// The index to move feature `from` to when dropped in gap `slot`; None when it stays put.
fn tl_move_target(from: usize, slot: usize) -> Option<usize> {
    let to = if slot > from { slot - 1 } else { slot };
    (to != from).then_some(to)
}

#[derive(Clone, Copy, PartialEq)]
enum TlButton {
    Start,
    Back,
    Play,
    Pause,
    Forward,
    End,
}

#[derive(Clone, Copy, PartialEq)]
enum CellState {
    Ok,
    Warning,
    Error,
}

/// A joint being moved back and forth on screen.
struct JointPlay {
    joint: FeatureId,
    turns: bool,
    from: f64,
    to: f64,
    /// Round and round instead of back and forth.
    round: bool,
    since: Instant,
    at: f64,
}

/// From where to where a joint plays, and whether round and round: between its limits; from
/// the one it has, or from rest, as far as `far`.
fn play_range(limits: [Option<f64>; 2], rest: Option<f64>, far: f64, turns: bool) -> (f64, f64, bool) {
    match limits {
        [Some(a), Some(b)] => (a, b, false),
        [Some(a), None] => (a, a + far, false),
        [None, Some(b)] => (b - far, b, false),
        [None, None] => {
            let r = rest.unwrap_or(0.0);
            (r, r + far, turns)
        }
    }
}

/// Where a playing joint is after `t` seconds: there and back, or once round, in 4.
fn play_at(from: f64, to: f64, round: bool, t: f64) -> f64 {
    let t = t / 4.0;
    from + (to - from) * if round { t.fract() } else { (1.0 - (t * std::f64::consts::TAU).cos()) / 2.0 }
}

/// Timeline state that is not part of the document.
#[derive(Default)]
struct TimelineUi {
    /// The marker position shown while it is dragged or played (not yet applied).
    preview: Option<usize>,
    /// When the next playback step is due (seconds of UI time).
    playing: Option<f64>,
    /// A feature being dragged to a new place, and the gap it would drop into.
    moving: Option<(FeatureId, usize)>,
    /// Where the cells and marker were drawn last frame (for scripted input).
    cells: Vec<egui::Rect>,
    marker: Option<egui::Rect>,
    left: f32,
    /// Playback buttons: start, back, play/pause, forward, end.
    buttons: Vec<egui::Rect>,
}

/// A playback button (drawn, since the UI font has no media glyphs).
/// Whether what is scrolled out of sight may be left out: a menu may hang on it, and a screen
/// reader reads it.
pub(super) fn may_skip(ui: &egui::Ui) -> bool {
    !egui::Popup::is_any_open(ui.ctx()) && ui.ctx().accesskit_node_builder(ui.unique_id(), |_| ()).is_none()
}

fn timeline_button(ui: &mut egui::Ui, k: TlButton) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(22.0, TL_CELL), egui::Sense::click());
    let p = ui.painter();
    if r.hovered() {
        p.rect_filled(rect, 4.0, Color32::from_rgb(58, 63, 74));
    }
    let col = if r.hovered() { Color32::WHITE } else { Color32::from_rgb(200, 205, 215) };
    let c = rect.center();
    let tri = |dir: f32, cx: f32| {
        vec![egui::pos2(cx - 4.0 * dir, c.y - 5.0), egui::pos2(cx + 4.0 * dir, c.y), egui::pos2(cx - 4.0 * dir, c.y + 5.0)]
    };
    let bar = |x: f32| egui::Rect::from_min_size(egui::pos2(x, c.y - 5.0), egui::vec2(2.0, 10.0));
    let fill = |pts: Vec<egui::Pos2>| p.add(egui::Shape::convex_polygon(pts, col, egui::Stroke::NONE));
    match k {
        TlButton::Start => {
            p.rect_filled(bar(c.x - 5.0), 0.0, col);
            fill(tri(-1.0, c.x + 1.5));
        }
        TlButton::Back => {
            fill(tri(-1.0, c.x - 2.0));
            fill(tri(-1.0, c.x + 4.0));
        }
        TlButton::Play => {
            fill(tri(1.0, c.x + 0.5));
        }
        TlButton::Pause => {
            p.rect_filled(bar(c.x - 3.5), 0.0, col);
            p.rect_filled(bar(c.x + 1.5), 0.0, col);
        }
        TlButton::Forward => {
            fill(tri(1.0, c.x - 4.0));
            fill(tri(1.0, c.x + 2.0));
        }
        TlButton::End => {
            fill(tri(1.0, c.x - 1.5));
            p.rect_filled(bar(c.x + 3.0), 0.0, col);
        }
    }
    r
}

/// One timeline cell: the tool's icon on a tile; dimmed past the marker, struck through
/// when suppressed, underlined amber or red for warnings and errors.
#[allow(clippy::too_many_arguments)]
fn paint_timeline_cell(p: &egui::Painter, rect: egui::Rect, icon: &str, selected: bool, hovered: bool, rolled_back: bool, suppressed: bool, state: CellState) {
    let bg = if selected {
        Color32::from_rgb(0, 92, 160)
    } else if hovered {
        Color32::from_rgb(62, 67, 79)
    } else {
        Color32::from_rgb(44, 47, 55)
    };
    p.rect_filled(rect, 4.0, bg);
    let mut pp = p.clone();
    if rolled_back || suppressed {
        pp.set_opacity(0.35);
    }
    crate::icons::paint(&pp, rect.shrink(3.0), icon);
    if suppressed {
        p.line_segment([rect.left_bottom() + egui::vec2(4.0, -4.0), rect.right_top() + egui::vec2(-4.0, 4.0)], egui::Stroke::new(1.5, Color32::from_rgb(220, 90, 80)));
    }
    let under = match state {
        CellState::Ok => None,
        CellState::Warning => Some(Color32::from_rgb(240, 190, 60)),
        CellState::Error => Some(Color32::from_rgb(235, 80, 70)),
    };
    if let Some(c) = under {
        p.rect_filled(egui::Rect::from_min_max(egui::pos2(rect.left() + 2.0, rect.bottom() - 3.0), egui::pos2(rect.right() - 2.0, rect.bottom() - 1.0)), 1.0, c);
    }
}

/// The history marker: an orange grip bar.
fn paint_timeline_marker(p: &egui::Painter, rect: egui::Rect, hot: bool) {
    let col = if hot { Color32::from_rgb(255, 190, 80) } else { Color32::from_rgb(240, 160, 40) };
    let bar = egui::Rect::from_center_size(rect.center(), egui::vec2(5.0, rect.height()));
    p.rect_filled(bar, 2.0, col);
    for dy in [-4.0f32, 0.0, 4.0] {
        p.line_segment([egui::pos2(bar.left() + 1.0, rect.center().y + dy), egui::pos2(bar.right() - 1.0, rect.center().y + dy)], egui::Stroke::new(1.0, Color32::from_rgb(120, 70, 10)));
    }
}

/// The model's edges that lie in a sketch plane, in sketch coordinates, for snapping.
fn model_snaps(s: &Scene, frame: &construct_geom::Frame3) -> construct_sketch::snap::ModelSnaps {
    let mut edges = vec![];
    for b in s.bodies.iter().filter(|b| b.visible) {
        for (_, pl) in &b.mesh.edges {
            let local: Vec<DVec3> = pl
                .iter()
                .map(|p| {
                    let w = DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64);
                    frame.to_local(w).extend((w - frame.origin).dot(frame.z()))
                })
                .collect();
            // display polylines are f32: allow a few micrometres
            if local.len() >= 2 && local.iter().all(|p| p.z.abs() < 2e-3) {
                // straight edges keep just their ends (so their midpoint is offered)
                let a = local[0].truncate();
                let z = local[local.len() - 1].truncate();
                let d = z - a;
                let l = d.length();
                // a closed loop (a circle) starts where it ends: never "straight"
                let straight = l > 1e-6 && local.iter().all(|p| ((p.truncate() - a).perp_dot(d) / l).abs() < 1e-4);
                let pts: Vec<[f64; 2]> = if straight { vec![[a.x, a.y], [z.x, z.y]] } else { local.iter().map(|p| [p.x, p.y]).collect() };
                edges.push(pts);
            }
        }
    }
    construct_sketch::snap::ModelSnaps { edges }
}

/// A design with a sketch in it as it is being edited.
fn with_sketch<'a>(doc: &'a Document, edited: Option<(FeatureId, &construct_sketch::Sketch2d)>) -> std::borrow::Cow<'a, Document> {
    let Some((id, now)) = edited else { return std::borrow::Cow::Borrowed(doc) };
    let mut doc = doc.clone();
    if let Some(FeatureKind::Sketch { sketch, .. }) = doc.features.iter_mut().find(|f| f.id == id).map(|f| &mut f.kind) {
        *sketch = now.clone();
    }
    std::borrow::Cow::Owned(doc)
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn a_light_system_theme_changes_nothing() {
        let ctx = egui::Context::default();
        apply_style(&ctx);
        for system in [egui::Theme::Light, egui::Theme::Dark] {
            let raw = egui::RawInput { system_theme: Some(system), ..Default::default() };
            let mut seen = None;
            let mut out = ctx.run_ui(raw, |ui| seen = Some((ui.visuals().dark_mode, ui.visuals().panel_fill, ui.ctx().global_style().visuals.dark_mode)));
            out.textures_delta.clear();
            assert_eq!(seen, Some((true, ctx.global_style().visuals.panel_fill, true)), "{system:?}");
        }
    }
}

#[cfg(test)]
mod model_snap_tests {
    use super::*;

    #[test]
    fn model_edges_in_the_sketch_plane_become_snap_targets() {
        let mut doc = Document::new("snap");
        Command::AddFeature {
            name: None,
            kind: FeatureKind::Primitive {
                kind: PrimitiveKind::Cylinder { radius: "5".into(), height: "10".into() },
                plane: PlaneRef::Origin(OriginPlane::XY),
                origin: ["0".into(), "0".into(), "0".into()],
                op: BodyOp::NewBody,
                targets: vec![],
            },
            index: None,
        }
        .apply(&mut doc)
        .unwrap();
        Command::AddFeature {
            name: None,
            kind: FeatureKind::Primitive {
                kind: PrimitiveKind::Box { x: "20".into(), y: "10".into(), z: "4".into() },
                plane: PlaneRef::Origin(OriginPlane::XY),
                origin: ["30".into(), "0".into(), "0".into()],
                op: BodyOp::NewBody,
                targets: vec![],
            },
            index: None,
        }
        .apply(&mut doc)
        .unwrap();
        let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        let scene = e.recompute(&doc);
        assert_eq!(scene.errors(), 0);
        let frame = |z: f64| construct_geom::Frame3 { origin: DVec3::new(0.0, 0.0, z), ..construct_geom::Frame3::WORLD };
        // on the floor: the box's four bottom edges (straight, two points each) and the circle
        let m = model_snaps(&scene, &frame(0.0));
        let straight = m.edges.iter().filter(|e| e.len() == 2).count();
        assert_eq!(straight, 4, "{:?}", m.edges);
        let round: Vec<&Vec<[f64; 2]>> = m.edges.iter().filter(|e| e.len() > 2).collect();
        assert!(!round.is_empty());
        assert!(round.iter().flat_map(|e| e.iter()).all(|p| ((p[0] * p[0] + p[1] * p[1]).sqrt() - 5.0).abs() < 1e-3));
        // at the box top only the box's top edges; nothing between
        assert_eq!(model_snaps(&scene, &frame(4.0)).edges.len(), 4);
        assert!(model_snaps(&scene, &frame(7.0)).edges.is_empty());
        // a box corner snaps
        let sn = construct_sketch::snap::snap_with(&construct_sketch::Sketch2d::default(), &m, [50.2, 9.7], 10.0, None, &Default::default());
        assert_eq!((sn.kind, sn.p), (construct_sketch::snap::SnapKind::ModelCorner, [50.0, 10.0]));
    }
}

/// A 16-point icon inline in a row.
fn small_icon(ui: &mut egui::Ui, key: &str) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
    crate::icons::paint(ui.painter(), r, key);
}

/// Show/hide as an eye (open when shown), like the browser in Fusion.
fn eye_toggle(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let (r, mut resp) = ui.allocate_exact_size(egui::vec2(18.0, 16.0), egui::Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let col = if resp.hovered() {
        Color32::from_rgb(120, 190, 255)
    } else if *on {
        Color32::from_rgb(196, 202, 214)
    } else {
        Color32::from_rgb(92, 98, 112)
    };
    let c = r.center();
    let p = ui.painter();
    let lid = |s: f32| -> Vec<egui::Pos2> { (0..=12).map(|i| { let t = i as f32 / 12.0; c + egui::vec2((t - 0.5) * 14.0, s * (1.0 - (2.0 * t - 1.0).powi(2)) * 5.0) }).collect() };
    p.add(egui::Shape::line(lid(-1.0), egui::Stroke::new(1.3, col)));
    p.add(egui::Shape::line(lid(1.0), egui::Stroke::new(1.3, col)));
    if *on {
        p.circle_filled(c, 2.4, col);
    } else {
        p.line_segment([c + egui::vec2(-6.0, 5.0), c + egui::vec2(6.0, -5.0)], egui::Stroke::new(1.3, col));
    }
    resp.on_hover_text(if *on { "Hide" } else { "Show" })
}

const RT_SIZES: [(&str, (usize, usize)); 5] = [("Viewport", (0, 0)), ("1280 × 800", (1280, 800)), ("1920 × 1080", (1920, 1080)), ("2560 × 1440", (2560, 1440)), ("3840 × 2160", (3840, 2160))];

struct RayTrace {
    size: usize,
    /// Index into construct_render::QUALITY.
    quality: usize,
    /// sun direction: degrees around Z from +X, and above the ground
    sun_az: f32,
    sun_el: f32,
    sun_strength: f32,
    lights: Vec<construct_model::rendering::Light>,
    ground: bool,
    /// Index into construct_render::ENVIRONMENTS.
    env: usize,
    exposure: f32,
    ground_reflection: f32,
    /// A solid backdrop instead of the environment's sky.
    solid_bg: bool,
    /// Pictures and videos have the annotations.
    annotated: bool,
    bg: Color32,
    /// The light chosen by its mark or in the panel, and whether the panel has yet to show it.
    light: Option<usize>,
    show_light: bool,
    /// The box round what is shown, by the revision it was taken from.
    around: Option<(u64, Option<(DVec3, f64)>)>,
    /// Why the graphics card is not asked again, once it failed.
    failed: Option<String>,
    /// What the design had when this was last taken from it.
    seen: Option<construct_model::rendering::Rendering>,
    turntable_frames: usize,
    turntable: Option<TurnJob>,
    session: Option<RenderSession>,
    /// Depth of field, and its lens radius as a fraction of the focus distance.
    dof: bool,
    dof_amount: f32,
    /// Also write the turntable as a looping GIF.
    turntable_gif: bool,
}

impl Default for RayTrace {
    fn default() -> Self {
        RayTrace {
            size: 0,
            quality: 1,
            sun_az: -127.0,
            sun_el: 50.0,
            sun_strength: 1.7,
            lights: vec![],
            ground: true,
            env: 0,
            exposure: 1.0,
            ground_reflection: 0.0,
            solid_bg: false,
            annotated: false,
            bg: Color32::from_rgb(236, 238, 242),
            light: None,
            show_light: false,
            around: None,
            failed: None,
            seen: None,
            turntable_frames: 36,
            turntable: None,
            session: None,
            dof: false,
            dof_amount: 0.02,
            turntable_gif: true,
        }
    }
}

/// A render that refines in the viewport.
struct RenderSession {
    by: Tracing,
    /// The view it was started from (fixed while it runs).
    cam: crate::camera::Camera,
    /// Samples to stop at; none for Infinite.
    target: Option<u32>,
    running: bool,
    started: std::time::Instant,
    /// How long it took, once stopped.
    secs: f64,
}

/// What a render is made by.
enum Tracing {
    Card {
        tracer: Box<construct_render::gpu::GpuTracer>,
        /// The tracer's image, registered with egui.
        tex: egui::TextureId,
        /// Set once the last batch of samples is done.
        idle: std::sync::Arc<std::sync::atomic::AtomicBool>,
        /// When that batch began.
        since: std::time::Instant,
    },
    Processor {
        render: construct_render::cpu::CpuRender,
        /// The image as last put on screen, and how many samples it had.
        shown: Option<(egui::TextureHandle, u32)>,
    },
}

impl Tracing {
    fn samples(&self) -> u32 {
        match self {
            Tracing::Card { tracer, .. } => tracer.samples(),
            Tracing::Processor { render, .. } => render.samples(),
        }
    }

    fn size(&self) -> (u32, u32) {
        match self {
            Tracing::Card { tracer, .. } => tracer.size(),
            Tracing::Processor { render, .. } => render.size(),
        }
    }

    /// None before there is anything to see.
    fn texture(&self) -> Option<egui::TextureId> {
        match self {
            Tracing::Card { tex, .. } => Some(*tex),
            Tracing::Processor { shown, .. } => shown.as_ref().map(|s| s.0.id()),
        }
    }

    fn read(&self) -> Result<std::sync::Arc<construct_render::Image>, String> {
        match self {
            Tracing::Card { tracer, .. } => tracer.read().map(std::sync::Arc::new),
            Tracing::Processor { render, .. } => render.image().ok_or_else(|| "there is no picture yet".into()),
        }
    }
}

impl RenderSession {
    fn stop(&mut self) {
        self.running = false;
        self.secs = self.started.elapsed().as_secs_f64();
        if let Tracing::Processor { render, .. } = &self.by {
            render.stop();
        }
    }

    /// Puts what the processor has done since on screen.
    fn take_over(&mut self, ctx: &egui::Context) {
        let Tracing::Processor { render, shown } = &mut self.by else { return };
        let n = render.samples();
        if shown.as_ref().is_some_and(|s| s.1 == n) {
            return;
        }
        if let Some(i) = render.image() {
            // no larger than the window can show
            let most = ctx.input(|i| i.max_texture_side);
            let k = (most as f64 / i.width.max(i.height) as f64).min(1.0);
            let small = (k < 1.0).then(|| i.scaled(((i.width as f64 * k) as usize).max(1), ((i.height as f64 * k) as usize).max(1)));
            let i = small.as_ref().unwrap_or(&i);
            let i = egui::ColorImage::from_rgba_unmultiplied([i.width, i.height], &i.rgba);
            match shown {
                Some((t, of)) => {
                    t.set(i, egui::TextureOptions::LINEAR);
                    *of = n;
                }
                None => *shown = Some((ctx.load_texture("render", i, egui::TextureOptions::LINEAR), n)),
            }
        }
    }
}

/// A turntable being rendered frame by frame into a folder.
struct TurnJob {
    progress: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    frames: usize,
    /// Named views, and no turntable.
    views: bool,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<Result<String, String>>>,
}

impl RayTrace {
    /// The renderer's settings for these choices at `w` x `h`.
    fn settings(&self, w: usize, h: usize) -> construct_render::Settings {
        construct_render::Settings {
            width: w,
            height: h,
            samples: construct_render::QUALITY[self.quality].1.unwrap_or(512) as usize,
            ..construct_io::render_settings(&self.kept(None))
        }
    }

    /// These choices as a design keeps them.
    fn kept(&self, focal: Option<f32>) -> construct_model::rendering::Rendering {
        construct_model::rendering::Rendering {
            environment: construct_render::ENVIRONMENTS[self.env].name.into(),
            sun: construct_model::rendering::Sun { azimuth: self.sun_az, elevation: self.sun_el, strength: self.sun_strength },
            lights: self.lights.clone(),
            ground: self.ground,
            reflection: self.ground_reflection,
            exposure: self.exposure,
            background: self.solid_bg.then(|| [self.bg.r(), self.bg.g(), self.bg.b()]),
            blur: if self.dof { self.dof_amount } else { 0.0 },
            focal,
        }
    }

    /// Takes over what the design has, once it is another than before: opened, undone, or new.
    fn follow(&mut self, doc: &Document, cam: &mut crate::camera::Camera) {
        if self.seen == doc.rendering {
            return;
        }
        let focal = |r: &Option<construct_model::rendering::Rendering>| r.as_ref().and_then(|r| r.focal);
        match focal(&doc.rendering) {
            // a lens that a named view brought along stays while the design's is not changed
            now if now == focal(&self.seen) => {}
            Some(mm) => cam.fov_y = fov_for_focal_length(mm.into()),
            None => cam.fov_y = crate::camera::Camera::default().fov_y,
        }
        let r = doc.rendering.clone().unwrap_or_default();
        self.env = construct_render::ENVIRONMENTS.iter().position(|e| e.name == r.environment).unwrap_or(0);
        (self.sun_az, self.sun_el, self.sun_strength) = (r.sun.azimuth, r.sun.elevation, r.sun.strength);
        (self.lights, self.ground, self.ground_reflection, self.exposure) = (r.lights, r.ground, r.reflection, r.exposure);
        // a colour and a blur that are off stay as they were, for when they are on again
        self.solid_bg = r.background.is_some();
        if let Some([r, g, b]) = r.background {
            self.bg = Color32::from_rgb(r, g, b);
        }
        self.dof = r.blur > 0.0;
        if self.dof {
            self.dof_amount = r.blur;
        }
        self.seen = doc.rendering.clone();
    }
}

/// Where add-ins live: next to the toolbar settings.
fn addin_dir() -> Option<std::path::PathBuf> {
    crate::workspace::UiSettings::path().and_then(|p| p.parent().map(|d| d.join("addins")))
}

struct CamLib {
    /// Manufacture panel tab: 0 additive, 1 subtractive
    tab: u8,
    tools: Vec<construct_slice::tools::LibTool>,
    selected: Option<usize>,
    material: usize,
    max_rpm: f64,
    post: construct_slice::tools::Post,
    new_name: String,
    note: String,
    path: Option<std::path::PathBuf>,
}

impl CamLib {
    /// The saved library (next to the toolbar settings), or the built-in one.
    fn load() -> CamLib {
        CamLib::of(crate::workspace::UiSettings::path().and_then(|p| p.parent().map(|d| d.join("tools.json"))))
    }
    fn of(path: Option<PathBuf>) -> CamLib {
        let tools = path.as_deref().and_then(|p| construct_slice::tools::load_library(p).ok()).unwrap_or_else(construct_slice::tools::builtin_library);
        CamLib { tab: 0, tools, selected: None, material: 0, max_rpm: 24000.0, post: construct_slice::tools::Post::Generic, new_name: String::new(), note: String::new(), path }
    }
    fn save(&self) -> Result<(), String> {
        match &self.path {
            Some(p) => construct_slice::tools::save_library(p, &self.tools),
            None => Err("no settings folder".into()),
        }
    }
}

#[cfg(test)]
mod shading_tests {
    use super::*;

    /// A flat cap fanned from a rim vertex that the kernel's welded mesh gave the side
    /// face's (horizontal) normal: the cap's corners must come out vertical, the side's keep
    /// their analytic normal.
    /// On several cores and without a lookup for each corner they are, to the last bit, what the
    /// plain way gives: a sum for each vertex and face. Faces that share vertices, too.
    #[test]
    fn normals_are_as_the_plain_way_gives_them() {
        use glam::Vec3;
        let n = 300u32;
        let mut m = construct_geom::BodyMesh::default();
        for i in 0..=n {
            for j in 0..=n {
                let (x, y) = (i as f32 * 0.1, j as f32 * 0.1);
                m.positions.push([x, y, (x * 3.0).sin() * (y * 2.0).cos()]);
                m.normals.push(Vec3::new((x * 5.0).sin(), 0.3, 1.0).normalize().to_array());
            }
        }
        for i in 0..n {
            for j in 0..n {
                let a = i * (n + 1) + j;
                m.indices.extend([a, a + n + 1, a + n + 2, a, a + n + 2, a + 1]);
                // squares of seven in turn: their borders have vertices of up to four faces
                m.tri_face.extend([(i / 7 + j / 7) % 5; 2]);
            }
        }
        let p = |k: u32| Vec3::from(m.positions[k as usize]);
        let mut sums: std::collections::HashMap<(u32, u32), Vec3> = Default::default();
        for (t, f) in m.indices.chunks_exact(3).zip(&m.tri_face) {
            for k in t {
                *sums.entry((*k, *f)).or_insert(Vec3::ZERO) += (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            }
        }
        let limit = 35f32.to_radians().cos();
        let mut kept = 0;
        let plain: Vec<[f32; 3]> = m.indices.iter().enumerate().map(|(c, k)| {
            let local = sums[&(*k, m.tri_face[c / 3])].normalize_or_zero();
            let own = Vec3::from(m.normals[*k as usize]);
            let keep = own.dot(local).abs() >= limit;
            kept += usize::from(keep);
            if keep { own } else { local }.to_array()
        }).collect();
        assert!(plain.len() > 500_000 && kept > 10_000 && kept < plain.len() - 10_000, "{kept} of {}", plain.len());
        assert!(face_normals(&m) == plain);
    }

    #[test]
    fn corner_normals_do_not_smooth_across_faces() {
        let mut m = construct_geom::BodyMesh::default();
        // vertex 0..2 on the cap (z = 1), 3 below vertex 1 on the side
        m.positions = vec![[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0], [1.0, 0.0, 0.0]];
        m.normals = vec![[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]];
        // cap triangle (face 0), side triangle (face 1) sharing vertex 1
        m.indices = vec![0, 1, 2, 1, 3, 2];
        m.tri_face = vec![0, 1];
        m.faces = vec![10, 11];
        let n = face_normals(&m);
        assert_eq!(n.len(), 6);
        // the cap's corner at vertex 1 is vertical now, not the side's normal
        assert!((n[1][2] - 1.0).abs() < 1e-6, "{:?}", n[1]);
        assert!((n[0][2] - 1.0).abs() < 1e-6 && (n[2][2] - 1.0).abs() < 1e-6);
        // the side triangle's vertex 3 keeps the kernel normal (it agrees with its face
        // within the crease limit or is replaced by the face's own normal, never the cap's)
        assert!(n[4][2].abs() < 0.9, "{:?}", n[4]);
    }

    #[test]
    fn visual_styles_round_trip_and_wireframe_has_edges() {
        for (s, _) in crate::gpu::Style::ALL {
            assert_eq!(crate::gpu::Style::from_u8(s.index()), s);
        }
        assert_eq!(crate::gpu::Style::from_u8(200), crate::gpu::Style::ShadedEdges);
        assert!(crate::gpu::Style::Wireframe.edges() && !crate::gpu::Style::Shaded.edges());
    }
}

const DRAFT_DIRS: [&str; 6] = ["+Z", "+Y", "+X", "-Z", "-Y", "-X"];

/// The shading a tool of the Inspect menu turns on.
fn analysis_of(k: &str) -> u8 {
    ["", "draftana", "curvana", "envana", "toolana", "reachana", "adviceana"].iter().position(|t| *t == k).unwrap_or(0) as u8
}

/// The draft analysis pull direction for its index in `DRAFT_DIRS`.
fn draft_dir_vec(i: u8) -> [f32; 3] {
    match i % 6 {
        0 => [0.0, 0.0, 1.0],
        1 => [0.0, 1.0, 0.0],
        2 => [1.0, 0.0, 0.0],
        3 => [0.0, 0.0, -1.0],
        4 => [0.0, -1.0, 0.0],
        _ => [-1.0, 0.0, 0.0],
    }
}

/// The numbered frame files for a turntable chosen as `first` (turntable.png gives
#[cfg(test)]
mod turntable_tests {
    #[test]
    fn frames_are_numbered_in_the_chosen_folder() {
        let p = construct_render::turntable_paths(std::path::Path::new("out"), 3);
        assert_eq!(p, ["out/frame_000.png", "out/frame_001.png", "out/frame_002.png"].map(std::path::PathBuf::from));
    }
}

/// A wide button with a drawn play (`play`) or stop symbol before its label.
fn icon_button(ui: &mut egui::Ui, label: &str, play: bool) -> egui::Response {
    let r = ui.add(egui::Button::new(RichText::new(format!("      {label}")).strong()).min_size(egui::vec2(140.0, 28.0)));
    let c = egui::pos2(r.rect.left() + 18.0, r.rect.center().y);
    let col = if play { Color32::from_rgb(110, 200, 120) } else { Color32::from_rgb(230, 110, 100) };
    if play {
        ui.painter().add(egui::Shape::convex_polygon(vec![c + egui::vec2(-5.0, -7.0), c + egui::vec2(7.0, 0.0), c + egui::vec2(-5.0, 7.0)], col, egui::Stroke::NONE));
    } else {
        ui.painter().rect_filled(egui::Rect::from_center_size(c, egui::vec2(12.0, 12.0)), 2.0, col);
    }
    r
}

/// The focal length (mm, on a 35 mm frame 24 mm tall) for a vertical field of view.
fn focal_length_mm(fov_y: f64) -> f64 {
    12.0 / (fov_y / 2.0).tan()
}

/// The vertical field of view for a focal length (mm, 35 mm frame).
fn fov_for_focal_length(mm: f64) -> f64 {
    2.0 * (12.0 / mm.max(1.0)).atan()
}

#[cfg(test)]
mod lens_tests {
    #[test]
    fn focal_length_round_trips_and_matches_photography() {
        // a "normal" 50 mm lens sees about 27 degrees vertically on a 35 mm frame
        assert!((super::fov_for_focal_length(50.0).to_degrees() - 26.99).abs() < 0.01);
        for mm in [14.0, 35.0, 85.0, 300.0] {
            assert!((super::focal_length_mm(super::fov_for_focal_length(mm)) - mm).abs() < 1e-9);
        }
    }
}

#[cfg(test)]
mod timeline_tests {
    use super::*;

    /// The timeline's geometry: cells after the marker make room for it, the marker snaps
    /// to the nearest gap, a dragged feature drops into the gap under the pointer (allowing
    /// for the marker), and dropping a feature next to itself leaves it in place.
    #[test]
    fn timeline_marker_and_reorder_maths() {
        let left = 100.0;
        assert_eq!(tl_cell_x(left, 0, 3), 100.0);
        assert_eq!(tl_cell_x(left, 2, 3), 100.0 + 2.0 * TL_PITCH);
        assert_eq!(tl_cell_x(left, 3, 3), 100.0 + 3.0 * TL_PITCH + TL_MARKER + 2.0);
        // the marker: nearest gap, clamped to 0..=n
        assert_eq!(tl_marker_index(left, 50.0, 5), 0);
        assert_eq!(tl_marker_index(left, left + 2.4 * TL_PITCH, 5), 2);
        assert_eq!(tl_marker_index(left, left + 2.6 * TL_PITCH, 5), 3);
        assert_eq!(tl_marker_index(left, 10_000.0, 5), 5);
        // drop slots: the left edge of each drawn cell is its own gap, before and after the marker
        for marker in 0..=5 {
            for i in 0..=5 {
                assert_eq!(tl_slot(left, tl_cell_x(left, i, marker) + 1.0, 5, marker), i, "marker {marker} cell {i}");
            }
        }
        // moves: right past itself counts the gap it leaves; next to itself stays put
        assert_eq!(tl_move_target(1, 4), Some(3));
        assert_eq!(tl_move_target(3, 0), Some(0));
        assert_eq!(tl_move_target(2, 2), None);
        assert_eq!(tl_move_target(2, 3), None);
    }

    /// The rollback preview changes only what is shown: the document keeps its marker until
    /// the drag ends, and then one SetRollback records it (one undo step).
    #[test]
    fn rollback_preview_is_shown_but_not_recorded() {
        use construct_model::command::History;
        let mut doc = Document::new("t");
        for k in 0..3 {
            Command::AddFeature {
                name: Some(format!("B{k}")),
                kind: FeatureKind::Primitive {
                    kind: construct_model::PrimitiveKind::Box { x: "1".into(), y: "1".into(), z: "1".into() },
                    plane: construct_model::PlaneRef::Origin(construct_model::OriginPlane::XY),
                    origin: ["0".into(), "0".into(), "0".into()],
                    op: construct_model::BodyOp::NewBody,
                    targets: vec![],
                },
                index: None,
            }
            .apply(&mut doc)
            .unwrap();
        }
        let mut shown = doc.clone();
        // what shown_doc does with a preview at 1
        let at = 1usize;
        shown.rollback = (at < shown.features.len()).then_some(at);
        assert_eq!(shown.rollback, Some(1));
        assert_eq!(doc.rollback, None);
        let mut h = History::new();
        h.apply(&mut doc, &Command::SetRollback { at: Some(1) }).unwrap();
        assert_eq!(doc.rollback, Some(1));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.rollback, None);
        // the end position is stored as "no rollback"
        h.apply(&mut doc, &Command::SetRollback { at: Some(3) }).unwrap();
        assert_eq!(doc.rollback, None);
    }
}

#[cfg(test)]
mod handle_tests {
    use super::*;

    #[test]
    fn a_joint_plays_between_its_limits() {
        let tau = std::f64::consts::TAU;
        assert_eq!(play_range([Some(1.0), Some(2.0)], Some(1.5), tau, true), (1.0, 2.0, false));
        assert_eq!(play_range([Some(1.0), None], None, 30.0, false), (1.0, 31.0, false));
        assert_eq!(play_range([None, Some(5.0)], None, 30.0, false), (-25.0, 5.0, false));
        assert_eq!(play_range([None, None], Some(0.5), tau, true), (0.5, 0.5 + tau, true));
        assert_eq!(play_range([None, None], None, 30.0, false), (0.0, 30.0, false));
        for (t, want) in [(0.0, 1.0), (1.0, 1.5), (2.0, 2.0), (4.0, 1.0), (6.0, 2.0)] {
            assert!((play_at(1.0, 2.0, false, t) - want).abs() < 1e-12);
        }
        assert!((play_at(0.0, tau, true, 5.0) - tau / 4.0).abs() < 1e-12);
    }

    /// The rotation maths: the angle under the pointer follows the right hand about the axis,
    /// from either side of the ring; edge on there is none; and it goes on past half a turn.
    #[test]
    fn ring_angles_and_turns() {
        let (c, ax, side) = (DVec3::new(1.0, 2.0, 3.0), DVec3::Z, DVec3::X * 4.0);
        let down = |x: f64, y: f64| ring_angle(c, ax, side, DVec3::new(x, y, 50.0), -DVec3::Z).unwrap();
        assert!((down(9.0, 2.0) - 0.0).abs() < 1e-9);
        assert!((down(1.0, 7.0) - 90.0).abs() < 1e-9);
        assert!((down(1.0, -7.0) + 90.0).abs() < 1e-9);
        assert!((ring_angle(c, ax, side, DVec3::new(1.0, 7.0, -50.0), DVec3::Z).unwrap() - 90.0).abs() < 1e-9);
        assert!(ring_angle(c, ax, side, DVec3::new(-50.0, 0.0, 3.5), DVec3::X).is_none());
        assert!(ring_angle(c, ax, side, DVec3::new(0.0, 0.0, 50.0), DVec3::Z).is_none(), "behind");
        assert_eq!(nearest_turn(-170.0, 179.0), 190.0);
        assert_eq!(nearest_turn(175.2, -178.0), -185.0);
        assert_eq!(nearest_turn(-0.3, 2.0), 0.0);
        assert!(nearest_turn(-0.3, 2.0).is_sign_positive());
    }

    /// The handle maths: the nearest point of a line to a ray, parallel lines refused, and
    /// lengths snapped to tenths (whole millimetres past 50) without a negative zero.
    #[test]
    fn handle_line_and_snapping() {
        // line along X through the origin; a ray straight down through x = 7
        let t = line_param_nearest_ray(DVec3::ZERO, DVec3::X, DVec3::new(7.0, 3.0, 10.0), DVec3::new(0.0, 0.0, -1.0)).unwrap();
        assert!((t - 7.0).abs() < 1e-12);
        let t = line_param_nearest_ray(DVec3::new(0.0, 0.0, 5.0), DVec3::Z, DVec3::new(10.0, 0.0, 0.0), DVec3::new(-1.0, 0.0, 1.0).normalize()).unwrap();
        assert!((t - 5.0).abs() < 1e-9, "{t}");
        assert!(line_param_nearest_ray(DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::X).is_none());
        assert_eq!(snap_length(12.34), 12.3);
        assert_eq!(snap_length(73.6), 74.0);
        assert_eq!(snap_length(-0.04), 0.0);
        assert_eq!(fmt_step(snap_length(-0.04)), "0");
    }

    /// View cube labels read upright and unmirrored from outside: right x up is the outward
    /// normal, and the side walls read with +Z up.
    #[test]
    fn cube_labels_read_from_outside() {
        for n in [DVec3::X, DVec3::NEG_X, DVec3::Y, DVec3::NEG_Y, DVec3::Z, DVec3::NEG_Z] {
            let (r, u) = cube_label_axes(n);
            assert!((r.cross(u) - n).length() < 1e-12, "{n}");
            if n.z == 0.0 {
                assert_eq!(u, DVec3::Z);
            }
        }
        assert_eq!(cube_label_axes(DVec3::NEG_Y).0, DVec3::X); // FRONT reads towards +X
        // every label has all its letters and stays inside its wall
        for l in ["FRONT", "BACK", "RIGHT", "LEFT", "TOP", "BOTTOM"] {
            assert!(l.chars().all(|c| !cube_glyph(c).1.is_empty()), "{l}");
            assert!(cube_label_strokes(l).iter().flatten().all(|[x, y]| x.abs() < 0.95 && y.abs() < 0.5), "{l}");
        }
    }

    /// Two squares meeting at 90°, the first split into two flat triangles.
    #[test]
    fn only_folded_edges_are_kept() {
        let m = construct_geom::BodyMesh {
            positions: vec![[0.0, 0.0, 3e-15], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, -0.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0]],
            indices: vec![0, 1, 2, 0, 2, 3, 1, 4, 5, 1, 5, 2],
            edges: vec![(1, vec![[0.0, 0.0, 0.0], [1.0, 1.0, 0.0]]), (2, vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]), (3, vec![[0.0, 1.0, 0.0], [0.0, 0.0, 0.0]])],
            ..Default::default()
        };
        // the diagonal is flat, the shared side folds, the outer side has only one face
        assert_eq!(fold_edges(&m, 0.4), [false, true, true]);
    }

    #[test]
    fn counts_are_grouped_in_thousands() {
        assert_eq!([grouped(7), grouped(999), grouped(1000), grouped(1234567)], ["7", "999", "1,000", "1,234,567"]);
    }

    /// An edge belongs to the two faces its name joins, however the names are numbered.
    #[test]
    fn edges_of_a_face_by_name() {
        assert!(edge_is_on_face("f1:+x&f1:+z", "f1:+x") && edge_is_on_face("f1:+x&f1:+z", "f1:+z"));
        assert!(edge_is_on_face("f1:+x&f1:+z#2", "f1:+z"));
        assert!(edge_is_on_face("f1:+x&f2:new#4", "f2:new#4"));
        assert!(!edge_is_on_face("f1:+x&f2:new#4", "f2:new#1") && !edge_is_on_face("f1:+x&f1:+z", "f1:-z"));
    }

    /// Pulling a face adds, pushing it cuts; an explicit New Body stays.
    #[test]
    fn face_extrude_operation_follows_the_direction() {
        assert_eq!(face_op(BodyOp::Join, -2.0), BodyOp::Cut);
        assert_eq!(face_op(BodyOp::Cut, 2.0), BodyOp::Join);
        assert_eq!(face_op(BodyOp::NewBody, -2.0), BodyOp::NewBody);
    }

    /// Boundary Fill cell ticks: an empty list is every cell; unticking from it lists the
    /// rest; ticking them all again goes back to empty; the last cell stays ticked.
    #[test]
    fn boundary_fill_cell_ticks() {
        let mut c = vec![];
        assert!(toggle_cell(&mut c, 2, 3));
        assert_eq!(c, vec![1, 3]);
        assert!(toggle_cell(&mut c, 1, 3));
        assert_eq!(c, vec![3]);
        assert!(!toggle_cell(&mut c, 3, 3));
        assert_eq!(c, vec![3]);
        assert!(toggle_cell(&mut c, 1, 3) && toggle_cell(&mut c, 2, 3));
        assert!(c.is_empty());
    }
}

#[cfg(test)]
mod saving_tests {
    use super::*;

    /// A file saved while a sketch is being edited has the sketch as it is on screen.
    #[test]
    fn the_sketch_being_edited_is_saved() {
        let mut doc = Document::new("half drawn");
        let kind = FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: Default::default(), projected: vec![] };
        let id = History::new().apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
        let mut now = construct_sketch::Sketch2d::default();
        now.add_line_xy([0.0, 0.0], [12.0, 5.0]);
        let kept = with_sketch(&doc, Some((id, &now)));
        assert!(matches!(&kept.feature(id).unwrap().kind, FeatureKind::Sketch { sketch, .. } if *sketch == now));
        assert!(matches!(&doc.feature(id).unwrap().kind, FeatureKind::Sketch { sketch, .. } if sketch.points.is_empty()));
        assert_eq!(with_sketch(&doc, None).to_json(), doc.to_json());
    }
}
