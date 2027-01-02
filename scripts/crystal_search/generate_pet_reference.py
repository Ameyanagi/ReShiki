# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = [
#   "upet==0.4.0", "metatrain==2026.5", "torch==2.8.0", "ase==3.30.0",
#   "vesin==0.6.3", "metatensor-torch==0.10.9", "metatomic-torch==0.1.21",
#   "metatomic-ase==0.1.5", "numpy==2.3.5",
# ]
# ///
"""Regenerate native PET-OAM-L fixtures with the official conservative ASE calculator.

Set RESHIKI_PET_MODEL to pet-oam-l-v0.1.1.ckpt and run
`uv run --script scripts/crystal_search/generate_pet_reference.py` from the repository root.
Then format the generated fixture with `bun fmt crates/pet/tests/reference.json`.
"""

import hashlib
import json
import os
import sys
from pathlib import Path

import numpy as np
import torch  # ty: ignore[import-not-found]
from ase import Atoms  # ty: ignore[import-not-found]
from ase.build import bulk  # ty: ignore[import-not-found]
from ase.calculators.calculator import all_changes  # ty: ignore[import-not-found]
from ase.io import read  # ty: ignore[import-not-found]
from ase.stress import voigt_6_to_full_3x3_stress  # ty: ignore[import-not-found]
from ase.units import GPa  # ty: ignore[import-not-found]
from upet.ase.calculator import UPETCalculator  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.pet import PET_SHA256

HERE = Path(__file__).resolve().parent


def examples():
    silicon = bulk("Si", "diamond", a=5.43)
    yield "si_primitive", silicon
    yield "au_pd_o_4", read(HERE / "examples/au-pd-o-4.extxyz")

    skew = Atoms(
        "AuPdO2",
        positions=[[0, 0, 0], [2.74, 0.26, 0.04], [1.05, 1.86, 1.61], [3.8, 2.18, 2.16]],
        cell=[[5.6, 0, 0], [0.28, 4.42, 0], [0.55, 0.11, 4.88]],
        pbc=True,
    )
    yield "triclinic", skew
    wrapped = skew.copy()
    wrapped.positions[1] += skew.cell[0] - skew.cell[2]
    wrapped.positions[3] -= skew.cell[1]
    yield "triclinic_wrapped", wrapped

    strained = silicon.copy()
    shear = np.array([[0.88, 0.12, 0], [0.04, 0.93, -0.07], [0, 0, 0.94]])
    strained.set_cell(silicon.cell.array @ shear, scale_atoms=True)
    strained.positions[1] += [0.03, -0.04, 0.02]
    yield "si_compressed_shear", strained
    yield "cu_self_images", bulk("Cu", "fcc", a=3.62)

    # A partial 16-row Metal tile and multiple 32-key attention blocks.
    alloy = bulk("Cu", "fcc", a=3.60, cubic=True).repeat((1, 1, 3))
    alloy[2].symbol = "Pd"
    alloy.positions[5] += [0.031, -0.027, 0.011]
    yield "cu_pd_12", alloy

    # One neighbor per oxygen, then a zero-degree site in the same graph.
    oxygen = Atoms("O2", positions=[[0, 0, 0], [1.235, 0, 0]], cell=[16, 17, 18], pbc=True)
    yield "oxygen_dimer", oxygen
    gold = Atoms("Au", positions=[[8, 8, 8]], cell=oxygen.cell, pbc=True)
    yield "dimer_and_isolated_gold", oxygen + gold
    yield "gold_no_edges", gold
    # The FP32 taper rounds to zero while its derivative is still nonzero.
    yield (
        "rounded_cutoff",
        Atoms("AuO", positions=[[0, 0, 0], [4.49999, 0, 0]], cell=[20, 20, 20], pbc=True),
    )

    # Both sides of the 4.5 Å neighbor cutoff, with an edge in its 0.2 Å taper.
    yield (
        "cutoff_taper",
        Atoms(
            "Si3",
            positions=[[0, 0, 0], [2.32, 0.45, 0.2], [4.39, 0, 0]],
            cell=[9.0, 10, 11],
            pbc=True,
        ),
    )


def main():
    checkpoint = Path(os.environ["RESHIKI_PET_MODEL"])
    with checkpoint.open("rb") as file:
        if hashlib.file_digest(file, "sha256").hexdigest() != PET_SHA256:
            raise ValueError("Expected the official pet-oam-l-v0.1.1.ckpt SHA-256")
    torch.set_num_threads(2)
    calc = UPETCalculator(
        checkpoint_path=checkpoint, device="cpu", dtype=torch.float32, non_conservative=False
    )
    rows = []
    for name, atoms in examples():
        calc.calculate(atoms, system_changes=all_changes, properties=["energy", "forces", "stress"])
        stress = voigt_6_to_full_3x3_stress(calc.results["stress"]) / GPa
        rows.append(
            {
                "name": name,
                "numbers": atoms.numbers.tolist(),
                "positions": atoms.positions.tolist(),
                "cell": atoms.cell.tolist(),
                "energy_ev": float(calc.results["energy"]),
                "forces_ev_per_ang": calc.results["forces"].tolist(),
                "stress_gpa": stress.tolist(),
            }
        )
    output = HERE.parents[1] / "crates/pet/tests/reference.json"
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(rows, allow_nan=False, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
