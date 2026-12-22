// Optional checks against a built editor, with no server. Set RESHIKI_PLAYWRIGHT_MODULE
// to Playwright's index.mjs if installed elsewhere. Pass browser names to select a subset.
import assert from "node:assert/strict";
import { join } from "node:path";
import { readFile } from "node:fs/promises";

const playwright = await import(process.env.RESHIKI_PLAYWRIGHT_MODULE ?? "playwright");
const origin = "https://editor.reshiki.test";
const policy =
  "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; worker-src 'self' blob:; frame-src 'self' blob:; img-src 'self' blob: data:";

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
  if (!/^\/(src|dist)\/.*\.(js|wasm)$/.test(url.pathname)) return route.abort();
  return route.fulfill({
    path: join(import.meta.dirname, "..", url.pathname),
    contentType: url.pathname.endsWith(".wasm") ? "application/wasm" : "text/javascript",
  });
}

async function host(page) {
  await page.goto(origin);
  await page.evaluate(async () => {
    const { mount } = await import("/src/editor.js");
    const owner = document.querySelector("main");
    window.editor = await mount(owner, { cjkFont: false });
    await window.editor.load("C1CCCCC1", "smiles");
  });
  const atoms = () =>
    page.evaluate(async () => JSON.parse(await window.editor.save()).atoms.length);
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

async function fileWorker(page) {
  const input = await readFile(
    join(import.meta.dirname, "../../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk"),
    "utf8",
  );
  await page.goto(origin);
  await page.evaluate(async (input) => {
    const trace = (window.jobs = []);
    // Hold a request at the real worker boundary so the next operation always
    // arrives during an active parse, regardless of the machine's speed.
    window.Worker = class extends Worker {
      postMessage(message, ...args) {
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
  await page.evaluate(() => window.editor.destroy());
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
    await host(page);
    if (name === "chromium") await printHandoff(page);
    else await page.evaluate(() => window.editor.destroy());
    await fileWorker(page);
    assert.deepEqual(errors, []);
    console.log(`${name}: editor lifecycle checks passed`);
  } finally {
    await browser.close();
  }
}
