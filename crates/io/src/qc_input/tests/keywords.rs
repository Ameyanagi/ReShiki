use super::*;

#[test]
fn orca_extra_keywords_keep_directives_off_the_simple_input_line() {
    let frame = water();
    let mut settings = settings(Program::Orca, Job::SinglePoint);
    settings.extra =
        "TightSCF\nDefGrid3 %scf\n  MaxIter 100\nend %output Print[P_OrbEn] 2 end".into();
    let output = write(&settings, &geometry(&frame), "water", "tests").unwrap();
    assert!(output.main.text.contains(" SP TightSCF DefGrid3\n"));
    assert!(
        output
            .main
            .text
            .contains("%scf\n  MaxIter 100\nend\n%output Print[P_OrbEn] 2 end\n\n* xyz")
    );

    settings.extra = "%basis\n  GTOName \"a %basis file\" # %scf\nend".into();
    let output = write(&settings, &geometry(&frame), "water", "tests").unwrap();
    assert!(output.main.text.contains(" SP TightSCF\n"));
    assert!(output.main.text.contains(&settings.extra));
}

#[test]
fn semiempirical_methods_omit_the_basis() {
    let frame = water();
    let geometry = geometry(&frame);
    let cases: &[(Program, &str, &[&str])] = &[
        (
            Program::Gaussian,
            "#p",
            &[
                "AM1", "PM3", "PM3MM", "PM6", "PM7", "PM7R6", "PM7MOPAC", "PDDG", "CNDO", "INDO",
                "mndo", "MINDO3", "ZIndo", "DFTB", "DFTBA", "AM1(Old)", "RAM1",
            ],
        ),
        (
            Program::Orca,
            "!",
            &[
                "am1",
                "PM3",
                "MNDO",
                "ZINDO/S",
                "ZINDO/1",
                "ZINDO/2",
                "NDDO/1",
                "NDDO/2",
                "ZNDDO/1",
                "ZNDDO/2",
                "XTB",
                "XTB0",
                "XTB1",
                "XTB2",
                "XTBFF",
                "GFN-FF",
                "GFN-xTB",
                "GFN0-xTB",
                "GFN1-xTB",
                "GFN2-xTB",
                "Native-xTB",
                "Native-xTB1",
                "Native-xTB2",
                "Native-GFN-xTB",
                "Native-GFN1-xTB",
                "Native-GFN2-xTB",
                "Native-spXTB",
                "Native-spXTB1",
                "Native-spXTB2",
                "Native-spGFN-xTB",
                "Native-spGFN1-xTB",
                "Native-spGFN2-xTB",
            ],
        ),
    ];
    for &(program, prefix, methods) in cases {
        for &method in methods {
            assert!(
                method_has_builtin_basis(program, method),
                "{program:?}: {method}"
            );
            let mut settings = settings(program, Job::SinglePoint);
            settings.method = method.into();
            let route = format!("{prefix} {method} SP");
            for basis in ["", "def2-SVP"] {
                settings.basis = basis.into();
                let output = write(&settings, &geometry, "water", GENERATOR).unwrap();
                assert!(
                    output.main.text.lines().any(|line| line == route),
                    "{route}"
                );
                if basis.is_empty() {
                    assert!(
                        output.warnings.is_empty(),
                        "{method}: {:?}",
                        output.warnings
                    );
                } else {
                    assert_eq!(
                        output.warnings,
                        [format!(
                            "{method} brings its own basis; the Basis field is ignored."
                        )]
                    );
                }
            }
        }
    }
    assert!(!method_has_builtin_basis(Program::Orca, "PM7"));
    assert!(!method_has_builtin_basis(Program::Gaussian, "XTB2"));
}

#[test]
fn gaussian_maps_basis_names_and_preserves_existing_spin_prefixes() {
    let frame = water();
    for (basis, expected) in [
        ("def2-SV(P)", "Def2SVPP"),
        ("def2-TZVPP", "Def2TZVPP"),
        ("cc-pVDZ", "cc-pVDZ"),
    ] {
        let mut settings = settings(Program::Gaussian, Job::SinglePoint);
        settings.basis = basis.into();
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert!(
            output
                .main
                .text
                .contains(&format!("B3LYP/{expected} EmpiricalDispersion=GD3BJ SP"))
        );
    }
    for method in ["UB3LYP", "uB3LYP", "ROHF"] {
        let mut settings = settings(Program::Gaussian, Job::SinglePoint);
        settings.method = method.into();
        settings.charge = 1;
        settings.multiplicity = 2;
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert!(
            output
                .main
                .text
                .contains(&format!("#p {method}/Def2SVP SP"))
        );
    }
}

#[test]
fn orca_uses_the_right_open_shell_reference_and_memory_per_core() {
    let frame = water();
    for (method, prefix, needs_auxiliary_basis) in [
        ("HF", "UHF", false),
        ("MP2", "UHF", false),
        ("RI-MP2", "UHF", true),
        ("DLPNO-CCSD(T)", "UHF", false),
        ("CCSD(T)", "UHF", false),
        ("B2PLYP", "UKS", false),
        ("PBE0", "UKS", false),
    ] {
        let mut settings = settings(Program::Orca, Job::SinglePoint);
        settings.method = method.into();
        settings.charge = 1;
        settings.multiplicity = 2;
        settings.cores = 7;
        settings.memory_gb = 2;
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        let text = &output.main.text;
        let auxiliary = if method == "DLPNO-CCSD(T)" {
            " def2-SVP/C TightPNO"
        } else {
            ""
        };
        assert!(text.contains(&format!(
            "! {prefix} {method} def2-SVP{auxiliary} SP TightSCF\n"
        )));
        assert!(text.contains("%pal nprocs 7 end\n%maxcore 219\n"));
        let warning = format!(
            "{method} needs an auxiliary basis: add e.g. def2-SVP/C or AutoAux under Extra keywords."
        );
        assert_eq!(output.warnings.contains(&warning), needs_auxiliary_basis);
        assert!(
            output
                .warnings
                .iter()
                .all(|warning| !warning.contains("no analytic gradients"))
        );
    }
    let mut settings = settings(Program::Orca, Job::SinglePoint);
    settings.cores = 1;
    settings.memory_gb = 1;
    let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
    assert!(!output.main.text.contains("%pal"));
    assert!(output.main.text.contains("%maxcore 768\n"));
}

#[test]
fn orca_gradient_and_frequency_jobs_use_method_specific_keywords_and_warnings() {
    let frame = water();
    let reactant = shifted_water(0.05);
    let product = shifted_water(-0.05);
    for (job, keyword, frequencies) in [
        (Job::Optimize, "TightOpt", false),
        (Job::OptFreq, "TightOpt", true),
        (Job::TransitionState, "OptTS TightOpt", true),
        (Job::Irc, "IRC", false),
        (Job::NebTs, "NEB-TS", true),
    ] {
        for (method, frequency, needs_numgrad, needs_auxiliary_basis) in [
            ("MP2", "NumFreq", false, false),
            ("ri-mp2", "NumFreq", false, true),
            ("rimp2", "NumFreq", false, true),
            ("SCS-MP2", "NumFreq", false, false),
            ("DLPNO-MP2", "NumFreq", false, true),
            ("B2PLYP", "NumFreq", false, false),
            ("CCSD(T)", "NumFreq", true, false),
            ("QCISD(T)", "NumFreq", true, false),
            ("RI-B3LYP", "Freq", false, true),
            ("HF", "Freq", false, false),
            ("B3LYP", "Freq", false, false),
        ] {
            let mut settings = settings(Program::Orca, job);
            settings.method = method.into();
            let geometry = Geometry {
                reactant: Some(&reactant),
                product: Some(&product),
                ..geometry(&frame)
            };
            let output = write(&settings, &geometry, "water", GENERATOR).unwrap();
            let route = if frequencies {
                format!("! {method} def2-SVP {keyword} {frequency} TightSCF\n")
            } else {
                format!("! {method} def2-SVP {keyword} TightSCF\n")
            };
            assert!(output.main.text.contains(&route), "{route}");
            assert_eq!(
                output.warnings.contains(&format!(
                    "ORCA has no analytic gradients for {method}; add NumGrad under Extra keywords."
                )),
                needs_numgrad,
                "{job:?}, {method}"
            );
            assert_eq!(
                output.warnings.contains(&format!(
                    "{method} needs an auxiliary basis: add e.g. def2-SVP/C or AutoAux under Extra keywords."
                )),
                needs_auxiliary_basis,
                "{job:?}, {method}"
            );
        }
    }
}

#[test]
fn orca_accepts_an_auxiliary_basis_or_autoaux_in_extra_keywords() {
    let frame = water();
    let mut settings = settings(Program::Orca, Job::SinglePoint);
    settings.method = "SCS-RI-MP2".into();
    for basis in ["def2-svp/c", "aUtOaUx"] {
        settings.extra = format!("TightSCF\r\n{basis}");
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert!(output.main.text.contains(&format!("SP TightSCF {basis}\n")));
        assert!(output.warnings.is_empty(), "{:?}", output.warnings);
    }
}

#[test]
fn orca_dlpno_uses_explicit_auxiliary_basis_once() {
    let frame = water();
    let mut settings = settings(Program::Orca, Job::SinglePoint);
    settings.method = "DLPNO-CCSD(T)".into();
    for auxiliary in ["def2-SVP/C", "AutoAux"] {
        settings.extra = auxiliary.into();
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert!(output.main.text.contains(&format!(
            "! DLPNO-CCSD(T) def2-SVP TightPNO SP TightSCF {auxiliary}\n"
        )));
        assert!(output.warnings.is_empty(), "{:?}", output.warnings);
    }
}

#[test]
fn typed_omega_methods_write_ascii_keywords() {
    let frame = water();
    for (program, method, keyword) in [
        (Program::Gaussian, "ωB97X", "#p wB97X/Def2SVP SP"),
        (Program::Orca, "ωB97X-D3", "wB97X-D3"),
        (Program::Orca, "ΩB97X-D3BJ", "wB97X-D3BJ"),
        (Program::Gamess, "ωB97X", "DFTTYP=WB97X"),
    ] {
        let mut settings = settings(program, Job::SinglePoint);
        settings.method = method.into();
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert!(output.main.text.contains(keyword));
        assert!(output.main.text.is_ascii());
    }
}

#[test]
fn orca_warns_when_maxcore_is_below_1000_mb() {
    let frame = water();
    let mut settings = settings(Program::Orca, Job::SinglePoint);
    settings.memory_gb = 121;
    settings.cores = 93;
    let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
    assert!(output.main.text.contains("%maxcore 999\n"));
    assert_eq!(
        output.warnings,
        ["ORCA gets only 999 MB per core; raise Memory or lower Cores."]
    );

    settings.memory_gb = 125;
    settings.cores = 96;
    let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
    assert!(output.main.text.contains("%maxcore 1000\n"));
    assert!(output.warnings.is_empty());
}

#[test]
fn gamess_basis_substitution_keeps_supported_names_and_aliases() {
    for basis in [
        "6-31G(d)",
        "6-31g(D)",
        "6-31G*",
        "6-31G",
        "6-31+G(d,p)",
        "6-311+G(d,p)",
        "cc-pVDZ",
        "cc-pVTZ",
        "aug-cc-pVTZ",
        "STO-3G",
        " sto-3g\t",
    ] {
        assert!(gamess::basis_keywords(basis.trim()).is_some());
        assert_eq!(nearest_gamess_basis(basis), None, "{basis}");
    }
}

#[test]
fn gamess_basis_substitutions_write_with_the_nearest_builtin() {
    let frame = water();
    for (basis, substitute, group) in [
        ("STO-2G", "STO-3G", "GBASIS=STO NGAUSS=3"),
        (" sto-6g ", "STO-3G", "GBASIS=STO NGAUSS=3"),
        ("3-21G", "6-31G", "GBASIS=N31 NGAUSS=6"),
        ("4-31G", "6-31G", "GBASIS=N31 NGAUSS=6"),
        ("6-21G", "6-31G", "GBASIS=N31 NGAUSS=6"),
        ("6-31+G", "6-31G", "GBASIS=N31 NGAUSS=6"),
        ("6-31++G", "6-31G", "GBASIS=N31 NGAUSS=6"),
        ("6-311++G", "6-31G", "GBASIS=N31 NGAUSS=6"),
        ("SV", "6-31G", "GBASIS=N31 NGAUSS=6"),
        ("def-SV", "6-31G", "GBASIS=N31 NGAUSS=6"),
        (" def2-sv ", "6-31G", "GBASIS=N31 NGAUSS=6"),
        ("def2-SVP", "6-31G(d)", "GBASIS=N31 NGAUSS=6 NDFUNC=1"),
        ("def2-SV(P)", "6-31G(d)", "GBASIS=N31 NGAUSS=6 NDFUNC=1"),
        ("def2-TZVP", "6-31G(d)", "GBASIS=N31 NGAUSS=6 NDFUNC=1"),
        ("3-21G*", "6-31G(d)", "GBASIS=N31 NGAUSS=6 NDFUNC=1"),
        ("custom", "6-31G(d)", "GBASIS=N31 NGAUSS=6 NDFUNC=1"),
        ("", "6-31G(d)", "GBASIS=N31 NGAUSS=6 NDFUNC=1"),
    ] {
        assert_eq!(nearest_gamess_basis(basis), Some(substitute), "{basis}");
        let mut settings = settings(Program::Gamess, Job::SinglePoint);
        settings.basis = nearest_gamess_basis(basis).unwrap().into();
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert!(
            output
                .main
                .text
                .contains(&format!(" $BASIS {group} $END\n"))
        );
    }
}

#[test]
fn gamess_preserves_additional_builtin_basis_names_and_aliases() {
    let frame = water();
    for (basis, keywords, spherical) in [
        ("6-31G(d,p)", "GBASIS=N31 NGAUSS=6 NDFUNC=1 NPFUNC=1", false),
        ("6-31G**", "GBASIS=N31 NGAUSS=6 NDFUNC=1 NPFUNC=1", false),
        (
            "6-31+G(d)",
            "GBASIS=N31 NGAUSS=6 NDFUNC=1 DIFFSP=.TRUE.",
            false,
        ),
        (
            "6-31+G*",
            "GBASIS=N31 NGAUSS=6 NDFUNC=1 DIFFSP=.TRUE.",
            false,
        ),
        (
            "6-311G(d,p)",
            "GBASIS=N311 NGAUSS=6 NDFUNC=1 NPFUNC=1",
            false,
        ),
        ("6-311G**", "GBASIS=N311 NGAUSS=6 NDFUNC=1 NPFUNC=1", false),
        ("6-311G", "GBASIS=N311 NGAUSS=6", false),
        ("aug-cc-pVDZ", "GBASIS=ACCD", true),
    ] {
        assert_eq!(nearest_gamess_basis(basis), None, "{basis}");
        let mut settings = settings(Program::Gamess, Job::SinglePoint);
        settings.basis = basis.into();
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert!(
            output
                .main
                .text
                .contains(&format!(" $BASIS {keywords} $END\n")),
            "{basis}"
        );
        assert_eq!(
            output.main.text.contains("UNITS=ANGS ISPHER=1 $END"),
            spherical,
            "{basis}"
        );
    }
}

#[test]
fn gamess_maps_builtin_bases_hf_mp2_and_per_process_memory() {
    let frame = water();
    for (basis, group) in [
        ("6-31g(D)", "GBASIS=N31 NGAUSS=6 NDFUNC=1"),
        ("6-31G*", "GBASIS=N31 NGAUSS=6 NDFUNC=1"),
        ("6-31G", "GBASIS=N31 NGAUSS=6"),
        ("sto-3g", "GBASIS=STO NGAUSS=3"),
    ] {
        let mut settings = settings(Program::Gamess, Job::SinglePoint);
        settings.basis = basis.into();
        settings.method = "HF".into();
        settings.memory_gb = 2;
        settings.cores = 7;
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        let text = &output.main.text;
        assert!(text.contains(&format!(" $BASIS {group} $END\n")));
        assert!(!text.contains("DFTTYP="));
        assert!(!text.contains("MPLEVL="));
        assert!(text.contains(" $SYSTEM MWORDS=35 $END\n"));
        structure::check(Program::Gamess, text, 3, 1);
    }
    let mut settings = settings(Program::Gamess, Job::SinglePoint);
    settings.method = "mp2".into();
    settings.memory_gb = 1;
    settings.cores = 1000;
    let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
    assert!(output.main.text.contains("MPLEVL=2"));
    assert!(!output.main.text.contains("DFTTYP="));
    assert!(output.main.text.contains(" $SYSTEM MWORDS=1 $END\n"));
}

#[test]
fn gamess_warns_about_memddi_for_parallel_mp2() {
    let frame = water();
    let mut settings = settings(Program::Gamess, Job::SinglePoint);
    settings.method = "mp2".into();
    settings.cores = 2;
    let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
    assert_eq!(
        output.warnings,
        [
            "GAMESS takes the number of cores when you start it (rungms), not from the file.",
            "Parallel GAMESS MP2 needs MEMDDI: add a line such as  $SYSTEM MEMDDI=100 $END under Extra keywords.",
        ]
    );
    settings.extra = "$SYSTEM memddi=100 $END".into();
    let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
    assert_eq!(output.warnings.len(), 1);
    assert!(output.main.text.contains(" $SYSTEM memddi=100 $END\n"));

    settings.cores = 1;
    settings.extra.clear();
    let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
    assert_eq!(output.warnings.len(), 1);
}

#[test]
fn gamess_warns_about_written_lines_over_80_columns() {
    let frame = water();
    let mut settings = settings(Program::Gamess, Job::SinglePoint);
    settings.title = "x".repeat(78);
    settings.extra = "x".repeat(79);
    let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
    assert_eq!(output.warnings.len(), 1);

    for (title_chars, extra_chars) in [(79, 79), (78, 80)] {
        settings.title = "x".repeat(title_chars);
        settings.extra = "x".repeat(extra_chars);
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert_eq!(
            output.warnings.last().unwrap(),
            "GAMESS reads 80 columns; shorten the title or Extra keywords."
        );
    }
}

#[test]
fn gaussian_and_orca_write_method_basis_and_extra_on_one_line() {
    let frame = water();
    for (program, route) in [
        (
            Program::Gaussian,
            "#p HF A B C/X Y Z W SP Grid Tight SCF Keep",
        ),
        (
            Program::Orca,
            "! HF A B C X Y Z W SP TightSCF Grid Tight SCF Keep",
        ),
    ] {
        let mut settings = settings(program, Job::SinglePoint);
        settings.method = " HF\r\nA\rB\nC ".into();
        settings.basis = " X\r\nY\rZ\nW ".into();
        settings.extra = " Grid\r\nTight\rSCF\nKeep ".into();
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert!(output.main.text.lines().any(|line| line == route));
    }
}

#[test]
fn gamess_writes_dft_method_on_one_line() {
    let frame = water();
    let mut settings = settings(Program::Gamess, Job::SinglePoint);
    settings.method = " b3lyp\r\nA\rB\nC ".into();
    let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
    assert!(
        output
            .main
            .text
            .lines()
            .any(|line| line == " $CONTRL SCFTYP=RHF RUNTYP=ENERGY DFTTYP=B3LYP A B C")
    );
}

#[test]
fn gamess_indents_every_nonempty_extra_line() {
    let frame = water();
    let mut settings = settings(Program::Gamess, Job::SinglePoint);
    settings.extra =
        "  $SCF DIRSCF=.T. $END  \r\n\t\n $SYSTEM MEMDDI=100 $END\r  $GUESS GUESS=HUCKEL $END "
            .into();
    let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
    assert!(output.main.text.contains(
        "\n $SCF DIRSCF=.T. $END\n $SYSTEM MEMDDI=100 $END\n $GUESS GUESS=HUCKEL $END\n $DATA\n"
    ));
}

#[test]
fn transition_state_headers_use_provenance_and_the_most_negative_frequency() {
    let frame = water();
    let mut result = result(&frame);
    result.provenance.method = Some("GFN2-xTB\r\nA\rB\nC".into());
    result.vibrations.as_mut().unwrap().frequencies_cm1 = vec![-600.7, -412.3, 3700.0];
    for program in [Program::Gaussian, Program::Orca, Program::Gamess] {
        let settings = settings(program, Job::TransitionState);
        let with_result = Geometry {
            result: Some(&result),
            ..geometry(&frame)
        };
        let output = write(&settings, &with_result, "water", GENERATOR).unwrap();
        let prefix = if program == Program::Orca { '#' } else { '!' };
        assert_eq!(
            output.main.text.lines().next().unwrap(),
            format!(
                "{prefix} TS guess from GFN2-xTB A B C ({GENERATOR}), imaginary frequency -601 cm-1"
            )
        );
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert_eq!(
            output.main.text.lines().next().unwrap(),
            format!("{prefix} TS guess from the 3D model ({GENERATOR})")
        );
    }
    result.provenance.method = None;
    result.vibrations.as_mut().unwrap().frequencies_cm1 = vec![100.0, 1600.0, 3700.0];
    let with_result = Geometry {
        result: Some(&result),
        ..geometry(&frame)
    };
    let output = write(
        &settings(Program::Gaussian, Job::TransitionState),
        &with_result,
        "water",
        GENERATOR,
    )
    .unwrap();
    assert_eq!(
        output.main.text.lines().next().unwrap(),
        format!("! TS guess from the 3D model ({GENERATOR})")
    );
    for program in Program::ALL {
        let output = write(
            &settings(program, Job::SinglePoint),
            &with_result,
            "water",
            GENERATOR,
        )
        .unwrap();
        assert!(!output.main.text.contains(GENERATOR));
    }
}

#[test]
fn orca_moves_keywords_after_blocks_and_skips_simple_line_comments() {
    let frame = water();
    let mut settings = settings(Program::Orca, Job::SinglePoint);
    for (extra, route, block) in [
        (
            "%scf MaxIter 100 end TightSCF",
            " SP TightSCF",
            "%scf MaxIter 100 end",
        ),
        (
            "TightSCF # a comment\nDefGrid3 %scf MaxIter 100 end",
            " SP TightSCF DefGrid3",
            "%scf MaxIter 100 end",
        ),
        (
            "%basis\n  NewGTO H \"def2-SVP\" end\nend TightSCF",
            " SP TightSCF",
            "%basis\n  NewGTO H \"def2-SVP\" end\nend",
        ),
    ] {
        settings.extra = extra.into();
        let text = write(&settings, &geometry(&frame), "water", "tests")
            .unwrap()
            .main
            .text;
        assert!(text.contains(&format!("{route}\n")), "{text}");
        assert!(text.contains(&format!("{block}\n\n* xyz")), "{text}");
    }
}

#[test]
fn wb97x_d_keeps_its_identity_in_gaussian_and_gamess() {
    let frame = water();
    assert_eq!(
        switch_method(Program::Gaussian, Program::Gamess, "ωB97X-D").unwrap(),
        "ωB97X-D"
    );
    assert!(switch_method(Program::Gaussian, Program::Orca, "ωB97X-D").is_err());
    for alias in ["ωB97X-D", "wB97XD"] {
        let mut config = settings(Program::Gamess, Job::SinglePoint);
        config.method = alias.into();
        config.basis = "cc-pVDZ".into();
        let text = write(&config, &geometry(&frame), "water", GENERATOR)
            .unwrap()
            .main
            .text;
        assert!(text.contains("DFTTYP=wB97X-D"));
        assert!(!text.contains("IDCVER"));
    }
}

#[test]
fn warns_about_recognized_foreign_extra_syntax() {
    let frame = water();
    for (program, extra, foreign) in [
        (Program::Orca, "Integral=UltraFine", "Integral=UltraFine"),
        (Program::Gaussian, "def2/J RIJCOSX", "RIJCOSX"),
        (Program::Gamess, "%scf MaxIter 100 end", "%scf"),
    ] {
        let mut config = settings(program, Job::SinglePoint);
        config.extra = extra.into();
        let result = write(&config, &geometry(&frame), "water", GENERATOR).unwrap();
        assert!(
            result.warnings.iter().any(|note| note.contains(foreign)),
            "{:?}",
            result.warnings
        );
        assert!(result.main.text.contains(extra));
    }

    assert!(extra_syntax_warning(Program::Gamess, "$PCM SMD=.TRUE. $END").is_none());
    assert!(extra_syntax_warning(Program::Orca, "%moinp \"$state.gbw\" # Opt=Tight").is_none());
}

#[test]
fn orca_moves_keywords_after_global_directives_and_compact_pal() {
    let frame = water();
    let mut settings = settings(Program::Orca, Job::SinglePoint);
    for (directive, emitted) in [
        ("%base \"water run\"", "%base \"water run\""),
        ("%cclib \"coefficients.dat\"", "%cclib \"coefficients.dat\""),
        ("%id \"end\"", "%id \"end\""),
        ("%ljcoefficients \"lj.dat\"", "%ljcoefficients \"lj.dat\""),
        ("%maxcore 1000", "%maxcore 1000"),
        ("%maxcore\n 1000", "%maxcore\n 1000"),
        ("%moinp \"old molecule.gbw\"", "%moinp \"old molecule.gbw\""),
        (
            "%pointcharges \"charges.pc\"",
            "%pointcharges \"charges.pc\"",
        ),
        (
            "% pointcharges \"charges.pc\"",
            "% pointcharges \"charges.pc\"",
        ),
        ("%PAL NPROCS 1 # resource", "%PAL NPROCS 1 end"),
        ("%pal nprocs 1\nend", "%pal nprocs 1\nend"),
    ] {
        settings.extra = format!("{directive}\r\nTightSCF DefGrid3");
        let text = write(&settings, &geometry(&frame), "water", "tests")
            .unwrap()
            .main
            .text;
        assert!(text.contains(" SP TightSCF DefGrid3\n"), "{text}");
        assert!(text.contains(&format!("{emitted}\n\n* xyz")), "{text}");
    }
}

#[test]
fn gaussian_transition_tasks_merge_extra_opt_options() {
    let frame = water();
    let path = Geometry {
        reactant: Some(&frame),
        product: Some(&frame),
        ..geometry(&frame)
    };
    for (job, extra, expected) in [
        (
            Job::TransitionState,
            "Opt=VeryTight IOp(1/2=3)",
            "Opt=(TS,CalcFC,VeryTight)",
        ),
        (
            Job::TransitionState,
            "Opt=(CalcFC,MaxCycles=12)",
            "Opt=(TS,CalcFC,Tight,MaxCycles=12)",
        ),
        (
            Job::Qst2,
            "InT=UltraFine/opt(VeryTight, MaxStep=8)",
            "Opt=(QST2,VeryTight,MaxStep=8)",
        ),
        (
            Job::Qst3,
            "opt = (VTight, MaxStep=8) SCF=XQC",
            "Opt=(QST3,VTight,MaxStep=8)",
        ),
    ] {
        let mut config = settings(Program::Gaussian, job);
        config.extra = extra.into();
        let output = write(&config, &path, "water", GENERATOR).unwrap();
        let route = output
            .main
            .text
            .lines()
            .find(|line| line.starts_with("#p "))
            .unwrap();
        assert!(route.contains(expected), "{route}");
        assert_eq!(
            route.to_ascii_lowercase().matches(" opt=").count(),
            1,
            "{route}"
        );
        for keyword in ["IOp(1/2=3)", "InT=UltraFine", "SCF=XQC"] {
            if extra.contains(keyword) {
                assert!(route.contains(keyword), "{route}");
            }
        }
    }
    let mut config = settings(Program::Gaussian, Job::Qst2);
    config.extra = "Opt=TS".into();
    let error = write(&config, &path, "water", GENERATOR).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("conflicts with the selected transition-state task")
    );
}
