//! Format-specific copy. Conversion is side-effect free; the application checks
//! the originating document before publishing the prepared representations.
use super::{CDX_TYPES, LIMIT, Representation};
use crate::{document::Document, engine::LocalEngine, export, payload};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, sync::Arc};
mod chemdoodle;

const TEXT: &str = "public.utf8-plain-text";
const NAME_REASON: &str = "Name needs one complete molecule or a charge-balanced salt.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyFormat {
    Png,
    Svg,
    Pdf,
    Glb,
    Stl,
    Mol,
    Smiles,
    Smarts,
    Inchi,
    Name,
    Cdxml,
    Cdx,
    Rxn,
    ReactionSmiles,
    ChemDoodleReaction,
}
impl CopyFormat {
    pub const ALL: [Self; 15] = [
        Self::Png,
        Self::Svg,
        Self::Pdf,
        Self::Glb,
        Self::Stl,
        Self::Mol,
        Self::Smiles,
        Self::Smarts,
        Self::Inchi,
        Self::Name,
        Self::Cdxml,
        Self::Cdx,
        Self::Rxn,
        Self::ReactionSmiles,
        Self::ChemDoodleReaction,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Svg if !super::available() => "SVG text",
            Self::Svg => "SVG",
            Self::Pdf => "PDF",
            Self::Glb => reshiki_io::model_export::GLB_LABEL,
            Self::Stl => "STL",
            Self::Mol => "MOL",
            Self::Smiles => "SMILES",
            Self::Smarts => "SMARTS",
            Self::Inchi => "InChI",
            Self::Name => "Name",
            Self::Cdxml => "CDXML",
            Self::Cdx => "CDX",
            Self::Rxn => "RXN · V3000",
            Self::ReactionSmiles => "Reaction SMILES",
            Self::ChemDoodleReaction => "ChemDoodle JSON · reaction",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Pdf => "pdf",
            Self::Glb => "glb",
            Self::Stl => "stl",
            Self::Mol => "mol",
            Self::Smiles => "smiles",
            Self::Smarts => "smarts",
            Self::Inchi => "inchi",
            Self::Name => "name",
            Self::Cdxml => "cdxml",
            Self::Cdx => "cdx",
            Self::Rxn => "rxn",
            Self::ReactionSmiles => "rsmi",
            Self::ChemDoodleReaction => "chemdoodle-reaction",
        }
    }

    pub fn is_reaction(self) -> bool {
        matches!(
            self,
            Self::Rxn | Self::ReactionSmiles | Self::ChemDoodleReaction
        )
    }

    pub fn is_molecular(self) -> bool {
        matches!(
            self,
            Self::Mol | Self::Smiles | Self::Smarts | Self::Inchi | Self::Name
        )
    }

    pub fn is_chemical(self) -> bool {
        self.is_molecular() || self.is_reaction()
    }

    pub fn is_model_file(self) -> bool {
        matches!(self, Self::Glb | Self::Stl)
    }

    /// Availability of a clipboard transport, separate from conversion support.
    /// A browser can put no PDF or CDX on its clipboard.
    pub fn available(self) -> bool {
        if self.is_model_file() {
            return !cfg!(target_arch = "wasm32") && super::available();
        }
        if cfg!(target_arch = "wasm32") {
            !matches!(self, Self::Pdf | Self::Cdx)
        } else {
            super::available() || !matches!(self, Self::Png | Self::Pdf | Self::Cdx)
        }
    }

    /// Cheap menu checks only. The existing exporters still validate chemistry
    /// and reject features the chosen format cannot preserve.
    pub fn unavailable_reason(self, doc: &Document) -> Option<&'static str> {
        if doc.object_ids().next().is_none() {
            return Some("There is nothing to copy.");
        }
        if self.is_model_file() {
            return (!self.available()).then_some(
                "GLB and STL file copy needs the desktop clipboard. Use Export to save a file.",
            );
        }
        if !self.available() {
            return Some(if cfg!(target_arch = "wasm32") {
                "Browsers cannot put PDF or CDX on the clipboard; use Export, or copy CDXML for ChemDraw."
            } else {
                "PNG, PDF and CDX need native clipboard support; use Export."
            });
        }
        if self != Self::Smarts
            && (self.is_chemical() || matches!(self, Self::Cdxml | Self::Cdx))
            && doc.has_smarts()
        {
            return Some("Use Copy as SMARTS to preserve query constraints.");
        }
        if self == Self::Name {
            return name_reason(doc);
        }
        if self.is_molecular() {
            if doc.atoms.is_empty() {
                return Some("Select atoms to copy a chemical structure.");
            }
            if !doc.reactions.is_empty() {
                return Some("For molecular formats, select a molecule from the reaction.");
            }
        }
        if self.is_reaction() {
            return reaction_reason(doc).or_else(|| {
                (self == Self::ChemDoodleReaction)
                    .then(|| chemdoodle::reason(doc))
                    .flatten()
            });
        }
        None
    }

    /// A naming snapshot must retain every bond of its source molecule.
    pub fn unavailable_reason_for_selection(
        self,
        source: &Document,
        snapshot: &Document,
    ) -> Option<&'static str> {
        self.unavailable_reason(snapshot).or_else(|| {
            if self != Self::Name {
                return None;
            }
            let atoms: std::collections::HashSet<_> =
                snapshot.atoms.iter().map(|atom| atom.id).collect();
            source
                .bonds
                .iter()
                .any(|bond| atoms.contains(&bond.a) != atoms.contains(&bond.b))
                .then_some(NAME_REASON)
        })
    }
}

fn name_reason(doc: &Document) -> Option<&'static str> {
    let connected = doc.atoms.first().is_some_and(|atom| {
        crate::molecule_names::component(doc, atom.id).len() == doc.atoms.len()
    });
    (!doc.reactions.is_empty() || !(connected || crate::molecule_names::charge_balanced_salt(doc)))
        .then_some(NAME_REASON)
}

fn reaction_reason(doc: &Document) -> Option<&'static str> {
    let [reaction] = doc.reactions.as_slice() else {
        return Some("Reaction formats need one complete defined reaction.");
    };
    if reaction.reactants.is_empty() || reaction.products.is_empty() {
        return Some("Assign reactants and products in Reactions before copying.");
    }
    let participants: std::collections::HashSet<_> = reaction
        .reactants
        .iter()
        .chain(&reaction.products)
        .chain(&reaction.agents)
        .flat_map(|participant| participant.atoms.iter().copied())
        .collect();
    if doc
        .atoms
        .iter()
        .any(|atom| !participants.contains(&atom.id))
    {
        return Some("Select only the defined reaction, including all its participants.");
    }
    None
}

/// The ordinary Copy selection rules also retain required attachment and
/// abbreviation members. Unselected molecules are never added implicitly.
pub fn selection_or_drawing(doc: &Document, selected: &[u64]) -> Document {
    if selected.is_empty() {
        Document {
            science: crate::science::for_figures(doc),
            ..doc.clone()
        }
    } else {
        crate::editing::selection(doc, selected)
    }
}

/// Chemical formats may infer one clear reaction without changing the drawing.
/// Inspect the source as well, since selection can prune incomplete explicit roles.
/// Illustration objects are never chemical; a reaction leaves out Reference
/// molecules too.
pub fn chemical_snapshot<'a>(
    source: &Document,
    snapshot: &'a Document,
) -> Result<Cow<'a, Document>, &'static str> {
    use crate::purpose::{Purpose, only};
    let Some(reaction) = crate::reactions::copy_reaction(source, snapshot)? else {
        return Ok(only(snapshot, Purpose::is_chemical));
    };
    let chemistry = only(snapshot, Purpose::is_chemistry);
    if chemistry.reactions.as_slice() == std::slice::from_ref(&reaction) {
        return Ok(chemistry);
    }
    // A catalytic cycle selected with the scheme stays out of its reaction.
    let cycled = crate::cycles::part_ids(source);
    let prune = !reaction.ids().iter().any(|id| cycled.contains(id));
    let mut chemical = chemistry.into_owned();
    chemical.reactions = vec![reaction];
    if prune && chemical.all_ids().iter().any(|id| cycled.contains(id)) {
        let keep: Vec<u64> = chemical
            .all_ids()
            .into_iter()
            .filter(|id| !cycled.contains(id))
            .collect();
        chemical = crate::editing::selection(&chemical, &keep);
    }
    Ok(Cow::Owned(chemical))
}

/// Choose the explicit chemical-text payload without changing source roles or
/// expanding the copied selection. Ambiguous or incomplete reactions fail.
pub fn chemical_text_snapshot(
    source: &Document,
    snapshot: &Document,
) -> Result<(CopyFormat, Document), &'static str> {
    let chemical = chemical_snapshot(source, snapshot)?;
    let format = if chemical.reactions.is_empty() {
        CopyFormat::Smiles
    } else {
        CopyFormat::ChemDoodleReaction
    };
    Ok((format, chemical.into_owned()))
}

/// Preserve the refresh and fallback used by the former ordinary Copy text.
/// This also resolves attached arrow geometry included in reaction JSON.
pub async fn prepare_chemical_text(
    engine: LocalEngine,
    snapshot: Document,
    format: CopyFormat,
) -> Result<PreparedCopy, String> {
    #[cfg(target_arch = "wasm32")]
    if format != CopyFormat::Name
        && let Some(copy) = super::worker::prepare_chemical_text(&snapshot, format).await?
    {
        return Ok(copy);
    }
    prepare_chemical_text_local(engine, snapshot, format).await
}

pub(super) async fn prepare_chemical_text_local(
    engine: LocalEngine,
    snapshot: Document,
    format: CopyFormat,
) -> Result<PreparedCopy, String> {
    let (snapshot, notice) = match export::checked_document(&engine, snapshot.clone()).await {
        Ok(checked) => (checked, None),
        Err(error) => (
            snapshot,
            Some(format!("Chemistry could not be refreshed: {error}")),
        ),
    };
    let mut copy = prepare_as_local(engine, snapshot, format, Default::default()).await?;
    if let Some(notice) = notice {
        copy.notices.insert(0, notice);
    }
    Ok(copy)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreparedCopy {
    pub format: CopyFormat,
    pub notices: Vec<String>,
    representations: Vec<Representation>,
    pub(super) text: Option<String>,
    // Only the native application creates this payload. Worker picture and
    // chemistry messages continue to serialize just their representations.
    #[serde(skip)]
    model_file: Option<Arc<Vec<u8>>>,
}
impl PreparedCopy {
    /// Also usable for an explicit text-only handoff on platforms without the
    /// native clipboard helper. No credentials or external service are involved.
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }
}

/// Prepare a known chemical name without invoking the local generator.
pub fn prepare_name(name: String) -> PreparedCopy {
    let markup = crate::typography::name_markup(&name);
    PreparedCopy {
        format: CopyFormat::Name,
        notices: Vec::new(),
        representations: super::name::representations(&name, &markup),
        text: Some(name),
        model_file: None,
    }
}

/// Keep model bytes in memory until the editor confirms the copy is current.
pub fn prepare_model_file(format: CopyFormat, bytes: Vec<u8>) -> Result<PreparedCopy, String> {
    if !format.is_model_file() || bytes.is_empty() {
        return Err("No 3D model file was prepared".into());
    }
    Ok(PreparedCopy {
        format,
        notices: Vec::new(),
        representations: Vec::new(),
        text: None,
        model_file: Some(Arc::new(bytes)),
    })
}

/// Prepare the complete chosen payload before touching the existing clipboard.
/// Warnings are retained; a failed conversion never falls back to another format.
/// `pictures` applies to PNG, SVG and PDF.
pub async fn prepare_as(
    engine: LocalEngine,
    original: Document,
    format: CopyFormat,
    pictures: super::Pictures,
) -> Result<PreparedCopy, String> {
    #[cfg(target_arch = "wasm32")]
    if format != CopyFormat::Name
        && let Some(copy) = super::worker::prepare_as(&original, format, pictures).await?
    {
        return Ok(copy);
    }
    prepare_as_local(engine, original, format, pictures).await
}

pub(super) async fn prepare_as_local(
    engine: LocalEngine,
    original: Document,
    format: CopyFormat,
    pictures: super::Pictures,
) -> Result<PreparedCopy, String> {
    if format.is_model_file() {
        return Err("Choose a stored 3D model to copy".into());
    }
    original.validate()?;
    // Conversion remains usable offline even without a native clipboard (e.g.
    // for an explicit manual handoff). Availability is enforced by the UI/write.
    if original.all_ids().is_empty() {
        return Err("There is nothing to copy".into());
    }
    if format == CopyFormat::Name {
        if let Some(reason) = name_reason(&original) {
            return Err(reason.into());
        }
        let identity =
            crate::task::spawn_blocking(move || crate::naming::document_identity(&original))
                .await
                .map_err(|error| format!("Could not prepare the molecule for naming: {error}"))??;
        let record = crate::naming::generate_name(&identity, crate::naming::Cancel::default())
            .await
            .map_err(|error| error.to_string())?;
        return record
            .systematic_name
            .map(prepare_name)
            .ok_or_else(|| "The local generator returned no supported systematic name".into());
    }
    if format.is_reaction() {
        if let Some(reason) = reaction_reason(&original) {
            return Err(reason.into());
        }
    } else if format.is_molecular() {
        if original.atoms.is_empty() {
            return Err("Select or draw a molecule before copying".into());
        }
        if !original.reactions.is_empty() {
            return Err(
                "Select a molecule, or use RXN / Reaction SMILES for a defined reaction".into(),
            );
        }
    }

    let mut notices = Vec::new();
    let mut native = None;
    let (bytes, text) = if format == CopyFormat::ChemDoodleReaction {
        let output = crate::task::spawn_blocking(move || chemdoodle::write(&original))
            .await
            .map_err(|error| format!("Could not prepare ChemDoodle JSON: {error}"))??;
        notices.push("Reaction structure and roles copied as ChemDoodle JSON. Captions, drawing styles and other artwork are not included; keep the native drawing.".into());
        (output.as_bytes().to_vec(), Some(output))
    } else if matches!(format, CopyFormat::Png | CopyFormat::Svg | CopyFormat::Pdf) {
        let (doc, notice) = export::figure_document(&engine, original).await?;
        let doc = doc.current();
        notices.extend(notice);
        let (figure, notice, reshiki_data) = crate::task::spawn_blocking(move || {
            let envelope = payload::encode(&doc)?;
            let fits = envelope.len() <= payload::EMBED_LIMIT;
            let drawing = (pictures.editable && fits).then_some(envelope.as_slice());
            let figure = super::clipboard_figure(&doc, format.code(), pictures, drawing)?;
            let notice = (pictures.editable && !fits)
                .then_some("Picture copied without the editable drawing (too large)");
            // When the picture leaves the drawing out, ReShiki's own data
            // still pastes it back, within the same limit. A browser would
            // put it in the HTML picture other apps paste, so it has none.
            let native = (!pictures.editable && fits && !cfg!(target_arch = "wasm32"))
                .then(|| serde_json::to_vec(&payload::visible(&doc)))
                .transpose()
                .map_err(|e| e.to_string())?;
            Ok::<_, String>((figure, notice, native))
        })
        .await
        .map_err(|error| format!("Could not render clipboard figure: {error}"))??;
        native = reshiki_data;
        notices.extend(figure.detail);
        notices.extend(notice.map(str::to_owned));
        let bytes = figure.bytes;
        let text = (format == CopyFormat::Svg)
            .then(|| String::from_utf8(bytes.clone()).map_err(|error| error.to_string()))
            .transpose()?;
        (bytes, text)
    } else {
        if format.is_molecular()
            && (!original.annotations.is_empty()
                || !original.arrows.is_empty()
                || !original.graphics.is_empty())
        {
            notices.push("Chemical structure copied; captions, arrows and other drawing objects are not included in this format".into());
        }
        // Match ordinary editable Copy: external drawings carry visible ink,
        // not theme-dependent palette references or a page background.
        let doc = if matches!(format, CopyFormat::Cdxml | CopyFormat::Cdx) {
            crate::canvas_theme::for_paste(
                crate::depth_appearance::materialize(&original).into_owned(),
                crate::canvas_theme::CanvasTheme::Light,
            )
        } else {
            original
        };
        let mut request = crate::engine::Request::molecule("export", doc);
        request.format = Some(format.code().into());
        let response = engine.request(request).await?;
        notices.extend(response.warnings);
        let output = response.output.ok_or("No data was exported")?;
        if format == CopyFormat::Cdx {
            (
                STANDARD.decode(&output).map_err(|_| "Invalid CDX output")?,
                None,
            )
        } else {
            (output.as_bytes().to_vec(), Some(output))
        }
    };
    let mut copy = from_output(format, bytes, text, notices)?;
    copy.representations
        .extend(native.map(|bytes| Representation::new(super::NATIVE, &bytes)));
    Ok(copy)
}

fn from_output(
    format: CopyFormat,
    bytes: Vec<u8>,
    text: Option<String>,
    notices: Vec<String>,
) -> Result<PreparedCopy, String> {
    if bytes.is_empty() {
        return Err("No data was exported".into());
    }
    let kinds: &[&str] = match format {
        CopyFormat::Png => &["public.png"],
        CopyFormat::Svg => &["public.svg-image"],
        CopyFormat::Pdf => &["com.adobe.pdf"],
        CopyFormat::Mol => &["com.mdli.molfile"],
        CopyFormat::Smiles => &["org.opensmiles.smiles"],
        CopyFormat::Cdxml => &["chemical/x-cdxml"],
        CopyFormat::Cdx => &CDX_TYPES,
        CopyFormat::Inchi
        | CopyFormat::Smarts
        | CopyFormat::Glb
        | CopyFormat::Stl
        | CopyFormat::Name
        | CopyFormat::Rxn
        | CopyFormat::ReactionSmiles
        | CopyFormat::ChemDoodleReaction => &[],
    };
    let count = kinds.len() + usize::from(text.is_some());
    if bytes.len() > LIMIT / count.max(1) {
        return Err("Combined clipboard representations exceed 64 MB".into());
    }
    let mut representations: Vec<_> = if kinds.is_empty() {
        Vec::new()
    } else {
        Representation::aliases(kinds, STANDARD.encode(&bytes).into()).collect()
    };
    if let Some(text) = &text {
        representations.push(Representation::new(TEXT, text.as_bytes()));
    }
    Ok(PreparedCopy {
        format,
        notices,
        representations,
        text,
        model_file: None,
    })
}

/// Publish a prepared payload using the same native clipboard transport as
/// ordinary Copy. All conversion and representation checks have already passed.
pub async fn write_prepared(copy: PreparedCopy) -> Result<Vec<String>, String> {
    if let Some(bytes) = copy.model_file {
        #[cfg(any(target_os = "macos", windows, target_os = "linux"))]
        {
            super::model_files::write(copy.format.code(), bytes).await?;
            return Ok(copy.notices);
        }
        #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
        {
            drop(bytes);
            return Err("GLB and STL file copy needs the desktop clipboard".into());
        }
    }
    super::invoke("write", &copy.representations).await?;
    Ok(copy.notices)
}

#[cfg(test)]
mod tests;
