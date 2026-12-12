import { readFile, readdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
const output = fileURLToPath(new URL("../dist/", import.meta.url));
// docs.yml adds the browser editor demo to dist/ after this check.
const addedAfterBuild = new Set(["/demo/"]);
const files = new Set();
const ids = new Map();
const links = [];
async function visit(directory) {
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const file = path.join(directory, entry.name);
    if (entry.isDirectory()) {
      await visit(file);
      continue;
    }
    files.add(file);
    if (!entry.name.endsWith(".html")) continue;
    const html = await readFile(file, "utf8");
    ids.set(file, new Set(Array.from(html.matchAll(/\sid="([^"]+)"/g), (match) => match[1])));
    for (const [, href] of html.matchAll(/\s(?:href|src)="((?:\/(?!\/)|#)[^"]*)"/g)) {
      const [url, hash] = href.split("#");
      const route = url.split("?")[0];
      if (addedAfterBuild.has(route)) continue;
      let target = route ? path.join(output, decodeURIComponent(route)) : file;
      if (target.endsWith(path.sep)) target += "index.html";
      links.push({ file, target, hash, href });
    }
  }
}
await visit(output);
let sections = 0;
for (const { file, target, hash, href } of links) {
  if (!files.has(target)) throw new Error(`Broken link in ${file}: ${href}`);
  if (hash && ids.has(target)) {
    if (!ids.get(target).has(decodeURIComponent(hash))) {
      throw new Error(`Missing section in ${file}: ${href}`);
    }
    sections++;
  }
}
console.log(
  `Verified ${links.length} local documentation links and assets, including ${sections} section links.`,
);
