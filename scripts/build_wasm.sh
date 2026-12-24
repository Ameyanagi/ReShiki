#!/usr/bin/env bash
# Build the default npm packages: the headless browser library (crates/web) into
# packages/headless/dist/wasm, and the browser editor (the app itself, for
# wasm32) with its Web Worker for heavy jobs (crates/web-worker) into
# packages/editor/dist/{editor,worker}. Each package holds only its own modules.
#
# Installs the wasm-bindgen CLI that matches Cargo.lock and a pinned binaryen
# release (for wasm-opt) under the target directory, so no global tools are
# needed. Pass --test to run the package tests afterwards. Only web previews
# set RESHIKI_BROWSER_XTB=true to build packages/xtb/dist separately.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}
packages=$root/packages

version=$(awk '$0 == "name = \"wasm-bindgen\"" { getline; gsub(/"/, "", $3); print $3 }' \
  "$root/Cargo.lock")
bindgen=$target/tools/bin/wasm-bindgen
if [[ ! -x $bindgen || "$("$bindgen" --version)" != "wasm-bindgen $version" ]]; then
  CARGO_TARGET_DIR=$target/tools-build cargo install wasm-bindgen-cli \
    --version "$version" --locked --root "$target/tools"
  rm -rf "$target/tools-build"
fi

binaryen=version_123
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) platform=arm64-macos ;;
  Darwin-x86_64) platform=x86_64-macos ;;
  Linux-x86_64) platform=x86_64-linux ;;
  Linux-aarch64) platform=aarch64-linux ;;
  *) echo "No binaryen release for $(uname -s) $(uname -m)" >&2 && exit 1 ;;
esac
wasm_opt=$target/tools/binaryen-$binaryen/bin/wasm-opt
if [[ ! -x $wasm_opt ]]; then
  archive=binaryen-$binaryen-$platform.tar.gz
  url=https://github.com/WebAssembly/binaryen/releases/download/$binaryen/$archive
  mkdir -p "$target/tools"
  (
    cd "$target/tools"
    curl -fsSLO "$url"
    curl -fsSL "$url.sha256" | shasum -a 256 -c -
    tar xzf "$archive"
    rm "$archive"
  )
fi

# Size over speed, as one optimized unit. Only this build uses these settings.
export CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true \
  CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_PANIC=abort \
  CARGO_PROFILE_RELEASE_DEBUG=false CARGO_PROFILE_RELEASE_STRIP=true
cargo build --manifest-path "$root/Cargo.toml" -p reshiki-web -p reshiki -p reshiki-web-worker \
  --lib --bin reshiki \
  --target wasm32-unknown-unknown --release --locked

rm -rf "$packages/headless/dist" "$packages/editor/dist" "$packages/xtb/dist"
# The features are those Rust enables by default for wasm32-unknown-unknown.
modules=(reshiki_web:headless/dist/wasm reshiki:editor/dist/editor \
  reshiki_web_worker:editor/dist/worker)
if [[ ${RESHIKI_BROWSER_XTB:-false} == true ]]; then
  # Keep this invocation separate. Cargo otherwise unifies the engine feature
  # with the editor's protocol-only dependency.
  cargo build --manifest-path "$root/Cargo.toml" -p reshiki-xtb-web --features engine \
    --lib --target wasm32-unknown-unknown --release --locked
  modules+=(reshiki_xtb_web:xtb/dist)
fi
for module in "${modules[@]}"; do
  name=${module%%:*}
  out=$packages/${module##*:}
  "$bindgen" --target web --out-dir "$out" "$target/wasm32-unknown-unknown/release/$name.wasm"
  wasm=$out/${name}_bg.wasm
  features=(--enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext
    --enable-mutable-globals --enable-reference-types --enable-multivalue)
  # Only the optional numerical engine contains SIMD instructions.
  if [[ $name == reshiki_xtb_web ]]; then
    features+=(--enable-simd)
  fi
  "$wasm_opt" -Os --strip-debug --strip-producers "${features[@]}" "$wasm" -o "$wasm"
done
# Standalone frame and worker modules for embed(), which bundlers copy as assets.
bun "$packages/editor/scripts/build-frame.mjs"

# Each package carries the same license texts and notices as the desktop release.
metadata=$(mktemp)
trap 'rm -f "$metadata"' EXIT
cargo metadata --manifest-path "$root/Cargo.toml" --format-version 1 --locked > "$metadata"
uv run --no-project --isolated --python 3.12 python -c '
import json, sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
from license_notices import write_notices
write_notices(Path(sys.argv[2]), Path(sys.argv[3]), json.loads(Path(sys.argv[4]).read_text()))
' "$root/scripts" "$root" "$packages/headless/dist/licenses" "$metadata"
cp -R "$packages/headless/dist/licenses" "$packages/editor/dist/licenses"

if [[ ${RESHIKI_BROWSER_XTB:-false} == true ]]; then
  out=$packages/xtb/dist
  cp "$packages/xtb/src/"{index.js,index.d.ts,worker.js} "$out/"
  uv run --no-project --isolated --python 3.12 python "$root/scripts/license_notices.py" \
    --manifest-path "$root/crates/xtb-web/Cargo.toml" --target wasm32-unknown-unknown \
    --features engine --destination "$out/licenses"
  node "$root/scripts/prepare_browser_xtb.mjs" --local
  node "$root/scripts/check_browser_xtb.mjs"
fi

for module in "${modules[@]}"; do
  wasm=$packages/${module##*:}/${module%%:*}_bg.wasm
  raw=$(wc -c < "$wasm" | tr -d ' ')
  zipped=$(gzip -9c "$wasm" | wc -c | tr -d ' ')
  echo "$(basename "$wasm"): $raw bytes, $zipped gzip -9"
done

if [[ ${1:-} == --test ]]; then
  (cd "$packages/headless" && bun test)
  (cd "$packages/editor" && bun test)
  (cd "$packages/xtb" && bun test)
fi
