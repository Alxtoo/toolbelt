use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
    /// Color mode: "system" (follows Windows' app mode, live), "light" or "dark" (see `mode`). Combines with `theme`.
    pub mode: String,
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
            mode: "system".into(),
            overview: default_overview(),
        }
    }
}

/// A known look, else the default one (a hand-edited config.toml can hold anything).
pub fn theme(t: &str) -> String {
    if t == "bold" { "bold".into() } else { "subtle".into() }
}

/// A known color mode, else "system".
pub fn mode(m: &str) -> String {
    if m == "light" || m == "dark" { m.into() } else { "system".into() }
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

/// Why config.toml couldn't be used at startup (shown in Settings until a save writes a good file).
static PROBLEM: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn problem() -> Option<String> {
    PROBLEM.lock().unwrap().clone()
}

/// Loads the config. Only a missing file gets the defaults written. A file that can't be read, isn't UTF-8 or isn't
/// valid TOML is never overwritten at startup: it's copied to `config.toml.bad-<unix time>` and the app runs on defaults
/// in memory, saying so in Settings (M4).
pub fn load() -> Config {
    let (c, problem) = load_from(&path(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
    if problem.is_some() {
        // The message itself can quote a value from the file; Settings shows it, the log doesn't (LG-1).
        crate::logln!("config.toml unusable, running on defaults");
    }
    *PROBLEM.lock().unwrap() = problem;
    c
}

fn load_from(file: &Path, now: u64) -> (Config, Option<String>) {
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let c = Config::default();
            let _ = save_to(file, &c);
            return (c, None);
        }
        Err(e) => return (Config::default(), Some(format!("config.toml couldn't be read ({e}); using the default settings for now."))),
    };
    let why = match std::str::from_utf8(&bytes) {
        Err(_) => "it isn't UTF-8 text".to_string(),
        Ok(s) => match parse(s) {
            Ok(c) => return (c, None),
            Err(e) => e.message().to_string(),
        },
    };
    let mut bad = file.as_os_str().to_owned();
    bad.push(format!(".bad-{now}"));
    let kept = match std::fs::copy(file, &bad) {
        Ok(_) => format!("it was kept as {}", Path::new(&bad).file_name().unwrap_or_default().to_string_lossy()),
        Err(e) => format!("it couldn't be backed up ({e})"),
    };
    (Config::default(), Some(format!("config.toml couldn't be read: {why}; {kept}. Using the default settings; a change here saves a new config.toml.")))
}

/// A malformed file is logged by line only: toml/serde errors quote the offending value (LG-1).
pub(crate) fn parse(s: &str) -> Result<Config, toml::de::Error> {
    toml::from_str(s).inspect_err(|e: &toml::de::Error| {
        let line = e.span().map(|r| s[..r.start.min(s.len())].matches('\n').count() + 1);
        crate::logln!("config.toml invalid{}", line.map(|l| format!(" at line {l}")).unwrap_or_default());
    })
}

pub fn save(c: &Config) -> Result<(), String> {
    save_to(&path(), c)?;
    *PROBLEM.lock().unwrap() = None;
    Ok(())
}

/// Writes a synced temp file next to `file`, then renames it over `file` (replacing it atomically), so a failed or
/// interrupted write never leaves a truncated config. Callers hold the config lock, so one temp name is enough.
fn save_to(file: &Path, c: &Config) -> Result<(), String> {
    use std::io::Write;
    let s = toml::to_string_pretty(c).map_err(|e| e.to_string())?;
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(s.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, file) // MoveFileExW(REPLACE_EXISTING) on Windows
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Couldn't save config.toml: {e}")
    })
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
        assert_eq!(c.mode, "system", "an older config.toml follows Windows");
        assert_eq!((mode("light").as_str(), mode("dark").as_str(), mode("sepia").as_str()), ("light", "dark", "system"));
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

    /// A scratch folder under target/ (on the build drive, never %TEMP%), emptied first.
    fn scratch(name: &str) -> PathBuf {
        let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("config-test").join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// M4: only a missing file gets defaults written; a bad file is kept and backed up; saves replace the file whole.
    #[test]
    fn load_and_save_never_lose_the_file() {
        let d = scratch("m4");
        let f = d.join("config.toml");
        let (c, p) = load_from(&f, 1);
        assert!(p.is_none());
        assert_eq!(load_from(&f, 1).0.hotkey, c.hotkey, "defaults written for a missing file");

        let mine = Config { hotkey: "Ctrl+Alt+K".into(), ..Config::default() };
        save_to(&f, &mine).unwrap();
        assert_eq!(load_from(&f, 2).0.hotkey, "Ctrl+Alt+K");
        assert!(!d.join("config.toml.tmp").exists(), "no temp file left");

        for (n, bytes) in [(10u64, b"hotkey = \"Ctrl+\xff\"\n".to_vec()), (11, b"hotkey = [oops".to_vec())] {
            std::fs::write(&f, &bytes).unwrap();
            let (c, p) = load_from(&f, n);
            assert_eq!(c.hotkey, Config::default().hotkey, "defaults in memory");
            assert!(p.unwrap().contains(&format!("config.toml.bad-{n}")));
            assert_eq!(std::fs::read(&f).unwrap(), bytes, "the bad file is left as it was");
            assert_eq!(std::fs::read(d.join(format!("config.toml.bad-{n}"))).unwrap(), bytes, "and backed up");
        }

        // A save that can't complete (the target is a folder) leaves the old file alone and no temp file.
        let dir_target = d.join("sub");
        std::fs::create_dir_all(dir_target.join("x")).unwrap();
        assert!(save_to(&dir_target, &mine).is_err());
        assert!(dir_target.join("x").exists() && !d.join("sub.tmp").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
