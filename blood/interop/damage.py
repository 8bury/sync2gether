import os, random, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

rust, blood, clips, work, count, seed = *sys.argv[1:5], int(sys.argv[5]), int(sys.argv[6])
rng = random.Random(seed)
os.makedirs(work, exist_ok=True)
sources = {name: open(os.path.join(clips, name), "rb").read() for name in sorted(os.listdir(clips))}

def damaged(raw):
    raw = bytearray(raw)
    spots = [i for mark in (b"\x1c\x53\xbb\x6b", b"\x11\x4d\x9b\x74", b"\x16\x54\xae\x6b", b"\x1f\x43\xb6\x75", b"moov", b"stbl", b"avcC", b"elst") for i in [raw.find(mark)] if i >= 0]
    for _ in range(rng.choice([1, 1, 2, 4, 12])):
        kind = rng.random()
        near = rng.choice(spots + [0]) + rng.randrange(600)
        at = min(near if rng.random() < .85 else rng.randrange(len(raw)), len(raw) - 1)
        if kind < .6: raw[at] = rng.choice([0, 1, 0x7f, 0x80, 0xff, 0xa3, 0xa1, rng.randrange(256), raw[at] ^ 1 << rng.randrange(8)])
        elif kind < .75: del raw[at:at + rng.randint(1, 9)]
        elif kind < .9: raw[at:at] = rng.randbytes(rng.randint(1, 9))
        else: del raw[rng.randrange(1, len(raw)):]
    return bytes(raw)

def answer(program, path):
    try: run = subprocess.run([program, "--each", path], capture_output=True, timeout=10)
    except subprocess.TimeoutExpired: return "hang", []
    return run.returncode, run.stdout.decode(errors="replace").splitlines()[1:]

def judge(job):
    n, name, raw = job
    path = os.path.join(work, f"{n}-{name}")
    with open(path, "wb") as f: f.write(raw)
    (ra, a), (rb, b) = answer(rust, path), answer(blood, path)
    if rb != 0: verdict = f"blood ended with {rb}"
    elif ra != 0 or "panicked" in a: verdict = "only rust broke"
    elif a == b: verdict = "same"
    else:
        pairs = [(x, y) for x, y in zip(a, b) if x != y and not (x.endswith(" none") or " failed: Falha" in x)]
        gave_up = bool(a) and a[-1].startswith("refused")
        if not pairs and (gave_up or len(a) == len(b)) or gave_up and pairs == [(a[-1], b[len(a) - 1])]: verdict = "blood reads more"
        else: verdict = "different\n   rust  %s\n   blood %s" % tuple(v[:300] for v in (pairs or [("(end)", "(more)")])[0])
    if verdict in ("same", "only rust broke", "blood reads more"): os.unlink(path)
    return f"{n}-{name}", verdict

jobs = ((n, name, damaged(sources[name])) for n, name in ((n, rng.choice(list(sources))) for n in range(count)))
totals = {}
with ThreadPoolExecutor(4) as pool:
    for name, verdict in pool.map(judge, jobs):
        head = verdict.split("\n")[0]
        totals[head] = totals.get(head, 0) + 1
        if head not in ("same", "only rust broke", "blood reads more") and totals[head] <= 6: print(name, verdict)
print(totals)
sys.exit(any(k.startswith("blood ended") for k in totals) or totals.get("different", 0) > count // 200)
