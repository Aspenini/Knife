<script lang="ts">
  let { class: cls = "size-3.5" }: { class?: string } = $props();
</script>

<svg class="animate-spin {cls}" viewBox="0 0 16 16" fill="none" aria-hidden="true">
  <circle cx="8" cy="8" r="6.5" stroke="currentColor" stroke-opacity="0.2" stroke-width="2" />
  <path d="M14.5 8A6.5 6.5 0 0 0 8 1.5" stroke="currentColor" stroke-width="2" stroke-linecap="round" />
</svg>
