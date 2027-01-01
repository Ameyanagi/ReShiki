# Griseofulvin substituent spacing

Use `COC1=CC(=O)CC(C)C12Oc1c(Cl)c(OC)cc(OC)c1C2=O`. MOL bonds 8–9 and 23–24 both measured 1.35 on the baseline. Both now measure 1.50 to two decimal places.

On macOS ARM64, render the SMILES with `reshiki --cli render --smiles
"$smiles" --width 820 --height 500 -o drawing.png`. Export the same input
with `reshiki --cli convert --smiles "$smiles" -o drawing.mol` and measure
the distance between the indicated atoms. Atom numbers start at one.
The PNGs show the original CLI output size on `28549c6ebf` and the
integrated development build. The bounds follow the drawing.

![A crowded spiro drawing with two shortened substituent bonds](../images/pr-reviews/stack-core/gris-before.png)

![The ring angles leave space for two full-length substituent bonds](../images/pr-reviews/stack-core/gris-after.png)
