# Bond tools and exchange

The bond palette and contextual menu offer **18 presets**. Single, double and triple bonds have direct toolbar buttons. Other styles open from the separate bond palette. Select a bond to change its preset, RGB color and double-line position in Properties. The drawing canvas, SVG, PDF and PNG use the same geometry.

| Preset                                              | Meaning in ReShiki                                                             |
| --------------------------------------------------- | ------------------------------------------------------------------------------ |
| Single, double, triple                              | Ordinary covalent orders; existing midpoint click cycling remains available    |
| Solid wedge, hashed wedge                           | Tetrahedral up/down depiction from the first endpoint                          |
| Hollow wedge, parallel hashed                       | Alternate up/down depictions                                                   |
| Bold                                                | Up depiction for a single bond; thick stroke                                   |
| Wavy                                                | Unspecified single-bond stereochemistry                                        |
| Coordination (solid), Coordination (dashed), Dative | Directed donor-to-acceptor bond drawn as a line, a dashed line or an arrow     |
| Hydrogen bond                                       | Noncovalent interaction from an explicit bonded H to an acceptor               |
| Partial (solid / dashed), partial (double dashed)   | Fractional 1.5 order and the indicated line pattern; see semantic limits below |
| Bold double                                         | Bold primary line and ordinary secondary line                                  |
| Crossed double                                      | Double bond with unspecified E/Z stereochemistry                               |
| Quadruple                                           | Four-line bond and quadruple order; shortcut `4`                               |

## Draw a metal complex from SMILES

Paste a SMILES into **Import → Structure** and click **Insert**. In the SMILES,
`->` and `<-` point from the donor to the metal. For example, `N->[Ag+]<-N` has
two ammonia donors. ReShiki draws these dative bonds as plain lines and keeps
the direction when you copy the SMILES.

To draw them as arrows, set **Settings → Drawing → Dative bonds** to **Arrow**.
The following actions use the saved choice.

- Structures from SMILES, names, reaction SMILES, MOL and RXN files.
- Contacts added with **Join**, **Coordinate in place…** or keyboard drawing.
- Bonds you switch to **Dative** in **Properties**, and new dative bonds sent
  from 3D Studio.

ReShiki and ChemDraw drawings keep the styles saved in them. The
**Coordination (solid)**, **Coordination (dashed)** and **Dative** tools always
draw their own style. Cleanup keeps the style of every bond.

To change the solid and arrow dative bonds already in the open drawing, click
**Apply to drawing** next to the setting. For a single bond, select it and
choose **Coordination (solid)** or **Dative** (arrow) under **Style** in
**Properties**.

Try these cobalt(III) complexes to see the difference between six individual
donors and three ligands that each bind twice.

| Complex                          | SMILES                                     |
| -------------------------------- | ------------------------------------------ |
| Hexaamminecobalt(III)            | `[Co+3](<-N)(<-N)(<-N)(<-N)(<-N)<-N`       |
| Tris(ethylenediamine)cobalt(III) | `[Co+3]123(<-NCCN->1)(<-NCCN->2)<-NCCN->3` |

On SMILES import and **Automatic** cleanup, ReShiki leaves room for metal and
donor labels and spreads bulky groups such as triphenylphosphine around the
metal. Clean the whole molecule so the ligands can move together. Check the
relative positions of different ligands before publishing. A flat arrangement
alone does not assign cis/trans, Δ/Λ or a 3D geometry.

For ferrocene, each Cp ring can supply five explicit carbon-to-iron contacts.

```text
[Fe+2]12345678(<-[cH-]9c->1c->2c->3c->49)<-[cH-]1c->5c->6c->7c->81
```

In [ferrocene](images/coordination-layout/cp-shown-erase.png), ReShiki hides
the balanced charge labels and draws one solid line from Fe to the **centroid**
of each ring, the average position of its five carbon atoms. Both rings stay
attached. For Cp⁻ and Cp\*⁻ rings, each line represents five matching dative
contacts. You can [dash a line](images/coordination-layout/cp-shown-dash.png)
or color it in one edit. The molecular graph and SMILES keep all five
individual bonds per ring.

When all the carbons of a C=C bond, an allyl anion, an isolated conjugated
diene, a pentadienyl anion or a conjugated ring donate to the same metal,
matching contacts can also draw as one line. For example, all eight carbons
of a cyclooctatetraenide ring can share a centroid. In Ni(COD)₂, each
cyclooctadiene ligand has two separate double bonds, so four lines meet
their midpoints. Selecting a line lets you change all its contacts together.

```text
[Ni]%10%11%12%13%14%15(<-C1=C->%10CCC->%11=C->%12CC1)<-C1=C->%13CCC->%14=C->%15CC1
```

For a cluster, specify which metals share each bridge. In this representation
of Cp\*₂Ru₂H₄, each of the four hydrides binds both Ru atoms. Each Cp\* ring
has its own centroid line. There is no direct Ru–Ru bond in the input.

```text
[Ru+3]1234567(<-[c-]9(C)c->1(C)c->2(C)c->3(C)c->49C)<-[H-]->[Ru+3]1234(<-[c-]9(C)c->1(C)c->2(C)c->3(C)c->49C)(<-[H-]->5)(<-[H-]->6)<-[H-]->7
```

ReShiki uses the bridges and any direct metal–metal bonds to arrange the
centres. A ring of bridges can form a polygon in the drawing even when
there are no direct bonds between the metals. When the two ends of a
ligand bind different metals, ReShiki moves the ligand as a unit. For
example, the methyl groups on opposite acetate bridges point away from
the metal–metal axis. For dense cages, check which strokes pass in front
at crossings before using the drawing.

ReShiki keeps disconnected fragments separate. A dot starts a new fragment
in SMILES, but matching ring numbers can still connect atoms across it.
If your source lists a metal and free ligands, supply the connecting bonds
in the SMILES or add them in the drawing.

Try this SMILES for Fe(acac)₃. The three chelate rings are arranged 120° apart
with their methyl groups pointing outwards. Import hides the metal and donor
charge labels for this complex and for ferrocene.

```text
[Fe+3]123(<-O=C(C)C=C(C)[O-]->1)(<-O=C(C)C=C(C)[O-]->2)<-O=C(C)C=C(C)[O-]->3
```

| Solid line (default)                                                                  | Arrow                                                                                                         |
| ------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| ![Fe(acac)₃ with six solid Fe–O contacts](images/coordination-layout/acac3-after.png) | ![The same complex with arrows from the six oxygen donors to Fe](images/coordination-layout/acac3-arrows.png) |

For neutral chelates, the metal charge must balance the negative charges on
the coordinating N, O, S or P atoms or on a carbon that binds alongside one
of these donors. A grouped Cp⁻ ring, an allyl or pentadienyl anion, a bound
terminal halide or a hydride can also contribute to the balance. This lets
titanocene dichloride display both Cl labels without charge marks. In a
bridged dimer each shared anion counts once. This includes hydrides,
halides, oxides, sulfides, hydroxides, hydrosulfides, alkoxides and
thiolates. Counterions and charged substituents keep their labels. A
charged complex such as ferrocenium keeps its metal and ring charges.

In terminal and bridging carbonyls and in isocyanides, ReShiki labels the carbon and
hides the paired charges of `[C-]#[O+]` and `C[N+]#[C-]` when the carbon
donates to the metal. Cyanide keeps its negative charge. Bound N=C=S and
N=C=O groups show the middle carbon so both double bonds are visible.
The **Dative bonds** setting controls the line style independently.

To restore the labels, click the blank canvas with the selection tool, open
**Properties → Labels & chemistry → Atom labels & numbering…** and check
**Show charge labels**. Cleanup keeps your choice, and the formal charges in the
SMILES never change.

The **j** shortcut creates a native multi-center attachment, which has
different [exchange limits](generic-structures.md).

## Preserve a metal configuration

Use a numbered `@SP`, `@TB` or `@OH` tag with all four, five or six neighbors
connected explicitly. For example, compare `Cl[Pt@SP1](Cl)(<-[NH3])<-[NH3]`
with `Cl[Pt@SP2](Cl)(<-[NH3])<-[NH3]`. A hydride ligand needs its own
`[H]` atom and bond. ReShiki warns when a configuration is incomplete or
when the flat drawing cannot show the assigned geometry clearly.

Save as native `.rsk` or stereochemical SMILES to keep the assignment.
The SMILES number can change when the order of the neighbors changes.
CDXML and CDX omit the numbered configuration and show a warning.
ReShiki stops MOL, RXN and InChI export if it would lose the assignment.
This also applies when ReShiki recognizes a configuration from 3D coordinates
in a MOL file. Save the imported structure as `.rsk` or stereochemical SMILES
to keep that configuration.

## Show a coordination bond as a solid line

Draw a single P–Lu bond, select the bond, and check **Dative · P → Lu** in **Properties**. The line stays solid, unless **Settings → Drawing → Dative bonds** is set to **Arrow**, and the phosphine keeps its three covalent bonds. Leave **Dative** unchecked on the Lu–O single bonds of alkoxide ligands. You can now clean up the drawing. Use **Undo** to step back through the edits.

For repeated contacts, choose **Coordination (solid)** in the bond palette. With one recognized coordination metal the other atom is the donor, even if you draw from the metal. Otherwise the first atom is the donor. In 3D Studio, select the two bonded atoms with Shift and use **Dative** under **Build → Selection**.

When you attach **PMe₃** to a metal in Studio, the phosphorus donates to the metal. For a molecular file with a single P–metal bond and three other single bonds at neutral phosphorus, **Send to 2D** offers a choice. **Use dative** changes the listed contacts in Studio and keeps the hydrogen count in the drawing. One **Undo** in Studio restores all those single bonds. **Keep single** leaves the contacts as entered and lets the drawing infer hydrogens from the covalent bonds. Use **Cancel** to review individual contacts under **Build → Selection**.

When Studio builds a model from a flat drawing, an ordinary single bond between a phosphine and a metal can add an extra hydrogen to phosphorus. Checking **Dative** removes that inferred hydrogen in the same edit. **Undo** restores both the bond and the hydrogen. Studio keeps hydrogens you drew or specified, protected hydrogens and those from a previously saved model. If you already have a model, check the hydrogens before saving.

## Workflow

- Choose a palette tool, then use its contextual preset menu for the full set. Drag to see the actual bond style before release. Existing carbon-chain growth and attachment still work.
- Click an existing bond to apply a style. Repeated clicks with a matching solid/hashed/hollow wedge, parallel hash, bold, dative or coordination tool reverse its endpoints. Ordinary single/double/triple bonds retain their order cycle; aromatic edges follow the appearance rules below.
- On the first conversion of a plain single bond to a solid, hashed or hollow wedge, the narrow end starts at the sole plausible stereocenter: an endpoint without multiple bonds that can have four substituents (including attached or implicit H, with a simple P/S extension), or a nonterminal endpoint opposite a terminal atom. If both endpoints or neither qualify, the existing direction stays. Clicking the matching wedge again still reverses it. Aromatic, dative and retained projection bonds keep their existing direction rules; drag previews use the same endpoint choice as the committed edit.
- With Select (`V`), click a bond's middle to select both endpoint atoms. Properties applies bond edits to edges whose two endpoints are selected. A larger selection can style multiple bonds together; mixed presets are indicated.
- Double and partial bonds offer Automatic, Centered, Left and Right second-line placement. For explicit Left/Right placement, reversing an edge or reflecting the drawing adjusts its relative side.
- Automatic double bonds point into their ring. A fusion double prefers the incident ring with more other double or aromatic bonds, then a six-membered ring on a tie. Substituted chain doubles offset toward an attached ring or, when no attached ring selects a side, the side with more substituent bonds. Equal counts then place the second line on the negative-cross-product side of the bond's stored start-to-end direction, using drawing coordinates with y increasing downward; CDXML retains its B-to-E direction. Unlabeled terminal carbons such as =CH₂ follow the substituent-side rule; terminal heteroatom doubles such as C=O remain centered. The chain tie and terminal-carbon rules follow ChemDraw 26.1's ACS Document 1996 style. **Center chain double bonds** in Document Style restores centered chain placement. Explicit positions remain available.
- Offset inner lines shorten at each adjoining angle bisector, with the established minimum setback retained for five- and six-membered rings. Small rings receive more shortening; an end without a neighbour on the offset side receives none. Drawing, crossings, arrow attachments and SVG/PNG/PDF exports share this geometry. Tilted 3D rings retain their existing face selection and polygon clipping.
- Enter a hex color and press Enter or Color. Colors, line placement and aromatic projection styles do not change molecular identity. Chemical order/stereochemical changes invalidate chemistry so Check recomputes it.
- Hydrogen bonds must start at an existing explicit H with a covalent bond to another atom, and end at N, O, F or S with nonpositive formal charge. Unsupported endpoints leave the drawing unchanged. The interaction does not increase the hydrogen atom's valence.
- Drawing, restyling and direction changes are undoable. Save `.rsk` to retain the complete state.

### Aromatic ring appearance

On an aromatic edge, solid/hashed/hollow wedges, bold, parallel hashes and wavy styles preserve the aromatic bond order. They depict the ring's projection without assigning tetrahedral stereochemistry. The aromatic circle or partial inner curve remains visible, including after a 3D tilt. Clicking the same wedge again reverses its direction; Single restores a plain edge while keeping the ring aromatic. Explicit Double/Triple and coordination presets still change the bond order.

This behavior is shared by bond clicks, drag previews, committed drags and Properties, with Undo/Redo. Native files and SVG/PNG/PDF retain the appearance. CDXML/CDX preserve aromatic bold edges and solid wedges, bold double bonds and supported Haworth projections.

CDXML/CDX also preserve single-bond projection wedges and hashes that point
their narrow end at a centre with a numbered coordination assignment. For a
centre without a stereo assignment, the same applies to coordination metals
and to other atoms with five or six neighbours. The projection retains its
appearance, but the numbered assignment is lost. Other projection styles
still require plain edges before editable file export. Ordinary single-bond
wedges retain their stereochemical meaning.

Export marks such a metal with ChemDraw's no-stereocentre flag (`AS="N"`). On import, a flagged metal's single-bond wedges/hashes are read without tetrahedral stereo and become projections, as do metal wedges that specify no tetrahedral centre (for example at a six-coordinate metal). Unflagged wedges at a four-coordinate metal keep their tetrahedral meaning.

### Checking and redrawing stereochemistry

**Check drawing** reports stereobonds with no effect or a probably reversed narrow end, ambiguous wedge geometry, conflicting wedges, and undefined stereocentres or stereogenic double bonds. The notices select the affected atoms and bonds. Until the drawing changes, the **Check drawing** button shows how many there are, also after you switch tabs and back. Clicking it opens the list, which scrolls when it is long. Click a notice there or in **Stereochemistry** to select that item again; its atoms blink on the canvas, and the view moves to them if they are off screen. **Check again** in the list runs the check again. **Reverse** fixes the probably reversed bonds in one Undo step. Explicitly unknown stereochemistry, such as a wavy bond, is excluded from the undefined count.

Enable **IUPAC style notes in Check drawing** in Stereochemistry for optional advice about bonds between stereocentres, mixed hash styles, alternate-only depictions, wavy bonds beside alkenes, re-entrant ring atoms and T-shaped geometry. This preference starts off and does not alter how bonds are interpreted.

**Redraw stereo bonds**, available in the selection context menu, command palette and stereo notices, lets the automatic wedge chooser place the wedges again. It acts on the molecules touched by the selection, or the whole drawing with no selection. It normalises solid/hollow/bold and hash depictions to solid or hashed wedges while retaining configuration, coordinates, colours and other bond properties. Wavy and projection bonds stay as drawn. The command is undoable.

Under **Show R/S and E/Z labels**, enable **Mark undefined stereocenters** to show muted **(?)** markers at undefined stereocentres and stereogenic double bonds. The document option starts off. Markers appear in figure exports only while visible; they are separate from chemical CIP labels. Enable **Use Ξ/ξ for undefined (IUPAC)** below it to draw **(Ξ)** instead, or **(ξ)** at a pseudoasymmetric centre, the IUPAC descriptors for unknown configuration (P-91.2.1.2.1). Generated-name notices list the specific units whose configurations are left unspecified. With **Write Ξ/ξ for unknown configuration** on in **Chemical names**, the generated name writes those units as Ξ/ξ too, for example (2Ξ,3R)-3-chlorobutan-2-ol.

## Native and chemical representation

Native document version **6** added `double_position`, `secondary_display` and per-bond RGB `color`, with defaults for older files. The app still accepts native versions 1–5. Order 4 means aromatic; version 6 added order values 0 hydrogen, 5 dative, 6 quadruple and 7 fractional 1.5. These numeric values belong to ReShiki's file format, not chemical bond-order notation.

Cleanup preserves bond appearance and restates visible tetrahedral stereochemistry against the new coordinates. Tests remove stored atom stereochemistry and infer identity from the resulting drawing independently. Bold/hollow up depictions can become parallel hashes when a reflected or regenerated projection requires a down depiction; exact stylistic restoration is not guaranteed by two reflections. Undo restores the original style.

## CDXML exchange

The public SDK describes [bond display](https://bobhanson.github.io/IUPAC-FAIRSpec/cdx_sdk/properties/Bond_Display.htm), [secondary display](https://bobhanson.github.io/IUPAC-FAIRSpec/cdx_sdk/properties/Bond_Display2.htm), [double-line position](https://bobhanson.github.io/IUPAC-FAIRSpec/cdx_sdk/properties/Bond_DoublePosition.htm) and [order](https://bobhanson.github.io/IUPAC-FAIRSpec/cdx_sdk/properties/Bond_Order.htm). Interchange behavior is verified with saved fixtures and regression tests.

Live file exchange exposed encoding details absent from the older SDK:

- The supported external hydrogen-bond encoding is `Display="Dash" Display2="DottedHydrogen"`, with ordinary/default order. ReShiki restores its noncovalent meaning and emits that encoding.
- ReShiki writes `Order="dative"` with the donor first. Dashed coordination uses `Display="Dash"`. Import also recognizes older dashed contacts with ordinary or default order.
- **Coordination (solid)** includes a `ReShikiSolidDative` object tag in CDXML and CDX. ReShiki uses it to distinguish a solid line from an arrow on import. A program that drops the tag may show an arrow. Native drawings with a solid contact require version 62 or later.
- ReShiki marks plain double bonds with unspecified stereochemistry in generated coordination complexes with `ReShikiUnspecifiedStereo`. This lets ReShiki reopen a chelate without reading the drawn angles as E/Z assignments. Keep the native file if another editor strips these tags.
- Double-dashed partial bonds need an explicit second `Dash` display when exported.
- Import supplies the ordinary secondary display when a bold double bond omits it.

A saved interchange gallery under `tests/fixtures/` contains 18 bonds. These cover the original 17 presets plus the donor–H covalent bond. Separate tests cover solid coordination. Tests assert styles, chemical orders, selected line patterns and hydrogen valence after import. Atom association must be unambiguous; an incomplete or ambiguous fragment parse cancels import rather than attaching styles to the wrong atoms.

## Verification and limits

**74 Rust tests and 23 Python tests pass**, alongside formatting and Clippy. Added coverage includes all presets through native and CDXML round trips; cleanup; visible tetrahedral identity; reflection; manual line position; SVG/PNG colors; PDF generation; selected-bond history; hydrogen valence; dative MOL round trips; and rejection of lossy molecular exports.

Desktop checks drew and reversed a hollow wedge, changed a selected double bond's side and color, exercised Undo/Redo, and saved native version 6. The interchange gallery was visually inspected after save/reopen. Local QA files are under ignored `artifacts/bond-qa-20260920/`.

The rebuilt standalone bundle passed signature verification and its engine check from `/tmp` with `RESHIKI_ROOT=/nonexistent`. Its bundled worker imported the interchange fixture as 35 atoms and 18 bonds with formula `C26H75Cu2N3ORe2+4`. The packaged desktop app opened that file, saved it as native version 6, reopened the styled native review drawing and successfully checked its chemistry. The review drawing includes one additional hollow-wedge bond; its long formula now fits the Properties panel, and the saved red color/right-side double-line controls reappear on selection.

Remaining boundaries:

- ReShiki currently stores these as fractional 1.5 bonds. It does **not** implement the full tautomer/query or delocalized-resonance behavior associated with those tools. The ordinary aromatic-ring workflow remains separate.
- Hydrogen endpoint validation is a local heuristic, not comprehensive hydrogen-bond perception. It does not create an explicit H automatically or assess geometry/interaction energy.
- SMILES export rejects hydrogen and fractional bonds; InChI also rejects dative and quadruple bonds. MOL export rejects hydrogen, fractional and quadruple bonds. Dative MOL exchange is tested. Native and drawing exports retain the supported styles; molecular formats do not retain all drawing appearance.
- Query/multiorder bonds, multicenter attachments, full metal/non-tetrahedral stereochemistry and perspective tools remain incomplete or absent. The subsequent [chain tools update](chain-tools.md) adds straight/snaking drags and fixed-angle/length controls.
- Unusual aromatic systems, dense metal complexes, source-specific CDXML attributes and broad chemical equivalence require additional differential fixtures. The gallery is a feature sample, not exhaustive chemical validation.

See the broader [feature-gap audit](feature-status.md) for the remaining workspace and chemistry features.

The Style palette now offers **All selected**, **Text**, and **Bonds** color scopes. Choose Bonds to recolor selected bond strokes while retaining label colors, or All selected to recolor the complete selected drawing. Click a bond’s middle to select both endpoints; Shift-click adds more. The selection summary explicitly counts selected bonds.

Clicking an existing double bond with the matching double-bond tool cycles centered, left and right placement. Its order, chemical identity and color stay unchanged. Hovering or selecting a bond supports 1/2/3 for single/double/triple; repeated 2 also cycles line position. Each change is one Undo step.
