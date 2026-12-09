// A built-in name banner moving on the hovered row (preset banners spec §5.3, §6.4), drawn
// live from the still the row already has (`raster.rs`, painted by `paint.rs`). Constants in
// braces are filled in from `motion.rs`, the one source of the motion's numbers, which mirrors
// this file's formulas for its tests.
//
// iced sets the render pass viewport to the primitive's bounds, so the quad covers clip space
// and `uv` runs from (0, 0) at the art's top left to (1, 1) at its bottom right. Three kinds,
// each multiplied by `ramp`, so that at ramp 0 the still is drawn exactly:
// - sheen (1): a soft light band, at most {SHEEN} brighter, crosses the row once per loop,
//   leaning by `p.x`;
// - flow (2): the art is sampled through a two-wave displacement along `p.xy` (a unit vector,
//   in row heights), at most {FLOW_AMPLITUDE} of the height, nothing moving left of
//   {FLOW_STILL} of the width (under the name); `p.z` is the recipe's phase;
// - twinkle (3): a texel brighter than the mean of four taps around it pulses by up to
//   {TWINKLE}, each cell of a {TWINKLE_COLUMNS} x {TWINKLE_ROWS} grid on its own phase from an
//   integer hash of the cell and the recipe's seed `p.x`.
// Every kind loops in {PERIOD} seconds.

struct Motion {
    // Seconds into the loop, 0 to {PERIOD}.
    time: f32,
    // How far the motion has grown since the hover began (0 to 1).
    ramp: f32,
    // The row's opacity.
    opacity: f32,
    // 0 none, 1 sheen, 2 flow, 3 twinkle.
    kind: f32,
    // The recipe's parameters for its kind.
    p: vec4<f32>,
};

@group(0) @binding(0) var art: texture_2d<f32>;
@group(0) @binding(1) var art_sampler: sampler;
@group(1) @binding(0) var<uniform> motion: Motion;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// A triangle strip of four vertices: (0, 0), (1, 0), (0, 1), (1, 1), top left first.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    var out: VertexOut;
    out.position = vec4<f32>(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
    out.uv = corner;
    return out;
}

const TAU: f32 = 6.283185307179586;

// Sampled at level 0 (the texture has one), so that no sample depends on uniform control
// flow.
fn texel(at: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(art, art_sampler, clamp(at, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0);
}

// The light band at `uv`, `t` seconds into the loop, 0 to 1 (`motion::sheen_band`): its middle
// travels from wholly before the row to wholly past it, so the loop's ends show none.
fn sheen_band(uv: vec2<f32>, t: f32, lean: f32) -> f32 {
    let reach = {SHEEN_HALF} + 0.5 * abs(lean) + {SHEEN_MARGIN};
    let middle = -reach + (1.0 + 2.0 * reach) * t / {PERIOD};
    let d = (uv.x - middle) + (uv.y - 0.5) * lean;
    let k = 1.0 - clamp(abs(d) / {SHEEN_HALF}, 0.0, 1.0);
    return k * k * (3.0 - 2.0 * k);
}

// The two travelling waves at `uv`, from -1 to 1 (`motion::flow_wave`).
fn flow_wave(uv: vec2<f32>, t: f32, phase: f32) -> f32 {
    let a = sin(TAU * ({FLOW_K1} * uv.x - {FLOW_C1} * t / {PERIOD}) + phase);
    let b = sin(TAU * ({FLOW_K2} * uv.x + {FLOW_KV} * uv.y - {FLOW_C2} * t / {PERIOD}) + 2.0 * phase + {FLOW_PHI});
    return (a + {FLOW_A2} * b) / (1.0 + {FLOW_A2});
}

// The integer hash of `paint::hash`.
fn hash(seed: u32, index: u32, lane: u32) -> u32 {
    let golden = 0x9e3779b1u;
    var h = seed * golden + index;
    h = (h << 13u) | (h >> 19u);
    h = h + lane * 0x00010001u;
    for (var i = 0; i < 3; i = i + 1) {
        h = h ^ (h >> 16u);
        h = h * golden;
        h = h ^ (h >> 13u);
    }
    return h;
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// The factor of a texel of `excess` luma over its surroundings in the cell of `uv`
// (`motion::twinkle_factor`).
fn twinkle_factor(uv: vec2<f32>, excess: f32, t: f32, ramp: f32, seed: f32) -> f32 {
    let star = smoothstep({TWINKLE_THRESHOLD}, 2.0 * {TWINKLE_THRESHOLD}, excess);
    let grid = vec2<f32>({TWINKLE_COLUMNS}, {TWINKLE_ROWS});
    let cell = vec2<u32>(clamp(floor(uv * grid), vec2<f32>(0.0), grid - vec2<f32>(1.0)));
    let h = hash(u32(max(seed, 0.0)), cell.y * u32({TWINKLE_COLUMNS}) + cell.x, 0u);
    let phase = f32(h >> 8u) / 16777216.0 * TAU;
    let cycles = 1.0 + f32((h >> 4u) & 1u);
    return 1.0 + {TWINKLE} * ramp * star * sin(TAU * cycles * t / {PERIOD} + phase);
}

fn shaded(uv: vec2<f32>) -> vec4<f32> {
    let kind = i32(round(motion.kind));
    let ramp = clamp(motion.ramp, 0.0, 1.0);
    let t = motion.time;
    let size = vec2<f32>(textureDimensions(art));
    // Flow: where the art is sampled.
    var at = uv;
    if kind == 2 {
        let aspect = max(size.x / max(size.y, 1.0), 1e-3);
        let m = {FLOW_AMPLITUDE} * ramp * smoothstep({FLOW_STILL}, {FLOW_FULL}, uv.x)
            * flow_wave(uv, t, motion.p.z);
        at = uv + vec2<f32>(motion.p.x * m / aspect, motion.p.y * m);
    }
    let colour = texel(at);
    var light = 1.0;
    if kind == 1 {
        light = 1.0 + {SHEEN} * ramp * sheen_band(uv, t, motion.p.x);
    } else if kind == 3 {
        let r = {TWINKLE_TAP} / max(size, vec2<f32>(1.0));
        let mean = (texel(uv + vec2<f32>(r.x, 0.0)) + texel(uv - vec2<f32>(r.x, 0.0))
            + texel(uv + vec2<f32>(0.0, r.y)) + texel(uv - vec2<f32>(0.0, r.y))) * 0.25;
        let excess = luma(colour.rgb) - luma(mean.rgb);
        light = twinkle_factor(uv, excess, t, ramp, motion.p.x);
    }
    let rgb = clamp(colour.rgb * light, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(rgb, colour.a * motion.opacity);
}

// A target whose format stores colours as they are (iced with `web-colors`, the client's
// build): the texture's sRGB values are written as they are.
@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    return shaded(in.uv);
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

// An sRGB target: the hardware encodes, so the shader hands it linear values.
@fragment
fn fs_main_srgb(in: VertexOut) -> @location(0) vec4<f32> {
    let colour = shaded(in.uv);
    return vec4<f32>(to_linear(colour.rgb), colour.a);
}
