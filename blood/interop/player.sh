#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
work=$root/.cache/player-tests
source "$root/scripts/blood-tools.sh" app
mkdir -p "$work"
[ -f "$work/clip.mkv" ] || ffmpeg -v error -y -f lavfi -i testsrc2=size=320x180:rate=25:duration=8 \
  -f lavfi -i sine=duration=8 -c:v libx264 -g 25 -c:a aac "$work/clip.mkv"
printf '1\n00:00:01,000 --> 00:00:07,000\noi\n' > "$work/clip.srt"
(cd "$root/blood" && blood build player.probe.main -o "$root/.cache/out/player-probe" </dev/null)
for drawing in auto software; do
  SYNC2GETHER_VIDEO_DRAWING=$drawing SYNC2GETHER_AUDIO_OUTPUT=null timeout 40 \
    "$root/.cache/out/player-probe" "$work/clip.mkv" "$work/clip.srt"
done
