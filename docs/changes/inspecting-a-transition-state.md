# Inspecting both sides of a transition state

Use the [substitution proposal](../../tests/fixtures/agent-api/sn2-mechanism.json) to compose a native drawing. Import the same drawing into both builds and call MCP `inspect`. The screenshots show the drawing and selected JSON fields returned on macOS ARM64.

On `28549c6ebf`, arrows 10 and 11 each produced a chlorine valence error. The integrated development build reports one balanced reaction with two reactants, two products and two partial bonds in bracket 14. The bracket remains separate from the endpoints.

The drawing alone cannot show how many reactions the editor counts. Inspect the reported charges and atom balance before using the step for a calculation.

![Chloride attacking methyl bromide through a bracketed transition state](../images/pr-reviews/stack-reaction/mechanism.png)

![Two separate arrow records with chlorine valence errors](../images/pr-reviews/stack-reaction/inspection-before.png)

![One balanced reaction with two partial bonds and net charge minus one in the bracket](../images/pr-reviews/stack-reaction/inspection-after.png)
