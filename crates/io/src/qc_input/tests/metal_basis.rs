use super::*;

fn metal_settings(frame: &Frame, program: Program, job: Job) -> Settings {
    let mut settings = settings(program, job);
    settings.multiplicity = if frame.electrons() % 2 == 0 { 1 } else { 2 };
    settings
}

fn tris_bipyridine_ruthenium() -> Frame {
    let numbers = [vec![44], vec![6; 30], vec![7; 6], vec![1; 24]].concat();
    Frame {
        // Only the order and identities matter to the input writer.
        positions_angstrom: (0..numbers.len())
            .map(|i| [i as f64 / 8.0, 0.0, 0.0])
            .collect(),
        numbers,
        charge: 2,
        multiplicity: 1,
        ..water()
    }
}

#[test]
fn gaussian_writes_ruthenium_basis_and_ecp_sections_with_exact_spacing() {
    let frame = tris_bipyridine_ruthenium();
    let mut config = metal_settings(&frame, Program::Gaussian, Job::OptFreq);
    config.title = "[Ru(bpy)3]2+".into();
    config.method = "B3LYP".into();
    config.basis = "6-31G(d)".into();
    config.charge = 2;
    config.solvation = Solvation::Smd(Solvent::Water);
    for metal in ["SDD", "LANL2DZ"] {
        config.metal_basis = metal.into();
        let output = write(&config, &geometry(&frame), "ru-bpy3", GENERATOR).unwrap();
        let text = output.main.text;
        // GenECP includes Pseudo=Read. See https://gaussian.com/gen/ and
        // https://gaussian.com/pseudo/ for the center cards and terminators.
        assert!(text.starts_with(concat!(
            "%nprocshared=8\n%mem=16GB\n%chk=ru-bpy3.chk\n",
            "#p B3LYP/GenECP Opt=Tight Freq SCF=Tight SCRF=(SMD,Solvent=Water)\n\n",
            "[Ru(bpy)3]2+\n\n2 1\n",
        )));
        let (molecule, tail) = text.split_once("\n\nC H N 0\n").unwrap();
        assert!(!molecule.ends_with('\n'));
        assert_eq!(molecule.split("\n\n").last().unwrap().lines().count(), 62);
        assert_eq!(
            tail,
            format!("6-31G(d)\n****\nRu 0\n{metal}\n****\n\nRu 0\n{metal}\n\n")
        );
        assert!(
            output
                .warnings
                .contains(&"B3LYP has no dispersion correction.".into())
        );
    }
}

#[test]
fn gaussian_keeps_the_main_ecp_only_on_elements_using_the_main_basis() {
    let frame = Frame {
        numbers: vec![26, 44, 17],
        ..water()
    };
    let mut config = metal_settings(&frame, Program::Gaussian, Job::TransitionState);
    config.method = "B3LYP".into();
    config.basis = "LANL2DZ".into();
    config.metal_basis = "def2-TZVP".into();
    config.charge = 0;
    config.multiplicity = 2;
    let output = write(&config, &geometry(&frame), "metal-ts", GENERATOR).unwrap();
    let text = output.main.text;
    assert!(
        text.contains("#p UB3LYP/GenECP Opt=(TS,CalcFC,Tight) Freq SCF=Tight\n\nwater\n\n0 2\n")
    );
    assert!(text.ends_with(
        "\n\nCl 0\nLANL2DZ\n****\nFe Ru 0\nDef2TZVP\n****\n\nCl 0\nLANL2DZ\nRu 0\ndef2\n\n"
    ));

    config.basis = "def2-SVP".into();
    let output = write(&config, &geometry(&frame), "metal-ts", GENERATOR).unwrap();
    assert!(
        output
            .main
            .text
            .ends_with("\n\nCl 0\nDef2SVP\n****\nFe Ru 0\nDef2TZVP\n****\n\nRu 0\ndef2\n\n")
    );
    config.metal_basis.clear();
    let output = write(&config, &geometry(&frame), "metal-ts", GENERATOR).unwrap();
    assert!(output.main.text.contains("UB3LYP/Def2SVP"));
    assert!(!output.main.text.contains("****"));
}

#[test]
fn gaussian_all_electron_metal_override_uses_gen_and_omits_empty_main_group() {
    let frame = Frame {
        numbers: vec![26; 3],
        ..water()
    };
    let mut config = metal_settings(&frame, Program::Gaussian, Job::Optimize);
    config.metal_basis = "def2-TZVP".into();
    let output = write(&config, &geometry(&frame), "iron", GENERATOR).unwrap();
    assert!(
        output
            .main
            .text
            .contains("#p B3LYP/Gen EmpiricalDispersion=GD3BJ Opt=Tight SCF=Tight\n")
    );
    assert!(output.main.text.ends_with("\n\nFe 0\nDef2TZVP\n****\n\n"));
}

#[test]
fn gaussian_qst3_prints_one_basis_section_after_the_last_geometry() {
    let frame = tris_bipyridine_ruthenium();
    let mut config = metal_settings(&frame, Program::Gaussian, Job::Qst3);
    config.metal_basis = "SDD".into();
    let geometry = Geometry {
        reactant: Some(&frame),
        product: Some(&frame),
        ..geometry(&frame)
    };
    let output = write(&config, &geometry, "metal-qst3", GENERATOR).unwrap();
    let text = output.main.text;
    let guess = text.find("water TS guess\n\n").unwrap();
    let basis = text.find("\n\nC H N 0\n").unwrap();
    assert!(guess < basis);
    assert_eq!(text.matches("****").count(), 2);
    assert!(text.ends_with("****\n\nRu 0\nSDD\n\n"));
}

#[test]
fn orca_assigns_one_valence_basis_and_matching_potential_per_element() {
    let frame = Frame {
        numbers: vec![44, 46, 44],
        ..water()
    };
    let mut config = metal_settings(&frame, Program::Orca, Job::OptFreq);
    config.method = "B3LYP".into();
    config.basis = "def2-SVP".into();
    config.charge = 2;
    for (basis, ecp) in [("LANL2DZ", "HayWadt"), ("def2-TZVP", "def2-ECP")] {
        config.metal_basis = basis.into();
        let output = write(&config, &geometry(&frame), "metal", GENERATOR).unwrap();
        let text = output.main.text;
        assert!(text.contains("! B3LYP def2-SVP TightOpt Freq TightSCF\n"));
        assert!(text.contains(&format!(
            concat!(
                "%basis\n  NewGTO Pd \"{}\" end\n  NewECP Pd \"{}\" end\n",
                "  NewGTO Ru \"{}\" end\n  NewECP Ru \"{}\" end\nend\n\n* xyz 2 1\n",
            ),
            basis, ecp, basis, ecp
        )));
        assert_eq!(text.matches("NewECP").count(), 2);
    }
}

#[test]
fn orca_removes_a_global_ecp_for_an_all_electron_def2_override() {
    let frame = Frame {
        numbers: vec![26, 6, 1],
        ..water()
    };
    let mut config = metal_settings(&frame, Program::Orca, Job::SinglePoint);
    config.basis = "LANL2DZ".into();
    config.metal_basis = "def2-TZVP".into();
    let output = write(&config, &geometry(&frame), "iron", GENERATOR).unwrap();
    assert!(
        output
            .main
            .text
            .contains("%basis\n  NewGTO Fe \"def2-TZVP\" end\n  DelECP Fe\nend\n")
    );
}

#[test]
fn orca_finds_the_main_orbital_basis_after_auxiliary_keywords() {
    let frame = tris_bipyridine_ruthenium();
    let mut config = metal_settings(&frame, Program::Orca, Job::SinglePoint);
    config.metal_basis = "x2c-TZVPall / none".into();
    for basis in ["def2-SVP/C def2-SVP", "def2/J def2/JK def2-SVP"] {
        config.basis = basis.into();
        let output = write(&config, &geometry(&frame), "ruthenium", GENERATOR).unwrap();
        assert!(output.main.text.contains("DelECP Ru\n"), "{basis}");
    }

    config.basis = "def2-SVP/C".into();
    config.extra = "X2C x2c-SVPall".into();
    let output = write(&config, &geometry(&frame), "ruthenium", GENERATOR).unwrap();
    assert!(!output.main.text.contains("DelECP"));
    config.extra = "X2C def2-SVP".into();
    let output = write(&config, &geometry(&frame), "ruthenium", GENERATOR).unwrap();
    assert!(output.main.text.contains("DelECP Ru\n"));
}

#[test]
fn typed_metal_basis_and_ecp_names_pass_through() {
    let frame = tris_bipyridine_ruthenium();
    let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
    config.metal_basis = "  MyBasis / MyECP  ".into();
    let output = write(&config, &geometry(&frame), "custom", GENERATOR).unwrap();
    assert!(
        output
            .main
            .text
            .ends_with("Ru 0\nMyBasis\n****\n\nRu 0\nMyECP\n\n")
    );
    config.program = Program::Orca;
    let output = write(&config, &geometry(&frame), "custom", GENERATOR).unwrap();
    assert!(
        output
            .main
            .text
            .contains("%basis\n  NewGTO Ru \"MyBasis\" end\n  NewECP Ru \"MyECP\" end\nend\n")
    );
}

#[test]
fn same_as_main_and_metal_free_inputs_keep_their_original_text() {
    for program in [
        Program::Gaussian,
        Program::Orca,
        Program::Gamess,
        Program::Xyz,
    ] {
        let frame = water();
        let mut config = metal_settings(&frame, program, Job::SinglePoint);
        let original = write(&config, &geometry(&frame), "water", GENERATOR).unwrap();
        config.metal_basis = "LANL2DZ".into();
        let with_hidden_metal_basis =
            write(&config, &geometry(&frame), "water", GENERATOR).unwrap();
        assert_eq!(with_hidden_metal_basis.main, original.main);
        assert_eq!(with_hidden_metal_basis.warnings, original.warnings);
    }
    let frame = tris_bipyridine_ruthenium();
    let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
    let original = write(&config, &geometry(&frame), "metal", GENERATOR).unwrap();
    config.metal_basis = "Same as main".into();
    assert_eq!(
        write(&config, &geometry(&frame), "metal", GENERATOR)
            .unwrap()
            .main,
        original.main
    );
}

#[test]
fn unsupported_metal_bases_report_an_alternative() {
    let frame = tris_bipyridine_ruthenium();
    let mut config = metal_settings(&frame, Program::Orca, Job::SinglePoint);
    config.metal_basis = "SDD".into();
    assert_eq!(
        write(&config, &geometry(&frame), "metal", GENERATOR)
            .unwrap_err()
            .to_string(),
        "ORCA has no SDD valence basis. Use def2-TZVP.",
    );
    config.program = Program::Gaussian;
    config.metal_basis = "LANL2TZ(f)".into();
    assert_eq!(
        write(&config, &geometry(&frame), "metal", GENERATOR)
            .unwrap_err()
            .to_string(),
        "Gaussian: use LANL2DZ or Basis / ECP.",
    );
}

#[test]
fn gamess_requires_a_choice_when_a_metal_basis_is_requested() {
    let frame = Frame {
        numbers: vec![26, 6, 2],
        ..water()
    };
    let mut config = metal_settings(&frame, Program::Gamess, Job::SinglePoint);
    write(&config, &geometry(&frame), "metal", GENERATOR).unwrap();
    config.metal_basis = "SDD".into();
    let error = write(&config, &geometry(&frame), "metal", GENERATOR).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Choose Use main basis or another program.")
    );
}

#[test]
fn gaussian_typed_all_electron_basis_on_iron_uses_gen() {
    let frame = Frame {
        numbers: vec![26, 6, 1],
        ..water()
    };
    let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
    for basis in ["DGDZVP", "6-311+G(d)"] {
        config.metal_basis = basis.into();
        let text = write(&config, &geometry(&frame), "iron", GENERATOR)
            .unwrap()
            .main
            .text;
        assert!(text.contains("B3LYP/Gen "));
        assert!(text.ends_with(&format!(
            "\n\nC H 0\nDef2SVP\n****\nFe 0\n{basis}\n****\n\n"
        )));
    }
}

#[test]
fn typed_def2_bases_infer_the_programs_def2_ecp() {
    let frame = tris_bipyridine_ruthenium();
    for (basis, gaussian) in [("def2-SVP", "Def2SVP"), ("def2-TZVPP", "Def2TZVPP")] {
        let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
        config.metal_basis = basis.into();
        let text = write(&config, &geometry(&frame), "ruthenium", GENERATOR)
            .unwrap()
            .main
            .text;
        assert!(text.contains("B3LYP/GenECP "));
        assert!(text.ends_with(&format!("Ru 0\n{gaussian}\n****\n\nRu 0\ndef2\n\n")));
        config.program = Program::Orca;
        let text = write(&config, &geometry(&frame), "ruthenium", GENERATOR)
            .unwrap()
            .main
            .text;
        assert!(text.contains(&format!(
            "NewGTO Ru \"{basis}\" end\n  NewECP Ru \"def2-ECP\" end\n"
        )));
    }
}

#[test]
fn typed_none_overrides_the_inferred_ecp_on_heavy_atoms() {
    let frame = tris_bipyridine_ruthenium();
    let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
    config.metal_basis = "UGBS / NONE".into();
    let text = write(&config, &geometry(&frame), "ruthenium", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(text.contains("B3LYP/Gen "));
    assert!(text.ends_with("Ru 0\nUGBS\n****\n\n"));
    config.program = Program::Orca;
    config.metal_basis = "x2c-TZVPall / none".into();
    let text = write(&config, &geometry(&frame), "ruthenium", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(text.contains("NewGTO Ru \"x2c-TZVPall\" end\n  DelECP Ru\nend\n"));
    config.basis = "x2c-SVPall".into();
    let text = write(&config, &geometry(&frame), "ruthenium", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(text.contains("NewGTO Ru \"x2c-TZVPall\" end\nend\n"));
    config.basis.clear();
    config.extra = "def2-SVP".into();
    let text = write(&config, &geometry(&frame), "ruthenium", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(text.contains("DelECP Ru\n"));
    config.extra = "def2-SVP NoECP".into();
    let text = write(&config, &geometry(&frame), "ruthenium", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(!text.contains("DelECP"));
}

#[test]
fn known_all_electron_basis_names_need_no_slash() {
    let frame = tris_bipyridine_ruthenium();
    let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
    config.metal_basis = "DGDZVP".into();
    let text = write(&config, &geometry(&frame), "ruthenium", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(text.ends_with("Ru 0\nDGDZVP\n****\n\n"));

    config.program = Program::Orca;
    config.basis.clear();
    config.extra = "x2c-SVPall".into();
    config.metal_basis = "x2c-TZVPall".into();
    let text = write(&config, &geometry(&frame), "ruthenium", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(text.contains("NewGTO Ru \"x2c-TZVPall\" end\nend\n"));
}

#[test]
fn unrecognized_heavy_atom_basis_requires_an_explicit_ecp_choice() {
    let frame = tris_bipyridine_ruthenium();
    for program in [Program::Gaussian, Program::Orca] {
        let mut config = metal_settings(&frame, program, Job::SinglePoint);
        for selection in ["MyBasis", "MyBasis / none"] {
            config.metal_basis = selection.into();
            assert_eq!(
                write(&config, &geometry(&frame), "ruthenium", GENERATOR)
                    .unwrap_err()
                    .to_string(),
                "MyBasis needs an ECP for Ru. Enter MyBasis / ECP."
            );
        }
        config.metal_basis = "MyBasis /".into();
        assert_eq!(
            write(&config, &geometry(&frame), "ruthenium", GENERATOR)
                .unwrap_err()
                .to_string(),
            "For Ru, enter Basis / ECP or Basis / none."
        );
    }
}

#[test]
fn an_unknown_basis_on_iron_accepts_both_implicit_and_explicit_none() {
    let frame = Frame {
        numbers: vec![26, 6, 1],
        ..water()
    };
    for program in [Program::Gaussian, Program::Orca] {
        let mut config = metal_settings(&frame, program, Job::SinglePoint);
        config.metal_basis = "MyBasis".into();
        let implicit = write(&config, &geometry(&frame), "iron", GENERATOR).unwrap();
        config.metal_basis = "MyBasis / none".into();
        let explicit = write(&config, &geometry(&frame), "iron", GENERATOR).unwrap();
        assert_eq!(implicit.main, explicit.main);
    }
}

#[test]
fn uncovered_main_basis_is_rejected_when_left_on_heavy_atoms() {
    let frame = tris_bipyridine_ruthenium();
    for program in [Program::Gaussian, Program::Orca, Program::Gamess] {
        for basis in ["6-31G(d)", "cc-pVTZ"] {
            let mut config = metal_settings(&frame, program, Job::SinglePoint);
            config.basis = basis.into();
            for (selection, ending) in [("", "."), ("Same as main", ". Pick a heavy-atom basis.")] {
                config.metal_basis = selection.into();
                let warning = format!("{basis} has no Ru{ending}");
                let error = write(&config, &geometry(&frame), "ruthenium", GENERATOR).unwrap_err();
                assert_eq!(error.to_string(), warning);
            }
            config.metal_basis = "LANL2DZ".into();
            let output = write(&config, &geometry(&frame), "ruthenium", GENERATOR);
            assert_eq!(output.is_ok(), program != Program::Gamess);
        }
    }
}

#[test]
fn basis_free_methods_skip_the_heavy_atom_basis() {
    let frame = tris_bipyridine_ruthenium();
    for (program, method) in [(Program::Gaussian, "PM6"), (Program::Orca, "XTB2")] {
        let mut config = metal_settings(&frame, program, Job::SinglePoint);
        config.method = method.into();
        config.basis = "6-31G(d)".into();
        config.metal_basis = "MyBasis".into();
        let output = write(&config, &geometry(&frame), "ruthenium", GENERATOR).unwrap();
        assert!(!output.main.text.contains("6-31G(d)"));
        assert!(!output.main.text.contains("/Gen"));
        assert!(!output.main.text.contains("%basis"));
        assert!(
            !output
                .warnings
                .iter()
                .any(|warning| warning.contains("has no Ru"))
        );
    }
}

#[test]
fn gaussian_applies_the_heavy_atom_basis_to_iodine() {
    let frame = Frame {
        numbers: vec![53],
        positions_angstrom: vec![[0.0; 3]],
        ..water()
    };
    let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
    config.charge = -1;
    config.multiplicity = 1;
    config.metal_basis = "def2-TZVP".into();
    let text = write(&config, &geometry(&frame), "iodide", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(text.ends_with("\n\nI 0\nDef2TZVP\n****\n\nI 0\ndef2\n\n"));
}

#[test]
fn gaussian_reports_that_lanl2dz_lacks_cerium() {
    let frame = Frame {
        numbers: vec![58],
        positions_angstrom: vec![[0.0; 3]],
        ..water()
    };
    let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
    config.metal_basis = "LANL2DZ".into();
    assert_eq!(
        write(&config, &geometry(&frame), "cerium", GENERATOR)
            .unwrap_err()
            .to_string(),
        "Gaussian: no LANL2DZ for Ce."
    );
}

#[test]
fn orca_lanl_bases_assign_haywadt_on_iron() {
    let frame = Frame {
        numbers: vec![26, 6, 1],
        ..water()
    };
    let mut config = metal_settings(&frame, Program::Orca, Job::SinglePoint);
    for basis in ["LANL2DZ", "LANL2TZ(f)"] {
        config.metal_basis = basis.into();
        let text = write(&config, &geometry(&frame), "iron", GENERATOR)
            .unwrap()
            .main
            .text;
        assert!(text.contains(&format!(
            "NewGTO Fe \"{basis}\" end\n  NewECP Fe \"HayWadt\" end\n"
        )));
    }
    config.metal_basis = "def2-TZVP".into();
    let text = write(&config, &geometry(&frame), "iron", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(text.contains("NewGTO Fe \"def2-TZVP\" end\nend\n"));
}

#[test]
fn valence_only_bases_reject_an_explicit_none_on_affected_atoms() {
    for (program, basis, number, symbol) in [
        (Program::Gaussian, "def2-TZVP", 46, "Pd"),
        (Program::Orca, "def2-TZVP", 46, "Pd"),
        (Program::Gaussian, "SDD", 26, "Fe"),
        (Program::Orca, "LANL2DZ", 26, "Fe"),
        (Program::Orca, "LANL2TZ", 26, "Fe"),
        (Program::Orca, "CRENBL", 26, "Fe"),
    ] {
        let frame = Frame {
            numbers: vec![number, 6, 1],
            ..water()
        };
        let mut config = metal_settings(&frame, program, Job::SinglePoint);
        config.metal_basis = format!("{basis} / none");
        let error = write(&config, &geometry(&frame), "metal", GENERATOR).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("{basis} needs an ECP for {symbol}. Enter {basis} / ECP.")
        );
    }

    let frame = Frame {
        numbers: vec![26, 6, 1],
        ..water()
    };
    let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
    config.metal_basis = "def2-TZVP / none".into();
    let output = write(&config, &geometry(&frame), "iron", GENERATOR).unwrap();
    assert!(output.main.text.contains("/Gen "));
    assert!(output.main.text.ends_with("Fe 0\nDef2TZVP\n****\n\n"));
}

#[test]
fn typed_ecp_families_reuse_the_automatic_potential() {
    for (number, element) in [(26, "Fe"), (44, "Ru")] {
        let frame = Frame {
            numbers: vec![number, 6, 1],
            ..water()
        };
        let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
        for (basis, ecp) in [
            ("LANL2MB", "LANL2MB"),
            ("SDDAll", "SDDALL"),
            ("CEP-121G", "CEP-121G"),
        ] {
            config.metal_basis = basis.into();
            let text = write(&config, &geometry(&frame), "metal", GENERATOR)
                .unwrap()
                .main
                .text;
            assert!(text.ends_with(&format!(
                "{element} 0\n{basis}\n****\n\n{element} 0\n{ecp}\n\n"
            )));
        }
        config.program = Program::Orca;
        for (basis, ecp) in [
            ("LANL2TZ", "HayWadt"),
            ("LANL08", "HayWadt"),
            ("CRENBL", "CRENBL-ECP"),
        ] {
            config.metal_basis = basis.into();
            let text = write(&config, &geometry(&frame), "metal", GENERATOR)
                .unwrap()
                .main
                .text;
            assert!(text.contains(&format!(
                "NewGTO {element} \"{basis}\" end\n  NewECP {element} \"{ecp}\" end\n"
            )));
        }
    }
}

#[test]
fn explicit_def2_ecps_only_apply_past_krypton() {
    let frame = Frame {
        numbers: vec![26, 44, 1],
        ..water()
    };
    let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
    config.metal_basis = "def2-TZVP / def2-TZVP".into();
    let text = write(&config, &geometry(&frame), "mixed-metals", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(text.ends_with("Fe Ru 0\nDef2TZVP\n****\n\nRu 0\ndef2\n\n"));

    config.program = Program::Orca;
    config.metal_basis = "def2-TZVP / def2-ECP".into();
    let text = write(&config, &geometry(&frame), "mixed-metals", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(text.contains("%basis\n  NewGTO Fe \"def2-TZVP\" end\n  NewGTO Ru \"def2-TZVP\" end\n  NewECP Ru \"def2-ECP\" end\nend\n"));
    config.metal_basis = "LANL2TZ / def2-ECP".into();
    let error = write(&config, &geometry(&frame), "mixed-metals", GENERATOR).unwrap_err();
    assert_eq!(
        error.to_string(),
        "LANL2TZ needs an ECP for Fe. Enter LANL2TZ / ECP."
    );
}

#[test]
fn typed_ecp_aliases_use_each_programs_spelling() {
    let frame = tris_bipyridine_ruthenium();
    for (basis, alias, gaussian, orca) in [
        ("def2-TZVP", "def2-ECP", "def2", "def2-ECP"),
        ("def2-TZVP", "def2-SD", "def2", "def2-ECP"),
        ("def2-TZVP", "def2", "def2", "def2-ECP"),
        ("def2-TZVP", "QZV", "def2", "def2-ECP"),
        ("def2-TZVP", "def2-TZVP", "def2", "def2-ECP"),
        ("LANL2DZ", "LANL2DZ", "LANL2DZ", "HayWadt"),
        ("LANL2DZ", "lAnL2", "LANL2DZ", "HayWadt"),
        ("LANL2DZ", "HayWadt", "LANL2DZ", "HayWadt"),
    ] {
        let mut config = metal_settings(&frame, Program::Gaussian, Job::SinglePoint);
        config.metal_basis = format!("{basis} / {alias}");
        let output = write(&config, &geometry(&frame), "ruthenium", GENERATOR).unwrap();
        assert!(
            output.main.text.ends_with(&format!("Ru 0\n{gaussian}\n\n")),
            "{alias}"
        );
        config.program = Program::Orca;
        let output = write(&config, &geometry(&frame), "ruthenium", GENERATOR).unwrap();
        assert!(
            output
                .main
                .text
                .contains(&format!("NewECP Ru \"{orca}\" end\n")),
            "{alias}"
        );
    }
}

#[test]
fn common_heavy_atom_bases_check_element_coverage() {
    for (program, basis, number, symbol, supported) in [
        (Program::Gaussian, "6-31G(d)", 46, "Pd", false),
        (Program::Gaussian, "3-21G", 54, "Xe", true),
        (Program::Gaussian, "3-21G", 55, "Cs", false),
        (Program::Orca, "3-21G", 55, "Cs", true),
        (Program::Orca, "3-21G", 56, "Ba", false),
        (Program::Orca, "cc-pVTZ", 44, "Ru", false),
        (Program::Orca, "cc-pVTZ", 39, "Y", true),
        (Program::Orca, "cc-pVTZ", 47, "Ag", true),
        (Program::Orca, "aug-cc-pVTZ", 39, "Y", false),
        (Program::Orca, "aug-cc-pVTZ", 79, "Au", true),
    ] {
        let frame = Frame {
            numbers: vec![number, 6, 1],
            ..water()
        };
        let mut config = metal_settings(&frame, program, Job::SinglePoint);
        config.metal_basis = basis.into();
        let output = write(&config, &geometry(&frame), "metal", GENERATOR);
        if supported {
            assert!(output.is_ok(), "{program:?} {basis} {symbol}: {output:?}");
        } else {
            let error = output.unwrap_err().to_string();
            assert!(
                error.starts_with(&format!("{}: no {basis} for {symbol}.", program.label())),
                "{error}"
            );
        }
    }
}

#[test]
fn relativistic_heavy_atom_bases_warn_if_their_hamiltonian_is_missing() {
    let frame = tris_bipyridine_ruthenium();
    for (program, basis, hamiltonian, extra) in [
        (Program::Orca, "SARC-ZORA-TZVP", "ZORA", "zora"),
        (Program::Orca, "SARC-DKH-TZVP", "DKH", "DKH2"),
        (Program::Orca, "x2c-TZVPall / none", "X2C", "X2C"),
        (Program::Orca, "cc-pVTZ-DK", "DKH", "DKH2"),
        (
            Program::Gaussian,
            "cc-pVTZ-DK",
            "DKH",
            "Int=(DKH2,Grid=UltraFine)",
        ),
    ] {
        let mut config = metal_settings(&frame, program, Job::SinglePoint);
        config.metal_basis = basis.into();
        let name = basis.split_once(" / ").map_or(basis, |(name, _)| name);
        let message = format!("{name} needs a {hamiltonian} keyword.");
        let output = write(&config, &geometry(&frame), "ruthenium", GENERATOR).unwrap();
        assert!(output.warnings.contains(&message), "{:?}", output.warnings);
        config.extra = extra.into();
        let output = write(&config, &geometry(&frame), "ruthenium", GENERATOR).unwrap();
        assert!(!output.warnings.contains(&message));
    }

    let iron = Frame {
        numbers: vec![26, 6, 1],
        ..water()
    };
    let mut config = metal_settings(&iron, Program::Orca, Job::SinglePoint);
    config.metal_basis = "ZORA-def2-TZVP".into();
    config.extra = "TightSCF # ZORA".into();
    let output = write(&config, &geometry(&iron), "iron", GENERATOR).unwrap();
    assert!(
        output
            .warnings
            .contains(&"ZORA-def2-TZVP needs a ZORA keyword.".into())
    );
    config.basis = "def2-SVP ZORA".into();
    let output = write(&config, &geometry(&iron), "iron", GENERATOR).unwrap();
    assert!(
        !output
            .warnings
            .contains(&"ZORA-def2-TZVP needs a ZORA keyword.".into())
    );
}

#[test]
fn orca_recognizes_relativistic_all_electron_bases_and_coverage() {
    let frame = tris_bipyridine_ruthenium();
    let mut config = metal_settings(&frame, Program::Orca, Job::SinglePoint);
    for basis in [
        "SARC-ZORA-TZVP",
        "SARC-DKH-TZVP",
        "x2c-TZVPPall-s",
        "Sapporo-DKH3-TZP-2012",
        "ANO-RCC-TZP",
        "cc-pVTZ-DK",
    ] {
        for selection in [basis.to_owned(), format!("{basis} / none")] {
            config.metal_basis = selection;
            let text = write(&config, &geometry(&frame), "ruthenium", GENERATOR)
                .unwrap()
                .main
                .text;
            assert!(text.contains(&format!("NewGTO Ru \"{basis}\" end\n  DelECP Ru\nend\n")));
        }
    }

    config.metal_basis = "ZORA-def2-TZVP".into();
    let error = write(&config, &geometry(&frame), "ruthenium", GENERATOR).unwrap_err();
    assert_eq!(
        error.to_string(),
        "ORCA: no ZORA-def2-TZVP for Ru. Use SARC-ZORA-TZVP."
    );
    let iron = Frame {
        numbers: vec![26, 6, 1],
        ..water()
    };
    config.multiplicity = 2;
    let text = write(&config, &geometry(&iron), "iron", GENERATOR)
        .unwrap()
        .main
        .text;
    assert!(text.contains("NewGTO Fe \"ZORA-def2-TZVP\" end\nend\n"));
}
