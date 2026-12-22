use crate::qcread::{Error, Format, detect, read};
use reshiki_qcdata::ANGSTROM_PER_BOHR;

const INPUT: &str = "
$comment
  Hydroxide
$end
$MOLECULE  ! signed state
 -1  1
 8  0.0   0.0  0.0  ! oxygen
 H  0.0   0.0  1.8D+00
$END
$rem
 input_bohr = TRUE
$end
";

const FIRST: &str = "
            Standard Nuclear Orientation (Angstroms)
        I     Atom           X                Y                Z
    ---------------------------------------------------------------
        1      O       0.0       0.0      -0.050
        2      H       0.0       0.0       0.955
    ---------------------------------------------------------------
";

const LAST: &str = "
            Standard Nuclear Orientation (Bohr)
        I     Atom           X                Y                Z
    ---------------------------------------------------------------
        1      O       0.0       0.0      -0.100
        2      H       0.0       0.0       1.800
    ---------------------------------------------------------------
";

#[test]
fn content_detection_prioritizes_output_over_an_echo() {
    assert_eq!(detect("input.in", INPUT), Some(Format::QchemInput));
    assert_eq!(detect("output.out", FIRST), Some(Format::QchemOutput));
    assert_eq!(
        detect("job.in", &format!("{INPUT}{FIRST}")),
        Some(Format::QchemOutput)
    );
    for plain in [
        "a reference to $molecule",
        "$molecule_notes",
        "# $molecule",
        "$comment\n$molecule\n$end",
    ] {
        assert_eq!(detect("unknown.in", plain), None, "{plain}");
    }
    let echo = format!("Welcome to Q-Chem\n{INPUT}");
    let err = read("input.out", echo.as_bytes()).unwrap_err();
    assert!(err.to_string().contains("Standard Nuclear Orientation"));
}

#[test]
fn signed_state_comment_and_cartesian_units_follow_the_molecule_job() {
    let file = read("input.in", INPUT.as_bytes()).unwrap();
    let step = &file.jobs[0].steps[0];
    assert_eq!(step.label.as_deref(), Some("Hydroxide"));
    assert_eq!(step.frame.numbers, [8, 1]);
    assert_eq!((step.frame.charge, step.frame.multiplicity), (-1, 1));
    assert_eq!(step.frame.positions_angstrom[1][2], 1.8 * ANGSTROM_PER_BOHR);
    assert!(step.cell.is_none() && file.jobs[0].result.is_none());
    let angstrom = INPUT.replace("input_bohr = TRUE", "! input_bohr TRUE");
    let file = read("input.out", angstrom.as_bytes()).unwrap();
    assert_eq!(file.jobs[0].steps[0].frame.positions_angstrom[1][2], 1.8);
}

#[test]
fn named_internal_coordinates_use_the_shared_z_matrix_conversion() {
    let text = b"$molecule\n0 1\nO\nH 1 r\nH 1 r 2 angle\n\nr = 0.96\nangle = 104.5\n$end";
    let file = read("water.in", text).unwrap();
    let positions = &file.jobs[0].steps[0].frame.positions_angstrom;
    assert_eq!(positions[1], [0., 0., 0.96]);
    assert!((positions[2][2] - 0.96 * 104.5_f64.to_radians().cos()).abs() < 1e-9);
}

#[test]
fn most_recent_complete_table_wins_and_uses_its_own_units() {
    let incomplete = FIRST.split_once("0.955").unwrap().0;
    let output = format!("{INPUT}{FIRST}{LAST}{incomplete}");
    let file = read("result.out", output.as_bytes()).unwrap();
    let job = &file.jobs[file.default_job().unwrap()];
    assert_eq!(job.steps.len(), 2);
    assert_eq!(job.steps[0].frame.positions_angstrom[1][2], 0.955);
    let last = &job.steps.last().unwrap().frame;
    assert_eq!(last.positions_angstrom[1][2], 1.8 * ANGSTROM_PER_BOHR);
    assert_eq!((last.charge, last.multiplicity), (-1, 1));
    assert!(
        job.result.is_none()
            && job
                .steps
                .iter()
                .all(|s| s.cell.is_none() && s.energy_hartree.is_none())
    );
    assert!(file.warnings.iter().any(|s| s.contains("incomplete")));
    assert!(file.warnings.iter().any(|s| s.contains("last of 2")));
}

#[test]
fn missing_state_warns_and_new_jobs_do_not_inherit_a_charge() {
    let file = read("result.out", FIRST.as_bytes()).unwrap();
    assert_eq!(file.jobs[0].steps[0].frame.multiplicity, 2);
    assert!(file.warnings[0].contains("neutral"));
    let second = INPUT.replace("-1  1", "0  2");
    let file = read(
        "result.out",
        format!("{INPUT}{FIRST}{second}{LAST}").as_bytes(),
    )
    .unwrap();
    assert_eq!(file.default_job(), Some(1));
    assert_eq!(file.jobs[0].steps[0].frame.charge, -1);
    assert_eq!(file.jobs[1].steps[0].frame.charge, 0);
    assert_eq!(file.warnings, ["Read the last of 2 complete geometries"]);
    let explicit = format!("Molecular Charge = -1\nSpin Multiplicity = 1\n{FIRST}");
    let file = read("job.out", explicit.as_bytes()).unwrap();
    assert_eq!(file.jobs[0].steps[0].frame.charge, -1);
    assert_eq!(file.jobs[0].steps[0].frame.multiplicity, 1);
    assert!(file.warnings.is_empty());
}

#[test]
fn chained_read_keeps_state_but_uses_the_next_jobs_own_orientation() {
    let output = format!(
        "$molecule\n-1, 3\nO 0 0 0\nH 0 0 1\n$end\n{FIRST}\
         Total Charge = -0.9999998\n@@@\n$molecule\nREAD\n$end\n{LAST}"
    );
    let file = read("job.out", output.as_bytes()).unwrap();
    assert_eq!(file.jobs.len(), 2);
    for (i, job) in file.jobs.iter().enumerate() {
        assert_eq!(job.index, i as u32);
        assert_eq!(job.geometries().len(), 1);
        let frame = &job.geometries()[0].frame;
        assert_eq!(frame.numbers, [8, 1]);
        assert_eq!((frame.charge, frame.multiplicity), (-1, 3));
    }
    assert_eq!(
        file.jobs[1].steps[0].frame.positions_angstrom[1][2],
        1.8 * ANGSTROM_PER_BOHR
    );
    assert_eq!(file.warnings, ["Read the last of 2 complete geometries"]);
}

#[test]
fn explicit_comma_separated_state_is_distinct_from_population_sums() {
    let input = INPUT.replace("-1  1", "-1,1");
    assert_eq!(
        read("job.in", input.as_bytes()).unwrap(),
        read("job.in", INPUT.as_bytes()).unwrap()
    );
    let output = format!("Charge = -1, Multiplicity = 1\n{FIRST}Total Charge = 0.000000\n{LAST}");
    let file = read("job.out", output.as_bytes()).unwrap();
    let last = &file.jobs[0].steps[1].frame;
    assert_eq!((last.charge, last.multiplicity), (-1, 1));
    for bad in [
        "Charge = -1.5",
        "Total Charge = unknown",
        "Charge = -1, Multiplicity = ?",
    ] {
        assert!(read("bad.out", format!("{bad}\n{FIRST}").as_bytes()).is_err());
    }
}

#[test]
fn rejects_external_or_fragment_geometry_and_malformed_complete_tables() {
    for row in ["read", "0 1\n--\n0 1\nHe 0 0 0", "0 1\n@H 0 0 1"] {
        let input = format!("$molecule\n{row}\n$end");
        assert!(matches!(
            read("job.in", input.as_bytes()),
            Err(Error::Unsupported(_))
        ));
    }
    for bad in [
        "$molecule\n0 1\nHe 0 0 0".to_owned(),
        INPUT.replace("TRUE", "perhaps"),
        INPUT.replace("1.8D+00", "NaN"),
        FIRST.replace("2      H", "3      H"),
        FIRST.replace("0.955", "*****"),
        FIRST.replace("Angstroms", "nm"),
        FIRST.split_once("0.955").unwrap().0.to_owned(),
    ] {
        assert!(read("job.out", bad.as_bytes()).is_err(), "{bad}");
    }
}
