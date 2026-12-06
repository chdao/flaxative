// Writes fixtures/voice_note/waveform/*.json: the original client's voice message waveform
// and duration (fluxer_app/src/features/voice/utils/VoiceMessageRecordingUtils.ts:22-58 and
// :84-98 at ba98441b4), computed on generated i16 input. `flaxative-audio`'s
// tests/voice_note.rs rebuilds the same input and checks `voice_note::waveform` against it.
//
// Run from the repository root: node tools/voice-note/waveform-fixtures.mjs
//
// The generators are integer-only (plan Decision 6), so JS and Rust build the same samples;
// the AudioBuffer holds Math.fround(s / 32768), as a decoded file's channel data would.

import {mkdirSync, writeFileSync} from 'node:fs';

const OUT = 'fixtures/voice_note/waveform';
const RATE = 48000;

// --- copied from VoiceMessageRecordingUtils.ts, types removed -------------------------
const WAVEFORM_MAX_POINTS = 256;
const WAVEFORM_SAMPLE_INTERVAL_SECONDS = 0.1;

function buildWaveformBytes(channelData, durationSeconds) {
	const pointCount = Math.min(
		WAVEFORM_MAX_POINTS,
		Math.max(1, Math.ceil(durationSeconds / WAVEFORM_SAMPLE_INTERVAL_SECONDS)),
	);
	const samplesPerPoint = Math.max(1, Math.floor(channelData.length / pointCount));
	const magnitudes = new Array(pointCount).fill(0);
	let maxMagnitude = 0;
	for (let i = 0; i < pointCount; i++) {
		const start = i * samplesPerPoint;
		const end = Math.min(channelData.length, start + samplesPerPoint);
		let sumSquares = 0;
		let count = 0;
		for (let j = start; j < end; j++) {
			const sample = channelData[j];
			sumSquares += sample * sample;
			count++;
		}
		const rms = count > 0 ? Math.sqrt(sumSquares / count) : 0;
		magnitudes[i] = rms;
		if (rms > maxMagnitude) {
			maxMagnitude = rms;
		}
	}
	const bytes = new Uint8Array(pointCount);
	if (maxMagnitude <= 0) {
		return bytes;
	}
	for (let i = 0; i < pointCount; i++) {
		const normalised = Math.max(0, Math.min(1, magnitudes[i] / maxMagnitude));
		bytes[i] = Math.min(255, Math.round(Math.sqrt(normalised) * 255));
	}
	return bytes;
}

function computeVoiceWaveformFromAudioBuffer(audioBuffer, startSeconds = 0, endSeconds = audioBuffer.duration) {
	const sampleRate = audioBuffer.sampleRate;
	const channelData = audioBuffer.getChannelData(0);
	const startSample = Math.max(0, Math.min(channelData.length, Math.floor(startSeconds * sampleRate)));
	const endSample = Math.max(startSample, Math.min(channelData.length, Math.ceil(endSeconds * sampleRate)));
	const slice = channelData.subarray(startSample, endSample);
	const sliceDurationSeconds = Math.max(0, endSeconds - startSeconds);
	const data = buildWaveformBytes(slice, sliceDurationSeconds);
	// The original spreads into String.fromCharCode; 256 bytes at most, so that is safe.
	const binary = String.fromCharCode(...data);
	return {duration: Math.max(1, Math.round(sliceDurationSeconds)), waveform: btoa(binary)};
}
// --------------------------------------------------------------------------------------

// The generators; tests/voice_note.rs has the same ones.
function generate(input) {
	const n = input.len;
	const out = new Int16Array(n);
	switch (input.kind) {
		case 'silence':
			break;
		case 'square': {
			const half = input.period / 2;
			for (let i = 0; i < n; i++) out[i] = Math.floor(i / half) % 2 === 0 ? input.amp : -input.amp;
			break;
		}
		case 'ramp':
			// Magnitude amp·i/n (integer division), alternating sign.
			for (let i = 0; i < n; i++) {
				const m = Math.floor((input.amp * i) / n);
				out[i] = i % 2 === 0 ? m : -m;
			}
			break;
		case 'lcg': {
			// 32-bit LCG (Numerical Recipes), the top 16 bits as a sample, scaled by an
			// envelope of ten steps of 4800 samples: (noise · k) / 10, truncated.
			let state = input.seed >>> 0;
			for (let i = 0; i < n; i++) {
				state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
				const noise = (state >>> 16) - 32768;
				const k = (Math.floor(i / 4800) % 10) + 1;
				out[i] = Math.trunc((noise * k) / 10);
			}
			break;
		}
		default:
			throw new Error(`unknown generator ${input.kind}`);
	}
	return out;
}

function audioBuffer(samples) {
	const channel = new Float32Array(samples.length);
	for (let i = 0; i < samples.length; i++) channel[i] = Math.fround(samples[i] / 32768);
	return {
		sampleRate: RATE,
		length: samples.length,
		duration: samples.length / RATE,
		getChannelData: () => channel,
	};
}

const cases = [
	{name: 'silence_3s', input: {kind: 'silence', len: 3 * RATE}},
	{name: 'square_2s', input: {kind: 'square', len: 2 * RATE, period: 48, amp: 16384}},
	{name: 'ramp_5s', input: {kind: 'ramp', len: 5 * RATE, amp: 32767}},
	{name: 'short_0_05s', input: {kind: 'ramp', len: 2400, amp: 20000}},
	{name: 'points_21_2_04s', input: {kind: 'lcg', len: 97920, seed: 7}},
	{name: 'points_256_25_6s', input: {kind: 'lcg', len: 1228800, seed: 11}},
	{name: 'points_256_1200s', input: {kind: 'lcg', len: 1200 * RATE, seed: 1238}},
	{name: 'uneven_len', input: {kind: 'lcg', len: 48013, seed: 3}},
	{name: 'range_mid', input: {kind: 'ramp', len: 4 * RATE, amp: 30000}, start_s: 1.0, end_s: 3.0},
];

mkdirSync(OUT, {recursive: true});
for (const c of cases) {
	const buffer = audioBuffer(generate(c.input));
	const start = c.start_s ?? 0;
	const end = c.end_s ?? buffer.duration;
	const {duration, waveform} = computeVoiceWaveformFromAudioBuffer(buffer, start, end);
	const points = atob(waveform).length;
	const json = {
		input: c.input,
		sample_rate: RATE,
		start_s: start,
		end_s: end,
		points,
		waveform,
		duration,
	};
	writeFileSync(`${OUT}/${c.name}.json`, `${JSON.stringify(json, null, '\t')}\n`);
	console.log(`${c.name}: ${points} points, duration ${duration}`);
}
