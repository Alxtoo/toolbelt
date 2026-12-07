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
    /// The Overview's cards, in order (see `overview`). A disabled module's card never shows, whatever this says.
    #[serde(deserialize_with = "overview")]
    pub overview: Vec<OverviewItem>,
}

/// One Overview card: `id` names the piece (`OVERVIEW_IDS`), `width` is "full" or "half" (of the two-column grid).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OverviewItem {
    pub id: String,
    pub width: String,
    pub shown: bool,
}

/// The Overview pieces and their default layout (the 0.4 order; the scratchpad starts hidden).
const OVERVIEW_IDS: [(&str, &str, bool); 6] =
    [("tools", "full", true), ("media", "half", true), ("mail", "half", true), ("timers", "half", true), ("scratch", "half", false), ("clipboard", "full", true)];

fn default_overview() -> Vec<OverviewItem> {
    OVERVIEW_IDS.iter().map(|&(id, width, shown)| OverviewItem { id: id.into(), width: width.into(), shown }).collect()
}

/// Reads a layout leniently (hand-edited config, an older or newer version): unknown and repeated ids are dropped,
/// a bad width reads as the piece's default, and pieces it lacks are appended with their defaults.
fn normalize_overview(items: Vec<OverviewItem>) -> Vec<OverviewItem> {
    let defaults = default_overview();
    let mut out: Vec<OverviewItem> = Vec::new();
    for mut it in items {
        let Some(d) = defaults.iter().find(|d| d.id == it.id) else { continue };
        if out.iter().any(|o| o.id == it.id) {
            continue;
        }
        if it.width != "full" && it.width != "half" {
            it.width = d.width.clone();
        }
        out.push(it);
    }
    for d in defaults {
        if !out.iter().any(|o| o.id == d.id) {
            out.push(d);
        }
    }
    out
}

fn overview<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<OverviewItem>, D::Error> {
    Ok(normalize_overview(Vec::deserialize(d)?))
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
            overview: default_overview(),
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

/// Test-only switch (SPEC "Isolated test instance"): `TOOLBELT_DATA_DIR` set and non-empty. That folder replaces
/// %APPDATA%\Toolbelt, and the instance leaves the user's real install alone (no single-instance hand-off, hotkeys,
/// autostart, update checks, changelog fetch, clipboard capture, Credential Manager or Windows media sessions).
pub fn isolated_dir() -> Option<PathBuf> {
    std::env::var_os("TOOLBELT_DATA_DIR").filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn isolated() -> bool {
    isolated_dir().is_some()
}

/// %APPDATA%\Toolbelt (or the isolated test folder), created on first use.
pub fn data_dir() -> PathBuf {
    let dir = isolated_dir().unwrap_or_else(|| {
        let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into());
        base.join("Toolbelt")
    });
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// An isolated instance never starts the mail module nor checks for updates, whatever its config says.
pub fn isolate(c: &mut Config) {
    c.modules.insert("mail".into(), false);
    c.check_updates = false;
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

    #[test]
    fn isolation_forces_mail_and_updates_off() {
        let mut c = Config::default();
        assert!(c.enabled("mail") && c.check_updates);
        isolate(&mut c);
        assert!(!c.enabled("mail") && !c.check_updates);
        assert!(c.enabled("clipboard"), "other modules untouched");
    }

    #[test]
    fn overview_layout_migrates_and_normalizes() {
        let old: Config = toml::from_str("history_limit = 10").unwrap();
        assert_eq!(old.overview, default_overview(), "an older config.toml gets the 0.4 order");
        let ids: Vec<_> = old.overview.iter().map(|i| (i.id.as_str(), i.shown)).collect();
        assert_eq!(ids, [("tools", true), ("media", true), ("mail", true), ("timers", true), ("scratch", false), ("clipboard", true)]);

        let c: Config = toml::from_str(
            r#"
            [[overview]]
            id = "clipboard"
            width = "half"
            shown = true
            [[overview]]
            id = "nope"
            width = "full"
            shown = true
            [[overview]]
            id = "media"
            width = "huge"
            shown = false
            [[overview]]
            id = "clipboard"
            width = "full"
            shown = false
            "#,
        )
        .unwrap();
        let got: Vec<_> = c.overview.iter().map(|i| (i.id.as_str(), i.width.as_str(), i.shown)).collect();
        assert_eq!(got[..2], [("clipboard", "half", true), ("media", "half", false)], "order kept, bad width -> default, repeats and unknown ids dropped");
        assert_eq!(got.len(), 6, "missing pieces appended");
        assert_eq!(got[2..].iter().map(|g| g.0).collect::<Vec<_>>(), ["tools", "mail", "timers", "scratch"]);

        // Round trip through the file format.
        let back: Config = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert_eq!(back.overview, c.overview);
    }
}
