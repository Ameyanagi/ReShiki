# @ameyanagi/reshiki-headless

ReShiki without the editor, compiled to WebAssembly: a library that converts
structures between formats and draws them. It runs the same Rust code as the
desktop app, without a server, in a browser, Bun, Node or Deno. Node needs
version 20 or later.

For the drawing editor in a page, use
[`@ameyanagi/reshiki`](../editor/README.md).

## Install

```sh
bun add @ameyanagi/reshiki-headless
npm install @ameyanagi/reshiki-headless
pnpm add @ameyanagi/reshiki-headless
```

Each ReShiki release publishes the package with the app's version, so
the package's version is the ReShiki release it was built from.
Prereleases are under the `next` tag
(`bun add @ameyanagi/reshiki-headless@next`). The package carries the license
texts and third-party notices in `dist/licenses`.

## Moving from 0.15

Up to ReShiki 0.15.0 this library was the main entry of `@ameyanagi/reshiki`,
so every install downloaded the editor, its worker and the library. Later
releases publish two packages, each with only its own WebAssembly. The
functions are unchanged; only the package name is new:

| ReShiki 0.15.0 and earlier                     | Later releases                                          |
| ---------------------------------------------- | ------------------------------------------------------- |
| `import { convert } from "@ameyanagi/reshiki"` | `import { convert } from "@ameyanagi/reshiki-headless"` |
| `@ameyanagi/reshiki/reshiki_web_bg.wasm`       | `@ameyanagi/reshiki-headless/reshiki_web_bg.wasm`       |

`@ameyanagi/reshiki/editor`, `/element`, `/embed`, `/frame.html` and
`/reshiki_bg.wasm` stay where they are.

## Use

```js
import { convert, renderPng, renderSvg, smiles, inchi } from "@ameyanagi/reshiki-headless";

const mol = await convert("CN1C=NC2=C1C(=O)N(C(=O)N2C)C", "smiles", "mol");
const svg = await renderSvg(mol, "mol");
const png = await renderPng(mol, "mol", { maxWidth: 800, maxHeight: 600 });
const id = await inchi(mol, "mol");
```

### Electrostatic potential on a density surface

Pass a single-field Gaussian cube for the electron density and one for the
electrostatic potential. When a header identifies the field, for example with
`Electron density` or `Electrostatic potential` in its comment lines, it must
match the argument. For unidentified fields, including cubes identified only by
an ORCA filename, the function uses the argument position and returns a
message in `warnings`. The cubes must describe the same atoms, and the ESP
lattice must cover the density lattice. The steps and axes can differ. Large
grids use the desktop cube reader's sample limit and may be downsampled before
rendering.

```js
import { renderEsp } from "@ameyanagi/reshiki-headless";

const density = await fetch("density.cube").then((response) => response.text());
const potential = await fetch("esp.cube").then((response) => response.text());
const { svg, mesh, warnings } = await renderEsp(density, potential, {
  iso: 0.002,
  rangeEhPerE: 0.05,
  mesh: true,
});
```

`renderEsp` accepts text or `Uint8Array` inputs. It defaults to a density
isovalue of 0.002 bohr⁻³ and a colour range of ±0.05 Eₕ/e for every molecule.
Both settings accept finite positive overrides. The SVG uses the desktop
ramp (negative red, zero grey, positive blue) and shows the fixed range in
its legend. Potential outside the range uses the end colour.

With `mesh: true`, the result includes a JSON-serializable `mesh` object with
`schemaVersion: 1`, `iso`, `rangeEhPerE`, `units`, `vertices`, `faces` and
`esp`. The vertices are in the input's model coordinates in ångströms.
Faces are outward-wound triangles of zero-based vertex indices. Each vertex
has one interpolated, unclamped ESP in Eₕ/e. The mesh uses the same vertices
and faces as the SVG. A viewer can derive normals from the faces.

### Loading and formats

Each function loads the module on its first call, from `reshiki_web_bg.wasm`
next to the package's JavaScript. Bundlers such as Vite and webpack follow
that `new URL(..., import.meta.url)` reference. To load it from somewhere else,
call `init` first with a URL, a `Response`, the bytes or a compiled
`WebAssembly.Module`:

```js
import { init } from "@ameyanagi/reshiki-headless";
await init(new URL("/assets/reshiki_web_bg.wasm", location.href));
```

| Function                                           | Result                                                                                  |
| -------------------------------------------------- | --------------------------------------------------------------------------------------- |
| `read(data, format)`                               | `{ drawing, warnings }`: the native drawing (`rsk`) and the import warnings.            |
| `convert(data, from, to, { svgText })`             | The structure or drawing in another format.                                             |
| `renderSvg(data, format, { svgText, theme })`      | The editor's SVG preview, with a transparent surround.                                  |
| `renderEsp(densityCube, espCube, options)`         | A fixed-scale SVG of the mapped density surface and an optional JSON mesh.              |
| `openScene(data, format, { result })`              | A calculation's molecule and orbitals, drawn at any rotation (below).                   |
| `openOrbitals(xyz, calculations, { reference })`   | A scene from XYZ coordinates and one CLI orbital calculation per frame.                 |
| `renderPng(data, format, { maxWidth, maxHeight })` | The editor's PNG preview on white, scaled to fit (1600 × 1000 by default).              |
| `smiles(data, format)`                             | The canonical SMILES.                                                                   |
| `inchi(data, format)`                              | Standard InChI, or nonstandard InChI for a single representable AND or OR stereo group. |
| `predictNmr(data, format, nucleus)`                | Offline `"1H"` or `"13C"` shifts, reference statistics and data credit.                 |
| `addFont(font)`                                    | Adds a font (a URL or bytes) that figures fall back to, such as for Japanese.           |
| `version()`                                        | The ReShiki release version, e.g. `0.18.0` (including any prerelease suffix).           |

`data` is a string or a `Uint8Array`; `cdx` input must be bytes.

- Input formats: `rsk` (a ReShiki drawing), `mol`, `smiles`, `inchi`, `cdxml`,
  `cdx`, `rxn`, `rsmi` (reaction SMILES) and `auto`, which tells the text
  formats apart.
- Output formats: `rsk`, `mol`, `smiles`, `inchi`, `cdxml`, `rxn`, `rsmi` and
  `svg` (strings), and `cdx`, `png` and `pdf` (bytes). `svg`, `png` and `pdf`
  are figures as the desktop's Export makes them.
- `reshiki` is accepted wherever `rsk` is: it is the name the MCP tools and
  `reshiki --cli` use for the same format.

SVG from `convert` and `renderSvg` draws text as outlines, so it looks the
same in every viewer. Pass `{ svgText: "live" }` to keep `<text>` elements,
which a viewer without the drawing's font draws with a substitute. This is the
`svg_text` option of the MCP tools, the command line and the Python package,
with the same default. `renderSvg` takes `{ theme: "dark" }` for a dark page:
it draws with the editor's dark-canvas ink and colours. Without `theme`, a
drawing keeps the theme it was saved with (light for other formats).

Each `renderSvg` call's SVG gets a fresh prefix on its gradient, clip and mask
IDs (and on the references to them), and so does each `scene.render`. Pictures
from these inlined in one page, identical copies included, never borrow each
other's definitions. Pass `{ idPrefix: "fig1" }` (a letter, then up to 63
letters, digits, `-` or `_`) for byte-identical output, and give each inlined
copy its own. Selectors written for unprefixed IDs such as `#reshiki-3d-1` can
match the end instead: `[id$="-reshiki-3d-1"]`. `convert(..., "svg")` writes
the ordinary export, whose IDs are the same in every picture.

Failures reject with an `Error` that carries the app's message and a `code`,
the [error code](https://reshiki.com/developer/agent-api/#error-codes) the MCP
tools and the command line report for the same failure:
`invalid_arguments` for a format, option or nucleus that is not accepted, and `failed`
when the structure cannot be read, drawn or written.

```js
try {
  await convert("C(", "smiles", "mol");
} catch (error) {
  console.log(error.code, error.message); // failed Invalid SMILES at byte 2
}
```

Some inputs import with a change or an assumption, such as a SMILES bond of any
order (`~`), which is drawn as a single bond. The app shows
a warning for these; `convert`, `renderSvg`, `renderPng`, `smiles`, `inchi` and `predictNmr`
return only their result. To see the warnings, `read` the input first and
continue from its drawing:

```js
import { convert, read } from "@ameyanagi/reshiki-headless";

const { drawing, warnings } = await read("C~C", "smiles");
for (const warning of warnings) console.warn(warning);
const mol = await convert(drawing, "rsk", "mol");
```

## Drawing view element

`@ameyanagi/reshiki-headless/view` defines `<reshiki-view>` (`ReshikiView`): a
read-only 2D drawing or structure rendered by `renderSvg`. For interactive 3D
orbital scenes, use `@ameyanagi/reshiki-headless/viewer` below.

```html
<script type="module">
  import "@ameyanagi/reshiki-headless/view";
</script>
<reshiki-view src="scheme.rsk" alt="Diels–Alder mechanism" controls></reshiki-view>
```

- Each figure renders inside a shadow root as an `<img>` backed by a blob URL,
  never inlined into the page DOM. The blob URL is revoked when the picture is
  replaced or the element leaves the page.
- Drag or two fingers pan; pinch, Ctrl/⌘ with the wheel, or `+` and `−` zoom;
  `0`, `Home` or a double click fits. A plain wheel scrolls the page. With the
  drawing focused, the arrow keys pan, `+`/`=` and `-` zoom, and `0` or `Home`
  fit; Tab and Escape are left to the page.
- Attributes: `src` (a drawing or structure URL), `format` (any input format
  `renderSvg` accepts; `rsk` by default), `theme` (`light` or `dark`, which also
  gives the stage a white `#fff` or dark `#0f1217` background so the picture
  reads on any page; when omitted, a drawing keeps its saved theme on a
  transparent stage and the chrome inherits the page's `color-scheme`), `alt`
  (the accessible label, `"Drawing"` by default), and `controls` (boolean
  attribute showing the built-in zoom out, zoom in and fit bar). Changing
  `theme` redraws in place without resetting zoom or pan.
- `load(data, format?)` draws a string or `Uint8Array` directly (`format`
  defaults to the `format` attribute, else `rsk`), resolving once decoded and
  shown (waiting if the element is disconnected until it reconnects) and
  rejecting with the render or decode error, or an `AbortError` `DOMException`
  if a later `load()` or `src` change replaces it. `fit()`, `zoomIn()` and
  `zoomOut()` adjust zoom (`0.5` to `8`) and pan from script. The element
  dispatches `load` once a picture is ready and `error` (`ErrorEvent`) when
  fetching, rendering or decoding fails; a failure clears the stage rather than
  leaving the previous picture shown.
- Style it through `::part()` (`frame`, `stage`, `picture`, `status`, `bar`,
  `button`, `zoom-out`, `zoom-in`, `fit`) and the `--reshiki-view-ink`,
  `-muted`, `-bar`, `-border`, `-accent`, `-button`, `-background` (overrides
  the stage background behind the picture) and `-min-height` (200px by default)
  custom properties.

`examples/view.html` shows two independent 2D drawings; after building, serve it
with `bun packages/headless/examples/serve.ts` and open
`http://127.0.0.1:8081/packages/headless/examples/view.html`.

## Orbitals

`openScene` opens a ReShiki drawing (`.rsk`) with xTB results, or a Molden
file (`format: "molden"`), and draws its orbitals as the desktop does: the
same mesher, lobe colours, banded shading, outline and stick model. Each
orbital is meshed once per isovalue in the rendering worker; `render` then
redraws at any rotation.

```js
import { openScene } from "@ameyanagi/reshiki-headless";

const rsk = new Uint8Array(await (await fetch("reaction.rsk")).arrayBuffer());
const scene = await openScene(rsk);
console.log(
  scene.kind,
  scene.orbitals.filter((o) => o.available).map((o) => o.label),
);
await scene.showOrbital({ orbital: "HOMO", iso: 0.05 });
figure.innerHTML = await scene.render({ rotation: [w, x, y, z], theme: "dark" });
```

You can also use the output of `reshiki --cli calc --task orbitals molecule.xyz`
directly. Supply the original XYZ file because the calculation JSON omits the
geometry. The calculation can be a parsed object, JSON text or UTF-8 bytes.

```js
import { openOrbitals } from "@ameyanagi/reshiki-headless";

const scene = await openOrbitals(xyz, calculation);
try {
  await scene.showOrbital("HOMO");
  const view = { rotation: [1, 0, 0, 0], size: 1200 };
  const svg = await scene.render(view);
  const png = await scene.renderPng(view);
} finally {
  await scene.close();
}
```

For a sequence, pass a multi-frame XYZ and a JSON array in the same order.
Keep the atom order, method, charge and spin fixed. `{ reference: 0 }` selects
the first frame for orbital names and the initial view. Set another zero-based
index to change it. The reference occupies the scene's `TS` slot. The raw
frames carry no assignment of reactant and product. Select a frame by index
with `scene.render({ frame: 2 })`. The scene follows the orbital between
neighbouring frames and keeps its lobe colours consistent through sign changes.

`scene.renderPng(view)` returns PNG bytes. Both output formats accept a square
`size` from 1 to 4000 pixels. PNG defaults to 1024 pixels and a transparent
background. Set `background: "#ffffff"` for white.

- `format` is `"rsk"` (the default) or `"molden"`. A Molden file is read as
  the desktop reads it, so its lobes keep the desktop's signs and colours.
  The reader decides for the whole basis: if one shell has no verified
  convention, no orbital of the file is drawn. It draws:
  - s and p shells from any writer, so GFN1 and GFN2 xTB files for elements
    up to neon;
  - every shell from PySCF 2 or later, recognized by PySCF's version header (a
    file that names PySCF only in its title is not);
  - pure d and f shells from ORCA's `orca_2mkl` (not its Cartesian d and f,
    nor g);
  - pure or Cartesian d and f shells from axtb 0.2.0 and 0.3.0 with
    `gxtb-v1.1` or `gxtb-v2.0.1`. Keep the driver's title and shell flags
    intact. ReShiki uses the valence electron count to infer charge from
    a complete set of orbitals;
  - every shell of a file whose producer is not named, by the Molden
    convention.

  Some files open with their levels and energies only. These include
  other g-xTB writers, GFN2 with heavier elements, Gaussian, Psi4 and other
  named programs with d, f or g shells, and ORCA without the `orca_2mkl`
  title. `scene.warnings` says why, and showing a level rejects with `failed`.

- Bonds follow the desktop's import rule (covalent radii plus 0.45 Å). The
  desktop then draws a sandwich ligand, as in ferrocene, as one bond to each
  ring's centre; the scene draws a bond to every ring atom.
- The scene draws one calculation result: `{ result }` picks it by index, or
  the first with orbital coefficients is used, a single geometry before a
  reaction path; in a light save with none, the first with orbitals, which
  draws its molecule and lists its levels. A path lists its canonical
  orbitals as at its transition state, and its IBO-style localized orbitals
  (`{ ibo: 0 }`).
- A reaction path draws any of its frames as a placed path animation does:
  one scale for every frame, each frame with its nearest orbital sample, and
  each canonical orbital following its character along the path.
  `scene.path` gives `frames`, the `ts` frame, the `reactant` and `product`
  end frames when the path reached them, and its `samples`. A light save
  keeps only the sampled frames, and no orbital coefficients.

  ```js
  const redraw = async () => (figure.innerHTML = await scene.render({ frame }));
  const stop = new AbortController();
  scene.addEventListener("built", redraw, { signal: stop.signal });
  await scene.showOrbital("HOMO");
  // Later: stop.abort(); await scene.close();
  ```

  `showOrbital` meshes the transition state's sample, which sets the scale,
  and the sample nearest the frame rendered last. Two more, the path's
  first and last samples when not already built, are meshed in the
  background, one per worker job, each only 300 ms after the worker's last
  job, a build included, so drag frames never wait for a build. Rendering
  another frame meshes its own sample the same way, and moving on drops the
  meshes the new window does not reach, but for the transition state's.
  Until then a frame shows the nearest sample already meshed, and `built`
  fires when the frame rendered last has a nearer one: render it again then. Several shown orbitals reach each sample together.
  Scrub with `quality: "turning"` and draw `full` once the scrubbing stops,
  as the desktop does: a new frame's full-detail surface takes several
  hundred milliseconds. Without a worker the meshing would block the page,
  so only the frame rendered last gets its own sample, after the same quiet
  time, and nothing is meshed ahead.

- `scene.orbitals` lists every level with its label, energy and whether the
  file keeps its coefficients. A light save keeps only the rows of placed
  orbitals; save with **Keep full results** to draw the others.
- `showOrbital(orbital)` takes an index, a name such as `"HOMO"`, `"LUMO+1"`
  or `"HOMO-2"`, `{ ibo: rank }`, or `{ orbital, spin, iso, colors }`.
  `showOrbitals([...])` shows several in one depth-sorted picture, each with
  its own `colors: ["#rrggbb", "#rrggbb"]` (positive, negative) if given.
- `render({ rotation, theme, background, quality, frame, surface })` returns SVG over a
  fixed square frame, so the picture keeps its place while it turns. `frame`
  is a path's frame index, or `"R"`, `"TS"` (the default) or `"P"`. `rotation` is a
  `[w, x, y, z]` quaternion, `background` is `transparent` or `#rrggbb`, and
  `quality: "turning"` draws the coarse mesh the desktop shows while a model
  turns; draw `full` once the turning stops. `surface: { fill, mesh, opacity }`
  draws every shown orbital with the desktop's surface look: `fill` is
  `shaded` (the default), `solid`, `outline` or `none`, `mesh` adds mesh lines
  (`fill: "none"` needs them), and `opacity` is 20 to 100. `null`, like
  leaving it out, is the default look; another key, a key set to `null`
  (which is how `NaN` is sent), or a value that is neither an object nor
  `null` is an error. As on the desktop, `outline`
  paints the lobe in the page's colour (`background` when given, else the
  theme's), so it hides what is behind it unless made translucent. A see-through look such as `{ opacity: 50 }`
  or `{ fill: "none", mesh: true }` keeps the atoms visible inside a lobe
  without a node, such as methane's lowest orbital.
- `close()` frees the scene. A scene lives where it was opened: in the
  rendering worker, or on the calling thread when no module worker can start
  (for example under a restrictive CSP), and its calls always go there. If its
  worker stops (a request reached its time limit), the scene's calls reject with
  `invalid_arguments`; open it again. `close()` on such a scene resolves.
- A scene draws geometries of up to 1000 atoms.
  Imported geometries can be larger, but meshing them in a single-threaded
  browser build would take minutes, so they are refused. A geometry with an
  atom of more than 12 bonded neighbours is refused too, whatever its size:
  atoms piled on one another in a reaction path, but also dense metal clusters (in a 15-atom
  caesium cluster each atom has 14).
- `render` takes `idPrefix` too, as `renderSvg` does.

## Local xTB in a browser (web preview)

Install `@ameyanagi/reshiki-headless@next`. The browser entry is a separate
module in the web preview. It runs calculations locally in a dedicated Web
Worker and requires WebAssembly SIMD. Creating a provider is synchronous
and the first calculation loads the engine. The regular drawing library and
the editor can run without it.

```js
import { createXtb } from "@ameyanagi/reshiki-headless/xtb/browser";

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
To enable the editor panel, pass the same provider to
[`mount` or `embed`](../editor/README.md#optional-xtb-calculations).

Serve the files in `dist/xtb/` together on your origin, with
`application/wasm` for the Wasm file. For an unbundled offline installation,
include the four URLs from `xtbAssets()` in your service worker's versioned
precache and serve those requests from that cache. Bundled apps should cache
the emitted URLs for the worker, its loader and Wasm. For Vite development,
set `optimizeDeps: { exclude: ["@ameyanagi/reshiki-headless"] }` so the
worker stays next to its Wasm module.

The preview includes axtb under LGPL-3.0-or-later. See `dist/xtb/licenses` for notices and
`dist/xtb/SOURCE.txt` for the matching source archive. To use a replacement,
pass `createXtb({ workerUrl: "/replacement/worker.js" })`.

## Local xTB calculations in Node

The optional `@ameyanagi/reshiki-headless/xtb` entry runs `reshiki --cli`
asynchronously on local files. Install a matching native ReShiki build with
xTB support. Put `reshiki` on `PATH` or pass `executable` with its path to
any call. This Node entry is independent of the optional browser worker.

```js
import { ts, pathOrbitals, calculateScheme } from "@ameyanagi/reshiki-headless/xtb";

const search = await ts({ rsk: "reaction.rsk", output: "path.rsk" });
if (search.complete) {
  const orbitals = await pathOrbitals({
    from: "path.rsk",
    svg: "orbitals.svg",
    png: "orbitals.png",
    placeArrows: "arrows.rsk",
  });
  console.log(orbitals.report);
} else {
  console.warn(search.stdout, search.stderr);
}

const profile = await calculateScheme({
  input: "chain.rsk",
  output: "profile.rsk",
  energiesOnly: true,
});
console.log(profile.complete, profile.report);
```

- `ts` returns the saved drawing as `report`. Choose an `arrow` by drawing ID
  when needed. Full results are saved by default so the path can be analysed
  later. Set `keepFull: false` for a light save.
- For XYZ, use `ts({ reactant: "r.xyz", product: "p.xyz", outDir: "run" })`
  with matching atom order, or supply one endpoint and one-based bond changes
  such as `ts({ reactant: "diene.xyz", form: [[1, 6], [4, 5]], outDir: "run" })`.
  Both `form` and `break` describe the change from reactant to product.
  The report comes from `run/report.json`.
- `pathOrbitals` reads a full drawing or a search directory with
  `irc-path.json`. For a drawing, `result` selects a zero-based calculation
  index and `placeArrows` names a new drawing. Use `json` to keep the orbital
  report on disk, `coefficients: true` to include coefficients and `diagram`
  to select `"energy"`, `"symmetry"` or `"wh"`.
- `calculateScheme` writes a drawing with its energy profile and returns the
  JSON summary printed to stdout. Omit `energiesOnly` to search for barriers.
  For drawing searches and schemes, `acceptProposed: true` accepts proposed
  atom mappings and endpoints marked as transition states.

Use fresh output paths. Each call returns `{ complete, report, stdout, stderr }`.
Check `complete` before using the results. A TS search or scheme that exits
with status 1 and produces a JSON report returns `complete: false`, including
when an XYZ search saves a failure report. A missing executable, invalid
arguments or a run without a usable report rejects the promise.

## Viewer element

`@ameyanagi/reshiki-headless/viewer` defines `<reshiki-viewer>`: a scene a
reader can turn, zoom and, on a reaction path, scrub or play.

```html
<script type="module">
  import "@ameyanagi/reshiki-headless/viewer";
</script>
<reshiki-viewer src="claisen.rsk" orbital="HOMO" frame="TS"></reshiki-viewer>
```

- A drag or one finger turns the model as the desktop does. A pinch,
  Ctrl/⌘ with the wheel, or the − + buttons zoom, and two fingers or Shift
  with a drag pan. A plain wheel scrolls the page. Lines grow with the
  zoom, as zooming into a figure does. While it turns, the viewer draws the
  turning mesh, then the full picture 150 ms after the last move.
- With the model focused, the arrow keys turn it by 10°, `+` and `-` zoom,
  `0` fits, Home resets, and Page Up and Page Down step a path's frames. Tab
  and Escape are left to the page, so focus never stays in the viewer.
- On a path, ▶ plays the frames from reactant to product at about 15 a
  second, and the slider scrubs them. The first time through, a frame whose
  orbital sample is not meshed yet waits for it; once played, the rest of
  the path is meshed in the background and kept, so later loops run
  smoothly. Playback is not offered when the
  reader asks for reduced motion.
- Attributes: `src` (a `.rsk`, or a URL whose path ends in `.molden`),
  `format` and `result` (an index) as `openScene` takes them; `orbital`, one
  or more orbitals to show (`HOMO`, `LUMO+1`, an index in its spin column,
  `ibo:0`, each after `beta:` for the beta column, else alpha or the only
  column kept); `orbitals`, the picker's list, named the same way (by
  default HOMO−3 to LUMO+3, where the file keeps their coefficients, and a
  path's localized orbitals); `iso`; `colors`, `#rrggbb` pairs (positive,
  then negative lobe), the first pair for the first orbital shown and so on,
  the theme's colours for the rest and, with a console warning, for an
  orbital whose pair is not two such colours; `frame` (an index, `R`, `TS` or `P`); `rotation` (`w x y z`); `theme` (`light`,
  `dark` or `auto`); and `controls`, the controls to show out of `frame`,
  `play`, `picker`, `iso`, `zoom` and `reset` (all by default).
- `rotation`, `frame`, `zoom`, `iso`, `reset()` and `fit()` set the view from
  script, without a `change` event; `scene` is the open scene. `ready`
  resolves once the orbital's picture is on the page, and rejects if the file
  cannot be opened or the orbital asked for cannot be drawn. `change` fires
  once per finished drag, pinch, wheel zoom, key press or control, with the
  view in `event.detail`; `error` fires with each such failure. A file
  without orbital coefficients shows its molecule and "Orbital needs full
  results".
- It renders in a shadow root. Style it through `::part()` (`stage`,
  `picture`, `status`, `bar`, `button`, `frame`, `picker`, `iso`, …) and the
  `--reshiki-viewer-ink`, `-muted`, `-bar`, `-border`, `-accent`, `-button` and
  `-min-height` custom properties, which win over both themes. Every viewer on a page shares the
  package's one rendering worker.

`examples/viewer.html` shows three viewers; serve it on this machine with
`bun packages/headless/examples/serve.ts` after building (it serves only the
demo, the package and the scene fixtures). The optional
`browser-tests/viewer.mjs` checks dragging, keys, focus, zoom, playback,
`change` and `ready`, and reattaching in
Chromium, Firefox and WebKit through Playwright, without a server; run it
with Node (`node packages/headless/browser-tests/viewer.mjs`).

## Predict NMR

```js
import { predictNmr } from "@ameyanagi/reshiki-headless";

const prediction = await predictNmr("CCOC(C)=O", "smiles", "13C");
for (const row of prediction.rows) console.log(row.atom, row.ppm);
console.log(prediction.credit); // cite this with published values
```

Use `"1H"` for proton shifts or `"13C"` for carbon shifts. The drawing must
contain exactly one molecule. Prediction runs offline with the same reference
index and result as `reshiki --cli predict-nmr`, without its `revision` field.
The result contains `nucleus`, `solvent`, `rows`, `method`, `data_version`,
`conditions`, `limitations`, `credit` and `data_access`.

Each row contains `atom`, `nucleus`, `ppm`, `shell`, `references`, `sd`, `min`,
`max`, `broad`, `hydrogen_count`, `hydrogens` and `note`. Atom IDs, including
the attached explicit H IDs in `hydrogens`, are decimal strings. A proton row
groups the H attached to one heavy atom; it is not an assigned stereospecific
peak. Sites without reference data retain their row, null statistics and a
note. `hydrogen_count` is null for carbon rows.

The reference data comes from nmrshiftdb2 under the
[nmrshiftdb2 Database License](https://github.com/Ameyanagi/ReShiki/blob/main/licenses/nmrshiftdb2/DATABASE-LICENSE.txt),
which the package includes. Cite the returned `credit` with published values.
`data_access` links to the derivative index and its transformation method.
Read `conditions` and `limitations` with the values: these are connectivity
based chemical shifts in CDCl3, with no coupling or multiplet prediction.

An unsupported nucleus rejects with `invalid_arguments`. More than one
molecule, unsupported chemistry or no sites for the requested nucleus reject
with `failed`. A molecule whose sites all lack reference data still returns
its rows.

## How the library differs from the desktop

- SMILES, MOL, InChI and CDXML output matches `reshiki --cli convert` on macOS.
  The tests check this when `RESHIKI_CLI` names a native `reshiki` binary.
- Labels are measured and drawn with the bundled Liberation Sans, which has
  Arial's metrics. Coordinates near labels can differ from the desktop's by
  under one drawing unit. Outlined SVG text is drawn with Liberation Sans
  glyphs; live SVG text names Arial, so a browser draws it with the viewer's
  Arial or a substitute.
- Reading drawings, converting files, generating identifiers, predicting
  NMR shifts, rendering figures and building orbital scenes use a module
  Web Worker when the host supports it. It starts on first use, uses the exact
  module supplied to `init`, and receives the fonts accepted by `addFont`.
  Keep the package's `src` and `dist` folders together; bundlers follow the
  worker's `new URL(..., import.meta.url)` reference. Browser worker scripts
  must be served from the page's origin and allowed by its Content Security
  Policy (`worker-src 'self'` when that directive is set).
- The queue accepts eight requests at a time, including the running request.
  Reads, identifiers, NMR and text conversions share this limit with rendering,
  including when the browser falls back to the calling thread. For larger
  batches, await each call or use groups of at most eight. For example,
  `for (const input of drawings) results.push(await smiles(input, "mol"))`.
  Excess calls reject with `code: "failed"`. Loading,
  running, and waiting in the queue each have a 60-second limit. A stopped
  worker is replaced on the next request; a dispatched request is never
  repeated on the calling thread. These failures reject with `code: "failed"`.
  Hosts without Worker, or unable to start it before dispatch, retain direct
  execution. Those hosts can block on large drawings. Initialization, font
  registration and version queries stay on the calling thread.

## Build and test

For the optional browser engine, run these commands from the repository root.
The browser checks need Playwright and its browser binaries. Set
`RESHIKI_PLAYWRIGHT_MODULE` to the path to Playwright's `index.mjs` if it
is installed outside this checkout.

```sh
RESHIKI_BROWSER_XTB=true scripts/build_wasm.sh --test
node packages/headless/browser-tests/xtb.mjs
RESHIKI_BROWSER_XTB=true node packages/editor/browser-tests/lifecycle.mjs chromium
```

For a standard build without the optional engine, run

```sh
scripts/build_wasm.sh          # from the repository root
cd packages/headless
bun test                                          # needs a built dist/
RESHIKI_CLI=../../target/debug/reshiki bun test   # also compares with the CLI
```

The script needs Rust (the toolchain in `rust-toolchain.toml` and its
`wasm32-unknown-unknown` target), `uv` and `bun`, and writes the library to
`dist/wasm`. Pull request CI runs these tests, after Clippy for wasm32, in the
**Browser build (wasm32)** job of the Checks workflow; see
[Development](../../docs/development.md#ci).
