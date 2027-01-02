"""Native package verification must fail closed on legacy payloads and runtime setup."""

import contextlib
import json
import os
import plistlib
import shutil
import subprocess
import sys
import tempfile
import types
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import build_macos_app
import build_release
import check_runtime_dependencies as runtime

ETHANOL = json.dumps({"analysis": {"formula": "C2H6O", "smiles": "CCO"}})


class NativeRuntimeTests(unittest.TestCase):
    def test_manual_mac_bundle_uses_the_built_features_for_license_notices(self):
        with (
            patch.object(sys, "argv", ["build_macos_app.py", "--release", "--xtb"]),
            patch("build_macos_app.platform.system", return_value="Darwin"),
            patch("build_macos_app.host_target", return_value="aarch64-apple-darwin"),
            patch("build_macos_app.run") as build,
            patch("build_macos_app.mac_bundle") as bundle,
        ):
            build_macos_app.main()
        args = build.call_args.args[0]
        self.assertEqual(args[args.index("--features") + 1], "xtb")
        self.assertEqual(bundle.call_args.kwargs["features"], ("xtb",))

    def test_release_keeps_pet_weights_outside_the_package(self):
        with tempfile.TemporaryDirectory() as temporary:
            package = Path(temporary)
            resources = package / "ReShiki.app/Contents/Resources"
            resources.mkdir(parents=True)
            for name in ("pet-oam-l-v0.1.1.ckpt", "model.CKPT", "weights.safetensors"):
                with self.subTest(name=name):
                    checkpoint = resources / name
                    checkpoint.touch()
                    with self.assertRaisesRegex(ValueError, "ML potential weights"):
                        runtime.verify_payload(package)
                    checkpoint.unlink()

    def test_pet_check_reaches_the_native_reader_with_no_download_or_helper(self):
        with tempfile.TemporaryDirectory() as temporary:
            binary = Path(temporary) / "reshiki"
            binary.touch()

            def run(command, **kwargs):
                environment = kwargs["env"]
                self.assertEqual(command[:2], [binary.resolve(), "--cli"])
                self.assertNotIn("RESHIKI_PET_PYTHON", environment)
                self.assertNotIn("RESHIKI_PET_SITE_REUSE", environment)
                self.assertFalse(any(Path(environment["PATH"]).iterdir()))
                checkpoint = Path(environment["RESHIKI_PET_MODEL"])
                self.assertEqual(checkpoint.parent, kwargs["cwd"])
                self.assertEqual(checkpoint.stat().st_size, 0)
                if command[2] == "help":
                    return subprocess.CompletedProcess(command, 0, "download-model pet-oam-l", "")
                self.assertEqual(command[2], "simulate")
                self.assertTrue(command[3].is_file())
                self.assertIn("pet-oam-l", command)
                return subprocess.CompletedProcess(command, 1, "", message)

            with (
                patch.dict(
                    os.environ,
                    {
                        "RESHIKI_PET_MODEL": "user",
                        "RESHIKI_PET_PYTHON": "python",
                        "RESHIKI_PET_SITE_REUSE": "bad",
                    },
                ),
                patch("check_runtime_dependencies.subprocess.run", side_effect=run),
            ):
                message = "Expected the official pet-oam-l-v0.1.1.ckpt file size"
                runtime.verify_pet_cli(binary)
                message = "No such worker"
                with self.assertRaisesRegex(ValueError, "PET reader"):
                    runtime.verify_pet_cli(binary)

    def test_both_launches_disable_python_uv_checkout_and_external_helper(self):
        with tempfile.TemporaryDirectory() as temporary:
            package = Path(temporary)
            binary = package / "reshiki"
            binary.touch()
            calls = []

            def run(command, **kwargs):
                self.assertEqual(command, [str(binary.resolve()), "--engine-check"])
                self.assertTrue(kwargs["check"])
                self.assertEqual(kwargs["timeout"], 120)
                env = kwargs["env"]
                self.assertFalse(any(Path(env["PATH"]).iterdir()))
                for prefix in ("RESHIKI", "MORUNO"):
                    for key in ("PYTHON", "REFERENCE_PYTHON", "UV", "ROOT", "RUNTIME_DIR"):
                        self.assertFalse(Path(env[f"{prefix}_{key}"]).exists())
                for key in ("RESHIKI_INCHI_HELPER", "VIRTUAL_ENV", "PYTHONPATH", "PYTHONHOME"):
                    self.assertNotIn(key, env)
                self.assertNotEqual(kwargs["cwd"], package)
                self.assertEqual(env["UV_OFFLINE"], "1")
                calls.append(kwargs)
                return subprocess.CompletedProcess(command, 0, stdout=ETHANOL)

            with (
                patch.dict(os.environ, {"RESHIKI_INCHI_HELPER": "external", "VIRTUAL_ENV": "dev"}),
                patch("check_runtime_dependencies.subprocess.run", side_effect=run),
            ):
                runtime.verify_runtime(binary, package)
            self.assertEqual(len(calls), 2)
            self.assertEqual(calls[0]["env"], calls[1]["env"])
            self.assertFalse(Path(calls[0]["cwd"]).exists())

    def test_legacy_payloads_fail_before_process_creation_but_notices_remain(self):
        with tempfile.TemporaryDirectory() as temporary:
            package = Path(temporary)
            binary = package / "reshiki"
            binary.touch()
            notice = package / "Licenses/sources/rdkit/NOTICE"
            notice.parent.mkdir(parents=True)
            notice.write_text("Adapted algorithm attribution")
            runtime.verify_payload(package)
            for relative in (
                "chemistry/engine/worker.py",
                "ReShiki.app/Contents/Resources/chemistry/uv.lock",
                ".venv/pyvenv.cfg",
                "pyproject.toml",
                "python.exe",
                "lib/libpython3.12.so",
                "rdkit.libs/libRDKit.so",
            ):
                with self.subTest(relative=relative):
                    entry = package / relative
                    entry.parent.mkdir(parents=True, exist_ok=True)
                    entry.touch()
                    with patch("check_runtime_dependencies.subprocess.run") as run:
                        with self.assertRaisesRegex(ValueError, "Python chemistry payload"):
                            runtime.verify_runtime(binary, package)
                        run.assert_not_called()
                    entry.unlink()
                    parent = entry.parent
                    while parent != package:
                        parent.rmdir()
                        parent = parent.parent

    def test_runtime_errors_bad_answers_and_setup_side_effects_are_not_accepted(self):
        with tempfile.TemporaryDirectory() as temporary:
            package = Path(temporary)
            binary = package / "reshiki"
            binary.touch()
            for mode in ("exit", "timeout", "json", "wrong", "runtime", "uv", "python", "payload"):
                with self.subTest(mode=mode):

                    def run(command, **kwargs):
                        if mode == "exit":
                            raise subprocess.CalledProcessError(1, command, stderr="Python missing")
                        if mode == "timeout":
                            raise subprocess.TimeoutExpired(command, 120)
                        if mode == "runtime":
                            Path(kwargs["env"]["RESHIKI_RUNTIME_DIR"]).mkdir()
                        if mode == "uv":
                            Path(kwargs["env"]["UV_CACHE_DIR"]).mkdir()
                        if mode == "python":
                            (kwargs["cwd"] / "pyvenv.cfg").touch()
                        if mode == "payload":
                            (package / "worker.py").touch()
                        output = (
                            "invalid" if mode == "json" else "{}" if mode == "wrong" else ETHANOL
                        )
                        return subprocess.CompletedProcess(command, 0, stdout=output)

                    with patch("check_runtime_dependencies.subprocess.run", side_effect=run):
                        with self.assertRaises((ValueError, subprocess.SubprocessError)):
                            runtime.verify_runtime(binary, package)
                    (package / "worker.py").unlink(missing_ok=True)

    def test_checker_requires_an_executable_inside_the_package(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            package = root / "package"
            package.mkdir()
            binary = root / "external"
            binary.touch()
            with self.assertRaisesRegex(ValueError, "must belong"):
                runtime.verify_runtime(binary, package)

    def test_extracted_archive_requires_native_runtime_check(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / "package.zip"
            metadata = {
                "platform": "windows",
                "architecture": "arm64",
                "inchi": {"version": "1.07.5"},
                "geometry": {"version": "2026.03.6"},
                "xtb": {"included": False},
            }
            with zipfile.ZipFile(archive, "w") as stream:
                stream.writestr("package/build.json", json.dumps(metadata))
                stream.writestr("package/reshiki.exe", b"MZbinary")
            order = []
            with (
                patch("build_release.platform.system", return_value="Windows"),
                patch("build_release.verify_binary"),
                patch("build_release.verify_inchi_worker") as helper,
                patch("build_release.verify_xtb_worker") as xtb,
                patch("build_release.verify_xtb_cli") as xtb_cli,
                patch(
                    "build_release.verify_runtime", side_effect=lambda *_: order.append("runtime")
                ) as check,
                patch(
                    "build_release.verify_agent_api",
                    side_effect=lambda *_, **__: order.append("agent"),
                ) as agent,
                patch("build_release.verify_geometry_worker") as geometry,
            ):
                build_release.verify_archive(archive)
            self.assertEqual(helper.call_args.args[0].name, "reshiki.exe")
            xtb.assert_called_once_with(helper.call_args.args[0], metadata)
            xtb_cli.assert_called_once_with(helper.call_args.args[0], metadata)
            self.assertEqual(check.call_args.args[0].parent, check.call_args.args[1])
            self.assertEqual(check.call_count, 1)
            self.assertEqual(order, ["runtime", "agent"])
            agent.assert_called_once_with(*check.call_args.args, quarantine=False)
            geometry.assert_called_once_with(check.call_args.args[0], "2026.03.6", signed=False)

    def test_signed_mac_archive_preserves_bundle_for_geometry_admission(self):
        with tempfile.TemporaryDirectory() as temporary:
            archive = Path(temporary) / "package.zip"
            metadata = {
                "platform": "macos",
                "architecture": "arm64",
                "inchi": {"version": "1.07.5"},
                "geometry": {"version": "2026.03.6"},
                "xtb": {"included": True, "version": "0.2.0", "rev": "a" * 40},
            }
            with zipfile.ZipFile(archive, "w") as stream:
                stream.writestr("package/build.json", json.dumps(metadata))
                stream.writestr(
                    "package/ReShiki.app/Contents/MacOS/reshiki", b"\xcf\xfa\xed\xfebinary"
                )

            def run(command, **_kwargs):
                if command[:3] == ["ditto", "-x", "-k"]:
                    with zipfile.ZipFile(command[3]) as stream:
                        stream.extractall(command[4])

            order = []
            with (
                patch("build_release.platform.system", return_value="Darwin"),
                patch("build_release.run", side_effect=run),
                patch("build_release.verify_binary"),
                patch("build_release.verify_inchi_worker"),
                patch("build_release.verify_xtb_worker") as xtb,
                patch("build_release.verify_xtb_cli"),
                patch("build_release.verify_pet_cli") as pet,
                patch(
                    "build_release.verify_runtime", side_effect=lambda *_: order.append("runtime")
                ) as check,
                patch(
                    "build_release.verify_agent_api",
                    side_effect=lambda *_, **__: order.append("agent"),
                ) as agent,
                patch("build_release.verify_macos_workers"),
                patch("sign_macos.verify_app") as signature,
                patch("build_release.verify_geometry_worker") as geometry,
            ):
                build_release.verify_archive(archive, signed=True)
            signature.assert_called_once()
            pet.assert_called_once_with(signature.call_args.args[0] / "Contents/MacOS/reshiki")
            xtb.assert_called_once_with(
                signature.call_args.args[0] / "Contents/MacOS/reshiki", metadata
            )
            self.assertEqual(order, ["runtime", "agent"])
            agent.assert_called_once_with(*check.call_args.args, quarantine=True)
            geometry.assert_called_once_with(
                signature.call_args.args[0] / "Contents/MacOS/reshiki", "2026.03.6", signed=True
            )

    def test_windows_upgrade_cleanup_is_scoped_to_the_app(self):
        script = (build_release.ROOT / "packaging/windows/reshiki.iss").read_text()
        section = script.split("[InstallDelete]\n", 1)[1].split("\n[", 1)[0]
        directives = [line for line in section.splitlines() if line and not line.startswith(";")]
        self.assertEqual(
            directives,
            [
                'Type: filesandordirs; Name: "{app}\\chemistry"',
                'Type: files; Name: "{app}\\reshiki-inchi-helper.exe"',
                'Type: filesandordirs; Name: "{app}\\Licenses\\rust"',
                'Type: filesandordirs; Name: "{app}\\Licenses\\sources"',
                'Type: files; Name: "{app}\\Licenses\\rust-dependencies.json"',
            ],
        )

    def test_windows_file_associations_register_progid_and_open_with_command(self):
        script = (build_release.ROOT / "packaging/windows/reshiki.iss").read_text()
        self.assertIn(
            'Subkey: "Software\\Classes\\ReShiki.Drawing\\shell\\open\\command"; '
            'ValueType: string; ValueData: """{app}\\reshiki.exe"" --open ""%1"""; Tasks: fileassoc',
            script,
        )
        self.assertIn(
            'Subkey: "Software\\Classes\\Applications\\reshiki.exe\\shell\\open\\command"; '
            'ValueType: string; ValueData: """{app}\\reshiki.exe"" --open ""%1"""; Tasks: fileassoc',
            script,
        )
        for ext in (".rsk", ".reshiki", ".moruno", ".rsk3d"):
            self.assertIn(
                f'Subkey: "Software\\Classes\\{ext}\\OpenWithProgids"; '
                'ValueType: string; ValueName: "ReShiki.Drawing"; ValueData: ""; '
                "Flags: uninsdeletevalue; Tasks: fileassoc",
                script,
            )

    def test_windows_verifier_detects_retained_workers_and_changed_user_sentinels(self):
        import installers

        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "source"
            source.mkdir()
            for name in ("reshiki.exe",):
                (source / name).touch()
            (source / "build.json").write_text(
                json.dumps({"architecture": "arm64", "xtb": {"included": False}})
            )
            for fault in (
                "retained_worker",
                "retained_helper",
                "retained_licenses",
                "user_drawing",
                "user_cache",
            ):
                with self.subTest(fault=fault):
                    installations = []
                    uninstalled = []

                    def run(command, **_kwargs):
                        executable = Path(command[0])
                        if executable.name == "setup.exe":
                            destination = Path(
                                next(
                                    arg.removeprefix("/DIR=")
                                    for arg in command
                                    if str(arg).startswith("/DIR=")
                                )
                            )
                            if installations:
                                if fault != "retained_worker":
                                    shutil.rmtree(destination / "chemistry")
                                if fault != "retained_helper":
                                    (destination / "reshiki-inchi-helper.exe").unlink()
                                if fault != "retained_licenses":
                                    for old_name in ("rust", "sources"):
                                        shutil.rmtree(destination / "Licenses" / old_name)
                                    (destination / "Licenses/rust-dependencies.json").unlink()
                                if fault == "user_drawing":
                                    (destination.parent / "User data/keep.reshiki").write_text(
                                        "changed"
                                    )
                                if fault == "user_cache":
                                    (
                                        destination.parent / "User cache/chemistry/keep.txt"
                                    ).write_text("changed")
                            shutil.copytree(source, destination, dirs_exist_ok=True)
                            (destination / "unins000.exe").touch()
                            installations.append(destination)
                        elif executable.name == "unins000.exe":
                            uninstalled.append(executable)
                            shutil.rmtree(executable.parent)

                    registry = types.SimpleNamespace(
                        HKEY_CURRENT_USER=1,
                        OpenKey=lambda *_: contextlib.nullcontext(1),
                        QueryValueEx=lambda *_: (
                            f'"{installations[-1] / "reshiki.exe"}" --ole-server',
                            0,
                        ),
                    )
                    with (
                        patch("installers.sys.platform", "win32"),
                        patch.dict(sys.modules, {"winreg": registry}),
                        patch("installers.run", side_effect=run),
                        patch("installers.verify_binary"),
                        patch("installers.verify_inchi_worker"),
                        patch("installers.verify_xtb_worker"),
                        patch("installers.verify_xtb_cli"),
                        patch("installers.verify_runtime"),
                        patch("installers.verify_agent_api"),
                    ):
                        with self.assertRaises(ValueError):
                            installers.verify_windows_installer(Path("setup.exe"), source)
                    self.assertEqual(len(installations), 2)
                    self.assertEqual(len(uninstalled), 1)

    def test_windows_upgrade_over_a_running_agent_passes_only_clean_outcomes(self):
        import installers

        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "source"
            source.mkdir()
            (source / "reshiki.exe").write_bytes(b"MZ new")
            for outcome, failure in (
                ("upgraded", None),
                ("failed_intact", None),
                ("hang", "hung"),
                ("server_kept", "kept running"),
                ("failed_damaged", "damaged the old install"),
                # A failed setup must not leave an install that cannot be removed.
                ("failed_uninstaller_lost", "broke the uninstaller"),
                ("failed_unregistered", "broke the uninstaller"),
            ):
                with self.subTest(outcome=outcome):
                    setups = []
                    registered = False
                    server = types.SimpleNamespace(
                        process=types.SimpleNamespace(
                            wait=lambda timeout: None,
                            poll=lambda: 0 if ended else None,
                        ),
                        discover=lambda _timeout: {"result": {}},
                        kill=lambda: None,
                    )
                    ended = False

                    def run(command, **kwargs):
                        nonlocal ended, registered
                        executable = Path(command[0])
                        if executable.name == "setup.exe":
                            destination = Path(
                                next(
                                    str(arg).removeprefix("/DIR=")
                                    for arg in command
                                    if str(arg).startswith("/DIR=")
                                )
                            )
                            setups.append(kwargs["timeout"])
                            if len(setups) == 2:
                                if outcome == "hang":
                                    raise subprocess.TimeoutExpired(command, kwargs["timeout"])
                                if outcome.startswith("failed_"):
                                    if outcome == "failed_damaged":
                                        (destination / "reshiki.exe").unlink()
                                    if outcome == "failed_uninstaller_lost":
                                        (destination / "unins000.exe").unlink()
                                    registered = outcome != "failed_unregistered"
                                    raise subprocess.CalledProcessError(5, command)
                                ended = outcome != "server_kept"
                            shutil.copytree(source, destination, dirs_exist_ok=True)
                            (destination / "unins000.exe").touch()
                            (destination / "unins000.dat").touch()
                            registered = True
                        elif executable.name == "unins000.exe":
                            shutil.rmtree(executable.parent)
                            registered = False
                        return subprocess.CompletedProcess(command, 0)

                    with (
                        patch("installers.sys.platform", "win32"),
                        patch("installers.run", side_effect=run),
                        patch("installers.StdioClient", return_value=server) as client,
                        patch("installers._uninstall_registered", side_effect=lambda: registered),
                    ):
                        if failure is None:
                            recorded = installers.verify_windows_upgrade_with_running_agent(
                                Path("setup.exe"), source
                            )
                            self.assertIn("upgraded" if ended else "kept", recorded)
                        else:
                            with self.assertRaisesRegex(ValueError, failure):
                                installers.verify_windows_upgrade_with_running_agent(
                                    Path("setup.exe"), source
                                )
                    self.assertEqual(client.call_args.args[0][1:], ["--mcp"])
                    self.assertEqual(setups, [180, installers.UPGRADE_LIMIT])

    def test_reused_mac_worker_symlink_does_not_remove_its_external_target(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            binary = root / "target/debug/reshiki"
            binary.parent.mkdir(parents=True)
            binary.touch()
            app = root / "ReShiki.app"
            chemistry = app / "Contents/Resources/chemistry"
            chemistry.parent.mkdir(parents=True)
            external = root / "old-worker"
            external.mkdir()
            sentinel = external / "worker.py"
            sentinel.write_text("Keep external development files")
            try:
                chemistry.symlink_to(external, target_is_directory=True)
            except OSError:
                self.skipTest("Creating symlinks requires Windows developer mode")

            def run(command, **_kwargs):
                if command[0] == "swiftc":
                    Path(command[command.index("-o") + 1]).touch()

            with (
                patch("build_release.target_directory", return_value=root / "target"),
                patch("build_release.run", side_effect=run),
                patch("build_release.notices"),
            ):
                build_release.mac_bundle(app, "debug")
            with (app / "Contents/Info.plist").open("rb") as stream:
                info = plistlib.load(stream)
            self.assertEqual(info["CFBundleIconFile"], "ReShiki.icns")
            self.assertEqual(
                info["NSLocalNetworkUsageDescription"],
                "ReShiki looks for printers on your network when you print.",
            )
            document_type = info["CFBundleDocumentTypes"][0]
            self.assertEqual(document_type["CFBundleTypeRole"], "Editor")
            self.assertEqual(document_type["LSItemContentTypes"], ["dev.reshiki.drawing"])
            self.assertEqual(document_type["CFBundleTypeExtensions"], ["rsk", "reshiki", "moruno"])
            exported_type = info["UTExportedTypeDeclarations"][0]
            self.assertEqual(exported_type["UTTypeIdentifier"], "dev.reshiki.drawing")
            self.assertEqual(exported_type["UTTypeConformsTo"], ["public.json"])
            self.assertEqual(
                exported_type["UTTypeTagSpecification"]["public.filename-extension"],
                document_type["CFBundleTypeExtensions"],
            )
            self.assertEqual(
                (app / "Contents/Resources/ReShiki.icns").read_bytes(),
                (build_release.ROOT / "assets/branding/reshiki.icns").read_bytes(),
            )
            self.assertFalse(chemistry.exists())
            self.assertEqual(sentinel.read_text(), "Keep external development files")


if __name__ == "__main__":
    unittest.main()
