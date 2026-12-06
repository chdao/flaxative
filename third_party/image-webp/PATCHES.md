# Changes against `image-webp` 0.2.4

The published package (`image-webp-0.2.4.crate`, sha256
`525e9ff3e1a4be2fbea1fdf0e98686a6d98b4d8f937e1bf7402245af1909e8c3`, the checksum `Cargo.lock`
pinned; upstream [image-rs/image-webp](https://github.com/image-rs/image-webp) commit
`08b57d47`) with the changes below. Line numbers name the published files. See `../README.md`
for how to upgrade.

The client decodes WebP files that a third-party, possibly hostile, server sends (avatars,
emoji, stickers, member banners). 0.2.4 allocates from fields of the file before it checks
them against anything the caller bounded. A pre-decode walk in `flaxative-platform`
(`webp_shape.rs`) twice failed to close this because it and the decoder disagreed about which
bytes are image data (cosmetics re-check 2, findings 1 to 3 and 7), so the decoder itself is
fixed; the walk stays as a second layer.

Every change is marked `fluxer-native patch (PATCHES.md)` in the source. The tests of the
patches are `src/fluxer_tests.rs` (new; each but the last fails with the published sources,
which leave `groups_the_meta_image_does_not_name_are_not_kept` passing at a 270 MiB peak, and
`honest_files_decode_as_the_published_decoder`, which compares the pixels of the honest corpus
`fixtures/media/webp/honest` with digests recorded from the published decoder by
`tools/webp-published-digests`); the peaks are measured, before and after, by
`crates/flaxative-platform/tests/decode_peak_alloc.rs` and `webp_decode_bounds.rs` (this crate
forbids the unsafe code a counting allocator needs).

## a. VP8: the key frame is the expected size before anything is allocated

0.2.4 decoded a VP8 bitstream at the size its own key frame header declares (up to
16383 x 16383): `read_frame_header` (`src/vp8.rs:1170`) allocated the macroblock row, the Y,
U and V planes (`:1200-1205`, about 400 MiB) and the borders, and only then did the callers
compare that size with the frame's or the canvas's (`src/decoder.rs:700`, `:804`; never after
an ALPH chunk, `:838`). It also allocated each partition from its 24-bit size before reading
it (`:1031-1042`, up to 16 MiB each, finding 7) and the first partition from 19 bits (`:1219`).

- `src/vp8.rs:905` (`Vp8Decoder`): new fields `expected_size`, `available` (the bytes left in
  the chunk) and `budget` (see d), set in `new` (`:954`) to none, unlimited, unlimited, so the
  public `Vp8Decoder::decode_frame` behaves as before except for the bounds below.
- New `fn take_input` (after `new`): takes a size from `available`, or fails with
  `InvalidChunkSize`; called before every read and allocation of the frame header, the first
  partition, the partition sizes and each partition.
- `read_frame_header` (`:1170`): with an expected size, an interframe is refused at once (it
  was refused after its partitions were allocated); a key frame of another size is refused with
  `InconsistentImageSizes` right after its size is read, before the macroblocks, planes,
  borders and partitions; those, and the macroblock list (now reserved once instead of grown by
  `push`, `:1978`), are charged to the budget and allocated fallibly.
- `init_partitions` (`:1029`): no partition larger than the bytes left; all charged. The last
  one (`:1047-1052`, `read_to_end` into a vector, then copied) is read straight into one buffer
  of the bytes left in the chunk, charged once before it is allocated (cosmetics re-check 3,
  findings 2 and 3: it was read into an uncharged vector, up to the whole chunk, then charged
  twice); a chunk the input cuts short gives a shorter partition. The public `decode_frame`,
  which has no chunk, reads it as 0.2.4 did.
- New `pub(crate) fn decode_frame_checked(r, width, height, available, &mut budget)` (after
  `decode_frame`, `:1945`); `decode_frame_` is split into it and `decode_frame_mut`.
- `src/decoder.rs`: every VP8 decode goes through `decode_frame_checked` with the expected
  size: the canvas's for a still (`read_image`, `:699`), the ANMF frame's for a frame
  (`read_frame`, `:803`) and for the VP8 after an ALPH chunk (`:838`), which must now be a VP8
  chunk (it was decoded as VP8 whatever its tag).

## b. VP8L: groups capped as libwebp caps them, every buffer charged

0.2.4 read as many prefix-code groups as the largest index in the meta prefix image names
(`src/lossless.rs:316-344`): one meta pixel of value 0xFFFF made it read and keep 65,536
groups, about 4 KiB each with a 1024-entry table from about 14 bytes of input, before any
pixel (finding 3; about 270 MiB measured from an 0.9 MB file). The same in a lossless ALPH
chunk (`src/extended.rs:303-307`).

- The rule, libwebp's `ReadHuffmanCodes` (`src/dec/vp8l_dec.c`): let `max` be the largest
  group index the meta image names, plus one. When `max > 1000` or `max` exceeds the pixels of
  the image being decoded, the groups the meta image actually names are kept and renumbered
  densely (and the meta image rewritten with the new numbers); the others are still read, as
  the bitstream holds them, into scratch codes dropped at once. The groups kept are then never
  more than the meta image's pixels. libwebp numbers them in order of first use; here in order
  of index, so they are stored as they are read (either is a bijection).
  `read_huffman_codes` (`:293`) does this; `read_huffman_code` (`:366`) takes `keep`.
- The bounds the spec sets were already enforced and are kept: colour cache bits 1 to 11
  (`read_color_cache`, `:629`), transform and meta block bits 2 to 9 (3 bits + 2, `:216`,
  `:233`, `:309`), colour table at most 256 (`:253`).
- `LosslessDecoder` (`:64`) gains a `budget`; `new` becomes `with_budget(r, budget)` and
  `budget()` returns what is left. Charged and fallible: the colour cache (`:191`), the
  predictor, colour transform and colour table images (`:221`, `:238`, `:255`), the meta image
  and its group indices (`:313`, `:316`), the group list, and each kept code's table and tree
  (`src/huffman.rs:82-83`, `build_implicit` and `build_two_node` take the budget; a complete
  prefix code has at most `2 * tree_size` nodes below its table, so the tree never grows past
  the capacity charged). The code-length code (at most 2^7 entries) and dropped groups use a
  scratch budget.
- `src/extended.rs:276` (`read_alpha_chunk`) takes the budget: the lossless alpha's decode
  buffer, its result and an uncompressed alpha plane are charged, and its lossless decoder runs
  within the same budget. The decode buffer (4 bytes per pixel) is freed once the alpha plane
  is extracted from it, and refunded then (re-check 3, finding 2).

## c. The container: chunks within the RIFF, frames where the walk found them

0.2.4 read chunk headers up to `position + riff_size - 12` with `position` already past the
VP8X chunk (`src/decoder.rs:433-437`): up to the VP8X chunk's size past the RIFF end, so a
bitstream or an ANMF after the RIFF end was decoded (finding 1). And `read_frame` stepped from
one frame to the next by `8 + size`, without the pad byte (`:903`), while `read_data` counted
frames with it (`:441`): after an odd-sized ANMF the second frame was read one byte early,
somewhere the walk saw only an unknown chunk (finding 2).

- `WebPDecoder` gains `stream_len` (the input's length, measured in `new_with_options`,
  `:342`), `riff_end` (`8 + riff_size`, never past the input) and `frame_starts`.
- `read_data`, VP8X (`:433-485`): the walk goes on while a whole chunk header fits before
  `riff_end` (fewer than 8 bytes left end it), steps by the padded size, refuses a VP8X, VP8,
  VP8L, ALPH, ANIM or ANMF chunk that runs past `riff_end` (`InvalidChunkSize`), and keeps a
  metadata or unknown chunk that does only up to `riff_end`, as the last one. Each ANMF's
  start is recorded in `frame_starts`; `num_frames` is their count (input-bound: an ANMF is at
  least 32 bytes). Seeks are absolute.
- The sub-chunks of the first ANMF are recorded only in an animation (`:526`): a still decodes
  its own top-level bitstream, never one from an ANMF chunk.
- `read_frame` (`:752`) seeks to `frame_starts[next_frame]`; `AnimationState::next_frame_start`
  is gone (`:242`, `:512-513`, `:676-677`, `:903`, `:929`). The VP8 after an ALPH chunk counts
  the ALPH chunk's padded size (`:834`).
- Frames must lie within the canvas (`:780`, unchanged). The frame count, durations and loop
  count size no allocation.

The platform's walk (`crates/flaxative-platform/src/webp_shape.rs`) applies the same rules, so
the two agree by construction about which chunks and frames exist; the platform also hands the
decoder only the bytes up to the RIFF end.

## d. An allocation budget per decode

New `src/budget.rs` (`mod budget` in `src/lib.rs`): `Budget::for_canvas(width, height,
limit)` is 16 bytes per canvas pixel plus 4 MiB, or the decoder's memory limit
(`set_memory_limit`, which 0.2.4 applied to metadata chunks only) if lower, for one
`read_image` or one `read_frame`. Every buffer sized from a field of the file is charged to it
before it is allocated, and allocated with `try_reserve_exact`; past the budget the decode
fails with `MemoryLimitExceeded`. It counts what the decode holds: a charge always precedes its
allocation, and `Budget::refund` gives back a buffer only once it is dropped (today the
lossless alpha's decode buffer, b); nothing else is refunded, so the count is never below
what is live. Charged: the VP8 planes, borders, macroblocks and partitions (a), every VP8L and
alpha buffer (b), and in `src/decoder.rs` the lossless still's RGBA buffer (`:687`), each
frame's buffer (`:809`, `:816`, `:840`) and the animation canvas (`:870`). The output buffer
is the caller's and is not charged.

The prefix codes, transforms and colour cache, everything `LosslessDecoder` allocates itself
(the VP8L image's, and a lossless alpha's), have a budget of their own, `Budget::for_codes`: 1
byte per canvas pixel plus 4 MiB, apart from the pixel buffers' and whatever the memory limit
(cosmetics re-check 3, finding 1: on one budget a 4.8 MB file of 65,536 deep groups filled
the 16 bytes per pixel of a 16383 x 5461 canvas, 1.37 GiB; an honest file needed at most 0.5
byte per pixel for them). `read_image` and `read_frame` start both budgets; `LosslessDecoder`
takes the codes' (`with_budget`), and `read_alpha_chunk` both (its decode buffer and plane are
pixel buffers). The caller sets the memory limit (`flaxative-platform`'s `images.rs` does, for
every decode, from what the decode reserved; `image`'s own WebP wrapper sets none).

Measured by cosmetics re-check 3 on 111 honest files (libwebp through ffmpeg, photographs,
animations; `crates/flaxative-platform/tests/webp_decode_bounds.rs`): the live peak of one call
is at most 8.41 bytes per canvas pixel for a frame (lossy 7.0, lossy with alpha 8.0, lossless
8.0 to 8.41), 6.5 for a still, more only at 64 x 64 where the fixed costs dominate (at most
60 KB). What the budget counts for a canvas-sized frame of lossy colour and lossless alpha is
canvas 4, frame 4, alpha plane 1, VP8 planes and macroblocks 1.6, and the token partition
(about 1.1 at q100): within the 16. Before re-check 3 the alpha's decode buffer (4) stayed
counted and the last partition was counted twice, 14.6 + 2 x 1.1 bytes per pixel, and q100
lossy-with-alpha animations of 3072 x 3072 and more were refused.

## e. A simple VP8L 16384 pixels wide or high

0.2.4 read a simple VP8L's size as `(1 + header) & 0x3FFF` (`src/decoder.rs:437-438`): each
14-bit field is the size minus one, so 16384 became 0 and the file was refused
(`InconsistentImageSizes`; cosmetics re-check 3, nit; upstream's bug). Now `(field & 0x3FFF) +
1`, as the VP8L decoder itself and the platform's walk read it.
(`a_simple_lossless_picture_of_16384_pixels_is_that_wide`.)

## f. Entry points for bytes in memory, compiled in this crate

Not a behaviour change. `WebPDecoder<R>`'s methods are generic over the reader, so they are
compiled in the crate that names the reader (`flaxative-platform`, with `Cursor<&[u8]>`), at that
crate's optimisation level: the workspace's `[profile.dev.package.image-webp] opt-level = 2`
did not reach the decoder in unoptimised builds, and `flaxative-platform`'s
`webp_decode_bounds` test spent most of its time in unoptimised decoding. New, after the
`impl<R>` block of `src/decoder.rs`: `impl WebPDecoder<Cursor<&[u8]>>` with
`new_in_memory`, `read_image_in_memory` and `read_frame_in_memory` (`#[inline(never)]`), which
call `new`, `read_image` and `read_frame`; `flaxative-platform` decodes through them.

## Build: tested on its own, outside the workspace

The package's unit tests run with `cargo test --lib --manifest-path
third_party/image-webp/Cargo.toml`, step `vendored-tests` of `cargo xtask ci` (Linux only, like
the other vendored crates).

- `Cargo.toml`: the dev-dependencies `paste`, `png` and `webp` are removed (`paste` and `png`
  serve upstream's integration tests and benches, which the package does not ship; `webp` is
  libwebp through `libwebp-sys`, a C build, used only by `roundtrip_libwebp`). `rand` stays.
- `src/encoder.rs:790` (`mod tests`): `roundtrip_libwebp` and `roundtrip_libwebp_params` are
  compiled out (`#[cfg(any())]`): they decode with libwebp. `write_webp` and `write_webp_exif`
  still round-trip the encoder through this decoder.
- `rustfmt.toml` (new): upstream's formatting (rustfmt's defaults, `edition = "2021"`); the
  published sources are formatted with it.
- `LICENSE-MIT` and `LICENSE-APACHE` are the published ones (the package is `MIT OR
  Apache-2.0`).
- `PATCHES.md` (this file).

The package's `Cargo.lock`, `Cargo.toml.orig`, `.cargo_vcs_info.json`, `README.md` and the
other sources stay as published.
