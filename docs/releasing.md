# Release builds and code signing

See the [Code signing policy](code-signing-policy.md) for current platform signing
status. SignPath Open Source Code Signing access is approved; production Windows
signing remains inactive while the release certificate and its pin are pending.
Follow [SignPath setup](signpath-setup.md) to validate and activate it. Existing
Windows downloads remain unsigned. Production repository variables control stable
and nightly Windows signing separately; enabling one makes that publication path require
verified release-signed Windows packages.

Stable releases offer **Full ReShiki** and **[ReShiki Lite](settings.md#reshiki-lite)** as separate downloads.
Both editions have portable ZIPs for macOS (Apple Silicon and Intel) and Windows (x64 and ARM64), and tar.gz archives for Linux (x64 and ARM64).
Full also has signed macOS disk images, Windows setup programs, and a `.deb` and an AppImage for Linux.
Each package contains one Rust application executable. InChI and macOS clipboard and printing use isolated modes of that executable.
Drawing and chemistry work offline without Python, RDKit or uv.

Windows setup uses Inno Setup 6.7.3, downloaded with a pinned SHA-256 checksum. It installs per user, adds a Start menu shortcut, and offers a desktop shortcut and `.rsk` file association. Setup and uninstall preserve user data. CI installs twice to check upgrades, runs native chemistry, and checks uninstallation. Upgrades remove the old app-owned worker while preserving user drawings and caches.

The Linux packages are made by `scripts/linux_packages.py` from the same folder as the tar.gz archive, for x64 and ARM64. Both hold the executable, a launcher, icons, file types for `.rsk` and `.rsk3d`, and the license texts in `usr/share/doc/reshiki/`. The `.deb` asks for the glibc version its executable needs and for the window libraries ReShiki loads while it runs; `LIBRARIES` in the script lists them. The AppImage needs `mksquashfs` to build. It starts with the [AppImage runtime](https://github.com/AppImage/type2-runtime), downloaded with a pinned SHA-256 checksum; `packaging/linux/appimage-runtime.txt` has its license and goes into the AppImage. CI unpacks both, compares the executable with the verified one and runs native chemistry. Neither package has a `build.json` beside the executable, so the in-app updater leaves them alone.

The macOS disk image contains the signed app and an Applications shortcut, created as a zlib image (`UDZO`) and then converted to LZMA (`ULMO`), because creating an LZMA image straight from a folder can fail. On hosted runners the conversion has failed with "Resource temporarily unavailable", which `hdiutil` reports when it cannot lock an image file; what held the lock is not known. As a workaround each conversion attempt reads a fresh copy of the zlib image, and each `hdiutil` step is tried up to five times, waiting 5, 10, 20 and 40 seconds in between. The image is given an explicit size (the files' total length plus 10% and 32 MB), because `hdiutil`'s own estimate can be too small for the copy. Both the app and disk image are notarized and stapled. CI mounts the image, copies the app out, and verifies chemistry, its signature and Gatekeeper status.

Stable releases have 20 application downloads, 14 for Full and six for Lite.
Nightlies have 12 Full downloads and omit Intel Macs.
Both workflows publish the source archive, its `.sha256` file and `SHA256SUMS`.
The publisher verifies the filenames, checksums and signing status before it generates the download tables.
The stable release page has a separate **ReShiki Lite downloads** table with one link per target.
The generated release notes follow the tables.

Keep the homepage, README, and installation guide's primary download links pointed
at [the latest stable release](https://github.com/Ameyanagi/ReShiki/releases/latest).
Nightly publication uses `--prerelease --latest=false`; reserve GitHub's **Latest**
designation for stable releases. This designation does not reorder the all-releases
list, where newer nightlies can appear above stable. See [GitHub's release options](https://cli.github.com/manual/gh_release_create).
Link to the [nightly installation instructions](https://reshiki.com/guide/install/#nightly-builds)
as a secondary path for testers.

## xTB and corresponding source

Desktop release and nightly builds enable `xtb` on Windows, macOS and Linux.
Their executables contain axtb under LGPL-3.0-or-later. On Windows, the portable
ZIP and Inno Setup installer contain the same xTB-enabled application. A signed
release can be requested independently. Unsigned builds also run calculations.
Archive verification exercises the packaged worker on a water molecule.
The [xTB licensing guide](xtb-licensing.md) describes the notices and source terms.

Each release publishes `reshiki-<version>-source.tar.gz` and its `.sha256` on the
same release page as the applications, with the source archive also listed in
`SHA256SUMS`. It contains ReShiki's tracked release sources, the pinned axtb source,
vendored Cargo dependencies, file hashes and `BUILD-WITH-XTB.md` with offline
rebuild instructions, including how to use a modified axtb. With an empty
`CARGO_HOME`, the source job checks the shipped sources and tests a rebuild with
a modified axtb offline before publication. Nightly archives use the same unique
version as their applications. Each archive is published in the same release as
its applications, so it stays exactly as long as they do: permanently for tagged
releases, and until the nightly release itself is deleted for nightlies. Prune
nightlies only by deleting whole releases (`gh release delete`), never single
assets; see [xTB licensing](xtb-licensing.md#corresponding-source).

The source archive supports building and testing the application. Building the
website requires the full repository because the archive excludes `docs/images/`
assets used by the website.

Build and check the source archive locally.

```sh
uv run --no-project --python 3.12 python scripts/xtb_source_archive.py build --output dist/releases
uv run --no-project --python 3.12 python scripts/xtb_source_archive.py check dist/releases/reshiki-<version>-source.tar.gz
```

## Test a build

Open development pull requests against `main`, the default and development
branch. Tag tested commits on `main` for stable releases.

The **Nightly builds** workflow builds `main` daily at 18:37 UTC (03:37 JST), or on
manual dispatch with `main` selected. Each successful run publishes a downloadable
GitHub prerelease with 12 application downloads, the source archive, its
checksum sidecar and `SHA256SUMS`: a signed and notarized macOS
DMG/ZIP for Apple Silicon, Windows setup/ZIP for both architectures, and
a Linux archive, `.deb` and AppImage for both architectures. Nightlies are not built for Intel Macs,
whose build kept reaching the job's time limit; stable releases still include
them. Nightlies reuse the stable installer,
Developer ID signing, notarization and extracted-application verification paths. The complete
live reference suite remains a stable-release requirement; nightly package checks
do not replace it.

Each nightly has a unique `VERSION-nightly.YYYYMMDD.RUN_ID.ATTEMPT` package version,
embedded in the executable and recorded with its source commit in `build.json`.
Build and signing jobs stamp the same version into their temporary Cargo manifest
and lockfile, so archive provenance must match before signing. Numeric macOS
`CFBundleVersion`/`CFBundleShortVersionString` and Windows setup `VersionInfoVersion`
retain the three-component base version. The full nightly identifier is retained in
the executable, `build.json`, macOS `ReShikiPackageVersion`, and Windows setup display
and text-version fields. GitHub's large run ID is never put in a Windows 16-bit
version component. See [Apple bundle versions](https://developer.apple.com/documentation/bundleresources/information-property-list/cfbundleversion),
[Apple display versions](https://developer.apple.com/documentation/bundleresources/information-property-list/cfbundleshortversionstring),
and [Inno Setup version fields](https://jrsoftware.org/ishelp/topic_setup_versioninfoversion.htm).

The workflow stamps only its temporary checkout. Published nightly tags start with
`nightly-`, so they do not trigger the stable `v*` release workflow. Prereleases are
excluded from the stable updater. Keep the stable installation and test with copies
of drawings. Windows packages are unsigned unless `SIGNPATH_NIGHTLY_ENABLED=true`;
Linux packages remain unsigned. Installers replace the
existing installation; use a portable archive in a separate folder to retain Stable.
Older nightlies published before this installer workflow contain unsigned archives.

After a manual nightly-version test-signing run passes, enable
`SIGNPATH_NIGHTLY_TEST_ENABLED=true` to retain internal test-signed Windows
nightly artifacts. The same five-target build supplies both the public unsigned
Windows packages and the input for four test-policy requests: application and
setup for x64 and ARM64. Completed test packages are workflow artifacts named
`test-signed-windows-x64` and `test-signed-windows-arm64`; the public release
continues to publish unsigned Windows downloads with matching notes and checksums.
Keep the production switches disabled while the release certificate is pending.
If `SIGNPATH_NIGHTLY_ENABLED=true`, release signing takes precedence over this
internal test mode. See [internal test-signed nightlies](signpath-setup.md#run-internal-test-signed-nightlies).

```sh
gh workflow run nightly.yml --ref main
```

GitHub schedules run from the repository's default branch, `main`.
The workflow publishes only runs from `main` and only
after all five package jobs, the macOS signing job, and any enabled Windows
signing jobs pass. Signing failures
prevent publication; there is no unsigned macOS fallback, or unsigned Windows
fallback when production nightly Windows signing is enabled. An enabled internal
test-signing job must also pass before the nightly publishes. Standard build runners do not establish hardware
GPU performance: use the [Windows renderer checks](windows.md#release-performance-and-debugging)
on the test machine and record its adapter separately.

For an individual PR, run **Actions → Release builds → Run workflow** on its
feature branch to produce unsigned test artifacts without publishing. Enable
**Sign and notarize macOS test packages** on `main` to exercise the Apple signing
path after configuring credentials. Use `sign_windows=true` with
`windows_signing_policy=test-signing` to exercise Windows signing internally;
release-policy validation must run from `main` or an eligible release tag.
Test-signed Windows artifacts are never published. The
[SignPath setup guide](signpath-setup.md#validate-with-the-test-policy) describes
the credentials, certificate pins and approval sequence.

```sh
gh workflow run release.yml --ref YOUR_FEATURE_BRANCH
# Exercise nightly versioning and installers before merging the PR:
gh workflow run release.yml --ref YOUR_FEATURE_BRANCH -f nightly=true
# Includes Developer ID and Apple notarization checks:
gh workflow run release.yml --ref main -f sign_macos=true
# Internal Windows signing and installer validation; does not publish:
gh workflow run release.yml --ref main -f sign_windows=true -f windows_signing_policy=test-signing
```

Each archive is extracted into a temporary directory with spaces outside the checkout. Two launches must return the expected ethanol formula and SMILES with an empty executable search path and unavailable Python/uv overrides. Packages must contain no Python worker or interpreter and create no chemistry environment. The relocated app must relaunch itself for InChI work; packages with companion executables are rejected. macOS signatures are checked again afterward. Record graphical acceptance separately.

For Lite, a separate build on each of the six runners excludes Full's GPU renderer and calculation engines.
The workflow extracts each `reshiki-lite-VERSION-PLATFORM-ARCH` archive, checks the edition and architecture, tests chemical naming and InChI, and confirms that geometry, xTB and MCP are unavailable.
Each macOS Lite app goes through Developer ID signing and notarization before the final ZIP is verified.

Each extracted Full archive, installed Windows copy and macOS disk-image copy also runs the experimental headless agent API from the same sanitized environment, with `scripts/agent_api_client.py` as an independent standard-library MCP client. `reshiki --mcp` must answer `server/discover` within 5 seconds (a warning above 2) with the 2026-07-28 revision and an experimental title, list the final tool catalog, analyze ethanol with its InChI, render a PNG and save only inside its granted `Out` folder. Escaping and `.exe` paths, a cancelled render, a malformed notification and an unsupported revision must get the documented answers, and the 2025-11-25 and 2025-06-18 handshakes must work in their own processes. On Unix the server also starts through a symlink. At the end of input it must exit 0 within 10 seconds (20 on Windows ARM64) with stdout closed. Every stdout line must be JSON-RPC, stderr must say experimental and never report a panic, only `Out` may change, the server must own no listening TCP socket (or the check reports `unavailable` when `lsof`, `ss` or `netstat` is missing), and no process from the package may remain. `reshiki --cli` must convert, analyze and print help, and an unknown command must exit 2 instead of opening the GUI. Signed macOS archives repeat the server start from a quarantined copy of the app, which must answer within 20 seconds. Windows setup is also rerun over a running `reshiki.exe --mcp`: it passes when setup closes the server and upgrades, or fails nonzero with the old installation intact, and the log records which; a setup still running after 5 minutes fails.

Extracted macOS archives and installed disk-image copies also run the actual application with its clipboard and print worker flags. Malformed, empty-write, missing-snapshot and oversized requests must return the expected errors without changing the clipboard or opening a print dialog. Private-pasteboard round trips and Save-to-PDF coordinate tests separately verify native behavior.

Before the native-runtime cutover, the [2026-09-20 release validation](https://github.com/Ameyanagi/ReShiki/actions/runs/35510386732) passed all five package checks, including native ARM Windows/Linux applications, fresh chemistry setup, and offline reuse. Apple Silicon also passed Developer ID signing, notarization, stapling, and Gatekeeper assessment. This manual run did not publish a release.

Each release has a validation record, `docs/changes/release-<version>-validation.md`, with the release preparation, the checks run on it and its publication. The release notes link to it, and their **Build and verification** details go there, not in the notes. The newest record covers [0.19.0](changes/release-0.19.0-validation.md). [Earlier validation records](https://github.com/Ameyanagi/ReShiki/tree/main/docs/changes)

## Publish a version

1. Update the application and workspace versions in `Cargo.toml`, the corresponding entries in `Cargo.lock`, and the app version in the [agent API version table](agent-api.md#versioning). Update the `reshiki-xtb==<version>` pin in `crates/python/pyproject.toml` to the PEP 440 form of the workspace version (`0.17.1-rc.1` becomes `0.17.1rc1`), then run `uv lock --project crates/python` to update its lockfile. Update the corresponding-source release link in `crates/python-xtb/README.md` to the new Cargo version. Repository tests check both values. Record the release changes. Run `uv run --locked python scripts/assemble_changelog.py --release 0.16.0` (with the new version): it appends the [release-note fragments](changes/unreleased/README.md) to `docs/changes-0.16.md` by section, adds their `credit` lines to `docs/contributors.md` and deletes the fragments. Then edit the notes into the [release notes template](writing-style.md#release-notes), move their **Developer** items into the release validation record, and point `docs/changes-unreleased.md` at them. If the website color reference is marked as Nightly, set `NIGHTLY` to `false` in `examples/theme_colors.rs`, regenerate it as the [theme guide](../presets/themes/README.md) describes, and remove the Nightly note from `website/src/content/docs/guide/color-palettes.mdx`.
2. Run the checks and a manual release build. Review the resulting packages.
3. In the release build, run Clean up from the toolbar and close its ▾ menu with Esc, and close 3D preview, atom label, Name import preview, Structure import, reaction mapping proposal, cycle layout review and assistant review with Enter and separately with Esc (use Apply/Discard buttons where those keys are unavailable). After each close, Delete or Cmd+Z must act on the drawing without a click. Make catalytic cycle and Clean up ▾ → Clean up cycle must apply immediately as one Undo step and return the keys to the drawing. The automated `review_close_returns_focus_*` tests cover the keyboard paths except assistant review; local assistant button clicks are covered, but check live proposals manually.
4. A version tag publishes `reshiki-xtb` before `reshiki`, so `pip install "reshiki[xtb]"` resolves once the tag's run finishes. A manual `pypi_only` run publishes only `reshiki`; its `xtb` extra resolves after that version's tag has published `reshiki-xtb`.
5. Merge the release preparation pull request to `main`, then create and push a matching tag on its tested commit, for example `v0.16.0` for version `0.16.0`.

```sh
git tag -a v0.16.0 -m "ReShiki 0.16.0"
git push origin v0.16.0
```

A `v*` tag triggers builds. A mismatched version or a tagged commit outside `main` fails before packaging. The macOS archive must be signed, notarized, stapled and verified before the release publishes; missing credentials fail the job instead of silently publishing an unsigned macOS download. Both editions on all six targets and the complete live reference tests on macOS ARM64, Linux x64, and Windows x64 must pass before publication. With `SIGNPATH_ENABLED=true`, both Windows applications and the Full setup program must also pass release-signature verification before publication; missing credentials, approval, or signature verification fail the release. Until activation, Windows packages are unsigned. Linux packages remain unsigned. Tags containing a prerelease suffix create a GitHub prerelease. Manual **Release builds** runs never publish a release; **Nightly builds** runs publish prereleases from `main`.

After a release publishes, the **web_demo** job builds the browser editor with `scripts/build_wasm.sh`, packages it with `scripts/package_web_demo.sh --previous` and the published archive, replaces `reshiki-web-demo.tar.gz` on the `web-demo` prerelease, and runs the **Documentation** workflow. It leaves the asset alone when the published demo's `demo/VERSION` is newer. The Documentation workflow copies the asset into the site at [reshiki.com/demo](https://reshiki.com/demo/). Without that release the site builds without a demo. To publish the demo by hand:

```sh
gh release download web-demo -p reshiki-web-demo.tar.gz -D build/published
scripts/build_wasm.sh && scripts/package_web_demo.sh --previous build/published/reshiki-web-demo.tar.gz
gh release create web-demo --prerelease --latest=false --title "Browser editor demo" --notes "The browser editor at https://reshiki.com/demo/."
gh release upload web-demo dist/reshiki-web-demo.tar.gz --clobber
gh workflow run docs.yml --ref main
```

Skip the download and `--previous` for the first demo, and `gh release create` when the `web-demo` release exists.

The packaged demo names its JavaScript and WebAssembly by content hash (`src/editor.<hash>.js`, `dist/editor/reshiki_bg.<hash>.wasm` and so on), and only `index.html` keeps a fixed name, so a page always loads the JavaScript and WebAssembly from one build. `--previous` also keeps the files the published demo's `index.html` loads, because a page cached for up to 10 minutes before a release still asks for them; files from older releases drop out. A returning visitor who kept only the 2D editor can open a cached page whose worker has dropped out. Its tools then fail online until the update installs and every demo tab closes. Visitors who kept all tools are not affected. The packager also writes the build ID to `data-demo-build` in `index.html`, so the service worker saves only the page from its own release. GitHub Pages serves every file with `Cache-Control: max-age=600` and cannot set headers, and Cloudflare does not cache `.wasm` at the edge by default. To cache the hashed files for a year, add a Cloudflare Cache Rule on the reshiki.com zone:

- **When:** `starts_with(http.request.uri.path, "/demo/src/") or starts_with(http.request.uri.path, "/demo/dist/")`
- **Then:** Eligible for cache; Edge TTL: ignore cache-control header, 1 year; Browser TTL: override origin, 1 year.

Leave `/demo/` and `/demo/index.html` out of the rule, so a release reaches visitors within the 10-minute default.

The **npm** job then publishes the two browser packages, the editor `@ameyanagi/reshiki` (`packages/editor`) and the headless library `@ameyanagi/reshiki-headless` (`packages/headless`), from the build the **web_demo** job tested, so the WebAssembly is built only once. It runs the unit tests for all three packages, including the optional xTB provider. For a tagged release, it takes the editor and headless versions from `Cargo.toml` and publishes them with `npm publish --provenance`. For example, tag `v0.13.1` publishes version `0.13.1`. The version in each `package.json` is a placeholder. Stable versions get the `latest` dist-tag. Prerelease tags such as `v0.13.1-rc.1` get `next`. If either package already has a newer version on `next` or `latest`, both older prereleases get `release-<version>` instead. A stable version older than the current `latest` gets `release-<major.minor>`. Nightly builds never publish to npm. A version already on npm is skipped, so rerunning a release is safe. On a tagged release or an `npm_only` run, the job records a notice and skips a package if the credential is missing or refused. A browser preview fails in that case so you can retry the upload. See [Configure npm publishing](#configure-npm-publishing).

The **pypi** job publishes the Python package `reshiki` (`crates/python`) after the GitHub release. The reusable **Python wheels** workflow (`python-wheels.yml`) builds abi3 wheels for all six targets: manylinux2014 x64 and ARM64, macOS ARM64 and Intel, and Windows x64 and ARM64. It runs the Python tests against the built wheel on Linux x64, Linux ARM64, macOS ARM64 and Windows x64; the tests' RDKit has no Intel macOS or Windows ARM64 wheel. The wheel version is the app's version from `Cargo.toml`, which maturin writes in PEP 440 form, so `v0.13.1` publishes `0.13.1` and `v0.13.1-rc.1` publishes `0.13.1rc1`. pip and uv skip prereleases unless asked for one. There is no sdist: the package compiles assets, presets and vendored crates from the repository root, which a maturin source distribution cannot include. Nightly builds never publish to PyPI, and files already on PyPI are skipped, so rerunning a release is safe. Pull requests that change `crates/python` or that workflow build and test the same wheels without publishing. See [Configure PyPI publishing](#configure-pypi-publishing).

That workflow also builds the separate LGPL `reshiki-xtb` engine wheels for macOS
ARM64 and Intel, Linux x64 and ARM64, and Windows x64 and ARM64. The macOS rows follow the same PR rules
as the base wheels. Both packages require macOS 14 or later. On testable targets,
CI installs the matching base and engine wheels from a local wheelhouse with
`--no-index --find-links dist`, checks that
the worker is executable, and runs the calculation and file tests. The base wheel
tests use only the `excel` and `pandas` extras, so they do not build the engine.
The **pypi_xtb** job publishes `reshiki-xtb` to PyPI, but only from a version
tag: after the tag's GitHub release has published the corresponding source that
each engine wheel's notices link to. It checks those links and the wheel
metadata before uploading. The **pypi** job then publishes the base `reshiki`
wheels, so the `xtb` extra resolves. A manual `pypi_only` run never publishes
`reshiki-xtb`, because it has no release with the corresponding source.

Package staging uses `build/release-bundles`, outside Cargo’s `target` directory, so cache pruning cannot traverse bundled dependency license sources.

Packaging and macOS signing use Python's standard library. Windows signing uses
the SignPath GitHub action and a PowerShell verification helper. Intel macOS runs packaging, clipboard and print checks, extracted-application verification, and a naming smoke test using the built application. The pinned RDKit reference has no Intel macOS wheel. Full live RDKit comparisons remain required on macOS ARM64, Windows x64 and Linux x64 before any package is published.

Reference/source HTTPS downloads use the locked certifi bundle; offline
packaging/signing remain standard-library only. JavaScript actions use the
runner's embedded Node independently of `setup-node`, so that runtime must be
patched. The [dated security review](changes/security-dependency-audit.md)
records fixed versions and accepted exceptions.

Both Mac builds use the fixed abbreviation drawing coordinates recorded on Apple Silicon. The release reference suite validates abbreviation layouts on supported targets. The updater selects a separate DMG for each Mac architecture.

## Publish a browser preview

To update [the demo](https://reshiki.com/demo/) and all three npm packages between desktop releases, run **Release builds** on `main` with only `web_preview` selected.

```sh
gh workflow run release.yml --ref main -f web_preview=true
```

The workflow stamps a prerelease in the build checkout. For example, `0.18.0` becomes `0.18.1-0.web.<run-id>`. This sorts after the current stable version and before `0.18.1-rc.1`. A preview of `0.18.1-rc.1` becomes `0.18.1-rc.1.web.<run-id>`, so `0.18.1-rc.2` can replace it. The workflow tests the editor, its worker and the headless library together. It reuses those builds for the demo and npm. The workflow leaves npm’s `latest` tag in place and skips desktop builds, signing and Python uploads. Scheduled nightly builds keep their usual behavior.

Only a web preview builds and publishes `@ameyanagi/reshiki-xtb`. Stable
releases and `npm_only` publish the editor and headless packages without
the engine. Keep the versioned source archive and checksum on the
`web-demo` release for every published worker. Open `dist/NOTICE.txt` in
the xTB tarball or resolve `@ameyanagi/reshiki-xtb/NOTICE.txt` after
installation. Check that its source link points to an archive containing
`BUILD-WITH-XTB.md` and `packages/xtb/src/worker.js`.

Wait for **Release builds** and the **Documentation** deployment it starts.
Compare [the live version](https://reshiki.com/demo/VERSION) with all three
package versions.

```sh
npm view @ameyanagi/reshiki-xtb@next version
npm view @ameyanagi/reshiki-headless@next version
npm view @ameyanagi/reshiki@next version
```

If an upload fails, rerun the failed job. The job reuses the original build
and run ID and skips published versions. It uploads xTB first so consumers can
install the new engine before the headless package drops its old browser
entry. If the demo archive has changed or a newer version has reached any
package, the retry skips the whole set. Retry the most recent preview in that
case.

## Configure npm publishing

The **npm** job runs in the `npm` GitHub environment, which GitHub creates on its first run. It publishes with npm trusted publishing (OIDC) when the repository variable `NPM_TRUSTED_PUBLISHING` is `true`, and otherwise with the `NPM_TOKEN` secret. The npm account `ameyanagi` owns the `@ameyanagi` scope.

npm can only add a trusted publisher to a package that already exists, so the first version of each package is published with a token, and every later one through trusted publishing. With trusted publishing on, the job still uses `NPM_TOKEN`, when it is set, for a package npm does not have yet. The editor and headless packages already have trusted publishers.

For the first `@ameyanagi/reshiki-xtb` upload, use the first-publish credential
below with `web_preview`. The `npm_only` run and the manual stable command below
are for the editor and headless packages only. If the first preview upload
fails, check the credential and rerun the npm job for that preview. After
publication configure a trusted publisher for the new package as in step 2.

1. **First publish, with a token.** Create a [granular access token](https://docs.npmjs.com/creating-and-viewing-access-tokens) with **Packages and scopes: Read and write**, for all packages or the `@ameyanagi` scope, and a short expiry. Add it as the repository (or `npm` environment) secret `NPM_TOKEN`. Then publish main's version without a new tag:

   ```sh
   gh workflow run release.yml --ref main -f npm_only=true
   gh run watch "$(gh run list --workflow release.yml --limit 1 --json databaseId -q '.[0].databaseId')"
   ```

   `npm_only` skips every build, signing, GitHub release and demo job. The npm job builds and tests the packages, then publishes the version in `Cargo.toml` on main. The next `v*` tag also uses the token while it is set. If npm refuses the token, the job ends with a notice: npm is restricting tokens that bypass two-factor authentication for direct publishing. In that case, publish the first version by hand from a checkout of main, with two-factor authentication (shown for the editor; use `packages/headless` for the headless package):

   ```sh
   scripts/build_wasm.sh --test
   cd packages/editor
   bun pm pkg set version="$(awk -F '"' '/^version = / { print $2; exit }' ../../Cargo.toml)"
   npm login
   npm publish --access public
   git checkout package.json
   ```

2. **Add the trusted publisher.** For each package, open **npmjs.com → Packages**, select the package, open **Settings → Trusted publishing**, choose **GitHub Actions** and enter:

   | Field                   | Value         |
   | ----------------------- | ------------- |
   | Organization or user    | `Ameyanagi`   |
   | Repository              | `ReShiki`     |
   | Workflow filename       | `release.yml` |
   | Environment name        | `npm`         |
   | Allow direct publishing | on            |

   Then set the repository variable `NPM_TRUSTED_PUBLISHING` to `true` (**Settings → Secrets and variables → Actions → Variables**). From then on the job uses OIDC (`id-token: write`, npm 11.5.1 or later from Node 24, provenance included) and uses `NPM_TOKEN` only for a package npm does not have yet. npm expires a new trusted publisher that has not published within 2 days. If yours expired before a release, delete it and add it again.

3. **Delete the token.** Once a version has published through trusted publishing, delete the `NPM_TOKEN` secret and revoke the token on npmjs.com. Under each package's **Settings → Publishing access**, choose to require two-factor authentication and disallow tokens. Trusted publishing keeps working.

After that, every version tag publishes to npm with no further steps.

## Configure PyPI publishing

The **pypi** job publishes with [PyPI trusted publishing](https://docs.pypi.org/trusted-publishers/) (OIDC) from the `pypi` GitHub environment, which GitHub creates on its first run. It needs no token or secret. The project's trusted publisher on pypi.org uses:

| Field             | Value         |
| ----------------- | ------------- |
| PyPI project name | `reshiki`     |
| Owner             | `Ameyanagi`   |
| Repository name   | `ReShiki`     |
| Workflow name     | `release.yml` |
| Environment name  | `pypi`        |

The **pypi_xtb** job uses a second trusted publisher with the PyPI project name `reshiki-xtb` and the environment name `pypi-xtb`; the owner, repository and workflow are the same. Until its first upload, it is a pending publisher on the account that owns `reshiki` (**Your account → Publishing**). The separate environment matters: PyPI matches a pending publisher before an existing one, so with a shared environment a `pypi_only` run would create an empty `reshiki-xtb` project and fail its own upload.

PyPI has every release since 0.14.0, and each version tag publishes like any release. Each version must match its tag's code, so the manual `pypi_only` run refuses to publish when `v<version>` is already tagged at another commit: once `v0.16.0` is tagged, later main commits cannot publish as 0.16.0. A `pypi_only` run is for publishing right after a version bump on main, before that version is tagged:

```sh
gh workflow run release.yml --ref main -f pypi_only=true
gh run watch "$(gh run list --workflow release.yml --limit 1 --json databaseId -q '.[0].databaseId')"
```

`pypi_only` runs only on main and skips every app build, signing, GitHub release, demo and npm job. It builds and tests the wheels, then publishes the version in `Cargo.toml` on main. To retry a tag's failed upload, rerun the failed jobs of that tag's run instead.

To try the publishing path on [TestPyPI](https://test.pypi.org/) first, add a pending publisher there with the same values, then run with `-f pypi_only=true -f pypi_repository=testpypi`. TestPyPI is a sandbox, so the version check is skipped there. It keeps the first upload of each version, and later runs skip it.

After the first release, protect the `pypi` environment if publishing should wait for an approval (**Settings → Environments → pypi → Required reviewers**), and install with `uv add reshiki` or `pip install reshiki`.

## Configure macOS signing

Use a **Developer ID Application** certificate with its private key exported as a password-protected `.p12`. A development certificate cannot replace it. An existing Developer ID Application certificate can sign multiple apps from the same team.

The Nightly workflow calls the reusable release workflow with `secrets: inherit`.
Keep this explicit even though the signing jobs select `environment: macos-signing`:
without inheritance, environment variables can resolve while environment secrets
remain empty in the called workflow. See [GitHub's reusable-secret documentation](https://docs.github.com/en/actions/how-tos/reuse-automations/reuse-workflows#using-inputs-and-secrets-in-a-reusable-workflow)
and the matching [runner issue](https://github.com/actions/runner/issues/4453).
Signing and publication must still fail when credentials are unavailable.

The `macos-signing` GitHub environment contains:

| Type     | Name                           | Purpose                                    |
| -------- | ------------------------------ | ------------------------------------------ |
| Secret   | `MACOS_CERTIFICATE_P12_BASE64` | Base64-encoded certificate and private key |
| Secret   | `MACOS_CERTIFICATE_PASSWORD`   | Certificate export password                |
| Secret   | `APPLE_ID`                     | Apple account for notarization             |
| Secret   | `APPLE_APP_SPECIFIC_PASSWORD`  | App-specific password for that account     |
| Variable | `APPLE_TEAM_ID`                | Developer team ID                          |
| Variable | `MACOS_SIGNING_IDENTITY`       | Full Developer ID Application identity     |

Authenticate with `gh auth login`. To configure an exported certificate and notarization credentials locally:

```sh
python3 scripts/configure_macos_signing.py --certificate /path/to/developer-id.p12
```

The script prompts for the certificate password, team, identity and notarization credentials. Password entry is hidden. Credentials are sent to GitHub through standard input; they are never written into tracked files or printed. To add or rotate only the Apple account credentials after the certificate is configured:

```sh
python3 scripts/configure_macos_signing.py
```

Create an app-specific password at [Apple Account](https://account.apple.com/). Do not use your normal account password. GitHub secrets cannot be read back or copied directly from another repository. Keep the original encrypted certificate and password in your secure credential store.

The configuration script limits the environment to main and `v*` tags. Signing jobs are separate from compilation and use a temporary keychain that is removed afterward. The application executable and app bundle are signed with Hardened Runtime and a timestamp. Signing verifies the input archive's checksum and commit before submitting to Apple. The final extracted app must pass signature, stapling, Gatekeeper and chemistry checks.

Setup references: [Apple notarization](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) and [GitHub certificate guidance](https://docs.github.com/en/actions/how-tos/deploy/deploy-to-third-party-platforms/sign-xcode-applications).

## Configure Windows signing

Follow [SignPath setup](signpath-setup.md) to register the checked-in artifact
configurations, configure the `windows-signing` environment and certificate pins,
validate the test policy, then validate the issued Foundation release certificate
with manual approvals. Keep `SIGNPATH_ENABLED` and `SIGNPATH_NIGHTLY_ENABLED`
disabled until their respective production checks pass.
Keep `SIGNPATH_NIGHTLY_TEST_ENABLED=false` until both architectures pass a manual
nightly-version test-policy run, then enable it separately for internal nightly
workflow artifacts. It does not activate public Windows signatures.

Before signing a stable release, register the `windows-lite-app` configuration and test it on both architectures.
Lite signs `reshiki-lite.exe` and verifies the final portable ZIP. Only Full builds an installer.

For each architecture, Full signing starts from the qualified portable archive,
verifies its checksum and provenance, and signs `reshiki.exe`. The workflow builds
the portable ZIP and Inno installer from that same signed application, signs the
final setup executable, repeats package and installer checks, then generates the
final checksum sidecars. The portable ZIP is a container for the signed app; it
does not receive its own Authenticode signature. The Inno-generated uninstaller
remains unsigned. Publication uses checksums of the final signed packages in
`SHA256SUMS`.

Production uses only `release-signing`, with separate manual application and setup
approvals for x64 and ARM64. Internal `test-signing` requests use a pinned untrusted
certificate and cannot enter public stable or nightly releases. Nightly production
signing is separately enabled because it requires approvals for each daily build.

## Build locally

```sh
python3 scripts/build_release.py --installer
```

Cargo builds the application and its InChI worker from the locked dependency graph. No separate C InChI source download, Swift compiler step or companion executable is needed. For an offline build, populate Cargo's cache first and set `CARGO_NET_OFFLINE=true`. Developers can still select a test-only worker with an absolute `RESHIKI_INCHI_HELPER` path; packaged runtime verification removes that override.

Packaging checks the application's selected CPU architecture, including ARM64 on Windows and Linux, and verifies that each portable archive contains exactly one executable. Python is used for build scripts and optional reference tests only; it is not copied into packages. License packaging retains four project files and one `THIRD-PARTY-NOTICES.txt`, with full source/dependency texts and indexed attribution. Windows upgrades remove only the former app-owned worker and expanded license layout.

Build runners are macOS 15 on Apple Silicon and Intel, Windows Server 2022 x64, Windows 11 ARM, Ubuntu 22.04 x64, and Ubuntu 24.04 ARM. Pass `--target` to `scripts/build_release.py` to select the explicit Rust target; package names derive from that target, including when packaging Python uses a different architecture.

Build on the target operating system with Rust 1.99.1, a C/C++ compiler and Python 3.12. On Windows, use `python` instead of `python3`. Archives are written to `dist/releases/`.

`scripts/build_release.py` uses Cargo's `dist` profile and writes to
`target/<target>/dist/`. On Linux and Windows (x64 and ARM64) and Apple
Silicon, Full uses ThinLTO, 16 codegen units and optimization level 3 for
runtime speed. The Windows package checks use the same profile as releases.
[Lite](development.md#build-reshiki-lite) uses a separate profile that
prioritizes a smaller executable. On Apple Silicon, both editions pass
`-Wl,-O1` to Apple's linker to reduce executable size after Rust optimization.

On those five targets, both desktop packaging scripts default to two
Cargo jobs to limit memory use. Set `CARGO_BUILD_JOBS` to change the limit.
For a direct Cargo build on one of these hosts, run

```sh
cargo build --locked --profile dist --jobs 2 --features xtb --bin reshiki
```

Intel Mac packaging keeps the existing Full settings of 16 codegen units,
`lto=false` and optimization level 3 to stay within its build time budget.
The source archive lists the platform-specific environment variables for
offline rebuilds, including the macOS deployment target and Windows CRT.

The Nix flake uses `dist` on Linux and Apple Silicon. It caps Cargo at two
jobs and respects a lower Nix core limit. The flake builds the default
features, which exclude xTB.

Shipped executables carry no symbols. Published builds keep line tables in a separate symbol file for crash reports: `reshiki.dSYM` on macOS, `reshiki.pdb` on Windows and `reshiki.debug` on Linux, next to the binary in `target/<target>/dist/`. The Release builds workflow uploads them as the `symbols-<platform>` workflow artifact, not as a release download. Cargo strips macOS builds itself. In CI, Windows builds are not stripped, because the MSVC linker then writes no PDB, and `scripts/build_release.py` splits the Linux symbols off with `objcopy`. The Python wheel is stripped too. Never set `panic = "abort"`: the app recovers from panics.

On macOS, run `python3 scripts/build_macos_app.py` for a development app. Add `--portable --release` for an optimized bundle in `dist/ReShiki.app`. Add `--xtb` to either command to include native xTB and the Metal and CPU MLIP engines. Both forms include one executable, the icon, license notices and an ad-hoc signature. Release signing replaces that signature.

Install Inno Setup 6.7.3 for local Windows installer builds, or set `RESHIKI_ISCC` to its `ISCC.exe`. Installer verification installs and uninstalls the app, so run it in a disposable Windows account or CI runner. Omit `--installer` to build only a portable archive.

## In-app version checks

ReShiki defaults to **Stable** and saves a **Stable / Nightly** choice in the existing update window. Stable queries GitHub’s latest stable release. Nightly searches published prereleases whose tags match `nightly-<base>-nightly.<date>.<run>.<attempt>`; drafts and unrelated prereleases are excluded. Successful checks are cached separately for each channel for 24 hours; failures for one hour. Manual checks and channel changes bypass the cache, and outdated in-flight results cannot replace the current channel’s result.

Within a channel, semantic version comparison offers only newer builds. Switching between an installed stable and nightly version offers the selected channel’s release even if its semantic version is lower, including returning from a nightly to the latest stable. The automatic-check preference retains its older Boolean file format so returning to an older stable build preserves an opt-out.

**Release notes** opens the selected release page. Stable **Update and restart** downloads and verifies a matching package, waits for unsaved work and pending assistant/input state to be resolved, then installs and restarts. Nightly **Download nightly ↗** opens the matching DMG or Windows setup in the browser when that asset is published, falling back to the portable ZIP or Linux tar.gz for older nightlies. Installation remains manual; **Release notes** includes both installer and portable choices. Nightlies cannot enter the automatic stable installer. Automatic checks never install without a click. No signing credentials or drawing data are used by the update check. See the [installation and update guide](https://reshiki.com/guide/install/).
