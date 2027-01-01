import { createFigureWorker } from "./figure-worker.js";
import { createBackend } from "./scenes.js";

const invalid = (message) => Object.assign(new Error(message), { code: "invalid_arguments" });
// The rule the renderer checks, so a bad prefix fails here, before it is sent.
const PREFIX = /^[A-Za-z][\w-]{0,63}$/;
const VIEW = ["rotation", "theme", "background", "quality", "idPrefix", "frame", "surface", "size"];
const FRAMES = ["R", "TS", "P"];
// The calling thread's backend: no worker could start.
const DIRECT = 0;
// Orbital samples a path builds past the frame drawn last's: a few, or the
// whole path once it has played.
const NEAR = 2;
const AHEAD = 30;
// The viewer's switch for a scene's playback (not public): while it plays,
// each frame's own sample is built between frames, as soon as it is reached,
// and every sample built is kept.
export const PLAYING = Symbol("playing");
// True while a playing scene's frame waits for its sample's build in the
// worker, so playback holds that frame until the build's picture lands.
export const BUILDING = Symbol("building");

// Dependency injection keeps loader and transport checks independent of Wasm.
export function createApi({ load, wasm, createWorker, workerOptions = {} }) {
  const binary = new Set(["png", "pdf", "cdx"]);
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  const fonts = [];
  let loading;
  let renderer;
  let local;
  let scenes = 0;
  // A fresh ID prefix per picture, so copies inlined in one page never share
  // definitions; 64 random bits keep it apart from other copies of the package
  // (other frames or workers) without any coordination. Drawn on first use, so
  // loading the package needs no `crypto`.
  let session;
  let pictures = 0;
  const idPrefix = (prefix) => {
    if (prefix == null) {
      session ??= Array.from(crypto.getRandomValues(new Uint8Array(8)), (byte) =>
        byte.toString(36).padStart(2, "0"),
      ).join("");
      return `r${session}${(++pictures).toString(36)}`;
    }
    if (typeof prefix === "string" && PREFIX.test(prefix)) return prefix;
    throw invalid("idPrefix must be a letter followed by up to 63 letters, digits, - or _");
  };
  const bytes = (data) => (typeof data === "string" ? encoder.encode(data) : data);
  const figure = (operation, args, options) => {
    renderer ??= createFigureWorker({
      module: () => wasm.workerModule(),
      direct: (name, values) => (local ??= createBackend(wasm))[name](...values),
      fonts,
      createWorker,
      ...workerOptions,
    });
    return renderer.run(operation, args, options);
  };
  async function open(operation, inputs) {
    await api.init();
    const id = ++scenes;
    // The scene lives where it opened: that worker, or this thread.
    const [info, pin] = await figure(operation, [id, ...inputs], {
      report: true,
    });
    // Set as soon as close() is called, even if that close must be retried.
    let closed = false;
    let closing;
    let building = false;
    // A call made while a build ran asks for another look once it settles:
    // the frame drawn last may have moved past the window that build saw.
    let again = false;
    let ahead = NEAR;
    let playing = false;
    // Counts selections the scene took, so a build begun before one stays
    // quiet; `showing` settles once the latest orbital change has.
    let selection = 0;
    let showing = Promise.resolve();
    // Drops the build waiting for a quiet worker: on close, or to let one
    // take turns with a playing path's frames instead.
    let waiting = new AbortController();
    const scene = new EventTarget();
    // A path builds its other samples one per background job, nearest the
    // frame drawn last first, and says when that frame has a nearer one.
    // While it plays, a frame's own sample is built before the next frame
    // instead. Without a worker they would block this thread, so only the
    // frame drawn last gets its own sample.
    const build = () => {
      if (info.kind !== "path" || closed) return;
      // Raw renders already mesh the exact frame on the calling thread.
      const raw = operation === "openOrbitals";
      if (raw && pin === DIRECT) return;
      if (building) {
        again = true;
        return;
      }
      building = true;
      again = false;
      let shown;
      waiting = new AbortController();
      const direct = pin === DIRECT;
      // An idle raw scene builds the endpoints first. Keep the neighbouring
      // frames the user just visited as well, so scrubbing back reuses them.
      const near = direct || playing ? 0 : ahead;
      const keep = direct ? 0 : raw ? Math.max(8, ahead) : ahead;
      figure("buildScene", [id, near, keep], {
        pin,
        background: direct || !playing,
        signal: waiting.signal,
        start: () => (shown = selection),
      }).then(
        // An orbital change asked for while this build ran decides
        // whether its news is still news.
        ({ remaining, nearer }) =>
          showing.then(() => {
            building = false;
            if (closed) return;
            // A build that began before a new selection speaks for the old
            // one: build again for the new.
            if (shown !== selection) return build();
            if (nearer) scene.dispatchEvent(new Event("built"));
            if (remaining > 0 || again) build();
          }),
        () => {
          building = false;
          if (again) build();
        },
      );
    };
    const call = (operation, ...args) =>
      closed
        ? Promise.reject(invalid("This scene is closed"))
        : figure(operation, [id, ...args], { pin }).then((value) => {
            build();
            return value;
          });
    const spec = (shown) =>
      typeof shown === "object" && "orbital" in shown ? shown : { orbital: shown };
    const show = (list) => {
      const request = call("showOrbitals", JSON.stringify(list)).then(() => {
        selection += 1;
      });
      showing = request.catch(() => {});
      return request;
    };
    scene[BUILDING] = () => playing && building && pin !== DIRECT;
    scene[PLAYING] = (on) => {
      playing = on;
      if (on) {
        ahead = AHEAD;
        waiting.abort();
      }
      build();
    };
    const render = async (view = {}, png = false) => {
      const unknown = Object.keys(view).filter((key) => !VIEW.includes(key));
      if (unknown.length)
        throw invalid(`Unknown view option ${unknown.join(", ")}; use ${VIEW.join(", ")}`);
      // JSON would send NaN or Infinity as null: the default frame.
      const { frame } = view;
      if (
        frame !== undefined &&
        !(Number.isInteger(frame) && frame >= 0) &&
        !FRAMES.includes(frame)
      )
        throw invalid('frame must be a frame index, "R", "TS" or "P"');
      const { size } = view;
      if (size !== undefined && !(Number.isInteger(size) && size >= 1 && size <= 4000)) {
        throw invalid("Scene size must be 1 to 4000 pixels");
      }
      const request = JSON.stringify({
        rotation: view.rotation,
        theme: view.theme,
        background: view.background,
        quality: view.quality,
        idPrefix: idPrefix(view.idPrefix),
        frame: view.frame,
        surface: view.surface,
      });
      if (png) return call("renderScenePng", request, size ?? 1024);
      const svg = await call("renderScene", request);
      // The scene has a square viewBox. Change only its display size.
      return size === undefined
        ? svg
        : svg.replace(/ width="[^"]+" height="[^"]+"/, ` width="${size}" height="${size}"`);
    };
    return Object.assign(scene, {
      ...info,
      showOrbital: (shown) => show(shown == null ? [] : [spec(shown)]),
      showOrbitals: (list) => show(list.map(spec)),
      render: (view) => render(view),
      renderPng: (view) => render(view, true),
      // One close at a time, with a place in the queue however full it
      // is. A scene whose worker stopped is already gone.
      close: () => {
        closed = true;
        waiting.abort();
        return (closing ??= figure("closeScene", [id], { pin, reserved: true }).catch((error) => {
          if (error.lost) return;
          closing = undefined;
          throw error;
        }));
      },
    });
  }
  const api = {
    init(module) {
      loading ??= load(module === undefined ? undefined : { module_or_path: module }).catch(
        (error) => {
          loading = undefined;
          throw error;
        },
      );
      return loading.then(() => undefined);
    },
    async read(data, format) {
      await api.init();
      return figure("read", [bytes(data), format]);
    },
    async convert(data, from, to, options = {}) {
      await api.init();
      const args = [bytes(data), from, to, options.svgText];
      const output = await figure("convert", args);
      return binary.has(to) ? output : decoder.decode(output);
    },
    async renderSvg(data, format, options = {}) {
      await api.init();
      return figure("renderSvg", [
        bytes(data),
        format,
        options.svgText,
        options.theme,
        idPrefix(options.idPrefix),
      ]);
    },
    async renderEsp(densityCube, espCube, options = {}) {
      await api.init();
      return JSON.parse(
        await figure("renderEsp", [bytes(densityCube), bytes(espCube), JSON.stringify(options)]),
      );
    },
    async openScene(data, format = "rsk", options = {}) {
      if (format !== "rsk" && format !== "molden") {
        throw invalid(`openScene reads "rsk" or "molden", not ${String(format)}`);
      }
      // The WebAssembly side takes a u32, which would wrap anything else.
      const { result } = options;
      if (
        result !== undefined &&
        !(Number.isInteger(result) && result >= 0 && result <= 0xffffffff)
      ) {
        throw invalid(`result must be a calculation result's index, not ${String(result)}`);
      }
      return open("openScene", [bytes(data), format, result]);
    },
    async openOrbitals(xyz, calculations, options = {}) {
      if (typeof xyz !== "string" && !(xyz instanceof Uint8Array)) {
        throw invalid("Expected XYZ text or bytes");
      }
      if (!options || typeof options !== "object" || Array.isArray(options)) {
        throw invalid("Expected orbital options");
      }
      const { reference } = options;
      if (
        reference !== undefined &&
        !(Number.isInteger(reference) && reference >= 0 && reference <= 0xffffffff)
      ) {
        throw invalid("reference must be a zero-based frame index");
      }
      let json = calculations;
      if (typeof json !== "string" && !(json instanceof Uint8Array)) {
        try {
          json = JSON.stringify(calculations);
        } catch {
          throw invalid("Expected orbital calculations as JSON");
        }
        if (json === undefined) throw invalid("Expected orbital calculations as JSON");
      }
      return open("openOrbitals", [bytes(xyz), bytes(json), reference]);
    },
    async renderPng(data, format, options = {}) {
      await api.init();
      return figure("renderPng", [bytes(data), format, options.maxWidth, options.maxHeight]);
    },
    async smiles(data, format) {
      await api.init();
      return figure("smiles", [bytes(data), format]);
    },
    async inchi(data, format) {
      await api.init();
      return figure("inchi", [bytes(data), format]);
    },
    async predictNmr(data, format, nucleus) {
      await api.init();
      return JSON.parse(await figure("predictNmr", [bytes(data), format, nucleus]));
    },
    async addFont(font) {
      await api.init();
      if (typeof font === "string" || font instanceof URL) {
        const response = await fetch(font).catch((error) => {
          throw new Error(`Could not load the font ${font}: ${error?.message ?? error}`);
        });
        if (!response.ok)
          throw new Error(`Could not load the font ${font}: HTTP ${response.status}`);
        font = await response.arrayBuffer();
      }
      const input = font instanceof ArrayBuffer ? new Uint8Array(font) : font;
      const count = wasm.addFont(input);
      fonts.push(new Uint8Array(input));
      return count;
    },
    async version() {
      await api.init();
      return wasm.version();
    },
  };
  return api;
}
