<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLButtonAttributes } from "svelte/elements";

  type Props = HTMLButtonAttributes & { label: string; size?: "sm" | "md"; active?: boolean; children?: Snippet };
  let { label, size = "md", active = false, children, class: cls = "", ...rest }: Props = $props();
</script>

<button
  {...rest}
  aria-label={label}
  title={label}
  class="inline-flex shrink-0 items-center justify-center rounded text-fg-3 transition-colors duration-100 hover:bg-surface-3 hover:text-fg disabled:pointer-events-none disabled:opacity-40 {size === 'sm'
    ? 'size-6 [&_svg]:size-3.5'
    : 'size-7 [&_svg]:size-4'} {active ? 'bg-surface-3 text-fg' : ''} {cls}"
>
  {@render children?.()}
</button>
