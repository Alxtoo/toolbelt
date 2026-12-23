//! Scratchpad (M5): one plain-text note in SQLite, saved by the UI (debounced).
//! Notes (v0.3): "Save as note" snapshots it into a list of saved notes, each editable on its own.
//! v0.5: the text is Markdown; images live in `images` (SP-3), exports and links below (SP-4).

pub mod images;

use super::clipboard::images::excerpt;
use crate::Db;
use base64::Engine;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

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
    let app = app.clone();
    std::thread::spawn(move || {
        // The database stays locked until the sweep is done: a note saved meanwhile can't reference a file being deleted.
        let db = app.state::<Db>();
        let conn = db.0.lock().unwrap();
        match all_texts(&conn) {
            Ok(t) => {
                let gone = images::sweep(&images::dir(), t.iter().map(String::as_str), std::time::SystemTime::now());
                if !gone.is_empty() {
                    crate::logln!("scratch: removed {} unused image(s)", gone.len());
                }
            }
            Err(e) => crate::logln!("scratch: image sweep skipped: {e}"),
        }
    });
}

/// The scratchpad and every note: what the image sweep must not break.
fn all_texts(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut st = conn.prepare("SELECT text FROM scratch UNION ALL SELECT text FROM notes")?;
    let rows = st.query_map([], |r| r.get(0))?;
    rows.collect()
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

/// A match for the search bar (FL-3), never the whole text.
#[derive(Serialize, Debug, PartialEq)]
pub(crate) struct Found {
    /// None: the scratchpad itself.
    id: Option<i64>,
    title: String,
    /// At most 80 characters around the match (the note's start when only its title matches).
    excerpt: String,
}

/// The first `max` of the scratchpad (by its text) and the notes (title or text, last edited first) holding `query`, any
/// case. The database is held to read one text at a time, never to look through it.
pub(crate) fn search(db: &Mutex<Connection>, query: &str, max: usize) -> rusqlite::Result<Vec<Found>> {
    const LEN: usize = 78; // and an ellipsis on each side
    let q = query.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let mut out = Vec::new();
    if q.is_empty() {
        return Ok(out);
    }
    let pad = load(&db.lock().unwrap())?;
    if let Some(excerpt) = excerpt(&pad, &q, LEN) {
        out.push(Found { id: None, title: "Scratchpad".into(), excerpt });
    }
    let ids: Vec<i64> = {
        let conn = db.lock().unwrap();
        let mut st = conn.prepare("SELECT id FROM notes ORDER BY updated_at DESC, id DESC")?;
        let r = st.query_map([], |r| r.get(0))?;
        r.collect::<Result<_, _>>()?
    };
    for id in ids {
        if out.len() >= max {
            break;
        }
        let note = db.lock().unwrap().query_row("SELECT title, text FROM notes WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((title, text)): Option<(String, String)> = note else { continue }; // deleted meanwhile
        let start = || title.to_lowercase().contains(&q).then(|| excerpt_start(&text, LEN));
        if let Some(excerpt) = excerpt(&text, &q, LEN).or_else(start) {
            out.push(Found { id: Some(id), title, excerpt });
        }
    }
    Ok(out)
}

/// The first `len` characters of `text`, on one line.
pub(crate) fn excerpt_start(text: &str, len: usize) -> String {
    let head: String = text.split_whitespace().take(len).collect::<Vec<_>>().join(" ");
    let cut: String = head.chars().take(len).collect();
    if cut.len() < head.len() { cut + "…" } else { cut }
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
    // H1-01: no content in events (every window may listen); main re-reads through scratch_get.
    let _ = app.emit("scratch-changed", ());
    Ok(())
}

// ---------- images, export, links (SP-3, SP-4) ----------

/// Stores an image sent as the raw request body; returns its name (`<sha256>.<ext>`).
#[tauri::command]
pub fn scratch_image_save(request: tauri::ipc::Request<'_>) -> Result<String, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected image bytes".into());
    };
    images::save(&images::dir(), bytes)
}

/// A file name from a note title: no characters Windows forbids, at most 80 chars.
pub(crate) fn file_name(title: &str) -> String {
    let s: String = title.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).take(80).collect();
    let s = s.trim().trim_end_matches('.').to_string();
    if s.is_empty() { "Scratchpad".into() } else { s }
}

/// The native save dialog, run in Rust so the webview never names a path to write.
async fn ask_path(app: &AppHandle, title: &str, filter: &str, ext: &str) -> Option<PathBuf> {
    let mut d = app.dialog().file().set_file_name(format!("{}.{ext}", file_name(title))).add_filter(filter, &[ext]);
    if let Some(w) = app.get_webview_window("main") {
        d = d.set_parent(&w);
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    d.save_file(move |p| {
        let _ = tx.send(p);
    });
    rx.await.ok().flatten().and_then(|p| p.into_path().ok())
}

/// Images inlined into one HTML file, in total (an image shown twice counts twice).
const MAX_INLINE: usize = 50 * 1024 * 1024;

/// HTML with each stored image's `<img src>` as a data URI. Errors on a missing image or past `MAX_INLINE`.
fn inline_images(html: &str, dir: &std::path::Path) -> Result<String, String> {
    let mut uris = std::collections::HashMap::new();
    let mut total = 0;
    images::rewrite_srcs(html, |name| {
        if !uris.contains_key(name) {
            let (ct, b) = images::load(dir, name)?;
            uris.insert(name.to_string(), format!("data:{ct};base64,{}", base64::engine::general_purpose::STANDARD.encode(b)));
        }
        total += uris[name].len();
        if total > MAX_INLINE {
            return Err("Too many images for one HTML file (50 MB at most). Export as Markdown instead.".into());
        }
        Ok(uris[name].clone())
    })
}

/// Markdown file: images are copied to `<name>_files/` beside it and linked relatively. Returns the path, None if cancelled.
/// An existing different file there is never overwritten, and the document is replaced only once everything is written.
#[tauri::command]
pub async fn scratch_export_md(app: AppHandle, title: String, text: String) -> Result<Option<String>, String> {
    let Some(path) = ask_path(&app, &title, "Markdown", "md").await else { return Ok(None) };
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "note".into());
    let folder = format!("{stem}_files");
    let dest = path.with_file_name(&folder);
    let md = images::rewrite_md(&text, &folder, |n| images::copy_into(&images::dir(), n, &dest))?;
    images::write_atomic(&path, md.as_bytes())?;
    Ok(Some(path.display().to_string()))
}

/// Self-contained HTML file: the page's rendered document with images inlined as data URIs.
#[tauri::command]
pub async fn scratch_export_html(app: AppHandle, title: String, html: String) -> Result<Option<String>, String> {
    let Some(path) = ask_path(&app, &title, "Web page", "html").await else { return Ok(None) };
    images::write_atomic(&path, inline_images(&html, &images::dir())?.as_bytes())?;
    Ok(Some(path.display().to_string()))
}

/// CF_HTML ("HTML Format"): a header with byte offsets, then the fragment wrapped in a document.
fn cf_html(fragment: &str) -> String {
    const PRE: &str = "<html><body>\r\n<!--StartFragment-->";
    const POST: &str = "<!--EndFragment-->\r\n</body></html>";
    let header = |a: usize, b: usize, c: usize, d: usize| {
        format!("Version:0.9\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n")
    };
    let start = header(0, 0, 0, 0).len();
    let (fs, fe) = (start + PRE.len(), start + PRE.len() + fragment.len());
    format!("{}{PRE}{fragment}{POST}", header(start, fe + POST.len(), fs, fe))
}

fn file_url(p: &std::path::Path) -> String {
    format!("file:///{}", images::pct(&p.to_string_lossy().replace('\\', "/"), b"/:"))
}

/// "Copy as rich text": HTML (images as file URLs, which Word and Outlook read) plus the Markdown as plain text.
#[tauri::command]
pub fn scratch_copy_rich(app: AppHandle, html: String, text: String) -> Result<(), String> {
    let dir = images::dir();
    let mut checked = std::collections::HashSet::new(); // each distinct image is read once, however often it's used
    let html = images::rewrite_srcs(&html, |n| {
        if !checked.contains(n) {
            images::load(&dir, n)?;
            checked.insert(n.to_string());
        }
        Ok(file_url(&dir.join(n)))
    })?;
    crate::modules::clipboard::copy(&app, crate::modules::clipboard::Captured::Text { text, html: Some(cf_html(&html)) })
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

    /// FL-3: at most `max`, the scratchpad first, then the last edited; a short one-line excerpt, never the whole text.
    #[test]
    fn search_finds_titles_and_texts() {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        store(&c, &format!("{}\n  the CAFÉ\nkey {}", "before ".repeat(500), "after ".repeat(500))).unwrap();
        let titled = note_create_db(&c, "Café list\nbeans", 1).unwrap();
        note_rename_db(&c, titled, "Shopping").unwrap();
        let named = note_create_db(&c, &"nothing here ".repeat(50), 2).unwrap();
        note_rename_db(&c, named, "Best cafés").unwrap();
        let c = Mutex::new(c);
        let found = search(&c, "café", 3).unwrap();
        assert_eq!(found.iter().map(|f| (f.id, f.title.as_str())).collect::<Vec<_>>(), [(None, "Scratchpad"), (Some(named), "Best cafés"), (Some(titled), "Shopping")]);
        assert!(found[0].excerpt.contains("the CAFÉ key") && found[0].excerpt.starts_with('…'));
        assert!(found[1].excerpt.starts_with("nothing here"));
        assert_eq!(found[2].excerpt, "Café list beans");
        assert!(found.iter().all(|f| f.excerpt.chars().count() <= 80));
        assert_eq!(search(&c, " café   key", 3).unwrap().len(), 1, "across lines and spaces");
        assert_eq!(search(&c, "café", 1).unwrap().len(), 1);
        for none in ["", "  ", "scratchpad", "zzz"] {
            assert!(search(&c, none, 3).unwrap().is_empty(), "{none:?}");
        }
        assert_eq!(excerpt_start(&"é".repeat(200), 79).chars().count(), 80);
        assert_eq!(excerpt_start("a\r\n b", 79), "a b");
    }

    #[test]
    fn texts_for_the_sweep() {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        store(&c, "scratch").unwrap();
        note_create_db(&c, "note", 1).unwrap();
        assert_eq!(all_texts(&c).unwrap(), ["scratch", "note"]);
    }

    #[test]
    fn cf_html_offsets() {
        let s = cf_html("<b>é</b>");
        let num = |k: &str| -> usize { s.split(&format!("{k}:")).nth(1).unwrap()[..10].parse().unwrap() };
        assert_eq!(&s[num("StartFragment")..num("EndFragment")], "<b>é</b>", "offsets count UTF-8 bytes");
        assert!(s[num("StartHTML")..].starts_with("<html>"));
        assert_eq!(num("EndHTML"), s.len());
    }

    #[test]
    fn html_export_inlines_with_a_cap() {
        let d = std::env::temp_dir().join(format!("tb-inline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.resize(1 << 20, 0); // 1 MB: a few dozen copies reach the cap
        let name = images::save(&d, &png).unwrap();
        let img = format!("<img src=\"{}{name}\">", images::URL_BASE);
        let out = inline_images(&format!("<p>{img}</p>"), &d).unwrap();
        assert_eq!(out, format!("<p><img src=\"data:image/png;base64,{}\"></p>", base64::engine::general_purpose::STANDARD.encode(&png)));
        let uri_len = out.len() - "<p><img src=\"\"></p>".len();
        assert!(inline_images(&img.repeat(MAX_INLINE / uri_len + 1), &d).unwrap_err().contains("50 MB"), "repeats count");
        let missing = format!("<img src=\"{}{}.png\">", images::URL_BASE, "a".repeat(64));
        assert!(inline_images(&missing, &d).unwrap_err().contains("missing"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn file_names() {
        assert_eq!(file_name(" a/b:c*?. "), "abc");
        assert_eq!(file_name("<>"), "Scratchpad");
        assert_eq!(file_url(std::path::Path::new("C:\\Users\\A B\\x.png")), "file:///C:/Users/A%20B/x.png");
    }
}
