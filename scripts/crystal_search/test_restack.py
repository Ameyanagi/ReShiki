# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15", "spglib==2.8.0", "ase==3.30.0"]
# ///
"""Offline checks of layer proposals. No reference structures or model weights."""

import json
import sys
import unittest
from pathlib import Path

import numpy as np
from pymatgen.core import Structure  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.restack import layer, propose, stacks


class LayerTests(unittest.TestCase):
    def setUp(self):
        self.rows = [
            dict(
                id=i,
                species=["Cu", "O"],
                cell_ang=[[3.4, 0, 0], [1, 3.4, 0], [shift, 0.5, 5]],
                positions_ang=[[0, 0, 0], [0.5, 0.5, 2.5]],
                energy_ev_per_atom=-5 + i * 0.1,
            )
            for i, shift in enumerate([1.2, -0.6, -0.4], 1)
        ]
        self.source = dict(elements=["Cu", "O"], candidates=self.rows)

    def test_preserves_repeat_height_and_reverses_registry(self):
        r = self.rows[0]
        s = Structure(r["cell_ang"], r["species"], r["positions_ang"], coords_are_cartesian=True)
        part = layer(4, s)
        child, meta = next(stacks(part, part))
        self.assertEqual(meta["move"], "turn")
        self.assertAlmostEqual(child.volume, 2 * s.volume)
        self.assertAlmostEqual(child.lattice.alpha, 90)
        self.assertAlmostEqual(child.lattice.beta, 90)
        self.assertEqual(child.composition, 2 * s.composition)
        self.assertEqual(meta["parents"], [4, 4])

    def test_join_is_reproducible_and_does_not_inherit_an_energy(self):
        self.rows[0]["family_representative"] = False
        first = propose(self.source, "OCu", 2, 3, 4, "join")
        again = propose(
            dict(self.source, candidates=list(reversed(self.rows))), "CuO", 2, 3, 4, "join"
        )
        self.assertEqual(first, again)
        self.assertLessEqual(len(first), 3)
        self.assertEqual(first, json.loads(json.dumps(first, allow_nan=False)))
        for i, r in enumerate(first, 1):
            self.assertEqual(r["stack"]["parents"], [2, 3])
            self.assertEqual(i, r["id"])
            self.assertNotIn("energy_ev_per_atom", r)
            self.assertGreater(np.linalg.det(r["cell_ang"]), 0)
            self.assertCountEqual(r["species"], ["Cu", "O"] * 2)

    def test_no_matching_layer(self):
        for formula, mode, cap in [("Cu", "turn", 4), ("CuO", "join", 4), ("CuO", "turn", 3)]:
            with self.assertRaisesRegex(ValueError, "No compatible"):
                propose(self.source, formula, 1, 5, cap, mode)
        with self.assertRaisesRegex(ValueError, "parents"):
            propose(self.source, "CuO", 1, 0, 6, "turn")
        self.rows.append(self.rows[0])
        with self.assertRaisesRegex(ValueError, "unique"):
            propose(self.source, "CuO", 2, 4, 4, "both")


if __name__ == "__main__":
    unittest.main()
