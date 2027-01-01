use super::*;
fn model(id: &str, default: bool) -> Model {
    serde_json::from_value(serde_json::json!({"model":id,"displayName":id,"isDefault":default,"defaultReasoningEffort":"medium","supportedReasoningEfforts":[{"reasoningEffort":"medium","description":"Balanced"}]})).unwrap()
}
#[test]
fn local_model_selection_never_uses_the_codex_preference() {
    let mut prefs = Preferences::parse(br#"{"model":"account","auto_apply":true}"#).unwrap();
    assert!(!prefs.local);
    assert_eq!(prefs.local_url, "http://127.0.0.1:1234/v1");
    assert_eq!(prefs.chosen_model(), Some("account"));
    let models = vec![
        model("server-default", true),
        model(DEFAULT_MODEL, false),
        model("other", false),
    ];
    prefs.local = true;
    assert_eq!(prefs.resolve(&models).unwrap().id, "server-default");
    assert!(prefs.resolve(&[]).unwrap_err().contains("local server"));
    prefs.local_model = Some("other".into());
    prefs.local_url = "http://127.0.0.1:8080/v1".into();
    let mut loaded = Preferences::parse(&serde_json::to_vec(&prefs).unwrap()).unwrap();
    assert_eq!(loaded.local_url, prefs.local_url);
    assert_eq!(loaded.resolve(&models).unwrap().id, "other");
    loaded.local = false;
    assert_eq!(loaded.chosen_model(), Some("account"));
    assert!(loaded.resolve(&models).is_err());
}

#[test]
fn default_prefers_gpt_6_2_sol_but_explicit_choice_survives_refresh() {
    let mut models = vec![model("gpt-5.6-sol", true), model("gpt-6-sol", false)];
    let mut prefs = Preferences::default();
    assert_eq!(prefs.resolve(&models).unwrap().id, "gpt-5.6-sol");
    models.push(model("gpt-6.2-astra", false));
    assert_eq!(prefs.resolve(&models).unwrap().id, "gpt-5.6-sol");
    models.push(model("gpt-6.2-sol", false));
    assert_eq!(prefs.resolve(&models).unwrap().id, "gpt-6.2-sol");
    models.push(model("gpt-6.3", false));
    assert_eq!(prefs.resolve(&models).unwrap().id, "gpt-6.2-sol");
    prefs.model = Some("gpt-5.6-sol".into());
    let persisted: Preferences =
        serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
    assert_eq!(persisted.resolve(&models).unwrap().id, "gpt-5.6-sol");
    models.remove(0);
    assert!(persisted.resolve(&models).is_err());
    assert!(prefs.resolve(&[]).is_err());
}
#[test]
fn unsupported_effort_uses_the_models_advertised_default() {
    let model = model("gpt-6-astra", false);
    let mut prefs = Preferences::default();
    prefs.efforts.insert(model.id.clone(), "unsupported".into());
    assert_eq!(prefs.effort(&model), "medium");
    assert_eq!(latest(&[]), None);
    assert_eq!(generation("gpt-10.2-test"), vec![10, 2]);
}
#[test]
fn new_preferences_use_standard_low_and_keep_explicit_overrides() {
    let mut model = model("gpt-6-astra", false);
    model.efforts.push(Effort {
        id: "low".into(),
        description: "Fast".into(),
    });
    model.tiers.push(ServiceTier {
        id: "priority".into(),
        name: "Fast".into(),
        description: "Increased usage".into(),
    });
    model.default_tier = Some("priority".into());
    let mut prefs = Preferences::default();
    assert_eq!(prefs.effort(&model), "low");
    assert_eq!(prefs.tier(&model), Some("default"));
    prefs.efforts.insert(model.id.clone(), "medium".into());
    prefs.tiers.insert(model.id.clone(), "priority".into());
    assert_eq!(prefs.effort(&model), "medium");
    assert_eq!(prefs.tier(&model), Some("priority"));
}
#[test]
fn unreadable_preferences_are_set_aside_before_a_save_replaces_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assistant-preferences.json");
    let newer = br#"{"auto_apply":"a-value-from-a-newer-build","model":"gpt-6-astra"}"#;
    std::fs::write(&path, newer).unwrap();
    let loaded = Preferences::load_from(&path);
    assert_eq!(loaded.model, None);
    // Loading alone leaves the newer build's file in place.
    assert_eq!(std::fs::read(&path).unwrap(), newer);
    loaded.save_to(&path).unwrap();
    let bad = dir.path().join("assistant-preferences.json.bad");
    assert_eq!(std::fs::read(&bad).unwrap(), newer);

    // Saving over a readable file or a missing one keeps no copy.
    std::fs::remove_file(&bad).unwrap();
    loaded.save_to(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    loaded.save_to(&path).unwrap();
    assert!(!bad.exists());

    // A file too large to read is kept too, even when it is valid JSON.
    let mut large = b"{}".to_vec();
    large.resize(65536, b' ');
    std::fs::write(&path, &large).unwrap();
    loaded.save_to(&path).unwrap();
    assert_eq!(std::fs::read(&bad).unwrap().len(), 65536);
}
#[test]
fn a_save_keeps_an_unreadable_file_when_its_copy_cannot_be_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assistant-preferences.json");
    let newer = br#"{"auto_apply":"a-value-from-a-newer-build","model":"gpt-6-astra"}"#;
    std::fs::write(&path, newer).unwrap();
    // A directory of the copy's name blocks writing it.
    std::fs::create_dir(dir.path().join("assistant-preferences.json.bad")).unwrap();
    let loaded = Preferences::load_from(&path);
    assert!(loaded.save_to(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), newer);
}
