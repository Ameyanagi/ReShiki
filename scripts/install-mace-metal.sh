#!/bin/sh
# Install the optional companion for a local Apple Silicon source build.
set -eu
if [ "$(uname -sm)" != "Darwin arm64" ]; then
    echo "MACE Metal requires an Apple Silicon Mac." >&2
    exit 1
fi
root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-"$root/target"}
bin=${1:-"$target/release"}
model=${RESHIKI_MACE_MODEL:-"$HOME/Library/Application Support/org.reshiki.ReShiki/mlip-models/mace_mp0b_runtime.e3rs"}
if [ ! -f "$model/manifest.toml" ]; then
    RESHIKI_MACE_MODEL="$model" "$root/native/mace/prepare-model.sh"
fi
CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER=/usr/bin/clang cargo build \
    --locked --release --manifest-path "$root/native/mace/Cargo.toml" \
    --target-dir "$root/native/mace/target"
mkdir -p "$bin"
install -m 755 "$root/native/mace/target/release/reshiki-mace" "$bin/reshiki-mace"
echo "Installed $bin/reshiki-mace"
echo "Model directory: $model"
