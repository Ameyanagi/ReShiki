# Keeping a drawing when the host opens another one

An embedded editor can turn down a replacement if there is still work to
save. The page can let the user finish editing or save and then retry.

1. Mount `CC(=O)Oc1ccccc1C(=O)O` as SMILES and focus the canvas.
2. Select all with Command+A on macOS and press Option+Down to rotate the
   drawing 15° clockwise. Wait for `isDirty()` to return true.
3. Call `load("CCO", "smiles", { name: "Ethanol", protectUnsaved: true })`.
   Read the drawing with `save()` and check its atom count and dirty flag.

![The old package opens ethanol over the unsaved aspirin drawing](../images/pr-reviews/editor-host-controls/host-before.png)

![The replacement is refused and all 13 atoms of the edited aspirin remain](../images/pr-reviews/editor-host-controls/host-after.png)

The guard is optional. By default, `load()` still replaces the drawing.
For a read-only example, mount the same aspirin with `readOnly: true` and
`theme: "dark"`. The interface turns dark and the drawing keeps its white
paper. The user can pan and zoom. The page can still load, save and export
the drawing.

![The read-only view shows aspirin with a dark interface and zoom controls](../images/pr-reviews/editor-host-controls/viewer-after.png)

The local host page displays the method call above the editor and the
returned message, atom count and save state below it. Both builds ran in
Chromium 159 on macOS at 1160 × 710 and 100% browser zoom. The editor fit
each structure to the available space. The baseline used
`@ameyanagi/reshiki@0.18.1-0.web.51395524455`. The development build on
`4f74c1a4` also contained the MOL and Molden changes.
