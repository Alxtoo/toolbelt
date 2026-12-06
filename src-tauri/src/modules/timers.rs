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
    state: String, // active | fired | dismissed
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
    )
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
    let mut stmt = conn.prepare(&format!("SELECT id, label, due_at, kind, created_at, state FROM timers {where_order}"))?;
    let rows = stmt.query_map(p, |r| {
        Ok(Timer { id: r.get(0)?, label: r.get(1)?, due_at: r.get(2)?, kind: r.get(3)?, created_at: r.get(4)?, state: r.get(5)? })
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
                Err(err) => eprintln!("timer status: {err}"),
            }
            let next = match r {
                Ok((fired, next)) => {
                    for t in &fired {
                        if let Err(err) = toast(&app, t) {
                            eprintln!("timer toast failed: {err}");
                        }
                    }
                    if !fired.is_empty() {
                        let _ = app.emit("timers-changed", ());
                    }
                    next
                }
                Err(err) => {
                    eprintln!("timer scheduler: {err}");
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

/// Active timers (soonest first), then the last 20 fired/dismissed.
fn list(conn: &Connection) -> rusqlite::Result<Vec<Timer>> {
    let mut v = query(conn, "WHERE state = 'active' ORDER BY due_at", [])?;
    v.extend(query(conn, "WHERE state != 'active' ORDER BY due_at DESC LIMIT ?1", [20])?);
    Ok(v)
}

#[tauri::command]
pub fn timer_list(db: State<Db>) -> R<Vec<Timer>> {
    list(&db.0.lock().unwrap()).map_err(e)
}

#[tauri::command]
pub fn timer_add(app: AppHandle, db: State<Db>, input: String) -> R<()> {
    let (when, label) = parse(&input)?;
    let now = now_ms();
    let (due, kind) = match when {
        When::In(ms) => (now + ms, "timer"),
        When::At(h, m) => {
            let (lh, lm, ls, lms) = local_time(now);
            (now + next_occurrence(((lh * 60 + lm) * 60 + ls) * 1000 + lms, h, m), "alarm")
        }
    };
    db.0.lock()
        .unwrap()
        .execute(
            "INSERT INTO timers(label, due_at, kind, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![label, due, kind, now],
        )
        .map_err(e)?;
    changed(&app);
    Ok(())
}

#[tauri::command]
pub fn timer_cancel(app: AppHandle, db: State<Db>, id: i64) -> R<()> {
    db.0.lock().unwrap().execute("DELETE FROM timers WHERE id = ?1 AND state = 'active'", [id]).map_err(e)?;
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
    db.0.lock().unwrap().execute("DELETE FROM timers WHERE state != 'active'", []).map_err(e)?;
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
}
