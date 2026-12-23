#!/usr/bin/env bash
# Verifica e testa todos os pacotes do workspace Blood e gera os executáveis.
# O compilador cancela execuções simultâneas, então os passos são sequenciais.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
source scripts/blood-tools.sh app
mkdir -p .cache/out
root=$PWD
cd blood
for package in room link remux secure rtc video relay words peer net desk player dialog jobs screens stream kitchen page app web talker trial compare; do
  blood check "$package" </dev/null
  if compgen -G "$package/*_tests.blood" >/dev/null; then
    echo "== $package"
    blood test "$package" </dev/null
  fi
done
blood build relay.main -o "$root/.cache/out/relay" </dev/null
blood build app.main -o "$root/.cache/out/app" </dev/null
bash web/build.sh "$root/.cache/out/page"
