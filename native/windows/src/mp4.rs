//! H.264 movies written with the Windows Media Foundation sink writer.
use std::path::Path;
use windows::{
    Win32::Media::MediaFoundation::*,
    core::{GUID, HSTRING},
};

#[path = "../../../src/app/gif_export/frame_cache.rs"]
mod frame_cache;
#[path = "../../../src/app/gif_export/nv12.rs"]
mod nv12;
pub use nv12::{Settings, VideoSettings};

mod fast_start;
mod foundation;
use foundation::Foundation;

fn writer(
    foundation: &Foundation,
    path: &Path,
    settings: VideoSettings,
) -> anyhow::Result<(IMFSinkWriter, u32)> {
    let sink = foundation.sink(&HSTRING::from(path.as_os_str()))?;
    // SAFETY: The sink and its negotiated media types belong to this worker.
    unsafe {
        let stream = sink.AddStream(&media_type(foundation, settings, &MFVideoFormat_H264)?)?;
        sink.SetInputMediaType(
            stream,
            &media_type(foundation, settings, &MFVideoFormat_NV12)?,
            None,
        )?;
        sink.BeginWriting()?;
        Ok((sink, stream))
    }
}

/// Negotiate the same H.264 sink as an export, before offering MP4.
pub fn available() -> bool {
    fn probe() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let foundation = Foundation::start()?;
        let _writer = writer(
            &foundation,
            &directory.path().join("probe.mp4"),
            VideoSettings {
                width: 480,
                height: 480,
                fps: 20,
                per_frame: false,
                background: [255; 3],
            },
        )?;
        Ok(())
    }
    probe().is_ok()
}

fn media_type(
    foundation: &Foundation,
    settings: VideoSettings,
    subtype: &GUID,
) -> windows::core::Result<IMFMediaType> {
    let pair = |a: u16, b: u16| u64::from(a) << 32 | u64::from(b);
    // SAFETY: Owned MF object; attribute types follow the uncompressed/H.264 contracts.
    unsafe {
        let media = foundation.media_type()?;
        media.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        media.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        media.SetUINT64(&MF_MT_FRAME_SIZE, pair(settings.width, settings.height))?;
        media.SetUINT64(&MF_MT_FRAME_RATE, pair(settings.fps, 1))?;
        media.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        media.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        media.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        media.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        media.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        media.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        if subtype == &MFVideoFormat_H264 {
            media.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            media.SetUINT32(&MF_MT_AVG_BITRATE, settings.bitrate())?;
        } else {
            media.SetUINT32(&MF_MT_DEFAULT_STRIDE, u32::from(settings.width))?;
        }
        Ok(media)
    }
}

fn pixels(
    foundation: &Foundation,
    settings: VideoSettings,
    rgba: &[u8],
) -> anyhow::Result<IMFMediaBuffer> {
    let [width, height] = settings.dimensions();
    let area = width
        .checked_mul(height)
        .ok_or_else(|| anyhow::anyhow!("MP4 frame is too large"))?;
    let length = u32::try_from(
        area.checked_add(area / 2)
            .ok_or_else(|| anyhow::anyhow!("MP4 frame is too large"))?,
    )?;
    anyhow::ensure!(
        Some(rgba.len()) == area.checked_mul(4),
        "The renderer returned an incomplete frame."
    );
    // SAFETY: We allocate exactly length bytes, hold the only lock while filling
    // them, then unlock before setting the length or handing the buffer to MF.
    unsafe {
        let buffer = foundation.buffer(length)?;
        let mut data = std::ptr::null_mut();
        buffer.Lock(&mut data, None, None)?;
        let output = std::slice::from_raw_parts_mut(data, length as usize);
        let (y, uv) = output.split_at_mut(area);
        nv12::fill_yuv(
            rgba,
            settings.background,
            [width, height],
            y,
            width,
            uv,
            width,
        );
        buffer.Unlock()?;
        buffer.SetCurrentLength(length)?;
        Ok(buffer)
    }
}

/// Encode straight-alpha RGBA frames to a temporary MP4 on a worker.
pub fn encode(
    path: &Path,
    settings: impl Into<VideoSettings>,
    sequence: &[usize],
    mut canceled: impl FnMut() -> bool,
    mut progress: impl FnMut(usize),
    mut render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> anyhow::Result<bool> {
    let settings = settings.into();
    anyhow::ensure!(
        !sequence.is_empty() && settings.valid(),
        "MP4 requires frames, positive even dimensions and a positive frame rate."
    );
    if canceled() {
        return Ok(false);
    }
    let timestamp = |i: usize| i as i64 * 10_000_000 / i64::from(settings.fps);
    // SAFETY: All COM objects are owned by this worker. The guards outlive the
    // objects, and all buffer/sample references stay live through their calls.
    unsafe {
        let foundation = Foundation::start()?;
        let (sink, stream) = writer(&foundation, path, settings)?;
        let mut frames = frame_cache::FrameCache::new(sequence, settings.per_frame);
        for (i, &index) in sequence.iter().enumerate() {
            if canceled() {
                return Ok(false);
            }
            let buffer = frames.frame(i, index, || {
                let rgba = render(i, index).map_err(anyhow::Error::msg)?;
                pixels(&foundation, settings, &rgba)
            })?;
            if canceled() {
                return Ok(false);
            }
            let sample = foundation.sample()?;
            sample.AddBuffer(&*buffer)?;
            sample.SetSampleTime(timestamp(i))?;
            sample.SetSampleDuration(timestamp(i + 1) - timestamp(i))?;
            sink.WriteSample(stream, &sample)?;
            progress(i + 1);
        }
        if canceled() {
            return Ok(false);
        }
        sink.Finalize()?;
    }
    if canceled() {
        return Ok(false);
    }
    fast_start::relocate(path, canceled)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Decode the finalized file through a fresh reader. A misplaced chunk
    // offset can leave a valid-looking index pointing into the wrong sample.
    fn check_playback(path: &Path, frames: usize, width: u32, height: u32) {
        let foundation = Foundation::start().unwrap();
        // SAFETY: This test thread owns the reader, media type and samples.
        // The synchronous reader only borrows the output pointers for the call.
        unsafe {
            let reader =
                MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None).unwrap();
            let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let nv12 = foundation.media_type().unwrap();
            nv12.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
            nv12.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).unwrap();
            reader.SetCurrentMediaType(stream, None, &nv12).unwrap();
            let mut decoded = 0;
            loop {
                let mut sample = None;
                let mut flags = 0;
                reader
                    .ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))
                    .unwrap();
                assert_eq!(flags & MF_SOURCE_READERF_ERROR.0 as u32, 0);
                if let Some(frame) = sample {
                    assert!(frame.GetTotalLength().unwrap() >= width * height * 3 / 2);
                    decoded += 1;
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
            }
            assert_eq!(decoded, frames);
        }
    }

    #[test]
    fn wide_h264_places_the_index_before_video_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wide.mp4");
        let settings = VideoSettings {
            width: 1920,
            height: 1080,
            fps: 25,
            per_frame: false,
            background: [255; 3],
        };
        assert!(
            encode(
                &path,
                settings,
                &[0; 3],
                || false,
                |_| {},
                |_, _| Ok(vec![255; 1920 * 1080 * 4])
            )
            .unwrap()
        );
        check_playback(&path, 3, 1920, 1080);
        let data = std::fs::read(&path).unwrap();
        let tag = |name: &[u8; 4]| data.windows(4).position(|word| word == name).unwrap();
        assert!(tag(b"moov") < tag(b"mdat"));
        assert!(data.windows(32).any(|entry| entry.starts_with(b"avc1")
            && entry[28..30] == settings.width.to_be_bytes()
            && entry[30..32] == settings.height.to_be_bytes()));
    }

    #[test]
    fn a_failed_sink_never_requests_a_frame() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("missing").join("movie.mp4");
        let result = encode(
            &path,
            Settings {
                size: 64,
                fps: 20,
                per_frame: false,
                background: [255; 3],
            },
            &[0],
            || false,
            |_| {},
            |_, _| panic!("rendered before negotiating H.264"),
        );
        assert!(result.is_err());
    }

    #[test]
    fn encodes_four_h264_samples_with_held_frames() {
        const SIZE: u16 = 480;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("movie.mp4");
        let mut rendered = Vec::new();
        let mut completed = 0;
        assert!(
            encode(
                &path,
                Settings {
                    size: SIZE,
                    fps: 20,
                    per_frame: false,
                    background: [22, 24, 27]
                },
                &[0, 1, 1, 0],
                || false,
                |n| completed = n,
                |i, _| {
                    rendered.push(i);
                    Ok(vec![128; usize::from(SIZE).pow(2) * 4])
                }
            )
            .unwrap()
        );
        assert_eq!((rendered, completed), (vec![0, 1], 4));
        check_playback(&path, 4, SIZE.into(), SIZE.into());
        let bytes = std::fs::read(path).unwrap();
        // Fixed-rate video has one time-to-sample entry covering all four samples.
        let word = |tag: &[u8; 4], offset: usize| {
            let at = bytes.windows(4).position(|v| v == tag).unwrap() + offset;
            u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
        };
        assert_eq!(word(b"stsz", 12), 4);
        assert_eq!(word(b"stts", 12), 4);
        let version = word(b"mdhd", 4) >> 24;
        let scale = word(b"mdhd", if version == 1 { 24 } else { 16 });
        assert_eq!(u64::from(word(b"stts", 16)) * 20, u64::from(scale));
        for tag in [b"ftyp", b"avc1", b"mdat", b"moov"] {
            assert!(bytes.windows(4).any(|bytes| bytes == tag));
        }
    }
}
