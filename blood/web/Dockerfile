# Página do navegador em Blood. Contexto de build: a raiz do repositório.
#   docker build -f blood/web/Dockerfile -t sync2gether-web-blood .
# Serve os arquivos estáticos e repassa /relay para RELAY_UPSTREAM (host:porta do
# WebSocket do relay, por exemplo sync2gether-relay:8080).
FROM debian:13-slim AS build
RUN apt-get update \
    && apt-get install -y --no-install-recommends clang lld libc6-dev git curl ca-certificates
WORKDIR /src
COPY . .
RUN bash blood/web/build.sh /out

FROM caddy:2.10.0-alpine
COPY web/Caddyfile /etc/caddy/Caddyfile
COPY --from=build /out /srv
USER 65534:65534
EXPOSE 8080/tcp
ENV RELAY_UPSTREAM=sync2gether-relay:8080 XDG_DATA_HOME=/tmp XDG_CONFIG_HOME=/tmp
