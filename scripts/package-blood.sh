#!/usr/bin/env bash
# Compila e empacota a versão Blood. Execute dentro da distribuição de destino.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

kind=${1:?Uso: bash scripts/package-blood.sh arch|deb [build|pack]}
step=${2:-all}
version=$(sed -n 's/^.*VERSION[^"]*"\([0-9][^"]*\)".*$/\1/p' blood/app/*.blood | head -1)
library=/usr/lib/sync2gether
output=$PWD/target/dist-blood
work=$PWD/target/packaging-blood/$kind
binary=$PWD/target/packaging-blood/sync2gether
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

case "$kind" in
  arch)
    [[ ${version//-/} == "$(sed -n 's/^pkgver=//p' packaging/blood/PKGBUILD)" ]]
    install -m755 "$binary" "$tools_wgpu_home/lib/libwgpu_native.so" "$work/"
    install -m644 "$tools_wgpu_home/LICENSE" "$work/wgpu-native.LICENSE"
    install -m644 "$desktop" packaging/blood/PKGBUILD "$work/"
    (cd "$work" && PKGDEST="$output" makepkg --force --nodeps)
    ;;
  deb)
    root=$work/sync2gether
    rm -rf "$root"
    mkdir -p "$root/DEBIAN" "$work/debian"
    install -Dm755 "$binary" "$root/usr/bin/sync2gether"
    install -Dm755 "$tools_wgpu_home/lib/libwgpu_native.so" "$root$library/libwgpu_native.so"
    install -Dm644 "$tools_wgpu_home/LICENSE" "$root/usr/share/doc/sync2gether/wgpu-native.LICENSE"
    for file in "$tools_channel_home"/lib/libdatachannel.so*; do
      [[ -L $file ]] || install -Dm755 "$file" "$root$library/$(objdump -p "$file" | awk '/SONAME/ { print $2 }')"
    done
    install -Dm644 "$tools_channel_home/LICENSE" "$root/usr/share/doc/sync2gether/libdatachannel.LICENSE"
    install -Dm644 "$desktop" "$root/usr/share/applications/sync2gether.desktop"
    strip --strip-unneeded "$root$library"/*.so*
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
Depends: $needed, libmpv2, libvulkan1, mesa-vulkan-drivers | vulkan-icd, fonts-dejavu-core | fonts-noto-core, xdg-desktop-portal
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
