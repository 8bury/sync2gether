import shutil, time
from stage import *

folder = os.path.dirname(clip)
films = ["--file", f"{folder}/Show E1.mkv", "--file", f"{folder}/Show E2.mkv"]
copies = ["--file", f"{folder}/guest/first.mkv", "--file", f"{folder}/guest/second.mkv"]
streams = sys.argv[4:] == ["stream"]
shutil.rmtree(os.path.join(out, "cache"), ignore_errors=True)
relay = start_relay()

ONE_FRAME = 0.12
PATIENCE = 15


def shifted(window, name):
    sway(f"[con_id={window}] focus")
    time.sleep(0.15)
    subprocess.run(["wtype", "-s", "300", "-M", "shift", "-k", name, "-m", "shift"])


COLOURS = {"first": (54, 183), "second": (102, 191)}


def shows(episode, *pictures):
    row = 95 * 310
    return all(abs(seen[row + x] - grey) < 12 for seen in pictures for x, grey in zip((60, 195), COLOURS[episode]))


try:
    mouse = Pointer()
    host = launch(0, *films, "--internet")
    code = invite(mouse, QUEUE_INVITE)
    guest = launch(960, *([] if streams else copies), "--code", code)
    time.sleep(4)
    mouse.click(*QUEUE_START)
    first = until("started", lambda a, b: shows("first", a, b))
    check("both play the first episode", first is not None)
    time.sleep(2)
    key(host, "Right")
    time.sleep(3)
    end = picture("countdown")
    check("both wait within a frame of the end during the countdown", differ(*end) < ONE_FRAME)
    second = until("second", lambda a, b: shows("second", a, b), PATIENCE + 10)
    check("the second episode starts by itself on both sides", second is not None)
    time.sleep(1.5)
    shifted(guest, "p")
    back = until("back", lambda a, b: shows("first", a, b), PATIENCE)
    check("the guest takes both back to the first episode", back is not None)
    time.sleep(1.5)
    shifted(host, "n")
    again = until("again", lambda a, b: shows("second", a, b), PATIENCE)
    check("the host takes both to the second again", again is not None)
finally:
    codes = finish(relay)
check("both windows close cleanly", codes == [0, 0])
