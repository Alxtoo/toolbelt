//! Scratchpad images (SP-3): content-addressed files in `data_dir()/images/<sha256>.<ext>`, served to the
//! webview by the `tbimg` URI scheme. Markdown references them by bare name, Obsidian style: `![alt|300](<name>)`.

use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

pub const MAX_BYTES: usize = 20 * 1024 * 1024;
/// An unreferenced image is kept this long: it may belong to an edit that is not saved yet.
pub const ORPHAN_AGE: Duration = Duration::from_secs(24 * 3600);
/// Where the webview loads images from (WebView2 maps custom schemes to http://<scheme>.localhost).
pub const URL_BASE: &str = "http://tbimg.localhost/";

/// Save (which refreshes an existing file's age) and sweep (which reads it, then deletes) never interleave.
static LOCK: Mutex<()> = Mutex::new(());

pub fn dir() -> PathBuf {
    crate::config::data_dir().join("images")
}

/// The file type the bytes really are (magic bytes), as the extension to store them under.
fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("gif")
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

fn mime(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// `^[0-9a-f]{64}\.(png|jpe?g|gif|webp)$`, the only names ever served or deleted. Returns the content type.
pub fn content_type(name: &str) -> Option<&'static str> {
    let (hash, ext) = name.split_once('.')?;
    if hash.len() != 64 || !hash.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    mime(ext)
}

/// A file name nobody can predict, for temp files created with `create_new` (std's per-process random hash keys).
pub fn unique(prefix: &str) -> String {
    use std::hash::BuildHasher;
    format!("{prefix}.{:016x}.tmp", std::collections::hash_map::RandomState::new().hash_one(SystemTime::now()))
}

/// Writes `bytes` to a new temp file beside `path` (never an existing file or link), then renames it over `path`.
/// The target is untouched unless every byte was written.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(unique(&format!(".{name}")));
    // Only a temp file this call created is ever removed.
    let mut f = std::fs::File::options().write(true).create_new(true).open(&tmp).map_err(|e| e.to_string())?;
    let r = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    let r = r.and_then(|_| std::fs::rename(&tmp, path));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.map_err(|e| e.to_string())
}

/// A stored image's type and bytes, re-checked on every read: a valid name, a regular file whose real path is inside
/// the (real) image folder (no link or junction out of it), at most 20 MB, and magic bytes matching its extension.
pub fn load(dir: &Path, name: &str) -> Result<(&'static str, Vec<u8>), String> {
    let missing = || format!("Image {name} is missing from the image folder");
    let ct = content_type(name).ok_or_else(missing)?;
    let real = std::fs::canonicalize(dir.join(name)).map_err(|_| missing())?;
    if real.parent() != Some(std::fs::canonicalize(dir).map_err(|_| missing())?.as_path()) || !real.is_file() {
        return Err(missing());
    }
    let mut b = vec![];
    std::fs::File::open(&real).and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_end(&mut b)).map_err(|_| missing())?;
    if b.len() > MAX_BYTES || sniff(&b).and_then(mime) != Some(ct) {
        return Err(format!("Image {name} is damaged"));
    }
    Ok((ct, b))
}

/// Stores a pasted/dropped image and returns its name. Rejects anything that isn't a real image or is over 20 MB.
pub fn save(dir: &Path, bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > MAX_BYTES {
        return Err("Image too large: up to 20 MB".into());
    }
    let ext = sniff(bytes).ok_or("Not a PNG, JPEG, GIF or WebP image")?;
    let name = format!("{:x}.{ext}", Sha256::digest(bytes));
    let _g = LOCK.lock().unwrap();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(&name);
    if path.exists() {
        // Same content again: make it young so the sweep keeps it until the note using it is saved.
        let f = std::fs::File::options().write(true).open(&path).map_err(|e| e.to_string())?;
        f.set_modified(SystemTime::now()).map_err(|e| e.to_string())?;
    } else {
        write_atomic(&path, bytes)?;
    }
    Ok(name)
}

/// Adds to `out` every hash of `stored` that the text mentions: any 64-hex window, any case, in any context. Deliberately
/// loose: a false hit only keeps a file, a miss would delete one in use. The renderer shows an image only when its
/// name appears literally in the text (markdown.ts), so everything it can show is kept.
fn mentioned(text: &str, stored: &HashSet<String>, out: &mut HashSet<String>) {
    let t = text.to_ascii_lowercase();
    let b = t.as_bytes();
    let mut run = 0;
    for i in 0..b.len() {
        run = if b[i].is_ascii_hexdigit() { run + 1 } else { 0 };
        if run >= 64 && stored.contains(&t[i + 1 - 64..=i]) {
            out.insert(t[i + 1 - 64..=i].to_string());
        }
    }
}

/// Deletes stored images whose hash no text mentions and that are older than `ORPHAN_AGE`. Returns their names.
/// The caller holds the database lock across this call, so no note can be saved between the check and the delete.
pub fn sweep<'a>(dir: &Path, texts: impl IntoIterator<Item = &'a str>, now: SystemTime) -> Vec<String> {
    let _g = LOCK.lock().unwrap();
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let old: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok().filter(|n| content_type(n).is_some())?;
            let aged = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age >= ORPHAN_AGE));
            (aged && e.file_type().is_ok_and(|t| t.is_file())).then(|| (name, e.path()))
        })
        .collect();
    let stored: HashSet<String> = old.iter().map(|(n, _)| n[..64].to_string()).collect();
    let mut used = HashSet::new();
    for t in texts {
        mentioned(t, &stored, &mut used);
    }
    old.into_iter().filter(|(n, p)| !used.contains(&n[..64]) && std::fs::remove_file(p).is_ok()).map(|(n, _)| n).collect()
}

/// The `tbimg` scheme: serves only valid names from the image folder, with their real content type.
pub fn serve(path: &str) -> tauri::http::Response<Vec<u8>> {
    let name = path.strip_prefix('/').unwrap_or(path);
    let found = load(&dir(), name).ok();
    let r = tauri::http::Response::builder()
        .header("X-Content-Type-Options", "nosniff")
        .header("Content-Security-Policy", "default-src 'none'");
    match found {
        Some((ct, body)) => r.header("Content-Type", ct).header("Cache-Control", "max-age=31536000, immutable").body(body),
        None => r.status(404).body(vec![]),
    }
    .unwrap()
}

/// Percent-encodes everything outside RFC 3986's unreserved set (and `keep`), byte by byte.
pub fn pct(s: &str, keep: &[u8]) -> String {
    let mut o = String::new();
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || b"-._~".contains(&c) || keep.contains(&c) {
            o.push(c as char);
        } else {
            o.push_str(&format!("%{c:02X}"));
        }
    }
    o
}

/// Markdown export: points bare image links `](<name>` at `<folder>/<file>`, where `file = copy(name)` (called once
/// per distinct name: it copies the image and returns the file name it got). `/` in `folder` separates path segments.
pub fn rewrite_md(text: &str, folder: &str, mut copy: impl FnMut(&str) -> Result<String, String>) -> Result<String, String> {
    let folder = pct(folder, b"/");
    let mut out = String::with_capacity(text.len());
    let mut done = std::collections::HashMap::new();
    let mut rest = text;
    while let Some(i) = rest.find("](") {
        let (head, tail) = rest.split_at(i + 2);
        out.push_str(head);
        let end = tail.find(|c: char| c == ')' || c.is_whitespace()).unwrap_or(tail.len());
        let name = &tail[..end];
        if content_type(name).is_some() {
            if !done.contains_key(name) {
                done.insert(name.to_string(), copy(name)?);
            }
            out.push_str(&format!("{folder}/{}", pct(&done[name], b"")));
            rest = &tail[end..];
        } else {
            rest = tail;
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// Copies a stored image into `dest` as `name`, or reuses an identical file already there; a different file of that
/// name is never overwritten: the copy goes to `<hash>-1.<ext>`, `-2`… instead. Returns the file name used.
pub fn copy_into(src: &Path, name: &str, dest: &Path) -> Result<String, String> {
    let (_, bytes) = load(src, name)?;
    let (hash, ext) = name.split_once('.').unwrap_or((name, ""));
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    for n in 0..100 {
        let file = if n == 0 { name.to_string() } else { format!("{hash}-{n}.{ext}") };
        let r = std::fs::File::options().write(true).create_new(true).open(dest.join(&file));
        match r {
            Ok(mut f) => {
                let r = f.write_all(&bytes);
                drop(f);
                if let Err(e) = r {
                    let _ = std::fs::remove_file(dest.join(&file)); // we created it: don't leave a partial copy
                    return Err(format!("{file}: {e}"));
                }
                return Ok(file);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let same = std::fs::symlink_metadata(dest.join(&file)).is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64)
                    && std::fs::read(dest.join(&file)).is_ok_and(|b| b == bytes);
                if same {
                    return Ok(file);
                }
            }
            Err(e) => return Err(format!("{file}: {e}")),
        }
    }
    Err(format!("{name}: too many files of that name in {}", dest.display()))
}

/// Rewrites the `src` of every `<img>` in rendered (DOMPurify-serialized) HTML that is `http://tbimg.localhost/<name>`
/// with a valid name to `f(name)` (data URI, file URL…). Tags and quoted attributes are parsed, so link targets, other
/// attributes and text are never touched. The first error from `f` stops the rewrite.
pub fn rewrite_srcs(html: &str, mut f: impl FnMut(&str) -> Result<String, String>) -> Result<String, String> {
    let b = html.as_bytes();
    let mut out = String::with_capacity(html.len());
    let (mut copied, mut i) = (0, 0);
    while let Some(lt) = html[i..].find('<').map(|p| p + i) {
        if html[lt..].starts_with("<!--") {
            i = html[lt..].find("-->").map_or(b.len(), |p| lt + p + 3);
            continue;
        }
        let name_end = (lt + 1..b.len()).find(|&j| !b[j].is_ascii_alphanumeric()).unwrap_or(b.len());
        let is_img = html[lt + 1..name_end].eq_ignore_ascii_case("img");
        // Attributes: name, optional `=` and a value ("…", '…' or bare), until `>`.
        let mut j = name_end;
        while j < b.len() && b[j] != b'>' {
            if b[j].is_ascii_whitespace() || b[j] == b'/' {
                j += 1;
                continue;
            }
            let a = j;
            while j < b.len() && !b" \t\n\r\x0c/>=".contains(&b[j]) {
                j += 1;
            }
            let attr = &html[a..j];
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= b.len() || b[j] != b'=' {
                continue;
            }
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let (vs, ve) = match b.get(j) {
                Some(&q @ (b'"' | b'\'')) => {
                    let e = html[j + 1..].find(q as char).map_or(b.len(), |p| j + 1 + p);
                    (j + 1, e)
                }
                _ => (j, (j..b.len()).find(|&k| b[k].is_ascii_whitespace() || b[k] == b'>').unwrap_or(b.len())),
            };
            j = if ve < b.len() && b[ve] != b'>' && !b[ve].is_ascii_whitespace() { ve + 1 } else { ve };
            let value = &html[vs..ve];
            if let Some(n) = value.strip_prefix(URL_BASE).filter(|n| is_img && attr.eq_ignore_ascii_case("src") && content_type(n).is_some()) {
                out.push_str(&html[copied..vs]);
                out.push_str(&f(n)?);
                copied = ve;
            }
        }
        i = (j + 1).min(b.len());
    }
    out.push_str(&html[copied..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tb-images-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn name_validation() {
        for ok in ["png", "jpg", "jpeg", "gif", "webp"] {
            assert!(content_type(&format!("{H}.{ok}")).is_some(), "{ok}");
        }
        assert_eq!(content_type(&format!("{H}.jpeg")), Some("image/jpeg"));
        for bad in [
            format!("{}.png", &H[1..]),             // 63 hex
            format!("{H}0.png"),                    // 65 hex
            format!("{}.png", H.to_uppercase()),    // uppercase
            format!("{H}.svg"),                     // not a raster type
            format!("{H}.png.exe"),
            format!("{H}.PNG"),
            format!("../{H}.png"),
            format!("..\\{}.png", &H[3..]),
            format!("{H}.png/"),
            format!("{H}.png%00"),
            format!("{H}"),
            String::new(),
        ] {
            assert!(content_type(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn save_checks_and_dedupes() {
        let d = tmp("save");
        assert!(save(&d, b"<svg onload=alert(1)>").is_err(), "not an image");
        assert!(save(&d, b"GIF8").is_err());
        let mut big = PNG.to_vec();
        big.resize(MAX_BYTES + 1, 0);
        assert!(save(&d, &big).is_err(), "over 20 MB");
        let a = save(&d, PNG).unwrap();
        assert_eq!(a, format!("{:x}.png", Sha256::digest(PNG)));
        assert!(content_type(&a).is_some());
        assert_eq!(std::fs::read(d.join(&a)).unwrap(), PNG);
        assert_eq!(save(&d, PNG).unwrap(), a, "same bytes, same file");
        assert!(save(&d, b"\xFF\xD8\xFF\xE0jfif").unwrap().ends_with(".jpg"));
        assert!(save(&d, b"GIF89a....").unwrap().ends_with(".gif"));
        assert!(save(&d, b"RIFF\0\0\0\0WEBPVP8 ").unwrap().ends_with(".webp"));
        assert!(save(&d, b"RIFF\0\0\0\0WAVEfmt ").is_err());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 4, "no temp files left");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn mentions_are_found_anywhere() {
        let h2 = "f".repeat(64);
        let h3 = "e".repeat(64);
        let stored: HashSet<String> = [H, &h2, &h3].iter().map(|s| s.to_string()).collect();
        let mut used = HashSet::new();
        // Uppercase, without extension, inside a longer hex run, escaped or entity-encoded around it: all count.
        mentioned(&format!("x{}aa and &#48;{}", H.to_uppercase(), &h2), &stored, &mut used);
        mentioned(&format!("{} only 63", &h3[1..]), &stored, &mut used);
        assert_eq!(used, [H.to_string(), h2].into_iter().collect::<HashSet<_>>());
        mentioned("é$ no images ✓", &stored, &mut used);
        assert_eq!(used.len(), 2);
    }

    #[test]
    fn sweep_keeps_used_and_young_images() {
        let d = tmp("sweep");
        let used = save(&d, PNG).unwrap();
        let orphan = save(&d, b"GIF89a-orphan").unwrap();
        let young = save(&d, b"GIF89a-young").unwrap();
        std::fs::write(d.join("notes.txt"), "keep me").unwrap(); // not an image name: never touched
        let now = SystemTime::now();
        let old = now - ORPHAN_AGE - Duration::from_secs(60);
        for n in [&used, &orphan] {
            std::fs::File::options().write(true).open(d.join(n)).unwrap().set_modified(old).unwrap();
        }
        let scratch = format!("![]({used})");
        let gone = sweep(&d, [scratch.as_str(), "a note without images"], now);
        assert_eq!(gone, [orphan.clone()]);
        assert!(d.join(&used).exists() && d.join(&young).exists() && d.join("notes.txt").exists());
        // Re-saving an old orphan makes it young again.
        std::fs::write(d.join(&orphan), b"GIF89a-orphan").unwrap();
        std::fs::File::options().write(true).open(d.join(&orphan)).unwrap().set_modified(old).unwrap();
        save(&d, b"GIF89a-orphan").unwrap();
        assert!(sweep(&d, [scratch.as_str()], now).is_empty());
        assert!(d.join(&orphan).exists());
        assert!(sweep(&tmp("missing"), [], now).is_empty(), "no folder yet");
        // A mention in any case or form keeps it: the hash alone counts.
        std::fs::File::options().write(true).open(d.join(&used)).unwrap().set_modified(old).unwrap();
        let loose = format!("<{}> in prose", used[..64].to_uppercase());
        assert!(sweep(&d, [loose.as_str()], now).is_empty());
        assert_eq!(sweep(&d, [], now), [used.clone()]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn markdown_export_links() {
        let t = format!("# T\n![shot|300]({H}.png) ![x]({H}.png \"title\") [link](https://e.com/{H}.png) ![]({H}.svg)\n");
        let mut calls = vec![];
        let out = rewrite_md(&t, "My notes_files", |n| {
            calls.push(n.to_string());
            Ok(format!("{}-1.png", &n[..64]))
        })
        .unwrap();
        assert_eq!(
            out,
            format!("# T\n![shot|300](My%20notes_files/{H}-1.png) ![x](My%20notes_files/{H}-1.png \"title\") [link](https://e.com/{H}.png) ![]({H}.svg)\n")
        );
        assert_eq!(calls, [format!("{H}.png")], "once per image");
        assert_eq!(rewrite_md("no links ](", "f", |_| unreachable!()).unwrap(), "no links ](");
        assert!(rewrite_md(&t, "f", |_| Err("missing".into())).is_err());
        assert_eq!(rewrite_md(&format!("![]({H}.png)"), "../images", |n| Ok(n.into())).unwrap(), format!("![](../images/{H}.png)"), "data export");
        assert_eq!(pct("Notes é#1", b""), "Notes%20%C3%A9%231");
    }

    #[test]
    fn export_copies_never_overwrite() {
        let (src, dest) = (tmp("copy-src"), tmp("copy-dest"));
        let a = save(&src, PNG).unwrap();
        assert_eq!(copy_into(&src, &a, &dest).unwrap(), a);
        assert_eq!(copy_into(&src, &a, &dest).unwrap(), a, "identical file reused");
        // A different file under that name stays as it is; the copy gets another name.
        std::fs::write(dest.join(&a), b"someone else's file").unwrap();
        let b = copy_into(&src, &a, &dest).unwrap();
        assert_eq!(b, format!("{}-1.png", &a[..64]));
        assert_eq!(std::fs::read(dest.join(&a)).unwrap(), b"someone else's file");
        assert_eq!(std::fs::read(dest.join(&b)).unwrap(), PNG);
        assert_eq!(copy_into(&src, &a, &dest).unwrap(), b, "then reused");
        assert!(copy_into(&src, &format!("{H}.gif"), &dest).is_err(), "missing image");
        for d in [src, dest] {
            std::fs::remove_dir_all(&d).unwrap();
        }
    }

    #[test]
    fn atomic_write() {
        let d = tmp("atomic");
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("doc.md");
        std::fs::write(&p, "old").unwrap();
        write_atomic(&p, b"new").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        assert!(write_atomic(&d.join("no-such-dir").join("x.md"), b"x").is_err());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "no temp file left");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn reads_are_rechecked() {
        let d = tmp("load");
        let a = save(&d, PNG).unwrap();
        assert_eq!(load(&d, &a).unwrap(), ("image/png", PNG.to_vec()));
        assert!(load(&d, &format!("{H}.png")).is_err(), "missing");
        assert!(load(&d, "../x.png").is_err(), "bad name");
        // Planted by hand: wrong magic, an extension that lies, oversized.
        std::fs::write(d.join(format!("{H}.png")), b"<svg onload=alert(1)>").unwrap();
        assert!(load(&d, &format!("{H}.png")).is_err());
        std::fs::write(d.join(format!("{H}.gif")), PNG).unwrap();
        assert!(load(&d, &format!("{H}.gif")).is_err(), "a PNG named .gif");
        let mut big = PNG.to_vec();
        big.resize(MAX_BYTES + 1, 0);
        std::fs::write(d.join(format!("{H}.png")), &big).unwrap();
        assert!(load(&d, &format!("{H}.png")).is_err(), "over 20 MB");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn html_srcs() {
        let u = |n: &str| format!("{URL_BASE}{n}");
        let h = format!(
            "<p><img src=\"{}\" alt=\"<img src={}>\" width=\"300\"><img src=\"{}\"><img alt=x src='{}'>\
             <a href=\"{}\">{}</a> <!-- <img src=\"{}\"> --><IMG SRC={}></p>",
            u(&format!("{H}.png")),
            u(&format!("{H}.png")),
            u("../secret.png"),
            u(&format!("{H}.gif")),
            u(&format!("{H}.png")),
            u(&format!("{H}.png")),
            u(&format!("{H}.png")),
            u(&format!("{H}.png")),
        );
        let out = rewrite_srcs(&h, |n| Ok(format!("data:{}", &n[65..]))).unwrap();
        assert_eq!(
            out,
            format!(
                "<p><img src=\"data:png\" alt=\"<img src={}>\" width=\"300\"><img src=\"{}\"><img alt=x src='data:gif'>\
                 <a href=\"{}\">{}</a> <!-- <img src=\"{}\"> --><IMG SRC=data:png></p>",
                u(&format!("{H}.png")),
                u("../secret.png"),
                u(&format!("{H}.png")),
                u(&format!("{H}.png")),
                u(&format!("{H}.png")),
            ),
            "only <img src> values change: not alt text, link targets, prose or comments"
        );
        assert!(rewrite_srcs(&h, |_| Err("missing".into())).is_err());
        assert_eq!(rewrite_srcs("no tags & <b>", |_| unreachable!()).unwrap(), "no tags & <b>");
    }
}
