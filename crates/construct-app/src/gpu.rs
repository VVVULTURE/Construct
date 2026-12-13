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
}

/// Geometry to draw; replaced wholesale when the scene, colours or selection change.
#[derive(Default)]
pub struct DrawData {
    pub rev: u64,
    pub tris: Vec<Vtx>,
    pub lines: Vec<Vtx>,
    /// Lines drawn without depth test (overlays such as section curves).
    pub xray_lines: Vec<Vtx>,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    vp: [[f32; 4]; 4],
    eye: [f32; 4],
    light: [f32; 4],
}

struct Buf {
    buf: wgpu::Buffer,
    n: u32,
}

pub struct Resources {
    tri: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    xray: wgpu::RenderPipeline,
    ubuf: wgpu::Buffer,
    bind: wgpu::BindGroup,
    rev: u64,
    tris: Option<Buf>,
    lines: Option<Buf>,
    xlines: Option<Buf>,
}

const SHADER: &str = r#"
struct U { vp: mat4x4<f32>, eye: vec4<f32>, light: vec4<f32>, };
@group(0) @binding(0) var<uniform> u: U;
struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) n: vec3<f32>,
    @location(1) c: vec3<f32>,
    @location(2) w: vec3<f32>,
};
@vertex fn vs(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) c: vec3<f32>) -> VO {
    var o: VO;
    o.pos = u.vp * vec4<f32>(p, 1.0);
    o.n = n; o.c = c; o.w = p;
    return o;
}
@fragment fn fs_tri(v: VO) -> @location(0) vec4<f32> {
    var n = normalize(v.n);
    let vd = normalize(u.eye.xyz - v.w);
    if (dot(n, vd) < 0.0) { n = -n; }
    let l = normalize(u.light.xyz);
    let key = max(dot(n, l), 0.0);
    let head = max(dot(n, vd), 0.0);
    let h = normalize(l + vd);
    let spec = pow(max(dot(n, h), 0.0), 48.0) * 0.25;
    let sky = 0.5 + 0.5 * n.z;
    let col = v.c * (0.18 + 0.12 * sky + 0.45 * head + 0.30 * key) + vec3<f32>(spec);
    return vec4<f32>(col, 1.0);
}
@fragment fn fs_line(v: VO) -> @location(0) vec4<f32> {
    return vec4<f32>(v.c, 1.0);
}
"#;

pub fn init(rs: &egui_wgpu::RenderState) {
    let device = &rs.device;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("construct-viewport"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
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
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: ubuf.as_entire_binding(),
        }],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3];
    let vbl = [Some(wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vtx>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &attrs,
    })];
    let make = |topo: wgpu::PrimitiveTopology,
                fs: &str,
                depth_write: bool,
                compare: wgpu::CompareFunction,
                bias: wgpu::DepthBiasState| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(fs),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                buffers: &vbl,
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fs),
                targets: &[Some(wgpu::ColorTargetState {
                    format: rs.target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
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
    let tri = make(
        wgpu::PrimitiveTopology::TriangleList,
        "fs_tri",
        true,
        wgpu::CompareFunction::Less,
        wgpu::DepthBiasState {
            constant: 3,
            slope_scale: 1.5,
            clamp: 0.0,
        },
    );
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
    rs.renderer.write().callback_resources.insert(Resources {
        tri,
        line,
        xray,
        ubuf,
        bind,
        rev: u64::MAX,
        tris: None,
        lines: None,
        xlines: None,
    });
}

pub struct ViewportCallback {
    pub data: Arc<DrawData>,
    pub vp: glam::Mat4,
    pub eye: glam::Vec3,
    pub light: glam::Vec3,
}

fn upload(device: &wgpu::Device, v: &[Vtx]) -> Option<Buf> {
    if v.is_empty() {
        return None;
    }
    Some(Buf {
        buf: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(v),
            usage: wgpu::BufferUsages::VERTEX,
        }),
        n: v.len() as u32,
    })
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
            r.tris = upload(device, &self.data.tris);
            r.lines = upload(device, &self.data.lines);
            r.xlines = upload(device, &self.data.xray_lines);
            r.rev = self.data.rev;
        }
        let u = Uniforms {
            vp: self.vp.to_cols_array_2d(),
            eye: self.eye.extend(1.0).to_array(),
            light: self.light.extend(0.0).to_array(),
        };
        queue.write_buffer(&r.ubuf, 0, bytemuck::bytes_of(&u));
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
        if let Some(b) = &r.tris {
            pass.set_pipeline(&r.tri);
            pass.set_vertex_buffer(0, b.buf.slice(..));
            pass.draw(0..b.n, 0..1);
        }
        if let Some(b) = &r.lines {
            pass.set_pipeline(&r.line);
            pass.set_vertex_buffer(0, b.buf.slice(..));
            pass.draw(0..b.n, 0..1);
        }
        if let Some(b) = &r.xlines {
            pass.set_pipeline(&r.xray);
            pass.set_vertex_buffer(0, b.buf.slice(..));
            pass.draw(0..b.n, 0..1);
        }
    }
}
