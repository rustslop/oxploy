<!--
  //! Maps to: dokploy/apps/dokploy/components/ui/command.tsx (CommandItem)

  Individual command entry for use within a CommandPalette or custom
  command menu layouts. Wraps the shadcn CommandItem primitive with
  a structured layout: icon + label + description + shortcut badge.

  Visual parity: matches Dokploy's CommandItem — same rounded-sm,
  same px-2 py-1.5 spacing, same aria-selected accent background,
  same icon sizing (size-4), same text-muted-foreground for description.
-->
<script lang="ts">
	import {
		CommandItem as UiCommandItem,
	} from "$lib/components/ui/command";
	import { cn } from "$lib/utils.js";

	// ── Types ────────────────────────────────────────────────────────────

	export interface CommandItemEntryProps {
		/** Display label. */
		label: string;
		/** Optional secondary text shown below the label. */
		description?: string;
		/** Optional icon component (e.g. a lucide icon). */
		icon?: typeof import("lucide-svelte").House;
		/** Optional keyboard shortcut text displayed on the right. */
		shortcut?: string;
		/** Whether this item is currently selected (keyboard highlight). */
		selected?: boolean;
		/** Whether this item is disabled. */
		disabled?: boolean;
		/** Additional CSS class. */
		class?: string;
		/** Called when the user clicks or presses Enter on this item. */
		onSelect?: () => void;
		/** Called when the mouse enters this item (for hover tracking). */
		onMouseEnter?: () => void;
	}

	// ── Props ────────────────────────────────────────────────────────────

	let {
		label,
		description,
		icon,
		shortcut,
		selected = false,
		disabled = false,
		class: className = "",
		onSelect,
		onMouseEnter,
	}: CommandItemEntryProps = $props();

	// ── Event handlers ───────────────────────────────────────────────────

	function handleClick() {
		if (!disabled) onSelect?.();
	}

	function handleMouseEnter() {
		if (!disabled) onMouseEnter?.();
	}
</script>

<!--
  Reusable command entry.
  Matches Dokploy: relative flex cursor-default items-center rounded-sm
  px-2 py-1.5 text-sm outline-none aria-selected:bg-accent
-->
<UiCommandItem
	{selected}
	{disabled}
	onclick={handleClick}
	onmouseenter={handleMouseEnter}
	class={cn("gap-2", className)}
>
	{#if icon}
		{@const Icon = icon}
		<Icon class="size-4 text-muted-foreground shrink-0" />
	{/if}

	<div class="flex flex-col gap-0.5 min-w-0 flex-1">
		<span class="truncate">{label}</span>
		{#if description}
			<span class="text-xs text-muted-foreground truncate">{description}</span>
		{/if}
	</div>

	{#if shortcut}
		<span class="ml-auto text-xs tracking-widest text-muted-foreground shrink-0">
			{shortcut}
		</span>
	{/if}
</UiCommandItem>
