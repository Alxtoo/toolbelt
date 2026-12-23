//! Settings → Data (DT-1): export everything to a folder, open the backups / log folders, backup status, and the
//! frontend error log (LG-1). No secret is ever exported: the Gmail app password lives in Credential Manager and is
//! never read here; clipboard history only when the user asks for it.

use crate::backup::{self, Outcome};
use crate::modules::clipboard::{self, Keys};
use crate::modules::scratch::{self, images};
use crate::{config, logln, Db};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

const README: &str = "Toolbelt data export

toolbelt.db            the whole database, as it was at export time; clipboard history only if it was included,
                       and then encrypted (readable only by Toolbelt on the same Windows account), as your snippets are
config.toml            settings (no passwords: the Gmail app password stays in Windows Credential Manager)
images/                scratchpad and note images
notes/                 the scratchpad and every saved note as Markdown (images link to ../images)
colors.json            saved colors and the color history
convert-history.json   converter history
snippets.json          your clipboard snippets, as plain text
clipboard.json         clipboard history, decrypted, with the text found in images (only if \"Include clipboard history\" was ticked)
clipboard-images/      its images

How to restore a database (a backup or this export's toolbelt.db):
1. Quit Toolbelt (tray icon -> Quit).
2. In %APPDATA%\\Toolbelt, rename toolbelt.db (keep it until you're sure), then copy the backup there as toolbelt.db.
3. Start Toolbelt.
";

#[derive(Serialize, Default, Debug)]
pub struct Summary {
    path: String,
    notes: usize,
    images: usize,
    clips: usize,
    snippets: usize,
    /// Images that couldn't be copied (missing or damaged): listed by count, the export goes on.
    skipped_images: usize,
    /// R2-05: the private staging copy couldn't be removed (retried at the next start).
    staging_left: bool,
}

fn io(what: &str) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

fn iso(ms: i64) -> String {
    let [y, mo, d, h, mi, s] = crate::log::civil((ms.max(0) / 1000) as u64);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

fn write_json(path: &Path, v: &Value) -> Result<(), String> {
    let s = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    images::write_atomic(path, s.as_bytes())
}

/// `name.md`, or `name (2).md`… (Windows names are case-insensitive).
fn unique(taken: &mut HashSet<String>, name: &str) -> String {
    for n in 1.. {
        let f = if n == 1 { format!("{name}.md") } else { format!("{name} ({n}).md") };
        if taken.insert(f.to_lowercase()) {
            return f;
        }
    }
    unreachable!()
}

/// Database content read under the lock: everything but clipboard images.
struct Read {
    notes: Vec<(String, String)>,
    colors: Value,
    convert: Value,
    snippets: Vec<Value>,
    clips: Vec<(i64, Value)>,
}

fn rows<T>(conn: &Connection, sql: &str, f: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>) -> rusqlite::Result<Vec<T>> {
    let mut st = conn.prepare(sql)?;
    let r = st.query_map([], f)?;
    r.collect()
}

/// Snapshot to `snap` (in the private staging folder) and the human-readable data, in one go under the caller's
/// database lock.
fn read_db(conn: &Connection, keys: &Keys, snap: &Path, include_clips: bool) -> Result<Read, String> {
    let e = |e: rusqlite::Error| e.to_string();
    backup::snapshot(conn, snap)?;
    let mut notes = Vec::new();
    let scratch: Option<String> = rows(conn, "SELECT text FROM scratch WHERE id = 1", |r| r.get(0)).map_err(e)?.pop();
    if let Some(t) = scratch.filter(|t| !t.trim().is_empty()) {
        notes.push(("Scratchpad".to_string(), t));
    }
    notes.extend(rows(conn, "SELECT title, text FROM notes ORDER BY updated_at DESC, id DESC", |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?);
    let saved = rows(conn, "SELECT hex, name, created_at FROM saved_colors ORDER BY id", |r| {
        Ok(json!({ "hex": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "created": iso(r.get(2)?) }))
    })
    .map_err(e)?;
    let history = rows(conn, "SELECT hex FROM colors ORDER BY id DESC", |r| r.get::<_, String>(0)).map_err(e)?;
    let convert = rows(conn, "SELECT expr, result, copy, at, uses FROM convert_history ORDER BY at DESC", |r| {
        Ok(json!({ "expression": r.get::<_, String>(0)?, "result": r.get::<_, String>(1)?, "copy": r.get::<_, String>(2)?, "last_used": iso(r.get(3)?), "uses": r.get::<_, i64>(4)? }))
    })
    .map_err(e)?;
    // Written by the user like the notes, so always exported; the database copy keeps its sealed rows and their key.
    let snippets = clipboard::snippets::rows(conn, keys).map_err(e)?.into_iter().map(|s| {
        let mut v = json!({ "created": iso(s.created_at), "updated": iso(s.updated_at) });
        match s.plain {
            Some((name, text)) => (v["name"], v["text"]) = (name.into(), text.into()),
            None => v["unreadable"] = true.into(),
        }
        v
    });
    let snippets = snippets.collect();
    let mut clips = Vec::new();
    if include_clips {
        let names: std::collections::HashMap<i64, String> = rows(conn, "SELECT id, name FROM collections", |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?.into_iter().collect();
        for id in clipboard::ids(conn).map_err(e)? {
            let row = clipboard::read(conn, keys, id, false).map_err(e)?;
            let colls: Vec<String> = rows(conn, &format!("SELECT collection_id FROM collection_items WHERE clip_id = {id}"), |r| r.get::<_, i64>(0))
                .map_err(e)?
                .into_iter()
                .filter_map(|c| names.get(&c).cloned())
                .collect();
            let mut v = json!({ "kind": row.kind, "pinned": row.pinned, "copied": iso(row.created_at), "collections": colls });
            match row.plain {
                Ok((text, html, _)) => {
                    v["text"] = text.into();
                    if let Some(h) = html {
                        v["html"] = h.into();
                    }
                    if let Some(t) = clipboard::images::text(conn, keys, id).map_err(e)? {
                        v["text_in_image"] = t.into();
                    }
                }
                Err(()) => v["unreadable"] = true.into(),
            }
            clips.push((id, v));
        }
    }
    Ok(Read { notes, colors: json!({ "saved": saved, "history": history }), convert: Value::Array(convert), snippets, clips })
}

/// DT1-01: makes the exported database from the staged snapshot. Unticked: no clipboard history at all, not even
/// encrypted. Ticked: rows stay sealed; plaintext rows from before 0.6 (their migration still pending) are sealed here
/// and any that can't be are left out, so the export's database never holds clipboard plaintext. Checked, then written
/// to `dest` with VACUUM INTO (no freed page carries a removed row) and checked again by `backup::snapshot`.
fn filter_snapshot(staged: &Path, keys: &Keys, include_clips: bool, dest: &Path) -> Result<(), String> {
    let e = |e: rusqlite::Error| e.to_string();
    let c = Connection::open(staged).map_err(e)?;
    let left = if include_clips {
        let _ = clipboard::encrypt_legacy(&c, keys); // all or nothing; without a key nothing is sealed
        c.execute_batch("DELETE FROM clips WHERE v = 0; DELETE FROM collection_items WHERE clip_id NOT IN (SELECT id FROM clips);
                         DELETE FROM clip_images WHERE clip_id NOT IN (SELECT id FROM clips);").map_err(e)?;
        "SELECT count(*) FROM clips WHERE v = 0"
    } else {
        c.execute_batch("DELETE FROM collection_items; DELETE FROM clip_images; DELETE FROM clips;").map_err(e)?;
        "SELECT (SELECT count(*) FROM clips) + (SELECT count(*) FROM clip_images)"
    };
    if c.query_row(left, [], |r| r.get::<_, i64>(0)).map_err(e)? != 0 {
        return Err("the database copy still holds clipboard items it must not".into());
    }
    backup::snapshot(&c, dest)
}

/// Where the export reads from; `db` is locked only while reading (a long export doesn't freeze the app).
pub struct Sources<'a> {
    pub db: &'a std::sync::Mutex<Connection>,
    pub keys: &'a Keys,
    pub config: &'a Path,
    pub images: &'a Path,
    /// Private folder (in the data folder) where the database copy is filtered before anything reaches the destination.
    pub staging: &'a Path,
}

/// `%APPDATA%\Toolbelt\export-staging`: the export's private work folder (`Sources::staging`).
pub fn staging_dir() -> PathBuf {
    config::data_dir().join("export-staging")
}

/// R2-05: removes `dir` (an export's staging copy can hold pre-0.6 clipboard plaintext), retrying briefly while another
/// process (an indexer, an antivirus scan) holds a file in it. Ok when it's gone.
pub fn remove_staging(dir: &Path) -> std::io::Result<()> {
    let mut r = Ok(());
    for wait in [0, 50, 100, 200, 400] {
        std::thread::sleep(std::time::Duration::from_millis(wait));
        r = match std::fs::remove_dir_all(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        };
        if r.is_ok() {
            break;
        }
    }
    r
}

/// Exports into a new folder `Toolbelt export <stamp>` in `parent` (built as `….partial`, renamed when complete;
/// removed on failure: we created it, so nothing of the user's is in it). The staging folder is removed either way;
/// if that fails, the result says so (and the next start removes it).
pub fn export(src: &Sources, parent: &Path, include_clips: bool, now: u64) -> Result<Summary, String> {
    let name = format!("Toolbelt export {}", crate::log::stamp(now));
    let fin = parent.join(&name);
    let work = parent.join(format!("{name}.partial"));
    if fin.exists() {
        return Err("An export with that name already exists: try again in a second".into());
    }
    let stage = src.staging.join(&name);
    std::fs::create_dir_all(src.staging).and_then(|_| std::fs::create_dir(&stage)).map_err(io("can't create the staging folder"))?;
    let r = std::fs::create_dir(&work).map_err(io("can't create the export folder")).and_then(|_| {
        let r = export_into(src, &stage, &work, &fin, include_clips);
        if r.is_err() {
            let _ = std::fs::remove_dir_all(&work);
        }
        r
    });
    let left = remove_staging(&stage).is_err();
    if left {
        logln!("export: couldn't remove the staging copy, removed at the next start");
    }
    match r {
        Ok(s) => Ok(Summary { staging_left: left, ..s }),
        Err(e) if left => Err(format!("{e} (and the private staging copy couldn't be removed: it is removed at the next start)")),
        Err(e) => Err(e),
    }
}

fn export_into(src: &Sources, stage: &Path, work: &Path, fin: &Path, include_clips: bool) -> Result<Summary, String> {
    let mut sum = Summary::default();
    let snap = stage.join("toolbelt.db");
    let data = read_db(&src.db.lock().unwrap(), src.keys, &snap, include_clips)?;
    filter_snapshot(&snap, src.keys, include_clips, &work.join("toolbelt.db"))?;

    if src.config.exists() {
        std::fs::copy(src.config, work.join("config.toml")).map_err(io("config.toml"))?;
    }
    // The image folder: every stored image (names and contents re-checked by copy_into).
    let img = work.join("images");
    std::fs::create_dir(&img).map_err(io("images"))?;
    let mut copied = HashSet::new();
    for e in std::fs::read_dir(src.images).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if images::content_type(&n).is_some() {
            match images::copy_into(src.images, &n, &img) {
                Ok(_) => {
                    copied.insert(n);
                }
                Err(_) => sum.skipped_images += 1,
            }
        }
    }
    sum.images = copied.len();
    // Notes as Markdown, images linked into ../images (a missing one keeps its link and is counted).
    let notes = work.join("notes");
    std::fs::create_dir(&notes).map_err(io("notes"))?;
    let mut taken = HashSet::new();
    for (title, text) in &data.notes {
        let md = images::rewrite_md(text, "../images", |n| {
            if !copied.contains(n) {
                sum.skipped_images += 1;
            }
            Ok(n.to_string())
        })?;
        images::write_atomic(&notes.join(unique(&mut taken, &scratch::file_name(title))), md.as_bytes())?;
        sum.notes += 1;
    }
    write_json(&work.join("colors.json"), &data.colors)?;
    write_json(&work.join("convert-history.json"), &data.convert)?;
    sum.snippets = data.snippets.len();
    write_json(&work.join("snippets.json"), &Value::Array(data.snippets))?;
    if include_clips {
        let dir = work.join("clipboard-images");
        let mut out = Vec::new();
        for (id, mut v) in data.clips {
            if v["kind"] == "image" && v.get("unreadable").is_none() {
                // One image at a time, each under a short lock.
                let png = clipboard::read(&src.db.lock().unwrap(), src.keys, id, true).ok().and_then(|r| r.plain.ok()).and_then(|p| p.2);
                match png {
                    Some(png) => {
                        std::fs::create_dir_all(&dir).map_err(io("clipboard-images"))?;
                        let f = format!("{id}.png");
                        images::write_atomic(&dir.join(&f), &png)?;
                        v["image"] = format!("clipboard-images/{f}").into();
                    }
                    None => v["unreadable"] = true.into(), // deleted or damaged since the list was read
                }
            }
            out.push(v);
        }
        sum.clips = out.len();
        write_json(&work.join("clipboard.json"), &Value::Array(out))?;
    }
    images::write_atomic(&work.join("README.txt"), README.replace('\n', "\r\n").as_bytes())?;
    std::fs::rename(&work, &fin).map_err(io("can't finish the export folder"))?;
    sum.path = fin.display().to_string();
    Ok(sum)
}

// ---------- commands ----------

#[derive(Serialize)]
pub struct DataInfo {
    /// "taken" | "not_needed" | "failed": this start's automatic backup.
    backup: &'static str,
    backup_error: Option<String>,
    backups: usize,
    newest: Option<String>,
}

#[tauri::command]
pub fn data_info(app: AppHandle) -> DataInfo {
    let (backup, backup_error) = match app.try_state::<backup::Startup>().map(|s| s.0.clone()) {
        Some(Outcome::Taken(_)) => ("taken", None),
        Some(Outcome::NotNeeded) => ("not_needed", None),
        Some(Outcome::Failed(e)) => ("failed", Some(e)),
        None => ("failed", Some("not run".into())),
    };
    let list = backup::list(&backup::dir(&config::data_dir()));
    DataInfo { backup, backup_error, backups: list.len(), newest: list.last().cloned() }
}

/// Exports to a folder picked in a native dialog (run in Rust: the webview never names a path). None if cancelled.
/// DT1-02: with the clipboard history, Rust first asks in a native dialog, before anything is written.
#[tauri::command]
pub async fn data_export(app: AppHandle, include_clipboard: bool) -> Result<Option<Summary>, String> {
    if include_clipboard {
        let mut m = app
            .dialog()
            .message(
                "The export will contain your clipboard history decrypted, as plain text (clipboard.json and clipboard-images). \
                 Anyone who can open the export folder can read it.\n\nExport the clipboard history as plain text?",
            )
            .title("Export clipboard history?")
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom("Export as plain text".into(), "Cancel".into()));
        if let Some(w) = app.get_webview_window("main") {
            m = m.parent(&w);
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        m.show(move |yes| {
            let _ = tx.send(yes);
        });
        if !rx.await.unwrap_or(false) {
            return Ok(None);
        }
    }
    let mut d = app.dialog().file().set_title("Export Toolbelt data to…");
    if let Some(w) = app.get_webview_window("main") {
        d = d.set_parent(&w);
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    d.pick_folder(move |p| {
        let _ = tx.send(p);
    });
    let Some(parent) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else { return Ok(None) };
    let db = app.state::<Db>();
    let staging = staging_dir();
    let src = Sources { db: &db.0, keys: &app.state::<Keys>(), config: &config::data_dir().join("config.toml"), images: &images::dir(), staging: &staging };
    let r = export(&src, &parent, include_clipboard, crate::log::now_secs());
    match &r {
        Ok(s) => logln!("export: done ({} notes, {} snippets, {} images, {} clips, {} images skipped)", s.notes, s.snippets, s.images, s.clips, s.skipped_images),
        Err(e) => logln!("export failed: {}", crate::log::category(e)), // R2-07: the error can quote the destination path
    }
    r.map(Some)
}

/// Opens the backups or log folder in Explorer.
#[tauri::command]
pub fn data_open(what: String) -> Result<(), String> {
    use windows::core::{w, HSTRING};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let dir: PathBuf = match what.as_str() {
        "backups" => backup::dir(&config::data_dir()),
        "logs" => crate::log::dir().ok_or("Logging isn't running")?,
        _ => return Err("Unknown folder".into()),
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let r = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(dir.as_os_str()), None, None, SW_SHOWNORMAL) };
    if r.0 as isize > 32 { Ok(()) } else { Err("Couldn't open the folder.".into()) }
}

/// Frontend uncaught errors (LG-1): never the message (it can quote user content), and nothing the page chose freely:
/// a fixed error category and one of this app's chunk names with line:col, or (`command`: a refused call nobody
/// caught) one of this app's commands and "acl" or "error". The window is the calling one.
#[tauri::command]
pub fn log_frontend_error(window: tauri::WebviewWindow, kind: String, at: String, command: Option<String>) {
    log_frontend(window.label(), &kind, &at, command.as_deref());
}

pub(crate) fn log_frontend(window: &str, kind: &str, at: &str, command: Option<&str>) {
    match command {
        Some(c) => logln!("frontend[{window}]: command {} refused ({})", frontend_command(c), if kind == "acl" { "acl" } else { "error" }),
        None => logln!("frontend[{window}]: {} at {}", frontend_kind(kind), frontend_at(at)),
    }
}

/// The app's own commands (`COMMANDS` in build.rs); anything else is "unknown".
fn frontend_command(name: &str) -> &'static str {
    env!("TOOLBELT_COMMANDS").split(',').find(|&c| c == name).unwrap_or("unknown")
}

/// JavaScript's own error constructors and the DOMException names browsers use; anything else is logged as "Error".
const JS_ERRORS: [&str; 26] = [
    "Error", "TypeError", "RangeError", "ReferenceError", "SyntaxError", "EvalError", "URIError", "AggregateError", "DOMException",
    "NotAllowedError", "AbortError", "NotFoundError", "InvalidStateError", "QuotaExceededError", "NotSupportedError", "SecurityError",
    "NetworkError", "TimeoutError", "DataError", "DataCloneError", "InvalidAccessError", "InvalidCharacterError", "HierarchyRequestError",
    "EncodingError", "NotReadableError", "OperationError",
];

fn frontend_kind(kind: &str) -> &'static str {
    JS_ERRORS.into_iter().find(|&k| k == kind).unwrap_or("Error")
}

/// This app's own Vite chunks (`assets/<name>-<hash>.js`: the entry, the dynamic imports in src/, and the shared chunks
/// Rollup names after one of their modules; `chunks_match_the_build` catches a new or renamed one).
const CHUNKS: [&str; 12] = ["index", "Flyout", "Main", "Quick", "types", "history", "editor", "markdown", "markdown-it", "purify.es", "export", "DataSettings"];

/// R2-06: `<chunk>.js:<line>:<col>` for one of `CHUNKS` (hash dropped), else "unknown". No asset lookup: Tauri's resolver
/// falls back to index.html, so it would accept any name; the logged name always comes from `CHUNKS`.
fn frontend_at(at: &str) -> String {
    let mut p = at.rsplitn(3, ':');
    let (col, line, file) = (p.next().unwrap_or(""), p.next().unwrap_or(""), p.next().unwrap_or(""));
    let num = |s: &str| (1..=7).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit());
    let hash = |h: &str| (6..=16).contains(&h.len()) && h.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c));
    let stem = file.strip_prefix("assets/").and_then(|f| f.strip_suffix(".js")).unwrap_or("");
    let chunk = CHUNKS.into_iter().filter(|c| stem.strip_prefix(c).and_then(|h| h.strip_prefix('-')).is_some_and(hash)).max_by_key(|c| c.len());
    match chunk {
        Some(c) if num(line) && num(col) => format!("{c}.js:{line}:{col}"),
        _ => "unknown".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::test_dir;
    use crate::modules::{colors, convert};

    const H: &str = "a3f1c2d4e5b6a7980a1b2c3d4e5f60718293a4b5c6d7e8f90123456789abcdef";

    fn files(root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                if e.file_type().unwrap().is_dir() {
                    stack.push(e.path());
                } else {
                    out.push(e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        out.sort();
        out
    }
    fn contains(root: &Path, needle: &str) -> Vec<String> {
        files(root).into_iter().filter(|f| std::fs::read(root.join(f)).unwrap().windows(needle.len()).any(|w| w == needle.as_bytes())).collect()
    }

    fn setup(d: &Path) -> (std::sync::Mutex<Connection>, Keys, PathBuf, PathBuf) {
        let c = Connection::open_in_memory().unwrap();
        for m in [clipboard::migrate, scratch::migrate, colors::migrate, convert::migrate] {
            m(&c).unwrap();
        }
        let keys = clipboard::test_keys(&c);
        let img = d.join("images");
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR rest".to_vec();
        let name = images::save(&img, &png).unwrap();
        std::fs::write(img.join("notes.txt"), "not an image").unwrap();
        c.execute("INSERT INTO scratch(id, text) VALUES (1, ?1)", [format!("pad ![a|300]({name}) ![b]({H}.png)")]).unwrap();
        for (t, x) in [("Plan", "# Plan\nbody"), ("Plan", "# Plan again"), ("a/b:c", "odd title")] {
            c.execute("INSERT INTO notes(title, text, created_at, updated_at) VALUES (?1, ?2, 1, 1)", [t, x]).unwrap();
        }
        c.execute("INSERT INTO saved_colors(hex, name, created_at) VALUES ('#112233', 'navy', 0)", []).unwrap();
        c.execute("INSERT INTO colors(hex) VALUES ('#445566')", []).unwrap();
        c.execute("INSERT INTO convert_history(expr, result, copy, at) VALUES ('1 km to m', '1000 m', '1000', 0)", []).unwrap();
        clipboard::store(&c, &keys, &clipboard::Captured::Text { text: "CLIP-SECRET-7731".into(), html: None }, 100, 1).unwrap();
        clipboard::store(&c, &keys, &clipboard::Captured::Image { png: vec![7, 7, 7], w: 1, h: 1 }, 100, 2).unwrap();
        clipboard::images::test_put(&c, &keys, 2, "ocr", b"OCR-SECRET-5520");
        clipboard::images::test_put(&c, &keys, 2, "thumb", b"THUMB-BYTES-5520");
        clipboard::snippets::test_save(&c, &keys, "SNIPNAME-31", "SNIPTEXT-31");
        c.execute("INSERT INTO collections(id, name) VALUES (1, 'Work')", []).unwrap();
        c.execute("INSERT INTO collection_items VALUES (1, 1)", []).unwrap();
        let cfg = d.join("config.toml");
        std::fs::write(&cfg, "history_limit = 500\n").unwrap();
        (std::sync::Mutex::new(c), keys, cfg, img)
    }

    #[test]
    fn export_contents() {
        let d = test_dir("export");
        let (db, keys, cfg, img) = setup(&d);
        let out = d.join("out");
        std::fs::create_dir(&out).unwrap();
        let staging = d.join("staging");
        let src = Sources { db: &db, keys: &keys, config: &cfg, images: &img, staging: &staging };
        let s = export(&src, &out, false, 1_796_657_445).unwrap();
        let root = out.join("Toolbelt export 20261207-153045");
        assert_eq!(s.path, root.display().to_string());
        let png = files(&img).into_iter().find(|f| f.ends_with(".png")).unwrap();
        assert_eq!(
            files(&root),
            [
                "README.txt".to_string(),
                "colors.json".into(),
                "config.toml".into(),
                "convert-history.json".into(),
                format!("images/{png}"),
                "notes/Plan (2).md".into(),
                "notes/Plan.md".into(),
                "notes/Scratchpad.md".into(),
                "notes/abc.md".into(),
                "snippets.json".into(),
                "toolbelt.db".into(),
            ],
            "no clipboard files without opting in, no .partial left"
        );
        assert_eq!((s.notes, s.snippets, s.images, s.clips, s.skipped_images), (4, 1, 1, 0, 1), "the missing image is counted");
        let pad = std::fs::read_to_string(root.join("notes/Scratchpad.md")).unwrap();
        assert_eq!(pad, format!("pad ![a|300](../images/{png}) ![b](../images/{H}.png)"));
        for s in ["CLIP-SECRET-7731", "OCR-SECRET-5520", "THUMB-BYTES-5520"] {
            assert!(contains(&root, s).is_empty(), "{s} appears nowhere");
        }
        assert_eq!((contains(&root, "SNIPNAME-31"), contains(&root, "SNIPTEXT-31")), (vec!["snippets.json".to_string()], vec!["snippets.json".to_string()]));
        let snips: Value = serde_json::from_str(&std::fs::read_to_string(root.join("snippets.json")).unwrap()).unwrap();
        assert_eq!((&snips[0]["name"], &snips[0]["text"]), (&json!("SNIPNAME-31"), &json!("SNIPTEXT-31")));
        let colors: Value = serde_json::from_str(&std::fs::read_to_string(root.join("colors.json")).unwrap()).unwrap();
        assert_eq!(colors["saved"][0]["name"], "navy");
        assert_eq!(colors["history"][0], "#445566");
        let snap = Connection::open(root.join("toolbelt.db")).unwrap();
        assert_eq!(snap.query_row("SELECT count(*) FROM notes", [], |r| r.get::<_, i64>(0)).unwrap(), 3);
        assert_eq!(snap.query_row("SELECT count(*) FROM clips", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "not even encrypted clips");
        assert_eq!(snap.query_row("SELECT count(*) FROM clip_images", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "nor their thumbnails and texts");
        // Restored on this account, the copy still opens its snippets: it carries the (DPAPI-wrapped) key.
        let restored = clipboard::snippets::rows(&snap, &clipboard::test_keys(&snap)).unwrap();
        assert_eq!(restored[0].plain, Some(("SNIPNAME-31".into(), "SNIPTEXT-31".into())));
        assert!(export(&src, &out, false, 1_796_657_445).is_err(), "never writes into an existing export");
        assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0, "staging cleaned up");

        // Opted in: decrypted clipboard history with its images.
        let s = export(&src, &out, true, 1_796_657_446).unwrap();
        let root = PathBuf::from(&s.path);
        assert_eq!(s.clips, 2);
        let clips: Value = serde_json::from_str(&std::fs::read_to_string(root.join("clipboard.json")).unwrap()).unwrap();
        assert_eq!(clips[1]["text"], "CLIP-SECRET-7731");
        assert_eq!(clips[1]["collections"][0], "Work");
        assert_eq!(clips[0]["image"], "clipboard-images/2.png");
        assert_eq!(std::fs::read(root.join("clipboard-images/2.png")).unwrap(), [7, 7, 7]);
        let sealed = Connection::open(root.join("toolbelt.db")).unwrap().query_row("SELECT count(*) FROM clips WHERE v = 1", [], |r| r.get::<_, i64>(0));
        assert_eq!(sealed.unwrap(), 2, "kept, sealed");
        assert_eq!((clips[0]["text_in_image"].as_str(), clips[1].get("text_in_image")), (Some("OCR-SECRET-5520"), None));
        for s in ["CLIP-SECRET-7731", "OCR-SECRET-5520"] {
            assert!(contains(&root, s) == ["clipboard.json"], "plaintext only in the decrypted file");
        }
        assert!(contains(&root, "THUMB-BYTES-5520").is_empty());

        // A failure part-way removes its own unfinished folder and nothing else.
        let blocked = d.join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        let bad = Sources { images: &d.join("missing"), config: &d.join("no-config.toml"), ..src };
        db.lock().unwrap().execute_batch("DROP TABLE convert_history").unwrap();
        assert!(export(&bad, &blocked, false, 1_796_657_447).is_err());
        assert_eq!(std::fs::read_dir(&blocked).unwrap().count(), 0, "no .partial left behind");
        assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0, "staging cleaned up after a failure too");
        drop((snap, db));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// DT1-01: old plaintext rows (migration still pending) are sealed in the staged copy, or left out without a key;
    /// the export's database never holds clipboard plaintext, and nothing unfiltered reaches the destination.
    #[test]
    fn export_db_never_holds_clipboard_plaintext() {
        let d = test_dir("export-legacy");
        let (db, keys, cfg, img) = setup(&d);
        db.lock().unwrap().execute("INSERT INTO clips(kind, text, v, created_at) VALUES ('text', 'LEGACY-PLAIN-8812', 0, 3)", []).unwrap();
        let staging = d.join("staging");
        let out = d.join("out");
        std::fs::create_dir(&out).unwrap();
        let none = Keys::none();
        for (keys, n, t) in [(&keys, 3, 1_796_657_445), (&none, 2, 1_796_657_446)] {
            let src = Sources { db: &db, keys, config: &cfg, images: &img, staging: &staging };
            let root = PathBuf::from(export(&src, &out, true, t).unwrap().path);
            let snap = Connection::open(root.join("toolbelt.db")).unwrap();
            let count = |sql: &str| snap.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
            assert_eq!((count("SELECT count(*) FROM clips"), count("SELECT count(*) FROM clips WHERE v = 0")), (n, 0));
            drop(snap);
            assert_eq!(contains(&root, "LEGACY-PLAIN-8812"), ["clipboard.json"], "only in the decrypted file");
        }
        assert!(contains(&out, "LEGACY-PLAIN-8812").iter().all(|f| f.ends_with("clipboard.json")));
        let live = db.lock().unwrap().query_row("SELECT v FROM clips WHERE text = 'LEGACY-PLAIN-8812'", [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(live, 0, "the live database isn't touched by an export");
        drop(db);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// R2-05: a staging copy held open by another process is retried, reported if it stays, and removed once free.
    #[test]
    fn staging_removal_retries_and_reports() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = test_dir("staging-left");
        let stage = d.join("export-staging").join("Toolbelt export x");
        std::fs::create_dir_all(&stage).unwrap();
        std::fs::write(stage.join("toolbelt.db"), "LEGACY-PLAIN").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(stage.join("toolbelt.db")).unwrap();
        assert!(remove_staging(&stage).is_err(), "still held: reported, not ignored");
        drop(held);
        assert!(remove_staging(&d.join("export-staging")).is_ok(), "the leftover goes at the next start");
        assert!(!d.join("export-staging").exists());
        assert!(remove_staging(&d.join("export-staging")).is_ok(), "nothing to remove is fine");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn frontend_fields_are_checked() {
        assert_eq!(frontend_kind("TypeError"), "TypeError");
        assert_eq!(frontend_kind("Hunter2"), "Error", "free text, even if it looks like a name");
        assert_eq!(frontend_kind("string"), "Error");
        assert_eq!(frontend_kind("NotAllowedError"), "NotAllowedError");
        assert_eq!((frontend_command("media_state"), frontend_command("log_frontend_error")), ("media_state", "log_frontend_error"));
        for bad in ["", "Hunter2", "media_state,", "get_settings,save_settings", "plugin:event|listen"] {
            assert_eq!(frontend_command(bad), "unknown", "{bad}");
        }
        assert_eq!(frontend_at("assets/index-DfHyxMgq.js:12:345"), "index.js:12:345");
        assert_eq!(frontend_at("assets/editor-Cy-Z_O1A.js:1:2"), "editor.js:1:2", "hash dropped, even with - or _");
        assert_eq!(frontend_at("assets/DataSettings-BAx3k9Lm.js:7:8"), "DataSettings.js:7:8");
        assert_eq!(frontend_at("assets/markdown-it-7eq5W7o-.js:1:2"), "markdown-it.js:1:2", "the longest chunk name wins");
        assert_eq!(frontend_at("assets/purify.es-Ju2d-MJq.js:3:4"), "purify.es.js:3:4");
        // R2-06: any other name is "unknown", even one the asset resolver would answer (it falls back to index.html).
        for bad in ["assets/Hunter2-abcdefgh.js:1:2", "assets/index-DfHyxMgq.js:12", "assets/index-DfHyxMgq.js:x:1", "my secret note", "", "?:1:1",
                    "assets/index-DfHyxMgq.js:1:12345678", r"C:\Users\x\assets/index-DfHyxMgq.js:1:2", "assets/../index-DfHyxMgq.js:1:2",
                    "assets/index.js:1:2", "assets/index-Hunter2 secret.js:1:2", "assets/indexHunter2-abcdefgh.js:1:2", "assets/editor-x.js:1:2",
                    "src/modules/scratch/editor.ts:1:2", "assets/index-DfHyxMgq.css:1:2"] {
            assert_eq!(frontend_at(bad), "unknown", "{bad}");
        }
    }

    /// `CHUNKS` covers every script the frontend build emits (checked when `dist/assets` was built).
    #[test]
    fn chunks_match_the_build() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dist/assets");
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.ends_with(".js") {
                assert_ne!(frontend_at(&format!("assets/{n}:1:1")), "unknown", "{n}: add its chunk name to CHUNKS");
            }
        }
    }
}
