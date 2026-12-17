<script lang="ts" module>
  import type { Component } from "svelte";
  export type MenuItem =
    | { label: string; icon?: Component<any>; onSelect: () => void; danger?: boolean; disabled?: boolean }
    | "separator";
</script>

<script lang="ts">
  import { DropdownMenu } from "bits-ui";
  import type { Snippet } from "svelte";

  let { items, trigger, align = "end" }: { items: MenuItem[]; trigger: Snippet<[Record<string, unknown>]>; align?: "start" | "end" } = $props();
</script>

<DropdownMenu.Root>
  <DropdownMenu.Trigger>
    {#snippet child({ props })}
      {@render trigger(props)}
    {/snippet}
  </DropdownMenu.Trigger>
  <DropdownMenu.Portal>
    <DropdownMenu.Content
      {align}
      sideOffset={4}
      class="anim-pop z-50 min-w-[180px] rounded-md border border-line-strong bg-surface p-1 shadow-[var(--shadow)] outline-none"
    >
      {#each items as item, i (i)}
        {#if item === "separator"}
          <DropdownMenu.Separator class="my-1 h-px bg-line" />
        {:else}
          <DropdownMenu.Item
            disabled={item.disabled}
            onSelect={item.onSelect}
            class="flex h-7 cursor-default items-center gap-2 rounded-sm px-2 text-[12.5px] outline-none data-[disabled]:opacity-40 data-[highlighted]:bg-surface-3 {item.danger
              ? 'text-err'
              : 'text-fg-2 data-[highlighted]:text-fg'}"
          >
            {#if item.icon}<item.icon class="size-3.5" />{/if}
            {item.label}
          </DropdownMenu.Item>
        {/if}
      {/each}
    </DropdownMenu.Content>
  </DropdownMenu.Portal>
</DropdownMenu.Root>
