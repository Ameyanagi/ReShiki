"""Verify the complete release asset set and produce its download table and checksums."""

import argparse
import hashlib
import json
import re
import tarfile
import zipfile
from pathlib import Path
from urllib.parse import quote

# Both publishing workflows use this package list. Nightlies omit Lite and Intel macOS.
PLATFORMS = (
    ("macOS", "Apple Silicon (ARM64)", "macos-arm64", (".dmg",), ".zip"),
    ("macOS", "Intel (x64)", "macos-x64", (".dmg",), ".zip"),
    ("Windows", "Intel / AMD (x64)", "windows-x64", ("-setup.exe",), ".zip"),
    ("Windows", "ARM64", "windows-arm64", ("-setup.exe",), ".zip"),
    ("Linux", "Intel / AMD (x64)", "linux-x64", (".deb", ".AppImage"), ".tar.gz"),
    ("Linux", "ARM64", "linux-arm64", (".deb", ".AppImage"), ".tar.gz"),
)
INSTALLER_LABELS = {
    ".dmg": "DMG",
    "-setup.exe": "Setup EXE",
    ".deb": ".deb",
    ".AppImage": "AppImage",
}
VERSION = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-[0-9A-Za-z]+(?:[.-][0-9A-Za-z]+)*)?"


def release_version(tag: str) -> str:
    if tag.startswith("nightly-"):
        version = tag.removeprefix("nightly-")
    elif tag.startswith("v"):
        version = tag.removeprefix("v")
    else:
        raise ValueError("Expected a vVERSION or nightly-VERSION release tag")
    if not re.fullmatch(VERSION, version):
        raise ValueError("Invalid release version")
    return version


def platforms(*, nightly: bool = False) -> list[tuple]:
    return [row for row in PLATFORMS if not (nightly and row[2] == "macos-x64")]


def filenames(version: str, *, nightly: bool = False) -> list[str]:
    files = [
        f"reshiki-{version}-{platform}{suffix}"
        for _, _, platform, installers, portable in platforms(nightly=nightly)
        for suffix in (*installers, portable)
    ]
    if not nightly:
        files.extend(
            f"reshiki-lite-{version}-{platform}{portable}"
            for _, _, platform, _, portable in PLATFORMS
        )
    return [*files, f"reshiki-{version}-source.tar.gz"]


def verify_assets(
    directory: Path, version: str, windows_signing: str = "unsigned", *, nightly: bool = False
) -> list[str]:
    if windows_signing not in {"required", "unsigned"}:
        raise ValueError("Expected required or unsigned Windows signing mode")
    expected = filenames(version, nightly=nightly)
    found = {path.name for path in directory.glob("reshiki-*")}
    required = set(expected) | {name + ".sha256" for name in expected}
    if found != required:
        raise ValueError(
            f"Release asset set mismatch: missing={sorted(required - found)}, "
            f"unexpected={sorted(found - required)}"
        )
    checksums = []
    for name in expected:
        path = directory / name
        if not path.is_file() or path.is_symlink():
            raise ValueError(f"Release asset is not a regular file: {name}")
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        checksum = f"{digest}  {name}"
        if Path(str(path) + ".sha256").read_text(encoding="ascii").strip() != checksum:
            raise ValueError(f"Release checksum mismatch: {name}")
        checksums.append(checksum)
    editions = ("reshiki",) if nightly else ("reshiki", "reshiki-lite")
    for _, _, platform, _, portable in platforms(nightly=nightly):
        for binary in editions:
            path = directory / f"{binary}-{version}-{platform}{portable}"
            verify_portable(path, version, platform, binary, windows_signing)
    return checksums


def verify_portable(
    path: Path, version: str, platform: str, binary: str, windows_signing: str
) -> None:
    """Check publication metadata against the intended download, including its edition."""
    system, arch = platform.split("-")
    lite = binary == "reshiki-lite"
    name = f"{binary}-{version}-{platform}"
    if system == "linux":
        if not lite:
            return  # Full Linux packages already passed the build job's extraction checks.
        with tarfile.open(path, "r:gz") as tar:
            manifest = tar.extractfile(f"{name}/build.json")
            executable = tar.getmember(f"{name}/{binary}")
            if manifest is None or not executable.isfile() or not executable.mode & 0o111:
                raise ValueError(f"Missing Lite metadata or executable: {name}")
            metadata = json.load(manifest)
    else:
        with zipfile.ZipFile(path) as archive:
            metadata = json.loads(archive.read(f"{name}/build.json"))
            if lite:
                program = (
                    f"{name}/ReShiki Lite.app/Contents/MacOS/{binary}"
                    if system == "macos"
                    else f"{name}/{binary}.exe"
                )
                if program not in archive.namelist():
                    raise ValueError(f"Missing Lite executable: {name}")
            if system == "windows":
                verify_windows_archive(archive, metadata, name, binary, windows_signing)
    if lite and (
        metadata.get("edition") != "lite" or metadata.get("xtb", {}).get("included") is not False
    ):
        raise ValueError(f"Expected standalone ReShiki Lite: {name}")
    if not lite and metadata.get("edition", "full") != "full":
        raise ValueError(f"Expected Full ReShiki: {name}")
    if (
        metadata.get("version") != version
        or metadata.get("platform") != system
        or metadata.get("architecture") != arch
    ):
        raise ValueError(f"Metadata does not match package: {name}")
    if system == "macos" and (
        metadata.get("signed") is not True or metadata.get("notarized") is not True
    ):
        raise ValueError(f"macOS archive is not the signed, notarized release: {name}")


def verify_windows_archive(
    archive: zipfile.ZipFile, metadata: dict, name: str, binary: str, windows_signing: str
) -> None:
    signed = windows_signing == "required"
    if metadata.get("signed") is not signed or metadata.get("notarized") is not False:
        raise ValueError(f"Windows archive signing status does not match publication: {name}")
    signing = metadata.get("signing", {})
    if signed:
        evidence = signing.get("application", {})
        certificate = signing.get("certificate_sha256", "")
        digest = hashlib.sha256(archive.read(f"{name}/{binary}.exe")).hexdigest()
        if (
            signing.get("provider") != "SignPath"
            or signing.get("policy") != "release-signing"
            or signing.get("publicly_trusted") is not True
            or not re.fullmatch(r"[0-9a-f]{64}", certificate)
            or evidence.get("certificate_sha256") != certificate
            or evidence.get("file_sha256") != digest
            or not evidence.get("timestamp_subject")
        ):
            raise ValueError(f"Windows archive lacks verified release signature evidence: {name}")
    elif signing:
        raise ValueError(f"Test or signed Windows artifacts cannot publish as unsigned: {name}")


def prepare(directory: Path, repository: str, tag: str, windows_signing: str = "unsigned") -> str:
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repository):
        raise ValueError("Expected an owner/repository name")
    version = release_version(tag)
    # Publishing workflows select their platform matrix from the tag prefix;
    # prerelease identifiers remain part of every package filename.
    nightly = tag.startswith("nightly-")
    checksums = verify_assets(directory, version, windows_signing, nightly=nightly)
    base = f"https://github.com/{repository}/releases/download/{quote(tag, safe='')}"

    def link(name: str, label: str) -> str:
        return f"[{label}]({base}/{quote(name, safe='')})"

    lines = ["## Downloads", ""]
    if not nightly:
        lines.extend(["### Full ReShiki", ""])
    lines.extend(
        [
            "| Operating system | Architecture | Installer | Portable archive |",
            "| --- | --- | --- | --- |",
        ]
    )
    for system, architecture, platform, installers, portable in platforms(nightly=nightly):
        stem = f"reshiki-{version}-{platform}"
        installation = " · ".join(
            link(stem + installer, INSTALLER_LABELS[installer]) for installer in installers
        )
        archive = link(stem + portable, "ZIP" if portable == ".zip" else "tar.gz")
        lines.append(f"| {system} | {architecture} | {installation} | {archive} |")
    lines.extend(
        [
            "",
            link(f"reshiki-{version}-source.tar.gz", "Source code with xTB (tar.gz)"),
        ]
    )
    if nightly:
        lines.extend(
            [
                "",
                "Nightly builds are not made for Intel Macs. On an Intel Mac, use the "
                f"[latest stable release](https://github.com/{repository}/releases/latest).",
            ]
        )
    else:
        lines.extend(
            [
                "",
                '<a name="reshiki-lite-downloads"></a>',
                "",
                "### ReShiki Lite downloads",
                "",
                "For 2D drawing, download **ReShiki Lite** on its own. "
                "Extract the archive and open ReShiki Lite. You don’t need to install Full. "
                "For calculations and 3D editing, choose Full ReShiki above.",
                "",
                "| Operating system | Architecture | Portable archive |",
                "| --- | --- | --- |",
            ]
        )
        for system, architecture, platform, _, portable in PLATFORMS:
            name = f"reshiki-lite-{version}-{platform}{portable}"
            label = "Lite ZIP" if portable == ".zip" else "Lite tar.gz"
            lines.append(f"| {system} | {architecture} | {link(name, label)} |")
        lines.extend(["", "### Package verification"])
    lines.extend(
        [
            "",
            (
                "macOS downloads are signed and notarized. Windows applications and setup programs "
                "are signed with SignPath Foundation. Linux downloads are unsigned."
                if windows_signing == "required"
                else "macOS downloads are signed and notarized. Windows and Linux downloads are unsigned."
            ),
            "Installers replace an existing ReShiki installation. To retain another version, extract a portable archive into a separate folder and keep its contents together.",
            "",
            f"Verify downloads with {link('SHA256SUMS', 'SHA256SUMS')}. "
            "[Latest stable release](https://github.com/" + repository + "/releases/latest).",
            "",
        ]
    )
    (directory / "SHA256SUMS").write_text(
        "\n".join(checksums) + "\n", encoding="ascii", newline="\n"
    )
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, required=True)
    parser.add_argument("--repository", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--notes", type=Path, required=True)
    parser.add_argument("--append", action="store_true")
    parser.add_argument("--windows-signing", choices=("required", "unsigned"), default="unsigned")
    args = parser.parse_args()
    table = prepare(args.directory, args.repository, args.tag, args.windows_signing)
    prefix = args.notes.read_text(encoding="utf-8").rstrip() + "\n\n" if args.append else ""
    args.notes.write_text(prefix + table, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
