<script lang="ts">
	import { cn, type WithoutChildrenOrChild } from "$lib/utils.js";
	import { Check } from "lucide-svelte";
	import { Select as SelectPrimitive } from "bits-ui";
	import type { Snippet } from "svelte";

	interface SelectItemSnippetProps {
		selected: boolean;
		highlighted: boolean;
	}

	type Props = WithoutChildrenOrChild<SelectPrimitive.ItemProps> & {
		inset?: boolean;
		children?: Snippet<[SelectItemSnippetProps]>;
	};

	let {
		ref = $bindable(null),
		class: className,
		inset,
		children: childrenProp,
		...restProps
	}: Props = $props();
</script>

<SelectPrimitive.Item
	bind:ref
	data-slot="select-item"
	data-inset={inset}
	class={cn(
		"focus:bg-accent focus:text-accent-foreground data-[highlighted]:bg-accent data-[highlighted]:text-accent-foreground gap-2 rounded-md px-1.5 py-1 text-sm data-inset:pl-7 [&_svg:not([class*='size-'])]:size-4 group/select-item relative flex cursor-default items-center outline-hidden select-none pr-6 data-disabled:pointer-events-none data-disabled:opacity-50 data-[inset]:pl-8 [&_svg]:pointer-events-none [&_svg]:shrink-0",
		className
	)}
	{...restProps}
>
	{#snippet children(props: SelectItemSnippetProps)}
		<span class="absolute right-1.5 flex size-3.5 items-center justify-center pointer-events-none">
			{#if props.selected}
				<Check class="size-4" />
			{/if}
		</span>
		{@render childrenProp?.(props)}
	{/snippet}
</SelectPrimitive.Item>
