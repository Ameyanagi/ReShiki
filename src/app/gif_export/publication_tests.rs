use super::*;

#[test]
fn separate_files_publish_with_numbered_track_names() {
    let dir = tempfile::tempdir().unwrap();
    let job = PreparedExport::separate(
        SeparateFiles::inspect(
            &dir.path().join("Example.gif"),
            ["π C3=C4 → σ C4–C5", "LUMO+1"].into_iter(),
            "gif",
        )
        .unwrap(),
        Arc::default(),
    )
    .unwrap();
    for i in 0..2 {
        std::fs::write(job.staged_at(i), [i as u8]).unwrap();
    }
    let ready = job.ready().unwrap();
    assert!(!dir.path().join("Example.gif").exists());
    assert!(ready.publish().unwrap().is_some());
    assert_eq!(
        std::fs::read(dir.path().join("Example-mo-1_pi-c3-c4-sigma-c4-c5.gif")).unwrap(),
        [0]
    );
    assert_eq!(
        std::fs::read(dir.path().join("Example-mo-2_lumo-1.gif")).unwrap(),
        [1]
    );
}

#[test]
fn canceled_separate_export_publishes_none_of_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let work = Arc::new(Work::default());
    let job = PreparedExport::separate(
        SeparateFiles::inspect(
            &dir.path().join("sample.mp4"),
            ["HOMO", "LUMO"].into_iter(),
            "mp4",
        )
        .unwrap(),
        work.clone(),
    )
    .unwrap();
    std::fs::write(job.staged_at(0), b"encoded first orbital").unwrap();
    work.cancel();
    assert!(job.publish().unwrap().is_none());
    assert!(!dir.path().join("sample-mo-1_homo.mp4").exists());
    assert!(!dir.path().join("sample-mo-2_lumo.mp4").exists());
}

#[test]
fn existing_separate_file_survives_and_earlier_new_files_are_rolled_back() {
    let dir = tempfile::tempdir().unwrap();
    let job = PreparedExport::separate(
        SeparateFiles::inspect(
            &dir.path().join("sample.glb"),
            ["HOMO", "LUMO"].into_iter(),
            "glb",
        )
        .unwrap(),
        Arc::default(),
    )
    .unwrap();
    for i in 0..2 {
        std::fs::write(job.staged_at(i), b"new").unwrap();
    }
    let ready = job.ready().unwrap();
    let existing = dir.path().join("sample-mo-2_lumo.glb");
    std::fs::write(&existing, b"existing").unwrap();
    assert!(ready.publish().is_err());
    assert_eq!(std::fs::read(existing).unwrap(), b"existing");
    assert!(!dir.path().join("sample-mo-1_homo.glb").exists());
}

#[test]
fn confirmed_replacement_restores_old_files_if_a_later_rename_fails() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("example.gif");
    let names = ["π", "σ", "α LUMO"];
    let first = dir.path().join("example-mo-1_pi.gif");
    let second = dir.path().join("example-mo-2_sigma.gif");
    let third = dir.path().join("example-mo-3_α-lumo.gif");
    for complete in [false, true] {
        std::fs::write(&first, b"old one").unwrap();
        std::fs::write(&second, b"old two").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&first, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let files = SeparateFiles::inspect(&base, names.into_iter(), "gif").unwrap();
        assert_eq!(files.replacements(), 2);
        let job = PreparedExport::separate(files, Arc::default()).unwrap();
        std::fs::write(job.staged_at(0), b"new one").unwrap();
        std::fs::write(job.staged_at(1), b"new two").unwrap();
        if complete {
            std::fs::write(job.staged_at(2), b"new three").unwrap();
        }
        let result = job.ready().unwrap().publish();
        if complete {
            assert!(result.unwrap().is_some());
            assert_eq!(std::fs::read(&first).unwrap(), b"new one");
            assert_eq!(std::fs::read(&second).unwrap(), b"new two");
            assert_eq!(std::fs::read(&third).unwrap(), b"new three");
        } else {
            assert!(result.is_err());
            assert_eq!(std::fs::read(&first).unwrap(), b"old one");
            assert_eq!(std::fs::read(&second).unwrap(), b"old two");
            assert!(!third.exists());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&first).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
    assert!(!base.exists());
}

#[cfg(unix)]
#[test]
fn separate_export_preserves_a_numbered_symlink_and_updates_its_target() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("sample-mo-1_homo.gif");
    let target = dir.path().join("slides.gif");
    std::fs::write(&target, b"old").unwrap();
    std::os::unix::fs::symlink("slides.gif", &link).unwrap();
    let files = SeparateFiles::inspect(&dir.path().join("sample.gif"), ["HOMO"].into_iter(), "gif")
        .unwrap();
    assert_eq!(files.replacements(), 1);
    let export = PreparedExport::separate(files, Arc::default()).unwrap();
    std::fs::write(export.staged_at(0), b"new").unwrap();
    assert_eq!(
        export.ready().unwrap().publish().unwrap(),
        Some(link.clone())
    );
    assert!(link.is_symlink());
    assert_eq!(std::fs::read(target).unwrap(), b"new");

    std::os::unix::fs::symlink("./slides.gif", dir.path().join("sample-mo-2_lumo.gif")).unwrap();
    assert!(
        SeparateFiles::inspect(
            &dir.path().join("sample.gif"),
            ["HOMO", "LUMO"].into_iter(),
            "gif"
        )
        .is_err()
    );
}
