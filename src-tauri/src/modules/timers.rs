//! Timers & alarms (M2): quick-add parser, SQLite persistence, one sleeping scheduler task, toasts.

use crate::{AppState, Db};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::{sync::Mutex, time::Duration};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::*;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Notify;

const DAY_MS: i64 = 86_400_000;
const SNOOZE_MS: i64 = 5 * 60_000;
/// Every day, as a weekday mask: bit 0 = Monday … bit 6 = Sunday.
const EVERY_DAY: u8 = 127;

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
                          WHERE state = 'active' AND (kind = 'timer' OR snoozed <> 0)", [shift])?;
            tx.execute("UPDATE timers SET notify_at = notify_at + ?1
                        WHERE state = 'fired' AND notified = 0 AND notify_attempts > 0 AND notify_attempts < 4", [shift])?;
            if shift < 0 { realign(&tx, now.wall, local_zone)?; }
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
    /// AL-3, active alarms: the weekdays it repeats on (EVERY_DAY bits, 0 = once) at this local minute of the day.
    repeat_days: u8,
    repeat_at: Option<i64>,
    /// The first row's id, shared by every occurrence of a repeating alarm.
    #[serde(skip)]
    series: Option<i64>,
}

impl Timer {
    fn clock(&self) -> Option<(u32, u32)> {
        let at = self.repeat_at.filter(|m| self.repeat_days != 0 && (0..1440).contains(m))? as u32;
        Some((at / 60, at % 60))
    }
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
    // v0.8: repeating alarms (AL-3) and snooze (AL-4). The defaults are a one-shot row.
    let has_repeat: bool = conn.query_row("SELECT count(*) FROM pragma_table_info('timers') WHERE name = 'repeat_days'", [], |r| r.get(0))?;
    if !has_repeat {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch("ALTER TABLE timers ADD COLUMN repeat_days INTEGER NOT NULL DEFAULT 0;
                          ALTER TABLE timers ADD COLUMN repeat_at INTEGER;
                          ALTER TABLE timers ADD COLUMN series INTEGER;
                          ALTER TABLE timers ADD COLUMN snoozed INTEGER NOT NULL DEFAULT 0;")?;
        tx.commit()?;
    }
    Ok(())
}

// ---------- AL-1 parser ----------

#[derive(Debug, PartialEq)]
pub enum When {
    In(i64),       // duration, ms
    At(u32, u32),  // local clock time h, m
    Every(u32, u32, u8), // the same, on each of these weekdays (EVERY_DAY bits, not 0)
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

/// The words after a clock time that make it repeat (AL-3): the weekday mask and how many words they take.
/// A list needs two days: a single `mon` stays in the label (it is also a common French word).
fn parse_repeat(words: &[&str]) -> Option<(u8, usize)> {
    const DAYS: [[&str; 4]; 7] = [
        ["mon", "monday", "lun", "lundi"], ["tue", "tuesday", "mar", "mardi"], ["wed", "wednesday", "mer", "mercredi"],
        ["thu", "thursday", "jeu", "jeudi"], ["fri", "friday", "ven", "vendredi"], ["sat", "saturday", "sam", "samedi"],
        ["sun", "sunday", "dim", "dimanche"],
    ];
    let low: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    match low.first()?.as_str() {
        "daily" => return Some((EVERY_DAY, 1)),
        "weekdays" | "semaine" => return Some((0b001_1111, 1)),
        "weekends" => return Some((0b110_0000, 1)),
        "tous" if low.len() > 2 && low[1] == "les" && low[2] == "jours" => return Some((EVERY_DAY, 3)),
        _ => {}
    }
    // `mon,wed` or `mon, wed`: a trailing comma takes the next word.
    let used = (low.iter().take_while(|w| w.ends_with(',')).count() + 1).min(low.len());
    let list = low[..used].concat();
    let mut mask = 0;
    for day in list.split(',') {
        mask |= 1 << DAYS.iter().position(|names| names.contains(&day))?;
    }
    list.contains(',').then_some((mask, used))
}

pub fn parse(input: &str) -> Result<(When, String), String> {
    let mut words = input.split_whitespace().peekable();
    let first = *words.peek().ok_or("Type a duration or a time, e.g. 25m tea or 14:30 meeting")?;
    if let Some(r) = parse_clock(first) {
        let (h, m) = r?;
        words.next();
        let words: Vec<&str> = words.collect();
        return Ok(match parse_repeat(&words) {
            Some((days, used)) => (When::Every(h, m, days), words[used..].join(" ")),
            None => (When::At(h, m), words.join(" ")),
        });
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

type Zone = DYNAMIC_TIME_ZONE_INFORMATION;

fn zone_error(err: windows::core::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(err))
}

fn local_zone() -> rusqlite::Result<Zone> {
    let mut zone = Zone::default();
    if unsafe { GetDynamicTimeZoneInformation(&mut zone) } == u32::MAX {
        return Err(zone_error(windows::core::Error::from_win32()));
    }
    Ok(zone)
}

/// Resolve the target calendar date, choosing the first fold occurrence or the end of a gap. Always after `now`.
/// `days`: the weekdays (EVERY_DAY bits) that date may be.
fn next_occurrence(now: i64, h: u32, m: u32, days: u8, zone: &Zone) -> windows::core::Result<i64> {
    let mut target = in_zone(now, zone)?;
    let tomorrow = (h, m, 0, 0) <= (target.wHour as u32, target.wMinute as u32, target.wSecond, target.wMilliseconds);
    target.wHour = h as u16;
    target.wMinute = m as u16;
    target.wSecond = 0;
    target.wMilliseconds = 0;
    // Arithmetic on a naive calendar value, never on a UTC alarm deadline.
    let local_ms = timestamp(&target)?;
    // 8: a single weekday whose time has passed today is due in 7 days.
    for day in (if tomorrow { 1 } else { 0 })..=8 {
        let weekday = (system_time(local_ms + day * DAY_MS)?.wDayOfWeek + 6) % 7; // Windows: 0 = Sunday
        if days & (1 << weekday) == 0 { continue; }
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

#[derive(Debug, PartialEq, Clone, Copy)]
enum Action { Snooze, Dismiss }

/// A toast button's `arguments`: the action and the firing it was made for. The due time tells apart a later firing of
/// the same row (snoozed) and a new timer that got a cleared row's id.
fn action_args(action: Action, id: i64, due_at: i64) -> String {
    format!("{}:{id}:{due_at}", match action { Action::Snooze => "snooze", Action::Dismiss => "dismiss" })
}

/// The action clicked on the toast of that firing; None for anything else (a click on the toast's body has no arguments).
fn toast_action(args: &str, id: i64, due_at: i64) -> Option<Action> {
    [Action::Snooze, Action::Dismiss].into_iter().find(|a| action_args(*a, id, due_at) == args)
}

fn toast_xml(t: &Timer) -> String {
    let alarm = t.kind == "alarm";
    let title = if !t.label.is_empty() { t.label.as_str() } else if alarm { "Alarm" } else { "Timer" };
    let body = if alarm {
        let (h, m, ..) = local_time(t.due_at);
        format!("Alarm · {h:02}:{m:02}")
    } else {
        format!("Timer · {}", fmt_dur(t.due_at - t.created_at))
    };
    let (scenario, audio) = if alarm {
        (r#" scenario="alarm""#, r#"<audio src="ms-winsoundevent:Notification.Looping.Alarm" loop="true"/>"#)
    } else {
        ("", r#"<audio src="ms-winsoundevent:Notification.Default"/>"#)
    };
    let button = |action, text| {
        format!(r#"<action activationType="foreground" arguments="{}" content="{text}"/>"#, action_args(action, t.id, t.due_at))
    };
    format!(
        r#"<toast{scenario}><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual>{audio}<actions>{}{}</actions></toast>"#,
        xml_escape(title),
        xml_escape(&body),
        button(Action::Snooze, "Snooze 5 min"),
        button(Action::Dismiss, "Dismiss"),
    )
}

const TOAST_GROUP: &str = "timers";

/// One toast per row, or per repeating alarm: its new firing replaces the older one's toast.
fn toast_tag(id: i64, series: Option<i64>) -> String {
    series.map_or_else(|| format!("t{id}"), |s| format!("s{s}"))
}

fn toast(app: &AppHandle, t: &Timer) -> windows::core::Result<()> {
    use windows::core::{Interface, HSTRING};
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::ToastActivatedEventArgs;
    let (handle, id, due_at) = (app.clone(), t.id, t.due_at);
    let tag = toast_tag(t.id, t.series);
    show_toast_with(app, &toast_xml(t), |toast| {
        toast.SetTag(&HSTRING::from(&tag))?;
        toast.SetGroup(&HSTRING::from(TOAST_GROUP))?;
        toast.Activated(&TypedEventHandler::new(move |_, args: windows::core::Ref<windows::core::IInspectable>| {
            let args = args.ok()?.cast::<ToastActivatedEventArgs>()?.Arguments()?.to_string();
            if let Some(action) = toast_action(&args, id, due_at) {
                let app = handle.clone();
                // Off Windows' callback thread: it waits for the database.
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(err) = act(&app, action, id, Some(due_at)) { crate::logln!("timer {id} toast action: {err}"); }
                });
            }
            Ok(())
        }))?;
        Ok(())
    })
}

/// Takes a timer's toast (or with None all of them) out of the screen and the notification centre, best effort.
fn remove_toast(app: &AppHandle, tag: Option<String>) {
    use windows::core::HSTRING;
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (group, app_id) = (HSTRING::from(TOAST_GROUP), HSTRING::from(toast_app_id(&app)));
        let _ = windows::UI::Notifications::ToastNotificationManager::History().and_then(|h| match tag {
            Some(tag) => h.RemoveGroupedTagWithId(&HSTRING::from(tag), &group, &app_id),
            None => h.RemoveGroupWithId(&group, &app_id),
        });
    });
}

/// Same rule as tauri-plugin-notification: the installer registers the bundle identifier as the
/// AUMID; an uninstalled build (target\debug|release) borrows PowerShell's so the toast still shows.
fn toast_app_id(app: &AppHandle) -> String {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.display().to_string())).unwrap_or_default();
    let dev = exe_dir.ends_with("target\\debug") || exe_dir.ends_with("target\\release");
    if dev {
        r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe".to_string()
    } else {
        app.config().identifier.clone()
    }
}

/// Shows a toast. `expires_ms` (unix ms) removes it from the Action Center at that time.
pub(crate) fn show_toast(app: &AppHandle, xml: &str, expires_ms: Option<i64>) -> windows::core::Result<()> {
    use windows::core::Interface;
    use windows::Foundation::{DateTime, IReference, PropertyValue};
    show_toast_with(app, xml, |toast| {
        if let Some(ms) = expires_ms {
            let dt = DateTime { UniversalTime: (ms + 11_644_473_600_000) * 10_000 }; // 100 ns ticks since 1601
            toast.SetExpirationTime(&PropertyValue::CreateDateTime(dt)?.cast::<IReference<DateTime>>()?)?;
        }
        Ok(())
    })
}

fn show_toast_with(
    app: &AppHandle, xml: &str, prepare: impl FnOnce(&windows::UI::Notifications::ToastNotification) -> windows::core::Result<()>,
) -> windows::core::Result<()> {
    use windows::core::HSTRING;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    prepare(&toast)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(toast_app_id(app)))?.Show(&toast)
}

// ---------- scheduler ----------

/// Marks every due active timer as fired and returns them, plus the next due time.
fn fire_due(conn: &Connection, now: i64) -> rusqlite::Result<(Vec<Timer>, Option<i64>)> {
    fire_due_in(conn, now, local_zone)
}

/// All or nothing: a repeating alarm never fires without its next occurrence, nor gets one without firing.
fn fire_due_in(conn: &Connection, now: i64, zone: impl Fn() -> rusqlite::Result<Zone>) -> rusqlite::Result<(Vec<Timer>, Option<i64>)> {
    let tx = conn.unchecked_transaction()?;
    let due = query(&tx, "WHERE state = 'active' AND due_at <= ?1 ORDER BY due_at, id", [now])?;
    let mut fired = Vec::new();
    for t in due {
        // Not active any more: a snooze retired just now by its series' new occurrence.
        if tx.execute("UPDATE timers SET state = 'fired' WHERE id = ?1 AND state = 'active'", [t.id])? == 0 { continue; }
        let scheduled = t.repeat_days != 0;
        if scheduled { hand_over(&tx, &t, now, &zone)?; }
        // Only a repeating alarm's latest firing waits for the user: a scheduled one also retires an older one's snooze.
        tx.execute("UPDATE timers SET state = 'dismissed'
                    WHERE (state = 'fired' OR (?2 AND state = 'active' AND snoozed <> 0))
                      AND id <> ?1 AND series = (SELECT series FROM timers WHERE id = ?1)", params![t.id, scheduled])?;
        fired.push(t);
    }
    let next = tx.query_row("SELECT min(due_at) FROM timers WHERE state = 'active'", [], |r| r.get(0))?;
    tx.commit()?;
    Ok((fired, next))
}

/// Moves the repeat from a fired row to a new active one: the first matching day after now, whatever was missed.
fn hand_over(tx: &Connection, t: &Timer, now: i64, zone: impl Fn() -> rusqlite::Result<Zone>) -> rusqlite::Result<()> {
    let series = t.series.unwrap_or(t.id);
    tx.execute("UPDATE timers SET repeat_days = 0, series = ?1 WHERE id = ?2", [series, t.id])?;
    // An unreadable time of day (not written by us) ends the series rather than blocking every other timer.
    if let Some((h, m)) = t.clock() {
        let due = next_occurrence(now, h, m, t.repeat_days, &zone()?).map_err(zone_error)?;
        tx.execute("INSERT INTO timers(label, due_at, kind, created_at, repeat_days, repeat_at, series) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![t.label, due, t.kind, now, t.repeat_days, t.repeat_at, series])?;
    }
    Ok(())
}

/// A clock set back a long way leaves a repeating alarm waiting far beyond its schedule: bring it back to its next day.
/// One that waits for its second next day at most is left alone: the first may be the one that just rang.
fn realign(tx: &Connection, now: i64, zone: impl Fn() -> rusqlite::Result<Zone>) -> rusqlite::Result<()> {
    for t in query(tx, "WHERE state = 'active' AND repeat_days <> 0", [])? {
        let Some((h, m)) = t.clock() else { continue };
        let zone = zone()?;
        let next = next_occurrence(now, h, m, t.repeat_days, &zone).map_err(zone_error)?;
        let second = next_occurrence(next, h, m, t.repeat_days, &zone).map_err(zone_error)?;
        // The hour is room for +1 / +5 min.
        if t.due_at > second + 3_600_000 {
            tx.execute("UPDATE timers SET due_at = ?1 WHERE id = ?2", [next, t.id])?;
        }
    }
    Ok(())
}

/// At startup: repeating alarms an older Toolbelt fired as one-shots get their next occurrence, and the clock may have
/// been set back while the app was closed.
fn restore_repeats(conn: &Connection, now: i64, zone: impl Fn() -> rusqlite::Result<Zone>) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    for t in query(&tx, "WHERE state IN ('fired', 'dismissed') AND repeat_days <> 0", [])? {
        hand_over(&tx, &t, now, &zone)?;
    }
    realign(&tx, now, &zone)?;
    tx.commit()
}

/// `restore_repeats`, on every scheduler pass until it has succeeded once (`done`). True when it just did.
fn restore_once(conn: &Connection, done: &mut bool, now: i64, zone: impl Fn() -> rusqlite::Result<Zone>) -> rusqlite::Result<bool> {
    if *done { return Ok(false); }
    restore_repeats(conn, now, zone)?;
    *done = true;
    Ok(true)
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

/// False if the timer was dismissed, snoozed or cleared while its toast was being shown.
fn record_delivery(conn: &Connection, id: i64) -> rusqlite::Result<bool> {
    Ok(conn.execute("UPDATE timers SET notified = 1 WHERE id = ?1 AND state = 'fired' AND notify_attempts > 0", [id])? > 0)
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

/// (active, fired) counts. A repeating alarm always waits for its next day: it counts as running in its last hour only.
fn tray_counts(conn: &Connection, now: i64) -> rusqlite::Result<(i64, i64)> {
    conn.query_row(
        "SELECT count(*) FILTER (WHERE state = 'active' AND (repeat_days = 0 OR due_at <= ?1)), count(*) FILTER (WHERE state = 'fired') FROM timers",
        [now + 3_600_000],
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
    let mut stmt = conn.prepare(&format!("SELECT id, label, due_at, kind, created_at, state, left_ms, repeat_days, repeat_at, series FROM timers {where_order}"))?;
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
            repeat_days: r.get::<_, i64>(7)? as u8 & EVERY_DAY,
            repeat_at: r.get(8)?,
            series: r.get(9)?,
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
        let mut repeats_done = false;
        loop {
            let (prepared, restored) = {
                let db = app.state::<Db>();
                let conn = db.0.lock().unwrap();
                let wake = app.state::<Wake>();
                let mut clock = wake.1.lock().unwrap();
                // Apart: while restoring fails, whatever is due still rings.
                (prepare(&conn, &mut clock, Clock::now()), restore_once(&conn, &mut repeats_done, now_ms(), local_zone))
            };
            let mut r = prepared.and_then(|(toasts, changed)| {
                for t in toasts {
                    if !reserve_toast(&app.state::<Db>().0.lock().unwrap(), t.id, now_ms())? { continue; }
                    // Windows notification calls must not hold the shared database or clock locks.
                    match toast(&app, &t) {
                        Ok(()) => {
                            let waiting = record_delivery(&app.state::<Db>().0.lock().unwrap(), t.id)?;
                            if !waiting { remove_toast(&app, Some(toast_tag(t.id, t.series))); }
                        }
                        Err(err) => crate::logln!("timer {} toast failed: {err}", t.id),
                    }
                }
                Ok((next_due(&app.state::<Db>().0.lock().unwrap())?, changed))
            });
            r = restored.and_then(|restored| r.map(|(next, changed)| (next, changed || restored)));
            // Every change (add/cancel/dismiss/clear) wakes this loop, so the tray status is refreshed here.
            match tray_counts(&app.state::<Db>().0.lock().unwrap(), now_ms()) {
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
    let alarm = |h, m, days| next_occurrence(now, h, m, days, &local_zone()?).map_err(zone_error);
    let (due, kind, repeat_days, repeat_at) = match when {
        When::In(ms) => (now + ms, "timer", 0, None),
        When::At(h, m) => (alarm(h, m, EVERY_DAY)?, "alarm", 0, None),
        When::Every(h, m, days) => (alarm(h, m, days)?, "alarm", days, Some(h * 60 + m)),
    };
    conn.execute("INSERT INTO timers(label, due_at, kind, created_at, repeat_days, repeat_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![label.trim(), due, kind, now, repeat_days, repeat_at])?;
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

/// AL-4: a fired timer or alarm runs again, due in 5 min. Returns its toast's tag, or None if it isn't fired any more
/// (or, with `due_at`, not that firing). A snoozed row counts elapsed time, like a timer.
fn snooze(conn: &Connection, id: i64, due_at: Option<i64>, now: i64) -> rusqlite::Result<Option<String>> {
    conn.query_row("UPDATE timers SET state = 'active', due_at = ?1 + ?2, created_at = ?1, snoozed = 1, notified = 0, notify_attempts = 0, notify_at = 0
        WHERE id = ?3 AND state = 'fired' AND (?4 IS NULL OR due_at = ?4) RETURNING id, series",
        params![now, SNOOZE_MS, id, due_at], |r| Ok(toast_tag(r.get(0)?, r.get(1)?))).optional()
}

/// Same rules and result as `snooze`.
fn dismiss(conn: &Connection, id: i64, due_at: Option<i64>) -> rusqlite::Result<Option<String>> {
    conn.query_row("UPDATE timers SET state = 'dismissed' WHERE id = ?1 AND state = 'fired' AND (?2 IS NULL OR due_at = ?2) RETURNING id, series",
        params![id, due_at], |r| Ok(toast_tag(r.get(0)?, r.get(1)?))).optional()
}

/// Snooze or dismiss, from the app or from a toast (`due_at`: the firing that toast was made for). False: nothing to do.
fn act(app: &AppHandle, action: Action, id: i64, due_at: Option<i64>) -> R<bool> {
    let tag = with_clock(app, &app.state::<Db>(), |conn, now| match action {
        Action::Snooze => snooze(conn, id, due_at, now),
        Action::Dismiss => dismiss(conn, id, due_at),
    })?;
    let done = tag.is_some();
    if done { remove_toast(app, tag); }
    changed(app);
    Ok(done)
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

/// What `timer_add` would create from a text, for the search bar (FL-3).
#[derive(Serialize, Debug, PartialEq)]
pub struct Preview {
    kind: &'static str, // timer | alarm
    /// Timers: "25 min".
    length: Option<String>,
    /// Alarms: local minutes since midnight, and the weekdays it repeats on (EVERY_DAY bits, 0 = once).
    at: Option<u32>,
    days: u8,
    label: String,
}

fn preview(input: &str) -> Option<Preview> {
    let (when, label) = parse(input).ok()?;
    let alarm = |h, m, days, label| Preview { kind: "alarm", length: None, at: Some(h * 60 + m), days, label };
    Some(match when {
        When::In(ms) => Preview { kind: "timer", length: Some(fmt_dur(ms)), at: None, days: 0, label },
        When::At(h, m) => alarm(h, m, 0, label),
        When::Every(h, m, days) => alarm(h, m, days, label),
    })
}

/// Reads a text as a timer or an alarm without creating it; null when it isn't one.
#[tauri::command]
pub fn timer_preview(input: String) -> Option<Preview> {
    preview(&input)
}

/// The Timers page creator: a duration (`ms`) or an alarm time (`at` = [h, m]), plus an optional label.
/// `days`: the weekdays the alarm repeats on (EVERY_DAY bits); none = once.
#[tauri::command]
pub fn timer_create(app: AppHandle, db: State<Db>, ms: Option<i64>, at: Option<(u32, u32)>, days: Option<u8>, label: String) -> R<()> {
    let days = days.unwrap_or(0);
    if days > EVERY_DAY || (days != 0 && at.is_none()) {
        return Err("Not a valid set of days".into());
    }
    let when = match (ms, at) {
        (Some(ms), None) if ms <= 0 => return Err("Set a duration first".into()),
        (Some(ms), None) if ms > 7 * DAY_MS => return Err("Timers are limited to 7 days".into()),
        (Some(ms), None) => When::In(ms),
        (None, Some((h, m))) if h < 24 && m < 60 => if days == 0 { When::At(h, m) } else { When::Every(h, m, days) },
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
pub fn timer_dismiss(app: AppHandle, id: i64) -> R<()> {
    act(&app, Action::Dismiss, id, None).map(|_| ())
}

#[tauri::command]
pub fn timer_snooze(app: AppHandle, id: i64) -> R<()> {
    if act(&app, Action::Snooze, id, None)? { Ok(()) } else { Err("That timer isn't waiting any more".into()) }
}

/// Deletes the history (fired and dismissed), except a row that still carries its repeat: fired by an older Toolbelt, it is
/// all that is left of its series until `restore_once` has handed it over.
fn clear(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM timers WHERE state IN ('fired', 'dismissed') AND repeat_days = 0", []).map(drop)
}

/// Clears the history.
#[tauri::command]
pub fn timer_clear(app: AppHandle, db: State<Db>) -> R<()> {
    clear(&db.0.lock().unwrap()).map_err(e)?;
    remove_toast(&app, None);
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
        assert_eq!(next_occurrence(at(10, 0), 14, 30, EVERY_DAY, &zone).unwrap(), at(14, 30));
        assert_eq!(next_occurrence(at(15, 0), 14, 30, EVERY_DAY, &zone).unwrap(), DAY_MS + at(14, 30));
        assert_eq!(next_occurrence(at(14, 30), 14, 30, EVERY_DAY, &zone).unwrap(), DAY_MS + at(14, 30));
        assert_eq!(next_occurrence(at(14, 29) + 59_999, 14, 30, EVERY_DAY, &zone).unwrap(), at(14, 30));
        assert_eq!(next_occurrence(at(23, 59), 0, 0, EVERY_DAY, &zone).unwrap(), DAY_MS);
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
        assert_eq!(next_occurrence(utc(3, 28, 18, 0), 9, 0, EVERY_DAY, &paris).unwrap(), utc(3, 29, 7, 0));
        assert_eq!(next_occurrence(utc(10, 24, 18, 0), 9, 0, EVERY_DAY, &paris).unwrap(), utc(10, 25, 8, 0));
        assert_eq!(next_occurrence(utc(3, 28, 18, 0), 2, 30, EVERY_DAY, &paris).unwrap(), utc(3, 29, 1, 0), "gap advances to 03:00");
        assert_eq!(next_occurrence(utc(10, 24, 18, 0), 2, 30, EVERY_DAY, &paris).unwrap(), utc(10, 25, 0, 30), "first fold occurrence");
        assert_eq!(next_occurrence(utc(10, 25, 1, 10), 2, 30, EVERY_DAY, &paris).unwrap(), utc(10, 26, 1, 30), "first occurrence passed: tomorrow");
        let sydney = zone("AUS Eastern Standard Time"); // Australia/Sydney
        assert_eq!(next_occurrence(utc(10, 3, 10, 0), 9, 0, EVERY_DAY, &sydney).unwrap(), utc(10, 3, 22, 0));
        assert_eq!(next_occurrence(utc(4, 4, 10, 0), 9, 0, EVERY_DAY, &sydney).unwrap(), utc(4, 4, 23, 0));
        assert_eq!(next_occurrence(utc(10, 3, 10, 0), 2, 30, EVERY_DAY, &sydney).unwrap(), utc(10, 3, 16, 0));
        assert_eq!(next_occurrence(utc(4, 4, 10, 0), 2, 30, EVERY_DAY, &sydney).unwrap(), utc(4, 4, 15, 30));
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
        assert_eq!(tray_counts(&c, 0).unwrap(), (0, 1));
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
        assert_eq!(tray_counts(&c, 0).unwrap(), (1, 1));
        // After a process restart there is no elapsed baseline: persisted wall deadlines count downtime.
        insert(&c, When::In(M), "restart", resumed.wall).unwrap();
        let restart = Clock { wall: resumed.wall + 2 * M, elapsed: 0 };
        scheduler_step(&c, &mut restart.clone(), restart, |_| Ok(())).unwrap();
        assert_eq!(tray_counts(&c, 0).unwrap(), (1, 2));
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
        assert_eq!(tray_counts(&c, 0).unwrap(), (0, 3));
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
        assert_eq!(tray_counts(&c, 0).unwrap(), (0, 0));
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

    // ---------- AL-3 repeating alarms, AL-4 snooze ----------

    const MON: u8 = 1;
    const WED: u8 = 4;

    #[test]
    fn quick_add_repeats() {
        for (input, days, label) in [
            ("7:30 daily", 127, ""), ("7:30 Daily pills", 127, "pills"), ("07h30 weekdays wake up", 31, "wake up"), ("7:30 weekends", 96, ""),
            ("7:30 mon,wed gym", 5, "gym"), ("7:30 Mon, Wed gym", 5, "gym"), ("7:30 monday,sunday", 65, ""),
            ("7:30 tous les jours réveil", 127, "réveil"), ("7:30 semaine", 31, ""), ("7:30 lun,mer", 5, ""), ("7:30 mar,jeu,sam sport", 42, "sport"),
        ] {
            assert_eq!(ok(input), (When::Every(7, 30, days), label.into()), "{input}");
        }
        // Anything else is the label, as before; durations never repeat.
        for label in ["mon rendez-vous", "mon", "tous les deux", "tous", "eggs, milk", "mon,eggs", "mon,", ",", "dailymotion", "call mon,wed"] {
            assert_eq!(ok(&format!("7:30 {label}")), (When::At(7, 30), label.into()));
        }
        assert_eq!(ok("25m daily"), (When::In(25 * M), "daily".into()));
    }

    #[test]
    fn previews_read_like_the_quick_add() {
        let p = |s| preview(s).map(|p| (p.kind, p.length, p.at, p.days, p.label));
        assert_eq!(p("25m thé"), Some(("timer", Some("25 min".into()), None, 0, "thé".into())));
        assert_eq!(p("1h30"), Some(("timer", Some("1 h 30 min".into()), None, 0, "".into())));
        assert_eq!(p("14:30 réunion"), Some(("alarm", None, Some(870), 0, "réunion".into())));
        assert_eq!(p("7:30 weekdays réveil"), Some(("alarm", None, Some(450), 31, "réveil".into())));
        for s in ["", "25", "hello", "10 km to mi", "25:00", "200h"] {
            assert_eq!(p(s), None, "{s}");
        }
    }

    /// UTC time on that day of December 2026 (the 21st is a Monday).
    fn dec(day: u16, hour: u16, minute: u16) -> i64 { utc(12, day, hour, minute) }

    fn repeating(c: &Connection, due: i64, days: u8, at: i64) -> i64 {
        c.execute("INSERT INTO timers(label, due_at, kind, created_at, repeat_days, repeat_at) VALUES ('wake', ?1, 'alarm', 0, ?2, ?3)", params![due, days, at]).unwrap();
        c.last_insert_rowid()
    }

    fn fire(c: &Connection, now: i64, zone: &Zone) -> Vec<i64> {
        fire_due_in(c, now, || Ok(*zone)).unwrap().0.iter().map(|t| t.id).collect()
    }

    /// (id, due) of the only repeating row.
    fn waiting(c: &Connection) -> (i64, i64) {
        let v = query(c, "WHERE repeat_days <> 0", []).unwrap();
        assert_eq!((v.len(), v[0].state.as_str()), (1, "active"), "exactly one next occurrence");
        (v[0].id, v[0].due_at)
    }

    #[test]
    fn next_occurrence_on_chosen_weekdays() {
        let z = zone("UTC");
        let next = |now, days| next_occurrence(now, 7, 30, days, &z).unwrap();
        assert_eq!(next(dec(21, 7, 0), MON | WED), dec(21, 7, 30));
        assert_eq!(next(dec(21, 7, 30), MON | WED), dec(23, 7, 30), "strictly after now");
        assert_eq!(next(dec(23, 8, 0), MON | WED), dec(28, 7, 30), "over the weekend");
        assert_eq!(next(dec(21, 7, 30), MON), dec(28, 7, 30), "a week later");
        assert_eq!(next(dec(21, 8, 0), 64), dec(27, 7, 30), "Sunday");
    }

    #[test]
    fn a_repeating_alarm_fires_once_per_occurrence_and_hands_over() {
        let (c, z) = (database(), zone("UTC"));
        let first = repeating(&c, dec(21, 7, 30), EVERY_DAY, 450);
        assert!(fire(&c, dec(21, 7, 29), &z).is_empty());
        assert_eq!(fire(&c, dec(21, 7, 30), &z), [first]);
        assert!(fire(&c, dec(21, 7, 30), &z).is_empty(), "not twice");
        let (second, due) = waiting(&c);
        assert_eq!(due, dec(22, 7, 30));
        assert_eq!(tray_counts(&c, dec(22, 6, 29)).unwrap(), (0, 1), "tomorrow's isn't running yet");
        assert_eq!(tray_counts(&c, dec(22, 6, 30)).unwrap(), (1, 1), "its last hour");
        // The next firing takes the older one's place, and its toast.
        assert_eq!(fire(&c, dec(22, 7, 30) + 400, &z), [second]);
        assert_eq!(tray_counts(&c, dec(22, 7, 31)).unwrap(), (0, 1));
        let state = |id| query(&c, "WHERE id = ?1", [id]).unwrap().remove(0);
        assert_eq!((state(first).state.as_str(), state(second).state.as_str()), ("dismissed", "fired"));
        assert_eq!(toast_tag(first, state(first).series), toast_tag(second, state(second).series));
        // Dismiss is about the fired one only; cancelling the waiting one ends the series.
        assert!(dismiss(&c, second, None).unwrap().is_some());
        let (third, due) = waiting(&c);
        assert_eq!(due, dec(23, 7, 30));
        c.execute("DELETE FROM timers WHERE id = ?1 AND state IN ('active', 'paused')", [third]).unwrap();
        assert!(fire(&c, dec(31, 0, 0), &z).is_empty());
    }

    #[test]
    fn occurrences_missed_while_off_or_asleep_fire_once() {
        let (c, z) = (database(), zone("UTC"));
        let id = repeating(&c, dec(14, 7, 30), EVERY_DAY, 450);
        assert_eq!(fire(&c, dec(21, 7, 0), &z), [id], "a week off: once");
        assert_eq!(waiting(&c).1, dec(21, 7, 30), "today's is still to come");
    }

    #[test]
    fn adding_minutes_moves_only_this_occurrence() {
        let (c, z) = (database(), zone("UTC"));
        let id = repeating(&c, dec(21, 7, 30), MON | WED, 450);
        assert!(extend(&c, id, 5 * M).unwrap());
        assert!(fire(&c, dec(21, 7, 34), &z).is_empty());
        assert_eq!(fire(&c, dec(21, 7, 35), &z), [id]);
        assert_eq!(waiting(&c).1, dec(23, 7, 30));
    }

    #[test]
    fn repeats_across_dst_changes() {
        let paris = zone("Romance Standard Time");
        // 02:30 doesn't exist on 29 March (fires at 03:00) and exists twice on 25 October (the first one only).
        let c = database();
        repeating(&c, utc(3, 28, 1, 30), EVERY_DAY, 150);
        for (now, next) in [
            (utc(3, 28, 1, 30), utc(3, 29, 1, 0)), (utc(3, 29, 1, 0), utc(3, 30, 0, 30)), (utc(3, 30, 0, 30), utc(3, 31, 0, 30)),
        ] {
            assert_eq!(fire(&c, now, &paris).len(), 1);
            assert_eq!(waiting(&c).1, next);
        }
        c.execute("DELETE FROM timers", []).unwrap();
        repeating(&c, utc(10, 24, 0, 30), EVERY_DAY, 150);
        assert_eq!(fire(&c, utc(10, 24, 0, 30), &paris).len(), 1);
        assert_eq!(waiting(&c).1, utc(10, 25, 0, 30));
        assert_eq!(fire(&c, utc(10, 25, 0, 30), &paris).len(), 1);
        assert!(fire(&c, utc(10, 25, 1, 30), &paris).is_empty(), "the second 02:30");
        assert_eq!(waiting(&c).1, utc(10, 26, 1, 30));
    }

    #[test]
    fn firing_and_the_next_occurrence_are_one_transaction() {
        let (c, z) = (database(), zone("UTC"));
        let id = repeating(&c, dec(21, 7, 30), EVERY_DAY, 450);
        c.execute_batch("CREATE TEMP TRIGGER fail_next BEFORE INSERT ON timers BEGIN SELECT RAISE(FAIL, 'injected'); END;").unwrap();
        assert!(fire_due_in(&c, dec(21, 7, 30), || Ok(z)).is_err());
        assert_eq!(waiting(&c), (id, dec(21, 7, 30)), "neither fired nor lost");
        c.execute_batch("DROP TRIGGER fail_next").unwrap();
        assert!(fire_due_in(&c, dec(21, 7, 30), || Err(rusqlite::Error::InvalidQuery)).is_err());
        assert_eq!(waiting(&c), (id, dec(21, 7, 30)));
        assert_eq!(fire(&c, dec(21, 7, 31), &z), [id], "retried");
        assert_eq!(waiting(&c).1, dec(22, 7, 30));
    }

    #[test]
    fn an_unreadable_repeat_fires_once_and_blocks_nothing() {
        let (c, z) = (database(), zone("UTC"));
        repeating(&c, 1000, EVERY_DAY, 5000);
        insert(&c, When::In(1000), "tea", 0).unwrap();
        assert_eq!(fire(&c, 1000, &z).len(), 2);
        assert_eq!(tray_counts(&c, 0).unwrap(), (0, 2));
    }

    #[test]
    fn a_clock_set_back_neither_repeats_nor_strands_the_alarm() {
        let (c, z) = (database(), zone("UTC"));
        repeating(&c, dec(21, 7, 30), EVERY_DAY, 450);
        fire(&c, dec(21, 7, 30), &z);
        // An hour back: today's already rang.
        realign(&c, dec(21, 6, 30), || Ok(z)).unwrap();
        assert_eq!(waiting(&c).1, dec(22, 7, 30));
        // The clock was days ahead when it fired: back on the real date, the next one is tomorrow's, not a week away.
        c.execute("UPDATE timers SET due_at = ?1 WHERE repeat_days <> 0", [dec(29, 7, 30)]).unwrap();
        realign(&c, dec(21, 8, 0), || Ok(z)).unwrap();
        assert_eq!(waiting(&c).1, dec(22, 7, 30));
        // The same through the scheduler's clock check (local zone) and at startup; a one-shot alarm keeps its instant.
        insert(&c, When::At(12, 0), "once", dec(30, 0, 0)).unwrap();
        let once = query(&c, "WHERE label = 'once'", []).unwrap()[0].due_at;
        for startup in [false, true] {
            c.execute("UPDATE timers SET due_at = ?1 WHERE repeat_days <> 0", [dec(31, 7, 30)]).unwrap();
            let now = Clock { wall: dec(21, 8, 0), elapsed: 1000 };
            if startup { restore_repeats(&c, now.wall, local_zone).unwrap(); } else { Clock { wall: dec(30, 8, 0), elapsed: 0 }.reconcile(&c, now).unwrap(); }
            assert!(waiting(&c).1 > now.wall && waiting(&c).1 <= now.wall + DAY_MS);
            assert_eq!(query(&c, "WHERE label = 'once'", []).unwrap()[0].due_at, once);
        }
    }

    #[test]
    fn snooze_runs_a_fired_row_again_with_a_fresh_delivery() {
        let (c, z) = (database(), zone("UTC"));
        let id = repeating(&c, dec(21, 7, 30), EVERY_DAY, 450);
        assert!(snooze(&c, id, None, dec(21, 7, 0)).unwrap().is_none(), "not fired yet");
        let now = dec(21, 7, 30);
        fire(&c, now, &z);
        deliver(&c, now, |_| Ok(())).unwrap();
        let next = waiting(&c);
        assert!(snooze(&c, id, Some(now + 1), now).unwrap().is_none(), "another firing's toast");
        assert!(snooze(&c, id, Some(now), now + M).unwrap().is_some());
        assert!(snooze(&c, id, None, now + M).unwrap().is_none(), "only once");
        assert!(!record_delivery(&c, id).unwrap());
        assert_eq!(waiting(&c), next, "the series goes on as planned");
        let t = query(&c, "WHERE id = ?1", [id]).unwrap().remove(0);
        assert_eq!((t.state.as_str(), t.due_at, t.label.as_str(), t.repeat_days), ("active", now + 6 * M, "wake", 0));
        // It counts 5 min of real time, whatever the clock does.
        let mut clock = Clock { wall: now + M, elapsed: 0 };
        clock.reconcile(&c, Clock { wall: now + M - 60 * M, elapsed: M }).unwrap();
        assert_eq!(query(&c, "WHERE id = ?1", [id]).unwrap()[0].due_at, now - 60 * M + 5 * M);
        let again = now - 55 * M;
        assert_eq!(fire(&c, again, &z), [id]);
        let mut sent = 0;
        deliver(&c, again, |_| { sent += 1; Ok(()) }).unwrap();
        assert_eq!(sent, 1);
        assert_eq!(waiting(&c), next, "firing again adds no occurrence");
        dismiss(&c, id, None).unwrap();
        assert!(snooze(&c, id, None, again).unwrap().is_none(), "dismissed");
        assert!(dismiss(&c, id, None).unwrap().is_none());
    }

    #[test]
    fn a_snoozed_alarm_and_its_next_occurrence_missed_together_leave_one() {
        let (c, z) = (database(), zone("UTC"));
        let id = repeating(&c, dec(21, 7, 30), EVERY_DAY, 450);
        fire(&c, dec(21, 7, 30), &z);
        snooze(&c, id, None, dec(21, 7, 30)).unwrap();
        assert_eq!(fire(&c, dec(24, 9, 0), &z).len(), 2);
        assert_eq!(tray_counts(&c, dec(25, 7, 0)).unwrap(), (1, 1));
        assert_eq!(waiting(&c).1, dec(25, 7, 30));
    }

    /// Yesterday's alarm, snoozed just before today's rings, never takes today's place.
    #[test]
    fn a_new_occurrence_retires_an_older_snooze() {
        let state = |c: &Connection, id| query(c, "WHERE id = ?1", [id]).unwrap().remove(0).state;
        // Seen at 07:30 (the snooze still waits), or both at once with the snooze due after, before or with today's.
        for (snoozed_at, seen) in [((7, 28), (7, 30)), ((7, 28), (8, 0)), ((7, 20), (8, 0)), ((7, 25), (7, 30))] {
            let (c, z) = (database(), zone("UTC"));
            let old = repeating(&c, dec(21, 7, 30), EVERY_DAY, 450);
            fire(&c, dec(21, 7, 30), &z);
            deliver(&c, dec(21, 7, 30), |_| Ok(())).unwrap();
            let (today, _) = waiting(&c);
            snooze(&c, old, None, dec(22, snoozed_at.0, snoozed_at.1)).unwrap().unwrap();
            let mut toasts = vec![];
            for now in [dec(22, seen.0, seen.1), dec(22, 8, 1)] {
                fire(&c, now, &z);
                deliver(&c, now, |t| { toasts.push(t.id); Ok(()) }).unwrap();
                assert_eq!((state(&c, old).as_str(), state(&c, today).as_str()), ("dismissed", "fired"), "{snoozed_at:?} {seen:?}");
            }
            assert_eq!(toasts, [today], "one toast");
            assert_eq!(waiting(&c).1, dec(23, 7, 30));
            // Snoozing the latest one works as ever, and leaves other rows alone.
            insert(&c, When::In(60 * M), "tea", dec(22, 8, 1)).unwrap();
            snooze(&c, today, None, dec(22, 8, 1)).unwrap().unwrap();
            assert_eq!(fire(&c, dec(22, 8, 6), &z), [today]);
            assert_eq!(tray_counts(&c, dec(22, 8, 6)).unwrap(), (1, 1));
        }
    }

    /// Another timer's snooze isn't touched by a repeating alarm (no series, or another one).
    #[test]
    fn a_new_occurrence_leaves_other_snoozes_alone() {
        let (c, z) = (database(), zone("UTC"));
        repeating(&c, dec(22, 7, 30), EVERY_DAY, 450);
        let other = repeating(&c, dec(22, 7, 0), EVERY_DAY, 420);
        insert(&c, When::In(M), "tea", dec(22, 7, 0)).unwrap();
        let tea = c.last_insert_rowid();
        fire(&c, dec(22, 7, 1), &z);
        for id in [other, tea] { snooze(&c, id, None, dec(22, 7, 28)).unwrap().unwrap(); }
        assert_eq!(fire(&c, dec(22, 7, 30), &z).len(), 1);
        assert_eq!(fire(&c, dec(22, 7, 33), &z).len(), 2);
    }

    #[test]
    fn toast_buttons_and_their_arguments() {
        let c = database();
        insert(&c, When::In(5 * M), "<tea> & \"cake\"", 0).unwrap();
        let mut t = query(&c, "", []).unwrap().remove(0);
        let xml = toast_xml(&t);
        assert!(xml.contains("<text>&lt;tea&gt; &amp; &quot;cake&quot;</text><text>Timer · 5 min</text>"), "{xml}");
        assert!(xml.contains(r#"<actions><action activationType="foreground" arguments="snooze:1:300000" content="Snooze 5 min"/><action activationType="foreground" arguments="dismiss:1:300000" content="Dismiss"/></actions>"#), "{xml}");
        t.kind = "alarm".into();
        assert!(toast_xml(&t).starts_with(r#"<toast scenario="alarm">"#));
        for xml in [xml, toast_xml(&t)] {
            let doc = windows::Data::Xml::Dom::XmlDocument::new().unwrap();
            doc.LoadXml(&windows::core::HSTRING::from(xml)).unwrap();
        }
        assert_eq!(toast_action("snooze:1:300000", 1, 300_000), Some(Action::Snooze));
        assert_eq!(toast_action("dismiss:1:300000", 1, 300_000), Some(Action::Dismiss));
        for bad in ["", "snooze", "dismiss", "snooze:1", "snooze:2:300000", "snooze:1:300001", "delete:1:300000", "SNOOZE:1:300000", "snooze:1:300000 "] {
            assert_eq!(toast_action(bad, 1, 300_000), None, "{bad:?}");
        }
    }

    /// The v0.7 table, with every column it had.
    const V07: &str = "CREATE TABLE timers(id INTEGER PRIMARY KEY, label TEXT NOT NULL, due_at INTEGER NOT NULL, kind TEXT NOT NULL,
        created_at INTEGER NOT NULL, state TEXT NOT NULL DEFAULT 'active', left_ms INTEGER, notified INTEGER NOT NULL DEFAULT 0,
        notify_attempts INTEGER NOT NULL DEFAULT 0, notify_at INTEGER NOT NULL DEFAULT 0);";

    #[test]
    fn v07_rows_stay_one_shot_after_the_migration() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(V07).unwrap();
        c.execute_batch("INSERT INTO timers(label, due_at, kind, created_at) VALUES ('a', 1000, 'alarm', 0), ('t', 1000, 'timer', 0);").unwrap();
        migrate(&c).unwrap();
        migrate(&c).unwrap();
        restore_repeats(&c, 0, || panic!("nothing repeats")).unwrap();
        assert_eq!(fire_due_in(&c, 1000, || panic!("nothing repeats")).unwrap().0.len(), 2);
        assert_eq!(tray_counts(&c, 0).unwrap(), (0, 2));
    }

    #[test]
    fn a_series_survives_an_older_toolbelt() {
        for state in ["fired", "dismissed"] {
            let (c, z) = (database(), zone("UTC"));
            repeating(&c, dec(21, 7, 30), EVERY_DAY, 450);
            // What v0.7 does with this table: its own insert, firing and dismissal, blind to the new columns.
            c.execute("INSERT INTO timers(label, due_at, kind, created_at) VALUES ('old', ?1, 'alarm', 0)", [dec(30, 0, 0)]).unwrap();
            c.execute("UPDATE timers SET state = 'fired' WHERE state = 'active' AND due_at <= ?1", [dec(21, 7, 30)]).unwrap();
            c.execute("UPDATE timers SET state = ?1, notified = 1 WHERE state = 'fired'", [state]).unwrap();
            for _ in 0..2 { restore_repeats(&c, dec(23, 9, 0), || Ok(z)).unwrap(); }
            assert_eq!(waiting(&c).1, dec(24, 7, 30));
            assert_eq!(query(&c, "", []).unwrap().len(), 3, "added once");
        }
    }

    /// Clear before the series was handed over keeps the row it hangs on; the next Clear takes it.
    #[test]
    fn clear_never_ends_a_series() {
        for state in ["fired", "dismissed"] {
            let (c, z) = (database(), zone("UTC"));
            repeating(&c, dec(21, 7, 30), EVERY_DAY, 450);
            c.execute("INSERT INTO timers(label, due_at, kind, created_at) VALUES ('once', 0, 'alarm', 0)", []).unwrap();
            c.execute("UPDATE timers SET state = ?1, notified = 1", [state]).unwrap(); // by an older Toolbelt
            clear(&c).unwrap();
            assert_eq!(query(&c, "", []).unwrap().iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["wake"]);
            restore_repeats(&c, dec(23, 9, 0), || Ok(z)).unwrap();
            assert_eq!(waiting(&c).1, dec(24, 7, 30));
            clear(&c).unwrap();
            assert_eq!((query(&c, "", []).unwrap().len(), waiting(&c).1), (1, dec(24, 7, 30)));
        }
    }

    /// The database failing at startup must not end the series: tried again until it worked, then never again.
    #[test]
    fn restoring_repeats_is_retried_until_it_worked() {
        let (c, z) = (database(), zone("UTC"));
        repeating(&c, dec(21, 7, 30), EVERY_DAY, 450);
        c.execute("UPDATE timers SET state = 'fired', notified = 1", []).unwrap(); // by an older Toolbelt
        c.execute_batch("CREATE TEMP TRIGGER fail_next BEFORE INSERT ON timers BEGIN SELECT RAISE(FAIL, 'injected'); END;").unwrap();
        let mut done = false;
        for _ in 0..2 {
            assert!(restore_once(&c, &mut done, dec(21, 9, 0), || Ok(z)).is_err());
            assert!(!done);
        }
        c.execute_batch("DROP TRIGGER fail_next").unwrap();
        assert!(restore_once(&c, &mut done, dec(21, 9, 1), || Ok(z)).unwrap());
        assert_eq!(waiting(&c).1, dec(22, 7, 30));
        assert!(!restore_once(&c, &mut done, dec(21, 9, 2), || panic!("done already")).unwrap());
    }

    #[test]
    fn a_repeating_alarm_survives_a_restart() {
        let path = std::env::temp_dir().join(format!("toolbelt-repeat-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let z = zone("UTC");
        for (now, fires) in [(dec(21, 7, 0), 0), (dec(21, 7, 31), 1), (dec(21, 7, 32), 0), (dec(23, 9, 0), 1), (dec(23, 9, 1), 0)] {
            let c = Connection::open(&path).unwrap();
            migrate(&c).unwrap();
            if now == dec(21, 7, 0) { repeating(&c, dec(21, 7, 30), EVERY_DAY, 450); }
            restore_repeats(&c, now, || Ok(z)).unwrap();
            assert_eq!(fire(&c, now, &z).len(), fires);
            assert!(waiting(&c).1 > now);
        }
        std::fs::remove_file(&path).unwrap();
    }
}
