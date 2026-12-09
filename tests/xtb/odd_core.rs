//! GFN2 keeps Ce's 4f electron in its core: neutral CeF₃ (85 electrons, a
//! doublet) has a closed valence shell, and every CLI calculation says so.
use crate::headless;
use std::{fs, time::Duration};

const CEF3: &str = "4\n\
CeF3\n\
Ce 0.000 0.000 0.000\n\
F 2.150 0.000 0.000\n\
F -1.075 1.862 0.000\n\
F -1.075 -1.862 0.000\n";
const WATER: &str = "3\n\
water\n\
O 0.000 0.000 0.117\n\
H 0.000 0.757 -0.469\n\
H 0.000 -0.757 -0.469\n";
const WARNING: &str =
    "GFN2-xTB keeps Ce's 4f electron in its core: calculated as 0 unpaired valence electrons.";

/// The CLI's stderr for `args` on `xyz`, after checking it succeeded.
fn stderr(xyz: &str, args: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("in.xyz"), xyz).unwrap();
    let mut args = args.to_vec();
    args.push("in.xyz");
    let output = headless::run_cli(dir.path(), &args, b"", Duration::from_secs(120));
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{args:?}: {stderr}");
    stderr
}

#[test]
fn an_odd_core_calculation_warns_about_its_valence_spin() {
    // `calc` takes xTB's valence spin; `calculate` the molecule's doublet.
    for args in [&["calc"][..], &["calculate", "--uhf", "1"]] {
        assert!(stderr(CEF3, args).contains(WARNING), "{args:?}");
        assert!(
            !stderr(WATER, &args[..1]).contains("in its core"),
            "{args:?}"
        );
    }
}

/// Without an odd core, a spin of the wrong parity is the caller's mistake:
/// it stays refused instead of being moved.
#[test]
fn a_wrong_spin_without_an_odd_core_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("in.xyz"), WATER).unwrap();
    let args = ["calculate", "--uhf", "1", "in.xyz"];
    let output = headless::run_cli(dir.path(), &args, b"", Duration::from_secs(120));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("valence electron count"), "{stderr}");
}
