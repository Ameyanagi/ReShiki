//! Static molecular meshes for slide presentations and 3D printing.

mod glb;
mod stl;
pub use glb::animation::{AnimatedGlb, AnimatedOrbitalGlb, OrbitalGlbFrame};

use reshiki_model::{
    document::Document,
    models3d::{Model3d, export_geometry},
};

pub const GLB_LABEL: &str = "3D model (GLB)";

#[derive(Debug, Clone, Copy)]
pub enum Format {
    Glb,
    /// Binary STL with the longest axis-aligned dimension in millimeters.
    Stl {
        longest_mm: f32,
    },
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Glb => "glb",
            Self::Stl { .. } => "stl",
        }
    }
}

/// Export the model's geometry and orientation, independent of its page placement.
pub fn encode(doc: &Document, model: &Model3d, format: Format) -> Result<Vec<u8>, String> {
    let geometry = match format {
        Format::Glb => export_geometry::glb_geometry(doc, model)?,
        Format::Stl { .. } => export_geometry::geometry(doc, model)?,
    };
    match format {
        Format::Glb => glb::encode(&geometry, model.style),
        Format::Stl { longest_mm } => stl::encode(&geometry, longest_mm),
    }
}
