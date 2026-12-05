// Open scenes live where their meshes are built: in the rendering worker, or
// on the calling thread when no worker can start. Handles refer to them by id.
export const sceneOperations = ["openScene", "showOrbitals", "renderScene", "closeScene"];

export function createScenes(wasm) {
  const scenes = new Map();
  let next = 0;
  const scene = (id) => {
    const found = scenes.get(id);
    if (!found)
      throw Object.assign(new Error("This scene is closed"), { code: "invalid_arguments" });
    return found;
  };
  return {
    openScene(data, result) {
      const opened = wasm.openScene(data, result);
      scenes.set(++next, opened);
      return { id: next, info: JSON.parse(opened.info()) };
    },
    showOrbitals: (id, shown) => scene(id).show(shown),
    renderScene: (id, view) => scene(id).render(view),
    closeScene(id) {
      scenes.get(id)?.free();
      scenes.delete(id);
    },
  };
}
