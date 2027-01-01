"""Nightly packages and browser previews must identify their source without changing dependency locks."""

import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from prepare_nightly import stamp


class NightlyVersionTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        source = Path(__file__).resolve().parents[1]
        for name in ("Cargo.toml", "Cargo.lock"):
            (self.root / name).write_bytes((source / name).read_bytes())

    def read(self, name):
        return tomllib.loads((self.root / name).read_text())

    def test_compiled_and_packaged_versions_match_without_dependency_changes(self):
        source = Path(__file__).resolve().parents[1]
        lite = Path("crates/lite/Cargo.toml")
        (self.root / lite).parent.mkdir(parents=True)
        (self.root / lite).write_bytes((source / lite).read_bytes())
        workspace = self.read("Cargo.toml")["workspace"]
        original_lite = self.read(lite)
        original_lock = self.read("Cargo.lock")
        package = self.read("Cargo.toml")["package"]
        version = stamp(self.root, identifier="20260928.12345.2")
        self.assertTrue(version.endswith("-nightly.20260928.12345.2"))
        self.assertEqual(self.read("Cargo.toml")["package"]["version"], version)
        original_lite["package"]["version"] = version
        self.assertEqual(original_lite, self.read(lite))
        self.assertEqual(workspace, self.read("Cargo.toml")["workspace"])
        for entry in original_lock["package"]:
            if entry["name"] in {package["name"], "reshiki-lite"}:
                entry["version"] = version
        self.assertEqual(original_lock, self.read("Cargo.lock"))
        # All build jobs stamp exactly the version selected by the validation job.
        self.assertEqual(stamp(self.root, version=version), version)

    def test_web_preview_uses_the_next_patch_and_reuses_its_run_id(self):
        package = 'name = "reshiki"\nversion = "0.18.0"\n'
        (self.root / "Cargo.toml").write_text("[package]\n" + package)
        (self.root / "Cargo.lock").write_text(
            "[[package]]\n" + package + '[[package]]\nname = "other"\nversion = "0.18.0"\n'
        )
        expected = "0.18.1-0.web.51217015648"
        self.assertEqual(stamp(self.root, web_run="51217015648"), expected)
        self.assertEqual(self.read("Cargo.toml")["package"]["version"], expected)
        locked = self.read("Cargo.lock")["package"]
        self.assertEqual([entry["version"] for entry in locked], [expected, "0.18.0"])
        self.assertEqual(stamp(self.root, web_run="51217015648"), expected)
        self.assertEqual(stamp(self.root, web_run="51217015649"), "0.18.1-0.web.51217015649")

    def test_web_preview_keeps_the_release_candidate_number(self):
        package = 'name = "reshiki"\nversion = "0.18.1-rc.1"\n'
        (self.root / "Cargo.toml").write_text("[package]\n" + package)
        (self.root / "Cargo.lock").write_text("[[package]]\n" + package)
        self.assertEqual(stamp(self.root, web_run="123"), "0.18.1-rc.1.web.123")
        self.assertEqual(stamp(self.root, web_run="124"), "0.18.1-rc.1.web.124")

    def test_web_preview_cannot_supply_a_stable_version_or_mix_with_nightly(self):
        for run in ("", "0", "01", "0.18.1", "123.2", "123\n"):
            with self.subTest(run=run), self.assertRaises(ValueError):
                stamp(self.root, web_run=run)
        with self.assertRaises(ValueError):
            stamp(self.root, identifier="20260928.12345.2", web_run="12345")

    def test_mismatched_lockfile_changes_neither_file(self):
        lock = self.root / "Cargo.lock"
        lock.write_text(lock.read_text().replace('name = "reshiki"', 'name = "unrelated"'))
        before = [(self.root / name).read_bytes() for name in ("Cargo.toml", "Cargo.lock")]
        with self.assertRaises(ValueError):
            stamp(self.root, identifier="20260928.12345.1")
        self.assertEqual(
            before, [(self.root / name).read_bytes() for name in ("Cargo.toml", "Cargo.lock")]
        )

    def test_rejects_stable_or_other_release_versions_and_unsafe_identifiers(self):
        for version in ("0.9.1", "999.0.0-nightly.20260928.1.1", "$(touch bad)"):
            with self.subTest(version=version), self.assertRaises(ValueError):
                stamp(self.root, version=version)
        for identifier in ("20260928.01.1", "20260928.1.0", "20260928/1/1", "20260928.1.1\n"):
            with self.subTest(identifier=identifier), self.assertRaises(ValueError):
                stamp(self.root, identifier=identifier)


if __name__ == "__main__":
    unittest.main()
