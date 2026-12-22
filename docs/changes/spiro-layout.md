# Spiro bis-tetralone at the ring junction

Use `O=C1CCc2ccccc2C12CCC(=O)c1ccccc12`. The carbonyl bond between MOL atoms 1 and 2 measured 0.7972 on the baseline and 1.5000 in the new drawing. The lower oxygen now has room beside the left ring.

On macOS ARM64, render the SMILES with `reshiki --cli render --smiles
"$smiles" --width 820 --height 500 -o drawing.png`. Export the same input
with `reshiki --cli convert --smiles "$smiles" -o drawing.mol` and measure
the distance between the indicated atoms. Atom numbers start at one.
The PNGs show the original CLI output size on `28549c6ebf` and the
integrated development build. The bounds follow the drawing.

![The lower carbonyl almost touches the spiro ring](../images/pr-reviews/stack-core/spiro-before.png)

![The lower carbonyl extends away from the ring at normal length](../images/pr-reviews/stack-core/spiro-after.png)
