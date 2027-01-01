# MACE-MP-0b3 Medium on Apple Silicon

The optional `reshiki-mace` helper runs fully periodic, fixed-cell
`energy`, `gradient` and `md` calculations on Apple Silicon Macs. Use a
neutral system with zero unpaired electrons. Provide all three lattice
vectors in Å, including the off-diagonal components of a skewed cell.
The model covers the 89 elements listed in its converted `manifest.toml`.

## Quick setup for a local source build

On an Apple Silicon Mac with Xcode Command Line Tools, Rust, Cargo and
`uv`, run these commands from the project root.

```sh
cargo build --release --locked --features mlip --bin reshiki
scripts/install-mace-metal.sh
export PATH="$PWD/target/release:$PATH"
```

This places `reshiki-mace` beside the release binary and prepares the model
if it is missing. Use `--features xtb` instead of `--features mlip` when
building with xTB too. In 3D Studio, select a periodic structure, then
**Compute → ML Potential → MACE-MP-0b3 (native Metal)** and **Single** or
**MD**. The external worker option uses a different protocol.

## Build and install

Use a native arm64 terminal with Xcode Command Line Tools, Rust and Cargo.
Run these commands from the ReShiki source root. The helper has its own
Cargo workspace and lockfile. The app and helper can be built separately.

```sh
CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER=/usr/bin/clang \
  cargo build --locked --release --manifest-path native/mace/Cargo.toml
export RESHIKI_MACE_BIN="$PWD/native/mace/target/release/reshiki-mace"
```

Alternatively, place the helper beside the `reshiki` executable. The
`RESHIKI_MACE_BIN` override takes precedence.

## Prepare the model once

If you already have the verified `.e3rs` directory, set `RESHIKI_MACE_MODEL`
to its absolute path. Otherwise install `uv` and run the conversion script.
It downloads the official checkpoint, verifies its SHA-256 before loading
it, converts it using the pinned exporter in an isolated Python 3.12
environment, then checks the full output inventory. The temporary environment
is removed on exit. Running ReShiki needs neither Python nor network access
for this model.

```sh
sh native/mace/prepare-model.sh
```

The default destination is
`~/Library/Application Support/org.reshiki.ReShiki/mlip-models/mace_mp0b_runtime.e3rs`.
Set `RESHIKI_MACE_MODEL` before running the script to choose another directory.
The script leaves an existing destination untouched. The helper expects a
directory containing `manifest.toml`, `mace_lite.json`,
`upstream_state_dict_inventory.json` and `weights/`. It checks the three
metadata hashes and llmlip checks all 64 tensor hashes on every startup.

## Check a silicon cell

Use a ReShiki build with MLIP enabled. This two-atom cell exercises periodic
images across nonorthogonal lattice vectors.

```sh
cat > silicon.extxyz <<'XYZ'
2
Lattice="0 2.7155 2.7155 2.7155 0 2.7155 2.7155 2.7155 0" Properties=species:S:1:pos:R:3 pbc="T T T"
Si 0 0 0
Si 1.35775 1.35775 1.35775
XYZ

reshiki --cli simulate silicon.extxyz --model mace-mp-0b3 --device gpu --task gradient
reshiki --cli simulate silicon.extxyz --model mace-mp-0b3 --device gpu --task md \
  --steps 10 --temperature 300 --timestep-fs 1 --save-every 2 --seed 42 \
  --out silicon-mace.extxyz
```

For this starting cell, expect approximately −10.76206 eV total energy,
near-zero forces in eV/Å and −1.8455 GPa on the diagonal of the stress
tensor. Stress is positive in tension. ReShiki multiplies the model’s
eV/Å³ values by 160.2176634. MD also includes the kinetic contribution
when reporting pressure.

The worker keeps one loaded model and prediction workspace for the run.
It uses the GPU55 preset with four host threads and requests FP32 Metal
energy, forces and stress together. Hermite interpolation uses 1,024 knots.
An isolated atom can have no active edges and still complete the Metal
node calculation. A failed Metal request stops the job. Both `--device gpu`
and `--device auto` require Metal. Omit `--threads` or use `--threads 4`.

To run the resident-worker regression test, export both paths explicitly,
including `RESHIKI_MACE_MODEL` when using the default installation.

```sh
export RESHIKI_MACE_MODEL="${RESHIKI_MACE_MODEL:-$HOME/Library/Application Support/org.reshiki.ReShiki/mlip-models/mace_mp0b_runtime.e3rs}"
cargo test --locked -p reshiki-xtb-jobs mace_metal_resident_silicon -- --ignored
```

## Provenance and notices

- [MACE-MP-0b3 Medium](https://github.com/ACEsuit/mace-mp/releases/tag/mace_mp_0b3)
  uses checkpoint `mace-mp-0b3-medium.model`, SHA-256
  `2f2be696351ac9e94fbe01cdfb6f017679acdbd2db7645209ef55fec9826b012`.
  The [upstream artifact record](https://github.com/mizukami-group/llmlip.rs/blob/1929f8ab256257331092467f6bf90ebf1e22ba75/fixtures/mace/v0_3_16_4d2da09/mace_mp0b_artifact_manifest.json)
  identifies the model license as MIT.
- Conversion uses [MACE 0.3.16](https://github.com/ACEsuit/mace/tree/4d2da09413ac1407f37cdbb6b81fa28e4c15655e)
  and PyTorch 2.8.0. The converted manifest SHA-256 is
  `66a8f8cbe307253008c970b4ed7535d6e7917c19b276c42305b4b6a792087e61`.
- [llmlip.rs](https://github.com/mizukami-group/llmlip.rs/tree/1929f8ab256257331092467f6bf90ebf1e22ba75)
  supplies the inference library. This local build enables `parallel-blas`
  and `apple-metal` with stock Rayon. The GPU settings follow the upstream
  [Metal startup check](https://github.com/mizukami-group/llmlip.rs/blob/1929f8ab256257331092467f6bf90ebf1e22ba75/tools/reference/mp0b_mac/check_fast_path.py).
- [Third-party notices](../native/mace/NOTICES.txt) cover llmlip and its
  e3nn core. This source integration ships no weights or prebuilt helper.
  Consult the [upstream distribution notes](https://github.com/mizukami-group/llmlip.rs/blob/1929f8ab256257331092467f6bf90ebf1e22ba75/docs/distribution_policy.md)
  and the dependency licenses before redistributing a binary.
