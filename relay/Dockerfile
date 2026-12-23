# Relay do sync2gether. Contexto de build: a raiz do repositório.
#   docker build -f relay/Dockerfile -t sync2gether-relay .
# Com RELAY_TLS_CERT e RELAY_TLS_KEY (arquivos PEM montados), o HAProxy da imagem
# termina o TLS e informa ao relay o endereço de cada cliente. Sem elas, só o relay
# roda, em TCP puro. Tudo roda como usuário sem privilégios.
# Para navegadores, defina RELAY_WS_LISTEN=0.0.0.0:8080 (atrás de um proxy HTTPS).
FROM debian:13-slim AS build
RUN apt-get update \
    && apt-get install -y --no-install-recommends clang lld libc6-dev git curl ca-certificates
WORKDIR /src
COPY . .
RUN printf '#!/bin/sh\nexec clang -static-pie -Wno-unused-command-line-argument "$@"\n' > /clang-static \
    && chmod +x /clang-static \
    && bash -c 'set -euo pipefail; source scripts/blood-tools.sh; cd blood; BLOOD_CC=/clang-static BLOOD_CPU=generic blood build relay.main -o /sync2gether-relay </dev/null' \
    && /sync2gether-relay --help

FROM haproxy:3.2-alpine
COPY --from=build /sync2gether-relay /usr/local/bin/sync2gether-relay
COPY relay/haproxy.cfg /etc/sync2gether/haproxy.cfg
COPY relay/start.sh /usr/local/bin/start-relay
USER 65534:65534
EXPOSE 7843/tcp 8080/tcp
ENV RELAY_LISTEN=0.0.0.0:7843
STOPSIGNAL SIGTERM
ENTRYPOINT ["/usr/local/bin/start-relay"]
