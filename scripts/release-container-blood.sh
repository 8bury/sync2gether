#!/usr/bin/env bash
# Verifica, compila, empacota, instala e abre a versão Blood num container Arch ou Ubuntu 24.04.
# SKIP_CHECKS=1 pula as verificações e só gera e testa o pacote.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
kind=${1:?Uso: bash scripts/release-container-blood.sh arch|deb}
skip=${SKIP_CHECKS:-0}

case "$kind" in
  arch)
    pacman -Syu --noconfirm --needed git clang lld python python-xlib curl mpv ffmpeg libdatachannel libsodium wayland \
      libxkbcommon libxcb harfbuzz fontconfig freetype2 libglvnd dbus vulkan-icd-loader vulkan-swrast ttf-dejavu xdg-desktop-portal \
      xorg-server-xvfb xorg-xauth pulseaudio
    ((skip)) || bash scripts/check-blood.sh
    id release-builder &>/dev/null || useradd --system --create-home release-builder
    bash scripts/package-blood.sh arch build
    chown -R release-builder target
    runuser -u release-builder -- bash scripts/package-blood.sh arch pack
    pacman -U --noconfirm target/dist-blood/sync2gether-*.pkg.tar.zst
    ;;
  deb)
    export DEBIAN_FRONTEND=noninteractive SYNC2GETHER_CLANG=clang-19
    apt-get update
    apt-get install -y --no-install-recommends -o Acquire::Retries=5 build-essential clang-19 lld-19 cmake curl ca-certificates \
      dpkg-dev git python3 python3-xlib libssl-dev libsodium-dev libwayland-dev libxkbcommon-dev libxcb1-dev \
      libxcb-randr0-dev libharfbuzz-dev libfontconfig-dev libfreetype-dev libdbus-1-dev libegl-dev libgles-dev libmpv-dev ffmpeg pulseaudio \
      pulseaudio-utils xvfb xauth
    ((skip)) || bash scripts/check-blood.sh
    bash scripts/package-blood.sh deb
    apt-get install -y ./target/dist-blood/sync2gether_*_amd64.deb
    ;;
  *) echo "Formato desconhecido: $kind" >&2; exit 1 ;;
esac

sync2gether --version
if ldd /usr/bin/sync2gether | grep 'not found'; then exit 1; fi
mkdir -p .cache
ffmpeg -hide_banner -loglevel error -y -f lavfi -i 'testsrc2=size=640x360:rate=30' \
  -f lavfi -i 'sine=frequency=440:sample_rate=48000' -t 5 -c:v mpeg4 -q:v 5 -c:a pcm_s16le .cache/player-gl-fixture.mkv
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET xvfb-run -a -s '-screen 0 1280x720x24' \
  bash scripts/with-test-audio.sh python3 scripts/test-installed.py
