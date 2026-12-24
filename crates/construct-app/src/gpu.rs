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
    /// Their vertices.
    pub runs: Vec<std::ops::Range<u32>>,
}

/// What lies over the geometry and changes with the pointer, the selection and the view.
#[derive(Default)]
pub struct Top {
    pub rev: u64,
    pub colours: [[f32; 3]; 2],
    pub marked: Vec<Marked>,
    /// Edges selected or pointed at.
    pub edges: Vec<Vtx>,
    /// The ground's grid.
    pub lines: Vec<Vtx>,
}

/// Geometry to draw; replaced wholesale when the scene or its colours change.
#[derive(Default)]
pub struct DrawData {
    pub rev: u64,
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
    /// x: zebra stripes, y: material finishes, z: stripe count, w: analysis (0 none,
    /// 1 draft, 2 curvature map, 3 environment map, 4 tool radius, 5 reach)
    mode: [f32; 4],
    /// Draft: pull direction and sin(threshold angle). Curvature: w is the reference radius.
    ana: [f32; 4],
    /// x: the model's size, for the scale of procedural textures.
    ext: [f32; 4],
    /// A colour in place of a surface's own, where w is 1.
    over: [f32; 4],
}

struct Buf {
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

    /// Some of the vertices, in the order of all of them.
    fn draw_runs(&self, pass: &mut wgpu::RenderPass<'static>, runs: &[std::ops::Range<u32>]) {
        let mut from = 0;
        for (b, n) in &self.parts {
            let mine = |r: &std::ops::Range<u32>| Some(r.start.max(from) - from..r.end.min(from + n).checked_sub(from)?).filter(|r| r.start < r.end);
            let mut bound = false;
            for r in runs.iter().filter_map(mine) {
                if !std::mem::replace(&mut bound, true) {
                    pass.set_vertex_buffer(0, b.slice(..));
                }
                pass.draw(r, 0..1);
            }
            from += n;
        }
    }
}

/// How marked triangles are asked for: as runs, or one by one where they are too scattered for
/// that; those by the part of the buffer they are in.
enum Marks {
    Runs(Vec<std::ops::Range<u32>>),
    Each(Vec<(usize, wgpu::Buffer, u32)>),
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
    fn new(device: &wgpu::Device, of: &Buf, runs: &[std::ops::Range<u32>]) -> Marks {
        if runs.len() <= RUNS {
            return Marks::Runs(runs.to_vec());
        }
        let (mut from, mut out) = (0, vec![]);
        for (i, (_, n)) in of.parts.iter().enumerate() {
            let all: Vec<u32> = runs.iter().flat_map(|r| r.start.max(from)..r.end.min(from + n)).map(|v| v - from).collect();
            if !all.is_empty() {
                out.push((i, device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("marked"), contents: bytemuck::cast_slice(&all), usage: wgpu::BufferUsages::INDEX }), all.len() as u32));
            }
            from += n;
        }
        Marks::Each(out)
    }

    fn draw(&self, of: &Buf, pass: &mut wgpu::RenderPass<'static>) {
        match self {
            Marks::Runs(r) => of.draw_runs(pass, r),
            Marks::Each(all) => {
                for (i, b, n) in all {
                    pass.set_vertex_buffer(0, of.parts[*i].0.slice(..));
                    pass.set_index_buffer(b.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*n, 0, 0..1);
                }
            }
        }
    }
}

pub struct Resources {
    tri: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    xray: wgpu::RenderPipeline,
    hidden: wgpu::RenderPipeline,
    ubuf: wgpu::Buffer,
    bind: wgpu::BindGroup,
    /// The same with each colour of what is marked.
    marking: [(wgpu::Buffer, wgpu::BindGroup); 2],
    /// Faces and faces with pictures over themselves.
    again: (wgpu::RenderPipeline, Option<wgpu::RenderPipeline>),
    clear: [Option<Clear>; 2],
    /// Clear surfaces in the order drawn: with pictures or not, a colour they are marked in, which.
    through: Vec<(bool, Option<usize>, Vec<std::ops::Range<u32>>)>,
    top_rev: u64,
    marks: Vec<(bool, usize, Marks)>,
    /// What is left to draw in its own colours, plain and with pictures; none: all of it.
    rest: [Option<Vec<std::ops::Range<u32>>>; 2],
    top_edges: Option<Buf>,
    top_lines: Option<Buf>,
    rev: u64,
    tris: Option<Buf>,
    /// Where the device shows pictures.
    pic: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    pictured: Option<(Buf, wgpu::BindGroup)>,
    /// The pixels on the graphics card, kept while they are the same.
    pixels: Option<(Arc<Vec<[u32; 4]>>, wgpu::Buffer)>,
    lines: Option<Buf>,
    edges: Option<Buf>,
    xlines: Option<Buf>,
    glass_pipe: wgpu::RenderPipeline,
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
};
@vertex fn vs(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) c: vec3<f32>, @location(3) f: vec3<f32>) -> VO {
    var o: VO;
    o.pos = u.vp * vec4<f32>(p, 1.0);
    o.n = n; o.c = c; o.w = p; o.f = f;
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
    let metal = v.f.x;
    // z packs the clear amount (0..1) and the texture pattern (in steps of 2)
    let pat = floor(v.f.z * 0.5 + 0.01);
    let clear = v.f.z - pat * 2.0;
    var base = v.c;
    var rough = clamp(v.f.y, 0.03, 1.0);
    if (pat > 0.5) {
        let pr = pattern_shade(u32(pat), v.w, normalize(v.n), base, rough, u.ext.x);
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
    if (u.over.w > 0.5) { return through(VO(v.pos, v.n, u.over.xyz, v.w, v.f), min(clear_of(v.f.z), 0.5)); }
    return through(v, clear_of(v.f.z));
}
@fragment fn fs_dims(v: VO) -> @location(0) vec4<f32> { return vec4<f32>(plain_through(v).dims, 1.0); }
@fragment fn fs_adds(v: VO) -> @location(0) vec4<f32> { return vec4<f32>(plain_through(v).adds, 1.0); }
@fragment fn fs_solid(v: VO) -> @location(0) vec4<f32> {
    if (clear_of(v.f.z) > 0.001) { discard; }
    return own_or_marked(v);
}
fn own_or_marked(v: VO) -> vec4<f32> {
    if (u.over.w > 0.5) { return shaded(VO(v.pos, v.n, u.over.xyz, v.w, v.f)); }
    return shaded(v);
}
@fragment fn fs_tri(v: VO) -> @location(0) vec4<f32> { return own_or_marked(v); }
@fragment fn fs_line(v: VO) -> @location(0) vec4<f32> {
    return vec4<f32>(v.c, 1.0);
}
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
};
@group(1) @binding(0) var<storage, read> rows: array<vec4<u32>>;
@group(1) @binding(1) var<storage, read> pixels: array<vec4<u32>>;
fn picture_row(i: u32) -> vec4<u32> { return rows[i]; }
fn picture_pixels(i: u32) -> vec4<u32> { return pixels[i]; }
@vertex fn vs_pic(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) c: vec3<f32>, @location(3) f: vec3<f32>, @location(4) on: u32, @location(5) tint: vec4<f32>) -> PO {
    return PO(u.vp * vec4<f32>(p, 1.0), n, c, p, f, on, tint);
}
struct Laid { c: vec3<f32>, fin: vec3<f32>, bare: f32, };
@fragment fn fs_pic(v: PO) -> @location(0) vec4<f32> {
    let p = pictured(v);
    return shaded(VO(v.pos, v.n, p.c, v.w, vec3<f32>(p.fin.x * p.bare, p.fin.y, p.fin.z * p.bare)));
}
// on a clear material a picture is paint: where it covers more than half it hides what is behind
@fragment fn fs_solid_pic(v: PO) -> @location(0) vec4<f32> {
    let p = pictured(v);
    let clear = p.fin.z > 0.001;
    if (clear && p.bare > 0.5) { discard; }
    return shaded(VO(v.pos, v.n, p.c, v.w, vec3<f32>(p.fin.x * p.bare, p.fin.y, select(p.fin.z * p.bare, 0.0, clear))));
}
fn pic_through(v: PO) -> Through {
    let p = pictured(v);
    if (p.bare <= 0.5) { discard; }
    var amount = p.fin.z * p.bare;
    if (u.over.w > 0.5) { amount = min(amount, 0.5); }
    return through(VO(v.pos, v.n, p.c, v.w, p.fin), amount);
}
@fragment fn fs_dims_pic(v: PO) -> @location(0) vec4<f32> { return vec4<f32>(pic_through(v).dims, 1.0); }
@fragment fn fs_adds_pic(v: PO) -> @location(0) vec4<f32> { return vec4<f32>(pic_through(v).adds, 1.0); }
fn pictured(v: PO) -> Laid {
    let foot = max(length(dpdx(v.w)), length(dpdy(v.w)));
    let n = normalize(v.n);
    let pat = floor(v.f.z * 0.5 + 0.01);
    var base = v.c;
    var fin = vec3<f32>(v.f.x, v.f.y, v.f.z - pat * 2.0);
    // the texture lies under the pictures
    if (pat > 0.5 && u.mode.y > 0.5) {
        let pr = pattern_shade(u32(pat), v.w, n, base, clamp(fin.y, 0.03, 1.0), u.ext.x);
        base = pr.xyz;
        fin.y = pr.w;
    }
    let l = laid(v.on, v.w, n, pow(max(base, vec3<f32>(0.0)), vec3<f32>(2.2)), foot);
    // enough of the colour to see that it is marked, and still what is on it
    var tint = v.tint;
    if (u.over.w > 0.5) { tint = vec4<f32>(u.over.xyz, 90.0 / 255.0); }
    // rounding may leave a black one a hair below nothing
    let c = mix(pow(max(l.xyz, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)), tint.xyz, tint.w);
    return Laid(c, fin, l.w);
}
";

/// Whether a device can have the pictures of faces: they are in two storage buffers. One of the
/// OpenGL backend is asked for as WebGL 2 has it, without any.
pub fn shows_pictures(device: &wgpu::Device) -> bool {
    device.limits().max_storage_buffers_per_shader_stage >= 2
}

pub fn init(rs: &egui_wgpu::RenderState) {
    let device = &rs.device;
    let pictures = shows_pictures(device);
    let more = if pictures { [construct_render::gpu::PICTURES_WGSL, PICTURE_SHADER] } else { [""; 2] };
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("construct-viewport"),
        source: wgpu::ShaderSource::Wgsl(format!("{SHADER}\n{}\n{}\n{}", construct_render::gpu::PATTERNS_WGSL, more[0], more[1]).into()),
    });
    let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("uniforms"),
        size: std::mem::size_of::<Uniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let bound = |buf: &wgpu::Buffer| device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buf.as_entire_binding(),
        }],
    });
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
    let attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x3];
    let vbl = [Some(wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vtx>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &attrs,
    })];
    let pic_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x3, 4 => Uint32, 5 => Unorm8x4];
    let pic_vbl = [Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<PicVtx>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &pic_attrs })];
    let read = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    let pic_layout = pictures.then(|| device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("pictures"), entries: &[read(0), read(1)] }));
    let pic_pipe_layout = pic_layout.as_ref().map(|l| device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&bgl), Some(l)], immediate_size: 0 }));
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
            layout: if fs.ends_with("_pic") { pic_pipe_layout.as_ref() } else { Some(&layout) },
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(if fs.ends_with("_pic") { "vs_pic" } else { "vs" }),
                buffers: if fs.ends_with("_pic") { &pic_vbl } else { &vbl },
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fs),
                targets: &[Some(wgpu::ColorTargetState {
                    format: rs.target_format,
                    blend: Some(match fs {
                        "fs_glass" => wgpu::BlendState::ALPHA_BLENDING,
                        "fs_dims" | "fs_dims_pic" => onto(wgpu::BlendFactor::Dst, wgpu::BlendFactor::Zero),
                        "fs_adds" | "fs_adds_pic" => onto(wgpu::BlendFactor::One, wgpu::BlendFactor::One),
                        _ => wgpu::BlendState::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: topo,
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
    let (tri, pic) = (face("fs_tri", Less), pic_layout.clone().map(|l| (face("fs_pic", Less), l)));
    // the same triangles once more are as deep as they were
    let again = (face("fs_tri", LessEqual), pic_layout.as_ref().map(|_| face("fs_pic", LessEqual)));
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
    let glass_pipe = make(
        wgpu::PrimitiveTopology::TriangleList,
        "fs_glass",
        false,
        wgpu::CompareFunction::LessEqual,
        Default::default(),
    );
    rs.renderer.write().callback_resources.insert(Resources {
        tri,
        line,
        xray,
        hidden,
        ubuf,
        bind,
        marking,
        again,
        clear,
        through: vec![],
        top_rev: u64::MAX,
        marks: vec![],
        rest: [None, None],
        top_edges: None,
        top_lines: None,
        rev: u64::MAX,
        tris: None,
        pic,
        pictured: None,
        pixels: None,
        lines: None,
        edges: None,
        xlines: None,
        glass_pipe,
        glass: None,
    });
}

pub struct ViewportCallback {
    pub data: Arc<DrawData>,
    pub top: Arc<Top>,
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
        _enc: &mut wgpu::CommandEncoder,
        res: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(r) = res.get_mut::<Resources>() else {
            return vec![];
        };
        if r.rev != self.data.rev {
            r.tris = upload(device, &self.data.tris.take());
            r.pictured = r.pic.as_ref().zip(upload(device, &self.data.pictured.take())).map(|((_, layout), b)| {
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
        if r.top_rev != self.top.rev {
            let of = |pictured: bool| if pictured { r.pictured.as_ref().map(|p| &p.0) } else { r.tris.as_ref() };
            r.marks = self.top.marked.iter().filter_map(|m| Some((m.pictured, m.colour, Marks::new(device, of(m.pictured)?, &m.runs)))).collect();
            // those marked as runs are drawn once, in their colour; the others over themselves
            r.rest = [false, true].map(|pictured| {
                let runs: Vec<_> = r.marks.iter().filter(|m| m.0 == pictured).filter_map(|m| if let Marks::Runs(r) = &m.2 { Some(r.clone()) } else { None }).flatten().collect();
                (!runs.is_empty()).then(|| left_by(runs, of(pictured).map_or(0, |b| b.parts.iter().map(|p| p.1).sum())))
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
        let u = Uniforms {
            vp: self.vp.to_cols_array_2d(),
            eye: self.eye.extend(1.0).to_array(),
            light: self.light.extend(0.0).to_array(),
            mode: [
                if self.zebra { 1.0 } else { 0.0 },
                if self.finishes { 1.0 } else { 0.0 },
                14.0,
                self.analysis as f32,
            ],
            ana: self.ana,
            ext: [self.extent, 0.0, 0.0, 0.0],
            over: [0.0; 4],
        };
        queue.write_buffer(&r.ubuf, 0, bytemuck::bytes_of(&u));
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
        pass.set_bind_group(0, &r.bind, &[]);
        let through = self.sees_through();
        if let Some(b) = &r.tris
            && self.style != Style::Wireframe
        {
            pass.set_pipeline(r.clear[0].as_ref().filter(|_| through).map_or(&r.tri, |c| &c.solid));
            match &r.rest[0] {
                Some(left) => b.draw_runs(pass, left),
                None => b.draw(pass),
            }
        }
        if let (Some((b, bind)), Some((pipe, _))) = (&r.pictured, &r.pic)
            && self.style != Style::Wireframe
        {
            pass.set_pipeline(r.clear[1].as_ref().filter(|_| through).map_or(pipe, |c| &c.solid));
            pass.set_bind_group(1, bind, &[]);
            match &r.rest[1] {
                Some(left) => b.draw_runs(pass, left),
                None => b.draw(pass),
            }
        }
        if self.style != Style::Wireframe && !r.marks.is_empty() {
            for (pictured, colour, m) in &r.marks {
                let (of, pipe) = if *pictured { (r.pictured.as_ref().map(|p| &p.0), r.again.1.as_ref()) } else { (r.tris.as_ref(), Some(&r.again.0)) };
                if let (Some(of), Some(pipe)) = (of, pipe) {
                    pass.set_pipeline(r.clear[usize::from(*pictured)].as_ref().filter(|_| through).map_or(pipe, |c| &c.again));
                    pass.set_bind_group(0, &r.marking[*colour].1, &[]);
                    if let Some((_, bind)) = r.pictured.as_ref().filter(|_| *pictured) {
                        pass.set_bind_group(1, bind, &[]);
                    }
                    m.draw(of, pass);
                }
            }
            pass.set_bind_group(0, &r.bind, &[]);
        }
        for b in [&r.lines, &r.top_lines].into_iter().flatten() {
            pass.set_pipeline(&r.line);
            b.draw(pass);
        }
        for b in [&r.edges, &r.top_edges].into_iter().flatten() {
            pass.set_pipeline(&r.line);
            b.draw(pass);
        }
        if self.style == Style::ShadedHidden {
            for b in [&r.edges, &r.top_edges].into_iter().flatten() {
                pass.set_pipeline(&r.hidden);
                b.draw(pass);
            }
        }
        if through {
            for adds in [false, true] {
                for (pictured, colour, runs) in &r.through {
                    let of = if *pictured { r.pictured.as_ref().map(|p| &p.0) } else { r.tris.as_ref() };
                    let (Some(of), Some(c)) = (of, &r.clear[usize::from(*pictured)]) else { continue };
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
            pass.set_pipeline(&r.glass_pipe);
            b.draw(pass);
        }
        if let Some(b) = &r.xlines {
            pass.set_pipeline(&r.xray);
            b.draw(pass);
        }
    }
}
