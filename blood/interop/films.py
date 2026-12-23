"""usage: films.py web|kitchen FOLDER BLOOD RUST FILM...: checks the parts of each film against the film itself."""
import collections, json, os, shutil, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

kind, work, blood, rust, films = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5:]
SLACK = 0.0035


def call(*command):
    run = subprocess.run(command, capture_output=True, timeout=120)
    return run.returncode, run.stdout.decode(errors="replace"), run.stderr.decode(errors="replace")


def packets(path):
    _, out, _ = call("ffprobe", "-v", "error", "-show_packets", "-show_streams", "-show_data_hash", "md5", "-of", "json", path)
    seen = json.loads(out or "{}")
    lists = collections.defaultdict(list)
    for p in seen.get("packets", []):
        if "pts_time" in p:
            lists[p["stream_index"]].append((float(p["pts_time"]), p["data_hash"], "K" in p["flags"]))
    return seen.get("streams", []), lists


def pictures(path, stream):
    _, out, err = call("ffmpeg", "-nostdin", "-v", "error", "-i", path, "-map", f"0:{stream}", "-fps_mode", "passthrough", "-f", "framehash", "-hash", "md5", "-")
    return [line.split(",")[-1].strip() for line in out.splitlines() if line and line[0] != "#"], err


def judge(film, folder, said):
    bad = []
    facts = {line.split(" ")[0]: line.split(" ", 1)[1] for line in said.splitlines() if line.split(" ")[0] in ("mse", "keys", "mkv-keys", "mp4-keys", "refused")}
    if "mse" not in facts:
        return facts, bad
    mse = json.loads(facts["mse"])
    streams, stored = packets(film)
    video = next(s["index"] for s in streams if s["codec_type"] == "video")
    sounds = [s["index"] for s in streams if s["codec_type"] == "audio"]
    keys = [at for at, _, key in stored[video] if key]
    first = keys[0]
    expected, _ = pictures(film, video)
    index = open(f"{folder}/index", "rb").read()
    starts = [int.from_bytes(index[at:at + 8], "big") for at in range(4, len(index), 12)]
    for track in [255] + list(range(len(mse["audio_tracks"]))):
        name = f"track {track}"
        parts = []
        for i in range(mse["segments"]):
            try:
                parts.append(open(f"{folder}/segment-{track}-{i}", "rb").read())
            except FileNotFoundError:
                bad.append(f"{name}: no segment {i}")
        try:
            init = open(f"{folder}/init-{track}", "rb").read()
        except FileNotFoundError:
            bad.append(f"{name}: no init")
            continue
        whole = f"{folder}/whole-{track}.mp4"
        open(whole, "wb").write(init + b"".join(parts))
        made, got = packets(whole)
        if len(made) != (1 if track == 255 else 2):
            bad.append(f"{name}: {len(made)} streams")
            continue
        if len(got[0]) < len([p for p in stored[video] if p[0] >= first]):
            bad.append(f"{name}: {len(got[0])} pictures of {len(stored[video])}")
        else:
            wanted = sorted(at - first for at, _, _ in stored[video] if at >= first)
            seen = sorted(at for at, _, _ in got[0])
            off = max(abs(a - b) for a, b in zip(wanted, seen))
            if off > SLACK:
                bad.append(f"{name}: pictures are up to {off:.3f} s off")
        shown, err = pictures(whole, 0)
        if shown != expected:
            bad.append(f"{name}: other pictures, {len(shown)} for {len(expected)}")
        if err:
            bad.append(f"{name}: {err.strip()[:160]}")
        if track == 255:
            continue
        heard = got[1]
        same = {h for _, h, _ in heard}
        source = max(sounds, key=lambda s: len(same & {h for _, h, _ in stored[s]}))
        copied = len(same & {h for _, h, _ in stored[source]}) > len(same) / 2
        if copied:
            want = [(at - first, h) for at, h, _ in stored[source] if at >= first - 0.1]
            have = [(at, h) for at, h, _ in heard]
            if [h for _, h in want] != [h for _, h in have]:
                lost = collections.Counter(h for _, h in want) - collections.Counter(h for _, h in have)
                more = collections.Counter(h for _, h in have) - collections.Counter(h for _, h in want)
                bad.append(f"{name}: {sum(lost.values())} of {len(want)} sound packets lost, {sum(more.values())} repeated or extra")
            else:
                off = max((abs(a - b) for (a, _), (b, _) in zip(want, have)), default=0)
                if off > SLACK:
                    bad.append(f"{name}: sound is up to {off:.3f} s off")
        else:
            for i, start in enumerate(starts):
                one = f"{folder}/one.mp4"
                open(one, "wb").write(init + parts[i])
                _, part = packets(one)
                until = starts[i + 1] / 1000 if i + 1 < len(starts) else max(at for at, _, _ in stored[video]) - first
                times = sorted(at for at, _, _ in part[1])
                last = stored[sounds[0]][-1][0] - first
                if not times or times[0] > start / 1000 + 0.005 or times[-1] + 0.022 < min(until, last) - 0.005:
                    bad.append(f"{name}: segment {i} has sound from {times[:1]} to {times[-1:]}, wanted {start / 1000} to {until}")
        _, _, err = call("ffmpeg", "-nostdin", "-v", "error", "-i", whole, "-map", "0:a", "-f", "null", "-")
        ordered = all(a[0] <= b[0] for a, b in zip(stored[source], stored[source][1:]))
        if err and copied and ordered:
            bad.append(f"{name}: sound: {err.strip()[:160]}")
    return facts, bad


def attempt(film):
    name = os.path.basename(film)
    out = {}
    for side, tool in (("blood", blood), ("rust", rust)):
        if tool == "-":
            continue
        folder = f"{work}/{name}-{side}"
        shutil.rmtree(folder, ignore_errors=True)
        os.makedirs(folder)
        command = [tool, "--film", film, folder] if kind == "web" and side == "blood" else [tool, film, folder]
        code, said, err = call(*command)
        if code:
            out[side] = {}, [f"exit {code}: {err.strip()[-200:]}"]
            continue
        try:
            out[side] = judge(film, folder, said)
        except Exception as error:
            out[side] = {}, [f"{type(error).__name__}: {error}"]
        if not out[side][1]:
            shutil.rmtree(folder)
    return name, out


def compare(ours, theirs):
    bad = []
    if ("refused" in ours) != ("refused" in theirs) or ours.get("refused") != theirs.get("refused"):
        bad.append(f"refusals differ: {ours.get('refused')} and {theirs.get('refused')} in Rust")
    listed = [theirs.get(k, "none") for k in ("mkv-keys", "mp4-keys")]
    known = next((json.loads(k) for k in listed if k != "none"), None)
    mine = None if ours.get("keys", "none") == "none" else json.loads(ours["keys"])
    if known is not None and (mine is None or len(mine) != len(known) or any(abs(a - b) > 0.0011 for a, b in zip(mine, known))):
        bad.append(f"keyframes differ: {mine and mine[:6]} and {known[:6]} in Rust")
    if "mse" in ours and "mse" in theirs:
        a, b = json.loads(ours["mse"]), json.loads(theirs["mse"])
        for key in ("segments", "audio_tracks", "default_audio", "audio_transcoded"):
            if a[key] != b[key]:
                bad.append(f"{key}: {a[key]} and {b[key]} in Rust")
        if abs(a["duration"] - b["duration"]) > 0.06:
            bad.append(f"duration: {a['duration']} and {b['duration']} in Rust")
        if a["mime"].replace("mp3", "mp4a.6b").lower() != b["mime"].lower():
            bad.append(f"mime: {a['mime']} and {b['mime']} in Rust")
    return bad


failed = 0
with ThreadPoolExecutor(4) as pool:
    for name, out in pool.map(attempt, films):
        facts, bad = out["blood"]
        for line in bad:
            print(f"{name}: {line}")
        failed += bool(bad)
        if "rust" in out:
            for line in out["rust"][1]:
                print(f"    {name}: Rust: {line}")
            for line in compare(facts, out["rust"][0]):
                print(f"  {name}: {line}")
print(f"films: {len(films) - failed} of {len(films)} good")
sys.exit(failed > 0)
