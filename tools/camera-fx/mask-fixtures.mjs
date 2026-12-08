// Writes fixtures/camera_fx/mask/*.json: the original client's shaped selfie mask
// (`writeShapedMask`, fluxer_app/src/features/voice/utils/camera-effects/WebSelfieSegmenter.ts:241-305,
// and `shapeWebCameraEffectMaskAlpha` with its constants, WebCameraEffectMask.ts:3-23, at
// ba98441b4), computed on generated 256 × 256 model outputs. `flaxative-camera-fx`'s
// tests/mask.rs rebuilds the same inputs and checks `MaskState::shape` against the bytes here.
//
// Run from the repository root: node tools/camera-fx/mask-fixtures.mjs
//
// The generators are integer-only (plan Decision 8): every alpha is Math.fround(k / d) of two
// integers, as a Float32Array holds the model's output, so JS and Rust start from the same
// floats. The output is the mask's alpha byte (`Math.round(next * 255)`) after each frame.

import {mkdirSync, writeFileSync} from 'node:fs';

const OUT = 'fixtures/camera_fx/mask';
const SEG_INPUT_EDGE = 256;
const SEG_INPUT_PIXELS = SEG_INPUT_EDGE * SEG_INPUT_EDGE;

// --- copied from WebCameraEffectMask.ts:3-23 -------------------------------------------
const WEB_CAMERA_EFFECT_MASK_VOID_MAX = 0.3;
const WEB_CAMERA_EFFECT_MASK_CORE_MIN = 0.7;
const WEB_CAMERA_EFFECT_MASK_BAND_WIDTH = 0.4;
const WEB_CAMERA_EFFECT_MASK_SPECKLE_NEIGHBOUR_MAX = 0.28;
const WEB_CAMERA_EFFECT_MASK_HOLE_NEIGHBOUR_MIN = 0.72;
const WEB_CAMERA_EFFECT_MASK_CORE_GROW_MIN = 0.45;
const WEB_CAMERA_EFFECT_MASK_TEMPORAL_KEEP_STILL = 0.55;
const WEB_CAMERA_EFFECT_MASK_TEMPORAL_MOTION_LOW = 0.1;
const WEB_CAMERA_EFFECT_MASK_TEMPORAL_MOTION_HIGH = 0.35;

function shapeWebCameraEffectMaskAlpha(value) {
	const normalized = Math.max(
		0,
		Math.min(1, (value - WEB_CAMERA_EFFECT_MASK_VOID_MAX) / WEB_CAMERA_EFFECT_MASK_BAND_WIDTH),
	);
	return normalized * normalized * (3 - 2 * normalized);
}
// --------------------------------------------------------------------------------------

// The segmenter's state and `writeShapedMask`, WebSelfieSegmenter.ts:196-197, 241-305 and
// 342-345 (types removed; `primed` is set after each mask, as `segmentIntoMask` does at :329).
class Segmenter {
	previous = new Float32Array(SEG_INPUT_PIXELS);
	primed = false;

	// --- copied from WebSelfieSegmenter.ts:241-305 -------------------------------------
	writeShapedMask(alphas, maskRGBA) {
		const lastTexel = SEG_INPUT_EDGE - 1;
		for (let y = 0; y < SEG_INPUT_EDGE; y += 1) {
			for (let x = 0; x < SEG_INPUT_EDGE; x += 1) {
				const index = y * SEG_INPUT_EDGE + x;
				const centre = Math.max(0, Math.min(1, alphas[index]));
				let neighbourhoodSum = 0;
				let maxNeighbour = 0;
				for (let offsetY = -1; offsetY <= 1; offsetY += 1) {
					const sampleY = Math.max(0, Math.min(lastTexel, y + offsetY));
					for (let offsetX = -1; offsetX <= 1; offsetX += 1) {
						const sampleX = Math.max(0, Math.min(lastTexel, x + offsetX));
						const sample = Math.max(0, Math.min(1, alphas[sampleY * SEG_INPUT_EDGE + sampleX]));
						neighbourhoodSum += sample;
						if (offsetX !== 0 || offsetY !== 0) {
							maxNeighbour = Math.max(maxNeighbour, sample);
						}
					}
				}
				const neighbourhoodMean = neighbourhoodSum / 9;
				let clean = centre;
				if (
					centre >= WEB_CAMERA_EFFECT_MASK_CORE_MIN &&
					neighbourhoodMean < WEB_CAMERA_EFFECT_MASK_SPECKLE_NEIGHBOUR_MAX
				) {
					clean = 0;
				}
				if (
					centre <= WEB_CAMERA_EFFECT_MASK_VOID_MAX &&
					neighbourhoodMean > WEB_CAMERA_EFFECT_MASK_HOLE_NEIGHBOUR_MIN
				) {
					clean = 1;
				}
				if (centre >= WEB_CAMERA_EFFECT_MASK_CORE_GROW_MIN && maxNeighbour >= WEB_CAMERA_EFFECT_MASK_CORE_MIN) {
					clean = 1;
				}
				const shaped = shapeWebCameraEffectMaskAlpha(clean);
				const previous = this.previous[index];
				const delta = Math.abs(shaped - previous);
				const rawMotion = Math.max(
					0,
					Math.min(
						1,
						(delta - WEB_CAMERA_EFFECT_MASK_TEMPORAL_MOTION_LOW) /
							(WEB_CAMERA_EFFECT_MASK_TEMPORAL_MOTION_HIGH - WEB_CAMERA_EFFECT_MASK_TEMPORAL_MOTION_LOW),
					),
				);
				const motion = rawMotion * rawMotion * (3 - 2 * rawMotion);
				const keep = this.primed ? WEB_CAMERA_EFFECT_MASK_TEMPORAL_KEEP_STILL * (1 - motion) : 0;
				let next = keep * previous + (1 - keep) * shaped;
				if (clean >= WEB_CAMERA_EFFECT_MASK_CORE_MIN) {
					next = 1;
				}
				if (clean <= WEB_CAMERA_EFFECT_MASK_VOID_MAX) {
					next = 0;
				}
				this.previous[index] = next;
				const RGBAIndex = index * 4;
				maskRGBA[RGBAIndex] = 0;
				maskRGBA[RGBAIndex + 1] = 0;
				maskRGBA[RGBAIndex + 2] = 0;
				maskRGBA[RGBAIndex + 3] = Math.round(next * 255);
			}
		}
	}
	// ------------------------------------------------------------------------------------
}

// The generators; tests/mask.rs has the same ones. Each texel is k / d with integers k, d.
function lcg(seed) {
	let state = seed >>> 0;
	// Numerical Recipes' 32-bit LCG; k in -100..=1100, so alphas run from -0.1 to 1.1 and the
	// clamp is exercised.
	return () => {
		state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
		return ((state >>> 8) % 1201) - 100;
	};
}

function discK(input, x, y) {
	const dx = x - input.cx;
	const dy = y - input.cy;
	const d2 = dx * dx + dy * dy;
	const inner = (input.r - input.soft) * (input.r - input.soft);
	const outer = (input.r + input.soft) * (input.r + input.soft);
	if (d2 <= inner) return 1000;
	if (d2 >= outer) return 0;
	return Math.floor((1000 * (outer - d2)) / (outer - inner));
}

function generate(input) {
	const alphas = new Float32Array(SEG_INPUT_PIXELS);
	const set = (x, y, k, d) => {
		alphas[y * SEG_INPUT_EDGE + x] = Math.fround(k / d);
	};
	switch (input.kind) {
		case 'zeros':
			break;
		case 'ones':
			alphas.fill(1);
			break;
		case 'disc':
			for (let y = 0; y < SEG_INPUT_EDGE; y++)
				for (let x = 0; x < SEG_INPUT_EDGE; x++) set(x, y, discK(input, x, y), 1000);
			break;
		case 'disc_with_speckle_and_hole':
			// The disc; outside it single texels of 0.9 (speckles) and pairs of 0.75 side by side
			// (a speckle that core growth keeps); inside it single texels of 0.1 (holes).
			for (let y = 0; y < SEG_INPUT_EDGE; y++)
				for (let x = 0; x < SEG_INPUT_EDGE; x++) {
					let k = discK(input, x, y);
					if (k === 0 && x % 23 === 4 && y % 19 === 6) k = 900;
					else if (k === 0 && (x % 23 === 15 || x % 23 === 16) && y % 19 === 12) k = 750;
					else if (k === 1000 && x % 17 === 8 && y % 13 === 5) k = 100;
					set(x, y, k, 1000);
				}
			break;
		case 'ramp':
			for (let y = 0; y < SEG_INPUT_EDGE; y++)
				for (let x = 0; x < SEG_INPUT_EDGE; x++) set(x, y, input.axis === 'x' ? x : y, 255);
			break;
		case 'lcg': {
			const next = lcg(input.seed);
			for (let y = 0; y < SEG_INPUT_EDGE; y++)
				for (let x = 0; x < SEG_INPUT_EDGE; x++) set(x, y, next(), 1000);
			break;
		}
		case 'blocks': {
			// One LCG value per size × size block, blocks in row order.
			const next = lcg(input.seed);
			const per = Math.ceil(SEG_INPUT_EDGE / input.size);
			const values = Array.from({length: per * per}, () => next());
			for (let y = 0; y < SEG_INPUT_EDGE; y++)
				for (let x = 0; x < SEG_INPUT_EDGE; x++)
					set(x, y, values[Math.floor(y / input.size) * per + Math.floor(x / input.size)], 1000);
			break;
		}
		default:
			throw new Error(`unknown generator ${input.kind}`);
	}
	return alphas;
}

const disc = {kind: 'disc', cx: 128, cy: 150, r: 80, soft: 12};
const cases = [
	{name: 'zeros', frames: [{kind: 'zeros'}]},
	{name: 'ones', frames: [{kind: 'ones'}]},
	{name: 'disc', frames: [disc]},
	{name: 'disc_with_speckle_and_hole', frames: [{...disc, kind: 'disc_with_speckle_and_hole'}]},
	{name: 'ramp_x', frames: [{kind: 'ramp', axis: 'x'}]},
	{name: 'ramp_y', frames: [{kind: 'ramp', axis: 'y'}]},
	{name: 'lcg', frames: [{kind: 'lcg', seed: 7}]},
	{name: 'still', frames: [disc, disc]},
	{name: 'moved', frames: [disc, {...disc, cx: disc.cx + 6}]},
	{name: 'blocks_three_frames', frames: [
		{kind: 'blocks', seed: 3, size: 4},
		{kind: 'blocks', seed: 4, size: 4},
		{kind: 'blocks', seed: 5, size: 4},
	]},
	{name: 'lcg_two_frames', frames: [{kind: 'lcg', seed: 11}, {kind: 'lcg', seed: 12}]},
];

mkdirSync(OUT, {recursive: true});
for (const c of cases) {
	const segmenter = new Segmenter();
	const rgba = new Uint8ClampedArray(SEG_INPUT_PIXELS * 4);
	const frames = [];
	for (const input of c.frames) {
		segmenter.writeShapedMask(generate(input), rgba);
		segmenter.primed = true;
		const mask = new Uint8Array(SEG_INPUT_PIXELS);
		for (let i = 0; i < SEG_INPUT_PIXELS; i++) mask[i] = rgba[i * 4 + 3];
		frames.push({input, mask: Buffer.from(mask).toString('base64')});
	}
	// One frame per line: the input description, then the mask after it.
	const body = frames
		.map((f) => `\t\t{"input": ${JSON.stringify(f.input)}, "mask": "${f.mask}"}`)
		.join(',\n');
	writeFileSync(`${OUT}/${c.name}.json`, `{\n\t"name": "${c.name}",\n\t"frames": [\n${body}\n\t]\n}\n`);
	console.log(`${c.name}: ${frames.length} frame(s)`);
}
