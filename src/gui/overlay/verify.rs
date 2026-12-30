//! Verify-region overlays and region dragging (the `macros` feature).

use egui::{Color32, CornerRadius, FontId, Painter, Rect, Stroke, vec2};

// ── Status of a verify region during playback ────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub enum RegionStatus {
    /// Not yet checked (authoring / idle)
    Pending,
    Fail,
}

// ── A single verify-region overlay ───────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct VerifyOverlay {
    /// Index into macro step list this region belongs to
    pub step_idx: usize,
    pub vnc_x: u16,
    pub vnc_y: u16,
    pub vnc_w: u16,
    pub vnc_h: u16,
    pub label: String,
    pub status: RegionStatus,
    /// When Some, this overlay was created with OCR mode and holds the expected text.
    pub ocr_expected: Option<String>,
}

impl VerifyOverlay {
    pub fn new(
        step_idx: usize,
        vnc_x: u16,
        vnc_y: u16,
        vnc_w: u16,
        vnc_h: u16,
        label: impl Into<String>,
    ) -> Self {
        Self {
            step_idx,
            vnc_x,
            vnc_y,
            vnc_w,
            vnc_h,
            label: label.into(),
            status: RegionStatus::Pending,
            ocr_expected: None,
        }
    }

    pub fn new_ocr(
        step_idx: usize,
        vnc_x: u16,
        vnc_y: u16,
        vnc_w: u16,
        vnc_h: u16,
        label: impl Into<String>,
        expected_text: impl Into<String>,
    ) -> Self {
        Self {
            step_idx,
            vnc_x,
            vnc_y,
            vnc_w,
            vnc_h,
            label: label.into(),
            status: RegionStatus::Pending,
            ocr_expected: Some(expected_text.into()),
        }
    }

    /// Convert VNC coordinates to the on-screen rect for this image display rect.
    pub fn screen_rect(&self, img: Rect, vnc_w: u16, vnc_h: u16) -> Rect {
        let sx = img.width() / vnc_w as f32;
        let sy = img.height() / vnc_h as f32;
        let min = img.min + vec2(self.vnc_x as f32 * sx, self.vnc_y as f32 * sy);
        let max = min + vec2(self.vnc_w as f32 * sx, self.vnc_h as f32 * sy);
        Rect::from_min_max(min, max)
    }

    pub fn fill(&self) -> Color32 {
        match self.status {
            RegionStatus::Pending => Color32::from_rgba_unmultiplied(30, 130, 255, 55),
            RegionStatus::Fail => Color32::from_rgba_unmultiplied(220, 30, 30, 55),
        }
    }

    pub fn stroke(&self) -> Color32 {
        match self.status {
            RegionStatus::Pending => Color32::from_rgb(80, 160, 255),
            RegionStatus::Fail => Color32::from_rgb(230, 40, 40),
        }
    }

    pub fn icon(&self) -> &'static str {
        match self.status {
            RegionStatus::Pending => "🔲",
            RegionStatus::Fail => "❌",
        }
    }

    pub fn draw(&self, painter: &Painter, img: Rect, vnc_w: u16, vnc_h: u16) {
        let r = self.screen_rect(img, vnc_w, vnc_h);
        painter.rect_filled(r, CornerRadius::ZERO, self.fill());
        painter.rect_stroke(
            r,
            CornerRadius::ZERO,
            Stroke::new(2.0, self.stroke()),
            egui::StrokeKind::Middle,
        );

        // Build display text: prefix OCR regions with a "T" badge
        let display = match &self.ocr_expected {
            Some(expected) if !self.label.is_empty() => {
                format!("[T] {} - \"{}\"", self.label, expected)
            }
            Some(expected) => format!("[T] \"{}\"", expected),
            None if !self.label.is_empty() => self.label.clone(),
            None => String::new(),
        };

        if !display.is_empty() {
            painter.text(
                r.min + vec2(3.0, 2.0),
                egui::Align2::LEFT_TOP,
                &display,
                FontId::proportional(11.0),
                Color32::WHITE,
            );
        }
    }
}

// ── Drag state for drawing a new region ──────────────────────────────────────

pub struct DragState {
    pub start: (u16, u16),
    pub current: (u16, u16),
}

impl DragState {
    /// Returns (x, y, w, h) in VNC coords, always positive dimensions.
    pub fn region(&self) -> (u16, u16, u16, u16) {
        let (x1, y1) = self.start;
        let (x2, y2) = self.current;
        let x = x1.min(x2);
        let y = y1.min(y2);
        let w = x1.abs_diff(x2).max(1);
        let h = y1.abs_diff(y2).max(1);
        (x, y, w, h)
    }

    pub fn draw_preview(&self, painter: &Painter, img: Rect, vnc_w: u16, vnc_h: u16) {
        let sx = img.width() / vnc_w as f32;
        let sy = img.height() / vnc_h as f32;
        let (x, y, w, h) = self.region();
        let min = img.min + vec2(x as f32 * sx, y as f32 * sy);
        let rect = Rect::from_min_size(min, vec2(w as f32 * sx, h as f32 * sy));
        painter.rect_filled(
            rect,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(255, 210, 0, 45),
        );
        painter.rect_stroke(
            rect,
            CornerRadius::ZERO,
            Stroke::new(2.0, Color32::YELLOW),
            egui::StrokeKind::Middle,
        );
    }
}
