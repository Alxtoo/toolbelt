//! Scratchpad (M5): one plain-text note in SQLite, saved by the UI (debounced).
//! Notes (v0.3): "Save as note" snapshots it into a list of saved notes, each editable on its own.

use crate::Db;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

const MAX_BYTES: usize = 1_000_000;

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS scratch(id INTEGER PRIMARY KEY CHECK (id = 1), text TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS notes(
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL,
            text TEXT NOT NULL,
            created_at INTEGER NOT NULL, -- unix ms
            updated_at INTEGER NOT NULL  -- unix ms
         );",
    )
}

pub fn setup(app: &AppHandle) {
    migrate(&app.state::<Db>().0.lock().unwrap()).expect("scratch migration");
}

fn load(conn: &Connection) -> rusqlite::Result<String> {
    Ok(conn.query_row("SELECT text FROM scratch WHERE id = 1", [], |r| r.get(0)).optional()?.unwrap_or_default())
}

fn too_long(text: &str, what: &str) -> Result<(), String> {
    if text.len() > MAX_BYTES {
        return Err(format!("Too long: {what} holds up to 1 MB. Not saved."));
    }
    Ok(())
}

fn store(conn: &Connection, text: &str) -> Result<(), String> {
    too_long(text, "the scratchpad")?;
    conn.execute("INSERT INTO scratch(id, text) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET text = excluded.text", [text])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// ---------- notes ----------

#[derive(Serialize, Debug, PartialEq)]
pub struct Note {
    id: i64,
    title: String,
    created_at: i64,
    updated_at: i64,
}

/// A note's default title: its first non-blank line, trimmed, at most 80 chars.
fn first_line(text: &str) -> String {
    let l = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Untitled");
    l.chars().take(80).collect()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn e(err: rusqlite::Error) -> String {
    err.to_string()
}

fn note_list_db(conn: &Connection) -> rusqlite::Result<Vec<Note>> {
    let mut st = conn.prepare("SELECT id, title, created_at, updated_at FROM notes ORDER BY updated_at DESC, id DESC")?;
    let rows = st.query_map([], |r| Ok(Note { id: r.get(0)?, title: r.get(1)?, created_at: r.get(2)?, updated_at: r.get(3)? }))?;
    rows.collect()
}

fn note_create_db(conn: &Connection, text: &str, now: i64) -> Result<i64, String> {
    too_long(text, "a note")?;
    if text.trim().is_empty() {
        return Err("The scratchpad is empty: nothing to save".into());
    }
    conn.execute("INSERT INTO notes(title, text, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)", params![first_line(text), text, now]).map_err(e)?;
    Ok(conn.last_insert_rowid())
}

/// Saves a note's text. A title that still is the old first line follows the new one; a renamed title stays.
fn note_update_db(conn: &Connection, id: i64, text: &str, now: i64) -> Result<(), String> {
    too_long(text, "a note")?;
    let (title, old): (String, String) =
        conn.query_row("SELECT title, text FROM notes WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(e)?.ok_or("That note is gone")?;
    if old == text {
        return Ok(());
    }
    let title = if title == first_line(&old) { first_line(text) } else { title };
    conn.execute("UPDATE notes SET title = ?1, text = ?2, updated_at = ?3 WHERE id = ?4", params![title, text, now, id]).map_err(e)?;
    Ok(())
}

fn note_rename_db(conn: &Connection, id: i64, title: &str) -> Result<(), String> {
    let t: String = title.trim().chars().take(80).collect();
    if t.is_empty() {
        return Err("A note needs a title".into());
    }
    match conn.execute("UPDATE notes SET title = ?1 WHERE id = ?2", params![t, id]).map_err(e)? {
        0 => Err("That note is gone".into()),
        _ => Ok(()),
    }
}

/// Saved notes, last edited first (without their text).
#[tauri::command]
pub fn note_list(db: State<Db>) -> Result<Vec<Note>, String> {
    note_list_db(&db.0.lock().unwrap()).map_err(e)
}

#[tauri::command]
pub fn note_get(db: State<Db>, id: i64) -> Result<String, String> {
    db.0.lock().unwrap().query_row("SELECT text FROM notes WHERE id = ?1", [id], |r| r.get(0)).map_err(e)
}

/// "Save as note": a snapshot of `text` (the scratchpad). Returns the new note's id.
#[tauri::command]
pub fn note_create(app: AppHandle, db: State<Db>, text: String) -> Result<i64, String> {
    let id = note_create_db(&db.0.lock().unwrap(), &text, now_ms())?;
    let _ = app.emit("notes-changed", ());
    Ok(id)
}

#[tauri::command]
pub fn note_update(app: AppHandle, db: State<Db>, id: i64, text: String) -> Result<(), String> {
    note_update_db(&db.0.lock().unwrap(), id, &text, now_ms())?;
    let _ = app.emit("notes-changed", ());
    Ok(())
}

#[tauri::command]
pub fn note_rename(app: AppHandle, db: State<Db>, id: i64, title: String) -> Result<(), String> {
    note_rename_db(&db.0.lock().unwrap(), id, &title)?;
    let _ = app.emit("notes-changed", ());
    Ok(())
}

#[tauri::command]
pub fn note_delete(app: AppHandle, db: State<Db>, id: i64) -> Result<(), String> {
    db.0.lock().unwrap().execute("DELETE FROM notes WHERE id = ?1", [id]).map_err(e)?;
    let _ = app.emit("notes-changed", ());
    Ok(())
}

#[tauri::command]
pub fn scratch_get(db: State<Db>) -> Result<String, String> {
    load(&db.0.lock().unwrap()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn scratch_set(app: AppHandle, db: State<Db>, text: String) -> Result<(), String> {
    store(&db.0.lock().unwrap(), &text)?;
    let _ = app.emit("scratch-changed", text);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_size_cap() {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        assert_eq!(load(&c).unwrap(), "");
        store(&c, "hello\nworld").unwrap();
        store(&c, "second").unwrap();
        assert_eq!(load(&c).unwrap(), "second", "one note, overwritten");
        store(&c, &"x".repeat(MAX_BYTES)).unwrap();
        assert!(store(&c, &"x".repeat(MAX_BYTES + 1)).is_err());
        assert!(store(&c, &"é".repeat(MAX_BYTES / 2 + 1)).is_err(), "the cap counts UTF-8 bytes");
        assert_eq!(load(&c).unwrap().len(), MAX_BYTES, "a rejected save keeps the previous text");
    }

    #[test]
    fn notes_storage() {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        migrate(&c).unwrap(); // idempotent
        let titles = |c: &Connection| note_list_db(c).unwrap().into_iter().map(|n| n.title).collect::<Vec<_>>();
        let text = |c: &Connection, id: i64| c.query_row("SELECT text FROM notes WHERE id = ?1", [id], |r| r.get::<_, String>(0)).unwrap();
        assert!(note_create_db(&c, " \n\t", 1).is_err(), "empty scratchpad: nothing to save");
        let a = note_create_db(&c, "\n  Shopping list  \neggs", 10).unwrap();
        let b = note_create_db(&c, &format!("{}\nbody", "x".repeat(120)), 20).unwrap();
        assert_eq!(titles(&c), ["x".repeat(80), "Shopping list".into()], "newest first; title = first line, max 80 chars");
        // Editing the first line moves an unrenamed title along and the note to the top.
        note_update_db(&c, a, "Groceries\neggs\nmilk", 30).unwrap();
        assert_eq!(titles(&c), ["Groceries".to_string(), "x".repeat(80)]);
        assert_eq!(text(&c, a), "Groceries\neggs\nmilk");
        // A renamed title stays when the text changes.
        note_rename_db(&c, b, "  Ideas ").unwrap();
        note_update_db(&c, b, "changed\nbody", 40).unwrap();
        assert_eq!(titles(&c), ["Ideas", "Groceries"]);
        assert!(note_rename_db(&c, b, "   ").is_err());
        assert!(note_rename_db(&c, 999, "x").is_err());
        assert!(note_update_db(&c, 999, "x", 50).is_err(), "deleted note");
        // Same 1 MB cap; a rejected save keeps the text.
        assert!(note_create_db(&c, &"x".repeat(MAX_BYTES + 1), 50).is_err());
        assert!(note_update_db(&c, a, &"é".repeat(MAX_BYTES / 2 + 1), 50).is_err());
        assert_eq!(text(&c, a), "Groceries\neggs\nmilk");
        note_update_db(&c, a, &"y".repeat(MAX_BYTES), 60).unwrap();
        // An unchanged save doesn't bump updated_at.
        note_update_db(&c, b, "changed\nbody", 99).unwrap();
        assert_eq!(note_list_db(&c).unwrap().iter().find(|n| n.id == b).unwrap().updated_at, 40);
        c.execute("DELETE FROM notes WHERE id = ?1", [a]).unwrap();
        assert_eq!(titles(&c), ["Ideas"]);
        assert_eq!(load(&c).unwrap(), "", "notes never touch the live scratchpad");
    }
}
