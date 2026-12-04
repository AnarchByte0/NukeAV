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

/// Convert BGRA64 buffer to u16 buffer (shifted by 1 bit for 15-bit Adobe format)
#[inline]
pub fn bgra64_to_u16_shift(src: &[u16], dst: &mut [u16]) {
    let len = src.len().min(dst.len());
    
    let mut i = 0;
    while i + 3 < len {
        dst[i] = src[i] >> 1;
        dst[i + 1] = src[i + 1] >> 1;
        dst[i + 2] = src[i + 2] >> 1;
        dst[i + 3] = src[i + 3] >> 1;
        i += 4;
    }
    while i < len {
        dst[i] = src[i] >> 1;
        i += 1;
    }
}
