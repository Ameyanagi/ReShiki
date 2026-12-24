// Scenes through the built wasm (scripts/build_wasm.sh) on this thread. bun's
// Worker can drop a message after an error reply, so the worker transport is
// checked in a browser instead.
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import * as wasm from "../dist/wasm/reshiki_web.js";
import { createApi } from "../src/api.js";
import "./wasm.ts";

const { convert, openScene, openOrbitals, renderSvg } = createApi({
  load: async () => {},
  wasm,
  workerOptions: { available: () => false },
});

const fixture = (name: string) =>
  readFileSync(new URL(`../../../crates/io/tests/fixtures/orbital-scene/${name}`, import.meta.url));
// Each surface is a single-threaded mesh build of a few seconds.
const MESHES = 60_000;
const viewBox = (svg: string) => svg.match(/viewBox="([^"]+)"/)?.[1];
// The IDs an SVG defines, and those its references point at.
const ids = (svg: string) => ({
  defined: new Set([...svg.matchAll(/ id="([^"]+)"/g)].map((m) => m[1])),
  used: new Set([...svg.matchAll(/url\(#([^)]+)\)|href="#([^"]+)"/g)].map((m) => m[1] ?? m[2])),
});
// Two pictures inlined in one page: each refers only to its own definitions.
const sharePage = (a: string, b: string) => {
  const [x, y] = [ids(a), ids(b)];
  expect(x.used.size).toBeGreaterThan(0);
  expect([...x.used].every((id) => x.defined.has(id))).toBeTrue();
  expect([...y.used].every((id) => y.defined.has(id))).toBeTrue();
  expect([...x.defined].some((id) => y.defined.has(id))).toBeFalse();
};

describe("orbital scenes", () => {
  test(
    "CLI orbital frames follow the chosen reference through a coefficient sign flip",
    async () => {
      const xyz = "2\nhydrogen\nH 0 0 -0.37\nH 0 0 0.37\n";
      const first = JSON.parse(fixture("h2-gxtb.json").toString());
      const second = structuredClone(first);
      second.coefficients_alpha.values = second.coefficients_alpha.values.map((x: number) => -x);
      const path = await openOrbitals(xyz + xyz, [first, second], { reference: 1 });
      try {
        expect(path.path).toMatchObject({ frames: 2, ts: 1, samples: 2 });
        await path.showOrbital("HOMO");
        const view = { size: 720, idPrefix: "hydrogen" };
        const svg = await path.render(view);
        expect(svg).toContain('width="720" height="720"');
        expect(await path.render({ ...view, frame: 0 })).toBe(svg);
        await expect(path.renderPng({ size: 4001 })).rejects.toMatchObject({
          code: "invalid_arguments",
        });
      } finally {
        await path.close();
      }
      await expect(openOrbitals(xyz, [first, second])).rejects.toMatchObject({
        code: "invalid_arguments",
      });
      await expect(openOrbitals(xyz, first, { reference: 1 })).rejects.toMatchObject({
        code: "invalid_arguments",
      });
    },
    MESHES,
  );

  test(
    "a light save lists its levels and draws its placed HOMO at any rotation",
    async () => {
      const scene = await openScene(fixture("butadiene.rsk"));
      expect([scene.result, scene.kind, scene.atoms]).toEqual([0, "single", 10]);
      expect(scene.orbitals.filter((o) => o.available).map((o) => o.orbital)).toEqual([
        "HOMO",
        "LUMO",
      ]);
      const molecule = await scene.render();
      await scene.showOrbital("HOMO");
      const still = await scene.render();
      const turning = await scene.render({ rotation: [0.9, 0.3, -0.2, 0.1], quality: "turning" });
      expect(still).not.toBe(molecule);
      expect(still).toContain("fill-rule");
      expect(viewBox(turning)).toBe(viewBox(still));
      expect(turning.length).toBeLessThan(still.length);
      const dark = await scene.render({ theme: "dark", background: "#102030" });
      expect(dark).toContain('fill="rgb(16,32,48)"');
      sharePage(still, turning);
      // Two identical copies on one page, which page CSS may style apart.
      sharePage(still, await scene.render());
      const fixed = await scene.render({ idPrefix: "homo" });
      expect(fixed).toBe(await scene.render({ idPrefix: "homo" }));
      expect(fixed).toContain(' id="homo-');
      // A surface look reaches the renderer; the default look is today's picture.
      expect(await scene.render({ idPrefix: "homo", surface: {} })).toBe(fixed);
      expect(await scene.render({ idPrefix: "homo", surface: null })).toBe(fixed);
      const see = await scene.render({ idPrefix: "homo", surface: { fill: "none", mesh: true } });
      expect(see).not.toBe(fixed);
      expect(viewBox(see)).toBe(viewBox(fixed));
      await expect(scene.render({ surface: { fill: "none" } })).rejects.toMatchObject({
        code: "invalid_arguments",
      });
      // JSON sends NaN as null, which is refused rather than read as 100%.
      await expect(scene.render({ surface: { opacity: NaN } })).rejects.toMatchObject({
        code: "invalid_arguments",
        message: expect.stringContaining("opacity must be a value"),
      });
      await scene.close();
      await expect(scene.render()).rejects.toMatchObject({ code: "invalid_arguments" });
    },
    MESHES,
  );

  test(
    "several orbitals with their own colours and a path's localized orbitals",
    async () => {
      const scene = await openScene(fixture("butadiene.rsk"));
      await scene.showOrbitals([
        "HOMO",
        { orbital: "LUMO", iso: 0.03, colors: ["#20c020", "#c020c0"] },
      ]);
      expect(await scene.render()).toMatch(/fill="rgb\(\d+,(1\d\d|2\d\d),\d+\)"/);
      const path = await openScene(fixture("diels-alder-ts.rsk"));
      expect(path.kind).toBe("path");
      const pi = path.orbitals.find((o) => typeof o.orbital === "object" && o.orbital.ibo === 0);
      expect(pi?.available).toBeTrue();
      await path.showOrbital({ ibo: 0 });
      expect(await path.render()).toContain("fill-rule");
    },
    MESHES,
  );

  test(
    "a reaction path draws any frame and builds nearer samples in the background",
    async () => {
      const scene = await openScene(fixture("claisen-path.rsk"));
      expect([scene.kind, scene.atoms]).toEqual(["path", 14]);
      expect(scene.path).toEqual({ frames: 121, ts: 60, reactant: 0, product: 120, samples: 30 });
      const ts = await scene.render({ idPrefix: "f" });
      expect(await scene.render({ frame: "TS", idPrefix: "f" })).toBe(ts);
      expect(await scene.render({ frame: 60, idPrefix: "f" })).toBe(ts);
      expect(await scene.render({ frame: "R", idPrefix: "f" })).not.toBe(ts);
      // Shown after drawing the reactant: its sample builds with the
      // transition state's.
      await scene.showOrbital("HOMO");
      expect(await scene.render({ frame: "R", idPrefix: "f" })).toContain("fill-rule");
      // The middle frame shows a farther sample until its own is built.
      const built = new Promise((resolve) =>
        scene.addEventListener("built", resolve, { once: true }),
      );
      const early = await scene.render({ frame: 30, idPrefix: "f" });
      await built;
      expect(await scene.render({ frame: 30, idPrefix: "f" })).not.toBe(early);
      for (const frame of [121, -1, 1.5, "X"]) {
        await expect(scene.render({ frame } as never)).rejects.toMatchObject({
          code: "invalid_arguments",
        });
      }
      const single = await openScene(fixture("butadiene.rsk"));
      await expect(single.render({ frame: "TS" })).rejects.toMatchObject({
        code: "invalid_arguments",
      });
      await scene.close();
      await single.close();
    },
    MESHES,
  );

  test(
    "rejects bad requests with the package's error codes",
    async () => {
      const scene = await openScene(fixture("butadiene.rsk"));
      for (const shown of [{ orbital: "HOMO", iso: 0.3 }, "HOMO+1", { ibo: 0 }]) {
        await expect(scene.showOrbital(shown)).rejects.toMatchObject({ code: "invalid_arguments" });
      }
      await expect(scene.render({ background: "red" })).rejects.toMatchObject({
        code: "invalid_arguments",
      });
      await expect(scene.showOrbital("HOMO-1")).rejects.toMatchObject({ code: "failed" });
      await expect(openScene("CCO")).rejects.toMatchObject({ code: "failed" });
      // The result checked is the result opened, read once.
      let reads = 0;
      const once = {
        get result() {
          reads += 1;
          return reads === 1 ? 0 : 5;
        },
      };
      expect((await openScene(fixture("butadiene.rsk"), "rsk", once)).result).toBe(0);
      // A result index past u32 would wrap to another result.
      for (const result of [2 ** 32, -1, 0.5, Number.NaN]) {
        await expect(openScene(fixture("butadiene.rsk"), "rsk", { result })).rejects.toMatchObject({
          code: "invalid_arguments",
        });
      }
    },
    MESHES,
  );

  test(
    "a Molden file opens as the desktop reads it and draws its orbitals",
    async () => {
      const scene = await openScene(fixture("butadiene-gfn2.molden"), "molden");
      expect([scene.result, scene.kind, scene.atoms]).toEqual([0, "single", 10]);
      expect(scene.orbitals.find((o) => o.label === "HOMO")?.available).toBeTrue();
      await scene.showOrbital("HOMO");
      expect(await scene.render({ rotation: [0.9, 0.3, -0.2, 0.1] })).toContain("fill-rule");
      await scene.close();
      for (const format of ["xyz", null, 1]) {
        await expect(
          openScene(fixture("butadiene-gfn2.molden"), format as never),
        ).rejects.toMatchObject({ code: "invalid_arguments" });
      }
      await expect(openScene("CCO", "molden")).rejects.toMatchObject({ code: "failed" });
    },
    MESHES,
  );

  test(
    "g-xTB pure and Cartesian d shells give the same available orbitals",
    async () => {
      for (const mode of ["sph", "cart"]) {
        const text = readFileSync(
          new URL(`../../../tests/fixtures/qc/axtb/HCl-${mode}.molden`, import.meta.url),
        );
        const scene = await openScene(text, "molden");
        try {
          expect(scene.warnings).toEqual([]);
          expect(scene.orbitals).toHaveLength(10);
          expect(scene.orbitals.every((o) => o.available)).toBeTrue();
          await scene.showOrbital("HOMO");
          expect(await scene.render({ quality: "turning" })).toContain("fill-rule");
        } finally {
          await scene.close();
        }
      }
    },
    MESHES,
  );

  test(
    "a Molden file whose shapes the reader leaves out opens with its levels and says why",
    async () => {
      const orca = readFileSync(
        new URL("../../../tests/fixtures/qc/orca/orca611_water_tzvp.molden", import.meta.url),
        "utf8",
      ).replace("Molden file created by orca_2mkl", "Molden file from ORCA");
      const scene = await openScene(orca, "molden");
      const why = scene.warnings.find((w) => w.startsWith("Orbital shapes left out"));
      expect(why).toBeDefined();
      expect(scene.orbitals.find((o) => o.label === "HOMO")?.available).toBeFalse();
      await expect(scene.showOrbital("HOMO")).rejects.toMatchObject({
        code: "failed",
        message: why,
      });
    },
    MESHES,
  );

  test(
    "renderSvg draws for a dark page",
    async () => {
      const light = await renderSvg("CCO", "smiles");
      const dark = await renderSvg("CCO", "smiles", { theme: "dark" });
      expect(light).toContain('fill="#000000"');
      expect(dark).not.toBe(light);
      await expect(renderSvg("CCO", "smiles", { theme: "dim" as never })).rejects.toMatchObject({
        code: "invalid_arguments",
      });
      // A drawing saved dark keeps its theme unless the caller picks one.
      const saved = JSON.parse(await convert("CCO", "smiles", "rsk"));
      saved.canvas_theme = "dark";
      const darkSave = JSON.stringify(saved);
      expect(await renderSvg(darkSave, "rsk")).toBe(dark);
      expect(await renderSvg(darkSave, "rsk", { theme: "light" })).toBe(light);
      // Inlined figures with gradients do not share them.
      const models = fixture("butadiene.rsk");
      // Visible text keeps what it says.
      const noted = JSON.parse(new TextDecoder().decode(models));
      noted.annotations.push({ id: 1000000, position: { x: 0, y: 100 }, text: "see url(#sample)" });
      const text = await renderSvg(JSON.stringify(noted), "rsk", { svgText: "live" });
      expect(text).toContain("see url(#sample)");
      const live = await renderSvg(models, "rsk", { svgText: "live" });
      sharePage(live, await renderSvg(models, "rsk", { svgText: "live", theme: "dark" }));
      sharePage(live, await renderSvg(models, "rsk", { svgText: "live" }));
      expect(await renderSvg(models, "rsk", { idPrefix: "fig" })).toBe(
        await renderSvg(models, "rsk", { idPrefix: "fig" }),
      );
    },
    MESHES,
  );
});
