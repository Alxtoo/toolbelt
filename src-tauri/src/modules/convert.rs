//! Converter history (CV-4): past conversions in SQLite, newest first, capped. The converter itself is frontend-only.
//! The Convert page records a conversion when its result is copied or has stayed unchanged for ~2 s.

use crate::Db;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

const KEEP: i64 = 200;
const MAX_LEN: usize = 200;

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS convert_history(
            id INTEGER PRIMARY KEY,
            expr TEXT NOT NULL UNIQUE,   -- what was typed, trimmed
            result TEXT NOT NULL,        -- as shown after '='
            copy TEXT NOT NULL,          -- what Copy puts on the clipboard
            at INTEGER NOT NULL,         -- unix ms of the last run
            uses INTEGER NOT NULL DEFAULT 1
         );",
    )
}

pub fn setup(app: &AppHandle) {
    migrate(&app.state::<Db>().0.lock().unwrap()).expect("convert migration");
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Entry {
    id: i64,
    expr: String,
    result: String,
    copy: String,
    at: i64,
    uses: i64,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Recorded {
    id: i64,
    /// A new row (false: an existing expression was re-run and moved to the top).
    created: bool,
}

/// Records a run. `replace`: a row the page auto-recorded for this same draft, superseded by this one ("10 km to m" ->
/// "10 km to mi"); it is deleted first. Re-running an expression updates its row (result, time, uses + 1).
fn record(conn: &Connection, expr: &str, result: &str, copy: &str, now: i64, replace: Option<i64>) -> Result<Recorded, String> {
    let expr = expr.trim();
    if expr.is_empty() || [expr, result, copy].iter().any(|s| s.chars().count() > MAX_LEN) {
        return Err("Not a conversion".into());
    }
    let e = |e: rusqlite::Error| e.to_string();
    let tx = conn.unchecked_transaction().map_err(e)?;
    if let Some(id) = replace {
        tx.execute("DELETE FROM convert_history WHERE id = ?1 AND expr <> ?2", params![id, expr]).map_err(e)?;
    }
    let found: Option<i64> = tx.query_row("SELECT id FROM convert_history WHERE expr = ?1", [expr], |r| r.get(0)).optional().map_err(e)?;
    let rec = match found {
        Some(id) => {
            // `replace` naming this very row: the same run, its result corrected (a copy of a ticking `now in tokyo`).
            let run = (replace != Some(id)) as i64;
            tx.execute("UPDATE convert_history SET result = ?2, copy = ?3, at = ?4, uses = uses + ?5 WHERE id = ?1", params![id, result, copy, now, run])
                .map_err(e)?;
            Recorded { id, created: false }
        }
        None => {
            tx.execute("INSERT INTO convert_history(expr, result, copy, at) VALUES (?1, ?2, ?3, ?4)", params![expr, result, copy, now]).map_err(e)?;
            Recorded { id: tx.last_insert_rowid(), created: true }
        }
    };
    tx.execute("DELETE FROM convert_history WHERE id NOT IN (SELECT id FROM convert_history ORDER BY at DESC, id DESC LIMIT ?1)", [KEEP])
        .map_err(e)?;
    tx.commit().map_err(e)?;
    Ok(rec)
}

fn list(conn: &Connection) -> rusqlite::Result<Vec<Entry>> {
    let mut st = conn.prepare("SELECT id, expr, result, copy, at, uses FROM convert_history ORDER BY at DESC, id DESC")?;
    let rows = st.query_map([], |r| Ok(Entry { id: r.get(0)?, expr: r.get(1)?, result: r.get(2)?, copy: r.get(3)?, at: r.get(4)?, uses: r.get(5)? }))?;
    rows.collect()
}

#[tauri::command]
pub fn convert_history(db: State<Db>) -> Result<Vec<Entry>, String> {
    list(&db.0.lock().unwrap()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn convert_record(db: State<Db>, expr: String, result: String, copy: String, replace: Option<i64>) -> Result<Recorded, String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    record(&db.0.lock().unwrap(), &expr, &result, &copy, now, replace)
}

#[tauri::command]
pub fn convert_delete(db: State<Db>, id: i64) -> Result<(), String> {
    db.0.lock().unwrap().execute("DELETE FROM convert_history WHERE id = ?1", [id]).map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn convert_clear(db: State<Db>) -> Result<(), String> {
    db.0.lock().unwrap().execute("DELETE FROM convert_history", []).map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        migrate(&c).unwrap(); // idempotent
        c
    }
    fn exprs(c: &Connection) -> Vec<String> {
        list(c).unwrap().into_iter().map(|e| e.expr).collect()
    }

    #[test]
    fn rerun_moves_to_top_and_counts() {
        let c = db();
        let a = record(&c, " 10 km to mi ", "6.21 mi", "6.21 mi", 1, None).unwrap();
        assert!(a.created);
        record(&c, "72f in c", "22.22 °C", "22.22 °C", 2, None).unwrap();
        let again = record(&c, "10 km to mi", "6.21 mi", "6.21 mi", 3, None).unwrap();
        assert_eq!(again, Recorded { id: a.id, created: false }, "trimmed, same row");
        assert_eq!(exprs(&c), ["10 km to mi", "72f in c"]);
        assert_eq!(list(&c).unwrap()[0].uses, 2);
    }

    #[test]
    fn draft_replaces_its_auto_recorded_entry() {
        let c = db();
        record(&c, "5 kg to lb", "11.02 lb", "11.02 lb", 1, None).unwrap();
        let m = record(&c, "10 km to m", "10000 m", "10000 m", 2, None).unwrap();
        let mi = record(&c, "10 km to mi", "6.21 mi", "6.21 mi", 3, Some(m.id)).unwrap();
        assert_eq!(exprs(&c), ["10 km to mi", "5 kg to lb"], "only the last of the draft");
        // Replacing with the same expression keeps the row (a copy right after the auto-record).
        record(&c, "10 km to mi", "6.21 mi", "6.21 mi", 4, Some(mi.id)).unwrap();
        assert_eq!(exprs(&c), ["10 km to mi", "5 kg to lb"]);
        // M9: a copy of a since-changed result rewrites that row with what was copied, without counting a second run.
        let t = record(&c, "now in tokyo", "10:00", "10:00", 5, None).unwrap();
        record(&c, "now in tokyo", "10:01", "10:01 copied", 6, Some(t.id)).unwrap();
        let row = list(&c).unwrap().into_iter().find(|r| r.id == t.id).unwrap();
        assert_eq!((row.result.as_str(), row.copy.as_str(), row.uses), ("10:01", "10:01 copied", 1));
    }

    #[test]
    fn capped_and_validated() {
        let c = db();
        for i in 0..KEEP + 5 {
            record(&c, &format!("{i} km to mi"), "x", "x", i, None).unwrap();
        }
        let l = list(&c).unwrap();
        assert_eq!(l.len(), KEEP as usize);
        assert_eq!((l[0].expr.as_str(), l.last().unwrap().expr.as_str()), ("204 km to mi", "5 km to mi"), "oldest dropped");
        assert!(record(&c, "  ", "x", "x", 0, None).is_err());
        assert!(record(&c, &"1".repeat(MAX_LEN + 1), "x", "x", 0, None).is_err());
        c.execute("DELETE FROM convert_history", []).unwrap();
        assert!(list(&c).unwrap().is_empty());
    }
}
