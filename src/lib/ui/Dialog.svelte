<script lang="ts">
  import { Dialog } from "bits-ui";
  import { X } from "@lucide/svelte";
  import type { Snippet } from "svelte";

  let {
    open = $bindable(false),
    title,
    width = "w-[480px]",
    children,
    footer,
    onclose,
    dismissable = true,
  }: {
    open?: boolean;
    title: string;
    width?: string;
    children?: Snippet;
    footer?: Snippet;
    onclose?: () => void;
    dismissable?: boolean;
  } = $props();
</script>

<Dialog.Root
  bind:open
  onOpenChange={(o) => {
    if (!o) onclose?.();
  }}
>
  <Dialog.Portal>
    <Dialog.Overlay class="anim-fade fixed inset-0 z-40 bg-black/45 backdrop-blur-[1px]" />
    <Dialog.Content
      interactOutsideBehavior={dismissable ? "close" : "ignore"}
      escapeKeydownBehavior={dismissable ? "close" : "ignore"}
      class="anim-pop fixed top-1/2 left-1/2 z-50 flex max-h-[calc(100vh-80px)] max-w-[calc(100vw-48px)] -translate-x-1/2 -translate-y-1/2 flex-col rounded-lg border border-line-strong bg-surface shadow-[var(--shadow)] outline-none {width}"
    >
      <div class="flex h-11 shrink-0 items-center justify-between border-b border-line pr-2 pl-4">
        <Dialog.Title class="text-[13px] font-semibold">{title}</Dialog.Title>
        {#if dismissable}
          <Dialog.Close class="inline-flex size-7 items-center justify-center rounded text-fg-3 hover:bg-surface-3 hover:text-fg" aria-label="Close">
            <X class="size-4" />
          </Dialog.Close>
        {/if}
      </div>
      <div class="min-h-0 flex-1 overflow-y-auto p-4">
        {@render children?.()}
      </div>
      {#if footer}
        <div class="flex shrink-0 items-center justify-end gap-2 border-t border-line px-4 py-3">
          {@render footer()}
        </div>
      {/if}
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
