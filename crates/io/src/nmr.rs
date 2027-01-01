//! Complete drawing graph adapter and separately licensed offline NMR index.
use crate::{chemistry::document, document::Document, editing, reactions};
use reshiki_model::chemistry::nmr::{self as core, Environment, Index, Prediction, Statistics};
use serde::Serialize;
use std::sync::OnceLock;

pub mod dataset;
mod labels;
mod shifts;
pub use core::{METHOD, Nucleus};
pub use labels::{LabelFormat, MAX_DECIMALS, default_decimals, label_text, write_labels};
pub use shifts::{SOLVENT, Shift, Shifts};
pub const DATA_VERSION: &str = "nmrshiftdb2 2026-03-15 · measured CDCl3 subset v1";
pub const CONDITIONS: &str =
    "CDCl3; recorded temperature 273–323 K, pooled without temperature/concentration correction";
pub const ATTRIBUTION: &str = "Contains information from nmrshiftdb2 (https://nmrshiftdb.nmr.uni-koeln.de), available under the nmrshiftdb2 Database License (https://svn.code.sf.net/p/nmrshiftdb2/code/trunk/snapshots/nmrshiftdb2datalicense.txt).";
pub const DATA_ACCESS: &str = "The derivative index and exact transformation method are available at https://github.com/Ameyanagi/ReShiki/tree/main/data/nmr and https://github.com/Ameyanagi/ReShiki/blob/main/crates/io/src/nmr/dataset.rs.";
pub const LIMITATIONS: &str = "Connectivity-only 2D environments do not distinguish E/Z or relative configurations, stereoisomers, or resolve diastereotopic H. Multiple attached H are an unresolved group median, not an assigned peak. Exchangeable H, charged/radical structures, metals and non-default isotope labels are unsupported. Reference spread is descriptive and is not a calibrated confidence interval.";
/// The solvent of the reference data, as shown next to results.
pub const SOLVENT_LABEL: &str = "CDCl₃";
/// Short notes on what the shift plot shows, one sentence each.
pub const PLOT_NOTES: [&str; 4] = [
    "The plot marks chemical shifts only.",
    "Stick heights do not show intensity or integration.",
    "J couplings, multiplets and second-order effects are not predicted.",
    "Clicking a shared label again selects its next atom.",
];
/// Why a site has no prediction when the engine gives no reason.
pub const NO_REFERENCE_DATA: &str = "No qualified reference data";
/// The request is not one whole molecule: nothing, part of several, or several.
pub const SELECT_ONE_MOLECULE: &str = "Select one whole molecule to predict NMR shifts";
/// The note on a ¹H row for several attached H without a limitation.
const UNRESOLVED_GROUP: &str = "Unresolved attached-H group; not a stereospecific peak assignment";

#[derive(Debug, Clone)]
#[cfg_attr(
    any(target_arch = "wasm32", test),
    derive(Serialize, serde::Deserialize)
)]
pub struct Request {
    pub source: Document,
    pub atom_ids: Vec<u64>,
    pub fingerprint: String,
}
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(any(target_arch = "wasm32", test), derive(serde::Deserialize))]
pub struct Row {
    pub atom_id: u64,
    pub hydrogen_ids: Vec<u64>,
    pub hydrogen_count: u8,
    pub radius: Option<u8>,
    pub statistics: Option<Statistics>,
    /// A missing-data reason or a caution on a retained numerical prediction.
    pub limitation: Option<String>,
    /// A broad reference match; [`Self::limitation`] then says so.
    pub broad: bool,
}
impl Row {
    /// The script-facing note, including the unresolved ¹H group reminder.
    pub fn note(&self, nucleus: Nucleus) -> Option<&str> {
        self.limitation
            .as_deref()
            .or((nucleus == Nucleus::H1 && self.hydrogen_count > 1).then_some(UNRESOLVED_GROUP))
    }

    /// The limitation shown alongside the report's displayed precision.
    pub fn display_limitation(&self, nucleus: Nucleus) -> Option<std::borrow::Cow<'_, str>> {
        if self.broad
            && let Some(statistics) = &self.statistics
        {
            return Some(
                format!(
                    "Broad match · SD {} ppm",
                    nucleus.format_ppm(statistics.standard_deviation)
                )
                .into(),
            );
        }
        self.limitation.as_deref().map(std::borrow::Cow::Borrowed)
    }

    /// A finite predicted median suitable for plotting and drawing labels.
    pub fn shift(&self) -> Option<f64> {
        self.statistics
            .as_ref()
            .map(|statistics| statistics.median)
            .filter(|shift| shift.is_finite())
    }

    pub fn has_statistics(&self) -> bool {
        self.statistics.is_some()
    }
}
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(any(target_arch = "wasm32", test), derive(serde::Deserialize))]
pub struct Report {
    pub nucleus: Nucleus,
    pub atom_ids: Vec<u64>,
    pub fingerprint: String,
    pub rows: Vec<Row>,
    pub method: String,
    pub data_version: String,
    pub conditions: String,
    pub limitations: String,
    pub attribution: String,
}
impl Report {
    /// Count rows with reference statistics, including nonfinite medians.
    pub fn supported_count(&self) -> usize {
        self.rows.iter().filter(|row| row.has_statistics()).count()
    }

    /// Finite shifts with their original row indices, in report order.
    pub fn shifts(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| row.shift().map(|shift| (index, shift)))
    }
}

/// Predicts `nucleus` shifts for scripts: for the molecule the atoms `ids`
/// belong to, or for the whole drawing with `None`, which must then be exactly
/// one molecule. IDs that are not atoms select nothing.
pub fn predict_drawing(
    document: &Document,
    ids: Option<&[u64]>,
    nucleus: Nucleus,
) -> Result<Shifts, String> {
    let selection = match ids {
        Some(ids) => document.expand_abbreviation_selection(ids),
        // The whole drawing leaves out Illustration molecules.
        None => document
            .atoms
            .iter()
            .filter(|a| a.purpose.is_chemical())
            .map(|a| a.id)
            .collect(),
    };
    let count = reactions::molecules(document, &selection).len();
    if count != 1 {
        let part = if ids.is_some() {
            "the given IDs cover"
        } else {
            "this drawing has"
        };
        return Err(format!(
            "NMR prediction needs exactly one molecule; {part} {count}"
        ));
    }
    let request = prepare(document, ids.unwrap_or_default())?;
    Ok(Shifts::from(predict(&request, nucleus)?))
}

pub fn prepare(document: &Document, selection: &[u64]) -> Result<Request, String> {
    document.validate()?;
    let selection = if selection.is_empty() {
        // The whole drawing leaves out Illustration molecules.
        document
            .atoms
            .iter()
            .filter(|a| a.purpose.is_chemical())
            .map(|a| a.id)
            .collect::<Vec<_>>()
    } else {
        document.expand_abbreviation_selection(selection)
    };
    let components = reactions::molecules(document, &selection);
    let [atom_ids] = components.as_slice() else {
        return Err(SELECT_ONE_MOLECULE.into());
    };
    if atom_ids.len() > core::MAX_ATOMS {
        return Err("NMR prediction supports at most 128 atoms".into());
    }
    // Reject before copying a component or scheduling concrete prediction.
    let fingerprint = fingerprint(document, atom_ids)?;
    let source = editing::analysis_document(document, atom_ids);
    if source
        .atoms
        .iter()
        .any(|a| a.attachment.is_some() || !a.centroid.is_empty())
    {
        return Err(
            "NMR does not support multi-centre or unresolved abbreviation attachments".into(),
        );
    }
    Ok(Request {
        source,
        atom_ids: atom_ids.clone(),
        fingerprint,
    })
}

/// A presentation-independent identity for linked results. Position, projection
/// paint, labels, atom-map numbers and collapsed abbreviation visibility are
/// excluded. Stored atom/bond chemistry and stable IDs are retained. Generic
/// dependencies in these connected components reject; unrelated components do
/// not change a pending or completed prediction identity.
pub fn fingerprint(document: &Document, ids: &[u64]) -> Result<String, String> {
    if crate::generic::component_intersects(document, ids) {
        return Err(
            "Expand generic structures before predicting NMR for this molecular component".into(),
        );
    }
    let wanted: std::collections::BTreeSet<_> = ids.iter().copied().collect();
    let mut atoms: Vec<_> = document
        .atoms
        .iter()
        .filter(|a| wanted.contains(&a.id))
        .collect();
    atoms.sort_by_key(|a| a.id);
    if atoms.len() != wanted.len() {
        return Err("NMR-linked atom was removed".into());
    }
    let atoms: Vec<_> = atoms
        .into_iter()
        .map(|a| {
            (
                &a.id,
                &a.element,
                &a.isotope,
                &a.charge,
                &a.radical_electrons,
                &a.explicit_h,
                &a.no_implicit,
                &a.aromatic,
                &a.stereo,
                &a.attachment,
                &a.centroid,
            )
        })
        .collect();
    let mut bonds: Vec<_> = document
        .bonds
        .iter()
        .filter(|b| wanted.contains(&b.a) || wanted.contains(&b.b))
        .map(|b| {
            let display = if b.projection || b.order == 4 {
                "plain"
            } else if matches!(b.display.as_str(), "wedge" | "hollow_wedge" | "bold") {
                "wedge"
            } else if matches!(b.display.as_str(), "hash" | "hashed") {
                "hash"
            } else if b.display == "wavy" {
                "wavy"
            } else {
                "plain"
            };
            (
                b.a,
                b.b,
                b.order,
                display,
                &b.stereo,
                &b.stereo_atoms,
                b.stereo_authoritative,
            )
        })
        .collect();
    bonds.sort_by_key(|b| (b.0, b.1, b.2));
    let bytes = serde_json::to_vec(&(atoms, bonds))
        .map_err(|e| format!("Could not identify NMR chemistry: {e}"))?;
    Ok(core::identity_digest(&bytes))
}

const BUNDLED_ROWS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/index.rows.deflate"));
const BUNDLED_KEYS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/index.keys"));

/// Restore the original TSV, including its provenance, for the same parser
/// used by external indexes. Each NUL marks one 32-byte environment code.
fn bundled_tsv() -> Option<String> {
    use std::fmt::Write;
    let rows = miniz_oxide::inflate::decompress_to_vec(BUNDLED_ROWS).ok()?;
    let mut parts = std::str::from_utf8(&rows).ok()?.split('\0');
    let mut text = String::with_capacity(rows.len() + 2 * BUNDLED_KEYS.len());
    text.push_str(parts.next()?);
    for key in BUNDLED_KEYS.as_chunks::<32>().0 {
        for byte in key {
            write!(text, "{byte:02x}").ok()?;
        }
        text.push_str(parts.next()?);
    }
    Some(text)
}

static BUNDLED: OnceLock<Result<Index, String>> = OnceLock::new();
pub fn bundled_index() -> Result<&'static Index, String> {
    BUNDLED
        .get_or_init(|| {
            let text = bundled_tsv().ok_or("The bundled NMR index could not be read")?;
            parse_index(&text)
        })
        .as_ref()
        .map_err(Clone::clone)
}
pub fn parse_index(text: &str) -> Result<Index, String> {
    if text.len() > 32 * 1024 * 1024 {
        return Err("NMR index exceeds 32 MiB".into());
    }
    let mut index = Index::default();
    for (line_number, line) in text.lines().enumerate() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let fields: Vec<_> = line.split('\t').collect();
        let [nucleus, radius, code, support, median, sd, minimum, maximum] = fields.as_slice()
        else {
            return Err(format!("Invalid NMR index row {}", line_number + 1));
        };
        let nucleus = match *nucleus {
            "1H" => Nucleus::H1,
            "13C" => Nucleus::C13,
            _ => return Err("Unsupported NMR index nucleus".into()),
        };
        let radius: u8 = radius.parse().map_err(|_| "Invalid NMR index radius")?;
        if !(core::MIN_RADIUS..=core::MAX_RADIUS).contains(&radius)
            || code.len() != 64
            || !code.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Incompatible NMR index encoding".into());
        }
        let stats = Statistics {
            support: support.parse().map_err(|_| "Invalid NMR support")?,
            median: median.parse().map_err(|_| "Invalid NMR median")?,
            standard_deviation: sd.parse().map_err(|_| "Invalid NMR spread")?,
            minimum: minimum.parse().map_err(|_| "Invalid NMR minimum")?,
            maximum: maximum.parse().map_err(|_| "Invalid NMR maximum")?,
        };
        if !stats.validate()
            || index
                .entries
                .insert((nucleus, radius, code.to_string()), stats)
                .is_some()
        {
            return Err("Invalid or duplicate NMR index entry".into());
        }
    }
    if !text
        .lines()
        .any(|line| line == format!("# encoder={}", core::ENCODER))
        || index.entries.is_empty()
    {
        return Err("NMR index requires a compatible versioned encoder".into());
    }
    Ok(index)
}

/// The editor has already isolated the selected molecule. Keep its drawing
/// IDs and fingerprint intact so a late answer can be checked against edits.
#[cfg(any(target_arch = "wasm32", test))]
pub fn browser_respond(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let (request, nucleus): (Request, Nucleus) =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid NMR request: {e}"))?;
    serde_json::to_vec(&predict(&request, nucleus)).map_err(|e| e.to_string())
}

pub fn predict(request: &Request, nucleus: Nucleus) -> Result<Report, String> {
    let deadline = Environment::deadline();
    let molecule = document::prepare(&request.source).map_err(|e| e.to_string())?;
    let environment = Environment::new(&molecule.state.graph)?;
    let predictions = bundled_index()?.predict(&environment, nucleus, deadline)?;
    let rows = predictions
        .into_iter()
        .map(
            |Prediction {
                 site,
                 radius,
                 statistics,
                 limitation,
                 broad,
             }| {
                Ok(Row {
                    atom_id: *molecule
                        .ids
                        .get(site.parent)
                        .ok_or("Missing NMR atom identity")?,
                    hydrogen_ids: site
                        .explicit_hydrogens
                        .iter()
                        .map(|&a| molecule.ids.get(a).copied().ok_or("Missing NMR H identity"))
                        .collect::<Result<_, _>>()?,
                    hydrogen_count: site.count,
                    radius,
                    statistics,
                    limitation,
                    broad,
                })
            },
        )
        .collect::<Result<Vec<_>, String>>()?;
    if rows.is_empty() {
        return Err(format!(
            "This molecule has no supported {} sites",
            nucleus.label()
        ));
    }
    Ok(Report {
        nucleus,
        atom_ids: request.atom_ids.clone(),
        fingerprint: request.fingerprint.clone(),
        rows,
        method: core::METHOD.into(),
        data_version: DATA_VERSION.into(),
        conditions: CONDITIONS.into(),
        limitations: LIMITATIONS.into(),
        attribution: ATTRIBUTION.into(),
    })
}

pub fn to_tsv(report: &Report) -> String {
    let mut output = format!(
        "# PREDICTED {} chemical shifts (ppm)\n# {}\n# {}\n# {}\n# {}\n# {}\n# {}\nAtom ID\tH count\tPredicted ppm\tSphere radius\tReference molecules\tObserved SD ppm\tObserved min ppm\tObserved max ppm\tLimitations\n",
        report.nucleus.label(),
        report.method,
        report.data_version,
        report.conditions,
        report.limitations,
        report.attribution,
        DATA_ACCESS
    );
    for row in &report.rows {
        let [median, sd, min, max, support] = row
            .statistics
            .as_ref()
            .map(|s| {
                [
                    report.nucleus.format_ppm(s.median),
                    report.nucleus.format_ppm(s.standard_deviation),
                    report.nucleus.format_ppm(s.minimum),
                    report.nucleus.format_ppm(s.maximum),
                    s.support.to_string(),
                ]
            })
            .unwrap_or_default();
        output.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            row.atom_id,
            if report.nucleus == Nucleus::H1 {
                row.hydrogen_count.to_string()
            } else {
                String::new()
            },
            median,
            row.radius.map(|r| r.to_string()).unwrap_or_default(),
            support,
            sd,
            min,
            max,
            row.display_limitation(report.nucleus)
                .or_else(|| row.note(report.nucleus).map(std::borrow::Cow::Borrowed))
                .unwrap_or_default()
        ));
    }
    output
}

#[cfg(test)]
mod tests;
