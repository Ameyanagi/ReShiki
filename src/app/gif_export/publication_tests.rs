use super::*;

#[test]
fn separate_files_publish_with_numbered_track_names() {
    let dir = tempfile::tempdir().unwrap();
    let job = PreparedExport::separate(
        dir.path().join("Example.gif"),
        ["π C3=C4 → σ C4–C5", "LUMO+1"].into_iter(),
        "gif",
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
        std::fs::read(dir.path().join("Example-mo-1_π-c3-c4-σ-c4-c5.gif")).unwrap(),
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
        dir.path().join("sample.mp4"),
        ["HOMO", "LUMO"].into_iter(),
        "mp4",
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
        dir.path().join("sample.glb"),
        ["HOMO", "LUMO"].into_iter(),
        "glb",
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
