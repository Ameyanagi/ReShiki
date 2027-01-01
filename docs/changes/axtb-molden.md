# Seeing g-xTB orbitals from axtb

Open the [Cartesian HCl file](../../tests/fixtures/qc/axtb/HCl-cart.molden)
with `openScene(data, "molden")`. Select `showOrbital("HOMO")` at the default
isovalue and call `render({ rotation: [0.92388, 0.12, -0.34, 0.08] })`.
The earlier reader retained ten energies but could draw none of the orbitals.
All ten are now available. The molecule is neutral and has a singlet ground
state in this calculation.

![HCl without the requested orbital, with the earlier Cartesian d warning](../images/pr-reviews/axtb-molden/gxtb-before.png)

![The HCl HOMO has two lobes of opposite sign, and all ten orbitals are available](../images/pr-reviews/axtb-molden/gxtb-after.png)

The local page shows the returned SVG and the reader's warning or count of
available orbitals. Both captures used Chromium 159 on macOS, 780 × 475,
light theme and 100% zoom. The earlier build used
`@ameyanagi/reshiki-headless@0.18.1-0.web.51395524455`. The new build
includes the concurrent import and editor work on `4f74c1a4`.

The [five calculation fixtures](../../tests/fixtures/qc/README.md#axtb-axtb)
also cover pure d and f shells, Cartesian f shells and an open-shell chlorine
atom. The numerical tests compare signed orbital values at 32 points per
file with independent PySCF evaluations.
