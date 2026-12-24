#!/usr/bin/env bash
# Um navegador abre um filme MKV e o transmite para outros três na mesma sala; em outra, passa pelos
# caminhos em volta: arquivo próprio, outro filme, sala acabada e continuar de onde parou. Na última,
# o filme não tem o primeiro trecho.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
out=$root/.cache/out
work=$root/.cache/group-tests
port=27461
mkdir -p "$work"
film=$work/film.mkv
[ -f "$film" ] || ffmpeg -v error -y -f lavfi -i testsrc2=size=640x360:rate=24:duration=40 -f lavfi -i sine=duration=40 \
  -c:v libx264 -profile:v baseline -pix_fmt yuv420p -g 24 -c:a aac "$film"
for clip in testsrc2 smptebars; do
  [ -f "$work/$clip.mp4" ] || ffmpeg -v error -y -f lavfi -i "$clip=size=160x90:rate=12:duration=100" -f lavfi -i sine=duration=100 \
    -c:v libx264 -profile:v baseline -pix_fmt yuv420p -g 12 -c:a aac -movflags +faststart "$work/$clip.mp4"
done
"$out/relay" --listen "127.0.0.1:$((port + 1))" --ws-listen "127.0.0.1:$port" >/dev/null 2>&1 &
relay=$!
trap 'kill $relay' EXIT
sleep 0.5
status=0
for steps in group again hole; do
  films=("$film")
  [ "$steps" != again ] || films=("$work/testsrc2.mp4" "$work/smptebars.mp4")
  pids=()
  for browser in chrome firefox; do
    timeout 80 node "$here/$steps.mjs" "$browser" "$out/page" "ws://127.0.0.1:$port/relay" "" "$work" "${films[@]}" >"$work/$steps-$browser.log" 2>&1 &
    pids+=($!)
  done
  for pid in "${pids[@]}"; do wait "$pid" || status=1; done
  for browser in chrome firefox; do
    echo "== $steps $browser"
    cat "$work/$steps-$browser.log"
  done
done
exit $status
