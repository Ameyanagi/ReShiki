//! Optional FFmpeg discovery, codec negotiation, and H.264 command settings.
use rustix::fs::{Access, AtFlags, CWD, accessat};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::Settings;
use super::process::bounded;

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const PROBE_SETTINGS: Settings = Settings {
    size: 480,
    fps: 20,
    per_frame: false,
    background: [0; 3],
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Codec {
    X264,
    OpenH264,
    Vaapi(PathBuf),
}

impl Codec {
    fn name(&self) -> &str {
        match self {
            Self::X264 => "libx264",
            Self::OpenH264 => "libopenh264",
            Self::Vaapi(_) => "h264_vaapi",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Ffmpeg {
    pub executable: PathBuf,
    pub codec: Codec,
}

pub(super) fn discover() -> Option<Ffmpeg> {
    let executable = executable_in(&std::env::var_os("PATH")?)?;
    discover_at(&executable, &PathBuf::from("/dev/dri"))
}

pub(super) fn executable_in(paths: &OsStr) -> Option<PathBuf> {
    let current = std::env::current_dir().ok()?;
    std::env::split_paths(paths)
        // Preserve symlinks and wrapper names, but anchor relative/empty PATH
        // entries so the cached executable cannot change with the working directory.
        .map(|directory| current.join(directory).join("ffmpeg"))
        .find(|path| {
            fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
                && accessat(CWD, path, Access::EXEC_OK, AtFlags::EACCESS).is_ok()
        })
}

pub(super) fn discover_at(executable: &Path, devices: &Path) -> Option<Ffmpeg> {
    let exit = bounded(
        Command::new(executable).args(["-hide_banner", "-encoders"]),
        PROBE_TIMEOUT,
    )
    .ok()?;
    if !exit.status.success() {
        return None;
    }
    let listing = String::from_utf8_lossy(&exit.stdout);
    // An advertised encoder can still be a distro stub or fail at runtime.
    // Negotiate a real frame before choosing it, then try the next candidate.
    for codec in [Codec::X264, Codec::OpenH264] {
        if has_encoder(&listing, codec.name()) {
            let ffmpeg = Ffmpeg {
                executable: executable.to_owned(),
                codec,
            };
            if ffmpeg.test_encode() {
                return Some(ffmpeg);
            }
        }
    }
    if !has_encoder(&listing, "h264_vaapi") {
        return None;
    }
    Some(Ffmpeg {
        executable: executable.to_owned(),
        codec: Codec::Vaapi(vaapi_device(executable, devices)?),
    })
}

pub(super) fn has_encoder(listing: &str, name: &str) -> bool {
    listing.lines().any(|line| {
        let mut words = line.split_whitespace();
        let Some(flags) = words.next() else {
            return false;
        };
        flags.len() == 6 && flags.starts_with('V') && words.next() == Some(name)
    })
}

fn vaapi_device(executable: &Path, directory: &Path) -> Option<PathBuf> {
    let mut devices: Vec<_> = fs::read_dir(directory)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
        .map(|entry| entry.path())
        .collect();
    devices.sort();
    // Do not multiply the probe deadline by an unbounded directory listing.
    devices.into_iter().take(8).find(|device| {
        if !fs::metadata(device).is_ok_and(|m| m.file_type().is_char_device())
            || OpenOptions::new()
                .read(true)
                .write(true)
                .open(device)
                .is_err()
        {
            return false;
        }
        Ffmpeg {
            executable: executable.to_owned(),
            codec: Codec::Vaapi(device.to_owned()),
        }
        .test_encode()
    })
}

impl Ffmpeg {
    pub fn command(&self, path: &Path, settings: Settings) -> Command {
        let mut command = self.base_command();
        command
            .args(["-f", "rawvideo", "-pixel_format", "nv12", "-video_size"])
            .arg(format!("{0}x{0}", settings.size))
            .arg("-framerate")
            .arg(settings.fps.to_string())
            .args(["-i", "pipe:0", "-an"]);
        self.codec_options(&mut command, settings);
        command
            .args(["-movflags", "+faststart", "-f", "mp4"])
            .arg(path);
        command
    }

    fn base_command(&self) -> Command {
        let mut command = Command::new(&self.executable);
        command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-n"]);
        if let Codec::Vaapi(device) = &self.codec {
            command.arg("-vaapi_device").arg(device);
        }
        command
    }

    fn test_encode(&self) -> bool {
        let mut command = self.base_command();
        command
            .args(["-f", "lavfi", "-i"])
            .arg(format!(
                "color=c=black:s={0}x{0}:r={1},format=nv12",
                PROBE_SETTINGS.size, PROBE_SETTINGS.fps
            ))
            .args(["-frames:v", "1", "-an"]);
        // Test the offered minimum size with the actual upload/pixel path,
        // encoder, profile, bitrate and colour metadata used by exports.
        self.codec_options(&mut command, PROBE_SETTINGS);
        command.args(["-f", "null", "-"]);
        bounded(&mut command, PROBE_TIMEOUT).is_ok_and(|exit| exit.status.success())
    }

    fn codec_options(&self, command: &mut Command, settings: Settings) {
        if matches!(&self.codec, Codec::Vaapi(_)) {
            // VAAPI accepts the shared NV12 frames as 4:2:0 hardware surfaces.
            command.args(["-vf", "format=nv12,hwupload"]);
        } else {
            command.args(["-pix_fmt", "yuv420p"]);
        }
        command.args(["-c:v", self.codec.name()]);
        if self.codec == Codec::X264 {
            command.args(["-preset", "medium"]);
        }
        if self.codec != Codec::OpenH264 {
            command.args(["-profile:v", "main"]);
        }
        command
            .arg("-b:v")
            .arg(
                (u64::from(settings.size).pow(2) * 8)
                    .max(1_000_000)
                    .to_string(),
            )
            .args([
                "-color_range",
                "tv",
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
            ]);
    }
}
