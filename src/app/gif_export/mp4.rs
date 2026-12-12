//! Safe, cancellable MP4 export with atomic destination replacement.

use super::{CANCELED, Options, RENDERING, SAVING, Work};
#[cfg(target_os = "linux")]
use reshiki_linux::mp4 as native;
#[cfg(target_os = "macos")]
use reshiki_macos::mp4 as native;
#[cfg(windows)]
use reshiki_windows::mp4 as native;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

#[cfg(any(windows, target_os = "linux"))]
pub(super) use native::available;
#[cfg(target_os = "linux")]
pub(super) use native::cached_available;

pub(super) fn save(
    path: &Path,
    options: Options,
    sequence: &[usize],
    work: &Work,
    render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> Result<bool, String> {
    if work.state.load(Relaxed) == CANCELED {
        return Ok(false);
    }
    if sequence.is_empty() {
        return Err("There are no frames to export.".into());
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temporary = tempfile::Builder::new()
        .prefix(".reshiki-mp4-")
        .tempdir_in(parent)
        .map_err(|e| e.to_string())?;
    let movie = temporary.path().join("animation.mp4");
    let encoded = native::encode(
        &movie,
        native::Settings {
            size: options.size,
            fps: options.fps as u16,
            per_frame: options.plot,
            background: options.background.rgb().unwrap_or([255; 3]),
        },
        sequence,
        || work.state.load(Relaxed) == CANCELED,
        |done| work.completed.store(done, Relaxed),
        render,
    )
    .map_err(|e| e.to_string())?;
    if !encoded {
        return Ok(false);
    }
    // Native finishing can take time. Recheck before accepting the worker file.
    if work
        .state
        .compare_exchange(RENDERING, SAVING, Relaxed, Relaxed)
        .is_err()
    {
        return Ok(false);
    }
    std::fs::rename(&movie, path).map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    // Exercise the smallest offered size, which the Windows H.264 probe negotiates.
    const SIZE: u16 = 480;

    fn options() -> Options {
        Options {
            size: SIZE,
            ..Options::default()
        }
    }

    #[test]
    fn cancel_and_render_failure_preserve_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("animation.mp4");
        std::fs::write(&path, b"old destination").unwrap();
        let work = Work::default();
        #[cfg(any(windows, target_os = "linux"))]
        if !native::available() {
            assert!(
                save(&path, options(), &[0], &work, |_, _| panic!(
                    "render without an encoder"
                ))
                .is_err()
            );
            assert_eq!(std::fs::read(&path).unwrap(), b"old destination");
            return;
        }
        assert!(
            !save(&path, options(), &[0], &work, |_, _| {
                work.cancel();
                Ok(vec![255; usize::from(SIZE).pow(2) * 4])
            })
            .unwrap()
        );
        let failed = save(&path, options(), &[0], &Work::default(), |_, _| {
            Err("render failed".into())
        });
        assert_eq!(failed.unwrap_err(), "render failed");
        assert_eq!(std::fs::read(&path).unwrap(), b"old destination");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn empty_sequence_preserves_destination_without_rendering() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("animation.mp4");
        std::fs::write(&path, b"old destination").unwrap();
        assert!(
            save(&path, options(), &[], &Work::default(), |_, _| panic!(
                "unexpected render"
            ))
            .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"old destination");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_canceled_worker_never_renders_or_changes_the_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("animation.mp4");
        std::fs::write(&path, b"old destination").unwrap();
        let work = Work::default();
        work.cancel();
        assert!(
            !save(&path, options(), &[0], &work, |_, _| panic!(
                "unexpected render"
            ))
            .unwrap()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"old destination");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn completed_linux_movie_replaces_the_destination_and_removes_staging() {
        if !native::available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("animation.mp4");
        std::fs::write(&path, b"old destination").unwrap();
        let work = Work::default();
        let mut rendered = Vec::new();
        assert!(
            save(&path, options(), &[2, 1, 2], &work, |frame, index| {
                rendered.push((frame, index));
                Ok([index as u8 * 50, 30, 200, 255].repeat(usize::from(SIZE).pow(2)))
            })
            .unwrap()
        );
        assert_eq!(rendered, [(0, 2), (1, 1)]);
        assert_eq!(work.completed.load(Relaxed), 3);
        assert_eq!(work.state.load(Relaxed), SAVING);
        let movie = std::fs::read(path).unwrap();
        assert_eq!(&movie[4..8], b"ftyp");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
