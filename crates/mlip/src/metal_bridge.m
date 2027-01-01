// Native Apple Metal bridge for the OrbMol GNS forward + backward passes.
// Compiled directly by Apple clang via build.rs on macOS (zero external crates).
//
// Every pass is encoded into ONE MTLCommandBuffer and ONE persistent serial
// MTLComputeCommandEncoder over unified shared memory (MTLResourceStorageModeShared),
// with zero atomics. Dense layers run on a custom simdgroup-matrix GEMM with fused
// epilogues (bias, SiLU + pre-activation save, SiLU backward, accumulate, and the split
// edge-MLP sender/receiver gather), so there are no MPS encoder switches or separate
// element-wise passes between layers. Weights may be stored as FP16 (halving weight
// bandwidth); activations and accumulation always stay FP32.

#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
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

inline float orb_dsilu(float x) {
    float s = orb_sigmoid(x);
    return s * (1.0f + x * (1.0f - s));
}

// ---------------------------------------------------------------------------------------
// GEMM: C (M x N) = A (M x K, row-major FP32) * W (K x N, FP16 or FP32), with FP32
// accumulation and a fused epilogue selected by a function constant. Forward layers use
// pre-transposed weights, so every GEMM is "NN".
// ---------------------------------------------------------------------------------------
constant int GEMM_EPI [[function_constant(0)]];
constant bool GEMM_B_HALF [[function_constant(1)]];

constant int EPI_STORE = 0;      // C = acc
constant int EPI_ACCUM = 1;      // C += acc
constant int EPI_BIAS = 2;       // C = acc + bias
constant int EPI_BIAS_SILU = 3;  // pre = acc + bias; (aux = pre); C = silu(pre)
constant int EPI_SILU_BWD = 4;   // C = acc * silu'(aux)
constant int EPI_EDGE_SILU = 5;  // pre = acc + bias + p_send[snd] + p_recv[rcv]; (aux = pre); C = silu(pre)

struct GemmParams {
    uint m;
    uint n;
    uint k;
    uint save_aux;
    uint k_chunk;   // K range per split (multiple of 16); == k when not split
    uint m_pad;     // row stride between split partial products
};

struct EpiArgs {
    device float *c;
    device const float *bias;
    device float *aux;
    device const uint *senders;
    device const uint *receivers;
    device const float *p_send;
    device const float *p_recv;
};

inline void orb_apply_epi(float v, uint gm, uint gn, uint N, uint save_aux, thread const EpiArgs &ea) {
    uint idx = gm * N + gn;
    if (GEMM_EPI == EPI_STORE) {
        ea.c[idx] = v;
    } else if (GEMM_EPI == EPI_ACCUM) {
        ea.c[idx] += v;
    } else if (GEMM_EPI == EPI_BIAS) {
        ea.c[idx] = v + ea.bias[gn];
    } else if (GEMM_EPI == EPI_BIAS_SILU) {
        float pre = v + ea.bias[gn];
        if (save_aux != 0u) ea.aux[idx] = pre;
        ea.c[idx] = orb_silu(pre);
    } else if (GEMM_EPI == EPI_SILU_BWD) {
        ea.c[idx] = v * orb_dsilu(ea.aux[idx]);
    } else {
        uint s = ea.senders[gm];
        uint r = ea.receivers[gm];
        float pre = v + ea.bias[gn] + ea.p_send[s * N + gn] + ea.p_recv[r * N + gn];
        if (save_aux != 0u) ea.aux[idx] = pre;
        ea.c[idx] = orb_silu(pre);
    }
}

// Apply the fused epilogue straight from the accumulator registers: in an 8x8 simdgroup
// matrix, lane l holds elements (row, col) and (row, col + 1) with
// row = (q & 4) + (l / 2) % 4, col = (q & 2) * 2 + (l % 2) * 2, q = l / 4.
// Rows >= M (tile padding) are skipped.
template <int FM, int FN>
inline void orb_epilogue(thread simdgroup_float8x8 (&acc)[FM][FN], uint m0, uint n0, uint M,
                         uint N, uint save_aux, thread const EpiArgs &ea, uint lane) {
    const uint q = lane / 4;
    const uint fr = (q & 4) + (lane / 2) % 4;
    const uint fc = (q & 2) * 2 + (lane % 2) * 2;
#pragma clang loop unroll(full)
    for (int i = 0; i < FM; ++i) {
        uint gm = m0 + i * 8 + fr;
        if (gm >= M) continue;
#pragma clang loop unroll(full)
        for (int j = 0; j < FN; ++j) {
            uint gn = n0 + j * 8 + fc;
            thread auto &el = acc[i][j].thread_elements();
            if (gn < N) orb_apply_epi(el[0], gm, gn, N, save_aux, ea);
            if (gn + 1 < N) orb_apply_epi(el[1], gm, gn + 1, N, save_aux, ea);
        }
    }
}

// Fast path: simdgroup-matrix fragments are loaded straight from device memory (no
// threadgroup staging), K unrolled by 16. Each SIMD group computes SM x SN.
// The 32x32 kernel uses a 1x2 grid. Smaller kernels can also process a second row of tiles.
// Requires K % 16 == 0, N % (2 * SN) == 0 and A/C allocations padded to whole row tiles
// (padding rows are computed but never stored by the epilogue).
// tgid.z selects a K split of length p.k_chunk; split partials go to c + z * m_pad * N.
template <int SM, int SN, typename BT>
inline void orb_gemm_direct(device const float *a, device const BT *b, constant GemmParams &p,
                            thread EpiArgs &ea, uint3 tgid, uint tid, uint sg) {
    constexpr int FM = SM / 8;
    constexpr int FN = SN / 8;
    const uint N = p.n;
    const uint K = p.k;
    // For wide layers, keep four row tiles on the same weight panel before
    // advancing across N. Incomplete groups keep the original grid order.
    if (SM == 32 && N == 1024 && (tgid.y | 3u) < (p.m + 31) / 32) {
        uint block = (N / (2 * SN)) * (tgid.y & 3u) + tgid.x;
        tgid.y = (tgid.y & ~3u) + (block & 3u);
        tgid.x = block / 4;
    }
    constexpr int rows = SM == 32 ? SM : 2 * SM;
    const uint m0 = tgid.y * rows + (sg / 2) * SM;
    const uint n0 = tgid.x * (2 * SN) + (sg % 2) * SN;
    const uint kb = tgid.z * p.k_chunk;
    const uint ke = min(K, kb + p.k_chunk);

    simdgroup_float8x8 acc[FM][FN];
#pragma clang loop unroll(full)
    for (int i = 0; i < FM; ++i) {
#pragma clang loop unroll(full)
        for (int j = 0; j < FN; ++j) {
            acc[i][j] = make_filled_simdgroup_matrix<float, 8, 8>(0.0f);
        }
    }
    device const float *ap = a + m0 * K;
    // Packed W layout: [K/8, N/8, 8, 8], matching upload_weight.
    device const BT *bp = b + n0 * 8;
    for (uint k0 = kb; k0 < ke; k0 += 16) {
        simdgroup_float8x8 af[2][FM];
        simdgroup_matrix<BT, 8, 8> bf[2][FN];
#pragma clang loop unroll(full)
        for (int u = 0; u < 2; ++u) {
#pragma clang loop unroll(full)
            for (int i = 0; i < FM; ++i) {
                simdgroup_load(af[u][i], ap + i * 8 * K + k0 + u * 8, K);
            }
#pragma clang loop unroll(full)
            for (int j = 0; j < FN; ++j) {
                simdgroup_load(bf[u][j], bp + (k0 + u * 8) * N + j * 64, 8);
            }
        }
#pragma clang loop unroll(full)
        for (int u = 0; u < 2; ++u) {
#pragma clang loop unroll(full)
            for (int i = 0; i < FM; ++i) {
#pragma clang loop unroll(full)
                for (int j = 0; j < FN; ++j) {
                    simdgroup_multiply_accumulate(acc[i][j], af[u][i], bf[u][j], acc[i][j]);
                }
            }
        }
    }

    if (p.k_chunk < K || GEMM_EPI == EPI_STORE) {
        device float *dst = ea.c + (p.k_chunk < K ? tgid.z * p.m_pad * N : 0u);
#pragma clang loop unroll(full)
        for (int i = 0; i < FM; ++i) {
#pragma clang loop unroll(full)
            for (int j = 0; j < FN; ++j) {
                simdgroup_store(acc[i][j], dst + (m0 + i * 8) * N + n0 + j * 8, N);
            }
        }
        return;
    }
    orb_epilogue<FM, FN>(acc, m0, n0, p.m, N, p.save_aux, ea, tid & 31u);
}

#define ORB_GEMM_ARGS                                                                  \
    device const float *a [[buffer(0)]],                                               \
    device float *c [[buffer(2)]],                                                     \
    device const float *bias [[buffer(3)]],                                            \
    device float *aux [[buffer(4)]],                                                   \
    device const uint *senders [[buffer(5)]],                                          \
    device const uint *receivers [[buffer(6)]],                                        \
    device const float *p_send [[buffer(7)]],                                          \
    device const float *p_recv [[buffer(8)]],                                          \
    constant GemmParams &p [[buffer(9)]],                                              \
    uint3 tgid [[threadgroup_position_in_grid]],                                       \
    uint tid [[thread_index_in_threadgroup]],                                          \
    uint sg [[simdgroup_index_in_threadgroup]]

#define ORB_GEMM_DIRECT(NAME, SM, SN, BT)                                              \
kernel void NAME(device const BT *b [[buffer(1)]], ORB_GEMM_ARGS) {                    \
    EpiArgs ea = {c, bias, aux, senders, receivers, p_send, p_recv};                   \
    orb_gemm_direct<SM, SN, BT>(a, b, p, ea, tgid, tid, sg);                           \
}

ORB_GEMM_DIRECT(k_gemm_32x32_h, 32, 32, half)
ORB_GEMM_DIRECT(k_gemm_16x32_h, 16, 32, half)
ORB_GEMM_DIRECT(k_gemm_8x32_h, 8, 32, half)
ORB_GEMM_DIRECT(k_gemm_32x32_f, 32, 32, float)
ORB_GEMM_DIRECT(k_gemm_16x32_f, 16, 32, float)
ORB_GEMM_DIRECT(k_gemm_8x32_f, 8, 32, float)

// Generic fallback for any shape: 32x32 tiles staged through threadgroup memory with full
// bounds checks (B element type from GEMM_B_HALF). Split partials go to c + z * m_pad * N.
kernel void k_gemm_guarded(device const void *b [[buffer(1)]], ORB_GEMM_ARGS) {
    constexpr int BM = 32;
    constexpr int BN = 32;
    constexpr int BK = 16;
    constexpr int LDA = BK + 4;
    constexpr int LDB = BN + 4;
    threadgroup float as[BM * LDA];
    threadgroup float bs[BK * LDB];
    EpiArgs ea = {c, bias, aux, senders, receivers, p_send, p_recv};
    const uint M = p.m;
    const uint N = p.n;
    const uint K = p.k;
    const uint m0 = tgid.y * BM;
    const uint n0 = tgid.x * BN;
    const uint kb = tgid.z * p.k_chunk;
    const uint ke = min(K, kb + p.k_chunk);
    const uint sm = (sg / 2) * 16;
    const uint sn = (sg % 2) * 16;
    device const half *bh = (device const half *)b;
    device const float *bf = (device const float *)b;

    simdgroup_float8x8 acc[2][2];
#pragma clang loop unroll(full)
    for (int i = 0; i < 2; ++i) {
#pragma clang loop unroll(full)
        for (int j = 0; j < 2; ++j) {
            acc[i][j] = make_filled_simdgroup_matrix<float, 8, 8>(0.0f);
        }
    }
    for (uint k0 = kb; k0 < ke; k0 += BK) {
        for (uint i = tid; i < uint(BM * BK); i += 128) {
            uint r = i / BK;
            uint cc = i % BK;
            uint gm = m0 + r;
            uint gk = k0 + cc;
            as[r * LDA + cc] = (gm < M && gk < ke) ? a[gm * K + gk] : 0.0f;
        }
        for (uint i = tid; i < uint(BK * BN); i += 128) {
            uint r = i / BN;
            uint cc = i % BN;
            uint gk = k0 + r;
            uint gn = n0 + cc;
            float v = 0.0f;
            if (gk < ke && gn < N) {
                uint idx = (K % 8 == 0 && N % 8 == 0)
                    ? (gk / 8) * 8 * N + (gn / 8) * 64 + (gk % 8) * 8 + gn % 8
                    : gk * N + gn;
                v = GEMM_B_HALF ? float(bh[idx]) : bf[idx];
            }
            bs[r * LDB + cc] = v;
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
#pragma clang loop unroll(full)
        for (int kk = 0; kk < BK; kk += 8) {
            simdgroup_float8x8 af[2];
            simdgroup_float8x8 bfm[2];
#pragma clang loop unroll(full)
            for (int i = 0; i < 2; ++i) {
                simdgroup_load(af[i], as + (sm + i * 8) * LDA + kk, LDA);
                simdgroup_load(bfm[i], bs + kk * LDB + sn + i * 8, LDB);
            }
#pragma clang loop unroll(full)
            for (int i = 0; i < 2; ++i) {
#pragma clang loop unroll(full)
                for (int j = 0; j < 2; ++j) {
                    simdgroup_multiply_accumulate(acc[i][j], af[i], bfm[j], acc[i][j]);
                }
            }
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    if (p.k_chunk < K) {
        ea.c += tgid.z * p.m_pad * N;
    }
    orb_epilogue<2, 2>(acc, m0 + sm, n0 + sn, M, N, p.save_aux, ea, tid & 31u);
}

// Sum `splits` partial (M x N) products and apply the fused epilogue.
kernel void k_gemm_reduce(
    device const float *partial [[buffer(1)]],
    device float *c [[buffer(2)]],
    device const float *bias [[buffer(3)]],
    device float *aux [[buffer(4)]],
    device const uint *senders [[buffer(5)]],
    device const uint *receivers [[buffer(6)]],
    device const float *p_send [[buffer(7)]],
    device const float *p_recv [[buffer(8)]],
    constant GemmParams &p [[buffer(9)]],
    constant uint &splits [[buffer(10)]],
    uint gid [[thread_position_in_grid]])
{
    uint total = p.m * p.n;
    if (gid >= total) return;
    float v = 0.0f;
    for (uint z = 0; z < splits; ++z) {
        v += partial[z * p.m_pad * p.n + gid];
    }
    EpiArgs ea = {c, bias, aux, senders, receivers, p_send, p_recv};
    uint gm = gid / p.n;
    orb_apply_epi(v, gm, gid - gm * p.n, p.n, p.save_aux, ea);
}

// ---------------------------------------------------------------------------------------
// Element-wise and graph kernels.
// ---------------------------------------------------------------------------------------
// One SIMD group per edge. Each lane expands a four-channel angular
// fragment with a single cutoff-weighted radial component.
kernel void k_edge_basis(
    device const float *basis [[buffer(0)]],
    device float4 *dst [[buffer(1)]],
    uint gid [[thread_position_in_grid]])
{
    device const float *row = basis + (gid / 32u) * 24u;
    device const float4 *sh = (device const float4 *)(row + 8u);
    dst[gid] = row[(gid / 4u) % 8u] * sh[gid % 4u];
}

kernel void k_fill_zero(
    device float *dst [[buffer(0)]],
    constant uint &len [[buffer(1)]],
    uint gid [[thread_position_in_grid]])
{
    if (gid >= len) return;
    dst[gid] = 0.0f;
}

kernel void k_copy(
    device const float *src [[buffer(0)]],
    device float *dst [[buffer(1)]],
    constant uint &len [[buffer(2)]],
    uint gid [[thread_position_in_grid]])
{
    if (gid >= len) return;
    dst[gid] = src[gid];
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

// One SIMD group (32 threads) per row; dim is typically 256.
kernel void k_rms_norm_fwd(
    device const float *x [[buffer(0)]],
    device const float *weight [[buffer(1)]],
    device float *y_out [[buffer(2)]],
    device float *inv_rms_out [[buffer(3)]],
    constant uint &rows [[buffer(4)]],
    constant uint &dim [[buffer(5)]],
    constant float &eps [[buffer(6)]],
    uint row [[threadgroup_position_in_grid]],
    uint lane [[thread_index_in_simdgroup]])
{
    if (row >= rows) return;
    device const float *xr = x + row * dim;
    device float *yr = y_out + row * dim;
    float partial = 0.0f;
    for (uint j = lane; j < dim; j += 32) partial += xr[j] * xr[j];
    float r_inv = rsqrt(simd_sum(partial) / float(dim) + eps);
    if (lane == 0) inv_rms_out[row] = r_inv;
    for (uint j = lane; j < dim; j += 32) yr[j] = weight[j] * xr[j] * r_inv;
}

kernel void k_rms_norm_bwd(
    device const float *x [[buffer(0)]],
    device const float *weight [[buffer(1)]],
    device const float *inv_rms [[buffer(2)]],
    device const float *dy [[buffer(3)]],
    device float *dx_out [[buffer(4)]],
    constant uint &rows [[buffer(5)]],
    constant uint &dim [[buffer(6)]],
    uint row [[threadgroup_position_in_grid]],
    uint lane [[thread_index_in_simdgroup]])
{
    if (row >= rows) return;
    device const float *xr = x + row * dim;
    device const float *dyr = dy + row * dim;
    device float *dxr = dx_out + row * dim;
    float partial = 0.0f;
    for (uint j = lane; j < dim; j += 32) partial += dyr[j] * weight[j] * xr[j];
    float r_inv = inv_rms[row];
    float coeff = (r_inv * r_inv) * (simd_sum(partial) / float(dim));
    for (uint j = lane; j < dim; j += 32) dxr[j] = r_inv * (dyr[j] * weight[j] - coeff * xr[j]);
}

// Attention logits (edges . W_attn^T + b) fused with the sigmoid gates.
// One simdgroup (32 threads) per edge; W_attn is FP32 (2, d): row 0 = receive, row 1 = send.
kernel void k_attn_fwd(
    device const float *edges [[buffer(0)]],
    device const float *attn_w [[buffer(1)]],
    device float *sig_recv [[buffer(2)]],
    device float *sig_send [[buffer(3)]],
    constant float &bias_recv [[buffer(4)]],
    constant float &bias_send [[buffer(5)]],
    constant uint &n_edges [[buffer(6)]],
    constant uint &d [[buffer(7)]],
    uint e [[threadgroup_position_in_grid]],
    uint lane [[thread_index_in_simdgroup]])
{
    if (e >= n_edges) return;
    device const float *row = edges + e * d;
    float lr = 0.0f;
    float ls = 0.0f;
    for (uint j = lane; j < d; j += 32) {
        float v = row[j];
        lr += v * attn_w[j];
        ls += v * attn_w[d + j];
    }
    lr = simd_sum(lr);
    ls = simd_sum(ls);
    if (lane == 0) {
        sig_recv[e] = orb_sigmoid(lr + bias_recv);
        sig_send[e] = orb_sigmoid(ls + bias_send);
    }
}

// Deterministic zero-atomic CSR segment sum for both sender and receiver aggregations.
// Pack [node, received, sent] directly into the next MLP input.
kernel void k_seg_sum_fwd(
    device const float *updated_edges [[buffer(0)]],
    device const float *sig_send [[buffer(1)]],
    device const float *sig_recv [[buffer(2)]],
    device const float *cutoffs [[buffer(3)]],
    device const uint *send_ptr [[buffer(4)]],
    device const uint *send_idx [[buffer(5)]],
    device const uint *recv_ptr [[buffer(6)]],
    device const uint *recv_idx [[buffer(7)]],
    device const float *nodes [[buffer(8)]],
    device float *out [[buffer(9)]],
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

    float r_acc = 0.0f;
    uint rb = recv_ptr[node];
    uint re = recv_ptr[node + 1];
    for (uint p = rb; p < re; ++p) {
        uint e = recv_idx[p];
        r_acc += updated_edges[e * d + j] * (sig_recv[e] * cutoffs[e]);
    }
    uint base = node * 3 * d + j;
    out[base] = nodes[gid];
    out[base + d] = r_acc;
    out[base + 2 * d] = s_acc;
}

kernel void k_node_no_edges(
    device const float *nodes [[buffer(0)]],
    device float *out [[buffer(1)]],
    constant uint &n_nodes [[buffer(2)]],
    constant uint &d [[buffer(3)]],
    uint gid [[thread_position_in_grid]])
{
    uint total = n_nodes * d;
    if (gid >= total) return;
    uint i = gid / d;
    uint j = gid - i * d;
    uint base = i * 3 * d;
    out[base + j] = nodes[gid];
    out[base + d + j] = 0.0f;
    out[base + 2 * d + j] = 0.0f;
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

// One threadgroup (256 threads) per edge for backward through segment sums & attention gates,
// fused with the attention-logit backprop into the layer-input edge gradient
// (d_edges += d_logits . W_attn).
kernel void k_seg_sum_bwd_attn(
    device float *d_edges [[buffer(0)]],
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
    device const float *attn_w [[buffer(11)]],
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
    float gr = sh_r[0];
    float gs = sh_s[0];
    float dl_r = gr * c * sr * (1.0f - sr);
    float dl_s = gs * c * ss * (1.0f - ss);
    if (tid == 0) {
        d_cutoffs[e] += gr * sr + gs * ss;
    }
    for (uint j = tid; j < d; j += tg_size) {
        d_edges[e * d + j] += dl_r * attn_w[j] + dl_s * attn_w[d + j];
    }
}

// Sum adjacent channels together without changing the addition order within
// any channel. The sender and receiver lists share the same feature matrix.
template <typename T>
inline T orb_channel_sum(device const T *src, device const uint *ptr, device const uint *idx,
                         uint node, uint width, uint j) {
    T sum = 0.0f;
    const uint end = ptr[node + 1];
    for (uint p = ptr[node]; p < end; ++p) {
        sum += src[idx[p] * width + j];
    }
    return sum;
}

kernel void k_seg_sum_dh0(
    device const float *d_h0 [[buffer(0)]],
    device const uint *send_ptr [[buffer(1)]],
    device const uint *send_idx [[buffer(2)]],
    device const uint *recv_ptr [[buffer(3)]],
    device const uint *recv_idx [[buffer(4)]],
    device float *d_hs [[buffer(5)]],
    device float *d_hr [[buffer(6)]],
    constant uint &h [[buffer(7)]],
    uint gid [[thread_position_in_grid]])
{
    if ((h & 3u) == 0) {
        uint width = h / 4;
        uint node = gid / width;
        uint j = gid % width;
        device const float4 *src = (device const float4 *)d_h0;
        ((device float4 *)d_hs)[gid] = orb_channel_sum(src, send_ptr, send_idx, node, width, j);
        ((device float4 *)d_hr)[gid] = orb_channel_sum(src, recv_ptr, recv_idx, node, width, j);
    } else {
        uint node = gid / h;
        uint j = gid % h;
        d_hs[gid] = orb_channel_sum(d_h0, send_ptr, send_idx, node, h, j);
        d_hr[gid] = orb_channel_sum(d_h0, recv_ptr, recv_idx, node, h, j);
    }
}
)MSL";

enum {
    PSO_EDGE_BASIS,
    PSO_FILL_ZERO,
    PSO_COPY,
    PSO_ADD_BIAS,
    PSO_ADD_INPLACE,
    PSO_RMS_NORM_FWD,
    PSO_RMS_NORM_BWD,
    PSO_ATTN_FWD,
    PSO_SEG_SUM_FWD,
    PSO_NODE_NO_EDGES,
    PSO_NODE_SPLIT3,
    PSO_SEG_SUM_BWD_ATTN,
    PSO_SEG_SUM_DH0,
    PSO_COUNT
};

static const char *const kPsoNames[PSO_COUNT] = {
    "k_edge_basis",
    "k_fill_zero",
    "k_copy",
    "k_add_bias",
    "k_add_inplace",
    "k_rms_norm_fwd",
    "k_rms_norm_bwd",
    "k_attn_fwd",
    "k_seg_sum_fwd",
    "k_node_no_edges",
    "k_node_split3",
    "k_seg_sum_bwd_attn",
    "k_seg_sum_dh0",
};

// GEMM pipelines: direct tile configs x weight type x epilogue, plus guarded and reduce.
#define GEMM_EPI_COUNT 6
#define GEMM_DIRECT_CFGS 3

typedef struct {
    id<MTLDevice> device;
    id<MTLCommandQueue> queue;
    id<MTLLibrary> library;
    id<MTLComputePipelineState> psos[PSO_COUNT];
    id<MTLComputePipelineState> gemm_direct[GEMM_DIRECT_CFGS][2][GEMM_EPI_COUNT];
    id<MTLComputePipelineState> gemm_guarded[2][GEMM_EPI_COUNT];
    id<MTLComputePipelineState> gemm_reduce[GEMM_EPI_COUNT];
    // Split-K partial products (grown on demand).
    id<MTLBuffer> partial;
    // Persistent compute encoder for the command buffer currently being encoded.
    id<MTLCommandBuffer> enc_cmd;
    id<MTLComputeCommandEncoder> enc;
    // Set when a dispatch could not be encoded; the command buffer then reports failure.
    int encode_failed;
} OrbMetalContext;

typedef struct {
    uint32_t m;
    uint32_t n;
    uint32_t k;
    uint32_t save_aux;
    uint32_t k_chunk;
    uint32_t m_pad;
} OrbGemmParams;

static id<MTLComputePipelineState> make_pso(OrbMetalContext *ctx, NSString *name,
                                            MTLFunctionConstantValues *consts) {
    NSError *err = nil;
    id<MTLFunction> fn = consts
        ? [ctx->library newFunctionWithName:name constantValues:consts error:&err]
        : [ctx->library newFunctionWithName:name];
    if (!fn) {
        fprintf(stderr, "orb-metal: missing kernel %s: %s\n", [name UTF8String],
                err ? [[err localizedDescription] UTF8String] : "");
        return nil;
    }
    id<MTLComputePipelineState> pso = [ctx->device newComputePipelineStateWithFunction:fn
                                                                                 error:&err];
    if (!pso) {
        fprintf(stderr, "orb-metal: pipeline error for %s: %s\n", [name UTF8String],
                [[err localizedDescription] UTF8String]);
    }
    return pso;
}

void orb_metal_destroy(OrbMetalContext *ctx) {
    if (!ctx) return;
    @autoreleasepool {
        if (ctx->enc) {
            [ctx->enc endEncoding];
        }
        ctx->enc = nil;
        ctx->enc_cmd = nil;
        for (int i = 0; i < PSO_COUNT; ++i) ctx->psos[i] = nil;
        for (int e = 0; e < GEMM_EPI_COUNT; ++e) {
            for (int h = 0; h < 2; ++h) {
                for (int g = 0; g < GEMM_DIRECT_CFGS; ++g) ctx->gemm_direct[g][h][e] = nil;
                ctx->gemm_guarded[h][e] = nil;
            }
            ctx->gemm_reduce[e] = nil;
        }
        ctx->partial = nil;
        ctx->library = nil;
        ctx->queue = nil;
        ctx->device = nil;
        free(ctx);
    }
}

OrbMetalContext *orb_metal_create(void) {
    @autoreleasepool {
        OrbMetalContext *ctx = (OrbMetalContext *)calloc(1, sizeof(OrbMetalContext));
        if (!ctx) return NULL;
        ctx->device = MTLCreateSystemDefaultDevice();
        if (!ctx->device || ![ctx->device supportsFamily:MTLGPUFamilyApple7]) {
            // simdgroup_matrix GEMMs need Apple Silicon (Apple7+) GPUs.
            orb_metal_destroy(ctx);
            return NULL;
        }
        ctx->queue = [ctx->device newCommandQueue];
        NSError *err = nil;
        MTLCompileOptions *opts = [[MTLCompileOptions alloc] init];
        ctx->library = [ctx->device newLibraryWithSource:kOrbMetalShaders options:opts error:&err];
        if (!ctx->queue || !ctx->library) {
            if (err) {
                fprintf(stderr, "orb-metal: shader compile error: %s\n",
                        [[err localizedDescription] UTF8String]);
            }
            orb_metal_destroy(ctx);
            return NULL;
        }
        for (int i = 0; i < PSO_COUNT; ++i) {
            ctx->psos[i] = make_pso(ctx, [NSString stringWithUTF8String:kPsoNames[i]], nil);
            if (!ctx->psos[i]) {
                orb_metal_destroy(ctx);
                return NULL;
            }
        }
        return ctx;
    }
}

static MTLFunctionConstantValues *gemm_constants(int epi, int b_half) {
    MTLFunctionConstantValues *consts = [[MTLFunctionConstantValues alloc] init];
    int32_t e = epi;
    bool bh = b_half != 0;
    [consts setConstantValue:&e type:MTLDataTypeInt atIndex:0];
    [consts setConstantValue:&bh type:MTLDataTypeBool atIndex:1];
    return consts;
}

// Direct tile configs: per-simdgroup SM x SN. Select and pad in pairs of rows
// as before so that the split-K reduction order is unchanged.
static const uint32_t kDirectSM[GEMM_DIRECT_CFGS] = {32, 16, 8};
static const uint32_t kDirectSN = 32;
// With packed weights the 32x32 tile beat 32x64 on M4 for large edge batches.
// Use 16x32 when there are too few threadgroups to fill the GPU.
static const uint64_t kDirectMinTgs[GEMM_DIRECT_CFGS] = {96, 0, 0};
// Output grids below this many threadgroups are split along K to fill the GPU.
static const uint32_t kSplitTargetTgs = 32;

static id<MTLComputePipelineState> gemm_direct_pso(OrbMetalContext *ctx, int cfg, int b_half,
                                                   int epi) {
    if (!ctx->gemm_direct[cfg][b_half][epi]) {
        NSString *name = [NSString stringWithFormat:@"k_gemm_%ux%u_%s", kDirectSM[cfg],
                                                    kDirectSN, b_half ? "h" : "f"];
        ctx->gemm_direct[cfg][b_half][epi] = make_pso(ctx, name, gemm_constants(epi, b_half));
    }
    return ctx->gemm_direct[cfg][b_half][epi];
}

static id<MTLComputePipelineState> gemm_guarded_pso(OrbMetalContext *ctx, int b_half, int epi) {
    if (!ctx->gemm_guarded[b_half][epi]) {
        ctx->gemm_guarded[b_half][epi] =
            make_pso(ctx, @"k_gemm_guarded", gemm_constants(epi, b_half));
    }
    return ctx->gemm_guarded[b_half][epi];
}

static id<MTLComputePipelineState> gemm_reduce_pso(OrbMetalContext *ctx, int epi) {
    if (!ctx->gemm_reduce[epi]) {
        ctx->gemm_reduce[epi] = make_pso(ctx, @"k_gemm_reduce", gemm_constants(epi, 0));
    }
    return ctx->gemm_reduce[epi];
}

// Compile every GEMM pipeline for the given weight type up front, in parallel, so the first
// evaluation does not pay for lazy pipeline compilation. Returns -1 if any pipeline failed.
int orb_metal_prewarm(OrbMetalContext *ctx, int b_half) {
    @autoreleasepool {
        dispatch_group_t group = dispatch_group_create();
        dispatch_queue_t q = dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0);
        for (int e = 0; e < GEMM_EPI_COUNT; ++e) {
            dispatch_group_async(group, q, ^{
                @autoreleasepool {
                    for (int g = 0; g < GEMM_DIRECT_CFGS; ++g) {
                        NSString *name = [NSString stringWithFormat:@"k_gemm_%ux%u_%s",
                                                                    kDirectSM[g], kDirectSN,
                                                                    b_half ? "h" : "f"];
                        ctx->gemm_direct[g][b_half][e] =
                            make_pso(ctx, name, gemm_constants(e, b_half));
                    }
                    ctx->gemm_guarded[b_half][e] =
                        make_pso(ctx, @"k_gemm_guarded", gemm_constants(e, b_half));
                    ctx->gemm_reduce[e] = make_pso(ctx, @"k_gemm_reduce", gemm_constants(e, 0));
                }
            });
        }
        dispatch_group_wait(group, DISPATCH_TIME_FOREVER);
        for (int e = 0; e < GEMM_EPI_COUNT; ++e) {
            for (int g = 0; g < GEMM_DIRECT_CFGS; ++g) {
                if (!ctx->gemm_direct[g][b_half][e]) return -1;
            }
            if (!ctx->gemm_guarded[b_half][e] || !ctx->gemm_reduce[e]) return -1;
        }
        return 0;
    }
}

void *orb_metal_buf_alloc(OrbMetalContext *ctx, size_t byte_len) {
    @autoreleasepool {
        size_t sz = byte_len < 16 ? 16 : byte_len;
        id<MTLBuffer> buf = [ctx->device newBufferWithLength:sz
                                                     options:MTLResourceStorageModeShared];
        return (__bridge_retained void *)buf;
    }
}

void *orb_metal_buf_from_bytes(OrbMetalContext *ctx, const void *ptr, size_t byte_len) {
    @autoreleasepool {
        size_t sz = byte_len < 16 ? 16 : byte_len;
        id<MTLBuffer> buf = [ctx->device newBufferWithLength:sz
                                                     options:MTLResourceStorageModeShared];
        if (byte_len > 0 && ptr) {
            memcpy([buf contents], ptr, byte_len);
        }
        return (__bridge_retained void *)buf;
    }
}

// FP16 copy of `count` floats. When `lossless_only` is set, returns NULL unless every value
// round-trips exactly (e.g. weights shipped as FP16 checkpoints), so callers fall back to FP32.
void *orb_metal_buf_from_f32_as_f16(OrbMetalContext *ctx, const float *ptr, size_t count,
                                    int lossless_only) {
    @autoreleasepool {
        size_t byte_len = count * sizeof(__fp16);
        size_t sz = byte_len < 16 ? 16 : byte_len;
        id<MTLBuffer> buf = [ctx->device newBufferWithLength:sz
                                                     options:MTLResourceStorageModeShared];
        if (!buf) return NULL;
        __fp16 *dst = (__fp16 *)[buf contents];
        int lossless = 1;
        for (size_t i = 0; i < count; ++i) {
            __fp16 h = (__fp16)ptr[i];
            lossless &= (float)h == ptr[i];
            dst[i] = h;
        }
        if (lossless_only && !lossless) return NULL;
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

static void end_encoder(OrbMetalContext *ctx) {
    if (ctx->enc) {
        [ctx->enc endEncoding];
        ctx->enc = nil;
    }
    ctx->enc_cmd = nil;
}

static id<MTLComputeCommandEncoder> encoder(OrbMetalContext *ctx, void *cmd_ptr) {
    id<MTLCommandBuffer> cmd = (__bridge id<MTLCommandBuffer>)cmd_ptr;
    if (ctx->enc && ctx->enc_cmd == cmd) {
        return ctx->enc;
    }
    end_encoder(ctx);
    // Serial dispatch: each dispatch observes all writes of the previous ones.
    ctx->enc = [cmd computeCommandEncoder];
    ctx->enc_cmd = cmd;
    return ctx->enc;
}

void *orb_metal_cmd_begin(OrbMetalContext *ctx) {
    @autoreleasepool {
        // Retained references: workspace buffers may grow (be reallocated) mid-encode.
        id<MTLCommandBuffer> cmd = [ctx->queue commandBuffer];
        return (__bridge_retained void *)cmd;
    }
}

int orb_metal_cmd_commit_and_wait(OrbMetalContext *ctx, void *cmd_ptr) {
    @autoreleasepool {
        end_encoder(ctx);
        id<MTLCommandBuffer> cmd = (__bridge_transfer id<MTLCommandBuffer>)cmd_ptr;
        if (ctx->encode_failed) {
            // Never run a partially encoded pass: its outputs would be stale.
            ctx->encode_failed = 0;
            fprintf(stderr, "orb-metal: command buffer not committed: a GEMM pipeline is missing\n");
            return -1;
        }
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

// Release a command buffer that will never be committed (early error return).
void orb_metal_cmd_discard(OrbMetalContext *ctx, void *cmd_ptr) {
    @autoreleasepool {
        end_encoder(ctx);
        ctx->encode_failed = 0;
        CFRelease(cmd_ptr);
    }
}

uint64_t orb_metal_working_set(OrbMetalContext *ctx) {
    return ctx->device.recommendedMaxWorkingSetSize;
}

void orb_metal_device_name(OrbMetalContext *ctx, char *out_buf, size_t max_len) {
    if (!out_buf || max_len == 0) return;
    out_buf[0] = '\0';
    if (!ctx) return;
    @autoreleasepool {
        const char *name = [[ctx->device name] UTF8String];
        if (name) {
            strncpy(out_buf, name, max_len - 1);
            out_buf[max_len - 1] = '\0';
        }
    }
}

#define BUF(p) ((__bridge id<MTLBuffer>)(p))

static inline void dispatch_1d(id<MTLComputeCommandEncoder> enc, uint32_t total) {
    [enc dispatchThreads:MTLSizeMake(total, 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
}

static inline id<MTLComputeCommandEncoder> begin_kernel(OrbMetalContext *ctx, void *cmd_ptr,
                                                        int pso) {
    id<MTLComputeCommandEncoder> enc = encoder(ctx, cmd_ptr);
    [enc setComputePipelineState:ctx->psos[pso]];
    return enc;
}

// Fused-epilogue GEMM `C = A (m x k) * W (k x n)` (see the MSL `EPI_*` constants). Unused
// optional buffers may be NULL. Small output grids (e.g. node-sized GEMMs with M ~ 20) are
// split along K over extra threadgroups and reduced by a second dispatch that applies the
// epilogue.
void orb_metal_gemm(
    OrbMetalContext *ctx, void *cmd_ptr,
    int b_f16, int epi,
    uint32_t m, uint32_t n, uint32_t k,
    void *a, void *b, void *c, void *bias, void *aux, uint32_t save_aux,
    void *senders, void *receivers, void *p_send, void *p_recv)
{
    if (m == 0 || n == 0) return;
    @autoreleasepool {
        // Pick the largest direct tile that still yields enough threadgroups.
        int cfg = -1;
        uint32_t tile_m = 32, tile_n = 32;
        if (k % 16 == 0) {
            // Tiny molecules fit in one 8-row fragment per SIMD group.
            int first = m <= 8 ? GEMM_DIRECT_CFGS - 1 : 0;
            for (int g = first; g < GEMM_DIRECT_CFGS; ++g) {
                uint32_t tm = 2 * kDirectSM[g], tn = 2 * kDirectSN;
                if (n % tn != 0) continue;
                uint64_t tgs = (uint64_t)((m + tm - 1) / tm) * (n / tn);
                uint32_t m_pad = (m + tm - 1) / tm * tm;
                size_t a_need = (size_t)m_pad * k * sizeof(float);
                size_t c_need = (size_t)m_pad * n * sizeof(float);
                if ([BUF(a) length] < a_need || [BUF(c) length] < c_need) continue;
                if (tgs >= kDirectMinTgs[g]) {
                    cfg = g;
                    tile_m = tm;
                    tile_n = tn;
                    break;
                }
            }
        }
        uint32_t m_pad = cfg >= 0 ? (m + tile_m - 1) / tile_m * tile_m : m;
        uint64_t tiles = (uint64_t)(m_pad / tile_m + (m_pad % tile_m != 0)) * ((n + tile_n - 1) / tile_n);
        uint32_t splits = 1;
        uint32_t k_chunk = k;
        if (tiles < kSplitTargetTgs && k >= 128) {
            splits = (uint32_t)((kSplitTargetTgs + tiles - 1) / tiles);
            if (splits > k / 64) splits = k / 64;
            if (splits > 1) {
                k_chunk = ((k + splits - 1) / splits + 15) / 16 * 16;
                splits = (k + k_chunk - 1) / k_chunk;
            }
            if (splits <= 1) {
                splits = 1;
                k_chunk = k;
            }
        }
        int kernel_epi = splits > 1 ? 0 : epi;
        id<MTLComputePipelineState> pso = cfg >= 0
            ? gemm_direct_pso(ctx, cfg, b_f16 != 0, kernel_epi)
            : gemm_guarded_pso(ctx, b_f16 != 0, kernel_epi);
        if (!pso) {
            ctx->encode_failed = 1;
            return;
        }
        if (splits > 1) {
            size_t need = (size_t)splits * m_pad * n * sizeof(float);
            if (!ctx->partial || [ctx->partial length] < need) {
                ctx->partial = [ctx->device newBufferWithLength:need
                                                        options:MTLResourceStorageModeShared];
            }
        }
        id<MTLComputeCommandEncoder> enc = encoder(ctx, cmd_ptr);
        [enc setComputePipelineState:pso];
        void *fallback = c;
        OrbGemmParams params = {m, n, k, save_aux, k_chunk, m_pad};
        [enc setBuffer:BUF(a) offset:0 atIndex:0];
        [enc setBuffer:BUF(b) offset:0 atIndex:1];
        if (splits > 1) {
            [enc setBuffer:ctx->partial offset:0 atIndex:2];
        } else {
            [enc setBuffer:BUF(c) offset:0 atIndex:2];
        }
        [enc setBuffer:BUF(bias ? bias : fallback) offset:0 atIndex:3];
        [enc setBuffer:BUF(aux ? aux : fallback) offset:0 atIndex:4];
        [enc setBuffer:BUF(senders ? senders : fallback) offset:0 atIndex:5];
        [enc setBuffer:BUF(receivers ? receivers : fallback) offset:0 atIndex:6];
        [enc setBuffer:BUF(p_send ? p_send : fallback) offset:0 atIndex:7];
        [enc setBuffer:BUF(p_recv ? p_recv : fallback) offset:0 atIndex:8];
        [enc setBytes:&params length:sizeof(params) atIndex:9];
        MTLSize grid = MTLSizeMake((n + tile_n - 1) / tile_n, m_pad / tile_m + (m_pad % tile_m != 0), splits);
        // Dispatch the two halves of large tiles independently. Short tiles
        // also only need one pair of SIMD groups when their lower half is padding.
        bool single_row = cfg >= 0 && (kDirectSM[cfg] == 32 || m <= tile_m / 2);
        if (single_row) grid.height = (m + tile_m / 2 - 1) / (tile_m / 2);
        uint32_t threads = single_row ? 64 : 128;
        [enc dispatchThreadgroups:grid threadsPerThreadgroup:MTLSizeMake(threads, 1, 1)];
        if (splits > 1) {
            id<MTLComputePipelineState> red = gemm_reduce_pso(ctx, epi);
            if (!red) {
                ctx->encode_failed = 1;
                return;
            }
            [enc setComputePipelineState:red];
            [enc setBuffer:ctx->partial offset:0 atIndex:1];
            [enc setBuffer:BUF(c) offset:0 atIndex:2];
            [enc setBytes:&splits length:sizeof(splits) atIndex:10];
            dispatch_1d(enc, m * n);
        }
    }
}

void orb_metal_edge_basis(OrbMetalContext *ctx, void *cmd_ptr, void *basis, void *dst, uint32_t edges) {
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_EDGE_BASIS);
        [enc setBuffer:BUF(basis) offset:0 atIndex:0];
        [enc setBuffer:BUF(dst) offset:0 atIndex:1];
        dispatch_1d(enc, edges * 32u);
    }
}

void orb_metal_fill_zero(OrbMetalContext *ctx, void *cmd_ptr, void *dst, uint32_t len) {
    if (len == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_FILL_ZERO);
        [enc setBuffer:BUF(dst) offset:0 atIndex:0];
        [enc setBytes:&len length:sizeof(len) atIndex:1];
        dispatch_1d(enc, len);
    }
}

void orb_metal_copy(OrbMetalContext *ctx, void *cmd_ptr, void *src, void *dst, uint32_t len) {
    if (len == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_COPY);
        [enc setBuffer:BUF(src) offset:0 atIndex:0];
        [enc setBuffer:BUF(dst) offset:0 atIndex:1];
        [enc setBytes:&len length:sizeof(len) atIndex:2];
        dispatch_1d(enc, len);
    }
}

void orb_metal_add_bias(OrbMetalContext *ctx, void *cmd_ptr, void *out, void *bias,
                        uint32_t rows, uint32_t dim) {
    if (rows == 0 || dim == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_ADD_BIAS);
        [enc setBuffer:BUF(out) offset:0 atIndex:0];
        [enc setBuffer:BUF(bias) offset:0 atIndex:1];
        [enc setBytes:&rows length:sizeof(rows) atIndex:2];
        [enc setBytes:&dim length:sizeof(dim) atIndex:3];
        dispatch_1d(enc, rows * dim);
    }
}

void orb_metal_add_inplace(OrbMetalContext *ctx, void *cmd_ptr, void *a, void *b, uint32_t len) {
    if (len == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_ADD_INPLACE);
        [enc setBuffer:BUF(a) offset:0 atIndex:0];
        [enc setBuffer:BUF(b) offset:0 atIndex:1];
        [enc setBytes:&len length:sizeof(len) atIndex:2];
        dispatch_1d(enc, len);
    }
}

void orb_metal_rms_norm_fwd(OrbMetalContext *ctx, void *cmd_ptr, void *x, void *w, void *y,
                            void *inv_rms, uint32_t rows, uint32_t dim, float eps) {
    if (rows == 0 || dim == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_RMS_NORM_FWD);
        [enc setBuffer:BUF(x) offset:0 atIndex:0];
        [enc setBuffer:BUF(w) offset:0 atIndex:1];
        [enc setBuffer:BUF(y) offset:0 atIndex:2];
        [enc setBuffer:BUF(inv_rms) offset:0 atIndex:3];
        [enc setBytes:&rows length:sizeof(rows) atIndex:4];
        [enc setBytes:&dim length:sizeof(dim) atIndex:5];
        [enc setBytes:&eps length:sizeof(eps) atIndex:6];
        [enc dispatchThreadgroups:MTLSizeMake(rows, 1, 1)
            threadsPerThreadgroup:MTLSizeMake(32, 1, 1)];
    }
}

void orb_metal_rms_norm_bwd(OrbMetalContext *ctx, void *cmd_ptr, void *x, void *w,
                            void *inv_rms, void *dy, void *dx, uint32_t rows, uint32_t dim) {
    if (rows == 0 || dim == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_RMS_NORM_BWD);
        [enc setBuffer:BUF(x) offset:0 atIndex:0];
        [enc setBuffer:BUF(w) offset:0 atIndex:1];
        [enc setBuffer:BUF(inv_rms) offset:0 atIndex:2];
        [enc setBuffer:BUF(dy) offset:0 atIndex:3];
        [enc setBuffer:BUF(dx) offset:0 atIndex:4];
        [enc setBytes:&rows length:sizeof(rows) atIndex:5];
        [enc setBytes:&dim length:sizeof(dim) atIndex:6];
        [enc dispatchThreadgroups:MTLSizeMake(rows, 1, 1)
            threadsPerThreadgroup:MTLSizeMake(32, 1, 1)];
    }
}

void orb_metal_attn_fwd(OrbMetalContext *ctx, void *cmd_ptr, void *edges, void *attn_w,
                        void *sig_recv, void *sig_send, float bias_recv, float bias_send,
                        uint32_t n_edges, uint32_t d) {
    if (n_edges == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_ATTN_FWD);
        [enc setBuffer:BUF(edges) offset:0 atIndex:0];
        [enc setBuffer:BUF(attn_w) offset:0 atIndex:1];
        [enc setBuffer:BUF(sig_recv) offset:0 atIndex:2];
        [enc setBuffer:BUF(sig_send) offset:0 atIndex:3];
        [enc setBytes:&bias_recv length:sizeof(bias_recv) atIndex:4];
        [enc setBytes:&bias_send length:sizeof(bias_send) atIndex:5];
        [enc setBytes:&n_edges length:sizeof(n_edges) atIndex:6];
        [enc setBytes:&d length:sizeof(d) atIndex:7];
        [enc dispatchThreadgroups:MTLSizeMake(n_edges, 1, 1)
            threadsPerThreadgroup:MTLSizeMake(32, 1, 1)];
    }
}

void orb_metal_seg_sum_fwd(OrbMetalContext *ctx, void *cmd_ptr, void *updated_edges,
                           void *sig_send, void *sig_recv, void *cutoffs, void *send_ptr,
                           void *send_idx, void *recv_ptr, void *recv_idx, void *nodes,
                           void *out, uint32_t n_nodes, uint32_t d) {
    if (n_nodes == 0 || d == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_SEG_SUM_FWD);
        [enc setBuffer:BUF(updated_edges) offset:0 atIndex:0];
        [enc setBuffer:BUF(sig_send) offset:0 atIndex:1];
        [enc setBuffer:BUF(sig_recv) offset:0 atIndex:2];
        [enc setBuffer:BUF(cutoffs) offset:0 atIndex:3];
        [enc setBuffer:BUF(send_ptr) offset:0 atIndex:4];
        [enc setBuffer:BUF(send_idx) offset:0 atIndex:5];
        [enc setBuffer:BUF(recv_ptr) offset:0 atIndex:6];
        [enc setBuffer:BUF(recv_idx) offset:0 atIndex:7];
        [enc setBuffer:BUF(nodes) offset:0 atIndex:8];
        [enc setBuffer:BUF(out) offset:0 atIndex:9];
        [enc setBytes:&n_nodes length:sizeof(n_nodes) atIndex:10];
        [enc setBytes:&d length:sizeof(d) atIndex:11];
        dispatch_1d(enc, n_nodes * d);
    }
}

void orb_metal_node_no_edges(OrbMetalContext *ctx, void *cmd_ptr, void *nodes, void *out,
                              uint32_t n_nodes, uint32_t d) {
    if (n_nodes == 0 || d == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_NODE_NO_EDGES);
        [enc setBuffer:BUF(nodes) offset:0 atIndex:0];
        [enc setBuffer:BUF(out) offset:0 atIndex:1];
        [enc setBytes:&n_nodes length:sizeof(n_nodes) atIndex:2];
        [enc setBytes:&d length:sizeof(d) atIndex:3];
        dispatch_1d(enc, n_nodes * d);
    }
}

void orb_metal_node_split3(OrbMetalContext *ctx, void *cmd_ptr, void *d_in, void *d_nodes,
                           void *d_recv_agg, void *d_sent_agg, uint32_t n_nodes, uint32_t d) {
    if (n_nodes == 0 || d == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_NODE_SPLIT3);
        [enc setBuffer:BUF(d_in) offset:0 atIndex:0];
        [enc setBuffer:BUF(d_nodes) offset:0 atIndex:1];
        [enc setBuffer:BUF(d_recv_agg) offset:0 atIndex:2];
        [enc setBuffer:BUF(d_sent_agg) offset:0 atIndex:3];
        [enc setBytes:&n_nodes length:sizeof(n_nodes) atIndex:4];
        [enc setBytes:&d length:sizeof(d) atIndex:5];
        dispatch_1d(enc, n_nodes * d);
    }
}

void orb_metal_seg_sum_bwd_attn(OrbMetalContext *ctx, void *cmd_ptr, void *d_edges,
                                void *updated_edges, void *d_recv_agg, void *d_sent_agg,
                                void *senders, void *receivers, void *sig_recv, void *sig_send,
                                void *cutoffs, void *d_updated_edges, void *d_cutoffs,
                                void *attn_w, uint32_t n_edges, uint32_t d) {
    if (n_edges == 0 || d == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_SEG_SUM_BWD_ATTN);
        [enc setBuffer:BUF(d_edges) offset:0 atIndex:0];
        [enc setBuffer:BUF(updated_edges) offset:0 atIndex:1];
        [enc setBuffer:BUF(d_recv_agg) offset:0 atIndex:2];
        [enc setBuffer:BUF(d_sent_agg) offset:0 atIndex:3];
        [enc setBuffer:BUF(senders) offset:0 atIndex:4];
        [enc setBuffer:BUF(receivers) offset:0 atIndex:5];
        [enc setBuffer:BUF(sig_recv) offset:0 atIndex:6];
        [enc setBuffer:BUF(sig_send) offset:0 atIndex:7];
        [enc setBuffer:BUF(cutoffs) offset:0 atIndex:8];
        [enc setBuffer:BUF(d_updated_edges) offset:0 atIndex:9];
        [enc setBuffer:BUF(d_cutoffs) offset:0 atIndex:10];
        [enc setBuffer:BUF(attn_w) offset:0 atIndex:11];
        [enc setBytes:&n_edges length:sizeof(n_edges) atIndex:12];
        [enc setBytes:&d length:sizeof(d) atIndex:13];
        [enc dispatchThreadgroups:MTLSizeMake(n_edges, 1, 1)
            threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
    }
}

void orb_metal_seg_sum_dh0(OrbMetalContext *ctx, void *cmd_ptr, void *d_h0, void *send_ptr,
                           void *send_idx, void *recv_ptr, void *recv_idx, void *d_hs,
                           void *d_hr, uint32_t n_nodes, uint32_t h) {
    if (n_nodes == 0 || h == 0) return;
    @autoreleasepool {
        id<MTLComputeCommandEncoder> enc = begin_kernel(ctx, cmd_ptr, PSO_SEG_SUM_DH0);
        [enc setBuffer:BUF(d_h0) offset:0 atIndex:0];
        [enc setBuffer:BUF(send_ptr) offset:0 atIndex:1];
        [enc setBuffer:BUF(send_idx) offset:0 atIndex:2];
        [enc setBuffer:BUF(recv_ptr) offset:0 atIndex:3];
        [enc setBuffer:BUF(recv_idx) offset:0 atIndex:4];
        [enc setBuffer:BUF(d_hs) offset:0 atIndex:5];
        [enc setBuffer:BUF(d_hr) offset:0 atIndex:6];
        [enc setBytes:&h length:sizeof(h) atIndex:7];
        dispatch_1d(enc, n_nodes * (h % 4 == 0 ? h / 4 : h));
    }
}
