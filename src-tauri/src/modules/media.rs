//! Media now-playing (M4): Windows SMTC (GlobalSystemMediaTransportControls), event-driven, no polling.

use crate::AppState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode,
};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionMediaProperties as Props, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Security::Cryptography::CryptographicBuffer;

#[derive(Default)]
pub struct Media {
    mgr: OnceLock<SessionManager>,
    /// Every session with its MediaPropertiesChanged / PlaybackInfoChanged / TimelinePropertiesChanged tokens.
    subs: Mutex<Vec<(Session, [Option<i64>; 3])>>,
    /// Session id -> (title + artist, cover data URL): a thumbnail is decoded once per track, not on every timeline tick.
    covers: Mutex<HashMap<String, (String, Option<String>)>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct NowPlaying {
    /// Stable session id: the source app id, plus `#2`, `#3`… for further sessions of the same app.
    id: String,
    title: String,
    artist: String,
    album: String,
    app: String,
    playing: bool,
    can_prev: bool,
    can_next: bool,
    can_play_pause: bool,
    /// The timeline is draggable: the player allows seeking, reports a duration and isn't a browser (MD-3).
    can_seek: bool,
    /// Album art as a small PNG data URL.
    cover: Option<String>,
    /// None when the player reports no timeline.
    timeline: Option<Timeline>,
}

/// Milliseconds; the frontend extrapolates `position` from `updated_at` (Unix ms, 0 = unknown) while playing.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Timeline {
    position: i64,
    duration: i64,
    updated_at: i64,
}

/// SMTC times are 100 ns ticks; LastUpdatedTime counts them from 1601-01-01.
fn timeline(start: i64, end: i64, pos: i64, updated: i64) -> Option<Timeline> {
    const TICKS_PER_MS: i64 = 10_000;
    const MS_1601_TO_1970: i64 = 11_644_473_600_000;
    (end > start).then(|| Timeline {
        position: (pos - start).clamp(0, end - start) / TICKS_PER_MS,
        duration: (end - start) / TICKS_PER_MS,
        updated_at: if updated > 0 { updated / TICKS_PER_MS - MS_1601_TO_1970 } else { 0 },
    })
}

/// Scales (w, h) to fit in max x max, keeping the aspect ratio; never upscales.
fn fit(w: u32, h: u32, max: u32) -> (u32, u32) {
    let big = w.max(h);
    if big <= max {
        return (w.max(1), h.max(1));
    }
    (((w as u64 * max as u64) / big as u64).max(1) as u32, ((h as u64 * max as u64) / big as u64).max(1) as u32)
}

/// Decodes the SMTC thumbnail (any format WIC knows), downscales it to <= 128 px and re-encodes it as a PNG data URL.
fn cover(props: &Props) -> Option<String> {
    let load = || -> Result<String, Box<dyn std::error::Error>> {
        let stream = props.Thumbnail()?.OpenReadAsync()?.get()?;
        let dec = BitmapDecoder::CreateAsync(&stream)?.get()?;
        let (w, h) = fit(dec.PixelWidth()?, dec.PixelHeight()?, 128);
        let t = BitmapTransform::new()?;
        t.SetScaledWidth(w)?;
        t.SetScaledHeight(h)?;
        t.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
        let px = dec
            .GetPixelDataTransformedAsync(BitmapPixelFormat::Rgba8, BitmapAlphaMode::Straight, &t, ExifOrientationMode::IgnoreExifOrientation, ColorManagementMode::DoNotColorManage)?
            .get()?
            .DetachPixelData()?;
        let img = image::RgbaImage::from_raw(w, h, px.to_vec()).ok_or("bad pixel buffer")?;
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
        let b64 = CryptographicBuffer::EncodeToBase64String(&CryptographicBuffer::CreateFromByteArray(&png)?)?;
        Ok(format!("data:image/png;base64,{b64}"))
    };
    // No thumbnail (null reference) is the common "no cover" case, not worth logging.
    load().ok()
}

/// Source app id (AUMID or exe path) -> short display name.
pub fn friendly_app(id: &str) -> String {
    const KNOWN: &[(&str, &str)] = &[
        ("spotify", "Spotify"),
        ("ytm", "YouTube Music"),
        ("youtubemusic", "YouTube Music"),
        ("msedge", "Edge"),
        ("chrome", "Chrome"),
        ("firefox", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("vivaldi", "Vivaldi"),
        ("zunemusic", "Media Player"),
        ("zunevideo", "Movies & TV"),
        ("applemusic", "Apple Music"),
        ("itunes", "iTunes"),
        ("vlc", "VLC"),
        ("foobar2000", "foobar2000"),
    ];
    let l = id.to_ascii_lowercase();
    if let Some((_, n)) = KNOWN.iter().find(|(k, _)| l.contains(k)) {
        return n.to_string();
    }
    if hashed(id) {
        return "Browser".into();
    }
    // "C:\...\App.exe" -> "App"; packaged "Vendor.App_hash!App" -> "App".
    let s = id.rsplit(['\\', '/']).next().unwrap_or(id);
    let s = s.rsplit('!').next().unwrap_or(s);
    let s = if s.to_ascii_lowercase().ends_with(".exe") { &s[..s.len() - 4] } else { s };
    s.to_string()
}

/// Firefox-family browsers (Firefox, Zen, Floorp, …) report a hashed id (16 hex digits) that can't be told apart reliably.
fn hashed(id: &str) -> bool {
    id.len() == 16 && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// A web browser's session (exe path or AUMID). Their timeline stays read-only (MD-3): seeking a web page's
/// media from outside is unreliable. Electron players (YouTube Music, Spotify, …) are not browsers.
pub fn is_browser(id: &str) -> bool {
    // A word of the app name starting with one of these…
    const PREFIX: &[&str] = &[
        "chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "chromium", "thorium", "floorp", "librewolf", "waterfox",
        "yandex", "iexplore", "palemoon", "seamonkey", "thebrowsercompany", "mullvadbrowser", "torbrowser", "supermium",
    ];
    // …or equal to one of these (too short to match as a prefix).
    const WORD: &[&str] = &["arc", "zen", "browser"];
    if hashed(id) {
        return true;
    }
    let l = id.to_ascii_lowercase();
    let name = l.rsplit(['\\', '/']).next().unwrap_or(&l);
    let name = name.strip_suffix(".exe").unwrap_or(name);
    name.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| WORD.contains(&w) || PREFIX.iter().any(|p| w.starts_with(p)))
}

fn now_playing(title: String, artist: String, app_id: &str, status: Status, prev: bool, next: bool, toggle: bool) -> NowPlaying {
    NowPlaying {
        id: String::new(),
        title,
        artist,
        album: String::new(),
        app: friendly_app(app_id),
        playing: status == Status::Playing,
        can_prev: prev,
        can_next: next,
        can_play_pause: toggle,
        can_seek: false,
        cover: None,
        timeline: None,
    }
}

/// `fresh_cover`: the track's properties changed, so re-read the thumbnail even for the same title.
fn read(app: &AppHandle, s: &Session, id: &str, fresh_cover: bool) -> windows::core::Result<NowPlaying> {
    let props = s.TryGetMediaPropertiesAsync()?.get()?;
    let info = s.GetPlaybackInfo()?;
    let c = info.Controls()?;
    let toggle = c.IsPlayPauseToggleEnabled()? || c.IsPlayEnabled()? || c.IsPauseEnabled()?;
    let app_id = s.SourceAppUserModelId()?.to_string();
    let mut np = now_playing(
        props.Title()?.to_string(),
        props.Artist()?.to_string(),
        &app_id,
        info.PlaybackStatus()?,
        c.IsPreviousEnabled()?,
        c.IsNextEnabled()?,
        toggle,
    );
    np.id = id.to_string();
    np.album = props.AlbumTitle().map(|a| a.to_string()).unwrap_or_default();
    if let Ok(t) = s.GetTimelineProperties() {
        np.timeline = timeline(t.StartTime()?.Duration, t.EndTime()?.Duration, t.Position()?.Duration, t.LastUpdatedTime()?.UniversalTime);
    }
    np.can_seek = c.IsPlaybackPositionEnabled().unwrap_or(false) && np.timeline.as_ref().is_some_and(|t| t.duration > 0) && !is_browser(&app_id);
    let key = format!("{}\n{}", np.title, np.artist);
    let cache = &app.state::<Media>().covers;
    let cached = { cache.lock().unwrap().get(id).cloned() };
    np.cover = match cached {
        Some((k, c)) if !fresh_cover && k == key => c,
        _ => {
            // Decoded outside the lock; a racing reader at worst decodes the same thumbnail twice.
            let c = cover(&props);
            cache.lock().unwrap().insert(id.to_string(), (key, c.clone()));
            c
        }
    };
    Ok(np)
}

/// Session ids for these source app ids, in order: the app id, then `id#2`, `id#3`… for repeats.
// shortcut: repeats are numbered by SMTC order, so when the first of two Chrome tabs closes the other one's id changes
// (a control sent in that instant can miss); key on the session object if players with several sessions get common.
fn session_ids(app_ids: &[String]) -> Vec<String> {
    let mut seen = HashMap::<&str, usize>::new();
    app_ids
        .iter()
        .map(|a| {
            let n = seen.entry(a).or_insert(0);
            *n += 1;
            if *n == 1 { a.clone() } else { format!("{a}#{n}") }
        })
        .collect()
}

/// Every session with its id, the current one first.
fn sessions(app: &AppHandle) -> Vec<(String, Session)> {
    let media = app.state::<Media>();
    let Some(mgr) = media.mgr.get() else { return vec![] };
    let all: Vec<Session> = mgr.GetSessions().map(|v| v.into_iter().collect()).unwrap_or_default();
    let app_ids: Vec<String> = all.iter().map(|s| s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default()).collect();
    let mut v: Vec<(String, Session)> = session_ids(&app_ids).into_iter().zip(all).collect();
    // GetCurrentSession errors when there is none. Same object if possible, else the first session of that app.
    if let Ok(cur) = mgr.GetCurrentSession() {
        let aumid = cur.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
        let i = v.iter().position(|(_, s)| *s == cur).or_else(|| app_ids.iter().position(|a| *a == aumid));
        if let Some(i) = i {
            let c = v.remove(i);
            v.insert(0, c);
        }
    }
    v
}

fn current(app: &AppHandle) -> Option<Session> {
    app.state::<Media>().mgr.get()?.GetCurrentSession().ok()
}

/// The current session only (flyout, Overview), keyed like in `sessions`.
fn snapshot(app: &AppHandle, fresh: Option<&str>) -> Result<Option<NowPlaying>, String> {
    let Some(cur) = current(app) else { return Ok(None) };
    let first = sessions(app).into_iter().next().filter(|(_, s)| *s == cur || current_app(s) == current_app(&cur));
    let (id, s) = first.unwrap_or_else(|| (current_app(&cur), cur));
    read(app, &s, &id, fresh == Some(id.as_str())).map(Some).map_err(|e| e.to_string())
}

fn current_app(s: &Session) -> String {
    s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default()
}

/// All sessions, the current one first. A session that fails to read (e.g. closing) is skipped.
fn snapshot_all(app: &AppHandle, fresh: Option<&str>) -> Vec<NowPlaying> {
    sessions(app).iter().filter_map(|(id, s)| read(app, s, id, fresh == Some(id.as_str())).ok()).collect()
}

/// `fresh`: the session whose track properties changed (its cover is re-read).
fn emit(app: &AppHandle, fresh: Option<&str>) {
    match snapshot(app, fresh) {
        Ok(np) => {
            let _ = app.emit("media-changed", np);
        }
        Err(err) => crate::logln!("media: {err}"),
    }
    let _ = app.emit("media-sessions-changed", snapshot_all(app, fresh));
}

/// Drops every per-session subscription and subscribes to the current set of sessions, then emits.
fn resubscribe(app: &AppHandle) {
    {
        let media = app.state::<Media>();
        let mut subs = media.subs.lock().unwrap();
        for (s, [a, b, c]) in subs.drain(..) {
            if let Some(t) = a {
                let _ = s.RemoveMediaPropertiesChanged(t);
            }
            if let Some(t) = b {
                let _ = s.RemovePlaybackInfoChanged(t);
            }
            if let Some(t) = c {
                let _ = s.RemoveTimelinePropertiesChanged(t);
            }
        }
        let list = sessions(app);
        // Forget covers of sessions that are gone.
        media.covers.lock().unwrap().retain(|id, _| list.iter().any(|(i, _)| i == id));
        for (id, s) in list {
            // Handlers only read state (never this lock), so a callback racing this swap can't deadlock.
            let (a1, a2, a3) = (app.clone(), app.clone(), app.clone());
            let a = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                emit(&a1, Some(&id));
                Ok(())
            })).ok();
            let b = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                emit(&a2, None);
                Ok(())
            })).ok();
            let c = s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                emit(&a3, None);
                Ok(())
            })).ok();
            subs.push((s, [a, b, c]));
        }
    }
    emit(app, None);
}

/// Test-only: an isolated instance (`config::isolated`) never reads Windows' sessions; it shows the ones listed in
/// `<TOOLBELT_DATA_DIR>/fake-media.json` (a JSON array of `NowPlaying`, current first), or none.
fn fake() -> Option<Vec<NowPlaying>> {
    let dir = crate::config::isolated_dir()?;
    let list = std::fs::read_to_string(dir.join("fake-media.json")).ok().and_then(|s| {
        serde_json::from_str(&s).map_err(|e| crate::logln!("media: fake-media.json: {e}")).ok()
    });
    Some(list.unwrap_or_default())
}

pub fn setup(app: &AppHandle) {
    app.manage(Media::default());
    if crate::config::isolated() || !app.state::<AppState>().config.lock().unwrap().enabled("media") {
        return;
    }
    let app = app.clone();
    // Off the (STA) main thread: RequestAsync is awaited with a blocking get().
    std::thread::spawn(move || {
        let mgr = match SessionManager::RequestAsync().and_then(|op| op.get()) {
            Ok(m) => m,
            Err(err) => return crate::logln!("media: SMTC unavailable: {err}"),
        };
        let a = app.clone();
        // Registered for the app's lifetime; the process exit releases it.
        if let Err(err) = mgr.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            emit(&a, None);
            Ok(())
        })) {
            crate::logln!("media: CurrentSessionChanged: {err}");
        }
        let a = app.clone();
        if let Err(err) = mgr.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            resubscribe(&a);
            Ok(())
        })) {
            crate::logln!("media: SessionsChanged: {err}");
        }
        let _ = app.state::<Media>().mgr.set(mgr);
        resubscribe(&app);
    });
}

// ---------- commands ----------
// async: they run on the async runtime, not the main thread, since the WinRT calls block on get().

type R<T> = Result<T, String>;

fn control(app: &AppHandle, f: impl Fn(&Session) -> windows::core::Result<bool>) -> R<()> {
    let s = current(app).ok_or("Nothing is playing")?;
    match f(&s) {
        Ok(true) => Ok(()),
        Ok(false) => Err("The player ignored the command".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// None when no media session exists (or the module is off).
#[tauri::command]
pub async fn media_state(app: AppHandle) -> R<Option<NowPlaying>> {
    if let Some(f) = fake() {
        return Ok(f.into_iter().next());
    }
    snapshot(&app, None)
}

/// Every media session, the current one first.
#[tauri::command]
pub async fn media_sessions(app: AppHandle) -> R<Vec<NowPlaying>> {
    if let Some(f) = fake() {
        return Ok(f);
    }
    Ok(snapshot_all(&app, None))
}

/// `action`: play_pause | next | prev, on the session with this id.
#[tauri::command]
pub async fn media_control(app: AppHandle, id: String, action: String) -> R<()> {
    let s = sessions(&app).into_iter().find(|(i, _)| *i == id).map(|(_, s)| s).ok_or("That player is gone")?;
    let r = match action.as_str() {
        "play_pause" => s.TryTogglePlayPauseAsync().and_then(|op| op.get()),
        "next" => s.TrySkipNextAsync().and_then(|op| op.get()),
        "prev" => s.TrySkipPreviousAsync().and_then(|op| op.get()),
        _ => return Err(format!("Unknown media action: {action}")),
    };
    match r {
        Ok(true) => Ok(()),
        Ok(false) => Err("The player ignored the command".into()),
        Err(err) => Err(err.to_string()),
    }
}

/// Seeks the session with this id to `position` ms from the track start. Refused where the bar is read-only (`can_seek`).
#[tauri::command]
pub async fn media_seek(app: AppHandle, id: String, position: i64) -> R<()> {
    let s = sessions(&app).into_iter().find(|(i, _)| *i == id).map(|(_, s)| s).ok_or("That player is gone")?;
    let seek = || -> windows::core::Result<Option<bool>> {
        let c = s.GetPlaybackInfo()?.Controls()?;
        let t = s.GetTimelineProperties()?;
        let (start, end) = (t.StartTime()?.Duration, t.EndTime()?.Duration);
        if is_browser(&s.SourceAppUserModelId()?.to_string()) || !c.IsPlaybackPositionEnabled()? || end <= start {
            return Ok(None);
        }
        // Ticks of 100 ns, from the timeline's start.
        Ok(Some(s.TryChangePlaybackPositionAsync((start + position.max(0) * 10_000).min(end))?.get()?))
    };
    match seek() {
        Ok(Some(true)) => Ok(()),
        Ok(None) => Err("This player can't seek".into()),
        Ok(Some(false)) => Err("The player ignored the command".into()),
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command]
pub async fn media_play_pause(app: AppHandle) -> R<()> {
    control(&app, |s| s.TryTogglePlayPauseAsync()?.get())
}

#[tauri::command]
pub async fn media_next(app: AppHandle) -> R<()> {
    control(&app, |s| s.TrySkipNextAsync()?.get())
}

#[tauri::command]
pub async fn media_prev(app: AppHandle) -> R<()> {
    control(&app, |s| s.TrySkipPreviousAsync()?.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendly_names() {
        for (id, want) in [
            ("Spotify.exe", "Spotify"),
            ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "Spotify"),
            ("MSEdge", "Edge"),
            ("YtmRevamped.Gpui.37212", "YouTube Music"),
            ("Chrome", "Chrome"),
            ("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "Media Player"),
            ("C:\\Program Files\\Foo\\FooPlayer.EXE", "FooPlayer"),
            ("Vendor.Thing_abc123!App", "App"),
            ("308046B0AF4A39CB", "Browser"),
            ("", ""),
        ] {
            assert_eq!(friendly_app(id), want, "{id}");
        }
    }

    #[test]
    fn browsers_are_told_apart_from_players() {
        for id in [
            "Chrome",
            "MSEdge",
            "308046B0AF4A39CB", // Firefox, Zen, Floorp…: hashed
            "Opera GXStable",
            "brave",
            "Brave.QZLPHJ2A4VN6EYJVKWZYMLCMHQ",
            r"C:\Program Files\Vivaldi\Application\vivaldi.exe",
            "TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc",
            "app.zen-browser.zen",
            "Chromium.ZE4TPFNSBHGH6PFLMIH4XQMFWM",
            "Thorium",
            r"C:\Users\me\AppData\Local\Yandex\YandexBrowser\Application\browser.exe",
            r"C:\Program Files\LibreWolf\librewolf.exe",
            "Chrome._crx_cinhimbnkkaeohfg", // a PWA is still the browser's session
        ] {
            assert!(is_browser(id), "{id} is a browser");
        }
        for id in [
            "Spotify.exe",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            "AppleInc.AppleMusicWin_nzyj5cx40ttak!App",
            "YtmRevamped.Gpui.37212",
            "com.github.th-ch.youtube-music",
            "com.squirrel.TIDAL.TIDAL",
            "Deezer.62021768415AF_q7m17pa7q8kj0!Deezer.Music",
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
            r"C:\Program Files\VideoLAN\VLC\vlc.exe",
            "foobar2000.exe",
            "",
        ] {
            assert!(!is_browser(id), "{id} is a player");
        }
    }

    #[test]
    fn maps_state() {
        let np = now_playing("Song".into(), "Band".into(), "Spotify.exe", Status::Playing, false, true, true);
        assert_eq!(
            np,
            NowPlaying {
                id: String::new(),
                title: "Song".into(),
                artist: "Band".into(),
                album: String::new(),
                app: "Spotify".into(),
                playing: true,
                can_prev: false,
                can_next: true,
                can_play_pause: true,
                can_seek: false,
                cover: None,
                timeline: None,
            }
        );
        for st in [Status::Paused, Status::Stopped, Status::Changing, Status::Opened, Status::Closed] {
            assert!(!now_playing(String::new(), String::new(), "", st, true, true, true).playing, "{st:?}");
        }
    }

    #[test]
    fn maps_timeline() {
        const S: i64 = 10_000_000; // ticks per second
        // 2024-01-01T00:00:00Z as FILETIME ticks -> Unix ms.
        let t = timeline(0, 240 * S, 30 * S, 133_485_408_000_000_000).unwrap();
        assert_eq!(t, Timeline { position: 30_000, duration: 240_000, updated_at: 1_704_067_200_000 });
        // Non-zero start, position clamped into [start, end].
        assert_eq!(timeline(10 * S, 70 * S, 5 * S, 0).unwrap(), Timeline { position: 0, duration: 60_000, updated_at: 0 });
        assert_eq!(timeline(10 * S, 70 * S, 99 * S, 0).unwrap().position, 60_000);
        // No timeline from the player.
        assert_eq!(timeline(0, 0, 0, 0), None);
        assert_eq!(timeline(5, 5, 0, 0), None);
    }

    #[test]
    fn session_ids_are_stable_and_unique() {
        let ids = |v: &[&str]| session_ids(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(ids(&["Spotify.exe", "Chrome", "Chrome", "MSEdge", "Chrome"]), ["Spotify.exe", "Chrome", "Chrome#2", "MSEdge", "Chrome#3"]);
        assert!(ids(&[]).is_empty());
    }

    #[test]
    fn fits_cover() {
        assert_eq!(fit(300, 300, 128), (128, 128));
        assert_eq!(fit(1280, 720, 128), (128, 72));
        assert_eq!(fit(720, 1280, 128), (72, 128));
        assert_eq!(fit(64, 48, 128), (64, 48));
        assert_eq!(fit(10_000, 1, 128), (128, 1));
    }
}
