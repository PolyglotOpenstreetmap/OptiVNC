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
