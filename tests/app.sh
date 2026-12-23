#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
source "$root/scripts/blood-tools.sh" app
work=$root/.cache/player-tests
mkdir -p "$work"
[ -f "$work/clip.mkv" ] || ffmpeg -v error -y -f lavfi -i testsrc2=size=320x180:rate=25:duration=8 \
  -f lavfi -i sine=duration=8 -c:v libx264 -g 25 -c:a aac "$work/clip.mkv"
if [ -z "${SKIP_BUILD:-}" ]; then
  (cd "$root/blood" && blood build relay.main -o "$root/.cache/out/relay" </dev/null &&
    blood build app.main -o "$root/.cache/out/app" </dev/null)
fi
episodes=$root/.cache/episodes
bash "$here/episodes-films.sh" "$episodes"
mkdir -p "$root/.cache/app-tests"
status=0
port=47391
turn() {
  local pids=() names=()
  while [ $# -gt 0 ]; do
    local name=$1 script=$2 film=$3 more=$4
    shift 4
    timeout 80 bash "$root/scripts/headless.sh" python3 "$here/$script.py" "$root" "$film" "$port" $more >"$root/.cache/app-tests/$name.log" 2>&1 &
    pids+=($!)
    names+=("$name")
    port=$((port + 1))
  done
  for pid in "${pids[@]}"; do wait "$pid" || status=1; done
  for name in "${names[@]}"; do
    echo "== $name"
    cat "$root/.cache/app-tests/$name.log"
  done
}
turn app app "$work/clip.mkv" "" stream stream "$work/clip.mkv" ""
turn episodes episodes "$episodes/Show E1.mkv" "" episodes-stream episodes "$episodes/Show E1.mkv" stream
exit $status
