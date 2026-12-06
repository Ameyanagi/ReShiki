//! Cube export names against the bundled xTB worker.
use crate::headless;
use std::{fs, time::Duration};

/// Neutral CeF3: 85 electrons in all, but an even valence count, so the
/// worker resolves a closed shell.
const CEF3: &str = "4\nCeF3\nCe 0.000 0.000 0.000\nF 2.150 0.000 0.000\nF -1.075 1.862 0.000\nF -1.075 -1.862 0.000\n";

/// Without --uhf, the preflight checks the names the worker's resolved spin
/// writes, so an existing homo.cube is refused before the calculation.
#[test]
fn the_cube_preflight_checks_the_names_of_the_resolved_spin() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("cef3.xyz"), CEF3).unwrap();
    fs::create_dir(dir.path().join("cubes")).unwrap();
    let kept = dir.path().join("cubes/homo.cube");
    fs::write(&kept, "kept").unwrap();
    let args = [
        "calc",
        "--task",
        "orbitals",
        "--cube",
        "cubes",
        "--orbitals",
        "HOMO",
        "cef3.xyz",
    ];
    let output = headless::run_cli(dir.path(), &args, b"", Duration::from_secs(120));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(stderr.contains("homo.cube already exists"), "{stderr}");
    assert!(!stderr.contains("writing cube files"), "{stderr}");
    assert_eq!(fs::read_to_string(&kept).unwrap(), "kept");

    fs::remove_file(&kept).unwrap();
    let output = headless::run_cli(dir.path(), &args, b"", Duration::from_secs(120));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["settings"]["uhf"], 0, "{result}");
    let names: Vec<_> = result["cubes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|cube| {
            cube["file"]
                .as_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(names, ["homo.cube"]);
}
