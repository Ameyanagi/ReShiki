# Reading a calculated profile and an orbital diagram

The first two pictures show the same substitution drawing before and after the [endpoint calculation](scheme-endpoints.md). Both were rendered with a maximum PNG area of 1,300 × 900. The second picture is taller because the new profile sits below the reaction.

The last picture is a separate calculation. Run `reshiki --cli path-orbitals --from claisen-path.rsk --diagram energy --png levels.png --json data.json` with the [saved Claisen path](../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk). The graph uses 30 geometries and places the transition state at frame 16. Its energy scale is in electronvolts.

![Starting Sᴺ2 drawing from the endpoint fixture](../images/pr-reviews/stack-scheme/scheme-before.png)

![New saved drawing with the electronic reaction energy below the mechanism](../images/pr-reviews/stack-scheme/scheme-after.png)

![Claisen orbital energy levels with a shaded gap between occupied and empty levels](../images/pr-reviews/stack-scheme/orbitals.png)
