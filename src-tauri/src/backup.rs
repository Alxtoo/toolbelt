//! BK-1: automatic database backups in `%APPDATA%\Toolbelt\backups`.
//! At startup, before any module migrates its tables: a snapshot when the app version differs from the one that last
//! opened the database, otherwise at most one a day. `VACUUM INTO` gives a consistent copy; the newest `KEEP` are kept.

use crate::logln;
use rusqlite::{Connection, OptionalExtension};
use std::path::{Path, PathBuf};

pub const KEEP: usize = 7;
const DAY: u64 = 24 * 3600;

/// What happened at startup. A failure is logged, shown in Settings → Data, and keeps the version unrecorded so the
/// next start tries again; the clipboard encryption migration waits for a good backup.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Taken(String),
    NotNeeded,
    Failed(String),
}

impl Outcome {
    pub fn ok(&self) -> bool {
        !matches!(self, Outcome::Failed(_))
    }
}

pub struct Startup(pub Outcome);

pub fn dir(data: &Path) -> PathBuf {
    data.join("backups")
}

/// The version that last opened the database (None before 0.6, which had no `meta` table).
pub fn last_version(conn: &Connection) -> rusqlite::Result<Option<String>> {
    let has: bool = conn.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'meta'", [], |r| r.get(0))?;
    if !has {
        return Ok(None);
    }
    conn.query_row("SELECT value FROM meta WHERE key = 'app_version'", [], |r| r.get(0)).optional()
}

fn record_version(conn: &Connection, version: &str) -> rusqlite::Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)")?;
    conn.execute("INSERT INTO meta(key, value) VALUES ('app_version', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [version])?;
    Ok(())
}

/// `toolbelt-<version>-<yyyymmdd-hhmmss>.db` -> (version, stamp). Anything else isn't ours and is never touched.
fn parse(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix("toolbelt-")?.strip_suffix(".db")?;
    let (version, stamp) = rest.split_at_checked(rest.len().checked_sub(16)?)?;
    let stamp = stamp.strip_prefix('-')?;
    let b = stamp.as_bytes();
    let stamp_ok = b.len() == 15 && b[8] == b'-' && b.iter().enumerate().all(|(i, c)| i == 8 || c.is_ascii_digit());
    let version_ok = !version.is_empty() && version.len() <= 40 && version.bytes().all(|c| c.is_ascii_alphanumeric() || b".+-".contains(&c));
    (stamp_ok && version_ok).then_some((version, stamp))
}

/// Our backups in `dir`, oldest first (by the time in the name).
pub fn list(dir: &Path) -> Vec<String> {
    let mut v: Vec<(String, String)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            let s = parse(&n)?.1.to_string();
            Some((s, n))
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, n)| n).collect()
}

/// Seconds since 1970 from `yyyymmdd-hhmmss` (UTC).
fn secs(stamp: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| stamp.get(r)?.parse::<u64>().ok();
    let (y, m, d) = (n(0..4)?, n(4..6)?, n(6..8)?);
    let (yy, mm) = if m <= 2 { (y.checked_sub(1)?, m + 9) } else { (y, m.checked_sub(3)?) };
    let era = yy / 400;
    let yoe = yy - era * 400;
    let doy = ((153 * mm + 2) / 5 + d).checked_sub(1)?;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = (era * 146_097 + doe).checked_sub(719_468)?;
    Some(days * 86400 + n(9..11)? * 3600 + n(11..13)? * 60 + n(13..15)?)
}

/// CB5-01: the database still has clipboard items from before 0.6 that aren't encrypted (a 0.5 `clips` table has no
/// `v` column at all). Such a backup is named `…-plaintext-…` so it's recognisable (Settings → Data says so).
fn holds_plaintext_clips(conn: &Connection) -> bool {
    let q = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, bool>(0)).unwrap_or(true); // unknown: assume it does
    if !q("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'clips')") {
        return false;
    }
    if q("SELECT EXISTS(SELECT 1 FROM pragma_table_info('clips') WHERE name = 'v')") {
        q("SELECT EXISTS(SELECT 1 FROM clips WHERE v = 0)")
    } else {
        q("SELECT EXISTS(SELECT 1 FROM clips)")
    }
}

/// A backup taken less than a day ago (one "in the future", after a clock change, doesn't count).
fn recent(dir: &Path, now: u64) -> bool {
    list(dir).last().and_then(|n| secs(parse(n)?.1)).is_some_and(|t| t <= now && now - t < DAY)
}

/// Consistent copy of the open database to `dest` (written as `<dest>.partial`, checked, then renamed).
pub fn snapshot(conn: &Connection, dest: &Path) -> Result<(), String> {
    let mut tmp = dest.as_os_str().to_owned();
    tmp.push(".partial");
    let tmp = PathBuf::from(tmp);
    let _ = std::fs::remove_file(&tmp); // a leftover of ours from a crash (VACUUM INTO refuses an existing file)
    let r = (|| {
        let s = tmp.to_str().ok_or("backup path isn't valid UTF-8")?;
        conn.execute("VACUUM INTO ?1", [s]).map_err(|e| format!("VACUUM INTO failed: {e}"))?;
        let check: String = Connection::open(&tmp)
            .and_then(|c| c.query_row("PRAGMA quick_check", [], |r| r.get(0)))
            .map_err(|e| format!("backup check failed: {e}"))?;
        if check != "ok" {
            return Err("backup check failed: the copy is damaged".to_string());
        }
        if dest.exists() {
            return Err("a backup with that name already exists".into());
        }
        std::fs::rename(&tmp, dest).map_err(|e| format!("backup rename failed: {e}"))
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Deletes our oldest backups beyond `KEEP`, and stale `.partial` files of ours. Nothing else in the folder.
fn rotate(dir: &Path) {
    let ours = list(dir);
    for n in &ours[..ours.len().saturating_sub(KEEP)] {
        if let Err(e) = std::fs::remove_file(dir.join(n)) {
            logln!("backup: couldn't delete an old backup: {e}");
        }
    }
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.strip_suffix(".partial").and_then(parse).is_some() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The startup backup (see the module doc). `now` in Unix seconds.
pub fn at_startup(conn: &Connection, dir: &Path, version: &str, now: u64) -> Outcome {
    let fresh = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).map(|n| n == 0).unwrap_or(false);
    let last = last_version(conn).unwrap_or_else(|e| {
        logln!("backup: can't read the database version: {e}");
        None
    });
    let changed = last.as_deref() != Some(version);
    let outcome = if fresh {
        Outcome::NotNeeded // nothing to protect yet
    } else if !changed && recent(dir, now) {
        return Outcome::NotNeeded;
    } else {
        // Named after the version whose data it holds ("old": from before 0.6, which didn't record it).
        let label = last.clone().filter(|v| parse(&format!("toolbelt-{v}-00000000-000000.db")).is_some()).unwrap_or_else(|| "old".into());
        let label = if holds_plaintext_clips(conn) { format!("{label}-plaintext") } else { label };
        let name = format!("toolbelt-{label}-{}.db", crate::log::stamp(now));
        let r = std::fs::create_dir_all(dir).map_err(|e| format!("can't create the backups folder: {e}")).and_then(|_| snapshot(conn, &dir.join(&name)));
        match r {
            Ok(()) => {
                rotate(dir);
                logln!("backup: {name} ({})", if changed { "version change" } else { "daily" });
                Outcome::Taken(name)
            }
            Err(e) => {
                // R2-07: the category only: SQLite's VACUUM INTO error quotes the destination path (Settings shows it all).
                logln!("backup FAILED ({}): {}", if changed { "before migrating" } else { "daily" }, crate::log::category(&e));
                return Outcome::Failed(e);
            }
        }
    };
    if changed {
        if let Err(e) = record_version(conn, version) {
            logln!("backup: couldn't record the app version: {e}");
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::test_dir;

    const T0: u64 = 1_796_657_445; // 2026-12-07 15:30:45 UTC

    fn db(path: &Path) -> Connection {
        let c = Connection::open(path).unwrap();
        c.execute_batch("CREATE TABLE IF NOT EXISTS t(x TEXT); INSERT INTO t VALUES ('row');").unwrap();
        c
    }

    #[test]
    fn names() {
        assert_eq!(parse("toolbelt-0.6.0-20261207-153045.db"), Some(("0.6.0", "20261207-153045")));
        assert_eq!(parse("toolbelt-old-20261207-153045.db"), Some(("old", "20261207-153045")));
        assert_eq!(parse("toolbelt-0.6.0-beta.1-20261207-153045.db"), Some(("0.6.0-beta.1", "20261207-153045")));
        for bad in ["toolbelt.db", "toolbelt-0.6.0-2026127-153045.db", "toolbelt--20261207-153045.db", "toolbelt-0.6.0-20261207-153045.db.partial", "my-20261207-153045.db", "toolbelt-a b-20261207-153045.db", "toolbelt-0.6.0-20261207x153045.db"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(secs("20261207-153045"), Some(T0));
        assert_eq!(secs("19700101-000000"), Some(0));
    }

    #[test]
    fn version_change_then_daily() {
        let d = test_dir("bk-trigger");
        let bk = dir(&d);
        let c = db(&d.join("toolbelt.db"));
        // A 0.5 database (no meta table): backed up as "old" before anything migrates, then the version is recorded.
        assert_eq!(at_startup(&c, &bk, "0.6.0", T0), Outcome::Taken("toolbelt-old-20261207-153045.db".into()));
        assert_eq!(last_version(&c).unwrap().as_deref(), Some("0.6.0"));
        let copy = Connection::open(bk.join("toolbelt-old-20261207-153045.db")).unwrap();
        assert_eq!(copy.query_row("SELECT x FROM t", [], |r| r.get::<_, String>(0)).unwrap(), "row");
        assert_eq!(last_version(&copy).unwrap(), None, "the backup is the database as it was");
        // Same version within a day: nothing; a day later: a daily one.
        assert_eq!(at_startup(&c, &bk, "0.6.0", T0 + 3600), Outcome::NotNeeded);
        assert_eq!(at_startup(&c, &bk, "0.6.0", T0 + DAY), Outcome::Taken("toolbelt-0.6.0-20261208-153045.db".into()));
        // A new version an hour later still gets its pre-migration backup, named after the data's version.
        assert_eq!(at_startup(&c, &bk, "0.7.0", T0 + DAY + 3600), Outcome::Taken("toolbelt-0.6.0-20261208-163045.db".into()));
        assert_eq!(last_version(&c).unwrap().as_deref(), Some("0.7.0"));
        // A clock set back: the newest backup is "in the future", so it doesn't count as recent.
        assert!(matches!(at_startup(&c, &bk, "0.7.0", T0 - DAY), Outcome::Taken(_)));
        // A fresh database: nothing to back up, version recorded.
        let f = Connection::open(d.join("fresh.db")).unwrap();
        assert_eq!(at_startup(&f, &d.join("bk2"), "0.6.0", T0), Outcome::NotNeeded);
        assert_eq!(last_version(&f).unwrap().as_deref(), Some("0.6.0"));
        assert!(!d.join("bk2").exists());
        drop((c, copy, f));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// CB5-01: a backup holding unencrypted clipboard items from before 0.6 says so in its name.
    #[test]
    fn plaintext_backups_are_labelled() {
        let d = test_dir("bk-plain");
        let bk = dir(&d);
        let c = db(&d.join("toolbelt.db"));
        c.execute_batch("CREATE TABLE clips(id INTEGER PRIMARY KEY, text TEXT); INSERT INTO clips(text) VALUES ('old');").unwrap();
        assert_eq!(at_startup(&c, &bk, "0.6.0", T0), Outcome::Taken("toolbelt-old-plaintext-20261207-153045.db".into()));
        assert_eq!(list(&bk).len(), 1, "still one of ours (rotated like the others)");
        // Migrated (v column) but one row still plaintext: still labelled; once sealed, not.
        c.execute_batch("ALTER TABLE clips ADD COLUMN v INTEGER NOT NULL DEFAULT 0").unwrap();
        assert_eq!(at_startup(&c, &bk, "0.6.0", T0 + DAY), Outcome::Taken("toolbelt-0.6.0-plaintext-20261208-153045.db".into()));
        c.execute_batch("UPDATE clips SET v = 1").unwrap();
        assert_eq!(at_startup(&c, &bk, "0.6.0", T0 + 2 * DAY), Outcome::Taken("toolbelt-0.6.0-20261209-153045.db".into()));
        drop(c);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn failure_is_not_success() {
        let d = test_dir("bk-fail");
        let c = db(&d.join("toolbelt.db"));
        let blocker = d.join("backups");
        std::fs::write(&blocker, "a file where the folder should be").unwrap();
        let r = at_startup(&c, &blocker, "0.6.0", T0);
        assert!(matches!(r, Outcome::Failed(_)), "{r:?}");
        assert!(!r.ok());
        assert_eq!(last_version(&c).unwrap(), None, "version not recorded: the next start tries again");
        drop(c);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn rotation_keeps_seven_and_only_touches_ours() {
        let d = test_dir("bk-rot");
        let bk = dir(&d);
        std::fs::create_dir_all(&bk).unwrap();
        let foreign = ["toolbelt.db", "notes.txt", "toolbelt-0.5.0-20200101-000000.db.bak", "toolbelt-x-1.db", "my-backup.db"];
        for f in foreign {
            std::fs::write(bk.join(f), "user file").unwrap();
        }
        std::fs::create_dir(bk.join("toolbelt-0.1.0-20000101-000000.db")).unwrap(); // a folder with our name pattern
        std::fs::write(bk.join("toolbelt-0.6.0-20261201-000000.db.partial"), "crash leftover").unwrap();
        let c = db(&d.join("toolbelt.db"));
        for day in 0..10 {
            let r = at_startup(&c, &bk, &format!("0.6.{day}"), T0 + day * DAY);
            assert!(matches!(r, Outcome::Taken(_)), "{r:?}");
        }
        let ours = list(&bk);
        assert_eq!(ours.len(), KEEP);
        assert_eq!(ours.last().unwrap(), "toolbelt-0.6.8-20261216-153045.db", "newest kept");
        assert_eq!(ours[0], "toolbelt-0.6.2-20261210-153045.db", "oldest three deleted");
        for f in foreign {
            assert!(bk.join(f).exists(), "{f} must survive");
        }
        assert!(bk.join("toolbelt-0.1.0-20000101-000000.db").is_dir(), "a folder is never deleted");
        assert!(!bk.join("toolbelt-0.6.0-20261201-000000.db.partial").exists(), "our crash leftover is cleaned");
        drop(c);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
