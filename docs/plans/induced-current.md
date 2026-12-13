# Induced current and ACID grids

ReShiki prepares input files and displays externally computed fields.
A ground-state xTB density or orbital lacks the magnetic response needed
to construct either field. ReShiki never launches the external programs.

## Choose a starting point

Open **Interactions & topology → Ring currents · ACID** on a 3D model.
Choose **Field +**, select a preset and click **Save input…**. A ring in
the xy plane has its normal along Z. Check the coordinate frame, charge,
multiplicity, resources and any checkpoint filename before submitting.
The response starters use PBE0/def2-TZVP. Review the method and basis,
particularly for heavy elements and open shells.

| Preset        | File          | Next step                                                                                 |
| ------------- | ------------- | ----------------------------------------------------------------------------------------- |
| Gaussian GIAO | `current.gjf` | Configure the external analyzer’s required matrix export.                                 |
| Gaussian CSGT | `current.gjf` | Run Gaussian, then process its ACID data with a compatible analyzer.                      |
| ORCA / GIMIC  | `current.inp` | Retain the ORCA response densities. Verify the conversion to GIMIC inputs before running. |
| GIMIC grid    | `gimic.inp`   | Supply matching `MOL` and `XDENS` files, check the grid and run GIMIC.                    |

The Gaussian and ORCA titles record the axis as a reminder. The GIMIC
grid input sets the applied field. Changing the selector leaves previously
imported vectors on their original axis. A new direction requires another
external contraction of the response tensor and a new import.

For editable method, basis and resource settings, open **Export → Calculation
input…** and choose Gaussian’s **ACID / ring current · CSGT** or ORCA’s
**Ring current · GIMIC** template. The CLI equivalents are
`reshiki --cli export-input ring.xyz --program gaussian --job ring-current`
and `reshiki --cli export-input ring.xyz --program orca --job ring-current`.

### Gaussian

The GIAO starter requests `NMR=GIAO NoSymm`. Check the external analyzer’s
requirements for the basis, unperturbed density matrix and three first-order
magnetic derivatives. Shieldings alone are insufficient. See the
[magnetic response calculation for gaudiene](https://doi.org/10.1039/C6CP03808E)
and the [Gaussian and GIMIC workflow for tetrazines](https://pmc.ncbi.nlm.nih.gov/articles/PMC9053762/).

The CSGT starter requests `NMR=CSGT IOp(10/93=1) NoSymm`. This produces
input data for an ACID analyzer. Generate the actual scalar grid externally.
Check the [Gaussian D.01 release notes, page 3](https://www.hpc.co.jp/assets/files/release_notes_g09_d01.pdf#page=3)
and an [example with Gaussian 16](https://www.rsc.org/suppdata/d5/sc/d5sc01500f/d5sc01500f1.pdf#page=108)
for the version-specific output option.

### ORCA and GIMIC

The ORCA starter requests an all-nucleus [GIAO NMR calculation](https://www.faccts.de/docs/orca/6.1/manual/contents/spectroscopyproperties/nmr.html)
with [KeepDens](https://aromaticity.uj.edu.pl/runeddb/manual/input.html).
Retain the geometry, basis, `.gbw` and `.densities` files. For compatible
ORCA versions, [orca_2json](https://www.faccts.de/docs/orca/6.1/manual/contents/utilitiesvisualization/orca_2json.html)
can export the stored densities. Confirm that the required magnetic
derivatives are present. GIMIC needs geometry and basis in `MOL` and the
unperturbed and magnetic response matrices in `XDENS`. ReShiki does not
convert ORCA output to these files. Use a verified external converter or
an [electronic structure package with a GIMIC interface](https://gimic.readthedocs.io/en/latest/usage.html).

The [GIMIC grid preset](https://gimic.readthedocs.io/en/latest/input.html)
requests `calc=cdens` and `acid=on`. It uses the model’s unrotated coordinates,
a half-bohr spacing and at least four bohr of padding on each side. The
field uses lowercase `magnet_axis=x`, `y` or `z` for fixed Cartesian axes.
Check the grid with `gimic --dryrun` and inspect `grid.xyz` before running.
Adjust the spacing and extent for convergence. Confirm the open-shell
setting against the density matrices. For a scalar surface, convert
`acid.vti` externally to a single-field `ACID.cube` with matching geometry.

## Import the fields

Select **Import current grids…**. For the scalar surface, choose
`ACID.cube`. For current vectors, select either a six-column
[GIMIC jvec.txt](https://gimic.readthedocs.io/en/latest/output.html)
or all three component cubes together. You can include the scalar with
either vector format.

| File                            | Quantity                                                             |
| ------------------------------- | -------------------------------------------------------------------- |
| `ACID.cube`                     | Scalar anisotropy of the response tensor                             |
| `Jx.cube`, `Jy.cube`, `Jz.cube` | Signed Cartesian components in identical units for one applied field |
| `jvec.txt`                      | x, y, z in bohr followed by Jx, Jy, Jz on each data row              |

Cube names are case insensitive. A prefix separated with an underscore,
hyphen, space or dot is allowed, as in `benzene_Jx.cub`. All cubes must
share dimensions, origin and voxel vectors within the cube tolerance.
ReShiki rejects cubes requiring downsampling and negative ACID values.
For another isovalue, change **ACID iso** and choose **Update surface**.

The text format carries no atom list. Check that its axes and origin match
the model, and convert older ångström coordinates to bohr before importing.
Confirm the field direction, units and sign convention with the source
program. A single vector field’s magnitude cannot establish ACID. See
[GIAO response theory](https://doi.org/10.1039/D5SC00627A) and
[Geuenich et al. on ACID](https://doi.org/10.1021/cr0300901).

## Interpret the arrows

ReShiki divides each spatial axis into at most eight bins and picks the
largest nonzero vector by magnitude in each box. This keeps at most 512
actual samples and can omit weak currents. Only the strongest vector in
each projected display cell is drawn. A dot points toward you and a cross
points away.

Arrows show local current directions. A molecule can have several
circulation centres, so assigning a direction around the molecular
centroid would be misleading. Use [streamlines and integrated
currents](https://gimic.readthedocs.io/en/latest/interpretation.html) to
assess ring-current strength and tropicity.
