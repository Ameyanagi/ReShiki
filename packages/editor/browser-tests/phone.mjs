// Run with a packaged, unpacked demo:
// node packages/editor/browser-tests/phone.mjs path/to/demo
// Verifies phone opt-in gating (portrait & coarse landscape), desktop/tablet
// auto-start, unclipped controls, phone Examples flow, and real coarse-touch
// Bond/two-finger/rotation/Undo canvas interactions at 360, 390 and 430 px,
// all without downloading the worker's WebAssembly.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { extname, resolve, sep } from "node:path";

const { chromium } = await import(process.env.RESHIKI_PLAYWRIGHT_MODULE ?? "playwright");
const [demoDir] = process.argv.slice(2);
assert(demoDir, "Pass the path to the unpacked demo directory");
const root = resolve(demoDir);
const url = "https://packaged.reshiki.test/demo/";
const DRAWING_READY = "2D ready offline. Tools download as needed.";
const types = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
  ".webmanifest": "application/manifest+json",
  ".png": "image/png",
  ".rsk": "application/octet-stream",
};

const isHeavyAsset = (requestUrl) =>
  requestUrl.startsWith(url) &&
  /^\/demo\/(src\/|dist\/|samples\/|demo-sw\.js)/.test(new URL(requestUrl).pathname);

const isWorkerWasm = (requestUrl) => /\/demo\/dist\/worker\/.+\.wasm$/.test(requestUrl);

async function openContext(browser, options) {
  const requests = [];
  const context = await browser.newContext(options);
  await context.route(/^https?:/, async (route) => {
    const requestUrl = route.request().url();
    requests.push(requestUrl);
    if (!requestUrl.startsWith(url)) return route.abort();
    const pathname = new URL(requestUrl).pathname;
    const filePath = resolve(root, pathname.slice("/demo/".length) || "index.html");
    if (!filePath.startsWith(root + sep)) return route.abort();
    return route.fulfill({ body: await readFile(filePath), contentType: types[extname(filePath)] });
  });
  const page = await context.newPage();
  page.setDefaultTimeout(60_000);
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  return { context, page, requests, errors };
}

async function assertUnclipped(page, selector) {
  const issues = await page.evaluate((sel) => {
    const el = document.querySelector(sel);
    if (!el) return [`Missing ${sel}`];
    const problems = [];
    for (const node of el.querySelectorAll("button, select, a")) {
      const style = getComputedStyle(node);
      if (style.display === "none" || style.visibility === "hidden") continue;
      const r = node.getBoundingClientRect();
      if (r.width === 0 && r.height === 0) continue;
      if (
        r.left < -0.5 ||
        r.top < -0.5 ||
        r.right > innerWidth + 0.5 ||
        r.bottom > innerHeight + 0.5
      ) {
        problems.push(`${node.id || node.tagName} clipped in ${innerWidth}x${innerHeight}`);
      }
    }
    return problems;
  }, selector);
  assert.deepEqual(issues, [], issues.join("; "));
}

const counts = (page) =>
  page.evaluate(async () => {
    const doc = JSON.parse(await window.editor.save("rsk"));
    return { atoms: doc.atoms.length, bonds: doc.bonds.length };
  });

// Canvas coordinates matching src/app/phone.rs (48 px header, 48+52 px bottom
// controls in portrait, 52 px bottom bar in landscape).
async function phonePoints(page) {
  return page.evaluate(() => {
    const canvas = document.querySelector("#editor canvas");
    const r = canvas.getBoundingClientRect();
    const portrait = r.width < 600;
    const bottom = portrait ? 100 : 52;
    return {
      touchAction: getComputedStyle(canvas).touchAction,
      height: r.height,
      bond: { x: portrait ? r.left + r.width * 0.3 : r.left + 72, y: r.bottom - 26 },
      undo: { x: r.right - 72, y: r.top + 24 },
      paper: { x: r.left + r.width / 2, y: r.top + 48 + (r.height - 48 - bottom) / 2 },
    };
  });
}

const nextFrames = (page) =>
  page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

async function twoFingerPinch(context, page, center) {
  const cdp = await context.newCDPSession(page);
  try {
    const send = (type, touchPoints) => cdp.send("Input.dispatchTouchEvent", { type, touchPoints });
    const a = { id: 0, x: Math.round(center.x - 40), y: Math.round(center.y) };
    const b = { id: 1, x: Math.round(center.x + 40), y: Math.round(center.y) };
    await send("touchStart", [a, b]);
    await send("touchMove", [
      { id: 0, x: a.x - 15, y: a.y - 6 },
      { id: 1, x: b.x + 15, y: b.y + 6 },
    ]);
    await send("touchMove", [
      { id: 0, x: a.x - 30, y: a.y - 12 },
      { id: 1, x: b.x + 30, y: b.y + 12 },
    ]);
    await send("touchEnd", []);
  } finally {
    await cdp.detach();
  }
}

const browser = await chromium.launch({
  channel: "chromium",
  args: ["--enable-unsafe-swiftshader"],
});

try {
  // 1. Coarse landscape phone (screen 844x390): opt-in gate prevents preloads before tap.
  {
    const { context, page, requests, errors } = await openContext(browser, {
      viewport: { width: 844, height: 390 },
      screen: { width: 844, height: 390 },
      hasTouch: true,
      isMobile: true,
    });
    try {
      await page.goto(url);
      await page.locator("#demo-phone").waitFor({ state: "visible" });
      await page.waitForTimeout(250);
      assert.deepEqual(requests.filter(isHeavyAsset), []);
      assert.equal(await page.evaluate(() => typeof window.editor?.documents), "undefined");
      await assertUnclipped(page, "#demo-loading");
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  }

  // 2. Desktop and a 1024x768 tablet at 1024x540 keep normal auto-start and controls.
  for (const options of [
    { viewport: { width: 1280, height: 720 }, screen: { width: 1280, height: 720 } },
    {
      viewport: { width: 1024, height: 540 },
      screen: { width: 1024, height: 768 },
      hasTouch: true,
      isMobile: false,
    },
  ]) {
    const { context, page, errors } = await openContext(browser, options);
    try {
      await page.goto(url);
      await page.waitForFunction(() => typeof window.editor?.documents === "function");
      assert.equal(await page.locator("#demo-phone").count(), 0);
      assert.equal(await page.locator("#demo-menu-toggle").isVisible(), false);
      assert.equal(await page.locator("#demo-examples").isVisible(), true);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  }

  // 3. Coarse touch regression at 360, 390 and 430 px: opt-in, Bond tap adds a
  //    bond, two-finger gesture leaves it intact, rotation preserves drawing,
  //    Undo restores empty paper; plus update notice readability on 360 and
  //    phone Examples menu + dismiss on 390.
  for (const [width, height] of [
    [360, 740],
    [390, 844],
    [430, 932],
  ]) {
    const { context, page, requests, errors } = await openContext(browser, {
      viewport: { width, height },
      screen: { width, height },
      hasTouch: true,
      isMobile: true,
    });
    try {
      await page.goto(url);
      await page.locator("#demo-phone").waitFor({ state: "visible" });
      await page.waitForTimeout(200);
      assert.deepEqual(requests.filter(isHeavyAsset), []);
      assert.equal(await page.evaluate(() => typeof window.editor?.documents), "undefined");
      await assertUnclipped(page, "#demo-loading");

      await page.locator("#demo-start").tap();
      await page.waitForFunction(() => typeof window.editor?.documents === "function");
      await page.locator("#demo-menu-toggle").waitFor({ state: "visible" });
      assert.equal(await page.locator("#demo-preview").isVisible(), false);
      await assertUnclipped(page, "#demo-notice");
      if (width === 360) {
        const readable = await page.evaluate(() => {
          const el = document.getElementById("demo-offline");
          const prev = el.textContent;
          el.textContent = "Save your work and close all demo tabs to update offline examples.";
          const style = getComputedStyle(el);
          const ok =
            el.scrollWidth <= el.clientWidth + 1 &&
            style.textOverflow !== "ellipsis" &&
            style.whiteSpace !== "nowrap";
          el.textContent = prev;
          return ok;
        });
        assert.equal(readable, true, "Offline update notice must be readable at 360 px");
      }
      await nextFrames(page);

      const pts = await phonePoints(page);
      assert.equal(pts.touchAction, "none");
      assert.ok(
        pts.height >= height - 64,
        `canvas height ${pts.height} too small on ${width}x${height}`,
      );
      assert.deepEqual(await counts(page), { atoms: 0, bonds: 0 });

      await page.touchscreen.tap(pts.bond.x, pts.bond.y);
      await page.touchscreen.tap(pts.paper.x, pts.paper.y);
      await page.waitForFunction(async () => {
        const doc = JSON.parse(await window.editor.save("rsk"));
        return doc.atoms.length === 2 && doc.bonds.length === 1;
      });

      await twoFingerPinch(context, page, pts.paper);
      await page.waitForTimeout(100);
      assert.deepEqual(await counts(page), { atoms: 2, bonds: 1 });

      await page.evaluate(() => {
        window.__beforeRotate = {
          editor: window.editor,
          canvas: document.querySelector("#editor canvas"),
        };
      });
      await page.setViewportSize({ width: height, height: width });
      await page.waitForFunction(
        (expectedWidth) =>
          Math.abs(
            document.querySelector("#editor canvas").getBoundingClientRect().width - expectedWidth,
          ) < 2,
        height,
      );
      await nextFrames(page);
      assert.equal(
        await page.evaluate(
          () =>
            window.editor === window.__beforeRotate.editor &&
            document.querySelector("#editor canvas") === window.__beforeRotate.canvas,
        ),
        true,
      );
      assert.deepEqual(await counts(page), { atoms: 2, bonds: 1 });
      await assertUnclipped(page, "#demo-notice");

      const landscapePts = await phonePoints(page);
      await page.touchscreen.tap(landscapePts.undo.x, landscapePts.undo.y);
      await page.waitForFunction(async () => {
        const doc = JSON.parse(await window.editor.save("rsk"));
        return doc.atoms.length === 0 && doc.bonds.length === 0;
      });

      if (width === 390) {
        await page.setViewportSize({ width, height });
        const viewportState = await page.evaluate(() => {
          const vv = window.visualViewport;
          const notice = document.getElementById("demo-notice");
          const check = (vvHeight, scale) => {
            Object.defineProperty(vv, "height", { configurable: true, get: () => vvHeight });
            Object.defineProperty(vv, "scale", { configurable: true, get: () => scale });
            vv.dispatchEvent(new Event("resize"));
            return {
              keyboard: document.body.hasAttribute("data-keyboard-open"),
              vh: document.documentElement.style.getPropertyValue("--demo-vh"),
              noticeHidden: getComputedStyle(notice).display === "none",
            };
          };
          try {
            const zoomed = check(window.innerHeight / 2, 2);
            const keyboardHeight = Math.round(window.innerHeight * 0.55);
            const keyboard = check(keyboardHeight, 1);
            return { zoomed, keyboard, keyboardHeight };
          } finally {
            delete vv.height;
            delete vv.scale;
            vv.dispatchEvent(new Event("resize"));
          }
        });
        assert.deepEqual(viewportState.zoomed, { keyboard: false, vh: "", noticeHidden: false });
        assert.deepEqual(viewportState.keyboard, {
          keyboard: true,
          vh: `${viewportState.keyboardHeight}px`,
          noticeHidden: true,
        });
        assert.equal(await page.locator("#demo-notice").isVisible(), true);

        await page.getByRole("button", { name: /examples.*offline/i }).tap();
        await page.locator("#demo-open-example:enabled").waitFor({ timeout: 10_000 });
        await page.locator("#demo-offline-tools").waitFor({ state: "visible" });
        await assertUnclipped(page, "#demo-notice");
        const selectFont = await page.evaluate(() =>
          parseFloat(getComputedStyle(document.getElementById("demo-example")).fontSize),
        );
        assert.ok(selectFont >= 16, `Expected >=16px select font, got ${selectFont}`);
        await page.selectOption("#demo-example", "aspirin");
        await page.locator("#demo-open-example").tap();
        await page.waitForFunction(() => document.title.includes("aspirin.rsk"));
        assert.equal((await counts(page)).atoms, 13);
        assert.equal(await page.locator("#demo-preview").isVisible(), false);

        await page.locator("#demo-close").tap();
        assert.equal(await page.locator("#demo-notice").isVisible(), false);
        await page.waitForFunction((h) => {
          const canvas = document.querySelector("#editor canvas");
          return (
            canvas.getBoundingClientRect().height >= h - 2 &&
            canvas.height >= Math.round((h - 2) * devicePixelRatio)
          );
        }, height);
        await nextFrames(page);

        // Keep Chromium's temporary touch tint out of the camera comparison.
        await page.locator("#editor canvas").evaluate((canvas) => {
          canvas.style.webkitTapHighlightColor = "transparent";
        });
        await page.touchscreen.tap(width / 10, height - 26); // Select
        const paper = async () => {
          // Leave four pixels beside each toolbar for the focused button's outline.
          await nextFrames(page);
          return page.screenshot({ clip: { x: 0, y: 52, width, height: height - 156 } });
        };
        const fitted = await paper();
        await twoFingerPinch(context, page, (await phonePoints(page)).paper);
        assert.ok(!(await paper()).equals(fitted), "Pinching must zoom in");
        await page.touchscreen.tap(79, 146);
        await page.touchscreen.tap(82, 148);
        assert.ok((await paper()).equals(fitted), "Double-tapping blank paper must restore Fit");
        await page.touchscreen.tap(width - 48, height - 76); // Select → Properties
        await page.waitForFunction(() =>
          document
            .getElementById("reshiki-editor-status")
            ?.textContent.includes("Whole drawing · C₉H₈O₄ · 180.159 g/mol"),
        );
        await page.touchscreen.tap(width - 70, 70); // Close Properties
        assert.ok((await paper()).equals(fitted), "Properties must leave the drawing in place");
        assert.deepEqual(await counts(page), { atoms: 13, bonds: 13 });
        assert.equal(await page.evaluate(() => window.editor.isDirty()), false);
      }
      // Once the automatic offline copy is complete, neither it nor drawing and
      // Properties may have downloaded the large worker module.
      await page.waitForFunction(
        (text) => document.getElementById("demo-offline").textContent === text,
        DRAWING_READY,
      );
      assert.deepEqual(requests.filter(isWorkerWasm), []);
      if (width === 430) {
        // The menu also offers the remaining tools.
        await page.setViewportSize({ width, height });
        await page.getByRole("button", { name: /examples.*offline/i }).tap();
        await page.locator("#demo-offline-tools").tap();
        await page.waitForFunction(
          () => document.getElementById("demo-offline").textContent === "All tools ready offline",
        );
        assert.equal(requests.filter(isWorkerWasm).length, 1);
      }
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  }
  console.log("Phone opt-in, coarse touch (360/390/430), rotation, and Examples checks passed");
} finally {
  await browser.close();
}
