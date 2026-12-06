# Read aloud — acceptance (Charles)

What the agents could not check: Windows code compiles and passes clippy but never ran, no
real model ran in CI, and nobody listened. Spec:
`docs/superpowers/specs/2026-12-04-fluxer-native-read-aloud-design.md`; plan:
`docs/superpowers/plans/2026-12-04-fluxer-native-read-aloud.md`.

## Linux (AppImage)

- [ ] First "Speak message" on an English message with "Natural voice" on: the system voice
      speaks it (the 3 s wait), Settings → Accessibility → Text-to-speech shows
      "Downloading the voice model… N%", then the next speech is the natural voice.
- [ ] The second speech starts quickly (the first chunk is at most ~70 characters; the spike
      measured 0.67–0.81 s on this machine, release build, 2 threads).
- [ ] Narrator voice: pick Emma, then George: each speaks with its accent.
- [ ] "Natural voice" off: the system (eSpeak NG) voice speaks; the session's memory is freed.
- [ ] A French account (synced language French): the French eSpeak NG voice; the
      "Natural voices aren't available in your language yet…" line.
- [ ] Listen to a few system voices (French, German, Japanese kana, Mandarin, Thai): eSpeak NG
      is robotic by nature; Japanese kanji are spoken as "Chinese letter" (spike §4.3).
- [ ] Disk under 200 MB free: "There isn't enough free disk space…" and the system voice.

## Windows (Velopack)

- [ ] The natural voice's first download and first speech (ONNX Runtime from
      `onnxruntime.dll` next to the exe).
- [ ] On a Windows **without the Visual C++ 2015–2022 redistributable** installed: the
      natural voice works (the runtime DLLs ONNX Runtime needs ship next to the exe).
- [ ] WinRT system voice: an English account with the natural voice off.
- [ ] A French account with a French voice installed (WinRT) and without one (eSpeak NG
      fallback).
- [ ] Japanese and Thai accounts (WinRT voices if installed, else eSpeak NG).
- [ ] eSpeak NG's data when Flaxative is installed under a path with non-ASCII characters
      (the library opens its data by a narrow path).

## Both

- [ ] `/tts` jokes in a real channel: heard from a channel not being viewed, two quick
      `/tts` play one after the other in full, "Stop speaking" in the message menu clears the
      queue, a muted channel or server stays silent.
- [ ] The streamer's sounds device (Voice & Video → stream output device): speech plays
      there, so a stream capture hears `/tts`.
- [ ] Automatic narration "Active channel only": switching channels stops it; a `/tts` keeps
      playing.
- [ ] Self-deafen: automatic speech stops; "Speak message" still speaks.
- [ ] "Play sample" / "Silence sample" at each speed; leaving the page stops the sample.

## Screenshots (main session, lavapipe)

New scenes (patch `read-aloud-scenes.patch` from the agent): `message_menu_stop_speaking`,
`settings_accessibility_tts`, `settings_accessibility_tts_downloading`,
`settings_accessibility_tts_other_language`, `settings_notifications_tts`. Existing goldens
that move: `message_context_menu`, `light_context_menu` ("Speak message" in the menu),
`settings_accessibility` (Text-to-speech after Visual), `settings_notifications_sounds_disabled`
(the page ends with Text-to-speech and the tab's placeholder).
