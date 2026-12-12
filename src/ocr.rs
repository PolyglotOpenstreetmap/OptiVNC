use anyhow::Context;
use image::{Rgb, RgbImage};
use ocrs::{ImageSource, OcrEngine, OcrEngineParams};
use rten::Model;
use std::path::PathBuf;

/// Extract a region from the RGBA framebuffer into an [RgbImage].
/// Pixels outside the framebuffer bounds are filled with black.
pub fn crop_region(fb_data: &[u8], fw: u16, fh: u16, x: u16, y: u16, w: u16, h: u16) -> RgbImage {
    let mut rgb = RgbImage::new(w as u32, h as u32);
    for py in 0..h {
        for px in 0..w {
            // Widen before adding: `x + px` in u16 overflows near the edge of
            // a very large framebuffer.
            let sx = x as usize + px as usize;
            let sy = y as usize + py as usize;
            if sx < fw as usize && sy < fh as usize {
                let idx = (sy * fw as usize + sx) * 4;
                if idx + 2 < fb_data.len() {
                    rgb.put_pixel(
                        px as u32,
                        py as u32,
                        Rgb([fb_data[idx], fb_data[idx + 1], fb_data[idx + 2]]),
                    );
                }
            }
        }
    }
    rgb
}

/// Save the region as a PNG to `%TEMP%/optivnc_ocr_region.png` (Windows) or
/// `/tmp/optivnc_ocr_region.png` (Unix) and return the path.
/// Useful for diagnosing why OCR returns no text.
pub fn save_debug_region(
    fb_data: &[u8],
    fw: u16,
    fh: u16,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
) -> anyhow::Result<PathBuf> {
    let rgb = crop_region(fb_data, fw, fh, x, y, w, h);

    let tmp = std::env::var("TEMP")
        .or_else(|_| std::env::var("TMP"))
        .unwrap_or_else(|_| "/tmp".into());
    let path = PathBuf::from(tmp).join("optivnc_ocr_region.png");

    rgb.save(&path)
        .with_context(|| format!("Failed to save debug region to {}", path.display()))?;
    Ok(path)
}

/// Directory where ocrs model files are expected.
/// - Windows: `%LOCALAPPDATA%\ocrs\`
/// - Unix:    `~/.cache/ocrs/`
///
/// Install the ocrs CLI to auto-download models:
///   cargo install ocrs-cli
///   ocrs any-image.png   ← downloads models on first run
pub fn model_dir() -> PathBuf {
    // 1. models/ folder next to the running executable — used in production
    //    builds where build.rs has copied the models there.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let d = exe_dir.join("models");
            if d.join("text-detection.rten").exists() {
                return d;
            }
        }
    }

    // 2. ~/.cache/ocrs/ — where ocrs-cli downloads models (developer machines)
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    let cache_dir = PathBuf::from(&home).join(".cache").join("ocrs");
    if cache_dir.join("text-detection.rten").exists() {
        return cache_dir;
    }

    // 3. %LOCALAPPDATA%\ocrs\ — legacy fallback
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let d = PathBuf::from(local).join("ocrs");
        if d.join("text-detection.rten").exists() {
            return d;
        }
    }

    // None of the above exist yet — return the exe-relative path so the
    // error message shows the right place to put models.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            return exe_dir.join("models");
        }
    }
    cache_dir
}

/// Load the OCR engine from the model directory.
/// This is a blocking operation (~100–500 ms, depending on disk speed).
pub fn load_engine() -> anyhow::Result<OcrEngine> {
    let dir = model_dir();
    let det_path = dir.join("text-detection.rten");
    let rec_path = dir.join("text-recognition.rten");

    let det = Model::load_file(&det_path).with_context(|| {
        format!(
            "OCR detection model not found at {}.\n\
             Run `cargo install ocrs-cli` then `ocrs <any-image>` once to auto-download models.",
            det_path.display()
        )
    })?;
    let rec = Model::load_file(&rec_path)
        .with_context(|| format!("OCR recognition model not found at {}.", rec_path.display()))?;

    Ok(OcrEngine::new(OcrEngineParams {
        detection_model: Some(det),
        recognition_model: Some(rec),
        ..Default::default()
    })?)
}

/// Run OCR on a rectangular region of an RGBA framebuffer.
/// Returns all recognized text, whitespace-trimmed and joined by newlines.
pub fn recognize_region(
    engine: &OcrEngine,
    fb_data: &[u8],
    fw: u16,
    fh: u16,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
) -> anyhow::Result<String> {
    let rgb = crop_region(fb_data, fw, fh, x, y, w, h);
    let src = ImageSource::from_bytes(rgb.as_raw(), rgb.dimensions())?;
    let input = engine.prepare_input(src)?;
    let text = engine.get_text(&input)?;
    Ok(text.trim().to_string())
}
