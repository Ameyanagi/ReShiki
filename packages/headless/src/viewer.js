// <reshiki-viewer>: a scene from openScene as an element a reader can turn,
// zoom and, on a reaction path, scrub or play. Importing this module defines
// it. Every viewer on a page shares the package's one rendering worker.
//
//   <reshiki-viewer src="claisen.rsk" orbital="HOMO" frame="TS"></reshiki-viewer>
//
// One finger or the mouse turns the model, as the desktop does; pinch,
// Ctrl/⌘ with the wheel, or the buttons zoom; two fingers, or Shift with a
// drag, pan. A plain wheel scrolls the page. While it turns, the viewer draws
// the turning mesh, then the full picture once it rests.
import { BUILDING, PLAYING } from "./api.js";
import { openScene } from "./index.js";

const CONTROLS = ["frame", "play", "picker", "iso", "zoom", "reset"];
const SOURCE = ["src", "format", "result"];
const ATTRIBUTES = [
  ...SOURCE,
  "orbital",
  "orbitals",
  "iso",
  "colors",
  "frame",
  "rotation",
  "theme",
  "controls",
];
const ISO = [0.005, 0.2];
const ZOOM = [0.5, 8];
// Milliseconds after the last move before the full picture is drawn, and
// after the last wheel turn before a wheel zoom counts as done.
const REST = 150;
// Path playback: about 15 frames a second.
const PLAY = 1000 / 15;
// Radians a pixel of drag turns the model, as on the desktop canvas.
const TURN = 0.01;
// Degrees an arrow key turns it.
const STEP = 10;

const invalid = (message) => Object.assign(new Error(message), { code: "invalid_arguments" });
// One download per file for every viewer loading it at once, so a page of
// panels on one file fetches it once. A settled download is forgotten: a
// later load asks the browser, and its cache, again. Each viewer gets its
// own error, so each reports a failed download.
const downloads = new Map();
const download = (src) => {
  const url = new URL(src, document.baseURI).href;
  let file = downloads.get(url);
  if (!file) {
    file = fetch(url)
      .then(async (response) => {
        if (!response.ok) throw new Error(`Could not load ${src}: HTTP ${response.status}`);
        return new Uint8Array(await response.arrayBuffer());
      })
      .finally(() => downloads.delete(url));
    downloads.set(url, file);
  }
  return file.catch((error) => {
    throw new Error(error.message, { cause: error });
  });
};
// Quaternions are [w, x, y, z], as the scene takes them.
const compose = ([aw, ax, ay, az], [bw, bx, by, bz]) => [
  aw * bw - ax * bx - ay * by - az * bz,
  aw * bx + ax * bw + ay * bz - az * by,
  aw * by - ax * bz + ay * bw + az * bx,
  aw * bz + ax * by - ay * bx + az * bw,
];
const axis = (angle, i) => {
  const q = [Math.cos(angle / 2), 0, 0, 0];
  q[i + 1] = Math.sin(angle / 2);
  return q;
};
// The desktop's turn: a drag right turns the front right, a drag down tips
// the top towards the reader.
const turn = (rotation, dx, dy) => {
  const q = compose(compose(axis(dx * TURN, 1), axis(dy * TURN, 0)), rotation);
  const norm = Math.hypot(...q);
  return q.map((v) => v / norm);
};
const clamp = (value, [low, high]) => Math.min(high, Math.max(low, value));
// The isovalue slider runs 0–1000 on a log scale.
const isoAt = (position) => ISO[0] * (ISO[1] / ISO[0]) ** (position / 1000);
const isoPosition = (iso) => (1000 * Math.log(iso / ISO[0])) / Math.log(ISO[1] / ISO[0]);
// "HOMO−1", "α HOMO" and "homo-1" all as "HOMO-1".
const plain = (label) =>
  label
    .replace(/^[αβ] /, "")
    .replaceAll("−", "-")
    .toUpperCase();
// An attribute's orbital: an index, `ibo:2`, or a name such as HOMO-1, after
// `beta:` for the beta column of an open shell.
const pick = (token) => {
  const [, spin, rest] = token.match(/^(?:(alpha|beta):)?(.+)$/i);
  const orbital = /^\d+$/.test(rest)
    ? Number(rest)
    : /^ibo:?\d+$/i.test(rest)
      ? { ibo: Number(rest.replace(/\D/g, "")) }
      : rest;
  return spin ? { orbital, spin: spin.toLowerCase() } : { orbital };
};
const token = (entry) =>
  (entry.spin === "beta" ? "beta:" : "") +
  (typeof entry.orbital === "object" ? `ibo:${entry.orbital.ibo}` : String(entry.orbital));
// Whether a listed orbital (with its `index` in its spin column) is the one
// an attribute names.
// Without a spin, an attribute names `unprefixed`: the alpha column, or the
// only column a file keeps, as showOrbitals reads it.
const names = (entry, { orbital, spin }, unprefixed) =>
  (entry.spin ?? "alpha") === (spin ?? unprefixed) &&
  (typeof orbital === "string"
    ? plain(entry.label) === plain(orbital)
    : typeof orbital === "object"
      ? entry.orbital?.ibo === orbital.ibo
      : entry.index === orbital);
// Frontier offset of a canonical label: HOMO−1 is -1, LUMO is 1.
const frontier = (label) => {
  const match = plain(label).match(/^(HOMO|LUMO)([-+]\d+)?$/);
  if (!match) return undefined;
  return (match[1] === "HOMO" ? 0 : 1) + Number(match[2] ?? 0);
};
const list = (value) =>
  (value ?? "")
    .trim()
    .split(/[\s,]+/)
    .filter(Boolean);

// The theme's colours live in private properties; a page's
// --reshiki-viewer-* values win over both themes.
const STYLE = `
:host{display:flex;flex-direction:column;position:relative;font:14px/1.4 system-ui,sans-serif}
:host([hidden]){display:none}
.frame{--v-ink:var(--reshiki-viewer-ink,#15171c);--v-muted:var(--reshiki-viewer-muted,#5b6270);
  --v-bar:var(--reshiki-viewer-bar,#f4f6f9);--v-border:var(--reshiki-viewer-border,#d9dde3);
  --v-accent:var(--reshiki-viewer-accent,#3a78bd);--v-button:var(--reshiki-viewer-button,#fff)}
.frame.dark{--v-ink:var(--reshiki-viewer-ink,#e9ecf1);--v-muted:var(--reshiki-viewer-muted,#9aa3b2);
  --v-bar:var(--reshiki-viewer-bar,#171b22);--v-border:var(--reshiki-viewer-border,#2c323c);
  --v-accent:var(--reshiki-viewer-accent,#70a9e6);--v-button:var(--reshiki-viewer-button,#0f1217)}
.frame{display:flex;flex-direction:column;flex:1;min-height:0;color:var(--v-ink)}
.stage{position:relative;flex:1;min-height:var(--reshiki-viewer-min-height,280px);
  touch-action:none;cursor:grab;outline:none;overflow:hidden}
.stage.moving{cursor:grabbing}
.stage:focus-visible{box-shadow:inset 0 0 0 3px var(--v-accent)}
.picture,.picture>svg{position:absolute;inset:0;width:100%;height:100%;display:block}
.status{position:absolute;left:8px;bottom:6px;margin:0;font-size:12.5px;color:var(--v-muted);
  pointer-events:none}
.bar{display:flex;flex-wrap:wrap;gap:6px 10px;align-items:center;padding:6px 8px;
  background:var(--v-bar);border-top:1px solid var(--v-border)}
.bar[hidden],[hidden]{display:none!important}
button,select{font:inherit;color:inherit;background:var(--v-button);
  border:1px solid var(--v-border);border-radius:6px;min-height:32px;min-width:32px;padding:2px 8px}
button{cursor:pointer}
select{max-width:16em;text-overflow:ellipsis}
button:focus-visible,select:focus-visible,input:focus-visible{outline:2px solid var(--v-accent);outline-offset:1px}
.group{display:flex;align-items:center;gap:6px;min-width:0}
.scrub{flex:1 1 12em}
input[type=range]{accent-color:var(--v-accent);min-width:6em;flex:1}
output{font-variant-numeric:tabular-nums;color:var(--v-muted);white-space:nowrap;font-size:12.5px}
.hint{position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%)}
`;

const TEMPLATE = `
<div class="frame" part="frame">
  <div class="stage" part="stage" tabindex="0" role="img" aria-roledescription="3D model"
    aria-describedby="hint">
    <div class="picture" part="picture"></div>
    <p class="status" part="status" role="status"></p>
  </div>
  <p class="hint" id="hint">Drag or use the arrow keys to turn; plus and minus zoom; Home resets.</p>
  <div class="bar" part="bar">
    <div class="group scrub" data-control="frame">
      <button type="button" part="button play" data-control="play" aria-label="Play" aria-pressed="false">▶</button>
      <input type="range" part="frame" aria-label="Path frame" min="0" value="0">
      <output part="frame-label"></output>
    </div>
    <select part="picker" data-control="picker" aria-label="Orbital"></select>
    <div class="group" data-control="iso">
      <input type="range" part="iso" aria-label="Isovalue" min="0" max="1000">
      <output part="iso-label"></output>
    </div>
    <div class="group" data-control="zoom">
      <button type="button" part="button zoom-out" aria-label="Zoom out">−</button>
      <button type="button" part="button zoom-in" aria-label="Zoom in">+</button>
      <button type="button" part="button fit" aria-label="Fit">Fit</button>
    </div>
    <button type="button" part="button reset" data-control="reset">Reset</button>
  </div>
</div>`;

export class ReshikiViewer extends HTMLElement {
  static observedAttributes = ATTRIBUTES;

  #root;
  #scene;
  #ready;
  #settle;
  // Whether this connection started a load; a move keeps it.
  #opened = false;
  // Counts loads, so a slow fetch or open never replaces a later one.
  #loads = 0;
  // Attributes changed while out of the page, applied when it is back.
  #pending = new Set();
  // Stops the scene's listeners and the page-wide ones.
  #listening;
  #rotation = [1, 0, 0, 0];
  #frame;
  #zoom = 1;
  #pan = [0, 0];
  #iso = 0.05;
  #shown = [];
  #entries = [];
  // The spin column an orbital without `beta:` names.
  #unprefixed = "alpha";
  #moving = false;
  #rest;
  #wheeling;
  #playing;
  #pointers = new Map();
  // Whether the pointer gesture under way has changed the view.
  #gesture = false;
  #base;
  // Each view change is a revision; a picture lands only for the latest.
  // View changes made while a picture renders join one next revision, so
  // the picture in flight is never more than one behind.
  #revision = 0;
  #rendering = 0;
  #committed = 0;
  #painting = false;
  #waiters = [];
  // Counts orbital selections; the latest one's outcome is the one shown.
  #selection = 0;
  #showing = Promise.resolve();
  // The scene's orbital request in flight; selections made meanwhile wait,
  // and only the latest is sent.
  #requesting;
  // The `colors` value last warned about, so an unchanged one warns once.
  #warned;

  constructor() {
    super();
    this.#root = this.attachShadow({ mode: "open" });
    this.#root.innerHTML = `<style>${STYLE}</style>${TEMPLATE}`;
    this.#ready = new Promise((resolve, reject) => (this.#settle = { resolve, reject }));
    this.#ready.catch(() => {});
    this.#wire();
  }

  /** The open scene, once loaded. */
  get scene() {
    return this.#scene;
  }

  /** Settles with the scene once its first orbital is drawn, or rejects
   * with the first load's error. */
  get ready() {
    return this.#ready;
  }

  get rotation() {
    return [...this.#rotation];
  }

  set rotation(value) {
    this.#rotation = this.#unit(value) ?? this.#rotation;
    this.#paint();
  }

  get frame() {
    return this.#frame;
  }

  set frame(value) {
    this.#setFrame(value);
    this.#paint();
  }

  get zoom() {
    return this.#zoom;
  }

  set zoom(value) {
    this.#zoom = clamp(Number(value) || 1, ZOOM);
    this.#place();
  }

  get iso() {
    return this.#iso;
  }

  set iso(value) {
    this.setAttribute("iso", String(value));
  }

  /** Back to the starting rotation, zoom and frame. */
  reset() {
    this.#rotation = this.#unit(list(this.getAttribute("rotation")).map(Number)) ?? [1, 0, 0, 0];
    this.fit();
    this.#paint();
  }

  /** Zoom and pan back to the whole model. */
  fit() {
    this.#zoom = 1;
    this.#pan = [0, 0];
    this.#place();
  }

  connectedCallback() {
    this.#listen();
    const pending = [...this.#pending];
    this.#pending.clear();
    if (!this.#opened || pending.some((name) => SOURCE.includes(name))) this.#load();
    else for (const name of pending) this.#apply(name, this.getAttribute(name));
  }

  // A move disconnects and reconnects the element at once; only close the
  // scene if it is still out of the page afterwards.
  disconnectedCallback() {
    queueMicrotask(() => {
      if (this.isConnected) return;
      this.#stop();
      this.#listening?.abort();
      this.#listening = undefined;
      this.#pointers.clear();
      clearTimeout(this.#rest);
      clearTimeout(this.#wheeling);
      this.#moving = false;
      this.#$(".stage").classList.remove("moving");
      this.#opened = false;
      this.#loads += 1;
      this.#dispose();
    });
  }

  attributeChangedCallback(name, before, now) {
    if (before === now) return;
    if (this.isConnected) this.#apply(name, now);
    else this.#pending.add(name);
  }

  #apply(name, now) {
    if (SOURCE.includes(name)) this.#load();
    else if (name === "orbital" || name === "iso" || name === "colors") this.#select();
    else if (name === "orbitals") {
      this.#fillPicker();
      this.#bar();
    } else if (name === "frame") {
      this.#setFrame(now);
      this.#paint();
    } else if (name === "rotation") {
      this.#rotation = this.#unit(list(now).map(Number)) ?? this.#rotation;
      this.#paint();
    } else if (name === "controls") this.#bar();
    else if (name === "theme") this.#paint();
  }

  #$(selector) {
    return this.#root.querySelector(selector);
  }

  #unit(value) {
    if (!Array.isArray(value) || value.length !== 4 || !value.every(Number.isFinite)) return;
    const norm = Math.hypot(...value);
    return norm > 1e-6 ? value.map((v) => v / norm) : undefined;
  }

  #theme() {
    const theme = this.getAttribute("theme") ?? "auto";
    if (theme === "light" || theme === "dark") return theme;
    return matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }

  // Reports an error once, however many waits it reaches.
  #error(error, status = error.message) {
    if (error.reported) return;
    error.reported = true;
    this.#status(status);
    this.dispatchEvent(new ErrorEvent("error", { error, message: error.message }));
  }

  #status(text = "") {
    this.#$(".status").textContent = text;
  }

  #changed() {
    this.dispatchEvent(
      new CustomEvent("change", {
        detail: {
          rotation: this.rotation,
          frame: this.#frame,
          orbital: this.#shown.map(({ orbital, spin }) => ({ orbital, ...(spin ? { spin } : {}) })),
          iso: this.#iso,
          zoom: this.#zoom,
        },
      }),
    );
  }

  // Page-wide listeners: the colour scheme and reduced motion.
  #listen() {
    if (this.#listening) return;
    this.#listening = new AbortController();
    const { signal } = this.#listening;
    matchMedia("(prefers-color-scheme: dark)").addEventListener(
      "change",
      () => {
        if ((this.getAttribute("theme") ?? "auto") === "auto") this.#paint();
      },
      { signal },
    );
    matchMedia("(prefers-reduced-motion: reduce)").addEventListener("change", () => this.#bar(), {
      signal,
    });
  }

  // Closes the scene; pictures still awaited for it never come.
  #dispose() {
    this.#scene?.close().catch(() => {});
    this.#scene = undefined;
    const gone = Object.assign(new Error("The viewer opened another scene"), { reported: true });
    for (const waiter of this.#waiters.splice(0)) waiter.reject(gone);
  }

  async #load() {
    this.#opened = true;
    const load = ++this.#loads;
    const current = () => load === this.#loads && this.isConnected;
    this.#stop();
    this.#dispose();
    this.#$(".picture").textContent = "";
    this.#entries = [];
    this.#shown = [];
    this.#requesting = undefined;
    this.#bar();
    const src = this.getAttribute("src");
    if (!src) return this.#status();
    this.#status("Loading…");
    try {
      const result = this.getAttribute("result")?.trim();
      if (result !== undefined && !/^\d+$/.test(result)) {
        throw invalid(`result must be a calculation result's index, not "${result}"`);
      }
      const data = await download(src);
      if (!current()) return;
      const path = new URL(src, document.baseURI).pathname;
      const format =
        this.getAttribute("format") ?? (/\.(molden|mold)$/i.test(path) ? "molden" : "rsk");
      const scene = await openScene(
        data,
        format,
        result === undefined ? {} : { result: Number(result) },
      );
      if (!current()) {
        scene.close().catch(() => {});
        return;
      }
      this.#scene = scene;
      scene.addEventListener("built", () => this.#paint(), { signal: this.#listening.signal });
      this.#rotation = this.#unit(list(this.getAttribute("rotation")).map(Number)) ?? [1, 0, 0, 0];
      this.#frame = undefined;
      this.#setFrame(this.getAttribute("frame"));
      this.#fillPicker();
      this.#bar();
      // The molecule first; the orbital follows once its mesh is built.
      await this.#paint();
      this.#select();
      // An orbital asked for meanwhile decides `ready` instead, even one an
      // `error` listener asks for a microtask or a task after a failure.
      for (let showing; showing !== this.#showing;) {
        showing = this.#showing;
        try {
          await showing;
        } catch (error) {
          await new Promise((resolve) => setTimeout(resolve));
          if (showing === this.#showing) throw error;
        }
      }
      if (current()) this.#settle.resolve(scene);
    } catch (error) {
      if (!current()) return;
      this.#settle.reject(error);
      this.#error(error);
    }
  }

  #select() {
    this.#showing = this.#show();
    this.#showing.catch(() => {});
  }

  // The orbitals the `orbital` attribute names, at the `iso` attribute's
  // isovalue; HOMO by default, or the first the file can draw. Settles once
  // their picture is on the page, or rejects, reported, if it cannot be. A
  // selection replaced meanwhile settles quietly and leaves the status.
  async #show() {
    const scene = this.#scene;
    if (!scene) return;
    const selection = ++this.#selection;
    // A selection waiting while the element is out of the page is dropped.
    const current = () =>
      scene === this.#scene && selection === this.#selection && this.isConnected;
    this.#iso = clamp(Number(this.getAttribute("iso")) || 0.05, ISO);
    const drawable = scene.orbitals.filter((entry) => entry.available);
    const named = list(this.getAttribute("orbital")).map(pick);
    if (!named.length && !drawable.length) {
      this.#shown = [];
      this.#syncControls();
      return this.#status("Orbital needs full results");
    }
    const picks = named.length
      ? named
      : drawable.some((entry) => plain(entry.label) === "HOMO")
        ? [{ orbital: "HOMO" }]
        : [pick(token(drawable[0]))];
    // A pair that is not two #rrggbb colours leaves its orbital in the
    // theme's, with a warning; the pairs after it keep their orbitals.
    const text = this.getAttribute("colors") ?? "";
    const colors = list(text);
    const warn = text !== this.#warned;
    this.#warned = undefined;
    this.#shown = picks.map((picked, index) => {
      const pair = colors.slice(2 * index, 2 * index + 2);
      if (pair.length === 2 && pair.every((color) => /^#[0-9a-f]{6}$/i.test(color)))
        return { ...picked, iso: this.#iso, colors: pair };
      if (pair.length) {
        this.#warned = text;
        if (warn)
          console.warn(
            `reshiki-viewer: colors "${pair.join(" ")}" is not a pair of #rrggbb colours; orbital ${index + 1} keeps the theme's`,
          );
      }
      return { ...picked, iso: this.#iso };
    });
    this.#syncControls();
    this.#status("Building orbital…");
    try {
      while (this.#requesting) {
        await this.#requesting.catch(() => {});
        if (!current()) return;
      }
      const request = (this.#requesting = scene.showOrbitals(this.#shown));
      await request.finally(() => {
        if (this.#requesting === request) this.#requesting = undefined;
      });
      if (!current()) return;
      await this.#paint();
      if (current()) this.#status();
    } catch (error) {
      if (!current()) return;
      this.#error(error, error.code === "failed" ? "Orbital needs full results" : error.message);
      // An `error` listener may already have asked for another orbital.
      if (current()) throw error;
    }
  }

  #setFrame(value) {
    const path = this.#scene?.path;
    if (!path) return;
    const named = { R: path.reactant, TS: path.ts, P: path.product };
    const text = String(value ?? "").toUpperCase();
    const index = text in named ? named[text] : /^\d+$/.test(text) ? Number(text) : undefined;
    this.#frame = clamp(index ?? this.#frame ?? path.ts, [0, path.frames - 1]);
    this.#syncControls();
  }

  // The picker's orbitals: those `orbitals` names, else HOMO−3…LUMO+3 that
  // the file can draw and a path's localized orbitals. Each canonical
  // orbital keeps its index in its spin column, as an attribute writes it.
  #fillPicker() {
    const scene = this.#scene;
    const select = this.#$("select");
    select.textContent = "";
    if (!scene) return;
    const counts = {};
    const indexed = scene.orbitals.map((entry) => {
      if (typeof entry.orbital === "object") return entry;
      const spin = entry.spin ?? "alpha";
      counts[spin] = (counts[spin] ?? -1) + 1;
      return { ...entry, index: counts[spin] };
    });
    this.#unprefixed = counts.alpha === undefined && counts.beta !== undefined ? "beta" : "alpha";
    const drawable = indexed.filter((entry) => entry.available);
    const named = list(this.getAttribute("orbitals")).map(pick);
    this.#entries = named.length
      ? drawable.filter((entry) => named.some((picked) => names(entry, picked, this.#unprefixed)))
      : drawable.filter((entry) => {
          if (typeof entry.orbital === "object") return true;
          const offset = frontier(entry.label);
          return offset !== undefined && offset >= -3 && offset <= 4;
        });
    for (const [i, entry] of this.#entries.entries())
      select.append(new Option(entry.label, String(i)));
    select.append(
      Object.assign(new Option("Several", "several"), { disabled: true, hidden: true }),
    );
    this.#syncControls();
  }

  // Controls follow the view: the frame slider, picker and isovalue.
  #syncControls() {
    const path = this.#scene?.path;
    const slider = this.#$("input[part=frame]");
    if (path) {
      slider.max = String(path.frames - 1);
      slider.value = String(this.#frame ?? path.ts);
      const mark =
        this.#frame === path.ts
          ? " · TS‡"
          : this.#frame === path.reactant
            ? " · R"
            : this.#frame === path.product
              ? " · P"
              : "";
      this.#$("output[part=frame-label]").value = `${this.#frame + 1} / ${path.frames}${mark}`;
    }
    const select = this.#$("select");
    const chosen =
      this.#shown.length === 1
        ? this.#entries.findIndex((entry) => names(entry, this.#shown[0], this.#unprefixed))
        : -1;
    select.value = chosen >= 0 ? String(chosen) : "several";
    this.#$("input[part=iso]").value = String(isoPosition(this.#iso));
    this.#$("output[part=iso-label]").value = `iso ${this.#iso.toPrecision(2)}`;
    const label = this.#shown.length
      ? (this.#entries[chosen]?.label ?? this.#shown.map((spec) => String(spec.orbital)).join(", "))
      : "Molecule";
    this.#$(".stage").setAttribute(
      "aria-label",
      path ? `${label}, frame ${this.#frame + 1}` : label,
    );
  }

  // Which controls show: all, or those `controls` lists; frames and playback
  // only on a path, and no playback for readers who reduce motion.
  #bar() {
    const named = list(this.getAttribute("controls"));
    const wanted = (control) => !this.hasAttribute("controls") || named.includes(control);
    const path = !!this.#scene?.path;
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (still) this.#stop();
    const show = {
      frame: path && wanted("frame"),
      play: path && wanted("play") && !still,
      picker: wanted("picker") && this.#entries.length > 0,
      iso: wanted("iso") && this.#entries.length > 0,
      zoom: wanted("zoom"),
      reset: wanted("reset"),
    };
    for (const control of CONTROLS) this.#$(`[data-control=${control}]`).hidden = !show[control];
    // The play button sits in the frame group: show the group for either.
    this.#$("[data-control=frame]").hidden = !show.frame && !show.play;
    this.#$("input[part=frame]").hidden = !show.frame;
    this.#$("output[part=frame-label]").hidden = !show.frame;
    this.#$(".bar").hidden = !Object.values(show).some(Boolean);
  }

  // Asks for a picture of the current view. Settles once it, or a later
  // view's, is on the page; rejects if its render fails. Without a scene
  // there is nothing to draw: the scene's load paints.
  #paint() {
    if (!this.#scene) return Promise.resolve();
    if (!this.#painting || this.#revision === this.#rendering) this.#revision += 1;
    const wanted = this.#revision;
    const done = new Promise((resolve, reject) => this.#waiters.push({ wanted, resolve, reject }));
    done.catch(() => {});
    this.#draw();
    return done;
  }

  // One render at a time, and the latest view renders next. A picture whose
  // view changed while it rendered is one revision behind: it lands while
  // the reader turns or scrubs, so the model keeps moving, and is dropped
  // otherwise. Its waiters settle with the next picture.
  async #draw() {
    if (this.#painting) return;
    this.#painting = true;
    try {
      while (this.#scene && this.#committed < this.#revision) {
        const scene = this.#scene;
        const revision = (this.#rendering = this.#revision);
        const settle = (outcome, value) => {
          this.#waiters = this.#waiters.filter((waiter) => {
            if (waiter.wanted > revision) return true;
            waiter[outcome](value);
            return false;
          });
        };
        let svg;
        try {
          svg = await scene.render({
            rotation: this.#rotation,
            theme: this.#theme(),
            quality: this.#moving || this.#playing ? "turning" : "full",
            ...(scene.path ? { frame: this.#frame } : {}),
          });
        } catch (error) {
          if (scene !== this.#scene) continue;
          this.#committed = revision;
          this.#error(error);
          settle("reject", error);
          continue;
        }
        if (scene !== this.#scene) continue;
        if (revision < this.#revision && !this.#moving) continue;
        this.#$(".frame").classList.toggle("dark", this.#theme() === "dark");
        this.#$(".picture").innerHTML = svg;
        this.#base = undefined;
        this.#place();
        this.#committed = revision;
        settle("resolve");
      }
    } finally {
      this.#painting = false;
    }
  }

  // Zoom and pan move the picture's viewBox: the SVG stays sharp, and its
  // lines grow with it, as zooming into a figure does.
  #place() {
    const svg = this.#$(".picture > svg");
    if (!svg) return;
    this.#base ??= svg
      .getAttribute("viewBox")
      ?.split(/[\s,]+/)
      .map(Number);
    const [x, y, w, h] = this.#base ?? [];
    if (!Number.isFinite(w)) return;
    const [pw, ph] = [w / this.#zoom, h / this.#zoom];
    const [cx, cy] = [x + w / 2 + this.#pan[0], y + h / 2 + this.#pan[1]];
    svg.setAttribute("viewBox", `${cx - pw / 2} ${cy - ph / 2} ${pw} ${ph}`);
  }

  // Picture units per CSS pixel at the current zoom.
  #scale() {
    const stage = this.#$(".stage");
    const side = Math.min(stage.clientWidth, stage.clientHeight) || 1;
    return (this.#base?.[2] ?? side) / this.#zoom / side;
  }

  // Zoom by `factor`, keeping the point under (px, py) in place.
  #zoomBy(factor, px, py) {
    const zoom = clamp(this.#zoom * factor, ZOOM);
    const stage = this.#$(".stage").getBoundingClientRect();
    const [dx, dy] =
      px === undefined
        ? [0, 0]
        : [px - stage.left - stage.width / 2, py - stage.top - stage.height / 2];
    const before = this.#scale();
    this.#zoom = zoom;
    const after = this.#scale();
    this.#pan = [this.#pan[0] + dx * (before - after), this.#pan[1] + dy * (before - after)];
    this.#place();
  }

  #panBy(dx, dy) {
    const scale = this.#scale();
    this.#pan = [this.#pan[0] - dx * scale, this.#pan[1] - dy * scale];
    this.#place();
  }

  // Turning draws the turning mesh; the full picture follows at rest.
  #move() {
    this.#moving = true;
    this.#$(".stage").classList.add("moving");
    clearTimeout(this.#rest);
    this.#rest = setTimeout(() => {
      this.#moving = false;
      this.#$(".stage").classList.remove("moving");
      this.#paint();
    }, REST);
    this.#paint();
  }

  // Plays from reactant to product, whichever way the indices run, and
  // starts over after the product. An end the path did not reach is the
  // far end of the path. A tick while a picture renders, or while the
  // frame's sample builds, is skipped, so every frame shown lands with its
  // own orbital.
  #play() {
    const path = this.#scene?.path;
    if (!path || this.#playing) return;
    const last = path.frames - 1;
    const start = path.reactant ?? (path.product === 0 ? last : 0);
    const end = path.product ?? (start === last ? 0 : last);
    const step = Math.sign(end - start) || 1;
    const over = (end - this.#frame) * step <= 0 || (this.#frame - start) * step < 0;
    this.#playing = setInterval(() => {
      if (this.#painting || this.#scene?.[BUILDING]?.()) return;
      this.#frame = this.#frame === end ? start : this.#frame + step;
      this.#syncControls();
      this.#paint();
    }, PLAY);
    // Starting over draws the reactant first, and builds its sample.
    if (over) {
      this.#frame = start;
      this.#syncControls();
      this.#paint();
    }
    // The whole path is meshed now, each sample in turn with the frames.
    this.#scene[PLAYING]?.(true);
    const button = this.#$("[data-control=play]");
    button.textContent = "❚❚";
    button.setAttribute("aria-label", "Pause");
    button.setAttribute("aria-pressed", "true");
  }

  #stop() {
    if (!this.#playing) return;
    clearInterval(this.#playing);
    this.#playing = undefined;
    this.#scene?.[PLAYING]?.(false);
    const button = this.#$("[data-control=play]");
    button.textContent = "▶";
    button.setAttribute("aria-label", "Play");
    button.setAttribute("aria-pressed", "false");
    this.#paint();
  }

  // `change` fires once per finished gesture, key press or control.
  #wire() {
    const stage = this.#$(".stage");
    stage.addEventListener("pointerdown", (event) => {
      if (event.pointerType === "mouse" && event.button !== 0 && event.button !== 1) return;
      stage.setPointerCapture(event.pointerId);
      if (!this.#pointers.size) this.#gesture = false;
      this.#pointers.set(event.pointerId, [event.clientX, event.clientY]);
    });
    stage.addEventListener("pointermove", (event) => {
      const last = this.#pointers.get(event.pointerId);
      if (!last) return;
      const now = [event.clientX, event.clientY];
      if (this.#pointers.size === 1) {
        const [dx, dy] = [now[0] - last[0], now[1] - last[1]];
        this.#pointers.set(event.pointerId, now);
        if (event.shiftKey || event.buttons === 4) {
          if (!this.#zoomable()) return;
          this.#panBy(dx, dy);
        } else {
          this.#rotation = turn(this.#rotation, dx, dy);
          this.#move();
        }
        this.#gesture = true;
        return;
      }
      // Two fingers: their spread zooms, their midpoint pans.
      const [a, b] = [...this.#pointers.values()];
      this.#pointers.set(event.pointerId, now);
      const [c, d] = [...this.#pointers.values()];
      if (!this.#zoomable()) return;
      const spread =
        Math.hypot(c[0] - d[0], c[1] - d[1]) / (Math.hypot(a[0] - b[0], a[1] - b[1]) || 1);
      const mid = [(c[0] + d[0]) / 2, (c[1] + d[1]) / 2];
      this.#panBy(mid[0] - (a[0] + b[0]) / 2, mid[1] - (a[1] + b[1]) / 2);
      this.#zoomBy(spread, ...mid);
      this.#gesture = true;
    });
    // A release, a cancel, or capture lost to the page ends a pointer.
    const release = (event) => {
      if (this.#pointers.delete(event.pointerId) && !this.#pointers.size && this.#gesture) {
        this.#gesture = false;
        this.#changed();
      }
    };
    for (const type of ["pointerup", "pointercancel", "lostpointercapture"]) {
      stage.addEventListener(type, release);
    }
    stage.addEventListener("dblclick", () => {
      this.reset();
      this.#changed();
    });
    // Only Ctrl/⌘ with the wheel zooms (a trackpad pinch sends Ctrl); a plain
    // wheel scrolls the page. A run of wheel turns is one gesture.
    stage.addEventListener(
      "wheel",
      (event) => {
        if (!(event.ctrlKey || event.metaKey) || !this.#zoomable()) return;
        event.preventDefault();
        this.#zoomBy(Math.exp(-event.deltaY / 300), event.clientX, event.clientY);
        clearTimeout(this.#wheeling);
        this.#wheeling = setTimeout(() => this.#changed(), REST);
      },
      { passive: false },
    );
    // Tab and Escape always leave the viewer free to move focus on.
    stage.addEventListener("keydown", (event) => {
      if (event.altKey || event.ctrlKey || event.metaKey) return;
      const step = (STEP * Math.PI) / 180 / TURN;
      const turns = {
        ArrowLeft: [-step, 0],
        ArrowRight: [step, 0],
        ArrowUp: [0, -step],
        ArrowDown: [0, step],
      };
      const path = this.#scene?.path;
      if (turns[event.key]) {
        this.#rotation = turn(this.#rotation, ...turns[event.key]);
        this.#move();
      } else if ((event.key === "+" || event.key === "=") && this.#zoomable()) this.#zoomBy(1.25);
      else if (event.key === "-" && this.#zoomable()) this.#zoomBy(0.8);
      else if (event.key === "0" && this.#zoomable()) this.fit();
      else if (event.key === "Home") this.reset();
      else if ((event.key === "PageUp" || event.key === "PageDown") && path) {
        this.#stop();
        this.#setFrame(this.#frame + (event.key === "PageUp" ? -1 : 1));
        this.#move();
      } else {
        if (event.key === "Escape" && this.#playing) {
          this.#stop();
          this.#changed();
        }
        return;
      }
      event.preventDefault();
      this.#changed();
    });

    const slider = this.#$("input[part=frame]");
    slider.addEventListener("input", () => {
      this.#stop();
      this.#setFrame(slider.value);
      this.#move();
    });
    slider.addEventListener("change", () => this.#changed());
    this.#$("[data-control=play]").addEventListener("click", () => {
      if (this.#playing) this.#stop();
      else this.#play();
      this.#changed();
    });
    const select = this.#$("select");
    select.addEventListener("change", () => {
      const entry = this.#entries[Number(select.value)];
      if (!entry) return;
      this.setAttribute("orbital", token(entry));
      this.#changed();
    });
    const iso = this.#$("input[part=iso]");
    // The label follows the thumb; the mesh is built once it is let go.
    iso.addEventListener("input", () => {
      this.#$("output[part=iso-label]").value = `iso ${isoAt(Number(iso.value)).toPrecision(2)}`;
    });
    iso.addEventListener("change", () => {
      this.setAttribute("iso", isoAt(Number(iso.value)).toPrecision(2));
      this.#changed();
    });
    const press = (selector, action) =>
      this.#$(selector).addEventListener("click", () => {
        action();
        this.#changed();
      });
    press("[part~=zoom-in]", () => this.#zoomBy(1.25));
    press("[part~=zoom-out]", () => this.#zoomBy(0.8));
    press("[part~=fit]", () => this.fit());
    press("[data-control=reset]", () => this.reset());
  }

  #zoomable() {
    return !this.hasAttribute("controls") || list(this.getAttribute("controls")).includes("zoom");
  }
}

if (!customElements.get("reshiki-viewer")) customElements.define("reshiki-viewer", ReshikiViewer);
