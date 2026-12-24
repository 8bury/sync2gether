#!/usr/bin/env bash
# Um navegador abre um filme MKV e o transmite para outros três na mesma sala.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
out=$root/.cache/out
work=$root/.cache/group-tests
port=47461
mkdir -p "$work"
film=$work/film.mkv
[ -f "$film" ] || ffmpeg -v error -y -f lavfi -i testsrc2=size=640x360:rate=24:duration=40 -f lavfi -i sine=duration=40 \
  -c:v libx264 -profile:v baseline -pix_fmt yuv420p -g 24 -c:a aac "$film"
"$out/relay" --listen "127.0.0.1:$((port + 1))" --ws-listen "127.0.0.1:$port" >/dev/null 2>&1 &
relay=$!
trap 'kill $relay' EXIT
sleep 0.5
status=0
pids=()
for browser in chrome firefox; do
  timeout 80 node "$here/group.mjs" "$browser" "$out/page" "ws://127.0.0.1:$port/relay" "" "$work" "$film" >"$work/$browser.log" 2>&1 &
  pids+=($!)
done
for pid in "${pids[@]}"; do wait "$pid" || status=1; done
for browser in chrome firefox; do
  echo "== group $browser"
  cat "$work/$browser.log"
done
exit $status
