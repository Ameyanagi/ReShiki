"""Write a periodic orthorhombic polyethylene supercell to standard output."""

import argparse
import math

# Pnam cell (angstroms) and fractional sites at z = 1/4. See README for sources.
A, B, C = 7.417, 4.939, 2.534
CH2 = (("C", 0.040, 0.061), ("H", 0.185, 0.023), ("H", 0.015, 0.278))


def displacement(start, end, box):
    """Minimum-image vector in an orthorhombic cell."""
    return tuple(math.remainder(y - x, length) for x, y, length in zip(start, end, box))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--repeat", type=int, nargs=3, metavar=("NA", "NB", "NC"), default=(1, 2, 4)
    )
    na, nb, nc = parser.parse_args().repeat
    if na < 1 or nb < 1 or nc < 2:
        parser.error("require NA and NB >= 1 and NC >= 2 for distinct backbone neighbors")

    box = lx, ly, lz = na * A, nb * B, nc * C
    print(12 * na * nb * nc)
    print(
        f'Lattice="{lx:.3f} 0 0 0 {ly:.3f} 0 0 0 {lz:.3f}" pbc="T T T" Properties=species:S:1:pos:R:3'
    )
    for i in range(na):
        for j in range(nb):
            # Chain centers at (0,0) and (1/2,1/2), shifted together by (1/4,1/4).
            for center, mirror in ((0.25, 1), (0.75, -1)):
                chain = []
                for k in range(2 * nc):
                    sign = (-1) ** k
                    z = C * (k + 0.5) / 2
                    group = []
                    for atom, x, y in CH2:
                        px = A * (i + center + sign * x) % lx
                        py = B * (j + center + mirror * sign * y) % ly
                        group.append((px, py, z))
                        print(f"{atom} {px:.8f} {py:.8f} {z:.8f}")
                    chain.append(group[0])
                    for hydrogen in group[1:]:
                        if not 1.05 < math.hypot(*displacement(group[0], hydrogen, box)) < 1.12:
                            raise ValueError("unexpected C-H distance")
                for index, carbon in enumerate(chain):
                    # Index zero checks the bond across the c boundary.
                    if not 1.50 < math.hypot(*displacement(chain[index - 1], carbon, box)) < 1.56:
                        raise ValueError("unexpected C-C distance")


if __name__ == "__main__":
    main()
