<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import { ChevronDown } from "lucide-svelte";
	import { Select as SelectPrimitive } from "bits-ui";

	type Props = WithElementRef<
		SelectPrimitive.TriggerProps & {
			placeholder?: string;
		}
	>;

	let {
		ref = $bindable(null),
		class: className,
		placeholder,
		children,
		...restProps
	}: Props = $props();
</script>

<SelectPrimitive.Trigger
	bind:ref
	data-slot="select-trigger"
	class={cn(
		"dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40 aria-invalid:border-destructive dark:aria-invalid:border-destructive/50 disabled:bg-input/50 dark:disabled:bg-input/80 flex h-8 w-full items-center justify-between gap-1.5 rounded-lg border bg-transparent px-2.5 py-1 text-sm whitespace-nowrap shadow-xs transition-colors placeholder:text-muted-foreground focus-visible:ring-3 focus-visible:outline-none disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50 *:[svg]:pointer-events-none *:[svg]:shrink-0 *:[svg:not([class*='size-'])]:size-4 [&>span]:truncate",
		className
	)}
	{...restProps}
>
	{#if children}
		{@render children()}
	{:else}
		<SelectPrimitive.Value {placeholder} />
	{/if}
	<ChevronDown class="size-4 opacity-50" />
</SelectPrimitive.Trigger>
