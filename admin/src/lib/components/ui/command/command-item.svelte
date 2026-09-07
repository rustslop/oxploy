<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { HTMLAttributes } from "svelte/elements";

	let {
		ref = $bindable(null),
		class: className,
		disabled = false,
		selected = false,
		onclick,
		onkeydown,
		onmouseenter,
		value,
		children,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> & {
		disabled?: boolean;
		selected?: boolean;
		value?: string;
		onselect?: () => void;
		children?: import("svelte").Snippet;
	} = $props();

	type NarrowedEvent<T extends Event> = T & { currentTarget: EventTarget & HTMLDivElement };

	function handleClick() {
		if (!disabled) {
			onclick?.(new MouseEvent("click") as NarrowedEvent<MouseEvent>);
		}
	}

	function handleKeydown(e: KeyboardEvent) {
		if (!disabled) {
			onkeydown?.(e as NarrowedEvent<KeyboardEvent>);
		}
	}

	function handleMouseEnter() {
		if (!disabled) {
			onmouseenter?.(new MouseEvent("mouseenter") as NarrowedEvent<MouseEvent>);
		}
	}
</script>

<!--
	Command.Item
	A single selectable item in the command list. Supports keyboard
	navigation via `selected` state and click handling.
-->
<div
	bind:this={ref}
	data-slot="command-item"
	data-disabled={disabled ? true : undefined}
	data-selected={selected ? true : undefined}
	role="option"
	aria-selected={selected}
	aria-disabled={disabled}
	tabindex={selected ? 0 : -1}
	class={cn(
		"relative flex cursor-default gap-2 select-none items-center rounded-sm px-2 py-1.5 text-sm outline-none data-[disabled=true]:pointer-events-none data-[selected=true]:bg-accent data-[selected=true]:text-accent-foreground data-[disabled=true]:opacity-50",
		className,
	)}
	onclick={handleClick}
	onkeydown={handleKeydown}
	onmouseenter={handleMouseEnter}
	{...restProps}
>
	{@render children?.()}
</div>
