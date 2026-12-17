//! Word add-in records as written by integrations/office/host-adapters/common.js.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use roxmltree::Node;
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub(super) const NS: &str = "urn:reshiki:office-object:1";
const NATIVE_LIMIT: usize = 16 * 1024 * 1024;
pub(super) const MAX_SIDE: u32 = 16_384;
pub(super) const MAX_PIXELS: u64 = 32 * 1024 * 1024;
const PNG_LIMIT: usize = 8 * 1024 * 1024;
const XML_LIMIT: usize = (NATIVE_LIMIT.div_ceil(3) + PNG_LIMIT.div_ceil(3)) * 4 + 8192;
const INVALID: &str = "Invalid or unsupported ReShiki add-in record";
const OWNER_ERROR: &str = "Missing or invalid Word content control owner in ReShiki add-in record";

#[derive(Debug)]
pub(super) struct Record {
    pub(super) id: String,
    pub(super) object_id: String,
    pub(super) control_id: i64,
    pub(super) native: Vec<u8>,
    pub(super) png: Vec<u8>,
    owner: String,
    width: i32,
    height: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Owner {
    host: String,
    content_control_id: i64,
}

// Match common.js owner(). Keep the host's number exactly, including zero
// and positive IDs above i32::MAX. A signed/unsigned conversion can alias
// a different content control.
pub(super) fn valid_control_id(id: i64) -> bool {
    (i64::from(i32::MIN)..=9_007_199_254_740_991).contains(&id)
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        })
}

fn payload(text: &str, limit: usize) -> Result<Vec<u8>, String> {
    if text.is_empty() || text.len() > limit.div_ceil(3) * 4 {
        return Err("Missing or oversized ReShiki add-in payload".into());
    }
    // STANDARD requires canonical padding and zero trailing bits.
    let bytes = STANDARD
        .decode(text)
        .map_err(|_| "Invalid ReShiki add-in base64")?;
    if bytes.len() > limit {
        return Err("Oversized ReShiki add-in payload".into());
    }
    Ok(bytes)
}

fn check_png(png: &[u8]) -> Result<(), String> {
    // Match protocol.js header and pixel limits. No image decoding here.
    if !(33..=PNG_LIMIT).contains(&png.len())
        || !png.starts_with(b"\x89PNG\r\n\x1a\n")
        || png.get(12..16) != Some(b"IHDR")
    {
        return Err("Invalid ReShiki add-in PNG preview".into());
    }
    let dimension = |range: std::ops::Range<usize>| {
        png.get(range)
            .and_then(|s| s.try_into().ok())
            .map(u32::from_be_bytes)
            .filter(|n| (1..=MAX_SIDE).contains(n))
            .ok_or("Invalid add-in preview dimensions")
    };
    if u64::from(dimension(16..20)?) * u64::from(dimension(20..24)?) > MAX_PIXELS {
        return Err("ReShiki add-in preview exceeds the pixel limit".into());
    }
    Ok(())
}

pub(super) fn decode(root: Node<'_, '_>) -> Result<Record, String> {
    let xml = root.document().input_text();
    if xml.len() > XML_LIMIT
        || xml.contains('&')
        || xml.contains("<!")
        || root != root.document().root_element()
        || !root.has_tag_name((NS, "reshiki-object"))
        || root.namespaces().len() != 1
        || root.attributes().len() != 7
        || root.attribute("version") != Some("1")
    {
        return Err(INVALID.into());
    }
    let attr = |key| root.attribute(key).ok_or(INVALID);
    let id = attr("record-id")?;
    let object_id = attr("object-id")?;
    if !valid_id(id) || !valid_id(object_id) {
        return Err(INVALID.into());
    }
    let extent = |key| {
        let raw = attr(key)?;
        let value = raw.parse::<i32>().map_err(|_| INVALID)?;
        if value <= 0 || raw.starts_with(['0', '+']) {
            return Err(INVALID);
        }
        Ok(value)
    };
    let width = extent("width")?;
    let height = extent("height")?;
    let owner = attr("owner")?;
    let data = payload(owner, 3072).map_err(|_| OWNER_ERROR)?; // 4096 base64 characters
    let identity: Owner = serde_json::from_slice(&data).map_err(|_| OWNER_ERROR)?;
    if identity.host != "Word" || !valid_control_id(identity.content_control_id) {
        return Err(OWNER_ERROR.into());
    }

    let mut nodes = root
        .children()
        .filter(|n| !(n.is_text() && n.text().is_some_and(|s| s.trim().is_empty())));
    let mut read = |name, limit| {
        let node = nodes.next().ok_or(INVALID)?;
        if !node.has_tag_name((NS, name))
            || node.namespaces().len() != 1
            || node.attributes().len() != 0
            || node.children().count() != 1
        {
            return Err(INVALID.into());
        }
        payload(node.text().ok_or(INVALID)?.trim(), limit)
    };
    let native = read("native", NATIVE_LIMIT)?;
    if attr("revision")? != format!("{:x}", Sha256::digest(&native)) {
        return Err("ReShiki add-in native drawing does not match its revision".into());
    }
    let png = read("png", PNG_LIMIT)?;
    check_png(&png)?;
    if nodes.next().is_some() {
        return Err(INVALID.into());
    }
    Ok(Record {
        id: id.into(),
        object_id: object_id.into(),
        control_id: identity.content_control_id,
        native,
        png,
        owner: owner.into(),
        width,
        height,
    })
}

impl Record {
    pub(super) fn encode_next(
        &self,
        record_id: &str,
        native: &[u8],
        png: &[u8],
    ) -> Result<Vec<u8>, String> {
        if !valid_id(record_id) || record_id == self.id {
            return Err("A fresh ReShiki add-in record ID is required".into());
        }
        if native.is_empty() || native.len() > NATIVE_LIMIT {
            return Err("Missing or oversized ReShiki add-in drawing".into());
        }
        check_png(png)?;
        // Only validated IDs, numeric extents, hex and base64 enter the XML.
        let mut xml = format!(
            r#"<reshiki-object xmlns="{NS}" object-id="{}" record-id="{record_id}" version="1" revision="{:x}" width="{}" height="{}" owner="{}"><native>"#,
            self.object_id,
            Sha256::digest(native),
            self.width,
            self.height,
            self.owner,
        );
        STANDARD.encode_string(native, &mut xml);
        xml.push_str("</native><png>");
        STANDARD.encode_string(png, &mut xml);
        xml.push_str("</png></reshiki-object>");
        Ok(xml.into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // From the add-in's encodeRecord with native bytes "{}" and a one-pixel PNG.
    const XML: &str = concat!(
        r#"<reshiki-object xmlns="urn:reshiki:office-object:1" object-id="8ab5d640-f3b1-4889-aea9-7e29898ad38e" "#,
        r#"record-id="8aa4de70-1c92-40ef-a1b0-4e02ea051518" version="1" "#,
        r#"revision="44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a" "#,
        r#"width="2167" height="1913" owner="eyJob3N0IjoiV29yZCIsImNvbnRlbnRDb250cm9sSWQiOi0xMDc3ODA0MDJ9">"#,
        "<native>e30=</native><png>iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=</png></reshiki-object>"
    );
    const NEXT: &str = "407766f3-0b86-4ed9-a09f-628aa17a7bbe";

    fn parse(xml: &str) -> Result<Record, String> {
        let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
        decode(doc.root_element())
    }

    #[test]
    fn signed_word_record_retains_identity_and_extent() -> Result<(), String> {
        let record = parse(XML)?;
        assert_eq!(record.control_id, -107780402);
        assert_eq!(record.native, b"{}");
        let updated = record.encode_next(NEXT, b"new drawing", &record.png)?;
        let fresh = parse(std::str::from_utf8(&updated).map_err(|e| e.to_string())?)?;
        assert_eq!(fresh.id, NEXT);
        assert_eq!(fresh.native, b"new drawing");
        assert_eq!(fresh.png, record.png);
        assert_eq!(fresh.owner, record.owner);
        assert_eq!(fresh.object_id, record.object_id);
        assert_eq!((fresh.width, fresh.height), (2167, 1913));
        assert!(record.encode_next(&record.id, b"new", &record.png).is_err());
        assert!(record.encode_next("bad", b"new", &record.png).is_err());
        assert!(record.encode_next(NEXT, b"", &record.png).is_err());
        assert!(record.encode_next(NEXT, b"new", b"invalid").is_err());
        Ok(())
    }

    #[test]
    fn word_owner_preserves_the_exact_host_id() -> Result<(), String> {
        let owner = parse(XML)?.owner;
        let with_owner = |json: &str| parse(&XML.replace(&owner, &STANDARD.encode(json)));
        for bad in [
            "null",
            r#"{"host":"PowerPoint","slideId":"5","shapeId":"2"}"#,
            r#"{"host":"Excel","contentControlId":3}"#,
            r#"{"host":"Word","contentControlId":"3"}"#,
            r#"{"host":"Word","contentControlId":-2147483649}"#,
            r#"{"host":"Word","contentControlId":9007199254740992}"#,
            r#"{"host":"Word","contentControlId":1.5}"#,
            r#"{"host":"Word","contentControlId":1,"contentControlId":2}"#,
        ] {
            assert!(with_owner(bad).is_err(), "{bad}");
        }
        for id in [
            -2_147_483_648_i64,
            -1,
            0,
            1,
            2_147_483_647,
            4_294_967_295,
            9_007_199_254_740_991,
        ] {
            let json = format!(r#"{{"contentControlId":{id}, "host":"Word"}}"#);
            let record = with_owner(&json)?;
            assert_eq!(record.control_id, id);
            assert_eq!(record.owner, STANDARD.encode(json));
            let next = record.encode_next(NEXT, b"new", &record.png)?;
            assert_eq!(parse(std::str::from_utf8(&next).unwrap())?.control_id, id);
        }
        Ok(())
    }

    #[test]
    fn rejects_tampered_and_ambiguous_records() {
        for (from, to) in [
            ("44136fa3", "44136FA3"),
            ("e30=", "W10="),
            ("e30=", "e31="),
            ("e30=", "e30"),
            ("8ab5d640", "8ab5D640"),
            ("8aa4de70-", "8aa4de70_"),
            ("2167", "02167"),
            ("1913", "2147483648"),
            (r#"version="1""#, r#"version="2""#),
            ("iVBORw0K", "aVBORw0K"),
            ("<native>", "<native attr=\"1\">"),
            ("<png>", "<native>e30=</native><png>"),
            ("</png>", "<child/></png>"),
            ("office-object:1", "office-object:2"),
        ] {
            assert!(parse(&XML.replace(from, to)).is_err(), "{from} -> {to}");
        }
        assert!(payload("YWJj", 2).is_err());
    }

    #[test]
    fn accepts_one_consistent_xml_prefix_and_rejects_oversized_previews() -> Result<(), String> {
        let xml = XML
            .replace("xmlns=", "xmlns:r=")
            .replace("reshiki-object", "r:reshiki-object")
            .replace("native>", "r:native>")
            .replace("png>", "r:png>");
        let mut record = parse(&xml)?;
        for (width, height) in [(0_u32, 1_u32), (16385, 1), (8192, 4097)] {
            record.png[16..20].copy_from_slice(&width.to_be_bytes());
            record.png[20..24].copy_from_slice(&height.to_be_bytes());
            assert!(record.encode_next(NEXT, b"{}", &record.png).is_err());
        }
        Ok(())
    }
}
