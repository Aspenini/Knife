<script lang="ts">
  import type { HTMLInputAttributes } from "svelte/elements";
  type Props = HTMLInputAttributes & { value?: string | number | null; invalid?: boolean; el?: HTMLInputElement };
  let { value = $bindable(), invalid = false, class: cls = "", el = $bindable(), ...rest }: Props = $props();
</script>

<input
  bind:this={el}
  bind:value
  spellcheck="false"
  autocomplete="off"
  {...rest}
  class="h-8 w-full min-w-0 rounded border bg-surface-2 px-2.5 text-[12.5px] text-fg placeholder:text-fg-3 transition-colors duration-100 outline-none hover:border-line-strong focus:border-accent disabled:opacity-50 {invalid
    ? 'border-err/70'
    : 'border-line'} {cls}"
/>
