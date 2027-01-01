"""Reaction paths and energy profiles through an xTB-enabled ReShiki CLI."""

from __future__ import annotations

import json
import os
import subprocess
from dataclasses import dataclass
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import Any, Literal, Sequence

from ._errors import ReShikiError

_Path = str | os.PathLike[str]


@dataclass(frozen=True)
class PathResult:
    """The CLI's JSON, completion status, printed summary and progress or warnings."""

    report: dict[str, Any]
    complete: bool
    stdout: str
    stderr: str


def _run(
    executable: _Path,
    args: list[str],
    *,
    report: Path | None = None,
    outputs: Sequence[_Path | None] = (),
) -> PathResult:
    # An earlier report must never stand in for a partial result. The CLI also
    # checks each destination at creation time, including the XYZ sidecars.
    for path in (report, *outputs):
        if path is not None and os.path.lexists(path):
            raise FileExistsError(f"Output already exists: {path}")
    try:
        process = subprocess.run(
            [os.fspath(executable), "--cli", *args],
            stdin=subprocess.DEVNULL,
            capture_output=True,
            encoding="utf-8",
            errors="replace",
        )
    except OSError as exc:
        raise ReShikiError(
            f"Cannot run {executable}: {exc}. Set executable= to the ReShiki CLI built with xTB."
        ) from exc

    def failure(reason: str) -> ReShikiError:
        details = process.stderr.strip() or process.stdout.strip() or reason
        code = "invalid_arguments" if process.returncode == 2 else "failed"
        return ReShikiError(f"reshiki {args[0]} exited {process.returncode}. {details}", code)

    if process.returncode not in (0, 1):
        raise failure("Calculation failed.")
    try:
        data = json.loads(report.read_bytes() if report is not None else process.stdout)
    except (OSError, ValueError) as exc:
        raise failure(f"Could not read the JSON result ({exc}).") from exc
    if not isinstance(data, dict):
        raise failure("Expected a JSON object.")
    return PathResult(data, process.returncode == 0, process.stdout, process.stderr)


def ts(
    rsk: _Path | None = None,
    *,
    output: _Path | None = None,
    arrow: int | None = None,
    accept_proposed: bool = False,
    keep_full: bool = True,
    reactant: _Path | None = None,
    product: _Path | None = None,
    form: Sequence[tuple[int, int]] = (),
    break_: Sequence[tuple[int, int]] = (),
    out_dir: _Path | None = None,
    charge: int | None = None,
    uhf: int | None = None,
    method: str | None = None,
    solvent: str | None = None,
    solvent_model: Literal["alpb", "gbsa"] = "alpb",
    executable: _Path = "reshiki",
) -> PathResult:
    """Search one drawing arrow or mapped XYZ endpoints for a transition state.

    For a drawing, name a new output. The report is the saved drawing JSON.
    For XYZ, name an out_dir and supply two endpoints or one endpoint plus
    one-based bond pairs. The report is the directory's report.json.
    """
    args = ["ts"]
    if method is not None:
        args.extend(["--method", method])
    if rsk is not None:
        if output is None:
            raise ReShikiError("A drawing search requires output", "invalid_arguments")
        if (
            any(v is not None for v in (reactant, product, out_dir, charge, uhf))
            or form
            or break_
            or solvent_model != "alpb"
        ):
            raise ReShikiError("XYZ options cannot be used with rsk", "invalid_arguments")
        args.extend(["--rsk", os.fspath(rsk), "-o", os.fspath(output)])
        if arrow is not None:
            args.extend(["--arrow", str(arrow)])
        if accept_proposed:
            args.append("--accept-proposed")
        if keep_full:
            args.append("--keep-full")
        if solvent is not None:
            args.extend(["--solvent", solvent])
        return _run(executable, args, report=Path(output))

    if output is not None or arrow is not None or accept_proposed or not keep_full:
        raise ReShikiError("Drawing options require rsk", "invalid_arguments")
    if out_dir is None:
        raise ReShikiError("An XYZ search requires out_dir", "invalid_arguments")
    if solvent_model not in ("alpb", "gbsa") or (solvent_model == "gbsa" and solvent is None):
        raise ReShikiError("Use alpb or gbsa with a solvent", "invalid_arguments")
    for flag, endpoint in (("--reactant", reactant), ("--product", product)):
        if endpoint is not None:
            args.extend([flag, os.fspath(endpoint)])
    for flag, pairs in (("--form", form), ("--break", break_)):
        for a, b in pairs:
            args.extend([flag, f"{a}-{b}"])
    if charge is not None:
        args.extend(["--charge", str(charge)])
    if uhf is not None:
        args.extend(["--uhf", str(uhf)])
    if solvent is not None:
        args.extend([f"--{solvent_model}", solvent])
    args.extend(["--out-dir", os.fspath(out_dir)])
    return _run(executable, args, report=Path(out_dir) / "report.json")


def path_orbitals(
    from_path: _Path,
    *,
    result: int | None = None,
    place_arrows: _Path | None = None,
    svg: _Path | None = None,
    png: _Path | None = None,
    diagram: Literal["energy", "symmetry", "wh"] | None = None,
    light: bool = False,
    coefficients: bool = False,
    executable: _Path = "reshiki",
) -> PathResult:
    """Compute orbital tracks and IBOs from a TS directory or full drawing.

    result is a zero-based calculation index in a drawing. place_arrows names
    a new drawing. The report includes frames, tracks and ibos.
    """
    args = ["path-orbitals", "--from", os.fspath(from_path)]
    if result is not None:
        args.extend(["--result", str(result)])
    for flag, path in (("--place-arrows", place_arrows), ("--svg", svg), ("--png", png)):
        if path is not None:
            args.extend([flag, os.fspath(path)])
    if diagram is not None:
        args.extend(["--diagram", diagram])
    if light:
        args.append("--light")
    if coefficients:
        args.append("--coefficients")
    with TemporaryDirectory() as directory:
        report = Path(directory) / "orbitals.json"
        args.extend(["--json", str(report)])
        return _run(executable, args, report=report, outputs=(place_arrows, svg, png))


def calculate_scheme(
    input: _Path,
    output: _Path,
    *,
    arrows: Sequence[int] = (),
    energies_only: bool = False,
    free_energy: bool = False,
    accept_proposed: bool = False,
    method: str | None = None,
    solvent: str | None = None,
    executable: _Path = "reshiki",
) -> PathResult:
    """Calculate consecutive reaction arrows and save a new drawing with its energy profile."""
    args = ["scheme", os.fspath(input), "-o", os.fspath(output)]
    if arrows:
        args.extend(["--arrows", ",".join(map(str, arrows))])
    if energies_only:
        args.append("--energies-only")
    if free_energy:
        args.append("--free-energy")
    if accept_proposed:
        args.append("--accept-proposed")
    if method is not None:
        args.extend(["--method", method])
    if solvent is not None:
        args.extend(["--solvent", solvent])
    return _run(executable, args, outputs=(output,))
