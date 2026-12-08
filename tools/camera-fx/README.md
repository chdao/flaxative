# tools/camera-fx

`mask-fixtures.mjs` writes `fixtures/camera_fx/mask/*.json`: the selfie mask as the original
client shapes it. It holds a copy, line for line, of `writeShapedMask`
(`fluxer_app/src/features/voice/utils/camera-effects/WebSelfieSegmenter.ts:241-305`) and of
`shapeWebCameraEffectMaskAlpha` with its constants (`WebCameraEffectMask.ts:3-23`), at
`ba98441b4`, runs them on generated 256 × 256 model outputs, frame after frame with the
segmenter's state (`previous`, a `Float32Array`, and `primed`), and writes one JSON file per
case:

```json
{
	"name": "moved",
	"frames": [
		{"input": {"kind": "disc", "cx": 128, "cy": 150, "r": 80, "soft": 12}, "mask": "<base64>"},
		{"input": {"kind": "disc", "cx": 134, "cy": 150, "r": 80, "soft": 12}, "mask": "<base64>"}
	]
}
```

`mask` is the 65,536 alpha bytes the original writes after that frame
(`Math.round(next × 255)`). The generators (`zeros`, `ones`, `disc { cx, cy, r, soft }`,
`disc_with_speckle_and_hole`, `ramp { axis }`, `lcg { seed }`, `blocks { seed, size }`) use
integers only: every alpha is `Math.fround(k / d)`, so JavaScript and Rust start from the same
floats (plan Decision 8). `crates/flaxative-camera-fx/tests/mask.rs`
(`mask_matches_the_original`) rebuilds each input and compares `MaskState::shape` with the
bytes here, frame by frame.

Regenerate from the repository root (Node 18 or later, no packages):

```sh
node tools/camera-fx/mask-fixtures.mjs
```

The output only changes when a case is added or the original's algorithm changes.
