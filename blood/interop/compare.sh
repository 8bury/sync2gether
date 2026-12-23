#!/usr/bin/env bash
# usage: compare.sh: builds both versions and compares the core and the remuxer
set -eu
cd "$(dirname "$0")/.."
work=../.cache/compare; mkdir -p "$work" ../.cache/out ../.cache/laced
export CARGO_TARGET_DIR=$PWD/../.cache/interop/target
(cd interop && cargo gc build --release --quiet) & rust=$!
blood build compare.main -o ../.cache/out/compare </dev/null
wait $rust
bin=$CARGO_TARGET_DIR/release; mine=../.cache/out/compare
interop/clips.sh ../.cache/clips
for kind in 1 2 3; do
    python3 interop/lace.py ../.cache/clips/av1-mp3.mkv ../.cache/laced/mp3-$kind.mkv $kind 4
    python3 interop/lace.py ../.cache/clips/h264-main.mkv ../.cache/laced/aac-$kind.mkv $kind 8
done
"$bin/remux" --each ../.cache/clips/* ../.cache/laced/* > "$work/remux-rust.txt" 2>/dev/null
"$mine" --each ../.cache/clips/* ../.cache/laced/* > "$work/remux-blood.txt"
cmp "$work/remux-rust.txt" "$work/remux-blood.txt"
echo "remux: $(wc -l < "$work/remux-blood.txt") lines equal"
python3 interop/compare.py "$bin/compare" "$mine" "$work" "${1:-1}"
python3 interop/damage.py "$bin/remux" "$mine" ../.cache/clips ../.cache/damage 1000 "${1:-1}"
