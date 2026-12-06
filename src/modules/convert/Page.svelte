<script lang="ts">
  import Icon from '../../lib/Icon.svelte';
  import { convert } from './convert';

  const examples = ['10 km to mi', '72f in c', '5.5 kg to lb', '1.5 GB to MiB', '90 min to h', '14:30 paris to tokyo', '9am new york in london', 'now in tokyo'];

  let q = $state('');
  let now = $state(Date.now());
  let copied = $state(false);
  let error = $state('');
  let input = $state<HTMLInputElement>();
  const result = $derived(convert(q, now));

  $effect(() => {
    input?.focus();
    // "now in tokyo" stays current while the page is open.
    const t = setInterval(() => (now = Date.now()), 15_000);
    return () => clearInterval(t);
  });

  async function copy() {
    if (!result) return;
    try {
      await navigator.clipboard.writeText(result.copy);
      copied = true;
      error = '';
      setTimeout(() => (copied = false), 1200);
    } catch (err) {
      error = `Couldn't copy: ${err}`;
    }
  }
</script>

<div class="page">
  <h2>Convert</h2>
  <input
    bind:this={input}
    bind:value={q}
    spellcheck="false"
    placeholder="10 km to mi · 72f in c · 14:30 paris to tokyo"
    aria-label="Conversion"
    onkeydown={(e) => e.key === 'Enter' && copy()}
  />
  <div class="result" class:none={!result}>
    {#if result}
      <span class="value">= {result.display}</span>
      <button class="copy" title="Copy {result.copy}" onclick={copy}><Icon name="copy" /> {copied ? 'Copied' : 'Copy'}</button>
    {:else}
      <span class="muted">{q.trim() ? "Can't read that. Try one of the examples." : 'Type a conversion. Enter copies the result.'}</span>
    {/if}
  </div>
  {#if error}<div class="error">{error}</div>{/if}
  <h3>Examples</h3>
  <div class="examples">
    {#each examples as ex (ex)}
      <button onclick={() => ((q = ex), input?.focus())}>{ex}</button>
    {/each}
  </div>
  <p class="hint muted">
    Length, mass, temperature, volume, speed, area, data (KB = 1000 B, KiB = 1024 B) and durations. Time zones: city names, IANA zones (Europe/Paris), UTC+2,
    abbreviations (CET, PST…) — all daylight-saving aware. Works offline.
  </p>
</div>

<style>
  .page { height: 100%; overflow-y: auto; padding: 20px 24px; display: flex; flex-direction: column; gap: 10px; max-width: 620px; }
  h2 { margin: 0 0 4px; font-size: 16px; }
  h3 { margin: 10px 0 0; font-size: 11px; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  input { font-size: 15px; padding: 9px 12px; }
  .result {
    position: relative;
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 48px;
    padding: 8px 10px 8px 16px;
    background: var(--card);
    border-radius: 8px;
  }
  .result::before { content: ''; position: absolute; left: 0; top: 8px; bottom: 8px; width: 3px; border-radius: 2px; background: var(--green); }
  .result.none::before { background: var(--grey); }
  .value { flex: 1; font-size: 18px; font-weight: 600; font-variant-numeric: tabular-nums; }
  .copy { display: flex; align-items: center; gap: 6px; background: var(--card-sel); border: 1px solid var(--border); padding: 5px 12px; }
  .examples { display: flex; flex-wrap: wrap; gap: 6px; }
  .examples button { background: var(--card); border: 1px solid var(--border); padding: 4px 10px; color: var(--muted); }
  .examples button:hover { color: var(--text); }
  .hint { margin: 6px 0 0; font-size: 12px; line-height: 1.5; }
  .error { color: var(--red); font-size: 12px; }
</style>
