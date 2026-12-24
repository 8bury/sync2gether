#!/usr/bin/env bash
# Confere as respostas da página com as gravadas em saved/ e duas páginas numa sala pelo relay.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
out=$root/.cache/out
port=${PAGE_PORT:-27411}
source "$root/scripts/blood-tools.sh"
if [ -z "${SKIP_BUILD:-}" ]; then
  (cd "$root/blood" && blood build relay.main -o "$out/relay" </dev/null && blood build compare.main -o "$out/compare" </dev/null)
  bash "$root/scripts/build-web.sh" "$out/page"
fi
bash "$here/clips.sh" "$root/.cache/clips"
"$out/relay" --listen "127.0.0.1:$((port + 1))" --ws-listen "127.0.0.1:$port" >/dev/null 2>&1 &
relay=$!
trap 'kill $relay' EXIT
sleep 0.5
node "$here/page.mjs" "$out/page" "$here/saved/page.json" "$root/.cache/clips" "$out/compare" &
calls=$!
status=0
node "$here/sittings.mjs" "$out/page" || status=1
node "$here/pages.mjs" "$out/page" "$here/saved/room.json" "ws://127.0.0.1:$port/relay" || status=1
wait $calls || status=1
exit $status
