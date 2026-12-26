//! The built-in catalogue: data in assets/pieces, read the same way as any
//! user's piece.
use super::format::{Category, Clip, Definition, Gender, Joint, PlugFamily, parse};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, OnceLock},
};

struct Source {
    id: &'static str,
    text: &'static str,
    definition: OnceLock<Option<Arc<Definition>>>,
    header: OnceLock<Option<Header>>,
}
impl Source {
    fn definition(&'static self) -> Option<Arc<Definition>> {
        self.definition
            .get_or_init(|| parse(self.text).ok().map(Arc::new))
            .clone()
    }
    fn header(&'static self) -> Option<&'static Header> {
        self.header
            .get_or_init(|| serde_json::from_str(self.text).ok())
            .as_ref()
    }
}

// Read only interface metadata here. Ignored artwork is tokenized without
// constructing a JSON tree or parsing/validating its SVG paths. Full definitions
// still pass the ordinary strict parser before they can be returned to a caller.
#[derive(Deserialize)]
struct Header {
    category: Category,
    #[serde(default)]
    joints: Vec<Joint>,
    #[serde(default)]
    clip: Option<Clip>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum AdapterFamily {
    Taper,
    Plug(PlugFamily),
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct AdapterInterface {
    pub family: AdapterFamily,
    pub gender: Gender,
}
impl AdapterInterface {
    fn of(joint: &Joint) -> Self {
        Self {
            family: match joint {
                Joint::Taper { .. } => AdapterFamily::Taper,
                Joint::Plug { family, .. } => AdapterFamily::Plug(*family),
            },
            gender: joint.gender(),
        }
    }
}

pub(super) struct AdapterPath {
    source: &'static Source,
    pub near: &'static Joint,
    pub far: &'static Joint,
}
impl AdapterPath {
    pub fn definition(&self) -> Option<Arc<Definition>> {
        self.source.definition()
    }
}

/// Paths retain catalogue, near-joint and far-joint precedence. Only family and
/// gender are indexed; the solver still applies the exact nominal/tolerance rules.
pub(super) fn adapter_paths(
    near: AdapterInterface,
    far: AdapterInterface,
) -> &'static [AdapterPath] {
    type Index = HashMap<(AdapterInterface, AdapterInterface), Vec<AdapterPath>>;
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            let mut index = Index::new();
            for source in FILES.iter() {
                let Some(header) = source.header() else {
                    continue;
                };
                if header.category != Category::Adapter {
                    continue;
                }
                for a in &header.joints {
                    for b in &header.joints {
                        if a.id() != b.id() {
                            index
                                .entry((AdapterInterface::of(a), AdapterInterface::of(b)))
                                .or_default()
                                .push(AdapterPath {
                                    source,
                                    near: a,
                                    far: b,
                                });
                        }
                    }
                }
            }
            index
        })
        .get(&(near, far))
        .map_or(&[], Vec::as_slice)
}

pub(super) fn clip(size: &str) -> Option<Arc<Definition>> {
    FILES.iter().find_map(|source| {
        source
            .header()?
            .clip
            .as_ref()
            .filter(|clip| clip.size == size)?;
        source.definition()
    })
}

// The manifest fixes catalogue and adapter precedence. Share the text, but
// keep header and full definition parsing lazy for each individual piece.
static FILES: LazyLock<Vec<Source>> = LazyLock::new(|| {
    #[cfg(feature = "compressed-assets")]
    static TEXT: LazyLock<Box<str>> = LazyLock::new(|| {
        let packed = include_bytes!(concat!(env!("OUT_DIR"), "/pieces.deflate"));
        let bytes = miniz_oxide::inflate::decompress_to_vec(packed).unwrap_or_default();
        String::from_utf8(bytes)
            .unwrap_or_default()
            .into_boxed_str()
    });
    #[cfg(not(feature = "compressed-assets"))]
    static TEXT: &str = include_str!(concat!(env!("OUT_DIR"), "/pieces"));

    include_str!("builtin.txt")
        .lines()
        .zip(TEXT.split_terminator('\0'))
        .map(|(id, text)| Source {
            id,
            text,
            definition: OnceLock::new(),
            header: OnceLock::new(),
        })
        .collect()
});

/// Every built-in piece, in catalogue order. A file that fails its own check
/// is a build error caught by the tests, so it is left out here.
pub fn catalogue() -> &'static [Arc<Definition>] {
    static CATALOGUE: OnceLock<Vec<Arc<Definition>>> = OnceLock::new();
    CATALOGUE.get_or_init(|| FILES.iter().filter_map(Source::definition).collect())
}

/// A built-in piece by ID.
pub fn find(id: &str) -> Option<Arc<Definition>> {
    FILES.iter().find(|source| source.id == id)?.definition()
}

#[cfg(test)]
mod tests {
    #[test]
    fn hose_connectors_seat_nominal_hose_and_compression_ends() {
        use crate::document::{Document, Point};
        use crate::equipment::{placed, solve};

        let mut doc = Document::default();
        let mut add = |id, name| {
            doc.graphics.push(placed::graphic(
                id,
                super::find(name).unwrap(),
                Point::default(),
                1.,
            ));
        };
        add(1, "reshiki/compression-union-1-4");
        add(2, "reshiki/gas-hose-connector-1-4");
        add(3, "reshiki/hose-1-4");
        let joint = |piece: u64, name: &str| solve::JointRef {
            piece,
            joint: name.into(),
        };
        let seat =
            solve::connect(&mut doc, &[2], &joint(1, "right"), &joint(2, "compression")).unwrap();
        assert!(matches!(seat.offer, solve::Offer::Seat));
        let seat = solve::connect(&mut doc, &[3], &joint(2, "hose"), &joint(3, "a")).unwrap();
        assert!(matches!(seat.offer, solve::Offer::Seat));
        solve::check(&mut doc, None);
        assert_eq!(doc.seats.len(), 2);

        let half = super::find("reshiki/gas-hose-connector-1-2").unwrap();
        let hose = super::find("reshiki/hose-1-2").unwrap();
        for definition in [half, hose] {
            assert!(definition.joints.iter().all(|port| {
                matches!(port, super::Joint::Plug { size_mm, .. } if *size_mm == 12.7)
            }));
        }
    }

    #[test]
    fn compression_cross_seats_four_tubes_independently() {
        use crate::document::{Document, Point};
        use crate::equipment::{eval::Value, placed, solve};

        for (cross, tubing, od_mm, id_mm) in [
            ("1-4", "compression-tube-60-1-4", 6.35, 4.57),
            ("1-2", "compression-tube-120-1-2", 12.7, 10.22),
        ] {
            let mut doc = Document::default();
            doc.graphics.push(placed::graphic(
                1,
                super::find(&format!("reshiki/compression-union-cross-{cross}")).unwrap(),
                Point::default(),
                1.,
            ));
            let tube = super::find(&format!("reshiki/{tubing}")).unwrap();
            let spec = tube.tube_spec.as_ref().unwrap();
            assert_eq!(spec.od_mm, od_mm);
            assert_eq!(spec.id_mm, Some(id_mm));
            assert_eq!(spec.ends, ["a", "b"]);
            assert_eq!(spec.length.fixed_mm, 0.);
            assert_eq!(spec.length.params, ["length"]);
            for (i, name) in ["left", "right", "up", "down"].into_iter().enumerate() {
                let id = i as u64 + 2;
                doc.graphics.push(placed::graphic(
                    id,
                    tube.clone(),
                    Point::new(100., 100.),
                    1.,
                ));
                let socket = solve::JointRef {
                    piece: 1,
                    joint: name.into(),
                };
                let tip = solve::JointRef {
                    piece: id,
                    joint: "a".into(),
                };
                let seat = solve::connect(&mut doc, &[id], &socket, &tip).unwrap();
                assert!(matches!(seat.offer, solve::Offer::Seat));
                assert_eq!(solve::partner(&doc, &socket), Some(tip));
            }
            solve::check(&mut doc, None);
            assert_eq!(doc.seats.len(), 4);
            let seats = doc.seats.clone();
            for id in 1..=5 {
                assert!(
                    solve::adjust::set(&mut doc, id, "view", Value::State("section".into()))
                        .unwrap()
                        .is_empty()
                );
            }
            solve::check(&mut doc, None);
            assert_eq!(doc.seats, seats);
        }
    }

    #[test]
    fn lightweight_headers_match_checked_catalogue_interfaces() {
        for source in super::FILES.iter() {
            let definition = source.definition().unwrap();
            let header = source.header().unwrap();
            assert_eq!(header.category, definition.category);
            assert_eq!(header.joints, definition.joints);
            assert_eq!(header.clip, definition.clip);
            assert!(std::sync::Arc::ptr_eq(
                &definition,
                &super::find(source.id).unwrap()
            ));
        }
    }

    #[test]
    #[ignore = "isolated cold catalogue lookup; run this filter alone with --test-threads=1"]
    fn isolated_find_parses_only_the_requested_definition() {
        let loaded = || {
            super::FILES
                .iter()
                .filter(|source| source.definition.get().is_some())
                .count()
        };
        assert_eq!(loaded(), 0);
        assert!(super::find("not/a-piece").is_none());
        assert_eq!(loaded(), 0);
        let first = super::find("reshiki/rbf-50-15").unwrap();
        assert_eq!(loaded(), 1);
        assert!(std::sync::Arc::ptr_eq(
            &first,
            &super::find("reshiki/rbf-50-15").unwrap()
        ));
        assert_eq!(loaded(), 1);
    }

    #[test]
    fn every_built_in_piece_passes_its_check() {
        assert_eq!(
            super::FILES.len(),
            include_str!("builtin.txt").lines().count()
        );
        let mut ids = std::collections::HashSet::new();
        for (i, source) in super::FILES.iter().enumerate() {
            let definition =
                super::parse(source.text).unwrap_or_else(|e| panic!("built-in piece {i}: {e}"));
            assert_eq!(definition.id, source.id);
            assert!(
                ids.insert(definition.id.clone()),
                "duplicate {}",
                definition.id
            );
        }
        assert_eq!(super::catalogue().len(), super::FILES.len());
    }

    #[cfg(feature = "compressed-assets")]
    #[test]
    fn packed_catalogue_preserves_every_source_byte() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/pieces");
        let mut size = 0;
        for source in super::FILES.iter() {
            let name = source.id.strip_prefix("reshiki/").unwrap();
            let path = root.join(format!("{name}.reshiki-piece"));
            let bytes = std::fs::read(path).unwrap();
            assert!(source.text.as_bytes() == bytes, "{name}");
            size += bytes.len();
        }
        assert!(include_bytes!(concat!(env!("OUT_DIR"), "/pieces.deflate")).len() * 4 < size);
    }

    #[test]
    fn the_straight_schlenk_sidearms_keep_the_s_type_valve_controls_and_ports() {
        for suffix in ["15", "15-left", "29", "29-left"] {
            let straight = super::find(&format!("reshiki/schlenk-tube-straight-{suffix}")).unwrap();
            let bent = super::find(&format!("reshiki/schlenk-tube-{suffix}")).unwrap();
            let straight_valve = straight.params.iter().find(|p| p.id() == "stopcock");
            let bent_valve = bent.params.iter().find(|p| p.id() == "stopcock");
            assert!(straight_valve.is_some(), "{suffix}");
            assert_eq!(straight_valve, bent_valve);
            for port in ["hose1", "hose2"] {
                let port_of = |definition: &super::Definition| {
                    definition
                        .joints
                        .iter()
                        .find(|joint| joint.id() == port)
                        .map(|joint| (joint.gender(), joint.dir()))
                };
                assert!(port_of(&straight).is_some(), "{suffix} {port}");
                assert_eq!(port_of(&straight), port_of(&bent));
            }
        }
    }

    #[test]
    fn compression_sizes_and_reducers_keep_exact_nominal_interfaces() {
        use crate::equipment::format::{Category, Gender, HoldKind, Joint, Param, PlugFamily};

        let sizes = [
            ("1-16", 1.5875, 7.),
            ("1-8", 3.175, 10.5),
            ("1-4", 6.35, 13.5),
            ("3-8", 9.525, 15.),
            ("6-mm", 6., 13.),
        ];
        let families = [
            "compression-tube-60",
            "compression-tube-120",
            "compression-tube-bend-90",
            "compression-union",
            "compression-elbow",
            "compression-tee",
            "compression-cap",
            "compression-bulkhead-union",
            "compression-bulkhead-union-bored-through",
        ];
        for (size, od, depth) in sizes {
            for family in families {
                let id = format!("reshiki/{family}-{size}");
                let piece = super::find(&id).unwrap_or_else(|| panic!("missing {id}"));
                assert_eq!(piece.category, Category::Other, "{id}");
                assert!(piece.keywords.iter().any(|word| word == "joint"), "{id}");
                assert!(piece.names.keys().all(|language| language == "en"), "{id}");
                assert!(
                    piece.params.iter().any(|param| matches!(
                        param,
                        Param::States { id, default, states, .. }
                            if id == "view" && default == "exterior"
                                && states.iter().any(|state| state.id == "section")
                    )),
                    "{id}"
                );
                let tube = family.starts_with("compression-tube");
                let through = family.ends_with("bored-through");
                if through {
                    assert!(piece.joints.is_empty(), "{id}");
                    let bore = piece.holds.iter().find(|hold| hold.id == "bore").unwrap();
                    assert_eq!(bore.kind, HoldKind::ThroughBore, "{id}");
                    assert_eq!(bore.diameter_mm.range(), [od; 2], "{id}");
                    assert!(bore.to[0] - bore.from[0] <= 60., "{id}");
                    assert!(bore.when.is_empty() && bore.part.is_none(), "{id}");
                } else {
                    assert!(!piece.joints.is_empty(), "{id}");
                }
                for joint in &piece.joints {
                    let Joint::Plug {
                        family,
                        gender,
                        size_mm,
                        insertion_mm,
                        ..
                    } = joint
                    else {
                        panic!("non-compression interface on {id}");
                    };
                    assert_eq!(*family, PlugFamily::Compression, "{id}");
                    assert_eq!(*size_mm, od, "{id}");
                    assert_eq!(*gender, if tube { Gender::M } else { Gender::F }, "{id}");
                    assert_eq!(*insertion_mm, if tube { None } else { Some(depth) }, "{id}");
                }
                if tube {
                    assert!(!piece.holds.is_empty(), "{id}");
                    for span in &piece.holds {
                        assert_eq!(span.kind, HoldKind::TubeSpan, "{id}");
                        assert_eq!(span.diameter_mm.range(), [od; 2], "{id}");
                    }
                }
            }
        }
        for (name, left, right) in [
            ("1-8-1-16", (3.175, 10.5), (1.5875, 7.)),
            ("1-4-1-8", (6.35, 13.5), (3.175, 10.5)),
            ("3-8-1-4", (9.525, 15.), (6.35, 13.5)),
            ("6-mm-1-4", (6., 13.), (6.35, 13.5)),
        ] {
            let id = format!("reshiki/compression-reducing-union-{name}");
            let piece = super::find(&id).unwrap();
            assert_eq!(piece.category, Category::Other, "{id}");
            assert_eq!(piece.joints.len(), 2, "{id}");
            for (end, (od, depth)) in [("left", left), ("right", right)] {
                let joint = piece.joints.iter().find(|joint| joint.id() == end).unwrap();
                assert!(
                    matches!(
                        joint,
                        Joint::Plug { family: PlugFamily::Compression, gender: Gender::F, size_mm, insertion_mm: Some(insertion), .. }
                            if *size_mm == od && *insertion == depth
                    ),
                    "{id} {end}"
                );
            }
        }
    }
}
