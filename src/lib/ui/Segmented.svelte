<script lang="ts" generics="V extends string">
  let {
    value = $bindable(),
    items,
    onchange,
    size = "md",
  }: { value: V; items: { value: V; label: string }[]; onchange?: (v: V) => void; size?: "sm" | "md" } = $props();
</script>

<div class="inline-flex shrink-0 rounded border border-line bg-surface-2 p-0.5" role="tablist">
  {#each items as item (item.value)}
    <button
      role="tab"
      aria-selected={value === item.value}
      onclick={() => {
        value = item.value;
        onchange?.(item.value);
      }}
      class="rounded-sm px-2.5 font-medium transition-colors duration-100 {size === 'sm' ? 'h-6 text-[11.5px]' : 'h-7 text-[12px]'} {value ===
      item.value
        ? 'bg-surface-3 text-fg shadow-[0_0_0_1px_var(--border-strong)]'
        : 'text-fg-3 hover:text-fg-2'}">{item.label}</button
    >
  {/each}
</div>
