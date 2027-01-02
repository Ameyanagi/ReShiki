# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Build a fresh rexafs RMC request from a search candidate and a measured-data template."""

import argparse
import json
import math
import subprocess
from pathlib import Path

from pymatgen.core import Element, Lattice, Structure  # ty: ignore[import-not-found]


def configuration(candidate, repeat):
    species = candidate["species"]
    cell = candidate["cell_ang"]
    positions = candidate["positions_ang"]
    if min(repeat) < 1 or not 2 <= len(species) * math.prod(repeat) <= 10_000:
        raise ValueError("Use positive --repeat A B C to obtain 2–10000 atoms for RMC")
    if (
        len(species) != len(positions)
        or len(cell) != 3
        or any(len(v) != 3 or not all(map(math.isfinite, v)) for v in cell + positions)
        or not Lattice(cell).volume
    ):
        raise ValueError("Expected a finite 3D cell and one Cartesian position per atom")
    numbers = [Element(symbol).Z for symbol in species]
    if numbers != candidate["numbers"]:
        raise ValueError("Candidate species and atomic numbers disagree")
    if math.prod(repeat) > 1:
        structure = Structure(cell, numbers, positions, coords_are_cartesian=True) * repeat
        cell = structure.lattice.matrix.tolist()
        numbers = list(structure.atomic_numbers)
        positions = structure.cart_coords.tolist()
    return {
        "cell": cell,
        "atoms": [
            {"atomic_number": z, "position": xyz} for z, xyz in zip(numbers, positions, strict=True)
        ],
    }


def prepare_request(request, candidate, repeat):
    """Replace geometry and site selections in a freshly loaded request."""
    problem = request["problem"]
    if len(problem["datasets"]) != 1 or len(problem["structures"]) != 1:
        raise ValueError("rmc_gradient requires one dataset and one structure")
    dataset = problem["datasets"][0]
    structure = problem["structures"][0]
    settings = request["settings"]
    calculator = dataset.get("refeff") or request["calculator"]
    if (
        calculator.get("polarization") is not None
        or request.get("evolution") is not None
        or request.get("basis", "Exact") != "Exact"
        or request.get("moments") is not None
        or request.get("adaptive") is not None
    ):
        raise ValueError("rmc_gradient requires unpolarized exact scattering without evolution")
    constraints = settings.get("constraints", {})
    if any(
        constraints.get(key) for key in ("bonds", "coordination", "msd", "path_distributions")
    ) or settings.get("proposals", {}).get("collective"):
        raise ValueError("Cannot transfer atom-indexed constraints or collective moves")

    exafs = dataset["exafs"]
    k = exafs["k"]
    if (
        len(k) < 2
        or len(k) != len(exafs["chi"])
        or len(k) != len(exafs["sigma"])
        or k[0] < 0
        or any(a >= b for a, b in zip(k, k[1:]))
        or min(exafs["sigma"]) <= 0
    ):
        raise ValueError("Expected increasing k and matching measured chi and positive sigma")
    old_atoms = structure["configuration"]["atoms"]
    by_structure = dataset["absorbers_by_structure"]
    if len(by_structure) > 1:
        raise ValueError("Expected only one structure's absorbers")
    sites = by_structure[0] if by_structure else exafs["absorbers"]
    if not sites or any(type(i) is not int or not 0 <= i < len(old_atoms) for i in sites):
        raise ValueError("Invalid template absorber indices")
    elements = {old_atoms[i]["atomic_number"] for i in sites}
    if len(elements) != 1:
        raise ValueError("Template absorbers must all be the same element")
    absorber = elements.pop()

    config = configuration(candidate, repeat)
    atoms = config["atoms"]
    indices = [i for i, atom in enumerate(atoms) if atom["atomic_number"] == absorber]
    if not indices:
        raise ValueError(f"No absorbing atoms with Z={absorber} in candidate {candidate['id']}")
    exafs["absorbers"] = indices
    dataset["absorbers_by_structure"] = []
    if dataset.get("source") is not None:
        dataset["source"]["options"]["absorbers"] = indices
    structure["configuration"] = config
    structure["movable_atoms"] = None
    # Fix translation by pinning site zero. Neither template selection is portable.
    settings.setdefault("moves", {})["movable_atoms"] = list(range(1, len(atoms)))
    # Desktop geometry provenance and structural sampling refer to the previous cell.
    request.pop("source", None)
    request.pop("structural", None)
    return request


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("result", type=Path, help="crystal-search result.json")
    parser.add_argument("--candidate-id", type=int, help="candidate ID (default first result)")
    parser.add_argument("--repeat", type=int, nargs=3, default=[1, 1, 1], metavar=("A", "B", "C"))
    parser.add_argument("--template", required=True, type=Path, help="saved rexafs request JSON")
    parser.add_argument(
        "--out", required=True, type=Path, help="directory for request.json and fit.json"
    )
    parser.add_argument("--run", type=Path, metavar="RMC_GRADIENT", help="also run this executable")
    parser.add_argument(
        "--gradient-steps", type=int, default=0, help="initial gradient trials (default 0)"
    )
    parser.add_argument("--attempts", type=int, default=100, help="RMC attempt limit (default 100)")
    args = parser.parse_args()
    if args.attempts < 0 or args.gradient_steps < 0:
        parser.error("attempts and gradient steps must be nonnegative")
    request_path = args.out / "request.json"
    fit_path = args.out / "fit.json"
    if request_path.exists() or fit_path.exists():
        parser.error("choose a fresh output directory to avoid mixing fits")
    try:
        candidates = json.loads(args.result.read_bytes())["candidates"]
        if args.candidate_id is not None:
            candidates = [c for c in candidates if c["id"] == args.candidate_id]
        if not candidates:
            parser.error("no matching search candidate")
        candidate = candidates[0]
        template = json.loads(args.template.read_bytes())["request"]
        request = prepare_request(template, candidate, args.repeat)
        payload = {
            "crystal_search": {"candidate_id": candidate["id"], "repeat": args.repeat},
            "request": request,
        }
        data = json.dumps(payload, allow_nan=False)
        args.out.mkdir(parents=True, exist_ok=True)
        with request_path.open("x", encoding="utf-8") as output:
            output.write(data + "\n")
        print(request_path, flush=True)
        if args.run:
            run = subprocess.run(
                [args.run.resolve(), request_path, str(args.gradient_steps), str(args.attempts)],
                stdout=subprocess.PIPE,
                check=True,
            )
            json.loads(run.stdout)["checkpoint"]
            with fit_path.open("xb") as output:
                output.write(run.stdout)
            print(fit_path)
    except (KeyError, TypeError, ValueError, OSError, subprocess.CalledProcessError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
