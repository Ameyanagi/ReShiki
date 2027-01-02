# reshiki-pet

Run the conservative **PET-OAM-L v0.1.1** materials potential on a neutral,
three-dimensionally periodic crystal. The Rust API offers a CPU implementation
(Accelerate on macOS, faer elsewhere) and native Metal on Apple Silicon.
It uses FP32 model arithmetic and sums atomic energy contributions in FP64.
No Python, PyTorch, model server or checkpoint conversion is required at runtime.

## Get the weights

This is an internal Rust library compiled into the full `reshiki` binary.
Both Studio and the CLI use it in process. There is no separate engine
installation. Download the original checkpoint once with a ReShiki build
that includes `mlip` or `xtb`. Either enables the crate's `engine` feature.
When building this library alone, enable that feature explicitly.

```sh
reshiki --cli download-model pet-oam-l
```

Copy the `path` from the JSON receipt, or use an existing local copy of
[the publisher's file](https://huggingface.co/lab-cosmo/upet/tree/main/models).
Set the following variable for the examples and opt-in tests.

```sh
export RESHIKI_PET_MODEL="/path/to/pet-oam-l-v0.1.1.ckpt"
cargo run --release -p reshiki-pet --features engine --example silicon -- "$RESHIKI_PET_MODEL" cpu
# On an Apple Silicon Mac
cargo run --release -p reshiki-pet --features engine --example silicon -- "$RESHIKI_PET_MODEL" metal
```

The loader accepts exactly 771,693,215 bytes with SHA-256
`d0323ca9e4ad3feee8710017b81d50ea3c454f5a59031e39a374d32607658c86`.
It checks the full file before accessing the fixed tensor layout and never
executes pickle data. Other PET checkpoints have different layouts and are
rejected. The library does no network I/O.

## Use the Rust API

The [silicon example](examples/silicon.rs) displaces one atom in a two-atom
diamond cell. The result is about −10.83717 eV per cell. The x components of
the forces are approximately +0.324 and −0.324 eV/Å.

1. Load once with `Model::load(path, Device::Cpu)` or `Device::Metal`.
   Keep the mutable model alive across MD steps or optimizer iterations to
   reuse the weights and workspace. Explicit Metal requests require Apple
   Silicon.
2. Pass a `Frame` with atomic numbers, Cartesian positions in Å and three
   lattice vectors as **rows** in Å. Positions may be unwrapped. Test a
   species with `Model::supports(atomic_number)`.
3. Use `evaluate` for total energy in eV, forces in eV/Å and the symmetric
   tensile-positive stress tensor in GPa. Forces are minus the derivatives
   of energy with respect to Cartesian coordinates. The stress derivative
   deforms both cell and positions at fixed fractional coordinates.
4. Use `energies` to score a list of independent cells without the reverse
   pass, or `evaluate_batch` for full derivatives. Each result is in input
   order. Cells can have different compositions and lattice vectors. They do
   not interact across batch boundaries.

For a single frame of at least 32 atoms, the model checks for repeated
sites. A site can share a prediction only when its species, neighbor
species, FP32 Cartesian displacements and reverse edge assignments match.
The smaller network must have at most half as many sites. Its per-edge
derivatives are copied to the original edges before computing any forces
or stresses. Changing the structure triggers a new check. Use
`Model::scheduled_sites()` to inspect the last network size or
`Model::set_site_reuse(false)` to evaluate every site independently.
The CLI and timing example accept `RESHIKI_PET_SITE_REUSE=0`.

Memory depends on coordination as well as atom count. The engine packs the
actual neighborhoods, including periodic images inside 4.5 Å, and reuses
scratch buffers after their last read. Each evaluation rebuilds the neighbor
list and distances. Only the operation schedule can be reused when the
numbers of atoms, directed edges and attention scores stay the same.
Metal reads the checkpoint into its shared buffer once. When the graph grows
during MD, a replacement activation buffer can reserve up to 5% extra to
avoid reallocating it every time another pair crosses the cutoff. Retained
buffers count against the workspace and device budgets.

Call `Model::limit_workspace(bytes)` after loading to set the activation
budget. The standalone CPU default is 6 GiB. Metal uses up to half its
recommended working set, with a 6 GiB allowance on smaller devices when
it fits. The device recommendation still bounds weights, inputs and
activations together. Both backends use at most 2³² − 1 FP32 words of
activation storage. The planner first tries a fully
cached forward pass, then recomputes selected attention and gate
projections in the backward pass only as necessary. It returns an error
if even the smallest schedule exceeds the cap. The CLI derives the CPU
cap from the remaining Rust heap after loading weights. For Metal and
desktop CPU jobs the application uses up to 80% of observed memory
headroom, subject to the limits above.

Split large sets into small batches.
ReShiki's search and scoring paths target up to 128 atoms per batch and
always keep an individual cell intact.

## Check the port

```sh
cargo test --locked -p reshiki-pet --features engine --release
# With the checkpoint above, include CPU and, on Apple Silicon, Metal
cargo test --locked -p reshiki-pet --features engine --release -- --include-ignored --test-threads=1
```

The tests check periodic images, invalid inputs, tensor digests, workspace
lifetimes, isolated and mixed-cell predictions against UPETCalculator, and
finite differences of positions and strains. The 12 reference cells include
a distorted Cu–Pd alloy with more than 32 attention keys per site. The
acceptance limits are 10⁻⁵ eV/atom for energy, 10⁻⁴ eV/Å per force component
and 0.003 GPa per stress component. Validate the model separately for the
materials and conditions of interest.

See the [benchmark guide](../../docs/crystal-campaigns.md#time-one-geometry-or-a-trajectory)
for warm inference, 100-step trajectories, converged relaxations and an NVE
energy drift check. From the workspace root, time the first geometry of
one or more periodic XYZ files with a single warm-up per task.

```sh
cargo run --locked --release -p reshiki-xtb-jobs --features pet-native \
  --example pet_benchmark -- cpu 7 scripts/crystal_search/examples/au-pd-o-32.extxyz
```

Replace `cpu` with `metal` on Apple Silicon to use the GPU. Each line of
JSON contains the model load time, energy and the individual warm samples.
The `gradient` measurement includes the complete stress tensor.

The ReShiki workspace contains the optional maintenance scripts
`scripts/crystal_search/generate_pet_layout.py` and
`scripts/crystal_search/generate_pet_reference.py`. They use the original
Python model to verify the index or regenerate reference values. Neither
runs at build time.

## Attribution

ReShiki code is available under MIT or Apache-2.0. Keep [NOTICE](NOTICE)
and the [BSD-3-Clause notice](LICENSE-BSD-3-Clause) with distributions.
The [publisher's model repository](https://huggingface.co/lab-cosmo/upet)
lists the checkpoint under BSD-3-Clause. Weights are a separate download.
