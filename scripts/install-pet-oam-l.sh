#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# Install native PET weights. Only the optional campaign scripts use UPET.
set -eu
usage() {
    echo "Usage: $0 [--with-upet] [local-pet-oam-l-v0.1.1.ckpt]"
}
with_upet=false
case ${1:-} in
    --with-upet) with_upet=true; shift ;;
    -h|--help) usage; exit 0 ;;
esac
if [ "$#" -gt 1 ] || { [ "$#" -eq 1 ] && [ "${1#-}" != "$1" ]; }; then
    usage >&2
    exit 2
fi
case $(uname -s) in
    Darwin) data="$HOME/Library/Application Support/org.reshiki.ReShiki" ;;
    Linux) data="${XDG_DATA_HOME:-$HOME/.local/share}/reshiki" ;;
    *) echo "Use reshiki --cli download-model pet-oam-l." >&2; exit 1 ;;
esac
dir="$data/mlip-models"
name=pet-oam-l-v0.1.1.ckpt
model="$dir/$name"
cli=${RESHIKI_CLI:-reshiki}
if [ "$#" -eq 0 ] && { [ -n "${RESHIKI_CLI:-}" ] || "$cli" --cli help download-model >/dev/null 2>&1; }; then
    "$cli" --cli download-model pet-oam-l
else
    # Local copies and source checkouts without a native binary use the same
    # pinned checkpoint as crates/pet/src/layout.in.
    bytes=771693215
    digest=d0323ca9e4ad3feee8710017b81d50ea3c454f5a59031e39a374d32607658c86
    mkdir -p "$dir"
    candidate=$model
    if [ ! -e "$model" ]; then
        candidate=$(mktemp "$model.XXXXXX")
        trap 'rm -f "$candidate"' EXIT
        if [ "$#" -eq 1 ]; then
            cp "$1" "$candidate"
        else
            base=${RESHIKI_MLIP_CATALOG_BASE_URL:-https://huggingface.co/lab-cosmo/upet/resolve/main/models}
            curl -q --fail --location --proto '=https' --max-filesize "$bytes" \
                --output "$candidate" "${base%/}/$name"
        fi
    fi
    if [ "$(wc -c < "$candidate")" -ne "$bytes" ]; then
        echo "Wrong PET-OAM-L checkpoint size. Expected $bytes bytes." >&2
        exit 1
    fi
    if command -v sha256sum >/dev/null 2>&1; then
        checksum=$(sha256sum < "$candidate")
    else
        checksum=$(shasum -a 256 < "$candidate")
    fi
    if [ "${checksum%% *}" != "$digest" ]; then
        echo "Wrong PET-OAM-L checkpoint SHA-256." >&2
        exit 1
    fi
    if [ "$candidate" != "$model" ]; then
        ln "$candidate" "$model"
    fi
    printf 'PET-OAM-L checkpoint: %s\n' "$model"
fi

if [ "$with_upet" = true ]; then
    root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
    venv="$dir/pet-oam-l"
    python="$venv/bin/python"
    if [ ! -x "$python" ]; then
        uv venv --python 3.12 "$venv"
    fi
    uv pip install --python "$python" -r "$root/scripts/crystal_search/pet_worker.py"
    printf 'UPET research interpreter: %s\n' "$python"
fi
