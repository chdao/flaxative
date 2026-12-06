// Writes the waveform length of "Hello there." (af_heart, speed 1.0) from the Kokoro q8 model
// for fixtures/kokoro/waveform.json, run with the fork's onnxruntime-web (README.md):
//   node tools/kokoro-fixtures/waveform-length.mjs <model_quantized.onnx> <af_heart.bin> <ort.node.min.mjs>
import {readFileSync} from 'node:fs';
// The fork's ONNX Runtime for the web (onnxruntime-web 1.30, what kokoro-js runs on), its Node build.
const ort = await import(process.argv[4] ?? '../../../fluxer-soundboard/fluxer_app/node_modules/onnxruntime-web/dist/ort.node.min.mjs');
const [model, voice] = process.argv.slice(2);
// The tokens of "Hello there." (en-us) in fixtures/kokoro/phonemes.json.
const ids = [0, 50, 83, 54, 156, 57, 135, 16, 81, 156, 86, 123, 4, 0];
const v = new Float32Array(readFileSync(voice).buffer.slice(0));
const row = Math.min(ids.length - 2, 509);
const style = v.slice(row * 256, row * 256 + 256);
const session = await ort.InferenceSession.create(readFileSync(model));
const out = await session.run({
  input_ids: new ort.Tensor('int64', BigInt64Array.from(ids.map(BigInt)), [1, ids.length]),
  style: new ort.Tensor('float32', style, [1, 256]),
  speed: new ort.Tensor('float32', new Float32Array([1]), [1]),
});
console.log(JSON.stringify({samples: out.waveform.data.length}));
