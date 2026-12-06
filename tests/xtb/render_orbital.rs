//! The orbital-rendering CLI against the bundled xTB worker.
use super::{fixtures, headless};
use reshiki::document::Document;
use serde_json::Value;
use std::{fs, path::Path, time::Duration};

const BUTADIENE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/crates/io/tests/fixtures/orbital-scene/butadiene.rsk"
);

fn render(dir: &Path, args: &[&str]) -> (Value, String) {
    let args = [&["render-orbital"][..], args].concat();
    let output = headless::run_cli(dir, &args, b"", Duration::from_secs(120));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{args:?}: {stderr}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    (serde_json::from_str(&stdout).unwrap(), stderr)
}

fn rasterize(svg: String) -> resvg::tiny_skia::Pixmap {
    use resvg::tiny_skia::{Pixmap, Transform};

    let tree = reshiki::export::parse_svg(svg).unwrap();
    let edge = 256;
    let scale = edge as f32 / tree.size().width();
    let mut pixels = Pixmap::new(edge, edge).unwrap();
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    pixels
}

#[test]
fn light_save_recomputes_and_matches_the_stored_surface() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = Document::from_native_file(&fs::read(BUTADIENE).unwrap()).unwrap();
    assert_eq!(doc.science.make_lighter_with_pins(&Default::default()), 1);
    fs::write(dir.path().join("light.rsk"), doc.file_json().unwrap()).unwrap();

    let (stored, stderr) = render(dir.path(), &[BUTADIENE, "-o", "stored.svg"]);
    assert_eq!(stored["orbital"], "HOMO");
    assert_eq!(stored["recomputed"], false);
    assert!(stderr.is_empty(), "{stderr}");

    let (light, stderr) = render(dir.path(), &["light.rsk", "-o", "light.svg"]);
    assert_eq!(light["orbital"], "HOMO");
    assert_eq!(light["recomputed"], true);
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(stderr.contains("recomputing them with xTB"), "{stderr}");
    let stored_energy = stored["energy_ev"].as_f64().unwrap();
    let light_energy = light["energy_ev"].as_f64().unwrap();
    assert!((stored_energy - light_energy).abs() < 0.001);
    let stored = fs::read_to_string(dir.path().join("stored.svg")).unwrap();
    let light = fs::read_to_string(dir.path().join("light.svg")).unwrap();
    assert_eq!(stored.split('>').next(), light.split('>').next());
    assert!(stored.matches("<path ").count() > 100);
    assert!(light.matches("<path ").count() > 100);
    let stored = rasterize(stored);
    let light = rasterize(light);
    // Small solver differences change the SVG's triangle coordinates.
    let difference: u64 = stored
        .data()
        .iter()
        .zip(light.data())
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    let signal: u64 = stored
        .data()
        .iter()
        .map(|&channel| u64::from(channel))
        .sum();
    assert!(
        difference * 100 < signal,
        "pixel difference {difference} of {signal}"
    );
}

/// A light save keeps the placed orbital's row: that one draws as stored,
/// and any other is recomputed.
#[test]
fn light_save_recomputes_only_orbitals_it_did_not_keep() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = Document::from_native_file(&fs::read(BUTADIENE).unwrap()).unwrap();
    let stored = &mut doc.science.results[0];
    let orbitals = stored.result.orbitals.as_ref().unwrap();
    let lumo = reshiki::orbital_levels::columns(orbitals)[0]
        .occupied
        .unwrap() as u32;
    // What a save keeps for a placed LUMO: its row alone. Kept full here, since
    // saving re-lightens by the document's placed figures and this one has none.
    let light = stored.result.light(&[(reshiki::qcdata::Spin::Alpha, lumo)]);
    stored.result = std::sync::Arc::new(light);
    stored.keep_full = true;
    fs::write(dir.path().join("pinned.rsk"), doc.file_json().unwrap()).unwrap();

    let (kept, stderr) = render(
        dir.path(),
        &["pinned.rsk", "--orbital", "LUMO", "-o", "lumo.svg"],
    );
    assert_eq!(kept["recomputed"], false);
    assert!(stderr.is_empty(), "{stderr}");
    let (homo, _) = render(dir.path(), &["pinned.rsk", "-o", "homo.svg"]);
    assert_eq!(homo["orbital"], "HOMO");
    assert_eq!(homo["recomputed"], true);
}

#[test]
fn gfn2_water_renders_homo() {
    let dir = tempfile::tempdir().unwrap();
    let water = fixtures().join("water.xyz");
    let (info, stderr) = render(
        dir.path(),
        &[
            water.to_str().unwrap(),
            "-o",
            "homo.svg",
            "--method",
            "gfn2",
        ],
    );
    assert!(stderr.is_empty(), "{stderr}");
    assert_eq!(info["orbital"], "HOMO");
    assert!(info["spin"].is_null());
    assert!(info["energy_ev"].is_number());
    assert_eq!(info["recomputed"], false);
    assert_eq!(info["near_degenerate"], false);
    let svg = fs::read_to_string(dir.path().join("homo.svg")).unwrap();
    assert!(svg.matches("<path ").count() > 100);
}

#[test]
fn gxtb_water_with_alpb_renders_homo() {
    let dir = tempfile::tempdir().unwrap();
    let water = fixtures().join("water.xyz");
    let (info, stderr) = render(
        dir.path(),
        &[
            water.to_str().unwrap(),
            "-o",
            "homo.svg",
            "--method",
            "gxtb",
            "--alpb",
            "water",
        ],
    );
    assert!(stderr.is_empty(), "{stderr}");
    assert_eq!(info["orbital"], "HOMO");
    assert_eq!(info["recomputed"], false);
    let svg = fs::read_to_string(dir.path().join("homo.svg")).unwrap();
    assert!(svg.matches("<path ").count() > 100);
}

/// The receipt names the orbital as `--orbital` takes it: no spin prefix,
/// an ASCII minus.
#[test]
fn an_open_shell_renders_a_beta_orbital_under_its_flag_name() {
    let dir = tempfile::tempdir().unwrap();
    let water = fixtures().join("water.xyz");
    let (info, _) = render(
        dir.path(),
        &[
            water.to_str().unwrap(),
            "-o",
            "beta.svg",
            "--charge",
            "1",
            "--uhf",
            "1",
            "--spin",
            "beta",
            "--orbital",
            "homo−1",
        ],
    );
    assert_eq!(info["orbital"], "HOMO-1");
    assert_eq!(info["spin"], "beta");
    let svg = fs::read_to_string(dir.path().join("beta.svg")).unwrap();
    assert!(svg.matches("<path ").count() > 100);
}
