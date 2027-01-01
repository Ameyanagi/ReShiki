// Bundle the frame page's module and the worker into dist/frame.js and
// dist/frame-worker.js: standalone ES modules, so a bundler that copies them
// as assets never has to follow their imports. embed() names both files and
// the two WebAssembly modules with absolute URLs on the frame's
// <script id="reshiki-runtime"> element (data-editor-wasm, data-worker,
// data-worker-wasm). The worker's URL stays as given, so a bundler may inline
// it as data: or move it to a CDN; its module's URL arrives in a bootstrap
// message, posted before any job, and loads only when the editor first
// starts a worker.
//
// Usage: bun scripts/build-frame.mjs [package directory], after wasm-bindgen
// has written dist/editor and dist/worker.
import { mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

// Real paths, as the bundler reports importers by them.
const root = await realpath(resolve(process.argv[2] ?? join(import.meta.dir, "..")));
const src = join(root, "src");
const dist = join(root, "dist");
const temp = await realpath(await mkdtemp(join(tmpdir(), "reshiki-frame-")));

// Replace `search` in `text` exactly once, so a changed source fails the
// build instead of shipping a sibling path.
const once = (text, search, replacement, file) => {
  const parts = text.split(search);
  if (parts.length !== 2) throw new Error(`${file}: expected one ${search}`);
  return parts.join(replacement);
};

const runtime = join(temp, "runtime.js");
const editorGlue = join(temp, "editor-glue.js");
const workerEntry = join(temp, "worker-entry.js");
const entry = join(temp, "frame-entry.js");

try {
  await writeFile(
    runtime,
    `const url = (name) => {
  const value = document.getElementById("reshiki-runtime")?.getAttribute("data-" + name);
  if (!value) throw new Error("The ReShiki frame has no data-" + name + " URL");
  return new URL(value, document.baseURI);
};
export const editorWasm = () => url("editor-wasm");
const options = { type: "module" };
const start = (script) => {
  try {
    return [new Worker(script, options)];
  } catch {
    // A worker script on another origin starts from a same-origin module.
    const blob = URL.createObjectURL(
      new Blob([\`import \${JSON.stringify(script.href)};\`], { type: "text/javascript" }),
    );
    try {
      return [new Worker(blob, options), blob];
    } catch (error) {
      URL.revokeObjectURL(blob);
      throw error;
    }
  }
};
export const worker = () => {
  const wasm = url("worker-wasm").href;
  const [started, blob] = start(url("worker"));
  if (blob) {
    // The worker's first message or error means the module was fetched.
    const revoke = () => {
      URL.revokeObjectURL(blob);
      started.removeEventListener("message", revoke);
      started.removeEventListener("error", revoke);
    };
    started.addEventListener("message", revoke);
    started.addEventListener("error", revoke);
  }
  started.postMessage({ reshikiWorkerWasm: wasm });
  return started;
};
`,
  );
  const bindgen = JSON.stringify(join(dist, "editor/reshiki.js"));
  await writeFile(
    editorGlue,
    `import { editorWasm } from ${JSON.stringify(runtime)};
import init from ${bindgen};
export * from ${bindgen};
export default async (input) => init(input ?? { module_or_path: editorWasm() });
`,
  );
  // As src/worker.js, but the job handler starts only once the frame's
  // bootstrap message has named the worker's module, so no job, and no
  // earlier message handler, ever sees that message.
  await writeFile(
    workerEntry,
    `import load, { run } from ${JSON.stringify(join(dist, "worker/reshiki_web_worker.js"))};
import { serveWorker } from ${JSON.stringify(join(src, "worker-handler.js"))};
const bootstrap = ({ data }) => {
  const url = data?.reshikiWorkerWasm;
  if (typeof url !== "string") return;
  self.removeEventListener("message", bootstrap);
  serveWorker(self, { load: () => load({ module_or_path: url }), run });
};
self.addEventListener("message", bootstrap);
`,
  );
  const html = await readFile(join(src, "frame.html"), "utf8");
  const scripts = [...html.matchAll(/<script type="module">([\s\S]*?)<\/script>/g)];
  if (scripts.length !== 1) throw new Error("frame.html: expected one inline module script");
  await writeFile(entry, scripts[0][1]);

  const editorPath = join(src, "editor.js");
  const plugin = {
    name: "reshiki-frame",
    setup(build) {
      build.onResolve({ filter: /^\.\.?\// }, ({ path, importer }) => {
        // The page's own imports are relative to src/.
        if (importer === entry) return { path: join(src, path) };
        if (importer.startsWith(src) && path === "../dist/editor/reshiki.js") {
          return { path: editorGlue };
        }
        return undefined;
      });
      build.onLoad({ filter: /[\\/]editor\.js$/ }, async ({ path }) => {
        if (path !== editorPath) return undefined;
        const code = once(
          await readFile(path, "utf8"),
          'new Worker(new URL("./worker.js", import.meta.url), { type: "module" })',
          "__frameWorker()",
          path,
        );
        return {
          contents: `import { worker as __frameWorker } from ${JSON.stringify(runtime)};\n${code}`,
          loader: "js",
        };
      });
    },
  };

  for (const [input, output] of [
    [entry, "frame.js"],
    [workerEntry, "frame-worker.js"],
  ]) {
    const result = await Bun.build({
      entrypoints: [input],
      target: "browser",
      format: "esm",
      splitting: false,
      minify: true,
      plugins: [plugin],
      throw: false,
    });
    if (!result.success) throw new AggregateError(result.logs, `Could not bundle ${output}`);
    if (result.outputs.length !== 1) {
      throw new Error(`${output}: expected one file, got ${result.outputs.length}`);
    }
    const code = await result.outputs[0].text();
    // A module import left in the file would need a sibling that may not be
    // there once a bundler moves it.
    const leftover = code.match(/\bimport\s*\(|\bimport\s*["'`]|\bfrom\s*["'`]/);
    if (leftover) throw new Error(`${output} still imports: ${leftover[0]}`);
    await writeFile(join(dist, output), code);
    console.log(`${output}: ${code.length} bytes`);
  }
} finally {
  await rm(temp, { recursive: true, force: true });
}
