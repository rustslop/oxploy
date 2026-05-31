<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/projects/show.tsx (no-projects empty state)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/swarm/containers/empty-states.tsx
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/settings/api/show-api-keys.tsx (no API keys)
  //! Also maps to: dokploy/apps/dokploy/components/shared/tag-selector.tsx (CommandEmpty no tags found)

  General-purpose empty state component with icon, title, description, and optional action.
  Visual parity: matches Dokploy's empty state patterns exactly —
  same "flex flex-col items-center justify-center space-y-4" layout,
  same "size-8 text-muted-foreground" icon sizing,
  same "text-center font-medium text-muted-foreground" title text,
  same muted description text below.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import Inbox from "@lucide/svelte/icons/inbox";
	import type { Snippet } from "svelte";
	import type { Component } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface EmptyStateProps {
		/** Icon component to display (defaults to Inbox) */
		icon?: Component;
		/** Title text (e.g. "No projects found") */
		title: string;
		/** Optional description text below the title */
		description?: string;
		/** Action button label (e.g. "Create project") */
		actionLabel?: string;
		/** Callback when the action button is clicked */
		onAction?: () => void;
		/** Additional CSS class for the container */
		class?: string;
		/** Custom content snippet (replaces description/action) */
		children?: Snippet;
	}

	let {
		icon = Inbox,
		title,
		description,
		actionLabel,
		onAction,
		class: className,
		children,
	}: EmptyStateProps = $props();

	// Resolve the icon component so the template can render it directly
	let IconComponent = $derived(icon ?? Inbox);
</script>

<!--
  Visual parity: matches Dokploy's empty state patterns exactly.
  Projects page uses: "mt-6 flex h-[50vh] w-full flex-col items-center justify-center space-y-4"
  with icon "size-8 self-center text-muted-foreground" and
  "text-center font-medium text-muted-foreground" title.
  API keys page uses same pattern with Button action.
  Swarm empty-states.tsx uses same centered column layout with actions.
-->
<div
	class={cn(
		"flex flex-col items-center justify-center space-y-4",
		className,
	)}
>
	<IconComponent class="size-8 text-muted-foreground" />

	<span class="text-center font-medium text-muted-foreground">
		{title}
	</span>

	{#if description}
		<p class="text-sm text-muted-foreground text-center max-w-md">
			{description}
		</p>
	{/if}

	{#if children}
		{@render children()}
	{/if}

	{#if actionLabel && onAction}
		<Button variant="outline" size="sm" onclick={onAction}>
			{actionLabel}
		</Button>
	{/if}
</div>
