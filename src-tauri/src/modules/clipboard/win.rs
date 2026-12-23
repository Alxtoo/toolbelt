//! Win32 clipboard plumbing: message-only listener window, read/write, focus + Ctrl+V.

use super::Captured;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::Duration;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DragQueryFileW, DROPFILES, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Our listener window. Clipboard writes are opened with it, so the resulting
/// WM_CLIPBOARDUPDATE has us as owner and is ignored (no self-capture).
static HWND_SELF: AtomicIsize = AtomicIsize::new(0);
static ON_CAPTURE: OnceLock<Box<dyn Fn(Captured) + Send + Sync>> = OnceLock::new();

/// CB-3: skip anything flagged by password managers & co.
/// `can_include` is the raw "CanIncludeInClipboardHistory" payload if that format is present.
pub fn excluded_from_history(exclude_present: bool, can_include: Option<&[u8]>) -> bool {
    exclude_present
        || can_include.is_some_and(|b| b.len() < 4 || u32::from_le_bytes([b[0], b[1], b[2], b[3]]) == 0)
}

fn fmt(name: PCWSTR) -> u32 {
    unsafe { RegisterClipboardFormatW(name) }
}

/// Creates the message-only window. It owns our clipboard writes even when capture is off
/// (`listen` false), since SetClipboardData fails on a clipboard opened without an owner.
pub fn start_listener(listen: bool, on_capture: impl Fn(Captured) + Send + Sync + 'static) {
    let _ = ON_CAPTURE.set(Box::new(on_capture));
    std::thread::spawn(move || unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("ToolbeltClipboardListener");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE(0), class, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0,
            Some(HWND_MESSAGE), None, Some(hinst.into()), None,
        ) {
            Ok(h) => h,
            Err(e) => return crate::logln!("clipboard listener window failed: {e}"),
        };
        HWND_SELF.store(hwnd.0 as isize, Ordering::SeqCst);
        // Keep the thread (and so the window) alive even if listening fails: writes still need the owner.
        if listen {
            if let Err(e) = AddClipboardFormatListener(hwnd) {
                crate::logln!("AddClipboardFormatListener failed: {e}");
            }
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // A copy made while another app keeps the clipboard open is read a little later, not lost.
    const RETRY: usize = 1;
    static LEFT: AtomicU32 = AtomicU32::new(0);
    static SEEN: AtomicU32 = AtomicU32::new(0);
    if msg == WM_CLIPBOARDUPDATE || (msg == WM_TIMER && wp.0 == RETRY) {
        let _ = KillTimer(Some(hwnd), RETRY);
        if msg == WM_CLIPBOARDUPDATE {
            LEFT.store(5, Ordering::Relaxed);
        }
        match read(Some(hwnd), &SEEN) {
            Ok(Some(cap)) => {
                if let Some(cb) = ON_CAPTURE.get() {
                    cb(cap);
                }
            }
            Ok(None) => {}
            Err(Busy) if LEFT.fetch_sub(1, Ordering::Relaxed) > 1 => {
                SetTimer(Some(hwnd), RETRY, 200, None);
            }
            Err(Busy) => crate::logln!("clipboard: another app kept it open, a copy was not recorded"),
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// The clipboard, open for this thread; closed on drop. Our own threads take turns: they share the window, which would
/// let them in together just the same.
struct Opened {
    closed: bool,
    _turn: MutexGuard<'static, ()>, // released after the close: fields drop last
}

impl Opened {
    fn close(mut self) -> Result<(), String> {
        self.closed = true;
        unsafe { CloseClipboard() }.map_err(|e| e.to_string())
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        if !self.closed {
            let _ = unsafe { CloseClipboard() };
        }
    }
}

/// Another process may hold the clipboard briefly; retry a few times. Always with our window, never without one: Windows
/// lets two programs that open the clipboard without a window in at the same time, and the second one silently cuts off
/// the first (a copy missing from the history); what is written then would be lost too (`owner`).
fn open() -> Option<Opened> {
    open_while(&|| true)
}

/// `open`, giving up as soon as `live()` turns false (checked before each attempt).
fn open_while(live: &dyn Fn() -> bool) -> Option<Opened> {
    static TURN: Mutex<()> = Mutex::new(());
    let hwnd = owner(HWND_SELF.load(Ordering::SeqCst)).ok()?;
    for _ in 0..10 {
        if !live() {
            return None;
        }
        // Never a blocking lock: emptying the clipboard waits for the listener's thread, which may be here.
        let turn = match TURN.try_lock() {
            Ok(t) => Some(t),
            Err(TryLockError::Poisoned(p)) => Some(p.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        };
        if let Some(turn) = turn {
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                return Some(Opened { closed: false, _turn: turn });
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    None
}

/// Real clipboard, opened only, nothing written: `cargo test -- --ignored only_one_opener`
#[test]
#[ignore]
fn only_one_opener() {
    test_window();
    let mine = open().unwrap();
    let others = std::thread::spawn(|| (unsafe { OpenClipboard(None) }.is_ok(), open().is_some())).join().unwrap();
    assert_eq!(others, (false, false), "neither another program nor another thread of ours");
    mine.close().unwrap();
    assert!(std::thread::spawn(|| open().is_some()).join().unwrap());
}

/// M5 capture caps, checked on the Win32 allocation size and the image header before anything is copied.
pub(super) const MAX_TEXT_BYTES: usize = 16 << 20; // CF_UNICODETEXT / CF_HTML allocation
pub(super) const MAX_IMAGE_BYTES: usize = 192 << 20; // CF_DIB / PNG allocation
pub(super) const MAX_PIXELS: u64 = 40_000_000; // decoded size (RGBA: 160 MB)

fn pixels_ok(w: u64, h: u64) -> bool {
    w > 0 && h > 0 && w * h <= MAX_PIXELS
}

/// A CF_DIB's BITMAPINFOHEADER (first 40 bytes) within the pixel cap (height < 0: top-down).
pub(super) fn dib_ok(head: &[u8]) -> bool {
    let Some(h) = head.get(..12) else { return false };
    let i32_at = |o: usize| i32::from_le_bytes(h[o..o + 4].try_into().unwrap());
    u32::from_le_bytes(h[..4].try_into().unwrap()) >= 40 && pixels_ok(i32_at(4).unsigned_abs().into(), i32_at(8).unsigned_abs().into())
}

/// A PNG's width and height from its IHDR, if it is a PNG within the pixel cap.
pub(super) fn png_dims(head: &[u8]) -> Option<(u32, u32)> {
    let h = head.get(..24)?;
    let be = |o: usize| u32::from_be_bytes(h[o..o + 4].try_into().unwrap());
    let ok = h.starts_with(b"\x89PNG\r\n\x1a\n") && &h[12..16] == b"IHDR" && pixels_ok(be(16).into(), be(20).into());
    ok.then(|| (be(16), be(20)))
}

/// Copies a clipboard allocation of at most `max` bytes whose start passes `head_ok`; nothing is copied otherwise.
unsafe fn global_bytes(h: HANDLE, max: usize, head_ok: fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    let g = HGLOBAL(h.0);
    let size = GlobalSize(g);
    if size > max {
        return None;
    }
    let p = GlobalLock(g) as *const u8;
    if p.is_null() {
        return None;
    }
    let all = std::slice::from_raw_parts(p, size);
    let v = head_ok(&all[..size.min(64)]).then(|| all.to_vec());
    let _ = GlobalUnlock(g);
    v
}

fn any(_: &[u8]) -> bool {
    true
}

unsafe fn get_capped(format: u32, max: usize, head_ok: fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    if IsClipboardFormatAvailable(format).is_err() {
        return None;
    }
    global_bytes(GetClipboardData(format).ok()?, max, head_ok)
}

/// Small formats (flags, markers).
unsafe fn get(format: u32) -> Option<Vec<u8>> {
    get_capped(format, 4096, any)
}

/// The clipboard couldn't be opened: what it holds is unknown.
#[derive(Debug)]
pub(super) struct Busy;

/// What the clipboard holds, if it is something to record. `own`: our window; the clipboard owner is checked while it's
/// open, so a write of ours is never captured. `seen`: the last content read (its sequence number), not read again: a
/// retry can read a newer copy before that copy's own update arrives.
pub(super) fn read(own: Option<HWND>, seen: &AtomicU32) -> Result<Option<Captured>, Busy> {
    let raw = {
        let _open = open().ok_or(Busy)?;
        let now = sequence();
        if now != 0 && now == seen.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let raw = unsafe { read_open(own) };
        if raw.is_some() { // a read that failed is tried again at the next update
            seen.store(sequence(), Ordering::Relaxed); // after: reading can make the other app render its data
        }
        raw
    };
    // Image conversion happens after closing so other apps aren't blocked meanwhile.
    Ok(match raw {
        None => None,
        Some(Raw::Done(c)) => Some(c),
        Some(Raw::Png(png)) => png_dims(&png).map(|(w, h)| Captured::Image { png, w, h }),
        Some(Raw::Dib(dib)) => dib_to_png(&dib).map(|(png, w, h)| Captured::Image { png, w, h }),
    })
}

enum Raw {
    Done(Captured),
    Png(Vec<u8>),
    Dib(Vec<u8>),
}

/// Replaces the real clipboard's content: `cargo test -- --ignored each_copy_is_read_once`
#[test]
#[ignore]
fn each_copy_is_read_once() {
    test_window();
    let (seen, text) = (AtomicU32::new(0), || Captured::Text { text: "TB-TEST once".into(), html: None });
    for _ in 0..2 {
        write(&text()).unwrap(); // the same text again is a new copy
        assert!(matches!(read(None, &seen), Ok(Some(Captured::Text { text, .. })) if text == "TB-TEST once"));
        assert!(matches!(read(None, &seen), Ok(None)));
    }
}

/// CF_HTML ("Version:…StartFragment:…") -> its HTML text, NUL-terminated.
fn cf_html(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// Plain text of a CF_HTML payload for an HTML-only copy: the fragment, tags dropped, common entities decoded.
/// shortcut: no full HTML parser (block elements don't become line breaks); the HTML itself is kept for pasting.
pub(super) fn html_text(cf: &str) -> String {
    let frag = match (cf.find("<!--StartFragment-->"), cf.find("<!--EndFragment-->")) {
        (Some(s), Some(e)) if s + 20 <= e => &cf[s + 20..e],
        _ => cf.find('<').map_or(cf, |i| &cf[i..]),
    };
    let mut out = String::new();
    let mut tag = false;
    for c in frag.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    let out = [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")]
        .iter()
        .fold(out, |s, (from, to)| s.replace(from, to));
    out.trim().to_string()
}

unsafe fn read_open(own: Option<HWND>) -> Option<Raw> {
    if own.is_some() && GetClipboardOwner().ok() == own {
        return None; // our own write (copy, paste, private code): not captured again
    }
    let exclude = IsClipboardFormatAvailable(fmt(w!("ExcludeClipboardContentFromMonitorProcessing"))).is_ok();
    let can_include_fmt = fmt(w!("CanIncludeInClipboardHistory"));
    let can_include = if IsClipboardFormatAvailable(can_include_fmt).is_ok() {
        Some(get(can_include_fmt).unwrap_or_default())
    } else {
        None
    };
    if excluded_from_history(exclude, can_include.as_deref()) {
        return None;
    }

    if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() {
        let h = HDROP(GetClipboardData(CF_HDROP.0 as u32).ok()?.0);
        let n = DragQueryFileW(h, u32::MAX, None);
        let files: Vec<String> = (0..n)
            .map(|i| {
                let mut buf = vec![0u16; DragQueryFileW(h, i, None) as usize + 1];
                let len = DragQueryFileW(h, i, Some(&mut buf)) as usize;
                String::from_utf16_lossy(&buf[..len])
            })
            .collect();
        return (!files.is_empty()).then_some(Raw::Done(Captured::Files(files)));
    }
    let html = || get_capped(fmt(w!("HTML Format")), MAX_TEXT_BYTES, any).map(|b| cf_html(&b));
    if let Some(b) = get_capped(CF_UNICODETEXT.0 as u32, MAX_TEXT_BYTES, any) {
        let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
        let text = String::from_utf16_lossy(&w);
        if !text.is_empty() {
            return Some(Raw::Done(Captured::Text { text, html: html() })); // whitespace-only text is a real copy too
        }
    }
    // An HTML-only producer: its text is derived from the fragment (an image-only fragment falls through).
    if let Some(h) = html() {
        let text = html_text(&h);
        if !text.is_empty() {
            return Some(Raw::Done(Captured::Text { text, html: Some(h) }));
        }
    }
    // PNG first: lossless with alpha, and stored as is (no conversion).
    if let Some(png) = get_capped(fmt(w!("PNG")), MAX_IMAGE_BYTES, |h| png_dims(h).is_some()) {
        return Some(Raw::Png(png));
    }
    if let Some(dib) = get_capped(CF_DIB.0 as u32, MAX_IMAGE_BYTES, dib_ok) {
        return Some(Raw::Dib(dib));
    }
    None
}

/// CF_DIB (BITMAPINFO + pixels) -> PNG, by prepending a BMP file header and letting `image` decode it.
pub(super) fn dib_to_png(dib: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    if dib.len() < 40 {
        return None;
    }
    let u32_at = |o: usize| u32::from_le_bytes(dib[o..o + 4].try_into().unwrap());
    let header = u32_at(0);
    let bits = u16::from_le_bytes([dib[14], dib[15]]) as u32;
    let compression = u32_at(16);
    let clr_used = u32_at(32);
    let masks = if header == 40 && compression == 3 { 12 } else { 0 }; // BI_BITFIELDS
    let palette = if bits <= 8 { (if clr_used > 0 { clr_used } else { 1 << bits }) * 4 } else { clr_used * 4 };
    let offset = 14 + header + masks + palette;
    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&offset.to_le_bytes());
    bmp.extend_from_slice(dib);
    let mut img = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp).ok()?.to_rgba8();
    // 32bpp BI_RGB DIBs usually carry alpha = 0 meaning "unused".
    if img.pixels().all(|p| p[3] == 0) {
        img.pixels_mut().for_each(|p| p[3] = 255);
    }
    let (w, h) = img.dimensions();
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    Some((png, w, h))
}

unsafe fn set(format: u32, bytes: &[u8]) -> Result<(), String> {
    let g = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(|e| e.to_string())?;
    let p = GlobalLock(g) as *mut u8;
    if p.is_null() {
        return Err("GlobalLock failed".into());
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
    let _ = GlobalUnlock(g);
    // On success the system owns the memory.
    SetClipboardData(format, Some(HANDLE(g.0))).map(|_| ()).map_err(|e| e.to_string())
}

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// The formats `write` puts on the clipboard: (format, bytes, required). Built before the clipboard is opened
/// (M5: an image is decoded and re-encoded here, not while every other app is locked out).
pub(super) fn prepare(cap: &Captured) -> Result<Vec<(u32, Vec<u8>, bool)>, String> {
    Ok(match cap {
        Captured::Text { text, html } => {
            let mut v = vec![(CF_UNICODETEXT.0 as u32, utf16z(text), true)];
            if let Some(h) = html {
                v.push((fmt(w!("HTML Format")), [h.as_bytes(), &[0]].concat(), false));
            }
            v
        }
        Captured::Files(files) => {
            let mut b = vec![0u8; std::mem::size_of::<DROPFILES>()];
            let header = b.len() as u32;
            b[0..4].copy_from_slice(&header.to_le_bytes()); // pFiles
            b[16..20].copy_from_slice(&1u32.to_le_bytes()); // fWide
            for f in files {
                b.extend(utf16z(f));
            }
            b.extend([0, 0]);
            vec![(CF_HDROP.0 as u32, b, true)]
        }
        Captured::Image { png, .. } => {
            png_dims(png).ok_or("The image is too large or damaged")?;
            let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
            // shortcut: CF_DIB is 24bpp (alpha dropped); the "PNG" format keeps it for apps that read it.
            let mut bmp = Vec::new();
            img.to_rgb8().write_to(&mut std::io::Cursor::new(&mut bmp), image::ImageFormat::Bmp).map_err(|e| e.to_string())?;
            vec![(CF_DIB.0 as u32, bmp.split_off(14), true), (fmt(w!("PNG")), png.clone(), false)]
        }
    })
}

/// Tags each `write` so its sequence number can be read back after close (see `write`).
const WRITE_TAG: PCWSTR = w!("ToolbeltWriteTag");
static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Returns the clipboard sequence number of this write, or 0 if another write (Toolbelt's own included, a mail code)
/// landed first (H2). CloseClipboard itself bumps the number (Windows adds the synthesized formats then), so it is read
/// after close, in a read-only reopen that also checks this write's tag is still there; a read-only open/close leaves
/// the number unchanged.
pub fn write(cap: &Captured) -> Result<u32, String> {
    let data = prepare(cap)?;
    let tag = WRITES.fetch_add(1, Ordering::SeqCst).to_le_bytes();
    owner(HWND_SELF.load(Ordering::SeqCst))?;
    let opened = open().ok_or("clipboard is busy")?;
    let r = unsafe {
        let _ = EmptyClipboard();
        data.iter().try_for_each(|(f, b, required)| match set(*f, b) {
            Err(e) if *required => Err(e),
            _ => Ok(()),
        })
    };
    let _ = unsafe { set(fmt(WRITE_TAG), &tag) };
    drop(opened);
    r?;
    let Some(_open) = open() else { return Ok(0) };
    Ok(unsafe { (get(fmt(WRITE_TAG)).as_deref() == Some(&tag[..])).then(|| GetClipboardSequenceNumber()).unwrap_or(0) })
}

pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub fn foreground() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// Why a paste was not sent (H2).
#[derive(Debug, PartialEq)]
pub enum PasteBlock {
    /// No window outside Toolbelt was in the foreground when the flyout opened, or this flyout session is over
    /// (dismissed, reopened, or its target already used).
    NoTarget,
    /// The target window didn't come back to the foreground.
    NotFocused,
    /// The clipboard no longer holds the item we wrote (another copy, e.g. a mail code, landed meanwhile).
    ClipboardChanged,
    /// R2-01: the flyout session ended or a newer one opened before the paste got there: no window is touched.
    Superseded,
}

/// Ctrl+V is sent only into the intended window and only while the clipboard still holds our write.
pub fn paste_guard(target: isize, foreground: isize, ours: u32, now: u32) -> Result<(), PasteBlock> {
    if target == 0 {
        Err(PasteBlock::NoTarget)
    } else if foreground != target {
        Err(PasteBlock::NotFocused)
    } else if ours != now {
        Err(PasteBlock::ClipboardChanged)
    } else {
        Ok(())
    }
}

/// MC-5: value of the "keep out of history" formats below (any data for the Exclude one, DWORD 0 for the others).
pub const PRIVATE_VALUE: [u8; 4] = 0u32.to_le_bytes();

/// Owner window for writes. Without one EmptyClipboard succeeds but SetClipboardData fails,
/// which would lose the user's clipboard while reporting nothing useful.
pub(super) fn owner(raw: isize) -> Result<HWND, String> {
    if raw == 0 {
        return Err("clipboard window not ready".into());
    }
    Ok(HWND(raw as *mut _))
}

/// Private registered format holding a random per-write nonce: identifies our write at expiry.
const MARKER: PCWSTR = w!("ToolbeltPrivateMarker");
pub type Nonce = [u8; 16];

#[derive(Clone, Copy, Default)]
pub struct PrivateWrite {
    nonce: Nonce,
    seen: Seen,
}

/// What the reopen right after a private write found.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
enum Seen {
    /// Our write, under this clipboard sequence number.
    Ours(u32),
    /// Another write had already replaced it.
    Replaced,
    /// The clipboard couldn't be reopened: the write may still be there, so its random nonce alone decides later.
    #[default]
    Unverified,
}

struct PrivateClipboard {
    stopped: bool,
    latest: Option<PrivateWrite>,
}
// Serializes private writes with exit/installer cleanup; queued mail effects cannot write afterwards.
static PRIVATE_CLIPBOARD: Mutex<PrivateClipboard> = Mutex::new(PrivateClipboard { stopped: false, latest: None });

pub fn shutdown_private() -> Result<(), String> {
    let mut state = PRIVATE_CLIPBOARD.lock().unwrap();
    state.stopped = true;
    if let Some(write) = state.latest {
        clear_if_ours(&write)?;
        state.latest = None;
    }
    Ok(())
}

pub fn resume_private() {
    PRIVATE_CLIPBOARD.lock().unwrap().stopped = false;
}

/// MC5-01: a newer private write replaced `write` (it wrote over it, so this one's expiry clear is moot).
pub fn superseded(write: &PrivateWrite) -> bool {
    PRIVATE_CLIPBOARD.lock().unwrap().latest.is_some_and(|l| l.nonce != write.nonce)
}

fn owns_write(marker: Option<&[u8]>, sequence: u32, write: &PrivateWrite) -> bool {
    let same = match write.seen {
        Seen::Ours(s) => s == sequence,
        Seen::Replaced => false,
        Seen::Unverified => true,
    };
    same && is_ours(marker, &write.nonce)
}

/// Runs `look` (None: the clipboard is busy) until it answers, for about a second in all with `open`'s own retries.
fn verify(mut look: impl FnMut() -> Option<Seen>, pause: Duration) -> Seen {
    for i in 0..5 {
        if i > 0 {
            std::thread::sleep(pause);
        }
        if let Some(seen) = look() {
            return seen;
        }
    }
    Seen::Unverified
}

/// F5: a write whose reopen failed is still ours to clear, by its nonce; a verified one also needs its sequence.
#[test]
fn unverified_private_write_is_still_cleared() {
    let nonce = [7; 16];
    let busy = PrivateWrite { nonce, seen: verify(|| None, Duration::ZERO) };
    assert_eq!(busy.seen, Seen::Unverified);
    assert!(owns_write(Some(&nonce), 42, &busy), "still on the clipboard: cleared at expiry and at exit");
    assert!(!owns_write(Some(&[8; 16]), 42, &busy), "a newer code");
    assert!(!owns_write(None, 42, &busy), "the user's later copy");
    let mut answers = [None, None, Some(Seen::Ours(42))].into_iter();
    assert_eq!(verify(|| answers.next().unwrap(), Duration::ZERO), Seen::Ours(42), "retried while busy");
    assert!(!owns_write(Some(&nonce), 0, &PrivateWrite { nonce, seen: Seen::Replaced }));
}

#[test]
fn private_clear_requires_nonce_and_sequence() {
    let write = PrivateWrite { nonce: [7; 16], seen: Seen::Ours(42) };
    assert!(owns_write(Some(&write.nonce), 42, &write));
    assert!(!owns_write(Some(&write.nonce), 43, &write), "a restored marker is not our write");
    assert!(!owns_write(Some(&[8; 16]), 42, &write));
    assert!(!owns_write(None, 42, &write));
}

#[test]
fn newer_private_write_supersedes() {
    let (a, b) = (PrivateWrite { nonce: [1; 16], seen: Seen::Ours(1) }, PrivateWrite { nonce: [2; 16], seen: Seen::Ours(2) });
    let old = std::mem::replace(&mut PRIVATE_CLIPBOARD.lock().unwrap().latest, Some(b));
    let (sa, sb) = (superseded(&a), superseded(&b));
    PRIVATE_CLIPBOARD.lock().unwrap().latest = None;
    let none = superseded(&a);
    PRIVATE_CLIPBOARD.lock().unwrap().latest = old;
    assert!(sa && !sb && !none);
}

/// True if the marker payload read from the clipboard is `nonce` (GlobalSize may round the block up).
pub(super) fn is_ours(marker: Option<&[u8]>, nonce: &Nonce) -> bool {
    marker.is_some_and(|m| m.get(..nonce.len()) == Some(&nonce[..]))
}

/// Puts text that no clipboard history may keep (verification codes): Toolbelt's own skips it (CB-3,
/// `excluded_from_history`), Windows skips it for Win+V and cloud sync. Flags go first, so a failure
/// leaves the clipboard empty rather than holding an unflagged code. Returns what `clear_if_ours` needs
/// to recognize this write. Nothing is written once `live()` is false or shutdown has begun.
pub fn write_private(text: &str, live: &dyn Fn() -> bool) -> Result<PrivateWrite, String> {
    let mut state = PRIVATE_CLIPBOARD.lock().unwrap();
    if state.stopped {
        return Err("Toolbelt is exiting".into());
    }
    use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut nonce: Nonce = [0; 16];
    unsafe { BCryptGenRandom(None, &mut nonce, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().map_err(|e| e.to_string())?;
    owner(HWND_SELF.load(Ordering::SeqCst))?;
    let opened = open_while(live).ok_or_else(|| if live() { "clipboard is busy" } else { "cancelled" })?;
    // Checked again while the clipboard is open: a forget that landed during the last attempt wins.
    if !live() {
        return Err("cancelled".into());
    }
    let r = unsafe {
        EmptyClipboard()
            .map_err(|e| e.to_string())
            .and_then(|_| set(fmt(w!("ExcludeClipboardContentFromMonitorProcessing")), &PRIVATE_VALUE))
            .and_then(|_| set(fmt(w!("CanIncludeInClipboardHistory")), &PRIVATE_VALUE))
            .and_then(|_| set(fmt(w!("CanUploadToCloudClipboard")), &PRIVATE_VALUE))
            .and_then(|_| set(fmt(MARKER), &nonce))
            .and_then(|_| set(CF_UNICODETEXT.0 as u32, &utf16z(text)))
    };
    r.and(opened.close())?;
    // CloseClipboard bumps the sequence (Windows adds the synthesized formats then), so it's read in a read-only reopen
    // that also checks our nonce is still there: a later writer cannot be mistaken for this write.
    let look = || {
        open().map(|_open| {
            let ours = is_ours(unsafe { get(fmt(MARKER)) }.as_deref(), &nonce);
            if ours { Seen::Ours(unsafe { GetClipboardSequenceNumber() }) } else { Seen::Replaced }
        })
    };
    let write = PrivateWrite { nonce, seen: verify(look, Duration::from_millis(50)) };
    state.latest = Some(write);
    Ok(write)
}

/// MC-5 expiry: empties the clipboard only if it still holds our write (same nonce and, once verified, sequence), so a
/// later copy by the user is never wiped. Blocking (up to ~2 s if the clipboard is busy): call it off
/// the UI thread. Ok(true) if it was cleared; Err if busy (the caller reschedules).
pub fn clear_if_ours(write: &PrivateWrite) -> Result<bool, String> {
    owner(HWND_SELF.load(Ordering::SeqCst))?;
    for _ in 0..5 {
        if let Some(opened) = open() {
            // Checked while the clipboard is open: nobody can write in between.
            let r = unsafe {
                if owns_write(get(fmt(MARKER)).as_deref(), GetClipboardSequenceNumber(), write) {
                    EmptyClipboard().map(|_| true).map_err(|e| e.to_string())
                } else {
                    Ok(false)
                }
            };
            let closed = opened.close();
            return r.and_then(|v| closed.map(|_| v));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err("clipboard is busy".into())
}

#[cfg(test)]
pub(super) fn test_window() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| start_listener(false, |_| {}));
    while HWND_SELF.load(Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
pub(super) fn read_text() -> Option<String> {
    let b = {
        let _open = open()?;
        unsafe { get_capped(CF_UNICODETEXT.0 as u32, MAX_TEXT_BYTES, any) }
    };
    let w: Vec<u16> = b?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    Some(String::from_utf16_lossy(&w))
}

pub fn focus(hwnd: isize) {
    let _ = unsafe { SetForegroundWindow(HWND(hwnd as *mut _)) };
}

/// The keys of a paste, `(key, released)`. A Shift still held (Shift+Enter, CB-11) is released first: the window would
/// otherwise get Ctrl+Shift+V, another command in many apps.
fn paste_keys(held: impl Fn(VIRTUAL_KEY) -> bool) -> Vec<(VIRTUAL_KEY, bool)> {
    let shifts = [VK_LSHIFT, VK_RSHIFT].into_iter().filter(|&k| held(k)).map(|k| (k, true));
    shifts.chain([(VK_CONTROL, false), (VK_V, false), (VK_V, true), (VK_CONTROL, true)]).collect()
}

#[test]
fn paste_releases_a_held_shift() {
    let v = [(VK_CONTROL, false), (VK_V, false), (VK_V, true), (VK_CONTROL, true)];
    assert_eq!(paste_keys(|_| false), v);
    assert_eq!(paste_keys(|k| k == VK_RSHIFT), [&[(VK_RSHIFT, true)], &v[..]].concat());
}

pub fn send_ctrl_v() {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() },
        },
    };
    let held = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) } < 0;
    let inputs: Vec<INPUT> = paste_keys(held).into_iter().map(|(k, up)| key(k, up)).collect();
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
}
