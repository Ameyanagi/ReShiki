use super::{CANCELED, Options, PATH_FRAME_SECONDS, PlaybackMode, RENDERING, SAVING, Work};
use std::cmp::Ordering;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

pub(super) fn file_name(stem: &str, extension: &str) -> String {
    let mut name = String::new();
    for c in stem.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            name.push(c);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    name.truncate(name.floor_char_boundary(80));
    let name = name.trim_end_matches('-');
    format!(
        "{}.{extension}",
        if name.is_empty() { "animation" } else { name }
    )
}

pub(super) fn orbital_file_name(label: &str, extension: &str) -> String {
    file_name(&label.replace('π', "pi").replace('σ', "sigma"), extension)
}

/// Sample this path at the requested rate; encoders still play it at the movie FPS.
pub(super) fn irc_frames_at_rate(
    len: usize,
    ts_index: usize,
    mode: PlaybackMode,
    speed: f32,
    rate: usize,
) -> Vec<usize> {
    if len == 0 {
        return Vec::new();
    }
    if len == 1 {
        return vec![0; 3 * rate];
    }
    let reverse = mode == PlaybackMode::BackAndForth;
    let steps = len - 1;
    let seconds = steps as f32 * PATH_FRAME_SECONDS / speed;
    let fps = rate as f32;
    let count = if reverse {
        1 + (seconds * fps).round().clamp(1.5 * fps, 3.0 * fps) as usize
    } else {
        (seconds * fps).round().clamp(3.0 * fps, 6.0 * fps) as usize
    };
    let last = count - 1;
    // Reserve the nearest slot for the saddle, keeping both endpoints in the pass.
    let ts_frame = match ts_index {
        0 => 0,
        i if i == steps => last,
        i => ((i * last + steps / 2) / steps).clamp(1, last - 1),
    };
    let sample = |i: usize| {
        let index = (i * steps + last / 2) / last;
        match i.cmp(&ts_frame) {
            Ordering::Less => index.min(ts_index - 1),
            Ordering::Equal => ts_index,
            Ordering::Greater => index.max(ts_index + 1),
        }
    };
    let mut frames: Vec<_> = (0..count).map(sample).collect();
    if reverse {
        frames.extend((1..last).rev().map(sample));
    }
    frames
}

pub(super) fn save(
    path: &Path,
    options: Options,
    mode: PlaybackMode,
    sequence: &[usize],
    work: &Work,
    render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> Result<bool, String> {
    let Some(bytes) = encode(options, mode, sequence, work, render)? else {
        return Ok(false);
    };
    commit(path, &bytes, work)
}

pub(super) fn commit(path: &Path, bytes: &[u8], work: &Work) -> Result<bool, String> {
    // Finish the worker file only while active. The window handles publication.
    if work
        .state
        .compare_exchange(RENDERING, SAVING, Relaxed, Relaxed)
        .is_err()
    {
        return Ok(false);
    }
    crate::app::files::write(path, bytes)?;
    Ok(true)
}

fn encode(
    options: Options,
    mode: PlaybackMode,
    sequence: &[usize],
    work: &Work,
    mut render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> Result<Option<Vec<u8>>, String> {
    if sequence.is_empty() {
        return Err("There are no frames to export.".into());
    }
    let side = options.size;
    let mut encoder = gif::Encoder::new(Vec::new(), side, side, &[]).map_err(encoding_error)?;
    if mode != PlaybackMode::Once {
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .map_err(encoding_error)?;
    }
    let mut frames = super::frame_cache::FrameCache::new(sequence, options.plot);
    for (i, &index) in sequence.iter().enumerate() {
        if work.state.load(Relaxed) == CANCELED {
            return Ok(None);
        }
        // Plot readouts show the encoded frame ordinal, even for repeated geometries.
        let frame = frames.frame(i, index, || {
            let mut rgba = render(i, index)?;
            quantize(options, &mut rgba)
        })?;
        // A reused geometry still takes this slot's own delay.
        frame.delay = delay(i, options.fps);
        if work.state.load(Relaxed) == CANCELED {
            return Ok(None);
        }
        encoder.write_frame(frame).map_err(encoding_error)?;
        work.completed.store(i + 1, Relaxed);
    }
    encoder.into_inner().map(Some).map_err(encoding_error)
}

fn quantize(options: Options, rgba: &mut [u8]) -> Result<gif::Frame<'static>, String> {
    let side = options.size;
    if rgba.len() != usize::from(side).pow(2) * 4 {
        return Err("The renderer returned an incomplete frame.".into());
    }
    if options.background == super::Background::Transparent {
        for pixel in rgba.as_chunks_mut::<4>().0 {
            if pixel[3] < 128 {
                *pixel = [0; 4];
            }
        }
    }
    let mut frame = gif::Frame::from_rgba_speed(side, side, rgba, 20);
    if options.background == super::Background::Transparent {
        frame.dispose = gif::DisposalMethod::Background;
    }
    Ok(frame)
}

/// The playing time of `frames` at `fps`, in the whole centiseconds GIF
/// delays use: the running time rounds, so 15 frames at 15 fps last 1.00 s.
pub(super) fn centiseconds(frames: usize, fps: usize) -> usize {
    (200 * frames + fps) / (2 * fps)
}

/// Output frame `i`'s delay: 7, 6, 7 … at 15 fps; 3, 4, 3 … at 30 fps.
fn delay(i: usize, fps: usize) -> u16 {
    (centiseconds(i + 1, fps) - centiseconds(i, fps)) as u16
}

fn encoding_error(error: gif::EncodingError) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Options = Options {
        multi: super::super::multi::Settings::DEFAULT,
        model: super::super::model::Settings::DEFAULT,
        size: 2,
        fps: super::super::FPS,
        background: super::super::Background::Transparent,
        turntable: false,
        orbital: false,
        plot: false,
    };

    fn irc_frames(len: usize, ts_index: usize, mode: PlaybackMode, speed: f32) -> Vec<usize> {
        irc_frames_at_rate(len, ts_index, mode, speed, super::super::FPS)
    }

    fn pixels(_: usize, frame: usize) -> Result<Vec<u8>, String> {
        let opaque = if frame == 0 {
            [255, 0, 0, 255]
        } else {
            [0, 255, 0, 255]
        };
        Ok([opaque, [0; 4], opaque, [0; 4]]
            .into_iter()
            .flatten()
            .collect())
    }

    #[test]
    fn sequences_span_the_path_and_fit_three_to_six_seconds() {
        assert!(irc_frames(0, 0, PlaybackMode::Loop, 1.).is_empty());
        assert_eq!(irc_frames(1, 0, PlaybackMode::BackAndForth, 1.), [0; 60]);
        for mode in PlaybackMode::ALL {
            for (len, speed, count) in [(3, 2., 60), (51, 1., 80), (300, 0.5, 120)] {
                let sequence = irc_frames(len, len / 2, mode, speed);
                assert_eq!(
                    sequence.len(),
                    if mode == PlaybackMode::BackAndForth && len == 51 {
                        120
                    } else {
                        count
                    }
                );
                assert_eq!(sequence.first(), Some(&0));
                let end = if mode == PlaybackMode::BackAndForth {
                    sequence.len() / 2
                } else {
                    sequence.len() - 1
                };
                assert_eq!(sequence[end], len - 1);
                assert!(sequence[..=end].is_sorted());
                if mode == PlaybackMode::BackAndForth {
                    assert!(sequence[end..].is_sorted_by(|a, b| a >= b));
                    assert!(
                        sequence[end + 1..]
                            .iter()
                            .copied()
                            .eq(sequence[1..end].iter().rev().copied())
                    );
                }
            }
        }
    }

    #[test]
    fn sequences_include_the_transition_state_once_per_pass() {
        for mode in PlaybackMode::ALL {
            for (len, ts_index, count) in [(121, 60, 120), (3, 1, 60), (300, 1, 120)] {
                let sequence = irc_frames(len, ts_index, mode, 1.);
                assert_eq!(sequence.len(), count);
                assert_eq!(sequence[0], 0);
                let reverse = mode == PlaybackMode::BackAndForth;
                let end = if reverse { count / 2 } else { count - 1 };
                assert_eq!(sequence[end], len - 1);
                let (forward, backward) = sequence.split_at(end + 1);
                assert_eq!(
                    forward.iter().filter(|&&index| index == ts_index).count(),
                    1
                );
                assert_eq!(
                    backward.iter().filter(|&&index| index == ts_index).count(),
                    usize::from(reverse)
                );
            }
        }
    }

    #[test]
    fn gif_delays_add_up_to_the_advertised_time_at_every_rate() {
        for (fps, first) in [(15, [7, 6, 7]), (20, [5, 5, 5]), (30, [3, 4, 3])] {
            let options = Options { fps, ..SMALL };
            // Two seconds over two geometries: reused frames get their own delays.
            let sequence: Vec<_> = (0..2 * fps).map(|i| i % 2).collect();
            let bytes = encode(
                options,
                PlaybackMode::Loop,
                &sequence,
                &Work::default(),
                pixels,
            )
            .unwrap()
            .unwrap();
            let mut decoded = gif::DecodeOptions::new()
                .read_info(bytes.as_slice())
                .unwrap();
            let mut delays = vec![];
            while let Some(frame) = decoded.read_next_frame().unwrap() {
                delays.push(frame.delay);
            }
            assert_eq!(delays.len(), sequence.len());
            assert_eq!(delays[..3], first, "{fps} fps");
            let total: u16 = delays.iter().sum();
            assert_eq!(total, 200, "{fps} fps");
            assert_eq!(centiseconds(sequence.len(), fps), 200);
        }
    }

    #[test]
    fn names_use_the_reaction_or_molecule() {
        assert_eq!(file_name("Pent-4-enal-irc", "gif"), "pent-4-enal-irc.gif");
        assert_eq!(file_name("Water mode 2", "gif"), "water-mode-2.gif");
        assert_eq!(file_name("../../", "gif"), "animation.gif");
    }

    #[test]
    fn decoder_reads_size_count_delay_and_repeat() {
        for mode in PlaybackMode::ALL {
            let bytes = encode(SMALL, mode, &[0, 1, 0], &Work::default(), pixels)
                .unwrap()
                .unwrap();
            let mut options = gif::DecodeOptions::new();
            options.set_color_output(gif::ColorOutput::RGBA);
            let mut decoded = options.read_info(bytes.as_slice()).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (2, 2));
            let mut count = 0;
            while let Some(frame) = decoded.read_next_frame().unwrap() {
                assert_eq!(frame.delay, 5);
                assert_eq!(frame.dispose, gif::DisposalMethod::Background);
                assert_eq!(frame.buffer[7], 0);
                count += 1;
            }
            assert_eq!(count, 3);
            assert_eq!(
                decoded.repeat() == gif::Repeat::Infinite,
                mode != PlaybackMode::Once
            );
        }
    }

    #[test]
    fn a_single_saved_geometry_is_rendered_once_and_held_for_three_seconds() {
        let sequence = irc_frames(1, 0, PlaybackMode::Once, 1.);
        let mut rendered = 0;
        let bytes = encode(
            SMALL,
            PlaybackMode::Once,
            &sequence,
            &Work::default(),
            |frame, index| {
                rendered += 1;
                pixels(frame, index)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(rendered, 1);
        let mut decoded = gif::DecodeOptions::new()
            .read_info(bytes.as_slice())
            .unwrap();
        let mut duration = 0;
        while let Some(frame) = decoded.read_next_frame().unwrap() {
            duration += frame.delay;
        }
        assert_eq!(duration, 300);
    }

    #[test]
    fn returning_to_an_index_reuses_the_finished_gif_frame() {
        let mut painted = Vec::new();
        let sequence = [0, 0, 1, 2, 1, 0];
        let bytes = encode(
            SMALL,
            PlaybackMode::BackAndForth,
            &sequence,
            &Work::default(),
            |i, key| {
                painted.push(key);
                pixels(i, key)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(painted, [0, 1, 2]);
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut movie = options.read_info(bytes.as_slice()).unwrap();
        for key in sequence {
            let frame = movie.read_next_frame().unwrap().unwrap();
            assert_eq!(frame.buffer.as_ref(), pixels(0, key).unwrap());
            assert_eq!(frame.delay, 5);
        }
        assert!(movie.read_next_frame().unwrap().is_none());
    }

    #[test]
    fn cancel_stops_rendering_without_creating_or_replacing_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("water-mode-2.gif");
        for existing in [false, true] {
            if existing {
                std::fs::write(&path, b"existing").unwrap();
            }
            let work = Work::default();
            let saved = save(
                &path,
                SMALL,
                PlaybackMode::Loop,
                &[0, 1, 2],
                &work,
                |frame, i| {
                    assert!(i < 2);
                    if i == 1 {
                        assert!(work.cancel());
                    }
                    pixels(frame, i)
                },
            )
            .unwrap();
            assert!(!saved);
            assert_eq!(work.completed.load(Relaxed), 1);
            if existing {
                assert_eq!(std::fs::read(&path).unwrap(), b"existing");
            } else {
                assert!(!path.exists());
            }
        }
    }

    #[test]
    fn plotted_frames_get_distinct_ordinals_for_repeated_and_reverse_samples() {
        let sequence = [0, 1, 1, 0];
        let mut rendered = Vec::new();
        let bytes = encode(
            Options {
                plot: true,
                ..SMALL
            },
            PlaybackMode::BackAndForth,
            &sequence,
            &Work::default(),
            |frame, index| {
                rendered.push((frame, index));
                pixels(frame, index)
            },
        )
        .unwrap()
        .unwrap();
        let mut decoded = gif::DecodeOptions::new()
            .read_info(bytes.as_slice())
            .unwrap();
        let decoded_count =
            std::iter::from_fn(|| decoded.read_next_frame().unwrap().map(|_| ())).count();
        assert_eq!(decoded_count, sequence.len());
        assert!(rendered.into_iter().eq(sequence.into_iter().enumerate()));
    }
}
