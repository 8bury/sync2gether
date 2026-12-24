import shutil, time
from stage import *

browser = sys.argv[4]
shutil.rmtree(os.path.join(out, "cache"), ignore_errors=True)
relay = start_relay("--ws-listen", f"127.0.0.1:{port + 20}")
where = os.path.dirname(os.path.abspath(__file__))
page = subprocess.Popen(["node", f"{where}/host.mjs", browser, f"{root}/.cache/out/page", f"ws://127.0.0.1:{port + 20}/relay", "", out, clip], stdout=subprocess.PIPE, text=True)
codes, guest = [], None


def film(name):
    picture(name)
    return subprocess.run(["magick", f"{out}/{name}.png", "-crop", "940x400+10+160", "+repage", "-resize", "25%", "gray:-"], capture_output=True).stdout


def moves(name):
    before = film(name)
    time.sleep(0.4)
    return differ(film(name), before) > 0.005


try:
    for line in page.stdout:
        print(line, end="", flush=True)
        if line.startswith("invite "):
            guest = launch(0, "--code", line.split()[1])
        if line.startswith("ok the app plays with it"):
            check("the picture moves in the app", moves("playing"))
        if line.startswith("ok the app follows the jump"):
            check("the picture still moves in the app", moves("jumped"))
            key(guest, "space")
        if line.startswith("ok the app pauses the browser"):
            time.sleep(0.5)
            check("the app stops too", not moves("paused"))
            key(guest, "space")
finally:
    codes = finish(relay)
    try:
        page.wait(20)
    except subprocess.TimeoutExpired:
        page.kill()
check(f"{browser} finishes every step", page.returncode == 0)
check("the app closes cleanly", codes == [0])
