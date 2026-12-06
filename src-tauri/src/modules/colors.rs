//! Color picker (M5): click a pixel on the overlay, copy `#RRGGBB`, keep the last 24 colors in SQLite.

use super::clipboard::{self, Captured};
use super::screen::{self, hex, Mode, Picked};
use crate::Db;
use rusqlite::Connection;
use tauri::{AppHandle, Emitter, Manager, State};

const KEEP: i64 = 24;

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    // Newest = highest id; re-picking a color replaces its row, which moves it to the top.
    conn.execute_batch("CREATE TABLE IF NOT EXISTS colors(id INTEGER PRIMARY KEY, hex TEXT NOT NULL UNIQUE);")
}

pub fn setup(app: &AppHandle) {
    migrate(&app.state::<Db>().0.lock().unwrap()).expect("colors migration");
}

fn add(conn: &Connection, hex: &str) -> rusqlite::Result<()> {
    conn.execute("INSERT OR REPLACE INTO colors(hex) VALUES (?1)", [hex])?;
    conn.execute("DELETE FROM colors WHERE id NOT IN (SELECT id FROM colors ORDER BY id DESC LIMIT ?1)", [KEEP])?;
    Ok(())
}

fn list(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut st = conn.prepare("SELECT hex FROM colors ORDER BY id DESC")?;
    let rows = st.query_map([], |r| r.get(0))?;
    rows.collect()
}

/// `#RRGGBB` -> (r, g, b).
fn parse(hex: &str) -> Option<(u8, u8, u8)> {
    let h = hex.strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii())?;
    let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some((c(0)?, c(2)?, c(4)?))
}

fn css_rgb((r, g, b): (u8, u8, u8)) -> String {
    format!("rgb({r}, {g}, {b})")
}

fn copy(text: String) -> Result<(), String> {
    clipboard::write(&Captured::Text { text, html: None })
}

fn done(app: &AppHandle, p: Picked) {
    let Picked::Color(r, g, b) = p else { return };
    let h = hex(r, g, b);
    if let Err(e) = copy(h.clone()) {
        eprintln!("color copy: {e}");
    }
    if let Err(e) = add(&app.state::<Db>().0.lock().unwrap(), &h) {
        eprintln!("color history: {e}");
    }
    let _ = app.emit("colors-changed", ());
}

pub fn start(app: &AppHandle) {
    screen::start(app, Mode::Point, done);
}

#[tauri::command]
pub fn color_start(app: AppHandle) {
    start(&app);
}

#[tauri::command]
pub fn color_list(db: State<Db>) -> Result<Vec<String>, String> {
    list(&db.0.lock().unwrap()).map_err(|e| e.to_string())
}

/// Copies a history color as `#RRGGBB`, or as `rgb(r, g, b)` with `rgb`.
#[tauri::command]
pub fn color_copy(hex: String, rgb: bool) -> Result<(), String> {
    let c = parse(&hex).ok_or_else(|| format!("Not a color: {hex}"))?;
    copy(if rgb { css_rgb(c) } else { screen::hex(c.0, c.1, c.2) })
}

#[tauri::command]
pub fn color_clear(app: AppHandle, db: State<Db>) -> Result<(), String> {
    db.0.lock().unwrap().execute("DELETE FROM colors", []).map_err(|e| e.to_string())?;
    let _ = app.emit("colors-changed", ());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_dedupes_and_caps() {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        for h in ["#111111", "#222222", "#333333", "#111111"] {
            add(&c, h).unwrap();
        }
        assert_eq!(list(&c).unwrap(), ["#111111", "#333333", "#222222"], "re-pick moves to the top, no duplicate");
        for i in 0..30 {
            add(&c, &hex(i, 0, 0)).unwrap();
        }
        let l = list(&c).unwrap();
        assert_eq!(l.len(), KEEP as usize);
        assert_eq!((l[0].as_str(), l[23].as_str()), ("#1D0000", "#060000"), "newest first, oldest dropped");
    }

    #[test]
    fn hex_and_rgb_formats() {
        assert_eq!(parse("#1A2B3C"), Some((0x1a, 0x2b, 0x3c)));
        assert_eq!(parse("#ffffff"), Some((255, 255, 255)));
        for bad in ["", "#12345", "1A2B3C", "#1A2B3G", "#1A2B3C0", "#ééé"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        assert_eq!(css_rgb((26, 43, 60)), "rgb(26, 43, 60)");
        assert_eq!(screen::hex(26, 43, 60), "#1A2B3C");
    }
}
