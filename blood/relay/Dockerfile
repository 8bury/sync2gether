# Relay do sync2gether em Blood. Contexto de build: a raiz do repositório.
#   docker build -f blood/relay/Dockerfile -t sync2gether-relay-blood .
# O binário é estático e roda sem shell, como usuário sem privilégios. O TLS do
# Blood não é indicado para produção: termine TLS num proxy à frente do relay.
FROM debian:13-slim AS build
RUN apt-get update \
    && apt-get install -y --no-install-recommends clang lld libc6-dev git curl ca-certificates
WORKDIR /src
COPY . .
RUN printf '#!/bin/sh\nexec clang -static-pie -Wno-unused-command-line-argument "$@"\n' > /clang-static \
    && chmod +x /clang-static \
    && bash -c 'set -euo pipefail; source scripts/blood-tools.sh; cd blood; BLOOD_CC=/clang-static BLOOD_CPU=generic blood build relay.main -o /sync2gether-relay </dev/null' \
    && /sync2gether-relay --help

FROM scratch
COPY --from=build /sync2gether-relay /sync2gether-relay
USER 65534:65534
EXPOSE 7843/tcp 8080/tcp
ENV RELAY_LISTEN=0.0.0.0:7843
ENTRYPOINT ["/sync2gether-relay"]
