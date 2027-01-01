// Loads the built wasm (scripts/build_wasm.sh) and checks it against the
// desktop. Set RESHIKI_CLI to a native `reshiki` binary to compare outputs
// with `reshiki --cli`; without it those tests are skipped.
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import {
  addFont,
  convert,
  inchi,
  predictNmr,
  read,
  renderPng,
  renderSvg,
  smiles,
  version,
} from "../src/index.js";
import "./wasm.ts";

const CAFFEINE = "CN1C=NC2=C1C(=O)N(C(=O)N2C)C";
// Rings, stereo centres, a double-bond geometry, charges and a salt.
const STRUCTURES = [
  CAFFEINE,
  "CC(=O)Oc1ccccc1C(=O)O",
  "C[C@@H](N)C(=O)O",
  "C/C=C/C(=O)[O-].[Na+]",
  "c1ccc2cc3ccccc3cc2c1",
  "CC(C)CCC[C@@H](C)[C@H]1CC[C@H]2[C@@H]3CC=C4C[C@@H](O)CC[C@]4(C)[C@H]3CC[C@]12C",
];
const PNG = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

describe("headless library", () => {
  test("MOL link nodes keep their range through V3000 export", async () => {
    const file = readFileSync(
      new URL("../../../tests/fixtures/mol/v2000-link-node.mol", import.meta.url),
    );
    const { drawing } = await read(file, "mol");
    const saved = await convert(drawing, "rsk", "mol");
    expect(saved).toContain("M  V30 LINKNODE 1 3 2 2 1 2 3");
    const reopened = await read(saved, "mol");
    expect(JSON.parse(reopened.drawing).generic.links).toEqual([{ atom: 2, min: 1, max: 3 }]);
  });

  test("MOL drawing import reports which query bond became a double bond", async () => {
    const file = readFileSync(
      new URL("../../../tests/fixtures/mol/v2000-query-bond.mol", import.meta.url),
    );
    const { drawing, warnings } = await read(file, "mol");
    expect(warnings).toEqual([
      "MOL query bond between atoms 2 and 3 allows double or aromatic. ReShiki assumed a double bond.",
    ]);
    expect(JSON.parse(drawing).bonds[1]).toMatchObject({ a: 2, b: 3, order: 2 });
  });

  test("read returns any-bond warnings and a usable native drawing", async () => {
    const result = await read("C~C", "smiles");
    expect(result.warnings).toEqual(["Bond C1–C2 has any order (~); bond order assumed single"]);
    expect(Array.isArray(result.warnings)).toBeTrue();
    expect(await convert(result.drawing, "rsk", "smiles")).toBe(await smiles("CC", "smiles"));
  });

  test("read returns extended double-bond stereo warnings from bytes", async () => {
    const result = await read(new TextEncoder().encode("C/C=C=C=C/C"), "smiles");
    expect(result.warnings).toEqual([
      "Extended double-bond stereochemistry (e.g. C=C=C=C) ignored",
    ]);
  });

  test("read returns no warnings when nothing changes or is assumed", async () => {
    const result = await read("CCO", "smiles");
    expect(result.warnings).toEqual([]);
  });

  test("caffeine round-trips SMILES -> MOL -> SMILES", async () => {
    const mol = await convert(CAFFEINE, "smiles", "mol");
    expect(mol).toContain("M  END");
    expect(await convert(mol, "mol", "smiles")).toBe(await smiles(CAFFEINE, "smiles"));
  });

  test("InChI runs in-process", async () => {
    expect(await inchi(CAFFEINE, "smiles")).toBe(
      "InChI=1S/C8H10N4O2/c1-10-4-9-6-5(10)7(13)12(3)8(14)11(6)2/h4H,1-3H3",
    );
    const read = await convert(await inchi(CAFFEINE, "smiles"), "inchi", "smiles");
    expect(read).toBe(await smiles(CAFFEINE, "smiles"));
  });

  test("converts pseudoasymmetric ring chains to rsk", async () => {
    const input = "C[C@H]1C[C@H](C1)" + "C2CC(C2)".repeat(4);
    const drawing = JSON.parse(await convert(input, "smiles", "rsk"));
    expect(drawing.atoms[1].cip_label).toBe("s");
    expect(drawing.atoms[3].cip_label).toBe("s");
  });

  test("native drawings and CDX round-trip", async () => {
    const expected = await smiles(CAFFEINE, "smiles");
    const rsk = await convert(CAFFEINE, "smiles", "rsk");
    expect(JSON.parse(rsk).version).toBeNumber();
    expect(await smiles(rsk, "rsk")).toBe(expected);
    const cdx = await convert(CAFFEINE, "smiles", "cdx");
    expect(cdx).toBeInstanceOf(Uint8Array);
    expect(await smiles(cdx, "cdx")).toBe(expected);
    const cdxml = await convert(CAFFEINE, "smiles", "cdxml");
    expect(await smiles(cdxml, "auto")).toBe(expected);
  });

  test("the SVG preview is drawn with paths", async () => {
    const svg = await renderSvg(CAFFEINE, "smiles");
    expect(svg.startsWith("<svg")).toBeTrue();
    expect(svg).toContain("<path");
  });

  test("PNG previews and figures have the PNG signature", async () => {
    const preview = await renderPng(CAFFEINE, "smiles", { maxWidth: 400, maxHeight: 300 });
    expect(Array.from(preview.subarray(0, 8))).toEqual(PNG);
    const figure = await convert(CAFFEINE, "smiles", "png");
    expect(Array.from(figure.subarray(0, 8))).toEqual(PNG);
    const pdf = await convert(CAFFEINE, "smiles", "pdf");
    expect(new TextDecoder().decode(pdf.slice(0, 4))).toBe("%PDF");
  });

  test("errors carry the app's message", async () => {
    await expect(convert("C(", "smiles", "mol")).rejects.toThrow();
    await expect(convert(CAFFEINE, "smiles", "xyz" as "mol")).rejects.toThrow(
      "Unknown output format xyz",
    );
    await expect(renderPng(CAFFEINE, "smiles", { maxWidth: 0 })).rejects.toThrow();
  });

  test("addFont takes TrueType and OpenType fonts only", async () => {
    await expect(addFont(new Uint8Array([1, 2, 3]))).rejects.toThrow(
      "Not a TrueType or OpenType font",
    );
    const font = readFileSync(
      new URL("../../../tests/fixtures/font-export-103/static-400.subset.ttf", import.meta.url),
    );
    expect(await addFont(font)).toBe(1);
  });

  test("version", async () => {
    const manifest = Bun.TOML.parse(
      readFileSync(new URL("../../../Cargo.toml", import.meta.url), "utf8"),
    );
    expect(await version()).toBe(manifest.package.version);
  });
});

const cli = process.env.RESHIKI_CLI;

function desktop(args: string[]): Uint8Array {
  const result = Bun.spawnSync([cli!, "--cli", ...args], { stderr: "pipe" });
  if (result.exitCode !== 0) throw new Error(result.stderr.toString());
  return result.stdout;
}

/** The largest difference between the numbers of two SVGs whose text is
 * otherwise identical, or Infinity when anything but a number differs. */
function svgDeviation(a: string, b: string): number {
  const number = /-?\d+(\.\d+)?(e-?\d+)?/g;
  if (a.replace(number, "#") !== b.replace(number, "#")) return Infinity;
  const left = a.match(number) ?? [];
  const right = b.match(number) ?? [];
  return Math.max(0, ...left.map((n, i) => Math.abs(Number(n) - Number(right[i]))));
}

describe.skipIf(!cli)("matches the desktop CLI", () => {
  for (const nucleus of ["1H", "13C"] as const) {
    test(`${nucleus} NMR returns the CLI value without its revision`, async () => {
      const smiles = "CCOC(C)=O";
      const { value: expected } = JSON.parse(
        new TextDecoder().decode(
          desktop(["predict-nmr", "--smiles", smiles, "--nucleus", nucleus]),
        ),
      );
      delete expected.revision;
      expect(await predictNmr(smiles, "smiles", nucleus)).toEqual(expected);
    });
  }

  for (const input of STRUCTURES) {
    for (const format of ["smiles", "mol", "inchi", "cdxml"] as const) {
      test(`${format} of ${input}`, async () => {
        const expected = new TextDecoder().decode(
          desktop(["convert", "--smiles", input, "--to", format]),
        );
        expect(await convert(input, "smiles", format)).toBe(expected);
      });
    }

    test(`SVG preview of ${input}`, async () => {
      // Compare live text without the CLI's embedded drawing.
      const expected = new TextDecoder().decode(
        desktop([
          "render",
          "--smiles",
          input,
          "--to",
          "svg",
          "--svg-text",
          "live",
          "--no-editable-drawing",
        ]),
      );
      const actual = await renderSvg(input, "smiles", { svgText: "live" });
      // Liberation Sans has Arial's advances but not its outlines, so label
      // ink boxes, and the bond ends clipped to them, move slightly.
      const deviation = svgDeviation(actual, expected);
      if (deviation > 0) console.log(`SVG of ${input}: largest difference ${deviation}`);
      expect(deviation).toBeLessThan(1);
    });
  }
});
