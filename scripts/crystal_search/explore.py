# SPDX-License-Identifier: MIT OR Apache-2.0
"""Build a self-contained offline HTML explorer for ReShiki crystal structures.

Usage:
    python3 scripts/crystal_search/explore.py RESULT.json --out report.html
    python3 scripts/crystal_search/explore.py RESULT.json --attempts attempts.jsonl --out report.html
"""

from __future__ import annotations

import argparse
import hashlib
import html
import json
import math
import sys
from collections import Counter, defaultdict
from pathlib import Path
from typing import Any

# Atomic data for Z = 1..118: (symbol, atomic_mass_amu, covalent_radius_ang, electronegativity)
# Covalent radii from Cordero et al. (2008) / Pyykko where needed; Pauling electronegativity for formula order.
_ELEMENT_TABLE: tuple[tuple[str, float, float, float], ...] = (
    ("H", 1.008, 0.31, 2.20),
    ("He", 4.0026, 0.28, 0.00),
    ("Li", 6.94, 1.28, 0.98),
    ("Be", 9.0122, 0.96, 1.57),
    ("B", 10.81, 0.84, 2.04),
    ("C", 12.011, 0.76, 2.55),
    ("N", 14.007, 0.71, 3.04),
    ("O", 15.999, 0.66, 3.44),
    ("F", 18.998, 0.57, 3.98),
    ("Ne", 20.180, 0.58, 0.00),
    ("Na", 22.990, 1.66, 0.93),
    ("Mg", 24.305, 1.41, 1.31),
    ("Al", 26.982, 1.21, 1.61),
    ("Si", 28.085, 1.11, 1.90),
    ("P", 30.974, 1.07, 2.19),
    ("S", 32.06, 1.05, 2.58),
    ("Cl", 35.45, 1.02, 3.16),
    ("Ar", 39.948, 1.06, 0.00),
    ("K", 39.098, 2.03, 0.82),
    ("Ca", 40.078, 1.76, 1.00),
    ("Sc", 44.956, 1.70, 1.36),
    ("Ti", 47.867, 1.60, 1.54),
    ("V", 50.942, 1.53, 1.63),
    ("Cr", 51.996, 1.39, 1.66),
    ("Mn", 54.938, 1.39, 1.55),
    ("Fe", 55.845, 1.32, 1.83),
    ("Co", 58.933, 1.26, 1.88),
    ("Ni", 58.693, 1.24, 1.91),
    ("Cu", 63.546, 1.32, 1.90),
    ("Zn", 65.38, 1.22, 1.65),
    ("Ga", 69.723, 1.22, 1.81),
    ("Ge", 72.630, 1.20, 2.01),
    ("As", 74.922, 1.19, 2.18),
    ("Se", 78.971, 1.20, 2.55),
    ("Br", 79.904, 1.20, 2.96),
    ("Kr", 83.798, 1.16, 3.00),
    ("Rb", 85.468, 2.20, 0.82),
    ("Sr", 87.62, 1.95, 0.95),
    ("Y", 88.906, 1.90, 1.22),
    ("Zr", 91.224, 1.75, 1.33),
    ("Nb", 92.906, 1.64, 1.60),
    ("Mo", 95.95, 1.54, 2.16),
    ("Tc", 98.0, 1.47, 1.90),
    ("Ru", 101.07, 1.46, 2.20),
    ("Rh", 102.91, 1.42, 2.28),
    ("Pd", 106.42, 1.39, 2.20),
    ("Ag", 107.87, 1.45, 1.93),
    ("Cd", 112.41, 1.44, 1.69),
    ("In", 114.82, 1.42, 1.78),
    ("Sn", 118.71, 1.39, 1.96),
    ("Sb", 121.76, 1.39, 2.05),
    ("Te", 127.60, 1.38, 2.10),
    ("I", 126.90, 1.39, 2.66),
    ("Xe", 131.29, 1.40, 2.60),
    ("Cs", 132.91, 2.44, 0.79),
    ("Ba", 137.33, 2.15, 0.89),
    ("La", 138.91, 2.07, 1.10),
    ("Ce", 140.12, 2.04, 1.12),
    ("Pr", 140.91, 2.03, 1.13),
    ("Nd", 144.24, 2.01, 1.14),
    ("Pm", 145.0, 1.99, 1.13),
    ("Sm", 150.36, 1.98, 1.17),
    ("Eu", 151.96, 1.98, 1.20),
    ("Gd", 157.25, 1.96, 1.20),
    ("Tb", 158.93, 1.94, 1.10),
    ("Dy", 162.50, 1.92, 1.22),
    ("Ho", 164.93, 1.92, 1.23),
    ("Er", 167.26, 1.89, 1.24),
    ("Tm", 168.93, 1.90, 1.25),
    ("Yb", 173.05, 1.87, 1.10),
    ("Lu", 174.97, 1.87, 1.27),
    ("Hf", 178.49, 1.75, 1.30),
    ("Ta", 180.95, 1.70, 1.50),
    ("W", 183.84, 1.62, 2.36),
    ("Re", 186.21, 1.51, 1.90),
    ("Os", 190.23, 1.44, 2.20),
    ("Ir", 192.22, 1.41, 2.20),
    ("Pt", 195.08, 1.36, 2.28),
    ("Au", 196.97, 1.36, 2.54),
    ("Hg", 200.59, 1.32, 2.00),
    ("Tl", 204.38, 1.45, 1.62),
    ("Pb", 207.2, 1.46, 2.33),
    ("Bi", 208.98, 1.48, 2.02),
    ("Po", 209.0, 1.40, 2.00),
    ("At", 210.0, 1.50, 2.20),
    ("Rn", 222.0, 1.50, 2.20),
    ("Fr", 223.0, 2.60, 0.70),
    ("Ra", 226.0, 2.21, 0.90),
    ("Ac", 227.0, 2.15, 1.10),
    ("Th", 232.04, 2.06, 1.30),
    ("Pa", 231.04, 2.00, 1.50),
    ("U", 238.03, 1.96, 1.38),
    ("Np", 237.0, 1.90, 1.36),
    ("Pu", 244.0, 1.87, 1.28),
    ("Am", 243.0, 1.80, 1.13),
    ("Cm", 247.0, 1.69, 1.28),
    ("Bk", 247.0, 1.68, 1.30),
    ("Cf", 251.0, 1.68, 1.30),
    ("Es", 252.0, 1.65, 1.30),
    ("Fm", 257.0, 1.67, 1.30),
    ("Md", 258.0, 1.73, 1.30),
    ("No", 259.0, 1.76, 1.30),
    ("Lr", 266.0, 1.61, 1.30),
    ("Rf", 267.0, 1.57, 1.30),
    ("Db", 268.0, 1.49, 1.30),
    ("Sg", 269.0, 1.43, 1.30),
    ("Bh", 270.0, 1.41, 1.30),
    ("Hs", 277.0, 1.34, 1.30),
    ("Mt", 278.0, 1.29, 1.30),
    ("Ds", 281.0, 1.28, 1.30),
    ("Rg", 282.0, 1.21, 1.30),
    ("Cn", 285.0, 1.22, 1.30),
    ("Nh", 286.0, 1.36, 1.30),
    ("Fl", 289.0, 1.43, 1.30),
    ("Mc", 290.0, 1.62, 1.30),
    ("Lv", 293.0, 1.75, 1.30),
    ("Ts", 294.0, 1.65, 1.30),
    ("Og", 294.0, 1.57, 1.30),
)

SYMBOL_TO_Z: dict[str, int] = {row[0]: i + 1 for i, row in enumerate(_ELEMENT_TABLE)}
Z_TO_SYMBOL: dict[int, str] = {i + 1: row[0] for i, row in enumerate(_ELEMENT_TABLE)}
ELEMENT_MASS: dict[str, float] = {row[0]: row[1] for row in _ELEMENT_TABLE}
ELEMENT_RADIUS: dict[str, float] = {row[0]: row[2] for row in _ELEMENT_TABLE}
ELEMENT_ENEG: dict[str, float] = {row[0]: row[3] for row in _ELEMENT_TABLE}

# Curated CPK/Jmol-inspired colors tuned for crisp contrast on both light and dark canvases.
ELEMENT_COLORS: dict[str, str] = {
    "H": "#e2e8f0",
    "He": "#bae6fd",
    "Li": "#a855f7",
    "Be": "#84cc16",
    "B": "#f59e0b",
    "C": "#475569",
    "N": "#3b82f6",
    "O": "#ef4444",
    "F": "#84cc16",
    "Ne": "#7dd3fc",
    "Na": "#8b5cf6",
    "Mg": "#22c55e",
    "Al": "#64748b",
    "Si": "#d97706",
    "P": "#f97316",
    "S": "#eab308",
    "Cl": "#10b981",
    "Ar": "#67e8f9",
    "K": "#7c3aed",
    "Ca": "#16a34a",
    "Sc": "#94a3b8",
    "Ti": "#64748b",
    "V": "#71717a",
    "Cr": "#6366f1",
    "Mn": "#9333ea",
    "Fe": "#ea580c",
    "Co": "#ec4899",
    "Ni": "#14b8a6",
    "Cu": "#c2410c",
    "Zn": "#6366f1",
    "Ga": "#be185d",
    "Ge": "#0f766e",
    "As": "#9333ea",
    "Se": "#f59e0b",
    "Br": "#991b1b",
    "Rb": "#6d28d9",
    "Sr": "#15803d",
    "Y": "#06b6d4",
    "Zr": "#0891b2",
    "Nb": "#0284c7",
    "Mo": "#0d9488",
    "Ru": "#0e7490",
    "Rh": "#0f766e",
    "Pd": "#0369a1",
    "Ag": "#94a3b8",
    "Cd": "#eab308",
    "In": "#9d174d",
    "Sn": "#475569",
    "Sb": "#7e22ce",
    "Te": "#b45309",
    "I": "#7e22ce",
    "Cs": "#5b21b6",
    "Ba": "#166534",
    "La": "#38bdf8",
    "Ce": "#eab308",
    "Hf": "#0284c7",
    "Ta": "#2563eb",
    "W": "#1d4ed8",
    "Pt": "#64748b",
    "Au": "#eab308",
    "Pb": "#334155",
    "Bi": "#9333ea",
}

_FALLBACK_PALETTE = (
    "#0ea5e9",
    "#10b981",
    "#f59e0b",
    "#ec4899",
    "#8b5cf6",
    "#14b8a6",
    "#f97316",
    "#6366f1",
)

# Default covalent-sum multiplier for periodic bond detection.
# 1.195 captures fcc Al (2.863 A vs 2.892 A) and bcc Li/Na while keeping Na-Na nonbonded in rocksalt NaCl (3.974 A).
DEFAULT_BOND_SCALE = 1.195
MAX_NEIGHBOR_SCALE = 1.42
MIN_NEIGHBOR_CUTOFF_ANG = 3.6
MAX_NEIGHBORS_PER_SITE = 16
MAX_SHIFT_BOUND = 6

# Mirror the native lower envelope in crates/xtb-jobs/src/search/hull.rs.
HULL_TOLERANCE_EV = 1e-10
AREA_TOLERANCE = 1e-12

# Avogadro constant * 1e-24 (converts amu / A^3 to g / cm^3)
_AMU_PER_A3_TO_G_CM3 = 1.66053906660


def element_color(symbol: str) -> str:
    if symbol in ELEMENT_COLORS:
        return ELEMENT_COLORS[symbol]
    idx = sum(ord(ch) for ch in symbol) % len(_FALLBACK_PALETTE)
    return _FALLBACK_PALETTE[idx]


def element_radius(symbol: str) -> float:
    return ELEMENT_RADIUS.get(symbol, 1.30)


def element_mass(symbol: str) -> float:
    return ELEMENT_MASS.get(symbol, 0.0)


def element_z(symbol: str) -> int:
    return SYMBOL_TO_Z.get(symbol, 0)


def _finite_float(value: Any) -> float | None:
    if value is None or isinstance(value, bool):
        return None
    try:
        num = float(value)
    except (TypeError, ValueError):
        return None
    return num if math.isfinite(num) else None


def _round_opt(value: float | None, digits: int = 6) -> float | None:
    if value is None:
        return None
    return round(value, digits)


def _formula_sort_key(symbol: str) -> tuple[float, str]:
    eneg = ELEMENT_ENEG.get(symbol, 2.0)
    # Noble gases (0.00) go last; otherwise ascending Pauling electronegativity (metals first, anions last).
    return (eneg if eneg > 0.0 else 9.99, symbol)


def format_formula(counts: dict[str, int]) -> tuple[str, str, int]:
    """Return (reduced_formula, cell_formula, formula_units_Z)."""
    positive = {el: cnt for el, cnt in counts.items() if cnt > 0}
    if not positive:
        return ("", "", 0)
    order = sorted(positive.keys(), key=_formula_sort_key)
    z_units = 0
    for cnt in positive.values():
        z_units = math.gcd(z_units, cnt)
    z_units = max(1, z_units)
    reduced = "".join(
        f"{el}{'' if positive[el] // z_units == 1 else positive[el] // z_units}" for el in order
    )
    full = "".join(f"{el}{'' if positive[el] == 1 else positive[el]}" for el in order)
    return (reduced, full, z_units)


def _cross(
    u: tuple[float, float, float], v: tuple[float, float, float]
) -> tuple[float, float, float]:
    return (
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    )


def _dot(u: tuple[float, float, float], v: tuple[float, float, float]) -> float:
    return u[0] * v[0] + u[1] * v[1] + u[2] * v[2]


def _norm(u: tuple[float, float, float]) -> float:
    return math.sqrt(u[0] * u[0] + u[1] * u[1] + u[2] * u[2])


def _angle_deg(u: tuple[float, float, float], v: tuple[float, float, float]) -> float:
    nu, nv = _norm(u), _norm(v)
    if nu <= 1e-12 or nv <= 1e-12:
        return 0.0
    cos_a = max(-1.0, min(1.0, _dot(u, v) / (nu * nv)))
    return math.degrees(math.acos(cos_a))


def _invert_3x3(
    m: tuple[tuple[float, float, float], ...],
) -> tuple[tuple[float, float, float], ...] | None:
    a, b, c = m
    bc = _cross(b, c)
    det = _dot(a, bc)
    if abs(det) <= 1e-12:
        return None
    ca = _cross(c, a)
    ab = _cross(a, b)
    inv_det = 1.0 / det
    # Rows of M are a, b, c; M^{-1} has columns bc/det, ca/det, ab/det.
    return (
        (bc[0] * inv_det, ca[0] * inv_det, ab[0] * inv_det),
        (bc[1] * inv_det, ca[1] * inv_det, ab[1] * inv_det),
        (bc[2] * inv_det, ca[2] * inv_det, ab[2] * inv_det),
    )


def _wrap_frac(x: float) -> float:
    w = x - math.floor(x)
    if w >= 1.0 - 1e-9 or abs(w) <= 1e-9:
        return 0.0
    return w


def analyze_structure(
    species: list[str],
    cell_ang: list[list[float]],
    positions_ang: list[list[float]],
) -> dict[str, Any]:
    """Compute lattice metrics, wrapped coordinates, and exact periodic neighbor lists."""
    n_atoms = len(species)
    if len(cell_ang) != 3 or any(len(v) != 3 for v in cell_ang):
        raise ValueError("cell_ang must be a 3x3 matrix of finite floats")
    if len(positions_ang) != n_atoms or any(len(p) != 3 for p in positions_ang):
        raise ValueError("positions_ang must match species length with 3D coordinates")

    cell: tuple[tuple[float, float, float], ...] = tuple(
        (float(v[0]), float(v[1]), float(v[2])) for v in cell_ang
    )
    if not all(math.isfinite(x) for row in cell for x in row):
        raise ValueError("Non-finite cell_ang value")

    a_vec, b_vec, c_vec = cell
    a_len = _norm(a_vec)
    b_len = _norm(b_vec)
    c_len = _norm(c_vec)
    alpha = _angle_deg(b_vec, c_vec)
    beta = _angle_deg(a_vec, c_vec)
    gamma = _angle_deg(a_vec, b_vec)

    bc = _cross(b_vec, c_vec)
    ca = _cross(c_vec, a_vec)
    ab = _cross(a_vec, b_vec)
    det = _dot(a_vec, bc)
    volume = abs(det)
    vol_per_atom = volume / n_atoms if n_atoms > 0 and volume > 1e-12 else None

    total_mass = sum(element_mass(el) for el in species)
    density = (
        (total_mass / volume) * _AMU_PER_A3_TO_G_CM3
        if volume > 1e-12 and total_mass > 0.0
        else None
    )

    inv_cell = _invert_3x3(cell)
    frac_coords: list[list[float]] = []
    wrapped_cart: list[list[float]] = []
    for raw_pos in positions_ang:
        px, py, pz = float(raw_pos[0]), float(raw_pos[1]), float(raw_pos[2])
        if not (math.isfinite(px) and math.isfinite(py) and math.isfinite(pz)):
            raise ValueError("Non-finite positions_ang value")
        if inv_cell is not None:
            u = _wrap_frac(px * inv_cell[0][0] + py * inv_cell[1][0] + pz * inv_cell[2][0])
            v = _wrap_frac(px * inv_cell[0][1] + py * inv_cell[1][1] + pz * inv_cell[2][1])
            w = _wrap_frac(px * inv_cell[0][2] + py * inv_cell[1][2] + pz * inv_cell[2][2])
            cx = u * a_vec[0] + v * b_vec[0] + w * c_vec[0]
            cy = u * a_vec[1] + v * b_vec[1] + w * c_vec[1]
            cz = u * a_vec[2] + v * b_vec[2] + w * c_vec[2]
        else:
            u = v = w = 0.0
            cx, cy, cz = px, py, pz
        frac_coords.append([round(u, 6), round(v, 6), round(w, 6)])
        wrapped_cart.append([round(cx, 6), round(cy, 6), round(cz, 6)])

    # Exact periodic neighbor search using perpendicular heights of the cell.
    radii = [element_radius(el) for el in species]
    max_r = max(radii) if radii else 1.3
    global_cutoff = min(5.8, max(MIN_NEIGHBOR_CUTOFF_ANG, MAX_NEIGHBOR_SCALE * 2.0 * max_r))

    neighbors: list[list[list[Any]]] = [[] for _ in range(n_atoms)]
    min_dist_global: float | None = None

    if inv_cell is not None and volume > 1e-12 and n_atoms > 0:
        area_bc = _norm(bc)
        area_ca = _norm(ca)
        area_ab = _norm(ab)
        h_a = volume / area_bc if area_bc > 1e-12 else 0.0
        h_b = volume / area_ca if area_ca > 1e-12 else 0.0
        h_c = volume / area_ab if area_ab > 1e-12 else 0.0

        na = min(MAX_SHIFT_BOUND, int(math.ceil(global_cutoff / h_a)) + 1) if h_a > 1e-6 else 1
        nb = min(MAX_SHIFT_BOUND, int(math.ceil(global_cutoff / h_b)) + 1) if h_b > 1e-6 else 1
        nc = min(MAX_SHIFT_BOUND, int(math.ceil(global_cutoff / h_c)) + 1) if h_c > 1e-6 else 1

        # Maximum span inside [0, 1)^3 unit cell across any pair of atoms.
        corners = (
            (0.0, 0.0, 0.0),
            a_vec,
            b_vec,
            c_vec,
            (a_vec[0] + b_vec[0], a_vec[1] + b_vec[1], a_vec[2] + b_vec[2]),
            (a_vec[0] + c_vec[0], a_vec[1] + c_vec[1], a_vec[2] + c_vec[2]),
            (b_vec[0] + c_vec[0], b_vec[1] + c_vec[1], b_vec[2] + c_vec[2]),
            (
                a_vec[0] + b_vec[0] + c_vec[0],
                a_vec[1] + b_vec[1] + c_vec[1],
                a_vec[2] + b_vec[2] + c_vec[2],
            ),
        )
        max_cell_diag = 0.0
        for p1 in corners:
            for p2 in corners:
                d = _norm((p1[0] - p2[0], p1[1] - p2[1], p1[2] - p2[2]))
                if d > max_cell_diag:
                    max_cell_diag = d
        max_shift_norm = global_cutoff + max_cell_diag

        shifts: list[tuple[int, int, int, float, float, float]] = []
        for da in range(-na, na + 1):
            for db in range(-nb, nb + 1):
                for dc in range(-nc, nc + 1):
                    sx = da * a_vec[0] + db * b_vec[0] + dc * c_vec[0]
                    sy = da * a_vec[1] + db * b_vec[1] + dc * c_vec[1]
                    sz = da * a_vec[2] + db * b_vec[2] + dc * c_vec[2]
                    if math.sqrt(sx * sx + sy * sy + sz * sz) <= max_shift_norm + 1e-6:
                        shifts.append((da, db, dc, sx, sy, sz))

        # Recompute unrounded wrapped Cartesian for precision during distance search.
        exact_cart = [
            (
                f[0] * a_vec[0] + f[1] * b_vec[0] + f[2] * c_vec[0],
                f[0] * a_vec[1] + f[1] * b_vec[1] + f[2] * c_vec[1],
                f[0] * a_vec[2] + f[1] * b_vec[2] + f[2] * c_vec[2],
            )
            for f in frac_coords
        ]

        global_cutoff_sq = global_cutoff * global_cutoff
        for i in range(n_atoms):
            xi, yi, zi = exact_cart[i]
            ri = radii[i]
            cand_nbrs: list[tuple[float, int, int, int, int]] = []
            for j in range(n_atoms):
                xj, yj, zj = exact_cart[j]
                pair_max = max(MIN_NEIGHBOR_CUTOFF_ANG, MAX_NEIGHBOR_SCALE * (ri + radii[j]))
                pair_max_sq = min(global_cutoff_sq, pair_max * pair_max)
                bx = xj - xi
                by = yj - yi
                bz = zj - zi
                for da, db, dc, sx, sy, sz in shifts:
                    if i == j and da == 0 and db == 0 and dc == 0:
                        continue
                    dx = bx + sx
                    dy = by + sy
                    dz = bz + sz
                    d2 = dx * dx + dy * dy + dz * dz
                    if d2 <= pair_max_sq and d2 > 1e-10:
                        d = math.sqrt(d2)
                        cand_nbrs.append((d, j, da, db, dc))
            cand_nbrs.sort(key=lambda item: (item[0], item[1], item[2], item[3], item[4]))
            if cand_nbrs:
                if min_dist_global is None or cand_nbrs[0][0] < min_dist_global:
                    min_dist_global = cand_nbrs[0][0]
            # Keep closest neighbors up to MAX_NEIGHBORS_PER_SITE; ensure all default-bonded sites stay included.
            kept: list[list[Any]] = []
            for idx_n, (d, j, da, db, dc) in enumerate(cand_nbrs):
                is_default_bond = d <= DEFAULT_BOND_SCALE * (ri + radii[j])
                if idx_n < MAX_NEIGHBORS_PER_SITE or is_default_bond:
                    kept.append([j, round(d, 4), da, db, dc])
                else:
                    break
            neighbors[i] = kept

    # Compute default coordination summary for table sorting/filtering.
    default_cns: list[int] = []
    for i in range(n_atoms):
        ri = radii[i]
        cn = sum(1 for nbr in neighbors[i] if nbr[1] <= DEFAULT_BOND_SCALE * (ri + radii[nbr[0]]))
        default_cns.append(cn)
    avg_cn = round(sum(default_cns) / n_atoms, 2) if n_atoms > 0 else 0.0

    return {
        "cell_ang": [[round(x, 6) for x in row] for row in cell],
        "frac": frac_coords,
        "cart": wrapped_cart,
        "lattice": {
            "a": round(a_len, 4),
            "b": round(b_len, 4),
            "c": round(c_len, 4),
            "alpha": round(alpha, 2),
            "beta": round(beta, 2),
            "gamma": round(gamma, 2),
            "volume": round(volume, 4),
            "vol_per_atom": _round_opt(vol_per_atom, 4),
            "density": _round_opt(density, 4),
        },
        "min_dist": _round_opt(min_dist_global, 4),
        "avg_cn": avg_cn,
        "neighbors": neighbors,
    }


def _cross_2d(o: tuple[float, float], a: tuple[float, float], b: tuple[float, float]) -> float:
    return (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])


def compute_binary_hull(points: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Compute ordered lower convex hull vertices [(x, form_e, formula, cand_idx)] for a binary system."""
    by_x: dict[float, dict[str, Any]] = {}
    for pt in points:
        x = pt["x"]
        y = pt["formation_ev_per_atom"]
        if x is None or y is None:
            continue
        key = x
        if key not in by_x or y < by_x[key]["formation_ev_per_atom"]:
            by_x[key] = pt
    ordered = [by_x[k] for k in sorted(by_x.keys())]
    if len(ordered) <= 2:
        return ordered
    hull: list[dict[str, Any]] = []
    for pt in ordered:
        while len(hull) >= 2:
            o = (hull[-2]["x"], hull[-2]["formation_ev_per_atom"])
            a = (hull[-1]["x"], hull[-1]["formation_ev_per_atom"])
            b = (pt["x"], pt["formation_ev_per_atom"])
            if _cross_2d(o, a, b) <= HULL_TOLERANCE_EV * (b[0] - o[0]):
                hull.pop()
            else:
                break
        hull.append(pt)
    return hull


def _convex_polygon_2d(pts: list[tuple[float, float, str]]) -> list[str]:
    """Return CCW convex hull vertex labels for coplanar 2D points."""
    uniq = sorted(set(pts))
    if len(uniq) <= 2:
        return [p[2] for p in uniq]
    lower: list[tuple[float, float, str]] = []
    for p in uniq:
        while len(lower) >= 2 and _cross_2d(lower[-2][:2], lower[-1][:2], p[:2]) <= AREA_TOLERANCE:
            lower.pop()
        lower.append(p)
    upper: list[tuple[float, float, str]] = []
    for p in reversed(uniq):
        while len(upper) >= 2 and _cross_2d(upper[-2][:2], upper[-1][:2], p[:2]) <= AREA_TOLERANCE:
            upper.pop()
        upper.append(p)
    poly = lower[:-1] + upper[:-1]
    return [p[2] for p in poly]


def compute_ternary_hull_facets(
    compositions: list[dict[str, Any]],
) -> list[list[str]]:
    """Subdivide the elemental triangle, then merge coplanar triangles into faces."""
    # Use fractions directly in the elemental simplex. The SVG projection is affine.
    points = {
        c["formula"]: (c["fracs"][1], c["fracs"][2], c["formation_ev_per_atom"])
        for c in compositions
        if c["formation_ev_per_atom"] is not None
        and c["above_hull_ev_per_atom"] is not None
        and c["above_hull_ev_per_atom"] <= HULL_TOLERANCE_EV
    }
    by_position = {p[:2]: key for key, p in points.items()}
    corners = [(0, 0), (1, 0), (0, 1)]
    if any(corner not in by_position for corner in corners):
        return []

    def plane(a: str, b: str, c: str) -> tuple[float, float, float] | None:
        x, y, z = points[a]
        u, v, w = points[b]
        r, s, t = points[c]
        area = (u - x) * (s - y) - (v - y) * (r - x)
        if area <= AREA_TOLERANCE:
            return None
        dx = ((w - z) * (s - y) - (t - z) * (v - y)) / area
        dy = ((u - x) * (t - z) - (r - x) * (w - z)) / area
        return dx, dy, z - dx * x - dy * y

    def residual(key: str, coefficients: tuple[float, float, float]) -> float:
        x, y, energy = points[key]
        dx, dy, offset = coefficients
        return energy - (dx * x + dy * y + offset)

    first = tuple(by_position[corner] for corner in corners)
    initial = plane(*first)
    assert initial is not None  # The pure elements span unit area.
    faces = {first: initial}
    for key in sorted(points, key=lambda k: points[k][2]):
        # Only the boundary of the removed patch needs new triangles. Internal
        # edges cancel because adjacent triangles traverse them in opposite directions.
        boundary = set()
        for triangle, coefficients in list(faces.items()):
            if residual(key, coefficients) >= -HULL_TOLERANCE_EV:
                continue
            del faces[triangle]
            a, b, c = triangle
            for i, j in ((a, b), (b, c), (c, a)):
                if (j, i) in boundary:
                    boundary.remove((j, i))
                else:
                    boundary.add((i, j))
        for i, j in sorted(boundary):
            new = plane(i, j, key)
            if new is not None:
                faces[i, j, key] = new

    # Assign each triangle to just one supporting plane. Independent approximate
    # plane fits can otherwise claim the same patch more than once.
    groups: dict[tuple[float, float, float], list[tuple[str, ...]]] = {}
    for triangle, coefficients in faces.items():
        for existing in groups:
            if all(abs(residual(k, existing)) <= HULL_TOLERANCE_EV for k in triangle):
                coefficients = existing
                break
        groups.setdefault(coefficients, []).append(triangle)

    def area(poly: list[str] | tuple[str, ...]) -> float:
        return math.fsum(
            points[poly[i - 1]][0] * points[k][1] - points[poly[i - 1]][1] * points[k][0]
            for i, k in enumerate(poly)
        )

    facets = []
    for triangles in groups.values():
        vertices = {key for tri in triangles for key in tri}
        polygon = _convex_polygon_2d([(points[k][0], points[k][1], k) for k in vertices])
        # Never bridge a gap between disconnected patches with similar slopes.
        if abs(area(polygon) - math.fsum(map(area, triangles))) <= AREA_TOLERANCE:
            facets.append(polygon)
        else:
            facets.extend(list(tri) for tri in triangles)
    return facets


def load_attempts(path: Path) -> tuple[dict[str, dict[str, Any]], dict[str, Any]]:
    """Parse attempts.jsonl into a lookup by candidate id and aggregate summary."""
    by_id: dict[str, dict[str, Any]] = {}
    status_counts: Counter[str] = Counter()
    status_evals: Counter[str] = Counter()
    operator_counts: Counter[str] = Counter()
    operator_evals: Counter[str] = Counter()
    generations: set[int] = set()
    total_attempts = 0
    total_evals = 0
    parse_errors = 0

    for raw_line in path.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line:
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError:
            parse_errors += 1
            continue
        if not isinstance(row, dict):
            parse_errors += 1
            continue
        total_attempts += 1
        status = str(row.get("status") or "unknown")
        operator = str(row.get("operator") or "unknown")
        evals = int(row["evaluations"]) if isinstance(row.get("evaluations"), (int, float)) else 0
        steps = int(row["steps"]) if isinstance(row.get("steps"), (int, float)) else None
        gen = int(row["generation"]) if isinstance(row.get("generation"), (int, float)) else None
        if gen is not None:
            generations.add(gen)
        status_counts[status] += 1
        status_evals[status] += evals
        operator_counts[operator] += 1
        operator_evals[operator] += evals
        total_evals += evals

        cid = row.get("id")
        if cid is not None:
            parents_raw = row.get("parents")
            parents = (
                [p for p in parents_raw if isinstance(p, (int, str))]
                if isinstance(parents_raw, list)
                else []
            )
            by_id[str(cid)] = {
                "generation": gen,
                "operator": operator,
                "parents": parents,
                "evaluations": evals,
                "steps": steps,
                "status": status,
                "duplicate_of": row.get("duplicate_of"),
            }

    summary = {
        "source_name": path.name,
        "total_attempts": total_attempts,
        "total_evaluations": total_evals,
        "generations": sorted(generations),
        "parse_errors": parse_errors,
        "by_status": [
            {"name": k, "count": status_counts[k], "evaluations": status_evals[k]}
            for k in sorted(status_counts.keys(), key=lambda s: (-status_counts[s], s))
        ],
        "by_operator": [
            {"name": k, "count": operator_counts[k], "evaluations": operator_evals[k]}
            for k in sorted(operator_counts.keys(), key=lambda s: (-operator_counts[s], s))
        ],
    }
    return by_id, summary


def _normalize_input(raw: Any) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    """Accept standard result.json dicts, bare candidate lists, or a single structure dict."""
    if isinstance(raw, list):
        return ({}, [item for item in raw if isinstance(item, dict)])
    if isinstance(raw, dict):
        if isinstance(raw.get("candidates"), list):
            return (raw, [item for item in raw["candidates"] if isinstance(item, dict)])
        if "species" in raw and "cell_ang" in raw and "positions_ang" in raw:
            return ({}, [raw])
        raise ValueError(
            "Input JSON object must contain a 'candidates' list or a structure with "
            "'species', 'cell_ang', and 'positions_ang'."
        )
    raise ValueError("Input JSON must be an object or a list of candidate structures.")


def _infer_elements(meta: dict[str, Any], raw_candidates: list[dict[str, Any]]) -> list[str]:
    seen: list[str] = []
    if isinstance(meta.get("elements"), list):
        for el in meta["elements"]:
            if isinstance(el, str) and el and el not in seen:
                seen.append(el)
    for cand in raw_candidates:
        sp = cand.get("species")
        if isinstance(sp, list):
            for el in sp:
                if isinstance(el, str) and el and el not in seen:
                    seen.append(el)
    return seen


def _extract_extra_fields(cand: dict[str, Any]) -> dict[str, str]:
    """Capture informative non-standard fields (e.g. dopant info, parent site, notes) safely as strings."""
    standard = {
        "id",
        "species",
        "numbers",
        "cell_ang",
        "positions_ang",
        "energy_ev_per_atom",
        "formation_ev_per_atom",
        "above_hull_ev_per_atom",
        "fmax_ev_per_ang",
        "stress_max_gpa",
        "backend",
        "label",
        "name",
    }
    extras: dict[str, str] = {}
    for k, v in cand.items():
        if k in standard or v is None:
            continue
        if isinstance(v, (str, int, float, bool)):
            extras[str(k)] = str(v)
        elif (
            isinstance(v, list)
            and len(v) <= 8
            and all(isinstance(x, (str, int, float, bool)) for x in v)
        ):
            extras[str(k)] = ", ".join(str(x) for x in v)
    return extras


def build_payload(
    raw_data: Any,
    result_name: str,
    attempts_by_id: dict[str, dict[str, Any]] | None = None,
    attempts_summary: dict[str, Any] | None = None,
    custom_title: str | None = None,
) -> dict[str, Any]:
    """Transform a ReShiki result JSON (relaxed or unrelaxed) into the explorer payload."""
    meta, raw_candidates = _normalize_input(raw_data)
    elements = _infer_elements(meta, raw_candidates)
    attempts_map = attempts_by_id or {}
    campaign = meta.get("experiment") == "campaign_single_points"
    generators = []
    if campaign:
        for i, source in enumerate(meta["sources"]):
            options = source.get("options", {})
            method = options.get("method")
            if not method:
                if options.get("explore"):
                    method = "explore"
                elif options.get("random_only"):
                    method = "random"
                elif "random_only" in options:
                    method = "evolution"
                else:
                    method = "unspecified"
            total, exclusive = source["family_count"], source["unique_families"]
            if (
                source["source_index"] != i
                or type(total) is not int
                or type(exclusive) is not int
                or not 0 <= exclusive <= total
            ):
                raise ValueError(f"Invalid coverage summary for generator {i + 1}")
            generators.append(
                {
                    "source_index": i,
                    "model": str(source["model"]),
                    "method": str(method),
                    "seed": str(options["seed"]) if options.get("seed") is not None else None,
                    "family_count": total,
                    "unique_families": exclusive,
                }
            )

    candidates_out: list[dict[str, Any]] = []
    element_set: set[str] = set(elements)

    for idx, cand in enumerate(raw_candidates):
        species_raw = cand.get("species")
        if (not isinstance(species_raw, list) or not species_raw) and isinstance(
            cand.get("numbers"), list
        ):
            species_raw = [Z_TO_SYMBOL.get(int(z), f"Z{z}") for z in cand["numbers"]]
        if not isinstance(species_raw, list) or not species_raw:
            raise ValueError(f"Candidate at index {idx} is missing a non-empty 'species' list")
        species = [str(el) for el in species_raw]
        element_set.update(species)

        geom = analyze_structure(species, cand["cell_ang"], cand["positions_ang"])
        counts = Counter(species)
        reduced_formula, cell_formula, z_units = format_formula(dict(counts))

        raw_id = cand.get("id")
        cand_id = str(raw_id) if raw_id is not None else str(idx + 1)
        label = cand.get("label") or cand.get("name")
        label_str = str(label) if label is not None else None

        energy = _finite_float(cand.get("energy_ev_per_atom"))
        formation = _finite_float(cand.get("formation_ev_per_atom"))
        above_hull = _finite_float(cand.get("above_hull_ev_per_atom"))
        fmax = _finite_float(cand.get("fmax_ev_per_ang"))
        stress = _finite_float(cand.get("stress_max_gpa"))
        backend = str(cand["backend"]) if cand.get("backend") is not None else None

        n_atoms = len(species)
        fracs = [counts.get(el, 0) / n_atoms for el in elements] if elements else []

        attempt_info = attempts_map.get(cand_id)
        extras = _extract_extra_fields(cand)
        attribution = {}
        if campaign:
            members = []
            for member in cand["members"]:
                index = member["source_index"]
                if type(index) is not int or not 0 <= index < len(generators):
                    raise ValueError(f"Unknown generator in family {cand_id}")
                members.append({"source_index": index, "candidate_id": member["candidate_id"]})
            winner = {
                "source_index": cand["source_index"],
                "candidate_id": cand["source_candidate_id"],
            }
            if winner not in members or len(members) != cand["family_size"]:
                raise ValueError(f"Inconsistent members in family {cand_id}")
            for field in ("source_index", "source_candidate_id", "family_size", "family_id"):
                extras.pop(field, None)
            runs = sorted({m["source_index"] + 1 for m in members})
            attribution = {
                "members": members,
                "source_index": winner["source_index"],
                "source_candidate_id": winner["candidate_id"],
                "generator_runs": ", ".join(map(str, runs)),
                "family_size": len(members),
            }

        candidates_out.append(
            {
                "idx": idx,
                "id": cand_id,
                "label": label_str,
                "space_group": cand.get("space_group_symbol"),
                "family_id": cand.get("family_id"),
                "representative": cand.get("family_representative"),
                "formula": reduced_formula,
                "cell_formula": cell_formula,
                "z_units": z_units,
                "n_atoms": n_atoms,
                "species": species,
                "counts": {el: counts[el] for el in sorted(counts.keys(), key=_formula_sort_key)},
                "fracs": fracs,
                "energy_ev_per_atom": energy,
                "formation_ev_per_atom": formation,
                "above_hull_ev_per_atom": above_hull,
                "fmax_ev_per_ang": _round_opt(fmax, 6),
                "stress_max_gpa": _round_opt(stress, 5),
                "backend": backend,
                "attempt": attempt_info,
                "extras": extras,
                **attribution,
                **geom,
            }
        )

    # Determine capabilities of this dataset.
    has_energy = any(c["energy_ev_per_atom"] is not None for c in candidates_out)
    has_formation = any(c["formation_ev_per_atom"] is not None for c in candidates_out)
    has_hull = any(c["above_hull_ev_per_atom"] is not None for c in candidates_out)
    has_forces = any(
        c["fmax_ev_per_ang"] is not None or c["stress_max_gpa"] is not None for c in candidates_out
    )
    has_labels = any(c["label"] is not None for c in candidates_out)
    has_attempts_per_cand = any(c["attempt"] is not None for c in candidates_out)

    # Compute relative energy (meV/atom) within the dataset (and per formula).
    best_by_formula: dict[str, float] = {}
    global_min_energy: float | None = None
    for c in candidates_out:
        e = c["energy_ev_per_atom"]
        if e is None:
            continue
        if global_min_energy is None or e < global_min_energy:
            global_min_energy = e
        f = c["formula"]
        if f not in best_by_formula or e < best_by_formula[f]:
            best_by_formula[f] = e

    for c in candidates_out:
        e = c["energy_ev_per_atom"]
        if e is not None and global_min_energy is not None:
            c["rel_energy_mev"] = round((e - global_min_energy) * 1000.0, 3)
            c["formula_rel_mev"] = round((e - best_by_formula[c["formula"]]) * 1000.0, 3)
        else:
            c["rel_energy_mev"] = None
            c["formula_rel_mev"] = None

    # Group best candidate per unique reduced formula for composition/phase plots.
    comp_groups: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for c in candidates_out:
        comp_groups[c["formula"]].append(c)

    compositions: list[dict[str, Any]] = []
    for formula, group in sorted(comp_groups.items()):
        if has_hull:
            ranked = sorted(
                group,
                key=lambda r: (
                    r["above_hull_ev_per_atom"] if r["above_hull_ev_per_atom"] is not None else 1e9,
                    r["energy_ev_per_atom"] if r["energy_ev_per_atom"] is not None else 1e9,
                    r["idx"],
                ),
            )
        elif has_energy:
            ranked = sorted(
                group,
                key=lambda r: (
                    r["energy_ev_per_atom"] if r["energy_ev_per_atom"] is not None else 1e9,
                    r["idx"],
                ),
            )
        else:
            ranked = group
        best = ranked[0]
        compositions.append(
            {
                "formula": formula,
                "count": len(group),
                "best_idx": best["idx"],
                "best_id": best["id"],
                "fracs": best["fracs"],
                "energy_ev_per_atom": best["energy_ev_per_atom"],
                "formation_ev_per_atom": best["formation_ev_per_atom"],
                "above_hull_ev_per_atom": best["above_hull_ev_per_atom"],
                "on_hull": (
                    best["above_hull_ev_per_atom"] is not None
                    and best["above_hull_ev_per_atom"] <= HULL_TOLERANCE_EV
                ),
            }
        )

    n_compositions = len(compositions)
    variable_comp = bool(meta.get("variable_composition")) or n_compositions > 1

    # Select plot mode and compute hull geometry if applicable.
    ternary_facets: list[list[str]] = []
    binary_hull: list[dict[str, Any]] = []

    if len(elements) == 3 and n_compositions > 1 and has_formation and has_hull:
        plot_mode = "ternary_hull"
        ternary_facets = compute_ternary_hull_facets(compositions)
    elif len(elements) == 3 and n_compositions > 1 and has_energy:
        plot_mode = "ternary_energy"
    elif len(elements) == 2 and n_compositions > 1 and has_formation and has_hull:
        plot_mode = "binary_hull"
        binary_pts = [
            {
                "x": comp["fracs"][1],
                "formation_ev_per_atom": comp["formation_ev_per_atom"],
                "formula": comp["formula"],
                "best_idx": comp["best_idx"],
            }
            for comp in compositions
            if len(comp["fracs"]) == 2
        ]
        binary_hull = compute_binary_hull(binary_pts)
    elif len(elements) == 2 and n_compositions > 1 and has_energy:
        plot_mode = "binary_energy"
    elif has_energy:
        plot_mode = "energy_landscape"
    else:
        plot_mode = "structure_only"

    # Element metadata for client-side styling, radii, and Z display.
    all_elements = sorted(
        element_set, key=lambda el: (elements.index(el) if el in elements else 999, el)
    )
    element_meta = {
        el: {
            "z": element_z(el),
            "r": element_radius(el),
            "color": element_color(el),
            "mass": element_mass(el),
        }
        for el in all_elements
    }

    # Build informative default title.
    if custom_title:
        title = custom_title
    elif n_compositions == 1 and compositions:
        title = f"{compositions[0]['formula']} Crystal Explorer"
    elif elements:
        title = f"{'–'.join(elements)} Crystal Search Explorer"
    else:
        title = f"Crystal Explorer · {result_name}"

    warnings_raw = meta.get("warnings")
    warnings = [str(w) for w in warnings_raw] if isinstance(warnings_raw, list) else []

    options_raw = meta.get("options")
    options = options_raw if isinstance(options_raw, dict) else {}

    attempts_count = meta.get("attempts")
    if attempts_count is None:
        attempts_count = meta.get("assessments")

    run_meta = {
        "source_file": result_name,
        "model": str(meta["model"]) if meta.get("model") is not None else None,
        "weights_sha256": str(meta["weights_sha256"])
        if meta.get("weights_sha256") is not None
        else None,
        "variable_composition": variable_comp,
        "attempts": int(attempts_count) if isinstance(attempts_count, (int, float)) else None,
        "evaluations": int(meta["evaluations"])
        if isinstance(meta.get("evaluations"), (int, float))
        else None,
        "elapsed_seconds": _round_opt(_finite_float(meta.get("elapsed_seconds")), 2),
        "options": {
            str(k): v
            for k, v in options.items()
            if isinstance(v, (str, int, float, bool)) or v is None
        },
        "warnings": warnings,
        "planned_compositions": len(meta["atom_counts"])
        if isinstance(meta.get("atom_counts"), list)
        else None,
    }
    if campaign:
        run_meta["experiment"] = meta["experiment"]
        run_meta["sources"] = generators

    return {
        "schema": 1,
        "hull_tolerance_mev_per_atom": 1000 * HULL_TOLERANCE_EV,
        "title": title,
        "elements": elements,
        "element_meta": element_meta,
        "default_bond_scale": DEFAULT_BOND_SCALE,
        "plot_mode": plot_mode,
        "capabilities": {
            "has_energy": has_energy,
            "has_formation": has_formation,
            "has_hull": has_hull,
            "has_forces": has_forces,
            "has_labels": has_labels,
            "has_attempts": attempts_summary is not None or has_attempts_per_cand,
            "multi_composition": n_compositions > 1,
        },
        "family_count": len(candidates_out) if campaign else len(meta.get("families", [])),
        "run": run_meta,
        "compositions": compositions,
        "ternary_facets": ternary_facets,
        "binary_hull": binary_hull,
        "attempts_summary": attempts_summary,
        "candidates": candidates_out,
    }


def serialize_json_for_html(payload: dict[str, Any]) -> str:
    """Serialize payload to JSON safe for embedding inside an HTML <script> tag."""
    text = json.dumps(payload, separators=(",", ":"), allow_nan=False)
    return (
        text.replace("<", "\\u003c")
        .replace(">", "\\u003e")
        .replace("&", "\\u0026")
        .replace("\u2028", "\\u2028")
        .replace("\u2029", "\\u2029")
    )


def render_html(payload: dict[str, Any], template_path: Path | None = None) -> str:
    """Inject the safely escaped payload into explorer.html."""
    tpl = template_path or Path(__file__).with_name("explorer.html")
    template_text = tpl.read_text(encoding="utf-8")
    safe_title = html.escape(str(payload.get("title") or "Crystal Explorer"), quote=True)
    safe_json = serialize_json_for_html(payload)
    if "__RESHIKI_DATA__" not in template_text:
        raise ValueError(f"Template {tpl} is missing the __RESHIKI_DATA__ placeholder")
    rendered = template_text.replace("__RESHIKI_TITLE__", safe_title)
    rendered = rendered.replace("__RESHIKI_DATA__", safe_json, 1)
    return rendered


def resolve_attempts_path(
    result_path: Path,
    explicit_attempts: Path | None,
    disable_attempts: bool,
) -> Path | None:
    if disable_attempts:
        return None
    if explicit_attempts is not None:
        if not explicit_attempts.is_file():
            raise FileNotFoundError(f"Attempts file not found: {explicit_attempts}")
        return explicit_attempts
    sibling = result_path.parent / "attempts.jsonl"
    return sibling if sibling.is_file() else None


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Generate a self-contained offline interactive HTML crystal explorer."
    )
    parser.add_argument(
        "result",
        type=Path,
        help="Path to ReShiki result.json or a JSON file containing candidate structures.",
    )
    parser.add_argument(
        "--out",
        type=Path,
        help="Output HTML file path (writes to stdout if omitted).",
    )
    parser.add_argument(
        "--attempts",
        type=Path,
        default=None,
        help="Optional attempts.jsonl path (autodetected alongside RESULT if omitted).",
    )
    parser.add_argument(
        "--no-attempts",
        action="store_true",
        help="Disable autodetection of a sibling attempts.jsonl file.",
    )
    parser.add_argument(
        "--title",
        type=str,
        default=None,
        help="Optional custom report title.",
    )
    parser.add_argument(
        "--template",
        type=Path,
        default=None,
        help="Optional custom HTML template path (defaults to scripts/crystal_search/explorer.html).",
    )
    parser.add_argument(
        "--stability", type=Path, help="Optional report from stability.py for this exact result"
    )
    parser.add_argument("--candidate", help="Select this candidate ID on opening the report")
    args = parser.parse_args(argv)

    if not args.result.is_file():
        print(f"Error: result file not found: {args.result}", file=sys.stderr)
        return 1

    source = args.result.read_bytes()
    raw_data = json.loads(source)
    pooled = isinstance(raw_data, dict) and "sources" in raw_data
    if isinstance(raw_data, dict) and raw_data.get("experiment") == "pet_refinement":
        if args.attempts:
            parser.error("A search journal cannot describe PET refinements")
        args.no_attempts = True
    if pooled and args.attempts:
        parser.error(
            "Pooled candidates have new IDs. A single search journal cannot be paired with them"
        )
    attempts_path = resolve_attempts_path(args.result, args.attempts, args.no_attempts or pooled)
    attempts_by_id: dict[str, dict[str, Any]] | None = None
    attempts_summary: dict[str, Any] | None = None
    if attempts_path is not None:
        attempts_by_id, attempts_summary = load_attempts(attempts_path)

    payload = build_payload(
        raw_data,
        result_name=args.result.name,
        attempts_by_id=attempts_by_id,
        attempts_summary=attempts_summary,
        custom_title=args.title,
    )
    if args.stability:
        report = json.loads(args.stability.read_bytes())
        if (
            report.get("experiment") != "search_stability"
            or report.get("result_sha256") != hashlib.sha256(source).hexdigest()
        ):
            parser.error("The stability report must come from this exact search result")
        scores = {str(c["candidate_id"]): c for c in report["candidates"]}
        if len(scores) != len(report["candidates"]) or set(scores) != {
            c["id"] for c in payload["candidates"]
        }:
            parser.error("The stability report must contain one score per candidate")
        for candidate in payload["candidates"]:
            score = scores[candidate["id"]]
            candidate["comparison"] = score
            candidate["checked_gap"] = _finite_float(score.get("augmented_above_hull_mev_per_atom"))
            candidate["fixed_gap"] = score.get("vs_fixed_hull_mev_per_atom")
            candidate["model_difference"] = score.get("cross_check", {}).get(
                "absolute_disagreement_mev_per_atom"
            )
            candidate["cross_rank"] = score.get("cross_check", {}).get("rank_among_checked")
            candidate["cross_hull_gap"] = _finite_float(
                score.get("cross_check", {}).get("augmented_above_hull_mev_per_atom")
            )
            candidate["match_ids"] = " ".join(m["material_id"] for m in score["mp_matches"])
        payload["comparison"] = {
            key: report[key]
            for key in ("database_version", "reference_count", "threshold_mev_per_atom")
        }
        payload["comparison"]["cross_count"] = report.get("cross_check", {}).get("count", 0)
        # A partial set of single points can omit a lower-energy competitor.
        # Keep those individual checks visible, but never present a partial hull.
        payload["comparison"]["cross_hull"] = (
            report.get("cross_check", {}).get("selection") == "all"
            and payload["comparison"]["cross_count"] == len(scores)
            and all(
                c["cross_hull_gap"] is not None
                and _finite_float(c["comparison"]["cross_check"].get("energy_ev_per_atom"))
                is not None
                for c in payload["candidates"]
            )
        )
        payload["comparison"]["secondary"] = (
            report.get("cross_check", {}).get("evaluator", {}).get("model")
        )
        payload["comparison"]["primary"] = report.get("reference_evaluator", {}).get("model")
    if args.candidate:
        ids = [c["id"] for c in payload["candidates"]]
        if args.candidate not in ids:
            parser.error("Requested candidate ID was not found")
        payload["selection"] = ids.index(args.candidate)
    output_html = render_html(payload, template_path=args.template)

    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        if args.out.exists():
            parser.error("Choose a new output path")
        with args.out.open("x", encoding="utf-8") as stream:
            stream.write(output_html)
        print(
            f"Wrote {args.out} ({len(payload['candidates'])} candidates, "
            f"mode={payload['plot_mode']}"
            f"{', attempts=' + str(attempts_summary['total_attempts']) if attempts_summary else ''})",
            file=sys.stderr,
        )
    else:
        sys.stdout.write(output_html)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
