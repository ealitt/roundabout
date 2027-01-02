//! The graphics card, through wgpu: Metal on a Mac, DirectX 12 or Vulkan on Windows, Vulkan
//! on Linux. One set of shaders for all of them.
//!
//! Two things keep a card out of trouble, both learned from Spirula Studio's notes on card
//! crashes: every job is cut to a fraction of a second, by the speed measured so far, since
//! the system takes a card for hung after about two; and a card that stops answering is
//! given up on, and the processor does the rest.
pub mod depth;
pub mod fit;
pub mod matcher;
pub mod near;
pub mod pairs;
pub mod sift;

use anyhow::{anyhow, bail, Result};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
pub use wgpu;

/// How long one job on the card may take.
const JOB: f64 = 0.12;
const SILENT: Duration = Duration::from_secs(20);
const COMPILE: Duration = Duration::from_secs(40);


/// For comparing: ROUNDABOUT_TUNING=guarded,full turns single improvements off.
fn tuning(word: &str) -> bool {
    std::env::var("ROUNDABOUT_TUNING").is_ok_and(|t| t.split(',').any(|x| x == word))
}

pub struct Maker {
    device: wgpu::Device,
    /// The card works with half-size numbers, as Apple's and most newer ones do.
    pub half: bool,
    /// One of Apple's own chips, which take programs in Metal's language.
    apple: bool,
}
impl Maker {
    /// A program in Metal's own language, for what ours can't say, on Apple's chips. Its
    /// storage buffers are numbered from 0; those before `written` are only read.
    pub fn native(&self, entry: &str, code: &str, threads: u32, buffers: u32) -> Option<wgpu::ComputePipeline> {
        if !self.apple || tuning("portable") {
            return None;
        }
        let entries: Vec<_> = (0..buffers)
            .map(|binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: binding < 4 }, has_dynamic_offset: false, min_binding_size: None }, count: None })
            .collect();
        let group = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries });
        let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&group)], ..Default::default() });
        // SAFETY: the code is ours, and stays inside its buffers.
        let module = unsafe {
            self.device.create_shader_module_passthrough(wgpu::ShaderModuleDescriptorPassthrough {
                label: Some(entry),
                entry_points: std::borrow::Cow::Owned(vec![wgpu::PassthroughShaderEntryPoint { name: entry.into(), workgroup_size: (threads, 1, 1) }]),
                msl: Some(code.into()),
                ..Default::default()
            })
        };
        Some(self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(entry), layout: Some(&layout), module: &module, entry_point: Some(entry), compilation_options: Default::default(), cache: None }))
    }
    pub fn pipeline(&self, module: &wgpu::ShaderModule, entry: &str) -> wgpu::ComputePipeline {
        self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(entry), layout: None, module, entry_point: Some(entry), compilation_options: Default::default(), cache: None })
    }
    /// Without the guards that wgpu adds for shaders from strangers: a test on every array
    /// access and a counter in every loop. They cost up to half the speed in Metal. Ours stay
    /// inside their buffers and their loops end by themselves, so keep it that way.
    pub fn module(&self, code: &str) -> wgpu::ShaderModule {
        let d = wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(code.into()) };
        if tuning("guarded") {
            return self.device.create_shader_module(d);
        }
        // SAFETY: every index in shaders/*.wgsl is tested or bounded there, and every loop has
        // a fixed end.
        unsafe { self.device.create_shader_module_trusted(d, wgpu::ShaderRuntimeChecks::unchecked()) }
    }
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }
}

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
    pub limits: wgpu::Limits,
    gone: Arc<AtomicBool>,
    /// Work units a second, by kind of work.
    speed: Mutex<HashMap<&'static str, f64>>,
    pool: Pool,
    seats: (Mutex<usize>, Condvar),
    sift: OnceLock<Option<sift::Pipes>>,
    matcher: OnceLock<Option<matcher::Pipes>>,
    near: OnceLock<Option<near::Pipes>>,
    fit: OnceLock<Option<fit::Pipes>>,
    pairs: OnceLock<Option<pairs::Pipes>>,
    /// By the size of the window, its step, the way to sweep, and the photos compared.
    depth: Mutex<HashMap<(i32, i32, bool, usize, bool), Arc<OnceLock<Option<depth::Pipes>>>>>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Card {
    pub name: String,
    pub kind: &'static str,
    pub through: String,
    pub software: bool,
}

fn dxc() -> Option<std::path::PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    std::env::var_os("ROUNDABOUT_DXC").map(std::path::PathBuf::from).into_iter().chain(crate::models::beside().into_iter().map(|d| d.join("dxcompiler.dll"))).find(|p| p.is_file())
}
fn describe(i: &wgpu::AdapterInfo) -> Card {
    use wgpu::DeviceType::*;
    let kind = match i.device_type {
        DiscreteGpu => "graphics card",
        IntegratedGpu => "built-in graphics",
        VirtualGpu => "shared graphics",
        Cpu => "software",
        Other => "graphics",
    };
    Card { name: i.name.clone(), kind, through: format!("{:?}", i.backend), software: i.device_type == Cpu }
}

fn instance() -> &'static wgpu::Instance {
    static I: OnceLock<wgpu::Instance> = OnceLock::new();
    I.get_or_init(|| {
        let mut d = wgpu::InstanceDescriptor::new_without_display_handle();
        d.backends = wgpu::Backends::PRIMARY;
        // The compiler that Windows itself brings takes forever over our longer programs, so
        // Microsoft's newer one comes with the app. Without it, only Vulkan is used.
        if let Some(p) = dxc() {
            d.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::DynamicDxc { dxc_path: p.to_string_lossy().into_owned() };
        } else {
            d.backends -= wgpu::Backends::DX12;
        }
        d.flags = wgpu::InstanceFlags::empty();
        wgpu::Instance::new(d)
    })
}

/// The cards there are, best first.
pub fn cards() -> Vec<Card> {
    adapters().iter().map(|a| describe(&a.get_info())).collect()
}
fn adapters() -> Vec<wgpu::Adapter> {
    let mut list = pollster::block_on(instance().enumerate_adapters(wgpu::Backends::PRIMARY));
    let rank = |a: &wgpu::Adapter| {
        let i = a.get_info();
        let kind = match i.device_type {
            wgpu::DeviceType::DiscreteGpu => 0,
            wgpu::DeviceType::IntegratedGpu => 1,
            wgpu::DeviceType::VirtualGpu => 2,
            wgpu::DeviceType::Other => 3,
            wgpu::DeviceType::Cpu => 9,
        };
        // On Windows the same card shows up twice. DirectX is the better kept road there.
        (kind, i.backend != wgpu::Backend::Dx12)
    };
    list.sort_by_key(rank);
    list
}

impl Gpu {
    /// Opens the best card. A software one is slower than our own processor code, so it only
    /// counts when `software` allows it, for tests.
    pub fn open(software: bool) -> Option<Arc<Gpu>> {
        for a in adapters() {
            let info = a.get_info();
            if info.device_type == wgpu::DeviceType::Cpu && !software {
                continue;
            }
            if let Ok(g) = Gpu::on(&a) {
                return Some(Arc::new(g));
            }
        }
        None
    }
    /// Opens the card with this name.
    pub fn named(name: &str) -> Option<Arc<Gpu>> {
        adapters().iter().filter(|a| a.get_info().name == name).find_map(|a| Gpu::on(a).ok()).map(Arc::new)
    }
    fn on(a: &wgpu::Adapter) -> Result<Gpu> {
        let has = a.limits();
        let apple = cfg!(all(target_os = "macos", target_arch = "aarch64"));
        let want = wgpu::Limits {
            max_buffer_size: has.max_buffer_size,
            max_storage_buffer_binding_size: has.max_storage_buffer_binding_size,
            max_texture_dimension_2d: has.max_texture_dimension_2d,
            max_texture_array_layers: has.max_texture_array_layers,
            max_compute_workgroups_per_dimension: has.max_compute_workgroups_per_dimension,
            ..wgpu::Limits::default()
        };
        let (device, queue) = pollster::block_on(a.request_device(&wgpu::DeviceDescriptor {
            label: Some("roundabout"),
            required_features: if tuning("full") { wgpu::Features::empty() } else { a.features() & wgpu::Features::SHADER_F16 } | if apple { a.features() & wgpu::Features::PASSTHROUGH_SHADERS } else { wgpu::Features::empty() },
            required_limits: want.clone(),
            experimental_features: if apple { unsafe { wgpu::ExperimentalFeatures::enabled() } } else { Default::default() },
            memory_hints: wgpu::MemoryHints::Performance,
            ..Default::default()
        }))?;
        let gone = Arc::new(AtomicBool::new(false));
        let g = gone.clone();
        device.set_device_lost_callback(move |why, text| {
            // The app lets go of a card itself when it ends.
            if why != wgpu::DeviceLostReason::Destroyed {
                crate::log::note(format!("GRAPHICS CARD LOST: {why:?} {text}"));
            }
            g.store(true, Ordering::Relaxed)
        });
        // Errors are read where they happen; one that slips through must not end the app.
        device.on_uncaptured_error(Arc::new(|e| {
            #[cfg(test)]
            println!("{e}");
            crate::log::note(format!("GRAPHICS CARD: {e}"))
        }));
        let i = a.get_info();
        crate::log::note(format!("graphics card: {} through {:?}, {} {}, pieces of {} MB at most", i.name, i.backend, i.driver, i.driver_info, want.max_buffer_size >> 20));
        Ok(Gpu {
            info: i,
            limits: device.limits(),
            device,
            queue,
            gone,
            speed: Mutex::default(),
            pool: Pool::default(),
            seats: (Mutex::new(3), Condvar::new()),
            sift: OnceLock::new(),
            matcher: OnceLock::new(),
            near: OnceLock::new(),
            fit: OnceLock::new(),
            pairs: OnceLock::new(),
            depth: Mutex::default(),
        })
    }
    pub fn card(&self) -> Card {
        describe(&self.info)
    }
    pub fn alive(&self) -> bool {
        !self.gone.load(Ordering::Relaxed)
    }
    /// Largest piece of memory one shader can look at.
    pub fn most(&self) -> u64 {
        (self.limits.max_storage_buffer_binding_size as u64).min(self.limits.max_buffer_size)
    }

    /// A few threads at a time keep the card busy and its memory free.
    pub fn seat(&self) -> Seat<'_> {
        let mut free = self.seats.0.lock().unwrap();
        while *free == 0 {
            free = self.seats.1.wait(free).unwrap();
        }
        *free -= 1;
        Seat(self)
    }

    pub fn buffer(&self, size: u64, usage: wgpu::BufferUsages) -> Buf<'_> {
        self.pool.take(&self.device, size, usage, self)
    }
    /// A buffer with this in it.
    pub fn filled(&self, data: &[u8], usage: wgpu::BufferUsages) -> Buf<'_> {
        let b = self.buffer(data.len() as u64, usage | wgpu::BufferUsages::COPY_DST);
        self.queue.write_buffer(&b, 0, data);
        b
    }
    pub fn uniform<T: bytemuck::Pod>(&self, v: &T) -> Buf<'_> {
        self.filled(bytemuck::bytes_of(v), wgpu::BufferUsages::UNIFORM)
    }
    /// The compiled shaders of one step, made at first use. Some drivers take minutes over a
    /// long shader; by then the processor would have finished the work, so they are given up on.
    pub fn compiled<'a, T: Send + 'static>(&self, slot: &'a OnceLock<Option<T>>, make: impl FnOnce(&Maker) -> T + Send + 'static) -> Result<&'a T> {
        slot.get_or_init(|| {
            let (tell, done) = mpsc::channel();
            let maker = self.maker();
            std::thread::spawn(move || {
                let _ = tell.send(make(&maker));
            });
            let made = done.recv_timeout(COMPILE).ok();
            if made.is_none() {
                crate::log::note("GRAPHICS CARD: its driver took too long over a shader, so the processor goes on");
                self.gone.store(true, Ordering::Relaxed);
            }
            made
        })
        .as_ref()
        .ok_or_else(|| anyhow!("the graphics card's driver took too long over a shader"))
    }
    pub fn maker(&self) -> Maker {
        let has = self.device.features();
        Maker { device: self.device.clone(), half: has.contains(wgpu::Features::SHADER_F16), apple: has.contains(wgpu::Features::PASSTHROUGH_SHADERS) }
    }
    /// One pass of one shader.
    pub fn pass(&self, encoder: &mut wgpu::CommandEncoder, pipe: &wgpu::ComputePipeline, bind: &[(u32, wgpu::BindingResource)], groups: (u32, u32)) {
        let entries: Vec<_> = bind.iter().map(|(b, r)| wgpu::BindGroupEntry { binding: *b, resource: r.clone() }).collect();
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipe.get_bind_group_layout(0), entries: &entries });
        let mut p = encoder.begin_compute_pass(&Default::default());
        p.set_pipeline(pipe);
        p.set_bind_group(0, &group, &[]);
        p.dispatch_workgroups(groups.0, groups.1, 1);
    }
    pub fn encoder(&self) -> wgpu::CommandEncoder {
        self.device.create_command_encoder(&Default::default())
    }

    /// Waits for work that was handed in. A card that stays silent is given up on.
    pub fn wait(&self, for_: Option<wgpu::SubmissionIndex>) -> Result<()> {
        if !self.alive() {
            bail!("the graphics card went away");
        }
        match self.device.poll(wgpu::PollType::Wait { submission_index: for_, timeout: Some(SILENT) }) {
            Ok(_) if self.alive() => Ok(()),
            Ok(_) => Err(anyhow!("the graphics card went away")),
            Err(e) => {
                crate::log::note(format!("GRAPHICS CARD: no answer after {} s, given up on", SILENT.as_secs()));
                self.gone.store(true, Ordering::Relaxed);
                Err(anyhow!("the graphics card stopped answering ({e:?})"))
            }
        }
    }
    /// Hands in the encoder's work and starts a new one. `stamps` finds out whether it was done.
    pub fn hand_in(&self, encoder: &mut wgpu::CommandEncoder, stamps: &Stamps) -> wgpu::SubmissionIndex {
        stamps.stamp(encoder);
        self.queue.submit([std::mem::replace(encoder, self.encoder()).finish()])
    }
    /// Runs the rest of `encoder`, then reads these parts of buffers back, if all of it and
    /// all that `stamps` saw handed in before was done.
    pub fn read(&self, mut encoder: wgpu::CommandEncoder, stamps: &Stamps, parts: &[(&wgpu::Buffer, u64, u64)]) -> Result<Vec<u8>> {
        stamps.stamp(&mut encoder);
        let marks = stamps.count.get().min(STAMPS) * 4;
        let total: u64 = marks + parts.iter().map(|p| p.2).sum::<u64>();
        let back = self.buffer(total, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        encoder.copy_buffer_to_buffer(&stamps.marks, 0, &back, 0, marks);
        let mut at = marks;
        for (b, from, len) in parts {
            encoder.copy_buffer_to_buffer(b, *from, &back, at, *len);
            at += len;
        }
        let ticket = self.queue.submit([encoder.finish()]);
        let (tell, told) = mpsc::channel();
        let slice = back.slice(..total);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            tell.send(r).ok();
        });
        self.wait(Some(ticket))?;
        // Another thread's wait may be the one that calls back, so give it a moment.
        told.recv_timeout(SILENT).map_err(|_| anyhow!("the graphics card stopped answering"))??;
        let mut out = slice.get_mapped_range()?.to_vec();
        back.unmap();
        let done = out.drain(..marks as usize).collect::<Vec<u8>>().chunks_exact(4).all(|m| m == stamps.number.to_le_bytes());
        if done { Ok(out) } else { Err(anyhow!(Dropped)) }
    }

    /// Whether the card did what it was given so far, as when it was sent photos.
    pub fn settled(&self) -> Result<()> {
        self.read(self.encoder(), &Stamps::new(self), &[]).map(|_| ())
    }

    /// Tries once more, in smaller jobs, when the card dropped some of the work.
    pub fn twice<T>(&self, work: impl Fn() -> Result<T>) -> Result<T> {
        match work() {
            Err(e) if e.is::<Dropped>() => {
                crate::log::note("GRAPHICS CARD: it dropped a job without saying so. Trying again, in smaller ones");
                self.speed.lock().unwrap().values_mut().for_each(|s| *s *= 0.25);
                std::thread::sleep(Duration::from_secs(1));
                work().inspect_err(|e| {
                    if e.is::<Dropped>() {
                        crate::log::note("GRAPHICS CARD: it dropped a job again, so the processor goes on");
                        self.gone.store(true, Ordering::Relaxed);
                    }
                })
            }
            r => r,
        }
    }

    /// Runs `work` and turns what the card complains about into an error.
    pub fn guarded<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        if !self.alive() {
            bail!("the graphics card went away");
        }
        let memory = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let valid = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let out = work();
        let bad = [pollster::block_on(valid.pop()), pollster::block_on(memory.pop())].into_iter().flatten().next();
        match bad {
            Some(e) => {
                crate::log::note(format!("GRAPHICS CARD: {e}"));
                Err(anyhow!("graphics card: {e}"))
            }
            None => out,
        }
    }

    /// How many units of this kind of work fit in one job, from what earlier ones took.
    pub fn ration(&self, kind: &'static str, first: f64) -> f64 {
        self.speed.lock().unwrap().get(kind).map_or(first, |s| s * JOB)
    }
    pub fn learn(&self, kind: &'static str, units: f64, since: Instant) {
        let now = units / since.elapsed().as_secs_f64().max(1e-4);
        let mut all = self.speed.lock().unwrap();
        let s = all.entry(kind).or_insert(now);
        // Speeding up is taken on slowly, slowing down at once.
        *s = if now < *s { now } else { 0.6 * *s + 0.4 * now };
    }
}

/// Work that the card was given and never did.
#[derive(Debug)]
struct Dropped;
impl std::fmt::Display for Dropped {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "the graphics card dropped a job")
    }
}
impl std::error::Error for Dropped {}

/// Metal stops a job that takes too long or goes wrong, and may then ignore the ones after it.
/// wgpu doesn't tell: the results are just empty. So every job ends by leaving a number
/// behind, new for each piece of work, and `read` looks whether all of them are there.
pub struct Stamps<'a> {
    source: Buf<'a>,
    marks: Buf<'a>,
    number: u32,
    count: std::cell::Cell<u64>,
    #[cfg(test)]
    pub forget: bool,
}
/// Past this many jobs, later ones write over earlier ones.
const STAMPS: u64 = 4096;
impl<'a> Stamps<'a> {
    pub fn new(gpu: &'a Gpu) -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        Stamps {
            source: gpu.filled(&number.to_le_bytes(), wgpu::BufferUsages::COPY_SRC),
            marks: gpu.buffer(STAMPS * 4, wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST),
            number,
            count: Default::default(),
            #[cfg(test)]
            forget: false,
        }
    }
    fn stamp(&self, encoder: &mut wgpu::CommandEncoder) {
        let k = self.count.replace(self.count.get() + 1);
        #[cfg(test)]
        if self.forget && k == 0 {
            return;
        }
        encoder.copy_buffer_to_buffer(&self.source, 0, &self.marks, k % STAMPS * 4, 4);
    }
}

pub struct Seat<'a>(&'a Gpu);
impl Drop for Seat<'_> {
    fn drop(&mut self) {
        *self.0.seats.0.lock().unwrap() += 1;
        self.0.seats.1.notify_one();
    }
}

/// Many small uniforms in one buffer, written once before the work is handed in.
pub struct Slots<'a> {
    buffer: Buf<'a>,
    data: std::cell::RefCell<Vec<u8>>,
    room: usize,
}
const SLOT: usize = 256;
impl<'a> Slots<'a> {
    pub fn new(gpu: &'a Gpu, room: usize) -> Self {
        Slots { buffer: gpu.buffer((room * SLOT) as u64, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST), data: Default::default(), room }
    }
    pub fn put<T: bytemuck::Pod>(&self, v: &T) -> wgpu::BindingResource<'_> {
        let mut d = self.data.borrow_mut();
        let at = d.len();
        assert!(at / SLOT < self.room, "too few slots");
        d.extend_from_slice(bytemuck::bytes_of(v));
        d.resize(at + SLOT, 0);
        self.buffer.part(at as u64, std::mem::size_of::<T>() as u64)
    }
    /// Starts over, once the work that used them is done.
    pub fn reset(&self) {
        self.data.borrow_mut().clear();
    }
    pub fn write(&self) {
        self.buffer.gpu.queue.write_buffer(&self.buffer, 0, &self.data.borrow());
    }
}

// ── Buffers, used again ─────────────────────────────────────────────────────────
// Photos of a set are the same size, so what one needed the next one needs too. Making and
// clearing hundreds of megabytes for each would cost more than some of the work itself.
#[derive(Default)]
struct Pool {
    free: Mutex<HashMap<(u64, wgpu::BufferUsages), Vec<wgpu::Buffer>>>,
}
const KEPT: usize = 4;
impl Pool {
    fn take<'a>(&self, device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages, gpu: &'a Gpu) -> Buf<'a> {
        // Rounded up to one of eight steps per doubling.
        let s = size.max(256);
        let step = (s.next_power_of_two() >> 4).max(256);
        let size = s.div_ceil(step) * step;
        let hit = self.free.lock().unwrap().get_mut(&(size, usage)).and_then(Vec::pop);
        let buffer = hit.unwrap_or_else(|| device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false }));
        Buf { buffer: Some(buffer), usage, gpu }
    }
}
/// A buffer that goes back into the pool.
pub struct Buf<'a> {
    buffer: Option<wgpu::Buffer>,
    usage: wgpu::BufferUsages,
    gpu: &'a Gpu,
}
impl std::ops::Deref for Buf<'_> {
    type Target = wgpu::Buffer;
    fn deref(&self) -> &wgpu::Buffer {
        self.buffer.as_ref().unwrap()
    }
}
impl Buf<'_> {
    pub fn part(&self, from: u64, len: u64) -> wgpu::BindingResource<'_> {
        wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: self, offset: from, size: wgpu::BufferSize::new(len.max(4)) })
    }
}
impl Drop for Buf<'_> {
    fn drop(&mut self) {
        let b = self.buffer.take().unwrap();
        let mut free = self.gpu.pool.free.lock().unwrap();
        let list = free.entry((b.size(), self.usage)).or_default();
        if list.len() < KEPT && self.gpu.alive() {
            list.push(b);
        } else {
            b.destroy();
        }
    }
}
impl Gpu {
    /// Lets go of the spare buffers, between steps that need different ones.
    pub fn tidy(&self) {
        self.pool.free.lock().unwrap().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_job_is_noticed_and_tried_again() {
        let Some(g) = Gpu::open(true) else { return };
        let tries = std::cell::Cell::new(0);
        let work = |bad: u32| {
            tries.set(tries.get() + 1);
            let mut stamps = Stamps::new(&g);
            stamps.forget = tries.get() <= bad;
            let b = g.filled(&[7; 16], wgpu::BufferUsages::COPY_SRC);
            let mut e = g.encoder();
            g.hand_in(&mut e, &stamps);
            g.read(e, &stamps, &[(&b, 0, 16)])
        };
        assert_eq!(g.twice(|| work(0)).unwrap(), [7; 16]);
        tries.set(0);
        assert_eq!(g.twice(|| work(1)).unwrap(), [7; 16]);
        assert_eq!((tries.get(), g.alive()), (2, true));
        tries.set(0);
        assert!(g.twice(|| work(2)).is_err() && !g.alive());
    }
}
