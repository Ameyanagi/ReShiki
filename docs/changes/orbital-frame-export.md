# Keeping orbital colors consistent between frames

The first two captures compare the package exports and JavaScript methods at `28549c6ebf` and in the integrated development build. The last four lines of the second capture come from a Node rendering check.

Repeat the [hydrogen calculation](../../crates/io/tests/fixtures/orbital-scene/h2-gxtb.json) at the same geometry with the signs of the second set of coefficients reversed. Use the second frame as the reference, turn the molecule 90 degrees around y and request the LUMO at 720 × 720. The two SVGs were identical with a common ID prefix. The PNG below is the resulting side view.

![Original package has the 3D viewer and openScene](../images/pr-reviews/stack-scene/api-before.png)

![Updated package includes the 2D view, openOrbitals and matching SVGs after a sign reversal](../images/pr-reviews/stack-scene/api-after.png)

![Side view of the opposite-colored hydrogen LUMO lobes](../images/pr-reviews/stack-scene/hydrogen.png)
