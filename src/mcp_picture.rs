//! Pictures for the MCP server: what changed between two screens, and a
//! screen or part of one as a PNG or JPEG, optionally scaled down.
//!
//! An assistant pays for a picture by its pixel count, so after the first
//! full screen it is cheaper to send only the areas that changed, and a
//! smaller or JPEG picture is quicker to transfer.

use image::{ImageBuffer, Rgb, RgbImage};

/// A screen as RGBA, 4 bytes per pixel, row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
}

/// A rectangle of a screen, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// Whether the whole of it lies on a screen `whole` (which starts at
    /// 0,0). An area whose far edge does not fit in a `u32` does not.
    fn within(&self, whole: &Area) -> bool {
        let fits = |start: u32, length: u32, limit: u32| {
            start.checked_add(length).is_some_and(|end| end <= limit)
        };
        fits(self.x, self.width, whole.width) && fits(self.y, self.height, whole.height)
    }

    fn union(&self, other: &Area) -> Area {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = (self.x + self.width).max(other.x + other.width);
        let bottom = (self.y + self.height).max(other.y + other.height);
        Area {
            x,
            y,
            width: right - x,
            height: bottom - y,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
}

impl Format {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }
}

/// Screens are compared in tiles of this many pixels a side.
const TILE: u32 = 16;
/// A colour channel may differ by this much and still count as unchanged:
/// some servers send lossy pictures that flicker by a step or two.
pub(crate) const TOLERANCE: u8 = 6;
/// At most this many separate areas are reported; closer ones are joined.
pub const MAX_AREAS: usize = 4;
/// More separate pieces than this are not joined (the work grows with the
/// cube of their number): a screen that changed in so many places is sent
/// whole.
const MAX_PIECES: usize = 64;

/// How a screen differs from the one before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// There is nothing to compare with (no earlier screen, or another
    /// resolution), or so much changed that the parts would not be cheaper.
    Everything,
    Nothing,
    /// The changed areas, top to bottom.
    Areas(Vec<Area>),
}

impl Frame {
    /// Take over `area` from `from`, a screen of the same size. Nothing
    /// changes when the sizes differ or the area is not on the screen.
    pub fn copy_area(&mut self, from: &Frame, area: Area) {
        let whole = self.area();
        if from.area() != whole || !self.valid() || !from.valid() || !area.within(&whole) {
            return;
        }
        for y in area.y..area.y + area.height {
            let start = ((y * whole.width + area.x) * 4) as usize;
            let end = start + (area.width * 4) as usize;
            self.rgba[start..end].copy_from_slice(&from.rgba[start..end]);
        }
    }

    fn valid(&self) -> bool {
        self.rgba.len() == usize::from(self.width) * usize::from(self.height) * 4
    }

    fn area(&self) -> Area {
        Area {
            x: 0,
            y: 0,
            width: self.width.into(),
            height: self.height.into(),
        }
    }
}

/// What changed from `before` to `after`.
pub fn changes(before: Option<&Frame>, after: &Frame) -> Change {
    let Some(before) = before else {
        return Change::Everything;
    };
    if before.width != after.width
        || before.height != after.height
        || !before.valid()
        || !after.valid()
    {
        return Change::Everything;
    }
    let (width, height) = (u32::from(after.width), u32::from(after.height));
    let (columns, rows) = (width.div_ceil(TILE), height.div_ceil(TILE));
    // Which tiles hold a pixel that differs.
    let mut changed = vec![false; (columns * rows) as usize];
    for y in 0..height {
        let row = (y * width * 4) as usize;
        let (old, new) = (
            &before.rgba[row..row + (width * 4) as usize],
            &after.rgba[row..row + (width * 4) as usize],
        );
        if old == new {
            continue;
        }
        for x in 0..width {
            let tile = ((y / TILE) * columns + x / TILE) as usize;
            if changed[tile] {
                continue;
            }
            let at = (x * 4) as usize;
            // Alpha carries nothing on a screen.
            if (0..3).any(|c| old[at + c].abs_diff(new[at + c]) > TOLERANCE) {
                changed[tile] = true;
            }
        }
    }
    // Neighbouring changed tiles form one area.
    let mut areas: Vec<Area> = Vec::new();
    let mut seen = vec![false; changed.len()];
    for start in 0..changed.len() {
        if !changed[start] || seen[start] {
            continue;
        }
        let (mut left, mut right, mut top, mut bottom) = (u32::MAX, 0, u32::MAX, 0);
        let mut pending = vec![start];
        seen[start] = true;
        while let Some(tile) = pending.pop() {
            let (column, row) = (tile as u32 % columns, tile as u32 / columns);
            left = left.min(column);
            right = right.max(column);
            top = top.min(row);
            bottom = bottom.max(row);
            let mut visit = |column: u32, row: u32| {
                let next = (row * columns + column) as usize;
                if changed[next] && !seen[next] {
                    seen[next] = true;
                    pending.push(next);
                }
            };
            // Diagonal neighbours too: a slanted line is one thing.
            for (dx, dy) in [
                (-1i64, -1i64),
                (0, -1),
                (1, -1),
                (-1, 0),
                (1, 0),
                (-1, 1),
                (0, 1),
                (1, 1),
            ] {
                let (c, r) = (i64::from(column) + dx, i64::from(row) + dy);
                if c >= 0 && r >= 0 && (c as u32) < columns && (r as u32) < rows {
                    visit(c as u32, r as u32);
                }
            }
        }
        let (x, y) = (left * TILE, top * TILE);
        areas.push(Area {
            x,
            y,
            width: ((right + 1) * TILE).min(width) - x,
            height: ((bottom + 1) * TILE).min(height) - y,
        });
    }
    if areas.is_empty() {
        return Change::Nothing;
    }
    if areas.len() > MAX_PIECES {
        return Change::Everything;
    }
    // Too many pieces: join the two whose joint rectangle wastes least.
    while areas.len() > MAX_AREAS {
        let mut best = (0, 1, u64::MAX);
        for a in 0..areas.len() {
            for b in a + 1..areas.len() {
                let waste = areas[a]
                    .union(&areas[b])
                    .pixels()
                    .saturating_sub(areas[a].pixels() + areas[b].pixels());
                if waste < best.2 {
                    best = (a, b, waste);
                }
            }
        }
        let joined = areas[best.0].union(&areas[best.1]);
        areas.remove(best.1);
        areas[best.0] = joined;
    }
    // Joined rectangles may overlap; and past most of the screen the whole
    // picture is the simpler answer.
    let covered: u64 = areas.iter().map(Area::pixels).sum();
    if covered * 10 >= after.area().pixels() * 7 {
        return Change::Everything;
    }
    areas.sort_by_key(|area| (area.y, area.x));
    Change::Areas(areas)
}

/// An encoded picture and its size in pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// `area` of `frame` (the whole of it when `None`), scaled by `scale`
/// (1.0 = as it is) and encoded.
pub fn encode(
    frame: &Frame,
    area: Option<Area>,
    scale: f32,
    format: Format,
) -> Result<Picture, String> {
    if !frame.valid() || frame.width == 0 || frame.height == 0 {
        return Err("The host sent no usable picture.".into());
    }
    let whole = frame.area();
    let area = area.unwrap_or(whole);
    if area.width == 0 || area.height == 0 || !area.within(&whole) {
        return Err("That area is not on the screen.".into());
    }
    let mut picture: RgbImage = ImageBuffer::from_fn(area.width, area.height, |x, y| {
        let at = (((area.y + y) * whole.width + area.x + x) * 4) as usize;
        Rgb([frame.rgba[at], frame.rgba[at + 1], frame.rgba[at + 2]])
    });
    if scale < 1.0 {
        let size = |side: u32| ((side as f32 * scale).round() as u32).max(1);
        picture = image::imageops::resize(
            &picture,
            size(area.width),
            size(area.height),
            image::imageops::FilterType::Triangle,
        );
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    let written = match format {
        Format::Png => picture.write_to(&mut bytes, image::ImageFormat::Png),
        Format::Jpeg => image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 80)
            .encode_image(&picture),
    };
    written.map_err(|error| format!("Could not encode the picture: {error}"))?;
    Ok(Picture {
        width: picture.width(),
        height: picture.height(),
        bytes: bytes.into_inner(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey screen with the given rectangles painted white.
    fn screen(width: u16, height: u16, painted: &[Area]) -> Frame {
        let mut rgba = vec![100u8; usize::from(width) * usize::from(height) * 4];
        for area in painted {
            for y in area.y..area.y + area.height {
                for x in area.x..area.x + area.width {
                    let at = ((y * u32::from(width) + x) * 4) as usize;
                    rgba[at..at + 3].fill(255);
                }
            }
        }
        Frame {
            width,
            height,
            rgba,
        }
    }

    fn area(x: u32, y: u32, width: u32, height: u32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn nothing_to_compare_with_means_everything() {
        let now = screen(800, 480, &[]);
        assert_eq!(changes(None, &now), Change::Everything);
        assert_eq!(
            changes(Some(&screen(640, 480, &[])), &now),
            Change::Everything
        );
        assert_eq!(changes(Some(&now.clone()), &now), Change::Nothing);
    }

    #[test]
    fn a_change_is_reported_as_the_tiles_around_it() {
        let before = screen(800, 480, &[]);
        // A dialog and, far from it, one changed pixel in the corner.
        let after = screen(800, 480, &[area(100, 50, 200, 90), area(799, 479, 1, 1)]);
        assert_eq!(
            changes(Some(&before), &after),
            Change::Areas(vec![area(96, 48, 208, 96), area(784, 464, 16, 16)])
        );
        // The same the other way round: what disappeared also changed.
        assert!(matches!(changes(Some(&after), &before), Change::Areas(areas) if areas.len() == 2));
    }

    #[test]
    fn small_flicker_is_not_a_change() {
        let before = screen(64, 64, &[]);
        let mut after = before.clone();
        for value in after.rgba.iter_mut().step_by(7) {
            *value += TOLERANCE;
        }
        assert_eq!(changes(Some(&before), &after), Change::Nothing);
        after.rgba[0] += 1;
        assert_eq!(
            changes(Some(&before), &after),
            Change::Areas(vec![area(0, 0, 16, 16)])
        );
    }

    #[test]
    fn many_pieces_are_joined_and_a_mostly_changed_screen_is_sent_whole() {
        let before = screen(800, 480, &[]);
        // Six small changes in a row along the top.
        let dots: Vec<Area> = (0..6).map(|i| area(i * 64, 0, 8, 8)).collect();
        let Change::Areas(areas) = changes(Some(&before), &screen(800, 480, &dots)) else {
            panic!("expected areas");
        };
        assert_eq!(areas.len(), MAX_AREAS);
        for dot in &dots {
            assert!(
                areas.iter().any(|a| a.union(dot) == *a),
                "every change lies inside a reported area"
            );
        }
        let most = screen(800, 480, &[area(0, 0, 800, 400)]);
        assert_eq!(changes(Some(&before), &most), Change::Everything);
        // One change more than is reported separately: two get joined.
        let spread = [
            area(0, 0, 8, 8),
            area(792, 0, 8, 8),
            area(0, 472, 8, 8),
            area(792, 472, 8, 8),
            area(400, 240, 8, 8),
        ];
        match changes(Some(&before), &screen(800, 480, &spread)) {
            Change::Areas(areas) => assert_eq!(areas.len(), MAX_AREAS),
            other => panic!("expected joined areas, got {other:?}"),
        }
    }

    #[test]
    fn a_screen_in_very_many_pieces_is_sent_whole() {
        let before = screen(1920, 1080, &[]);
        // One changed pixel in every other tile, both ways: no two touch.
        let dots = |columns: u32, rows: u32| -> Vec<Area> {
            (0..rows)
                .flat_map(|row| (0..columns).map(move |column| area(column * 32, row * 32, 1, 1)))
                .collect()
        };
        let scattered = screen(1920, 1080, &dots(60, 34));
        assert_eq!(changes(Some(&before), &scattered), Change::Everything);
        // As many pieces as are still joined, and one more.
        match changes(Some(&before), &screen(1920, 1080, &dots(8, 8))) {
            Change::Areas(areas) => assert_eq!(areas.len(), MAX_AREAS),
            other => panic!("expected joined areas, got {other:?}"),
        }
        assert_eq!(
            changes(Some(&before), &screen(1920, 1080, &dots(13, 5))),
            Change::Everything
        );
    }

    #[test]
    fn only_the_given_area_is_taken_over() {
        let mut base = screen(64, 64, &[]);
        let new = screen(64, 64, &[area(0, 0, 64, 64)]);
        base.copy_area(&new, area(16, 16, 16, 16));
        assert_eq!(base, screen(64, 64, &[area(16, 16, 16, 16)]));
        let unchanged = base.clone();
        base.copy_area(&new, area(60, 60, 16, 16));
        base.copy_area(&screen(32, 32, &[]), area(0, 0, 8, 8));
        assert_eq!(base, unchanged);
        // A far edge past what a number can hold is off the screen too.
        for huge in [area(u32::MAX, 0, 2, 2), area(0, 8, 2, u32::MAX)] {
            base.copy_area(&new, huge);
            assert_eq!(base, unchanged);
            assert!(encode(&base, Some(huge), 1.0, Format::Png).is_err());
        }
    }

    #[test]
    fn a_picture_can_be_cut_out_scaled_and_stored_as_png_or_jpeg() {
        let frame = screen(800, 480, &[area(100, 50, 200, 100)]);
        let whole = encode(&frame, None, 1.0, Format::Png).unwrap();
        assert_eq!((whole.width, whole.height), (800, 480));
        let decoded = image::load_from_memory(&whole.bytes).unwrap().to_rgb8();
        assert_eq!(decoded.get_pixel(150, 100).0, [255, 255, 255]);
        assert_eq!(decoded.get_pixel(10, 10).0, [100, 100, 100]);

        let part = encode(&frame, Some(area(96, 48, 208, 112)), 1.0, Format::Png).unwrap();
        assert_eq!((part.width, part.height), (208, 112));
        let decoded = image::load_from_memory(&part.bytes).unwrap().to_rgb8();
        assert_eq!(decoded.get_pixel(0, 0).0, [100, 100, 100]);
        assert_eq!(decoded.get_pixel(50, 50).0, [255, 255, 255]);

        let half = encode(&frame, None, 0.5, Format::Jpeg).unwrap();
        assert_eq!((half.width, half.height), (400, 240));
        assert_eq!(&half.bytes[..2], [0xFF, 0xD8], "a JPEG");
        assert_eq!(Format::Jpeg.mime(), "image/jpeg");
        // A tiny area never scales to nothing.
        let dot = encode(&frame, Some(area(0, 0, 1, 1)), 0.25, Format::Png).unwrap();
        assert_eq!((dot.width, dot.height), (1, 1));

        assert!(encode(&frame, Some(area(700, 400, 200, 200)), 1.0, Format::Png).is_err());
        let broken = Frame {
            width: 10,
            height: 10,
            rgba: vec![0; 5],
        };
        assert!(encode(&broken, None, 1.0, Format::Png).is_err());
        assert_eq!(changes(Some(&broken), &broken), Change::Everything);
    }
}
