<script lang="ts">
  // Toolbelt "card stack" mark (design/mark.svg); white/black follows currentColor, bar stays green.
  let { size = 16 }: { size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"
  stroke-linecap="round" aria-hidden="true">
  <rect x="3" y="12" width="18" height="8" rx="2" />
  <path d="M5 8h14M7 4h10" />
  <rect x="5" y="14" width="2" height="4" rx="1" fill="#3ccf8e" stroke="none" />
</svg>
