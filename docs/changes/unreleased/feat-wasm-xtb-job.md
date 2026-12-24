---
section: Developer
issues: []
credit: [@JaneConan]
---

- The web worker module can optionally link the axtb engine and answer an `xtb` job: build the worker with `--features xtb-engine` for `wasm32-unknown-unknown` to serve the engine's Hello/Close wire protocol from a Web Worker, behind the same bounded heap as every other job. The ordinary browser build is unchanged.
