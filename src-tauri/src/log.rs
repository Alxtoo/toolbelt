//! LG-1: a small rotating log in `%APPDATA%\Toolbelt\logs` (the installed app has no console).
//! `toolbelt.log` plus up to `KEEP` older files of at most `MAX_FILE` bytes each (~5 MB in all).
//! Entries name error kinds and context only, never user content or secrets; `scrub` is the last line of defence.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
#[cfg(test)]
use std::path::Path;
use std::sync::{Mutex, OnceLock};

const MAX_FILE: u64 = 1024 * 1024;
const KEEP: usize = 4;
const MAX_LINE: usize = 500;

/// Logs one line (like `eprintln!`), scrubbed. Use for error kinds and context only, never for user content.
#[macro_export]
macro_rules! logln {
    ($($t:tt)*) => { $crate::log::write(&format!($($t)*)) };
}

pub struct Log {
    dir: PathBuf,
    file: Option<File>,
    size: u64,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// Starts logging to `dir` (created if needed) and logs panics (location only, see `panic_line`).
pub fn init(dir: PathBuf) {
    *LOG.lock().unwrap_or_else(|p| p.into_inner()) = Some(Log::open(dir));
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write(&panic_line(info));
        default(info);
    }));
}

pub fn dir() -> Option<PathBuf> {
    LOG.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|l| l.dir.clone())
}

/// A panic's location; its message only when it's a literal (`panic!("…")`): a formatted message or an unwrapped
/// error can carry anything.
fn panic_line(info: &std::panic::PanicHookInfo) -> String {
    let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_else(|| "?".into());
    let msg = info.payload().downcast_ref::<&'static str>().copied().unwrap_or("(message not logged)");
    format!("panic at {at}: {msg}")
}

/// Writes a line to the log (and stderr in debug builds). Never fails: a log that can't be written is dropped.
pub fn write(msg: &str) {
    let line = scrub(msg);
    #[cfg(debug_assertions)]
    eprintln!("{line}");
    // A poisoned lock (a panic while logging) must not silence the panic hook.
    if let Some(l) = LOG.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        l.append(&line, now_secs());
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// UTC civil time `[year, month, day, hour, minute, second]` from Unix seconds (Howard Hinnant's days_from_civil inverse).
pub fn civil(secs: u64) -> [u64; 6] {
    let (days, rem) = ((secs / 86400) as i64, secs % 86400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    [y as u64, m as u64, d as u64, rem / 3600, rem / 60 % 60, rem % 60]
}

/// `yyyymmdd-hhmmss` (UTC), for file names.
pub fn stamp(secs: u64) -> String {
    let [y, mo, d, h, mi, s] = civil(secs);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

impl Log {
    pub fn open(dir: PathBuf) -> Log {
        let _ = std::fs::create_dir_all(&dir);
        let mut l = Log { dir, file: None, size: 0 };
        l.reopen();
        l
    }

    fn path(&self, n: usize) -> PathBuf {
        self.dir.join(if n == 0 { "toolbelt.log".to_string() } else { format!("toolbelt.{n}.log") })
    }

    fn reopen(&mut self) {
        self.file = OpenOptions::new().create(true).append(true).open(self.path(0)).ok();
        self.size = self.file.as_ref().and_then(|f| f.metadata().ok()).map(|m| m.len()).unwrap_or(0);
    }

    /// toolbelt.log -> .1 -> .2 … -> .KEEP (the oldest is dropped). Only these fixed names are touched.
    fn rotate(&mut self) {
        self.file = None;
        let _ = std::fs::remove_file(self.path(KEEP));
        for n in (0..KEEP).rev() {
            let _ = std::fs::rename(self.path(n), self.path(n + 1));
        }
        self.reopen();
    }

    pub fn append(&mut self, line: &str, now: u64) {
        let [y, mo, d, h, mi, s] = civil(now);
        let entry = format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z {line}\n");
        if self.size > 0 && self.size + entry.len() as u64 > MAX_FILE {
            self.rotate();
        }
        if let Some(f) = self.file.as_mut() {
            if f.write_all(entry.as_bytes()).is_ok() {
                self.size += entry.len() as u64;
            }
        }
    }
}

/// Defence in depth for messages that wrap other errors: one line, at most `MAX_LINE` chars, with quoted strings
/// (serde/toml errors quote the offending value), e-mail addresses, URLs and the Windows user name replaced.
pub fn scrub(msg: &str) -> String {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let profile = std::env::var_os("USERPROFILE").and_then(|p| PathBuf::from(p).file_name().map(|n| n.to_string_lossy().into_owned()));
        let user = std::env::var("USERNAME").ok();
        profile.into_iter().chain(user).filter(|n| !n.is_empty()).collect()
    });
    scrub_with(msg, names)
}

/// `scrub`, with `names` the account's user / profile folder names (they may contain spaces).
fn scrub_with(msg: &str, names: &[String]) -> String {
    let msg = names.iter().fold(msg.to_string(), |m, n| replace_user(&m, n));
    let mut out = String::with_capacity(msg.len().min(MAX_LINE));
    let mut quoted = false;
    for c in msg.chars() {
        if c == '"' {
            if !quoted {
                out.push_str("\"…");
            }
            quoted = !quoted;
            if !quoted {
                out.push('"');
            }
        } else if !quoted {
            out.push(if c.is_control() { ' ' } else { c });
        }
    }
    let words: Vec<String> = out
        .split(' ')
        .map(|w| {
            let lw = w.to_ascii_lowercase();
            if lw.contains("://") || lw.starts_with("www.") || lw.starts_with("mailto:") {
                "<url>".into()
            } else if w.contains('@') {
                "<redacted>".into()
            } else {
                user_dir(w)
            }
        })
        .collect();
    words.join(" ").chars().take(MAX_LINE).collect()
}

/// An error message reduced to its kind for the log (R2-07): the text before the first `:` or path separator, so a
/// quoted path (SQLite's `VACUUM INTO` error names the destination) never follows.
pub fn category(e: &str) -> &str {
    e.split([':', '\\', '/']).next().unwrap_or("").trim()
}

/// Every `\Users\<name>` (either slash, any case) -> `\Users\<user>`, for a known name that may contain spaces (the
/// per-word `user_dir` below would only catch its first word). Compared char by char in the message itself (R2-07): no
/// byte offsets of a lowercased copy, whose length can differ.
fn replace_user(msg: &str, name: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(msg.len()), msg);
    while let Some(c) = rest.chars().next() {
        let hit = ['\\', '/'].into_iter().find_map(|sep| {
            let n = prefix_ci(rest, &format!("{sep}users{sep}{name}"))?;
            rest[n..].chars().next().is_none_or(|c| matches!(c, '\\' | '/' | '"' | '\'') || c.is_whitespace()).then_some((sep, n))
        });
        let n = match hit {
            Some((sep, n)) => {
                out.push_str(&format!("{sep}Users{sep}<user>"));
                n
            }
            None => {
                out.push(c);
                c.len_utf8()
            }
        };
        rest = &rest[n..];
    }
    out
}

/// Byte length of the start of `s` that equals `key` case-insensitively (char by char), if it does.
fn prefix_ci(s: &str, key: &str) -> Option<usize> {
    let mut it = s.char_indices();
    for k in key.chars() {
        let (_, c) = it.next()?;
        if !c.to_lowercase().eq(k.to_lowercase()) {
            return None;
        }
    }
    Some(it.next().map_or(s.len(), |(i, _)| i))
}

/// `C:\Users\<name>\…` -> `C:\Users\<user>\…` (a path in an OS error names the account).
fn user_dir(w: &str) -> String {
    let lw = w.to_ascii_lowercase();
    for sep in ['\\', '/'] {
        let key = format!("{sep}users{sep}");
        if let Some(i) = lw.find(&key) {
            let start = i + key.len();
            let end = w[start..].find(['\\', '/']).map(|e| start + e).unwrap_or(w.len());
            return format!("{}<user>{}", &w[..start], &w[end..]);
        }
    }
    w.to_string()
}

/// For a log read back in tests.
#[cfg(test)]
pub fn read_all(dir: &Path) -> String {
    let mut s = String::new();
    for n in (0..=KEEP).rev() {
        let p = if n == 0 { dir.join("toolbelt.log") } else { dir.join(format!("toolbelt.{n}.log")) };
        s.push_str(&std::fs::read_to_string(p).unwrap_or_default());
    }
    s
}

#[cfg(test)]
pub(crate) fn test_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tb-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Points the global log at `dir` for a test (tests that check the global log run serially through this lock).
#[cfg(test)]
pub(crate) fn capture(dir: &Path) -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    let g = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    *LOG.lock().unwrap() = Some(Log::open(dir.to_path_buf()));
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), [1970, 1, 1, 0, 0, 0]);
        assert_eq!(civil(951_782_400), [2000, 2, 29, 0, 0, 0], "leap day");
        assert_eq!(civil(1_796_657_445), [2026, 12, 7, 15, 30, 45]);
        assert_eq!(stamp(1_796_657_445), "20261207-153045");
    }

    #[test]
    fn rotation_caps_size_and_files() {
        let d = test_dir("logrot");
        std::fs::write(d.join("other.txt"), "keep").unwrap();
        let mut l = Log::open(d.clone());
        let line = "x".repeat(400);
        for _ in 0..20_000 {
            l.append(&line, 0);
        }
        let mut names: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["other.txt", "toolbelt.1.log", "toolbelt.2.log", "toolbelt.3.log", "toolbelt.4.log", "toolbelt.log"]);
        let total: u64 = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).sum();
        assert!(total <= (KEEP as u64 + 1) * MAX_FILE + 4, "{total}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn scrub_redacts() {
        let s = scrub("invalid type: string \"hunter2\", expected u32\nnext line");
        assert_eq!(s, "invalid type: string \"…\", expected u32 next line");
        assert_eq!(scrub("login for me@gmail.com failed"), "login for <redacted> failed");
        assert_eq!(scrub("GET https://x.test/?q=secret failed"), "GET <url> failed");
        assert_eq!(scrub(r"can't open C:\Users\Alice\AppData\x"), r"can't open C:\Users\<user>\AppData\x");
        assert_eq!(scrub(&"y".repeat(2000)).chars().count(), MAX_LINE);
        assert_eq!(scrub("unterminated \"secret"), "unterminated \"…");
        // LG1-01: a user name with spaces is replaced whole.
        let names = ["John Q Smith".to_string()];
        assert_eq!(scrub_with(r"can't open C:\Users\John Q Smith\AppData\x", &names), r"can't open C:\Users\<user>\AppData\x");
        assert_eq!(scrub_with("at c:/users/john q smith/x and C:\\Users\\John Q Smith", &names), r"at c:/Users/<user>/x and C:\Users\<user>");
        assert_eq!(scrub_with(r"C:\Users\John Q Smithers\x", &names), r"C:\Users\<user> Q Smithers\x", "another account: first word only");
        // R2-07: text whose lowercase has another byte length (İ, ẞ) no longer disables the whole-name match.
        assert_eq!(scrub_with(r"İ ẞ C:\Users\John Q Smith\x", &names), r"İ ẞ C:\Users\<user>\x");
        let names = ["Ångström Öz".to_string()];
        assert_eq!(scrub_with(r"İ at c:\users\ÅNGSTRÖM ÖZ\x", &names), r"İ at c:\Users\<user>\x", "non-ASCII name, any case");
        assert_eq!(category(r"VACUUM INTO failed: unable to open database: C:\Users\x\out.db"), "VACUUM INTO failed");
        assert_eq!(category(r"can't create the export folder: Access is denied. (os error 5)"), "can't create the export folder");
        assert_eq!(category(r"\\server\share\Hunter2 secret"), "");
    }

    /// A known secret pushed through the real error paths (config parse, logln with wrapped errors, frontend
    /// errors, a formatted panic) never reaches the log file; the context around it does.
    #[test]
    fn secrets_never_reach_the_log() {
        const S: &str = "Hunter2Secret";
        let d = test_dir("logsecret");
        let g = capture(&d);
        init(d.clone());
        let _ = crate::config::parse(&format!("history_limit = \"{S}\"\n"));
        let _ = crate::config::parse(&format!("history_limit = 1\n{S} = = 3\n"));
        crate::logln!("mail: login failed: server said \"{S}\" for {S}@gmail.com via https://x.test/{S}");
        crate::data::log_frontend("main", &format!("Error {S}"), &format!("note text {S}"), None);
        crate::data::log_frontend("main", S, &format!("assets/{S}-B1xabcde.js:1:2"), None);
        crate::data::log_frontend("main", "TypeError", "assets/index-B1xabcde.js:12:345", None);
        crate::data::log_frontend("quick", S, S, Some(S));
        crate::data::log_frontend("flyout", "acl", "", Some("media_state"));
        // R2-07: export and backup failures whose error quotes the destination (SQLite's VACUUM INTO does).
        let dest = std::env::temp_dir().join(format!("{S} dir")).join("toolbelt.db");
        let c = rusqlite::Connection::open_in_memory().unwrap();
        let err = crate::backup::snapshot(&c, &dest).unwrap_err();
        assert!(err.contains(S), "the error itself names the path: {err}");
        crate::logln!("export failed: {}", category(&err));
        let blocker = std::env::temp_dir().join(format!("tb-{S}-{}", std::process::id()));
        std::fs::write(&blocker, "a file where the backups folder should be").unwrap();
        c.execute_batch("CREATE TABLE t(x)").unwrap();
        assert!(!crate::backup::at_startup(&c, &blocker.join("backups"), "0.6.0", 0).ok());
        std::fs::remove_file(&blocker).unwrap();
        crate::log_hotkey_errors(&[("ocr_hotkey".to_string(), format!("Ctrl+{S} (copy text from screen) is not a valid hotkey"))].into());
        let profile = std::env::var("USERPROFILE").unwrap_or_default();
        crate::logln!("backup: can't open {profile}\\AppData\\Roaming\\Toolbelt\\x.db");
        crate::logln!("İ backup: can't open {profile}\\AppData\\x.db");
        let _ = std::panic::catch_unwind(|| panic!("clipboard text: {}", S));
        let _ = std::panic::catch_unwind(|| panic!("literal panic"));
        *LOG.lock().unwrap() = None; // closes the file before reading/removing it
        let _ = std::panic::take_hook();
        drop(g);
        let log = read_all(&d);
        assert!(!log.contains(S), "{log}");
        for ctx in ["config.toml invalid at line 1", "config.toml invalid at line 2", "mail: login failed", "frontend[main]: Error at unknown",
                    "frontend[main]: TypeError at index.js:12:345", "frontend[quick]: command unknown refused (error)",
                    "frontend[flyout]: command media_state refused (acl)", "hotkeys: ocr_hotkey not registered", r"\Users\<user>\AppData",
                    "(message not logged)", "literal panic", "export failed: VACUUM INTO failed", "backup FAILED (before migrating): can't create the backups folder"] {
            assert!(log.contains(ctx), "missing {ctx:?} in {log}");
        }
        assert_eq!(log.matches("frontend[main]: Error at unknown").count(), 2);
        let user = std::path::Path::new(&profile).file_name().unwrap().to_string_lossy().into_owned();
        assert!(!log.contains(&format!(r"\{user}\")), "the profile folder name is replaced");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
