"""Publishing must reject incomplete/unsigned assets and link each exact filename."""

import hashlib
import io
import json
import re
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from urllib.parse import unquote, urlparse

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from release_downloads import filenames, prepare, release_version


class ReleaseDownloadTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.directory = Path(self.temporary.name)

    def assets(self, version, *, nightly=False):
        for name in filenames(version, nightly=nightly):
            path = self.directory / name
            lite = name.startswith("reshiki-lite-")
            platform = name.split(f"-{version}-")[1].split(".")[0]
            if name.endswith(".zip") or (lite and name.endswith(".tar.gz")):
                system, architecture = platform.split("-")
                metadata = dict(
                    version=version,
                    platform=system,
                    architecture=architecture,
                    signed=system == "macos",
                    notarized=system == "macos",
                )
                if lite:
                    metadata.update(edition="lite", xtb={"included": False})
                self.portable(path, metadata)
            else:
                path.write_bytes(name.encode("ascii"))
            self.checksum(path)

    @staticmethod
    def portable(path, metadata):
        contents = json.dumps(metadata).encode()
        if path.name.endswith(".tar.gz"):
            root = path.name.removesuffix(".tar.gz")
            with tarfile.open(path, "w:gz") as tar:
                for name, data in (("build.json", contents), ("reshiki-lite", b"lite")):
                    member = tarfile.TarInfo(f"{root}/{name}")
                    member.size = len(data)
                    member.mode = 0o755 if name == "reshiki-lite" else 0o644
                    tar.addfile(member, io.BytesIO(data))
        else:
            with zipfile.ZipFile(path, "w") as archive:
                archive.writestr(f"{path.stem}/build.json", contents)
                if path.name.startswith("reshiki-lite-"):
                    executable = (
                        "ReShiki Lite.app/Contents/MacOS/reshiki-lite"
                        if "-macos-" in path.stem
                        else "reshiki-lite.exe"
                    )
                    archive.writestr(f"{path.stem}/{executable}", b"lite")

    @staticmethod
    def checksum(path):
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        Path(str(path) + ".sha256").write_text(f"{digest}  {path.name}\n", encoding="ascii")

    def test_stable_and_nightly_tables_link_every_verified_asset(self):
        # Nightlies have no Intel macOS DMG or ZIP.
        for tag, version, count in (
            ("v0.17.1", "0.17.1", 21),
            ("v0.17.1-nightly.1", "0.17.1-nightly.1", 21),
            ("nightly-0.17.1-nightly.1", "0.17.1-nightly.1", 13),
            (
                "nightly-0.9.1-nightly.20260929.36501221724.1",
                "0.9.1-nightly.20260929.36501221724.1",
                13,
            ),
        ):
            with self.subTest(tag=tag):
                for path in self.directory.iterdir():
                    path.unlink()
                self.assertEqual(release_version(tag), version)
                nightly = tag.startswith("nightly-")
                self.assets(version, nightly=nightly)
                notes = prepare(self.directory, "Ameyanagi/ReShiki", tag)
                links = re.findall(r"\]\((https://github.com/[^)]+/download/[^)]+)\)", notes)
                linked = {unquote(urlparse(url).path.rsplit("/", 1)[-1]) for url in links}
                self.assertEqual(linked, set(filenames(version, nightly=nightly)) | {"SHA256SUMS"})
                self.assertEqual(
                    len((self.directory / "SHA256SUMS").read_text().splitlines()), count
                )
                self.assertEqual(len(filenames(version, nightly=nightly)), count)
                self.assertEqual("macos-x64" in notes, not nightly)
                self.assertEqual("ReShiki Lite" in notes, not nightly)
                self.assertEqual('<a name="reshiki-lite-downloads"></a>' in notes, not nightly)
                lite = {name for name in linked if name.startswith("reshiki-lite-")}
                expected_lite = {
                    f"reshiki-lite-{version}-{platform}-{arch}.{ext}"
                    for platform, ext in (("windows", "zip"), ("macos", "zip"), ("linux", "tar.gz"))
                    for arch in ("x64", "arm64")
                }
                self.assertEqual(lite, set() if nightly else expected_lite)
                if not nightly:
                    section = notes.split("### ReShiki Lite downloads")[1].split("### ")[0]
                    self.assertEqual(section.count("[Lite ZIP]"), 4)
                    self.assertEqual(section.count("[Lite tar.gz]"), 2)
                    self.assertNotIn("Setup EXE", section)
                    self.assertNotIn(".dmg", section)
                    self.assertIn('name="reshiki-lite-downloads"', notes)
                self.assertEqual("not made for Intel Macs" in notes, nightly)
                for suffix in (".deb", ".AppImage"):
                    for arch in ("x64", "arm64"):
                        self.assertIn(f"reshiki-{version}-linux-{arch}{suffix}", linked)
                self.assertIn("Source code with xTB", notes)
                self.assertIn("Windows and Linux downloads are unsigned", notes)
                self.assertIn("/releases/latest", notes)

    def test_source_archive_and_checksum_are_required_and_verified(self):
        for tag in ("v0.9.1", "nightly-0.9.1-nightly.20260929.36501221724.1"):
            version = release_version(tag)
            nightly = tag.startswith("nightly-")
            source = self.directory / f"reshiki-{version}-source.tar.gz"
            for missing in (source, Path(str(source) + ".sha256")):
                with self.subTest(tag=tag, missing=missing.name):
                    for path in self.directory.iterdir():
                        path.unlink()
                    self.assets(version, nightly=nightly)
                    missing.unlink()
                    with self.assertRaisesRegex(ValueError, "missing=.*source\\.tar\\.gz"):
                        prepare(self.directory, "Ameyanagi/ReShiki", tag)
            self.assets(version, nightly=nightly)
            source.write_bytes(b"damaged source archive")
            with self.assertRaisesRegex(ValueError, "checksum mismatch: .*source\\.tar\\.gz"):
                prepare(self.directory, "Ameyanagi/ReShiki", tag)

    def test_a_nightly_with_an_intel_mac_package_cannot_publish(self):
        version = "0.9.1-nightly.20260929.36501221724.1"
        self.assets(version, nightly=True)
        (self.directory / f"reshiki-{version}-macos-x64.zip").touch()
        with self.assertRaisesRegex(ValueError, "unexpected="):
            prepare(self.directory, "Ameyanagi/ReShiki", f"nightly-{version}")

    def test_missing_installer_or_unexpected_old_asset_cannot_publish(self):
        self.assets("0.9.1")
        missing = self.directory / "reshiki-0.9.1-windows-arm64-setup.exe"
        missing.unlink()
        with self.assertRaisesRegex(ValueError, "missing="):
            prepare(self.directory, "Ameyanagi/ReShiki", "v0.9.1")
        self.assets("0.9.1")
        (self.directory / "reshiki-0.9.0-linux-x64.tar.gz").touch()
        with self.assertRaisesRegex(ValueError, "unexpected="):
            prepare(self.directory, "Ameyanagi/ReShiki", "v0.9.1")

    def test_checksum_and_signed_mac_metadata_are_required(self):
        self.assets("0.9.1")
        damaged = self.directory / "reshiki-0.9.1-windows-x64.zip"
        damaged.write_bytes(b"damaged")
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            prepare(self.directory, "Ameyanagi/ReShiki", "v0.9.1")
        self.assets("0.9.1")
        unsigned = self.directory / "reshiki-0.9.1-macos-arm64.zip"
        with zipfile.ZipFile(unsigned, "w") as archive:
            archive.writestr(
                f"{unsigned.stem}/build.json",
                json.dumps(
                    {
                        "version": "0.9.1",
                        "platform": "macos",
                        "architecture": "arm64",
                        "signed": False,
                    }
                ),
            )
        self.checksum(unsigned)
        with self.assertRaisesRegex(ValueError, "not the signed, notarized release"):
            prepare(self.directory, "Ameyanagi/ReShiki", "v0.9.1")

    def test_unsafe_tags_and_repositories_are_rejected(self):
        for tag in ("../v0.9.1", "v0.9.1/evil", "nightly-0.9", "v0.9.1\n"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                release_version(tag)
        with self.assertRaises(ValueError):
            prepare(self.directory, "owner/repo/../../other", "v0.9.1")

    def test_a_nightly_must_not_publish_lite_and_a_stable_release_requires_it(self):
        version = "0.19.0"
        path = self.directory / f"reshiki-lite-{version}-linux-arm64.tar.gz"
        self.assets(version, nightly=True)
        path.touch()
        with self.assertRaisesRegex(ValueError, "unexpected=.*reshiki-lite-"):
            prepare(self.directory, "Ameyanagi/ReShiki", f"nightly-{version}")
        self.assets(version)
        path.unlink()
        with self.assertRaisesRegex(ValueError, "missing=.*reshiki-lite-"):
            prepare(self.directory, "Ameyanagi/ReShiki", f"v{version}")

    def test_lite_packages_require_edition_architecture_and_signatures(self):
        version = "0.19.0"
        for system, updates, reason in [
            ("macos", {"signed": False}, "signed, notarized"),
            ("macos", {"notarized": False}, "signed, notarized"),
            ("windows", {"signed": True}, "signing status"),
            ("linux", {"edition": "full"}, "standalone ReShiki Lite"),
            ("linux", {"xtb": {"included": True}}, "standalone ReShiki Lite"),
            ("windows", {"architecture": "x64"}, "Metadata does not match"),
        ]:
            with self.subTest(system=system, updates=updates):
                self.assets(version)
                ext = "tar.gz" if system == "linux" else "zip"
                path = self.directory / f"reshiki-lite-{version}-{system}-arm64.{ext}"
                metadata = dict(
                    version=version,
                    platform=system,
                    architecture="arm64",
                    signed=system == "macos",
                    notarized=system == "macos",
                    edition="lite",
                    xtb={"included": False},
                )
                self.portable(path, {**metadata, **updates})
                self.checksum(path)
                with self.assertRaisesRegex(ValueError, reason):
                    prepare(self.directory, "Ameyanagi/ReShiki", f"v{version}")

    def test_a_full_executable_cannot_substitute_for_lite(self):
        self.assets("0.19.0")
        path = self.directory / "reshiki-lite-0.19.0-windows-arm64.zip"
        with zipfile.ZipFile(path) as source:
            manifest = source.read(f"{path.stem}/build.json")
        with zipfile.ZipFile(path, "w") as archive:
            archive.writestr(f"{path.stem}/build.json", manifest)
            archive.writestr(f"{path.stem}/reshiki.exe", b"Full")
        self.checksum(path)
        with self.assertRaisesRegex(ValueError, "Missing Lite executable"):
            prepare(self.directory, "Ameyanagi/ReShiki", "v0.19.0")

    def signed_windows_assets(self, policy="release-signing", *, tampered=False, lite=False):
        binary_name = "reshiki-lite" if lite else "reshiki"
        certificate = "ab" * 32
        for architecture in ("x64", "arm64"):
            name = f"{binary_name}-0.9.1-windows-{architecture}"
            path = self.directory / f"{name}.zip"
            binary = b"signed Windows fixture"
            metadata = {
                "version": "0.9.1",
                "platform": "windows",
                "architecture": architecture,
                "signed": True,
                "notarized": False,
                "signing": {
                    "provider": "SignPath",
                    "policy": policy,
                    "certificate_sha256": certificate,
                    "publicly_trusted": policy == "release-signing",
                    "application": {
                        "certificate_sha256": certificate,
                        "file_sha256": hashlib.sha256(binary).hexdigest(),
                        "timestamp_subject": "Timestamp authority fixture",
                    },
                },
            }
            if lite:
                metadata.update(edition="lite", xtb={"included": False})
            with zipfile.ZipFile(path, "w") as archive:
                archive.writestr(f"{name}/build.json", json.dumps(metadata))
                archive.writestr(f"{name}/{binary_name}.exe", b"tampered" if tampered else binary)
            self.checksum(path)

    def test_enabled_windows_signing_requires_production_evidence(self):
        self.assets("0.9.1")
        with self.assertRaisesRegex(ValueError, "signing status"):
            prepare(self.directory, "Ameyanagi/ReShiki", "v0.9.1", "required")
        self.signed_windows_assets()
        with self.assertRaisesRegex(ValueError, "signing status.*reshiki-lite"):
            prepare(self.directory, "Ameyanagi/ReShiki", "v0.9.1", "required")
        self.signed_windows_assets(lite=True)
        notes = prepare(self.directory, "Ameyanagi/ReShiki", "v0.9.1", "required")
        self.assertIn("signed with SignPath Foundation", notes)
        self.signed_windows_assets(lite=True, tampered=True)
        with self.assertRaisesRegex(ValueError, "signature evidence.*reshiki-lite"):
            prepare(self.directory, "Ameyanagi/ReShiki", "v0.9.1", "required")
        self.signed_windows_assets(lite=True)
        self.signed_windows_assets(tampered=True)
        with self.assertRaisesRegex(ValueError, "signature evidence"):
            prepare(self.directory, "Ameyanagi/ReShiki", "v0.9.1", "required")

    def test_test_signatures_cannot_publish_in_either_mode(self):
        self.assets("0.9.1")
        self.signed_windows_assets("test-signing")
        for mode in ("required", "unsigned"):
            with self.subTest(mode=mode), self.assertRaises(ValueError):
                prepare(self.directory, "Ameyanagi/ReShiki", "v0.9.1", mode)


if __name__ == "__main__":
    unittest.main()
