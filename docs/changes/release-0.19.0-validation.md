# ReShiki 0.19.0 release validation

[Release notes](../changes-0.19.md) · [Release workflow](https://github.com/Ameyanagi/ReShiki/actions/workflows/release.yml) · [Publishing procedure](../releasing.md)

## Preparation

The changelog assembler validated 132 change records. The [release notes](../changes-0.19.md) group user-visible changes by task. The [contributor list](../contributors.md) credits the changes and suggestions recorded in the fragments.

Cargo reports 0.19.0 for Full, Lite, the Python bindings, the ML potentials, xTB jobs, the xTB worker and the browser xTB package. The stable tag check accepts `v0.19.0`. The Python extra requests `reshiki-xtb==0.19.0` and the engine package points to the matching source release.

The local release tests covered package metadata and file lists, Python dependencies and wheel notices, source archives and the distinction between stable and nightly builds. All 129 tests passed. The Python reference suite passed 208 tests, including checks for ligand order, axial geometry and the file version of coordination drawings. A separate minimal environment without Pillow passed 59 tests for chemistry and picture transport.

All ten CLI reference tests passed. They checked the app and document versions, command descriptions, usage examples and API reference. The documentation build checked 130 pages and verified 23,827 links and assets, including the 427 examples linked from the release notes.

## Desktop packages

The [0.19.0 package rehearsal](https://github.com/Ameyanagi/ReShiki/actions/runs/52446987062) built all twelve desktop packages and rebuilt the source archive offline at `a960e8955`. The checksums matched for ten Full downloads, six Lite downloads and the source archive. This run checked the new version numbers before the final reaction import and Assistant focus fixes. It did not sign or publish any packages.

The [unsigned package rehearsal](https://github.com/Ameyanagi/ReShiki/actions/runs/52431201294) on the [Lite downloads branch](https://github.com/Ameyanagi/ReShiki/pull/1862) used commit `e7d5a1128`, before the version bump. All six Full builds, all six Lite builds and the offline source rebuild passed. Each runner extracted its archive and ran the chemistry checks twice without Python, uv or access to the checkout. The Lite checks confirmed that the xTB engine was absent.

Separate inspection of all six Lite archives checked the SHA-256 files, build commit, CPU architecture, edition, executable, instructions and licenses. The publication checks rejected unsigned Mac archives and rejected unsigned Windows archives when the test required signed packages. The Mac test build also reopened editable PNGs of phenol, aspirin, a platinum complex, Fe(acac)₃ and ferrocene and exported SVGs. The drawings kept the formal charges and donor bonds when their charge labels were hidden.

The version tag runs the build again. [Tagged workflow runs](https://github.com/Ameyanagi/ReShiki/actions/workflows/release.yml?query=branch%3Av0.19.0) record the live reference comparisons, Mac signing and notarization, and publishing jobs. The [release page](https://github.com/Ameyanagi/ReShiki/releases/tag/v0.19.0) lists ten Full downloads, six Lite archives and the corresponding source archive. Use its `SHA256SUMS` to check the files.

## Developer changes

- Full and Lite use thin link-time optimization on Apple Silicon, Windows and Linux. The Intel Mac uses parallel code generation without cross-crate link-time optimization. Lite favors smaller binaries and optimizes drawing and name lookup for speed. [#1849](https://github.com/Ameyanagi/ReShiki/pull/1849) · [#1851](https://github.com/Ameyanagi/ReShiki/pull/1851)
- The Apple Silicon conformer tests compare pentane, hexane and 2-butanol against desktop exports. A mismatch reports the molecule, frame and atom. [#1838](https://github.com/Ameyanagi/ReShiki/pull/1838)
- The agent API can set a bond to a partial bond with order 7 in plain or dashed style. Embedded editors can follow the host theme, display read-only drawings, focus the canvas and protect unsaved edits during a load. [#1816](https://github.com/Ameyanagi/ReShiki/pull/1816) · [#1832](https://github.com/Ameyanagi/ReShiki/pull/1832)
- Web previews publish under the npm `next` tag. [Browser xTB](../xtb-worker.md#browser-preview) is a separate preview package. The stable editor and headless packages exclude the calculation engine. [#1828](https://github.com/Ameyanagi/ReShiki/pull/1828) · [#1835](https://github.com/Ameyanagi/ReShiki/pull/1835) · [#1836](https://github.com/Ameyanagi/ReShiki/pull/1836)
- The Rust lockfile, website dependencies and Python development tools were updated. [#1809](https://github.com/Ameyanagi/ReShiki/pull/1809)
