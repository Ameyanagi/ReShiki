//! Bundle exports preserve existing electronic structure inputs.
use super::super::input::{
    GeneratedFile, InputConfig, InputFormat, generate_files, generate_neb_files,
};
use super::super::structure::{Preset, Structure};
use super::{publish_input_files, write_input_bundle};
use std::fs;

fn neb_bundle(images: usize) -> Vec<GeneratedFile> {
    let reactant = Structure::preset(Preset::Silicon);
    let mut product = reactant.clone();
    product.atoms[1].xyz[0] += 0.2;
    let input = InputConfig {
        format: InputFormat::Vasp,
        ..Default::default()
    };
    generate_neb_files(&reactant, &product, None, &input, images).unwrap()
}

fn single_vasp_bundle() -> Vec<GeneratedFile> {
    let silicon = Structure::preset(Preset::Silicon);
    generate_files(
        &silicon,
        &InputConfig {
            format: InputFormat::Vasp,
            ..Default::default()
        },
        &Default::default(),
    )
    .unwrap()
}

#[test]
fn bundle_checks_every_destination_and_old_endpoints_before_writing() {
    let files = neb_bundle(9);
    for name in ["INCAR", "00_POSCAR", "08_POSCAR", "06_POSCAR", "POSCAR"] {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(name);
        if name == "08_POSCAR" {
            fs::create_dir(&path).unwrap();
        } else {
            fs::write(&path, "previous run").unwrap();
        }
        let err = write_input_bundle(folder.path(), &files).unwrap_err();
        assert!(err.contains(name), "{err}");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        if name == "08_POSCAR" {
            assert!(path.is_dir());
        } else {
            assert_eq!(fs::read_to_string(path).unwrap(), "previous run");
        }
    }
}

#[test]
fn bundle_recognizes_previous_vasp_endpoints_with_different_case() {
    for (images, name) in [(7, "08_PosCaR"), (9, "06_poscar"), (9, "Poscar")] {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(name);
        fs::write(&path, "keep").unwrap();
        let err = write_input_bundle(folder.path(), &neb_bundle(images)).unwrap_err();
        assert!(err.contains(name), "{err}");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(path).unwrap(), "keep");
    }
}

#[test]
fn bundle_leaves_a_previous_kpoint_grid_or_orca_product_intact() {
    let vasp = single_vasp_bundle();
    let ethanol = Structure::preset(Preset::Ethanol);
    let mut product = ethanol.clone();
    product.atoms[1].xyz[0] += 0.25;
    let orca = generate_neb_files(
        &ethanol,
        &product,
        None,
        &InputConfig {
            format: InputFormat::Orca,
            ..Default::default()
        },
        9,
    )
    .unwrap();
    for (files, suffix) in [(&vasp, "KPOINTS"), (&orca, "_product_input.xyz")] {
        let folder = tempfile::tempdir().unwrap();
        let name = &files
            .iter()
            .find(|file| file.name.ends_with(suffix))
            .unwrap()
            .name;
        let path = folder.path().join(name);
        fs::write(&path, "keep").unwrap();
        let err = write_input_bundle(folder.path(), files).unwrap_err();
        assert!(err.contains(name), "{err}");
        assert_eq!(fs::read_to_string(path).unwrap(), "keep");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}

#[test]
fn bundle_writes_the_previewed_files_beside_an_existing_potcar() {
    let folder = tempfile::tempdir().unwrap();
    let potcar = folder.path().join("POTCAR");
    fs::write(&potcar, "keep").unwrap();
    let note = folder.path().join("my_Poscar");
    fs::write(&note, "notes").unwrap();
    let files = neb_bundle(9);
    write_input_bundle(folder.path(), &files).unwrap();
    assert_eq!(fs::read_to_string(potcar).unwrap(), "keep");
    assert_eq!(fs::read_to_string(note).unwrap(), "notes");
    for file in files {
        assert_eq!(
            fs::read_to_string(folder.path().join(file.name)).unwrap(),
            file.text
        );
    }
}

#[test]
fn concurrent_bundle_exports_publish_only_the_winning_run() {
    // Both exporters have already found the folder free. The single-structure
    // preview starts with POSCAR and the path preview starts with INCAR.
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    fs::write(folder.join("POTCAR"), "keep").unwrap();
    let single = single_vasp_bundle();
    let path = neb_bundle(7);
    let ready = std::sync::Barrier::new(2);
    let publish = |files: &[GeneratedFile]| {
        ready.wait();
        publish_input_files(folder, files)
    };
    let (single_result, path_result) = std::thread::scope(|scope| {
        let other = scope.spawn(|| publish(&single));
        let result = publish(&path);
        (other.join().unwrap(), result)
    });
    let (winner, conflict) = match (single_result, path_result) {
        (Ok(()), Err(e)) => (single, e),
        (Err(e), Ok(())) => (path, e),
        results => panic!("Expected one successful export, got {results:?}"),
    };
    assert!(conflict.contains("INCAR"), "{conflict}");
    assert_eq!(fs::read_dir(folder).unwrap().count(), winner.len() + 1);
    assert_eq!(fs::read_to_string(folder.join("POTCAR")).unwrap(), "keep");
    for file in winner {
        assert_eq!(
            fs::read_to_string(folder.join(file.name)).unwrap(),
            file.text
        );
    }
}

#[test]
fn bundle_refuses_a_file_created_after_the_folder_check() {
    for name in ["INCAR", "KPOINTS"] {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(name);
        let files = single_vasp_bundle();
        fs::write(&path, "other process").unwrap();
        let err = publish_input_files(folder.path(), &files).unwrap_err();
        assert!(err.contains(name), "{err}");
        assert_eq!(fs::read_to_string(path).unwrap(), "other process");
        if name == "INCAR" {
            assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        }
    }
}

#[cfg(unix)]
#[test]
fn bundle_refuses_a_late_symlink_without_writing_through_it() {
    let folder = tempfile::tempdir().unwrap();
    let link = folder.path().join("INCAR");
    let target = folder.path().join("unrelated");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let err = publish_input_files(folder.path(), &neb_bundle(7)).unwrap_err();
    assert!(err.contains("INCAR"), "{err}");
    assert!(link.is_symlink());
    assert!(!target.exists());
}
