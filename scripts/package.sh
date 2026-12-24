#!/usr/bin/env bash
# Compila e empacota o app. Execute dentro da distribuição de destino.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

kind=${1:?Uso: bash scripts/package.sh arch|deb [build|pack]}
step=${2:-all}
version=$(sed -n 's/^.*VERSION[^"]*"\([0-9][^"]*\)".*$/\1/p' blood/app/*.blood | head -1)
library=/usr/lib/sync2gether
output=$PWD/target/dist
work=$PWD/target/packaging/$kind
binary=$PWD/target/packaging/sync2gether
[[ -n $version && $(uname -m) == x86_64 ]]
mkdir -p "$output" "$work"

if [[ $step != pack ]]; then
  (
    export SYNC2GETHER_RPATH=$library
    source scripts/blood-tools.sh app
    cd blood
    BLOOD_CPU=x86-64 blood build app.main -o "$binary" </dev/null
  )
fi
[[ $step != build ]] || exit 0
source scripts/blood-tools.sh paths
desktop=packaging/sync2gether.desktop

# Copia para a pasta indicada as bibliotecas que vão no pacote, cada uma com o nome que o executável procura.
libraries() {
  local file
  install -Dm755 "$tools_wgpu_home/lib/libwgpu_native.so" "$1/libwgpu_native.so"
  for file in "$tools_channel_home"/lib/libdatachannel.so*; do
    [[ -L $file ]] || install -Dm755 "$file" "$1/$(objdump -p "$file" | awk '/SONAME/ { print $2 }')"
  done
  strip --strip-unneeded "$1"/*.so*
}

case "$kind" in
  arch)
    [[ ${version//-/} == "$(sed -n 's/^pkgver=//p' packaging/arch/PKGBUILD)" ]]
    rm -f "$work"/*.so*
    libraries "$work"
    install -m755 "$binary" "$work/"
    install -m644 "$tools_wgpu_home/LICENSE" "$work/wgpu-native.LICENSE"
    install -m644 "$tools_channel_home/LICENSE" "$work/libdatachannel.LICENSE"
    install -m644 "$desktop" packaging/arch/PKGBUILD "$work/"
    (cd "$work" && PKGDEST="$output" makepkg --force --nodeps)
    ;;
  deb)
    root=$work/sync2gether
    rm -rf "$root"
    mkdir -p "$root/DEBIAN" "$work/debian"
    install -Dm755 "$binary" "$root/usr/bin/sync2gether"
    libraries "$root$library"
    install -Dm644 "$tools_wgpu_home/LICENSE" "$root/usr/share/doc/sync2gether/wgpu-native.LICENSE"
    install -Dm644 "$tools_channel_home/LICENSE" "$root/usr/share/doc/sync2gether/libdatachannel.LICENSE"
    install -Dm644 "$desktop" "$root/usr/share/applications/sync2gether.desktop"
    printf 'Source: sync2gether\n\nPackage: sync2gether\nArchitecture: amd64\n' >"$work/debian/control"
    needed=$(cd "$work" && dpkg-shlibdeps -O --ignore-missing-info -lsync2gether"$library" \
      sync2gether/usr/bin/sync2gether sync2gether"$library"/*.so* | sed -n 's/^shlibs:Depends=//p')
    [[ -n $needed ]]
    size=$(du -sk "$root/usr" | cut -f1)
    cat > "$root/DEBIAN/control" <<EOF
Package: sync2gether
Version: ${version//-/\~}
Section: video
Priority: optional
Architecture: amd64
Maintainer: 8bury <8bury@users.noreply.github.com>
Installed-Size: $size
Depends: $needed, libmpv2, libvulkan1, mesa-vulkan-drivers | vulkan-icd, fonts-dejavu-core | fonts-noto-core, ca-certificates, xdg-desktop-portal
Recommends: ffmpeg, xdg-desktop-portal-gtk | xdg-desktop-portal-kde
Homepage: https://github.com/8bury/sync2gether
Description: Watch local movies in sync over the internet or LAN
 Two participants play identical local files using libmpv, with host-coordinated
 playback, room discovery and automatic guest reconnection.
EOF
    dpkg-deb --root-owner-group --build "$root" "$output/sync2gether_${version}_amd64.deb"
    ;;
  *) echo "Formato desconhecido: $kind" >&2; exit 1 ;;
esac
