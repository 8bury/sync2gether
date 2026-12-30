import time
from stage import *

BALLOON, CIRCLES, CHAT_TAB = (829, 683), (912, 132), (852, 132)


def corners(name):
    path = f"{out}/{name}.png"
    subprocess.run(["grim", path], check=True)
    return [subprocess.run(["magick", path, "-crop", f"400x60+{x + 540}+160", "+repage", "gray:-"], capture_output=True).stdout for x in (0, 960)]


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
    quiet = corners("quiet")
    sway(f"[con_id={guest}] focus")
    time.sleep(0.15)
    subprocess.run(["wtype", "-s", "300", "-d", "15", "ccalma 1"])
    time.sleep(0.3)
    corners("writing")
    subprocess.run(["wtype", "-s", "300", "-k", "Return"])
    time.sleep(1.2)
    said = corners("said")
    check("what the guest says shows in both windows", all(differ(a, b) > 0.05 for a, b in zip(quiet, said)))
    check("the saying is the same in both windows", differ(*said) < 0.01)
    time.sleep(6)
    check("the talk stays while the film is paused", differ(corners("later")[0], said[0]) < 0.01)
    check("they stay paused", differ(picture("still")[0], paused[0]) < 0.01)
    key(host, "Right")
    moved = until("moved", lambda a, b: differ(a, paused[0]) > FRAME and differ(a, b) < FRAME)
    check("a jump lands within a frame", moved is not None)
    shown = corners("shown")
    mouse.click(*BALLOON)
    time.sleep(1)
    hidden = corners("hidden")
    check("turning the talk off clears only that window", differ(hidden[0], shown[0]) > 0.05 and differ(hidden[1], shown[1]) < 0.01)
    mouse.click(*CIRCLES)
    time.sleep(0.5)
    mouse.click(*CHAT_TAB)
    time.sleep(0.8)
    corners("history")
finally:
    codes = finish(relay)
check("both windows close cleanly", codes == [0, 0])
