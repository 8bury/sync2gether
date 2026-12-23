#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
sides=${SIDES:-both}
tree=$root/.cache/rooms-tests/tree-$sides
export BLOOD_TALKER=${BLOOD_TALKER:-$root/.cache/out/talker}
export CARGO_TARGET_DIR=$root/.cache/relay-tests/target
source "$root/scripts/blood-tools.sh"
[ -n "${SKIP_BLOOD_BUILD:-}" ] || (cd "$root/blood" && blood build talker.main -o "$BLOOD_TALKER" </dev/null)
mkdir -p "$tree"
git -C "$root" archive HEAD | tar -x -C "$tree" --exclude=./blood
python3 "$here/rooms_shim.py" "$tree" "$sides"
cd "$tree"
suites=(network relay web web_host)
cargo gc test --locked --jobs "${JOBS:-6}" $(printf -- '--test %s ' "${suites[@]}") --no-run
status=0
pids=()
for suite in "${suites[@]}"; do
  cargo test --locked --test "$suite" "$@" > "$tree/../$sides-$suite.log" 2>&1 &
  pids+=($!)
done
for pid in "${pids[@]}"; do wait "$pid" || status=1; done
for suite in "${suites[@]}"; do
  echo "== $sides $suite"
  grep -E '^test |^test result|panicked|^error' "$tree/../$sides-$suite.log" || true
done
exit $status
