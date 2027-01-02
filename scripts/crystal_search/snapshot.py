# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15", "requests==2.34.2"]
# ///
"""Freeze MP thermo references for one unary or binary chemical system."""

import argparse
import gzip
import hashlib
import io
import json
import math
import os
import sys
from concurrent.futures import ThreadPoolExecutor
from datetime import UTC, datetime
from importlib.metadata import version
from pathlib import Path

import requests  # ty: ignore[import-not-found]
from pymatgen.core import Element, Structure  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.validate import check_snapshot

THERMO = "GGA_GGA+U"
ARCHIVE = "https://materialsproject-build.s3.amazonaws.com/collections/2025-09-25/thermo/"


def archive_documents(systems):
    """Fetch only partitions listed for these systems in the public release."""
    hashes = {}

    def partition(name):
        response = requests.get(ARCHIVE + name, timeout=90)
        response.raise_for_status()
        hashes[name] = hashlib.sha256(response.content).hexdigest()
        with gzip.GzipFile(fileobj=io.BytesIO(response.content)) as stream:
            return [doc for line in stream if (doc := json.loads(line))["chemsys"] in systems]

    manifest = [row for row in partition("manifest.jsonl.gz") if row["thermo_type"] == THERMO]
    partitions = {
        f"thermo_type=GGA_GGA%2BU/nelements={row['nelements']}/symmetry_number={row['symmetry_number']}.jsonl.gz"
        for row in manifest
    }
    with ThreadPoolExecutor(max_workers=4) as pool:
        docs = [doc for batch in pool.map(partition, sorted(partitions)) for doc in batch]
    if sorted(row["thermo_id"] for row in manifest) != sorted(doc["thermo_id"] for doc in docs):
        raise ValueError("Archive records disagree with the MP release manifest")
    return docs, {"source": ARCHIVE, "database_version": "2025.09.25", "sha256": hashes}


def api_documents(systems):
    if not os.getenv("MP_API_KEY"):
        raise ValueError("Set MP_API_KEY for --live, or omit --live to use the public archive")
    from mp_api.client import MPRester  # ty: ignore[import-not-found]

    with MPRester(use_document_model=False) as client:
        docs = client.materials.thermo.search(chemsys=sorted(systems), thermo_types=[THERMO])
        return docs, {
            "source": "Materials Project API",
            "database_version": client.db_version,
            "mp_api_version": version("mp-api"),
        }


def freeze(elements, docs, provenance):
    references, excluded = [], []
    for doc in sorted(docs, key=lambda d: d["material_id"]):
        material_id = doc["material_id"]
        functional = doc["energy_type"]
        if doc["deprecated"]:
            excluded.append({"material_id": material_id, "reason": "deprecated"})
            continue
        if doc["thermo_type"] != THERMO or functional not in ("GGA", "GGA+U"):
            excluded.append({"material_id": material_id, "reason": "incompatible functional"})
            continue

        # Use the structure for this exact energy, never the preferred summary geometry.
        entry = doc["entries"][functional]
        structure = Structure.from_dict(entry["structure"])
        if not structure.is_ordered:
            excluded.append({"material_id": material_id, "reason": "disordered"})
            continue
        energy = doc["energy_per_atom"]
        if not math.isclose(
            (entry["energy"] + entry["correction"]) / len(structure), energy, abs_tol=1e-6
        ):
            raise ValueError(f"{material_id} has inconsistent corrected energy and geometry")
        references.append(
            {
                "material_id": material_id,
                "thermo_type": doc["thermo_type"],
                "thermo_id": doc.get("thermo_id", f"{material_id}_{THERMO}"),
                "functional": functional,
                "task_id": entry["data"]["task_id"],
                "origins": doc["origins"],
                "license": doc["builder_meta"].get("license"),
                "correction_ev_per_cell": entry["correction"],
                "energy_adjustments": entry["energy_adjustments"],
                "energy_ev_per_atom": energy,
                "formation_ev_per_atom": doc["formation_energy_per_atom"],
                "above_hull_ev_per_atom": doc["energy_above_hull"],
                "species": [site.specie.symbol for site in structure],
                "cell_ang": structure.lattice.matrix.tolist(),
                "positions_ang": structure.cart_coords.tolist(),
            }
        )
    for element in elements:
        if not any(set(ref["species"]) == {element} for ref in references):
            raise ValueError(f"No eligible elemental reference for {element}")
    snapshot = {
        "schema": 1,
        "provenance": provenance,
        "retrieved_utc": datetime.now(UTC).isoformat(),
        "thermo_type": THERMO,
        "elements": elements,
        "references": references,
        "excluded": excluded,
    }
    check_snapshot(snapshot)
    return snapshot


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("system", help="Si or Na-Cl, for example")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--live", action="store_true", help="use mp-api and MP_API_KEY")
    args = parser.parse_args()
    elements = sorted(args.system.split("-"))
    if (
        len(elements) > 2
        or len(set(elements)) != len(elements)
        or not all(Element.is_valid_symbol(e) for e in elements)
    ):
        parser.error("specify one element or two distinct element symbols separated by '-'")
    systems = {*elements, "-".join(elements)}
    docs, provenance = (api_documents if args.live else archive_documents)(systems)
    snapshot = freeze(elements, docs, provenance)
    data = (json.dumps(snapshot, indent=2, sort_keys=True, allow_nan=False) + "\n").encode()
    args.out.parent.mkdir(exist_ok=True, parents=True)
    with args.out.open("xb") as output:
        output.write(data)
    print(
        f"{len(snapshot['references'])} eligible references, {len(snapshot['excluded'])} excluded"
    )
    print(hashlib.sha256(data).hexdigest(), args.out)


if __name__ == "__main__":
    main()
