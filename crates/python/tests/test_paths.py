"""Reaction paths call the installed CLI, independent of the optional xTB worker."""

import json
import subprocess
from pathlib import Path
from unittest.mock import patch

import pytest
import reshiki


@pytest.fixture
def run():
    with patch("reshiki.paths.subprocess.run") as mock:
        yield mock


def test_drawing_persists_the_full_path_and_keeps_a_partial_result(tmp_path, run):
    target = tmp_path / "with results.rsk"
    app = tmp_path / "ReShiki App"

    def calculate(args, **kwargs):
        assert args == [
            str(app),
            "--cli",
            "ts",
            "--rsk",
            "a & b.rsk",
            "-o",
            str(target),
            "--arrow",
            "42",
            "--accept-proposed",
            "--keep-full",
            "--solvent",
            "water",
        ]
        assert not kwargs.get("shell")
        target.write_text('{"science":{"results":[{}]}}')
        return subprocess.CompletedProcess(args, 1, "Endpoint energies", "No saddle")

    run.side_effect = calculate
    result = reshiki.ts(
        "a & b.rsk", output=target, arrow=42, accept_proposed=True, solvent="water", executable=app
    )
    assert not result.complete
    assert result.report["science"]["results"] == [{}]
    assert result.stdout == "Endpoint energies"
    assert result.stderr == "No saddle"


def test_xyz_bond_edits_read_the_partial_report_and_never_reuse_it(tmp_path, run):
    dest = tmp_path / "calculation"
    report = {"status": "failed", "failure_reason": "did not converge"}

    def calculate(args, **kwargs):
        assert args == [
            "reshiki",
            "--cli",
            "ts",
            "--reactant",
            "start.xyz",
            "--form",
            "1-6",
            "--form",
            "4-5",
            "--break",
            "1-3",
            "--charge",
            "-1",
            "--uhf",
            "0",
            "--gbsa",
            "water",
            "--out-dir",
            str(dest),
        ]
        dest.mkdir()
        (dest / "report.json").write_text(json.dumps(report))
        return subprocess.CompletedProcess(args, 1, "", "SCF warning")

    run.side_effect = calculate
    result = reshiki.ts(
        reactant="start.xyz",
        form=[(1, 6), (4, 5)],
        break_=[(1, 3)],
        charge=-1,
        uhf=0,
        solvent="water",
        solvent_model="gbsa",
        out_dir=dest,
    )
    assert result.report == report
    assert not result.complete
    with pytest.raises(FileExistsError, match="report.json"):
        reshiki.ts(reactant="a.xyz", product="b.xyz", out_dir=dest)
    run.assert_called_once()


def test_mapped_xyz_and_alpb(tmp_path, run):
    def calculate(args, **kwargs):
        assert args == [
            "reshiki",
            "--cli",
            "ts",
            "--method",
            "gxtb",
            "--reactant",
            "a.xyz",
            "--product",
            "b.xyz",
            "--alpb",
            "water",
            "--out-dir",
            str(tmp_path),
        ]
        (tmp_path / "report.json").write_text('{"status":"verified"}')
        return subprocess.CompletedProcess(args, 0, "Verified", "")

    run.side_effect = calculate
    result = reshiki.ts(
        reactant="a.xyz", product="b.xyz", out_dir=tmp_path, method="gxtb", solvent="water"
    )
    assert result.complete
    assert result.report["status"] == "verified"


def test_path_orbitals_keeps_ibos_and_cleans_up_json(tmp_path, run):
    svg, png, drawing = (tmp_path / name for name in ("plot.svg", "plot.png", "arrows.rsk"))
    report = {"ibos": {"tracks": [{"rank": 1}]}, "frames": [], "tracks": []}

    def calculate(args, **kwargs):
        assert args[:-1] == [
            "reshiki",
            "--cli",
            "path-orbitals",
            "--from",
            "full.rsk",
            "--result",
            "0",
            "--place-arrows",
            str(drawing),
            "--svg",
            str(svg),
            "--png",
            str(png),
            "--diagram",
            "wh",
            "--light",
            "--coefficients",
            "--json",
        ]
        Path(args[-1]).write_text(json.dumps(report))
        return subprocess.CompletedProcess(args, 0, "Path orbitals", "")

    run.side_effect = calculate
    result = reshiki.path_orbitals(
        "full.rsk",
        result=0,
        svg=svg,
        png=png,
        diagram="wh",
        place_arrows=drawing,
        light=True,
        coefficients=True,
    )
    assert result.report == report
    assert not Path(run.call_args.args[0][-1]).exists()
    svg.write_text("original")
    with pytest.raises(FileExistsError):
        reshiki.path_orbitals(tmp_path, svg=svg)
    assert svg.read_text() == "original"
    run.assert_called_once()


def test_scheme_keeps_partial_energies_and_cli_warnings(tmp_path, run):
    output = tmp_path / "profile.rsk"
    run.return_value = subprocess.CompletedProcess([], 1, '{"complete":false,"energy":-7}', "Gap")
    result = reshiki.calculate_scheme(
        "scheme.rsk", output, arrows=[10, 11], energies_only=True, free_energy=True, method="gfn2"
    )
    assert run.call_args.args[0] == [
        "reshiki",
        "--cli",
        "scheme",
        "scheme.rsk",
        "-o",
        str(output),
        "--arrows",
        "10,11",
        "--energies-only",
        "--free-energy",
        "--method",
        "gfn2",
    ]
    assert not result.complete
    assert result.report["energy"] == -7
    assert result.stderr == "Gap"


def test_reject_mixed_modes_and_existing_files_before_launch(tmp_path, run):
    existing = tmp_path / "original.rsk"
    existing.touch()
    with pytest.raises(FileExistsError):
        reshiki.calculate_scheme(existing, existing)
    with pytest.raises(FileExistsError):
        reshiki.ts(existing, output=existing)
    with pytest.raises(reshiki.ReShikiError, match="XYZ"):
        reshiki.ts(existing, output=tmp_path / "new.rsk", reactant="a.xyz")
    with pytest.raises(reshiki.ReShikiError, match="out_dir"):
        reshiki.ts(reactant="a.xyz", product="b.xyz")
    with pytest.raises(reshiki.ReShikiError, match="output"):
        reshiki.ts(existing)
    run.assert_not_called()


@pytest.mark.parametrize("code,stdout", [(1, ""), (2, "{}"), (0, "not JSON"), (1, "[]")])
def test_errors_keep_native_diagnostics(tmp_path, run, code, stdout):
    run.return_value = subprocess.CompletedProcess([], code, stdout, "Check the arrow")
    with pytest.raises(reshiki.ReShikiError, match="Check the arrow") as exc:
        reshiki.calculate_scheme("in.rsk", tmp_path / "out.rsk")
    assert exc.value.code == ("invalid_arguments" if code == 2 else "failed")


def test_missing_cli_has_install_hint(run):
    run.side_effect = FileNotFoundError("missing")
    with pytest.raises(reshiki.ReShikiError, match="executable=.*xTB"):
        reshiki.path_orbitals("path")
