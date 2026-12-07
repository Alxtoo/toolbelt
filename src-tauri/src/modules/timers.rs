//! Timers & alarms (M2): quick-add parser, SQLite persistence, one sleeping scheduler task, toasts.

use crate::{AppState, Db};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Notify;

const DAY_MS: i64 = 86_400_000;

/// Wakes the scheduler when the set of active timers changes.
pub struct Wake(Notify);

#[derive(Serialize, Debug)]
pub struct Timer {
    id: i64,
    label: String,
    due_at: i64,
    kind: String, // timer | alarm
    created_at: i64,
    state: String, // active | paused | fired | dismissed
    /// Paused timers: ms left when paused (due_at is stale until resumed).
    left_ms: Option<i64>,
}

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS timers(
            id INTEGER PRIMARY KEY,
            label TEXT NOT NULL,
            due_at INTEGER NOT NULL,     -- unix ms
            kind TEXT NOT NULL,          -- timer | alarm
            created_at INTEGER NOT NULL, -- unix ms
            state TEXT NOT NULL DEFAULT 'active' -- active | fired | dismissed
         );
         CREATE INDEX IF NOT EXISTS timers_state_due ON timers(state, due_at);",
    )?;
    // v0.3: pause/resume keeps the remaining time here.
    let has_left: bool = conn.query_row("SELECT count(*) FROM pragma_table_info('timers') WHERE name = 'left_ms'", [], |r| r.get(0))?;
    if !has_left {
        conn.execute_batch("ALTER TABLE timers ADD COLUMN left_ms INTEGER;")?;
    }
    Ok(())
}

// ---------- AL-1 parser ----------

#[derive(Debug, PartialEq)]
pub enum When {
    In(i64),       // duration, ms
    At(u32, u32),  // local clock time h, m
}

/// `14:30`, `9:05`, `14h30` (two-digit hour; `1h30` is a duration).
fn parse_clock(t: &str) -> Option<Result<(u32, u32), String>> {
    let (h, m) = t.split_once(':').or_else(|| t.split_once(['h', 'H']).filter(|(h, _)| h.len() == 2))?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !(digits(h) && h.len() <= 2 && digits(m) && m.len() == 2) {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    Some(if h < 24 && m < 60 { Ok((h, m)) } else { Err(format!("\"{t}\" is not a valid time of day")) })
}

/// One duration token: `25m`, `90s`, `1h`, `1h30`, `1h30m`. None if it isn't one.
fn parse_dur_token(t: &str) -> Option<i64> {
    let (mut total, mut num, mut last) = (0i64, None::<i64>, ' ');
    for c in t.chars() {
        if let Some(d) = c.to_digit(10) {
            num = Some(num.unwrap_or(0).checked_mul(10)?.checked_add(d as i64)?);
            continue;
        }
        let unit = match c.to_ascii_lowercase() {
            'h' => 3_600_000,
            'm' => 60_000,
            's' => 1_000,
            _ => return None,
        };
        total = total.checked_add(num.take()?.checked_mul(unit)?)?;
        last = c.to_ascii_lowercase();
    }
    match num {
        None if last != ' ' => Some(total),
        Some(n) if last == 'h' => total.checked_add(n.checked_mul(60_000)?), // "1h30"
        _ => None, // empty or a bare number
    }
}

pub fn parse(input: &str) -> Result<(When, String), String> {
    let mut words = input.split_whitespace().peekable();
    let first = *words.peek().ok_or("Type a duration or a time, e.g. 25m tea or 14:30 meeting")?;
    if let Some(r) = parse_clock(first) {
        let (h, m) = r?;
        words.next();
        return Ok((When::At(h, m), words.collect::<Vec<_>>().join(" ")));
    }
    let mut ms = 0i64;
    while let Some(d) = words.peek().and_then(|w| parse_dur_token(w)) {
        ms = ms.saturating_add(d);
        words.next();
    }
    if ms == 0 {
        return Err(format!("Can't read \"{first}\". Try 25m, 1h30, 2h 15m, 90s or 14:30"));
    }
    if ms > 7 * DAY_MS {
        return Err("Timers are limited to 7 days".into());
    }
    Ok((When::In(ms), words.collect::<Vec<_>>().join(" ")))
}

/// ms from local time-of-day `now_of_day` (ms since local midnight) until the next h:m.
pub fn next_occurrence(now_of_day: i64, h: u32, m: u32) -> i64 {
    let delta = (h as i64 * 60 + m as i64) * 60_000 - now_of_day;
    if delta > 0 { delta } else { delta + DAY_MS }
}

// ---------- Windows helpers ----------

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Local (h, m, s, ms) of a unix ms timestamp, using the current Windows time zone rules.
fn local_time(unix_ms: i64) -> (i64, i64, i64, i64) {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let ft100 = (unix_ms as u64 + 11_644_473_600_000) * 10_000;
    let ft = FILETIME { dwLowDateTime: ft100 as u32, dwHighDateTime: (ft100 >> 32) as u32 };
    let (mut utc, mut loc) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut loc).is_err() {
            loc = utc;
        }
    }
    (loc.wHour as i64, loc.wMinute as i64, loc.wSecond as i64, loc.wMilliseconds as i64)
}

fn fmt_dur(ms: i64) -> String {
    let s = (ms + 500) / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    let parts = [(h, "h"), (m, "min"), (s, "s")];
    let v: Vec<String> = parts.iter().filter(|p| p.0 > 0).map(|(n, u)| format!("{n} {u}")).collect();
    if v.is_empty() { "0 s".into() } else { v.join(" ") }
}

pub(crate) fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn toast(app: &AppHandle, t: &Timer) -> windows::core::Result<()> {
    let alarm = t.kind == "alarm";
    let title = if !t.label.is_empty() { t.label.as_str() } else if alarm { "Alarm" } else { "Timer" };
    let body = if alarm {
        let (h, m, ..) = local_time(t.due_at);
        format!("Alarm · {h:02}:{m:02}")
    } else {
        format!("Timer · {}", fmt_dur(t.due_at - t.created_at))
    };
    let (scenario, audio, actions) = if alarm {
        (
            r#" scenario="alarm""#,
            r#"<audio src="ms-winsoundevent:Notification.Looping.Alarm" loop="true"/>"#,
            r#"<actions><action activationType="system" arguments="dismiss" content=""/></actions>"#,
        )
    } else {
        ("", r#"<audio src="ms-winsoundevent:Notification.Default"/>"#, "")
    };
    let xml = format!(
        r#"<toast{scenario}><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual>{audio}{actions}</toast>"#,
        xml_escape(title),
        xml_escape(&body)
    );
    show_toast(app, &xml, None)
}

/// Shows a toast. `expires_ms` (unix ms) removes it from the Action Center at that time.
pub(crate) fn show_toast(app: &AppHandle, xml: &str, expires_ms: Option<i64>) -> windows::core::Result<()> {
    use windows::core::{Interface, HSTRING};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::{DateTime, IReference, PropertyValue};
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    // Same rule as tauri-plugin-notification: the installer registers the bundle identifier as the
    // AUMID; an uninstalled build (target\debug|release) borrows PowerShell's so the toast still shows.
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.display().to_string())).unwrap_or_default();
    let dev = exe_dir.ends_with("target\\debug") || exe_dir.ends_with("target\\release");
    let id = if dev {
        r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe".to_string()
    } else {
        app.config().identifier.clone()
    };
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    if let Some(ms) = expires_ms {
        let dt = DateTime { UniversalTime: (ms + 11_644_473_600_000) * 10_000 }; // 100 ns ticks since 1601
        toast.SetExpirationTime(&PropertyValue::CreateDateTime(dt)?.cast::<IReference<DateTime>>()?)?;
    }
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(id))?.Show(&toast)
}

// ---------- scheduler ----------

/// Marks every due active timer as fired and returns them, plus the next due time.
fn fire_due(conn: &Connection, now: i64) -> rusqlite::Result<(Vec<Timer>, Option<i64>)> {
    let fired = query(conn, "WHERE state = 'active' AND due_at <= ?1", [now])?;
    conn.execute("UPDATE timers SET state = 'fired' WHERE state = 'active' AND due_at <= ?1", [now])?;
    let next = conn.query_row("SELECT min(due_at) FROM timers WHERE state = 'active'", [], |r| r.get(0))?;
    Ok((fired, next))
}

/// (active, fired) counts.
fn tray_counts(conn: &Connection) -> rusqlite::Result<(i64, i64)> {
    conn.query_row(
        "SELECT count(*) FILTER (WHERE state = 'active'), count(*) FILTER (WHERE state = 'fired') FROM timers",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

/// Red while any timer has fired (not dismissed), amber while any is running.
fn tray_status((active, fired): (i64, i64)) -> (Option<crate::Level>, String) {
    let n = |k: i64, what: &str| format!("{k} timer{} {what}", if k == 1 { "" } else { "s" });
    let mut notes = vec![];
    if fired > 0 {
        notes.push(n(fired, "done"));
    }
    if active > 0 {
        notes.push(n(active, "running"));
    }
    let level = if fired > 0 { Some(crate::Level::Red) } else if active > 0 { Some(crate::Level::Amber) } else { None };
    (level, notes.join(", "))
}

fn query(conn: &Connection, where_order: &str, p: impl rusqlite::Params) -> rusqlite::Result<Vec<Timer>> {
    let mut stmt = conn.prepare(&format!("SELECT id, label, due_at, kind, created_at, state, left_ms FROM timers {where_order}"))?;
    let rows = stmt.query_map(p, |r| {
        Ok(Timer {
            id: r.get(0)?,
            label: r.get(1)?,
            due_at: r.get(2)?,
            kind: r.get(3)?,
            created_at: r.get(4)?,
            state: r.get(5)?,
            left_ms: r.get(6)?,
        })
    })?;
    rows.collect()
}

pub fn setup(app: &AppHandle) {
    migrate(&app.state::<Db>().0.lock().unwrap()).expect("timers migration");
    app.manage(Wake(Notify::new()));
    if !app.state::<AppState>().config.lock().unwrap().enabled("timers") {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            // Timers that came due while the app was closed fire here once, on the first pass.
            let r = fire_due(&app.state::<Db>().0.lock().unwrap(), now_ms());
            // Every change (add/cancel/dismiss/clear) wakes this loop, so the tray status is refreshed here.
            match tray_counts(&app.state::<Db>().0.lock().unwrap()) {
                Ok(counts) => {
                    let (level, note) = tray_status(counts);
                    crate::set_status(&app, "timers", level, &note);
                }
                Err(err) => crate::logln!("timer status: {err}"),
            }
            let next = match r {
                Ok((fired, next)) => {
                    for t in &fired {
                        if let Err(err) = toast(&app, t) {
                            crate::logln!("timer toast failed: {err}");
                        }
                    }
                    if !fired.is_empty() {
                        let _ = app.emit("timers-changed", ());
                    }
                    next
                }
                Err(err) => {
                    crate::logln!("timer scheduler: {err}");
                    None
                }
            };
            let wake = app.state::<Wake>();
            match next {
                // shortcut: sleep is capped at 60 s so wall-clock jumps (system sleep, clock change) are caught; a
                // wake-on-resume hook would avoid the minute-ly check while a timer is pending.
                Some(t) => {
                    let ms = (t - now_ms()).clamp(0, 60_000) as u64;
                    let _ = tokio::time::timeout(Duration::from_millis(ms), wake.0.notified()).await;
                }
                None => wake.0.notified().await,
            }
        }
    });
}

// ---------- commands ----------

type R<T> = Result<T, String>;
fn e<E: ToString>(err: E) -> String {
    err.to_string()
}

fn changed(app: &AppHandle) {
    app.state::<Wake>().0.notify_one();
    let _ = app.emit("timers-changed", ());
}

/// Active timers (soonest first), paused ones, then the last 20 fired/dismissed.
fn list(conn: &Connection) -> rusqlite::Result<Vec<Timer>> {
    let mut v = query(conn, "WHERE state = 'active' ORDER BY due_at", [])?;
    v.extend(query(conn, "WHERE state = 'paused' ORDER BY left_ms", [])?);
    v.extend(query(conn, "WHERE state IN ('fired', 'dismissed') ORDER BY due_at DESC LIMIT ?1", [20])?);
    Ok(v)
}

fn insert(conn: &Connection, when: When, label: &str, now: i64) -> rusqlite::Result<()> {
    let (due, kind) = match when {
        When::In(ms) => (now + ms, "timer"),
        When::At(h, m) => {
            let (lh, lm, ls, lms) = local_time(now);
            (now + next_occurrence(((lh * 60 + lm) * 60 + ls) * 1000 + lms, h, m), "alarm")
        }
    };
    conn.execute("INSERT INTO timers(label, due_at, kind, created_at) VALUES (?1, ?2, ?3, ?4)", params![label.trim(), due, kind, now])?;
    Ok(())
}

/// Adds `ms` to a running or paused timer/alarm (+1 min, +5 min). Returns false if it isn't pending any more.
fn extend(conn: &Connection, id: i64, ms: i64) -> rusqlite::Result<bool> {
    // left_ms is NULL for a running timer (NULL + x stays NULL); a paused one keeps due_at and left_ms in step.
    let n = conn.execute(
        "UPDATE timers SET due_at = due_at + ?1, left_ms = left_ms + ?1 WHERE id = ?2 AND state IN ('active', 'paused')",
        params![ms, id],
    )?;
    Ok(n > 0)
}

/// Pauses a running timer (not an alarm): keeps the time left.
fn pause(conn: &Connection, id: i64, now: i64) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "UPDATE timers SET state = 'paused', left_ms = max(0, due_at - ?1) WHERE id = ?2 AND state = 'active' AND kind = 'timer'",
        params![now, id],
    )?;
    Ok(n > 0)
}

/// Resumes a paused timer: due again in its time left. created_at shifts too, so the toast's duration excludes the pause.
fn resume(conn: &Connection, id: i64, now: i64) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "UPDATE timers SET state = 'active', created_at = created_at + (?1 + left_ms - due_at), due_at = ?1 + left_ms, left_ms = NULL
         WHERE id = ?2 AND state = 'paused'",
        params![now, id],
    )?;
    Ok(n > 0)
}

#[tauri::command]
pub fn timer_list(db: State<Db>) -> R<Vec<Timer>> {
    list(&db.0.lock().unwrap()).map_err(e)
}

#[tauri::command]
pub fn timer_add(app: AppHandle, db: State<Db>, input: String) -> R<()> {
    let (when, label) = parse(&input)?;
    insert(&db.0.lock().unwrap(), when, &label, now_ms()).map_err(e)?;
    changed(&app);
    Ok(())
}

/// The Timers page creator: a duration (`ms`) or an alarm time (`at` = [h, m]), plus an optional label.
#[tauri::command]
pub fn timer_create(app: AppHandle, db: State<Db>, ms: Option<i64>, at: Option<(u32, u32)>, label: String) -> R<()> {
    let when = match (ms, at) {
        (Some(ms), None) if ms <= 0 => return Err("Set a duration first".into()),
        (Some(ms), None) if ms > 7 * DAY_MS => return Err("Timers are limited to 7 days".into()),
        (Some(ms), None) => When::In(ms),
        (None, Some((h, m))) if h < 24 && m < 60 => When::At(h, m),
        (None, Some(_)) => return Err("Not a valid time of day".into()),
        _ => return Err("Give either a duration or a time".into()),
    };
    if label.chars().count() > 200 {
        return Err("Labels are limited to 200 characters".into());
    }
    insert(&db.0.lock().unwrap(), when, &label, now_ms()).map_err(e)?;
    changed(&app);
    Ok(())
}

/// +1 min / +5 min on a running or paused timer or alarm.
#[tauri::command]
pub fn timer_extend(app: AppHandle, db: State<Db>, id: i64, ms: i64) -> R<()> {
    if !(1..=DAY_MS).contains(&ms) {
        return Err("Can add 1 s to 24 h".into());
    }
    let ok = extend(&db.0.lock().unwrap(), id, ms).map_err(e)?;
    changed(&app);
    if ok { Ok(()) } else { Err("That timer isn't running any more".into()) }
}

#[tauri::command]
pub fn timer_pause(app: AppHandle, db: State<Db>, id: i64) -> R<()> {
    let ok = pause(&db.0.lock().unwrap(), id, now_ms()).map_err(e)?;
    changed(&app);
    if ok { Ok(()) } else { Err("That timer isn't running any more".into()) }
}

#[tauri::command]
pub fn timer_resume(app: AppHandle, db: State<Db>, id: i64) -> R<()> {
    let ok = resume(&db.0.lock().unwrap(), id, now_ms()).map_err(e)?;
    changed(&app);
    if ok { Ok(()) } else { Err("That timer isn't paused any more".into()) }
}

#[tauri::command]
pub fn timer_cancel(app: AppHandle, db: State<Db>, id: i64) -> R<()> {
    db.0.lock().unwrap().execute("DELETE FROM timers WHERE id = ?1 AND state IN ('active', 'paused')", [id]).map_err(e)?;
    changed(&app);
    Ok(())
}

#[tauri::command]
pub fn timer_dismiss(app: AppHandle, db: State<Db>, id: i64) -> R<()> {
    db.0.lock().unwrap().execute("UPDATE timers SET state = 'dismissed' WHERE id = ?1 AND state = 'fired'", [id]).map_err(e)?;
    changed(&app);
    Ok(())
}

/// Clears the history (fired and dismissed).
#[tauri::command]
pub fn timer_clear(app: AppHandle, db: State<Db>) -> R<()> {
    db.0.lock().unwrap().execute("DELETE FROM timers WHERE state IN ('fired', 'dismissed')", []).map_err(e)?;
    changed(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const M: i64 = 60_000;

    fn ok(s: &str) -> (When, String) {
        parse(s).unwrap_or_else(|err| panic!("{s}: {err}"))
    }

    #[test]
    fn durations() {
        assert_eq!(ok("25m"), (When::In(25 * M), "".into()));
        assert_eq!(ok("90s"), (When::In(90_000), "".into()));
        assert_eq!(ok("1h"), (When::In(60 * M), "".into()));
        assert_eq!(ok("1h30"), (When::In(90 * M), "".into()));
        assert_eq!(ok("1h30m"), (When::In(90 * M), "".into()));
        assert_eq!(ok("2h 15m"), (When::In(135 * M), "".into()));
        assert_eq!(ok("1H30M"), (When::In(90 * M), "".into()));
        assert_eq!(ok("10m tea"), (When::In(10 * M), "tea".into()));
        assert_eq!(ok("  1h30   laundry  room "), (When::In(90 * M), "laundry room".into()));
        assert_eq!(ok("2h 15m 3 eggs"), (When::In(135 * M), "3 eggs".into()));
    }

    #[test]
    fn clocks() {
        assert_eq!(ok("14:30"), (When::At(14, 30), "".into()));
        assert_eq!(ok("14h30"), (When::At(14, 30), "".into()));
        assert_eq!(ok("9:05"), (When::At(9, 5), "".into()));
        assert_eq!(ok("09h05 standup"), (When::At(9, 5), "standup".into()));
        assert_eq!(ok("14:30 meeting with Bob"), (When::At(14, 30), "meeting with Bob".into()));
        assert_eq!(ok("0:00"), (When::At(0, 0), "".into()));
    }

    #[test]
    fn rejects() {
        for s in ["", "   ", "tea", "25", "m", "h30", "1x", "25 m", "0m", "24:00", "12:60", "9:5", "123:00", "8d", "200h",
            "99999999999999999999h"] {
            let r = parse(s);
            assert!(r.is_err(), "{s:?} should be rejected, got {r:?}");
            assert!(!r.unwrap_err().is_empty());
        }
    }

    #[test]
    fn next_occurrence_today_or_tomorrow() {
        let at = |h: i64, m: i64| (h * 60 + m) * M;
        assert_eq!(next_occurrence(at(10, 0), 14, 30), at(4, 30), "later today");
        assert_eq!(next_occurrence(at(15, 0), 14, 30), at(23, 30), "already passed: tomorrow");
        assert_eq!(next_occurrence(at(14, 30), 14, 30), DAY_MS, "exactly now: tomorrow");
        assert_eq!(next_occurrence(at(14, 29) + 59_999, 14, 30), 1, "one ms ahead: today");
        assert_eq!(next_occurrence(at(23, 59), 0, 0), at(0, 1), "past midnight");
    }

    #[test]
    fn fire_due_marks_and_reports_next() {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        for (label, due) in [("a", 100), ("b", 200), ("c", 300)] {
            c.execute("INSERT INTO timers(label, due_at, kind, created_at) VALUES (?1, ?2, 'timer', 0)", params![label, due]).unwrap();
        }
        let (fired, next) = fire_due(&c, 200).unwrap();
        assert_eq!(fired.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(next, Some(300));
        let listed = list(&c).unwrap();
        assert_eq!(listed.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["c", "b", "a"], "active first, then recent");
        let (fired, next) = fire_due(&c, 250).unwrap();
        assert!(fired.is_empty(), "already fired timers don't fire twice");
        assert_eq!(next, Some(300));
        assert_eq!(fire_due(&c, 1000).unwrap().1, None);
        assert_eq!(tray_counts(&c).unwrap(), (0, 3));
        assert_eq!(tray_status((0, 0)), (None, "".into()));
        assert_eq!(tray_status((1, 0)), (Some(crate::Level::Amber), "1 timer running".into()));
        assert_eq!(tray_status((2, 1)), (Some(crate::Level::Red), "1 timer done, 2 timers running".into()));
        assert_eq!(fmt_dur(90 * M), "1 h 30 min");
        assert_eq!(fmt_dur(90_000), "1 min 30 s");
    }

    #[test]
    fn extend_pause_resume() {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        migrate(&c).unwrap(); // the left_ms column is added once
        insert(&c, When::In(10 * M), "tea", 0).unwrap();
        let id = c.last_insert_rowid();
        let get = |c: &Connection| query(c, "WHERE id = ?1", [id]).unwrap().remove(0);
        assert!(extend(&c, id, 5 * M).unwrap());
        assert_eq!((get(&c).due_at, get(&c).left_ms), (15 * M, None), "+5 min on a running timer");
        // Pause at 4 min: 11 min left, not counted as running, never fires.
        assert!(pause(&c, id, 4 * M).unwrap());
        assert_eq!((get(&c).state.as_str(), get(&c).left_ms), ("paused", Some(11 * M)));
        assert!(!pause(&c, id, 5 * M).unwrap(), "already paused");
        assert_eq!(tray_counts(&c).unwrap(), (0, 0));
        assert!(fire_due(&c, 60 * M).unwrap().0.is_empty(), "a paused timer doesn't fire");
        assert!(extend(&c, id, M).unwrap());
        assert_eq!(get(&c).left_ms, Some(12 * M), "+1 min while paused");
        assert_eq!(list(&c).unwrap()[0].state, "paused");
        // Resume at 30 min: due in its 12 min left; the toast's duration (due - created) is 10 + 5 + 1, without the pause.
        assert!(resume(&c, id, 30 * M).unwrap());
        let t = get(&c);
        assert_eq!((t.state.as_str(), t.due_at, t.left_ms, t.due_at - t.created_at), ("active", 42 * M, None, 16 * M));
        assert!(!resume(&c, id, 31 * M).unwrap(), "not paused");
        // Alarms can be extended but not paused; finished timers neither.
        insert(&c, When::At(14, 30), "", 0).unwrap();
        let alarm = c.last_insert_rowid();
        assert!(!pause(&c, alarm, 0).unwrap());
        fire_due(&c, 100 * M).unwrap();
        assert!(!extend(&c, id, M).unwrap() && !pause(&c, id, 0).unwrap());
    }
}
