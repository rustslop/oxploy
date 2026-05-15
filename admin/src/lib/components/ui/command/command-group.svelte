<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { HTMLAttributes } from "svelte/elements";

	let {
		ref = $bindable(null),
		class: className,
		heading,
		children,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> & {
		heading?: string;
		children?: import("svelte").Snippet;
	} = $props();
</script>

<!--
	Command.Group
	Groups related items under an optional heading.
-->
<div
	bind:this={ref}
	data-slot="command-group"
	class={cn("overflow-hidden", className)}
	{...restProps}
>
	{#if heading}
		<div class="px-2 py-1.5 text-xs font-medium text-muted-foreground" data-slot="command-group-heading">
			{heading}
		</div>
	{/if}
	{@render children?.()}
</div>
