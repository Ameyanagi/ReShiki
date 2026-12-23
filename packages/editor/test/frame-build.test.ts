// scripts/build-frame.mjs on a copy of src/ with stand-ins for the
// wasm-bindgen modules: standalone outputs whose modules come from the
// runtime script's URLs, with the bundled render worker enabled.
import { afterAll, expect, test } from "bun:test";
import { cp, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const root = await mkdtemp(join(tmpdir(), "reshiki-frame-test-"));
afterAll(() => rm(root, { recursive: true, force: true }));

// As wasm-bindgen's --target web output: a default init that falls back to a
// sibling .wasm, and an inline-JS snippet imported relatively.
const bindgen = (name: string, exports: string) => `
import { note } from "./snippets/inline0.js";
export default async function init(input) {
  const url = input?.module_or_path ?? new URL("${name}_bg.wasm", import.meta.url);
  note("${name}", String(url));
}
${exports}
`;
const registrars = ["onChange", "onDirtyChange", "onTitleChange", "onTabChange", "onCrash"];

test("the frame and its worker bundle into standalone modules", async () => {
  await cp(join(import.meta.dir, "../src"), join(root, "src"), { recursive: true });
  await writeFile(
    join(root, "src/frame.html"),
    `<div id="editor"></div><script type="module">
      import { mount } from "./editor.js";
      globalThis.mounted = mount(document.getElementById("editor"), { cjkFont: false });
    </script>`,
  );
  for (const [dir, name, exports] of [
    [
      "editor",
      "reshiki",
      `export function setWorker(factory, render) { globalThis.configured = { factory, render }; }
export const addFont = () => {};
export const isDirty = () => false;
export const mount = async () => {};
export const destroy = () => {};
${registrars.map((name) => `export const ${name} = () => {};`).join("\n")}`,
    ],
    [
      "worker",
      "reshiki_web_worker",
      // Each job answers with the module URL the worker loaded.
      "export const run = async () => new TextEncoder().encode(globalThis.loaded.reshiki_web_worker);",
    ],
  ]) {
    await mkdir(join(root, "dist", dir, "snippets"), { recursive: true });
    await writeFile(join(root, "dist", dir, `${name}.js`), bindgen(name, exports));
    await writeFile(
      join(root, "dist", dir, "snippets/inline0.js"),
      "export const note = (name, url) => { (globalThis.loaded ??= {})[name] = url; };",
    );
  }
  const built = Bun.spawnSync(["bun", join(import.meta.dir, "../scripts/build-frame.mjs"), root]);
  expect(built.stderr.toString()).toBe("");
  expect(built.exitCode).toBe(0);
  for (const file of ["frame.js", "frame-worker.js"]) {
    const code = await readFile(join(root, "dist", file), "utf8");
    expect(code).not.toMatch(/\bimport\s*\(|\bimport\s*["'`]|\bfrom\s*["'`]/);
    expect(code).not.toContain('worker.js"');
    // A query on the worker would break a data: URL and confuse dev servers.
    expect(code).not.toContain("searchParams");
  }

  const scope = globalThis as Record<string, unknown>;
  const runtime: Record<string, string> = {
    "data-editor-wasm": "https://cdn.test/pkg/dist/editor/reshiki_bg.wasm",
    "data-worker": "data:text/javascript;base64,AAAA",
    "data-worker-wasm": "https://cdn.test/pkg/dist/worker/reshiki_web_worker_bg.wasm",
  };
  // Workers on another origin than the page's throw, as browsers' do.
  let refuse = (url: string) => url.startsWith("https://cdn.test/");
  const started: FakeWorker[] = [];
  class FakeWorker extends EventTarget {
    posted: unknown[] = [];
    url: string;
    constructor(
      url: URL | string,
      readonly options: { type: string },
    ) {
      super();
      this.url = String(url);
      if (refuse(this.url)) throw new DOMException("cross-origin", "SecurityError");
      started.push(this);
    }
    postMessage(message: unknown) {
      this.posted.push(message);
    }
  }
  const blobs: string[] = [];
  const sources: Promise<string>[] = [];
  const revoked: string[] = [];
  const saved = {
    document: scope.document,
    Worker: scope.Worker,
    createObjectURL: URL.createObjectURL,
    revokeObjectURL: URL.revokeObjectURL,
  };
  Object.assign(scope, {
    document: {
      baseURI: "https://host.test/page",
      getElementById: (id: string) =>
        id === "reshiki-runtime"
          ? { getAttribute: (name: string) => runtime[name] ?? null }
          : { replaceChildren() {} },
    },
    Worker: FakeWorker,
  });
  URL.createObjectURL = (blob: Blob) => {
    const url = `blob:host.test/${blobs.length}`;
    blobs.push(url);
    sources.push(blob.text());
    return url;
  };
  URL.revokeObjectURL = (url: string) => revoked.push(url);
  try {
    await import(pathToFileURL(join(root, "dist/frame.js")).href);
    await scope.mounted;
    expect((scope.loaded as Record<string, string>).reshiki).toBe(runtime["data-editor-wasm"]);
    const { factory, render } = scope.configured as { factory: () => unknown; render: boolean };
    expect(render).toBeTrue();
    const bootstrap = { reshikiWorkerWasm: runtime["data-worker-wasm"] };

    // An inlined worker keeps its data: URL untouched.
    factory();
    expect(started.map(({ url, options, posted }) => ({ url, options, posted }))).toEqual([
      { url: runtime["data-worker"], options: { type: "module" }, posted: [bootstrap] },
    ]);

    // One on a CDN starts from a blob module, revoked once it answers.
    runtime["data-worker"] = "https://cdn.test/pkg/dist/frame-worker.js";
    const viaBlob = factory() as FakeWorker;
    expect(viaBlob.url).toBe("blob:host.test/0");
    expect(viaBlob.posted).toEqual([bootstrap]);
    expect(await sources[0]).toBe(`import ${JSON.stringify(runtime["data-worker"])};`);
    expect(revoked).toEqual([]);
    viaBlob.dispatchEvent(new Event("message"));
    viaBlob.dispatchEvent(new Event("error"));
    expect(revoked).toEqual(["blob:host.test/0"]);
    // ...or on failure, and when the blob worker cannot start at all.
    const failed = factory() as FakeWorker;
    failed.dispatchEvent(new Event("error"));
    refuse = () => true;
    expect(() => factory()).toThrow("cross-origin");
    expect(revoked).toEqual(["blob:host.test/0", "blob:host.test/1", "blob:host.test/2"]);

    // A real worker, with its own global scope, loads its module from the
    // bootstrap message, and only then answers jobs.
    const worker = new saved.Worker(pathToFileURL(join(root, "dist/frame-worker.js")).href, {
      type: "module",
    }) as Worker;
    try {
      const replies: unknown[] = [];
      let replied = () => {};
      worker.onmessage = ({ data }) => {
        replies.push(data);
        replied();
      };
      const next = () => new Promise<void>((resolve) => (replied = resolve));
      const errors: string[] = [];
      worker.onerror = (event) => errors.push(event.message);
      // A job before the bootstrap is ignored.
      worker.postMessage([0, new Uint8Array()]);
      let ready = next();
      worker.postMessage(bootstrap);
      await ready;
      ready = next();
      worker.postMessage([0, new Uint8Array()]);
      await ready;
      expect(replies).toEqual([null, new TextEncoder().encode(runtime["data-worker-wasm"])]);
      expect(errors).toEqual([]);
    } finally {
      worker.terminate();
    }
  } finally {
    Object.assign(scope, saved);
    Object.assign(URL, {
      createObjectURL: saved.createObjectURL,
      revokeObjectURL: saved.revokeObjectURL,
    });
    for (const name of ["loaded", "configured", "mounted"]) delete scope[name];
  }
});
