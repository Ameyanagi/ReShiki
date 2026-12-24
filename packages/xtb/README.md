# @ameyanagi/reshiki-xtb

Run GFN2-xTB, GFN-FF and g-xTB calculations locally in a browser. This
optional web preview runs in a dedicated Web Worker and requires WebAssembly
SIMD. It works on its own or with the ReShiki editor. Installing the editor
or the headless library alone does not install this package.

```sh
npm install @ameyanagi/reshiki-xtb@next
```

If you used the earlier `@ameyanagi/reshiki-headless/xtb/browser` entry,
change the import as shown below. Creating a provider is synchronous. The
first calculation loads the engine.

```js
import { createXtb } from "@ameyanagi/reshiki-xtb";

const xtb = createXtb();
const result = await xtb.optimize("CCO", { method: "gfn2", frequencies: true });
console.log(result.energy, result.positions, result.converged);
console.log(result.hessianMethod, result.frequencies);
```

Use `calculate(input, options)` for a single point or `optimize(input, options)`
to relax a geometry. Check `converged` before treating the final coordinates
as a minimum. The input can be a SMILES string, `{ rsk: drawingText }` with
one molecule, or `{ numbers, positions, charge, uhf }`. For coordinates,
include hydrogens, use atomic numbers and give one xyz triple in angstroms per
atom. Charge defaults to zero and the unpaired electron count defaults to
the electron count's parity. The result's `uhf` is the unpaired valence
electron count used by the method. As on desktop, it can differ from the
molecular count when the method assigns an odd number of electrons to the
core. SMILES and 2D drawings require a supported 3D starting geometry.

| Option                                       | Behavior                                                                           |
| -------------------------------------------- | ---------------------------------------------------------------------------------- |
| `method`                                     | `"gfn2"` (default), `"gfnff"` or `"gxtb"`                                          |
| `frequencies: true` or `hessian: "analytic"` | Compute the analytic Hessian and vibrational frequencies at the final coordinates. |
| `maxSteps`                                   | Optimization only. Set the step limit from 1 to 999.                               |
| `signal`                                     | Abort the request and terminate its worker. A new call starts a fresh worker.      |

Energies are in hartree, gradients in hartree/bohr, coordinates in angstroms
and frequencies in cm⁻¹. `hessian` contains the row-major 3N × 3N matrix
in hartree/bohr². Each worker uses one thread and a 256 MiB allocation
budget. The limits are 128 atoms, or 40 with frequencies, including
hydrogens. The request timeout includes startup and defaults to 120 seconds.
Set `createXtb({ timeoutMs })` to change it.

For repeated calculations with the same SCF state, use
[`openSession()` with desktop protocol v3](https://github.com/Ameyanagi/ReShiki/blob/main/docs/xtb-worker.md#browser-preview).
To enable the editor panel, install the matching `@ameyanagi/reshiki@next` and pass the provider to
[`mount` or `embed`](https://github.com/Ameyanagi/ReShiki/tree/main/packages/editor#optional-xtb-calculations).

## Serve the worker and its notices

The worker includes [axtb](https://github.com/Ameyanagi/axtb) under
LGPL-3.0-or-later. Original ReShiki code is available under MIT or
Apache-2.0. When distributing the worker, tell users it includes axtb and
provide the license texts, corresponding source and replacement instructions.
The preview collects these in `dist/NOTICE.txt`. Link it from your page.

```html
<a id="xtb-notices">xTB (axtb, LGPLv3+) licenses and source</a>
```

```js
import { xtbNoticesUrl } from "@ameyanagi/reshiki-xtb";

document.querySelector("#xtb-notices").href = xtbNoticesUrl;
```

For an unbundled site, serve `dist/` together on your origin with
`application/wasm` for the Wasm file. For offline use, precache
`[...xtbAssets(), xtbNoticesUrl]` in your versioned service worker cache.
For a bundled site, cache the emitted assets. Verify the notice link in
the deployed site. If your bundler does not copy URL assets, serve
`dist/NOTICE.txt` yourself and link that copy. For Vite development, set
`optimizeDeps: { exclude: ["@ameyanagi/reshiki-xtb"] }` so the worker
stays next to its Wasm module.

To replace the engine, follow `BUILD-WITH-XTB.md` in the matching source
archive linked from the notice. Serve the rebuilt files on your origin and
pass `createXtb({ workerUrl: "/replacement/worker.js" })`.

## Build and test

For the optional browser engine, run these commands from the repository root.
The browser checks need Playwright and its browser binaries. Set
`RESHIKI_PLAYWRIGHT_MODULE` to the path to Playwright's `index.mjs` if it
is installed outside this checkout.

```sh
RESHIKI_BROWSER_XTB=true scripts/build_wasm.sh --test
node packages/xtb/browser-tests/xtb.mjs
RESHIKI_BROWSER_XTB=true node packages/editor/browser-tests/lifecycle.mjs chromium
```
