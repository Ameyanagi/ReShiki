"""Physical document styles shared by native drawings and editable exchange."""

import json
import math
from pathlib import Path

DEFAULT = json.loads(
    (Path(__file__).resolve().parents[2] / "assets/drawing_style.json").read_text(encoding="utf-8")
)
LEGACY_CROSSING_CLEARANCE = 1.1
LEGACY_DEFAULT = {**DEFAULT, "crossing_clearance_pt": LEGACY_CROSSING_CLEARANCE}
POINTS_PER_WORLD = 14.4 / 42
STEREO_OPTIONS = (
    ("two_wedge_stereocentres", "ReShikiTwoWedgeStereocentres", False),
    ("ring_fusion_hydrogens", "ReShikiRingFusionHydrogens", True),
    ("wavy_unknown_alkenes", "ReShikiWavyUnknownAlkenes", False),
)


def checked(value=None):
    style = {**LEGACY_DEFAULT, **(value or {})}
    for field, _, default in STEREO_OPTIONS:
        if field in style:
            if not isinstance(style[field], bool):
                raise ValueError(f"Invalid drawing style {field}")
            if style[field] == default:
                del style[field]
    for name, minimum, maximum in [
        ("bond_length_pt", 5, 100),
        ("font_size_pt", 4, 144),
        ("line_width_pt", 0.1, 6),
        ("bold_width_pt", 0.1, 12),
        ("margin_width_pt", 0, 12),
        ("hash_spacing_pt", 0.3, 12),
        ("crossing_clearance_pt", 0, 12),
        ("bond_spacing_ratio", 0.05, 0.4),
    ]:
        number = style[name]
        if (
            isinstance(number, bool)
            or not isinstance(number, (float, int))
            or not math.isfinite(number)
            or not minimum <= number <= maximum
        ):
            raise ValueError(f"Invalid drawing style {name}: expected {minimum}–{maximum}")
    for name, limit in [("name", 120), ("font_family", 256)]:
        text = style[name]
        if not isinstance(text, str) or not text.strip() or len(text) > limit:
            raise ValueError(f"Invalid drawing style {name}")
    length = style["bond_length_world"]
    if not isinstance(length, (float, int)) or not math.isfinite(length):
        raise ValueError("Invalid drawing style coordinate units")
    if abs(length - style["bond_length_pt"] / POINTS_PER_WORLD) > 0.001:
        raise ValueError("Drawing style uses incompatible coordinate units")
    if style["bold_width_pt"] < style["line_width_pt"] or style["png_dpi"] != 1200:
        raise ValueError("Invalid drawing style bold width or image resolution")
    return style


def from_cdxml(root):
    fonts = {el.get("id"): el.get("name", "Arial") for el in root.findall("./fonttable/font")}
    style = dict(LEGACY_DEFAULT)
    for field, attribute in [
        ("bond_length_pt", "BondLength"),
        ("font_size_pt", "LabelSize"),
        ("line_width_pt", "LineWidth"),
        ("bold_width_pt", "BoldWidth"),
        ("margin_width_pt", "MarginWidth"),
        ("hash_spacing_pt", "HashSpacing"),
        ("crossing_clearance_pt", "ReShikiCrossingClearance"),
    ]:
        style[field] = float(
            root.get(attribute, "30" if attribute == "BondLength" else str(style[field]))
        )
    style["font_family"] = fonts.get(root.get("LabelFont"), "Arial")
    style["bond_spacing_ratio"] = float(root.get("BondSpacing", "18")) / 100
    style["bond_length_world"] = style["bond_length_pt"] / POINTS_PER_WORLD
    for field, attribute, default in STEREO_OPTIONS:
        value = root.get(attribute)
        if value is not None:
            if value not in ("yes", "true", "no", "false"):
                raise ValueError(f"Invalid drawing style {attribute}")
            value = value in ("yes", "true")
            if value != default:
                style[field] = value
    if style != LEGACY_DEFAULT:
        style["name"] = "Imported style"
    style = checked(style)
    if root.get("ReShikiCrossingClearance") is None:
        del style["crossing_clearance_pt"]
    return style
