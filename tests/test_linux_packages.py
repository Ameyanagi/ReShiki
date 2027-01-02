"""Linux packages install the verified application and stay out of the updater's way."""

import configparser
import hashlib
import io
import json
import platform
import shutil
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ElementTree
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import linux_packages
from linux_packages import control, debian_package, debian_version, glibc_version, stage

ROOT = Path(__file__).resolve().parents[1]
METADATA = dict(
    version="1.2.3",
    release_tag="v1.2.3",
    platform="linux",
    architecture="arm64",
    xtb=dict(included=True, source_archive="reshiki-1.2.3-source.tar.gz"),
)


def application(root, **updates):
    folder = root / "reshiki-1.2.3-linux-arm64"
    (folder / "Licenses").mkdir(parents=True)
    (folder / "Licenses/THIRD-PARTY-NOTICES.txt").write_text("notices")
    (folder / "build.json").write_text(json.dumps({**METADATA, **updates}))
    (folder / "reshiki").write_bytes(b"application")
    return folder


class LinuxPackageTests(unittest.TestCase):
    def test_nightlies_sort_before_their_release(self):
        self.assertEqual(debian_version("1.2.3"), "1.2.3")
        self.assertEqual(debian_version("1.2.3-nightly.20270102.5.1"), "1.2.3~nightly.20270102.5.1")

    def test_the_newest_glibc_symbol_sets_the_dependency(self):
        table = "GLIBC_2.9 memcpy\n(GLIBC_2.35) hypot\nGLIBC_2.4 x\n"
        with patch("linux_packages.run") as run:
            run.return_value.stdout = table
            self.assertEqual(glibc_version("reshiki"), "2.35")
            run.return_value.stdout = ""
            with self.assertRaisesRegex(ValueError, "glibc"):
                glibc_version("reshiki")
        fields = control(METADATA, glibc="2.35", installed_size=7)
        self.assertIn("\nDepends: libc6 (>= 2.35), ", fields)
        self.assertIn("\nArchitecture: arm64\n", fields)

    def test_staged_files_keep_notices_and_never_look_like_a_portable_folder(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            documents = stage(application(root), root / "package", METADATA)
            self.assertEqual((root / "package/usr/bin/reshiki").read_bytes(), b"application")
            # The updater replaces a folder that has build.json beside the program.
            self.assertFalse((root / "package/usr/bin/build.json").exists())
            self.assertTrue((documents / "Licenses/THIRD-PARTY-NOTICES.txt").is_file())
            readme = (documents / "README.txt").read_text(encoding="utf-8")
            self.assertIn("reshiki-1.2.3-source.tar.gz", readme)
            self.assertIn("LGPL-3.0-or-later", readme)
            self.assertNotIn("extracted folder", readme)

    def test_the_launcher_opens_every_registered_file_type(self):
        launcher = configparser.ConfigParser(interpolation=None)
        launcher.optionxform = str
        launcher.read(ROOT / "packaging/linux/reshiki.desktop", encoding="utf-8")
        entry = launcher["Desktop Entry"]
        self.assertEqual(entry["StartupWMClass"], "reshiki")
        types = ElementTree.parse(ROOT / "packaging/linux/reshiki.xml").getroot()
        space = "{http://www.freedesktop.org/standards/shared-mime-info}"
        self.assertEqual(
            {kind.get("type") for kind in types.iter(f"{space}mime-type")},
            set(filter(None, entry["MimeType"].split(";"))),
        )
        # The same drawings as the Windows setup.
        self.assertEqual(
            {glob.get("pattern") for glob in types.iter(f"{space}glob")},
            {"*.rsk", "*.reshiki", "*.moruno", "*.rsk3d"},
        )

    def test_another_platform_and_a_changed_runtime_are_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            folder = application(Path(temporary), platform="windows")
            with self.assertRaisesRegex(ValueError, "Linux"):
                linux_packages.linux_packages(folder, Path(temporary) / "output")
        with patch("linux_packages.urllib.request.urlopen", return_value=io.BytesIO(b"other")):
            with self.assertRaisesRegex(ValueError, "pinned checksum"):
                linux_packages.appimage_runtime("x64")

    @unittest.skipUnless(
        platform.system() == "Linux" and shutil.which("dpkg-deb"), "needs dpkg-deb"
    )
    def test_the_debian_package_lists_root_owned_files_with_checksums(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package = root / "reshiki.deb"
            with patch("linux_packages.glibc_version", return_value="2.39"):
                debian_package(application(root), package, METADATA)
            listing = subprocess.check_output(["dpkg-deb", "--contents", package], text=True)
            modes = {line.split()[5]: line.split()[:2] for line in listing.splitlines()}
            self.assertEqual(modes["./usr/bin/reshiki"], ["-rwxr-xr-x", "root/root"])
            notices = "./usr/share/doc/reshiki/Licenses/THIRD-PARTY-NOTICES.txt"
            self.assertEqual(modes[notices], ["-rw-r--r--", "root/root"])
            subprocess.check_call(["dpkg-deb", "--control", package, root / "control"])
            digest = hashlib.md5(b"application").hexdigest()
            self.assertIn(f"{digest}  usr/bin/reshiki\n", (root / "control/md5sums").read_text())


if __name__ == "__main__":
    unittest.main()
