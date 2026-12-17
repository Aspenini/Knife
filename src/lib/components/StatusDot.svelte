<script lang="ts">
  import type { Status } from "../types";
  let { status = "stopped", class: cls = "" }: { status?: Status; class?: string } = $props();
  const color = $derived(
    {
      stopped: "bg-fg-3/50",
      starting: "bg-warn pulse",
      running: "bg-ok",
      stopping: "bg-warn pulse",
      crashed: "bg-err",
    }[status],
  );
</script>

<span class="inline-block size-[7px] shrink-0 rounded-full {color} {cls}"></span>
