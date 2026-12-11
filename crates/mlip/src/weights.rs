//! Safe safetensors loader with fail-closed config & layer-shape validation,
//! cryptographic SHA-256 hashing of loaded bytes, and pre-split edge-MLP first-layer
//! weights for exact algebraic acceleration.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

const MAX_HEADER_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TensorDtype {
    F16,
    F32,
    F64,
    Other(usize),
}

#[derive(Debug, Clone)]
struct TensorEntry {
    dtype: TensorDtype,
    shape: Vec<usize>,
    start: usize,
    end: usize,
}

struct ParsedSafeTensors<'a> {
    metadata: HashMap<String, String>,
    tensors: HashMap<String, TensorEntry>,
    data: &'a [u8],
}

type ParsedHeader = (HashMap<String, String>, HashMap<String, TensorEntry>);

impl<'a> ParsedSafeTensors<'a> {
    fn parse_header_bytes(header_bytes: &[u8]) -> Result<ParsedHeader, LoadError> {
        let root: serde_json::Value = serde_json::from_slice(header_bytes)?;
        let obj = root
            .as_object()
            .ok_or_else(|| LoadError::SafeTensors("header must be a JSON object".into()))?;
        let mut metadata = HashMap::new();
        let mut tensors = HashMap::new();
        for (key, value) in obj {
            if key == "__metadata__" {
                if let Some(meta_obj) = value.as_object() {
                    for (mk, mv) in meta_obj {
                        if let Some(s) = mv.as_str() {
                            metadata.insert(mk.clone(), s.to_owned());
                        }
                    }
                }
                continue;
            }
            let entry = value.as_object().ok_or_else(|| {
                LoadError::SafeTensors(format!("tensor `{key}` must be an object"))
            })?;
            let dtype_str = entry
                .get("dtype")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| LoadError::SafeTensors(format!("tensor `{key}` missing dtype")))?;
            let dtype = match dtype_str {
                "F16" => TensorDtype::F16,
                "F32" => TensorDtype::F32,
                "F64" => TensorDtype::F64,
                "BF16" | "I16" | "U16" => TensorDtype::Other(2),
                "I32" | "U32" => TensorDtype::Other(4),
                "I64" | "U64" => TensorDtype::Other(8),
                "I8" | "U8" | "BOOL" => TensorDtype::Other(1),
                other => {
                    return Err(LoadError::UnsupportedDtype(format!("{key} ({other})")));
                }
            };
            let shape_val = entry
                .get("shape")
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| LoadError::SafeTensors(format!("tensor `{key}` missing shape")))?;
            let mut shape = Vec::with_capacity(shape_val.len());
            for dim in shape_val {
                let d = dim
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| {
                        LoadError::SafeTensors(format!("invalid shape dim in `{key}`"))
                    })?;
                shape.push(d);
            }
            let offsets = entry
                .get("data_offsets")
                .and_then(serde_json::Value::as_array)
                .filter(|a| a.len() == 2)
                .ok_or_else(|| {
                    LoadError::SafeTensors(format!("tensor `{key}` missing data_offsets"))
                })?;
            let start = offsets[0]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .ok_or_else(|| {
                    LoadError::SafeTensors(format!("invalid start offset in `{key}`"))
                })?;
            let end = offsets[1]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .ok_or_else(|| LoadError::SafeTensors(format!("invalid end offset in `{key}`")))?;
            let elem_bytes = match dtype {
                TensorDtype::F16 => 2usize,
                TensorDtype::F32 => 4usize,
                TensorDtype::F64 => 8usize,
                TensorDtype::Other(b) => b,
            };
            let n_elems = shape
                .iter()
                .try_fold(1usize, |acc, &d| acc.checked_mul(d))
                .ok_or_else(|| LoadError::SafeTensors(format!("shape overflow in `{key}`")))?;
            let expected_bytes = n_elems.checked_mul(elem_bytes).ok_or_else(|| {
                LoadError::SafeTensors(format!("byte length overflow in `{key}`"))
            })?;
            if end < start || end - start != expected_bytes {
                return Err(LoadError::SafeTensors(format!(
                    "tensor `{key}` byte range [{start}, {end}) does not match shape/dtype ({expected_bytes} bytes)"
                )));
            }
            tensors.insert(
                key.clone(),
                TensorEntry {
                    dtype,
                    shape,
                    start,
                    end,
                },
            );
        }
        Ok((metadata, tensors))
    }

    fn deserialize(bytes: &'a [u8]) -> Result<Self, LoadError> {
        if bytes.len() < 8 {
            return Err(LoadError::SafeTensors(
                "file smaller than 8-byte header length".into(),
            ));
        }
        let header_len_u64 = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        let header_len = usize::try_from(header_len_u64)
            .map_err(|_| LoadError::SafeTensors("header length overflow".into()))?;
        if header_len == 0
            || header_len > MAX_HEADER_BYTES
            || 8usize.saturating_add(header_len) > bytes.len()
        {
            return Err(LoadError::SafeTensors("invalid header length".into()));
        }
        let (metadata, tensors) = Self::parse_header_bytes(&bytes[8..8 + header_len])?;
        let data = &bytes[8 + header_len..];
        for (name, entry) in &tensors {
            if entry.end > data.len() {
                return Err(LoadError::SafeTensors(format!(
                    "tensor `{name}` offset {} exceeds file data length {}",
                    entry.end,
                    data.len()
                )));
            }
        }
        Ok(Self {
            metadata,
            tensors,
            data,
        })
    }

    fn tensor(&self, name: &str) -> Result<(&TensorEntry, &'a [u8]), LoadError> {
        let entry = self
            .tensors
            .get(name)
            .ok_or_else(|| LoadError::MissingTensor(name.to_string()))?;
        Ok((entry, &self.data[entry.start..entry.end]))
    }

    fn contains(&self, name: &str) -> bool {
        self.tensors.contains_key(name)
    }
}

/// Summary extracted quickly from a `.safetensors` header without loading weights.
#[derive(Debug, Clone)]
pub struct CheckpointSummary {
    pub config: ModelConfig,
    pub file_bytes: u64,
    pub compact_fp16: bool,
}

/// Read only the SafeTensors JSON header and validate the checkpoint config.
pub fn inspect_safetensors(path: impl AsRef<Path>) -> Result<CheckpointSummary, LoadError> {
    let mut file = File::open(path)?;
    let file_bytes = file.metadata()?.len();
    let mut len_buf = [0u8; 8];
    file.read_exact(&mut len_buf)?;
    let header_len_u64 = u64::from_le_bytes(len_buf);
    let header_len = usize::try_from(header_len_u64)
        .map_err(|_| LoadError::SafeTensors("header length overflow".into()))?;
    if header_len == 0
        || header_len > MAX_HEADER_BYTES
        || 8u64.saturating_add(header_len_u64) > file_bytes
    {
        return Err(LoadError::SafeTensors(
            "invalid safetensors header length".into(),
        ));
    }
    let mut header_bytes = vec![0u8; header_len];
    file.read_exact(&mut header_bytes)?;
    let (metadata, tensors) = ParsedSafeTensors::parse_header_bytes(&header_bytes)?;
    let config_json = metadata
        .get("config")
        .ok_or_else(|| LoadError::MissingMetadata("config".into()))?;
    let config: ModelConfig = serde_json::from_str(config_json)?;
    validate_config(&config)?;
    let compact_fp16 = tensors
        .get("model.gnn_stacks.0._edge_mlp.mlp.NN-0.weight")
        .is_some_and(|e| e.dtype == TensorDtype::F16);
    Ok(CheckpointSummary {
        config,
        file_bytes,
        compact_fp16,
    })
}

#[derive(Debug, Error)]
pub enum LoadError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("safetensors error: {0}")]
    SafeTensors(String),
    #[error("JSON metadata error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("missing metadata key `{0}`")]
    MissingMetadata(String),
    #[error("missing tensor `{0}`")]
    MissingTensor(String),
    #[error("unexpected shape for tensor `{name}`: expected {expected:?}, got {actual:?}")]
    BadShape {
        name: String,
        expected: Vec<usize>,
        actual: Vec<usize>,
    },
    #[error("unsupported tensor dtype for `{0}`")]
    UnsupportedDtype(String),
    #[error("unsupported model config: {0}")]
    UnsupportedConfig(String),
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelConfig {
    pub kind: String,
    pub conservative: bool,
    pub has_electrostatics: bool,
    pub has_charge_spin_cond: bool,
    pub zbl_node_aggregation: String,
    pub radius: f32,
    pub max_num_neighbors: usize,
    pub num_message_passing_steps: usize,
    pub latent_dim: usize,
    pub base_mlp_hidden_dim: usize,
    pub base_mlp_depth: usize,
    pub head_mlp_hidden_dim: usize,
    pub head_mlp_depth: usize,
    pub activation: String,
    pub mlp_norm: String,
    #[serde(default)]
    pub coulomb_constant: Option<f32>,
    #[serde(default)]
    pub direct_coulomb_erf_damping_sigma: Option<f32>,
    #[serde(default)]
    pub use_per_atom_spins: bool,
    pub zbl_p: i32,
    pub zbl_a_exp: f32,
    pub zbl_a_prefactor: f32,
    pub zbl_c: [f32; 4],
    pub zbl_d: [f32; 4],
    pub rbf_r_max: f32,
    pub rbf_prefactor: f32,
    #[serde(default)]
    pub rms_norm_eps: Option<f32>,
}

/// Either a zero-copy slice inside the backing file buffer (when 4-byte aligned little-endian F32)
/// or an owned `Vec<f32>` fallback (for F16/converted/split weights or unaligned tensors).
#[derive(Debug, Clone)]
pub enum FloatStorage {
    Mapped {
        data: Arc<Vec<u8>>,
        byte_offset: usize,
        len: usize,
    },
    Owned(Vec<f32>),
}

impl FloatStorage {
    #[inline]
    pub fn as_slice(&self) -> &[f32] {
        match self {
            Self::Mapped {
                data,
                byte_offset,
                len,
            } => {
                let bytes = &data[*byte_offset..*byte_offset + (*len * 4)];
                bytemuck::cast_slice(bytes)
            }
            Self::Owned(v) => v.as_slice(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LinearLayer {
    pub in_dim: usize,
    pub out_dim: usize,
    /// Row-major `(out_dim, in_dim)`.
    pub weight: FloatStorage,
    /// Exact binary16 bits of `weight` when the checkpoint stores it as FP16, so few-row
    /// GEMMs stream half the bytes.
    pub weight_f16: Option<Vec<u16>>,
    /// Length `out_dim`.
    pub bias: FloatStorage,
}

/// A frozen row-major weight matrix with its optional exact binary16 copy.
#[derive(Debug, Clone, Copy)]
pub struct WeightRef<'a> {
    pub f32: &'a [f32],
    pub f16: Option<&'a [u16]>,
}

impl<'a> WeightRef<'a> {
    pub fn new(f32: &'a [f32], f16: Option<&'a [u16]>) -> Self {
        // Opt-out for A/B timing and parity checks of the FP16 weight stream.
        static NO_F16: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let no_f16 = *NO_F16.get_or_init(|| std::env::var_os("RESHIKI_MLIP_NO_F16").is_some());
        Self {
            f32,
            f16: f16.filter(|_| !no_f16),
        }
    }
}

impl LinearLayer {
    pub fn weight_ref(&self) -> WeightRef<'_> {
        WeightRef::new(self.weight.as_slice(), self.weight_f16.as_deref())
    }
}

#[derive(Debug, Clone)]
pub struct Mlp {
    pub layers: Vec<LinearLayer>,
}

#[derive(Debug, Clone)]
pub struct RmsNorm {
    pub dim: usize,
    pub weight: FloatStorage,
    pub eps: f32,
}

#[derive(Debug, Clone)]
pub struct MlpNorm {
    pub mlp: Mlp,
    pub norm: RmsNorm,
}

/// Pre-split first layer of `edge_mlp` (`768 -> H`), decomposed into three `(H, D)` blocks
/// so `nodes @ W_send^T` and `nodes @ W_recv^T` run on `N` rows instead of `E` rows!
#[derive(Debug, Clone)]
pub struct SplitEdgeFirstLayer {
    pub out_dim: usize,
    pub latent_dim: usize,
    /// `(out_dim, latent_dim)` for edge features
    pub w_edge: Vec<f32>,
    /// `(out_dim, latent_dim)` for sender node features
    pub w_send: Vec<f32>,
    /// `(out_dim, latent_dim)` for receiver node features
    pub w_recv: Vec<f32>,
    /// Exact binary16 copies of `w_edge`, `w_send` and `w_recv` for FP16 checkpoints.
    pub w_f16: Option<[Vec<u16>; 3]>,
    /// Length `out_dim`
    pub bias: FloatStorage,
}

impl SplitEdgeFirstLayer {
    pub fn edge_ref(&self) -> WeightRef<'_> {
        WeightRef::new(&self.w_edge, self.w_f16.as_ref().map(|w| w[0].as_slice()))
    }
    pub fn send_ref(&self) -> WeightRef<'_> {
        WeightRef::new(&self.w_send, self.w_f16.as_ref().map(|w| w[1].as_slice()))
    }
    pub fn recv_ref(&self) -> WeightRef<'_> {
        WeightRef::new(&self.w_recv, self.w_f16.as_ref().map(|w| w[2].as_slice()))
    }
}

#[derive(Debug, Clone)]
pub struct InteractionWeights {
    pub cond_node_proj: Option<LinearLayer>,
    /// Exact algebraic split of `edge_mlp.mlp.layers[0]`
    pub edge_first: SplitEdgeFirstLayer,
    /// Remaining layers of `edge_mlp` (`layers[1..]`, e.g., `1024->1024`, `1024->256`) + RMSNorm
    pub edge_tail: Vec<LinearLayer>,
    pub edge_norm: RmsNorm,
    pub node_mlp: MlpNorm,
    /// Stacked `[receive_attn.weight; send_attn.weight]` of shape `(2, latent_dim)` for 1 GEMM!
    pub attn_weight: Vec<f32>,
    pub attn_bias: [f32; 2],
}

#[derive(Debug, Clone)]
pub struct ScalarNorm {
    pub mean: f32,
    pub std: f32,
}

#[derive(Debug, Clone)]
pub struct EnergyHeadWeights {
    pub mlp: Mlp,
    pub normalizer: ScalarNorm,
    /// Length 118, kept in f64 for sub-meV precision against ~1e5 eV reference energies.
    pub reference_energies: Vec<f64>,
    pub charge_conditioned: bool,
}

#[derive(Debug, Clone)]
pub struct ForceHeadWeights {
    pub mlp: Mlp,
    pub normalizer: ScalarNorm,
}

#[derive(Debug, Clone)]
pub struct LatentChargeHeadWeights {
    pub mlp: Mlp,
}

#[derive(Debug, Clone)]
pub struct OrbWeights {
    pub config: ModelConfig,
    /// Lowercase hex SHA-256 computed over the exact checkpoint bytes loaded into memory.
    pub sha256: String,
    /// Shape `(119, latent_dim)`, row-major.
    pub atom_emb: FloatStorage,
    pub charge_w: Option<FloatStorage>,
    pub spin_w: Option<FloatStorage>,
    pub bessel_weights: [f32; 8],
    pub zbl_covalent_radii: Vec<f32>,
    pub encoder_node: MlpNorm,
    pub encoder_edge: MlpNorm,
    pub gnn_stacks: Vec<InteractionWeights>,
    pub energy_head: EnergyHeadWeights,
    pub force_head: Option<ForceHeadWeights>,
    pub latent_charge_head: Option<LatentChargeHeadWeights>,
}

fn validate_config(cfg: &ModelConfig) -> Result<(), LoadError> {
    if cfg.activation != "silu" {
        return Err(LoadError::UnsupportedConfig(format!(
            "unsupported activation `{}` (only `silu` is implemented)",
            cfg.activation
        )));
    }
    if cfg.mlp_norm != "rms_norm" {
        return Err(LoadError::UnsupportedConfig(format!(
            "unsupported mlp_norm `{}` (only `rms_norm` is implemented)",
            cfg.mlp_norm
        )));
    }
    if cfg.zbl_node_aggregation != "sum" && cfg.zbl_node_aggregation != "mean" {
        return Err(LoadError::UnsupportedConfig(format!(
            "unsupported zbl_node_aggregation `{}`",
            cfg.zbl_node_aggregation
        )));
    }
    if let Some(sigma) = cfg.direct_coulomb_erf_damping_sigma {
        return Err(LoadError::UnsupportedConfig(format!(
            "direct_coulomb_erf_damping_sigma={sigma} is not implemented (expected null)"
        )));
    }
    if cfg.use_per_atom_spins {
        return Err(LoadError::UnsupportedConfig(
            "use_per_atom_spins=true is not implemented".into(),
        ));
    }
    if cfg.latent_dim == 0 || !cfg.latent_dim.is_multiple_of(4) {
        return Err(LoadError::UnsupportedConfig(format!(
            "latent_dim must be a positive multiple of 4, got {}",
            cfg.latent_dim
        )));
    }
    if cfg.base_mlp_depth == 0 {
        return Err(LoadError::UnsupportedConfig(
            "base_mlp_depth must be >= 1".into(),
        ));
    }
    if !cfg.radius.is_finite()
        || cfg.radius <= 0.0
        || !cfg.rbf_r_max.is_finite()
        || cfg.rbf_r_max <= 0.0
        || cfg.rbf_r_max > cfg.radius
    {
        return Err(LoadError::UnsupportedConfig(
            "invalid cutoff radius (must satisfy 0 < rbf_r_max <= radius)".into(),
        ));
    }
    if cfg.max_num_neighbors == 0 {
        return Err(LoadError::UnsupportedConfig(
            "max_num_neighbors must be >= 1".into(),
        ));
    }
    Ok(())
}

/// Exact IEEE-754 binary16 (`u16`) to `f32` conversion (zero external dependencies).
#[inline]
fn read_f32_storage(
    file_buf: &Arc<Vec<u8>>,
    st: &ParsedSafeTensors<'_>,
    name: &str,
    expected_shape: Option<&[usize]>,
) -> Result<(Vec<usize>, FloatStorage), LoadError> {
    let (entry, bytes) = st.tensor(name)?;
    let shape = entry.shape.clone();
    if let Some(exp) = expected_shape
        && shape.as_slice() != exp
    {
        return Err(LoadError::BadShape {
            name: name.to_string(),
            expected: exp.to_vec(),
            actual: shape,
        });
    }
    match entry.dtype {
        TensorDtype::F32 => {
            let len = bytes.len() / 4;
            let base_ptr = file_buf.as_ptr() as usize;
            let data_ptr = bytes.as_ptr() as usize;
            if cfg!(target_endian = "little")
                && data_ptr >= base_ptr
                && data_ptr + bytes.len() <= base_ptr + file_buf.len()
                && data_ptr.is_multiple_of(4)
            {
                Ok((
                    shape,
                    FloatStorage::Mapped {
                        data: Arc::clone(file_buf),
                        byte_offset: data_ptr - base_ptr,
                        len,
                    },
                ))
            } else {
                let values = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c))
                    .collect();
                Ok((shape, FloatStorage::Owned(values)))
            }
        }
        TensorDtype::F16 => Ok((
            shape,
            FloatStorage::Owned(crate::simd::f16_bytes_to_f32(bytes)),
        )),
        TensorDtype::F64 => {
            let values = bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|c| f64::from_le_bytes(*c) as f32)
                .collect();
            Ok((shape, FloatStorage::Owned(values)))
        }
        TensorDtype::Other(_) => Err(LoadError::UnsupportedDtype(name.to_string())),
    }
}

fn read_f64_vec(
    st: &ParsedSafeTensors<'_>,
    name: &str,
) -> Result<(Vec<usize>, Vec<f64>), LoadError> {
    let (entry, bytes) = st.tensor(name)?;
    let shape = entry.shape.clone();
    let values = match entry.dtype {
        TensorDtype::F32 => bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c) as f64)
            .collect(),
        TensorDtype::F64 => bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| f64::from_le_bytes(*c))
            .collect(),
        TensorDtype::F16 | TensorDtype::Other(_) => {
            return Err(LoadError::UnsupportedDtype(name.to_string()));
        }
    };
    Ok((shape, values))
}

fn load_linear(
    file_buf: &Arc<Vec<u8>>,
    st: &ParsedSafeTensors<'_>,
    prefix: &str,
) -> Result<LinearLayer, LoadError> {
    let (w_shape, weight) = read_f32_storage(file_buf, st, &format!("{prefix}.weight"), None)?;
    if w_shape.len() != 2 {
        return Err(LoadError::BadShape {
            name: format!("{prefix}.weight"),
            expected: vec![0, 0],
            actual: w_shape,
        });
    }
    let out_dim = w_shape[0];
    let in_dim = w_shape[1];
    let (_, bias) = read_f32_storage(file_buf, st, &format!("{prefix}.bias"), Some(&[out_dim]))?;
    let (entry, bytes) = st.tensor(&format!("{prefix}.weight"))?;
    let weight_f16 = (entry.dtype == TensorDtype::F16).then(|| {
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect()
    });
    Ok(LinearLayer {
        in_dim,
        out_dim,
        weight,
        weight_f16,
        bias,
    })
}

fn load_mlp(
    file_buf: &Arc<Vec<u8>>,
    st: &ParsedSafeTensors<'_>,
    prefix: &str,
    num_linear_layers: usize,
) -> Result<Mlp, LoadError> {
    let mut layers = Vec::with_capacity(num_linear_layers);
    for i in 0..num_linear_layers {
        layers.push(load_linear(file_buf, st, &format!("{prefix}.NN-{i}"))?);
    }
    Ok(Mlp { layers })
}

fn load_mlp_auto(
    file_buf: &Arc<Vec<u8>>,
    st: &ParsedSafeTensors<'_>,
    prefix: &str,
) -> Result<Mlp, LoadError> {
    let mut layers = Vec::new();
    let mut i = 0;
    while st.contains(&format!("{prefix}.NN-{i}.weight")) {
        layers.push(load_linear(file_buf, st, &format!("{prefix}.NN-{i}"))?);
        i += 1;
    }
    if layers.is_empty() {
        return Err(LoadError::MissingTensor(format!("{prefix}.NN-0.weight")));
    }
    Ok(Mlp { layers })
}

fn load_mlp_norm(
    file_buf: &Arc<Vec<u8>>,
    st: &ParsedSafeTensors<'_>,
    prefix: &str,
    num_linear_layers: usize,
    eps: f32,
) -> Result<MlpNorm, LoadError> {
    let mlp = load_mlp(file_buf, st, &format!("{prefix}.mlp"), num_linear_layers)?;
    let out_dim = mlp.layers.last().map(|l| l.out_dim).unwrap_or(0);
    let (_, weight) = read_f32_storage(
        file_buf,
        st,
        &format!("{prefix}.layer_norm.weight"),
        Some(&[out_dim]),
    )?;
    Ok(MlpNorm {
        mlp,
        norm: RmsNorm {
            dim: out_dim,
            weight,
            eps,
        },
    })
}

fn load_scalar_norm(
    file_buf: &Arc<Vec<u8>>,
    st: &ParsedSafeTensors<'_>,
    prefix: &str,
) -> Result<ScalarNorm, LoadError> {
    let (_, mean_s) = read_f32_storage(
        file_buf,
        st,
        &format!("{prefix}.bn.running_mean"),
        Some(&[1]),
    )?;
    let (_, var_s) = read_f32_storage(
        file_buf,
        st,
        &format!("{prefix}.bn.running_var"),
        Some(&[1]),
    )?;
    Ok(ScalarNorm {
        mean: mean_s.as_slice()[0],
        std: var_s.as_slice()[0].sqrt(),
    })
}

fn split_edge_first(layer: LinearLayer, d: usize) -> Result<SplitEdgeFirstLayer, LoadError> {
    if layer.in_dim != 3 * d {
        return Err(LoadError::BadShape {
            name: "edge_mlp.NN-0.weight".into(),
            expected: vec![layer.out_dim, 3 * d],
            actual: vec![layer.out_dim, layer.in_dim],
        });
    }
    fn split<T: Copy>(w: &[T], d: usize) -> [Vec<T>; 3] {
        let rows = w.len() / (3 * d);
        let mut parts = [
            Vec::with_capacity(rows * d),
            Vec::with_capacity(rows * d),
            Vec::with_capacity(rows * d),
        ];
        for row in w.chunks_exact(3 * d) {
            for (p, part) in parts.iter_mut().enumerate() {
                part.extend_from_slice(&row[p * d..(p + 1) * d]);
            }
        }
        parts
    }
    let [w_edge, w_send, w_recv] = split(layer.weight.as_slice(), d);
    Ok(SplitEdgeFirstLayer {
        out_dim: layer.out_dim,
        latent_dim: d,
        w_edge,
        w_send,
        w_recv,
        w_f16: layer.weight_f16.as_deref().map(|h| split(h, d)),
        bias: layer.bias,
    })
}

fn validate_mlp_chain(
    name: &str,
    layers: &[LinearLayer],
    expected_in: usize,
    expected_out: usize,
) -> Result<(), LoadError> {
    if layers.is_empty() {
        return Err(LoadError::BadShape {
            name: name.to_string(),
            expected: vec![expected_out, expected_in],
            actual: vec![],
        });
    }
    let mut cur_in = expected_in;
    for (idx, lin) in layers.iter().enumerate() {
        if lin.in_dim != cur_in || lin.out_dim == 0 {
            return Err(LoadError::BadShape {
                name: format!("{name}.NN-{idx}.weight"),
                expected: vec![lin.out_dim.max(1), cur_in],
                actual: vec![lin.out_dim, lin.in_dim],
            });
        }
        cur_in = lin.out_dim;
    }
    if cur_in != expected_out {
        return Err(LoadError::BadShape {
            name: format!("{name}.NN-{}.weight", layers.len() - 1),
            expected: vec![expected_out, layers.last().map_or(0, |l| l.in_dim)],
            actual: vec![cur_in, layers.last().map_or(0, |l| l.in_dim)],
        });
    }
    Ok(())
}

fn validate_shapes(w: &OrbWeights) -> Result<(), LoadError> {
    let d = w.config.latent_dim;
    validate_mlp_chain("encoder_node", &w.encoder_node.mlp.layers, d, d)?;
    validate_mlp_chain("encoder_edge", &w.encoder_edge.mlp.layers, 128, d)?;
    for (i, layer) in w.gnn_stacks.iter().enumerate() {
        if let Some(proj) = &layer.cond_node_proj
            && (proj.in_dim != d || proj.out_dim != d)
        {
            return Err(LoadError::BadShape {
                name: format!("gnn_stacks.{i}._cond_node_proj.weight"),
                expected: vec![d, d],
                actual: vec![proj.out_dim, proj.in_dim],
            });
        }
        if layer.edge_first.latent_dim != d || layer.edge_first.out_dim == 0 {
            return Err(LoadError::BadShape {
                name: format!("gnn_stacks.{i}._edge_mlp.NN-0.weight"),
                expected: vec![layer.edge_first.out_dim.max(1), 3 * d],
                actual: vec![layer.edge_first.out_dim, 3 * layer.edge_first.latent_dim],
            });
        }
        validate_mlp_chain(
            &format!("gnn_stacks.{i}._edge_mlp.tail"),
            &layer.edge_tail,
            layer.edge_first.out_dim,
            d,
        )?;
        validate_mlp_chain(
            &format!("gnn_stacks.{i}._node_mlp"),
            &layer.node_mlp.mlp.layers,
            3 * d,
            d,
        )?;
    }
    let e_in = if w.energy_head.charge_conditioned {
        d + 1
    } else {
        d
    };
    validate_mlp_chain("heads.energy.mlp", &w.energy_head.mlp.layers, e_in, 1)?;
    if let Some(fh) = &w.force_head {
        validate_mlp_chain("heads.forces.mlp", &fh.mlp.layers, d, 3)?;
    }
    if let Some(qh) = &w.latent_charge_head {
        validate_mlp_chain("heads.latent_charges.mlp", &qh.mlp.layers, d, 1)?;
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

impl OrbWeights {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, LoadError> {
        // Read the full checkpoint into an immutable memory buffer so concurrent edits,
        // truncation, or cloud-drive syncing can never cause SIGBUS/UB, and hash the
        // exact loaded bytes for provenance verification.
        let mmap = Arc::new(std::fs::read(path)?);
        // Hash on a second thread while the header is parsed and the FP16 tensors are
        // widened, so provenance verification adds no latency to opening a session.
        std::thread::scope(|scope| {
            let hasher = scope.spawn(|| sha256_hex(&mmap));
            let weights = Self::from_buffer(&mmap);
            let sha256 = hasher
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            weights.map(|mut w| {
                w.sha256 = sha256;
                w
            })
        })
    }

    fn from_buffer(mmap: &Arc<Vec<u8>>) -> Result<Self, LoadError> {
        let mmap = Arc::clone(mmap);
        let st = ParsedSafeTensors::deserialize(&mmap)?;
        let config_json = st
            .metadata
            .get("config")
            .ok_or_else(|| LoadError::MissingMetadata("config".into()))?;
        let config: ModelConfig = serde_json::from_str(config_json)?;
        validate_config(&config)?;
        let d = config.latent_dim;
        let rms_eps = config.rms_norm_eps.unwrap_or(f32::EPSILON);

        let (_, atom_emb) = read_f32_storage(
            &mmap,
            &st,
            "model.atom_emb.embeddings.weight",
            Some(&[119, d]),
        )?;

        let (charge_w, spin_w) = if config.has_charge_spin_cond {
            let (_, cw) = read_f32_storage(
                &mmap,
                &st,
                "model.conditioner.charge_embedding.W",
                Some(&[d / 4]),
            )?;
            let (_, sw) = read_f32_storage(
                &mmap,
                &st,
                "model.conditioner.spin_embedding.W",
                Some(&[d / 4]),
            )?;
            (Some(cw), Some(sw))
        } else {
            (None, None)
        };

        let (_, bessel_s) =
            read_f32_storage(&mmap, &st, "model.rbf_transform.bessel_weights", Some(&[8]))?;
        let mut bessel_weights = [0.0_f32; 8];
        bessel_weights.copy_from_slice(bessel_s.as_slice());

        let (_, radii_s) = read_f32_storage(&mmap, &st, "__zbl.covalent_radii", None)?;
        let zbl_covalent_radii = radii_s.as_slice().to_vec();
        if zbl_covalent_radii.len() < 119 {
            return Err(LoadError::BadShape {
                name: "__zbl.covalent_radii".into(),
                expected: vec![119],
                actual: vec![zbl_covalent_radii.len()],
            });
        }

        let base_linear_count = config.base_mlp_depth + 1;
        let encoder_node = load_mlp_norm(
            &mmap,
            &st,
            "model._encoder._node_fn",
            base_linear_count,
            rms_eps,
        )?;
        let encoder_edge = load_mlp_norm(
            &mmap,
            &st,
            "model._encoder._edge_fn",
            base_linear_count,
            rms_eps,
        )?;

        let mut gnn_stacks = Vec::with_capacity(config.num_message_passing_steps);
        for i in 0..config.num_message_passing_steps {
            let prefix = format!("model.gnn_stacks.{i}");
            let cond_node_proj = if config.has_charge_spin_cond {
                Some(load_linear(
                    &mmap,
                    &st,
                    &format!("{prefix}._cond_node_proj"),
                )?)
            } else {
                None
            };
            let mut edge_mlp = load_mlp_norm(
                &mmap,
                &st,
                &format!("{prefix}._edge_mlp"),
                base_linear_count,
                rms_eps,
            )?;
            let first = edge_mlp.mlp.layers.remove(0);
            let edge_first = split_edge_first(first, d)?;
            let node_mlp = load_mlp_norm(
                &mmap,
                &st,
                &format!("{prefix}._node_mlp"),
                base_linear_count,
                rms_eps,
            )?;
            let recv_attn = load_linear(&mmap, &st, &format!("{prefix}._receive_attn"))?;
            let send_attn = load_linear(&mmap, &st, &format!("{prefix}._send_attn"))?;
            if recv_attn.in_dim != d
                || recv_attn.out_dim != 1
                || send_attn.in_dim != d
                || send_attn.out_dim != 1
            {
                return Err(LoadError::UnsupportedConfig(format!(
                    "unexpected attention shape in layer {i}"
                )));
            }
            let mut attn_weight = Vec::with_capacity(2 * d);
            attn_weight.extend_from_slice(recv_attn.weight.as_slice());
            attn_weight.extend_from_slice(send_attn.weight.as_slice());
            let attn_bias = [recv_attn.bias.as_slice()[0], send_attn.bias.as_slice()[0]];

            gnn_stacks.push(InteractionWeights {
                cond_node_proj,
                edge_first,
                edge_tail: edge_mlp.mlp.layers,
                edge_norm: edge_mlp.norm,
                node_mlp,
                attn_weight,
                attn_bias,
            });
        }

        let head_linear_count = config.head_mlp_depth + 1;
        let energy_mlp = load_mlp(&mmap, &st, "heads.energy.mlp", head_linear_count)?;
        let energy_norm = load_scalar_norm(&mmap, &st, "heads.energy.normalizer")?;
        let (_, reference_energies) = read_f64_vec(&st, "heads.energy.reference.linear.weight")?;
        if reference_energies.len() < 118 {
            return Err(LoadError::BadShape {
                name: "heads.energy.reference.linear.weight".into(),
                expected: vec![118],
                actual: vec![reference_energies.len()],
            });
        }

        let energy_head = EnergyHeadWeights {
            mlp: energy_mlp,
            normalizer: energy_norm,
            reference_energies,
            charge_conditioned: config.has_electrostatics,
        };

        let force_head = if !config.conservative {
            Some(ForceHeadWeights {
                mlp: load_mlp(&mmap, &st, "heads.forces.mlp", head_linear_count)?,
                normalizer: load_scalar_norm(&mmap, &st, "heads.forces.normalizer")?,
            })
        } else {
            None
        };

        let latent_charge_head = if config.has_electrostatics {
            Some(LatentChargeHeadWeights {
                mlp: load_mlp_auto(&mmap, &st, "heads.latent_charges.mlp")?,
            })
        } else {
            None
        };

        let weights = Self {
            config,
            sha256: String::new(),
            atom_emb,
            charge_w,
            spin_w,
            bessel_weights,
            zbl_covalent_radii,
            encoder_node,
            encoder_edge,
            gnn_stacks,
            energy_head,
            force_head,
            latent_charge_head,
        };
        validate_shapes(&weights)?;
        Ok(weights)
    }
}
