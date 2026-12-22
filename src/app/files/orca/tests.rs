use super::*;

fn enabled(path: &Path) {
    std::fs::write(path, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn discovers_orca_2mkl_from_configuration_path_and_versioned_install() {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    let installed = root.path().join("orca/6.1.1");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&installed).unwrap();
    let helper = installed.join(executable("orca_2mkl"));
    enabled(&helper);
    let expected = helper.canonicalize().unwrap();
    let orca = installed.join(executable("orca"));
    enabled(&orca);
    assert_eq!(
        find("orca_2mkl", std::slice::from_ref(&orca), None, &[]),
        Some(expected.clone())
    );
    assert_eq!(
        find("orca_2mkl", &[], Some(installed.as_os_str()), &[]),
        Some(expected.clone())
    );
    assert_eq!(
        find("orca_2mkl", &[], None, &[root.path().join("orca")]),
        Some(expected.clone())
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(orca, bin.join(executable("orca"))).unwrap();
        assert_eq!(
            find("orca_2mkl", &[], Some(bin.as_os_str()), &[]),
            Some(expected)
        );
    }
    assert!(find("orca_2mkl", &[], None, &[]).is_none());
    assert_eq!(
        prepare_with(None, Path::new("water.gbw"), b"", &AtomicBool::new(false)).unwrap_err(),
        "Set RESHIKI_ORCA_PATH to your ORCA installation, or run orca_2mkl name -molden and open name.molden.input"
    );
}

#[cfg(unix)]
#[test]
fn converter_times_out_and_can_be_cancelled() {
    let temp = tempfile::tempdir().unwrap();
    let helper = temp.path().join("test-converter");
    enabled(&helper);
    std::fs::write(&helper, "#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let start = Instant::now();
    let error = convert(&helper, b"input", &flag, Duration::from_millis(80)).unwrap_err();
    assert!(error.contains("timed out"), "{error}");
    assert!(start.elapsed() < Duration::from_secs(5));
    let cancellation = Arc::clone(&flag);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        cancellation.store(true, Ordering::Release);
    });
    let error = convert(&helper, b"input", &flag, TIMEOUT).unwrap_err();
    assert_eq!(error, "ORCA conversion canceled");
}

#[tokio::test]
#[ignore = "runs a local ORCA calculation when ORCA is installed"]
async fn orca_water_gbw_opens_in_the_orbitals_palette() {
    use iced::futures::StreamExt;
    use iced_runtime::{Action as RuntimeAction, task::into_stream};

    let (Some(orca), Some(_)) = (discover("orca"), discover("orca_2mkl")) else {
        eprintln!("Skipped: ORCA and orca_2mkl must be installed");
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("water.inp"),
        "! HF STO-3G TightSCF\n* xyz 0 1\nO 0 0 0\nH 0.758 0 0.504\nH -0.758 0 0.504\n*\n",
    )
    .unwrap();
    let start = Instant::now();
    let output = tokio::time::timeout(
        TIMEOUT,
        tokio::process::Command::new(orca)
            .arg("water.inp")
            .current_dir(temp.path())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let generated = start.elapsed();
    let path = temp.path().join("water.gbw");
    let (mut app, _) = App::new();
    let opened = super::super::read(path).await;
    let task = app.update(Message::FilePrepared(opened));
    let mut stream = into_stream(task).unwrap();
    let finished = loop {
        match stream.next().await {
            Some(RuntimeAction::Output(message @ Message::Orca(Action::Finished(..)))) => {
                break message;
            }
            Some(_) => {}
            None => panic!("the file-open worker returned no conversion result"),
        }
    };
    let _ = app.update(finished);
    crate::app::files::tests::import_chosen(&mut app, true).await;
    assert!(!app.error, "{}", app.status);
    let doc = &app.tab.doc;
    let [result] = doc.science.results.as_slice() else {
        panic!("{}", app.status)
    };
    let orbitals = result.result.orbitals.as_ref().unwrap();
    assert!(orbitals.alpha.energies_hartree.len() > 5);
    assert!(
        matches!(&result.result.provenance.source, reshiki::qcdata::Source::Imported { file_name, .. } if file_name == "water.gbw")
    );
    assert!(app.xtb_inspector_palette().is_some());
    let shown = app.display_document();
    assert!(reshiki::models3d::surface::draw::figure_ready(
        shown,
        &shown.models[0]
    ));
    assert_eq!(shown.models[0].surface.as_ref().unwrap().orbital.index, 4);
    let _ = app.update(Message::Xtb(crate::app::xtb::Action::Orbitals(
        crate::app::xtb::orbitals::Action::Lumo,
    )));
    assert_eq!(
        app.display_document().models[0]
            .surface
            .as_ref()
            .unwrap()
            .orbital
            .index,
        5
    );
    assert!(!temp.path().join("water.molden.input").exists());
    eprintln!(
        "ORCA H₂O generation {generated:?}; conversion and open {:?}",
        start.elapsed() - generated
    );
}

#[test]
fn discovers_installer_named_folders() {
    let root = tempfile::tempdir().unwrap();
    for folder in [
        "orca_6_1_1_linux_x86-64_shared_openmpi418",
        "ORCA_6.1.1",
        "ORCA 6.1.1",
    ] {
        let scan = root.path().join(folder);
        let installed = scan.join(folder).join("bin");
        std::fs::create_dir_all(&installed).unwrap();
        let helper = installed.join(executable("orca_2mkl"));
        enabled(&helper);
        assert_eq!(
            find("orca_2mkl", &[], None, &[scan]),
            Some(helper.canonicalize().unwrap())
        );
    }
}

#[cfg(unix)]
#[test]
fn resolves_a_shell_wrapper_without_executing_it() {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    let install = root.path().join("ORCA distribution");
    std::fs::create_dir(&bin).unwrap();
    std::fs::create_dir(&install).unwrap();
    let wrapper = bin.join("orca");
    enabled(&wrapper);
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nexport ORCA_DIR=\"{}\"\nexec \"$ORCA_DIR/orca\" \"$@\"\n",
            install.display()
        ),
    )
    .unwrap();
    let helper = install.join("orca_2mkl");
    enabled(&helper);
    assert_eq!(
        find("orca_2mkl", &[], Some(bin.as_os_str()), &[]),
        Some(helper.canonicalize().unwrap())
    );
}
