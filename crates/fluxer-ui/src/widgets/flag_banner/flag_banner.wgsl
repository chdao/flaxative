// A flag banner waving in the wind (flag banners, #1528), drawn live from the still banner
// (`compose.rs`: the tint across the row, the leaned and muted flag in its right part).
// Constants in braces are filled in from `wave.rs`, the one source of the wave's numbers,
// which mirrors this file's formulas for its tests.
//
// iced sets the render pass viewport to the primitive's bounds, so the quad covers clip space
// and `uv` runs from (0, 0) at the row's top left to (1, 1) at its bottom right. Only the
// flag's part moves (`part`, 0 on the tint, 1 past the slanted edge's ramp): each point is
// moved along the flag's leaned stripes (`wave.stripe`) by a wind that grows from the edge to
// the row's end, two travelling sine components; the light follows the slope, and a sheen
// travels along the slant once per loop. At `ramp` 0 nothing moves and nothing is lit: the
// still exactly.

struct Wave {
    // Seconds into the loop, 0 to {PERIOD}.
    time: f32,
    // How far the wave has grown since the hover began (0 to 1).
    ramp: f32,
    // The row's opacity.
    opacity: f32,
    // The flag's slanted edge: x = edge + slant · (y − ½), and its ramp's width.
    edge: f32,
    slant: f32,
    soft: f32,
    // The direction the stripes run, in uv per unit of the height.
    stripe: vec2<f32>,
};

@group(0) @binding(0) var flag: texture_2d<f32>;
@group(0) @binding(1) var flag_sampler: sampler;
@group(1) @binding(0) var<uniform> wave: Wave;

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

fn phase1(u: f32, t: f32) -> f32 {
    return TAU * ({K1} * u - {C1} * t / {PERIOD});
}

fn phase2(u: f32, t: f32) -> f32 {
    return TAU * ({K2} * u - {C2} * t / {PERIOD}) + {PHI2};
}

fn growth(u: f32) -> f32 {
    return pow(max(u, 0.0), {GROWTH});
}

// The wind at `u` across the flag's part (0 at its edge, 1 at the row's end), from −1 to 1
// (`wave::shape`).
fn shape(u: f32, t: f32) -> f32 {
    return growth(u) * (sin(phase1(u, t)) + {A2} * sin(phase2(u, t))) / (1.0 + {A2});
}

// d(shape)/du (`wave::slope`).
fn slope(u: f32, t: f32) -> f32 {
    let waves = (sin(phase1(u, t)) + {A2} * sin(phase2(u, t))) / (1.0 + {A2});
    let turns = (TAU * {K1} * cos(phase1(u, t)) + {A2} * TAU * {K2} * cos(phase2(u, t))) / (1.0 + {A2});
    let grow = {GROWTH} * pow(max(u, 1e-4), {GROWTH} - 1.0);
    return grow * waves + growth(u) * turns;
}

// The sheen at `u`: a soft band whose middle travels across the part once per loop
// (`wave::sheen`).
fn sheen(u: f32, t: f32) -> f32 {
    let middle = t / {PERIOD} * (1.0 + 2.0 * {SHEEN_WIDTH}) - {SHEEN_WIDTH};
    let d = (u - middle) / {SHEEN_WIDTH};
    return exp(-d * d);
}

fn shaded(uv: vec2<f32>) -> vec4<f32> {
    let edge = wave.edge + wave.slant * (uv.y - 0.5);
    let part = smoothstep(edge - wave.soft, edge + wave.soft, uv.x);
    let u = clamp((uv.x - edge) / max(1.0 - edge, 1e-3), 0.0, 1.0);
    let lift = {AMPLITUDE} * wave.ramp * part * shape(u, wave.time);
    let at = clamp(uv - wave.stripe * lift, vec2<f32>(0.0), vec2<f32>(1.0));
    let texel = textureSample(flag, flag_sampler, at);
    let lit = {SHADE} * clamp({AMPLITUDE} * slope(u, wave.time) * {SLOPE_GAIN}, -1.0, 1.0);
    let light = 1.0 + wave.ramp * part * (lit + {SHEEN} * sheen(u, wave.time));
    let rgb = clamp(texel.rgb * light, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(rgb, texel.a * wave.opacity);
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
