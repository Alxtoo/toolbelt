//! Timers & alarms (M2): quick-add parser, SQLite persistence, one sleeping scheduler task, toasts.

use crate::{AppState, Db};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::{sync::Mutex, time::Duration};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::*;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Notify;

const DAY_MS: i64 = 86_400_000;

/// Wakes the scheduler when the set of active timers changes.
pub struct Wake(Notify, Mutex<Clock>);

#[derive(Clone, Copy)]
struct Clock { wall: i64, elapsed: i64 }

impl Clock {
    fn now() -> Self {
        // Biased interrupt time includes suspend/hibernate and ignores wall-clock adjustments.
        #[link(name = "kernel32")]
        unsafe extern "system" { fn QueryInterruptTime(time: *mut u64); }
        let mut ticks = 0;
        unsafe { QueryInterruptTime(&mut ticks) };
        Self { wall: now_ms(), elapsed: (ticks / 10_000) as i64 }
    }

    fn reconcile(&mut self, conn: &Connection, now: Self) -> rusqlite::Result<bool> {
        let shift = (now.wall - self.wall) - (now.elapsed - self.elapsed);
        if shift != 0 {
            let tx = conn.unchecked_transaction()?;
            tx.execute("UPDATE timers SET due_at = due_at + ?1, created_at = created_at + ?1
                          WHERE state = 'active' AND kind = 'timer'", [shift])?;
            tx.execute("UPDATE timers SET notify_at = notify_at + ?1
                        WHERE state = 'fired' AND notified = 0 AND notify_attempts > 0 AND notify_attempts < 4", [shift])?;
            tx.commit()?;
        }
        // Keep the old sample on failure so recovery also accounts for the missed interval.
        *self = now;
        Ok(shift.abs() > 100)
    }
}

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
    remaining_ms: Option<i64>,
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
    // Old fired rows have already had their toast attempt; do not replay history on upgrade.
    let has_delivery: bool = conn.query_row("SELECT count(*) FROM pragma_table_info('timers') WHERE name = 'notified'", [], |r| r.get(0))?;
    if !has_delivery {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch("ALTER TABLE timers ADD COLUMN notified INTEGER NOT NULL DEFAULT 0;
                          ALTER TABLE timers ADD COLUMN notify_attempts INTEGER NOT NULL DEFAULT 0;
                          ALTER TABLE timers ADD COLUMN notify_at INTEGER NOT NULL DEFAULT 0;
                          UPDATE timers SET notified = 1 WHERE state IN ('fired', 'dismissed');")?;
        tx.commit()?;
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

fn system_time(ms: i64) -> windows::core::Result<SYSTEMTIME> {
    let ticks = ((ms + 11_644_473_600_000) as u64) * 10_000;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut time = SYSTEMTIME::default();
    unsafe { FileTimeToSystemTime(&ft, &mut time)?; }
    Ok(time)
}

fn timestamp(time: &SYSTEMTIME) -> windows::core::Result<i64> {
    let mut ft = FILETIME::default();
    unsafe { SystemTimeToFileTime(time, &mut ft)?; }
    Ok((((ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64) / 10_000) as i64 - 11_644_473_600_000)
}

fn in_zone(ms: i64, zone: &DYNAMIC_TIME_ZONE_INFORMATION) -> windows::core::Result<SYSTEMTIME> {
    let mut local = SYSTEMTIME::default();
    unsafe { SystemTimeToTzSpecificLocalTimeEx(Some(zone), &system_time(ms)?, &mut local)?; }
    Ok(local)
}

/// Resolve the target calendar date, choosing the first fold occurrence or the end of a gap.
fn next_occurrence(now: i64, h: u32, m: u32, zone: &DYNAMIC_TIME_ZONE_INFORMATION) -> windows::core::Result<i64> {
    let mut target = in_zone(now, zone)?;
    let tomorrow = (h, m, 0, 0) <= (target.wHour as u32, target.wMinute as u32, target.wSecond, target.wMilliseconds);
    target.wHour = h as u16;
    target.wMinute = m as u16;
    target.wSecond = 0;
    target.wMilliseconds = 0;
    // Arithmetic on a naive calendar value, never on a UTC alarm deadline.
    let local_ms = timestamp(&target)?;
    for day in (if tomorrow { 1 } else { 0 })..=2 {
        for minute in 0..=1440 {
            let local_ms = local_ms + day * DAY_MS + minute * 60_000;
            let target = system_time(local_ms)?;
            let mut rules = TIME_ZONE_INFORMATION::default();
            unsafe { GetTimeZoneInformationForYear(target.wYear, Some(zone), &mut rules)?; }
            let mut candidates = Vec::new();
            for bias in [rules.StandardBias, rules.DaylightBias] {
                let utc = local_ms + (rules.Bias as i64 + bias as i64) * 60_000;
                if timestamp(&in_zone(utc, zone)?)? == local_ms { candidates.push(utc); }
            }
            if let Some(first) = candidates.into_iter().min() {
                // In a fold, never select the second occurrence after the first has passed.
                if first > now { return Ok(first); }
                break;
            }
        }
    }
    Err(windows::core::Error::from_win32())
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
    let tx = conn.unchecked_transaction()?;
    let fired = query(&tx, "WHERE state = 'active' AND due_at <= ?1", [now])?;
    tx.execute("UPDATE timers SET state = 'fired' WHERE state = 'active' AND due_at <= ?1", [now])?;
    let next = tx.query_row("SELECT min(due_at) FROM timers WHERE state = 'active'", [], |r| r.get(0))?;
    tx.commit()?;
    Ok((fired, next))
}

fn pending_toasts(conn: &Connection, now: i64) -> rusqlite::Result<Vec<Timer>> {
    query(conn, "WHERE state = 'fired' AND notified = 0 AND notify_attempts < 4 AND notify_at <= ?1", [now])
}

fn reserve_toast(conn: &Connection, id: i64, now: i64) -> rusqlite::Result<bool> {
    // Reserve before the external effect; re-check dismissal and bound retries even across a crash.
    Ok(conn.execute("UPDATE timers SET notify_attempts = notify_attempts + 1,
        notify_at = ?1 + (1000 << notify_attempts)
        WHERE id = ?2 AND state = 'fired' AND notified = 0 AND notify_attempts < 4 AND notify_at <= ?1", params![now, id])? > 0)
}

fn record_delivery(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE timers SET notified = 1 WHERE id = ?1 AND state = 'fired' AND notify_attempts > 0", [id])?;
    Ok(())
}

#[derive(Default)]
struct Backoff(u64);
impl Backoff {
    fn wait(&mut self, result: &rusqlite::Result<Option<i64>>, now: i64) -> Option<Duration> {
        match result {
            Ok(next) => {
                self.0 = 0;
                // Reconcile after resume within one second, including when Windows suspends timeout clocks.
                next.map(|due| Duration::from_millis((due - now).clamp(1, 1000) as u64))
            }
            Err(_) => {
                self.0 = (self.0 * 2).clamp(1, 30);
                Some(Duration::from_secs(self.0))
            }
        }
    }
}

fn prepare(conn: &Connection, clock: &mut Clock, now: Clock) -> rusqlite::Result<(Vec<Timer>, bool)> {
    let shifted = clock.reconcile(conn, now)?;
    let (fired, _) = fire_due(conn, now.wall)?;
    Ok((pending_toasts(conn, now.wall)?, shifted || !fired.is_empty()))
}

fn next_due(conn: &Connection) -> rusqlite::Result<Option<i64>> {
    conn.query_row("SELECT min(deadline) FROM (
        SELECT due_at AS deadline FROM timers WHERE state = 'active'
        UNION ALL SELECT notify_at FROM timers WHERE state = 'fired' AND notified = 0 AND notify_attempts < 4
    )", [], |r| r.get(0))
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
            remaining_ms: None,
        })
    })?;
    rows.collect()
}

pub fn setup(app: &AppHandle) {
    migrate(&app.state::<Db>().0.lock().unwrap()).expect("timers migration");
    app.manage(Wake(Notify::new(), Mutex::new(Clock::now())));
    if !app.state::<AppState>().config.lock().unwrap().enabled("timers") {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut backoff = Backoff::default();
        loop {
            let prepared = {
                let db = app.state::<Db>();
                let conn = db.0.lock().unwrap();
                let wake = app.state::<Wake>();
                let mut clock = wake.1.lock().unwrap();
                prepare(&conn, &mut clock, Clock::now())
            };
            let mut r = prepared.and_then(|(toasts, changed)| {
                for t in toasts {
                    if !reserve_toast(&app.state::<Db>().0.lock().unwrap(), t.id, now_ms())? { continue; }
                    // Windows notification calls must not hold the shared database or clock locks.
                    match toast(&app, &t) {
                        Ok(()) => record_delivery(&app.state::<Db>().0.lock().unwrap(), t.id)?,
                        Err(err) => crate::logln!("timer {} toast failed: {err}", t.id),
                    }
                }
                Ok((next_due(&app.state::<Db>().0.lock().unwrap())?, changed))
            });
            // Every change (add/cancel/dismiss/clear) wakes this loop, so the tray status is refreshed here.
            match tray_counts(&app.state::<Db>().0.lock().unwrap()) {
                Ok(counts) => {
                    let (level, note) = tray_status(counts);
                    crate::set_status(&app, "timers", level, &note);
                }
                Err(err) => { crate::logln!("timer status: {err}"); r = Err(err); }
            }
            let next = match r {
                Ok((next, changed)) => {
                    if changed {
                        let _ = app.emit("timers-changed", ());
                    }
                    Ok(next)
                }
                Err(err) => {
                    crate::logln!("timer scheduler: {err}");
                    let _ = app.emit("timers-changed", ());
                    Err(err)
                }
            };
            let wake = app.state::<Wake>();
            match backoff.wait(&next, now_ms()) {
                Some(delay) => {
                    let _ = tokio::time::timeout(delay, wake.0.notified()).await;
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

fn with_clock<T>(app: &AppHandle, db: &Db, f: impl FnOnce(&Connection, i64) -> rusqlite::Result<T>) -> R<T> {
    let conn = db.0.lock().unwrap();
    let now = Clock::now();
    let shifted = app.state::<Wake>().1.lock().unwrap().reconcile(&conn, now).map_err(e)?;
    let result = f(&conn, now.wall).map_err(e);
    drop(conn);
    if shifted { changed(app); }
    result
}

/// All undismissed timers, then the last 20 dismissed rows.
fn list(conn: &Connection) -> rusqlite::Result<Vec<Timer>> {
    let mut v = query(conn, "WHERE state = 'active' ORDER BY due_at", [])?;
    v.extend(query(conn, "WHERE state = 'paused' ORDER BY left_ms", [])?);
    v.extend(query(conn, "WHERE state = 'fired' ORDER BY due_at DESC", [])?);
    v.extend(query(conn, "WHERE state = 'dismissed' ORDER BY due_at DESC LIMIT ?1", [20])?);
    Ok(v)
}

fn insert(conn: &Connection, when: When, label: &str, now: i64) -> rusqlite::Result<()> {
    let (due, kind) = match when {
        When::In(ms) => (now + ms, "timer"),
        When::At(h, m) => {
            let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
            if unsafe { GetDynamicTimeZoneInformation(&mut zone) } == u32::MAX {
                return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(windows::core::Error::from_win32())));
            }
            (next_occurrence(now, h, m, &zone).map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?, "alarm")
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
pub fn timer_list(app: AppHandle, db: State<Db>) -> R<Vec<Timer>> {
    with_clock(&app, &db, |conn, now| {
        let mut timers = list(conn)?;
        for t in &mut timers {
            if t.kind == "timer" && t.state == "active" { t.remaining_ms = Some((t.due_at - now).max(0)); }
        }
        Ok(timers)
    })
}

#[tauri::command]
pub fn timer_add(app: AppHandle, db: State<Db>, input: String) -> R<()> {
    let (when, label) = parse(&input)?;
    with_clock(&app, &db, |conn, now| insert(conn, when, &label, now))?;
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
    with_clock(&app, &db, |conn, now| insert(conn, when, &label, now))?;
    changed(&app);
    Ok(())
}

/// +1 min / +5 min on a running or paused timer or alarm.
#[tauri::command]
pub fn timer_extend(app: AppHandle, db: State<Db>, id: i64, ms: i64) -> R<()> {
    if !(1..=DAY_MS).contains(&ms) {
        return Err("Can add 1 s to 24 h".into());
    }
    let ok = with_clock(&app, &db, |conn, _| extend(conn, id, ms))?;
    changed(&app);
    if ok { Ok(()) } else { Err("That timer isn't running any more".into()) }
}

#[tauri::command]
pub fn timer_pause(app: AppHandle, db: State<Db>, id: i64) -> R<()> {
    let ok = with_clock(&app, &db, |conn, now| pause(conn, id, now))?;
    changed(&app);
    if ok { Ok(()) } else { Err("That timer isn't running any more".into()) }
}

#[tauri::command]
pub fn timer_resume(app: AppHandle, db: State<Db>, id: i64) -> R<()> {
    let ok = with_clock(&app, &db, |conn, now| resume(conn, id, now))?;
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

    fn deliver(conn: &Connection, now: i64, mut send: impl FnMut(&Timer) -> Result<(), String>) -> rusqlite::Result<()> {
        for timer in pending_toasts(conn, now)? {
            if reserve_toast(conn, timer.id, now)? && send(&timer).is_ok() { record_delivery(conn, timer.id)?; }
        }
        Ok(())
    }

    fn scheduler_step(conn: &Connection, clock: &mut Clock, now: Clock, send: impl FnMut(&Timer) -> Result<(), String>) -> rusqlite::Result<(Option<i64>, bool)> {
        let (_, changed) = prepare(conn, clock, now)?;
        deliver(conn, now.wall, send)?;
        Ok((next_due(conn)?, changed))
    }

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
        let zone = zone("UTC");
        let at = |h: i64, m: i64| (h * 60 + m) * M;
        assert_eq!(next_occurrence(at(10, 0), 14, 30, &zone).unwrap(), at(14, 30));
        assert_eq!(next_occurrence(at(15, 0), 14, 30, &zone).unwrap(), DAY_MS + at(14, 30));
        assert_eq!(next_occurrence(at(14, 30), 14, 30, &zone).unwrap(), DAY_MS + at(14, 30));
        assert_eq!(next_occurrence(at(14, 29) + 59_999, 14, 30, &zone).unwrap(), at(14, 30));
        assert_eq!(next_occurrence(at(23, 59), 0, 0, &zone).unwrap(), DAY_MS);
    }

    fn zone(name: &str) -> DYNAMIC_TIME_ZONE_INFORMATION {
        for i in 0..1024 {
            let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
            assert_eq!(unsafe { EnumDynamicTimeZoneInformation(i, &mut zone) }, 0, "missing Windows zone {name}");
            let end = zone.TimeZoneKeyName.iter().position(|c| *c == 0).unwrap();
            if String::from_utf16_lossy(&zone.TimeZoneKeyName[..end]) == name { return zone; }
        }
        panic!("missing zone {name}")
    }

    fn utc(month: u16, day: u16, hour: u16, minute: u16) -> i64 {
        timestamp(&SYSTEMTIME { wYear: 2026, wMonth: month, wDay: day, wHour: hour, wMinute: minute, ..Default::default() }).unwrap()
    }

    #[test]
    fn paris_and_sydney_dst_dates_gaps_and_folds() {
        let paris = zone("Romance Standard Time"); // Europe/Paris
        assert_eq!(next_occurrence(utc(3, 28, 18, 0), 9, 0, &paris).unwrap(), utc(3, 29, 7, 0));
        assert_eq!(next_occurrence(utc(10, 24, 18, 0), 9, 0, &paris).unwrap(), utc(10, 25, 8, 0));
        assert_eq!(next_occurrence(utc(3, 28, 18, 0), 2, 30, &paris).unwrap(), utc(3, 29, 1, 0), "gap advances to 03:00");
        assert_eq!(next_occurrence(utc(10, 24, 18, 0), 2, 30, &paris).unwrap(), utc(10, 25, 0, 30), "first fold occurrence");
        assert_eq!(next_occurrence(utc(10, 25, 1, 10), 2, 30, &paris).unwrap(), utc(10, 26, 1, 30), "first occurrence passed: tomorrow");
        let sydney = zone("AUS Eastern Standard Time"); // Australia/Sydney
        assert_eq!(next_occurrence(utc(10, 3, 10, 0), 9, 0, &sydney).unwrap(), utc(10, 3, 22, 0));
        assert_eq!(next_occurrence(utc(4, 4, 10, 0), 9, 0, &sydney).unwrap(), utc(4, 4, 23, 0));
        assert_eq!(next_occurrence(utc(10, 3, 10, 0), 2, 30, &sydney).unwrap(), utc(10, 3, 16, 0));
        assert_eq!(next_occurrence(utc(4, 4, 10, 0), 2, 30, &sydney).unwrap(), utc(4, 4, 15, 30));
    }

    fn database() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn
    }

    #[test]
    fn database_error_retries_without_commands_and_recovers() {
        let c = database();
        insert(&c, When::In(1000), "", 0).unwrap();
        let now = Clock { wall: 2000, elapsed: 2000 };
        let mut clock = Clock { wall: 0, elapsed: 0 };
        let mut backoff = Backoff::default();
        c.execute_batch("ALTER TABLE timers RENAME TO unavailable_timers").unwrap();
        for delay in [1, 2, 4, 8, 16, 30, 30] {
            let r = scheduler_step(&c, &mut clock, now, |_| panic!("must not deliver")).map(|r| r.0);
            assert!(r.is_err());
            assert_eq!(backoff.wait(&r, now.wall), Some(Duration::from_secs(delay)));
        }
        c.execute_batch("ALTER TABLE unavailable_timers RENAME TO timers").unwrap();
        c.execute_batch("CREATE TEMP TRIGGER fail_fire BEFORE UPDATE OF state ON timers BEGIN SELECT RAISE(FAIL, 'injected'); END;").unwrap();
        assert!(scheduler_step(&c, &mut clock, now, |_| panic!("firing failed")).is_err());
        assert_eq!(list(&c).unwrap()[0].state, "active");
        c.execute_batch("DROP TRIGGER fail_fire").unwrap();
        let mut sent = 0;
        let r = scheduler_step(&c, &mut clock, now, |_| { sent += 1; Ok(()) }).map(|r| r.0);
        assert_eq!(sent, 1);
        assert_eq!(backoff.wait(&r, now.wall), None);
        assert_eq!(list(&c).unwrap()[0].state, "fired");
    }

    #[test]
    fn delivery_retries_independently_and_stops_after_success_or_four_attempts() {
        let c = database();
        insert(&c, When::In(1000), "", 0).unwrap();
        fire_due(&c, 1000).unwrap();
        deliver(&c, 1000, |_| Err("injected toast failure".into())).unwrap();
        assert_eq!(list(&c).unwrap()[0].state, "fired");
        deliver(&c, 1999, |_| panic!("backoff")).unwrap();
        deliver(&c, 2000, |_| Ok(())).unwrap();
        deliver(&c, 3000, |_| panic!("delivered already")).unwrap();
        c.execute("UPDATE timers SET notified = 0, notify_attempts = 0, notify_at = 0", []).unwrap();
        let mut attempts = 0;
        for time in [1000, 2000, 4000, 8000, 16000] {
            deliver(&c, time, |_| { attempts += 1; Err("injected".into()) }).unwrap();
        }
        assert_eq!(attempts, 4);
        assert_eq!(tray_counts(&c).unwrap(), (0, 1));
        c.execute("UPDATE timers SET state = 'dismissed', notify_attempts = 0", []).unwrap();
        deliver(&c, 20000, |_| panic!("dismissal cancels delivery")).unwrap();
    }

    #[test]
    fn database_error_after_firing_keeps_delivery_pending() {
        let c = database();
        insert(&c, When::In(1000), "", 0).unwrap();
        c.execute_batch("CREATE TEMP TRIGGER fail_delivery BEFORE UPDATE OF notify_attempts ON timers BEGIN SELECT RAISE(FAIL, 'injected'); END;").unwrap();
        let now = Clock { wall: 2000, elapsed: 2000 };
        let mut clock = now;
        assert!(scheduler_step(&c, &mut clock, now, |_| panic!("reservation failed")).is_err());
        assert_eq!(list(&c).unwrap()[0].state, "fired");
        c.execute_batch("DROP TRIGGER fail_delivery").unwrap();
        let mut sent = 0;
        scheduler_step(&c, &mut clock, now, |_| { sent += 1; Ok(()) }).unwrap();
        assert_eq!(sent, 1);
    }

    #[test]
    fn delivery_rechecks_dismissal_and_does_not_ack_a_reused_id() {
        let c = database();
        insert(&c, When::In(1000), "", 0).unwrap();
        fire_due(&c, 1000).unwrap();
        assert_eq!(pending_toasts(&c, 1000).unwrap().len(), 1);
        c.execute("UPDATE timers SET state = 'dismissed'", []).unwrap();
        assert!(!reserve_toast(&c, 1, 1000).unwrap());
        c.execute("DELETE FROM timers", []).unwrap();
        insert(&c, When::In(1000), "new", 1000).unwrap();
        record_delivery(&c, 1).unwrap();
        fire_due(&c, 2000).unwrap();
        assert_eq!(pending_toasts(&c, 2000).unwrap().len(), 1);
    }

    #[test]
    fn pending_toast_backoff_ignores_wall_clock_changes() {
        let c = database();
        insert(&c, When::In(1000), "", 0).unwrap();
        fire_due(&c, 1000).unwrap();
        assert!(reserve_toast(&c, 1, 1000).unwrap());
        let mut clock = Clock { wall: 1000, elapsed: 1000 };
        clock.reconcile(&c, Clock { wall: -DAY_MS, elapsed: 1500 }).unwrap();
        assert_eq!(next_due(&c).unwrap(), Some(-DAY_MS + 500));
        assert!(pending_toasts(&c, -DAY_MS).unwrap().is_empty());
        assert_eq!(pending_toasts(&c, -DAY_MS + 500).unwrap().len(), 1);
    }

    #[test]
    fn duration_uses_elapsed_time_across_wall_changes_suspend_and_restart() {
        let c = database();
        insert(&c, When::In(10 * M), "tea", 0).unwrap();
        c.execute("INSERT INTO timers(label, due_at, kind, created_at) VALUES ('alarm', ?1, 'alarm', 0)", [DAY_MS]).unwrap();
        let mut clock = Clock { wall: 0, elapsed: 0 };
        for now in [Clock { wall: DAY_MS, elapsed: M }, Clock { wall: -DAY_MS, elapsed: 2 * M }] {
            clock.reconcile(&c, now).unwrap();
            let timers = list(&c).unwrap();
            let timer = timers.iter().find(|t| t.kind == "timer").unwrap();
            assert_eq!(timer.due_at - now.wall, 10 * M - now.elapsed);
            assert_eq!(timer.due_at - timer.created_at, 10 * M);
            assert_eq!(timers.iter().find(|t| t.kind == "alarm").unwrap().due_at, DAY_MS);
        }
        // The elapsed sample includes a long sleep; fire immediately on the first resume pass.
        let resumed = Clock { wall: -DAY_MS + 20 * M, elapsed: 22 * M };
        scheduler_step(&c, &mut clock, resumed, |_| Ok(())).unwrap();
        assert_eq!(tray_counts(&c).unwrap(), (1, 1));
        // After a process restart there is no elapsed baseline: persisted wall deadlines count downtime.
        insert(&c, When::In(M), "restart", resumed.wall).unwrap();
        let restart = Clock { wall: resumed.wall + 2 * M, elapsed: 0 };
        scheduler_step(&c, &mut restart.clone(), restart, |_| Ok(())).unwrap();
        assert_eq!(tray_counts(&c).unwrap(), (1, 2));
    }

    #[test]
    fn failed_reconciliation_preserves_clock_baseline() {
        let c = database();
        insert(&c, When::In(10 * M), "", 0).unwrap();
        c.execute_batch("CREATE TEMP TRIGGER fail_clock BEFORE UPDATE OF due_at ON timers BEGIN SELECT RAISE(FAIL, 'injected'); END;").unwrap();
        let mut clock = Clock { wall: 0, elapsed: 0 };
        assert!(clock.reconcile(&c, Clock { wall: DAY_MS, elapsed: M }).is_err());
        c.execute_batch("DROP TRIGGER fail_clock").unwrap();
        clock.reconcile(&c, Clock { wall: DAY_MS + M, elapsed: 2 * M }).unwrap();
        assert_eq!(list(&c).unwrap()[0].due_at - (DAY_MS + M), 8 * M);
    }

    #[test]
    fn all_undismissed_rows_survive_dismissed_history_limit() {
        let c = database();
        for due in 1..=51 {
            c.execute("INSERT INTO timers(label, due_at, kind, created_at, state) VALUES ('', ?1, 'alarm', 0, ?2)", params![due, if due <= 25 { "fired" } else { "dismissed" }]).unwrap();
        }
        let timers = list(&c).unwrap();
        assert_eq!(timers.iter().filter(|t| t.state == "fired").count(), 25);
        assert_eq!(timers.iter().filter(|t| t.state == "dismissed").count(), 20);
        assert!(timers.iter().any(|t| t.due_at == 1));
    }

    #[test]
    fn old_schema_migration_preserves_rows_without_replaying_old_toasts() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE timers(id INTEGER PRIMARY KEY, label TEXT NOT NULL, due_at INTEGER NOT NULL,
          kind TEXT NOT NULL, created_at INTEGER NOT NULL, state TEXT NOT NULL DEFAULT 'active');
          INSERT INTO timers VALUES (1, 'old', 1000, 'timer', 0, 'active'), (2, 'old fired', 0, 'alarm', 0, 'fired');").unwrap();
        migrate(&c).unwrap();
        migrate(&c).unwrap();
        deliver(&c, 2000, |_| panic!("old fired history must not replay")).unwrap();
        fire_due(&c, 2000).unwrap();
        let mut delivered = vec![];
        deliver(&c, 2000, |t| { delivered.push(t.id); Ok(()) }).unwrap();
        assert_eq!(delivered, [1]);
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
