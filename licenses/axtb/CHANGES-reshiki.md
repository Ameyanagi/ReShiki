# Changes in the ReShiki fork of axtb

This branch (`reshiki-accelerate` of https://github.com/Ameyanagi/axtb) is a modified version of axtb,
https://github.com/atomsforhumanity/axtb, taken at upstream commit
`296b286af94bc4f2276d087e8e681caad384ec82` (axtb 0.3.0). axtb and these modifications are
licensed under the GNU Lesser General Public License, version 3 or (at your option) any later
version (COPYING, COPYING.LESSER, NOTICE). This file is the notice of modification that
section 5(a) of the GNU GPL v3, incorporated by the LGPL v3, asks for. Run
`git log 296b286af94bc4f2276d087e8e681caad384ec82..HEAD` to see the fork's commits.

## 2027-01-02

- Use the upper triangle for Accelerate tridiagonal reduction and reflector
  application. Use DSYRK on occupied columns for uniform double occupations.
  Fractional occupations retain the weighted product.
- Add a per-call MD prediction flag to the Rust driver and method interface.
  GFN2 can mix 60% of the residual on supplied predictions while retaining
  the requested convergence thresholds and original damping on fresh retries.

- Sync upstream README and CITATION.cff at `296b286af94bc4f2276d087e8e681caad384ec82`.
  No upstream solver code changed in this sync.
- Add the optional `accelerate` feature to axtb-driver, axtb and axtb-base. On macOS 15
  and later it uses the system Accelerate framework for SCF eigenproblems of at least
  200 basis functions. BLAS and LAPACK run single-threaded within each calculation.
  macOS 14 retains faer because it lacks per-thread BLAS controls.

## 2026-12-24

- Use web-time for the driver and calculation phase timers. Web Workers read their
  monotonic clock through the browser. Native builds still use std::time::Instant.

## 2026-12-22

- Merged upstream v0.3.0. Kept the optional g-xTB feature, the workspace exclusion for
  vendoring, the validation scripts and the x86 matrix packing limit described below.
  The upstream faer-traits square-root patch is active alongside both GEMM patches.
- Updated the validation helper for the new g-xTB 1.1 Hessian default. Cross-platform
  comparisons now flag mismatched numerics identifiers before comparing values.

## 2026-11-28

- **Bounded x86 matrix-packing storage.** The MIT-licensed vendored
  `private-gemm-x86` kernel sizes each packing buffer by the smaller of its existing cache
  tile bound and its padded whole matrix panel. A tiny matrix no longer reserves two complete
  L3 caches per calling thread. Cache detection, kernel arithmetic, numerical thresholds and
  thread counts are unchanged. A focused CI regression supplies a synthetic 260 MiB L3 cache
  in a temporary source copy and checks the real kernel under a 256 MiB heap budget, without
  BLAS or LAPACK development dependencies. Files: `third_party/private-gemm-x86/src/{lib,packing}.rs`,
  its standalone regression, `scripts/check_packing_budget.py`, `.github/workflows/ci.yml` and
  the third-party notices.

## 2026-11-25

- **Optional g-xTB (cargo feature `gxtb`, on by default).** `axtb-gxtb` becomes an optional
  dependency of `axtb-driver`, and the feature is forwarded by `axtb-cli` and `axtb-py`. The
  default build is unchanged. With `default-features = false` the g-xTB crate and its embedded
  parameter files are not in the dependency graph; the method names still parse, and a request
  for a g-xTB method fails with the input error `g-xTB is not included in this build of axtb
  (cargo feature "gxtb")`. Files: `Cargo.toml`, `crates/driver/{Cargo.toml,README.md,src,tests}`,
  `crates/axtb-cli/{Cargo.toml,src/main.rs,tests/gxtb.rs}`, `crates/axtb-py/Cargo.toml`,
  `README.md`. A g-xTB request to a build without the feature is refused before any other
  validation (`run`). Known limit: a Python wheel built without the feature still lists the
  g-xTB methods and reports them as unsupported elements; ReShiki builds only the Rust crates.
- **`third_party/` excluded from the workspace.** The patched `gemm-common` and
  `private-gemm-x86` copies are `[patch]` sources, not members; `exclude = ["third_party"]`
  in `Cargo.toml` lets a project that takes them from this repository (ReShiki mirrors the
  patches) build them with Nix's `importCargoLock`. No code or numerical change.
- **ReShiki validation.** New `reshiki/` directory (scripts, test structures) and
  `docs/reshiki/validation.md` (results). No engine code changes.
