//! Localize and phase-align each occupied spin space across successive IRC geometries.
use super::super::{WalshDiagram, overlap, tracking};
use super::dense::Matrix;
use super::{IboTrack, channels, character, invalid, localize, occupied_rows};
use crate::{BasisSet, Error, Spin};

struct Previous {
    spin: Option<Spin>,
    // AO rows in track order.
    rows: Vec<f32>,
    start: usize,
}

impl WalshDiagram {
    /// Localize the worker's original occupied spaces, before canonical
    /// tracking can rotate a near-degenerate block across the Fermi level.
    /// Publish only after all samples and spin channels have succeeded.
    pub fn localize(
        &mut self,
        geometry: impl Fn(usize) -> Option<Vec<[f64; 3]>>,
        symbols: &[&str],
        canceled: impl Fn() -> bool,
    ) -> Result<(), Error> {
        let mut previous = Vec::<Previous>::new();
        let mut previous_xyz = vec![];
        let mut warnings = Vec::new();
        let mut tracks = Vec::<IboTrack>::new();
        let atoms = symbols.len();
        if self.frames.is_empty() || atoms == 0 {
            return Err(invalid());
        }
        for (sample, frame) in self.frames.iter().enumerate() {
            tracking::stopped(&canceled)?;
            let xyz = geometry(frame.path_index)
                .filter(|xyz| xyz.len() == atoms && xyz.iter().flatten().all(|x| x.is_finite()))
                .ok_or_else(invalid)?;
            let basis = frame.basis.as_ref().ok_or_else(invalid)?;
            let s = overlap::matrix(basis, &xyz, basis, &xyz, &canceled)?;
            let ao_atom: Vec<_> = basis
                .shells
                .iter()
                .flat_map(|s| std::iter::repeat_n(s.atom as usize, s.n_functions()))
                .collect();
            let n = ao_atom.len();
            if n == 0 {
                return Err(invalid());
            }
            let iao = localize::IaoBasis::new(&s, n)?;
            let cross = if sample == 0 {
                vec![]
            } else {
                overlap::matrix(
                    self.frames[sample - 1].basis.as_ref().ok_or_else(invalid)?,
                    &previous_xyz,
                    basis,
                    &xyz,
                    &canceled,
                )?
            };
            let channels = channels(frame)?;
            if sample > 0 && channels.len() != previous.len() {
                return Err(invalid());
            }
            let mut next = vec![];
            for (channel, (spin, spectrum, occupations)) in channels.into_iter().enumerate() {
                let electrons = if spin.is_some() { 1. } else { 2. };
                if spectrum.energies_hartree.len() != n
                    || occupations.len() != n
                    || spectrum.coefficients.len() != n * n
                    || spectrum.coefficients.iter().any(|x| !x.is_finite())
                {
                    return Err(invalid());
                }
                let rows = occupied_rows(occupations, electrons, frame.path_index)?;
                let count = rows.len();
                let old = previous.get(channel);
                if old.is_some_and(|p| {
                    p.spin != spin || p.rows.len() != count * n || cross.len() != n * n
                }) {
                    return Err(Error::Invalid(
                        "Occupied space changes dimension along the IRC".into(),
                    ));
                }
                let start = old.map_or(tracks.len(), |p| p.start);
                if count == 0 {
                    next.push(Previous {
                        spin,
                        rows: vec![],
                        start,
                    });
                    continue;
                }
                let occupied = iao.occupied(&spectrum.coefficients, &rows)?;
                let mut amps = starting_orbitals(&occupied, &iao, basis, old, &cross)?;
                localize::jacobi(&mut amps, &ao_atom, atoms, &canceled)?;
                if sample > 0 && sample + 1 == self.frames.len() {
                    let independent =
                        localize::seed(&occupied, &basis.shells).and_then(|mut fresh| {
                            localize::jacobi(&mut fresh, &ao_atom, atoms, &canceled)?;
                            Ok(localize::objective(&fresh, &ao_atom, atoms))
                        });
                    tracking::stopped(&canceled)?;
                    let continued = localize::objective(&amps, &ao_atom, atoms);
                    let index = frame.path_index;
                    let channel = match spin {
                        None => "",
                        Some(Spin::Alpha) => " (alpha spin)",
                        Some(Spin::Beta) => " (beta spin)",
                    };
                    // Compare the PM optima before resolving σ/π within bond pairs.
                    match independent {
                        Ok(score) if score - continued > 1e-5 * continued.max(1.) => warnings.push(format!(
                            "IBO-style localization depends on path direction at frame {index}{channel}: fresh endpoint score {score:.6}, continued score {continued:.6}")),
                        Err(e) => warnings.push(format!("Could not check IBO-style localization from a fresh seed at frame {index}{channel}: {e}")),
                        _ => {}
                    }
                }
                let pair_labels = super::pairs::resolve(&mut amps, &ao_atom, basis, &xyz);
                let ao = iao.inverse_root.mul(&amps);
                let local_rows: Vec<f32> = ao.values().iter().map(|&x| x as f32).collect();
                let (order, signs) = orient(&amps, old, &cross, &local_rows, &canceled)?;
                let mut aligned = Vec::with_capacity(n * count);
                for (i, (&j, sign)) in order.iter().zip(signs).enumerate() {
                    let amplitudes: Vec<_> = amps.col(j).iter().map(|v| *v as f32).collect();
                    let mut charges = vec![0.; atoms];
                    for (&a, &c) in ao_atom.iter().zip(&amplitudes) {
                        charges[a] += electrons as f32 * c * c;
                    }
                    let label = match &pair_labels[j] {
                        Some((pair, kind)) => character::bond(*pair, *kind, symbols),
                        None => character::characterize(
                            &amplitudes,
                            &charges,
                            electrons as f32,
                            basis,
                            &xyz,
                            symbols,
                        ),
                    };
                    if old.is_none() {
                        tracks.push(IboTrack {
                            spin,
                            changes: vec![],
                            transferred_charge: 0.,
                            transfer_frames: [frame.path_index; 2],
                            charges: Vec::with_capacity(atoms * self.frames.len()),
                            coefficients: Vec::with_capacity(n * self.frames.len()),
                        });
                    }
                    let t = &mut tracks[start + i];
                    t.record(label, &charges, frame.path_index, &self.frames);
                    aligned.extend(local_rows[j * n..(j + 1) * n].iter().map(|c| c * sign));
                    t.coefficients
                        .extend_from_slice(&aligned[i * n..(i + 1) * n]);
                }
                next.push(Previous {
                    spin,
                    rows: aligned,
                    start,
                });
            }
            previous = next;
            previous_xyz = xyz;
        }
        tracks.sort_by(|a, b| b.transferred_charge.total_cmp(&a.transferred_charge));
        self.ibo_empty = tracks.is_empty();
        self.ibos = tracks;
        self.ibo_warning = (!warnings.is_empty()).then(|| warnings.join(". "));
        Ok(())
    }
}

fn starting_orbitals(
    occupied: &Matrix,
    iao: &localize::IaoBasis,
    basis: &BasisSet,
    old: Option<&Previous>,
    cross: &[f64],
) -> Result<Matrix, Error> {
    let (n, count) = (occupied.nrows(), occupied.ncols());
    Ok(if let Some(p) = old {
        // Project the preceding IBOs onto this occupied space.
        // The closest orthogonal rotation preserves continuity
        // between equivalent local maxima (e.g. aromatic systems).
        let old_ao = Matrix::from_fn(n, count, |i, j| f64::from(p.rows[j * n + i]));
        let metric = Matrix::from_fn(n, n, |i, j| cross[i * n + j]);
        let projected = occupied
            .transpose()
            .mul(&iao.inverse_root)
            .mul(&metric.transpose())
            .mul(&old_ao);
        let row_major = projected.transpose();
        let (rotation, smallest) =
            tracking::polar(row_major.values(), count).ok_or_else(invalid)?;
        if smallest > 1e-6 {
            let rotation = Matrix::from_fn(count, count, |i, j| rotation[i * count + j]);
            occupied.mul(&rotation)
        } else {
            localize::seed(occupied, &basis.shells)?
        }
    } else {
        localize::seed(occupied, &basis.shells)?
    })
}

fn orient(
    amps: &Matrix,
    old: Option<&Previous>,
    cross: &[f64],
    local_rows: &[f32],
    canceled: &impl Fn() -> bool,
) -> Result<(Vec<usize>, Vec<f32>), Error> {
    let (n, count) = (amps.nrows(), amps.ncols());
    Ok(if let Some(p) = old {
        let overlaps = tracking::mo_overlaps(n, cross, &p.rows, local_rows, canceled)?;
        let order = tracking::assignment(&overlaps, count, canceled)?;
        let signs = order
            .iter()
            .enumerate()
            .map(|(i, &j)| {
                if overlaps[i * count + j] < 0. {
                    -1.
                } else {
                    1.
                }
            })
            .collect();
        (order, signs)
    } else {
        let signs = (0..count)
            .map(|j| {
                let col = amps.col(j);
                let max = col.iter().fold(0_f64, |m, v| m.max(v.abs()));
                if *col.iter().find(|v| v.abs() >= max - 1e-8).unwrap() < 0. {
                    -1.
                } else {
                    1.
                }
            })
            .collect::<Vec<_>>();
        ((0..count).collect(), signs)
    })
}
