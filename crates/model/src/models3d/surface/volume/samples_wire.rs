//! Exact little-endian f32 samples in a bounded Base64 string.

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{
    Deserializer, Serialize, Serializer,
    de::{self, SeqAccess, Visitor},
};
use std::fmt;

// A single field's padded lattice is limited by the mesher.
const MAX_SAMPLES: usize = super::mesh::MAX_FIXED_SAMPLES;
const MAX_ENCODED: usize = (MAX_SAMPLES * 4).div_ceil(3) * 4;

pub(super) fn serialize<S: Serializer>(values: &[f32], serializer: S) -> Result<S::Ok, S::Error> {
    let mut bytes = Vec::with_capacity(std::mem::size_of_val(values));
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    reshiki_qcdata::compact::worker::Base64(&bytes).serialize(serializer)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<f32>, D::Error> {
    deserializer.deserialize_any(Samples)
}

struct Samples;

impl<'de> Visitor<'de> for Samples {
    type Value = Vec<f32>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("base64-encoded little-endian cube samples")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
        if text.len() > MAX_ENCODED {
            return Err(E::custom("Too many encoded cube samples"));
        }
        let bytes = match reshiki_qcdata::compact::worker::opened_bytes(text, MAX_SAMPLES * 4) {
            Some(raw) => raw,
            None => STANDARD.decode(text).map_err(E::custom)?,
        };
        let (samples, rest) = bytes.as_chunks::<4>();
        if !rest.is_empty() || samples.len() > MAX_SAMPLES {
            return Err(E::custom("Invalid byte count for cube samples"));
        }
        Ok(samples.iter().copied().map(f32::from_le_bytes).collect())
    }

    // Early development drawings used arrays. Rewrite them compactly on Save.
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut values = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(MAX_SAMPLES));
        while let Some(value) = seq.next_element()? {
            if values.len() == MAX_SAMPLES {
                return Err(de::Error::custom("Too many cube samples"));
            }
            values.push(value);
        }
        Ok(values)
    }
}
