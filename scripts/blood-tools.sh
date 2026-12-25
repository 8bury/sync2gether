# Uso: source scripts/blood-tools.sh [app]
# Põe no PATH o Blood fixado e, com "app", o wgpu-native e o libdatachannel, que é
# compilado aqui com o controle de velocidade de blood/rtc/steady.patch.
# Baixa para .cache/blood-tools o que faltar, sempre conferindo o conteúdo.
[[ -n ${BASH_VERSION:-} ]] || { echo 'Carregue scripts/blood-tools.sh pelo bash' >&2; return 1; }
blood_version=0.0.20
wgpu_version=v29.0.1.1
datachannel_version=v0.24.5
tools_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
tools_dir=$tools_root/.cache/blood-tools
tools_wgpu_home=$tools_dir/wgpu-$wgpu_version
tools_channel_patch=$tools_root/blood/rtc/steady.patch
tools_channel_home=$tools_dir/datachannel-$datachannel_version-$(sha256sum "$tools_channel_patch" | cut -c1-12)

tools_fetch() {
  local url=$1 sum=$2 file=$3
  if [[ ! -f $file ]] || ! echo "$sum  $file" | sha256sum -c --status; then
    curl --proto '=https' --tlsv1.2 -fsSL --retry 5 --retry-all-errors --max-time 300 -o "$file.part" "$url"
    echo "$sum  $file.part" | sha256sum -c --status || {
      echo "Conteúdo inesperado em $url" >&2
      return 1
    }
    mv "$file.part" "$file"
  fi
}

tools_compiler() {
  local name sum
  if [[ -x $HOME/.blood/toolchains/v$blood_version/blood ]]; then
    export PATH="$HOME/.blood/toolchains/v$blood_version:$PATH"
    return
  fi
  case "$(uname -sm)" in
    'Linux x86_64') name=linux-x86_64 sum=84c56ebaf9043debfb346ecb1e1463bfe58f95ad533884f2b26b890d7d7d91c7 ;;
    'Linux aarch64') name=linux-arm64 sum=0a743a752bc9577bb88f3b4a73ca159025f5397d893754c868adaec1799b280c ;;
    'Darwin arm64') name=macos-arm64 sum=37dc883a2d77a5331526331da3afc10ed796ebaae739c5d676e05614f3cd4d92 ;;
    *) echo "O Blood $blood_version não tem compilador pronto para $(uname -sm)" >&2; return 1 ;;
  esac
  local home=$tools_dir/blood-$blood_version
  if [[ ! -x $home/blood ]]; then
    tools_fetch "https://github.com/anomalyco/blood/releases/download/v$blood_version/blood-$blood_version-$name.tar.gz" \
      "$sum" "$tools_dir/blood-$blood_version-$name.tar.gz"
    rm -rf "$home.part"
    mkdir -p "$home.part"
    tar -xzf "$tools_dir/blood-$blood_version-$name.tar.gz" -C "$home.part" --no-same-owner
    local found
    found=$(find "$home.part" -maxdepth 2 -name blood -type f | head -1)
    [[ -n $found ]] || { echo 'Arquivo do Blood sem o compilador' >&2; return 1; }
    if [[ $(dirname "$found") == "$home.part" ]]; then
      mv "$home.part" "$home"
    else
      mv "$(dirname "$found")" "$home"
      rm -rf "$home.part"
    fi
  fi
  export PATH="$home:$PATH"
}

tools_wgpu() {
  [[ "$(uname -sm)" == 'Linux x86_64' ]] || { echo 'O app em Blood só é compilado em Linux x86_64' >&2; return 1; }
  local home=$tools_wgpu_home
  if [[ ! -f $home/lib/libwgpu_native.so ]]; then
    tools_fetch "https://github.com/gfx-rs/wgpu-native/releases/download/$wgpu_version/wgpu-linux-x86_64-release.zip" \
      95a4d90c071005a98d03eab348beaa6b07e16eb00d1dcdb9f8348f75eb97ec5a "$tools_dir/wgpu-$wgpu_version.zip"
    rm -rf "$home"
    mkdir -p "$home"
    python3 -I -m zipfile -e "$tools_dir/wgpu-$wgpu_version.zip" "$home"
  fi
  tools_fetch "https://raw.githubusercontent.com/gfx-rs/wgpu-native/$wgpu_version/LICENSE.MIT" \
    c7fea58d1cfe49634cd92e54fc10a9d871f4b275321a4cd8c09e449122caaeb4 "$home/LICENSE"
}

tools_datachannel() {
  local home=$tools_channel_home
  [[ -f $home/LICENSE ]] && return
  local source=$tools_dir/datachannel-source
  rm -rf "$source"
  git -c advice.detachedHead=false clone --quiet --depth 1 --branch "$datachannel_version" --recurse-submodules --shallow-submodules \
    https://github.com/paullouisageneau/libdatachannel.git "$source"
  [[ $(git -C "$source" rev-parse HEAD) == "$datachannel_commit" ]] || {
    echo "Commit inesperado no libdatachannel $datachannel_version" >&2
    return 1
  }
  git -C "$source/deps/usrsctp" apply "$tools_channel_patch" &&
    cmake -S "$source" -B "$source/build" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$home" \
      -DCMAKE_INSTALL_LIBDIR=lib -DNO_EXAMPLES=ON -DNO_TESTS=ON -DNO_WEBSOCKET=ON -DNO_MEDIA=ON -DBUILD_SHARED_LIBS=ON >/dev/null &&
    cmake --build "$source/build" -j"$(nproc)" >/dev/null &&
    cmake --install "$source/build" >/dev/null || {
    echo 'Não foi possível compilar o libdatachannel' >&2
    return 1
  }
  local part
  for part in LICENSE deps/usrsctp/LICENSE.md deps/libjuice/LICENSE deps/plog/LICENSE; do
    printf '%s\n\n' "== $part"
    cat "$source/$part"
    printf '\n'
  done >"$home/LICENSE.part"
  mv "$home/LICENSE.part" "$home/LICENSE"
  rm -rf "$source"
}

tools_linker() {
  local wgpu=$tools_wgpu_home channel=$tools_channel_home
  local rpath=${SYNC2GETHER_RPATH:-$wgpu/lib:$channel/lib}
  local flags="-I$wgpu/include -L$wgpu/lib -I$channel/include -L$channel/lib -Wl,-rpath,$rpath"
  local wrapper=$tools_dir/clang${SYNC2GETHER_RPATH:+-package}
  printf '#!/bin/sh\nexec %s %s -Wno-unused-command-line-argument "$@"\n' "${SYNC2GETHER_CLANG:-clang}" "$flags" >"$wrapper"
  chmod +x "$wrapper"
  export BLOOD_CC=$wrapper
}

datachannel_commit=443f6934d9007eb7076ab7825ba330f355fcbead
mkdir -p "$tools_dir"
if [[ ${1:-} != paths ]]; then
  tools_compiler
  (cd "$tools_root/blood" && blood pkg fetch </dev/null >/dev/null)
fi
if [[ ${1:-} == app ]]; then
  tools_wgpu
  tools_datachannel
  tools_linker
fi
