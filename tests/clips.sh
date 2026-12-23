#!/usr/bin/env bash
# usage: clips.sh DIR: synthetic films for the remux comparison
set -eu
mkdir -p "$1"; cd "$1"
video=(-f lavfi -i "testsrc2=size=320x180:rate=24"); tone=(-f lavfi -i "sine=frequency=440:sample_rate=48000"); high=(-f lavfi -i "sine=frequency=880:sample_rate=44100")
make() { local out=$1; shift; [ -s "$out" ] || ffmpeg -nostdin -hide_banner -loglevel error -y "$@" "$out"; }
x264=(-c:v libx264 -preset veryfast -threads 2 -pix_fmt yuv420p)
make h264-aac.mkv "${video[@]}" "${tone[@]}" -t 13 "${x264[@]}" -bf 3 -g 48 -c:a aac &
make h264-main.mkv "${video[@]}" "${high[@]}" -t 9 "${x264[@]}" -profile:v main -g 30 -c:a aac -ac 2 &
make tracks.mkv "${video[@]}" "${tone[@]}" "${high[@]}" "${tone[@]}" -map 0:v -map 1:a -map 2:a -map 3:a -t 9 "${x264[@]}" -g 48 -c:a:0 ac3 -c:a:1 aac -c:a:2 aac -metadata:s:a:1 language=por -metadata:s:a:1 "title=Português" -metadata:s:a:2 language=eng -disposition:a:0 0 -disposition:a:2 default &
make hevc-opus.mkv "${video[@]}" "${tone[@]}" -t 9 -c:v libx265 -preset ultrafast -x265-params log-level=error:pools=2 -g 48 -c:a libopus &
make vp9-opus.mkv "${video[@]}" "${tone[@]}" -t 6 -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -b:v 300k -g 48 -c:a libopus &
export SVT_LOG=1
make av1-mp3.mkv "${video[@]}" "${high[@]}" -t 6 -c:v libsvtav1 -preset 12 -g 48 -c:a libmp3lame &
make silent.mkv "${video[@]}" -t 9 "${x264[@]}" -profile:v baseline -g 24 &
make ac3-only.mkv "${video[@]}" "${tone[@]}" -t 5 "${x264[@]}" -c:a ac3 &
make ten-bit.mkv "${video[@]}" -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p10le &
make mpeg4.mkv "${video[@]}" -t 3 -c:v mpeg4 &
make audio-only.mkv "${tone[@]}" -t 3 -c:a aac &
make live.mkv "${video[@]}" "${tone[@]}" -t 13 "${x264[@]}" -g 48 -c:a aac -f matroska -live 1 &
make late.mkv -itsoffset 2 "${video[@]}" "${tone[@]}" -t 11 "${x264[@]}" -bf 2 -g 48 -c:a aac &
wait
make plain.mp4 "${video[@]}" "${tone[@]}" -t 9 "${x264[@]}" -bf 3 -g 48 -c:a aac &
make fast.mp4 "${video[@]}" -t 9 "${x264[@]}" -bf 0 -g 24 -movflags +faststart &
make every.mp4 "${video[@]}" -t 3 "${x264[@]}" -g 1 &
make fragmented.mp4 "${video[@]}" -t 5 "${x264[@]}" -movflags +frag_keyframe+empty_moov &
make late.mp4 -itsoffset 1.5 "${video[@]}" "${tone[@]}" -t 7 "${x264[@]}" -bf 2 -g 48 -c:a aac &
wait
