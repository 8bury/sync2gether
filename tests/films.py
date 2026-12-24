"""usage: films.py web|kitchen FOLDER TOOL FILM[=ORIGINAL]...: checks the parts of each film against the film itself or the one it was made from."""
import array, collections, json, operator, os, shutil, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

kind, work, tool, films = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4:]
SLACK = 0.0035
FRAME = 1024 / 48000
CLIPPED = FRAME / 4
DRIFT = 48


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


def samples(path, stream, *filters):
    run = subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-copyts", "-i", path, "-map", f"0:{stream}", *filters, "-ac", "1", "-f", "s16le", "-"], capture_output=True, timeout=120)
    return array.array("h", run.stdout)


def compare_sound(film, stream, first, whole, heard):
    times = [at for at, _, _ in heard]
    twice = [n for n, (a, b) in enumerate(zip(times, times[1:])) if abs(a - b) < 0.001]
    if any(abs(at / FRAME - round(at / FRAME)) > 0.1 for at in times):
        return "sound leaves the frame grid"
    kept = [round(at / FRAME) for n, at in enumerate(times) if n not in twice]
    if kept[0] not in (-1, 0) or kept != list(range(kept[0], kept[0] + len(kept))):
        return "sound has holes"
    single = whole + ".once.mp4"
    drop = "+".join(f"eq(n\\,{n})" for n in twice) or "0"
    call("ffmpeg", "-nostdin", "-v", "error", "-y", "-i", whole, "-map", "0:1", "-c", "copy", "-bsf:a", f"noise=drop='{drop}'", single)
    want = samples(film, stream, "-af", f"atrim=start={first},aresample=48000,aresample=async=1:first_pts={round(first * 48000)},aformat=channel_layouts=stereo")
    have = samples(single, 0)
    if len(have) < len(want) - 2048:
        return f"sound ends after {len(have) / 48000:.3f} s of {len(want) / 48000:.3f}"
    loud = max(map(abs, want), default=0)
    worst = (0, 0)
    for at in range(2400, min(len(want), len(have)) - 4800, 2400):
        window = want[at:at + 2400:5]
        level = max(sum(map(abs, window)), loud * len(window) * 0.05, 1)
        off = min(sum(map(abs, map(operator.sub, window, have[at + lag:at + lag + 2400:5]))) for lag in range(-DRIFT, DRIFT + 1, 4))
        worst = max(worst, (off / level, at / 48000))
    if worst[0] > 0.2:
        return f"sound differs from the film by {worst[0]:.2f} at {worst[1]:.3f} s"
    return None


def top_boxes(blob):
    at, out = 0, []
    while at + 8 <= len(blob):
        size = int.from_bytes(blob[at:at + 4], "big")
        if size < 8 or at + size > len(blob):
            break
        out.append(blob[at + 4:at + 8])
        at += size
    return out


def pieces(name, parts, durations, bad):
    for i, part in enumerate(parts):
        kinds = top_boxes(part)
        if not kinds or any(kind not in (b"moof", b"mdat") for kind in kinds):
            bad.append(f"{name}: segment {i} has boxes {[kind.decode(errors='replace') for kind in kinds[:6]]}")
            continue
        moofs, mdats = kinds.count(b"moof"), kinds.count(b"mdat")
        if moofs != mdats or kinds[0] != b"moof" or kinds[-1] != b"mdat":
            bad.append(f"{name}: segment {i} has {moofs} moofs and {mdats} mdats")
            continue
        if moofs < (1 if durations[i] <= 750 else 2):
            bad.append(f"{name}: segment {i} of {durations[i]} ms came in {moofs} piece(s)")


def judge(film, folder, said):
    bad = []
    facts = {line.split(" ")[0]: line.split(" ", 1)[1] for line in said.splitlines() if line.split(" ")[0] in ("mse", "keys", "mkv-keys", "mp4-keys", "refused")}
    said_lines = said.splitlines()
    texts = [line for line in said_lines if line.startswith("text ")]
    chunks = [line for line in said_lines if line.startswith("chunk ")]
    if len(chunks) < len(texts):
        bad.append(f"{len(chunks)} sets of cues for {len(texts)} text tracks")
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
    durations = [int.from_bytes(index[at + 8:at + 12], "big") for at in range(4, len(index), 12)]
    _, whole, _ = call("ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", film)
    try:
        known = float(whole.strip() or 0)
    except ValueError:
        known = 0
    if kind == "kitchen" and starts and known > 0:
        end = max(at for at, _, _ in stored[video]) - first
        reached = (starts[-1] + durations[-1]) / 1000
        if abs(reached - end) > 0.5:
            bad.append(f"the index ends at {reached:.3f} s of {end:.3f} s")
    for track in [255] + list(range(len(mse["audio_tracks"]))):
        name = f"track {track}"
        parts = []
        for i in range(mse["segments"]):
            try:
                parts.append(open(f"{folder}/segment-{track}-{i}", "rb").read())
            except FileNotFoundError:
                bad.append(f"{name}: no segment {i}")
        if track == 255:
            pieces(name, parts, durations, bad)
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
            want = [(at - first, h) for at, h, _ in stored[source] if at - first >= -CLIPPED - SLACK]
            have = [(at, h) for at, h, _ in heard]
            if len(have) < len(want) and want[0][0] < SLACK - CLIPPED:
                want = want[1:]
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
            wrong = compare_sound(film, sounds[track], first, whole, heard)
            if wrong:
                bad.append(f"{name}: {wrong}")
        _, _, err = call("ffmpeg", "-nostdin", "-v", "error", "-i", whole, "-map", "0:a", "-f", "null", "-")
        ordered = all(a[0] <= b[0] for a, b in zip(stored[source], stored[source][1:]))
        if err and copied and ordered:
            bad.append(f"{name}: sound: {err.strip()[:160]}")
    return facts, bad


def attempt(given):
    film, _, original = given.partition("=")
    name = os.path.basename(film)
    folder = f"{work}/{name}"
    shutil.rmtree(folder, ignore_errors=True)
    os.makedirs(folder)
    code, said, err = call(*([tool, "--film", film, folder] if kind == "web" else [tool, film, folder]))
    if code:
        return name, [f"exit {code}: {err.strip()[-200:]}"]
    try:
        _, bad = judge(original or film, folder, said)
    except Exception as error:
        return name, [f"{type(error).__name__}: {error}"]
    if not bad:
        shutil.rmtree(folder)
    return name, bad


failed = 0
with ThreadPoolExecutor(4) as pool:
    for name, bad in pool.map(attempt, films):
        for line in bad:
            print(f"{name}: {line}")
        failed += bool(bad)
print(f"films: {len(films) - failed} of {len(films)} good")
sys.exit(failed > 0)
