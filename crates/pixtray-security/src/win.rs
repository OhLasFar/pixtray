//! Windows sources for S3: local OCR (`Windows.Media.Ocr`, no network)
//! and UI Automation password fields.

use crate::redact::{BoxF, OcrLine, OcrWord};

/// Recognise text in an RGBA image with the user's OCR languages, at the
/// image's native resolution. Images wider or taller than the engine's
/// limit are processed in tiles. Coordinates are in input pixels.
#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub fn ocr(rgba: &[u8], w: u32, h: u32) -> Result<Vec<OcrLine>, String> {
    ocr_lang(rgba, w, h, None)
}

/// OCR languages installed in Windows (BCP-47 tags, e.g. `en-US`).
pub fn ocr_languages() -> Vec<String> {
    use windows::Media::Ocr::OcrEngine;
    OcrEngine::AvailableRecognizerLanguages()
        .map(|v| {
            v.into_iter()
                .filter_map(|l| l.LanguageTag().ok().map(|t| t.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// OCR with a given language (`fr`, `en-US`...) or the user's profile
/// languages when `None`. An uninstalled language is an error that says
/// how to add it. Lines read twice where tiles overlap are dropped.
#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub fn ocr_lang(rgba: &[u8], w: u32, h: u32, lang: Option<&str>) -> Result<Vec<OcrLine>, String> {
    let lines = ocr_tiles(rgba, w, h, lang)?;
    Ok(crate::redact::dedupe_lines(lines))
}

#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn ocr_tiles(rgba: &[u8], w: u32, h: u32, lang: Option<&str>) -> Result<Vec<OcrLine>, String> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    let max = OcrEngine::MaxImageDimension().map_err(|e| e.to_string())?;
    let engine = match lang {
        None => OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| e.to_string())?,
        Some(tag) => {
            let l = windows::Globalization::Language::CreateLanguage(
                &windows::core::HSTRING::from(tag),
            )
            .map_err(|_| format!("unknown language tag {tag:?}"))?;
            if !OcrEngine::IsLanguageSupported(&l).unwrap_or(false) {
                return Err(format!(
                    "OCR_LANGUAGE_MISSING: no {tag} OCR in Windows (installed: {}). Add it in Settings > Time & language > Language & region > add the language with Optical character recognition.",
                    ocr_languages().join(", ")
                ));
            }
            OcrEngine::TryCreateFromLanguage(&l).map_err(|e| e.to_string())?
        }
    };
    let mut out = Vec::new();
    // Tiles overlap by 64 px so a line cut by a tile edge is read whole
    // by the neighbour tile; duplicates only cost an extra mask.
    let step = max.saturating_sub(64).max(1);
    let mut top = 0;
    loop {
        let th = max.min(h - top);
        let mut left = 0;
        loop {
            let tw = max.min(w - left);
            let mut bgra = Vec::with_capacity((tw * th * 4) as usize);
            for y in top..top + th {
                let row = ((y * w + left) * 4) as usize;
                for px in rgba[row..row + (tw * 4) as usize].chunks_exact(4) {
                    bgra.extend_from_slice(&[px[2], px[1], px[0], 255]);
                }
            }
            let writer = DataWriter::new().map_err(|e| e.to_string())?;
            writer.WriteBytes(&bgra).map_err(|e| e.to_string())?;
            let buf = writer.DetachBuffer().map_err(|e| e.to_string())?;
            let bmp = SoftwareBitmap::CreateCopyFromBuffer(
                &buf,
                BitmapPixelFormat::Bgra8,
                tw as i32,
                th as i32,
            )
            .map_err(|e| e.to_string())?;
            let res = engine
                .RecognizeAsync(&bmp)
                .map_err(|e| e.to_string())?
                .join()
                .map_err(|e| e.to_string())?;
            for line in res.Lines().map_err(|e| e.to_string())? {
                let mut words = Vec::new();
                for word in line.Words().map_err(|e| e.to_string())? {
                    let r = word.BoundingRect().map_err(|e| e.to_string())?;
                    words.push(OcrWord {
                        text: word.Text().map_err(|e| e.to_string())?.to_string(),
                        rect: BoxF {
                            x: r.X + left as f32,
                            y: r.Y + top as f32,
                            w: r.Width,
                            h: r.Height,
                        },
                    });
                }
                out.push(OcrLine { words });
            }
            if left + tw >= w {
                break;
            }
            left += step;
        }
        if top + th >= h {
            break;
        }
        top += step;
    }
    Ok(out)
}

/// Bounding rectangles (virtual-desktop pixels) of password fields inside
/// a top-level window, via UI Automation `IsPassword`. Capped at 50.
#[allow(unsafe_code, clippy::cast_possible_truncation)]
pub fn password_fields(hwnd: u64) -> Vec<(i32, i32, i32, i32)> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_IsPasswordPropertyId,
    };

    let run = || -> windows::core::Result<Vec<(i32, i32, i32, i32)>> {
        // SAFETY: COM init on this thread (S_FALSE when already done is
        // fine; RPC_E_CHANGED_MODE is ignored because we only need an
        // apartment, not a specific model). CoCreateInstance and the
        // IUIAutomation calls are ordinary COM calls on owned interfaces;
        // the HWND is only used as an opaque identifier by UIA.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let root = uia.ElementFromHandle(HWND(hwnd as usize as *mut _))?;
            let cond =
                uia.CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(true))?;
            let found = root.FindAll(TreeScope_Descendants, &cond)?;
            let n = found.Length()?.min(50);
            let mut out = Vec::new();
            for i in 0..n {
                let el = found.GetElement(i)?;
                let r = el.CurrentBoundingRectangle()?;
                if r.right > r.left && r.bottom > r.top {
                    out.push((r.left, r.top, r.right, r.bottom));
                }
            }
            Ok(out)
        }
    };
    run().unwrap_or_default()
}
