# Macrocycle and coordination layouts

The [comparison gallery](layout-review.html) contains all 18 reviewed molecules in a self-contained page. Use **Download raw file**, then open it locally. Each pair uses the same median bond length and display scale. Select **Native**, **CoordGen**, **Tie** or **Both flawed** and optionally add a note. The page keeps feedback in local browser storage when available. **Copy Markdown** and **Download** let you share it. The page never submits your choices.

## Reproduce the pairs

The parent of this evidence commit is the ReShiki revision used for these drawings. Use a checkout of this evidence commit with the Rust toolchain in the repository. From its root, run the following commands to build the [example](repro.rs). The temporary example path must be unused.

```sh
test ! -e crates/io/examples/coordgen_review.rs &&
  cp review/coordgen/repro.rs crates/io/examples/coordgen_review.rs &&
  cargo run --locked -p reshiki-io --example coordgen_review
```

The default run reads the first 16 [inputs](cases.tsv). Use the command below for the [two larger macrocycles](larger/cases.tsv). It imports each SMILES once and runs all three **Clean up** layouts from that drawing with **Free** orientation and the style bond length. It prints the layout that matches **Automatic** and writes both forced layouts to `artifacts/layout-pairs`. ReShiki renders each figure as a white, 300 dpi PNG at a median bond length of 14.4 pt. The committed pairs were exported on Apple silicon macOS. The desktop build used system Arial. The web build can use a bundled substitute, which can change text outlines, bond endpoints at labels and the crop by a pixel. With the same font, native and web PNG previews and outlined SVGs matched byte for byte for all 18 input drawings.

For the two erythromycin A import details, the **before** figure uses saved coordinates from [1b1457f35](https://github.com/Ameyanagi/ReShiki/commit/1b1457f3520a73a8505946b7bcc1de26738d5478) and **after** uses the current import. Both use the same renderer and settings as the pairs. These figures compare imports. The Native and CoordGen columns compare cleanup results.

## Porphine orientation

The [earlier CoordGen result](https://github.com/Ameyanagi/ReShiki/blob/f37e50e917b91e1b8044c7a275e9f2dc8883d2cc/review/coordgen/macro-porphine-coordgen.png) was tilted. In the current comparison, **CoordGen** with **Free** rotates the whole drawing by 11.46° so opposite nitrogens line up. The angle comes from the input geometry. **Keep** follows an existing tilt. The approved aligned CoordGen layout is now automatic for porphine. Import and cleanup with **Free** reproduce the approved PNG byte for byte. Substituted porphyrins such as tetraphenylporphine keep the Native template.

Two more pairs show how straightening other bonds affected porphine earlier on this branch. Use [8f55adf2b](https://github.com/Ameyanagi/ReShiki/commit/8f55adf2bd9b3eba120f5c216a2b2cd8a33cd529) for the earlier version and the parent of this evidence commit for the current version. Import each SMILES into a new drawing, then export immediately as a 300 dpi PNG with a white background and the default JACS / ACS style. Each pair uses the same display scale.

- **Deuterated porphine** (5.78° tilt in the earlier import) `[2H]C1=Cc2cc3ccc(cc4ccc(cc5nc(cc1n2)C=C5)[nH]4)[nH]3`
- **Porphine with heptan-2-ol** (5.08° tilt in the earlier import) `C1=Cc2cc3ccc(cc4ccc(cc5nc(cc1n2)C=C5)[nH]4)[nH]3.CC(O)CCCCC`

## Larger macrocycles

The [two-case gallery](larger/large-macrocycles.html) isolates the last two [inputs](larger/cases.tsv). CoordGen was preferred for both. The structures come from PubChem records for [cyclosporin A](https://pubchem.ncbi.nlm.nih.gov/compound/5284373) and [β-cyclodextrin](https://pubchem.ncbi.nlm.nih.gov/compound/444041). Both layouts of β-cyclodextrin have distorted bonds. After copying the example as above, run the following command to reproduce the extra comparisons.

```sh
cargo run --locked -p reshiki-io --example coordgen_review -- review/coordgen/larger/cases.tsv
```

The molecule and drawing code lives in the product branch. This branch holds the review material only.
