// Exercise the actual wasm-bindgen module in a JS host, without a native
// helper. A compile check alone cannot catch a wasm32 clock trap in Compute.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import init, {
  calculate,
  Protocol,
  runJob,
} from "../packages/headless/dist/xtb/reshiki_xtb_web.js";

const moduleFile = new URL(
  "../packages/headless/dist/xtb/reshiki_xtb_web_bg.wasm",
  import.meta.url,
);
await init({ module_or_path: await readFile(moduleFile) });
const encode = (object) => new TextEncoder().encode(JSON.stringify(object));
const decode = (bytes) => JSON.parse(new TextDecoder().decode(bytes));
const water = {
  numbers: [8, 1, 1],
  positions: [
    [0, 0, 0],
    [0.9572, 0, 0],
    [-0.2399872, 0.927297, 0],
  ],
};

// Numbers from the one-thread native v3 worker at these coordinates.
for (const method of ["gfn2", "gfnff", "gxtb"]) {
  const result = decode(calculate(encode({ input: water, method, frequencies: true })));
  assert.equal(result.method, method);
  assert.equal(result.hessianMethod, "analytic");
  assert.equal(result.hessian.length, 81);
  assert.equal(result.frequencies.length, 3);
  assert.equal(result.gradient.length, 3);
  assert.ok(
    [result.energy, ...result.gradient.flat(), ...result.hessian, ...result.frequencies].every(
      Number.isFinite,
    ),
  );
  if (method === "gfn2") {
    assert.ok(Math.abs(result.energy + 5.070371682516) < 1e-8);
    assert.ok(Math.abs(result.gradient[0][0] + 0.00124330156) < 1e-7);
    assert.ok(Math.abs(result.frequencies[0] - 1558.00474) < 0.01);
  }
}
// GFN2 treats an odd number of electrons as core for cerium, so the
// default molecular doublet for CeF3 corresponds to a valence singlet.
const ceF3 = {
  numbers: [58, 9, 9, 9],
  positions: [
    [0, 0, 0],
    [2.1, 0, 0],
    [-1.05, 1.82, 0],
    [-1.05, -1.82, 0],
  ],
};
const cerium = decode(calculate(encode({ input: ceF3 })));
assert.equal(cerium.uhf, 0);
assert.ok(Math.abs(cerium.energy + 15.471104701154538) < 1e-8);
assert.throws(() => calculate(encode({ input: { ...water, uhf: 1 } })), /same parity/);
const result = decode(calculate(encode({ input: water, optimize: true })));
assert.ok(result.converged && result.steps > 0 && result.energy < result.energies[0]);
const editorRequest = {
  ...water,
  optimize: false,
  frequencies: true,
  method: "gfn2",
  charge: 0,
  uhf: 0,
  threads: 1,
  tight: true,
  fixed: [],
  isotope_labels: [],
  scf: {},
  conventions: "axtb",
  thermo: {},
};
const reply = runJob(encode(editorRequest));
const split = reply.indexOf(10);
const report = decode(reply.subarray(0, split)).Ok;
assert.equal(report.computed.hessian_method, "analytic");
assert.equal(reply.length - split - 1, (81 + 27 + 27) * 8);
// The editor supplies the solvent. Only g-xTB needs the GFN2 correction.
const solvent = { model: "alpb", name: "water" };
for (const method of ["gfn2", "gxtb"]) {
  const bytes = runJob(encode({ ...editorRequest, method, frequencies: false, solvent }));
  const settings = decode(bytes.subarray(0, bytes.indexOf(10))).Ok.computed.settings;
  assert.equal(settings.solvent.correction, method === "gxtb" ? "gfn2" : undefined);
}
const protocol = new Protocol();
const hello = encode({ id: 1, op: "hello" });
const request = Buffer.alloc(16 + hello.length);
request.write("RSHXTBWK");
request.writeUInt16LE(3, 8);
request.writeUInt32LE(hello.length, 12);
request.set(hello, 16);
const response = decode(protocol.exchange(request).subarray(16));
assert.equal(response.ok.protocol, 3);
assert.equal(response.ok.max_atoms, 128);
assert.equal(response.ok.max_hessian_atoms, 40);
assert.equal(decode(protocol.exchange(request).subarray(16)).error.kind, "protocol");
assert.equal(protocol.closed, true);
protocol.free();
console.log(
  "Browser xTB passed native-reference, analytic Hessian, optimizer, editor report and framing checks.",
);
