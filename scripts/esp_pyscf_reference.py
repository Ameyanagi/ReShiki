# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pyscf==2.15.0", "numpy==2.5.3"]
# ///
"""Pinned PySCF potentials for the `calc --esp` tests.

Reads each GFN2-xTB fixture in crates/io/tests/fixtures/pyscf-esp (written by the
ignored `xtb_esp_fixtures` test), rebuilds its density matrix in PySCF, checks that
Tr(P·S) is the valence electron count, and writes 16 potentials from `int1e_rinv` to
NAME-esp.txt. Not run in CI:

    uv run --no-build scripts/esp_pyscf_reference.py

PySCF (Apache-2.0) is a dev-time generator only, never a runtime dependency.
"""

import base64
import json
import math
import pathlib
import zlib

import numpy as np
import pyscf  # ty: ignore[unresolved-import]  (inline script dependency)
from pyscf import gto  # ty: ignore[unresolved-import]

FIXTURES = pathlib.Path(__file__).resolve().parent.parent / "crates/io/tests/fixtures/pyscf-esp"
ANGSTROM_PER_BOHR = 0.529177210544
SYMBOLS = {1: "H", 6: "C", 7: "N", 8: "O"}


def compact_f32(encoded):
    """ReShiki's compact f32 arrays: base64 of raw deflate over byte planes."""
    if not encoded:
        return np.zeros(0)
    planes = zlib.decompress(base64.b64decode(encoded.removeprefix("f32:")), -15)
    count = len(planes) // 4
    data = np.frombuffer(planes, dtype=np.uint8).reshape(4, count).T.copy()
    return data.view("<f4").reshape(count).astype(np.float64)


def primitive_overlap(a, b, momentum):
    """Overlap of two normalized axial Gaussians of the same angular momentum on one centre."""
    return (2 * math.sqrt(a * b) / (a + b)) ** (momentum + 1.5)


def reference(name):
    fixture = json.loads((FIXTURES / f"{name}.json").read_text())
    frame, orbitals = fixture["frame"], fixture["orbitals"]
    shells = orbitals["basis"]["shells"]
    assert all(s["l"] <= 1 for s in shells), "only s and p shells (x, y, z order) are mapped"
    labels = [f"{SYMBOLS[z]}{i + 1}" for i, z in enumerate(frame["numbers"])]
    basis = {label: [] for label in labels}
    norms = []
    for s in shells:
        pairs = list(zip(s["exponents_per_bohr2"], s["coefficients"]))
        basis[labels[s["atom"]]].append([s["l"], *map(list, pairs)])
        # ReShiki's AO is this contraction of normalized primitives; PySCF's is the
        # same shape renormalized to one.
        norm = math.sqrt(
            sum(c * d * primitive_overlap(a, b, s["l"]) for a, c in pairs for b, d in pairs)
        )
        norms += [norm] * (2 * s["l"] + 1)
    mol = gto.M(
        atom=[(label, p) for label, p in zip(labels, frame["positions_angstrom"])],
        basis=basis,
        cart=True,
        unit="Angstrom",
        spin=frame["multiplicity"] - 1,
        charge=frame["charge"],
        verbose=0,
    )
    n = mol.nao
    assert n == len(norms)

    def density(set_, occupations):
        coefficients = compact_f32(set_.get("coefficients", "")).reshape(-1, n)
        rows = set_.get("rows", [])
        p = np.zeros((n, n))
        for i, occupation in enumerate(occupations):
            if occupation > 0:
                c = coefficients[rows.index(i)]
                p += occupation * np.outer(c, c)
        return p

    alpha, beta = orbitals["alpha"], orbitals["beta"]
    p = density(alpha, alpha["occupations"])
    if isinstance(beta, dict) and "same_orbitals" in beta:
        p += density(alpha, beta["same_orbitals"]["occupations"])
    elif isinstance(beta, dict) and "unrestricted" in beta:
        p += density(beta["unrestricted"], beta["unrestricted"]["occupations"])
    else:
        assert beta == "restricted", beta
    d = np.diag(norms)
    p = d @ p @ d
    electrons = float(np.trace(p @ mol.intor("int1e_ovlp")))
    core = orbitals.get("core_electrons", [0] * len(labels))
    charges = [z - c for z, c in zip(frame["numbers"], core)]
    assert abs(electrons - (sum(charges) - frame["charge"])) < 1e-5, electrons

    nuclei = np.array(frame["positions_angstrom"]) / ANGSTROM_PER_BOHR
    rng = np.random.default_rng(1700)
    low, high = nuclei.min(0) - 3.5, nuclei.max(0) + 3.5
    points = []
    while len(points) < 16:
        point = rng.uniform(low, high)
        if np.linalg.norm(nuclei - point, axis=1).min() > 1.0:
            points.append(point)
    lines = [
        f"# {name}: PySCF {pyscf.__version__} int1e_rinv, Tr(P·S) = {electrons:.8f}",
        "# x y z (bohr) and the potential (hartree/e) of the valence charges",
    ]
    for point in points:
        with mol.with_rinv_origin(point):
            electronic = float(np.einsum("ij,ij", p, mol.intor("int1e_rinv")))
        nuclear = sum(q / np.linalg.norm(point - r) for q, r in zip(charges, nuclei))
        lines.append(" ".join(f"{x:.10f}" for x in point) + f" {nuclear - electronic:.12e}")
    (FIXTURES / f"{name}-esp.txt").write_text("\n".join(lines) + "\n")
    print(name, f"Tr(P·S) = {electrons:.8f}")


for name in ["water-gfn2", "methyl-gfn2"]:
    reference(name)
