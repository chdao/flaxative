#!/usr/bin/env python3
"""overlay-click-check.py: observe the overlay's click-through in a private wlroots session.

Two halves, both run inside tools/overlay-private-display.sh (never on a live session):

  overlay-click-check.py target LOG
      Run inside a terminal (foot) made fullscreen: switches the terminal to mouse reporting
      in pixels (SGR-Pixels, mode 1016) and appends one line per button event to LOG
      ("press 1 x=640 y=360"). This is the "game" under the overlay. Runs until killed.

  overlay-click-check.py click X Y [--extent WxH]
      Connects to $WAYLAND_DISPLAY, creates a zwlr_virtual_pointer_v1 on the seat, moves it
      to (X, Y) of the output layout (motion_absolute over the extent, default 1280x720) and
      clicks the left button (press, release), then waits for the compositor to have read
      it (wl_display.sync). Speaks the Wayland wire protocol directly (no library); exits
      non-zero when the compositor has no virtual-pointer manager or raises an error.

Used by the overlay plan's Task 2 spike (docs/superpowers/research/2026-11-20-overlay-spikes.md
section 2); the private-display tests of later tasks repeat the same observation.
"""

import os
import socket
import struct
import sys
import termios
import time
import tty

BTN_LEFT = 0x110


def target(log_path):
    out = sys.stdout
    fd = sys.stdin.fileno()
    saved = termios.tcgetattr(fd)
    tty.setraw(fd)
    # Button press/release reporting (1000), SGR encoding (1006), pixel coordinates (1016).
    out.write("\x1b[?1000h\x1b[?1006h\x1b[?1016h\x1b[2J\x1b[Hclick target\r\n")
    out.flush()
    with open(log_path, "a", buffering=1) as log:
        log.write("ready\n")
        buf = b""
        try:
            while True:
                chunk = os.read(fd, 256)
                if not chunk:
                    break
                buf += chunk
                while True:
                    start = buf.find(b"\x1b[<")
                    if start < 0:
                        buf = b""
                        break
                    end = -1
                    for i in range(start + 3, len(buf)):
                        if buf[i : i + 1] in (b"M", b"m"):
                            end = i
                            break
                    if end < 0:
                        buf = buf[start:]
                        break
                    fields = buf[start + 3 : end].split(b";")
                    kind = "press" if buf[end : end + 1] == b"M" else "release"
                    if len(fields) == 3:
                        b, x, y = (int(f) for f in fields)
                        log.write(f"{kind} {b + 1} x={x} y={y}\n")
                    buf = buf[end + 1 :]
        finally:
            termios.tcsetattr(fd, termios.TCSADRAIN, saved)


class Wire:
    """The few Wayland wire messages the click needs."""

    def __init__(self):
        name = os.environ.get("WAYLAND_DISPLAY")
        runtime = os.environ.get("XDG_RUNTIME_DIR")
        if not name or not runtime:
            sys.exit("WAYLAND_DISPLAY and XDG_RUNTIME_DIR must be set (a private display)")
        path = name if name.startswith("/") else os.path.join(runtime, name)
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(path)
        self.next_id = 2  # 1 is wl_display
        self.buf = b""

    def new_id(self):
        oid = self.next_id
        self.next_id += 1
        return oid

    def send(self, obj, opcode, payload=b""):
        size = 8 + len(payload)
        self.sock.sendall(struct.pack("<II", obj, (size << 16) | opcode) + payload)

    @staticmethod
    def string(s):
        data = s.encode() + b"\0"
        pad = (4 - len(data) % 4) % 4
        return struct.pack("<I", len(data)) + data + b"\0" * pad

    def read_event(self):
        while len(self.buf) < 8:
            chunk = self.sock.recv(4096)
            if not chunk:
                sys.exit("the compositor closed the connection")
            self.buf += chunk
        obj, word = struct.unpack("<II", self.buf[:8])
        size, opcode = word >> 16, word & 0xFFFF
        while len(self.buf) < size:
            self.buf += self.sock.recv(4096)
        payload = self.buf[8:size]
        self.buf = self.buf[size:]
        return obj, opcode, payload

    def roundtrip(self, on_event=None):
        callback = self.new_id()
        self.send(1, 0, struct.pack("<I", callback))  # wl_display.sync
        while True:
            obj, opcode, payload = self.read_event()
            if obj == 1 and opcode == 0:  # wl_display.error
                _, code, length = struct.unpack("<III", payload[:12])
                message = payload[12 : 12 + length - 1].decode(errors="replace")
                sys.exit(f"protocol error {code}: {message}")
            if obj == callback:
                return
            if on_event:
                on_event(obj, opcode, payload)


def click(x, y, extent):
    w, h = extent
    wire = Wire()
    registry = wire.new_id()
    wire.send(1, 1, struct.pack("<I", registry))  # wl_display.get_registry
    globals_ = {}

    def on_global(obj, opcode, payload):
        if obj == registry and opcode == 0:
            name, length = struct.unpack("<II", payload[:8])
            interface = payload[8 : 8 + length - 1].decode()
            pad = (4 - length % 4) % 4
            (version,) = struct.unpack("<I", payload[8 + length + pad : 12 + length + pad])
            globals_.setdefault(interface, (name, version))

    wire.roundtrip(on_global)
    if "zwlr_virtual_pointer_manager_v1" not in globals_ or "wl_seat" not in globals_:
        sys.exit("no zwlr_virtual_pointer_manager_v1 or wl_seat on this compositor")

    def bind(interface, version):
        name, offered = globals_[interface]
        oid = wire.new_id()
        wire.send(
            registry,
            0,
            struct.pack("<I", name)
            + Wire.string(interface)
            + struct.pack("<II", min(version, offered), oid),
        )
        return oid

    seat = bind("wl_seat", 1)
    manager = bind("zwlr_virtual_pointer_manager_v1", 1)
    pointer = wire.new_id()
    wire.send(manager, 0, struct.pack("<II", seat, pointer))  # create_virtual_pointer
    wire.roundtrip()

    def now():
        return int(time.monotonic() * 1000) & 0xFFFFFFFF

    wire.send(pointer, 1, struct.pack("<IIIII", now(), x, y, w, h))  # motion_absolute
    wire.send(pointer, 4)  # frame
    wire.roundtrip()
    time.sleep(0.1)
    wire.send(pointer, 2, struct.pack("<III", now(), BTN_LEFT, 1))  # button pressed
    wire.send(pointer, 4)
    wire.roundtrip()
    time.sleep(0.05)
    wire.send(pointer, 2, struct.pack("<III", now(), BTN_LEFT, 0))  # button released
    wire.send(pointer, 4)
    wire.roundtrip()
    time.sleep(0.1)
    wire.send(pointer, 8)  # destroy
    wire.roundtrip()
    print(f"clicked at ({x}, {y}) of {w}x{h} through zwlr_virtual_pointer_v1")


def main(argv):
    if len(argv) >= 2 and argv[0] == "target":
        target(argv[1])
    elif len(argv) >= 3 and argv[0] == "click":
        extent = (1280, 720)
        if len(argv) >= 5 and argv[3] == "--extent":
            w, h = argv[4].split("x")
            extent = (int(w), int(h))
        click(int(argv[1]), int(argv[2]), extent)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
