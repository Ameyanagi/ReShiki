// Serve the viewer demo on this machine only: `bun packages/headless/examples/serve.ts`
// after scripts/build_wasm.sh, then open http://127.0.0.1:8081/. It serves
// the demo, the package's code and WebAssembly, and the scene fixtures it
// reads, nothing else. Set PORT to use another port.
import { normalize, resolve, sep } from "node:path";

const root = resolve(import.meta.dir, "../../..");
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
    const file = resolve(root, normalize(`.${path}`));
    const body = Bun.file(file);
    return served.some((folder) => file.startsWith(folder)) && (await body.exists())
      ? new Response(body)
      : new Response("Not found", { status: 404 });
  },
});
console.log(`<reshiki-viewer> demo: http://127.0.0.1:${port}/`);
