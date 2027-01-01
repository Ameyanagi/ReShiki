// Keep the source offer and license texts together so a site can link one asset.
// The npm job replaces the local notice with the exact published source archive.
import assert from "node:assert/strict";
import { access, readFile, writeFile } from "node:fs/promises";

const version = process.argv[2];
const local = version === "--local";
if (!local) assert.match(version, /^\d+\.\d+\.\d+-[\w.-]+\.web\.[1-9]\d*$/);
const root = new URL("../packages/xtb/", import.meta.url);
const pkg = JSON.parse(await readFile(new URL("package.json", root), "utf8"));
assert.equal(pkg.name, "@ameyanagi/reshiki-xtb");
for (const file of pkg.files) {
  if (file !== "dist/NOTICE.txt") await access(new URL(file, root));
}
const folder = new URL("dist/licenses/", root);
const notices = await readFile(new URL("THIRD-PARTY-NOTICES.txt", folder), "utf8");
for (const name of ["COPYING", "COPYING.LESSER", "CHANGES-reshiki.md", "SOURCE", "NOTICE"]) {
  assert.ok(notices.includes("licenses/axtb/" + name));
}
const source = local
  ? "Local build. See docs/xtb-licensing.md in the source checkout."
  : "Complete source and rebuild instructions (BUILD-WITH-XTB.md)\n" +
    "https://github.com/Ameyanagi/ReShiki/releases/download/web-demo/reshiki-" +
    version +
    "-source.tar.gz";
const texts = [
  "The ReShiki WebAssembly worker includes axtb (LGPL-3.0-or-later).",
  source,
  'To use a rebuilt worker, call createXtb({ workerUrl: "/replacement/worker.js" }).',
];
for (const file of ["LICENSE", "LICENSE-MIT", "LICENSE-APACHE", "NOTICE"]) {
  texts.push(await readFile(new URL(file, folder), "utf8"));
}
texts.push(notices);
await writeFile(new URL("dist/NOTICE.txt", root), texts.join("\n\n"));
