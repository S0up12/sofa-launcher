<script lang="ts">
  let { size = "1em" }: { size?: string } = $props();
</script>

<svg viewBox="0 0 64 64" width={size} height={size} fill="currentColor" stroke="currentColor" aria-hidden="true" focusable="false">
  <rect x="19.5" y="18" width="25" height="7.5" rx="3.75" stroke="none" />
  <path d="M14 28v5.5q0 14.5 18 14.5t18-14.5V28" fill="none" stroke-width="6.5" stroke-linecap="round" stroke-linejoin="round" />
</svg>
