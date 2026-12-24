#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
out=$root/.cache/out
work=$root/.cache/web-tests
film=$work/film.mkv
mkdir -p "$work" "$root/.cache/app-tests"
if [ ! -f "$film" ]; then
  printf '1\n00:00:00,500 --> 00:00:09,500\nLegenda embutida SRT inicio\n\n2\n00:00:10,500 --> 00:00:19,500\nLegenda embutida SRT meio\n' >"$work/pt.srt"
  printf '[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,20\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.50,0:00:09.50,Default,,0,0,0,,{\\an8\\i1}Embedded ASS start\\NSecond line\nDialogue: 0,0:00:10.50,0:00:19.50,Default,,0,0,0,,{\\b1}Embedded ASS middle\n' >"$work/en.ass"
  ffmpeg -v error -y -f lavfi -i testsrc2=size=640x360:rate=24 -f lavfi -i sine=frequency=440:sample_rate=48000 \
    -f lavfi -i sine=frequency=880:sample_rate=48000 -i "$work/pt.srt" -i "$work/en.ass" \
    -map 0:v -map 1:a -map 2:a -map 3:s -map 4:s -t 20 -c:v libx264 -profile:v baseline -pix_fmt yuv420p -g 24 \
    -c:a ac3 -metadata:s:a:0 language=por -metadata:s:a:1 language=eng -disposition:a:1 0 \
    -c:s:0 subrip -metadata:s:s:0 language=por -c:s:1 ass -metadata:s:s:1 language=eng "$film"
fi
own=$work/own.mkv
[ -f "$own" ] || ffmpeg -v error -y -f lavfi -i testsrc2=size=640x360:rate=24:duration=40 -f lavfi -i sine=duration=40 \
  -c:v libx264 -profile:v baseline -pix_fmt yuv420p -g 24 -c:a aac "$own"
bash "$here/episodes-films.sh" "$root/.cache/episodes"
[ -n "${SKIP_BUILD:-}" ] || bash "$root/scripts/build-web.sh" "$out/page"
status=0
port=47431
for steps in web group queue host; do
  script=web
  films=("$film")
  [ "$steps" != queue ] || films=("$root/.cache/episodes/Show E1.mkv" "$root/.cache/episodes/Show E2.mkv")
  [ "$steps" != host ] || { script=host; films=("$own"); }
  pids=()
  for browser in firefox chrome; do
    timeout 100 bash "$root/scripts/headless.sh" python3 "$here/$script.py" "$root" "${films[0]}" "$port" "$browser" "$steps" "${films[@]:1}" \
      >"$root/.cache/app-tests/$steps-$browser.log" 2>&1 &
    pids+=($!)
    port=$((port + 1))
  done
  for pid in "${pids[@]}"; do wait "$pid" || status=1; done
  for browser in firefox chrome; do
    echo "== $steps $browser"
    cat "$root/.cache/app-tests/$steps-$browser.log"
  done
done
exit $status
