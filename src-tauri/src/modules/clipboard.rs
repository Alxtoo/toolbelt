//! Clipboard history (M1): capture via WM_CLIPBOARDUPDATE, store in SQLite, paste back.

mod win;

pub use win::{clear_if_ours, write, write_private, Nonce};

use crate::{AppState, Db};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};


/// What a clipboard update carried, already filtered by CB-3.
pub enum Captured {
    Text { text: String, html: Option<String> },
    Files(Vec<String>),
    Image { png: Vec<u8>, w: u32, h: u32 },
}

#[derive(Serialize)]
pub struct Clip {
    id: i64,
    kind: String,
    text: String,
    pinned: bool,
    created_at: i64,
    collections: Vec<i64>,
}

#[derive(Serialize)]
pub struct Collection {
    id: i64,
    name: String,
    count: i64,
}

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE IF NOT EXISTS clips(
            id INTEGER PRIMARY KEY,
            kind TEXT NOT NULL,          -- text | html | files | image
            text TEXT NOT NULL,          -- plain text / newline-joined paths / image label
            html TEXT,
            data BLOB,                   -- PNG for images
            pinned INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL  -- unix ms
         );
         CREATE INDEX IF NOT EXISTS clips_created ON clips(created_at);
         CREATE TABLE IF NOT EXISTS collections(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS collection_items(
            collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
            clip_id INTEGER NOT NULL REFERENCES clips(id) ON DELETE CASCADE,
            PRIMARY KEY(collection_id, clip_id)
         );",
    )
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Inserts a capture, collapsing it into the newest row if identical (timestamp bump),
/// then prunes unpinned, uncollected rows beyond `limit`.
pub fn store(conn: &Connection, c: &Captured, limit: u32, now: i64) -> rusqlite::Result<i64> {
    let (kind, text, html, data): (&str, String, Option<&str>, Option<&[u8]>) = match c {
        Captured::Text { text, html: Some(h) } => ("html", text.clone(), Some(h.as_str()), None),
        Captured::Text { text, html: None } => ("text", text.clone(), None, None),
        Captured::Files(f) => ("files", f.join("\n"), None, None),
        Captured::Image { png, w, h } => ("image", format!("Image {w}×{h}"), None, Some(png.as_slice())),
    };
    let dup: Option<i64> = conn
        .query_row(
            "SELECT id FROM clips WHERE id = (SELECT id FROM clips ORDER BY created_at DESC, id DESC LIMIT 1)
               AND kind = ?1 AND text = ?2 AND html IS ?3 AND data IS ?4",
            params![kind, text, html, data],
            |r| r.get(0),
        )
        .optional()?;
    let id = match dup {
        Some(id) => {
            conn.execute("UPDATE clips SET created_at = ?1 WHERE id = ?2", params![now, id])?;
            id
        }
        None => {
            conn.execute(
                "INSERT INTO clips(kind, text, html, data, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![kind, text, html, data, now],
            )?;
            conn.last_insert_rowid()
        }
    };
    prune(conn, limit)?;
    Ok(id)
}

fn prune(conn: &Connection, limit: u32) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM clips WHERE pinned = 0
           AND id NOT IN (SELECT clip_id FROM collection_items)
           AND id NOT IN (SELECT id FROM clips ORDER BY created_at DESC, id DESC LIMIT ?1)",
        params![limit],
    )
}

/// `filter`: "recent" | "pinned" | "collection:<id>".
fn list(conn: &Connection, query: &str, filter: &str) -> rusqlite::Result<Vec<Clip>> {
    let coll: i64 = filter.strip_prefix("collection:").and_then(|s| s.parse().ok()).unwrap_or(-1);
    let mut stmt = conn.prepare(
        "SELECT c.id, c.kind, substr(c.text, 1, 400), c.pinned, c.created_at,
                (SELECT group_concat(collection_id) FROM collection_items WHERE clip_id = c.id)
         FROM clips c
         WHERE (?1 = '' OR instr(lower(c.text), lower(?1)) > 0)
           AND (?2 != 'pinned' OR c.pinned = 1)
           AND (?3 < 0 OR c.id IN (SELECT clip_id FROM collection_items WHERE collection_id = ?3))
         ORDER BY c.created_at DESC, c.id DESC",
    )?;
    let rows = stmt.query_map(params![query, filter, coll], |r| {
        let colls: Option<String> = r.get(5)?;
        Ok(Clip {
            id: r.get(0)?,
            kind: r.get(1)?,
            text: r.get(2)?,
            pinned: r.get(3)?,
            created_at: r.get(4)?,
            collections: colls
                .map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect())
                .unwrap_or_default(),
        })
    })?;
    rows.collect()
}

fn load(conn: &Connection, id: i64) -> rusqlite::Result<Captured> {
    conn.query_row("SELECT kind, text, html, data FROM clips WHERE id = ?1", [id], |r| {
        let kind: String = r.get(0)?;
        let text: String = r.get(1)?;
        Ok(match kind.as_str() {
            "files" => Captured::Files(text.lines().map(String::from).collect()),
            "image" => Captured::Image { png: r.get::<_, Vec<u8>>(3)?, w: 0, h: 0 },
            _ => Captured::Text { text, html: r.get(2)? },
        })
    })
}

// ---------- background task ----------

pub fn setup(app: &AppHandle) {
    {
        let db = app.state::<Db>();
        migrate(&db.0.lock().unwrap()).expect("clipboard migration");
    }
    // An isolated test instance never records the user's real clipboard.
    let listen = app.state::<AppState>().config.lock().unwrap().enabled("clipboard") && !crate::config::isolated();
    let app = app.clone();
    // The window is created even when capture is off: it owns private writes (mail codes, MC-5).
    win::start_listener(listen, move |cap| {
        let limit = app.state::<AppState>().config.lock().unwrap().history_limit;
        let r = store(&app.state::<Db>().0.lock().unwrap(), &cap, limit, now_ms());
        match r {
            Ok(_) => {
                let _ = app.emit("clips-changed", ());
            }
            Err(e) => eprintln!("clipboard store failed: {e}"),
        }
    });
}

/// Copies text Toolbelt produced (OCR, picked colors) and records it in the history: the listener
/// skips our own writes, so without this they would never show up there.
pub fn copy_text(app: &AppHandle, text: String) -> Result<(), String> {
    copy(app, Captured::Text { text, html: None })
}

/// Same for any capture (the scratchpad's "Copy as rich text": text + HTML).
pub fn copy(app: &AppHandle, cap: Captured) -> Result<(), String> {
    write(&cap)?;
    let state = app.state::<AppState>();
    let (on, limit) = {
        let c = state.config.lock().unwrap();
        (c.enabled("clipboard"), c.history_limit)
    };
    if on {
        store(&app.state::<Db>().0.lock().unwrap(), &cap, limit, now_ms()).map_err(e)?;
        let _ = app.emit("clips-changed", ());
    }
    Ok(())
}

// ---------- commands ----------

type R<T> = Result<T, String>;
fn e<E: ToString>(err: E) -> String {
    err.to_string()
}

#[tauri::command]
pub fn clip_list(db: State<Db>, query: String, filter: String) -> R<Vec<Clip>> {
    list(&db.0.lock().unwrap(), &query, &filter).map_err(e)
}

/// Full text (the list truncates it) and HTML source, for the preview pane.
#[tauri::command]
pub fn clip_detail(db: State<Db>, id: i64) -> R<(String, Option<String>)> {
    db.0.lock().unwrap().query_row("SELECT text, html FROM clips WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)
}

/// PNG bytes, returned raw (ArrayBuffer on the JS side).
#[tauri::command]
pub fn clip_image(db: State<Db>, id: i64) -> R<tauri::ipc::Response> {
    let png: Vec<u8> = db
        .0
        .lock()
        .unwrap()
        .query_row("SELECT data FROM clips WHERE id = ?1 AND kind = 'image'", [id], |r| r.get(0))
        .map_err(e)?;
    Ok(tauri::ipc::Response::new(png))
}

#[tauri::command]
pub fn clip_delete(app: AppHandle, db: State<Db>, id: i64) -> R<()> {
    db.0.lock().unwrap().execute("DELETE FROM clips WHERE id = ?1", [id]).map_err(e)?;
    app.emit("clips-changed", ()).map_err(e)
}

#[tauri::command]
pub fn clip_pin(app: AppHandle, db: State<Db>, id: i64, pinned: bool) -> R<()> {
    db.0.lock().unwrap().execute("UPDATE clips SET pinned = ?1 WHERE id = ?2", params![pinned, id]).map_err(e)?;
    app.emit("clips-changed", ()).map_err(e)
}

/// Main window: put the item on the clipboard only.
#[tauri::command]
pub fn clip_copy(db: State<Db>, id: i64) -> R<()> {
    let cap = load(&db.0.lock().unwrap(), id).map_err(e)?;
    win::write(&cap)
}

/// Flyout: put the item on the clipboard, hide the flyout, refocus the previous window, Ctrl+V.
#[tauri::command]
pub async fn clip_paste(app: AppHandle, id: i64) -> R<()> {
    let cap = load(&app.state::<Db>().0.lock().unwrap(), id).map_err(e)?;
    win::write(&cap)?;
    crate::hide_flyout_now(&app);
    let prev = app.state::<AppState>().prev_foreground.load(std::sync::atomic::Ordering::SeqCst);
    if prev != 0 {
        win::focus(prev);
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        win::send_ctrl_v();
    }
    Ok(())
}

#[tauri::command]
pub fn collection_list(db: State<Db>) -> R<Vec<Collection>> {
    let conn = db.0.lock().unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT c.id, c.name, (SELECT count(*) FROM collection_items WHERE collection_id = c.id)
             FROM collections c ORDER BY c.name COLLATE NOCASE",
        )
        .map_err(e)?;
    let rows = stmt
        .query_map([], |r| Ok(Collection { id: r.get(0)?, name: r.get(1)?, count: r.get(2)? }))
        .map_err(e)?;
    rows.collect::<Result<_, _>>().map_err(e)
}

#[tauri::command]
pub fn collection_create(app: AppHandle, db: State<Db>, name: String) -> R<i64> {
    let conn = db.0.lock().unwrap();
    conn.execute("INSERT INTO collections(name) VALUES (?1)", [name.trim()]).map_err(e)?;
    let _ = app.emit("clips-changed", ());
    Ok(conn.last_insert_rowid())
}

#[tauri::command]
pub fn collection_rename(app: AppHandle, db: State<Db>, id: i64, name: String) -> R<()> {
    db.0.lock().unwrap().execute("UPDATE collections SET name = ?1 WHERE id = ?2", params![name.trim(), id]).map_err(e)?;
    app.emit("clips-changed", ()).map_err(e)
}

#[tauri::command]
pub fn collection_delete(app: AppHandle, db: State<Db>, id: i64) -> R<()> {
    db.0.lock().unwrap().execute("DELETE FROM collections WHERE id = ?1", [id]).map_err(e)?;
    app.emit("clips-changed", ()).map_err(e)
}

#[tauri::command]
pub fn collection_add(app: AppHandle, db: State<Db>, collection_id: i64, clip_id: i64) -> R<()> {
    db.0.lock()
        .unwrap()
        .execute("INSERT OR IGNORE INTO collection_items VALUES (?1, ?2)", params![collection_id, clip_id])
        .map_err(e)?;
    app.emit("clips-changed", ()).map_err(e)
}

#[tauri::command]
pub fn collection_remove(app: AppHandle, db: State<Db>, collection_id: i64, clip_id: i64) -> R<()> {
    db.0.lock()
        .unwrap()
        .execute("DELETE FROM collection_items WHERE collection_id = ?1 AND clip_id = ?2", params![collection_id, clip_id])
        .map_err(e)?;
    app.emit("clips-changed", ()).map_err(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use win::excluded_from_history;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        c
    }
    fn text(s: &str) -> Captured {
        Captured::Text { text: s.into(), html: None }
    }
    fn count(c: &Connection) -> i64 {
        c.query_row("SELECT count(*) FROM clips", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn consecutive_duplicates_collapse() {
        let c = db();
        let a = store(&c, &text("a"), 10, 1).unwrap();
        assert_eq!(store(&c, &text("a"), 10, 2).unwrap(), a);
        assert_eq!(count(&c), 1);
        let t: i64 = c.query_row("SELECT created_at FROM clips", [], |r| r.get(0)).unwrap();
        assert_eq!(t, 2);
        store(&c, &text("b"), 10, 3).unwrap();
        assert_ne!(store(&c, &text("a"), 10, 4).unwrap(), a, "non-consecutive duplicate is a new row");
        assert_eq!(count(&c), 3);
        // same text but with html is a different item
        store(&c, &Captured::Text { text: "a".into(), html: Some("<b>a</b>".into()) }, 10, 5).unwrap();
        assert_eq!(count(&c), 4);
    }

    #[test]
    fn prune_keeps_pinned_and_collected() {
        let c = db();
        let old_pinned = store(&c, &text("p"), 100, 1).unwrap();
        let old_coll = store(&c, &text("c"), 100, 2).unwrap();
        c.execute("UPDATE clips SET pinned = 1 WHERE id = ?1", [old_pinned]).unwrap();
        c.execute("INSERT INTO collections(id, name) VALUES (1, 'x')", []).unwrap();
        c.execute("INSERT INTO collection_items VALUES (1, ?1)", [old_coll]).unwrap();
        for i in 0..5 {
            store(&c, &text(&format!("t{i}")), 3, 10 + i).unwrap();
        }
        let texts: Vec<String> = list(&c, "", "recent").unwrap().into_iter().map(|x| x.text).collect();
        assert_eq!(texts, ["t4", "t3", "t2", "c", "p"]);
        assert_eq!(list(&c, "T3", "recent").unwrap().len(), 1, "search is case-insensitive");
        assert_eq!(list(&c, "", "pinned").unwrap().len(), 1);
        assert_eq!(list(&c, "", "collection:1").unwrap()[0].text, "c");
    }

    #[test]
    fn cb3_exclusion() {
        assert!(excluded_from_history(true, None));
        assert!(excluded_from_history(false, Some(&0u32.to_le_bytes())));
        assert!(excluded_from_history(false, Some(&[1, 0])), "unreadable value is treated as excluded");
        assert!(!excluded_from_history(false, Some(&1u32.to_le_bytes())));
        assert!(!excluded_from_history(false, None));
    }

    #[test]
    fn mc5_private_write_is_excluded() {
        // write_private sets both formats with PRIVATE_VALUE; each alone already excludes it.
        assert!(excluded_from_history(true, Some(&win::PRIVATE_VALUE)));
        assert!(excluded_from_history(false, Some(&win::PRIVATE_VALUE)));
    }

    /// Real clipboard round trip: replaces the current clipboard content. `cargo test -- --ignored private_write_round_trip`
    #[test]
    #[ignore]
    fn private_write_round_trip() {
        win::test_window();
        let ours = win::write_private("TB-TEST-482913", &|| true).unwrap();
        assert_eq!(win::read_text().as_deref(), Some("TB-TEST-482913"), "the text itself is on the clipboard");
        assert!(win::read().is_none(), "CB-3 must skip a private write");
        // MC-5 expiry: cleared only while the clipboard still holds our write (marker nonce).
        assert_eq!(win::clear_if_ours(&ours), Ok(true));
        assert_eq!(win::read_text(), None, "cleared");
        let first = win::write_private("TB-TEST-111111", &|| true).unwrap();
        let second = win::write_private("TB-TEST-222222", &|| true).unwrap();
        assert_eq!(win::clear_if_ours(&first), Ok(false), "an older code's expiry leaves a newer write alone");
        assert_eq!(win::read_text().as_deref(), Some("TB-TEST-222222"));
        win::write(&Captured::Text { text: "TB-TEST user copy".into(), html: None }).unwrap();
        assert_eq!(win::clear_if_ours(&second), Ok(false), "a later copy is never wiped");
        assert_eq!(win::read_text().as_deref(), Some("TB-TEST user copy"));
        assert!(win::write_private("TB-TEST-999999", &|| false).is_err(), "a forgotten session writes nothing");
        assert_eq!(win::read_text().as_deref(), Some("TB-TEST user copy"));
    }

    /// MC-5 expiry identity: only our exact nonce matches (GlobalSize may pad the block).
    #[test]
    fn expiry_marker_identity() {
        let n = [7u8; 16];
        assert!(win::is_ours(Some(&n), &n));
        assert!(win::is_ours(Some(&[&n[..], &[0, 0]].concat()), &n), "padded block");
        assert!(!win::is_ours(None, &n), "user copy: no marker");
        assert!(!win::is_ours(Some(&[8u8; 16]), &n), "another write of ours");
        assert!(!win::is_ours(Some(&n[..8]), &n), "truncated");
    }

    /// Image clips: a captured CF_DIB is stored as real PNG bytes, served unchanged by clip_image.
    #[test]
    fn image_clip_is_png() {
        // 2x2, 32 bpp BI_RGB, bottom-up; alpha 0 everywhere ("unused") must come out opaque.
        let mut dib = Vec::new();
        for v in [40u32, 2, 2] {
            dib.extend(v.to_le_bytes());
        }
        dib.extend(1u16.to_le_bytes()); // planes
        dib.extend(32u16.to_le_bytes()); // bits
        dib.extend([0u8; 24]); // BI_RGB, size, resolution, palette
        dib.extend([0x00, 0x00, 0xff, 0, 0x00, 0xff, 0x00, 0, 0xff, 0x00, 0x00, 0, 0xff, 0xff, 0xff, 0]); // BGRA
        let (png, w, h) = win::dib_to_png(&dib).expect("convert");
        assert_eq!((w, h), (2, 2));
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let c = db();
        let id = store(&c, &Captured::Image { png: png.clone(), w, h }, 10, 1).unwrap();
        let stored: Vec<u8> = c.query_row("SELECT data FROM clips WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        let img = image::load_from_memory_with_format(&stored, image::ImageFormat::Png).expect("stored bytes decode as PNG").to_rgba8();
        assert_eq!(img.get_pixel(0, 1).0, [255, 0, 0, 255], "bottom-up rows, BGR -> RGB, opaque");
        assert_eq!(list(&c, "", "recent").unwrap()[0].text, "Image 2×2");
    }

    /// Regression (0.2.0 release): without `connect-src ipc: http://ipc.localhost` the CSP blocks Tauri's IPC
    /// fetch, IPC falls back to postMessage, and clip_image's raw bytes arrive as a JSON number array (broken preview).
    #[test]
    fn csp_allows_ipc_protocol() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        let csp = conf["app"]["security"]["csp"].as_str().unwrap();
        let connect = csp.split(';').map(str::trim).find(|d| d.starts_with("connect-src")).expect("connect-src set");
        assert!(connect.contains("ipc:") && connect.contains("http://ipc.localhost"), "{connect}");
        assert!(csp.contains("img-src 'self' blob: data:"), "{csp}");
    }

    /// M3-04: no owner window -> refuse before touching the clipboard (EmptyClipboard would succeed,
    /// SetClipboardData fail, and the user's clipboard be lost).
    #[test]
    fn private_write_needs_owner() {
        assert!(win::owner(0).is_err());
    }
}
