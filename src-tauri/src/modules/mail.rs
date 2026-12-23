//! Gmail verification codes (M3): read-only IMAP IDLE session, code extraction, auto-copy, toast.
//!
//! Secrets: the address and app password live in one fixed Windows Credential Manager entry (the
//! source of truth; config keeps the address for display) and, while connected, in the session
//! task's memory. Codes live only in memory and are wiped after 10 min. Nothing from the
//! mailbox (codes, senders, subjects, bodies, server text) is logged or put in an error message.
//! Read-only: INBOX is opened with EXAMINE and mail fetched with BODY.PEEK; no other mailbox command is sent.

mod extract;

use crate::AppState;
use async_imap::Session;
use futures_util::StreamExt;
use serde::Serialize;
use crate::modules::clipboard::PrivateWrite;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{mpsc, Arc, LazyLock, Mutex, Once};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio_native_tls::{native_tls, TlsStream};
use zeroize::{Zeroize, Zeroizing};

const HOST: &str = "imap.gmail.com";
/// The one Credential Manager entry: generic credential, target "gmail.Toolbelt", value "<address>\n<app password>".
const SERVICE: &str = "Toolbelt";
const USER: &str = "gmail";
const CODE_TTL_MS: i64 = 10 * 60_000;
const CODE_TTL: Duration = Duration::from_millis(CODE_TTL_MS as u64);
const MAX_MAIL_AGE_MS: i64 = 15 * 60_000;
const KEEP_CODES: usize = 10;
/// New mail is read in pages of this many messages; the cursor advances after each complete page.
const PAGE: usize = 10;
/// IDLE is ended and started again this often: the server must answer, so a connection that died silently is found (and
/// its mail read after reconnecting) well before that mail gets older than MAX_MAIL_AGE_MS.
const IDLE_REFRESH: Duration = Duration::from_secs(5 * 60);
/// Windows reports a network change several times in a row: act once it's been quiet this long, or after the cap.
const NET_QUIET: Duration = Duration::from_secs(2);
const NET_CAP: Duration = Duration::from_secs(10);
/// A network change never starts a connection sooner than this after the previous one (a flapping adapter).
const NET_GAP: Duration = Duration::from_secs(15);
/// Hard cap on every IMAP command: a silent connection is dropped and reopened with backoff.
const CMD_TIMEOUT: Duration = Duration::from_secs(30);
/// Partial body fetch; extraction stays linear in it (see extract::MAX_HITS / WORD_MAX).
const BODY_LIMIT: u32 = 262_144;
/// Commands never wait longer than this on the effects worker.
const WORKER_TIMEOUT: Duration = Duration::from_secs(10);
const WORKER_DOWN: &str = "Toolbelt's mail worker isn't responding. Restart Toolbelt.";
/// Expiry clear while the clipboard stays busy: retried after 2 s, 5 s, 15 s, then every 30 s for ~1 h, then every
/// `CLEAR_SLOW` seconds until it's cleared or a newer private write replaced it (MC5-01).
const CLEAR_DELAYS: [u64; 3] = [2, 5, 15];
const CLEAR_TRIES: u32 = 122;
const CLEAR_SLOW: u64 = 600;
const AUTH_ERROR: &str =
    "Gmail rejected the login. Check the address and use an app password (not your Google password).";

type Imap = Session<TlsStream<TcpStream>>;

#[derive(Serialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Conn {
    #[default]
    Off,
    Connecting,
    Connected,
    Error,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Code {
    code: String, // "" once expired
    sender: String,
    at: i64, // unix ms, when it was received (display + id)
    /// Monotonic: a wall-clock change can't keep a code alive.
    #[serde(skip)]
    deadline: Instant,
}

#[derive(Default)]
pub struct Inner {
    configured: bool,
    conn: Conn,
    error: String,
    codes: Vec<Code>, // newest first
    /// Bumped on every start/stop; a session task only touches state while its generation is current.
    /// Atomic and shared with the effects worker, which re-checks it without taking the lock.
    gen: Arc<AtomicU64>,
    /// Bumped when a mail_save starts and on forget: a save only commits if its ticket is still current.
    save_ticket: u64,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
    /// The pending save's login test, aborted by forget or a newer save.
    test: Option<tokio::task::AbortHandle>,
    /// New emails read this session (count only, for "is mail arriving?" diagnosis).
    read: u32,
}

/// State, plus the queue of the effects worker (clipboard, toast, tray: never run under the lock).
pub struct Mail(Mutex<Inner>, mpsc::Sender<Effect>);

/// Side effects, executed in order on one worker thread (`run_effects`).
pub enum Effect {
    /// Auto-copy + toast for a new code of session `gen`.
    Publish { gen: u64, code: Zeroizing<String>, sender: String, expires_ms: i64, deadline: Instant },
    /// Copy again from the UI (`mail_copy`), for session `gen`.
    Copy { gen: u64, code: Zeroizing<String>, deadline: Instant, reply: tokio::sync::oneshot::Sender<Result<(), String>> },
    /// Tray + UI refresh. No generation: it only reads the current state.
    Refresh,
    /// Expiry: clear the clipboard if it still holds this write (`attempt`: retries so far while busy).
    /// No generation: it only removes a code.
    Clear { nonce: PrivateWrite, attempt: u32 },
    /// Answered once every effect queued before it ran (forget/replace wait on it).
    Barrier(tokio::sync::oneshot::Sender<()>),
}

/// What the UI reads (flyout card, Mail page, Settings).
#[derive(Serialize, Debug, PartialEq)]
pub struct MailStatus {
    configured: bool,
    email: String,
    state: Conn,
    error_message: String,
    codes: Vec<Code>,
    read: u32,
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

// ---------- pure logic ----------

/// Wipes codes past their deadline (the entry stays, greyed, without its code). Returns the newest live one.
fn expire(codes: &mut [Code], now: Instant) -> Option<&Code> {
    for c in codes.iter_mut().filter(|c| now >= c.deadline) {
        c.code.zeroize();
    }
    codes.iter().find(|c| !c.code.is_empty())
}

fn status(inner: &mut Inner, email: &str, now: Instant) -> MailStatus {
    expire(&mut inner.codes, now);
    MailStatus {
        configured: inner.configured,
        email: email.into(),
        state: inner.conn,
        error_message: inner.error.clone(),
        codes: inner.codes.clone(),
        read: inner.read,
    }
}

fn add_code(codes: &mut Vec<Code>, code: Code) {
    codes.insert(0, code);
    for c in codes.iter_mut().skip(KEEP_CODES) {
        c.code.zeroize();
    }
    codes.truncate(KEEP_CODES);
}

/// MC-5: never contains the code, since Windows keeps toast payloads on disk.
fn toast_text(sender: &str, copied: bool) -> String {
    if copied {
        format!("Code from {sender} copied")
    } else {
        format!("Code from {sender} received. Open Toolbelt to copy it")
    }
}

/// Stops the session and wipes its codes (used before a new session and by forget).
fn reset(g: &mut Inner) {
    if let Some(t) = g.task.take() {
        t.abort();
    }
    g.gen.fetch_add(1, SeqCst);
    g.conn = Conn::Off;
    g.error.clear();
    g.read = 0;
    g.codes.iter_mut().for_each(|c| c.code.zeroize());
    g.codes.clear();
}

/// Issues this save's ticket and spawns + registers its login test in one step under the caller's lock,
/// so forget (or a newer save) always finds the test to abort and the ticket to outvote.
fn begin_save<T: Send + 'static>(
    g: &mut Inner,
    spawn: impl FnOnce() -> tauri::async_runtime::JoinHandle<T>,
) -> (u64, tauri::async_runtime::JoinHandle<T>) {
    if let Some(old) = g.test.take() {
        old.abort();
    }
    g.save_ticket += 1;
    let test = spawn();
    g.test = Some(test.inner().abort_handle());
    (g.save_ticket, test)
}

/// Forget: also aborts any mail_save still waiting on its login test.
fn forget_state(g: &mut Inner) {
    reset(g);
    if let Some(t) = g.test.take() {
        t.abort();
    }
    g.save_ticket += 1;
    g.configured = false;
}

/// The effects worker loop. A publication is dropped if its session was forgotten or replaced,
/// checked right before acting (atomic read, no lock). A panicking effect is logged and skipped.
fn run_effects(rx: mpsc::Receiver<Effect>, gen: &AtomicU64, mut act: impl FnMut(Effect)) {
    for e in rx {
        let stale = match &e {
            Effect::Publish { gen: g, .. } | Effect::Copy { gen: g, .. } => *g != gen.load(SeqCst),
            Effect::Barrier(_) | Effect::Refresh | Effect::Clear { .. } => false,
        };
        if let Effect::Barrier(reply) = e {
            let _ = reply.send(());
        } else if !stale && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| act(e))).is_err() {
            crate::logln!("mail: an effect panicked; worker continues");
        }
    }
}

/// Sends `e` to the worker and waits for its answer on `done`: an error, never a hang, if the worker
/// is gone or stuck.
async fn ask<T>(tx: &mpsc::Sender<Effect>, e: Effect, done: tokio::sync::oneshot::Receiver<T>) -> Result<T, String> {
    tx.send(e).map_err(|_| WORKER_DOWN.to_string())?;
    match tokio::time::timeout(WORKER_TIMEOUT, done).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(_)) => Err("This code is no longer available".into()), // dropped: stale, or the effect panicked
        Err(_) => Err(WORKER_DOWN.into()),
    }
}

/// Returns once every effect queued so far ran: with the generation already bumped, nothing of the
/// old session can copy or toast after this.
async fn barrier(tx: &mpsc::Sender<Effect>) -> Result<(), String> {
    let (reply, done) = tokio::sync::oneshot::channel();
    ask(tx, Effect::Barrier(reply), done).await.map_err(|_| WORKER_DOWN.to_string())
}

/// Next try of an expiry clear: only while the clipboard couldn't be opened; never given up (slowly after ~1 h).
/// Ok(_) = cleared, or our marker is gone (the user copied something else): done.
fn clear_retry(r: &Result<bool, String>, attempt: u32) -> Option<Duration> {
    let secs = if attempt < CLEAR_TRIES { *CLEAR_DELAYS.get(attempt as usize).unwrap_or(&30) } else { CLEAR_SLOW };
    r.is_err().then(|| Duration::from_secs(secs))
}

/// M3-09: account changes only come from the Settings page of the main window, never the flyout.
/// An isolated test instance refuses them before any network or Credential Manager access.
fn settings_only(label: &str) -> Result<(), String> {
    if crate::config::isolated() {
        return Err(ISOLATED.into());
    }
    if label == "main" { Ok(()) } else { Err("Not allowed from this window".into()) }
}

/// Green "code from X" while a code is live.
fn tray_status(live: Option<&Code>) -> (Option<crate::Level>, String) {
    match live {
        Some(c) => (Some(crate::Level::Green), format!("code from {}", c.sender)),
        None => (None, String::new()),
    }
}

/// Where to resume after (re)connecting: our last position if the mailbox is unchanged (same
/// UIDVALIDITY), else the server's UIDNEXT, so only mail arriving from now on is read.
fn baseline(prev: Option<(u32, u32)>, validity: u32, uid_next: u32) -> (u32, u32) {
    match prev {
        Some((v, next)) if v == validity => (v, next),
        _ => (validity, uid_next),
    }
}

/// Built while streaming a `UID FETCH next:* (UID INTERNALDATE)` answer: the UIDs to read (≥ `next`,
/// arrived in the last 15 min; one u32 each, read page by page) and the cursor past every UID seen.
struct Batch {
    floor: u32,
    next: u32,
    uids: Vec<u32>,
}

impl Batch {
    fn new(next: u32) -> Self {
        Batch { floor: next, next, uids: vec![] }
    }

    fn add(&mut self, uid: u32, date: Option<i64>, now: i64) {
        // "n:*" also returns the newest message when every UID is below n.
        if uid < self.floor {
            return;
        }
        self.next = self.next.max(uid.saturating_add(1));
        if date.is_none_or(|d| fresh(d, now)) {
            self.uids.push(uid);
        }
    }

    /// (UIDs to read, ascending; cursor once they were all read)
    fn finish(mut self) -> (Vec<u32>, u32) {
        self.uids.sort_unstable();
        self.uids.dedup();
        (self.uids, self.next)
    }
}

/// R2-07: pages of at most PAGE UIDs (ascending), each with the cursor to store once it was fully
/// read. Nothing fresh is ever skipped; a failed page is read again after reconnecting.
fn pages(uids: &[u32], batch_next: u32) -> impl Iterator<Item = (&[u32], u32)> {
    let n = uids.chunks(PAGE).len();
    uids.chunks(PAGE).enumerate().map(move |(i, p)| (p, if i + 1 == n { batch_next } else { p[p.len() - 1] + 1 }))
}

/// Moves the cursor past a batch only once every requested body arrived. async-imap 0.12 ends a
/// FETCH stream on a tagged NO/BAD without an error, so a short answer is a failure: the batch is
/// read again after reconnecting instead of being skipped for good.
fn advance(next: &mut u32, batch_next: u32, wanted: &[u32], got: &[u32]) -> bool {
    let complete = wanted.iter().all(|u| got.contains(u));
    if complete {
        *next = batch_next;
    }
    complete
}

fn fresh(t: i64, now: i64) -> bool {
    (now - t).abs() <= MAX_MAIL_AGE_MS
}

/// Parses a raw (possibly truncated) message: (code, sender) if it's a fresh mail carrying a code.
fn code_from_message(raw: &[u8], now: i64) -> Option<(String, String)> {
    let m = mail_parser::MessageParser::default().parse(raw)?;
    if m.date().is_some_and(|d| !fresh(d.to_timestamp() * 1000, now)) {
        return None;
    }
    let code = extract::extract(m.subject().unwrap_or(""), &m.body_text(0).unwrap_or_default())?;
    let from = m.from().and_then(|a| a.first());
    let sender = safe_sender(from.and_then(|a| a.name()), from.and_then(|a| a.address()), &code);
    Some((code, sender))
}

/// R2-02: the display name can quote the code ("Your code 482913 <x@y>"), and the sender shows in
/// the toast, the tray and expired rows. Invisible chars are dropped and the code masked in any case
/// or spacing ("482 913", "482-913"); a label still holding any digit (any script) falls back to the
/// domain, then to a fixed text.
fn safe_sender(name: Option<&str>, addr: Option<&str>, code: &str) -> String {
    let domain = addr.and_then(|a| a.rsplit_once('@')).map(|(_, d)| d);
    [name.map(clean).filter(|n| !n.is_empty()).or(addr.map(clean)), domain.map(clean)]
        .into_iter()
        .flatten()
        .map(|s| redact(&s, code))
        .find(|s| !s.is_empty() && !s.chars().any(char::is_numeric))
        .map(|s| s.chars().take(60).collect())
        .unwrap_or_else(|| "Unknown sender".into())
}

/// Drops control and format (Unicode Cf: zero-width, bidi, soft hyphen...) chars, collapses whitespace.
fn clean(s: &str) -> String {
    let format = |c: char| {
        matches!(c, '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{890}'..='\u{891}' | '\u{8e2}'
            | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}'
            | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}')
    };
    s.chars().filter(|&c| c.is_whitespace() || !(c.is_control() || format(c))).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `label` with every occurrence of `code` replaced by "•••": case-insensitive, up to two spaces or
/// dashes allowed between its characters.
fn redact(label: &str, code: &str) -> String {
    let (l, code): (Vec<char>, Vec<char>) = (label.chars().collect(), code.chars().collect());
    let match_at = |mut i: usize| -> Option<usize> {
        for (k, c) in code.iter().enumerate() {
            let mut gap = 0;
            while k > 0 && gap < 2 && l.get(i).is_some_and(|&x| x.is_whitespace() || x == '-') {
                i += 1;
                gap += 1;
            }
            if !l.get(i)?.eq_ignore_ascii_case(c) {
                return None;
            }
            i += 1;
        }
        Some(i)
    };
    let (mut out, mut i) = (String::new(), 0);
    while i < l.len() {
        if let Some(end) = match_at(i).filter(|_| !code.is_empty()) {
            out.push_str("•••");
            i = end;
        } else {
            out.push(l[i]);
            i += 1;
        }
    }
    out
}

fn validate(email: &str, password: &str) -> Result<(), String> {
    let email_ok = email.len() <= 254
        && email.split_once('@').is_some_and(|(u, d)| !u.is_empty() && d.contains('.'))
        && !email.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '\\');
    if !email_ok {
        return Err("Enter a valid Gmail address".into());
    }
    if password.is_empty() || password.len() > 64 || password.chars().any(char::is_control) {
        return Err("Enter the 16-letter app password".into());
    }
    Ok(())
}

// ---------- state ----------

/// Queues a tray + UI refresh on the effects worker.
fn refresh(app: &AppHandle) {
    let _ = app.state::<Mail>().1.send(Effect::Refresh);
}

/// Returns false if this session generation is stale (forgotten or replaced).
fn set_conn(app: &AppHandle, gen: u64, conn: Conn, error: &str) -> bool {
    {
        let m = app.state::<Mail>();
        let mut g = m.0.lock().unwrap();
        if g.gen.load(SeqCst) != gen {
            return false;
        }
        g.conn = conn;
        g.error = error.into();
    }
    let _ = app.emit("mail-changed", ());
    true
}

fn note_read(app: &AppHandle, gen: u64, n: u32) {
    {
        let m = app.state::<Mail>();
        let mut g = m.0.lock().unwrap();
        if g.gen.load(SeqCst) != gen {
            return;
        }
        g.read += n;
    }
    let _ = app.emit("mail-changed", ());
}

/// (Re)starts the session task; any previous one is aborted (its connection dropped, its codes wiped).
fn start(app: &AppHandle, g: &mut Inner, email: String, password: Zeroizing<String>) {
    std::thread::spawn(watch_network); // first call only; off the caller's thread (it holds the mail lock)
    reset(g);
    g.configured = true;
    g.conn = Conn::Connecting;
    g.task = Some(tauri::async_runtime::spawn(run(app.clone(), g.gen.load(SeqCst), email, password)));
}

/// Runs one effect on the worker thread: clipboard and WinRT calls happen here, never under the lock.
/// `cur` is the live generation: a session forgotten mid-effect stops before each clipboard attempt
/// and before the toast.
fn act(app: &AppHandle, cur: &AtomicU64, e: Effect) {
    match e {
        Effect::Publish { gen, code, sender, expires_ms, deadline } => {
            let live = || copy_is_live(deadline, Instant::now(), cur.load(SeqCst) == gen);
            let copied = copy_private(app, &code, deadline, &live);
            if let Err(e) = &copied {
                crate::logln!("mail: auto-copy failed: {e}");
            }
            if !live() {
                return;
            }
            if let Err(e) = toast(app, &sender, copied.is_ok(), expires_ms) {
                crate::logln!("mail: toast failed: {e}");
            }
        }
        Effect::Copy { gen, code, deadline, reply } => {
            let _ = reply.send(copy_private(app, &code, deadline, &|| cur.load(SeqCst) == gen));
        }
        Effect::Refresh => {
            let (level, note) = {
                let m = app.state::<Mail>();
                let mut g = m.0.lock().unwrap();
                tray_status(expire(&mut g.codes, Instant::now()))
            };
            crate::set_status(app, "mail", level, &note);
            let _ = app.emit("mail-changed", ());
        }
        Effect::Clear { nonce, attempt } => {
            if crate::modules::clipboard::superseded(&nonce) {
                return; // a newer code replaced this write; its own expiry clears it
            }
            let r = crate::modules::clipboard::clear_if_ours(&nonce);
            if let Some(d) = clear_retry(&r, attempt) {
                if attempt == CLEAR_TRIES {
                    crate::logln!("mail: the clipboard stayed busy for an hour, still trying to clear the code every 10 min");
                }
                later(app, Instant::now() + d, Effect::Clear { nonce, attempt: attempt.saturating_add(1) });
            }
        }
        Effect::Barrier(_) => {} // answered by run_effects
    }
}

/// Queues `e` on the worker at `at`.
fn later(app: &AppHandle, at: Instant, e: Effect) {
    let tx = app.state::<Mail>().1.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep_until(at.into()).await;
        let _ = tx.send(e);
    });
}

/// MC-5: copies out of clipboard history; at `deadline` the clipboard is cleared if it still holds this write.
fn copy_private(app: &AppHandle, code: &str, deadline: Instant, live: &dyn Fn() -> bool) -> Result<(), String> {
    let nonce = crate::modules::clipboard::write_private(code, &|| copy_is_live(deadline, Instant::now(), live()))?;
    later(app, deadline, Effect::Clear { nonce, attempt: 0 });
    Ok(())
}

fn copy_is_live(deadline: Instant, now: Instant, session_live: bool) -> bool {
    session_live && now < deadline
}

#[test]
fn queued_copies_recheck_the_deadline_and_session() {
    let now = Instant::now();
    assert!(copy_is_live(now + Duration::from_secs(1), now, true));
    assert!(!copy_is_live(now, now, true));
    assert!(!copy_is_live(now, now + Duration::from_secs(1), true));
    assert!(!copy_is_live(now + Duration::from_secs(1), now, false));
}

fn on_code(app: &AppHandle, gen: u64, code: String, sender: String) {
    let deadline = Instant::now() + CODE_TTL;
    let m = app.state::<Mail>();
    let at = {
        let mut g = m.0.lock().unwrap();
        // A forgotten or replaced session can't store; the worker re-checks before copying/toasting.
        if g.gen.load(SeqCst) != gen {
            return;
        }
        // Unique per entry: the UI keys rows and mail_copy finds codes by it.
        let at = now_ms().max(g.codes.first().map_or(0, |c| c.at + 1));
        add_code(&mut g.codes, Code { code: code.clone(), sender: sender.clone(), at, deadline });
        at
    };
    let _ = m.1.send(Effect::Publish { gen, code: Zeroizing::new(code), sender, expires_ms: at + CODE_TTL_MS, deadline });
    refresh(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep_until((deadline + Duration::from_millis(500)).into()).await;
        refresh(&app);
    });
}

fn toast(app: &AppHandle, sender: &str, copied: bool, expires_ms: i64) -> windows::core::Result<()> {
    use crate::modules::timers::{show_toast, xml_escape};
    let xml = format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text></binding></visual><audio src="ms-winsoundevent:Notification.Default"/></toast>"#,
        xml_escape(&toast_text(sender, copied))
    );
    show_toast(app, &xml, Some(expires_ms))
}

fn entry() -> keyring::Result<keyring::Entry> {
    entry_unless(crate::config::isolated())
}

/// The entry belongs to the Windows user, not to a data folder: an isolated test instance never gets it.
fn entry_unless(isolated: bool) -> keyring::Result<keyring::Entry> {
    if isolated {
        return Err(keyring::Error::NoStorageAccess(ISOLATED.into()));
    }
    keyring::Entry::new(SERVICE, USER)
}

const ISOLATED: &str = "Gmail is off in an isolated test instance (TOOLBELT_DATA_DIR)";

/// Startup reads the credential only for an enabled module, and never in an isolated test instance.
/// A module enabled later is started by the next launch (module changes apply after restart).
fn reads_credential(enabled: bool, isolated: bool) -> bool {
    enabled && !isolated
}

/// The entry's value. `validate` already rejects line breaks in both parts.
fn pack(email: &str, pw: &str) -> Zeroizing<String> {
    Zeroizing::new(format!("{email}\n{pw}"))
}

fn unpack(v: &str) -> Option<(String, Zeroizing<String>)> {
    let (email, pw) = v.split_once('\n')?;
    validate(email, pw).ok()?;
    Some((email.into(), Zeroizing::new(pw.into())))
}

/// Writes (or overwrites) the one entry: replacing an account leaves nothing behind.
fn store(email: &str, pw: &str) -> Result<(), String> {
    entry().and_then(|e| e.set_password(&pack(email, pw))).map_err(|e| format!("Couldn't save to Credential Manager: {e}"))
}

/// Ok(None) if nothing is stored.
fn load() -> Result<Option<(String, Zeroizing<String>)>, String> {
    match entry().and_then(|e| e.get_password()) {
        Ok(v) => {
            let v = Zeroizing::new(v);
            unpack(&v).map(Some).ok_or_else(|| "The stored Gmail credential is unreadable. Forget it and save again.".into())
        }
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("Can't read the app password from Credential Manager: {e}")),
    }
}

/// "No entry" counts as deleted; any other failure is reported, never swallowed.
fn delete_result(r: keyring::Result<()>) -> Result<(), String> {
    match r {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("Couldn't delete the app password from Credential Manager: {e}")),
    }
}

/// Deletes the one entry, whatever address the config shows.
fn delete() -> Result<(), String> {
    delete_result(entry().and_then(|e| e.delete_credential()))
}

/// `save`: `config::save` for the user's own change, `config::save_auto` for the startup sync.
fn set_address(app: &AppHandle, email: &str, save: fn(&crate::config::Config) -> Result<(), String>) -> Result<(), String> {
    let st = app.state::<AppState>();
    let mut c = st.config.lock().unwrap();
    let mut new = c.clone();
    new.mail_address = email.into();
    save(&new)?;
    *c = new;
    Ok(())
}

// ---------- IMAP session ----------

enum Fail {
    Auth,
    Other(String),
}

/// Never shows server text or parse details (they can quote mail content).
fn other(e: async_imap::error::Error) -> Fail {
    use async_imap::error::Error::*;
    Fail::Other(match e {
        Io(e) => format!("Connection error: {}", e.kind()),
        ConnectionLost => "Connection lost".into(),
        No(_) | Bad(_) => "Gmail refused a command".into(),
        _ => "Unexpected response from Gmail".into(),
    })
}

/// TLS on 993 with the default connector: certificate chain and host name are verified (SChannel,
/// Windows trust store). No plaintext or STARTTLS path exists.
// shortcut: async-imap 0.12 builds non-zeroized copies of the password for LOGIN (R2-08); upgrade if a version zeroizes them.
async fn login(email: &str, password: &str) -> Result<Imap, Fail> {
    let connect = async {
        let tcp = TcpStream::connect((HOST, 993)).await.map_err(|e| Fail::Other(format!("Can't reach {HOST}: {e}")))?;
        let tls = native_tls::TlsConnector::new().map_err(|e| Fail::Other(format!("TLS error: {e}")))?;
        let stream = tokio_native_tls::TlsConnector::from(tls)
            .connect(HOST, tcp)
            .await
            .map_err(|e| Fail::Other(format!("TLS error: {e}")))?;
        let mut client = async_imap::Client::new(stream);
        client.read_response().await.ok().flatten().ok_or_else(|| Fail::Other("No greeting from Gmail".into()))?;
        client.login(email, password).await.map_err(|(e, _)| match e {
            async_imap::error::Error::No(_) | async_imap::error::Error::Bad(_) => Fail::Auth,
            e => other(e),
        })
    };
    tokio::time::timeout(Duration::from_secs(30), connect)
        .await
        .unwrap_or_else(|_| Err(Fail::Other("Timed out connecting to Gmail".into())))
}

/// Resolves after the machine resumed from sleep (or the clock jumped): the connection is likely dead.
async fn resumed() {
    loop {
        let before = SystemTime::now();
        tokio::time::sleep(Duration::from_secs(60)).await;
        if SystemTime::now().duration_since(before).unwrap_or_default() > Duration::from_secs(90) {
            return;
        }
    }
}

/// When the first network change not yet acted on came (None: nothing new); every change notifies. Only one session task
/// runs at a time (`start` aborts the previous one), so one "acted on" is enough.
type Net = watch::Sender<Option<Instant>>;
/// Windows' network changes (adapter, address, internet access).
static NETWORK: LazyLock<Net> = LazyLock::new(|| Net::new(None));

fn note_change(net: &Net) {
    net.send_modify(|first| { first.get_or_insert_with(Instant::now); });
}

fn acted_on(net: &Net) {
    net.send_if_modified(|first| {
        *first = None;
        false
    });
}

/// Subscribes once, for the life of the process. Without it a dead connection is still found by IDLE_REFRESH.
fn watch_network() {
    use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let handler = NetworkStatusChangedEventHandler::new(|_| {
            note_change(&NETWORK);
            Ok(())
        });
        if let Err(e) = NetworkInformation::NetworkStatusChanged(&handler) {
            crate::logln!("mail: can't watch network changes: {}", e.code());
        }
    });
}

/// Resolves after a network change, once it settled (`quiet` without another one, at most `cap` after the first) and not
/// before `earliest`. The change counts as acted on only then, so dropping this future (new mail came first) neither loses
/// it nor starts its `cap` again.
async fn network_changed(net: &Net, earliest: Instant, quiet: Duration, cap: Duration) {
    let mut next = net.subscribe();
    let Some(first) = next.wait_for(Option::is_some).await.ok().and_then(|first| *first) else {
        return std::future::pending().await;
    };
    let cap = first + cap;
    while Instant::now() < cap && matches!(tokio::time::timeout_at((Instant::now() + quiet).min(cap).into(), next.changed()).await, Ok(Ok(()))) {}
    tokio::time::sleep_until(earliest.into()).await;
    acted_on(net);
}

/// After a fetch, with new mail (`more`) or not. Mail that never pauses skips the IDLE wait, where a network change is
/// looked at: one whose `cap` has passed (and `earliest`) ends the session here, and counts as acted on.
#[derive(Debug, PartialEq)]
enum Next {
    Reconnect,
    Fetch,
    Idle,
}

fn after_fetch(net: &Net, earliest: Instant, cap: Duration, more: bool) -> Next {
    let now = Instant::now();
    let first = *net.borrow();
    if first.is_some_and(|first| now >= (first + cap).max(earliest)) {
        acted_on(net);
        return Next::Reconnect;
    }
    if more { Next::Fetch } else { Next::Idle }
}

/// The wait before the next connection: `backoff`, cut short by a network change (see `network_changed`).
async fn wait_retry(net: &Net, backoff: Duration, earliest: Instant, quiet: Duration, cap: Duration) {
    tokio::select! {
        _ = tokio::time::sleep(backoff) => {}
        _ = network_changed(net, earliest, quiet, cap) => {}
    }
}

/// Runs one IMAP exchange under CMD_TIMEOUT (or `d`): a silent server ends the session.
async fn within<T>(d: Duration, f: impl Future<Output = Result<T, Fail>>) -> Result<T, Fail> {
    tokio::time::timeout(d, f).await.unwrap_or_else(|_| Err(Fail::Other("Gmail stopped responding".into())))
}

/// New mail since `next`, read page by page: `on_found(code, sender)` for each one carrying a code,
/// oldest first. `next` moves past each page only once all of it was read.
/// Returns how many new emails were read.
async fn fetch_new(s: &mut Imap, next: &mut u32, mut on_found: impl FnMut(String, String)) -> Result<u32, Fail> {
    let now = now_ms();
    let floor = *next;
    // shortcut: async-imap 0.12 ends a FETCH stream on a tagged NO/BAD without surfacing it (R2-06), so a rare
    // server NO here could advance the cursor past unread mail; upgrade when async-imap reports tagged errors.
    let (uids, batch_next) = within(CMD_TIMEOUT, async {
        let mut batch = Batch::new(floor);
        let mut st = s.uid_fetch(format!("{floor}:*"), "(UID INTERNALDATE)").await.map_err(other)?;
        while let Some(f) = st.next().await {
            let f = f.map_err(other)?;
            if let Some(uid) = f.uid {
                batch.add(uid, f.internal_date().map(|d| d.timestamp_millis()), now);
            }
        }
        Ok(batch.finish())
    })
    .await?;
    if uids.is_empty() {
        *next = batch_next;
        return Ok(0);
    }
    let mut read = 0;
    for (page, page_next) in pages(&uids, batch_next) {
        let set = page.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        let (got, mut found) = within(CMD_TIMEOUT, async {
            let (mut got, mut found) = (vec![], vec![]);
            let mut st = s.uid_fetch(set, format!("(UID BODY.PEEK[]<0.{BODY_LIMIT}>)")).await.map_err(other)?;
            while let Some(f) = st.next().await {
                let f = f.map_err(other)?;
                let (Some(uid), Some(raw)) = (f.uid, f.body()) else { continue };
                got.push(uid);
                // A message that doesn't parse or has no code is simply skipped.
                if let Some((code, sender)) = code_from_message(raw, now) {
                    found.push((uid, code, sender));
                }
            }
            Ok((got, found))
        })
        .await?;
        if !advance(next, page_next, page, &got) {
            return Err(Fail::Other("Gmail returned an incomplete answer".into()));
        }
        read += got.len() as u32;
        found.sort_by_key(|f| f.0);
        for (_, code, sender) in found {
            on_found(code, sender);
        }
    }
    Ok(read)
}

/// Why a session that didn't fail ended: its connection is likely dead.
enum Ended {
    Resumed,
    NetworkChanged,
}

/// One connection: EXAMINE INBOX, then fetch new mail / IDLE until an error, a resume from sleep or a network change.
async fn session(app: &AppHandle, gen: u64, email: &str, password: &str, cursor: &mut Option<(u32, u32)>) -> Result<Ended, Fail> {
    let earliest = Instant::now() + NET_GAP;
    let mut s = login(email, password).await?;
    let mb = within(CMD_TIMEOUT, async { s.examine("INBOX").await.map_err(other) }).await?;
    let (Some(validity), Some(uid_next)) = (mb.uid_validity, mb.uid_next) else {
        return Err(Fail::Other("Gmail did not report UIDNEXT".into()));
    };
    let (validity, mut next) = baseline(*cursor, validity, uid_next);
    *cursor = Some((validity, next));
    set_conn(app, gen, Conn::Connected, "");
    let rx = s.unsolicited_responses.clone();
    // Drains queued unsolicited responses; true if new mail (EXISTS) was announced.
    let new_mail = || {
        let mut more = false;
        while let Ok(r) = rx.try_recv() {
            more |= matches!(r, async_imap::types::UnsolicitedResponse::Exists(_));
        }
        more
    };
    loop {
        let r = fetch_new(&mut s, &mut next, |code, sender| on_code(app, gen, code, sender)).await;
        // Kept even on error: pages already published aren't read (and copied) twice after reconnecting.
        *cursor = Some((validity, next));
        let n = r?;
        if n > 0 {
            note_read(app, gen, n);
        }
        // Mail that arrived during the fetch shows up as an unsolicited EXISTS: fetch again before idling.
        match after_fetch(&NETWORK, earliest, NET_CAP, new_mail()) {
            Next::Reconnect => return Ok(Ended::NetworkChanged),
            Next::Fetch => continue,
            Next::Idle => {}
        }
        let mut idle = s.idle();
        within(CMD_TIMEOUT, async { idle.init().await.map_err(other) }).await?;
        // An EXISTS read while IDLE was starting is queued, not returned by wait(): don't sleep on it.
        if !new_mail() {
            let (wait, _stop) = idle.wait_with_timeout(IDLE_REFRESH);
            tokio::select! {
                r = within(IDLE_REFRESH + Duration::from_secs(60), async { wait.await.map_err(other) }) => { r?; }
                _ = resumed() => return Ok(Ended::Resumed),
                _ = network_changed(&NETWORK, earliest, NET_QUIET, NET_CAP) => return Ok(Ended::NetworkChanged),
            }
        }
        s = within(CMD_TIMEOUT, async { idle.done().await.map_err(other) }).await?;
    }
}

async fn run(app: AppHandle, gen: u64, email: String, password: Zeroizing<String>) {
    let mut cursor = None;
    let mut backoff = 5;
    acted_on(&NETWORK); // changes before the first connection
    loop {
        let t0 = Instant::now();
        let r = session(&app, gen, &email, &password, &mut cursor).await;
        if t0.elapsed() > Duration::from_secs(120) {
            backoff = 5; // the connection was healthy for a while
        }
        let msg = match r {
            // At once: NET_GAP already spaces these out, and a failure of the new connection backs off as usual.
            Ok(Ended::NetworkChanged) => {
                if !set_conn(&app, gen, Conn::Connecting, "") {
                    return;
                }
                continue;
            }
            Ok(Ended::Resumed) => "Reconnecting after sleep".to_string(),
            // Retrying a rejected password could get the account locked: stop until the user saves again.
            Err(Fail::Auth) => {
                set_conn(&app, gen, Conn::Error, AUTH_ERROR);
                return;
            }
            Err(Fail::Other(m)) => format!("{m} (retrying in {})", if backoff < 60 { format!("{backoff} s") } else { format!("{} min", backoff / 60) }),
        };
        if !set_conn(&app, gen, Conn::Error, &msg) {
            return;
        }
        wait_retry(&NETWORK, Duration::from_secs(backoff), t0 + NET_GAP, NET_QUIET, NET_CAP).await;
        backoff = (backoff * 2).min(300);
        if !set_conn(&app, gen, Conn::Connecting, "") {
            return;
        }
    }
}

// ---------- setup + commands ----------

pub fn setup(app: &AppHandle) {
    let (tx, rx) = mpsc::channel();
    let inner = Inner::default();
    let gen = inner.gen.clone();
    app.manage(Mail(Mutex::new(inner), tx));
    let worker = app.clone();
    let cur = gen.clone();
    std::thread::spawn(move || run_effects(rx, &gen, |e| act(&worker, &cur, e)));
    let (enabled, shown) = {
        let st = app.state::<AppState>();
        let c = st.config.lock().unwrap();
        (c.enabled("mail"), c.mail_address.clone())
    };
    if !reads_credential(enabled, crate::config::isolated()) {
        // Credential Manager isn't read: the config address (display only) says whether an account is set up.
        app.state::<Mail>().0.lock().unwrap().configured = !shown.is_empty();
        return;
    }
    // The credential is the source of truth; the config address only follows it for display.
    let stored = load();
    let email = match &stored {
        Ok(Some((email, _))) => email.as_str(),
        Ok(None) => "",
        Err(_) => &shown,
    };
    if email != shown {
        if let Err(e) = set_address(app, email, crate::config::save_auto) {
            crate::logln!("mail: couldn't update the address in the config: {e}");
        }
    }
    let m = app.state::<Mail>();
    let mut g = m.0.lock().unwrap();
    match stored {
        Ok(Some((email, pw))) => start(app, &mut g, email, pw),
        Ok(None) => {}
        Err(e) => {
            g.conn = Conn::Error;
            g.error = e;
        }
    }
}

#[tauri::command]
pub fn mail_status(app: AppHandle, mail: State<Mail>) -> MailStatus {
    let email = app.state::<AppState>().config.lock().unwrap().mail_address.clone();
    status(&mut mail.0.lock().unwrap(), &email, Instant::now())
}

/// Copies a live code again (the `at` of its entry), with the same history exclusion and expiry as the
/// auto-copy. Async: the clipboard work runs on the effects worker, not on a command thread.
#[tauri::command]
pub async fn mail_copy(app: AppHandle, at: i64) -> Result<(), String> {
    let (reply, done) = tokio::sync::oneshot::channel();
    let (e, tx) = {
        let m = app.state::<Mail>();
        let mut g = m.0.lock().unwrap();
        expire(&mut g.codes, Instant::now());
        let (code, deadline) = g
            .codes
            .iter()
            .find(|c| c.at == at && !c.code.is_empty())
            .map(|c| (Zeroizing::new(c.code.clone()), c.deadline))
            .ok_or("This code has expired")?;
        (Effect::Copy { gen: g.gen.load(SeqCst), code, deadline, reply }, m.1.clone())
    };
    // Dropped unanswered if the account was forgotten or replaced meanwhile.
    ask(&tx, e, done).await?
}

/// Overwrites the one credential entry, then switches the session, then shows the new address: a
/// failed write keeps the previous setup untouched; there is never a second entry to clean up.
fn commit(app: &AppHandle, g: &mut Inner, email: &str, pw: Zeroizing<String>) -> Result<(), String> {
    store(email, &pw)?;
    if app.state::<AppState>().config.lock().unwrap().enabled("mail") {
        start(app, g, email.into(), pw);
    } else {
        reset(g);
        g.configured = true;
    }
    // Display only: on failure the credential still wins at next start.
    set_address(app, email, crate::config::save).map_err(|e| format!("Saved, but the settings file wasn't updated: {e}"))
}

async fn test_login(email: String, pw: Zeroizing<String>) -> Result<(), String> {
    let mut s = login(&email, &pw).await.map_err(|f| match f {
        Fail::Auth => AUTH_ERROR.to_string(),
        Fail::Other(m) => m,
    })?;
    let _ = tokio::time::timeout(CMD_TIMEOUT, s.logout()).await;
    Ok(())
}

const CANCELLED: &str = "Cancelled: the account was changed meanwhile";

/// Tests the login first; only a working app password is stored (Credential Manager only).
#[tauri::command]
pub async fn mail_save(app: AppHandle, window: tauri::Window, email: String, password: String) -> Result<(), String> {
    let mut password = password;
    // Google shows app passwords in groups of four ("abcd efgh ijkl mnop").
    let pw = Zeroizing::new(password.chars().filter(|c| !c.is_whitespace()).collect::<String>());
    password.zeroize();
    settings_only(window.label())?;
    let email = email.trim().to_string();
    validate(&email, &pw)?;
    // Its own task, so forget (or a newer save) can abort it, not just outvote it.
    let (ticket, test) = begin_save(&mut app.state::<Mail>().0.lock().unwrap(), || {
        tauri::async_runtime::spawn(test_login(email.clone(), pw.clone()))
    });
    test.await.map_err(|_| CANCELLED.to_string())??;
    let (committed, tx) = {
        let m = app.state::<Mail>();
        let mut g = m.0.lock().unwrap();
        // Forget (or a newer save) ran while the login was tested: this save must not resurrect anything.
        if g.save_ticket != ticket {
            return Err(CANCELLED.into());
        }
        g.test = None;
        (commit(&app, &mut g, &email, pw), m.1.clone())
    };
    // The previous session's queued copies/toasts are gone once this returns.
    let drained = barrier(&tx).await;
    refresh(&app);
    committed.and(drained)
}

/// Deletes the stored credential, stops the session, wipes its codes and aborts a pending save; returns
/// once nothing of the old session can still copy or toast.
#[tauri::command]
pub async fn mail_forget(app: AppHandle, window: tauri::Window) -> Result<(), String> {
    settings_only(window.label())?;
    let (r, tx) = {
        let m = app.state::<Mail>();
        let mut g = m.0.lock().unwrap();
        forget_state(&mut g);
        // Under the mail lock, so a save can't commit in between. The address is only cleared once the
        // credential is gone: Forget can be retried.
        (delete().and_then(|_| set_address(&app, "", crate::config::save)), m.1.clone())
    };
    let drained = barrier(&tx).await;
    refresh(&app);
    r.and(drained)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MIN: i64 = 60_000;

    /// A code received `at` ms after `t0` (its deadline is monotonic, 10 min later).
    fn code(c: &str, at: i64, t0: Instant) -> Code {
        Code { code: c.into(), sender: "Google".into(), at, deadline: t0 + Duration::from_millis(at as u64) + CODE_TTL }
    }

    fn after(t0: Instant, ms: i64) -> Instant {
        t0 + Duration::from_millis(ms as u64)
    }

    #[test]
    fn baseline_new_mail_only() {
        assert_eq!(baseline(None, 7, 500), (7, 500), "first connect: start at UIDNEXT");
        assert_eq!(baseline(Some((7, 480)), 7, 500), (7, 480), "reconnect: continue where we were");
        assert_eq!(baseline(Some((7, 480)), 8, 20), (8, 20), "mailbox recreated: restart at UIDNEXT");
    }

    fn pick(metas: &[(u32, Option<i64>)], next: u32, now: i64) -> (Vec<u32>, u32) {
        let mut b = Batch::new(next);
        metas.iter().for_each(|&(uid, d)| b.add(uid, d, now));
        b.finish()
    }

    #[test]
    fn batch_skips_old_and_advances() {
        let now = 100 * MIN;
        // Gmail answers "500:*" with the newest message (499) when nothing is new.
        assert_eq!(pick(&[(499, Some(now))], 500, now), (vec![], 500));
        let metas = [(500, Some(now)), (501, Some(now - 20 * MIN)), (502, None), (503, Some(now - MIN))];
        assert_eq!(pick(&metas, 500, now), (vec![500, 502, 503], 504), "501 is older than 15 min; every seen UID is consumed");
        assert_eq!(pick(&metas, 504, now), (vec![], 504), "nothing read twice");
        // R2-07: nothing fresh is dropped, whatever the order or duplicates.
        let burst: Vec<_> = (600..630).rev().chain(600..630).map(|u| (u, Some(now))).collect();
        assert_eq!(pick(&burst, 504, now), ((600..630).collect::<Vec<_>>(), 630), "all 30, once each");
    }

    /// R2-07: 25 fresh UIDs are read in pages of 10; the cursor advances per complete page.
    #[test]
    fn pages_read_every_fresh_uid() {
        let uids: Vec<u32> = (600..625).collect();
        let ps: Vec<_> = pages(&uids, 630).collect();
        assert_eq!(ps.iter().map(|(p, n)| (p.len(), *n)).collect::<Vec<_>>(), [(10, 610), (10, 620), (5, 630)]);
        let mut next = 600;
        let mut read = vec![];
        for (page, page_next) in pages(&uids, 630) {
            assert!(advance(&mut next, page_next, page, page));
            read.extend_from_slice(page);
        }
        assert_eq!((read, next), (uids.clone(), 630), "every UID read, cursor past the batch");
        // Page 2 comes back short: the cursor stays after page 1, so only pages 2+ are read again.
        let mut next = 600;
        let mut it = pages(&uids, 630);
        let (p1, n1) = it.next().unwrap();
        assert!(advance(&mut next, n1, p1, p1));
        let (p2, n2) = it.next().unwrap();
        assert!(!advance(&mut next, n2, p2, &p2[..9]));
        assert_eq!(next, 610);
        assert_eq!(pages(&[], 504).count(), 0);
    }

    /// M3-06: a short body answer (tagged NO/BAD ends the stream silently) keeps the cursor.
    #[test]
    fn cursor_only_advances_on_complete_fetch() {
        let mut next = 500;
        assert!(!advance(&mut next, 504, &[500, 502, 503], &[500, 503]));
        assert_eq!(next, 500, "retried from the old cursor after reconnecting");
        assert!(!advance(&mut next, 504, &[500, 502, 503], &[]));
        assert_eq!(next, 500);
        assert!(advance(&mut next, 504, &[500, 502, 503], &[503, 500, 502]));
        assert_eq!(next, 504);
    }

    /// M3-05: expiry is monotonic (Instant deadline), independent of the wall-clock `at`.
    #[test]
    fn expiry_clears_codes_and_tray() {
        let t0 = Instant::now();
        let mut codes = vec![];
        add_code(&mut codes, code("111111", 0, t0));
        add_code(&mut codes, code("222222", 5 * MIN, t0));
        assert_eq!(expire(&mut codes, after(t0, 9 * MIN)).map(|c| c.code.as_str()), Some("222222"));
        assert_eq!(tray_status(expire(&mut codes, after(t0, 9 * MIN))), (Some(crate::Level::Green), "code from Google".into()));
        assert_eq!(expire(&mut codes, after(t0, 10 * MIN)).map(|c| c.code.as_str()), Some("222222"));
        assert_eq!(codes[1].code, "", "first one wiped at 10 min");
        assert!(expire(&mut codes, after(t0, 15 * MIN)).is_none());
        assert!(codes.iter().all(|c| c.code.is_empty()) && codes.len() == 2, "entries stay, greyed, without codes");
        assert_eq!(tray_status(None), (None, String::new()));
        for i in 0..12 {
            add_code(&mut codes, code("333333", 20 * MIN + i, t0));
        }
        assert_eq!(codes.len(), KEEP_CODES);
        // A wall clock moved back an hour (`at` far in the past/future) changes nothing.
        let mut codes = vec![Code { at: -60 * MIN, ..code("444444", 0, t0) }];
        assert!(expire(&mut codes, after(t0, MIN)).is_some());
        assert!(expire(&mut codes, after(t0, 10 * MIN)).is_none());
    }

    /// M3-01: the toast text never carries the code; M3-04: "copied" only after a successful write.
    #[test]
    fn toast_text_has_no_code() {
        assert_eq!(toast_text("Google", true), "Code from Google copied");
        assert!(!toast_text("Google", false).contains("copied"), "{}", toast_text("Google", false));
        assert!(toast_text("Google", false).starts_with("Code from Google"));
    }

    /// M3-02 / M3-03: forget cancels a pending save; a newer save supersedes an older one;
    /// forget and replace both wipe the previous account's codes and invalidate its session.
    #[test]
    fn save_forget_state_machine() {
        use tauri::async_runtime::{block_on, spawn};
        let test = || spawn(std::future::pending::<()>());
        let cancelled = |t: tauri::async_runtime::JoinHandle<()>| block_on(t).is_err();
        let t0 = Instant::now();
        let mut g = Inner::default();
        // Ticket and login test are registered together, before the test can finish: a forget right
        // after the save (no await in between) always aborts it and outvotes its commit.
        let (a, ta) = begin_save(&mut g, || spawn(async {}));
        assert_eq!((g.save_ticket, g.test.is_some()), (a, true), "registered at spawn");
        forget_state(&mut g);
        assert_ne!(g.save_ticket, a, "forget immediately after save: no commit");
        let _ = block_on(ta);
        let (a, ta) = begin_save(&mut g, test);
        g.configured = true;
        add_code(&mut g.codes, code("111111", 0, t0));
        let gen = g.gen.load(SeqCst);
        forget_state(&mut g);
        assert_ne!(g.save_ticket, a, "a save pending during forget must not commit");
        assert!(cancelled(ta), "R2-05: forget aborts the in-flight login test");
        assert!(g.codes.is_empty() && !g.configured && g.conn == Conn::Off);
        assert_ne!(g.gen.load(SeqCst), gen, "the old session can no longer publish");

        let (b, tb) = begin_save(&mut g, test);
        let (c, tc) = begin_save(&mut g, test);
        assert_ne!(g.save_ticket, b, "older save loses");
        assert!(cancelled(tb), "and its login test is aborted");
        assert_eq!(g.save_ticket, c, "latest save commits");
        assert!(!tc.inner().is_finished());

        // Replace (commit -> start/reset): codes of the previous account are wiped, the save stays valid.
        add_code(&mut g.codes, code("222222", 0, t0));
        let gen = g.gen.load(SeqCst);
        reset(&mut g);
        assert!(g.codes.is_empty());
        assert_ne!(g.gen.load(SeqCst), gen);
        assert_eq!(g.save_ticket, c);
        forget_state(&mut g);
        assert!(cancelled(tc));
    }

    /// R2-04/05: the worker drops a publication or copy whose session was forgotten/replaced, checked
    /// right before acting; refresh and expiry clears always run, in order.
    #[test]
    fn worker_drops_stale_effects() {
        let gen = AtomicU64::new(1);
        let (tx, rx) = mpsc::channel();
        let publish = |g: u64, c: &str| Effect::Publish { gen: g, code: Zeroizing::new(c.into()), sender: "x".into(), expires_ms: 0, deadline: Instant::now() };
        let (reply, stale_reply) = tokio::sync::oneshot::channel();
        tx.send(publish(0, "stale")).unwrap();
        tx.send(Effect::Copy { gen: 0, code: Zeroizing::new("stale".into()), deadline: Instant::now(), reply }).unwrap();
        tx.send(publish(1, "current")).unwrap();
        tx.send(Effect::Refresh).unwrap();
        tx.send(Effect::Clear { nonce: PrivateWrite::default(), attempt: 0 }).unwrap();
        tx.send(publish(1, "forgotten before it ran")).unwrap();
        drop(tx);
        let mut ran = vec![];
        run_effects(rx, &gen, |e| {
            ran.push(name(&e));
            if ran.len() == 3 {
                gen.store(2, SeqCst); // forget lands while the worker is busy
            }
        });
        assert_eq!(ran, ["current", "refresh", "clear"]);
        assert!(block_on_reply(stale_reply).is_err(), "a dropped copy answers mail_copy with an error");
    }

    fn name(e: &Effect) -> String {
        match e {
            Effect::Publish { code, .. } => code.to_string(),
            Effect::Copy { .. } => "copy".into(),
            Effect::Refresh => "refresh".into(),
            Effect::Clear { .. } => "clear".into(),
            Effect::Barrier(_) => "barrier".into(),
        }
    }

    fn block_on_reply(r: tokio::sync::oneshot::Receiver<Result<(), String>>) -> Result<Result<(), String>, tokio::sync::oneshot::error::RecvError> {
        tauri::async_runtime::block_on(r)
    }

    /// Forget/replace: bump the generation, then wait on a barrier. An old-generation publication
    /// queued before forget never runs after forget returns; a panicking effect doesn't kill the worker.
    #[test]
    fn barrier_orders_forget_after_old_effects() {
        use std::sync::atomic::AtomicBool;
        let gen = Arc::new(AtomicU64::new(1));
        let (tx, rx) = mpsc::channel();
        let forgotten = Arc::new(AtomicBool::new(false));
        let (log, worker_gen, f) = (Arc::new(Mutex::new(vec![])), gen.clone(), forgotten.clone());
        let worker_log = log.clone();
        let worker = std::thread::spawn(move || {
            run_effects(rx, &worker_gen, |e| {
                let n = name(&e);
                if n == "boom" {
                    panic!("test: a bad effect");
                }
                std::thread::sleep(Duration::from_millis(30)); // slow worker: forget lands mid-queue
                worker_log.lock().unwrap().push((n, f.load(SeqCst)));
            })
        });
        let publish = |c: &str| Effect::Publish { gen: 1, code: Zeroizing::new(c.into()), sender: "x".into(), expires_ms: 0, deadline: Instant::now() };
        tx.send(publish("boom")).unwrap();
        for i in 0..5 {
            tx.send(publish(&format!("old{i}"))).unwrap();
        }
        // Forget: generation first, then the barrier.
        std::thread::sleep(Duration::from_millis(45));
        gen.store(2, SeqCst);
        assert_eq!(tauri::async_runtime::block_on(barrier(&tx)), Ok(()));
        forgotten.store(true, SeqCst);
        // The worker survived the panic and still answers; a closed channel is an error, not a hang.
        assert_eq!(tauri::async_runtime::block_on(barrier(&tx)), Ok(()));
        drop(tx);
        worker.join().unwrap();
        let ran = log.lock().unwrap().clone();
        assert!(ran.len() < 5, "forget dropped the queued old publications: {ran:?}");
        assert!(ran.iter().all(|(_, after)| !after), "nothing ran after forget returned: {ran:?}");
        let (tx, rx) = mpsc::channel::<Effect>();
        drop(rx);
        assert_eq!(tauri::async_runtime::block_on(barrier(&tx)), Err(WORKER_DOWN.into()));
    }

    /// The expiry clear is retried while the clipboard is busy (2 s, 5 s, 15 s, then every 30 s, ~1 h, then every
    /// 10 min, MC5-01), and stops once it cleared our write or found the marker gone.
    #[test]
    fn clear_reschedules_while_busy() {
        let busy: Result<bool, String> = Err("clipboard is busy".into());
        let delays: Vec<u64> = (0..CLEAR_TRIES).map_while(|a| clear_retry(&busy, a)).map(|d| d.as_secs()).collect();
        assert_eq!(delays[..5], [2, 5, 15, 30, 30]);
        let total: u64 = delays.iter().sum();
        assert!((3500..=3700).contains(&total), "{total} s");
        for a in [CLEAR_TRIES, CLEAR_TRIES + 1, u32::MAX] {
            assert_eq!(clear_retry(&busy, a), Some(Duration::from_secs(600)), "never given up");
        }
        assert_eq!(clear_retry(&Ok(false), 0), None, "marker gone (user copied something else): stop");
        assert_eq!(clear_retry(&Ok(true), 3), None, "cleared: stop");
    }

    /// R2-01: a failed credential deletion is an error (only "no entry" counts as deleted).
    #[test]
    fn failed_credential_delete_is_an_error() {
        assert_eq!(delete_result(Ok(())), Ok(()));
        assert_eq!(delete_result(Err(keyring::Error::NoEntry)), Ok(()));
        let e = delete_result(Err(keyring::Error::PlatformFailure("access denied".into()))).unwrap_err();
        assert!(e.starts_with("Couldn't delete"), "{e}");
    }

    /// R2-02: the code never survives in the sender label.
    #[test]
    fn sender_label_never_carries_the_code() {
        let addr = Some("no-reply@example.com");
        let s = |name: &str, code: &str| safe_sender(Some(name), addr, code);
        assert_eq!(s("Your code 482913", "482913"), "Your code •••", "plain");
        assert_eq!(s("Code 482 913 here", "482913"), "Code ••• here", "grouped with a space");
        assert_eq!(s("Code 482-913", "482913"), "Code •••", "grouped with a dash");
        assert_eq!(s("Code 4829 1374", "48291374"), "Code •••", "groups of 4");
        assert_eq!(s("Code f7k2q", "F7K2Q"), "Code •••", "case-insensitive");
        assert_eq!(s("Example", "482913"), "Example", "a normal name is kept");
        assert_eq!(s("Ticket 12345 code 482913", "482913"), "example.com", "another digit run: domain only");
        assert_eq!(s("48291", "482913"), "example.com", "a partial code is a digit run too");
        assert_eq!(safe_sender(None, Some("482913@x.com"), "482913"), "•••@x.com", "no name: the address, redacted");
        assert_eq!(safe_sender(Some("Code 1234 5"), Some("a@9999.com"), "482913"), "Unknown sender");
        // Invisible chars can't split the code past redaction; any digit left, in any script, falls back.
        assert_eq!(s("Your code 482\u{200b}913", "482913"), "Your code •••", "zero-width space");
        assert_eq!(s("Code\u{2060} 4\u{feff}8\u{200d}2913\u{200c}", "482913"), "Code •••", "word joiner, BOM, ZWJ/ZWNJ");
        assert_eq!(s("Your  code\t482\u{a0}913", "482913"), "Your code •••", "whitespace normalized");
        assert_eq!(s("Code ４８２９１３", "482913"), "example.com", "fullwidth digits: domain");
        assert_eq!(s("Code ٤٨٢٩١٣", "482913"), "example.com", "Arabic-Indic digits: domain");
        assert_eq!(s("Acme 2", "482913"), "example.com", "any digit at all: domain");
        assert_eq!(safe_sender(Some("Code ４８２９１３"), Some("a@ex４mple.com"), "482913"), "Unknown sender", "digit in the domain too");
        assert_eq!(s("\u{200b}\u{200b}", "482913"), "no-reply@example.com", "invisible-only name: the address");
        let raw = format!("From: \"Your code 482913\" <no-reply@x.com>\r\nSubject: Your code 482913\r\nDate: Sat, 06 Dec 2025 11:19:00 +0000\r\n\r\nhi");
        assert_eq!(code_from_message(raw.as_bytes(), NOW), Some(("482913".into(), "Your code •••".into())));
    }

    /// Credential Manager is read at startup only for an enabled module outside an isolated test instance,
    /// and an isolated instance can't even open the entry. Never touches the real store.
    #[test]
    fn credential_read_only_when_enabled() {
        assert!(reads_credential(true, false));
        assert!(!reads_credential(false, false), "a disabled module never reads the credential");
        assert!(!reads_credential(true, true) && !reads_credential(false, true), "nor does an isolated instance");
        assert!(matches!(entry_unless(true), Err(keyring::Error::NoStorageAccess(_))));
    }

    /// M3-09: only the main window (Settings) may change the account.
    #[test]
    fn account_commands_main_window_only() {
        assert!(settings_only("main").is_ok());
        assert!(settings_only("flyout").is_err());
        assert!(settings_only("").is_err());
    }

    /// M3-07: a silent server can't hang a command forever.
    #[test]
    fn commands_time_out() {
        let r = tauri::async_runtime::block_on(within(Duration::from_millis(20), std::future::pending::<Result<(), Fail>>()));
        assert!(matches!(r, Err(Fail::Other(m)) if m == "Gmail stopped responding"));
    }

    /// F5: a silent loss is found (refresh + command timeout), waited out (first backoff) and reconnected (login, EXAMINE,
    /// two fetches) with minutes to spare before the first mail it hid is too old.
    #[test]
    fn silent_loss_is_found_before_mail_gets_old() {
        let worst = IDLE_REFRESH + CMD_TIMEOUT + Duration::from_secs(5) + Duration::from_secs(30) + 3 * CMD_TIMEOUT;
        assert!(worst.as_millis() as i64 + 5 * MIN <= MAX_MAIL_AGE_MS, "{worst:?}");
    }

    /// F5: a network change cuts the backoff short, once per burst, spaced out, and isn't lost when the wait is dropped.
    #[test]
    fn network_change_cuts_the_wait_short() {
        const LONG: Duration = Duration::from_secs(60);
        let ms = Duration::from_millis;
        tauri::async_runtime::block_on(async {
            let net = Net::new(None);
            // Nothing changed: the backoff applies in full.
            let t = Instant::now();
            wait_retry(&net, ms(80), t, ms(1), ms(10)).await;
            assert!(t.elapsed() >= ms(80));

            // A burst: one wake, and nothing left over for the next wait.
            note_change(&net);
            note_change(&net);
            let t = Instant::now();
            wait_retry(&net, LONG, t, ms(20), ms(200)).await;
            assert!(t.elapsed() >= ms(20) && t.elapsed() < LONG / 2);
            assert!(net.borrow().is_none(), "acted on");

            // Not before `earliest`, however early the change came.
            note_change(&net);
            let t = Instant::now();
            wait_retry(&net, LONG, t + ms(120), ms(1), ms(10)).await;
            assert!(t.elapsed() >= ms(120));

            // New mail ended the wait first: the change is still pending.
            note_change(&net);
            assert!(tokio::time::timeout(ms(20), network_changed(&net, Instant::now(), ms(500), LONG)).await.is_err());
            assert!(net.borrow().is_some(), "kept for the next wait");
            acted_on(&net);

            // Changes that never stop: acted on at the cap.
            let busy = async {
                loop {
                    note_change(&net);
                    tokio::time::sleep(ms(5)).await;
                }
            };
            let t = Instant::now();
            tokio::select! {
                _ = network_changed(&net, t, ms(2000), ms(100)) => {}
                _ = busy => {}
            }
            assert!(t.elapsed() >= ms(90) && t.elapsed() < ms(1900));
        });
    }

    /// Mail arriving again and again ends each wait early: the cap still counts from the change, not from the last wait.
    #[test]
    fn steady_mail_does_not_put_a_network_change_off() {
        let ms = Duration::from_millis;
        tauri::async_runtime::block_on(async {
            let net = Net::new(None);
            note_change(&net);
            let t = Instant::now();
            while tokio::time::timeout(ms(20), network_changed(&net, t, ms(5000), ms(150))).await.is_err() {
                assert!(t.elapsed() < ms(3000), "never acted on");
            }
            assert!(t.elapsed() >= ms(140), "not before the cap: {:?}", t.elapsed());
            assert!(net.borrow().is_none());
        });
    }

    /// Every fetch finding more mail never reaches IDLE: the change still ends the session, at its cap, not before `earliest`.
    #[test]
    fn a_network_change_ends_a_session_that_never_idles() {
        let ms = Duration::from_millis;
        for (cap, gap) in [(ms(60), ms(0)), (ms(0), ms(60))] {
            let net = Net::new(None);
            let t = Instant::now();
            assert_eq!(after_fetch(&net, t, cap, true), Next::Fetch, "nothing changed");
            assert_eq!(after_fetch(&net, t, cap, false), Next::Idle);
            note_change(&net);
            while after_fetch(&net, t + gap, cap, true) == Next::Fetch {
                assert!(t.elapsed() < ms(3000), "never acted on");
                std::thread::sleep(ms(5));
            }
            assert!(t.elapsed() >= ms(60), "too early: {:?}", t.elapsed());
            assert!(net.borrow().is_none(), "acted on");
        }
    }

    #[test]
    fn status_reports_what_ui_reads() {
        let mut inner = Inner::default();
        let t0 = Instant::now();
        let s = status(&mut inner, "", t0);
        assert_eq!(s, MailStatus { configured: false, email: "".into(), state: Conn::Off, error_message: "".into(), codes: vec![], read: 0 });
        assert_eq!(serde_json::to_value(&s).unwrap()["state"], "off");
        inner.configured = true;
        inner.conn = Conn::Error;
        inner.error = AUTH_ERROR.into();
        add_code(&mut inner.codes, code("482913", 0, t0));
        let s = status(&mut inner, "me@gmail.com", after(t0, 11 * MIN));
        assert_eq!(serde_json::to_value(&s).unwrap()["state"], "error");
        assert_eq!((s.configured, s.email.as_str(), s.error_message.as_str()), (true, "me@gmail.com", AUTH_ERROR));
        assert_eq!(s.codes[0].code, "", "status never returns an expired code");
        let json = serde_json::to_value(&s).unwrap();
        let keys: Vec<&String> = json.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["codes", "configured", "email", "error_message", "read", "state"], "no secret field in what the UI reads");
    }

    #[test]
    fn validates_input() {
        assert!(validate("me@gmail.com", "abcdefghijklmnop").is_ok());
        for (e, p) in [("", "x"), ("me", "x"), ("me@gmail", "x"), ("a b@gmail.com", "x"), ("me@gmail.com\r\nX", "x"), ("me@gmail.com", ""),
            ("me@gmail.com", "a\r\nb"), ("me\"@gmail.com", "x")] {
            assert!(validate(e, p).is_err(), "{e:?} / {p:?}");
        }
    }

    /// One entry holds address + password; a malformed value is refused rather than half-used.
    #[test]
    fn credential_value_round_trip() {
        let v = pack("me@gmail.com", "abcdefghijklmnop");
        let (e, p) = unpack(&v).unwrap();
        assert_eq!((e.as_str(), p.as_str()), ("me@gmail.com", "abcdefghijklmnop"));
        for bad in ["", "me@gmail.com", "me@gmail.com\n", "\nabcd", "not-an-address\nabcd", "me@gmail.com\na\nb"] {
            assert!(unpack(bad).is_none(), "{bad:?}");
        }
    }

    /// The real Windows Credential Manager, one fixed entry "gmail.Toolbelt": save, replace (still one
    /// entry, new value), forget (no address needed), forget again (no entry = ok). Dummy values only;
    /// refuses to run if a real entry exists. `cargo test -- --ignored credential_manager_backend`
    #[test]
    #[ignore]
    fn credential_manager_backend() {
        let entries = || {
            let out = std::process::Command::new("cmdkey").arg("/list").output().unwrap();
            String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.contains("Target:") && l.contains("gmail.Toolbelt")).count()
        };
        assert_eq!(load(), Ok(None), "a real Toolbelt Gmail entry exists: not touching it");
        let steps = (|| -> Result<(), String> {
            store("toolbelt-test-a@example.invalid", "dummynotasecret1")?;
            let one = entries();
            store("toolbelt-test-b@example.invalid", "dummynotasecret2")?;
            let (e, p) = load()?.ok_or("missing after replace")?;
            let replaced = (e.as_str(), p.as_str()) == ("toolbelt-test-b@example.invalid", "dummynotasecret2");
            let still_one = entries();
            delete()?;
            let gone = load()?.is_none() && entries() == 0;
            delete()?; // forgetting twice is fine
            if (one, replaced, still_one, gone) != (1, true, 1, true) {
                return Err(format!("one={one} replaced={replaced} still_one={still_one} gone={gone}"));
            }
            Ok(())
        })();
        let cleanup = delete();
        assert_eq!(steps, Ok(()));
        assert_eq!(cleanup, Ok(()));
        assert_eq!(entries(), 0, "nothing left behind");
    }

    const NOW: i64 = 1_765_020_000_000; // 2025-12-06T11:20:00Z

    fn mime(date: &str, body_part: &str) -> Vec<u8> {
        format!("From: \"Google\" <no-reply@accounts.google.com>\r\nTo: me@gmail.com\r\nSubject: Security code\r\nDate: {date}\r\nMIME-Version: 1.0\r\n{body_part}").into_bytes()
    }

    #[test]
    fn message_paths() {
        // HTML only, quoted-printable, with a <style> block: converted to text, CSS ignored.
        let html = "Content-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n<html><head><style>.a{color:#FF5733}</style></head><body><p>Votre code de v=C3=A9rification&nbsp;:</p><h1>482 913</h1></body></html>";
        assert_eq!(code_from_message(&mime("Sat, 06 Dec 2025 11:18:00 +0000", html), NOW), Some(("482913".into(), "Google".into())));
        // Old mail (Date > 15 min ago) is skipped.
        assert_eq!(code_from_message(&mime("Sat, 06 Dec 2025 10:00:00 +0000", html), NOW), None);
        // multipart/alternative, truncated mid-way (partial fetch): text/plain part still read.
        let multi = "Content-Type: multipart/alternative; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nYour verification code is 730215.\r\n--b1\r\nContent-Type: text/html\r\n\r\n<p>Your verification code is <b>730215</b>";
        assert_eq!(code_from_message(&mime("Sat, 06 Dec 2025 11:19:30 +0000", multi), NOW).map(|f| f.0), Some("730215".into()));
        // No code.
        let plain = "Content-Type: text/plain\r\n\r\nYour weekly digest is ready.";
        assert_eq!(code_from_message(&mime("Sat, 06 Dec 2025 11:19:30 +0000", plain), NOW), None);
        assert_eq!(code_from_message(b"\x00\xff garbage", NOW), None);
    }
}
