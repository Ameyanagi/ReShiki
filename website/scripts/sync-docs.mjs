import { execFileSync } from "node:child_process";
import { cp, mkdir, readFile, readdir, rm, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { historicalTopics } from "./doc-topics.mjs";

const root = fileURLToPath(new URL("../../", import.meta.url));
const source = path.join(root, "docs");
const content = path.join(root, "website/src/content/docs");
const destination = path.join(content, "developer");
const publishedImages = path.join(root, "website/public/doc-images");
await mkdir(path.join(root, "website/public/examples"), { recursive: true });
await cp(
  path.join(root, "assets/examples/shortcut-examples.rsk"),
  path.join(root, "website/public/examples/shortcut-examples.rsk"),
);
await cp(
  path.join(root, "assets/examples/polymers"),
  path.join(root, "website/public/examples/polymers"),
  { recursive: true },
);
const crystalExamples = path.join(root, "scripts/crystal_search/examples");
const publishedCrystals = path.join(root, "website/public/examples/crystals");
await mkdir(publishedCrystals, { recursive: true });
for (const file of await readdir(crystalExamples)) {
  if (file.endsWith(".extxyz") || file === "au-pd-o-refined.json") {
    await cp(path.join(crystalExamples, file), path.join(publishedCrystals, file));
  }
}
const guides = {
  "first-molecule": ["bond-tools", "chain-tools", "tool-palettes"],
  templates: [
    "haworth-projections",
    "ring-presets",
    "template-library",
    "template-placement",
    "fragment-joining",
    "porphine-core",
  ],
  editing: [
    "selection-and-groups",
    "selection-transforms",
    "selection-cleanup",
    "reference-geometry",
    "rear-opacity",
    "mol-import-3d",
  ],
  labels: ["abbreviations", "atom-labels", "typography"],
  names: ["chemical-naming-rust"],
  nmr: ["nmr-prediction"],
  "generic-structures": ["generic-structures"],
  reactions: ["arrows", "reactions"],
  assistant: ["assistant"],
  figures: [
    "drawing-styles",
    "graphics",
    "jacs-style",
    "pictures",
    "publication-pages",
    "scientific-symbols",
  ],
  sharing: ["clipboard", "clipboard-compatibility"],
};
// Pages published whole as a guide page instead of a developer page.
const guideCopies = { "contextual-shortcuts": "shortcuts", "assistant-setup": "assistant-setup" };
const guideForTopic = new Map(
  Object.entries(guides).flatMap(([guide, topics]) => topics.map((topic) => [topic, guide])),
);
const historicalTopicSet = new Set(historicalTopics);
// These directories contain generated pages only. Retire the old copies so
// their routes can be served by the redirects in astro.config.mjs.
await rm(path.join(content, "reference"), { recursive: true, force: true });
await rm(destination, { recursive: true, force: true });
await mkdir(destination, { recursive: true });
// Relative links in a page from `directory` become site routes, or GitHub links
// for files the site does not publish.
function rewriteLinks(body, directory) {
  return body.replace(/\]\(([^\s)]+)([^)]*)\)/g, (match, href, suffix) => {
    if (/^(?:[a-z]+:|#|\/)/i.test(href)) return match;
    const [file, anchor] = href.split("#");
    const resolved = path.resolve(directory, file);
    const fragment = anchor ? `#${anchor}` : "";
    if (path.dirname(resolved) === source && file.endsWith(".md")) {
      const topic = path.basename(file, ".md");
      const route = guideCopies[topic] ? `guide/${guideCopies[topic]}` : `developer/${topic}`;
      // Starlight collapses repeated hyphens in headings such as "reshiki --cli".
      const section = fragment.replace(/-{2,}/g, "-");
      return `](/${route}/${section}${suffix})`;
    }
    const relative = path.relative(root, resolved).split(path.sep).join("/");
    if (relative.startsWith("assets/examples/polymers/")) {
      return `](${relative.slice("assets".length)}${suffix})`;
    }
    if (
      relative.startsWith("scripts/crystal_search/examples/") &&
      (relative.endsWith(".extxyz") || relative.endsWith("/au-pd-o-refined.json"))
    ) {
      return `](/examples/crystals/${path.basename(relative)}${suffix})`;
    }
    if (relative === "website/src/data/crystal-mlip-m4.json") {
      return `](/benchmarks/crystal-mlip-m4.json${suffix})`;
    }
    if (relative === "website/src/content/docs/guide/calculation-benchmarks.mdx") {
      return `](/guide/calculation-benchmarks/${fragment}${suffix})`;
    }
    if (relative === "assets/examples/shortcut-examples.rsk") {
      return `](/examples/shortcut-examples.rsk${suffix})`;
    }
    if (relative === "packages/editor/README.md") {
      return `](/developer/npm-package/${fragment}${suffix})`;
    }
    if (relative === "packages/headless/README.md") {
      return `](/developer/npm-headless/${fragment}${suffix})`;
    }
    if (relative.startsWith("docs/images/")) {
      return `](/doc-images/${relative.slice("docs/images/".length)}${fragment}${suffix})`;
    }
    return `](https://github.com/Ameyanagi/ReShiki/blob/main/${relative}${fragment}${suffix})`;
  });
}

for (const name of (await readdir(source))
  .filter((name) => name.endsWith(".md") && name !== "README.md")
  .sort()) {
  // The unreleased page is its hand-kept head plus one fragment per change.
  let body =
    name === "changes-unreleased.md"
      ? execFileSync(
          process.platform === "win32" ? "python" : "python3",
          [path.join(root, "scripts/assemble_changelog.py")],
          { encoding: "utf8" },
        )
      : await readFile(path.join(source, name), "utf8");
  const title = /^# (.+)$/m.exec(body)?.[1];
  if (!title) throw new Error(`Missing page title in ${name}`);
  body = body.replace(/^# .+\r?\n/m, "");
  body = rewriteLinks(body, source);
  const topic = path.basename(name, ".md");
  // The source guides use relative paths so the same images open on GitHub.
  if (guideCopies[topic]) body = body.replaceAll('"../website/public/manual/', '"/manual/');
  if (topic === "contextual-shortcuts") {
    await writeFile(
      path.join(content, "guide/shortcuts.md"),
      `---\ntitle: Shortcuts and examples\ndescription: A complete keyboard reference and one editable ReShiki document of examples.\neditUrl: https://github.com/Ameyanagi/ReShiki/edit/main/docs/contextual-shortcuts.md\n---\n${body}`,
    );
  }
  if (topic === "assistant-setup") {
    const guideBody = body.replace(/\]\(([^\s)]+)([^)]*)\)/g, (_match, href, suffix) => {
      const localHref = href.replace(/^https:\/\/reshiki\.com\//, "/");
      const developerLink = /^\/developer\/([^/]+)\/(#.*)?$/.exec(localHref);
      const guide = developerLink && guideForTopic.get(developerLink[1]);
      return `](${guide ? `/guide/${guide}/${developerLink[2] ?? ""}` : localHref}${suffix})`;
    });
    await writeFile(
      path.join(content, "guide/assistant-setup.md"),
      `---\ntitle: Set up the assistant\ndescription: Connect ReShiki to Codex or an OpenAI-compatible server on this computer.\neditUrl: https://github.com/Ameyanagi/ReShiki/edit/main/docs/assistant-setup.md\n---\n${guideBody}`,
    );
  }
  if (guideCopies[topic]) continue;
  const pagination = topic === "development" ? "prev: false\n" : "";
  const guide = guideForTopic.get(topic);
  // Keep archived implementation checks from outranking the visual manual.
  const search = guide || historicalTopicSet.has(topic) ? "pagefind: false\n" : "";
  const note = guide
    ? `\nImplementation notes and historical checks. [Open the visual guide →](/guide/${guide}/).\n`
    : historicalTopicSet.has(topic)
      ? "\nEngineering notes and historical checks.\n"
      : "";
  await writeFile(
    path.join(destination, name),
    `---\ntitle: ${JSON.stringify(title)}\nslug: developer/${topic}\n${pagination}${search}editUrl: https://github.com/Ameyanagi/ReShiki/edit/main/docs/${name}\n---\n${note}${body}`,
  );
}

// The npm package READMEs, which also show on npmjs.com.
for (const [folder, topic, title] of [
  ["editor", "npm-package", "Browser editor package (npm)"],
  ["headless", "npm-headless", "Headless library package (npm)"],
]) {
  const readme = path.join(root, "packages", folder, "README.md");
  const body = (await readFile(readme, "utf8")).replace(/^# .+\r?\n/m, "");
  await writeFile(
    path.join(destination, `${topic}.md`),
    `---\ntitle: ${title}\nslug: developer/${topic}\neditUrl: https://github.com/Ameyanagi/ReShiki/edit/main/packages/${folder}/README.md\n---\n${rewriteLinks(body, path.dirname(readme))}`,
  );
}

async function filesUnder(directory) {
  const files = [];
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const file = path.join(directory, entry.name);
    if (entry.isDirectory()) files.push(...(await filesUnder(file)));
    else if (entry.isFile()) files.push(file);
  }
  return files;
}

const images = path.join(source, "images");
const sourceImages = new Set(await filesUnder(images));
const referencedImages = new Set();
for (const file of await filesUnder(path.join(root, "website/src"))) {
  if (!/\.(?:md|mdx|astro|ts|mjs)$/.test(file)) continue;
  const body = await readFile(file, "utf8");
  for (const match of body.matchAll(/\/doc-images\/([^"'`()\s?#<>]+)/g)) {
    // Only files listed under docs/images are copied, so a "../" reference cannot escape it.
    const image = path.resolve(images, decodeURIComponent(match[1]));
    if (sourceImages.has(image)) referencedImages.add(image);
  }
}
await rm(publishedImages, { recursive: true, force: true });
await mkdir(publishedImages, { recursive: true });
for (const image of [...referencedImages].sort()) {
  const target = path.join(publishedImages, path.relative(images, image));
  await mkdir(path.dirname(target), { recursive: true });
  await cp(image, target);
}
console.log(
  `Copied ${referencedImages.size} of ${sourceImages.size} docs/images files referenced by the site.`,
);
