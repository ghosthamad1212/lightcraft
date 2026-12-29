#!/usr/bin/env python3
"""Time full-size `lightcraft-cli` Convert Negative exports with the GPU off, with only the film math
on the CPU, and with everything on the GPU; then compare the files. Usage: film_gpu_bench.py CLI WORKDIR [WIDTH HEIGHT]"""
import array, json, math, os, random, struct, subprocess, sys, time

cli, work = os.path.abspath(sys.argv[1]), sys.argv[2]
w, h = (int(sys.argv[3]), int(sys.argv[4])) if len(sys.argv) > 4 else (6000, 4000)
os.makedirs(work, exist_ok=True)

def write_tiff(path, seed):
    """An uncompressed 16-bit RGB negative: coloured shapes and noise behind an orange mask."""
    rnd = random.Random(seed)
    base = (0.80, 0.52, 0.36)
    def enc(v):
        s = v * 12.92 if v <= 0.0031308 else 1.055 * v ** (1 / 2.4) - 0.055
        return min(65535, max(0, int(s * 65535 + 0.5)))
    lin = [(b / 1.055 + 0.055 / 1.055) ** 2.4 for b in base]
    tiles = []
    for _ in range(32):  # 32 different rows of noise, reused down the frame
        row = array.array("H")
        for x in range(w):
            border = x < w // 30 or x >= w - w // 30
            u = x / w
            for c in range(3):
                scene = max(0.0, 0.5 + 0.45 * math.sin(9 * u + 2.1 * c + seed) + rnd.uniform(-0.04, 0.04))
                row.append(enc(lin[c] if border else lin[c] * (1 + scene * 40) ** -0.62))
        tiles.append(row.tobytes())
    data = bytearray()
    for y in range(h):
        data += tiles[(y * 7 + y // 97) % 32]
    ifd_at = 8 + len(data)
    bits_at = ifd_at + 2 + 9 * 12 + 4
    tags = [(256, 4, 1, w), (257, 4, 1, h), (258, 3, 3, bits_at), (259, 3, 1, 1), (262, 3, 1, 2),
            (273, 4, 1, 8), (277, 3, 1, 3), (278, 4, 1, h), (279, 4, 1, len(data))]
    with open(path, "wb") as f:
        f.write(b"II*\0" + struct.pack("<I", ifd_at))
        f.write(data)
        f.write(struct.pack("<H", len(tags)))
        for t, ty, n, v in tags:
            f.write(struct.pack("<HHII", t, ty, n, v))
        f.write(struct.pack("<I", 0) + struct.pack("<HHH", 16, 16, 16))

def samples(path):
    b = open(path, "rb").read()
    e = "<" if b[:2] == b"II" else ">"
    at = struct.unpack_from(e + "I", b, 4)[0]
    tags = {}
    for i in range(struct.unpack_from(e + "H", b, at)[0]):
        t, ty, n, v = struct.unpack_from(e + "HHII", b, at + 2 + 12 * i)
        size = {3: 2, 4: 4}.get(ty)
        if size is None:
            continue
        off = at + 2 + 12 * i + 8 if size * n <= 4 else v
        tags[t] = struct.unpack_from(e + str(n) + {3: "H", 4: "I"}[ty], b, off)
    assert tags.get(259, (1,))[0] == 1, "compressed TIFF"
    raw = b"".join(b[o:o + n] for o, n in zip(tags[273], tags[279]))
    a = array.array("H" if tags[258][0] == 16 else "B")
    a.frombytes(raw)
    if a.itemsize == 2 and e == ">":
        a.byteswap()
    return a, tags[258][0]

frame = os.path.join(work, "scan.tif")
write_tiff(frame, 0)

# Each mode is one process that exports several times: the first export pays for whatever the
# graphics driver does once (kernel compilation, allocations), the later ones are what a roll costs.
MODES = [("cpu", {"LIGHTCRAFT_GPU": "0"}), ("gpu_film_on_cpu", {"LIGHTCRAFT_GPU_FILM": "0"}), ("gpu", {})]
EXPORTS = [("jpg", []), ("jpg", []), ("jpg", []), ("tif8", ["tiffCompression=none", "bitDepth=8"]),
           ("tif16", ["tiffCompression=none", "bitDepth=16"]), ("tif16", ["tiffCompression=none", "bitDepth=16"])]
ok = True
out = {}
for mode, env in MODES:
    cmd = [cli, "run", "--import", frame, "develop.negative", "preset=Portra 800"]
    paths = []
    for n, (kind, extra) in enumerate(EXPORTS):
        path = os.path.join(work, f"{mode}-{n}.{kind[:3]}")
        if os.path.exists(path):
            os.remove(path)
        cmd += ["app.export", f"path={path}", "percent=100", *extra]
        paths.append(path)
        out[mode, kind] = path
    t = time.monotonic()
    r = subprocess.run(cmd, env={**os.environ, **env, "LIGHTCRAFT_PROFILE": "1"}, capture_output=True, text=True)
    total = time.monotonic() - t
    if r.returncode or not all(map(os.path.exists, paths)):
        sys.exit(f"{mode} failed:\n{r.stdout[-3000:]}\n{r.stderr[-3000:]}")
    # a GPU mode that fell back to the CPU would compare the CPU with itself
    if mode != "cpu" and ("rendering on the CPU" in r.stderr or "gpu finish" not in r.stderr):
        sys.exit(f"{mode} did not use the GPU:\n{r.stderr[-3000:]}")
    ms = [json.loads(line)["ms"] for line in r.stdout.splitlines() if line.startswith('{"command":"app.export"')]
    print(f"{mode:16} export seconds: " + "  ".join(f"{k} {v / 1000:.2f}" for (k, _), v in zip(EXPORTS, ms)) + f"   (process {total:.1f})", flush=True)
    print(f"--- {mode} stages\n{r.stderr}", flush=True)
for a, b in [("cpu", "gpu"), ("gpu_film_on_cpu", "gpu")]:
    for kind in ["tif8", "tif16"]:
        x, depth = samples(out[a, kind])
        y, _ = samples(out[b, kind])
        assert len(x) == len(y) == w * h * 3, (len(x), len(y))
        step = 257 if depth == 16 else 1  # report in 8-bit steps
        total = worst = 0
        for p, q in zip(x, y):
            d = abs(p - q)
            total += d
            worst = max(worst, d)
        mean, worst = total / len(x) / step, worst / step
        print(f"{kind} {a} vs {b}: mean {mean:.4f}  max {worst:.3f} (8-bit steps)", flush=True)
        ok &= mean < 0.5 and worst <= 3
sys.exit(0 if ok else "outputs differ beyond the bounds")
