<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import Icon from './lib/Icon.svelte';
  import type { Settings } from './lib/types';
  import { listen } from '@tauri-apps/api/event';
  import { modules } from './modules';
  import { status as mailStatus, stateLabel, type MailStatus } from './modules/mail/types';

  let { onsaved }: { onsaved: (s: Settings) => void } = $props();
  let s = $state<Settings | null>(null);
  let status = $state<{ ok: boolean; msg: string } | null>(null);

  // Gmail (M3): the app password goes straight to mail_save; it's never loaded back.
  let mail = $state<MailStatus | null>(null);
  let email = $state('');
  let password = $state('');
  let mailMsg = $state<{ ok: boolean; msg: string } | null>(null);
  let busy = $state(false);

  // Hotkey errors per config field: from startup / the last save, or from a refused save.
  let fieldErr = $state<Record<string, string>>({});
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
      await invoke('update_install'); // the app exits and relaunches when the installer runs
    } catch (err) {
      installErr = String(err);
      progress = null;
    }
  }
  const mb = (n: number) => (n / 1e6).toFixed(1);

  // Appearance: saved and applied to both windows at once (the settings-changed event), separately from the form.
  const looks = [
    ['subtle', 'Subtle', 'Dark glass, faint corner tints'],
    ['bold', 'Bold', 'Mesh gradient, darker cards'],
  ] as const;
  let lookErr = $state('');
  async function setTheme(theme: Settings['theme']) {
    s!.theme = theme;
    lookErr = '';
    try {
      await invoke('set_theme', { theme });
    } catch (err) {
      lookErr = String(err);
    }
  }

  const loadSettings = async () => {
    s = await invoke<Settings>('get_settings');
    fieldErr = s.hotkey_errors ?? {};
  };

  const loadMail = async () => {
    mail = await mailStatus();
    if (!email) email = mail.email;
  };

  onMount(() => {
    loadSettings();
    loadMail();
    invoke<UpdateStatus>('update_status').then((r) => (upd = r));
    const uns = [
      listen('mail-changed', loadMail),
      listen<UpdateStatus>('update-status', (e) => (upd = e.payload)),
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

  async function save(e: SubmitEvent) {
    e.preventDefault();
    if (!s) return;
    try {
      await invoke('save_settings', { settings: s });
      const saved = $state.snapshot(s);
      await loadSettings(); // fresh hotkey errors (an unchanged one may still be taken)
      status = { ok: true, msg: 'Saved. Module changes apply after restart.' };
      onsaved(saved);
    } catch (err) {
      // Field errors come as { field: message }; "_" is a general one.
      const e = typeof err === 'object' && err ? (err as Record<string, string>) : { _: String(err) };
      const { _: general, ...fields } = e;
      fieldErr = { ...fieldErr, ...fields };
      status = { ok: false, msg: general ?? 'Not saved: fix the hotkey above.' };
    }
  }
</script>

{#if s}
  <form class="settings" onsubmit={save}>
    <h2>Settings</h2>
    {#each hotkeyFields as [field, label, placeholder] (field)}
      <label>
        <span>{label}</span>
        <input bind:value={s[field]} {placeholder} spellcheck="false" class:bad={fieldErr[field]} aria-invalid={!!fieldErr[field]} oninput={() => delete fieldErr[field]} />
        {#if fieldErr[field]}<span class="err field">{fieldErr[field]}</span>{/if}
      </label>
    {/each}
    <label>
      <span>Clipboard history limit</span>
      <input type="number" min="1" max="100000" bind:value={s.history_limit} />
    </label>
    <label class="check">
      <input type="checkbox" bind:checked={s.start_with_windows} />
      <span>Start with Windows</span>
    </label>
    <label class="check">
      <input type="checkbox" bind:checked={s.check_updates} />
      <span>Check for updates daily (github.com)</span>
    </label>
    <h3>Appearance</h3>
    <div class="looks" role="radiogroup" aria-label="Appearance">
      {#each looks as [id, label, hint] (id)}
        <label class="look" class:on={s.theme === id}>
          <input type="radio" name="theme" value={id} checked={s.theme === id} onchange={() => setTheme(id)} />
          <span class="swatch {id}"></span>
          <span><b>{label}</b><span class="hint">{hint}</span></span>
        </label>
      {/each}
    </div>
    {#if lookErr}<span class="err field">{lookErr}</span>{/if}
    <h3>Modules</h3>
    {#each modules as m (m.id)}
      <label class="check">
        <input type="checkbox" checked={s.modules[m.id] ?? true} onchange={(e) => (s!.modules[m.id] = e.currentTarget.checked)} />
        <span>{m.name}</span>
      </label>
    {/each}
    <div class="row">
      <button type="submit" class="primary">Save</button>
      {#if status}<span class:ok={status.ok} class:err={!status.ok}>{status.msg}</span>{/if}
    </div>
  </form>
  {#if upd}
    <section class="settings" id="updates">
      <h3>Updates</h3>
      <div class="state">
        Toolbelt {upd.current}
        {#if upd.available}· <span class="ok">{upd.available} is available</span>
        {:else if upd.checked_at && !upd.error}· up to date{/if}
        {#if upd.checked_at}· checked {new Date(upd.checked_at).toLocaleString()}{/if}
      </div>
      {#if upd.error}<div class="state err">{upd.error}</div>{/if}
      {#if progress}
        <div class="state">
          Downloading {mb(progress.downloaded)}{progress.total ? ` / ${mb(progress.total)}` : ''} MB… Toolbelt restarts when it's installed.
        </div>
        <progress max={progress.total ?? undefined} value={progress.total ? progress.downloaded : undefined}></progress>
      {/if}
      {#if installErr}<div class="state err">{installErr}</div>{/if}
      <div class="row">
        <button type="button" disabled={upd.checking || !!progress} onclick={() => invoke('update_check')}><Icon name="refresh" /> {upd.checking ? 'Checking…' : 'Check now'}</button>
        {#if upd.available}
          <button type="button" class="primary" disabled={!!progress} onclick={install}><Icon name="download" /> Install {upd.available} and restart</button>
        {/if}
      </div>
    </section>
  {/if}
  <form class="settings" onsubmit={(e) => (e.preventDefault(), mailSave())}>
    <h3>Gmail verification codes</h3>
    {#if mail?.configured}
      <div class="state" class:ok={mail.state === 'connected'} class:err={mail.state === 'error'}>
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
      {#if mailMsg}<span class:ok={mailMsg.ok} class:err={!mailMsg.ok}>{mailMsg.msg}</span>{/if}
    </div>
  </form>
{/if}

<style>
  .settings { max-width: 420px; padding: 20px 24px; display: flex; flex-direction: column; gap: 12px; }
  h2 { margin: 0 0 4px; font-size: 16px; }
  h3 { margin: 8px 0 0; font-size: 11px; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  label { display: flex; flex-direction: column; gap: 4px; }
  label > span { color: var(--muted); font-size: 12px; }
  .check { flex-direction: row; align-items: center; gap: 8px; }
  .check > span { color: var(--text); font-size: 13px; }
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
  .swatch { width: 30px; height: 30px; flex: none; border-radius: 6px; border: 1px solid var(--border); }
  .swatch.subtle {
    background: radial-gradient(80% 80% at 0% 0%, rgb(52 211 120 / 0.25), transparent 70%), radial-gradient(80% 80% at 100% 100%, rgb(124 92 255 / 0.25), transparent 70%), #17181d;
  }
  .swatch.bold {
    background: radial-gradient(90% 70% at 10% 0%, rgb(52 211 120 / 0.6), transparent 65%), radial-gradient(80% 70% at 100% 30%, rgb(124 92 255 / 0.6), transparent 65%), radial-gradient(90% 80% at 30% 100%, rgb(0 170 200 / 0.5), transparent 70%), #101116;
  }
  .ok { color: var(--green); }
  .err { color: var(--red); }
</style>
