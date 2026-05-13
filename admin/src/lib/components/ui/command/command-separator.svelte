<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { HTMLAttributes } from "svelte/elements";

	let {
		ref = $bindable(null),
		class: className,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> = $props();
</script>

<!--
	Command.Separator
	Visual divider between groups or sections.
-->
<div
	bind:this={ref}
	data-slot="command-separator"
	role="separator"
	class={cn("-mx-1 h-px bg-border", className)}
	{...restProps}
></div>
