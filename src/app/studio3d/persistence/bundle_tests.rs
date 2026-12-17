//! Bundle exports preserve existing electronic structure inputs.
use super::super::input::{
    GeneratedFile, InputConfig, InputFormat, generate_files, generate_neb_files,
};
use super::super::structure::{Preset, Structure};
use super::write_input_bundle;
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
    let silicon = Structure::preset(Preset::Silicon);
    let vasp = generate_files(
        &silicon,
        &InputConfig {
            format: InputFormat::Vasp,
            ..Default::default()
        },
        &Default::default(),
    )
    .unwrap();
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
    for (files, suffix) in [(&vasp, "KPOINTS"), (&orca, "_product.xyz")] {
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
