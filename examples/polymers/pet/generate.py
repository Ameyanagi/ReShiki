"""Write a periodic triclinic poly(ethylene terephthalate) crystal to stdout."""

import argparse
import math

# Kurita et al., Table S5. Inversion about the ring center supplies the other half.
HALF = (
    ("O", 0.0747, -0.0035, 0.1800),
    ("O", -0.0806, -0.4243, 0.1670),
    ("C", 0.0949, -0.0633, 0.0486),
    ("C", -0.0150, -0.1968, 0.2272),
    ("C", -0.0146, -0.0939, 0.3659),
    ("C", -0.1095, -0.2713, 0.4283),
    ("C", 0.0929, 0.1777, 0.4378),
    ("H", -0.0716, -0.2876, -0.0244),
    ("H", 0.4230, 0.0375, 0.1012),
    ("H", -0.2001, -0.4824, 0.3700),
    ("H", 0.1628, 0.3133, 0.3882),
)


def cell(a, b, c, alpha, beta, gamma):
    """Cartesian lattice vectors with c along z and a in the xz plane."""
    ca, cb, cg = (math.cos(math.radians(t)) for t in (alpha, beta, gamma))
    sb = math.sqrt(1 - cb**2)
    bx = b * (cg - ca * cb) / sb
    by = math.sqrt(b**2 * (1 - ca**2) - bx**2)
    return (a * sb, 0, a * cb), (bx, by, b * ca), (0, 0, c)


# Room-temperature lattice (Table S2, expt 1) and optimized motif (Table S5).
A, B, C = cell(4.56, 5.94, 10.75, 98.5, 118.0, 112.0)
DA, DB, DC = cell(4.45, 5.93, 10.76, 101.6, 119.2, 112.7)


def fractional(x, y, z):
    v = y / B[1]
    u = (x - B[0] * v) / A[0]
    return u, v, (z - A[2] * u - B[2] * v) / C[2]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--repeat", type=int, nargs=3, metavar=("NA", "NB", "NC"), default=(2, 2, 1)
    )
    repeats = parser.parse_args().repeat
    if min(repeats) < 1:
        parser.error("repeat counts must be positive")
    na, nb, nc = repeats
    lattice = " ".join(f"{n * x:.10f}" for n, vec in zip(repeats, (A, B, C)) for x in vec)
    print(22 * na * nb * nc)
    print(f'Lattice="{lattice}" pbc="T T T" Properties=species:S:1:pos:R:3')

    # Keep the optimized chain's transverse distances. Scale only its axial repeat.
    motif = []
    for sign in (1, -1):
        for element, u, v, w in HALF:
            x, y, z = (u * a + v * b + (w - 0.5) * c for a, b, c in zip(DA, DB, DC))
            motif.append((element, *fractional(sign * x, sign * y, sign * z * C[2] / DC[2])))

    for i in range(na):
        for j in range(nb):
            for k in range(nc):
                for element, du, dv, dw in motif:
                    u = (i + 0.5 + du) % na
                    v = (j + 0.5 + dv) % nb
                    w = (k + 0.5 + dw) % nc
                    x, y, z = (u * a + v * b + w * c for a, b, c in zip(A, B, C))
                    print(f"{element} {x:.8f} {y:.8f} {z:.8f}")


if __name__ == "__main__":
    main()
