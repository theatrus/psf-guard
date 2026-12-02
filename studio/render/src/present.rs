//! A canvas's present thread: the one place that waits for a display.
//!
//! The render thread draws each canvas's frame into a texture of its own,
//! the front, and hands it here. This thread takes the surface's next
//! texture, copies the front to it and presents it. Taking the next
//! texture waits for the display's refresh, so each window waits for its
//! own display and none holds up the render thread or another window.
//!
//! The GPU runs what is submitted in the order it was submitted, and the
//! render thread writes a front in one submission. A copy made here
//! therefore reads a whole frame: the one before, or the new one.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// How long the thread rests after the surface gave no texture, as it does
/// while its window is covered, before it is asked again.
const NO_TEXTURE_REST: Duration = Duration::from_millis(100);

/// Called after each frame is presented, or could not be, so the render
/// thread draws the next.
pub type Presented = Arc<dyn Fn() + Send + Sync>;

/// The turn to submit work to the GPU, shared by the render thread and
/// the present threads.
///
/// wgpu refuses to configure a surface while another thread submits work:
/// it waits for the device's queue to empty first, and a submission made
/// meanwhile leaves it not empty. So a thread holds the turn while it
/// submits, and a present thread holds it while it configures its surface.
/// Nobody holds it while waiting for a display.
#[derive(Clone, Default)]
pub(crate) struct GpuTurn(Arc<Mutex<()>>);

impl GpuTurn {
    pub fn hold(&self) -> std::sync::MutexGuard<'_, ()> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// A front to present: the texture, and a number that changes when the
/// texture is another one.
struct Front {
    texture: wgpu::Texture,
    generation: u64,
}

#[derive(Default)]
struct Slot {
    next: Option<Front>,
    stop: bool,
    /// Why the last frame was not presented, until one is.
    error: Option<String>,
}

struct State {
    slot: Mutex<Slot>,
    wake: Condvar,
    /// Whether a frame handed over is still to be presented.
    busy: AtomicBool,
    /// How long the last frame waited for the surface's texture, in
    /// microseconds.
    acquire_us: AtomicU32,
}

/// One surface and the thread that presents to it.
pub(crate) struct Presenter {
    state: Arc<State>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Presenter {
    /// Starts the thread that presents to `surface`, configured as
    /// `config` at each front's size.
    pub fn start(
        device: wgpu::Device,
        queue: wgpu::Queue,
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
        (presented, turn): (Presented, GpuTurn),
    ) -> Self {
        let state = Arc::new(State {
            slot: Mutex::new(Slot::default()),
            wake: Condvar::new(),
            busy: AtomicBool::new(false),
            acquire_us: AtomicU32::new(0),
        });
        let thread = std::thread::Builder::new()
            .name("canvas present".into())
            .spawn({
                let state = state.clone();
                move || {
                    run(
                        &state,
                        &device,
                        &queue,
                        &surface,
                        config,
                        &(presented, turn),
                    )
                }
            })
            .expect("spawning the present thread");
        Self {
            state,
            thread: Some(thread),
        }
    }

    /// Hands over a front to present. A front not yet presented is
    /// replaced: only the newest is shown.
    pub fn show(&self, texture: &wgpu::Texture, generation: u64) {
        let mut slot = self.state.slot.lock().expect("present slot");
        self.state.busy.store(true, Ordering::Release);
        slot.next = Some(Front {
            texture: texture.clone(),
            generation,
        });
        drop(slot);
        self.state.wake.notify_one();
    }

    /// Whether a front handed over is still to be presented.
    pub fn busy(&self) -> bool {
        self.state.busy.load(Ordering::Acquire)
    }

    /// How long the last frame waited for the surface's texture.
    pub fn acquire_ms(&self) -> f32 {
        self.state.acquire_us.load(Ordering::Relaxed) as f32 / 1000.0
    }

    /// Why the last frame was not presented, or `None` when it was.
    pub fn error(&self) -> Option<String> {
        self.state.slot.lock().expect("present slot").error.clone()
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        self.state.slot.lock().expect("present slot").stop = true;
        self.state.wake.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

const COPY_SHADER: &str = "
@group(0) @binding(0) var front: texture_2d<f32>;

@vertex
fn copy_vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

@fragment
fn copy_fragment(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(front, vec2<i32>(at.xy), 0);
}
";

fn run(
    state: &State,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    surface: &wgpu::Surface<'static>,
    mut config: wgpu::SurfaceConfiguration,
    (presented, turn): &(Presented, GpuTurn),
) {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("front"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("front"),
        source: wgpu::ShaderSource::Wgsl(COPY_SHADER.into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("front"),
        bind_group_layouts: &[Some(&layout)],
        ..Default::default()
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("front"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("copy_vertex"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("copy_fragment"),
            targets: &[Some(config.format.into())],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    // The front last bound, by its generation.
    let mut bound: Option<(u64, wgpu::BindGroup)> = None;
    let mut configured = false;
    loop {
        let front = {
            let mut slot = state.slot.lock().expect("present slot");
            loop {
                if slot.stop {
                    return;
                }
                if let Some(front) = slot.next.take() {
                    break front;
                }
                slot = state.wake.wait(slot).expect("present slot");
            }
        };
        let size = front.texture.size();
        if !configured || (config.width, config.height) != (size.width, size.height) {
            config.width = size.width;
            config.height = size.height;
            let _held = turn.hold();
            surface.configure(device, &config);
            configured = true;
        }
        if bound
            .as_ref()
            .is_none_or(|(generation, _)| *generation != front.generation)
        {
            let view = front
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("front"),
                layout: &layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                }],
            });
            bound = Some((front.generation, group));
        }
        let started = Instant::now();
        let target = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => Some(texture),
            other => {
                let _held = turn.hold();
                surface.configure(device, &config);
                if std::env::var_os("PSF_STUDIO_TIMING").is_some() {
                    eprintln!("present: the surface had no texture: {other:?}");
                }
                state.slot.lock().expect("present slot").error =
                    Some(format!("the surface had no texture: {other:?}"));
                None
            }
        };
        state.acquire_us.store(
            started.elapsed().as_micros().min(u128::from(u32::MAX)) as u32,
            Ordering::Relaxed,
        );
        match target {
            Some(target) => {
                let view = target
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder =
                    device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("front"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                    pass.set_pipeline(&pipeline);
                    if let Some((_, group)) = &bound {
                        pass.set_bind_group(0, group, &[]);
                    }
                    pass.draw(0..3, 0..1);
                }
                {
                    let _held = turn.hold();
                    queue.submit([encoder.finish()]);
                }
                queue.present(target);
                state.slot.lock().expect("present slot").error = None;
            }
            // A covered window's surface has no texture, and neither has
            // one whose window is still opening. After a rest the same
            // front is tried again, unless a newer one has come: nothing
            // else would show the frame once the surface has a texture.
            None => {
                std::thread::sleep(NO_TEXTURE_REST);
                let mut slot = state.slot.lock().expect("present slot");
                if slot.next.is_none() && !slot.stop {
                    slot.next = Some(front);
                }
            }
        }
        {
            let slot = state.slot.lock().expect("present slot");
            if slot.next.is_none() {
                state.busy.store(false, Ordering::Release);
            }
        }
        presented();
    }
}
