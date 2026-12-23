#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
tree=$root/.cache/rooms-tests/tree-browser
export BLOOD_PAGE=$root/.cache/out/page
export CARGO_TARGET_DIR=$root/.cache/relay-tests/target
source "$root/scripts/blood-tools.sh"
[ -n "${SKIP_BLOOD_BUILD:-}" ] || bash "$root/blood/web/build.sh" "$BLOOD_PAGE"
mkdir -p "$tree"
git -C "$root" archive HEAD | tar -x -C "$tree" --exclude=./blood
cd "$tree"
cat > scripts/build-web.sh <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
mkdir -p target
rm -rf target/web
cp -r "$BLOOD_PAGE" target/web
EOF
sed -i "s/^cargo test --release/cargo gc test --jobs ${JOBS:-6}/" scripts/test-browser.sh
bash scripts/test-browser.sh "$@"
