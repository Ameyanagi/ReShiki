# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Generate symmetry-inequivalent substitutional dopants from a ReShiki crystal search."""

import argparse
import hashlib
import itertools
import json
import math
import random
import subprocess
import sys
from importlib.metadata import version
from pathlib import Path

import numpy as np
from pymatgen.core import Element, Structure  # ty: ignore[import-not-found]
from pymatgen.io.cif import CifWriter  # ty: ignore[import-not-found]
from pymatgen.symmetry.analyzer import SpacegroupAnalyzer  # ty: ignore[import-not-found]
from scipy.spatial import cKDTree  # ty: ignore[import-not-found]

MODEL = "orb-v3-conservative-20-omat"
MACE = "mace-mp-0b3"
MAX_ATOMS = 2000
SAMPLES = 1000


def parent_structure(result, candidate_id):
    rows = [row for row in result["candidates"] if row["id"] == candidate_id]
    if len(rows) != 1:
        ids = ", ".join(str(row["id"]) for row in result["candidates"])
        raise ValueError(f"Expected one candidate with ID {candidate_id}. Available: {ids}")
    row = rows[0]
    structure = Structure(
        row["cell_ang"],
        row["species"],
        row["positions_ang"],
        coords_are_cartesian=True,
    )
    if not (np.isfinite(structure.cart_coords).all() and structure.volume > 0):
        raise ValueError("Expected finite coordinates and a nonzero cell volume")
    return structure


def host_permutations(structure, hosts, symprec):
    """Map each host site to its image under every space-group operation of the supercell."""
    data = SpacegroupAnalyzer(structure, symprec=symprec).get_symmetry_dataset()
    # The second modulo turns a rounded 1.0 back into 0.0, as the periodic tree requires.
    frac = structure.frac_coords[hosts] % 1 % 1
    images = np.einsum("oij,nj->oni", data.rotations, frac) + data.translations[:, None]
    _, permutations = cKDTree(frac, boxsize=1).query(images % 1 % 1)
    if (np.sort(permutations, axis=1) != np.arange(len(hosts))).any():
        raise ValueError("Ambiguous site symmetry. Try a smaller --symprec")
    return np.unique(permutations, axis=0), data.international


def inequivalent(permutations, count, max_combinations, seed):
    """Return {representative: number of equivalent combinations} and whether it is complete."""
    sites = permutations.shape[1]
    exhaustive = math.comb(sites, count) <= max_combinations
    if exhaustive:
        choices = itertools.combinations(range(sites), count)
    else:
        rng = random.Random(seed)
        choices = (tuple(sorted(rng.sample(range(sites), count))) for _ in range(SAMPLES))
    orbits, seen = {}, set()
    for choice in choices:
        if choice in seen:
            continue
        images = set(map(tuple, np.sort(permutations[:, choice], axis=1).tolist()))
        if exhaustive:
            seen |= images
        orbits[min(images)] = len(images)
    return orbits, exhaustive


def image_distance(lattice):
    """Distance from any site to its own nearest periodic image."""
    basis = lattice.get_lll_reduced_lattice().matrix
    steps = [step for step in itertools.product((-1, 0, 1), repeat=3) if any(step)]
    return float(np.linalg.norm(np.array(steps) @ basis, axis=1).min())


def nearest_by_element(structure, site):
    """Shortest distance from one site to another site of each element."""
    row = structure.lattice.get_all_distances(structure.frac_coords[[site]], structure.frac_coords)[
        0
    ]
    nearest = {}
    for index, distance in enumerate(row):
        symbol = structure[index].specie.symbol
        if index != site:
            nearest[symbol] = min(float(distance), nearest.get(symbol, math.inf))
    return dict(sorted(nearest.items()))


def generate(
    parent,
    host,
    dopant,
    repeat=(2, 2, 2),
    count=1,
    *,
    max_structures=20,
    max_combinations=200_000,
    min_dopant_distance=0.0,
    symprec=0.01,
    seed=42,
):
    """Return doped candidate rows and a report of how much of the site space they cover."""
    if host == dopant:
        raise ValueError("Host and dopant must be different elements")
    atoms = len(parent) * math.prod(repeat)
    if atoms > MAX_ATOMS:
        raise ValueError(f"Supercell has {atoms} atoms. The limit is {MAX_ATOMS}")
    supercell = parent * repeat
    hosts = [i for i, site in enumerate(supercell) if site.specie.symbol == host]
    if not 1 <= count <= len(hosts):
        raise ValueError(f"Cannot replace {count} of {len(hosts)} {host} sites")

    permutations, space_group = host_permutations(supercell, hosts, symprec)
    orbits, exhaustive = inequivalent(permutations, count, max_combinations, seed)
    images = image_distance(supercell.lattice)
    if images < min_dopant_distance:
        raise ValueError(
            f"Periodic images of each dopant are only {images:.3f} Å apart. Increase --repeat"
        )
    frac = supercell.frac_coords[hosts]
    distances = supercell.lattice.get_all_distances(frac, frac)
    np.fill_diagonal(distances, math.inf)
    # Rounding keeps symmetry-equal distances tied, so the site order decides.
    ranked = sorted(
        (round(float(distances[np.ix_(choice, choice)].min()), 6), choice) for choice in orbits
    )
    allowed = [pair for pair in ranked if pair[0] >= min_dopant_distance]
    if not allowed:
        raise ValueError(
            f"No configuration keeps dopants {min_dopant_distance} Å apart. "
            f"The largest separation found is {ranked[-1][0]:.3f} Å"
        )
    emitted = min(max_structures, len(allowed))
    # Spread a truncated set from the closest to the most separated dopants.
    picks = [round(i * (len(allowed) - 1) / max(emitted - 1, 1)) for i in range(emitted)]

    candidates = []
    for index, (separation, choice) in enumerate((allowed[i] for i in picks), 1):
        structure = supercell.copy()
        sites = [hosts[i] for i in choice]
        for site in sites:
            structure[site] = dopant
        candidates.append(
            {
                "id": index,
                "species": [site.specie.symbol for site in structure],
                "numbers": [site.specie.Z for site in structure],
                "cell_ang": structure.lattice.matrix.tolist(),
                "positions_ang": structure.cart_coords.tolist(),
                "formula": structure.composition.formula.replace(" ", ""),
                "status": "unrelaxed",
                "energy_ev_per_atom": None,
                "formation_ev_per_atom": None,
                "above_hull_ev_per_atom": None,
                "fmax_ev_per_ang": None,
                "stress_max_gpa": None,
                "backend": None,
                "dopant_sites": sites,
                "equivalent_combinations": orbits[choice],
                "unrelaxed_min_dopant_distance_ang": separation if count > 1 else None,
                "unrelaxed_dopant_nearest_ang": [
                    nearest_by_element(structure, site) for site in sites
                ],
            }
        )
    combinations = math.comb(len(hosts), count)
    represented = sum(orbits[allowed[i][1]] for i in picks)
    return candidates, {
        "method": "exhaustive" if exhaustive else "sampled",
        "host_sites": len(hosts),
        "undoped_supercell_space_group": space_group,
        "unrelaxed_image_distance_ang": images,
        "site_permutations": len(permutations),
        "combinations": combinations,
        "random_draws": None if exhaustive else SAMPLES,
        "inequivalent_found": len(orbits),
        "inequivalent_total": len(orbits) if exhaustive else None,
        "below_min_dopant_distance": len(ranked) - len(allowed),
        "emitted": emitted,
        "combinations_represented": represented,
        "fraction_represented": represented / combinations,
    }


def write_extxyz(path, row):
    lattice = " ".join(str(x) for vector in row["cell_ang"] for x in vector)
    energy = row["energy_ev_per_atom"]
    with path.open("x", encoding="utf-8") as file:
        print(len(row["species"]), file=file)
        print(
            f'Lattice="{lattice}" pbc="T T T" Properties=species:S:1:pos:R:3 '
            f"candidate={row['id']} status={row['status']}"
            + (f" energy={energy * len(row['species'])}" if energy is not None else ""),
            file=file,
        )
        for symbol, position in zip(row["species"], row["positions_ang"], strict=True):
            print(symbol, *position, file=file)


def write_cif(path, row):
    structure = Structure(
        row["cell_ang"], row["species"], row["positions_ang"], coords_are_cartesian=True
    )
    with path.open("x", encoding="utf-8") as file:
        print(f"# ReShiki doped candidate {row['id']}, {row['status']} geometry", file=file)
        print(CifWriter(structure, significant_figures=10), file=file)


def relax(row, directory, *, executable, task, device, steps, model=MODEL):
    """Relax one row in place. A failed job leaves its unrelaxed geometry and null energy."""
    path = directory / f"candidate-{row['id']}-unrelaxed.extxyz"
    write_extxyz(path, row)
    command = [executable, "--cli", "simulate", str(path), "--model", model, "--task", task]
    command += ["--device", device, "--steps", str(steps)]
    run = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    if run.returncode:
        row["relaxation"] = {"task": task, "error": run.stderr.strip()}
        return
    data = json.loads(run.stdout)
    atoms = len(row["species"])
    if (
        data["model"] != model
        or data["task"] != task
        or data["atoms"] != atoms
        or len(data["positions_ang"]) != atoms
        or not math.isfinite(data["energy_ev"])
    ):
        raise ValueError(f"Unexpected simulate output for candidate {row['id']}")
    row.update(
        status="relaxed" if data["converged"] else "unconverged",
        cell_ang=data["cell_ang"],
        positions_ang=data["positions_ang"],
        energy_ev_per_atom=data["energy_ev"] / atoms,
        fmax_ev_per_ang=data["fmax_ev_per_ang"],
        backend=data["backend"],
    )
    keys = ("task", "converged", "steps", "energy_ev", "pressure_gpa", "stress_gpa")
    keys += ("weights_sha256", "engine", "elapsed_seconds")
    row["relaxation"] = {key: data[key] for key in keys if key in data}


def doping_warnings(host, dopant, candidates, coverage):
    warnings = []
    states = [set(Element(symbol).common_oxidation_states) for symbol in (host, dopant)]
    if not states[0] & states[1]:
        warnings.append(
            f"{host} and {dopant} share no common oxidation state. "
            "No charge-compensating defects were added"
        )
    if coverage["fraction_represented"] < 1:
        warnings.append(
            f"The {coverage['emitted']} structures represent "
            f"{coverage['fraction_represented']:.3g} of all site combinations"
        )
    for status in ("unrelaxed", "unconverged"):
        ids = [row["id"] for row in candidates if row["status"] == status]
        if ids:
            warnings.append(f"Candidates with {status} geometry: {', '.join(map(str, ids))}")
    return warnings


def positive(text):
    value = int(text)
    if value < 1:
        raise argparse.ArgumentTypeError("expected a positive integer")
    return value


def repeats(text):
    values = tuple(positive(part) for part in text.split(","))
    if len(values) != 3:
        raise argparse.ArgumentTypeError("expected three positive integers, e.g. 2,2,2")
    return values


def element(text):
    if not Element.is_valid_symbol(text):
        raise argparse.ArgumentTypeError(f"unknown element {text}")
    return text


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--result", type=Path, required=True, help="crystal-search result.json")
    parser.add_argument("--candidate", type=int, required=True, help="candidate ID to dope")
    parser.add_argument("--host", type=element, required=True, help="element to replace")
    parser.add_argument("--dopant", type=element, required=True, help="replacement element")
    parser.add_argument("--repeat", type=repeats, default=(2, 2, 2), help="default 2,2,2")
    parser.add_argument("--count", type=positive, default=1, help="sites to replace (default 1)")
    parser.add_argument("--out", type=Path, required=True, help="new output directory")
    parser.add_argument(
        "--max-structures", type=positive, default=20, help="structures to write (default 20)"
    )
    parser.add_argument(
        "--max-combinations",
        type=positive,
        default=200_000,
        help=f"above this, draw {SAMPLES} random configurations (default 200000)",
    )
    parser.add_argument(
        "--min-dopant-distance",
        type=float,
        default=0.0,
        help="minimum unrelaxed separation in Å, including periodic images",
    )
    parser.add_argument("--symprec", type=float, default=0.01, help="in Å (default 0.01)")
    parser.add_argument("--seed", type=int, default=42, help="sampling seed (default 42)")
    parser.add_argument(
        "--relax",
        choices=("optimize", "cell-optimize"),
        help="relax the atoms, or the atoms and cell, with the parent model",
    )
    parser.add_argument("--reshiki", default="reshiki", help="ReShiki executable")
    parser.add_argument("--device", choices=("auto", "cpu", "gpu"), default="auto")
    parser.add_argument("--steps", type=positive, default=300, help="relaxation step limit")
    args = parser.parse_args(argv)

    data = args.result.read_bytes()
    result = json.loads(data)
    model = result.get("model") or MODEL
    if args.relax and model not in (MODEL, MACE):
        parser.error(f"Unsupported parent model {model}")
    if args.relax and model == MACE and args.device == "cpu":
        parser.error("MACE-MP-0b3 requires Metal. Choose --device gpu or auto")
    try:
        candidates, coverage = generate(
            parent_structure(result, args.candidate),
            args.host,
            args.dopant,
            args.repeat,
            args.count,
            max_structures=args.max_structures,
            max_combinations=args.max_combinations,
            min_dopant_distance=args.min_dopant_distance,
            symprec=args.symprec,
            seed=args.seed,
        )
        args.out.mkdir(parents=True)
    except FileExistsError:
        parser.error("choose a new output directory")
    except ValueError as error:
        parser.error(str(error))

    for row in candidates:
        if args.relax:
            print(f"Relaxing candidate {row['id']} of {len(candidates)}", file=sys.stderr)
            relax(
                row,
                args.out,
                executable=args.reshiki,
                task=args.relax,
                device=args.device,
                steps=args.steps,
                model=model,
            )
        write_extxyz(args.out / f"candidate-{row['id']}.extxyz", row)
        write_cif(args.out / f"candidate-{row['id']}.cif", row)
    if args.relax:
        # Match crystal-search: converged structures first, lowest energy first.
        order = {"relaxed": 0, "unconverged": 1, "unrelaxed": 2}
        candidates.sort(key=lambda row: (order[row["status"]], row["energy_ev_per_atom"] or 0))

    report = {
        "experimental": True,
        "kind": "substitutional_doping",
        "model": model if args.relax else None,
        "elements": sorted({symbol for row in candidates for symbol in row["species"]}),
        "variable_composition": False,
        "source": {
            "result": str(args.result),
            "result_sha256": hashlib.sha256(data).hexdigest(),
            "candidate_id": args.candidate,
            "model": result.get("model"),
        },
        "options": {
            "host": args.host,
            "dopant": args.dopant,
            "repeat": args.repeat,
            "count": args.count,
            "max_structures": args.max_structures,
            "max_combinations": args.max_combinations,
            "min_dopant_distance_ang": args.min_dopant_distance,
            "symprec_ang": args.symprec,
            "seed": args.seed,
            "relax": args.relax,
            "pymatgen_core": version("pymatgen-core"),
        },
        "coverage": coverage,
        "warnings": doping_warnings(args.host, args.dopant, candidates, coverage),
        "candidates": candidates,
    }
    with (args.out / "result.json").open("x", encoding="utf-8") as output:
        print(json.dumps(report, indent=2, allow_nan=False), file=output)
    print(json.dumps({"out": str(args.out), "coverage": coverage}, indent=2))
    for warning in report["warnings"]:
        print(f"warning: {warning}", file=sys.stderr)
    failed = [row for row in candidates if "error" in row.get("relaxation", {})]
    for row in failed:
        print(f"candidate {row['id']}: {row['relaxation']['error']}", file=sys.stderr)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
