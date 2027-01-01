# Following an intermediate in a notebook export

Run `reshiki --cli reactions reaction-source.rsk` on the [two-arrow test file](../../tests/fixtures/chemdraw-arrows/reaction-source.rsk). The first image shows the file. The next two show the command on main at `28549c6ebf` and selected fields from the integrated development build.

Product 0 of step 7 is reactant 0 of step 11. The last two molecules both read `CCN` because that is how the test file is drawn. “Ready” describes the recorded roles. The reader makes no judgment about chemical feasibility.

![The test chain has ethanol, ethylamine and a second copy of ethylamine](../images/pr-reviews/stack-notebook/chain.png)

![Main reports an unknown reactions command](../images/pr-reviews/stack-notebook/steps-before.png)

![The JSON shows two ready steps and a link from step 7 to step 11](../images/pr-reviews/stack-notebook/steps-after.png)
