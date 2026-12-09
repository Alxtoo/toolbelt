//! The island's volume control (FL-1, MD-5): YTM Revamped's own volume, through its control pipe (SPEC "YTM Revamped
//! control pipe"). Only for the current SMTC session, only that player: the webview never names a process. No answer
//! (another player, an older client, any failure) = no volume control.

use serde::Serialize;
use serde_json::{json, Value};
use std::os::windows::io::AsRawHandle;
use std::sync::Mutex;
use std::time::Duration;
use tauri::AppHandle;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::ClientOptions;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Volume {
    /// 0..=100
    level: u8,
    muted: bool,
}

const EXE: &str = "ytm-revamped-gpui.exe";
/// Connect + request + reply, all of it.
const TIMEOUT: Duration = Duration::from_millis(300);
/// A longer reply is refused.
const MAX_REPLY: usize = 4096;

/// YTM Revamped's SMTC id is `YtmRevamped.Gpui.<pid>` (prefix in any case): its process id, else None.
fn pid_of(aumid: &str) -> Option<u32> {
    const PREFIX: &str = "ytmrevamped.gpui.";
    let a = aumid.trim();
    let digits = a.get(..PREFIX.len()).filter(|p| p.eq_ignore_ascii_case(PREFIX)).and(a.get(PREFIX.len()..))?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|&p| p != 0)
}

fn pipe_name(pid: u32) -> String {
    format!(r"\\.\pipe\ytm-revamped-control-{pid}")
}

/// A full image path is YTM Revamped's exe (its file name, any case).
fn is_client_exe(path: &str) -> bool {
    path.rsplit(['\\', '/']).next().is_some_and(|f| f.eq_ignore_ascii_case(EXE))
}

fn exe_path(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// The pipe's server is the player the SMTC session named (anti-squatting): that pid, running YTM Revamped's exe.
fn is_player(server_pid: u32, aumid_pid: u32) -> bool {
    server_pid == aumid_pid && exe_path(server_pid).is_some_and(|p| is_client_exe(&p))
}

/// A requested level: 0..=100, nothing above (u8 already refuses negatives).
fn check(level: Option<u8>) -> Result<(), String> {
    match level {
        Some(l) if l > 100 => Err("Volume must be between 0 and 100".into()),
        _ => Ok(()),
    }
}

/// One reply line: `{"v":1,"volume":0..100,"muted":bool}` or `{"v":1,"error":"…"}`. Err(None) = not a valid reply.
fn parse(line: &[u8]) -> Result<Volume, Option<String>> {
    let v: Value = serde_json::from_slice(line).map_err(|_| None)?;
    if v["v"] != 1 {
        return Err(None);
    }
    if let Some(e) = v.get("error") {
        return Err(e.as_str().map(|s| s.chars().take(200).collect()));
    }
    match (v["volume"].as_u64(), v["muted"].as_bool()) {
        (Some(l @ 0..=100), Some(muted)) => Ok(Volume { level: l as u8, muted }),
        _ => Err(None),
    }
}

/// One request on a fresh connection to `path`, whose server process must pass `verify` (given its pid) before
/// anything is sent. The client may only identify us (SECURITY_IDENTIFICATION), never impersonate. Err(None):
/// unavailable; Err(Some): the player's error text.
async fn request(path: &str, verify: impl Fn(u32) -> bool, req: &Value) -> Result<Volume, Option<String>> {
    let talk = async {
        let mut pipe = loop {
            // SECURITY_IDENTIFICATION (0x10000); tokio adds SECURITY_SQOS_PRESENT.
            match ClientOptions::new().security_qos_flags(0x0001_0000).open(path) {
                Ok(p) => break p,
                // All instances busy: the server is between clients (the whole exchange is under TIMEOUT).
                Err(e) if e.raw_os_error() == Some(231) => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(_) => return Err(None),
            }
        };
        let mut server = 0u32;
        let h = windows::Win32::Foundation::HANDLE(pipe.as_raw_handle());
        unsafe { windows::Win32::System::Pipes::GetNamedPipeServerProcessId(h, &mut server) }.map_err(|_| None)?;
        if !verify(server) {
            return Err(None);
        }
        pipe.write_all(format!("{req}\n").as_bytes()).await.map_err(|_| None)?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 512];
        loop {
            let n = pipe.read(&mut chunk).await.map_err(|_| None)?;
            if n == 0 {
                return Err(None);
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(end) = buf.iter().position(|&b| b == b'\n') {
                return parse(&buf[..end]);
            }
            if buf.len() > MAX_REPLY {
                return Err(None);
            }
        }
    };
    tokio::time::timeout(TIMEOUT, talk).await.unwrap_or(Err(None))
}

/// Test-only (isolated instance, NF-3): an in-memory volume for a fake YTM Revamped session; no pipe is opened.
static FAKE: Mutex<(u8, bool)> = Mutex::new((60, false));

/// Sets what is given (nothing: a read) on the current session's player. Ok(None): no volume to control.
async fn volume(app: AppHandle, level: Option<u8>, muted: Option<bool>) -> Result<Option<Volume>, String> {
    check(level)?;
    if let Some(list) = super::fake() {
        if !list.first().is_some_and(|np| pid_of(&np.id).is_some()) {
            return Ok(None);
        }
        let mut f = FAKE.lock().unwrap();
        *f = (level.unwrap_or(f.0), muted.unwrap_or(f.1));
        return Ok(Some(Volume { level: f.0, muted: f.1 }));
    }
    let Some(pid) = super::current(&app).and_then(|s| pid_of(&super::current_app(&s))) else { return Ok(None) };
    let mut req = json!({ "v": 1, "op": if level.is_some() || muted.is_some() { "set" } else { "get" } });
    if let Some(l) = level {
        req["volume"] = l.into();
    }
    if let Some(m) = muted {
        req["muted"] = m.into();
    }
    match request(&pipe_name(pid), |server| is_player(server, pid), &req).await {
        Ok(v) => Ok(Some(v)),
        Err(None) => Ok(None),
        Err(Some(e)) => Err(format!("YTM Revamped: {e}")),
    }
}

/// YTM Revamped's volume when it is the current media session and answers on its control pipe, else null.
#[tauri::command]
pub async fn media_volume_get(app: AppHandle) -> Result<Option<Volume>, String> {
    volume(app, None, None).await
}

/// Sets that volume (0..=100, above is refused) and/or mute; returns the new state. An error when unavailable.
#[tauri::command]
pub async fn media_volume_set(app: AppHandle, level: Option<u8>, muted: Option<bool>) -> Result<Volume, String> {
    volume(app, level, muted).await?.ok_or_else(|| "Volume isn't available for this player".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::windows::named_pipe::ServerOptions;

    #[test]
    fn finds_the_player_pid_in_its_smtc_id() {
        assert_eq!(pid_of("YtmRevamped.Gpui.20496"), Some(20496));
        assert_eq!(pid_of("ytmrevamped.GPUI.7"), Some(7), "any case");
        assert_eq!(pid_of(" YtmRevamped.Gpui.42 "), Some(42));
        for no in ["", "Spotify.exe", "YtmRevamped.Gpui.", "YtmRevamped.Gpui.12a", "YtmRevamped.Gpui.-1", "YtmRevamped.Gpui.0",
            "YtmRevamped.Gpui.99999999999", "XYtmRevamped.Gpui.1", "YtmRevamped.Gpui.1.2", "YtmRevamped.Gpui.1#2", "Other.Gpui.1"] {
            assert_eq!(pid_of(no), None, "{no:?}");
        }
        assert_eq!(pipe_name(20496), r"\\.\pipe\ytm-revamped-control-20496");
    }

    #[test]
    fn knows_the_player_exe() {
        assert!(is_client_exe(r"G:\YTM Revamped\ytm-revamped-gpui.exe"));
        assert!(is_client_exe(r"C:\x\YTM-Revamped-GPUI.EXE"));
        assert!(!is_client_exe(r"C:\x\ytm-revamped-gpui.exe.bak"));
        assert!(!is_client_exe(r"C:\ytm-revamped-gpui.exe\evil.exe"));
        assert!(!is_client_exe(r"C:\x\notytm-revamped-gpui.exe"));
        assert!(!is_client_exe(""));
        // This test process isn't the player, whatever its pid.
        assert!(!is_player(std::process::id(), std::process::id()));
        assert!(!is_player(std::process::id(), std::process::id() + 1));
    }

    #[test]
    fn levels_are_0_to_100() {
        assert!(check(None).is_ok());
        assert!(check(Some(0)).is_ok());
        assert!(check(Some(100)).is_ok());
        assert!(check(Some(101)).is_err());
        assert!(check(Some(255)).is_err());
    }

    #[test]
    fn parses_replies() {
        assert_eq!(parse(br#"{"v":1,"volume":42,"muted":true}"#), Ok(Volume { level: 42, muted: true }));
        assert_eq!(parse(br#"{"v":1,"error":"nope"}"#), Err(Some("nope".into())));
        for bad in [&br#"{"v":2,"volume":42,"muted":true}"#[..], br#"{"volume":42,"muted":true}"#, br#"{"v":1,"volume":101,"muted":false}"#,
            br#"{"v":1,"volume":-1,"muted":false}"#, br#"{"v":1,"volume":4.5,"muted":false}"#, br#"{"v":1,"volume":4}"#, b"nope", b""] {
            assert_eq!(parse(bad), Err(None), "{}", String::from_utf8_lossy(bad));
        }
    }

    /// A one-client pipe server in this process: replies `reply` (None: never) to one request line, which it returns.
    fn serve(name: &str, reply: Option<Vec<u8>>) -> tokio::task::JoinHandle<String> {
        let server = ServerOptions::new().first_pipe_instance(true).reject_remote_clients(true).create(name).unwrap();
        tokio::spawn(async move {
            let mut server = server;
            server.connect().await.unwrap();
            let mut line = String::new();
            let mut r = BufReader::new(&mut server);
            r.read_line(&mut line).await.unwrap();
            match reply {
                Some(b) => drop(server.write_all(&b).await),
                None => tokio::time::sleep(Duration::from_secs(2)).await,
            }
            line
        })
    }

    fn line(s: &str) -> Option<Vec<u8>> {
        Some(format!("{s}\n").into_bytes())
    }

    fn unique(tag: &str) -> String {
        format!(r"\\.\pipe\toolbelt-test-{tag}-{}", std::process::id())
    }

    const ME: fn(u32) -> bool = |pid| pid == std::process::id();

    #[tokio::test]
    async fn get_and_set_over_the_pipe() {
        let name = unique("get");
        let srv = serve(&name, line(r#"{"v":1,"volume":35,"muted":false}"#));
        assert_eq!(request(&name, ME, &json!({"v":1,"op":"get"})).await, Ok(Volume { level: 35, muted: false }));
        let sent = srv.await.unwrap();
        assert!(sent.ends_with('\n') && !sent.trim_end().contains('\n'), "one line: {sent:?}");
        assert_eq!(serde_json::from_str::<Value>(&sent).unwrap(), json!({"v":1,"op":"get"}));

        let name = unique("set");
        let srv = serve(&name, line(r#"{"v":1,"volume":80,"muted":true}"#));
        let got = request(&name, ME, &json!({"v":1,"op":"set","volume":80,"muted":true})).await;
        assert_eq!(got, Ok(Volume { level: 80, muted: true }));
        let sent: Value = serde_json::from_str(&srv.await.unwrap()).unwrap();
        assert_eq!(sent, json!({"v":1,"op":"set","volume":80,"muted":true}));
    }

    #[tokio::test]
    async fn bad_or_missing_servers_are_unavailable() {
        let name = unique("malformed");
        let _srv = serve(&name, line(r#"{"v":1,"volume":"#));
        assert_eq!(request(&name, ME, &json!({"v":1,"op":"get"})).await, Err(None));

        let name = unique("oversize");
        let _srv = serve(&name, line(&(" ".repeat(MAX_REPLY + 600) + r#"{"v":1,"volume":1,"muted":false}"#)));
        assert_eq!(request(&name, ME, &json!({"v":1,"op":"get"})).await, Err(None));

        let name = unique("error");
        let _srv = serve(&name, line(r#"{"v":1,"error":"busy"}"#));
        assert_eq!(request(&name, ME, &json!({"v":1,"op":"get"})).await, Err(Some("busy".into())));

        let name = unique("silent");
        let _srv = serve(&name, None);
        let t = std::time::Instant::now();
        assert_eq!(request(&name, ME, &json!({"v":1,"op":"get"})).await, Err(None));
        assert!(t.elapsed() < Duration::from_millis(1000), "timed out in {:?}", t.elapsed());

        assert_eq!(request(&unique("nobody"), ME, &json!({"v":1,"op":"get"})).await, Err(None));
    }

    #[tokio::test]
    async fn a_squatter_gets_nothing() {
        let name = unique("squat");
        let srv = serve(&name, line(r#"{"v":1,"volume":35,"muted":false}"#));
        assert_eq!(request(&name, |_| false, &json!({"v":1,"op":"get"})).await, Err(None));
        // Nothing was sent: the server saw the client leave without a request line.
        assert!(srv.await.map(|l| l.is_empty()).unwrap_or(true));
    }
}
