mod about;
mod backup;
mod config;
mod data;
mod log;
mod modules;
mod search;
mod tray;
mod updates;

pub use tray::{set_status, Level};

use config::Config;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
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
    /// Window that was in the foreground before the flyout opened (paste target), per flyout session.
    pub paste: Mutex<PasteTarget>,
    flyout_hidden_at: Mutex<Option<Instant>>,
    last_double_click: Mutex<Option<Instant>>,
    click_gen: AtomicU64,
    /// Config field -> why its hotkey isn't registered (see FieldErrors).
    hotkey_errors: Mutex<FieldErrors>,
}

struct AutostartItem(CheckMenuItem<Wry>);

/// H2: the paste target belongs to one flyout session. Opening starts a session (its number goes to the page with
/// `flyout-shown`), dismissing ends it; clip_paste claims the target once, only for the session it was clicked in,
/// and carries that session to the end (R2-01): it hides the flyout only while the session is still open, and refocuses
/// or pastes only while no newer flyout has opened since.
#[derive(Default)]
pub struct PasteTarget {
    session: u64,
    hwnd: isize,
    open: bool,
}

impl PasteTarget {
    fn open(&mut self, hwnd: isize) -> u64 {
        self.session += 1;
        self.hwnd = hwnd;
        self.open = true;
        self.session
    }

    /// Ends the open session; a no-op when none is open (so the blur after a paste's own hide isn't a new event).
    fn end(&mut self) {
        if self.open {
            self.session += 1;
            self.hwnd = 0;
            self.open = false;
        }
    }

    /// The open session for the page (R2-04: a page that missed `flyout-shown`), 0 when none is open.
    pub fn current(&self) -> u64 {
        if self.open { self.session } else { 0 }
    }

    /// The target if `session` is the open one (0 when Toolbelt itself had focus, or already claimed); None when that
    /// session is over or was replaced.
    pub fn claim(&mut self, session: u64) -> Option<isize> {
        (self.open && session == self.session).then(|| std::mem::take(&mut self.hwnd))
    }

    /// Ends `session` if it is still the open one and returns the marker `unchanged` compares against; None otherwise.
    pub fn finish(&mut self, session: u64) -> Option<u64> {
        (self.open && session == self.session).then(|| {
            self.end();
            self.session
        })
    }

    /// No flyout opened since `finish` returned `marker`.
    pub fn unchanged(&self, marker: u64) -> bool {
        self.session == marker
    }
}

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
    // H2: a new session on every open, target 0 when Toolbelt itself had focus (no stale target from an earlier open).
    let session = app.state::<AppState>().paste.lock().unwrap().open(foreign_foreground());
    // Bottom-right of the work area, i.e. just above the tray on a bottom taskbar.
    if let Some(m) = monitor {
        place_flyout(&w, &m);
    }
    let _ = w.show();
    let _ = w.set_focus();
    let _ = w.emit_to("flyout", "flyout-shown", session);
    shown(app, "flyout", true);
}

/// WebView2 keeps animating a hidden or minimized window (and still reports it visible), so the page is
/// told: it pauses the border beam while hidden (NF-1).
fn shown(app: &AppHandle, label: &str, on: bool) {
    let _ = app.emit_to(label, "window-visible", on);
}

pub(crate) fn hide_flyout_now(app: &AppHandle) {
    app.state::<AppState>().paste.lock().unwrap().end();
    if let Some(w) = app.get_webview_window("flyout") {
        let _ = w.hide();
        shown(app, "flyout", false);
    }
}

/// R2-01/R3: hides the flyout and refocuses `target` (0: none) only if paste `session` is still the open one; returns
/// the `PasteTarget::unchanged` marker. Runs on the UI thread, where the flyout is shown (hotkey, tray), so a reopen
/// can't interleave with the hide or the refocus; a show queued from another thread runs after this and wins focus.
/// The lock isn't held across `hide`, whose blur handler (hide_flyout_now) takes it.
pub(crate) async fn hide_flyout_for(app: &AppHandle, session: u64, target: isize) -> Option<u64> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let a = app.clone();
    let ran = app.run_on_main_thread(move || {
        let st = a.state::<AppState>();
        let marker = st.paste.lock().unwrap().finish(session);
        if let Some(m) = marker {
            if let Some(w) = a.get_webview_window("flyout") {
                let _ = w.hide();
                shown(&a, "flyout", false);
            }
            if target != 0 && st.paste.lock().unwrap().unchanged(m) {
                modules::clipboard::focus(target);
            }
        }
        let _ = tx.send(marker);
    });
    if ran.is_err() {
        return None;
    }
    rx.await.ok().flatten()
}

/// R2-04: the open flyout session (0 if none), for a page whose `flyout-shown` listener registered after the event.
#[tauri::command]
fn paste_session(state: State<AppState>) -> u64 {
    state.paste.lock().unwrap().current()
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
    let autostart = autostart_on(app.handle());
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

/// Global hotkeys to register: the flyout, plus OCR / color picker / recent copies when those modules are enabled.
fn hotkeys(c: &Config) -> Vec<Hotkey> {
    let h = |field, purpose, keys: &String| Hotkey { field, purpose, keys: keys.clone() };
    let mut v = vec![h("hotkey", "open the panel", &c.hotkey)];
    if c.enabled("ocr") {
        v.push(h("ocr_hotkey", "copy text from screen", &c.ocr_hotkey));
    }
    if c.enabled("colors") {
        v.push(h("color_hotkey", "pick a color", &c.color_hotkey));
    }
    if c.enabled("clipboard") {
        v.push(h("quick_hotkey", "show recent copies", &c.quick_hotkey));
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

/// LG1-01: the field only; the message quotes the hotkey string from config.toml.
pub(crate) fn log_hotkey_errors(errs: &FieldErrors) {
    for f in errs.keys() {
        crate::logln!("hotkeys: {f} not registered (see Settings)");
    }
}

/// Startup: registers every valid hotkey; failures stay visible in Settings (AppState::hotkey_errors).
fn register_hotkeys(app: &AppHandle, c: &Config) -> FieldErrors {
    let hs = hotkeys(c);
    let mut errs = check_hotkeys(&hs);
    for h in &hs {
        if !errs.contains_key(h.field) && !register(app, &h.keys) {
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
        if !register(app, &h.keys) {
            for d in &on[..i] {
                let _ = gs.unregister(d.keys.as_str());
            }
            for h in off {
                let _ = register(app, &h.keys);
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
        Some("quick_hotkey") => modules::clipboard::quick::toggle(app),
        Some("hotkey") => show_flyout(app),
        _ => {},
    }
}

/// Registers a global hotkey. An isolated test instance (`config::isolated`) never does, so it can't take the real
/// install's keys; it reports success.
fn register(app: &AppHandle, keys: &str) -> bool {
    config::isolated() || app.global_shortcut().register(keys).is_ok()
}

/// "Start with Windows" is the real install's Run entry: an isolated test instance never reads or writes it.
fn autostart_on(app: &AppHandle) -> bool {
    !config::isolated() && app.autolaunch().is_enabled().unwrap_or(false)
}

fn set_autostart(app: &AppHandle, on: bool) -> Result<(), String> {
    if config::isolated() {
        return Ok(());
    }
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
    /// The color mode in effect (`mode`, with "system" resolved). Output only.
    #[serde(default, skip_deserializing)]
    light: bool,
    /// config.toml couldn't be used at startup (M4): why, and where the bad file was kept. Output only.
    #[serde(default, skip_deserializing)]
    config_problem: Option<String>,
}

fn settings(app: &AppHandle) -> Settings {
    let st = app.state::<AppState>();
    let (config, hotkey_errors) = (st.config.lock().unwrap().clone(), st.hotkey_errors.lock().unwrap().clone());
    let light = light(&config);
    let config_problem = config::problem();
    Settings { config, start_with_windows: autostart_on(app), hotkey_errors, glass: glass(), light, config_problem }
}

#[tauri::command]
fn get_settings(app: AppHandle) -> Settings {
    settings(&app)
}

/// Tells every window (theme, glass) after a save or a Windows transparency change.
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

/// Windows' app mode (Personalization → Colors → "Choose your app mode"). A missing value means light, as in Windows.
fn apps_light() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let (mut v, mut n) = (1u32, 4u32);
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, tray::PERSONALIZE, w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut n))
    };
    r.is_err() || v != 0
}

/// The color mode in effect: config `mode`, "system" following Windows' app mode.
fn light(c: &Config) -> bool {
    match c.mode.as_str() {
        "light" => true,
        "dark" => false,
        _ => apps_light(),
    }
}

/// The mode last given to the windows: 0 none yet, 1 dark, 2 light.
static APPLIED_MODE: AtomicU8 = AtomicU8::new(0);

/// Gives the windows the color mode in effect (title bar fallback, the Acrylic / Mica tint), when it changed. Called at
/// startup, after a save and on every Windows Personalize change (tray.rs watches the key, live).
pub fn apply_mode(app: &AppHandle) {
    let light = light(&app.state::<AppState>().config.lock().unwrap());
    if APPLIED_MODE.swap(1 + light as u8, Ordering::Relaxed) == 1 + light as u8 {
        return;
    }
    let theme = if light { tauri::Theme::Light } else { tauri::Theme::Dark };
    for label in ["flyout", "main", "quick"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.set_theme(Some(theme));
        }
    }
    apply_backdrops(app, light); // after the theme: the Acrylic tint follows the window's dark-mode attribute
}

/// Flyout: Acrylic, main: Mica (light or dark), `quick`: no backdrop (a menu is always opaque), all with Windows 11 rounded corners (none has a frame). Windows 10 gets neither.
fn apply_backdrops(app: &AppHandle, light: bool) {
    use tauri::window::{Effect, EffectsBuilder};
    if !win11() {
        return;
    }
    for (label, effect) in [("flyout", Effect::Acrylic), ("main", if light { Effect::MicaLight } else { Effect::MicaDark })] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.set_effects(EffectsBuilder::new().effect(effect).build());
        }
    }
    // No window has a Windows frame (main draws its own title bar): ask for the rounded corners explicitly.
    for label in ["flyout", "main", "quick"] {
        if let Some(Ok(h)) = app.get_webview_window(label).map(|w| w.hwnd()) {
            use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
            let pref = DWMWCP_ROUND;
            let _ = unsafe { DwmSetWindowAttribute(windows::Win32::Foundation::HWND(h.0), DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as *const _, 4) };
        }
    }
}

type Patch = serde_json::Map<String, serde_json::Value>;

/// A settings save is a patch: only the fields that changed, applied to the current config under its lock, so saves
/// of different fields (Settings autosave, the Overview layout, mail_save) can't undo each other. `mail_address` is
/// owned by mail_save/mail_forget and unknown keys are ignored. A value that doesn't fit its field is reported on that
/// field and nothing is saved.
fn apply_patch(cur: &Config, patch: &Patch) -> Result<Config, FieldErrors> {
    let general = |e: serde_json::Error| FieldErrors::from([("_".to_string(), e.to_string())]);
    let mut v = serde_json::to_value(cur).map_err(general)?;
    let mut errs = FieldErrors::new();
    for (k, val) in patch {
        let Some(slot) = v.get_mut(k).filter(|_| k != "mail_address") else { continue };
        let old = std::mem::replace(slot, val.clone());
        if serde_json::from_value::<Config>(v.clone()).is_err() {
            errs.insert(k.clone(), "Not saved: not a valid value".into());
            v[k] = old;
        }
    }
    if !errs.is_empty() {
        return Err(errs);
    }
    let mut new: Config = serde_json::from_value(v).map_err(general)?;
    new.history_limit = new.history_limit.max(1);
    new.theme = config::theme(&new.theme);
    new.mode = config::mode(&new.mode);
    Ok(new)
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
fn save_settings(app: AppHandle, st: State<AppState>, patch: Patch) -> Result<Settings, FieldErrors> {
    let general = |e: String| FieldErrors::from([("_".to_string(), e)]);
    // Turning "Find text in copied images" off: the texts go before anything is saved (and before the config is locked).
    let texts_off = patch.get("clipboard_ocr") == Some(&false.into()) && st.config.lock().unwrap().clipboard_ocr;
    let wipe_failed = |err| general(format!("Not saved: the texts found in images couldn't be deleted ({err})"));
    modules::clipboard::images::switch_text(&app.state(), &app.state(), texts_off, wipe_failed, || {
        // One read-modify-write under the config lock: a concurrent mail commit can't be undone.
        let mut cur = st.config.lock().unwrap();
        let new = apply_patch(&cur, &patch)?;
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
            if !register(&app, &h.keys) {
                errs.insert(h.field.into(), in_use(h));
            }
        }
        *failed = errs;
        drop(failed);
        *cur = new;
        Ok(cur.clipboard_ocr)
    })?;
    if let Some(on) = patch.get("start_with_windows").and_then(|v| v.as_bool()) {
        set_autostart(&app, on).map_err(general)?;
        let _ = app.state::<AutostartItem>().0.set_checked(on);
    }
    apply_mode(&app);
    settings_changed(&app);
    Ok(settings(&app))
}

/// The flyout's own options editor (FL-2). The flyout can't call `save_settings` (main-only: it can rewrite every
/// field); this takes only the flyout's fields, each optional, and refuses an unknown button id, icon size, island
/// style or glow intensity (nothing is saved then).
#[derive(Default)]
struct FlyoutLayout {
    buttons: Option<BTreeMap<String, bool>>,
    icon_size: Option<u32>,
    media: Option<bool>,
    style: Option<String>,
    stars: Option<bool>,
    motion: Option<bool>,
    glow: Option<String>,
}

fn flyout_layout(cur: &Config, l: FlyoutLayout) -> Result<Config, String> {
    let mut new = cur.clone();
    if let Some(b) = l.buttons {
        if !b.keys().all(|k| config::FLYOUT_BUTTONS.contains(&k.as_str())) {
            return Err("Not saved: unknown header button".into());
        }
        new.flyout_buttons = b;
    }
    if let Some(n) = l.icon_size {
        if !matches!(n, 16 | 20 | 24) {
            return Err("Not saved: icon size must be 16, 20 or 24".into());
        }
        new.flyout_icon_size = n;
    }
    if let Some(s) = l.style {
        if !config::ISLAND_STYLES.contains(&s.as_str()) {
            return Err("Not saved: unknown island style".into());
        }
        new.island_style = s;
    }
    if let Some(g) = l.glow {
        if !config::ISLAND_GLOWS.contains(&g.as_str()) {
            return Err("Not saved: glow must be subtle, normal or vivid".into());
        }
        new.island_glow = g;
    }
    new.flyout_media = l.media.unwrap_or(new.flyout_media);
    new.island_stars = l.stars.unwrap_or(new.island_stars);
    new.island_motion = l.motion.unwrap_or(new.island_motion);
    Ok(new)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // the command's optional fields, flat like the other commands' arguments
fn flyout_layout_save(
    app: AppHandle, st: State<AppState>, buttons: Option<BTreeMap<String, bool>>, icon_size: Option<u32>, media: Option<bool>, style: Option<String>,
    stars: Option<bool>, motion: Option<bool>, glow: Option<String>,
) -> Result<Settings, String> {
    {
        let mut cur = st.config.lock().unwrap(); // same read-modify-write as save_settings: no lost update
        let new = flyout_layout(&cur, FlyoutLayout { buttons, icon_size, media, style, stars, motion, glow })?;
        config::save(&new)?;
        *cur = new;
    }
    settings_changed(&app);
    Ok(settings(&app))
}

/// As in src/Settings.svelte (a test compares the two).
const SETTINGS_TABS: [&str; 9] = ["general", "appearance", "flyout", "clipboard", "modules", "shortcuts", "gmail", "updates", "data"];

/// The views a page may ask for: a page of the main window, `settings:<tab>` or `scratch:<note id>`.
fn known_view(view: &str) -> bool {
    match view.split_once(':') {
        None => matches!(
            view,
            "overview" | "clipboard" | "timers" | "mail" | "media" | "scratch" | "colors" | "convert" | "settings" | "about"
        ),
        Some(("settings", tab)) => SETTINGS_TABS.contains(&tab),
        Some(("scratch", id)) => id.bytes().all(|b| b.is_ascii_digit()) && id.parse::<i64>().is_ok(),
        _ => false,
    }
}

#[tauri::command]
fn open_main(app: AppHandle, view: Option<String>) -> Result<(), String> {
    if view.as_deref().is_some_and(|v| !known_view(v)) {
        return Err("Unknown view".into());
    }
    open_main_view(&app, view.as_deref());
    Ok(())
}

#[tauri::command]
fn hide_flyout(app: AppHandle) {
    hide_flyout_now(&app);
}

pub fn run() {
    let isolated = config::isolated();
    // An e2e build (compiled with TOOLBELT_REQUIRE_ISOLATION set, see scripts/e2e.mjs) never runs on real data; any
    // other build ignores TOOLBELT_DATA_DIR (ISO-01).
    if option_env!("TOOLBELT_REQUIRE_ISOLATION").is_some() {
        let refused = match config::isolated_dir() {
            None => Err("This test build only runs with TOOLBELT_DATA_DIR set.".to_string()),
            Some(dir) => config::check_isolated(&dir),
        };
        if let Err(e) = refused {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
    log::init(config::data_dir().join("logs"));
    let mut cfg = config::load();
    let mut builder = tauri::Builder::default();
    let context = tauri::generate_context!();
    if isolated {
        config::isolate(&mut cfg);
    } else {
        // An isolated test instance runs beside the real one instead of handing off to it.
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| show_flyout(app)));
    }
    let conn = Connection::open(config::data_dir().join("toolbelt.db")).expect("open toolbelt.db");
    // BK-1: before any module migrates its tables.
    let backed_up = backup::at_startup(&conn, &backup::dir(&config::data_dir()), env!("CARGO_PKG_VERSION"), log::now_secs());
    builder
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
            paste: Mutex::new(PasteTarget::default()),
            flyout_hidden_at: Mutex::new(None),
            last_double_click: Mutex::new(None),
            click_gen: AtomicU64::new(0),
            hotkey_errors: Mutex::new(FieldErrors::new()),
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            flyout_layout_save,
            open_main,
            hide_flyout,
            paste_session,
            // modules: clipboard
            modules::clipboard::clip_list,
            modules::clipboard::clip_detail,
            modules::clipboard::clip_image,
            modules::clipboard::images::clip_thumb,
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
            modules::clipboard::quick::quick_list,
            modules::clipboard::quick::quick_copy,
            modules::clipboard::quick::quick_close,
            modules::clipboard::snippets::snippet_list,
            modules::clipboard::snippets::snippet_get,
            modules::clipboard::snippets::snippet_save,
            modules::clipboard::snippets::snippet_delete,
            modules::clipboard::snippets::snippet_move,
            modules::clipboard::snippets::snippet_copy,
            modules::clipboard::snippets::snippet_paste,
            search::flyout_search,
            // modules: timers
            modules::timers::timer_list,
            modules::timers::timer_add,
            modules::timers::timer_preview,
            modules::timers::timer_create,
            modules::timers::timer_extend,
            modules::timers::timer_pause,
            modules::timers::timer_resume,
            modules::timers::timer_cancel,
            modules::timers::timer_dismiss,
            modules::timers::timer_snooze,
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
            modules::media::volume::media_volume_get,
            modules::media::volume::media_volume_set,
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
        .setup(move |app| {
            // R2-05: an export's staging copy left by a crash or a failed cleanup. Here, not before the builder: a second
            // launch hands off to the running instance before setup, so it can't delete that instance's export (R3-01).
            if data::remove_staging(&data::staging_dir()).is_err() {
                crate::logln!("export: a leftover staging copy couldn't be removed");
            }
            modules::clipboard::setup(app.handle()); // module registration
            modules::timers::setup(app.handle());
            modules::mail::setup(app.handle());
            modules::media::setup(app.handle());
            modules::scratch::setup(app.handle());
            modules::colors::setup(app.handle());
            modules::convert::setup(app.handle());
            updates::setup(app.handle());
            // The windows come after the modules (`create: false` in tauri.conf.json): creating one runs the message loop, and
            // with it the commands of the pages already loading, which need every module's state above.
            for w in app.config().app.windows.clone() {
                let mut b = tauri::WebviewWindowBuilder::from_config(app.handle(), &w)?;
                if isolated {
                    // WebView2 data (localStorage…) in the test folder, not the real install's %LOCALAPPDATA%\dev.toolbelt.app.
                    b = b.data_directory(config::data_dir().join("webview2"));
                }
                b.build()?;
            }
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
            apply_mode(app.handle());
            // Last, since they act on the windows: a click or a hotkey before would be lost.
            build_tray(app)?;
            tray::setup(app.handle());
            let cfg = app.state::<AppState>().config.lock().unwrap().clone();
            let errs = register_hotkeys(app.handle(), &cfg);
            log_hotkey_errors(&errs);
            *app.state::<AppState>().hotkey_errors.lock().unwrap() = errs;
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
                w.state::<AppState>().paste.lock().unwrap().end();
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
            ("quick", WindowEvent::CloseRequested { api, .. }) => {
                api.prevent_close();
                modules::clipboard::quick::close(w.app_handle());
            }
            // Same tao resize as above, when the scale changes only once the menu is shown.
            ("quick", WindowEvent::ScaleFactorChanged { .. }) => {
                let app = w.app_handle().clone();
                std::thread::spawn(move || modules::clipboard::quick::replace(&app));
            }
            _ => {}
        })
        .build(context)
        .expect("error while building Toolbelt")
        .run(|_, event| {
            if let tauri::RunEvent::ExitRequested { api, .. } = event {
                if let Err(e) = modules::clipboard::shutdown_private() {
                    api.prevent_exit();
                    modules::clipboard::resume_private();
                    crate::logln!("private clipboard cleanup: {e}");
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
        let d = Config::default();
        for (module, keys) in [("ocr", &d.ocr_hotkey), ("colors", &d.color_hotkey), ("clipboard", &d.quick_hotkey)] {
            let mut c = Config::default();
            c.modules.insert(module.into(), false);
            c.hotkey = keys.clone();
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
    fn views_a_page_may_open() {
        for v in ["overview", "settings", "settings:gmail", "about", "scratch", "scratch:12", "timers", "mail"] {
            assert!(known_view(v), "{v}");
        }
        // The tabs of the Settings page, no more and no fewer.
        let page = include_str!("../../src/Settings.svelte");
        let tabs = page.split("const tabs = [").nth(1).unwrap().split("] as const;").next().unwrap();
        let ids: Vec<&str> = tabs.lines().filter_map(|l| l.trim().strip_prefix("['")?.split('\'').next()).collect();
        assert_eq!(ids, SETTINGS_TABS);
        for v in ["settings:nope", "settings:General", "", ":", "nope", "scratch:", "scratch:-1", "scratch:+1", "scratch:1x", "scratch:1:2", "scratch:99999999999999999999", "settings:", "settings:<b>", "timers:1", "ocr"] {
            assert!(!known_view(v), "{v}");
        }
    }

    /// H2: a paste claims the target of the session it was clicked in, once; dismissing or reopening voids it.
    #[test]
    fn paste_target_is_per_session() {
        let mut p = PasteTarget::default();
        assert_eq!(p.current(), 0, "nothing open yet");
        let s1 = p.open(42);
        assert_eq!(p.current(), s1, "R2-04: a late page reads the open session");
        assert_eq!(p.claim(s1 + 1), None, "unknown session");
        assert_eq!(p.claim(s1), Some(42));
        assert_eq!(p.claim(s1), Some(0), "claimed once");
        let s2 = p.open(43);
        assert_eq!(p.claim(s1), None, "a delayed call from the previous session doesn't get the new target");
        p.end();
        assert_eq!(p.current(), 0);
        assert_eq!(p.claim(s2), None, "dismissed");
        let s3 = p.open(0);
        assert_eq!(p.claim(s3), Some(0), "opened over Toolbelt itself");
        assert_eq!(p.claim(0), None, "a page that never saw a session");
    }

    /// R2-01: a paste carries its session to the end. It hides only its own open session, and refocuses/pastes only
    /// while no newer flyout opened; the blur after its own hide doesn't void it.
    #[test]
    fn paste_carries_its_session() {
        let mut p = PasteTarget::default();
        let s1 = p.open(42);
        assert_eq!(p.claim(s1), Some(42));
        let m = p.finish(s1).expect("still open: hide it");
        p.end(); // the flyout's blur after that hide
        assert!(p.unchanged(m), "own hide doesn't count as a change");
        assert_eq!(p.finish(s1), None, "finished once");
        let s2 = p.open(7);
        assert!(!p.unchanged(m), "a newer flyout opened: no refocus, no Ctrl+V");
        assert_eq!(p.current(), s2, "and it stays open");

        // Stalled paste: the user dismissed and reopened before it got to hide.
        let mut p = PasteTarget::default();
        let s1 = p.open(42);
        assert_eq!(p.claim(s1), Some(42));
        p.end();
        assert_eq!(p.finish(s1), None, "dismissed: no hide");
        let s2 = p.open(43);
        assert_eq!(p.finish(s1), None, "the newer flyout isn't hidden");
        assert_eq!(p.claim(s1), None, "a stale claim is rejected");
        assert_eq!(p.current(), s2);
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

    fn patch(v: serde_json::Value) -> Patch {
        v.as_object().unwrap().clone()
    }

    /// A save only changes the fields it names (no lost updates between autosaves, the Overview and mail_save);
    /// R2-01: it can never set the Gmail address.
    #[test]
    fn patch_changes_only_its_fields() {
        let cur = Config { mail_address: "new@gmail.com".into(), theme: "bold".into(), ..Config::default() };
        let m = apply_patch(&cur, &patch(serde_json::json!({ "hotkey": "Ctrl+Alt+K", "mail_address": "old@gmail.com", "nope": 1 }))).unwrap();
        assert_eq!((m.hotkey.as_str(), m.mail_address.as_str(), m.theme.as_str()), ("Ctrl+Alt+K", "new@gmail.com", "bold"));
        assert_eq!(m.history_limit, cur.history_limit);
        // Sanitized like a hand-edited config.toml.
        let m = apply_patch(&cur, &patch(serde_json::json!({ "history_limit": 0, "theme": "neon", "mode": "light" }))).unwrap();
        assert_eq!((m.history_limit, m.theme.as_str(), m.mode.as_str()), (1, "subtle", "light"));
        assert_eq!(apply_patch(&cur, &patch(serde_json::json!({ "mode": "sepia" }))).unwrap().mode, "system");
        // A value of the wrong type: refused on its field, nothing else applied.
        let e = apply_patch(&cur, &patch(serde_json::json!({ "history_limit": "lots", "check_updates": false }))).unwrap_err();
        assert_eq!(e.keys().collect::<Vec<_>>(), vec!["history_limit"]);
        assert!(apply_patch(&cur, &patch(serde_json::json!({ "history_limit": -5 }))).is_err());
        // The Overview layout goes through the same lenient reader.
        let m = apply_patch(&cur, &patch(serde_json::json!({ "overview": [{ "id": "clipboard", "width": "half", "shown": false }] }))).unwrap();
        assert_eq!((m.overview[0].id.as_str(), m.overview[0].width.as_str(), m.overview.len()), ("clipboard", "half", 6));
        // Flyout header settings: a size it doesn't know reads as Medium.
        let m = apply_patch(&cur, &patch(serde_json::json!({ "flyout_buttons": { "open": false }, "flyout_icon_size": 17, "flyout_media": false }))).unwrap();
        assert_eq!((m.flyout_buttons.get("open"), m.flyout_icon_size, m.flyout_media), (Some(&false), 20, false));
    }

    /// The flyout's narrow save: its own fields only, known button ids, sizes, styles and glows only, nothing else touched.
    #[test]
    fn flyout_layout_takes_only_its_fields() {
        let cur = Config { theme: "bold".into(), ..Config::default() };
        let b = BTreeMap::from([("edit".to_string(), true), ("open".to_string(), true), ("ocr".to_string(), false)]);
        let m = flyout_layout(&cur, FlyoutLayout { buttons: Some(b.clone()), icon_size: Some(24), media: Some(true), ..Default::default() }).unwrap();
        assert_eq!((&m.flyout_buttons, m.flyout_icon_size, m.flyout_media, m.theme.as_str()), (&b, 24, true, "bold"));
        let m = flyout_layout(&cur, FlyoutLayout { icon_size: Some(16), ..Default::default() }).unwrap();
        assert_eq!((m.flyout_icon_size, m.flyout_buttons.len(), m.flyout_media), (16, 0, cur.flyout_media), "only the given field");
        assert_eq!(m.island_style, "cover", "the island look untouched");
        let look = FlyoutLayout { style: Some("sunset".into()), stars: Some(false), motion: Some(false), glow: Some("vivid".into()), ..Default::default() };
        let m = flyout_layout(&cur, look).unwrap();
        assert_eq!((m.island_style.as_str(), m.island_stars, m.island_motion, m.island_glow.as_str()), ("sunset", false, false, "vivid"));
        assert_eq!((m.flyout_icon_size, m.theme.as_str()), (cur.flyout_icon_size, "bold"));
        let refused = |l: FlyoutLayout| flyout_layout(&cur, l).is_err();
        assert!(refused(FlyoutLayout { buttons: Some(BTreeMap::from([("hotkey".to_string(), true)])), ..Default::default() }), "unknown button");
        assert!(refused(FlyoutLayout { icon_size: Some(17), ..Default::default() }), "unknown size");
        assert!(refused(FlyoutLayout { icon_size: Some(0), media: Some(true), ..Default::default() }), "nothing applied when one field is refused");
        for bad in ["", "Cover", "plaid", "night "] {
            assert!(refused(FlyoutLayout { style: Some(bad.into()), stars: Some(false), ..Default::default() }), "style {bad:?}");
        }
        for bad in ["", "max", "Vivid"] {
            assert!(refused(FlyoutLayout { glow: Some(bad.into()), ..Default::default() }), "glow {bad:?}");
        }
    }
}
