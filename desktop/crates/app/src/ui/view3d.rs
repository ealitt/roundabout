//! The 3D view: a model, points, or both, on a mat of squares. It is drawn into a picture of
//! its own, which the window then shows like any other.
use eframe::egui::{self, Rect, Sense, Ui, Vec2};
use eframe::egui_wgpu::{wgpu, RenderState};
use roundabout_engine::job::Snapshot;
use roundabout_engine::math::{cross, dot, unit, M3, V3};
use roundabout_engine::model::Scan;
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
    look: wgpu::Buffer,
    look_bind: wgpu::BindGroup,
    skin_layout: wgpu::BindGroupLayout,
    white: wgpu::TextureView,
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
    pub turning: bool,
    turn: M3,
    crop: Option<([f32; 3], [f32; 3])>,
    stale: bool,
    dark: Option<bool>,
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
        let skin_layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[entry(0, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }), entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering))],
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
        let white = d.create_texture_with_data(&rs.queue, &wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FORMAT, usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] }, Default::default(), &[255; 4]).create_view(&Default::default());
        View {
            tri: pipe("solid", "shade", TriangleList, Vertex, None),
            dot: pipe("speck", "plain", TriangleStrip, Instance, None),
            line: pipe("thread", "plain", LineList, Vertex, Some(wgpu::BlendState::ALPHA_BLENDING)),
            look,
            look_bind,
            skin_layout,
            white,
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
            turning: false,
            turn: I3,
            crop: None,
            stale: true,
            dark: None,
            rs: rs.clone(),
        }
    }

    fn skin(&self, view: &wgpu::TextureView) -> wgpu::BindGroup {
        let s = self.rs.device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, mipmap_filter: wgpu::MipmapFilterMode::Linear, anisotropy_clamp: 8, ..Default::default() });
        self.rs.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.skin_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&s) }] })
    }
    fn upload(&self, corners: &[Corner], tri: Option<&[[u32; 3]]>, skin: wgpu::BindGroup) -> Option<Drawn> {
        let d = &self.rs.device;
        let (a, b) = (size_of_val(corners) as u64, tri.map_or(0, |t| size_of_val(t) as u64));
        // A mesh past what the card takes in one piece is left out rather than ending the app.
        if corners.is_empty() || a.max(b) > d.limits().max_buffer_size {
            return None;
        }
        let make = |bytes: &[u8], usage| d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytes, usage });
        Some(Drawn { corners: make(bytemuck::cast_slice(corners), wgpu::BufferUsages::VERTEX), index: tri.map(|t| (make(bytemuck::cast_slice(t), wgpu::BufferUsages::INDEX), t.len() as u32 * 3)), count: corners.len() as u32, skin })
    }
    /// The photo color, with smaller and smaller copies so it does not shimmer from afar.
    fn picture(&self, img: &image::RgbImage) -> wgpu::TextureView {
        let most = self.rs.device.limits().max_texture_dimension_2d;
        let (w, h) = roundabout_engine::photos::fit(img.width(), img.height(), most);
        let mut now = roundabout_engine::photos::shrink(img.clone(), w, h);
        let levels = w.max(h).ilog2().min(6) + 1;
        let t = self.rs.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: levels, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FORMAT, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] });
        for l in 0..levels {
            let (w, h) = now.dimensions();
            let rgba: Vec<u8> = now.as_raw().chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect();
            self.rs.queue.write_texture(wgpu::TexelCopyTextureInfo { texture: &t, mip_level: l, origin: Default::default(), aspect: Default::default() }, &rgba, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None }, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
            now = roundabout_engine::photos::shrink(now, (w / 2).max(1), (h / 2).max(1));
        }
        t.create_view(&Default::default())
    }

    pub fn clear(&mut self) {
        self.model.clear();
        self.points = None;
        self.stale = true;
    }
    pub fn redraw(&mut self) {
        self.stale = true;
    }
    pub fn empty(&self) -> bool {
        self.model.is_empty() && self.points.is_none()
    }
    pub fn show_scan(&mut self, s: &Scan) {
        self.clear();
        let n = normals(&s.solid);
        let drawn = if let Some(w) = &s.wrapped {
            let m = Mesh { pos: w.pos.clone(), col: vec![], tri: w.tri.clone() };
            // Corners that lie on a seam share one direction, or the seam would show.
            let mut at = std::collections::HashMap::new();
            for (p, n) in s.solid.pos.iter().zip(&n) {
                at.insert(p.map(f32::to_bits), *n);
            }
            let own = normals(&m);
            let c: Vec<Corner> = (0..m.pos.len()).map(|i| Corner { pos: m.pos[i], nrm: at.get(&m.pos[i].map(f32::to_bits)).copied().unwrap_or(own[i]), col: [255; 4], uv: w.uv[i] }).collect();
            self.upload(&c, Some(&m.tri), self.skin(&self.picture(&w.picture)))
        } else {
            let c: Vec<Corner> = s.solid.pos.iter().zip(&n).zip(&s.solid.col).map(|((p, n), c)| Corner { pos: *p, nrm: *n, col: [c[0], c[1], c[2], 255], uv: [0.0; 2] }).collect();
            self.upload(&c, Some(&s.solid.tri), self.skin(&self.white))
        };
        self.model.extend(drawn);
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
        self.lines = self.upload(&c, None, self.skin(&self.white));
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
        self.points = self.upload(&c, None, self.skin(&self.white));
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
