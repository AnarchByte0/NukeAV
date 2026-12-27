//! Animated GIF palette generation (median cut) and ordered/error-diffusion
//! dithering onto a fixed palette. Operates on packed BGRA rows produced by
//! sws_scale; the native FFmpeg gif encoder then maps the already-quantized
//! RGBA frames (<=256 unique colors) losslessly, preserving alpha=0 as the
//! transparent index.

struct ColorBox {
    pixels: Vec<[u8; 3]>,
    min: [u8; 3],
    max: [u8; 3],
}

impl ColorBox {
    fn from_pixels(pixels: Vec<[u8; 3]>) -> Self {
        let mut min = [255u8; 3];
        let mut max = [0u8; 3];
        for p in &pixels {
            for c in 0..3 {
                if p[c] < min[c] {
                    min[c] = p[c];
                }
                if p[c] > max[c] {
                    max[c] = p[c];
                }
            }
        }
        Self { pixels, min, max }
    }
}

/// Build a palette of at most `max_colors` RGB entries via median cut over
/// the given RGB samples. Deterministic for a given input order.
pub fn median_cut_palette(samples: &[[u8; 3]], max_colors: usize) -> Vec<[u8; 3]> {
    let max_colors = max_colors.clamp(1, 256);
    if samples.is_empty() {
        return vec![[0, 0, 0]];
    }
    let mut boxes: Vec<ColorBox> = vec![ColorBox::from_pixels(samples.to_vec())];
    while boxes.len() < max_colors {
        // Pick the box with the largest channel range in O(boxes).
        let mut best: Option<(usize, usize, u8)> = None; // (box idx, channel, range)
        for (i, b) in boxes.iter().enumerate() {
            if b.pixels.len() < 2 {
                continue;
            }
            for ch in 0..3 {
                let range = b.max[ch].saturating_sub(b.min[ch]);
                let better = match best {
                    None => true,
                    Some((_, _, best_range)) => range > best_range,
                };
                if better && range > 0 {
                    best = Some((i, ch, range));
                }
            }
        }
        let Some((idx, ch, _)) = best else { break };
        let mut b = boxes.swap_remove(idx);
        let mid = b.pixels.len() / 2;
        b.pixels.select_nth_unstable_by_key(mid, |p| p[ch]);
        let tail = b.pixels.split_off(mid);
        boxes.push(ColorBox::from_pixels(b.pixels));
        boxes.push(ColorBox::from_pixels(tail));
    }
    boxes
        .iter()
        .map(|b| {
            let n = b.pixels.len().max(1) as u32;
            let mut avg = [0u32; 3];
            for p in &b.pixels {
                for c in 0..3 {
                    avg[c] += p[c] as u32;
                }
            }
            [
                ((avg[0] + n / 2) / n) as u8,
                ((avg[1] + n / 2) / n) as u8,
                ((avg[2] + n / 2) / n) as u8,
            ]
        })
        .collect()
}

const BAYER_8X8: [[i32; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

/// Dither modes (dropdown values): 0=Sierra2-4A, 1=Floyd-Steinberg,
/// 2=Bayer ordered, 3=None.
pub struct PaletteQuantizer {
    palette: Vec<[u8; 3]>,
    /// 5-bit-per-channel bin -> palette index cache (-1 = unknown).
    bin_cache: Vec<i32>,
    dither: i32,
    err_cur: Vec<f32>,
    err_next: Vec<f32>,
}

impl PaletteQuantizer {
    pub fn new(palette: Vec<[u8; 3]>, dither: i32) -> Self {
        Self {
            palette,
            bin_cache: vec![-1; 32 * 32 * 32],
            dither,
            err_cur: Vec::new(),
            err_next: Vec::new(),
        }
    }

    /// Current palette (RGB entries).
    pub fn palette(&self) -> &[[u8; 3]] {
        &self.palette
    }

    /// Replace the palette (e.g. when the next frame needs different colors)
    /// and reset the per-bin nearest-color cache.
    pub fn set_palette(&mut self, palette: Vec<[u8; 3]>) {
        self.palette = palette;
        self.bin_cache.fill(-1);
    }

    fn nearest(&mut self, r: i32, g: i32, b: i32) -> usize {
        let qr = r.clamp(0, 255);
        let qg = g.clamp(0, 255);
        let qb = b.clamp(0, 255);
        let bin = (((qr >> 3) << 10) | ((qg >> 3) << 5) | (qb >> 3)) as usize;
        if self.bin_cache[bin] >= 0 {
            return self.bin_cache[bin] as usize;
        }
        let mut best = 0usize;
        // Max squared RGB distance is 3 * 255^2 = 195_075 (fits comfortably in i32).
        let mut best_dist = i32::MAX;
        for (i, c) in self.palette.iter().enumerate() {
            let dr = qr - c[0] as i32;
            let dg = qg - c[1] as i32;
            let db = qb - c[2] as i32;
            let d = dr * dr + dg * dg + db * db;
            if d < best_dist {
                best_dist = d;
                best = i;
            }
        }
        self.bin_cache[bin] = best as i32;
        best
    }

    /// Quantize packed BGRA rows in place: RGB snapped to palette colors,
    /// alpha < 128 written as fully transparent (0,0,0,0).
    ///
    /// # Safety
    /// `data` must point to `height` rows of `stride` bytes.
    pub unsafe fn process_frame(&mut self, data: *mut u8, width: usize, height: usize, stride: usize) {
        if width == 0 || height == 0 {
            return;
        }
        match self.dither {
            2 => self.process_bayer(data, width, height, stride),
            0 | 1 => self.process_diffusion(data, width, height, stride),
            _ => {
                for y in 0..height {
                    for x in 0..width {
                        let px = data.add(y * stride + x * 4);
                        if *px.add(3) < 128 {
                            *px = 0;
                            *px.add(1) = 0;
                            *px.add(2) = 0;
                            *px.add(3) = 0;
                            continue;
                        }
                        let (r, g, b) = (*px.add(2) as i32, *px.add(1) as i32, *px.add(0) as i32);
                        let idx = self.nearest(r, g, b);
                        let c = self.palette[idx];
                        *px = c[2];
                        *px.add(1) = c[1];
                        *px.add(2) = c[0];
                        *px.add(3) = 255;
                    }
                }
            }
        }
    }

    /// Write the quantized BGRA pixels as `AV_PIX_FMT_PAL8`: one index per
    /// pixel (0 = transparent, colors start at 1) and a 256-entry AVPALETTE
    /// (0xAARRGGBB; the gif encoder takes the low 24 bits and treats the
    /// lowest-alpha entry as the transparent index).
    ///
    /// Must run after `process_frame` on the same pixels so indices match.
    ///
    /// # Safety
    /// `bgra` must point to `height` rows of `stride` bytes; `indices` to
    /// `height` rows of `out_stride` bytes; `palette_out` to 256 `u32`s.
    pub unsafe fn write_pal8(
        &mut self,
        bgra: *const u8,
        width: usize,
        height: usize,
        stride: usize,
        indices: *mut u8,
        out_stride: usize,
        palette_out: *mut u32,
    ) {
        if bgra.is_null() || indices.is_null() || palette_out.is_null() {
            return;
        }
        for i in 0..256 {
            *palette_out.add(i) = 0;
        }
        for (i, c) in self.palette.iter().take(255).enumerate() {
            *palette_out.add(i + 1) = 0xFF00_0000
                | ((c[0] as u32) << 16)
                | ((c[1] as u32) << 8)
                | c[2] as u32;
        }
        for y in 0..height {
            for x in 0..width {
                let px = bgra.add(y * stride + x * 4);
                let idx = if *px.add(3) < 128 {
                    0u8
                } else {
                    (self.nearest(*px.add(2) as i32, *px.add(1) as i32, *px as i32) + 1).min(255)
                        as u8
                };
                *indices.add(y * out_stride + x) = idx;
            }
        }
    }

    /// Write the quantized BGRA pixels as packed RGB8 (3:3:2, red high bits)
    /// or BGR8 (blue high bits) for gif encoders without PAL8.
    ///
    /// # Safety
    /// Same buffer contract as [`Self::write_pal8`] (no palette output).
    pub unsafe fn write_packed8(
        &self,
        bgra: *const u8,
        width: usize,
        height: usize,
        stride: usize,
        out: *mut u8,
        out_stride: usize,
        bgr: bool,
    ) {
        if bgra.is_null() || out.is_null() {
            return;
        }
        for y in 0..height {
            for x in 0..width {
                let px = bgra.add(y * stride + x * 4);
                let (b, g, r) = (*px, *px.add(1), *px.add(2));
                let packed = if bgr {
                    (b & 0xE0) | ((g & 0xE0) >> 3) | (r >> 6)
                } else {
                    (r & 0xE0) | ((g & 0xE0) >> 3) | (b >> 6)
                };
                *out.add(y * out_stride + x) = packed;
            }
        }
    }

    unsafe fn process_bayer(&mut self, data: *mut u8, width: usize, height: usize, stride: usize) {
        for y in 0..height {
            for x in 0..width {
                let px = data.add(y * stride + x * 4);
                if *px.add(3) < 128 {
                    *px = 0;
                    *px.add(1) = 0;
                    *px.add(2) = 0;
                    *px.add(3) = 0;
                    continue;
                }
                let off = BAYER_8X8[y % 8][x % 8] - 32;
                let r = *px.add(2) as i32 + off;
                let g = *px.add(1) as i32 + off;
                let b = *px.add(0) as i32 + off;
                let idx = self.nearest(r, g, b);
                let c = self.palette[idx];
                *px = c[2];
                *px.add(1) = c[1];
                *px.add(2) = c[0];
                *px.add(3) = 255;
            }
        }
    }

    unsafe fn process_diffusion(&mut self, data: *mut u8, width: usize, height: usize, stride: usize) {
        // (dx, dy, normalized weight) excluding the center; pre-divided so
        // the inner pixel loop only multiplies.
        const FLOYD: &[(i32, i32, f32)] = &[
            (1, 0, 7.0 / 16.0),
            (-1, 1, 3.0 / 16.0),
            (0, 1, 5.0 / 16.0),
            (1, 1, 1.0 / 16.0),
        ];
        const SIERRA2_4A: &[(i32, i32, f32)] = &[
            (1, 0, 2.0 / 8.0),
            (2, 0, 1.0 / 8.0),
            (-1, 1, 1.0 / 8.0),
            (0, 1, 2.0 / 8.0),
            (1, 1, 1.0 / 8.0),
            (2, 1, 1.0 / 8.0),
        ];
        let kernel: &[(i32, i32, f32)] = if self.dither == 0 {
            SIERRA2_4A
        } else {
            FLOYD
        };
        let row_len = width * 3;
        self.err_cur.resize(row_len, 0.0);
        self.err_cur.fill(0.0);
        self.err_next.resize(row_len, 0.0);
        self.err_next.fill(0.0);
        for y in 0..height {
            for x in 0..width {
                let px = data.add(y * stride + x * 4);
                if *px.add(3) < 128 {
                    *px = 0;
                    *px.add(1) = 0;
                    *px.add(2) = 0;
                    *px.add(3) = 0;
                    continue;
                }
                let base = x * 3;
                let vr = *px.add(2) as f32 + self.err_cur[base];
                let vg = *px.add(1) as f32 + self.err_cur[base + 1];
                let vb = *px.add(0) as f32 + self.err_cur[base + 2];
                let idx = self.nearest(vr.round() as i32, vg.round() as i32, vb.round() as i32);
                let c = self.palette[idx];
                let er = vr - c[0] as f32;
                let eg = vg - c[1] as f32;
                let eb = vb - c[2] as f32;
                *px = c[2];
                *px.add(1) = c[1];
                *px.add(2) = c[0];
                *px.add(3) = 255;
                for &(dx, dy, w) in kernel {
                    let nx = x as i32 + dx;
                    if nx < 0 || nx >= width as i32 {
                        continue;
                    }
                    let target = if dy == 0 { &mut self.err_cur } else { &mut self.err_next };
                    let nb = nx as usize * 3;
                    target[nb] += er * w;
                    target[nb + 1] += eg * w;
                    target[nb + 2] += eb * w;
                }
            }
            std::mem::swap(&mut self.err_cur, &mut self.err_next);
            self.err_next.fill(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_cut_single_and_two_colors() {
        let one = median_cut_palette(&[[10, 20, 30]; 16], 256);
        assert_eq!(one, vec![[10, 20, 30]]);

        let mut samples = vec![[250, 0, 0]; 50];
        samples.extend(vec![[0, 0, 250]; 50]);
        let two = median_cut_palette(&samples, 256);
        assert_eq!(two.len(), 2);
        let mut sorted = two.clone();
        sorted.sort();
        assert_eq!(sorted, vec![[0, 0, 250], [250, 0, 0]]);
    }

    #[test]
    fn median_cut_respects_max_colors() {
        let samples: Vec<[u8; 3]> = (0..1000u32)
            .map(|i| [(i % 256) as u8, ((i * 7) % 256) as u8, ((i * 13) % 256) as u8])
            .collect();
        let pal = median_cut_palette(&samples, 32);
        assert!(pal.len() <= 32);
        assert!(!pal.is_empty());
    }

    #[test]
    fn set_palette_resets_nearest_cache() {
        let mut q = PaletteQuantizer::new(vec![[0, 0, 0]], 3);
        // Prime the bin cache with pure red -> black.
        let mut frame = vec![0u8, 0, 255, 255]; // BGRA red
        unsafe { q.process_frame(frame.as_mut_ptr(), 1, 1, 4) };
        assert_eq!(&frame[..4], &[0, 0, 0, 255]);
        // A new palette must invalidate the cached nearest color.
        q.set_palette(vec![[255, 0, 0]]);
        assert_eq!(q.palette(), &[[255, 0, 0]]);
        let mut frame2 = vec![0u8, 0, 255, 255];
        unsafe { q.process_frame(frame2.as_mut_ptr(), 1, 1, 4) };
        assert_eq!(&frame2[..4], &[0, 0, 255, 255]);
    }

    #[test]
    fn pal8_output_reserves_transparent_slot() {
        // BGRA: red, transparent, dark blue.
        let mut frame: Vec<u8> = vec![
            0, 0, 255, 255, // red
            10, 20, 30, 0, // transparent
            200, 0, 0, 255, // blue-ish
        ];
        let palette = vec![[255, 0, 0], [0, 0, 200]];
        let mut q = PaletteQuantizer::new(palette, 3);
        let mut indices = vec![0u8; 3];
        let mut pal8 = vec![0u32; 256];
        unsafe {
            q.process_frame(frame.as_mut_ptr(), 3, 1, 12);
            q.write_pal8(
                frame.as_ptr(),
                3,
                1,
                12,
                indices.as_mut_ptr(),
                3,
                pal8.as_mut_ptr(),
            );
        }
        assert_eq!(indices[0], 1, "red -> palette slot 1");
        assert_eq!(indices[1], 0, "transparent -> reserved slot 0");
        assert_eq!(indices[2], 2, "blue -> palette slot 2");
        assert_eq!(pal8[0], 0, "slot 0 is transparent");
        assert_eq!(pal8[1], 0xFFFF_0000, "red = 0xAARRGGBB");
        assert_eq!(pal8[2], 0xFF00_00C8, "blue = 0xAARRGGBB");
        assert_eq!(pal8[3], 0, "unused slots stay zero");
    }

    #[test]
    fn quantize_none_and_bayer_stay_on_palette() {
        // BGRA pixels: red-ish and transparent.
        let mut frame: Vec<u8> = vec![
            10, 20, 240, 255, // B,G,R,A (red)
            0, 0, 0, 0, // transparent
            30, 30, 30, 255, // dark gray
        ];
        let palette = vec![[255, 0, 0], [0, 0, 0]];
        let mut q = PaletteQuantizer::new(palette.clone(), 3);
        unsafe { q.process_frame(frame.as_mut_ptr(), 3, 1, 12) };
        assert_eq!(&frame[0..4], &[0, 0, 255, 255]);
        assert_eq!(&frame[4..8], &[0, 0, 0, 0]);
        assert_eq!(&frame[8..12], &[0, 0, 0, 255]);

        let mut frame2 = frame.clone();
        // Rebuild two opaque pixels then run Bayer+diffusion: outputs must
        // remain palette colors (or transparent) in every mode.
        frame2[4] = 200;
        frame2[7] = 255;
        for mode in [0, 1, 2] {
            let mut f = frame2.clone();
            let mut qq = PaletteQuantizer::new(palette.clone(), mode);
            unsafe { qq.process_frame(f.as_mut_ptr(), 3, 1, 12) };
            for px in f.as_chunks::<4>().0 {
                if px[3] == 0 {
                    assert_eq!(px, &[0, 0, 0, 0]);
                } else {
                    let rgb = [px[2], px[1], px[0]];
                    assert!(palette.contains(&rgb), "mode {mode} produced {rgb:?}");
                }
            }
        }
    }
}
