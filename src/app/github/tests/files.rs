//! Every chemistry file in the picker, Insert, big folders, and the Tiles
//! and Tree views.
use super::*;
use iced::keyboard::{Key, key::Named};

const MOL: &str = include_str!("../../../../tests/fixtures/carbonyl-rotation/acetophenone.mol");
const BENZENE: &str = "benzene
  ReShiki test

  6  6  0  0  0  0  0  0  0  0999 V2000
    1.4000    0.0000    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0
    0.7000    1.2124    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0
   -0.7000    1.2124    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0
   -1.4000    0.0000    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0
   -0.7000   -1.2124    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0
    0.7000   -1.2124    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0
  1  2  1  0
  2  3  2  0
  3  4  1  0
  4  5  2  0
  5  6  1  0
  6  1  2  0
M  END
";

fn picker(app: &mut App, action: picker::Action) -> Task<Message> {
    app.update(Message::GitHub(Action::Picker(action)))
}

/// The picker on `repo()` as tiles, its top folder listed with `names` (a
/// trailing `/` is a folder), every file's last change answered: by `date` of
/// its path, or unknown.
fn files_at(app: &mut App, names: &[&str], date: impl Fn(&str) -> Option<String>) {
    app.github.repos = vec![repo()];
    app.github.prefs.tiles = true;
    let _ = picker(app, picker::Action::Show(Mode::Open));
    let _ = picker(app, picker::Action::PickRepo(repo().key));
    let entries = names.iter().map(|name| entry(name)).collect();
    let generation = picker_generation(app);
    let _ = picker(
        app,
        picker::Action::Listing(generation, Ok((None, sha('8'), entries))),
    );
    let asked: Vec<String> = the_picker(app).asked.iter().cloned().collect();
    for path in asked {
        let found = date(&path).map(|date| ("@alice".to_owned(), date));
        let _ = picker(app, picker::Action::Changed(generation, path, Ok(found)));
    }
}

fn entry(name: &str) -> gh::Entry {
    match name.strip_suffix('/') {
        Some(folder) => gh::Entry {
            name: folder.into(),
            sha: sha('9'),
            folder: true,
        },
        None => gh::Entry {
            name: name.into(),
            sha: sha('7'),
            folder: false,
        },
    }
}

/// The picker on `repo()` in the tree, the repository read whole: `paths`,
/// a trailing `/` for a folder.
fn tree_at(app: &mut App, paths: &[&str], truncated: bool) {
    app.github.repos = vec![repo()];
    let _ = picker(app, picker::Action::Show(Mode::Open));
    let _ = picker(app, picker::Action::PickRepo(repo().key));
    let _ = picker(app, picker::Action::View(true));
    let generation = picker_generation(app);
    let _ = picker(
        app,
        picker::Action::Listing(generation, Ok((None, sha('8'), vec![]))),
    );
    let entries = paths.iter().map(|path| entry(path)).collect();
    let _ = picker(
        app,
        picker::Action::Whole(generation, Ok((entries, truncated))),
    );
}

/// The tree's rows, indented two spaces a level.
fn rows(app: &App) -> Vec<String> {
    (the_picker(app).rows().iter())
        .map(|row| {
            let name = row.entry.name.rsplit('/').next().unwrap();
            format!("{}{name}", "  ".repeat(row.depth))
        })
        .collect()
}

fn selected_row(app: &App) -> Option<String> {
    the_picker(app).row.clone()
}

#[test]
fn every_chemistry_file_lists_with_its_format() {
    for (name, label) in [
        ("a.mol", Some("MOL")),
        ("b.SDF", Some("SDF")),
        ("c.cdxml", Some("CDXML")),
        ("d.cdx", Some("CDX")),
        ("e.rxn", Some("RXN")),
        ("f.smi", Some("SMI")),
        ("ring.rsk", None),
        ("ring.svg", None),
        ("notes.md", None),
    ] {
        assert_eq!(gh::format_label(name), label, "{name}");
        assert_eq!(gh::listed(name), label.is_some() || name.ends_with(".rsk"));
    }
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    let names = [
        "c.cdxml", "ring.rsk", "ring.svg", "notes.md", "a.mol", "b.sdf",
    ];
    files_at(&mut app, &names, |_| None);
    // Previews and other files are left out; the rest show at once.
    assert_eq!(
        picker_names(&app),
        ["a.mol", "b.sdf", "c.cdxml", "ring.rsk"]
    );
    assert_eq!(the_picker(&app).tiles().0, [0, 1, 2, 3]);
}

#[tokio::test]
async fn a_mol_opens_read_only_and_cmd_s_saves_a_copy_as_rsk() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    // A working copy of the same name is never what opens.
    let stray = workcopy::working_path(dir.path(), &repo().key, "phen.mol");
    std::fs::write(&stray, b"stray").unwrap();
    files_at(&mut app, &["phen.mol"], |_| None);
    let _ = picker(&mut app, picker::Action::Select(0));
    let _ = picker(&mut app, picker::Action::Open);
    assert!(app.github.dialog.is_some(), "{}", app.status);
    let request = app.github.seq;
    let download = api::Download {
        commit: sha('c'),
        blob: sha('b'),
        bytes: MOL.into(),
    };
    let downloaded =
        picker::Action::Downloaded(request, repo(), "phen.mol".into(), true, Ok(download));
    let task = picker(&mut app, downloaded);
    run(&mut app, task).await;
    let original = workcopy::old_path(dir.path(), &repo().key, &sha('c'), "phen.mol");
    assert_eq!(
        app.tab.path.as_deref(),
        Some(original.as_path()),
        "{}",
        app.status
    );
    assert_eq!(app.tab.doc.atoms.len(), 9);
    assert!(!app.edited(&app.tab));
    // Read only, not an old version: Send is Save a copy.
    let (label, detail, _) = app.github_send_row();
    assert_eq!(
        (label.as_str(), detail.as_str()),
        ("Save a copy…", "Read only")
    );
    let hint = app.github_tab(&app.tab, false).unwrap().hint;
    assert!(!hint.contains("Old version"));

    // Cmd+S: Save a copy, named as a drawing.
    let bytes = std::fs::read(&original).unwrap();
    let _ = app.update(Message::Save);
    let copy = the_picker(&app);
    assert!(copy.copy && copy.mode == Mode::SendTo);
    assert_eq!(copy.save_name, "phen");
    let generation = picker_generation(&app);
    let _ = picker(
        &mut app,
        picker::Action::Listing(generation, Ok((None, sha('8'), vec![]))),
    );
    let task = picker(&mut app, picker::Action::SendHere);
    run(&mut app, task).await;
    let saved = workcopy::working_path(dir.path(), &repo().key, "phen.rsk");
    assert_eq!(app.tab.path.as_deref(), Some(saved.as_path()));
    let saved = Document::from_native_file(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(saved.atoms.len(), 9);
    assert_eq!(
        std::fs::read(&original).unwrap(),
        bytes,
        "the original is untouched"
    );
}

#[test]
fn this_computer_suggests_a_drawing_name_for_a_file_save_cannot_write() {
    let (mut app, _) = App::new();
    for (path, name) in [
        ("/tmp/old/dppe.sdf", "dppe.rsk"),
        ("/tmp/old/salen.smi", "salen.rsk"),
        ("/tmp/caffeine.cdxml", "caffeine.cdxml"),
        ("/tmp/ring.rsk", "ring.rsk"),
    ] {
        app.tab.path = Some(path.into());
        assert_eq!(app.drawing_save_target(true).1, name);
    }
}

#[tokio::test]
async fn insert_puts_a_files_structures_in_the_drawing_as_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    app.tab.busy = false;
    let sdf = format!("{MOL}>  <Name>\nacetophenone\n\n$$$$\n{BENZENE}$$$$\n");
    for (name, bytes, atoms) in [("PPh3.mol", MOL.to_owned(), 9), ("dppe.sdf", sdf, 15)] {
        files_at(&mut app, &[name], |_| None);
        // Right-click selects the file and offers Insert into drawing.
        let _ = picker(&mut app, picker::Action::FileMenu(Some(name.into())));
        assert_eq!(the_picker(&app).selected, Some(0));
        let before = app.tab.doc.clone();
        let _ = picker(&mut app, picker::Action::Insert);
        assert!(app.github.dialog.is_none(), "Insert closes the picker");
        let (tab, epoch, revision) = (app.tab.id, app.tab.file_epoch, app.tab.revision);
        let fetched =
            picker::Action::Fetched(tab, epoch, revision, name.into(), Ok(bytes.into_bytes()));
        let task = picker(&mut app, fetched);
        run(&mut app, task).await;
        let after = app.tab.doc.clone();
        assert_eq!(
            after.atoms.len(),
            before.atoms.len() + atoms,
            "{}",
            app.status
        );
        // What was there stays where it was; what came in is selected, as a
        // paste is.
        assert!(before.atoms.iter().all(|atom| {
            after
                .atom(atom.id)
                .is_some_and(|kept| kept.position == atom.position && kept.element == atom.element)
        }));
        let new: Vec<u64> = (after.atoms.iter())
            .filter(|atom| before.atom(atom.id).is_none())
            .map(|atom| atom.id)
            .collect();
        assert!(new.iter().all(|id| app.tab.selected.contains(id)));
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before, "one Undo step");
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, after);
    }
}

#[test]
fn a_big_folder_shows_more_tiles_without_searching_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    let names: Vec<String> = (0..240).map(|n| format!("hit-{n:03}.mol")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    files_at(&mut app, &names, |_| None);
    let asked = the_picker(&app).asked.len();
    assert!(asked > 0 && asked < 30, "only the tiles on screen: {asked}");
    let shown = |app: &App| -> Vec<String> {
        let picker = the_picker(app);
        let (tiles, matching) = picker.tiles();
        let entries = picker.entries.as_ref().unwrap();
        assert_eq!(matching, 240);
        tiles.iter().map(|at| entries[*at].name.clone()).collect()
    };
    let first = shown(&app);
    assert_eq!(first.len(), 200);
    assert_eq!(first[0], "hit-000.mol");
    assert_eq!(first[199], "hit-199.mol");
    let _ = picker(&mut app, picker::Action::Select(3));
    let _ = picker(&mut app, picker::Action::Search("HIT-23".into()));
    assert_eq!(
        shown(&app),
        first,
        "repository search leaves the files alone"
    );
    assert_eq!(the_picker(&app).selected, Some(3));
    let _ = picker(&mut app, picker::Action::MoreTiles);
    let all = shown(&app);
    assert_eq!(all.len(), 240);
    assert_eq!(all[239], "hit-239.mol");
    let _ = picker(&mut app, picker::Action::Select(239));
    assert_eq!(the_picker(&app).selected, Some(239));
}

#[test]
fn send_to_search_still_filters_the_open_folders_files() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    picker_at(&mut app, Mode::SendTo, &["a.mol", "b.mol"]);
    let _ = picker(&mut app, picker::Action::Search("B.MOL".into()));
    assert_eq!(the_picker(&app).tiles(), (vec![1], 1));
}

#[test]
fn tree_scroll_and_selection_reuse_rows_until_the_listing_changes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    tree_at(
        &mut app,
        &["B.rsk", "a.rsk", "folder/", "folder/x.mol"],
        false,
    );
    let first = the_picker(&app).rows().as_ptr();
    assert_eq!(rows(&app), ["folder", "a.rsk", "B.rsk"]);
    for action in [
        picker::Action::Move(1),
        picker::Action::TreeScrolled(0., 220.),
    ] {
        let _ = picker(&mut app, action);
        assert_eq!(first, the_picker(&app).rows().as_ptr());
    }
    let _ = picker(&mut app, picker::Action::Expand(true));
    assert_eq!(rows(&app), ["folder", "  x.mol", "a.rsk", "B.rsk"]);
    let _ = picker(&mut app, picker::Action::Row("folder".into()));
    assert_eq!(rows(&app), ["folder", "a.rsk", "B.rsk"]);
    let generation = picker_generation(&app);
    let _ = picker(
        &mut app,
        picker::Action::Whole(generation, Ok((vec![entry("replacement.rsk")], false))),
    );
    assert_eq!(rows(&app), ["replacement.rsk"]);
}

#[test]
fn the_tree_opens_and_closes_folders_from_the_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    let paths = [
        "salen.smi",
        "bipyridines/",
        "bipyridines/phen.mol",
        "bipyridines/bpy.cdxml",
        "bipyridines/bpy.svg",
        "phosphines/",
        "phosphines/dppe.sdf",
        "index.rsk",
    ];
    tree_at(&mut app, &paths, false);
    assert_eq!(
        rows(&app),
        ["bipyridines", "phosphines", "index.rsk", "salen.smi"]
    );
    // → and ← go to the tree while the search field is empty.
    let keys = app.github_keys();
    let right = keys(&Key::Named(Named::ArrowRight), Modifiers::empty());
    assert!(matches!(
        right,
        Some(Message::GitHub(Action::Picker(picker::Action::Expand(
            true
        ))))
    ));
    let insert = keys(&Key::Named(Named::Enter), Modifiers::SHIFT);
    assert!(matches!(
        insert,
        Some(Message::GitHub(Action::Picker(picker::Action::Insert)))
    ));
    let _ = picker(&mut app, picker::Action::Move(1));
    assert_eq!(selected_row(&app).as_deref(), Some("bipyridines"));
    let _ = picker(&mut app, picker::Action::Expand(true));
    assert_eq!(
        rows(&app),
        [
            "bipyridines",
            "  bpy.cdxml",
            "  phen.mol",
            "phosphines",
            "index.rsk",
            "salen.smi"
        ]
    );
    let _ = picker(&mut app, picker::Action::Expand(true));
    assert_eq!(selected_row(&app).as_deref(), Some("bipyridines/bpy.cdxml"));
    let _ = picker(&mut app, picker::Action::Move(1));
    assert_eq!(selected_row(&app).as_deref(), Some("bipyridines/phen.mol"));
    let _ = picker(&mut app, picker::Action::Expand(false));
    assert_eq!(selected_row(&app).as_deref(), Some("bipyridines"));
    let _ = picker(&mut app, picker::Action::Expand(false));
    assert_eq!(
        rows(&app),
        ["bipyridines", "phosphines", "index.rsk", "salen.smi"]
    );
    // A click opens and closes a folder; Enter on a folder too.
    let _ = picker(&mut app, picker::Action::Row("phosphines".into()));
    assert_eq!(rows(&app)[2], "  dppe.sdf");
    let _ = picker(&mut app, picker::Action::Enter);
    assert_eq!(rows(&app).len(), 4);
    // Enter on a file opens it.
    let _ = picker(&mut app, picker::Action::Row("salen.smi".into()));
    let requests = app.github.seq;
    let _ = picker(&mut app, picker::Action::Enter);
    assert_eq!(app.github.seq, requests + 1, "a download was asked for");
    // Typing, → and ← move the cursor in the search field instead.
    let _ = picker(&mut app, picker::Action::Search("s".into()));
    let keys = app.github_keys();
    assert!(keys(&Key::Named(Named::ArrowRight), Modifiers::empty()).is_none());
}

#[test]
fn repository_search_preserves_the_tree_and_search_enter_selects_a_repository() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    tree_at(
        &mut app,
        &["bipyridines/", "bipyridines/phen.mol", "phenol.rsk"],
        false,
    );
    let _ = picker(&mut app, picker::Action::Row("bipyridines".into()));
    let _ = picker(&mut app, picker::Action::Row("bipyridines/phen.mol".into()));
    let before = rows(&app);
    let selected = selected_row(&app);
    let opened = the_picker(&app).opened.clone();
    app.github.prefs.share(&alice());
    let _ = app.picker_listed();
    for query in ["PHEN", "no matching repository", "ligands"] {
        let _ = picker(&mut app, picker::Action::Search(query.into()));
        assert_eq!(rows(&app), before);
        assert_eq!(selected_row(&app), selected);
        assert_eq!(the_picker(&app).opened, opened);
        assert_eq!(the_picker(&app).repo.as_ref().unwrap().id, repo().id);
    }
    // The regular file action still acts on the selected file.
    let request = app.github.seq;
    let _ = picker(&mut app, picker::Action::Enter);
    assert_eq!(
        app.github.seq,
        request + 1,
        "the selected file is requested"
    );
    // Submitting the search chooses the repository on the left instead.
    let _ = picker(&mut app, picker::Action::SearchEnter);
    assert_eq!(the_picker(&app).repo.as_ref().unwrap().id, alice().id);
    assert!(the_picker(&app).search.is_empty());
}

#[test]
fn submitting_repository_search_keeps_an_explicit_urls_folder_path() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    files_at(&mut app, &["a.mol"], |_| None);
    let url = "https://github.com/octo/lab/tree/main/scheme/drafts";
    let _ = picker(&mut app, picker::Action::Search(url.into()));
    let _ = picker(&mut app, picker::Action::SearchEnter);
    picker_lists(&mut app, &["scheme"], &[]);
    assert_eq!(the_picker(&app).trail[0].0, "scheme");
    picker_lists(&mut app, &["drafts"], &[]);
    let trail: Vec<_> = the_picker(&app)
        .trail
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(trail, ["scheme", "drafts"]);
}

#[test]
fn pressing_enter_from_empty_repository_search_opens_the_selected_file() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    for tree in [false, true] {
        if tree {
            tree_at(&mut app, &["reference.rsk"], false);
        } else {
            files_at(&mut app, &["reference.rsk"], |_| None);
        }
        let _ = picker(&mut app, picker::Action::Move(1));
        assert!(the_picker(&app).search.is_empty());
        let request = app.github.seq;
        let _ = picker(&mut app, picker::Action::SearchEnter);
        assert_eq!(app.github.seq, request + 1, "tree: {tree}");
    }
}

#[test]
fn a_tree_listed_in_part_says_so_and_makes_nothing_new() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    // GitHub left the folders out; their files say where they are.
    tree_at(&mut app, &["ir/ethanol.mol", "nmr/2026/ethanol.mol"], true);
    assert_eq!(rows(&app), ["ir", "nmr"]);
    let picker_now = the_picker(&app);
    assert_eq!(picker_now.whole.as_ref().map(|(_, part)| *part), Some(true));
    // Its names are not all known, so nothing new is made there.
    assert!(!picker_now.can_create());
    tree_at(&mut app, &["ir/ethanol.mol"], false);
    assert!(the_picker(&app).can_create());
}

#[test]
fn the_picker_opens_in_the_view_used_last() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    app.github.repos = vec![repo()];
    let _ = picker(&mut app, picker::Action::Show(Mode::Open));
    assert!(the_picker(&app).tree, "the tree the very first time");
    let _ = picker(&mut app, picker::Action::View(false));
    assert!(app.github.prefs.tiles);
    github(&mut app, Action::Close);
    let _ = picker(&mut app, picker::Action::Show(Mode::Open));
    assert!(!the_picker(&app).tree);
    // Send chooses a folder as tiles, and leaves the view kept as it is.
    github(&mut app, Action::Close);
    let _ = picker(&mut app, picker::Action::Show(Mode::SendTo));
    assert!(!the_picker(&app).tree);
    let _ = picker(&mut app, picker::Action::View(true));
    assert!(!the_picker(&app).tree);
    assert!(app.github.prefs.tiles);
    github(&mut app, Action::Close);
    // Kept with the repository colors; the tree is not written.
    let kept = serde_json::to_string(&app.github.prefs).unwrap();
    assert!(kept.contains("\"tiles\":true"));
    let _ = picker(&mut app, picker::Action::Show(Mode::Open));
    let _ = picker(&mut app, picker::Action::View(true));
    assert!(!app.github.prefs.tiles);
    let kept = serde_json::to_string(&app.github.prefs).unwrap();
    assert!(!kept.contains("tiles"));
    // The view an earlier nightly kept is not read: the tree.
    let old: identity::Prefs = serde_json::from_str(r#"{"tree":true}"#).unwrap();
    assert!(!old.tiles);
}

#[test]
fn new_rows_need_push_and_the_default_branch() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    tree_at(&mut app, &["a.mol"], false);
    assert!(the_picker(&app).can_create());
    // Someone else's repository, read only.
    let Some(Dialog::Picker(open)) = &mut app.github.dialog else {
        panic!("no picker");
    };
    open.repo.as_mut().unwrap().push = false;
    assert!(!the_picker(&app).can_create());
    // An old version.
    let Some(Dialog::Picker(open)) = &mut app.github.dialog else {
        panic!("no picker");
    };
    open.repo.as_mut().unwrap().push = true;
    open.reference = Some("draft".into());
    assert!(!the_picker(&app).can_create());
    open_tiles_creating_nothing(&mut app);
}

/// Tiles in a read-only repository offer no `+ New` either.
fn open_tiles_creating_nothing(app: &mut App) {
    let _ = picker(app, picker::Action::View(false));
    let Some(Dialog::Picker(open)) = &mut app.github.dialog else {
        panic!("no picker");
    };
    open.reference = None;
    open.repo.as_mut().unwrap().push = false;
    let _ = picker(app, picker::Action::NewItem(false));
    assert!(the_picker(app).new_item.is_none());
}

#[test]
fn signed_out_the_tree_shows_names_only() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    app.github.client = None;
    app.github.account = Account::SignedOut(None);
    tree_at(
        &mut app,
        &["bipyridines/", "bipyridines/phen.mol", "index.rsk"],
        false,
    );
    let _ = picker(&mut app, picker::Action::Row("bipyridines".into()));
    let _ = picker(&mut app, picker::Action::Row("bipyridines/phen.mol".into()));
    let _ = picker(&mut app, picker::Action::TreeScrolled(0., 400.));
    let shown = the_picker(&app);
    assert!(shown.signed_out);
    assert_eq!(rows(&app), ["bipyridines", "  phen.mol", "index.rsk"]);
    // Nobody is asked who changed a file, nor for a preview.
    assert!(shown.asked.is_empty());
    assert!(shown.thumbs.is_empty());
}

#[test]
fn signed_in_the_tree_asks_only_about_the_rows_on_screen() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    let names: Vec<String> = (0..100).map(|n| format!("hits/hit-{n:03}.mol")).collect();
    let mut paths: Vec<&str> = vec!["hits/"];
    paths.extend(names.iter().map(String::as_str));
    tree_at(&mut app, &paths, false);
    let _ = picker(&mut app, picker::Action::Row("hits".into()));
    let asked = the_picker(&app).asked.len();
    assert!(asked > 0 && asked < 25, "{asked}");
    // The selected file's preview is asked for, right-clicked too.
    let _ = picker(&mut app, picker::Action::Row("hits/hit-000.mol".into()));
    assert_eq!(the_picker(&app).thumbs.len(), 1);
    // The test's files share one blob: forget its preview first.
    let Some(Dialog::Picker(open)) = &mut app.github.dialog else {
        panic!("no picker");
    };
    open.thumbs.clear();
    let menu = picker::Action::FileMenu(Some("hits/hit-001.mol".into()));
    let _ = picker(&mut app, menu);
    assert_eq!(the_picker(&app).thumbs.len(), 1);
    // Scrolled down, the rows now on screen.
    let _ = picker(&mut app, picker::Action::TreeScrolled(28. * 80., 400.));
    assert!(the_picker(&app).asked.contains("hits/hit-085.mol"));
}

#[test]
fn files_in_a_folder_show_before_their_dates() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    files_at(&mut app, &["sub/"], |_| None);
    let _ = picker(&mut app, picker::Action::Folder("sub".into()));
    let generation = picker_generation(&app);
    let entries = vec![entry("ring.rsk"), entry("phen.mol")];
    let _ = picker(
        &mut app,
        picker::Action::Listing(generation, Ok((None, sha('6'), entries))),
    );
    let mut asked: Vec<String> = the_picker(&app).asked.iter().cloned().collect();
    asked.sort();
    assert_eq!(asked, ["sub/phen.mol", "sub/ring.rsk"]);
    assert_eq!(picker_names(&app), ["phen.mol", "ring.rsk"]);
    assert_eq!(the_picker(&app).tiles().0.len(), 2);
    // The dates answer to the repository's opening, not to the folder.
    let opening = the_picker(&app).opening;
    let found = Some(("@alice".to_owned(), "2026-01-01T00:00:00Z".to_owned()));
    let _ = picker(
        &mut app,
        picker::Action::Changed(opening, "sub/ring.rsk".into(), Ok(found)),
    );
    assert!(the_picker(&app).changed.contains_key("sub/ring.rsk"));
    assert_eq!(picker_names(&app), ["phen.mol", "ring.rsk"]);
}

#[test]
fn a_whole_listing_is_kept_only_for_its_repository_and_trusted_only_when_read() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    let other = Repo {
        id: 9,
        key: RepoKey {
            owner: "octo".into(),
            repo: "other".into(),
        },
        ..repo()
    };
    tree_at(&mut app, &["a.mol"], false);
    let first = the_picker(&app).generation;
    app.github.repos = vec![repo(), other.clone()];
    let _ = picker(&mut app, picker::Action::PickRepo(other.key));
    // The first repository's listing, late: dropped.
    let late = picker::Action::Whole(first, Ok((vec![entry("a.mol")], false)));
    let _ = picker(&mut app, late);
    assert!(the_picker(&app).whole.is_none());
    // A listing that failed makes nothing new.
    let generation = picker_generation(&app);
    let _ = picker(
        &mut app,
        picker::Action::Listing(generation, Ok((None, sha('8'), vec![]))),
    );
    let failed = picker::Action::Whole(generation, Err(gh::Error::Offline));
    let _ = picker(&mut app, failed);
    assert!(!the_picker(&app).can_create());
    assert!(the_picker(&app).error.is_some());
}

#[tokio::test]
async fn insert_lands_in_the_drawing_it_was_chosen_for() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    app.tab.busy = false;
    let (chosen, atoms) = (app.tab.id, app.tab.doc.atoms.len());
    let (epoch, revision) = (app.tab.file_epoch, app.tab.revision);
    // Another tab is in front when the file arrives.
    open_other(&mut app, dir.path());
    let other = app.tab.doc.atoms.len();
    let fetched =
        picker::Action::Fetched(chosen, epoch, revision, "PPh3.mol".into(), Ok(MOL.into()));
    let task = picker(&mut app, fetched);
    run(&mut app, task).await;
    assert_eq!(
        app.tab.doc.atoms.len(),
        other,
        "the tab in front is left alone"
    );
    let _ = app.update(Message::Tabs(tabs::Action::Select(chosen)));
    assert_eq!(app.tab.id, chosen);
    assert_eq!(app.tab.doc.atoms.len(), atoms + 9, "{}", app.status);
}

#[test]
fn tree_keys_leave_a_name_field_its_arrows_and_search_keeps_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    tree_at(&mut app, &["a.mol", "b.mol"], false);
    let _ = picker(&mut app, picker::Action::NewItem(false));
    let keys = app.github_keys();
    assert!(keys(&Key::Named(Named::ArrowLeft), Modifiers::empty()).is_none());
    let _ = picker(&mut app, picker::Action::Row("a.mol".into()));
    // Clicking a row lets the name go; the arrows are the tree's again.
    let keys = app.github_keys();
    assert!(keys(&Key::Named(Named::ArrowLeft), Modifiers::empty()).is_some());
    let _ = picker(&mut app, picker::Action::Search("b".into()));
    assert_eq!(selected_row(&app).as_deref(), Some("a.mol"));
    // Open on a folder opens it, as Enter does.
    tree_at(&mut app, &["sub/", "sub/a.mol"], false);
    let _ = picker(&mut app, picker::Action::Move(1));
    let _ = picker(&mut app, picker::Action::Open);
    assert_eq!(rows(&app), ["sub", "  a.mol"]);
}

#[tokio::test]
async fn an_edit_made_while_insert_reads_the_file_cancels_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    files_at(&mut app, &["PPh3.mol"], |_| None);
    let _ = picker(&mut app, picker::Action::Select(0));
    let _ = picker(&mut app, picker::Action::Insert);
    let (tab, epoch, revision) = (app.tab.id, app.tab.file_epoch, app.tab.revision);
    // The drawing is edited while the file downloads.
    let before = app.tab.doc.clone();
    edit(&mut app);
    app.tab.revision += 1;
    let edited = app.tab.doc.clone();
    let fetched = picker::Action::Fetched(tab, epoch, revision, "PPh3.mol".into(), Ok(MOL.into()));
    let task = picker(&mut app, fetched);
    run(&mut app, task).await;
    assert_ne!(edited, before);
    assert_eq!(
        app.tab.doc, edited,
        "nothing inserted into the changed drawing"
    );
    assert_eq!(app.status, "Drawing changed during Insert · Insert again");
}

#[test]
fn a_folder_opened_again_asks_for_no_date_twice() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    app.github.repos = vec![repo()];
    app.github.prefs.tiles = true;
    let _ = picker(&mut app, picker::Action::Show(Mode::Open));
    let _ = picker(&mut app, picker::Action::PickRepo(repo().key));
    let generation = picker_generation(&app);
    let top = vec![entry("sub/"), entry("a.mol")];
    let _ = picker(
        &mut app,
        picker::Action::Listing(generation, Ok((None, sha('8'), top.clone()))),
    );
    let opening = the_picker(&app).opening;
    // `a.mol`'s date has not come yet when the folder opens; it still lands.
    let _ = picker(&mut app, picker::Action::Folder("sub".into()));
    let generation = picker_generation(&app);
    let sub = vec![entry("b.mol")];
    let _ = picker(
        &mut app,
        picker::Action::Listing(generation, Ok((None, sha('6'), sub))),
    );
    let found = Some(("@alice".to_owned(), "2026-01-01T00:00:00Z".to_owned()));
    let _ = picker(
        &mut app,
        picker::Action::Changed(opening, "a.mol".into(), Ok(found)),
    );
    assert!(the_picker(&app).changed.contains_key("a.mol"));
    let asked = |app: &App| {
        let mut asked: Vec<String> = the_picker(app).asked.iter().cloned().collect();
        asked.sort();
        asked
    };
    assert_eq!(asked(&app), ["a.mol", "sub/b.mol"]);
    // Back up: the top folder shows the date it has, and asks for none.
    let _ = picker(&mut app, picker::Action::Up);
    let generation = picker_generation(&app);
    let _ = picker(
        &mut app,
        picker::Action::Listing(generation, Ok((None, sha('8'), top))),
    );
    assert_eq!(asked(&app), ["a.mol", "sub/b.mol"]);
    assert!(the_picker(&app).changed.contains_key("a.mol"));
}

#[test]
fn a_new_folder_in_the_tree_shows_under_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    tree_at(&mut app, &["sub/", "sub/a.mol", "z.mol"], false);
    // `sub` selected from the keyboard, still closed.
    let _ = picker(&mut app, picker::Action::Move(1));
    assert_eq!(rows(&app), ["sub", "z.mol"]);
    let _ = picker(&mut app, picker::Action::NewItem(true));
    let _ = picker(&mut app, picker::Action::NewItemName("new".into()));
    let _ = picker(&mut app, picker::Action::CreateItem);
    assert_eq!(rows(&app), ["sub", "  new", "  a.mol", "z.mol"]);
    assert_eq!(selected_row(&app).as_deref(), Some("sub/new"));
    // The file shown with it is asked about.
    assert!(the_picker(&app).asked.contains("sub/a.mol"));
}

#[test]
fn unnamed_items_and_cancelled_names_create_nothing_in_either_view() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, original) = app_in(dir.path());
    let original_bytes = std::fs::read(&original).unwrap();
    for tree in [false, true] {
        if tree {
            tree_at(&mut app, &["sub/", "sub/deep/", "sub/deep/a.mol"], false);
            let _ = picker(&mut app, picker::Action::Row("sub".into()));
            let _ = picker(&mut app, picker::Action::Row("sub/deep".into()));
        } else {
            files_at(&mut app, &["a.mol"], |_| None);
        }
        let entry_names = picker_names(&app);
        let whole_names = |app: &App| -> Vec<String> {
            the_picker(app)
                .whole
                .iter()
                .flat_map(|(entries, _)| entries.iter())
                .map(|entry| entry.name.clone())
                .collect()
        };
        let before_whole = whole_names(&app);
        let files_before = app.github.states[&repo().key].files.len();
        let destination = if tree {
            "sub/deep/draft.rsk"
        } else {
            "draft.rsk"
        };
        let path = workcopy::working_path(dir.path(), &repo().key, destination);
        for folder in [false, true] {
            for blank in ["", " \t "] {
                let _ = picker(&mut app, picker::Action::NewItem(folder));
                assert!(the_picker(&app).new_item.is_some());
                assert_eq!(picker_names(&app), entry_names);
                assert_eq!(whole_names(&app), before_whole);
                let _ = picker(&mut app, picker::Action::NewItemName(blank.into()));
                // Enter in the picker also submits the temporary item.
                let _ = picker(&mut app, picker::Action::Enter);
                assert!(the_picker(&app).new_item.is_none());
                assert_eq!(picker_names(&app), entry_names);
                assert_eq!(whole_names(&app), before_whole);
                assert!(!path.exists());
                assert_eq!(app.github.states[&repo().key].files.len(), files_before);
            }
            let _ = picker(&mut app, picker::Action::NewItem(folder));
            let _ = picker(&mut app, picker::Action::NewItemName("draft".into()));
            assert!(!path.exists());
            assert_eq!(whole_names(&app), before_whole);
            let keys = app.github_keys();
            let escape = keys(&Key::Named(Named::Escape), Modifiers::empty()).unwrap();
            assert!(matches!(
                escape,
                Message::GitHub(Action::Picker(picker::Action::CancelItem))
            ));
            let _ = app.update(escape);
            assert!(the_picker(&app).new_item.is_none());
            assert_eq!(picker_names(&app), entry_names);
            assert_eq!(whole_names(&app), before_whole);
            assert!(!path.exists());
            assert_eq!(app.github.states[&repo().key].files.len(), files_before);
        }
    }
    assert_eq!(std::fs::read(original).unwrap(), original_bytes);
}

#[test]
fn a_new_folder_uses_the_nested_selected_folder_or_files_parent() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    for selected in ["sub/deep", "sub/deep/a.mol"] {
        tree_at(&mut app, &["sub/", "sub/deep/", "sub/deep/a.mol"], false);
        let _ = picker(&mut app, picker::Action::Row("sub".into()));
        let _ = picker(&mut app, picker::Action::Row("sub/deep".into()));
        if selected.ends_with(".mol") {
            let _ = picker(&mut app, picker::Action::Row(selected.into()));
        }
        let _ = picker(&mut app, picker::Action::NewItem(true));
        let _ = picker(&mut app, picker::Action::NewItemName("draft".into()));
        assert!(
            !the_picker(&app)
                .whole
                .as_ref()
                .unwrap()
                .0
                .iter()
                .any(|entry| entry.name == "sub/deep/draft")
        );
        let _ = picker(&mut app, picker::Action::CreateItem);
        assert_eq!(selected_row(&app).as_deref(), Some("sub/deep/draft"));
        assert_eq!(rows(&app), ["sub", "  deep", "    draft", "    a.mol"]);
        let path = workcopy::working_path(dir.path(), &repo().key, "sub/deep/draft/file.rsk");
        assert!(
            !path.parent().unwrap().exists(),
            "an empty folder remains virtual"
        );
    }
}

#[tokio::test]
async fn entering_a_new_drawing_name_opens_an_empty_drawing_in_the_selected_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    tree_at(&mut app, &["sub/", "sub/deep/", "sub/deep/a.mol"], false);
    let _ = picker(&mut app, picker::Action::Row("sub".into()));
    let _ = picker(&mut app, picker::Action::Row("sub/deep".into()));
    let _ = picker(&mut app, picker::Action::Row("sub/deep/a.mol".into()));
    let _ = picker(&mut app, picker::Action::NewItem(false));
    let _ = picker(&mut app, picker::Action::NewItemName("draft".into()));
    let path = workcopy::working_path(dir.path(), &repo().key, "sub/deep/draft.rsk");
    assert!(!path.exists());
    assert!(file_state(&app, "sub/deep/draft.rsk").is_none());
    let task = picker(&mut app, picker::Action::Enter);
    run(&mut app, task).await;
    assert!(app.github.dialog.is_none());
    assert_eq!(app.tab.path.as_deref(), Some(path.as_path()));
    assert!(app.tab.doc.atoms.is_empty());
    assert!(app.tab.doc.bonds.is_empty());
    let saved = Document::from_native_file(&std::fs::read(path).unwrap()).unwrap();
    assert!(saved.atoms.is_empty());
    assert!(saved.bonds.is_empty());
    assert_eq!(
        file_state(&app, "sub/deep/draft.rsk"),
        Some(FileState::default())
    );
}

#[test]
fn editing_repository_search_cancels_creation_and_keeps_the_selected_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    tree_at(&mut app, &["sub/", "sub/a.mol", "z.mol"], false);
    let _ = picker(&mut app, picker::Action::Row("sub".into()));
    let _ = picker(&mut app, picker::Action::NewItem(true));
    let _ = picker(&mut app, picker::Action::NewItemName("draft".into()));
    assert!(the_picker(&app).new_item.is_some());
    let _ = picker(&mut app, picker::Action::Search("z.mol".into()));
    assert!(the_picker(&app).new_item.is_none());
    assert_eq!(selected_row(&app).as_deref(), Some("sub"));
    let _ = picker(&mut app, picker::Action::CreateItem);
    let _ = picker(&mut app, picker::Action::Search(String::new()));
    assert!(!rows(&app).iter().any(|row| row.trim() == "draft"));
}

#[test]
fn files_open_as_listed_at_the_repositorys_commit() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    app.github.repos = vec![repo()];
    app.github.prefs.tiles = true;
    let _ = picker(&mut app, picker::Action::Show(Mode::Open));
    let _ = picker(&mut app, picker::Action::PickRepo(repo().key));
    let generation = picker_generation(&app);
    let top = vec![entry("sub/"), entry("a.mol")];
    let listed = Ok((Some(sha('c')), sha('8'), top));
    let _ = picker(&mut app, picker::Action::Listing(generation, listed));
    assert_eq!(the_picker(&app).commit, Some(sha('c')));
    // A folder below is listed at the same commit.
    let _ = picker(&mut app, picker::Action::Folder("sub".into()));
    let generation = picker_generation(&app);
    let sub = Ok((None, sha('6'), vec![entry("b.mol")]));
    let _ = picker(&mut app, picker::Action::Listing(generation, sub));
    assert_eq!(the_picker(&app).commit, Some(sha('c')));
    // Chosen again, the repository is listed at its branch head anew.
    let _ = picker(&mut app, picker::Action::PickRepo(repo().key));
    assert_eq!(the_picker(&app).commit, None);
}

#[test]
fn a_date_that_failed_is_asked_again_and_one_with_no_history_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    app.github.repos = vec![repo()];
    app.github.prefs.tiles = true;
    let _ = picker(&mut app, picker::Action::Show(Mode::Open));
    let _ = picker(&mut app, picker::Action::PickRepo(repo().key));
    let generation = picker_generation(&app);
    let top = vec![entry("a.mol"), entry("b.mol")];
    let _ = picker(
        &mut app,
        picker::Action::Listing(generation, Ok((None, sha('8'), top))),
    );
    let opening = the_picker(&app).opening;
    // `a.mol` could not be asked (offline); `b.mol` has no history.
    let _ = picker(
        &mut app,
        picker::Action::Changed(opening, "a.mol".into(), Err(gh::Error::Offline)),
    );
    let _ = picker(
        &mut app,
        picker::Action::Changed(opening, "b.mol".into(), Ok(None)),
    );
    assert!(!the_picker(&app).asked.contains("a.mol"));
    assert!(the_picker(&app).asked.contains("b.mol"));
    // Shown again, only the failed one is asked again.
    let _ = picker(&mut app, picker::Action::View(false));
    assert!(the_picker(&app).asked.contains("a.mol"));
}

#[test]
fn tiles_shown_after_the_tree_keep_their_order() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    app.github.repos = vec![repo()];
    let _ = picker(&mut app, picker::Action::Show(Mode::Open));
    let _ = picker(&mut app, picker::Action::PickRepo(repo().key));
    let generation = picker_generation(&app);
    let top = vec![entry("a.mol"), entry("b.mol")];
    let _ = picker(
        &mut app,
        picker::Action::Listing(generation, Ok((None, sha('8'), top))),
    );
    // The tree asked about no tile; switching asks, and the dates move
    // nothing. Tree and back asks for none again.
    let _ = picker(&mut app, picker::Action::View(false));
    assert_eq!(the_picker(&app).asked.len(), 2);
    for (path, date) in [
        ("a.mol", "2025-01-01T00:00:00Z"),
        ("b.mol", "2026-01-01T00:00:00Z"),
    ] {
        let found = Some(("@alice".to_owned(), date.to_owned()));
        let _ = picker(
            &mut app,
            picker::Action::Changed(generation, path.into(), Ok(found)),
        );
    }
    assert_eq!(picker_names(&app), ["a.mol", "b.mol"]);
    let _ = picker(&mut app, picker::Action::View(true));
    let _ = picker(&mut app, picker::Action::View(false));
    assert_eq!(the_picker(&app).asked.len(), 2);
    assert_eq!(the_picker(&app).changed.len(), 2);
}

#[test]
fn records_that_do_not_fit_are_left_out_and_said_so() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_in(dir.path());
    let good = Document::from_native_file(&drawing(42.)).unwrap();
    // A record this drawing cannot take: two atoms share an id.
    let mut bad = good.clone();
    bad.atoms.push(bad.atoms[0].clone());
    let mut batch = crate::app::import::Batch::default();
    batch.drawings = vec![good.clone(), good, bad];
    batch.warnings = vec!["Charge ignored".into()];
    let path = workcopy::old_path(dir.path(), &repo().key, &sha('c'), "dppe.sdf");
    let read = picker::Action::Read(path.clone(), Box::new(Ok(batch)));
    let _ = picker(&mut app, read);
    assert_eq!(app.tab.path.as_deref(), Some(path.as_path()));
    assert_eq!(
        app.status,
        "Opened 2 of 3 structures · The rest don't fit · Charge ignored"
    );
    assert!(!app.error);
    assert_eq!(app.github.amber.as_deref(), Some(app.status.as_str()));
}
