import json, os, socket, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pointer import Pointer

root, clip = sys.argv[1], sys.argv[2]
port = int(sys.argv[3])
out = os.path.join(root, ".cache", "app-tests", str(port))
env = dict(os.environ, SYNC2GETHER_AUDIO_OUTPUT="null", XDG_CONFIG_HOME=os.path.join(out, "config"), XDG_CACHE_HOME=os.path.join(out, "cache"))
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


def listens(place):
    host, number = place.rsplit(":", 1)
    with socket.socket() as probe:
        return probe.connect_ex((host, int(number))) == 0


def start_relay(*more):
    os.makedirs(out, exist_ok=True)
    command = [f"{root}/.cache/out/relay", "--listen", f"127.0.0.1:{port}", *more]
    relay = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    end = time.monotonic() + 5
    while not all(listens(place) for place in command[2::2]):
        if relay.poll() is not None or time.monotonic() > end:
            raise SystemExit("FAILED: the relay did not start")
        time.sleep(0.05)
    return relay


def copied():
    return subprocess.run(["wl-paste", "-n"], capture_output=True, text=True, timeout=3).stdout


INVITE, START = (430, 495), (397, 505)
QUEUE_INVITE, QUEUE_START = (430, 407), (397, 417)


def invite(mouse, at=INVITE):
    for _ in range(12):
        time.sleep(0.4)
        mouse.click(*at)
        code = copied().strip()
        if code.count("-") == 2:
            return code
    raise SystemExit("FAILED: no invite")


def finish(relay):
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
    return codes
