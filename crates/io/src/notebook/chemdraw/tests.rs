use super::*;

const CHAIN: &str = include_str!("../../../tests/fixtures/reaction_steps/multi_step.cdxml");
const BINARY_CHAIN: &[u8] = include_bytes!("../../../tests/fixtures/reaction_steps/multi_step.cdx");

fn pair(name: &str) -> Notebook {
    let read = |extension, format| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/chemdraw-import-corpus/supported")
            .join(format!("{name}.{extension}"));
        read_chem_draw(&std::fs::read(path).unwrap(), format).unwrap()
    };
    let xml = read("cdxml", Format::Cdxml);
    let mut binary = read("cdx", Format::Cdx);
    assert_eq!(binary.format, Format::Cdx);
    binary.format = Format::Cdxml;
    assert_eq!(xml, binary);
    xml
}

#[test]
fn recorded_conditions_and_identical_separate_structures() {
    let result = pair("037-reaction-scheme-1");
    assert!(!result.summary.incomplete, "{result:?}");
    let row = &result.steps[0];
    assert_eq!(
        (row.page_id, row.scheme_id, row.id),
        (Some(1), Some(20), 21)
    );
    assert_eq!(row.arrows[0].object_id, Some(16));
    assert_eq!(row.plusses[0].object_id, Some(19));
    assert!(row.agents.is_empty());
    for (term, object) in [(&row.reactants[0], 2), (&row.products[0], 9)] {
        assert_eq!(term.source.object_id, Some(object));
        assert_eq!(term.coefficient, Coefficient::Unknown);
        assert_eq!(term.smiles.as_deref(), Some("CCO"));
        assert_eq!(term.source.drawing_ids.len(), 3);
    }
    assert_ne!(
        row.reactants[0].source.drawing_ids,
        row.products[0].source.drawing_ids
    );
    assert_eq!(
        row.conditions
            .iter()
            .map(|c| (c.source.object_id, c.side, c.text.as_deref()))
            .collect::<Vec<_>>(),
        [
            (Some(17), Side::Above, Some("catalyst 1")),
            (Some(18), Side::Below, Some("solvent, 24 h"))
        ]
    );
    assert!(
        row.conditions
            .iter()
            .all(|c| c.source.drawing_ids.len() == 1)
    );
}

#[test]
fn paired_multi_scheme_routes_and_pages() {
    let result = pair("074-multischeme-3-schemes-2-steps-2");
    // All six assigned arrows have two full heads. Keep the recorded route
    // and its atom maps, while flagging the conflicting resonance notation.
    assert_eq!(result.summary.partial, 6, "{:?}", result.steps[0]);
    assert!(
        result
            .steps
            .iter()
            .all(|step| matches!(step.diagnostics.as_slice(), [reason] if
        reason.field == "arrows[0]" && reason.message.contains("Resonance")))
    );
    let first = &result.steps[0];
    assert_eq!(
        first
            .reactants
            .iter()
            .map(|p| p.source.object_id)
            .collect::<Vec<_>>(),
        [Some(3), Some(31)]
    );
    assert_eq!(first.products[0].source.object_id, Some(12));
    assert_eq!(
        first
            .atom_map
            .iter()
            .map(|a| a.object_id.unwrap())
            .collect::<Vec<_>>(),
        [4, 13, 5, 14, 6, 15, 7, 16]
    );
    assert_eq!(
        result
            .links
            .iter()
            .map(|l| (l.from_step, l.to_step))
            .collect::<Vec<_>>(),
        [(40, 50), (89, 99), (138, 148)]
    );
    let result = pair("105-freshmix-seeded-mixed-001");
    assert_eq!(result.steps.len(), 18);
    assert_eq!(result.links.len(), 9);
    for (index, page, scheme, step) in [(0, 1, 35, 38), (6, 209, 241, 244), (12, 396, 422, 425)] {
        let row = &result.steps[index];
        assert_eq!(
            (row.page_id, row.scheme_id, row.id),
            (Some(page), Some(scheme), step)
        );
    }
}

#[test]
fn skipped_cdx_properties_follow_the_referenced_molecule() {
    // Atom 3 belongs only to the first reactant. Bond 16 belongs to the
    // intermediate shared by the two steps.
    for (kind, id) in [(4, 3), (5, 16)] {
        let mut bytes = BINARY_CHAIN.to_vec();
        let header = [kind, 0x80, id, 0, 0, 0];
        let offset = bytes
            .windows(header.len())
            .position(|w| w == header)
            .unwrap()
            + header.len();
        // Unknown property 0x7777 with a one-byte value.
        bytes.splice(offset..offset, [0x77, 0x77, 1, 0, 1]);
        let book = read_chem_draw(&bytes, Format::Cdx).unwrap();
        assert_eq!(book.links.len(), 1);
        assert_eq!(book.steps[0].products[0].smiles.as_deref(), Some("CC=O"));
        let field = if id == 3 {
            "reactants[0]"
        } else {
            "products[0]"
        };
        assert!(matches!(book.steps[0].diagnostics.as_slice(), [d] if
            d.field == field && d.message.contains("1 unknown atom or bond setting")));
        if id == 3 {
            assert_eq!(book.summary.partial, 1);
            assert_eq!(book.steps[1].status, Status::Ready);
        } else {
            assert_eq!(book.summary.partial, 2);
            assert!(
                matches!(book.steps[1].diagnostics.as_slice(), [d] if d.field == "reactants[0]")
            );
        }
    }
}

#[test]
fn broken_record_does_not_suppress_healthy_neighbor_or_change_open() {
    let xml = CHAIN.replace(
        "ReactionStepProducts=\"23\"",
        r#"ReactionStepProducts="999" ReactionStepObjectsAboveArrow="3 998""#,
    );
    assert!(cdxml::schemes::read(&xml).is_err());
    let result = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
    assert_eq!(result.summary.ready, 1);
    assert_eq!(result.summary.partial, 1);
    assert_eq!(result.steps[0].products[0].smiles.as_deref(), Some("CC=O"));
    assert_eq!(result.links.len(), 1);
    let partial = &result.steps[1];
    assert_eq!(partial.products[0].source.object_id, Some(999));
    assert_eq!(partial.products[0].source.resolution, Resolution::Missing);
    assert_eq!(
        partial.conditions[0].source.resolution,
        Resolution::Unsupported
    );
    assert_eq!(partial.conditions[1].source.resolution, Resolution::Missing);
    assert_eq!(
        partial
            .diagnostics
            .iter()
            .map(|d| d.field.as_str())
            .collect::<Vec<_>>(),
        ["products[0]", "conditions[0]", "conditions[1]"]
    );
}

#[test]
fn captured_legacy_aliases_and_grouped_conditions() {
    for (format, bytes) in [
        (
            Format::Cdxml,
            include_bytes!("../../../../../tests/fixtures/chemdraw-arrows/numeric.cdxml")
                .as_slice(),
        ),
        (
            Format::Cdx,
            include_bytes!("../../../../../tests/fixtures/chemdraw-arrows/numeric.cdx").as_slice(),
        ),
    ] {
        let result = read_chem_draw(bytes, format).unwrap();
        assert!(result.summary.unassigned_arrows.is_empty());
        let row = &result.steps[0];
        assert_eq!(row.status, Status::Partial);
        assert_eq!(row.arrows[0].object_id, Some(17));
        assert_eq!(row.arrows[0].drawing_ids.len(), 1);
        assert_eq!(row.conditions[0].source.object_id, Some(20));
        assert_eq!(row.conditions[0].source.drawing_ids.len(), 6);
        assert_eq!(row.conditions[0].smiles.as_deref(), Some("C1CCNCC1"));
        assert_eq!(row.conditions.len(), 2);
        assert_eq!(row.conditions[1].member_id, None);
        assert_eq!(row.conditions[1].text.as_deref(), Some("Fixed text"));
        assert_eq!(row.conditions[1].source.object_id, Some(16));
        assert!(row.conditions.iter().all(|c| c.side == Side::Below));
        assert_eq!(
            row.diagnostics
                .iter()
                .map(|d| d.field.as_str())
                .collect::<Vec<_>>(),
            ["reactants", "products"]
        );
    }
    let grouped = include_str!("../../../../../tests/fixtures/chemdraw-arrows/numeric.cdxml")
        .replace(
            "ReactionStepObjectsBelowArrow=\"20 16\"",
            "ReactionStepObjectsBelowArrow=\"20\"",
        );
    let result = read_chem_draw(grouped.as_bytes(), Format::Cdxml).unwrap();
    let member = &result.steps[0].conditions[1];
    assert_eq!(member.source.object_id, Some(20));
    assert_eq!(member.member_id, Some(16));
    assert_eq!(member.text.as_deref(), Some("Fixed text"));
    let result = read_chem_draw(
        include_bytes!("../../../../../tests/fixtures/chemdraw-arrows/retrosynthetic.cdxml"),
        Format::Cdxml,
    )
    .unwrap();
    let arrows = &result.steps[0].arrows;
    assert_eq!(
        arrows
            .iter()
            .map(|s| s.object_id.unwrap())
            .collect::<Vec<_>>(),
        [2, 4]
    );
    assert_ne!(arrows[0].drawing_ids, arrows[1].drawing_ids);
}

#[test]
fn rejected_arrow_and_caption_only_groups_are_reported_consistently() {
    let xml = CHAIN
        .replacen("ArrowheadTail=\"None\"", "ArrowheadTail=\"Full\"", 1)
        .replacen(
            "<scheme ",
            r#"<group id="900"><t id="901" p="40 40"><s>dark</s></t></group><scheme "#,
            1,
        )
        .replacen(
            "<step ",
            r#"<step ReactionStepObjectsAboveArrow="900 901" "#,
            1,
        );
    let result = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
    let row = &result.steps[0];
    assert_eq!(row.status, Status::Partial, "{row:?}");
    assert!(
        row.diagnostics
            .iter()
            .any(|d| d.field == "arrows[0]" && d.message.contains("Resonance")),
        "{row:?}"
    );
    assert_eq!(row.conditions.len(), 1, "{row:?}");
    assert_eq!(row.conditions[0].text.as_deref(), Some("dark"));
    assert_eq!(row.conditions[0].source.object_id, Some(901));
    assert!(
        row.diagnostics
            .iter()
            .all(|d| !d.field.starts_with("conditions"))
    );
}

#[test]
fn nested_salt_multiple_arrows_and_text_only_participant() {
    let xml = r#"<CDXML><page id="1">
<group id="10"><group id="11"><fragment id="2"><n id="3" p="0 0" Element="11" Charge="1"/></fragment></group>
<fragment id="4"><n id="5" p="0 40" Element="17" Charge="-1"/></fragment></group>
<arrow id="6" Tail3D="30 20 0" Head3D="90 20 0" ArrowheadHead="Full" ArrowheadTail="None" ArrowheadType="Solid" FillType="None"/>
<fragment id="7"><n id="8" p="120 0" Element="6"/></fragment>
<arrow id="12" Tail3D="150 0 0" Head3D="210 0 0" ArrowheadHead="Full" ArrowheadTail="None" ArrowheadType="Solid" FillType="None"/>
<t id="13" p="30 60"><s> keep </s><s> dry </s></t>
<t id="14" p="40 80"><s>resin</s></t>
<scheme id="15"><step id="16" ReactionStepReactants="10" ReactionStepProducts="7" ReactionStepArrows="12 6" ReactionStepObjectsAboveArrow="14 13" ReactionStepObjectsBelowArrow="7"/></scheme>
</page></CDXML>"#;
    let result = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
    let row = &result.steps[0];
    assert_eq!(row.status, Status::Ready, "{row:?}");
    assert_eq!(
        row.arrows
            .iter()
            .map(|s| s.object_id.unwrap())
            .collect::<Vec<_>>(),
        [12, 6]
    );
    assert_eq!(row.reactants.len(), 1);
    assert_eq!(row.reactants[0].source.drawing_ids.len(), 2);
    let smiles = row.reactants[0].smiles.as_ref().unwrap();
    assert!(
        matches!(smiles.as_str(), "[Na+].[Cl-]" | "[Cl-].[Na+]"),
        "{smiles}"
    );
    assert_eq!(row.conditions[0].text.as_deref(), Some("resin"));
    assert_eq!(row.conditions[1].text.as_deref(), Some(" keep  dry "));
    assert_eq!(row.conditions[2].smiles.as_deref(), Some("C"));
    let edited = xml
        .replace(
            "ReactionStepReactants=\"10\"",
            "ReactionStepReactants=\"14\"",
        )
        .replace("ReactionStepArrows=\"12 6\"", "ReactionStepArrows=\"6\"");
    let result = read_chem_draw(edited.as_bytes(), Format::Cdxml).unwrap();
    assert_eq!(result.summary.unassigned_arrows[0].object_id, Some(12));
    let row = &result.steps[0];
    assert_eq!(row.status, Status::Partial);
    assert_eq!(row.reactants[0].text.as_deref(), Some("resin"));
    assert_eq!(row.reactants[0].smiles, None);
    assert_eq!(row.diagnostics[0].field, "reactants[0].smiles");
}

#[test]
fn cross_page_reference_is_not_a_link() {
    let xml = CHAIN.replace("</CDXML>",r#"<page id="99" BoundingBox="0 0 612 792"><fragment id="100"><n id="101" p="0 0" Element="8"/></fragment></page></CDXML>"#)
        .replace("ReactionStepProducts=\"23\"", "ReactionStepProducts=\"100\"");
    let result = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
    assert_eq!(result.summary.partial, 1);
    let other = &result.steps[1].products[0];
    assert_eq!(other.source.resolution, Resolution::CrossPage);
    assert_eq!(other.source.page_id, Some(99));
    assert_eq!(other.smiles, None);
    assert!(other.source.drawing_ids.is_empty());
}

#[test]
fn a_partially_mapped_group_does_not_link_to_its_named_fragment() {
    for (members, issue) in [
        (
            r#"<fragment><n id="52" p="120 100"/></fragment>"#,
            Resolution::Missing,
        ),
        (
            r#"<fragment id="51"><n id="52" p="120 100"/></fragment>
            <fragment id="51"><n id="53" p="160 100"/></fragment>"#,
            Resolution::Ambiguous,
        ),
    ] {
        let xml = CHAIN
            .replace(
                r#"<fragment id="22""#,
                r#"<group id="50"><fragment id="22""#,
            )
            .replace(
                r#"<fragment id="23""#,
                &format!(r#"{members}</group><fragment id="23""#),
            )
            .replace(
                r#"ReactionStepProducts="22""#,
                r#"ReactionStepProducts="50""#,
            );
        let result = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
        assert_eq!(result.steps[0].status, Status::Partial);
        let product = &result.steps[0].products[0];
        assert_eq!(product.source.resolution, issue);
        assert!(product.source.drawing_ids.is_empty());
        assert_eq!(product.smiles, None);
        assert!(result.links.is_empty());
        assert_eq!(result.steps[1].status, Status::Ready);
        assert_eq!(result.steps[1].reactants[0].smiles.as_deref(), Some("CC=O"));
        assert_eq!(result.steps[1].reactants[0].source.object_id, Some(22));

        // ID 27 is free in the source. Assigning it to an internal fragment
        // must not make a broken condition reference resolve to that molecule.
        let broken = xml.replacen("<step ", r#"<step ReactionStepObjectsAboveArrow="27" "#, 1);
        let book = read_chem_draw(broken.as_bytes(), Format::Cdxml).unwrap();
        assert_eq!(
            book.steps[0].conditions[0].source.resolution,
            Resolution::Missing
        );
        assert_eq!(book.steps[0].products[0], *product);
        assert_eq!(book.steps[1], result.steps[1]);
        assert!(book.links.is_empty());
    }
}

#[test]
fn obsolete_arrows_are_never_reported_as_unassigned() {
    let xml = CHAIN.replace(r#"<arrow id="20""#, r#"<arrow id="20" SupersededBy="21""#);
    let result = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
    assert!(!result.summary.incomplete, "{result:?}");
    assert_eq!(result.steps[0].arrows[0].object_id, Some(20));
    assert_eq!(
        result.steps[0].arrows[0].drawing_ids,
        result.steps[1].arrows[0].drawing_ids
    );

    let xml = xml
        .replace(r#"SupersededBy="21""#, r#"SupersededBy="100""#)
        .replace(
            "</CDXML>",
            r#"<page id="99" BoundingBox="0 0 612 792">
            <arrow id="100" Tail3D="0 0 0" Head3D="60 0 0" ArrowheadHead="Full"/>
            </page></CDXML>"#,
        );
    let result = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
    let source = &result.steps[0].arrows[0];
    assert_eq!(source.resolution, Resolution::CrossPage);
    assert_eq!(source.object_id, Some(20));
    assert_eq!(source.page_id, Some(99));
    assert_eq!(result.summary.unassigned_arrows.len(), 1);
    assert_eq!(result.summary.unassigned_arrows[0].object_id, Some(100));
}

#[test]
fn a_recorded_arrow_must_import_as_a_chemistry_arrow() {
    for object in [
        r#"<graphic id="50" GraphicType="Line" ArrowType="NoHead" BoundingBox="60 0 0 0"/>"#,
        r#"<curve id="50" ArrowheadHead="Full" ArrowheadType="Hollow" CurvePoints="0 0 0 0 30 10 60 10 90 0 90 0"/>"#,
        r#"<arrow id="50" ReShikiPurpose="Reference" Tail3D="0 0 0" Head3D="60 0 0" ArrowheadHead="Full"/>"#,
    ] {
        let xml = CHAIN
            .replace("<scheme ", &format!("{object}<scheme "))
            .replace(r#"ReactionStepArrows="20""#, r#"ReactionStepArrows="50""#);
        let result = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
        let row = &result.steps[0];
        assert_eq!(row.status, Status::Partial, "{object}");
        assert_eq!(row.arrows[0].resolution, Resolution::Unsupported);
        assert_eq!(row.diagnostics[0].field, "arrows[0]");
        assert_eq!(result.steps[1].status, Status::Ready);
    }
}

#[test]
fn a_broken_step_preserves_a_neighbors_recorded_headless_arrow() {
    let xml = CHAIN.replacen(r#"ArrowheadHead="Full""#, r#"ArrowheadHead="None""#, 1);
    let good = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
    assert_eq!(good.steps[0].status, Status::Ready);
    let broken = xml.replace(
        r#"ReactionStepProducts="23""#,
        r#"ReactionStepProducts="999""#,
    );
    let result = read_chem_draw(broken.as_bytes(), Format::Cdxml).unwrap();
    assert_eq!(result.steps[0], good.steps[0]);
    assert_eq!(result.steps[1].status, Status::Partial);
}

#[test]
fn an_explicit_caption_keeps_its_side_and_excludes_nested_metadata() {
    let xml = CHAIN
        .replace(
            "<scheme ",
            r#"<group id="50"><t id="51" p="50 10">
        <s>keep </s><s>dry</s><objecttag Visible="no"><t><s>hidden</s></t></objecttag>
        </t></group><scheme "#,
        )
        .replacen(
            "<step ",
            r#"<step ReactionStepObjectsAboveArrow="50" ReactionStepObjectsBelowArrow="51" "#,
            1,
        );
    let result = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
    let row = &result.steps[0];
    assert_eq!(row.status, Status::Ready);
    assert_eq!(row.conditions.len(), 1);
    assert_eq!(row.conditions[0].source.object_id, Some(51));
    assert_eq!(row.conditions[0].side, Side::Below);
    assert_eq!(row.conditions[0].text.as_deref(), Some("keep dry"));
}

#[test]
fn malformed_files_are_refused() {
    for xml in [
        "<CDXML>",
        "<root><page/></root>",
        "<CDXML><page><step id='3'/></page></CDXML>",
        "<CDXML><page><scheme id='1'><step id='1'/></scheme></page></CDXML>",
    ] {
        assert!(read_chem_draw(xml.as_bytes(), Format::Cdxml).is_err());
    }
    assert!(read_chem_draw(b"not CDX", Format::Cdx).is_err());
}

#[test]
fn a_singlet_reactant_is_not_reported_as_the_triplet() {
    let xml = CHAIN
        .replace(
            "<scheme ",
            r#"<fragment id="50"><n id="51" p="20 90" Element="6" Radical="Singlet" NumHydrogens="2"/></fragment><scheme "#,
        )
        .replace(r#"ReactionStepReactants="2""#, r#"ReactionStepReactants="2 50""#);
    let singlet = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
    let triplet =
        read_chem_draw(xml.replace("Singlet", "Triplet").as_bytes(), Format::Cdxml).unwrap();
    assert_eq!(triplet.summary.ready, 2);
    assert_eq!(
        triplet.steps[0].reactants[1].smiles.as_deref(),
        Some("[CH2]")
    );

    let row = &singlet.steps[0];
    assert_eq!(row.status, Status::Partial);
    assert_eq!(row.reactants[1].source.object_id, Some(50));
    assert_eq!(row.reactants[1].smiles, None);
    assert!(matches!(row.diagnostics.as_slice(), [d] if
        d.field == "reactants[1].smiles" && d.message.contains("singlet")));
    assert_eq!(row.reactants[0].smiles.as_deref(), Some("CCO"));
    assert_eq!(row.products, triplet.steps[0].products);
    assert_eq!(singlet.steps[1], triplet.steps[1]);
    assert_eq!(singlet.links, triplet.links);
}

#[test]
fn a_variable_label_is_not_a_molecular_identifier() {
    for atom in [
        r#"<n id="51" p="90 90" NodeType="GenericNickname" GenericNickname="A"/>"#,
        r#"<n id="51" p="90 90" NodeType="Unspecified" Element="0"/>"#,
        r#"<n p="90 90" NodeType="Unspecified" Element="0"><t><s>R1</s></t></n>"#,
    ] {
        let xml = CHAIN
            .replace(
                "<scheme ",
                &format!(r#"<fragment id="50">{atom}</fragment><scheme "#),
            )
            .replace("ReactionStepProducts=\"23\"", "ReactionStepProducts=\"50\"");
        let result = read_chem_draw(xml.as_bytes(), Format::Cdxml).unwrap();
        assert_eq!(result.summary.ready, 1);
        let step = &result.steps[1];
        assert_eq!(step.status, Status::Partial);
        assert_eq!(step.products[0].source.object_id, Some(50));
        assert_eq!(step.products[0].smiles, None);
        assert_eq!(step.diagnostics[0].field, "products[0].smiles");
        assert_eq!(step.reactants[0].smiles.as_deref(), Some("CC=O"));
    }
}

#[test]
fn moving_the_arrows_and_reordering_steps_preserves_the_route() {
    let first = r#"<step id="25" ReactionStepReactants="2" ReactionStepProducts="22" ReactionStepArrows="20" />"#;
    let second = r#"<step id="26" ReactionStepReactants="22" ReactionStepProducts="23" ReactionStepArrows="21" />"#;
    let moved = CHAIN
        .replace(&format!("{first}{second}"), &format!("{second}{first}"))
        .replace("51.600000 0\"", "300.000000 0\"");
    assert!(moved.contains(&format!("{second}{first}")));
    let expected = read_chem_draw(CHAIN.as_bytes(), Format::Cdxml).unwrap();
    assert_eq!(expected.summary.ready, 2);
    assert_eq!(expected.links.len(), 1);
    assert_eq!(
        read_chem_draw(moved.as_bytes(), Format::Cdxml).unwrap(),
        expected
    );
    let mut binary = read_chem_draw(BINARY_CHAIN, Format::Cdx).unwrap();
    binary.format = Format::Cdxml;
    assert_eq!(binary, expected);
}

#[test]
fn expanded_nickname_and_stereo_in_paired_structures() {
    let xml = r#"<CDXML BondLength="30"><page id="1">
<fragment id="2"><n id="3" p="0 0" Element="6"/>
<n id="4" p="30 0" NodeType="Nickname">
<fragment id="5"><n id="6" p="0 0" NodeType="ExternalConnectionPoint"/>
<n id="7" p="30 0"/><n id="8" p="60 0"/>
<b id="9" B="6" E="7"/><b id="10" B="7" E="8"/></fragment><t><s>Et</s></t>
</n><b id="11" B="3" E="4"/></fragment>
<arrow id="12" Tail3D="90 0 0" Head3D="150 0 0" ArrowheadHead="Full" ArrowheadTail="None" ArrowheadType="Solid" FillType="None"/>
<fragment id="13"><n id="14" p="210 0"/><n id="15" p="210 -30" Element="9"/>
<n id="16" p="180 15" Element="17"/><n id="17" p="240 15" Element="35"/>
<b id="18" B="14" E="15" Display="WedgeBegin"/><b id="19" B="14" E="16"/><b id="20" B="14" E="17"/>
</fragment>
<scheme id="21"><step id="22" ReactionStepReactants="2" ReactionStepProducts="13" ReactionStepArrows="12"/></scheme>
</page></CDXML>"#;
    let mut names = vec![];
    for drawing in [xml.to_owned(), xml.replace("WedgeBegin", "WedgedHashBegin")] {
        let result = read_chem_draw(drawing.as_bytes(), Format::Cdxml).unwrap();
        let mut binary = read_chem_draw(&exchange::to_cdx(&drawing).unwrap(), Format::Cdx).unwrap();
        binary.format = Format::Cdxml;
        assert_eq!(binary, result);
        let row = &result.steps[0];
        assert_eq!(row.reactants[0].smiles.as_deref(), Some("CCC"));
        assert_eq!(row.reactants[0].source.drawing_ids.len(), 3);
        names.push(row.products[0].smiles.clone().unwrap());
    }
    names.sort();
    assert_eq!(names, ["F[C@@H](Cl)Br", "F[C@H](Cl)Br"]);
}
