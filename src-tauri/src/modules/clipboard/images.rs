//! CB-9 / CB-10: what Toolbelt derives from copied images, on one background thread: a small thumbnail and the text the
//! local Windows OCR finds. One image at a time, the newest first; older images follow slowly. Both results are sealed
//! like the clip itself (`Keys`, own field names) before they reach the database: never plain, no temp file, never logged.

use super::{e, field, off_ui, win, Keys, R};
use crate::{logln, Db};
use image::imageops;
use image::{DynamicImage, RgbaImage};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// Older images wait this long after the start, then this long between two of them. A new copy cuts either short.
const START: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_secs(1);
const THUMB: (u32, u32) = (160, 96);
pub(super) const MAX_TEXT: usize = 64 << 10;

/// Beside `clips` rather than in it: SQLite walks a whole image's pages to reach a column stored after it, and a search
/// reads every recognised text. `ocr`: NULL not read yet, else sealed (an empty text means none was found).
pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS clip_images(
            clip_id INTEGER PRIMARY KEY REFERENCES clips(id) ON DELETE CASCADE,
            ocr BLOB,   -- sealed text found in the image
            thumb BLOB  -- sealed small PNG
         );",
    )
}

/// The background worker's controls.
pub struct Images {
    wake: Sender<()>,
    /// "Find text in copied images" (config `clipboard_ocr`).
    read_text: AtomicBool,
}

/// An image was stored: look for work now.
pub(super) fn wake(app: &AppHandle) {
    let _ = app.state::<Images>().wake.send(()); // no worker while the module is off
}

/// `run`: the clipboard module is on and new items can be encrypted. With the setting off, texts left by an interrupted
/// wipe go now.
pub(super) fn setup(app: &AppHandle, run: bool, read_text: bool) {
    let (tx, rx) = mpsc::channel();
    app.manage(Images { wake: tx, read_text: AtomicBool::new(read_text) });
    if !read_text {
        if let Err(err) = wipe_text(&app.state::<Db>().0.lock().unwrap()) {
            logln!("clipboard: removing the texts found in images failed, retried at the next start: {err}");
        }
    }
    if run {
        let app = app.clone();
        std::thread::spawn(move || worker(&app, &rx));
    }
}

/// Saves the settings around the switch. `save` returns the setting now in effect. `off`: this save turns it off, so every
/// stored text is wiped first; a recognition still running stores nothing (it checks the switch under the database lock,
/// and the switch is off before the wipe takes that lock). If the wipe fails `save` isn't called; if either fails the
/// setting is as before and reading goes on. The database lock is released before `save`, which takes the config's.
pub fn switch_text<E>(images: &Images, db: &Db, off: bool, wipe_failed: impl FnOnce(String) -> E, save: impl FnOnce() -> Result<bool, E>) -> Result<(), E> {
    let was = images.read_text.load(Ordering::SeqCst);
    let mut wiped = Ok(0);
    if off {
        images.read_text.store(false, Ordering::SeqCst);
        wiped = wipe_text(&db.0.lock().unwrap());
    }
    let saved = wiped.map_err(|err| wipe_failed(e(err))).and_then(|_| save());
    let on = *saved.as_ref().unwrap_or(&was);
    images.read_text.store(on, Ordering::SeqCst);
    if on && (off || !was) {
        let _ = images.wake.send(()); // no worker while the module is off
    }
    saved.map(drop)
}

fn wipe_text(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute("UPDATE clip_images SET ocr = NULL WHERE ocr IS NOT NULL", [])
}

// ---------- the worker ----------

struct Job {
    id: i64,
    thumb: bool,
    text: bool,
    v: i64,
    data: Vec<u8>,
}

/// The newest image still missing something, `tried` ones excepted (they failed: the next start tries again).
fn next(conn: &Connection, read_text: bool, tried: &HashSet<i64>) -> rusqlite::Result<Option<Job>> {
    let mut st = conn.prepare(
        "SELECT c.id, i.thumb IS NULL, ?1 AND i.ocr IS NULL FROM clips c LEFT JOIN clip_images i ON i.clip_id = c.id
         WHERE c.kind = 'image' AND (i.thumb IS NULL OR (?1 AND i.ocr IS NULL)) ORDER BY c.id DESC",
    )?;
    let mut rows = st.query([read_text])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        if !tried.contains(&id) {
            let (v, data) = conn.query_row("SELECT v, data FROM clips WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get::<_, Option<Vec<u8>>>(1)?)))?;
            return Ok(Some(Job { id, thumb: r.get(1)?, text: r.get(2)?, v, data: data.unwrap_or_default() }));
        }
    }
    Ok(None)
}

fn worker(app: &AppHandle, rx: &Receiver<()>) {
    let mut tried = HashSet::new();
    let mut wait = Some(START); // None: nothing left to do
    loop {
        let woken = match wait {
            Some(t) => rx.recv_timeout(t),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        if woken == Err(RecvTimeoutError::Disconnected) {
            return;
        }
        while rx.try_recv().is_ok() {}
        let read_text = app.state::<Images>().read_text.load(Ordering::SeqCst);
        let job = next(&app.state::<Db>().0.lock().unwrap(), read_text, &tried);
        wait = match job {
            Ok(Some(job)) => {
                let id = job.id;
                if let Err(why) = process(app, job) {
                    if tried.is_empty() {
                        logln!("clipboard: a copied image couldn't be processed ({why}); more like it aren't logged");
                    }
                    tried.insert(id);
                }
                Some(PAUSE)
            }
            Ok(None) => None,
            Err(err) => {
                logln!("clipboard: looking for new images failed: {err}");
                None
            }
        };
    }
}

/// Errors name the step only.
fn process(app: &AppHandle, job: Job) -> Result<(), String> {
    let (db, keys) = (app.state::<Db>(), app.state::<Keys>());
    let img = decode(&keys, job.v, &job.data).ok_or("unreadable image")?;
    drop(job.data);
    if job.thumb {
        let png = thumbnail(&img).ok_or("no thumbnail")?;
        put(&db.0.lock().unwrap(), &keys, job.id, "thumb", &png)?;
        let _ = app.emit("clip-image", job.id);
    }
    if job.text {
        let text = read_text(img).map_err(|err| format!("text recognition failed: {}", err.code()))?;
        let conn = db.0.lock().unwrap();
        if app.state::<Images>().read_text.load(Ordering::SeqCst) {
            put(&conn, &keys, job.id, "ocr", cap(&text).as_bytes())?;
            drop(conn);
            let _ = app.emit("clip-image", job.id);
        }
    }
    Ok(())
}

/// The clip's PNG, decoded. None if it can't be decrypted, isn't a PNG or is over CB-7's pixel cap.
fn decode(keys: &Keys, v: i64, data: &[u8]) -> Option<RgbaImage> {
    let png = field(keys, v, "data", data.into()).ok()??;
    win::png_dims(&png)?;
    Some(image::load_from_memory_with_format(&png, image::ImageFormat::Png).ok()?.into_rgba8())
}

/// Fitted into THUMB, never enlarged. A long strip keeps only its middle: lists show a 4:3 cut of it (`cover`), which
/// would otherwise be a few blurred pixels.
fn thumbnail(img: &RgbaImage) -> Option<Vec<u8>> {
    let (w, h) = img.dimensions();
    let (cw, ch) = (w.min(h.saturating_mul(2)), h.min(w.saturating_mul(2)));
    let middle = imageops::crop_imm(img, (w - cw) / 2, (h - ch) / 2, cw, ch);
    let k = (THUMB.0 as f64 / cw as f64).min(THUMB.1 as f64 / ch as f64).min(1.0);
    let px = |v: u32| ((v as f64 * k).round() as u32).max(1);
    let small = DynamicImage::ImageRgba8(imageops::thumbnail(&*middle, px(cw), px(ch)));
    let small = if small.as_rgba8()?.pixels().all(|p| p[3] == 255) { DynamicImage::ImageRgb8(small.into_rgb8()) } else { small };
    let mut out = Vec::new();
    small.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(out)
}

/// The text in an image (local Windows OCR), its transparent parts read as white.
fn read_text(mut img: RgbaImage) -> windows::core::Result<String> {
    for p in img.pixels_mut() {
        let [r, g, b, a] = p.0;
        let on_white = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
        p.0 = [on_white(b), on_white(g), on_white(r), 255]; // BGRA
    }
    let (w, h) = img.dimensions();
    crate::modules::ocr::recognize(w as i32, h as i32, img.into_raw())
}

/// At most MAX_TEXT bytes, cut between characters.
fn cap(text: &str) -> &str {
    let mut n = text.len().min(MAX_TEXT);
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    &text[..n]
}

// ---------- storage ----------

/// Seals `bytes` into `col` ("thumb" | "ocr", also the sealed field's name). Nothing is stored without a key, nor for a
/// clip deleted meanwhile.
fn put(conn: &Connection, keys: &Keys, id: i64, col: &str, bytes: &[u8]) -> R<()> {
    let sealed = keys.seal(col, bytes)?;
    let sql = format!(
        "INSERT INTO clip_images(clip_id, {col}) SELECT id, ?2 FROM clips WHERE id = ?1
         ON CONFLICT(clip_id) DO UPDATE SET {col} = excluded.{col}"
    );
    conn.execute(&sql, params![id, sealed]).map(drop).map_err(e)
}

fn sealed(conn: &Connection, id: i64, col: &str) -> rusqlite::Result<Option<Vec<u8>>> {
    let r = conn.query_row(&format!("SELECT {col} FROM clip_images WHERE clip_id = ?1"), [id], |r| r.get(0)).optional()?;
    Ok(r.flatten())
}

/// The text found in an image clip: None while it hasn't been read (or can't be decrypted here), empty if there is none.
pub fn text(conn: &Connection, keys: &Keys, id: i64) -> rusqlite::Result<Option<String>> {
    Ok(sealed(conn, id, "ocr")?.and_then(|b| keys.open("ocr", &b)).and_then(|b| String::from_utf8(b).ok()))
}

/// `text` on one line, `len` characters around the first match of `q` (lowercase); None if it isn't in there.
pub(crate) fn excerpt(text: &str, q: &str, len: usize) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let byte = line.to_lowercase().find(q)?;
    // Lowercase can change a character's length: count the originals whose lowercase ends before the match.
    let mut end = 0;
    let before = |c: &char| {
        end += c.to_lowercase().map(char::len_utf8).sum::<usize>();
        end <= byte
    };
    let at = line.chars().take_while(before).count();
    let start = at.saturating_sub(12);
    let body: String = line.chars().skip(start).take(len).collect();
    let end = if start + len < line.chars().count() { "…" } else { "" };
    Some(format!("{}{body}{end}", if start > 0 { "…" } else { "" }))
}

/// A clip's thumbnail (PNG bytes, returned raw). An error while there is none: the page keeps the glyph and asks again
/// on `clip-image`.
#[tauri::command]
pub async fn clip_thumb(app: AppHandle, id: i64) -> R<tauri::ipc::Response> {
    off_ui(move || {
        let blob = sealed(&app.state::<Db>().0.lock().unwrap(), id, "thumb").map_err(e)?;
        let png = blob.and_then(|b| app.state::<Keys>().open("thumb", &b)).ok_or("No thumbnail")?;
        Ok(tauri::ipc::Response::new(png))
    })
    .await
}

#[cfg(test)]
pub(crate) fn test_put(conn: &Connection, keys: &Keys, id: i64, col: &str, bytes: &[u8]) {
    put(conn, keys, id, col, bytes).unwrap();
}

#[cfg(test)]
mod tests {
    use super::super::{crypt, list, load_plain, migrate, store, Captured};
    use super::*;

    fn png(w: u32, h: u32, px: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        let img = RgbaImage::from_fn(w, h, |x, y| image::Rgba(px(x, y)));
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }
    fn db() -> (Connection, Keys) {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        let k = crypt::test_keys(&c);
        (c, k)
    }
    fn image(c: &Connection, k: &Keys, png: Vec<u8>, now: i64) -> i64 {
        store(c, k, &Captured::Image { png, w: 1, h: 1 }, 100, now).unwrap()
    }
    fn size(png: &[u8]) -> (u32, u32) {
        win::png_dims(png).unwrap()
    }

    #[test]
    fn thumbnails_fit_and_are_never_enlarged() {
        let t = |w, h| size(&thumbnail(&RgbaImage::from_pixel(w, h, image::Rgba([9, 9, 9, 255]))).unwrap());
        assert_eq!(t(1920, 1080), (160, 90));
        assert_eq!(t(1000, 1000), (96, 96));
        assert_eq!(t(20, 10), (20, 10), "small images stay as they are");
        assert_eq!(t(1400, 90), (160, 80), "the middle of a strip");
        assert_eq!(t(90, 1400), (48, 96));
        assert_eq!(t(1, 1), (1, 1));
        let strip = RgbaImage::from_fn(1000, 100, |x, _| image::Rgba([if (400..600).contains(&x) { 200 } else { 0 }, 0, 0, 128]));
        let out = image::load_from_memory(&thumbnail(&strip).unwrap()).unwrap().into_rgba8();
        assert!(out.pixels().all(|p| p.0 == [200, 0, 0, 128]), "centred, transparency kept");
    }

    /// Encryption at rest: neither the text nor the picture is ever stored in plain, and without a key nothing is stored.
    #[test]
    fn derived_data_is_sealed() {
        let (c, k) = db();
        let id = image(&c, &k, png(4, 4, |_, _| [1, 2, 3, 255]), 1);
        let thumb = thumbnail(&RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))).unwrap();
        assert!(put(&c, &Keys::none(), id, "ocr", b"OCR-SECRET-41").is_err());
        assert_eq!(c.query_row("SELECT count(*) FROM clip_images", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "no key, nothing stored");
        put(&c, &k, id, "thumb", &thumb).unwrap();
        put(&c, &k, id, "ocr", b"OCR-SECRET-41").unwrap();
        let (o, t): (Vec<u8>, Vec<u8>) = c.query_row("SELECT ocr, thumb FROM clip_images", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert!(!o.windows(6).any(|w| w == b"SECRET") && !t.windows(4).any(|w| w == b"\x89PNG"));
        assert_eq!(text(&c, &k, id).unwrap().as_deref(), Some("OCR-SECRET-41"));
        assert_eq!(k.open("thumb", &t).unwrap(), thumb);
        assert!(k.open("text", &o).is_none(), "bound to its field");
        // Another account's key: not read yet, never misread.
        let other = db().1;
        assert_eq!(text(&c, &other, id).unwrap(), None);
    }

    /// Works through everything once, the newest first; failures wait for the next start; an empty text isn't retried.
    #[test]
    fn work_order_and_retries() {
        let (c, k) = db();
        let a = image(&c, &k, png(2, 2, |_, _| [0; 4]), 1);
        let b = image(&c, &k, png(3, 3, |_, _| [0; 4]), 2);
        store(&c, &k, &Captured::Text { text: "t".into(), html: None }, 100, 3).unwrap();
        let mut tried = HashSet::new();
        let j = next(&c, true, &tried).unwrap().unwrap();
        assert_eq!((j.id, j.thumb, j.text), (b, true, true));
        assert_eq!(decode(&k, j.v, &j.data).unwrap().dimensions(), (3, 3));
        put(&c, &k, b, "thumb", b"x").unwrap();
        assert_eq!(next(&c, false, &tried).unwrap().unwrap().id, a, "with the setting off a thumbnail is enough");
        let j = next(&c, true, &tried).unwrap().unwrap();
        assert_eq!((j.id, j.thumb, j.text), (b, false, true));
        put(&c, &k, b, "ocr", b"").unwrap();
        assert_eq!(text(&c, &k, b).unwrap().as_deref(), Some(""), "read, nothing found");
        assert_eq!(next(&c, true, &tried).unwrap().unwrap().id, a);
        tried.insert(a);
        assert!(next(&c, true, &tried).unwrap().is_none());
        assert_eq!(wipe_text(&c).unwrap(), 1);
        assert_eq!(next(&c, true, &tried).unwrap().unwrap().id, b, "turned on again: read again");
        assert!(decode(&k, 1, b"junk").is_none() && decode(&k, 0, b"not a png").is_none() && decode(&k, 7, b"").is_none());
    }

    /// Turning the setting off: wiped before it is saved; when either fails it stays on and reading goes on.
    #[test]
    fn turning_it_off_wipes_first_or_changes_nothing() {
        let (c, k) = db();
        let id = image(&c, &k, png(2, 2, |_, _| [0; 4]), 1);
        put(&c, &k, id, "ocr", b"words").unwrap();
        c.execute_batch("CREATE TEMP TRIGGER fail_wipe BEFORE UPDATE OF ocr ON clip_images BEGIN SELECT RAISE(FAIL, 'injected'); END;").unwrap();
        let db = Db(std::sync::Mutex::new(c));
        let (tx, rx) = mpsc::channel();
        let images = Images { wake: tx, read_text: AtomicBool::new(true) };
        let on = || images.read_text.load(Ordering::SeqCst);
        let found = || text(&db.0.lock().unwrap(), &k, id).unwrap();

        let r = switch_text(&images, &db, true, |err| err, || panic!("saved although the texts are still there"));
        assert!(r.unwrap_err().contains("injected"));
        assert!(on() && rx.try_recv().is_ok(), "reading goes on");
        assert_eq!(found().as_deref(), Some("words"));

        db.0.lock().unwrap().execute_batch("DROP TRIGGER fail_wipe").unwrap();
        let r = switch_text(&images, &db, true, |err| err, || {
            assert!(!on(), "nothing is stored meanwhile");
            assert!(db.0.try_lock().is_ok(), "the database isn't held while the config is saved");
            Err("disk full".to_string())
        });
        assert_eq!(r, Err("disk full".into()));
        assert!(on() && rx.try_recv().is_ok(), "read again");
        assert_eq!(found(), None);

        switch_text(&images, &db, true, |err| err, || Ok(false)).unwrap();
        assert!(!on() && rx.try_recv().is_err());
        switch_text(&images, &db, false, |err| err, || Ok(false)).unwrap();
        assert!(!on() && rx.try_recv().is_err(), "another setting's save");
        switch_text(&images, &db, false, |err| err, || Ok(true)).unwrap();
        assert!(on() && rx.try_recv().is_ok(), "turned on");
        switch_text(&images, &db, false, |err| err, || Ok(true)).unwrap();
        assert!(on() && rx.try_recv().is_err(), "an unrelated save doesn't hurry the worker");
    }

    /// A clip deleted (or pruned) takes its picture and text with it, also while they are being made.
    #[test]
    fn deleted_with_the_clip() {
        let (c, k) = db();
        let id = image(&c, &k, png(2, 2, |_, _| [0; 4]), 1);
        put(&c, &k, id, "ocr", b"x").unwrap();
        c.execute("DELETE FROM clips WHERE id = ?1", [id]).unwrap();
        put(&c, &k, id, "thumb", b"late").unwrap();
        assert_eq!(c.query_row("SELECT count(*) FROM clip_images", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn search_finds_text_in_images() {
        let (c, k) = db();
        let id = image(&c, &k, png(2, 2, |_, _| [0; 4]), 1);
        assert!(list(&c, &k, "invoice", "recent").unwrap().is_empty());
        put(&c, &k, id, "ocr", "Dear customer,\r\nplease pay the INVOICE  n° 42\r\nÉté".as_bytes()).unwrap();
        let l = list(&c, &k, "invoice n° 42", "recent").unwrap();
        assert_eq!(l[0].found.as_deref(), Some("…ase pay the INVOICE n° 42 Été"), "across line breaks and spaces");
        assert_eq!(list(&c, &k, "été", "recent").unwrap().len(), 1);
        assert_eq!(list(&c, &k, "image", "recent").unwrap()[0].found, None, "found by its label");
        assert_eq!(list(&c, &k, "", "recent").unwrap()[0].found, None);
        assert!(list(&c, &k, "invoice", "pinned").unwrap().is_empty(), "filters still apply");
        assert!(matches!(load_plain(&c, &k, id).unwrap(), Captured::Text { text, html: None } if text.contains("INVOICE  n° 42")));
        wipe_text(&c).unwrap();
        assert!(list(&c, &k, "invoice", "recent").unwrap().is_empty(), "wiped: not found any more");
    }

    #[test]
    fn excerpts_and_cap() {
        assert_eq!(excerpt("abc", "x", 120), None);
        assert_eq!(excerpt("Hello World", "world", 120).as_deref(), Some("Hello World"));
        let long = format!("{} needle {}", "a ".repeat(50), "b ".repeat(200));
        let x = excerpt(&long, "needle", 120).unwrap();
        assert!(x.starts_with('…') && x.ends_with('…') && x.find("needle").unwrap() < 20 && x.chars().count() == 122);
        assert_eq!(excerpt("İİİİ target", "target", 120).as_deref(), Some("İİİİ target"), "lowercase longer than the original");
        let x = excerpt(&format!("{}target", "İΣ ".repeat(40)), "target", 120).unwrap();
        assert_eq!(x, "…İΣ İΣ İΣ İΣ target", "12 of the original characters before the match");
        assert_eq!(excerpt("ΟΔΟΣ x", "οδος", 120).as_deref(), Some("ΟΔΟΣ x"), "a final sigma");
        assert_eq!(excerpt("abc", "", 120).as_deref(), Some("abc"));
        let (same, t) = (format!("{}b", "a".repeat(MAX_TEXT)), std::time::Instant::now());
        assert!(excerpt(&same, &format!("{}b", "a".repeat(MAX_TEXT / 2)), 120).unwrap().starts_with('…'));
        assert!(t.elapsed().as_secs() < 5, "one search, however repetitive the text: {:?}", t.elapsed());
        assert_eq!(cap("short"), "short");
        let big = "é".repeat(MAX_TEXT);
        assert_eq!(cap(&format!("a{big}")).len(), MAX_TEXT - 1, "cut between characters");
    }

    /// The real Windows OCR over a drawn text, black on transparent (nothing to check where Windows has no OCR language).
    #[test]
    fn reads_drawn_text() {
        const FONT: [(char, [u8; 7]); 5] = [
            ('H', [17, 17, 17, 31, 17, 17, 17]), ('E', [31, 16, 16, 30, 16, 16, 31]), ('L', [16, 16, 16, 16, 16, 16, 31]),
            ('O', [14, 17, 17, 17, 17, 17, 14]), ('T', [31, 4, 4, 4, 4, 4, 4]),
        ];
        let img = RgbaImage::from_fn(330, 85, |x, y| {
            let (cx, cy) = ((x / 5) as i32 - 5, (y / 5) as i32 - 5);
            let row = |rows: &[u8; 7]| rows[cy as usize] >> (4 - cx % 6) & 1 == 1;
            let on = (0..7).contains(&cy) && cx >= 0 && cx % 6 < 5 && "HOTEL".chars().nth(cx as usize / 6).is_some_and(|c| FONT.iter().any(|(f, rows)| *f == c && row(rows)));
            image::Rgba([0, 0, 0, if on { 255 } else { 0 }])
        });
        match read_text(img) {
            Ok(t) => assert_eq!(t, "HOTEL"),
            Err(e) => println!("no OCR here: {}", e.code()),
        }
    }
}
