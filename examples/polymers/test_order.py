"""Run with python3 examples/polymers/test_order.py."""

import math
import shlex
import subprocess
import sys
import unittest
from pathlib import Path

from analyze import ipp, pe, pet

HERE = Path(__file__).resolve().parent
ASSETS = HERE.parents[1] / "assets" / "examples" / "polymers"


class PolymerTest(unittest.TestCase):
    def test_starters_and_periodic_order(self):
        for name, model, expected, repeats in [
            ("pe", pe, 1, (2, 4, 8)),
            ("ipp", ipp, 0.57020628, (2, 2, 2)),
            ("pet", pet, 1, (4, 4, 2)),
        ]:
            for args in ([], ["--repeat", *map(str, repeats)]):
                with self.subTest(name=name, args=args):
                    self.check_order(name, model, expected, args)

    def check_order(self, name, model, expected, args):
        xyz = subprocess.check_output(
            [sys.executable, str(HERE / name / "generate.py"), *args], text=True
        )
        if not args:
            self.assertEqual(xyz, (ASSETS / f"{name}.extxyz").read_text())
        count, comment, *atoms = xyz.splitlines()
        self.assertEqual(len(atoms), int(count))
        fields = dict(entry.split("=", 1) for entry in shlex.split(comment))
        cell = list(map(float, fields["Lattice"].split()))
        coords = [tuple(map(float, atom.split()[1:])) for atom in atoms]
        p2, packing = model.order(coords, cell)
        self.assertAlmostEqual(p2, expected)
        self.assertAlmostEqual(packing, 1)
        # Translate the full crystal, moving alternate sites to a different periodic image.
        shifted = [
            tuple(x + 0.74 + (i % 2) * cell[k] for k, x in enumerate(pos))
            for i, pos in enumerate(coords)
        ]
        for a, b in zip(model.order(shifted, cell), (p2, packing)):
            self.assertAlmostEqual(a, b)
        # Slide one quarter of the chains sideways.
        moved = [
            (x + 0.85, y, z) if i < len(coords) // 4 else (x, y, z)
            for i, (x, y, z) in enumerate(coords)
        ]
        after, registry = model.order(moved, cell)
        self.assertTrue(math.isclose(after, p2))
        self.assertLess(registry, packing)


if __name__ == "__main__":
    unittest.main()
