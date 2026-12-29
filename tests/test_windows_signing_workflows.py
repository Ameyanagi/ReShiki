"""Release workflow helpers, signing policy, and publication gates stay explicit."""

import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from fnmatch import fnmatchcase
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[1]
RELEASE = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
NIGHTLY = (ROOT / ".github/workflows/nightly.yml").read_text(encoding="utf-8")


def job(text: str, name: str) -> str:
    return re.search(rf"^  {name}:\n(.*?)(?=^  \w+:|\Z)", text, re.M | re.S)[1]


def condition(text: str, name: str) -> str:
    match = re.search(r"^    if: (.*)\n((?:      .*\n)*)", job(text, name), re.M)
    return match[2].strip() if match[1] == ">-" else match[1]


def evaluate(expression: str, **context):
    """Evaluate the checked-in gates' boolean/string subset with supplied events."""
    expression = expression.strip().removeprefix("${{").removesuffix("}}").strip()
    expression = expression.replace("\n", " ").replace("&&", " and ").replace("||", " or ")
    expression = re.sub(r"!(?!=)", " not ", expression).strip()
    return eval(expression, {"__builtins__": {}, "always": lambda: True}, context)


def matrix(name: str, nightly) -> list[dict]:
    """The rows of a release job's matrix for a stable (None/False) or nightly run."""
    expression = re.search(
        r"^        include: >-\n((?:          .*\n)+)", job(RELEASE, name), re.M
    )[1]
    return evaluate(
        expression,
        fromJSON=json.loads,
        format=lambda template, *values: template.format(*values),
        inputs=SimpleNamespace(nightly=nightly),
        true=True,
    )


class NightlyMatrixWorkflowTests(unittest.TestCase):
    def test_only_nightlies_leave_out_intel_macos(self):
        build = [
            ("macos-15", "macos-arm64", "aarch64-apple-darwin"),
            ("windows-2022", "windows-x64", "x86_64-pc-windows-msvc"),
            ("windows-11-arm", "windows-arm64", "aarch64-pc-windows-msvc"),
            ("ubuntu-22.04", "linux-x64", "x86_64-unknown-linux-gnu"),
            ("ubuntu-24.04-arm", "linux-arm64", "aarch64-unknown-linux-gnu"),
        ]
        intel = ("macos-15-intel", "macos-x64", "x86_64-apple-darwin")
        # A tag push has no inputs, so `inputs.nightly` is null there.
        for nightly in (None, False, True):
            with self.subTest(nightly=nightly):
                expected = build + ([] if nightly else [intel])
                rows = matrix("build", nightly)
                self.assertEqual(
                    [(row["os"], row["artifact"], row["target"]) for row in rows], expected
                )
                self.assertEqual(
                    [row["artifact"] for row in rows if row.get("native_only")],
                    [] if nightly else ["macos-x64"],
                )

    def test_stable_builds_both_editions_and_nightlies_only_build_full(self):
        self.assertIn("matrix: &desktop_targets", job(RELEASE, "build"))
        lite = job(RELEASE, "build_lite")
        self.assertIn("matrix: *desktop_targets", lite)
        self.assertIn("build_lite.py --target ${{ matrix.target }}", lite)
        self.assertIn("name: unsigned-${{ matrix.artifact }}-lite", lite)
        for nightly in (None, False, True):
            inputs = SimpleNamespace(nightly=nightly)
            self.assertEqual(
                evaluate(condition(RELEASE, "build_lite"), inputs=inputs, true=True), not nightly
            )
            for system, signer in (("macos", "sign"), ("windows", "sign_windows")):
                with self.subTest(nightly=nightly, system=system):
                    expected = [
                        (row["os"], row["artifact"] + suffix, bool(suffix))
                        for suffix in ([""] if nightly else ["", "-lite"])
                        for row in matrix("build", nightly)
                        if row["artifact"].startswith(system)
                    ]
                    signed = matrix(signer, nightly)
                    self.assertEqual(
                        [(row["os"], row["artifact"], row.get("lite", False)) for row in signed],
                        expected,
                    )
                    if system == "windows":
                        for row in signed:
                            self.assertEqual(row["architecture"], row["artifact"].split("-")[1])

    def test_skipping_lite_allows_nightly_signing_only(self):
        needs = SimpleNamespace(
            validate=SimpleNamespace(outputs=SimpleNamespace(windows_signing_enabled="true")),
            build=SimpleNamespace(result="success"),
            build_lite=SimpleNamespace(result="skipped"),
        )
        for signer in ("sign", "sign_windows"):
            for nightly in (None, False, True):
                for result in ("success", "failure", "skipped"):
                    with self.subTest(signer=signer, nightly=nightly, lite=result):
                        needs.build_lite.result = result
                        self.assertEqual(
                            evaluate(
                                condition(RELEASE, signer),
                                inputs=SimpleNamespace(nightly=nightly, sign_macos=True),
                                github=SimpleNamespace(event_name="workflow_dispatch"),
                                needs=needs,
                                cancelled=lambda: False,
                            ),
                            bool(nightly) or result == "success",
                        )

    def test_lite_signs_only_the_application(self):
        windows = job(RELEASE, "sign_windows")
        self.assertIn("matrix.lite && 'windows-lite-app' || 'windows-app'", windows)
        for stage in ("prepare", "package"):
            self.assertIn(
                f"sign_windows_release.py {stage} " + "${{ matrix.lite && '--lite' || '' }}",
                windows,
            )
        for step in (
            "Install pinned Windows installer compiler",
            "Upload the installer signing input",
            "Sign the installer with SignPath",
            "Verify both signatures, smoke test the installer, and checksum final packages",
        ):
            self.assertIn(f"- name: {step}\n        if: matrix.lite != true", windows)
        self.assertIn("sign_release.py ${{ matrix.lite && '--lite' || '' }}", job(RELEASE, "sign"))


class NightlyApplicationWorkflowTests(unittest.TestCase):
    def test_nightly_tests_use_built_helpers_for_every_release_target(self):
        build = job(RELEASE, "build")
        step = re.search(
            r"^      - name: Test the nightly application and renderer regressions\n"
            r"(.*?)(?=^      -|\Z)",
            build,
            re.M | re.S,
        )[1]
        environment = dict(re.findall(r"^          (RESHIKI_\w+): (.*)$", step, re.M))
        targets = [row["target"] for row in matrix("build", None)]
        self.assertEqual(len(targets), 6)
        self.assertIn("--bin reshiki --target ${{ matrix.target }}", step)
        self.assertLess(
            build.index("name: Build and test extracted portable archive"),
            build.index("name: Test the nightly application and renderer regressions"),
        )
        for target in targets:
            windows = target.endswith("-pc-windows-msvc")
            runner_os = "Windows" if windows else "macOS" if "-apple-" in target else "Linux"
            workspace = "D:/a/ReShiki/ReShiki" if windows else "/workspace/ReShiki"
            # The helpers are the published build, in the dist profile's folder.
            expected = f"{workspace}/target/{target}/dist/reshiki" + (".exe" if windows else "")
            for helper in ("RESHIKI_INCHI_HELPER", "RESHIKI_NAMING_HELPER"):
                with self.subTest(target=target, helper=helper):
                    self.assertIn(helper, environment)
                    resolved = re.sub(
                        r"\$\{\{(.*?)\}\}",
                        lambda match: str(
                            evaluate(
                                match[1],
                                github=SimpleNamespace(workspace=workspace),
                                matrix=SimpleNamespace(target=target),
                                runner=SimpleNamespace(os=runner_os),
                            )
                        ),
                        environment[helper],
                    )
                    self.assertEqual(resolved, expected)


class WebPreviewWorkflowTests(unittest.TestCase):
    def test_preview_only_publishes_from_main_and_after_a_demo_upload(self):
        inputs = SimpleNamespace(web_preview=True, npm_only=False, pypi_only=False)
        github = SimpleNamespace(event_name="workflow_dispatch", ref="refs/heads/main")
        demo = SimpleNamespace(result="success", outputs=SimpleNamespace(digest="sha256:a"))
        needs = SimpleNamespace(publish=SimpleNamespace(result="skipped"), web_demo=demo)

        def enabled(name):
            return evaluate(
                condition(RELEASE, name),
                github=github,
                inputs=inputs,
                needs=needs,
                cancelled=lambda: False,
            )

        self.assertFalse(enabled("validate"))
        self.assertFalse(enabled("python_wheels"))
        self.assertTrue(enabled("web_demo"))
        self.assertTrue(enabled("npm"))
        demo.outputs.digest = ""
        self.assertFalse(enabled("npm"))
        github.ref = "refs/heads/topic"
        self.assertFalse(enabled("web_demo"))
        github.ref = "refs/heads/main"
        inputs.web_preview = False
        self.assertFalse(enabled("web_demo"))
        self.assertFalse(enabled("npm"))
        inputs.npm_only = True
        self.assertTrue(enabled("npm"))
        self.assertFalse(enabled("web_demo"))

    def test_retry_publishes_only_if_its_preview_is_still_current(self):
        publish = job(RELEASE, "npm").split("      - name: Publish the app's version")[1]
        gate = publish.split("        if: ", 1)[1].split("        env:", 1)[0].removeprefix(">-")
        inputs = SimpleNamespace(web_preview=True)
        needs = SimpleNamespace(
            web_demo=SimpleNamespace(outputs=SimpleNamespace(digest="sha256:a"))
        )
        steps = SimpleNamespace(
            auth=SimpleNamespace(outputs=SimpleNamespace(mode="oidc")),
            token=SimpleNamespace(outputs=SimpleNamespace(valid="")),
            current_demo=SimpleNamespace(outputs=SimpleNamespace(digest="sha256:a")),
        )
        self.assertTrue(evaluate(gate, inputs=inputs, steps=steps, needs=needs))
        steps.current_demo.outputs.digest = "sha256:b"
        self.assertFalse(evaluate(gate, inputs=inputs, steps=steps, needs=needs))
        inputs.web_preview = False
        self.assertTrue(evaluate(gate, inputs=inputs, steps=steps, needs=needs))


class ReleaseSymbolsWorkflowTests(unittest.TestCase):
    def test_symbols_are_uploaded_before_tests_rebuild_the_binary(self):
        # `cargo test --test ...` rebuilds the app with dev-dependency features
        # into the same path, so later symbols would not match the shipped exe.
        build = job(RELEASE, "build")
        symbols = build.index("name: symbols-${{ matrix.artifact }}")
        self.assertLess(build.index("name: Build and test extracted portable archive"), symbols)
        self.assertLess(symbols, build.index("run: cargo test"))


class WindowsSigningWorkflowTests(unittest.TestCase):
    def test_check_archives_do_not_match_publication_downloads(self):
        def artifacts(workflow, action):
            return [
                re.search(r"^          (?:name|pattern): (.+)$", step, re.M)[1]
                for step in workflow.split("\n      - ")
                if f"uses: actions/{action}-artifact@" in step
            ]

        checks = (ROOT / ".github/workflows/checks.yml").read_text(encoding="utf-8")
        uploads = artifacts(checks, "upload")
        self.assertTrue(uploads)
        for workflow in (RELEASE, NIGHTLY):
            downloads = artifacts(job(workflow, "publish"), "download")
            self.assertTrue(downloads)
            for pattern in downloads:
                for name in uploads:
                    self.assertFalse(fnmatchcase(name, pattern), (name, pattern))

    def test_stable_tags_force_release_policy_and_callers_select_their_policy(self):
        enabled = re.search(r"^          SIGN_WINDOWS: (.*)$", RELEASE, re.M)[1]
        policy = re.search(r"^          SIGNING_POLICY: (.*)$", RELEASE, re.M)[1]
        cases = (
            ("push", "true", False, "test-signing", True, "release-signing"),
            ("push", "false", True, "test-signing", False, "release-signing"),
            ("workflow_dispatch", "true", False, "test-signing", False, "test-signing"),
            ("workflow_dispatch", "false", True, "test-signing", True, "test-signing"),
            ("workflow_dispatch", "false", True, "release-signing", True, "release-signing"),
            # Omitted reusable inputs receive the declared release-signing default.
            ("schedule", "false", True, "release-signing", True, "release-signing"),
            ("schedule", "false", True, "test-signing", True, "test-signing"),
            ("workflow_dispatch", "false", True, "", True, ""),
        )
        for event, flag, requested, chosen, expected_enabled, expected_policy in cases:
            with self.subTest(event=event, flag=flag, requested=requested, chosen=chosen):
                context = dict(
                    github=SimpleNamespace(event_name=event),
                    inputs=SimpleNamespace(sign_windows=requested, windows_signing_policy=chosen),
                    vars=SimpleNamespace(SIGNPATH_ENABLED=flag),
                )
                self.assertEqual(bool(evaluate(enabled, **context)), expected_enabled)
                self.assertEqual(evaluate(policy, **context), expected_policy)

    @unittest.skipUnless(os.name == "posix" and shutil.which("bash"), "selector executes on Ubuntu")
    def test_policy_selector_rejects_empty_or_unknown_inputs(self):
        selector = re.search(
            r"      - name: Select the Windows signing mode.*?        run: \|\n"
            r"((?:          [^\n]*\n)+)",
            RELEASE,
            re.S,
        )[1]
        selector = "\n".join(line.removeprefix("          ") for line in selector.splitlines())
        for policy in ("test-signing", "release-signing", "", "unknown"):
            with self.subTest(policy=policy), tempfile.TemporaryDirectory() as temporary:
                output = Path(temporary) / "output"
                result = subprocess.run(
                    ["bash", "-e", "-o", "pipefail", "-c", selector],
                    env={
                        **os.environ,
                        "SIGNING_POLICY": policy,
                        "SIGN_WINDOWS": "true",
                        "GITHUB_OUTPUT": str(output),
                    },
                    capture_output=True,
                    text=True,
                )
                accepted = policy in ("test-signing", "release-signing")
                self.assertEqual(result.returncode == 0, accepted, result.stderr)
                if accepted:
                    self.assertEqual(output.read_text(), f"enabled=true\npolicy={policy}\n")
                else:
                    self.assertFalse(output.exists())

    def test_nightly_test_signatures_remain_ci_artifacts_and_production_takes_precedence(self):
        packages = job(NIGHTLY, "packages")
        requested = re.search(r"^      sign_windows: (.*)$", packages, re.M)[1]
        selected = re.search(r"^      windows_signing_policy: (.*)$", packages, re.M)[1]
        publication = re.search(r"^          WINDOWS_SIGNING: (.*)$", NIGHTLY, re.M)[1]
        description = re.search(r"^          WINDOWS_SIGNING_DESCRIPTION: (.*)$", NIGHTLY, re.M)[1]
        downloads = re.findall(r"^        if: (.*)$", job(NIGHTLY, "publish"), re.M)
        self.assertEqual(len(downloads), 2)
        for production, testing, enabled, policy, published in (
            ("false", "false", False, "test-signing", "unsigned"),
            ("false", "true", True, "test-signing", "unsigned"),
            ("true", "false", True, "release-signing", "required"),
            ("true", "true", True, "release-signing", "required"),
        ):
            with self.subTest(production=production, testing=testing):
                variables = SimpleNamespace(
                    SIGNPATH_NIGHTLY_ENABLED=production, SIGNPATH_NIGHTLY_TEST_ENABLED=testing
                )
                self.assertEqual(evaluate(requested, vars=variables), enabled)
                self.assertEqual(evaluate(selected, vars=variables), policy)
                needs = SimpleNamespace(
                    packages=SimpleNamespace(
                        outputs=SimpleNamespace(
                            windows_signing_enabled=str(enabled).lower(),
                            windows_signing_policy=policy,
                        )
                    )
                )
                self.assertEqual(evaluate(publication, needs=needs), published)
                signed = published == "required"
                self.assertEqual(evaluate(downloads[0], needs=needs), signed)
                self.assertEqual(evaluate(downloads[1], needs=needs), not signed)
                self.assertEqual(
                    evaluate(description, needs=needs),
                    "Windows application executables and installers are signed through SignPath."
                    if signed
                    else "Windows packages remain unsigned.",
                )

    def test_stable_publication_accepts_disabled_signing_but_blocks_signing_failure(self):
        gate = condition(RELEASE, "publish")
        for enabled, signing_result, expected in (
            ("true", "success", True),
            ("false", "skipped", True),
            ("true", "failure", False),
            ("true", "cancelled", False),
            ("true", "skipped", False),
            ("false", "failure", False),
        ):
            needs = SimpleNamespace(
                validate=SimpleNamespace(
                    result="success", outputs=SimpleNamespace(windows_signing_enabled=enabled)
                ),
                build=SimpleNamespace(result="success"),
                build_lite=SimpleNamespace(result="success"),
                source=SimpleNamespace(result="success"),
                sign=SimpleNamespace(result="success"),
                sign_windows=SimpleNamespace(result=signing_result),
                reference=SimpleNamespace(result="success"),
            )
            with self.subTest(enabled=enabled, signing=signing_result):
                self.assertEqual(
                    evaluate(gate, github=SimpleNamespace(event_name="push"), needs=needs), expected
                )
            if expected:
                for required in ("validate", "build", "build_lite", "source", "sign", "reference"):
                    getattr(needs, required).result = "failure"
                    self.assertFalse(
                        evaluate(gate, github=SimpleNamespace(event_name="push"), needs=needs)
                    )
                    getattr(needs, required).result = "success"
                self.assertFalse(
                    evaluate(
                        gate, github=SimpleNamespace(event_name="workflow_dispatch"), needs=needs
                    )
                )

    def test_nightly_publication_requires_a_successful_main_build(self):
        gate = condition(NIGHTLY, "publish")
        for ref, result, expected in (
            ("refs/heads/main", "success", True),
            ("refs/heads/main", "failure", False),
            ("refs/heads/main", "skipped", False),
            ("refs/heads/feature", "success", False),
        ):
            with self.subTest(ref=ref, result=result):
                self.assertEqual(
                    evaluate(
                        gate,
                        github=SimpleNamespace(ref=ref),
                        needs=SimpleNamespace(packages=SimpleNamespace(result=result)),
                    ),
                    expected,
                )

    @unittest.skipUnless(os.name == "posix", "production source guard executes on Ubuntu")
    @unittest.skipUnless(shutil.which("git") and shutil.which("bash"), "requires Git and Bash")
    def test_production_source_guard_checks_ref_and_actual_main_ancestry(self):
        guard = re.search(
            r"      - name: Require production signing.*?        run: \|\n"
            r"((?:          [^\n]*\n)+)",
            RELEASE,
            re.S,
        )[1]
        guard = "\n".join(line.removeprefix("          ") for line in guard.splitlines())
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            origin = root / "origin"
            origin.mkdir()

            def git(*arguments, cwd=origin):
                return subprocess.run(
                    ["git", *arguments], cwd=cwd, check=True, capture_output=True, text=True
                )

            git("init", "--initial-branch=main")
            git("config", "user.name", "Workflow test")
            git("config", "user.email", "workflow-test@example.invalid")
            git("commit", "--allow-empty", "-m", "main base")
            git("tag", "v1.2.3")
            git("branch", "feature")
            git("checkout", "-b", "unmerged")
            git("commit", "--allow-empty", "-m", "unmerged change")
            git("tag", "v9.9.9")
            git("checkout", "main")
            git("commit", "--allow-empty", "-m", "main change")
            for index, (ref, branch, expected) in enumerate(
                (
                    ("refs/heads/main", "main", 0),
                    ("refs/tags/v1.2.3", "v1.2.3", 0),
                    # Even a branch whose HEAD is already on main cannot release-sign.
                    ("refs/heads/feature", "feature", 1),
                    ("refs/tags/v9.9.9", "v9.9.9", 1),
                )
            ):
                checkout = root / f"checkout-{index}"
                git(
                    "clone",
                    "--no-local",
                    "--depth",
                    "1",
                    "--branch",
                    branch,
                    str(origin),
                    str(checkout),
                )
                with self.subTest(ref=ref):
                    result = subprocess.run(
                        ["bash", "-e", "-o", "pipefail", "-c", guard],
                        cwd=checkout,
                        env={**os.environ, "GITHUB_REF": ref},
                        capture_output=True,
                        text=True,
                    )
                    self.assertEqual(result.returncode, expected, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
