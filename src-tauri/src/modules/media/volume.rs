//! The island's volume control (FL-1, MD-5): the playing app's own volume (its Core Audio sessions, matched to the
//! current SMTC session's source app), else the system master volume. Only the current session's app: the webview
//! never names a process.

use serde::Serialize;
use std::sync::Mutex;
use tauri::AppHandle;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Volume {
    /// 0..=100
    level: u8,
    muted: bool,
    /// "app": the playing app's own volume; "system": the default output device's master volume.
    target: &'static str,
    /// What it controls, for the UI: the app's friendly name, or "System".
    app_name: String,
}

/// Firefox-family browsers report a hashed SMTC id (`super::hashed`): their audio sessions are matched by exe name.
const HASHED_EXES: [&str; 7] = ["firefox", "zen", "floorp", "librewolf", "waterfox", "mullvadbrowser", "tor"];

/// The audio session's process (its full image path) belongs to the SMTC session's app (`aumid`, its
/// SourceAppUserModelId). Win32 apps: the id is the exe name or path ("Spotify.exe", "Chrome", "MSEdge"), compared
/// with the exe's name without ".exe". Packaged apps ("Name_PublisherId!App"): the exe lives in the package's folder
/// (WindowsApps\Name_Version_Arch_…_PublisherId\…). Hashed ids: a Firefox-family exe. Ids ending in ".<process id>"
/// (seen: "YtmRevamped.Gpui.20496" for ytm-revamped-gpui.exe, pid 20496): that process.
fn matches(aumid: &str, exe_path: &str, pid: u32) -> bool {
    if aumid.trim().rsplit_once('.').is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && n.parse() == Ok(pid)) {
        return true;
    }
    let (a, p) = (aumid.trim().to_ascii_lowercase(), exe_path.to_ascii_lowercase().replace('/', "\\"));
    let file = p.rsplit('\\').next().unwrap_or("");
    let stem = file.strip_suffix(".exe").unwrap_or(file);
    if a.is_empty() || stem.is_empty() {
        return false;
    }
    if let Some((family, _)) = a.split_once('!') {
        let Some((name, publisher)) = family.rsplit_once('_').filter(|(n, p)| !n.is_empty() && !p.is_empty()) else { return false };
        let (head, tail) = (format!("{name}_"), format!("_{publisher}"));
        return p.split('\\').any(|d| d.starts_with(&head) && d.ends_with(&tail));
    }
    if super::hashed(aumid.trim()) {
        return HASHED_EXES.contains(&stem);
    }
    let last = a.rsplit('\\').next().unwrap_or(&a);
    last.strip_suffix(".exe").unwrap_or(last) == stem
}

/// A requested level: 0..=100, nothing above (u8 already refuses negatives).
fn check(level: Option<u8>) -> Result<(), String> {
    match level {
        Some(l) if l > 100 => Err("Volume must be between 0 and 100".into()),
        _ => Ok(()),
    }
}

fn percent(scalar: f32) -> u8 {
    (scalar.clamp(0.0, 1.0) * 100.0).round() as u8
}

mod core_audio {
    use super::percent;
    use windows::core::{Interface, Result, PWSTR};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eMultimedia, eRender, AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume,
        MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};

    /// COM for this call on this (blocking-pool) thread; uninitialized when dropped if this call initialized it.
    struct Com(bool);
    impl Com {
        fn new() -> Self {
            Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
        }
    }
    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn exe(pid: u32) -> Option<String> {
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

    /// The app's audio sessions on every active output device (an app can have several, all are set).
    fn app_sessions(en: &IMMDeviceEnumerator, aumid: &str) -> Result<Vec<ISimpleAudioVolume>> {
        let mut out = vec![];
        let devices = unsafe { en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
        for i in 0..unsafe { devices.GetCount()? } {
            let Ok(list) = (unsafe { devices.Item(i).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)).and_then(|m| m.GetSessionEnumerator()) }) else {
                continue;
            };
            for j in 0..unsafe { list.GetCount().unwrap_or(0) } {
                let Ok(ctl) = (unsafe { list.GetSession(j) }) else { continue };
                if unsafe { ctl.GetState() }.is_ok_and(|s| s == AudioSessionStateExpired) {
                    continue;
                }
                let Ok(pid) = ctl.cast::<IAudioSessionControl2>().and_then(|c| unsafe { c.GetProcessId() }) else { continue };
                if pid != 0 && exe(pid).is_some_and(|p| super::matches(aumid, &p, pid)) {
                    if let Ok(v) = ctl.cast::<ISimpleAudioVolume>() {
                        out.push(v);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Sets what is given and reads back (level, muted, is the app's own volume).
    pub fn apply(aumid: Option<&str>, level: Option<u8>, muted: Option<bool>) -> Result<(u8, bool, bool)> {
        let _com = Com::new();
        let en: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let apps = match aumid {
            Some(a) => app_sessions(&en, a)?,
            None => vec![],
        };
        let scalar = level.map(|l| f32::from(l) / 100.0);
        unsafe {
            if let Some(first) = apps.first() {
                for v in &apps {
                    if let Some(s) = scalar {
                        v.SetMasterVolume(s, std::ptr::null())?;
                    }
                    if let Some(m) = muted {
                        v.SetMute(m, std::ptr::null())?;
                    }
                }
                return Ok((percent(first.GetMasterVolume()?), first.GetMute()?.as_bool(), true));
            }
            let ep: IAudioEndpointVolume = en.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)?;
            if let Some(s) = scalar {
                ep.SetMasterVolumeLevelScalar(s, std::ptr::null())?;
            }
            if let Some(m) = muted {
                ep.SetMute(m, std::ptr::null())?;
            }
            Ok((percent(ep.GetMasterVolumeLevelScalar()?), ep.GetMute()?.as_bool(), false))
        }
    }
}

/// Test-only (isolated instance, NF-3): an in-memory volume; real audio is never touched.
static FAKE: Mutex<(u8, bool)> = Mutex::new((60, false));

async fn volume(app: AppHandle, level: Option<u8>, muted: Option<bool>) -> Result<Volume, String> {
    check(level)?;
    if let Some(list) = super::fake() {
        let mut f = FAKE.lock().unwrap();
        *f = (level.unwrap_or(f.0), muted.unwrap_or(f.1));
        let name = list.into_iter().next().map(|np| np.app);
        let target = if name.is_some() { "app" } else { "system" };
        return Ok(Volume { level: f.0, muted: f.1, target, app_name: name.unwrap_or_else(|| "System".into()) });
    }
    let aumid = super::current(&app).map(|s| super::current_app(&s)).filter(|a| !a.is_empty());
    let name = aumid.as_deref().map(super::friendly_app);
    let (level, muted, own) = tauri::async_runtime::spawn_blocking(move || core_audio::apply(aumid.as_deref(), level, muted))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Volume: {e}"))?;
    Ok(if own {
        Volume { level, muted, target: "app", app_name: name.unwrap_or_default() }
    } else {
        Volume { level, muted, target: "system", app_name: "System".into() }
    })
}

/// The current media session's app volume, or the system volume when that app has no audio session.
#[tauri::command]
pub async fn media_volume_get(app: AppHandle) -> Result<Volume, String> {
    volume(app, None, None).await
}

/// Sets the volume (0..=100, above is refused) and/or mute of what `media_volume_get` controls; returns the new state.
#[tauri::command]
pub async fn media_volume_set(app: AppHandle, level: Option<u8>, muted: Option<bool>) -> Result<Volume, String> {
    volume(app, level, muted).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_playing_app_to_its_process() {
        // Win32: the exe name, with or without ".exe" / a path, any case.
        assert!(matches("Spotify.exe", r"C:\Users\a\AppData\Roaming\Spotify\Spotify.exe", 1));
        assert!(matches("Chrome", r"C:\Program Files\Google\Chrome\Application\chrome.exe", 1));
        assert!(matches("MSEdge", r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", 1));
        assert!(matches(r"C:\Program Files\VideoLAN\VLC\vlc.exe", r"C:\Program Files\VideoLAN\VLC\vlc.exe", 1));
        assert!(!matches("Spotify.exe", r"C:\Program Files\Google\Chrome\Application\chrome.exe", 1));
        assert!(!matches("Chrome", r"C:\x\chromedriver.exe", 1), "whole names only");
        // Packaged: the package family's folder.
        let zune = r"C:\Program Files\WindowsApps\Microsoft.ZuneMusic_11.2408.8.0_x64__8wekyb3d8bbwe\Microsoft.Media.Player.exe";
        assert!(matches("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", zune, 1));
        assert!(matches("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", r"C:\Program Files\WindowsApps\SpotifyAB.SpotifyMusic_1.250.0.0_x64__zpdnekdrzrea0\Spotify.exe", 1));
        assert!(!matches("Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo", zune, 1), "another package");
        assert!(!matches("Microsoft.ZuneMusic_otherpublish!App", zune, 1), "another publisher");
        assert!(!matches("Spotify!App", r"C:\Spotify\Spotify.exe", 1), "a packaged id needs its folder");
        // Firefox family: a hashed id.
        assert!(matches("308046B0AF4A39CB", r"C:\Program Files\Mozilla Firefox\firefox.exe", 1));
        assert!(!matches("308046B0AF4A39CB", r"C:\Program Files\Google\Chrome\Application\chrome.exe", 1));
        // An id ending in the process id (seen live: YTM Revamped): that process only.
        assert!(matches("YtmRevamped.Gpui.20496", r"G:\YTM Revamped\ytm-revamped-gpui.exe", 20496));
        assert!(!matches("YtmRevamped.Gpui.20496", r"G:\YTM Revamped\ytm-revamped-gpui.exe", 20497));
        assert!(!matches("Spotify.exe", r"C:\x\other.exe", 0), "'exe' isn't a number");
        // Nothing to compare.
        assert!(!matches("", r"C:\a\b.exe", 1));
        assert!(!matches("Spotify.exe", "", 1));
    }

    #[test]
    fn levels_are_0_to_100() {
        assert!(check(None).is_ok());
        assert!(check(Some(0)).is_ok());
        assert!(check(Some(100)).is_ok());
        assert!(check(Some(101)).is_err());
        assert!(check(Some(255)).is_err());
        assert_eq!((percent(0.0), percent(0.555), percent(1.0), percent(1.2), percent(-0.1)), (0, 56, 100, 100, 0));
    }
}
