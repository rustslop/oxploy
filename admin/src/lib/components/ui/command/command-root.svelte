<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { HTMLAttributes } from "svelte/elements";

	let {
		ref = $bindable(null),
		class: className,
		value = $bindable(""),
		children,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> & {
			value?: string;
			children?: import("svelte").Snippet<[{ value: string }]>;
	} = $props();
</script>

<!--
	Command.Root
	A container for the command menu. Provides the search value context
	and exposes it as a bindable `value` prop.
-->
<div
	bind:this={ref}
	data-slot="command"
	class={cn(
		"flex h-full w-full flex-col overflow-hidden rounded-md bg-popover text-popover-foreground",
		className,
	)}
	{...restProps}
>
	{@render children?.({ value })}
</div>
