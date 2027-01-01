//! Media Foundation can accept the fast-start attribute and still put the
//! index last. Move it on the private, finalized single-track file, before
//! the caller publishes it. Only the index and one copy buffer live in RAM.
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom::Start, Write},
    path::Path,
};

fn header(reader: &mut impl Read) -> Result<([u8; 4], u64, usize)> {
    let mut size = [0; 4];
    let mut kind = [0; 4];
    reader.read_exact(&mut size)?;
    reader.read_exact(&mut kind)?;
    let (length, prefix) = match u32::from_be_bytes(size) {
        1 => {
            let mut extended = [0; 8];
            reader.read_exact(&mut extended)?;
            (u64::from_be_bytes(extended), 16)
        }
        n => (u64::from(n), 8),
    };
    ensure!(length >= prefix as u64, "Invalid MP4 box size");
    Ok((kind, length, prefix))
}

// Walk the sample table structurally. A codec description or a tag in the
// metadata can also contain the bytes "stco".
fn shift_offsets(mut boxes: &mut [u8], shift: u64) -> Result<bool> {
    let mut found = false;
    while !boxes.is_empty() {
        let (kind, length, prefix) = header(&mut &*boxes)?;
        let (current, rest) = boxes
            .split_at_mut_checked(usize::try_from(length)?)
            .context("Truncated MP4 index")?;
        boxes = rest;
        let content = &mut current[prefix..];
        match &kind {
            b"trak" | b"mdia" | b"minf" | b"stbl" => found |= shift_offsets(content, shift)?,
            b"stco" | b"co64" => {
                let (flags_count, offsets) = content
                    .split_at_mut_checked(8)
                    .context("Truncated MP4 chunk table")?;
                let count = u32::from_be_bytes(flags_count[4..].try_into()?) as usize;
                let width = if &kind == b"stco" { 4 } else { 8 };
                ensure!(
                    count > 0 && count.checked_mul(width) == Some(offsets.len()),
                    "Invalid MP4 chunk table"
                );
                for bytes in offsets.chunks_exact_mut(width) {
                    let mut offset = [0; 8];
                    offset[8 - width..].copy_from_slice(bytes);
                    let new = u64::from_be_bytes(offset)
                        .checked_add(shift)
                        .context("MP4 chunk offset overflow")?;
                    ensure!(
                        width == 8 || u32::try_from(new).is_ok(),
                        "MP4 exceeds its 32-bit chunk table"
                    );
                    bytes.copy_from_slice(&new.to_be_bytes()[8 - width..]);
                }
                found = true;
            }
            _ => {}
        }
    }
    Ok(found)
}

pub(super) fn relocate(path: &Path, mut canceled: impl FnMut() -> bool) -> Result<bool> {
    let mut file = File::options().read(true).write(true).open(path)?;
    let size = file.metadata()?.len();
    let mut start = 0;
    let mut media = None;
    let mut movie = None;
    while start < size {
        file.seek(Start(start))?;
        let (kind, length, prefix) = header(&mut file)?;
        ensure!(length <= size - start, "Truncated MP4");
        match &kind {
            b"mdat" => {
                media.get_or_insert(start);
            }
            b"moov" => movie = Some((start, length, prefix)),
            _ => {}
        }
        start += length;
    }
    let media = media.context("Missing MP4 data")?;
    let (mut start, length, prefix) = movie.context("Missing MP4 index")?;
    if start < media {
        return Ok(!canceled());
    }
    file.seek(Start(start))?;
    let mut index = vec![0; usize::try_from(length)?];
    file.read_exact(&mut index)?;
    ensure!(
        shift_offsets(&mut index[prefix..], length)?,
        "Missing MP4 chunk table"
    );

    // Move backwards to avoid overwriting samples that have yet to be read.
    let mut buffer = vec![0; (start - media).min(1024 * 1024) as usize];
    while start > media {
        if canceled() {
            return Ok(false);
        }
        let count = (start - media).min(buffer.len() as u64);
        start -= count;
        let chunk = &mut buffer[..count as usize];
        file.seek(Start(start))?;
        file.read_exact(chunk)?;
        file.seek(Start(start + length))?;
        file.write_all(chunk)?;
    }
    file.seek(Start(media))?;
    file.write_all(&index)?;
    Ok(!canceled())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn atom(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [&(data.len() as u32 + 8).to_be_bytes()[..], kind, data].concat()
    }

    #[test]
    fn moves_only_the_index_and_updates_each_chunk_even_across_copy_blocks() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("staged.mp4");
        let prefix = atom(b"ftyp", b"mp42");
        let data: Vec<u8> = (0..2_100_000).map(|i| (i % 251) as u8).collect();
        let media = [
            &1u32.to_be_bytes()[..],
            b"mdat",
            &(data.len() as u64 + 16).to_be_bytes(),
            &data,
        ]
        .concat();
        let first = prefix.len() as u64 + 16;
        let trailer = atom(b"free", b"");
        for (kind, width) in [(b"stco", 4), (b"co64", 8)] {
            let movie = |shift: u64| {
                let mut table = vec![0, 0, 0, 0, 0, 0, 0, 2];
                for offset in [first, first + 1_500_000] {
                    table.extend_from_slice(&(offset + shift).to_be_bytes()[8 - width..]);
                }
                let mut inner = [
                    atom(b"stsd", b"leave stco and co64 here"),
                    atom(kind, &table),
                ]
                .concat();
                for tag in [b"stbl", b"minf", b"mdia", b"trak", b"moov"] {
                    inner = atom(tag, &inner);
                }
                inner
            };
            let original = movie(0);
            fs::write(&path, [&prefix[..], &media, &original, &trailer].concat()).unwrap();
            let expected = [&prefix[..], &movie(original.len() as u64), &media, &trailer].concat();
            for _ in 0..2 {
                assert!(relocate(&path, || false).unwrap());
                assert!(fs::read(&path).unwrap() == expected);
            }
        }
    }
}
