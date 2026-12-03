//! Replay unmodified, energy-ordered GFN2 worker coefficients on both IRCs.
use super::*;
use crate::BasisSet;
#[derive(Deserialize)]
struct Capture {
    frames: Vec<OrbitalFrame>,
    basis: BasisSet,
    symbols: Vec<String>,
    xyz: Vec<Vec<[f64; 3]>>,
}
fn replay(raw: &[u8]) -> WalshDiagram {
    let json = miniz_oxide::inflate::decompress_to_vec_zlib(raw).unwrap();
    let mut capture: Capture = serde_json::from_slice(&json).unwrap();
    assert_eq!(capture.frames.len(), 30);
    let indices: Vec<_> = capture.frames.iter().map(|f| f.path_index).collect();
    for f in &mut capture.frames {
        f.basis = Some(capture.basis.clone());
    }
    let mut d = WalshDiagram::new(capture.frames);
    d.localize(
        |i| Some(capture.xyz[indices.binary_search(&i).unwrap()].clone()),
        &capture
            .symbols
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        || false,
    )
    .unwrap();
    d
}
fn check_table(d: &WalshDiagram, expected: &[(&str, &str, f32, [usize; 2])]) {
    assert_eq!(d.ibo_warning, None);
    assert_eq!(d.ibos.len(), expected.len());
    for (rank, (track, &(initial, final_name, change, frames))) in
        d.ibos.iter().zip(expected).enumerate()
    {
        assert_eq!(
            track.changes[0].character.name,
            initial,
            "rank {}",
            rank + 1
        );
        assert_eq!(track.changes.last().unwrap().character.name, final_name);
        assert!((track.transferred_charge - change).abs() < 2e-5);
        // A nearly stationary track can have numerically tied maxima at different samples.
        if change > 0.05 {
            assert_eq!(track.transfer_frames, frames);
        }
    }
}
#[test]
fn claisen_ranked_orbitals_and_three_arrows() {
    let d = replay(include_bytes!(
        "../../../../tests/fixtures/ibo-claisen-spectra.json.zlib"
    ));
    check_table(
        &d,
        &[
            ("π C5=C6", "π C4=C5", 0.99403, [0, 120]),
            ("π C1=C2", "σ C1–C6", 0.95442, [0, 120]),
            ("σ O3–C4", "π C2=O3", 0.80506, [0, 120]),
            ("n O3", "n O3", 0.17555, [64, 108]),
            ("σ C2–O3", "σ C2–O3", 0.11148, [0, 120]),
            ("σ C4–C5", "σ C4–C5", 0.09031, [64, 120]),
            ("σ C5–C6", "σ C5–C6", 0.05540, [0, 67]),
            ("σ C5–H12", "σ C5–H12", 0.03436, [0, 64]),
            ("σ C6–H13", "σ C6–H13", 0.02779, [0, 67]),
            ("σ C1–H7", "σ C1–H7", 0.02698, [0, 92]),
            ("σ C4–H11", "σ C4–H11", 0.02106, [67, 120]),
            ("σ C1–C2", "σ C1–C2", 0.01846, [0, 71]),
            ("σ C2–H9", "σ C2–H9", 0.01796, [0, 102]),
            ("σ C1–H8", "σ C1–H8", 0.01486, [6, 88]),
            ("σ C4–H10", "σ C4–H10", 0.01408, [16, 79]),
            ("n O3", "n O3", 0.01380, [31, 120]),
            ("σ C6–H14", "σ C6–H14", 0.01219, [6, 67]),
        ],
    );
    let arrows: Vec<_> = (0..d.ibos.len())
        .filter_map(|i| d.curly_arrow(i))
        .map(|(a, b)| (a.name.as_str(), b.name.as_str()))
        .collect();
    assert_eq!(
        arrows,
        [
            ("π C5=C6", "π C4=C5"),
            ("π C1=C2", "σ C1–C6"),
            ("σ O3–C4", "π C2=O3")
        ]
    );
}
#[test]
fn sn2_ranked_orbitals_and_two_arrows() {
    let d = replay(include_bytes!(
        "../../../../tests/fixtures/ibo-sn2-spectra.json.zlib"
    ));
    check_table(
        &d,
        &[
            ("σ C2–Br3", "n Br3", 0.75184, [0, 91]),
            ("n Cl1", "σ Cl1–C2", 0.72767, [0, 91]),
            ("σ C2–H6", "σ C2–H6", 0.02496, [16, 91]),
            ("σ C2–H4", "σ C2–H4", 0.02488, [16, 91]),
            ("σ C2–H5", "σ C2–H5", 0.02479, [14, 91]),
            ("n Cl1", "n Cl1", 0.00619, [37, 91]),
            ("n Cl1", "n Cl1", 0.00619, [37, 91]),
            ("n Br3", "n Br3", 0.00412, [0, 35]),
            ("n Br3", "n Br3", 0.00412, [0, 35]),
            ("n Cl1", "n Cl1", 0.00076, [0, 91]),
            ("n Br3", "n Br3", 0.00019, [0, 34]),
        ],
    );
    let arrows: Vec<_> = (0..d.ibos.len())
        .filter_map(|i| d.curly_arrow(i))
        .map(|(a, b)| (a.name.as_str(), b.name.as_str()))
        .collect();
    assert_eq!(arrows, [("σ C2–Br3", "n Br3"), ("n Cl1", "σ Cl1–C2")]);
}
