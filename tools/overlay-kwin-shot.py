#!/usr/bin/env python3
"""overlay-kwin-shot.py — a screenshot of the nested KWin that tools/overlay-private-display.sh
started (org.kde.KWin.ScreenShot2 on the script's private session bus), for the overlay's
opt-in tests: KWin offers no wlr-screencopy, so `grim` does not work there.

    overlay-kwin-shot.py OUT.png         the whole workspace, as PNG
    overlay-kwin-shot.py --pixel X Y     prints "R G B" of one pixel of the workspace

Refuses outside the private display (PRIVATE_DISPLAY_KIND=kwin and the script's guard
variables): it must never capture the desktop it was started from."""
import os
import sys

import dbus
from PIL import Image


def refuse(why):
    print(f"overlay-kwin-shot: refused: {why}", file=sys.stderr)
    sys.exit(4)


def capture():
    if os.environ.get("PRIVATE_DISPLAY_KIND") != "kwin":
        refuse("not inside tools/overlay-private-display.sh kwin")
    if os.environ.get("OVERLAY_INHERITED_SET") != "1":
        refuse("not inside tools/overlay-private-display.sh")
    bus = dbus.SessionBus()
    shots = dbus.Interface(
        bus.get_object("org.kde.KWin", "/org/kde/KWin/ScreenShot2"), "org.kde.KWin.ScreenShot2"
    )
    read, write = os.pipe()
    result = shots.CaptureWorkspace(
        {"native-resolution": dbus.Boolean(False)}, dbus.types.UnixFd(write)
    )
    os.close(write)
    data = bytearray()
    while chunk := os.read(read, 1 << 20):
        data += chunk
    os.close(read)
    width, height = int(result["width"]), int(result["height"])
    stride, fmt = int(result["stride"]), int(result["format"])
    # QImage formats: 16-18 are RGBA bytes in memory, 4-6 are BGRA (little-endian ARGB32).
    raw = "RGBA" if fmt in (16, 17, 18) else "BGRA"
    return Image.frombuffer("RGBA", (width, height), bytes(data), "raw", raw, stride, 1)


def main(args):
    if len(args) == 3 and args[0] == "--pixel":
        x, y = int(args[1]), int(args[2])
        r, g, b, _ = capture().getpixel((x, y))
        print(r, g, b)
    elif len(args) == 1 and not args[0].startswith("-"):
        capture().convert("RGB").save(args[0])
    else:
        print(__doc__, file=sys.stderr)
        sys.exit(2)


if __name__ == "__main__":
    main(sys.argv[1:])
