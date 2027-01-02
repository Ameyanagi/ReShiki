# Orb molecular dynamics on Metal

With the Orb-v3 Conservative 20 OMat weights installed, run these commands from the repository root on a Mac with Metal. Both runs start from the same PE structure and use the same seed and temperature schedule.

```sh
reshiki --cli simulate assets/examples/polymers/pe.extxyz \
  --model orb-v3-conservative-20-omat --device gpu --task md \
  --temperature-schedule 0:300,100:500,200:300 --timestep-fs 0.5 \
  --seed 42 --save-every 10 --out pe-direct.extxyz

RESHIKI_ORB_RADIAL=hermite reshiki --cli simulate assets/examples/polymers/pe.extxyz \
  --model orb-v3-conservative-20-omat --device gpu --task md \
  --temperature-schedule 0:300,100:500,200:300 --timestep-fs 0.5 \
  --seed 42 --save-every 10 --out pe-hermite.extxyz
```

The 100 fs runs check that the calculation works. For longer runs, see the [polymer tutorial](cli-calculations.md#heat-and-cool-pe-pp-and-pet). Record the JSON summaries, including the backend and checkpoint digest. To check numerical agreement, compare energy, forces and stress **on the same coordinates**. Small force differences accumulate over many integration steps even with the same random seed.

## What runs automatically

- Metal receives eight cutoff-weighted radial values and 16 angular values for each directed edge. One SIMD group expands their outer product into 128 features directly in the GPU encoder input. This reduces the feature data copied into Metal by 81.25%. The forward calculation borrows the buffer used for edge gradients during the backward calculation.
- Metal retains the sender and receiver indices separately. The model compares the full ordered sequence on each side before reusing that side's grouping. A change to receiver order forces a rebuild even when the total edge count stays constant. The CPU and wgpu paths still assemble all 128 values on the host.
- For a single periodic structure with at least 128 atoms and multiple threads, the host can keep a list of candidate neighbors within the cutoff plus 0.8 Å. This requires every cell face spacing to exceed twice that enlarged radius. The list is rebuilt after a change of cell or atom count, or when any atom moves 0.4 Å from its reference position. The list is discarded if any row exceeds 256 candidates. Small cells keep their full periodic-image search.
- Distances, periodic shifts and nearest-neighbor rankings are evaluated every frame. The model's cutoff, neighbor cap, force frequency and default Bessel evaluation are unchanged.

## Optional radial interpolation

Set `RESHIKI_ORB_RADIAL=hermite` before launching ReShiki. This setting affects Orb models loaded in the process, including on the CPU. Omit the variable to use the direct Bessel formula. The worker adds `Hermite radial` to the backend description when enabled.

The table stores a cubic polynomial for each of eight Bessel channels on intervals of 1/256 Å from zero to 6 Å. The force calculation uses the derivative of the same polynomial. At 6 Å and above the direct formula runs. A checkpoint with a radial frequency above 8 in absolute value uses direct evaluation throughout. The table uses 192 KiB per model.

Keep the default for exact reproducibility or finite-difference calculations. Interpolation changes some low-order FP32 digits. Across 40 matching frames each of Si (512 atoms), PE (96), iPP (108) and PET (88) on an Apple M4, the largest observed changes were 0.000093 eV in total energy, 0.0000067 eV/Å in a force component and 0.000000068 eV/Å³ in a stress component. These measurements apply to the tested Orb-v3 Conservative 20 OMat trajectories. Other inputs can give different errors.

## Performance scope

On the same M4 with eight host threads, the median time to build a neighbor graph over 200 paired evaluations fell from 1.09 to 0.72 ms for 512 Si atoms and from 7.70 to 4.44 ms for 6,000 Si atoms. The first test used successive saved MD frames. The second cycled through ten slightly displaced diamond structures. These timings cover graph construction alone. Dense neural-network layers still dominate elapsed time. In paired Metal evaluations, the observed changes in total inference time were small and varied across materials. Measure a representative trajectory before choosing interpolation for speed.
