//! Scratchpad images (SP-3): content-addressed files in `data_dir()/images/<sha256>.<ext>`, served to the
//! webview by the `tbimg` URI scheme. Markdown references them by bare name, Obsidian style: `![alt|300](<name>)`.

use sha2::{Digest, Sha256};
use std::collections::HashSet;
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

/// `^[0-9a-f]{64}\.(png|jpe?g|gif|webp)$`, the only names ever served or deleted. Returns the content type.
pub fn content_type(name: &str) -> Option<&'static str> {
    let (hash, ext) = name.split_once('.')?;
    if hash.len() != 64 || !hash.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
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
        let tmp = dir.join(format!("{name}.tmp"));
        std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| e.to_string())?;
    }
    Ok(name)
}

/// Every image name a text mentions. Deliberately loose (any 64-hex run before an image extension,
/// wherever it sits): a false hit only keeps a file, a miss would delete one still in use.
pub fn refs(text: &str) -> HashSet<String> {
    let b = text.as_bytes();
    let mut out = HashSet::new();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_hexdigit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_hexdigit() {
            i += 1;
        }
        if i - start < 64 {
            continue;
        }
        let hash = text[i - 64..i].to_ascii_lowercase();
        let rest = b[i..(i + 5).min(b.len())].to_ascii_lowercase();
        for ext in ["png", "jpg", "jpeg", "gif", "webp"] {
            if rest.strip_prefix(b".").is_some_and(|r| r.starts_with(ext.as_bytes())) {
                out.insert(format!("{hash}.{ext}"));
            }
        }
    }
    out
}

/// Deletes stored images that no text references and that are older than `ORPHAN_AGE`. Returns their names.
pub fn sweep<'a>(dir: &Path, texts: impl IntoIterator<Item = &'a str>, now: SystemTime) -> Vec<String> {
    let used: HashSet<String> = texts.into_iter().flat_map(refs).collect();
    let _g = LOCK.lock().unwrap();
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut gone = vec![];
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if content_type(&name).is_none() || used.contains(&name) {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age >= ORPHAN_AGE));
        if old && e.file_type().is_ok_and(|t| t.is_file()) && std::fs::remove_file(e.path()).is_ok() {
            gone.push(name);
        }
    }
    gone
}

/// The `tbimg` scheme: serves only valid names from the image folder, with their real content type.
pub fn serve(path: &str) -> tauri::http::Response<Vec<u8>> {
    let name = path.strip_prefix('/').unwrap_or(path);
    let found = content_type(name).and_then(|ct| std::fs::read(dir().join(name)).ok().map(|b| (ct, b)));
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

/// Markdown export: points bare image links `](<name>` at `<folder>/<name>`. Returns the text and the names used.
pub fn rewrite_md(text: &str, folder: &str) -> (String, Vec<String>) {
    let folder = pct(folder, b"");
    let mut out = String::with_capacity(text.len());
    let mut names = vec![];
    let mut rest = text;
    while let Some(i) = rest.find("](") {
        let (head, tail) = rest.split_at(i + 2);
        out.push_str(head);
        let end = tail.find(|c: char| c == ')' || c.is_whitespace()).unwrap_or(tail.len());
        let name = &tail[..end];
        if content_type(name).is_some() {
            out.push_str(&format!("{folder}/{name}"));
            if !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
            rest = &tail[end..];
        } else {
            rest = tail;
        }
    }
    out.push_str(rest);
    (out, names)
}

/// Replaces every `http://tbimg.localhost/<name>` in rendered HTML with `f(name)` (data URI, file URL…).
/// Invalid names, or names `f` can't resolve, stay as they are.
pub fn rewrite_srcs(html: &str, f: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find(URL_BASE) {
        out.push_str(&rest[..i]);
        let tail = &rest[i + URL_BASE.len()..];
        let end = tail.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.')).unwrap_or(tail.len());
        match content_type(&tail[..end]).and_then(|_| f(&tail[..end])) {
            Some(s) => out.push_str(&s),
            None => out.push_str(&rest[i..i + URL_BASE.len() + end]),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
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
    fn refs_are_found_anywhere() {
        let t = format!("![a|300]({H}.png) and <img src=\"x/{}.JPG\"> {H}.webp. not {}.png", H.to_uppercase(), &H[1..]);
        let r = refs(&t);
        assert!(r.contains(&format!("{H}.png")));
        assert!(r.contains(&format!("{H}.jpg")), "case-insensitive, in any context");
        assert!(r.contains(&format!("{H}.webp")));
        assert_eq!(r.len(), 3, "63 hex chars is no name");
        assert!(refs(&format!("x{H}ff.gif")).contains(&format!("{}ff.gif", &H[2..])), "longer hex runs keep the last 64");
        assert!(refs("é$ no images ✓").is_empty());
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
        assert!(!sweep(&d, [], now).contains(&orphan));
        assert!(d.join(&orphan).exists());
        assert!(sweep(&tmp("missing"), [], now).is_empty(), "no folder yet");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn markdown_export_links() {
        let t = format!("# T\n![shot|300]({H}.png) ![x]({H}.png \"title\") [link](https://e.com/{H}.png) ![]({H}.svg)\n");
        let (out, names) = rewrite_md(&t, "My notes_files");
        assert_eq!(
            out,
            format!("# T\n![shot|300](My%20notes_files/{H}.png) ![x](My%20notes_files/{H}.png \"title\") [link](https://e.com/{H}.png) ![]({H}.svg)\n")
        );
        assert_eq!(names, [format!("{H}.png")]);
        assert_eq!(rewrite_md("no links ](", "f"), ("no links ](".into(), vec![]));
        assert_eq!(pct("Notes é#1", b""), "Notes%20%C3%A9%231");
    }

    #[test]
    fn html_srcs() {
        let h = format!("<img src=\"{URL_BASE}{H}.png\"><img src=\"{URL_BASE}../secret.png\"><img src=\"{URL_BASE}{H}.gif\">");
        let out = rewrite_srcs(&h, |n| n.ends_with(".png").then(|| "data:X".to_string()));
        assert_eq!(out, format!("<img src=\"data:X\"><img src=\"{URL_BASE}../secret.png\"><img src=\"{URL_BASE}{H}.gif\">"));
    }
}
