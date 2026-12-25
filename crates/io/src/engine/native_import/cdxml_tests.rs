use super::*;
use crate::engine::LocalEngine;

const ANY_ATOM_NOTICE: &str = "Drawing imported with A/a as labelled dummy atoms; only the labels are kept, not their any-atom (non-hydrogen) query meaning. Molecular properties are unavailable";
const VARIABLE_NOTICE: &str = "Drawing imported with variable labels as uninterpreted atom text; query semantics and molecular properties are unavailable";
const AA_FIXTURE: &str = include_str!("../../../../../tests/fixtures/aa-nicknames.cdxml");

fn nickname(label: &str, attributes: &str) -> String {
    format!(
        "<CDXML><page><fragment id='1'>\
         <n id='2' p='0 0' NodeType='GenericNickname' GenericNickname='{label}' {attributes}/>\
         </fragment></page></CDXML>"
    )
}

#[tokio::test]
async fn cdxml_any_atom_nicknames_import_as_labelled_dummies_with_warning() {
    let engine = LocalEngine::in_process();
    for label in ["A", "a"] {
        let response = engine
            .request(Request::import("cdxml", &nickname(label, "")))
            .await
            .unwrap();
        assert!(response.analysis.is_none());
        assert_eq!(response.warnings, [ANY_ATOM_NOTICE]);
        let document = response.document.unwrap();
        document.validate().unwrap();
        assert_eq!(document.atoms.len(), 1);
        let atom = &document.atoms[0];
        assert_eq!(atom.element, "*");
        assert_eq!(atom.display.variable.as_deref(), Some(label));
        assert!(atom.no_implicit);
        assert_eq!(atom.label_h, 0);
    }
}

#[tokio::test]
async fn errors_for_a_binary_chemdraw_file_name_cdx() {
    let engine = LocalEngine::in_process();
    for (xml, expected) in [
        (
            nickname("Q", "Charge='1'"),
            "CDX contains unsupported chemistry: query atom",
        ),
        (
            "<CDXML><page><n id='1' NodeType='Fragment'/></page></CDXML>".into(),
            "Invalid CDX: An abbreviation needs its explicit chemical definition",
        ),
    ] {
        let bytes = crate::exchange::to_cdx(&xml).unwrap();
        let error = crate::formats::read_with_engine(bytes, "cdx", &engine)
            .await
            .unwrap_err();
        assert_eq!(error, expected);
    }
}

#[tokio::test]
async fn cdxml_query_labels_require_an_unambiguous_drawing_placeholder() {
    let engine = LocalEngine::in_process();
    for label in ["Rfoo", "R-2", "R1X", "R12345678901234567890123456789012"] {
        let error = engine
            .request(Request::import("cdxml", &nickname(label, "")))
            .await
            .unwrap_err();
        assert!(
            error.contains("CDXML contains unsupported chemistry: query atom"),
            "{label}: {error}"
        );
    }
    for label in ["R", "X", "Q", "M", "MH", "R1", "R12"] {
        let response = engine
            .request(Request::import("cdxml", &nickname(label, "")))
            .await
            .unwrap();
        assert!(response.analysis.is_none());
        assert_eq!(response.warnings, [VARIABLE_NOTICE]);
        let document = response.document.unwrap();
        assert_eq!(document.atoms[0].element, "*");
        assert_eq!(document.atoms[0].display.variable.as_deref(), Some(label));
        for attributes in [
            "Element='6'",
            "Charge='1'",
            "Isotope='2'",
            "NumHydrogens='1'",
            "Radical='Doublet'",
        ] {
            let error = engine
                .request(Request::import("cdxml", &nickname(label, attributes)))
                .await
                .unwrap_err();
            assert!(
                error.contains("CDXML contains unsupported chemistry: query atom"),
                "{label} {attributes}: {error}"
            );
        }
    }
}

#[tokio::test]
async fn cdxml_aa_fixture_imports_connected_labels_and_survives_native_roundtrip() {
    // The old application path passed this unchanged to molecular preparation,
    // where exact A refused the whole import.
    let error = cdxml::prepare_cdxml(AA_FIXTURE).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("CDXML contains unsupported chemistry: query atom")
    );
    let response = LocalEngine::in_process()
        .request(Request::import("cdxml", AA_FIXTURE))
        .await
        .unwrap();
    assert!(response.analysis.is_none());
    assert_eq!(response.warnings, [ANY_ATOM_NOTICE]);
    let document = response.document.unwrap();
    document.validate().unwrap();
    assert_eq!(document.atoms.len(), 5);
    assert_eq!(document.bonds.len(), 4);
    assert_eq!(
        document
            .atoms
            .iter()
            .map(|atom| atom.element.as_str())
            .collect::<Vec<_>>(),
        ["C", "C", "O", "*", "*"]
    );
    for (index, label, neighbor) in [(3, "A", 0), (4, "a", 1)] {
        let atom = &document.atoms[index];
        assert_eq!(atom.display.variable.as_deref(), Some(label));
        let neighbor = document.atoms[neighbor].id;
        assert!(document.bonds.iter().any(|bond| {
            bond.order == 1
                && ((bond.a, bond.b) == (atom.id, neighbor)
                    || (bond.b, bond.a) == (atom.id, neighbor))
        }));
    }
    let reopened = Document::from_native_file(&document.file_json().unwrap()).unwrap();
    assert_eq!(reopened, document.current());

    for label in ["Q", "M", "MH"] {
        let xml = AA_FIXTURE.replace(
            "GenericNickname=\"a\"",
            &format!("GenericNickname=\"{label}\""),
        );
        let response = LocalEngine::in_process()
            .request(Request::import("cdxml", &xml))
            .await
            .unwrap();
        assert_eq!(response.warnings, [VARIABLE_NOTICE]);
        let doc = response.document.unwrap();
        assert_eq!(doc.atoms[3].display.variable.as_deref(), Some("A"));
        assert_eq!(doc.atoms[4].display.variable.as_deref(), Some(label));
    }
}

#[tokio::test]
async fn cdxml_query_labels_do_not_replace_link_nodes() {
    let xml = r#"<CDXML><page id="1"><fragment id="2">
        <n id="3" p="0 0"/>
        <n id="4" p="30 0" NodeType="GenericNickname" GenericNickname="Q"
           LinkCountLow="1" LinkCountHigh="3"/>
        <n id="5" p="60 0"/>
        <b id="6" B="3" E="4"/><b id="7" B="4" E="5"/>
        </fragment></page></CDXML>"#;
    let error = LocalEngine::in_process()
        .request(Request::import("cdxml", xml))
        .await
        .unwrap_err();
    assert!(error.contains("generic-nickname link nodes"), "{error}");
}

#[tokio::test]
async fn cdxml_unspecified_labels_keep_the_authored_isotope_through_copy() {
    let engine = LocalEngine::in_process();
    for label in ["Foo", "R2"] {
        let xml = format!(
            r#"<CDXML><page><fragment id="1">
            <n id="2" p="0 0" NodeType="Unspecified" Element="0" Isotope="13">
              <t><s>{label}</s></t>
            </n></fragment></page></CDXML>"#
        );
        let response = engine
            .request(Request::import("cdxml", &xml))
            .await
            .unwrap();
        let doc = response.document.unwrap();
        assert_eq!(doc.atoms[0].isotope, 13, "{label}");
        let saved = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
        let (clipboard, _) = crate::exchange::drawing::write_clipboard(&saved).unwrap();
        let copy = engine
            .request(Request::import("cdxml", &clipboard))
            .await
            .unwrap();
        let drawing = copy.document.unwrap();
        assert_eq!(drawing.atoms[0].display.variable.as_deref(), Some(label));
        assert_eq!(drawing.atoms[0].isotope, 13, "{label}");
    }
}

#[tokio::test]
async fn chemdraw_numbered_query_labels_survive_open_save_and_copy_as_text() {
    use crate::atom_labels::LabelAttachment;
    use crate::typography::{Script, ScriptRun};
    let xml = include_str!("../../../../../tests/fixtures/chemdraw-query-labels/phenyl.cdxml")
        .replacen("<t>", r#"<t LabelJustification="Right">"#, 1)
        .replace(r#"face="32""#, r#"face="64""#);
    let engine = LocalEngine::in_process();
    for (format, bytes) in [
        ("cdxml", xml.as_bytes().to_vec()),
        ("cdx", crate::exchange::to_cdx(&xml).unwrap()),
    ] {
        let (doc, warnings) = crate::formats::read_with_warnings(bytes, format, &engine)
            .await
            .unwrap();
        assert_eq!(warnings, [VARIABLE_NOTICE]);
        assert_eq!((doc.atoms.len(), doc.bonds.len()), (8, 8));
        for (idx, site, label) in [(6, 0, "R1"), (7, 3, "Q")] {
            let atom = &doc.atoms[idx];
            assert_eq!(atom.display.variable.as_deref(), Some(label));
            assert_eq!(atom.element, "*");
            assert_eq!(atom.isotope, 0);
            assert!(atom.no_implicit);
            assert!(
                doc.bonds
                    .iter()
                    .any(|b| b.a == doc.atoms[site].id && b.b == atom.id)
            );
        }
        let display = &doc.atoms[6].display;
        assert_eq!(display.label_attachment, LabelAttachment::Right);
        assert_eq!(
            display.label_scripts,
            [ScriptRun {
                start: 1,
                end: 2,
                script: Script::Superscript
            }]
        );
        let reopened = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
        assert_eq!(reopened, doc.current());
        let (clipboard, _) = crate::exchange::drawing::write_clipboard(&doc).unwrap();
        let copied = engine
            .request(Request::import("cdxml", &clipboard))
            .await
            .unwrap();
        assert!(copied.analysis.is_none());
        let copy = copied.document.unwrap();
        assert_eq!(copy.atoms[6].display.variable.as_deref(), Some("R1"));
        assert_eq!(copy.atoms[6].isotope, 0);
        assert_eq!(copy.atoms[6].display.label_scripts, display.label_scripts);
    }
}
