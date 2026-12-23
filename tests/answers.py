import gzip, json, math, os, subprocess, sys

tool, saved, work = sys.argv[1:4]
with gzip.open(saved, "rt") as file:
    cases = [line.split() for line in file]
os.makedirs(work, exist_ok=True)
asked = os.path.join(work, "cases.txt")
with open(asked, "w") as file:
    for kind, raw, _ in cases:
        file.write(f"{kind} {'' if raw == '-' else raw}\n")
run = subprocess.run([tool, asked], capture_output=True, text=True, timeout=60)
answers = run.stdout.split("\n")[:-1]


def close(x, y):
    if isinstance(x, float) and isinstance(y, float):
        return abs(x - y) <= abs(math.ulp(x)) * 2
    if isinstance(x, dict) and isinstance(y, dict):
        return list(x) == list(y) and all(close(x[k], y[k]) for k in x)
    if isinstance(x, list) and isinstance(y, list):
        return len(x) == len(y) and all(map(close, x, y))
    return type(x) is type(y) and x == y


def same(x, y):
    if x == y:
        return True
    try:
        x, y = (bytes.fromhex(v).decode().split(" ", 1) for v in (x, y))
        return x[0] == y[0] and close(json.loads(x[1]), json.loads(y[1]))
    except (ValueError, IndexError):
        return False


wrong = [(kind, raw, expected, got) for (kind, raw, expected), got in zip(cases, answers) if not same("" if expected == "-" else expected, got)]
for kind, raw, expected, got in sorted(wrong, key=lambda each: len(each[1]))[:8]:
    print(kind, *(bytes.fromhex("" if text == "-" else text)[:400] for text in (raw, expected, got)), sep="\n  ")
palette = next(bytes.fromhex(got).decode() for (kind, _, _), got in zip(cases, answers) if kind == "css")
page = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../web/static/tokens.css")
with open(page) as file:
    if file.read() != palette:
        sys.exit("web/static/tokens.css não corresponde a blood/room/theme.blood")
print(f"answers: {len(cases) - len(wrong)} of {len(cases)} as recorded")
sys.exit(bool(wrong) or run.returncode != 0 or len(answers) != len(cases))
