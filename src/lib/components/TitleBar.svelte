<script lang="ts">
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { Minus, Square, X, Copy } from "@lucide/svelte";
  import { app } from "../state.svelte";
  import { onMount } from "svelte";

  const win = getCurrentWindow();
  let maximized = $state(false);
  const mac = $derived(app.info?.platform === "macos");

  onMount(() => {
    win.isMaximized().then((m) => (maximized = m));
    const un = win.onResized(async () => (maximized = await win.isMaximized()));
    return () => {
      un.then((f) => f());
    };
  });
</script>

<header data-tauri-drag-region class="relative z-30 flex h-9 shrink-0 items-center border-b border-line bg-bg select-none">
  <div data-tauri-drag-region class="flex h-full items-center gap-2 {mac ? 'pl-[78px]' : 'pl-3.5'}">
    <svg viewBox="0 0 1024 1024" class="pointer-events-none size-[15px]" aria-hidden="true">
      <path d="M300 724 L708 236 C742 198 790 214 772 262 L452 772 Z" fill="currentColor" class="text-fg" />
      <path d="M300 724 L452 772 L392 838 L238 790 Z" fill="var(--accent)" />
    </svg>
    <span data-tauri-drag-region class="text-[12px] font-semibold tracking-wide text-fg-2">Knife</span>
  </div>
  <div data-tauri-drag-region class="h-full flex-1"></div>
  {#if !mac}
    <div class="flex h-full">
      <button class="inline-flex h-full w-11 items-center justify-center text-fg-3 hover:bg-surface-3 hover:text-fg" aria-label="Minimize" onclick={() => win.minimize()}>
        <Minus class="size-3.5" />
      </button>
      <button class="inline-flex h-full w-11 items-center justify-center text-fg-3 hover:bg-surface-3 hover:text-fg" aria-label="Maximize" onclick={() => win.toggleMaximize()}>
        {#if maximized}<Copy class="size-3 -scale-x-100" />{:else}<Square class="size-3" />{/if}
      </button>
      <button class="inline-flex h-full w-11 items-center justify-center text-fg-3 hover:bg-[#e81123] hover:text-white" aria-label="Close" onclick={() => win.close()}>
        <X class="size-4" />
      </button>
    </div>
  {/if}
</header>
