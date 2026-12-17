<script lang="ts">
  import { Select } from "bits-ui";
  import { ChevronDown, Check } from "@lucide/svelte";

  type Item = { value: string; label: string; hint?: string };
  let {
    value = $bindable(""),
    items,
    placeholder = "Select",
    disabled = false,
    class: cls = "",
    onchange,
  }: {
    value?: string;
    items: Item[];
    placeholder?: string;
    disabled?: boolean;
    class?: string;
    onchange?: (v: string) => void;
  } = $props();

  const current = $derived(items.find((i) => i.value === value));
</script>

<Select.Root type="single" bind:value {items} {disabled} onValueChange={(v) => onchange?.(v)}>
  <Select.Trigger
    class="inline-flex h-8 w-full min-w-0 items-center justify-between gap-2 rounded border border-line bg-surface-2 px-2.5 text-left text-[12.5px] transition-colors duration-100 outline-none hover:border-line-strong focus-visible:border-accent disabled:opacity-50 data-[state=open]:border-accent {cls}"
  >
    <span class="truncate {current ? 'text-fg' : 'text-fg-3'}">{current?.label ?? (value || placeholder)}</span>
    <ChevronDown class="size-3.5 shrink-0 text-fg-3" />
  </Select.Trigger>
  <Select.Portal>
    <Select.Content
      sideOffset={4}
      class="anim-pop z-50 max-h-[320px] min-w-[var(--bits-select-anchor-width)] overflow-hidden rounded-md border border-line-strong bg-surface p-1 shadow-[var(--shadow)]"
    >
      <Select.Viewport>
        {#each items as item (item.value)}
          <Select.Item
            value={item.value}
            label={item.label}
            class="flex h-7 cursor-default items-center gap-2 rounded-sm px-2 text-[12.5px] text-fg-2 outline-none data-[highlighted]:bg-surface-3 data-[highlighted]:text-fg"
          >
            {#snippet children({ selected })}
              <span class="flex-1 truncate {selected ? 'text-fg' : ''}">{item.label}</span>
              {#if item.hint}<span class="text-[11px] text-fg-3">{item.hint}</span>{/if}
              <Check class="size-3.5 {selected ? 'text-accent' : 'invisible'}" />
            {/snippet}
          </Select.Item>
        {/each}
      </Select.Viewport>
    </Select.Content>
  </Select.Portal>
</Select.Root>
