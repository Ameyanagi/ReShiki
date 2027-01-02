# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = [
#   "upet==0.4.0", "metatrain==2026.5", "torch==2.8.0", "ase==3.30.0",
#   "vesin==0.6.3", "metatensor-torch==0.10.9", "metatomic-torch==0.1.21",
#   "metatomic-ase==0.1.5", "numpy==2.3.5",
# ]
# ///
"""Local PET-OAM-L single points and conservative derivatives for periodic structures.

Private worker for the crystal scripts. The public entry points validate geometries
and select the candidates. Keep the Torch environment separate from pymatgen.
"""

import hashlib
import json
import os
import sys
import time
from importlib.metadata import version
from pathlib import Path

import numpy as np
import torch  # ty: ignore[import-not-found]
from ase.data import atomic_numbers  # ty: ignore[import-not-found]
from metatrain.composition import CompositionModel  # ty: ignore[import-not-found]
from upet._models import load_checkpoint, without_uncertainties  # ty: ignore[import-not-found]
from vesin import NeighborList  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from crystal_search.pet import PET, PET_SHA256

GPA = 160.21766208


def metal_width(degree):
    # Limit graph recompilation as coordination changes during cell relaxation.
    # Always widen to fit the *complete* neighbor list.
    return next((n for n in (16, 20, 24, 28, 32, 40, 48, 64, 96, 128) if n >= degree), degree)


class Predictor:
    """FP32 energy head only. No truncation of the periodic neighbor list."""

    def __init__(self, checkpoint: Path, device: str):
        if device not in ("cpu", "mps"):
            raise ValueError("RESHIKI_PET_DEVICE must be cpu or mps")
        if device == "mps" and not torch.backends.mps.is_available():
            raise ValueError("MPS is unavailable. Set RESHIKI_PET_DEVICE=cpu")
        with checkpoint.open("rb") as file:
            if hashlib.file_digest(file, "sha256").hexdigest() != PET_SHA256:
                raise ValueError("Expected the official pet-oam-l-v0.1.1.ckpt SHA-256")
        if version("upet") != "0.4.0" or version("metatrain") != "2026.5":
            raise ValueError("PET requires upet 0.4.0 and metatrain 2026.5")
        # This specific checkpoint has a composition baseline, a scalar rescaling
        # and no ZBL term. Other checkpoints need their own preprocessing.
        model = without_uncertainties(load_checkpoint(checkpoint))
        (composition,) = model.additive_models
        if not isinstance(composition, CompositionModel):
            raise ValueError("Unexpected PET energy baseline")
        self.baseline = (
            composition.model.weights["energy"].block().values.flatten().detach().float()
        )
        self.scale = model.scaler.model.scales["energy"].block().values.reshape(()).detach().float()
        self.backend = model.core.backend.float().eval().requires_grad_(False)
        for head in list(self.backend.node_heads):
            if head != "energy":
                self.backend.remove_output(head)
        self.device = device
        # Sort and pack on CPU. Only the feature and readout tensors need to
        # cross to Metal. Preserve the CPU lookup used by preprocess().
        species = self.backend.species_to_species_index
        self.elements = frozenset(torch.where(species >= 0)[0].tolist())
        self.backend.to(device)
        self.backend.species_to_species_index = species
        self.neighbors = NeighborList(cutoff=self.backend.cutoff, full_list=True, n_threads=1)

    def evaluate(self, rows, gradients=True):
        systems = []
        for index, row in enumerate(rows):
            z = [atomic_numbers[e] for e in row["species"]]
            if not self.elements.issuperset(z):
                raise ValueError(f"Unsupported PET element in structure {index + 1}")
            positions = np.asarray(row["positions_ang"], dtype=float)
            cell = np.asarray(row["cell_ang"], dtype=float)
            i, j, shifts = self.neighbors.compute(positions, cell, True, quantities="ijS")
            degree = int(np.bincount(i.astype(np.int64)).max(initial=0))
            systems.append((degree, index, z, positions, cell, i, j, shifts))

        # A dense attention tensor is padded to the highest coordination in
        # each batch. Isolate dense outliers and restore the original order.
        systems.sort(key=lambda s: s[0])
        result = [None] * len(rows)
        batch, atoms = [], 0
        for system in systems:
            degree, _, z, *_ = system
            capacity = 1536 // metal_width(degree) if self.device == "mps" else 1024 // (degree + 1)
            if batch and atoms + len(z) > capacity:
                self._predict(batch, gradients, result)
                batch, atoms = [], 0
            batch.append(system)
            atoms += len(z)
        if batch:
            self._predict(batch, gradients, result)
        return result

    def _predict(self, batch, gradients, result):
        size = len(batch)
        _, indices, numbers, positions, cells, starts, ends, images = zip(*batch, strict=True)
        counts = list(map(len, numbers))
        offsets = np.cumsum([0] + counts[:-1])

        def global_indices(local):
            return torch.as_tensor(
                np.concatenate([a + int(o) for a, o in zip(local, offsets, strict=True)]),
                dtype=torch.long,
            )

        i, j = global_indices(starts), global_indices(ends)
        shifts = torch.as_tensor(np.concatenate(images), dtype=torch.long)
        groups = torch.as_tensor(np.repeat(np.arange(size), counts))
        z = torch.as_tensor(np.concatenate(numbers), dtype=torch.long)
        xyz = torch.as_tensor(np.concatenate(positions), dtype=torch.float32)
        cell = torch.as_tensor(np.stack(cells), dtype=torch.float32)
        xyz.requires_grad_(gradients)
        # Right-multiply row vectors by a distinct homogeneous deformation per
        # cell. Both periodic images and atomic positions contribute to stress.
        if gradients:
            strain = torch.eye(3).repeat(size, 1, 1).requires_grad_()
            pos = (xyz[:, None, :] @ strain[groups]).squeeze(1)
            lattice = cell @ strain
        else:
            pos, lattice = xyz, cell
        translation = (shifts.float()[:, None, :] @ lattice[groups[i]]).squeeze(1)
        data = self.backend.preprocess(pos, i, j, z, translation, shifts, groups, size)
        species = data["element_indices_nodes"]
        if self.device == "mps":
            # New padding is disconnected from all real atoms. Remap the
            # flattened reverse-edge offsets to the new stride, including
            # edges to periodic images of the same atom.
            n, width = data["padding_mask"].shape
            stride = metal_width(width)
            # MD and relaxation keep the atom count fixed. Padding atoms
            # there costs attention work on every step without saving graphs.
            # Retain shape buckets for batches of unrelated input cells.
            padded = n
            if len(result) > 1:
                padded = max(n, 1536 // stride)
                while n <= padded // 2 and padded >= 16:
                    padded //= 2
            if width and width != stride:
                reverse = data["reverse_neighbor_index"]
                data["reverse_neighbor_index"] = (reverse // width) * stride + reverse % width
            for key in (
                "element_indices_nodes",
                "element_indices_neighbors",
                "edge_vectors",
                "edge_distances",
                "reverse_neighbor_index",
                "padding_mask",
                "cutoff_factors",
            ):
                tensor = data[key]
                if padded != n or (tensor.dim() > 1 and stride != width):
                    pad = (0, padded - n)
                    if tensor.dim() > 1:
                        pad = (0, 0) * (tensor.dim() - 2) + (0, stride - width) + pad
                    tensor = torch.nn.functional.pad(
                        tensor, pad, value=1 if key == "edge_distances" else 0
                    )
                data[key] = tensor.to(self.device)

        nodes, edges = self.backend.calculate_features(data)
        predictions, _, _ = self.backend.predict(nodes, edges, data, lattice, groups, ["energy"])
        atomic = (
            predictions["energy"][0].flatten()[: len(z)].cpu() * self.scale + self.baseline[species]
        )
        # Adding hundreds of almost equal FP32 contributions sequentially can
        # shift the energy of a 512-atom cell by 13 meV. Sum on the CPU in f64.
        total = torch.zeros(size, dtype=torch.float64).scatter_add_(0, groups, atomic.double())
        if gradients:
            dp, ds = torch.autograd.grad(total.sum(), (xyz, strain))
            volume = torch.linalg.det(cell).abs()
            stress = (ds + ds.mT) * (0.5 * GPA) / volume[:, None, None]
        for k, index in enumerate(indices):
            row = {"energy_ev": float(total[k].detach())}
            if gradients:
                offset = int(offsets[k])
                row.update(
                    forces_ev_per_ang=(-dp[offset : offset + counts[k]]).tolist(),
                    stress_gpa=stress[k].tolist(),
                )
            result[index] = row


def main():
    request = json.load(sys.stdin)
    torch.set_num_threads(2)
    device = os.environ.get("RESHIKI_PET_DEVICE", "cpu")
    start = time.perf_counter()
    predictor = Predictor(Path(os.environ["RESHIKI_PET_MODEL"]), device)
    ready = time.perf_counter()
    if "search" in request:
        from crystal_search.pet_search import search

        calls = 0
        points = 0

        def evaluate(rows):
            nonlocal calls, points
            result = predictor.evaluate(rows)
            calls += 1
            points += len(rows)
            if calls % 25 == 0:
                print(
                    f"PET · {points} evaluations · {len(rows)} active relaxations",
                    file=sys.stderr,
                    flush=True,
                )
            return result

        result = search(request["search"], evaluate)
    elif request["steps"]:
        from crystal_search.pet_relax import relax

        result = relax(request["rows"], predictor.evaluate, request["steps"])
    else:
        result = predictor.evaluate(request["rows"], gradients=False)
    metadata = {
        "model": PET,
        "weights_sha256": PET_SHA256,
        "engine": {"name": "upet", "version": version("upet"), "torch": version("torch")},
        "backend_labels": [f"PyTorch {device} FP32"],
        "load_seconds": ready - start,
        "compute_seconds": time.perf_counter() - ready,
    }
    print(json.dumps([metadata, result], allow_nan=False))


if __name__ == "__main__":
    main()
