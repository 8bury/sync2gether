import json, math, os, random, subprocess, sys

rust, blood, work = sys.argv[1:4]
rng = random.Random(int(sys.argv[4]) if len(sys.argv) > 4 else 1)
SDP = "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\na=fingerprint:sha-256 AA:BB\r\n"
HASH = "a" * 64
TEXTS = ["Filme.mkv", "", " ", "a/b", "ação ção", "\u202efilm", "x\u0085", "\u00a0nome\u00a0", "🎬 filme", "\u3000", "a\"b\\c\n", "\x7f", "a" * 1025, "É" * 20]
NUMBERS = [0, 1, 4.5, 1e21, 1e-7, 0.1, 123456789.125, 2 ** 53, -1, -0.0, 5e-324, 1.7976931348623157e308, 100.0, 2 ** 64 - 1, 3000, 0.30000000000000004]
IDS = [0, 1, 7, 255, 256, 65536, 2 ** 32, 2 ** 53 + 1, 2 ** 64 - 1]

def some(value): return rng.choice([None, value])
def media(): return {"hash": rng.choice([HASH, "A1" * 32, "zz" * 32, "ab"]), "bytes": rng.choice(IDS)}
def number(): return rng.choice(NUMBERS) if rng.random() < .5 else rng.random() * 10 ** rng.randint(-9, 20)
def text(): return rng.choice(TEXTS)
def flag(): return rng.random() < .5
def track(audio):
    t = {"index": rng.choice([0, 1, 255]), "language": some(text()), "title": some(text()), "codec": rng.choice(["ac3", "", "a b", "subrip"]), "default": flag()}
    if audio: t["channels"] = rng.choice([1, 2, 6])
    return t
def presence():
    return {"media": some(media()), "file_name": some(text()), "loading": flag(), "verification": some({"bytes": 2, "total": rng.choice([1, 2, 3])}),
            "ready": flag(), "blocked": flag(), "buffering": flag(), "ended": flag(), "duration": number(), "clock_ready": flag(), "rtt_ms": number(),
            "uncertainty_ms": number(), "playback": some({"position": number(), "host_ms": number(), "speed": rng.choice([.5, 1, 1.01, 2, 3]), "paused": flag(), "seeking": flag()}),
            "streaming": flag(), "stream_progress": some({"cached_bytes": 5, "total_bytes": rng.choice([4, 10]), "transfer_bps": 9, "link_bps": some(8), "buffered_ahead_bytes": 3,
            "reconnecting": flag(), "complete": flag(), "cached_ranges": [[rng.randint(0, 1000), rng.randint(0, 1001)] for _ in range(rng.randint(0, 3))]}),
            "web_guest": flag(), "web_stream": flag(), "web_remux": flag(), "web_host": flag(), "stream_invite": flag(), "webrtc_stream": flag()}
def answer():
    return {"id": rng.choice(IDS), "sdp": rng.choice([SDP, "v=0", SDP + "\0"]), "media": media(), "file_name": text(), "duration": number(), "chunk_size": rng.choice([1, 4096, 262144]),
            "hash_table_digest": HASH, "mse": some({"mime": rng.choice(["video/mp4; codecs=\"avc1.64001f\"", "audio/x"]), "duration": number(), "segments": rng.choice([0, 1, 100001]),
            "audio_tracks": [track(True) for _ in range(rng.randint(0, 2))], "default_audio": some(rng.choice([0, 1])), "audio_transcoded": flag()}),
            "subtitle_tracks": [track(False) for _ in range(rng.randint(0, 2))]}
def message():
    n = number
    return rng.choice([
        lambda: "Pending", lambda: "Rejected", lambda: "Busy", lambda: "Bye", lambda: "StreamRequest", lambda: "SubtitleClear",
        lambda: {"Discover": {"version": 5}}, lambda: {"RoomInfo": {"version": 5, "name": text(), "available": flag()}},
        lambda: {"JoinRequest": {"version": 5, "name": text()}}, lambda: {"Approved": {"version": 5, "token": text()}},
        lambda: {"Hello": {"version": 5, "key": text()}}, lambda: {"Welcome": {"version": 5}},
        lambda: {"Presence": presence()}, lambda: {"Request": rng.choice(["Play", "Pause", {"Seek": n()}])},
        lambda: {"State": {"revision": rng.choice(IDS), "position": n(), "paused": flag(), "waiting_buffer": flag(), "paused_by": some(rng.choice(["Host", "Guest"])), "host_ms": n(),
                 "transition": some({"id": 1, "position": n(), "resume": flag(), "start_at_ms": some(n())}), "host": presence(), "guest": presence()}},
        lambda: {rng.choice(["Prepared", "Armed", "Failed"]): {"id": rng.choice(IDS)}}, lambda: {"Ping": {"sent_ms": n()}},
        lambda: {"Pong": {"sent_ms": n(), "received_ms": n(), "sent_host_ms": n()}},
        lambda: {"StreamOffer": {"id": 1, "media": media(), "file_name": text(), "duration": n(), "chunk_size": rng.choice([4096, 1]), "hash_table_digest": HASH, "cert_fingerprint": HASH,
                 "candidates": rng.sample(["127.0.0.1:80", "[::1]:9", "x", "1.2.3.4", "1.2.3.4:70000", "[fe80::1%3]:5"], rng.randint(0, 2))}},
        lambda: {"StreamStop": {"id": 7, "ended": flag()}}, lambda: {"WebStreamOffer": {"id": rng.choice(IDS), "sdp": rng.choice([SDP, "v=0\r\n"])}},
        lambda: {"WebStreamAnswer": answer()},
        lambda: {"SubtitleChunk": {"id": 1, "name": text(), "index": rng.randint(0, 2), "total": rng.choice([0, 2, 300]), "data": text(), "track": some(3)}},
        lambda: {rng.choice(["SubtitleRequest", "SubtitleFailed"]): {"track": rng.choice([0, 255, 256])}}])()
def damage(value):
    if isinstance(value, dict) and value:
        key = rng.choice(list(value))
        action = rng.random()
        if action < .3: value.pop(key)
        elif action < .4: value["extra"] = 1
        elif action < .5: value[key] = rng.choice([None, "x", 3, [], {}, True, -1, 1.5])
        else: value[key] = damage(value[key])
    return value
def dumped(value):
    raw = json.dumps(value, ensure_ascii=flag(), indent=rng.choice([None, None, 1]))
    if rng.random() < .1 and raw:
        at = rng.randrange(len(raw)); raw = raw[:at] + rng.choice(["", ",", "}", "\"", "\\", "9", "\n"]) + raw[at + 1:]
    return raw.encode()

def stamp(): 
    ms = rng.randint(0, 9999)
    return rng.choice(["00:0%d:%02d,%03d" % (ms % 6, ms % 60, ms % 1000), "%d:%d.%d" % (ms % 70, ms % 70, ms % 10), "1:2", "+1:02:03.5", "00:00:-1,0", "100:00:00.00", "x"])
def cue_text(): return rng.choice(["Olá <i>mundo</i>", "{\\an8}Oi", "a & b < c", "<font color=\"red\">x</font>", "<b>sem fim", "linha -->", "&amp; &lt;", "", " ", "ação", "\ttab", "<>", "</i>", "x\0y", "a\x85b", "\u2028"])
def srt():
    out = ""
    for n in range(rng.randint(0, 5)):
        out += "%d\n%s%s%s%s\n" % (n + 1, stamp(), rng.choice([" --> ", "-->", " -> "]), stamp(), rng.choice(["", " align:start", "  X1:3 "]))
        out += "".join(cue_text() + "\n" for _ in range(rng.randint(0, 3))) + rng.choice(["\n", "\n\n", "", " \n"])
    out = rng.choice(["", "", "\ufeff", "WEBVTT\n\n", "WEBVTT", "WEBVTTX\n", "\n\n"]) + out
    return out.replace("\n", rng.choice(["\n", "\n", "\r\n", "\r"]))
def ass():
    pieces = ["{\\an8}", "{\\p1}", "{\\p0}", "m 0 0 l 1 1", "\\N", "\\n", "\\h", "\\x", "Olá", "&", "<b>", "}", ",", "{}", "{\\pos(1,2)}", "\\", " ", "{\\p", "}"]
    line = rng.choice(["Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,", "1,0,Default,,0,0,0,,", "", "Dialogue:x"]) + "".join(rng.choice(pieces) for _ in range(rng.randint(0, 8)))
    while line.count("{") and "}" not in line[line.rfind("{"):]: line += "}"
    return line
words = [w for w in ["gato", "lua", "agua", "GATO", "Água", "zzz", "alho", "amora"]]

cases = [("css", b"")]
for _ in range(6000): cases.append(("message", dumped(damage(message()) if flag() else message())))
for _ in range(600):
    cases.append(("request", dumped(damage(rng.choice([{"Host": {"version": 1, "room": some("4821"), "secret": "a" * 32}}, {"Join": {"version": 1, "room": "4821"}}, "Alive", {"Accept": {"version": 1, "room": "1", "secret": "b", "ticket": rng.choice(IDS)}}])))))
    cases.append(("reply", dumped(damage(rng.choice([{"Hosting": {"room": "4821"}}, {"Incoming": {"ticket": rng.choice(IDS)}}, "Paired", "Unknown", "Away", "Taken", "Limited", "Alive", {"Outdated": {"version": 2}}])))))
for _ in range(1500):
    cases.append(("code", rng.choice(["", " "]).encode() + (rng.choice(["-", " ", "--", " - ", ""]).join([str(rng.choice([1, 42, 4821, 123456, 10 ** 9])), rng.choice(words), rng.choice(words)][:rng.randint(1, 3)]) + rng.choice(["", " ", "-x"])).encode()))
    cases.append(("name", (text() + rng.choice(["", "\t", "ß", "é" * 30, "\u2066"])).encode()))
    raw = srt().encode()
    if rng.random() < .3: raw = srt().encode("cp1252", "ignore")
    cases.append(("vtt", raw)); cases.append(("srt", srt().encode())); cases.append(("ass", ass().encode()))
    cases.append(("shift", ("%d|%s" % (rng.choice([0, 1, 250, -250, -5000, 3600000, -99999999]), srt())).encode()))
    cases.append(("data", bytes(rng.choice([1, 2, 3, 4, 5, 6, 0, 255]) if i == 0 else rng.randrange(256) for i in range(rng.randint(0, 9)))))
    cases.append(("index", b"".join(rng.randint(0, 9).to_bytes(4, rng.choice(["big", "little"])) for _ in range(rng.randint(0, 6)))))
for n in [0, 1, 4095, 4096, 4097, 8192, 20000]: cases.append(("media", rng.randbytes(n)))
for n in [1, 100, 2000]: cases.append(("split", ("WEBVTT\n\n" + "00:01.000 --> 00:02.000\nação \"x\" \\ 🎬\n\n" * n).encode()))
cases += [("vtt", b"a" * (1024 * 1024 + 1)), ("vtt", b"\x80\x99\xff\n1\n")]

def same(x, y):
    if x == y: return True
    try: x, y = (json.loads(bytes.fromhex(v).decode().split(" ", 1)[1]) for v in (x, y))
    except (ValueError, IndexError): return False
    return close(x, y)
def close(x, y):
    if isinstance(x, float) and isinstance(y, float): return abs(x - y) <= abs(math.ulp(x)) * 2
    if isinstance(x, dict) and isinstance(y, dict): return list(x) == list(y) and all(close(x[k], y[k]) for k in x)
    if isinstance(x, list) and isinstance(y, list): return len(x) == len(y) and all(map(close, x, y))
    return type(x) is type(y) and x == y

path = os.path.join(work, "cases.txt")
with open(path, "w") as f:
    for kind, raw in cases: f.write(kind + " " + raw.hex() + "\n")
runs = [subprocess.Popen([program, path], stdout=open(os.path.join(work, name), "wb")) for program, name in ((rust, "rust.txt"), (blood, "blood.txt"))]
codes = [run.wait(timeout=60) for run in runs]
a, b = (open(os.path.join(work, name)).read().split("\n")[:-1] for name in ("rust.txt", "blood.txt"))
print("exit", codes, "answers", len(a), len(b), "of", len(cases))
bad = {}
seen = {}
for (kind, raw), x, y in zip(cases, a, b):
    seen.setdefault(kind, set()).add(x)
    if x[:8] != y[:8] or not same(x, y): bad.setdefault(kind, []).append((raw, bytes.fromhex(x), bytes.fromhex(y)))
for kind in seen:
    total = sum(1 for c in cases if c[0] == kind)
    print(f"{kind}: {total - len(bad.get(kind, []))}/{total} equal, {len(seen[kind])} distinct answers")
for kind, found in bad.items():
    for raw, x, y in sorted(found, key=lambda item: len(item[0]))[:4]: print("\n", kind, raw[:400], "\n  rust ", x[:400], "\n  blood", y[:400])
sys.exit(bool(bad) or any(codes) or len(a) != len(cases) or len(b) != len(cases))
