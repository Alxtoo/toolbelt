//! Scratchpad (M5): one plain-text note in SQLite, saved by the UI (debounced).

use crate::Db;
use rusqlite::{Connection, OptionalExtension};
use tauri::{AppHandle, Emitter, Manager, State};

const MAX_BYTES: usize = 1_000_000;

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS scratch(id INTEGER PRIMARY KEY CHECK (id = 1), text TEXT NOT NULL);")
}

pub fn setup(app: &AppHandle) {
    migrate(&app.state::<Db>().0.lock().unwrap()).expect("scratch migration");
}

fn load(conn: &Connection) -> rusqlite::Result<String> {
    Ok(conn.query_row("SELECT text FROM scratch WHERE id = 1", [], |r| r.get(0)).optional()?.unwrap_or_default())
}

fn store(conn: &Connection, text: &str) -> Result<(), String> {
    if text.len() > MAX_BYTES {
        return Err("Too long: the scratchpad holds up to 1 MB. Not saved.".into());
    }
    conn.execute("INSERT INTO scratch(id, text) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET text = excluded.text", [text])
        .map(|_| ())
        .map_err(|e| e.to_string())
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
}
