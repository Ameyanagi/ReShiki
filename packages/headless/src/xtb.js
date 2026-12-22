// Node only. The native executable runs the same xTB workers as the desktop.
import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";

const execute = promisify(execFile);

function flags(options) {
  const args = [];
  for (const [flag, value] of Object.entries(options)) {
    if (value === true) args.push(flag);
    else if (value !== undefined && value !== false) args.push(flag, String(value));
  }
  return args;
}

async function run(executable = "reshiki", args, file) {
  const existed = file && existsSync(file);
  let result;
  try {
    result = await execute(executable, ["--cli", ...args], { maxBuffer: 16 * 1024 * 1024 });
  } catch (error) {
    // Exit 1 can also mean an unverified TS or a partial scheme. A forced
    // drawing save prints its summary only after replacing the old file.
    if (error.code !== 1 || args[0] === "path-orbitals") throw error;
    if (existed && (args[1] !== "--rsk" || !error.stdout.trim())) throw error;
    result = error;
  }
  const { stdout, stderr } = result;
  let report;
  try {
    report = JSON.parse(file ? await readFile(file, "utf8") : stdout);
    if (!report || typeof report !== "object" || Array.isArray(report)) {
      throw new Error("Expected a ReShiki JSON report");
    }
  } catch (error) {
    // Preserve the CLI's diagnostic when a failed run wrote no usable report.
    throw result.code === 1 ? result : error;
  }
  return { complete: result.code !== 1, report, stdout, stderr };
}

function drawingFlags({ output, force, acceptProposed, method, solvent, unit }) {
  return flags({
    "-o": output,
    "--force": force,
    "--accept-proposed": acceptProposed,
    "--method": method,
    "--solvent": solvent,
    "--unit": unit,
  });
}

export async function ts(options) {
  const { executable, rsk, output } = options;
  if (rsk === undefined && options.outDir === undefined) {
    throw new TypeError("An XYZ search requires outDir");
  }
  // Pass choices from both modes through so the CLI can reject mixed inputs.
  const args = [
    "ts",
    ...flags({ "--rsk": rsk }),
    ...drawingFlags(options),
    ...flags({
      "--arrow": options.arrow,
      "--keep-stereo-change": options.keepStereoChange,
      "--keep-full": options.keepFull ?? rsk !== undefined,
      "--reactant": options.reactant,
      "--product": options.product,
      "--refine": options.refine,
      "--ts": options.ts,
      "--from": options.from,
      "--charge": options.charge,
      "--uhf": options.uhf,
      "--alpb": options.alpb,
      "--gbsa": options.gbsa,
      "--etemp": options.etemp,
      "--max-iter": options.maxIter,
      "--images": options.images,
      "--workers": options.workers,
      "--remap-hydrogens": options.remapHydrogens,
      "--keep-endpoints": options.keepEndpoints,
      "--out-dir": options.outDir,
      "--json": options.json,
    }),
  ];
  for (const [a, b] of options.pins ?? []) args.push("--pin", `${a}:${b}`);
  for (const [i, j] of options.form ?? []) args.push("--form", `${i}-${j}`);
  for (const [i, j] of options.break ?? []) args.push("--break", `${i}-${j}`);
  for (const retry of options.scfRetry ?? []) args.push("--scf-retry", String(retry));
  const file = rsk === undefined ? join(options.outDir, "report.json") : (output ?? rsk);
  return run(executable, args, file);
}

export async function pathOrbitals(options) {
  const dir = options.json === undefined ? await mkdtemp(join(tmpdir(), "reshiki-")) : undefined;
  try {
    const json = options.json ?? join(dir, "report.json");
    const args = [
      "path-orbitals",
      "--from",
      options.from,
      ...flags({
        "--result": options.result,
        "--place-arrows": options.placeArrows,
        "--json": json,
        "--svg": options.svg,
        "--png": options.png,
        "--diagram": options.diagram,
        "--light": options.light,
        "--coefficients": options.coefficients,
      }),
    ];
    return await run(options.executable, args, json);
  } finally {
    if (dir) await rm(dir, { recursive: true, force: true });
  }
}

export async function calculateScheme(options) {
  return run(options.executable, [
    "scheme",
    options.input,
    ...drawingFlags(options),
    ...flags({
      "--arrows": options.arrows?.length ? options.arrows.join(",") : undefined,
      "--energies-only": options.energiesOnly,
      "--free-energy": options.freeEnergy,
      "--images": options.images,
      "--threads": options.threads,
    }),
  ]);
}
