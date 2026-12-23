#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
tree=$root/.cache/rooms-tests/tree-stream
export KITCHEN_FILMS=$root/.cache/kitchen-tests
export BLOOD_KITCHEN=${BLOOD_KITCHEN:-$root/.cache/out/kitchen}
export CARGO_TARGET_DIR=$root/.cache/relay-tests/target
source "$root/scripts/blood-tools.sh"
[ -n "${SKIP_BLOOD_BUILD:-}" ] || (cd "$root/blood" && blood build kitchen.check.main -o "$BLOOD_KITCHEN" </dev/null)
make_film() {
  local out=$KITCHEN_FILMS/$1
  shift
  [ -f "$out" ] || ffmpeg -v error -y "$@" "$out"
}
if [ ! -d "$KITCHEN_FILMS" ]; then
  mkdir -p "$KITCHEN_FILMS" "$root/.cache/kitchen-texts"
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
  make_film native.mp4 "${video[@]}" "${low[@]}" -t 4 "${h264[@]}" -c:a aac &
  make_film high10.mkv "${video[@]}" "${low[@]}" -t 4 -c:v libx264 -profile:v high10 -pix_fmt yuv420p10le -c:a aac &
  make_film unindexed.ts "${video[@]}" "${low[@]}" -t 9 "${h264[@]}" -c:a aac &
  make_film silent.mkv "${video[@]}" -t 9 "${h264[@]}" &
  wait
fi
bash "$here/clips.sh" "$KITCHEN_FILMS"
python3 "$here/films.py" kitchen "$root/.cache/films-kitchen" "$BLOOD_KITCHEN" - "$KITCHEN_FILMS"/*
mkdir -p "$tree"
git -C "$root" archive HEAD | tar -x -C "$tree" --exclude=./blood
cp "$here/kitchen_shim.rs" "$tree/tests/blood_kitchen.rs"
cd "$tree"
cargo gc test --locked --jobs "${JOBS:-6}" --test blood_kitchen -- --nocapture
