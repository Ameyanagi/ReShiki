// Optional checks against a built editor, with no server. Set RESHIKI_PLAYWRIGHT_MODULE
// to Playwright's index.mjs if installed elsewhere. Pass browser names to select a subset.
// Set RESHIKI_BROWSER_XTB=true at build and test time to exercise the optional provider.
import assert from "node:assert/strict";
import { join } from "node:path";
import { readFile } from "node:fs/promises";

const playwright = await import(process.env.RESHIKI_PLAYWRIGHT_MODULE ?? "playwright");
const origin = "https://editor.reshiki.test";
const withXtb = process.env.RESHIKI_BROWSER_XTB === "true";
// Playwright inserts exactly "body {}" to sync animations before WebKit screenshots.
const policy =
  "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'sha256-YjaKGiklmzC6wjXA513HAMmzus8VE61XCOT+SmwNZWA='; worker-src 'self' blob:; frame-src 'self' blob:; img-src 'self' blob: data:";

function serve(route) {
  const url = new URL(route.request().url());
  if (["blob:", "data:"].includes(url.protocol)) return route.continue();
  if (url.origin !== origin) return route.abort();
  if (url.pathname === "/") {
    return route.fulfill({
      contentType: "text/html",
      headers: { "Content-Security-Policy": policy },
      body: '<!doctype html><link rel="stylesheet" href="/host.css"><main></main>',
    });
  }
  if (url.pathname === "/host.css") {
    return route.fulfill({
      contentType: "text/css",
      body: "html,body,main,reshiki-editor { display:block; width:100%; height:100%; margin:0 }",
    });
  }
  const engine = withXtb && /^\/xtb\/[\w.]+\.(js|wasm)$/.test(url.pathname);
  if (!engine && !/^\/(src|dist)\/.*\.(js|wasm)$/.test(url.pathname)) return route.abort();
  return route.fulfill({
    path: engine
      ? join(import.meta.dirname, "../../xtb/dist", url.pathname.slice("/xtb/".length))
      : join(import.meta.dirname, "..", url.pathname),
    contentType: url.pathname.endsWith(".wasm") ? "application/wasm" : "text/javascript",
  });
}

async function replaceDuringMount(page, insertFirst) {
  await page.goto(origin);
  // Hold the first mount inside initEditor until the replacement claims its slot.
  const wasm = origin + "/dist/editor/reshiki_bg.wasm";
  const held = Promise.withResolvers();
  await page.route(
    wasm,
    async (route) => {
      await held.promise;
      await serve(route);
    },
    { times: 1 },
  );
  const requested = page.waitForRequest(wasm);
  await page.evaluate(async () => {
    await import("/src/element.js");
    const first = document.createElement("reshiki-editor");
    first.setAttribute("cjk-font", "false");
    document.querySelector("main").append(first);
    window.removed = first.ready.then(
      () => "mounted",
      (error) => error.message,
    );
  });
  await requested;
  await page.evaluate((insertFirst) => {
    const first = document.querySelector("reshiki-editor");
    const next = first.cloneNode();
    if (insertFirst) first.after(next);
    first.remove();
    if (!insertFirst) document.querySelector("main").append(next);
  }, insertFirst);
  held.resolve();
  // An editor removed before wasm.mount reaches the DOM fails the native
  // attachment check. A handle already created is destroyed by the element.
  assert.match(await page.evaluate(() => window.removed), /removed|attached to the page/);
  const count = await page.evaluate(async () => {
    const next = document.querySelector("reshiki-editor");
    await next.ready;
    await next.load("CC", "smiles");
    return JSON.parse(await next.save()).atoms.length;
  });
  assert.equal(count, 2);
  assert.equal(await page.locator("canvas").count(), 1);
  await page.evaluate(() => document.querySelector("reshiki-editor").remove());
}

async function replaceDuringStalledFont(page) {
  await page.goto(origin);
  // Hold the first element's custom font fetch so replacement must abort it
  // instead of blocking behind the disconnected element's startup.
  const font = origin + "/stalled-font.ttf";
  const held = Promise.withResolvers();
  const released = Promise.withResolvers();
  await page.route(
    font,
    async (route) => {
      try {
        await held.promise;
        await route.fulfill({ contentType: "font/ttf", body: "stale-font" }).catch(() => {});
      } finally {
        released.resolve();
      }
    },
    { times: 1 },
  );
  try {
    const requested = page.waitForRequest(font);
    await page.evaluate(async () => {
      await import("/src/element.js");
      window.fontTest = { firstErrors: [], firstReady: 0, nextErrors: [] };
      const first = document.createElement("reshiki-editor");
      first.setAttribute("fonts", "/stalled-font.ttf");
      first.setAttribute("cjk-font", "false");
      first.addEventListener("error", (event) => window.fontTest.firstErrors.push(event.message));
      first.addEventListener("ready", () => (window.fontTest.firstReady += 1));
      document.querySelector("main").append(first);
      window.fontTest.removed = first.ready.then(
        () => "mounted",
        (error) => error.message,
      );
    });
    await requested;
    await page.evaluate(() => {
      const first = document.querySelector("reshiki-editor");
      const next = document.createElement("reshiki-editor");
      next.setAttribute("cjk-font", "false");
      next.addEventListener("error", (event) => window.fontTest.nextErrors.push(event.message));
      first.after(next);
      first.remove();
      next.ready.then(
        () => (window.fontTest.nextState = "ready"),
        (error) => (window.fontTest.nextState = error.message),
      );
    });
    // The font-free replacement must initialize before the stalled font is released.
    await page.waitForFunction(() => Boolean(window.fontTest.nextState), null, { timeout: 20_000 });
    assert.equal(await page.evaluate(() => window.fontTest.nextState), "ready");
    const count = await page.evaluate(async () => {
      const next = document.querySelector("reshiki-editor");
      await next.load("CC", "smiles");
      return JSON.parse(await next.save()).atoms.length;
    });
    assert.equal(count, 2);
    assert.equal(await page.locator("canvas").count(), 1);
    held.resolve();
    await released.promise;
    const after = await page.evaluate(async () => {
      const next = document.querySelector("reshiki-editor");
      return {
        removed: await window.fontTest.removed,
        firstErrors: window.fontTest.firstErrors,
        firstReady: window.fontTest.firstReady,
        nextErrors: window.fontTest.nextErrors,
        atoms: JSON.parse(await next.save()).atoms.length,
      };
    });
    assert.match(after.removed, /removed/);
    assert.deepEqual(after.firstErrors, []);
    assert.equal(after.firstReady, 0);
    assert.deepEqual(after.nextErrors, []);
    assert.equal(after.atoms, 2);
    assert.equal(await page.locator("canvas").count(), 1);
    await page.evaluate(() => document.querySelector("reshiki-editor").remove());
  } finally {
    held.resolve();
  }
}

async function host(page) {
  await page.goto(origin);
  await page.evaluate(async () => {
    const { embed } = await import("/src/embed.js");
    const { mount } = await import("/src/editor.js");
    const owner = document.querySelector("main");
    const options = { cjkFont: false, onCrash: (error) => console.error("onCrash", error.message) };
    const frame = embed(owner, options);
    await frame.ready;
    await frame.documents();
    frame.destroy();
    window.mountEditor = () => mount(owner, options);
    window.editor = await window.mountEditor();
  });
  assert.equal(await page.locator("iframe").count(), 0);
  const superseded = await page.evaluate(async () => {
    const first = window.editor.load("C", "smiles").then(
      () => "loaded",
      (error) => error.message,
    );
    await window.editor.load("CCO", "smiles");
    return first;
  });
  assert.match(superseded, /newer load/i);
  await assert.rejects(page.evaluate(() => window.editor.load("{", "rsk")));
  await assert.rejects(page.evaluate(() => window.editor.save("unsupported")));
  const atoms = () =>
    page.evaluate(async () => JSON.parse(await window.editor.save()).atoms.length);
  assert.equal(await atoms(), 3);
  await page.evaluate(() => window.editor.destroy());
  await assert.rejects(
    page.evaluate(() => window.editor.save()),
    /destroyed/,
  );
  await page.evaluate(async () => {
    window.editor = await window.mountEditor();
    await window.editor.load("C1CCCCC1", "smiles");
  });
  assert.equal(await atoms(), 6);
  assert.equal(await page.locator("canvas").count(), 1);
}

async function printHandoff(page) {
  const shortcut = await page.evaluate(() => {
    const probe = (window.probe = { pdfs: [], revoked: [], prints: [], blocked: false });
    const create = URL.createObjectURL.bind(URL);
    const revoke = URL.revokeObjectURL.bind(URL);
    URL.createObjectURL = (blob) => {
      const url = create(blob);
      if (blob.type === "application/pdf") probe.pdfs.push({ url, blob });
      return url;
    };
    URL.revokeObjectURL = (url) => {
      if (probe.pdfs.some((pdf) => pdf.url === url)) probe.revoked.push(url);
      revoke(url);
    };

    // Replace print before the editor can obtain the PDF window. Keep the real
    // viewer, load event and focus handling, without opening a native dialog.
    const proto = HTMLIFrameElement.prototype;
    const descriptor = Object.getOwnPropertyDescriptor(proto, "contentWindow");
    Object.defineProperty(proto, "contentWindow", {
      ...descriptor,
      get() {
        const view = descriptor.get.call(this);
        if (view)
          Object.defineProperty(view, "print", {
            configurable: true,
            value: () => {
              probe.prints.push({
                url: this.src,
                width: this.offsetWidth,
                height: this.offsetHeight,
                visibility: getComputedStyle(this).visibility,
                connected: this.isConnected,
              });
              setTimeout(() => view.dispatchEvent(new view.Event("afterprint")));
            },
          });
        return view;
      },
    });
    document.addEventListener(
      "load",
      (event) => {
        if (probe.blocked && event.target instanceof HTMLIFrameElement) {
          event.stopImmediatePropagation();
          probe.waiting = event.target.src;
        }
      },
      true,
    );
    document.querySelector("canvas").focus();
    return navigator.platform.includes("Mac") ? "Meta+p" : "Control+p";
  });
  await page.keyboard.press(shortcut);
  await page.waitForFunction(
    () => window.probe.revoked.length && !document.querySelector("iframe"),
  );
  const result = await page.evaluate(async () => {
    const { pdfs, prints, revoked } = window.probe;
    return {
      header: await pdfs[0].blob.slice(0, 5).text(),
      url: pdfs[0].url,
      prints,
      revoked,
      focus: document.activeElement.tagName,
    };
  });
  assert.equal(result.header, "%PDF-");
  assert.deepEqual(result.prints, [
    { url: result.url, width: 0, height: 0, visibility: "hidden", connected: true },
  ]);
  assert.deepEqual(result.revoked, [result.url]);
  assert.equal(result.focus, "CANVAS");

  await page.evaluate(() => {
    window.probe.blocked = true;
  });
  await page.keyboard.press(shortcut);
  await page.waitForFunction(() => window.probe.waiting);
  const pending = await page.evaluate(() => {
    window.editor.destroy();
    const { pdfs, prints, revoked, waiting } = window.probe;
    return { url: pdfs[1].url, waiting, revoked, prints: prints.length };
  });
  assert.equal(pending.waiting, pending.url);
  assert.deepEqual(pending.revoked, [result.url, pending.url]);
  assert.equal(pending.prints, 1);
  assert.equal(await page.locator("iframe").count(), 0);
}

async function fileWorker(page, stress) {
  const input = await readFile(
    join(import.meta.dirname, "../../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk"),
    "utf8",
  );
  await page.goto(origin);
  const shortcut = await page.evaluate(async (input) => {
    const trace = (window.jobs = []);
    // Hold a request at the real worker boundary so the next operation always
    // arrives during an active parse, regardless of the machine's speed.
    window.Worker = class extends Worker {
      postMessage(message, ...args) {
        if (message[0] === "chemistry") {
          const job = JSON.parse(new TextDecoder().decode(message[1]));
          if (window.holdChemistry && job.Import) {
            window.holdChemistry = false;
            window.blocked = this;
            return;
          }
          if (job.Drawing?.operation === "aromatic") {
            window.ringEdit = job.Drawing.document;
          }
        }
        if (message[0] === "drawing") {
          trace.push(message[1].at(-1) === 0 ? "parse" : "encode");
          if (window.holdDrawing) {
            window.holdDrawing = false;
            window.blocked = this;
            window.release = () => {
              window.blocked = null;
              window.release = null;
              super.postMessage(message, ...args);
            };
            return;
          }
        }
        super.postMessage(message, ...args);
      }
      terminate() {
        if (this === window.blocked) {
          window.blocked = null;
          window.release = null;
          trace.push("stopped");
        }
        super.terminate();
      }
    };
    const { mount } = await import("/src/editor.js");
    const editor = await mount(document.querySelector("main"), { cjkFont: false });
    window.editor = editor;
    window.largeFile = input;
    window.holdDrawing = true;
    window.interrupted = editor.load(input, "rsk").then(
      () => "unexpected success",
      (e) => e.message,
    );
    return navigator.platform.includes("Mac") ? "Meta" : "Control";
  }, input);
  await page.waitForFunction(() => !!window.blocked);
  const status = await page.evaluate(async () => {
    await window.editor.load("CCO", "smiles");
    return await window.interrupted;
  });
  assert.match(status, /newer load/);
  assert.equal(
    await page.evaluate(async () => JSON.parse(await window.editor.save()).atoms.length),
    3,
  );
  assert.deepEqual(await page.evaluate(() => window.jobs), ["parse", "stopped"]);

  // Supersede an active chemistry import with more loads than the queue can hold.
  await page.evaluate(() => {
    window.holdChemistry = true;
    window.interrupted = window.editor.load("C", "smiles").then(
      () => "unexpected success",
      (error) => error.message,
    );
  });
  await page.waitForFunction(() => !!window.blocked);
  const chemistry = await page.evaluate(async () => {
    const stale = Array.from({ length: 12 }, () => window.editor.load("CC", "smiles"));
    const outcomes = Promise.allSettled(stale);
    await window.editor.load("CCCC", "smiles");
    return {
      first: await window.interrupted,
      failures: (await outcomes).map((r) => r.reason?.message),
      stopped: !window.blocked,
      atoms: JSON.parse(await window.editor.save()).atoms.length,
    };
  });
  assert.match(chemistry.first, /newer load/);
  assert.ok(chemistry.failures.every((message) => /newer load/.test(message)));
  assert.ok(chemistry.stopped);
  assert.equal(chemistry.atoms, 4);

  // Select the whole drawing so the ring edit crosses the worker boundary
  // with the models, while the unrelated calculations stay in the editor.
  const ethane = await readFile(
    join(
      import.meta.dirname,
      "../../../tests/fixtures/transition-state-endpoints/ethane-desktop-save.rsk",
    ),
    "utf8",
  );
  const previousScience = await page.evaluate(async (drawing) => {
    await window.editor.load("c1ccccc1", "smiles");
    const ring = JSON.parse(await window.editor.save());
    for (const a of ring.atoms) {
      drawing.atoms.push({
        ...a,
        id: a.id + 100,
        position: { ...a.position, y: a.position.y + 120 },
      });
    }
    for (const b of ring.bonds) drawing.bonds.push({ ...b, a: b.a + 100, b: b.b + 100 });
    await window.editor.load(JSON.stringify(drawing), "rsk");
    return JSON.parse(await window.editor.save()).science;
  }, JSON.parse(ethane));
  await page.locator("canvas").focus();
  const command = await page.evaluate(() =>
    navigator.platform.includes("Mac") ? "Meta" : "Control",
  );
  await page.keyboard.press(command + "+a");
  await page.keyboard.press(command + "+Alt+k");
  await page.waitForFunction(() => !!window.ringEdit);
  assert.equal(await page.evaluate(() => window.ringEdit.atoms.length), 10);
  assert.equal(await page.evaluate(() => window.ringEdit.models.length), 2);
  assert.equal(await page.evaluate(() => "science" in window.ringEdit), false);
  assert.ok(await page.evaluate(() => window.ringEdit.bonds.slice(-6).every((b) => b.order !== 4)));
  await page.waitForFunction(
    async () =>
      JSON.parse(await window.editor.save())
        .bonds.slice(-6)
        .every((b) => b.order === 4),
    null,
    { polling: 250 },
  );
  assert.equal(previousScience.results.length, 2);
  assert.deepEqual(
    await page.evaluate(async () => JSON.parse(await window.editor.save()).science),
    previousScience,
  );

  const result = await page.evaluate(async () => {
    const requests = Array.from({ length: 12 }, () => window.editor.load(window.largeFile, "rsk"));
    const outcomes = await Promise.allSettled(requests);
    return {
      failures: outcomes.slice(0, -1).map((r) => r.reason?.message),
      last: outcomes.at(-1).status,
      error: outcomes.at(-1).reason?.message,
      atoms: JSON.parse(await window.editor.save()).atoms.length,
    };
  });
  assert.equal(result.last, "fulfilled", JSON.stringify(result));
  assert.equal(result.atoms, JSON.parse(input).atoms.length);
  assert.ok(result.failures.every((message) => /newer load/.test(message)));
  await page.evaluate(async () => {
    window.editor.destroy();
    const { mount } = await import("/src/editor.js");
    const jobs = window.jobs;
    jobs.length = 0;
    const handle = {
      kind: "file",
      name: "Molecule.rsk",
      async getFile() {
        return new File([window.largeFile], this.name);
      },
      async queryPermission({ mode }) {
        jobs.push("query-" + mode);
        return "prompt";
      },
      async requestPermission({ mode }) {
        jobs.push("ask-" + mode);
        return "granted";
      },
      async createWritable() {
        return {
          async write(bytes) {
            jobs.push("write");
            window.written = JSON.parse(new TextDecoder().decode(bytes));
          },
          async close() {
            jobs.push("close");
          },
        };
      },
    };
    window.showOpenFilePicker = async () => [handle];
    window.editor = await mount(document.querySelector("main"), { cjkFont: false, title: true });
    document.querySelector("canvas").focus();
  });
  await page.keyboard.press(shortcut + "+o");
  await page.waitForFunction(() => window.jobs.includes("parse"));
  await page.waitForFunction(() => document.title.includes("Molecule"));
  await page.keyboard.press(shortcut + "+s");
  await page.waitForFunction(() => window.jobs.includes("close"));
  const saved = await page.evaluate(() => ({
    jobs: window.jobs,
    atoms: window.written.atoms.length,
  }));
  assert.equal(saved.atoms, JSON.parse(input).atoms.length);
  assert.deepEqual(saved.jobs, [
    "parse",
    "query-readwrite",
    "ask-readwrite",
    "encode",
    "write",
    "close",
  ]);
  // Change the saved molecule using the normal editor commands. Observe the
  // committed IndexedDB snapshot without racing the one-second draft timer.
  await page.evaluate(() => {
    window.jobs.length = 0;
    window.writes = [];
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function (value, key) {
      const request = put.apply(this, arguments);
      if (this.name === "files" && String(key).startsWith("recovery/")) {
        this.transaction.addEventListener("complete", () => {
          window.writes.push(key);
          if (window.draft) return;
          this.transaction.db.transaction("files").objectStore("files").get(key).onsuccess = (
            event,
          ) => {
            window.draft = JSON.parse(new TextDecoder().decode(event.target.result));
          };
        });
      }
      return request;
    };
    document.querySelector("canvas").focus();
  });
  await page.keyboard.press(shortcut + "+a");
  await page.keyboard.press("Alt+ArrowDown");
  await page.waitForFunction(() => window.editor.isDirty());
  await page.waitForFunction(() => !!window.draft);
  const recovered = await page.evaluate(() => ({
    jobs: window.jobs,
    changed:
      JSON.stringify(window.written.models) !== JSON.stringify(window.draft.document.models) ||
      window.written.atoms[0].position.x !== window.draft.document.atoms[0].position.x,
    results:
      JSON.stringify(window.written.science.results) ===
      JSON.stringify(window.draft.document.science.results),
    count: window.draft.document.atoms.length,
  }));
  assert.equal(recovered.count, saved.atoms);
  assert.ok(recovered.changed);
  assert.ok(recovered.results);
  assert.deepEqual(recovered.jobs, ["encode"]);
  await page.evaluate(() => window.editor.destroy());
  if (stress) await draftQueue(page, shortcut, saved.atoms);
}

// More dirty tabs than the drawing worker's eight slots must still leave room
// for an explicit save. Hold the first encode until all tabs have been edited.
async function draftQueue(page, shortcut, atoms) {
  await page.evaluate(async () => {
    window.writes.length = 0;
    window.jobs.length = 0;
    const { mount } = await import("/src/editor.js");
    window.editor = await mount(document.querySelector("main"), { cjkFont: false });
  });
  const tabs = shortcut === "Meta" ? "Control" : "Alt";
  for (let i = 0; i < 9; i++) {
    if (i) {
      await page.keyboard.press(tabs + "+n");
      await page.waitForFunction(
        async (i) => (await window.editor.documents()).length === i + 1,
        i,
      );
    }
    await page.evaluate(async (i) => {
      await window.editor.load(window.largeFile, "rsk", { name: "Sample " + i + ".rsk" });
      document.querySelector("canvas").focus();
    }, i);
  }
  await page.evaluate(() => (window.holdDrawing = true));
  for (let i = 0; i < 9; i++) {
    await page.keyboard.press(shortcut + "+a");
    await page.keyboard.press("Alt+ArrowDown");
    await page.waitForFunction(
      async (i) => (await window.editor.documents()).filter((d) => d.dirty).length === i + 1,
      i,
    );
    if (i < 8) {
      await page.keyboard.press(tabs + "+[");
      await page.waitForFunction(async () =>
        (await window.editor.documents()).some((d) => d.active && !d.dirty),
      );
    }
  }
  await page.waitForFunction(() => !!window.blocked);
  // Give the last dirty tab one autosave tick before the explicit save.
  await page.waitForTimeout(1500);
  const saved = await page.evaluate(async () => {
    // The snapshot and documents requests go through the same editor channel.
    // Let the save enqueue its work before releasing the first draft.
    const [data] = await Promise.all([
      window.editor.save(),
      window.editor.documents().then(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0));
        window.release();
      }),
    ]);
    return { atoms: JSON.parse(data).atoms.length, writes: window.writes.length };
  });
  assert.equal(saved.atoms, atoms);
  assert.ok(saved.writes < 9, "explicit save waited behind every draft");
  await page.waitForFunction(() => new Set(window.writes).size === 9);
  assert.equal(await page.evaluate(() => window.jobs.filter((j) => j === "encode").length), 10);

  // Tear down with one active draft and one waiting for its turn. Neither
  // should start a worker or commit to IndexedDB after a new mount.
  const count = await page.evaluate(() => {
    window.holdDrawing = true;
    return window.writes.length;
  });
  assert.equal(count, 9);
  await page.keyboard.press(shortcut + "+a");
  await page.keyboard.press("Alt+ArrowDown");
  await page.waitForFunction(() => !!window.blocked);
  const previous = await page.evaluate(
    async () => (await window.editor.documents()).find((d) => d.active).id,
  );
  await page.keyboard.press(tabs + "+]");
  await page.waitForFunction(
    async (id) => (await window.editor.documents()).some((d) => d.active && d.id !== id),
    previous,
  );
  await page.keyboard.press(shortcut + "+a");
  await page.keyboard.press("Alt+ArrowDown");
  await page.waitForTimeout(1500);
  const result = await page.evaluate(async () => {
    window.jobs.length = 0;
    window.editor.destroy();
    const { mount } = await import("/src/editor.js");
    window.editor = await mount(document.querySelector("main"), { cjkFont: false });
    await window.editor.load(window.largeFile, "rsk");
    const atoms = JSON.parse(await window.editor.save()).atoms.length;
    window.editor.destroy();
    return { atoms, jobs: window.jobs, writes: window.writes.length };
  });
  assert.deepEqual(result, { atoms, jobs: ["stopped", "parse", "encode"], writes: count });
}

async function statusBarLuminance(page, locator) {
  await page.evaluate(
    () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
  );
  const png = await locator.screenshot();
  return page.evaluate(
    async (bytes) => {
      const bitmap = await createImageBitmap(
        new Blob([new Uint8Array(bytes)], { type: "image/png" }),
      );
      const canvas = document.createElement("canvas");
      canvas.width = bitmap.width;
      canvas.height = bitmap.height;
      const ctx = canvas.getContext("2d");
      ctx.drawImage(bitmap, 0, 0);
      bitmap.close();
      // Sample inside the bottom status bar (present in both editable and read-only views).
      const y = Math.floor(canvas.height * 0.96);
      const height = Math.max(1, Math.floor(canvas.height * 0.03));
      const { data } = ctx.getImageData(0, y, canvas.width, height);
      let total = 0;
      for (let i = 0; i < data.length; i += 4) {
        total += 0.2126 * data[i] + 0.7152 * data[i + 1] + 0.0722 * data[i + 2];
      }
      return total / (data.length / 4);
    },
    [...png],
  );
}

async function studioFiles(page) {
  await page.goto(origin);
  const shortcut = await page.evaluate(async () => {
    const { mount } = await import("/src/editor.js");
    const source = JSON.stringify({
      format: "reshiki.studio3d.v1",
      structure: {
        name: "Helium",
        atoms: [{ element: "He", xyz: [0, 0, 0], charge: 0, label: "", frozen: false }],
        bonds: [],
        notes: [],
      },
      repeat: [1, 1, 1],
      copy_opacity: 0.34,
      show_cell: true,
      show_polyhedra: false,
    });
    window.writes = [];
    window.permission = "granted";
    const handle = {
      kind: "file",
      name: "Helium.rsk3d",
      async getFile() {
        if (window.holdNextRead) {
          window.holdNextRead = false;
          await new Promise((resolve) => (window.resumeRead = resolve));
        }
        return new File([source], this.name);
      },
      async queryPermission() {
        return window.permission;
      },
      async requestPermission() {
        window.denied = true;
        return window.permission;
      },
      async isSameEntry(other) {
        if (this.entry === other.entry) window.matched = true;
        return this.entry === other.entry;
      },
      async createWritable() {
        const { name, entry } = this;
        let saved;
        return {
          async write(bytes) {
            saved = JSON.parse(new TextDecoder().decode(bytes));
          },
          async close() {
            window.writes.push({ name, entry, saved });
          },
        };
      },
    };
    // Each pick returns a fresh handle, even for the same file.
    window.entry = {};
    window.showOpenFilePicker = async () => [{ ...handle, entry: window.entry }];
    window.showSaveFilePicker = async (options) => {
      window.picker = options;
      if (window.cancelPicker) throw new DOMException("Canceled", "AbortError");
      return { ...handle, entry: {}, name: "Copy.rsk3d.json" };
    };
    window.editor = await mount(document.querySelector("main"), { cjkFont: false });
    await window.editor.focus();
    return navigator.platform.includes("Mac") ? "Meta" : "Control";
  });
  // The editor answers documents() asynchronously. Wait for the actual
  // result, since a pending promise can itself satisfy waitForFunction.
  const waitForTabs = async (count) => {
    await page.evaluate(async (count) => {
      const deadline = performance.now() + 30_000;
      while ((await window.editor.documents()).length !== count) {
        if (performance.now() > deadline) throw Error("Studio tab did not open");
        await new Promise(requestAnimationFrame);
      }
    }, count);
  };
  await page.keyboard.press(shortcut + "+o");
  await waitForTabs(2);
  const refused = await page.evaluate(async () => {
    const results = await Promise.allSettled([window.editor.save(), window.editor.markSaved()]);
    return results.map((r) => r.reason?.message);
  });
  for (const message of refused) assert.match(message, /3D Studio/);
  await page.keyboard.press(shortcut + "+s");
  await page.waitForFunction(() => window.writes.length === 1);
  const { name, saved } = await page.evaluate(() => window.writes[0]);
  assert.equal(name, "Helium.rsk3d");
  assert.equal(saved.format, "reshiki.studio3d.v1");
  assert.equal(saved.structure.atoms[0].element, "He");
  await page.keyboard.press(shortcut + "+a");
  await page.keyboard.press("Backspace");
  const dirty = async () => (await window.editor.documents()).find((tab) => tab.active).dirty;
  await page.waitForFunction(() => window.editor.isDirty());
  await page.evaluate(() => {
    window.permission = "denied";
  });
  await page.keyboard.press(shortcut + "+s");
  await page.waitForFunction(() => window.denied);
  assert.equal(await page.evaluate(dirty), true);
  await page.evaluate(() => {
    window.permission = "granted";
    window.cancelPicker = true;
  });
  await page.keyboard.press(shortcut + "+Shift+s");
  await page.waitForFunction(() => window.picker);
  assert.equal(await page.evaluate(dirty), true);
  assert.equal(await page.evaluate(() => window.writes.length), 1);
  await page.evaluate(() => {
    window.cancelPicker = false;
  });
  await page.keyboard.press(shortcut + "+Shift+s");
  await page.waitForFunction(() => window.writes.length === 2);
  await page.waitForFunction(() => !window.editor.isDirty());
  await page.keyboard.press(shortcut + "+s");
  await page.waitForFunction(() => window.writes.length === 3);
  assert.deepEqual(await page.evaluate(() => window.writes.map((w) => w.name)), [
    "Helium.rsk3d",
    "Copy.rsk3d.json",
    "Copy.rsk3d.json",
  ]);
  // A save picker can truncate a file before its handle is returned. With
  // another bound tab, Save As must offer a download without opening it.
  await page.evaluate(() => {
    window.picker = null;
  });
  // Use the Studio Import command. The native
  // file must keep its handle and a second import must reuse the same tab.
  const importStructure = async () => {
    await page.keyboard.press(shortcut + "+k");
    await page.keyboard.type("import structure");
    await page.keyboard.press("Enter");
  };
  const open = () => page.keyboard.press(shortcut + "+o");
  // Retry the same file while its first read is held. Exercise both completion
  // orders, with a different file of the same name on the second pass.
  for (const [slow, retry, count] of [
    [open, importStructure, 3],
    [importStructure, open, 4],
  ]) {
    await page.evaluate((newFile) => {
      if (newFile) window.entry = {};
      window.holdNextRead = true;
      window.resumeRead = null;
      window.matched = false;
    }, count === 4);
    await slow();
    await page.waitForFunction(() => !!window.resumeRead);
    await retry();
    await waitForTabs(count);
    // The late read must leave edits in the winning tab intact.
    if (slow === open) {
      await page.keyboard.press(shortcut + "+a");
      await page.keyboard.press("Backspace");
      await page.waitForFunction(() => window.editor.isDirty());
    }
    await page.evaluate(() => window.resumeRead());
    await page.waitForFunction(() => window.matched);
    await page.keyboard.press(shortcut + "+s");
    await page.waitForFunction((n) => window.writes.length === n + 1, count);
    const atoms = await page.evaluate(() => window.writes.at(-1).saved.structure.atoms.length);
    assert.equal(atoms, slow === open ? 0 : 1);
    assert.equal(await page.evaluate(() => window.writes.at(-1).entry === window.entry), true);
    assert.equal(await page.evaluate(() => window.writes.at(-1).name), "Helium.rsk3d");
    assert.equal(await page.evaluate(async () => (await window.editor.documents()).length), count);
  }
  await page.evaluate(() => {
    window.matched = false;
  });
  await importStructure();
  await page.waitForFunction(() => window.matched);
  await page.keyboard.press(shortcut + "+a");
  await page.keyboard.press("Backspace");
  await page.waitForFunction(() => window.editor.isDirty());
  await page.keyboard.press(shortcut + "+Shift+s");
  await page.evaluate(
    () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
  );
  const downloading = page.waitForEvent("download");
  await page.keyboard.press("Enter");
  const download = await downloading;
  assert.match(download.suggestedFilename(), /\.rsk3d(\.json)?$/i);
  assert.equal(
    JSON.parse(await readFile(await download.path(), "utf8")).format,
    "reshiki.studio3d.v1",
  );
  assert.equal(await page.evaluate(dirty), true);
  assert.equal(await page.evaluate(() => window.picker), null);
  assert.equal(await page.evaluate(() => window.writes.length), 5);
  assert.equal(await page.evaluate(async () => (await window.editor.documents()).length), 4);
  await page.evaluate(() => window.editor.destroy());
}

async function hostControls(page) {
  await page.goto(origin);
  const shortcut = await page.evaluate(async () => {
    const decoy = document.createElement("canvas");
    decoy.id = "decoy";
    decoy.tabIndex = 0;
    decoy.width = 1;
    decoy.height = 1;
    document.body.append(decoy);
    decoy.focus();
    const { mount } = await import("/src/editor.js");
    window.editor = await mount(document.querySelector("main"), {
      cjkFont: false,
      data: "CCO",
      format: "smiles",
      theme: "light",
    });
    return navigator.platform.includes("Mac") ? "Meta" : "Control";
  });

  // Direct mount: theme luminance, canvas focus, edit, protected load, undo/redo, text draft.
  const lightLum = await statusBarLuminance(page, page.locator("main canvas"));
  assert.equal(
    await page.evaluate(async () => {
      document.getElementById("decoy").focus();
      await window.editor.focus();
      return document.activeElement === document.querySelector("main canvas");
    }),
    true,
  );
  const before = await page.evaluate(async () => JSON.parse(await window.editor.save()));
  await page.keyboard.press(shortcut + "+a");
  await page.keyboard.press("Alt+ArrowDown");
  await page.waitForFunction(() => window.editor.isDirty());
  const edited = await page.evaluate(async () => JSON.parse(await window.editor.save()));
  assert.notEqual(edited.atoms[0].position.y, before.atoms[0].position.y);

  await assert.rejects(
    page.evaluate(() => window.editor.load("CC", "smiles", { protectUnsaved: true })),
  );
  assert.deepEqual(
    await page.evaluate(async () => ({
      dirty: window.editor.isDirty(),
      atoms: JSON.parse(await window.editor.save()).atoms.length,
    })),
    { dirty: true, atoms: 3 },
  );

  await page.evaluate(() => window.editor.undo());
  await page.waitForFunction(() => !window.editor.isDirty());
  assert.equal(
    await page.evaluate(async () => JSON.parse(await window.editor.save()).atoms[0].position.y),
    before.atoms[0].position.y,
  );
  await page.evaluate(() => window.editor.redo());
  await page.waitForFunction(() => window.editor.isDirty());
  assert.equal(
    await page.evaluate(async () => JSON.parse(await window.editor.save()).atoms[0].position.y),
    edited.atoms[0].position.y,
  );
  await page.evaluate(() => window.editor.undo());
  await page.waitForFunction(() => !window.editor.isDirty());

  // Clean tab with an active text draft still rejects protectUnsaved: true.
  await page.evaluate(() => window.editor.focus());
  const box = await page.locator("main canvas").boundingBox();
  await page.keyboard.press("t");
  await page.mouse.click(box.x + box.width * 0.3, box.y + box.height * 0.3);
  await page.waitForFunction(() => document.activeElement?.tagName === "TEXTAREA");
  await page.keyboard.type("draft");
  await assert.rejects(
    page.evaluate(() => window.editor.load("CC", "smiles", { protectUnsaved: true })),
  );
  await page.keyboard.press("Escape");
  await page.waitForFunction(() => document.activeElement?.tagName !== "TEXTAREA");
  assert.equal(
    await page.evaluate(async () => {
      await window.editor.load("CC", "smiles", { protectUnsaved: true });
      return JSON.parse(await window.editor.save()).atoms.length;
    }),
    2,
  );
  await page.evaluate(() => window.editor.destroy());

  // Direct mount: readOnly + dark theme blocks user edits and undo/redo.
  await page.evaluate(async () => {
    const { mount } = await import("/src/editor.js");
    window.editor = await mount(document.querySelector("main"), {
      cjkFont: false,
      data: "CCO",
      format: "smiles",
      readOnly: true,
      theme: "dark",
    });
  });
  const darkLum = await statusBarLuminance(page, page.locator("main canvas"));
  assert.ok(lightLum - darkLum > 40, `Expected dark (${darkLum}) darker than light (${lightLum})`);
  assert.equal(
    await page.evaluate(() => document.querySelector("main canvas")?.getAttribute("aria-label")),
    "ReShiki molecular drawing viewer",
  );
  await page.evaluate(() => window.editor.focus());
  const roBefore = await page.evaluate(async () => JSON.parse(await window.editor.save()));
  await page.keyboard.press(shortcut + "+a");
  await page.keyboard.press("Alt+ArrowDown");
  await page.keyboard.press("Backspace");
  await page.keyboard.press("t");
  await page.mouse.click(box.x + box.width * 0.3, box.y + box.height * 0.3);
  assert.equal(await page.evaluate(() => document.activeElement?.tagName === "TEXTAREA"), false);
  await assert.rejects(page.evaluate(() => window.editor.undo()));
  await assert.rejects(page.evaluate(() => window.editor.redo()));
  const roAfter = await page.evaluate(async () => ({
    dirty: window.editor.isDirty(),
    doc: JSON.parse(await window.editor.save()),
  }));
  assert.equal(roAfter.dirty, false);
  assert.deepEqual(roAfter.doc.atoms, roBefore.atoms);
  assert.deepEqual(roAfter.doc.annotations, roBefore.annotations);
  await page.evaluate(() => window.editor.destroy());

  // Iframe parity: focus, user edit, protected load, undo/redo, readOnly + dark theme.
  await page.evaluate(async () => {
    const { embed } = await import("/src/embed.js");
    window.frameEditor = embed(document.querySelector("main"), { cjkFont: false, theme: "light" });
    await window.frameEditor.ready;
    await window.frameEditor.load("CCO", "smiles");
  });
  const iframeLightLum = await statusBarLuminance(page, page.locator("main iframe"));
  assert.deepEqual(
    await page.evaluate(async () => {
      document.getElementById("decoy").focus();
      await window.frameEditor.focus();
      const iframe = document.querySelector("main iframe");
      return {
        hostFocused: document.activeElement === iframe,
        innerTag: iframe.contentDocument?.activeElement?.tagName ?? null,
      };
    }),
    { hostFocused: true, innerTag: "CANVAS" },
  );
  const frameBefore = await page.evaluate(async () => JSON.parse(await window.frameEditor.save()));
  await page.keyboard.press(shortcut + "+a");
  await page.keyboard.press("Alt+ArrowDown");
  await page.waitForFunction(() => window.frameEditor.isDirty());
  await assert.rejects(
    page.evaluate(() => window.frameEditor.load("CC", "smiles", { protectUnsaved: true })),
  );
  await page.evaluate(() => window.frameEditor.undo());
  await page.waitForFunction(() => !window.frameEditor.isDirty());
  assert.equal(
    await page.evaluate(
      async () => JSON.parse(await window.frameEditor.save()).atoms[0].position.y,
    ),
    frameBefore.atoms[0].position.y,
  );
  await page.evaluate(() => window.frameEditor.redo());
  await page.waitForFunction(() => window.frameEditor.isDirty());
  await page.evaluate(() => window.frameEditor.destroy());

  await page.evaluate(async () => {
    const { embed } = await import("/src/embed.js");
    window.frameEditor = embed(document.querySelector("main"), {
      cjkFont: false,
      readOnly: true,
      theme: "dark",
    });
    await window.frameEditor.ready;
    await window.frameEditor.load("CCO", "smiles");
    await window.frameEditor.focus();
  });
  const iframeDarkLum = await statusBarLuminance(page, page.locator("main iframe"));
  assert.ok(
    iframeLightLum - iframeDarkLum > 40,
    `Expected dark iframe (${iframeDarkLum}) darker than light (${iframeLightLum})`,
  );
  await page.keyboard.press(shortcut + "+a");
  await page.keyboard.press("Alt+ArrowDown");
  await page.keyboard.press("Backspace");
  await assert.rejects(page.evaluate(() => window.frameEditor.undo()));
  await assert.rejects(page.evaluate(() => window.frameEditor.redo()));
  assert.deepEqual(
    await page.evaluate(async () => ({
      dirty: window.frameEditor.isDirty(),
      atoms: JSON.parse(await window.frameEditor.save()).atoms.length,
    })),
    { dirty: false, atoms: 3 },
  );
  await page.evaluate(() => window.frameEditor.destroy());

  // Custom element: read-only/theme attributes, sync native focus(), undo/redo rejection.
  const elementResult = await page.evaluate(async () => {
    await import("/src/element.js");
    const el = document.createElement("reshiki-editor");
    el.setAttribute("cjk-font", "false");
    el.setAttribute("read-only", "");
    el.setAttribute("theme", "dark");
    document.querySelector("main").append(el);
    await el.ready;
    await el.load("CCO", "smiles");
    document.getElementById("decoy").focus();
    const returned = el.focus();
    const focusedCanvas = document.activeElement === el.querySelector("canvas");
    const undoErr = await el.undo().then(
      () => null,
      (error) => error.message,
    );
    const redoErr = await el.redo().then(
      () => null,
      (error) => error.message,
    );
    el.remove();
    document.getElementById("decoy").remove();
    return {
      returned,
      focusedCanvas,
      undoRejected: Boolean(undoErr),
      redoRejected: Boolean(redoErr),
    };
  });
  assert.deepEqual(elementResult, {
    returned: undefined,
    focusedCanvas: true,
    undoRejected: true,
    redoRejected: true,
  });
}

// The host API works on an immutable snapshot. A panel command goes through
// the editor's job bridge and attaches the result to the open document.
async function molecularCalculations(page) {
  for (const mode of ["mount", "element", "embed"]) {
    await page.goto(origin);
    const shortcut = await page.evaluate(async (mode) => {
      const { createXtb } = await import("/xtb/index.js");
      const owner = document.querySelector("main");
      const options = { xtb: createXtb(), cjkFont: false };
      if (mode === "mount") {
        const { mount } = await import("/src/editor.js");
        window.editor = await mount(owner, options);
      } else if (mode === "element") {
        await import("/src/element.js");
        const element = document.createElement("reshiki-editor");
        element.setAttribute("cjk-font", "false");
        element.xtb = options.xtb;
        owner.append(element);
        window.editor = element;
        await element.ready;
      } else {
        const { embed } = await import("/src/embed.js");
        window.editor = embed(owner, options);
        await window.editor.ready;
      }
      await window.editor.load("CCO", "smiles");
      return navigator.platform.includes("Mac") ? "Meta" : "Control";
    }, mode);
    const snapshot = await page.evaluate(async () => {
      const before = await window.editor.save("rsk");
      const result = await window.editor.calculate({ method: "gfn2", optimize: true });
      const unchanged = before === (await window.editor.save("rsk"));
      await window.editor.focus();
      return {
        unchanged,
        atoms: result.numbers.length,
        converged: result.converged,
        energy: result.energy,
      };
    });
    const { energy, ...state } = snapshot;
    assert.deepEqual(state, { unchanged: true, atoms: 9, converged: true });
    await page.keyboard.press(shortcut + "+a");
    await page.keyboard.press(shortcut + "+r");
    const result = await page.evaluate(async () => {
      // save() is asynchronous. A promise itself satisfies waitForFunction.
      const deadline = performance.now() + 60_000;
      while (performance.now() < deadline) {
        const results = JSON.parse(await window.editor.save("rsk")).science?.results;
        if (results?.length === 1) return results[0].result;
        await new Promise((resolve) => setTimeout(resolve, 300));
      }
      throw Error("The browser panel did not attach the xTB result");
    });
    assert.equal(result.status, "converged");
    assert.ok(Math.abs(result.energy_hartree - energy) < 1e-8, mode);
    if (mode === "element") await page.evaluate(() => window.editor.remove());
    else await page.evaluate(() => window.editor.destroy());
  }
}

const names = process.argv.slice(2);
for (const name of names.length ? names : ["chromium", "webkit", "firefox"]) {
  assert.ok(["chromium", "webkit", "firefox"].includes(name), `Unknown browser: ${name}`);
  // Headless shell lacks Chromium's built-in PDF viewer.
  const browser = await playwright[name].launch({
    headless: true,
    ...(name === "chromium" && { channel: "chromium", args: ["--enable-unsafe-swiftshader"] }),
  });
  try {
    const context = await browser.newContext({ serviceWorkers: "block" });
    await context.route("**/*", serve);
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    // embed.destroy() detaches the host listener before the frame's pagehide.
    // Also catch a false crash reported inside the closing frame itself.
    page.on("console", (message) => {
      if (
        /onCrash|editor window stopped unexpectedly|content security policy/i.test(message.text())
      ) {
        errors.push(message.text());
      }
    });
    await replaceDuringMount(page, true);
    await replaceDuringMount(page, false);
    await replaceDuringStalledFont(page);
    await host(page);
    if (name === "chromium") await printHandoff(page);
    else await page.evaluate(() => window.editor.destroy());
    await fileWorker(page, name === "chromium");
    await studioFiles(page);
    await hostControls(page);
    if (withXtb) await molecularCalculations(page);
    assert.deepEqual(errors, []);
    console.log(`${name}: editor lifecycle checks passed`);
  } finally {
    await browser.close();
  }
}
