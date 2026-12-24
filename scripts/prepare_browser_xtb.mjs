// Run only in the npm publisher's disposable web-preview checkout. The normal
// manifest has no browser engine export and stays MIT OR Apache-2.0.
import assert from "node:assert/strict";
import { access, readFile, writeFile } from "node:fs/promises";

const version = process.argv[2];
assert.match(version, /^\d+\.\d+\.\d+-[\w.-]+\.web\.[1-9]\d*$/);
const root = new URL("../packages/headless/", import.meta.url);
const manifest = new URL("package.json", root);
const pkg = JSON.parse(await readFile(manifest, "utf8"));
assert.equal(pkg.name, "@ameyanagi/reshiki-headless");
const folder = new URL("dist/xtb/", root);
for (const name of [
  "index.js",
  "index.d.ts",
  "worker.js",
  "reshiki_xtb_web.js",
  "reshiki_xtb_web_bg.wasm",
]) {
  await access(new URL(name, folder));
}
const notices = await readFile(new URL("licenses/THIRD-PARTY-NOTICES.txt", folder), "utf8");
for (const name of ["COPYING", "COPYING.LESSER", "CHANGES-reshiki.md", "SOURCE", "NOTICE"]) {
  assert.ok(notices.includes("licenses/axtb/" + name));
}
const source =
  "https://github.com/Ameyanagi/ReShiki/releases/download/web-demo/reshiki-" +
  version +
  "-source.tar.gz";
await writeFile(
  new URL("SOURCE.txt", folder),
  "The optional WebAssembly worker includes axtb (LGPL-3.0-or-later).\n" +
    "Complete source, build instructions and replacement procedure for this preview\n" +
    source +
    "\nSee BUILD-WITH-XTB.md in that archive and the licenses folder here.\n",
);
pkg.exports["./xtb/browser"] = { types: "./dist/xtb/index.d.ts", default: "./dist/xtb/index.js" };
pkg.license = "(MIT OR Apache-2.0) AND LGPL-3.0-or-later";
await writeFile(manifest, JSON.stringify(pkg, null, 2) + "\n");
