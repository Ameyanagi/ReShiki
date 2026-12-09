import { expect, test } from "bun:test";
import * as wasm from "../dist/wasm/reshiki_web.js";
import { createApi } from "../src/api.js";
import { renderEsp, type EspMesh } from "../src/index.js";
import "./wasm.ts";

type Position = [number, number, number];
const ANGSTROM_PER_BOHR = 0.529177210903;

function cube(
  kind: string,
  value: (x: number, y: number, z: number) => number,
  { half = 3, step = 1, reverse = false, atomX = 0 } = {},
) {
  const points = (2 * half) / step + 1;
  const originX = reverse ? half : -half;
  const stepX = reverse ? -step : step;
  const lines = [
    kind,
    "Synthetic sphere fixture",
    `1 ${originX} ${-half} ${-half}`,
    `${points} ${stepX} 0 0`,
    `${points} 0 ${step} 0`,
    `${points} 0 0 ${step}`,
    `2 2 ${atomX} 0 0`,
  ];
  for (let i = 0; i < points; i++) {
    for (let j = 0; j < points; j++) {
      const row = Array.from({ length: points }, (_, k) =>
        value(originX + i * stepX, -half + j * step, -half + k * step),
      );
      lines.push(row.join(" "));
    }
  }
  return lines.join("\n") + "\n";
}

const sphere = (x: number, y: number, z: number) =>
  Math.max(0, 0.00713 - 0.001 * (x * x + y * y + z * z));
const density = cube("Electron density", sphere);
const potential = cube("Electrostatic potential", (x) => 0.005 * x);

test("ESP maps different extrema on the same fixed scale and clips only the SVG paint", async () => {
  const wide = cube("Electrostatic potential", (x) => 0.05 * x);
  const narrowResult = await renderEsp(density, potential, { mesh: true });
  const wideResult = await renderEsp(density, new TextEncoder().encode(wide), { mesh: true });
  expect(narrowResult.mesh?.rangeEhPerE).toBe(0.05);
  expect(wideResult.mesh?.rangeEhPerE).toBe(0.05);
  for (const result of [narrowResult, wideResult]) {
    expect(result.svg).toContain("−0.050");
    expect(result.svg).toContain("+0.050");
    expect(result.svg).toContain("0 a.u.");
  }
  const negative = 'fill="rgb(170,25,38)"';
  const positive = 'fill="rgb(29,72,170)"';
  expect(narrowResult.svg).not.toContain(negative);
  expect(narrowResult.svg).not.toContain(positive);
  expect(wideResult.svg).toContain(negative);
  expect(wideResult.svg).toContain(positive);
  const contours = wideResult.svg.match(
    /<g clip-path="url\(#[^"]*reshiki-surface-[^"]+\)">([^]*?)<\/g>/,
  )?.[1];
  expect(contours?.match(/<path /g)?.length).toBeGreaterThan(32);
  const mesh = wideResult.mesh!;
  expect(Math.min(...mesh.esp)).toBeLessThan(-0.05);
  expect(Math.max(...mesh.esp)).toBeGreaterThan(0.05);

  const overridden = await renderEsp(density, wide, { rangeEhPerE: 0.2, mesh: true });
  expect(overridden.svg).toContain("+0.200");
  expect(overridden.svg).not.toContain(negative);
  expect(overridden.svg).not.toContain(positive);
  expect(overridden.mesh).toEqual({ ...mesh, rangeEhPerE: 0.2 });
  const svgOnly = await renderEsp(density, wide);
  expect(svgOnly).toEqual({ svg: wideResult.svg });
});

test("the ESP rim follows the fitted surface boundary without retracing it", async () => {
  const { svg } = await renderEsp(density, potential);
  const contour = svg.match(
    /<clipPath id="[^"]*reshiki-surface-[^"]+" clipPathUnits="userSpaceOnUse"><path d="([^"]+)"/,
  )?.[1];
  expect(contour).toBeTruthy();
  expect(svg).toContain(`<path d="${contour}" fill="none" stroke-linejoin="round"`);
  // The sphere used to contain a line followed by its exact reverse.
  for (const [, first, second] of contour!.matchAll(/(?=l([^a-z]+)l([^a-z]+))/g)) {
    const [dx, dy] = first.trim().split(/\s+/).map(Number);
    const [backX, backY] = second.trim().split(/\s+/).map(Number);
    expect(Math.hypot(dx + backX, dy + backY)).toBeGreaterThan(0);
  }
});

function verifyMesh(mesh: EspMesh, field: (x: number, y: number, z: number) => number) {
  expect(mesh).toMatchObject({
    schemaVersion: 1,
    iso: 0.002,
    units: { iso: "bohr^-3", vertices: "angstrom", esp: "Eh/e" },
  });
  expect(Object.keys(mesh).sort()).toEqual([
    "esp",
    "faces",
    "iso",
    "rangeEhPerE",
    "schemaVersion",
    "units",
    "vertices",
  ]);
  expect(mesh.vertices.length).toBeGreaterThan(0);
  expect(mesh.esp).toHaveLength(mesh.vertices.length);
  mesh.vertices.forEach(([x, y, z], i) => {
    const expected = field(x / ANGSTROM_PER_BOHR, y / ANGSTROM_PER_BOHR, z / ANGSTROM_PER_BOHR);
    expect(mesh.esp[i]).toBeCloseTo(expected, 6);
  });

  expect(mesh.faces.length).toBeGreaterThan(0);
  for (const face of mesh.faces) {
    expect(new Set(face).size).toBe(3);
    for (const i of face) {
      expect(Number.isInteger(i) && i >= 0 && i < mesh.vertices.length).toBe(true);
    }
    const [a, b, c] = face.map((index) => mesh.vertices[index]);
    const [ux, uy, uz] = b.map((n, i) => n - a[i]);
    const [vx, vy, vz] = c.map((n, i) => n - a[i]);
    const normal: Position = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
    // The sphere is centred at zero, so its outward normal faces away from zero.
    expect(normal.reduce((dot, n, i) => dot + n * (a[i] + b[i] + c[i]), 0)).toBeGreaterThan(0);
  }
}

test("ESP interpolates the covering lattice and preserves outward faces for either handedness", async () => {
  const field = (x: number, y: number, z: number) => 0.012 + 0.005 * x - 0.007 * y + 0.003 * z;
  // This grid is coarser than the density and has different bounds.
  const esp = cube("Electrostatic potential", field, { half: 4, step: 2 });
  for (const reverse of [false, true]) {
    const input = cube("Electron density", sphere, { reverse });
    const result = await renderEsp(input, esp, { mesh: true });
    verifyMesh(result.mesh!, field);
  }
});

test("ESP uses the argument positions for cubes with unidentified fields and reports warnings", async () => {
  const unidentifiedDensity = cube("ORCA grid output", sphere);
  const unidentifiedPotential = new TextEncoder().encode(
    cube("ORCA grid output", (x) => 0.005 * x),
  );
  const options = { mesh: true };
  const expected = await renderEsp(density, potential, options);
  expect(await renderEsp(unidentifiedDensity, unidentifiedPotential, options)).toEqual({
    ...expected,
    warnings: [
      "No kind in the density.cube header. Using density from its argument position.",
      "No kind in the esp.cube header. Using ESP from its argument position.",
    ],
  });
});

test("ESP rejects cubes positively identified as the wrong field", async () => {
  await expect(renderEsp(potential, potential)).rejects.toMatchObject({
    code: "invalid_arguments",
    message: "Expected density in density.cube. Its header identifies ESP.",
  });
  await expect(renderEsp(density, density)).rejects.toMatchObject({
    code: "invalid_arguments",
    message: "Expected ESP in esp.cube. Its header identifies density.",
  });
});

test("ESP rejects mismatched atoms, uncovered lattices and invalid options", async () => {
  const failures = [
    [density, cube("ESP", () => 0, { atomX: 0.1 }), {}, "same atom geometry"],
    [density, cube("ESP", () => 0, { half: 2 }), {}, "does not cover"],
    [density, potential, { iso: 0 }, "iso must be finite and positive"],
    [density, potential, { iso: -0.01 }, "iso must be finite and positive"],
    [density, potential, { iso: NaN }, "ESP options"],
    [density, potential, { rangeEhPerE: 0 }, "rangeEhPerE must be finite and positive"],
    [density, potential, { rangeEhPerE: -0.01 }, "rangeEhPerE must be finite and positive"],
    [density, potential, { rangeEhPerE: Infinity }, "ESP options"],
  ] as const;
  for (const [rho, esp, options, message] of failures) {
    const error = await renderEsp(rho, esp, options).catch((failure) => failure);
    expect(error).toMatchObject({ code: "invalid_arguments" });
    expect(error.message).toContain(message);
  }
});

test.skipIf(typeof Worker !== "function")(
  "real ESP worker matches the direct fallback",
  async () => {
    const workers: Worker[] = [];
    let replies = 0;
    const workerApi = createApi({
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
      const options = { mesh: true };
      const unidentified = cube("ORCA grid output", (x) => 0.005 * x);
      expect(await workerApi.renderEsp(density, unidentified, options)).toEqual(
        await direct.renderEsp(density, unidentified, options),
      );
      expect(replies).toBe(1);
    } finally {
      workers.forEach((worker) => worker.terminate());
    }
  },
);
