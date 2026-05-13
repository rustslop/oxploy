<script lang="ts">
	import { cn } from "$lib/utils.js";

	let {
		ref = $bindable(null),
		class: className,
		open = $bindable(false),
		children,
		onOpenChange,
		...restProps
	}: {
		ref?: HTMLElement | null;
		class?: string;
		open?: boolean;
		children?: import("svelte").Snippet;
		onOpenChange?: (value: boolean) => void;
		[key: string]: unknown;
	} = $props();

	function handleOpenChange(next: boolean) {
		open = next;
		onOpenChange?.(next);
	}

	function handleOverlayClick(e: MouseEvent) {
		if (e.target === e.currentTarget) {
			handleOpenChange(false);
		}
	}

	function handleKeydown(e: KeyboardEvent) {
		if (e.key === "Escape") {
			e.preventDefault();
			handleOpenChange(false);
		}
	}
</script>

{#if open}
	<!--
		Command.Dialog
		Modal overlay + centered dialog wrapper for the command palette.
		Handles Escape to close and click-outside to close.
	-->
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div
		data-slot="command-dialog-overlay"
		class="fixed inset-0 z-50 bg-black/80"
		onclick={handleOverlayClick}
		onkeydown={handleKeydown}
	>
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div
			bind:this={ref}
			data-slot="command-dialog"
			role="dialog"
			aria-modal="true"
			class={cn(
				"fixed left-[50%] top-[50%] z-50 w-full max-w-lg translate-x-[-50%] translate-y-[-50%] overflow-hidden rounded-lg border bg-popover text-popover-foreground shadow-lg",
				"data-open:animate-in data-closed:animate-out data-closed:fade-out-0 data-open:fade-in-0 data-closed:zoom-out-95 data-open:zoom-in-95 duration-200",
				className,
			)}
			onkeydown={handleKeydown}
			{...restProps}
		>
			{@render children?.()}
		</div>
	</div>
{/if}
