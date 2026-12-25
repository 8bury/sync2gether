#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
work=$root/.cache/player-tests
source "$root/scripts/blood-tools.sh" app
mkdir -p "$work"
[ -f "$work/clip.mkv" ] || ffmpeg -v error -y -f lavfi -i testsrc2=size=320x180:rate=25:duration=8 \
  -f lavfi -i sine=duration=8 -c:v libx264 -g 25 -c:a aac "$work/clip.mkv"
[ -f "$work/late.mkv" ] || ffmpeg -v error -y -itsoffset 1.4 -f lavfi -i testsrc2=size=320x180:rate=25:duration=5 \
  -f lavfi -i sine=duration=6 -c:v libx264 -g 25 -c:a aac "$work/late.mkv"
[ -f "$work/torn.mkv" ] || ffmpeg -v error -y -f lavfi -i testsrc2=size=320x180:rate=25:duration=10 \
  -f lavfi -i sine=duration=10 -vf "select='not(between(t,3.01,7))'" -fps_mode passthrough \
  -force_key_frames 7.04 -c:v libx264 -g 25 -c:a aac "$work/torn.mkv"
printf '1\n00:00:01,000 --> 00:00:07,000\noi\n' > "$work/clip.srt"
(cd "$root/blood" && blood build player.probe.main -o "$root/.cache/out/player-probe" </dev/null)
probe() {
  local name=$1 drawing=$2
  shift 2
  SYNC2GETHER_VIDEO_DRAWING=$drawing SYNC2GETHER_AUDIO_OUTPUT=null timeout 40 \
    "$root/.cache/out/player-probe" "$@" 2>&1 | sed "s/^/$name: /"
}
probe card auto "$work/clip.mkv" "$work/clip.srt" & card=$!
probe processor software "$work/clip.mkv" "$work/clip.srt" & processor=$!
probe holes software holes "$work/late.mkv" "$work/torn.mkv" & holes=$!
wait $card
wait $processor
wait $holes
