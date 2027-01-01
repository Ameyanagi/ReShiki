"""Stream an unedited ReShiki polymer example trajectory to CSV."""

import argparse
import csv
import math
import shlex
import sys

from ipp import order as ipp
from pe import order as pe
from pet import order as pet


def analyze(stream, polymer):
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        [
            "step",
            "time_fs",
            "target_temperature_k",
            "temperature_k",
            "energy_ev_per_atom",
            "backbone_p2",
            "packing_xy",
        ]
    )
    initial = None
    for line in stream:
        count = int(line)
        fields = dict(token.split("=", 1) for token in shlex.split(stream.readline()))
        lattice = list(map(float, fields["Lattice"].split()))
        if initial is None:
            initial = count, lattice
        if len(lattice) != 9 or (count, lattice) != initial or fields["pbc"] != "T T T":
            raise ValueError("expected a fixed periodic cell and atom count")
        atoms = []
        for i in range(count):
            row = stream.readline().split()
            if len(row) < 4 or row[0] != polymer.SPECIES[i % len(polymer.SPECIES)]:
                raise ValueError(f"unexpected atom {i + 1} at step {fields['step']}")
            xyz = tuple(map(float, row[1:4]))
            if not all(map(math.isfinite, xyz)):
                raise ValueError(f"nonfinite position at step {fields['step']}")
            atoms.append(xyz)
        p2, packing = polymer.order(atoms, lattice)
        writer.writerow(
            [
                int(fields["step"]),
                float(fields["time_fs"]),
                fields.get("target_temperature_k", ""),
                float(fields["temperature_k"]),
                float(fields["energy"]) / count,
                p2,
                packing,
            ]
        )
    if initial is None:
        raise ValueError("empty trajectory")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    models = {"pe": pe, "ipp": ipp, "pet": pet}
    parser.add_argument("polymer", choices=models)
    parser.add_argument("trajectory", type=argparse.FileType("r"))
    args = parser.parse_args()
    try:
        with args.trajectory as trajectory:
            analyze(trajectory, models[args.polymer])
    except (KeyError, ValueError) as error:
        parser.error(f"invalid MD trajectory ({error})")
