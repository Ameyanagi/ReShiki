//! Stored parameters for a placed UV–visible spectrum figure.
pub use reshiki_qcdata::uv_vis::LineShape;
use serde::{Deserialize, Serialize};

const MAX_NAME_CHARS: usize = 200;
const MAX_METHOD_CHARS: usize = 100;

/// The transitions and presentation choices needed to rebuild a UV–vis
/// figure, and the calculation it came from. Validation takes place when
/// reading stored parameters, not while rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "UvFigureFields")]
pub struct UvFigure {
    pub name: String,
    pub method: String,
    /// The result key of the calculation, for the Outdated check.
    pub result: String,
    /// The molecule's attachment the result belongs to: duplicated molecules
    /// share result keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<u64>,
    /// The source molecule's identity (`science::molecule_key`): only a
    /// result for the same molecule can update the figure.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub molecule: String,
    /// The objects the figure was built from, this curve included. Paste
    /// renumbers them; a rebuild replaces exactly these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<u64>,
    /// Excitation energies in eV and oscillator strengths of the plotted transitions.
    pub bands: Vec<[f64; 2]>,
    pub shape: LineShape,
    /// Half-width in eV (at 1/e for Gaussian, at half height for Lorentzian bands).
    pub width_ev: f64,
    /// The short- and long-wavelength ends of the plot in nm.
    pub from_nm: f64,
    pub to_nm: f64,
    /// The range was fitted to the transitions, so Update fits it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_range: bool,
    /// Energy (eV) on the x axis instead of wavelength.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub energy_axis: bool,
}

impl Default for UvFigure {
    fn default() -> Self {
        Self {
            name: String::new(),
            method: String::new(),
            result: String::new(),
            attachment: None,
            molecule: String::new(),
            members: Vec::new(),
            bands: Vec::new(),
            shape: LineShape::Gaussian,
            width_ev: 0.4,
            from_nm: 200.,
            to_nm: 600.,
            auto_range: true,
            energy_axis: false,
        }
    }
}

impl UvFigure {
    pub const WIDTH_RANGE: std::ops::RangeInclusive<f64> = 0.05..=2.;
    pub const NM_RANGE: std::ops::RangeInclusive<f64> = 50.0..=2000.;
    /// TD-DFT jobs report up to a few thousand states; 20,000 bands cover
    /// them at about 0.9 MB of drawing JSON (two numbers each).
    pub const MAX_BANDS: usize = 20_000;

    /// An ascending wavelength range of at least 20 nm within 50–2000 nm.
    pub fn valid_range(from_nm: f64, to_nm: f64) -> bool {
        Self::NM_RANGE.contains(&from_nm)
            && Self::NM_RANGE.contains(&to_nm)
            && to_nm - from_nm >= 20.
    }

    /// Names longer than the stored limits are cut at a character boundary.
    pub fn trim_text(&mut self) {
        for (text, limit) in [
            (&mut self.name, MAX_NAME_CHARS),
            (&mut self.method, MAX_METHOD_CHARS),
        ] {
            if let Some((end, _)) = text.char_indices().nth(limit) {
                text.truncate(end);
            }
        }
    }

    pub fn caption(&self) -> String {
        let name = self.name.trim();
        let name = if name.is_empty() {
            "the molecule"
        } else {
            name
        };
        let shape = match self.shape {
            LineShape::Gaussian => "Gaussian bands, half-width at 1/e",
            LineShape::Lorentzian => "Lorentzian bands, half-width at half height",
        };
        format!(
            "Calculated UV–vis spectrum of {name} ({}, {shape} {} eV). Sticks show oscillator strengths.",
            self.method, self.width_ev,
        )
    }
}

#[derive(Deserialize)]
#[serde(default)]
struct UvFigureFields {
    name: String,
    method: String,
    result: String,
    attachment: Option<u64>,
    molecule: String,
    members: Vec<u64>,
    bands: Vec<[f64; 2]>,
    shape: LineShape,
    width_ev: f64,
    from_nm: f64,
    to_nm: f64,
    auto_range: bool,
    energy_axis: bool,
}

impl Default for UvFigureFields {
    fn default() -> Self {
        let UvFigure {
            name,
            method,
            result,
            attachment,
            molecule,
            members,
            bands,
            shape,
            width_ev,
            from_nm,
            to_nm,
            auto_range: _,
            energy_axis,
        } = UvFigure::default();
        // A stored figure without the flag kept the range it was given.
        Self {
            name,
            method,
            result,
            attachment,
            molecule,
            members,
            bands,
            shape,
            width_ev,
            from_nm,
            to_nm,
            auto_range: false,
            energy_axis,
        }
    }
}

impl TryFrom<UvFigureFields> for UvFigure {
    type Error = String;

    fn try_from(fields: UvFigureFields) -> Result<Self, Self::Error> {
        if fields.bands.len() > Self::MAX_BANDS {
            return Err(format!(
                "UV–vis figures may contain at most {} transitions",
                Self::MAX_BANDS
            ));
        }
        if fields.name.chars().count() > MAX_NAME_CHARS
            || fields.method.chars().count() > MAX_METHOD_CHARS
            || fields.result.chars().count() > 64
            || fields.molecule.chars().count() > 64
            || fields.members.len() > 4 * Self::MAX_BANDS + 200
        {
            return Err("UV–vis figure name, method or result key is too long".into());
        }
        if fields
            .bands
            .iter()
            .any(|&[energy, f]| !energy.is_finite() || energy <= 0. || !f.is_finite() || f < 0.)
        {
            return Err(
                "UV–vis transitions need positive energies and nonnegative strengths".into(),
            );
        }
        if !Self::valid_range(fields.from_nm, fields.to_nm) {
            return Err("UV–vis range must span at least 20 nm within 50–2000 nm".into());
        }
        if !Self::WIDTH_RANGE.contains(&fields.width_ev) {
            return Err("UV–vis band width must be between 0.05 and 2 eV".into());
        }
        Ok(Self {
            name: fields.name,
            method: fields.method,
            result: fields.result,
            attachment: fields.attachment,
            molecule: fields.molecule,
            members: fields.members,
            bands: fields.bands,
            shape: fields.shape,
            width_ev: fields.width_ev,
            from_nm: fields.from_nm,
            to_nm: fields.to_nm,
            auto_range: fields.auto_range,
            energy_axis: fields.energy_axis,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Point;
    use crate::graphics::{BracketSides, Graphic, GraphicKind, GraphicStyle};

    #[test]
    fn uv_parameters_belong_to_pen_paths_and_are_checked_when_read() {
        let mut graphic = Graphic::dragged(
            1,
            GraphicKind::Path,
            Point::default(),
            Point::new(100., 50.),
            GraphicStyle::default(),
            BracketSides::Both,
            false,
        );
        graphic.uv = Some(Box::new(UvFigure {
            result: "0123456789abcdef".into(),
            bands: vec![[4.2, 0.12]],
            ..UvFigure::default()
        }));
        graphic.validate().unwrap();
        let doc = crate::document::Document {
            graphics: vec![graphic.clone()],
            ..Default::default()
        };
        assert_eq!(doc.file_version(), crate::document::UV_FIGURES);
        let value = serde_json::to_value(&graphic).unwrap();
        assert_eq!(value["uv"]["bands"], serde_json::json!([[4.2, 0.12]]));
        assert_eq!(value["uv"]["shape"], "gaussian");
        assert!(value["uv"].get("energy_axis").is_none());
        assert_eq!(value["uv"]["auto_range"], true);
        assert!(value["uv"].get("attachment").is_none());
        assert_eq!(serde_json::from_value::<Graphic>(value).unwrap(), graphic);
        graphic.kind = GraphicKind::Line;
        assert_eq!(
            graphic.validate().unwrap_err(),
            "UV–vis figure parameters require a pen path"
        );
        graphic.kind = GraphicKind::Path;
        for broken in [
            UvFigure {
                width_ev: 0.,
                ..UvFigure::default()
            },
            UvFigure {
                from_nm: 300.,
                to_nm: 310.,
                ..UvFigure::default()
            },
            UvFigure {
                bands: vec![[-1., 0.1]],
                ..UvFigure::default()
            },
        ] {
            graphic.uv = Some(Box::new(broken));
            let value = serde_json::to_value(&graphic).unwrap();
            assert!(serde_json::from_value::<Graphic>(value).is_err());
        }
    }

    #[test]
    fn paste_renumbers_the_owned_members_and_drops_uncopied_ones() {
        let mut graphic = Graphic::dragged(
            1,
            GraphicKind::Path,
            Point::default(),
            Point::new(100., 50.),
            GraphicStyle::default(),
            BracketSides::Both,
            false,
        );
        graphic.uv = Some(Box::new(UvFigure {
            members: vec![1, 2, 3],
            molecule: "0123456789abcdef".into(),
            ..UvFigure::default()
        }));
        let mut doc = crate::document::Document {
            graphics: vec![graphic],
            ..Default::default()
        };
        let mapping = std::collections::HashMap::from([(1, 11), (2, 12)]);
        crate::editing::remap_ids(&mut doc, &mapping).unwrap();
        let uv = doc.graphics[0].uv.as_deref().unwrap();
        assert_eq!(uv.members, [11, 12]);
        let value = serde_json::to_value(&doc.graphics[0]).unwrap();
        assert_eq!(value["uv"]["members"], serde_json::json!([11, 12]));
        assert_eq!(value["uv"]["molecule"], "0123456789abcdef");
    }
}
