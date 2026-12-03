//! Optional H.264 MP4 export through a supervised FFmpeg subprocess.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

#[path = "../../../src/app/gif_export/frame_cache.rs"]
mod frame_cache;
#[path = "../../../src/app/gif_export/nv12.rs"]
mod nv12;
pub use nv12::Settings;

mod ffmpeg;
mod process;
use ffmpeg::Ffmpeg;
use process::{POLL_INTERVAL, Process};

static FFMPEG: OnceLock<Option<Ffmpeg>> = OnceLock::new();

/// Probe FFmpeg on a worker thread. The result is cached for this app session.
pub fn available() -> bool {
    FFMPEG.get_or_init(ffmpeg::discover).is_some()
}

/// Read the session cache without starting or waiting for a capability probe.
pub fn cached_available() -> Option<bool> {
    FFMPEG.get().map(Option::is_some)
}

/// Encode square straight-alpha RGBA frames into a previously nonexistent MP4.
/// The caller replaces its final destination only after `Ok(true)`. A watchdog
/// independently polls cancellation and kills FFmpeg even while rendering,
/// writing, or MP4 finalization is blocked. Failed/canceled files are removed.
pub fn encode(
    path: &Path,
    settings: Settings,
    sequence: &[usize],
    canceled: impl Fn() -> bool + Sync,
    progress: impl FnMut(usize),
    render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> Result<bool, String> {
    if canceled() {
        return Ok(false);
    }
    let ffmpeg = FFMPEG.get_or_init(ffmpeg::discover).as_ref().ok_or(
        "MP4 export requires FFmpeg with an H.264 encoder (libx264, libopenh264, or a usable VAAPI device).",
    )?;
    encode_with(ffmpeg, path, settings, sequence, canceled, progress, render)
}

fn encode_with(
    ffmpeg: &Ffmpeg,
    path: &Path,
    settings: Settings,
    sequence: &[usize],
    canceled: impl Fn() -> bool + Sync,
    mut progress: impl FnMut(usize),
    mut render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> Result<bool, String> {
    if canceled() {
        return Ok(false);
    }
    if sequence.is_empty()
        || settings.size == 0
        || !settings.size.is_multiple_of(2)
        || settings.fps == 0
    {
        return Err("MP4 requires frames, a positive even size and a positive frame rate.".into());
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
fn pixels(settings: Settings, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let side = usize::from(settings.size);
    let area = side.checked_mul(side).ok_or("MP4 frame is too large.")?;
    if Some(rgba.len()) != area.checked_mul(4) {
        return Err("The renderer returned an incomplete frame.".into());
    }
    let length = area
        .checked_add(area / 2)
        .ok_or("MP4 frame is too large.")?;
    let mut pixels = vec![0; length];
    let (y, uv) = pixels.split_at_mut(area);
    nv12::fill_yuv(rgba, settings.background, side, y, side, uv, side);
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
