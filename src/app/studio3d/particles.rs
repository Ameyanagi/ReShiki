//! Per-tab nanoparticle inputs. The generated sites back both the readout
//! and Create. The source document never owns them.
pub(super) use super::structure::nanoparticle::NanoparticleShape as Shape;
use super::structure::{Bond3, Structure, len3, nanoparticle::NanoparticleGeometry, sub3};
use std::{cell::OnceCell, sync::Arc};

pub(super) const SECTION: &str = "Nanoparticles";
pub(super) const PRESETS: [(&str, &str); 6] = [
    ("Pt", "2.775"),
    ("Au", "2.88"),
    ("Ag", "2.89"),
    ("Cu", "2.56"),
    ("Fe", "2.48"),
    ("C", "1.42"),
];

impl Shape {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Fcc => "FCC sphere",
            Self::Bcc => "BCC sphere",
            Self::Hcp => "HCP sphere",
            Self::Cuboctahedron => "Cuboctahedron",
            Self::TruncatedOctahedron => "Truncated octahedron",
            Self::Icosahedron => "Mackay icosahedron",
            Self::TruncatedIcosahedron => "Truncated icosahedron",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Edit {
    Shape(Shape),
    Preset(&'static str, &'static str),
    Element(String),
    Spacing(String),
    Radius(String),
    Shells(String),
}

#[derive(Clone)]
pub(super) struct Builder {
    pub shape: Shape,
    pub element: String,
    pub spacing: String,
    pub radius: String,
    pub shells: String,
    // Keep separate material choices for filled particles and hollow cages.
    other_element: String,
    other_spacing: String,
    // A newly created tab reuses the sites until an input changes.
    preview: OnceCell<Result<Arc<Particle>, String>>,
}

impl Default for Builder {
    fn default() -> Self {
        Self {
            shape: Shape::Fcc,
            element: "Pt".into(),
            spacing: "2.775".into(),
            radius: "6".into(),
            shells: "1".into(),
            other_element: "C".into(),
            other_spacing: "1.42".into(),
            preview: OnceCell::new(),
        }
    }
}

impl Builder {
    pub fn edit(&mut self, edit: Edit) {
        match edit {
            Edit::Shape(shape) => {
                if (shape == Shape::TruncatedIcosahedron)
                    != (self.shape == Shape::TruncatedIcosahedron)
                {
                    std::mem::swap(&mut self.element, &mut self.other_element);
                    std::mem::swap(&mut self.spacing, &mut self.other_spacing);
                }
                self.shape = shape;
            }
            Edit::Preset(element, spacing) => {
                self.element = element.into();
                self.spacing = spacing.into();
            }
            Edit::Element(value) => self.element = value,
            Edit::Spacing(value) => self.spacing = value,
            Edit::Radius(value) => self.radius = value,
            Edit::Shells(value) => self.shells = value,
        }
        self.preview.take();
    }

    pub fn preview(&self) -> Result<&Particle, &str> {
        self.preview
            .get_or_init(|| {
                let element = reshiki::chemistry::ELEMENTS
                    .iter()
                    .skip(1)
                    .find(|el| el.symbol.eq_ignore_ascii_case(self.element.trim()))
                    .ok_or("Enter an element symbol, such as Au.")?
                    .symbol;
                let spacing = self
                    .spacing
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| "Enter a distance in Å.")?;
                let (radius, shells) = match self.shape {
                    Shape::Fcc | Shape::Bcc | Shape::Hcp => (
                        self.radius
                            .trim()
                            .parse()
                            .map_err(|_| "Enter a cut radius in Å.")?,
                        0,
                    ),
                    Shape::TruncatedIcosahedron => (0., 0),
                    _ => (
                        0.,
                        self.shells
                            .trim()
                            .parse()
                            .map_err(|_| "Enter a positive whole number.")?,
                    ),
                };
                let sites = self.shape.generate(spacing, radius, shells)?;
                Ok(Arc::new(Particle {
                    shape: self.shape,
                    element,
                    spacing,
                    sites,
                }))
            })
            .as_ref()
            .map(Arc::as_ref)
            .map_err(String::as_str)
    }
}

pub(super) struct Particle {
    shape: Shape,
    pub element: &'static str,
    spacing: f64,
    pub sites: NanoparticleGeometry,
}

impl Particle {
    pub fn structure(&self) -> Structure {
        let positions = &self.sites.positions;
        let mut s = Structure::empty();
        s.name = format!(
            "{}{} · {}",
            self.element,
            positions.len(),
            self.shape.title()
        );
        s.atoms.reserve(positions.len());
        for &p in positions {
            s.add_atom(self.element, p, None);
        }
        // Only the fixed, 60-site carbon cage specifies edges. The other
        // shapes describe atom centers, with no molecular bond assignment.
        if self.shape == Shape::TruncatedIcosahedron && self.element == "C" {
            for (i, j) in self.sites.cage_edges(self.spacing) {
                // Truncation emits the two sites on each original edge
                // together. That retained segment is a hexagon–hexagon
                // bond. The other 60 edges surround the pentagons.
                let order = if i / 2 == j / 2 { 2 } else { 1 };
                s.bonds.push(Bond3::normalized(i, j, order));
            }
        }
        s
    }
}

impl NanoparticleGeometry {
    pub(super) fn cage_edges(&self, spacing: f64) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.positions.iter().enumerate().flat_map(move |(i, &p)| {
            self.positions
                .iter()
                .enumerate()
                .skip(i + 1)
                .filter_map(move |(j, &q)| {
                    ((len3(sub3(p, q)) - spacing).abs() < 1e-8).then_some((i, j))
                })
        })
    }
}

#[cfg(test)]
mod tests;
