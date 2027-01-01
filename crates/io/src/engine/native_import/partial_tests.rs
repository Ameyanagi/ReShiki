use super::*;

const QUERY_NOTICE: &str = "The input's query constraints (such as CXSMILES u, rb or s) were ignored; ReShiki imported the plain structure";
const ANY_NOTICE: &str = "Bond C1–C2 has any order (~); bond order assumed single";
const ZERO_NOTICE: &str =
    "Bond C1–Fe2 has zero order (CXSMILES Z); ReShiki imported the atoms without that bond";

fn imported(format: &str, text: &str) -> anyhow::Result<Box<Prepared>> {
    let Preparation::Complete(prepared) = prepare(Request::import(format, text))? else {
        panic!("{format}: {text}: import deferred");
    };
    prepared.document.validate().map_err(anyhow::Error::msg)?;
    molecular::validate_molecule(&prepared.molecule)?;
    Ok(prepared)
}

fn assert_plain_import(
    format: &str,
    text: &str,
    plain: &str,
    warnings: &[&str],
) -> anyhow::Result<Box<Prepared>> {
    let prepared = imported(format, text)?;
    let expected = imported(format, plain)?;
    assert_eq!(prepared.warnings, warnings, "{format}: {text}");
    assert_eq!(
        prepared.molecule.state.graph, expected.molecule.state.graph,
        "{format}: {text}: retained chemistry"
    );
    assert_eq!(
        prepared.document.atoms.len(),
        expected.document.atoms.len(),
        "{format}: {text}: drawn atoms"
    );
    assert_eq!(
        prepared.document.bonds.len(),
        expected.document.bonds.len(),
        "{format}: {text}: drawn bonds"
    );
    let readback = molecular::prepare(&prepared.document)?;
    assert_eq!(
        readback.state.graph, prepared.molecule.state.graph,
        "{format}: {text}: editable chemistry"
    );
    Ok(prepared)
}

#[test]
fn partial_import_warns_for_unspecified_coordination_permutations() -> anyhow::Result<()> {
    for (format, text, plain, element, warning) in [
        (
            "smiles",
            "F[Pt@SP](Cl)(Br)I",
            "F[Pt](Cl)(Br)I",
            "Pt",
            "ReShiki cannot draw the square-planar configuration (@SP) at Pt2; it imported that atom without a configuration",
        ),
        (
            "smiles",
            "F[P@TB](Cl)(Br)(I)N",
            "F[P](Cl)(Br)(I)N",
            "P",
            "ReShiki cannot draw the trigonal-bipyramidal configuration (@TB) at P2; it imported that atom without a configuration",
        ),
        (
            "smiles",
            "F[Co@OH](Cl)(Br)(I)(N)O",
            "F[Co](Cl)(Br)(I)(N)O",
            "Co",
            "ReShiki cannot draw the octahedral configuration (@OH) at Co2; it imported that atom without a configuration",
        ),
        (
            "rsmi",
            "F[Pt@SP](Cl)(Br)I>>FI",
            "F[Pt](Cl)(Br)I>>FI",
            "Pt",
            "ReShiki cannot draw the square-planar configuration (@SP) at Pt2; it imported that atom without a configuration",
        ),
    ] {
        let prepared = assert_plain_import(format, text, plain, &[warning])?;
        let center = prepared
            .document
            .atoms
            .iter()
            .find(|atom| atom.element == element)
            .unwrap();
        assert!(center.stereo.is_none(), "{text}");
        assert!(center.cip_label.is_none(), "{text}");
        assert!(
            prepared
                .molecule
                .state
                .metadata
                .atoms
                .iter()
                .all(|atom| atom.chiral_tag == 0 && atom.chiral_permutation.unwrap_or(0) == 0),
            "{text}"
        );
        assert!(
            prepared
                .document
                .bonds
                .iter()
                .all(|bond| bond.display == "plain"),
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn partial_import_clears_invalid_allene_tags() -> anyhow::Result<()> {
    for (format, text, plain, atom) in [
        ("smiles", "C[C@AL1](F)Cl", "C[C](F)Cl", "C2"),
        ("rsmi", "C[C@AL1](F)Cl>>CC", "C[C](F)Cl>>CC", "C2"),
        ("smiles", "[Pt@AL1](F)(Cl)(Br)", "[Pt](F)(Cl)(Br)", "Pt1"),
        (
            "smiles",
            "C[Pt@ALH](F)(Cl)(Br)(I)(N)(O)",
            "C[PtH](F)(Cl)(Br)(I)(N)(O)",
            "Pt2",
        ),
        ("smiles", "[S@AL2H1+0]", "[SH1+0]", "S1"),
        ("smiles", "[H][C@AL1](F)Cl", "[H][C](F)Cl", "C2"),
    ] {
        if format == "smiles" {
            assert_eq!(
                smiles::read(text).unwrap_err().to_string(),
                "SMILES contains unsupported chemistry: invalid allene stereochemistry",
                "{text}"
            );
        }
        let warning = format!(
            "The allene stereo tag (@AL) at {atom} is invalid; ReShiki imported that atom without a configuration"
        );
        let prepared = assert_plain_import(format, text, plain, &[&warning])?;
        assert!(
            prepared
                .document
                .atoms
                .iter()
                .all(|atom| atom.stereo.is_none()),
            "{text}"
        );
        assert!(
            prepared
                .molecule
                .state
                .metadata
                .atoms
                .iter()
                .all(|atom| atom.chiral_tag == 0 && atom.chiral_permutation.unwrap_or(0) == 0),
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn partial_import_keeps_bare_cx_stars_without_query_notices() -> anyhow::Result<()> {
    for (format, text, plain) in [
        ("smiles", "* |(0,0,)|", "*"),
        ("smiles", "* |wD:1.0|", "*"),
        ("smiles", "* |atomProp:0._chiralPermutation.-1|", "*"),
        ("smiles", "C* |atomProp:0._UnknownStereo.bad|", "C*"),
        ("rsmi", "*C>>*C |(0,0,;1,0,;0,0,;1,0,)|", "*C>>*C"),
    ] {
        assert_plain_import(format, text, plain, &[])?;
    }
    Ok(())
}

#[test]
fn partial_import_ignores_each_query_constraint_with_one_notice() -> anyhow::Result<()> {
    for (format, text, plain) in [
        ("smiles", "CCO |u:0|", "CCO"),
        ("smiles", "CC1CC1 |rb:1:2|", "CC1CC1"),
        ("smiles", "CCO |s:0:2|", "CCO"),
        ("smiles", "* |u:0|", "*"),
        ("smiles", "*C |s:0:2|", "*C"),
        ("smiles", "CC* |rb:2:2|", "CC*"),
        ("smiles", "*CC |u:1|", "*CC"),
        ("smiles", "* |$star_e$|", "*"),
        ("smiles", "* |$Q_e$|", "*"),
        ("smiles", "* |$QH_p$|", "*"),
        ("smiles", "* |$AH_p$|", "*"),
        ("smiles", "* |$X_p$|", "*"),
        ("smiles", "* |$XH_p$|", "*"),
        ("smiles", "* |$M_p$|", "*"),
        ("smiles", "* |$MH_p$|", "*"),
        ("rsmi", "CCO>>CC=O |u:0|", "CCO>>CC=O"),
        ("rsmi", "*C>>*C |u:0,2|", "*C>>*C"),
        ("rsmi", "*C>>*C |$star_e;;Q_e$|", "*C>>*C"),
        ("smiles", "CCO |u:0,1,s:0:2|", "CCO"),
        ("rsmi", "CCO.CCO>CCO>CCO |u:0,3,6,9|", "CCO.CCO>CCO>CCO"),
    ] {
        assert_plain_import(format, text, plain, &[QUERY_NOTICE])?;
    }
    Ok(())
}

#[test]
fn partial_import_drops_zero_order_bonds_without_changing_hydrogens() -> anyhow::Result<()> {
    for (format, text, plain, bare, hydrogens) in [
        ("smiles", "C[Fe] |Z:0|", "C.[Fe]", "C[Fe]", vec![4, 0]),
        (
            "rsmi",
            "C[Fe]>>C |Z:0|",
            "C.[Fe]>>C",
            "C[Fe].C",
            vec![4, 0, 4],
        ),
    ] {
        // The strict reader refuses Z. Sanitize the bare graph with its zero
        // contact still present to establish the original hydrogen counts.
        let mut source = smiles::parse(bare)?;
        source.graph.bonds[0].order = 0;
        let source =
            chemistry::sanitize::sanitize(&source.graph, &source.metadata, &source.directions)?;
        let source_facts = source.graph.atom_facts().map_err(anyhow::Error::msg)?;
        assert_eq!(
            source_facts
                .iter()
                .map(|atom| atom.hydrogens)
                .collect::<Vec<_>>(),
            hydrogens,
            "{text}: source hydrogens"
        );
        let prepared = assert_plain_import(format, text, plain, &[ZERO_NOTICE])?;
        assert_eq!(prepared.document.atoms.len(), hydrogens.len(), "{text}");
        assert_eq!(
            prepared.molecule.state.graph.atoms.len(),
            hydrogens.len(),
            "{text}"
        );
        assert!(prepared.document.bonds.is_empty(), "{text}");
        assert!(prepared.molecule.state.graph.bonds.is_empty(), "{text}");
        assert_eq!(
            prepared
                .molecule
                .state
                .graph
                .atom_facts()
                .map_err(anyhow::Error::msg)?
                .iter()
                .map(|atom| (atom.hydrogens, atom.radical_electrons))
                .collect::<Vec<_>>(),
            source_facts
                .iter()
                .map(|atom| (atom.hydrogens, atom.radical_electrons))
                .collect::<Vec<_>>(),
            "{text}: retained chemistry"
        );
        let smiles = smiles::write::write(&prepared.molecule.state, Default::default())?;
        assert_eq!(
            smiles.text.split('.').count(),
            hydrogens.len(),
            "{text}: fragments"
        );
        let reopened: Document = serde_json::from_str(&serde_json::to_string(&prepared.document)?)?;
        assert_eq!(
            molecular::prepare(&reopened)?.state.graph,
            prepared.molecule.state.graph,
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn partial_import_zero_bond_removal_preserves_surviving_bonds_and_input_positions()
-> anyhow::Result<()> {
    let text = "C[Fe].C1CC1.C~C.F/C=C/F |Z:0,u:4|";
    let plain = "C.[Fe].C1CC1.CC.F/C=C/F";
    let prepared = assert_plain_import(
        "smiles",
        text,
        plain,
        &[
            QUERY_NOTICE,
            ZERO_NOTICE,
            "Bond C6–C7 has any order (~); bond order assumed single",
        ],
    )?;
    assert_eq!(prepared.document.atoms.len(), 11);
    assert_eq!(prepared.document.bonds.len(), 7);
    assert_eq!(prepared.molecule.state.rings.atoms.len(), 1);
    assert_eq!(
        smiles::write::write(&prepared.molecule.state, Default::default())?.text,
        smiles::write::write(
            &imported("smiles", plain)?.molecule.state,
            Default::default()
        )?
        .text,
        "{text}: surviving ring and alkene stereochemistry"
    );

    // Ring closure stores its endpoints in the reverse of input atom order.
    for (format, text, plain) in [
        ("smiles", "C1CC[Fe]1 |Z:3|", "CCC[Fe]"),
        ("rsmi", "C1CC[Fe]1>>C |Z:3|", "CCC[Fe]>>C"),
    ] {
        assert_plain_import(
            format,
            text,
            plain,
            &[
                "Bond C1–Fe4 has zero order (CXSMILES Z); ReShiki imported the atoms without that bond",
            ],
        )?;
    }
    Ok(())
}

#[test]
fn mol_drawings_name_each_assumed_query_bond_and_keep_explicit_valence() -> anyhow::Result<()> {
    let v2000 = "\n  ReShiki\n\n  2  1  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 C   0  0  0  0  0  4\n    1.5000    0.0000    0.0000 C   0  0  0  0  0  4\n  1  2  ?  0\nM  END\n";
    let v3000 = "\n  ReShiki\n\n  0  0  0  0  0  0            999 V3000\nM  V30 BEGIN CTAB\nM  V30 COUNTS 2 1 0 0 0\nM  V30 BEGIN ATOM\nM  V30 1 C 0 0 0 0\nM  V30 2 C 1.5 0 0 0\nM  V30 END ATOM\nM  V30 BEGIN BOND\nM  V30 1 ? 1 2\nM  V30 END BOND\nM  V30 END CTAB\nM  END\n";
    for (code, choices, number, assumed) in [
        ("5", "single or double", "1", "single"),
        ("6", "single or aromatic", "1", "single"),
        ("7", "double or aromatic", "2", "double"),
        ("8", "any order", "1", "single"),
    ] {
        let notice = format!(
            "MOL query bond between atoms 1 and 2 allows {choices}. ReShiki assumed a {assumed} bond."
        );
        assert!(is_partial_import_warning(&notice));
        for template in [v2000, v3000] {
            let input = template.replace('?', code);
            assert!(molfile::read(&input).is_err(), "strict reader: {input}");
            assert_plain_import("mol", &input, &template.replace('?', number), &[&notice])?;
        }
    }
    // Explicit SGroup counts take precedence over H derived from VAL.
    let hyd = v3000.replace("COUNTS 2 1 0", "COUNTS 2 1 1")
        .replace("1 C 0 0 0 0", "1 C 0 0 0 0 VAL=4")
        .replace("M  V30 END CTAB", "M  V30 BEGIN SGROUP\nM  V30 1 DAT 0 ATOMS=(1 1) FIELDNAME=HYD FIELDDATA=2\nM  V30 END SGROUP\nM  V30 END CTAB");
    let parsed = molfile::read_for_drawing(&hyd.replace('?', "7"))?;
    assert_eq!(parsed.molecule.state.graph.atoms[0].explicit_hydrogens, 2);
    // An "any" bond carrying Marvin's coordinate marker is unambiguous.
    let coordinate = hyd
        .replace("HYD FIELDDATA=2", "MRV_COORDINATE_BOND_TYPE FIELDDATA=1")
        .replace(" VAL=4", "")
        .replace('?', "8");
    let parsed = molfile::read_for_drawing(&coordinate)?;
    assert_eq!(parsed.molecule.state.graph.bonds[0].order, 5);
    assert!(parsed.annotations.notices.is_empty());
    for invalid in [
        v2000.replace('?', "0"),
        v2000.replace('?', "8").replace("  8  0\n", "  8  1\n"),
        v3000.replace('?', "8junk"),
        v3000.replace('?', "11"),
        v3000.replace("? 1 2", "8 1 2 TOPO=1"),
        v3000.replace("? 1 2", "8 1 2 CFG=1"),
        v3000.replace("? 1 2", "7 1 2 CFG=2"),
        v3000.replace("? 1 2", "8 1 2 CFG=2"),
        v3000.replace("? 1 2", "5 1 2 CFG=3"),
    ] {
        assert!(
            prepare(Request::import("mol", &invalid)).is_err(),
            "{invalid}"
        );
    }
    Ok(())
}

#[test]
fn partial_import_assumes_any_order_bonds_are_single() -> anyhow::Result<()> {
    for (format, text, plain) in [("smiles", "C~C", "CC"), ("rsmi", "C~C>>CC", "CC>>CC")] {
        let prepared = assert_plain_import(format, text, plain, &[ANY_NOTICE])?;
        assert!(
            prepared.document.bonds.iter().all(|bond| bond.order == 1),
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn partial_import_warning_positions_follow_input_atoms_before_h_removal_and_reaction_layout()
-> anyhow::Result<()> {
    let prepared = assert_plain_import(
        "smiles",
        "[H]C.F[Pt@SP](Cl)(Br)I",
        "[H]C.F[Pt](Cl)(Br)I",
        &[
            "ReShiki cannot draw the square-planar configuration (@SP) at Pt4; it imported that atom without a configuration",
        ],
    )?;
    assert_eq!(prepared.document.atoms.len(), 6);
    assert!(
        prepared
            .document
            .atoms
            .iter()
            .all(|atom| atom.element != "H")
    );
    assert_plain_import(
        "rsmi",
        "CC.C~C>N~N>O~O",
        "CC.CC>NN>OO",
        &[
            "Bond C3–C4 has any order (~); bond order assumed single",
            "Bond N5–N6 has any order (~); bond order assumed single",
            "Bond O7–O8 has any order (~); bond order assumed single",
        ],
    )?;
    assert_plain_import(
        "rsmi",
        "C>C1.N~N.CC1>C",
        "C>C1.NN.CC1>C",
        &["Bond N3–N4 has any order (~); bond order assumed single"],
    )?;
    Ok(())
}

#[test]
fn partial_import_preserves_supported_tetrahedral_and_diradical_input() -> anyhow::Result<()> {
    let tetrahedral = imported("smiles", "F[C@H](Cl)Br")?;
    assert!(tetrahedral.warnings.is_empty());
    assert!(
        tetrahedral
            .document
            .atoms
            .iter()
            .any(|atom| atom.stereo.is_some())
    );
    let diradical = imported("smiles", "[CH2]")?;
    assert!(diradical.warnings.is_empty());
    assert_eq!(diradical.document.atoms[0].radical_electrons, 2);
    assert_eq!(diradical.document.atoms[0].explicit_h, 2);
    assert!(!diradical.document.atoms[0].singlet);
    Ok(())
}

#[test]
fn partial_import_keeps_hydrogen_bond_refusals_unchanged() -> anyhow::Result<()> {
    for text in ["C[Fe] |H:0.0|", "N[H]O |H:1.1|"] {
        let strict = smiles::read(text)?;
        assert!(strict.dropped.is_empty(), "{text}");
        assert!(
            strict
                .prepared
                .state
                .graph
                .bonds
                .iter()
                .any(|bond| bond.order == 0),
            "{text}: strict reader retains the hydrogen bond"
        );
        for format in ["smiles", "naming_smiles"] {
            assert_eq!(
                prepare(Request::import(format, text))
                    .err()
                    .unwrap()
                    .to_string(),
                "Invalid drawing: Unsupported bond appearance for this order",
                "{text}: {format}"
            );
        }
    }
    Ok(())
}

#[test]
fn partial_import_does_not_relax_strict_readers_or_private_naming_import() -> anyhow::Result<()> {
    for (text, error) in [
        ("C~C", "SMILES contains unsupported chemistry: query bond"),
        (
            "CCO |u:0|",
            "SMILES contains unsupported chemistry: query atom",
        ),
        (
            "CC1CC1 |rb:1:2|",
            "SMILES contains unsupported chemistry: query atom",
        ),
        (
            "CCO |s:0:2|",
            "SMILES contains unsupported chemistry: query atom",
        ),
        (
            "C[Fe] |Z:0|",
            "SMILES contains unsupported chemistry: bond type",
        ),
        (
            "C[C@AL1](F)Cl",
            "SMILES contains unsupported chemistry: invalid allene stereochemistry",
        ),
    ] {
        assert_eq!(
            smiles::read(text).unwrap_err().to_string(),
            error,
            "{text}: read"
        );
        assert_eq!(
            smiles::read_dropping_flagged_ez(text)
                .unwrap_err()
                .to_string(),
            error,
            "{text}: read_dropping_flagged_ez"
        );
        assert_eq!(
            prepare(Request::import("naming_smiles", text))
                .err()
                .unwrap()
                .to_string(),
            error,
            "{text}: naming_smiles"
        );
    }
    assert_eq!(
        smiles::parse("C~C").unwrap_err().to_string(),
        "SMILES contains unsupported chemistry: query bond"
    );
    for text in [
        "F[Pt@SP](Cl)(Br)I",
        "F[P@TB](Cl)(Br)(I)N",
        "F[Co@OH](Cl)(Br)(I)(N)O",
    ] {
        let strict = smiles::read(text)?.prepared.state;
        let dropping = smiles::read_dropping_flagged_ez(text)?.prepared.state;
        assert_eq!(
            dropping.graph, strict.graph,
            "{text}: strict reader chemistry"
        );
        assert_eq!(
            dropping
                .metadata
                .atoms
                .iter()
                .map(|atom| atom.chiral_tag)
                .collect::<Vec<_>>(),
            strict
                .metadata
                .atoms
                .iter()
                .map(|atom| atom.chiral_tag)
                .collect::<Vec<_>>(),
            "{text}: strict reader configuration"
        );
        assert_eq!(
            molecular::validate_molecule(&molecule(strict)?)
                .unwrap_err()
                .to_string(),
            "Invalid drawing: Unsupported drawing stereochemistry or radical count",
            "{text}: strict drawing"
        );
        assert_eq!(
            prepare(Request::import("naming_smiles", text))
                .err()
                .unwrap()
                .to_string(),
            "Invalid drawing: Unsupported drawing stereochemistry or radical count",
            "{text}: naming_smiles"
        );
    }
    for (text, error) in [
        (
            "F[Pt@SP](Cl)(Br)I>>FI",
            "SMILES contains unsupported chemistry: reaction stereochemistry or radical count",
        ),
        (
            "CCO>>CC=O |u:0|",
            "SMILES contains unsupported chemistry: reaction query or bond type",
        ),
        (
            "C[Fe]>>C |Z:0|",
            "SMILES contains unsupported chemistry: reaction query or bond type",
        ),
        (
            "C~C>>CC",
            "SMILES contains unsupported chemistry: query bond",
        ),
        (
            "C[C@AL1](F)Cl>>CC",
            "SMILES contains unsupported chemistry: invalid allene stereochemistry",
        ),
    ] {
        assert_eq!(
            reaction::read_smiles(text).unwrap_err().to_string(),
            error,
            "{text}"
        );
    }
    // Coordination stereo can coexist with an independent enhanced group (#766).
    for (format, text) in [
        ("smiles", "F[Pt@SP1](Cl)(Br)I.C[C@H](O)Cl |&1:6|"),
        ("rsmi", "F[Pt@SP1](Cl)(Br)I.C[C@H](O)Cl>>FI |&1:6|"),
    ] {
        let prepared = imported(format, text)?;
        assert!(prepared.warnings.is_empty(), "{text}");
        assert_eq!(
            prepared.document.atoms[1].stereo.as_ref().unwrap().winding,
            "SP1"
        );
        let grouped: Vec<_> = prepared
            .document
            .atoms
            .iter()
            .filter_map(|atom| {
                atom.stereo_group
                    .map(|group| (atom.element.as_str(), group))
            })
            .collect();
        assert_eq!(
            grouped,
            [(
                "C",
                crate::stereo_groups::StereoGroup {
                    kind: crate::stereo_groups::Kind::And,
                    number: 1,
                }
            )],
            "{text}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn partial_import_exact_notices_reach_the_native_response() -> anyhow::Result<()> {
    for (format, text, warning, formula) in [("smiles", "C~C", ANY_NOTICE, "C2H6")] {
        let Outcome::Complete(response) = execute(
            Request::import(format, text),
            Some(native_response::Config::in_process()),
        )
        .await?
        else {
            panic!("{text}: import deferred");
        };
        assert_eq!(response.warnings, [warning], "{text}");
        assert_eq!(
            response.analysis.as_ref().unwrap().formula,
            formula,
            "{text}"
        );
        let document = response.document.as_ref().unwrap();
        document.validate().map_err(anyhow::Error::msg)?;
        molecular::prepare(document)?;
    }
    Ok(())
}

#[test]
fn partial_import_any_bonds_keep_explicit_cx_bond_kinds() -> anyhow::Result<()> {
    let any = imported("smiles", "C~C")?;
    assert_eq!(any.warnings, [ANY_NOTICE]);
    assert_eq!(any.molecule.state.graph.bonds[0].order, 1);
    let prepared = imported("smiles", "C~[Fe] |C:0.0|")?;
    assert!(prepared.warnings.is_empty());
    assert_eq!(prepared.molecule.state.graph.bonds[0].order, 5);
    assert_plain_import("smiles", "C~[Fe] |Z:0|", "C.[Fe]", &[ZERO_NOTICE])?;
    assert_plain_import("smiles", "C~1CCCCC1 |u:0|", "C~1CCCCC1", &[QUERY_NOTICE])?;
    let expected = prepare_smiles("C[Fe] |H:0.0|", false, Default::default(), false)
        .err()
        .unwrap()
        .to_string();
    assert_eq!(
        prepare_smiles("C~[Fe] |H:0.0|", false, Default::default(), true)
            .err()
            .unwrap()
            .to_string(),
        expected
    );
    assert_eq!(
        prepare(Request::import("smiles", "C~[Fe] |H:0.0|"))
            .err()
            .unwrap()
            .to_string(),
        "SMILES contains unsupported chemistry: query bond"
    );
    Ok(())
}

#[test]
fn partial_import_does_not_drop_enhanced_groups_on_unsupported_centres() {
    for (format, text, error) in [
        (
            "smiles",
            "F[Pt@SP1](Cl)(Br)I |&1:1|",
            "Invalid drawing: Unsupported drawing stereochemistry or radical count",
        ),
        (
            "smiles",
            "F[Pt@SP1](Cl)(Br)I |o1:1|",
            "Invalid drawing: Unsupported drawing stereochemistry or radical count",
        ),
        (
            "rsmi",
            "F[Pt@SP1](Cl)(Br)I>>FI |&1:1|",
            "SMILES contains unsupported chemistry: reaction stereochemistry or radical count",
        ),
        (
            "smiles",
            "C[C@AL1](F)Cl |&1:1|",
            "SMILES contains unsupported chemistry: invalid allene stereochemistry",
        ),
        (
            "rsmi",
            "C[C@AL1](F)Cl>>CC |&1:1|",
            "SMILES contains unsupported chemistry: invalid allene stereochemistry",
        ),
    ] {
        assert_eq!(
            prepare(Request::import(format, text))
                .err()
                .unwrap()
                .to_string(),
            error,
            "{text}"
        );
        if format == "smiles" {
            assert!(
                prepare_smiles(text, false, Default::default(), true).is_err(),
                "{text}"
            );
        } else {
            assert!(prepare_reaction_smiles(text, true).is_err(), "{text}");
        }
    }
}

#[test]
fn partial_import_reports_ignored_reaction_wedges_and_keeps_parse_errors() -> anyhow::Result<()> {
    for (text, notice) in [
        (
            "CO>N->[Cu]<-N>CC |wD:3.1|",
            "Ignored CXSMILES wD on the dative bond between atoms 1 and 2 in Agent 1. The bond was imported without a stereo mark.",
        ),
        (
            "C/C=C/C>N>CC |wD:2.1|",
            "Ignored CXSMILES wD on the double bond between atoms 2 and 3 in Reactant 1. The bond was imported without a stereo mark.",
        ),
    ] {
        let prepared = imported("rsmi", text)?;
        assert_eq!(prepared.warnings, [notice], "{text}");
        let readback = molecular::prepare(&prepared.document)?;
        assert_eq!(readback.state.graph, prepared.molecule.state.graph);
    }
    for text in ["C/C=C/C>N>CC>O |wD:2.1|", "CO>N->[Cu]<-N>CC( |wD:3.1|"] {
        let strict = prepare_reaction_smiles(text, false).err().unwrap();
        assert!(prepare_reaction_smiles(text, true).is_err(), "{text}");
        let error = prepare(Request::import("rsmi", text)).err().unwrap();
        assert_eq!(error.to_string(), strict.to_string(), "{text}");
    }
    Ok(())
}

#[test]
fn partial_import_warning_classifier_excludes_other_notices() -> anyhow::Result<()> {
    for text in [
        "F[Pt@SP](Cl)(Br)I",
        "C[C@AL1](F)Cl",
        "CCO |u:0|",
        "C~C",
        "C[Fe] |Z:0|",
    ] {
        let prepared = imported("smiles", text)?;
        assert!(!prepared.warnings.is_empty(), "{text}");
        assert!(
            prepared
                .warnings
                .iter()
                .all(|warning| is_partial_import_warning(warning)),
            "{text}"
        );
    }
    for warning in [
        "",
        CUMULENE_EZ_NOTICE,
        "Bond C1–C2",
        "MOL query bond between atoms 1 and 2",
        "Atom C1 had 3 radical electrons",
        "ReShiki cannot draw the atom",
    ] {
        assert!(!is_partial_import_warning(warning), "{warning}");
    }
    let prepared = imported(
        "rsmi",
        "F[Pt@SP](Cl)(Br)I>N>CC |atomProp:1._chiralPermutation.bad|",
    )?;
    assert_eq!(
        prepared.warnings,
        [
            "ReShiki cannot draw the square-planar configuration (@SP) at Pt2; it imported that atom without a configuration"
        ]
    );
    Ok(())
}

#[test]
fn malformed_cx_permutations_never_restore_the_bracket_configuration() -> anyhow::Result<()> {
    for value in ["bad", "2.5"] {
        for tag in ["AL1", "AL2"] {
            let body = format!("FC=[C@{tag}]=CF");
            let props = format!("|atomProp:2._chiralPermutation.{value}|");
            let molecule = format!("{body} {props}");
            for result in [smiles::read(&molecule), smiles::read_partial(&molecule)] {
                assert!(matches!(
                    result,
                    Err(smiles::Error::Unsupported("invalid chiral permutation"))
                ));
            }
            let text = format!("{body}>N>CC {props}");
            assert!(reaction::read_smiles(&text).is_err(), "{text}");
            assert_plain_import(
                "rsmi",
                &text,
                "FC=[C]=CF>N>CC",
                &[
                    "The allene stereo tag (@AL) at C3 is invalid; ReShiki imported that atom without a configuration",
                ],
            )?;
        }
        let text = format!("F[Pt@SP1](Cl)(Br)I |atomProp:1._chiralPermutation.{value}|");
        for result in [smiles::read(&text), smiles::read_partial(&text)] {
            assert!(matches!(
                result,
                Err(smiles::Error::Unsupported("invalid chiral permutation"))
            ));
        }
        for (body, index) in [
            ("F[Pt@SP1](Cl)(Br)I>N>CC", 1),
            ("CO>F[Pt@SP1](Cl)(Br)I>CC", 3),
            ("CO>N>F[Pt@SP1](Cl)(Br)I", 4),
        ] {
            let property = format!("atomProp:{index}._chiralPermutation.{value}");
            let text = format!("{body} |{property}|");
            assert!(reaction::read_smiles(&text).is_err(), "{text}");
            let warning = format!(
                "ReShiki cannot draw the square-planar configuration (@SP) at Pt{}; it imported that atom without a configuration",
                index + 1
            );
            let prepared =
                assert_plain_import("rsmi", &text, &body.replace("@SP1", ""), &[&warning])?;
            assert!(
                prepared.document.atoms.iter().all(|a| a.stereo.is_none()),
                "{text}"
            );
            let grouped = format!("{body} |&1:{index},{property}|");
            assert!(
                reaction::read_smiles_partial(&grouped).is_err(),
                "{grouped}"
            );
        }
    }
    Ok(())
}

#[test]
fn cx_permutations_affect_only_the_tagged_center() -> anyhow::Result<()> {
    for (index, value, expected) in [(1, "2", "SP2"), (0, "bad", "SP1"), (2, "2.5", "SP1")] {
        for (format, body) in [
            ("smiles", "F[Pt@SP1](Cl)(Br)I"),
            ("rsmi", "F[Pt@SP1](Cl)(Br)I>N>CC"),
        ] {
            let text = format!("{body} |atomProp:{index}._chiralPermutation.{value}|");
            let prepared = imported(format, &text)?;
            assert!(prepared.warnings.is_empty(), "{text}");
            let stereo = prepared.document.atoms[1].stereo.as_ref().unwrap();
            assert_eq!(stereo.winding, expected, "{text}");
        }
    }
    // A broken product must not invalidate the reactant's assignment.
    for (product, tag, site, class) in [
        ("F[P@TB20](Cl)(Br)(I)N", "TB", "P7", "trigonal-bipyramidal"),
        ("F[Co@OH30](Cl)(Br)(I)(N)O", "OH", "Co7", "octahedral"),
    ] {
        let text = format!("F[Pt@SP2](Cl)(Br)I>>{product} |atomProp:6._chiralPermutation.bad|");
        assert!(reaction::read_smiles(&text).is_err(), "{text}");
        let prepared = imported("rsmi", &text)?;
        assert_eq!(
            prepared.warnings,
            [format!(
                "ReShiki cannot draw the {class} configuration (@{tag}) at {site}; it imported that atom without a configuration"
            )]
        );
        let atoms = &prepared.document.atoms;
        assert_eq!(atoms[1].stereo.as_ref().unwrap().winding, "SP2");
        assert!(atoms[6].stereo.is_none());
    }
    Ok(())
}

#[test]
fn partial_import_keeps_strict_successes_and_errors_unchanged() -> anyhow::Result<()> {
    for text in [
        "C~1CC:1",
        "C~%99CC~%99",
        "C/1CC~1",
        "C~1CCCCC1",
        "[H]~C",
        "C~[H]",
        "[H]~C~[H]",
        "C~[H+]",
        "[H]~[C@](F)(Cl)Br",
        "[13CH3]~[H]",
        "[H]~C |H:0.0,Z:0|",
        "CC=[C@AL1]=CC",
        "CC=[C@AL2]=CC",
        "CC=[C@]=CC",
    ] {
        let strict = smiles::read(text).unwrap_or_else(|error| panic!("{text}: {error}"));
        let expected = prepare_smiles(text, false, Default::default(), false)
            .unwrap_or_else(|error| panic!("{text}: {error}"));
        let actual = imported("smiles", text)?;
        assert!(actual.warnings.is_empty(), "{text}: {:?}", actual.warnings);
        assert_eq!(
            serde_json::to_vec(&actual.document)?,
            serde_json::to_vec(&expected.document)?,
            "{text}"
        );
        assert_eq!(
            actual.molecule.state.graph, strict.prepared.state.graph,
            "{text}: analysis graph"
        );
    }
    let text = "O>C~0CC-0>O";
    let expected = prepare_reaction_smiles(text, false)?;
    let actual = imported("rsmi", text)?;
    assert!(actual.warnings.is_empty());
    assert_eq!(
        serde_json::to_vec(&actual.document)?,
        serde_json::to_vec(&expected.document)?
    );
    assert_eq!(actual.molecule.state.graph, expected.molecule.state.graph);
    for (format, text, strict) in [
        (
            "smiles",
            "C~[Fe] |H:0.0|",
            prepare_smiles("C~[Fe] |H:0.0|", false, Default::default(), false),
        ),
        (
            "rsmi",
            "FC(Cl)=C(F)Cl>>C |Z:0,t:2|",
            prepare_reaction_smiles("FC(Cl)=C(F)Cl>>C |Z:0,t:2|", false),
        ),
    ] {
        assert_eq!(
            prepare(Request::import(format, text))
                .err()
                .unwrap()
                .to_string(),
            strict.err().unwrap().to_string(),
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn partial_import_invalid_coordination_counts_warn_without_configuration() -> anyhow::Result<()> {
    for (text, atom, class) in [
        ("[Pt@SP1]F", "Pt1", "square-planar configuration (@SP)"),
        (
            "[Pt@SP1](F)(Cl)(Br)(I)N",
            "Pt1",
            "square-planar configuration (@SP)",
        ),
        (
            "[Pt@SP1](Cl)(F)Br",
            "Pt1",
            "square-planar configuration (@SP)",
        ),
        (
            "[P@TB5](F)(Cl)(Br)I",
            "P1",
            "trigonal-bipyramidal configuration (@TB)",
        ),
        (
            "[Co@OH23](F)(Cl)(Br)(I)N",
            "Co1",
            "octahedral configuration (@OH)",
        ),
    ] {
        let prepared = imported("smiles", text)?;
        assert_eq!(
            prepared.warnings,
            [format!(
                "ReShiki cannot draw the {class} at {atom}; it imported that atom without a configuration"
            )],
            "{text}"
        );
        assert_eq!(
            prepared.molecule.state.metadata.atoms[0].chiral_tag, 0,
            "{text}"
        );
        assert!(prepared.document.atoms[0].stereo.is_none(), "{text}");
    }
    Ok(())
}

#[test]
fn coordination_stereo_and_custom_swatches_use_the_newest_required_format() -> anyhow::Result<()> {
    use crate::canvas_theme::CanvasTheme::Light;
    use crate::palette::{Hue, Row};
    use crate::theme_files::ThemeFile;

    let mut doc = imported("smiles", "F[Pt@SP1](Cl)(Br)I")?.document;
    let stereo = doc.atoms[1].stereo.clone().unwrap();
    let mut theme = ThemeFile::capture(&doc);
    let teal = [17, 101, 88];
    theme.set_swatch(Light, Hue::Teal, Row::Strong, Some(teal));
    theme.apply(&mut doc).map_err(anyhow::Error::msg)?;

    let mut saved = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    assert_eq!(saved.version, 65);
    assert_eq!(saved.atoms[1].stereo.take(), Some(stereo));
    let swatches_only = Document::from_native_file(&saved.file_json().unwrap()).unwrap();
    assert_eq!(swatches_only.version, 64);
    assert_eq!(
        ThemeFile::capture(&swatches_only).swatch_override(Light, Hue::Teal, Row::Strong),
        Some(teal)
    );
    Ok(())
}

#[test]
fn coordination_stereo_survives_save_reordering_and_smiles_export() -> anyhow::Result<()> {
    // Canonical SMILES from RDKit for the six metal stereochemistry controls.
    for (text, canonical) in [
        (
            "Cl[Pt@SP1](Cl)(<-[NH3])<-[NH3]",
            "[NH3]->[Pt@SP1](<-[NH3])([Cl])[Cl]",
        ),
        (
            "Cl[Pt@SP2](Cl)(<-[NH3])<-[NH3]",
            "[NH3]->[Pt@SP2](<-[NH3])([Cl])[Cl]",
        ),
        (
            "F[Co@OH1](Cl)(Br)(I)(N)O",
            "[NH2][Co@OH9]([OH])([F])([Cl])([Br])[I]",
        ),
        (
            "F[Co@OH2](Cl)(Br)(I)(N)O",
            "[NH2][Co@OH11]([OH])([F])([Cl])([Br])[I]",
        ),
        ("F[Fe@TB1](Cl)(Br)(I)N", "[NH2][Fe@TB8]([F])([Cl])([Br])[I]"),
        ("F[Fe@TB2](Cl)(Br)(I)N", "[NH2][Fe@TB7]([F])([Cl])([Br])[I]"),
    ] {
        let prepared = imported("smiles", text)?;
        assert!(
            prepared.warnings.is_empty(),
            "{text}: {:?}",
            prepared.warnings
        );
        let document = prepared.document;
        assert_eq!(
            document.file_version(),
            crate::document::COORDINATION_STEREO
        );
        let cleaned =
            crate::engine::native_cleanup::prepare(&Request::molecule("clean", document.clone()))?;
        let cleaned = molecular::prepare(&cleaned.document)?;
        assert_eq!(
            smiles::write::write(&cleaned.state, Default::default())?.text,
            canonical,
            "{text}: Clean Up"
        );
        let mut saved =
            Document::from_native_file(&document.file_json().map_err(anyhow::Error::msg)?)
                .map_err(anyhow::Error::msg)?;
        for _ in 0..saved.bonds.len() {
            let readback = molecular::prepare(&saved)?;
            let output = smiles::write::write(&readback.state, Default::default())?;
            assert_eq!(output.text, canonical, "{text}");
            saved.bonds.rotate_left(1);
        }
    }
    Ok(())
}

#[test]
fn coordination_stereo_preserves_every_full_permutation_and_reaction() -> anyhow::Result<()> {
    for (prefix, suffix, maximum) in [
        ("[Pt@SP", "](F)(Cl)(Br)I", 3),
        ("[P@TB", "](F)(Cl)(Br)(I)N", 20),
        ("[Co@OH", "](F)(Cl)(Br)(I)(N)O", 30),
    ] {
        for permutation in 1..=maximum {
            let text = format!("{prefix}{permutation}{suffix}");
            let source = smiles::read(&text)?.prepared.state;
            let expected = smiles::write::write(&source, Default::default())?.text;
            let mut prepared = imported("smiles", &text)?;
            assert!(prepared.warnings.is_empty(), "{text}");
            // Recover the isomer independently from the drawn rays and their
            // depths. No stored configuration participates in this reading.
            let origin = prepared.document.atoms[0].position;
            let positions = prepared
                .document
                .atoms
                .iter()
                .map(|atom| {
                    if atom.position == origin {
                        return Point3::default();
                    }
                    let offset = atom.position.distance(origin);
                    let bond = prepared
                        .document
                        .bonds
                        .iter()
                        .find(|b| b.connects(atom.id, prepared.document.atoms[0].id))
                        .unwrap();
                    let z = match bond.display.as_str() {
                        "wedge" if bond.projection => 1.,
                        "hash" if bond.projection => -1.,
                        "plain" => 0.,
                        mark => panic!("{text}: unexpected projection {mark}"),
                    };
                    Point3 {
                        x: f64::from((atom.position.x - origin.x) / offset),
                        y: f64::from((origin.y - atom.position.y) / offset),
                        z,
                    }
                })
                .collect();
            let perceived = chemistry::stereo::from_3d(
                &source.graph,
                &chemistry::ranking::Metadata::unspecified(&source.graph),
                &source.directions,
                Some(&chemistry::stereo::wedging::Conformer {
                    positions,
                    is_3d: true,
                }),
                &chemistry::stereo::SpatialAnnotations {
                    non_explicit: vec![None; source.graph.atoms.len()],
                    done: None,
                },
                Default::default(),
            )?;
            let center = &perceived.metadata.atoms[0];
            assert_eq!(
                center.chiral_tag, source.metadata.atoms[0].chiral_tag,
                "{text}"
            );
            assert_eq!(center.chiral_permutation, Some(permutation), "{text}");
            let before = prepared.document.bonds.clone();
            assert_eq!(
                molecular::project_coordination(&mut prepared.document),
                None
            );
            assert_eq!(prepared.document.bonds, before);
            prepared.document.bonds.swap(0, 1);
            let readback = molecular::prepare(&prepared.document)?;
            assert_eq!(
                smiles::write::write(&readback.state, Default::default())?.text,
                expected,
                "{text}"
            );
        }
    }
    let reaction = imported("rsmi", "F[Pt@SP1](Cl)(Br)I>>FI")?;
    assert!(reaction.warnings.is_empty());
    assert!(reaction::write_smiles(&reaction.document, None)?.contains("@SP"));
    Ok(())
}

#[tokio::test]
async fn coordination_stereo_native_analysis_and_export_preserve_only_supported_identifiers()
-> anyhow::Result<()> {
    let text = "F[Co@OH1](Cl)(Br)(I)(N)O";
    let config = || Some(native_response::Config::in_process());
    let Outcome::Complete(response) = execute(Request::import_smiles(text), config()).await? else {
        panic!("Import deferred");
    };
    assert_eq!(
        response.warnings,
        [native_response::COORDINATION_INCHI_NOTICE]
    );
    let analysis = response.analysis.unwrap();
    assert!(analysis.inchi.is_empty() && analysis.inchikey.is_empty());
    assert_eq!(analysis.smiles, "[NH2][Co@OH9]([OH])([F])([Cl])([Br])[I]");
    let doc = response.document.unwrap();
    let mut export = Request::molecule("export", doc.clone());
    export.format = Some("smiles".into());
    let result = native_response::execute_with_config(export.clone(), config()).await?;
    assert_eq!(result.output.as_ref(), Some(&analysis.smiles));
    assert_eq!(result.document.unwrap().bonds, doc.bonds);
    export.format = Some("inchi".into());
    let error = native_response::execute_with_config(export, config())
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        native_response::COORDINATION_INCHI_NOTICE
    );
    assert!(molfile::write_document(&doc).is_err());
    Ok(())
}

#[test]
fn coordination_from_a_3d_mol_is_projected_or_explicitly_flagged() -> anyhow::Result<()> {
    let mol = "Octahedral
  ReShiki          3D

  7  6  0  0  0  0  0  0  0  0999 V2000
    0.0000    0.0000    0.0000 Co  0  0  0  0  0  0  0  0  0  0  0  0
    1.0000    0.0000    0.0000 F   0  0  0  0  0  0  0  0  0  0  0  0
    0.0000    1.0000    0.0000 Cl  0  0  0  0  0  0  0  0  0  0  0  0
    0.0000    0.0000    1.0000 Br  0  0  0  0  0  0  0  0  0  0  0  0
    0.0000   -1.0000    0.0000 I   0  0  0  0  0  0  0  0  0  0  0  0
    0.0000    0.0000   -1.0000 N   0  0  0  0  0  0  0  0  0  0  0  0
   -1.0000    0.0000    0.0000 O   0  0  0  0  0  0  0  0  0  0  0  0
  1  2  1  0  0  0  0
  1  3  1  0  0  0  0
  1  4  1  0  0  0  0
  1  5  1  0  0  0  0
  1  6  1  0  0  0  0
  1  7  1  0  0  0  0
M  END
";
    let imported = imported("mol", mol)?;
    assert!(imported.file_xyz);
    let center = &imported.document.atoms[0];
    let stereo = center.stereo.as_ref().unwrap();
    assert!(stereo.winding.starts_with("OH"));
    assert_eq!(stereo.neighbors.len(), 6);
    let projected = molecular::coordination_matches(&imported.document, center.id);
    assert_eq!(
        imported
            .warnings
            .iter()
            .any(|w| w.contains("unambiguously")),
        !projected
    );
    let read = molecular::prepare(&imported.document)?;
    let smiles = |s: &State| smiles::write::write(s, Default::default()).map(|result| result.text);
    assert_eq!(smiles(&read.state)?, smiles(&imported.molecule.state)?);
    Ok(())
}

#[test]
fn coordination_stereo_dative_projection_preserves_donor_direction() -> anyhow::Result<()> {
    let text = "[NH3]->[Co@OH1](<-[NH3])(<-[NH3])(<-[NH3])(<-[NH3])<-[NH3]";
    let prepared = imported("smiles", text)?;
    let doc = &prepared.document;
    assert!(prepared.warnings.is_empty(), "{:?}", prepared.warnings);
    let cobalt = doc.atoms[1].id;
    assert!(doc.bonds.iter().all(|b| b.is_dative() && b.b == cobalt));
    assert_eq!(
        doc.bonds
            .iter()
            .filter(|b| b.is_projected_dative() && b.narrowed_at_acceptor())
            .count(),
        4
    );
    let readback = molecular::prepare(doc)?;
    assert_eq!(
        readback.state.graph.bonds,
        prepared.molecule.state.graph.bonds
    );
    assert_eq!(readback.state.metadata.atoms[1].chiral_permutation, Some(1));
    Ok(())
}

#[test]
fn coordination_stereo_retains_ring_order_hydrides_and_independent_stereo() -> anyhow::Result<()> {
    for (text, canonical) in [
        ("[Pt@SP1]1(F)(Cl)NCCN1", "[F][Pt@SP3]1([Cl])[NH]CC[NH]1"),
        ("[H][Pt@SP1](F)(Br)Cl", "[H][Pt@SP3]([F])([Cl])[Br]"),
        (
            "F[Co@OH1](Cl)(Br)(I)(N)O.C[C@H](F)Br",
            "C[C@H](F)Br.[NH2][Co@OH9]([OH])([F])([Cl])([Br])[I]",
        ),
    ] {
        let mut doc = imported("smiles", text)?.document;
        doc.bonds.reverse();
        let state = molecular::prepare(&doc)?.state;
        assert_eq!(
            smiles::write::write(&state, Default::default())?.text,
            canonical,
            "{text}"
        );
    }
    let partial = imported("smiles", "C~C.F[Pt@SP1](Cl)(Br)I")?;
    assert_eq!(partial.warnings, [ANY_NOTICE]);
    let mut doc = partial.document;
    let center = doc.atoms.iter().position(|a| a.element == "Pt").unwrap();
    assert_eq!(doc.atoms[center].stereo.as_ref().unwrap().winding, "SP1");
    for invalid in ["SP0", "SP4", "SP01", "TB1", "OH1"] {
        doc.atoms[center].stereo.as_mut().unwrap().winding = invalid.into();
        assert!(doc.validate().is_err(), "{invalid}");
    }
    doc.atoms[center].stereo = None;
    assert!(doc.file_version() < crate::document::COORDINATION_STEREO);
    Ok(())
}

#[test]
fn coordination_hydrogens_warn_before_sanitization_can_erase_the_tag() -> anyhow::Result<()> {
    for (format, text, notation) in [
        ("smiles", "[Pt@SP1H](F)(Cl)(Br)I", "@SP"),
        ("smiles", "[Fe@TB1H](F)(Cl)(Br)(I)N", "@TB"),
        ("smiles", "[Co@OH1H](F)(Cl)(Br)(I)(N)O", "@OH"),
        ("smiles", "[Pt@SP1H](F)(Cl)Br", "@SP"),
        ("rsmi", "[Pt@SP1H](F)(Cl)(Br)I>>FI", "@SP"),
    ] {
        let prepared = imported(format, text)?;
        assert_eq!(prepared.warnings.len(), 1, "{text}");
        assert!(is_partial_import_warning(&prepared.warnings[0]));
        assert!(prepared.warnings[0].contains(notation));
        let atom = &prepared.document.atoms[0];
        assert!(atom.stereo.is_none(), "{text}");
        assert_eq!(atom.explicit_h, 1, "{text}");
        assert_eq!(
            prepared.molecule.state.metadata.atoms[0].chiral_permutation, None,
            "{text}"
        );
    }
    let grouped = "[Pt@SP1H](F)(Cl)(Br)I |&1:0|";
    assert!(prepare(Request::import_smiles(grouped)).is_err());
    let mut state = smiles::read("F[Pt@SP1](Cl)(Br)I")?.prepared.state;
    state.valences[1].implicit_hydrogens = 1;
    assert!(!smiles::drawing_stereo_supported(&state));
    Ok(())
}

#[test]
fn coordgen_uses_native_for_coordination_stereo() -> anyhow::Result<()> {
    let prepared = imported("smiles", "F[Co@OH1](Cl)(Br)(I)(N)O")?;
    let state = &prepared.molecule.state;
    let indices = (0..state.graph.atoms.len()).collect::<Vec<_>>();
    assert!(crate::engine::coordgen::generate(state, &indices, 1.5).is_none());
    let mut request = Request::molecule("clean", prepared.document);
    request.cleanup = Some(crate::cleanup::Options {
        layout: crate::cleanup::Layout::CoordGen,
        ..Default::default()
    });
    let result = crate::engine::native_cleanup::prepare(&request)?;
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("coordination stereochemistry"))
    );
    assert!(molecular::coordination_matches(
        &result.document,
        result.document.atoms[1].id
    ));
    Ok(())
}
