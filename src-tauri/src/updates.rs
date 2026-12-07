//! Update check (UP-1): tauri-plugin-updater against the GitHub release's latest.json (endpoint and
//! public key in tauri.conf.json). Checks 15 s after start and every 24 h while `check_updates` is on;
//! installs only when the user clicks Install in Settings.

use crate::modules::timers::{show_toast, xml_escape};
use crate::AppState;
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

#[derive(Serialize, Clone, Default)]
pub struct UpdateStatus {
    current: String,
    /// Newer version found by the last check.
    available: Option<String>,
    error: Option<String>,
    /// Unix ms of the last finished check.
    checked_at: Option<i64>,
    checking: bool,
}

#[derive(Default)]
pub struct Updates {
    status: Mutex<UpdateStatus>,
    pending: Mutex<Option<Update>>,
    toasted: Mutex<Vec<String>>,
}

#[derive(Serialize, Clone)]
struct Progress {
    downloaded: u64,
    total: Option<u64>,
}

fn explain(e: &Error) -> String {
    match e {
        Error::ReleaseNotFound => "No update information is published yet (the latest GitHub release has no latest.json).".into(),
        Error::Reqwest(r) if r.is_connect() || r.is_timeout() => "Can't reach github.com. Are you offline?".into(),
        Error::Reqwest(r) => format!("Couldn't download the update information: {r}"),
        Error::Minisign(_) | Error::Base64(_) | Error::SignatureUtf8(_) => "The update's signature doesn't match Toolbelt's key, so it wasn't installed.".into(),
        Error::Serialization(_) => "The published update information is malformed.".into(),
        e => e.to_string(),
    }
}

fn set(app: &AppHandle, f: impl FnOnce(&mut UpdateStatus)) -> UpdateStatus {
    let st = app.state::<Updates>();
    let mut s = st.status.lock().unwrap();
    f(&mut s);
    let _ = app.emit("update-status", s.clone());
    s.clone()
}

/// Checks once. `notify`: toast a newly found version (once per version per run).
async fn check(app: &AppHandle, notify: bool) -> UpdateStatus {
    if crate::config::isolated() {
        return set(app, |s| s.error = Some("Update checks are off in an isolated test instance.".into()));
    }
    set(app, |s| s.checking = true);
    let res = match app.updater() {
        Ok(u) => u.check().await,
        Err(e) => Err(e),
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let found = res.as_ref().ok().and_then(|u| u.as_ref().map(|u| u.version.clone()));
    match &res {
        Ok(u) => *app.state::<Updates>().pending.lock().unwrap() = u.clone(),
        Err(e) => eprintln!("update check: {e}"),
    }
    if let (true, Some(v)) = (notify, &found) {
        let st = app.state::<Updates>();
        let first = !st.toasted.lock().unwrap().contains(v);
        if first {
            st.toasted.lock().unwrap().push(v.clone());
            let xml = format!(
                r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>Install it from Settings → Updates.</text></binding></visual><audio silent="true"/></toast>"#,
                xml_escape(&format!("Toolbelt {v} is available"))
            );
            if let Err(e) = show_toast(app, &xml, None) {
                eprintln!("update toast: {e}");
            }
        }
    }
    set(app, |s| {
        s.checking = false;
        s.checked_at = Some(now);
        match res {
            Ok(_) => (s.available, s.error) = (found, None),
            Err(e) => s.error = Some(explain(&e)), // keep a previously found version
        }
    })
}

pub fn setup(app: &AppHandle) {
    app.manage(Updates::default());
    set(app, |s| s.current = app.package_info().version.to_string());
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            // Read every time: turning the setting off stops the checks without a restart.
            if app.state::<AppState>().config.lock().unwrap().check_updates {
                check(&app, true).await;
            }
            tokio::time::sleep(Duration::from_secs(24 * 3600)).await;
        }
    });
}

#[tauri::command]
pub fn update_status(st: State<Updates>) -> UpdateStatus {
    st.status.lock().unwrap().clone()
}

#[tauri::command]
pub async fn update_check(app: AppHandle) -> UpdateStatus {
    check(&app, false).await
}

/// Downloads (emitting "update-progress"), verifies the signature, runs the installer and relaunches.
/// On Windows the plugin starts the NSIS installer (passive, /UPDATE) and exits; the installer relaunches Toolbelt.
#[tauri::command]
pub async fn update_install(app: AppHandle) -> Result<(), String> {
    let Some(u) = app.state::<Updates>().pending.lock().unwrap().clone() else {
        return Err("No update to install. Check again.".into());
    };
    let mut downloaded = 0u64;
    let progress = app.clone();
    u.download_and_install(
        move |chunk, total| {
            downloaded += chunk as u64;
            let _ = progress.emit("update-progress", Progress { downloaded, total });
        },
        || {},
    )
    .await
    .map_err(|e| explain(&e))?;
    app.restart(); // not reached on Windows
}
