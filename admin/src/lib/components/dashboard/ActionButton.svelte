<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (Button pattern)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/projects/show.tsx (Button with PlusIcon pattern)
  //!
  //! Reusable action button with icon + label, matching Dokploy's button patterns exactly.
  //! Visual parity: matches Dokploy's Button usage —
  //!   same shadcn Button component, same icon sizing "size-4", same gap layout,
  //!   same variant mapping (secondary for default actions, default/primary for CTA).
  //! Used as building block for QuickActions and standalone action triggers.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import type { Snippet } from "svelte";
	import type { Component } from "svelte";

	// -- Types ----------------------------------------------------------------

	export interface ActionButtonProps {
		/** Icon component to display before the label */
		icon?: Component;
		/** Button label text */
		label: string;
		/** Button variant (maps to shadcn-svelte button variant) */
		variant?: "default" | "secondary" | "outline" | "ghost" | "destructive" | "link";
		/** Button size (maps to shadcn-svelte button size) */
		size?: "default" | "xs" | "sm" | "lg" | "icon" | "icon-xs" | "icon-sm" | "icon-lg";
		/** Whether the button is disabled */
		disabled?: boolean;
		/** Click handler */
		onclick?: (e: MouseEvent) => void;
		/** Additional CSS class */
		class?: string;
		/** Custom content snippet (replaces icon + label) */
		children?: Snippet;
	}

	let {
		icon,
		label,
		variant = "secondary",
		size = "default",
		disabled = false,
		onclick,
		class: className,
		children,
	}: ActionButtonProps = $props();

	// Resolve icon component for rendering
	let IconComponent = $derived(icon);
</script>

<!--
  Visual parity: matches Dokploy's Button usage exactly.
  Home page: <Button variant="secondary" className="w-fit">
  Projects page: <Button><PlusIcon className="h-4 w-4" />Create Project</Button>
  Same icon sizing "size-4", same gap from Button's default gap-1.5.
-->
<Button {variant} {size} {disabled} {onclick} class={cn("gap-1.5", className)}>
	{#if children}
		{@render children()}
	{:else}
		{#if IconComponent}
			<IconComponent class="size-4" />
		{/if}
		{label}
	{/if}
</Button>
