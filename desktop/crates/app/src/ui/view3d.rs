//! The 3D view: a model, points, or both, on a mat of squares. It is drawn into a picture of
//! its own, which the window then shows like any other.
use eframe::egui::{self, Rect, Sense, Ui, Vec2};
use eframe::egui_wgpu::{wgpu, RenderState};
use roundabout_engine::job::Snapshot;
use roundabout_engine::math::{cross, dot, unit, M3, V3};
use roundabout_engine::model::Scan;
use roundabout_engine::{log, photos};
use image::RgbaImage;
use roundabout_engine::solid::{normals, Mesh};
use wgpu::util::DeviceExt;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Corner {
    pos: [f32; 3],
    nrm: [f32; 3],
    col: [u8; 4],
    uv: [f32; 2],
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Look {
    all: [[f32; 4]; 4],
    turn: [[f32; 4]; 4],
    lo: [f32; 4],
    hi: [f32; 4],
    light: [f32; 4],
    /// Width and height in pixels, dot size, shape only.
    page: [f32; 4],
    ground: [f32; 4],
}

struct Drawn {
    corners: wgpu::Buffer,
    index: Option<(wgpu::Buffer, u32)>,
    /// The edges of its faces.
    edges: Option<(wgpu::Buffer, u32)>,
    count: u32,
    skin: wgpu::BindGroup,
}
struct Target {
    size: [u32; 2],
    color: wgpu::TextureView,
    soft: wgpu::TextureView,
    depth: wgpu::TextureView,
    id: egui::TextureId,
}
pub struct View {
    rs: RenderState,
    tri: wgpu::RenderPipeline,
    dot: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    edge: wgpu::RenderPipeline,
    look: wgpu::Buffer,
    look_bind: wgpu::BindGroup,
    skin_layout: wgpu::BindGroupLayout,
    white: wgpu::TextureView,
    /// A picture of directions that changes none.
    even: wgpu::TextureView,
    target: Option<Target>,
    model: Vec<Drawn>,
    points: Option<Drawn>,
    lines: Option<Drawn>,
    /// Around the upright axis, above the horizon (radians), distance in sizes, and the point
    /// looked at.
    pub around: f64,
    pub above: f64,
    pub away: f64,
    mid: V3,
    size: f64,
    slide: [f64; 2],
    pub shape_only: bool,
    /// Show the edges of the faces.
    pub faces: bool,
    pub turning: bool,
    turn: M3,
    crop: Option<([f32; 3], [f32; 3])>,
    stale: bool,
    dark: Option<bool>,
    /// The card had no room for all of the model.
    pub missing: bool,
}

/// No piece of a model is larger than this. Cards promise 256 MB, and a fine model needs more.
const PIECE: u64 = 128 << 20;
#[derive(Clone, Copy)]
pub struct Room {
    pub picture: u32,
    pub piece: u64,
}
impl Default for Room {
    fn default() -> Self {
        Room { picture: 8192, piece: PIECE }
    }
}
type Piece = (Vec<Corner>, Vec<[u32; 3]>);
/// Past this many triangles the edges would only paint the model dark.
const EDGES: usize = 1_500_000;
/// A scan in the form the card takes. Made beside the window, since a fine one takes a while.
pub struct Ready {
    pieces: Vec<Piece>,
    /// The photo color, with smaller and smaller copies so it does not shimmer from afar.
    picture: Option<Vec<RgbaImage>>,
    bumps: Option<Vec<RgbaImage>>,
    /// For each piece, its edges; of four-sided faces only the sides.
    edges: Vec<Vec<[u32; 2]>>,
}
fn levels(p: &image::RgbImage, most: u32) -> Vec<RgbaImage> {
    let (pw, ph) = photos::fit(p.width(), p.height(), most);
    let mut now = photos::shrink(p.clone(), pw, ph);
    let mut levels = vec![];
    for l in 0..pw.max(ph).ilog2().min(6) + 1 {
        if l > 0 {
            let (w, h) = now.dimensions();
            now = photos::shrink(now, (w / 2).max(1), (h / 2).max(1));
        }
        let (w, h) = now.dimensions();
        levels.push(RgbaImage::from_raw(w, h, now.as_raw().chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect()).unwrap());
    }
    levels
}
/// Each triangle's own three sides, or for pairs that are one four-sided face, its four.
fn sides(tri: &[[u32; 3]], quads: bool) -> Vec<[u32; 2]> {
    let mut out: Vec<[u32; 2]> = if quads {
        tri.chunks_exact(2).flat_map(|t| [[t[0][0], t[0][1]], [t[0][1], t[0][2]], [t[0][2], t[1][2]], [t[1][2], t[0][0]]]).collect()
    } else {
        tri.iter().flat_map(|t| [[t[0], t[1]], [t[1], t[2]], [t[2], t[0]]]).collect()
    };
    // Once each, though two faces share it.
    out.iter_mut().for_each(|e| e.sort_unstable());
    out.sort_unstable();
    out.dedup();
    out
}

pub fn ready(s: &Scan, room: Room) -> Ready {
    let (solid, wrapped) = s.shape();
    let quads = s.cleaned.as_ref().is_some_and(|c| c.done.quads);
    let edges = |p: &[Piece]| -> Vec<Vec<[u32; 2]>> { if solid.tri.len() > EDGES { vec![] } else { p.iter().map(|p| sides(&p.1, quads && p.1.len() % 2 == 0)).collect() } };
    let n = normals(solid);
    let Some(w) = wrapped else {
        let corner = |i: usize| Corner { pos: solid.pos[i], nrm: n[i], col: [solid.col[i][0], solid.col[i][1], solid.col[i][2], 255], uv: [0.0; 2] };
        let pieces = cut(solid.pos.len(), &solid.tri, corner, room.piece);
        return Ready { edges: edges(&pieces), pieces, picture: None, bumps: None };
    };
    // Corners that lie on a seam share the solid's direction, or the seam would show. Both
    // have the same triangles in the same order.
    let mut nrm = vec![[0f32; 3]; w.pos.len()];
    if w.tri.len() == solid.tri.len() {
        for (a, b) in w.tri.iter().zip(&solid.tri) {
            (0..3).for_each(|k| nrm[a[k] as usize] = n[b[k] as usize]);
        }
    } else {
        nrm = normals(&Mesh { pos: w.pos.clone(), col: vec![], tri: w.tri.clone() });
    }
    let corner = |i: usize| Corner { pos: w.pos[i], nrm: nrm[i], col: [255; 4], uv: w.uv[i] };
    let pieces = cut(w.pos.len(), &w.tri, corner, room.piece);
    Ready { edges: edges(&pieces), pieces, picture: Some(levels(&w.picture, room.picture)), bumps: w.bumps.as_ref().map(|b| levels(b, room.picture)) }
}
/// Cuts a mesh into pieces whose corners and triangles each stay under `most` bytes.
fn cut(corners: usize, tri: &[[u32; 3]], corner: impl Fn(usize) -> Corner, most: u64) -> Vec<Piece> {
    let (most_c, most_t) = ((most as usize / size_of::<Corner>()).max(3), (most as usize / size_of::<[u32; 3]>()).max(1));
    let mut out: Vec<Piece> = vec![];
    // Where a corner went in the piece it was last used in.
    let mut at = vec![(u32::MAX, 0u32); corners];
    for t in tri {
        if out.last().is_none_or(|(c, t)| c.len() + 3 > most_c || t.len() == most_t) {
            out.push(Default::default());
        }
        let k = out.len() as u32 - 1;
        let (c, list) = out.last_mut().unwrap();
        list.push(t.map(|i| {
            let a = &mut at[i as usize];
            if a.0 != k {
                *a = (k, c.len() as u32);
                c.push(corner(i as usize));
            }
            a.1
        }));
    }
    out
}
/// Runs `make`, and says what the card complained about. Unasked, a complaint ends the app.
fn caught<T>(d: &wgpu::Device, make: impl FnOnce() -> T) -> (T, Option<String>) {
    let memory = d.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let valid = d.push_error_scope(wgpu::ErrorFilter::Validation);
    let out = make();
    let bad = [pollster::block_on(valid.pop()), pollster::block_on(memory.pop())].into_iter().flatten().next();
    (out, bad.map(|e| e.to_string()))
}

const SHADER: &str = include_str!("view3d.wgsl");
const I3: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

impl View {
    pub fn new(rs: &RenderState) -> View {
        let d = &rs.device;
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("view"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let look = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: size_of::<Look>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ty, count: None };
        let look_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[entry(0, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None })] });
        let look_bind = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &look_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: look.as_entire_binding() }] });
        let flat = |binding| entry(binding, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false });
        let skin_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[flat(0), entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)), flat(2)],
        });
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&look_layout), Some(&skin_layout)], ..Default::default() });
        let pipe = |vs: &str, fs: &str, topology, step_mode, blend| {
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout { array_stride: size_of::<Corner>() as u64, step_mode, attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4, 3 => Float32x2] })],
                },
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::Less), stencil: Default::default(), bias: Default::default() }),
                multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend, write_mask: wgpu::ColorWrites::ALL })] }),
                multiview_mask: None,
                cache: None,
            })
        };
        use wgpu::{PrimitiveTopology::*, VertexStepMode::*};
        let dot = |c: [u8; 4]| d.create_texture_with_data(&rs.queue, &wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FORMAT, usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] }, Default::default(), &c).create_view(&Default::default());
        let (white, even) = (dot([255; 4]), dot([128, 128, 255, 255]));
        View {
            tri: pipe("solid", "shade", TriangleList, Vertex, None),
            dot: pipe("speck", "plain", TriangleStrip, Instance, None),
            line: pipe("thread", "plain", LineList, Vertex, Some(wgpu::BlendState::ALPHA_BLENDING)),
            edge: pipe("edge", "ink", LineList, Vertex, Some(wgpu::BlendState::ALPHA_BLENDING)),
            look,
            look_bind,
            skin_layout,
            white,
            even,
            target: None,
            model: vec![],
            points: None,
            lines: None,
            around: 0.5,
            above: 0.35,
            away: 2.6,
            mid: [0.0; 3],
            size: 1.0,
            slide: [0.0; 2],
            shape_only: false,
            faces: false,
            turning: false,
            turn: I3,
            crop: None,
            stale: true,
            dark: None,
            missing: false,
            rs: rs.clone(),
        }
    }

    fn skin(&self, view: &wgpu::TextureView, bumps: &wgpu::TextureView) -> wgpu::BindGroup {
        let s = self.rs.device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, mipmap_filter: wgpu::MipmapFilterMode::Linear, anisotropy_clamp: 8, ..Default::default() });
        self.rs.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.skin_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&s) }, wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(bumps) }] })
    }
    fn upload(&self, corners: &[Corner], tri: Option<&[[u32; 3]]>, edges: Option<&[[u32; 2]]>, skin: wgpu::BindGroup) -> Option<Drawn> {
        if corners.is_empty() {
            return None;
        }
        let d = &self.rs.device;
        let make = |bytes: &[u8], usage| d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytes, usage });
        let made = || Drawn { corners: make(bytemuck::cast_slice(corners), wgpu::BufferUsages::VERTEX), index: tri.map(|t| (make(bytemuck::cast_slice(t), wgpu::BufferUsages::INDEX), t.len() as u32 * 3)), edges: edges.filter(|e| !e.is_empty()).map(|e| (make(bytemuck::cast_slice(e), wgpu::BufferUsages::INDEX), e.len() as u32 * 2)), count: corners.len() as u32, skin };
        let (out, bad) = caught(d, made);
        if let Some(e) = &bad {
            log::note(format!("3D VIEW: {e}"));
        }
        bad.is_none().then_some(out)
    }
    fn picture(&self, levels: &[RgbaImage]) -> wgpu::TextureView {
        let (w, h) = levels[0].dimensions();
        let t = self.rs.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: levels.len() as u32, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FORMAT, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] });
        for (l, img) in levels.iter().enumerate() {
            let (w, h) = img.dimensions();
            self.rs.queue.write_texture(wgpu::TexelCopyTextureInfo { texture: &t, mip_level: l as u32, origin: Default::default(), aspect: Default::default() }, img.as_raw(), wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None }, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
        }
        t.create_view(&Default::default())
    }

    pub fn clear(&mut self) {
        self.model.clear();
        self.points = None;
        self.missing = false;
        self.stale = true;
    }
    pub fn redraw(&mut self) {
        self.stale = true;
    }
    /// Whether the edges of the faces can be shown.
    pub fn has_edges(&self) -> bool {
        self.model.iter().any(|m| m.edges.is_some())
    }
    pub fn empty(&self) -> bool {
        self.model.is_empty() && self.points.is_none()
    }
    /// What `ready` needs to know of the card: the widest picture and the largest piece of
    /// memory it takes.
    pub fn room(&self) -> Room {
        let l = self.rs.device.limits();
        Room { picture: l.max_texture_dimension_2d, piece: l.max_buffer_size.min(PIECE) }
    }
    pub fn show_scan(&mut self, s: &Scan, r: Ready) {
        self.clear();
        let made = |v: &View| {
            let skin = match &r.picture {
                Some(p) => v.picture(p),
                None => v.white.clone(),
            };
            let bumps = match &r.bumps {
                Some(p) => v.picture(p),
                None => v.even.clone(),
            };
            r.pieces.iter().enumerate().map(|(i, (c, t))| v.upload(c, Some(t), r.edges.get(i).map(|e| &e[..]), v.skin(&skin, &bumps))).collect::<Vec<_>>()
        };
        let (made, bad) = caught(&self.rs.device, || made(self));
        let all = made.len();
        self.model = made.into_iter().flatten().collect();
        let bytes: usize = r.pieces.iter().map(|(c, t)| size_of_val(&c[..]) + size_of_val(&t[..])).sum();
        log::note(format!("3D view: {} triangles in {all} pieces, {} MB", s.shape().0.tri.len(), bytes >> 20));
        self.missing = self.model.len() < all || bad.is_some() || all == 0;
        if self.missing {
            log::note(format!("3D VIEW: only {} of {all} pieces fit on the graphics card. {}", self.model.len(), bad.unwrap_or_default()));
        }
        self.edits(s);
        let (lo, hi) = s.turned();
        self.frame(lo, hi);
    }
    /// Turn and crop, without touching the model.
    pub fn edits(&mut self, s: &Scan) {
        if self.turn != s.edits.turn {
            let (lo, hi) = s.turned();
            self.turn = s.edits.turn;
            self.frame(lo, hi);
        }
        self.crop = s.edits.crop;
        self.stale = true;
    }
    fn frame(&mut self, lo: [f32; 3], hi: [f32; 3]) {
        self.mid = std::array::from_fn(|a| (lo[a] + hi[a]) as f64 / 2.0);
        self.size = (0..3).map(|a| ((hi[a] - lo[a]) as f64).powi(2)).sum::<f64>().sqrt().max(1e-9);
        self.slide = [0.0; 2];
        self.ground(lo[2] as f64);
        self.stale = true;
    }
    /// A mat of squares under the object.
    fn ground(&mut self, z: f64) {
        let step = self.size / 10.0;
        let n = 9i32;
        let mut c = vec![];
        for i in -n..=n {
            let t = i as f64 * step;
            let e = n as f64 * step;
            for (a, b) in [([t, -e], [t, e]), ([-e, t], [e, t])] {
                for q in [a, [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], b] {
                    let far = (q[0].hypot(q[1]) / e).min(1.0);
                    c.push(Corner { pos: [(self.mid[0] + q[0]) as f32, (self.mid[1] + q[1]) as f32, (z - self.size * 0.002) as f32], nrm: [0.0, 0.0, 1.0], col: [255, 255, 255, ((1.0 - far) * 255.0) as u8], uv: [1.0, 0.0] });
                }
            }
        }
        self.lines = self.upload(&c, None, None, self.skin(&self.white, &self.even));
    }
    /// Points as they come in during a build, seen upright.
    pub fn show_points(&mut self, s: &Snapshot) {
        let up = unit(&s.up.map(|v| v as f64));
        let side = unit(&if up[2].abs() < 0.9 { cross(&up, &[0.0, 0.0, 1.0]) } else { cross(&up, &[0.0, 1.0, 0.0]) });
        let r = [side, cross(&up, &side), up];
        let turn = |p: &[f32; 3]| -> [f32; 3] { std::array::from_fn(|a| dot(&r[a], &p.map(|v| v as f64)) as f32) };
        let eyes: Vec<[f32; 3]> = s.eyes.iter().map(turn).collect();
        let mut c: Vec<Corner> = s.points.iter().zip(&s.colors).map(|(p, c)| Corner { pos: turn(p), nrm: [0.0; 3], col: [c[0], c[1], c[2], 255], uv: [0.0; 2] }).collect();
        if c.len() < 10 {
            return;
        }
        // The places the photos were taken from ring the object, and say how large to show
        // it. Points far outside are the room.
        let middle = |mut v: Vec<f32>| { v.sort_by(f32::total_cmp); v[v.len() / 2] };
        let some = c.len().div_ceil(5000);
        let mid: [f32; 3] = std::array::from_fn(|a| middle(c.iter().step_by(some).map(|c| c.pos[a]).collect()));
        let far = |p: &[f32; 3]| (0..3).map(|a| (p[a] - mid[a]).powi(2)).sum::<f32>().sqrt();
        let reach = if eyes.is_empty() { middle(c.iter().map(|c| far(&c.pos)).collect()) * 2.0 } else { middle(eyes.iter().map(far).collect()) };
        c.retain(|c| far(&c.pos) < reach * 2.0);
        c.extend(eyes.iter().map(|p| Corner { pos: *p, nrm: [1.0; 3], col: [40, 160, 130, 255], uv: [0.0; 2] }));
        self.model.clear();
        self.turn = I3;
        self.crop = None;
        self.points = self.upload(&c, None, None, self.skin(&self.white, &self.even));
        self.mid = mid.map(|v| v as f64);
        self.size = reach as f64 * 1.2;
        self.lines = None;
        self.stale = true;
    }

    fn draw(&mut self, w: u32, h: u32, dark: bool) {
        let d = &self.rs.device;
        if self.target.as_ref().is_none_or(|t| t.size != [w, h]) {
            let make = |samples, format, usage| d.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: samples, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[] }).create_view(&Default::default());
            let at = wgpu::TextureUsages::RENDER_ATTACHMENT;
            let color = make(1, FORMAT, at | wgpu::TextureUsages::TEXTURE_BINDING);
            let mut r = self.rs.renderer.write();
            let id = match &self.target {
                Some(t) => {
                    r.update_egui_texture_from_wgpu_texture(d, &color, wgpu::FilterMode::Linear, t.id);
                    t.id
                }
                None => r.register_native_texture(d, &color, wgpu::FilterMode::Linear),
            };
            self.target = Some(Target { size: [w, h], color, soft: make(SAMPLES, FORMAT, at), depth: make(SAMPLES, DEPTH, at), id });
        }
        let t = self.target.as_ref().unwrap();
        // From the object to the eye, and the picture's right and up.
        let (sa, ca, sb, cb) = (self.around.sin(), self.around.cos(), self.above.sin(), self.above.cos());
        let back = [cb * sa, -cb * ca, sb];
        let right = [ca, sa, 0.0];
        let up = cross(&back, &right);
        let far = self.size * self.away;
        let mid: V3 = std::array::from_fn(|a| self.mid[a] - (right[a] * self.slide[0] + up[a] * self.slide[1]) * self.size);
        let eye: V3 = std::array::from_fn(|a| mid[a] + back[a] * far);
        let f = 1.0 / (0.6f64 / 2.0).tan();
        let aspect = w as f64 / h as f64;
        let (fx, fy) = if aspect > 1.0 { (f / aspect, f) } else { (f, f * aspect) };
        let (near, end) = (far * 0.02, far + self.size * 40.0);
        let t3 = |v: &V3| -dot(v, &eye);
        // Rows of the view, then of the lens, as columns for the card.
        let v = [[right[0], right[1], right[2], t3(&right)], [up[0], up[1], up[2], t3(&up)], [back[0], back[1], back[2], t3(&back)]];
        let k = end / (near - end);
        let rows: [[f64; 4]; 4] = [v[0].map(|x| x * fx), v[1].map(|x| x * fy), [v[2][0] * k, v[2][1] * k, v[2][2] * k, v[2][3] * k + near * k], v[2].map(|x| -x)];
        let light = unit(&std::array::from_fn(|a| back[a] + up[a] * 0.7 - right[a] * 0.5));
        let turn = &self.turn;
        let big = 1e30f32;
        let (lo, hi) = self.crop.unwrap_or(([-big; 3], [big; 3]));
        let ink = if dark { [0.42, 0.5, 0.48] } else { [0.45, 0.52, 0.5] };
        let look = Look {
            all: std::array::from_fn(|c| std::array::from_fn(|r| rows[r][c] as f32)),
            turn: std::array::from_fn(|c| std::array::from_fn(|r| if r < 3 && c < 3 { turn[r][c] as f32 } else { (r == c) as u8 as f32 })),
            lo: [lo[0], lo[1], lo[2], 0.0],
            hi: [hi[0], hi[1], hi[2], 0.0],
            light: [light[0] as f32, light[1] as f32, light[2] as f32, 0.0],
            page: [w as f32, h as f32, (h as f32 / 260.0).max(2.0), self.shape_only as u8 as f32],
            ground: [ink[0], ink[1], ink[2], 0.7],
        };
        self.rs.queue.write_buffer(&self.look, 0, bytemuck::bytes_of(&look));
        let g = if dark { [0.102, 0.129, 0.125] } else { [0.851, 0.878, 0.875] };
        let mut e = d.create_command_encoder(&Default::default());
        {
            let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &t.soft, resolve_target: Some(&t.color), depth_slice: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: g[0], g: g[1], b: g[2], a: 1.0 }), store: wgpu::StoreOp::Discard } })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &t.depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }), stencil_ops: None }),
                ..Default::default()
            });
            p.set_bind_group(0, &self.look_bind, &[]);
            for (pipe, list) in [(&self.tri, self.model.iter().collect::<Vec<_>>()), (&self.dot, self.points.iter().collect()), (&self.line, self.lines.iter().collect())] {
                p.set_pipeline(pipe);
                for m in list {
                    p.set_bind_group(1, &m.skin, &[]);
                    p.set_vertex_buffer(0, m.corners.slice(..));
                    if let Some((i, n)) = &m.index {
                        p.set_index_buffer(i.slice(..), wgpu::IndexFormat::Uint32);
                        p.draw_indexed(0..*n, 0, 0..1);
                    } else if std::ptr::eq(pipe, &self.dot) {
                        p.draw(0..4, 0..m.count);
                    } else {
                        p.draw(0..m.count, 0..1);
                    }
                }
            }
            if self.faces {
                p.set_pipeline(&self.edge);
                for m in &self.model {
                    if let Some((i, n)) = &m.edges {
                        p.set_bind_group(1, &m.skin, &[]);
                        p.set_vertex_buffer(0, m.corners.slice(..));
                        p.set_index_buffer(i.slice(..), wgpu::IndexFormat::Uint32);
                        p.draw_indexed(0..*n, 0, 0..1);
                    }
                }
            }
        }
        self.rs.queue.submit([e.finish()]);
    }

    /// Shows the view in the space there is. Drag to turn, right-drag or Shift-drag to move,
    /// scroll to come closer; arrow keys and + − do the same.
    pub fn ui(&mut self, ui: &mut Ui, size: Vec2, name: &str) -> egui::Response {
        let (rect, r) = ui.allocate_exact_size(size, Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
        let d = r.drag_delta();
        if d != Vec2::ZERO {
            let shift = ui.input(|i| i.modifiers.shift);
            if r.dragged_by(egui::PointerButton::Primary) && !shift {
                self.around -= d.x as f64 * 0.008;
                self.above = (self.above + d.y as f64 * 0.008).clamp(-1.55, 1.55);
            } else {
                let k = self.away * 0.62 / size.min_elem() as f64;
                self.slide[0] += d.x as f64 * k;
                self.slide[1] -= d.y as f64 * k;
            }
            self.turning = false;
            self.stale = true;
        }
        if r.hovered() {
            let (roll, zoom) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            if roll != 0.0 || zoom != 1.0 {
                self.away = (self.away * (-roll as f64 * 0.002).exp() / zoom as f64).clamp(0.3, 12.0);
                self.stale = true;
            }
        }
        if r.clicked() {
            r.request_focus();
        }
        if r.has_focus() {
            ui.memory_mut(|m| m.set_focus_lock_filter(r.id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
            ui.input(|i| {
                for (key, a, b, z) in [(egui::Key::ArrowLeft, 0.1, 0.0, 1.0), (egui::Key::ArrowRight, -0.1, 0.0, 1.0), (egui::Key::ArrowUp, 0.0, 0.1, 1.0), (egui::Key::ArrowDown, 0.0, -0.1, 1.0), (egui::Key::Plus, 0.0, 0.0, 0.9), (egui::Key::Equals, 0.0, 0.0, 0.9), (egui::Key::Minus, 0.0, 0.0, 1.1)] {
                    if i.key_pressed(key) {
                        self.around += a;
                        self.above = (self.above + b).clamp(-1.55, 1.55);
                        self.away = (self.away * z).clamp(0.3, 12.0);
                        self.turning = false;
                        self.stale = true;
                    }
                }
            });
        }
        if self.turning {
            self.around += ui.input(|i| i.stable_dt.min(0.1)) as f64 * 0.35;
            self.stale = true;
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }
        let dark = ui.visuals().dark_mode;
        let k = ui.ctx().pixels_per_point();
        let (w, h) = (((rect.width() * k) as u32).clamp(1, 8192), ((rect.height() * k) as u32).clamp(1, 8192));
        if self.stale || self.dark != Some(dark) || self.target.as_ref().is_none_or(|t| t.size != [w, h]) {
            self.draw(w, h, dark);
            self.stale = false;
            self.dark = Some(dark);
        }
        let t = self.target.as_ref().unwrap();
        ui.painter().add(egui::Shape::image(t.id, rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE));
        r
    }
}
impl Drop for View {
    fn drop(&mut self) {
        if let Some(t) = &self.target {
            self.rs.renderer.write().free_texture(&t.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_mesh_is_cut_into_pieces_that_make_it_whole_again() {
        // A sheet of 100 by 100 squares.
        let n = 101u32;
        let tri: Vec<[u32; 3]> = (0..100 * 100).flat_map(|i| { let a = i / 100 * n + i % 100; [[a, a + 1, a + n], [a + 1, a + n + 1, a + n]] }).collect();
        let corner = |i: usize| Corner { pos: [i as f32, 0.0, 0.0], nrm: [0.0; 3], col: [0; 4], uv: [0.0; 2] };
        let most = 36 * 1000;
        let p = cut((n * n) as usize, &tri, corner, most);
        assert!(p.len() > 5, "{}", p.len());
        assert!(p.iter().all(|(c, t)| size_of_val(&c[..]) as u64 <= most && size_of_val(&t[..]) as u64 <= most));
        let back: Vec<[u32; 3]> = p.iter().flat_map(|(c, t)| t.iter().map(|t| t.map(|i| c[i as usize].pos[0] as u32))).collect();
        assert_eq!(back, tri);
    }
}
