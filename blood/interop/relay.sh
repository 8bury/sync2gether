#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
tree=$root/.cache/relay-tests/tree
export BLOOD_RELAY=${BLOOD_RELAY:-$root/.cache/out/relay-trial}
export CARGO_TARGET_DIR=$root/.cache/relay-tests/target
source "$root/scripts/blood-tools.sh"
(cd "$root/blood" && blood build trial.main -o "$BLOOD_RELAY" </dev/null)
mkdir -p "$tree"
git -C "$root" archive HEAD | tar -x -C "$tree" --exclude=./blood
python3 "$here/relay_shim.py" "$tree"
cd "$tree"
cargo gc test --locked --jobs "${JOBS:-6}" --test relay --test web --test web_host "$@"
