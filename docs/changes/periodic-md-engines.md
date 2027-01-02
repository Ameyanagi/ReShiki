# Periodic MD engines and polymer cycles

Checked on an Apple M4 with 32 GB of memory. The measurements below refer to the local release build. Timings for one potential or material do not predict performance for another.

**Historical MACE results.** All MACE checks and timings on this page used the earlier standalone Metal helper. [Current builds](../mace-metal.md) link llmlip directly.

## Checks

- [Polymer FF](../polymer-force-field.md) passed energy derivatives against forces and strain derivatives against stress on PE, iPP and PET. Tests also covered periodic wrapping, cell replication, neighbor-list rebuilds and short-run energy conservation. In 3D Studio, the PE starter completed the 2,400-step heating and cooling preset and displayed frame 801 of 801, final temperature, pressure and displacement.
- [MACE-MP-0b3 Medium](../mace-metal.md) ran through the resident Metal helper. The silicon regression test passed. Each polymer starter completed a gradient calculation and a 200-step cycle. A 512-atom periodic silicon run completed 1,000 steps with 101 saved frames. The helper used the pinned llmlip.rs implementation. Agreement with that implementation checks integration and units, without establishing independent model accuracy.
- [Orb on Metal](../orb-metal-md.md) passed paired checks with direct radial evaluation and optional Hermite interpolation. The median time to build a 6,000-atom Si neighbor graph fell from 7.70 to 4.44 ms. The measured change in total inference time varied across inputs.
- In the desktop UI, MACE and Orb each completed a 200-step PE cycle with 201 frames and reported Metal FP32. The Studio suite passed 277 tests with one ignored. The combined xTB and MLIP build passed the CLI simulation tests and the text, JSON and agent skill contract checks. The documentation site includes CLI tutorials and model-specific instructions.

## Combined release build

The same executable completed a GFN2-xTB optimization of water in four steps and gradient and MD jobs with all three periodic engines on the 96-atom PE starter. For each model, the first MD frame’s energy agreed with the gradient calculation to within 0.001 eV.

MACE Metal also ran a 6,000-atom diamond Si supercell (10 × 15 × 5 conventional cells, 5.43 Å lattice constant, small initial displacements) with a 300 K target, 1 fs step, seed 42 and output every five steps. The 100-step job took 26.745 s, averaging 267 ms per step including startup, initial evaluation, integration and trajectory writes. All 21 saved frames had finite coordinates, forces and energies. The seven frames shared with a separate 30-step job were byte-identical. This is a full MD job on a base M4. A per-frame inference benchmark on an M4 Max measures a different workload on different hardware.

## Large polymer cells

The release CLI ran single-threaded Polymer FF on 2 × 2 × 2 replicas of the bundled starter cells. Each input used a 0.5 fs step and seed 42. The thermostat target ramped linearly from 300 K to 500 K by step 5,000 and back to 300 K by step 10,000. The CLI timings include trajectory writes. They are individual observations on this Mac.

| Material     | Atoms | Wall time | Saved frames | Final temperature |
| ------------ | ----: | --------: | -----------: | ----------------: |
| PE           |   768 |   15.26 s |          201 |             302 K |
| Isotactic PP |   864 |   16.22 s |          201 |             316 K |
| PET          |   704 |   10.72 s |          201 |             309 K |

The saved trajectories matched byte for byte on repeat evaluation with the same atom ordering. Every frame passed checks for atom count, periodicity, step, time and finite coordinates, forces, energy and temperatures. The larger-cell generators in the [10,000-step tutorial](../polymer-force-field.md#run-10000-steps-on-larger-cells) arrange sites along chains for structural analysis. Changing the atom order also changes which initial velocities a given seed assigns to each site.

We also ran 10,000 steps per cell at a constant 300 K with the same starting coordinates and seed. We mapped each initial site to the generator’s chain order using periodic coordinates and applied that permutation to every frame before analysis. For iPP, lateral packing averaged 0.151 over the final 0.5 ps after heating and cooling and 0.475 in the control. Both started at 1. The control shows that the idealized crystal can lose substantial order even without heating.

These 5 ps runs test an experimental, fixed-topology force field at fixed volume. The electrostatics have a short cutoff and PET uses approximate site assignments. The results cannot establish melting points, crystallization rates or crystalline fractions.
