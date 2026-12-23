#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
export PATH=$HOME/.blood/bin:$PATH
work=$root/.cache/player-tests
mkdir -p "$work"
[ -f "$work/clip.mkv" ] || ffmpeg -v error -y -f lavfi -i testsrc2=size=320x180:rate=25:duration=8 \
  -f lavfi -i sine=duration=8 -c:v libx264 -g 25 -c:a aac "$work/clip.mkv"
if [ -z "${SKIP_BUILD:-}" ]; then
  (cd "$root/blood" && blood build relay.main -o "$root/.cache/out/relay" </dev/null &&
    BLOOD_CC=${BLOOD_CC:-$root/.cache/out/clang-wgpu} blood build app.main -o "$root/.cache/out/app" </dev/null)
fi
status=0
pids=()
port=47391
for script in app stream; do
  mkdir -p "$root/.cache/app-tests"
  timeout 50 bash "$root/scripts/headless.sh" python3 "$here/$script.py" "$root" "$work/clip.mkv" "$port" >"$root/.cache/app-tests/$script.log" 2>&1 &
  pids+=($!)
  port=$((port + 1))
done
for pid in "${pids[@]}"; do wait "$pid" || status=1; done
for script in app stream; do
  echo "== $script"
  cat "$root/.cache/app-tests/$script.log"
done
exit $status
