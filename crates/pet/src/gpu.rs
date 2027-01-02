//! Apple Silicon Metal backend. Keep all activations in device buffers and
//! submit the complete forward + reverse evaluation in a single command.
use crate::input::{Input, Readback};
use crate::program::{DEFAULT_WORDS, HEADS, Kernel, MAX_WORDS, Matrix, Program, Step};
use metal::{
    Buffer, CommandQueue, CompileOptions, ComputeCommandEncoderRef, ComputePipelineState, Device,
    MTLBuffer, MTLCommandBufferStatus, MTLGPUFamily, MTLLanguageVersion, MTLResourceOptions,
    MTLSize,
    foreign_types::ForeignType,
    objc::{Message, rc::autoreleasepool, runtime::Sel},
};
use std::collections::HashMap;

pub(super) struct Gpu {
    device: Device,
    queue: CommandQueue,
    weights: Buffer,
    pipelines: HashMap<String, ComputePipelineState>,
    activations: Vec<Buffer>,
    inputs: Vec<Buffer>,
    max_words: usize,
}

const SHARED: MTLResourceOptions = MTLResourceOptions::StorageModeShared;

impl Gpu {
    pub fn new(words: usize) -> Result<Self, String> {
        autoreleasepool(|| {
            let device = Device::system_default().ok_or("No Metal device for PET")?;
            if !device.supports_family(MTLGPUFamily::Apple7)
                || device.max_buffer_length() < (words * 4) as u64
            {
                return Err(
                    "PET requires Apple Silicon and a Metal buffer large enough for its checkpoint"
                        .into(),
                );
            }
            let queue = device.new_command_queue();
            let opts = CompileOptions::new();
            opts.set_language_version(MTLLanguageVersion::V2_4);
            opts.set_fast_math_enabled(false);
            let lib = device.new_library_with_source(include_str!("pet.metal"), &opts)?;
            let mut pipelines = HashMap::new();
            for name in lib.function_names() {
                let function = lib.get_function(&name, None)?;
                let pipeline = device.new_compute_pipeline_state_with_function(&function)?;
                if pipeline.thread_execution_width() != 32 {
                    return Err("PET requires Metal SIMD groups of 32 lanes".into());
                }
                pipelines.insert(name, pipeline);
            }
            Ok(Self {
                weights: allocate(&device, 4 * words)?,
                max_words: MAX_WORDS,
                device,
                queue,
                pipelines,
                activations: Vec::new(),
                inputs: Vec::new(),
            })
        })
    }

    // Read and fold the checkpoint directly in shared memory. Metal
    // initializes a new buffer to zero, including the final partial word.
    pub fn weight_storage(&mut self) -> &mut [f32] {
        // SAFETY: The owned storage has exactly 4 * words aligned bytes.
        // The exclusive borrow prevents GPU submissions, and run waits for
        // completion before releasing its borrow.
        unsafe {
            std::slice::from_raw_parts_mut(
                self.weights.contents().cast(),
                self.weights.length() as usize / 4,
            )
        }
    }

    pub fn limit_workspace(&mut self, words: usize) {
        self.max_words = words;
        if self
            .activations
            .iter()
            .map(|b| b.length() as usize / 4)
            .sum::<usize>()
            > words
        {
            self.activations.clear();
        }
    }

    /// Return the activation budget before choosing which projections to save.
    pub fn upload(&mut self, data: &Input) -> Result<usize, String> {
        autoreleasepool(|| {
            let blobs: &[&[u8]] = &[
                bytemuck::cast_slice(&data.nodes),
                bytemuck::cast_slice(&data.edges),
                bytemuck::cast_slice(&data.neighbors),
                bytemuck::cast_slice(&data.pairs),
                bytemuck::cast_slice(&data.tokens),
                bytemuck::cast_slice(&data.cutoff),
                bytemuck::cast_slice(&data.directions),
            ];
            for (i, blob) in blobs.iter().enumerate() {
                let len = blob.len().max(16);
                let buffer = reserve(&self.device, &mut self.inputs, i, len)?;
                // SAFETY: The shared buffer has at least len bytes. Exclusive
                // access to the model and completion of the previous command
                // keep the storage idle until the CPU upload is finished.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        blob.as_ptr(),
                        buffer.contents().cast(),
                        blob.len(),
                    );
                }
            }
            let input_bytes = self.inputs.iter().map(|b| b.length()).sum::<u64>();
            let recommended = self.device.recommended_max_working_set_size();
            let free = recommended.saturating_sub(self.weights.length() + input_bytes);
            // Use up to half the recommendation on high-memory Macs. Keep
            // the previous 6 GiB allowance on smaller devices when it fits.
            let allowance = (recommended as usize / 8).max(DEFAULT_WORDS);
            Ok(self.max_words.min(allowance).min(free as usize / 4))
        })
    }

    pub fn run<'a>(
        &'a mut self,
        data: &Input,
        program: &Program,
        limit: usize,
    ) -> Result<Readback<'a>, String> {
        autoreleasepool(|| {
            self.activations.truncate(program.sizes.len());
            let sizes = &program.sizes;
            let retained = self.activations.iter().map(|b| b.length() as usize / 4);
            let mut spare = program.reuse_slack(retained, limit).unwrap_or_else(|| {
                self.activations.clear();
                0
            });
            debug_assert!(sizes.iter().sum::<usize>() <= limit);
            // Distances crossing the cutoff can otherwise replace dozens
            // of large buffers for a handful of extra edges on each step.
            // Keep first allocations exact and grow only within both limits.
            let max_words = self.device.max_buffer_length() as usize / 4;
            for (i, &size) in sizes.iter().enumerate() {
                let mut words = size;
                if let Some(old) = self.activations.get(i)
                    && old.length() < 4 * size as u64
                {
                    let extra = (size / 20).min(spare).min(max_words.saturating_sub(size));
                    words += extra;
                    spare -= extra;
                }
                reserve(&self.device, &mut self.activations, i, 4 * words)?;
            }
            let command = self.queue.new_command_buffer();
            let encoder = command.new_compute_command_encoder();
            encoder.set_buffer(0, Some(&self.weights), 0);
            for (i, buffer) in self.inputs.iter().enumerate() {
                encoder.set_buffer(7 + i as u64, Some(buffer), 0);
            }
            for step in &program.steps {
                if step.out.len() != 0 {
                    self.dispatch(encoder, *step, data);
                }
            }
            encoder.end_encoding();
            command.commit();
            command.wait_until_completed();
            if command.status() != MTLCommandBufferStatus::Completed {
                return Err("Metal failed while evaluating PET-OAM-L".to_owned());
            }
            Ok::<_, String>(())
        })?;
        let get = |m: Matrix| {
            let b = &self.activations[m.slot];
            // SAFETY: Metal has completed its writes. The checked output
            // bounds fit this shared allocation. Readback borrows the model
            // until all of these slices have been consumed.
            assert!(b.length() >= 4 * m.len() as u64);
            unsafe { std::slice::from_raw_parts(b.contents().cast::<f32>(), m.len()) }
        };
        let o = program.outputs;
        Ok(Readback {
            node: get(o.node).into(),
            edge: get(o.edge).into(),
            vector_grad: get(o.vector_grad).into(),
            log_cutoff_grad: get(o.log_cutoff_grad).into(),
        })
    }

    fn dispatch(&self, enc: &ComputeCommandEncoderRef, step: Step, data: &Input) {
        use Kernel::*;
        let Step {
            kernel,
            inputs,
            out,
        } = step;
        let x = inputs[0];
        let mut p = [
            out.rows as u32,
            out.cols as u32,
            x.cols as u32,
            data.nodes.len() as u32,
            0,
            0,
            0,
            0,
        ];
        let mut groups = None;
        let rows = Some((out.rows, 1));
        let attention = Some((data.tokens.len() * HEADS, 1));
        let mut count = out.len();
        let tile = out.tile_rows();
        let dense = |cols: usize| Some((cols / 32, out.rows.div_ceil(tile)));
        let choose = |small, medium, large| match tile {
            8 => small,
            16 => medium,
            _ => large,
        };
        let name = match kernel {
            Embed { table, neighbors } => {
                p[4] = table as u32;
                p[5] = neighbors as u32;
                "embed"
            }
            EdgeFeatures { weight, table } => {
                p[4] = weight as u32;
                p[5] = table as u32;
                "edge_features"
            }
            VectorGrad { weight } => {
                p[4] = weight as u32;
                groups = rows;
                "vector_grad"
            }
            GatedLinear { weight, bias } => {
                p[4] = weight as u32;
                p[5] = bias as u32;
                groups = dense(out.cols);
                choose("gated8", "gated16", "gated32")
            }
            Linear { weight, bias } => {
                p[4] = weight as u32;
                p[5] = bias.unwrap_or(0) as u32;
                groups = dense(out.cols);
                if bias.is_some() {
                    choose("linear8", "linear16", "linear32")
                } else {
                    choose("adjoint8", "adjoint16", "adjoint32")
                }
            }
            Add => "add",
            Stack => {
                p[4] = x.len() as u32;
                "stack_rows"
            }
            Slice { start } => {
                p[4] = start as u32;
                "slice_rows"
            }
            CenterAffine { table, bias } => {
                p[4] = table as u32;
                p[5] = bias as u32;
                groups = rows;
                "first_center"
            }
            CenterScale => {
                p[7] = 1;
                groups = rows;
                "first_center"
            }
            CenterGrad { bias } => {
                p[5] = bias as u32;
                p[7] = 2;
                groups = rows;
                "first_center"
            }
            Silu => "silu",
            SiluGrad => "silu_grad",
            Gate => "gate",
            GateGrad => {
                count /= 2;
                "gate_grad"
            }
            GatedAdjoint { weight } => {
                p[4] = weight as u32;
                groups = dense(out.cols / 2);
                choose("gate_adj8", "gate_adj16", "gate_adj32")
            }
            SiluAdjoint { weight } => {
                p[4] = weight as u32;
                groups = dense(out.cols);
                choose("silu_adj8", "silu_adj16", "silu_adj32")
            }
            RmsNorm { scale } | RmsNormGrad { scale } => {
                p[4] = scale as u32;
                p[7] = matches!(kernel, RmsNormGrad { .. }) as u32;
                groups = rows;
                "rms_norm"
            }
            Scores => {
                groups = attention;
                "scores"
            }
            Context => {
                groups = attention;
                "context"
            }
            ScoreGrad => {
                groups = attention;
                "score_grad"
            }
            QkvGrad => {
                groups = attention;
                "qkv_grad"
            }
            LogCutoffGrad => {
                groups = rows;
                "log_cutoff_grad"
            }
            Pair | PairGrad => {
                groups = Some((out.rows / 2, 1));
                p[7] = matches!(kernel, PairGrad) as u32;
                "pair_edges"
            }
            PairCombine => "combine",
            PairCombineGrad { difference } => {
                p[7] = difference as u32;
                "combine_grad"
            }
            Readout { weight, bias } => {
                p[4] = weight as u32;
                p[5] = bias as u32;
                groups = rows;
                "readout"
            }
            Seed { weight, edges } => {
                p[4] = weight as u32;
                p[5] = edges as u32;
                "seed"
            }
        };
        enc.set_compute_pipeline_state(&self.pipelines[name]);
        enc.set_buffers(
            1,
            &inputs.map(|arg| Some(self.activations[arg.slot].as_ref())),
            &[0; 4],
        );
        enc.set_buffer(5, Some(&self.activations[out.slot]), 0);
        enc.set_bytes(6, std::mem::size_of_val(&p) as u64, p.as_ptr().cast());
        let grid = |w: usize, h: usize| MTLSize {
            width: w as u64,
            height: h as u64,
            depth: 1,
        };
        if let Some((w, h)) = groups {
            enc.dispatch_thread_groups(grid(w, h), grid(32, 1));
        } else {
            enc.dispatch_threads(grid(count, 1), grid(256, 1));
        }
    }
}

fn allocate(device: &Device, len: usize) -> Result<Buffer, String> {
    if len as u64 > device.max_buffer_length() {
        return Err("PET tensor exceeds Metal buffer limit".into());
    }
    // metal 0.33's Device::new_buffer assumes a non-null return. The
    // allocation can fail under memory pressure even below maxBufferLength.
    // SAFETY: This selector takes two NSUInteger arguments on Apple Silicon.
    // It returns a retained MTLBuffer or nil. Only transfer a non-null +1
    // reference to the owning Buffer wrapper.
    unsafe {
        let ptr: *mut MTLBuffer = device
            .send_message(
                Sel::register("newBufferWithLength:options:"),
                (len as u64, SHARED.bits()),
            )
            .map_err(|e| format!("Metal buffer allocation failed: {e}"))?;
        if ptr.is_null() {
            return Err(
                "Not enough Metal memory for PET. Try a smaller structure or batch.".into(),
            );
        }
        Ok(Buffer::from_ptr(ptr))
    }
}

fn reserve<'a>(
    device: &Device,
    buffers: &'a mut Vec<Buffer>,
    index: usize,
    len: usize,
) -> Result<&'a Buffer, String> {
    if index == buffers.len() {
        buffers.push(allocate(device, len)?);
    } else if buffers[index].length() < len as u64 {
        // The previous command finished. Release its scratch memory before
        // allocating the larger buffer so both never count against the budget.
        buffers.remove(index);
        buffers.insert(index, allocate(device, len)?);
    }
    Ok(&buffers[index])
}
