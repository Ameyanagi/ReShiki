# Metadynamics conformer search

Select **Metadynamics** under conformer sampling to explore an existing 3D model. ETKDG remains the default. When a single molecule has no current model, the usual 3D builder can supply one. For a complex, start with the whole assembly in one model, check charge and spin, and choose an engine that supports the elements and electronic state. The search preserves frame order, including model hydrogens. A supplied model needs no ETKDG embedding or MMFF parameters.

## Method and provenance

The Rust implementation in `reshiki-optimize` and `reshiki-xtb-jobs` is independently written under MIT OR Apache-2.0 from the sampling ideas in [Pracht, Bohle and Grimme, PCCP 2020](https://doi.org/10.1039/C9CP06869D) and the aligned RMSD bias in [Pracht et al., JCP 2024, equations 15–16](https://doi.org/10.1063/5.0197592). No CREST source, data, executable, or bindings are used. ReShiki defines its own trajectory, crossover, screening and stopping rules.

1. **Relax the seed.** A job with a single start runs ordinary unbiased minimization. Larger searches first run up to 24 accepted optimization steps to reduce forces on imported or generated geometries. The relaxed seed occupies one slot.
2. **Divide the budget.** Spread the remaining attempts as evenly as possible across trajectories. Give each trajectory at least two attempts where possible. Let `f` count eligible torsions and ligand rotation axes, capped at ten. ReShiki chooses the following limits and integration lengths.

   | Search effort | Maximum trajectories | Steps per snapshot |
   | ------------- | -------------------- | ------------------ |
   | Quick         | 1                    | 40                 |
   | Standard      | 3 + floor(f / 5)     | 56 + 4f            |
   | Thorough      | 5 + floor(f / 3)     | 104 + 8f           |

   The desktop selects Standard for metadynamics. The library default preserves the earlier Quick schedule. Every trajectory starts with fresh velocities and a fresh history of up to 24 aligned geometries. Each has its own deterministic random stream. The thermostat, Gaussian standard deviation and hill height per fitted atom cycle through (450 K, 0.35 Å, 0.40 kcal/mol), (375 K, 0.50 Å, 0.28 kcal/mol) and (500 K, 0.28 Å, 0.52 kcal/mol). When Thorough has at least three trajectories, its last one uses unbiased dynamics at 360 K.

3. **Explore.** Langevin dynamics uses BAOAB splitting, a 0.75 fs step, 50 fs damping time and a 3 u lower mass bound. Proper quaternion alignment removes translation and rotation. Matching uses fixed heavy-atom indices, with all atoms used for hydrogen-only inputs. The gradient differentiates the minimized squared RMSD directly. A rejected snapshot resets dynamics to the current trajectory’s starting geometry.
4. **Recombine.** Where rotation axes exist, reserve a third of each trajectory’s attempts (rounded down) for torsions. Substituted η⁵ faces can raise this to one trial per face, capped at half the attempts. Standard and Thorough reserve at least one torsion trial when two attempts are available. Try collective ligand rotations first. A pendant substituted η⁵ ring can turn by one to four fifths of a revolution about the metal–centroid axis, preserving its five contacts. Standard and Thorough also try a half-turn of a different pendant face at the start of successive crossover batches. The half-turn starts from the input and falls back to a five-site rotation of a sampled geometry if it fails the screen. Tethered rings are excluded. Ordinary moves transfer a dihedral by rotating a connected branch around a drawn single bond. Nearly equal parental torsions instead yield a ±120° trial. Individual metal bonds, ring bonds including chelate closures, and axes lacking a heavy neighbor on each side are excluded. Thorough can combine a second torsion on alternate trials.
5. **Relax and restart.** Minimize each batch without bias. Start the next trajectory from the lowest converged, screened minimum across all earlier batches. A tie goes to the earlier proposal. If no minimum qualifies, restart from the original input with a fresh relaxation. For torsion donors keep up to six minima within the energy window, separated by at least 0.2 Å RMSD using fixed atom correspondence. If only one qualifies, use local trajectory geometries for crossover. The restart geometry consumes no additional slot.
6. **Rank together.** Only converged, screened results reach symmetry-aware deduplication and Butina clustering. The existing ranking and export code uses the resulting electronic energies. No bias energy or preliminary force-field energy enters the saved ensemble.

The starts setting is an attempt budget. Screening and failed minimizations can leave fewer structures. A fixed random seed reproduces the proposal stream for a deterministic potential. Worker, model and numerical differences can change the trajectory.

## Coordination and limits

For flat supported diruthenium drawings the builder uses ring connectivity and the metal axis to orient Cp ligands. Mirroring a flat ligand with the same atom ordering preserves the starting model. When the input has depth, its geometry still guides the fit.

The screen supplements the drawing with short 3D contacts using the existing covalent radii, with a factor of 1.25 for pairs involving a metal and 1.15 otherwise. It can retain multiple contacts for a bridging hydride or a bound ring. It checks distances, tetrahedral, piano-stool and octahedral handedness, and clearly opposite ligand pairs at four-, five- and six-coordinate metal centres before and after minimization. A bound on the longest edge of a minimum spanning tree limits drift of disconnected species without assigning extra bonds.

For a drawn double bond, the search compares the same two substituents in the starting model and each candidate. A dihedral less than 60° from cis or trans defines the starting orientation. The search rejects a flip or a loss of that orientation during sampling, restart selection and final ranking. It skips ambiguous starting orientations, cumulated double bonds and metal endpoints. The check follows atom identities and skips identical terminal substituents such as the two hydrogens of =CH₂. It has no isotope labels or full symmetry perception, so it may constrain equivalent multi-atom groups.

These geometric checks are approximate. Distorted, fluxional or weakly bound complexes may lose valid candidates or admit a rearrangement. The search targets conformers of the supplied coordination environment. It does not assign oxidation states, explore spin states, establish the global minimum, or measure equilibrium populations. Reported Boltzmann fractions describe only the retained energy-ranked ensemble. Symmetry matching respects opposite heavy-donor pairs. The enumeration cap is 256 mappings for metadynamics on metals and 128 otherwise, before adding any missing inverse mappings. See the [organometallic benchmark](../benchmarks/organometallic-sampling.md) for the test structures, results and remaining limitations.

To run the focused tests, use `cargo test -p reshiki-optimize --lib metadynamics` and `cargo test -p reshiki-xtb-jobs --lib conformers`. With an xTB-enabled executable in `RESHIKI_SEARCH_TEST_WORKER`, run `cargo test -p reshiki-xtb-jobs --lib metadynamics_discovers -- --ignored` for a pentane search.
