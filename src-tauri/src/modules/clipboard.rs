//! Clipboard history (M1): capture via WM_CLIPBOARDUPDATE, store in SQLite, paste back.

mod crypt;
pub mod images;
pub mod quick;
pub mod snippets;
mod win;

pub use crypt::Keys;
#[cfg(test)]
pub(crate) use crypt::test_keys;
pub use win::{clear_if_ours, focus, resume_private, shutdown_private, superseded, write, write_private, PrivateWrite};

use crate::{logln, AppState, Db};
use rusqlite::types::ValueRef;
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
    /// CB-10: the search matched the text in this image, not its label: that text around the match.
    found: Option<String>,
}

#[derive(Serialize)]
pub struct Collection {
    id: i64,
    name: String,
    count: i64,
}

/// Shown instead of an item that can't be decrypted (another Windows account or PC, or damaged data). Never deleted
/// for that: it stays until the user deletes it or the history limit prunes it like any other item.
pub const UNREADABLE: &str = "Unreadable item: encrypted by another Windows account or PC, or damaged";
const UNREADABLE_ERR: &str = "This item can't be decrypted on this Windows account";

/// Row format (`clips.v`): 0 = plaintext (before 0.6), 1 = text/html/data sealed by `Keys` (CB-5). Any other value
/// (a newer format) reads as unreadable, never as plaintext.
const V_SEALED: i64 = 1;

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        &format!(
            // CB-5: freed pages and cells are zeroed on this connection from now on (the table rebuild, sealing old
            // rows, deleted clips), so no plaintext lingers in the free list.
            "PRAGMA secure_delete = ON;
             PRAGMA foreign_keys = ON;
             {CLIPS}
             CREATE INDEX IF NOT EXISTS clips_created ON clips(created_at);
             CREATE TABLE IF NOT EXISTS collections(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS collection_items(
                collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
                clip_id INTEGER NOT NULL REFERENCES clips(id) ON DELETE CASCADE,
                PRIMARY KEY(collection_id, clip_id)
             );"
        ),
    )?;
    // 0.6 (CB-5): row format and keyed content hash. Existing rows are plaintext (v = 0) until encrypt_legacy.
    let has = |col: &str| conn.query_row("SELECT count(*) FROM pragma_table_info('clips') WHERE name = ?1", [col], |r| r.get::<_, i64>(0)).map(|n| n > 0);
    if !has("v")? {
        conn.execute_batch("ALTER TABLE clips ADD COLUMN v INTEGER NOT NULL DEFAULT 0")?;
    }
    if !has("mac")? {
        conn.execute_batch("ALTER TABLE clips ADD COLUMN mac BLOB")?;
    }
    autoincrement(conn)?;
    // 0.8 (CB-9, CB-10, CB-12): new tables only, so an older Toolbelt still opens the file.
    images::migrate(conn)?;
    snippets::migrate(conn)?;
    crypt::migrate(conn)
}

const CLIPS: &str = "CREATE TABLE IF NOT EXISTS clips(
    id INTEGER PRIMARY KEY AUTOINCREMENT, -- never reused (L2): a stale selection can't act on a newer clip
    kind TEXT NOT NULL,          -- text | html | files | image
    text TEXT NOT NULL,          -- plain text / newline-joined paths / image label (v = 1: sealed BLOB)
    html TEXT,                   -- (v = 1: sealed BLOB)
    data BLOB,                   -- PNG for images (v = 1: sealed)
    pinned INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL, -- unix ms
    v INTEGER NOT NULL DEFAULT 0, -- row format, see V_SEALED
    mac BLOB                     -- keyed hash of the content (dedupe)
);";

/// L2: rebuilds a pre-0.6 `clips` table (plain INTEGER PRIMARY KEY, which reuses the highest deleted id) with
/// AUTOINCREMENT, in one transaction (SQLite's documented table-rebuild steps; ids and collections are kept).
fn autoincrement(conn: &Connection) -> rusqlite::Result<()> {
    let sql: String = conn.query_row("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'clips'", [], |r| r.get(0))?;
    if sql.to_ascii_uppercase().contains("AUTOINCREMENT") {
        return Ok(());
    }
    conn.execute_batch("PRAGMA foreign_keys = OFF")?; // no-op inside a transaction, so set before it
    let r = (|| {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(&format!(
            "{}
             INSERT INTO clips_new(id, kind, text, html, data, pinned, created_at, v, mac)
               SELECT id, kind, text, html, data, pinned, created_at, v, mac FROM clips;
             DROP TABLE clips;
             ALTER TABLE clips_new RENAME TO clips;
             CREATE INDEX IF NOT EXISTS clips_created ON clips(created_at);",
            CLIPS.replace("clips(", "clips_new(")
        ))?;
        tx.commit()
    })();
    conn.execute_batch("PRAGMA foreign_keys = ON")?;
    r
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// A stored field as plaintext bytes: Ok(None) for NULL, Err if it can't be read (wrong key, tampered, unknown format).
fn field(keys: &Keys, v: i64, name: &str, val: ValueRef) -> Result<Option<Vec<u8>>, ()> {
    match (v, val) {
        (_, ValueRef::Null) => Ok(None),
        (0, ValueRef::Text(b) | ValueRef::Blob(b)) => Ok(Some(b.to_vec())),
        (V_SEALED, ValueRef::Blob(b)) => keys.open(name, b).map(Some).ok_or(()),
        _ => Err(()),
    }
}

fn field_str(keys: &Keys, v: i64, name: &str, val: ValueRef) -> Result<Option<String>, ()> {
    field(keys, v, name, val)?.map(|b| String::from_utf8(b).map_err(|_| ())).transpose()
}

/// A capture's kind and fields, as stored.
fn parts(c: &Captured) -> (&'static str, String, Option<&str>, Option<&[u8]>) {
    match c {
        Captured::Text { text, html: Some(h) } => ("html", text.clone(), Some(h.as_str()), None),
        Captured::Text { text, html: None } => ("text", text.clone(), None, None),
        Captured::Files(f) => ("files", f.join("\n"), None, None),
        Captured::Image { png, w, h } => ("image", format!("Image {w}×{h}"), None, Some(png.as_slice())),
    }
}

fn mac(keys: &Keys, kind: &str, text: &str, html: Option<&str>, data: Option<&[u8]>) -> Result<Vec<u8>, String> {
    keys.mac(&[Some(kind.as_bytes()), Some(text.as_bytes()), html.map(str::as_bytes), data])
}

/// Inserts a capture (sealed), collapsing it into the newest row if identical (same keyed hash: timestamp bump),
/// then prunes unpinned, uncollected rows beyond `limit`. Nothing is stored if it can't be encrypted.
pub fn store(conn: &Connection, keys: &Keys, c: &Captured, limit: u32, now: i64) -> Result<i64, String> {
    let (kind, text, html, data) = parts(c);
    let mac = mac(keys, kind, &text, html, data)?;
    let e = |e: rusqlite::Error| e.to_string();
    let dup: Option<i64> = conn
        .query_row(
            "SELECT id FROM clips WHERE id = (SELECT id FROM clips ORDER BY created_at DESC, id DESC LIMIT 1)
               AND kind = ?1 AND mac = ?2",
            params![kind, mac],
            |r| r.get(0),
        )
        .optional()
        .map_err(e)?;
    let id = match dup {
        Some(id) => {
            conn.execute("UPDATE clips SET created_at = ?1 WHERE id = ?2", params![now, id]).map_err(e)?;
            id
        }
        None => {
            let text = keys.seal("text", text.as_bytes())?;
            let html = html.map(|h| keys.seal("html", h.as_bytes())).transpose()?;
            let data = data.map(|d| keys.seal("data", d)).transpose()?;
            conn.execute(
                "INSERT INTO clips(kind, v, text, html, data, mac, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![kind, V_SEALED, text, html, data, mac, now],
            )
            .map_err(e)?;
            conn.last_insert_rowid()
        }
    };
    prune(conn, limit).map_err(e)?;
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

/// Encrypts the plaintext rows left by 0.5 and earlier (v = 0) in one transaction: an interruption leaves them all as
/// they were. A row that can't be read as plaintext is left alone (shown as unreadable). Returns (sealed, skipped).
pub fn encrypt_legacy(conn: &Connection, keys: &Keys) -> Result<(usize, usize), String> {
    encrypt_legacy_until(conn, keys, usize::MAX)
}

/// `meta` key set in the sealing transaction: the file may still hold the old plaintext (freed pages, WAL) until
/// `compact_pending` has run VACUUM and truncated the WAL.
const COMPACT_PENDING: &str = "clip_compact_pending";

/// R2-03: VACUUM once and truncate a WAL after sealing, so no copy of the old plaintext stays in the file (the rebuild and
/// the updates freed pages that held it). Runs while the flag set with the seal is there, so an interrupted or failed
/// compaction is retried at the next start; the flag is cleared only once both steps worked. Ok(true): compacted now.
fn compact_pending(conn: &Connection) -> Result<bool, String> {
    let e = |e: rusqlite::Error| e.to_string();
    let has_meta: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta')", [], |r| r.get(0)).map_err(e)?;
    if !has_meta || !conn.query_row("SELECT EXISTS(SELECT 1 FROM meta WHERE key = ?1)", [COMPACT_PENDING], |r| r.get::<_, bool>(0)).map_err(e)? {
        return Ok(false);
    }
    conn.execute_batch("VACUUM").map_err(|err| format!("VACUUM failed: {err}"))?;
    // (busy, log frames, checkpointed frames); busy = 1: a reader kept it from finishing, the WAL may still hold plaintext.
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0)).map_err(e)?;
    if busy != 0 {
        return Err("WAL checkpoint busy".into());
    }
    conn.execute("DELETE FROM meta WHERE key = ?1", [COMPACT_PENDING]).map_err(e)?;
    Ok(true)
}

/// `crash_after`: tests simulate an interruption after that many rows.
fn encrypt_legacy_until(conn: &Connection, keys: &Keys, crash_after: usize) -> Result<(usize, usize), String> {
    let e = |e: rusqlite::Error| e.to_string();
    let tx = conn.unchecked_transaction().map_err(e)?;
    let ids: Vec<i64> = {
        let mut st = tx.prepare("SELECT id FROM clips WHERE v = 0").map_err(e)?;
        let r = st.query_map([], |r| r.get(0)).map_err(e)?;
        r.collect::<Result<_, _>>().map_err(e)?
    };
    let (mut sealed, mut skipped) = (0, 0);
    for (i, id) in ids.into_iter().enumerate() {
        if i == crash_after {
            return Err("simulated interruption".into()); // the transaction rolls back on drop
        }
        // One row at a time: images can be large.
        let row = tx
            .query_row("SELECT kind, text, html, data FROM clips WHERE id = ?1", [id], |r| {
                let plain = (|| {
                    let text = match r.get_ref(1)? {
                        ValueRef::Text(b) => String::from_utf8(b.to_vec()).ok(),
                        _ => None,
                    };
                    let html = match r.get_ref(2)? {
                        ValueRef::Null => Some(None),
                        ValueRef::Text(b) => String::from_utf8(b.to_vec()).ok().map(Some),
                        _ => None,
                    };
                    let data = match r.get_ref(3)? {
                        ValueRef::Null => Some(None),
                        ValueRef::Blob(b) => Some(Some(b.to_vec())),
                        _ => None,
                    };
                    Ok::<_, rusqlite::Error>(text.zip(html).zip(data))
                })()?;
                Ok((r.get::<_, String>(0)?, plain))
            })
            .map_err(e)?;
        let (kind, Some(((text, html), data))) = row else {
            skipped += 1;
            continue;
        };
        let m = mac(keys, &kind, &text, html.as_deref(), data.as_deref())?;
        let text = keys.seal("text", text.as_bytes())?;
        let html = html.map(|h| keys.seal("html", h.as_bytes())).transpose()?;
        let data = data.map(|d| keys.seal("data", &d)).transpose()?;
        tx.execute(
            "UPDATE clips SET v = ?1, text = ?2, html = ?3, data = ?4, mac = ?5 WHERE id = ?6 AND v = 0",
            params![V_SEALED, text, html, data, m, id],
        )
        .map_err(e)?;
        sealed += 1;
    }
    if sealed > 0 {
        // Same transaction as the seal (R2-03): committed sealed rows always come with a pending compaction.
        tx.execute_batch("CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)").map_err(e)?;
        tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES (?1, '1')", [COMPACT_PENDING]).map_err(e)?;
    }
    tx.commit().map_err(e)?;
    Ok((sealed, skipped))
}

/// The columns `clip` maps.
const CLIP_ROWS: &str = "SELECT c.id, c.kind, c.v, c.text, c.pinned, c.created_at,
        (SELECT group_concat(collection_id) FROM collection_items WHERE clip_id = c.id)
 FROM clips c";

/// A `CLIP_ROWS` row with its decrypted text (None: unreadable), cut short for a list.
fn clip(r: &rusqlite::Row, text: Option<String>) -> rusqlite::Result<Clip> {
    let colls: Option<String> = r.get(6)?;
    Ok(Clip {
        id: r.get(0)?,
        kind: r.get(1)?,
        text: text.map(|t| t.chars().take(400).collect()).unwrap_or_else(|| UNREADABLE.into()),
        pinned: r.get(4)?,
        created_at: r.get(5)?,
        collections: colls.map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default(),
        found: None,
    })
}

/// `filter`: "recent" | "pinned" | "collection:<id>". The search (substring, case-insensitive) runs here over the
/// decrypted text, and the text found in images (CB-10): the database only holds ciphertext. Unreadable items match no
/// search. `found` is the whole text of an image still to be searched: `excerpts` does it, without the database.
fn candidates(conn: &Connection, keys: &Keys, query: &str, filter: &str) -> rusqlite::Result<Vec<Clip>> {
    let coll: i64 = filter.strip_prefix("collection:").and_then(|s| s.parse().ok()).unwrap_or(-1);
    let q = query.to_lowercase();
    let mut stmt = conn.prepare(&format!(
        "{CLIP_ROWS}
         WHERE (?1 != 'pinned' OR c.pinned = 1)
           AND (?2 < 0 OR c.id IN (SELECT clip_id FROM collection_items WHERE collection_id = ?2))
         ORDER BY c.created_at DESC, c.id DESC",
    ))?;
    let mut rows = stmt.query(params![filter, coll])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let text = field_str(keys, r.get(2)?, "text", r.get_ref(3)?).ok().flatten();
        let mut found = None;
        match &text {
            Some(t) if !q.is_empty() && !t.to_lowercase().contains(&q) => {
                if r.get_ref(1)?.as_str()? == "image" {
                    found = images::text(conn, keys, r.get(0)?)?;
                }
                if found.is_none() {
                    continue;
                }
            }
            None if !q.is_empty() => continue,
            _ => {}
        }
        out.push(Clip { found, ..clip(r, text)? });
    }
    Ok(out)
}

/// Drops the images whose text doesn't hold `query`; the others get an excerpt around it.
fn excerpts(clips: Vec<Clip>, query: &str) -> Vec<Clip> {
    let q = query.to_lowercase();
    let cut = |c: Clip| match &c.found {
        Some(t) => images::excerpt(t, &q, 120).map(|x| Clip { found: Some(x), ..c }),
        None => Some(c),
    };
    clips.into_iter().filter_map(cut).collect()
}

#[cfg(test)]
fn list(conn: &Connection, keys: &Keys, query: &str, filter: &str) -> rusqlite::Result<Vec<Clip>> {
    Ok(excerpts(candidates(conn, keys, query, filter)?, query))
}

/// A row's kind, pin, time and plaintext (`with_data`: the image bytes too). Err(()) inside: unreadable.
pub struct Row {
    pub kind: String,
    pub pinned: bool,
    pub created_at: i64,
    pub plain: Result<(String, Option<String>, Option<Vec<u8>>), ()>,
}

pub fn read(conn: &Connection, keys: &Keys, id: i64, with_data: bool) -> rusqlite::Result<Row> {
    conn.query_row(
        "SELECT kind, pinned, created_at, v, text, html, CASE WHEN ?2 THEN data END FROM clips WHERE id = ?1",
        params![id, with_data],
        |r| {
            let v: i64 = r.get(3)?;
            let (t, h, d) = (r.get_ref(4)?, r.get_ref(5)?, r.get_ref(6)?);
            let plain = (|| -> Result<_, ()> {
                Ok((field_str(keys, v, "text", t)?.ok_or(())?, field_str(keys, v, "html", h)?, field(keys, v, "data", d)?))
            })();
            Ok(Row { kind: r.get(0)?, pinned: r.get(1)?, created_at: r.get(2)?, plain })
        },
    )
}

/// Every clip id, newest first (for the export).
pub fn ids(conn: &Connection) -> rusqlite::Result<Vec<i64>> {
    let mut st = conn.prepare("SELECT id FROM clips ORDER BY created_at DESC, id DESC")?;
    let r = st.query_map([], |r| r.get(0))?;
    r.collect()
}

fn load(conn: &Connection, keys: &Keys, id: i64) -> Result<Captured, String> {
    let row = read(conn, keys, id, true).map_err(e)?;
    let (text, html, data) = row.plain.map_err(|_| UNREADABLE_ERR.to_string())?;
    Ok(match row.kind.as_str() {
        "files" => Captured::Files(text.lines().map(String::from).collect()),
        "image" => Captured::Image { png: data.ok_or(UNREADABLE_ERR)?, w: 0, h: 0 },
        _ => Captured::Text { text, html },
    })
}

/// CB-11: the item as plain text: rich text without its formatting, files as their paths (one per line), an image as the
/// text found in it.
fn load_plain(conn: &Connection, keys: &Keys, id: i64) -> Result<Captured, String> {
    let row = read(conn, keys, id, false).map_err(e)?;
    let (text, ..) = row.plain.map_err(|_| UNREADABLE_ERR.to_string())?;
    let text = match row.kind.as_str() {
        "files" => text.lines().collect::<Vec<_>>().join("\r\n"),
        "image" => match images::text(conn, keys, id).map_err(e)? {
            Some(t) if t.is_empty() => return Err("No text found in this image".into()),
            Some(t) => t,
            None => return Err("This image's text hasn't been read (Settings → Clipboard)".into()),
        },
        _ => text,
    };
    Ok(Captured::Text { text, html: None })
}

/// What a copy or paste of clip `id` puts on the clipboard.
fn to_write(app: &AppHandle, id: i64, plain: bool) -> R<Captured> {
    let db = app.state::<Db>();
    let conn = db.0.lock().unwrap();
    if plain { load_plain(&conn, &app.state::<Keys>(), id) } else { load(&conn, &app.state::<Keys>(), id) }
}

// ---------- background task ----------

pub fn setup(app: &AppHandle) {
    let keys = {
        let db = app.state::<Db>();
        let conn = db.0.lock().unwrap();
        migrate(&conn).expect("clipboard migration");
        let keys = Keys::load(&conn, &crypt::protect, &crypt::unprotect).unwrap_or_else(|err| {
            logln!("clipboard: encryption unavailable, new items aren't saved: {err}");
            Keys::none()
        });
        let legacy: i64 = conn.query_row("SELECT count(*) FROM clips WHERE v = 0", [], |r| r.get(0)).unwrap_or(0);
        // In place only once this start's backup is safe (BK-1): the backup still has the plaintext rows.
        let backed_up = app.try_state::<crate::backup::Startup>().is_some_and(|s| s.0.ok());
        if legacy > 0 && keys.ready() && backed_up {
            match encrypt_legacy(&conn, &keys) {
                Ok((n, skipped)) => logln!("clipboard: encrypted {n} item(s) from before 0.6, {skipped} unreadable left as they are"),
                Err(err) => logln!("clipboard: encrypting old items failed, will retry next start: {err}"),
            }
        } else if legacy > 0 {
            logln!("clipboard: {legacy} item(s) from before 0.6 stay unencrypted until a start with a good backup and a key");
        }
        // After sealing now, or retrying one an earlier start sealed but couldn't compact.
        match compact_pending(&conn) {
            Ok(true) => logln!("clipboard: compacted the database after encrypting old items"),
            Ok(false) => {}
            Err(err) => logln!("clipboard: compacting after encryption failed, will retry next start: {err}"),
        }
        keys
    };
    let ready = keys.ready();
    app.manage(keys);
    let (on, read_text) = {
        let st = app.state::<AppState>();
        let c = st.config.lock().unwrap();
        (c.enabled("clipboard"), c.clipboard_ocr)
    };
    images::setup(app, on && ready, read_text);
    // An isolated test instance never records the user's real clipboard.
    let listen = on && !crate::config::isolated();
    let app = app.clone();
    // The window is created even when capture is off: it owns private writes (mail codes, MC-5).
    win::start_listener(listen, move |cap| {
        let limit = app.state::<AppState>().config.lock().unwrap().history_limit;
        let r = store(&app.state::<Db>().0.lock().unwrap(), &app.state::<Keys>(), &cap, limit, now_ms());
        match r {
            Ok(_) => {
                let _ = app.emit("clips-changed", ());
                if matches!(cap, Captured::Image { .. }) {
                    images::wake(&app);
                }
            }
            Err(err) => logln!("clipboard store failed: {err}"),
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
        store(&app.state::<Db>().0.lock().unwrap(), &app.state::<Keys>(), &cap, limit, now_ms())?;
        let _ = app.emit("clips-changed", ());
    }
    Ok(())
}

// ---------- commands ----------

type R<T> = Result<T, String>;
fn e<E: ToString>(err: E) -> String {
    err.to_string()
}

/// Runs `f` off the UI thread (many rows to decrypt, images to convert).
pub(crate) async fn off_ui<T: Send + 'static>(f: impl FnOnce() -> R<T> + Send + 'static) -> R<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(e)?
}

#[tauri::command]
pub async fn clip_list(app: AppHandle, query: String, filter: String) -> R<Vec<Clip>> {
    off_ui(move || {
        let clips = candidates(&app.state::<Db>().0.lock().unwrap(), &app.state::<Keys>(), &query, &filter).map_err(e)?;
        Ok(excerpts(clips, &query))
    })
    .await
}

/// Full text (the list truncates it) and HTML source, for the preview pane; for an image, the text found in it (None:
/// not read, empty: none found).
#[tauri::command]
pub fn clip_detail(db: State<Db>, keys: State<Keys>, id: i64) -> R<(String, Option<String>, Option<String>)> {
    let conn = db.0.lock().unwrap();
    let row = read(&conn, &keys, id, false).map_err(e)?;
    let found = if row.kind == "image" { images::text(&conn, &keys, id).map_err(e)? } else { None };
    Ok(row.plain.map(|(t, h, _)| (t, h, found)).unwrap_or_else(|_| (UNREADABLE.into(), None, None)))
}

/// PNG bytes, returned raw (ArrayBuffer on the JS side).
#[tauri::command]
pub async fn clip_image(app: AppHandle, id: i64) -> R<tauri::ipc::Response> {
    off_ui(move || {
        let row = read(&app.state::<Db>().0.lock().unwrap(), &app.state::<Keys>(), id, true).map_err(e)?;
        if row.kind != "image" {
            return Err("Not an image".into());
        }
        let png = row.plain.ok().and_then(|p| p.2).ok_or(UNREADABLE_ERR)?;
        Ok(tauri::ipc::Response::new(png))
    })
    .await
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

/// Every copy command (clips, snippets, the Ctrl+Alt+V menu) runs in here, off the UI thread, one at a time in the order
/// asked for: a slow image never lands after a newer copy.
async fn copy_turn(f: impl FnOnce() -> R<()> + Send + 'static) -> R<()> {
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = TURN.lock().await;
    off_ui(f).await
}

/// Main window: put the item (`plain`: its text only, CB-11) on the clipboard only.
#[tauri::command]
pub async fn clip_copy(app: AppHandle, id: i64, plain: bool) -> R<()> {
    copy_turn(move || win::write(&to_write(&app, id, plain)?).map(drop)).await
}

/// Flyout: `paste` a clip (`plain`: its text only, CB-11). An item that can't be read fails here, before the paste
/// target is claimed, so the same flyout can still paste another one.
#[tauri::command]
pub async fn clip_paste(app: AppHandle, id: i64, session: u64, plain: bool) -> R<()> {
    paste(&app, to_write(&app, id, plain)?, session).await
}

/// CB-6: puts the item on the clipboard, hides the flyout, refocuses the previous window, sends Ctrl+V.
/// H2: Ctrl+V only once that window is in the foreground again and the clipboard still holds this item (checked
/// right before sending); otherwise nothing is sent, a toast says why, and the item stays on the clipboard.
/// `session` is the flyout session (the `flyout-shown` payload) the click came from: the target is claimed at entry,
/// once, and only while that session is still open, so a delayed call can't paste into an older or newer target.
/// R2-01: the session is carried to the end. A stale call touches nothing; the flyout is hidden only if that session is
/// still open after the clipboard write, and the refocus and Ctrl+V happen only while no newer flyout has opened.
pub(crate) async fn paste(app: &AppHandle, cap: Captured, session: u64) -> R<()> {
    let state = app.state::<AppState>();
    let Some(target) = state.paste.lock().unwrap().claim(session) else { return Ok(()) };
    let ours = win::write(&cap)?;
    let block = match crate::hide_flyout_for(app, session, target).await {
        None => Err(win::PasteBlock::Superseded),
        Some(marker) => {
            let unchanged = || state.paste.lock().unwrap().unchanged(marker);
            if target != 0 && unchanged() {
                for _ in 0..30 {
                    if win::foreground() == target {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
                tokio::time::sleep(std::time::Duration::from_millis(30)).await; // let the target settle its focus
            }
            // Checked and sent under the lock: a flyout opening now waits until Ctrl+V is out.
            let p = state.paste.lock().unwrap();
            let r = if p.unchanged(marker) { win::paste_guard(target, win::foreground(), ours, win::sequence()) } else { Err(win::PasteBlock::Superseded) };
            if r.is_ok() {
                win::send_ctrl_v();
            }
            r
        }
    };
    match block {
        Ok(()) => {}
        Err(why) => {
            logln!("clipboard: paste not sent ({why:?})");
            let body = match why {
                win::PasteBlock::NoTarget => "No window to paste into.",
                win::PasteBlock::NotFocused => "Couldn't switch back to the window.",
                win::PasteBlock::ClipboardChanged => "The clipboard changed in the meantime.",
                win::PasteBlock::Superseded => "The flyout was closed or reopened first.",
            };
            let xml = format!(
                r#"<toast><visual><binding template="ToastGeneric"><text>Not pasted</text><text>{body} The item is on the clipboard: press Ctrl+V.</text></binding></visual><audio silent="true"/></toast>"#
            );
            if let Err(e) = super::timers::show_toast(app, &xml, None) {
                logln!("clipboard: paste toast failed: {e}");
            }
        }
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

    fn db() -> (Connection, Keys) {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        let k = crypt::test_keys(&c);
        (c, k)
    }
    fn text(s: &str) -> Captured {
        Captured::Text { text: s.into(), html: None }
    }
    fn count(c: &Connection) -> i64 {
        c.query_row("SELECT count(*) FROM clips", [], |r| r.get(0)).unwrap()
    }

    /// CB-7: one turn for the three copy commands, first asked first served.
    #[test]
    fn copies_land_in_the_order_asked_for() {
        let landed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let copy = |name: &'static str, ms: u64| {
            let l = landed.clone();
            copy_turn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                l.lock().unwrap().push(name);
                Ok(())
            })
        };
        tauri::async_runtime::block_on(async {
            let _ = tokio::join!(copy("image", 80), copy("snippet", 20), copy("menu", 0));
        });
        assert_eq!(*landed.lock().unwrap(), ["image", "snippet", "menu"]);
        let sources = [
            (include_str!("clipboard.rs"), "clip_copy"),
            (include_str!("clipboard/snippets.rs"), "snippet_copy"),
            (include_str!("clipboard/quick.rs"), "quick_copy"),
        ];
        for (src, name) in sources {
            let body = src.split(&format!("pub async fn {name}(")).nth(1).unwrap().lines().nth(1).unwrap();
            assert!(body.contains("copy_turn(move ||"), "{name} takes its turn");
        }
    }

    #[test]
    fn consecutive_duplicates_collapse() {
        let (c, k) = db();
        let store = |c: &Connection, cap: &Captured, limit, now| store(c, &k, cap, limit, now);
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
        let (c, k) = db();
        let store = |c: &Connection, cap: &Captured, limit, now| store(c, &k, cap, limit, now);
        let list = |c: &Connection, q: &str, f: &str| list(c, &k, q, f);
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
        assert!(win::read(None, &Default::default()).unwrap().is_none(), "CB-3 must skip a private write");
        // MC-5 expiry: cleared only while the clipboard still holds our write (marker nonce).
        assert_eq!(win::clear_if_ours(&ours), Ok(true));
        assert_eq!(win::read_text(), None, "cleared");
        let first = win::write_private("TB-TEST-111111", &|| true).unwrap();
        let second = win::write_private("TB-TEST-222222", &|| true).unwrap();
        assert_eq!(win::clear_if_ours(&first), Ok(false), "an older code's expiry leaves a newer write alone");
        assert_eq!(win::read_text().as_deref(), Some("TB-TEST-222222"));
        let seq = win::write(&Captured::Text { text: "TB-TEST user copy".into(), html: None }).unwrap();
        assert_eq!(seq, win::sequence(), "H2: write returns the sequence seen after closing (close bumps it)");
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
        let (c, k) = db();
        let id = store(&c, &k, &Captured::Image { png: png.clone(), w, h }, 10, 1).unwrap();
        let sealed: Vec<u8> = c.query_row("SELECT data FROM clips WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        assert_ne!(sealed, png, "stored encrypted");
        let stored = read(&c, &k, id, true).unwrap().plain.unwrap().2.unwrap();
        let img = image::load_from_memory_with_format(&stored, image::ImageFormat::Png).expect("stored bytes decode as PNG").to_rgba8();
        assert_eq!(img.get_pixel(0, 1).0, [255, 0, 0, 255], "bottom-up rows, BGR -> RGB, opaque");
        assert_eq!(list(&c, &k, "", "recent").unwrap()[0].text, "Image 2×2");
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

    /// Every byte stored for the clips table, for "no plaintext on disk" checks.
    fn raw(c: &Connection) -> Vec<u8> {
        let mut st = c.prepare("SELECT kind, text, html, data, mac FROM clips").unwrap();
        let mut rows = st.query([]).unwrap();
        let mut out = Vec::new();
        while let Some(r) = rows.next().unwrap() {
            for i in 0..5 {
                match r.get_ref(i).unwrap() {
                    ValueRef::Text(b) | ValueRef::Blob(b) => out.extend_from_slice(b),
                    _ => {}
                }
            }
        }
        out
    }
    fn has(hay: &[u8], needle: &str) -> bool {
        hay.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    /// CB-5: text, HTML and image bytes are sealed; reads, copies and search see the plaintext.
    #[test]
    fn encrypted_at_rest_round_trip() {
        let (c, k) = db();
        let html = Captured::Text { text: "Hunter2 Password".into(), html: Some("<b>SECRET-HTML</b>".into()) };
        let id = store(&c, &k, &html, 10, 1).unwrap();
        store(&c, &k, &Captured::Files(vec!["C:\\secret-file.txt".into()]), 10, 2).unwrap();
        let disk = raw(&c);
        for s in ["Hunter2", "SECRET-HTML", "secret-file"] {
            assert!(!has(&disk, s), "{s} stored in plaintext");
        }
        let v: i64 = c.query_row("SELECT v FROM clips WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(v, V_SEALED);
        let row = read(&c, &k, id, true).unwrap();
        assert_eq!(row.plain.unwrap(), ("Hunter2 Password".to_string(), Some("<b>SECRET-HTML</b>".to_string()), None));
        assert!(matches!(load(&c, &k, id).unwrap(), Captured::Text { text, html: Some(h) } if text == "Hunter2 Password" && h == "<b>SECRET-HTML</b>"));
        assert_eq!(list(&c, &k, "hunter2", "recent").unwrap().len(), 1, "search runs over decrypted text");
        assert_eq!(list(&c, &k, "SECRET-FILE", "recent").unwrap().len(), 1);
        assert_eq!(list(&c, &k, "nothing", "recent").unwrap().len(), 0);
        assert!(store(&c, &Keys::none(), &text("x"), 10, 3).is_err(), "without a key nothing is stored");
        assert_eq!(count(&c), 2);
    }

    #[test]
    fn search_is_unicode_case_insensitive_and_truncates() {
        let (c, k) = db();
        store(&c, &k, &text(&format!("ÉCOLE {}", "z".repeat(1000))), 10, 1).unwrap();
        let l = list(&c, &k, "école", "recent").unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].text.chars().count(), 400, "the list shows 400 chars, like substr() did");
        // Audit L1: both directions.
        store(&c, &k, &text("au café"), 10, 2).unwrap();
        store(&c, &k, &text("LE CAFÉ"), 10, 3).unwrap();
        let hits = |q: &str| list(&c, &k, q, "recent").unwrap().into_iter().map(|x| x.text).collect::<Vec<_>>();
        assert_eq!(hits("CAFÉ"), ["LE CAFÉ", "au café"]);
        assert_eq!(hits("café"), ["LE CAFÉ", "au café"]);
        assert_eq!(hits("Ée"), Vec::<String>::new());
    }

    /// L2: a deleted id is never handed to a newer clip (fresh tables and rebuilt 0.5 ones).
    #[test]
    fn clip_ids_are_not_reused() {
        let (c, k) = db();
        store(&c, &k, &text("a"), 10, 1).unwrap();
        let b = store(&c, &k, &text("b"), 10, 2).unwrap();
        c.execute("DELETE FROM clips WHERE id = ?1", [b]).unwrap();
        assert!(store(&c, &k, &text("c"), 10, 3).unwrap() > b);

        let c = legacy_db(); // migrate() rebuilt it
        c.execute_batch("INSERT INTO collections(id, name) VALUES (1, 'x'); INSERT INTO collection_items VALUES (1, 2);").unwrap();
        let sql: String = c.query_row("SELECT sql FROM sqlite_master WHERE name = 'clips'", [], |r| r.get(0)).unwrap();
        assert!(sql.contains("AUTOINCREMENT"));
        let k = crypt::test_keys(&c);
        assert_eq!(list(&c, &k, "", "recent").unwrap().len(), 5, "rows kept");
        c.execute("DELETE FROM clips WHERE id = 5", []).unwrap();
        assert_eq!(store(&c, &k, &text("new"), 100, 9).unwrap(), 6, "5 is not reused");
        migrate(&c).unwrap(); // idempotent, keeps the collection link
        assert_eq!(list(&c, &k, "", "collection:1").unwrap()[0].text, "old two");
        c.execute("DELETE FROM clips WHERE id = 2", []).unwrap();
        let n: i64 = c.query_row("SELECT count(*) FROM collection_items", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0, "foreign keys still cascade after the rebuild");
    }

    /// CB-11: text only, whatever the kind; an image without a read text is an error, not an empty paste.
    #[test]
    fn plain_text_of_every_kind() {
        let (c, k) = db();
        let plain = |id| match load_plain(&c, &k, id) {
            Ok(Captured::Text { text, html: None }) => Ok(text),
            Ok(_) => panic!("not plain"),
            Err(err) => Err(err),
        };
        let add = |cap: &Captured, now| store(&c, &k, cap, 100, now).unwrap();
        assert_eq!(plain(add(&Captured::Text { text: "rich".into(), html: Some("<b>rich</b>".into()) }, 1)).unwrap(), "rich");
        assert_eq!(plain(add(&text("just text"), 2)).unwrap(), "just text");
        assert_eq!(plain(add(&Captured::Files(vec!["C:\\a.txt".into(), "D:\\b c".into()]), 3)).unwrap(), "C:\\a.txt\r\nD:\\b c");
        let img = add(&Captured::Image { png: vec![1], w: 1, h: 1 }, 4);
        assert!(plain(img).unwrap_err().contains("hasn't been read"));
        images::test_put(&c, &k, img, "ocr", b"");
        assert_eq!(plain(img).unwrap_err(), "No text found in this image");
        images::test_put(&c, &k, img, "ocr", b"words");
        assert_eq!(plain(img).unwrap(), "words");
        // The formatted copy is untouched.
        assert!(matches!(load(&c, &k, img).unwrap(), Captured::Image { .. }));
        c.execute("UPDATE clips SET text = x'00' WHERE id = 1", []).unwrap();
        assert_eq!(plain(1).unwrap_err(), UNREADABLE_ERR);
    }

    /// A 0.7 database (sealed rows, none of the 0.8 tables) opens with every clip, and 0.7 can use the file afterwards:
    /// its own statements still work and leave nothing behind of what they delete.
    #[test]
    fn opens_0_7_databases_and_back() {
        let (c, k) = db();
        let ids: Vec<i64> = (0..3).map(|i| store(&c, &k, &text(&format!("t{i}")), 100, i).unwrap()).collect();
        let img = store(&c, &k, &Captured::Image { png: vec![9, 9], w: 1, h: 1 }, 100, 5).unwrap();
        c.execute_batch("DROP TABLE clip_images; DROP TABLE snippets;").unwrap();
        let before = raw(&c);
        for _ in 0..2 {
            migrate(&c).unwrap();
            assert_eq!(raw(&c), before, "no clip is touched, however often it runs");
        }
        assert_eq!(list(&c, &k, "", "recent").unwrap().len(), 4);
        let cols: String = c.query_row("SELECT group_concat(name) FROM pragma_table_info('clips')", [], |r| r.get(0)).unwrap();
        assert_eq!(cols, "id,kind,text,html,data,pinned,created_at,v,mac", "the table 0.7 knows");
        images::test_put(&c, &k, img, "ocr", b"x");
        snippets::test_save(&c, &k, "s", "kept");
        // What 0.7 runs: its insert, its prune, a delete.
        c.execute("INSERT INTO clips(kind, v, text, html, data, mac, created_at) SELECT kind, v, text, html, data, mac, 9 FROM clips WHERE id = ?1", [ids[0]]).unwrap();
        prune(&c, 1).unwrap();
        assert_eq!(count(&c), 1);
        let n = |t: &str| c.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!((n("clip_images"), n("snippets")), (0, 1));
    }

    /// H2: Ctrl+V only into the intended window while the clipboard still holds our write.
    #[test]
    fn paste_guard_decisions() {
        use win::{paste_guard, PasteBlock::*};
        assert_eq!(paste_guard(42, 42, 7, 7), Ok(()));
        assert_eq!(paste_guard(0, 42, 7, 7), Err(NoTarget), "flyout opened over Toolbelt itself, or session over");
        assert_eq!(paste_guard(0, 0, 7, 7), Err(NoTarget));
        assert_eq!(paste_guard(42, 43, 7, 7), Err(NotFocused), "focus didn't come back");
        assert_eq!(paste_guard(42, 42, 7, 8), Err(ClipboardChanged), "a mail code was copied meanwhile");
    }

    /// M5 caps (checked on headers before copying) and L1 standalone formats.
    #[test]
    fn capture_caps_and_formats() {
        let dib = |w: i32, h: i32| [40u32.to_le_bytes(), w.to_le_bytes().map(|b| b), h.to_le_bytes()].concat();
        assert!(win::dib_ok(&dib(1920, 1080)));
        assert!(win::dib_ok(&dib(1920, -1080)), "top-down");
        assert!(!win::dib_ok(&dib(100_000, 100_000)), "10 GP");
        assert!(!win::dib_ok(&dib(0, 10)));
        assert!(!win::dib_ok(&dib(10, 10)[..8]), "truncated");
        assert!(!win::dib_ok(&[[12u32.to_le_bytes(), [0; 4]].concat(), vec![0; 4]].concat()), "core header");
        let png = |w: u32, h: u32| [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], &w.to_be_bytes(), &h.to_be_bytes()].concat();
        assert_eq!(win::png_dims(&png(640, 480)), Some((640, 480)));
        assert_eq!(win::png_dims(&png(50_000, 50_000)), None);
        assert_eq!(win::png_dims(&b"GIF89a................."[..]), None);
        // Restoring a huge or damaged image is refused before the clipboard is opened.
        assert!(win::prepare(&Captured::Image { png: png(50_000, 50_000), w: 0, h: 0 }).is_err());
        let (real, ..) = win::dib_to_png(&[dib(1, 1), vec![1, 0, 32, 0], vec![0; 24], vec![1, 2, 3, 0]].concat()).unwrap();
        let f = win::prepare(&Captured::Image { png: real.clone(), w: 1, h: 1 }).unwrap();
        assert_eq!((f.len(), f[0].2, &f[1].1), (2, true, &real), "DIB required, PNG as is");
        assert!(win::prepare(&text("x")).unwrap()[0].2);
        // HTML-only producers: text from the fragment.
        let cf = "Version:0.9\r\nStartHTML:1\r\n<html><body><!--StartFragment--><b>Fish &amp; chips</b>&nbsp;<i>&lt;3</i><!--EndFragment--></body></html>";
        assert_eq!(win::html_text(cf), "Fish & chips <3");
        assert_eq!(win::html_text("<p>no markers</p>"), "no markers");
        assert_eq!(win::html_text("<!--StartFragment--><img src=x><!--EndFragment-->"), "", "image-only fragment");
    }

    /// A 0.5 database: the old schema with plaintext rows (and one damaged row).
    fn legacy_db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE clips(id INTEGER PRIMARY KEY, kind TEXT NOT NULL, text TEXT NOT NULL, html TEXT, data BLOB,
                                pinned INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL);
             INSERT INTO clips(kind, text, html, data, pinned, created_at) VALUES
               ('text', 'old secret one', NULL, NULL, 1, 1),
               ('html', 'old two', '<i>old html</i>', NULL, 0, 2),
               ('image', 'Image 1×1', NULL, x'89504E470D0A1A0A', 0, 3),
               ('text', x'FF00FE', NULL, NULL, 0, 4),
               ('text', 'old newest', NULL, NULL, 0, 5);",
        )
        .unwrap();
        migrate(&c).unwrap();
        c
    }
    fn versions(c: &Connection) -> Vec<i64> {
        let mut st = c.prepare("SELECT v FROM clips ORDER BY id").unwrap();
        let r = st.query_map([], |r| r.get(0)).unwrap();
        r.map(Result::unwrap).collect()
    }

    #[test]
    fn legacy_rows_are_encrypted_in_place() {
        let c = legacy_db();
        let k = crypt::test_keys(&c);
        assert_eq!(versions(&c), [0, 0, 0, 0, 0], "migrate() only adds the columns");
        let before: Vec<String> = list(&c, &k, "", "recent").unwrap().into_iter().map(|x| x.text).collect();
        assert_eq!(before, ["old newest", UNREADABLE, "Image 1×1", "old two", "old secret one"], "plaintext rows read as before");
        // A new capture while old rows are still plaintext: both formats read correctly side by side.
        let new = store(&c, &k, &text("new sealed"), 100, 6).unwrap();
        assert_eq!(list(&c, &k, "", "recent").unwrap()[0].text, "new sealed");
        c.execute("DELETE FROM clips WHERE id = ?1", [new]).unwrap();

        // Interrupted after two rows: the transaction rolls back, nothing is half-migrated.
        assert!(encrypt_legacy_until(&c, &k, 2).is_err());
        assert_eq!(versions(&c), [0, 0, 0, 0, 0]);
        assert!(has(&raw(&c), "old secret one"));

        assert_eq!(encrypt_legacy(&c, &k).unwrap(), (4, 1), "the damaged row is left alone, not deleted");
        assert_eq!(versions(&c), [1, 1, 1, 0, 1]);
        let disk = raw(&c);
        for s in ["old secret one", "old html", "old newest"] {
            assert!(!has(&disk, s), "{s} still in plaintext");
        }
        assert!(!disk.windows(8).any(|w| w == b"\x89PNG\r\n\x1a\n"), "image bytes sealed");
        let after: Vec<String> = list(&c, &k, "", "recent").unwrap().into_iter().map(|x| x.text).collect();
        assert_eq!(after, before, "same items, same order, same text");
        assert_eq!(list(&c, &k, "", "pinned").unwrap()[0].text, "old secret one", "metadata untouched");
        assert!(matches!(load(&c, &k, 3).unwrap(), Captured::Image { png, .. } if png == b"\x89PNG\r\n\x1a\n"));
        assert_eq!(read(&c, &k, 2, false).unwrap().plain.unwrap().1.as_deref(), Some("<i>old html</i>"));
        // Dedupe works on migrated rows (their keyed hash was computed): re-copying the newest bumps it.
        assert_eq!(store(&c, &k, &text("old newest"), 100, 9).unwrap(), 5);
        assert_eq!(count(&c), 5);
        assert_eq!(encrypt_legacy(&c, &k).unwrap(), (0, 1), "idempotent");
    }

    /// CB5-01: after the rebuild and sealing, the database file (and journal/WAL) holds none of the old plaintext.
    #[test]
    fn no_plaintext_left_in_the_file() {
        let d = crate::log::test_dir("cb5-file");
        let path = d.join("toolbelt.db");
        let secret = "LEGACY-PLAIN-5521";
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(&format!(
                "CREATE TABLE clips(id INTEGER PRIMARY KEY, kind TEXT NOT NULL, text TEXT NOT NULL, html TEXT, data BLOB,
                                    pinned INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL);
                 INSERT INTO clips(kind, text, html, created_at) VALUES ('html', '{secret} {pad}', '<b>{secret}</b>', 1);",
                pad = "x".repeat(3000)
            ))
            .unwrap();
        }
        let c = Connection::open(&path).unwrap();
        migrate(&c).unwrap();
        let k = crypt::test_keys(&c);
        assert_eq!(encrypt_legacy(&c, &k).unwrap(), (1, 0));
        assert_eq!(compact_pending(&c), Ok(true));
        assert_eq!(list(&c, &k, "", "recent").unwrap()[0].text.get(..secret.len()), Some(secret), "still readable");
        drop(c);
        for f in std::fs::read_dir(&d).unwrap().flatten() {
            let bytes = std::fs::read(f.path()).unwrap();
            assert!(!has(&bytes, secret), "plaintext left in {:?}", f.file_name());
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// R2-03: the seal commits a pending compaction with it; a compaction that fails (here: a reader keeps the WAL
    /// checkpoint busy) leaves it pending, the next start retries it, and only a complete one clears it.
    #[test]
    fn failed_compaction_is_retried() {
        let d = crate::log::test_dir("cb5-retry");
        let path = d.join("toolbelt.db");
        let secret = "LEGACY-PLAIN-7734";
        {
            let c = Connection::open(&path).unwrap();
            c.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(())).unwrap();
            c.execute_batch(&format!(
                "CREATE TABLE clips(id INTEGER PRIMARY KEY, kind TEXT NOT NULL, text TEXT NOT NULL, html TEXT, data BLOB,
                                    pinned INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL);
                 INSERT INTO clips(kind, text, created_at) VALUES ('text', '{secret} {pad}', 1);",
                pad = "x".repeat(3000)
            ))
            .unwrap();
        }
        let c = Connection::open(&path).unwrap();
        migrate(&c).unwrap();
        let k = crypt::test_keys(&c);
        assert_eq!(compact_pending(&c), Ok(false), "nothing sealed yet");
        let reader = Connection::open(&path).unwrap();
        reader.execute_batch("BEGIN; SELECT count(*) FROM clips;").unwrap(); // holds a read snapshot
        assert_eq!(encrypt_legacy(&c, &k).unwrap(), (1, 0));
        assert!(compact_pending(&c).is_err(), "checkpoint busy is a failure, not success");
        let pending = |c: &Connection| c.query_row("SELECT count(*) FROM meta WHERE key = ?1", [COMPACT_PENDING], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(pending(&c), 1, "still pending: zero legacy rows left, yet the retry isn't lost");
        assert_eq!(c.query_row("SELECT count(*) FROM clips WHERE v = 0", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        drop(reader);
        assert_eq!(compact_pending(&c), Ok(true), "the next start retries");
        assert_eq!(pending(&c), 0);
        assert_eq!(compact_pending(&c), Ok(false), "done once");
        drop(c);
        for f in std::fs::read_dir(&d).unwrap().flatten() {
            let bytes = std::fs::read(f.path()).unwrap();
            assert!(!has(&bytes, secret), "plaintext left in {:?}", f.file_name());
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Wrong key, tampered data, unknown format: shown as unreadable, never misread, never deleted, never a crash.
    #[test]
    fn undecryptable_rows() {
        let (c, k) = db();
        let good = store(&c, &k, &text("readable"), 100, 1).unwrap();
        // Sealed under another database's key (same key id 1: GCM authentication fails).
        let other_db = Connection::open_in_memory().unwrap();
        migrate(&other_db).unwrap();
        let other = crypt::test_keys(&other_db);
        let foreign = store(&other_db, &other, &Captured::Image { png: vec![1, 2, 3], w: 1, h: 1 }, 100, 2).unwrap();
        let (t, d, m): (Vec<u8>, Vec<u8>, Vec<u8>) =
            other_db.query_row("SELECT text, data, mac FROM clips WHERE id = ?1", [foreign], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        c.execute("INSERT INTO clips(kind, v, text, data, mac, created_at) VALUES ('image', 1, ?1, ?2, ?3, 2)", params![t, d, m]).unwrap();
        let foreign = c.last_insert_rowid();
        // Tampered ciphertext, and a row in a future format.
        let tampered = store(&c, &k, &text("tamper me"), 100, 3).unwrap();
        let mut blob: Vec<u8> = c.query_row("SELECT text FROM clips WHERE id = ?1", [tampered], |r| r.get(0)).unwrap();
        *blob.last_mut().unwrap() ^= 1;
        c.execute("UPDATE clips SET text = ?1 WHERE id = ?2", params![blob, tampered]).unwrap();
        let future = store(&c, &k, &text("future"), 100, 4).unwrap();
        c.execute("UPDATE clips SET v = 7 WHERE id = ?1", [future]).unwrap();

        let l = list(&c, &k, "", "recent").unwrap();
        assert_eq!(l.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), [UNREADABLE, UNREADABLE, UNREADABLE, "readable"]);
        assert_eq!(list(&c, &k, "a", "recent").unwrap().len(), 1, "unreadable items match no search");
        for id in [foreign, tampered, future] {
            assert_eq!(load(&c, &k, id).err().as_deref(), Some(UNREADABLE_ERR));
            assert!(read(&c, &k, id, true).unwrap().plain.is_err());
        }
        assert!(read(&c, &k, good, true).unwrap().plain.is_ok());
        assert_eq!(count(&c), 4, "nothing deleted");
        // A copy of a different item still stores fine next to them.
        store(&c, &k, &text("after"), 100, 5).unwrap();
        assert_eq!(count(&c), 5);
    }

    /// Search over decrypted rows: `cargo test -- --ignored --nocapture search_speed`.
    #[test]
    #[ignore]
    fn search_speed() {
        let (c, k) = db();
        for i in 0..5000i64 {
            store(&c, &k, &text(&format!("item {i} lorem ipsum dolor sit amet, consectetur adipiscing elit {}", "x".repeat((i % 400) as usize))), 10_000, i).unwrap();
        }
        let t = std::time::Instant::now();
        let n = list(&c, &k, "4999", "recent").unwrap().len();
        let search = t.elapsed();
        let t = std::time::Instant::now();
        let all = list(&c, &k, "", "recent").unwrap().len();
        println!("5000 rows: search {search:?} ({n} hit), full list {:?} ({all})", t.elapsed());
        assert_eq!(n, 1);
    }
}
