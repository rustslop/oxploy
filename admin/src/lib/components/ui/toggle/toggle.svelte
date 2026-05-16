<script lang="ts">
	import { Toggle as TogglePrimitive } from "bits-ui";
	import { cn, type WithoutChildrenOrChild } from "$lib/utils.js";
	import { toggleVariants, type ToggleVariant, type ToggleSize } from "./toggle-variants.js";
	import type { Snippet } from "svelte";

	export type ToggleProps = WithoutChildrenOrChild<TogglePrimitive.RootProps> & {
		variant?: ToggleVariant;
		size?: ToggleSize;
		children?: Snippet;
	};

	let {
		class: className,
		variant = "default",
		size = "default",
		ref = $bindable(null),
		pressed = $bindable(false),
		onPressedChange,
		disabled,
		children,
		...restProps
	}: ToggleProps = $props();
</script>

<TogglePrimitive.Root
	bind:ref
	data-slot="toggle"
	class={cn(toggleVariants({ variant, size }), className)}
	bind:pressed
	onPressedChange={onPressedChange}
	{disabled}
	{...restProps}
>
	{@render children?.()}
</TogglePrimitive.Root>
