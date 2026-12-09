<script lang="ts">
  // The main window's own title bar (it has no Windows frame): drag region (double-click maximizes; Win+arrows and
  // drag-to-edge snapping still work), minimize, maximize/restore, close. Close asks the window to close: Rust
  // turns that into hide-to-tray, as the old frame's close button did.
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { onMount } from 'svelte';
  import Mark from './Mark.svelte';

  let { page = '' }: { page?: string } = $props();
  const win = getCurrentWindow();
  let maximized = $state(false);

  onMount(() => {
    const sync = async () => (maximized = await win.isMaximized());
    sync();
    const un = win.onResized(sync); // maximize/restore from anywhere: Win+↑, snapping, double-click
    return () => un.then((f) => f());
  });
</script>

<header data-tauri-drag-region="deep">
  <span class="logo"><Mark /></span>
  <span class="name">Toolbelt</span>
  {#if page}<span class="page">{page}</span>{/if}
  <span class="spacer"></span>
  <!-- Windows' own caption glyphs (Segoe Fluent Icons, MDL2 on older builds): pixel-aligned at 10 px. -->
  <button class="cap" title="Minimize" aria-label="Minimize" onclick={() => win.minimize()}>&#xE921;</button>
  <button class="cap" title={maximized ? 'Restore' : 'Maximize'} aria-label={maximized ? 'Restore' : 'Maximize'}
    onclick={() => win.toggleMaximize()}>{maximized ? '' : ''}</button>
  <button class="cap close" title="Close" aria-label="Close" onclick={() => win.close()}>&#xE8BB;</button>
</header>

<style>
  header { height: 32px; flex: none; display: flex; align-items: center; gap: 8px; padding-left: 12px; user-select: none; }
  .logo { display: flex; color: var(--text); }
  .name { font-size: var(--fs-sm); }
  .page { font-size: var(--fs-sm); color: var(--muted); }
  .page::before { content: '/'; margin-right: 8px; opacity: 0.5; }
  .spacer { flex: 1; }
  .cap {
    width: 46px; height: 32px; padding: 0; border-radius: 0; display: grid; place-items: center;
    font: 10px 'Segoe Fluent Icons', 'Segoe MDL2 Assets'; color: var(--text);
  }
  .cap:hover { background: var(--card-hover); }
  .cap:active { background: var(--card-sel); }
  /* Windows' close red. */
  .close:hover { background: #c42b1c; color: #fff; }
  .close:active { background: #b22a1d; color: #fff; }
  .cap:focus-visible { outline-offset: -2px; }
</style>
