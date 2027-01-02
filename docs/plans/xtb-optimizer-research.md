# Fast geometry optimization for xTB: research and combination plan

Status: research draft for lane L4b (stacked on `xtb/l4-optimizer`, #1415). Results of the
benchmark rounds are added in [Results](#results) as they come in.

Goal (owner, 2026-11-25): "Do more research on optimizers and try to combine the good points
of each optimizer so that the optimization is finished very, very fast." Measured as the
fewest wall-clock seconds to a converged GFN2-xTB minimum, without losing robustness.
Program gate: ≤ 1.5× the gradient count of `xtb --opt`; target ≤ 1.0×.

Everything here is written from the papers and public documentation. No code from xtb,
tblite, axtb, ASE, Sella, pysisyphus or geomeTRIC was read or ported.

## 1. Where the time goes

Wall time = (number of energy+gradient evaluations) × (time per evaluation)

- (Hessian evaluations × their cost) + optimizer overhead.

For GFN2-xTB on 20–70 atoms one gradient costs roughly 10–100 ms single-threaded, while the
ANC optimizer of #1415 spends a median 2 ms per step (MMFF benchmark in #1415). So the
levers, in order of expected size:

1. **Fewer evaluations**: better coordinates and a better starting Hessian.
2. **Cheaper evaluations**: SCF restarts from the previous wavefunction, looser SCF early,
   a cheap pre-optimization (GFN-FF) so the expensive method starts near its minimum.
3. **Optimizer overhead**: only matters for MMFF/GFN-FF and very small molecules.

## 2. Survey

Each entry: what it buys, what it costs, and whether we try it.

### 2.1 Coordinate systems

| Coordinates                          | Idea                                                                                                                                    | Buys                                                                                                                                              | Costs                                                                                                                                                                                                                       |
| ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Cartesian                            | Steps in x, y, z                                                                                                                        | Simple, no back-transformation, robust for any bonding                                                                                            | Strong coupling between coordinates; with a unit or diagonal Hessian 3–6× more steps than internals (Baker 1993; Tsypin et al. 2026, Table 5: Cartesian BFGS/L-BFGS/FIRE need 250–690 % of Sella's force calls on GFN2-xTB) |
| Approximate normal coordinates (ANC) | Cartesian steps expressed in the eigenvectors of a model Hessian (xtb's ANCopt, Grimme et al. 2017; xtb docs)                           | Most of the decoupling of internals with no back-transformation; robust for metals and odd bonding                                                | Model Hessian quality limits it; the basis goes stale as the geometry moves (xtb resets it every 20 cycles)                                                                                                                 |
| Redundant internals                  | Bonds, angles, dihedrals as coordinates, step via generalized inverse of B (Peng, Ayala, Schlegel & Frisch 1996; Pulay & Fogarasi 1992) | Near-diagonal Hessian, few steps for covalent molecules (Baker 1993: natural internals need fewer cycles than Cartesians and reach lower minima)  | Iterative back-transformation; trouble with linear bends, fragments, metal coordination                                                                                                                                     |
| Delocalized internals (DLC)          | Non-redundant combinations = eigenvectors of G = BBᵀ (Baker, Kessi & Delley 1996)                                                       | Same step quality as redundant, exact dimension 3N−6                                                                                              | Same back-transformation issues                                                                                                                                                                                             |
| HDLC                                 | DLC per residue + Cartesians for residue positions (Billeter, Turner & Thiel 2000)                                                      | Linear-scaling for large systems                                                                                                                  | Worse than TRIC for small molecules (Tsypin et al. 2026: geomeTRIC HDLC 213–378 % of Sella)                                                                                                                                 |
| TRIC                                 | DLC from primitives plus per-fragment translation and rotation coordinates (Wang & Song 2016)                                           | Handles noncovalent complexes without artificial bonds; 1.3–2× fewer steps than Cartesian ANC-like methods on flexible and multi-fragment systems | Rotation coordinates and their derivatives; more code                                                                                                                                                                       |

Data point that frames everything: Tsypin et al. (arXiv:2610.06577, 2026) ran 27
optimizer configurations from six open-source packages on GFN2-xTB. Sella's internal
coordinates were best (≈ 38 force calls per molecule on drug-like test molecules);
pysisyphus redundant internals with a Lindh or Fischer Hessian and TRIC were within 5–40 %;
geomeTRIC TRIC/DLC 30–96 % more; every Cartesian method 2.5–7× more. Their LLM-evolved
variant (AutoSella-F) cut a further 23–35 % mainly through (i) a better physical model
Hessian with noncovalent contact terms and out-of-plane coordinates, (ii) fragment handling
and (iii) Hessian updates that reuse the last few step/gradient pairs after correcting them
for the changing model Hessian.

**We try:** TRIC-style delocalized internals with RFO and BFGS (Method `Internal`) against
ANC. Expected: fewer evaluations on chains, rings and drug-like molecules; ANC likely stays
safer for metal complexes (no bond perception needed).

### 2.2 Initial Hessian

| Option                                                              | Buys                                                                                                                                          | Costs                                                                                                           |
| ------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| Unit / scaled identity                                              | Nothing to compute                                                                                                                            | Many more steps (Tsypin et al.: pysisyphus redundant/unit 3–4.5× the Lindh variant)                             |
| Schlegel (1984)                                                     | Simple rules per internal coordinate                                                                                                          | Needs bond perception; weaker than Lindh for nonbonded contacts                                                 |
| Fischer & Almlöf (1992), Swart & Bickelhaupt (2006)                 | Distance-damped, smoother over geometry changes                                                                                               | Similar to Lindh in practice (Tsypin et al.: Fischer ≈ Lindh, Swart 10–20 % worse)                              |
| Lindh (1995)                                                        | Distance-weighted stretch/bend/torsion, no bond perception, PSD; what #1415 uses (xtb adds a D2-type dispersion term, "S6 in model hess. 20") | Ignores the actual electronic structure; floppy torsions are guessed                                            |
| Exact Hessian at the start ("calcfc")                               | Correct curvature, including soft modes and coupling; Newton-like first steps                                                                 | GFN2 analytic Hessian costs many gradients (grows with N); only worth it when it saves more steps than it costs |
| Cheap-level exact Hessian (GFN-FF analytic) for a GFN2 optimization | Real force-field curvature for almost free                                                                                                    | GFN-FF curvature differs from GFN2 (especially conjugation, metals); costs one GFN-FF Hessian                   |

**We try:** `InitialHessian::{Model, Potential, Auto { max_atoms }}` with the Hessian coming
from the potential (GFN2 analytic, or GFN-FF analytic in a GFN2 run) and a cost rule from the
measured Hessian/gradient time ratio.

### 2.3 Hessian updates

- **BFGS** (what #1415 uses, skipped when yᵀs ≤ 0): keeps positive definiteness, the
  standard for minimization.
- **Damped BFGS** (Powell 1978; Nocedal & Wright 2006, Procedure 18.2): always applies an
  update, mixing y with Hs so curvature stays positive. Helps when many updates would be skipped.
- **SR1/BFGS blend** (Farkas & Schlegel 1999): for minimization, the SR1 weight is the
  square root of the weight in Bofill's 1994 SR1/PSB update (φ = √φ_Bofill), and the rest
  is BFGS. SR1 learns negative/soft curvature faster; Farkas & Schlegel found it better
  than pure BFGS for large molecules.
- **Multi-pair / model-corrected updates** (AutoSella-F, Tsypin et al. 2026): keep the last
  few pairs and re-apply them on a refreshed model Hessian. Related to our ANC rebuild,
  which carries curvature over.

**We try:** `Update::{Bfgs, DampedBfgs, FarkasSchlegel}` (the blend was named `Bofill` in the
benchmark runs below).

### 2.4 Step control and acceleration

- **RFO** (Banerjee, Adams, Simons & Shepard 1985) with a trust radius (Fletcher; Nocedal &
  Wright ch. 4): what #1415 uses. Our radius starts at 0.3 bohr (min 0.001, max 0.5).
- **GDIIS** (Császár & Pulay 1984; safeguards by Farkas & Schlegel 2002): interpolates the
  last points to cancel the gradient; strong near convergence, unsafe far away.
- **GEDIIS** (Li & Frisch 2006): DIIS on an energy model with convex coefficients, used
  far from convergence in Gaussian's default hybrid; the paper reports fewer steps than RFO
  alone, largest for big flexible molecules.
- **Line searches** (Armijo / Wolfe): what our L-BFGS fallback uses; cost extra gradients.

**We try:** `Acceleration::{None, Gdiis, Gediis}` on top of RFO, and trust-radius tuning
(start, growth) if the data show many short steps.

### 2.5 Other families

- **Preconditioned L-BFGS** (Packwood, Kermode, Mones, Bernstein, Woolley, Gould, Ortner
  & Csányi 2016, J. Chem. Phys. 144, 164109): an exponential or force-field preconditioner
  makes L-BFGS scale well for large systems; O(N) memory. For our ≤ 500-atom limit the
  dense ANC/internal Hessian is affordable and stronger, so we keep L-BFGS only as fallback.
- **FIRE** (Bitzek, Koskinen, Gähler, Moseler & Gumbsch 2006): MD-like, robust, but
  2.4–7× more force calls than internal quasi-Newton on GFN2-xTB (Tsypin et al. Table 5).
  Not tried.
- **Surrogate / Gaussian-process optimizers**: GPMin (Garijo del Río, Mortensen &
  Jacobsen 2019, npj Comput. Mater. 5, 120) and GPR in internal coordinates (Meyer &
  Hauser 2020, J. Chem. Phys. 152, 084112) report fewer force calls than BFGS-type methods for small molecules,
  but the GP solve is O(n³) in (steps × 3N) and becomes the bottleneck above ~30 atoms or
  ~50 steps. With a 10–100 ms xTB gradient the overhead eats the gain for drug-sized
  molecules. Not tried in this round; reconsider for DFT-level potentials.

### 2.6 Cheaper evaluations

- **SCF restart** from the previous geometry's wavefunction: axtb's `Calculator` does it by
  default (stateful per molecule). Measured by the harness's `--no-restart` switch.
- **Adaptive SCF accuracy**: xtb ties SCF accuracy to the optimization level (normal 1.0,
  tight 0.2; xtb docs). We add `Accuracy::Coarse` while the gradient is far above the
  threshold (> 20× max-gradient criterion) and switch to Normal for the end game.
- **Multi-level cascade**: GFN-FF (≈ 1 ms per gradient) pre-optimization, then GFN2 from
  that geometry. Expected big wall-time win from rough starts; little from MMFF starts
  (already near a minimum). Risk: GFN-FF and GFN2 minima can differ in conformation.

## 3. Plan of experiments

All on the same starts (ETKDG unminimized = rough; ETKDG + MMFF94 = how ReShiki starts; given
and noised XYZ for ions, radicals and metals), GFN2-xTB single-threaded, with GFN-FF and MMFF94
as secondary potentials:

1. Baseline: #1415 ANC-RFO, Cartesian L-BFGS, `xtb --opt normal` (official 6.8.0).
2. One knob at a time against the baseline: Hessian start (Lindh / GFN-FF / GFN2 for small N),
   coordinates (ANC / TRIC), update (BFGS / damped / SR1–BFGS blend), acceleration (GDIIS / GEDIIS),
   adaptive SCF accuracy, GFN-FF pre-optimization, SCF restart on/off.
3. Combine the winners; check failures and same-minimum rate; pick the default.

Benchmark harness: `reshiki/optbench` on branch `reshiki-bench` of the axtb fork (LGPL there;
it calls the MIT optimizer as a library).

## 4. Design partner input (gpt-6.2-astra)

Recorded after each round: its predictions, proposals, and which won or lost.

### Before any benchmark (independent forecast from the survey and the #1415 code)

- Expects internals to give ~20 % fewer gradients than ANC overall, most on chains and rings
  (20–40 % from rough starts), least on small rigid Baker molecules (0–2 calls). It cites a
  2026 TURBOMOLE overview (J. Chem. Phys. 165, 162503, doi:10.1063/5.0351594, Table II;
  paywalled, not checked by us) where on 1,752 distorted GFN2 starts the median gradient
  count was 36 for xtb ANCopt, 29 for geomeTRIC TRIC and 19 for a Cartesian optimizer with a
  Lindh-type Hessian and an adaptive trust radius, i.e. step control can matter as much as
  the coordinate system.
- Main weakness it sees in #1415: the trust radius bounds the whole 3N displacement
  (0.3 bohr start, 0.5 max), so a 70-atom molecule moves at most ~0.03 Å RMS per atom per
  step. Proposal: radius per atom (RMS start 0.08 bohr, growing to 0.2, single-atom cap
  0.4 bohr). Also: reject steps with ratio < 0.05, rebuild on poor predictions instead of
  every 30 steps, sweep the curvature floor (1e-4 to 1e-2), add contact curvature to Lindh.
- GFN-FF Hessian as initial curvature for drug-like molecules and chains (15–35 % fewer
  GFN2 gradients on rough starts); GFN-FF pre-optimization only for rough starts.
- Farkas–Schlegel SR1/BFGS blend: small effect (206 vs 213 steps in internals, worse in
  Cartesians per Bakken & Helgaker Tables V–VI); GDIIS/GEDIIS: 0 to a few calls.
- Overhead: loosen the Davidson residual (1e-12 |g| today), time rebuilds and back-transforms.

### After round 1 (its analysis of the raw traces)

- The main loss of #1415's ANC against `xtb --opt` is the stopping rule, not the search:
  ANC first meets xtb's own criterion (|ΔE| < 5e-6 Eh, |g| < 1e-3 Eh/bohr) after 1.05× xtb's
  gradient count, then finishes at 1.57×. Displacement thresholds alone blocked convergence
  on 1,970 accepted steps across 122 starts. But some of those late steps matter: PEG5 from
  ETKDG first qualified at evaluation 69 and gained another 6 mEh by evaluation 268. Any
  earlier stop needs a geometry-quality check against a tight reference.
- xtb's cycle count excludes its initial and final single points; with them xtb makes
  3,982 calls on the 154 starts and ANC's ratio is 1.34× instead of 1.57×.
- Rejected trials are only 2.5 % of ANC evaluations; SCF restart halves the SCF iterations
  (34k vs 70k); `tight_final` costs exactly one call per start; adaptive accuracy saves 3 %
  of SCF iterations but adds 316 evaluations (loses); GDIIS/GEDIIS/SR1–BFGS blend/damped BFGS: no
  general win (GDIIS's floppy "gain" was PEG5 stopping 6 mEh higher); the GFN2 Hessian start
  saves 390 evaluations at a cost of 1,523 gradient equivalents (loses); the GFN-FF Hessian
  start helps ions/radicals and hurts metals (net neutral).
- GFN-FF pre-optimization cut GFN2 calls outside the metal set from 5,747 to 3,783
  (≈ 4,106 GFN2-gradient equivalents with the GFN-FF time), but rough Fe/Zn aqua complexes
  failed in both stages.
- TRIC overhead: each back-transformation iteration re-diagonalizes the metric (up to 25 per
  trial); proposal: sparse Wilson rows, one factorization per trial, Davidson for RFO.

### After round 2 (TRIC internal coordinates)

- Internal needs 2,824 calls on the 154 GFN2 starts: 2,490 accepted steps, 154 initial
  evaluations, 154 Tight rechecks and only 26 rejected trials. Per set vs xtb cycles: drugs
  0.71×, floppy 0.80×, rings 0.81×, charged/open 0.99×, Baker 1.10×, metals 1.06×. Short
  runs (xtb ≤ 10 cycles) average 1.25×: one or two extra calls weigh heavily there.
- The internal + GFN-FF-Hessian failure is an indefinite seed: the transformed Hessian went
  to RFO unrepaired (ANC floors |λ|); the first RFO step on ethanol was 28.6 long, 97 % of it
  rigid motion. Fix: project rigid motion, floor |λ|, then transform (task H).
- Wall time with Internal: 25.0 s optimizer overhead vs 16.1 s potential time (ANC: 3.2 s vs
  41.0 s). Halving the overhead saves 30 % of total time.
- Replaying the traces with an energy-and-gradient stop (two consecutive passes, Tight
  recheck kept) gives 0.78× xtb; the SR1/BFGS blend gives a small extra gain (0.927 → 0.912); GEDIIS,
  contacts, H-bond primitives: no measurable gain. The predicted SCF benefit of
  extrapolating the wavefunction guess is ≤ 7 % of wall time; deferred.

### After round 3 (TRIC overhead cut 15×, stopping-rule option)

- Recommends shipping Internal + Lindh seed + BFGS + Standard convergence + Tight recheck:
  143/154 endpoints within 1 µEh of the tight reference, against 113/154 with the
  energy-and-gradient stop (which saves 560 evaluations and 4.8 s of 17.4 s). The SR1/BFGS blend saves
  33 evaluations but costs more optimizer time than it saves.
- A middle-ground stop (Standard OR two passes with |g| < 3e-4 and |ΔE| ≤ 5e-7) keeps all 143
  energy passes in a replay but retains only 39 % of the saving; not pursued further.
- On short runs the remaining gap to xtb is the convergence tail and the Tight recheck
  (14 starts with ≤ 4 atoms: 93 calls vs xtb's 79, all of the difference from the recheck).
- At 40–70 atoms the optimizer is 1.1 of 10.9 s; halving all optimizer time would save 5 %.

## Results

### Desktop follow-up, 28 November 2026

The desktop optimizer sends a gradient request at each trial geometry. The
electronic calculation already restarts from the preceding wavefunction in the
same worker. The client used to sleep for up to 5 ms whenever a nonblocking
read found no data. On macOS and Linux it now wakes when the worker writes its
reply. This particularly helps small molecules whose gradients finish inside
one polling interval. The maximum wait between cancellation checks stays 5 ms.

We timed `--cli calculate --task optimize` end to end on an Apple M4.

| Workload                    | Baseline `e9e69270f` | Optimized | Accepted steps, both |
| --------------------------- | -------------------: | --------: | -------------------: |
| GFN2 water                  |              64.2 ms |   18.3 ms |                    4 |
| GFN2 caffeine               |              78.1 ms |   35.1 ms |                    6 |
| GFN2 caffeine, atom 1 fixed |              78.1 ms |   35.3 ms |                    6 |
| GFN-FF caffeine             |              80.4 ms |   24.7 ms |                    6 |
| GFN2 ritonavir (98 atoms)   |              1.814 s |   1.622 s |                   50 |

Each number is the median of five runs after warm-up, alternating builds
at four requested threads. Every pair produced the same final energy and XYZ,
including the fixed carbon. The QR eigensolver also skips rotations of unused
columns. Isolated 4×4 eigensolves fell from 0.97 to 0.84 µs and 9×9 solves
from 4.19 to 3.60 µs, with identical eigenvalues and eigenvectors. The whole-job timings
measure both changes together.

Upstream xTB uses an approximate normal-coordinate optimizer for molecules.
Wang and Song's TRIC includes fragment translations and rotations, which is
relevant to flexible molecules and complexes. In the 154-start ReShiki
comparison below, TRIC with the existing stopping rule recovered the tight
reference energy on 143 starts. The faster energy-and-gradient stopping rule
recovered it on 113. This follow-up therefore targets time per step and keeps
the numerical stopping rule. [xTB geometry optimization](https://xtb-docs.readthedocs.io/en/latest/optimization.html)
and [Wang and Song, 2016](https://doi.org/10.1063/1.4952956).

To check endpoint quality independently, we selected the median-size starting
geometry from each of the 53 groups in Marek Sierka’s gas-phase GFN2
benchmark, sorting atom-count ties by case name. The groups cover covalent,
flexible, open-shell, charged, noncovalent and metal-containing systems.
Both builds used the manifest charge and low-spin multiplicity consistent
with the electron count. Five selected cases required one unpaired electron
although the manifest lists zero, including neutral C₂H₅O (`g55_rse43__P10`).
The baseline and optimized application converged on all 53 with identical
accepted step counts, energies and output XYZ at CLI precision (eight decimal
places in Å). After rigid alignment, 50 of 53 endpoints in each build were
within 0.1 Å heavy-atom RMSD of the published Hessian-verified geometry.
[Sierka benchmark, version 3.0](https://zenodo.org/records/21135676).

We also ran a separate trust-radius experiment on one median-size starting
geometry from each of the dataset's 53 groups. Both settings used the same
single-threaded GFN2 worker, Normal convergence and low-spin multiplicity
consistent with electron parity. Increasing the initial/maximum global radius
from 0.3/0.5 to 0.5/1.0 reduced total gradient calls from 1,887 to 1,812.
The median stayed at 29. The wider radius improved 32 cases, tied on six and
cost more calls on 15. All 53 converged under both settings, and 50 of 53
endpoints under each setting were within 0.1 Å heavy-atom RMSD of the reference.

Individual endpoints explain why the default stays at 0.3/0.5. On
`g55_alk8__li3_me`, the wider setting finished 326 µEh higher and moved from
0.0008 to 0.0556 Å RMSD against the reference. On `tm_tmg145__tc_VICLIC` it
improved the RMSD but needed 113 evaluations compared with 84. A future
trial could instead adjust the curvature model when fragments move and reuse
earlier gradient differences in that updated model. Tsypin et al. found that
both the curvature model and this gradient history contributed to AutoSella-F's
performance. The benefit in ReShiki still needs a comparable test.
[Tsypin et al., 2026 preprint, section 4.3](https://arxiv.org/html/2610.06577v2).

### Pure Rust factorization follow-up

The geometry optimizer repeatedly factors small symmetric matrices when
calculating a step. At `718c88338`, up to dimension 256 it computed one Cholesky pivot and
the entries below it before moving to the next column. This removes a diagonal
check from the inner loop and preserves the order of each floating-point dot
product. Wider matrices at that checkpoint used the original row traversal. Both implementations
are pure Rust. The worker used the Rust `faer` backend for the electronic
calculation in these measurements.

At that checkpoint the packaged macOS executable had no direct LAPACK,
BLAS or Accelerate linkage. Current [macOS workers](../xtb-worker.md#cpu-calculations-on-macos)
use Accelerate for Orb inference and eligible xTB eigenproblems.
The worker removes the `AXTB_LAPACK` and `AXTB_LAPACK_BLAS`
environment overrides. Supplying a nonexistent LAPACK library path and enabling
the BLAS override gave the same g-xTB water energy and gradient as a clean
environment.

On the Apple M4, five alternating runs with the same single-threaded GFN2 worker
gave the following medians. Optimizer overhead is elapsed time outside calls to
the potential. These runs start with an open worker and exclude CLI startup.

| Starting geometry   | Optimizer overhead before / after | Complete optimization before / after |
| ------------------- | --------------------------------: | -----------------------------------: |
| Glutamine, 29 atoms |                  16.55 / 15.28 ms |                   163.73 / 163.52 ms |
| Codeine, 43 atoms   |                  46.55 / 43.89 ms |                   433.86 / 430.67 ms |

The gain is measurable in the optimizer itself. The electronic calculation
dominates both complete runs. Each accepted step and the final outcome
matched the previous implementation on both GFN2 inputs and on 20 seeded
MMFF drugs run with and without a fixed atom. Replaying aspirin, propranolol
and imatinib under MMFF took about 7–9% less time. Factor tests compare
individual bits around the traversal cutoff, at scales from 1e-250 to 1e250,
under signed shifts and on rejected pivots.

### g-xTB validation

ReShiki uses the Rust implementation of g-xTB 2.0.1 and its embedded parameter
tables. The geometry optimizer requests analytic energy gradients from this
worker. The measurements below used the
[implementation at revision 9d0388c9](https://github.com/Ameyanagi/axtb/blob/9d0388c9e9d81c43c0e7bba01c0ccf706a88fc91/crates/gxtb/README.md)
and [upstream 2.0.1 release](https://github.com/grimme-lab/g-xtb/releases/tag/v2.0.1).

Using the upstream program conventions (`--conventions xtb-6.8`) and
`--accuracy 0.0001`, water, acetate, triplet oxygen and UF₆ matched the
captured reference energies within 3.2 × 10⁻¹¹ Eh. The largest absolute
gradient component difference was 3.2 × 10⁻¹² Eh/bohr.
[Upstream program reference outputs](https://github.com/Ameyanagi/axtb/tree/9d0388c9e9d81c43c0e7bba01c0ccf706a88fc91/crates/gxtb/tests/reference_v2).

The ten CLI optimization comparisons used water, caffeine, caffeine with a
fixed carbon, and seven additional starting geometries including an anion,
a radical cation and ferrocene. Each converged with the same accepted steps,
energy and output XYZ across the original baseline and both PR builds.
These are comparisons between g-xTB runs. The published reference minima
for the 53-case GFN2 study use a different potential. The packaged worker
also preserved a fixed oxygen on water, returned unrestricted orbitals for
triplet O₂ and an analytic Hessian for water, and reported the expected errors
for invalid spin and an exhausted SCF iteration limit.

End-to-end g-xTB timings include CLI startup and use one requested thread.
On the Apple M4 we rotated the order of the three binaries, discarded one
warm-up and recorded five trials per build. Every timed run produced the same
endpoint and accepted step count.

| Molecule | Original baseline `e9e69270f` | First seven checkpoints `4abf2ba81` | Follow-up | Steps |
| -------- | ----------------------------: | ----------------------------------: | --------: | ----: |
| Water    |                      59.05 ms |                            19.94 ms |  21.39 ms |     3 |
| Caffeine |                     122.01 ms |                            83.84 ms |  83.76 ms |     6 |

The largest saving here came with the first seven checkpoints. The follow-up
water median was 1.45 ms higher than the first PR median. A separate 98-atom
ritonavir run converged in 49 steps and reproduced the previous g-xTB energy
and geometry. Its runtime was excluded from the table because compilation was
running concurrently.

```sh
reshiki --cli calculate --task optimize --method gxtb --threads 1 tests/fixtures/xtb/water.xyz
reshiki --cli calculate --task optimize --method gxtb --threads 1 --fix 1 tests/fixtures/xtb/caffeine.xyz
```

### Worker shutdown and g-xTB profiling

A one-thread water gradient exposed a delay after the calculation had
finished. Once the worker acknowledged the close request, the client could
sleep for a full 5 ms before checking its exit status. The client now starts
at 100 µs and doubles the interval up to 5 ms if the worker takes longer.
Each check still enforces the deadline and cancellation, reads trailing output
and diagnostics, and checks the worker's exit status.

On the Apple M4 we timed the public session API against the same packaged
worker, alternating clients from `4d1660cbd` and the new build in eight
rounds. Each round had one warm-up and eight recorded sessions per client.
The median time inside `Session::close` fell from 6.29 to 0.92 ms.
The complete start, open, g-xTB water gradient and close sequence fell from
12.20 to 6.68 ms. Every session returned the same energy bits.

We also timed full CLI optimizations, including process startup and shutdown,
using one thread and eight interleaved trials per build after warm-up.

| Method   | Molecule | At `4d1660cbd` | New build |
| -------- | -------- | -------------: | --------: |
| g-xTB    | Water    |       17.26 ms |  11.74 ms |
| g-xTB    | Caffeine |       83.37 ms |  78.23 ms |
| GFN2-xTB | Water    |       17.06 ms |  11.80 ms |
| GFN2-xTB | Caffeine |       36.94 ms |  31.47 ms |

A separate sample of a one-thread, 98-atom ritonavir optimization shows where
larger g-xTB jobs spend their time. Of 3,352 stacks sampled on the worker's
main thread, 3,230 were in the electronic calculation. Of those, 1,627 were
in the self-consistent field calculation, 1,122 in the analytic gradient
and 481 in per-geometry setup. The optimization converged in 49 steps.
These counts describe the sampled part of one run. The analytic gradient
sample includes repeated zero-filling in the overlap-derivative routine
`overlap_grad_coeff`. A follow-up experiment could measure how much of that
initialization each shell pair needs, then check energy, gradient and
trajectory parity on neutral and open-shell cases.

### Wider geometry optimizer matrices

Four rows can use the same input vector while each row keeps its original
four partial sums and floating-point operation order. The optimizer uses
this in matrix-vector products and, above dimension 256, when calculating
entries below the same Cholesky pivot. The kernels use ordinary Rust on both
native and WebAssembly targets.

To isolate the math inside a real optimization, we recorded every GFN2
energy and gradient for ritonavir (98 atoms), then replayed them with the
original and new optimizers. Each replay checked the requested accuracy and
every coordinate bit before returning a recorded gradient. The complete
accepted trajectories and final outcomes matched for free ritonavir, ritonavir
with its first atom fixed and free codeine. The same checks passed for three
g-xTB trajectories (water, caffeine and ritonavir).
[Ritonavir starting geometry, ETKDGv3 seed 42 and MMFF94s](https://github.com/Ameyanagi/ReShiki-evidence/blob/a993daf403648b1da73c2140edf389a13ce30d9d/pr-reviews/pr1452/mols/ritonavir.xyz).

| Trajectory                   | Steps / evaluations | Optimizer replay at `4d1660cbd` | Batched rows |
| ---------------------------- | ------------------: | ------------------------------: | -----------: |
| GFN2 ritonavir, free         |             50 / 54 |                       240.81 ms |    206.00 ms |
| GFN2 ritonavir, atom 1 fixed |             53 / 56 |                       247.14 ms |    212.16 ms |
| g-xTB ritonavir, free        |             49 / 55 |                       254.43 ms |    220.83 ms |

The timings are medians of five alternating rounds on the Apple M4 and
exclude electronic calculations. Free codeine changed from 44.95 to 43.81 ms.
Isolated 600- and 1,200-dimensional factorizations ran 1.43× and 1.64×
faster on arm64 and 1.45× and 1.43× faster in WebAssembly. Tests compare
factor bits and cover the 255/256/257 crossover, incomplete groups of four,
signed shifts, very large and small numbers, and failed pivots.

### Earlier 154-start comparison

Test set: 77 molecules, 154 starts (Baker-set molecules rebuilt from SMILES, 20 drugs, 4
floppy chains, 5 rings/macrocycles, 11 ions and radicals, 8 metal complexes; ETKDG and
ETKDG+MMFF94 starts for SMILES cases, given and noised (σ = 0.1 Å) starts for XYZ cases).
GFN2-xTB from axtb, one thread per optimization. "Evaluations" are energy+gradient calls,
including rejected trials and, where enabled, the Tight recheck. xtb counts are its `CYCLE` blocks (each one
SCC + gradient), not counting its separate initial and final single points (308 more calls).
Ratio = geometric mean over starts of our evaluations / xtb's. Quality: final energy within
1 µEh of a tight reference (lowest minimum found from that start by any method, re-optimized
at Tight), or heavy-atom RMSD < 0.1 Å to it.

### Winner and the two baselines

| Optimizer                                          | Evaluations (sum / median) | Ratio vs xtb | Within 1 µEh | Same minimum | Wall, serial, Arch Linux x64 |
| -------------------------------------------------- | -------------------------: | -----------: | -----------: | -----------: | ---------------------------: |
| `xtb --opt normal` (6.8.0)                         |                 3,674 / 16 |         1.00 |           58 |          126 |             34.5 s (process) |
| #1415 ANC-RFO                                      |                 6,689 / 23 |         1.57 |          128 |          141 |                       43.6 s |
| **TRIC internal (new default, Tight recheck off)** |           **2,663 / 14.5** |     **0.85** |      **143** |      **144** |                   **17.2 s** |
| TRIC internal + Tight recheck (before frequencies) |               2,818 / 15.5 |         0.93 |          143 |          144 |                       17.2 s |
| TRIC + energy-gradient stop (option)               |                 2,251 / 12 |         0.79 |          113 |          142 |                       13.1 s |

Per set (ratio vs xtb, TRIC with the Tight recheck): drugs 0.71, floppy 0.80, rings 0.81, charged/open 0.99,
metals 1.04, Baker 1.10. Wall time includes the engine: axtb's GFN2 gradient here is about
5 ms per call against xtb's about 7 ms (both including SCF), so the evaluation ratio is the
fair optimizer comparison and the wall ratio is what a user sees.

### One change at a time

Against the method it modifies (sum of evaluations over the 154 starts; Hessian cost in
gradient equivalents measured by time):

| Change                                                            | Base → with change                      | Verdict                                                                                       |
| ----------------------------------------------------------------- | --------------------------------------- | --------------------------------------------------------------------------------------------- |
| TRIC delocalized internals instead of ANC                         | 6,689 → 2,818                           | **won** (all sets)                                                                            |
| TRIC overhead work (sparse B, factor reuse, cheap chart checks)   | optimizer 25.0 s → 1.9 s                | **won**                                                                                       |
| SCF restart from the previous wavefunction (axtb default) vs cold | 70k → 34k SCF iterations                | **won** (kept, potential side)                                                                |
| Tight final recheck off                                           | 2,818 → 2,663                           | same quality; **adopted** for plain optimization (owner, 25 Nov); stays on before frequencies |
| Energy+gradient stop instead of displacement test                 | 2,818 → 2,258                           | faster, 30 fewer endpoints within 1 µEh; option                                               |
| GFN2 analytic Hessian start                                       | 2,818 → 3,291 + 1,442 Hessian           | lost                                                                                          |
| GFN-FF analytic Hessian start (after the seed repair)             | 2,818 → 3,452 + 120                     | lost                                                                                          |
| GFN2 Hessian below 20 atoms                                       | 2,818 → 2,919 + 467                     | lost                                                                                          |
| GFN-FF pre-optimization                                           | 17.4 s → 23.2 s                         | lost                                                                                          |
| Adaptive SCF accuracy (Coarse early)                              | ANC 6,689 → 7,005                       | lost                                                                                          |
| Farkas–Schlegel SR1/BFGS update                                   | 2,818 → 2,785                           | tie (more optimizer time)                                                                     |
| Damped BFGS                                                       | ANC 6,689 → 6,676                       | tie                                                                                           |
| GDIIS / GEDIIS                                                    | ANC 6,689 → 6,789 / 6,609; TRIC → 2,835 | tie or lost                                                                                   |
| Per-atom trust radius                                             | TRIC 2,818 → 3,576; ANC 6,689 → 6,677   | lost                                                                                          |
| Global trust 0.5 start / 1.0 max                                  | 2,818 → 2,770                           | small win, not adopted (ANC fallback untested)                                                |
| Nonbonded contact curvature                                       | 2,818 → 2,850                           | tie                                                                                           |
| Rebuild on poor prediction instead of every 30 steps              | 2,818 → 2,822                           | tie                                                                                           |
| Curvature floor 1e-4 / 1e-2 (ANC)                                 | 6,689 → 6,466 / 7,193                   | small / lost                                                                                  |
| Reject ratio 0.05 (ANC)                                           | 6,689 → 6,680                           | tie                                                                                           |
| Cartesian L-BFGS                                                  | 10,281                                  | lost                                                                                          |

MMFF94 (20 drugs, `examples/mmff_benchmark.rs`): TRIC 551 evaluations vs ANC 1,777 with the default (571 vs 1,797 with the Tight recheck), but on a
0.1 ms force field ANC is still faster in wall time; GFN-FF: TRIC 3,736 vs ANC 7,709
evaluations (0.89× xtb `--gfnff --opt`).

### What the design partner predicted vs what happened

- Predicted ~20 % from internals; measured 58 % fewer evaluations than ANC (2.4×), because
  ANC's global trust radius and its displacement-limited tail were worse than expected.
- Predicted that trust-radius control (per-atom) would matter as much as coordinates; per-atom
  trust lost for both methods.
- Predicted GFN-FF Hessian seeding would save 15–35 % on drugs; it lost (+28 % on drugs),
  also after repairing the indefinite seed.
- Predicted GDIIS/GEDIIS and update changes would give at most a few calls: confirmed.
- Its overhead diagnosis (re-diagonalization in every back-transformation iteration) was
  right: the fix cut TRIC overhead 15×.

## References

The verified references for the shipped optimizer, with BibTeX keys, are in
[References for xTB features](../references/xtb.md).

- J. Baker, J. Comput. Chem. 14, 1085 (1993). doi:10.1002/jcc.540140910
- J. Baker, A. Kessi, B. Delley, J. Chem. Phys. 105, 192 (1996). doi:10.1063/1.471864
- V. Bakken, T. Helgaker, J. Chem. Phys. 117, 9160 (2002). doi:10.1063/1.1515483
- A. Banerjee, N. Adams, J. Simons, R. Shepard, J. Phys. Chem. 89, 52 (1985). doi:10.1021/j100247a015
- S. R. Billeter, A. J. Turner, W. Thiel, Phys. Chem. Chem. Phys. 2, 2177 (2000). doi:10.1039/A909486E
- E. Bitzek et al., Phys. Rev. Lett. 97, 170201 (2006). doi:10.1103/PhysRevLett.97.170201
- J. M. Bofill, J. Comput. Chem. 15, 1 (1994). doi:10.1002/jcc.540150102
- P. Császár, P. Pulay, J. Mol. Struct. 114, 31 (1984). doi:10.1016/S0022-2860(84)87198-7
- Ö. Farkas, H. B. Schlegel, J. Chem. Phys. 111, 10806 (1999). doi:10.1063/1.480484
- Ö. Farkas, H. B. Schlegel, Phys. Chem. Chem. Phys. 4, 11 (2002). doi:10.1039/B108658H
- T. H. Fischer, J. Almlöf, J. Phys. Chem. 96, 9768 (1992). doi:10.1021/j100203a036
- E. Garijo del Río, J. J. Mortensen, K. W. Jacobsen, npj Comput. Mater. 5, 120 (2019).
  doi:10.1038/s41524-019-0254-2 (paper only)
- S. Grimme, C. Bannwarth, P. Shushkov, J. Chem. Theory Comput. 13, 1989 (2017) (ANCopt).
  doi:10.1021/acs.jctc.7b00118; xtb documentation, "Geometry Optimization",
  https://xtb-docs.readthedocs.io/en/latest/optimization.html
- E. D. Hermes, K. Sargsyan, H. N. Najm, J. Zádor, J. Chem. Theory Comput. 18, 6974 (2022) (Sella). doi:10.1021/acs.jctc.2c00395
- X. Li, M. J. Frisch, J. Chem. Theory Comput. 2, 835 (2006). doi:10.1021/ct050275a
- R. Lindh, A. Bernhardsson, G. Karlström, P.-Å. Malmqvist, Chem. Phys. Lett. 241, 423 (1995). doi:10.1016/0009-2614(95)00646-L
- R. Meyer, A. W. Hauser, J. Chem. Phys. 152, 084112 (2020). doi:10.1063/1.5144603
- J. Nocedal, S. J. Wright, Numerical Optimization, 2nd ed., Springer (2006).
- D. Packwood et al., J. Chem. Phys. 144, 164109 (2016). doi:10.1063/1.4947024
- C. Peng, P. Y. Ayala, H. B. Schlegel, M. J. Frisch, J. Comput. Chem. 17, 49 (1996).
- M. J. D. Powell, in Numerical Analysis, Lecture Notes in Mathematics 630, 144 (1978).
- P. Pulay, G. Fogarasi, J. Chem. Phys. 96, 2856 (1992). doi:10.1063/1.462844
- H. B. Schlegel, Theor. Chim. Acta 66, 333 (1984). doi:10.1007/BF00554788
- S. Spicher, S. Grimme, Angew. Chem. Int. Ed. 59, 15665 (2020) (GFN-FF). doi:10.1002/anie.202004239
- M. Swart, F. M. Bickelhaupt, Int. J. Quantum Chem. 106, 2536 (2006). doi:10.1002/qua.21049
- A. Tsypin et al., "Optimizing the Optimizer: Language Models Discover Faster Molecular
  Relaxation Algorithms", arXiv:2610.06577 (2026).
- L.-P. Wang, C. Song, J. Chem. Phys. 144, 214108 (2016). doi:10.1063/1.4952956
