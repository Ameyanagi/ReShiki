use super::*;
use crate::cli::args;
use crate::path_orbitals::MovieTrack as Track;
use std::ffi::{OsStr, OsString};

fn parsed(args: &[&str]) -> Result<Command, String> {
    let tokens = args.iter().map(OsString::from).collect::<Vec<_>>();
    let args::Command::TsMovie(movie) = args::parse(OsStr::new("ts"), &tokens)? else {
        panic!("movie command")
    };
    Ok(movie)
}

#[test]
fn movie_options_keep_the_order_of_canonical_and_localized_panels() {
    let m = parsed(&[
        "--from",
        "dir",
        "--localized",
        "1",
        "--orbital",
        "HOMO-1",
        "--animate",
        "a.mp4",
        "--localized",
        "2",
        "--camera",
        "2,0,0,0",
        "--posters",
        "stills",
    ])
    .unwrap();
    assert_eq!(m.settings.size, [1920, 1080]);
    assert_eq!(m.settings.fps, 30);
    assert_eq!(m.settings.duration, 6.);
    assert_eq!(m.settings.rotation, Some([1., 0., 0., 0.]));
    assert_eq!(
        m.settings.tracks,
        [
            Track::Localized("1".into()),
            Track::Canonical("HOMO-1".into()),
            Track::Localized("2".into())
        ]
    );
    assert_eq!(m.posters.as_deref(), Some(Path::new("stills")));
    assert!(parsed(&["--animate", "clip.mp4", "--from", "--rsk"]).is_ok());
    let flags = ["--from", "--animate", "--refine", "gxtb"].map(OsString::from);
    assert!(!matches!(
        args::parse(OsStr::new("ts"), &flags),
        Ok(args::Command::TsMovie(_))
    ));
}

#[test]
fn invalid_movie_requests_fail_before_running_the_worker() {
    let base = ["--animate", "clip.mp4", "--from", "dir"];
    for extra in [
        &["--background", "transparent"][..],
        &["--fps", "0"],
        &["--fps", "61"],
        &["--duration", "NaN"],
        &["--ts-hold", "6"],
        &["--size", "1921x1080"],
        &["--size", "6000x4000"],
        &["--size", "1x1"],
        &["--camera", "0,0,0,0"],
        &["--iso", "0.03"],
        &["--reactant", "r.xyz"],
        &["--refine", "gxtb"],
        &["--result", "-1"],
        &["--fps", "15", "--fps", "30"],
        &["--localized", ""],
        &[
            "--localized",
            "1",
            "--localized",
            "2",
            "--localized",
            "3",
            "--localized",
            "4",
            "--orbital",
            "HOMO",
        ],
    ] {
        assert!(parsed(&[&base[..], extra].concat()).is_err(), "{extra:?}");
    }
    assert!(parsed(&["--animate", "clip.gif", "--from", "dir"]).is_err());
}

#[test]
fn existing_movie_or_poster_stops_before_reading_the_input() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = parsed(&["--animate", "clip.mp4", "--from", "missing"]).unwrap();
    m.output = dir.path().join("absent/clip.mp4");
    let error = run(m, &mut Vec::new()).unwrap_err();
    assert!(
        error.contains("cannot write") && error.contains("clip.mp4"),
        "{error}"
    );
    let output = dir.path().join("clip.mp4");
    let poster = dir.path().join("TS.png");
    let mut m = parsed(&["--animate", "clip.mp4", "--from", "missing"]).unwrap();
    m.output = output.clone();
    m.posters = Some(dir.path().to_owned());
    fs::write(&poster, b"old still").unwrap();
    assert!(
        run(m, &mut Vec::new())
            .unwrap_err()
            .contains("TS.png already exists")
    );
    assert_eq!(fs::read(poster).unwrap(), b"old still");
    assert!(!output.exists());
    fs::write(&output, b"old movie").unwrap();
    let mut m = parsed(&["--animate", "clip.mp4", "--from", "missing"]).unwrap();
    m.output = output.clone();
    assert!(
        run(m, &mut Vec::new())
            .unwrap_err()
            .contains("clip.mp4 already exists")
    );
    assert_eq!(fs::read(output).unwrap(), b"old movie");
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn movie_exports_the_same_three_frames_as_png_without_the_gui() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = parsed(&[
        "--animate",
        "movie.mp4",
        "--from",
        "dir",
        "--fps",
        "5",
        "--duration",
        "1",
        "--ts-hold",
        "0.4",
        "--size",
        "640x360",
    ])
    .unwrap();
    m.from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("crates/io/tests/fixtures/orbital-scene/claisen-path.rsk");
    m.output = dir.path().join("shots/movie.mp4");
    m.posters = Some(dir.path().join("shots"));
    run(m, &mut Vec::new()).unwrap();
    let read = |name: &str| fs::read(dir.path().join(name)).unwrap();
    let video = read("shots/movie.mp4");
    let index = |tag: &[u8]| video.windows(tag.len()).position(|s| s == tag).unwrap();
    assert!(index(b"moov") < index(b"mdat"));
    assert!(index(b"avc1") > 0);
    let images = ["shots/R.png", "shots/TS.png", "shots/P.png"].map(read);
    for png in &images {
        assert_eq!(
            image::load_from_memory(png)
                .unwrap()
                .into_rgba8()
                .dimensions(),
            (640, 360)
        );
    }
    assert!(images.windows(2).all(|pair| pair[0] != pair[1]));
}
