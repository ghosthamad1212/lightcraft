"""Drives a --control build through the film flow, screenshotting each screen."""
import json, os, socket, subprocess, sys, time

roll, shots, out = sys.argv[1], sys.argv[2], sys.argv[3]
s = socket.create_connection(("127.0.0.1", 7980), timeout=90)
f = s.makefile("rw")

def req(method, params=None, show=True):
    f.write(json.dumps({"id": 1, "method": method, "params": params or {}}) + "\n")
    f.flush()
    r = json.loads(f.readline())
    if show:
        print(method, json.dumps(params or {})[:200], "->", json.dumps(r)[:600], flush=True)
    return r

def cmd(command, **params):
    return req("engine.execute", {"command": command, "params": params})

def shot(name, wait=5):
    time.sleep(wait)
    req("ui.screenshot", {"path": f"{shots}/{name}.png"})
    subprocess.run(["screencapture", "-x", f"{shots}/{name}-screen.png"])
    i = req("ui.inspect", show=False)
    json.dump(i, open(f"{shots}/{name}.json", "w"), indent=1)
    w = req("ui.widgets", show=False)
    json.dump(w, open(f"{shots}/{name}-widgets.json", "w"))

def widgets():
    return [w["id"] for w in req("ui.widgets", show=False).get("result", [])]

shot("01-empty", 8)
cmd("file.addPhotos", paths=[roll])
shot("02-import-review", 15)
req("ui.dialog.confirm")
shot("03-converted-grid", 30)
thumbs = [w for w in widgets() if w.startswith("thumb")]
print("thumbs", thumbs[:10])
if thumbs:
    req("ui.clickWidget", {"id": thumbs[0], "count": 2})
shot("04-film-screen", 15)
cmd("panel.negative")
shot("05-convert-negative-panel", 8)
print("panel widgets", widgets())
cmd("develop.set", control="negative.exposure", value=0.7)
shot("06-exposure-up", 8)
cmd("edit.undo")
cmd("photo.rotateRight")
shot("07-rotated", 8)
cmd("panel.crop")
shot("08-crop", 8)
cmd("panel.crop")
cmd("library.selectAll")
cmd("panel.negative")
shot("08b-all-selected", 8)
cmd("develop.set", control="negative.exposure", value=0.5)
for button in ["button:negative-syncRoll", "button:negative-match"]:
    req("ui.clickWidget", {"id": button})
    shot("08c-sync" if "sync" in button else "08d-match", 20)
    cmd("view.filmOnly", on=True)
cmd("dialog.export")
shot("09-export-dialog", 8)
i = req("ui.inspect", show=False)
print("dialog", json.dumps(i.get("result", {}).get("dialog"))[:1500])
req("ui.dialog.confirm")
time.sleep(60)
shot("10-after-export", 5)
req("app.quit")
