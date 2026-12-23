import os, random, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

blood, clips, work, count, seed = *sys.argv[1:4], int(sys.argv[4]), int(sys.argv[5])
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

def judge(job):
    n, name, raw = job
    path = os.path.join(work, f"{n}-{name}")
    with open(path, "wb") as f: f.write(raw)
    try: run = subprocess.run([blood, "--film", path], capture_output=True, timeout=10)
    except subprocess.TimeoutExpired: return f"{n}-{name}", "hang"
    if run.returncode: return f"{n}-{name}", f"ended with {run.returncode}"
    os.unlink(path)
    return f"{n}-{name}", "refused" if b"\nrefused" in run.stdout else "read"

jobs = ((n, name, damaged(sources[name])) for n, name in ((n, rng.choice(list(sources))) for n in range(count)))
totals = {}
with ThreadPoolExecutor(4) as pool:
    for name, verdict in pool.map(judge, jobs):
        totals[verdict] = totals.get(verdict, 0) + 1
        if verdict not in ("read", "refused"): print(name, verdict)
print("damage:", totals)
sys.exit(any(k not in ("read", "refused") for k in totals))
