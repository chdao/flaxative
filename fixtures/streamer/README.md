# Streaming privacy fixtures

Process trees the capture-program detector (`flaxative-platform::streamer`, Settings plan
Task 21) is tested on, in the format of `fixtures/games/README.md` ("Linux"). No test reads
the real `/proc`: they read these trees. Every name, process id and variable is made up.

- `linux/with_capture/`: the user's `obs` among other programs: detected.
- `linux/without_capture/`: names close to a capture program (`obsidian`, `obs-plugin`,
  `xsplit-helper`), and command lines and an environment that name one: not detected, because
  the detector reads only `status`, `comm` and `stat` (its reads of `cmdline` and `environ` are
  refused before they reach the files).
- `linux/other_user/`: another user's `obs`: not detected (the games reader looks only at the
  user's own processes).

The names matched are the original's (`fluxer_desktop/src/main/StreamerModeProcessDetection.ts:22-33`).
