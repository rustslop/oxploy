<script lang="ts">
	import { Accordion as AccordionPrimitive } from "bits-ui";
	import { cn, type WithoutChildrenOrChild } from "$lib/utils.js";
	import type { Snippet } from "svelte";

	let {
		ref = $bindable(null),
		class: className,
		children,
		...restProps
	}: WithoutChildrenOrChild<AccordionPrimitive.ContentProps> & {
		children: Snippet;
	} = $props();
</script>

<AccordionPrimitive.Content
	bind:ref
	data-slot="accordion-content"
	class={cn(
		"data-open:animate-accordion-down data-closed:animate-accordion-up overflow-hidden text-sm",
		className
	)}
	{...restProps}
>
	<div class="pt-0 pb-3">
		{@render children?.()}
	</div>
</AccordionPrimitive.Content>
