use super::*;
use reshiki_qcdata::{
    ANGSTROM_PER_BOHR, Provenance, Settings as ResultSettings, Source, Status, Task, Vibrations,
};
use std::{collections::BTreeMap, path::PathBuf};

mod hessian;
mod keywords;
mod metal_basis;
mod roundtrip;
mod structure;
mod validation;

const GENERATOR: &str = "ReShiki 0.17.1";

#[test]
fn parse_xyz_keeps_only_the_first_frame_and_respects_extended_columns() {
    let frame = parse_xyz(
        "2\nProperties=charge:R:1:pos:R:3:species:S:1\n0.2 1 -2 3 O\n-0.2 4 5 -6 H\n\ninvalid next frame",
    )
    .unwrap();
    assert_eq!(frame.numbers, [8, 1]);
    assert_eq!(
        frame.positions_angstrom,
        [[1.0, -2.0, 3.0], [4.0, 5.0, -6.0]]
    );
    assert_eq!((frame.charge, frame.multiplicity), (0, 1));
    assert!(frame.isotopes.is_empty());
    assert_eq!(parse_xyz("1\nname\nH 0 0 0\n").unwrap().numbers, [1]);
}

#[test]
fn parse_xyz_preserves_written_d2o_isotopes() {
    let mut frame = water();
    frame.isotopes = vec![0, 2, 2];
    let output = write(
        &settings(Program::Xyz, Job::SinglePoint),
        &geometry(&frame),
        "D2O",
        GENERATOR,
    )
    .unwrap();
    let restored = parse_xyz(&output.main.text).unwrap();
    assert_eq!(restored.numbers, frame.numbers);
    assert_eq!(restored.isotopes, [0, 2, 2]);
}

#[test]
fn parse_xyz_rejects_invalid_first_frames() {
    for (input, message) in [
        (
            "water",
            "The XYZ input needs an atom count on the first line.",
        ),
        ("1\n", "The XYZ input needs a comment line."),
        ("10001\n", "The XYZ input exceeds 10000 atoms."),
        (
            "1\nProperties=species:S:1\nH",
            "XYZ Properties needs species:S:1 and pos:R:3 columns.",
        ),
        (
            "1\n\nH NaN 0 0\n",
            "Invalid XYZ atom 1: expected an element and finite x y z coordinates.",
        ),
    ] {
        assert_eq!(parse_xyz(input).unwrap_err(), message);
    }
}

fn water() -> Frame {
    Frame {
        numbers: vec![8, 1, 1],
        positions_angstrom: vec![
            [0.0, 0.0, 0.0],
            [0.9572, 0.0, 0.0],
            [-0.2399872, 0.9266272, 0.0],
        ],
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    }
}

fn shifted_water(dx: f64) -> Frame {
    let mut frame = water();
    for position in &mut frame.positions_angstrom[1..] {
        position[0] += dx;
    }
    frame
}

fn geometry(frame: &Frame) -> Geometry<'_> {
    Geometry {
        frame,
        reactant: None,
        product: None,
        result: None,
    }
}

fn settings(program: Program, job: Job) -> Settings {
    let template = if job == Job::ExcitedStates {
        excited_states_template()
    } else {
        builtin_templates()[0].clone()
    };
    let mut settings = Settings::from_template(&template, program, 0, 1, "water".into());
    settings.job = job;
    // The first template's def2-SVP is unavailable in GAMESS built-in bases.
    if program == Program::Gamess {
        settings.basis = "6-31G(d)".into();
    }
    settings
}

fn hessian(frame: &Frame) -> Vec<f64> {
    let dimension = frame.numbers.len() * 3;
    (0..dimension)
        .flat_map(|row| (0..dimension).map(move |column| 0.1 / (1 + row.abs_diff(column)) as f64))
        .collect()
}

fn result(frame: &Frame) -> CalcResult {
    CalcResult {
        frame: frame.hash(),
        input_frame: None,
        task: Task::Hessian,
        endpoints: None,
        settings: ResultSettings::Imported { keywords: vec![] },
        provenance: Provenance {
            program: "xTB".into(),
            program_version: None,
            method: Some("GFN2-xTB".into()),
            basis: None,
            source: Source::Calculated {
                engine_revision: "test".into(),
            },
        },
        status: Status::Converged,
        energy_hartree: None,
        energy_terms: BTreeMap::new(),
        gradient_hartree_per_bohr: vec![],
        hessian_hartree_per_bohr2: hessian(frame),
        charges: vec![],
        dipole_e_bohr: None,
        bond_orders: vec![],
        orbitals: None,
        excited_states: Vec::new(),
        vibrations: Some(Vibrations {
            frequencies_cm1: vec![-412.3, 1600.0, 3700.0],
            ir_intensities_km_mol: vec![],
            modes: vec![],
            reduced_masses_amu: vec![],
            masses_amu: vec![],
        }),
        thermo: None,
        trajectory: None,
        keep_full: false,
        omitted_bytes: None,
        run: None,
    }
}

fn key(program: Program) -> &'static str {
    match program {
        Program::Gaussian => "gaussian",
        Program::Orca => "orca",
        Program::Gamess => "gamess",
        Program::Xyz => "xyz",
    }
}

fn job_key(job: Job) -> String {
    serde_json::from_value(serde_json::to_value(job).unwrap()).unwrap()
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/qc_input")
        .join(name)
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(fixture_path(name)).unwrap()
}

fn golden(program: Program, scenario: &str, stem: &str, output: &Output) {
    if program == Program::Orca {
        for name in output.main.text.lines().filter_map(|line| {
            let key = line.split_whitespace().next()?;
            [
                "InHessName",
                "Hess_Filename",
                "NEB_End_XYZFile",
                "NEB_TS_XYZFile",
            ]
            .contains(&key)
            .then(|| line.split('"').nth(1))
            .flatten()
        }) {
            assert!(
                output.companions.iter().any(|file| file.name == name),
                "Missing ORCA companion file {name}"
            );
        }
    }
    for file in std::iter::once(&output.main).chain(&output.companions) {
        let suffix = file.name.strip_prefix(stem).unwrap();
        let path = fixture_path(&format!("{scenario}{suffix}"));
        if std::env::var("RESHIKI_BLESS").as_deref() == Ok("1") {
            std::fs::write(&path, &file.text).unwrap();
        }
        let expected = std::fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("{}: {error}; run with RESHIKI_BLESS=1", path.display())
        });
        assert_eq!(file.text, expected, "{}", path.display());
        assert!(file.text.ends_with('\n'), "{}", file.name);
        assert!(!file.text.ends_with("\n\n\n"), "{}", file.name);
    }
}

#[test]
fn current_starters_use_validated_geometry_and_label_the_external_field() {
    let frame = water();
    for preset in CurrentPreset::ALL {
        assert!(preset.filename().ends_with(preset.extension()));
        let deck = preset.deck(&frame, "Z").unwrap();
        if preset == CurrentPreset::Gimic {
            assert!(deck.contains("magnet_axis=z"));
            continue;
        }
        assert!(deck.contains("along +Z"));
        assert_eq!(deck.replace("+Z", "+Y"), preset.deck(&frame, "Y").unwrap());
        assert!(preset.deck(&frame, "+X").is_err());
        let program = if preset == CurrentPreset::OrcaGimic {
            Program::Orca
        } else {
            Program::Gaussian
        };
        structure::check(program, &deck, 3, 1);
        match preset {
            CurrentPreset::Gimic => unreachable!(),
            CurrentPreset::GaussianGiao => {
                assert!(deck.contains("NMR=GIAO"));
                assert!(deck.contains("NoSymm"));
                assert!(!deck.contains("10/93"));
            }
            CurrentPreset::GaussianCsgt => {
                assert!(deck.contains("NMR=CSGT IOp(10/93=1) NoSymm"));
                assert!(!deck.contains("GIAO"));
            }
            CurrentPreset::OrcaGimic => {
                assert!(deck.starts_with("# "));
                assert!(deck.contains("NMR KeepDens"));
                assert!(deck.contains("Ori = GIAO"));
                assert_eq!(deck.lines().filter(|line| line.starts_with('!')).count(), 1);
            }
        }
    }
}

#[test]
fn gimic_input_uses_the_lab_axis_and_bounds_in_bohr() {
    let mut frame = water();
    let preset = CurrentPreset::Gimic;
    assert_eq!(preset.filename(), "gimic.inp");
    let input = preset.deck(&frame, "X").unwrap();
    assert!(input.contains("calc=cdens") && input.contains("acid=on"));
    assert!(input.contains("openshell=false"));
    assert!(input.contains("magnet_axis=x"));
    assert!(input.contains("origin=[-5.0, -4.0, -4.0]"));
    assert!(input.contains("length=[11.0, 10.0, 8.0]"));
    frame.charge = 1;
    frame.multiplicity = 2;
    let radical = preset.deck(&frame, "Y").unwrap();
    assert!(radical.contains("openshell=true"));
    assert!(radical.contains("magnet_axis=y"));
    frame.positions_angstrom.clear();
    assert!(preset.deck(&frame, "X").is_err());
}

#[test]
fn current_response_accepts_rings_without_carbon_or_hydrogen() {
    let mut frame = water();
    frame.numbers = vec![8, 8, 8];
    let deck = CurrentPreset::OrcaGimic.deck(&frame, "X").unwrap();
    assert!(!deck.contains("Nuclei = all"));
    assert!(deck.contains("NMR KeepDens"));
    for program in [Program::Gaussian, Program::Orca] {
        let mut request = settings(program, Job::RingCurrent);
        request.method = "MP2".into();
        assert!(write(&request, &geometry(&frame), "ring", GENERATOR).is_err());
    }
    assert!(!Program::Gamess.jobs().contains(&Job::RingCurrent));
}

#[test]
fn water_goldens_cover_every_program_and_available_job() {
    let frame = water();
    let reactant = shifted_water(0.05);
    let product = shifted_water(-0.05);
    let result = result(&frame);
    result.validate(&frame).unwrap();
    for program in Program::ALL {
        let jobs = if program == Program::Xyz {
            &[Job::SinglePoint][..]
        } else {
            program.jobs()
        };
        for &job in jobs {
            let settings = settings(program, job);
            let geometry = Geometry {
                frame: &frame,
                reactant: Some(&reactant),
                product: Some(&product),
                result: job.is_transition_state().then_some(&result),
            };
            let output = write(&settings, &geometry, "water", GENERATOR).unwrap();
            golden(
                program,
                &format!("water_{}_{}", key(program), job_key(job)),
                "water",
                &output,
            );
            let sections = match job {
                Job::Qst2 => 2,
                Job::Qst3 => 3,
                _ => 1,
            };
            let first = output
                .main
                .text
                .split_once("--Link1--")
                .map_or(output.main.text.as_str(), |(first, _)| first);
            structure::check(program, first, 3, sections);
        }
    }
}

#[test]
#[should_panic(expected = "Missing ORCA companion file water_xtb.hess")]
fn orca_golden_rejects_missing_companions() {
    let frame = water();
    let result = result(&frame);
    let geometry = Geometry {
        result: Some(&result),
        ..geometry(&frame)
    };
    let mut output = write(
        &settings(Program::Orca, Job::TransitionState),
        &geometry,
        "water",
        GENERATOR,
    )
    .unwrap();
    output.companions.clear();
    golden(
        Program::Orca,
        "water_orca_transition-state",
        "water",
        &output,
    );
}

#[test]
fn orca_without_a_hessian_goldens() {
    let frame = water();
    for job in [Job::TransitionState, Job::Irc] {
        let output = write(
            &settings(Program::Orca, job),
            &geometry(&frame),
            "water",
            GENERATOR,
        )
        .unwrap();
        assert!(output.companions.is_empty());
        golden(
            Program::Orca,
            &format!("water_orca_{}_no_hessian", job_key(job)),
            "water",
            &output,
        );
        structure::check(Program::Orca, &output.main.text, 3, 1);
    }
}

#[test]
fn composite_and_open_shell_goldens() {
    let frame = water();
    let settings =
        Settings::from_template(&builtin_templates()[1], Program::Orca, 0, 1, "water".into());
    let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
    golden(Program::Orca, "water_orca_r2scan-3c", "water", &output);
    structure::check(Program::Orca, &output.main.text, 3, 1);

    let mut radical = frame;
    radical.numbers.pop();
    radical.positions_angstrom.pop();
    radical.multiplicity = 2;
    for program in [Program::Gaussian, Program::Orca, Program::Gamess] {
        let mut settings = self::settings(program, Job::SinglePoint);
        settings.multiplicity = 2;
        settings.title = "OH radical".into();
        let output = write(&settings, &geometry(&radical), "oh", GENERATOR).unwrap();
        golden(program, &format!("oh_{}", key(program)), "oh", &output);
        structure::check(program, &output.main.text, 2, 1);
        let keyword = match program {
            Program::Gaussian => "UB3LYP",
            Program::Orca => "UKS B3LYP",
            Program::Gamess => "SCFTYP=UHF",
            Program::Xyz => unreachable!(),
        };
        assert!(output.main.text.contains(keyword));
    }
}

#[test]
fn excited_states_writers_have_program_specific_defaults() {
    let frame = water();
    for (program, expected) in [
        (
            Program::Gaussian,
            "%nprocshared=8\n%mem=16GB\n%chk=water.chk\n#p CAM-B3LYP/Def2TZVP TD=(NStates=10) SCF=Tight",
        ),
        (
            Program::Orca,
            "# water\n! CAM-B3LYP def2-TZVP TightSCF\n%pal nprocs 8 end\n%maxcore 1536\n%output\n  Print[P_OrbEn] 2\nend\n%tddft\n  NRoots 10\n  TDA false\nend",
        ),
    ] {
        let settings =
            Settings::from_template(&excited_states_template(), program, 0, 1, "water".into());
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert!(
            output.main.text.starts_with(expected),
            "{}",
            output.main.text
        );
    }
}

#[test]
fn excited_states_writers_combined_with_solvation_and_metal_basis() {
    let mut frame = water();
    frame.numbers[0] = 46;
    let template = excited_states_template();
    for (program, route, basis) in [
        (
            Program::Gaussian,
            "#p CAM-B3LYP/GenECP TDA=(50-50,NStates=3) SCF=Tight SCRF=(SMD,Solvent=Water)",
            "Pd 0\nDef2SVP\n****",
        ),
        (
            Program::Orca,
            "! CAM-B3LYP def2-TZVP TightSCF",
            "NewGTO Pd \"def2-SVP\" end",
        ),
    ] {
        let mut settings = Settings::from_template(&template, program, 0, 1, "palladium".into());
        settings.excited_states = ExcitedStateSettings {
            n_states: 3,
            tda: true,
            triplets: true,
            nto_states: if program == Program::Orca {
                vec![1, 3]
            } else {
                Vec::new()
            },
        };
        settings.metal_basis = "def2-SVP".into();
        settings.solvation = Solvation::Smd(Solvent::Water);
        let output = write(&settings, &geometry(&frame), "pd", GENERATOR).unwrap();
        assert!(
            output.main.text.lines().any(|line| line == route),
            "{}",
            output.main.text
        );
        assert!(output.main.text.contains(basis), "{}", output.main.text);
        if program == Program::Orca {
            assert!(
                output
                    .main
                    .text
                    .contains("%cpcm\n  smd true\n  SMDsolvent \"Water\"\nend")
            );
            assert!(output.main.text.contains("%tddft\n  NRoots 3\n  TDA true\n  Triplets true\n  DoNTO true\n  NTOStates 1,3\nend"));
        }
    }
}

#[test]
fn excited_states_writer_rejects_invalid_root_options() {
    let frame = water();
    let mut settings = Settings::from_template(
        &excited_states_template(),
        Program::Orca,
        0,
        1,
        "water".into(),
    );
    settings.excited_states.n_states = 0;
    assert!(write(&settings, &geometry(&frame), "water", GENERATOR).is_err());
    settings.excited_states = ExcitedStateSettings::default();
    settings.excited_states.nto_states = vec![11];
    assert!(write(&settings, &geometry(&frame), "water", GENERATOR).is_err());
    settings.program = Program::Gaussian;
    settings.excited_states.nto_states = vec![1];
    assert!(write(&settings, &geometry(&frame), "water", GENERATOR).is_err());
}

#[test]
fn two_level_decks_repeat_solvation_and_pass_the_optimized_geometry() {
    let frame = water();
    for program in [Program::Gaussian, Program::Orca] {
        let template = recommended_templates(program)
            .into_iter()
            .find(|template| template.job == Job::TwoLevel)
            .unwrap();
        let mut settings = Settings::from_template(&template, program, 0, 1, "water".into());
        settings.solvation = Solvation::Smd(Solvent::Water);
        let output = write(&settings, &geometry(&frame), "water", GENERATOR).unwrap();
        assert!(output.companions.is_empty());
        assert!(
            output
                .warnings
                .iter()
                .any(|note| note.contains("G = E(high) + (G − E)(low)"))
        );
        let input = &output.main.text;
        match program {
            Program::Gaussian => {
                let (low, high) = input.split_once("--Link1--\n").unwrap();
                assert!(low.contains("Opt=Tight Freq SCF=Tight SCRF=(SMD,Solvent=Water)"));
                assert!(high.starts_with("%oldchk=water.chk\n"));
                assert!(high.contains("%chk=water_refine.chk\n"));
                assert!(high.ends_with("SCRF=(SMD,Solvent=Water) Geom=AllCheck\n\n"));
            }
            Program::Orca => {
                assert_eq!(input.matches("* xyz").count(), 1);
                assert_eq!(input.matches("SMDsolvent \"Water\"").count(), 2);
                assert!(input.contains("NewStep\n    ! r2SCAN-3c TightOpt NumFreq TightSCF"));
                assert!(
                    input.contains("NewStep\n    ! wB97M-V def2-TZVPP SP TightSCF def2/J RIJCOSX")
                );
            }
            _ => unreachable!(),
        }
    }
}
