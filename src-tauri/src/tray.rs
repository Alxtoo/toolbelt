//! Tray icon state: taskbar theme (white/black glyph) and the status dot aggregated across modules.

use std::collections::BTreeMap;
use std::sync::Mutex;
use tauri::image::Image;
use tauri::{AppHandle, Manager};
use windows::core::w;
use windows::Win32::System::Registry::*;

pub const TRAY_ID: &str = "toolbelt";

/// Status dot, by severity: Red > Amber > Green.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Green,
    Amber,
    Red,
}

/// Per-source (level, tooltip note) and whether the taskbar is light.
#[derive(Default)]
pub struct TrayStatus(Mutex<(BTreeMap<String, (Level, String)>, bool)>);

macro_rules! sizes {
    ($theme:literal, $status:literal) => {
        [
            include_bytes!(concat!("../icons/tray/", $theme, "-", $status, "-16.png")).as_slice(),
            include_bytes!(concat!("../icons/tray/", $theme, "-", $status, "-20.png")).as_slice(),
            include_bytes!(concat!("../icons/tray/", $theme, "-", $status, "-24.png")).as_slice(),
            include_bytes!(concat!("../icons/tray/", $theme, "-", $status, "-32.png")).as_slice(),
        ]
    };
}
/// [light taskbar][none, green, amber, red][16, 20, 24, 32 px]; regenerate with `pnpm icons`.
static ICONS: [[[&[u8]; 4]; 4]; 2] = [
    [sizes!("white", "none"), sizes!("white", "green"), sizes!("white", "amber"), sizes!("white", "red")],
    [sizes!("black", "none"), sizes!("black", "green"), sizes!("black", "amber"), sizes!("black", "red")],
];

/// Highest severity across sources and the tooltip text.
fn summary(sources: &BTreeMap<String, (Level, String)>) -> (Option<Level>, String) {
    let level = sources.values().map(|s| s.0).max();
    let notes: Vec<&str> = sources.values().map(|s| s.1.as_str()).filter(|n| !n.is_empty()).collect();
    let tip = if notes.is_empty() { "Toolbelt".to_string() } else { format!("Toolbelt — {}", notes.join(" · ")) };
    (level, tip)
}

/// Sets (or clears, with `None`) one source's status; the tray shows the highest severity.
pub fn set_status(app: &AppHandle, source: &str, level: Option<Level>, note: &str) {
    {
        let st = app.state::<TrayStatus>();
        let mut g = st.0.lock().unwrap();
        match level {
            Some(l) => g.0.insert(source.to_string(), (l, note.to_string())),
            None => g.0.remove(source),
        };
    }
    refresh(app);
}

/// Redraws the tray from the latest state, on the main thread (so updates never apply out of order).
fn refresh(app: &AppHandle) {
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        let ((level, tip), light) = {
            let st = a.state::<TrayStatus>();
            let g = st.0.lock().unwrap();
            (summary(&g.0), g.1)
        };
        let status = level.map_or(0, |l| l as usize + 1);
        // shortcut: size follows the system DPI at redraw time; a monitor-DPI change shows a scaled icon until the next update.
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() };
        let size = [16, 20, 24, 32].iter().position(|&px| px * 96 >= 16 * dpi).unwrap_or(3);
        let Some(tray) = a.tray_by_id(TRAY_ID) else { return };
        if let Ok(img) = Image::from_bytes(ICONS[light as usize][status][size]) {
            let _ = tray.set_icon(Some(img));
        }
        let _ = tray.set_tooltip(Some(&tip));
        #[cfg(debug_assertions)]
        crate::logln!("tray: status {level:?}, light {light}, {}px", [16, 20, 24, 32][size]); // no tooltip: it can name a mail sender
    });
}

pub(crate) const PERSONALIZE: windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");

/// Taskbar theme (`SystemUsesLightTheme`, not the apps theme). Missing value = dark.
fn taskbar_light() -> bool {
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PERSONALIZE, w!("SystemUsesLightTheme"), RRF_RT_REG_DWORD, None,
            Some(&mut v as *mut u32 as *mut _), Some(&mut n))
    };
    r.is_ok() && v != 0
}

fn set_light(app: &AppHandle, light: bool) {
    let changed = {
        let st = app.state::<TrayStatus>();
        let mut g = st.0.lock().unwrap();
        std::mem::replace(&mut g.1, light) != light
    };
    if changed {
        refresh(app);
    }
}

/// Applies the current theme, then follows changes. A registry change notification on the
/// Personalize key fires on the same edit that broadcasts WM_SETTINGCHANGE("ImmersiveColorSet"),
/// without needing a top-level window (our clipboard window is message-only and gets no broadcasts).
pub fn setup(app: &AppHandle) {
    app.state::<TrayStatus>().0.lock().unwrap().1 = taskbar_light();
    refresh(app);
    let app = app.clone();
    std::thread::spawn(move || unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PERSONALIZE, None, KEY_NOTIFY | KEY_QUERY_VALUE, &mut key).is_err() {
            return crate::logln!("taskbar theme: can't watch Personalize key");
        }
        // Blocks until a value under the key changes; no polling.
        while RegNotifyChangeKeyValue(key, false, REG_NOTIFY_CHANGE_LAST_SET, None, false).is_ok() {
            set_light(&app, taskbar_light());
            crate::apply_mode(&app); // the app mode ("Choose your app mode") lives here too: Color mode "System" follows it
            crate::settings_changed(&app); // "Transparency effects" lives here too: the pages turn opaque or glass
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highest_severity_wins() {
        let mut m = BTreeMap::new();
        assert_eq!(summary(&m), (None, "Toolbelt".into()));
        m.insert("mail".into(), (Level::Green, "code 123456".into()));
        assert_eq!(summary(&m).0, Some(Level::Green));
        m.insert("timers".into(), (Level::Amber, "1 timer running".into()));
        assert_eq!(summary(&m), (Some(Level::Amber), "Toolbelt — code 123456 · 1 timer running".into()));
        m.insert("timers".into(), (Level::Red, "1 timer done".into()));
        m.insert("x".into(), (Level::Amber, String::new()));
        assert_eq!(summary(&m), (Some(Level::Red), "Toolbelt — code 123456 · 1 timer done".into()));
        m.remove("timers");
        assert_eq!(summary(&m).0, Some(Level::Amber));
    }

    #[test]
    fn icon_table_matches_files() {
        // Every embedded PNG decodes and has the size its slot claims.
        for (i, px) in [16u32, 20, 24, 32].into_iter().enumerate() {
            for theme in &ICONS {
                for status in theme {
                    let img = Image::from_bytes(status[i]).unwrap();
                    assert_eq!((img.width(), img.height()), (px, px));
                }
            }
        }
    }
}
