<script lang="ts">
  import type { ServerKind } from "../types";
  let { kind, class: cls = "size-7" }: { kind: ServerKind; class?: string } = $props();
  // Monogram tiles in restrained per-type tints (no third-party logos).
  const map: Record<ServerKind, [string, string]> = {
    vanilla: ["V", "#6b9b5a"],
    paper: ["P", "#e0e0e6"],
    purpur: ["Pu", "#a77bd6"],
    spigot: ["S", "#e5a03b"],
    fabric: ["Fa", "#c8b48a"],
    forge: ["Fo", "#8592a6"],
    neoforge: ["N", "#d9783b"],
    pumpkin: ["Pk", "#f08a24"],
    velocity: ["Ve", "#4fb3d9"],
    waterfall: ["W", "#4f84d9"],
    bungeecord: ["B", "#d9b74f"],
  };
  const [label, color] = $derived(map[kind]);
</script>

<span
  class="inline-flex shrink-0 items-center justify-center rounded-[4px] border text-[10.5px] font-bold tracking-tight {cls}"
  style="color: {color}; border-color: color-mix(in srgb, {color} 30%, transparent); background: color-mix(in srgb, {color} 10%, transparent)"
>{label}</span>
