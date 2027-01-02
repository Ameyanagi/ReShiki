# SPDX-License-Identifier: MIT OR Apache-2.0
"""Run the pinned, optional PET worker once for a collection of periodic cells."""

import json
import math
import os
import subprocess
from pathlib import Path

PET = "pet-oam-l"
PET_SHA256 = "d0323ca9e4ad3feee8710017b81d50ea3c454f5a59031e39a374d32607658c86"


def run_worker(request):
    if not os.environ.get("RESHIKI_PET_MODEL"):
        raise ValueError("Set RESHIKI_PET_MODEL to the local pet-oam-l-v0.1.1.ckpt file")
    python = os.environ.get("RESHIKI_PET_PYTHON")
    command = [python] if python else ["uv", "run", "--script"]
    command.append(str(Path(__file__).with_name("pet_worker.py")))
    run = subprocess.run(
        command,
        input=json.dumps(request, allow_nan=False),
        stdout=subprocess.PIPE,
        text=True,
    )
    if run.returncode:
        raise ValueError(f"PET worker failed (exit code {run.returncode}). See stderr")
    metadata, predictions = json.loads(run.stdout)
    if metadata["model"] != PET or metadata["weights_sha256"] != PET_SHA256:
        raise ValueError("PET model or weights mismatch")
    return metadata, predictions


def predict(rows, steps=0):
    metadata, predictions = run_worker({"rows": rows, "steps": steps})
    if len(predictions) != len(rows) or not all(
        math.isfinite(row["energy_ev"]) for row in predictions
    ):
        raise ValueError("Expected one finite PET energy per structure")
    return metadata, predictions
