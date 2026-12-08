# Camera backgrounds acceptance

In "Camera preview" the user picks "No background", "Blur" (with "Blur strength") or a
picture, a looping GIF or WebP, or a looping MP4 or WebM they added; the preview, the own
tile and the room get the same picture, and a user who chose a background never sends the
raw room (issue #993; spec `docs/superpowers/specs/2026-12-06-flaxative-camera-backgrounds-design.md`,
plan `docs/superpowers/plans/2026-12-06-flaxative-camera-backgrounds.md`). The parity rows
are in `docs/parity/camera.md` (rows 9, 10, 20 and "Camera backgrounds: deviations"). Written
by plan Task 15.

**Result: not accepted yet.** Built on `feat-camera-backgrounds` (Tasks 1–15) and tested
without a camera, a person or a real room. What was built and where it differs from the spec
is the spec's §18.

## What the automated suite covers

No test opens a camera (`FLUXER_CAMERA_FORBID=1` under `cargo xtask ci`), uses a picture of a
person, or contacts a server. Cameras are the fake's test pattern or a marker pattern; the
person is a fake segmenter's disc, except where the real model runs on a synthetic figure.

- **The pixels** (`flaxative-camera-fx`, Tasks 3, 12): the mask byte for byte against the
  original's own code run under node (`mask_matches_the_original`), the blur's width, the
  composite on every plane and odd sizes, cover fit, stills, animations (delays, loop,
  limits, a GIF of 100,000 frames, at most two decoded frames alive).
- **The model** (Task 4, `tests/model.rs`, where `FLUXER_ORT_DYLIB` is set): the pinned file,
  its tensors, outputs in 0..=1, and `the_synthetic_figure_is_mostly_person`.
- **Never the raw room** (Task 5, `tests/processor.rs`): the fail-closed table row by row and
  the property test `no_output_equals_its_input_while_an_effect_is_on`.
- **The rules** (`flaxative-core`, Task 6): the settings, the limit, every message, the
  configuration before every start.
- **The runtime** (Tasks 8, 9, 12, 13, `apps/flaxative/tests/camera_backgrounds.rs` and
  `camera_background_store.rs`): the effect's thread, the store, thumbnails, stills, GIFs and
  videos behind the person, logs without a path, a name or an id.
- **The UI** (Tasks 10, 11, 14): the Background row, the slider, the gallery's two layouts,
  the GIF picker; goldens `camera_preview_background`, `camera_preview_blur` (and `light_`),
  `camera_preview_effects_unavailable`, `camera_preview_small_window`,
  `background_gallery_one`, `background_gallery_one_set`, `background_gallery` (and
  `light_`), `background_gallery_drop`, `background_gallery_tile_failed`,
  `background_replace_confirm`, `background_gallery_gif_tile`.
- **End to end** (Task 15, `apps/flaxative/tests/camera_acceptance.rs`,
  `camera_backgrounds_end_to_end`): the whole client against the devserver with the fake
  camera: the preview raw with "No background"; "Blur" in the preview; "Turn on camera":
  every frame the room gets has the room behind the person blurred, the person intact and
  unmirrored; a still uploaded while live reaches the room and the own tile; a restart on the
  same profile keeps the choice and the gallery, and the shortcut turns the camera on with the
  picture behind the person from the room's first frame; the log holds no file name, folder
  or background id.

## Charles's checklist

With Flaxative built from `settings` after the merge (or from `feat-camera-backgrounds`), his
real camera, a second account in a call on another device (the web app will do), and a few
files of his own: a JPEG, a GIF, an MP4, a file over 10 MB and a `.txt`. Each item names the
test that covers it offline, or "Charles only".

1. **The row and the gallery.** Open Camera preview (the camera button, the camera menu, or
   Settings → Voice & video → "Start camera test and configure effects"): a "Background" row
   with "Change background" between the camera box and the picture. "Change background"
   opens "Choose background" with "No background", "Blur", "Upload" (and the GIF tile when
   the instance has GIFs) and his backgrounds. Covered: `the_row_is_in_both_uses_of_the_modal`,
   `change_background_opens_the_gallery`, `limit_one_empty_shows_the_placeholder_and_the_two_built_ins`,
   `the_grid_lists_built_ins_then_customs_newest_first`, `the_gif_tile_is_named_after_the_provider`.
   Charles only: the look on his screen (Dark and Light) against the web app's.
2. **Blur.** Pick "Blur": he stays sharp and the room behind him is blurred in the preview at
   once. "Blur strength" (0–100 %, 50 % at first) changes it while he drags; the reset button
   brings back 50 %. Covered: `camera_backgrounds_end_to_end`, `blur_reaches_the_bus_and_the_room`,
   `a_change_while_live_takes_effect_by_the_next_frame`, `the_slider_sends_its_value_and_reset_sends_50`.
   **Charles only:** how the mask looks on a real person (hair, hands, glasses, a moving
   head, a busy room, low light); the tests use a disc and a synthetic figure.
3. **Turn on camera.** The other account sees the blurred room, the right way round; his own
   tile shows the same picture, mirrored while "Mirror camera" is on. Covered:
   `camera_backgrounds_end_to_end` (the room's frames, unmirrored),
   `bus_and_room_get_the_same_frame`. Charles only: a real LiveKit room and the web app as
   the viewer.
4. **A picture.** Upload a JPEG and pick it, then stand in front of it: it covers the frame
   (cropped, not stretched), and his edges are clean enough to use. Covered:
   `camera_backgrounds_end_to_end` (a still behind the person), `a_custom_background_reaches_the_room`,
   `cover_fit_on_wider_taller_and_equal`. **Charles only:** the edges on a real person.
5. **A change while live.** With the camera on, open the preview from the camera menu and
   pick another background: the other account sees the change within a second, and never
   the raw room in between. Covered: `camera_backgrounds_end_to_end` (every frame checked
   while the picture is added), `a_change_while_live_takes_effect_by_the_next_frame`,
   `configure_then_start_never_lets_a_raw_frame_out`. Charles only: the delay on a real room.
6. **Moving backgrounds.** A GIF and an MP4 he uploads play behind him and loop; the
   gallery's thumbnails stay still (spec D15). A GIF picked with the GIF tile ("Choose a GIF")
   is added the same way. Covered: `an_animated_background_changes_between_frames`,
   `the_video_plays_and_loops_behind_the_person`, `the_player_closes_with_the_camera_and_with_the_choice`,
   `a_gif_from_the_picker_is_stored_as_an_animation`, `choosing_a_gif_downloads_it_and_adds_it`.
   Charles only: his own files (a long GIF, a phone video, a WebM), and how smooth they look.
7. **Refusals.** A file over 10 MB: "Background image is too large. Choose a file smaller than
   10 MB."; a `.txt`: "Unsupported file format."; one upload too many: at his limit of one,
   "Replace background?" (after the file is picked; the web app asks before), above one
   "You've reached the maximum of {max} backgrounds. Remove one to add a new background.".
   Covered: `import_refusals`, `import_failures_show_their_messages`,
   `add_at_limit_one_asks_to_replace_then_replaces`, `add_at_a_higher_limit_shows_the_maximum_message`,
   `every_error_and_toast_is_shown_with_its_text`. Charles only: which limit his account has
   on the instance (`max_custom_backgrounds`; 1 without premium, 15 with it or where
   everyone has it).
8. **A restart.** Quit and start Flaxative: the choice and the gallery are still there, and
   the camera turns on with the background from its first frame. Covered:
   `camera_backgrounds_end_to_end` (the restart), `the_index_survives_a_reopen`,
   `stored_round_trip`, `configure_precedes_start`.
9. **A broken install.** Quit, rename ONNX Runtime's library away (Linux AppImage: extract it
   and rename `usr/lib/flaxative/libonnxruntime.so.1`, or start the installed one with
   `FLUXER_ORT_DYLIB` pointing at a missing file; Windows: rename `onnxruntime.dll` next to
   `flaxative.exe`) and start: choosing "Blur" shows his picture **entirely blurred** with
   "Background effects aren't available right now. Your camera is fully blurred until you
   choose "No background"." under the row, never the raw room; "No background" shows the
   camera as it is. Put the library back and **restart** (ONNX Runtime is loaded once per
   process: choosing an effect again retries only within what that process loaded).
   Covered: `a_failing_factory_ends_in_the_full_blur_and_one_unavailable_event`,
   `unavailable_processor_blurs_everything_from_the_first_frame`,
   `configure_none_after_unavailable_returns_raw_frames`, `the_unavailable_line_shows_when_the_store_says_so`,
   `a_missing_library_is_an_error_not_a_panic`. Charles only: the real packaged builds. Read
   aloud's natural voice is unavailable too while the library is missing.
10. **CPU.** At 720p with "Blur" in a call: the camera's part of the process stays at about
    two cores at most, the call's audio is unaffected and his tile stays smooth. The log has
    a line every 10 s while an effect runs, `camera effects: timing` (frames, dropped, median
    and maximum milliseconds, the mask interval): a median far under 33 ms and a mask
    interval of 50 ms mean the machine keeps up; 100 or 200 ms mean the governor slowed the
    mask down. `flaxative --debug-info` says "camera effects: ONNX Runtime found". **Charles
    only:** the spike measured 5.2–5.3 ms a 720p frame on his machine at a light load; the
    crate's own timings were taken under heavy load only, so nothing is confirmed on a quiet
    machine, on a laptop, or on Windows.

Charles only, besides the items above:

- **Windows.** Everything above on the Windows build: it was compiled and linted for
  Windows (clippy), and its runner runs the unit tests, but the effect never ran on Windows
  with a camera.
- **1080p** ("Camera quality" 1080p with premium): smooth, and the timing line's median under
  about 12 ms.
- **A drop**: dragging a picture onto the window while the gallery is open shows "Drop to
  upload background" and adds the first file (`a_drop_adds_only_the_first_file`).
- **Removing** a background (the trash on hover, or the right-click menu's "Remove
  background"; at the limit of one, "Remove background"): "Background image removed.", and
  removing the one in use selects "No background" (`remove_deletes_and_toasts`,
  `removing_the_selected_background_selects_none`).
- **A low window**: in the smallest window Camera preview scrolls between its title and its
  buttons (`the_footer_stays_reachable_in_the_smallest_window`).

## Follow-ups (to be opened as issues when Charles agrees)

- Animated thumbnails in the gallery (spec D15, §14).
- A wgpu composite pass and a GPU execution provider for ONNX Runtime (spec §14, D4), only if
  item 10 says the CPU path is too heavy.
- The replace confirm before the file dialog opens, as the web app asks (spec §18).
- Retrying ONNX Runtime without a restart once the library is back (an `ort` limit: it keeps
  the first library it was given).
