"""Sign a qualified macOS archive from the same workflow, without rebuilding it."""

import argparse
import hashlib
import json
import os
import tempfile
from pathlib import Path

from build_release import (
    ROOT,
    archive,
    checksum,
    run,
    verify_archive,
    verify_binary,
    verify_lite_metadata,
    version,
)
from check_runtime_dependencies import verify_single_executable
from installers import mac_disk_image
from sign_macos import sign_and_notarize


def verify_source(metadata):
    if metadata.get("version") != version() or metadata.get("commit") != os.environ["GITHUB_SHA"]:
        raise ValueError("Archive source does not match this release run")


def main(*, lite=False):
    inputs = list((ROOT / "unsigned").glob("*.zip"))
    if len(inputs) != 1:
        raise ValueError("Expected exactly one macOS build archive")
    source = inputs[0]
    with source.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    if (
        Path(str(source) + ".sha256").read_text(encoding="utf-8").strip()
        != f"{digest}  {source.name}"
    ):
        raise ValueError("Archive checksum mismatch")
    with tempfile.TemporaryDirectory(prefix="reshiki-release-sign-") as temporary:
        directory = Path(temporary)
        run(["ditto", "-x", "-k", source, directory])
        folder = directory / source.stem
        metadata = json.loads((folder / "build.json").read_text(encoding="utf-8"))
        verify_source(metadata)
        if lite:
            verify_lite_metadata(metadata, folder, source, signed=False)
            app = folder / "ReShiki Lite.app"
            binary = app / "Contents/MacOS/reshiki-lite"
            verify_binary(binary, "macos", metadata["architecture"])
            verify_single_executable(binary, folder)
        else:
            if metadata.get("edition", "full") != "full":
                raise ValueError("Expected a Full release archive")
            app = folder / "ReShiki.app"
        sign_and_notarize(app)
        metadata.update(signed=True, notarized=True, unsigned_sha256=digest)
        (folder / "build.json").write_text(json.dumps(metadata, indent=2) + "\n")
        readme = folder / "README.txt"
        readme.write_text(
            readme.read_text(encoding="utf-8").replace(
                "This build has no publisher signature.",
                "macOS application signed with Developer ID and notarized by Apple.",
            ),
            encoding="utf-8",
        )
        output = archive(folder, ROOT / "dist/releases" / source.stem)
        verify_archive(output, signed=True, lite=lite)
        checksum(output)
        if not lite:
            mac_disk_image(folder, ROOT / "dist/releases", signed=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lite", action="store_true", help="Sign the Lite ZIP only")
    main(lite=parser.parse_args().lite)
