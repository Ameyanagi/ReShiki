# Complete aromatic response goldens

`complete_aromatic_responses_match_goldens` is the Python-free fast entry point.
It reads checked-in gzip JSONL in Rust and runs the native aromatic backend with
the pinned InChI helper. It never invokes Python, invokes the capture tool, or
updates expected results. The corpus remains all 13,425 original cases, including
whole/partial selections, fused rings, both toggle directions, stale presentation
metadata, and invalid abbreviations.

`complete_aromatic_responses_match_original_worker` retains the live oracle. Both
paths bound concurrent cases to the smaller of four workers and the available CPU
count. Live workers each own a separate `PythonEngine`; cloning a single engine
would share its locked child and serialize requests. Case failures retain their
names and are reported in corpus order. The corpus producer is explicitly killed
and reaped on early failure; worker/helper children retain their existing
kill-on-drop behavior.

All existing comparisons are retained: complete serialized responses, exact error
strings, immutable input snapshots, and more than 5,000 accepted and 500 rejected
cases. The existing relative `1e-12` rule for mass, exact mass, logP and TPSA is
unchanged. Captured case counts, separate preflight counts, request round-trips,
source identities, and record hashes are also checked.

## Reference boundary and provenance

The original live `PythonEngine` validates the document in Rust before invoking
Python. Some invalid abbreviation requests stop there and have a different error
from `engine.worker.handle`. Fixtures therefore keep these as distinct fields:

- `request` is the exact `serde_json::to_value(Request)` used by the live bridge,
  including document defaults and f32 coordinates.
- `preflight_error` is a fixed diagnostic captured from that pinned Rust boundary,
  or null. Replay does not call runtime validation to construct its expectation.
- `expected` always contains the independent original Python worker response or
  error, including for requests rejected at the preceding boundary.

The request-serialization step never calls `native_aromatic::execute` and never
produces a molecular worker response. Expected worker results come exclusively
from `engine.worker.handle` with pinned RDKit 2026.09.1, upstream source commit
`fece8caa860bdf6c9c82bdb9253f22a0cf87150c`.

The requests were serialized under RDKit 2026.03.6 and are kept as fixed inputs;
each output header keeps their source header in `request_source`. For the
2026.09.1 pin, each platform's responses were recaptured from the same requests
with the historical capture sources below restored. On every platform the
responses equal the 2026.03.6 captures except `engine_version`.

Every fixture header records platform/Python/native build identities, hashes of
native libraries, the NCI input data, Python sources and serializer sources, and
all counts, including 395 fixed preflight rejections. Historical serializer hashes describe capture provenance; replay
checks each complete request against the current schema instead of regenerating
expected outputs after Rust implementation changes. Python reference-source
hashes and the complete record stream checksum are checked on replay.

Replay hashes the retained historical template input, abbreviation presets, CDX
codec, arrow codec, graphics codec and worker sources rather than their evolving live files. The source archives contain
exact ReShiki bytes from commit `51fa0991da2507bb00b27c1b420e807468de6423`, under the
repository's `MIT OR Apache-2.0` license:

- `aromatic-abbreviations-source.py.gz` retains `reference/engine/abbreviations.py`,
  decompressed SHA256 `df9a6ee91f677d96a1c5ad8e7023e55e277bc782e05c7cd06ac1fba38cfe57c7`.
- `aromatic-cdx-exchange-source.py.gz` retains `reference/engine/cdx_exchange.py`,
  decompressed SHA256 `adae04ccfb5a2a98cca1f11617f608ebc1d4b5af7061523026efd3dc79c5ebd4`.
- `aromatic-arrows-exchange-source.py.gz` retains `reference/engine/arrows_exchange.py`,
  decompressed SHA256 `8cf51d43b67b1d7b5e294d3b633e0923771b405ed11f21cd83d4c856736aa48a`.
- `aromatic-worker-source.py.gz` retains `reference/engine/worker.py`, decompressed
  SHA256 `b5d884be2a8c22c1eb9a64e05f1df375592e7b0a6d16d63dffefe17dcba9ccf5`.

`aromatic-graphics-exchange-source.py.gz` retains `reference/engine/graphics_exchange.py`
from commit `568513c2333a7f1402eef86fca8ba9efca7f9cea`, decompressed SHA256
`58f82dd25af31c6a8fda90fd2f33a81e5a688e4579f043b6be51956decf050f5`. The live
module later gained a partial-charge caption hook for the drawing-exchange oracle,
which no captured aromaticity request uses.

`aromatic-reactions-source.py.gz` retains `reference/engine/reactions.py` from
commit `568513c2333a7f1402eef86fca8ba9efca7f9cea`, decompressed SHA256
`43475958034388335d5eb457833167f10c68ac334e56f9887e0910cdbe268be5`. The live
module later accepted RDKit's RXN wrapper when it only restates an atom's own
charge, isotope or radical count (#1138), which no captured aromaticity request uses.

`aromatic-document-preparation-source.py.gz` retains
`reference/document_preparation_reference.py` from commit
`00651dd60a933e0d7bee019b3254201214a90931`, decompressed SHA256
`ac64d8b8b0d46fcc355b7930bbe210496b1b991759c13df0baa1551fc85d6811`. The live
mirror later accepted three or four radical electrons on an atom (#1168), which
no captured aromaticity request uses.

`aromatic-cleanup-source.py.gz` retains `reference/engine/cleanup.py` from
commit `568513c2333a7f1402eef86fca8ba9efca7f9cea`, decompressed SHA256
`409651d999583092d04bae7a01513922057affea732f709928d7db82c92ee20c`. The live
module later tried the mirrored orientation candidate during cleanup (#1121),
which no captured aromaticity request uses.

Two snapshots from commit `69673f932e37dd374ad6fbcfe05e38d0885e59a4` retain the
style defaults used during capture:

- `aromatic-drawing-style-source.json.gz` retains `assets/drawing_style.json`,
  decompressed SHA256 `f0b3c86e0104fa87c4c44c5408f4145a47ae4bbd665f30af7a2c0ced599d1c42`.
- `aromatic-drawing-styles-source.py.gz` retains `reference/engine/drawing_styles.py`,
  decompressed SHA256 `b2aacecad7bc67ef02a61492adfc84f991c891182935e8aa687b747d38dac664`.

These are the original recorded hashes in all three fixture headers. The current
worker adds cubic controls only to CDXML export bounds; its aromaticity handler
is unchanged. The current abbreviation module reads its presets from the catalog,
whose additions no captured aromaticity request uses. The fixture headers, expected responses, record checksums and hash
comparisons remain unchanged; a changed snapshot still fails the provenance check.

There are separate macOS ARM64, Linux x64 and Windows x64 captures. Native corpus
layout makes 2,952 macOS/Linux requests and 2,909 macOS/Windows requests differ.
For identical requests, six macOS/Linux and four macOS/Windows worker outputs
differ only in exact-mass rounding, within the already-existing numeric comparison.
Their coordinates are retained; no realignment or cross-platform replacement is
performed. Linux ARM and Windows ARM consume the captured requests selected by
OS, so they do not regenerate inputs with different native layout arithmetic.

## Explicit refresh

Use the pinned development environment and build the InChI helper separately for
replay. Capturing worker responses does not use the Rust helper. For each source
platform, run these three explicit steps from the repository root:

```sh
uv run python reference/native_aromatic_reference.py --corpus --output artifacts/aromatic-raw.json.gz
CARGO_BUILD_JOBS=4 uv run python reference/native_aromatic_reference.py --serialize artifacts/aromatic-raw.json.gz --output artifacts/aromatic-requests.json.gz
uv run python reference/native_aromatic_reference.py --requests artifacts/aromatic-requests.json.gz --output tests/fixtures/native-aromatic-PLATFORM.json.gz
```

The middle step calls only the ignored `serialize_aromatic_requests` test, using
a fresh temporary output path. It requires exactly one successful test, the full
count sentinel, and all output records. A Cargo filter matching zero tests cannot
reuse an old output. Request serialization may run on a different host with the
same source/schema; the native input platform and serializer source hashes remain
in the output provenance.

To verify an existing capture, restore the archived sources to their original
paths in a temporary source tree and check them against the fixture's
`source_sha256` map. Pass that platform's existing fixture as `--requests` to
the script from the temporary tree and compare `records_sha256`. This reuses
the original serialized requests and preflight diagnostics.

Review refreshed fixtures explicitly, then run:

```sh
RESHIKI_REQUIRE_INCHI_HELPER=1 cargo test --locked --features rdkit-reference --test native_aromatic complete_aromatic_responses_match_goldens -- --exact --nocapture
```

The live comparison remains a separate scheduled/manual/release check. This is
incremental golden coverage for complete aromatic responses, not a claim that
all reference suites have been converted.

## Validation checkpoint

Linux x64 replay passed with the checkout's `.venv` removed and Python overrides
pointing to a missing interpreter: 9,960 complete responses, 3,070 independent
worker rejections, and 395 fixed preflight rejections in 53.64 seconds. The bounded
live mode passed the same 13,425 cases in 292.10 seconds. Both used four workers;
these are local measurements, not a controlled comparison with the earlier hosted
x64/ARM timings. The two smaller aromatic response/validation tests also pass.

Each platform fixture contains the same full case count and occupies about
5.6 MB compressed. macOS and Windows native captures were generated independently;
Rust replay on those platforms is left to the hosted cross-platform checks.
