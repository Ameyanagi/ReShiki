//! Read the single pinned PET checkpoint directly. The archive is never
//! deserialized. Only the offline index generator needs Python or PyTorch.

#[cfg(any(not(target_os = "macos"), test))]
use sha2::Digest;
use sha2::Sha256;
use std::{fs::File, io::Read, ops::Range, path::Path};

include!("layout.in");

pub(super) const WEIGHT_WORDS: usize = ARCHIVE_BYTES.div_ceil(4);

pub(crate) struct Weights<'a> {
    /// The backing storage belongs directly to the selected device. Only indexed
    /// tensor ranges contain usable f32 data. The gaps include ZIP headers.
    data: &'a mut [f32],
    pub(crate) baseline: [f32; 89],
    pub(crate) scale: f32,
    pub(crate) species: [i32; 95],
}

impl<'a> Weights<'a> {
    pub(super) fn open(path: &Path) -> Result<File, String> {
        let read_error = |err| format!("Failed to read PET checkpoint {}: {err}", path.display());
        let file = File::open(path).map_err(read_error)?;
        if file.metadata().map_err(read_error)?.len() != ARCHIVE_BYTES as u64 {
            return Err("Expected the official pet-oam-l-v0.1.1.ckpt file size".into());
        }

        Ok(file)
    }

    pub(super) fn read(mut file: File, data: &'a mut [f32]) -> Result<Self, String> {
        // Hash exactly the bytes that will be used, including all unused
        // entries and the directory, excluding the final partial word's pad.
        assert_eq!(data.len(), WEIGHT_WORDS);
        let bytes = &mut bytemuck::cast_slice_mut::<f32, u8>(data)[..ARCHIVE_BYTES];
        #[cfg(target_os = "macos")]
        let hash = std::thread::scope(|scope| {
            // CommonDigest.h, CC_SHA256_CTX. CC_LONG is a 32-bit unsigned
            // integer on both Apple architectures.
            #[derive(Default)]
            #[repr(C)]
            struct Context {
                count: [u32; 2],
                hash: [u32; 8],
                wbuf: [u32; 16],
            }
            unsafe extern "C" {
                fn CC_SHA256_Init(ctx: *mut Context) -> i32;
                fn CC_SHA256_Update(ctx: *mut Context, data: *const u8, len: u32) -> i32;
                fn CC_SHA256_Final(digest: *mut u8, ctx: *mut Context) -> i32;
            }
            // Read ahead directly into the final storage. The bounded queue
            // transfers borrows of disjoint, initialized regions in file order.
            let blocks = bytes.chunks_mut(4 * 1024 * 1024);
            let (tx, rx) = std::sync::mpsc::sync_channel::<&[u8]>(1);
            let reader = scope.spawn(move || {
                for block in blocks {
                    file.read_exact(block)?;
                    tx.send(block).expect("the receiver reads until EOF");
                }
                Ok::<_, std::io::Error>(())
            });
            let mut ctx = Context::default();
            let mut hash = sha2::digest::Output::<Sha256>::default();
            // SAFETY: All calls share one valid context, the blocks are at
            // most 4 MiB and the digest has the required 32 writable bytes.
            unsafe {
                CC_SHA256_Init(&mut ctx);
                for block in rx {
                    CC_SHA256_Update(&mut ctx, block.as_ptr(), block.len() as u32);
                }
                CC_SHA256_Final(hash.as_mut_ptr(), &mut ctx);
            }
            reader.join().unwrap().map(|()| hash)
        });
        #[cfg(not(target_os = "macos"))]
        let hash = file.read_exact(bytes).map(|()| Sha256::digest(&*bytes));
        let hash = hash.map_err(|err| format!("Failed to read PET checkpoint: {err}"))?;
        if format!("{hash:x}") != PET_WEIGHTS_SHA256 {
            return Err("Expected the official pet-oam-l-v0.1.1.ckpt SHA-256".into());
        }

        // The embedded NumPy composition array starts at an unaligned byte.
        let eight = |start| bytes[start..start + 8].try_into().unwrap();
        let baseline =
            std::array::from_fn(|i| f64::from_le_bytes(eight(BASELINE_BYTE + 8 * i)) as f32);
        let species =
            std::array::from_fn(|i| i64::from_le_bytes(eight(SPECIES_BYTE + 8 * i)) as i32);
        let scale = f32::from_le_bytes(bytes[SCALE_BYTE..SCALE_BYTE + 4].try_into().unwrap());
        #[cfg(target_endian = "big")]
        for value in data.iter_mut() {
            *value = f32::from_le_bytes(value.to_ne_bytes());
        }
        Ok(Self {
            data,
            baseline,
            scale,
            species,
        })
    }

    /// Fold the two adjacent affine maps in each edge compressor. Instead
    /// of a 1024/1536-wide concatenation per edge, compute
    /// D [dx, dy, dz, r] + table[element] + P message. In layer 0 the
    /// incoming message itself is an element lookup, so P is unnecessary.
    /// The original compression matrix has space for both P and the table.
    pub(crate) fn fold_edge_inputs(&mut self) {
        use crate::{blas::linear, program::EDGE};
        for layer in 0..3 {
            let name = format!("gnn_layers.{layer}");
            let proj = Self::offset(&format!("{name}.compress.0.weight"));
            let bias = Self::offset(&format!("{name}.compress.0.bias"));
            let weight = Self::offset(&format!("{name}.edge_embedder.weight"));
            let offset = Self::offset(&format!("{name}.edge_embedder.bias"));
            let species = if layer == 0 {
                Self::offset("edge_embedder.weight")
            } else {
                Self::offset(&format!("{name}.neighbor_embedder.weight"))
            };
            let w = &mut *self.data;
            let stride = if layer == 0 { 2 * EDGE } else { 3 * EDGE };
            let mut block = vec![0.; EDGE * EDGE];
            let mut features = vec![0.; 5 * EDGE];
            for i in 0..EDGE {
                let src = proj + i * stride;
                block[i * EDGE..(i + 1) * EDGE].copy_from_slice(&w[src..src + EDGE]);
                for j in 0..4 {
                    features[j * EDGE + i] = w[weight + 4 * i + j];
                }
                features[4 * EDGE + i] = w[offset + i];
            }
            let mut affine = vec![0.; 5 * EDGE];
            linear(&features, &block, &mut affine, 5, EDGE, EDGE, true);
            for i in 0..EDGE {
                let src = proj + i * stride + EDGE;
                block[i * EDGE..(i + 1) * EDGE].copy_from_slice(&w[src..src + EDGE]);
                for j in 0..4 {
                    w[weight + 4 * i + j] = affine[j * EDGE + i];
                }
                if layer > 0 {
                    w.copy_within(src + EDGE..src + 2 * EDGE, proj + i * EDGE);
                }
            }
            let mut table = vec![0.; 89 * EDGE];
            linear(
                &w[species..species + 89 * EDGE],
                &block,
                &mut table,
                89,
                EDGE,
                EDGE,
                true,
            );
            for row in table.as_chunks_mut::<EDGE>().0 {
                for i in 0..EDGE {
                    row[i] += affine[4 * EDGE + i];
                    if layer == 0 {
                        row[i] += w[bias + i];
                    }
                }
            }
            let start = proj + EDGE * EDGE;
            w[start..start + table.len()].copy_from_slice(&table);
        }
    }

    // For normalized features u,v, the original two outputs are
    // L u + R v + b and L v + R u + b. Use half as many multiplies:
    // (L+R)/2 (u+v) + b, then add or subtract (L-R)/2 (u-v).
    // Fold the normalization gain and shift into L, R and b first.
    pub(crate) fn fold_pair_inputs(&mut self) {
        use crate::program::EDGE;
        for layer in 0..3 {
            let gain = Self::range(&format!("combination_norms.{layer}.weight"));
            let offset = Self::range(&format!("combination_norms.{layer}.bias"));
            let w = Self::range(&format!("combination_mlps.{layer}.0.weight"));
            let b = Self::range(&format!("combination_mlps.{layer}.0.bias"));
            let mut shift = vec![0.; 2 * EDGE];
            crate::blas::linear(
                &self.data[offset.clone()],
                &self.data[w.clone()],
                &mut shift,
                1,
                2 * EDGE,
                2 * EDGE,
                true,
            );
            let mut block = vec![0.; 2 * EDGE * EDGE];
            for (i, &add) in shift.iter().enumerate() {
                self.data[b.start + i] += add;
                for j in 0..EDGE {
                    let src = w.start + i * 2 * EDGE + j;
                    let l = self.data[gain.start + j] * self.data[src];
                    let r = self.data[gain.start + j + EDGE] * self.data[src + EDGE];
                    self.data[w.start + i * EDGE + j] = 0.5 * (l + r);
                    block[i * EDGE + j] = 0.5 * (l - r);
                }
            }
            self.data[w.start + block.len()..w.end].copy_from_slice(&block);
            self.data[offset].fill(0.);
        }
    }

    // The last center block is immediately projected from 2048 to 512
    // by the node head: U(x+B h+b)+u = (Ux+u)+(UB h+Ub).
    pub(crate) fn fold_node_head(&mut self) {
        use crate::program::{EDGE, NODE};
        let b = Self::range("gnn_layers.2.trans.layers.1.center_mlp.w_out.bias");
        let w = Self::range("gnn_layers.2.trans.layers.1.center_mlp.w_out.weight");
        let projection = Self::range("node_heads.energy.0.0.weight");
        let linear = crate::blas::linear;
        let mut bias = vec![0.; EDGE];
        let mut combined = vec![0.; EDGE * 2 * NODE];
        linear(
            &self.data[b.clone()],
            &self.data[projection.clone()],
            &mut bias,
            1,
            NODE,
            EDGE,
            true,
        );
        linear(
            &self.data[projection],
            &self.data[w.clone()],
            &mut combined,
            EDGE,
            NODE,
            2 * NODE,
            false,
        );
        self.data[b.start..b.start + bias.len()].copy_from_slice(&bias);
        self.data[w.start..w.start + combined.len()].copy_from_slice(&combined);
    }

    // The first center residual is a fixed species embedding plus an
    // affine expansion of a 512-channel attention head. Factor the first
    // dense matrix down to this 512-channel input; keep the RMS denominator.
    pub(crate) fn fold_first_center(&mut self) {
        use crate::blas::linear;
        use crate::program::{EDGE, NODE};
        use rayon::prelude::*;
        const H: usize = 4 * NODE;
        let w = Self::range("gnn_layers.0.trans.layers.0.center_mlp.w_in.weight");
        let a = Self::range("gnn_layers.0.trans.layers.0.center_expansion.weight");
        let b = Self::range("gnn_layers.0.trans.layers.0.center_expansion.bias");
        let scale = Self::range("gnn_layers.0.trans.layers.0.norm_center_features.weight");
        let table = Self::range("node_embedders.0.weight");
        let gain = self.data[scale].to_vec();
        self.data[w.clone()]
            .par_chunks_exact_mut(NODE)
            .for_each(|row| {
                for (v, g) in row.iter_mut().zip(&gain) {
                    *v *= g;
                }
            });
        let mut base = self.data[table].to_vec();
        for row in base.as_chunks_mut::<NODE>().0 {
            for (v, z) in row.iter_mut().zip(&self.data[b.clone()]) {
                *v += z;
            }
        }
        let mut small = vec![0.; (EDGE + 89 + 1) * H];
        let (p, t) = small.split_at_mut(EDGE * H);
        linear(
            &self.data[w.clone()],
            &self.data[a],
            p,
            H,
            NODE,
            EDGE,
            false,
        );
        linear(
            &base,
            &self.data[w.clone()],
            &mut t[..89 * H],
            89,
            NODE,
            H,
            true,
        );
        self.data[w.start..w.start + small.len()].copy_from_slice(&small);
    }

    // Names come from the compiled model, never the checkpoint or user input.
    fn range(name: &str) -> Range<usize> {
        let index = TENSORS
            .binary_search_by(|entry| entry.0.cmp(name))
            .unwrap_or_else(|_| panic!("unknown PET tensor {name}"));
        let (_, offset, rows, columns) = TENSORS[index];
        offset..offset + rows * columns
    }

    /// Offset in f32 words, relative to the start of the uploaded buffer.
    pub(crate) fn offset(name: &str) -> usize {
        Self::range(name).start
    }

    pub(crate) fn len(name: &str) -> usize {
        Self::range(name).len()
    }

    #[cfg(test)]
    pub(crate) fn tensor(&self, name: &str) -> &[f32] {
        &self.data[Self::range(name)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_wrong_size() {
        let error = Weights::open(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/Cargo.toml"
        )))
        .err()
        .unwrap();
        assert!(error.contains("file size"));
    }

    #[test]
    fn layout_is_sorted_aligned_and_disjoint() {
        assert_eq!(TENSORS.len(), 166);
        assert!(TENSORS.windows(2).all(|pair| pair[0].0 < pair[1].0));
        let mut ranges = Vec::new();
        for &(name, offset, rows, columns) in TENSORS {
            assert_eq!(Weights::offset(name), offset);
            assert_eq!(Weights::len(name), rows * columns);
            assert_eq!(offset * 4 % 64, 0);
            let range = Weights::range(name);
            assert!(!range.is_empty() && range.end * 4 <= ARCHIVE_BYTES);
            ranges.push(range);
        }
        ranges.sort_unstable_by_key(|range| range.start);
        assert!(ranges.windows(2).all(|pair| pair[0].end <= pair[1].start));
    }

    #[test]
    #[ignore = "needs RESHIKI_PET_MODEL pointing to the official checkpoint"]
    fn matches_reference_parameters() {
        let path = std::env::var_os("RESHIKI_PET_MODEL").unwrap();
        let file = Weights::open(Path::new(&path)).unwrap();
        let mut storage = vec![0.; WEIGHT_WORDS];
        let weights = Weights::read(file, &mut storage).unwrap();
        let mut digest = Sha256::new();
        for &(name, ..) in TENSORS {
            digest.update(bytemuck::cast_slice::<f32, u8>(weights.tensor(name)));
        }
        digest.update(bytemuck::cast_slice::<i32, u8>(&weights.species));
        digest.update(bytemuck::cast_slice::<f32, u8>(&weights.baseline));
        digest.update(weights.scale.to_le_bytes());
        assert_eq!(format!("{:x}", digest.finalize()), REFERENCE_SHA256);
    }
}
