<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { HTMLAttributes } from "svelte/elements";

	let {
		ref = $bindable(null),
		class: className,
		children,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> & {
		children?: import("svelte").Snippet;
	} = $props();
</script>

<!--
	Command.Empty
	Shown when the search query has no matching results.
-->
<div
	bind:this={ref}
	data-slot="command-empty"
	class={cn("py-6 text-center text-sm", className)}
	{...restProps}
>
	{#if children}
		{@render children?.()}
	{:else}
		No results found.
	{/if}
</div>
