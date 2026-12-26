//! Compare files without reloading pictures, calculation arrays or the
//! editor's session caches. Exact bytes also work above the reload limit.
use super::{Checksum, LIMIT};
use serde::{
    Deserialize, Deserializer,
    de::{DeserializeSeed, MapAccess, SeqAccess, Visitor},
};
use sha2::{Digest, Sha256};
use std::{borrow::Cow, fmt};

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub struct Fingerprint {
    pub(super) bytes: Checksum,
    pub(super) drawing: Option<Checksum>,
}

impl Fingerprint {
    /// Studio documents have no drawing-only view fields to ignore.
    pub(in crate::app) fn exact(data: &[u8]) -> Self {
        Self {
            bytes: Sha256::digest(data).into(),
            drawing: None,
        }
    }

    pub(in crate::app::files) fn written(data: &[u8]) -> Self {
        Self::from_hash(data, Sha256::digest(data).into())
    }

    pub(super) fn from_hash(data: &[u8], bytes: Checksum) -> Self {
        let drawing = if data.len() as u64 <= LIMIT {
            drawing_hash(data)
        } else {
            None
        };
        Self { bytes, drawing }
    }

    pub(super) fn matches(self, other: Self) -> bool {
        self.bytes == other.bytes || (self.drawing.is_some() && self.drawing == other.drawing)
    }
}

fn drawing_hash(data: &[u8]) -> Option<Checksum> {
    let mut json = serde_json::Deserializer::from_slice(data);
    let mut hash = Sha256::new();
    json.deserialize_map(Drawing {
        hash: &mut hash,
        scope: Scope::Root,
    })
    .ok()?;
    json.end().ok()?;
    Some(hash.finalize().into())
}

#[derive(Clone, Copy)]
enum Scope {
    Root,
    Atoms,
    Atom,
    Bonds,
    Bond,
    Other,
}

// Keep array order and compare objects by key. Type tags and lengths
// distinguish user text from keys, delimiters and adjacent values.
struct Drawing<'a> {
    hash: &'a mut Sha256,
    scope: Scope,
}

impl<'de> DeserializeSeed<'de> for Drawing<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, input: D) -> Result<(), D::Error> {
        input.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Drawing<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a drawing in JSON")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        #[derive(Deserialize)]
        struct Key<'a>(#[serde(borrow)] Cow<'a, str>);

        // Save one digest per field so large pictures and arrays still stream.
        let mut fields = Vec::new();
        while let Some(Key(key)) = map.next_key()? {
            let scope = match (self.scope, key.as_ref()) {
                (Scope::Root, "view") => {
                    // Parse even ignored values so broken JSON cannot match.
                    map.next_value_seed(Drawing {
                        hash: &mut Sha256::new(),
                        scope: Scope::Other,
                    })?;
                    continue;
                }
                (Scope::Root, "atoms") => Scope::Atoms,
                (Scope::Root, "bonds") => Scope::Bonds,
                (Scope::Atom | Scope::Bond, "cip_label") | (Scope::Atom, "steroid_label") => {
                    map.next_value::<Option<String>>()?;
                    continue;
                }
                (Scope::Atom, "label_h") => {
                    map.next_value::<u32>()?;
                    continue;
                }
                _ => Scope::Other,
            };
            let mut value = Sha256::new();
            map.next_value_seed(Drawing {
                hash: &mut value,
                scope,
            })?;
            fields.push((key, value.finalize()));
        }
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        self.hash.update(b"{");
        for (key, digest) in fields {
            self.hash.update(b"k");
            self.hash.update((key.len() as u64).to_le_bytes());
            self.hash.update(key.as_bytes());
            self.hash.update(digest);
        }
        self.hash.update(b"}");
        Ok(())
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<(), S::Error> {
        let scope = match self.scope {
            Scope::Atoms => Scope::Atom,
            Scope::Bonds => Scope::Bond,
            _ => Scope::Other,
        };
        self.hash.update(b"[");
        while seq
            .next_element_seed(Drawing {
                hash: self.hash,
                scope,
            })?
            .is_some()
        {}
        self.hash.update(b"]");
        Ok(())
    }

    fn visit_str<E>(self, value: &str) -> Result<(), E> {
        self.hash.update(b"s");
        self.hash.update((value.len() as u64).to_le_bytes());
        self.hash.update(value.as_bytes());
        Ok(())
    }

    fn visit_i64<E>(self, value: i64) -> Result<(), E> {
        self.hash.update(b"i");
        self.hash.update(value.to_le_bytes());
        Ok(())
    }

    fn visit_u64<E>(self, value: u64) -> Result<(), E> {
        self.hash.update(b"u");
        self.hash.update(value.to_le_bytes());
        Ok(())
    }

    fn visit_f64<E>(self, value: f64) -> Result<(), E> {
        self.hash.update(b"f");
        self.hash.update(value.to_le_bytes());
        Ok(())
    }

    fn visit_bool<E>(self, value: bool) -> Result<(), E> {
        self.hash.update(if value { b"1" } else { b"0" });
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        self.hash.update(b"n");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Fingerprint;

    #[test]
    fn whitespace_saved_view_and_computed_hydrogens_leave_the_drawing_unchanged() {
        let saved = Fingerprint::written(
            br#"{"version":17,"atoms":[{"id":1,"label_h":2,"position":{"x":1.25,"y":-3.0}}],"bonds":[]}"#,
        );
        let rewritten = Fingerprint::written(
            br#"{
                "version": 17,
                "view": {"center": {"x": 0.0, "y": 0.0}, "zoom": 2.0},
                "atoms": [{"id": 1, "position": {"x": 125e-2, "y": -3.0}, "label_h": 3}],
                "bonds": []
            }"#,
        );
        assert_ne!(saved.bytes, rewritten.bytes);
        assert!(saved.matches(rewritten));
    }

    #[test]
    fn reordered_object_fields_keep_values_bound_to_their_keys() {
        let saved =
            Fingerprint::written(br#"{"atoms":[{"id":1,"position":{"x":1,"y":2}}],"bonds":[]}"#);
        let sorted = Fingerprint::written(
            br#"{"bonds":[],"view":{},"atoms":[{"position":{"y":2,"x":1},"id":1}]}"#,
        );
        let moved = Fingerprint::written(
            br#"{"bonds":[],"view":{},"atoms":[{"position":{"y":1,"x":2},"id":1}]}"#,
        );
        assert_ne!(saved.bytes, sorted.bytes);
        assert!(saved.matches(sorted));
        assert!(!saved.matches(moved));
    }

    #[test]
    fn only_computed_atom_and_bond_descriptors_are_ignored() {
        let written = Fingerprint::written(
            br#"{"atoms":[{"id":1,"cip_label":"R","steroid_label":"3a"}],"bonds":[{"a":1,"cip_label":"Z"}]}"#,
        );
        let refreshed =
            Fingerprint::written(br#"{"atoms":[{"id":1}],"bonds":[{"a":1,"cip_label":"E"}]}"#);
        assert!(written.matches(refreshed));
        let edited =
            Fingerprint::written(br#"{"atoms":[{"id":1,"indicator":"hidden"}],"bonds":[{"a":1}]}"#);
        assert!(!written.matches(edited));
    }

    #[test]
    fn keeps_exact_ids_calculations_array_order_and_user_text() {
        let data = r#"{
            "atoms":[{"id":18446744073709551615,"explicit_h":1,"charge":-1}],
            "science":{"view":[1,2],"label_h":3,"energy":0.10000000000000002},
            "text":"{\"view\": 1, \"label_h\": 2}",
            "flags":[true,false,null]
        }"#;
        let saved = Fingerprint::written(data.as_bytes());
        assert!(saved.drawing.is_some());
        for (before, after) in [
            ("18446744073709551615", "18446744073709551614"),
            ("explicit_h\":1", "explicit_h\":2"),
            ("-1", "-2"),
            ("[1,2]", "[2,1]"),
            ("label_h\":3", "label_h\":4"),
            ("0.10000000000000002", "0.1"),
            (" 1, ", " 1,  "),
            ("false", "true"),
        ] {
            let edited = Fingerprint::written(data.replace(before, after).as_bytes());
            assert!(edited.drawing.is_some());
            assert!(!saved.matches(edited), "{before} changed to {after}");
        }
    }

    #[test]
    fn malformed_files_only_match_identical_bytes() {
        for data in [
            r#"{"view":[1,]}"#,
            r#"{"atoms":[{"label_h":"bad"}]}"#,
            r#"{"atoms":[]}"trailing""#,
            r#"{"atoms":["#,
        ] {
            let broken = Fingerprint::written(data.as_bytes());
            assert!(broken.drawing.is_none());
            assert!(broken.matches(broken));
            assert!(!broken.matches(Fingerprint::written(format!("{data} ").as_bytes())));
        }
    }
}
