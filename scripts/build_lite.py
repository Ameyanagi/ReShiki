"""Build and verify a portable ReShiki Lite archive for this computer."""

import argparse
import json
import os
import re
import shutil
import subprocess
import tarfile
import tempfile
from pathlib import Path

import build_release as release
from build_inchi_helper import INCHI_VERSION, dependency

COMMAND = ("-p", "reshiki-lite", "--bin", "reshiki-lite", "--locked", "--no-default-features")
COMMAND += ("--features", "desktop-lite", "--message-format=json-render-diagnostics")
# Only Full uses these packages: its GPU renderer, MCP server and xTB engine.
FULL_ONLY = re.compile(r"reshiki|reshiki-mcp|rmcp|iced_wgpu|cryoglyph|naga|wgpu(-.+)?|axtb(-.+)?")
ENGINE_FEATURES = {
    "reshiki-xtb-worker": {"engine", "mlip"},
    "reshiki-mlip": {"engine"},
    "reshiki-pet": {"engine"},
}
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
    parser.add_argument("--target", choices=sorted(release.RELEASE_TARGETS))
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
    target_args = ("--target", args.target) if args.target else ()
    if args.check:
        # Lint the compressed model paths in the same Cargo invocation. Clippy
        # otherwise checks only the Lite target, leaving its dependencies out.
        _, packages = cargo(
            "clippy", *COMMAND, *target_args, "-p", "reshiki-model", "--lib", "--", "-D", "warnings"
        )
        print(f"ReShiki Lite passed with {len(packages)} packages and no Full-only components.")
        return
    tag = os.environ.get("RELEASE_TAG")
    if tag:
        release.check_tag(tag)
    target = args.target or release.host_target()
    system, arch = release.native_release_platform(target)
    formats = dict.fromkeys(args.format or ["portable"])
    if "dmg" in formats and system != "macos":
        parser.error("--format dmg requires macOS")
    executable, packages = cargo(
        "build", *COMMAND, "--profile", "lite", *target_args, *release.packaging_jobs(target)
    )
    if executable is None:
        raise ValueError("Cargo did not link the ReShiki Lite executable")
    source = Path(executable)
    release.verify_binary(source, system, arch)
    if args.target:
        # Release runners provide dumpbin, otool or readelf. A local developer
        # build without --target can still run outside a Visual Studio shell.
        release.verify_geometry_dependencies(source)
    package_version = release.version()
    name = f"reshiki-lite-{package_version}-{system}-{arch}"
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
        metadata = dict(
            edition="lite",
            version=package_version,
            release_tag=tag,
            platform=system,
            architecture=arch,
            rust_target=target,
            inchi=dict(
                version=INCHI_VERSION, dependency=dependency(release.ROOT), runtime="self-process"
            ),
            xtb=dict(included=False),
            signed=False,
            notarized=False,
            commit=os.environ.get("GITHUB_SHA", "local"),
        )
        (folder / "build.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")
        if system == "macos":
            instructions = "Copy ReShiki Lite.app to Applications and open it."
        elif system == "windows":
            instructions = "Keep the extracted folder together and open reshiki-lite.exe."
            if arch == "arm64":
                instructions += "\nWindows 11 on ARM is required. The application is native ARM64."
        else:
            instructions = "Keep the extracted folder together and run ./reshiki-lite."
        (folder / "README.txt").write_text(
            f"ReShiki Lite — 2D molecular drawing\n\n{instructions}\n"
            "Documentation: https://reshiki.com/\n"
            "This build has no publisher signature.\n",
            encoding="utf-8",
        )
        if system == "macos":
            release.run(["codesign", "--force", "--sign", "-", app])
            release.run(["codesign", "--verify", "--strict", app])
        if "portable" not in formats:
            release.verify_lite_binary(binary, metadata)
        print(f"ReShiki Lite executable {binary.stat().st_size:,} bytes")
        for archive_format in formats:
            output = lite_archive(folder, args.output, archive_format)
            if archive_format == "portable":
                release.verify_archive(output, lite=True)
            release.checksum(output)
            print(f"{output} ({output.stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()
