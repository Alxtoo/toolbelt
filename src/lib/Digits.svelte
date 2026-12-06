<script lang="ts">
  // Countdown text whose changed characters slide in: a character re-mounts (and animates) only when it changes.
  let { text }: { text: string } = $props();
</script>

{#each [...text] as c, i (`${i}:${c}`)}<span class="digit">{c}</span>{/each}
