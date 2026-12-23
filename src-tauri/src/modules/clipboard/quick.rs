//! CB-8: the recent copies in a small menu at the mouse (window `quick`). It never takes the focus, so the app being
//! typed in keeps its caret: hovering a row copies it, the user presses Ctrl+V themselves. Shown and hidden with Win32
//! only: tao's own show may activate the window, and its cached visible flag would go stale if the two were mixed.

use super::{clip, copy_turn, e, field_str, snippets, to_write, win, Clip, R, CLIP_ROWS};
use crate::Db;
use rusqlite::Connection;
use serde::Serialize;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, State};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_V};
use windows::Win32::UI::WindowsAndMessaging::*;

const MAX_ROWS: u32 = 10;
const MAX_SNIPPETS: u32 = 8;
// Logical px, as in Quick.svelte.
const WIDTH: f64 = 300.0;
const ROW: f64 = 28.0;
const DIVIDER: f64 = 9.0; // between the copies and the snippets: a 1 px line, 4 px around it
const FRAME: f64 = 10.0; // padding 4 + border 1, on both sides
const OVERLAP: f64 = 4.0; // the pointer sits this far inside the menu: in its padding, over no row
const REACH: f64 = 32.0; // how far the pointer may go from the menu

/// Physical x, y, width, height.
type Rect = (i32, i32, u32, u32);

struct Menu {
    /// Number of the current (or last) opening: an older watcher never closes a newer menu.
    opening: u64,
    open: bool,
    rect: Rect,
    /// How many copies and snippets this opening has room for.
    rows: (u32, u32),
    /// The cursor at opening time, if the menu opened with it over a row.
    over: Option<(i32, i32)>,
    /// Foreground window at opening time.
    previous: isize,
    v_closed_at: Option<Instant>,
}
static MENU: Mutex<Menu> = Mutex::new(Menu { opening: 0, open: false, rect: (0, 0, 0, 0), rows: (MAX_ROWS, MAX_SNIPPETS), over: None, previous: 0, v_closed_at: None });

// ---------- pure decisions ----------

/// Logical height for that many copies (at least the empty state's row) and snippets.
fn height((clips, snippets): (u32, u32)) -> f64 {
    let divider = if snippets > 0 { DIVIDER } else { 0.0 };
    (clips.max(1) + snippets) as f64 * ROW + divider + FRAME
}

/// The rows that fit a work area `h` px high: the longer part gives way first, so both stay reachable.
fn fit((mut clips, mut snippets): (u32, u32), h: u32, scale: f64) -> (u32, u32) {
    while (height((clips, snippets)) * scale).round() > h as f64 && clips + snippets > 1 {
        if snippets == 0 || (clips > 1 && clips >= snippets) { clips -= 1 } else { snippets -= 1 }
    }
    (clips, snippets)
}

/// The menu's rect for a cursor (physical px) on a monitor with this work area and scale: its corner at the cursor,
/// flipped to the cursor's other side where it would overflow, then kept inside the work area.
fn quick_rect(cursor: (i32, i32), wa: Rect, scale: f64, rows: (u32, u32)) -> Rect {
    let px = |v: f64| (v * scale).round() as i32;
    let place = |c: i32, size: f64, start: i32, len: u32| {
        let (size, end) = (px(size).min(len as i32), start + len as i32);
        let p = if c - px(OVERLAP) + size <= end { c - px(OVERLAP) } else { c + px(OVERLAP) - size };
        (p.clamp(start, end - size), size as u32)
    };
    let (x, w) = place(cursor.0, WIDTH, wa.0, wa.2);
    let (y, h) = place(cursor.1, height(rows), wa.1, wa.3);
    (x, y, w, h)
}

/// The cursor is past the menu's padding: over a row. Only where the menu fits on neither side of it (a small screen).
fn over_row(cursor: (i32, i32), r: Rect, scale: f64) -> bool {
    let inner = |c: i32, start: i32, len: u32| {
        let (at, edge) = ((c - start) as f64, FRAME / 2.0 * scale);
        at >= edge.floor() && at < (len as f64 - edge).ceil()
    };
    inner(cursor.0, r.0, r.2) && inner(cursor.1, r.1, r.3)
}

/// Distance in px from a point to the rect, 0 inside it.
fn distance(p: (i32, i32), r: Rect) -> f64 {
    let axis = |p: i32, start: i32, len: u32| (start - p).max(p - (start + len as i32 - 1)).max(0) as f64;
    axis(p.0, r.0, r.2).hypot(axis(p.1, r.1, r.3))
}

/// A watched key or button: counts as pressed only once it has been up since the menu opened (V is still down from the
/// hotkey itself). `state` is GetAsyncKeyState's: high bit = down now, low bit = pressed since the last call.
struct Key(bool);
impl Key {
    fn new(state: u16) -> Self {
        Key(state & 0x8000 == 0)
    }
    fn pressed(&mut self, state: u16) -> bool {
        let hit = self.0 && state & 0x8001 != 0;
        self.0 |= state & 0x8000 == 0;
        hit
    }
}

struct Sample {
    distance: f64,
    mouse: bool,
    esc: bool,
    v: bool,
    foreground: isize,
}

#[derive(Debug, PartialEq)]
enum Close {
    Away,
    ClickOutside,
    Esc,
    /// The user's Ctrl+V.
    V,
    OtherWindow,
}

/// Why the menu closes now, if it does. `reach`: how far the pointer may be; `previous`: the foreground window at
/// opening time; `menu`: the menu's own window. No foreground window (0) is a switch in progress, not a new window.
fn should_close(s: &Sample, reach: f64, previous: isize, menu: isize) -> Option<Close> {
    if s.esc {
        Some(Close::Esc)
    } else if s.v {
        Some(Close::V)
    } else if s.mouse && s.distance > 0.0 {
        Some(Close::ClickOutside)
    } else if s.distance > reach {
        Some(Close::Away)
    } else if ![previous, menu, 0].contains(&s.foreground) {
        Some(Close::OtherWindow)
    } else {
        None
    }
}

// ---------- window ----------

fn hwnd(app: &AppHandle) -> Option<HWND> {
    app.get_webview_window("quick").and_then(|w| w.hwnd().ok()).map(|h| HWND(h.0))
}

fn set_pos(h: HWND, r: Rect, flags: SET_WINDOW_POS_FLAGS) {
    let _ = unsafe { SetWindowPos(h, Some(HWND_TOPMOST), r.0, r.1, r.2 as i32, r.3 as i32, SWP_NOACTIVATE | flags) };
}

/// The hotkey: opens the menu, or closes the open one.
pub fn toggle(app: &AppHandle) {
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        let (open, opening, v_closed_at) = {
            let m = MENU.lock().unwrap();
            (m.open, m.opening, m.v_closed_at)
        };
        if open {
            hide(&a, opening, None);
        } else if v_closed_at.is_none_or(|t| t.elapsed() > Duration::from_millis(200)) {
            show(&a);
        } // else: the watcher saw this very press of V first and has just closed the menu
    });
}

/// UI thread only.
fn show(app: &AppHandle) {
    let (Some(h), Ok(cursor)) = (hwnd(app), app.cursor_position()) else { return };
    let monitor = app.monitor_from_point(cursor.x, cursor.y).ok().flatten().or_else(|| app.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };
    let (wa, scale, cursor) = (monitor.work_area(), monitor.scale_factor(), (cursor.x as i32, cursor.y as i32));
    let rows = fit(count(&app.state::<Db>().0.lock().unwrap()).unwrap_or((0, 0)), wa.size.height, scale);
    let rect = quick_rect(cursor, (wa.position.x, wa.position.y, wa.size.width, wa.size.height), scale, rows);
    let over = over_row(cursor, rect, scale).then_some(cursor);
    let previous = win::foreground();
    let opening = {
        let mut m = MENU.lock().unwrap();
        *m = Menu { opening: m.opening + 1, open: true, rect, rows, over, previous, v_closed_at: None };
        m.opening
    };
    // Moved first, still hidden: crossing to a monitor with another scale makes tao resize the window during the call;
    // the second call's size then wins.
    set_pos(h, rect, SET_WINDOW_POS_FLAGS(0));
    set_pos(h, rect, SWP_SHOWWINDOW);
    crate::shown(app, "quick", true);
    let reach = distance(cursor, rect) + REACH * scale;
    let (app, menu) = (app.clone(), h.0 as isize);
    std::thread::spawn(move || watch(&app, opening, rect, reach, previous, menu));
}

/// Applies the open menu's rect again (Windows reported the scale change only once it was shown).
pub fn replace(app: &AppHandle) {
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        let rect = {
            let m = MENU.lock().unwrap();
            m.open.then_some(m.rect)
        };
        if let (Some(r), Some(h)) = (rect, hwnd(&a)) {
            set_pos(h, r, SET_WINDOW_POS_FLAGS(0));
        }
    });
}

/// Closes the menu if it's open.
pub fn close(app: &AppHandle) {
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        let opening = MENU.lock().unwrap().opening;
        hide(&a, opening, None);
    });
}

/// UI thread only. Does nothing if `opening` is already closed or was replaced.
fn hide(app: &AppHandle, opening: u64, why: Option<Close>) {
    let previous = {
        let mut m = MENU.lock().unwrap();
        if !m.open || m.opening != opening {
            return;
        }
        m.open = false;
        m.v_closed_at = (why == Some(Close::V)).then(Instant::now);
        m.previous
    };
    let Some(h) = hwnd(app) else { return };
    // A click in WebView2 can make the menu the foreground window all the same: give it back.
    if win::foreground() == h.0 as isize && previous != 0 {
        win::focus(previous);
    }
    let _ = unsafe { SetWindowPos(h, None, 0, 0, 0, 0, SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER) };
    crate::shown(app, "quick", false);
}

fn pointer() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok().map(|_| (p.x, p.y))
}

/// Runs only while this opening's menu is open. Looks at Esc, V and the mouse buttons, never at the rest of the keyboard.
fn watch(app: &AppHandle, opening: u64, rect: Rect, reach: f64, previous: isize, menu: isize) {
    let state = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) } as u16;
    let watched = [VK_ESCAPE, VK_V, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON];
    let mut keys = watched.map(|k| Key::new(state(k)));
    loop {
        std::thread::sleep(Duration::from_millis(40));
        {
            let m = MENU.lock().unwrap();
            if !m.open || m.opening != opening {
                return;
            }
        }
        let [esc, v, left, right, middle] = std::array::from_fn(|i| keys[i].pressed(state(watched[i])));
        let at = pointer().map_or(0.0, |p| distance(p, rect));
        let s = Sample { distance: at, mouse: left || right || middle, esc, v, foreground: win::foreground() };
        if let Some(why) = should_close(&s, reach, previous, menu) {
            let a = app.clone();
            let _ = app.run_on_main_thread(move || hide(&a, opening, Some(why)));
            return;
        }
    }
}

// ---------- data and commands ----------

/// The copies and snippets there are to show.
fn count(conn: &Connection) -> rusqlite::Result<(u32, u32)> {
    let clips = conn.query_row("SELECT count(*) FROM (SELECT 1 FROM clips LIMIT ?1)", [MAX_ROWS], |r| r.get(0))?;
    Ok((clips, snippets::count(conn)?.min(MAX_SNIPPETS)))
}

/// The newest clips, only those decrypted. Files read as their names (taken before the text is cut short).
fn newest(conn: &Connection, keys: &super::Keys, limit: u32) -> rusqlite::Result<Vec<Clip>> {
    let mut stmt = conn.prepare(&format!("{CLIP_ROWS} ORDER BY c.created_at DESC, c.id DESC LIMIT ?1"))?;
    let mut rows = stmt.query([limit])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let text = field_str(keys, r.get(2)?, "text", r.get_ref(3)?).ok().flatten();
        let files = r.get_ref(1)?.as_str()? == "files";
        out.push(clip(r, text.map(|t| if files { file_names(&t) } else { t }))?);
    }
    Ok(out)
}

fn file_names(paths: &str) -> String {
    let name = |p: &str| p.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(p).to_string();
    paths.lines().map(name).collect::<Vec<_>>().join(", ")
}

/// The menu's rows: the newest copies, then the first snippets (id, name).
#[derive(Serialize)]
pub struct Rows {
    clips: Vec<Clip>,
    snippets: Vec<(i64, String)>,
    /// The menu opened under the pointer, which hasn't moved since: the row there isn't the user's choice.
    still: bool,
}

#[tauri::command]
pub fn quick_list(db: State<Db>, keys: State<super::Keys>) -> R<Rows> {
    let ((clips, snippets), over) = {
        let m = MENU.lock().unwrap();
        (m.rows, m.over)
    };
    let (clips, snippets) = {
        let conn = db.0.lock().unwrap();
        (newest(&conn, &keys, clips).map_err(e)?, snippets::names(&conn, &keys, snippets).map_err(e)?)
    };
    // Last: a movement while the rows were read is one.
    let still = over.is_some_and(|at| pointer().is_none_or(|p| p == at));
    Ok(Rows { clips, snippets, still })
}

/// `clip_copy` for the menu.
#[tauri::command]
pub async fn quick_copy(app: AppHandle, id: i64, plain: bool) -> R<()> {
    copy_turn(move || win::write(&to_write(&app, id, plain)?).map(drop)).await
}

#[tauri::command]
pub fn quick_close(app: AppHandle) {
    close(&app);
}

#[cfg(test)]
mod tests {
    use super::super::{crypt, migrate, store, Captured, UNREADABLE};
    use super::*;

    const WA: Rect = (0, 0, 2560, 1392);

    #[test]
    fn rect_opens_at_the_cursor_and_flips() {
        assert_eq!(quick_rect((500, 400), WA, 1.0, (10, 0)), (496, 396, 300, 290));
        assert_eq!(quick_rect((500, 400), WA, 1.0, (0, 0)), (496, 396, 300, 38), "one row for the empty state");
        assert_eq!(quick_rect((2500, 400), WA, 1.0, (10, 0)), (2204, 396, 300, 290), "right edge: left of the cursor");
        assert_eq!(quick_rect((500, 1300), WA, 1.0, (10, 0)), (496, 1014, 300, 290), "bottom edge: above the cursor");
        assert_eq!(quick_rect((2500, 1300), WA, 1.0, (10, 0)), (2204, 1014, 300, 290));
        assert_eq!(quick_rect((2264, 1106), WA, 1.0, (10, 0)), (2260, 1102, 300, 290), "exactly fits");
        // Over the taskbar, or in the very corner: inside the work area.
        assert_eq!(quick_rect((500, 1430), WA, 1.0, (10, 0)), (496, 1102, 300, 290));
        assert_eq!(quick_rect((0, 0), WA, 1.0, (10, 0)), (0, 0, 300, 290));
    }

    #[test]
    fn rect_uses_the_monitor_under_the_cursor() {
        // Left 4K monitor at 150% with a negative origin.
        let left = (-3840, -351, 3840, 2088);
        assert_eq!(quick_rect((-2000, 100), left, 1.5, (10, 0)), (-2006, 94, 450, 435));
        assert_eq!(quick_rect((-10, 1700), left, 1.5, (10, 0)), (-454, 1271, 450, 435), "never spills onto the next monitor");
        assert_eq!(quick_rect((-3840, -351), left, 1.5, (3, 0)), (-3840, -351, 450, 141));
        // A work area smaller than the menu.
        assert_eq!(quick_rect((150, 100), (100, 50, 200, 120), 1.0, (10, 0)), (100, 50, 200, 120));
    }

    /// CB-12: the menu holds both lists and still fits the work area with every row whole.
    #[test]
    fn rect_with_snippets() {
        assert_eq!(quick_rect((500, 400), WA, 1.0, (10, 8)), (496, 396, 300, 523), "18 rows and the divider");
        assert_eq!(quick_rect((500, 400), WA, 1.0, (0, 2)), (496, 396, 300, 103), "the empty state, then the snippets");
        assert_eq!(fit((10, 8), 1392, 1.0), (10, 8));
        assert_eq!(fit((10, 8), 523, 1.0), (10, 8));
        assert_eq!(fit((10, 8), 522, 1.0), (9, 8));
        assert_eq!(fit((10, 8), 720, 1.5), (8, 8), "a 768 px screen at 150%");
        assert_eq!(fit((2, 8), 200, 1.0), (2, 4));
        assert_eq!(fit((10, 0), 200, 1.0), (6, 0));
        assert_eq!((fit((10, 8), 10, 1.0), fit((0, 8), 10, 1.0), fit((0, 0), 10, 1.0)), ((1, 0), (0, 1), (0, 0)), "always ends");
        for h in (150..1400).step_by(7) {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                let rows = fit((10, 8), h, scale);
                let r = quick_rect((900, 5000), (0, 0, 2560, h), scale, rows);
                assert!(r.3 <= h && r.1 >= 0 && r.3 as f64 >= height(rows) * scale - 1.0, "{h} {scale} {rows:?} {r:?}");
            }
        }
    }

    /// CB-8: the menu opens with the pointer in its padding, except where it fits on neither side of it.
    #[test]
    fn only_a_small_screen_opens_a_row_under_the_pointer() {
        let small = (0, 0, 540, 960);
        let at = |cursor, wa, scale, rows| over_row(cursor, quick_rect(cursor, wa, scale, rows), scale);
        assert!(at((270, 480), small, 1.0, (10, 8)));
        assert!(!at((100, 100), small, 1.0, (10, 8)), "fits right and below");
        assert!(!at((270, 100), small, 1.0, (10, 8)), "clamped sideways only: still in the top padding");
        assert!(!at((500, 1430), WA, 1.0, (10, 8)), "over the taskbar");
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5] {
            for x in (0..2560).step_by(37) {
                for y in (0..1392).step_by(29) {
                    let r = quick_rect((x, y), WA, scale, (10, 0));
                    if r.3 * 2 <= WA.3 { assert!(!over_row((x, y), r, scale), "{x} {y} {scale} {r:?}"); }
                }
            }
        }
    }

    #[test]
    fn distance_to_the_menu() {
        let r = (100, 100, 300, 290);
        assert_eq!(distance((100, 100), r), 0.0);
        assert_eq!(distance((399, 389), r), 0.0, "last pixel");
        assert_eq!(distance((400, 200), r), 1.0);
        assert_eq!(distance((97, 96), r), 5.0, "diagonal");
    }

    #[test]
    fn close_decisions() {
        let idle = || Sample { distance: 0.0, mouse: false, esc: false, v: false, foreground: 7 };
        let why = |s: Sample| should_close(&s, 32.0, 7, 9);
        assert_eq!(why(idle()), None);
        assert_eq!(why(Sample { distance: 32.0, ..idle() }), None);
        assert_eq!(why(Sample { distance: 32.5, ..idle() }), Some(Close::Away));
        assert_eq!(should_close(&Sample { distance: 60.0, ..idle() }, 45.0 + 32.0, 7, 9), None, "opened from the taskbar");
        assert_eq!(why(Sample { mouse: true, ..idle() }), None, "a click on the menu is the page's");
        assert_eq!(why(Sample { mouse: true, distance: 1.0, ..idle() }), Some(Close::ClickOutside));
        assert_eq!(why(Sample { esc: true, ..idle() }), Some(Close::Esc));
        assert_eq!(why(Sample { v: true, ..idle() }), Some(Close::V));
        assert_eq!(why(Sample { foreground: 8, ..idle() }), Some(Close::OtherWindow));
        assert_eq!(why(Sample { foreground: 9, ..idle() }), None, "the menu itself, after a click");
        assert_eq!(why(Sample { foreground: 0, ..idle() }), None, "a switch in progress");
    }

    #[test]
    fn keys_count_only_after_a_release() {
        const DOWN: u16 = 0x8000;
        const TAPPED: u16 = 0x0001;
        let mut v = Key::new(DOWN | TAPPED); // still held from the hotkey
        assert!(!v.pressed(DOWN | TAPPED), "auto-repeat");
        assert!(!v.pressed(TAPPED), "released; the last repeat isn't a new press");
        assert!(!v.pressed(0));
        assert!(v.pressed(DOWN | TAPPED), "the user's Ctrl+V");
        let mut left = Key::new(0);
        assert!(!left.pressed(0));
        assert!(left.pressed(TAPPED), "a tap shorter than the interval");
    }

    #[test]
    fn newest_ten_with_file_names() {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        let k = crypt::test_keys(&c);
        assert_eq!((count(&c).unwrap(), newest(&c, &k, 10).unwrap().len()), ((0, 0), 0));
        for i in 0..12 {
            store(&c, &k, &Captured::Text { text: format!("t{i}"), html: None }, 100, i).unwrap();
        }
        let long = format!("C:\\{}\\a.txt", "folder\\".repeat(80)); // past the list's 400 characters
        let id = store(&c, &k, &Captured::Files(vec![long, "D:\\music\\".into()]), 100, 20).unwrap();
        let l = newest(&c, &k, 10).unwrap();
        assert_eq!((count(&c).unwrap(), l.len()), ((10, 0), 10));
        assert_eq!((l[0].text.as_str(), l[1].text.as_str(), l[9].text.as_str()), ("a.txt, music", "t11", "t3"));
        c.execute("UPDATE clips SET text = x'00' WHERE id = ?1", [id]).unwrap();
        assert_eq!(newest(&c, &k, 10).unwrap()[0].text, UNREADABLE);
    }
}
