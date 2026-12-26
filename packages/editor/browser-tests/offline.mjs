// Run with a packaged, unpacked demo, optionally followed by a newer build:
// node packages/editor/browser-tests/offline.mjs path/to/demo [path/to/updated/demo]
// Use an isolated Chromium profile and serve the archive through Playwright.
// Install Playwright separately or set RESHIKI_PLAYWRIGHT_MODULE to its index.mjs.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { extname, resolve, sep } from "node:path";

const { chromium } = await import(process.env.RESHIKI_PLAYWRIGHT_MODULE ?? "playwright");
const [original, update] = process.argv.slice(2);
assert(original, "Pass the path to the unpacked demo directory");
let root = resolve(original);
let offline = false;
let failRegisterOnce = true;
let failCoreOnce = true;
let beforeCoreFailure; // A promise that holds failing requests until it resolves.
let failToolsOnce = true;
let toolDownloads = 0;
let failExamplesOnce = !update;
const url = "https://packaged.reshiki.test/demo/";
const DRAWING_READY = "2D ready offline. Tools download as needed.";
const rootUrl = new URL("/", url).href;
const rootWorkerUrl = new URL("/host.js", url).href;
const isWorkerWasm = (requestUrl) => {
  if (!requestUrl.startsWith(url)) return false;
  const pathname = new URL(requestUrl).pathname;
  return pathname.startsWith("/demo/dist/worker/") && pathname.endsWith(".wasm");
};
// The files a release's service worker lists, as URLs.
const listed = async (directory) => {
  const source = await readFile(resolve(directory, "demo-sw.js"), "utf8");
  return [...source.matchAll(/^ {2}"\.\/(.+)",?$/gm)].map(([, name]) => url + name).sort();
};
const oldFiles = await listed(root);
const isTool = (file) => /\/demo\/(dist\/worker\/|src\/worker[.-])/.test(file);
const types = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
  ".webmanifest": "application/manifest+json",
  ".png": "image/png",
  ".rsk": "application/octet-stream",
};
const browser = await chromium.launch({
  channel: "chromium",
  args: ["--enable-unsafe-swiftshader"],
});
try {
  const context = await browser.newContext();
  await context.route(/^https?:/, async (route) => {
    if (offline) return route.abort("internetdisconnected");
    const request = route.request().url();
    if (request === rootUrl) {
      return route.fulfill({ body: "<!doctype html>", contentType: "text/html" });
    }
    if (request === rootWorkerUrl) {
      return route.fulfill({
        body: 'self.addEventListener("fetch", () => {});',
        contentType: "text/javascript",
      });
    }
    if (!request.startsWith(url)) return route.abort();
    if (request === url + "demo-sw.js" && failRegisterOnce) {
      failRegisterOnce = false;
      return route.abort("failed");
    }
    const pathname = new URL(request).pathname;
    if (failExamplesOnce && pathname.startsWith("/demo/src/demo-examples.")) {
      failExamplesOnce = false;
      return route.abort("failed");
    }
    // Only the service worker loads this icon, so the editor itself mounts
    // cleanly and keeps working when the install or a cache repair fails.
    if (failCoreOnce && request === url + "icon-512.png") {
      failCoreOnce = false;
      await beforeCoreFailure;
      return route.abort("failed");
    }
    if (isWorkerWasm(request)) {
      toolDownloads += 1;
      if (failToolsOnce) {
        failToolsOnce = false;
        return route.abort("failed");
      }
    }
    const path = resolve(root, pathname.slice("/demo/".length) || "index.html");
    if (!path.startsWith(root + sep)) return route.abort();
    // Keep the immutable worker wasm out of Chromium's HTTP cache so a cache
    // repair fetch hits this route even when the worker uses force-cache.
    const headers = isWorkerWasm(request) ? { "cache-control": "no-store" } : undefined;
    const body = await readFile(path).catch(() => null);
    // An older release's repair also fails on the new page or a file that is gone.
    if (oldFiles.includes(request) && (!body || pathname === "/demo/index.html")) {
      await beforeCoreFailure;
    }
    if (!body) return route.fulfill({ status: 404 });
    return route.fulfill({
      body,
      contentType: types[extname(path)],
      headers,
    });
  });
  const page = await context.newPage();
  page.setDefaultTimeout(60_000);
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const offlineStatus = page.locator("#demo-offline");
  const retryButton = page.locator("#demo-offline-retry");
  const toolsButton = page.locator("#demo-offline-tools");
  const assertOfflineFailed = async () => {
    assert.equal(await offlineStatus.isVisible(), true);
    assert.doesNotMatch(await offlineStatus.textContent(), /ready offline/i);
    const state = await page.evaluate(async () => ({
      controller: navigator.serviceWorker.controller?.scriptURL ?? null,
      caches: (await caches.keys()).filter((name) => name.startsWith("reshiki-demo:")).length,
    }));
    assert.equal(state.controller?.startsWith(url) ?? false, false);
    assert.equal(state.caches, 0);
  };
  const waitForStatus = async (text) => {
    await page.waitForFunction(
      ([demoUrl, text]) =>
        Boolean(navigator.serviceWorker.controller?.scriptURL.startsWith(demoUrl)) &&
        document.getElementById("demo-offline")?.textContent === text,
      [url, text],
    );
    await retryButton.waitFor({ state: "hidden" });
    assert.equal(await offlineStatus.isVisible(), true);
  };
  const demoCache = () =>
    page.evaluate(async () => {
      const names = (await caches.keys()).filter((name) => name.startsWith("reshiki-demo:"));
      const requests = names.length ? await (await caches.open(names[0])).keys() : [];
      return { names, urls: requests.map((request) => request.url).sort() };
    });
  // Register a pass-through root worker first; a parent scope must never make
  // /demo/ report ready offline when its own worker fails to register or install.
  await page.goto(rootUrl);
  await page.evaluate(async () => {
    await navigator.serviceWorker.register("/host.js", { scope: "/" });
    await navigator.serviceWorker.ready;
  });
  // The first use of the chemistry worker should happen offline.
  await page.goto(url);
  await page.waitForFunction(() => typeof window.editor?.documents === "function");
  await retryButton.waitFor({ state: "visible" });
  assert.equal(failRegisterOnce, false, "Expected initial demo-sw.js registration to abort once");
  assert.equal(failCoreOnce, true);
  await assertOfflineFailed();
  const files = await listed(root);
  const core = files.filter((file) => !isTool(file));
  assert.ok(files.some(isWorkerWasm), "Expected the release to list the worker wasm");
  // Older releases save everything at once. They only matter here as the
  // installed release that an update replaces.
  const light = (await toolsButton.count()) > 0;
  assert.ok(light || update, "Expected a button that keeps all tools offline");
  if (!light) failToolsOnce = false;
  const allReady = light ? "All tools ready offline" : "Ready offline";
  if (!update) {
    // Retrying the picker should leave the running editor intact.
    await page.locator("#demo-example-retry").click();
    await page.locator("#demo-open-example:enabled").waitFor({ timeout: 10_000 });
  }
  // Edit a text-only drawing so the chemistry worker stays unused until offline.
  await page.evaluate(async () => {
    window.__beforeRetry = {
      editor: window.editor,
      canvas: document.querySelector("#editor canvas"),
    };
    const drawing = JSON.parse(await window.editor.save("rsk"));
    drawing.annotations.push({ id: 1, position: { x: 0, y: 0 }, text: "Keep before retry" });
    await window.editor.load(JSON.stringify(drawing), "rsk");
  });
  // First retry registers demo-sw.js, then hits the async install abort.
  await Promise.all([
    context.waitForEvent("request", {
      predicate: (request) => request.url() === url + "icon-512.png",
      timeout: 60_000,
    }),
    retryButton.click(),
  ]);
  await retryButton.waitFor({ state: "visible" });
  assert.equal(failCoreOnce, false, "Expected install to abort the icon once");
  await assertOfflineFailed();
  // Second retry completes the automatic install.
  await retryButton.click();
  if (light) {
    await waitForStatus(DRAWING_READY);
    assert.equal(toolDownloads, 0, "The worker wasm must wait until it is needed or chosen");
    assert.deepEqual((await demoCache()).urls, core);
    // The editor and the examples already open offline, beside the unsaved edit.
    offline = true;
    await context.setOffline(true);
    const sample = await context.newPage();
    try {
      await sample.goto(url + "open.html?offline&example=aspirin");
      await sample.waitForFunction(() => document.title.includes("aspirin.rsk"));
    } finally {
      // Its Properties would otherwise start a worker of their own online.
      await sample.close();
      await context.setOffline(false);
      offline = false;
    }
    // A tab with an empty drawing has nothing to run in a worker.
    const other = await context.newPage();
    try {
      await other.goto(url);
      const otherStatus = other.locator("#demo-offline");
      await otherStatus.filter({ hasText: DRAWING_READY }).waitFor();
      assert.equal(toolDownloads, 0);
      // An export starts the real worker. If its download fails, only the tab
      // that asked says so. The PNG itself may still come from the page.
      const exportPng = () =>
        page.evaluate(async () => void (await window.editor.exportImage("png")));
      const drawing = await page.evaluate(() => window.editor.save("rsk"));
      await exportPng();
      await offlineStatus.filter({ hasText: /tool could not load/i }).waitFor();
      assert.equal(failToolsOnce, false, "Expected the worker to abort once");
      assert.equal(toolDownloads, 1);
      assert.equal(other.workers().length, 0);
      assert.equal(await otherStatus.textContent(), DRAWING_READY);
      // The next export downloads the worker again and clears the message.
      await exportPng();
      await waitForStatus(DRAWING_READY);
      assert.ok(toolDownloads > 1, "Expected the retry to download the worker");
      assert.equal(await page.evaluate(() => window.editor.save("rsk")), drawing);
      assert.deepEqual((await demoCache()).urls, core);
    } finally {
      await other.close();
    }
    failToolsOnce = true;
    // A failed tools download keeps the editor's own files.
    await toolsButton.click();
    await retryButton.waitFor({ state: "visible" });
    assert.equal(failToolsOnce, false, "Expected the tools download to abort once");
    assert.match(await offlineStatus.textContent(), /^2D ready offline\. Other tools not saved/);
    assert.deepEqual((await demoCache()).urls, core);
    await retryButton.click();
  }
  await waitForStatus(allReady);
  // No retry remounted the editor or lost the edit.
  const first = await page.evaluate(async () => {
    const drawing = JSON.parse(await window.editor.save("rsk"));
    const registration = await navigator.serviceWorker.ready;
    return {
      sameEditor: window.editor === window.__beforeRetry.editor,
      sameCanvas:
        Boolean(window.__beforeRetry.canvas) &&
        document.querySelector("#editor canvas") === window.__beforeRetry.canvas,
      annotations: drawing.annotations.map((item) => item.text),
      atoms: drawing.atoms.length,
      scope: registration.scope,
    };
  });
  assert.equal(first.sameEditor, true);
  assert.equal(first.sameCanvas, true);
  assert.deepEqual(first.annotations, ["Keep before retry"]);
  assert.equal(first.atoms, 0);
  assert.equal(first.scope, url);
  const installed = await demoCache();
  assert.equal(installed.names.length, 1);
  assert.deepEqual(installed.urls, files);
  const [firstName] = installed.names;
  // Evict the demo cache while keeping the active registration; reloading must
  // not claim Ready offline until every asset is repaired.
  assert.equal(await page.evaluate((key) => caches.delete(key), firstName), true);
  failCoreOnce = true;
  await page.reload();
  await page.waitForFunction(() => typeof window.editor?.documents === "function");
  await page.waitForFunction(() => {
    const retry = document.getElementById("demo-offline-retry");
    const status = document.getElementById("demo-offline");
    return Boolean(retry && !retry.hidden) || /ready offline/i.test(status?.textContent ?? "");
  });
  assert.equal(await retryButton.isVisible(), true);
  assert.equal(await offlineStatus.isVisible(), true);
  assert.doesNotMatch(await offlineStatus.textContent(), /ready offline/i);
  assert.equal(failCoreOnce, false, "Expected cache repair to abort the icon once");
  await page.evaluate(() => {
    window.__beforeRepair = window.editor;
  });
  await retryButton.click();
  if (light) {
    // The lost cache also held the choice to keep the tools.
    await waitForStatus(DRAWING_READY);
    await toolsButton.click();
  }
  await waitForStatus(allReady);
  assert.equal(
    await page.evaluate(
      async () =>
        window.editor === window.__beforeRepair && (await window.editor.documents()).length > 0,
    ),
    true,
  );
  assert.deepEqual(await demoCache(), installed);
  if (light) {
    // Losing only the worker wasm keeps that choice, so a visit repairs it.
    await page.evaluate(
      async ([key, file]) => (await caches.open(key)).delete(file),
      [firstName, files.find(isWorkerWasm)],
    );
    const before = toolDownloads;
    await page.reload();
    await waitForStatus(allReady);
    assert.equal(toolDownloads, before + 1);
    assert.deepEqual(await demoCache(), installed);
  }
  const countAtoms = (tab) =>
    tab.evaluate(async () => JSON.parse(await window.editor.save("rsk")).atoms.length);
  const nudgeDrawing = async () => {
    await page.evaluate(() => window.editor.focus());
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.press("Alt+ArrowDown");
    await page.waitForFunction(() => window.editor.isDirty());
    return page.evaluate(() => window.editor.save("rsk"));
  };
  if (update) {
    root = resolve(update);
    const example = await readFile(resolve(root, "samples/aspirin.rsk"), "utf8");
    await page.evaluate((text) => window.editor.load(text, "rsk"), example);
    const unsaved = await nudgeDrawing();
    if (!files.includes(url + "samples/aspirin.rsk")) {
      // Open a gallery link with an old tab still in use. Let this page register
      // the normal script before the test requests its separate update URL.
      const gallery = await context.newPage();
      try {
        await gallery.goto(url + "open.html?example=aspirin");
        await gallery.waitForFunction(() => document.title.includes("aspirin.rsk"));
        assert.equal(await countAtoms(gallery), 13);
        await gallery.getByText(/close all demo tabs/).waitFor();
      } finally {
        await gallery.close();
      }
    }
    // Chromium bypasses route interception on registration.update(). Give
    // the packaged script a fresh URL while keeping its scope unchanged.
    await page.evaluate(async () => {
      const registration = await navigator.serviceWorker.register("./demo-sw.js?next", {
        scope: "./",
      });
      const worker = registration.installing;
      if (worker) {
        await new Promise((resolve) =>
          worker.addEventListener("statechange", resolve, { once: true }),
        );
      }
      if (!registration.waiting) throw new Error("The update did not finish installing");
    });
    // An online tab opened while an update waits must stay on the active cached page.
    const cachedHtml = await page.evaluate(
      async (key) => (await (await caches.open(key)).match("./index.html")).text(),
      firstName,
    );
    const second = await context.newPage();
    try {
      // A narrow viewport keeps demo.html from booting a second editor or re-registering.
      await second.setViewportSize({ width: 500, height: 800 });
      const response = await second.goto(url + "?waiting", { waitUntil: "commit" });
      assert.ok(response, "Expected a navigation response for the second tab");
      const secondHtml = await response.text();
      assert.ok(
        secondHtml === cachedHtml,
        "Expected online navigation while an update waits to serve the active cached page",
      );
    } finally {
      await second.close();
    }
    // The old tab is still controlled by the previous release.
    assert.ok(await page.evaluate(async (key) => caches.has(key), firstName));
    assert.equal(await page.evaluate(() => window.editor.save("rsk")), unsaved);
    assert.equal(await page.evaluate(() => window.editor.isDirty()), true);
    // If the old release loses its cache and cannot repair it, a new tab says
    // how to switch to the waiting release. Two releases can share every file
    // name, so fail one download rather than rely on the old files being gone.
    await page.evaluate((key) => caches.delete(key), firstName);
    failCoreOnce = true;
    let failRepair;
    beforeCoreFailure = new Promise((resolve) => (failRepair = resolve));
    const stranded = await context.newPage();
    try {
      await Promise.all([
        context.waitForEvent("request", {
          predicate: (request) => request.url() === url + "icon-512.png",
          timeout: 60_000,
        }),
        stranded.goto(url),
      ]);
      // The advice must show even if the notice was closed during the repair.
      await stranded.locator("#demo-close").click();
      await stranded.locator("#demo-notice").waitFor({ state: "hidden" });
      failRepair();
      await stranded
        .locator("#demo-offline")
        .filter({ hasText: "Tools saved. Save your work, then close all demo tabs" })
        .waitFor();
      assert.equal(failCoreOnce, false, "Expected the old release's repair to fail");
    } finally {
      failRepair();
      await stranded.close();
    }
    assert.equal(await page.evaluate(() => window.editor.save("rsk")), unsaved);
    assert.equal(await page.evaluate(() => window.editor.isDirty()), true);
  }
  // Visiting a page outside the scope releases the old worker before reload.
  await page.goto(new URL("/", url).href);
  if (update) {
    await page.evaluate(async (scope) => {
      const registration = await navigator.serviceWorker.getRegistration(scope);
      const worker = registration.waiting ?? registration.active;
      while (worker.state !== "activated") {
        if (worker.state === "redundant") throw new Error("The update failed to activate");
        await new Promise((resolve) =>
          worker.addEventListener("statechange", resolve, { once: true }),
        );
      }
    }, url);
    assert.equal(await page.evaluate((key) => caches.has(key), firstName), false);
    // A full copy, including one from an older release, stays full.
    assert.deepEqual((await demoCache()).urls, await listed(root));
  }
  offline = true;
  await context.setOffline(true);
  await page.goto(url + "open.html?offline&example=aspirin");
  await page.waitForFunction(() => typeof window.editor?.documents === "function");
  await waitForStatus("All tools ready offline");
  assert.equal(await offlineStatus.isVisible(), true);
  assert.equal(await retryButton.isHidden(), true);
  // Both the gallery link and the picker must work from the installed cache.
  await page.waitForFunction(() => document.title.includes("aspirin.rsk"));
  assert.equal(await countAtoms(page), 13);
  await page.selectOption("#demo-example", "caffeine");
  await page.click("#demo-open-example");
  await page.waitForFunction(() => document.title.includes("caffeine.rsk"));
  assert.equal(await countAtoms(page), 14);
  const edited = await nudgeDrawing();
  await page.selectOption("#demo-example", "aspirin");
  await page.click("#demo-open-example");
  await page.getByText(/This tab has unsaved changes/).waitFor();
  assert.equal(await page.evaluate(() => window.editor.save("rsk")), edited);
  await page.evaluate(() => window.editor.undo());
  await page.waitForFunction(() => !window.editor.isDirty());
  const result = await page.evaluate(async () => {
    const editor = window.editor;
    await editor.load("CCO", "smiles");
    const drawing = JSON.parse(await editor.save("rsk"));
    const png = await editor.exportImage("png");
    const manifest = await (
      await fetch(document.querySelector('link[rel="manifest"]').href)
    ).json();
    const sizes = [];
    for (const icon of manifest.icons) {
      const image = new Image();
      image.src = icon.src;
      await image.decode();
      sizes.push([icon.sizes, image.naturalWidth, image.naturalHeight]);
    }
    return {
      atoms: drawing.atoms.length,
      header: Array.from(png.slice(0, 4)),
      display: manifest.display,
      sizes,
      caches: (await caches.keys()).filter((name) => name.startsWith("reshiki-demo:")),
    };
  });
  assert.equal(result.atoms, 3);
  assert.deepEqual(result.header, [137, 80, 78, 71]);
  assert.equal(result.display, "standalone");
  assert.deepEqual(result.sizes, [
    ["192x192", 192, 192],
    ["512x512", 512, 512],
  ]);
  assert.equal(result.caches.length, 1);
  if (update) assert.notEqual(result.caches[0], firstName);
  assert.deepEqual(errors, []);
  console.log("Offline load, chemistry, PNG and install icons passed", result.caches[0]);
} finally {
  await browser.close();
}
