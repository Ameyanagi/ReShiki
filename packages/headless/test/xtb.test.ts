import { afterAll, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { calculateScheme, pathOrbitals, ts } from "@ameyanagi/reshiki-headless/xtb";

const dir = mkdtempSync(join(tmpdir(), "reshiki test-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));
const executable = join(dir, "fake reshiki");

// Echo the arguments in the CLI's machine-readable output for each command.
writeFileSync(
  executable,
  `#!/usr/bin/env bun
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const args = process.argv.slice(2);
const [prefix, command] = args;
const value = flag => args[args.indexOf(flag) + 1];
if (prefix !== "--cli") process.exit(2);
console.error("worker diagnostic");
if (args.includes("failed.rsk")) process.exit(1);
if (args.includes("usage.rsk")) process.exit(2);
if (command === "scheme") {
  console.log(JSON.stringify({args}));
} else {
  let file;
  if (command === "path-orbitals") {
    file = value("--json");
    if (args.includes("malformed.rsk")) {
      writeFileSync(value("--svg"), file);
      writeFileSync(file, "invalid");
      process.exit(0);
    }
  } else if (args.includes("--rsk")) {
    file = value("-o");
  } else {
    const dir = value("--out-dir");
    mkdirSync(dir, {recursive: true});
    file = join(dir, "report.json");
  }
  writeFileSync(file, JSON.stringify({args}), {flag: "wx"});
  console.log("summary");
}
if (args.includes("partial.rsk") || args.includes("partial.xyz")) process.exitCode = 1;
`,
  { mode: 0o755 },
);

test("ts reads the saved drawing, keeps full results by default and passes literal paths", async () => {
  const output = join(dir, "my result.rsk");
  const rsk = "a $(echo literal).rsk";
  const result = await ts({
    executable,
    rsk,
    output,
    arrow: "10000000000000001",
    acceptProposed: true,
    pins: [[1, 2]],
  });
  expect(result).toEqual({
    complete: true,
    report: {
      args: [
        "--cli",
        "ts",
        "--rsk",
        rsk,
        "-o",
        output,
        "--accept-proposed",
        "--arrow",
        "10000000000000001",
        "--keep-full",
        "--pin",
        "1:2",
      ],
    },
    stdout: "summary\n",
    stderr: "worker diagnostic\n",
  });
  const partial = await ts({
    executable,
    rsk: "partial.rsk",
    output: join(dir, "light.rsk"),
    keepFull: false,
  });
  expect(partial.complete).toBe(false);
  expect(partial.report.args).not.toContain("--keep-full");
});

test("ts reads report.json for both XYZ endpoints and repeated one-based bond changes", async () => {
  const outDir = join(dir, "path");
  const result = await ts({
    executable,
    reactant: "r.xyz",
    product: "p.xyz",
    outDir,
    charge: -1,
    uhf: 0,
  });
  expect(result.report.args).toEqual([
    "--cli",
    "ts",
    "--reactant",
    "r.xyz",
    "--product",
    "p.xyz",
    "--charge",
    "-1",
    "--uhf",
    "0",
    "--out-dir",
    outDir,
  ]);
  const partial = await ts({
    executable,
    reactant: "partial.xyz",
    outDir: join(dir, "candidate"),
    form: [
      [1, 6],
      [4, 5],
    ],
    break: [[2, 3]],
  });
  expect(partial.complete).toBe(false);
  expect(partial.report.args).toEqual([
    "--cli",
    "ts",
    "--reactant",
    "partial.xyz",
    "--out-dir",
    join(dir, "candidate"),
    "--form",
    "1-6",
    "--form",
    "4-5",
    "--break",
    "2-3",
  ]);
  // A rerun fails because the previous report still exists.
  await expect(ts({ executable, reactant: "r.xyz", product: "p.xyz", outDir })).rejects.toThrow();
});

test("pathOrbitals forwards index zero and output paths, removing only its own report", async () => {
  const result = await pathOrbitals({
    executable,
    from: "ts.rsk",
    result: 0,
    placeArrows: "arrows.rsk",
    svg: "plot.svg",
    png: "plot.png",
    diagram: "wh",
    light: true,
    coefficients: true,
  });
  const args = result.report.args as string[];
  const json = args[args.indexOf("--json") + 1];
  expect(args).toEqual([
    "--cli",
    "path-orbitals",
    "--from",
    "ts.rsk",
    "--result",
    "0",
    "--place-arrows",
    "arrows.rsk",
    "--json",
    json,
    "--svg",
    "plot.svg",
    "--png",
    "plot.png",
    "--diagram",
    "wh",
    "--light",
    "--coefficients",
  ]);
  expect(existsSync(dirname(json))).toBe(false);
  const saved = join(dir, "orbitals.json");
  const fromDir = await pathOrbitals({ executable, from: "path", json: saved });
  expect(fromDir.report).toEqual(JSON.parse(readFileSync(saved, "utf8")));
});

test("pathOrbitals cleans up a malformed temporary report", async () => {
  const svg = join(dir, "marker");
  await expect(pathOrbitals({ executable, from: "malformed.rsk", svg })).rejects.toThrow();
  expect(existsSync(dirname(readFileSync(svg, "utf8")))).toBe(false);
});

test("calculateScheme preserves a partial JSON summary from stdout", async () => {
  const result = await calculateScheme({
    executable,
    input: "partial.rsk",
    output: "profile.rsk",
    arrows: [1, 3],
    energiesOnly: true,
    acceptProposed: true,
  });
  expect(result.complete).toBe(false);
  expect(result.report.args).toEqual([
    "--cli",
    "scheme",
    "partial.rsk",
    "-o",
    "profile.rsk",
    "--accept-proposed",
    "--arrows",
    "1,3",
    "--energies-only",
  ]);
  expect(JSON.parse(result.stdout)).toEqual(result.report);
});

test("failed commands reject with diagnostics even when a previous drawing exists", async () => {
  const output = join(dir, "old.rsk");
  writeFileSync(output, "{}");
  await expect(ts({ executable, rsk: "failed.rsk", output, force: true })).rejects.toThrow(
    "worker diagnostic",
  );
  await expect(calculateScheme({ executable, input: "usage.rsk", output })).rejects.toThrow(
    "worker diagnostic",
  );
  await expect(pathOrbitals({ executable: join(dir, "missing"), from: "run" })).rejects.toThrow();
});
