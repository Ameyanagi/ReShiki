// After RESHIKI_BROWSER_XTB=true scripts/build_wasm.sh, run with Node:
// node packages/xtb/browser-tests/xtb.mjs [chromium|firefox|webkit]...
// Like viewer.mjs, this serves only local files through Playwright's routing.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";

const playwright = await import(process.env.RESHIKI_PLAYWRIGHT_MODULE ?? "playwright");
const root = resolve(import.meta.dirname, "../../..");
const dist = resolve(root, "packages/xtb/dist");
const fixtures = resolve(root, "tests/fixtures/xtb");
const reference = JSON.parse(await readFile(resolve(fixtures, "reference.json"))).axtb;
const molecules = {};
for (const name of ["water", "caffeine"]) {
  const xyz = await readFile(resolve(fixtures, name + ".xyz"), "utf8");
  const atoms = xyz
    .trim()
    .split("\n")
    .slice(2)
    .map((line) => line.trim().split(/\s+/));
  molecules[name] = {
    numbers: atoms.map(([symbol]) => ({ H: 1, C: 6, N: 7, O: 8 })[symbol]),
    positions: atoms.map((row) => row.slice(1).map(Number)),
  };
}
const origin = "https://calculation.test";
async function exercise(browser) {
  const files = new Set();
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.context().route("**/*", (route) => {
    const url = new URL(route.request().url());
    if (url.origin !== origin) return route.abort();
    if (url.pathname === "/")
      return route.fulfill({ contentType: "text/html", body: "<!doctype html>" });
    const file = url.pathname.slice(1);
    if (file === "NOTICE.txt")
      return route.fulfill({ path: resolve(dist, file), contentType: "text/plain" });
    if (!/^[\w.]+\.(js|wasm)$/.test(file)) return route.abort();
    files.add(url.href);
    return route.fulfill({
      path: resolve(dist, file),
      contentType: file.endsWith(".js") ? "text/javascript" : "application/wasm",
    });
  });
  await page.goto(origin);
  const { assets, notice } = await page.evaluate(async () => {
    const { createXtb, xtbAssets, xtbNoticesUrl } = await import("/index.js");
    window.xtb = createXtb();
    return { assets: xtbAssets(), notice: await (await fetch(xtbNoticesUrl)).text() };
  });
  assert.match(notice, /axtb \(LGPL-3\.0-or-later\)/);
  assert.match(notice, /licenses\/axtb\/COPYING.LESSER/);
  assert.deepEqual([...files], [origin + "/index.js"]);
  for (const [name, molecule] of Object.entries(molecules)) {
    // The reference is a single point. A Hessian uses a tighter SCF tolerance.
    const result = await page.evaluate((input) => window.xtb.calculate(input), molecule);
    const vibration = await page.evaluate(
      (input) => window.xtb.calculate(input, { hessian: "analytic" }),
      molecule,
    );
    assert.equal(vibration.hessianMethod, "analytic");
    assert.equal(vibration.hessian.length, (molecule.numbers.length * 3) ** 2);
    assert.equal(vibration.frequencies.length, molecule.numbers.length * 3 - 6);
    assert.ok(vibration.hessian.every(Number.isFinite));
    assert.ok(Math.abs(vibration.energy - result.energy) < 1e-8);
    assert.ok(Math.abs(result.energy - reference[name].energy) < 1e-8);
    assert.equal(result.gradient.length, molecule.numbers.length);
    for (const [i, xyz] of result.gradient.entries()) {
      for (const [j, value] of xyz.entries())
        assert.ok(Math.abs(value - reference[name].gradient[i][j]) < 1e-8);
    }
  }
  assert.deepEqual(files, new Set(assets));
  const observations = await page.evaluate(async ({ water, caffeine }) => {
    const xtb = window.xtb;
    const a = xtb.openSession();
    const b = xtb.openSession();
    async function send(session, request) {
      const bytes = new TextEncoder().encode(JSON.stringify(request));
      const frame = new Uint8Array(16 + bytes.length);
      frame.set(new TextEncoder().encode("RSHXTBWK"));
      const header = new DataView(frame.buffer);
      header.setUint16(8, 3, true);
      header.setUint32(12, bytes.length, true);
      frame.set(bytes, 16);
      const response = await session.exchange(frame);
      const { id, ok, error } = JSON.parse(new TextDecoder().decode(response.subarray(16)));
      if (id !== request.id || error) throw Error(JSON.stringify({ id, error }));
      return ok;
    }
    const open = {
      id: 1,
      op: "open",
      units: "angstrom",
      method: "gfn2",
      threads: 1,
      heap_bytes: 256 * 1024 * 1024,
    };
    const compute = { id: 2, op: "compute", units: "angstrom", gradient: true };
    await Promise.all([send(a, { ...open, ...water }), send(b, { ...open, ...caffeine })]);
    const first = await send(a, compute);
    const second = await send(b, compute);
    await send(a, { id: 3, op: "close" });
    const warm = await send(b, { ...compute, id: 3 });
    b.close();
    const controller = new AbortController();
    const pending = xtb.optimize(caffeine, { signal: controller.signal });
    controller.abort();
    const reason = await pending.catch((e) => e.name);
    const restarted = await xtb.optimize("CCO", { method: "gfnff" });
    const tooBig = await xtb
      .calculate(
        {
          numbers: Array(41).fill(6),
          positions: Array(41).fill([0, 0, 0]),
        },
        { frequencies: true },
      )
      .catch((e) => e.message);
    return {
      closed: a.closed && b.closed,
      first: first.energy,
      second: second.energy,
      warm: warm.scf.start,
      reason,
      atoms: restarted.numbers.length,
      energy: restarted.energy,
      tooBig,
    };
  }, molecules);
  assert.ok(observations.closed);
  assert.ok(Math.abs(observations.first - reference.water.energy) < 1e-8);
  assert.ok(Math.abs(observations.second - reference.caffeine.energy) < 1e-8);
  assert.equal(observations.warm, "previous");
  assert.equal(observations.reason, "AbortError");
  assert.equal(observations.atoms, 9);
  assert.ok(Number.isFinite(observations.energy));
  assert.match(observations.tooBig, /40/);
  assert.deepEqual(errors, []);
}
const names = process.argv.slice(2);
for (const name of names.length ? names : ["chromium", "firefox", "webkit"]) {
  const browser = await playwright[name].launch({ headless: true });
  try {
    await exercise(browser);
    console.log(name, browser.version(), "browser xTB passed");
  } finally {
    await browser.close();
  }
}
