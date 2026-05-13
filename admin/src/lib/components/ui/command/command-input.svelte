<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { HTMLInputAttributes } from "svelte/elements";
	import Search from "@lucide/svelte/icons/search";

	let {
		ref = $bindable(null),
		class: className,
		value = $bindable(""),
		placeholder = "Type a command or search...",
		oninput,
		...restProps
	}: WithElementRef<HTMLInputAttributes> & {
		value?: string;
		placeholder?: string;
	} = $props();

	function handleInput(e: Event) {
		const target = e.target as HTMLInputElement;
		value = target.value;
		oninput?.(e as KeyboardEvent & { currentTarget: HTMLInputElement; target: HTMLInputElement });
	}
</script>

<!--
	Command.Input
	Search input with a search icon. Binds to the `value` prop so the
	parent can react to filter changes.
-->
<div class="flex items-center border-b px-3" data-slot="command-input-wrapper">
	<Search class="mr-2 size-4 shrink-0 opacity-50" />
	<input
		bind:this={ref}
		data-slot="command-input"
		type="text"
		{value}
		{placeholder}
		class={cn(
			"flex h-12 w-full rounded-md bg-transparent py-3 text-sm outline-none placeholder:text-muted-foreground disabled:cursor-not-allowed disabled:opacity-50",
			className,
		)}
		oninput={handleInput}
		{...restProps}
	/>
</div>
