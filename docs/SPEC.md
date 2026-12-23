# Toolbelt — Specification (v1, agreed 2026-12-05)

A small Windows 11 tray app: one place for everyday micro-tools. First goal: replace ClipClip.
Local-only, starts fast, ~0% CPU idle. UI language: English.

## Stack

- **Tauri 2** (Rust core) + **Svelte 5 + TypeScript + Vite** frontend, **pnpm**.
- SQLite via `rusqlite` (bundled) for persisted data. Config: TOML in `%APPDATA%\Toolbelt\config.toml`.
- CSP keeps `connect-src ipc: http://ipc.localhost` (Tauri's IPC protocol). Without it the WebView blocks IPC, Tauri falls back to postMessage, and raw binary responses (clipboard images) arrive as number arrays: the 0.2.0 broken image preview.
- Per-user UI conveniences (sidebar collapsed, pane widths) live in the WebView's localStorage, read and written inside try/catch; losing them only resets the layout.
- Secrets (later: Gmail) in Windows Credential Manager via `keyring`. Never in config, DB or logs.
- Target: Windows 11 only for v1.

## Windows / surfaces

| Surface | Opened by | Content |
|---|---|---|
| **Flyout** (~320×440, borderless, rounded, dark, anchored bottom-right above tray) | Tray single-click, global hotkey (`Ctrl+Shift+Space`, configurable) | Module cards + search box focused. Hides on blur / `Esc`. |
| **Main window** (~900×560, resizable, own title bar: UI-4) | Tray double-click, "Open Toolbelt" in tray menu / flyout (that flyout button is off by default, FL-2; the flyout's gear opens Settings) | Full UI per module. Clipboard: left sidebar (Recent, Pinned, Snippets (CB-12), Collections), table (Title, Type, Date/time relative), search, preview pane. Columns are separated by draggable splitters (UI-2); the app sidebar collapses to an icon rail (UI-1). |
| **Recent copies menu** (window `quick`, 300 px wide, 28 px per row, at the mouse) | Global hotkey (`Ctrl+Alt+V`, configurable) | The 10 newest clips, then the first 8 snippets (CB-12); hovering one copies it. Never takes the focus; closes by itself (CB-8). |
| **Tray menu** (right-click) | — | Open, Settings, Keep awake ✓, Start with Windows ✓, Quit |

Look (v0.4, mockup `design/pretty-mockup.html`; light mode v0.6): glass, dark or light (color mode, UI-3). Two themes, picked in Settings → Appearance (UI-3), are token sets
in `src/app.css` on `<html data-theme>` × `<html data-mode>` (four sets), never forked components: **Subtle** (default; faint green/violet corner tints, light
translucent cards) and **Bold** (a CSS mesh gradient, darker cards with a hairline, a glow of the cover's colors under the media
cover). Windows 11 gives the flyout Acrylic (with rounded window corners) and the main window Mica, both tinted for the color mode; the page is then
translucent (`data-glass`). On Windows 10 or with "Transparency effects" off it stays opaque. Body text keeps WCAG AA contrast.
No accent bars or dots, anywhere (v0.4): state reads from the key value's text color (timer digits amber, an error red, a
conversion's green glyph), small Lucide icons and the beam. Color semantics: green = OK/new, amber = running/pending,
red = alert/error, grey/muted = idle. Selection is a plain background (`--card-sel`).
**Primitives and scales (v0.7)**, defined once in `src/app.css` ("Primitives"); components keep only their layout:
- Scales (tokens on `:root`): spacing on a 4 px grid (2 for hairline gaps): 2 4 6 8 12 16 20 24; radii `--r-xs` 4
  (kbd, thumbnails), `--r-sm` 6 (buttons, chips, tabs, nav and menu items), `--r-md` 8 (inputs, list rows, menus,
  segmented controls), `--r-lg` 10 (cards and sections; the flyout panel stays 8 = the window corners); type `--fs-xs` 11
  (meta, section headings), `--fs-sm` 12 (hints, small buttons), `--fs-md` 13 (body), `--fs-lg` 15 (card titles, values),
  `--fs-xl` 16 (page titles), bigger only for digits and codes; control heights `--h-md` 28 and `--h-sm` 24.
- Buttons: a plain `<button>` is quiet (text or icon, a background on hover); `.btn` boxed (secondary), `.btn.primary`
  the main action of its group (the selected fill, semibold), `.btn.quiet` boxless with the same metrics, `.small` 24 px;
  `.icon-btn` a square icon-only button (28, `.small` 24); `.danger` turns red on hover; disabled = faded, no hover. Filled
  controls (primary, chips, the media transport) hover by mixing 7 % of the foreground into `--card-sel`, never a filter.
- Fields: inputs and selects 28 px (`.small` 24), radius 8, the focus colour on the border plus the keyboard ring;
  `aria-invalid` / `.bad` red border. **On/off settings are always a switch** (a checkbox with `role="switch"`, `.switch`,
  one size) with its label in a `.check` row: Settings (General, Modules, Updates, Data), Settings → Flyout and the
  flyout's Edit sheet alike. Choices of 2-4 are a segmented control (`.seg`: colour mode, icon size, glow).
- `.surface` (card colour, the Bold hairline, radius 10) for cards, sections, tiles and sheets; `.menu` for menus and
  suggestion lists (always opaque `--popup`); `.chip`; `.heading` (11 px semibold caps, muted) for section headings; `h2`
  page titles; `.hint` (12 px muted) helper text; `.error`, `.ok`, `.err` state text; `kbd`.
- Icons 16 by default (also in rows and small buttons), 20 in the sidebar, flyout lists and media, the flyout header per
  FL-2. Focus ring (2 px `--focus`) on every focusable control, for keyboard focus; the flyout search stays ring-less.
  Hover/press transitions `--fast` (100 ms). The island keeps its own look (night glass); only its tokens are shared.
**Border beam** (`.beam` in `app.css`): a soft white light (in light mode a soft dark one; colors only from `--beam*` tokens) running around an item's border, only for time-related state: a
verification code while it is valid (flyout tile, Overview "Latest code", Codes page), a timer in its last 60 s, a fired timer or
alarm until it is dismissed. It runs only while its window is shown (NF-1) and is a static faint border under
`prefers-reduced-motion`. Motion: changed timer digits and code characters flip (split-flap, v0.5); the flyout's first clip rows slide in once per open (≤ 200 ms);
other animations ≤ 120 ms.
**Motion (v0.5)**, all of it only on a change (no animation runs while nothing changes), none in a hidden window
(`data-hidden`) and none (or a static fallback) under `prefers-reduced-motion`:
- **Split-flap characters** (`lib/Digits.svelte`, `.flap` in `app.css`): a changed timer digit or code character flips like a
  departure board (old top half folds down, new bottom half swings in with a spring, 320 ms); the flap layers are removed when
  they land. Replaces the 0.4 slide.
- **Progressive blur edges** (`lib/edges.ts`, `.edges`): scrollable lists (flyout clips, Clipboard page collections and list,
  notes list) blur what is scrolled off, deeper towards the edge (three stacked `backdrop-filter` bands: 1/3/6 px), only on an
  edge that has more content. Measured in Chromium (all processes): no idle cost, a beam under the edge included (~6 % with or
  without); about +20 % of a core only while actively scrolling. Fallback if WebView2 + Acrylic shows a cost: a `mask-image` fade.
- **Shimmer** (`.shimmer`): a soft light sweeping across loading text (Gmail "Connecting…", "Checking…" for updates, the
  download line, "Testing the login…"); it runs only while the class is on (~30 fps steps).
- **Island** (`lib/Island.svelte`, priority in `lib/island.ts`): see FL-1.
**Icons** are drawn smooth, as plain vectors (the way a PDF viewer draws them): `lib/Icon.svelte` renders Lucide's own
drawing with its normal 2-unit stroke (1.33 px at 16 px, 1.67 px at 20 px), in a box rounded to whole device pixels. Sizes:
default 16, sidebar, flyout media buttons and clip-type glyphs 20, flyout header 16 / 20 / 24 (FL-2, default 20). History: 0.5 drew them at 14 px with the
stroke forced to whole device pixels (thin); 0.6 also hinted them onto the pixel grid (`lib/hint.ts`, removed: sharper but
distorted); a trial of pixel-snapped Fluent UI System Icons was sharp but looked thin and stair-stepped, so the user chose
smooth Lucide at the bigger sizes. Only the icons named in `lib/icons.ts` are bundled (`__iconData` of each Lucide icon
module via `import.meta.glob`); `scripts/icons.test.mjs` checks the glob and the names agree.
The beam costs ~5-10 % of one core per window while shown,
almost all per-frame compositing (GPU process); no cheaper look-alike was found (v0.6 measurement: ≤ 36 % less), so it stays.
Don't put icons in layers that are transformed by fractional amounts while at rest.

## Icons (agreed 2026-12-05)

- **App/tray mark: "card stack"**: the panel in miniature, a front card with a green accent bar and two lines behind it.
  Master: `design/mark.svg` (24×24, `currentColor` strokes, green bar fixed `#3ccf8e`).
  Tune it to the pixel grid at 16/20/24/32 px so it stays crisp.
- **Tray variants:** white glyph for a dark taskbar, black glyph for a light one. Switch when the Windows theme changes.
- **Tray status dot** (bottom-right, outlined in the taskbar color): none = idle, green = new verification code, amber = timer running, red = alarm fired / alert. Highest severity wins.
- **Sources:** `design/mark.svg` (master) and `scripts/icons.mjs` (per-size pixel grids); `pnpm icons` regenerates the app icons, `src-tauri/icons/tray/*` and `design/contact-sheet.png`.
- **In-app glyphs: Lucide** (ISC licence) only, single color (`currentColor`). Color comes only from the state semantics (Look). No third-party brand logos.

## Requirements

### Core (M0)
- **C-1** Tray icon; single-click toggles flyout; double-click opens main window (and hides flyout).
- **C-2** Global hotkey opens flyout with search focused in <150 ms.
- **C-3** Start with Windows toggle; single instance (second launch shows flyout).
- **C-4** Settings view; each module can be enabled/disabled in config. (v0.7) The page is split into sub-sections picked from a
  wrapping tab row at its top (no horizontal scroll at the 640×400 minimum): General (start with Windows),
  Appearance, Flyout, Clipboard (v0.8: history limit, "Find text in copied images"), Modules, Shortcuts (the hotkeys), Gmail, Updates (the daily check and install), Data. A tab whose field
  has an error reads red; ←/→ move between tabs. The last one is remembered (localStorage); other pages and windows can open
  one: `open_main` with view `settings:<tab>` (the Codes card / page open Gmail, About opens Updates; v0.8: `scratch:<id>` opens a note, FL-3, and Rust refuses any view or tab it doesn't know). (v0.6) No Save button: every setting applies and saves on change (text fields 500 ms after the last keystroke, or on Enter / leaving the field). A value is checked first (history limit 1-100000 in the page; hotkeys by Rust, which registers them); a refused value stays on screen with its error next to the field and isn't saved, and the last good value stays active. Only the Gmail login keeps "Test & Save". `save_settings` takes a patch (only the changed fields), applied to the current config under its lock, and the page sends saves one at a time in order (`lib/settings.ts`), so saves from Settings, the Overview layout and `mail_save` never undo each other; every window follows `settings-changed`.
- **C-5** (v0.6) config.toml is written to a synced temp file renamed over it, so a failed write never truncates it. Only a missing file gets defaults written; one that can't be read, isn't UTF-8 or isn't valid TOML is kept, copied to `config.toml.bad-<unix time>`, and the app runs on defaults in memory and says so at the top of Settings until a save writes a good file.
  (v0.8) Until then only a setting the user changes writes the file; what the app updates on its own (the Gmail address at
  startup) stays in memory. That save first makes sure a copy of the file as it is now exists (a new `config.toml.bad-<unix
  time>` if it couldn't be read at startup or was edited since) and is refused, the file left alone, when it can't be copied.

### Clipboard (M1) — replaces ClipClip
- **CB-1** Event-driven capture (`WM_CLIPBOARDUPDATE`, no polling) of text, HTML (stored as text + html), file lists, images. Last N items (default 500) in SQLite; survives restart. Consecutive duplicates collapsed (bump timestamp).
- **CB-2** Search (substring, case-insensitive), pin/unpin, delete, collections (user-named folders). `Enter`/double-click on an item: put it on the clipboard and paste into the previously focused window (flyout) or just copy (main window).
- **CB-3** Never store entries carrying `ExcludeClipboardContentFromMonitorProcessing`, or `CanIncludeInClipboardHistory` = 0 (password managers set these).
- **CB-4** Keyboard: type to search, ↑↓, `Enter`, `Delete`, `Ctrl+P` pin, `Esc`. (v0.8) The same box also starts timers and tools and finds snippets and notes: FL-3.
  In the flyout and on the Clipboard page, text fields, selects and the edit sheet keep all their keys; a focused button or link keeps
  only `Enter` and `Space`, and an arrow gives the keys back to the list (`ownKey`, `lib/commandbar.ts`).
- **CB-5** (v0.6) Clipboard history is encrypted at rest. A random 256-bit key per database, wrapped with DPAPI
  (`CryptProtectData`, current user, fixed entropy) in `clip_keys`; `text`, `html` and `data` are AES-256-GCM (ring, already in
  the tree via rustls) under a key derived from it, the column name bound as associated data; `kind`, `pinned`, `created_at` and
  collections stay plain. `clips.v` is the row format: 0 = plaintext (before 0.6), 1 = sealed; any other value, a key this
  Windows account can't unwrap, or a failed GCM check reads as "Unreadable item" (never misread, never deleted for it; it can be
  deleted or pruned like any item). A key that doesn't unwrap is kept (moving the database back makes its rows readable) and a new
  one is added. Duplicates are found by a keyed hash (`mac`, HMAC-SHA256 under a key derived from the same secret), never a plain
  hash. Migration: after this start's backup succeeded (BK-1), every `v = 0` row is sealed in place in one transaction (an
  interruption leaves them all plaintext and readable; retried at the next start); `secure_delete` is on for the live connection
  from before the table rebuild, and once rows were sealed the database is vacuumed (and a WAL truncated), so no plaintext copy
  stays in the live file. The seal's transaction also records `meta.clip_compact_pending`; every start that finds it runs VACUUM
  and `wal_checkpoint(TRUNCATE)` and clears it only when both succeeded (a busy checkpoint counts as a failure), so a failed or
  interrupted compaction is retried; new items are always sealed; without a usable
  key nothing new is stored (logged). Search runs in memory over the decrypted text (Unicode lowercase on both sides, so `café`
  matches `CAFÉ`); 5,000 items: ~6 ms per search (release build). This protects the database file copied off the machine or read by
  another Windows user; it does **not** protect against malware running as the user, which can call DPAPI too.
- **CB-6** (v0.6) Paste guard: each flyout opening is a session that records the foreground window, or none when Toolbelt itself
  had focus (never a stale one); its number reaches the page with `flyout-shown` (a page whose listener registered after that
  event reads it with `paste_session`, then keeps the larger number). Dismissing the flyout (or opening it again) ends
  the session. `clip_paste` claims the target at entry, once, and only for the session the click came from, so a delayed call
  can't reuse an older target or take a newer one; a call for a session that is over touches no window. Paste then writes the item
  and takes the clipboard sequence number of that write (CloseClipboard bumps it, so it's read right after close in a read-only
  reopen that checks the write's own tag is still there: no other write, a Toolbelt mail code included, can supply it), hides the flyout only if the click's session is still open (ending it) and refocuses the target only while no newer
  flyout has opened, both on the UI thread where the flyout is shown, so a reopen can't fall between the check and the act;
  it waits up to 300 ms for the target to come to the front, and sends Ctrl+V only if no newer flyout has opened, the target is the foreground
  window and the sequence number is unchanged, checked immediately before sending. Otherwise nothing is sent and a toast says why ("Not pasted… the item is on the
  clipboard: press Ctrl+V"). Accepted limit: `SendInput` goes to the global input queue, so a window that takes the foreground
  between that last check and the keystrokes (a few ms) receives the Ctrl+V. Clip ids use `AUTOINCREMENT` (older tables are rebuilt once, ids and collections kept), so a
  stale selection can never act on a newer clip.
- **CB-7** (v0.6) Capture limits and formats: text and HTML allocations ≤ 16 MB, images ≤ 192 MB and ≤ 40 Mpx, checked on the
  allocation size and the image header before anything is copied. Our own writes are recognized by the clipboard owner, checked
  while the clipboard is open. Order: files, text (whitespace-only text counts, empty doesn't) + HTML, HTML alone (text taken
  from the fragment), the `PNG` format (stored as is), `CF_DIB` (converted after closing the clipboard). Restoring an image
  decodes and re-encodes it before the clipboard is opened. (v0.8) The clipboard is only ever opened with our window, one of
  our threads at a time: Windows lets two programs that open it without a window in together, and one then loses the copy. A
  copy that another app keeps us from reading is tried again for about a second.
- **CB-8** (v0.8) Recent copies at the mouse: `quick_hotkey` (default `Ctrl+Alt+V`, only while the clipboard module is on) opens
  a small menu with the 10 newest clips, one line each (files by name, images with their time), no header, search or
  scrollbar. A row is copied once the pointer has rested on it for 120 ms (`clip_copy`'s effect: the history order doesn't
  change); a click copies at once, then closes. The user presses Ctrl+V: nothing is ever pasted or typed for them. A check
  marks the row Rust confirmed; a failure shows on its row in red. Nothing is copied under a pointer that hasn't moved: it
  starts over no row (Placement), and on a screen so small that a row opens under it, that row waits for the first real movement. Copies run one at a time and the last row wins (`hoverCopy.ts`); in Rust the copy commands of every window (clips, snippets, this menu) take turns in the order asked for, so a slow image never lands after a newer copy. The page is emptied when the menu closes.
  **Focus:** the window is never activated (`focusable: false` = `WS_EX_NOACTIVATE`; shown, placed and hidden with
  `SetWindowPos`, never tao's `show`/`hide`), so the app being typed in keeps its caret; if a click makes it the foreground
  window anyway, closing gives the foreground back.
  **Placement:** its corner 4 px past the cursor, so the pointer starts in the padding, over no row; flipped to the cursor's
  other side at the right / bottom edge, then clamped to the work area of the monitor under the cursor, in its scale.
  **Closing:** the hotkey again; `Esc`; V pressed again (the user's Ctrl+V); a mouse button outside; the pointer more than
  32 px away (plus the starting distance when it opened farther off, e.g. over the taskbar); another window coming to the
  foreground. A watcher thread checks every 40 ms, only while the menu is open. It reads Esc, V and the mouse buttons alone:
  no keyboard hook, no scan of other keys.
- **CB-4 while searching** (v0.8) Results belong to the query and filter they were asked for (`generation.ts`): late replies are
  dropped, in the flyout and on the Clipboard page. `Enter` pressed before the results are there runs on the first one once they
  are, unless the query changed again; `Delete`, `Ctrl+P` and the arrows do nothing until then. A new search or filter selects
  its first row.
- **CB-9** (v0.8) Thumbnails: image clips show a small picture instead of the glyph in the flyout list (40×30), the Clipboard page,
  Overview's Recent clips and the `Ctrl+Alt+V` menu (28×20), `object-fit: cover` in a box all rows have, so nothing moves when it
  arrives; the glyph stays until then or if it fails. Made in Rust: fitted into 160×96 px, never enlarged, a strip longer than 2:1
  reduced to its middle, PNG. `clip_thumb` returns it, only for rows on screen, cached by id in the page (the last 200).
  One background thread (`clipboard/images.rs`) makes it and reads the text (CB-10), one image at a time, the newest first: a new copy at once, older images
  from 20 s after the start with 1 s between two. The bare event `clip-image` (the clip's id) says one was made. The database lock is
  never held while decoding, scaling, encoding or recognising. A failed image is tried again at the next start.
  **At rest:** thumbnail and text are sealed with the clip's keys (fields `thumb`, `ocr`) before they reach the database, no temp
  file, never logged; without a key none are made. They are in their own table, `clip_images` (a row goes with its clip): SQLite
  has to walk through a whole image to reach a column stored after it, which every search would do.
- **CB-10** (v0.8) Find text in copied images: the local Windows OCR (M5's) reads each stored image, transparent parts as white;
  at most 64 KB kept, an empty result kept too. What CB-3 excludes is never stored, so never read. Search matches this text as well, on one
  line; such a row says "Text in image: …excerpt…". The Clipboard page's preview shows the whole text under the image. Settings →
  Clipboard, on by default; turning it off stops the reading and wipes every stored text, then saves the setting. If the wipe fails
  nothing is saved: the switch stays on, with the error, and reading goes on. If only the save fails, the images are read again.
- **CB-11** (v0.8) Paste without formatting: `Shift+Enter` in the flyout (through CB-6, unchanged), "Copy as plain text" on the
  Clipboard page, Shift held while hovering or clicking in the `Ctrl+Alt+V` menu (it counts until the pointer leaves the row; the
  row says "plain text"). Rich text → its text only; files → their paths, one per line; an image → the text found in it, or an
  error on its row. The item is read before CB-6's target is claimed, so after such an error the same flyout can still paste.
  Before Ctrl+V a Shift still held is released (a key-up), or the window would get Ctrl+Shift+V.
- **CB-12** (v0.8) Snippets: ready-made texts, name 1–60 characters, text ≤ 100 KB, at most 200, in the table `snippets`; name and
  text sealed with the clipboard's keys (fields `snippet.name`, `snippet.text`); without a usable key saving is refused. The Clipboard
  page's "Snippets" lists, searches, adds, edits, deletes (click, or `Delete`, twice), reorders (drag the grip, or its arrow keys) and copies
  them. The two presses are distinct ones on the same, still selected snippet: a key held down neither arms nor confirms, and `Delete` does
  nothing while a snippet is being written. One save runs at a time, the form locked meanwhile; a failed one keeps the text; "Save as snippet" on a text clip starts one from it. The `Ctrl+Alt+V` menu shows the first 8 below the copies, under a thin
  line; on a screen too low for both, the longer list gives up rows first, so every row shown is whole. Copying a snippet
  (Windows line breaks) adds no history item; clearing or pruning the history never touches snippets. Both new tables are
  only added: an older Toolbelt opens the file and ignores them.

### Timers & alarms (M2)
- **AL-1** Quick-add: `25m`, `10m tea`, `1h30 laundry`, `14:30 meeting`. Windows toast + sound. Persist across restart.
  (v0.6) Scheduler database failures retry after 1, 2, 4, 8, 16, then at most 30 seconds; they never become an empty-queue wait.
  Firing and toast delivery are separate persisted states. A failed toast gets three retries (after 1, 2 and 4 seconds);
  the timer stays fired/red and visible until dismissed even if every attempt fails. Dismiss/Clear cancels retries.
  Errors go to the existing error output. Delivery is best effort: a crash or DB failure between Windows accepting a toast
  and recording success can repeat it, within the four-attempt limit. Upgrading does not replay already-fired history.
- **AL-2** (v0.3) Timers page creator: optional label, preset buttons (1, 5, 10, 15, 25, 45, 60 min) that start at once, an h/m/s duration (max 7 days) and an "alarm at" time (today, or tomorrow if passed). Pending timers and alarms get +1 min / +5 min; timers (not alarms) pause and resume: state `paused`, the time left in `left_ms` (column added by migration), never firing or counting as running while paused; on resume the toast's duration excludes the pause. The flyout tile's "add…" shows the presets above the quick-add field.
  (v0.6) An alarm resolves the target calendar date using Windows' local time-zone rules for that date. A nonexistent local
  time advances to the first valid minute after the gap; an ambiguous time uses its first occurrence (if it has passed,
  use tomorrow, never the second occurrence). The resolved instant is persisted; later time-zone changes do not reinterpret it.
  Running durations use Windows' monotonic interrupt clock, including sleep/hibernation. Clock changes shift their persisted
  wall-clock projections, not their remaining time; pause/extend/resume reconcile first. After resume the scheduler reconciles
  within one second while work is pending (or the DB retry backoff while storage is failing). Toolbelt does not wake the PC.
  On restart, remaining time is reconstructed from the persisted wall-clock deadline, counting time while closed; an overdue
  timer fires on startup. Wall-clock changes while Toolbelt is closed necessarily affect that reconstruction.
  Existing timer rows remain compatible; delivery fields are added by a guarded migration. Lists return all active, paused
  and fired rows, plus at most the latest 20 dismissed rows. Countdown displays use an elapsed-time snapshot for durations.
- **AL-3** (v0.8) Repeating alarms: an alarm can repeat on chosen weekdays. The Timers page's creator has a toggle per day (M T W
  T F S S) and "Every day" / "Weekdays" shortcuts; none selected = once. Quick-add, right after a clock time: `daily`,
  `weekdays`, `weekends`, two or more days (`mon,wed`), or in French `tous les jours`, `semaine`, `lun,mer`; anything else (a
  single `mon` too) is the label. Lists show the repeat ("Every day · 07:30").
  Stored on the row (guarded migration): `repeat_days` (bit 0 = Monday, 0 = once), `repeat_at` (local minutes), `series`.
  Firing is one transaction: the row becomes a plain fired one, the next occurrence is inserted as active (the next chosen
  local day at the stored time, AL-2's DST rules, strictly after now) and the series' older undismissed firing is dismissed, also
  when it is snoozed: the newest occurrence is the one that waits, with one toast. So
  an occurrence never fires twice, and a failure leaves the alarm as it was, to be retried. Missed while the PC was off or asleep:
  it fires once. Its next occurrence always waits, so it takes the island and the tray's amber dot in its last hour only (a one-shot
  alarm: as long as it runs). +1 / +5 min moves only this occurrence. Cancel on the waiting row ends the series; Dismiss is about the fired one.
  A clock set back doesn't ring an occurrence again, unless it goes back past a whole occurrence: then the alarm restarts from
  the new date instead of waiting for the old one. An older Toolbelt fires the row once; the next start of this one resumes the
  series (in the scheduler, retried like any database failure until it worked); until then Clear leaves that row alone.
- **AL-4** (v0.8) Snooze 5 min on a fired timer or alarm: Timers page, timer card, island bubble and the notification
  (`timer_snooze`). The fired row becomes active again, due in 5 min of elapsed time (a clock change doesn't move it), with a fresh
  toast delivery; a row that isn't fired is refused; a series goes on unaffected, and its next occurrence ends the snooze (AL-3). The notification's Snooze and Dismiss buttons are
  handled in-process (`Activated`): their arguments must be exactly the action, row id and due time that toast was made
  for, so an old toast does nothing. If Windows doesn't deliver the click (e.g. Toolbelt was restarted since), the row stays fired.
  Dismiss, snooze and Clear in the app also remove the toast, best effort.

### Gmail verification codes (M3)
- **MC-1** IMAP IDLE on Gmail (app password, needs Google 2FA). One account. New code visible within 5 s.
  (v0.8) A dead connection doesn't lose codes: a Windows network change (`NetworkStatusChanged`, acted on once it's been quiet for 2 s,
  10 s at most after the first one, also while mail keeps arriving without a pause) reconnects at once and cuts a running retry wait short, never less than 15 s after the previous connection started;
  IDLE is renewed every 5 min, so a silent loss is found well inside the 15 min in which mail is still read; reading resumes from
  the last page read. Failures still back off (5 s to 5 min) and a rejected login still stops for good.
- **MC-2** Extract code (4–8 chars, digits or uppercase alnum with a digit) close to an explicit code word: code, verification, vérification, OTP, passcode, PIN, one-time password (subject: within 40 chars). Generic words like "sign-in"/"login" don't count. Lowercase alnum only right after a code word. Auto-copy, toast, card with draining expiry bar; cleared from memory/UI after 10 min. Codes are never persisted.
  (v0.8) A number labelled as a device, appareil, session or version ("code for device 1234") isn't a code, unless the
  word only introduces the code ("code for your new device: 845921", or the code on its own line).
- **MC-3** App password in Credential Manager only: one fixed entry (`gmail.Toolbelt`) holds address + app password and is the source of truth; config keeps the address for display. Replace overwrites it, Forget deletes it. Forget/replace return only after the old session can no longer copy or toast.
- **MC-4** Mailbox access is read-only in practice: open INBOX with EXAMINE and fetch with BODY.PEEK, so mail is never changed or marked read. TLS with certificate checks always on. Logs never contain passwords, codes or mail content.
- **MC-5** Auto-copy marks the clipboard data as excluded from history (`ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory`=0), so codes never reach Toolbelt's own history or Windows Win+V. Toasts never contain the code (Windows stores toast content on disk): "Code from <sender> copied", expiring after 10 min. At expiry the clipboard is cleared if it still holds that code.
  (v0.8) If the clipboard is too busy right after the write to read its sequence number back (retried for about a second), the
  write counts as unverified: expiry and exit then recognize it by its random marker alone, never as already gone.
- **MC-6** (v0.6) Credential Manager is read only when the module is enabled: at startup (module on), or when Settings saves a login. A disabled module never reads it, at startup or for display: Settings shows the config address (display only) and treats a non-empty one as set up. Enabling the module takes effect at the next start (like every module change), which then reads it.
- Auth choice (2026-12-06): IMAP + app password for now. Later upgrade path: Gmail API `gmail.readonly` with OAuth (only the fetch layer changes).

### Media (M4)
- **MD-1** Now-playing strip via Windows SMTC (works for YTM in browser): title, artist, play/pause, next, previous.
- **MD-2** (v0.3) The Media page lists every SMTC session (`GetSessions`), the current one first, each with cover, title, artist, app, progress and its own play/pause/previous/next. Session id = source app id for the first session of that app in the run, then `#2`, `#3`… for later ones; a session keeps
its id while it lives and an id is never reused in the run (v0.6), so a control from the row of a closed session fails
("That player is gone") instead of reaching another player. A session's own event re-reads only that session, and an event
that changes nothing is not broadcast. Every session has its own event handlers; `SessionsChanged` drops them all and subscribes the new set (covers of gone sessions are forgotten). Events: `media-changed` (the current session changed: the flyout and Overview re-read `media_state`) and `media-sessions-changed` (main re-reads `media_sessions`), both without payload since every window can listen and a cached current session can be stale; only a window's latest answer is applied. `media_sessions` reads every session fresh (a cached list could be overwritten by an older, slower refresh). Commands `media_sessions`, `media_control(id, action)`; the current-session commands stay.
- **MD-3** (v0.4) Seek: the progress bar (Media page, Overview, flyout) is a slider when the session's `can_seek` is true: the
  player reports position control enabled (`IsPlaybackPositionEnabled`) and a non-zero duration, and it is **not a browser**.
  Click or drag; the hover/drag time shows above it; `media_seek(id, position_ms)` (`TryChangePlaybackPositionAsync`, re-checking
  both conditions) is sent on release only. Browsers keep a plain read-only bar (user requirement): a denylist on the source app
  id / exe name (Chrome, Edge, Firefox and its hashed 16-hex ids, Brave, Opera / GX, Vivaldi, Zen, Arc, Chromium, Thorium, Floorp,
  LibreWolf, Waterfox, Yandex, …). Electron players (YouTube Music, Spotify, Apple Music, Deezer, Tidal…) are not browsers.

### Utilities (M5)
- **AW-1** Keep-awake toggle: a power request (system + display required) held while on; off at every start, never persisted. Toggle in the flyout header (coffee, amber when on), the tray menu ("Keep awake" ✓) and the Overview; all stay in sync. Amber tray dot while on.
- **SP-1** Scratchpad: one plain-text note in SQLite, autosaved ~500 ms after typing stops, max 1 MB (larger input is rejected, previous text kept). Sidebar page (full height) and an Overview card; an edit on one surface never overwrites text being typed on the other.
  (v0.8) The text can only be edited once it was read (`scratch/draft.ts`): until then, or after a failed read (error and Retry), the
  editor is read-only and nothing is saved, so stored text is never replaced by what was typed before it showed.
  Typed text whose save fails is kept in the window's memory for its note when the editor goes away (another page or note): the
  next editor on that note, page or card, shows it with the error, tries again on the next edit or save, and an update from
  elsewhere doesn't replace it. It is forgotten once saved, when the note is deleted, or when Toolbelt exits.
- **SP-2** (v0.3) Saved notes: "Save as note" snapshots the scratchpad into `notes` (SQLite: title, text, created/updated time); the live scratchpad stays as it is. Title = first non-blank line (80 chars), and follows the first line on edits until the note is renamed. The Scratchpad page shows the list (last edited first) left of the editor, with a splitter; a note opens in the editor area with the same autosave and 1 MB cap; rename (button or double-click), copy (a normal copy), delete (click twice).
- **SP-3** (v0.5) Live Markdown: the Scratchpad page edits with CodeMirror 6 (lazy-loaded chunk, so the flyout, Overview card
  and startup don't load it; those stay a plain textarea over the same text). v0.6: the main window loads that chunk when it
  is first shown and idle (`requestIdleCallback`; never the flyout). KaTeX and markdown-it (the `markdown` chunk) load only
  for a text with a `$` or a table delimiter row (`needsRenderer` in `syntax.ts`, also prefetched at idle when the
  scratchpad needs it), when one is typed (the widget shows its source until then), or for an export. The stored text is still plain Markdown in
  `scratch`/`notes`, byte for byte what was typed (the editor never re-serializes), so old notes load unchanged. Decorations
  render it in place and show the syntax where the caret is (Obsidian-like): headings, bold/italic/strike, inline code, links,
  bullet and task lists (click a checkbox to toggle), quotes, code fences, rules, GFM tables (rendered when the caret is
  outside), inline `$…$` and block `$$…$$` math (KaTeX, MathML output: no fonts ship; click a formula to edit its source;
  pandoc rules, so `$5 and $10` stays text). Ctrl+B / Ctrl+I wrap the selection; Enter continues lists.
  Images: paste, drop (an image saved meanwhile lands where it was pasted: the range is mapped through edits made while it
  is saved, and never replaces text typed into it; nothing is inserted if the editor closed or another note opened; the main window has `dragDropEnabled: false` so HTML5 drops reach the page; `main.ts` cancels drops
  elsewhere so a file never navigates the app) or the Image button. `scratch_image_save` takes the raw bytes, checks magic
  bytes (PNG, JPEG, GIF, WebP) and ≤ 20 MB, and stores `data_dir()/images/<sha256>.<ext>` (re-saving refreshes the file's
  age; the temp file is created exclusively under an unpredictable name). The note references it Obsidian-style by bare
  name, `![alt|300](<sha256>.png)`, `|300` = width in px, never base64.
  The `tbimg` URI scheme (WebView2: `http://tbimg.localhost/<name>`, the only addition to CSP `img-src`) serves only names
  matching `^[0-9a-f]{64}\.(png|jpe?g|gif|webp)$` from that folder, with their content type and `nosniff`; anything else is
  404. Every read (serving and exports) re-checks the file: its real path (links/junctions resolved) is in the real image
  folder, it is read with a 20 MB cap, and its magic bytes match its extension; else 404 / an export error. Images display
  only for such names written literally in the text (no network or `data:` images, no entity- or escape-encoded names).
  Drag an image to move its Markdown; drag its corner to set `|width`. At startup an image is deleted only if no
  scratchpad/note text mentions its hash (loose match: those 64 hex chars anywhere, any case, so everything that can
  display is kept) and it is older than 24 h (protects unsaved edits); the database stays locked from reading the texts
  to the last delete, so a save can't slip in between. Known limits: no budget on decoded pixels (a small file can still
  be a huge image); someone who can already write to `%APPDATA%\Toolbelt\images` can defeat the checks with hard links
  or by swapping a file between check and read (out of scope: that is the user's own profile).
  Security: nothing typed or pasted is parsed as HTML. Raw HTML in the Markdown shows as source. Widgets build their DOM
  directly or from `markdown.ts` (markdown-it, `html: false`, links only http(s)/mailto, KaTeX `trust: false`) through
  DOMPurify. Rendered links never navigate the webview; Ctrl+click calls `open_url` (shared with About), which accepts only http(s) URLs
  with a host and no credentials (parsed in Rust) and hands them to the default browser (`ShellExecuteW`). Pasted HTML with formatting becomes
  Markdown (turndown on an inert `DOMParser` document; only web links/images survive, images as links); other HTML pastes
  as plain text.
- **SP-4** (v0.5) Export (Export menu, for the scratchpad or the open note, from what is on screen): **Copy as rich text**
  (CF_HTML + the Markdown as plain text through the clipboard module's write path, recorded in the history like other
  Toolbelt copies; images as `file:///` URLs into the image folder, formulas as `$TeX$` code since Word/Docs don't read
  MathML), **Markdown file** (images copied to `<name>_files/` beside it, links rewritten to `<name>_files/<sha>.png`
  with the `|300` width kept: Obsidian honours it, GitHub/VS Code show the image at natural size; a file already there is
  reused only if identical, otherwise the copy goes to `<sha>-1.png`, `-2`… and the link follows), **HTML file** (one file:
  images inlined as data URIs, at most 50 MB of them in total, formulas as MathML, its own CSP `default-src 'none';
  img-src data:`), **PDF** (the same document printed from a hidden frame sandboxed without scripts, CSP images only from
  `tbimg`: the Windows print dialog, "Microsoft Print to PDF"). Only `<img src>` values naming a stored image are
  rewritten (tags and attributes parsed, never a text replace); a missing or damaged image fails the export or copy with
  its name. Markdown and HTML files are written to a temp file beside the target and renamed over it only once everything
  is written. The save dialog runs in Rust (tauri-plugin-dialog, no JS permission), so the webview never chooses a path
  to write. Known limit: an https link may open in an app registered for that site (Windows "apps for websites").
- **OC-1** Screenshot OCR: hotkey (default `Ctrl+Alt+Shift+T`, configurable) or button opens a frozen, dimmed overlay of the monitor under the cursor; drag a rectangle; Windows.Media.Ocr (user-profile languages, else English) reads it locally; the text is copied as a normal copy and a toast says "Text copied (N chars)" (never the text) or that none was found. `Esc`, right-click or switching away cancels. The capture stays in memory only and is dropped when the overlay closes.
- **CP-1** Color picker: hotkey (default `Ctrl+Alt+Shift+C`) or button opens the same overlay with a magnifier loupe (zoomed pixels + hex). Click copies `#RRGGBB` and adds it to a history (SQLite, last 24, a re-pick moves to the top). "Colors" page: history swatches, "hex" copies `#RRGGBB`, "rgb" copies `rgb(r, g, b)`, Clear empties the history.
- **CP-2** (v0.3) Color editor and saved palette: clicking a swatch (history or saved) or "New color" opens an editor: preview, hex input, R/G/B and H/S/L sliders with number fields, all kept in sync (HSL kept as floats, so rgb→hsl→rgb is exact), optional name (≤100 chars). Save adds it to the **Saved** palette (`saved_colors` table: hex, name, created_at), separate from the history and untouched by Clear; editing a saved color offers "Save changes" (edit / rename in place) and "Save as new". Saved colors copy as hex or rgb and can be deleted.

### Non-functional
- **NF-1** Idle CPU ≈ 0%; target RAM < 120 MB total (WebView2 included). Animations (beam) never run in a hidden or minimized window.
  (v0.8) Progress and expiry bars step once per tick (1 s) without a transition: one re-armed every second repaints at the monitor's
  refresh rate for as long as the bar shows.
  UI timers (relative times, clocks) use `ticker` (timers/types.ts): they stop while the window is hidden and refresh on show.
  (v0.7) Each window loads only its own UI: `main.ts` imports `Flyout.svelte`, `Main.svelte` or `Quick.svelte` dynamically, so the flyout
  parses 166 KB of JS and 37 KB of CSS instead of the whole app's 368 / 66 KB (the main window 345 / 39 KB); heavy editors
  stay in their own lazy chunks.
  (v0.7) The windows are created (`create: false`) after every module's setup: creating a WebView2 window runs the message
  loop, so a page already loading could otherwise call a module whose state isn't there yet. The tray, the theme watcher and
  the hotkeys start after the windows they act on.
- **NF-2** No telemetry. Network only to the configured mail server (M3), to the allowed HTTPS GitHub release hosts for update checks/downloads (UP-1, can be turned off) and to api.github.com for the About page's changelog (AB-1). OCR and the converter run locally.
- **NF-3** (v0.6, test-only) Isolated test instance: with `TOOLBELT_DATA_DIR` set (non-empty), that folder replaces `%APPDATA%\Toolbelt` (config, database, scratchpad images) and holds the WebView2 profile (`webview2\`). The instance leaves the real install alone: no single-instance hand-off (it runs beside a running Toolbelt), no global hotkeys (registration reports success), autostart neither read nor written, no update checks and no changelog fetch (no network), no clipboard capture, Windows media sessions never read, and the mail module forced off with Credential Manager never opened (account save/forget refused). Media shows the sessions listed in `<TOOLBELT_DATA_DIR>\fake-media.json` (a JSON array of now-playing objects, current first), only in this mode; the volume (MD-5) is an in-memory fake for a fake YTM Revamped session, no control pipe is ever opened. `pnpm e2e` builds with `TOOLBELT_REQUIRE_ISOLATION=1`, which makes that exe refuse to start without `TOOLBELT_DATA_DIR`, or when it resolves (canonicalized, junctions and links followed, case-insensitive) to or inside the real `%APPDATA%\Toolbelt` or `%LOCALAPPDATA%\dev.toolbelt.app` (taken from the environment and from the profile folder), or when anything inside it (a reused
folder's `logs`, `webview2`, `toolbelt.db`…, at any depth) is a junction, symbolic link or other reparse point. (ISO-01) Only such a build honours `TOOLBELT_DATA_DIR`; a normal (release) build ignores it completely. Not a user feature.

### Updates & utilities (v0.2, 2026-12-06)
- **UP-1** Auto-update via tauri-plugin-updater from the GitHub release's `latest.json` (installer minisign-signed, manifest unsigned; public key in `tauri.conf.json`, private key never in the repo). `check_updates` (default on): check 15 s after start, then every 24 h; a newer version gives one toast per version per run ("Toolbelt <v> is available"). Settings → Updates: current version, Check now, "Install <v> and restart" (download progress, passive NSIS install, relaunch), readable errors (offline, no release manifest yet, bad signature). Never installs without a Settings click and native confirmation of the displayed version.
- **CV-2** (v0.3; on the About page since v0.5, the Convert page links to it) The converter Reference: the syntax forms, every unit category with its units and aliases and a clickable example, and the time-zone forms with the alias list, all generated from `convert.ts`'s own tables (a test checks each listed spelling parses). Units containing a keyword parse (`2 sq in to cm2`).
- **CV-1** Converter (`convert`, frontend-only, no network): `<number> <unit> to|in <unit>` for length, mass, temperature, volume, speed, area, data (KB = 1000 B, KiB = 1024 B; case-insensitive, so `mb` is a megabyte, bits are `mbit`) and duration; time zones `14:30 paris to tokyo`, `9am new york in london`, `now in tokyo` (IANA names and their cities, UTC±N, common abbreviations mapped to DST-aware zones). No currency. "Convert" page; in the flyout, a search that parses shows one green "= result" row on top (Enter/click copies it as a normal copy, and records it in the history like a copy on the page, CV-4). (v0.6) When the search starts like a conversion (a number, a time or `now`), up to four of the page's suggestions (CV-3, same ranking) show as a compact row under the box: Tab inserts the first (or jumps to the next `<placeholder>`), a click any; ↑/↓/Enter stay with the clip list, and other text searches clips as before. A wall time the source zone skips (spring forward, e.g. `02:30 paris` on 29 March 2026) has no result and the page says so; one it repeats (fall back) shows both (`00:30 or 01:30 UTC (happens twice in Paris today)`); the day mark is the real delta (`next day`, `previous day`, `+2 days`); zone names are matched on own keys only.
- **CV-3** (v0.5) Convert autocomplete: as you type, a list under the input (ARIA combobox + listbox) suggests units and their
  aliases (`k` -> km, kg, km/h, KB, K…) and time-zone / city names, ranked by a built-in "commonly used" weight plus how often the
  unit or zone appears in the history (CV-4). Context-aware: after a number any unit; after `to`/`in` only units of the source's
  dimension (or cities after a time); after a complete source `to <unit>` / `to <city>` (`in <city>` after `now`). An empty input
  offers templates (`<n> <unit> to <unit>`, `<time> <city> to <city>`, `now in <city>`); inserting one, or accepting a suggestion,
  selects the next `<placeholder>`, and Tab also jumps to it. The top suggestion shows as ghost text. No list once the input
  converts. Keys: ↑/↓ select (↓ reopens), Enter or Tab insert while the list is open, Enter copies when it's closed, Shift+Enter
  always copies, Esc closes the list; a click inserts. Logic: `suggest`, `applySuggestion`, `usage` in `convert.ts` (tested).
  The example buttons are gone.
- **CV-4** (v0.5) Convert history: `convert_history` table (expression, result as shown, copied text, time, uses). Recorded when a
  result is copied (Enter, Shift+Enter, Copy) and when a valid result stays unchanged for 2 s; a later record of the same draft
  (one expression is a prefix of the other, e.g. `10 km to m` -> `10 km to mi`) replaces the row the auto-record created, a copy (from the result or the history list) keeps it, with exactly the result shown and copied (v0.6: `now in tokyo` auto-recorded at 10:00 and copied at 10:01 keeps 10:01, still one use). The rules live in `convert/history.ts`, shared by the page and the flyout. Re-running an
  expression moves it to the top (uses + 1); last 200 kept. The page lists it: click loads, copy, delete, Clear all (click twice).
- **AB-1** (v0.5) About page (sidebar, above Settings): version and a link to Settings → Updates; the changelog: GitHub's releases
  API (`/repos/Alxtoo/toolbelt/releases?per_page=20`) fetched in Rust with reqwest (the updater's, no new crates), User-Agent
  `Toolbelt`, 10 s timeout, the answer streamed with a 2 MB cap, redirects followed only over https to api.github.com or
  github.com; cached in memory for the run, only when the page opens, and only on a "Load changelog" click when
  update checks are off. A rate limit (403/429) says when to retry if GitHub sends `retry-after` or `x-ratelimit-reset`.
  Release notes are untrusted Markdown: `marked` then DOMPurify with a tag allowlist, `href`/`title` only,
  https-only links, no images (alt text kept). "View on GitHub" shows only for an `https://github.com/` URL without
  credentials or port (checked in Rust). Links never navigate the WebView: `open_url` (Rust, `ShellExecuteW`) opens
  absolute https URLs without credentials in the default browser; no opener plugin or extra capability. Also the hotkeys (from
  the settings) and the converter Reference (CV-2). Loading shows `.shimmer` placeholders.
- **HK-1** Hotkey errors name the hotkey and its purpose and say why: not a valid hotkey, already used by another app, or the same as another Toolbelt hotkey. Saving re-registers only changed hotkeys (rollback on failure); startup failures show next to the field.
- **UI-1** (v0.3) The main window's sidebar collapses to an icon-only rail (tooltips and labels for screen readers) and expands back; the state survives restarts (localStorage).
- **UI-3** (v0.4) Settings → Appearance: Subtle | Bold, `theme` in config.toml (default `"subtle"`, unknown values read as it).
  (v0.6) Color mode System | Light | Dark, `mode` in config.toml (default `"system"`, unknown values read as it): System follows
  Windows' app mode (`AppsUseLightTheme`), live. Look × mode = four token sets; light keeps the same restraint, with state colors
  darkened for AA on white (green `#0f7542`, amber `#8a5006`, red `#b8292a`, muted `#4d5360`: ≥ 5.1:1 on the light glass page
  even over a black desktop, ≥ 5.2:1 on cards). Rust gives every window the mode in effect (`set_theme`: title-bar fallback and
  the Acrylic tint; Mica light/dark) at startup, after a save and on every Windows Personalize change. Every save and every
  Windows Personalize change (app mode, transparency) emits `settings-changed` (settings + `glass` + `light`), and all windows
  apply it live. Saved like any setting (C-4).
- **UI-4** (v0.5) The main window has no Windows frame (`decorations: false`, `shadow: true`, so it keeps DWM's shadow,
  rounded corners and edge resizing; Mica stays). `lib/TitleBar.svelte`: the app mark, "Toolbelt / <page>", a drag region
  (`data-tauri-drag-region="deep"`; double-click maximizes/restores; Win+arrows and drag-to-edge snapping keep working; the
  Windows 11 snap-layout hover menu is lost, accepted), and minimize / maximize-restore / close in Windows' own caption glyphs
  (Segoe Fluent Icons), the close button red on hover. The maximize glyph follows `onResized` → `isMaximized`. Close asks the
  window to close; Rust turns that into hide-to-tray as before. Capabilities add only start-dragging, minimize,
  toggle-maximize and close.
- **UI-5** (v0.5) Overview layout: `overview` in config.toml is an ordered list of `{ id, width: "full" | "half", shown }` for
  the pieces `tools` (Keep awake / OCR / Pick a color row), `media`, `mail`, `timers`, `scratch`, `clipboard`. Missing (older
  config): the 0.4 order with the scratchpad hidden. Read leniently: unknown or repeated ids dropped, a bad width reads as the
  piece's default, missing pieces appended with their defaults. A piece shows only if one of its modules is enabled.
  "Edit layout" on the Overview: drag a card (pointer events; the grip also takes arrow keys) to reorder among the visible cards,
  toggle full/half width, hide; hidden cards are listed as "+ name" chips to bring back; Cancel / Done (Done saves through
  `save_settings`, and every window follows `settings-changed`). Settings → Modules is a grid of module cards: icon, name, one-line
  description, an enable switch and "Show on Overview" (the three quick-action modules share the `tools` row's switch);
  saved with the form.
- **FL-1** (v0.5) Flyout island: a small dark pill in the flyout header shows one item, by priority: a fired timer/alarm (until
  dismissed) > a valid verification code > the next running timer (countdown) > the playing track. When the item changes (a new
  code, a newly fired timer, another next timer, another track) it springs open (CSS `linear()` spring on its width) to the long
  text for 4 s, then stays compact (at most 180 px) while the item is relevant; nothing relevant: no pill. Click on its text:
  that page in the main window. It ticks once a second only while a timer runs or a code is still valid, and only while shown.
  (v0.6) Fired alarms cannot be hidden by dismissed history; running durations use the elapsed-time countdown and ordering
  from AL-2 even when the wall clock changes.
  (v0.7) The flyout header has no title and no mark: the pill starts at the header's left padding and takes the room left
  of the buttons, which never shrink for it. The pill is as tall as the header buttons (icon size + 10 px, FL-2) with a glyph
  of the header size: alarm / key / clock icons, and for a track its cover as a small rounded thumbnail or, without one,
  four equalizer bars (CSS, `currentColor`) that move only while it plays (static when paused, under reduced motion and in a
  hidden window). `lib/Island.svelte` renders the header itself (the buttons are passed in) and the **expanded island**.
  **Expanded island (the bubble):** hovering the pill (or keyboard focus on it, `:focus-visible` only, so a mouse click on a
  control doesn't keep it open) swells the island itself into one big rounded bubble over the whole top of the flyout: the
  header row's full width inside the 8 px margins and down as tall as its content. One shape, no duplication: the pill's own
  content cross-fades out as the bubble's fades in. The header buttons fade and shrink a little behind it and are `inert`
  while it's open; a spacer in the layout flow grows with the same spring, so the edit sheet, tiles, search and list are
  pushed down, never overlapped. The island is positioned over the header row and comes first in the DOM, so Tab goes pill ->
  bubble -> header buttons; its content is `inert` while closed (keyboard focus on the pill rings the whole island).
  **Motion:** opening, damped springs as CSS `linear()` on the island's width (ζ 0.72, ~4 % overshoot, so it stays inside the
  margin), height and corner radius (ζ 0.6, ~9 %; pill radius -> 22 px), 500 ms; the inner parts stagger in from 50 ms,
  40 ms apart (cover / icon tile pops from 0.85 with a ζ 0.5 spring, title and artist rise 7 px and fade, progress, then the
  controls pop), all settled by ~450 ms; only `backwards` fill, so nothing stays transformed at rest. Closing: 280 ms
  `cubic-bezier(0.32, 0.72, 0, 1)`, no overshoot; the buttons come back with a short delay. Reduced motion: no spring, no
  stagger, no drift (a plain fade); a hidden window: no transition or animation at all, except the warm-up.
  **Warm-up (v0.7):** the first time the GPU draws the bubble, WebView2 (Skia Graphite on Dawn) compiles its render
  pipelines: measured ~1 s of shader work, the first open stalled (frames up to 63 ms, 6-8 frames over 20 ms), later
  opens never. So once the island has an item with a bubble, the window is hidden and the page is idle
  (`requestIdleCallback`), the bubble opens (600 ms) and closes (400 ms) once, unseen, with its real motion; again after
  a style change (a real open counts too); cancelled at once if the window is shown. Measured in the isolated build: the
  first open then compiles ~40 ms (3 small pipelines), worst frame 17 ms, none over 20 ms; nothing runs afterwards.
  **Night glass:** the island is dark in both colour modes (it carries its own light-on-dark tokens, so its state colours,
  progress bar and focus ring read on it): a deep indigo -> near-black gradient, slightly translucent with
  `backdrop-filter: blur(18px) saturate(1.5)` (the fading buttons blur behind it), a faint 1 px light edge (brighter on top), a
  soft top sheen, a soft shadow and a few faint star specks while open. Three soft glows (radial gradients, no filter) sit at
  its edges: a hint on the compact pill, full in the bubble, where they drift slowly (17 / 23 / 29 s, alternate) only while it
  is open, the window shown and motion allowed: closed, nothing animates. Glow colours: a track with a cover takes the
  cover's ambient light: sampled once per cover on a 24 px canvas, the three heaviest 3-bit colour buckets (weighted towards
  colourful pixels, near-black skipped, distinct by > 60 RGB units; `glows` in `lib/island.ts`, tested), topped up with the
  night palette; a timer, code or alarm puts its state colour (amber / green / red) first; otherwise the night palette
  (violet, blue, teal). Every glow is scaled down in linear light to a relative luminance ≤ 0.07, so white text and the
  bubble's muted text (#c3c7d1, ≥ 5:1) keep WCAG AA over it.
  **Backgrounds (v0.7, FL-2 `island_style`):** the night glass above is one of seven styles, each a dark base gradient and
  three glows (`ISLAND_STYLES`, `BASES`, `hues` in `lib/island.ts`), dark in both colour modes, with the same hint on the
  compact pill: **Cover glow** (`cover`, default: the glows sampled from the cover as above), **Blurred cover** (`blur`: the
  cover itself scaled up, `blur(26px) saturate(1.4)`, under a dark veil, like a lock screen; no glows), **Night** (`night`:
  violet / blue / teal), **Aurora** (`aurora`: green / teal / violet ribbons, long tilted ellipses), **Sunset** (`sunset`:
  orange low left, pink, purple overhead), **Ocean** (`ocean`: deep blue from above, cyan from below), **Mono glass**
  (`mono`: graphite, only a soft neutral sheen). Cover glow and Blurred cover are Night when the item has no cover (or isn't
  a track). Options: **Stars** (`island_stars`, default on: the specks while open), **Motion** (`island_motion`, default on:
  the glows' drift, and the blurred cover's slow pan, 31 s; the motion rules above still apply) and **Glow**
  (`island_glow`: Subtle / Normal / Vivid, default Normal) = the glows' luminance ceiling 0.032 / 0.06 / 0.066 (`GLOW_LEVELS`),
  or for Blurred cover the veil (rgb 8 9 20) at 0.84 / 0.79 / 0.77 alpha (`VEIL`, 0.1 deeper at the bottom); for Mono it
  only changes the sheen. Contrast (v0.7): the brightest spot is a glow's centre (or a white area of the cover under the
  veil) under the glass sheen, whose top alpha is 0.05 (`SHEEN`); `scripts/island.test.mjs` checks every style × intensity
  keeps white and muted text ≥ 4.5:1 there (the 0.6 ceiling 0.07 with a 0.07 sheen came to 4.2:1, so Normal is now 0.06).
  **Content:** a track: cover 56 px (or the bars), title (marquee while it overflows), artist · app, progress (MD-3/MD-4
  `Progress`), then previous / play-pause / next centred (the play-pause a white disc; the current-session commands
  `media_prev` / `media_play_pause` / `media_next`, disabled per `can_prev` / `can_play_pause` / `can_next`) with a speaker
  button at the row's right (MD-5: YTM Revamped only, when it answers); a timer: its
  icon in a glass tile, name, split-flap countdown, cancel; a fired alarm: name, Done, Snooze 5 min (AL-4), Dismiss; a code: sender, the code (not
  selectable: copy through the button keeps it out of Win+V), copy, the expiry bar. When something plays and the island holds
  something else, a compact media row (glyph, title, previous / play-pause / next) sits under it. A click on the pill or the
  bubble's title area opens that page in the main window; a control never does. It stays open while the pointer is on it,
  with a 200 ms grace when it leaves, or while keyboard focus is in it; reset on `flyout-shown`. While expanded, an item that
  goes away (the track paused, the timer cancelled: "Done") stays until it closes. With the "Now playing" card on (FL-2) a
  track has nothing to add, so it doesn't expand (the compact media row isn't shown either).
  **Marquee** (`lib/Marquee.svelte`, the pill while open on news and the bubble's track title): text wider than its box scrolls
  without resizing it: 1 s pause, left at 30 px/s to show the end, 1 s pause, back three times as fast, looping; a CSS
  `transform` animation whose distance (`--shift`) is measured and whose pauses are stops of a computed `linear()` easing.
  None under `prefers-reduced-motion` (ellipsis instead) or in a hidden window. Hovered, the pill keeps its compact text.
- **FL-2** (v0.7) Settings → Flyout and the flyout's own **Edit** sheet: which header buttons show (`flyout_buttons`: `ocr`,
  `colors`, `awake`, `settings`, `edit`, `open` -> shown; a missing entry is shown except `open`, Open Toolbelt, which is off
  by default; a disabled module's button stays hidden whatever it says), the header icon size (`flyout_icon_size`: Small 16 /
  Medium 20 / Large 24 px, buttons 26 / 30 / 34 px; default 20, other values read as 20) and the "Now playing" card in the
  flyout (`flyout_media`, default off since the expanded island shows the track; the media module must be on too). The options
  are one component (`lib/FlyoutLayout.svelte`) in both places. Settings saves them like any setting (C-4). The header's
  Edit button (`customize` icon, "Edit flyout") opens a sheet under the header with the same options and Done (Esc closes it
  too; keys inside it never reach the clip list); a change applies at once and is saved through `flyout_layout_save` (the
  flyout can't call `save_settings`, which can rewrite every field): it takes only `buttons` (the whole map), `iconSize` and
  `media`, and (v0.7) the island's `style`, `stars`, `motion` and `glow`, each optional, refuses any button id outside that
  list, a size other than 16/20/24, a style outside `ISLAND_STYLES` or a glow other than subtle/normal/vivid (nothing saved), applies them
  to the current config under its lock, writes config.toml like every save (C-5) and emits `settings-changed`, so Settings
  follows; a refused change is put back in the sheet with the error. The sheet doesn't offer the Edit button itself (it can't
  lock itself away); Settings can turn it off, and the gear button (Settings) or Open Toolbelt, if turned on, still reach the
  main window. The flyout follows `settings-changed` (the same data `get_settings` gives it) and reloads on `flyout-shown`
  (which also closes the sheet). (v0.7) Both places also show the island's background (FL-1): a row of small round swatches,
  one per style, drawn with the style's real base and glows at the chosen intensity (the cover styles with sample cover
  colours), the selected one ringed, its name in the hint; then Stars and Motion switches and the Glow segmented control.
  Config: `island_style` (default `cover`; an unknown value reads as `cover`), `island_stars` / `island_motion` (default
  true), `island_glow` (default `normal`; an unknown value reads as `normal`); an older config.toml loads unchanged.
  The flyout's search box, focused at every open, shows a faint inner edge instead of
  the focus ring; other inputs and buttons keep theirs.
- **FL-3** (v0.8) Search bar: the flyout's search box (with the clipboard module, as before) also starts and finds things. One
  list, one selection; rules in `lib/commandbar.ts`, drawn by `clipboard/Card.svelte`. Top to bottom, each only when it matches:
  - **Conversion** (CV-1), unchanged.
  - **Timer / alarm**: a text the quick-add reads (`timers::parse`, through the read-only `timer_preview`): "Start timer · 25 min ·
    thé", "Set alarm · 07:30 · Weekdays · réveil". Typing never creates anything.
  - **Tools** (at most 3, from 2 characters, enabled modules only): Keep awake on/off, Copy text from screen, Pick a color, and the
    pages; matched at the start of a word of the name or of a short English/French alias list, accents and case ignored.
  - **Snippets** (at most 3, from 2 characters, name or text): Enter and `Shift+Enter` paste through CB-6 (`snippet_paste`).
  - **Notes** (at most 3, from 2 characters): the scratchpad by its text, notes by title or text. The flyout gets id, title and an
    excerpt of at most 80 characters, never the text (`flyout_search`). Enter opens the main window there: `open_main` with
    `scratch:<id>`, or `scratch` for the scratchpad. A note with unsaved typing there is saved first, up to the last
    character, as whenever notes are switched; if that fails it stays open with its text and the error.
  - **Clips** (CB-4).

  **Selection:** the first clip is preselected, so type + Enter pastes what it always did, except that a conversion, else a timer, else
  a tool whose name or alias is exactly the text is preselected instead; without any clip, the first row is. A row the user moved to is
  followed by identity across reloads: a picked clip stays in the list (100 clips at most, plus that one) however many copies push it
  down, and only when it is gone does the row in its place take over. Delete and `Ctrl+P` act on clips only. An empty box shows the clips alone. Click
  selects, double click = Enter (the conversion row copies on a click, as before).
  Until the current text's answer is there, the rows of the previous one can't be clicked, deleted or pinned, and a waiting Enter
  runs the new preselected row. Enter and Space on a focused button (Snooze, the header…) press it; its other keys stay
  the list's, and an arrow takes the focus off it. A text field or the edit sheet keeps every key (`ownKey`).
  **Running:** all groups of a search arrive in one answer (`generation.ts`), so none lands late; one search runs at a time and only the
  newest text waits. A timer, tool or page empties the box (a timer and Keep awake say what they did for 2.5 s, the flyout stays
  open); what is found (clip, snippet, note) leaves the text. A held Enter counts once, a row never runs twice at a time, and an
  Enter pressed within 0.5 s after a command emptied the box is dropped there and then, never kept for the first clip.
- **MD-5** (v0.7) Volume, in the island's track bubble (FL-1): a speaker button (Lucide `volume-2` ≥ 50 %, `volume-1`
  below, `volume-x` muted or 0) at the right of previous / play-pause / next. Clicking it pops a slider pill over that row
  (the controls fade under it; it pops out of the speaker with the island's ζ 0.5 spring, a plain appearance under reduced
  motion, nothing in a hidden window): its own speaker icon toggles mute, an `<input type=range>` 0–100 (keyboard focus
  goes to it; arrows ±5, Home / End) sets the level live while dragging, and the player name and percentage show subtly at
  its right. The wheel over the speaker (which also opens the pop-up) or the pop-up: ±5. Moving the level above 0
  unmutes (as Windows' own slider does). Calls go through `lib/latest.ts`: at most one every 50 ms (≤ 20/s), one at a
  time, the last value always sent (tested). It closes 3 s after the last interaction (not while the pointer is held),
  on Esc (focus back on the speaker; the key doesn't reach the flyout), or when the bubble closes. Which volume: **only YTM Revamped's**
  (the user's own music client, `ytm-revamped-gpui.exe`), through its control pipe (see "YTM Revamped control pipe"
  below); Windows' mixer and the system volume are never read or set. The speaker shows only when the **current** SMTC
  session is YTM Revamped (`SourceAppUserModelId` `YtmRevamped.Gpui.<pid>`) **and** the client answered: any other player,
  an older client without the pipe, or any failure means no speaker. It is re-read when the bubble opens (and in the
  warm-up's unseen open, a read only) and when the session or track changes, so a client update lights it up with no
  Toolbelt release. The pop-up names "YTM Revamped". Commands `media_volume_get` -> `{ level: 0..=100, muted }` or
  `null` (unavailable) and `media_volume_set { level?: 0..=100 (above refused), muted? }` -> the new state, an error when
  unavailable or when the client replies with an error; always the current session's player: the webview never names a
  process or a pipe. Failures are errors or `null`, not panics. In the isolated test instance (NF-3) no pipe is opened:
  an in-memory volume (60 %) when the fake current session's id is a YTM Revamped one, else `null`.
- **MD-4** (v0.5) The media progress bar is calm: neutral white (45 % alpha) on a faint track, 2 px, no glow; on hover it grows to
  4 px, brightens and shows the handle, so seeking stays discoverable. Seeking itself is unchanged (MD-3). (v0.8) Its width moves once per second, not animated (NF-1).
- **UI-2** (v0.3) `src/lib/Splitter.svelte`: a draggable column divider (pointer drag, ←/→ keys, double-click resets), width clamped to the page's min/max and persisted per splitter (localStorage). Used by the Clipboard page (collections | list | preview) and the Scratchpad page (notes | editor).
- Flyout placement (2026-12-06): sized in logical px (380×560) for the monitor it opens on, bottom-right of that monitor's work area (12 px margin, clamped). It opens on the monitor under the cursor: the tray's for a tray click, where you work for the hotkey. Re-applied on DPI changes.

### YTM Revamped control pipe (v0.7)

A small local channel from Toolbelt (client) to the user's music client YTM Revamped (server), written so the client's
author can implement the server from this section alone. Toolbelt implements the client side now; until the server
exists, Toolbelt simply shows no volume control (MD-5).

- **Who:** only the process named by the current SMTC session. YTM Revamped's `SourceAppUserModelId` is
  `YtmRevamped.Gpui.<pid>` (prefix case-insensitive, `<pid>` decimal digits, its own process id). Toolbelt talks to no
  other player and opens no pipe for any other id.
- **Transport:** named pipe `\\.\pipe\ytm-revamped-control-<pid>`, byte mode, UTF-8 JSON. One request line -> one reply
  line, each a single JSON object terminated by `\n` (no `\n` inside). Toolbelt opens a fresh connection per request and
  closes it after the reply; connect + request + reply must complete within **300 ms**, and a reply longer than **4 KB**
  is refused. Any failure (no pipe, busy past the deadline, timeout, closed early, bad JSON, unknown `v`, a field missing
  or out of range) means "not available": no control is shown, nothing is retried in a loop.
- **Version:** every message carries `"v": 1`. A reply with another `v` is not available; a server receiving an unknown
  `v` or `op` replies with an error. New fields may be added to replies and must be ignored by Toolbelt; new operations
  get new `op` names.
- **Operations (v1):**
  - `{"v":1,"op":"get"}` -> `{"v":1,"volume":<integer 0..100>,"muted":<bool>}`.
  - `{"v":1,"op":"set","volume":<integer 0..100>,"muted":<bool>}`, either field optional (at least one sent) ->
    the same shape as `get`, reflecting the state after the change. Setting a level above 0 doesn't unmute by itself
    (Toolbelt sends `"muted":false` with it when it wants that).
  - Errors: `{"v":1,"error":"<short text>"}` (Toolbelt shows the text, at most 200 characters).
  - Later operations (e.g. shuffle) may be added the same way. Shuffle and repeat should preferably be exposed through
    standard SMTC instead (`IsShuffleEnabled`, `AutoRepeatMode` and their change requests), which Toolbelt could read for
    any player; not implemented yet.
- **Toolbelt's side (security):** the pipe is opened with `SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION`, so the
  server can identify but never impersonate Toolbelt. Right after connecting, before sending anything,
  `GetNamedPipeServerProcessId` must equal `<pid>` and that process's image file name must be `ytm-revamped-gpui.exe`
  (case-insensitive); otherwise the connection is dropped (no pipe squatting by another process).
- **Server's side (expected of YTM Revamped):** create the pipe with a DACL granting access only to the current user
  (plus SYSTEM if wanted), with `PIPE_REJECT_REMOTE_CLIENTS`, and with `FILE_FLAG_FIRST_PIPE_INSTANCE` for the first
  instance; keep an instance listening (a new one before serving the current client, or quickly after). Treat every
  request as untrusted: cap the line length (e.g. 4 KB), parse strictly, refuse unknown `v`/`op` with an error reply,
  clamp `volume` to 0..100 (non-integers refused), never block the UI or audio thread on the pipe, and answer within
  ~100 ms. One reply per request; the client closes the connection.

### Native authority and lifecycle hardening (v0.6)

- **ACL-1** Every custom IPC command is listed in `src-tauri/build.rs`'s
  `AppManifest::commands`; separate local-only capabilities grant explicit commands to `flyout`,
  `main` and `quick` in development and release builds. No `core:default`, updater, dialog or autostart plugin
  authority is granted to JavaScript. Every window can listen/unlisten to events and read their
  visible/minimized state. Since any window can listen to any event (`emit_to` is no boundary), event payloads carry
  nothing the flyout's own commands couldn't read: `scratch-changed` and `update-status` are bare notifications that main
  answers by re-reading (`scratch_get`, `update_status`); `update-progress` carries only byte counts of the public release
  asset. Only main gets is-maximized, start-dragging, minimize, toggle-maximize,
  internal-toggle-maximize (the Tauri drag region's double-click handler), and
  close for its custom title bar, plus app version (About) and emit-to (Convert's About navigation).
  Native Rust plugin calls continue to work.
- Adding a command requires **all three**: register it in `generate_handler!` in `lib.rs`, add its
  snake_case name to `COMMANDS` in `build.rs`, and grant `allow-<kebab-case-name>` only in the capability
  of a window whose UI calls it. Generated files under `permissions/autogenerated` and `gen/schemas`
  are build output. Update `scripts/acl.test.mjs` when intentionally changing the flyout surface; run
  a Rust build before that test to inspect generated ACLs as well as source capabilities. Merely
  registering a handler is insufficient. New main-only data export/log commands and the other convert commands must not
  gain flyout access; test-only helpers must not enter production capabilities.
- Flyout commands: `get_settings`, `flyout_layout_save` (FL-2: the flyout's own fields only, validated in Rust),
  `open_main`, `hide_flyout`; `clip_list`, `clip_thumb`, `clip_delete`, `clip_pin`,
  `clip_paste`, `snippet_paste`, `flyout_search` (FL-3), `paste_session` (the open flyout session, for a page that missed `flyout-shown`); `timer_list`, `timer_add`, `timer_preview`, `timer_create`, `timer_cancel`, `timer_dismiss`, `timer_snooze`; `mail_status`,
  `mail_copy`; `media_state`, `media_play_pause`, `media_next`, `media_prev`, `media_seek`, `media_volume_get`,
  `media_volume_set` (MD-5: flyout only, the main window has no volume control); `awake_get`,
  `awake_set`, `ocr_start`, `color_start`, `convert_history`, `convert_record`, `log_frontend_error`. Clipboard delete/pin,
  live code read/copy and converter history (not sensitive: the search box's conversions) remain because they are existing flyout actions; notes and snippets beyond FL-3's matches (title or name and a short excerpt), credentials, settings writes (other than `flyout_layout_save`) and updates are denied.
- Recent copies menu (`quick`) commands: `get_settings`, `quick_list` (the 10 newest clips, the first 8 snippets' names), `quick_copy`, `quick_close`,
  `clip_thumb`, `snippet_copy`, `log_frontend_error`; nothing else, and no other window gets the `quick_*` ones.
- Main commands: `get_settings`, `save_settings`, `open_main`; `clip_list`, `clip_detail`,
  `clip_image`, `clip_thumb`, `clip_delete`, `clip_pin`, `clip_copy`; `snippet_list`, `snippet_get`, `snippet_save`, `snippet_delete`,
  `snippet_move`, `snippet_copy`; `collection_list`, `collection_create`,
  `collection_rename`, `collection_delete`, `collection_add`, `collection_remove`; `timer_list`,
  `timer_add`, `timer_create`, `timer_extend`, `timer_pause`, `timer_resume`, `timer_cancel`,
  `timer_dismiss`, `timer_snooze`, `timer_clear`; `mail_status`, `mail_copy`, `mail_save`, `mail_forget`; `media_state`,
  `media_play_pause`, `media_next`, `media_prev`, `media_sessions`, `media_control`, `media_seek`;
  `awake_get`, `awake_set`; `scratch_get`, `scratch_set`, `note_list`, `note_get`, `note_create`,
  `note_update`, `note_rename`, `note_delete`, `scratch_image_save`, `scratch_export_md`,
  `scratch_export_html`, `scratch_copy_rich`; `ocr_start`, `color_start`, `color_list`, `color_copy`,
  `color_clear`, `color_saved_list`, `color_save`, `color_saved_delete`; `update_status`, `update_check`,
  `update_install`; `convert_history`, `convert_record`, `convert_delete`, `convert_clear`, `changelog`,
  `open_url`; `data_info`, `data_export`, `data_open`, `log_frontend_error`. Main cannot invoke the flyout-only commands (`hide_flyout`, `paste_session`, `clip_paste`, `snippet_paste`, `flyout_search`, `timer_preview`, `flyout_layout_save`: main saves through `save_settings`).
- **UP-1 hardening:** Settings sends the displayed version with its install request. One operation
  gate covers automatic/manual checks, confirmation, download, verification and installer handoff;
  overlapping checks return current status and overlapping installs fail without queuing a later
  installation. Rust presents an OS confirmation naming that exact pending version before any
  download. Cancelling leaves the app running. Check requests time out after 15 seconds; download
  requests after 120 seconds, with a 128 MiB cap checked both against Content-Length and streamed
  bytes. Initial asset URLs and every redirect must use HTTPS on port 443, without credentials, on
  exactly `github.com`, `objects.githubusercontent.com` or `release-assets.githubusercontent.com`;
  at most four redirects are followed. The third host is the observed 0.5.0 release asset redirect.
  `requireSignedVersion` rejects unsigned-version or mismatched-version artifacts; the existing
  0.5.0 release signature already carries `version:0.5.0`. Tauri still verifies the signed bytes
  before install. The release manifest itself is unsigned; only the artifact and trusted signature
  comment are authenticated. New releases must retain the CLI's signed version comment.
- **MC-5 hardening:** The latest private clipboard write is tracked in memory by random nonce plus
  Windows clipboard sequence number. Expiry and orderly exit/installer handoff clear only an exact
  match, checked while the clipboard is exclusively open. Shutdown serializes with private writes
  and prevents queued effects from writing afterwards. Queued copies recheck both session and
  deadline before and during clipboard retries. An expiry clear that can't open the clipboard is retried (2 s, 5 s, 15 s, then
  every 30 s for ~1 h, then every 10 min) until it clears the write, finds it gone, or a newer private write superseded it
  (MC5-01). If exit cleanup cannot open the clipboard, orderly
  quit is refused (retry Quit); installer handoff fails with a readable error. A failed install
  resumes private writes. Forced process termination, crashes and power loss cannot run cleanup.
- **HK-1 hardening:** Registration, validation and dispatch use the same enabled-action list, so
  a disabled OCR/color binding can be reused by the flyout without intercepting it.
- Tray placement captures the monitor from the click event position before the double-click delay;
  moving the cursor during that delay cannot change the destination. Hotkeys still use the current
  cursor monitor.

### Data, backups & logs (v0.6)
- **BK-1** Automatic backups in `%APPDATA%\Toolbelt\backups\toolbelt-<version>-<yyyymmdd-hhmmss>.db` (UTC; `<version>` is the
  version whose data it holds, `old` before 0.6, followed by `-plaintext` while the database still holds clipboard items from
  before 0.6 that aren't encrypted yet: that backup has them as plain text, and Settings → Data says so). At startup, before any module migrates its tables: when the app version differs
  from `meta.app_version` (the version that last opened the database), otherwise at most once a day (newest backup older than
  24 h, or dated in the future). `VACUUM INTO` a `.partial` file, `PRAGMA quick_check`, then rename. The 7 newest backups matching
  that name pattern are kept; nothing else in the folder is ever deleted (our own `.partial` leftovers excepted). A failure is
  logged, shown in Settings → Data, never counted as success, and doesn't stop the app; the version stays unrecorded so the next
  start tries again, and the clipboard encryption migration (CB-5) waits for a good backup. A fresh database isn't backed up.
  Scratchpad/note images aren't copied: they're content-addressed and never modified in place, in `images\`.
- **DT-1** Settings → Data (`src/lib/DataSettings.svelte`): this start's backup status; "Export my data…" to a folder picked in a
  native dialog (Rust side) creates `Toolbelt export <stamp>` (built as `.partial`, renamed when complete, removed on failure)
  with a consistent snapshot `toolbelt.db`, `config.toml`, `images\`, `notes\` (the
  scratchpad and every saved note as `.md`, images linked to `../images`), `colors.json` (saved colors + history),
  `convert-history.json`, `snippets.json` (v0.8: the snippets as plain text, like the notes; the database copy keeps them sealed, with
  the wrapped key), a `README.txt` with restore steps, and only when "Include clipboard history" is ticked (default off)
  `clipboard.json` decrypted (v0.8: with `text_in_image`) plus `clipboard-images\`. Ticking it makes Rust ask first, in a native warning dialog that says the
  export will contain the clipboard history decrypted as plain text; Cancel aborts before anything is written. The snapshot is
  made and filtered in a private staging folder (`%APPDATA%\Toolbelt\export-staging\`, removed on success and failure, retried briefly while a file in it is held; if it
  still can't be removed the export result and the log say so, and every start removes a leftover `export-staging`, in setup, after a second launch has handed off to the running one), checked,
  and only then copied (VACUUM INTO) to the destination: unticked, it has no clipboard rows at all, thumbnails and image texts included; ticked, its rows stay
  encrypted, pre-0.6 plaintext rows whose migration is still pending are sealed in the copy (left out if there's no key), and the
  copy is refused if any plaintext row remains. No secret is read or written: the Gmail app password stays in Credential
  Manager. "Open backups folder", "Open log folder", and "How to restore": quit, replace `toolbelt.db` with a backup, start.
  No in-app restore.
- **LG-1** Log: `%APPDATA%\Toolbelt\logs\toolbelt.log`, rotated at 1 MB to `toolbelt.1.log` … `toolbelt.4.log` (≤ 5 MB in all).
  Every former `eprintln!` goes through `logln!`; a panic hook logs the location (the message only when it's a literal);
  the frontend's uncaught errors and unhandled rejections are logged as a fixed category and a known script location only,
  `frontend[<window>]: <kind> at <chunk:line:col>`, or, for a refused command nobody caught (v0.8),
  `frontend[<window>]: command <name> refused (<acl|error>)`: every call goes through `src/lib/ipc.ts`, which remembers the
  commands last refused; Rust takes the window from the caller and the name only from the app's own command list (else
  `unknown`). Chromium's "ResizeObserver loop…" notice is ignored.
  (`log_frontend_error` maps the type to JavaScript's own error constructor names and the usual DOMException names, else `Error`, and reduces the location to
  `<chunk>.js:<line>:<col>` for one of the app's own Vite chunks (`index`, `Flyout`, `Main`, `Quick`, `types`, `history`, `editor`, `markdown`, `markdown-it`, `purify.es`, `export`, `DataSettings`; hash
  dropped), else `unknown`; no asset lookup, since Tauri's resolver falls back to `index.html`). Backup and export failures are
  logged as the operation and the error's kind only (the text before the first `:` or path separator: SQLite's `VACUUM INTO`
  error quotes the destination); Settings still shows the full error. Entries name error kinds and context, never user
  content or secrets (clipboard text, codes, e-mail addresses, passwords, note text, URLs), raw config values (hotkey strings:
  only the field that failed) or paths; `scrub` is the last line of defence: one line, ≤ 500 chars, quoted strings, e-mail
  addresses, URLs and the Windows user name in paths replaced (the account's profile folder / user name whole, spaces included,
  matched case-insensitively char by char in the message itself).
  A malformed `config.toml` is logged by line number only. Tested by pushing a known secret through these paths.

## Out of scope (v1)
Sync between machines, macOS/Linux, runtime plugins (DLL/WASM), multiple mail accounts, i18n.

## Extensibility
Modules are compiled in. Adding one = a Rust module (`src-tauri/src/modules/<name>.rs`, its commands + background task) + a Svelte folder (`src/modules/<name>/` with `Card.svelte` for the flyout and `Page.svelte` for the main window) + one registration line on each side + an `enabled` flag in config.

## Milestones
M0 shell → M1 clipboard → M2 timers → M3 Gmail codes → M4 media → M5 utilities (keep-awake, scratchpad, screenshot OCR, color picker).
UI pass (agreed 2026-12-06, mockup `design/ui-pass-mockup.html`): flyout 380×560, variant A: media card on top with cover + progress bar, then two tiles (latest code | next timer), then clipboard search + list. Main window: left sidebar (Overview, Clipboard, Timers, Codes, Media, Settings at the bottom) and an Overview home: Now playing (large cover, progress, controls), Latest code, Timers (+ quick add), Recent clips. No "Today" stats card; its slot stays free for a better idea later.
M5 (2026-12-06): the free Overview slot holds the Scratchpad card; a quick-actions row on top (Keep awake, Copy text from screen, Pick a color); sidebar adds Scratchpad and Colors before Settings.
v0.2: converter (CV-1, sidebar "Convert" before Settings), auto-update (UP-1), clearer hotkey errors (HK-1), mixed-DPI flyout fix.
v0.4: two looks with Windows glass (UI-3), no accent bars or dots, border beam for time-related state, seekable media timeline except browsers (MD-3).
v0.5: own title bar (UI-4), Overview layout + module cards (UI-5), flyout island (FL-1), calm media bar (MD-4), split-flap digits, blur edges, shimmer, crisp icons; converter suggestions (CV-3) and history (CV-4), About page with changelog (AB-1); live Markdown scratchpad with math and images (SP-3), exports (SP-4).
v0.3: image preview fix (CSP `connect-src` for IPC), selection without accent bars, collapsible sidebar (UI-1), splitters (UI-2), all media sessions (MD-2), converter reference (CV-2), color editor + saved palette (CP-2), saved notes (SP-2), timer creator with +1/+5 and pause (AL-2).

## Workflow
Fast iteration. Verify each milestone by building and running it; no review rounds for small cosmetic issues.
Independent review only for security-sensitive parts (CB-3, M3 credentials/mail handling).
