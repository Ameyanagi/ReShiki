// Serve the viewer demo: `bun packages/headless/examples/serve.ts` after
// scripts/build_wasm.sh, then open http://localhost:8081/. The demo reads the
// scene fixtures from crates/io/tests, so this serves the whole checkout.
// Set PORT to use another port.
import { normalize, resolve, sep } from "node:path";

const root = resolve(import.meta.dir, "../../..");
const port = Number(process.env.PORT ?? 8081);

Bun.serve({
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
    if (!file.startsWith(root + sep)) return new Response("Not found", { status: 404 });
    const body = Bun.file(file);
    return (await body.exists()) ? new Response(body) : new Response("Not found", { status: 404 });
  },
});
console.log(`<reshiki-viewer> demo: http://localhost:${port}/`);
