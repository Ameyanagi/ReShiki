---
section: Changes
issues: []
---

- In 3D Studio, open **Analyze** to map buried volume around an atom. **Pick ligand**, **Pick atom** and **Use selection** let you include or exclude parts of the structure while keeping the center fixed. **Match map** aligns the view with the quadrants. The model stays sharp while you rotate it or adjust the radius.
- Switch to **Solid angle** to see how much of the view from the center is blocked. Compare the two hemispheres or rotate the 3D shadow. The angle uses the whole ligand, including atoms beyond the buried-volume sphere.
- In 3D Studio, **Analyze → Tolman cone angle** now offers **Current geometry** and **Minimum cone**. Compare the angle of a three-arm phosphorus ligand with the smallest angle found by rotating its substituents. The preview leaves the working structure and linked drawing unchanged.
- Clear the selection and press **Ctrl+C** (**⌘C** on Mac) to [copy the full Minimum cone preview](images/studio-cone-transfer/clear-after.png). The [previous view](images/studio-cone-transfer/clear-before.png) lost the cone when the molecule had more than one phosphorus site. Switch to **Current geometry** to choose another site.
- **Send to 2D** [offers a choice](images/studio-cone-transfer/coordination-after.png) for a phosphine joined to a metal by a single bond. **Use dative** [keeps the original hydrogen count](images/studio-cone-transfer/drawing-after.png) and avoids [extra P–H labels](images/studio-cone-transfer/drawing-before.png). **Keep single** retains the bonds as drawn. **Edit in 3D** now restores [the original atom numbers](images/studio-cone-transfer/reopen-after.png) in newly linked drawings, including hydrogens [previously renumbered](images/studio-cone-transfer/reopen-before.png).
- Opening a multi-frame file now [shows the selected frame and both import buttons](images/studio-cone-transfer/frames-after.png) even in a short window. [Previously](images/studio-cone-transfer/frames-before.png) the selected row could be out of view and the button labels could disappear. Rotating a preview reuses the frame list. Energy plots reuse the scale when you change the selected point.
- With **Include H** off, the picker counts the selected heavy atoms and shows how many hydrogens it left out. Turn it back on to restore those hydrogens.
- Picking a ligand or atom stays active when you fit the view, copy or save. New PMe₃ fragments have tetrahedral methyl groups. Existing coordinates stay unchanged.

![A 3.5 Å sphere and depth map for one selected phosphine](images/studio-steric-analysis/buried.png)

[Solid angle and the two hemispheres](images/studio-steric-analysis/solid.png) · [Phosphine cone and contact atoms](images/studio-steric-analysis/cone.png)

[Previous selection count](images/studio-steric-analysis/picks-before.png) · [Five carbons counted and five hydrogens left out](images/studio-steric-analysis/picks-after.png)

- **Update 2D model** makes room for separately pasted fragments inside a figure frame when they fit. Attached groups stay in place. Undoing the first placement in a blank drawing restores its title.
- Free ends of plain bonds stay round when you extend a chain or add a branch. The canvas and exported figures keep sharp joins and spacing around atom labels.

[Pasted chain outside the frame](images/studio-steric-analysis/panel-before.png) · [Both chains inside the frame](images/studio-steric-analysis/panel-after.png)

![Round outer ends and a sharp central join in propane](images/studio-steric-analysis/chain-after.png)

[Previous chain ends](images/studio-steric-analysis/chain-before.png) · [Previous tip up close](images/studio-steric-analysis/tip-before.png) · [Rounded tip](images/studio-steric-analysis/tip-after.png)

- Selecting a bond, angle or dihedral in reverse finds the same constraint. A scan replaces a matching freeze. Keyboard and wheel edits each get their own Undo step and can trigger **Relax after edit**.
- Studio can compare structures from a multi-block CIF. An incompatible block leaves the previous overlay intact. In the browser, loading a reference or a NEB product keeps **Save** pointed at the original Studio file.
- Studio keeps charge and multiplicity with each queued molecular job. **Export project…** checks the full batch before writing and preserves existing job folders and launch scripts.
- Studio keeps isotope labels in formulas and skips calculations in collapsed sections. Large structures, trajectories and turntable exports reuse more of the work between frames.
- NMR assignments follow the visible drawing and selected nucleus. Switching to **3D only** hides the corresponding 2D labels. Moving the Vibrations panel keeps the frame and camera. NMR, vibration and UV–Vis panels reuse plots and labels as you browse.
- The drawing editor reuses page overflow warnings and preview images. Exporting a selection skips unused orbital data. Desktop print preparation checks the drawing in the background.

[Reversed bond before](images/studio-steric-analysis/freeze-before.png) · [Recognized constraint](images/studio-steric-analysis/freeze-after.png) · [Previous CIF error](images/studio-steric-analysis/cif-before.png) · [Choose a reference block](images/studio-steric-analysis/cif-after.png)
