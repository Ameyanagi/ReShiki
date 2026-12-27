//! Bounded CDX/CDXML serialization. Chemistry remains behind `ChemistryEngine`.
//! The Python codec is retained as a differential test oracle during migration.
mod charsets;
pub mod cycles;
mod decode;
pub mod drawing;
mod encode;
mod schema;
mod values;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tlc_tests;

pub(crate) use charsets::{is_symbol_font, symbol_char};
pub(crate) use decode::{SKIPPED, style_from_cdx};
pub use decode::{from_cdx, from_cdx_tolerant};
pub use encode::{to_cds, to_cdx};
use std::{collections::HashMap, sync::LazyLock};

/// A molecule's or arrow's purpose other than Chemistry, on its fragment or
/// arrow. ReShiki's own data: ChemDraw ignores it and CDX has no place for it.
pub(crate) const MAP_ORIGIN: &str = "ReShikiMapOrigin";
pub(crate) const PURPOSE: &str = "ReShikiPurpose";
/// Empty bond object tag. Unlike custom CDXML attributes, its name survives CDX.
pub(crate) const SOLID_DATIVE_TAG: &str = "ReShikiSolidDative";
pub(crate) const UNSPECIFIED_STEREO_TAG: &str = "ReShikiUnspecifiedStereo";
/// A panel as JSON, on the group of shapes and text ChemDraw gets for it.
pub(crate) const PANEL: &str = "ReShikiPanel";
/// Import-only: the binary decoder skipped TLC data, so its drawing reader
/// must warn or fall back rather than assume an ordinary supported spot.
pub(crate) const TLC_SKIPPED: &str = "ReShikiTlcSkipped";

pub const LIMIT: usize = 16 * 1024 * 1024;
const MAX_OBJECTS: usize = 100_000;
const MAX_PROPERTIES: usize = 1_000_000;
const MAX_ATOMIC_NUMBER: u16 = 118;
const HEADER: &[u8] = b"VjCD0100\x04\x03\x02\x01\0\0\0\0\0\0\0\0\0\0";
type Result<T> = std::result::Result<T, String>;

struct Property {
    code: u16,
    name: &'static str,
    kind: &'static str,
    variants: &'static [(&'static str, i64)],
}

const OBJECTS: &[(u16, &str)] = &[
    (0x8000, "CDXML"),
    (0x8001, "page"),
    (0x8002, "group"),
    (0x8003, "fragment"),
    (0x8004, "n"),
    (0x8005, "b"),
    (0x8006, "t"),
    (0x8007, "graphic"),
    (0x8008, "curve"),
    (0x8009, "embeddedobject"),
    // ChemDraw adds reaction references when saving drawings with arrows.
    (0x800d, "scheme"),
    (0x800e, "step"),
    (0x8011, "objecttag"),
    // Native editable table and cell-edge records, verified in ChemDraw 26.
    (0x8016, "table"),
    (0x8017, "bracketedgroup"),
    (0x8018, "bracketattachment"),
    (0x8019, "crossingbond"),
    (0x801a, "border"),
    // ChemDraw 26 native TLC hierarchy, checked against an authored plate.
    (0x801d, "tlcplate"),
    (0x801e, "tlclane"),
    (0x801f, "tlcspot"),
    // ChemDraw's linked property text, checked against ChemDraw 26 files.
    (0x8020, "chemicalproperty"),
    // ChemDraw stores arrows as 0x8021, despite the published SDK listing
    // 0x8027. Keep the former ReShiki code as a read-only compatibility alias;
    // the encoder selects the first entry for a name.
    (0x8021, "arrow"),
    (0x8027, "arrow"),
    (0x802b, "annotation"),
    // ChemDraw 26 native ring fill, verified against a ChemDraw-saved CDX.
    (0x8032, "ColoredMolecularArea"),
];

struct Schema {
    names: HashMap<&'static str, &'static Property>,
    codes: HashMap<u16, &'static Property>,
}
static SCHEMA: LazyLock<Schema> = LazyLock::new(|| Schema {
    names: schema::PROPERTIES.iter().map(|p| (p.name, p)).collect(),
    codes: schema::PROPERTIES.iter().map(|p| (p.code, p)).collect(),
});

struct Reader<'a> {
    remaining: &'a [u8],
}
impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { remaining: data }
    }
    fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let (data, rest) = self
            .remaining
            .split_at_checked(size)
            .ok_or("Truncated binary drawing")?;
        self.remaining = rest;
        Ok(data)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?
            .try_into()
            .map_err(|_| "Invalid binary number".into())
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn done(&self) -> Result<()> {
        if self.remaining.is_empty() {
            Ok(())
        } else {
            Err("Unexpected bytes in binary drawing property".into())
        }
    }
}

fn append(out: &mut Vec<u8>, data: &[u8]) -> Result<()> {
    if data.len() > LIMIT.saturating_sub(out.len()) {
        return Err("Binary drawing exceeds the 16 MB limit".into());
    }
    out.extend_from_slice(data);
    Ok(())
}
fn property(out: &mut Vec<u8>, code: u16, data: &[u8]) -> Result<()> {
    append(out, &code.to_le_bytes())?;
    if let Some(size) = u16::try_from(data.len()).ok().filter(|n| *n < u16::MAX) {
        append(out, &size.to_le_bytes())?;
    } else {
        append(out, &u16::MAX.to_le_bytes())?;
        let size = u32::try_from(data.len()).map_err(|_| "Drawing property is too large")?;
        append(out, &size.to_le_bytes())?;
    }
    append(out, data)
}
fn word(value: usize) -> Result<[u8; 2]> {
    Ok(u16::try_from(value)
        .map_err(|_| "Drawing value exceeds the binary format range")?
        .to_le_bytes())
}
fn integer<T: std::str::FromStr>(text: &str) -> Result<T> {
    text.trim()
        .parse()
        .map_err(|_| "Drawing integer exceeds the binary format range".into())
}
pub(crate) fn external_connection_number(
    name: &str,
    node_type: Option<&str>,
    number: &str,
) -> Result<i8> {
    if name != "n" || node_type != Some("ExternalConnectionPoint") {
        return Err("ExternalConnectionNum requires an external connection point".into());
    }
    number
        .trim()
        .parse::<i8>()
        .ok()
        .filter(|number| *number > 0)
        .ok_or_else(|| "ExternalConnectionNum must be a positive signed byte".into())
}
fn finite(text: &str) -> Result<f64> {
    let n: f64 = text.trim().parse().map_err(|_| "Invalid drawing number")?;
    if !n.is_finite() {
        return Err("Non-finite drawing value".into());
    }
    Ok(n)
}
