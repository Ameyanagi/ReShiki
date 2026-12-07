// Serve the viewer demo on this machine only: `bun packages/headless/examples/serve.ts`
// after scripts/build_wasm.sh, then open http://127.0.0.1:8081/. It serves
// the demo, the package's code and WebAssembly, and the scene fixtures it
// reads, nothing else. Set PORT to use another port.
import { realpathSync } from "node:fs";
import { realpath } from "node:fs/promises";
import { normalize, resolve, sep } from "node:path";

const root = realpathSync(resolve(import.meta.dir, "../../.."));
const port = Number(process.env.PORT ?? 8081);
const served = [
  "packages/headless/examples",
  "packages/headless/src",
  "packages/headless/dist/wasm",
  "crates/io/tests/fixtures/orbital-scene",
].map((folder) => resolve(root, folder) + sep);

Bun.serve({
  hostname: "127.0.0.1",
  port,
  async fetch(request) {
    const path = decodeURIComponent(new URL(request.url).pathname);
    if (path === "/") {
      return Response.redirect(
        new URL("/packages/headless/examples/viewer.html", request.url),
        302,
      );
    }
    // The real path, so a link inside a served folder cannot lead out of it.
    const file = await realpath(resolve(root, normalize(`.${path}`))).catch(() => "");
    return served.some((folder) => file.startsWith(folder))
      ? new Response(Bun.file(file))
      : new Response("Not found", { status: 404 });
  },
});
console.log(`<reshiki-viewer> demo: http://127.0.0.1:${port}/`);
