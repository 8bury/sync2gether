import shutil, time
from stage import *

folder = os.path.dirname(clip)
films = ["--file", f"{folder}/Show E1.mkv", "--file", f"{folder}/Show E2.mkv"]
copies = ["--file", f"{folder}/guest/first.mkv", "--file", f"{folder}/guest/second.mkv"]
streams = sys.argv[4:] == ["stream"]
shutil.rmtree(os.path.join(out, "cache"), ignore_errors=True)
relay = start_relay()


def shifted(window, name):
    sway(f"[con_id={window}] focus")
    time.sleep(0.15)
    subprocess.run(["wtype", "-s", "300", "-M", "shift", "-k", name, "-m", "shift"])


def still(a, b, other):
    return differ(a, b) < FRAME and differ(a, other) > 0.3


try:
    mouse = Pointer()
    host = launch(0, *films, "--internet")
    time.sleep(0.9)
    mouse.click(480, 537)
    guest = launch(960, *([] if streams else copies), "--code", copied())
    time.sleep(2.5)
    picture("offered")
    if streams:
        mouse.click(1771, 418)
        time.sleep(2.5)
    before = picture("before")
    mouse.click(480, 695)
    first = until("started", lambda a, b: differ(a, before[0]) > 0.3 and differ(b, before[1]) > 0.3)
    check("both play the first episode", first is not None)
    time.sleep(2)
    key(host, "Right")
    time.sleep(3)
    end = picture("countdown")
    check("both wait on the last picture during the countdown", differ(*end) < FRAME)
    second = until("second", lambda a, b: still(a, b, end[0]), 14)
    check("the second episode starts by itself on both sides", second is not None)
    time.sleep(1.5)
    shifted(guest, "p")
    back = until("back", lambda a, b: differ(a, second[0]) > 0.3 and differ(b, second[1]) > 0.3)
    check("the guest takes both back to the first episode", back is not None)
    time.sleep(1.5)
    shifted(host, "n")
    again = until("again", lambda a, b: still(a, b, back[0]))
    check("the host takes both to the second again", again is not None)
finally:
    codes = finish(relay)
check("both windows close cleanly", codes == [0, 0])
