import sys

def vint(raw, at, keep):
    width = 9 - raw[at].bit_length()
    value = int.from_bytes(raw[at:at + width], "big")
    return value if keep else value & (1 << 7 * width) - 1, at + width
def element(raw, at):
    kind, at = vint(raw, at, True)
    size, at = vint(raw, at, False)
    return kind, size, at
def coded(kind, body): return kind.to_bytes((kind.bit_length() + 7) // 8, "big") + (1 << 56 | len(body)).to_bytes(8, "big") + body
def size_vint(value):
    width = next(w for w in range(1, 9) if value < (1 << 7 * w) - 1)
    return (1 << 7 * width | value).to_bytes(width, "big")
def signed_vint(value):
    width = next(w for w in range(1, 9) if abs(value) < (1 << 7 * w - 1) - 1)
    return (1 << 7 * width | value + (1 << 7 * width - 1) - 1).to_bytes(width, "big")
def laced(frames, kind):
    head, sizes = frames[0][:3], [len(f) - 4 for f in frames]
    out = frames[0][:3] + bytes([frames[0][3] | kind << 1, len(frames) - 1])
    if kind == 1: out += b"".join(b"\xff" * (n // 255) + bytes([n % 255]) for n in sizes[:-1])
    if kind == 3: out += size_vint(sizes[0]) + b"".join(signed_vint(b - a) for a, b in zip(sizes[:-2], sizes[1:-1]))
    return out + b"".join(f[4:] for f in frames)

raw = open(sys.argv[1], "rb").read()
kind, group = int(sys.argv[3]), int(sys.argv[4])
_, size, at = element(raw, 0)
at += size
out = raw[:at]
_, size, at = element(raw, at)
body, end = b"", at + size
while at < end:
    start = at
    name, size, inner = element(raw, at)
    at = inner + size
    if name in (0x1549a966, 0x1654ae6b): body += raw[start:at]
    if name != 0x1f43b675: continue
    cluster, waiting = b"", []
    while inner < at:
        begin = inner
        name, size, data = element(raw, inner)
        inner = data + size
        if name == 0xa3 and raw[data] == 0x82:
            if kind == 2 and waiting and len(waiting[0]) != size:
                cluster += coded(0xa3, laced(waiting, 2) if len(waiting) > 1 else waiting[0]); waiting = []
            waiting.append(raw[data:inner])
            if len(waiting) == group: cluster += coded(0xa3, laced(waiting, kind)); waiting = []
        else:
            if name == 0xa0:
                for frame in waiting: cluster += coded(0xa3, frame)
                waiting = []
            cluster += raw[begin:inner]
    for frame in waiting: cluster += coded(0xa3, frame)
    body += coded(0x1f43b675, cluster)
open(sys.argv[2], "wb").write(out + coded(0x18538067, body))
