# MACE-MP-0b3 Medium on Apple Silicon

ReShiki links llmlip directly on Apple Silicon Macs. For native Metal
calculations, install the converted MACE-MP-0b3 Medium weights once.
You can reuse an existing verified `.e3rs` directory.

Use `energy`, `gradient`, `optimize` or `md` with a fixed periodic cell.
Use `cell-optimize` to relax both atoms and lattice, or
[search for structures](cli-calculations.md#search-for-crystal-structures)
from a formula or element list with `crystal-search --model mace-mp-0b3`.
The model takes neutral structures without a spin input. The CLI defaults
to `--uhf 0` for this model, including cells with odd electron counts.
Provide all three lattice
vectors in Å, including the off-diagonal components of a skewed cell.
The model covers the 89 elements listed in its converted `manifest.toml`.

## Quick setup for a local source build

In a native arm64 terminal with Xcode Command Line Tools, Rust, Cargo and
`uv`, run these commands from the ReShiki project root.

```sh
cargo build --release --locked --features mlip --bin reshiki
scripts/install-mace-metal.sh
export PATH="$PWD/target/release:$PATH"
```

Use `--features xtb` in place of `--features mlip` to include xTB too.
Both builds include the Metal engine. The install script only prepares
the model weights. Restart ReShiki after installing them.

In 3D Studio, select a periodic structure, then choose
**Compute → ML Potential → MACE-MP-0b3 · Metal**. Choose **Single**,
**Opt**, **Cell** or **MD**. The external worker option uses a different protocol.

## Prepare the model once

If you already have the verified `.e3rs` directory in another location,
set `RESHIKI_MACE_MODEL` to its absolute path before starting ReShiki.

For a new installation, `scripts/install-mace-metal.sh` calls
[`native/mace/prepare-model.sh`](../native/mace/prepare-model.sh).
It downloads the official checkpoint, verifies its SHA-256 before loading
it, converts it using the pinned exporter in an isolated Python 3.12
environment, then checks the full output inventory. The temporary environment
is removed on exit. ReShiki can then run the model offline without Python.

The default destination is
`~/Library/Application Support/org.reshiki.ReShiki/mlip-models/mace_mp0b_runtime.e3rs`.
Set `RESHIKI_MACE_MODEL` before running the script to choose another directory.
The script leaves an existing destination untouched. ReShiki expects a
directory containing `manifest.toml`, `mace_lite.json`,
`upstream_state_dict_inventory.json` and `weights/`. It checks the three
metadata hashes and llmlip checks all 64 tensor hashes when loading the model.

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

ReShiki keeps one loaded model and prediction workspace for the run.
The pinned llmlip version reads its Metal settings from the environment.
If the settings are missing, ReShiki re-executes itself once at startup
with the same process ID, before launching the GUI with weights installed
or running a MACE simulation from the CLI. No separate helper is needed.
It uses the GPU55 preset with four local threads and requests FP32 Metal
energy, forces and stress together. Hermite interpolation uses 1,024 knots.
An isolated atom can have no active edges and still complete the Metal
node calculation. A failed Metal request stops the job. Both `--device gpu`
and `--device auto` require Metal. Omit `--threads` or use `--threads 4`.
ReShiki checks for cancellation between predictions. If you choose
**Cancel** during a prediction, that prediction finishes before the run stops.

To run the silicon regression test, export `RESHIKI_MACE_MODEL` explicitly,
even when using the default installation.

```sh
export RESHIKI_MACE_MODEL="${RESHIKI_MACE_MODEL:-$HOME/Library/Application Support/org.reshiki.ReShiki/mlip-models/mace_mp0b_runtime.e3rs}"
cargo test --locked -p reshiki-xtb-jobs --features mace-metal mace_metal_resident_silicon -- --ignored
```

## Reuse the model across compositions

Each MACE crystal search worker loads the verified weights once. A new
proposal starts with a fresh structure and neighbor workspace. The thread
pool persists across atom counts and compositions. Small numerical changes
can lead subsequent evolutionary proposals to a different basin. Keep the
executable version with the seed and journal.

For fixed cells use [batch energy scoring](cli-calculations.md#score-several-periodic-cells-at-once).
Only energies are returned. The pinned strict Metal path still computes
derivatives internally. The speedup comes from reusing the process and
model. For a second model see the [multi-model guide](crystal-campaigns.md).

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
  e3nn core. Model weights are distributed separately.
  Consult the [upstream distribution notes](https://github.com/mizukami-group/llmlip.rs/blob/1929f8ab256257331092467f6bf90ebf1e22ba75/docs/distribution_policy.md)
  and the dependency licenses before redistributing a binary.
