#!/usr/bin/env bash
# Uso: tests/relay.sh [IMAGEM]: sobe a imagem do relay com um certificado de teste e abre salas por TLS
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
image=${1:-sync2gether-relay}
port=${RELAY_PORT:-47443}
certs=$(mktemp -d)
name=sync2gether-relay-test-$$
finish() {
  docker rm -f "$name" >/dev/null 2>&1 || true
  rm -rf "$certs"
}
trap finish EXIT
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 -subj /CN=localhost \
  -addext subjectAltName=DNS:localhost -keyout "$certs/privkey.pem" -out "$certs/fullchain.pem" 2>/dev/null
chmod 755 "$certs"
chmod 644 "$certs"/*
docker run -d --name "$name" --network host -v "$certs:/certs:ro" \
  -e RELAY_LISTEN="127.0.0.1:$port" -e RELAY_INNER_LISTEN="127.0.0.1:$((port + 1))" \
  -e RELAY_TLS_CERT=/certs/fullchain.pem -e RELAY_TLS_KEY=/certs/privkey.pem "$image" >/dev/null
if ! python3 "$here/relay.py" "$port" "$certs/fullchain.pem"; then
  docker logs "$name"
  exit 1
fi
docker stop -t 8 "$name" >/dev/null
code=$(docker inspect -f '{{.State.ExitCode}}' "$name")
[ "$code" = 0 ] || { echo "FAILED exit $code"; exit 1; }
echo 'ok the relay stops cleanly'
