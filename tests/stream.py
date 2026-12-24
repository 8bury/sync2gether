import shutil, time
from stage import *

shutil.rmtree(os.path.join(out, "cache"), ignore_errors=True)
relay = start_relay()
try:
    mouse = Pointer()
    host = launch(0, "--file", clip, "--internet")
    guest = launch(960, "--code", invite(mouse))
    time.sleep(4.5)
    kept = [os.path.join(where, name) for where, _, names in os.walk(os.path.join(out, "cache", "sync2gether")) for name in names if name == "data.bin"]
    check("the guest receives the same bytes without asking", len(kept) == 1 and open(kept[0], "rb").read() == open(clip, "rb").read())
    before = picture("before")
    mouse.click(*START)
    started = until("started", lambda a, b: differ(a, before[0]) > 0.3 and differ(b, before[1]) > 0.3)
    check("both play the streamed film", started is not None)
    time.sleep(1)
    key(guest, "space")
    time.sleep(0.8)
    check("both stop within a frame", differ(*picture("paused")) < FRAME)
finally:
    codes = finish(relay)
check("both windows close cleanly", codes == [0, 0])
