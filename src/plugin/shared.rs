/// Convert BGRA64 buffer to f32 (normalized 0.0 to 1.0)
#[inline]
pub fn bgra64_to_f32(src: &[u16], dst: &mut [f32]) {
    let len = src.len().min(dst.len());
    const SCALE: f32 = 1.0 / 65535.0;
    
    // Process 4 elements at a time for better ILP
    let mut i = 0;
    while i + 3 < len {
        dst[i] = src[i] as f32 * SCALE;
        dst[i + 1] = src[i + 1] as f32 * SCALE;
        dst[i + 2] = src[i + 2] as f32 * SCALE;
        dst[i + 3] = src[i + 3] as f32 * SCALE;
        i += 4;
    }
    while i < len {
        dst[i] = src[i] as f32 * SCALE;
        i += 1;
    }
}

/// Convert f32 buffer (normalized 0.0 to 1.0) to BGRA64 (0 to 65535)
#[inline]
pub fn f32_to_bgra64(src: &[f32], dst: &mut [u16]) {
    let len = src.len().min(dst.len());
    
    let mut i = 0;
    while i + 3 < len {
        dst[i] = (src[i] * 65535.0).clamp(0.0, 65535.0) as u16;
        dst[i + 1] = (src[i + 1] * 65535.0).clamp(0.0, 65535.0) as u16;
        dst[i + 2] = (src[i + 2] * 65535.0).clamp(0.0, 65535.0) as u16;
        dst[i + 3] = (src[i + 3] * 65535.0).clamp(0.0, 65535.0) as u16;
        i += 4;
    }
    while i < len {
        dst[i] = (src[i] * 65535.0).clamp(0.0, 65535.0) as u16;
        i += 1;
    }
}

/// Convert a BGRA64 buffer to Adobe's 16-bit-per-component BGRA buffer.
///
/// Premiere's `BGRA_4444_16u` range is `0..=32768` (32768 = 1.0 white), NOT
/// `0..=65535`, so values are rescaled (with rounding) from the FFmpeg
/// `BGRA64LE` range instead of copied verbatim.
#[inline]
pub fn bgra64_to_u16(src: &[u16], dst: &mut [u16]) {
    let len = src.len().min(dst.len());
    for i in 0..len {
        dst[i] = ((src[i] as u32 * 32768 + 32767) / 65535) as u16;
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
    fn bgra64_to_u16_respects_shorter_dst() {
        let src = [65535u16, 65535, 65535];
        let mut dst = [7u16; 2];
        bgra64_to_u16(&src, &mut dst);
        assert_eq!(dst, [32768, 32768]);
    }
}
