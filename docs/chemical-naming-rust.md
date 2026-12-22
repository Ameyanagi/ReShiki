# Chemical names

Chemical names turns a name into an editable structure and gives a molecule its
systematic name. The default parser runs on your computer without an internet
connection or Java. An optional PubChem lookup can resolve common names outside
the local parser's vocabulary, after you confirm that the name may be sent.

## Use it

### Insert a structure from a name

1. Open **Import**, choose **Name** and type a name such as `ethanol`.
2. Choose **Insert**. **Add name below** is on at first and adds the name as a
   caption below the structure; turn it off to insert only the structure. Undo
   removes both, and Redo restores both.
3. Optional: choose **Preview** to check the structure first. Drag atoms to
   arrange the layout, or edit the **SMILES** and choose **Apply**. **Reset**
   restores the parsed structure.

**Cancel** stops a pending import. Editing the name or switching back to
**Structure** cancels it too. If you change the chemistry in the preview, the
typed name no longer matches, so ReShiki inserts the structure without it.
Apply SMILES edits before you insert.

**Peptide sequence** reads the input as one-letter amino-acid codes; online
lookup is unavailable in this mode. When a
name needed an assumption, such as L residues in a peptide or an ignored
rotation sign, the dock states it after inserting; **Details** lists it too.

### Look up a common name online

1. Enter the complete name under **Import → Name**. If local parsing cannot
   resolve it, choose **Look up online…**.
2. Review the name and provider in **Send this name to PubChem?**. Choose
   **Send name** to contact `pubchem.ncbi.nlm.nih.gov` (NCBI), or **Cancel** to
   stay offline. This sends the entered name, not your drawing. Every lookup
   requires a new confirmation; local parsing never starts an online request.
3. Review the returned structure and PubChem CID in the preview, then choose
   **Insert**. Lookup alone does not change the drawing or Undo history.

Changing the name or choosing **Cancel** stops a pending lookup. Multiple
compound matches are rejected rather than choosing one silently. Salt and
mixture results retain their components and are rejected by the existing
single-molecule import limit; they are not converted to a free base.
If PubChem is unavailable, local parsing and SMILES import remain available.
The same confirmation flow is available in the Chemical names inspector.

### Show a molecule's name

1. Right-click a molecule and choose **Show chemical name**. The name appears
   in bold, centered below the molecule; for ethanol it is `ethanol`.
2. Choose **Hide chemical name** in the same menu to remove it.

The name is the first line of the molecule's property caption: **Show
chemical name** is the same as **Show properties › Name**, and the **Identity** section also offers **Generate** followed by **Add name below**. Add Mol. Wt. or Exact Mass
from the same list and they appear below the name, in one caption that moves
with the molecule. Show and Hide are each one Undo step. The clicked molecule
is named even when other molecules are selected or grouped with it.

The automatic name is generated locally, so the line shows `–` for a moment
first, and stays `–` when the structure cannot be named (the status bar says
why). When the structure changes, the name is generated again and written into
the same Undo step as the edit.

To use your own name, such as `Compound 3a`:

- type it in the **Name** field under **Properties → Identity → Name options** and
  press Return. The field's placeholder shows the automatic name; or
- double-click the name on the canvas. The name line opens selected; type the
  new name and press ⌘Return (Ctrl+Enter), or click elsewhere.

Both change the same name, and the caption stays linked. Choose ↺ beside the
field, or clear the name, to go back to the automatic name. A custom name stays
when the structure changes; the panel then notes "Structure changed since you
named it." Editing a property line instead (Mol. Wt. and below) turns the
caption into ordinary text. The molecule keeps a custom name when its caption
becomes ordinary text, is deleted, or loses its last row, and shows it again
with the **Name** row.

A long name wraps under its molecule, as **Show chemical name** did before the
name joined the caption. The property lines below it stay on one line each.

A salt's ions are separate molecules, so **Show chemical name** on a salt
places one name caption under all of its ions instead, as before. That caption,
and name captions in older drawings, are removed when the chemistry changes;
editing or dragging one turns it into ordinary text that stays.

CDXML and CDX save the name line as plain text of its own, just above the
property lines, which stay linked so ChemDraw keeps them up to date. ChemDraw
has no linked chemical name it keeps: its CDX documentation lists one, but
ChemDraw 26 stops updating linked text that includes it. `.rsk` files keep the
whole caption linked; drawings with a name line or a custom name are saved as
document version 39.

To see or copy a name without placing it, select one whole molecule and choose
**Generate selected name** in **Import → Name → Details** or in the
[Chemical names inspector](#chemical-names-inspector). Then choose **Copy name**
or **Insert caption**.

### Curated offline aliases

1. In **Import → Name**, type a name and open **▸ Details**. If Details is
   already open, choose **Resolve name**.
2. **Aliases** lists other names for the same structure. Hover over a name to see its source.
3. Choose **Copy** to copy an alias, or **Use below** to use it as the caption of
   the next insertion. **Use original name below** switches back to the typed
   name.
4. To name a drawn molecule, select it and choose **Generate selected name** in
   the same Details area. Use **Copy name**, **Copy formatted name** or **Insert caption**.

Opening Details does not open the preview or insert anything. Changing the
typed name clears the alias choice. An alias caption replaces the molecule's
existing name caption instead of adding a second one.

### Chemical names inspector

Right-click a molecule and choose **Chemical names…**. ReShiki selects that
molecule and opens the **Chemical names** inspector. **Structure → name** appears first when a structure is selected.

- **NAME → STRUCTURE**: enter a name and choose **Parse name**. Drag atoms in
  the preview to arrange the layout, or edit its SMILES and choose **Update**;
  **Restore** returns to the parsed structure. If the result has warnings,
  check **I reviewed these warnings and the structure**. Choose **Insert** to
  add the editable structure. It is inserted without a name caption.
  **Peptide sequence** explicitly reads one-letter amino-acid codes, with the
  N terminus on the left; both `AGF` and `A G F` become `Ala-Gly-Phe`.
- **STRUCTURE → NAME**: choose **Generate selected name**, then **Copy name** or
  **Insert caption**. A tag under the generated name gives its
  [preferred IUPAC name status](#preferred-iupac-name-status). Curated aliases
  for the molecule appear below the generated name.

Changing the selection returns to **Properties**. **Import** opens the Import tab.

## Limits

- Local naming supports one [AND or OR group](atom-labels.md#enhanced-stereo-groups)
  covering all tetrahedral stereocentres of a molecule. Try `(rac)-lactic acid`
  or `rel-(2R,3R)-3-chlorobutan-2-ol`. A verified name uses `rac-` for the
  racemate or `rel-` for relative configuration. Renumbering the group or
  inverting all its centres together preserves the assignment.
- Mixed groups, partial assignments, unspecified or axial stereochemistry
  within grouped structures, ambiguous names, radicals, polymers and queries
  are rejected with a reason. A rejected name leaves the drawing and Undo
  history unchanged.
- Local name input accepts salts and mixtures. All components are verified,
  previewed left to right without overlap and inserted as separate fragments.
  Components with positive net charge come first; other relative order is
  preserved. **Add name below** is unchecked and disabled for these results;
  insertion explains that the caption is omitted for salts and mixtures.
  OPSIN's protonation choices are kept, so a hydrochloride is the neutral base
  plus HCl. Online lookup still accepts one connected molecule only.
- Optical rotation signs are never used to infer R/S. A name such as
  `(S)-(+)-ibuprofen` is accepted only when its only parser warnings concern
  optical rotation, it contains explicit CIP descriptors, and native stereo
  perception finds no unspecified stereogenic atoms, ring cis/trans pairs or
  double bonds. A warning
  identifies the ignored sign and the descriptors used. Sign-only names remain rejected, apart from the verified
  retained name `(+)-lactic acid`, which reads as
  `(2S)-2-hydroxypropanoic acid`. Contradictions between a catalogue rotation
  sign and CIP descriptors cannot be detected.
  The native completeness check remains conservative for cumulated double
  bonds: signed cumulene names are rejected when it cannot certify their
  stereo, including some achiral axes. Unsigned names keep their previous
  behavior; this does not add an axial-stereo perception algorithm.
- Peptide symbols and glycan symbols are expanded only when the complete input
  belongs to the supported notation. **Read as …** shows the expanded input
  in the preview and Import Details. The original text remains the title and
  caption; explicit one-letter peptide mode uses its translated three-letter
  sequence as the title. Expansion never supplies a generated systematic name
  or a curated alias. Side-chain peptide protection is outside this grammar.
- Generated names cover one complete molecule or a charge-balanced salt: chains, rings, ring
  assemblies, spiro, bridged and fused ring systems, with charges and R/S and
  E/Z stereo, supported mono-/diradicals, and parenthesised isotope descriptors.
  Binary salts name the cations before the anions, including repeated ions.
  Mixtures, net-charged sets, neutral components mixed with ions and a few stereo,
  charge and ring states that the name could misdescribe give an error
  instead of a name.
- Generated names are systematic. They are not always the preferred IUPAC name.
- The alias catalog matches the exact structure, so stereo, charge and
  isotopes count. The list appears only for a matching catalog entry.
- Other formats keep a caption's text but not its link to the molecule.

## Implementation notes

### Name to structure

The Rust OPSIN port handles supported systematic and retained names, including
substituted functional groups, bicyclic/spiro systems, heterocycles, phane
(cyclophane) names such as `1,4(1,4)-dibenzenacyclohexaphane`, supported
absolute R/S and E/Z stereo, isotopes and formal charge. It follows unreleased
OPSIN main at commit `42e87ac6` rather than the 2.9.0 release; the
[commit ledger](https://github.com/Ameyanagi/nazuchem/blob/main/crates/nazuchem-n2s/PORTING.md#upstream-commits-after-290) lists
what changed. The editor accepts a graph with at most 512 atoms across all
components. ReShiki verifies the editable graph before inserting it. The
specific retained name `(+)-lactic acid` is normalized
locally to `(2S)-2-hydroxypropanoic acid`, using
[ChEBI:422](https://www.ebi.ac.uk/chebi/CHEBI:422), then parsed and checked
against its explicit S graph. The parser result identifies this retained-name
source. This is an exact retained-name mapping, not a general
sign-to-configuration rule. Other optical-rotation names use the warning and stereo-completeness gate described above. Names
without rotation signs retain their ordinary unspecified-stereo behavior.
The original `(+)-lactic acid` input can be used for **Add name below**, while
naming its structure returns the verified
`(2S)-2-hydroxypropanoic acid`. Older screenshots that show this name rejected
predate this change. Changing the input or drawing invalidates pending or
outdated results.

### Peptide and glycan notation

The shared pre-parser runs before the same OPSIN request/reply adapter on both
desktop and browser. It accepts case-sensitive three-letter sequences using
the 20 standard amino acids and `Orn`, `Cit`, `Nle`, `Nva`, `Hse`, `Hcy`, `Aib`,
`Hyp`, `Sar` and `Glp`. Chiral residues default to L; each residue may explicitly
use D or L. Gly, Sar and Aib are achiral and reject configuration prefixes.
`Hyp` uses OPSIN's trans-4-hydroxyproline configuration. DL residues are rejected
with an explanation because their racemic CX layer cannot be retained in an
editable preview. These defaults follow
[IUPAC peptide symbolism](https://iupac.qmul.ac.uk/AminoAcid/A1819.html).

N-terminal `H-` leaves the amine unprotected. `Ac`, `Boc`, `Fmoc`, `Z`/`Cbz`,
`Tos`, `For` and `PhCO` expand respectively to `N-acetyl-`,
`N-(tert-butoxycarbonyl)-`, `N-[(9H-fluoren-9-yl)methoxycarbonyl]-`,
`N-(benzyloxycarbonyl)-`, `N-tosyl-`, `N-formyl-` and `N-benzoyl-`.
C-terminal `OH` leaves the acid, `OMe`, `OEt`, `OBzl` and `OBut` use methyl,
ethyl, benzyl and tert-butyl esters, and `NH2` uses the amino-acid amide.
Asp/Glu terminal esters specify position 1 and their terminal amides use
`alpha-asparagine`/`alpha-glutamine`, preserving the side-chain acid.
For example, `Boc-Ala-D-Phe-Gly-OMe` reads as
`N-(tert-butoxycarbonyl)-L-alanyl-D-phenylalanyl-glycine methyl ester`.
Head-to-tail cycles use OPSIN's all-acyl form, e.g.
`cyclo(L-valyl-L-ornithyl-L-leucyl-D-phenylalanyl-L-prolyl)`.
One-letter mode accepts only the 20 standard codes (also in lowercase);
ambiguous or unsupported letters are reported by name.

Glycan symbols follow [IUPAC 2-Carb-38](https://iupac.qmul.ac.uk/2carb/38.html):
`Glc`, `Gal`, `Man`, `Fru`, `Rib`, `dRib`, `Xyl`, `Fuc`, `Rha`, `GlcNAc`,
`GalNAc`, `GlcA` and `Neu5Ac`. Extended notation supplies anomer, D/L and p/f
ring size; condensed notation places the anomer in the linkage and assumes D
and pyranose, except Fuc defaults to L. Rha defaults to D under this rule.
Explicit D-/L- prefixes and p/f suffixes override condensed defaults. Alpha and
beta accept `a`/`b`, `alpha`/`beta` and `α`/`β`; linkages accept `-`, `->` and
`→`, with branches in square brackets. `Glc(a1-2b)Fruf` is supported.
Only applied assumptions and unspecified anomers are listed as warnings.
Neu5Ac supports pyranose; its furanose form cannot close through the absent
5-hydroxyl group and is rejected explicitly.

Examples of the exact OPSIN expansions are:

| Symbols                  | Expanded input                                                                                             |
| ------------------------ | ---------------------------------------------------------------------------------------------------------- |
| `Gal(b1-4)GlcNAc`        | `beta-D-galactopyranosyl-(1->4)-2-acetamido-2-deoxy-D-glucopyranose`                                       |
| `a-D-Glcp-(1->4)-D-Glcp` | `alpha-D-glucopyranosyl-(1->4)-D-glucopyranose`                                                            |
| `Glc(a1-2b)Fruf`         | `alpha-D-glucopyranosyl-(1->2)-beta-D-fructofuranose`                                                      |
| `GlcA(a1-4)Glc`          | `(alpha-D-glucopyranosyluronic acid)-(1->4)-D-glucopyranose`                                               |
| `Neu5Ac(a2-3)Gal`        | `(5-acetamido-3,5-dideoxy-D-glycero-alpha-D-galacto-non-2-ulopyranosylonic acid)-(2->3)-D-galactopyranose` |

### Structure to name

Abbreviated groups are expanded for naming. Showing an already named molecule
reuses its caption. Names come from `nazuchem-s2n` in the external
[nazuchem repository](https://github.com/Ameyanagi/nazuchem), which began as a Rust port of
[openclatura](https://github.com/lamalab-org/openclatura) 0.4.3 by lamalab-org
(MIT license; commit `90dc5bcb`), extended in ReShiki. Its source, rule tables
and per-file provenance now live in that repository, at the nazuchem revision
pinned in `Cargo.toml`. `nazuchem-kernel` supplies the
RDKit-derived SMILES parsing, kekulization, ring perception, stereo perception
and CIP labeler, including r/s. The dependency retains complete upstream
notices and license texts; ReShiki's retained attribution records are in
`licenses/openclatura/` and `NOTICE`.

The port names molecular graphs of up to 512 atoms: chains, monocycles,
heterocycles, ring assemblies, spiro systems, von Baeyer (bicyclo, tricyclo)
systems and fused ring systems, including retained names such as `naphthalene`
or `1H-indole`, fusion names such as `pyrazolo[3,4-d]pyrimidine`, hydro
prefixes, indicated hydrogen and bridged fused parents. It covers functional
groups, charges and ions, and R/S, r/s and E/Z. It also names:

- charge-balanced salts, cations before anions with multiplying prefixes
  (`sodium acetate`, `disodium sulfate`), checked against the whole
  disconnected graph.
- neutral mono- and diradicals on chains, monocycles and simple heteroatom or
  acyl centres with P-71 names (`propan-2-yl`, `phenoxyl`, `methanaminyl`).
  Only the generation check parses radicals; Import → Name does not.
- radical ions with the descriptive RC-85.1 form (`benzene radical cation`)
  when one charge and one unpaired electron sit on the same atom or on the
  two ends of a broken π bond. The recovered neutral name is the one checked,
  and the name is marked not preferred.
- isotopically substituted structures with parenthesised nuclide descriptors
  (`(2H3)methanol`, P-82), marked preference-unverified. The CLI option
  `--isotope-style boughton` gives `methanol-d4` instead, marked not preferred.
  Captions show mass numbers as superscripts and counts as subscripts.

It declines mixtures, neutral components mixed with ions, isotope positions on
branches or repeated suffix atoms, isotope-labelled radicals, and the cases
where upstream's own name would describe another
structure: nitrogen and ring lone-pair stereocentres, some ring stereo, r/s on
von Baeyer parents, and some charge, hydrogen and localized pi states. Each
such place is marked `Upstream divergence` in the source. The text matches
openclatura 0.4.3 exactly for 98.6% of the test corpus; the
[structure-to-name harness](structure-to-name-harness.md) has the numbers.

The worker generates the name, a second worker parses it with the OPSIN Rust
port, and the name appears only when that parse gives the same graph, charge
and specified stereo. Otherwise you see an error and no name. Generation runs
under the same worker limits as parsing, so a very large ring system can time
out. Comprehensive IUPAC coverage is not claimed. Unspecified stereo remains
unspecified.

Cyclic phanes can also have an alternative name, such as
`1,4(1,3)-dibenzenacyclohexaphane`. This first implementation supports benzene,
pyridine, furan and thiophene amplificants joined by saturated carbon, O, S or
NH linkers, when collapsing the amplificants leaves one simple ring of at least
six nodes and no amplificant is attached through adjacent atoms (that makes a
fused system, P-52.2.5.2.1). It declines
substituents, charges, isotopes, stereo, unsaturated linkers and additional ring
topology. Each alternative is independently parsed by strict OPSIN and appears
only if it reconstructs the exact graph. The inspector offers a Copy button,
and `name --json` includes the names in `value.alternatives`. If ordinary naming
fails, a qualifying phane name can supply the main name instead. A cyclophane
needs at least six nodes, two or more rings and a mancude ring, and its
preferred IUPAC name is a phane name (P-52.2.5.1, P-52.2.5.2). An ordinary name
with a phane alternative is therefore marked not preferred, and the phane name
itself is marked unverified until its numbering is checked. Phane names are
separate from curated aliases.

### Preferred IUPAC name status

Every generated name carries a status that says how it relates to the
preferred IUPAC name (PIN) of the IUPAC 2013 recommendations. The Names
inspector shows it as a tag under the name, with the reason on hover. Copy
name and Insert caption use the name text alone.

| Tag                                           | Meaning                                                                                       |
| --------------------------------------------- | --------------------------------------------------------------------------------------------- |
| Preferred IUPAC name                          | The name's path is in an audited family, and no rule on it departs from the PIN rules.        |
| Systematic name, not the preferred IUPAC name | The name is correct but uses a form the PIN rules do not, such as `acetaldehyde hydrazone`.   |
| Systematic name, preference not verified      | The name took a path whose PIN choice has not been checked, such as an OPSIN-numbered fusion. |

A name is preferred only with positive evidence. Every name starts as
unverified (`unaudited_path`); the top-level naming path certifies it after the
anion, phane, ring-assembly, multiplicative and skeletal-replacement checks find
no departure, and only when every parent unit it rendered belongs to an audited
family: acyclic chains and monocycles without skeletal replacement, retained
parents, systematic fusion parents, ring assemblies, bicycles and spiro
systems of monocycles. Shortcut paths certify only audited cases: hydrides of
B, Si, Ge, Sn, Pb, P, As, Sb and Bi with organyl ligands, esters of inorganic
oxoacids with alcohol-derived groups, single-linkage carboxylic anhydrides
(O bridge, or symmetric chalcogen and peroxy bridges), boronic acids and
monatomic cations within a salt. The engine marks a departure where it makes
the choice, so the name text is unchanged. A naming attempt it discards leaves
no mark. Reasons for a name that is not the PIN:

| Reason                            | Example the engine writes                                                                       | Preferred form                                                                               |
| --------------------------------- | ----------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------- |
| `sulfonyl_prefix`                 | `N-methyltosylamino`, `(methylsulfinyl)amino`                                                   | `N,4-dimethylbenzene-1-sulfonamido`, `methanesulfinamido`                                    |
| `amino_prefix`                    | `3-methylguanidino`                                                                             | `(N-methylcarbamimidoyl)amino`                                                               |
| `functional_class`                | `acetaldehyde hydrazone`, `(S)-ethyl methyl sulfoxide`, `diphenyl selenotelluroperoxide`        | `ethylidenehydrazine`, `(S)-(methanesulfinyl)ethane`, `[(phenylselanyl)tellanyl]benzene`     |
| `hydride_parent`                  | `chloro(methyl)azane`, `1,2-dimethyldisulfane`, `ethoxy(methyl)sulfane`                         | `methylhypochlorous amide`, `(methyldisulfanyl)methane`, `[(methylsulfanyl)oxy]ethane`       |
| `unretained_parent`               | `N-methylethanediamide`, `hydroxyformyl chloride`                                               | `N1-methyloxamide`, `carbonochloridic acid`                                                  |
| `diamide_locants`                 | `N,N'-diethylpropanediamide`, `N-methylbutanediamide`                                           | `N1,N3-diethylpropanediamide`, `N1-methylbutanediamide`                                      |
| `fusion_component`                | `azuleno[4,5-c]isoxazole`, `benzo[d]isothiazole`                                                | `azuleno[4,5-c][1,2]oxazole`, `1,2-benzothiazole`                                            |
| `unregistered_retained_component` | `12H-naphtho[2,1-b][1]benzothiopyran`                                                           | `12H-benzo[a]thioxanthene` (P-25.3.2.4; P-25.2.1, Table 2.8)                                 |
| `multiplicative`                  | `phenoxybenzene`, `(benzenesulfinyl)benzene`, `benzylbenzene`                                   | `1,1'-oxydibenzene`, `1,1'-sulfinyldibenzene`, `1,1'-methylenedibenzene`                     |
| `acyl_prefix`                     | `4-(cyclohexylcarbonyl)benzoic acid`, `(dimethyloxophosphanyl)`, `(methyloxophosphanyl)methane` | `4-(cyclohexanecarbonyl)benzoic acid`, `dimethylphosphinoyl`, `dimethyl-lambda5-phosphanone` |
| `ring_assembly`                   | `2-(pyridin-2-yl)pyridine`, `cyclopropylcyclopropane`, `4-phenylphenol`                         | `2,2'-bipyridine`, `1,1'-bi(cyclopropane)`, `[1,1'-biphenyl]-4-ol`                           |
| `von_baeyer_fusion_fallback`      | `17-azapentacyclo[10.7.1.1^{3,6}.0^{10,21}.0^{16,20}]henicosa-...-decaene`                      | `7H-indeno[7',1':5,6,7]cycloocta[1,2,3-de]quinoline`                                         |

Reasons for an unverified name: `ionic_suffix_order` (the order of skeletal
`-ide` and characteristic `-aminium` is unsettled between P-70.3.3.2.2 and
P-74.1.2; for example, `1-cyanopropan-1-id-3-aminium`), `salt_ion_order` (a
salt whose ions of one sign carry stereo or isotope descriptors or spellings
that the P-14.5 letters-then-locants order does not cover yet, so the ions keep
their plain character order), `opsin_fusion_layout` (fusion numbering chosen
for OPSIN compatibility), `fusion_multiparent` (a base fusion component cited
with two identical attached components, which may need a multiparent name
under P-25.3.7.1), `hydro_prefix_locants` (locanted hydro prefixes for a
completely hydrogenated polycyclic parent, P-31.2.3.3.2), `cation_prefix`
(`ammonio`, where the need for `azaniumyl` under P-73.6 has not been verified),
`cation_parent` (every cationic centre cited in a prefix, as in
`(1-methylpyridin-1-ium-4-yl)methanol`; a cation is senior to neutral classes
under P-41, so the PIN takes a cationic parent),
`bridged_fused_parent`, `spiro_hydrogen` (the completed spiro parent’s indicated,
added or hydro hydrogen state and suffix composition have not been verified),
`unaudited_path` (a naming path not audited against P-10/P-12),
`unaudited_parent` (porphyrin, corrin, gonane; von Baeyer polycycles
of three or more rings; skeletal-replacement chains, monocycles and fusion
hydrides; acyclic paths with at least four skeletal heterounits under P-51.4.1
and P-15.4.3.2; spiro compounds of identical components, which take spirobi
names under P-24.3), `substituted_retained_parent` (substituted acetaldehyde),
`atom_order` (bridged fused ketones whose added hydrogen depends
on input atom order), `lambda_parent_hydrogen` (indicated or added hydrogen on a
λ heteroatom ring was not derived from the complete expanded-valence parent,
so its hydrogen descriptors may not be preferred under P-25.7.1.1 and
λ-convention Lm-3.1–3.2), `amine_chalcogenide` (amine sulfide and similar names) and
`principal_group_tie` (equally senior principal groups, such as the chain and
ring acids of `2-(4-carboxyphenyl)acetic acid`, chosen by atom order rather than
by P-44.1). Each skeletal heteroatom counts as a heterounit, which can only
overcount; only the heteroatoms of the cited principal characteristic group are
left out of the count.

Sulfonyl and sulfinyl prefixes are named from the acid (P-65.3.2.2.2) and
enclosed although simple (P-16.5.1.4): `(methanesulfonyl)benzene`,
`4-(4-methylpiperazine-1-sulfonyl)benzoic acid`,
`3-[(methanesulfonyl)oxy]propanoic acid`,
`2-[(methanesulfonyl)sulfanyl]acetic acid`, `N-(sulfooxy)cyclohexanimine`,
and so are acyl prefixes such as `2-[(ethanethioyl)sulfanyl]acetic acid`; a
peroxy prefix encloses a complex ligand, `2-[(propan-2-yl)peroxy]acetic acid`
(P-16.5.1.1). The
`sulfonyl_prefix` mark stays where the engine still concatenates: on a nitrogen
that the PIN names as sulfonamido or sulfinamido (P-66.1.1.4.3), on an imino
nitrogen, and where another acid group in the substituent would take the acid
suffix.

Chalcogen analogues of oxo and formyl take the preferred prefixes
`sulfanylidene`, `selanylidene` and `tellanylidene` (P-64.6.1), multiplied with
`bis` (P-16.3.6), and `methanethioyl`, `methaneselenoyl` and `methanetelluroyl`
(P-66.6.3); other thioacyl groups take `-thioyl` (P-65.1.5.1):
`3-sulfanylidenebutanoic acid`, `3,5-bis(sulfanylidene)hexanoic acid`,
`4-(methanethioyl)benzoic acid`, `4-(ethanethioyl)benzoic acid`,
`4-(benzenecarbothioyl)benzoic acid`.

Oxazole and thiazole fusion prefixes cite their Hantzsch-Widman locants in
square brackets (P-25.3.2.2.3): `[1,3]oxazolo[4,5-b]pyridine`,
`[1,2]oxazolo[5,4-b]pyridine`, `[1,3]thiazolo[3,2-a]pyrimidine`. A base
component named `isoxazole` or `isothiazole`, as in `cyclopenta[c]isoxazole`,
still departs from the PIN (`[1,2]oxazole`, P-25.3.2.1.2) and is marked
`fusion_component`.

The engine names every compound substitutively. Two identical rings joined
by one `-O-`, `-S-`, `-SO-`, `-SO2-` (or Se, Te analogue) or `-CH2-` link take
a multiplicative PIN instead (P-51.3.1, P-63.2.4.2, P-63.6), so such a
molecule is marked `multiplicative`. So are two identical chains joined by one
chalcogen link when they carry a principal group or lead to a ring,
`2-[(2-hydroxy-2-oxoethyl)sulfanyl]acetic acid` for
`2,2'-sulfanediyldiacetic acid`; alkane units keep the substitutive PIN,
`ethoxyethane`, and so does an anhydride. Units that differ in substitution or
configuration keep the substitutive PIN,
`1-bromo-3-[(3-chlorophenyl)methyl]benzene`,
`1-[(2R)-butan-2-yl]-4-({4-[(2S)-butan-2-yl]phenyl}sulfanyl)benzene`
(P-45.6.2). Longer links and three or more identical parents have no mark. An
acyl group on a ring written as `(ring-yl)carbonyl` or `-carbonothioyl`, and a
P=O, As=O or Sb=O group with ligands written as `oxophosphanyl`, `oxoarsanyl`
or `oxostibanyl`, are marked `acyl_prefix` (P-65.1.7.4.2, P-67.1.4.1.1.3,
P-68.3.2.3.1).

Two or more identical ring systems joined directly by a single or double bond
form a ring assembly, whose PIN is built from the parent hydride name
(P-28.2, P-28.3, P-52.2.7.1): `2,2'-bipyridine`, `1,1'-bi(cyclopropane)`,
`1,1'-bi(cyclopentylidene)`, `[1,1'-biphenyl]-4-ol`, or a phane name for more
than six (P-28.5). The engine writes `1,1'-biphenyl` itself and names every
other assembly substitutively, so such a molecule is marked `ring_assembly`.
Ring systems compare as parent hydrides: substituents do not count, but
heteroatoms, charge and hydrogenation do, so `cyclohexylbenzene` and
`4-phenylpyridine` stay substitutive (P-28.7, P-61.2.2). Assemblies of the same
skeleton at different hydrogenation, whose PIN uses hydro prefixes or `ene`
endings such as `1,2,3,4,5,6-hexahydro-2,2'-bipyridine` for
`2-(piperidin-2-yl)pyridine` (P-31.2.3.3.5.1, P-31.1.7, P-54.3), have no mark.

Alkoxy prefixes use the retained contractions `methoxy`, `ethoxy`, `propoxy`,
`butoxy`, `phenoxy` and `tert-butoxy` (P-63.2.2.2). These are fully substitutable
except `tert-butoxy`: `1-chloro-2-(4-chlorophenoxy)benzene`. Other groups are
concatenated with `oxy`: `pentyloxy`, `cyclopropyloxy` (P-63.2.2.1.1).

Amino prefixes use the retained `anilino` for C6H5-NH-, with full substitution
(P-62.2.1.1.1), and `carbamimidoylamino` for guanidine as a prefix
(P-66.4.1.2.1.3): `2-anilinoacetic acid`, `4-(N-phenylanilino)benzoic acid`,
`2-(carbamimidoylamino)acetic acid`, `2-[carbamimidoyl(methyl)amino]acetic acid`.
`amino_prefix` stays on guanidino with substituents on its other nitrogens or
with an E/Z descriptor.
Contractions keep phenyl: `methyl phenylcarbamate`, `(phenylsulfamoyl)`.

Chains take systematic names where the retained names are only for general
nomenclature (P-65.1.1.2.2, P-66.5.1.2.3): `propanenitrile`, `butanenitrile`,
`propanedioic acid`, `butanedioic acid`, `pentanedioic acid` and
`hexanedioic acid`, not propionitrile, butyronitrile, malonic, succinic,
glutaric or adipic acid. HCN is `formonitrile` (P-66.5.1.2.1).

When double and triple bonds tie for low locants as a set, the double bonds
take the lower locants before detachable prefixes are considered (P-31.1.1.1,
P-14.4 (e)): `pent-1-en-4-yne`, `4,4-dimethylhept-1-en-6-yne`, not
pent-4-en-1-yne.

The retained PINs `formaldehyde`, `acetaldehyde` (P-66.6.1.2.1), `anisole`
(P-34.1.1.4), `oxamide` (P-66.1.1.1.2.1), `formonitrile oxide` and
`acetonitrile oxide` (P-66.5.4.1) name the unsubstituted compounds;
`2-chloroacetonitrile oxide` is substituted like acetonitrile. Substituted
anisoles such as `1-chloro-4-methoxybenzene` are preferred names (P-63.2.3).
`unretained_parent` stays on substituted methanal and methanenitrile oxide,
N-substituted ethanediamides, and formic acids, formyl halides and formamides
substituted on carbon, which are carbamic or carbonic acid derivatives
(P-65.1.8.1): the engine writes `methyl (thiophene-2-carboxamido)formate`
for methyl (thiophene-2-carbonyl)carbamate.

Amines with only methyl groups on nitrogen, sulfides and hydrodisulfides
(R-SSH) are named substitutively (P-62.2.2.1, P-63.2.5, P-63.4.2.1):
`N,N-dimethylmethanamine`, `(methylsulfanyl)methane`,
`2-methoxyethane-1-dithioperoxol`, `pyridine-2-dithioperoxol`. `hydride_parent`
stays on halogenated azanes, which are hypohalous amides (P-68.5.3), on
disulfides and mixed chalcogen chains such as `1,2-dimethyldisulfane` and
`ethoxy(methyl)sulfane` (P-63.3.1, P-63.3.2), on disulfanes bonded to oxygen
or nitrogen, and on hydrodisulfides with a phosphorus acid, which the engine
cites as a prefix.

Achiral sulfoxides are named substitutively (P-63.6), and organyl oxides and
chalcogenides of phosphanes, arsanes and stibanes take the `-one`, `-thione`,
`-selone` or `-tellone` suffix (P-68.3.2.3.1): `(methanesulfinyl)methane`,
`(methanesulfinyl)ethane` (P-14.3.4.2), `trimethyl-lambda5-phosphanone`,
`methylphosphanone`, `phenylarsanethione`. `functional_class` stays on
hydrazones and azines, whose PINs are ylidene derivatives of hydrazine
(P-68.3.1.2.2), on oxides with halide or alkoxy ligands, which are named from
the acids (P-68.3.2.3.1), on
chiral sulfoxides, whose PIN cites the descriptor before the whole name as in
`(S)-(methanesulfinyl)ethane` (P-93.3.4.1), and on mixed chalcogen peroxides
such as `dimethyl selenoperoxide` (P-63.3.2).

Prefixes are cited and numbered in alphanumerical order of their first
nonitalic Roman letter (P-14.5), so the bracketed heteroatom locants that lead
a fusion prefix do not count:
`1-(1-benzyl-3-phenyl-1H-pyrazol-4-yl)-N-[([1,2,4]triazolo[4,3-a]pyridin-3-yl)methyl]methanamine`,
`(1R,3S)-N-methyl-3-(6H-[1,2,4]triazolo[4,3-a]pyrrolo[2,3-e]pyrazin-1-yl)cyclopentanamine`,
`3-methyl-5-([1,3]oxazolo[4,5-b]pyridin-2-yl)benzoic acid`. Initial locants
and italic prefixes only break ties (P-14.5.3, P-14.5.4):
`3-([1,2]oxazolo[4,5-b]pyridin-6-yl)-2-([1,3]oxazolo[4,5-b]pyridin-6-yl)propan-1-ol`,
`1-(3-methylbutyl)-4-(pentan-2-yl)benzene`.

Enclosing marks nest in the P-16.5.4 order `{[({[( )]})]}`:
`2-[4-(2-methylpropyl)phenyl]propanoic acid`,
`2-(2-{2-[2-(2-hydroxyethoxy)ethoxy]ethoxy}ethoxy)ethan-1-ol`. Brackets that
belong to the parent name are ignored when choosing the level: fusion, von
Baeyer and spiro descriptors (`2-(bicyclo[2.2.1]heptan-2-yl)acetic acid`) and
the parentheses of indicated or added hydrogen, such as `1(2H)`.
Stereodescriptors and compound locants count as a level
(`4-[(2E)-but-2-en-1-yl]phenol`), and a mark that would sit next to one of the
same kind moves up a level (P-16.5.4.1.5). The nesting does not change the
status.

`reshiki --cli name` prints the same name, and `--json` adds the status; see
the [command-line reference](agent-cli.md#name).

### Captions

The caption is ordinary editable text with an optional association to its
complete molecule. It follows layout changes. A chemical identity change
removes an obsolete automatic caption in the same Undo step; Undo restores it.
Editing the caption text or dragging it independently detaches it, preserving
that custom text through later chemical edits. Atom maps and visual atom
numbers do not change name identity.

`.rsk` save, reopen and whole-molecule copy keep the association. Copying a
caption alone keeps plain text. Figure export and CDXML/CDX keep visible
caption text; external formats and older ReShiki readers cannot keep the
association. The optional metadata uses the existing document-version
convention, so an older reader may save the caption as ordinary text.

### Alias catalog

The bundled catalog contains 99 retained or functional-class names for 87
identities, including amino acids, explicit sugar anomers and nucleobase
tautomers, as well as `ethyl alcohol` for ethanol. Hover over an alias to see its source details. The
[complete catalog and provenance](../src/naming/catalog/README.md) record the
selected OPSIN data (MIT license) and one ChEBI equivalence (CC BY 4.0). The S,
R and unspecified lactic acid graphs have separate entries. Biochemical names
retain exact stereochemistry and tautomers; qualified names distinguish asset
tautomers that OPSIN's plain names do not reconstruct. Neither charge nor
isotope variants inherit the neutral, unlabeled alias. Reaction map labels do
not change chemical identity. Looking up aliases needs no network connection,
Java, Python or other program. **Resolve name** is disabled while parsing and
for empty input. Changing preview chemistry prevents using aliases from the
original graph. After chemistry changes, generate a new name before using it.
The `name --json` CLI output includes the matched names in `value.aliases`.

### Records

The [desktop review and fixtures](changes/rust-chemical-naming.md) cover an
earlier build and an older design of the **Chemical names** inspector, with
examples, provenance and reproducible checks. The
[dock and molecule-caption record](changes/molecule-name-label.md) covers the
Import dock and captions, and the [alias review](changes/offline-name-synonyms.md)
covers the catalog.
