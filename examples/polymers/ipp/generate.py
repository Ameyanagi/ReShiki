"""Write a periodic, idealized alpha-2 isotactic polypropylene cell to stdout."""

import argparse
import math
from itertools import cycle, product

# Monoclinic cell in angstroms, with c along z. See README for sources.
A, B, C, BETA = 6.65, 20.96, 6.50, math.radians(99.3)
AX, AZ = A * math.sin(BETA), A * math.cos(BETA)
LATTICE = (AX, 0, AZ, 0, B, 0, 0, 0, C)

# One idealized propylene unit in local Cartesian coordinates about the helix axis.
SPECIES = "CHHCHCHHH"
MONOMER = (
    (0.78242539, 0.00000000, 0.00000000),  # CH2
    (1.68703397, 0.48583161, 0.38323226),
    (0.82145634, -1.04764747, 0.31957372),
    (-0.44657111, 0.66744647, 0.63269882),  # CH
    (-1.34796592, 0.13305843, 0.31155584),
    (-0.54651453, 2.11311067, 0.12644658),  # CH3
    (-1.43898923, 2.58768063, 0.55010714),
    (-0.61705163, 2.11313474, -0.96728122),
    (0.34513702, 2.67073030, 0.43504643),
)


def positions(na=1, nb=1, nc=1):
    # P2_1/c operations on one helix. Reflection or inversion reverses handedness.
    signs = ((1, 1), (-1, -1), (-1, 1), (1, -1))
    for i, j, (sx, sy) in product(range(na), range(nb), signs):
        shift = 0.5 if sx != sy else 0.0
        for k in range(3 * nc):
            angle = 2.481675 + (k % 3) * math.tau / 3
            cosine, sine = math.cos(angle), math.sin(angle)
            for u, v, w in MONOMER:
                x = i * AX + sx * (2.138736 + u * cosine - v * sine)
                y = j * B + sy * (2.507665 + u * sine + v * cosine) + shift * B
                z = i * AZ + sx * (-1.266453 + w + k * C / 3) + shift * C
                # Crossing an a face also moves z in this tilted cell.
                height = (z - x * AZ / AX) % (nc * C)
                x %= na * AX
                yield x, y % (nb * B), height + x * AZ / AX


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--repeat", type=int, nargs=3, metavar=("NA", "NB", "NC"), default=(1, 1, 1)
    )
    repeats = parser.parse_args().repeat
    if min(repeats) < 1:
        parser.error("repeat counts must be positive")
    print(108 * math.prod(repeats))
    lattice = " ".join(f"{x * repeats[i // 3]:.8f}" for i, x in enumerate(LATTICE))
    print(f'Lattice="{lattice}" pbc="T T T" Properties=species:S:1:pos:R:3')
    for atom, (x, y, z) in zip(cycle(SPECIES), positions(*repeats)):
        print(f"{atom} {x:.8f} {y:.8f} {z:.8f}")
