# Analytic Hessians with axtb 0.3.0

The [xTB worker](../xtb-worker.md) requests an analytic Hessian for GFN2-xTB, GFN-FF and g-xTB 2.0.1. The [upstream change to the g-xTB 1.1 default](https://github.com/atomsforhumanity/axtb/blob/v0.3.0/CHANGELOG.md#030-2026-12-15) applies to a different model.

## Reproduce the calculation

Start a fresh worker on macOS ARM64 for each method. For each run, send `hello` and record the engine revision. Send the following `open` and `compute` requests with [protocol 3 framing](../xtb-worker.md), followed by `close`. Replace `gfn2` with `gfnff` and then `gxtb`. The coordinates are in angstroms.

```json
{
  "id": 2,
  "op": "open",
  "numbers": [8, 1, 1],
  "positions": [
    [0, 0, 0.119262],
    [0, 0.763239, -0.477047],
    [0, -0.763239, -0.477047]
  ],
  "units": "angstrom",
  "method": "gfn2",
  "conventions": "axtb",
  "heap_bytes": 2147483648
}
```

```json
{ "id": 3, "op": "compute", "units": "angstrom", "gradient": true, "hessian": {} }
```

## Compare the responses

These screenshots summarize the returned values for water. The first run used the integrated desktop build with the [previous engine](https://github.com/Ameyanagi/axtb/tree/76dd66d8b1fa447b7306873c000167b96e2fc5bd). The second used the standalone ReShiki worker with the [updated engine](https://github.com/Ameyanagi/axtb/tree/ffa88b667964563f594d531bed9cb5e2f69b3753).

![Before the upgrade, the three water Hessians are analytic and the g-xTB single point takes 10 iterations](../images/pr-reviews/stack-upgrade/water-before.png)

![After the upgrade, the frequencies match and g-xTB uses the previous wavefunction for a three-iteration single point](../images/pr-reviews/stack-upgrade/water-after.png)

Each method returned a symmetric 9 × 9 Hessian. I compared the 81 binary double-precision entries per method before rounding. All 243 entries matched bit for bit. Total energies and all nine vibrational frequencies matched as well.

The g-xTB single point that follows the Hessian reused the reference wavefunction. Its largest gradient change was 4.18 × 10⁻⁹ Eh/bohr, and the oxygen Mulliken charge changed by about 1.20 × 10⁻⁷ e. The iteration counts describe this one input. Other geometries and convergence histories can give different results.
