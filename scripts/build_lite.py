"""Build and verify a portable ReShiki Lite archive for this computer."""

import argparse
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

import build_release as release
from build_inchi_helper import INCHI_VERSION


def lite_executable(messages: str) -> Path:
    """Use the artifact Cargo just built, including its resolved dependency features."""
    binary = None
    for message in map(json.loads, messages.splitlines()):
        if message["reason"] != "compiler-artifact":
            continue
        name = message["target"]["name"]
        features = set(message["features"])
        if (
            name == "axtb_driver"
            or (name == "reshiki_xtb_worker" and features & {"engine", "mlip"})
            or (name == "reshiki_mlip" and "engine" in features)
        ):
            raise ValueError(f"ReShiki Lite cannot include the {name} calculation engine")
        if name == "reshiki" and message["executable"] and "desktop-lite" in features:
            binary = Path(message["executable"])
    if binary is None:
        raise ValueError("Cargo did not produce the ReShiki Lite executable")
    return binary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=release.ROOT / "dist")
    args = parser.parse_args()
    target = release.host_target()
    system, arch = release.release_platform(target)
    build = release.run(
        [
            "cargo",
            "build",
            "--locked",
            "-p",
            "reshiki",
            "--bin",
            "reshiki",
            "--profile",
            "lite",
            "--no-default-features",
            "--features",
            "desktop-lite",
            "--message-format=json-render-diagnostics",
        ],
        cwd=release.ROOT,
        stdout=subprocess.PIPE,
        text=True,
    )
    source = lite_executable(build.stdout)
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
        release.notices(resources / "Licenses", ("desktop-lite",), target=target)
        if system == "macos":
            release.run(["codesign", "--force", "--sign", "-", app])
            release.run(["codesign", "--verify", "--strict", app])
        version = release.run([binary, "--version"], capture_output=True, text=True).stdout
        if version.splitlines()[:1] != [f"reshiki-lite {release.version()}"]:
            raise ValueError("Expected the Lite edition and the current package version")
        release.verify_xtb_worker(binary, {"xtb": {"included": False}})
        release.verify_inchi_worker(binary, INCHI_VERSION)
        size = binary.stat().st_size
        output = release.archive(folder, args.output / name)
    release.checksum(output)
    print(f"ReShiki Lite executable {size:,} bytes")
    print(f"{output} ({output.stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()
