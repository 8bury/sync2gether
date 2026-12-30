#!/usr/bin/env bash
# Verifica e testa todos os pacotes do workspace Blood e gera os executáveis.
# O compilador cancela execuções simultâneas, então os passos são sequenciais.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
if grep -rnE '^[[:space:]]*(//|/\*)|[;{}][[:space:]]+//' blood --include='*.blood' --include='*.c' --include='*.h' --exclude-dir=vendor --exclude-dir=.blood; then
  echo 'O código não tem comentários. Expresse a intenção em nomes, tipos e testes.' >&2
  exit 1
fi
source scripts/blood-tools.sh app
mkdir -p .cache/out
root=$PWD
cd blood
for package in room link reel secure rtc relay words peer net desk player player.probe dialog jobs screens stream kitchen kitchen.check page app web compare; do
  blood check "$package" </dev/null
  if compgen -G "$package/*_tests.blood" >/dev/null; then
    echo "== $package"
    blood test "$package" </dev/null
  fi
done
blood build relay.main -o "$root/.cache/out/relay" </dev/null
blood build app.main -o "$root/.cache/out/app" </dev/null
blood build compare.main -o "$root/.cache/out/compare" </dev/null
cd "$root"
bash scripts/build-web.sh .cache/out/page
python3 tests/answers.py .cache/out/compare tests/saved/answers.txt.gz .cache/answers
