//! Full-size, straight-alpha PNG frames, encoded one at a time.
use super::{CANCELED, Options, PreparedExport, RENDERING, SAVING, SeparateFiles, Work};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::{Arc, atomic::Ordering::Relaxed};

fn encoder(file: &mut File, side: u16) -> png::Encoder<'static, BufWriter<&mut File>> {
    let side = u32::from(side);
    let mut encoder = png::Encoder::new(BufWriter::new(file), side, side);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.validate_sequence(true);
    encoder
}

fn write_frames(
    sequence: &[usize],
    work: &Work,
    mut render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
    mut write: impl FnMut(usize, &[u8]) -> Result<(), png::EncodingError>,
) -> Result<bool, String> {
    for (i, &index) in sequence.iter().enumerate() {
        if work.state.load(Relaxed) == CANCELED {
            return Ok(false);
        }
        let rgba = render(i, index)?;
        if work.state.load(Relaxed) == CANCELED {
            return Ok(false);
        }
        write(i, &rgba).map_err(|e| format!("Could not write PNG frame {}. {e}", i + 1))?;
        work.completed.store(i + 1, Relaxed);
    }
    Ok(work
        .state
        .compare_exchange(RENDERING, SAVING, Relaxed, Relaxed)
        .is_ok())
}

pub(super) fn apng(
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
    let count = u32::try_from(sequence.len()).map_err(|_| "Too many frames for APNG.")?;
    let fps = u16::try_from(options.fps)
        .ok()
        .filter(|&fps| fps > 0)
        .ok_or("Invalid APNG frame rate.")?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = reshiki::storage::temporary_in(parent, 0o666).map_err(|e| e.to_string())?;
    let mut encoder = encoder(file.as_file_mut(), options.size);
    encoder
        .set_animated(count, u32::from(!options.model.looped))
        .map_err(|e| e.to_string())?;
    encoder.set_frame_delay(1, fps).map_err(|e| e.to_string())?;
    // Every frame covers the canvas, including pixels that become transparent.
    encoder
        .set_blend_op(png::BlendOp::Source)
        .map_err(|e| e.to_string())?;
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    if !write_frames(sequence, work, render, |_, rgba| {
        writer.write_image_data(rgba)
    })? {
        return Ok(false);
    }
    writer.finish().map_err(|e| e.to_string())?;
    if work.state.load(Relaxed) == CANCELED {
        return Ok(false);
    }
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(true)
}

pub(super) fn sequence(
    files: SeparateFiles,
    options: Options,
    sequence: &[usize],
    work: Arc<Work>,
    render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> Result<Option<Arc<PreparedExport>>, String> {
    if work.state.load(Relaxed) == CANCELED {
        return Ok(None);
    }
    if files.count() != sequence.len() {
        return Err("The number of frames changed. Choose the output files again.".into());
    }
    let job = PreparedExport::separate(files, work.clone())?;
    if !write_frames(sequence, &work, render, |i, rgba| {
        let mut file = File::create(job.staged_at(i))?;
        let mut writer = encoder(&mut file, options.size).write_header()?;
        writer.write_image_data(rgba)?;
        writer.finish()
    })? {
        return Ok(None);
    }
    Ok(Some(job.ready()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apng_preserves_frame_order_delay_loop_and_straight_alpha() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.apng");
        for (looped, plays, fps) in [(true, 0, 15), (false, 1, 30)] {
            let mut options = Options {
                size: 2,
                fps,
                ..Options::default()
            };
            options.model.looped = looped;
            let work = Work::default();
            let frames = [8, 3, 8];
            let pixels = |i: usize, index: usize| [200, index as u8, 41, [255, 0, 77][i]].repeat(4);
            assert!(
                apng(&path, options, &frames, &work, |i, index| Ok(pixels(
                    i, index
                )))
                .unwrap()
            );
            assert_eq!(work.completed.load(Relaxed), frames.len());
            assert_eq!(work.state.load(Relaxed), SAVING);

            let mut reader = png::Decoder::new(File::open(&path).unwrap())
                .read_info()
                .unwrap();
            let control = reader.info().animation_control().unwrap();
            assert_eq!(control.num_frames, 3);
            assert_eq!(control.num_plays, plays);
            let mut decoded = vec![0; reader.output_buffer_size()];
            for (i, index) in frames.into_iter().enumerate() {
                let frame = reader.next_frame(&mut decoded).unwrap();
                assert_eq!((frame.width, frame.height), (2, 2));
                assert_eq!(frame.color_type, png::ColorType::Rgba);
                let control = reader.info().frame_control().unwrap();
                assert_eq!((control.delay_num, control.delay_den), (1, fps as u16));
                assert_eq!(control.blend_op, png::BlendOp::Source);
                assert_eq!(decoded, pixels(i, index));
            }
        }
    }

    #[test]
    fn apng_cancel_or_invalid_frame_preserves_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.apng");
        std::fs::write(&path, b"original").unwrap();
        let options = Options {
            size: 2,
            ..Options::default()
        };
        for cancel in [true, false] {
            let work = Work::default();
            let result = apng(&path, options, &[0, 1, 2], &work, |i, _| match i {
                0 => Ok(vec![255; 16]),
                1 => {
                    if cancel {
                        work.cancel();
                    }
                    Ok(Vec::new())
                }
                _ => panic!("unexpected frame"),
            });
            if cancel {
                assert!(!result.unwrap());
            } else {
                assert!(result.is_err());
            }
            assert_eq!(work.completed.load(Relaxed), 1);
            assert_eq!(std::fs::read(&path).unwrap(), b"original");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }
}
