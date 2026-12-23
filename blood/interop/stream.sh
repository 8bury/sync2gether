#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
tree=$root/.cache/rooms-tests/tree-stream
export BLOOD_CARRIER=${BLOOD_CARRIER:-$root/.cache/out/carrier}
export CARGO_TARGET_DIR=$root/.cache/relay-tests/target
source "$root/scripts/blood-tools.sh"
[ -n "${SKIP_BLOOD_BUILD:-}" ] || (cd "$root/blood" && blood build stream.probe.main -o "$BLOOD_CARRIER" </dev/null)
mkdir -p "$tree"
git -C "$root" archive HEAD | tar -x -C "$tree" --exclude=./blood
cp "$here/stream_shim.rs" "$tree/tests/blood_stream.rs"
cd "$tree"
cargo gc test --locked --jobs "${JOBS:-6}" --test blood_stream -- --nocapture
