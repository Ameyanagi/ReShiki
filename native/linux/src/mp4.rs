//! Optional H.264 MP4 export through a supervised FFmpeg subprocess.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex};
use std::thread;

#[path = "../../../src/app/gif_export/frame_cache.rs"]
mod frame_cache;
#[path = "../../../src/app/gif_export/nv12.rs"]
mod nv12;
pub use nv12::{Settings, VideoSettings};

mod ffmpeg;
mod process;
use ffmpeg::Ffmpeg;
use process::{POLL_INTERVAL, Process};

static FFMPEG: LazyLock<EncoderProbe> = LazyLock::new(EncoderProbe::default);

#[derive(Default)]
struct EncoderProbe {
    encoder: Mutex<Option<Ffmpeg>>,
    // Lets the UI display the last result without taking the worker's lock.
    last_result: AtomicU8,
}

impl EncoderProbe {
    const MISSING: u8 = 1;
    const AVAILABLE: u8 = 2;

    fn find(&self, discover: impl FnOnce() -> Option<Ffmpeg>) -> Option<Ffmpeg> {
        let mut encoder = self.encoder.lock().unwrap_or_else(|e| e.into_inner());
        if encoder.is_none() {
            *encoder = discover();
            self.last_result.store(
                if encoder.is_some() {
                    Self::AVAILABLE
                } else {
                    Self::MISSING
                },
                Ordering::Relaxed,
            );
        }
        encoder.clone()
    }

    fn last_available(&self) -> Option<bool> {
        match self.last_result.load(Ordering::Relaxed) {
            Self::MISSING => Some(false),
            Self::AVAILABLE => Some(true),
            _ => None,
        }
    }
}

/// Probe on a worker; only a working encoder is reused for the rest of the session.
pub fn available() -> bool {
    FFMPEG.find(ffmpeg::discover).is_some()
}

/// Read the last observation for display. A previous miss always needs a new probe.
pub fn cached_available() -> Option<bool> {
    FFMPEG.last_available()
}

/// Encode straight-alpha RGBA frames into a previously nonexistent MP4.
/// The caller replaces its final destination only after `Ok(true)`. A watchdog
/// independently polls cancellation and kills FFmpeg even while rendering,
/// writing, or MP4 finalization is blocked. Failed/canceled files are removed.
pub fn encode(
    path: &Path,
    settings: impl Into<VideoSettings>,
    sequence: &[usize],
    canceled: impl Fn() -> bool + Sync,
    progress: impl FnMut(usize),
    render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> Result<bool, String> {
    if canceled() {
        return Ok(false);
    }
    let ffmpeg = FFMPEG.find(ffmpeg::discover).ok_or(
        "MP4 export requires FFmpeg with an H.264 encoder (libx264, libopenh264, or a usable VAAPI device).",
    )?;
    encode_with(
        &ffmpeg, path, settings, sequence, canceled, progress, render,
    )
}

fn encode_with(
    ffmpeg: &Ffmpeg,
    path: &Path,
    settings: impl Into<VideoSettings>,
    sequence: &[usize],
    canceled: impl Fn() -> bool + Sync,
    mut progress: impl FnMut(usize),
    mut render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> Result<bool, String> {
    if canceled() {
        return Ok(false);
    }
    let settings = settings.into();
    if sequence.is_empty() || !settings.valid() {
        return Err(
            "MP4 requires frames, positive even dimensions and a positive frame rate.".into(),
        );
    }
    if path.try_exists().map_err(|e| e.to_string())? {
        return Err("The temporary MP4 path already exists.".into());
    }
    let mut output = Output {
        path: path.to_owned(),
        keep: false,
    };
    let mut command = ffmpeg.command(path, settings);
    command.stdin(Stdio::piped()).stdout(Stdio::null());
    let mut process = Process::spawn(&mut command)?;
    let mut stdin = process.take_stdin()?;
    let abort = AtomicBool::new(false);
    let result = thread::scope(|scope| {
        let monitor = scope.spawn(|| {
            loop {
                if canceled() || abort.load(Ordering::Acquire) {
                    process.terminate();
                    let _ = std::fs::remove_file(path);
                    return Ok(None);
                }
                if let Some(exit) = process.poll()? {
                    return Ok::<_, String>(Some(exit));
                }
                thread::sleep(POLL_INTERVAL);
            }
        });

        // A render error or panic must wake the supervisor even if FFmpeg is
        // blocked in finalization. Closing stdin normally lets it finish the MP4.
        let stop_on_error = AbortOnDrop(&abort);
        let mut cache = frame_cache::FrameCache::new(sequence, settings.per_frame);
        let mut written = 0;
        let mut write_error = None;
        for (i, &key) in sequence.iter().enumerate() {
            if canceled() || monitor.is_finished() {
                break;
            }
            let bytes = cache.frame(i, key, || pixels(settings, &render(i, key)?))?;
            if canceled() {
                break;
            }
            if let Err(error) = stdin.write_all(bytes) {
                write_error = Some(error);
                break;
            }
            written += 1;
            progress(written);
        }
        drop(stdin);
        let exit = monitor
            .join()
            .map_err(|_| "The FFmpeg supervisor stopped unexpectedly.")??;
        drop(stop_on_error);
        if canceled() {
            return Ok(false);
        }
        let Some(exit) = exit else {
            return Ok(false);
        };
        if !exit.status.success() {
            return Err(exit.error("Could not finish the MP4 file"));
        }
        if let Some(error) = write_error {
            return Err(exit.error(&format!("Could not write an MP4 frame: {error}")));
        }
        if written != sequence.len() {
            return Err(exit.error("FFmpeg stopped before all MP4 frames were written"));
        }
        Ok(true)
    });
    if matches!(result, Ok(true)) {
        output.keep = true;
    }
    result
}

/// Composite straight alpha and match the other native encoders' BT.709 NV12.
fn pixels(settings: VideoSettings, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let [width, height] = settings.dimensions();
    let area = width.checked_mul(height).ok_or("MP4 frame is too large.")?;
    if Some(rgba.len()) != area.checked_mul(4) {
        return Err("The renderer returned an incomplete frame.".into());
    }
    let length = area
        .checked_add(area / 2)
        .ok_or("MP4 frame is too large.")?;
    let mut pixels = vec![0; length];
    let (y, uv) = pixels.split_at_mut(area);
    nv12::fill_yuv(
        rgba,
        settings.background,
        [width, height],
        y,
        width,
        uv,
        width,
    );
    Ok(pixels)
}

struct AbortOnDrop<'a>(&'a AtomicBool);

impl Drop for AbortOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct Output {
    path: PathBuf,
    keep: bool,
}

impl Drop for Output {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn a_later_install_is_found_and_a_working_encoder_is_probed_only_once() {
        let probe = EncoderProbe::default();
        assert_eq!(probe.last_available(), None);
        assert!(probe.find(|| None).is_none());
        assert_eq!(probe.last_available(), Some(false));
        assert!(
            probe
                .find(|| Some(Ffmpeg {
                    executable: PathBuf::from("/test/ffmpeg"),
                    codec: ffmpeg::Codec::X264
                }))
                .is_some()
        );
        assert_eq!(probe.last_available(), Some(true));
        assert!(
            probe
                .find(|| panic!("a working encoder was already found"))
                .is_some()
        );
    }
}
