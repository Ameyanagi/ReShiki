"""Build and verify a portable ReShiki Lite archive for this computer."""

import argparse
import json
import re
import shutil
import subprocess
import tarfile
import tempfile
from pathlib import Path

import build_release as release
from build_inchi_helper import INCHI_VERSION

COMMAND = ("-p", "reshiki-lite", "--bin", "reshiki-lite", "--locked", "--no-default-features")
COMMAND += ("--features", "desktop-lite", "--message-format=json-render-diagnostics")
# Only Full uses these packages: its GPU renderer, MCP server and xTB engine.
FULL_ONLY = re.compile(r"reshiki|reshiki-mcp|rmcp|iced_wgpu|cryoglyph|naga|wgpu(-.+)?|axtb(-.+)?")
ENGINE_FEATURES = {"reshiki-xtb-worker": {"engine", "mlip"}, "reshiki-mlip": {"engine"}}
PACKED_DATA = {
    "nazuchem-n2s": "compressed-tables",
    "nazuchem-s2n": "compressed-tables",
    "reshiki-model": "compressed-assets",
}


def package_name(package_id: str) -> str:
    """Cargo leaves the name out of an ID whose source already ends with it."""
    source, _, fragment = package_id.partition("#")
    name, separator, _ = fragment.rpartition("@")
    return name if separator else source.partition("?")[0].rpartition("/")[2]


def lite_build(messages: str) -> tuple[str | None, set[str]]:
    """Return the executable (None after a check) and the IDs of all compiled packages."""
    packages = set()
    lite = None
    for message in map(json.loads, messages.splitlines()):
        if message["reason"] != "compiler-artifact":
            continue
        name = package_name(message["package_id"])
        features = set(message["features"])
        if FULL_ONLY.fullmatch(name) or features & ENGINE_FEATURES.get(name, set()):
            raise ValueError(f"ReShiki Lite cannot include {name} (features: {sorted(features)})")
        if name in PACKED_DATA and PACKED_DATA[name] not in features:
            raise ValueError(f"ReShiki Lite requires {name}/{PACKED_DATA[name]}")
        packages.add(message["package_id"])
        if name == message["target"]["name"] == "reshiki-lite" and "desktop-lite" in features:
            lite = message
    if lite is None:
        raise ValueError("Cargo did not produce the ReShiki Lite executable")
    return lite["executable"], packages


def cargo(*command):
    result = release.run(["cargo", *command], cwd=release.ROOT, stdout=subprocess.PIPE, text=True)
    return lite_build(result.stdout)


def lite_archive(folder: Path, output_dir: Path, archive_format: str) -> Path:
    output_dir.mkdir(parents=True, exist_ok=True)
    if archive_format == "dmg":
        from installers import create_disk_image

        output = output_dir / f"{folder.name}.dmg"
        applications = folder / "Applications"
        applications.symlink_to("/Applications")
        try:
            create_disk_image(folder, output, volume_name="ReShiki Lite")
        finally:
            applications.unlink()
        release.run(["hdiutil", "verify", "-quiet", output])
        return output
    if archive_format == "tar.xz":
        output = output_dir / f"{folder.name}.tar.xz"
        with tarfile.open(output, "w:xz", preset=6) as stream:
            stream.add(folder, arcname=folder.name)
        return output
    return release.archive(folder, output_dir / folder.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=release.ROOT / "dist")
    parser.add_argument(
        "--format",
        action="append",
        choices=("portable", "tar.xz", "dmg"),
        help="Choose an archive format (default: portable). Repeat to package a build several ways.",
    )
    parser.add_argument(
        "--check", action="store_true", help="Lint the isolated package without building an archive"
    )
    args = parser.parse_args()
    if args.check:
        # Lint the compressed model paths in the same Cargo invocation. Clippy
        # otherwise checks only the Lite target, leaving its dependencies out.
        _, packages = cargo(
            "clippy", *COMMAND, "-p", "reshiki-model", "--lib", "--", "-D", "warnings"
        )
        print(f"ReShiki Lite passed with {len(packages)} packages and no Full-only components.")
        return
    target = release.host_target()
    system, arch = release.release_platform(target)
    formats = dict.fromkeys(args.format or ["portable"])
    if "dmg" in formats and system != "macos":
        parser.error("--format dmg requires macOS")
    executable, packages = cargo(
        "build", *COMMAND, "--profile", "lite", *release.packaging_jobs(target)
    )
    if executable is None:
        raise ValueError("Cargo did not link the ReShiki Lite executable")
    source = Path(executable)
    release.verify_binary(source, system, arch)
    name = f"reshiki-lite-{release.version()}-{system}-{arch}"
    with tempfile.TemporaryDirectory(prefix="ReShiki Lite ") as staging:
        folder = Path(staging) / name
        folder.mkdir()
        if system == "macos":
            app = folder / "ReShiki Lite.app"
            resources = release.bundle_metadata(app, lite=True)
            binary = app / "Contents/MacOS/reshiki-lite"
            binary.parent.mkdir()
        else:
            resources = folder
            binary = folder / ("reshiki-lite.exe" if system == "windows" else "reshiki-lite")
        shutil.copy2(source, binary)
        release.notices(resources / "Licenses", packages=packages)
        if system == "macos":
            release.run(["codesign", "--force", "--sign", "-", app])
            release.run(["codesign", "--verify", "--strict", app])
        version = release.run([binary, "--version"], capture_output=True, text=True).stdout
        if version.splitlines()[:1] != [f"reshiki-lite {release.version()}"]:
            raise ValueError("Expected the Lite edition and the current package version")
        release.verify_xtb_worker(binary, {"xtb": {"included": False}})
        release.verify_inchi_worker(binary, INCHI_VERSION)
        print(f"ReShiki Lite executable {binary.stat().st_size:,} bytes")
        for archive_format in formats:
            output = lite_archive(folder, args.output, archive_format)
            release.checksum(output)
            print(f"{output} ({output.stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()
