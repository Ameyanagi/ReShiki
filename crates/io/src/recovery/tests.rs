use super::*;

fn abandoned(directory: &Path, name: &str, saved_at: u64) -> Candidate {
    let mut document = Document::default();
    document.add_atom("O", Default::default());
    let snapshot = Snapshot {
        document,
        source: Some(PathBuf::from(name)),
        saved_at,
        studio3d_json: None,
    };
    let path = directory.join(format!("4294967294-{name}-{saved_at}.json"));
    let bytes = serde_json::to_vec(&snapshot).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    Candidate {
        path,
        snapshot,
        identity: identity(&bytes),
    }
}

#[test]
fn recovering_a_version_49_mo_diagram_keeps_its_saved_label_size() {
    let bytes = include_bytes!("../../../../tests/fixtures/canvas-performance/placed-figures.rsk");
    let mut document: Document = serde_json::from_slice(bytes).unwrap();
    document.version = crate::document::CALC_LEVEL;
    let legacy = document
        .graphics
        .iter()
        .find(|graphic| graphic.mo.is_some())
        .unwrap();
    let opened = Document::from_json(&serde_json::to_vec(&document).unwrap()).unwrap();
    let reopened = opened
        .graphics
        .iter()
        .find(|graphic| graphic.id == legacy.id)
        .unwrap();
    assert_ne!(
        reopened.axis_x, legacy.axis_x,
        "the fixture needs the frame upgrade"
    );

    let directory = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    let snapshot = Snapshot {
        document: document.clone(),
        source: None,
        saved_at: 1,
        studio3d_json: None,
    };
    let draft = directory.path().join("4294967294-old-mo.json");
    std::fs::write(draft, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    let recovered = store
        .discover()
        .drafts
        .remove(0)
        .load()
        .unwrap()
        .snapshot
        .document;
    let restored = recovered
        .graphics
        .iter()
        .find(|graphic| graphic.id == legacy.id)
        .unwrap();
    let label_sizes = |graphic: &crate::graphics::Graphic| {
        graphic
            .mo_parts(&document.drawing_style)
            .1
            .into_iter()
            .map(|label| label.format.style.size_pt)
            .collect::<Vec<_>>()
    };
    assert_eq!(label_sizes(restored), label_sizes(reopened));
    assert_eq!(restored.axis_x, reopened.axis_x);
    assert_eq!(recovered.version, crate::document::MO_ENERGY_AXES);
}

#[test]
fn discarding_valid_abandoned_drafts_moves_them_out_of_recovery() {
    let directory = tempfile::Builder::new()
        .prefix("reshiki-recovery-discard-test-")
        .tempdir()
        .unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    let first = abandoned(directory.path(), "ethanol.rsk", 100);
    let second = abandoned(directory.path(), "aspirin.rsk", 200);
    let candidates = store.candidates();
    assert_eq!(candidates.len(), 2, "Seeded files were actually scanned");
    for candidate in candidates {
        discard(&candidate).unwrap();
    }
    assert!(!first.path.exists() && !second.path.exists());
    assert!(
        store.candidates().is_empty(),
        "A fresh scan must stay empty"
    );
}

#[test]
fn discard_rechecks_live_owners_and_changed_snapshots() {
    let directory = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    let mut candidate = abandoned(directory.path(), "drawing.rsk", 100);
    assert_eq!(store.candidates().len(), 1);
    let live = directory
        .path()
        .join(format!("{}-live.json", std::process::id()));
    std::fs::rename(&candidate.path, &live).unwrap();
    candidate.path = live.clone();
    assert!(!candidate.available());
    assert!(store.candidates().is_empty());
    assert!(
        discard(&candidate).is_err(),
        "Even a stale/forged offer is protected"
    );
    assert!(live.exists());
    let candidate = abandoned(directory.path(), "changed.rsk", 100);
    let mut changed = candidate.snapshot.clone();
    changed.document.add_atom("N", Default::default());
    std::fs::write(&candidate.path, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(discard(&candidate).is_err());
    assert!(candidate.path.exists());
}

#[cfg(unix)]
#[test]
fn another_running_process_is_never_offered_or_discarded() {
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let child = Child(
        std::process::Command::new("/bin/sleep")
            .arg("60")
            .spawn()
            .unwrap(),
    );
    let directory = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    let mut candidate = abandoned(directory.path(), "running.rsk", 100);
    let path = directory
        .path()
        .join(format!("{}-running.json", child.0.id()));
    std::fs::rename(&candidate.path, &path).unwrap();
    candidate.path = path;
    assert!(store.candidates().is_empty());
    assert!(discard(&candidate).is_err());
    assert!(candidate.path.exists());
}

#[cfg(unix)]
#[test]
fn recovery_scan_and_discard_do_not_follow_symbolic_links() {
    let directory = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    let source = abandoned(directory.path(), "source.rsk", 100);
    let link = directory.path().join("4294967294-link.json");
    std::os::unix::fs::symlink(&source.path, &link).unwrap();
    assert_eq!(store.candidates().len(), 1);
    let candidate = Candidate {
        path: link,
        snapshot: source.snapshot,
        identity: source.identity,
    };
    assert!(discard(&candidate).is_err());
    assert!(source.path.exists());
}
#[cfg(windows)]
#[test]
fn windows_does_not_recover_a_live_editors_draft() {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    let mut child = Command::new(
        std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("System32/ping.exe"),
    )
    .args(["-n", "30", "127.0.0.1"])
    .creation_flags(0x08000000)
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(dir.path()).unwrap();
    let mut doc = Document::default();
    doc.add_atom("O", Default::default());
    store.save(&doc, None).unwrap();
    std::fs::rename(
        &store.session,
        dir.path().join(format!("{}-other.json", child.id())),
    )
    .unwrap();
    let while_running = store.candidates();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(while_running.is_empty());
    assert_eq!(store.candidates().len(), 1);
}
#[test]
fn old_dark_drafts_convert_their_colors_once() {
    let bytes = include_bytes!("../../../../tests/fixtures/palette/legacy-dark.rsk");
    let old: Document = serde_json::from_slice(bytes).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(dir.path()).unwrap();
    let draft = dir.path().join("4294967294-old.json");
    let snapshot = Snapshot {
        document: old.clone(),
        source: None,
        saved_at: 1,
        studio3d_json: None,
    };
    std::fs::write(&draft, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    let restored = store.candidates().remove(0).snapshot.document;
    assert_eq!(restored, Document::from_json(bytes).unwrap());
    assert_eq!(
        store.discover().drafts[0].load().unwrap().snapshot.document,
        restored
    );
    assert_ne!(restored.bonds, old.bonds);
    // This build's draft is marked current and reads back unchanged.
    store.save(&restored, None).unwrap();
    std::fs::rename(&store.session, &draft).unwrap();
    let resaved = store.candidates().remove(0).snapshot.document;
    assert_eq!(resaved.version, crate::document::DISTANCE_BONDS);
    assert_eq!(resaved, restored.current());
}
#[test]
fn draft_is_durable_and_corrupt_files_are_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(dir.path()).unwrap();
    let mut doc = Document::default();
    doc.add_atom("O", Default::default());
    store.save(&doc, None).unwrap();
    std::fs::rename(&store.session, dir.path().join("4294967294-test.json")).unwrap();
    std::fs::write(dir.path().join("broken.json"), b"partial json").unwrap();
    let candidates = store.candidates();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].snapshot.document, doc.current());
    store.save(&candidates[0].snapshot.document, None).unwrap();
    remove(&candidates[0].path).unwrap();
    assert!(store.session.exists());
    store.clear().unwrap();
    assert!(!store.session.exists());
}

#[test]
fn drafts_use_the_required_file_version_after_custom_arrow_gap_returns_to_auto() {
    use crate::{
        arrow_labels::{self, ArrowLabel, Side},
        arrows::{ArrowStyle, Preset},
        document::{ARROW_LABEL_GAPS, Annotation, Arrow, DISTANCE_BONDS, Point},
        typography::TextFormat,
    };

    fn saved(store: &Recovery, doc: &Document, version: u32) -> serde_json::Value {
        store.save(doc, None).unwrap();
        let bytes = std::fs::read(&store.session).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(raw["document"]["version"], version);
        let snapshot: Snapshot = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(snapshot.document, doc.current());
        raw
    }

    let dir = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(dir.path()).unwrap();
    let mut doc = Document::default();
    doc.drawing_style.crossing_clearance_pt = crate::style::LEGACY_CROSSING_CLEARANCE_PT;
    doc.add_atom("O", Point::new(-100., 0.));
    saved(&store, &doc, DISTANCE_BONDS);
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::default(),
        Point::new(120., 0.),
        Preset::Forward,
        ArrowStyle::preset(Preset::Forward),
    ));
    let annotation = doc.next_id();
    doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: annotation,
        position: Point::new(40., -30.),
        text: "heat".into(),
        format: TextFormat::default(),
    });
    doc.arrow_labels.push(ArrowLabel {
        arrow,
        annotation,
        side: Side::Above,
        gap: None,
    });
    // Also exercise an already-current ordinary document's borrowed fast path.
    doc = doc.current();
    for gap in [None, Some(24.), None] {
        let before = doc.clone();
        arrow_labels::set_gap(&mut doc, &[annotation], gap).unwrap();
        let _ = crate::transaction::reconcile(&mut doc, before).unwrap();
        let expected = if gap.is_some() {
            ARROW_LABEL_GAPS
        } else {
            DISTANCE_BONDS
        };
        let raw = saved(&store, &doc, expected);
        if let Some(gap) = gap {
            assert_eq!(raw["document"]["arrow_labels"][0]["gap"], gap);
        } else {
            assert!(raw["document"]["arrow_labels"][0].get("gap").is_none());
        }
        std::fs::rename(&store.session, dir.path().join("abandoned-gap.json")).unwrap();
        let candidates = store.candidates();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].snapshot.document, doc.current());
    }
    assert_eq!(doc.version, ARROW_LABEL_GAPS);
}

#[test]
fn drafts_keep_3d_models() {
    use crate::models3d::{Display, ForceField, Model3d, Placed};
    let dir = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(dir.path()).unwrap();
    let mut doc = Document::default();
    let a = doc.add_atom("C", Default::default());
    let b = doc.add_atom("O", crate::document::Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    let placed = vec![
        Placed {
            id: a,
            xyz: [-0.7, 0., 0.],
        },
        Placed {
            id: b,
            xyz: [0.7, 0.1, 0.],
        },
    ];
    doc.models
        .push(Model3d::new(&doc, placed, vec![], ForceField::Uff));
    crate::models3d::require_version(&mut doc);
    crate::models3d::set_display(&mut doc, 0, Display::ThreeD);
    store.save(&doc, None).unwrap();
    std::fs::rename(&store.session, dir.path().join("4294967294-test.json")).unwrap();
    let candidates = store.candidates();
    assert_eq!(candidates[0].snapshot.document, doc.current());
    assert_eq!(candidates[0].snapshot.document.models, doc.models);
    assert_eq!(
        store.discover().drafts[0].load().unwrap().snapshot.document,
        doc.current()
    );
}

/// A draft from a newer ReShiki cannot be offered, but it is counted so the
/// app can say it is there. A damaged file is neither.
#[test]
fn drafts_from_a_newer_version_are_counted_not_offered() {
    let directory = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    let readable = abandoned(directory.path(), "readable.rsk", 100);
    let mut newer = serde_json::to_value(&readable.snapshot).unwrap();
    newer["document"]["version"] = (crate::document::VERSION + 1).into();
    newer["document"]["later_feature"] = true.into();
    std::fs::write(
        directory.path().join("4294967294-newer.json"),
        serde_json::to_vec(&newer).unwrap(),
    )
    .unwrap();
    std::fs::write(directory.path().join("4294967294-damaged.json"), b"{").unwrap();
    let scan = store.scan();
    assert_eq!(scan.candidates.len(), 1);
    assert_eq!(scan.candidates[0].path, readable.path);
    assert_eq!(scan.newer, 1);
    assert_eq!(store.candidates().len(), 1);
}

#[test]
fn lightweight_discovery_matches_scan_and_loads_the_exact_validated_drafts() {
    let directory = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    abandoned(directory.path(), "older.rsk", 100);
    abandoned(directory.path(), "newer.rsk", 200);
    std::fs::write(directory.path().join("4294967294-corrupt.json"), b"{").unwrap();
    let mut future = serde_json::to_value(&store.candidates()[0].snapshot).unwrap();
    future["document"]["version"] = (crate::document::VERSION + 1).into();
    future["document"]["future_feature"] = true.into();
    std::fs::write(
        directory.path().join("4294967294-future.json"),
        serde_json::to_vec(&future).unwrap(),
    )
    .unwrap();
    let eager = store.scan();
    let discovery = store.discover();
    assert_eq!(discovery.newer, eager.newer);
    assert_eq!(discovery.newer, 1);
    assert_eq!(discovery.drafts.len(), eager.candidates.len());
    for (draft, candidate) in discovery.drafts.iter().zip(&eager.candidates) {
        assert_eq!(draft.path, candidate.path);
        assert_eq!(draft.source, candidate.snapshot.source);
        assert_eq!(draft.saved_at, candidate.snapshot.saved_at);
        assert_eq!(draft.atoms, candidate.snapshot.document.atoms.len());
        let loaded = draft.load().unwrap();
        assert_eq!(loaded.snapshot.document, candidate.snapshot.document);
        assert_eq!(loaded.snapshot.source, candidate.snapshot.source);
    }
}

#[test]
fn deferred_load_rejects_changed_missing_and_live_owned_drafts() {
    let directory = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    let mut candidate = abandoned(directory.path(), "drawing.rsk", 100);
    let draft = store.discover().drafts.remove(0);
    candidate
        .snapshot
        .document
        .add_atom("N", Default::default());
    std::fs::write(
        &candidate.path,
        serde_json::to_vec(&candidate.snapshot).unwrap(),
    )
    .unwrap();
    assert!(draft.load().unwrap_err().contains("changed"));
    let refreshed = store.discover().drafts.remove(0);
    assert_eq!(refreshed.load().unwrap().snapshot.document.atoms.len(), 2);
    let mut live = refreshed.clone();
    live.path = directory
        .path()
        .join(format!("{}-live.json", std::process::id()));
    std::fs::write(&live.path, serde_json::to_vec(&candidate.snapshot).unwrap()).unwrap();
    assert!(live.load().unwrap_err().contains("running"));
    std::fs::remove_file(&candidate.path).unwrap();
    assert!(refreshed.load().is_err());
}

#[cfg(unix)]
#[test]
fn deferred_load_does_not_follow_a_replaced_symlink() {
    let directory = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    let candidate = abandoned(directory.path(), "drawing.rsk", 100);
    let draft = store.discover().drafts.remove(0);
    let target = directory.path().join("outside.txt");
    std::fs::rename(&candidate.path, &target).unwrap();
    std::os::unix::fs::symlink(&target, &candidate.path).unwrap();
    assert!(draft.load().unwrap_err().contains("regular file"));
    assert!(target.exists());
}

#[test]
fn replacement_keeps_and_reoffers_an_original_changed_after_hydration() {
    let directory = tempfile::tempdir().unwrap();
    let replacement = Recovery::in_directory(directory.path()).unwrap();
    let candidate = abandoned(directory.path(), "original.rsk", 100);
    let source = candidate.source();
    let mut changed = candidate.snapshot.clone();
    changed.document.add_atom("N", Default::default());
    let bytes = serde_json::to_vec(&changed).unwrap();
    std::fs::write(&source.path, &bytes).unwrap();
    let saved = replacement
        .save_replacing(&candidate.snapshot.document, None, Some(&source))
        .unwrap();
    assert!(saved.kept);
    assert_eq!(saved.original.as_ref(), Some(&source));
    assert_eq!(std::fs::read(&source.path).unwrap(), bytes);
    assert_eq!(
        saved.offer.unwrap().load().unwrap().snapshot.document,
        changed.document
    );
    let copy: Snapshot =
        serde_json::from_slice(&std::fs::read(&replacement.session).unwrap()).unwrap();
    assert_eq!(copy.document, candidate.snapshot.document.current());
}

#[test]
fn retirement_rechecks_changes_after_the_replacement_was_saved() {
    let directory = tempfile::tempdir().unwrap();
    let replacement = Recovery::in_directory(directory.path()).unwrap();
    let candidate = abandoned(directory.path(), "original.rsk", 100);
    let source = candidate.source();
    replacement
        .save(&candidate.snapshot.document, None)
        .unwrap();
    let bytes = b"changed even to an invalid draft after the durable save";
    std::fs::write(&source.path, bytes).unwrap();
    let saved = source.retire(&replacement.session);
    assert!(saved.kept && saved.offer.is_none());
    assert_eq!(std::fs::read(&source.path).unwrap(), bytes);
    assert!(replacement.session.exists());
}

#[test]
fn retirement_does_not_unlink_a_writer_that_reclaimed_the_original_name() {
    let directory = tempfile::tempdir().unwrap();
    let candidate = abandoned(directory.path(), "original.rsk", 100);
    let source = candidate.source();
    let claimed = source.claim().unwrap();
    let bytes = b"a concurrent atomic writer reclaimed this original path";
    std::fs::write(&source.path, bytes).unwrap();
    let saved = source.retire_claimed(claimed.clone());
    assert!(saved.kept);
    assert_eq!(std::fs::read(&source.path).unwrap(), bytes);
    assert!(
        !claimed.exists(),
        "Only the exact originally offered bytes retired"
    );
}

#[test]
fn changed_claims_stay_recoverable_without_clobbering_a_new_original() {
    let directory = tempfile::tempdir().unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    let candidate = abandoned(directory.path(), "original.rsk", 100);
    let source = candidate.source();
    let claimed = source.claim().unwrap();
    let mut changed = candidate.snapshot.clone();
    changed.document.add_atom("N", Default::default());
    let claimed_bytes = serde_json::to_vec(&changed).unwrap();
    std::fs::write(&claimed, &claimed_bytes).unwrap();
    let mut newest = changed.clone();
    newest.document.add_atom("S", Default::default());
    let newest_bytes = serde_json::to_vec(&newest).unwrap();
    std::fs::write(&source.path, &newest_bytes).unwrap();
    let saved = source.retire_claimed(claimed.clone());
    assert!(saved.kept);
    assert_eq!(saved.offer.unwrap().path, claimed);
    assert_eq!(std::fs::read(&claimed).unwrap(), claimed_bytes);
    assert_eq!(std::fs::read(&source.path).unwrap(), newest_bytes);
    assert_eq!(store.discover().drafts.len(), 2);
}

#[test]
fn retirement_keeps_a_now_live_source_after_saving_its_copy() {
    let directory = tempfile::tempdir().unwrap();
    let replacement = Recovery::in_directory(directory.path()).unwrap();
    let mut candidate = abandoned(directory.path(), "original.rsk", 100);
    let path = directory
        .path()
        .join(format!("{}-now-live.json", std::process::id()));
    std::fs::rename(&candidate.path, &path).unwrap();
    candidate.path = path;
    let source = candidate.source();
    let bytes = std::fs::read(&source.path).unwrap();
    let saved = replacement
        .save_replacing(&candidate.snapshot.document, None, Some(&source))
        .unwrap();
    assert!(saved.kept && saved.offer.is_none());
    assert_eq!(std::fs::read(&source.path).unwrap(), bytes);
    assert!(replacement.session.exists());
}

#[test]
fn replacement_rejects_the_original_path_before_writing_any_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let candidate = abandoned(directory.path(), "original.rsk", 100);
    let source = candidate.source();
    let recovery = Recovery {
        session: source.path.clone(),
    };
    let changed = b"changed after this source token was offered";
    std::fs::write(&source.path, changed).unwrap();
    assert!(
        recovery
            .save_replacing(&candidate.snapshot.document, None, Some(&source))
            .unwrap_err()
            .contains("different recovery path")
    );
    assert_eq!(std::fs::read(&source.path).unwrap(), changed);
}

#[cfg(unix)]
#[test]
fn replacement_rejects_a_symlink_alias_before_overwriting_the_original() {
    let directory = tempfile::tempdir().unwrap();
    let candidate = abandoned(directory.path(), "original.rsk", 100);
    let source = candidate.source();
    let recovery = Recovery {
        session: directory.path().join("replacement.json"),
    };
    std::os::unix::fs::symlink(&source.path, &recovery.session).unwrap();
    let changed = b"changed bytes behind a replacement-path symlink";
    std::fs::write(&source.path, changed).unwrap();
    assert!(
        recovery
            .save_replacing(&candidate.snapshot.document, None, Some(&source))
            .is_err()
    );
    assert_eq!(std::fs::read(&source.path).unwrap(), changed);
    assert!(recovery.session.is_symlink());
}

#[test]
fn drafts_save_calculation_results_in_their_saved_form() {
    let directory = tempfile::Builder::new()
        .prefix("reshiki-recovery-science-test-")
        .tempdir()
        .unwrap();
    let store = Recovery::in_directory(directory.path()).unwrap();
    // Already at the calculations version, so the draft needs no version change.
    let (mut doc, _) = crate::payload::calculated_water();
    let stored = &mut doc.science.results[0];
    let mut heavy = (*stored.result).clone();
    heavy.gradient_hartree_per_bohr = vec![0.01; 9];
    stored.result = std::sync::Arc::new(heavy);
    assert_eq!(doc.version, doc.file_version());
    store.save(&doc, None).unwrap();
    let draft = std::fs::read_to_string(&store.session).unwrap();
    assert!(draft.contains("\"energy_hartree\""));
    assert!(!draft.contains("gradient_hartree_per_bohr"));
}
