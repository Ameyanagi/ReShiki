#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]

#[cfg(test)]
#[global_allocator]
static ALLOCATOR: reshiki_process_heap::allocation_metrics::MeasuredAllocator<std::alloc::System> =
    reshiki_process_heap::allocation_metrics::MeasuredAllocator::new(std::alloc::System);

pub mod abbreviations;
pub mod aromatic;
pub mod arrow_anchors;
pub mod arrow_labels;
pub mod arrows;
pub mod atom_labels;
pub mod atom_text;
pub mod attachments;
mod bond_joins;
pub mod bonds;
pub mod canvas_theme;
pub mod chains;
pub mod chemistry;
pub mod color_contrast;
pub mod common_groups;
pub mod compare;
pub mod compound_numbers;
pub mod crossings;
pub mod cycles;
pub mod depiction;
pub mod depth_appearance;
pub mod document;
pub mod editing;
pub mod equipment;
pub mod erasing;
pub mod fischer;
pub mod generic;
pub mod graphics;
pub mod grouping;
pub mod haworth;
pub mod highlights;
pub mod ionic;
pub mod joining;
pub mod layouts;
pub mod leaders;
pub mod ligands;
pub mod line_icons;
pub mod linked_properties;
pub mod materials3d;
pub mod models3d;
pub mod molecule_names;
pub mod ms_scissors;
pub mod orbital_levels;
pub mod pages;
pub mod palette;
pub mod pictures;
mod polygon;
pub mod projection;
pub mod purpose;
pub mod reaction_cleanup;
pub mod reaction_colors;
pub mod reaction_mapping;
pub mod reactions;
pub mod rear_opacity;
pub mod ring_arcs;
pub mod ring_fills;
pub mod rings;
pub mod scene;
pub mod science;
pub mod scientific;
pub mod selection_region;
pub mod shape_text;
pub mod stereo_groups;
pub mod stereochemistry;
pub mod storage;
pub mod style;
pub mod symbols;
pub mod templates;
pub mod theme_files;
pub mod theme_generator;
pub mod transaction;
pub mod typography;

#[cfg(test)]
mod parity_tests;
