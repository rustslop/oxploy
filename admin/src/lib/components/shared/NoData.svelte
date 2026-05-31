<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/swarm/applications/show-applications.tsx
  //!   ("No data found" span when data is null/empty)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/docker/mounts/show-container-mounts.tsx
  //!   ("No mounts found for this container." text)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/docker/networks/show-container-networks.tsx
  //!   ("No networks found for this container." text)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/settings/users/add-permissions.tsx
  //!   ("No projects found", "No environments found", "No services found", etc.)
  //! Also maps to: dokploy/apps/dokploy/components/shared/tag-selector.tsx (CommandEmpty)

  Simple no-data display for inline empty states.
  Visual parity: matches Dokploy's "No data found" and "No X found" inline patterns exactly —
  same "text-sm text-muted-foreground" text styling,
  same centered flex layout when used standalone.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import Inbox from "@lucide/svelte/icons/inbox";
	import type { Snippet } from "svelte";
	import type { Component } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface NoDataProps {
		/** Message to display (default "No data found.", matches Dokploy) */
		message?: string;
		/** Optional icon component (defaults to Inbox) */
		icon?: Component;
		/** Whether to show the icon (default true) */
		showIcon?: boolean;
		/** Whether to use compact layout (no vertical centering, default false) */
		compact?: boolean;
		/** Additional CSS class */
		class?: string;
		/** Custom content snippet (overrides default message/icon) */
		children?: Snippet;
	}

	let {
		message = "No data found.",
		icon = Inbox,
		showIcon = true,
		compact = false,
		class: className,
		children,
	}: NoDataProps = $props();

	// Resolve the icon component for template rendering
	let IconComponent = $derived(icon ?? Inbox);
</script>

<!--
  Visual parity: matches Dokploy's inline "No data found" patterns exactly.
  show-applications.tsx uses: "text-sm w-full flex text-center justify-center items-center"
  mounts uses: "text-sm text-muted-foreground"
  tag-selector CommandEmpty uses: "flex flex-col items-center gap-2 py-1" with
  "text-sm text-muted-foreground" text.
  add-permissions.tsx uses: centered "text-sm text-muted-foreground" for all no-data states.
-->
{#if children}
	{@render children()}
{:else}
	<div
		class={cn(
			"flex items-center justify-center text-sm text-muted-foreground",
			!compact && "flex-col gap-2 py-6",
			compact && "gap-2",
			className,
		)}
	>
		{#if showIcon && !compact}
			<IconComponent class="size-6 text-muted-foreground/50" />
		{/if}
		<span>{message}</span>
	</div>
{/if}
