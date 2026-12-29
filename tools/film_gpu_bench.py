#!/usr/bin/env python3
"""Time `lightcraft-cli` Convert Negative exports with the GPU off, with only the film math on the
CPU, and with everything on the GPU; then compare the files. Usage: film_gpu_bench.py CLI WORKDIR [WIDTH HEIGHT]"""
import array, math, os, random, struct, subprocess, sys, time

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

frames = []
for i in range(3):
    p = os.path.join(work, f"scan{i}.tif")
    write_tiff(p, i)
    frames.append(p)

MODES = [("cpu", {"LIGHTCRAFT_GPU": "0"}), ("gpu_film_on_cpu", {"LIGHTCRAFT_GPU_FILM": "0"}), ("gpu", {})]
ok = True
for preset in ["Standard", "Portra 800"]:
    out = {}
    for mode, env in MODES:
        times = {"jpg": [], "tif": []}
        for kind in times:
            for i, frame in enumerate(frames):
                path = os.path.join(work, f"{mode}-{i}-{preset.replace(' ', '')}.{kind}")
                if os.path.exists(path):
                    os.remove(path)
                extra = ["tiffCompression=none", "bitDepth=8"] if kind == "tif" else []
                t = time.monotonic()
                r = subprocess.run([cli, "run", "--import", frame, "develop.negative", f"preset={preset}", "app.export", f"path={path}", "percent=100", *extra],
                                   env={**os.environ, **env}, capture_output=True, text=True)
                times[kind].append(time.monotonic() - t)
                if r.returncode or not os.path.exists(path):
                    sys.exit(f"{mode} failed:\n{r.stdout}\n{r.stderr}")
                # a GPU mode that fell back to the CPU would compare the CPU with itself
                if mode != "cpu" and "rendering on the CPU" in r.stderr:
                    sys.exit(f"{mode} did not use the GPU:\n{r.stderr[-2000:]}")
                if kind == "tif":
                    out[mode, i] = path
        print(f"{preset:10} {mode:16} whole run per frame, seconds: " +
              "  ".join(f"{k} {sum(v) / len(v):.2f} ({' '.join(f'{x:.2f}' for x in v)})" for k, v in times.items()), flush=True)
    for a, b in [("cpu", "gpu"), ("gpu_film_on_cpu", "gpu")]:
        for i in range(len(frames)):
            x, depth = samples(out[a, i])
            y, _ = samples(out[b, i])
            assert len(x) == len(y) == w * h * 3, (len(x), len(y))
            step = 257 if depth == 16 else 1  # report in 8-bit steps
            total = worst = 0
            for p, q in zip(x, y):
                d = abs(p - q)
                total += d
                worst = max(worst, d)
            mean, worst = total / len(x) / step, worst / step
            print(f"{preset:10} frame {i} {a} vs {b}: mean {mean:.4f}  max {worst:.3f} (8-bit steps)", flush=True)
            ok &= mean < 0.5 and worst <= 3
if os.environ.get("PROFILE"):
    for mode, env in MODES:
        r = subprocess.run([cli, "run", "--import", frames[0], "develop.negative", "preset=Portra 800", "app.export", f"path={work}/p-{mode}.jpg", "percent=100"],
                           env={**os.environ, **env, "LIGHTCRAFT_PROFILE": "1"}, capture_output=True, text=True)
        print(f"--- {mode}\n{r.stderr[-6000:]}")
sys.exit(0 if ok else "outputs differ beyond the bounds")
