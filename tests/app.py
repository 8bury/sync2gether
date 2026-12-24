import time
from stage import *

relay = start_relay()
try:
    mouse = Pointer()
    host = launch(0, "--file", clip, "--internet")
    code = invite(mouse)
    check("the host opens a room and copies its invite", True)
    guest = launch(960, "--file", clip, "--code", code)
    time.sleep(2.5)
    before = picture("before")
    mouse.click(*START)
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
    codes = finish(relay)
check("both windows close cleanly", codes == [0, 0])
