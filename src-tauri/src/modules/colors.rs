//! Color picker (M5): click a pixel on the overlay, copy `#RRGGBB`, keep the last 24 colors in SQLite.
//! Saved palette (v0.3): user-kept colors with an optional name, separate from the history.

use super::clipboard::{self, Captured};
use super::screen::{self, hex, Mode, Picked};
use crate::Db;
use rusqlite::{params, Connection};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

const KEEP: i64 = 24;

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    // Newest = highest id; re-picking a color replaces its row, which moves it to the top.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS colors(id INTEGER PRIMARY KEY, hex TEXT NOT NULL UNIQUE);
         CREATE TABLE IF NOT EXISTS saved_colors(
            id INTEGER PRIMARY KEY,
            hex TEXT NOT NULL,           -- #RRGGBB
            name TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL  -- unix ms
         );",
    )
}

const MAX_NAME: usize = 100;

#[derive(Serialize, Debug, PartialEq)]
pub struct Saved {
    id: i64,
    hex: String,
    name: String,
}

/// Inserts (no id) or updates a saved color. Returns its id.
fn save(conn: &Connection, id: Option<i64>, hex: &str, name: &str, now: i64) -> Result<i64, String> {
    let (r, g, b) = parse(hex).ok_or_else(|| format!("Not a color: {hex}"))?;
    let (hex, name) = (screen::hex(r, g, b), name.trim());
    if name.chars().count() > MAX_NAME {
        return Err(format!("Names are limited to {MAX_NAME} characters"));
    }
    let e = |e: rusqlite::Error| e.to_string();
    match id {
        Some(id) => match conn.execute("UPDATE saved_colors SET hex = ?1, name = ?2 WHERE id = ?3", params![hex, name, id]).map_err(e)? {
            0 => Err("That saved color is gone".into()),
            _ => Ok(id),
        },
        None => {
            conn.execute("INSERT INTO saved_colors(hex, name, created_at) VALUES (?1, ?2, ?3)", params![hex, name, now]).map_err(e)?;
            Ok(conn.last_insert_rowid())
        }
    }
}

fn saved(conn: &Connection) -> rusqlite::Result<Vec<Saved>> {
    let mut st = conn.prepare("SELECT id, hex, name FROM saved_colors ORDER BY id")?;
    let rows = st.query_map([], |r| Ok(Saved { id: r.get(0)?, hex: r.get(1)?, name: r.get(2)? }))?;
    rows.collect()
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
pub fn color_saved_list(db: State<Db>) -> Result<Vec<Saved>, String> {
    saved(&db.0.lock().unwrap()).map_err(|e| e.to_string())
}

/// Adds a color to the saved palette, or updates saved color `id` (edit / rename). Returns its id.
#[tauri::command]
pub fn color_save(app: AppHandle, db: State<Db>, id: Option<i64>, hex: String, name: String) -> Result<i64, String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let id = save(&db.0.lock().unwrap(), id, &hex, &name, now)?;
    let _ = app.emit("colors-changed", ());
    Ok(id)
}

#[tauri::command]
pub fn color_saved_delete(app: AppHandle, db: State<Db>, id: i64) -> Result<(), String> {
    db.0.lock().unwrap().execute("DELETE FROM saved_colors WHERE id = ?1", [id]).map_err(|e| e.to_string())?;
    let _ = app.emit("colors-changed", ());
    Ok(())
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
    fn saved_palette() {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        migrate(&c).unwrap(); // idempotent
        let a = save(&c, None, "#3ccf8e", "  Brand green ", 1).unwrap();
        let b = save(&c, None, "#000000", "", 2).unwrap();
        assert_eq!(saved(&c).unwrap(), [Saved { id: a, hex: "#3CCF8E".into(), name: "Brand green".into() }, Saved { id: b, hex: "#000000".into(), name: "".into() }]);
        assert_eq!(save(&c, Some(b), "#FFFFFF", "White", 3).unwrap(), b, "edit + rename in place");
        assert_eq!(saved(&c).unwrap()[1], Saved { id: b, hex: "#FFFFFF".into(), name: "White".into() });
        assert!(save(&c, None, "red", "", 4).is_err());
        assert!(save(&c, None, "#123456", &"x".repeat(MAX_NAME + 1), 4).is_err());
        assert!(save(&c, Some(999), "#123456", "", 4).is_err(), "unknown id");
        add(&c, "#111111").unwrap();
        c.execute("DELETE FROM colors", []).unwrap(); // Clear (history) leaves the saved palette alone
        assert_eq!(saved(&c).unwrap().len(), 2);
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
