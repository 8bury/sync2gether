#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-$root/.cache/out/page}
relay_url=${SYNC2GETHER_WEB_RELAY_URL:-}
source "$root/scripts/blood-tools.sh"
case $relay_url in
  '' | ws://* | wss://*) ;;
  *) echo "SYNC2GETHER_WEB_RELAY_URL precisa começar com ws:// ou wss://" >&2; exit 2 ;;
esac
if [[ $relay_url == *[\"\\\']* ]]; then
  echo "SYNC2GETHER_WEB_RELAY_URL contém caracteres inválidos" >&2
  exit 2
fi
mkdir -p "$out/pkg" "$out/fonts"
(cd "$root/blood" && blood build web --target wasm32-unknown-unknown --emit cdylib -o "$out/pkg/sync2gether_web.wasm" </dev/null)
chmod 644 "$out/pkg/sync2gether_web.wasm"
cp "$root"/blood/web/js/* "$out/pkg/"
cp "$root"/web/static/*.html "$root"/web/static/*.css "$root"/web/static/*.js "$out/"
cp "$root"/assets/fonts/Geist-Regular.ttf "$root"/assets/fonts/Geist-Medium.ttf \
  "$root"/assets/fonts/GeistMono-Regular.ttf "$root"/assets/fonts/LICENSE "$out/fonts/"
printf 'export const RELAY_URL = "%s";\n' "$relay_url" > "$out/config.js"
echo "Página gerada em $out"
