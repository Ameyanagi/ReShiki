# xTB worker protocol

On desktop, xTB calculations run in a child process of the application executable,
`reshiki --xtb-worker`, started by the client in `crates/xtb-worker`. An xTB child
holds one molecule and can start each SCF from the previous wavefunction.
An ML Potential (MLIP) child can open successive structures and reuse the
loaded model. Licensing and packaging are in
[xTB licensing](xtb-licensing.md); the scientific data types, the canonical
atomic-orbital contract and the method × task table are in
[the quantum chemistry data design](plans/xtb-data.md) (`reshiki-qcdata`). The methods'
papers and what to cite are in [References for xTB features](references/xtb.md).

Protocol version 3 covers GFN2-xTB, GFN-FF, g-xTB 2.0.1 and MLIP. Outputs include energies,
gradients, charges, multipole moments, bond orders, orbitals with their basis,
Hessians with vibrational analysis and thermochemistry. The client and
the worker are always the same executable, so there is no version
negotiation: a frame of any other version is a protocol error.

## Browser preview

Install [`@ameyanagi/reshiki-xtb@next`](https://github.com/Ameyanagi/ReShiki/tree/main/packages/xtb#readme)
for browser calculations. The editor and headless packages work without it.
Import `createXtb` from `@ameyanagi/reshiki-xtb`. The provider creates a
dedicated module worker on the first request. `createXtb().openSession()` exposes
`exchange(frame, { signal })`. Send one complete v3 request per call, including
the header below. The returned byte array contains the response frame and all
its binary frames in order. Wait for each reply before sending the next request.
This uses the same request reader, dispatcher and calculation engine as desktop.

The browser supports GFN2-xTB, GFN-FF and g-xTB. Each worker uses one thread
and has a heap budget of up to 256 MiB. The limit is 128 atoms, or 40 for
a Hessian, including hydrogens.

To calculate two molecules at once, open two sessions. Each has its own
worker, heap budget and SCF history. This works without cross-origin isolation.
Send `close` for the final reply or call `session.close()` to stop immediately.
Aborting a request or reaching its deadline terminates only that worker.

## Frames

Every message in either direction is one frame: a 16-byte header and a body.

| Bytes | Meaning                                                    |
| ----- | ---------------------------------------------------------- |
| 0–7   | ASCII `RSHXTBWK`                                           |
| 8–9   | Little-endian protocol version, 3                          |
| 10–11 | Little-endian frame kind: 0 JSON message, 1 binary chunk   |
| 12–15 | Little-endian unsigned body length in bytes, at most 4 MiB |

A JSON body is one UTF-8 JSON object. Unknown JSON fields are errors, never
ignored. Requests are always JSON; only a `compute` response is followed by
binary chunks ([Large arrays](#large-arrays)).

## Requests and responses

The client sends one request and waits for its whole response before sending
the next (no pipelining). Each request has an `id`, a positive integer that
increases with every request; the response repeats it.

```json
{ "id": 1, "op": "hello" }
{ "id": 1, "ok": { "protocol": 3, "engine": { "name": "axtb", "version": "0.3.0",
  "license": "LGPL-3.0-or-later", "source": "https://github.com/Ameyanagi/axtb",
  "rev": "<pinned revision>" }, "methods": ["gfn2", "gfnff", "gxtb", "mlip"],
  "max_atoms": 10000, "max_hessian_atoms": 682 } }
```

| `op`      | Fields                                                                                                                                | `ok` result                                                                                  |
| --------- | ------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------- |
| `hello`   | none                                                                                                                                  | `protocol`, `engine`, `methods`, `max_atoms`, `max_hessian_atoms`                            |
| `open`    | `numbers`, `positions`, `units`, `charge`, `uhf`, `method`, `conventions`, `solvent`, `scf`, `gfnff`, `mlip`, `threads`, `heap_bytes` | `atoms`, `method`, `uhf`, `conventions`, `numerics`, `engine_conventions`, `basis_functions` |
| `compute` | `positions` (optional: the last geometry), `units`, `cell_ang`, `gradient`, `hessian`, `bond_orders`, `orbitals`                      | [`Computed`](#computed), then the announced binary chunks                                    |
| `close`   | none                                                                                                                                  | `{}`; the worker then exits 0                                                                |

### Methods and what they can do

| `method` | Method                 | Notes                                                                                                                                               |
| -------- | ---------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `gfn2`   | GFN2-xTB (the default) | Everything below; ALPB and GBSA solvents directly.                                                                                                  |
| `gfnff`  | GFN-FF                 | Energy, gradient, Hessian. No solvent, no SCF settings, no orbitals, no bond orders, singlets only (`uhf` 0 or absent). EEQ charges.                |
| `gxtb`   | g-xTB 2.0.1 only       | Everything GFN2-xTB has. A solvent needs `"correction": "gfn2"`: E = E(g-xTB) + [E(GFN2-xTB + solvent) − E(GFN2-xTB)]. g-xTB v1.1 is never offered. |
| `mlip`   | ML Potential           | Energy and gradient, periodic stress on supported models, molecular finite-difference Hessians and optional xTB electronic properties.              |

The table is `reshiki_qcdata::XtbMethod::capabilities()`. Both sides enforce
it with `reshiki_qcdata::check_calculation`: the client before it sends a
request, the worker again on `open` (as an energy) and on every `compute` (as
an energy, gradient or Hessian, with the requested orbital rows). An output
the method cannot provide returns `unsupported` with qcdata's message, such as
`GFN-FF does not provide orbitals`. Invalid settings return `input`. Refused
computes leave the session open at its last successful geometry.

### `open`

- `numbers`: atomic numbers, 1 to 10,000 atoms. `positions`: one `[x, y, z]` per
  atom, finite. `units`: `"angstrom"` or `"bohr"`, always explicit. Ångström
  is converted with the factor axtb's XYZ reader uses for the selected method
  and `conventions`, so a geometry read from an XYZ file gives the axtb CLI's
  numbers bit for bit. The same conversion applies to every other position in
  the session (`gfnff.reference_positions`, replacement geometries).
- `conventions`: `"axtb"` (default) or `"xtb-6.8"` (xtb 6.8 compatible). The
  worker passes the axtb driver these conventions: GFN2-xTB `axtb` / `xtb`,
  GFN-FF `axtb` / `xtb`, g-xTB `axtb` / `gxtb` (the g-xTB 2.0.1 program's).
  `engine_conventions` in every response is the driver's canonical name.
- `charge` is an integer and defaults to 0. For SCF methods, the worker
  resolves an omitted `uhf` (unpaired electrons) from the method's valence
  electron count. It returns `input` if that count is negative or if an explicit
  `uhf` exceeds it or differs in parity. Admission uses the all-electron parity
  to validate the qcdata geometry. The `open` response reports the resolved
  `uhf`, and every `Computed` echoes it in `settings.uhf`.
  qcdata cannot yet store a result when the resolved valence `uhf + 1` differs
  from the frame multiplicity.
- `solvent`: `null` or `{ "model": "alpb" | "gbsa", "name": "<solvent>",
"state": "gsolv" | "bar1mol" | "reference", "correction": null | "gfn2" }`.
  `state` defaults to `gsolv`. The name is any solvent axtb accepts for the
  model; an unknown name returns `input`. `correction` is required for g-xTB
  and refused otherwise.
- `scf` (optional; SCF methods only): `{ "accuracy": x, "electronic_temperature_k": T,
"max_iterations": n, "retries": [{ "electronic_temperature_k": T, "max_iterations": n }] }`.
  Every field is optional; a missing one is the method's default (GFN2-xTB
  300 K, g-xTB 0 K; 250 iterations; accuracy 1). `retries` is an SCF retry
  ladder: after an SCF that does not converge, a fresh SCF at each rung in
  order until one converges, for example `[{ "electronic_temperature_k": 1000 }]`
  ("retry at 1000 K"). No rung may go below an explicit `electronic_temperature_k`. For the
  g-xTB solvent composite the ladder applies to each part.
- `gfnff` (optional; GFN-FF only): `{ "reference_positions": [[x, y, z], …],
"fragment_charges": [q, …] }`, both optional. The topology is set up from
  `reference_positions` (same `units`; default `positions`) and the integer
  fragment charges, one per fragment in the order of the fragments' first
  atoms, summing to `charge` (default: the whole charge on the first fragment).
  Every `Computed` of a GFN-FF session reports the reference and the fragment
  charges it used, so a later session (a restarted optimization, a Hessian)
  can pass them back and evaluate the same energy surface (review finding 12).
- `threads`: 1 to 64, default 1. `heap_bytes`: the worker's allocator budget.
- `basis_functions` in the result: the number of atomic orbitals of the
  method's basis for these atoms (`null` for GFN-FF). The client uses it to
  admit orbital rows before it asks for them.
- An xTB worker accepts one `open`. A worker first opened with `method: "mlip"`
  accepts subsequent MLIP opens. Each replaces the structure and cell. The
  worker can reuse the loaded model when the checkpoint, device, memory mode
  and thread count match.
- For `mlip`, supply `weights_path`, `model_id` and `model_name` in the `mlip`
  object. Optional fields include `weights_sha256`, `device` (`auto`, `cpu` or
  `gpu`), `low_memory`, `electronic_properties` and `cell_ang`. The cell has
  three lattice vectors as rows in Å. Omit it for an isolated molecule.
  Periodic cells cannot use molecular xTB electronic properties.
- `compute` requires a successful open.
  A failed `compute` (for example an SCF that did not converge, or a refused
  task) keeps the session open at the last successful geometry.

### `compute`

| Field         | Values                                                                                                                                                                                                 |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `positions`   | Optional replacement geometry, one finite row per atom, in `units`.                                                                                                                                    |
| `cell_ang`    | Optional MLIP cell override in Å for this request only. Coordinates supplied with an override are temporary too. Periodic Hessians are unsupported.                                                    |
| `gradient`    | `true` adds the gradient (Eh/bohr).                                                                                                                                                                    |
| `md_step`     | Optional boolean, default `false`. Set to `true` on consecutive MD gradients, including step zero, to enable the GFN2-xTB predictor.                                                                   |
| `hessian`     | `null` (default) or an object with optional `masses_amu` and `thermo`. At most 682 atoms. Adds the gradient, the Hessian, dipole derivatives when available, vibrational analysis and thermochemistry. |
| `bond_orders` | `true` adds Mayer–Wiberg bond orders (SCF methods).                                                                                                                                                    |
| `orbitals`    | `"none"` (default), `"levels"` (energies and occupations), `"all"` (also every coefficient row and the basis) or `{ "rows": [i, …] }` (strictly increasing zero-based MO indices). SCF methods.        |

`masses_amu` overrides the vibrational analysis masses with one positive finite
mass per atom and requires `thermo.symmetry_number` because automatic symmetry
ignores isotopes. `thermo` accepts optional `temperature_k`, `pressure_pa`,
`rotor_cutoff_cm1`, `imaginary_cutoff_cm1`, `frequency_scale` and `symmetry_number`.
Thermochemistry requires positive finite temperature, pressure and frequency
scale, a symmetry number of at least 1, and finite cutoffs. The engine uses
the magnitude of the imaginary cutoff.

A caller that saves a Hessian result computed with explicit masses must store
those masses on the frame it passes to `to_calc_result`.
When a retry rung converged, `to_calc_result` saves that rung's electronic
temperature and iteration limit instead of the ladder, so recomputing gives the
same numbers. For the g-xTB solvent composite it keeps the requested settings
and the component energies; the per-part settings stay in `Computed` (qcdata
has no field for them yet).

By default each SCF reuses the previous geometry's converged wavefunction in the
same session (axtb's `restart: previous`), whatever geometries the optimizer
tried before, so a rejected trial geometry only changes the starting guess.
`scf.start` in the result says where the SCF started (`previous`, or the
method's own start `eeq`, `sad`, `eeq-bc`).

For GFN2-xTB MD, the native MD driver sets `open.scf.accuracy` to 0.01
unless the caller supplied an accuracy. This sets both integral screening
and SCF convergence before the first step. The `md_step` flag alone leaves
the accuracy of an open session unchanged.

For closed-shell GFN2-xTB MD, the worker keeps up to three converged sets of
shell charges, atomic dipoles and quadrupoles. From the third gradient onward,
it fits the new displacement to the last two displacements and uses the same
coefficients to extrapolate the electronic moments. `scf.start` reports
`predicted` when that guess led to convergence. The engine still evaluates
the energy and gradient at the new positions with the same SCF tolerances.
With default `axtb` conventions and at least 200 basis functions, a predicted
start mixes 60% of the SCF residual instead of the usual 40%. A failed warm
start retains axtb's fresh-start fallback with ordinary mixing. This setting
applies only to the current predicted gradient.

A stationary step, a turn greater than 45 degrees or an atomic displacement
above 0.3 bohr skips prediction. A failed request, a non-MD calculation,
a retry at different settings or a missing or near-degenerate orbital gap
clears the predictor history. The predictor never stores orbital matrices.

### `Computed`

```json
{ "id": 4, "ok": {
  "method": "gfn2", "conventions": "axtb", "engine_conventions": "axtb", "numerics": "gfn2:3",
  "settings": { "charge": 0, "uhf": 0, "solvent": null, "scf": {}, "threads": 1 },
  "energy": -5.0702222893, "energy_terms": { "repulsion": 0.03, … },
  "gradient": [[0.0, 0.0, 0.0146], …],
  "charges": { "scheme": "mulliken", "values": [-0.56, 0.28, 0.28] },
  "dipole_e_bohr": [0.0, 0.0, 0.85], "quadrupole_e_bohr2": [ … six values … ],
  "bond_orders": [{ "a": 0, "b": 1, "order": 0.92 }, { "a": 0, "b": 2, "order": 0.92 }],
  "orbitals": { "basis": { "shells": [ … ] }, "alpha": { "energies_hartree": [ … ],
    "occupations": [ … ], "rows": [0, 1, 2, 3, 4, 5], "coefficients": "" }, "beta": "restricted" },
  "homo_lumo_gap_ev": 14.18, "near_degenerate": false,
  "scf": { "iterations": 9, "start": "previous", "electronic_temperature_k": 300.0 },
  "hessian_method": "analytic",
  "vibrations": { "conventions": "axtb", "frequencies_cm1": [ … ], "ir_intensities_km_mol": [ … ],
    "reduced_masses_amu": [ … ], "force_constants_mdyn_per_angstrom": [ … ], "masses_amu": [ … ],
    "linear": false, "point_group": "c2v" },
  "thermo": { "temperature_k": 298.15, "pressure_pa": 101325.0, … },
  "arrays": [{ "name": "hessian", "shape": [9, 9], "chunks": 1 }, … ],
  "seconds": 0.02 } }
```

- `settings`: the session's settings as the worker applied them: `charge`,
  `uhf` (the resolved unpaired electrons; 0 for GFN-FF), `solvent`, `scf` (as
  given), `gfnff` (`reference_positions_bohr` and the resolved integer
  `fragment_charges`; GFN-FF only) and `threads`. With `method`, `conventions`,
  `engine_conventions`, `numerics`, `scf`, `hessian_method`, the vibrational
  conventions and the thermochemistry settings, a result records every setting
  that produced it.
- `numerics` stays fixed for the open session. `settings.mlip.backend` lists
  the devices used since that open, including CPU routing for small graphs
  and runtime fallback. Reopening resets the list.
- Periodic MLIP gradient evaluations return `stress_gpa`, a symmetric 3 × 3
  tensor in GPa. Compression is negative and pressure is minus one third of
  the trace. Isolated and energy-only evaluations omit the tensor.
- `energy` (Eh) and `energy_terms` (Eh, as axtb names them). `charges`:
  Mulliken (SCF methods) or EEQ (GFN-FF). `dipole_e_bohr` is about the
  coordinate origin. SCF methods also report `quadrupole_e_bohr2` about that
  origin, as the components of a traceless tensor ordered xx, xy, yy, xz, yz, zz.
- `bond_orders` (when asked): the pairs `a < b` whose Mayer–Wiberg order is at
  least `0.1` ("bonded pairs"), in row-major order of the N × N matrix.
- `orbitals` (when asked): a `reshiki_qcdata::Orbitals` in the canonical AO
  contract ([below](#orbitals-and-the-canonical-ao-contract)). Levels are
  always the whole spectrum. A closed shell is `"restricted"` (occupations
  0–2); a GFN2-xTB open shell is `{ "same_orbitals": { "occupations": […] } }`
  (one set of orbitals, alpha and beta occupations 0–1); a g-xTB open shell is
  `{ "unrestricted": { … } }`. `core_electrons` is the electrons of each atom
  outside the valence basis. `basis` and `rows` are present when rows were
  asked for; the coefficients arrive as binary chunks and are `""` in JSON.
- `homo_lumo_gap_ev`: finite and non-negative, or `null` without a LUMO
  (always `null` for GFN-FF). Converted from Eh with `27.211386245981`
  eV/Eh (CODATA 2022). `near_degenerate` is `true` if and only if a numeric
  gap is strictly below `0.1` eV. The user interface then shows: "Near-degenerate
  electronic structure: results can differ between computers. Try a higher
  electronic temperature or more unpaired electrons."
- `scf` (`null` for GFN-FF): iterations of the converged attempt, its start,
  the electronic temperature of the occupations, and with `retries` the rung
  that converged: `{ "rung": i, "of": n, "label": "…" }` (0 is the session's
  own settings). A solvent composite reports the highest rung used by its parts.
- `composite` is present for g-xTB in solvent. `components` maps axtb names
  to energies in Eh, including the solvent correction. `parts` maps
  `gxtb`, `gfn2_solvated` and `gfn2_gas` to their actual `method`,
  `conventions`, `electronic_temperature_k`, `max_iterations`, `iterations`
  and `retry` (`null` or a retry label). This includes settings selected by
  the driver's built-in ladders when `scf.retries` is omitted. With a Hessian,
  `hessian_parts` reports the same fields for each of the same three parts of
  the Hessian calculation, with `iterations` set to `null` when the driver
  reports no SCF count. Conversion to qcdata adds the component energies to
  `energy_terms` with a `composite.` prefix.
- `gfnff` (GFN-FF): `{ "fragments": [...] }`, the zero-based fragment of each
  atom; the reference geometry and fragment charges are in `settings.gfnff`.
  Conversion to qcdata requires the reference frame hash.
- `hessian_method`, `vibrations`, `thermo` (with `hessian`): frequencies in
  cm⁻¹ ascending with imaginary ones negative, IR intensities in km/mol when
  dipole derivatives are present, reduced masses and analysis masses in u,
  and force constants in mdyn/Å. `thermo` is a
  `reshiki_qcdata::Thermo` (corrections relative to `energy`, in Eh and Eh/K).
  In `xtb-6.8` vibrational conventions the analysis projects rigid-body motion,
  then discards up to six modes (five for linear molecules), starting with the
  first frequencies below 0.01 cm⁻¹ in magnitude, so a near-zero imaginary mode
  of a near-rigid system can be dropped.
- `arrays`: the binary arrays that follow, in this order when present:
  `hessian` [3N, 3N] (Eh/bohr², row-major, atom-major axes, symmetrized),
  `dipole_derivatives` [3N, 3] (e, ∂μ/∂R), `normal_modes` [M, 3N] (one unit
  Cartesian displacement per frequency, not mass-weighted),
  `coefficients_alpha` and `coefficients_beta` [rows, basis functions] (the
  canonical AO order; beta only for unrestricted orbitals).

## Large arrays

Arrays travel after the JSON response as kind-1 frames, raw little-endian
`f64`, so a 200-atom Hessian needs no decimal text.

1. The JSON response announces them: `{ "name", "shape": [rows, columns], "chunks": k }`,
   with rows and columns at least 1.
2. Exactly `k` chunk frames follow for each array, in the announced order.
   Each body is a 4-byte little-endian chunk index (0, 1, … per array)
   followed by whole `f64` values: exactly 524,287 values ((4 MiB − 4) / 8) in
   every chunk but the last, and the remaining 1 to 524,287 values in the
   last, so `k = ⌈rows × columns / 524,287⌉`.
3. Before it allocates, the client checks every announced name, order and
   shape against what it asked for and what the JSON part reports: `hessian`
   is exactly [3N, 3N] with N ≤ 682, `dipole_derivatives` [3N, 3],
   `normal_modes` [number of frequencies, 3N], each coefficient array
   [number of rows, `basis_functions`] within `reshiki_qcdata::MAX_COEFFICIENTS`
   per spin. While it reads, it checks the chunk indices, the chunk sizes and
   that every value is finite. Anything else, or any byte after the last
   chunk, is a protocol error; the session is gone.

A whole response, chunks included, must arrive within the request deadline.

## Errors

Errors replace `ok`:

```json
{ "id": 3, "error": { "kind": "scf", "message": "SCF did not converge in 250 iterations" } }
```

Kinds: `input` (the request), `unsupported` (the method cannot do it, from the
capability table), `unsupported_element`, `topology`, `scf`, `numerical` (from
axtb's error kinds), `limit` (size or budget), `state` (wrong order, such as
`compute` before `open`), `unavailable` (xTB cannot be used), and `protocol`.
After a `protocol` error (bad header, version, kind, length, JSON, or a
non-positive or non-increasing ID) the worker writes the error frame with `id`
0 and exits 2. Error messages are limited to 1 KiB of UTF-8 text. If encoding
would exceed the frame limit, the worker sends a short fixed message with the
same ID and error kind.

Without xTB, `hello` gives `engine: null` and an empty `methods` list. Every
other operation returns `unavailable`.

## Orbitals and the canonical AO contract

axtb stores orbitals in its own AO order: atom by atom, shell by shell,
spherical functions m = −l … l, p as y, z, x; each shell's coefficients
include the normalization of the x^l primitive, and the contracted function
need not have unit norm. Its spherical functions are unit real solid harmonics
with the standard signs (d₋₂ ∝ xy, d₋₁ ∝ yz, d₊₁ ∝ xz, d₊₂ ∝ x² − y²,
f₋₃ ∝ y(3x² − y²), f₊₃ ∝ x(x² − 3y²)). The worker converts them to the
canonical contract of `reshiki-qcdata` before they leave the process:

| axtb                                                               | Canonical                                                                           |
| ------------------------------------------------------------------ | ----------------------------------------------------------------------------------- |
| s                                                                  | s, `pure: false`                                                                    |
| p in y, z, x order                                                 | Cartesian p in x, y, z order, `pure: false`                                         |
| d, f spherical, m = −l … l                                         | `pure: true`, m = −l … l, same functions (no reordering, no sign change)            |
| contraction coefficient c (includes n(α, l))                       | d = c / n(α, l) / ‖contraction‖, so the canonical contraction has unit self-overlap |
| MO coefficient C of an AO whose contraction has norm ‖contraction‖ | C × ‖contraction‖ (the coefficient of the unit AO)                                  |

Shells with l > 3 are refused as `unsupported` (no axtb method in this build
produces them, and no Molden reference exists to check them). The conversion
is proved at the AO level by tests that evaluate the converted orbitals at
grid points and compare them with axtb's Cartesian Molden output for the same
calculation, and that convert the canonical orbitals to Molden's spherical
order with `reshiki_qcdata::mo_to_molden` and compare them with axtb's
spherical Molden output.

## CPU calculations on macOS

For Orb models, `--device cpu` uses Apple Accelerate for dense matrix
multiplication on both Intel and Apple Silicon Macs. GPU jobs also use
Accelerate for layers that run on the CPU. The worker reports
`CPU (Apple Accelerate)` for CPU inference. Accelerate chooses its own
BLAS threading independently of the worker's Rayon thread count.

The xTB worker uses the pinned axtb fork's Accelerate feature. On macOS
15 or later, the self-consistent field (SCF) eigensolver uses Apple's
system LAPACK for matrices with at least 200 basis functions. This is a
basis-size threshold, so two molecules with the same atom count can use
different solvers. Smaller systems, macOS 14 and failed LAPACK calls
use faer. GFN-FF has no SCF step.

Accelerate also builds the symmetric density matrix directly from the
occupied columns when all included occupations equal two. Fractional
occupations keep the weighted product. Each Accelerate call uses
single-threaded BLAS and restores the previous setting afterward. Other
calculation stages still use the requested worker threads. No separate
BLAS installation is required.

## Lifecycle, deadlines and cancellation

- The client starts the worker through the native process supervisor
  (`native/process`): its own process group or job, three pipes, CPU-time,
  resident-memory, address-space (Linux) and file-size limits. Defaults: 2 GiB
  heap budget, 3 GiB resident memory, one hour of CPU time for the whole
  session, 64 GiB address space on Linux, and 64 MiB file size.
  On macOS, a persistent worker keeps the file limit and returns `EFBIG`
  to Metal for an oversized shader-cache write so the calculation can continue.
  The client
  takes the `open` request's heap budget from its session limits. The client
  removes `AXTB_LAPACK` and `AXTB_LAPACK_BLAS` from the worker's environment
  so a parent process cannot choose a different LAPACK library. On Unix, an engine-enabled worker
  started with either variable set re-executes itself with both removed and
  keeps its arguments and standard streams. If re-execution fails, `open`
  returns `unavailable` and names both variables in the error message.
- MD, cell relaxation and newly launched geometry optimization workers budget
  one CPU hour per thread for each started block of 1,000 requested steps,
  up to 1,000 blocks. The OS adds CPU time across threads. This budget is
  separate from the timeout for any one request. CLI transition-state searches
  use the same budget with 100 evaluations per band image as the estimate.
- A client session stays on the thread that started it. On Linux the worker
  receives a parent-death signal if that thread exits. A `Cancel` handle can
  be shared with other threads.
- Deadlines are per request: `hello` 10 s, `open` 30 s, `compute` 600 s by
  default (callers may shorten them). Closing uses the hello deadline.
  The client drains stdout and stderr while it waits, so a blocked pipe
  cannot stall either side.
- `Session::start(executable, limits, cancel)`, `open`, `compute` and
  `session.close(cancel)` check the caller's `&Cancel` before sending each
  request and while waiting for its reply. Closing also checks while waiting
  for the worker to exit. `start`, `open` and `compute` check cancellation
  before validating local input. An already cancelled token makes `start`
  return `Error::Cancelled` before spawning. If a worker is running, the
  client terminates its process group or job and reaps it before returning
  `Error::Cancelled`. A subsequent calculation needs a new session.
- A reply to an earlier request (a wrong `id`), a second response, or a
  chunk after the announced ones is a protocol error.
- **Crash or EOF**: if the worker exits or closes stdout before a complete
  response (chunks included), the client reports the exit status and the last
  4 KiB of stderr. The session is gone. If the worker reads EOF on stdin
  between requests, it exits 0. Exit 75 is the heap budget
  (`reshiki_process_heap`). On Unix the client uses the final reaped status. On
  Windows the client uses an exit 75 observed before cleanup because job
  termination also uses 75.
- Before sending a request, the client checks the atom limit from `hello`, the
  number and finiteness of the positions, the `open` thread count, and the
  method × task table with qcdata's `check_calculation`. A local
  `Error::Input` or `Error::Unsupported` leaves the worker running with its
  current geometry intact.
- The client checks response IDs; that `open` matches the requested method and
  conventions and has a non-empty numerics identity; that each result matches
  them, echoes the session's settings, has a finite energy, one finite
  gradient row per atom when requested, a gap that is null or finite and
  non-negative, a consistent `near_degenerate` flag, the requested parts and no
  others, orbitals that pass `reshiki_qcdata::Orbitals::validate`, and the
  arrays above.

## Using the worker from the optimizer

`reshiki_optimize::Potential` has a `hessian` hook. An xTB potential answers it
with one `compute` that asks for a Hessian at the optimizer's geometry, and
returns `None` (unavailable) above 682 atoms.

```rust
fn hessian(&mut self, positions: &[f64], out: &mut [f64]) -> Option<Result<(), EvalError>> {
    if positions.len() / 3 > protocol::MAX_HESSIAN_ATOMS {
        return None;
    }
    let request = Compute {
        positions: Some(positions.as_chunks::<3>().0.to_vec()),
        units: Units::Bohr,
        hessian: Some(HessianRequest::default()),
        ..Compute::default()
    };
    Some(self.session.compute(&request, self.cancel).map(|c| out.copy_from_slice(&c.hessian)).map_err(eval_error))
}
```

## Limits (version 3)

| Item                        | Limit                                       |
| --------------------------- | ------------------------------------------- |
| Atoms per session           | 10,000 (one scientific frame)               |
| Atoms for a Hessian         | 682 (2,046 × 2,046 values)                  |
| JSON frame body, chunk body | 4 MiB each                                  |
| Orbital coefficients        | `reshiki_qcdata::MAX_COEFFICIENTS` per spin |
| Threads                     | 1–64                                        |
| Requests per session        | no fixed count; CPU-time limit              |

The worker advertises the shared scientific frame size for energy, gradients,
optimization, molecular dynamics and conformer jobs. xTB and Orb models
use this path. [Native MACE Metal](mace-metal.md) and
[PET-OAM-L](crystal-campaigns.md#install-pet-oam-l-for-studio-and-the-cli)
run in the ReShiki process. PET keeps one model resident for the lifetime
of an MD or relaxation job. Crystal search workers share a PET model and
can batch the force evaluations of independent structures.
Clients of the xTB protocol also honor a smaller limit advertised by an older worker.
The frame size is a data limit. Actual capacity depends on the model, available
memory, worker budgets, timeout and requested outputs.

Frequencies and transition-state searches require a dense Cartesian Hessian.
The largest matrix that fits a compact array of 4,194,304 values has 682 atoms
because each atom contributes three rows and three columns. Above 200 atoms,
the bundled axtb engine assumes point group C1. Supply `thermo.symmetry_number`
to override its default rotational symmetry number of 1 for thermochemistry.

## Command line

For runnable xTB and MLIP examples, see [Calculations from the command
line](cli-calculations.md). Use [`simulate`](agent-cli.md#simulate) for
molecular dynamics and periodic cells.

`calc` is a CLI-only command.

```text
reshiki --cli calc [--task energy|gradient|hessian|orbitals] [--method gfn2|gfnff|gxtb]
    [--charge N] [--uhf N] [--conventions axtb|xtb-6.8]
    [--alpb NAME | --gbsa NAME] [--solvent-correction gfn2]
    [--etemp K] [--accuracy X] [--max-iter N] [--scf-retry K[:N]]... [--threads N]
    [--thermo-temperature K] [--gradient] [--wbo]
    [--cube DIR [--orbitals LIST] [--spacing BOHR] [--esp]] [--localize ibo] FILE.xyz
```

reads the first structure of an XYZ file (1 to 10,000 atoms, finite Ångström
coordinates, case-insensitive element symbols) and runs one calculation
through the worker. `--task` defaults to `energy`. The CLI accepts
`--energy` for compatibility and always includes the energy. `--task hessian`
adds the analytic Hessian, vibrational analysis and thermochemistry (up to
682 atoms). `--task orbitals` asks for every orbital row and the basis.
`--gradient` adds the gradient to any task and `--wbo` adds the bond orders.
The CLI prints one JSON line with the worker's `Computed` plus `engine`.
It writes each binary array as `{ "shape": [rows, columns], "values": [...] }`
under its name and preserves the array descriptors and empty compact orbital
coefficient fields.

The [method](#methods-and-what-they-can-do) and [session settings](#open)
above also apply to the CLI. Use `--alpb` or `--gbsa` to select the solvent
model and `--solvent-correction gfn2` with a solvated g-xTB calculation.
Each `--scf-retry K[:N]` adds a rung with electronic temperature `K` in kelvin
and an optional iteration limit `N`. No rung may go below an explicitly given `--etemp`.
With `--task hessian`, `--thermo-temperature K` sets the thermochemistry
temperature (default 298.15 K). It must be greater than 0 K and at most 10000 K.

With `--task orbitals`, `--localize ibo` adds an `ibos` object: the IBO-style
localized orbitals of the geometry, as the Path tab's Localized view computes
them at each frame (fourth-power Pipek–Mezey on Löwdin populations of the xTB
valence basis), and how each occupied MO is made of them.

```json
"ibos": {
  "method": "IBO-style: Pipek–Mezey (fourth power) on Löwdin populations of the xTB valence basis",
  "warning": null,
  "orbitals": [{"index": 0, "spin": null, "occupation": 2.0, "kind": "lone_pair",
                "atoms": [1], "label": "n O1", "populations": [...], "coefficients": [...]}],
  "mo_weights": [{"mo": 3, "spin": null, "label": "HOMO",
                  "ibo_weights": [0.0, 1.0, 0.0, 0.0], "degenerate_with": []}]
}
```

`orbitals` lists lone pairs, then σ, π and delocalized orbitals, with
1-based atoms, per-atom electron populations and AO coefficients in the
basis order of `orbitals.basis`. Each `mo_weights` row is one occupied MO:
`mo` is its 0-based row in `orbitals` (the `data-index` of an exported MO
diagram level), `label` its name in the MO diagram, and `ibo_weights[j]`
the squared overlap with `ibos.orbitals[j]`. Weights sum to 1 over the IBOs
of the MO's own spin; open shells localize α and β separately and give 0 for
the other spin. `degenerate_with` lists the other MOs of its degenerate set.
Individual weights within a set depend on the arbitrary rotation inside it, so
for a stable split sum the rows of a fully occupied set. A set that straddles
the HOMO–LUMO gap also lists virtual partners, which have no row. Virtual MOs,
the LUMO and above, have no weights. The overlap used is the SCF's, with its
screening at the chosen accuracy and conventions, so each row sums to 1. If
localization fails, for example with fractional occupations at a high
electronic temperature, `warning` says why and both lists are empty.

With `--task orbitals`, `--cube DIR` also writes each chosen orbital as a
Gaussian cube file in DIR, which is created if missing. The cube files must be new.
`--orbitals LIST` picks them by the app's names, `HOMO`, `LUMO`, `HOMO-1` or
`LUMO+2`, or by 1-based MO number, comma-separated; the default is `HOMO,LUMO`.
A closed shell writes `homo.cube`, `lumo+1.cube` or `mo-7.cube`; an open
shell writes `alpha-…` and `beta-…` files, each spin with its own HOMO. The
shell is the one the worker resolves: without `--uhf` it counts valence
electrons, so neutral CeF₃ (85 electrons in all) is a closed shell.

Names may use the app's minus (`HOMO−1`) as copied from it, and numbers may have
leading zeros (`007` is MO 7). Files named by
level (`HOMO`, `LUMO+1`, in either spin) are checked before the calculation, and
stderr gives an estimate of the total size; a file named by MO number is
checked after it. Each cube is written to a staging folder in DIR as it is
made, and all of them are linked in at the end. A link never replaces a file, so
two runs into one DIR cannot overwrite each other's cubes, and a run that cannot
link every cube removes the ones it linked, so a failed run adds no files. On a
file system without hard links (FAT, exFAT, some network shares) each cube is
moved in after checking that its name is free, and stderr warns that two runs
writing the same names at the same moment could then replace each other's cubes.
A failed run also removes DIR if it created it. Interrupting a run (Ctrl-C) can
leave its `.reshiki-cubes-*` staging folder in DIR, and, while it publishes, some
of its cubes.

ψ is sampled in bohr^-3/2 with the code that draws the app's orbital surfaces.
The grid covers the atoms and every lobe down to |ψ| = 0.01, a fifth of the
app's default isovalue. `--spacing BOHR` sets the grid step, from 0.05 to 1 bohr.
The default is 0.25 bohr, made coarser until the app opens the cube at full
resolution: at most 1024 points on an axis, which some viewers such as Avogadro
also require, and (nx+2)(ny+2)(nz+2) of at most 4,000,000. An explicit
`--spacing` may go up to the app's 8,000,000-point cube limit, and exceeding that
is an error. The app then opens a cube over the first two limits at half
resolution, and some viewers refuse it.
The files use the cube orbital form (a negative atom count and the MO number),
so the app opens each one as an orbital. The JSON line gains `cubes`, one entry per file: `file`,
`orbital`, `spin` (`alpha`, `beta` or null), the 1-based `number`, `energy_ev`,
`spacing_bohr` and `points` per axis.

`--esp` (GFN2-xTB or g-xTB, not GFN-FF) adds `density.cube` and `esp.cube` to
DIR on one lattice. Without `--orbitals` it writes no orbital cubes.
`density.cube` is the spin-summed electron density in bohr^-3 of the valence
electrons the xTB basis holds; core electrons count with the nuclei.
`esp.cube` is the electrostatic potential in hartree/e of those nuclear
charges and that density, from nuclear-attraction integrals over the full
density matrix, the same calculation as the app's ESP surface. It is exact
at every node of each grid cell with a corner where the density is at least
0.0005 bohr^-3 and two nodes beyond each such cell. For a spacing above
0.3 bohr it evaluates every node directly. On finer grids it evaluates every
second node along each axis and the final node in the outer region. The
exporter interpolates the rest from six exact samples along each axis, using
four near the faces of the box or two on very short axes. The grid step is `--spacing` (default
0.25 bohr, never coarsened), and the box covers the density down to 1e-6
bohr^-3. Cropping there dropped under 1e-4 electrons for benzene and anisole,
less than the 0.25 bohr grid itself misses. A box over 4,000,000 points
before cropping is an error that asks for a larger `--spacing`, and so is a
node exactly on a nucleus, where the potential is infinite. The potential runs
on up to `--threads` threads, or on every CPU when `--threads` is not given
(the xTB SCF keeps its default of one). Every node is calculated on its own,
so for a given SCF result the cube is the same on any thread count. Progress goes to stderr in
tenths. Both files use the plain cube form, and their first comment line names
the field, so the app opens them as a density and a potential and can map one
onto the other; the second line of `esp.cube` states where it is exact. The
JSON line gains `density_cube` and `esp_cube`, each with `file`, `unit`
(`bohr^-3` or `hartree/e`), `spacing_bohr` and `points`. `esp_cube` also has
`exact_density_min` (0.0005), `fill` (`exact` if every node was evaluated,
otherwise `interpolated`) and `exact_nodes`, the number of nodes evaluated
directly. `cubes` is then empty unless `--orbitals` names
some.

The colour over a ring depends on the sampling position. In a g-xTB check of
anisole and toluene, the potential above and below the para carbon was more
negative than the mean over the meta carbons on the 0.002 bohr^-3 surface.
The mean over the ortho carbons was less negative than the meta mean in both
molecules. For toluene that order reversed at a fixed height of 1.7 Å.
The same trend appeared when PySCF evaluated the potential directly from
the xTB density matrix. A colour map alone cannot predict where a substituent
will direct a reaction.

With `--alpb` or `--gbsa`, the GFN2-xTB density is the solvated one: the
solvent polarizes it through the SCF. g-xTB has no solvation model of its own,
so its density is the gas-phase electronic structure, and
`--solvent-correction gfn2` changes only the energies and gradients. Either
way, `esp.cube` is the solute's own potential, with no solvent reaction field.

When `near_degenerate` is `true`, stderr carries the warning below.

```text
reshiki: Near-degenerate electronic structure: results can differ between computers. Try a higher electronic temperature or more unpaired electrons.
```

The warning leaves the calculation's exit status unchanged. A refused method ×
task combination exits 1 with qcdata's message. In a build without xTB the CLI
prints `reshiki: xTB is not included in this build` on stderr and exits 1.

`ts` uses GFN2-xTB, g-xTB or OrbMol-v2 FP32 for XYZ transition-state
searches. The xTB methods also support ALPB or GBSA solvent. The command requests
a separate Hessian analysis at the final geometry and reports both the
search and worker spectra.
[Transition-state command](agent-cli.md#ts)
