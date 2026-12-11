//! Runtime CPU feature dispatch. The crate compiles for baseline x86-64; hot loops get
//! AVX2/FMA (and F16C / AVX-512) versions selected once per process at run time.

/// Detected x86-64 instruction-set tiers, cached after the first query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CpuFeatures {
    /// AVX2 + FMA (Haswell / Zen 1 and newer).
    pub avx2_fma: bool,
    /// AVX2 + FMA + F16C half-precision conversion.
    pub f16c: bool,
    /// AVX-512 F + BW + VL with F16C (Skylake-X / Ice Lake / Zen 4 and newer).
    pub avx512: bool,
}

impl CpuFeatures {
    pub fn get() -> Self {
        #[cfg(target_arch = "x86_64")]
        {
            static FEATURES: std::sync::OnceLock<CpuFeatures> = std::sync::OnceLock::new();
            *FEATURES.get_or_init(|| {
                if std::env::var_os("RESHIKI_MLIP_NO_SIMD").is_some() {
                    return Self::default();
                }
                let avx2_fma = std::arch::is_x86_feature_detected!("avx2")
                    && std::arch::is_x86_feature_detected!("fma");
                let f16c = avx2_fma && std::arch::is_x86_feature_detected!("f16c");
                let avx512 = f16c
                    && std::arch::is_x86_feature_detected!("avx512f")
                    && std::arch::is_x86_feature_detected!("avx512bw")
                    && std::arch::is_x86_feature_detected!("avx512vl");
                Self {
                    avx2_fma,
                    f16c,
                    avx512,
                }
            })
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            Self::default()
        }
    }

    /// Short label for diagnostics and backend descriptions.
    pub fn label(self) -> &'static str {
        if self.avx512 {
            "AVX-512"
        } else if self.avx2_fma {
            "AVX2"
        } else {
            "baseline"
        }
    }
}

#[inline]
pub fn avx2_fma() -> bool {
    CpuFeatures::get().avx2_fma
}

/// Define a function whose body is compiled twice: for the baseline target and with
/// AVX2 + FMA enabled, picking the faster copy at run time. The body must be safe code;
/// LLVM auto-vectorizes it for whichever instruction set the copy targets.
#[cfg_attr(not(feature = "engine"), allow(unused_macros))]
macro_rules! multiversion {
    ($(#[$meta:meta])* $vis:vis fn $name:ident($($arg:ident : $ty:ty),* $(,)?) $(-> $ret:ty)? $body:block) => {
        $(#[$meta])*
        #[allow(clippy::too_many_arguments)]
        $vis fn $name($($arg: $ty),*) $(-> $ret)? {
            #[inline(always)]
            #[allow(clippy::too_many_arguments)]
            fn portable($($arg: $ty),*) $(-> $ret)? $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2,fma")]
                #[allow(clippy::too_many_arguments)]
                fn avx2($($arg: $ty),*) $(-> $ret)? {
                    portable($($arg),*)
                }
                if $crate::simd::avx2_fma() {
                    // SAFETY: the running CPU supports AVX2 and FMA (checked above).
                    return unsafe { avx2($($arg),*) };
                }
            }
            portable($($arg),*)
        }
    };
}
#[cfg_attr(not(feature = "engine"), allow(unused_imports))]
pub(crate) use multiversion;

/// Sum of `a[i] * b[i]` with 16 independent partial sums so it vectorizes.
#[inline(always)]
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    let mut acc = [0.0_f32; 16];
    let (ac, ar) = a.as_chunks::<16>();
    let (bc, br) = b.as_chunks::<16>();
    for (x, y) in ac.iter().zip(bc) {
        for l in 0..16 {
            acc[l] += x[l] * y[l];
        }
    }
    let mut tail = 0.0_f32;
    for (x, y) in ar.iter().zip(br) {
        tail += x * y;
    }
    reduce16(acc) + tail
}

#[inline(always)]
pub fn reduce16(acc: [f32; 16]) -> f32 {
    let mut h8 = [0.0_f32; 8];
    for l in 0..8 {
        h8[l] = acc[l] + acc[l + 8];
    }
    let mut h4 = [0.0_f32; 4];
    for l in 0..4 {
        h4[l] = h8[l] + h8[l + 4];
    }
    (h4[0] + h4[2]) + (h4[1] + h4[3])
}

/// IEEE binary16 -> binary32 (exact, including subnormals, infinities and NaN).
#[inline]
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits >> 15) as u32) << 31;
    let exp = ((bits >> 10) & 0x1f) as u32;
    let frac = (bits & 0x03ff) as u32;
    let out_bits = if exp == 0 {
        if frac == 0 {
            sign
        } else {
            // Subnormal binary16 -> normal binary32
            let mut f = frac;
            let mut e = 127 - 14;
            while (f & 0x0400) == 0 {
                f <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((f & 0x03ff) << 13)
        }
    } else if exp == 0x1f {
        sign | (0xff << 23) | (frac << 13)
    } else {
        sign | ((exp + (127 - 15)) << 23) | (frac << 13)
    };
    f32::from_bits(out_bits)
}

/// binary32 -> binary16 bits when the value is exactly representable (finite or not).
pub fn f32_to_f16_exact(v: f32) -> Option<u16> {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x007f_ffff;
    let half = if exp == 0xff {
        if frac != 0 {
            return None; // keep NaN payloads out of packed weights
        }
        sign | 0x7c00
    } else if exp == 0 && frac == 0 {
        sign
    } else {
        let e = exp - 127 + 15;
        if e >= 0x1f {
            return None;
        }
        if e >= 1 {
            if frac & 0x1fff != 0 {
                return None;
            }
            sign | ((e as u16) << 10) | (frac >> 13) as u16
        } else {
            // binary16 subnormal: value = m * 2^-24 with m < 1024.
            let shift = 14 - e; // >= 14
            let m = frac | 0x0080_0000;
            if shift > 24 || m & ((1u32 << shift) - 1) != 0 {
                return None;
            }
            sign | (m >> shift) as u16
        }
    };
    (f16_to_f32(half).to_bits() == bits).then_some(half)
}

/// Widen little-endian binary16 bytes to `f32`, using F16C when available.
pub fn f16_bytes_to_f32(bytes: &[u8]) -> Vec<f32> {
    let n = bytes.len() / 2;
    let mut out = vec![0.0_f32; n];
    #[cfg(target_arch = "x86_64")]
    if CpuFeatures::get().f16c && cfg!(target_endian = "little") {
        // SAFETY: F16C/AVX support was detected; `out` holds `n` values and `bytes`
        // provides `2 * n` readable bytes.
        unsafe { f16_bytes_to_f32_f16c(bytes, &mut out) };
        return out;
    }
    for (dst, c) in out.iter_mut().zip(bytes.as_chunks::<2>().0) {
        *dst = f16_to_f32(u16::from_le_bytes(*c));
    }
    out
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx,f16c")]
unsafe fn f16_bytes_to_f32_f16c(bytes: &[u8], out: &mut [f32]) {
    use std::arch::x86_64::{__m128i, _mm_loadu_si128, _mm256_cvtph_ps, _mm256_storeu_ps};
    let n = out.len();
    let mut i = 0;
    while i + 8 <= n {
        // SAFETY: indices are in bounds (`i + 8 <= n`, `bytes.len() >= 2 * n`).
        unsafe {
            let h = _mm_loadu_si128(bytes.as_ptr().add(2 * i).cast::<__m128i>());
            _mm256_storeu_ps(out.as_mut_ptr().add(i), _mm256_cvtph_ps(h));
        }
        i += 8;
    }
    for j in i..n {
        out[j] = f16_to_f32(u16::from_le_bytes([bytes[2 * j], bytes[2 * j + 1]]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f16_roundtrip_is_exact_for_every_finite_half() {
        for bits in 0..=u16::MAX {
            let v = f16_to_f32(bits);
            if v.is_nan() {
                assert_eq!(f32_to_f16_exact(v), None);
                continue;
            }
            let back = f32_to_f16_exact(v).expect("representable");
            assert_eq!(f16_to_f32(back).to_bits(), v.to_bits(), "bits={bits:#06x}");
        }
        assert_eq!(f32_to_f16_exact(0.1), None);
        assert_eq!(f32_to_f16_exact(1.0e6), None);
        assert_eq!(f32_to_f16_exact(1.0e-9), None);
    }

    #[test]
    fn simd_widening_matches_scalar_conversion() {
        let bytes: Vec<u8> = (0..=u16::MAX)
            .flat_map(|b| b.to_le_bytes())
            .chain([1u8])
            .collect();
        let wide = f16_bytes_to_f32(&bytes);
        assert_eq!(wide.len(), 65_536);
        for (bits, v) in (0..=u16::MAX).zip(&wide) {
            let expected = f16_to_f32(bits);
            assert!(
                v.to_bits() == expected.to_bits() || (v.is_nan() && expected.is_nan()),
                "bits={bits:#06x}"
            );
        }
    }

    #[test]
    fn lane_dot_matches_serial_sum() {
        let a: Vec<f32> = (0..1037).map(|i| (i as f32 * 0.37).sin()).collect();
        let b: Vec<f32> = (0..1037).map(|i| (i as f32 * 0.11).cos()).collect();
        let serial: f64 = a
            .iter()
            .zip(&b)
            .map(|(x, y)| f64::from(*x) * f64::from(*y))
            .sum();
        assert!((f64::from(dot(&a, &b)) - serial).abs() < 1e-3);
    }
}
