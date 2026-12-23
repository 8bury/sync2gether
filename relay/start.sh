#!/bin/sh
# Com certificado, o HAProxy atende em RELAY_LISTEN e o relay só escuta dentro do container.
set -eu
if [ -z "${RELAY_TLS_CERT:-}" ] && [ -z "${RELAY_TLS_KEY:-}" ]; then
  exec sync2gether-relay "$@"
fi
if [ -z "${RELAY_TLS_CERT:-}" ] || [ -z "${RELAY_TLS_KEY:-}" ]; then
  echo 'Informe RELAY_TLS_CERT e RELAY_TLS_KEY juntos.' >&2
  exit 2
fi
export PUBLIC_LISTEN="${RELAY_LISTEN:-0.0.0.0:7843}" INNER_LISTEN="${RELAY_INNER_LISTEN:-127.0.0.1:7844}"
haproxy -c -q -f /etc/sync2gether/haproxy.cfg
env -u RELAY_TLS_CERT -u RELAY_TLS_KEY RELAY_LISTEN="$INNER_LISTEN" RELAY_PROXY_PROTOCOL=1 sync2gether-relay "$@" &
relay=$!
haproxy -db -q -f /etc/sync2gether/haproxy.cfg &
proxy=$!
stopping=0
trap 'stopping=1; kill "$relay" "$proxy" 2>/dev/null || true' TERM INT
while kill -0 "$relay" 2>/dev/null && kill -0 "$proxy" 2>/dev/null; do
  sleep 1 &
  wait $! || true
done
kill "$relay" "$proxy" 2>/dev/null || true
wait "$relay" "$proxy" || true
[ "$stopping" = 1 ] || { echo 'O relay ou o proxy TLS parou.' >&2; exit 1; }
