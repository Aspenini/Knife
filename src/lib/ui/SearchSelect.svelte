<script lang="ts">
  import { Popover } from "bits-ui";
  import { ChevronDown, Search } from "@lucide/svelte";
  import { tick } from "svelte";

  type Item = { value: string; label: string; hint?: string; dim?: boolean };
  let {
    value = $bindable(""),
    items,
    placeholder = "Select",
    loading = false,
    disabled = false,
    onchange,
  }: { value?: string; items: Item[]; placeholder?: string; loading?: boolean; disabled?: boolean; onchange?: (v: string) => void } =
    $props();

  let open = $state(false);
  let query = $state("");
  let input: HTMLInputElement | undefined = $state();
  let highlighted = $state(0);
  let list: HTMLDivElement | undefined = $state();

  const filtered = $derived(
    query.trim() ? items.filter((i) => i.label.toLowerCase().includes(query.trim().toLowerCase())) : items,
  );
  const shown = $derived(filtered.slice(0, 300));
  const current = $derived(items.find((i) => i.value === value));

  function pick(v: string) {
    value = v;
    onchange?.(v);
    open = false;
  }

  async function onOpen(o: boolean) {
    if (o) {
      query = "";
      highlighted = Math.max(0, items.findIndex((i) => i.value === value));
      await tick();
      input?.focus();
      list?.querySelector(`[data-index="${highlighted}"]`)?.scrollIntoView({ block: "center" });
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "ArrowDown") {
      highlighted = Math.min(shown.length - 1, highlighted + 1);
      e.preventDefault();
    } else if (e.key === "ArrowUp") {
      highlighted = Math.max(0, highlighted - 1);
      e.preventDefault();
    } else if (e.key === "Enter" && shown[highlighted]) {
      pick(shown[highlighted].value);
      e.preventDefault();
      return;
    } else return;
    tick().then(() => list?.querySelector(`[data-index="${highlighted}"]`)?.scrollIntoView({ block: "nearest" }));
  }
</script>

<Popover.Root bind:open onOpenChange={onOpen}>
  <Popover.Trigger
    {disabled}
    class="inline-flex h-8 w-full min-w-0 items-center justify-between gap-2 rounded border border-line bg-surface-2 px-2.5 text-left text-[12.5px] transition-colors duration-100 outline-none hover:border-line-strong focus-visible:border-accent disabled:opacity-50 data-[state=open]:border-accent"
  >
    <span class="truncate {current || value ? 'text-fg' : 'text-fg-3'}">{loading ? "Loading..." : (current?.label ?? (value || placeholder))}</span>
    <ChevronDown class="size-3.5 shrink-0 text-fg-3" />
  </Popover.Trigger>
  <Popover.Portal>
    <Popover.Content
      sideOffset={4}
      align="start"
      class="anim-pop z-50 w-[var(--bits-popover-anchor-width)] min-w-[220px] rounded-md border border-line-strong bg-surface shadow-[var(--shadow)] outline-none"
    >
      <div class="flex h-9 items-center gap-2 border-b border-line px-2.5">
        <Search class="size-3.5 text-fg-3" />
        <input
          bind:this={input}
          bind:value={query}
          oninput={() => (highlighted = 0)}
          onkeydown={onKey}
          placeholder="Filter"
          spellcheck="false"
          class="h-full flex-1 bg-transparent text-[12.5px] outline-none placeholder:text-fg-3"
        />
      </div>
      <div bind:this={list} class="max-h-[280px] overflow-y-auto p-1">
        {#each shown as item, i (item.value)}
          <button
            data-index={i}
            onclick={() => pick(item.value)}
            onmousemove={() => (highlighted = i)}
            class="flex h-7 w-full items-center gap-2 rounded-sm px-2 text-left text-[12.5px] {i === highlighted
              ? 'bg-surface-3 text-fg'
              : item.dim
                ? 'text-fg-3'
                : 'text-fg-2'} {item.value === value ? 'font-medium text-fg' : ''}"
          >
            <span class="flex-1 truncate">{item.label}</span>
            {#if item.hint}<span class="text-[11px] text-fg-3">{item.hint}</span>{/if}
          </button>
        {:else}
          <div class="px-2 py-3 text-center text-[12px] text-fg-3">No matches</div>
        {/each}
      </div>
    </Popover.Content>
  </Popover.Portal>
</Popover.Root>
