// Native Apple Metal + MetalPerformanceShaders (MPS) bridge for orb-rs.
// Compiled directly by Apple clang via build.rs on macOS (zero external crates).
// Executes the entire OrbMol GNS forward + backward pass inside a SINGLE MTLCommandBuffer
// over unified shared memory (MTLResourceStorageModeShared) with zero atomics.

#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <MetalPerformanceShaders/MetalPerformanceShaders.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

static NSString *const kOrbMetalShaders = @R"MSL(
#include <metal_stdlib>
using namespace metal;

inline float orb_sigmoid(float x) {
    return 1.0f / (1.0f + exp(-x));
}

inline float orb_silu(float x) {
    return x / (1.0f + exp(-x));
}

kernel void k_add_bias(
    device float *out [[buffer(0)]],
    device const float *bias [[buffer(1)]],
    constant uint &rows [[buffer(2)]],
    constant uint &dim [[buffer(3)]],
    uint gid [[thread_position_in_grid]])
{
    uint total = rows * dim;
    if (gid >= total) return;
    out[gid] += bias[gid % dim];
}

kernel void k_add_inplace(
    device float *a [[buffer(0)]],
    device const float *b [[buffer(1)]],
    constant uint &len [[buffer(2)]],
    uint gid [[thread_position_in_grid]])
{
    if (gid >= len) return;
    a[gid] += b[gid];
}

kernel void k_f32_to_f16(
    device const float *src [[buffer(0)]],
    device half *dst [[buffer(1)]],
    constant uint &len [[buffer(2)]],
    uint gid [[thread_position_in_grid]])
{
    if (gid >= len) return;
    dst[gid] = half(src[gid]);
}

kernel void k_bias_silu_save(
    device float *buf [[buffer(0)]],
    device const float *bias [[buffer(1)]],
    device float *pre_out [[buffer(2)]],
    constant uint &rows [[buffer(3)]],
    constant uint &dim [[buffer(4)]],
    constant uint &save_pre [[buffer(5)]],
    uint gid [[thread_position_in_grid]])
{
    uint total = rows * dim;
    if (gid >= total) return;
    float v = buf[gid] + bias[gid % dim];
    if (save_pre != 0u) {
        pre_out[gid] = v;
    }
    buf[gid] = orb_silu(v);
}

kernel void k_split_edge_add_silu(
    device float *h0 [[buffer(0)]],
    device const float *bias [[buffer(1)]],
    device const float *p_send [[buffer(2)]],
    device const float *p_recv [[buffer(3)]],
    device const uint *senders [[buffer(4)]],
    device const uint *receivers [[buffer(5)]],
    device float *pre0_out [[buffer(6)]],
    constant uint &n_edges [[buffer(7)]],
    constant uint &h [[buffer(8)]],
    constant uint &save_pre [[buffer(9)]],
    uint gid [[thread_position_in_grid]])
{
    uint total = n_edges * h;
    if (gid >= total) return;
    uint e = gid / h;
    uint j = gid - e * h;
    uint s = senders[e];
    uint r = receivers[e];
    float v = h0[gid] + bias[j] + p_send[s * h + j] + p_recv[r * h + j];
    if (save_pre != 0u) {
        pre0_out[gid] = v;
    }
    h0[gid] = orb_silu(v);
}

kernel void k_silu_bwd(
    device float *dx [[buffer(0)]],
    device const float *pre [[buffer(1)]],
    constant uint &len [[buffer(2)]],
    uint gid [[thread_position_in_grid]])
{
    if (gid >= len) return;
    float x = pre[gid];
    float s = orb_sigmoid(x);
    dx[gid] *= s * (1.0f + x * (1.0f - s));
}

// One threadgroup (256 threads) per row; dim is typically 256.
kernel void k_rms_norm_fwd(
    device const float *x [[buffer(0)]],
    device const float *weight [[buffer(1)]],
    device float *y_out [[buffer(2)]],
    device float *inv_rms_out [[buffer(3)]],
    constant uint &rows [[buffer(4)]],
    constant uint &dim [[buffer(5)]],
    constant float &eps [[buffer(6)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint tid [[thread_position_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]])
{
    if (tg_id >= rows) return;
    device const float *xr = x + tg_id * dim;
    device float *yr = y_out + tg_id * dim;

    float partial = 0.0f;
    for (uint j = tid; j < dim; j += tg_size) {
        float v = xr[j];
        partial += v * v;
    }
    threadgroup float shared[256];
    shared[tid] = partial;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    for (uint stride = tg_size >> 1; stride > 0; stride >>= 1) {
        if (tid < stride) shared[tid] += shared[tid + stride];
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    float r_inv = rsqrt(shared[0] / float(dim) + eps);
    if (tid == 0) inv_rms_out[tg_id] = r_inv;
    for (uint j = tid; j < dim; j += tg_size) {
        yr[j] = weight[j] * xr[j] * r_inv;
    }
}

kernel void k_rms_norm_bwd(
    device const float *x [[buffer(0)]],
    device const float *weight [[buffer(1)]],
    device const float *inv_rms [[buffer(2)]],
    device const float *dy [[buffer(3)]],
    device float *dx_out [[buffer(4)]],
    constant uint &rows [[buffer(5)]],
    constant uint &dim [[buffer(6)]],
    uint tg_id [[threadgroup_position_in_grid]],
    uint tid [[thread_position_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]])
{
    if (tg_id >= rows) return;
    device const float *xr = x + tg_id * dim;
    device const float *dyr = dy + tg_id * dim;
    device float *dxr = dx_out + tg_id * dim;

    float partial = 0.0f;
    for (uint j = tid; j < dim; j += tg_size) {
        partial += dyr[j] * weight[j] * xr[j];
    }
    threadgroup float shared[256];
    shared[tid] = partial;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    for (uint stride = tg_size >> 1; stride > 0; stride >>= 1) {
        if (tid < stride) shared[tid] += shared[tid + stride];
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    float r_inv = inv_rms[tg_id];
    float coeff = (r_inv * r_inv) * (shared[0] / float(dim));
    for (uint j = tid; j < dim; j += tg_size) {
        dxr[j] = r_inv * (dyr[j] * weight[j] - coeff * xr[j]);
    }
}

kernel void k_attn_sigmoid(
    device const float *logits [[buffer(0)]],
    device float *sig_recv [[buffer(1)]],
    device float *sig_send [[buffer(2)]],
    constant float &bias_recv [[buffer(3)]],
    constant float &bias_send [[buffer(4)]],
    constant uint &n_edges [[buffer(5)]],
    uint gid [[thread_position_in_grid]])
{
    if (gid >= n_edges) return;
    sig_recv[gid] = orb_sigmoid(logits[2 * gid] + bias_recv);
    sig_send[gid] = orb_sigmoid(logits[2 * gid + 1] + bias_send);
}

// Deterministic zero-atomic CSR segment sum for both sender and receiver aggregations.
// Grid: (n_nodes * d) threads; thread computes one (node, dim) slot.
kernel void k_seg_sum_fwd(
    device const float *updated_edges [[buffer(0)]],
    device const float *sig_send [[buffer(1)]],
    device const float *sig_recv [[buffer(2)]],
    device const float *cutoffs [[buffer(3)]],
    device const uint *send_ptr [[buffer(4)]],
    device const uint *send_idx [[buffer(5)]],
    device const uint *recv_ptr [[buffer(6)]],
    device const uint *recv_idx [[buffer(7)]],
    device float *sent_agg [[buffer(8)]],
    device float *recv_agg [[buffer(9)]],
    constant uint &n_nodes [[buffer(10)]],
    constant uint &d [[buffer(11)]],
    uint gid [[thread_position_in_grid]])
{
    uint total = n_nodes * d;
    if (gid >= total) return;
    uint node = gid / d;
    uint j = gid - node * d;

    float s_acc = 0.0f;
    uint sb = send_ptr[node];
    uint se = send_ptr[node + 1];
    for (uint p = sb; p < se; ++p) {
        uint e = send_idx[p];
        s_acc += updated_edges[e * d + j] * (sig_send[e] * cutoffs[e]);
    }
    sent_agg[gid] = s_acc;

    float r_acc = 0.0f;
    uint rb = recv_ptr[node];
    uint re = recv_ptr[node + 1];
    for (uint p = rb; p < re; ++p) {
        uint e = recv_idx[p];
        r_acc += updated_edges[e * d + j] * (sig_recv[e] * cutoffs[e]);
    }
    recv_agg[gid] = r_acc;
}

kernel void k_node_concat3(
    device const float *nodes [[buffer(0)]],
    device const float *recv_agg [[buffer(1)]],
    device const float *sent_agg [[buffer(2)]],
    device float *out [[buffer(3)]],
    constant uint &n_nodes [[buffer(4)]],
    constant uint &d [[buffer(5)]],
    uint gid [[thread_position_in_grid]])
{
    uint total = n_nodes * d;
    if (gid >= total) return;
    uint i = gid / d;
    uint j = gid - i * d;
    uint base = i * 3 * d;
    out[base + j] = nodes[gid];
    out[base + d + j] = recv_agg[gid];
    out[base + 2 * d + j] = sent_agg[gid];
}

kernel void k_node_split3(
    device const float *d_in [[buffer(0)]],
    device float *d_nodes [[buffer(1)]],
    device float *d_recv_agg [[buffer(2)]],
    device float *d_sent_agg [[buffer(3)]],
    constant uint &n_nodes [[buffer(4)]],
    constant uint &d [[buffer(5)]],
    uint gid [[thread_position_in_grid]])
{
    uint total = n_nodes * d;
    if (gid >= total) return;
    uint i = gid / d;
    uint j = gid - i * d;
    uint base = i * 3 * d;
    d_nodes[gid] += d_in[base + j];
    d_recv_agg[gid] = d_in[base + d + j];
    d_sent_agg[gid] = d_in[base + 2 * d + j];
}

// One threadgroup (256 threads) per edge for backward through segment sums & attention gates.
kernel void k_seg_sum_bwd_attn(
    device const float *d_edges [[buffer(0)]],
    device const float *updated_edges [[buffer(1)]],
    device const float *d_recv_agg [[buffer(2)]],
    device const float *d_sent_agg [[buffer(3)]],
    device const uint *senders [[buffer(4)]],
    device const uint *receivers [[buffer(5)]],
    device const float *sig_recv [[buffer(6)]],
    device const float *sig_send [[buffer(7)]],
    device const float *cutoffs [[buffer(8)]],
    device float *d_updated_edges [[buffer(9)]],
    device float *d_cutoffs [[buffer(10)]],
    device float *d_attn_logits [[buffer(11)]],
    constant uint &n_edges [[buffer(12)]],
    constant uint &d [[buffer(13)]],
    uint e [[threadgroup_position_in_grid]],
    uint tid [[thread_position_in_threadgroup]],
    uint tg_size [[threads_per_threadgroup]])
{
    if (e >= n_edges) return;
    uint s = senders[e];
    uint r = receivers[e];
    float c = cutoffs[e];
    float sr = sig_recv[e];
    float ss = sig_send[e];
    float ra = sr * c;
    float sa = ss * c;

    float gr_part = 0.0f;
    float gs_part = 0.0f;
    for (uint j = tid; j < d; j += tg_size) {
        uint e_idx = e * d + j;
        float drj = d_recv_agg[r * d + j];
        float dsj = d_sent_agg[s * d + j];
        float uej = updated_edges[e_idx];
        d_updated_edges[e_idx] = d_edges[e_idx] + drj * ra + dsj * sa;
        gr_part += drj * uej;
        gs_part += dsj * uej;
    }
    threadgroup float sh_r[256];
    threadgroup float sh_s[256];
    sh_r[tid] = gr_part;
    sh_s[tid] = gs_part;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    for (uint stride = tg_size >> 1; stride > 0; stride >>= 1) {
        if (tid < stride) {
            sh_r[tid] += sh_r[tid + stride];
            sh_s[tid] += sh_s[tid + stride];
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    if (tid == 0) {
        float gr = sh_r[0];
        float gs = sh_s[0];
        d_cutoffs[e] += gr * sr + gs * ss;
        d_attn_logits[2 * e] = gr * c * sr * (1.0f - sr);
        d_attn_logits[2 * e + 1] = gs * c * ss * (1.0f - ss);
    }
}

// Deterministic zero-atomic CSR segment sum of d_h0 (E x H) into d_hs (N x H) and d_hr (N x H).
kernel void k_seg_sum_dh0(
    device const float *d_h0 [[buffer(0)]],
    device const uint *send_ptr [[buffer(1)]],
    device const uint *send_idx [[buffer(2)]],
    device const uint *recv_ptr [[buffer(3)]],
    device const uint *recv_idx [[buffer(4)]],
    device float *d_hs [[buffer(5)]],
    device float *d_hr [[buffer(6)]],
    constant uint &n_nodes [[buffer(7)]],
    constant uint &h [[buffer(8)]],
    uint gid [[thread_position_in_grid]])
{
    uint total = n_nodes * h;
    if (gid >= total) return;
    uint node = gid / h;
    uint j = gid - node * h;

    float s_acc = 0.0f;
    uint sb = send_ptr[node];
    uint se = send_ptr[node + 1];
    for (uint p = sb; p < se; ++p) {
        uint e = send_idx[p];
        s_acc += d_h0[e * h + j];
    }
    d_hs[gid] = s_acc;

    float r_acc = 0.0f;
    uint rb = recv_ptr[node];
    uint re = recv_ptr[node + 1];
    for (uint p = rb; p < re; ++p) {
        uint e = recv_idx[p];
        r_acc += d_h0[e * h + j];
    }
    d_hr[gid] = r_acc;
}
)MSL";

typedef struct {
    void *device;
    void *queue;
    void *p_add_bias;
    void *p_add_inplace;
    void *p_f32_to_f16;
    void *p_bias_silu_save;
    void *p_split_edge_add_silu;
    void *p_silu_bwd;
    void *p_rms_norm_fwd;
    void *p_rms_norm_bwd;
    void *p_attn_sigmoid;
    void *p_seg_sum_fwd;
    void *p_node_concat3;
    void *p_node_split3;
    void *p_seg_sum_bwd_attn;
    void *p_seg_sum_dh0;
} OrbMetalContext;

void orb_metal_destroy(OrbMetalContext *ctx);

static void *make_pso(id<MTLDevice> dev, id<MTLLibrary> lib, NSString *name) {
    NSError *err = nil;
    id<MTLFunction> fn = [lib newFunctionWithName:name];
    if (!fn) {
        fprintf(stderr, "orb-metal: missing kernel %s\n", [name UTF8String]);
        return NULL;
    }
    id<MTLComputePipelineState> pso = [dev newComputePipelineStateWithFunction:fn error:&err];
    if (!pso) {
        fprintf(stderr, "orb-metal: pipeline error for %s: %s\n",
                [name UTF8String], [[err localizedDescription] UTF8String]);
        return NULL;
    }
    return (__bridge_retained void *)pso;
}

OrbMetalContext *orb_metal_create(void) {
    @autoreleasepool {
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        if (!dev) return NULL;
        id<MTLCommandQueue> queue = [dev newCommandQueue];
        if (!queue) return NULL;

        NSError *err = nil;
        MTLCompileOptions *opts = [[MTLCompileOptions alloc] init];
        id<MTLLibrary> lib = [dev newLibraryWithSource:kOrbMetalShaders options:opts error:&err];
        if (!lib) {
            fprintf(stderr, "orb-metal: shader compile error: %s\n",
                    [[err localizedDescription] UTF8String]);
            return NULL;
        }

        OrbMetalContext *ctx = (OrbMetalContext *)calloc(1, sizeof(OrbMetalContext));
        if (!ctx) return NULL;
        ctx->device = (__bridge_retained void *)dev;
        ctx->queue = (__bridge_retained void *)queue;
        ctx->p_add_bias = make_pso(dev, lib, @"k_add_bias");
        ctx->p_add_inplace = make_pso(dev, lib, @"k_add_inplace");
        ctx->p_f32_to_f16 = make_pso(dev, lib, @"k_f32_to_f16");
        ctx->p_bias_silu_save = make_pso(dev, lib, @"k_bias_silu_save");
        ctx->p_split_edge_add_silu = make_pso(dev, lib, @"k_split_edge_add_silu");
        ctx->p_silu_bwd = make_pso(dev, lib, @"k_silu_bwd");
        ctx->p_rms_norm_fwd = make_pso(dev, lib, @"k_rms_norm_fwd");
        ctx->p_rms_norm_bwd = make_pso(dev, lib, @"k_rms_norm_bwd");
        ctx->p_attn_sigmoid = make_pso(dev, lib, @"k_attn_sigmoid");
        ctx->p_seg_sum_fwd = make_pso(dev, lib, @"k_seg_sum_fwd");
        ctx->p_node_concat3 = make_pso(dev, lib, @"k_node_concat3");
        ctx->p_node_split3 = make_pso(dev, lib, @"k_node_split3");
        ctx->p_seg_sum_bwd_attn = make_pso(dev, lib, @"k_seg_sum_bwd_attn");
        ctx->p_seg_sum_dh0 = make_pso(dev, lib, @"k_seg_sum_dh0");

        // Fail closed if any pipeline failed to compile.
        void **fields = (void **)ctx;
        size_t n = sizeof(OrbMetalContext) / sizeof(void *);
        for (size_t i = 0; i < n; ++i) {
            if (!fields[i]) {
                orb_metal_destroy(ctx);
                return NULL;
            }
        }
        return ctx;
    }
}

void orb_metal_destroy(OrbMetalContext *ctx) {
    if (!ctx) return;
    @autoreleasepool {
        void **fields = (void **)ctx;
        size_t n = sizeof(OrbMetalContext) / sizeof(void *);
        for (size_t i = 0; i < n; ++i) {
            if (fields[i]) {
                CFRelease(fields[i]);
            }
        }
        free(ctx);
    }
}

void *orb_metal_buf_alloc(OrbMetalContext *ctx, size_t byte_len) {
    @autoreleasepool {
        id<MTLDevice> dev = (__bridge id<MTLDevice>)ctx->device;
        size_t sz = byte_len < 16 ? 16 : byte_len;
        id<MTLBuffer> buf = [dev newBufferWithLength:sz options:MTLResourceStorageModeShared];
        return (__bridge_retained void *)buf;
    }
}

void *orb_metal_buf_from_bytes(OrbMetalContext *ctx, const void *ptr, size_t byte_len) {
    @autoreleasepool {
        id<MTLDevice> dev = (__bridge id<MTLDevice>)ctx->device;
        size_t sz = byte_len < 16 ? 16 : byte_len;
        id<MTLBuffer> buf = [dev newBufferWithLength:sz options:MTLResourceStorageModeShared];
        if (byte_len > 0 && ptr) {
            memcpy([buf contents], ptr, byte_len);
        }
        return (__bridge_retained void *)buf;
    }
}

void *orb_metal_buf_from_f32_as_f16(OrbMetalContext *ctx, const float *ptr, size_t count) {
    @autoreleasepool {
        id<MTLDevice> dev = (__bridge id<MTLDevice>)ctx->device;
        size_t byte_len = count * sizeof(__fp16);
        size_t sz = byte_len < 16 ? 16 : byte_len;
        id<MTLBuffer> buf = [dev newBufferWithLength:sz options:MTLResourceStorageModeShared];
        __fp16 *dst = (__fp16 *)[buf contents];
        for (size_t i = 0; i < count; ++i) {
            dst[i] = (__fp16)ptr[i];
        }
        return (__bridge_retained void *)buf;
    }
}

void *orb_metal_buf_contents(void *buf_ptr) {
    id<MTLBuffer> buf = (__bridge id<MTLBuffer>)buf_ptr;
    return [buf contents];
}

void orb_metal_buf_free(void *buf_ptr) {
    if (buf_ptr) {
        @autoreleasepool {
            CFRelease(buf_ptr);
        }
    }
}

void *orb_metal_cmd_begin(OrbMetalContext *ctx) {
    @autoreleasepool {
        id<MTLCommandQueue> queue = (__bridge id<MTLCommandQueue>)ctx->queue;
        id<MTLCommandBuffer> cmd = [queue commandBuffer];
        return (__bridge_retained void *)cmd;
    }
}

int orb_metal_cmd_commit_and_wait(void *cmd_ptr) {
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge_transfer id<MTLCommandBuffer>)cmd_ptr;
        [cmd commit];
        [cmd waitUntilCompleted];
        if ([cmd status] != MTLCommandBufferStatusCompleted) {
            fprintf(stderr, "orb-metal: command buffer failed: %s\n",
                    [[[cmd error] localizedDescription] UTF8String]);
            return -1;
        }
        return 0;
    }
}

void orb_metal_device_name(OrbMetalContext *ctx, char *out_buf, size_t max_len) {
    if (!out_buf || max_len == 0) return;
    out_buf[0] = '\0';
    if (!ctx) return;
    @autoreleasepool {
        id<MTLDevice> dev = (__bridge id<MTLDevice>)ctx->device;
        const char *name = [[dev name] UTF8String];
        if (name) {
            strncpy(out_buf, name, max_len - 1);
            out_buf[max_len - 1] = '\0';
        }
    }
}

static inline void dispatch_1d(id<MTLComputeCommandEncoder> enc, uint32_t total) {
    if (total == 0) return;
    NSUInteger tg = 256;
    MTLSize grid = MTLSizeMake(total, 1, 1);
    MTLSize group = MTLSizeMake(tg, 1, 1);
    [enc dispatchThreads:grid threadsPerThreadgroup:group];
}

// MPS GEMM: C (m x n) = A (m x k) @ B (k x n) + beta * C
// trans_a / trans_b: 0 = NoTrans, 1 = Trans
// a_f16 / b_f16: 0 = Float32, 1 = Float16; C is always Float32.
void orb_metal_gemm(
    OrbMetalContext *ctx,
    void *cmd_ptr,
    int trans_a,
    int trans_b,
    uint32_t m,
    uint32_t n,
    uint32_t k,
    void *a_buf_ptr,
    int a_f16,
    void *b_buf_ptr,
    int b_f16,
    void *c_buf_ptr,
    double beta)
{
    if (m == 0 || n == 0 || k == 0) return;
    @autoreleasepool {
        id<MTLDevice> dev = (__bridge id<MTLDevice>)ctx->device;
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLBuffer> a_buf = (__bridge id<MTLBuffer>)a_buf_ptr;
        id<MTLBuffer> b_buf = (__bridge id<MTLBuffer>)b_buf_ptr;
        id<MTLBuffer> c_buf = (__bridge id<MTLBuffer>)c_buf_ptr;

        NSUInteger a_rows = trans_a ? k : m;
        NSUInteger a_cols = trans_a ? m : k;
        NSUInteger b_rows = trans_b ? n : k;
        NSUInteger b_cols = trans_b ? k : n;

        MPSDataType a_dt = a_f16 ? MPSDataTypeFloat16 : MPSDataTypeFloat32;
        MPSDataType b_dt = b_f16 ? MPSDataTypeFloat16 : MPSDataTypeFloat32;
        NSUInteger a_elem = a_f16 ? 2 : 4;
        NSUInteger b_elem = b_f16 ? 2 : 4;

        MPSMatrixDescriptor *a_desc = [MPSMatrixDescriptor
            matrixDescriptorWithRows:a_rows
                             columns:a_cols
                            rowBytes:a_cols * a_elem
                            dataType:a_dt];
        MPSMatrixDescriptor *b_desc = [MPSMatrixDescriptor
            matrixDescriptorWithRows:b_rows
                             columns:b_cols
                            rowBytes:b_cols * b_elem
                            dataType:b_dt];
        MPSMatrixDescriptor *c_desc = [MPSMatrixDescriptor
            matrixDescriptorWithRows:m
                             columns:n
                            rowBytes:n * 4
                            dataType:MPSDataTypeFloat32];

        MPSMatrix *mat_a = [[MPSMatrix alloc] initWithBuffer:a_buf descriptor:a_desc];
        MPSMatrix *mat_b = [[MPSMatrix alloc] initWithBuffer:b_buf descriptor:b_desc];
        MPSMatrix *mat_c = [[MPSMatrix alloc] initWithBuffer:c_buf descriptor:c_desc];

        MPSMatrixMultiplication *mm = [[MPSMatrixMultiplication alloc]
            initWithDevice:dev
             transposeLeft:(trans_a != 0)
            transposeRight:(trans_b != 0)
                resultRows:m
             resultColumns:n
           interiorColumns:k
                     alpha:1.0
                      beta:beta];
        [mm encodeToCommandBuffer:cmd leftMatrix:mat_a rightMatrix:mat_b resultMatrix:mat_c];
    }
}

void orb_metal_f32_to_f16(OrbMetalContext *ctx, void *cmd_ptr, void *src_ptr, void *dst_ptr, uint32_t len) {
    if (len == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_f32_to_f16];
        [enc setBuffer:(__bridge id<MTLBuffer>)src_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)dst_ptr offset:0 atIndex:1];
        [enc setBytes:&len length:sizeof(len) atIndex:2];
        dispatch_1d(enc, len);
        [enc endEncoding];
    }
}

void orb_metal_add_bias(OrbMetalContext *ctx, void *cmd_ptr, void *out_ptr, void *bias_ptr, uint32_t rows, uint32_t dim) {
    if (rows == 0 || dim == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_add_bias];
        [enc setBuffer:(__bridge id<MTLBuffer>)out_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)bias_ptr offset:0 atIndex:1];
        [enc setBytes:&rows length:sizeof(rows) atIndex:2];
        [enc setBytes:&dim length:sizeof(dim) atIndex:3];
        dispatch_1d(enc, rows * dim);
        [enc endEncoding];
    }
}

void orb_metal_add_inplace(OrbMetalContext *ctx, void *cmd_ptr, void *a_ptr, void *b_ptr, uint32_t len) {
    if (len == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_add_inplace];
        [enc setBuffer:(__bridge id<MTLBuffer>)a_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)b_ptr offset:0 atIndex:1];
        [enc setBytes:&len length:sizeof(len) atIndex:2];
        dispatch_1d(enc, len);
        [enc endEncoding];
    }
}

void orb_metal_bias_silu_save(
    OrbMetalContext *ctx, void *cmd_ptr,
    void *buf_ptr, void *bias_ptr, void *pre_ptr,
    uint32_t rows, uint32_t dim, uint32_t save_pre)
{
    if (rows == 0 || dim == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_bias_silu_save];
        [enc setBuffer:(__bridge id<MTLBuffer>)buf_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)bias_ptr offset:0 atIndex:1];
        [enc setBuffer:(__bridge id<MTLBuffer>)(pre_ptr ? pre_ptr : buf_ptr) offset:0 atIndex:2];
        [enc setBytes:&rows length:sizeof(rows) atIndex:3];
        [enc setBytes:&dim length:sizeof(dim) atIndex:4];
        [enc setBytes:&save_pre length:sizeof(save_pre) atIndex:5];
        dispatch_1d(enc, rows * dim);
        [enc endEncoding];
    }
}

void orb_metal_split_edge_add_silu(
    OrbMetalContext *ctx, void *cmd_ptr,
    void *h0_ptr, void *bias_ptr, void *p_send_ptr, void *p_recv_ptr,
    void *senders_ptr, void *receivers_ptr, void *pre0_ptr,
    uint32_t n_edges, uint32_t h, uint32_t save_pre)
{
    if (n_edges == 0 || h == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_split_edge_add_silu];
        [enc setBuffer:(__bridge id<MTLBuffer>)h0_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)bias_ptr offset:0 atIndex:1];
        [enc setBuffer:(__bridge id<MTLBuffer>)p_send_ptr offset:0 atIndex:2];
        [enc setBuffer:(__bridge id<MTLBuffer>)p_recv_ptr offset:0 atIndex:3];
        [enc setBuffer:(__bridge id<MTLBuffer>)senders_ptr offset:0 atIndex:4];
        [enc setBuffer:(__bridge id<MTLBuffer>)receivers_ptr offset:0 atIndex:5];
        [enc setBuffer:(__bridge id<MTLBuffer>)(pre0_ptr ? pre0_ptr : h0_ptr) offset:0 atIndex:6];
        [enc setBytes:&n_edges length:sizeof(n_edges) atIndex:7];
        [enc setBytes:&h length:sizeof(h) atIndex:8];
        [enc setBytes:&save_pre length:sizeof(save_pre) atIndex:9];
        dispatch_1d(enc, n_edges * h);
        [enc endEncoding];
    }
}

void orb_metal_silu_bwd(OrbMetalContext *ctx, void *cmd_ptr, void *dx_ptr, void *pre_ptr, uint32_t len) {
    if (len == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_silu_bwd];
        [enc setBuffer:(__bridge id<MTLBuffer>)dx_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)pre_ptr offset:0 atIndex:1];
        [enc setBytes:&len length:sizeof(len) atIndex:2];
        dispatch_1d(enc, len);
        [enc endEncoding];
    }
}

void orb_metal_rms_norm_fwd(
    OrbMetalContext *ctx, void *cmd_ptr,
    void *x_ptr, void *w_ptr, void *y_ptr, void *inv_rms_ptr,
    uint32_t rows, uint32_t dim, float eps)
{
    if (rows == 0 || dim == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_rms_norm_fwd];
        [enc setBuffer:(__bridge id<MTLBuffer>)x_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)w_ptr offset:0 atIndex:1];
        [enc setBuffer:(__bridge id<MTLBuffer>)y_ptr offset:0 atIndex:2];
        [enc setBuffer:(__bridge id<MTLBuffer>)inv_rms_ptr offset:0 atIndex:3];
        [enc setBytes:&rows length:sizeof(rows) atIndex:4];
        [enc setBytes:&dim length:sizeof(dim) atIndex:5];
        [enc setBytes:&eps length:sizeof(eps) atIndex:6];
        [enc dispatchThreadgroups:MTLSizeMake(rows, 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
        [enc endEncoding];
    }
}

void orb_metal_rms_norm_bwd(
    OrbMetalContext *ctx, void *cmd_ptr,
    void *x_ptr, void *w_ptr, void *inv_rms_ptr, void *dy_ptr, void *dx_ptr,
    uint32_t rows, uint32_t dim)
{
    if (rows == 0 || dim == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_rms_norm_bwd];
        [enc setBuffer:(__bridge id<MTLBuffer>)x_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)w_ptr offset:0 atIndex:1];
        [enc setBuffer:(__bridge id<MTLBuffer>)inv_rms_ptr offset:0 atIndex:2];
        [enc setBuffer:(__bridge id<MTLBuffer>)dy_ptr offset:0 atIndex:3];
        [enc setBuffer:(__bridge id<MTLBuffer>)dx_ptr offset:0 atIndex:4];
        [enc setBytes:&rows length:sizeof(rows) atIndex:5];
        [enc setBytes:&dim length:sizeof(dim) atIndex:6];
        [enc dispatchThreadgroups:MTLSizeMake(rows, 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
        [enc endEncoding];
    }
}

void orb_metal_attn_sigmoid(
    OrbMetalContext *ctx, void *cmd_ptr,
    void *logits_ptr, void *sig_recv_ptr, void *sig_send_ptr,
    float bias_recv, float bias_send, uint32_t n_edges)
{
    if (n_edges == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_attn_sigmoid];
        [enc setBuffer:(__bridge id<MTLBuffer>)logits_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)sig_recv_ptr offset:0 atIndex:1];
        [enc setBuffer:(__bridge id<MTLBuffer>)sig_send_ptr offset:0 atIndex:2];
        [enc setBytes:&bias_recv length:sizeof(bias_recv) atIndex:3];
        [enc setBytes:&bias_send length:sizeof(bias_send) atIndex:4];
        [enc setBytes:&n_edges length:sizeof(n_edges) atIndex:5];
        dispatch_1d(enc, n_edges);
        [enc endEncoding];
    }
}

void orb_metal_seg_sum_fwd(
    OrbMetalContext *ctx, void *cmd_ptr,
    void *updated_edges_ptr, void *sig_send_ptr, void *sig_recv_ptr, void *cutoffs_ptr,
    void *send_ptr_buf, void *send_idx_buf, void *recv_ptr_buf, void *recv_idx_buf,
    void *sent_agg_ptr, void *recv_agg_ptr,
    uint32_t n_nodes, uint32_t d)
{
    if (n_nodes == 0 || d == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_seg_sum_fwd];
        [enc setBuffer:(__bridge id<MTLBuffer>)updated_edges_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)sig_send_ptr offset:0 atIndex:1];
        [enc setBuffer:(__bridge id<MTLBuffer>)sig_recv_ptr offset:0 atIndex:2];
        [enc setBuffer:(__bridge id<MTLBuffer>)cutoffs_ptr offset:0 atIndex:3];
        [enc setBuffer:(__bridge id<MTLBuffer>)send_ptr_buf offset:0 atIndex:4];
        [enc setBuffer:(__bridge id<MTLBuffer>)send_idx_buf offset:0 atIndex:5];
        [enc setBuffer:(__bridge id<MTLBuffer>)recv_ptr_buf offset:0 atIndex:6];
        [enc setBuffer:(__bridge id<MTLBuffer>)recv_idx_buf offset:0 atIndex:7];
        [enc setBuffer:(__bridge id<MTLBuffer>)sent_agg_ptr offset:0 atIndex:8];
        [enc setBuffer:(__bridge id<MTLBuffer>)recv_agg_ptr offset:0 atIndex:9];
        [enc setBytes:&n_nodes length:sizeof(n_nodes) atIndex:10];
        [enc setBytes:&d length:sizeof(d) atIndex:11];
        dispatch_1d(enc, n_nodes * d);
        [enc endEncoding];
    }
}

void orb_metal_node_concat3(
    OrbMetalContext *ctx, void *cmd_ptr,
    void *nodes_ptr, void *recv_agg_ptr, void *sent_agg_ptr, void *out_ptr,
    uint32_t n_nodes, uint32_t d)
{
    if (n_nodes == 0 || d == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_node_concat3];
        [enc setBuffer:(__bridge id<MTLBuffer>)nodes_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)recv_agg_ptr offset:0 atIndex:1];
        [enc setBuffer:(__bridge id<MTLBuffer>)sent_agg_ptr offset:0 atIndex:2];
        [enc setBuffer:(__bridge id<MTLBuffer>)out_ptr offset:0 atIndex:3];
        [enc setBytes:&n_nodes length:sizeof(n_nodes) atIndex:4];
        [enc setBytes:&d length:sizeof(d) atIndex:5];
        dispatch_1d(enc, n_nodes * d);
        [enc endEncoding];
    }
}

void orb_metal_node_split3(
    OrbMetalContext *ctx, void *cmd_ptr,
    void *d_in_ptr, void *d_nodes_ptr, void *d_recv_agg_ptr, void *d_sent_agg_ptr,
    uint32_t n_nodes, uint32_t d)
{
    if (n_nodes == 0 || d == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_node_split3];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_in_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_nodes_ptr offset:0 atIndex:1];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_recv_agg_ptr offset:0 atIndex:2];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_sent_agg_ptr offset:0 atIndex:3];
        [enc setBytes:&n_nodes length:sizeof(n_nodes) atIndex:4];
        [enc setBytes:&d length:sizeof(d) atIndex:5];
        dispatch_1d(enc, n_nodes * d);
        [enc endEncoding];
    }
}

void orb_metal_seg_sum_bwd_attn(
    OrbMetalContext *ctx, void *cmd_ptr,
    void *d_edges_ptr, void *updated_edges_ptr, void *d_recv_agg_ptr, void *d_sent_agg_ptr,
    void *senders_ptr, void *receivers_ptr, void *sig_recv_ptr, void *sig_send_ptr,
    void *cutoffs_ptr, void *d_updated_edges_ptr, void *d_cutoffs_ptr, void *d_attn_logits_ptr,
    uint32_t n_edges, uint32_t d)
{
    if (n_edges == 0 || d == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_seg_sum_bwd_attn];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_edges_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)updated_edges_ptr offset:0 atIndex:1];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_recv_agg_ptr offset:0 atIndex:2];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_sent_agg_ptr offset:0 atIndex:3];
        [enc setBuffer:(__bridge id<MTLBuffer>)senders_ptr offset:0 atIndex:4];
        [enc setBuffer:(__bridge id<MTLBuffer>)receivers_ptr offset:0 atIndex:5];
        [enc setBuffer:(__bridge id<MTLBuffer>)sig_recv_ptr offset:0 atIndex:6];
        [enc setBuffer:(__bridge id<MTLBuffer>)sig_send_ptr offset:0 atIndex:7];
        [enc setBuffer:(__bridge id<MTLBuffer>)cutoffs_ptr offset:0 atIndex:8];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_updated_edges_ptr offset:0 atIndex:9];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_cutoffs_ptr offset:0 atIndex:10];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_attn_logits_ptr offset:0 atIndex:11];
        [enc setBytes:&n_edges length:sizeof(n_edges) atIndex:12];
        [enc setBytes:&d length:sizeof(d) atIndex:13];
        [enc dispatchThreadgroups:MTLSizeMake(n_edges, 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
        [enc endEncoding];
    }
}

void orb_metal_seg_sum_dh0(
    OrbMetalContext *ctx, void *cmd_ptr,
    void *d_h0_ptr, void *send_ptr_buf, void *send_idx_buf, void *recv_ptr_buf, void *recv_idx_buf,
    void *d_hs_ptr, void *d_hr_ptr,
    uint32_t n_nodes, uint32_t h)
{
    if (n_nodes == 0 || h == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLComputeCommandEncoder> enc = [cmd computeCommandEncoder];
        [enc setComputePipelineState:(__bridge id<MTLComputePipelineState>)ctx->p_seg_sum_dh0];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_h0_ptr offset:0 atIndex:0];
        [enc setBuffer:(__bridge id<MTLBuffer>)send_ptr_buf offset:0 atIndex:1];
        [enc setBuffer:(__bridge id<MTLBuffer>)send_idx_buf offset:0 atIndex:2];
        [enc setBuffer:(__bridge id<MTLBuffer>)recv_ptr_buf offset:0 atIndex:3];
        [enc setBuffer:(__bridge id<MTLBuffer>)recv_idx_buf offset:0 atIndex:4];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_hs_ptr offset:0 atIndex:5];
        [enc setBuffer:(__bridge id<MTLBuffer>)d_hr_ptr offset:0 atIndex:6];
        [enc setBytes:&n_nodes length:sizeof(n_nodes) atIndex:7];
        [enc setBytes:&h length:sizeof(h) atIndex:8];
        dispatch_1d(enc, n_nodes * h);
        [enc endEncoding];
    }
}

void orb_metal_copy_buf(void *cmd_ptr, void *src_ptr, void *dst_ptr, size_t byte_len) {
    if (byte_len == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLBlitCommandEncoder> blit = [cmd blitCommandEncoder];
        [blit copyFromBuffer:(__bridge id<MTLBuffer>)src_ptr
                sourceOffset:0
                    toBuffer:(__bridge id<MTLBuffer>)dst_ptr
           destinationOffset:0
                        size:byte_len];
        [blit endEncoding];
    }
}

void orb_metal_fill_zero(void *cmd_ptr, void *dst_ptr, size_t byte_len) {
    if (byte_len == 0) return;
    @autoreleasepool {
        id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
        id<MTLBlitCommandEncoder> blit = [cmd blitCommandEncoder];
        [blit fillBuffer:(__bridge id<MTLBuffer>)dst_ptr range:NSMakeRange(0, byte_len) value:0];
        [blit endEncoding];
    }
}
