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
    /// Global hotkey for the recent copies at the mouse (CB-8).
    pub quick_hotkey: String,
    pub history_limit: u32,
    /// CB-10: "Find text in copied images". Off also wipes the texts already found.
    pub clipboard_ocr: bool,
    /// Module name -> enabled. Missing entries count as enabled.
    pub modules: BTreeMap<String, bool>,
    /// Gmail address for M3 (not secret; the app password is in Credential Manager). Set by mail_save/mail_forget.
    pub mail_address: String,
    /// UP-1: look for a new release on GitHub 15 s after start and every 24 h.
    pub check_updates: bool,
    /// Look: "subtle" or "bold" (see `theme`). Applies live to every window.
    pub theme: String,
    /// Color mode: "system" (follows Windows' app mode, live), "light" or "dark" (see `mode`). Combines with `theme`.
    pub mode: String,
    /// The Overview's cards, in order (see `overview`). A disabled module's card never shows, whatever this says.
    #[serde(deserialize_with = "overview")]
    pub overview: Vec<OverviewItem>,
    /// Flyout header buttons (`FLYOUT_BUTTONS`) -> shown. A missing entry counts as shown, except "open" (Open Toolbelt,
    /// off by default since the Edit button took its place); a disabled module's button never shows, whatever this says.
    pub flyout_buttons: BTreeMap<String, bool>,
    /// Flyout header icon size in px: 16, 20 or 24 (anything else reads as 20).
    #[serde(deserialize_with = "icon_size")]
    pub flyout_icon_size: u32,
    /// The "Now playing" card in the flyout (the media module must be on too). Off by default: the island expands into
    /// the track's card on hover instead.
    pub flyout_media: bool,
    /// The flyout island's background (FL-1, FL-2): one of `ISLAND_STYLES` (anything else reads as "cover").
    #[serde(deserialize_with = "island_style")]
    pub island_style: String,
    /// The island's star specks, and its glows' slow drift while open.
    pub island_stars: bool,
    pub island_motion: bool,
    /// Glow intensity: one of `ISLAND_GLOWS` (anything else reads as "normal").
    #[serde(deserialize_with = "island_glow")]
    pub island_glow: String,
}

/// The flyout header's buttons, the only keys `flyout_buttons` may hold when the flyout saves it (`flyout_layout_save`).
pub const FLYOUT_BUTTONS: [&str; 6] = ["ocr", "colors", "awake", "settings", "edit", "open"];

/// The island's background styles and glow intensities, the only values the flyout may save (`flyout_layout_save`).
pub const ISLAND_STYLES: [&str; 7] = ["cover", "blur", "night", "aurora", "sunset", "ocean", "mono"];
pub const ISLAND_GLOWS: [&str; 3] = ["subtle", "normal", "vivid"];

fn known<'de, D: serde::Deserializer<'de>>(d: D, list: &[&str], default: &str) -> Result<String, D::Error> {
    let s = String::deserialize(d)?;
    Ok(if list.contains(&s.as_str()) { s } else { default.into() })
}
fn island_style<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    known(d, &ISLAND_STYLES, "cover")
}
fn island_glow<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    known(d, &ISLAND_GLOWS, "normal")
}

fn icon_size<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let n = u32::deserialize(d)?;
    Ok(if matches!(n, 16 | 20 | 24) { n } else { 20 })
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
            quick_hotkey: "Ctrl+Alt+V".into(),
            history_limit: 500,
            clipboard_ocr: true,
            modules: BTreeMap::from([("clipboard".into(), true), ("timers".into(), true), ("mail".into(), true), ("media".into(), true)]),
            mail_address: String::new(),
            check_updates: true,
            theme: "subtle".into(),
            mode: "system".into(),
            overview: default_overview(),
            flyout_buttons: BTreeMap::new(),
            flyout_icon_size: 20,
            flyout_media: false,
            island_style: "cover".into(),
            island_stars: true,
            island_motion: true,
            island_glow: "normal".into(),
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
/// ISO-01: honoured only by a build compiled with `TOOLBELT_REQUIRE_ISOLATION` (`pnpm e2e`); any other build ignores it.
pub fn isolated_dir() -> Option<PathBuf> {
    option_env!("TOOLBELT_REQUIRE_ISOLATION")?;
    std::env::var_os("TOOLBELT_DATA_DIR").filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// ISO-01: the isolated folder must not be, or be inside, the real install's data: `%APPDATA%\Toolbelt` or its WebView2
/// profile `%LOCALAPPDATA%\dev.toolbelt.app` (from the environment and from the profile folder, in case one was changed),
/// and must hold no link or junction (R2-08).
pub fn check_isolated(dir: &Path) -> Result<(), String> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = env("USERPROFILE");
    let roaming = [env("APPDATA"), home.as_ref().map(|h| h.join(r"AppData\Roaming"))];
    let local = [env("LOCALAPPDATA"), home.as_ref().map(|h| h.join(r"AppData\Local"))];
    let real: Vec<PathBuf> = roaming.into_iter().flatten().map(|p| p.join("Toolbelt"))
        .chain(local.into_iter().flatten().map(|p| p.join("dev.toolbelt.app")))
        .collect();
    refuse_inside(dir, &real)
}

fn refuse_inside(dir: &Path, real: &[PathBuf]) -> Result<(), String> {
    let d = resolve(dir).ok_or("TOOLBELT_DATA_DIR can't be resolved")?;
    match real.iter().find(|r| resolve(r).is_some_and(|r| d.starts_with(r))) {
        Some(r) => Err(format!("TOOLBELT_DATA_DIR is (or is inside) the real Toolbelt data folder {}: refused", r.display())),
        None => refuse_links(dir),
    }
}

/// R2-08: a reused folder must hold no junction, symbolic link or other reparse point anywhere inside (`logs`,
/// `webview2`, `toolbelt.db`… pointing into the real profile would pass the root check). Links are never followed here.
fn refuse_links(dir: &Path) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400; // FILE_ATTRIBUTE_REPARSE_POINT
    let cant = |p: &Path| format!("TOOLBELT_DATA_DIR: can't check {} for links: refused", p.display());
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let entries = match std::fs::read_dir(&d) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && d == dir => return Ok(()), // a new folder
            Err(_) => return Err(cant(&d)),
        };
        for e in entries {
            let p = e.map_err(|_| cant(&d))?.path();
            let m = std::fs::symlink_metadata(&p).map_err(|_| cant(&p))?;
            if m.file_attributes() & REPARSE_POINT != 0 {
                return Err(format!("TOOLBELT_DATA_DIR holds a link or junction ({}): refused", p.display()));
            }
            if m.is_dir() {
                stack.push(p);
            }
        }
    }
    Ok(())
}

/// Absolute and lowercased (Windows paths are case-insensitive), with its longest existing part canonicalized, which
/// follows junctions and symbolic links. `..` is resolved by `absolute` first, as Windows itself does.
fn resolve(p: &Path) -> Option<PathBuf> {
    let p = std::path::absolute(p).ok()?;
    let mut rest = Vec::new();
    let mut base = p.as_path();
    let canon = loop {
        match std::fs::canonicalize(base) {
            Ok(c) => break c,
            Err(_) => {
                rest.push(base.file_name()?);
                base = base.parent()?;
            }
        }
    };
    let full = rest.into_iter().rev().fold(canon, |acc, n| acc.join(n));
    Some(PathBuf::from(full.to_string_lossy().to_lowercase()))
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
static PROBLEM: std::sync::Mutex<Option<Problem>> = std::sync::Mutex::new(None);

#[derive(Debug)]
struct Problem {
    message: String,
    /// The copy of the file made at startup, if one could be made.
    copy: Option<PathBuf>,
}

pub fn problem() -> Option<String> {
    PROBLEM.lock().unwrap().as_ref().map(|p| p.message.clone())
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// `config.toml.bad-<unix time>`
fn bad_name(file: &Path, now: u64) -> PathBuf {
    let mut bad = file.as_os_str().to_owned();
    bad.push(format!(".bad-{now}"));
    bad.into()
}

/// Loads the config. Only a missing file gets the defaults written. A file that can't be read, isn't UTF-8 or isn't
/// valid TOML is never overwritten at startup: it's copied to `config.toml.bad-<unix time>` and the app runs on defaults
/// in memory, saying so in Settings (M4).
pub fn load() -> Config {
    let (c, problem) = load_from(&path(), now());
    if problem.is_some() {
        // The message itself can quote a value from the file; Settings shows it, the log doesn't (LG-1).
        crate::logln!("config.toml unusable, running on defaults");
    }
    *PROBLEM.lock().unwrap() = problem;
    c
}

fn load_from(file: &Path, now: u64) -> (Config, Option<Problem>) {
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let c = Config::default();
            let _ = save_to(file, &c);
            return (c, None);
        }
        Err(e) => {
            let message = format!("config.toml couldn't be read ({e}); using the default settings for now. A change here keeps it as a copy first, then saves a new config.toml.");
            return (Config::default(), Some(Problem { message, copy: None }));
        }
    };
    let why = match std::str::from_utf8(&bytes) {
        Err(_) => "it isn't UTF-8 text".to_string(),
        Ok(s) => match parse(s) {
            Ok(c) => return (c, None),
            Err(e) => e.message().to_string(),
        },
    };
    let bad = bad_name(file, now);
    let (kept, copy) = match std::fs::copy(file, &bad) {
        Ok(_) => (format!("it was kept as {}", bad.file_name().unwrap_or_default().to_string_lossy()), Some(bad)),
        Err(e) => (format!("it couldn't be backed up ({e})"), None),
    };
    let message = format!("config.toml couldn't be read: {why}; {kept}. Using the default settings; a change here saves a new config.toml.");
    (Config::default(), Some(Problem { message, copy }))
}

/// A malformed file is logged by line only: toml/serde errors quote the offending value (LG-1).
pub(crate) fn parse(s: &str) -> Result<Config, toml::de::Error> {
    toml::from_str(s).inspect_err(|e: &toml::de::Error| {
        let line = e.span().map(|r| s[..r.start.min(s.len())].matches('\n').count() + 1);
        crate::logln!("config.toml invalid{}", line.map(|l| format!(" at line {l}")).unwrap_or_default());
    })
}

/// A change the user made. Anything the app writes on its own goes through `save_auto`.
pub fn save(c: &Config) -> Result<(), String> {
    save_over(&path(), c, &mut PROBLEM.lock().unwrap(), now())
}

/// A write the user didn't ask for (the startup address sync): while config.toml is unusable the app runs on defaults,
/// so it stays in memory instead of replacing the user's file.
pub fn save_auto(c: &Config) -> Result<(), String> {
    save_auto_to(&path(), c, &PROBLEM.lock().unwrap())
}

fn save_auto_to(file: &Path, c: &Config, problem: &Option<Problem>) -> Result<(), String> {
    if problem.is_some() { Ok(()) } else { save_to(file, c) }
}

/// Saves, and clears `problem`. A file that was unusable at startup is only replaced once a copy of it as it is now
/// exists: the one made then, or a new one (it couldn't be read then, or it was edited since). No copy: refused.
fn save_over(file: &Path, c: &Config, problem: &mut Option<Problem>, now: u64) -> Result<(), String> {
    if let Some(p) = problem {
        let kept = p.copy.as_ref().is_some_and(|k| matches!((std::fs::read(k), std::fs::read(file)), (Ok(a), Ok(b)) if a == b));
        if !kept {
            let bad = bad_name(file, now);
            match std::fs::copy(file, &bad) {
                Ok(_) => p.copy = Some(bad),
                Err(_) if std::fs::symlink_metadata(file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) => {} // nothing to keep
                Err(e) => return Err(format!("Not saved: the existing config.toml can't be read or copied, so it was left alone ({e})")),
            }
        }
    }
    save_to(file, c)?;
    *problem = None;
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
        assert_eq!(c.quick_hotkey, "Ctrl+Alt+V", "an older config.toml gets the default hotkey");
        assert!(c.clipboard_ocr, "on by default");
        assert_eq!((mode("light").as_str(), mode("dark").as_str(), mode("sepia").as_str()), ("light", "dark", "system"));
    }

    /// ISO-01: the isolated folder can't be the real data folder, a folder inside it, another spelling of it, or a
    /// junction to it.
    #[test]
    fn isolated_dir_never_reaches_real_data() {
        let d = crate::log::test_dir("iso");
        let real = d.join("Roaming").join("Toolbelt");
        std::fs::create_dir_all(&real).unwrap();
        let reals = [real.clone(), d.join("Local").join("dev.toolbelt.app")]; // the second doesn't exist
        for bad in [real.clone(), real.join("sub"), real.join(r"a\b"), d.join(r"ROAMING\toolbelt"), d.join(r"Roaming\x\..\Toolbelt\new"),
                    d.join(r"Local\dev.toolbelt.app\EBWebView")] {
            assert!(refuse_inside(&bad, &reals).is_err(), "{bad:?}");
        }
        for ok in [d.join("e2e-data"), d.join("Roaming"), d.join("Roaming").join("Toolbelt2"), d.join(r"Local\dev.toolbelt.app2")] {
            assert_eq!(refuse_inside(&ok, &reals), Ok(()), "{ok:?}");
        }
        // A junction to the real folder (mklink /J needs no privilege).
        let link = d.join("link");
        let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&real).output().is_ok_and(|o| o.status.success());
        assert!(made, "couldn't create the junction");
        assert!(refuse_inside(&link, &reals).is_err(), "junction followed");
        assert!(refuse_inside(&link.join("new"), &reals).is_err(), "inside a junction");
        std::fs::remove_dir(&link).unwrap(); // removes the junction only
        // R2-08: a reused root whose child (or a deeper entry) is a junction into the real profile.
        let reused = d.join("reused");
        std::fs::create_dir_all(reused.join("images")).unwrap();
        std::fs::write(reused.join("config.toml"), "").unwrap();
        assert_eq!(refuse_inside(&reused, &reals), Ok(()), "plain files and folders");
        for child in [reused.join("logs"), reused.join(r"images\sub")] {
            let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&child).arg(&real).output().is_ok_and(|o| o.status.success());
            assert!(made, "couldn't create the junction");
            assert!(refuse_inside(&reused, &reals).is_err(), "{child:?} is a junction");
            std::fs::remove_dir(&child).unwrap();
        }
        assert_eq!(refuse_inside(&reused, &reals), Ok(()));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(isolated_dir().is_some(), option_env!("TOOLBELT_REQUIRE_ISOLATION").is_some() && std::env::var_os("TOOLBELT_DATA_DIR").is_some_and(|v| !v.is_empty()),
                   "a normal build ignores TOOLBELT_DATA_DIR");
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

    #[test]
    fn flyout_header_defaults_for_an_older_config() {
        let old: Config = toml::from_str("history_limit = 10\ntheme = \"bold\"\n\n[modules]\nmail = false\n").unwrap();
        assert!(old.flyout_buttons.is_empty(), "default header buttons");
        assert_eq!((old.flyout_icon_size, old.flyout_media), (20, false));
        assert_eq!((old.history_limit, old.theme.as_str(), old.enabled("mail")), (10, "bold", false), "the rest still loads");
        let c: Config = toml::from_str("flyout_icon_size = 24\nflyout_media = false\n\n[flyout_buttons]\nocr = false\n").unwrap();
        assert_eq!((c.flyout_icon_size, c.flyout_media, c.flyout_buttons.get("ocr")), (24, false, Some(&false)));
        assert_eq!(toml::from_str::<Config>("flyout_icon_size = 99").unwrap().flyout_icon_size, 20, "unknown size reads as Medium");
        let back: Config = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert_eq!((back.flyout_icon_size, back.flyout_media, back.flyout_buttons), (24, false, c.flyout_buttons));
    }

    #[test]
    fn island_look_defaults_for_an_older_config() {
        let old: Config = toml::from_str("history_limit = 10\nflyout_icon_size = 24\n").unwrap();
        assert_eq!((old.island_style.as_str(), old.island_stars, old.island_motion, old.island_glow.as_str()), ("cover", true, true, "normal"));
        assert_eq!(old.flyout_icon_size, 24, "the rest still loads");
        let c: Config = toml::from_str("island_style = \"aurora\"\nisland_stars = false\nisland_motion = false\nisland_glow = \"vivid\"\n").unwrap();
        assert_eq!((c.island_style.as_str(), c.island_stars, c.island_motion, c.island_glow.as_str()), ("aurora", false, false, "vivid"));
        let bad: Config = toml::from_str("island_style = \"plaid\"\nisland_glow = \"max\"\n").unwrap();
        assert_eq!((bad.island_style.as_str(), bad.island_glow.as_str()), ("cover", "normal"), "unknown values read as the defaults");
        let back: Config = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert_eq!((back.island_style, back.island_stars, back.island_motion, back.island_glow), (c.island_style, false, false, c.island_glow));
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
            assert!(p.unwrap().message.contains(&format!("config.toml.bad-{n}")));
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

    /// F2: while config.toml is unusable, only a user's change writes it, and never without a copy of what it replaces.
    #[test]
    fn unusable_file_is_only_replaced_by_the_user_and_kept() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = scratch("f2");
        let f = d.join("config.toml");
        let mine = Config { hotkey: "Ctrl+Alt+K".into(), ..Config::default() };
        let bad = |n: u64| std::fs::read(d.join(format!("config.toml.bad-{n}")));

        // Invalid: the startup sync writes nothing and keeps the warning; the copy made at load is enough for a save.
        std::fs::write(&f, "hotkey = [oops").unwrap();
        let (c, mut p) = load_from(&f, 1);
        save_auto_to(&f, &c, &p).unwrap();
        assert!(p.is_some());
        assert_eq!(std::fs::read(&f).unwrap(), b"hotkey = [oops", "the sync stays in memory");
        save_over(&f, &mine, &mut p, 2).unwrap();
        assert!(p.is_none() && bad(1).unwrap() == b"hotkey = [oops" && bad(2).is_err(), "kept once");
        assert_eq!(load_from(&f, 3).0.hotkey, "Ctrl+Alt+K");
        save_auto_to(&f, &c, &p).unwrap();
        assert_ne!(load_from(&f, 3).0.hotkey, "Ctrl+Alt+K", "a usable file is synced");

        // Repaired by hand while the app ran on defaults: that version is kept too.
        std::fs::write(&f, "oops = [").unwrap();
        let (_, mut p) = load_from(&f, 10);
        std::fs::write(&f, "hotkey = \"Ctrl+Alt+R\"").unwrap();
        save_over(&f, &mine, &mut p, 11).unwrap();
        assert_eq!(bad(11).unwrap(), b"hotkey = \"Ctrl+Alt+R\"");

        // Unreadable at startup (another app holds it): no copy then, a save is refused until one can be made.
        std::fs::write(&f, "hotkey = \"Ctrl+Alt+U\"").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let (_, mut p) = load_from(&f, 20);
        assert!(p.as_ref().is_some_and(|p| p.copy.is_none()));
        assert!(save_over(&f, &mine, &mut p, 21).unwrap_err().starts_with("Not saved"));
        assert!(p.is_some(), "still said in Settings");
        drop(held);
        assert_eq!(std::fs::read(&f).unwrap(), b"hotkey = \"Ctrl+Alt+U\"");
        save_over(&f, &mine, &mut p, 22).unwrap();
        assert!(p.is_none() && bad(22).unwrap() == b"hotkey = \"Ctrl+Alt+U\"");

        // The file is gone by then: nothing to keep.
        std::fs::write(&f, "oops = [").unwrap();
        let (_, mut p) = load_from(&f, 30);
        std::fs::remove_file(&f).unwrap();
        save_over(&f, &mine, &mut p, 31).unwrap();
        assert!(p.is_none() && bad(31).is_err() && f.exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
