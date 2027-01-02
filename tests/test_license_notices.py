"""Consolidated distribution: complete texts, attribution, deduplication and upgrades."""

import hashlib
import json
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from license_notices import (
    KDE_PROTOCOL_CRATES,
    KDE_PROTOCOL_REVIEW,
    PROJECT_FILES,
    THIRD_PARTY_FILE,
    consolidated_notices,
    dependency_metadata,
    write_notices,
)


class LicenseNoticeTests(unittest.TestCase):
    def test_axtb_notice_names_all_engine_packages(self):
        root = Path(__file__).resolve().parents[1]
        notice = " ".join((root / "NOTICE").read_text(encoding="utf-8").split())
        self.assertIn("Desktop builds with the Cargo feature `xtb`", notice)
        self.assertIn("the `reshiki-xtb` Python package", notice)
        self.assertIn(
            "optional browser package `@ameyanagi/reshiki-xtb` link axtb",
            notice,
        )
        self.assertIn("dist/NOTICE.txt", notice)
        self.assertIn("licenses/axtb/SOURCE", notice)
        with tempfile.TemporaryDirectory() as temporary:
            destination = Path(temporary) / "notices"
            # No dependency resolution is needed to verify the copied shared notice.
            write_notices(root, destination, {"packages": []})
            self.assertEqual((destination / "NOTICE").read_bytes(), (root / "NOTICE").read_bytes())

    def test_axtb_attributions_follow_the_fork_in_metadata(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            notices = root / "licenses"
            (notices / "rust").mkdir(parents=True)
            (notices / "rust/manifest.json").write_text("{}", encoding="utf-8")
            (notices / "axtb").mkdir()
            filenames = ("COPYING", "COPYING.LESSER", "NOTICE", "CHANGES-reshiki.md", "SOURCE")
            for name in filenames:
                (notices / "axtb" / name).write_text(f"Fork {name}\n", encoding="utf-8")

            package_dir = root / "dependency"
            package_dir.mkdir()
            manifest = package_dir / "Cargo.toml"
            manifest.write_text('[package]\nname = "fixture"\n', encoding="utf-8")
            (package_dir / "LICENSE").write_text("Fixture license\n", encoding="utf-8")
            package = {"version": "0.2.0", "manifest_path": str(manifest)}
            fork = "git+https://github.com/Ameyanagi/axtb?rev=123#123"
            for packages, expected in (
                ([], False),
                ([{**package, "name": "axtb", "source": fork}], True),
                ([{**package, "name": "axtb-driver", "source": fork}], True),
                ([{**package, "name": "axtb-x", "source": "git+https://example.test/axtb"}], False),
                (
                    [
                        {
                            **package,
                            "name": "axtb-driver",
                            "source": "git+https://github.com/Ameyanagi/axtb-repack?rev=1#1",
                        }
                    ],
                    False,
                ),
            ):
                with self.subTest(packages=packages):
                    content = consolidated_notices(root, {"packages": packages})
                    for name in filenames:
                        self.assertEqual(f"  licenses/axtb/{name}\n".encode() in content, expected)
                    self.assertIn(b"  licenses/rust/manifest.json\n", content)

    def test_package_scope_keeps_transitive_normal_and_build_dependencies(self):
        def dependency(package, *kinds):
            return {"pkg": package, "dep_kinds": [{"kind": kind} for kind in kinds]}

        graph = {
            "python": [
                dependency("normal", None),
                dependency("build", "build"),
                dependency("dev", "dev"),
            ],
            "normal": [dependency("shared", "dev", None)],
            "build": [dependency("transitive", None)],
            "shared": [dependency("normal", None)],
            "transitive": [],
            "dev": [dependency("dev-only", None)],
            "dev-only": [],
            "desktop": [dependency("gui", None)],
            "gui": [],
        }
        metadata = {
            "packages": [{"id": package} for package in graph],
            "workspace_members": ["python", "desktop"],
            "resolve": {
                "root": "python",
                "nodes": [{"id": package, "deps": deps} for package, deps in graph.items()],
            },
        }
        scoped = dependency_metadata(metadata)
        self.assertEqual(
            {package["id"] for package in scoped["packages"]},
            {"normal", "build", "shared", "transitive"},
        )
        self.assertEqual(len(metadata["packages"]), len(graph))
        self.assertEqual(scoped["workspace_members"], metadata["workspace_members"])
        metadata["resolve"]["root"] = None
        with self.assertRaisesRegex(ValueError, "Select a package manifest"):
            dependency_metadata(metadata)

    def test_python_scope_includes_naming_notices_and_dependency_license(self):
        repository = Path(__file__).resolve().parents[1]
        metadata = json.loads(
            subprocess.check_output(
                [
                    "cargo",
                    "metadata",
                    "--locked",
                    "--format-version",
                    "1",
                    "--manifest-path",
                    "crates/python/Cargo.toml",
                ],
                cwd=repository,
                text=True,
            )
        )
        scoped = dependency_metadata(metadata)
        packages = {package["name"]: package for package in scoped["packages"]}
        with tempfile.TemporaryDirectory() as temporary:
            destination = Path(temporary)
            write_notices(repository, destination, scoped)
            notices = (destination / THIRD_PARTY_FILE).read_bytes()
            for name, relative in (
                ("nazuchem-kernel", "NOTICE"),
                ("nazuchem-n2s", "NOTICE"),
                ("pyo3", "LICENSE-MIT"),
            ):
                with self.subTest(package=name, file=relative):
                    package = packages[name]
                    self.assertIn(f"{name}@{package['version']}/{relative}".encode(), notices)
                    source = Path(package["manifest_path"]).parent
                    self.assertIn((source / relative).read_bytes(), notices)

    def test_native_xtb_scope_excludes_python_and_unrelated_workspace_packages(self):
        repository = Path(__file__).resolve().parents[1]
        metadata = json.loads(
            subprocess.check_output(
                [
                    "cargo",
                    "metadata",
                    "--locked",
                    "--format-version",
                    "1",
                    "--features",
                    "xtb",
                    "--filter-platform",
                    "x86_64-unknown-linux-gnu",
                ],
                cwd=repository,
                text=True,
            )
        )
        scoped = dependency_metadata(metadata)
        names = {package["name"] for package in scoped["packages"]}
        excluded = {"reshiki", "reshiki-python", "reshiki-web", "pyo3", "pyo3-ffi"}
        self.assertTrue(excluded <= {package["name"] for package in metadata["packages"]})
        self.assertTrue(names.isdisjoint(excluded))
        self.assertIn("axtb-driver", names)
        with tempfile.TemporaryDirectory() as temporary:
            destination = Path(temporary)
            write_notices(repository, destination, scoped)
            notices = (destination / THIRD_PARTY_FILE).read_bytes()
        self.assertIn(b"DEPENDENCY: axtb-driver@", notices)
        for name in excluded:
            with self.subTest(package=name):
                self.assertNotIn(f"DEPENDENCY: {name}@".encode(), notices)

    def test_apple_silicon_mace_links_and_collects_workspace_and_scientific_notices(self):
        repository = Path(__file__).resolve().parents[1]
        for feature in ("xtb", "mlip"):
            with self.subTest(feature=feature):
                metadata = json.loads(
                    subprocess.check_output(
                        [
                            *("cargo", "metadata", "--locked", "--format-version", "1"),
                            *("--features", feature, "--filter-platform", "aarch64-apple-darwin"),
                        ],
                        cwd=repository,
                        text=True,
                    )
                )
                scoped = dependency_metadata(metadata)
                notices = consolidated_notices(repository, scoped)
                for name in ("llmlip", "e3nn-core", "pulp-wasm-simd-flag"):
                    self.assertIn(f"DEPENDENCY: {name}@".encode(), notices)
                self.assertIn(b"llmlip implementation attribution", notices)
                self.assertIn(b"Cephes Math Library Release 2.8", notices)
                self.assertIn(b"Copyright (C) 2007  Julien Pommier", notices)
                self.assertIn(b"Covalent radii revisited", notices)

    def test_git_naming_components_collect_complete_crate_local_terms(self):
        repository = Path(__file__).resolve().parents[1]
        metadata = json.loads(
            subprocess.check_output(
                ["cargo", "metadata", "--locked", "--format-version", "1"],
                cwd=repository,
                text=True,
            )
        )
        runtime_names = {"nazuchem-ir", "nazuchem-kernel", "nazuchem-n2s", "nazuchem-s2n"}
        packages = [p for p in metadata["packages"] if p["name"].startswith("nazuchem")]
        self.assertEqual({p["name"] for p in packages}, runtime_names)
        workspace = tomllib.loads((repository / "Cargo.toml").read_text())["workspace"]
        declaration = workspace["dependencies"]["nazuchem-ir"]
        self.assertEqual(declaration["git"], "https://github.com/Ameyanagi/nazuchem")
        self.assertEqual(len(declaration["rev"]), 40)
        git_source = f"git+{declaration['git']}?rev={declaration['rev']}#{declaration['rev']}"
        sources = {}
        for package in packages:
            with self.subTest(component=package["name"]):
                self.assertEqual(package["source"], git_source)
                self.assertNotIn(package["id"], metadata["workspace_members"])
                source = Path(package["manifest_path"]).parent.resolve()
                self.assertFalse(source.is_relative_to(repository.resolve()))
                sources[package["name"]] = source
        self.assertEqual(len(packages), len(sources))
        self.assertEqual(len({source.parent for source in sources.values()}), 1)

        self.assertEqual(set(sources), runtime_names)
        self.assertEqual(
            next(p["license"] for p in packages if p["name"] == "nazuchem-s2n"),
            "MIT AND (MIT OR Apache-2.0) AND Python-2.0",
        )
        # The packaging root deliberately has no upstream source terms. Every
        # license and attribution below must be read from Cargo's git checkout.
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in PROJECT_FILES:
                (root / name).write_text(f"Project {name}")
            (root / "licenses/rust").mkdir(parents=True)
            (root / "licenses/rust/manifest.json").write_text("{}")
            write_notices(
                root,
                root / "output",
                {"packages": packages, "workspace_members": metadata["workspace_members"]},
            )
            result = (root / "output" / THIRD_PARTY_FILE).read_bytes()
            self.assertFalse((root / "licenses/nazuchem").exists())
            opsin_source = sources["nazuchem-n2s"]
            root_terms = {name: repository / name for name in ("LICENSE-MIT", "LICENSE-APACHE")}
            # License grants remain identical to the retained root copies.
            # Both naming crates retain the project license from their extraction.
            naming_license = sources["nazuchem-kernel"] / "LICENSE"
            # Attribution notices also describe the extracted source layout,
            # so their canonical bytes come from the corresponding git crate.
            openclatura_terms = {
                f"licenses/openclatura/{name}": (
                    sources["nazuchem-s2n"] if name == "NOTICE" else repository
                )
                / "licenses/openclatura"
                / name
                for name in ("LICENSE", "NOTICE")
            }
            opsin_terms = {
                f"licenses/opsin/{name}": opsin_source / name for name in ("LICENSE", "NOTICE")
            }
            cpython_terms = {
                f"licenses/cpython/{name}": (
                    sources["nazuchem-s2n"] if name == "NOTICE" else repository
                )
                / "licenses/cpython"
                / name
                for name in ("LICENSE", "NOTICE")
            }
            kernel_terms = {
                f"licenses/{component}/{name}": (
                    sources["nazuchem-kernel"] if name == "NOTICE" else repository
                )
                / "licenses"
                / component
                / name
                for component, names in (
                    ("rdkit", ("LICENSE", "NOTICE")),
                    ("centres", ("LICENSE", "NOTICE")),
                )
                for name in names
            }
            copies = {
                "nazuchem-ir": root_terms,
                "nazuchem-s2n": {
                    "LICENSE": naming_license,
                    **root_terms,
                    **openclatura_terms,
                    **opsin_terms,
                    **cpython_terms,
                },
                "nazuchem-kernel": {
                    "LICENSE": naming_license,
                    **root_terms,
                    **kernel_terms,
                },
                "nazuchem-n2s": {"LICENSE": opsin_source / "LICENSE"},
            }
            expected_labels = set()
            for package in packages:
                name, version = package["name"], package["version"]
                for relative, upstream in copies[name].items():
                    with self.subTest(component=name, relative=relative):
                        expected = upstream.read_bytes()
                        self.assertEqual((sources[name] / relative).read_bytes(), expected)
                        label = f"{name}@{version}/{relative}"
                        expected_labels.add(label)
                        self.assertIn(label.encode(), result)
                        self.assertIn(expected, result)
                for relative in ("NOTICE", "Cargo.toml"):
                    with self.subTest(component=name, relative=relative):
                        label = f"{name}@{version}/{relative}"
                        expected_labels.add(label)
                        self.assertIn(label.encode(), result)
                        self.assertIn((sources[name] / relative).read_bytes(), result)
            # All 23 crate-local license/notice files and four Cargo manifests
            # must be indexed directly from the four production dependencies.
            index = result.split(b"\nCOMPLETE TEXTS\n", 1)[0].decode()
            actual_labels = {
                line.strip() for line in index.splitlines() if line.startswith("  nazuchem")
            }
            self.assertEqual(len(expected_labels), 27)
            self.assertEqual(actual_labels, expected_labels)
            self.assertIn(f"source: {json.dumps(git_source)}".encode(), result)
            self.assertNotIn(b"Original workspace crate:", result)
            self.assertNotIn(b"Separately licensed workspace component:", result)

    def test_workspace_kernel_collects_nested_terms_with_either_manifest_expression(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in PROJECT_FILES:
                (root / name).write_text(f"Project {name}")
            (root / "licenses/rust").mkdir(parents=True)
            (root / "licenses/rust/manifest.json").write_text("{}")
            source = root / "crates/nazuchem-kernel"
            source.mkdir(parents=True)
            terms = {
                "LICENSE-MIT": "Complete local MIT terms",
                "NOTICE": "Kernel source attribution and unresolved sort policy",
                "licenses/rdkit/LICENSE": "Complete RDKit BSD-3-Clause terms",
                "licenses/centres/LICENSE": "Complete centres BSD-2-Clause terms",
                "licenses/stdlib/llvm-LICENSE": "Complete LLVM terms and exception",
                "licenses/stdlib/msvc-LICENSE": "Complete Microsoft terms and exception",
            }
            for relative, text in terms.items():
                target = source / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(text)
            package = {
                "id": "kernel",
                "name": "nazuchem-kernel",
                "version": "0.1.0",
                "manifest_path": str(source / "Cargo.toml"),
            }
            for expression in (
                "MIT OR Apache-2.0",
                "(MIT OR Apache-2.0) AND BSD-3-Clause AND BSD-2-Clause "
                "AND (Apache-2.0 WITH LLVM-exception)",
            ):
                with self.subTest(expression=expression):
                    package["license"] = expression
                    (source / "Cargo.toml").write_text(f'license = "{expression}"\n')
                    write_notices(
                        root,
                        root / "output",
                        {"packages": [package], "workspace_members": ["kernel"]},
                    )
                    result = (root / "output" / THIRD_PARTY_FILE).read_text()
                    for relative, text in terms.items():
                        self.assertIn(f"nazuchem-kernel@0.1.0/{relative}", result)
                        self.assertIn(text, result)
                    self.assertNotIn("Original workspace crate:", result)

    def test_separately_licensed_workspace_port_keeps_its_own_terms(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in PROJECT_FILES:
                (root / name).write_text(f"Project {name}")
            (root / "licenses/rust").mkdir(parents=True)
            (root / "licenses/rust/manifest.json").write_text("{}")
            packages = []
            for name, license_name in [("reshiki", "MIT OR Apache-2.0"), ("nazuchem-n2s", "MIT")]:
                source = root / name
                source.mkdir()
                (source / "Cargo.toml").write_text(f'name = "{name}"\nlicense = "{license_name}"\n')
                packages.append(
                    {
                        "id": name,
                        "name": name,
                        "version": "1",
                        "license": license_name,
                        "manifest_path": str(source / "Cargo.toml"),
                    }
                )
            upstream = b"Original OPSIN copyright and complete MIT terms\r\n"
            attribution = b"Ported from the pinned upstream source, not original project code.\n"
            (root / "nazuchem-n2s/LICENSE").write_bytes(upstream)
            (root / "nazuchem-n2s/NOTICE").write_bytes(attribution)
            write_notices(
                root,
                root / "output",
                {"packages": packages, "workspace_members": ["reshiki", "nazuchem-n2s"]},
            )
            result = (root / "output" / THIRD_PARTY_FILE).read_bytes()
            self.assertIn(b"nazuchem-n2s@1/LICENSE", result)
            self.assertIn(b"nazuchem-n2s@1/NOTICE", result)
            self.assertIn(b"nazuchem-n2s@1/Cargo.toml", result)
            self.assertIn(upstream, result)
            self.assertIn(attribution, result)
            self.assertEqual(result.count(b"Original workspace crate:"), 1)
            self.assertEqual(result.count(b"Separately licensed workspace component:"), 1)

    def test_nested_licenses_and_versioned_supplements_survive_packaging(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in PROJECT_FILES:
                (root / name).write_text(f"Project {name}")
            supplements = root / "licenses/rust"
            supplements.mkdir(parents=True)
            upstream = b"Upstream terms and original copyright\r\n"
            (supplements / "terms.txt").write_bytes(upstream)
            declaration = {
                "license": "MIT",
                "files": [{"path": "terms.txt", "sha256": hashlib.sha256(upstream).hexdigest()}],
            }
            (supplements / "manifest.json").write_text(json.dumps({"omitted@1.0": declaration}))
            packages = []
            for name in ["nested", "omitted"]:
                source = root / name
                source.mkdir()
                (source / "Cargo.toml").write_text(
                    'license = "MIT"\nauthors = ["Original Author"]\n'
                )
                packages.append(
                    {
                        "name": name,
                        "version": "1.0",
                        "manifest_path": str(source / "Cargo.toml"),
                        "license": "MIT",
                        "authors": ["Original Author"],
                    }
                )
            nested = root / "nested/vendor/library"
            nested.mkdir(parents=True)
            (nested / "NOTICE").write_text("Original nested attribution")
            output = root / "output"
            (output / "rust/legacy").mkdir(parents=True)
            (output / "rust/legacy/LICENSE").write_text("old")
            (output / "sources").mkdir()
            (output / "sources/old").write_text("old")
            (output / "rust-dependencies.json").write_text("{}")
            write_notices(root, output, {"packages": packages})
            content = (output / THIRD_PARTY_FILE).read_bytes()
            self.assertIn(b"nested@1.0/vendor/library/NOTICE", content)
            self.assertIn(b"Original nested attribution", content)
            self.assertIn(b"omitted@1.0/upstream/terms.txt", content)
            self.assertIn(upstream, content)
            self.assertIn(b"Original Author", content)
            self.assertEqual({p.name for p in output.iterdir()}, {*PROJECT_FILES, THIRD_PARTY_FILE})
            for name in PROJECT_FILES:
                self.assertEqual((root / name).read_bytes(), (output / name).read_bytes())
            # A new version must not silently inherit a stale notice record.
            packages[1]["version"] = "2.0"
            with self.assertRaisesRegex(ValueError, "Missing license text"):
                write_notices(root, output, {"packages": packages})
            self.assertEqual((output / THIRD_PARTY_FILE).read_bytes(), content)
            packages[1]["version"] = "1.0"
            packages[1]["license"] = "BSD-3-Clause"
            with self.assertRaisesRegex(ValueError, "License changed"):
                write_notices(root, output, {"packages": packages})
            packages[1]["license"] = "MIT"
            (supplements / "terms.txt").write_bytes(b"Accidental replacement")
            with self.assertRaisesRegex(ValueError, "checksum mismatch"):
                write_notices(root, output, {"packages": packages})

    def test_identical_texts_are_shared_without_merging_different_copyrights(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in PROJECT_FILES:
                (root / name).write_text(f"Project {name}")
            (root / "licenses/rust").mkdir(parents=True)
            (root / "licenses/rust/manifest.json").write_text("{}")
            shared = b"Full license terms, including the disclaimer.\n"
            packages = []
            for name in ["one", "two"]:
                source = root / name
                source.mkdir()
                (source / "Cargo.toml").write_text(f'name = "{name}"\nlicense = "MIT"\n')
                (source / "LICENSE").write_bytes(shared)
                (source / "COPYRIGHT").write_text(f"Copyright {name}")
                packages.append(
                    {
                        "name": name,
                        "version": "1",
                        "license": "MIT",
                        "manifest_path": str(source / "Cargo.toml"),
                    }
                )
            write_notices(root, root / "output", {"packages": packages})
            result = (root / "output" / THIRD_PARTY_FILE).read_bytes()
            digest = hashlib.sha256(shared).hexdigest().encode()
            self.assertEqual(result.count(b"BEGIN TEXT SHA-256 " + digest), 1)
            self.assertEqual(result.count(b"Text SHA-256: " + digest), 2)
            self.assertIn(b"one@1/LICENSE", result)
            self.assertIn(b"two@1/LICENSE", result)
            self.assertIn(b"Copyright one", result)
            self.assertIn(b"Copyright two", result)
            self.assertEqual(result.count(shared), 1)
            # Output is deterministic regardless of metadata package order.
            write_notices(root, root / "again", {"packages": list(reversed(packages))})
            self.assertEqual((root / "again" / THIRD_PARTY_FILE).read_bytes(), result)

    def test_kde_protocol_lgpl_text_names_the_files_it_covers(self):
        lgpl = b"<copyright><![CDATA[ 2015 KDE Author\n SPDX: LGPL-2.1-or-later ]]></copyright>"
        mit = b"<copyright>MIT-CMU</copyright> mentions GPL in a description"
        terms = b"GNU LESSER GENERAL PUBLIC LICENSE 2.1"
        source_id = "registry+https://github.com/rust-lang/crates.io-index"

        def digest(content):
            return hashlib.sha256(content).hexdigest()

        def notices(change=lambda package, source: None):
            with tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                (root / "licenses/rust").mkdir(parents=True)
                (root / "licenses/rust/manifest.json").write_text("{}")
                source = root / "plasma"
                (source / "protocols").mkdir(parents=True)
                (source / "Cargo.toml").write_text('license = "MIT"\n')
                (source / "COPYING.LIB").write_bytes(terms)
                (source / "protocols/blur.xml").write_bytes(lgpl)
                (source / "protocols/output.xml").write_bytes(mit)
                inventory = (
                    f"protocols/blur.xml {digest(lgpl)}\nprotocols/output.xml {digest(mit)}\n"
                )
                reviewed = {
                    "license": "MIT",
                    "source": source_id,
                    "license_texts": {"COPYING.LIB": digest(terms)},
                    "xml_inventory_sha256": digest(inventory.encode()),
                    "files": {"protocols/blur.xml": digest(lgpl)},
                }
                review = {
                    "license": "LGPL-2.1-or-later",
                    "packages": {"wayland-protocols-plasma@1": reviewed},
                }
                (root / KDE_PROTOCOL_REVIEW).write_text(json.dumps(review))
                package = {
                    "name": "wayland-protocols-plasma",
                    "version": "1",
                    "license": "MIT",
                    "source": source_id,
                    "manifest_path": str(source / "Cargo.toml"),
                }
                change(package, source)
                return consolidated_notices(root, {"packages": [package]}).decode()

        result = notices()
        entry = result.split("DEPENDENCY: wayland-protocols-plasma@1\n", 1)[1]
        scope, review_line, _ = entry.partition(f"  Review: {KDE_PROTOCOL_REVIEW}\n")
        self.assertTrue(review_line)
        self.assertIn("LGPL-2.1-or-later covers these KDE protocol descriptions", scope)
        self.assertIn("  wayland-protocols-plasma@1/protocols/blur.xml (copyright block)\n", scope)
        self.assertIn("2015 KDE Author\n SPDX: LGPL-2.1-or-later\n", result)
        self.assertIn("    wayland-protocols-plasma@1/COPYING.LIB\n", scope)
        self.assertNotIn("output.xml", result)
        self.assertIn(terms.decode(), result)
        # Any unreviewed version, source, license, XML file or license text
        # stops packaging until the review is updated.
        for name, change, message in (
            ("version", lambda p, s: p.update(version="2"), "licenses changed"),
            (
                "source",
                lambda p, s: p.update(source="git+https://example.test"),
                "licenses changed",
            ),
            ("license", lambda p, s: p.update(license="MIT OR LGPL-2.1"), "licenses changed"),
            ("lgpl", lambda p, s: (s / "protocols/blur.xml").write_text("x"), "licenses changed"),
            ("mit", lambda p, s: (s / "protocols/output.xml").write_text("x"), "licenses changed"),
            ("new", lambda p, s: (s / "protocols/new.xml").write_text("x"), "licenses changed"),
            ("upper", lambda p, s: (s / "protocols/new.XML").write_text("x"), "licenses changed"),
            ("text", lambda p, s: (s / "COPYING.LIB").write_text("x"), "license text missing"),
        ):
            with self.subTest(change=name), self.assertRaisesRegex(ValueError, message):
                notices(change)

    def test_committed_kde_protocol_review_matches_the_linux_dependencies(self):
        repository = Path(__file__).resolve().parents[1]
        lock = tomllib.loads((repository / "Cargo.lock").read_text(encoding="utf-8"))
        locked = {
            f"{p['name']}@{p['version']}": p
            for p in lock["package"]
            if p["name"] in KDE_PROTOCOL_CRATES
        }
        review = json.loads((repository / KDE_PROTOCOL_REVIEW).read_text(encoding="utf-8"))
        self.assertEqual(set(review["packages"]), set(locked))
        for key, reviewed in review["packages"].items():
            with self.subTest(package=key):
                self.assertEqual(reviewed["source"], locked[key]["source"])
                self.assertEqual(reviewed["checksum"], locked[key]["checksum"])
        metadata = json.loads(
            subprocess.check_output(
                [
                    *("cargo", "metadata", "--locked", "--format-version", "1"),
                    *("--filter-platform", "x86_64-unknown-linux-gnu"),
                ],
                cwd=repository,
                text=True,
            )
        )
        packages = [p for p in metadata["packages"] if p["name"] in KDE_PROTOCOL_CRATES]
        result = consolidated_notices(repository, {"packages": packages}).decode()
        self.assertEqual(result.count("LGPL-2.1-or-later covers these KDE protocol"), 2)
        self.assertEqual(result.count(" (copyright block)\n"), 18)
        self.assertIn("SPDX-FileCopyrightText: 2015 Martin Gräßlin", result)
        self.assertIn(
            "wayland-protocols-plasma@0.3.12/plasma-wayland-protocols/src/protocols/blur.xml",
            result,
        )
        self.assertIn("wayland-protocols-misc@0.3.12/protocols/server-decoration.xml", result)

    def test_orb_models_apache_license_and_notice_are_included(self):
        repository = Path(__file__).resolve().parents[1]
        notice = (repository / "NOTICE").read_text(encoding="utf-8")
        self.assertIn("licenses/orb-models/", notice)
        self.assertIn("Orbital Materials", notice)
        content = consolidated_notices(repository, {"packages": []}).decode()
        self.assertIn("  licenses/orb-models/LICENSE\n", content)
        self.assertIn("  licenses/orb-models/NOTICE\n", content)
        self.assertIn("Copyright 2024 Orbital Materials, Inc.", content)


if __name__ == "__main__":
    unittest.main()
