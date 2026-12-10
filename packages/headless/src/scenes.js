// Open scenes live where their meshes are built: in the rendering worker, or
// on the calling thread when no worker can start. The caller numbers them and
// sends each handle's calls only to the backend that opened it.
export const sceneOperations = [
  "openScene",
  "showOrbitals",
  "renderScene",
  "buildScene",
  "closeScene",
];

export function createScenes(wasm) {
  const scenes = new Map();
  const scene = (id) => {
    const found = scenes.get(id);
    if (!found)
      throw Object.assign(new Error("This scene is closed"), { code: "invalid_arguments" });
    return found;
  };
  return {
    openScene(id, data, format, result) {
      const opened = wasm.openScene(data, format, result);
      scenes.set(id, opened);
      return JSON.parse(opened.info());
    },
    showOrbitals: (id, shown) => scene(id).show(shown),
    renderScene: (id, view) => scene(id).render(view),
    // One reaction-path sample of the shown orbitals: { remaining, nearer }.
    buildScene: (id, ahead, keep) => JSON.parse(scene(id).build(ahead, keep)),
    closeScene(id) {
      scenes.get(id)?.free();
      scenes.delete(id);
    },
  };
}
