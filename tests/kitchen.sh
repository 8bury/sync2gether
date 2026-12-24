#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
films=$root/.cache/kitchen-tests
tool=$root/.cache/out/kitchen
source "$root/scripts/blood-tools.sh"
[ -n "${SKIP_BUILD:-}" ] || (cd "$root/blood" && blood build kitchen.check.main -o "$tool" </dev/null)
make_film() {
  local out=$films/$1
  shift
  [ -f "$out" ] || ffmpeg -v error -y "$@" "$out"
}
if [ ! -f "$films/short-ac3.mkv" ]; then
  mkdir -p "$films" "$root/.cache/kitchen-texts"
  texts=$root/.cache/kitchen-texts
  printf '1\r\n00:00:01,000 --> 00:00:04,000\r\n<i>Primeira fala</i>\r\n\r\n2\r\n00:00:06,000 --> 00:00:09,500\r\nSegunda fala\r\n' >"$texts/pt.srt"
  printf '[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,20\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:04.00,Default,,0,0,0,,{\\an8\\i1}First\\NSecond line\nDialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{\\p1}m 0 0 l 100 0\nDialogue: 0,0:00:06.50,0:00:09.50,Default,,0,0,0,,{\\b1}Third\n' >"$texts/en.ass"
  video=(-f lavfi -i "testsrc2=size=320x180:rate=24")
  low=(-f lavfi -i "sine=frequency=440:sample_rate=48000")
  high=(-f lavfi -i "sine=frequency=880:sample_rate=48000")
  h264=(-c:v libx264 -pix_fmt yuv420p -g 48)
  make_film two-ac3.mkv "${video[@]}" "${low[@]}" "${high[@]}" -map 0:v -map 1:a -map 2:a -t 12 "${h264[@]}" -c:a ac3 \
    -metadata:s:a:0 language=por -metadata:s:a:0 title=Portugues -metadata:s:a:1 language=eng -disposition:a:1 0 &
  make_film texts.mkv "${video[@]}" "${low[@]}" -i "$texts/pt.srt" -i "$texts/en.ass" -map 0:v -map 1:a -map 2:s -map 3:s -t 10 "${h264[@]}" \
    -c:a ac3 -c:s:0 subrip -c:s:1 ass -metadata:s:s:0 language=por -metadata:s:s:0 title=Falas -disposition:s:0 default &
  make_film aac-b-frames.mkv "${video[@]}" "${low[@]}" -t 14 "${h264[@]}" -bf 3 -c:a aac &
  make_film surround.mp4 "${video[@]}" "${low[@]}" -t 11 "${h264[@]}" -bf 3 -c:a ac3 -ac 6 &
  ntsc=(-f lavfi -i "testsrc2=size=320x180:rate=24000/1001")
  beeps=(-f lavfi -i "aevalsrc=0.7*sin(2*PI*1000*t)*lt(mod(t+0.5\\,1)\\,0.05):s=48000")
  make_film beeps-ac3.mkv "${ntsc[@]}" "${beeps[@]}" -t 13 "${h264[@]}" -bf 3 -c:a ac3 &
  make_film native.mp4 "${video[@]}" "${low[@]}" -t 4 "${h264[@]}" -c:a aac &
  make_film high10.mkv "${video[@]}" "${low[@]}" -t 4 -c:v libx264 -profile:v high10 -pix_fmt yuv420p10le -c:a aac &
  make_film unindexed.ts "${video[@]}" "${low[@]}" -t 9 "${h264[@]}" -c:a aac &
  make_film silent.mkv "${video[@]}" -t 9 "${h264[@]}" &
  make_film live.mkv "${video[@]}" "${low[@]}" -t 9 "${h264[@]}" -c:a aac -live 1 &
  wait
  make_film late-ac3.mkv -i "$films/beeps-ac3.mkv" -itsoffset 5.2 -i "$films/beeps-ac3.mkv" -map 0:v -map 1:a -t 13 -c copy
  make_film short-ac3.mkv -i "$films/beeps-ac3.mkv" -t 5 -i "$films/beeps-ac3.mkv" -map 0:v -map 1:a -c copy
fi
bash "$here/clips.sh" "$films"
python3 "$here/films.py" kitchen "$root/.cache/films-kitchen" "$tool" "$films"/*
