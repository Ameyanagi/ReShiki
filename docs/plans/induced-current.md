# Induced current and ACID grids

ReShiki prepares a Gaussian shielding calculation and displays externally
computed fields. A ground-state xTB density or orbital lacks the magnetic
response needed to construct either field.

## From a 3D geometry to cube files

1. Check the geometry, charge, multiplicity and coordinate axes. For a ring
   in the xy plane, choose +Z for a perpendicular external field. ReShiki
   writes its Gaussian NMR preset (PBE0/def2-TZVP with GIAOs) and adds
   `NoSymm`. The title records the axis for later use. The basis and method
   are starting choices. Check their suitability, particularly for heavy
   elements and open shells. Review the resources and checkpoint filename
   before submitting.
2. **Before running Gaussian**, configure the output required by your
   external current-density analyzer. A GIAO workflow typically needs basis
   data, the unperturbed density matrix and its first-order magnetic
   derivatives for the three Cartesian field directions. The starter does
   not configure a specific matrix export interface. Shielding values alone
   are insufficient. See the [magnetic response calculation for gaudiene](https://doi.org/10.1039/C6CP03808E)
   and the [Gaussian and GIMIC workflow for tetrazines](https://pmc.ncbi.nlm.nih.gov/articles/PMC9053762/).
3. In the external analysis, apply the chosen positive Cartesian field
   direction to the current-density susceptibility tensor. Save the three
   signed Cartesian components of that **one** vector field in identical
   units. For the scalar surface, export the anisotropy of the current
   response tensor separately. The magnitude of one vector field cannot
   determine this anisotropy. See the [GIAO response theory](https://doi.org/10.1039/D5SC00627A)
   and [Geuenich et al. on ACID](https://doi.org/10.1021/cr0300901).
4. Convert the results to single-field Gaussian cubes, preserving the
   geometry, coordinate frame and grid. Select the scalar, all three
   components, or all four files together. Use the same field direction
   when labelling the imported vectors in ReShiki. A different direction
   requires another external contraction and a new set of vectors.

| File        | Quantity                                 |
| ----------- | ---------------------------------------- |
| `ACID.cube` | Scalar anisotropy                        |
| `Jx.cube`   | Cartesian x component of current density |
| `Jy.cube`   | Cartesian y component of current density |
| `Jz.cube`   | Cartesian z component of current density |

The names are case insensitive. A prefix separated with an underscore,
hyphen, space or dot is allowed, as in `benzene_Jx.cub`. The names declare
the physical quantities. Cube metadata cannot verify the calculation,
field direction, physical units or current sign convention.

## Display limits

All fields must share dimensions, origin and voxel vectors within ReShiki's
cube tolerance after import. The current importer rejects grids that the
cube reader would have to downsample, and negative ACID values. For
the arrow preview, ReShiki divides each lattice axis into at most eight
bins and picks the largest nonzero vector by magnitude in each resulting
box. This keeps at most 512 arrows at actual sample locations. It favors
local peaks and can omit weaker currents. Only the strongest vector in each
projected display cell is drawn. The arrows are qualitative and
do not measure integrated ring-current strength.

The Rust implementation uses ReShiki's existing input writer and cube
reader. The scientific references describe the method. No external
current-density implementation is bundled or executed.
