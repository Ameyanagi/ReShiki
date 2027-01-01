# Avoid a false stereocenter at an amide nitrogen

Save the CXSMILES from [issue 1150](https://github.com/Ameyanagi/ReShiki/issues/1150)
as `amide.smi`. The screenshots show the SMILES from the command, wrapped
to fit, followed by its tagged carbon and nitrogen tokens. The CLI also warns
about axial stereo that ordinary SMILES cannot carry.

The macOS ARM64 build from `28549c6ebf` added `[N@@]` at a planar nitrogen.
The integrated development build kept the carbon assignment and omitted
that nitrogen tag. Separately, the MOL round trip with RDKit retained the
carbon R and axial P assignments.

![SMILES contains an extra nitrogen tag alongside the chiral carbon](../images/pr-reviews/stack-core/amide-before.png)

![The planar nitrogen loses the extra tag and the carbon remains chiral](../images/pr-reviews/stack-core/amide-after.png)
