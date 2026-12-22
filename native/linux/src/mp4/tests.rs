use super::*;
use ffmpeg::{Codec, discover_at, executable_in, has_encoder};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc;
use std::time::{Duration, Instant};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

// Child processes spawned by another test can momentarily inherit an open script
// writer across fork. Serialize fixture creation and exec to avoid ETXTBSY.
static FAKE_FFMPEG: std::sync::Mutex<()> = std::sync::Mutex::new(());
struct Directory(
    PathBuf,
    #[allow(dead_code)] std::sync::MutexGuard<'static, ()>,
);

impl Directory {
    fn new() -> Self {
        let guard = FAKE_FFMPEG.lock().unwrap_or_else(|e| e.into_inner());
        let path = std::env::temp_dir().join(format!(
            "reshiki-ffmpeg-{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path, guard)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn executable(&self, body: &str) -> PathBuf {
        let path = self.path("ffmpeg");
        fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    fn fake(&self, body: &str) -> Ffmpeg {
        Ffmpeg {
            executable: self.executable(body),
            codec: Codec::X264,
        }
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

fn settings(size: u16) -> Settings {
    Settings {
        size,
        fps: 20,
        per_frame: false,
        background: [255; 3],
    }
}

fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "condition did not complete promptly"
        );
        thread::sleep(POLL_INTERVAL);
    }
}

#[test]
fn parses_only_exact_video_encoder_rows() {
    let sample = "Encoders:\n V..... = Video\n A..... = Audio\n ------\n \
                  V....D libx264              libx264 H.264 / AVC\n \
                  V..... libopenh264          OpenH264 H.264\n \
                  V....D h264_vaapi           H.264 (VAAPI)\n \
                  A..... aac                  AAC\n";
    for encoder in ["libx264", "libopenh264", "h264_vaapi"] {
        assert!(has_encoder(sample, encoder));
    }
    for encoder in ["libx26", "aac", "h264_nvenc"] {
        assert!(!has_encoder(sample, encoder));
    }
    assert!(!has_encoder(
        "library configuration: --enable-libx264",
        "libx264"
    ));
    assert!(!has_encoder(" A..... libx264 bogus audio row", "libx264"));
}

#[test]
fn discovers_present_missing_and_unsupported_ffmpeg() {
    let directory = Directory::new();
    let executable = directory.executable(
        "if test \"$2\" = -encoders; then printf ' V....D libx264 H.264\\n V..... libopenh264 H.264\\n'; else case \" $* \" in *' -c:v libx264 '*) exit 0;; *) exit 1;; esac; fi",
    );
    let found = discover_at(&executable, &directory.path("no-devices")).unwrap();
    assert_eq!(found.codec, Codec::X264);
    assert!(discover_at(&directory.path("missing"), &directory.0).is_none());
    directory.executable("printf ' V..... mpeg4 MPEG-4\\n'");
    assert!(discover_at(&executable, &directory.0).is_none());
    directory.executable("if test \"$2\" = -encoders; then printf ' V..... libopenh264 H.264\\n'; else case \" $* \" in *' -c:v libopenh264 '*) exit 0;; *) exit 1;; esac; fi");
    assert_eq!(
        discover_at(&executable, &directory.0).unwrap().codec,
        Codec::OpenH264
    );
    directory.executable("printf ' V..... h264_vaapi H.264\\n'");
    assert!(discover_at(&executable, &directory.path("no-devices")).is_none());
    directory.executable("printf ' V....D libx264 H.264\\n'; exit 1");
    assert!(discover_at(&executable, &directory.0).is_none());
}

#[test]
fn advertised_but_broken_software_encoders_are_tested_and_fall_back_in_priority_order() {
    let directory = Directory::new();
    let probes = directory.path("probes");
    let executable = directory.executable(&format!(
        "if test \"$2\" = -encoders; then printf ' V....D libx264 H.264\\n V..... libopenh264 H.264\\n'; exit 0; fi\ncodec=\nprevious=\nfor argument do if test \"$previous\" = -c:v; then codec=$argument; fi; previous=$argument; done\nprintf '%s\\n' \"$codec\" >> {}\nif test \"$codec\" = libx264; then printf 'encoder cannot initialize\\n' >&2; exit 1; fi\ntest \"$codec\" = libopenh264",
        quote(&probes)
    ));
    assert_eq!(
        discover_at(&executable, &directory.path("no-devices"))
            .unwrap()
            .codec,
        Codec::OpenH264
    );
    assert_eq!(
        fs::read_to_string(&probes).unwrap(),
        "libx264\nlibopenh264\n"
    );
    directory.executable("if test \"$2\" = -encoders; then printf ' V..... libopenh264 H.264\\n'; exit 0; fi\nprintf 'This is a stub, install openh264 from Cisco\\n' >&2\nexit 1");
    assert!(discover_at(&executable, &directory.path("no-devices")).is_none());
}

#[test]
fn broken_software_falls_back_to_vaapi_probed_with_the_actual_export_options() {
    let directory = Directory::new();
    let devices = directory.path("devices");
    fs::create_dir(&devices).unwrap();
    let device = devices.join("renderD128");
    std::os::unix::fs::symlink("/dev/null", &device).unwrap();
    let probes = directory.path("probes");
    let arguments = directory.path("vaapi-arguments");
    let executable = directory.executable(&format!(
        "if test \"$2\" = -encoders; then printf ' V....D libx264 H.264\\n V..... libopenh264 H.264\\n V....D h264_vaapi H.264\\n'; exit 0; fi\ncodec=\nprevious=\nfor argument do if test \"$previous\" = -c:v; then codec=$argument; fi; previous=$argument; done\nprintf '%s\\n' \"$codec\" >> {}\nif test \"$codec\" != h264_vaapi; then printf 'broken software encoder\\n' >&2; exit 1; fi\nprintf '%s\\n' \"$@\" > {}",
        quote(&probes), quote(&arguments)
    ));
    let found = discover_at(&executable, &devices).unwrap();
    assert_eq!(found.codec, Codec::Vaapi(device));
    assert_eq!(
        fs::read_to_string(probes).unwrap(),
        "libx264\nlibopenh264\nh264_vaapi\n"
    );
    let arguments = fs::read_to_string(arguments).unwrap();
    assert!(arguments.contains("480x480"), "{arguments}");
    assert!(arguments.contains("-frames:v\n1\n"), "{arguments}");
    let export = found.command(&directory.path("actual.mp4"), settings(480).into());
    let export: Vec<_> = export
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // Negotiation, pixel upload, rate, profile and colour settings must stay
    // identical to a real export even when the command settings change later.
    for flag in [
        "-vaapi_device",
        "-vf",
        "-c:v",
        "-profile:v",
        "-b:v",
        "-color_range",
        "-colorspace",
        "-color_primaries",
        "-color_trc",
    ] {
        let pair = export.windows(2).find(|pair| pair[0] == flag).unwrap();
        assert!(
            arguments.contains(&format!("{}\n{}\n", pair[0], pair[1])),
            "{flag}: {arguments}"
        );
    }
    assert!(arguments.contains("-profile:v\nmain\n"));
    assert!(arguments.contains("-b:v\n1843200\n"));
    assert!(arguments.contains("-vf\nformat=nv12,hwupload\n"));
}

#[test]
fn a_hung_encoder_listing_is_bounded_and_its_process_is_reaped() {
    let directory = Directory::new();
    let pid = directory.path("pid");
    let executable =
        directory.executable(&format!("printf '%s' $$ > {}\nexec sleep 30", quote(&pid)));
    let started = Instant::now();
    assert!(discover_at(&executable, &directory.path("no-devices")).is_none());
    assert!(
        started.elapsed() < Duration::from_millis(3500),
        "hung listing took {:?}",
        started.elapsed()
    );
    let pid = fs::read_to_string(pid).unwrap();
    assert!(
        !PathBuf::from(format!("/proc/{pid}")).exists(),
        "probe process {pid} was not reaped"
    );
}

#[test]
fn path_search_skips_inaccessible_entries_and_keeps_an_absolute_executable() {
    let directory = Directory::new();
    let blocked = directory.path("blocked");
    let good = directory.path("good");
    fs::create_dir(&blocked).unwrap();
    fs::create_dir(&good).unwrap();
    let shadow = blocked.join("ffmpeg");
    fs::write(&shadow, "#!/bin/sh\nexit 99\n").unwrap();
    // An execute bit for somebody else does not make this owner's file executable.
    fs::set_permissions(&shadow, fs::Permissions::from_mode(0o601)).unwrap();
    let executable = good.join("ffmpeg");
    fs::write(&executable, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let paths =
        std::env::join_paths([directory.path("missing"), blocked.clone(), good.clone()]).unwrap();
    // Root may execute a file with any execute bit; exercise EACCES where it applies.
    if rustix::fs::accessat(
        rustix::fs::CWD,
        &shadow,
        rustix::fs::Access::EXEC_OK,
        rustix::fs::AtFlags::EACCESS,
    )
    .is_err()
    {
        assert_eq!(executable_in(&paths), Some(executable.clone()));
    }
    fs::set_permissions(&shadow, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(executable_in(&paths), Some(executable.clone()));
    fs::remove_file(&shadow).unwrap();
    fs::create_dir(&shadow).unwrap();
    assert_eq!(executable_in(&paths), Some(executable));
    let mut relative = PathBuf::new();
    for _ in std::env::current_dir().unwrap().ancestors().skip(1) {
        relative.push("..");
    }
    for component in good.components() {
        if let std::path::Component::Normal(name) = component {
            relative.push(name);
        }
    }
    let found = executable_in(&std::env::join_paths([relative]).unwrap()).unwrap();
    assert!(found.is_absolute());
    assert_eq!(
        fs::canonicalize(found).unwrap(),
        fs::canonicalize(good.join("ffmpeg")).unwrap()
    );
}

fn running(pid: &str) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(") ")
                .and_then(|(_, rest)| rest.chars().next())
        })
        .is_some_and(|state| state != 'Z' && state != 'X')
}

#[test]
fn an_exited_wrapper_cannot_leave_an_encoder_running_or_publish_its_partial_file() {
    let directory = Directory::new();
    let child = directory.path("child");
    let path = directory.path("wrapper.mp4");
    let ffmpeg = directory.fake(&format!(
        "for argument do output=$argument; done\nprintf partial >\"$output\"\nsleep 30 <&0 &\nprintf '%s' $! > {}\nexit 0",
        quote(&child)
    ));
    let error = encode_with(
        &ffmpeg,
        &path,
        settings(2),
        &[0],
        || false,
        |_| {},
        |_, _| {
            wait_until(|| child.exists());
            Ok(vec![255; 16])
        },
    )
    .unwrap_err();
    assert!(error.contains("subprocess"), "{error}");
    let pid = fs::read_to_string(&child).unwrap();
    wait_until(|| !running(&pid));
    assert!(!path.exists());
}

#[test]
fn a_probe_wrapper_cannot_leave_background_processes_running() {
    let directory = Directory::new();
    let child = directory.path("child");
    let executable = directory.executable(&format!(
        "sleep 30 &\nprintf '%s' $! > {}\nprintf ' V....D libx264 H.264\\n'\nexit 0",
        quote(&child)
    ));
    assert!(discover_at(&executable, &directory.path("no-devices")).is_none());
    let pid = fs::read_to_string(&child).unwrap();
    wait_until(|| !running(&pid));
}

#[test]
fn fake_success_reuses_frames_and_sends_composited_nv12_pixels() {
    let directory = Directory::new();
    let args = directory.path("arguments");
    let ffmpeg = directory.fake(&format!(
        "printf '%s\\n' \"$@\" > {}\nfor argument do output=$argument; done\ncat > \"$output\"",
        quote(&args)
    ));
    let path = directory.path("animation.mp4");
    let mut rendered = Vec::new();
    let mut complete = 0;
    assert!(
        encode_with(
            &ffmpeg,
            &path,
            settings(2),
            &[0, 1, 1, 0],
            || false,
            |n| complete = n,
            |i, index| {
                rendered.push((i, index));
                Ok(if index == 0 {
                    vec![0; 16]
                } else {
                    [0, 0, 0, 255].repeat(4)
                })
            },
        )
        .unwrap()
    );
    assert_eq!(rendered, [(0, 0), (1, 1)]);
    assert_eq!(complete, 4);
    assert_eq!(
        fs::read(&path).unwrap(),
        [
            [235, 235, 235, 235, 128, 128],
            [16, 16, 16, 16, 128, 128],
            [16, 16, 16, 16, 128, 128],
            [235, 235, 235, 235, 128, 128],
        ]
        .concat()
    );
    let args = fs::read_to_string(args).unwrap();
    assert!(args.contains("-pixel_format\nnv12\n"));
    assert!(args.contains("-pix_fmt\nyuv420p\n"));
    assert!(args.contains("-movflags\n+faststart\n"));
    assert!(args.contains("-color_trc\nbt709\n"));
}

#[test]
fn wide_frames_reach_ffmpeg_with_the_requested_dimensions_rate_and_faststart() {
    let directory = Directory::new();
    let args = directory.path("arguments");
    let ffmpeg = directory.fake(&format!(
        "printf '%s\\n' \"$@\" > {}\nfor argument do output=$argument; done\ncat > \"$output\"",
        quote(&args)
    ));
    let path = directory.path("animation.mp4");
    let video = VideoSettings {
        width: 1920,
        height: 1080,
        fps: 25,
        per_frame: false,
        background: [255; 3],
    };
    assert!(pixels(video, &[0; 4]).is_err());
    assert!(
        encode_with(
            &ffmpeg,
            &path,
            video,
            &[0],
            || false,
            |_| {},
            |_, _| Ok(vec![0; 1920 * 1080 * 4])
        )
        .unwrap()
    );
    assert_eq!(fs::metadata(path).unwrap().len(), 1920 * 1080 * 3 / 2);
    let args = fs::read_to_string(args).unwrap();
    assert!(args.contains("-video_size\n1920x1080\n-framerate\n25\n"));
    assert!(args.contains("-b:v\n8000000\n"));
    assert!(args.contains("-pix_fmt\nyuv420p\n"));
    assert!(args.contains("-movflags\n+faststart\n"));
}

#[test]
fn validation_and_existing_paths_never_launch_or_render() {
    let directory = Directory::new();
    let ffmpeg = directory.fake("exit 99");
    for size in [0, 3] {
        assert!(
            encode_with(
                &ffmpeg,
                &directory.path("bad.mp4"),
                settings(size),
                &[0],
                || false,
                |_| {},
                |_, _| panic!("invalid settings requested a frame"),
            )
            .is_err()
        );
    }
    let path = directory.path("existing.mp4");
    fs::write(&path, b"existing destination").unwrap();
    assert!(
        encode_with(
            &ffmpeg,
            &path,
            settings(2),
            &[0],
            || false,
            |_| {},
            |_, _| panic!("existing path requested a frame"),
        )
        .is_err()
    );
    assert_eq!(fs::read(path).unwrap(), b"existing destination");
}

#[test]
fn failed_ffmpeg_reports_bounded_stderr_tail_and_removes_partial_file() {
    let directory = Directory::new();
    let ffmpeg = directory.fake(
        "for argument do output=$argument; done\ncat >/dev/null\nprintf partial >\"$output\"\ni=0\nwhile test $i -lt 3000; do printf 'old diagnostic\\n' >&2; i=$((i+1)); done\nprintf 'specific encoder failure\\n' >&2\nexit 7",
    );
    let path = directory.path("failure.mp4");
    let error = encode_with(
        &ffmpeg,
        &path,
        settings(2),
        &[0],
        || false,
        |_| {},
        |_, _| Ok(vec![255; 16]),
    )
    .unwrap_err();
    assert!(error.contains("specific encoder failure"), "{error}");
    assert!(error.contains("7"), "{error}");
    assert!(error.len() < 9000, "stderr was not bounded");
    assert!(!path.exists());
}

#[test]
fn an_encoder_that_exits_before_reading_a_large_frame_reports_its_status_and_stderr() {
    let directory = Directory::new();
    let ffmpeg = directory.fake("printf 'openh264 runtime is unavailable\\n' >&2\nexit 1");
    let path = directory.path("early-exit.mp4");
    let started = Instant::now();
    let error = encode_with(
        &ffmpeg,
        &path,
        settings(512),
        &[0],
        || false,
        |_| {},
        |_, _| Ok(vec![255; 512 * 512 * 4]),
    )
    .unwrap_err();
    assert!(error.contains("Could not finish the MP4 file"), "{error}");
    assert!(error.contains("exit status: 1"), "{error}");
    assert!(error.contains("openh264 runtime is unavailable"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(!path.exists());
}

#[test]
fn cancellation_kills_ffmpeg_while_renderer_is_blocked() {
    let directory = Directory::new();
    let pid_file = directory.path("pid");
    let path = directory.path("blocked-render.mp4");
    let ffmpeg = directory.fake(&format!(
        "for argument do output=$argument; done\nprintf partial >\"$output\"\nprintf '%s' $$ > {}\nsleep 30",
        quote(&pid_file)
    ));
    let canceled = AtomicBool::new(false);
    let (entered, rendering) = mpsc::channel();
    let (release, released) = mpsc::channel();
    thread::scope(|scope| {
        let ffmpeg = &ffmpeg;
        let path = &path;
        let canceled = &canceled;
        let worker = scope.spawn(move || {
            encode_with(
                ffmpeg,
                path,
                settings(2),
                &[0],
                || canceled.load(Ordering::Acquire),
                |_| {},
                |_, _| {
                    entered.send(()).unwrap();
                    released.recv_timeout(Duration::from_secs(5)).unwrap();
                    Ok(vec![255; 16])
                },
            )
        });
        rendering.recv_timeout(Duration::from_secs(3)).unwrap();
        wait_until(|| pid_file.exists());
        let pid = fs::read_to_string(&pid_file).unwrap();
        let process = PathBuf::from(format!("/proc/{pid}"));
        let started = Instant::now();
        canceled.store(true, Ordering::Release);
        wait_until(|| !process.exists() && !path.exists());
        assert!(started.elapsed() < Duration::from_secs(2));
        release.send(()).unwrap();
        assert!(!worker.join().unwrap().unwrap());
    });
    assert!(!path.exists());
}

#[test]
fn cancellation_interrupts_pipe_backpressure_and_finalization() {
    for finalizing in [false, true] {
        let directory = Directory::new();
        let marker = directory.path("waiting");
        let path = directory.path("cancel.mp4");
        let ffmpeg = directory.fake(&format!(
            "for argument do output=$argument; done\n{}\nprintf partial >\"$output\"\nprintf ready > {}\nsleep 30",
            if finalizing { "cat >/dev/null" } else { ":" }, quote(&marker)
        ));
        let canceled = AtomicBool::new(false);
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                encode_with(
                    &ffmpeg,
                    &path,
                    settings(512),
                    &[0],
                    || canceled.load(Ordering::Acquire),
                    |_| {},
                    |_, _| Ok(vec![255; 512 * 512 * 4]),
                )
            });
            wait_until(|| marker.exists());
            let started = Instant::now();
            canceled.store(true, Ordering::Release);
            assert!(!worker.join().unwrap().unwrap());
            assert!(started.elapsed() < Duration::from_secs(2));
        });
        assert!(!path.exists());
    }
}

#[test]
fn a_render_error_removes_output_and_stops_ffmpeg() {
    let directory = Directory::new();
    let path = directory.path("render-error.mp4");
    let ffmpeg = directory
        .fake("for argument do output=$argument; done\nprintf partial >\"$output\"\nsleep 30");
    let started = Instant::now();
    let error = encode_with(
        &ffmpeg,
        &path,
        settings(2),
        &[0],
        || false,
        |_| {},
        |_, _| Err("render failed".into()),
    )
    .unwrap_err();
    assert_eq!(error, "render failed");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(!path.exists());
}
