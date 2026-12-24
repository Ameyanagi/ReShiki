# Opening V2000 link nodes and query bonds

## A repeat range survives saving

Open the [link-node drawing](../../tests/fixtures/mol/v2000-link-node.mol).
Its `M  LIN` record allows one to three copies of atom 2 between atoms 1
and 3. Saving as MOL writes `M  V30 LINKNODE 1 3 2 2 1 2 3`. Reopen the
file and expand the generic structure to get chains of four, five and six
atoms. Choose a concrete structure before calculating identifiers.

![The earlier reader rejects the V2000 link node](../images/pr-reviews/mol-query/links-before.png)

![The drawing shows a one-to-three repeat on the first carbon](../images/pr-reviews/mol-query/links-after.png)

## A query becomes one specific bond

Open the [query drawing](../../tests/fixtures/mol/v2000-query-bond.mol).
Bond type 7 permits double or aromatic. The drawing now opens with a double
bond and a warning identifying the two atoms. Check the choice before using
the structure. Saving keeps the double bond and loses the original query.

![The earlier reader rejects bond type 7](../images/pr-reviews/mol-query/query-before.png)

![The drawing has a double bond and the warning identifies atoms 2 and 3](../images/pr-reviews/mol-query/query-after.png)

Both comparisons use `read(data, "mol")` and `renderSvg(drawing, "rsk")`
on a local page in Chromium 159 on macOS at 780 × 475 and 100% zoom. The
page shows the input beside the SVG and the reader's messages below it.
The earlier package is `@ameyanagi/reshiki-headless@0.18.1-0.web.51395524455`.
The new build includes the concurrent import and editor work on `4f74c1a4`.
