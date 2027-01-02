#!/bin/sh
# One-time conversion only. ReShiki inference has no Python dependency.
set -eu

model=${RESHIKI_MACE_MODEL:-"$HOME/Library/Application Support/org.reshiki.ReShiki/mlip-models/mace_mp0b_runtime.e3rs"}
case "$model" in /*) ;; *) model="$PWD/$model" ;; esac
if [ -e "$model" ]; then
    echo "Destination already exists: $model" >&2
    exit 1
fi
manifest=$(dirname "$0")/../../Cargo.toml
work=$(mktemp -d "${TMPDIR:-/tmp}/reshiki-mace.XXXXXXXX")
trap 'rm -rf "$work"' EXIT

uv venv --python 3.12 "$work/venv"
python="$work/venv/bin/python"
# Use the exact exporter from Cargo.lock, including its checkpoint inventory.
cargo metadata --locked --features mlip --filter-platform aarch64-apple-darwin --format-version 1 --manifest-path "$manifest" > "$work/metadata.json"
upstream=$("$python" -c '
import json, pathlib, sys
package = next(p for p in json.load(sys.stdin)["packages"] if p["name"] == "llmlip")
print(pathlib.Path(package["manifest_path"]).parents[2])
' < "$work/metadata.json")

cd "$work"
curl -fLsS --retry 3 -o medium.model \
    https://github.com/ACEsuit/mace-mp/releases/download/mace_mp_0b3/mace-mp-0b3-medium.model
echo '2f2be696351ac9e94fbe01cdfb6f017679acdbd2db7645209ef55fec9826b012  medium.model' | shasum -a 256 -c -
commit=4d2da09413ac1407f37cdbb6b81fa28e4c15655e
curl -fLsS --retry 3 -o mace.tar.gz "https://codeload.github.com/ACEsuit/mace/tar.gz/$commit"
echo '696ac4367ae0794342bf079455f68d8d71a657229a34129a11345e5407e940b6  mace.tar.gz' | shasum -a 256 -c -
tar -xzf mace.tar.gz
mv "mace-$commit" mace
echo "$commit" > mace.PINNED_COMMIT

uv pip install --python "$python" mace-torch==0.3.16 torch==2.8.0 e3nn==0.4.4 numpy==2.3.5 ase==3.30.0
cd "$upstream"
PYTHONPATH="tools/reference:$work/mace" TORCH_FORCE_NO_WEIGHTS_ONLY_LOAD=1 \
    "$python" -B tools/reference/generate_mace_fixtures.py --mace-dir "$work/mace" \
    --artifact "$work/medium.model" --emit-mp0b-runtime-model --mp0b-runtime-model-out "$work/model.e3rs"
PYTHONPATH=tools/reference/mp0b_mac "$python" -B -c '
from pathlib import Path
from sys import argv
from check_fast_path import verify_model
print("Verified manifest", verify_model(Path(argv[1])))
' "$work/model.e3rs"
mkdir -p "$(dirname "$model")"
mv "$work/model.e3rs" "$model"
echo "Installed MACE-MP-0b3 Medium in $model"
