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

## Valence intrinsic bond orbitals

`ibo-gfn2.json` contains complete restricted GFN2-xTB worker spectra and AO
bases at the listed water, ethylene and benzene geometries. The engine revision
was `648ca6fe`, with a single worker thread and default SCF settings. These
single points make the molecular regression tests independent of the worker
executable.

For xTB the reference and working basis are identical. The IAO coefficients
in the original AO basis are therefore the symmetric inverse square root of
the overlap matrix. Restricted IBOs carry two valence electrons each. Open
shells have separate one-electron alpha and beta IBOs, including when the
worker shares spatial orbitals. Fourth-power Jacobi localization maximizes
atomic population concentration within each occupied space. Benzene has
three delocalized π IBOs centered on alternating carbons. [Knizia, JCTC
2013](https://doi.org/10.1021/ct400687b)

Character labels use fractions of one IBO’s occupation. A lone pair has
at least 95% on one atom, or at least 85% there when every other atom has
less than 10%. A two-center bond has at least 85% on the pair and at
least 10% on the smaller partner. A π label requires transverse p
amplitudes to account for more than 60% of each atom’s squared amplitudes.
The remaining distributions get multicenter labels naming up to three
atoms. A proposed arrow requires a change in endpoint character and at
least 25% of the orbital’s charge to move between the endpoints.

For the Claisen regression, 30 single points sample the 121 traced frames
from `claisen-irc.json`. The worker single points, canonical tracking and
IBO analysis together took 4.03 s in a debug build on Apple silicon.
Atom numbers in the names are one-based. The IRC
frame indices below are zero-based. Transferred charge is half the largest
sum of absolute atomic population differences between any two samples of
the same IBO. This counts each redistributed electron once.

| Rank | Initial character | Final character | Transfer (e) | Frames |
| ---: | ----------------- | --------------- | -----------: | ------ |
|    1 | σ C5–C6           | π C4=C5         |       0.9925 | 0–120  |
|    2 | π C1=C2           | σ C1–C6         |       0.9545 | 0–120  |
|    3 | σ O3–C4           | π C2=O3         |       0.8051 | 0–120  |
|    4 | n O3              | n O3            |       0.1756 | 64–108 |
|    5 | σ C2–O3           | σ C2–O3         |       0.1115 | 0–120  |
|    6 | σ C4–C5           | σ C4–C5         |       0.0909 | 64–120 |
|    7 | π C5=C6           | σ C5–C6         |       0.0404 | 6–64   |
|    8 | σ C5–H12          | σ C5–H12        |       0.0344 | 0–64   |
|    9 | σ C6–H13          | σ C6–H13        |       0.0278 | 0–67   |
|   10 | σ C1–H7           | σ C1–H7         |       0.0270 | 0–92   |
|   11 | σ C4–H11          | σ C4–H11        |       0.0211 | 67–120 |
|   12 | σ C1–C2           | σ C1–C2         |       0.0189 | 50–71  |
|   13 | σ C2–H9           | σ C2–H9         |       0.0180 | 0–102  |
|   14 | σ C1–H8           | σ C1–H8         |       0.0149 | 6–88   |
|   15 | σ C4–H10          | σ C4–H10        |       0.0141 | 16–79  |
|   16 | n O3              | n O3            |       0.0138 | 31–120 |
|   17 | σ C6–H14          | σ C6–H14        |       0.0122 | 6–67   |

The C1=C2 π orbital becomes the forming C1–C6 σ bond at frame 64, and
the breaking O3–C4 σ orbital becomes the C2=O3 π bond at frame 71.
The C5–C6 track has about 25% transverse p weight at each carbon in the
first frame. Its label becomes π C5=C6 at frame 31 and π C4=C5 at frame
75, with multicenter character in between. Its companion changes from π to
σ on C5–C6 with only 0.0404 e redistributed. Thus the three largest changes
identify the reacting centers, while assigning the initial allyl π pair from
the two endpoint labels alone is ambiguous. The arrow is an inference from
a continuous orbital track. [Knizia and Klein, Angew. Chem.
2015](https://doi.org/10.1002/anie.201410637)

`sn2-ibo-irc.json` contains the traced geometries from a GFN2-xTB search
for chloride + methyl bromide. A 9-image climbing-image NEB and saddle
refinement gave one imaginary frequency of −352.2 cm⁻¹ in both Hessian
checks. The IRC reached both requested endpoints. The trace excludes
the separately relaxed minima. The full search took 55.6 s in a debug
build on Apple silicon. Sampling 30 frames through the orbital worker took
2.38 s. The two proposed arrows were σ C2–Br3 → n Br3 (0.7518 e) and
n Cl1 → σ Cl1–C2 (0.7277 e). Both maxima span traced frames 0–91.

Run the two reaction checks and the full/light storage measurement with a
built-in worker using the following command.

```sh
cargo test -p reshiki --features xtb --test it xtb::walsh:: -- --ignored --nocapture --test-threads=1
```
