//! Screenshot OCR (M5): drag a rectangle on the overlay, recognize it with Windows.Media.Ocr (local),
//! copy the text like any normal copy, toast the result. Nothing is written to disk.

use super::clipboard;
use super::screen::{self, Mode, Picked};
use super::timers::{show_toast, xml_escape};
use tauri::AppHandle;
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;

/// Scale for a w x h crop: shrink to fit the engine's max dimension; small crops are doubled, which
/// helps the engine with UI-sized text.
pub fn scale(w: i32, h: i32, max: u32) -> f32 {
    let big = w.max(h).max(1) as f32;
    let fit = max as f32 / big;
    if fit < 1.0 { fit } else { fit.min(if big <= 1200.0 { 2.0 } else { 1.0 }) }
}

fn engine() -> windows::core::Result<OcrEngine> {
    OcrEngine::TryCreateFromUserProfileLanguages()
        .or_else(|_| OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from("en-US"))?))
}

/// Recognized lines joined with CRLF. `px`: w x h pixels, BGRA. Also reads copied images (CB-10).
pub(crate) fn recognize(w: i32, h: i32, px: Vec<u8>) -> windows::core::Result<String> {
    let k = scale(w, h, OcrEngine::MaxImageDimension()?);
    let (sw, sh) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
    let px = if (sw, sh) == (w as u32, h as u32) {
        px
    } else {
        let img = image::RgbaImage::from_raw(w as u32, h as u32, px).expect("crop size");
        image::imageops::resize(&img, sw, sh, image::imageops::FilterType::Triangle).into_raw()
    };
    let buf = CryptographicBuffer::CreateFromByteArray(&px)?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Bgra8, sw as i32, sh as i32)?;
    let result = engine()?.RecognizeAsync(&bmp)?.get()?;
    let lines: Vec<String> = result.Lines()?.into_iter().filter_map(|l| l.Text().ok()).map(|t| t.to_string()).collect();
    Ok(lines.join("\r\n").trim().to_string())
}

fn toast(app: &AppHandle, title: &str, body: &str) {
    let xml = format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual><audio silent="true"/></toast>"#,
        xml_escape(title),
        xml_escape(body)
    );
    if let Err(e) = show_toast(app, &xml, None) {
        crate::logln!("ocr toast: {e}");
    }
}

fn done(app: &AppHandle, p: Picked) {
    let Picked::Area { w, h, px } = p else { return };
    match recognize(w, h, px) {
        Ok(text) if text.is_empty() => toast(app, "No text found", "Try a larger area or sharper text."),
        Ok(text) => match clipboard::copy_text(app, text.clone()) {
            // Toasts are stored on disk by Windows, so only the count, never the text.
            Ok(()) => toast(app, &format!("Text copied ({} chars)", text.chars().count()), ""),
            Err(e) => toast(app, "Couldn't copy the text", &e),
        },
        Err(e) => {
            crate::logln!("ocr: {e}");
            toast(app, "Text recognition failed", &e.message());
        }
    }
}

pub fn start(app: &AppHandle) {
    screen::start(app, Mode::Area, done);
}

#[tauri::command]
pub fn ocr_start(app: AppHandle) {
    start(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_fits_engine_and_doubles_small() {
        assert_eq!(scale(300, 40, 10_000), 2.0, "small crop doubled");
        assert_eq!(scale(3000, 400, 10_000), 1.0, "large crop kept");
        assert_eq!(scale(20_000, 100, 10_000), 0.5, "shrunk to the max dimension");
        assert_eq!(scale(800, 800, 1000), 1.25, "doubling stops at the max dimension");
        assert_eq!(scale(0, 0, 10_000), 2.0, "no division by zero");
    }
}
