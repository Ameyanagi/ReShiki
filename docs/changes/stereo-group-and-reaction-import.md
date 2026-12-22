# Stereo group and reaction import checks

Convert `InChI=1/C3H7NO2/c1-2(4)3(5)6/h2H,4H2,1H3,(H,5,6)/t2-/s2`
with `reshiki --cli convert - --from inchi --to smiles`. Repeat with
`/s3` and `/s03`. Then pipe `C=C>>CC |wU:0.0|` into
`reshiki --cli convert - --from rsmi --to rsmi`.

On macOS ARM64, the build from `28549c6ebf` lost the distinction between
relative and racemic alanine. The integrated build wrote OR and AND
groups and rejected the malformed suffix. Both accepted the reaction.
The new warning identifies the discarded mark, reactant and bond.
The screenshots group the CLI results by input, wrap warnings and
summarize rejection by exit code.

![The three InChI inputs yield the same structure and the invalid wedge is silently dropped](../images/pr-reviews/stack-core/groups-before.png)

![OR and AND are distinguished, the malformed suffix fails and the dropped wedge is identified](../images/pr-reviews/stack-core/groups-after.png)
