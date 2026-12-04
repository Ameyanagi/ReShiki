`claisen-irc.json` contains the existing 14-atom Claisen verification run's
121 traced IRC geometries, two relaxed endpoints, and 15 NEB images. It was derived from `w2-ts/runs-final/
claisen/{irc,path}.xyz` and `w2-ts/runs-final/claisen.json` in the owner-provided
`xtb-program` scratch evidence. The arrays retain the report's full-precision
hartree energies; the ångström coordinates use qcdata's lossless deflate of
single-precision coordinates. The masses are the search's natural-abundance
table values: C 12.011, H 1.008, O 15.999 amu.

The source arrays include the relaxed endpoints at their first and last indices.
The fixture tests separate those endpoints when constructing an IRC result. The
ordered trace runs through one saddle. Both branches exhausted their downhill step budgets
before the subsequent endpoint relaxations; their `completed` flags therefore
remain false even though the relaxed endpoint classifications connect the
requested reaction. The fixture is computed numerical output, included under
the repository's MIT license; it contains no engine source code.

The opt-in real-worker discovery regression reuses this fixture and the native
`Worker` and scheme discovery backend. It reevaluates the 15 saved NEB images
with GFN2-xTB, refines and independently checks their saddle, follows both IRC
branches, and allows one additional search to connect an unexpected relaxed
reactant conformer to the requested reactant. Run it with an xTB-enabled ReShiki
executable; the test does not open the GUI:

```sh
cargo build --locked --release --features xtb --bin reshiki
RESHIKI_XTB_EXECUTABLE="$PWD/target/release/reshiki" \
RESHIKI_DISCOVERY_EVIDENCE=/tmp/claisen-discovery.json \
cargo test --locked --features xtb --bin reshiki \
  app::xtb::ts::job::discovery::evidence::manual_captured_claisen_retains_the_unexpected_conformer_and_searches_its_gap \
  -- --ignored --exact --nocapture
```

An existing optimized xTB-enabled executable can be supplied instead of
rebuilding it. The test harness itself may remain a debug build.
`RESHIKI_DISCOVERY_EVIDENCE` is optional; the test also prints its evidence as
JSON. The calculation has a 180-second cancellation deadline and a two-search
budget including the saved initial band. Ordinary test runs skip it.

The recorded GFN2-xTB result is three minima and two verified saddles. The first
edge is an interconversion between reactant conformers with the same mapped
bond graph; the second has the Claisen bond changes. The unexpected conformer
is about 0.767 kcal/mol lower than the requested one. Electronic forward/reverse
barriers are about 1.967/2.735 kcal/mol for the conformer edge and
27.261/34.668 kcal/mol for the Claisen edge. These are semiempirical model
results, not experimental barriers or Gibbs free energies. The test checks
independent target-method Hessians at all three minima and both saddles,
requiring positive minimum spectra, exactly one significant imaginary saddle
mode, and two converged IRC branches per edge.

`claisen-discovery-reference.json` records the fixture hash, pinned engine,
settings, actual minimum/saddle energies, independent frequencies, endpoint
residuals, route and runtime from the native regression. These are attributable
computed values rather than bitwise golden assertions; the opt-in test exports
full geometries and spectra for a new run.

This case also exercises a practical precision limit: an earlier force-only
normalization target of 1e-10 stalled near a gradient norm of 2.5e-6 Eh/bohr
with the fixed-SCF worker. Identity checks first use the independently checked
Cartesian Hessian and gradient: after projecting global translations and
rotations, the Newton residual must have equal-atom RMSD below 1.56e-3 bohr and
all physical curvatures must be positive. Only an unresolved geometry needs
stronger optimization, with relative force targets and fresh residual checks
over at most eight batches and 100 accepted steps. Every same-graph reference is
checked, including
one whose initial Normal-converged energy differs by more than 0.1 kcal/mol;
soft strain alone must not create a new intermediate. Validated same-basin
representations can correct edge-free endpoints, while already linked minima
and their checked barrier data are retained. Unresolved curvature, extra flat
fragment modes, or precision-limited matches remain explicit gaps. The
regression does not claim that every molecular intermediate or conformational
path will be found within these budgets.

## IBO-style localized xTB orbitals

The calculation applies Pipek–Mezey localization (exponent 4) to Löwdin
populations of the xTB valence basis. Taking the working basis itself as
the reference gives the minimal-basis limit of Knizia’s IAO/IBO construction.
The basis transformation is the symmetric inverse square root of the AO
overlap. The orbital amplitudes in that basis are therefore
$S^{1/2} C_{\mathrm{occ}}$. Choosing the entire xTB basis retains the d
polarization shells of heavier atoms such as Br without depolarization.
xTB omits core electrons. These populations are xTB-specific and cannot
be compared directly with DFT IBO populations. [Knizia’s IAO construction](https://doi.org/10.1021/ct400687b)

Restricted localized orbitals carry two electrons. Open shells have separate
one-electron alpha and beta orbitals, including when they share spatial
orbitals. Fractional occupations disable localization for the path and the
warning identifies the offending IRC frame. A fresh localization at the
last geometry checks for path-direction sensitivity. A fresh PM score exceeding
the continued score by more than $10^{-5}\max(1,F_{\mathrm{continued}})$
produces a warning. Both scores use normalized orbital populations before
the angular rotation below. The cache keeps the continued tracks.

Character labels use fractions of one orbital’s occupation. A lone pair has
at least 95% on one atom, or at least 85% there when every other atom has
less than 10%. A two-center bond has at least 85% on the pair and at least
10% on the smaller partner. When **two** localized orbitals occupy the same
bond, bent mixtures can obscure σ and π labels. Before overlap tracking,
the calculation diagonalizes the bond-axis π projector within this
two-orbital subspace. This rotation preserves their combined electron density
and can change the PM score of the displayed orbitals. If a third orbital
qualifies on the same atom pair, as can happen with a polarized lone pair
or a triple bond, all orbitals in that group keep their PM orientation for
that frame. Each orbital is then classified from its final populations.
A two-center π label requires more than 60% local π weight on each atom.
The projector includes transverse p and pure d components with $|m|=1$ about the interatomic axis. Multicenter labels
name up to three atoms and the cache retains the full distribution.

The three single-point fixtures in `ibo-gfn2.json` came from the GFN2-xTB
worker at revision `648ca6fe` with one thread and default SCF settings.
For **this GFN2 benzene fixture**, the three π orbitals have centers on
alternating carbons. Starting at its most populated carbon, each orbital
has approximately 1.0000, 0.4444, 0.0000, 0.1111, 0.0000 and 0.4444 e
around the ring. The ordinary test checks these six populations and
rotation invariance.

### Claisen and SN2 reaction paths

`ibo-claisen-spectra.json.zlib` and `ibo-sn2-spectra.json.zlib` contain
30 GFN2-xTB single points apiece. Each zlib-compressed JSON file holds the
symbols, sampled geometries, path indices, arc lengths, occupations, energies
and canonical AO coefficient rows **before** any tracking. The GFN2 basis is
identical across each path and stored once. These inputs replay the actual
worker’s one-thread calculation in ordinary qcdata CI. The tests check every
rank’s endpoint names and electron redistribution. They also check the
maximum-change frames for tracks whose population change exceeds 0.05 e.
The opt-in checks below independently recompute the single points.

The ranking measures the **largest change in this orbital’s atomic population
(e)**. For each pair of sampled frames it takes half the sum of absolute
atomic population differences, then chooses the largest value. An inferred
arrow additionally requires different endpoint character and at least 25%
of the orbital’s charge redistributed between the endpoints. Atom numbers
are one-based and IRC frame indices are zero-based. The following table
uses 30 samples from the 121 traced Claisen frames in `claisen-irc.json`.

| Rank | Initial character | Final character | Change (e) | Frames |
| ---: | ----------------- | --------------- | ---------: | ------ |
|    1 | π C5=C6           | π C4=C5         |     0.9940 | 0–120  |
|    2 | π C1=C2           | σ C1–C6         |     0.9544 | 0–120  |
|    3 | σ O3–C4           | π C2=O3         |     0.8051 | 0–120  |
|    4 | n O3              | n O3            |     0.1755 | 64–108 |
|    5 | σ C2–O3           | σ C2–O3         |     0.1115 | 0–120  |
|    6 | σ C4–C5           | σ C4–C5         |     0.0903 | 64–120 |
|    7 | σ C5–C6           | σ C5–C6         |     0.0554 | 0–67   |
|    8 | σ C5–H12          | σ C5–H12        |     0.0344 | 0–64   |
|    9 | σ C6–H13          | σ C6–H13        |     0.0278 | 0–67   |
|   10 | σ C1–H7           | σ C1–H7         |     0.0270 | 0–92   |
|   11 | σ C4–H11          | σ C4–H11        |     0.0211 | 67–120 |
|   12 | σ C1–C2           | σ C1–C2         |     0.0185 | 0–71   |
|   13 | σ C2–H9           | σ C2–H9         |     0.0180 | 0–102  |
|   14 | σ C1–H8           | σ C1–H8         |     0.0149 | 6–88   |
|   15 | σ C4–H10          | σ C4–H10        |     0.0141 | 16–79  |
|   16 | n O3              | n O3            |     0.0138 | 31–120 |
|   17 | σ C6–H14          | σ C6–H14        |     0.0122 | 6–67   |

The π C5=C6 track becomes multicenter at frame 58 and π C4=C5 at frame 75. Its σ companion stays on C5–C6. The π C1=C2 orbital becomes the
forming σ C1–C6 bond at frame 64, and the breaking σ O3–C4 orbital
becomes π C2=O3 at frame 71. These are endpoint inferences from the
tracked xTB orbitals. [Knizia and Klein’s orbital-tracking interpretation](https://doi.org/10.1002/anie.201410637)

`sn2-ibo-irc.json` contains the traced geometries for chloride + methyl
bromide. A 9-image climbing-image NEB and saddle refinement gave one
imaginary frequency of −352.2 cm⁻¹ in both Hessian checks. The IRC reached
both requested endpoints. The trace excludes the separately relaxed minima.
The search took 55.6 s in a debug build on Apple silicon. The two proposed
arrows are σ C2–Br3 → n Br3 (0.7518 e) and n Cl1 → σ Cl1–C2 (0.7277 e).
Both maxima span traced frames 0–91. The fresh endpoint check gave no
warning for either reaction. In the live debug worker rerun on an Apple M1,
SCF plus canonical and localized analysis took 13.60 s for Claisen and
4.06 s for SN2 (30 geometries each).

### Release scaling and light saves

Two release-profile runs on an Apple M1 replayed 30 real GFN2-xTB spectra
for each all-trans alkane. The terminal C–H displacement increased by
0.005 Å per frame. Localization time includes integral evaluation, PM
sweeps, the endpoint check, pair resolution and IBO tracking. It excludes
SCF, canonical tracking and serialization. Both light paths reopened and
passed validation.

| Molecule | Atoms | AOs | Occupied orbitals | Localization, 30 frames | Light path JSON, pretty | Light path heap |
| -------- | ----: | --: | ----------------: | ----------------------: | ----------------------: | --------------: |
| C25H52   |    77 | 152 |                76 |             4.46–6.84 s |               987,081 B |       942,077 B |
| C50H102  |   152 | 302 |               151 |           36.41–36.82 s |             3,394,326 B |     3,224,425 B |

The 152-atom path uses 1.20% of the 256 MiB calculation-data heap limit
in its light form. The pretty-printed file payload is 3.24 MiB and the
compact JSON representation is 2.79 MiB. Other calculation records share
the document budget.

Run the two live reaction checks and the smaller storage check with a built-in worker.

```sh
cargo test -p reshiki --features xtb --test it xtb::walsh:: -- --ignored --nocapture --test-threads=1
```

### Woodward–Hoffmann scans

`wh-ethylene-ethylene.json.zlib` and `wh-butadiene-ethylene.json.zlib` replay
the 30-frame GFN2-xTB feasibility scans at 300 K electronic temperature. They
contain both endpoint geometries, the forming pairs, Gaussian shells, total
energies, energy-ordered orbital energies and occupations, followed coefficient
rows (rounded to seven decimal places) and track-to-rank assignments. The tests
rebuild intermediate coordinates and measure mirror expectations from the rows.
The recorded [2+2] frontier exchange interpolates to 2.268 Å (2.271 Å on the
denser reference grid). The [4+2] path keeps all 17 filled levels below the gap,
with a minimum of 2.887 eV at 2.545 Å. Live runs optimize the endpoints before
interpolation, so their distances and gaps can differ.

The bundled drawings retain reactant and product conformers, including the
s-cis diene. To evaluate both mapped drawings with an xTB-enabled executable,
set `RESHIKI_WH_WORKER` to its absolute path and run
`cargo test -p reshiki-xtb-jobs --lib wh::tests::live_examples -- --ignored --nocapture`.

The scan verdict replays also measure the reactant AO population along the forming
bonds. In the [2+2] example the in-plane spectator tracks 7 and 14 have negligible
weight there. In [4+2] the promoted electron on track 17 ends above empty track 18,
and the singly occupied track 16 ends below doubly occupied track 15 (zero-based tracks).

`wh-diels-alder-irc.json.zlib` is a real GFN2-xTB butadiene + ethylene path:
`reshiki --cli ts` on the [4+2] scan fixture's endpoints (one imaginary mode,
−395 cm⁻¹; the IRC connects reactant and product), then `walsh::calculate` on its
125 IRC frames. It holds the `IrcPath` and the 30-sample `WalshDiagram` with
coefficients and tracks; localized orbitals are left out. Frame 0 is the relaxed
reactant, 0.6 Å RMSD from frame 1 with no frames between, so the tracker's first
step has weak overlaps; the app's path-symmetry tests check that this step is
drawn as a break, not a jump.
