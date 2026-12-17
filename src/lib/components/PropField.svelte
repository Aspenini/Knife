<script lang="ts">
  import { Eye, EyeOff } from "@lucide/svelte";
  import type { Field } from "../types";
  import Row from "../ui/Row.svelte";
  import Input from "../ui/Input.svelte";
  import Switch from "../ui/Switch.svelte";
  import Select from "../ui/Select.svelte";
  import IconButton from "../ui/IconButton.svelte";

  let { field, value = $bindable(), error = null }: { field: Field; value: string; error?: string | null } = $props();

  let reveal = $state(false);
  let wide = $derived(field.type === "text" && (field.key === "motd" || field.key.startsWith("resource-pack")));

  const choiceItems = $derived.by(() => {
    if (field.type !== "choice") return [];
    const items = [...field.options];
    // Old servers store some values numerically, or plugins may set custom ones; keep them visible.
    if (value && !items.some((o) => o.value === value)) items.push({ value, label: value });
    return items;
  });

  function intInvalid(): boolean {
    if (field.type !== "int") return false;
    if (!/^-?\d+$/.test(value.trim())) return true;
    const n = Number(value);
    return n < field.min || n > field.max;
  }
</script>

<Row label={field.label} help={error ?? field.help} stacked={wide}>
  {#if field.type === "bool"}
    <Switch checked={value === "true"} label={field.label} onchange={(v) => (value = v ? "true" : "false")} />
  {:else if field.type === "int"}
    <Input type="text" inputmode="numeric" bind:value class="w-[120px] text-right tabular-nums" invalid={intInvalid() || !!error} />
  {:else if field.type === "choice"}
    <Select bind:value items={choiceItems} />
  {:else if field.type === "secret"}
    <div class="flex w-full items-center gap-1">
      <Input type={reveal ? "text" : "password"} bind:value invalid={!!error} />
      <IconButton label={reveal ? "Hide" : "Show"} onclick={() => (reveal = !reveal)}>
        {#if reveal}<EyeOff />{:else}<Eye />{/if}
      </IconButton>
    </div>
  {:else}
    <Input bind:value invalid={!!error} placeholder={field.default || ""} maxlength={field.type === "text" && field.maxLen ? field.maxLen : undefined} />
  {/if}
</Row>
