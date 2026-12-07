//! Screen overlay shared by OCR and the color picker (M5). Captures the monitor under the cursor with
//! GDI, shows it frozen in a topmost popup that exactly covers that monitor (per-monitor DPI aware, so
//! all coordinates are physical pixels) and returns what the user picked. The capture is kept in memory
//! only and freed when the overlay closes. `Esc`, right-click or switching away cancels.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;
use tauri::{AppHandle, Manager};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    /// Drag a rectangle (OCR).
    Area,
    /// Click a pixel, with a magnifier loupe (color picker).
    Point,
}

pub enum Picked {
    /// Top-down BGRA crop, alpha 255.
    Area { w: i32, h: i32, px: Vec<u8> },
    Color(u8, u8, u8),
}

/// Rectangle in capture pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

// ---------- pure geometry ----------

/// The rectangle spanned by a drag from `a` to `b` (both pixels included), clipped to the w x h capture.
pub fn drag_area(a: (i32, i32), b: (i32, i32), w: i32, h: i32) -> Area {
    let (x0, x1) = (a.0.min(b.0).clamp(0, w), (a.0.max(b.0) + 1).clamp(0, w));
    let (y0, y1) = (a.1.min(b.1).clamp(0, h), (a.1.max(b.1) + 1).clamp(0, h));
    Area { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

/// Top-left of a `size` box shown `gap` px below-right of the cursor, flipped to the other side near the
/// right/bottom edge of the `screen`, and kept on screen.
pub fn loupe_origin(cur: (i32, i32), size: (i32, i32), screen: (i32, i32), gap: i32) -> (i32, i32) {
    let place = |c: i32, s: i32, max: i32| {
        let p = if c + gap + s <= max { c + gap } else { c - gap - s };
        p.clamp(0, (max - s).max(0))
    };
    (place(cur.0, size.0, screen.0), place(cur.1, size.1, screen.1))
}

/// Logical px (96 DPI) -> physical px at `dpi`.
pub fn px(v: i32, dpi: u32) -> i32 {
    v * dpi as i32 / 96
}

pub fn hex(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

// ---------- overlay ----------

static BUSY: AtomicBool = AtomicBool::new(false);
const CLASS: windows::core::PCWSTR = w!("ToolbeltOverlay");
const CELLS: i32 = 11; // loupe: CELLS x CELLS source pixels, the middle one is picked

/// GDI state of the open overlay (one at a time, on its own thread).
struct Overlay {
    mode: Mode,
    w: i32,
    h: i32,
    dpi: u32,
    /// Capture as a DIB section (top-down BGRA) selected into `shot`.
    shot: Dc,
    bits: *const u8,
    /// Darkened copy (Area mode) and the back buffer.
    dim: Option<Dc>,
    back: Dc,
    font: HFONT,
    drag: Option<(i32, i32)>,
    cur: (i32, i32),
    result: Option<Picked>,
}

/// A memory DC with its bitmap selected in; frees both on drop.
struct Dc {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
}

impl Dc {
    unsafe fn new(dc: HDC, bmp: HBITMAP) -> Self {
        let old = SelectObject(dc, bmp.into());
        Self { dc, bmp, old }
    }
}

impl Drop for Dc {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font.into());
        }
    }
}

thread_local! {
    static OV: RefCell<Option<Overlay>> = const { RefCell::new(None) };
}

impl Overlay {
    fn pixel(&self, x: i32, y: i32) -> (u8, u8, u8) {
        let i = ((y.clamp(0, self.h - 1) * self.w + x.clamp(0, self.w - 1)) * 4) as usize;
        let p = unsafe { std::slice::from_raw_parts(self.bits.add(i), 3) };
        (p[2], p[1], p[0])
    }

    fn crop(&self, a: Area) -> Picked {
        let all = unsafe { std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize) };
        let mut px = Vec::with_capacity((a.w * a.h * 4) as usize);
        for y in a.y..a.y + a.h {
            let row = ((y * self.w + a.x) * 4) as usize;
            px.extend_from_slice(&all[row..row + (a.w * 4) as usize]);
        }
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255); // GDI leaves alpha undefined
        Picked::Area { w: a.w, h: a.h, px }
    }

    /// Loupe box (magnified pixels + hex label) for the current cursor.
    fn loupe(&self) -> (RECT, i32, i32) {
        let cell = px(10, self.dpi).max(6);
        let size = CELLS * cell;
        let label = px(26, self.dpi);
        let (x, y) = loupe_origin(self.cur, (size, size + label), (self.w, self.h), px(20, self.dpi));
        (RECT { left: x, top: y, right: x + size, bottom: y + size + label }, cell, label)
    }

    /// Bounding box of what is drawn over the capture, to invalidate just that.
    fn overlay_rect(&self) -> Option<RECT> {
        match self.mode {
            Mode::Point => Some(self.loupe().0),
            Mode::Area => self.drag.map(|s| {
                let a = drag_area(s, self.cur, self.w, self.h);
                let b = px(2, self.dpi);
                RECT { left: a.x - b, top: a.y - b, right: a.x + a.w + b, bottom: a.y + a.h + b }
            }),
        }
    }

    unsafe fn paint(&self, hdc: HDC, dirty: RECT) {
        let back = self.back.dc;
        let (dx, dy, dw, dh) = (dirty.left, dirty.top, dirty.right - dirty.left, dirty.bottom - dirty.top);
        let base = self.dim.as_ref().unwrap_or(&self.shot).dc;
        let _ = BitBlt(back, dx, dy, dw, dh, Some(base), dx, dy, SRCCOPY);
        match self.mode {
            Mode::Area => {
                if let Some(s) = self.drag {
                    let a = drag_area(s, self.cur, self.w, self.h);
                    let _ = BitBlt(back, a.x, a.y, a.w, a.h, Some(self.shot.dc), a.x, a.y, SRCCOPY);
                    let b = px(1, self.dpi).max(1);
                    let r = RECT { left: a.x - b, top: a.y - b, right: a.x + a.w + b, bottom: a.y + a.h + b };
                    frame(back, r, b, rgb(0x4c, 0x8d, 0xff));
                }
            }
            Mode::Point => self.paint_loupe(back),
        }
        let _ = BitBlt(hdc, dx, dy, dw, dh, Some(back), dx, dy, SRCCOPY);
    }

    unsafe fn paint_loupe(&self, dc: HDC) {
        let (r, cell, label) = self.loupe();
        let size = CELLS * cell;
        fill(dc, RECT { bottom: r.top + size, ..r }, rgb(0, 0, 0));
        // Magnify the in-bounds part of the source square (no StretchBlt from outside the bitmap).
        let (sx, sy) = (self.cur.0 - CELLS / 2, self.cur.1 - CELLS / 2);
        let (x0, y0, x1, y1) = (sx.max(0), sy.max(0), (sx + CELLS).min(self.w), (sy + CELLS).min(self.h));
        if x1 > x0 && y1 > y0 {
            SetStretchBltMode(dc, COLORONCOLOR);
            let _ = StretchBlt(dc, r.left + (x0 - sx) * cell, r.top + (y0 - sy) * cell, (x1 - x0) * cell, (y1 - y0) * cell,
                Some(self.shot.dc), x0, y0, x1 - x0, y1 - y0, SRCCOPY);
        }
        let mid = RECT { left: r.left + CELLS / 2 * cell, top: r.top + CELLS / 2 * cell, right: 0, bottom: 0 };
        let mid = RECT { right: mid.left + cell, bottom: mid.top + cell, ..mid };
        frame(dc, mid, 1, rgb(0, 0, 0));
        frame(dc, RECT { left: mid.left - 1, top: mid.top - 1, right: mid.right + 1, bottom: mid.bottom + 1 }, 1, rgb(255, 255, 255));
        // Label: swatch + hex on the panel color.
        let (cr, cg, cb) = self.pixel(self.cur.0, self.cur.1);
        let lr = RECT { top: r.top + size, ..r };
        fill(dc, lr, rgb(0x17, 0x18, 0x1d));
        let pad = (label - px(12, self.dpi)) / 2;
        let sw = RECT { left: lr.left + pad + px(2, self.dpi), top: lr.top + pad, right: lr.left + pad + px(14, self.dpi), bottom: lr.bottom - pad };
        fill(dc, sw, rgb(cr, cg, cb));
        frame(dc, sw, 1, rgb(0x8b, 0x90, 0x9b));
        let old = SelectObject(dc, self.font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, rgb(0xe6, 0xe8, 0xec));
        let mut text: Vec<u16> = hex(cr, cg, cb).encode_utf16().collect();
        let mut tr = RECT { left: sw.right, ..lr };
        DrawTextW(dc, &mut text, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        SelectObject(dc, old);
        frame(dc, r, 1, rgb(0x8b, 0x90, 0x9b));
    }
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

unsafe fn fill(dc: HDC, r: RECT, c: COLORREF) {
    let br = CreateSolidBrush(c);
    FillRect(dc, &r, br);
    let _ = DeleteObject(br.into());
}

/// A `t` px wide frame inside `r`.
unsafe fn frame(dc: HDC, r: RECT, t: i32, c: COLORREF) {
    for (l, tp, rt, b) in [(r.left, r.top, r.right, r.top + t), (r.left, r.bottom - t, r.right, r.bottom),
        (r.left, r.top, r.left + t, r.bottom), (r.right - t, r.top, r.right, r.bottom)] {
        fill(dc, RECT { left: l, top: tp, right: rt, bottom: b }, c);
    }
}

fn lparam_pt(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

unsafe fn close(hwnd: HWND) {
    // Posted, so it never re-enters the window procedure while OV is borrowed.
    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
}

unsafe fn invalidate(hwnd: HWND, r: Option<RECT>) {
    if let Some(r) = r {
        let _ = InvalidateRect(Some(hwnd), Some(&r), false);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let with = |f: &mut dyn FnMut(&mut Overlay)| OV.with_borrow_mut(|o| o.as_mut().map(|o| f(o)));
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            OV.with_borrow(|o| o.as_ref().map(|o| o.paint(hdc, ps.rcPaint)));
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            with(&mut |o| {
                let old = o.overlay_rect();
                o.cur = lparam_pt(lp);
                invalidate(hwnd, old);
                invalidate(hwnd, o.overlay_rect());
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let p = lparam_pt(lp);
            with(&mut |o| match o.mode {
                Mode::Area => o.drag = Some(p),
                Mode::Point => {
                    let (r, g, b) = o.pixel(p.0, p.1);
                    o.result = Some(Picked::Color(r, g, b));
                    close(hwnd);
                }
            });
            SetCapture(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            with(&mut |o| {
                if let Some(s) = o.drag.take() {
                    let a = drag_area(s, lparam_pt(lp), o.w, o.h);
                    if a.w >= 4 && a.h >= 4 {
                        o.result = Some(o.crop(a));
                        close(hwnd);
                    } else {
                        let _ = InvalidateRect(Some(hwnd), None, false); // a plain click: start over
                    }
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            close(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => {
            close(hwnd);
            LRESULT(0)
        }
        WM_ACTIVATE if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE => {
            close(hwnd); // switched away (Alt+Tab, Win key): don't leave a frozen screen behind
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Captures the monitor under the cursor and runs the overlay until the user picks or cancels.
/// Blocks the calling thread (its own message loop). Returns None if cancelled or already open.
fn run(mode: Mode) -> Option<Picked> {
    if BUSY.swap(true, Ordering::SeqCst) {
        return None;
    }
    let r = unsafe { run_inner(mode) };
    BUSY.store(false, Ordering::SeqCst);
    r.unwrap_or_else(|e| {
        crate::logln!("overlay: {e}");
        None
    })
}

unsafe fn run_inner(mode: Mode) -> windows::core::Result<Option<Picked>> {
    // Physical coordinates for the cursor, monitor rect and window, whatever the scale.
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let mut cur = POINT::default();
    GetCursorPos(&mut cur)?;
    let mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(mon, &mut mi).as_bool() {
        return Err(windows::core::Error::from_win32());
    }
    let m = mi.rcMonitor;
    let (w, h) = (m.right - m.left, m.bottom - m.top);
    let (mut dpi, mut _dy) = (96, 96);
    let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut _dy);

    let screen = GetDC(None);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let dib = CreateDIBSection(Some(screen), &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
    let dib = match dib {
        Ok(b) => b,
        Err(e) => {
            ReleaseDC(None, screen);
            return Err(e);
        }
    };
    let shot = Dc::new(CreateCompatibleDC(Some(screen)), dib);
    let captured = BitBlt(shot.dc, 0, 0, w, h, Some(screen), m.left, m.top, SRCCOPY | CAPTUREBLT);
    let back = Dc::new(CreateCompatibleDC(Some(screen)), CreateCompatibleBitmap(screen, w, h));
    let dim = (mode == Mode::Area).then(|| {
        // Capture darkened by blending a black pixel over it.
        let d = Dc::new(CreateCompatibleDC(Some(screen)), CreateCompatibleBitmap(screen, w, h));
        let black = Dc::new(CreateCompatibleDC(Some(screen)), CreateCompatibleBitmap(screen, 1, 1));
        let _ = BitBlt(d.dc, 0, 0, w, h, Some(shot.dc), 0, 0, SRCCOPY);
        fill(black.dc, RECT { left: 0, top: 0, right: 1, bottom: 1 }, rgb(0, 0, 0));
        let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 120, AlphaFormat: 0 };
        let _ = AlphaBlend(d.dc, 0, 0, w, h, black.dc, 0, 0, 1, 1, bf);
        d
    });
    ReleaseDC(None, screen);
    captured?;
    let _ = GdiFlush(); // the DIB bits are read directly below
    let font = CreateFontW(-px(14, dpi), 0, 0, 0, FW_SEMIBOLD.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
    let local = (cur.x - m.left, cur.y - m.top);
    OV.set(Some(Overlay { mode, w, h, dpi, shot, bits: bits as *const u8, dim, back, font, drag: None, cur: local, result: None }));

    let hinst = GetModuleHandleW(None)?;
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
    let hwnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, CLASS, w!("Toolbelt overlay"), WS_POPUP,
        m.left, m.top, w, h, None, None, Some(hinst.into()), None);
    let hwnd = match hwnd {
        Ok(h) => h,
        Err(e) => {
            OV.set(None);
            return Err(e);
        }
    };
    let _ = ShowWindow(hwnd, SW_SHOW);
    // shortcut: Windows may refuse foreground when Toolbelt didn't get the last input (e.g. started
    // programmatically); Esc then needs a click first. Add an AttachThreadInput fallback if that shows up in use.
    let _ = SetForegroundWindow(hwnd);
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    // Dropping the overlay frees the capture.
    Ok(OV.take().and_then(|mut o| o.result.take()))
}

/// Opens the overlay on a background thread and hands the pick to `done` (not called on cancel).
pub fn start(app: &AppHandle, mode: Mode, done: impl FnOnce(&AppHandle, Picked) + Send + 'static) {
    let app = app.clone();
    std::thread::spawn(move || {
        // Started from the flyout: get it out of the capture first.
        if app.get_webview_window("flyout").is_some_and(|f| f.is_visible().unwrap_or(false)) {
            crate::hide_flyout_now(&app);
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        if let Some(p) = run(mode) {
            done(&app, p);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_area_normalizes_and_clips() {
        let a = Area { x: 10, y: 20, w: 31, h: 11 };
        assert_eq!(drag_area((10, 20), (40, 30), 100, 100), a, "both end pixels included");
        assert_eq!(drag_area((40, 30), (10, 20), 100, 100), a, "any drag direction");
        assert_eq!(drag_area((-5, -5), (200, 50), 100, 80), Area { x: 0, y: 0, w: 100, h: 51 }, "clipped to the capture");
        assert_eq!(drag_area((7, 7), (7, 7), 100, 100), Area { x: 7, y: 7, w: 1, h: 1 });
    }

    #[test]
    fn loupe_flips_at_edges() {
        let (s, scr, gap) = ((110, 136), (1920, 1080), 20);
        assert_eq!(loupe_origin((100, 100), s, scr, gap), (120, 120), "below-right by default");
        assert_eq!(loupe_origin((1900, 100), s, scr, gap), (1770, 120), "flips left at the right edge");
        assert_eq!(loupe_origin((100, 1070), s, scr, gap), (120, 914), "flips up at the bottom edge");
        assert_eq!(loupe_origin((50, 1070), (110, 1100), scr, gap), (70, 0), "taller than the room left: kept on screen");
    }

    #[test]
    fn dpi_and_hex() {
        assert_eq!((px(10, 96), px(10, 144), px(10, 192), px(14, 120)), (10, 15, 20, 17));
        assert_eq!(hex(0x1a, 0x2b, 0x3c), "#1A2B3C");
        assert_eq!(hex(0, 0, 0), "#000000");
        assert_eq!(hex(255, 255, 255), "#FFFFFF");
    }
}
