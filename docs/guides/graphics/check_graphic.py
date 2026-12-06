#!/usr/bin/env python3
"""Checks a picture against what a Fluxer server takes for one kind of graphic.

    python3 check_graphic.py name-banner my-banner.webp
    python3 check_graphic.py avatar me.gif

It prints the file's format, size in pixels, weight, frame count and length, and says which
limit, if any, the file breaks. It only reads the file. Needs Python 3 and Pillow
(`pip install pillow`). The limits are the server's defaults (docs/guides/graphics.md); an
instance can change the byte limits, and the client tells you when it does.
"""
import os
import sys

from PIL import Image

MiB = 1024 * 1024
KiB = 1024

# The server's defaults (docs/guides/graphics.md has the sources). The server also takes AVIF,
# HEIC, JPEG XL and SVG for some kinds; this script sticks to the formats every tool writes.
STILL = {"PNG", "JPEG", "WEBP"}
ANY = STILL | {"GIF"}
KINDS = {
    "avatar": dict(formats=ANY, max_bytes=10 * MiB, ratio=1.0),
    "profile-banner": dict(formats=ANY, max_bytes=10 * MiB, ratio=20 / 7),
    "name-banner": dict(formats=ANY, max_bytes=8 * MiB, min_w=320, min_h=64, ratio=5.0,
                        max_frames=150, max_seconds=8.0, stored_max=5 * MiB),
    "community-icon": dict(formats=ANY, max_bytes=10 * MiB, ratio=1.0),
    "community-banner": dict(formats=ANY, max_bytes=10 * MiB, ratio=16 / 9),
    "invite-splash": dict(formats=STILL, max_bytes=10 * MiB, ratio=16 / 9, still_only=True),
    "group-icon": dict(formats=STILL, max_bytes=10 * MiB, ratio=1.0, still_only=True),
    "emoji": dict(formats=ANY, max_bytes=512 * KiB, ratio=1.0),
    "sticker": dict(formats=ANY, max_bytes=512 * KiB, ratio=1.0),
    "role-icon": dict(formats=STILL, max_bytes=256 * KiB, min_w=32, min_h=32, max_side=1024,
                      ratio=1.0, still_only=True),
}


def frames_and_length(im):
    """The number of frames and the total length in seconds (0 for a still)."""
    count = getattr(im, "n_frames", 1)
    if count <= 1:
        return 1, 0.0
    total = 0
    for index in range(count):
        im.seek(index)
        im.load()
        total += im.info.get("duration", 0) or 0
    im.seek(0)
    return count, total / 1000.0


def main():
    if len(sys.argv) != 3 or sys.argv[1] not in KINDS:
        sys.exit(f"usage: {sys.argv[0]} {{{','.join(KINDS)}}} FILE")
    kind, path = sys.argv[1], sys.argv[2]
    rule = KINDS[kind]
    weight = os.path.getsize(path)
    with Image.open(path) as im:
        fmt = im.format or "?"
        if fmt == "PNG" and getattr(im, "is_animated", False):
            fmt = "APNG"
        width, height = im.size
        count, seconds = frames_and_length(im)
    print(f"{path}: {fmt}, {width}x{height}, {weight / KiB:.0f} KiB"
          + (f", {count} frames, {seconds:.2f} s" if count > 1 else ", still"))

    problems = []
    if fmt not in rule["formats"] and not (fmt == "APNG" and "PNG" in rule["formats"]):
        problems.append(f"format {fmt} is not taken (use one of {', '.join(sorted(rule['formats']))})")
    if weight > rule["max_bytes"]:
        problems.append(f"file is {weight / MiB:.2f} MiB, the limit is {rule['max_bytes'] / MiB:g} MiB")
    if rule.get("min_w") and (width < rule["min_w"] or height < rule["min_h"]):
        problems.append(f"{width}x{height} is smaller than {rule['min_w']}x{rule['min_h']}")
    if rule.get("max_side") and max(width, height) > rule["max_side"]:
        problems.append(f"{width}x{height} is larger than {rule['max_side']} px on a side")
    if rule.get("still_only") and count > 1:
        problems.append("animated pictures are not taken here")
    if rule.get("max_frames") and count > rule["max_frames"]:
        problems.append(f"{count} frames, the limit is {rule['max_frames']}")
    if rule.get("max_seconds") and seconds > rule["max_seconds"]:
        problems.append(f"{seconds:.2f} s long, the limit is {rule['max_seconds']:g} s")
    shape = width / height if height else 0
    if rule.get("ratio") and abs(shape - rule["ratio"]) / rule["ratio"] > 0.02:
        print(f"note: the picture is {shape:.2f}:1, not {rule['ratio']:.2f}:1; "
              "the edges will be cut off to fit")
    if rule.get("stored_max") and fmt == "WEBP" and weight > rule["stored_max"] * 0.8:
        print(f"warning: the server re-encodes this to WebP at quality 95 and refuses a result "
              f"over {rule['stored_max'] / MiB:g} MiB; a WebP this heavy may not make it")
    for problem in problems:
        print("REFUSED:", problem)
    if not problems:
        print("OK for", kind)
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
