<script lang="ts">
	import { Progress as ProgressPrimitive } from "bits-ui";
	import { cn, type WithoutChildrenOrChild } from "$lib/utils.js";

	let {
		ref = $bindable(null),
		class: className,
		value = 0,
		max = 100,
		...restProps
	}: WithoutChildrenOrChild<ProgressPrimitive.RootProps> = $props();
</script>

<ProgressPrimitive.Root
	bind:ref
	data-slot="progress"
		class={cn("relative h-2 w-full overflow-hidden rounded-full bg-primary/20", className)}
	{value}
	{max}
	{...restProps}
>
	{#snippet child({ props })}
		<div
			data-slot="progress-indicator"
			class={cn("bg-primary h-full w-full flex-1 transition-all", className)}
			style="transform: translateX(-{max - (value ?? 0)}%)"
			{...props}
		></div>
	{/snippet}
</ProgressPrimitive.Root>
