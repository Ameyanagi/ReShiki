# SPDX-License-Identifier: MIT OR Apache-2.0
"""Sample periodic site orbits from space-group operations, without structure templates."""

from functools import cache

import numpy as np
from ase.spacegroup import Spacegroup  # ty: ignore[import-not-found]

# ASE's translations and both probe grids are exact in units of 1/24.
# Probe rational sites, including thirds, quarters and eighths. This samples
# special positions without assuming an exhaustive Wyckoff table.
GRID = np.concatenate([np.indices((d, d, d)).reshape(3, -1).T * (24 // d) for d in (6, 8)])


@cache
def _orbits(number):
    group = Spacegroup(number)
    rotations, shifts = group.get_op()
    # f_conventional = f_primitive @ basis. Centering translations now
    # differ by whole lattice vectors and give just one primitive operation.
    basis = group.scaled_primitive_cell
    inverse = np.linalg.inv(basis)
    rotations = np.rint(basis @ rotations.transpose(0, 2, 1) @ inverse).astype(int)
    shifts = np.rint(24 * shifts @ inverse).astype(int) % 24
    _, keep = np.unique(rotations, axis=0, return_index=True)
    rotations, shifts = rotations[keep], shifts[keep]

    images = (GRID @ rotations + shifts[:, None, :]) % 24
    # Each orbit has a unique lowest numbered image, even when the two
    # grids sample different members of it.
    _, first = np.unique((images @ [576, 24, 1]).min(axis=0), return_index=True)
    sites = GRID[first]
    stabilizer = (images[:, first] == sites).all(axis=2).T
    orders = stabilizer.sum(axis=1)
    sizes = len(rotations) // orders
    # Averaging over operations fixing the probe projects any displacement
    # onto the free parameters of its site. Fixed special positions stay put.
    projectors = (stabilizer @ rotations.reshape(-1, 9)).reshape(-1, 3, 3) / orders[:, None, None]
    return basis, rotations, shifts / 24, sites / 24, sizes, projectors


def propose(rng, counts, radii, valid, record):
    """Try distinct groups in ASE setting 1, then let the caller fall back to random."""
    record.update(symmetry_attempts=[], requested_space_group=None, actual_space_group=None)
    starts = np.cumsum(counts) - counts
    for number in rng.choice(np.arange(2, 231), size=20, replace=False).tolist():
        record["symmetry_attempts"].append(number)
        basis, rotations, shifts, sites, sizes, projectors = _orbits(number)
        if any(count and count < sizes.min() for count in counts):
            continue

        # Project a random metric into the chosen crystal system. Construct
        # the primitive cell first, then scale to the requested atom count.
        axes = np.diag(rng.uniform(0.7, 1.35, 3))
        axes[np.tril_indices(3, -1)] = rng.uniform(-0.35, 0.35, 3)
        lattice = rotations @ basis @ axes
        metric = (lattice @ lattice.transpose(0, 2, 1)).mean(axis=0)
        cell = np.linalg.cholesky(metric)
        volume = np.maximum((2 * radii) ** 3, 6.5).sum() * rng.uniform(0.8, 1.45)
        cell *= np.cbrt(volume / np.linalg.det(cell))

        positions = np.empty((len(radii), 3))
        placed = np.zeros(len(radii), dtype=bool)
        available = np.ones(len(sizes), dtype=bool)
        multiplicities = [[] for _ in counts]
        # Scarce, low-multiplicity orbits are needed for the smallest counts.
        for element in np.argsort(counts, kind="stable"):
            left = counts[element]
            while left:
                choices = np.flatnonzero(available & (sizes <= left))
                if not len(choices):
                    break
                largest = choices[sizes[choices] == sizes[choices].max()]
                for _ in range(8):
                    k = rng.choice(largest if rng.random() < 0.7 else choices)
                    site = sites[k] + rng.uniform(-0.5, 0.5, 3) @ projectors[k]
                    orbit = np.unique(((site @ rotations + shifts) % 1).round(10) % 1, axis=0)
                    if len(orbit) != sizes[k]:
                        continue
                    start = starts[element] + counts[element] - left
                    chunk = slice(start, start + len(orbit))
                    positions[chunk] = orbit @ cell
                    placed[chunk] = True
                    if valid(cell, positions[placed], radii[placed]):
                        if not projectors[k].any():
                            available[k] = False
                        multiplicities[element].append(len(orbit))
                        left -= len(orbit)
                        break
                    placed[chunk] = False
                else:
                    break
            if left:
                break
        else:
            record.update(requested_space_group=number, orbit_multiplicities=multiplicities)
            return "symmetry", cell, positions
    return None
