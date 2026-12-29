use image::RgbaImage;

/// The server's current mouse cursor, decoded from the Cursor pseudo-encoding
/// (-239): an RGBA8 bitmap plus the hotspot offset within it.
#[derive(Clone)]
pub struct CursorImage {
    pub width: u16,
    pub height: u16,
    pub hotspot_x: u16,
    pub hotspot_y: u16,
    /// RGBA8, `width * height * 4` bytes — alpha comes from the server's bitmask.
    pub rgba: Vec<u8>,
}

#[derive(Clone)]
pub struct Framebuffer {
    pub width: u16,
    pub height: u16,
    /// RGBA, 4 bytes per pixel, row-major
    pub data: Vec<u8>,
}

impl Framebuffer {
    pub fn new(width: u16, height: u16) -> Self {
        // Opaque black, not transparent: regions the server has not painted yet
        // would otherwise come out see-through in saved PNGs.
        let mut data = vec![0u8; width as usize * height as usize * 4];
        for px in data.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Self {
            width,
            height,
            data,
        }
    }

    #[inline]
    pub fn set_pixel(&mut self, x: usize, y: usize, r: u8, g: u8, b: u8, a: u8) {
        if x >= self.width as usize || y >= self.height as usize {
            return;
        }
        let i = (y * self.width as usize + x) * 4;
        self.data[i] = r;
        self.data[i + 1] = g;
        self.data[i + 2] = b;
        self.data[i + 3] = a;
    }

    #[inline]
    pub fn get_pixel(&self, x: usize, y: usize) -> (u8, u8, u8, u8) {
        if x >= self.width as usize || y >= self.height as usize {
            return (0, 0, 0, 255);
        }
        let i = (y * self.width as usize + x) * 4;
        (
            self.data[i],
            self.data[i + 1],
            self.data[i + 2],
            self.data[i + 3],
        )
    }

    /// Blit an RGBA8 buffer (`w * h * 4` bytes) into place at `(x, y)`.
    pub fn blit_rect(&mut self, x: u16, y: u16, w: u16, h: u16, rgba: &[u8]) {
        for row in 0..h as usize {
            for col in 0..w as usize {
                let i = (row * w as usize + col) * 4;
                self.set_pixel(
                    x as usize + col,
                    y as usize + row,
                    rgba[i],
                    rgba[i + 1],
                    rgba[i + 2],
                    rgba[i + 3],
                );
            }
        }
    }

    pub fn to_image(&self) -> RgbaImage {
        RgbaImage::from_raw(self.width as u32, self.height as u32, self.data.clone())
            .expect("framebuffer size matches pixel count")
    }

    pub fn save_png(&self, path: &str) -> anyhow::Result<()> {
        self.to_image().save(path)?;
        Ok(())
    }

    /// Find a template image within the framebuffer using sum of squared differences.
    /// `threshold` is 0.0–1.0; higher = stricter match required.
    /// Returns top-left (x, y) of best match if it meets the threshold.
    pub fn find_image(&self, template: &RgbaImage, threshold: f64) -> Option<(u32, u32)> {
        let (tw, th) = (template.width() as usize, template.height() as usize);
        let (fw, fh) = (self.width as usize, self.height as usize);
        if tw > fw || th > fh {
            return None;
        }

        let mut best_ssd = f64::MAX;
        let mut best_pos = None;

        for y in 0..=(fh - th) {
            for x in 0..=(fw - tw) {
                let ssd = self.ssd(template, x, y);
                if ssd < best_ssd {
                    best_ssd = ssd;
                    best_pos = Some((x as u32, y as u32));
                }
            }
        }

        // Normalise: perfect match → 0.0, worst possible → 1.0
        let max_possible = tw as f64 * th as f64 * 3.0 * 255.0_f64.powi(2);
        let similarity = 1.0 - (best_ssd / max_possible).min(1.0);
        if similarity >= threshold {
            best_pos
        } else {
            None
        }
    }

    fn ssd(&self, template: &RgbaImage, sx: usize, sy: usize) -> f64 {
        let mut sum = 0.0f64;
        for ty in 0..template.height() as usize {
            for tx in 0..template.width() as usize {
                let tp = template.get_pixel(tx as u32, ty as u32);
                let (r, g, b, _) = self.get_pixel(sx + tx, sy + ty);
                let dr = tp[0] as f64 - r as f64;
                let dg = tp[1] as f64 - g as f64;
                let db = tp[2] as f64 - b as f64;
                sum += dr * dr + dg * dg + db * db;
            }
        }
        sum
    }

    /// Average RGB colour of a rectangular region.
    pub fn region_avg_color(&self, x: u16, y: u16, w: u16, h: u16) -> (u8, u8, u8) {
        // Only the part on screen counts.
        let w = w.min(self.width.saturating_sub(x));
        let h = h.min(self.height.saturating_sub(y));
        let count = w as u64 * h as u64;
        if count == 0 {
            return (0, 0, 0);
        }
        let (mut rs, mut gs, mut bs) = (0u64, 0u64, 0u64);
        for py in y..y.saturating_add(h) {
            for px in x..x.saturating_add(w) {
                let (r, g, b, _) = self.get_pixel(px as usize, py as usize);
                rs += r as u64;
                gs += g as u64;
                bs += b as u64;
            }
        }
        ((rs / count) as u8, (gs / count) as u8, (bs / count) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_past_the_edge_averages_what_is_on_screen() {
        let mut fb = Framebuffer::new(10, 10);
        fb.blit_rect(0, 0, 10, 10, &[255; 400]);
        assert_eq!(fb.region_avg_color(8, 0, 4, 4), (255, 255, 255));
        assert_eq!(fb.region_avg_color(10, 0, 4, 4), (0, 0, 0));
    }

    #[test]
    fn pixels_off_screen_are_opaque() {
        assert_eq!(Framebuffer::new(1, 1).get_pixel(5, 5), (0, 0, 0, 255));
    }
}
