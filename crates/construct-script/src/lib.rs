//! Scripts: a small language (Rhai) that builds a design and asks about it, with loops,
//! conditions and functions.
//!
//! A script works on a copy of the design. What comes out is the list of commands it gave, the
//! same `Command`s the app's own tools issue, for the caller to apply as one step; a script that
//! fails leaves nothing behind. It has no way to files, the network, the clock or other programs,
//! and what it may use of time and memory is limited.
//!
//! Lines at the top can say what it is and what it asks for:
//!
//! ```text
//! // name: Row of posts
//! // about: Posts of growing height on a plate
//! // input count = 5 : How many
//! // input step = 12 mm : From one to the next
//! ```

mod custom;
mod loose;

pub use custom::{SCRIPTS, allow, allow_all, allowed};

use construct_geom::{BodyH, CurveKind, SurfaceKind};
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind, face_frame};
use construct_model::sketch::Sketch2d;
use construct_model::*;
use glam::{DVec2, DVec3};
use rhai::{Array, Dynamic, EvalAltResult, Map, Position};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Largest script read.
pub const MAX_BYTES: u64 = 4 << 20;
/// Steps of the language; a loop of nothing takes some hundred million a second.
const MAX_STEPS: u64 = 100_000_000;
/// What the program may take more than at the start of a script. The language looks at the size
/// of a list or map when it is read, so one that is only written to is not held by its limits.
const MAX_MEMORY: usize = 1 << 30;
const MAX_PRINTED: usize = 1 << 20;
const MAX_COMMANDS: usize = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    pub name: String,
    pub label: String,
    pub default: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    pub name: String,
    pub about: String,
    pub inputs: Vec<Input>,
    pub text: String,
}

/// What a script did.
#[derive(Debug, Clone, Default)]
pub struct Done {
    /// To be applied as one step to the design it was run on.
    pub commands: Vec<Command>,
    pub printed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Failed {
    pub why: String,
    /// Counted from 1.
    pub line: Option<usize>,
    /// What it printed until then.
    pub printed: Vec<String>,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.line {
            Some(n) => write!(f, "line {n}: {}", self.why),
            None => f.write_str(&self.why),
        }
    }
}

/// The text of a script file.
pub fn read_file(p: &std::path::Path) -> Result<String, String> {
    let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(f, MAX_BYTES + 1), &mut text).map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_BYTES { Err("larger than 4 MB; not a script".into()) } else { Ok(text) }
}

impl Script {
    /// Reads the lines at the top, and whether the script can be understood at all.
    pub fn parse(text: &str, name: &str) -> Result<Script, String> {
        if text.len() as u64 > MAX_BYTES {
            return Err("larger than 4 MB; not a script".into());
        }
        let mut s = Script { name: name.into(), about: String::new(), inputs: vec![], text: text.into() };
        for (i, l) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let Some(l) = l.trim().strip_prefix("//").map(str::trim) else { break };
            if let Some(v) = l.strip_prefix("name:") {
                s.name = v.trim().into();
            } else if let Some(v) = l.strip_prefix("about:") {
                s.about = v.trim().into();
            } else if let Some(v) = l.strip_prefix("input ") {
                let (v, label) = v.split_once(':').unwrap_or((v, ""));
                let (name, default) = v.split_once('=').unwrap_or((v, ""));
                let name = name.trim();
                let bad = |why: &str| Err(format!("line {}: {why}", i + 1));
                if !construct_model::params::is_valid_name(name) {
                    return bad("an input is written as `// input name = value : what it is`");
                }
                if s.inputs.iter().any(|x| x.name == name) {
                    return bad(&format!("there is an input {name} already"));
                }
                s.inputs.push(Input { name: name.into(), label: label.trim().into(), default: default.trim().into() });
            }
        }
        language().compile(&s.text).map_err(|e| told(&e.into(), vec![]).to_string())?;
        Ok(s)
    }

    pub fn defaults(&self) -> Vec<String> {
        self.inputs.iter().map(|i| i.default.clone()).collect()
    }

    /// Runs on a copy of `doc`, in a thread of its own with room for deep calls. `values` are
    /// the inputs in their order; `make` makes the engine the script asks. Setting `stop` ends
    /// the script at its next step.
    pub fn run(&self, values: &[String], doc: &Document, make: impl FnOnce() -> Engine + Send, stop: &Arc<AtomicBool>) -> Result<Done, Failed> {
        let failed = |why: String| Failed { why, line: None, printed: vec![] };
        std::thread::scope(|s| {
            let work = std::thread::Builder::new().name("script".into()).stack_size(64 << 20).spawn_scoped(s, || self.work(values, doc, make(), stop.clone()));
            match work {
                Ok(w) => w.join().unwrap_or_else(|_| Err(failed("the geometry kernel broke down on this script".into()))),
                Err(e) => Err(failed(format!("no thread for the script: {e}"))),
            }
        })
    }

    fn work(&self, values: &[String], doc: &Document, engine: Engine, stop: Arc<AtomicBool>) -> Result<Done, Failed> {
        let at = Rc::new(RefCell::new(Work::new(doc.clone(), engine)));
        let printed = Rc::new(RefCell::new((Vec::new(), 0usize)));
        let mut lang = language();
        words(&mut lang, &at);
        let end = stop.clone();
        let taken = || memory_stats::memory_stats().map_or(0, |m| m.physical_mem);
        let first = taken();
        lang.on_progress(move |n| {
            if n % (1 << 12) == 0 && taken().saturating_sub(first) > MAX_MEMORY {
                return Some("it takes too much memory".into());
            }
            end.load(Ordering::Relaxed).then_some(Dynamic::UNIT)
        });
        let p = printed.clone();
        let say = move |t: &str| {
            let mut p = p.borrow_mut();
            p.1 += t.len() + 1;
            if p.1 <= MAX_PRINTED {
                p.0.push(t.to_string());
            }
        };
        let also = say.clone();
        lang.on_print(say);
        lang.on_debug(move |t, _, _| also(t));
        let mut scope = rhai::Scope::new();
        for (i, v) in self.inputs.iter().zip(values.iter().map(Some).chain(std::iter::repeat(None))) {
            scope.push_constant(i.name.clone(), v.cloned().unwrap_or_else(|| i.default.clone()));
        }
        let out = lang.run_with_scope(&mut scope, &self.text);
        drop(lang);
        let mut printed = std::mem::take(&mut *printed.borrow_mut());
        if printed.1 > MAX_PRINTED {
            printed.0.push("… and more, left out".into());
        }
        match out {
            Ok(()) => Ok(Done { commands: std::mem::take(&mut at.borrow_mut().given), printed: printed.0 }),
            Err(e) => Err(told(&e, printed.0)),
        }
    }
}

/// The language with its limits, without the words for designs.
fn language() -> rhai::Engine {
    let mut l = rhai::Engine::new();
    l.set_max_operations(MAX_STEPS)
        .set_max_call_levels(200)
        .set_max_expr_depths(200, 100)
        .set_max_string_size(4 << 20)
        .set_max_array_size(100_000)
        .set_max_map_size(20_000)
        .set_max_variables(1000)
        .set_max_functions(1 << 10)
        .set_fail_on_invalid_map_property(true);
    l.disable_symbol("eval");
    l
}

/// An error in the script in a sentence, with the line of the script itself.
fn told(e: &EvalAltResult, printed: Vec<String>) -> Failed {
    let line = e.position().line();
    let why = match e {
        EvalAltResult::ErrorInFunctionCall(name, _, inner, _) => {
            let inner = told(inner, vec![]);
            let at = inner.line.map_or(String::new(), |n| format!(", line {n}"));
            format!("{} (in {name}{at})", inner.why)
        }
        EvalAltResult::ErrorTerminated(why, _) => if why.is_unit() { "stopped".into() } else { why.to_string() },
        EvalAltResult::ErrorTooManyOperations(_) => "it runs too long: is there a loop without an end?".into(),
        EvalAltResult::ErrorRuntime(v, _) => v.to_string(),
        e => {
            // the place is told apart from it
            let mut e = e.to_string();
            if let Some(i) = e.rfind(" (line ") {
                e.truncate(i);
            }
            e
        }
    };
    Failed { why, line, printed }
}

type Res<T> = Result<T, Box<EvalAltResult>>;

fn no<T>(why: impl Into<String>) -> Res<T> {
    Err(EvalAltResult::ErrorRuntime(Dynamic::from(why.into()), Position::NONE).into())
}

trait Plain<T> {
    fn plain(self) -> Res<T>;
}

impl<T, E: std::fmt::Display> Plain<T> for Result<T, E> {
    fn plain(self) -> Res<T> {
        self.or_else(|e| no(e.to_string()))
    }
}

fn value(d: &Dynamic) -> Res<Value> {
    serde_json::to_value(d.flatten_clone()).plain()
}

fn dynamic(v: impl serde::Serialize) -> Res<Dynamic> {
    rhai::serde::to_dynamic(v)
}

/// A size as the model has it: a number is one in the unit of the design.
fn size(d: &Dynamic) -> Res<String> {
    match value(d)? {
        Value::String(s) => Ok(s),
        Value::Number(_) => loose::read(value(d)?).plain(),
        _ => no("a size is a number, or text such as \"10 mm\""),
    }
}

fn sizes3(a: &Array) -> Res<[String; 3]> {
    match &a[..] {
        [x, y, z] => Ok([size(x)?, size(y)?, size(z)?]),
        _ => no("a place in space has three numbers: [x, y, z]"),
    }
}

fn axis(name: &str) -> Res<OriginAxis> {
    match name {
        "X" | "x" => Ok(OriginAxis::X),
        "Y" | "y" => Ok(OriginAxis::Y),
        "Z" | "z" => Ok(OriginAxis::Z),
        _ => no("an axis is \"X\", \"Y\" or \"Z\""),
    }
}

fn op(name: &str) -> Res<BodyOp> {
    match name {
        "new" => Ok(BodyOp::NewBody),
        "join" => Ok(BodyOp::Join),
        "cut" => Ok(BodyOp::Cut),
        "common" => Ok(BodyOp::Intersect),
        _ => no("what to do with the result is \"new\", \"join\", \"cut\" or \"common\""),
    }
}

/// One of something, or a list of them. A body is itself a list, of two numbers.
fn some<T: serde::de::DeserializeOwned>(d: &Dynamic, what: &str) -> Res<Vec<T>> {
    let v = value(d)?;
    let all = match v {
        Value::Array(a) if !a.first().is_some_and(Value::is_number) => a,
        one => vec![one],
    };
    all.into_iter().map(|x| loose::read(x).or_else(|e| no(format!("not {what}: {e}")))).collect()
}

fn one<T: serde::de::DeserializeOwned>(d: &Dynamic, what: &str) -> Res<T> {
    loose::read(value(d)?).or_else(|e| no(format!("not {what}: {e}")))
}

/// The design a script works on.
struct Work {
    doc: Document,
    engine: Engine,
    hist: History,
    scene: Scene,
    given: Vec<Command>,
}

/// A sketch being drawn; it is put in the design by the first feature made from it.
#[derive(Clone)]
struct Drawing(Rc<RefCell<(PlaneRef, Sketch2d, Option<FeatureId>)>>);

impl Work {
    fn new(doc: Document, mut engine: Engine) -> Work {
        engine.tessellate = false;
        let scene = engine.recompute(&doc);
        // a step back is all that is asked of it
        let mut hist = History::new();
        hist.limit = 1;
        Work { doc, engine, hist, scene, given: vec![] }
    }

    fn unit(&self) -> f64 {
        self.doc.units.factor()
    }

    /// Carries out a command. One that is refused, or leaves a feature with an error that was
    /// not there before, is taken back.
    fn give(&mut self, c: Command) -> Res<Option<FeatureId>> {
        if self.given.len() >= MAX_COMMANDS {
            return no(format!("more than {MAX_COMMANDS} steps"));
        }
        let done = self.hist.apply(&mut self.doc, &c).plain()?;
        let now = self.engine.recompute(&self.doc);
        let fresh = |f: &FeatureId| self.scene.status.get(f).is_none_or(|s| s.errors.is_empty());
        if let Some((f, s)) = now.status.iter().find(|(f, s)| !s.errors.is_empty() && fresh(f)) {
            let name = self.doc.feature(*f).map_or(f.to_string(), |x| x.name.clone());
            let why = format!("{name}: {}", s.errors.join("; "));
            self.hist.undo(&mut self.doc);
            self.scene = self.engine.recompute(&self.doc);
            return no(why);
        }
        self.scene = now;
        self.given.push(c);
        Ok(done.feature)
    }

    fn add(&mut self, kind: FeatureKind) -> Res<FeatureId> {
        match self.give(Command::AddFeature { name: None, kind, index: None })? {
            Some(f) => Ok(f),
            None => no("no feature was made"),
        }
    }

    /// The first body a feature made.
    fn made(&mut self, kind: FeatureKind) -> Res<Dynamic> {
        let f = self.add(kind)?;
        self.first(f)
    }

    fn first(&self, f: FeatureId) -> Res<Dynamic> {
        match self.scene.bodies.iter().map(|b| b.id).filter(|b| b.0 == f).min() {
            Some(b) => dynamic(b),
            None => no(format!("feature {} made no body of its own", f.0)),
        }
    }

    fn solid(&self, kind: PrimitiveKind, at: Option<&Array>) -> Res<FeatureKind> {
        let origin = at.map_or_else(|| Ok(["0", "0", "0"].map(String::from)), sizes3)?;
        Ok(FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin, op: BodyOp::NewBody, targets: vec![] })
    }

    /// A length in millimetres, from a number or an expression.
    fn mm(&self, d: &Dynamic) -> Res<f64> {
        self.scene.params.eval_field(&size(d)?, construct_model::params::Dim::LENGTH).plain()
    }

    fn point(&self, d: &Dynamic) -> Res<[f64; 2]> {
        let Some(a) = d.read_lock::<Array>() else { return no("a point of a sketch is [x, y]") };
        match &a[..] {
            [x, y] => Ok([self.mm(x)?, self.mm(y)?]),
            _ => no("a point of a sketch is [x, y]"),
        }
    }

    fn plane(&mut self, d: &Dynamic) -> Res<PlaneRef> {
        let v = value(d)?;
        Ok(match &v {
            Value::String(s) => PlaneRef::Origin(loose::read(v.clone()).or_else(|_| no(format!("no plane {s}: \"XY\", \"XZ\" or \"YZ\"")))?),
            Value::Number(_) => PlaneRef::Construction(one(d, "a construction plane")?),
            Value::Object(o) if o.contains_key("body") => PlaneRef::Face(one(d, "a face")?),
            _ => one(d, "a plane")?,
        })
    }

    /// The feature of a sketch, put in the design if it is not there yet.
    fn placed(&mut self, s: &Drawing) -> Res<FeatureId> {
        let (plane, sketch, id) = s.0.borrow().clone();
        if let Some(id) = id {
            return Ok(id);
        }
        let id = self.add(FeatureKind::Sketch { plane, sketch, projected: vec![] })?;
        s.0.borrow_mut().2 = Some(id);
        Ok(id)
    }

    fn handle(&self, b: BodyId) -> Res<BodyH> {
        match self.engine.body_handle(b) {
            Some(h) => Ok(h),
            None => no(format!("there is no solid or surface {b}")),
        }
    }

    fn faces(&mut self, d: &Dynamic) -> Res<Array> {
        let b: BodyId = one(d, "a body")?;
        let (h, k) = (self.handle(b)?, self.unit());
        let names = self.engine.face_names(b);
        let all: Vec<String> = names.values().cloned().collect();
        let kernel = self.engine.kernel();
        let mut out = Array::new();
        for f in kernel.faces(h).plain()? {
            let i = kernel.face_info(f).plain()?;
            let Some(name) = names.get(&f) else { continue };
            let kind = match i.kind {
                SurfaceKind::Plane => "flat",
                SurfaceKind::Cylinder => "cylinder",
                SurfaceKind::Cone => "cone",
                SurfaceKind::Sphere => "ball",
                SurfaceKind::Torus => "ring",
                SurfaceKind::Freeform => "free",
            };
            let mut v = json!({
                "body": b, "name": name, "hint": Hint { point: i.point, dir: i.normal, of: naming::pieces(&all, name) },
                "kind": kind, "area": i.area / (k * k), "centre": (i.centroid / k).to_array(), "normal": i.normal.to_array(),
            });
            if let Some((_, d, r)) = i.axis {
                v["radius"] = json!(r / k);
                v["axis"] = json!(d.to_array());
            }
            out.push(dynamic(v)?);
        }
        Ok(out)
    }

    fn edges(&mut self, d: &Dynamic) -> Res<Array> {
        let b: BodyId = one(d, "a body")?;
        let (h, k) = (self.handle(b)?, self.unit());
        let names = self.engine.edge_names(b);
        let all: Vec<String> = names.values().cloned().collect();
        let kernel = self.engine.kernel();
        let mut out = Array::new();
        for e in kernel.edges(h).plain()? {
            let i = kernel.edge_info(e).plain()?;
            let Some(name) = names.get(&e) else { continue };
            let kind = match i.kind {
                CurveKind::Line => "line",
                CurveKind::Circle => "circle",
                CurveKind::Other => "free",
            };
            let mut v = json!({
                "body": b, "name": name, "hint": Hint { point: i.mid, dir: (i.end - i.start).normalize_or_zero(), of: naming::pieces(&all, name) },
                "kind": kind, "length": i.length / k, "start": (i.start / k).to_array(), "end": (i.end / k).to_array(), "middle": (i.mid / k).to_array(),
            });
            if let Some((c, d, r)) = i.circle {
                v["radius"] = json!(r / k);
                v["centre"] = json!((c / k).to_array());
                v["axis"] = json!(d.to_array());
            }
            out.push(dynamic(v)?);
        }
        Ok(out)
    }

    /// Volume, area, centre and bounds, in the unit of the design.
    fn mass(&mut self, d: &Dynamic) -> Res<construct_geom::MassProps> {
        let b: BodyId = one(d, "a body")?;
        let h = self.handle(b)?;
        if !matches!(self.scene.body(b).map(|b| &b.kind), Some(SceneBodyKind::Solid { .. })) {
            return no(format!("{b} is not a solid"));
        }
        self.engine.kernel().mass(h).plain()
    }

    fn combine(&mut self, target: &Dynamic, tools: &Dynamic, op: BodyOp) -> Res<Dynamic> {
        self.add(FeatureKind::Combine { target: one(target, "a body")?, tools: some(tools, "a body")?, op, keep_tools: false })?;
        Ok(target.clone())
    }
}

/// The words for designs.
fn words(l: &mut rhai::Engine, at: &Rc<RefCell<Work>>) {
    // a word whose arguments follow the design it works on
    macro_rules! word {
        ($name:literal, |$w:ident $(, $a:ident : $t:ty)*| -> $r:ty $body:block) => {{
            let at = at.clone();
            l.register_fn($name, move |$($a: $t),*| -> Res<$r> {
                #[allow(unused_mut)]
                let mut $w = at.borrow_mut();
                $body
            });
        }};
    }
    type D = Dynamic;

    word!("param", |w, name: &str, expr: D| -> () { w.give(Command::SetParam { name: name.into(), expr: size(&expr)?, comment: String::new() }).map(drop) });
    word!("value", |w, expr: D| -> f64 {
        // whatever it measures, in units of the design and in degrees
        let text = size(&expr)?;
        let ev = &w.scene.params;
        let e = construct_model::params::Expr::parse(&text).plain()?;
        let q = e.eval_in(w.unit(), &|n| ev.get(n)).plain()?;
        Ok(q.value / w.unit().powi(q.dim.length as i32) / 1f64.to_radians().powi(q.dim.angle as i32))
    });

    word!("block", |w, x: D, y: D, z: D| -> D { let k = w.solid(PrimitiveKind::Box { x: size(&x)?, y: size(&y)?, z: size(&z)? }, None)?; w.made(k) });
    word!("block", |w, x: D, y: D, z: D, at: Array| -> D { let k = w.solid(PrimitiveKind::Box { x: size(&x)?, y: size(&y)?, z: size(&z)? }, Some(&at))?; w.made(k) });
    word!("cylinder", |w, r: D, h: D| -> D { let k = w.solid(PrimitiveKind::Cylinder { radius: size(&r)?, height: size(&h)? }, None)?; w.made(k) });
    word!("cylinder", |w, r: D, h: D, at: Array| -> D { let k = w.solid(PrimitiveKind::Cylinder { radius: size(&r)?, height: size(&h)? }, Some(&at))?; w.made(k) });
    word!("cone", |w, a: D, b: D, h: D| -> D { let k = w.solid(PrimitiveKind::Cone { r1: size(&a)?, r2: size(&b)?, height: size(&h)? }, None)?; w.made(k) });
    word!("cone", |w, a: D, b: D, h: D, at: Array| -> D { let k = w.solid(PrimitiveKind::Cone { r1: size(&a)?, r2: size(&b)?, height: size(&h)? }, Some(&at))?; w.made(k) });
    word!("ball", |w, r: D| -> D { let k = w.solid(PrimitiveKind::Sphere { radius: size(&r)? }, None)?; w.made(k) });
    word!("ball", |w, r: D, at: Array| -> D { let k = w.solid(PrimitiveKind::Sphere { radius: size(&r)? }, Some(&at))?; w.made(k) });
    word!("ring", |w, a: D, b: D| -> D { let k = w.solid(PrimitiveKind::Torus { major: size(&a)?, minor: size(&b)? }, None)?; w.made(k) });
    word!("ring", |w, a: D, b: D, at: Array| -> D { let k = w.solid(PrimitiveKind::Torus { major: size(&a)?, minor: size(&b)? }, Some(&at))?; w.made(k) });

    // sketches
    l.register_type_with_name::<Drawing>("Sketch");
    word!("sketch", |w, plane: D| -> Drawing { Ok(Drawing(Rc::new(RefCell::new((w.plane(&plane)?, Sketch2d::default(), None))))) });
    word!("sketch", |w, plane: D, offset: D| -> Drawing {
        let base = w.plane(&plane)?;
        let p = w.add(FeatureKind::ConstructionPlane { base, offset: size(&offset)? })?;
        Ok(Drawing(Rc::new(RefCell::new((PlaneRef::Construction(p), Sketch2d::default(), None)))))
    });
    macro_rules! draw {
        ($name:literal, |$w:ident, $s:ident $(, $a:ident : $t:ty)*| $body:block) => {{
            let at = at.clone();
            l.register_fn($name, move |d: &mut Drawing $(, $a: $t)*| -> Res<()> {
                let $w = at.borrow();
                let mut d = d.0.borrow_mut();
                if d.2.is_some() {
                    return no("something was made from this sketch already: draw before that, or begin another");
                }
                let $s = &mut d.1;
                $body
                Ok(())
            });
        }};
    }
    draw!("line", |w, s, a: D, b: D| { s.add_line_xy(w.point(&a)?, w.point(&b)?); });
    draw!("rect", |w, s, a: D, b: D| { s.add_rectangle(w.point(&a)?, w.point(&b)?); });
    draw!("circle", |w, s, c: D, r: D| { s.add_circle(w.point(&c)?, w.mm(&r)?); });
    draw!("arc", |w, s, c: D, r: D, from: D, to: D| {
        let deg = |d: &D| w.scene.params.eval_field(&size(d)?, construct_model::params::Dim::ANGLE).plain();
        s.add_arc(w.point(&c)?, w.mm(&r)?, deg(&from)?, deg(&to)?);
    });
    draw!("polygon", |w, s, pts: Array| {
        if pts.len() < 3 {
            return no("a polygon has three points or more");
        }
        s.add_polygon(&pts.iter().map(|p| w.point(p)).collect::<Res<Vec<_>>>()?);
    });
    draw!("spline", |w, s, pts: Array, closed: bool| {
        if pts.len() < 2 {
            return no("a spline has two points or more");
        }
        s.add_spline(&pts.iter().map(|p| w.point(p)).collect::<Res<Vec<_>>>()?, closed);
    });
    word!("place", |w, s: Drawing| -> i64 { w.placed(&s).map(|f| f.0 as i64) });
    // where a point in space lies in a sketch on a face
    word!("on_face", |w, face: D, p: Array| -> D {
        let f: FaceRef = one(&face, "a face")?;
        let Some(h) = f.hint else { return no("take the face from faces()") };
        let mut q = DVec3::ZERO;
        for (i, s) in sizes3(&p)?.into_iter().enumerate() {
            q[i] = w.mm(&s.into())?;
        }
        let l: DVec2 = face_frame(h.point, h.dir).to_local(q);
        dynamic((l / w.unit()).to_array())
    });

    // features from sketches
    fn extrude(w: &mut Work, s: &Drawing, d: &Dynamic, how: BodyOp, targets: Vec<BodyId>) -> Res<FeatureId> {
        let sketch = w.placed(s)?;
        w.add(FeatureKind::Extrude { sketch, profiles: vec![], extent: Extent::Distance(size(d)?), op: how, targets, taper: String::new(), faces: vec![], wall: None })
    }
    fn revolve(w: &mut Work, s: &Drawing, about: &str, angle: &Dynamic, how: BodyOp, targets: Vec<BodyId>) -> Res<FeatureId> {
        let sketch = w.placed(s)?;
        w.add(FeatureKind::Revolve { sketch, profiles: vec![], axis: AxisRef::Origin(axis(about)?), angle: size(angle)?, op: how, targets, faces: vec![] })
    }
    word!("extrude", |w, s: Drawing, d: D| -> D { let f = extrude(&mut w, &s, &d, BodyOp::NewBody, vec![])?; w.first(f) });
    word!("extrude", |w, s: Drawing, d: D, how: &str, on: D| -> () { extrude(&mut w, &s, &d, op(how)?, some(&on, "a body")?).map(drop) });
    word!("revolve", |w, s: Drawing, about: &str, angle: D| -> D { let f = revolve(&mut w, &s, about, &angle, BodyOp::NewBody, vec![])?; w.first(f) });
    word!("revolve", |w, s: Drawing, about: &str, angle: D, how: &str, on: D| -> () { revolve(&mut w, &s, about, &angle, op(how)?, some(&on, "a body")?).map(drop) });

    /// Profiles in order: sketches with one outline each, and flat faces.
    fn loft(w: &mut Work, all: Array, how: BodyOp, targets: Vec<BodyId>) -> Res<FeatureId> {
        let mut sections = vec![];
        for s in all {
            sections.push(match s.clone().try_cast::<Drawing>() {
                Some(d) => LoftSection::of(w.placed(&d)?, None),
                None => LoftSection::on(one(&s, "a sketch or a flat face")?),
            });
        }
        w.add(FeatureKind::Loft { sections, ruled: false, way: Default::default(), op: how, targets })
    }
    fn sweep(w: &mut Work, s: &Drawing, along: &Drawing, how: BodyOp, targets: Vec<BodyId>) -> Res<FeatureId> {
        let (sketch, path) = (w.placed(s)?, w.placed(along)?);
        w.add(FeatureKind::Sweep { sketch, profiles: vec![], path: PathRef { sketch: path, curves: vec![], edges: vec![] }, way: Default::default(), op: how, targets })
    }
    fn pipe(w: &mut Work, along: &Drawing, wide: &Dynamic, how: BodyOp, targets: Vec<BodyId>) -> Res<FeatureId> {
        let path = PathRef { sketch: w.placed(along)?, curves: vec![], edges: vec![] };
        w.add(FeatureKind::Pipe { path, diameter: size(wide)?, wall: String::new(), op: how, targets })
    }
    word!("loft", |w, all: Array| -> D { let f = loft(&mut w, all, BodyOp::NewBody, vec![])?; w.first(f) });
    word!("loft", |w, all: Array, how: &str, on: D| -> () { loft(&mut w, all, op(how)?, some(&on, "a body")?).map(drop) });
    word!("sweep", |w, s: Drawing, along: Drawing| -> D { let f = sweep(&mut w, &s, &along, BodyOp::NewBody, vec![])?; w.first(f) });
    word!("sweep", |w, s: Drawing, along: Drawing, how: &str, on: D| -> () { sweep(&mut w, &s, &along, op(how)?, some(&on, "a body")?).map(drop) });
    word!("pipe", |w, along: Drawing, wide: D| -> D { let f = pipe(&mut w, &along, &wide, BodyOp::NewBody, vec![])?; w.first(f) });
    word!("pipe", |w, along: Drawing, wide: D, how: &str, on: D| -> () { pipe(&mut w, &along, &wide, op(how)?, some(&on, "a body")?).map(drop) });

    // changes to bodies
    word!("join", |w, a: D, b: D| -> D { w.combine(&a, &b, BodyOp::Join) });
    word!("cut", |w, a: D, b: D| -> D { w.combine(&a, &b, BodyOp::Cut) });
    word!("common", |w, a: D, b: D| -> D { w.combine(&a, &b, BodyOp::Intersect) });
    word!("fillet", |w, e: D, r: D| -> () { w.add(FeatureKind::Fillet { edges: some(&e, "an edge")?, radius: size(&r)?, radius_end: String::new(), how: Default::default() }).map(drop) });
    word!("chamfer", |w, e: D, d: D| -> () { w.add(FeatureKind::Chamfer { edges: some(&e, "an edge")?, distance: size(&d)?, kind: Default::default(), second: String::new(), flip: false }).map(drop) });
    word!("shell", |w, b: D, open: D, t: D| -> () { w.add(FeatureKind::Shell { body: one(&b, "a body")?, open_faces: some(&open, "a face")?, thickness: size(&t)? }).map(drop) });
    word!("shift", |w, b: D, by: Array| -> () { w.add(FeatureKind::Move { bodies: some(&b, "a body")?, translate: sizes3(&by)?, axis: OriginAxis::Z, angle: "0".into() }).map(drop) });
    word!("turn", |w, b: D, about: &str, angle: D| -> () { w.add(FeatureKind::Move { bodies: some(&b, "a body")?, translate: ["0", "0", "0"].map(String::from), axis: axis(about)?, angle: size(&angle)? }).map(drop) });

    // anything else there is
    word!("feature", |w, kind: &str, with: Map| -> i64 {
        let kind = loose::read(json!({ kind: value(&with.into())? })).or_else(|e| no(format!("{kind}: {e}")))?;
        w.add(kind).map(|f| f.0 as i64)
    });
    word!("command", |w, c: Map| -> D {
        let c = one(&c.into(), "a command")?;
        w.give(c).map(|f| f.map_or(D::UNIT, |f| (f.0 as i64).into()))
    });
    word!("body", |w, f: i64| -> D { w.first(FeatureId(u32::try_from(f).plain()?)) });
    word!("remove", |w, f: i64| -> () { w.give(Command::DeleteFeatures { ids: vec![FeatureId(u32::try_from(f).plain()?)], cascade: false }).map(drop) });
    word!("rename", |w, b: D, name: &str| -> () { w.give(Command::RenameBody { body: one(&b, "a body")?, name: name.into() }).map(drop) });

    // questions
    word!("bodies", |w| -> Array { w.scene.bodies.iter().map(|b| dynamic(b.id)).collect() });
    word!("name_of", |w, b: D| -> String { let b: BodyId = one(&b, "a body")?; w.scene.body(b).map(|b| b.name.clone()).map_or_else(|| no(format!("there is no body {b}")), Ok) });
    word!("faces", |w, b: D| -> Array { w.faces(&b) });
    word!("edges", |w, b: D| -> Array { w.edges(&b) });
    word!("volume", |w, b: D| -> f64 { Ok(w.mass(&b)?.volume / w.unit().powi(3)) });
    word!("area", |w, b: D| -> f64 { Ok(w.mass(&b)?.area / w.unit().powi(2)) });
    // whether volume, area and centre are exact sums, or measured on a fine mesh
    word!("exact", |w, b: D| -> bool { Ok(!w.mass(&b)?.about) });
    word!("centre", |w, b: D| -> D { dynamic((w.mass(&b)?.centroid / w.unit()).to_array()) });
    word!("bounds", |w, b: D| -> D {
        let h = one(&b, "a body").and_then(|b| w.handle(b))?;
        let (lo, hi) = w.engine.kernel().bounds(h).plain()?;
        dynamic([(lo / w.unit()).to_array(), (hi / w.unit()).to_array()])
    });
    word!("overlap", |w, a: D, b: D| -> f64 {
        let v = [one(&a, "a body")?, one(&b, "a body")?];
        let k = w.unit().powi(3);
        Ok(w.engine.interference(&v, 0.0).plain()?.iter().map(|i| i.volume).sum::<f64>() / k)
    });
}
