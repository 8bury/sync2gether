#!/usr/bin/env bash
# Uso: tests/episodes-films.sh PASTA: gera dois episódios sintéticos e as cópias do convidado, com outros nomes.
set -euo pipefail
out=$1
[ ! -f "$out/guest/second.mkv" ] || exit 0
mkdir -p "$out/guest"
printf '1\n00:00:00,000 --> 00:00:14,000\nSecond episode\n' >"$out/second.srt"
ffmpeg -v error -y -f lavfi -i testsrc2=size=640x360:rate=24 -f lavfi -i sine=frequency=440:sample_rate=48000 -t 12 \
  -c:v libx264 -pix_fmt yuv420p -g 24 -c:a ac3 "$out/Show E1.mkv"
ffmpeg -v error -y -f lavfi -i smptehdbars=size=640x360:rate=24 -f lavfi -i sine=frequency=660:sample_rate=48000 -i "$out/second.srt" -t 14 \
  -c:v libx264 -pix_fmt yuv420p -g 24 -c:a ac3 -c:s subrip "$out/Show E2.mkv"
cp "$out/Show E1.mkv" "$out/guest/first.mkv"
cp "$out/Show E2.mkv" "$out/guest/second.mkv"
