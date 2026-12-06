//! Media now-playing (M4): Windows SMTC (GlobalSystemMediaTransportControls), event-driven, no polling.

use crate::AppState;
use serde::Serialize;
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
    /// Current session and its MediaPropertiesChanged / PlaybackInfoChanged / TimelinePropertiesChanged tokens.
    sub: Mutex<Option<(Session, [Option<i64>; 3])>>,
    /// (app + title + artist, cover data URL): the thumbnail is decoded once per track, not on every timeline tick.
    cover: Mutex<(String, Option<String>)>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct NowPlaying {
    title: String,
    artist: String,
    album: String,
    app: String,
    playing: bool,
    can_prev: bool,
    can_next: bool,
    can_play_pause: bool,
    /// Album art as a small PNG data URL.
    cover: Option<String>,
    /// None when the player reports no timeline.
    timeline: Option<Timeline>,
}

/// Milliseconds; the frontend extrapolates `position` from `updated_at` (Unix ms, 0 = unknown) while playing.
#[derive(Serialize, Clone, Debug, PartialEq)]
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
    // Firefox-family browsers (Firefox, Zen, …) report a hashed id that can't be told apart reliably.
    if id.len() == 16 && id.chars().all(|c| c.is_ascii_hexdigit()) {
        return "Browser".into();
    }
    // "C:\...\App.exe" -> "App"; packaged "Vendor.App_hash!App" -> "App".
    let s = id.rsplit(['\\', '/']).next().unwrap_or(id);
    let s = s.rsplit('!').next().unwrap_or(s);
    let s = if s.to_ascii_lowercase().ends_with(".exe") { &s[..s.len() - 4] } else { s };
    s.to_string()
}

fn now_playing(title: String, artist: String, app_id: &str, status: Status, prev: bool, next: bool, toggle: bool) -> NowPlaying {
    NowPlaying {
        title,
        artist,
        album: String::new(),
        app: friendly_app(app_id),
        playing: status == Status::Playing,
        can_prev: prev,
        can_next: next,
        can_play_pause: toggle,
        cover: None,
        timeline: None,
    }
}

/// `fresh_cover`: the track's properties changed, so re-read the thumbnail even for the same title.
fn read(app: &AppHandle, s: &Session, fresh_cover: bool) -> windows::core::Result<NowPlaying> {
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
    np.album = props.AlbumTitle().map(|a| a.to_string()).unwrap_or_default();
    if let Ok(t) = s.GetTimelineProperties() {
        np.timeline = timeline(t.StartTime()?.Duration, t.EndTime()?.Duration, t.Position()?.Duration, t.LastUpdatedTime()?.UniversalTime);
    }
    let key = format!("{app_id}\n{}\n{}", np.title, np.artist);
    let cache = &app.state::<Media>().cover;
    let cached = { cache.lock().unwrap().clone() };
    np.cover = if !fresh_cover && cached.0 == key {
        cached.1
    } else {
        // Decoded outside the lock; a racing reader at worst decodes the same thumbnail twice.
        let c = cover(&props);
        *cache.lock().unwrap() = (key, c.clone());
        c
    };
    Ok(np)
}

fn current(app: &AppHandle) -> Option<Session> {
    // GetCurrentSession errors when there is none.
    app.state::<Media>().mgr.get()?.GetCurrentSession().ok()
}

fn snapshot(app: &AppHandle, fresh_cover: bool) -> Result<Option<NowPlaying>, String> {
    current(app).map(|s| read(app, &s, fresh_cover)).transpose().map_err(|e| e.to_string())
}

fn emit(app: &AppHandle, fresh_cover: bool) {
    match snapshot(app, fresh_cover) {
        Ok(np) => {
            let _ = app.emit("media-changed", np);
        }
        Err(err) => eprintln!("media: {err}"),
    }
}

/// Moves the per-session subscriptions to the current session (or none), then emits.
fn resubscribe(app: &AppHandle) {
    {
        let media = app.state::<Media>();
        let mut sub = media.sub.lock().unwrap();
        if let Some((s, [a, b, c])) = sub.take() {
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
        if let Some(s) = current(app) {
            // Handlers only read state (never this lock), so a callback racing this swap can't deadlock.
            let (a1, a2, a3) = (app.clone(), app.clone(), app.clone());
            let a = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                emit(&a1, true);
                Ok(())
            })).ok();
            let b = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                emit(&a2, false);
                Ok(())
            })).ok();
            let c = s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                emit(&a3, false);
                Ok(())
            })).ok();
            *sub = Some((s, [a, b, c]));
        }
    }
    emit(app, false);
}

pub fn setup(app: &AppHandle) {
    app.manage(Media::default());
    if !app.state::<AppState>().config.lock().unwrap().enabled("media") {
        return;
    }
    let app = app.clone();
    // Off the (STA) main thread: RequestAsync is awaited with a blocking get().
    std::thread::spawn(move || {
        let mgr = match SessionManager::RequestAsync().and_then(|op| op.get()) {
            Ok(m) => m,
            Err(err) => return eprintln!("media: SMTC unavailable: {err}"),
        };
        let a = app.clone();
        // Registered for the app's lifetime; the process exit releases it.
        if let Err(err) = mgr.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            resubscribe(&a);
            Ok(())
        })) {
            eprintln!("media: CurrentSessionChanged: {err}");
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
    snapshot(&app, false)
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
    fn maps_state() {
        let np = now_playing("Song".into(), "Band".into(), "Spotify.exe", Status::Playing, false, true, true);
        assert_eq!(
            np,
            NowPlaying {
                title: "Song".into(),
                artist: "Band".into(),
                album: String::new(),
                app: "Spotify".into(),
                playing: true,
                can_prev: false,
                can_next: true,
                can_play_pause: true,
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
    fn fits_cover() {
        assert_eq!(fit(300, 300, 128), (128, 128));
        assert_eq!(fit(1280, 720, 128), (128, 72));
        assert_eq!(fit(720, 1280, 128), (72, 128));
        assert_eq!(fit(64, 48, 128), (64, 48));
        assert_eq!(fit(10_000, 1, 128), (128, 1));
    }
}
