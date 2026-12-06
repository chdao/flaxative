# Build an animated WebP from the bitstream chunks of still files, as webpmux -frame does.
import sys, struct
def chunks(p):
    b = open(p,'rb').read(); off = 12; out = []
    while off + 8 <= len(b):
        tag = b[off:off+4]; size = struct.unpack('<I', b[off+4:off+8])[0]
        out.append((tag, b[off+8:off+8+size])); off += 8 + size + (size & 1)
    return out
def ck(tag, payload):
    return tag + struct.pack('<I', len(payload)) + payload + (b'\0' if len(payload) & 1 else b'')
def u24(v): return struct.pack('<I', v)[:3]
out_path, cw, ch = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
body = ck(b'VP8X', bytes([0x12, 0, 0, 0]) + u24(cw-1) + u24(ch-1)) + ck(b'ANIM', bytes(4) + b'\0\0')
for spec in sys.argv[4:]:
    p, x, y = spec.split(':'); x, y = int(x), int(y)
    cs = [c for c in chunks(p) if c[0] in (b'ALPH', b'VP8 ', b'VP8L')]
    w = h = None
    for tag, pl in cs:
        if tag == b'VP8 ':
            w = struct.unpack('<H', pl[6:8])[0] & 0x3fff; h = struct.unpack('<H', pl[8:10])[0] & 0x3fff
        if tag == b'VP8L':
            v = struct.unpack('<I', pl[1:5])[0]; w = (v & 0x3fff) + 1; h = ((v >> 14) & 0x3fff) + 1
    sub = b''.join(ck(t, pl) for t, pl in cs)
    body += ck(b'ANMF', u24(x//2) + u24(y//2) + u24(w-1) + u24(h-1) + u24(100) + bytes([0]) + sub)
open(out_path,'wb').write(b'RIFF' + struct.pack('<I', 4 + len(body)) + b'WEBP' + body)
