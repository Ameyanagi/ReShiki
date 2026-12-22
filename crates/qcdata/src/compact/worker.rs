//! Transfer binary fields between the editor and a drawing worker.
//! On Save the worker fills slots in the final JSON. On Open it returns
//! the decoded blocks directly, with their offsets in the metadata.
use super::{STANDARD, encode};
use base64::{Engine as _, display::Base64Display};
use serde::{Serialize, Serializer, de::DeserializeOwned, ser::Error as _};
use std::cell::RefCell;

// Neither JSON formatter emits a literal tab. In particular, a user's "[\t]"
// is escaped. RawValue lets only the binary field adapters emit this slot.
const SLOT: &str = "[\t]";
const INVALID: &str = "Invalid drawing worker data";

#[derive(Default)]
struct Blocks {
    bytes: Vec<u8>,
    opening: bool,
}

thread_local! {
    // Scoped to synchronous Serde calls. Disk input never sees these offsets.
    static BLOCKS: RefCell<Option<Blocks>> = const { RefCell::new(None) };
    static INCOMING: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

/// Picture and volume bytes use plain, unprefixed Base64 in the file.
pub struct Base64<'a>(pub &'a [u8]);

impl Serialize for Base64<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize("b64:", self.0, serializer)
    }
}

pub(super) fn serialize<S: Serializer>(
    tag: &str,
    data: &[u8],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if data.is_empty() {
        return serializer.serialize_str("");
    }
    if let Some((opening, offset)) = BLOCKS.with_borrow_mut(|pending| {
        let blocks = pending.as_mut()?;
        let size = u32::try_from(data.len()).ok()?;
        let offset = blocks.bytes.len();
        blocks.bytes.extend_from_slice(tag.as_bytes());
        blocks.bytes.extend_from_slice(&size.to_le_bytes());
        blocks.bytes.extend_from_slice(data);
        Some((blocks.opening, offset))
    }) {
        if opening {
            return serializer.collect_str(&format_args!("@{offset}"));
        }
        let slot: &serde_json::value::RawValue =
            serde_json::from_str(SLOT).map_err(S::Error::custom)?;
        slot.serialize(serializer)
    } else if tag == "b64:" {
        serializer.collect_str(&Base64Display::new(data, &STANDARD))
    } else {
        serializer.serialize_str(&encode(tag, data))
    }
}

pub enum Save {
    /// No binary fields. The bytes are ready to write directly.
    Ready(Vec<u8>),
    /// Binary blocks, then the JSON template and its little-endian length.
    Pending(Vec<u8>),
}

/// Capture only the final serialization. The caller has already applied
/// file-size policies and captured any editor-local surface snapshots.
pub fn prepare(file: &impl Serialize) -> Result<Save, String> {
    prepare_save(file, Encoding::File)
}

/// Recovery snapshots use compact JSON to limit IndexedDB storage.
pub fn prepare_draft(snapshot: &impl Serialize) -> Result<Save, String> {
    prepare_save(snapshot, Encoding::Draft)
}

enum Encoding {
    File,
    Draft,
    Open,
}

fn prepare_save(file: &impl Serialize, encoding: Encoding) -> Result<Save, String> {
    let (blocks, json) = capture(file, encoding)?;
    if blocks.is_empty() {
        return Ok(Save::Ready(json));
    }
    packet(blocks, json).map(Save::Pending)
}

fn capture(file: &impl Serialize, encoding: Encoding) -> Result<(Vec<u8>, Vec<u8>), String> {
    let previous = BLOCKS.replace(Some(Blocks {
        bytes: Vec::new(),
        opening: matches!(encoding, Encoding::Open),
    }));
    let result = match encoding {
        Encoding::File => serde_json::to_vec_pretty(file),
        Encoding::Draft | Encoding::Open => serde_json::to_vec(file),
    };
    let blocks = BLOCKS.replace(previous).unwrap_or_default();
    Ok((blocks.bytes, result.map_err(|e| e.to_string())?))
}

fn packet(mut blocks: Vec<u8>, json: Vec<u8>) -> Result<Vec<u8>, String> {
    let size = u32::try_from(json.len()).map_err(|_| "The drawing is too large to save")?;
    blocks.extend_from_slice(&json);
    blocks.extend_from_slice(&size.to_le_bytes());
    Ok(blocks)
}

/// Send the worker's validated drawing without recompressing its arrays.
pub fn opened(drawing: &impl Serialize) -> Result<Vec<u8>, String> {
    let (blocks, json) = capture(drawing, Encoding::Open)?;
    packet(blocks, json)
}

/// Reconstruct a worker reply. Fields may deserialize in a different order
/// from the writer, for example inside an orbital cache read through Value.
pub fn restore<T: DeserializeOwned>(mut bytes: Vec<u8>) -> Result<T, String> {
    let (data, start) = split_packet(&bytes)?;
    bytes.truncate(data.len());
    let json = bytes.split_off(start);
    let previous = INCOMING.replace(Some(bytes));
    let result = serde_json::from_slice(&json);
    INCOMING.set(previous);
    result.map_err(|e| e.to_string())
}

/// Binary fields that the file itself represents as plain Base64.
pub fn opened_bytes(text: &str, limit: usize) -> Option<Vec<u8>> {
    block("b64:", text, limit)
}

pub(super) fn block(tag: &str, text: &str, limit: usize) -> Option<Vec<u8>> {
    let offset = text.strip_prefix('@')?.parse::<usize>().ok()?;
    INCOMING.with_borrow(|incoming| {
        let data = incoming
            .as_ref()?
            .get(offset..)?
            .strip_prefix(tag.as_bytes())?;
        let (size, tail) = data.split_first_chunk::<4>()?;
        let len = u32::from_le_bytes(*size) as usize;
        if len > limit {
            return None;
        }
        Some(tail.get(..len)?.to_vec())
    })
}

fn split_packet(data: &[u8]) -> Result<(&[u8], usize), String> {
    let (data, size) = data.split_last_chunk::<4>().ok_or(INVALID)?;
    let start = data
        .len()
        .checked_sub(u32::from_le_bytes(*size) as usize)
        .ok_or(INVALID)?;
    Ok((data, start))
}

/// Preserve every byte outside the slots, including exact IDs and distances.
pub fn finish(data: &[u8]) -> Result<Vec<u8>, String> {
    let (data, start) = split_packet(data)?;
    let (mut blocks, json) = data.split_at(start);
    let mut template = std::str::from_utf8(json).map_err(|_| INVALID)?;
    let mut out = String::with_capacity(json.len());
    while let Some((prefix, rest)) = template.split_once(SLOT) {
        let (tag, tail) = blocks.split_first_chunk::<4>().ok_or(INVALID)?;
        let (size, tail) = tail.split_first_chunk::<4>().ok_or(INVALID)?;
        let (bytes, tail) = tail
            .split_at_checked(u32::from_le_bytes(*size) as usize)
            .ok_or(INVALID)?;
        out.push_str(prefix);
        out.push('"');
        match tag {
            b"f32:" => out.push_str(&encode("f32:", bytes)),
            b"q16:" => out.push_str(&encode("q16:", bytes)),
            b"b64:" => STANDARD.encode_string(bytes, &mut out),
            _ => return Err(INVALID.into()),
        }
        out.push('"');
        blocks = tail;
        template = rest;
    }
    if !blocks.is_empty() || out.is_empty() {
        return Err(INVALID.into());
    }
    out.push_str(template);
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, serde::Deserialize)]
    struct Samples(#[serde(with = "crate::compact::q16")] Vec<f64>);

    #[test]
    fn opened_blocks_are_scoped_to_the_reply_and_keep_their_types() {
        let bytes = opened(&("@0", Samples(vec![-1., 0., 1.]), Samples(vec![1.]))).unwrap();
        assert!(bytes.starts_with(b"q16:"));
        let (name, a, b): (String, Samples, Samples) = restore(bytes.clone()).unwrap();
        assert_eq!(name, "@0");
        assert_eq!(a.0, [-1., 0., 1.]);
        assert_eq!(b.0, [1.]);
        assert!(serde_json::from_str::<Samples>(r#""@0""#).is_err());
        let mut broken = bytes;
        broken[0] = b'x';
        assert!(restore::<(String, Samples, Samples)>(broken).is_err());
        assert!(restore::<Samples>(vec![0xff; 4]).is_err());
        assert!(block("q16:", "@0", 64).is_none());
    }

    #[test]
    fn deferred_blocks_leave_tabs_text_and_empty_arrays_intact() {
        let picture = (0..=255).collect::<Vec<_>>();
        let file = (
            "Literal [\t] and quote \"\n\u{0}",
            Samples(vec![-1., 0.5, 1.]),
            Base64(&picture),
            Samples(vec![]),
            Base64(&[]),
            Base64(&picture),
        );
        let expected = serde_json::to_vec_pretty(&file).unwrap();
        let Save::Pending(bytes) = prepare(&file).unwrap() else {
            panic!()
        };
        assert_eq!(finish(&bytes).unwrap(), expected);
        assert_eq!(serde_json::to_vec_pretty(&file).unwrap(), expected);
        assert!(matches!(
            prepare(&["[\t]", "plain"]).unwrap(),
            Save::Ready(_)
        ));
    }

    #[test]
    fn invalid_input_restores_the_direct_writer_and_broken_packets_fail() {
        assert!(prepare(&(Base64(b"sample"), Samples(vec![3.]))).is_err());
        let plain = Base64(b"sample");
        assert_eq!(serde_json::to_string(&plain).unwrap(), "\"c2FtcGxl\"");
        let Save::Pending(bytes) = prepare(&plain).unwrap() else {
            panic!()
        };
        for end in 0..bytes.len() {
            assert!(finish(&bytes[..end]).is_err());
        }
        for index in [0, 4, 14, 15, bytes.len() - 1] {
            let mut broken = bytes.clone();
            broken[index] = 0xff;
            assert!(finish(&broken).is_err());
        }
    }
}
