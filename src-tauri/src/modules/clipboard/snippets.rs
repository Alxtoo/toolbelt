//! CB-12: snippets, texts kept ready to copy. Name and text are sealed with the clipboard's keys (own field names); without
//! a usable key nothing is saved. Their own table: clearing or pruning the history never touches them.

use super::{copy_turn, e, off_ui, win, Captured, Keys, R, UNREADABLE, UNREADABLE_ERR};
use crate::Db;
use rusqlite::{params, Connection};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

const MAX_NAME: usize = 60; // characters
const MAX_TEXT: usize = 100 << 10; // bytes
const MAX_COUNT: i64 = 200;
const V: i64 = 1; // row format: sealed

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS snippets(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            v INTEGER NOT NULL,          -- row format: 1 = name and text sealed
            name BLOB NOT NULL,
            text BLOB NOT NULL,
            position INTEGER NOT NULL,
            created_at INTEGER NOT NULL, -- unix ms
            updated_at INTEGER NOT NULL
         );",
    )
}

#[derive(Serialize)]
pub struct Snippet {
    pub id: i64,
    pub name: String,
    /// Its start, for lists (`get` has the whole text).
    pub preview: String,
    /// False: sealed by another Windows account or PC, or damaged. It can only be deleted.
    pub readable: bool,
}

/// One row, decrypted. `plain` None: unreadable.
pub struct Row {
    pub id: i64,
    pub plain: Option<(String, String)>,
    pub created_at: i64,
    pub updated_at: i64,
}

fn open(keys: &Keys, v: i64, field: &str, blob: &[u8]) -> Option<String> {
    (v == V).then(|| keys.open(field, blob)).flatten().and_then(|b| String::from_utf8(b).ok())
}

/// The first `limit` snippets that are a `hit`, in order: none is decrypted after them.
fn rows_where(conn: &Connection, keys: &Keys, limit: usize, hit: impl Fn(&Row) -> bool) -> rusqlite::Result<Vec<Row>> {
    let mut st = conn.prepare("SELECT id, v, name, text, created_at, updated_at FROM snippets ORDER BY position, id")?;
    let r = st.query_map([], |r| {
        let v = r.get(1)?;
        let name = open(keys, v, "snippet.name", r.get_ref(2)?.as_blob().unwrap_or_default());
        let text = open(keys, v, "snippet.text", r.get_ref(3)?.as_blob().unwrap_or_default());
        Ok(Row { id: r.get(0)?, plain: name.zip(text), created_at: r.get(4)?, updated_at: r.get(5)? })
    })?;
    r.filter(|r| r.as_ref().map_or(true, &hit)).take(limit).collect()
}

/// Every snippet, in order.
pub fn rows(conn: &Connection, keys: &Keys) -> rusqlite::Result<Vec<Row>> {
    rows_where(conn, keys, usize::MAX, |_| true)
}

/// The first `limit` snippets whose name or text holds `query` (any case), in order. Unreadable ones only show without a
/// query.
pub(crate) fn search(conn: &Connection, keys: &Keys, query: &str, limit: usize) -> rusqlite::Result<Vec<Snippet>> {
    let q = query.to_lowercase();
    let hit = |r: &Row| q.is_empty() || r.plain.as_ref().is_some_and(|(n, t)| n.to_lowercase().contains(&q) || t.to_lowercase().contains(&q));
    let short = |r: Row| match r.plain {
        Some((name, text)) => Snippet { id: r.id, name, preview: text.chars().take(400).collect(), readable: true },
        None => Snippet { id: r.id, name: UNREADABLE.into(), preview: String::new(), readable: false },
    };
    Ok(rows_where(conn, keys, limit, hit)?.into_iter().map(short).collect())
}

/// Id and name of the first `limit`, for the Ctrl+Alt+V menu.
pub(super) fn names(conn: &Connection, keys: &Keys, limit: u32) -> rusqlite::Result<Vec<(i64, String)>> {
    let mut st = conn.prepare("SELECT id, v, name FROM snippets ORDER BY position, id LIMIT ?1")?;
    let r = st.query_map([limit], |r| {
        let name = open(keys, r.get(1)?, "snippet.name", r.get_ref(2)?.as_blob().unwrap_or_default());
        Ok((r.get(0)?, name.unwrap_or_else(|| UNREADABLE.into())))
    })?;
    r.collect()
}

pub(super) fn count(conn: &Connection) -> rusqlite::Result<u32> {
    conn.query_row("SELECT count(*) FROM snippets", [], |r| r.get(0))
}

fn get(conn: &Connection, keys: &Keys, id: i64) -> R<String> {
    let (v, blob): (i64, Vec<u8>) = conn.query_row("SELECT v, text FROM snippets WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(gone)?;
    open(keys, v, "snippet.text", &blob).ok_or_else(|| UNREADABLE_ERR.into())
}

fn gone(err: rusqlite::Error) -> String {
    match err {
        rusqlite::Error::QueryReturnedNoRows => "This snippet no longer exists".into(),
        err => err.to_string(),
    }
}

/// Adds (`id` None, at the end) or changes a snippet.
fn save(conn: &Connection, keys: &Keys, id: Option<i64>, name: &str, text: &str, now: i64) -> R<i64> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" "); // one line
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(format!("The name needs 1 to {MAX_NAME} characters"));
    }
    if text.trim().is_empty() {
        return Err("The text is empty".into());
    }
    if text.len() > MAX_TEXT {
        return Err("The text is too long (100 KB at most)".into());
    }
    let (sealed_name, sealed_text) = (keys.seal("snippet.name", name.as_bytes())?, keys.seal("snippet.text", text.as_bytes())?);
    if let Some(id) = id {
        let n = conn
            .execute("UPDATE snippets SET v = ?1, name = ?2, text = ?3, updated_at = ?4 WHERE id = ?5", params![V, sealed_name, sealed_text, now, id])
            .map_err(e)?;
        return if n == 1 { Ok(id) } else { Err(gone(rusqlite::Error::QueryReturnedNoRows)) };
    }
    if i64::from(count(conn).map_err(e)?) >= MAX_COUNT {
        return Err(format!("There can be {MAX_COUNT} snippets at most"));
    }
    conn.execute(
        "INSERT INTO snippets(v, name, text, position, created_at, updated_at)
         VALUES (?1, ?2, ?3, (SELECT coalesce(max(position), 0) + 1 FROM snippets), ?4, ?4)",
        params![V, sealed_name, sealed_text, now],
    )
    .map_err(e)?;
    Ok(conn.last_insert_rowid())
}

/// Moves a snippet to place `to` (0 = first).
fn place(conn: &Connection, id: i64, to: usize) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    let mut ids: Vec<i64> = {
        let mut st = tx.prepare("SELECT id FROM snippets ORDER BY position, id")?;
        let r = st.query_map([], |r| r.get(0))?;
        r.collect::<Result<_, _>>()?
    };
    let Some(from) = ids.iter().position(|&x| x == id) else { return Ok(()) };
    ids.remove(from);
    ids.insert(to.min(ids.len()), id);
    for (i, id) in ids.iter().enumerate() {
        tx.execute("UPDATE snippets SET position = ?1 WHERE id = ?2", params![i as i64 + 1, id])?;
    }
    tx.commit()
}

/// As it goes on the clipboard: Windows line breaks (the editor gives `\n`).
fn load(conn: &Connection, keys: &Keys, id: i64) -> R<Captured> {
    let text = get(conn, keys, id)?.replace("\r\n", "\n").replace('\n', "\r\n");
    Ok(Captured::Text { text, html: None })
}

/// Pastes a snippet into the window the flyout was opened from, through the same guard as a clip (CB-6).
async fn paste(app: &AppHandle, id: i64, session: u64) -> R<()> {
    let cap = load(&app.state::<Db>().0.lock().unwrap(), &app.state::<Keys>(), id)?;
    super::paste(app, cap, session).await
}

// ---------- commands ----------

#[tauri::command]
pub async fn snippet_list(app: AppHandle, query: String) -> R<Vec<Snippet>> {
    off_ui(move || search(&app.state::<Db>().0.lock().unwrap(), &app.state::<Keys>(), &query, usize::MAX).map_err(e)).await
}

#[tauri::command]
pub fn snippet_get(db: State<Db>, keys: State<Keys>, id: i64) -> R<String> {
    get(&db.0.lock().unwrap(), &keys, id)
}

#[tauri::command]
pub fn snippet_save(app: AppHandle, db: State<Db>, keys: State<Keys>, id: Option<i64>, name: String, text: String) -> R<i64> {
    let id = save(&db.0.lock().unwrap(), &keys, id, &name, &text, super::now_ms())?;
    app.emit("snippets-changed", ()).map_err(e)?;
    Ok(id)
}

#[tauri::command]
pub fn snippet_delete(app: AppHandle, db: State<Db>, id: i64) -> R<()> {
    db.0.lock().unwrap().execute("DELETE FROM snippets WHERE id = ?1", [id]).map_err(e)?;
    app.emit("snippets-changed", ()).map_err(e)
}

#[tauri::command]
pub fn snippet_move(app: AppHandle, db: State<Db>, id: i64, to: usize) -> R<()> {
    place(&db.0.lock().unwrap(), id, to).map_err(e)?;
    app.emit("snippets-changed", ()).map_err(e)
}

/// The search bar (FL-3): `paste` a snippet.
#[tauri::command]
pub async fn snippet_paste(app: AppHandle, id: i64, session: u64) -> R<()> {
    paste(&app, id, session).await
}

/// Puts a snippet on the clipboard. Our own write, so the history doesn't record it (CB-7).
#[tauri::command]
pub async fn snippet_copy(app: AppHandle, id: i64) -> R<()> {
    copy_turn(move || {
        let cap = load(&app.state::<Db>().0.lock().unwrap(), &app.state::<Keys>(), id)?;
        win::write(&cap).map(drop)
    })
    .await
}

#[cfg(test)]
pub(crate) fn test_save(conn: &Connection, keys: &Keys, name: &str, text: &str) -> i64 {
    save(conn, keys, None, name, text, 1).unwrap()
}

#[cfg(test)]
mod tests {
    use super::super::{crypt, migrate, prune, store};
    use super::*;

    fn db() -> (Connection, Keys) {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        let k = crypt::test_keys(&c);
        (c, k)
    }
    fn order(c: &Connection, k: &Keys) -> Vec<String> {
        search(c, k, "", usize::MAX).unwrap().into_iter().map(|s| s.name).collect()
    }

    /// Encryption at rest: name and text are sealed in every row and in the file; no key, nothing saved.
    #[test]
    fn sealed_or_not_saved() {
        let d = crate::log::test_dir("snippets");
        let path = d.join("toolbelt.db");
        let c = Connection::open(&path).unwrap();
        migrate(&c).unwrap();
        let k = crypt::test_keys(&c);
        let id = save(&c, &k, None, "SNIPNAME-1", "SNIPTEXT-1", 1).unwrap();
        save(&c, &k, Some(id), "SNIPNAME-2", "SNIPTEXT-2", 2).unwrap();
        assert!(save(&c, &Keys::none(), None, "SNIPNAME-3", "SNIPTEXT-3", 3).is_err());
        assert!(save(&c, &Keys::none(), Some(id), "SNIPNAME-3", "SNIPTEXT-3", 3).is_err());
        assert_eq!(count(&c).unwrap(), 1);
        assert_eq!(get(&c, &k, id).unwrap(), "SNIPTEXT-2");
        let types: (String, String) = c.query_row("SELECT typeof(name), typeof(text) FROM snippets", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(types, ("blob".into(), "blob".into()));
        drop(c);
        for f in std::fs::read_dir(&d).unwrap().flatten() {
            let bytes = std::fs::read(f.path()).unwrap();
            assert!(!bytes.windows(4).any(|w| w == b"SNIP"), "plaintext in {:?}", f.file_name());
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn limits() {
        let (c, k) = db();
        let add = |name: &str, text: &str| save(&c, &k, None, name, text, 1);
        assert!(add(" ", "x").is_err() && add("x", " \n").is_err());
        assert!(add(&"é".repeat(60), "x").is_ok() && add(&"é".repeat(61), "x").is_err());
        assert!(add("x", &"a".repeat(MAX_TEXT)).is_ok() && add("x", &"a".repeat(MAX_TEXT + 1)).is_err());
        add("  two\nlines ", "x").unwrap();
        assert_eq!(order(&c, &k).last().unwrap(), "two lines");
        for i in 3..MAX_COUNT {
            add(&i.to_string(), "x").unwrap();
        }
        assert!(add("one too many", "x").is_err());
        let first = search(&c, &k, "", usize::MAX).unwrap()[0].id;
        assert!(save(&c, &k, Some(first), "still editable", "x", 2).is_ok());
        assert!(save(&c, &k, Some(9999), "gone", "x", 2).is_err());
    }

    #[test]
    fn order_search_and_menu() {
        let (c, k) = db();
        let ids: Vec<i64> = ["a", "b", "c", "d"].iter().map(|n| save(&c, &k, None, n, &format!("Text of {n}"), 1).unwrap()).collect();
        place(&c, ids[3], 0).unwrap();
        assert_eq!(order(&c, &k), ["d", "a", "b", "c"]);
        place(&c, ids[3], 2).unwrap();
        assert_eq!(order(&c, &k), ["a", "b", "d", "c"]);
        place(&c, ids[0], 99).unwrap();
        place(&c, 9999, 0).unwrap();
        assert_eq!(order(&c, &k), ["b", "d", "c", "a"]);
        c.execute("DELETE FROM snippets WHERE id = ?1", [ids[2]]).unwrap();
        save(&c, &k, None, "É", "x", 1).unwrap();
        assert_eq!(order(&c, &k), ["b", "d", "a", "É"], "a new one goes last");
        assert_eq!(search(&c, &k, "TEXT OF D", usize::MAX).unwrap()[0].name, "d");
        assert_eq!(search(&c, &k, "é", usize::MAX).unwrap().len(), 1);
        let first = |n| search(&c, &k, "text of", n).unwrap().into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!((first(2), first(0)), (vec!["b".to_string(), "d".to_string()], vec![]), "stops at the limit");
        assert_eq!(names(&c, &k, 2).unwrap(), [(ids[1], "b".to_string()), (ids[3], "d".to_string())]);
        // Another account's key: listed as unreadable, never misread, matches no search.
        let other = db().1;
        let l = search(&c, &other, "", usize::MAX).unwrap();
        assert!(l.iter().all(|s| !s.readable && s.name == UNREADABLE && s.preview.is_empty()) && l.len() == 4);
        assert!(search(&c, &other, "a", usize::MAX).unwrap().is_empty());
        assert_eq!(get(&c, &other, ids[1]).err().as_deref(), Some(UNREADABLE_ERR));
    }

    #[test]
    fn history_never_touches_snippets() {
        let (c, k) = db();
        let id = save(&c, &k, None, "keep", "one\ntwo\r\nthree", 1).unwrap();
        for i in 0..5 {
            store(&c, &k, &Captured::Text { text: i.to_string(), html: None }, 2, i).unwrap();
        }
        prune(&c, 0).unwrap();
        c.execute("DELETE FROM clips", []).unwrap();
        assert_eq!(order(&c, &k), ["keep"]);
        assert!(matches!(load(&c, &k, id).unwrap(), Captured::Text { text, html: None } if text == "one\r\ntwo\r\nthree"));
        assert_eq!(c.query_row("SELECT count(*) FROM clips", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "copying adds no item");
    }
}
