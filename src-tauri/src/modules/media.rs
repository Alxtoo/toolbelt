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
    /// Session ids handed out this run (M6: never reused, so a stale row can't control another player).
    ids: Mutex<Ids<Session>>,
    /// Last emitted (current session, all sessions): an SMTC event that changes nothing isn't broadcast (L4).
    last: Mutex<Option<(Option<NowPlaying>, Vec<NowPlaying>)>>,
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

/// Session ids bound to session identity (`K`: the session object; plain values in tests).
struct Ids<K> {
    /// Live sessions and their ids.
    known: Vec<(K, String)>,
    /// Sessions seen per source app id this run.
    seen: HashMap<String, usize>,
}

impl<K> Default for Ids<K> {
    fn default() -> Self {
        Self { known: Vec::new(), seen: HashMap::new() }
    }
}

/// Ids for the live sessions `(session, source app id)`, in order. A session keeps its id while it lives; a new one
/// gets the app id if it is the first of that app this run, else `app#2`, `app#3`… An id is never given to another
/// session, so a control sent from a row of a closed session finds nothing instead of the session that took its place.
fn session_ids<K: PartialEq + Clone>(ids: &mut Ids<K>, live: &[(K, String)]) -> Vec<String> {
    let out = live
        .iter()
        .map(|(k, app)| {
            if let Some((_, id)) = ids.known.iter().find(|(x, _)| x == k) {
                return id.clone();
            }
            let n = ids.seen.entry(app.clone()).or_insert(0);
            *n += 1;
            let id = if *n == 1 { app.clone() } else { format!("{app}#{n}") };
            ids.known.push((k.clone(), id.clone()));
            id
        })
        .collect();
    ids.known.retain(|(k, _)| live.iter().any(|(x, _)| x == k));
    out
}

/// Every session with its id, the current one first.
fn sessions(app: &AppHandle) -> Vec<(String, Session)> {
    let media = app.state::<Media>();
    let Some(mgr) = media.mgr.get() else { return vec![] };
    let live: Vec<(Session, String)> = mgr.GetSessions().map(|v| v.into_iter().map(|s| { let a = current_app(&s); (s, a) }).collect()).unwrap_or_default();
    let ids = session_ids(&mut media.ids.lock().unwrap(), &live);
    let app_ids: Vec<String> = live.iter().map(|(_, a)| a.clone()).collect();
    let mut v: Vec<(String, Session)> = ids.into_iter().zip(live.into_iter().map(|(s, _)| s)).collect();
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
fn snapshot(app: &AppHandle) -> Result<Option<NowPlaying>, String> {
    let Some(cur) = current(app) else { return Ok(None) };
    let first = sessions(app).into_iter().next().filter(|(_, s)| *s == cur || current_app(s) == current_app(&cur));
    let (id, s) = first.unwrap_or_else(|| (current_app(&cur), cur));
    read(app, &s, &id, false).map(Some).map_err(|e| e.to_string())
}

fn current_app(s: &Session) -> String {
    s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default()
}

/// All sessions, the current one first. A session that fails to read (e.g. closing) is skipped.
fn snapshot_all(app: &AppHandle) -> Vec<NowPlaying> {
    sessions(app).iter().filter_map(|(id, s)| read(app, s, id, false).ok()).collect()
}

/// Rebuilds both snapshots and emits the ones that changed since the last emit.
fn emit(app: &AppHandle) {
    let cur = snapshot(app).map_err(|err| crate::logln!("media: {err}")).ok();
    let all = snapshot_all(app);
    let media = app.state::<Media>();
    let mut last = media.last.lock().unwrap();
    let (old_cur, old_all) = last.take().unzip();
    // No payloads (R2-02): any window can listen, and a cached "current" can be stale; each window re-reads what it may
    // (media_state, media_sessions). Emitted under the lock, so two racing events can't arrive out of order.
    if let Some(c) = &cur {
        if old_cur.as_ref() != Some(c) {
            let _ = app.emit("media-changed", ());
        }
    }
    if old_all.as_ref() != Some(&all) {
        let _ = app.emit("media-sessions-changed", ());
    }
    *last = Some((cur.or(old_cur).flatten(), all));
}

/// One session's own event: re-reads only that session (`fresh`: its track changed, re-read the cover) and emits
/// the snapshots it changes. Falls back to a full rebuild when it isn't in the last snapshot.
fn emit_one(app: &AppHandle, id: &str, s: &Session, fresh: bool) {
    // A session that fails to read is closing; SessionsChanged follows.
    let Ok(np) = read(app, s, id, fresh) else { return };
    let media = app.state::<Media>();
    let mut last = media.last.lock().unwrap();
    let Some((cur, all)) = last.as_mut() else { return };
    let Some(slot) = all.iter_mut().find(|n| n.id == id) else {
        drop(last);
        return emit(app);
    };
    if *slot == np {
        return;
    }
    *slot = np.clone();
    if cur.as_ref().is_some_and(|c| c.id == id) {
        let _ = app.emit("media-changed", ());
        *cur = Some(np);
    }
    let _ = app.emit("media-sessions-changed", ());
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
            let ctx = || (app.clone(), id.clone(), s.clone());
            let (a1, i1, s1) = ctx();
            let a = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                emit_one(&a1, &i1, &s1, true);
                Ok(())
            })).ok();
            let (a2, i2, s2) = ctx();
            let b = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                emit_one(&a2, &i2, &s2, false);
                Ok(())
            })).ok();
            let (a3, i3, s3) = ctx();
            let c = s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                emit_one(&a3, &i3, &s3, false);
                Ok(())
            })).ok();
            subs.push((s, [a, b, c]));
        }
    }
    emit(app);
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
            emit(&a);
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
    snapshot(&app)
}

/// Every media session, the current one first: the snapshot the events maintain (R2-09), rebuilt only before the first.
#[tauri::command]
pub async fn media_sessions(app: AppHandle) -> R<Vec<NowPlaying>> {
    if let Some(f) = fake() {
        return Ok(f);
    }
    let kept = app.state::<Media>().last.lock().unwrap().as_ref().map(|(_, all)| all.clone());
    Ok(kept.unwrap_or_else(|| snapshot_all(&app)))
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
    fn session_ids_are_stable_and_never_reused() {
        let mut reg = Ids::default();
        let mut ids = |v: &[(u32, &str)]| session_ids(&mut reg, &v.iter().map(|(k, a)| (*k, a.to_string())).collect::<Vec<_>>());
        assert_eq!(ids(&[(1, "Spotify.exe"), (2, "Chrome"), (3, "Chrome"), (4, "MSEdge"), (5, "Chrome")]), ["Spotify.exe", "Chrome", "Chrome#2", "MSEdge", "Chrome#3"]);
        // M6: the first Chrome session closes; the others keep their ids, and "Chrome" now finds nothing.
        assert_eq!(ids(&[(3, "Chrome"), (1, "Spotify.exe"), (5, "Chrome")]), ["Chrome#2", "Spotify.exe", "Chrome#3"]);
        // A new session never takes a freed id.
        assert_eq!(ids(&[(6, "Chrome"), (3, "Chrome"), (7, "MSEdge")]), ["Chrome#4", "Chrome#2", "MSEdge#2"]);
        assert!(ids(&[]).is_empty());
        assert_eq!(ids(&[(8, "Spotify.exe")]), ["Spotify.exe#2"]);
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
