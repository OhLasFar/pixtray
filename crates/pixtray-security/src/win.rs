//! Windows sources for S3: local OCR (`Windows.Media.Ocr`, no network)
//! and UI Automation password fields.

use crate::redact::{BoxF, OcrLine, OcrWord};

/// Recognise text in an RGBA image with the user's OCR languages. Images
/// wider or taller than the engine's limit are processed in tiles, and a
/// small side under [`crate::scale::OCR_SMALL_SIDE`] is magnified first:
/// the engine reads ~11 px text poorly (issue #67). Coordinates are in
/// input pixels either way.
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
/// Images under [`crate::scale::OCR_SMALL_SIDE`] on a side are magnified
/// first; returned boxes stay in input pixels.
#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub fn ocr_lang(rgba: &[u8], w: u32, h: u32, lang: Option<&str>) -> Result<Vec<OcrLine>, String> {
    // #67: the engine misses the ~11 px text of small regions, so grow
    // them first (and stay above its 40 px floor), then map boxes back.
    let f = crate::scale::ocr_scale_factor(w, h);
    let up = if f > 1.0 {
        crate::scale::upscale_rgba(rgba, w, h, f)
    } else {
        None
    };
    let (buf, w, h) = up
        .as_ref()
        .map_or((rgba, w, h), |(u, w2, h2)| (u.as_slice(), *w2, *h2));
    let mut lines = ocr_tiles(buf, w, h, lang)?;
    if up.is_some() {
        for line in &mut lines {
            for word in &mut line.words {
                let r = &mut word.rect;
                *r = BoxF {
                    x: r.x / f,
                    y: r.y / f,
                    w: r.w / f,
                    h: r.h / f,
                };
            }
        }
    }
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

/// One UI Automation element (C6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiElement {
    /// Accessible name.
    pub name: String,
    /// `AutomationId` (stable across runs in most apps).
    pub automation_id: String,
    /// Control type (`Button`, `Edit`...).
    pub control_type: String,
    /// Screen bounds `left, top, right, bottom` (physical px).
    pub bounds: (i32, i32, i32, i32),
    /// Scrolled or hidden out of view.
    pub offscreen: bool,
    /// Accepts input.
    pub enabled: bool,
    /// Depth under the window (1 = direct child).
    pub depth: u32,
}

/// UIA control type id to its name.
#[must_use]
pub fn control_type_name(id: i32) -> &'static str {
    const NAMES: [&str; 41] = [
        "Button",
        "Calendar",
        "CheckBox",
        "ComboBox",
        "Edit",
        "Hyperlink",
        "Image",
        "ListItem",
        "List",
        "Menu",
        "MenuBar",
        "MenuItem",
        "ProgressBar",
        "RadioButton",
        "ScrollBar",
        "Slider",
        "Spinner",
        "StatusBar",
        "Tab",
        "TabItem",
        "Text",
        "ToolBar",
        "ToolTip",
        "Tree",
        "TreeItem",
        "Custom",
        "Group",
        "Thumb",
        "DataGrid",
        "DataItem",
        "Document",
        "SplitButton",
        "Window",
        "Pane",
        "Header",
        "HeaderItem",
        "Table",
        "TitleBar",
        "Separator",
        "SemanticZoom",
        "AppBar",
    ];
    usize::try_from(id - 50_000)
        .ok()
        .and_then(|i| NAMES.get(i).copied())
        .unwrap_or("Unknown")
}

/// Elements of a top-level window, breadth first through the control
/// view, at most `max_depth` levels and `max_count` elements (browsers
/// have huge trees). Properties come from one cache request per level.
#[allow(unsafe_code, clippy::cast_possible_truncation)]
pub fn ui_elements(hwnd: u64, max_depth: u32, max_count: usize) -> Result<Vec<UiElement>, String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, TreeScope_Children,
        UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId,
        UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId, UIA_NamePropertyId,
    };

    // SAFETY: COM init on this thread (an existing apartment is fine);
    // the UIA calls are ordinary COM calls on owned interfaces and the
    // HWND is only an identifier for UIA.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| e.to_string())?;
        let cache = uia.CreateCacheRequest().map_err(|e| e.to_string())?;
        for p in [
            UIA_NamePropertyId,
            UIA_AutomationIdPropertyId,
            UIA_ControlTypePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_IsOffscreenPropertyId,
            UIA_IsEnabledPropertyId,
        ] {
            cache.AddProperty(p).map_err(|e| e.to_string())?;
        }
        let cond = uia.ControlViewCondition().map_err(|e| e.to_string())?;
        let root = uia
            .ElementFromHandle(HWND(hwnd as usize as *mut _))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        let mut level: Vec<IUIAutomationElement> = vec![root];
        for depth in 1..=max_depth {
            let mut next = Vec::new();
            for parent in &level {
                let Ok(kids) = parent.FindAllBuildCache(TreeScope_Children, &cond, &cache) else {
                    continue;
                };
                let n = kids.Length().unwrap_or(0);
                for i in 0..n {
                    let Ok(el) = kids.GetElement(i) else { continue };
                    let r = el.CachedBoundingRectangle().unwrap_or_default();
                    out.push(UiElement {
                        name: el.CachedName().map(|s| s.to_string()).unwrap_or_default(),
                        automation_id: el
                            .CachedAutomationId()
                            .map(|s| s.to_string())
                            .unwrap_or_default(),
                        control_type: control_type_name(
                            el.CachedControlType().map(|c| c.0).unwrap_or(0),
                        )
                        .to_string(),
                        bounds: (r.left, r.top, r.right, r.bottom),
                        offscreen: el
                            .CachedIsOffscreen()
                            .is_ok_and(windows::core::BOOL::as_bool),
                        enabled: el.CachedIsEnabled().is_ok_and(windows::core::BOOL::as_bool),
                        depth,
                    });
                    if out.len() >= max_count {
                        return Ok(out);
                    }
                    next.push(el);
                }
            }
            if next.is_empty() {
                break;
            }
            level = next;
        }
        Ok(out)
    }
}

/// First element under a window with this `AutomationId` (C6 fast path:
/// one UIA query instead of walking the tree).
#[allow(unsafe_code, clippy::cast_possible_truncation)]
pub fn find_by_automation_id(hwnd: u64, automation_id: &str) -> Result<Option<UiElement>, String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_AutomationIdPropertyId,
        UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId, UIA_IsEnabledPropertyId,
        UIA_IsOffscreenPropertyId, UIA_NamePropertyId,
    };
    // SAFETY: as in `ui_elements`.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| e.to_string())?;
        let cache = uia.CreateCacheRequest().map_err(|e| e.to_string())?;
        for p in [
            UIA_NamePropertyId,
            UIA_AutomationIdPropertyId,
            UIA_ControlTypePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_IsOffscreenPropertyId,
            UIA_IsEnabledPropertyId,
        ] {
            cache.AddProperty(p).map_err(|e| e.to_string())?;
        }
        let root = uia
            .ElementFromHandle(HWND(hwnd as usize as *mut _))
            .map_err(|e| e.to_string())?;
        let cond = uia
            .CreatePropertyCondition(
                UIA_AutomationIdPropertyId,
                &VARIANT::from(windows::core::BSTR::from(automation_id)),
            )
            .map_err(|e| e.to_string())?;
        let Ok(el) = root.FindFirstBuildCache(TreeScope_Descendants, &cond, &cache) else {
            return Ok(None);
        };
        let r = el.CachedBoundingRectangle().unwrap_or_default();
        Ok(Some(UiElement {
            name: el.CachedName().map(|s| s.to_string()).unwrap_or_default(),
            automation_id: automation_id.to_string(),
            control_type: control_type_name(el.CachedControlType().map(|c| c.0).unwrap_or(0))
                .to_string(),
            bounds: (r.left, r.top, r.right, r.bottom),
            offscreen: el
                .CachedIsOffscreen()
                .is_ok_and(windows::core::BOOL::as_bool),
            enabled: el.CachedIsEnabled().is_ok_and(windows::core::BOOL::as_bool),
            depth: 0,
        }))
    }
}
