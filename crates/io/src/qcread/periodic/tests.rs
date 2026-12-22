use super::{ANGSTROM_PER_BOHR, Format, QcFile, Step};
use crate::qcread::{detect, read};

fn only(file: &QcFile) -> &Step {
    assert_eq!(file.jobs.len(), 1);
    let job = &file.jobs[0];
    assert!(job.result.is_none() && job.keywords.is_empty());
    assert_eq!(job.steps.len(), 1);
    assert!(job.steps[0].label.is_none());
    &job.steps[0]
}

#[test]
fn outcar_pairs_the_last_complete_positions_with_their_own_cell() {
    let text = "vasp.6.4.2\n POTCAR: PAW_PBE Fe_pv 06Sep2000\n POTCAR: PAW_PBE O 08Apr2002\n\
        ions per type = 1 1\n direct lattice vectors reciprocal lattice vectors\n\
        4 0 0 0.25 0 0\n0 4 0 0 0.25 0\n0 0 4 0 0 0.25\n\
        POSITION TOTAL-FORCE (eV/Angst)\n-----\n0 0 0 0 0 0\n1 1 1 0 0 0\n-----\n\
        direct lattice vectors\n5 0 0\n1 5 0\n0 0 5\n\
        POSITION TOTAL-FORCE (eV/Angst)\n-----\n1 2 3 0 0 0\n4 3 2 0 0 0\n-----\n\
        direct lattice vectors\n6 0 0\n0 6 0\n0 0 6\nPOSITION TOTAL-FORCE (eV/Angst)\n-----\n0 0 0";
    let file = read("OUTCAR", text.as_bytes()).unwrap();
    assert_eq!(file.format, Format::VaspOutcar);
    let step = only(&file);
    assert_eq!(step.frame.numbers, [26, 8]);
    assert_eq!(step.frame.positions_angstrom, [[1., 2., 3.], [4., 3., 2.]]);
    assert_eq!(step.cell.unwrap()[1], [1., 5., 0.]);
    assert!(file.warnings.iter().any(|w| w.contains("last of 2")));
    assert!(file.warnings.iter().any(|w| w.contains("ended")));
    let (prefix, _) = text.rsplit_once("0 0 6").unwrap();
    let partial = read("OUTCAR", format!("{prefix}0 0").as_bytes()).unwrap();
    assert_eq!(partial, file);
    for tail in ["bad", "0 bad", "0 0 bad", "0 0\nPOSITION TOTAL-FORCE"] {
        assert!(read("OUTCAR", format!("{prefix}{tail}").as_bytes()).is_err());
    }
    let conflicting = text.replace(
        "ions per type",
        "VRHFIN = Fe:\nVRHFIN = O:\nTITEL = PAW_PBE Si\nTITEL = PAW_PBE O\nions per type",
    );
    assert!(read("OUTCAR", conflicting.as_bytes()).is_err());
    assert!(
        read(
            "OUTCAR",
            text.replace("1 1\n direct", "1 1 1\n direct").as_bytes()
        )
        .is_err()
    );
}

#[test]
fn vasprun_uses_atoms_and_fractional_positions_not_atomtypes_or_forces() {
    let header = "<modeling><atominfo><atoms>1</atoms><array name=\"atomtypes\"><set><rc><c>1</c></rc></set></array>\
        <array name=\"atoms\"><set><rc><c> Si </c><c>1</c></rc></set></array></atominfo>";
    let structure = "<structure><crystal><varray name=\"basis\"><v>4 0 0</v><v>2 4 0</v><v>0 0 5</v></varray>\
        </crystal><varray name=\"positions\"><v>0 0 0</v></varray></structure>";
    let last = structure.replace("<v>0 0 0", "<v>0.5 0.25 0.5");
    let output = format!(
        "{header}{structure}<calculation>{last}<varray name=\"forces\"><v>1 2 3</v></varray></calculation>"
    );
    for suffix in ["</modeling>", "<calculation><structure><crystal>"] {
        let file = read("vasprun.xml", format!("{output}{suffix}").as_bytes()).unwrap();
        assert_eq!(file.format, Format::VaspXml);
        assert_eq!(only(&file).frame.numbers, [14]);
        assert_eq!(only(&file).frame.positions_angstrom, [[2.5, 1., 2.5]]);
        assert_eq!(
            file.warnings.iter().any(|w| w.contains("ended")),
            suffix.starts_with("<calculation>")
        );
    }
    assert!(
        read(
            "vasprun.xml",
            format!("{header}{structure}<structure/></modeling>").as_bytes()
        )
        .is_err()
    );
}

#[test]
fn vasprun_ignores_primitive_sites_and_counts_only_ionic_steps() {
    let atoms = "<atominfo><atoms>2</atoms><array name=\"atoms\"><set>\
        <rc><c>Si</c></rc><rc><c>Si</c></rc></set></array></atominfo>";
    let structure = "<structure><crystal><varray name=\"basis\"><v>4 0 0</v><v>0 4 0</v><v>0 0 8</v>\
        </varray></crystal><varray name=\"positions\"><v>0 0 0</v><v>0 0 0.5</v></varray></structure>";
    let named =
        |name: &str| structure.replace("<structure>", &format!("<structure name=\"{name}\">"));
    let primitive = named("primitive_cell").replace("<v>0 0 0.5</v>", "");
    let initial = named("initialpos").replace("0 0 8", "0 0 7");
    let last = named("finalpos");
    for calculations in [
        String::new(),
        format!("{initial}<calculation>{structure}</calculation>"),
        format!(
            "{initial}<calculation>{structure}</calculation><calculation>{structure}</calculation>"
        ),
    ] {
        let xml = format!("<modeling>{primitive}{atoms}{calculations}{last}</modeling>");
        let file = read("vasprun.xml", xml.as_bytes()).unwrap();
        let step = only(&file);
        assert_eq!(step.frame.numbers, [14, 14]);
        assert_eq!(step.frame.positions_angstrom, [[0.; 3], [0., 0., 4.]]);
        assert_eq!(step.cell.unwrap()[2], [0., 0., 8.]);
        let count = calculations.matches("<calculation>").count();
        let notice = file.warnings.iter().find(|s| s.contains("last of"));
        assert_eq!(
            notice.map(String::as_str),
            (count == 2).then_some("Read the last of 2 complete geometries")
        );
    }
    let invalid = format!(
        "<modeling>{atoms}{}</modeling>",
        last.replace("<v>0 0 0.5</v>", "")
    );
    assert!(
        read("vasprun.xml", invalid.as_bytes())
            .unwrap_err()
            .to_string()
            .contains("one position for each atom")
    );
}

#[test]
fn espresso_crystal_positions_use_the_supplied_cell_and_charge() {
    let text = "&SYSTEM\n ibrav=0, nat=1, ntyp=1, tot_charge = 1.D0\n/\n\
        CELL_PARAMETERS {bohr}\n8 0 0\n2 8 0\n0 0 10\nATOMIC_POSITIONS crystal\nSi1 0.5 0.5 0.5 1 1 0";
    let file = read("input.inp", text.as_bytes()).unwrap();
    assert_eq!(file.format, Format::EspressoInput);
    let step = only(&file);
    assert_eq!((step.frame.charge, step.frame.multiplicity), (1, 2));
    assert_eq!(
        step.frame.positions_angstrom,
        [[5., 4., 5.].map(|x| x * ANGSTROM_PER_BOHR)]
    );
    assert_eq!(
        step.cell.unwrap()[1],
        [2., 8., 0.].map(|x| x * ANGSTROM_PER_BOHR)
    );
    let reversed = "&SYSTEM\nibrav=0, nat=1, tot_charge=1\n/\n\
        ATOMIC_POSITIONS crystal\nSi1 0.5 0.5 0.5\nCELL_PARAMETERS {bohr}\n8 0 0\n2 8 0\n0 0 10";
    assert_eq!(read("pw.in", reversed.as_bytes()).unwrap(), file);
    for end in ["&END", "&end", "&EnD ! end of system"] {
        assert_eq!(
            read("pw.in", text.replace('/', end).as_bytes()).unwrap(),
            file
        );
    }
    for bad in [
        text.replace('/', "&ending"),
        text.replace("crystal", "crystal_sg"),
        text.replace("nat=1", "nat=2"),
        format!("{text}\nSi2 0 0 0"),
        text.replace("0 0 10", "2 2 0"),
        text.replace("1.D0", "0.25"),
    ] {
        assert!(read("bad.in", bad.as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn espresso_ibrav_uses_celldm_ratios_and_rejects_unknown_settings() {
    let text =
        "&system ibrav=6, celldm(1)=8, celldm(3)=1.5, nat=1 /\nATOMIC_POSITIONS (alat)\nC 0 0 1";
    let file = read("pw.in", text.as_bytes()).unwrap();
    let step = only(&file);
    assert_eq!(step.cell.unwrap()[2][2], 12. * ANGSTROM_PER_BOHR);
    assert_eq!(step.frame.positions_angstrom[0][2], 8. * ANGSTROM_PER_BOHR);
    assert!(read("pw.in", text.replace("ibrav=6", "ibrav=14").as_bytes()).is_err());
    assert!(read("pw.in", text.replace("celldm(3)=1.5,", "").as_bytes()).is_err());
}

#[test]
fn pwscf_output_pairs_updated_alat_and_positions_before_a_partial_step() {
    let initial = "Program PWSCF v.7.2 starts\nlattice parameter (alat) = 8.0 a.u.\n\
        number of atoms/cell = 2\ncrystal axes: (cart. coord. in units of alat)\n\
        a(1) = ( 1 0 0 )\na(2) = ( 0 1 0 )\na(3) = ( 0 0 1 )\n\
        site n. atom positions (alat units)\n1 C tau(1) = (0 0 0)\n2 C tau(2) = (0.5 0 0)\n";
    let file = read("pw.out", initial.as_bytes()).unwrap();
    assert_eq!(file.format, Format::EspressoOutput);
    let axes = format!("{initial}crystal axes: (cart. coord. in units of alat)\n");
    let partial = read("pw.out", format!("{axes}a(1) = ( 1 0").as_bytes()).unwrap();
    assert_eq!(only(&partial), only(&file));
    assert!(read("pw.out", format!("{axes}corrupt axis row").as_bytes()).is_err());
    let prefix = format!("{initial}CELL_PARAMETERS (angstrom)\n4 0 0\n0 4 0\n");
    let partial = read("pw.out", format!("{prefix}0 0").as_bytes()).unwrap();
    assert_eq!(only(&partial), only(&file));
    assert!(partial.warnings.iter().any(|w| w.contains("ended")));
    for tail in ["bad", "0 bad", "0 0 bad", "0 0\nATOMIC_POSITIONS (crystal)"] {
        assert!(read("pw.out", format!("{prefix}{tail}").as_bytes()).is_err());
    }
    assert_eq!(
        only(&file).frame.positions_angstrom[1][0],
        4. * ANGSTROM_PER_BOHR
    );
    let update = "CELL_PARAMETERS (alat= 10.0)\n1 0 0\n0 1 0\n0 0 1\n\
        ATOMIC_POSITIONS (crystal)\nC 0 0 0\nC 0.5 0 0\nATOMIC_POSITIONS (angstrom)\nC 0 0 0\n";
    let file = read("pw.out", format!("{initial}{update}").as_bytes()).unwrap();
    assert_eq!(
        only(&file).frame.positions_angstrom[1][0],
        5. * ANGSTROM_PER_BOHR
    );
    assert!(file.warnings.iter().any(|w| w.contains("ended")));
}

#[test]
fn cp2k_maps_kinds_after_scaled_coordinates_and_retains_spin() {
    let text = "&FORCE_EVAL\n&DFT\nCHARGE 1\nMULTIPLICITY 2\n&END DFT\n\
        &SUBSYS\n&CELL\nA 4 0 0\nB 2 4 0\nC 0 0 5\nPERIODIC XYZ\n&END\n\
        &COORD\nSCALED T\nsite1 0.5 0.25 0.5\n&END COORD\n&KIND site1\nELEMENT Si\n&END KIND\n\
        &END SUBSYS\n&END FORCE_EVAL";
    let file = read("run.inp", text.as_bytes()).unwrap();
    assert_eq!(file.format, Format::Cp2kInput);
    let print = format!("{text}\n&MOTION\n&PRINT\n&CELL ON\n&END\n&END\n&END\n");
    assert_eq!(read("run.inp", print.as_bytes()).unwrap(), file);
    assert!(file.warnings.is_empty());
    let step = only(&file);
    assert_eq!(step.frame.numbers, [14]);
    assert_eq!((step.frame.charge, step.frame.multiplicity), (1, 2));
    assert_eq!(step.frame.positions_angstrom, [[2.5, 1., 2.5]]);
    for bad in [
        text.replace("PERIODIC XYZ", "PERIODIC XY"),
        text.replace("ELEMENT Si", ""),
        text.replace("C 0 0 5", ""),
        text.replace("site1 0.5 0.25 0.5", "@INCLUDE 'atoms.xyz'"),
    ] {
        assert!(read("bad.inp", bad.as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn cp2k_default_spin_counts_electrons_after_resolving_kind_labels() {
    let text = "&FORCE_EVAL\n&DFT\nCHARGE 1\nMULTIPLICITY 0\n&END DFT\n\
        &SUBSYS\n&CELL\nABC 4 5 6\n&END\n\
        &COORD\nSITE_1 0 0 0\nsite_1 0 0 2\n&END\n\
        &KIND Site_1\nELEMENT O\n&END KIND\n&END SUBSYS\n&END FORCE_EVAL";
    for (charge, mult) in [(0, 1), (1, 2)] {
        let input = text.replace("CHARGE 1", &format!("CHARGE {charge}"));
        let file = read("cp2k.inp", input.as_bytes()).unwrap();
        let step = only(&file);
        assert_eq!(step.frame.numbers, [8, 8]);
        assert_eq!(step.frame.positions_angstrom[1], [0., 0., 2.]);
        assert_eq!((step.frame.charge, step.frame.multiplicity), (charge, mult));
        assert!((step.cell.unwrap()[2][2] - 6.).abs() < 1e-10);
        assert!(file.warnings.is_empty());
    }
    let ambiguous = text.replace("&END SUBSYS", "&KIND site_1\nELEMENT N\n&END\n&END SUBSYS");
    assert!(
        read("cp2k.inp", ambiguous.as_bytes())
            .unwrap_err()
            .to_string()
            .contains("Repeated CP2K kind")
    );
}

#[test]
fn cp2k_cell_parameters_and_coordinate_units_are_independent() {
    let input = b"&SUBSYS\n&CELL\nABC [bohr] 8 10 12\nALPHA_BETA_GAMMA 90 90 60\n&END\n&COORD\nUNIT angstrom\nO 1 2 3\n&END\n&END";
    let file = read("run.inp", input).unwrap();
    let step = only(&file);
    assert!((step.cell.unwrap()[1][0] - 5. * ANGSTROM_PER_BOHR).abs() < 1e-12);
    assert_eq!(step.frame.positions_angstrom, [[1., 2., 3.]]);
}

#[test]
fn generic_names_and_isolated_headings_do_not_claim_a_periodic_format() {
    for (name, text) in [
        ("OUTCAR", "nothing"),
        ("vasprun.xml", "<modeling/>"),
        ("input.inp", "&SYSTEM\n/\n"),
        ("input.in", "ATOMIC_POSITIONS crystal"),
        ("input.inp", "&COORD\n&END"),
    ] {
        assert_eq!(detect(name, text), None);
    }
}
