//! A built-in banner moving on the hovered row (preset banners spec §5.3, §6.4): the motion's
//! numbers, their mirror in Rust (for tests), and the wgpu pipeline that draws a moving preset
//! live (`preset_banner.wgsl`).
//!
//! Per frame and per moving preset (normally one: the hovered row, or the picker's two samples)
//! the CPU writes one 32-byte uniform ([`uniform_bytes`]: the loop's time, the ramp, the
//! opacity, the recipe's [`MotionKind`] and four parameters of it, [`params`]) and the GPU
//! draws one quad, textured with the still the row already has, uploaded once when it starts to
//! move ([`PresetPipeline`] keeps at most [`MAX_GPU_TEXTURES`], least recently drawn dropped
//! first). No pixels are made per frame on the CPU, and no frames are kept. **No server value
//! reaches the GPU:** the uniform is built from the client's own catalogue; the server chose
//! only which entry.
//!
//! The three kinds, each multiplied by the ramp ([`ramp`], 0 to 1 over [`RAMP`]), so that the
//! motion grows from the still with no jump, and each looping in [`PERIOD`]:
//! - **Sheen** ([`sheen_band`]): a soft band at most [`SHEEN`] brighter, [`SHEEN_HALF`] twice
//!   wide, leaning like the painter's satin, crosses the row once per loop.
//! - **Flow** ([`flow_offset`]): the art is sampled through two travelling sines along the
//!   recipe's direction, at most [`FLOW_AMPLITUDE`] of the height, scaled by
//!   `smoothstep(FLOW_STILL, FLOW_FULL, u)`, so nothing moves under the name.
//! - **Twinkle** ([`twinkle_factor`]): a texel whose luma exceeds the mean of four taps
//!   [`TWINKLE_TAP`] texels around it by [`TWINKLE_THRESHOLD`] pulses by up to ±[`TWINKLE`],
//!   each cell of a [`TWINKLE_COLUMNS`] × [`TWINKLE_ROWS`] grid on its own phase.
//!
//! It shares the flags' availability answer (`flag_banner::wave::available`: the wgpu
//! renderer drew last, the wave's objects did not fail, `FLUXER_NO_FLAG_WAVE` is not set) and
//! adds its own failure ([`broken`]): an error making this pipeline or a texture draws every
//! preset still from then on ([`available`]).

use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced::advanced::image::Id;
use iced::widget::image::Handle;
use iced::widget::shader::{self, Viewport};
use iced::{Rectangle, mouse, wgpu};

use super::catalogue::{MotionKind, Recipe};
use crate::widgets::flag_banner::wave;

/// The loop, in seconds (flags loop in 4 s; these are calmer).
pub const PERIOD: f32 = 6.0;
/// How long the motion takes to grow in from the still, in seconds.
pub const RAMP: f32 = 0.6;
/// The sheen's most: +8 % (spec §5.3).
pub const SHEEN: f32 = 0.08;
/// Half the sheen band's width, as a part of the row's width (the band is 20 % wide).
pub const SHEEN_HALF: f32 = 0.10;
/// How far past the row the sheen band starts and ends its crossing, beyond its half width
/// and lean, so that rounding never leaves a trace of it at the loop's ends.
pub const SHEEN_MARGIN: f32 = 0.01;
/// How far the sheen band leans: the painter's satin's lean.
pub const SHEEN_LEAN: f32 = 0.18;
/// The flow's largest displacement, as a part of the row's height.
pub const FLOW_AMPLITUDE: f32 = 0.03;
/// Where the flow starts to move (nothing left of it: under the name) and where it moves
/// fully, as parts of the row's width.
pub const FLOW_STILL: f32 = 0.25;
pub const FLOW_FULL: f32 = 0.45;
/// The flow's waves: across the width, their cycles per [`PERIOD`] (whole, so the loop closes),
/// the second's weight, its slope down the height and its phase.
pub const FLOW_K1: f32 = 1.3;
pub const FLOW_C1: f32 = 1.0;
pub const FLOW_K2: f32 = 2.7;
pub const FLOW_C2: f32 = 2.0;
pub const FLOW_KV: f32 = 0.6;
pub const FLOW_A2: f32 = 0.45;
pub const FLOW_PHI: f32 = 1.1;
/// The twinkle's most: ±35 %.
pub const TWINKLE: f32 = 0.35;
/// How much brighter than its surroundings a texel must be to pulse at all (fully at twice).
pub const TWINKLE_THRESHOLD: f32 = 0.08;
/// How far the four taps lie from the texel, in texels.
pub const TWINKLE_TAP: f32 = 4.0;
/// The grid of the twinkle's phases.
pub const TWINKLE_COLUMNS: f32 = 24.0;
pub const TWINKLE_ROWS: f32 = 6.0;
/// The most preset textures the pipeline keeps on the GPU.
pub const MAX_GPU_TEXTURES: usize = 4;
/// The uniform's size: eight `f32`.
pub const UNIFORM_BYTES: u64 = 32;

const TAU: f32 = std::f32::consts::TAU;

// Whether this pipeline's GPU objects failed, and how many preset textures it uploaded, on
// this thread (iced draws and renders a window on one thread; a test thread has its own).
thread_local! {
    static BROKEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static UPLOADS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Whether a preset can move here: the flags' answer (`wave::available`: the last renderer to
/// draw a banner draws primitives, the wave's objects have not failed, `FLUXER_NO_FLAG_WAVE` is
/// not set) and this pipeline has not failed. Otherwise every preset is drawn still and the
/// animation clock is not run for one (`media::preset_moving`).
#[must_use]
pub fn available() -> bool {
    wave::available() && !broken()
}

/// Whether the presets' GPU objects failed on this thread.
#[must_use]
pub fn broken() -> bool {
    BROKEN.with(std::cell::Cell::get)
}

/// Marks preset motion failed (or not, for tests): every preset is drawn still from now on.
#[doc(hidden)]
pub fn set_broken(broken: bool) {
    BROKEN.with(|cell| cell.set(broken));
}

/// How many preset textures this thread uploaded to the GPU (tests: one per preset, none per
/// frame).
#[must_use]
pub fn uploads() -> u64 {
    UPLOADS.with(std::cell::Cell::get)
}

/// Whether `recipe` moves at all (six presets never do).
#[must_use]
pub fn moves(recipe: &Recipe) -> bool {
    recipe.motion != MotionKind::None
}

/// The shader's number of a kind.
#[must_use]
pub fn kind_number(kind: MotionKind) -> f32 {
    match kind {
        MotionKind::None => 0.0,
        MotionKind::Sheen => 1.0,
        MotionKind::Flow => 2.0,
        MotionKind::Twinkle => 3.0,
    }
}

/// The direction a flow recipe drifts along, a unit vector in row heights: curtains sway
/// sideways, water and contour lines bob, the ember's glow rises.
fn flow_direction(code: &str) -> [f32; 2] {
    match code {
        "borealis" => [1.0, 0.0],
        "ember" => [0.447_213_6, -0.894_427_2],
        _ => [0.0, 1.0],
    }
}

/// A recipe's seed for its phases: its code hashed (the client's own catalogue's text, never a
/// server value), below 2^16 so that the shader's `f32` holds it exactly.
fn recipe_seed(recipe: &Recipe) -> u32 {
    recipe.code.bytes().fold(0x811c_9dc5_u32, |h, byte| {
        (h ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    }) & 0xffff
}

/// The four parameters of `recipe`'s kind: sheen `[lean, 0, 0, 0]`; flow `[direction x,
/// direction y, phase, 0]`; twinkle `[seed, 0, 0, 0]`; none, zeros.
#[must_use]
pub fn params(recipe: &Recipe) -> [f32; 4] {
    let seed = recipe_seed(recipe);
    match recipe.motion {
        MotionKind::None => [0.0; 4],
        MotionKind::Sheen => [SHEEN_LEAN, 0.0, 0.0, 0.0],
        MotionKind::Flow => {
            let [x, y] = flow_direction(recipe.code);
            #[expect(clippy::cast_precision_loss, reason = "below 2^16")]
            let phase = (seed % 628) as f32 / 100.0;
            [x, y, phase, 0.0]
        }
        #[expect(clippy::cast_precision_loss, reason = "below 2^16")]
        MotionKind::Twinkle => [seed as f32, 0.0, 0.0, 0.0],
    }
}

/// How far the motion has grown `since` seconds after it began: 0 to 1, eased.
#[must_use]
pub fn ramp(since: f32) -> f32 {
    if !since.is_finite() {
        return 0.0;
    }
    let u = (since / RAMP).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// The uniform of one frame of `recipe` moving for `since` seconds at `opacity`: the loop's
/// time, the ramp, the opacity, the kind and its parameters (the shader's `Motion`).
#[must_use]
pub fn uniform(since: f32, opacity: f32, recipe: &Recipe) -> [f32; 8] {
    let since = if since.is_finite() {
        since.max(0.0)
    } else {
        0.0
    };
    let opacity = if opacity.is_finite() {
        opacity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let [p0, p1, p2, p3] = params(recipe);
    [
        since % PERIOD,
        ramp(since),
        opacity,
        kind_number(recipe.motion),
        p0,
        p1,
        p2,
        p3,
    ]
}

/// The bytes of a [`uniform`] as the GPU takes them.
#[must_use]
pub fn uniform_bytes(values: [f32; 8]) -> [u8; UNIFORM_BYTES as usize] {
    let mut bytes = [0u8; UNIFORM_BYTES as usize];
    for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        *chunk = value.to_ne_bytes();
    }
    bytes
}

/// The shader's source with the motion's numbers filled in.
#[must_use]
pub fn shader_source() -> String {
    let number = |value: f32| format!("{value:?}");
    [
        ("{PERIOD}", PERIOD),
        ("{SHEEN}", SHEEN),
        ("{SHEEN_HALF}", SHEEN_HALF),
        ("{SHEEN_MARGIN}", SHEEN_MARGIN),
        ("{FLOW_AMPLITUDE}", FLOW_AMPLITUDE),
        ("{FLOW_STILL}", FLOW_STILL),
        ("{FLOW_FULL}", FLOW_FULL),
        ("{FLOW_K1}", FLOW_K1),
        ("{FLOW_C1}", FLOW_C1),
        ("{FLOW_K2}", FLOW_K2),
        ("{FLOW_C2}", FLOW_C2),
        ("{FLOW_KV}", FLOW_KV),
        ("{FLOW_A2}", FLOW_A2),
        ("{FLOW_PHI}", FLOW_PHI),
        ("{TWINKLE}", TWINKLE),
        ("{TWINKLE_THRESHOLD}", TWINKLE_THRESHOLD),
        ("{TWINKLE_TAP}", TWINKLE_TAP),
        ("{TWINKLE_COLUMNS}", TWINKLE_COLUMNS),
        ("{TWINKLE_ROWS}", TWINKLE_ROWS),
    ]
    .iter()
    .fold(
        include_str!("preset_banner.wgsl").to_owned(),
        |source, (name, value)| source.replace(name, &number(*value)),
    )
}

// The mirror of the shader's formulas.

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The sheen band at `(u, v)`, `t` seconds into the loop, leaning by `lean`: 0 to 1, its middle
/// travelling from wholly before the row to wholly past it (the shader's `sheen_band`).
#[must_use]
pub fn sheen_band(u: f32, v: f32, t: f32, lean: f32) -> f32 {
    let reach = SHEEN_HALF + 0.5 * lean.abs() + SHEEN_MARGIN;
    let middle = -reach + (1.0 + 2.0 * reach) * t / PERIOD;
    let d = (u - middle) + (v - 0.5) * lean;
    let k = 1.0 - (d.abs() / SHEEN_HALF).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// The sheen's factor on the light at `(u, v)` (at most `1 + SHEEN`).
#[must_use]
pub fn sheen_factor(u: f32, v: f32, t: f32, ramp: f32, lean: f32) -> f32 {
    1.0 + SHEEN * ramp.clamp(0.0, 1.0) * sheen_band(u, v, t, lean)
}

/// The flow's two travelling waves at `(u, v)`, from -1 to 1 (the shader's `flow_wave`).
#[must_use]
pub fn flow_wave(u: f32, v: f32, t: f32, phase: f32) -> f32 {
    let a = (TAU * (FLOW_K1 * u - FLOW_C1 * t / PERIOD) + phase).sin();
    let b =
        (TAU * (FLOW_K2 * u + FLOW_KV * v - FLOW_C2 * t / PERIOD) + 2.0 * phase + FLOW_PHI).sin();
    (a + FLOW_A2 * b) / (1.0 + FLOW_A2)
}

/// Where the flow samples the art for `(u, v)`, as an offset in uv, on art `aspect` times as
/// wide as high, drifting along `direction` (a unit vector in row heights) at `phase`.
#[must_use]
pub fn flow_offset(
    u: f32,
    v: f32,
    t: f32,
    ramp: f32,
    direction: [f32; 2],
    phase: f32,
    aspect: f32,
) -> [f32; 2] {
    let aspect = aspect.max(1e-3);
    let m = FLOW_AMPLITUDE
        * ramp.clamp(0.0, 1.0)
        * smoothstep(FLOW_STILL, FLOW_FULL, u)
        * flow_wave(u, v, t, phase);
    [direction[0] * m / aspect, direction[1] * m]
}

/// The twinkle's factor on a texel at `(u, v)` whose luma exceeds its surroundings' by
/// `excess` (the shader's `twinkle_factor`): 1 for a texel no brighter than its surroundings,
/// within `1 ± TWINKLE` for a star.
#[must_use]
pub fn twinkle_factor(u: f32, v: f32, excess: f32, t: f32, ramp: f32, seed: f32) -> f32 {
    let star = smoothstep(TWINKLE_THRESHOLD, 2.0 * TWINKLE_THRESHOLD, excess);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to the grid"
    )]
    let (column, row) = (
        (u * TWINKLE_COLUMNS)
            .floor()
            .clamp(0.0, TWINKLE_COLUMNS - 1.0) as u32,
        (v * TWINKLE_ROWS).floor().clamp(0.0, TWINKLE_ROWS - 1.0) as u32,
    );
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a seed below 2^16"
    )]
    let seed = seed.max(0.0) as u32;
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let h = super::paint::hash(seed, row * TWINKLE_COLUMNS as u32 + column, 0);
    #[expect(clippy::cast_precision_loss, reason = "24 bits")]
    let phase = (h >> 8) as f32 / 16_777_216.0 * TAU;
    #[expect(clippy::cast_precision_loss, reason = "0 or 1")]
    let cycles = 1.0 + ((h >> 4) & 1) as f32;
    1.0 + TWINKLE * ramp.clamp(0.0, 1.0) * star * (TAU * cycles * t / PERIOD + phase).sin()
}

fn luma(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The shader's `shaded` for one frame's `uniform` at `uv`, over art of `size` texels sampled by
/// `sample` (clamped to the art): the colour drawn there, straight alpha.
#[must_use]
pub fn shade(
    uniform: [f32; 8],
    sample: impl Fn([f32; 2]) -> [f32; 4],
    size: [f32; 2],
    uv: [f32; 2],
) -> [f32; 4] {
    let [time, ramp, opacity, kind, p0, p1, p2, _] = uniform;
    let ramp = ramp.clamp(0.0, 1.0);
    let texel = |at: [f32; 2]| sample([at[0].clamp(0.0, 1.0), at[1].clamp(0.0, 1.0)]);
    let kind = kind.round();
    let mut at = uv;
    if kind == 2.0 {
        let aspect = size[0] / size[1].max(1.0);
        let offset = flow_offset(uv[0], uv[1], time, ramp, [p0, p1], p2, aspect);
        at = [uv[0] + offset[0], uv[1] + offset[1]];
    }
    let colour = texel(at);
    let light = if kind == 1.0 {
        sheen_factor(uv[0], uv[1], time, ramp, p0)
    } else if kind == 3.0 {
        let r = [
            TWINKLE_TAP / size[0].max(1.0),
            TWINKLE_TAP / size[1].max(1.0),
        ];
        let taps = [
            texel([uv[0] + r[0], uv[1]]),
            texel([uv[0] - r[0], uv[1]]),
            texel([uv[0], uv[1] + r[1]]),
            texel([uv[0], uv[1] - r[1]]),
        ];
        let mean = taps.iter().map(|&tap| luma(tap)).sum::<f32>() * 0.25;
        twinkle_factor(uv[0], uv[1], luma(colour) - mean, time, ramp, p0)
    } else {
        1.0
    };
    [
        (colour[0] * light).clamp(0.0, 1.0),
        (colour[1] * light).clamp(0.0, 1.0),
        (colour[2] * light).clamp(0.0, 1.0),
        colour[3] * opacity,
    ]
}

/// The shader program of one moving preset: its still texture and this frame's uniform.
pub(super) struct Program {
    pub handle: Handle,
    pub uniform: [f32; 8],
}

impl<M> shader::Program<M> for Program {
    type State = ();
    type Primitive = PresetPrimitive;

    fn draw(&self, _state: &(), _cursor: mouse::Cursor, _bounds: Rectangle) -> PresetPrimitive {
        PresetPrimitive {
            handle: self.handle.clone(),
            uniform: self.uniform,
            slot: AtomicUsize::new(NO_SLOT),
        }
    }
}

const NO_SLOT: usize = usize::MAX;

/// One moving preset of one frame.
pub struct PresetPrimitive {
    handle: Handle,
    uniform: [f32; 8],
    /// The uniform slot `prepare` wrote, for `draw`.
    slot: AtomicUsize,
}

impl fmt::Debug for PresetPrimitive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // No code: the uniform holds the kind and its parameters only.
        f.debug_struct("PresetPrimitive")
            .field("uniform", &self.uniform)
            .finish_non_exhaustive()
    }
}

/// A preset's texture on the GPU.
struct Texture {
    bind_group: wgpu::BindGroup,
    /// The frame it was last drawn in.
    used: u64,
    _texture: wgpu::Texture,
}

/// A uniform slot.
struct Slot {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

/// Shared by every preset primitive of a renderer: the pipeline, the textures by image id and
/// the per-draw uniforms.
pub struct PresetPipeline {
    pipeline: wgpu::RenderPipeline,
    texture_layout: wgpu::BindGroupLayout,
    uniform_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    textures: std::collections::HashMap<Id, Texture>,
    slots: Vec<Slot>,
    next_slot: usize,
    frame: u64,
    /// Textures uploaded since the pipeline was made.
    pub uploads: u64,
    /// Making the pipeline or a texture failed: nothing more is drawn with it (the layers draw
    /// the still from the next frame, [`available`]).
    broken: bool,
}

impl shader::Pipeline for PresetPipeline {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        // An invalid pipeline is kept but never used: drawing with it would raise the error
        // again, outside any scope.
        let (mut pipeline, error) = wave::scoped(device, || Self::make(device, queue, format));
        if error.is_some() {
            set_broken(true);
            pipeline.broken = true;
        }
        pipeline
    }

    fn trim(&mut self) {
        // End of a frame: the slots are free again; textures beyond the bound go, the least
        // recently drawn first.
        self.next_slot = 0;
        self.frame += 1;
        while self.textures.len() > MAX_GPU_TEXTURES {
            let Some(oldest) = self
                .textures
                .iter()
                .min_by_key(|(_, texture)| texture.used)
                .map(|(id, _)| *id)
            else {
                break;
            };
            self.textures.remove(&oldest);
        }
    }
}

impl PresetPipeline {
    fn make(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fluxer preset banner"),
            source: wgpu::ShaderSource::Wgsl(shader_source().into()),
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxer preset banner texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxer preset banner motion"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(UNIFORM_BYTES),
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fluxer preset banner"),
            bind_group_layouts: &[&texture_layout, &uniform_layout],
            push_constant_ranges: &[],
        });
        // Straight alpha over what is drawn, as iced's image pipeline blends.
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fluxer preset banner"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..wgpu::PrimitiveState::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(if format.is_srgb() {
                    "fs_main_srgb"
                } else {
                    "fs_main"
                }),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fluxer preset banner"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        PresetPipeline {
            pipeline,
            texture_layout,
            uniform_layout,
            sampler,
            textures: std::collections::HashMap::new(),
            slots: Vec::new(),
            next_slot: 0,
            frame: 0,
            uploads: 0,
            broken: false,
        }
    }

    /// Uploads `handle`'s pixels once (`None` for a handle without pixels, or once broken).
    fn texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        handle: &Handle,
    ) -> Option<&mut Texture> {
        let Handle::Rgba {
            id,
            width,
            height,
            pixels,
        } = handle
        else {
            return None;
        };
        if self.broken {
            return None;
        }
        if !self.textures.contains_key(id) {
            let size = wgpu::Extent3d {
                width: *width,
                height: *height,
                depth_or_array_layers: 1,
            };
            let made = wave::scoped(device, || {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("fluxer preset banner"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    pixels,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * 4),
                        rows_per_image: Some(*height),
                    },
                    size,
                );
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("fluxer preset banner texture"),
                    layout: &self.texture_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                });
                (texture, bind_group)
            });
            let ((texture, bind_group), error) = made;
            if error.is_some() {
                self.broken = true;
                set_broken(true);
                return None;
            }
            self.uploads += 1;
            UPLOADS.with(|uploads| uploads.set(uploads.get() + 1));
            self.textures.insert(
                *id,
                Texture {
                    bind_group,
                    used: self.frame,
                    _texture: texture,
                },
            );
        }
        self.textures.get_mut(id)
    }

    fn slot(&mut self, device: &wgpu::Device) -> usize {
        let index = self.next_slot;
        self.next_slot += 1;
        if index == self.slots.len() {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("fluxer preset banner motion"),
                size: UNIFORM_BYTES,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("fluxer preset banner motion"),
                layout: &self.uniform_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            self.slots.push(Slot { buffer, bind_group });
        }
        index
    }
}

impl shader::Primitive for PresetPrimitive {
    type Pipeline = PresetPipeline;

    fn prepare(
        &self,
        pipeline: &mut PresetPipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _bounds: &Rectangle,
        _viewport: &Viewport,
    ) {
        let frame = pipeline.frame;
        let Some(texture) = pipeline.texture(device, queue, &self.handle) else {
            return;
        };
        texture.used = frame;
        let index = pipeline.slot(device);
        // The only bytes sent per frame: 32.
        queue.write_buffer(
            &pipeline.slots[index].buffer,
            0,
            &uniform_bytes(self.uniform),
        );
        self.slot.store(index, Ordering::Release);
    }

    fn draw(&self, pipeline: &PresetPipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        if pipeline.broken {
            return false;
        }
        let index = self.slot.load(Ordering::Acquire);
        let (Some(slot), Some(texture)) = (
            pipeline.slots.get(index),
            pipeline.textures.get(&self.handle.id()),
        ) else {
            return true;
        };
        render_pass.set_pipeline(&pipeline.pipeline);
        render_pass.set_bind_group(0, &texture.bind_group, &[]);
        render_pass.set_bind_group(1, &slot.bind_group, &[]);
        render_pass.draw(0..4, 0..1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::preset_banner::catalogue;

    /// A smooth, varied test picture: a colour per uv, and a bright dot (a star) at every
    /// 0.1 of the width.
    fn picture(at: [f32; 2]) -> [f32; 4] {
        let star = if ((at[0] * 10.0).fract() - 0.5).abs() < 0.01 && (at[1] - 0.5).abs() < 0.05 {
            0.6
        } else {
            0.0
        };
        [
            (0.2 + 0.5 * at[0] + star).min(1.0),
            (0.3 + 0.3 * at[1] + star).min(1.0),
            (0.4 + 0.2 * (at[0] * 7.0).sin().abs() + star).min(1.0),
            1.0,
        ]
    }

    const SIZE: [f32; 2] = [464.0, 80.0];

    fn grid() -> impl Iterator<Item = [f32; 2]> {
        (0..=46).flat_map(|i| (0..=8).map(move |j| [i as f32 / 46.0, j as f32 / 8.0]))
    }

    /// The shader parses and validates (naga, no GPU), its numbers filled in: on every
    /// platform, Windows included (Review Focus 5).
    #[test]
    fn the_shader_validates() {
        use wgpu::naga;
        let source = shader_source();
        assert!(
            !source.contains("{PERIOD}") && !source.contains("{TWINKLE"),
            "filled in"
        );
        let module = naga::front::wgsl::parse_str(&source).expect("WGSL parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("WGSL validates");
        for entry in ["vs_main", "fs_main", "fs_main_srgb"] {
            assert!(
                module.entry_points.iter().any(|point| point.name == entry),
                "{entry}"
            );
        }
        // The uniform is the 32 bytes the pipeline binds.
        let motion = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("Motion"))
            .map(|(_, ty)| ty.inner.size(module.to_ctx()))
            .expect("the Motion struct");
        assert_eq!(u64::from(motion), UNIFORM_BYTES);
    }

    /// At ramp 0 every kind returns the sampled colour unchanged (Review Focus 5): the motion
    /// starts from the still, with no jump.
    #[test]
    fn ramp_zero_is_the_still() {
        assert_eq!(ramp(0.0), 0.0);
        assert_eq!(ramp(RAMP), 1.0);
        assert_eq!(ramp(f32::NAN), 0.0);
        for recipe in catalogue::all() {
            let uniform = uniform(0.0, 1.0, recipe);
            assert_eq!(uniform[1], 0.0);
            for uv in grid() {
                let drawn = shade(uniform, picture, SIZE, uv);
                assert_eq!(drawn, picture(uv), "{} at {uv:?}", recipe.code);
            }
            // At any time of the loop, so long as the ramp is 0.
            for t in [1.3, 2.9, 4.4] {
                let mut uniform = uniform;
                uniform[0] = t;
                for uv in grid() {
                    assert_eq!(shade(uniform, picture, SIZE, uv), picture(uv));
                }
            }
        }
    }

    /// The sheen never lights more than +8 % (Review Focus 3: the name's guarantee holds): over
    /// a loop, at full ramp.
    #[test]
    fn the_sheen_never_exceeds_its_cap() {
        let mut most: f32 = 0.0;
        for step in 0..=240 {
            let t = step as f32 / 240.0 * PERIOD;
            for uv in grid() {
                let factor = sheen_factor(uv[0], uv[1], t, 1.0, SHEEN_LEAN);
                assert!(factor >= 1.0, "{factor}");
                assert!(factor <= 1.0 + SHEEN + 1e-6, "{factor} at {uv:?} {t}");
                most = most.max(factor);
            }
        }
        assert!(most > 1.07, "the band shows: {most}");
        // Over a white picture too, the drawn colour stays white (clamped), never above.
        for recipe in catalogue::all()
            .iter()
            .filter(|r| r.motion == MotionKind::Sheen)
        {
            let uniform = uniform(PERIOD / 2.0, 1.0, recipe);
            for uv in grid() {
                let drawn = shade(uniform, |_| [0.5, 0.5, 0.5, 1.0], SIZE, uv);
                assert!(drawn[0] <= 0.5 * 1.08 + 1e-6, "{drawn:?}");
            }
        }
    }

    /// Nothing moves under the name: the left quarter is sampled where it is.
    #[test]
    fn flow_does_not_move_the_left_quarter() {
        let mut most: f32 = 0.0;
        for step in 0..=120 {
            let t = step as f32 / 120.0 * PERIOD;
            for uv in grid() {
                for direction in [[1.0, 0.0], [0.0, 1.0], [0.447_213_6, -0.894_427_2]] {
                    let offset = flow_offset(uv[0], uv[1], t, 1.0, direction, 1.7, 5.8);
                    if uv[0] <= FLOW_STILL {
                        assert_eq!(offset, [0.0, 0.0], "{uv:?} {t}");
                    }
                    // At most 3 % of the height.
                    let length = (offset[0] * 5.8).hypot(offset[1]);
                    assert!(length <= FLOW_AMPLITUDE + 1e-6, "{length}");
                    most = most.max(length);
                }
            }
        }
        assert!(most > FLOW_AMPLITUDE * 0.8, "it moves: {most}");
        for recipe in catalogue::all()
            .iter()
            .filter(|r| r.motion == MotionKind::Flow)
        {
            let [x, y, _, _] = params(recipe);
            assert!(
                (x.hypot(y) - 1.0).abs() < 1e-5,
                "{}: a unit vector",
                recipe.code
            );
        }
    }

    /// A star pulses within ±35 %; a texel no brighter than its surroundings does not.
    #[test]
    fn twinkle_stays_within_its_range() {
        let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
        for step in 0..=120 {
            let t = step as f32 / 120.0 * PERIOD;
            for uv in grid() {
                assert_eq!(twinkle_factor(uv[0], uv[1], 0.0, t, 1.0, 1234.0), 1.0);
                assert_eq!(twinkle_factor(uv[0], uv[1], -0.3, t, 1.0, 1234.0), 1.0);
                let factor = twinkle_factor(uv[0], uv[1], 0.5, t, 1.0, 1234.0);
                assert!(
                    (1.0 - TWINKLE - 1e-5..=1.0 + TWINKLE + 1e-5).contains(&factor),
                    "{factor}"
                );
                low = low.min(factor);
                high = high.max(factor);
            }
        }
        assert!(low < 0.7 && high > 1.3, "{low} {high}");
        // Cells have their own phases.
        let a = twinkle_factor(0.02, 0.1, 0.5, 1.0, 1.0, 1234.0);
        let b = twinkle_factor(0.98, 0.9, 0.5, 1.0, 1.0, 1234.0);
        assert_ne!(a, b);
    }

    /// Every kind at `time` 0 and at `PERIOD` gives the same picture: the loop has no seam.
    #[test]
    fn the_loop_closes() {
        assert_eq!(FLOW_C1.fract(), 0.0);
        assert_eq!(FLOW_C2.fract(), 0.0);
        for recipe in catalogue::all() {
            let mut start = uniform(10.0, 1.0, recipe);
            start[0] = 0.0;
            let mut end = start;
            end[0] = PERIOD;
            for uv in grid() {
                let (a, b) = (
                    shade(start, picture, SIZE, uv),
                    shade(end, picture, SIZE, uv),
                );
                for channel in 0..4 {
                    assert!(
                        (a[channel] - b[channel]).abs() < 2e-3,
                        "{} at {uv:?}: {a:?} {b:?}",
                        recipe.code
                    );
                }
            }
        }
        assert!((uniform(PERIOD + 0.25, 1.0, &catalogue::all()[0])[0] - 0.25).abs() < 1e-5);
        // The sheen is off the row at both ends of the loop.
        for uv in grid() {
            assert_eq!(sheen_band(uv[0], uv[1], 0.0, SHEEN_LEAN), 0.0);
            assert_eq!(sheen_band(uv[0], uv[1], PERIOD, SHEEN_LEAN), 0.0);
        }
    }

    #[test]
    fn the_uniform_is_the_catalogues() {
        let still = catalogue::get("crimson").expect("crimson");
        assert!(!moves(still));
        assert_eq!(uniform(1.0, 1.0, still)[3], 0.0);
        assert_eq!(params(still), [0.0; 4]);
        let ocean = catalogue::get("ocean").expect("ocean");
        assert_eq!(uniform(1.0, 0.4, ocean)[..4], [1.0, 1.0, 0.4, 2.0]);
        assert_eq!(uniform_bytes(uniform(1.0, 1.0, ocean)).len(), 32);
        // A seed the shader's f32 holds exactly.
        let starfield = catalogue::get("starfield").expect("starfield");
        let seed = params(starfield)[0];
        assert!((0.0..65_536.0).contains(&seed) && seed.fract() == 0.0);
    }
}
