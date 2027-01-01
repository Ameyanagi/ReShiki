# Comparing coordination in rutile

Open the [rutile cell](../../tests/fixtures/crystal/rutile.vasp) in the regular editor and select the central titanium atom. Switch to 3D and change **Properties → 3D model → Polyhedra** from **Off** to **With atoms**. The two crops show the same view in the Linux development build.

The faces include neighbors in adjacent cells. Switching to **Only** hides the center and corner atoms. In this run, Undo returned the visible region to the same pixels as **With atoms**.

![Rutile with oxygen and titanium sites and bonds across the cell](../images/pr-reviews/stack-model/rutile-off.png)

![The same sites with translucent coordination faces](../images/pr-reviews/stack-model/rutile-with.png)
