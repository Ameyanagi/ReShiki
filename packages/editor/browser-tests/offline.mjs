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
const url = "https://packaged.reshiki.test/demo/";
const types = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
  ".webmanifest": "application/manifest+json",
  ".png": "image/png",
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
    if (request === new URL("/", url).href) {
      return route.fulfill({ body: "<!doctype html>", contentType: "text/html" });
    }
    if (!request.startsWith(url)) return route.abort();
    const path = resolve(root, new URL(request).pathname.slice("/demo/".length) || "index.html");
    if (!path.startsWith(root + sep)) return route.abort();
    return route.fulfill({ body: await readFile(path), contentType: types[extname(path)] });
  });
  const page = await context.newPage();
  page.setDefaultTimeout(60_000);
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  // The first use of the chemistry worker should happen offline.
  await page.goto(url);
  await page.waitForFunction(() => navigator.serviceWorker.controller && window.editor?.documents);
  const first = await page.evaluate(async () => {
    const registration = await navigator.serviceWorker.ready;
    const [name] = await caches.keys();
    return { scope: registration.scope, name };
  });
  assert.equal(first.scope, url);
  assert.match(first.name, /^reshiki-demo:/);
  if (update) {
    root = resolve(update);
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
    // The old tab is still controlled by the previous release.
    assert.ok(await page.evaluate(async (key) => caches.has(key), first.name));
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
    assert.equal(await page.evaluate((key) => caches.has(key), first.name), false);
  }
  offline = true;
  await context.setOffline(true);
  await page.goto(url + "?offline");
  await page.waitForFunction(() => typeof window.editor?.documents === "function");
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
  if (update) assert.notEqual(result.caches[0], first.name);
  assert.deepEqual(errors, []);
  console.log("Offline load, chemistry, PNG and install icons passed", result.caches[0]);
} finally {
  await browser.close();
}
