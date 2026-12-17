<script lang="ts">
  import { Switch } from "bits-ui";
  let {
    checked = $bindable(false),
    disabled = false,
    label,
    onchange,
  }: { checked?: boolean; disabled?: boolean; label?: string; onchange?: (v: boolean) => void } = $props();
</script>

<Switch.Root
  bind:checked
  {disabled}
  aria-label={label}
  onCheckedChange={(v) => onchange?.(v)}
  class="peer inline-flex h-[18px] w-8 shrink-0 cursor-default items-center rounded-full border border-line-strong bg-surface-3 p-[2px] transition-colors duration-150 disabled:opacity-45 data-[state=checked]:border-accent data-[state=checked]:bg-accent"
>
  <Switch.Thumb
    class="pointer-events-none block size-3 rounded-full bg-fg-2 shadow transition-transform duration-150 data-[state=checked]:translate-x-[14px] data-[state=checked]:bg-accent-fg"
  />
</Switch.Root>
