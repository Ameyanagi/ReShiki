# Localized orbitals for two aromatic ions

Both calculations used g-xTB in water with ALPB and the GFN2 correction.
Run `reshiki --cli calc --task orbitals --method gxtb --charge -1 --alpb water
--solvent-correction gfn2 --localize ibo cyclopentadienyl.xyz` in
[the fixtures folder](../../tests/xtb/fixtures). Repeat with charge `1` and
`tropylium.xyz`. The screenshots show the lengths of `ibos.orbitals` and
`ibos.mo_weights` and the value of `ibos.warning`, selected from the JSON.

Both ions reached 200 sweeps on `28549c6ebf`. With the same limit, the
integrated build returned 13 localized orbitals for cyclopentadienyl and 17
for tropylium. Each occupied orbital has a row of weights. The other 441
lesson calculations kept their localized orbital counts. Counts alone
cannot establish an unchanged orbital order or orientation.

![Both ions hit the sweep limit and return no localized orbitals](../images/pr-reviews/stack-numeric/ibo-before.png)

![Cyclopentadienyl has 13 orbitals and tropylium has 17, each with a row of weights](../images/pr-reviews/stack-numeric/ibo-after.png)
