"""Create a .deb and an AppImage from the already verified Linux application directory."""

import gzip
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
import urllib.request
from pathlib import Path

from build_release import (
    ROOT,
    checksum,
    run,
    verify_binary,
    verify_inchi_worker,
    verify_xtb_worker,
    xtb_readme,
)
from check_runtime_dependencies import verify_agent_api, verify_payload, verify_runtime
from download_tls import verified_context

DEBIAN_ARCHITECTURES = {"x64": "amd64", "arm64": "arm64"}
ICON_SIZES = (16, 24, 32, 48, 64, 128, 256, 512)
MAINTAINER = "ReShiki contributors <77273474+Ameyanagi@users.noreply.github.com>"
# The window libraries are loaded while ReShiki runs, so the executable does not
# list them. Keep these in step with runtimeLibs in flake.nix.
LIBRARIES = (
    "libgcc-s1",
    "libgl1",
    "libegl1",
    "libvulkan1",
    "libwayland-client0",
    "libx11-6",
    "libx11-xcb1",
    "libxcb1",
    "libxcursor1",
    "libxi6",
    "libxkbcommon0",
    "libxkbcommon-x11-0",
    "libxrandr2",
)
# The program at the start of each AppImage, which mounts the rest of the file.
RUNTIME_URL = "https://github.com/AppImage/type2-runtime/releases/download/20251108"
RUNTIMES = {
    "x64": ("x86_64", "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d"),
    "arm64": ("aarch64", "00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444"),
}


def debian_version(version):
    """Sort a prerelease before its release, as semantic versions do."""
    return version.replace("-", "~", 1)


def glibc_version(binary):
    """The newest glibc symbol version the executable needs."""
    table = run(["objdump", "-T", binary], capture_output=True, text=True, timeout=60).stdout
    found = {tuple(map(int, value.split("."))) for value in re.findall(r"GLIBC_([\d.]+)", table)}
    if not found:
        raise ValueError(f"No glibc requirement found in {binary}")
    return ".".join(map(str, max(found)))


def readme(metadata):
    return (
        "ReShiki: molecular drawing workspace\n\n"
        "Drawing and chemistry tools are included and work offline.\n"
        "This package does not update itself. Install a newer one from\n"
        "https://github.com/Ameyanagi/ReShiki/releases/latest\n"
        "Documentation: https://reshiki.com/\n"
        "This build has no publisher signature.\n"
        + xtb_readme(metadata["xtb"], metadata.get("release_tag"), "linux")
    )


def stage(folder, root, metadata):
    """Lay out `root`/usr. Return the folder with the license texts."""
    share = root / "usr/share"
    documents = share / "doc/reshiki"
    for path in (root / "usr/bin", share / "applications", share / "mime/packages", documents):
        path.mkdir(parents=True)
    shutil.copy2(folder / "reshiki", root / "usr/bin/reshiki")
    shutil.copyfile(
        ROOT / "packaging/linux/reshiki.desktop", share / "applications/reshiki.desktop"
    )
    shutil.copyfile(ROOT / "packaging/linux/reshiki.xml", share / "mime/packages/reshiki.xml")
    for size in ICON_SIZES:
        icons = share / f"icons/hicolor/{size}x{size}/apps"
        icons.mkdir(parents=True)
        shutil.copyfile(
            ROOT / f"assets/branding/exports/light/icon-{size}.png", icons / "reshiki.png"
        )
    shutil.copytree(folder / "Licenses", documents / "Licenses")
    # Not beside the executable: there build.json marks a folder that the
    # in-app updater may replace.
    shutil.copyfile(folder / "build.json", documents / "build.json")
    (documents / "README.txt").write_text(readme(metadata), encoding="utf-8")
    return documents


def set_modes(root):
    """Use the same permissions whatever the umask of the build was."""
    for path in (root, *root.rglob("*")):
        if not path.is_symlink():
            executable = path.is_dir() or path == root / "usr/bin/reshiki"
            path.chmod(0o755 if executable else 0o644)


def control(metadata, *, glibc, installed_size):
    return (
        "Package: reshiki\n"
        f"Version: {debian_version(metadata['version'])}\n"
        "Section: science\n"
        "Priority: optional\n"
        f"Architecture: {DEBIAN_ARCHITECTURES[metadata['architecture']]}\n"
        f"Maintainer: {MAINTAINER}\n"
        "Homepage: https://reshiki.com/\n"
        f"Installed-Size: {installed_size}\n"
        f"Depends: libc6 (>= {glibc}), {', '.join(LIBRARIES)}\n"
        "Recommends: mesa-vulkan-drivers | vulkan-icd, xdg-desktop-portal\n"
        "Description: chemical drawing workspace\n"
        " Draws molecules, builds reaction schemes and prepares figures for\n"
        " publications. It reads and writes ChemDraw files, MOL, SDF and SMILES,\n"
        " and works offline.\n"
        " .\n"
        " 3D Studio and xTB calculations are included.\n"
    )


def debian_package(folder, output, metadata):
    with tempfile.TemporaryDirectory(prefix="ReShiki deb ") as temporary:
        root = Path(temporary) / "root"
        documents = stage(folder, root, metadata)
        shutil.copyfile(ROOT / "packaging/linux/copyright", documents / "copyright")
        version = metadata["version"]
        tag = metadata.get("release_tag") or f"v{version}"
        date = time.strftime("%a, %d %b %Y %H:%M:%S +0000", time.gmtime())
        entry = (
            f"reshiki ({debian_version(version)}) stable; urgency=medium\n\n"
            f"  * See https://github.com/Ameyanagi/ReShiki/releases/tag/{tag}\n\n"
            f" -- {MAINTAINER}  {date}\n"
        )
        (documents / "changelog.gz").write_bytes(gzip.compress(entry.encode(), mtime=0))
        files = sorted(path for path in root.rglob("*") if path.is_file())
        sums = []
        for path in files:
            with path.open("rb") as stream:
                digest = hashlib.file_digest(stream, "md5").hexdigest()
            sums.append(f"{digest}  {path.relative_to(root)}\n")
        size = sum(path.stat().st_size for path in files)
        (root / "DEBIAN").mkdir()
        (root / "DEBIAN/control").write_text(
            control(
                metadata,
                glibc=glibc_version(root / "usr/bin/reshiki"),
                installed_size=-(-size // 1024),
            ),
            encoding="utf-8",
        )
        (root / "DEBIAN/md5sums").write_text("".join(sums), encoding="utf-8")
        set_modes(root)
        run(["dpkg-deb", "--root-owner-group", "-Zxz", "--build", root, output])


def appimage_runtime(architecture):
    name, digest = RUNTIMES[architecture]
    url = f"{RUNTIME_URL}/runtime-{name}"
    with urllib.request.urlopen(url, timeout=60, context=verified_context()) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError("The AppImage runtime does not match its pinned checksum")
    return data


def appimage(folder, output, metadata):
    runtime = appimage_runtime(metadata["architecture"])
    with tempfile.TemporaryDirectory(prefix="ReShiki AppImage ") as temporary:
        root = Path(temporary) / "AppDir"
        documents = stage(folder, root, metadata)
        shutil.copyfile(
            ROOT / "packaging/linux/appimage-runtime.txt", documents / "AppImage-runtime.txt"
        )
        set_modes(root)
        (root / "AppRun").symlink_to("usr/bin/reshiki")
        (root / "reshiki.desktop").symlink_to("usr/share/applications/reshiki.desktop")
        shutil.copyfile(ROOT / "assets/branding/exports/light/icon-256.png", root / "reshiki.png")
        (root / "reshiki.png").chmod(0o644)
        (root / ".DirIcon").symlink_to("reshiki.png")
        image = Path(temporary) / "image.squashfs"
        run(
            ["mksquashfs", root, image, "-root-owned", "-noappend", "-no-progress", "-quiet"]
            + ["-comp", "zstd", "-Xcompression-level", "19"]
        )
        with output.open("wb") as stream, image.open("rb") as contents:
            stream.write(runtime)
            shutil.copyfileobj(contents, stream)
    output.chmod(0o755)


def verify_contents(root, folder, metadata):
    """The package holds the application that passed the archive checks, and it runs."""
    binary = root / "usr/bin/reshiki"
    if binary.read_bytes() != (folder / "reshiki").read_bytes():
        raise ValueError("The package does not contain the verified application")
    if not (root / "usr/share/doc/reshiki/Licenses/THIRD-PARTY-NOTICES.txt").is_file():
        raise ValueError("The package has no third-party notices")
    if (binary.parent / "build.json").exists():
        raise ValueError("The in-app updater would try to replace this package")
    verify_payload(root)
    verify_binary(binary, "linux", metadata["architecture"])
    verify_inchi_worker(binary, metadata["inchi"]["version"])
    verify_xtb_worker(binary, metadata)
    verify_runtime(binary, root)
    verify_agent_api(binary, root)


def verify_debian_package(package, folder, metadata):
    def field(name):
        result = run(["dpkg-deb", "--field", package, name], capture_output=True, text=True)
        return result.stdout.strip()

    if field("Version") != debian_version(metadata["version"]):
        raise ValueError("Unexpected .deb version")
    if field("Architecture") != DEBIAN_ARCHITECTURES[metadata["architecture"]]:
        raise ValueError("Unexpected .deb architecture")
    with tempfile.TemporaryDirectory(prefix="ReShiki deb check ") as temporary:
        root = Path(temporary) / "root"
        run(["dpkg-deb", "--extract", package, root])
        verify_contents(root, folder, metadata)


def verify_appimage(package, folder, metadata):
    package = package.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="ReShiki AppImage check ") as temporary:
        run([package, "--appimage-extract"], cwd=temporary, stdout=subprocess.DEVNULL, timeout=120)
        verify_contents(Path(temporary) / "squashfs-root", folder, metadata)
        # Start the file itself too. Build containers have no FUSE, so let it unpack.
        environment = dict(
            os.environ,
            APPIMAGE_EXTRACT_AND_RUN="1",
            RESHIKI_DATA_DIR=str(Path(temporary) / "User data"),
        )
        name = run(
            [package, "--cli", "name", "--smiles", "CCC#N"],
            cwd=temporary,
            env=environment,
            capture_output=True,
            text=True,
            timeout=180,
        ).stdout
    if name.strip() != "propanenitrile":
        raise ValueError("The AppImage did not name propanenitrile")


def linux_packages(folder, output_dir):
    metadata = json.loads((folder / "build.json").read_text(encoding="utf-8"))
    if metadata["platform"] != "linux" or metadata["architecture"] not in DEBIAN_ARCHITECTURES:
        raise ValueError("A Linux x64 or ARM64 build is required")
    output_dir.mkdir(parents=True, exist_ok=True)
    outputs = []
    for suffix, build, verify in (
        (".deb", debian_package, verify_debian_package),
        (".AppImage", appimage, verify_appimage),
    ):
        output = output_dir / f"{folder.name}{suffix}"
        build(folder, output, metadata)
        verify(output, folder, metadata)
        checksum(output)
        outputs.append(output)
    return outputs
