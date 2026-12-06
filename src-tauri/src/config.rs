use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub hotkey: String,
    /// Global hotkeys for screenshot OCR and the color picker (M5).
    pub ocr_hotkey: String,
    pub color_hotkey: String,
    pub history_limit: u32,
    /// Module name -> enabled. Missing entries count as enabled.
    pub modules: BTreeMap<String, bool>,
    /// Gmail address for M3 (not secret; the app password is in Credential Manager). Set by mail_save/mail_forget.
    pub mail_address: String,
    /// UP-1: look for a new release on GitHub 15 s after start and every 24 h.
    pub check_updates: bool,
    /// Look: "subtle" or "bold" (see `theme`). Applies live to both windows.
    pub theme: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "Ctrl+Shift+Space".into(),
            ocr_hotkey: "Ctrl+Alt+Shift+T".into(),
            color_hotkey: "Ctrl+Alt+Shift+C".into(),
            history_limit: 500,
            modules: BTreeMap::from([("clipboard".into(), true), ("timers".into(), true), ("mail".into(), true), ("media".into(), true)]),
            mail_address: String::new(),
            check_updates: true,
            theme: "subtle".into(),
        }
    }
}

/// A known look, else the default one (a hand-edited config.toml can hold anything).
pub fn theme(t: &str) -> String {
    if t == "bold" { "bold".into() } else { "subtle".into() }
}

impl Config {
    pub fn enabled(&self, module: &str) -> bool {
        self.modules.get(module).copied().unwrap_or(true)
    }
}

/// %APPDATA%\Toolbelt, created on first use.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into());
    let dir = base.join("Toolbelt");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn path() -> PathBuf {
    data_dir().join("config.toml")
}

/// Loads the config, writing defaults if the file is missing. A malformed file falls back to
/// defaults without overwriting it, so a typo never destroys the user's settings.
pub fn load() -> Config {
    match std::fs::read_to_string(path()) {
        Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
            eprintln!("config.toml invalid, using defaults: {e}");
            Config::default()
        }),
        Err(_) => {
            let c = Config::default();
            let _ = save(&c);
            c
        }
    }
}

pub fn save(c: &Config) -> Result<(), String> {
    let s = toml::to_string_pretty(c).map_err(|e| e.to_string())?;
    std::fs::write(path(), s).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_defaults_to_subtle() {
        let c: Config = toml::from_str("history_limit = 10").unwrap();
        assert_eq!(c.theme, "subtle", "an older config.toml without a theme");
        assert_eq!(toml::from_str::<Config>("theme = \"bold\"").unwrap().theme, "bold");
        assert_eq!(theme("neon"), "subtle");
        assert_eq!(theme("bold"), "bold");
    }
}
