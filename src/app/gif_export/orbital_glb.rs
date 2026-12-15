//! Actual saved orbital isosurfaces in a synchronized, multi-panel GLB scene.
use super::*;
use reshiki::{
    graphics::path_animation::frame_solids,
    model_export::{AnimatedOrbitalGlb, OrbitalGlbFrame},
    models3d::{export_geometry::Geometry, surface::mesh::Mesh},
};
use std::collections::HashMap;

struct MolecularFrame {
    solids: Geometry,
    center: [f32; 3],
}

#[derive(Default)]
struct Cache {
    geometry: HashMap<usize, Arc<MolecularFrame>>,
    orbitals: HashMap<usize, Arc<[Mesh; 2]>>,
}

pub(super) fn save(
    panels: &[OrbitalPanel],
    doc: &Document,
    fps: usize,
    sequence: &[usize],
    spin: f32,
    work: &Work,
    destination: &Path,
) -> Result<bool, String> {
    let fps = fps as f32;
    if panels.is_empty() || sequence.is_empty() {
        return Err("Select an orbital and reaction-path frames to export.".into());
    }
    let ts = panels
        .first()
        .ok_or("Missing orbital panel.")?
        .path
        .animation
        .ts;
    let mut movie = AnimatedOrbitalGlb::new(panels.iter().map(|p| p.label.clone()));
    let mut caches: Vec<_> = panels.iter().map(|_| Cache::default()).collect();
    let mut frame = 0;
    let mut poster = 0;
    for run in sequence.chunk_by(|a, b| a == b) {
        if work.state.load(Relaxed) == CANCELED {
            return Ok(false);
        }
        let &index = run.first().ok_or("Empty orbital GLB frame group.")?;
        // Resolve each path geometry once, including on the return pass. The
        // source's orbital cache resolves its exact nearest saved sample and
        // retains the full export mesh rather than the turning preview mesh.
        let mut resolved = Vec::with_capacity(panels.len());
        for (panel, cache) in panels.iter().zip(&mut caches) {
            if work.state.load(Relaxed) == CANCELED {
                return Ok(false);
            }
            let molecular = if let Some(frame) = cache.geometry.get(&index) {
                frame.clone()
            } else {
                let geometry = panel.path.geometry(index)?;
                let numbers = &geometry.frame.numbers;
                let positions = &geometry.frame.positions_angstrom;
                if numbers.len() != positions.len() || positions.is_empty() {
                    return Err("Invalid saved orbital-path geometry.".into());
                }
                // frame_solids and surface drawing center on heavy atoms,
                // falling back to all atoms for an all-hydrogen molecule.
                let heavy = numbers.iter().any(|&z| z != 1);
                let count = numbers.iter().filter(|&&z| !heavy || z != 1).count() as f32;
                let center = numbers
                    .iter()
                    .zip(positions)
                    .filter(|(z, _)| !heavy || **z != 1)
                    .fold([0.; 3], |[cx, cy, cz], (_, point)| {
                        let [x, y, z] = point.map(|v| v as f32 / count);
                        [cx + x, cy + y, cz + z]
                    });
                let solids = frame_solids(
                    &geometry,
                    doc,
                    panel.path.animation.style,
                    panel.path.animation.rotation,
                )?;
                let frame = Arc::new(MolecularFrame { solids, center });
                cache.geometry.insert(index, frame.clone());
                frame
            };
            #[cfg(test)]
            let start = std::time::Instant::now();
            let (look, meshes, sample) = if panel.path.has_orbital()
                && panel.path.animation.orbital.is_some()
            {
                let (figure, meshes) = panel.path.orbital(index, &mut cache.orbitals)?;
                #[cfg(test)]
                work.mesh_nanos
                    .fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
                let sample = cache
                    .orbitals
                    .iter()
                    .filter_map(|(&sample, cached)| Arc::ptr_eq(cached, &meshes).then_some(sample))
                    .min()
                    .ok_or("Missing cached orbital sample.")?;
                (figure.look, meshes, sample)
            } else {
                (
                    reshiki::models3d::surface::Look::default(),
                    Arc::new([Mesh::default(), Mesh::default()]),
                    0,
                )
            };
            resolved.push((molecular, look, meshes, sample));
        }
        let frames: Vec<_> = panels
            .iter()
            .zip(&resolved)
            .map(
                |(panel, (molecular, look, meshes, sample))| OrbitalGlbFrame {
                    geometry: &molecular.solids,
                    meshes: meshes.clone(),
                    sample: *sample,
                    center: molecular.center,
                    rotation: panel.path.animation.rotation,
                    colors: reshiki::models3d::surface::draw::resolved_figure_colors(
                        doc,
                        *look,
                        doc.canvas_theme,
                    ),
                    look: *look,
                },
            )
            .collect();
        let next = frame + run.len();
        let key = movie.frame(frame as f32 / fps, (next - 1) as f32 / fps, &frames)?;
        if index == ts {
            poster = key;
        }
        frame = next;
        work.completed.store(frame, Relaxed);
    }
    let Some(bytes) = movie.finish(sequence.len() as f32 / fps, spin, poster, || {
        work.state.load(Relaxed) == CANCELED
    })?
    else {
        return Ok(false);
    };
    encode::commit(destination, &bytes, work)
}
