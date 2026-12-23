import json, os, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pointer import Pointer

root, clip = sys.argv[1], sys.argv[2]
out = os.path.join(root, ".cache", "app-tests")
port = 47391
env = dict(os.environ, SYNC2GETHER_AUDIO_OUTPUT="null", XDG_CONFIG_HOME=os.path.join(out, "config"))
apps = []


def sway(*args):
    return subprocess.run(["swaymsg", *args], capture_output=True, text=True).stdout


def nodes(node):
    yield node
    for child in node.get("nodes", []) + node.get("floating_nodes", []):
        yield from nodes(child)


def launch(x, *args):
    log = open(f"{out}/app{len(apps)}.log", "w")
    app = subprocess.Popen([f"{root}/.cache/out/app", "--lang", "en", "--relay", f"127.0.0.1:{port}", *args], env=env, stdout=log, stderr=log)
    apps.append(app)
    for _ in range(200):
        found = [n for n in nodes(json.loads(sway("-t", "get_tree"))) if n.get("pid") == app.pid]
        if found:
            break
        time.sleep(0.05)
    else:
        raise SystemExit("FAILED: no window")
    sway(f'[con_id={found[0]["id"]}] move absolute position {x} 100')
    time.sleep(0.3)
    return found[0]["id"]


def key(window, name):
    sway(f"[con_id={window}] focus")
    time.sleep(0.15)
    subprocess.run(["wtype", "-s", "300", "-k", name])


def picture(name):
    path = f"{out}/{name}.png"
    subprocess.run(["grim", path], check=True)
    halves = []
    for x in (0, 960):
        halves.append(subprocess.run(["magick", path, "-crop", f"310x100+{x}+154", "+repage", "gray:-"], capture_output=True).stdout)
    return halves


FRAME = 0.03


def differ(a, b):
    return sum(abs(x - y) > 24 for x, y in zip(a, b)) / max(len(a), 1)


def check(what, ok):
    print(("ok " if ok else "FAILED ") + what, flush=True)
    if not ok:
        raise SystemExit(1)


def until(name, seen, limit=8.0):
    end = time.monotonic() + limit
    while time.monotonic() < end:
        halves = picture(name)
        if seen(*halves):
            return halves
        time.sleep(0.2)
    return None


os.makedirs(out, exist_ok=True)
relay = subprocess.Popen([f"{root}/.cache/out/relay", "--listen", f"127.0.0.1:{port}"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    mouse = Pointer()
    host = launch(0, "--file", clip, "--internet")
    time.sleep(0.7)
    mouse.click(480, 537)
    code = subprocess.run(["wl-paste", "-n"], capture_output=True, text=True, timeout=3).stdout
    check("the host opens a room and copies its code", code.count("-") == 2)
    guest = launch(960, "--file", clip, "--code", code)
    time.sleep(2.5)
    before = picture("before")
    mouse.click(480, 532)
    started = until("started", lambda a, b: differ(a, before[0]) > 0.3 and differ(b, before[1]) > 0.3)
    check("both play after the host starts", started is not None)
    time.sleep(1.5)
    key(guest, "space")
    time.sleep(0.8)
    paused = picture("paused")
    check("both stop within a frame when the guest pauses", differ(*paused) < FRAME)
    time.sleep(0.5)
    check("they stay paused", differ(picture("still")[0], paused[0]) < 0.01)
    key(host, "Right")
    moved = until("moved", lambda a, b: differ(a, paused[0]) > FRAME and differ(a, b) < FRAME)
    check("a jump lands within a frame", moved is not None)
finally:
    for app in apps:
        if app.poll() is None:
            sway(f"[pid={app.pid}] kill")
    codes = []
    for app in apps:
        try:
            codes.append(app.wait(5))
        except subprocess.TimeoutExpired:
            app.kill()
            codes.append("hung")
    relay.terminate()
    relay.wait()
check("both windows close cleanly", codes == [0, 0])
