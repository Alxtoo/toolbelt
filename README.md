# Toolbelt

A small Windows 11 tray app that gathers everyday micro-tools in one place: a clipboard manager, Gmail verification codes, timers and alarms, now-playing media, keep-awake, a scratchpad, screenshot OCR, a color picker and a unit / time-zone converter. Everything stays local; the only network connections are to your Gmail account (only if you set it up), to github.com to check for updates (can be turned off in Settings) and to api.github.com for the changelog on the About page (fetched when you open it, or only on request when update checks are off).

## Install

Download `Toolbelt_<version>_x64-setup.exe` from Releases and run it. It installs per user, so no admin rights are needed.
The installer isn't signed yet, so Windows SmartScreen shows a warning on the first run: choose **More info → Run anyway**.

## Use

- **Tray icon:** click it to open the small panel, double-click it for the full window, right-click it for the menu (Open, Settings, Keep awake, Start with Windows, Quit).
- **Hotkeys** (change them in Settings):

  | Hotkey | Action |
  |---|---|
  | `Ctrl+Shift+Space` | Open the panel |
  | `Ctrl+Alt+Shift+T` | Copy text from the screen |
  | `Ctrl+Alt+Shift+C` | Pick a color |
  | `Ctrl+Alt+V` | Show the latest copies at the mouse |

- **Clipboard:** type to search, `↑` `↓` to move, `Enter` to paste into the window you were in, `Ctrl+P` to pin, `Delete` to remove. Password managers' copies are never stored.
  `Ctrl+Alt+V` shows your 10 latest copies in a small menu at the mouse: rest the pointer on one to copy it, then press `Ctrl+V` yourself (the window you type in keeps the focus).
  - Copied images show as small pictures, and searching also finds them by the words in them (read on your PC by Windows; Settings → Clipboard turns this off and deletes the texts found).
  - `Shift+Enter` pastes without formatting: just the text, a file's path, or the words in an image. In the `Ctrl+Alt+V` menu, hold `Shift` while pointing; on the Clipboard page, use "Copy as plain text".
  - **Snippets** (Clipboard page) keep texts you paste often. The first 8 also show at the bottom of the `Ctrl+Alt+V` menu.
- **Search box:** the panel's search box also starts and finds things, shown above the clips:
  - `25m tea` or `7:30 weekdays wake up` starts a timer or sets an alarm;
  - a tool or page by name, in English or French (`ocr`, `keep awake`, `couleur`, `settings`, `réglages`);
  - snippets, which `Enter` pastes, and notes, which `Enter` opens.

  `Enter` still pastes the first clip that matches, unless the text is a conversion, a timer or exactly a tool's name; `↑` reaches the rows above.
- **Timers:** type `25m`, `10m tea`, `1h30 laundry` or `14:30 meeting`, or use the Timers page: presets, an h/m/s duration or an alarm time. Running timers get +1 / +5 min and pause.
  Alarms can repeat: `7:30 daily`, `7:30 weekdays wake up`, `18:00 mon,wed gym` (or `tous les jours`, `semaine`, `lun,mer`), or pick the days on the Timers page. Cancelling the waiting alarm stops the repeats. When something rings, "Snooze 5 min" (also in the notification) brings it back.
- **Gmail codes:**
  1. Turn on 2-Step Verification for your Google account.
  2. Create an app password at <https://myaccount.google.com/apppasswords>.
  3. Enter your address and that app password under Settings → Codes.

  New codes are copied automatically and cleared after 10 minutes. Toolbelt reconnects by itself when your network changes or comes back. The password is stored in Windows Credential Manager, and Toolbelt only reads mail (it never marks it read).
- **Media:** the Media page lists every player that reports to Windows (browser tabs, Spotify, …), each with its own controls. Click or drag the progress bar to seek (apps like Spotify or YouTube Music; browser tabs keep a read-only bar).
- **Colors:** click a swatch to edit it (hex, RGB, HSL) and save it to your palette with a name.
- **Scratchpad:** "Save as note" keeps a copy of the scratchpad in a list of notes you can reopen, rename, copy and delete.
  On the Scratchpad page the text is live Markdown (headings, lists, task lists, quotes, code, links, tables) with
  `$…$` / `$$…$$` formulas (KaTeX). Paste, drop or insert images; drag one to move it, drag its corner to resize.
  Ctrl+click a link to open it in your browser. Export a note as a Markdown file (images in a `<name>_files` folder,
  Obsidian-style `![alt|300](…)` widths), a self-contained HTML file, a PDF (print → "Microsoft Print to PDF") or
  copy it as rich text for Word, Outlook or Google Docs.
- **Convert:** type `10 km to mi`, `72f in c`, `1.5 GB to MiB`, `14:30 paris to tokyo` or `now in tokyo` on the Convert page, or straight into the panel's search box: the result shows on top, `Enter` copies it (and keeps it in the converter history), and while you type a number the panel suggests units and cities too (`Tab` inserts the first). On the page, suggestions complete units and cities as you type (`↑` `↓` to pick, `Enter` or `Tab` to insert, `Shift+Enter` always copies), and past conversions stay in a history you can reload, copy or delete. The Reference on the About page lists every unit, alias and time-zone name.
- **About:** version, the changelog from GitHub, your hotkeys and the converter reference.
- **Updates:** Toolbelt checks GitHub once a day and shows a notification when a new version is out. Install it from Settings → Updates; nothing is installed without your click.
- **Appearance:** Settings → Appearance switches between Subtle and Bold and between System, Light and Dark (System follows Windows' app mode, live). On Windows 11 the windows use the system glass (Acrylic / Mica), unless "Transparency effects" is off.
- **Layout:** collapse the sidebar with the button at its bottom; drag the column dividers to resize panes (double-click resets). The window has its own title bar: drag it to move, double-click it to maximize; Win+arrows and dragging to a screen edge snap as usual. Closing it keeps Toolbelt running in the tray.
- **Overview:** "Edit layout" lets you drag the cards into another order (or move them with the arrow keys on the grip), make each one full or half width, hide it, or bring a hidden one back; "Done" saves.
- **Panel:** the pill at the top of the panel shows the one thing that matters now (a finished timer, a new code, the next timer, the song playing) and opens briefly when it changes; click it to jump to that page.
- **Modules:** Settings → Modules turns each one on or off and chooses whether it shows on the Overview.

- **Data:** Settings → Data exports everything (database, settings, images, notes as Markdown, snippets as plain text, colors, converter history; clipboard history only if you tick it) to a folder you pick. Passwords are never exported.

Settings save as you change them (no Save button); a value that can't be used (e.g. a hotkey another app has) shows an error next to it and isn't saved.

Data lives in `%APPDATA%\Toolbelt` (`toolbelt.db`, `config.toml`, `images`). If `config.toml` can't be read, Toolbelt keeps it as `config.toml.bad-<time>`, starts with default settings and says so in Settings. Only a setting you change then replaces the file, and never before a copy of it was made. Clipboard history and snippets are encrypted for your Windows account (it protects the file if it's copied elsewhere, not against software running as you). Toolbelt backs up `toolbelt.db` to `backups` after each update and otherwise once a day, keeping the 7 newest; to restore one, quit Toolbelt, rename `toolbelt.db`, copy the backup in its place as `toolbelt.db` and start Toolbelt again. Errors are logged to `logs` (no clipboard content, codes, addresses or passwords).

## Build

You need Rust 1.90 or newer, Node with pnpm, and the WebView2 runtime (already on Windows 11).

```sh
pnpm install
pnpm tauri dev      # run in development
pnpm test           # converter, color and media unit tests
cd src-tauri && cargo test
```

### End-to-end test

`pnpm e2e` drives the real app (WebView2) over WebDriver: it builds a debug exe into `G:\tb-tmp\target-e2e` (override with `E2E_TARGET_DIR`; `TB_TMP` moves all of `G:\tb-tmp`), downloads `tauri-driver` and the Microsoft Edge WebDriver matching the installed WebView2 into `G:\tb-tmp\e2e-tools` once, and runs the app as an isolated test instance (`TOOLBELT_DATA_DIR`, SPEC NF-3) on fixtures with very long texts, paths, titles and labels. It never touches your data, your Gmail credential, hotkeys, autostart or the network, and runs beside an open Toolbelt. It opens the main window, the flyout and the recent copies menu, visits every page at 640×400 and 900×560 (flyout at 380 wide, the menu at its real size) and fails on uncaught JS errors and anything wider than the window; it also tries Convert suggestions and Overview's Edit layout. Screenshots and `report.json` go to `G:\tb-tmp\e2e-out\<run>`. `--skip-build` reuses the last build, `--keep` keeps the test data folder.

### Release

Updates are signed with a minisign key. The public key is in `src-tauri/tauri.conf.json`; the private key lives outside the repo, by default in `%USERPROFILE%\.tauri\toolbelt-updater.key` (no password). **Back it up somewhere safe: losing it means installed copies can't update any more** (they only accept updates signed with it). Never commit it.

On `main`, with the same version in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json` (bump all three, run `cargo check` in `src-tauri` so `Cargo.lock` follows, commit):

```powershell
pnpm release                                     # checks, cargo test, pnpm test, pnpm check, signed build, latest.json; publishes nothing
pnpm release --publish --notes notes-0.6.0.md   # same, then after a y/N prompt: tag, push, GitHub release, live check
```

It refuses on a dirty tree, another branch, mismatched versions or an existing tag `v<version>`. It signs with `%USERPROFILE%\.tauri\toolbelt-updater.key` and honours `CARGO_TARGET_DIR`. `--publish` needs `gh` logged in; it uploads the setup .exe and `latest.json` and then checks the updater URL serves the new version.

By hand, the same steps are:

1. Bump `version` in `src-tauri/tauri.conf.json` (and `package.json` / `Cargo.toml`).
2. Build and sign (PowerShell):

   ```powershell
   # the key file's path or its contents; the Tauri 2 CLI doesn't read TAURI_SIGNING_PRIVATE_KEY_PATH
   $env:TAURI_SIGNING_PRIVATE_KEY = "$env:USERPROFILE\.tauri\toolbelt-updater.key"
   pnpm tauri build
   pnpm release:manifest
   ```

   This produces, in `<target>/release/bundle/nsis` (`<target>` = `CARGO_TARGET_DIR` or `src-tauri/target`): `Toolbelt_<version>_x64-setup.exe`, its `.sig`, and `latest.json`.
3. Create the GitHub release `v<version>` and upload `Toolbelt_<version>_x64-setup.exe` and `latest.json`. Installed copies read `https://github.com/Alxtoo/toolbelt/releases/latest/download/latest.json`, so the release must be the latest one (not a draft or pre-release) and the repository public.

`docs/SPEC.md` is the specification; it explains how to add a module.
