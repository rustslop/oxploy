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
	Command.List
	Scrollable container for command groups and items.
-->
<div
	bind:this={ref}
	data-slot="command-list"
	class={cn(
		"max-h-[300px] overflow-y-auto overflow-x-hidden p-1",
		className,
	)}
	{...restProps}
>
	{@render children?.()}
</div>
