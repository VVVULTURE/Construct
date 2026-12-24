//! The 3D viewport renderer: shaded triangles and lines drawn inside egui's render pass
//! (which has a depth buffer and MSAA when the window is created with them).

use egui_wgpu::wgpu;
use std::sync::Arc;
use wgpu::util::DeviceExt;

pub const MSAA: u32 = 4;
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24Plus;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vtx {
    pub pos: [f32; 3],
    pub nrm: [f32; 3],
    pub col: [f32; 3],
    /// Surface finish: metalness, roughness, clearness (0..1 each).
    pub fin: [f32; 3],
}

/// A corner of a surface with pictures on it.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PicVtx {
    pub vtx: Vtx,
    /// Which, as `construct_render::gpu::Packed::on` has it.
    pub on: u32,
    /// A colour over them, and how much of it, of 255: what is selected, or stands back.
    pub tint: [u8; 4],
}

/// Where one body stands, and a colour over its own: as much of it as the last number says.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Stood {
    /// Three rows of a matrix.
    pub place: [[f32; 4]; 3],
    pub tint: [f32; 4],
}

impl Stood {
    /// Where the design has it, as it is.
    pub const STILL: Stood = Stood { place: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], tint: [0.0; 4] };

    pub fn new(at: &glam::DAffine3, tint: Option<&([f32; 3], f32)>) -> Stood {
        let m = at.matrix3.transpose();
        let row = |r: glam::DVec3, t: f64| r.extend(t).as_vec4().to_array();
        Stood {
            place: [row(m.x_axis, at.translation.x), row(m.y_axis, at.translation.y), row(m.z_axis, at.translation.z)],
            tint: tint.map_or([0.0; 4], |([r, g, b], much)| [*r, *g, *b, *much]),
        }
    }
}

/// How the bodies stand, where that is not as they were drawn: for each of `DrawData::parts`,
/// and whether it is seen. Moving them is then no more than this.
#[derive(Default)]
pub struct Stand {
    pub rev: u64,
    pub all: Vec<(Stood, bool)>,
}

/// A plain matte-plastic finish for lines and overlays.
pub const NO_FINISH: [f32; 3] = [0.0, 0.5, 0.0];

/// How the viewport draws bodies (Fusion's visual styles).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    ShadedEdges,
    Shaded,
    ShadedHidden,
    Wireframe,
}

impl Style {
    pub const ALL: [(Style, &'static str); 4] = [
        (Style::ShadedEdges, "Shaded with visible edges"),
        (Style::Shaded, "Shaded"),
        (Style::ShadedHidden, "Shaded with hidden edges"),
        (Style::Wireframe, "Wireframe"),
    ];
    pub fn from_u8(v: u8) -> Style {
        Style::ALL.get(v as usize).map(|s| s.0).unwrap_or(Style::ShadedEdges)
    }
    pub fn index(self) -> u8 {
        Style::ALL.iter().position(|s| s.0 == self).unwrap_or(0) as u8
    }
    pub fn edges(self) -> bool {
        self != Style::Shaded
    }
}

/// Vertices on their way to the graphics card. Once there they are not kept here as well: they
/// are most of what a large design takes.
#[cfg_attr(not(test), allow(dead_code))]
pub struct Once<V>(std::sync::Mutex<Vec<V>>, usize);

impl<V> From<Vec<V>> for Once<V> {
    fn from(v: Vec<V>) -> Self {
        let n = v.len();
        Once(std::sync::Mutex::new(v), n)
    }
}

impl<V> Default for Once<V> {
    fn default() -> Self {
        vec![].into()
    }
}

impl<V> Once<V> {
    #[cfg_attr(not(test), allow(dead_code))]
    /// How many there are or were.
    pub fn len(&self) -> usize {
        self.1
    }
    fn take(&self) -> Vec<V> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// Triangles of the geometry drawn once more in one colour: what is selected or pointed at.
pub struct Marked {
    /// Those with pictures on them, or the others.
    pub pictured: bool,
    /// Which of `Top::colours`.
    pub colour: usize,
    /// Their vertices, and the body in the order of the scene.
    pub runs: Vec<std::ops::Range<u32>>,
    pub body: usize,
}

/// What lies over the geometry and changes with the pointer, the selection and the view.
#[derive(Default)]
pub struct Top {
    pub rev: u64,
    pub colours: [[f32; 3]; 2],
    pub marked: Vec<Marked>,
    /// Edges selected or pointed at, and which body each stretch of them is of.
    pub edges: Vec<Vtx>,
    pub edges_of: Vec<(std::ops::Range<u32>, u32)>,
    /// The ground's grid.
    pub lines: Vec<Vtx>,
}

/// Geometry to draw; replaced wholesale when the scene or its colours change.
#[derive(Default)]
pub struct DrawData {
    pub rev: u64,
    /// Where each body's faces, faces with pictures and edges are, in the order of the scene.
    pub parts: Vec<[std::ops::Range<u32>; 3]>,
    /// The box round each as it was drawn; none of one that is not.
    pub boxes: Vec<Option<(glam::Vec3, glam::Vec3)>>,
    pub tris: Once<Vtx>,
    /// Triangles with pictures on them, how those lie, and their pixels.
    pub pictured: Once<PicVtx>,
    pub rows: Vec<[u32; 4]>,
    pub pixels: Arc<Vec<[u32; 4]>>,
    /// Which of the triangles are of clear materials: their vertices, plain and with pictures.
    pub clear: [Vec<std::ops::Range<u32>>; 2],
    pub lines: Vec<Vtx>,
    /// Body edges: drawn like lines, and dashed where hidden in that visual style.
    pub edges: Vec<Vtx>,
    /// Lines drawn without depth test (overlays such as section curves).
    pub xray_lines: Vec<Vtx>,
    /// Translucent triangles (construction planes): hidden by bodies in front, hiding nothing.
    pub glass: Vec<Vtx>,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    vp: [[f32; 4]; 4],
    eye: [f32; 4],
    light: [f32; 4],
    /// x: zebra stripes, y: material finishes (2: in the light of the pictures), z: stripe count, w: analysis (0 none,
    /// 1 draft, 2 curvature map, 3 environment map, 4 tool radius, 5 reach)
    mode: [f32; 4],
    /// Draft: pull direction and sin(threshold angle). Curvature: w is the reference radius.
    ana: [f32; 4],
    /// x: the model's size, for the scale of procedural textures; then the way to the eye where
    /// it is the same from everywhere.
    ext: [f32; 4],
    /// A colour in place of a surface's own, where w is 1.
    over: [f32; 4],
}

pub struct Buf {
    /// Vertices and how many: more than one where they do not fit the largest buffer the
    /// graphics card takes.
    parts: Vec<(wgpu::Buffer, u32)>,
}

impl Buf {
    fn draw(&self, pass: &mut wgpu::RenderPass<'static>) {
        for (b, n) in &self.parts {
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..*n, 0..1);
        }
    }

    fn len(&self) -> u32 {
        self.parts.iter().map(|p| p.1).sum()
    }

    /// Some of the vertices, in the order of all of them, each stretch where its body stands.
    pub fn draw_runs(&self, pass: &mut wgpu::RenderPass<'static>, runs: &[Stretch]) {
        let mut from = 0;
        for (b, n) in &self.parts {
            let mine = |(r, at): &Stretch| Some((r.start.max(from) - from..r.end.min(from + n).checked_sub(from)?, *at)).filter(|r| r.0.start < r.0.end);
            let mut bound = false;
            for (r, at) in runs.iter().filter_map(mine) {
                if !std::mem::replace(&mut bound, true) {
                    pass.set_vertex_buffer(0, b.slice(..));
                }
                pass.draw(r, at..at + 1);
            }
            from += n;
        }
    }
}

/// Vertices one after another, and where in the buffer of places it says how they stand; the
/// first there is for all that stand still.
pub type Stretch = (std::ops::Range<u32>, u32);

/// Runs, in order, cut where another body begins that stands otherwise, without the bodies that
/// are not seen. `which` of the three kinds of vertices they are.
fn stood(runs: &[std::ops::Range<u32>], parts: &[[std::ops::Range<u32>; 3]], which: usize, stand: &Stand) -> Vec<Stretch> {
    if stand.all.len() != parts.len() || parts.is_empty() {
        return runs.iter().map(|r| (r.clone(), 0)).collect();
    }
    let mut out: Vec<Stretch> = vec![];
    let mut i = 0;
    for (k, (part, (how, seen))) in parts.iter().zip(&stand.all).enumerate() {
        let part = &part[which];
        if part.is_empty() {
            continue;
        }
        while runs.get(i).is_some_and(|r| r.end <= part.start) {
            i += 1;
        }
        let at = if *how == Stood::STILL { 0 } else { k as u32 + 1 };
        for r in runs[i..].iter().take_while(|r| r.start < part.end).filter(|_| *seen) {
            let r = r.start.max(part.start)..r.end.min(part.end);
            match out.last_mut() {
                Some((l, a)) if l.end == r.start && *a == at => l.end = r.end,
                _ => out.push((r, at)),
            }
        }
    }
    out
}

/// How marked triangles are asked for: as runs, or one by one where they are too scattered for
/// that; those by the part of the buffer they are in, and the body they are of.
enum Marks {
    Runs(Vec<std::ops::Range<u32>>),
    Each(Vec<(usize, wgpu::Buffer, u32, usize)>),
}

/// What some runs leave of so many vertices.
fn left_by(mut runs: Vec<std::ops::Range<u32>>, all: u32) -> Vec<std::ops::Range<u32>> {
    runs.sort_by_key(|r| r.start);
    let (mut at, mut out) = (0, vec![]);
    for r in runs {
        if r.start > at {
            out.push(at..r.start);
        }
        at = at.max(r.end);
    }
    if at < all {
        out.push(at..all);
    }
    out
}

/// What two lists of runs have in common, both in order.
fn shared(a: &[std::ops::Range<u32>], b: &[std::ops::Range<u32>]) -> Vec<std::ops::Range<u32>> {
    let (mut i, mut j, mut out) = (0, 0, vec![]);
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        let r = x.start.max(y.start)..x.end.min(y.end);
        if !r.is_empty() {
            out.push(r);
        }
        if x.end < y.end { i += 1 } else { j += 1 }
    }
    out
}

/// The pipelines of clear materials, for faces and for those with pictures.
struct Clear {
    /// What is not clear, and the same over itself.
    solid: wgpu::RenderPipeline,
    again: wgpu::RenderPipeline,
    /// What a surface lets through of what is behind it, and what it adds.
    dims: wgpu::RenderPipeline,
    adds: wgpu::RenderPipeline,
}

/// More runs than this are drawn as single vertices, in one go.
const RUNS: usize = 1000;

impl Marks {
    fn new(device: &wgpu::Device, of: &Buf, runs: &[std::ops::Range<u32>], body: usize) -> Marks {
        if runs.len() <= RUNS {
            return Marks::Runs(runs.to_vec());
        }
        let (mut from, mut out) = (0, vec![]);
        for (i, (_, n)) in of.parts.iter().enumerate() {
            let all: Vec<u32> = runs.iter().flat_map(|r| r.start.max(from)..r.end.min(from + n)).map(|v| v - from).collect();
            if !all.is_empty() {
                out.push((i, device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("marked"), contents: bytemuck::cast_slice(&all), usage: wgpu::BufferUsages::INDEX }), all.len() as u32, body));
            }
            from += n;
        }
        Marks::Each(out)
    }

    /// `runs` are its own as they stand now.
    fn draw(&self, of: &Buf, runs: &[Stretch], stand: &Stand, pass: &mut wgpu::RenderPass<'static>) {
        match self {
            Marks::Runs(_) => of.draw_runs(pass, runs),
            Marks::Each(all) => {
                for (i, b, n, body) in all {
                    let at = match stand.all.get(*body) {
                        Some((_, false)) => continue,
                        Some(_) => *body as u32 + 1,
                        None => 0,
                    };
                    pass.set_vertex_buffer(0, of.parts[*i].0.slice(..));
                    pass.set_index_buffer(b.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*n, 0, at..at + 1);
                }
            }
        }
    }
}

#[derive(Default)]
struct Now {
    rest: [Vec<Stretch>; 2],
    edges: Vec<Stretch>,
    marks: Vec<Vec<Stretch>>,
    through: Vec<Vec<Stretch>>,
    top_edges: Vec<Stretch>,
}

/// What draws, for what stands still or for what may move.
struct Pipes {
    tri: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    xray: wgpu::RenderPipeline,
    hidden: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
    pic: Option<wgpu::RenderPipeline>,
    /// Faces and faces with pictures over themselves.
    again: (wgpu::RenderPipeline, Option<wgpu::RenderPipeline>),
    clear: [Option<Clear>; 2],
    /// The shadow on the ground.
    ground: wgpu::RenderPipeline,
}

/// What pipelines are made from.
struct Layouts {
    format: wgpu::TextureFormat,
    plain: wgpu::PipelineLayout,
    /// Where the device shows pictures.
    pictures: Option<wgpu::PipelineLayout>,
    /// Whether it casts shadows, see [`casts_shadows`].
    shades: bool,
}

pub struct Resources {
    layouts: Layouts,
    still: Pipes,
    /// For what may stand elsewhere, for the light of the render, and for both: each only once
    /// it is wanted.
    others: [Option<Pipes>; 3],
    ubuf: wgpu::Buffer,
    live: wgpu::Buffer,
    shadows: crate::shade::Shadows,
    timer: Option<crate::clock::Timer>,
    /// How the first group of what the shaders read lies.
    lies: wgpu::BindGroupLayout,
    /// Whether its table is in it: only once it is wanted.
    tabled: bool,
    bind: wgpu::BindGroup,
    /// The same with each colour of what is marked.
    marking: [(wgpu::Buffer, wgpu::BindGroup); 2],
    /// Clear surfaces in the order drawn: with pictures or not, a colour they are marked in, which.
    through: Vec<(bool, Option<usize>, Vec<std::ops::Range<u32>>)>,
    top_rev: u64,
    marks: Vec<(bool, usize, Marks)>,
    /// Where bodies stand: that of all that are still, and one for each.
    places: wgpu::Buffer,
    stand_rev: u64,
    /// What is to be drawn as it stands: the faces, those with pictures, the edges, the marks,
    /// the clear surfaces and the marked edges.
    now: Now,
    /// What is left to draw in its own colours, plain and with pictures; none: all of it.
    rest: [Option<Vec<std::ops::Range<u32>>>; 2],
    top_edges: Option<Buf>,
    top_lines: Option<Buf>,
    rev: u64,
    tris: Option<Buf>,
    /// Where the device shows pictures.
    pic: Option<wgpu::BindGroupLayout>,
    pictured: Option<(Buf, wgpu::BindGroup)>,
    /// The pixels on the graphics card, kept while they are the same.
    pixels: Option<(Arc<Vec<[u32; 4]>>, wgpu::Buffer)>,
    lines: Option<Buf>,
    edges: Option<Buf>,
    xlines: Option<Buf>,
    glass: Option<Buf>,
}

const SHADER: &str = r#"
struct U { vp: mat4x4<f32>, eye: vec4<f32>, light: vec4<f32>, mode: vec4<f32>, ana: vec4<f32>, ext: vec4<f32>, over: vec4<f32>, };
@group(0) @binding(0) var<uniform> u: U;
struct VO {
    @invariant @builtin(position) pos: vec4<f32>,
    @location(0) n: vec3<f32>,
    @location(1) c: vec3<f32>,
    @location(2) w: vec3<f32>,
    @location(3) f: vec3<f32>,
    @location(4) own: vec3<f32>, //moving
    @location(5) face: vec3<f32>, //moving
};
// How a body stands: rows of a matrix, and a colour over its own.
struct Stood { @location(6) x: vec4<f32>, @location(7) y: vec4<f32>, @location(8) z: vec4<f32>, @location(9) tint: vec4<f32>, }; //moving
fn placed(s: Stood, p: vec4<f32>) -> vec3<f32> { return vec3<f32>(dot(s.x, p), dot(s.y, p), dot(s.z, p)); } //moving
// (lines have no normal, and keep their colour)
fn tinted(s: Stood, n: vec3<f32>, c: vec3<f32>) -> vec3<f32> { return mix(c, s.tint.xyz, select(0.0, s.tint.w, any(n != vec3<f32>(0.0)))); } //moving
@vertex fn vs(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) c: vec3<f32>, @location(3) f: vec3<f32>, s: Stood) -> VO { //moving
@vertex fn vs(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) c: vec3<f32>, @location(3) f: vec3<f32>) -> VO { //still
    var o: VO;
    o.pos = u.vp * vec4<f32>(p, 1.0); //still
    o.n = n; o.c = c; o.w = p; o.f = f; //still
    let w = placed(s, vec4<f32>(p, 1.0)); //moving
    o.pos = u.vp * vec4<f32>(w, 1.0); //moving
    o.n = placed(s, vec4<f32>(n, 0.0)); o.c = tinted(s, n, c); o.w = w; o.f = f; o.own = p; o.face = n; //moving
    return o;
}
// A soft studio environment: bright overhead softbox, grey walls, dark floor.
fn env(r: vec3<f32>) -> vec3<f32> {
    let up = r.z;
    let floor = vec3<f32>(0.22, 0.22, 0.23);
    let wall = vec3<f32>(0.55, 0.57, 0.61);
    let top = vec3<f32>(0.95, 0.96, 0.98);
    var c = mix(floor, wall, smoothstep(-0.25, 0.05, up));
    c = mix(c, top, smoothstep(0.35, 0.85, up));
    // a horizon strip light, which gives curved metal its tell-tale streak
    c += vec3<f32>(0.55) * smoothstep(0.07, 0.0, abs(up - 0.12));
    return c;
}
// The light of the traced pictures on a surface with its texture.
fn in_light(v: VO, n: vec3<f32>, to_eye: vec3<f32>) -> Lit {
    let vd = select(to_eye, u.ext.yzw, any(u.ext.yzw != vec3<f32>(0.0)));
    let pat = floor(v.f.z * 0.5 + 0.01);
    var base = pow(max(v.c, vec3<f32>(0.0)), vec3<f32>(2.2));
    var rough = v.f.y;
    if (pat > 0.5) {
        let pr = pattern_shade(u32(pat), v.own, normalize(v.face), base, rough, u.ext.x);
        base = pr.xyz;
        rough = pr.w;
    }
    return live_light(v.w, n, dot(n, v.n) > 0.0, vd, base, v.f.x, rough);
}
fn shaded(v: VO) -> vec4<f32> {
    var n = normalize(v.n);
    let vd = normalize(u.eye.xyz - v.w);
    if (dot(n, vd) < 0.0) { n = -n; }
    let r = reflect(-vd, n);
    let shade = 0.55 + 0.45 * max(dot(n, vd), 0.0);
    if (u.mode.w > 0.5 && u.mode.w < 1.5) {
        // draft analysis: the face's angle to the pull direction, from its outward normal.
        // Green: positive draft past the threshold; red: negative; yellow: within it.
        let s = dot(normalize(v.n), normalize(u.ana.xyz));
        let t = max(u.ana.w, 1e-4);
        let band = max(fwidth(s), 1e-4);
        let pos = smoothstep(t - band, t + band, s);
        let neg = smoothstep(t - band, t + band, -s);
        var c = vec3<f32>(0.98, 0.84, 0.18);
        c = mix(c, vec3<f32>(0.20, 0.78, 0.30), pos);
        c = mix(c, vec3<f32>(0.90, 0.22, 0.20), neg);
        return vec4<f32>(c * shade, 1.0);
    }
    if (u.mode.w > 3.5) {
        // tool radius and reach: the colours are worked out with the model
        return vec4<f32>(v.c * shade, 1.0);
    }
    if (u.mode.w > 2.5) {
        // environment map: a mirror in a room of even lines under a bright lamp, so that the
        // lines show how the surface bends and break where it has a crease
        let up = clamp(r.z, -1.0, 1.0);
        var c = mix(vec3<f32>(0.30, 0.24, 0.18), vec3<f32>(0.50, 0.42, 0.32), smoothstep(-1.0, 0.0, up));
        if (up > 0.0) { c = mix(vec3<f32>(0.78, 0.86, 0.95), vec3<f32>(0.16, 0.34, 0.66), smoothstep(0.0, 0.9, up)); }
        let high = asin(up) * 9.0 / 3.14159;
        let wide = atan2(r.y, r.x) * 6.0 / 3.14159;
        let a = abs(fract(high - 0.5) - 0.5) / max(fwidth(high), 1e-4);
        // (the turn jumps once round, so its width is taken from the direction itself)
        let flat = max(length(r.xy), 1e-3);
        let b = abs(fract(wide - 0.5) - 0.5) / max(length(fwidth(r.xy)) / flat * 6.0 / 3.14159, 1e-4);
        c = mix(vec3<f32>(0.05, 0.06, 0.08), c, smoothstep(0.5, 1.6, min(a, b)));
        c = mix(c, vec3<f32>(1.0, 0.98, 0.92), smoothstep(0.93, 0.95, dot(r, normalize(vec3<f32>(0.4, -0.5, 0.77)))));
        return vec4<f32>(c, 1.0);
    }
    if (u.mode.w > 1.5) {
        // curvature map: how fast the display normal turns per unit length (1/radius),
        // scaled so the reference radius sits in the middle of the scale
        let nn = normalize(v.n);
        let kx = length(dpdx(nn)) / max(length(dpdx(v.w)), 1e-6);
        let ky = length(dpdy(nn)) / max(length(dpdy(v.w)), 1e-6);
        let x = clamp(max(kx, ky) * u.ana.w * 0.5, 0.0, 1.0);
        var c = mix(vec3<f32>(0.15, 0.35, 0.95), vec3<f32>(0.15, 0.85, 0.85), smoothstep(0.0, 0.25, x));
        c = mix(c, vec3<f32>(0.25, 0.85, 0.30), smoothstep(0.25, 0.5, x));
        c = mix(c, vec3<f32>(0.98, 0.88, 0.20), smoothstep(0.5, 0.75, x));
        c = mix(c, vec3<f32>(0.92, 0.22, 0.18), smoothstep(0.75, 1.0, x));
        return vec4<f32>(c * shade, 1.0);
    }
    if (u.mode.x > 0.5) {
        // zebra: stripes of the reflected direction, so their flow shows curvature and
        // their breaks show where faces meet without tangency or curvature continuity
        // tubes of light along world X: the stripe is the reflected ray's angle about X
        let t = atan2(r.z, r.y) * u.mode.z / 3.14159;
        let w = max(fwidth(t), 1e-4);
        let s = clamp(sin(t * 3.14159) / (w * 3.14159 * 1.5) * 0.5 + 0.5, 0.0, 1.0);
        let z = mix(vec3<f32>(0.06), vec3<f32>(0.96), s);
        return vec4<f32>(z, 1.0);
    }
    let l = normalize(u.light.xyz);
    let key = max(dot(n, l), 0.0);
    let head = max(dot(n, vd), 0.0);
    let h = normalize(l + vd);
    let sky = 0.5 + 0.5 * n.z;
    if (u.mode.y < 0.5) {
        let spec = pow(max(dot(n, h), 0.0), 48.0) * 0.25;
        let col = v.c * (0.18 + 0.12 * sky + 0.45 * head + 0.30 * key) + vec3<f32>(spec);
        return vec4<f32>(col, 1.0);
    }
    if (u.mode.y > 1.5) {
        let l = in_light(v, n, vd);
        return vec4<f32>(live_shown(l.shines + l.scatters), 1.0);
    }
    let metal = v.f.x;
    // z packs the clear amount (0..1) and the texture pattern (in steps of 2)
    let pat = floor(v.f.z * 0.5 + 0.01);
    let clear = v.f.z - pat * 2.0;
    var base = v.c;
    var rough = clamp(v.f.y, 0.03, 1.0);
    if (pat > 0.5) {
        let pr = pattern_shade(u32(pat), v.own, normalize(v.face), base, rough, u.ext.x);
        base = pr.xyz;
        rough = clamp(pr.w, 0.03, 1.0);
    }
    let diffuse = base * (0.16 + 0.12 * sky + 0.42 * head + 0.30 * key);
    let f0 = mix(vec3<f32>(0.04), base, metal);
    let fres = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - head, 5.0);
    // rough surfaces see a blurred environment: lean toward the normal's view of it
    let blur = mix(env(r), env(n) * 0.8 + vec3<f32>(0.08), rough * rough);
    let refl = blur * fres * (1.0 - 0.6 * rough);
    let shin = mix(400.0, 8.0, rough);
    let spec = pow(max(dot(n, h), 0.0), shin) * (1.0 - rough) * 0.9;
    // metals have no diffuse, but a real studio lights them from every side
    let metal_fill = base * metal * (0.22 + 0.25 * key + 0.15 * head);
    var col = diffuse * (1.0 - metal) + metal_fill + refl + vec3<f32>(spec) * mix(vec3<f32>(1.0), base, metal);
    // clear materials: a darker, cooler body with stronger edge reflection
    col = mix(col, base * 0.25 + env(r) * (0.15 + 0.85 * pow(1.0 - head, 3.0)) + vec3<f32>(spec), clear);
    return vec4<f32>(col, 1.0);
}
// How much of the light a surface of a clear material lets through, and what it adds itself, as
// the traced pictures have it. All surfaces dim first and then all add, so that their order
// does not matter; those at the back of a body add what the one before them lets through.
struct Through { dims: vec3<f32>, adds: vec3<f32>, };
fn through(v: VO, amount: f32) -> Through {
    let vd = normalize(u.eye.xyz - v.w);
    var n = normalize(v.n);
    let back = dot(n, vd) < 0.0;
    if (back) { n = -n; }
    let head = max(dot(n, vd), 0.0);
    let away = pow(1.0 - head, 5.0);
    let lin = mix(pow(max(v.c, vec3<f32>(0.0)), vec3<f32>(2.2)), vec3<f32>(1.0), 0.5) * amount * (0.96 - 0.96 * away);
    var o: Through;
    o.dims = pow(max(lin, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    if (u.mode.y > 1.5) {
        let lit = in_light(v, n, vd);
        o.adds = live_adds(max(lin, vec3<f32>(0.0)), lit.shines + lit.scatters * (1.0 - amount));
        if (back) { o.adds *= o.dims; }
        return o;
    }
    let l = normalize(u.light.xyz);
    let rough = clamp(v.f.y, 0.03, 1.0);
    let spec = pow(max(dot(n, normalize(l + vd)), 0.0), mix(400.0, 8.0, rough)) * (1.0 - rough) * 0.9;
    let own = v.c * (0.16 + 0.12 * (0.5 + 0.5 * n.z) + 0.42 * head + 0.30 * max(dot(n, l), 0.0));
    o.adds = own * (1.0 - amount) + env(reflect(-vd, n)) * (0.05 + 0.75 * away) + vec3<f32>(spec);
    if (back) { o.adds *= o.dims; }
    return o;
}
fn clear_of(z: f32) -> f32 { return z - floor(z * 0.5 + 0.01) * 2.0; }
fn plain_through(v: VO) -> Through {
    // what is marked is seen to be, and still what is behind it
    if (u.over.w > 0.5) { return through(VO(v.pos, v.n, u.over.xyz, v.w, v.f, v.own, v.face), min(clear_of(v.f.z), 0.5)); }
    return through(v, clear_of(v.f.z));
}
@fragment fn fs_dims(v: VO) -> @location(0) vec4<f32> { return vec4<f32>(plain_through(v).dims, 1.0); }
@fragment fn fs_adds(v: VO) -> @location(0) vec4<f32> { return vec4<f32>(plain_through(v).adds, 1.0); }
@fragment fn fs_solid(v: VO) -> @location(0) vec4<f32> {
    if (clear_of(v.f.z) > 0.001) { discard; }
    return own_or_marked(v);
}
fn own_or_marked(v: VO) -> vec4<f32> {
    if (u.over.w > 0.5) { return shaded(VO(v.pos, v.n, u.over.xyz, v.w, v.f, v.own, v.face)); }
    return shaded(v);
}
@fragment fn fs_tri(v: VO) -> @location(0) vec4<f32> { return own_or_marked(v); }
@fragment fn fs_line(v: VO) -> @location(0) vec4<f32> {
    return vec4<f32>(v.c, 1.0);
}
struct GO { @builtin(position) pos: vec4<f32>, @location(0) w: vec3<f32>, };
@vertex fn vs_ground(@builtin(vertex_index) i: u32) -> GO {
    let w = live_floor(i);
    return GO(u.vp * vec4<f32>(w, 1.0), w);
}
@fragment fn fs_ground(v: GO) -> @location(0) vec4<f32> { return vec4<f32>(live_ground(v.w), 1.0); }
@fragment fn fs_glass(v: VO) -> @location(0) vec4<f32> {
    return vec4<f32>(v.c, 0.18);
}
@fragment fn fs_hidden(v: VO) -> @location(0) vec4<f32> {
    // hidden edges: dashed by screen position, faded toward grey
    let d = fract((v.pos.x + v.pos.y) / 9.0);
    if (d > 0.55) { discard; }
    return vec4<f32>(mix(v.c, vec3<f32>(0.55, 0.58, 0.64), 0.75), 1.0);
}
"#;

/// What the faces with pictures are drawn by, after pictures.wgsl; only for a device that
/// `shows_pictures`.
const PICTURE_SHADER: &str = "
struct PO {
    @invariant @builtin(position) pos: vec4<f32>,
    @location(0) n: vec3<f32>,
    @location(1) c: vec3<f32>,
    @location(2) w: vec3<f32>,
    @location(3) f: vec3<f32>,
    @location(4) @interpolate(flat) on: u32,
    @location(5) @interpolate(flat) tint: vec4<f32>,
    @location(6) own: vec3<f32>, //moving
    @location(7) face: vec3<f32>, //moving
};
@group(1) @binding(0) var<storage, read> rows: array<vec4<u32>>;
@group(1) @binding(1) var<storage, read> pixels: array<vec4<u32>>;
fn picture_row(i: u32) -> vec4<u32> { return rows[i]; }
fn picture_pixels(i: u32) -> vec4<u32> { return pixels[i]; }
@vertex fn vs_pic(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) c: vec3<f32>, @location(3) f: vec3<f32>, @location(4) on: u32, @location(5) tint: vec4<f32>, s: Stood) -> PO { //moving
@vertex fn vs_pic(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) c: vec3<f32>, @location(3) f: vec3<f32>, @location(4) on: u32, @location(5) tint: vec4<f32>) -> PO { //still
    return PO(u.vp * vec4<f32>(p, 1.0), n, c, p, f, on, tint); //still
    let w = placed(s, vec4<f32>(p, 1.0)); //moving
    return PO(u.vp * vec4<f32>(w, 1.0), placed(s, vec4<f32>(n, 0.0)), tinted(s, n, c), w, f, on, tint, p, n); //moving
}
struct Laid { c: vec3<f32>, fin: vec3<f32>, bare: f32, };
@fragment fn fs_pic(v: PO) -> @location(0) vec4<f32> {
    let p = pictured(v);
    return shaded(VO(v.pos, v.n, p.c, v.w, vec3<f32>(p.fin.x * p.bare, p.fin.y, p.fin.z * p.bare), v.own, v.face));
}
// on a clear material a picture is paint: where it covers more than half it hides what is behind
@fragment fn fs_solid_pic(v: PO) -> @location(0) vec4<f32> {
    let p = pictured(v);
    let clear = p.fin.z > 0.001;
    if (clear && p.bare > 0.5) { discard; }
    return shaded(VO(v.pos, v.n, p.c, v.w, vec3<f32>(p.fin.x * p.bare, p.fin.y, select(p.fin.z * p.bare, 0.0, clear)), v.own, v.face));
}
fn pic_through(v: PO) -> Through {
    let p = pictured(v);
    if (p.bare <= 0.5) { discard; }
    var amount = p.fin.z * p.bare;
    if (u.over.w > 0.5) { amount = min(amount, 0.5); }
    return through(VO(v.pos, v.n, p.c, v.w, p.fin, v.own, v.face), amount);
}
@fragment fn fs_dims_pic(v: PO) -> @location(0) vec4<f32> { return vec4<f32>(pic_through(v).dims, 1.0); }
@fragment fn fs_adds_pic(v: PO) -> @location(0) vec4<f32> { return vec4<f32>(pic_through(v).adds, 1.0); }
fn pictured(v: PO) -> Laid {
    let foot = max(length(dpdx(v.own)), length(dpdy(v.own)));
    let n = normalize(v.face);
    let pat = floor(v.f.z * 0.5 + 0.01);
    var base = v.c;
    var fin = vec3<f32>(v.f.x, v.f.y, v.f.z - pat * 2.0);
    // the texture lies under the pictures
    if (pat > 0.5 && u.mode.y > 0.5) {
        // (the traced pictures lay it on the light, not on the colour as shown)
        let traced = u.mode.y > 1.5;
        if (traced) { base = pow(max(base, vec3<f32>(0.0)), vec3<f32>(2.2)); }
        let pr = pattern_shade(u32(pat), v.own, n, base, clamp(fin.y, 0.03, 1.0), u.ext.x);
        base = pr.xyz;
        if (traced) { base = pow(max(base, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)); }
        fin.y = pr.w;
    }
    let l = laid(v.on, v.own, n, pow(max(base, vec3<f32>(0.0)), vec3<f32>(2.2)), foot);
    // enough of the colour to see that it is marked, and still what is on it
    var tint = v.tint;
    if (u.over.w > 0.5) { tint = vec4<f32>(u.over.xyz, 90.0 / 255.0); }
    // rounding may leave a black one a hair below nothing
    let c = mix(pow(max(l.xyz, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)), tint.xyz, tint.w);
    return Laid(c, fin, l.w);
}
";

/// The shader of what stands where it was made, or of what may stand elsewhere. That one has to
/// carry where a surface is on its body too, as what is on it goes with it: a fifth more time for
/// a million triangles, which a design that stands still is not to pay.
fn shader(text: &str, moving: bool, lit: bool) -> String {
    let other = if moving { "//still" } else { "//moving" };
    let own: String = text.lines().filter(|l| !l.ends_with(other)).flat_map(|l| [l, "\n"]).collect();
    // without the light of the render nothing of it is left in: the software device of Windows
    // Server 2022 is lost over the whole of it, and it takes longer to be made
    let own = if lit { own } else { own.replace("u.mode.y > 1.5", "false") };
    if moving { own } else { own.replace(", v.own, v.face)", ")").replace("v.own", "v.w").replace("v.face", "v.n") }
}

/// Whether the view has shadows on a device: not where the processor does its work. They take it
/// over half a second a frame, and the one of Windows Server 2022 is lost over their shader.
pub fn casts_shadows(adapter: &wgpu::Adapter) -> bool {
    adapter.get_info().device_type != wgpu::DeviceType::Cpu
}

/// Whether a device can have the pictures of faces: they are in two storage buffers. One of the
/// OpenGL backend is asked for as WebGL 2 has it, without any.
pub fn shows_pictures(device: &wgpu::Device) -> bool {
    device.limits().max_storage_buffers_per_shader_stage >= 2
}

fn pipes(device: &wgpu::Device, of: &Layouts, moving: bool, lit: bool) -> Pipes {
    let pictures = of.pictures.is_some();
    let more = if pictures { [construct_render::gpu::PICTURES_WGSL, PICTURE_SHADER] } else { [""; 2] };
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("construct-viewport"),
        source: wgpu::ShaderSource::Wgsl(format!("{}\n{}\n{}\n{}\n{}", construct_render::live::wgsl(0, 1, lit && of.shades), shader(SHADER, moving, lit), construct_render::gpu::PATTERNS_WGSL, more[0], shader(more[1], moving, lit)).into()),
    });
    let attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x3];
    // (one place for all the vertices of a draw, so that no device needs a storage buffer for it)
    let stood_attrs = wgpu::vertex_attr_array![6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Float32x4];
    let stood_vbl = wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Stood>() as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &stood_attrs };
    let vbl = [Some(wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vtx>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &attrs,
    }), Some(stood_vbl.clone())];
    let pic_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x3, 4 => Uint32, 5 => Unorm8x4];
    let pic_vbl = [Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<PicVtx>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &pic_attrs }), Some(stood_vbl)];
    // (what stands still has no place)
    let (vbl, pic_vbl) = if moving { (&vbl[..], &pic_vbl[..]) } else { (&vbl[..1], &pic_vbl[..1]) };
    // colours put together so, and what is there stays as opaque as it is
    let onto = |src_factor, dst_factor| {
        let with = |src_factor, dst_factor| wgpu::BlendComponent { src_factor, dst_factor, operation: wgpu::BlendOperation::Add };
        wgpu::BlendState { color: with(src_factor, dst_factor), alpha: with(wgpu::BlendFactor::Zero, wgpu::BlendFactor::One) }
    };
    let make = |topo: wgpu::PrimitiveTopology,
                fs: &str,
                depth_write: bool,
                compare: wgpu::CompareFunction,
                bias: wgpu::DepthBiasState| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(fs),
            layout: if fs.ends_with("_pic") { of.pictures.as_ref() } else { Some(&of.plain) },
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(if fs.ends_with("_pic") { "vs_pic" } else if fs == "fs_ground" { "vs_ground" } else { "vs" }),
                buffers: if fs == "fs_ground" { &[] } else if fs.ends_with("_pic") { pic_vbl } else { vbl },
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fs),
                targets: &[Some(wgpu::ColorTargetState {
                    format: of.format,
                    blend: Some(match fs {
                        "fs_glass" => wgpu::BlendState::ALPHA_BLENDING,
                        "fs_dims" | "fs_dims_pic" | "fs_ground" => onto(wgpu::BlendFactor::Dst, wgpu::BlendFactor::Zero),
                        "fs_adds" | "fs_adds_pic" => onto(wgpu::BlendFactor::One, wgpu::BlendFactor::One),
                        _ => wgpu::BlendState::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: topo,
                // (from below there is no ground)
                cull_mode: (fs == "fs_ground").then_some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(compare),
                stencil: Default::default(),
                bias,
            }),
            multisample: wgpu::MultisampleState {
                count: MSAA,
                ..Default::default()
            },
            multiview_mask: None,
            cache: None,
        })
    };
    // Faces are pushed back slightly so edges drawn on them win the depth test.
    let face = |fs, compare| {
        make(
            wgpu::PrimitiveTopology::TriangleList,
            fs,
            !fs.starts_with("fs_dims") && !fs.starts_with("fs_adds"),
            compare,
            wgpu::DepthBiasState {
                constant: 3,
                slope_scale: 1.5,
                clamp: 0.0,
            },
        )
    };
    use wgpu::CompareFunction::{Less, LessEqual};
    let (tri, pic) = (face("fs_tri", Less), pictures.then(|| face("fs_pic", Less)));
    // the same triangles once more are as deep as they were
    let again = (face("fs_tri", LessEqual), pictures.then(|| face("fs_pic", LessEqual)));
    let clear = [["fs_solid", "fs_dims", "fs_adds"], ["fs_solid_pic", "fs_dims_pic", "fs_adds_pic"]].map(|[solid, dims, adds]| {
        (!solid.ends_with("_pic") || pictures).then(|| Clear { solid: face(solid, Less), again: face(solid, LessEqual), dims: face(dims, LessEqual), adds: face(adds, LessEqual) })
    });
    let line = make(
        wgpu::PrimitiveTopology::LineList,
        "fs_line",
        true,
        wgpu::CompareFunction::LessEqual,
        Default::default(),
    );
    let xray = make(
        wgpu::PrimitiveTopology::LineList,
        "fs_line",
        false,
        wgpu::CompareFunction::Always,
        Default::default(),
    );
    let hidden = make(
        wgpu::PrimitiveTopology::LineList,
        "fs_hidden",
        false,
        wgpu::CompareFunction::Greater,
        Default::default(),
    );
    let glass = make(
        wgpu::PrimitiveTopology::TriangleList,
        "fs_glass",
        false,
        wgpu::CompareFunction::LessEqual,
        Default::default(),
    );
    let ground = make(wgpu::PrimitiveTopology::TriangleList, "fs_ground", false, LessEqual, Default::default());
    Pipes { tri, line, xray, hidden, glass, pic, again, clear, ground }
}

pub fn init(rs: &egui_wgpu::RenderState) {
    let device = &rs.device;
    let pictures = shows_pictures(device);
    let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("uniforms"),
        size: std::mem::size_of::<Uniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[0, 1].map(|binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }).into_iter().chain(crate::shade::entries(2)).collect::<Vec<_>>(),
    });
    let live = device.create_buffer(&wgpu::BufferDescriptor { label: Some("light"), size: construct_render::live::SIZE, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let shadows = crate::shade::Shadows::new(device);
    let bound = |buf: &wgpu::Buffer| bound(device, &bgl, buf, &live, &shadows);
    let bind = bound(&ubuf);
    let marking = [0, 1].map(|_| {
        let b = device.create_buffer(&wgpu::BufferDescriptor { label: Some("marking"), size: std::mem::size_of::<Uniforms>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let g = bound(&b);
        (b, g)
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let read = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    let pic_layout = pictures.then(|| device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("pictures"), entries: &[read(0), read(1)] }));
    let pic_pipe_layout = pic_layout.as_ref().map(|l| device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&bgl), Some(l)], immediate_size: 0 }));
    let layouts = Layouts { format: rs.target_format, plain: layout, pictures: pic_pipe_layout, shades: casts_shadows(&rs.adapter) };
    rs.renderer.write().callback_resources.insert(Resources {
        still: pipes(device, &layouts, false, false),
        others: [None, None, None],
        layouts,
        ubuf,
        live,
        shadows,
        timer: crate::clock::Timer::new(device, &rs.queue),
        lies: bgl,
        tabled: false,
        bind,
        marking,
        through: vec![],
        top_rev: u64::MAX,
        marks: vec![],
        places: places(device, &[]),
        stand_rev: u64::MAX,
        now: Now::default(),
        rest: [None, None],
        top_edges: None,
        top_lines: None,
        rev: u64::MAX,
        tris: None,
        pic: pic_layout,
        pictured: None,
        pixels: None,
        lines: None,
        edges: None,
        xlines: None,
        glass: None,
    });
}

fn bound(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, buf: &wgpu::Buffer, live: &wgpu::Buffer, shadows: &crate::shade::Shadows) -> wgpu::BindGroup {
    let own = [buf, live].into_iter().zip(0..).map(|(b, binding)| wgpu::BindGroupEntry { binding, resource: b.as_entire_binding() });
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &own.chain(shadows.bound(2)).collect::<Vec<_>>() })
}

/// The buffer of places: for what stands still, and for each body.
fn places(device: &wgpu::Device, all: &[(Stood, bool)]) -> wgpu::Buffer {
    let v: Vec<Stood> = std::iter::once(Stood::STILL).chain(all.iter().map(|s| s.0)).collect();
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("places"), contents: bytemuck::cast_slice(&v), usage: wgpu::BufferUsages::VERTEX })
}

pub struct ViewportCallback {
    pub data: Arc<DrawData>,
    pub top: Arc<Top>,
    pub stand: Arc<Stand>,
    pub vp: glam::Mat4,
    pub eye: glam::Vec3,
    pub light: glam::Vec3,
    pub style: Style,
    pub zebra: bool,
    pub finishes: bool,
    /// 0 none, 1 draft analysis, 2 curvature map, 3 environment map, 4 tool radius, 5 reach.
    pub analysis: u8,
    /// Draft: pull direction and sin(threshold); curvature: w = reference radius.
    pub ana: [f32; 4],
    /// The model's size (procedural texture scale).
    pub extent: f32,
    /// The way to the eye in parallel projection, else nothing.
    pub flat: glam::Vec3,
    /// The light of the pictures, to show finishes in.
    pub live: Option<construct_render::live::Light>,
    /// And the model casts shadows on itself in it.
    pub shadows: bool,
    /// Where the card's time for it is asked for.
    pub clock: Arc<crate::clock::Asked>,
}

/// The box round some places.
pub fn box_of(all: &[[f32; 3]]) -> Option<(glam::Vec3, glam::Vec3)> {
    let b = all.iter().map(|p| glam::Vec3::from_array(*p)).fold((glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY), |b, p| (b.0.min(p), b.1.max(p)));
    b.0.is_finite().then_some(b)
}

fn upload<V: bytemuck::Pod>(device: &wgpu::Device, v: &[V]) -> Option<Buf> {
    if v.is_empty() {
        return None;
    }
    // whole triangles and lines in each
    let most = (device.limits().max_buffer_size as usize / size_of::<V>()).min(u32::MAX as usize) / 6 * 6;
    let part = |v: &[V]| (device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(v), usage: wgpu::BufferUsages::VERTEX }), v.len() as u32);
    Some(Buf { parts: v.chunks(most).map(part).collect() })
}

impl ViewportCallback {
    /// Which of the other pipelines it is drawn with, if any.
    fn other(&self) -> Option<usize> {
        match (!self.stand.all.is_empty(), self.live.is_some()) {
            (false, false) => None,
            (true, false) => Some(0),
            (false, true) => Some(1),
            (true, true) => Some(2),
        }
    }

    /// The box round the bodies that are seen, where they stand.
    fn around(&self) -> Option<(glam::Vec3, glam::Vec3)> {
        let mut all = (glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY);
        for (k, b) in self.data.boxes.iter().enumerate() {
            let Some((lo, hi)) = b else { continue };
            let how = match self.stand.all.get(k) {
                Some((_, false)) => continue,
                Some((s, _)) => s.place,
                None => Stood::STILL.place,
            };
            for i in 0..8 {
                let p = glam::Vec4::new([lo.x, hi.x][i & 1], [lo.y, hi.y][i >> 1 & 1], [lo.z, hi.z][i >> 2], 1.0);
                let q = glam::Vec3::from_array(how.map(|r| glam::Vec4::from_array(r).dot(p)));
                all = (all.0.min(q), all.1.max(q));
            }
        }
        all.0.is_finite().then_some(all)
    }

    /// Whether shadows are to be seen, where there is a light for them.
    fn shadowed(&self) -> bool {
        self.shadows && self.finishes && !self.zebra && self.analysis == 0 && self.style != Style::Wireframe
    }

    /// Whether clear materials are seen through: where materials are shown, and nothing else is
    /// told by the colours.
    fn sees_through(&self) -> bool {
        self.finishes && !self.zebra && self.analysis == 0 && self.style != Style::Wireframe && self.data.clear.iter().any(|c| !c.is_empty())
    }
}

impl egui_wgpu::CallbackTrait for ViewportCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _sd: &egui_wgpu::ScreenDescriptor,
        enc: &mut wgpu::CommandEncoder,
        res: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(r) = res.get_mut::<Resources>() else {
            return vec![];
        };
        if r.rev != self.data.rev {
            r.tris = upload(device, &self.data.tris.take());
            r.pictured = r.pic.as_ref().zip(upload(device, &self.data.pictured.take())).map(|(layout, b)| {
                let storage = |v: &[[u32; 4]]| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("pictures"), contents: bytemuck::cast_slice(v), usage: wgpu::BufferUsages::STORAGE });
                if r.pixels.as_ref().is_none_or(|(of, _)| !Arc::ptr_eq(of, &self.data.pixels)) {
                    r.pixels = Some((self.data.pixels.clone(), storage(&self.data.pixels)));
                }
                let (rows, (_, pixels)) = (storage(&self.data.rows), r.pixels.as_ref().expect("just put there"));
                let entries = [wgpu::BindGroupEntry { binding: 0, resource: rows.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: pixels.as_entire_binding() }];
                (b, device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("pictures"), layout, entries: &entries }))
            });
            if r.pictured.is_none() {
                r.pixels = None;
            }
            r.lines = upload(device, &self.data.lines);
            r.edges = upload(device, &self.data.edges);
            r.xlines = upload(device, &self.data.xray_lines);
            r.glass = upload(device, &self.data.glass);
            r.rev = self.data.rev;
            r.top_rev = u64::MAX;
        }
        let mut anew = r.stand_rev != self.stand.rev;
        if anew {
            r.places = places(device, &self.stand.all);
            r.stand_rev = self.stand.rev;
        }
        if let Some(k) = self.other() && r.others[k].is_none() {
            r.others[k] = Some(pipes(device, &r.layouts, k != 1, k != 0));
        }
        if r.top_rev != self.top.rev {
            anew = true;
            let of = |pictured: bool| if pictured { r.pictured.as_ref().map(|p| &p.0) } else { r.tris.as_ref() };
            r.marks = self.top.marked.iter().filter_map(|m| Some((m.pictured, m.colour, Marks::new(device, of(m.pictured)?, &m.runs, m.body)))).collect();
            // those marked as runs are drawn once, in their colour; the others over themselves
            r.rest = [false, true].map(|pictured| {
                let runs: Vec<_> = r.marks.iter().filter(|m| m.0 == pictured).filter_map(|m| if let Marks::Runs(r) = &m.2 { Some(r.clone()) } else { None }).flatten().collect();
                (!runs.is_empty()).then(|| left_by(runs, of(pictured).map_or(0, Buf::len)))
            });
            r.through = vec![];
            for (kind, clear) in self.data.clear.iter().enumerate().filter(|c| !c.1.is_empty()) {
                let mine = || self.top.marked.iter().filter(|m| usize::from(m.pictured) == kind);
                let rest = left_by(mine().flat_map(|m| m.runs.clone()).collect(), clear.last().map_or(0, |r| r.end));
                r.through.push((kind == 1, None, shared(clear, &rest)));
                r.through.extend(mine().map(|m| (kind == 1, Some(m.colour), shared(clear, &m.runs))));
            }
            r.top_edges = upload(device, &self.top.edges);
            r.top_lines = upload(device, &self.top.lines);
            r.top_rev = self.top.rev;
        }
        if anew {
            let as_stood = |runs: &[std::ops::Range<u32>], which| stood(runs, &self.data.parts, which, &self.stand);
            let whole = |b: Option<&Buf>| [0..b.map_or(0, Buf::len)];
            let rest = |k: usize, b: Option<&Buf>| r.rest[k].as_ref().map_or_else(|| as_stood(&whole(b), k), |left| as_stood(left, k));
            r.now = Now {
                rest: [rest(0, r.tris.as_ref()), rest(1, r.pictured.as_ref().map(|p| &p.0))],
                edges: as_stood(&whole(r.edges.as_ref()), 2),
                marks: r.marks.iter().map(|m| if let Marks::Runs(runs) = &m.2 { as_stood(runs, usize::from(m.0)) } else { vec![] }).collect(),
                through: r.through.iter().map(|(pictured, _, runs)| as_stood(runs, usize::from(*pictured))).collect(),
                top_edges: self.top.edges_of.iter().filter_map(|(runs, body)| match self.stand.all.get(*body as usize) {
                    Some((_, seen)) => seen.then(|| (runs.clone(), body + 1)),
                    None => Some((runs.clone(), 0)),
                }).collect(),
            };
        }
        let u = Uniforms {
            vp: self.vp.to_cols_array_2d(),
            eye: self.eye.extend(1.0).to_array(),
            light: self.light.extend(0.0).to_array(),
            mode: [
                if self.zebra { 1.0 } else { 0.0 },
                if !self.finishes { 0.0 } else if self.live.is_some() { 2.0 } else { 1.0 },
                14.0,
                self.analysis as f32,
            ],
            ana: self.ana,
            ext: [self.extent, self.flat.x, self.flat.y, self.flat.z],
            over: [0.0; 4],
        };
        queue.write_buffer(&r.ubuf, 0, bytemuck::bytes_of(&u));
        if let Some(l) = &self.live {
            queue.write_buffer(&r.live, 0, bytemuck::bytes_of(l));
            if !std::mem::replace(&mut r.tabled, true) {
                queue.write_buffer(&r.live, size_of_val(l) as u64, bytemuck::cast_slice(construct_render::live::table()));
            }
        }
        if let Some(t) = &mut r.timer {
            t.before(device, enc, &self.clock, self.live.is_some() && r.layouts.shades && self.shadowed());
        }
        match self.live.as_ref().filter(|_| r.layouts.shades && self.shadowed()).zip(self.around()) {
            Some((l, b)) => {
                if r.shadows.ready(device) {
                    r.bind = bound(device, &r.lies, &r.ubuf, &r.live, &r.shadows);
                    for (b, g) in &mut r.marking {
                        *g = bound(device, &r.lies, b, &r.live, &r.shadows);
                    }
                }
                // (what is seen through is taken to let the light through too)
                let casts = |k: usize, b: Option<&'_ Buf>| {
                    let own = self.data.parts.last().map_or(0, |p| p[k].end);
                    let runs = shared(&left_by(self.data.clear[k].clone(), own), &[0..own]);
                    b.map(|_| stood(&runs, &self.data.parts, k, &self.stand))
                };
                let (tris, pictured) = (r.tris.as_ref(), r.pictured.as_ref().map(|p| &p.0));
                let of = [tris.zip(casts(0, tris)), pictured.zip(casts(1, pictured))];
                r.shadows.draw(queue, enc, (self.data.rev, self.stand.rev), Box::new(construct_render::live::Shades::new(l, b)), of, &r.places, r.timer.as_ref());
            }
            None => r.shadows.off(queue),
        }
        if !r.marks.is_empty() {
            for ((b, _), [red, green, blue]) in r.marking.iter().zip(self.top.colours) {
                queue.write_buffer(b, 0, bytemuck::bytes_of(&Uniforms { over: [red, green, blue, 1.0], ..u }));
            }
        }
        vec![]
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &egui_wgpu::CallbackResources,
    ) {
        let Some(r) = res.get::<Resources>() else {
            return;
        };
        if let Some(t) = &r.timer {
            t.view(pass, false);
        }
        pass.set_bind_group(0, &r.bind, &[]);
        pass.set_vertex_buffer(1, r.places.slice(..));
        let through = self.sees_through();
        // bodies may stand elsewhere, the ground and the like do not
        let own = self.other().and_then(|k| r.others[k].as_ref()).unwrap_or(&r.still);
        if let Some(b) = &r.tris
            && self.style != Style::Wireframe
        {
            pass.set_pipeline(own.clear[0].as_ref().filter(|_| through).map_or(&own.tri, |c| &c.solid));
            b.draw_runs(pass, &r.now.rest[0]);
        }
        if let (Some((b, bind)), Some(pipe)) = (&r.pictured, &own.pic)
            && self.style != Style::Wireframe
        {
            pass.set_pipeline(own.clear[1].as_ref().filter(|_| through).map_or(pipe, |c| &c.solid));
            pass.set_bind_group(1, bind, &[]);
            b.draw_runs(pass, &r.now.rest[1]);
        }
        if self.style != Style::Wireframe && !r.marks.is_empty() {
            for ((pictured, colour, m), runs) in r.marks.iter().zip(&r.now.marks) {
                let (of, pipe) = if *pictured { (r.pictured.as_ref().map(|p| &p.0), own.again.1.as_ref()) } else { (r.tris.as_ref(), Some(&own.again.0)) };
                if let (Some(of), Some(pipe)) = (of, pipe) {
                    pass.set_pipeline(own.clear[usize::from(*pictured)].as_ref().filter(|_| through).map_or(pipe, |c| &c.again));
                    pass.set_bind_group(0, &r.marking[*colour].1, &[]);
                    if let Some((_, bind)) = r.pictured.as_ref().filter(|_| *pictured) {
                        pass.set_bind_group(1, bind, &[]);
                    }
                    m.draw(of, runs, &self.stand, pass);
                }
            }
            pass.set_bind_group(0, &r.bind, &[]);
        }
        for b in [&r.lines, &r.top_lines].into_iter().flatten() {
            pass.set_pipeline(&r.still.line);
            b.draw(pass);
        }
        let edges = || [(&r.edges, &r.now.edges), (&r.top_edges, &r.now.top_edges)].into_iter().filter_map(|(b, runs)| Some((b.as_ref()?, runs)));
        for (b, runs) in edges() {
            pass.set_pipeline(&own.line);
            b.draw_runs(pass, runs);
        }
        if self.style == Style::ShadedHidden {
            for (b, runs) in edges() {
                pass.set_pipeline(&own.hidden);
                b.draw_runs(pass, runs);
            }
        }
        // the shadow on the ground dims what is behind it (the grid lies a hair above it and stays as clear as it is)
        if r.layouts.shades && self.shadowed() && self.live.as_ref().is_some_and(|l| l.grounded()) && r.shadows.any() {
            pass.set_pipeline(&own.ground);
            pass.draw(0..6, 0..1);
        }
        if through {
            for adds in [false, true] {
                for ((pictured, colour, _), runs) in r.through.iter().zip(&r.now.through) {
                    let of = if *pictured { r.pictured.as_ref().map(|p| &p.0) } else { r.tris.as_ref() };
                    let (Some(of), Some(c)) = (of, &own.clear[usize::from(*pictured)]) else { continue };
                    pass.set_pipeline(if adds { &c.adds } else { &c.dims });
                    pass.set_bind_group(0, colour.map_or(&r.bind, |c| &r.marking[c].1), &[]);
                    if let Some((_, bind)) = r.pictured.as_ref().filter(|_| *pictured) {
                        pass.set_bind_group(1, bind, &[]);
                    }
                    of.draw_runs(pass, runs);
                }
            }
            pass.set_bind_group(0, &r.bind, &[]);
        }
        if let Some(b) = &r.glass {
            pass.set_pipeline(&r.still.glass);
            b.draw(pass);
        }
        if let Some(b) = &r.xlines {
            pass.set_pipeline(&r.still.xray);
            b.draw(pass);
        }
        if let Some(t) = &r.timer {
            t.view(pass, true);
        }
    }
}
