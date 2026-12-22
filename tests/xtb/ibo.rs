//! `calc --task orbitals --localize ibo` against the bundled xTB worker.
use crate::headless;
use serde_json::Value;
use std::{fs, time::Duration};

const WATER: &str = "3\n\
water\n\
O 0.000 0.000 0.117\n\
H 0.000 0.757 -0.469\n\
H 0.000 -0.757 -0.469\n";
const ETHENE: &str = "6\n\
ethene\n\
C 0.000 0.000 0.667\n\
C 0.000 0.000 -0.667\n\
H 0.000 0.923 1.238\n\
H 0.000 -0.923 1.238\n\
H 0.000 0.923 -1.238\n\
H 0.000 -0.923 -1.238\n";
const BENZENE: &str = "12\n\
benzene, D6h\n\
C 1.397000 0.000000 0.000000\n\
C 0.698500 1.209837 0.000000\n\
C -0.698500 1.209837 0.000000\n\
C -1.397000 0.000000 0.000000\n\
C -0.698500 -1.209837 0.000000\n\
C 0.698500 -1.209837 0.000000\n\
H 2.481000 0.000000 0.000000\n\
H 1.240500 2.148609 0.000000\n\
H -1.240500 2.148609 0.000000\n\
H -2.481000 0.000000 0.000000\n\
H -1.240500 -2.148609 0.000000\n\
H 1.240500 -2.148609 0.000000\n";
/// Neutral CeF₃: 85 electrons, but GFN2 keeps 55 core electrons on Ce, so the
/// valence shell of 24 is closed (#1705).
const CEF3: &str = "4\n\
CeF3\n\
Ce 0.000 0.000 0.000\n\
F 2.150 0.000 0.000\n\
F -1.075 1.862 0.000\n\
F -1.075 -1.862 0.000\n";

fn localize(xyz: &str, extra: &[&str]) -> Value {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("in.xyz"), xyz).unwrap();
    let mut args = vec!["calc", "--task", "orbitals", "--localize", "ibo"];
    args.extend(extra);
    args.push("in.xyz");
    let output = headless::run_cli(dir.path(), &args, b"", Duration::from_secs(120));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(result["ibos"]["warning"].is_null(), "{}", result["ibos"]);
    result
}

fn kinds(ibos: &Value) -> Vec<&str> {
    let orbitals = ibos["orbitals"].as_array().unwrap();
    orbitals
        .iter()
        .map(|o| o["kind"].as_str().unwrap())
        .collect()
}

/// The summed weight of IBOs of `kind` in the MO row labelled `label`.
fn share(ibos: &Value, label: &str, kind: &str) -> f64 {
    let kinds = kinds(ibos);
    let rows = ibos["mo_weights"].as_array().unwrap();
    let row = rows.iter().find(|r| r["label"] == label).unwrap();
    let weights = row["ibo_weights"].as_array().unwrap();
    (weights.iter().zip(&kinds))
        .filter(|(_, k)| **k == kind)
        .map(|(w, _)| w.as_f64().unwrap())
        .sum()
}

#[test]
fn closed_shell_mos_split_into_lone_pairs_bonds_and_pi_systems() {
    let water = localize(WATER, &[]);
    let ibos = &water["ibos"];
    assert_eq!(kinds(ibos), ["lone_pair", "lone_pair", "sigma", "sigma"]);
    let rows = ibos["mo_weights"].as_array().unwrap();
    // One row per occupied MO, numbered as the orbitals rows; the LUMO has none.
    let mos: Vec<_> = rows.iter().map(|r| r["mo"].as_u64().unwrap()).collect();
    assert_eq!(mos, [0, 1, 2, 3]);
    assert_eq!(rows[3]["label"], "HOMO");
    for row in rows {
        let sum: f64 = (row["ibo_weights"].as_array().unwrap().iter())
            .map(|w| w.as_f64().unwrap())
            .sum();
        assert!((sum - 1.).abs() < 1e-3, "{row}");
        assert!(row["spin"].is_null());
    }
    // The HOMO is the out-of-plane lone pair.
    assert!(share(ibos, "HOMO", "lone_pair") > 0.99, "{ibos}");

    let ethene = localize(ETHENE, &[]);
    assert!(
        share(&ethene["ibos"], "HOMO", "pi") > 0.99,
        "{}",
        ethene["ibos"]
    );
    assert!(share(&ethene["ibos"], "HOMO−1", "pi") < 0.01);

    // Benzene's HOMO is the e1g pair: each names the other as degenerate, and
    // the pair is all π.
    let benzene = localize(BENZENE, &[]);
    let ibos = &benzene["ibos"];
    let rows = ibos["mo_weights"].as_array().unwrap();
    let homo = rows.iter().find(|r| r["label"] == "HOMO").unwrap();
    let below = rows.iter().find(|r| r["label"] == "HOMO−1").unwrap();
    assert_eq!(homo["degenerate_with"], serde_json::json!([below["mo"]]));
    assert_eq!(below["degenerate_with"], serde_json::json!([homo["mo"]]));
    for label in ["HOMO", "HOMO−1"] {
        assert!(share(ibos, label, "delocalized_pi") > 0.99, "{label}");
    }
}

#[test]
fn aromatic_ions_localize_all_occupied_orbitals() {
    // Lesson geometries from reshiki4education@55e73e94, species
    // 6e0feee42909-water and 6bb03bde4a61-water respectively (#1729).
    for (xyz, charge, occupied) in [
        (include_str!("fixtures/cyclopentadienyl.xyz"), "-1", 13),
        (include_str!("fixtures/tropylium.xyz"), "1", 17),
    ] {
        let result = localize(
            xyz,
            &[
                "--method",
                "gxtb",
                "--charge",
                charge,
                "--alpb",
                "water",
                "--solvent-correction",
                "gfn2",
            ],
        );
        assert!(
            !result["coefficients_alpha"]["values"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let ibos = &result["ibos"];
        assert_eq!(ibos["orbitals"].as_array().unwrap().len(), occupied);
        let rows = ibos["mo_weights"].as_array().unwrap();
        assert_eq!(rows.len(), occupied);
        for (mo, row) in rows.iter().enumerate() {
            assert_eq!(row["mo"], mo);
            let weights = row["ibo_weights"].as_array().unwrap();
            assert_eq!(weights.len(), occupied);
            let sum: f64 = weights.iter().map(|w| w.as_f64().unwrap()).sum();
            assert!((sum - 1.).abs() < 1e-5, "{row}");
        }
    }
}

#[test]
fn open_shell_mos_split_over_the_ibos_of_their_own_spin() {
    let cation = localize(WATER, &["--charge", "1", "--uhf", "1"]);
    let ibos = &cation["ibos"];
    let orbitals = ibos["orbitals"].as_array().unwrap();
    let spins: Vec<_> = orbitals
        .iter()
        .map(|o| o["spin"].as_str().unwrap())
        .collect();
    assert_eq!(
        spins,
        ["alpha", "alpha", "alpha", "alpha", "beta", "beta", "beta"]
    );
    assert!(orbitals.iter().all(|o| o["occupation"] == 1.0));
    let rows = ibos["mo_weights"].as_array().unwrap();
    assert_eq!(rows.len(), 7);
    for row in rows {
        let weights = row["ibo_weights"].as_array().unwrap();
        let (mut own, mut other) = (0., 0.);
        for (w, spin) in weights.iter().zip(&spins) {
            match row["spin"] == *spin {
                true => own += w.as_f64().unwrap(),
                false => other += w.as_f64().unwrap(),
            }
        }
        assert!((own - 1.).abs() < 1e-3 && other == 0., "{row}");
    }
    let labels: Vec<_> = rows.iter().map(|r| r["label"].as_str().unwrap()).collect();
    assert!(
        labels.contains(&"α HOMO") && labels.contains(&"β HOMO"),
        "{labels:?}"
    );
}

/// Stretched H₂ at high accuracy screens far more overlap in the SCF (xtb 6.8
/// conventions cut at ab·r²/(a+b) > 5): the weights must use that same overlap,
/// in which the MOs are normalized, or the σ weight exceeds 1.
#[test]
fn weights_use_the_scf_overlap_screening() {
    let h2 = "2\nH2 at 3.5 Å\nH 0 0 0\nH 0 0 3.5\n";
    for extra in [
        &[
            "--conventions",
            "xtb-6.8",
            "--accuracy",
            "100",
            "--etemp",
            "0",
        ][..],
        &["--accuracy", "100", "--etemp", "0"],
        &["--conventions", "xtb-6.8", "--etemp", "0"],
    ] {
        let result = localize(h2, extra);
        let rows = result["ibos"]["mo_weights"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{extra:?}");
        let sum: f64 = (rows[0]["ibo_weights"].as_array().unwrap().iter())
            .map(|w| w.as_f64().unwrap())
            .sum();
        assert!((sum - 1.).abs() < 1e-6, "{extra:?}: {sum}");
    }
}

#[test]
fn an_odd_core_closed_shell_localizes_into_lone_pairs_and_bonds() {
    let result = localize(CEF3, &[]);
    assert_eq!(
        result["orbitals"]["core_electrons"],
        serde_json::json!([55, 2, 2, 2])
    );
    let ibos = &result["ibos"];
    let kinds = kinds(ibos);
    assert_eq!(kinds.len(), 12, "24 valence electrons in closed pairs");
    assert_eq!(kinds.iter().filter(|k| **k == "lone_pair").count(), 9);
    assert_eq!(kinds.iter().filter(|k| **k == "sigma").count(), 3);
}
