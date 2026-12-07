mod about;
mod backup;
mod config;
mod data;
mod log;
mod modules;
mod tray;
mod updates;

pub use tray::{set_status, Level};

use config::Config;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, Monitor, PhysicalPosition, PhysicalSize, State, WebviewWindow, WindowEvent, Wry};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as _};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

pub struct Db(pub Mutex<Connection>);

pub struct AppState {
    pub config: Mutex<Config>,
    /// Window that was in the foreground before the flyout opened (paste target).
    pub prev_foreground: AtomicIsize,
    flyout_hidden_at: Mutex<Option<Instant>>,
    last_double_click: Mutex<Option<Instant>>,
    click_gen: AtomicU64,
    /// Config field -> why its hotkey isn't registered (see FieldErrors).
    hotkey_errors: Mutex<FieldErrors>,
}

struct AutostartItem(CheckMenuItem<Wry>);

fn since(t: &Mutex<Option<Instant>>) -> Duration {
    t.lock().unwrap().map(|t| t.elapsed()).unwrap_or(Duration::MAX)
}

/// Foreground window if it belongs to another process, else 0.
fn foreign_foreground() -> isize {
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    unsafe {
        let h = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == GetCurrentProcessId() { 0 } else { h.0 as isize }
    }
}

const FLYOUT_SIZE: (f64, f64) = (380.0, 560.0);
const MAIN_SIZE: (f64, f64) = (900.0, 560.0);

/// Physical (x, y, w, h) of the flyout on a monitor with this work area (physical x, y, w, h) and
/// scale: logical FLYOUT_SIZE, bottom-right with a 12 px margin, clamped inside the work area.
fn flyout_rect(wa: (i32, i32, u32, u32), scale: f64) -> (i32, i32, u32, u32) {
    let px = |v: f64| (v * scale).round() as i32;
    let (w, h) = (px(FLYOUT_SIZE.0).min(wa.2 as i32), px(FLYOUT_SIZE.1).min(wa.3 as i32));
    let x = (wa.0 + wa.2 as i32 - w - px(12.0)).max(wa.0);
    let y = (wa.1 + wa.3 as i32 - h - px(12.0)).max(wa.1);
    (x, y, w as u32, h as u32)
}

/// Sizes and places the flyout for monitor `m`. Sizes are always derived from `m`'s scale: the window
/// may have been created on (or still sit on) a monitor with another DPI (e.g. a 150% screen).
fn place_flyout(w: &WebviewWindow, m: &Monitor) {
    let (wa, s) = (m.work_area(), m.scale_factor());
    let (x, y, cw, ch) = flyout_rect((wa.position.x, wa.position.y, wa.size.width, wa.size.height), s);
    // Move first: crossing monitors makes Windows rescale the window; the explicit size then wins.
    let _ = w.set_position(PhysicalPosition::new(x, y));
    let _ = w.set_size(PhysicalSize::new(cw, ch));
    let _ = w.set_position(PhysicalPosition::new(x, y));
}

/// The monitor under the cursor (the tray's for a tray click; where you work for the hotkey), else the primary one.
fn target_monitor(app: &AppHandle) -> Option<Monitor> {
    let at_cursor = app.cursor_position().ok().and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten());
    at_cursor.or_else(|| app.primary_monitor().ok().flatten())
}

pub fn show_flyout(app: &AppHandle) {
    show_flyout_on(app, target_monitor(app));
}

fn show_flyout_on(app: &AppHandle, monitor: Option<Monitor>) {
    let Some(w) = app.get_webview_window("flyout") else { return };
    // H2: set on every open, 0 when Toolbelt itself had focus (no stale target from an earlier open).
    app.state::<AppState>().prev_foreground.store(foreign_foreground(), Ordering::SeqCst);
    // Bottom-right of the work area, i.e. just above the tray on a bottom taskbar.
    if let Some(m) = monitor {
        place_flyout(&w, &m);
    }
    let _ = w.show();
    let _ = w.set_focus();
    let _ = w.emit_to("flyout", "flyout-shown", ());
    shown(app, "flyout", true);
}

/// WebView2 keeps animating a hidden or minimized window (and still reports it visible), so the page is
/// told: it pauses the border beam while hidden (NF-1).
fn shown(app: &AppHandle, label: &str, on: bool) {
    let _ = app.emit_to(label, "window-visible", on);
}

pub(crate) fn hide_flyout_now(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("flyout") {
        let _ = w.hide();
        shown(app, "flyout", false);
    }
}

pub fn open_main_view(app: &AppHandle, view: Option<&str>) {
    hide_flyout_now(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        shown(app, "main", true);
        if let Some(v) = view {
            let _ = w.emit_to("main", "navigate", v);
        }
    }
}

fn on_tray_click(app: &AppHandle, e: TrayIconEvent) {
    let st = app.state::<AppState>();
    match e {
        TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, position, .. } => {
            // Windows sends Up after DoubleClick too; that one belongs to the double-click.
            if since(&st.last_double_click) < Duration::from_millis(400) {
                return;
            }
            let flyout_visible = app.get_webview_window("flyout").and_then(|w| w.is_visible().ok()).unwrap_or(false);
            // Clicking the tray blurs (and so hides) the flyout just before this event: treat as "was open".
            let was_open = flyout_visible || since(&st.flyout_hidden_at) < Duration::from_millis(300);
            let gen = st.click_gen.fetch_add(1, Ordering::SeqCst) + 1;
            // Wait briefly so a double-click can cancel the single-click action (no flyout flash).
            let delay = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }.min(300) as u64;
            let monitor = capture_click_monitor(position, |p| app.monitor_from_point(p.x, p.y).ok().flatten())
                .or_else(|| app.primary_monitor().ok().flatten());
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(delay));
                if app.state::<AppState>().click_gen.load(Ordering::SeqCst) == gen {
                    if was_open { hide_flyout_now(&app) } else { show_flyout_on(&app, monitor) }
                }
            });
        }
        TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => {
            st.click_gen.fetch_add(1, Ordering::SeqCst);
            *st.last_double_click.lock().unwrap() = Some(Instant::now());
            open_main_view(app, None);
        }
        _ => {}
    }
}

// Resolve at receipt, using the event position; delayed work never samples the cursor again.
fn capture_click_monitor<T>(position: PhysicalPosition<f64>, resolve: impl FnOnce(PhysicalPosition<f64>) -> Option<T>) -> Option<T> {
    resolve(position)
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let autostart = app.autolaunch().is_enabled().unwrap_or(false);
    let auto_item = CheckMenuItem::with_id(app, "autostart", "Start with Windows", true, autostart, None::<&str>)?;
    let awake_item = CheckMenuItem::with_id(app, "awake", "Keep awake", true, false, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Open Toolbelt", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let (sep1, sep2) = (PredefinedMenuItem::separator(app)?, PredefinedMenuItem::separator(app)?);
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = vec![&open, &settings, &sep1];
    if app.state::<AppState>().config.lock().unwrap().enabled("awake") {
        items.push(&awake_item);
        let _ = app.state::<modules::awake::Awake>().item.set(awake_item.clone());
    }
    items.extend([&auto_item as &dyn tauri::menu::IsMenuItem<Wry>, &sep2, &quit]);
    let menu = Menu::with_items(app, &items)?;
    app.manage(AutostartItem(auto_item));
    TrayIconBuilder::with_id(tray::TRAY_ID)
        .icon(app.default_window_icon().cloned().expect("app icon"))
        .tooltip("Toolbelt")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "open" => open_main_view(app, Some("overview")),
            "settings" => open_main_view(app, Some("settings")),
            "autostart" => {
                let item = &app.state::<AutostartItem>().0;
                let want = item.is_checked().unwrap_or(false);
                if set_autostart(app, want).is_err() {
                    let _ = item.set_checked(!want);
                }
            }
            "awake" => {
                let want = !modules::awake::get(app);
                if let Err(e) = modules::awake::set(app, want) {
                    crate::logln!("keep awake: {e}");
                    let _ = modules::awake::set(app, !want); // resync the check mark
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, e| on_tray_click(tray.app_handle(), e))
        .build(app)?;
    Ok(())
}

/// Config field -> message. Shown next to that field in Settings; "_" is for errors of no particular field.
type FieldErrors = BTreeMap<String, String>;

#[derive(PartialEq, Debug)]
struct Hotkey {
    field: &'static str,
    purpose: &'static str,
    keys: String,
}

/// Global hotkeys to register: the flyout, plus OCR / color picker when those modules are enabled.
fn hotkeys(c: &Config) -> Vec<Hotkey> {
    let h = |field, purpose, keys: &String| Hotkey { field, purpose, keys: keys.clone() };
    let mut v = vec![h("hotkey", "open the panel", &c.hotkey)];
    if c.enabled("ocr") {
        v.push(h("ocr_hotkey", "copy text from screen", &c.ocr_hotkey));
    }
    if c.enabled("colors") {
        v.push(h("color_hotkey", "pick a color", &c.color_hotkey));
    }
    v
}

fn in_use(h: &Hotkey) -> String {
    format!("{} ({}) is already used by another app", h.keys, h.purpose)
}

/// Hotkeys that can't be parsed, and both sides of a hotkey two Toolbelt actions share.
fn check_hotkeys(hs: &[Hotkey]) -> FieldErrors {
    let ids: Vec<Option<u32>> = hs.iter().map(|h| h.keys.parse::<Shortcut>().ok().map(|s| s.id())).collect();
    let mut errs = FieldErrors::new();
    for (i, h) in hs.iter().enumerate() {
        let shown = if h.keys.trim().is_empty() { "(empty)" } else { h.keys.as_str() };
        match ids[i] {
            None => drop(errs.insert(h.field.into(), format!("{shown} ({}) is not a valid hotkey (e.g. Ctrl+Alt+K)", h.purpose))),
            Some(id) => {
                if let Some(j) = (0..hs.len()).find(|&j| j != i && ids[j] == Some(id)) {
                    errs.insert(h.field.into(), format!("{shown} ({}) is also the hotkey to {}", h.purpose, hs[j].purpose));
                }
            }
        }
    }
    errs
}

/// Startup: registers every valid hotkey; failures stay visible in Settings (AppState::hotkey_errors).
fn register_hotkeys(app: &AppHandle, c: &Config) -> FieldErrors {
    let hs = hotkeys(c);
    let mut errs = check_hotkeys(&hs);
    for h in &hs {
        if !errs.contains_key(h.field) && app.global_shortcut().register(h.keys.as_str()).is_err() {
            errs.insert(h.field.into(), in_use(h));
        }
    }
    errs
}

/// Unregisters `off`, registers `on`. If one of `on` fails, undoes everything and names it.
fn swap_hotkeys(app: &AppHandle, off: &[&Hotkey], on: &[&Hotkey]) -> Result<(), FieldErrors> {
    let gs = app.global_shortcut();
    for h in off {
        let _ = gs.unregister(h.keys.as_str());
    }
    for (i, h) in on.iter().enumerate() {
        if gs.register(h.keys.as_str()).is_err() {
            for d in &on[..i] {
                let _ = gs.unregister(d.keys.as_str());
            }
            for h in off {
                let _ = gs.register(h.keys.as_str());
            }
            return Err(FieldErrors::from([(h.field.into(), in_use(h))]));
        }
    }
    Ok(())
}

fn hotkey_action(c: &Config, sc: &Shortcut) -> Option<&'static str> {
    hotkeys(c).into_iter().find(|h| h.keys.parse::<Shortcut>().is_ok_and(|s| s.id() == sc.id())).map(|h| h.field)
}

fn on_hotkey(app: &AppHandle, sc: &Shortcut) {
    let action = hotkey_action(&app.state::<AppState>().config.lock().unwrap(), sc);
    match action {
        Some("ocr_hotkey") => modules::ocr::start(app),
        Some("color_hotkey") => modules::colors::start(app),
        Some("hotkey") => show_flyout(app),
        _ => {},
    }
}

fn set_autostart(app: &AppHandle, on: bool) -> Result<(), String> {
    let al = app.autolaunch();
    let r = if on { al.enable() } else { al.disable() };
    r.map_err(|e| e.to_string())
}

// ---------- core commands ----------

#[derive(Serialize, Deserialize, Clone)]
struct Settings {
    #[serde(flatten)]
    config: Config,
    start_with_windows: bool,
    /// Hotkeys that couldn't be registered (at startup or the last save). Output only.
    #[serde(default, skip_deserializing)]
    hotkey_errors: FieldErrors,
    /// The windows have a Windows backdrop (Acrylic/Mica) the page may show through. Output only.
    #[serde(default, skip_deserializing)]
    glass: bool,
}

fn settings(app: &AppHandle) -> Settings {
    let st = app.state::<AppState>();
    let (config, hotkey_errors) = (st.config.lock().unwrap().clone(), st.hotkey_errors.lock().unwrap().clone());
    Settings { config, start_with_windows: app.autolaunch().is_enabled().unwrap_or(false), hotkey_errors, glass: glass() }
}

#[tauri::command]
fn get_settings(app: AppHandle) -> Settings {
    settings(&app)
}

/// Tells both windows (theme, glass) after a save or a Windows transparency change.
pub fn settings_changed(app: &AppHandle) {
    let _ = app.emit("settings-changed", settings(app));
}

/// Windows 11: the build that has Mica and the system Acrylic backdrop.
fn win11() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let (mut buf, mut n) = ([0u16; 16], 32u32);
    let r = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"), w!("CurrentBuildNumber"), RRF_RT_REG_SZ, None,
            Some(buf.as_mut_ptr() as *mut _), Some(&mut n))
    };
    let s = String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1).min(buf.len())]);
    r.is_ok() && s.parse::<u32>().is_ok_and(|b| b >= 22000)
}

/// The backdrop shows: Windows 11 with "Transparency effects" on (a missing value means on). Otherwise
/// (Windows 10, transparency off: DWM paints a solid fallback) the page keeps its opaque colors.
fn glass() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let (mut v, mut n) = (1u32, 4u32);
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, tray::PERSONALIZE, w!("EnableTransparency"),
            RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut n))
    };
    win11() && (r.is_err() || v != 0)
}

/// Flyout: Acrylic, main: dark Mica, both with Windows 11 rounded corners (neither has a frame). Windows 10 gets neither.
fn apply_backdrops(app: &AppHandle) {
    use tauri::window::{Effect, EffectsBuilder};
    if !win11() {
        return;
    }
    for (label, effect) in [("flyout", Effect::Acrylic), ("main", Effect::MicaDark)] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.set_effects(EffectsBuilder::new().effect(effect).build());
        }
    }
    // Neither window has a Windows frame (main draws its own title bar): ask for the rounded corners explicitly.
    for label in ["flyout", "main"] {
        if let Some(Ok(h)) = app.get_webview_window(label).map(|w| w.hwnd()) {
            use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
            let pref = DWMWCP_ROUND;
            let _ = unsafe { DwmSetWindowAttribute(windows::Win32::Foundation::HWND(h.0), DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as *const _, 4) };
        }
    }
}

#[tauri::command]
fn set_theme(app: AppHandle, st: State<AppState>, theme: String) -> Result<(), String> {
    {
        let mut cur = st.config.lock().unwrap();
        let new = Config { theme: config::theme(&theme), ..cur.clone() };
        config::save(&new)?;
        *cur = new;
    }
    settings_changed(&app);
    Ok(())
}

/// `mail_address` is owned by mail_save/mail_forget and `theme` by set_theme (written under the same config
/// lock): the settings form may hold stale ones, so they are never taken from the input.
fn merge_settings(cur: &Config, mut new: Config) -> Config {
    new.history_limit = new.history_limit.max(1);
    new.mail_address = cur.mail_address.clone();
    new.theme = cur.theme.clone();
    new
}

/// What saving does to the hotkeys. Only changed ones are swapped, so an unrelated broken hotkey never blocks a save.
#[derive(Debug, PartialEq)]
struct HotkeyPlan<'a> {
    blocking: FieldErrors,  // errors in changed hotkeys: the save is refused
    kept: FieldErrors,      // errors in unchanged hotkeys: shown, not blocking
    off: Vec<&'a Hotkey>,   // registered old hotkeys to drop
    on: Vec<&'a Hotkey>,    // changed hotkeys to register
    retry: Vec<&'a Hotkey>, // unchanged hotkeys that failed before (e.g. the other app is gone, or a duplicate was fixed)
}

fn plan_hotkeys<'a>(old: &'a [Hotkey], new: &'a [Hotkey], failed: &FieldErrors) -> HotkeyPlan<'a> {
    let check = check_hotkeys(new);
    let changed = |h: &Hotkey| !old.contains(h);
    let (blocking, kept) = check.into_iter().partition(|(f, _)| new.iter().any(|h| h.field == f && changed(h)));
    let kept: FieldErrors = kept;
    HotkeyPlan {
        off: old.iter().filter(|h| !new.contains(h) && !failed.contains_key(h.field)).collect(),
        on: new.iter().filter(|h| changed(h)).collect(),
        retry: new.iter().filter(|h| !changed(h) && failed.contains_key(h.field) && !kept.contains_key(h.field)).collect(),
        blocking,
        kept,
    }
}

#[tauri::command]
fn save_settings(app: AppHandle, st: State<AppState>, settings: Settings) -> Result<(), FieldErrors> {
    let general = |e: String| FieldErrors::from([("_".to_string(), e)]);
    {
        // One read-modify-write under the config lock: a concurrent mail commit can't be undone.
        let mut cur = st.config.lock().unwrap();
        let new = merge_settings(&cur, settings.config);
        let (old_hs, new_hs) = (hotkeys(&cur), hotkeys(&new));
        let mut failed = st.hotkey_errors.lock().unwrap();
        let p = plan_hotkeys(&old_hs, &new_hs, &failed);
        if !p.blocking.is_empty() {
            return Err(p.blocking);
        }
        swap_hotkeys(&app, &p.off, &p.on)?;
        if let Err(e) = config::save(&new) {
            let _ = swap_hotkeys(&app, &p.on, &p.off); // rollback
            return Err(general(e));
        }
        let mut errs = p.kept;
        for h in p.retry {
            if app.global_shortcut().register(h.keys.as_str()).is_err() {
                errs.insert(h.field.into(), in_use(h));
            }
        }
        *failed = errs;
        drop(failed);
        *cur = new;
    }
    set_autostart(&app, settings.start_with_windows).map_err(general)?;
    let _ = app.state::<AutostartItem>().0.set_checked(settings.start_with_windows);
    settings_changed(&app);
    Ok(())
}

#[tauri::command]
fn open_main(app: AppHandle, view: Option<String>) {
    open_main_view(&app, view.as_deref());
}

#[tauri::command]
fn hide_flyout(app: AppHandle) {
    hide_flyout_now(&app);
}

pub fn run() {
    log::init(config::data_dir().join("logs"));
    let cfg = config::load();
    let conn = Connection::open(config::data_dir().join("toolbelt.db")).expect("open toolbelt.db");
    // BK-1: before any module migrates its tables.
    let backed_up = backup::at_startup(&conn, &backup::dir(&config::data_dir()), env!("CARGO_PKG_VERSION"), log::now_secs());
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show_flyout(app)))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .register_uri_scheme_protocol("tbimg", |_, req| modules::scratch::images::serve(req.uri().path()).map(std::borrow::Cow::Owned))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, sc, ev| {
                    if ev.state() == ShortcutState::Pressed {
                        on_hotkey(app, sc)
                    }
                })
                .build(),
        )
        .manage(Db(Mutex::new(conn)))
        .manage(backup::Startup(backed_up))
        .manage(tray::TrayStatus::default())
        .manage(modules::awake::Awake::default())
        .manage(about::Changelog::default())
        .manage(AppState {
            config: Mutex::new(cfg),
            prev_foreground: AtomicIsize::new(0),
            flyout_hidden_at: Mutex::new(None),
            last_double_click: Mutex::new(None),
            click_gen: AtomicU64::new(0),
            hotkey_errors: Mutex::new(FieldErrors::new()),
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            set_theme,
            open_main,
            hide_flyout,
            // modules: clipboard
            modules::clipboard::clip_list,
            modules::clipboard::clip_detail,
            modules::clipboard::clip_image,
            modules::clipboard::clip_delete,
            modules::clipboard::clip_pin,
            modules::clipboard::clip_copy,
            modules::clipboard::clip_paste,
            modules::clipboard::collection_list,
            modules::clipboard::collection_create,
            modules::clipboard::collection_rename,
            modules::clipboard::collection_delete,
            modules::clipboard::collection_add,
            modules::clipboard::collection_remove,
            // modules: timers
            modules::timers::timer_list,
            modules::timers::timer_add,
            modules::timers::timer_create,
            modules::timers::timer_extend,
            modules::timers::timer_pause,
            modules::timers::timer_resume,
            modules::timers::timer_cancel,
            modules::timers::timer_dismiss,
            modules::timers::timer_clear,
            // modules: mail
            modules::mail::mail_status,
            modules::mail::mail_copy,
            modules::mail::mail_save,
            modules::mail::mail_forget,
            // modules: media
            modules::media::media_state,
            modules::media::media_play_pause,
            modules::media::media_next,
            modules::media::media_prev,
            modules::media::media_sessions,
            modules::media::media_control,
            modules::media::media_seek,
            // modules: awake, scratch, ocr, colors
            modules::awake::awake_get,
            modules::awake::awake_set,
            modules::scratch::scratch_get,
            modules::scratch::scratch_set,
            modules::scratch::note_list,
            modules::scratch::note_get,
            modules::scratch::note_create,
            modules::scratch::note_update,
            modules::scratch::note_rename,
            modules::scratch::note_delete,
            modules::scratch::scratch_image_save,
            modules::scratch::scratch_export_md,
            modules::scratch::scratch_export_html,
            modules::scratch::scratch_copy_rich,
            modules::ocr::ocr_start,
            modules::colors::color_start,
            modules::colors::color_list,
            modules::colors::color_copy,
            modules::colors::color_clear,
            modules::colors::color_saved_list,
            modules::colors::color_save,
            modules::colors::color_saved_delete,
            updates::update_status,
            updates::update_check,
            updates::update_install,
            modules::convert::convert_history,
            modules::convert::convert_record,
            modules::convert::convert_delete,
            modules::convert::convert_clear,
            about::changelog,
            about::open_url,
            data::data_info,
            data::data_export,
            data::data_open,
            data::log_frontend_error,
        ])
        .setup(|app| {
            // Windows created on a monitor with another scale than the one their size was computed for
            // (e.g. launched from a 150% screen) start too small: re-apply the logical sizes there.
            for (label, (lw, lh)) in [("flyout", FLYOUT_SIZE), ("main", MAIN_SIZE)] {
                if let Some(w) = app.get_webview_window(label) {
                    let _ = w.set_size(LogicalSize::new(lw, lh));
                }
            }
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.center();
            }
            apply_backdrops(app.handle());
            build_tray(app)?;
            tray::setup(app.handle());
            let cfg = app.state::<AppState>().config.lock().unwrap().clone();
            let errs = register_hotkeys(app.handle(), &cfg);
            for e in errs.values() {
                crate::logln!("hotkeys: {e}");
            }
            *app.state::<AppState>().hotkey_errors.lock().unwrap() = errs;
            modules::clipboard::setup(app.handle()); // module registration
            modules::timers::setup(app.handle());
            modules::mail::setup(app.handle());
            modules::media::setup(app.handle());
            modules::scratch::setup(app.handle());
            modules::colors::setup(app.handle());
            modules::convert::setup(app.handle());
            updates::setup(app.handle());
            Ok(())
        })
        .on_window_event(|w, ev| match (w.label(), ev) {
            ("main", WindowEvent::CloseRequested { api, .. }) => {
                api.prevent_close();
                let _ = w.hide();
                shown(w.app_handle(), "main", false);
            }
            // Minimized or restored (from the taskbar too).
            ("main", WindowEvent::Resized(_)) => {
                shown(w.app_handle(), "main", w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false));
            }
            // Every way the flyout goes away (Esc, paste, OCR, a click outside) takes its focus.
            ("flyout", WindowEvent::Focused(false)) => {
                *w.state::<AppState>().flyout_hidden_at.lock().unwrap() = Some(Instant::now());
                let _ = w.hide();
                shown(w.app_handle(), "flyout", false);
            }
            // DPI change (moved across monitors, scaling changed): re-apply the logical size/position.
            // From another thread, so it runs after tao's own resize for this event instead of being overwritten by it.
            ("flyout", WindowEvent::ScaleFactorChanged { .. }) => {
                let Some(w) = w.app_handle().get_webview_window("flyout") else { return };
                std::thread::spawn(move || {
                    if let Ok(Some(m)) = w.current_monitor() {
                        place_flyout(&w, &m);
                    }
                });
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while building Toolbelt")
        .run(|_, event| {
            if let tauri::RunEvent::ExitRequested { api, .. } = event {
                if let Err(e) = modules::clipboard::shutdown_private() {
                    api.prevent_exit();
                    modules::clipboard::resume_private();
                    eprintln!("private clipboard cleanup: {e}");
                }
            } else if matches!(event, tauri::RunEvent::Exit) {
                let _ = modules::clipboard::shutdown_private();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_capture_hotkeys_do_not_intercept_flyout() {
        for field in ["ocr", "colors"] {
            let mut c = Config::default();
            c.modules.insert(field.into(), false);
            c.hotkey = if field == "ocr" { c.ocr_hotkey.clone() } else { c.color_hotkey.clone() };
            assert!(check_hotkeys(&hotkeys(&c)).is_empty());
            assert_eq!(hotkey_action(&c, &c.hotkey.parse().unwrap()), Some("hotkey"));
        }
        let c = Config::default();
        for h in hotkeys(&c) {
            assert_eq!(hotkey_action(&c, &h.keys.parse().unwrap()), Some(h.field));
        }
        assert_eq!(hotkey_action(&c, &"Ctrl+Alt+9".parse().unwrap()), None);
    }

    #[test]
    fn delayed_tray_action_keeps_the_click_monitor() {
        let cursor = std::cell::Cell::new(PhysicalPosition::new(-100.0, 100.0));
        let captured = capture_click_monitor(cursor.get(), |p| Some(if p.x < 0.0 { "left" } else { "right" }));
        cursor.set(PhysicalPosition::new(2000.0, 100.0));
        assert_eq!(captured, Some("left"));
        assert_eq!(capture_click_monitor(cursor.get(), |_| None::<()>), None);
    }

    #[test]
    fn flyout_rect_is_logical_and_clamped() {
        // 2560x1392 work area at 100%: 380x560 px, 12 px from the bottom-right corner.
        assert_eq!(flyout_rect((0, 0, 2560, 1392), 1.0), (2168, 820, 380, 560));
        // Left 4K monitor at 150% (negative origin): 570x840 px, 18 px margin.
        assert_eq!(flyout_rect((-3840, -351, 3840, 2088), 1.5), (-588, 879, 570, 840));
        // Work area smaller than the flyout: stays inside, top-left aligned.
        assert_eq!(flyout_rect((100, 50, 300, 400), 1.0), (100, 50, 300, 400));
    }

    fn cfg(panel: &str, ocr: &str, color: &str) -> Config {
        Config { hotkey: panel.into(), ocr_hotkey: ocr.into(), color_hotkey: color.into(), ..Config::default() }
    }

    #[test]
    fn hotkey_errors_name_the_key_and_its_purpose() {
        let e = check_hotkeys(&hotkeys(&cfg("Ctrl+Shift+Space", "Ctrl+Shift+Banana", "")));
        assert!(e["ocr_hotkey"].starts_with("Ctrl+Shift+Banana (copy text from screen) is not a valid hotkey"), "{e:?}");
        assert!(e["color_hotkey"].starts_with("(empty) (pick a color) is not a valid hotkey"), "{e:?}");
        assert!(!e.contains_key("hotkey"));
        // Same shortcut spelled differently: a duplicate, reported on both fields.
        let e = check_hotkeys(&hotkeys(&cfg("Ctrl+Alt+K", "alt+ctrl+k", "Ctrl+Alt+Shift+C")));
        assert_eq!(e["hotkey"], "Ctrl+Alt+K (open the panel) is also the hotkey to copy text from screen");
        assert_eq!(e["ocr_hotkey"], "alt+ctrl+k (copy text from screen) is also the hotkey to open the panel");
        assert_eq!(e.len(), 2);
        let h = &hotkeys(&cfg("", "Ctrl+Alt+Shift+T", ""))[1];
        assert_eq!(in_use(h), "Ctrl+Alt+Shift+T (copy text from screen) is already used by another app");
        // A disabled module's hotkey isn't checked or registered.
        let mut c = cfg("Ctrl+Shift+Space", "junk", "Ctrl+Alt+Shift+C");
        c.modules.insert("ocr".into(), false);
        assert!(check_hotkeys(&hotkeys(&c)).is_empty());
    }

    #[test]
    fn save_only_touches_changed_hotkeys() {
        let failed_ocr = FieldErrors::from([("ocr_hotkey".to_string(), "in use".to_string())]);
        let old = hotkeys(&cfg("Ctrl+Shift+Space", "Ctrl+Alt+Shift+T", "Ctrl+Alt+Shift+C"));
        // Only the color hotkey changes: the OCR one (taken by another app) is retried, never blocking.
        let new = hotkeys(&cfg("Ctrl+Shift+Space", "Ctrl+Alt+Shift+T", "Ctrl+Alt+Shift+P"));
        let p = plan_hotkeys(&old, &new, &failed_ocr);
        assert!(p.blocking.is_empty() && p.kept.is_empty());
        assert_eq!((p.off, p.on, p.retry), (vec![&old[2]], vec![&new[2]], vec![&new[1]]));
        // An unchanged hotkey that doesn't parse (hand-edited config) is shown but doesn't block.
        let old = hotkeys(&cfg("Ctrl+Shift+Space", "junk", "Ctrl+Alt+Shift+C"));
        let new = hotkeys(&cfg("Ctrl+Shift+Space", "junk", "Ctrl+Alt+Shift+P"));
        let p = plan_hotkeys(&old, &new, &FieldErrors::from([("ocr_hotkey".to_string(), "x".to_string())]));
        assert!(p.blocking.is_empty() && p.kept.contains_key("ocr_hotkey") && p.retry.is_empty());
        assert_eq!(p.off, vec![&old[2]], "a hotkey that never registered isn't unregistered");
        // A changed hotkey that duplicates another one blocks the save, on the changed field only.
        let new = hotkeys(&cfg("Ctrl+Alt+Shift+C", "junk", "Ctrl+Alt+Shift+C"));
        let p = plan_hotkeys(&old, &new, &FieldErrors::new());
        assert_eq!(p.blocking.keys().collect::<Vec<_>>(), vec!["hotkey"]);
        // Nothing changed: nothing to do.
        let p = plan_hotkeys(&old, &old, &FieldErrors::new());
        assert!(p.off.is_empty() && p.on.is_empty() && p.blocking.is_empty());
    }

    /// R2-01: a settings form loaded before a Gmail save can't put the old address back (or clear it).
    #[test]
    fn stale_settings_keep_mail_address() {
        let cur = Config { mail_address: "new@gmail.com".into(), ..Config::default() };
        let stale = Config { mail_address: "old@gmail.com".into(), history_limit: 0, hotkey: "Ctrl+Alt+K".into(), ..Config::default() };
        let m = merge_settings(&cur, stale);
        assert_eq!((m.mail_address.as_str(), m.history_limit, m.hotkey.as_str()), ("new@gmail.com", 1, "Ctrl+Alt+K"));
        assert_eq!(merge_settings(&cur, Config::default()).mail_address, "new@gmail.com", "an empty form field doesn't forget it either");
        let cur = Config { theme: "bold".into(), ..Config::default() };
        assert_eq!(merge_settings(&cur, Config::default()).theme, "bold", "a form loaded before set_theme keeps the new look");
    }
}
