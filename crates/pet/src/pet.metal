// PET-OAM-L v0.1.1, conservative FP32. The Rust schedule binds the same
// checkpoint and packed graph once for all kernels in a command buffer.
#include <metal_stdlib>
#include <metal_simdgroup_matrix>
using namespace metal;

struct Params {
    uint rows, cols, width, nodes;
    uint a, b, c, d;
};

#define ARGS                                                                                           \
    device const float *w [[buffer(0)]], device const float *x [[buffer(1)]],                          \
        device const float *y [[buffer(2)]], device const float *z [[buffer(3)]],                      \
        device const float *t [[buffer(4)]], device float *out [[buffer(5)]],                          \
        constant Params &p [[buffer(6)]], device const uint *species [[buffer(7)]],                    \
        device const float4 *edges [[buffer(8)]], device const uint *neighbors [[buffer(9)]],          \
        device const uint2 *pairs [[buffer(10)]], device const uint4 *tokens [[buffer(11)]],           \
        device const float *cutoff [[buffer(12)]], device const uint *directions [[buffer(13)]]

#define ELEMENT(NAME) kernel void NAME(ARGS, uint i [[thread_position_in_grid]])
#define GROUP(NAME)                                                                                    \
    kernel void NAME(ARGS, uint id [[threadgroup_position_in_grid]],                                   \
                     uint lane [[thread_index_in_simdgroup]])

inline float sigmoid(float a) { return 1.0f / (1.0f + exp(-a)); }

ELEMENT(embed) {
    uint row = i / p.cols;
    uint node = p.b ? neighbors[row] : row;
    out[i] = w[p.a + species[node] * p.cols + i % p.cols];
}

ELEMENT(edge_features) {
    uint row = i / 512, col = i % 512;
    uint bias = p.b + species[neighbors[row]] * 512;
    out[i] = dot(edges[row], ((device const float4 *)(w + p.a))[col]) + w[bias + col];
}

GROUP(vector_grad) {
    float4 acc = 0;
    for (uint j = lane; j < 512; j += 32) {
        acc += ((device const float4 *)(w + p.a))[j] * x[id * p.width + j];
    }
    acc = simd_sum(acc);
    if (lane == 0)
        ((device float4 *)out)[id] = acc;
}

ELEMENT(add) { out[i] = x[i] + y[i]; }
ELEMENT(stack_rows) { out[i] = i < p.a ? x[i] : y[i - p.a]; }
ELEMENT(slice_rows) { out[i] = x[i + p.a]; }
ELEMENT(silu) { out[i] = x[i] * sigmoid(x[i]); }
ELEMENT(silu_grad) {
    float a = x[i], s = sigmoid(a);
    out[i] = y[i] * s * (1 + a * (1 - s));
}
ELEMENT(gate) {
    uint j = (i / p.cols) * p.width + i % p.cols;
    out[i] = x[j] * sigmoid(x[j + p.cols]);
}
ELEMENT(gate_grad) {
    uint half_width = p.cols / 2;
    uint j = (i / half_width) * p.cols + i % half_width;
    float s = sigmoid(x[j + half_width]);
    float a = y[i] * s;
    out[j] = a;
    out[j + half_width] = a * x[j] * (1 - s);
}

// The two directions have the same LayerNorm statistics. Each group
// writes the normalized sum and difference, or both input gradients.
GROUP(pair_edges) {
    uint a = pairs[id].x * 512, b = pairs[id].y * 512;
    uint s = id * 512, d = (id + p.rows / 2) * 512;
    float mu = 0, var = 0, avg = 0, proj = 0;
    for (uint j = lane; j < 512; j += 32) mu += x[a + j] + x[b + j];
    mu = simd_sum(mu) / 1024.0f;
    for (uint j = lane; j < 512; j += 32) {
        float l = x[a + j] - mu, r = x[b + j] - mu;
        var += l * l + r * r;
        if (p.d) {
            avg += y[s + j];
            proj += (l + r) * y[s + j] + (x[a + j] - x[b + j]) * y[d + j];
        }
    }
    float inv = rsqrt(simd_sum(var) / 1024.0f + 1e-5f);
    if (p.d) {
        avg = simd_sum(avg) / 512.0f;
        proj = simd_sum(proj) / 1024.0f * inv * inv;
    }
    for (uint j = lane; j < 512; j += 32) {
        float l = x[a + j] - mu, r = x[b + j] - mu;
        if (p.d) {
            out[a + j] = (y[s + j] + y[d + j] - avg - l * proj) * inv;
            out[b + j] = (y[s + j] - y[d + j] - avg - r * proj) * inv;
        } else {
            out[s + j] = (l + r) * inv;
            out[d + j] = (x[a + j] - x[b + j]) * inv;
        }
    }
}
ELEMENT(combine) {
    uint side = directions[i / 1024];
    uint j = (side / 2) * 1024 + i % 1024;
    out[i] = x[j] + ((side & 1) ? -y[j] : y[j]);
}
ELEMENT(combine_grad) {
    uint2 ij = pairs[i / 1024];
    uint j = i % 1024;
    float r = x[ij.y * 1024 + j];
    out[i] = x[ij.x * 1024 + j] + (p.d ? -r : r);
}
GROUP(readout) {
    float value = 0;
    for (uint j = lane; j < 512; j += 32) value += x[id * 512 + j] * w[p.a + j];
    value = simd_sum(value);
    if (lane == 0)
        out[id] = value + w[p.b];
}

ELEMENT(seed) { out[i] = w[p.a + i % 512] * (p.b ? cutoff[p.nodes + i / 512] : 1.0f); }

// RMSNorm inside attention and feed-forward blocks.
GROUP(rms_norm) {
    uint base = id * p.cols;
    float variance = 0, projection = 0;
    for (uint j = lane; j < p.cols; j += 32) {
        float a = x[base + j];
        variance += a * a;
        if (p.d)
            projection += a * (y[base + j] * w[p.a + j]);
    }
    float r = rsqrt(simd_sum(variance) / float(p.cols) + FLT_EPSILON);
    if (p.d)
        projection = simd_sum(projection) / float(p.cols) * r * r;
    for (uint j = lane; j < p.cols; j += 32) {
        float gain = w[p.a + j];
        out[base + j] =
            p.d ? (y[base + j] * gain - x[base + j] * projection) * r : x[base + j] * r * gain;
    }
}

// Each SIMD group owns one query and one 64-component head. The number of
// neighbors is unrestricted by the SIMD width. Token 0 is the center.
inline uint token(uint4 row, uint k) { return k == 0 ? row.x : row.y + k - 1; }
inline uint local_index(uint4 row, uint i) { return i == row.x ? 0 : i - row.y + 1; }

// Evaluate four keys together while retaining the per-head reduction order.
// The final group reuses the last valid key for its unobserved padding.
inline float4 head_dots(device const float2 *x, uint4 row, uint col, uint j, float2 q) {
    float4 a;
#pragma clang loop unroll(full)
    for (uint k = 0; k < 4; ++k) {
        uint t = token(row, min(j + k, row.z - 1));
        a[k] = dot(q, x[t * 768 + col]);
    }
    return simd_sum(a);
}

GROUP(scores) {
    uint i = id / 8, h = id % 8;
    uint4 row = tokens[i];
    uint n = row.z;
    uint base = row.w + (h * n + local_index(row, i)) * n;
    uint c = h * 32 + lane;
    float2 q = ((device const float2 *)x)[i * 768 + c];
    float largest = -INFINITY, value = -INFINITY;
    // A single SIMD group can normalize up to 32 scores from registers.
    // For longer neighborhoods each lane spills its earlier blocks.
    for (uint block = 0; block < n; block += 32) {
        uint key = block + lane;
        value = key < n ? log(cutoff[token(row, key)]) : -INFINITY;
        for (uint j = block; j < min(block + 32, n); j += 4) {
            float4 dots = head_dots((device const float2 *)x, row, c + 256, j, q);
            if (key / 4 == j / 4)
                value += 0.125f * dots[lane % 4];
        }
        largest = max(largest, value);
        if (n > 32 && key < n)
            out[base + key] = value;
    }
    largest = simd_max(largest);
    if (n <= 32) {
        float a = exp(value - largest);
        float inv = 1.0f / simd_sum(a);
        if (lane < n)
            out[base + lane] = a * inv;
        return;
    }
    float denom = 0;
    for (uint j = lane; j < n; j += 32) {
        float a = exp(out[base + j] - largest);
        out[base + j] = a;
        denom += a;
    }
    float inv = 1.0f / simd_sum(denom);
    for (uint j = lane; j < n; j += 32) out[base + j] *= inv;
}

GROUP(context) {
    uint i = id / 8, h = id % 8;
    uint4 row = tokens[i];
    uint n = row.z;
    uint base = row.w + (h * n + local_index(row, i)) * n;
    uint c = h * 32 + lane;
    float2 result = 0;
    for (uint j = 0; j < n; ++j) {
        float2 value = ((device const float2 *)x)[token(row, j) * 768 + 512 + c];
        result += y[base + j] * value;
    }
    ((device float2 *)out)[i * 256 + c] = result;
}

GROUP(score_grad) {
    uint i = id / 8, h = id % 8;
    uint4 row = tokens[i];
    uint n = row.z;
    uint base = row.w + (h * n + local_index(row, i)) * n;
    uint c = h * 32 + lane;
    float2 g = ((device const float2 *)z)[i * 256 + c];
    float mean = 0, value = 0;
    for (uint j = 0; j < n; j += 4) {
        float4 dots = head_dots((device const float2 *)x, row, c + 512, j, g);
#pragma clang loop unroll(full)
        for (uint k = 0; k < 4; k++) {
            if (j + k < n)
                mean += dots[k] * y[base + j + k];
        }
        if (lane / 4 == (j & 31) / 4 && j + lane % 4 < n) {
            value = dots[lane % 4];
            if (n > 32)
                out[base + j + lane % 4] = value;
        }
    }
    if (n <= 32) {
        if (lane < n)
            out[base + lane] = (value - mean) * y[base + lane];
    } else {
        for (uint j = lane; j < n; j += 32) out[base + j] = (out[base + j] - mean) * y[base + j];
    }
}

// Compute all three adjoints by gathering rows and columns. No atomics.
GROUP(qkv_grad) {
    uint i = id / 8, h = id % 8;
    uint4 row = tokens[i];
    uint n = row.z, r = local_index(row, i);
    uint base = row.w + h * n * n;
    uint c = h * 32 + lane;
    float2 dq = 0, dk = 0, dv = 0;
    for (uint j = 0; j < n; ++j) {
        uint tj = token(row, j);
        float2 q = ((device const float2 *)x)[tj * 768 + c];
        float2 k = ((device const float2 *)x)[tj * 768 + 256 + c];
        float2 g = ((device const float2 *)z)[tj * 256 + c];
        dq += t[base + r * n + j] * k;
        dk += t[base + j * n + r] * q;
        dv += y[base + j * n + r] * g;
    }
    device float2 *dest = (device float2 *)out + (i * 768 + c);
    dest[0] = dq * 0.125f;
    dest[256] = dk * 0.125f;
    dest[512] = dv;
}

GROUP(log_cutoff_grad) {
    uint i = p.nodes + id;
    uint4 row = tokens[i];
    uint n = row.z;
    uint base = row.w + local_index(row, i);
    float sum = 0;
    if (edges[id].w > 4.3f) {
        for (uint j = lane; j < n * 8; j += 32) sum += x[base + j * n];
    }
    sum = simd_sum(sum);
    if (lane == 0)
        out[id] = sum;
}

// All dense widths in this checkpoint are multiples of 512. Each group
// accumulates a 32-column tile. Load the checkpoint as [out, in] on the
// forward pass and reuse the same bytes for the input adjoint.
// A gated tile computes 16 value columns and their 16 gate columns.
// Keep the original checkpoint layout for the reverse multiplication.
enum class Epilogue { Plain, Gate, GateGrad, SiluGrad };

template <uint M, bool TRANSPOSE, Epilogue OP>
inline void multiply(device const float *w, device const float *x, device const float *grad_input,
                     device float *out, constant Params &p, uint2 tile, uint lane) {
    constexpr uint R = M / 8, C = 4;
    constexpr bool FUSED = OP == Epilogue::Gate;
    uint K = p.width, N = OP == Epilogue::GateGrad ? p.cols / 2 : p.cols;
    uint r0 = tile.y * M, c0 = tile.x * (FUSED ? 16 : 32);
    simdgroup_float8x8 acc[R][C];
#pragma clang loop unroll(full)
    for (uint i = 0; i < R; ++i) {
#pragma clang loop unroll(full)
        for (uint j = 0; j < C; ++j) acc[i][j] = make_filled_simdgroup_matrix<float, 8, 8>(0.0f);
    }
    // Fetch two 8-wide panels before multiplying to overlap the reads.
    // Rust pads the input allocation to full row tiles. The epilogue
    // writes only the real rows, so padding cannot enter the network.
    device const float *xp = x + r0 * K;
    device const float *wp = w + p.a + (TRANSPOSE ? c0 * K : c0);
    for (uint k = 0; k < K; k += 16) {
        simdgroup_float8x8 a[2][R], b[2][C];
#pragma clang loop unroll(full)
        for (uint u = 0; u < 2; ++u) {
#pragma clang loop unroll(full)
            for (uint i = 0; i < R; ++i) {
                simdgroup_load(a[u][i], xp + i * 8 * K + k + u * 8, K);
            }
#pragma clang loop unroll(full)
            for (uint j = 0; j < C; ++j) {
                if (TRANSPOSE) {
                    uint panel = FUSED && j >= 2 ? (j - 2) * 8 + N / 2 : j * 8;
                    simdgroup_load(b[u][j], wp + panel * K + k + u * 8, K, ulong2(0), true);
                } else {
                    simdgroup_load(b[u][j], wp + (k + u * 8) * N + j * 8, N);
                }
            }
        }
#pragma clang loop unroll(full)
        for (uint u = 0; u < 2; ++u) {
#pragma clang loop unroll(full)
            for (uint i = 0; i < R; ++i) {
#pragma clang loop unroll(full)
                for (uint j = 0; j < C; ++j) {
                    simdgroup_multiply_accumulate(acc[i][j], a[u][i], b[u][j], acc[i][j]);
                }
            }
        }
    }
    // The same Apple 8x8 lane layout used by ReShiki's Orb epilogue.
    uint row = ((lane >> 2) & 4) + ((lane >> 1) & 3);
    uint col = ((lane >> 1) & 4) + (lane & 1) * 2;
#pragma clang loop unroll(full)
    for (uint i = 0; i < R; ++i) {
        uint r = r0 + i * 8 + row;
        if (r >= p.rows)
            continue;
#pragma clang loop unroll(full)
        for (uint j = 0; j < (FUSED ? 2 : C); ++j) {
            uint c = c0 + j * 8 + col;
            thread auto &value = acc[i][j].thread_elements();
            if (FUSED) {
                thread auto &gate = acc[i][j + 2].thread_elements();
                float2 v = float2(value[0] + w[p.b + c], value[1] + w[p.b + c + 1]);
                float2 g = float2(gate[0] + w[p.b + c + N / 2], gate[1] + w[p.b + c + N / 2 + 1]);
                float2 s = 1.f / (1.f + exp(-g));
                uint index = r * (N / 2) + c;
                ((device float2 *)out)[index / 2] = v * s;
                ((device float2 *)out)[(index + p.rows * (N / 2)) / 2] = s;
            } else if (OP == Epilogue::GateGrad) {
                // h = v * sigmoid(g), stored before the sigmoid plane.
                // Return dv and dg in the original row-major layout.
                uint j = r * N + c;
                uint dst = r * p.cols + c;
                float2 h = ((device const float2 *)grad_input)[j / 2];
                float2 sig = ((device const float2 *)grad_input)[(p.rows * N + j) / 2];
                float2 dh = float2(value[0], value[1]);
                ((device float2 *)out)[dst / 2] = dh * sig;
                ((device float2 *)out)[(dst + N) / 2] = dh * h * (1.0f - sig);
            } else if (OP == Epilogue::SiluGrad) {
                float2 a = ((device const float2 *)grad_input)[(r * N + c) / 2];
                float2 sig = 1.f / (1.f + exp(-a));
                float2 dh = float2(value[0], value[1]);
                ((device float2 *)out)[(r * N + c) / 2] = dh * sig * (1.f + a * (1.f - sig));
            } else {
                out[r * N + c] = value[0] + (TRANSPOSE ? w[p.b + c] : 0);
                out[r * N + c + 1] = value[1] + (TRANSPOSE ? w[p.b + c + 1] : 0);
            }
        }
    }
}

#define DENSE(NAME, M, TRANSPOSE, OP)                                                                  \
    kernel void NAME(ARGS, uint2 tile [[threadgroup_position_in_grid]],                                \
                     uint lane [[thread_index_in_simdgroup]]) {                                        \
        multiply<M, TRANSPOSE, Epilogue::OP>(w, x, y, out, p, tile, lane);                             \
    }
DENSE(linear8, 8, true, Plain)
DENSE(linear16, 16, true, Plain)
DENSE(linear32, 32, true, Plain)
DENSE(adjoint8, 8, false, Plain)
DENSE(adjoint16, 16, false, Plain)
DENSE(adjoint32, 32, false, Plain)

DENSE(gated8, 8, true, Gate)
DENSE(gated16, 16, true, Gate)
DENSE(gated32, 32, true, Gate)

DENSE(gate_adj8, 8, false, GateGrad)
DENSE(gate_adj16, 16, false, GateGrad)
DENSE(gate_adj32, 32, false, GateGrad)
DENSE(silu_adj8, 8, false, SiluGrad)
DENSE(silu_adj16, 16, false, SiluGrad)
DENSE(silu_adj32, 32, false, SiluGrad)
// Forward, projection adjoint, and derivative of the RMS denominator.
GROUP(first_center) {
    float sum = 0;
    for (uint j = lane; j < 2048; j += 32) {
        float f = x[2048 * id + j];
        sum += f * f;
    }
    float r = rsqrt(simd_sum(sum) / 2048.0f + FLT_EPSILON);
    uint first = 8192 * id;
    if (p.d == 0) {
        uint base = p.a + species[id] * 8192;
        for (uint j = lane; j < 8192; j += 32)
            out[first + j] = (y[first + j] + w[base + j]) * r + w[p.b + j];
    } else if (p.d == 1) {
        for (uint j = lane; j < 8192; j += 32) out[first + j] = y[first + j] * r;
    } else {
        float acc = 0;
        for (uint j = lane; j < 8192; j += 32) acc += (y[first + j] - w[p.b + j]) * z[first + j];
        float scale = -simd_sum(acc) * r * r / 2048.0f;
        for (uint j = lane; j < 2048; j += 32) out[id * 2048 + j] = x[id * 2048 + j] * scale;
    }
}
