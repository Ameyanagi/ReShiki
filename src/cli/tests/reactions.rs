use super::*;

#[tokio::test]
async fn recorded_reactions_preserve_the_source_and_report_unassigned_arrows() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("route.rsk");
    let initial = include_bytes!("../../../tests/fixtures/chemdraw-arrows/reaction-source.rsk");
    std::fs::write(&file, initial).unwrap();
    let input = file.to_str().unwrap();
    let (code, json, error) = call(&["reactions", input]).await;
    assert_eq!(code, SUCCESS, "{error}");
    let value: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["version"], 1);
    assert_eq!(value["format"], "rsk");
    assert_eq!(value["summary"]["ready"], 2);
    assert_eq!(value["links"].as_array().unwrap().len(), 1);
    let path = dir.path().join("route.json");
    let output = path.to_str().unwrap();
    let save = ["reactions", input, "-o", output];
    let (code, stdout, error) = call(&save).await;
    assert_eq!(code, SUCCESS, "{error}");
    assert!(stdout.is_empty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), json);
    assert_eq!(call(&save).await.0, FAILURE);
    assert_eq!(
        call(&["reactions", input, "-o", input, "--force"]).await.0,
        USAGE
    );
    assert_eq!(std::fs::read(&file).unwrap(), initial);
    let mut unassigned = crate::document::Document::from_native_file(initial).unwrap();
    unassigned.reactions.clear();
    std::fs::write(&file, unassigned.file_json().unwrap()).unwrap();
    let (code, _, error) = call(&["reactions", input, "-o", output, "--force"]).await;
    assert_eq!(code, SUCCESS, "{error}");
    let value: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(value["summary"]["incomplete"], true);
    assert_eq!(
        value["summary"]["unassigned_arrows"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(value["steps"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn recorded_reactions_preserve_chemdraw_object_ids_in_both_formats() {
    for format in ["cdx", "cdxml"] {
        let input = format!(
            "tests/fixtures/chemdraw-import-corpus/supported/037-reaction-scheme-1.{format}"
        );
        let (code, json, error) = call(&["reactions", &input]).await;
        assert_eq!(code, SUCCESS, "{error}");
        let value: Value = serde_json::from_str(&json).unwrap();
        let step = &value["steps"][0];
        assert_eq!(value["format"], format);
        assert_eq!(step["page_id"], 1);
        assert_eq!(step["scheme_id"], 20);
        assert_eq!(step["id"], 21);
        assert_eq!(step["arrows"][0]["object_id"], 16);
        assert_eq!(step["reactants"][0]["smiles"], "CCO");
    }
}

#[test]
fn recorded_reactions_only_accept_drawing_inputs_and_separate_json_outputs() {
    for tokens in [
        &["reactions"][..],
        &["reactions", "-"],
        &["reactions", "in.mol"],
        &["reactions", "in.rsk", "--force"],
        &["reactions", "in.rsk", "-o", "out.rsk"],
        &["reactions", "in.cdx", "other.cdx"],
    ] {
        assert!(parsed(tokens).is_err(), "{tokens:?}");
    }
}
