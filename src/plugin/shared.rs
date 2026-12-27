/// Convert BGRA64 buffer to f32 (normalized 0.0 to 1.0)
#[inline]
pub fn bgra64_to_f32(src: &[u16], dst: &mut [f32]) {
    let len = src.len().min(dst.len());
    const SCALE: f32 = 1.0 / 65535.0;

    for (d, &s) in dst[..len].iter_mut().zip(&src[..len]) {
        *d = s as f32 * SCALE;
    }
}

/// Convert f32 buffer (normalized 0.0 to 1.0) to BGRA64 (0 to 65535)
#[inline]
pub fn f32_to_bgra64(src: &[f32], dst: &mut [u16]) {
    let len = src.len().min(dst.len());

    for (d, &s) in dst[..len].iter_mut().zip(&src[..len]) {
        *d = (s * 65535.0).clamp(0.0, 65535.0) as u16;
    }
}

/// Convert a BGRA64 buffer to Adobe's 16-bit-per-component BGRA buffer.
///
/// Premiere's `BGRA_4444_16u` range is `0..=32768` (32768 = 1.0 white), NOT
/// `0..=65535`, so values are rescaled (with rounding) from the FFmpeg
/// `BGRA64LE` range instead of copied verbatim.
///
/// For all `s in 0..=65535`, `((s as u32 + 1) >> 1)` is algebraically
/// identical to `((s as u32 * 32768 + 32767) / 65535)` without integer division,
/// allowing LLVM to auto-vectorize cleanly.
#[inline]
pub fn bgra64_to_u16(src: &[u16], dst: &mut [u16]) {
    let len = src.len().min(dst.len());
    for (d, &s) in dst[..len].iter_mut().zip(&src[..len]) {
        *d = ((s as u32 + 1) >> 1) as u16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra64_to_u16_scales_to_adobe_32768_white() {
        let src = [0u16, 32768, 65535, 1000, 40000];
        let mut dst = [0u16; 5];
        bgra64_to_u16(&src, &mut dst);
        assert_eq!(dst, [0, 16384, 32768, 500, 20000]);
    }

    #[test]
    fn bgra64_to_u16_matches_exact_division_for_all_u16() {
        let src: Vec<u16> = (0u16..=u16::MAX).collect();
        let mut dst = vec![0u16; src.len()];
        bgra64_to_u16(&src, &mut dst);
        for (i, &actual) in dst.iter().enumerate() {
            let x = i as u32;
            let expected = ((x * 32768 + 32767) / 65535) as u16;
            assert_eq!(actual, expected, "mismatch at u16 value {x}");
        }
    }

    #[test]
    fn bgra64_f32_roundtrip() {
        let src = [0u16, 1, 16384, 32768, 50000, 65535];
        let mut f = [0.0f32; 6];
        let mut out = [0u16; 6];
        bgra64_to_f32(&src, &mut f);
        f32_to_bgra64(&f, &mut out);
        for (&a, &b) in src.iter().zip(&out) {
            assert!((a as i32 - b as i32).abs() <= 1, "roundtrip {a} -> {b}");
        }
    }

    #[test]
    fn bgra64_to_u16_respects_shorter_dst() {
        let src = [65535u16, 65535, 65535];
        let mut dst = [7u16; 2];
        bgra64_to_u16(&src, &mut dst);
        assert_eq!(dst, [32768, 32768]);
    }
}
