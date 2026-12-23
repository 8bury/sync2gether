#!/usr/bin/env bash
# Uso: tests/films.sh [SEMENTE]: confere com o próprio filme as partes geradas de cada filme sintético e abre filmes danificados
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
tool=$root/.cache/out/compare
source "$root/scripts/blood-tools.sh"
[ -n "${SKIP_BUILD:-}" ] || (cd "$root/blood" && blood build compare.main -o "$tool" </dev/null)
cd "$root/.cache"
mkdir -p laced
pairs=()
bash "$here/clips.sh" clips
for kind in 1 2 3; do
  python3 "$here/lace.py" clips/av1-mp3.mkv "laced/mp3-$kind.mkv" $kind 4
  python3 "$here/lace.py" clips/h264-main.mkv "laced/aac-$kind.mkv" $kind 8
  pairs+=("laced/mp3-$kind.mkv=clips/av1-mp3.mkv" "laced/aac-$kind.mkv=clips/h264-main.mkv")
done
python3 "$here/films.py" web films-web "$tool" clips/* "${pairs[@]}"
python3 "$here/damage.py" "$tool" clips damage 1000 "${1:-1}"
