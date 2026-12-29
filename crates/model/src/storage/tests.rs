use super::*;
#[test]
fn unverified_browser_owners_stay_protected() {
    browser::install(
        [],
        Box::new(|_| {}),
        "this-page".into(),
        ["another-page".into()],
    );
    assert!(browser::open("this-page") && browser::open("another-page"));
    assert!(!browser::open("closed-page"));
    browser::set_open_sessions(None);
    assert!(
        browser::session().is_some(),
        "A query failure does not revoke this page's held lock"
    );
    assert!(!browser::owners_verified());
    browser::set_session_lock(false);
    assert_eq!(
        browser::session(),
        None,
        "An unprotected owner must not publish new drafts"
    );
    assert!(browser::write("recovery/this-page-new.json", b"unprotected draft").is_err());
    assert!(browser::files("recovery").is_empty());
    assert!(
        browser::write("appearance.json", b"{}").is_ok(),
        "Unrelated settings remain writable"
    );
    assert!(
        browser::open("closed-page"),
        "No ownership query means no destructive assumptions"
    );
    browser::set_open_sessions(Some(vec!["another-page".into()]));
    assert!(browser::owners_verified());
    assert_eq!(
        browser::session(),
        None,
        "An owner query cannot acquire this page's lock"
    );
    assert!(browser::open("another-page"));
    assert!(!browser::open("closed-page"));
}
#[test]
fn save_names_keep_explicit_suffixes_and_gain_missing_format_extensions() {
    for (name, extension, expected) in [
        ("Ethanol", "rsk", "Ethanol.rsk"),
        ("Ethanol.", "rsk", "Ethanol.rsk"),
        ("Ethanol.RSK", "rsk", "Ethanol.RSK"),
        ("Ethanol.RESHIKI", "rsk", "Ethanol.RESHIKI"),
        ("Ethanol.moruno", "rsk", "Ethanol.moruno"),
        ("drawing.custom", "rsk", "drawing.custom"),
        ("反応 図", "svg", "反応 図.svg"),
        ("figure", "pdf", "figure.pdf"),
        ("picture", "png", "picture.png"),
        ("structures", "smi", "structures.smi"),
        (
            "templates",
            "reshiki-templates",
            "templates.reshiki-templates",
        ),
    ] {
        let parent = Path::new("folder.with.dots");
        assert_eq!(
            with_default_extension(&parent.join(name), extension),
            parent.join(expected)
        );
    }
}
#[test]
fn replacing_a_longer_document_does_not_leave_old_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("drawing.reshiki");
    write_atomic(&path, b"previous long document").unwrap();
    write_atomic(&path, b"{}").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"{}");
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
}
#[cfg(unix)]
#[test]
fn saving_keeps_the_file_mode_and_writes_through_a_symbolic_link() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let usual = directory.path().join("usual");
    std::fs::write(&usual, b"").unwrap();
    let draft = directory.path().join("draft.reshiki");
    write_atomic(&draft, b"private").unwrap();
    assert_eq!(mode(&draft), 0o600, "an application file stays private");
    let path = directory.path().join("drawing.reshiki");
    write_saved(&path, b"first").unwrap();
    assert_eq!(
        mode(&path),
        mode(&usual),
        "a saved file gets the usual mode"
    );
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    write_saved(&path, b"second").unwrap();
    assert_eq!(mode(&path), 0o640);
    write_atomic(&path, b"second").unwrap();
    assert_eq!(mode(&path), 0o640);
    let link = directory.path().join("link.reshiki");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    write_atomic(&link, b"third").unwrap();
    assert!(link.is_symlink());
    assert_eq!(std::fs::read(&path).unwrap(), b"third");
    assert_eq!(mode(&path), 0o640);
}
#[cfg(unix)]
#[test]
fn saving_through_a_link_whose_target_is_gone_recreates_the_target() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir(directory.path().join("drawings")).unwrap();
    let link = directory.path().join("link.reshiki");
    std::os::unix::fs::symlink("drawings/drawing.reshiki", &link).unwrap();
    write_saved(&link, b"saved").unwrap();
    assert!(link.is_symlink());
    let target = directory.path().join("drawings/drawing.reshiki");
    assert_eq!(std::fs::read(&target).unwrap(), b"saved");

    // A chain of links keeps every link, each relative to its own folder, and
    // a loop is refused untouched.
    std::fs::create_dir(directory.path().join("links")).unwrap();
    let chain = directory.path().join("links/chain.reshiki");
    std::os::unix::fs::symlink("../link.reshiki", &chain).unwrap();
    std::fs::remove_file(&target).unwrap();
    write_saved(&chain, b"chained").unwrap();
    assert!(chain.is_symlink() && link.is_symlink());
    assert_eq!(std::fs::read(&target).unwrap(), b"chained");
    let a = directory.path().join("a.reshiki");
    let b = directory.path().join("b.reshiki");
    std::os::unix::fs::symlink("b.reshiki", &a).unwrap();
    std::os::unix::fs::symlink("a.reshiki", &b).unwrap();
    assert!(write_saved(&a, b"loop").is_err());
    assert!(a.is_symlink() && b.is_symlink());
}
#[test]
fn desktop_data_files_are_the_file_system() {
    let directory = tempfile::tempdir().unwrap();
    let themes = directory.path().join("themes");
    create_dir_all(&themes).unwrap();
    write_atomic(&themes.join("a.reshiki-theme"), b"a").unwrap();
    rename(
        &themes.join("a.reshiki-theme"),
        &themes.join("b.reshiki-theme"),
    )
    .unwrap();
    assert_eq!(read_dir(&themes).unwrap(), [themes.join("b.reshiki-theme")]);
    assert_eq!(read(&themes.join("b.reshiki-theme")).unwrap(), b"a");
    remove_file(&themes.join("b.reshiki-theme")).unwrap();
    assert_eq!(
        read(&themes.join("b.reshiki-theme")).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    assert_eq!(browser_data_directory(), None);
    // A replacement removes the old file, and an old file already gone is fine.
    write_atomic(&themes.join("old.json"), b"old").unwrap();
    write_replacing(
        &themes.join("new.json"),
        b"new",
        Some(&themes.join("old.json")),
    )
    .unwrap();
    assert_eq!(read_dir(&themes).unwrap(), [themes.join("new.json")]);
    write_replacing(
        &themes.join("new.json"),
        b"newer",
        Some(&themes.join("old.json")),
    )
    .unwrap();
    assert_eq!(read(&themes.join("new.json")).unwrap(), b"newer");
}
#[test]
fn browser_keys_are_paths_under_the_browser_root() {
    let root = Path::new(BROWSER_ROOT);
    assert_eq!(browser::key(root).as_deref(), Some(""));
    assert_eq!(
        browser::key(&root.join("themes").join("a.reshiki-theme")).as_deref(),
        Some("themes/a.reshiki-theme")
    );
    assert_eq!(browser::key(&root.join("..").join("x")), None);
    assert_eq!(browser::key(Path::new("/tmp/appearance.json")), None);
    assert_eq!(browser::key(Path::new("Browser storage2/x")), None);
}
#[test]
fn browser_storage_keeps_each_change_and_lists_one_folder() {
    use std::{cell::RefCell, rc::Rc};
    // Without storage, nothing can be written.
    assert!(browser::write("appearance.json", b"{}").is_err());
    let kept = Rc::new(RefCell::new(Vec::new()));
    let sink = kept.clone();
    assert_eq!(browser::session(), None);
    browser::install(
        [("themes/a.reshiki-theme".to_owned(), b"a".to_vec())],
        Box::new(move |changes| {
            let changes: Vec<_> = changes
                .iter()
                .map(|change| {
                    (
                        change.key.to_owned(),
                        change.bytes.map(<[u8]>::to_vec),
                        change.previous.map(<[u8]>::to_vec),
                    )
                })
                .collect();
            sink.borrow_mut().push(changes)
        }),
        "s1".into(),
        ["s2".to_owned()],
    );
    assert_eq!(browser::session().as_deref(), Some("s1"));
    assert!(browser::open("s1") && browser::open("s2") && !browser::open("s3"));
    browser::write("themes/b.reshiki-theme", b"b").unwrap();
    browser::write("themes/.deleted/1/c.reshiki-theme", b"c").unwrap();
    browser::write("appearance.json", b"{}").unwrap();
    assert_eq!(
        browser::list("themes"),
        ["a.reshiki-theme", "b.reshiki-theme"]
    );
    assert_eq!(browser::list(""), ["appearance.json"]);
    browser::rename("themes/a.reshiki-theme", "themes/d.reshiki-theme").unwrap();
    assert_eq!(browser::read("themes/d.reshiki-theme").unwrap(), b"a");
    assert_eq!(
        browser::read("themes/a.reshiki-theme").unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    // Another tab's change is remembered but not written back.
    browser::changed("templates.json", Some(b"[]".to_vec()));
    assert_eq!(browser::read("templates.json").unwrap(), b"[]");
    let keys: Vec<_> = browser::files("themes")
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    assert_eq!(
        keys,
        [
            "themes/.deleted/1/c.reshiki-theme",
            "themes/b.reshiki-theme",
            "themes/d.reshiki-theme"
        ]
    );
    let kept = kept.borrow();
    let kept: Vec<Vec<_>> = kept
        .iter()
        .map(|changes| {
            changes
                .iter()
                .map(|(key, bytes, previous)| (key.as_str(), bytes.as_deref(), previous.as_deref()))
                .collect()
        })
        .collect();
    // A rename is one change of two files.
    assert_eq!(
        kept,
        [
            vec![("themes/b.reshiki-theme", Some(&b"b"[..]), None)],
            vec![("themes/.deleted/1/c.reshiki-theme", Some(&b"c"[..]), None)],
            vec![("appearance.json", Some(&b"{}"[..]), None)],
            vec![
                ("themes/d.reshiki-theme", Some(&b"a"[..]), None),
                ("themes/a.reshiki-theme", None, Some(&b"a"[..])),
            ],
        ]
    );
}
#[test]
fn a_change_that_was_not_kept_goes_back_unless_replaced() {
    browser::install(
        [("appearance.json".to_owned(), b"1".to_vec())],
        Box::new(|_| {}),
        "s1".into(),
        [],
    );
    browser::write("appearance.json", b"2").unwrap();
    // Another page kept 3 first: this page's 2 gives way to it.
    browser::settle("appearance.json", Some(b"2"), Some(b"3".to_vec()));
    assert_eq!(browser::read("appearance.json").unwrap(), b"3");
    // A failure of an older change leaves a later one alone.
    browser::write("appearance.json", b"4").unwrap();
    browser::settle("appearance.json", Some(b"2"), Some(b"1".to_vec()));
    assert_eq!(browser::read("appearance.json").unwrap(), b"4");
    browser::settle("appearance.json", Some(b"4"), None);
    assert!(browser::read("appearance.json").is_err());
    // A removal that fails puts the file back.
    browser::write("templates.json", b"[]").unwrap();
    browser::remove("templates.json").unwrap();
    assert_eq!(
        browser::remove("templates.json").unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    browser::settle("templates.json", None, Some(b"[]".to_vec()));
    assert_eq!(browser::read("templates.json").unwrap(), b"[]");
}

#[test]
fn files_written_together_stop_at_the_first_failure() {
    let dir = tempfile::tempdir().unwrap();
    let [style, refused, settings] =
        ["style", "refused", "settings"].map(|name| dir.path().join(name));
    std::fs::create_dir(&refused).unwrap();
    std::fs::write(&settings, b"before").unwrap();
    let files = [&style, &refused, &settings].map(|path| (path.clone(), b"after".to_vec()));
    assert!(write_all(&files).is_err());
    assert_eq!(std::fs::read(&style).unwrap(), b"after");
    assert_eq!(std::fs::read(&settings).unwrap(), b"before");
    std::fs::remove_dir(&refused).unwrap();
    write_all(&files).unwrap();
    assert_eq!(std::fs::read(&settings).unwrap(), b"after");
}

/// A migrated style and the preferences that give it up are one change, so a
/// full browser storage cannot keep only the second.
#[test]
fn browser_changes_made_together_reach_the_page_storage_together() {
    use std::{cell::RefCell, rc::Rc};
    let batches: Rc<RefCell<Vec<Vec<String>>>> = Rc::default();
    let seen = batches.clone();
    browser::install(
        [("appearance.json".to_owned(), b"legacy".to_vec())],
        Box::new(move |changes| {
            seen.borrow_mut()
                .push(changes.iter().map(|change| change.key.to_owned()).collect());
        }),
        "page".into(),
        [],
    );
    let style = "styles/style-lab.reshiki-style";
    browser::apply(&[(style, Some(b"lab")), ("appearance.json", Some(b"moved"))]).unwrap();
    assert_eq!(*batches.borrow(), [[style, "appearance.json"]]);
    // As the page does when its storage refuses the transaction.
    browser::settle(style, Some(b"lab"), None);
    browser::settle("appearance.json", Some(b"moved"), Some(b"legacy".to_vec()));
    assert!(browser::read(style).is_err());
    assert_eq!(browser::read("appearance.json").unwrap(), b"legacy");
}
