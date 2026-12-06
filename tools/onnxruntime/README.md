# ONNX Runtime (read aloud)

Microsoft's ONNX Runtime (MIT), the CPU library the natural voice runs Kokoro-82M with
(`flaxative-speech`, `ort` with `load-dynamic`: loaded only when the natural voice first speaks).
Mirrored, not rebuilt (read aloud plan Decision 9).

- `onnxruntime.lock`: the version, Microsoft's package (`[upstream]`: the
  `Microsoft.ML.OnnxRuntime` NuGet package, since github.com/microsoft/onnxruntime answered
  404 on 2026-12-04), the Visual C++ runtime (`[vc_runtime]`: the Redistributable's version,
  URL and SHA-256, and each shipped DLL's SHA-256) and the Forgejo archives' SHA-256s.
- `extract-vc-runtime.sh <VC_redist.x64.exe> <out-dir>`: checks the installer against the
  lock, unpacks it with `cabextract` and writes the DLLs of `[vc_runtime.dlls]`, each checked.
- `repack.sh <unpacked-nupkg> <vc-runtime-dir> <out-dir>`: per target, an archive with only
  the library (`lib/libonnxruntime.so.1`, glibc ≤ 2.28; `bin/onnxruntime.dll` and the Visual
  C++ runtime DLLs), `LICENSE`, `ThirdPartyNotices.txt` and `buildinfo.txt`.
- `.forgejo/workflows/onnxruntime.yaml` downloads the package and the Redistributable, checks
  them, runs both scripts and attaches the archives to `onnxruntime-<version>-r<revision>`.
  Revisions 1 and 2 were repacked with the scripts on a developer machine and uploaded by hand
  (2026-12-04).
- `cargo xtask ci` fetches the archive for this machine and sets `FLUXER_ORT_DYLIB` to the
  library; packaging ships it in `usr/lib/flaxative/` and next to `flaxative.exe`, with its
  notices under `licenses/onnxruntime/`.
- **Windows:** `onnxruntime.dll` imports the Visual C++ 2015–2022 runtime (`msvcp140.dll`,
  `msvcp140_1.dll`, `vcruntime140.dll`, `vcruntime140_1.dll`). Flaxative ships exactly these
  next to `flaxative.exe`, app-local (Microsoft's own redistribution scheme; Charles
  2026-12-04), from the Redistributable pinned in the lock (revision 2), with Microsoft's
  licence terms in `licenses/vc-runtime/LICENSE.txt`. `flaxative.exe` itself still links the C
  runtime statically. The package check requires every Visual C++ import of a bundled DLL to
  be one of the shipped DLLs.
