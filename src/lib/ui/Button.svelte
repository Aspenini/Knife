<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLButtonAttributes } from "svelte/elements";
  import Spinner from "./Spinner.svelte";

  type Props = HTMLButtonAttributes & {
    variant?: "primary" | "secondary" | "ghost" | "danger" | "success";
    size?: "sm" | "md";
    loading?: boolean;
    children?: Snippet;
  };
  let { variant = "secondary", size = "md", loading = false, disabled, children, class: cls = "", ...rest }: Props = $props();

  const variants = {
    primary: "bg-accent text-accent-fg hover:brightness-110 border-transparent",
    secondary: "bg-surface-2 text-fg border-line hover:bg-surface-3 hover:border-line-strong",
    ghost: "bg-transparent text-fg-2 border-transparent hover:bg-surface-3 hover:text-fg",
    danger: "bg-transparent text-err border-line hover:bg-err/10 hover:border-err/40",
    success: "bg-ok/90 text-black border-transparent hover:bg-ok",
  };
  const sizes = { sm: "h-7 px-2.5 text-[12px] gap-1.5", md: "h-8 px-3 text-[12.5px] gap-2" };
</script>

<button
  {...rest}
  disabled={disabled || loading}
  class="inline-flex shrink-0 items-center justify-center rounded border font-medium whitespace-nowrap transition-[background,border-color,color,filter,opacity] duration-100 disabled:pointer-events-none disabled:opacity-45 [&_svg]:size-3.5 {variants[variant]} {sizes[size]} {cls}"
>
  {#if loading}<Spinner />{/if}
  {@render children?.()}
</button>
