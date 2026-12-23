#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out=$root/.cache/out
port=${PAGE_PORT:-47411}
[ -n "${SKIP_BLOOD_BUILD:-}" ] || bash "$root/blood/web/build.sh" "$out/page"
[ -d "$out/page-rust" ] || (cd "$root" && bash scripts/build-web.sh "$out/page-rust")
"$out/relay" --listen "127.0.0.1:$((port + 1))" --ws-listen "127.0.0.1:$port" >/dev/null 2>&1 &
relay=$!
trap 'kill $relay' EXIT
sleep 0.5
node "$here/page.mjs" "$out/page" "$out/page-rust" "$root/.cache/kitchen-tests" "$out/compare" &
calls=$!
status=0
node "$here/pages.mjs" "$out/page" "$out/page-rust" "ws://127.0.0.1:$port/relay" || status=1
wait $calls || status=1
exit $status
