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
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_DOWNLOAD: usize = 128 * 1024 * 1024;

fn allowed_url(url: &reqwest::Url) -> bool {
    url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
        && url.port_or_known_default() == Some(443)
        && matches!(url.host_str(), Some("github.com" | "objects.githubusercontent.com" | "release-assets.githubusercontent.com"))
}

fn redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 || !allowed_url(attempt.url()) {
            attempt.error("Update redirect is outside the allowed HTTPS GitHub hosts")
        } else {
            attempt.follow()
        }
    })
}

fn matching_version(expected: &str, pending: Option<&str>) -> Result<(), String> {
    if Some(expected) == pending { Ok(()) } else { Err("The available update changed. Check again before installing.".into()) }
}

fn append_chunk(bytes: &mut Vec<u8>, chunk: &[u8]) -> Result<(), String> {
    if chunk.len() > MAX_DOWNLOAD.saturating_sub(bytes.len()) {
        return Err("The update exceeds the 128 MiB download limit.".into());
    }
    bytes.extend_from_slice(chunk);
    Ok(())
}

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
    operation: tokio::sync::Mutex<()>,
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
    // H1-01: the flyout can listen but not call update_status, so the event carries nothing; Settings re-reads it.
    let _ = app.emit("update-status", ());
    s.clone()
}

/// Checks once. `notify`: toast a newly found version (once per version per run).
async fn check(app: &AppHandle, notify: bool) -> UpdateStatus {
    if crate::config::isolated() {
        return set(app, |s| s.error = Some("Update checks are off in an isolated test instance.".into()));
    }
    let st = app.state::<Updates>();
    let Ok(_operation) = st.operation.try_lock() else { return st.status.lock().unwrap().clone() };
    set(app, |s| s.checking = true);
    let res = match app.updater_builder().timeout(CHECK_TIMEOUT)
        .configure_client(|c| c.redirect(redirect_policy())).build() {
        Ok(u) => u.check().await.map_err(|e| explain(&e)),
        Err(e) => Err(explain(&e)),
    };
    let res = res.and_then(|update| {
        if update.as_ref().is_some_and(|u| !allowed_url(&u.download_url)) {
            Err("The update download URL is outside the allowed HTTPS GitHub hosts.".into())
        } else { Ok(update) }
    });
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let found = res.as_ref().ok().and_then(|u| u.as_ref().map(|u| u.version.clone()));
    match &res {
        Ok(u) => *app.state::<Updates>().pending.lock().unwrap() = u.clone(),
        Err(e) => crate::logln!("update check: {e}"),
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
                crate::logln!("update toast: {e}");
            }
        }
    }
    set(app, |s| {
        s.checking = false;
        s.checked_at = Some(now);
        match res {
            Ok(_) => (s.available, s.error) = (found, None),
            Err(e) => s.error = Some(e), // keep a previously found version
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
pub async fn update_install(app: AppHandle, version: String) -> Result<(), String> {
    let st = app.state::<Updates>();
    let _operation = st.operation.try_lock().map_err(|_| "An update operation is already running.")?;
    let Some(u) = st.pending.lock().unwrap().clone() else {
        return Err("No update to install. Check again.".into());
    };
    matching_version(&version, Some(&u.version))?;
    if !allowed_url(&u.download_url) {
        return Err("The update download URL is outside the allowed HTTPS GitHub hosts.".into());
    }
    // Rust owns the confirmation; a webview cannot silently approve its own install request.
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().message(format!("Install Toolbelt {} and restart?", u.version))
        .title("Toolbelt update").buttons(MessageDialogButtons::OkCancel)
        .show(move |yes| { let _ = tx.send(yes); });
    if !rx.await.unwrap_or(false) {
        return Err("Installation cancelled.".into());
    }
    let bytes = download(&app, &u.download_url).await?;
    u.verify(&bytes).map_err(|e| explain(&e))?;
    // The plugin exits the process itself on Windows; cleanup must precede install(), not RunEvent::Exit.
    if let Err(e) = crate::modules::clipboard::shutdown_private() {
        crate::modules::clipboard::resume_private();
        return Err(format!("Couldn't clear the private clipboard before installing: {e}"));
    }
    if let Err(e) = u.install(&bytes) {
        crate::modules::clipboard::resume_private();
        return Err(explain(&e));
    }
    app.restart(); // not reached on Windows
}

async fn download(app: &AppHandle, url: &reqwest::Url) -> Result<Vec<u8>, String> {
    let client = reqwest::Client::builder().user_agent("Toolbelt")
        .timeout(DOWNLOAD_TIMEOUT).redirect(redirect_policy()).build().map_err(|e| e.to_string())?;
    let mut response = client.get(url.clone()).send().await.and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("Couldn't download the update: {e}"))?;
    let total = response.content_length();
    if total.is_some_and(|n| n > MAX_DOWNLOAD as u64) {
        return Err("The update exceeds the 128 MiB download limit.".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        append_chunk(&mut bytes, &chunk)?;
        let _ = app.emit("update-progress", Progress { downloaded: bytes.len() as u64, total });
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_boundary_rejects_untrusted_hosts_and_schemes() {
        for host in ["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"] {
            assert!(allowed_url(&format!("https://{host}/asset?token=x").parse().unwrap()));
        }
        for url in ["http://github.com/x", "https://github.com.evil.test/x", "https://evil.test/github.com/x",
            "https://user@github.com/x", "https://user:pass@github.com/x", "https://github.com:444/x", "https://127.0.0.1/x"] {
            assert!(!allowed_url(&url.parse().unwrap()), "{url}");
        }
    }

    #[test]
    fn install_is_bound_to_the_displayed_version() {
        assert!(matching_version("0.6.0", Some("0.6.0")).is_ok());
        assert!(matching_version("0.6.0", Some("0.7.0")).is_err());
        assert!(matching_version("0.6.0", None).is_err());
    }

    #[test]
    fn check_and_install_cannot_overlap_and_errors_release_the_gate() {
        let st = Updates::default();
        let check = st.operation.try_lock().unwrap();
        assert!(st.operation.try_lock().is_err());
        drop(check);
        let install = st.operation.try_lock().unwrap();
        assert!(st.operation.try_lock().is_err());
        drop(install);
        assert!(st.operation.try_lock().is_ok());
    }

    #[test]
    fn download_cap_is_enforced_even_without_content_length() {
        let mut bytes = vec![0; MAX_DOWNLOAD - 1];
        append_chunk(&mut bytes, &[1]).unwrap();
        assert!(append_chunk(&mut bytes, &[2]).is_err());
        assert_eq!(bytes.len(), MAX_DOWNLOAD);
    }
}
