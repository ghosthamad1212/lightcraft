"""Six synthetic orange-mask colour negatives (stdlib only), for the Mac smoke test."""
import math, struct, sys, zlib, os

W, H = 1500, 1000
BASE = (0.86, 0.52, 0.32)   # orange film base, encoded
GAMMA = (0.55, 0.65, 0.72)  # per-channel negative slope

def scene(x, y, i):
    u, v = x / W, y / H
    if (u - (0.2 + 0.1 * i)) ** 2 * 2.25 + (v - 0.22) ** 2 < 0.006:
        return (0.98, 0.92, 0.60)                                   # sun
    if v > 0.82 and 0.1 < u < 0.9:
        k = int((u - 0.1) / 0.8 * 8)                                 # colour and grey patches
        return [(0.8,0.1,0.1),(0.1,0.6,0.15),(0.1,0.2,0.75),(0.9,0.8,0.1),
                (0.03,0.03,0.03),(0.2,0.2,0.2),(0.5,0.5,0.5),(0.9,0.9,0.9)][k]
    if v > 0.55 + 0.08 * math.sin(u * 7 + i):
        return (0.16 + 0.1 * u, 0.34 - 0.1 * v, 0.10)                # hills
    return (0.25 + 0.5 * v, 0.45 + 0.4 * v, 0.80 + 0.1 * v)          # sky

def png(path, rows):
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(b"".join(rows), 6)) + chunk(b"IEND", b""))

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
for i in range(6):
    exposure = [1.0, 0.8, 1.2, 0.5, 1.0, 1.4][i]
    rows = []
    for y in range(H):
        row = bytearray([0])
        for x in range(W):
            rebate = y < 30 or y >= H - 30
            c = (0, 0, 0) if rebate else scene(x, y, i)
            for ch in range(3):
                lin = max(c[ch], 0.0) ** 2.2 * exposure
                dens = GAMMA[ch] * math.log10(1 + lin * 30)
                t = BASE[ch] * 10 ** (-dens)
                row.append(max(0, min(255, int(t * 255 + ((x * 7 + y * 13) % 5 - 2)))))
        rows.append(bytes(row))
    png(os.path.join(out, f"frame{i + 1:02d}.png"), rows)
