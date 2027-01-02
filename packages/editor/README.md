# @ameyanagi/reshiki

ReShiki's drawing editor in the browser, compiled to WebAssembly. It runs the
same Rust code as the desktop app, without a server.

To convert structures between formats and draw them without the editor, use
[`@ameyanagi/reshiki-headless`](../headless/README.md). Up to ReShiki 0.15.0
that library was this package's main entry (`import … from
"@ameyanagi/reshiki"`); see
[Moving from 0.15](../headless/README.md#moving-from-015).

## Install

```sh
bun add @ameyanagi/reshiki
npm install @ameyanagi/reshiki
pnpm add @ameyanagi/reshiki
```

Each ReShiki release publishes the package with the app's version, so
`@ameyanagi/reshiki@0.19.0` is the editor of ReShiki 0.19.0. Prereleases are
under the `next` tag (`bun add @ameyanagi/reshiki@next`). The package carries
the license texts and third-party notices in `dist/licenses`.

## Build

```sh
scripts/build_wasm.sh          # from the repository root
scripts/build_wasm.sh --test   # and run the tests
```

The script needs Rust (the toolchain in `rust-toolchain.toml` and its
`wasm32-unknown-unknown` target), `uv` and `bun`. It installs the matching
`wasm-bindgen` CLI and a pinned binaryen `wasm-opt` under `target/tools`. It
writes the editor to `dist/editor`, its workers for [heavy jobs](#workers) to
`dist/worker`, and the license texts and third-party notices to
`dist/licenses`. The same run builds
[`@ameyanagi/reshiki-headless`](../headless/README.md) in `packages/headless`.

## Editor

The editor fills a page element using WebGPU or WebGL2. Give the full editor
at least 1040 × 680 CSS pixels so the palette and inspector leave room for
the drawing. An editable canvas on a [phone](#phone-layout) gets a compact
layout. The bare imports below work with a bundler or the
[import map in the plain HTML recipe](#plain-html-page).

```js
import { mount } from "@ameyanagi/reshiki/editor";

const editor = await mount(document.getElementById("editor"), {
  data: "CN1C=NC2=C1C(=O)N(C(=O)N2C)C",
  format: "smiles",
  name: "caffeine.rsk",
  readOnly: false, // set true to disallow user edits, undo() and redo()
  theme: "system", // "light", "dark", or "system"
  onChange: ({ source, revision, document }) => console.log(source, document, revision),
});
await editor.load(molfile, "mol", { name: "aspirin.mol", protectUnsaved: true }); // opt-in guard for unsaved edits
await editor.undo();
await editor.redo();
await editor.focus(); // focuses this editor's mounted canvas
const mol = await editor.save("mol"); // rsk, mol, smiles, smarts, inchi, cdxml, cdx, rxn, rsmi
const svg = await editor.exportImage("svg"); // svg (text), png or pdf (bytes)
const stop = editor.onChange((detail) => {}); // returns a function that stops it
editor.destroy();
```

Leaving the page while any tab has unsaved changes (reload, closing the
browser tab, following a link) asks first with the browser's "Leave site?"
prompt. Closing an unsaved tab inside the editor asks Save, Don't Save or
Cancel. The page can follow the same state:

```js
const editor = await mount(element, {
  title: true, // document.title follows the drawing: "Untitled • — ReShiki"
  onDirtyChange: (dirty) => console.log(dirty ? "unsaved" : "saved"),
  onTitleChange: (title) => console.log(title),
  onTabChange: (id) => console.log("active tab:", id),
});
editor.isDirty(); // whether any tab has unsaved changes
const stopDirty = editor.onDirtyChange((dirty) => {}); // returns a function that stops it
const stopTitle = editor.onTitleChange((title) => {});
const stopTab = editor.onTabChange((id) => {});
```

The title is `Name — ReShiki`, with a `•` after the name while the tab in
front has unsaved changes, as on the desktop. Without `title: true` the page
keeps its own title, and `onTitleChange` hands it the editor's.

Because users can open and switch between multiple tabs inside the editor,
`documents()` lists the open tabs as `{ id, title, active, dirty, revision }`
records and `onTabChange` reports the active tab's opaque `id` when the tab in
front changes (before `onChange` and `onDirtyChange`, with `isDirty()` already
updated in each callback). `onChange` receives `{ source, revision, document }`,
with `source` set to `"user"` for edits and `"host"` for `load`. Pass
`{ document: id }` to bind a call to a specific tab, `{ name }` on `mount`,
`embed` or `load` to set the tab's document name, and `markSaved` to clear the
unsaved state once your host has persisted a snapshot:

```js
const tabs = await editor.documents();
const active = tabs.find((tab) => tab.active);
await editor.load(molfile, "mol", { document: active.id, name: "aspirin.mol" });
const rsk = await editor.save("rsk", { document: tabs[0].id });
await editor.markSaved({ document: tabs[0].id, revision: tabs[0].revision });
const png = await editor.exportImage("png", { document: tabs[0].id });
```

An explicit `{ document }` passed to `load` must be the tab in front and must
stay in front while the load runs. Otherwise `load` rejects without replacing
another tab. By default `load` replaces a drawing even if it has unsaved edits.
To protect work in progress, pass `{ protectUnsaved: true }`. The editor checks
just before replacing the drawing. It rejects the load if the drawing is
dirty, if there are unapplied edits such as a label, layout preview or edited
color theme, or if a paste, structure insertion or drawing import is pending.
Let the user finish the operation and save or discard any edits before retrying.

`save` and `exportImage` with
`{ document }` return the named tab (even when it is in the background) or
reject if that tab does not exist. `markSaved({ document?, revision? })`
rejects if the tab does not exist or has moved past `revision`. Without
`{ document }`, `load`, `save`, `exportImage` and `markSaved` use the tab in
front. `undo()` and `redo()` step through that tab's history. Use
`focus(options?)` to return keyboard focus to the canvas after a host action.

The drawing API cannot represent 3D Studio documents. When a Studio tab is
targeted, `save()`, `exportImage()` and `markSaved()` reject. A page with
`onSave` receives drawings only. In Studio, use **Save As** to keep a local
`.rsk3d` or `.rsk3d.json` copy. A downloaded copy leaves unsaved edits marked.

Both `mount()` and `embed()` accept two display options.

- `readOnly: true` shows the drawing with pan and zoom controls. Users cannot
  edit, paste or drop drawings, and `undo()` and `redo()` reject. The host
  can still call `load()`, `save()` and `exportImage()`. This option controls
  interactions. It does not restrict access to the drawing data.
- `theme: "light" | "dark" | "system"` sets the initial interface appearance
  without saving a preference. With `"system"`, the editor follows system
  changes. If the user chooses an interface setting, their choice takes
  precedence for the rest of that mount.

Pages that persist drawings themselves can opt into `onSave` and `onOpen` hooks
on `mount()` or `embed()` instead of the browser's built-in file picker and
download:

```js
const editor = await mount(element, {
  name: "aspirin.rsk",
  onSave: async (format, bytes, { saveAs, name, document, revision }) => {
    // Return true once saved, false if cancelled, or throw on error.
    await saveToBackend(name, format, bytes, { saveAs, document, revision });
    return true;
  },
  onOpen: async () => {
    // Return { data, format?, name? }, null to cancel, or throw on error.
    return { data: await fetchDrawingBytes(), format: "rsk", name: "other.rsk" };
  },
});
```

When `onSave` or `onOpen` is omitted, the editor keeps its built-in browser
save/open behavior and never sends file bytes out of the editor. With another
file open through a browser file handle, **Save As** offers a download to
protect the other file. **Save** can still update the current file directly
when the browser grants write access.

### Optional xTB calculations

To enable the calculation panel and `editor.calculate()`, install the optional
[engine package](https://github.com/Ameyanagi/ReShiki/tree/main/packages/xtb#readme)
alongside the matching editor preview. Pass `createXtb()` to `mount()`,
`embed()` or `<reshiki-editor>`. The editor itself ships without axtb.

```sh
npm install @ameyanagi/reshiki@next @ameyanagi/reshiki-xtb@next
```

```js
import { mount } from "@ameyanagi/reshiki/editor";
import { createXtb } from "@ameyanagi/reshiki-xtb";

const xtb = createXtb();
const editor = await mount(element, { xtb });
await editor.load("CCO", "smiles");

// Snapshots the current drawing (or `{ document }`) via save("rsk") and runs
// on the host provider without replacing the open document.
const result = await editor.calculate({
  method: "gfn2", // "gfn2" | "gfnff" | "gxtb"
  optimize: true,
  frequencies: false,
  maxSteps: 100,
});
```

If you serve the engine, link its
[LGPL notices and source](https://github.com/Ameyanagi/ReShiki/tree/main/packages/xtb#serve-the-worker-and-its-notices)
using `xtbNoticesUrl` from the engine package.

With `<reshiki-editor>`, assign the provider to the `element.xtb` property
(before or after connecting) and call `await element.calculate(options?)`.
With `embed(element, { xtb })`, panel byte requests are bridged opt-in over
`postMessage` to the host provider with cancellation, concurrency (`8`),
input (`4 MiB`), and reply (`64 MiB`) bounds, origin checks, and teardown
handling, while `editor.calculate()` snapshots through `save("rsk")` (up to
`4 MiB`, `maxSteps` `1`–`999`) and runs directly on the host provider.
Destroying the editor, replacing or clearing `element.xtb`, or a fatal crash
aborts any in-flight panel jobs and programmatic `calculate()` calls. Without
`xtb`, no xTB engine is loaded and no xTB iframe messages are exchanged.

`load` takes the same formats as `convert` in
[`@ameyanagi/reshiki-headless`](../headless/README.md#use) and rejects with
the app's message when it cannot read the data; so does `mount` for its
`data`, before the editor starts. `mount` works on a connected element in the
document or inside an open shadow root. `save` and `exportImage` return what
that `convert` would for the drawing in front.

Some inputs import with a change or an assumption. For these, `load` resolves
to `{ warnings }` with the app's messages, and the editor's status bar shows
them after the drawing opens, as the desktop does. The status bar also shows
the warnings for `mount`'s `data`.

```js
const { warnings } = await editor.load("C~C", "smiles");
// ["Bond C1–C2 has any order (~); bond order assumed single"]
```

A page runs one direct editor at a time: the editor and the page share one
thread and one WebAssembly instance, so a concurrent second `mount` rejects
while an editor is active. After `destroy()`, a subsequent `mount` awaits the
previous instance's disposal and can start again, unless the WebAssembly
instance stopped after a fatal runtime error.

Fatal runtime errors (such as a WebAssembly panic or unrecoverable runner
failure) are reported separately from recoverable `onError` font errors via
`onCrash`: pass `onCrash` in `mount` / `embed` options to catch startup or
runtime crashes, or subscribe with `editor.onCrash(callback)`. After a fatal
crash, pending and future calls reject, `isDirty()` keeps its last known value
until `destroy()`, and a direct WebAssembly instance cannot be mounted again on
the same page—recover by reloading the page (or, with `embed()`, destroying and
replacing the iframe). Where browser IndexedDB storage is available, the next
instance may offer recent recovery drafts (see [Storage](#storage)), though
recovery of every edit is not guaranteed (for example, edits from the last
second before a crash or when browser storage is unavailable).

For several editors, style isolation, or crash recovery without reloading the
host page, put each in an iframe:

```js
import { embed } from "@ameyanagi/reshiki/embed";

const editor = embed(document.getElementById("left"));
await editor.ready;
await editor.load("CCO", "smiles");
```

`embed` returns the same methods as `mount`, including `documents()`,
`markSaved()`, `undo()`, `redo()`, `focus()`, `calculate()`, `onTabChange`,
`onCrash`, `name`, `readOnly`, `theme`, optional `xtb`, optional
`{ document, name, protectUnsaved }` options for `load`, `{ document }`
targeting for `save`, `exportImage` and `calculate`, and opted-in `onSave` /
`onOpen` host hooks, sent over `postMessage` (never placing file data in URLs). It takes `onChange`, `onDirtyChange`,
`onTitleChange`, `onTabChange`, `onCrash`, `onSave` and `onOpen` as options
too. By default (when `frameUrl` is omitted), `embed()` creates a same-origin
`srcdoc` iframe backed by the package's bundled `dist/frame.js`,
`dist/frame-worker.js`, and WebAssembly assets referenced with literal
`new URL(..., import.meta.url)` calls, so Vite and webpack production builds
emit and serve all required assets automatically with no inline scripts or
styles and no manual copying of `src/frame.html` (in Vite development when
installed from npm, Vite 7 may need
`optimizeDeps: { exclude: ["@ameyanagi/reshiki"] }` so prebundling does not
break those asset URLs). `embed()` requires a non-opaque page origin (both for the default `srcdoc` frame
and for an explicit `frameUrl`, including same-origin `about:srcdoc`/`about:blank`
hosts that inherit a valid `window.origin`), because `frame.html` pins and
verifies a non-opaque embedding origin; truly opaque hosts (such as `data:`/`file:`
pages or iframes sandboxed without `allow-same-origin`) reject immediately
without creating a frame or listener. `isDirty()` answers at once from the frame's last
report: `false` until `ready` (even if early dirty callbacks fire during
mount), then the frame's state (already updated when `onTabChange` and
`onChange` run, with `onTabChange` before `onChange` and one `onDirtyChange`
call per transition), and `false` again after `destroy()` or a failed/timed-out
startup, which detaches the frame and stops every listener. On a fatal crash
(during startup or while running), the frame reports `{ event: "crash" }`
only to its pinned embedding origin and rejects pending hooks; `embed()`
detaches the crashed frame, notifies `onCrash` listeners once, rejects pending
and future calls promptly, preserves the last known `isDirty()` flag until
explicit `destroy()`, and ignores crash messages from any other source or
origin. To recover in place, call `destroy()` and create a new `embed()` iframe
(which may offer IndexedDB drafts where available, without guaranteeing
recovery). The frame advertises its capabilities in its `ready` message;
against an older `frame.html` that does not, untargeted `load`, `save` and
`exportImage` (and `onCrash` registration) keep behaving as before while
unsupported options and calls (`name`, `readOnly: true`, `theme`, `onSave`,
`onOpen`, `documents()`, `markSaved()`, `undo()`, `redo()`, `focus()`,
`{ document }`, `{ name }`, `{ protectUnsaved: true }`) reject instead of
silently ignoring them, acting on the wrong tab, overwriting unsaved work, or
running editable when read-only was requested. Older frames can send a change without
details. In both the `onChange` option and `editor.onChange(callback)`, check
that `detail` is present before reading its revision or document ID.

Save bytes are posted only to the embedding
page's origin and only when the host opted into `onSave`. The frame keeps the
page's `document.title`; `title` names the iframe for screen readers.

To host the frame separately (for example on another origin), serve
`src/frame.html` with the package's `src` and `dist` folders and pass its URL
as `frameUrl`. The frame answers only the page that embeds it. In `srcdoc`
mode it pins the embedding page's origin via `data-parent` / `window.origin`;
when loaded via `frameUrl`, it learns that page's origin from
`location.ancestorOrigins`, or the referrer in Firefox, so a page on another
origin must not hide its referrer from the frame.

The custom element wraps `mount`:

```html
<script type="module">
  import "@ameyanagi/reshiki/element";
</script>
<reshiki-editor src="caffeine.mol" format="mol" style="height: 680px"></reshiki-editor>
```

It fires `ready`, `change` (carrying `{ source, revision, document }` in
`event.detail`), `error` (`ErrorEvent`) for recoverable font errors or when
`src` cannot be loaded (for example HTTP 404), and `crash` (`ErrorEvent`) for a
fatal runtime crash, and has `load`, `save`, `exportImage`, `calculate`, `documents`,
`markSaved`, `undo` and `redo`, plus optional `xtb` property and `name`,
`read-only` (boolean attribute, or `"true"` / `"false"`), and `theme`
(`"light"`, `"dark"`, or `"system"`) attributes read at mount. `element.focus(options?)` keeps native
synchronous `HTMLElement` focus semantics (returning `undefined`) while
focusing the mounted editor canvas once live.
`await element.ready` resolves to the mounted editor once it runs, or rejects
if it could not start. This promise also works when the `ready` event has
already fired.

Moving `<reshiki-editor>` synchronously within the page keeps the running
editor intact. Disconnecting it from the page aborts in-flight fetches and
loads, destroys the mounted editor, and clears its reference so reconnecting
mounts a fresh editor (including inside an open shadow root, subject to the
single active direct mount per page limit) without late completions from the
previous connection mutating the new one. Changing the `src` or `format`
attribute once the editor runs loads the drawing at `src` in place of the one
in front. Loading does not ask about unsaved changes, so once the file is
fetched the element fires a cancelable `beforeload` event whose `detail` is
`{ src, format, dirty }`; `dirty` is `isDirty()` at that moment. Call
`preventDefault()` to keep the current drawing:

```js
element.addEventListener("beforeload", (event) => {
  if (event.detail.dirty && !confirm("Discard unsaved changes?")) event.preventDefault();
});
element.setAttribute("src", "aspirin.mol");
```

A `src` that cannot be loaded fires `error` and keeps the current drawing.
Removing `src` keeps it too. Of several changes in a row, only the last loads.
If the editor could not start, for example because the first `src` answered
404, changing or re-setting `src`, removing `src`, or reconnecting retries
startup. On a fatal `crash` event, reload the page to start a fresh WebAssembly
instance (or use `embed()` to recover by replacing an iframe).

### Plain HTML page

This example uses the installed npm package without a bundler. Start in an
empty folder with Bun and Python 3 installed:

```sh
bun init -y
bun add @ameyanagi/reshiki @ameyanagi/reshiki-headless
bun -e 'import { convert } from "@ameyanagi/reshiki-headless"; await Bun.write("caffeine.mol", await convert("CN1C=NC2=C1C(=O)N(C(=O)N2C)C", "smiles", "mol"))'
```

Save the following as `index.html` in that folder:

```html
<!doctype html>
<html lang="en">
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>My ReShiki page</title>
  <script type="importmap">
    {
      "imports": {
        "@ameyanagi/reshiki/editor": "./node_modules/@ameyanagi/reshiki/src/editor.js",
        "@ameyanagi/reshiki/element": "./node_modules/@ameyanagi/reshiki/src/element.js",
        "@ameyanagi/reshiki/embed": "./node_modules/@ameyanagi/reshiki/src/embed.js"
      }
    }
  </script>
  <reshiki-editor src="caffeine.mol" format="mol" style="height: 680px"></reshiki-editor>
  <script type="module">
    import "@ameyanagi/reshiki/element";
    const element = document.querySelector("reshiki-editor");
    await element.ready;
    console.log("Ready:", await element.save("smiles"));
  </script>
</html>
```

Serve this folder, including `node_modules`, over HTTP:

```sh
python3 -m http.server 8080 --bind 127.0.0.1
```

Open `http://127.0.0.1:8080/` in Safari or Chrome. The page shows caffeine
(C8H10N4O2), and the browser console prints `Ready:` followed by its SMILES.
Import → Name can preview `ethanol` locally. Python 3's server serves `.wasm`
as `application/wasm`; a production server must do the same.

Keep the package's `src/` and `dist/` folders beside each other when copying
them to a public directory: `src/editor.js` and `src/worker.js` load
`../dist/…`. Adjust the three import-map URLs to that directory together.
The page and package must share an origin for workers; see
[Workers](#workers). Open the HTTP URL, rather than `index.html` as a local file.
The repository's `examples/serve.ts` is a development tool and is not part
of the installed package.

### Fonts

The editor can only draw with fonts loaded into it as bytes: it bundles
Liberation Sans, which has Arial's letter widths and answers to Arial, so
drawings lay out as on the desktop. Text that font lacks falls back to the
fonts below.

- **Chinese, Japanese and Korean text.** The first time a caption, a tab's
  file name or the status line has such characters that no
  loaded font draws, the editor loads a fallback once for that language. If
  the page already has Local Font Access permission (Chrome and Edge), it uses
  the computer's own font, such as Hiragino Sans, Apple SD Gothic Neo or
  PingFang SC, without a prompt. Otherwise it downloads a
  [Noto Sans](https://github.com/notofonts/noto-cjk) Regular subset (SIL Open
  Font License 1.1) from jsDelivr: JP (4.5 MB) for kana and kanji, KR
  (4.6 MB) for Hangul, and SC (8.3 MB) for Bopomofo and for ideographs the
  Japanese font lacks. Pages without such text download nothing. The fonts
  are not bundled in this package.
- **The page's own fonts.** `fonts` takes TrueType or OpenType files (or
  collections) as URLs or bytes. They load before the editor starts, and
  text whose font lacks a glyph falls back to them. URLs on another origin
  need CORS.

```js
await mount(element, {
  fonts: ["/fonts/MyLabels.ttf"],
  cjkFont: "/fonts/NotoSansCJK-Regular.otc", // one self-hosted fallback for every language, or false for none
  onError: (error) => console.warn(error.message), // a font that could not load
});
```

`embed()` takes the same options, with fonts as URLs on the page's own origin
or the frame's; it reports a font from anywhere else, or one whose URL
redirects, through `onError` and does not load it. `mount` follows a font's
redirects unless `fontRedirect` is `"error"`. The custom element
takes `fonts` (URLs separated by spaces) and `cjk-font` (a URL, or `false`)
attributes and fires `error` for a font that could not load. Fonts added this
way also reach `save` and `exportImage` figures.

Each font added with `fonts`, `addFont` or the Japanese fallback is kept in
browser storage (below) and added again on a later visit once a caption needs
it, so the fallback is downloaded once per site rather than once per visit. The editor cannot list
or read the computer's installed fonts by itself: browsers only offer them
through Local Font Access, behind a permission prompt.

### Storage

The editor keeps what the desktop app keeps in its data folder in the
browser's IndexedDB for the page's site (database `reshiki`): appearance
settings, My templates and favorites, saved themes, your abbreviations,
added fonts and recovery drafts. They load before the editor starts, and a change in one tab
reaches the site's other tabs while they run. A tab keeps a change only if the
stored file is still the one it read, so tabs never save over each other; a
save that another tab beat, or one the browser refuses because storage is
full, is undone and the status bar says why. Messages name this storage
"Browser storage". Where the browser offers no storage, as in some private
windows, the editor starts with defaults and saving a setting, template, theme
or abbreviation says that browser storage is unavailable. Clearing the site's
data removes it all.

As in the desktop app, each drawing with unsaved changes has a recovery draft.
The browser checks for changes once a second. A large drawing may take longer
to encode and write to IndexedDB. If the page is reloaded, closed
or crashes, the next page of the site offers the drafts in the status bar: the
number of drafts, the newest drawing's title and its age, with **Restore…**,
**Discard…** and **Dismiss**. **Restore…** lists the drafts by title, date and
atom count and restores the checked ones or all of them as tabs. **Discard…**
asks before deleting the offered drafts permanently, since the browser has no
Trash. **Dismiss** hides the offer until the page is loaded again and keeps
the drafts. Drafts of the site's other open tabs are not offered (this needs
Web Locks, which current browsers have). The page cannot write while it unloads,
so any edits made since the last completed draft can be lost.

### Content Security Policy

On a page with a Content-Security-Policy, the editor needs:

- `script-src 'wasm-unsafe-eval'` (with the source the package is served
  from), or the WebAssembly does not start and the page stays blank;
- `connect-src https://cdn.jsdelivr.net` for the Chinese, Japanese and Korean
  fallback font, unless `cjkFont` names a font on the page's own site or is
  `false`, plus the sites `fonts` and `src` load from;
- `worker-src blob:` on browsers without `scheduler.postTask`, where the
  event loop's timer runs in a small worker made from a `blob:` URL.

The optional, user-confirmed PubChem name lookup also needs
`connect-src https://pubchem.ncbi.nlm.nih.gov`. Omitting it blocks online lookup
without affecting local name parsing. The editor never sends a chemical name
to PubChem until the user confirms that individual lookup.

`style-src` and `script-src` can stay strict (no `'unsafe-inline'`): `mount`,
`<reshiki-editor>`, and default `embed()` (which uses a same-origin `srcdoc`
iframe with an external module script and CSSOM styling) need no inline styles
or inline scripts. Serving `src/frame.html` directly via `frameUrl` still uses
an inline `<style>` and inline module `<script>`, so serve it with matching CSP
or a page of your own.

### Workers

The bundled editor starts a module worker on first use for each kind of
job. These include structure import and cleanup, formula and mass analysis,
InChI, NMR prediction, 3D geometry and optimization, orbital surfaces and
electrostatic potential. The editor also uses workers to prepare drawings
for the clipboard and page PDFs for the browser print dialog.

Opening a native drawing larger than 64 KiB sends its bytes to a worker for
validation and migration. Binary fields come back unpacked so the page can
reuse the decoded data. A newer `load()` cancels the previous native import.

For saves and recovery drafts, the editor captures the drawing and its surface
pictures on the page. A worker measures large imported calculation results
against the file's size allowance, compresses scientific arrays and encodes
binary data such as pictures in Base64. The editor writes small files and
drawings without binary data directly. If the worker cannot start, the editor
finishes that save on the page.

Figure export runs in a lazy module Web Worker, including menu Export and
`save`/`exportImage` figures (PNG, SVG and PDF, plus `save` CDXML/CDX).
It uses the same preparation and export code as the desktop, with all fonts
added to the editor, including fonts restored from storage. Each export uses
a snapshot; later edits do not change it, and destroying the editor cancels
pending API exports. File pickers, downloads and clipboard access stay on the
page thread.

Passing a custom module to `initEditor(module)` or `mount(..., { module })`
keeps figure preparation and native drawing reads and writes in that module.
The editor cannot verify that the bundled render worker matches a custom
build. Naming still uses the configured worker.

The export queue accepts at most eight pending calls per job kind. Loading,
queue waits and export jobs each have a 60-second limit. Request data including
fonts is limited to 128 MiB and returned figure bytes to 512 MiB. A worker
that fails to initialize falls back to the existing page-thread exporter.
An error or timeout after dispatch rejects without repeating the work on
the page. Exports retain the existing raster pixel budgets, with a 1.5 GiB
heap budget in a separate worker from naming.

#### Naming

Name ↔ structure conversion (**Import → Name**, **Name molecule**) runs the
desktop's OPSIN Rust port and naming rules in a module Web Worker,
`src/worker.js`, which loads its own WebAssembly
(`dist/worker/reshiki_web_worker_bg.wasm`) on first use, never at startup.
As on the desktop, naming stops after 15 seconds and retains its 96 MiB heap
budget. Each worker has a 2 GiB memory ceiling, including its 32 MiB stack;
these are bounds, not memory allocated at startup. A stopped worker is replaced
for the next request.

For direct mounts, serve the worker script from the page's origin. The
bundled iframe can load a worker module from a CDN through a local `blob:`
URL if the CDN allows cross-origin requests. Allow the module source in
`script-src` and the worker source in `worker-src` (or `child-src` if it
applies), for example `worker-src 'self' blob:`.

### Demo

```sh
scripts/build_wasm.sh                    # from the repository root
cd packages/editor && bun examples/serve.ts
```

Then open <http://localhost:8080/>, which is the editor alone, filling the
window. <http://localhost:8080/examples/api.html> calls the JavaScript API from
the page's own buttons, and <http://localhost:8080/examples/iframe.html> shows
two editors in iframes. `PORT` picks another port.

The [public demo](https://reshiki.com/demo/) uses the same editor.
`scripts/package_web_demo.sh` adds seven editable examples and offline support.
Save your drawing separately to keep your edits. The offline copy holds only the
demo's own files.

#### Use the demo offline

Offline support belongs to the packaged demo. The npm package and your own
embedded editors do not install a service worker.

- **First visit:** wait for **2D ready offline. Tools download as needed.** The
  editor and examples then open without a connection.
- **Tools on demand:** naming and other larger jobs download one shared worker
  when they need it. On desktop, opening a drawing can start such a job
  automatically. These downloads are not kept for offline use.
- **All tools:** choose **Keep all tools offline**, which shows the download
  size. On a phone, open **Examples & tools** first. Wait for **All tools ready
  offline** before you disconnect.
- **Updates:** a new version takes over after you close every demo tab. If you
  kept all tools, or an earlier demo version saved them, the update installs
  only after it has saved all of them too.
- **Failed saves:** reconnect and choose **Retry**. If the bar asks you to close
  all demo tabs, save your work first.

Limits:

- Without the saved tools, naming needs a connection. You can still save .rsk
  files.
- A cached editor can ask for tools that a newer release has removed from the
  server. Save your work, close all demo tabs and reopen the demo to update.
- Fonts for Chinese, Japanese and Korean text can need a connection even after
  you save all tools.
- To remove the offline copy, clear the site's data in your browser. Save your
  drawings first.

### Phone layout

On a phone, tap **Open editor** in the demo to start the download. Try
[aspirin](https://reshiki.com/demo/open.html?example=aspirin). Choose **Atom**,
pick an element and tap an atom to replace it. **Undo** reverses the edit.
Use two fingers to move or zoom the drawing. In **Select**, double-tap empty
space to fit the whole drawing on screen. With any tool, you can also
choose **Fit drawing** from the top-left menu.

Choose **Select** and tap **Properties** to see the formula, molecular weight
and exact mass. Clear the selection to check the whole drawing, or select
atoms to check just that fragment. ReShiki recalculates implicit hydrogens
at cut bonds. The drawing stays unchanged.

Use the top-left menu to open **Properties** from any drawing tool, switch
drawings, save a ReShiki file or export PNG.
Use the [desktop app](https://reshiki.com/guide/install/) for the full set
of tools.

For embedded editors, the compact layout requires a coarse primary pointer
and a screen with a short side under 600 CSS pixels. It applies when the
editor's shorter side is also under 600 CSS pixels. A narrow iframe on a
desktop or tablet keeps the full layout. Read-only views keep their own
controls. The demo's download prompt belongs to the page. Calling `mount()`
still starts the editor immediately.

### What the browser editor leaves out

- The Assistant and integration with Office and LibreOffice require the
  desktop app. The host page supplies editor updates.
- Print sends a page PDF to the browser's print dialog. The editor can
  report the handoff, but the browser doesn't say whether you printed or
  cancelled. If the browser has no PDF viewer or the host blocks the print
  frame, use **Export pages as PDF…**. An embedded editor needs permission
  to open dialogs and to load `blob:` frames.
- Open and Save use the browser: Open, Insert from file and the drawing style,
  theme, template and picture choosers use the browser's file chooser, and
  files dropped on the editor open or insert as in the desktop app. Save and
  Export download a file under the drawing's name.
- Copying and pasting drawings goes through `navigator.clipboard`, which asks
  for permission to read, and carries PNG, HTML, SVG (Chrome and Edge) and
  text, not PDF, CDX or ChemDraw's own formats. Text fields copy, cut and
  paste plain text; their paste uses the browser's paste event and needs no
  permission.
- Input methods (Japanese, Chinese and Korean) type into text fields and
  captions through a hidden textarea that the editor adds to the element.
  Typing atom labels straight onto the drawing, without a text field, takes
  keys only, not composed text.
- Only Liberation Sans and a small subset of DejaVu Sans for the interface's
  key and arrow symbols are bundled, so drawing symbols they lack, such as ℃,
  ⇌ and superscript ⁺ and ⁻, need a font from `fonts`. Chinese, Japanese and
  Korean text loads a fallback (see [Fonts](#fonts)).
- Shortcuts follow the desktop app, with ⌘ as Command on a Mac, except
  three that browsers keep for their own tabs: New is Alt+N, Close tab Alt+W
  and next/previous tab Alt+] / Alt+[ (⌃N, ⌃W, ⌃] / ⌃[ on a Mac).
- Work outside the [worker jobs](#workers), including assembling a large
  snapshot and painting the result, still runs on the page thread. If workers
  are unavailable, some jobs run on the page and can pause interaction.
- Without WebGPU, lines are drawn without antialiasing: WebGL2 loses most
  canvases with it.

## Test

```sh
cd packages/editor
bun test
```

Pull request CI runs these tests after Clippy for wasm32 in the **Browser
build (wasm32)** job of the Checks workflow. See
[Development](../../docs/development.md#ci).

To check the packaged demo with Playwright and Chromium, run
`node browser-tests/phone.mjs /path/to/unpacked/demo` from this package.
The test simulates touch input, rotation and narrow screens. For startup time
and gesture performance, measure on the target device.
