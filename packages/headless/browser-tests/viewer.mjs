// Optional real-browser checks for <reshiki-viewer>, after scripts/build_wasm.sh:
//
//   node packages/headless/browser-tests/viewer.mjs [chromium|firefox|webkit|software]...
//
// Run it with Node: under Bun, Firefox launched after Chromium in the same
// process can lose its control pipe and hang.
// "software" is Chromium with the GPU off. The pages are served from this
// checkout through Playwright's request routing, so no server runs. Install
// Playwright separately and set RESHIKI_PLAYWRIGHT_MODULE to its index.mjs
// when it is not installed in this checkout. Each browser prints one JSON
// line of drag timing.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { extname, resolve, sep } from "node:path";

const playwright = await import(process.env.RESHIKI_PLAYWRIGHT_MODULE ?? "playwright");
const root = resolve(import.meta.dirname, "../../..");
const origin = "http://reshiki.test";
const demo = `${origin}/packages/headless/examples/viewer.html`;
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const names = process.argv.slice(2);

const serve = async (route) => {
  const file = resolve(root, `.${new URL(route.request().url()).pathname}`);
  if (!file.startsWith(root + sep)) return route.fulfill({ status: 404 });
  try {
    const body = await readFile(file);
    const type = types[extname(file)] ?? "application/octet-stream";
    await route.fulfill({ status: 200, body, headers: { "content-type": type } });
  } catch {
    await route.fulfill({ status: 404 });
  }
};

const open = async (browser, options = {}) => {
  const context = await browser.newContext({ viewport: { width: 1200, height: 900 }, ...options });
  await context.route(`${origin}/**`, serve);
  await context.route(`${origin}/**/unavailable.rsk`, (route) => route.fulfill({ status: 503 }));
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.goto(demo);
  await page.evaluate(() =>
    Promise.all([...document.querySelectorAll("reshiki-viewer")].map((viewer) => viewer.ready)),
  );
  return { page, errors };
};

// The viewer's state, read through its public members and shadow root.
const state = (page, id) =>
  page.evaluate((id) => {
    const viewer = document.getElementById(id);
    const shadow = viewer.shadowRoot;
    const box = shadow
      .querySelector(".picture > svg")
      .getAttribute("viewBox")
      .split(/[\s,]+/);
    return {
      rotation: viewer.rotation,
      frame: viewer.frame,
      zoom: viewer.zoom,
      width: Number(box[2]),
      focus: shadow.activeElement?.getAttribute("part") ?? null,
      host: document.activeElement?.id ?? null,
    };
  }, id);

const near = (actual, expected, message) =>
  assert.ok(
    actual.every((value, i) => Math.abs(value - expected[i]) < 1e-9),
    `${message}: ${actual} ≠ ${expected}`,
  );

const percentile = (values, p) => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor((p / 100) * sorted.length))];
};

// 60 moves of 4 px to the right, about 60 a second, then let go. Returns each
// turning picture's time from its move and checks the final picture is the
// full one at the last move's rotation.
const drag = async (page) => {
  const stage = page.locator("#claisen").locator(".stage");
  const box = await stage.boundingBox();
  await page.evaluate(() => {
    const viewer = document.getElementById("claisen");
    viewer.rotation = [1, 0, 0, 0];
    window.paints = [];
    window.moves = [];
    window.changes = [];
    viewer.addEventListener("pointermove", (event) => {
      if (event.buttons) window.moves.push(performance.now());
    });
    new MutationObserver(() => window.paints.push(performance.now())).observe(
      viewer.shadowRoot.querySelector(".picture"),
      { childList: true },
    );
    viewer.addEventListener("change", (event) => window.changes.push(event.detail));
  });
  const [x, y] = [box.x + box.width / 2 - 120, box.y + box.height / 2];
  await page.mouse.move(x, y);
  await page.mouse.down();
  const started = await page.evaluate(() => performance.now());
  for (let i = 1; i <= 60; i += 1) {
    await page.mouse.move(x + 4 * i, y);
    await page.waitForTimeout(16);
  }
  await page.mouse.up();
  await page.waitForFunction(() => window.changes.length > 0);
  // 240 px at 0.01 rad a pixel: 2.4 rad about the vertical axis.
  near((await state(page, "claisen")).rotation, [Math.cos(1.2), 0, Math.sin(1.2), 0], "drag");
  // The full picture at the last move's rotation lands once it rests.
  const settled = await page.evaluate(async () => {
    const viewer = document.getElementById("claisen");
    const plain = (html) => {
      const holder = document.createElement("div");
      holder.innerHTML = html;
      holder.querySelector("svg").removeAttribute("viewBox");
      // Each picture has its own ID prefix.
      return holder.innerHTML.replace(/r[0-9a-z]+-reshiki/g, "reshiki");
    };
    const full = plain(
      await viewer.scene.render({ rotation: viewer.rotation, frame: viewer.frame, theme: "light" }),
    );
    const start = performance.now();
    while (performance.now() - start < 10000) {
      if (plain(viewer.shadowRoot.querySelector(".picture").innerHTML) === full) return true;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    return false;
  });
  assert.ok(settled, "the full picture at the last move's rotation lands");
  const { paints, moves, changes } = await page.evaluate(() => ({
    paints: window.paints,
    moves: window.moves,
    changes: window.changes,
  }));
  assert.equal(changes.length, 1, "one change event after the drag");
  near(changes[0].rotation, [Math.cos(1.2), 0, Math.sin(1.2), 0], "change detail");
  // Each turning picture's time from the move it shows.
  const frames = paints
    .filter((time) => time >= started && time < moves.at(-1) + 150)
    .map((time) => time - moves.findLast((move) => move <= time));
  return {
    moves: moves.length,
    pictures: frames.length,
    frameP50: Number(percentile(frames, 50).toFixed(1)),
    frameP95: Number(percentile(frames, 95).toFixed(1)),
    restToFull: Number((paints.at(-1) - moves.at(-1)).toFixed(1)),
  };
};

const keys = async (page) => {
  await page.evaluate(() => {
    document.getElementById("claisen").rotation = [1, 0, 0, 0];
  });
  await page.locator("#claisen").locator(".stage").focus();
  await page.keyboard.press("ArrowRight");
  const half = (5 * Math.PI) / 180;
  near((await state(page, "claisen")).rotation, [Math.cos(half), 0, Math.sin(half), 0], "→ key");
  await page.keyboard.press("ArrowLeft");
  near((await state(page, "claisen")).rotation, [1, 0, 0, 0], "← key");
  const frame = (await state(page, "claisen")).frame;
  await page.keyboard.press("PageDown");
  assert.equal((await state(page, "claisen")).frame, frame + 1, "PageDown steps a frame");
  await page.keyboard.press("+");
  assert.equal((await state(page, "claisen")).zoom, 1.25, "+ zooms in");
  await page.keyboard.press("0");
  assert.equal((await state(page, "claisen")).zoom, 1, "0 fits");
  assert.equal((await state(page, "claisen")).focus, "stage", "keys keep focus");
};

// Tab and Escape never trap focus; a pick leaves focus in the viewer.
const focus = async (page) => {
  await page.locator("#claisen").locator(".stage").focus();
  const prevented = await page.evaluate(() => {
    const stage = document.getElementById("claisen").shadowRoot.querySelector(".stage");
    const escape = new KeyboardEvent("keydown", {
      key: "Escape",
      bubbles: true,
      cancelable: true,
      composed: true,
    });
    stage.dispatchEvent(escape);
    return escape.defaultPrevented;
  });
  assert.equal(prevented, false, "Escape is left to the page");
  await page.keyboard.press("Tab");
  // WebKit, like Safari, skips buttons and sliders, so Tab lands on the picker.
  const next = (await state(page, "claisen")).focus;
  assert.ok(["button play", "picker"].includes(next), `Tab leaves the stage: ${next}`);
  await page.keyboard.press("Shift+Tab");
  assert.equal((await state(page, "claisen")).focus, "stage", "Shift+Tab comes back");
  // Tab runs through the bar and out to the next viewer.
  for (let i = 0; i < 12 && (await state(page, "claisen")).host === "claisen"; i += 1) {
    await page.keyboard.press("Tab");
  }
  assert.equal((await state(page, "butadiene")).host, "butadiene", "Tab reaches the next viewer");
  assert.equal((await state(page, "butadiene")).focus, "stage");

  const picker = page.locator("#butadiene").locator("select");
  await picker.focus();
  await picker.selectOption({ label: "LUMO" });
  await page.waitForFunction(
    () => document.getElementById("butadiene").getAttribute("orbital") === "LUMO",
  );
  await page.keyboard.press("Escape");
  assert.equal((await state(page, "butadiene")).host, "butadiene", "a pick keeps focus");
  assert.equal((await state(page, "butadiene")).focus, "picker");
};

const zoom = async (page, name) => {
  const viewer = page.locator("#butadiene");
  const stage = viewer.locator(".stage");
  const box = await stage.boundingBox();
  const base = (await state(page, "butadiene")).width;
  await page.evaluate(() => {
    window.wheels = [];
    window.addEventListener("wheel", (event) => window.wheels.push(event.defaultPrevented));
  });
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, 100);
  await page.waitForFunction(() => window.wheels.length === 1);
  assert.equal((await state(page, "butadiene")).zoom, 1, "a plain wheel does not zoom");
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -100);
  await page.keyboard.up("Control");
  await page.waitForFunction(() => window.wheels.length === 2);
  const wheels = await page.evaluate(() => window.wheels);
  assert.deepEqual(wheels, [false, true], "only Ctrl with the wheel is taken");
  const zoomed = await state(page, "butadiene");
  assert.ok(zoomed.zoom > 1, "Ctrl with the wheel zooms in");
  assert.ok(Math.abs(zoomed.width - base / zoomed.zoom) < 1e-6, "the viewBox follows the zoom");
  await viewer.locator("[part~=fit]").click();
  await viewer.locator("[part~=zoom-in]").click();
  assert.equal((await state(page, "butadiene")).zoom, 1.25, "the + button zooms in");
  await viewer.locator("[part~=fit]").click();
  assert.equal((await state(page, "butadiene")).zoom, 1, "Fit goes back");

  if (name !== "chromium" && name !== "software") return;
  // A pinch: two touches spreading from 60 px to 120 px apart.
  const cdp = await page.context().newCDPSession(page);
  const [cx, cy] = [box.x + box.width / 2, box.y + box.height / 2];
  const touch = (type, spread) =>
    cdp.send("Input.dispatchTouchEvent", {
      type,
      touchPoints:
        type === "touchEnd"
          ? []
          : [
              { x: cx - spread, y: cy, id: 1 },
              { x: cx + spread, y: cy, id: 2 },
            ],
    });
  await touch("touchStart", 30);
  for (const spread of [35, 40, 45, 50, 55, 60]) await touch("touchMove", spread);
  await touch("touchEnd");
  const pinched = (await state(page, "butadiene")).zoom;
  assert.ok(Math.abs(pinched - 2) < 0.05, `a pinch to twice the spread zooms 2×: ${pinched}`);
  near(
    (await state(page, "butadiene")).rotation,
    [0.92, 0.38, 0, 0].map((v) => v / Math.hypot(0.92, 0.38)),
    "a pinch does not turn",
  );
};

// `change` fires once per gesture: a drag held still midway, a run of
// Ctrl-wheel turns, a key press, a button. Losing pointer capture ends the
// drag, so the next hover does not turn the model.
const gestures = async (page) => {
  const stage = page.locator("#claisen").locator(".stage");
  const box = await stage.boundingBox();
  await page.evaluate(() => {
    const viewer = document.getElementById("claisen");
    window.count = 0;
    window.pointer = undefined;
    viewer.addEventListener("change", () => (window.count += 1));
    viewer.addEventListener("pointerdown", (event) => (window.pointer = event.pointerId));
  });
  const count = () => page.evaluate(() => window.count);
  const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
  await page.mouse.move(x, y);
  await page.mouse.down();
  for (let i = 1; i <= 10; i += 1) await page.mouse.move(x + 3 * i, y);
  await page.waitForTimeout(400);
  assert.equal(await count(), 0, "holding still mid-drag is not the end of it");
  for (let i = 11; i <= 20; i += 1) await page.mouse.move(x + 3 * i, y);
  await page.mouse.up();
  await page.waitForTimeout(400);
  assert.equal(await count(), 1, "one change for one drag, however it paused");

  await page.keyboard.down("Control");
  for (let i = 0; i < 3; i += 1) await page.mouse.wheel(0, -40);
  await page.keyboard.up("Control");
  await page.waitForTimeout(400);
  assert.equal(await count(), 2, "one change for a run of Ctrl-wheel turns");

  await stage.focus();
  await page.keyboard.press("ArrowUp");
  assert.equal(await count(), 3, "one change for a key press");
  await page.locator("#claisen").locator("[part~=fit]").click();
  assert.equal(await count(), 4, "one change for a button");

  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 20, y);
  await page.evaluate(() =>
    document
      .getElementById("claisen")
      .shadowRoot.querySelector(".stage")
      .releasePointerCapture(window.pointer),
  );
  // WebKit reports the lost capture at the pointer's next event.
  await page.mouse.move(x + 24, y);
  await page.waitForFunction(() => window.count === 5);
  const held = (await state(page, "claisen")).rotation;
  await page.mouse.move(x + 60, y + 30);
  await page.mouse.up();
  await page.mouse.move(x - 40, y - 40);
  await page.waitForTimeout(200);
  near((await state(page, "claisen")).rotation, held, "lost capture ends the drag");
  assert.equal(await count(), 5, "and the drag counts once");
};

// A picture rendered for a view since replaced never lands: frame 1 renders
// slowly, frame 3 is asked for meanwhile, and only frame 3 is shown.
const stale = async (page) => {
  const shown = await page.evaluate(async () => {
    const viewer = document.getElementById("claisen");
    const scene = viewer.scene;
    const render = scene.render;
    const seen = [];
    const picture = viewer.shadowRoot.querySelector(".picture");
    const observer = new MutationObserver(() =>
      seen.push(picture.querySelector("svg")?.dataset.frame),
    );
    observer.observe(picture, { childList: true });
    scene.render = async (view) => {
      const svg = await render(view);
      if (view.frame === 1) await new Promise((resolve) => setTimeout(resolve, 300));
      return svg.replace("<svg", `<svg data-frame="${view.frame}"`);
    };
    viewer.frame = 1;
    viewer.frame = 3;
    const start = performance.now();
    while (seen.at(-1) !== "3" && performance.now() - start < 10000) {
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    // Long enough for frame 1's slow picture to land, were it not dropped.
    await new Promise((resolve) => setTimeout(resolve, 400));
    observer.disconnect();
    scene.render = render;
    return seen;
  });
  assert.deepEqual(shown, ["3"], "only the latest frame's picture lands");
};

// A viewer taken out, given another file and put back in one task shows the
// new file and frees the old scene.
const reattach = async (page) => {
  const result = await page.evaluate(async () => {
    const viewer = document.getElementById("butadiene");
    const before = viewer.scene;
    const parent = viewer.parentElement;
    viewer.remove();
    viewer.setAttribute("src", "../../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk");
    parent.prepend(viewer);
    const start = performance.now();
    while (!viewer.scene?.path && performance.now() - start < 20000) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    const closed = await before.render().then(
      () => false,
      (error) => /closed/.test(error.message),
    );
    return { path: !!viewer.scene?.path, closed };
  });
  assert.deepEqual(result, { path: true, closed: true }, "reattached with the new file");
};

// Viewers made here: `src` with a query, a bad `result`, orbitals the file
// cannot draw, and the picker's `orbitals` by index.
const sources = async (page) => {
  const outcome = await page.evaluate(async () => {
    const fixtures = "../../../crates/io/tests/fixtures/orbital-scene/";
    // The butadiene Molden file with only a beta column.
    const molden = await (await fetch(`${fixtures}butadiene-gfn2.molden`)).text();
    const betaOnly = URL.createObjectURL(
      new Blob([
        molden.replaceAll("Spin= Alpha", "Spin= Beta").replace(/Occup= *2\.0*/g, "Occup= 1.0"),
      ]),
    );
    const make = (attributes) => {
      const viewer = document.createElement("reshiki-viewer");
      for (const [name, value] of Object.entries(attributes)) viewer.setAttribute(name, value);
      viewer.errors = 0;
      viewer.addEventListener("error", () => (viewer.errors += 1));
      document.body.append(viewer);
      return viewer;
    };
    const settle = (viewer) =>
      viewer.ready.then(
        (scene) => ({ ok: scene.orbitals.length }),
        (error) => ({
          error: error.code ?? error.message,
          status: viewer.shadowRoot.querySelector(".status").textContent,
          events: viewer.errors,
        }),
      );
    const viewers = {
      query: make({ src: `${fixtures}butadiene-gfn2.molden?v=1` }),
      result: make({ src: `${fixtures}butadiene.rsk`, result: "typo" }),
      unknown: make({ src: `${fixtures}butadiene.rsk`, orbital: "nonsense" }),
      light: make({ src: `${fixtures}butadiene.rsk`, orbital: "HOMO-5" }),
      index: make({ src: `${fixtures}butadiene.rsk`, orbitals: "10 lumo" }),
      huge: make({ src: `${fixtures}butadiene.rsk`, result: "4294967296" }),
      spin: make({
        src: "../../../tests/fixtures/qc/cclib/molden5.7_dvb_un_sp.molden",
        orbitals: "0",
      }),
    };
    viewers.beta = make({ src: betaOnly, format: "molden", orbital: "0", orbitals: "0" });
    // An orbital asked for while the first one builds decides `ready`.
    const raced = make({ src: `${fixtures}butadiene.rsk` });
    const status = raced.shadowRoot.querySelector(".status");
    const observer = new MutationObserver(() => {
      if (status.textContent !== "Building orbital…") return;
      observer.disconnect();
      raced.setAttribute("orbital", "nonsense");
    });
    observer.observe(status, { childList: true, characterData: true, subtree: true });
    viewers.raced = raced;
    const out = {};
    for (const [key, viewer] of Object.entries(viewers)) out[key] = await settle(viewer);
    // In a second batch: the queue holds 8 requests across all viewers.
    // An orbital the first one's `error` listener asks for decides `ready`:
    // there, a microtask later or a task later.
    const later = {
      recovered: (switch_) => switch_(),
      microtask: (switch_) => queueMicrotask(switch_),
      task: (switch_) => setTimeout(switch_),
    };
    for (const [key, when] of Object.entries(later)) {
      const viewer = make({ src: `${fixtures}butadiene.rsk`, orbital: "nonsense" });
      const switch_ = () => viewer.setAttribute("orbital", "HOMO");
      viewer.addEventListener("error", () => when(switch_), { once: true });
      viewers[key] = viewer;
      out[key] = settle(viewer);
    }
    for (const key of Object.keys(later)) out[key] = await out[key];
    const index = viewers.index;
    out.options = [...index.shadowRoot.querySelector("select").options]
      .filter((option) => !option.disabled)
      .map((option) => option.textContent);
    index.setAttribute("orbitals", "homo−0 LUMO");
    out.renamed = [...index.shadowRoot.querySelector("select").options]
      .filter((option) => !option.disabled)
      .map((option) => option.textContent);
    const betaPicker = viewers.beta.shadowRoot.querySelector("select");
    out.betaPicker = [
      betaPicker.querySelectorAll("option:not(:disabled)").length,
      betaPicker.value,
    ];
    URL.revokeObjectURL(betaOnly);
    out.spun = viewers.spin.shadowRoot.querySelectorAll("select option:not(:disabled)").length;
    for (const viewer of Object.values(viewers)) viewer.remove();
    return out;
  });
  assert.deepEqual(outcome.query, { ok: 22 }, "a .molden URL with a query reads as Molden");
  assert.equal(outcome.result.error, "invalid_arguments", "result must be an index");
  assert.equal(outcome.unknown.events, 1, "an unknown orbital fires one error");
  assert.ok(outcome.unknown.error, "and rejects ready");
  assert.equal(outcome.light.status, "Orbital needs full results", "a light save says so");
  assert.equal(outcome.light.events, 1);
  assert.deepEqual(outcome.index, { ok: 22 });
  assert.deepEqual(outcome.options, ["HOMO", "LUMO"], "orbitals by index in its column");
  assert.deepEqual(outcome.renamed, ["LUMO"], "the picker follows orbitals");
  assert.equal(outcome.huge.error, "invalid_arguments", "a result past u32 does not wrap");
  assert.equal(outcome.raced.events, 1, "the later orbital's error rejects ready");
  assert.equal(outcome.spin.ok > 0, true);
  assert.equal(outcome.spun, 1, "an unprefixed index lists the alpha orbital only");
  assert.deepEqual(outcome.beta, { ok: 22 });
  assert.deepEqual(outcome.betaPicker, [1, "0"], "on a beta-only file, 0 is its beta orbital");
  assert.deepEqual(outcome.recovered, { ok: 22 }, "an orbital set in the error listener wins");
  assert.deepEqual(outcome.microtask, { ok: 22 }, "and one set a microtask later");
  assert.deepEqual(outcome.task, { ok: 22 }, "and one set a task later");
};

// A page's accent wins over the dark theme's.
const theme = async (page) => {
  const accent = await page.evaluate(() => {
    const viewer = document.getElementById("molden");
    viewer.style.setProperty("--reshiki-viewer-accent", "rgb(255, 0, 0)");
    return getComputedStyle(viewer.shadowRoot.querySelector("input[part=iso]")).accentColor;
  });
  assert.equal(accent, "rgb(255, 0, 0)", "the page's accent shows in dark");
};

// `colors` gives each shown orbital its own pair, in order, positive lobe
// first; an orbital past the last pair, or with a pair that is not two
// #rrggbb colours (warned about), keeps the theme's, and the pairs after it
// keep their orbitals. The specs sent to the scene are checked, and the
// picture's hues too: it shades each lobe, so pure red, green, blue and
// yellow, which the theme does not use, stand for the pairs.
const colors = async (page) => {
  const painted = (attributes) =>
    page.evaluate(async (attributes) => {
      const viewer = document.getElementById("butadiene");
      const scene = viewer.scene;
      const calls = [];
      const warnings = [];
      const errors = [];
      const { showOrbitals } = scene;
      const { warn } = console;
      scene.showOrbitals = (list) => {
        calls.push(structuredClone(list));
        return showOrbitals(list);
      };
      console.warn = (message) => warnings.push(String(message));
      const failed = (event) => errors.push(event.detail?.message ?? String(event.detail));
      viewer.addEventListener("error", failed);
      const hues = () => {
        const seen = new Set();
        const svg = viewer.shadowRoot.querySelector(".picture").innerHTML;
        for (const match of svg.matchAll(/rgb\((\d+),(\d+),(\d+)\)/g)) {
          const [r, g, b] = match.slice(1).map(Number);
          if (r - g > 40 && Math.abs(g - b) <= 2) seen.add("red");
          if (g - r > 40 && Math.abs(r - b) <= 2) seen.add("green");
          if (b - r > 40 && Math.abs(r - g) <= 2) seen.add("blue");
          if (r - b > 40 && Math.abs(r - g) <= 2) seen.add("yellow");
        }
        return [...seen].sort().join(" ");
      };
      const before = hues();
      try {
        for (const step of [attributes].flat())
          for (const [name, value] of Object.entries(step))
            if (value === null) viewer.removeAttribute(name);
            else viewer.setAttribute(name, value);
        const start = performance.now();
        while (hues() === before && performance.now() - start < 5000)
          await new Promise((resolve) => setTimeout(resolve, 20));
        await new Promise((resolve) => setTimeout(resolve, 300));
      } finally {
        scene.showOrbitals = showOrbitals;
        console.warn = warn;
        viewer.removeEventListener("error", failed);
      }
      return {
        sent: calls.at(-1),
        calls: calls.length,
        hues: hues(),
        warnings: warnings.length,
        errors,
        status: viewer.shadowRoot.querySelector(".status").textContent,
      };
    }, attributes);
  const spec = (orbital, colors) => ({ orbital, iso: 0.05, ...(colors && { colors }) });

  let outcome = await painted({ orbital: "HOMO LUMO", colors: "#FF0000 #00ff00 #0000ff #ffff00" });
  assert.deepEqual(outcome.sent, [
    spec("HOMO", ["#FF0000", "#00ff00"]),
    spec("LUMO", ["#0000ff", "#ffff00"]),
  ]);
  assert.equal(outcome.hues, "blue green red yellow", "each orbital takes its pair");

  outcome = await painted({ colors: "#ff0000 #00ff00" });
  assert.deepEqual(outcome.sent, [spec("HOMO", ["#ff0000", "#00ff00"]), spec("LUMO")]);
  assert.equal(outcome.hues, "green red", "an orbital past the last pair keeps the theme's");
  assert.equal(outcome.warnings, 0, "and is not warned about");

  outcome = await painted({ colors: "#ff0000 #oops #0000ff #ffff00" });
  assert.deepEqual(outcome.sent, [spec("HOMO"), spec("LUMO", ["#0000ff", "#ffff00"])]);
  assert.equal(outcome.hues, "blue yellow", "a malformed pair leaves only its orbital");
  assert.deepEqual([outcome.warnings, outcome.errors], [1, []], "with a warning, not an error");
  outcome = await painted(["0.04", "0.045", "0.035", "0.03", "0.05"].map((iso) => ({ iso })));
  assert.equal(outcome.warnings, 0, "an unchanged palette warns once, whatever else changes");

  outcome = await painted({ colors: "#ff0000 #00ff00 #0000ff" });
  assert.deepEqual(outcome.sent, [spec("HOMO", ["#ff0000", "#00ff00"]), spec("LUMO")]);
  assert.equal(outcome.hues, "green red");
  assert.deepEqual(
    [outcome.warnings, outcome.errors],
    [1, []],
    "an incomplete pair is warned about",
  );

  // Nine quick changes: one request in flight at a time, the latest sent.
  const palettes = ["#ff0000", "#00ff00", "#0000ff", "#ffff00"].flatMap((a) =>
    ["#ff0000", "#00ff00"].map((b) => ({ colors: `${a} ${b}` })),
  );
  outcome = await painted([...palettes, { colors: "#0000ff #ffff00 #ff0000 #00ff00" }]);
  assert.deepEqual(outcome.sent, [
    spec("HOMO", ["#0000ff", "#ffff00"]),
    spec("LUMO", ["#ff0000", "#00ff00"]),
  ]);
  assert.ok(outcome.calls <= 2, `the changes between are skipped: ${outcome.calls} requests`);
  assert.deepEqual([outcome.errors, outcome.status], [[], ""], "the last palette shows");
  assert.equal(outcome.hues, "blue green red yellow");

  outcome = await painted({ colors: null, orbital: null });
  assert.equal(outcome.hues, "", "removed, the theme's again");
};

// A selection waiting for the one in flight is dropped when the element
// leaves the page before its turn: whichever microtask after the request in
// flight settles the element is removed in, nothing reaches the scene after.
const detached = async (page) => {
  const sent = await page.evaluate(async () => {
    const src = document.getElementById("butadiene").getAttribute("src");
    const sent = [];
    for (let depth = 0; depth <= 6; depth++) {
      const viewer = document.createElement("reshiki-viewer");
      viewer.setAttribute("src", src);
      viewer.setAttribute("controls", "");
      document.body.append(viewer);
      await viewer.ready;
      const { scene } = viewer;
      const calls = [];
      let release;
      scene.showOrbitals = () => {
        calls.push(viewer.isConnected);
        return calls.length > 1 ? Promise.resolve() : new Promise((resolve) => (release = resolve));
      };
      viewer.setAttribute("colors", "#ff0000 #00ff00");
      viewer.setAttribute("colors", "#0000ff #ffff00");
      release();
      const later = (n) => (n ? queueMicrotask(() => later(n - 1)) : viewer.remove());
      later(depth);
      await new Promise((resolve) => setTimeout(resolve, 50));
      sent.push(calls.filter((connected) => !connected).length);
    }
    return sent;
  });
  assert.deepEqual(sent, [0, 0, 0, 0, 0, 0, 0], "no palette reaches the scene once removed");
};

// Playback runs from reactant to product even when the reactant has the
// higher index, and starts over after the product. A reactant at the last
// frame with no product plays to the first.
const reversed = async (page) => {
  const playback = (ends) =>
    page.evaluate(async (ends) => {
      const viewer = document.getElementById("claisen");
      const path = viewer.scene.path;
      const last = path.frames - 1;
      viewer.scene.path = { ...path, reactant: ends[0] ?? last, product: ends[1] };
      viewer.frame = viewer.scene.path.reactant;
      const play = viewer.shadowRoot.querySelector("[part~=play]");
      const seen = [];
      play.click();
      const start = performance.now();
      while (seen.length < 7 && performance.now() - start < 10000) {
        if (seen.at(-1) !== viewer.frame) seen.push(viewer.frame);
        await new Promise((resolve) => setTimeout(resolve, 5));
      }
      play.click();
      viewer.scene.path = path;
      return seen.join(" ");
    }, ends);
  const run = await playback([4, 0]);
  assert.ok(run.includes("4 3 2 1 0 4"), `reactant 4 to product 0, then over: ${run}`);
  const back = await playback([undefined, undefined]);
  const [last, next, after] = back.split(" ").map(Number);
  assert.ok(next === last - 1 && after === last - 2, `reactant last, no product: ${back}`);
};

// Playback keeps showing frames when each picture takes longer than a tick.
const slowPlay = async (page) => {
  const shown = await page.evaluate(async () => {
    const viewer = document.getElementById("claisen");
    const scene = viewer.scene;
    const render = scene.render;
    const seen = new Set();
    const picture = viewer.shadowRoot.querySelector(".picture");
    const observer = new MutationObserver(() =>
      seen.add(picture.querySelector("svg")?.dataset.frame),
    );
    observer.observe(picture, { childList: true });
    scene.render = async (view) => {
      const svg = await render(view);
      await new Promise((resolve) => setTimeout(resolve, 160));
      return svg.replace("<svg", `<svg data-frame="${view.frame}"`);
    };
    const play = viewer.shadowRoot.querySelector("[part~=play]");
    play.click();
    await new Promise((resolve) => setTimeout(resolve, 1500));
    observer.disconnect();
    play.click();
    scene.render = render;
    return seen.size;
  });
  assert.ok(shown >= 3, `pictures land while playing with slow renders: ${shown}`);
};

// Playback holds a frame while its sample builds, so the build's picture
// lands on the frame it was built for: each build answers on the frame it
// was sent from.
const slowBuild = async (page) => {
  const outcome = await page.evaluate(async () => {
    const viewer = document.getElementById("claisen");
    const post = Worker.prototype.postMessage;
    const moved = [];
    const frames = new Set();
    Worker.prototype.postMessage = function (message, ...rest) {
      if (message?.operation !== "buildScene") return post.call(this, message, ...rest);
      const from = viewer.frame;
      const done = ({ data }) => {
        if (data?.id !== message.id) return;
        this.removeEventListener("message", done);
        if (viewer.frame !== from) moved.push(`${from}→${viewer.frame}`);
      };
      this.addEventListener("message", done);
      setTimeout(() => post.call(this, message, ...rest), 400);
    };
    const play = viewer.shadowRoot.querySelector("[part~=play]");
    play.click();
    const start = performance.now();
    while (performance.now() - start < 3000) {
      frames.add(viewer.frame);
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    play.click();
    Worker.prototype.postMessage = post;
    return { moved, frames: frames.size };
  });
  assert.deepEqual(outcome.moved, [], "no frame moves on while its sample builds");
  assert.ok(outcome.frames >= 2, `frames still play: ${outcome.frames}`);
};

// Play from the product starts over at the reactant: the reactant's
// picture comes first.
const restart = async (page) => {
  const first = await page.evaluate(async () => {
    const viewer = document.getElementById("claisen");
    const scene = viewer.scene;
    const path = scene.path;
    const last = path.frames - 1;
    scene.path = { ...path, reactant: 0, product: last };
    viewer.frame = last;
    // The product's builds finish first, so no late picture starts the play.
    await new Promise((resolve) => setTimeout(resolve, 3000));
    const render = scene.render;
    const asked = [];
    scene.render = (view) => {
      asked.push(view.frame);
      return render(view);
    };
    const play = viewer.shadowRoot.querySelector("[part~=play]");
    play.click();
    const start = performance.now();
    while (asked.length < 4 && performance.now() - start < 10000) {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    play.click();
    scene.render = render;
    scene.path = path;
    return asked;
  });
  assert.equal(first[0], 0, `play from the product draws the reactant first: ${first.join(" ")}`);
};

// A selection replaced while its picture renders leaves the newer error.
const selection = async (page) => {
  const outcome = await page.evaluate(async () => {
    const viewer = document.getElementById("butadiene");
    const scene = viewer.scene;
    const render = scene.render;
    let errors = 0;
    const count = () => (errors += 1);
    viewer.addEventListener("error", count);
    let landed = false;
    scene.render = async (view) => {
      await new Promise((resolve) => setTimeout(resolve, 300));
      return render(view);
    };
    const observer = new MutationObserver(() => (landed = true));
    observer.observe(viewer.shadowRoot.querySelector(".picture"), { childList: true });
    viewer.setAttribute("orbital", "LUMO");
    viewer.setAttribute("orbital", "nonsense");
    const start = performance.now();
    while (!landed && performance.now() - start < 10000) {
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
    observer.disconnect();
    const status = viewer.shadowRoot.querySelector(".status").textContent;
    scene.render = render;
    viewer.removeEventListener("error", count);
    viewer.removeAttribute("orbital");
    return { status, errors };
  });
  assert.equal(outcome.errors, 1, "one error for the unknown orbital");
  assert.ok(outcome.status, "the error stays shown after the older picture lands");
};

// Taken out while a turn settles and put back later, the viewer has no
// turning cursor left.
const rest = async (page) => {
  const box = await page.locator("#molden").boundingBox();
  const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 20, y, { steps: 4 });
  await page.mouse.up();
  const moving = await page.evaluate(async () => {
    const viewer = document.getElementById("molden");
    const parent = viewer.parentElement;
    const next = viewer.nextSibling;
    const before = viewer.scene;
    viewer.remove();
    await new Promise((resolve) => setTimeout(resolve, 0));
    parent.insertBefore(viewer, next);
    const start = performance.now();
    while ((!viewer.scene || viewer.scene === before) && performance.now() - start < 20000) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    return viewer.shadowRoot.querySelector(".stage").classList.contains("moving");
  });
  assert.equal(moving, false, "no turning cursor after reattaching");
};

// Viewers loading one file at once download it once, and each reports a
// failed download; a later load asks again.
const shared = async (page) => {
  const file = "claisen-path.rsk?v=shared";
  const fetched = [];
  const count = (request) => request.url().endsWith(file) && fetched.push(request.url());
  page.on("request", count);
  const load = (n) =>
    page.evaluate(
      async ([file, n]) => {
        const viewers = Array.from({ length: n }, (_, i) => {
          const viewer = document.createElement("reshiki-viewer");
          viewer.setAttribute("src", `../../../crates/io/tests/fixtures/orbital-scene/${file}`);
          viewer.setAttribute("orbital", ["HOMO", "LUMO", "HOMO-1"][i]);
          document.body.append(viewer);
          return viewer;
        });
        const scenes = await Promise.all(viewers.map((viewer) => viewer.ready));
        const shown = scenes.map((scene) => scene.path.frames);
        for (const viewer of viewers) viewer.remove();
        return shown;
      },
      [file, n],
    );
  const failed = await page.evaluate(async () => {
    const viewers = Array.from({ length: 2 }, () => {
      const viewer = document.createElement("reshiki-viewer");
      viewer.setAttribute("src", "unavailable.rsk");
      viewer.errors = 0;
      viewer.addEventListener("error", () => (viewer.errors += 1));
      document.body.append(viewer);
      return viewer;
    });
    const settled = await Promise.all(
      viewers.map((viewer) =>
        viewer.ready.then(
          () => ({}),
          () => ({
            status: viewer.shadowRoot.querySelector(".status").textContent,
            errors: viewer.errors,
          }),
        ),
      ),
    );
    for (const viewer of viewers) viewer.remove();
    return settled;
  });
  for (const { status, errors } of failed) {
    assert.match(status, /HTTP 503/, "each viewer shows the failed download");
    assert.equal(errors, 1, "each viewer reports the failed download");
  }
  try {
    const frames = await load(3);
    assert.equal(new Set(frames).size, 1, "each viewer opens the whole path");
    assert.equal(fetched.length, 1, "three viewers download the file once");
    await load(1);
    assert.equal(fetched.length, 2, "a later viewer downloads it again");
  } finally {
    page.off("request", count);
  }
};

const play = async (page) => {
  const viewer = page.locator("#claisen");
  await viewer.locator("[part~=play]").click();
  const from = (await state(page, "claisen")).frame;
  await page.waitForFunction((from) => document.getElementById("claisen").frame !== from, from);
  await viewer.locator("[part~=play]").click();
  const stopped = (await state(page, "claisen")).frame;
  await page.waitForTimeout(200);
  assert.equal((await state(page, "claisen")).frame, stopped, "pause stops the frames");
  // Reduced motion hides playback, and stops it if it runs.
  await viewer.locator("[part~=play]").click();
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.waitForFunction(
    () =>
      document.getElementById("claisen").shadowRoot.querySelector("[part~=play]").hidden === true,
  );
  const still = (await state(page, "claisen")).frame;
  await page.waitForTimeout(200);
  assert.equal((await state(page, "claisen")).frame, still, "reduced motion stops playback");
};

// 2D <reshiki-view> touch: pinch starting at fit zooms and takes over touch;
// a one-finger swipe at fit scrolls the page without sticking .moving.
const viewTouch = async (browser) => {
  const context = await browser.newContext({
    viewport: { width: 640, height: 640 },
    hasTouch: true,
  });
  await context.route(`${origin}/**`, serve);
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  try {
    await page.goto(`${origin}/packages/headless/examples/view.html`);
    await page.waitForFunction(() =>
      [...document.querySelectorAll("reshiki-view")].every((v) => {
        const p = v.shadowRoot?.querySelector(".picture");
        return (
          p &&
          !p.hidden &&
          Number.parseFloat(p.style.width) > 0 &&
          !v.shadowRoot.querySelector(".status").textContent
        );
      }),
    );
    const read = () =>
      page.evaluate(() => {
        const s = document.getElementById("diels-alder").shadowRoot.querySelector(".stage");
        return {
          width: Number.parseFloat(s.querySelector(".picture").style.width),
          zoomed: s.classList.contains("zoomed"),
          moving: s.classList.contains("moving"),
          touchAction: getComputedStyle(s).touchAction,
          scrollY: window.scrollY,
        };
      });
    const box = await page.locator("#diels-alder").locator(".stage").boundingBox();
    const initial = await read();
    assert.deepEqual([initial.zoomed, initial.touchAction], [false, "pan-x pan-y"]);

    const cdp = await context.newCDPSession(page);
    const touch = (type, touchPoints) =>
      cdp.send("Input.dispatchTouchEvent", { type, touchPoints });
    const [cx, cy] = [box.x + box.width / 2, box.y + box.height / 2];
    const pinch = (type, spread) =>
      touch(
        type,
        type === "touchEnd"
          ? []
          : [
              { x: cx - spread, y: cy, id: 1 },
              { x: cx + spread, y: cy, id: 2 },
            ],
      );
    await pinch("touchStart", 30);
    for (const spread of [35, 40, 45, 50, 55, 60]) await pinch("touchMove", spread);
    await pinch("touchEnd");
    const pinched = await read();
    assert.ok(
      Math.abs(pinched.width / initial.width - 2) < 0.05,
      `2D pinch zooms 2×: ${pinched.width / initial.width}`,
    );
    assert.deepEqual([pinched.zoomed, pinched.moving, pinched.touchAction], [true, false, "none"]);

    await page.evaluate(() => document.getElementById("diels-alder").fit());
    const startY = Math.min(box.y + box.height * 0.8, 620);
    const step = (box.height * 0.6) / 12;
    await touch("touchStart", [{ x: cx, y: startY, id: 1 }]);
    for (let i = 1; i <= 12; i += 1)
      await touch("touchMove", [{ x: cx, y: startY - step * i, id: 1 }]);
    await touch("touchEnd", []);
    await page
      .waitForFunction(() => window.scrollY > 20, undefined, { timeout: 3000 })
      .catch(() => {});
    const scrolled = await read();
    assert.ok(scrolled.scrollY > 20, `one-finger swipe at fit scrolls page: ${scrolled.scrollY}`);
    assert.deepEqual(
      [scrolled.zoomed, scrolled.moving, scrolled.width],
      [false, false, initial.width],
    );
    assert.deepEqual(errors, [], "no 2D view page errors");
  } finally {
    await context.close();
  }
};

for (const name of names.length ? names : ["chromium", "firefox", "webkit"]) {
  assert.ok(["chromium", "firefox", "webkit", "software"].includes(name), `Unknown: ${name}`);
  const engine = playwright[name === "software" ? "chromium" : name];
  const browser = await engine.launch({
    headless: true,
    args: name === "software" ? ["--disable-gpu", "--disable-gpu-compositing"] : [],
  });
  try {
    const { page, errors } = await open(browser, {
      hasTouch: name === "chromium" || name === "software",
    });
    const timing = await drag(page);
    await keys(page);
    await focus(page);
    await zoom(page, name);
    await gestures(page);
    await stale(page);
    await sources(page);
    await theme(page);
    await colors(page);
    await detached(page);
    await reversed(page);
    await slowPlay(page);
    await slowBuild(page);
    await restart(page);
    await selection(page);
    await rest(page);
    await shared(page);
    await play(page);
    await reattach(page);
    if (name === "chromium" || name === "software") await viewTouch(browser);
    assert.deepEqual(errors, [], "no page errors");
    console.log(JSON.stringify({ browser: name, ...timing }));
  } finally {
    await browser.close();
  }
}
