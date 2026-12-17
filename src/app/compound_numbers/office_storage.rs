//! In-memory editing of ReShiki's OLE compound file. Inspect binary headers
//! only. Never activate a server or play a metafile from an Office document.
use cfb::CompoundFile;
use std::borrow::Cow;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};

const CLSID: u128 = 0x3bac2b7e_73a2_4f3a_9ce7_5e9b438c59b4;
const LIMIT: usize = 64 << 20;
const DRAWING: &str = "ReShiki.Drawing";
const PREVIEW: &str = "ReShiki.Preview";
const METAFILE: &str = "ReShiki.Metafile";
const PRES: &str = "\x02OlePres000";
const BAD_CACHE: &str = "Unsupported or malformed ReShiki OLE presentation cache";
const BAD_WMF: &str = "Invalid Office WMF preview";

fn storage_error(e: std::io::Error) -> String {
    format!("Cannot process the embedded ReShiki object: {e}")
}

fn open<B: AsRef<[u8]>>(bytes: B) -> Result<CompoundFile<Cursor<B>>, String> {
    let len = bytes.as_ref().len();
    if len > LIMIT {
        return Err("Office compound file exceeds 64 MB".into());
    }
    let cfb = CompoundFile::open_strict(Cursor::new(bytes)).map_err(storage_error)?;
    if cfb.root_entry().clsid().as_u128() != CLSID {
        return Err("This Office object is not a ReShiki drawing".into());
    }
    // Bound the total before copying any streams, including unrelated ones.
    let mut remaining = len as u64;
    for entry in cfb.walk() {
        if entry.path().as_os_str().len() > 1024 {
            return Err("Excessive nesting in Office object".into());
        }
        if !entry.is_stream() {
            continue;
        }
        remaining = remaining
            .checked_sub(entry.len())
            .ok_or("Invalid Office stream lengths")?;
    }
    if !cfb.is_stream(DRAWING) {
        return Err("Missing ReShiki.Drawing stream".into());
    }
    Ok(cfb)
}

fn dword(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

// MS-EMF §2.2.9. ReShiki records a zero origin and a frame in 0.01 mm.
// Match the Windows recorder's range of 0.1–2880 points.
fn frame(prefix: &[u8]) -> Option<[u32; 2]> {
    let size = [dword(prefix, 32)?, dword(prefix, 36)?];
    (dword(prefix, 0)? == 1
        && dword(prefix, 4)? >= 88
        && dword(prefix, 24)? == 0
        && dword(prefix, 28)? == 0
        && dword(prefix, 40)? == 0x464d4520
        && size.iter().all(|v| (4..=101_600).contains(v)))
    .then_some(size)
}

pub(super) fn unpack(bytes: &[u8]) -> Result<(Vec<u8>, Option<[f32; 2]>), String> {
    let mut file = open(bytes)?;
    // Reject the entire package before any drawing can reserve a label.
    presentation(&mut file)?;
    let mut drawing = file.open_stream(DRAWING).map_err(storage_error)?;
    let mut native = vec![0; drawing.len() as usize];
    drawing.read_exact(&mut native).map_err(storage_error)?;
    // The caller validates the native version and complete Document schema.
    if !std::str::from_utf8(&native).is_ok_and(|s| s.trim_start().starts_with('{')) {
        return Err("Expected a UTF-8 ReShiki drawing".into());
    }
    Ok((
        native,
        stored_frame(&mut file)?.map(|xy| xy.map(|v| v as f32 * 72. / 2540.)),
    ))
}

fn stored_frame<B: AsRef<[u8]>>(
    file: &mut CompoundFile<Cursor<B>>,
) -> Result<Option<[u32; 2]>, String> {
    let mut prefix = [0; 44];
    if file.is_stream(METAFILE) {
        let mut emf = file.open_stream(METAFILE).map_err(storage_error)?;
        if emf.len() >= prefix.len() as u64 {
            emf.read_exact(&mut prefix).map_err(storage_error)?;
        }
    }
    Ok(frame(&prefix))
}

// OlePres stores the bare Windows metafile, without a 22-byte placeable
// header. The WMF META_HEADER expresses lengths in 16-bit words.
fn bare_wmf(wmf: &[u8]) -> Result<&[u8], String> {
    let wmf = if dword(wmf, 0) == Some(0x9ac6cdd7) {
        wmf.get(22..).ok_or(BAD_WMF)?
    } else {
        wmf
    };
    if wmf.len() < 24
        || !wmf.len().is_multiple_of(2)
        || !matches!(dword(wmf, 0), Some(0x00090001 | 0x00090002))
        || dword(wmf, 6) != Some((wmf.len() / 2) as u32)
    {
        return Err(BAD_WMF.into());
    }
    Ok(wmf)
}

fn word_sum(data: &[u8]) -> u16 {
    data.as_chunks::<2>().0.iter().fold(0u16, |sum, &word| {
        sum.wrapping_add(u16::from_le_bytes(word))
    })
}

// MS-WMF §2.3.6.25. Windows CreateDataCache advertises CF_ENHMETAFILE
// but writes the EMF inside WMFC comments preceding ordinary WMF records.
fn enhanced_wmf<'a>(wmf: &'a [u8], emf: &[u8]) -> Result<Cow<'a, [u8]>, String> {
    let (header, records) = wmf.split_first_chunk::<18>().ok_or(BAD_WMF)?;
    const ESCAPE: u32 = 0x000f0626;
    const WMFC: u32 = 0x43464d57;
    const CHUNK: usize = 8192;
    let comment = |b: &[u8]| dword(b, 4) == Some(ESCAPE) && dword(b, 10) == Some(WMFC);
    if comment(records) {
        // GetWinMetaFileBits already emits these on Windows. Verify the
        // contiguous chunks describe this EMF before reusing them verbatim.
        let mut rest = records;
        let mut pending = emf;
        let count = dword(rest, 28).ok_or(BAD_WMF)?;
        for _ in 0..count {
            let size = dword(rest, 32).ok_or(BAD_WMF)? as usize;
            if !comment(rest)
                || !(1..=CHUNK).contains(&size)
                || dword(rest, 0) != Some(((44 + size) / 2) as u32)
                || dword(rest, 8).map(|v| v as u16) != Some((34 + size) as u16)
                || dword(rest, 14) != Some(1)
                || dword(rest, 18) != Some(0x10000)
                || dword(rest, 28) != Some(count)
                || dword(rest, 40) != Some(emf.len() as u32)
            {
                return Err(BAD_WMF.into());
            }
            let chunk = rest.get(44..44 + size).ok_or(BAD_WMF)?;
            pending = pending
                .strip_prefix(chunk)
                .ok_or("Office WMF and EMF previews disagree")?;
            if dword(rest, 36) != Some(pending.len() as u32) {
                return Err(BAD_WMF.into());
            }
            rest = rest.get(44 + size..).ok_or(BAD_WMF)?;
        }
        if !pending.is_empty() || comment(rest) || word_sum(wmf) != 0 {
            return Err(BAD_WMF.into());
        }
        return Ok(Cow::Borrowed(wmf));
    }
    let count = emf.len().div_ceil(CHUNK);
    let len = wmf.len() + emf.len() + count * 44;
    if len > LIMIT {
        return Err("Office presentation exceeds 64 MB".into());
    }
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(header);
    out.get_mut(6..10)
        .ok_or(BAD_WMF)?
        .copy_from_slice(&((len / 2) as u32).to_le_bytes());
    let max_words = dword(header, 12)
        .ok_or(BAD_WMF)?
        .max(((44 + emf.len().min(CHUNK)) / 2) as u32);
    out.get_mut(12..16)
        .ok_or(BAD_WMF)?
        .copy_from_slice(&max_words.to_le_bytes());
    let mut remaining = emf.len();
    for chunk in emf.chunks(CHUNK) {
        remaining -= chunk.len();
        let size = chunk.len() as u32;
        for value in [(44 + size) / 2, ESCAPE] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&((34 + size) as u16).to_le_bytes());
        for value in [WMFC, 1, 0x10000] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
        for value in [0, count as u32, size, remaining as u32, emf.len() as u32] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(records);
    // Match GetWinMetaFileBits: the little-endian WORD sum of the entire
    // bare WMF is zero, with the correction in the first WMFC record.
    let checksum = word_sum(&out).wrapping_neg();
    out.get_mut(40..42)
        .ok_or(BAD_WMF)?
        .copy_from_slice(&checksum.to_le_bytes());
    Ok(Cow::Owned(out))
}

enum CacheKind {
    EnhancedWmf,
    Emf,
    Wmf,
}

struct Presentation {
    header: [u8; 40],
    kind: CacheKind,
    tail: Vec<u8>,
}

// Decode the same supported presentation from a borrowed input or a
// writable copy. The old image itself never needs to be read or played.
fn presentation<B: AsRef<[u8]>>(
    file: &mut CompoundFile<Cursor<B>>,
) -> Result<Presentation, String> {
    if file.read_root_storage().any(|entry| {
        entry.name().to_ascii_lowercase().starts_with("\x02olepres")
            && !entry.name().eq_ignore_ascii_case(PRES)
    }) {
        return Err("Multiple OLE presentation caches are unsupported".into());
    }
    let mut cache = file
        .open_stream(PRES)
        .map_err(|_| "Missing ReShiki OLE presentation cache")?;
    let mut header = [0; 40];
    cache.read_exact(&mut header).map_err(storage_error)?;
    if dword(&header, 0) != Some(u32::MAX)
        || dword(&header, 8) != Some(4)
        || dword(&header, 12) != Some(1)
        || dword(&header, 16) != Some(u32::MAX)
    {
        return Err(BAD_CACHE.into());
    }
    let format = dword(&header, 4).ok_or(BAD_CACHE)?;
    let old_len = dword(&header, 36).ok_or(BAD_CACHE)? as u64;
    let tail_len = cache.len().checked_sub(40 + old_len).ok_or(BAD_CACHE)?;
    if old_len < 18 || tail_len > 26 {
        return Err(BAD_CACHE.into());
    }
    let mut old = [0; 18];
    cache.read_exact(&mut old).map_err(storage_error)?;
    cache
        .seek(SeekFrom::Start(40 + old_len))
        .map_err(storage_error)?;
    let mut tail = vec![0; tail_len as usize];
    cache.read_exact(&mut tail).map_err(storage_error)?;
    // CF_METAFILEPICT may have 18 reserved bytes. Only an absent or
    // empty table of contents can be retained without relocating entries.
    let toc = if format == 3 && !tail.is_empty() {
        tail.get(18..).ok_or(BAD_CACHE)?
    } else {
        &tail
    };
    if !toc.is_empty() && toc != b"NANI\0\0\0\0" {
        return Err(BAD_CACHE.into());
    }
    let is_wmf = matches!(dword(&old, 0), Some(0x00090001 | 0x00090002))
        && dword(&old, 6).map(|v| u64::from(v) * 2) == Some(old_len);
    let kind = match format {
        14 if is_wmf => CacheKind::EnhancedWmf,
        14 if dword(&old, 0) == Some(1) && old_len >= 88 => CacheKind::Emf,
        3 if is_wmf => CacheKind::Wmf,
        _ => return Err(BAD_CACHE.into()),
    };
    Ok(Presentation { header, kind, tail })
}

// Replace one content presentation (MS-OLEDS §2.3.4). Keep both its own
// extents and the EMF frame. These differ in files generated by Windows.
pub(super) fn repack(
    original: &[u8],
    native: &[u8],
    png: &[u8],
    emf: &[u8],
    wmf: &[u8],
) -> Result<Vec<u8>, String> {
    if [original, native, png, emf, wmf]
        .iter()
        .any(|data| data.len() > LIMIT)
    {
        return Err("Office object or preview exceeds 64 MB".into());
    }
    if !std::str::from_utf8(native).is_ok_and(|s| s.trim_start().starts_with('{'))
        || !png.starts_with(b"\x89PNG\r\n\x1a\n")
        || emf.len() < 88
        || !emf.len().is_multiple_of(4)
        || dword(emf, 48) != Some(emf.len() as u32)
    {
        return Err("Invalid replacement Office drawing or preview".into());
    }
    let size = frame(emf).ok_or("Invalid EMF frame")?;
    // Only ever mutate private bytes. Compact after edits to avoid retaining
    // discarded stream data in free sectors of the new embedded object.
    let mut file = open(original.to_vec())?;
    if stored_frame(&mut file)?.is_some_and(|old| old != size) {
        return Err("New Office preview would change the drawing's original frame".into());
    }
    let Presentation {
        mut header,
        kind,
        tail,
    } = presentation(&mut file)?;
    let data = match kind {
        CacheKind::EnhancedWmf => enhanced_wmf(bare_wmf(wmf)?, emf)?,
        CacheKind::Emf => Cow::Borrowed(emf),
        CacheKind::Wmf => Cow::Borrowed(bare_wmf(wmf)?),
    };
    header
        .get_mut(36..)
        .ok_or(BAD_CACHE)?
        .copy_from_slice(&(data.len() as u32).to_le_bytes());
    let streams: [(&str, &[&[u8]]); 4] = [
        (DRAWING, &[native]),
        (PREVIEW, &[png]),
        (METAFILE, &[emf]),
        (PRES, &[&header, &data, &tail]),
    ];
    let retained: usize = file
        .walk()
        .filter(|e| {
            let replaced = e.path().parent() == Some(std::path::Path::new("/"))
                && streams
                    .iter()
                    .any(|(name, _)| e.name().eq_ignore_ascii_case(name));
            e.is_stream() && !replaced
        })
        .map(|e| e.len() as usize)
        .sum();
    let updated: usize = streams
        .iter()
        .flat_map(|(_, parts)| *parts)
        .map(|part| part.len())
        .sum();
    if retained + updated > LIMIT {
        return Err("Updated Office object exceeds 64 MB".into());
    }
    for (name, parts) in streams {
        let mut stream = file.create_stream(name).map_err(storage_error)?;
        for part in parts {
            stream.write_all(part).map_err(storage_error)?;
        }
        stream.flush().map_err(storage_error)?;
    }
    file.flush().map_err(storage_error)?;
    let copy = file
        .copy_to(Cursor::new(Vec::new()))
        .map_err(storage_error)?;
    let bytes = copy.into_inner().into_inner();
    if bytes.len() > LIMIT {
        return Err("Updated Office object exceeds 64 MB".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cfb::Version;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnew image";
    const ORIGINAL: &[u8] = br#"{"version":1,"atoms":[],"bonds":[]}"#;

    // Header fixtures only. No image decoder or Office application is used.
    fn emf(len: usize) -> Vec<u8> {
        let mut bytes = vec![0; len];
        for (offset, word) in [
            (0, 1),
            (4, 88),
            (32, 2540),
            (36, 1270),
            (40, 0x464d4520),
            (44, 0x10000),
            (48, len as u32),
        ] {
            bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }

    fn wmf() -> Vec<u8> {
        [1u16, 9, 0x300, 12, 0, 0, 3, 0, 0, 3, 0, 0]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    fn presentation(format: u32, data: &[u8]) -> Vec<u8> {
        let mut result: Vec<_> = [
            u32::MAX,
            format,
            4,
            1,
            u32::MAX,
            2,
            0,
            2500,
            1250,
            data.len() as u32,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
        result.extend_from_slice(data);
        if format == 3 {
            result.extend_from_slice(&[7; 18]);
        }
        result.extend_from_slice(b"NANI\0\0\0\0");
        result
    }

    fn fixture(version: Version, cache: &[u8]) -> CompoundFile<Cursor<Vec<u8>>> {
        let mut file = CompoundFile::create_with_version(version, Cursor::new(Vec::new())).unwrap();
        file.set_storage_clsid("/", "3bac2b7e-73a2-4f3a-9ce7-5e9b438c59b4".parse().unwrap())
            .unwrap();
        file.create_storage("extra").unwrap();
        file.set_state_bits("extra", 123).unwrap();
        for (name, bytes) in [
            (DRAWING, ORIGINAL),
            (METAFILE, &emf(108)),
            (PREVIEW, b"old image"),
            (PRES, cache),
            ("\x01CompObj", b"ReShiki drawing"),
            ("extra/item", b"other"),
        ] {
            file.create_stream(name).unwrap().write_all(bytes).unwrap();
        }
        file
    }

    fn read(bytes: &[u8], name: &str) -> Vec<u8> {
        let mut file = open(bytes).unwrap();
        let mut buf = vec![];
        file.open_stream(name)
            .unwrap()
            .read_to_end(&mut buf)
            .unwrap();
        buf
    }

    #[test]
    fn updates_native_and_presentation_preserving_independent_extents_and_unrelated_data() {
        let mut native = ORIGINAL.to_vec();
        native.extend_from_slice(&[b' '; 5000]);
        let new_emf = emf(20000);
        let mut placeable = vec![0; 22];
        placeable[..4].copy_from_slice(&0x9ac6cdd7u32.to_le_bytes());
        placeable.extend(wmf());
        let old = presentation(14, &enhanced_wmf(&wmf(), &emf(108)).unwrap());
        for version in [Version::V3, Version::V4] {
            let input = fixture(version, &old).into_inner().into_inner();
            let result = repack(&input, &native, PNG, &new_emf, &placeable).unwrap();
            assert_eq!(
                unpack(&input).unwrap(),
                (ORIGINAL.to_vec(), Some([72., 36.]))
            );
            assert_eq!(unpack(&result).unwrap(), (native.clone(), Some([72., 36.])));
            let file = open(&result).unwrap();
            assert_eq!(file.version(), version);
            assert_eq!(file.entry("extra").unwrap().state_bits(), 123);
            assert_eq!(read(&result, "\x01CompObj"), b"ReShiki drawing");
            assert_eq!(read(&result, "extra/item"), b"other");
            assert_eq!(read(&result, PREVIEW), PNG);
            assert_eq!(read(&result, METAFILE), new_emf);
            let cache = read(&result, PRES);
            assert_eq!(&cache[..36], &old[..36]);
            let len = dword(&cache, 36).unwrap() as usize;
            assert_eq!(&cache[40 + len..], b"NANI\0\0\0\0");
            assert_eq!(
                &cache[40..40 + len],
                enhanced_wmf(&wmf(), &new_emf).unwrap().as_ref()
            );
            let reverted = repack(&result, ORIGINAL, PNG, &emf(108), &wmf()).unwrap();
            assert_eq!(read(&reverted, PRES), old);
        }
    }

    #[test]
    fn wmfc_chunks_have_correct_sizes_checksum_and_intact_fallback() {
        let mut image = emf(20480);
        image[9000..11000].fill(0xff);
        let mut plain = wmf();
        // A large fallback record (e.g. raster data) must remain the largest.
        plain[6..10].copy_from_slice(&5012u32.to_le_bytes());
        plain[12..16].copy_from_slice(&5000u32.to_le_bytes());
        plain.splice(18..18, [0u8; 10000]);
        plain[18..22].copy_from_slice(&5000u32.to_le_bytes());
        let wrapped = enhanced_wmf(&plain, &image).unwrap();
        assert_eq!(dword(&wrapped, 6).unwrap() as usize * 2, wrapped.len());
        assert_eq!(dword(&wrapped, 12), Some(5000));
        let sum: u32 = wrapped
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&w| u16::from_le_bytes(w) as u32)
            .sum();
        assert_eq!(sum as u16, 0);
        let mut pos = 18;
        let mut offset = 0;
        for len in [8192usize, 8192, 4096] {
            let record = &wrapped[pos..];
            assert_eq!(dword(record, 0), Some(((len + 44) / 2) as u32));
            assert_eq!(&record[4..8], b"\x26\x06\x0f\x00");
            assert_eq!(&record[8..10], &((34 + len) as u16).to_le_bytes());
            assert_eq!(&record[10..14], b"WMFC");
            assert_eq!(dword(record, 28), Some(3));
            assert_eq!(dword(record, 32), Some(len as u32));
            assert_eq!(dword(record, 36), Some((image.len() - offset - len) as u32));
            assert_eq!(dword(record, 40), Some(image.len() as u32));
            assert_eq!(&record[44..44 + len], &image[offset..offset + len]);
            if offset > 0 {
                assert_eq!(&record[22..24], &[0, 0]);
            }
            offset += len;
            pos += 44 + len;
        }
        assert_eq!(&wrapped[pos..], &plain[18..]);
        assert!(matches!(
            enhanced_wmf(&wrapped, &image).unwrap(),
            Cow::Borrowed(_)
        ));
        image[8999] ^= 1;
        assert!(enhanced_wmf(&wrapped, &image).is_err());
        let mut corrupt = wrapped.into_owned();
        corrupt[40] ^= 1;
        image[8999] ^= 1;
        assert!(enhanced_wmf(&corrupt, &image).is_err());
        let small_fallback = wmf();
        let updated = enhanced_wmf(&small_fallback, &image).unwrap();
        assert_eq!(dword(&updated, 12), Some((44 + 8192) / 2));
    }

    #[test]
    fn direct_emf_and_legacy_metafile_caches_keep_their_original_format() {
        let new_emf = emf(240);
        let mut new_wmf = wmf();
        new_wmf[10] = 2;
        for (format, old, new) in [(14, emf(108), new_emf.clone()), (3, wmf(), new_wmf.clone())] {
            let input = fixture(Version::V3, &presentation(format, &old))
                .into_inner()
                .into_inner();
            let out = repack(&input, ORIGINAL, PNG, &new_emf, &new_wmf).unwrap();
            assert_eq!(read(&out, PRES), presentation(format, &new));
        }
    }

    #[test]
    fn refuses_foreign_objects_missing_data_and_ambiguous_or_damaged_caches() {
        let cache = presentation(14, &wmf());
        let mut file = fixture(Version::V3, &cache);
        file.set_storage_clsid("/", Default::default()).unwrap();
        let foreign = file.into_inner().into_inner();
        let rejects = |storage: &[u8]| {
            unpack(storage).is_err() && repack(storage, ORIGINAL, PNG, &emf(108), &wmf()).is_err()
        };
        assert!(rejects(&foreign));
        let mut file = fixture(Version::V3, &cache);
        file.remove_stream(METAFILE).unwrap();
        let bytes = file.into_inner().into_inner();
        assert_eq!(unpack(&bytes).unwrap().1, None);
        let mut file = fixture(Version::V3, &cache);
        file.remove_stream(DRAWING).unwrap();
        assert!(unpack(&file.into_inner().into_inner()).is_err());
        let mut file = fixture(Version::V3, &cache);
        file.remove_stream(PRES).unwrap();
        assert!(rejects(&file.into_inner().into_inner()));
        let mut file = fixture(Version::V3, &cache);
        file.create_stream("\x02OlePres001").unwrap();
        assert!(rejects(&file.into_inner().into_inner()));
        for broken in [
            &cache[..15],
            &cache[..58],
            &presentation(8, &wmf()),
            &cache[..cache.len() - 1],
        ] {
            let bytes = fixture(Version::V3, broken).into_inner().into_inner();
            assert!(rejects(&bytes));
        }
        let bytes = fixture(Version::V3, &cache).into_inner().into_inner();
        let mut other = emf(108);
        other[32] ^= 1;
        assert!(repack(&bytes, ORIGINAL, PNG, &other, &wmf()).is_err());
    }
}
