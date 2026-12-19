<script lang="ts">
  import { Popover } from "bits-ui";
  import { Copy, ChevronDown, RefreshCw, Globe, Radar, CircleCheck, CircleX } from "@lucide/svelte";
  import { app } from "../state.svelte";
  import { api, errorText } from "../api";
  import type { Overview, PortCheck } from "../types";
  import Button from "../ui/Button.svelte";
  import Spinner from "../ui/Spinner.svelte";

  let { overview, running, pumpkin = false }: { overview: Overview; running: boolean; pumpkin?: boolean } = $props();

  const port = $derived(overview.port ?? 25565);
  const enabled = $derived(!!app.settings?.publicAddress);
  let publicIp = $state<string | null>(null);
  let looking = $state(false);
  let error = $state<string | null>(null);

  const publicAddress = $derived(enabled && publicIp ? `${publicIp}:${port}` : null);
  // In the header: the address to give players, best first.
  const shown = $derived(publicAddress ?? overview.lanAddress ?? overview.address);
  const lanIp = $derived(overview.lanAddress?.split(":")[0] ?? null);

  async function lookup(refresh = false) {
    looking = true;
    error = null;
    try {
      publicIp = await api.publicIp(refresh);
    } catch (e) {
      error = errorText(e);
    } finally {
      looking = false;
    }
  }

  $effect(() => {
    if (enabled && !publicIp && !looking && !error) lookup();
  });

  // Port-forward test, per server.
  let check = $state<PortCheck | null>(null);
  let checking = $state(false);
  let checkError = $state<string | null>(null);
  $effect(() => {
    void overview.id;
    void port;
    check = null;
    checkError = null;
  });
  const windows = navigator.userAgent.includes("Windows");

  async function testPort() {
    checking = true;
    checkError = null;
    check = null;
    try {
      check = await api.checkPortForward(overview.id);
    } catch (e) {
      checkError = errorText(e);
    } finally {
      checking = false;
    }
  }

  async function turnOn() {
    if (!app.settings) return;
    try {
      await app.saveSettings({ ...app.settings, publicAddress: true });
    } catch (e) {
      app.fail(e);
    }
  }

  function copy(text: string) {
    navigator.clipboard.writeText(text);
    app.toast("info", `Copied ${text}`);
  }
</script>

{#snippet line(label: string, value: string, help?: string)}
  <div class="px-3 py-2">
    <div class="flex items-center gap-2">
      <span class="w-[92px] shrink-0 text-[11.5px] text-fg-3">{label}</span>
      <span class="selectable min-w-0 flex-1 truncate font-mono text-[12px] text-fg">{value}</span>
      <button class="shrink-0 rounded p-1 text-fg-3 hover:bg-surface-3 hover:text-fg" aria-label="Copy {value}" title="Copy" onclick={() => copy(value)}>
        <Copy class="size-3.5" />
      </button>
    </div>
    {#if help}<div class="mt-0.5 pl-[100px] text-[11px] leading-snug text-fg-3">{help}</div>{/if}
  </div>
{/snippet}

<Popover.Root>
  <Popover.Trigger class="group inline-flex items-center gap-1 hover:text-fg" title="Addresses to join">
    {shown}<ChevronDown class="size-3 opacity-60 group-hover:opacity-100" />
  </Popover.Trigger>
  <Popover.Portal>
    <Popover.Content
      sideOffset={6}
      align="start"
      class="anim-pop z-50 w-[400px] rounded-md border border-line-strong bg-surface py-1 shadow-[var(--shadow)] outline-none"
    >
      {@render line("This computer", overview.address)}
      {#if overview.lanAddress}
        {@render line("Local network", overview.lanAddress, "For players on the same Wi-Fi or network.")}
      {/if}
      <div class="my-1 h-px bg-line"></div>
      {#if publicAddress}
        {@render line(
          "Internet",
          publicAddress,
          `For everyone else. Forward TCP port ${port} on your router${lanIp ? ` to ${lanIp}` : ""} first.`,
        )}
        <div class="flex justify-end px-3 pb-1">
          <button class="inline-flex items-center gap-1 text-[11px] text-fg-3 hover:text-fg" onclick={() => lookup(true)} disabled={looking}>
            {#if looking}<Spinner class="size-3" />{:else}<RefreshCw class="size-3" />{/if} Check again
          </button>
        </div>
      {:else if enabled}
        <div class="flex items-center gap-2 px-3 py-2 text-[11.5px] text-fg-3">
          <span class="w-[92px] shrink-0">Internet</span>
          {#if looking}
            <Spinner class="size-3.5" /> Looking up your public address
          {:else if error}
            <span class="min-w-0 flex-1 text-err">{error}</span>
            <Button size="sm" onclick={() => lookup(true)}>Retry</Button>
          {/if}
        </div>
      {:else}
        <div class="px-3 py-2">
          <div class="flex items-center gap-2">
            <span class="w-[92px] shrink-0 text-[11.5px] text-fg-3">Internet</span>
            <Button size="sm" onclick={turnOn}><Globe /> Show public address</Button>
          </div>
          <div class="mt-1 pl-[100px] text-[11px] leading-snug text-fg-3">
            Knife asks a public IP service (ipify) for it. You can turn this off in Settings.
          </div>
        </div>
      {/if}
      <div class="my-1 h-px bg-line"></div>
      <div class="px-3 py-2">
        <div class="flex items-center gap-2">
          <span class="w-[92px] shrink-0 text-[11.5px] text-fg-3">Port forward</span>
          <Button size="sm" onclick={testPort} loading={checking} disabled={!running || checking}>
            {#if !checking}<Radar />{/if} Test from the internet
          </Button>
        </div>
        <div class="mt-1 pl-[100px] text-[11px] leading-snug text-fg-3">
          {#if !running}
            Start the server first: the test needs it listening on port {port}.
          {:else if !check && !checkError}
            Asks ifconfig.co to connect to port {port} on your public address.
          {/if}
        </div>
        {#if checkError}
          <div class="mt-1 pl-[100px] text-[11.5px] text-err">{checkError}</div>
        {:else if check?.reachable}
          <div class="mt-1.5 ml-[100px] flex gap-1.5 rounded border border-ok/30 bg-ok/[0.07] px-2 py-1.5 text-[11.5px] text-fg-2">
            <CircleCheck class="mt-px size-3.5 shrink-0 text-ok" />
            <span>Port {check.port} is open. Players anywhere can join at <span class="selectable font-mono text-fg">{check.ip}:{check.port}</span>.</span>
          </div>
        {:else if check}
          <div class="mt-1.5 ml-[100px] rounded border border-err/30 bg-err/[0.07] px-2 py-1.5 text-[11.5px] text-fg-2">
            <div class="flex gap-1.5">
              <CircleX class="mt-px size-3.5 shrink-0 text-err" />
              <span>Port {check.port} can't be reached from the internet at {check.ip}. Check:</span>
            </div>
            <ul class="mt-1 list-disc space-y-0.5 pl-6 text-fg-3">
              <li>Your router forwards TCP port {check.port}{lanIp ? ` to ${lanIp}` : " to this computer"}.</li>
              {#if windows}
                <li>Windows Firewall allows {pumpkin ? "Pumpkin" : "Java"} on public and private networks.</li>
              {/if}
              <li>
                Your router's own internet address is {check.ip}. If it shows a different one, your provider shares addresses (CGNAT) and forwarding
                can't work; ask them for a public IP.
              </li>
            </ul>
          </div>
        {/if}
      </div>
    </Popover.Content>
  </Popover.Portal>
</Popover.Root>
