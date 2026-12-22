// <reshiki-view>: a read-only 2D picture of a drawing or structure, drawn by
// renderSvg. Importing this module defines it.
//
//   <reshiki-view src="scheme.rsk" alt="Claisen rearrangement"></reshiki-view>
//
// The picture is shown as an <img> from a blob URL, never inlined, so
// nothing in it can run or reach the page. Drag, the arrow keys, or two
// fingers pan; pinch, Ctrl/⌘ with the wheel, or + and - zoom; 0, Home or a
// double click fit. A plain wheel scrolls the page.
import { renderSvg } from "./index.js";

const ATTRIBUTES = ["src", "format", "theme", "alt", "controls"];
const ZOOM = [0.5, 8];
// CSS pixels an arrow key pans.
const STEP = 40;

const clamp = (value, [low, high]) => Math.min(high, Math.max(low, value));
const superseded = () => new DOMException("A later load replaced this one", "AbortError");

// The theme's colours live in private properties; a page's --reshiki-view-*
// values win. Without `theme` the page's color-scheme decides. A themed
// picture sits on its own paper, so light ink never lands on a light page.
const STYLE = `
:host{display:flex;flex-direction:column;position:relative;font:14px/1.4 system-ui,sans-serif}
:host([hidden]){display:none}
.frame{--v-ink:var(--reshiki-view-ink,light-dark(#15171c,#e9ecf1));
  --v-muted:var(--reshiki-view-muted,light-dark(#5b6270,#9aa3b2));
  --v-bar:var(--reshiki-view-bar,light-dark(#f4f6f9,#171b22));
  --v-border:var(--reshiki-view-border,light-dark(#d9dde3,#2c323c));
  --v-accent:var(--reshiki-view-accent,light-dark(#3a78bd,#70a9e6));
  --v-button:var(--reshiki-view-button,light-dark(#fff,#0f1217));
  display:flex;flex-direction:column;flex:1;min-height:0;color:var(--v-ink)}
.frame.light{color-scheme:light;--v-paper:#fff}
.frame.dark{color-scheme:dark;--v-paper:#0f1217}
.stage{position:relative;flex:1;min-height:var(--reshiki-view-min-height,200px);overflow:hidden;
  background:var(--reshiki-view-background,var(--v-paper,transparent));
  outline:none;cursor:grab;touch-action:pan-x pan-y}
.stage.zoomed{touch-action:none}
.stage.moving{cursor:grabbing}
.stage:focus-visible{box-shadow:inset 0 0 0 3px var(--v-accent)}
.picture{position:absolute;left:0;top:0;max-width:none;display:block;user-select:none;
  -webkit-user-drag:none;pointer-events:none}
.status{position:absolute;left:8px;bottom:6px;margin:0;font-size:12.5px;color:var(--v-muted);
  pointer-events:none}
.bar{display:flex;gap:6px;align-items:center;justify-content:flex-end;padding:6px 8px;
  background:var(--v-bar);border-top:1px solid var(--v-border)}
[hidden]{display:none!important}
button{font:inherit;color:inherit;background:var(--v-button);border:1px solid var(--v-border);
  border-radius:6px;min-height:32px;min-width:32px;padding:2px 8px;cursor:pointer}
button:focus-visible{outline:2px solid var(--v-accent);outline-offset:1px}
.hint{position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%)}
`;

const TEMPLATE = `
<div class="frame" part="frame">
  <div class="stage" part="stage" tabindex="0" role="img" aria-roledescription="drawing"
    aria-describedby="hint">
    <img class="picture" part="picture" alt="" draggable="false" hidden>
    <p class="status" part="status" role="status"></p>
  </div>
  <p class="hint" id="hint">Drag or use the arrow keys to pan; plus and minus zoom; 0 fits.</p>
  <div class="bar" part="bar" hidden>
    <button type="button" part="button zoom-out" aria-label="Zoom out">−</button>
    <button type="button" part="button zoom-in" aria-label="Zoom in">+</button>
    <button type="button" part="button fit" aria-label="Fit">Fit</button>
  </div>
</div>`;

export class ReshikiView extends HTMLElement {
  static observedAttributes = ATTRIBUTES;

  #root;
  #stage;
  #img;
  // Source attributes changed while out of the page, applied when it is back.
  #pending = new Set();
  // Counts renders, so a slow one never replaces a later one.
  #loads = 0;
  // Renders waiting for the element to be in the page before they decode.
  #waiters = [];
  // The latest render: its source and its outcome. Unset while a src
  // download stands in for it.
  #latest;
  // The content shown or being drawn: { data, format }.
  #source;
  // The src download under way.
  #fetching;
  // The picture, its URL while in the page, and its size in picture units.
  #blob;
  #url;
  #size;
  #zoom = 1;
  // CSS pixels the picture's centre sits from the stage's.
  #pan = [0, 0];
  // Whether the next picture shown starts fitted: new content does.
  #refit = false;
  #pointers = new Map();
  #gesture = false;
  #resize = new ResizeObserver(() => this.#place());

  constructor() {
    super();
    this.#root = this.attachShadow({ mode: "open" });
    this.#root.innerHTML = `<style>${STYLE}</style>${TEMPLATE}`;
    this.#stage = this.#root.querySelector(".stage");
    this.#img = this.#root.querySelector(".picture");
    this.#label();
    this.#wire();
  }

  /** Draws `data` in place of the current content; `format` defaults to the
   * `format` attribute, else `rsk`. Resolves once it is shown; rejects with
   * the render's error, or an AbortError if a later load replaced it. */
  load(data, format) {
    this.#fetching?.abort();
    this.#fetching = undefined;
    // This replaces attribute changes made before it, src's download included;
    // it already draws with the current theme and format.
    this.#pending.clear();
    return this.#show({ data, format: format ?? this.#format() }, true);
  }

  /** Zoom and pan back to the whole picture. */
  fit() {
    this.#zoom = 1;
    this.#pan = [0, 0];
    this.#place();
  }

  zoomIn() {
    this.#zoomBy(1.25);
  }

  zoomOut() {
    this.#zoomBy(0.8);
  }

  connectedCallback() {
    this.#resize.observe(this.#stage);
    this.#attach();
    const pending = [...this.#pending];
    this.#pending.clear();
    if (pending.includes("src") || pending.includes("format")) this.#fromSrc();
    else if (pending.includes("theme")) this.#redraw();
  }

  // A move disconnects and reconnects the element at once; only let go if it
  // is still out of the page afterwards.
  disconnectedCallback() {
    queueMicrotask(() => {
      if (this.isConnected) return;
      this.#resize.disconnect();
      this.#pointers.clear();
      this.#gesture = false;
      this.#stage.classList.remove("moving");
      // An unfinished download starts again when the element is back.
      if (this.#fetching) {
        this.#fetching.abort();
        this.#fetching = undefined;
        this.#pending.add("src");
      }
      this.#detach();
    });
  }

  attributeChangedCallback(name, before, now) {
    if (before === now) return;
    if (name === "alt") this.#label();
    else if (name === "controls") this.#$(".bar").hidden = !this.hasAttribute("controls");
    // Content from load() keeps showing when there is no src to read again.
    else if (name === "format" && !this.hasAttribute("src")) return;
    else if (!this.isConnected) this.#pending.add(name);
    else if (name === "theme") this.#redraw();
    else this.#fromSrc();
  }

  #$(selector) {
    return this.#root.querySelector(selector);
  }

  #format() {
    return this.getAttribute("format") ?? "rsk";
  }

  #theme() {
    const theme = this.getAttribute("theme");
    return theme === "light" || theme === "dark" ? theme : undefined;
  }

  #label() {
    this.#stage.setAttribute("aria-label", this.getAttribute("alt") || "Drawing");
  }

  #status(text = "") {
    this.#$(".status").textContent = text;
  }

  async #fromSrc() {
    this.#fetching?.abort();
    this.#fetching = undefined;
    const src = this.getAttribute("src");
    // The old content is gone: a theme change must not draw it again, and a
    // render of it still under way is superseded. Its picture stays up until
    // the new one replaces it, or the download fails.
    const load = this.#supersede();
    this.#latest = undefined;
    this.#source = undefined;
    if (!src) {
      this.#clear();
      return this.#status();
    }
    const fetching = (this.#fetching = new AbortController());
    this.#status("Loading…");
    try {
      const response = await fetch(new URL(src, document.baseURI), { signal: fetching.signal });
      if (!response.ok) throw new Error(`Could not load ${src}: HTTP ${response.status}`);
      const data = new Uint8Array(await response.arrayBuffer());
      if (load !== this.#loads) return;
      this.#fetching = undefined;
      await this.#show({ data, format: this.#format() }, true);
    } catch (error) {
      if (this.#fetching === fetching) this.#fetching = undefined;
      // A failed render has reported itself; a replaced load stays quiet.
      if (error.name === "AbortError" || error.reported || load !== this.#loads) return;
      this.#fail(error);
    }
  }

  // The same content again, as the theme now asks; the camera stays. A
  // download under way draws with the new theme by itself.
  #redraw() {
    if (this.#fetching || !this.#source) return;
    this.#show(this.#source, false).catch(() => {});
  }

  // Draws `source`, and settles once it, or the same source drawn again, is
  // on the page. A newer source rejects it with an AbortError. Out of the
  // page it waits to be back before it decodes.
  #show(source, fresh) {
    const load = this.#supersede();
    this.#source = source;
    if (fresh) {
      this.#refit = true;
      this.#status("Loading…");
    }
    const done = (async () => {
      const theme = this.#theme();
      let svg;
      try {
        svg = await renderSvg(source.data, source.format, theme ? { theme } : {});
      } catch (error) {
        if (load !== this.#loads) return this.#after(source);
        this.#fail(error);
        throw Object.assign(error, { reported: true });
      }
      if (load !== this.#loads) return this.#after(source);
      const box = svg
        .match(/<svg\b[^>]*?\bviewBox="([^"]*)"/)?.[1]
        .split(/[\s,]+/)
        .map(Number);
      this.#size = box?.length === 4 && box[2] > 0 && box[3] > 0 ? [box[2], box[3]] : [1, 1];
      // Swapped without hiding, so a redraw does not flicker.
      if (this.#url) URL.revokeObjectURL(this.#url);
      this.#url = undefined;
      this.#blob = new Blob([svg], { type: "image/svg+xml" });
      this.#$(".frame").classList.remove("light", "dark");
      if (theme) this.#$(".frame").classList.add(theme);
      if (this.#refit) {
        this.#refit = false;
        this.#zoom = 1;
        this.#pan = [0, 0];
      }
      // A decode cut short by a newer render or by leaving the page tries
      // again once that settles; any other failure is the picture's own.
      for (;;) {
        if (load !== this.#loads) return this.#after(source);
        this.#attach();
        const url = this.#url;
        if (!url) {
          await new Promise((wake) => this.#waiters.push(wake));
          continue;
        }
        try {
          await this.#img.decode();
        } catch (error) {
          if (load === this.#loads && url === this.#url) {
            this.#fail(error);
            throw Object.assign(error, { reported: true });
          }
        }
        if (load === this.#loads && url === this.#url) break;
      }
      this.#status();
      this.dispatchEvent(new Event("load"));
    })();
    this.#latest = { source, done };
    return done;
  }

  // A replaced render: the newer one settles it if it draws the same source.
  #after(source) {
    if (this.#latest?.source === source) return this.#latest.done;
    throw superseded();
  }

  // Starts a render or download that replaces any before it, and wakes
  // renders waiting for the page so they can see that.
  #supersede() {
    this.#loads += 1;
    this.#wake();
    return this.#loads;
  }

  #wake() {
    for (const wake of this.#waiters.splice(0)) wake();
  }

  // A failure shows no picture, never an older one.
  #fail(error) {
    this.#clear();
    this.#status(error.message);
    this.dispatchEvent(new ErrorEvent("error", { error, message: error.message }));
  }

  // The picture's URL lives only while the element is in the page.
  #attach() {
    if (!this.isConnected || !this.#blob || this.#url) return;
    this.#url = URL.createObjectURL(this.#blob);
    this.#img.src = this.#url;
    this.#img.hidden = false;
    this.#place();
    this.#wake();
  }

  #clear() {
    this.#blob = undefined;
    this.#size = undefined;
    this.#detach();
  }

  #detach() {
    if (!this.#url) return;
    URL.revokeObjectURL(this.#url);
    this.#url = undefined;
    this.#img.removeAttribute("src");
    this.#img.hidden = true;
  }

  // Zoom 1 fits the whole picture in the stage; zooming resizes the <img>,
  // so the SVG is drawn sharp at every size.
  #place() {
    const zoomed = this.#zoom > 1;
    this.#stage.classList.toggle("zoomed", zoomed);
    if (!this.#size) return;
    const { clientWidth: width, clientHeight: height } = this.#stage;
    const [w, h] = this.#size;
    const scale = Math.min(width / w, height / h) * this.#zoom;
    const [pw, ph] = [w * scale, h * scale];
    Object.assign(this.#img.style, {
      width: `${pw}px`,
      height: `${ph}px`,
      transform: `translate(${(width - pw) / 2 + this.#pan[0]}px, ${(height - ph) / 2 + this.#pan[1]}px)`,
    });
  }

  // Zoom by `factor`, keeping the point under (x, y) in place.
  #zoomBy(factor, x, y) {
    const zoom = clamp(this.#zoom * factor, ZOOM);
    const stage = this.#stage.getBoundingClientRect();
    const [dx, dy] =
      x === undefined
        ? [0, 0]
        : [x - stage.left - stage.width / 2, y - stage.top - stage.height / 2];
    const ratio = zoom / this.#zoom;
    this.#zoom = zoom;
    this.#pan = [dx - (dx - this.#pan[0]) * ratio, dy - (dy - this.#pan[1]) * ratio];
    this.#place();
  }

  #panBy(dx, dy) {
    this.#pan = [this.#pan[0] + dx, this.#pan[1] + dy];
    this.#place();
  }

  #wire() {
    const stage = this.#stage;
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
        this.#pointers.set(event.pointerId, now);
        this.#panBy(now[0] - last[0], now[1] - last[1]);
      } else {
        // Two fingers: their spread zooms, their midpoint pans.
        const [a, b] = [...this.#pointers.values()];
        this.#pointers.set(event.pointerId, now);
        const [c, d] = [...this.#pointers.values()];
        const spread =
          Math.hypot(c[0] - d[0], c[1] - d[1]) / (Math.hypot(a[0] - b[0], a[1] - b[1]) || 1);
        const mid = [(c[0] + d[0]) / 2, (c[1] + d[1]) / 2];
        this.#panBy(mid[0] - (a[0] + b[0]) / 2, mid[1] - (a[1] + b[1]) / 2);
        this.#zoomBy(spread, ...mid);
      }
      if (!this.#gesture) stage.classList.add("moving");
      this.#gesture = true;
    });
    // A release, a cancel, or capture lost to the page ends a pointer.
    const release = (event) => {
      if (this.#pointers.delete(event.pointerId) && !this.#pointers.size) {
        this.#gesture = false;
        stage.classList.remove("moving");
      }
    };
    for (const type of ["pointerup", "pointercancel", "lostpointercapture"]) {
      stage.addEventListener(type, release);
    }
    stage.addEventListener("dblclick", () => this.fit());
    // Only Ctrl/⌘ with the wheel zooms (a trackpad pinch sends Ctrl); a plain
    // wheel scrolls the page.
    stage.addEventListener(
      "wheel",
      (event) => {
        if (!(event.ctrlKey || event.metaKey)) return;
        event.preventDefault();
        this.#zoomBy(Math.exp(-event.deltaY / 300), event.clientX, event.clientY);
      },
      { passive: false },
    );
    // Tab and Escape always leave the view free to move focus on.
    stage.addEventListener("keydown", (event) => {
      if (event.altKey || event.ctrlKey || event.metaKey) return;
      const pans = {
        ArrowLeft: [STEP, 0],
        ArrowRight: [-STEP, 0],
        ArrowUp: [0, STEP],
        ArrowDown: [0, -STEP],
      };
      if (pans[event.key]) this.#panBy(...pans[event.key]);
      else if (event.key === "+" || event.key === "=") this.zoomIn();
      else if (event.key === "-") this.zoomOut();
      else if (event.key === "0" || event.key === "Home") this.fit();
      else return;
      event.preventDefault();
    });
    const press = (part, action) => this.#$(`[part~=${part}]`).addEventListener("click", action);
    press("zoom-in", () => this.zoomIn());
    press("zoom-out", () => this.zoomOut());
    press("fit", () => this.fit());
  }
}

if (!customElements.get("reshiki-view")) customElements.define("reshiki-view", ReshikiView);
