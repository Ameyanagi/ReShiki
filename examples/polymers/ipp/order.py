"""Orientation and packing of the idealized iPP helices."""

import cmath
import math

from .generate import AX, B, C, LATTICE, positions
from .generate import SPECIES as SPECIES

# Exclude methyl carbons from both metrics.
REFERENCE = [atom for i, atom in enumerate(positions()) if i % 9 in (0, 3)]


def order(atoms, lattice):
    lx, ly, lz = lattice[::4]
    repeats = (round(lx / AX), round(ly / B), round(lz / C))
    if min(repeats) < 1 or len(atoms) != 108 * math.prod(repeats) or not all(
        math.isclose(x, LATTICE[i] * repeats[i // 3], abs_tol=1e-6)
        for i, x in enumerate(lattice)
    ):
        raise ValueError("expected the periodic iPP cell from generate.py")
    backbone = [a for i, a in enumerate(atoms) if i % 9 in (0, 3)]
    p2 = 0.0
    plus = minus = 0j
    size = 6 * repeats[2]
    for start in range(0, len(backbone), size):
        chain = backbone[start : start + size]
        helix = (start // size) % 4
        for i, (x, y, _) in enumerate(chain):
            # An intact two-bond tangent is shorter than half each face spacing.
            x1, y1, z1 = chain[i - 1]
            x2, y2, z2 = chain[(i + 1) % size]
            dx = math.remainder(x2 - x1, lx)
            dy = math.remainder(y2 - y1, ly)
            dz = math.remainder(z2 - z1 - round((x2 - x1) / lx) * lattice[2], lz)
            length = math.hypot(dx, dy, dz)
            if length == 0:
                raise ValueError("zero-length backbone tangent")
            p2 += (3 * (dz / length) ** 2 - 1) / 2

            # The four helix layers repeat across b. Remove each site's initial phase.
            x0, y0, _ = REFERENCE[6 * helix + i % 6]
            a = (x - x0) / AX
            b = 4 * (y - y0) / B
            plus += cmath.exp(1j * math.tau * (a + b))
            minus += cmath.exp(1j * math.tau * (a - b))

    n = len(backbone)
    return p2 / n, (abs(plus) ** 2 + abs(minus) ** 2) / (2 * n**2)
