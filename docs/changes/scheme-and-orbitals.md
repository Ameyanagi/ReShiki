# Reading a calculated profile and an orbital diagram

The first two pictures show the same substitution drawing before and after the [endpoint calculation](scheme-endpoints.md). Both were rendered with a maximum PNG area of 1,300 × 900. The second picture is taller because the new profile sits below the reaction.

The orbital graph is a separate calculation. Run `reshiki --cli path-orbitals --from claisen-path.rsk --diagram energy --png levels.png --json data.json` with the [saved Claisen path](../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk). The graph uses 30 geometries and places the transition state at frame 16. Its energy scale is in electronvolts.

![Starting Sᴺ2 drawing from the endpoint fixture](../images/pr-reviews/stack-scheme/scheme-before.png)

![New saved drawing with the electronic reaction energy below the mechanism](../images/pr-reviews/stack-scheme/scheme-after.png)

![Claisen orbital energy levels with a shaded gap between occupied and empty levels](../images/pr-reviews/stack-scheme/orbitals.png)

## Saving the chosen path

Repeat the arrow export with two copies of the [Claisen result](../../tests/fixtures/transition-state-endpoints/claisen-desktop-save.rsk) and remove the saved orbitals from both before running the command. The command uses `--result 1`, so the second copy should receive the sampled tracks. Both runs placed five arrows. Reopening the file reveals the difference.

**Before the fix · combined development build**

![Both saved paths lack the sampled orbitals even though five arrows were added](../images/pr-reviews/stack-scheme/orbitals-before.png)

**After the fix · updated CLI**

![Only the second saved path contains the new orbital tracks and five arrows remain](../images/pr-reviews/stack-scheme/orbitals-after.png)

The drawing's save setting determines whether it keeps the full coefficients. The compact option keeps the diagram data. If an optimized minimum lacks frequencies, the scheme reports the reason and can still show electronic energies. This also keeps the selected resting state as the energy reference when its free energy is unavailable.
