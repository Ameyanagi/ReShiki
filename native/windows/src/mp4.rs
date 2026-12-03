//! H.264 movies written with the Windows Media Foundation sink writer.
use std::path::Path;
use windows::{
    Win32::{Media::MediaFoundation::*, System::Com::*},
    core::{GUID, HSTRING},
};

#[path = "../../../src/app/gif_export/nv12.rs"]
mod nv12;
pub use nv12::Settings;

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Created after successful CoInitializeEx on this worker.
        unsafe { CoUninitialize() };
    }
}

struct Foundation;
impl Drop for Foundation {
    fn drop(&mut self) {
        // SAFETY: Balanced with MFStartup after releasing the writer and samples.
        unsafe {
            let _ = MFShutdown();
        }
    }
}

fn media_type(settings: Settings, subtype: &GUID) -> windows::core::Result<IMFMediaType> {
    let pair = |a: u16, b: u16| u64::from(a) << 32 | u64::from(b);
    // SAFETY: Owned MF object; attribute types follow the uncompressed/H.264 contracts.
    unsafe {
        let media = MFCreateMediaType()?;
        media.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        media.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        media.SetUINT64(&MF_MT_FRAME_SIZE, pair(settings.size, settings.size))?;
        media.SetUINT64(&MF_MT_FRAME_RATE, pair(settings.fps, 1))?;
        media.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        media.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        media.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        media.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        media.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        media.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        if subtype == &MFVideoFormat_H264 {
            media.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            let rate = (u64::from(settings.size).pow(2) * 8).clamp(1_000_000, u64::from(u32::MAX));
            media.SetUINT32(&MF_MT_AVG_BITRATE, rate as u32)?;
        } else {
            media.SetUINT32(&MF_MT_DEFAULT_STRIDE, u32::from(settings.size))?;
        }
        Ok(media)
    }
}

fn pixels(settings: Settings, rgba: &[u8]) -> anyhow::Result<IMFMediaBuffer> {
    let side = usize::from(settings.size);
    let area = side
        .checked_mul(side)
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
        let buffer = MFCreateMemoryBuffer(length)?;
        let mut data = std::ptr::null_mut();
        buffer.Lock(&mut data, None, None)?;
        let output = std::slice::from_raw_parts_mut(data, length as usize);
        let (y, uv) = output.split_at_mut(area);
        nv12::fill_yuv(rgba, settings.background, side, y, side, uv, side);
        buffer.Unlock()?;
        buffer.SetCurrentLength(length)?;
        Ok(buffer)
    }
}

/// Encode square, straight-alpha RGBA frames to a temporary MP4 on a worker.
pub fn encode(
    path: &Path,
    settings: Settings,
    sequence: &[usize],
    mut canceled: impl FnMut() -> bool,
    mut progress: impl FnMut(usize),
    mut render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> anyhow::Result<bool> {
    anyhow::ensure!(
        !sequence.is_empty()
            && settings.size > 0
            && settings.size.is_multiple_of(2)
            && settings.fps > 0,
        "MP4 requires frames, a positive even size and a positive frame rate."
    );
    if canceled() {
        return Ok(false);
    }
    let timestamp = |i: usize| i as i64 * 10_000_000 / i64::from(settings.fps);
    // SAFETY: All COM objects are owned by this worker. The guards outlive the
    // objects, and all buffer/sample references stay live through their calls.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _apartment = Apartment;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let _foundation = Foundation;
        let mut writer = None;
        let mut previous = None;
        for (i, &index) in sequence.iter().enumerate() {
            if canceled() {
                return Ok(false);
            }
            if settings.per_frame || previous.as_ref().is_none_or(|(last, _)| *last != index) {
                let rgba = render(i, index).map_err(anyhow::Error::msg)?;
                if canceled() {
                    return Ok(false);
                }
                previous = Some((index, pixels(settings, &rgba)?));
            }
            if writer.is_none() {
                let sink = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, None)?;
                let stream = sink.AddStream(&media_type(settings, &MFVideoFormat_H264)?)?;
                sink.SetInputMediaType(stream, &media_type(settings, &MFVideoFormat_NV12)?, None)?;
                sink.BeginWriting()?;
                writer = Some((sink, stream));
            }
            if let (Some((sink, stream)), Some((_, buffer))) = (&writer, &previous) {
                let sample = MFCreateSample()?;
                sample.AddBuffer(buffer)?;
                sample.SetSampleTime(timestamp(i))?;
                sample.SetSampleDuration(timestamp(i + 1) - timestamp(i))?;
                sink.WriteSample(*stream, &sample)?;
            }
            progress(i + 1);
        }
        if canceled() {
            return Ok(false);
        }
        if let Some((sink, _)) = writer {
            sink.Finalize()?;
        }
    }
    Ok(!canceled())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encodes_four_h264_samples_with_held_frames() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("movie.mp4");
        let mut rendered = Vec::new();
        let mut completed = 0;
        assert!(
            encode(
                &path,
                Settings {
                    size: 64,
                    fps: 20,
                    per_frame: false,
                    background: [22, 24, 27]
                },
                &[0, 0, 1, 1],
                || false,
                |n| completed = n,
                |i, _| {
                    rendered.push(i);
                    Ok(vec![128; 64 * 64 * 4])
                }
            )
            .unwrap()
        );
        assert_eq!((rendered, completed), (vec![0, 2], 4));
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
