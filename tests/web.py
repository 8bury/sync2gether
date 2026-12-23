import shutil, time
from stage import *

name, steps, films = sys.argv[4], sys.argv[5], [clip, *sys.argv[6:]]
shutil.rmtree(os.path.join(out, "cache"), ignore_errors=True)
relay = start_relay("--ws-listen", f"127.0.0.1:{port + 20}")
codes = []
try:
    mouse = Pointer()
    host = launch(0, *[word for film in films for word in ("--file", film)], "--internet")
    code = ""
    for _ in range(12):
        time.sleep(0.4)
        mouse.click(480, 537)
        code = copied().strip()
        if code.count("-") == 2:
            break
    check("the app opens a room", code.count("-") == 2)
    where = os.path.dirname(os.path.abspath(__file__))
    ran = subprocess.run(["node", f"{where}/{steps}.mjs", name, f"{root}/.cache/out/page", f"ws://127.0.0.1:{port + 20}/relay", code.split("#")[-1], out])
    picture("last")
finally:
    codes = finish(relay)
check(f"{name} finishes every step", ran.returncode == 0)
check("the app closes cleanly", codes == [0])
