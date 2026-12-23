#!/usr/bin/env bash
# usage: compare.sh: builds both versions, compares the core and checks the parts made of each film
set -eu
cd "$(dirname "$0")/.."
source ../scripts/blood-tools.sh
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
python3 interop/films.py web "$work/films" "$mine" "$bin/remux" ../.cache/clips/* ../.cache/laced/*
python3 interop/compare.py "$bin/compare" "$mine" "$work" "${1:-1}"
python3 interop/damage.py "$mine" ../.cache/clips ../.cache/damage 1000 "${1:-1}"
