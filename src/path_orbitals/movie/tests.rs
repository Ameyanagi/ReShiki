use super::*;
fn path() -> IrcPath {
    let data = include_bytes!("../../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk");
    let doc = Document::from_native_file(data).unwrap();
    doc.science.results[0]
        .result
        .run
        .as_ref()
        .unwrap()
        .transition_state
        .as_ref()
        .unwrap()
        .irc
        .clone()
        .unwrap()
}

#[test]
fn sampling_keeps_the_endpoints_and_pause_even_for_an_uneven_saddle() {
    for (len, ts) in [(121, 60), (7, 1), (678, 660), (3, 1)] {
        let s = timeline(len, ts, 180, 18);
        assert_eq!(s.len(), 180);
        assert_eq!(s[0], 0);
        assert_eq!(s[179], len - 1);
        assert!(s.is_sorted());
        assert_eq!(s.iter().filter(|&&i| i == ts).count(), 18);
    }
}

#[test]
fn canonical_and_localized_track_names_resolve_to_the_same_tracks_as_the_path_tab() {
    let path = path();
    let plot = Plot::new(&path).unwrap();
    let numbers = &path.trajectory.numbers;
    let by_rank = Track::Localized("1".into()).select(&plot, numbers).unwrap();
    let by_name = Track::Localized(by_rank.1.clone())
        .select(&plot, numbers)
        .unwrap();
    assert_eq!(by_rank, by_name);
    assert_eq!(by_name.0, PathOrbital::Localized(0));
    assert_eq!(
        Track::Canonical("HOMO-1".into())
            .select(&plot, numbers)
            .unwrap()
            .0,
        PathOrbital::Canonical(
            plot.track_at(plot.ts, plot.homo(plot.ts).unwrap() - 1)
                .unwrap()
        )
    );
    assert!(Track::Localized("0".into()).select(&plot, numbers).is_err());
    assert!(
        Track::Canonical("unknown".into())
            .select(&plot, numbers)
            .is_err()
    );
}

#[test]
fn reacting_bonds_stay_in_the_screen_plane_for_an_axial_substitution() {
    let mut irc = path();
    let width = 3 * irc.trajectory.numbers.len();
    for xyz in irc.trajectory.positions_angstrom.chunks_exact_mut(width) {
        xyz[..9].copy_from_slice(&[2., 1., -2., 2., 1., 0., 2., 1., 3.]);
    }
    let [w, x, y, _] = fit(&irc, &[[0, 1], [1, 2]]).unwrap();
    assert!(w.is_finite());
    assert!((1. - 2. * (x * x + y * y)).abs() < 1e-4);
}
