# Exporting a stored Claisen path

Use the [stored path](../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk) to try the short export below in an empty directory. The command requests five frames at five frames per second. The first capture shows main at `28549c6ebf`. The next one shows the combined development build on macOS ARM64, followed by its transition-state poster.

The warning tells you that this standalone reaction path has no drawing arrow to check. The movie uses the stored geometries and energies.

![Main rejects the animate option](../images/pr-reviews/stack-model/movie-before.png)

![Five frames are encoded and three PNG posters appear alongside the movie](../images/pr-reviews/stack-model/movie-after.png)

![The exported transition-state poster shows the molecule above the energy profile](../images/pr-reviews/stack-model/claisen-ts.png)
