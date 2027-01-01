#!/bin/sh
# Install only the converted weights. The Apple Silicon build links llmlip directly.
set -eu
if [ "$(uname -sm)" != "Darwin arm64" ]; then
    echo "MACE Metal requires an Apple Silicon Mac." >&2
    exit 1
fi
root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
model=${RESHIKI_MACE_MODEL:-"$HOME/Library/Application Support/org.reshiki.ReShiki/mlip-models/mace_mp0b_runtime.e3rs"}
if [ ! -f "$model/manifest.toml" ]; then
    RESHIKI_MACE_MODEL="$model" "$root/native/mace/prepare-model.sh"
fi
echo "Model directory: $model"
