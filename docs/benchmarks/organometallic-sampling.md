# Organometallic metadynamics checks

The [integration suite](../../crates/xtb-jobs/tests/organometallic_sampling.rs)
imports XYZ models and runs the shared conformer request through the calculation
worker. It uses 27 starting geometries, counting the two Rh configurations and
the two Ru hydride arrangements separately. The idealized coordinates are
constructed in the test, except for the repository's
[ferrocene](../../tests/fixtures/xtb/ferrocene.xyz) and
[diruthenium](../../tests/fixtures/xtb/diruthenium_tetrahydride.md) fixtures.
The inputs represent isolated species without solvent or counterions.

The timing tables below use the Quick schedule and cover the original 21 inputs. Six later cases
test Cl/Br exchange at two piano-stool centres and four additional Ru₂H₄
ligand pairs. The substituted ring positions in the synthetic examples
are specified by connectivity. These tests do not measure recovery from
a 2D drawing.

The worker test also accepts `RESHIKI_SEARCH_EFFORT=standard` or `RESHIKI_SEARCH_EFFORT=thorough`. Set `RESHIKI_SEARCH_STARTS=5` or higher to exercise restarts.

## What the checks measure

The ordinary test verifies model selection and rejects a displaced metal for
each case. It checks that the four-bridge Ru seed accepts the four-bridge
g-xTB reference geometry and rejects the two-bridge GFN2 minimum.

The Rh pair exposes a failure of distance checks alone. Exchanging a chloride
and carbonyl converts cis-[RhCl₂(CO)₂]⁻ to trans while preserving each
Rh–donor length and the complete contact graph. The original screen accepted
that swap. The revised screen keeps the opposite donor pairs of clearly
square-planar and octahedral sites. The test rejects the swap and checks the
Cl–Rh–Cl angle in every returned Rh geometry.

The [geometry regressions](../../crates/optimize/src/conformers/metadynamics/tests.rs)
also exchange an axial hydride with an equatorial ligand at a five-coordinate
centre, and invert just one axis of an octahedron. Both changes leave
metal–donor distances intact. The revised screen rejects both and accepts
a proper rotation. A multiply bound ligand may obscure which pairs are
opposite, so the screen skips ambiguous assignments.

The worker test validates each trajectory's elements, charge, multiplicity,
finite coordinates, energy order and energy span. It independently compares
all pair contacts before and after the search. For this panel the distance
cutoffs are 2.00 Å for metal–H, 2.70 Å for metal–halogen, 3.30 Å between
metals, 2.53 Å for other metal contacts, 1.28 Å for other H contacts and
1.76 Å otherwise. The test also checks for atom overlaps. These thresholds
are specific to the test molecules.

## Reproduction

From the repository root, set `RESHIKI_SEARCH_TEST_WORKER` to the absolute path
of an xTB-enabled ReShiki executable. For OrbMol also set
`RESHIKI_MLIP_TEST_WEIGHTS` to the OrbMol-v2 FP16 safetensors file.

```sh
cargo test -p reshiki-xtb-jobs --test organometallic_sampling

cargo test -p reshiki-xtb-jobs --test organometallic_sampling -- --ignored --nocapture

RESHIKI_SEARCH_METHOD=gfnff \
  RESHIKI_SEARCH_CASES='Bu2Zn,BuMgBr,Me2Zn,PdMe2(en),cis-Rh,trans-Rh,ferrocene,Ni(CO)4,Cr(CO)6,Cr(CO)4(en),CpMn(CO)3,HCo(CO)4,Fe(CO)5' \
  cargo test -p reshiki-xtb-jobs --test organometallic_sampling -- --ignored --nocapture

RESHIKI_SEARCH_METHOD=orbmol RESHIKI_SEARCH_STARTS=3 \
  cargo test -p reshiki-xtb-jobs --test organometallic_sampling -- --ignored --nocapture

RESHIKI_SEARCH_CASES='Bu2Zn,BuMgBr,PdMe2(en),Cr(CO)4(en)' RESHIKI_SEARCH_STARTS=12 \
  cargo test -p reshiki-xtb-jobs --test organometallic_sampling -- --ignored --nocapture
```

## Results

Measured on macOS arm64 with the ReShiki 0.18.0 worker, CPU OrbMol-v2 FP16
and the search code in this checkout. Both searches use seed `0x52534b`,
a 15 kcal/mol window, 0.50 Å heavy-atom RMSD clustering and one representative
per cluster. The start count includes the initial structure. The columns give
the number of ranked conformers retained for each input.

| Input                                             | GFN2-xTB, 4 starts | OrbMol-v2, 3 starts |
| ------------------------------------------------- | -----------------: | ------------------: |
| Ni(CO)₄, [Co(CO)₄]⁻, Fe(CO)₅, Cr(CO)₆, [Mn(CO)₆]⁺ |             1 each |              1 each |
| HCo(CO)₄, Mn₂(CO)₁₀                               |             1 each |              1 each |
| CpMn(CO)₃, (η⁶-C₆H₆)Cr(CO)₃                       |             1 each |              1 each |
| Ferrocene, ferrocenium (doublet)                  |             1 each |              1 each |
| cis- and trans-[RhCl₂(CO)₂]⁻                      |             1 each |              1 each |
| [PtCl₃(η²-C₂H₄)]⁻                                 |                  1 |                   1 |
| PdMe₂(en), Cr(CO)₄(en)                            |             1 each |              1 each |
| Me₂Zn                                             |                  1 |                   1 |
| n-Bu₂Zn                                           |                  3 |                   2 |
| n-BuMgBr                                          |                  2 |                   1 |
| Cp*₂Ru₂H₄, four bridging H                        |           excluded |                   2 |
| Cp*₂Ru₂H₄, two bridging and two terminal H        |                  1 |                   1 |

GFN2 returned 23 ranked geometries for 20 of 21 inputs. All 80 starts from
those 20 inputs passed minimization and screening. The asymmetric four-bridge
Ru seed changed coordination during initial relaxation, so the search stopped
before generating the four requested starts. This agrees with the
[known change in hydride contacts](../../tests/fixtures/xtb/diruthenium_tetrahydride.md).
OrbMol retained 23 geometries across all 21 inputs, with 63 of 63 starts
passing minimization and screening. Both methods retained the supplied
hydride arrangement in every returned geometry.

With 12 GFN2 starts per case, n-Bu₂Zn gave five ranked conformers and
n-BuMgBr gave two. The best n-BuMgBr energy fell from −17.81874230 to
−17.82202789 hartree, an improvement of 2.06 kcal/mol despite the same
number of clusters. Both ethylenediamine chelates gave one conformer.
Screening removed one of 12 Pd proposals and two of 12 Cr proposals
before minimization. All 45 remaining starts converged.

GFN-FF passed the 13 closed-shell cases listed in the reproduction command.
All 52 starts converged. Four starts per input produced 17 ranked structures,
including three for n-Bu₂Zn and two each for n-BuMgBr and cis-[RhCl₂(CO)₂]⁻.

## Limits

Short searches can miss lower minima. These results test coordination
retention and sampling behavior. They do not establish experimental
energy accuracy, the preferred spin state or complete conformer coverage.

The initial symmetry search ran out of mappings on several structures,
including ferrocene and Cr(CO)₆. Constraining mappings to preserve opposite
pairs reduces the possibilities for six equivalent octahedral donors from
720 to 48. Metal metadynamics now permits 256 mappings, enough for the 200
graph symmetries of ferrocene. If symmetry matching still reaches its limit,
RMSDs can be too large and equivalent structures can occupy separate clusters.

## Expanded Ru₂H₄ sampling

In separate three-start OrbMol-v2 FP16 runs, all five ligand pairs retained
ten Ru–ring carbon contacts and four hydride bridges in their lowest-energy
structure. The second column counts starts reaching minimization.

| Ligands                               | Minimized | Retained | Lowest Ru–Ru (Å) |
| ------------------------------------- | --------: | -------: | ---------------: |
| Cp* / Cp*                             |         3 |        2 |            2.441 |
| Cp / Cp                               |         3 |        1 |            2.436 |
| MeCp / MeCp                           |         2 |        1 |            2.438 |
| 1,3-Me₂Cp / Cp*                       |         3 |        1 |            2.441 |
| 1,2,4-tri-tert-butyl Cp on both sides |         3 |        1 |            2.436 |

The Cp* reference starts from a constructed geometry based on published
metrics. The other four are synthetic checks. Symmetry enumeration for
the bulky pair reached the cap, so clustering may overestimate RMSD.
GFN2-xTB rejected all five four-bridge seeds during initial relaxation.
A separately supplied two-bridge Cp* geometry retained two bridges.
The energy ranking therefore depends on which coordination environment
the input and method preserve.

## Standard with five starts

On Apple Silicon, a five-start GFN2-xTB search across all 27 inputs retained
22 complexes and excluded the five four-bridge Ru₂H₄ seeds during the initial
relaxation. Of the 110 attempts on the other complexes, 109 passed screening
and minimization. One proposal for [CpFe(CO)ClBr]⁻ failed the geometry check.
All 22 searches restarted their second trajectory from a screened minimum.
The final ensembles contained 27 structures, including four for n-Bu₂Zn and
three for n-BuMgBr. These counts describe a fixed-seed run.

## From drawing to model

For the Ru₂ series in [Shimogawa, Takao and Suzuki](https://doi.org/10.1021/om401035y),
draw both five-membered faces with fixed multi-centre contacts. Show every
bridging atom explicitly, bonded to both metals. The regression cases in
[metal_cluster/tests.rs](../../crates/io/src/geometry/metal_cluster/tests.rs)
start at zero depth with no saved model. Check formula, the two contacts
of every bridge, and separation between substituents before launching
a calculation. Compare predictions to the [deposited structures](https://doi.org/10.1021/om401035y.s001)
only after ranking. A relaxation begun from a crystal is a separate control.

For flat inputs 2b, 4 and 12, reflecting just the left Cp drawing while
preserving atom order and connectivity now produces identical XYZ starts.
This tests orientation sensitivity, independently of the fit to diffraction data.

For compound 12 we compared Quick and Standard with the same flat input, five
attempts, seed `0x52534b`, OrbMol-v2 FP16, neutral singlet, gas phase, 0.5 Å
clustering and a 15 kcal/mol window. No experimental coordinates entered the search.
For each preset we aligned its lowest-energy structure to the deposited molecule
by proper rotation and graph-preserving heavy-atom correspondence. The 40-heavy-atom
RMSD was 2.858 Å for Quick and 0.560 Å for Standard. The Ru–Ru distance was
2.577 Å and 2.548 Å respectively, compared with 2.546 Å in the crystal. Both
predictions retained all ten Ru–Cp carbon contacts. A separate relaxation from
the crystal gave 0.562 Å RMSD.

We used this series to refine the search. These are development checks on a
single seed. The internal symmetry enumeration reached its cap for compound 12,
so the search may keep near-duplicates. The external fit used an independent
graph comparison. Agreement with one crystal gives no guarantee of a global
minimum or the same accuracy on other complexes.

For the ML potential, see the [OrbMol-v2 model card](https://huggingface.co/Orbital-Materials/orbmol-v2)
and [Orb-v3 architecture](https://arxiv.org/abs/2504.06231).
