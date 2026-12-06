<script lang="ts">
  import Icon from '../../lib/Icon.svelte';
  import { load, save } from '../../lib/persist';
  import { convert, unitTable, zoneAliasTable } from './convert';

  const examples = ['10 km to mi', '72f in c', '5.5 kg to lb', '1.5 GB to MiB', '90 min to h', '14:30 paris to tokyo', '9am new york in london', 'now in tokyo'];

  let q = $state('');
  let now = $state(Date.now());
  let copied = $state(false);
  let error = $state('');
  let input = $state<HTMLInputElement>();
  const result = $derived(convert(q, now));
  // Reference: generated from the converter's own tables, so it can't drift from what parses.
  const table = unitTable();
  const zones = zoneAliasTable();
  let refOpen = $state(load('convert.ref', false));
  const fill = (ex: string) => ((q = ex), input?.focus());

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
      <button onclick={() => fill(ex)}>{ex}</button>
    {/each}
  </div>
  <details class="ref" bind:open={refOpen} ontoggle={() => save('convert.ref', refOpen)}>
    <summary><Icon name="book" /> Reference</summary>
    <h4>Syntax</h4>
    <ul class="syntax">
      <li><code>&lt;number&gt; &lt;unit&gt; to|in|into|as|= &lt;unit&gt;</code> <span class="muted">— case-insensitive; word units also take a plural s; <code>1,000</code> and <code>1_000</code> group digits</span></li>
      <li><code>&lt;time&gt; [&lt;zone&gt;] to|in|into &lt;zone&gt;</code> <span class="muted">— time is <code>14:30</code>, <code>9am</code>, <code>9:15pm</code>; no source zone = local</span></li>
      <li><code>now in &lt;zone&gt;</code>, <code>time in &lt;zone&gt;</code></li>
    </ul>
    <h4>Units</h4>
    {#each table as cat (cat.dim)}
      <div class="cat">
        <span class="name">{cat.name}</span>
        <span class="units">
          {#each cat.units as u (u.sym)}<span class="u"><b>{u.sym}</b>{#if u.aliases.length}<span class="muted">{u.aliases.join(', ')}</span>{/if}</span>{/each}
        </span>
        {#if cat.units.length > 1}
          {@const ex = `1 ${cat.units.at(-1)!.sym} to ${cat.units[0].sym}`}
          <button class="ex" title="Try it" onclick={() => fill(ex)}>{ex}</button>
        {/if}
      </div>
    {/each}
    <p class="muted note">Data: KB = 1000 B, KiB = 1024 B; bits are spelled out (<code>mbit</code>). Year = 365.25 days.</p>
    <h4>Time zones</h4>
    <ul class="syntax">
      <li>City names from the IANA database (<code>paris</code>, <code>new york</code>, <code>sao paulo</code>) and IANA ids (<code>Europe/Paris</code>)</li>
      <li><code>UTC+2</code>, <code>GMT-5:30</code> (fixed offsets), <code>local</code> / <code>here</code></li>
      <li>Abbreviations map to a daylight-saving-aware zone: <code>CET</code> in July is Paris summer time</li>
    </ul>
    <div class="zones">
      {#each zones as z (z.tz)}<span class="u"><b>{z.tz}</b><span class="muted">{z.aliases.join(', ')}</span></span>{/each}
    </div>
    <p class="muted note">Works offline; no currencies.</p>
  </details>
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
  .ref { background: var(--card); border-radius: 8px; padding: 6px 12px; margin-top: 6px; font-size: 12px; }
  .ref summary { display: flex; align-items: center; gap: 6px; cursor: pointer; color: var(--muted); padding: 4px 0; list-style: none; }
  .ref summary::-webkit-details-marker { display: none; }
  .ref summary:hover, .ref[open] summary { color: var(--text); }
  h4 { margin: 10px 0 4px; font-size: 10.5px; font-weight: 400; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .syntax { margin: 0; padding-left: 16px; line-height: 1.6; }
  code { font: 11.5px 'Cascadia Mono', Consolas, monospace; background: var(--bg); padding: 0 4px; border-radius: 4px; }
  .cat { display: grid; grid-template-columns: 82px 1fr auto; gap: 8px; align-items: start; padding: 5px 0; border-top: 1px solid var(--border); }
  .cat:first-of-type { border-top: 0; }
  .name { color: var(--muted); }
  .units, .zones { display: flex; flex-wrap: wrap; gap: 2px 12px; line-height: 1.5; }
  .u b { font-weight: 600; margin-right: 4px; }
  .ex { font-size: 11px; color: var(--muted); background: var(--bg); border: 1px solid var(--border); padding: 1px 8px; white-space: nowrap; }
  .ex:hover { color: var(--text); }
  .note { margin: 6px 0 2px; }
  .error { color: var(--red); font-size: 12px; }
</style>
