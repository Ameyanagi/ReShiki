// Open scenes live where their meshes are built: in the rendering worker, or
// on the calling thread when no worker can start. The caller numbers them and
// sends each handle's calls only to the backend that opened it.
export function createBackend(wasm) {
  const scenes = new Map();
  const scene = (id) => {
    const found = scenes.get(id);
    if (!found)
      throw Object.assign(new Error("This scene is closed"), { code: "invalid_arguments" });
    return found;
  };
  const remember = (id, opened) => {
    scenes.set(id, opened);
    return JSON.parse(opened.info());
  };
  // The operation list is also the worker's allowlist. Only plain data
  // may leave this backend, never a live wasm-bindgen handle.
  return {
    async read(...args) {
      const result = await wasm.read(...args);
      const output = { drawing: result.drawing, warnings: [...result.warnings] };
      result.free();
      return output;
    },
    convert: wasm.convert,
    renderSvg: wasm.renderSvg,
    renderEsp: wasm.renderEsp,
    renderPng: wasm.renderPng,
    smiles: wasm.smiles,
    inchi: wasm.inchi,
    predictNmr: wasm.predictNmr,
    openScene: (id, ...args) => remember(id, wasm.openScene(...args)),
    openOrbitals: (id, ...args) => remember(id, wasm.openOrbitals(...args)),
    showOrbitals: (id, shown) => scene(id).show(shown),
    renderScene: (id, view) => scene(id).render(view),
    renderScenePng: (id, view, size) => scene(id).png(view, size),
    // One reaction-path sample of the shown orbitals: { remaining, nearer }.
    buildScene: (id, ahead, keep) => JSON.parse(scene(id).build(ahead, keep)),
    closeScene(id) {
      scenes.get(id)?.free();
      scenes.delete(id);
    },
  };
}
