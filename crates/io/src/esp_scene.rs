//! Draw a density isosurface coloured by a second cube's electrostatic potential.
use crate::qcread::cube;
use reshiki_model::{
    document::Document,
    graphics::{energy_profile::EnergyProfileGeometry, path_animation},
    models3d::{
        self,
        surface::{
            draw,
            volume::{Esp, Kind, Volume},
        },
    },
    scene,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Options {
    pub iso: f32,
    pub range_eh_per_e: f32,
    pub mesh: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            iso: 0.002,
            range_eh_per_e: 0.05,
            mesh: false,
        }
    }
}

#[derive(Debug)]
pub enum Error {
    Invalid(String),
    Failed(String),
}

#[derive(Serialize)]
pub struct Rendered {
    pub svg: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh: Option<Mesh>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// The full-detail mesh used by the SVG, with unclamped vertex potentials.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mesh {
    schema_version: u8,
    iso: f32,
    range_eh_per_e: f32,
    units: Units,
    vertices: Vec<[f32; 3]>,
    faces: Vec<[u32; 3]>,
    esp: Vec<f32>,
}

#[derive(Serialize)]
struct Units {
    iso: &'static str,
    vertices: &'static str,
    esp: &'static str,
}

/// Read two compatible single-field cubes and draw their mapped surface.
pub fn render(density: &[u8], potential: &[u8], options: Options) -> Result<Rendered, Error> {
    for (name, value) in [
        ("iso", options.iso),
        ("rangeEhPerE", options.range_eh_per_e),
    ] {
        if !value.is_finite() || value <= 0. {
            return Err(Error::Invalid(format!(
                "{name} must be finite and positive"
            )));
        }
    }
    let mut warnings = Vec::new();
    let mut read = |name: &str, expected: &str, bytes: &[u8]| {
        // Use a neutral name so only the cube header identifies the field kind.
        let file = cube::read("field.cube", bytes)
            .map_err(|error| Error::Invalid(format!("{name}: {error}")))?;
        let [field] = file.fields.as_slice() else {
            return Err(Error::Invalid(format!("{name}: expected one field")));
        };
        let kind = match field.data().kind {
            Kind::Scalar => None,
            Kind::Density => Some("density"),
            Kind::Potential => Some("ESP"),
            Kind::Orbital => Some("an orbital"),
            Kind::Gradient => Some("a gradient"),
        };
        match kind {
            None => warnings.push(format!(
                "No kind in the {name} header. Using {expected} from its argument position."
            )),
            Some(kind) if kind != expected => {
                return Err(Error::Invalid(format!(
                    "Expected {expected} in {name}. Its header identifies {kind}."
                )));
            }
            Some(_) => {}
        }
        Ok((file.geometry, field.clone()))
    };
    let (geometry, density) = read("density.cube", "density", density)?;
    let (other, potential) = read("esp.cube", "ESP", potential)?;
    if !Volume::same_geometry(&geometry, &other) {
        return Err(Error::Invalid(
            "The density and ESP cubes must describe the same atom geometry".into(),
        ));
    }

    let mut volume = Volume {
        geometry: geometry.clone(),
        fields: vec![density, potential],
        placed: None,
        snapshot: None,
        panels: vec![],
        computed: None,
    };
    let mut placement = volume
        .placement(0)
        .ok_or_else(|| Error::Invalid("The density cube has no field to draw".into()))?;
    placement.iso = options.iso;
    placement.esp = Some(Esp {
        field: 1,
        limit: Some(options.range_eh_per_e),
    });
    volume.placed = Some(placement);
    let build = volume
        .build()
        .ok_or_else(|| Error::Invalid("The ESP grid does not cover the density grid".into()))?;
    let key = draw::volume_key(&build);
    let meshes = match draw::registered(key) {
        Some(meshes) => meshes,
        None => {
            let meshes = build
                .meshes(geometry.numbers.len())
                .map_err(Error::Failed)?;
            draw::register(key, meshes.clone());
            meshes
        }
    };
    let [mesh, _] = meshes.as_ref();
    if mesh.triangles.is_empty() {
        return Err(Error::Failed(
            "There is no density surface at this isovalue".into(),
        ));
    }
    let samples = mesh.esp.as_ref().ok_or_else(|| {
        Error::Failed("The density surface has no electrostatic potential samples".into())
    })?;
    let geometry = EnergyProfileGeometry {
        bonds: crate::crystal::molecule_bonds(&geometry.numbers, &geometry.positions_angstrom)
            .into_iter()
            .map(|(a, b)| [a, b])
            .collect(),
        frame: (*geometry).clone(),
        forming: vec![],
        breaking: vec![],
    };
    let (mut doc, mut model) = path_animation::scratch(&geometry, &Document::default())
        .ok_or_else(|| Error::Failed("The cube's atom geometry cannot be drawn".into()))?;
    model.volume = Some(volume);
    doc.models.push(model);
    let ink = models3d::primitives(&doc);
    let svg = scene::svg_of(&doc, ink, None);
    Ok(Rendered {
        svg: scene::inline_ids(&svg, None),
        mesh: options.mesh.then(|| Mesh {
            schema_version: 1,
            iso: options.iso,
            range_eh_per_e: options.range_eh_per_e,
            units: Units {
                iso: "bohr^-3",
                vertices: "angstrom",
                esp: "Eh/e",
            },
            vertices: mesh.positions.clone(),
            faces: mesh.triangles.clone(),
            esp: samples.values.clone(),
        }),
        warnings,
    })
}
