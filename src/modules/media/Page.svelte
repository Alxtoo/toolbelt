<script lang="ts">
  import { onMount } from 'svelte';
  import Card from './Card.svelte';
  import { trackAll, type NowPlaying } from './types';

  // Every SMTC session (browser tabs, Spotify, …), the current one first; each has its own controls.
  let sessions = $state<NowPlaying[]>([]);
  onMount(() => trackAll((v) => (sessions = v)));
</script>

<div class="page">
  <h3 class="heading">Now playing</h3>
  {#each sessions as s, i (s.id)}
    {#if i === 1}<h3 class="heading others">Other players</h3>{/if}
    <Card big session={s} />
  {:else}
    <div class="empty muted">Nothing playing</div>
  {/each}
</div>

<style>
  .page { height: 100%; overflow-y: auto; padding: 16px 20px; display: flex; flex-direction: column; gap: 8px; max-width: 720px; }
  .others { margin-top: 8px; }
  .empty { padding: 12px 16px; }
</style>
