"""Orientation and packing of the PET marker sites."""

import cmath
import math

from .generate import HALF, A, B, C, fractional

SPECIES = [site[0] for site in HALF] * 2


def order(atoms, lattice):
    """Follow CH₂, para-C, para-C, CH₂ markers in each repeat along c."""
    repeats = tuple(round(x / y) for x, y in zip(lattice[::4], (A[0], B[1], C[2])))
    expected = [n * x for n, axes in zip(repeats, (A, B, C)) for x in axes]
    if (
        not all(math.isclose(x, y, abs_tol=1e-8) for x, y in zip(lattice, expected))
        or min(repeats) < 1
        or len(atoms) != len(SPECIES) * math.prod(repeats)
    ):
        raise ValueError("expected a periodic PET supercell from generate.py")
    markers = [
        fractional(*atoms[first + i])
        for first in range(0, len(atoms), len(SPECIES))
        for i in (2, 4, 15, 13)
    ]

    def link(start, end):
        return tuple(math.remainder(y - x, n) for x, y, n in zip(start, end, repeats))

    p2 = 0.0
    phase_a = phase_b = 0j
    size = 4 * repeats[2]
    for start in range(0, len(markers), size):
        chain = markers[start : start + size]
        links = [link(chain[i - 1], atom) for i, atom in enumerate(chain)]
        for i in range(0, size, 2):
            # From one glycol or ring midpoint to the next, across the ester.
            du, dv, dw = (
                left / 2 + middle + right / 2
                for left, middle, right in zip(links[i - 2], links[i - 1], links[i])
            )
            dx, dy, dz = (du * a + dv * b + dw * c for a, b, c in zip(A, B, C))
            length = math.hypot(dx, dy, dz)
            if length == 0:
                raise ValueError("zero-length backbone tangent")
            p2 += (3 * (dz / length) ** 2 - 1) / 2

            u, v, _ = chain[i]
            phase_a += cmath.exp(1j * math.tau * (u - links[i][0] / 2))
            phase_b += cmath.exp(1j * math.tau * (v - links[i][1] / 2))

    n = len(markers) // 2
    return p2 / n, (abs(phase_a) ** 2 + abs(phase_b) ** 2) / (2 * n**2)
