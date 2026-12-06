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
import { openScene } from "./index.js";

const CONTROLS = ["frame", "play", "picker", "iso", "zoom", "reset"];
const ATTRIBUTES = ["src", "format", "result", "orbital", "orbitals", "iso", "frame"];
const VIEW = ["rotation", "theme", "controls"];
const ISO = [0.005, 0.2];
const ZOOM = [0.5, 8];
// Milliseconds after the last move before the full picture is drawn.
const REST = 150;
// Path playback: about 15 frames a second.
const PLAY = 1000 / 15;
// Radians a pixel of drag turns the model, as on the desktop canvas.
const TURN = 0.01;
// Degrees an arrow key turns it.
const STEP = 10;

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
// "HOMO−1" and "α HOMO" as an attribute would write them: "HOMO-1".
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
// Whether a listed orbital is the one an attribute names.
const names = (entry, { orbital, spin }) =>
  (spin === undefined || (entry.spin ?? "alpha") === spin) &&
  (typeof orbital === "string"
    ? plain(entry.label) === orbital.toUpperCase()
    : typeof orbital === "object"
      ? entry.orbital?.ibo === orbital.ibo
      : entry.orbital === orbital);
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

const STYLE = `
:host{display:flex;flex-direction:column;position:relative;
  --reshiki-viewer-ink:#15171c;--reshiki-viewer-muted:#5b6270;--reshiki-viewer-bar:#f4f6f9;
  --reshiki-viewer-border:#d9dde3;--reshiki-viewer-accent:#3a78bd;--reshiki-viewer-button:#fff;
  color:var(--reshiki-viewer-ink);font:14px/1.4 system-ui,sans-serif}
:host([hidden]){display:none}
.dark{--reshiki-viewer-ink:#e9ecf1;--reshiki-viewer-muted:#9aa3b2;--reshiki-viewer-bar:#171b22;
  --reshiki-viewer-border:#2c323c;--reshiki-viewer-accent:#70a9e6;--reshiki-viewer-button:#0f1217}
.frame{display:flex;flex-direction:column;flex:1;min-height:0;color:var(--reshiki-viewer-ink)}
.stage{position:relative;flex:1;min-height:var(--reshiki-viewer-min-height,280px);
  touch-action:none;cursor:grab;outline:none;overflow:hidden}
.stage.moving{cursor:grabbing}
.stage:focus-visible{box-shadow:inset 0 0 0 3px var(--reshiki-viewer-accent)}
.picture,.picture>svg{position:absolute;inset:0;width:100%;height:100%;display:block}
.status{position:absolute;left:8px;bottom:6px;margin:0;font-size:12.5px;color:var(--reshiki-viewer-muted);
  pointer-events:none}
.bar{display:flex;flex-wrap:wrap;gap:6px 10px;align-items:center;padding:6px 8px;
  background:var(--reshiki-viewer-bar);border-top:1px solid var(--reshiki-viewer-border)}
.bar[hidden],[hidden]{display:none!important}
button,select{font:inherit;color:inherit;background:var(--reshiki-viewer-button);
  border:1px solid var(--reshiki-viewer-border);border-radius:6px;min-height:32px;min-width:32px;padding:2px 8px}
button{cursor:pointer}
select{max-width:16em;text-overflow:ellipsis}
button:focus-visible,select:focus-visible,input:focus-visible{outline:2px solid var(--reshiki-viewer-accent);outline-offset:1px}
.group{display:flex;align-items:center;gap:6px;min-width:0}
.scrub{flex:1 1 12em}
input[type=range]{accent-color:var(--reshiki-viewer-accent);min-width:6em;flex:1}
output{font-variant-numeric:tabular-nums;color:var(--reshiki-viewer-muted);white-space:nowrap;font-size:12.5px}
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
  static observedAttributes = [...ATTRIBUTES, ...VIEW];

  #root;
  #scene;
  #ready;
  #settle;
  // Whether this connection started a load; a move keeps it.
  #opened = false;
  // Counts loads, so a slow fetch or open never replaces a later one.
  #loads = 0;
  // Stops the scene's listeners and the page-wide ones.
  #listening;
  #rotation = [1, 0, 0, 0];
  #frame;
  #zoom = 1;
  #pan = [0, 0];
  #iso = 0.05;
  #shown = [];
  #entries = [];
  #moving = false;
  #rest;
  #painting = false;
  #again = false;
  #playing;
  #pointers = new Map();
  #base;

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
    this.#changed();
  }

  /** Zoom and pan back to the whole model. */
  fit() {
    this.#zoom = 1;
    this.#pan = [0, 0];
    this.#place();
  }

  connectedCallback() {
    this.#listen();
    if (!this.#opened) this.#load();
  }

  // A move disconnects and reconnects the element at once; only close the
  // scene if it is still out of the page afterwards.
  disconnectedCallback() {
    queueMicrotask(() => {
      if (this.isConnected) return;
      this.#stop();
      this.#listening?.abort();
      this.#listening = undefined;
      this.#opened = false;
      this.#loads += 1;
      this.#scene?.close().catch(() => {});
      this.#scene = undefined;
    });
  }

  attributeChangedCallback(name, before, now) {
    if (before === now || !this.isConnected) return;
    if (["src", "format", "result"].includes(name)) this.#load();
    else if (["orbital", "iso"].includes(name)) this.#show();
    else if (name === "orbitals") this.#fillPicker();
    else if (name === "frame") {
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

  #error(error) {
    this.#status(error.message);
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

  async #load() {
    this.#opened = true;
    const load = ++this.#loads;
    const current = () => load === this.#loads && this.isConnected;
    this.#stop();
    const previous = this.#scene;
    this.#scene = undefined;
    previous?.close().catch(() => {});
    this.#$(".picture").textContent = "";
    this.#bar();
    const src = this.getAttribute("src");
    if (!src) return;
    this.#status("Loading…");
    try {
      const response = await fetch(src);
      if (!response.ok) throw new Error(`Could not load ${src}: HTTP ${response.status}`);
      const data = new Uint8Array(await response.arrayBuffer());
      const format =
        this.getAttribute("format") ?? (/\.(molden|mold)$/i.test(src) ? "molden" : "rsk");
      const result = this.getAttribute("result");
      const scene = await openScene(data, format, result == null ? {} : { result: Number(result) });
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
      await this.#show();
      if (current()) this.#settle.resolve(scene);
    } catch (error) {
      if (!current()) return;
      this.#settle.reject(error);
      this.#error(error);
    }
  }

  // The orbitals the `orbital` attribute names, at the `iso` attribute's
  // isovalue; HOMO by default, or the first the file can draw.
  async #show() {
    const scene = this.#scene;
    if (!scene) return;
    this.#iso = clamp(Number(this.getAttribute("iso")) || 0.05, ISO);
    const drawable = scene.orbitals.filter((entry) => entry.available);
    const named = list(this.getAttribute("orbital")).map(pick);
    const picks = named.length
      ? named
      : drawable.some((entry) => plain(entry.label) === "HOMO")
        ? [{ orbital: "HOMO" }]
        : drawable.slice(0, 1).map((entry) => pick(token(entry)));
    this.#shown = picks.map((picked) => ({ ...picked, iso: this.#iso }));
    this.#syncControls();
    if (!drawable.length) {
      this.#status(scene.orbitals.length ? "Orbital needs full results" : "");
      return;
    }
    this.#status("Building orbital…");
    try {
      await scene.showOrbitals(this.#shown);
      if (scene !== this.#scene) return;
      this.#status();
      await this.#paint();
    } catch (error) {
      if (scene !== this.#scene) return;
      this.#status(error.code === "failed" ? "Orbital needs full results" : error.message);
      if (error.code !== "failed") this.#error(error);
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
  // the file can draw and a path's localized orbitals.
  #fillPicker() {
    const scene = this.#scene;
    const select = this.#$("select");
    select.textContent = "";
    if (!scene) return;
    const drawable = scene.orbitals.filter((entry) => entry.available);
    const named = list(this.getAttribute("orbitals")).map(pick);
    this.#entries = named.length
      ? drawable.filter((entry) => named.some((picked) => names(entry, picked)))
      : drawable.filter((entry) => {
          if (typeof entry.orbital === "object") return true;
          const offset = frontier(entry.label);
          return offset !== undefined && offset >= -3 && offset <= 4;
        });
    for (const [i, entry] of this.#entries.entries()) {
      const option = new Option(entry.label, String(i));
      select.append(option);
    }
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
        ? this.#entries.findIndex((entry) => names(entry, this.#shown[0]))
        : -1;
    select.value = chosen >= 0 ? String(chosen) : "several";
    this.#$("input[part=iso]").value = String(isoPosition(this.#iso));
    this.#$("output[part=iso-label]").value = `iso ${this.#iso.toPrecision(2)}`;
    const stage = this.#$(".stage");
    const label = this.#shown.length
      ? (this.#entries[chosen]?.label ?? this.#shown.map((spec) => String(spec.orbital)).join(", "))
      : "Molecule";
    stage.setAttribute("aria-label", path ? `${label}, frame ${this.#frame + 1}` : label);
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
    for (const control of CONTROLS) {
      const element = this.#$(`[data-control=${control}]`);
      element.hidden = !show[control];
    }
    // The play button sits in the frame group: show the group for either.
    this.#$("[data-control=frame]").hidden = !show.frame && !show.play;
    this.#$("input[part=frame]").hidden = !show.frame;
    this.#$("output[part=frame-label]").hidden = !show.frame;
    this.#$(".bar").hidden = !Object.values(show).some(Boolean);
  }

  // One render at a time: a change made meanwhile draws once it is done, at
  // the latest view, so the picture drops frames instead of trailing.
  async #paint() {
    const scene = this.#scene;
    if (!scene) return;
    if (this.#painting) {
      this.#again = true;
      return;
    }
    this.#painting = true;
    try {
      do {
        this.#again = false;
        const svg = await scene.render({
          rotation: this.#rotation,
          theme: this.#theme(),
          quality: this.#moving || this.#playing ? "turning" : "full",
          ...(scene.path ? { frame: this.#frame } : {}),
        });
        if (scene !== this.#scene) return;
        this.#$(".frame").classList.toggle("dark", this.#theme() === "dark");
        const picture = this.#$(".picture");
        picture.innerHTML = svg;
        this.#base = undefined;
        this.#place();
      } while (this.#again);
    } catch (error) {
      if (scene === this.#scene) this.#error(error);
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
      this.#changed();
    }, REST);
    this.#paint();
  }

  #play() {
    const path = this.#scene?.path;
    if (!path || this.#playing) return;
    const start = path.reactant ?? 0;
    const end = path.product ?? path.frames - 1;
    if (this.#frame >= end) this.#frame = start;
    this.#playing = setInterval(() => {
      this.#frame = this.#frame >= end ? start : this.#frame + 1;
      this.#syncControls();
      this.#paint();
    }, PLAY);
    const button = this.#$("[data-control=play]");
    button.textContent = "❚❚";
    button.setAttribute("aria-label", "Pause");
    button.setAttribute("aria-pressed", "true");
  }

  #stop() {
    if (!this.#playing) return;
    clearInterval(this.#playing);
    this.#playing = undefined;
    const button = this.#$("[data-control=play]");
    button.textContent = "▶";
    button.setAttribute("aria-label", "Play");
    button.setAttribute("aria-pressed", "false");
    this.#paint();
    this.#changed();
  }

  #wire() {
    const stage = this.#$(".stage");
    stage.addEventListener("pointerdown", (event) => {
      if (event.pointerType === "mouse" && event.button !== 0 && event.button !== 1) return;
      stage.setPointerCapture(event.pointerId);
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
          if (this.#zoomable()) this.#panBy(dx, dy);
          return;
        }
        this.#rotation = turn(this.#rotation, dx, dy);
        this.#move();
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
    });
    const release = (event) => {
      if (this.#pointers.delete(event.pointerId) && !this.#pointers.size && !this.#moving)
        this.#changed();
    };
    stage.addEventListener("pointerup", release);
    stage.addEventListener("pointercancel", release);
    stage.addEventListener("dblclick", () => this.reset());
    // Only Ctrl/⌘ with the wheel zooms (a trackpad pinch sends Ctrl); a plain
    // wheel scrolls the page.
    stage.addEventListener(
      "wheel",
      (event) => {
        if (!(event.ctrlKey || event.metaKey) || !this.#zoomable()) return;
        event.preventDefault();
        this.#zoomBy(Math.exp(-event.deltaY / 300), event.clientX, event.clientY);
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
        if (event.key === "Escape") this.#stop();
        return;
      }
      event.preventDefault();
    });

    const slider = this.#$("input[part=frame]");
    slider.addEventListener("input", () => {
      this.#stop();
      this.#setFrame(slider.value);
      this.#move();
    });
    this.#$("[data-control=play]").addEventListener("click", () =>
      this.#playing ? this.#stop() : this.#play(),
    );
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
    this.#$("[part~=zoom-in]").addEventListener("click", () => this.#zoomBy(1.25));
    this.#$("[part~=zoom-out]").addEventListener("click", () => this.#zoomBy(0.8));
    this.#$("[part~=fit]").addEventListener("click", () => this.fit());
    this.#$("[data-control=reset]").addEventListener("click", () => this.reset());
  }

  #zoomable() {
    return !this.hasAttribute("controls") || list(this.getAttribute("controls")).includes("zoom");
  }
}

if (!customElements.get("reshiki-viewer")) customElements.define("reshiki-viewer", ReshikiViewer);
