# Checking the energy of the endpoints

Run `reshiki --cli scheme sn2-chloride-bromomethane.rsk --arrows 19 -o endpoint.rsk --energies-only --accept-proposed` with the [endpoint fixture](../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk). The first screenshot shows the response on `28549c6ebf`. The second shows selected fields from the integrated development build on macOS ARM64.

The GFN2-xTB electronic energy at the product endpoint is 7.493 kcal/mol below the reactant endpoint. This test requested no barrier. The command records the resulting profile in a new native drawing.

![The original CLI does not recognize the scheme command](../images/pr-reviews/stack-scheme/calculation-before.png)

![Scheme report with endpoint energies, a new profile ID and no requested barrier](../images/pr-reviews/stack-scheme/calculation-after.png)
