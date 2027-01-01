// Uses the built module and a real module Worker. Unlike the stand-in suite,
// this checks independent Wasm memory, rendering, font replay and coded errors.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import * as wasm from "../dist/wasm/reshiki_web.js";
import { createApi } from "../src/api.js";
import "./wasm.ts";

test.skipIf(typeof Worker !== "function")(
  "real worker matches direct figures with added fonts and after restart",
  async () => {
    const workers: Worker[] = [];
    let replies = 0;
    const offThread = createApi({
      load: async () => {},
      wasm,
      createWorker: () => {
        const worker = new Worker(new URL("../src/worker.js", import.meta.url), { type: "module" });
        worker.addEventListener("message", ({ data }) => {
          if (data?.type === "result") replies += 1;
        });
        workers.push(worker);
        return worker;
      },
    });
    const direct = createApi({
      load: async () => {},
      wasm,
      workerOptions: { available: () => false },
    });
    try {
      await offThread.addFont(
        readFileSync(
          new URL("../../../tests/fixtures/font-export-103/static-400.subset.ttf", import.meta.url),
        ),
      );
      const doc = JSON.parse(await direct.convert("NCO", "smiles", "rsk"));
      doc.annotations.push({
        id: 1000000,
        position: { x: 0, y: 100 },
        text: "HNO",
        format: { style: { family: "ReShiki Font Export Fixture" } },
      });
      const drawing = JSON.stringify(doc);
      // Multiple PDF Form resources have nondeterministic dictionary/object
      // ordering. Keep exact bytes on a single-form fixture, while all other
      // formats above/below exercise the added font and molecular artwork.
      const pdfDrawing = JSON.stringify({
        version: doc.version,
        atoms: [],
        bonds: [],
        graphics: [
          {
            id: 1,
            kind: "rectangle",
            origin: { x: 0, y: 0 },
            axis_x: { x: 84, y: 0 },
            axis_y: { x: 0, y: 42 },
          },
        ],
      });
      for (const svgText of ["outline", "live"]) {
        expect(await offThread.renderSvg(drawing, "rsk", { svgText })).toBe(
          await direct.renderSvg(drawing, "rsk", { svgText }),
        );
      }
      expect(await offThread.renderPng(drawing, "rsk", { maxWidth: 320, maxHeight: 240 })).toEqual(
        await direct.renderPng(drawing, "rsk", { maxWidth: 320, maxHeight: 240 }),
      );
      for (const format of ["svg", "png", "pdf", "cdxml", "cdx"]) {
        const fixture = format === "pdf" ? pdfDrawing : drawing;
        const expected = await direct.convert(fixture, "rsk", format);
        if (format === "pdf") {
          expect(new TextDecoder().decode(expected).match(/\/Subtype \/Form\b/g)).toHaveLength(1);
        }
        expect(await offThread.convert(fixture, "rsk", format)).toEqual(expected);
      }
      // Bun's .rejects assertion blocks real Worker message delivery. Await
      // normally before asserting so this exercises the actual coded reply.
      const failure = await offThread.renderSvg("CC", "bad").catch((error) => error);
      expect(failure).toMatchObject({
        message: "Unknown input format bad",
        code: "invalid_arguments",
      });
      expect(workers).toHaveLength(1);
      expect(await offThread.renderSvg(drawing, "rsk")).toBe(
        await direct.renderSvg(drawing, "rsk"),
      );
      expect(workers).toHaveLength(1);
      // An idle transport failure discards its font cursor and module instance.
      workers[0].dispatchEvent(new ErrorEvent("error", { message: "restart probe" }));
      expect(await offThread.renderSvg(drawing, "rsk")).toBe(
        await direct.renderSvg(drawing, "rsk"),
      );
      expect(workers).toHaveLength(2);
      // Startup fallback would otherwise hide a broken real worker in this test.
      expect(replies).toBe(10);
      for (const method of ["read", "smiles", "inchi"] as const) {
        expect(await offThread[method]("CO", "smiles")).toEqual(
          await direct[method]("CO", "smiles"),
        );
      }
      expect(await offThread.predictNmr("CO", "smiles", "13C")).toEqual(
        await direct.predictNmr("CO", "smiles", "13C"),
      );
      expect(await offThread.convert("CO", "smiles", "rsk")).toEqual(
        await direct.convert("CO", "smiles", "rsk"),
      );
      expect(replies).toBe(15);

      const xyz = "2\nhydrogen\nH 0 0 -0.37\nH 0 0 0.37\n";
      const calculation = readFileSync(
        new URL("../../../crates/io/tests/fixtures/orbital-scene/h2-gxtb.json", import.meta.url),
      );
      const remote = await offThread.openOrbitals(xyz, calculation);
      const local = await direct.openOrbitals(xyz, calculation);
      try {
        await Promise.all([remote.showOrbital("HOMO"), local.showOrbital("HOMO")]);
        const view = { size: 384, background: "#123456", idPrefix: "h2" };
        expect(await remote.render(view)).toBe(await local.render(view));
        const png = await remote.renderPng(view);
        expect(png).toEqual(await local.renderPng(view));
        const header = new DataView(png.buffer, png.byteOffset, png.byteLength);
        expect([header.getUint32(16), header.getUint32(20)]).toEqual([384, 384]);
      } finally {
        await Promise.all([remote.close(), local.close()]);
      }
      expect(replies).toBe(20);
    } finally {
      workers.forEach((worker) => worker.terminate());
    }
  },
  60_000,
);
