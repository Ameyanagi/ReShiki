"""Orientation and packing of orthorhombic PE chains."""

import cmath
import math

from .generate import A, B, C, displacement

SPECIES = "CHH"


def order(atoms, lattice):
    lx, ly, lz = box = lattice[::4]
    na, nb, nc = round(lx / A), round(ly / B), round(lz / C)
    if (
        lattice != [lx, 0, 0, 0, ly, 0, 0, 0, lz]
        or na < 1
        or nb < 1
        or nc < 2
        or not all(math.isclose(x, y) for x, y in zip(box, (na * A, nb * B, nc * C)))
        or len(atoms) != 12 * na * nb * nc
    ):
        raise ValueError("expected a periodic PE supercell from generate.py")
    chain_length = 2 * nc
    carbons = atoms[::3]
    p2 = 0.0
    plus = minus = 0j
    for start in range(0, len(carbons), chain_length):
        chain = carbons[start : start + chain_length]
        bonds = [displacement(chain[i - 1], atom, box) for i, atom in enumerate(chain)]
        for i, (dx, dy, dz) in enumerate(bonds):
            # Sum two imaged bonds, so a tangent can span half the box or more.
            ux, uy, uz = bonds[i - 1]
            length = math.hypot(ux + dx, uy + dy, uz + dz)
            if length == 0:
                raise ValueError("zero-length backbone tangent")
            p2 += (3 * ((uz + dz) / length) ** 2 - 1) / 2

            # Project each C-C midpoint onto the two diagonal lattice directions.
            x, y, _ = chain[i]
            a = (x - dx / 2) / A
            b = (y - dy / 2) / B
            plus += cmath.exp(1j * math.tau * (a + b))
            minus += cmath.exp(1j * math.tau * (a - b))

    n = len(carbons)
    return p2 / n, (abs(plus) ** 2 + abs(minus) ** 2) / (2 * n**2)
