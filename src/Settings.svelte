<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import FlyoutLayout from './lib/FlyoutLayout.svelte';
  import Icon from './lib/Icon.svelte';
  import { pieceOf } from './lib/layout';
  import { settingsTab, showTab } from './lib/settingsTab.svelte';
  import type { FlyoutField, Settings } from './lib/types';
  import { listen } from '@tauri-apps/api/event';
  import { invalid, merge } from './lib/autosave';
  import { saveSettings } from './lib/settings';
  import { modules } from './modules';
  import { status as mailStatus, stateLabel, type MailStatus } from './modules/mail/types';

  // Every setting saves as soon as it changes (text fields 500 ms after the last keystroke, or on Enter / leaving the
  // field), as a patch of that one field. A value that fails the local check or that Rust refuses (a hotkey that can't
  // be registered) stays on screen with its error and isn't saved; the last good value stays active.
  let s = $state<Settings | null>(null);
  let general = $state(''); // an error of no particular field
  let saved = $state(false); // "Saved", briefly
  let savedTimer: number | undefined;

  // Gmail (M3): the app password goes straight to mail_save; it's never loaded back.
  let mail = $state<MailStatus | null>(null);
  let email = $state('');
  let password = $state('');
  let mailMsg = $state<{ ok: boolean; msg: string } | null>(null);
  let busy = $state(false);

  // Errors per config field: a hotkey Rust couldn't register (at startup or later), a refused save, a bad number.
  let fieldErr = $state<Record<string, string>>({});
  type Field = keyof Settings;
  const pending: Partial<Record<Field, number>> = {}; // debounce timers
  const saving = new Set<string>();
  const unsettled = (f: string) => f in pending || saving.has(f);

  /** `s[field]` changed: save it after `delay` ms. */
  function edit(field: Field, delay = 0) {
    delete fieldErr[field];
    general = '';
    clearTimeout(pending[field]);
    pending[field] = window.setTimeout(() => commit(field), delay);
  }
  /** Save now if a save is waiting (Enter, leaving the field). */
  const flush = (field: Field) => field in pending && (clearTimeout(pending[field]), commit(field));

  /** Takes saved settings into the form (see `merge`). */
  function sync(r: Settings) {
    if (!s) return;
    const m = merge(s as unknown as Record<string, unknown>, fieldErr, r as unknown as Record<string, unknown>, unsettled);
    s = m.form as unknown as Settings;
    fieldErr = m.errs;
  }

  async function commit(field: Field) {
    delete pending[field];
    if (!s) return;
    const value = $state.snapshot(s[field]);
    const bad = invalid(field, value);
    if (bad) return void (fieldErr[field] = bad);
    saving.add(field);
    try {
      const r = await saveSettings({ [field]: value });
      saving.delete(field);
      sync(r);
      saved = true;
      clearTimeout(savedTimer);
      savedTimer = window.setTimeout(() => (saved = false), 1500);
    } catch (err) {
      saving.delete(field);
      // Field errors come as { field: message }; "_" is a general one.
      const e = typeof err === 'object' && err ? (err as Record<string, string>) : { _: String(err) };
      const { _: g, ...fields } = e;
      fieldErr = { ...fieldErr, ...fields };
      general = g ?? (field in fields ? '' : `Not saved: ${Object.values(fields).join(' ')}`);
      // Refused because of another field (turning on OCR whose hotkey is taken): show the saved value again.
      if (!(field in fields)) s[field] = $state.snapshot(base![field]) as never;
    }
  }
  let base: Settings | null = null; // the settings as last saved
  const hotkeyFields = [
    ['hotkey', 'Global hotkey', 'Ctrl+Shift+Space'],
    ['ocr_hotkey', 'Copy text from screen (OCR) hotkey', 'Ctrl+Alt+Shift+T'],
    ['color_hotkey', 'Pick a color hotkey', 'Ctrl+Alt+Shift+C'],
  ] as const;

  // Updates (UP-1): the check runs in Rust; this only shows it. Installing needs a click here.
  interface UpdateStatus { current: string; available: string | null; error: string | null; checked_at: number | null; checking: boolean }
  let upd = $state<UpdateStatus | null>(null);
  let progress = $state<{ downloaded: number; total: number | null } | null>(null);
  let installErr = $state('');

  async function install() {
    installErr = '';
    progress = { downloaded: 0, total: null };
    try {
      await invoke('update_install', { version: upd?.available }); // Rust confirms this exact version before installing
    } catch (err) {
      installErr = String(err);
      progress = null;
    }
  }
  const mb = (n: number) => (n / 1e6).toFixed(1);

  // Appearance: look x color mode, applied to both windows at once (the settings-changed event).
  const looks = [
    ['subtle', 'Subtle', 'Glass, faint corner tints'],
    ['bold', 'Bold', 'Mesh gradient, cards with a hairline'],
  ] as const;
  const colorModes = [
    ['system', 'System'],
    ['light', 'Light'],
    ['dark', 'Dark'],
  ] as const;

  // Sub-sections, each with the config fields it shows (a tab whose field has an error reads red). The last one is
  // remembered (settingsTab); an unknown one opens General.
  const tabs = [
    ['general', 'General', ['history_limit', 'start_with_windows']],
    ['appearance', 'Appearance', ['theme', 'mode']],
    ['flyout', 'Flyout', ['flyout_buttons', 'flyout_icon_size', 'flyout_media', 'island_style', 'island_stars', 'island_motion', 'island_glow']],
    ['modules', 'Modules', ['modules', 'overview']],
    ['shortcuts', 'Shortcuts', ['hotkey', 'ocr_hotkey', 'color_hotkey']],
    ['gmail', 'Gmail', []],
    ['updates', 'Updates', ['check_updates']],
    ['data', 'Data', []],
  ] as const;
  const tab = $derived(tabs.some(([id]) => id === settingsTab.id) ? settingsTab.id : 'general');
  const bad = (fields: readonly string[]) => fields.some((f) => fieldErr[f]);
  function tabKeys(e: KeyboardEvent) {
    const step = e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const i = (tabs.findIndex(([id]) => id === tab) + step + tabs.length) % tabs.length;
    showTab(tabs[i][0]);
    document.getElementById(`tab-${tabs[i][0]}`)?.focus();
  }
  const setFlyout = <F extends FlyoutField>(field: F, value: Settings[F]) => ((s![field] = value), edit(field));

  // Settings → Modules: one line on what each module does (by id, so a new module only needs its modules.ts line).
  const blurbs: Record<string, string> = {
    clipboard: 'History of everything you copy, with search and pins',
    timers: 'Timers and alarms with a toast and sound',
    mail: 'Verification codes from Gmail, copied for you',
    media: 'Now playing, with controls for every player',
    scratch: 'A quick plain-text pad and saved notes',
    colors: 'Pick a color anywhere on screen',
    convert: 'Units and time zones, also from the flyout search',
    ocr: 'Copy text from any part of the screen',
    awake: 'Keep the PC and display awake',
  };
  const shownOn = (piece: string) => s?.overview.find((o) => o.id === piece)?.shown ?? false;
  function showOn(piece: string, shown: boolean) {
    s!.overview = s!.overview.map((o) => (o.id === piece ? { ...o, shown } : o));
    edit('overview');
  }

  const loadSettings = async () => {
    s = base = await invoke<Settings>('get_settings');
    fieldErr = s.hotkey_errors ?? {};
  };

  const loadMail = async () => {
    mail = await mailStatus();
    if (!email) email = mail.email;
  };

  onMount(() => {
    loadSettings();
    loadMail();
    // The update-status event carries nothing (H1-01): re-read, keeping only the newest answer.
    let updReq = 0;
    const loadUpd = async () => {
      const n = ++updReq;
      const r = await invoke<UpdateStatus>('update_status');
      if (n === updReq) upd = r;
    };
    loadUpd();
    const uns = [
      listen('mail-changed', loadMail),
      listen<Settings>('settings-changed', (e) => ((base = e.payload), sync(e.payload))), // e.g. the Overview layout, the tray's autostart
      listen('update-status', loadUpd),
      listen<{ downloaded: number; total: number | null }>('update-progress', (e) => (progress = e.payload)),
    ];
    return () => uns.forEach((u) => u.then((f) => f()));
  });

  async function mailSave() {
    busy = true;
    mailMsg = { ok: true, msg: 'Testing the login…' };
    try {
      await invoke('mail_save', { email, password });
      password = '';
      mailMsg = { ok: true, msg: 'Login OK. The app password is stored in Windows Credential Manager.' };
    } catch (err) {
      mailMsg = { ok: false, msg: String(err) };
    } finally {
      busy = false;
    }
  }

  async function mailForget() {
    busy = true;
    try {
      await invoke('mail_forget');
      email = '';
      password = '';
      mailMsg = { ok: true, msg: 'Forgotten. The app password was removed from Credential Manager.' };
    } catch (err) {
      mailMsg = { ok: false, msg: String(err) };
    } finally {
      busy = false;
    }
  }

  const enter = (field: Field) => (e: KeyboardEvent) => e.key === 'Enter' && flush(field);
</script>

{#snippet err(field: Field)}
  {#if fieldErr[field]}<span class="err field" id="err-{field}">{fieldErr[field]}</span>{/if}
{/snippet}

{#if s}
  <div class="top">
    <h2>Settings <span class="saved" class:on={saved} aria-live="polite">{saved ? 'Saved' : ''}</span></h2>
    {#if s.config_problem}<p class="err field" role="alert">{s.config_problem}</p>{/if}
    <div class="tabs" role="tablist" aria-label="Settings sections">
      {#each tabs as [id, label, fields] (id)}
        <button type="button" role="tab" id="tab-{id}" aria-selected={tab === id} aria-controls="settings-panel" tabindex={tab === id ? 0 : -1}
          class:on={tab === id} class:bad={bad(fields)} onclick={() => showTab(id)} onkeydown={tabKeys}>{label}</button>
      {/each}
    </div>
  </div>
  <div id="settings-panel" role="tabpanel" aria-labelledby="tab-{tab}">
    {#if tab === 'general'}
      <section class="settings">
        <label>
          <span>Clipboard history limit</span>
          <input type="number" min="1" max="100000" bind:value={s.history_limit} class:bad={fieldErr.history_limit} aria-invalid={!!fieldErr.history_limit}
            aria-describedby={fieldErr.history_limit ? 'err-history_limit' : undefined}
            oninput={() => edit('history_limit', 500)} onblur={() => flush('history_limit')} onkeydown={enter('history_limit')} />
          {@render err('history_limit')}
        </label>
        <label class="check">
          <input type="checkbox" bind:checked={s.start_with_windows} onchange={() => edit('start_with_windows')} />
          <span>Start with Windows</span>
        </label>
        {@render err('start_with_windows')}
      </section>
    {:else if tab === 'appearance'}
      <section class="settings">
        <div class="looks" role="radiogroup" aria-label="Look">
          {#each looks as [id, label, hint] (id)}
            <label class="look" class:on={s.theme === id}>
              <input type="radio" name="theme" value={id} checked={s.theme === id} onchange={() => ((s!.theme = id), edit('theme'))} />
              <span class="swatch {id}"></span>
              <span><b>{label}</b><span class="hint">{hint}</span></span>
            </label>
          {/each}
        </div>
        <div class="modes" role="radiogroup" aria-label="Color mode">
          {#each colorModes as [id, label] (id)}
            <label class:on={s.mode === id}>
              <input type="radio" name="mode" value={id} checked={s.mode === id} onchange={() => ((s!.mode = id), edit('mode'))} />
              {label}
            </label>
          {/each}
        </div>
        <span class="hint">System follows Windows' app mode (Personalization → Colors).</span>
        {@render err('theme')}
        {@render err('mode')}
      </section>
    {:else if tab === 'flyout'}
      <section class="settings">
        <FlyoutLayout {s} set={setFlyout} />
        <span class="hint">The flyout's Edit button changes these too, right in the flyout.</span>
        {@render err('flyout_buttons')}
        {@render err('flyout_icon_size')}
        {@render err('flyout_media')}
        {@render err('island_style')}
        {@render err('island_glow')}
      </section>
    {:else if tab === 'modules'}
      <section class="settings wide">
        <p class="hint">Turning a module on or off applies after a restart.</p>
        <div class="mods">
          {#each modules as m (m.id)}
            {@const on = s.modules[m.id] ?? true}
            {@const piece = pieceOf(m.id)}
            <div class="mod" class:off={!on}>
              <div class="mod-head">
                <span class="mod-icon"><Icon name={m.icon} size={16} /></span>
                <b>{m.name}</b>
                <input type="checkbox" role="switch" class="switch" checked={on} aria-label="Enable {m.name}"
                  onchange={(e) => ((s!.modules[m.id] = e.currentTarget.checked), edit('modules'))} />
              </div>
              <span class="mod-desc">{blurbs[m.id] ?? ''}</span>
              {#if piece}
                <label class="mod-show">
                  <input type="checkbox" role="switch" class="switch small" checked={shownOn(piece)} disabled={!on}
                    onchange={(e) => showOn(piece, e.currentTarget.checked)} />
                  <span>{piece === 'tools' ? 'Quick actions on Overview' : 'Show on Overview'}</span>
                </label>
              {/if}
            </div>
          {/each}
        </div>
        {@render err('modules')}
        {@render err('overview')}
      </section>
    {:else if tab === 'shortcuts'}
      <section class="settings">
        {#each hotkeyFields as [field, label, placeholder] (field)}
          <label>
            <span>{label}</span>
            <input bind:value={s[field]} {placeholder} spellcheck="false" class:bad={fieldErr[field]} aria-invalid={!!fieldErr[field]}
              aria-describedby={fieldErr[field] ? `err-${field}` : undefined} oninput={() => edit(field, 500)} onblur={() => flush(field)} onkeydown={enter(field)} />
            {@render err(field)}
          </label>
        {/each}
      </section>
    {:else if tab === 'gmail'}
      <form class="settings" onsubmit={(e) => (e.preventDefault(), mailSave())}>
        <p class="hint">Verification codes from Gmail, copied for you.</p>
        {#if mail?.configured}
          <div class="state" class:ok={mail.state === 'connected'} class:err={mail.state === 'error'} class:shimmer={mail.state === 'connecting'}>
            {mail.email} · {stateLabel[mail.state]}{mail.error_message ? ` — ${mail.error_message}` : ''}
          </div>
        {/if}
        <label>
          <span>Gmail address</span>
          <input type="email" bind:value={email} placeholder="you@gmail.com" autocomplete="off" spellcheck="false" />
        </label>
        <label>
          <span>App password</span>
          <input type="password" bind:value={password} placeholder={mail?.configured ? 'Stored — enter a new one to replace it' : '16 letters'} autocomplete="new-password" spellcheck="false" />
        </label>
        <p class="hint">Needs 2-Step Verification. Create one in Google Account → Security → 2-Step Verification → App passwords.</p>
        <div class="row">
          <button type="submit" class="primary" disabled={busy || !email || !password}>Test & Save</button>
          {#if mail?.configured}<button type="button" disabled={busy} onclick={mailForget}>Forget</button>{/if}
          {#if mailMsg}<span class:ok={mailMsg.ok && !busy} class:shimmer={busy} class:err={!mailMsg.ok}>{mailMsg.msg}</span>{/if}
        </div>
      </form>
    {:else if tab === 'updates'}
      <section class="settings" id="updates">
        <label class="check">
          <input type="checkbox" bind:checked={s.check_updates} onchange={() => edit('check_updates')} />
          <span>Check for updates daily (github.com)</span>
        </label>
        {@render err('check_updates')}
        {#if upd}
          <div class="state">
            Toolbelt {upd.current}
            {#if upd.available}· <span class="ok">{upd.available} is available</span>
            {:else if upd.checked_at && !upd.error}· up to date{/if}
            {#if upd.checked_at}· checked {new Date(upd.checked_at).toLocaleString()}{/if}
          </div>
          {#if upd.error}<div class="state err">{upd.error}</div>{/if}
          {#if progress}
            <div class="state shimmer">
              Downloading {mb(progress.downloaded)}{progress.total ? ` / ${mb(progress.total)}` : ''} MB… Toolbelt restarts when it's installed.
            </div>
            <progress max={progress.total ?? undefined} value={progress.total ? progress.downloaded : undefined}></progress>
          {/if}
          {#if installErr}<div class="state err">{installErr}</div>{/if}
          <div class="row">
            <button type="button" disabled={upd.checking || !!progress} onclick={() => invoke('update_check')}><Icon name="refresh" /> <span class:shimmer={upd.checking}>{upd.checking ? 'Checking…' : 'Check now'}</span></button>
            {#if upd.available}
              <button type="button" class="primary" disabled={!!progress} onclick={install}><Icon name="download" /> Install {upd.available} and restart</button>
            {/if}
          </div>
        {/if}
      </section>
    {:else if tab === 'data'}
      {#await import('./lib/DataSettings.svelte') then m}<m.default />{/await}
    {/if}
    {#if general}<p class="err field general" role="alert">{general}</p>{/if}
  </div>
{/if}

<style>
  .top { padding: 20px 24px 0; display: flex; flex-direction: column; gap: 10px; }
  /* Sub-section tabs: a wrapping row (no horizontal scroll at the window's 640 px minimum). */
  .tabs { display: flex; flex-wrap: wrap; gap: 2px; padding-bottom: 8px; border-bottom: 1px solid var(--border); }
  .tabs button { padding: 4px 10px; border-radius: 6px; font-size: 13px; color: var(--muted); background: none; }
  .tabs button:hover { color: var(--text); }
  .tabs button.on { color: var(--text); background: var(--card-sel); }
  .tabs button.bad { color: var(--red); }
  .settings { max-width: 420px; padding: 16px 24px 20px; display: flex; flex-direction: column; gap: 12px; }
  .settings.wide { max-width: 700px; }
  .general { margin: 0 24px 20px; }
  .saved { margin-left: 8px; font-size: 12px; font-weight: 400; color: var(--muted); opacity: 0; transition: opacity 200ms; }
  .saved.on { opacity: 1; }
  .mods { display: grid; grid-template-columns: repeat(auto-fill, minmax(196px, 1fr)); gap: 8px; }
  .mod {
    display: flex; flex-direction: column; gap: 4px; padding: 10px 12px; min-width: 0;
    background: var(--card); box-shadow: inset 0 0 0 1px var(--edge); border-radius: 10px; transition: opacity var(--fast);
  }
  .mod.off { opacity: 0.6; }
  .mod-head { display: flex; align-items: center; gap: 8px; }
  .mod-head b { flex: 1; min-width: 0; font-weight: 600; }
  .mod-icon { display: grid; place-items: center; width: 28px; height: 28px; border-radius: 8px; background: var(--card-sel); color: var(--text); }
  .mod-desc { color: var(--muted); font-size: 12px; line-height: 1.35; }
  .mod-show { flex-direction: row; align-items: center; gap: 8px; margin-top: auto; padding-top: 4px; }
  .mod-show > span { color: var(--muted); font-size: 12px; }
  /* Toggle switch (a checkbox with role="switch"). */
  .switch {
    appearance: none; flex: none; position: relative; width: 30px; height: 18px; margin: 0; padding: 0; cursor: pointer;
    border-radius: 9px; border: 1px solid var(--border); background: var(--card-sel); transition: background var(--fast);
  }
  .switch::after {
    content: ''; position: absolute; top: 2px; left: 2px; width: 12px; height: 12px; border-radius: 50%;
    background: var(--muted); transition: translate var(--fast), background var(--fast);
  }
  .switch:checked { background: var(--green); border-color: transparent; }
  .switch:checked::after { translate: 12px 0; background: #fff; }
  .switch.small { width: 26px; height: 16px; }
  .switch.small::after { width: 10px; height: 10px; }
  .switch.small:checked::after { translate: 10px 0; }
  .switch:disabled { opacity: 0.5; cursor: default; }
  @media (prefers-reduced-motion: reduce) { .switch, .switch::after { transition: none; } }
  h2 { margin: 0 0 4px; font-size: 16px; }
  label { display: flex; flex-direction: column; gap: 4px; }
  label > span { color: var(--muted); font-size: 12px; }
  .check { flex-direction: row; align-items: center; gap: 8px; }
  .check > span { color: var(--text); font-size: 13px; }
  .check:has(input:disabled) > span { color: var(--muted); }
  .row { display: flex; align-items: center; gap: 12px; margin-top: 8px; }
  .primary { background: var(--card-sel); padding: 6px 16px; border: 1px solid var(--border); }
  .hint, .state { margin: 0; color: var(--muted); font-size: 12px; }
  .row button { display: flex; align-items: center; gap: 6px; }
  input.bad { border-color: var(--red); }
  .field { font-size: 12px; }
  progress { width: 100%; accent-color: var(--green); }
  .looks { display: flex; gap: 8px; }
  .look { flex: 1; flex-direction: row; align-items: center; gap: 10px; padding: 8px 10px; border: 1px solid var(--border); border-radius: 8px; cursor: pointer; }
  .look.on { border-color: var(--focus); background: var(--card); }
  .look input { position: absolute; opacity: 0; pointer-events: none; }
  .look:has(input:focus-visible) { outline: 2px solid var(--focus); outline-offset: 1px; }
  .look > span:last-child { display: flex; flex-direction: column; color: var(--text); font-size: 13px; }
  .look .hint { font-size: 11px; }
  /* The swatches show each look in the current color mode (--popup: an opaque page color). */
  .swatch { width: 30px; height: 30px; flex: none; border-radius: 6px; border: 1px solid var(--border); }
  .swatch.subtle {
    background: radial-gradient(80% 80% at 0% 0%, rgb(52 211 120 / 0.25), transparent 70%), radial-gradient(80% 80% at 100% 100%, rgb(124 92 255 / 0.25), transparent 70%), var(--popup);
  }
  .swatch.bold {
    background: radial-gradient(90% 70% at 10% 0%, rgb(52 211 120 / 0.6), transparent 65%), radial-gradient(80% 70% at 100% 30%, rgb(124 92 255 / 0.6), transparent 65%), radial-gradient(90% 80% at 30% 100%, rgb(0 170 200 / 0.5), transparent 70%), var(--popup);
  }
  /* Color mode: a segmented control. */
  .modes { display: flex; padding: 2px; gap: 2px; border: 1px solid var(--border); border-radius: 8px; }
  .modes label { flex: 1; flex-direction: row; justify-content: center; padding: 4px 0; border-radius: 6px; color: var(--muted); cursor: pointer; }
  .modes label:hover { color: var(--text); }
  .modes label.on { background: var(--card-sel); color: var(--text); }
  .modes input { position: absolute; opacity: 0; pointer-events: none; }
  .modes label:has(input:focus-visible) { outline: 2px solid var(--focus); outline-offset: 1px; }
  .ok { color: var(--green); }
  .err { color: var(--red); }
</style>
