<script lang="ts">
  // Settings → Data (DT-1): export, backups, log folder. Paths are picked and opened in Rust only.
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import Icon from './Icon.svelte';

  type Info = { backup: 'taken' | 'not_needed' | 'failed'; backup_error: string | null; backups: number; newest: string | null };
  type Summary = { path: string; notes: number; images: number; clips: number; skipped_images: number; staging_left: boolean };

  let info = $state<Info | null>(null);
  let withClips = $state(false);
  let busy = $state(false);
  let msg = $state<{ ok: boolean; text: string } | null>(null);

  onMount(async () => {
    info = await invoke<Info>('data_info');
  });

  async function exportData() {
    busy = true;
    msg = null;
    try {
      const s = await invoke<Summary | null>('data_export', { includeClipboard: withClips });
      if (s) {
        const clips = withClips ? `, ${s.clips} clipboard items` : '';
        const skipped = s.skipped_images ? ` (${s.skipped_images} missing image${s.skipped_images > 1 ? 's' : ''} skipped)` : '';
        const left = s.staging_left ? ' A temporary copy in the Toolbelt data folder could not be removed; it is removed at the next start.' : '';
        msg = { ok: true, text: `Exported ${s.notes} notes, ${s.images} images${clips}${skipped} to ${s.path}.${left}` };
      }
    } catch (e) {
      msg = { ok: false, text: `Export failed: ${e}` };
    } finally {
      busy = false;
    }
  }

  const open = (what: 'backups' | 'logs') => invoke('data_open', { what }).catch((e) => (msg = { ok: false, text: String(e) }));
</script>

<section class="data">
  <h3>Data</h3>
  {#if info}
    <div class="state" class:err={info.backup === 'failed'}>
      {#if info.backup === 'failed'}Automatic backup failed at this start{info.backup_error ? `: ${info.backup_error}` : ''}. See the log.
      {:else}{info.backups} automatic backup{info.backups === 1 ? '' : 's'}{info.newest ? ` · newest ${info.newest}` : ''}{/if}
    </div>
  {/if}
  <label class="check">
    <input type="checkbox" bind:checked={withClips} />
    <span>Include clipboard history</span>
  </label>
  <p class="hint">Exports the database, settings, images, every note and the scratchpad as Markdown, saved colors and converter history. Passwords are never exported.{withClips ? ' Clipboard history is written decrypted, in plain text: keep the export somewhere safe.' : ''}</p>
  <div class="row">
    <button type="button" class="primary" disabled={busy} onclick={exportData}><Icon name="download" /> <span class:shimmer={busy}>{busy ? 'Exporting…' : 'Export my data…'}</span></button>
    <button type="button" onclick={() => open('backups')}><Icon name="folder" /> Open backups folder</button>
    <button type="button" onclick={() => open('logs')}><Icon name="folder" /> Open log folder</button>
  </div>
  {#if msg}<div class="state" class:ok={msg.ok} class:err={!msg.ok}>{msg.text}</div>{/if}
  <details>
    <summary>How to restore a backup</summary>
    <ol>
      <li>Quit Toolbelt (tray icon → Quit).</li>
      <li>In <code>%APPDATA%\Toolbelt</code>, rename <code>toolbelt.db</code> (keep it until you're sure), then copy a file from <code>backups</code> (or an export's <code>toolbelt.db</code>) there and name it <code>toolbelt.db</code>.</li>
      <li>Start Toolbelt.</li>
    </ol>
    <p class="hint">Backups are made at each start after an update, otherwise at most once a day; the 7 newest are kept. Images aren't in them: they stay in the <code>images</code> folder. Clipboard history in a backup stays encrypted for this Windows account, except in a backup with <code>plaintext</code> in its name: taken before clipboard items from Toolbelt 0.5 or earlier were encrypted, it holds those items as plain text. Delete it once you don't need it (the rotation removes it once seven newer backups exist).</p>
  </details>
</section>

<style>
  .data { max-width: 520px; padding: 20px 24px; display: flex; flex-direction: column; gap: 12px; }
  h3 { margin: 8px 0 0; font-size: 11px; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .check { display: flex; align-items: center; gap: 8px; }
  .check > span { color: var(--text); font-size: 13px; }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; }
  .row button { display: flex; align-items: center; gap: 6px; }
  .primary { background: var(--card-sel); padding: 6px 16px; border: 1px solid var(--border); }
  .hint, .state { margin: 0; color: var(--muted); font-size: 12px; overflow-wrap: anywhere; }
  details { font-size: 12px; color: var(--muted); }
  summary { cursor: pointer; color: var(--text); font-size: 13px; }
  ol { margin: 8px 0; padding-left: 20px; display: flex; flex-direction: column; gap: 4px; }
  code { font-size: 11px; }
  .ok { color: var(--green); }
  .err { color: var(--red); }
</style>
