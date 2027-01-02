# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Offline bridge tests. Small arrays exercise copying only, never a scientific fit."""

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.rmc import main, prepare_request


class RmcTests(unittest.TestCase):
    def setUp(self):
        self.candidate = {
            "id": 7,
            "numbers": [30, 29],
            "species": ["Zn", "Cu"],
            "cell_ang": [[3, 0, 0], [1, 3, 0], [0, 0, 3]],
            "positions_ang": [[0, 0, 0], [2, 1.5, 1.5]],
        }
        self.dataset: dict = {
            "exafs": {
                "absorbers": [1],
                "k": [1.0, 2.0],
                "chi": [0.1, 0.2],
                "sigma": [0.01, 0.02],
                "delta_e0": 0.3,
            },
            "absorbers_by_structure": [[0]],
            "source": {"options": {"absorbers": [0]}},
        }
        self.request: dict = {
            "problem": {
                "datasets": [self.dataset],
                "structures": [
                    {
                        "configuration": {"atoms": [{"atomic_number": 29}, {"atomic_number": 30}]},
                        "movable_atoms": [0],
                    }
                ],
            },
            "settings": {"moves": {"movable_atoms": [0], "seed": 12}},
            "calculator": {},
        }

    def test_supercell_remaps_template_sites_and_preserves_measurement(self):
        expected = dict(self.dataset["exafs"], absorbers=[2, 3])
        request = prepare_request(self.request, self.candidate, [1, 2, 1])
        structure = request["problem"]["structures"][0]
        config = structure["configuration"]
        self.assertEqual(config["cell"][1], [2, 6, 0])
        self.assertEqual([a["atomic_number"] for a in config["atoms"]], [30, 30, 29, 29])
        self.assertEqual(self.dataset["exafs"], expected)
        self.assertEqual(self.dataset["absorbers_by_structure"], [])
        self.assertEqual(self.dataset["source"]["options"]["absorbers"], [2, 3])
        self.assertIsNone(structure["movable_atoms"])
        self.assertEqual(request["settings"]["moves"], {"seed": 12, "movable_atoms": [1, 2, 3]})

    def test_unsafe_site_mapping(self):
        for sites in ([-1], [2], [0, 1], []):
            self.dataset["absorbers_by_structure"] = [sites]
            with self.assertRaisesRegex(ValueError, "absorber"):
                prepare_request(self.request, self.candidate, [1, 1, 1])
        self.dataset["absorbers_by_structure"] = []
        self.request["problem"]["structures"][0]["configuration"]["atoms"][1]["atomic_number"] = 28
        with self.assertRaisesRegex(ValueError, "Z=28"):
            prepare_request(self.request, self.candidate, [1, 1, 1])
        self.request["settings"]["constraints"] = {"bonds": [{"atoms": [0, 1]}]}
        with self.assertRaisesRegex(ValueError, "atom-indexed"):
            prepare_request(self.request, self.candidate, [1, 1, 1])

    def test_run_uses_saved_candidate_and_attempt_limit(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            result = out / "result.json"
            template = out / "template.json"
            result.write_text(json.dumps({"candidates": [{"id": 1}, self.candidate]}))
            template.write_text(json.dumps({"request": self.request, "checkpoint": "old"}))
            runner = out / "rmc_gradient"
            argv = [
                "rmc.py",
                str(result),
                "--template",
                str(template),
                "--out",
                tmp,
                "--candidate-id",
                "7",
                "--run",
                str(runner),
                "--attempts",
                "17",
            ]
            with patch.object(sys, "argv", argv), patch("subprocess.run") as run:
                run.return_value.stdout = b'{"checkpoint":"new"}'
                main()
            path = out / "request.json"
            self.assertEqual(run.call_args.args[0], [runner.resolve(), path, "0", "17"])
            payload = json.loads(path.read_bytes())
            self.assertNotIn("checkpoint", payload)
            self.assertEqual(payload["crystal_search"]["candidate_id"], 7)
            self.assertEqual(json.loads((out / "fit.json").read_bytes())["checkpoint"], "new")


if __name__ == "__main__":
    unittest.main()
