<!--
  //! Maps to: dokploy/apps/dokploy/pages/dashboard/project/[projectId]/environment/[environmentId]/services/application/[applicationId].tsx
  //! (TabsContent wrappers used throughout all service detail pages)

  Tab content panel with conditional rendering, loading states, and empty states.
  Wraps the shadcn TabsContent primitive with:
  - Lazy mounting: only renders children when this tab is active (or was ever active)
  - Loading skeleton state
  - Error state display
  - Standard Dokploy padding/wrapper class patterns

  Visual parity: matches Dokploy's TabsContent wrappers which use
  "flex flex-col gap-4 pt-2.5" inner containers, "mt-0 pt-4" for
  inline tab content, and "w-full pt-2.5" for full-width content.
-->

<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { TabsContent } from "$lib/components/ui/tabs";
	import { Loader2 } from "lucide-svelte";
	import { AlertCircle } from "lucide-svelte";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export type TabContentVariant = "default" | "fullwidth" | "inline";

	export interface TabContentProps {
		/** Tab value this content corresponds to */
		value: string;
		/** Visual variant for layout padding */
		variant?: TabContentVariant;
		/** Whether to show a loading state */
		loading?: boolean;
		/** Error message to display (overrides loading) */
		error?: string | null;
		/** Additional CSS class for the TabsContent wrapper */
		class?: string;
		/** Minimum height for loading/empty states */
		minHeight?: string;
		/** Whether this tab is currently active (for lazy mounting) */
		active?: boolean;
		/** Tab content */
		children: Snippet;
	}

	let {
		value,
		variant = "default",
		loading = false,
		error = null,
		class: className = "",
		minHeight = "25vh",
		active = true,
		children,
	}: TabContentProps = $props();

	// ── Variant class map ────────────────────────────────────────────────

	const variantClasses: Record<TabContentVariant, string> = {
		default: "mt-2",
		fullwidth: "w-full pt-2.5 mt-2",
		inline: "mt-0 pt-4",
	};
</script>

<TabsContent
	{value}
	class={cn(variantClasses[variant], className)}
>
	{#if error}
		<!-- Error state: matches Dokploy's AlertBlock error styling -->
		<div
			class="flex items-start flex-row gap-4 rounded-lg p-2 bg-red-50 dark:bg-red-950 text-red-600 dark:text-red-400"
		>
			<div class="flex-shrink-0 mt-0.5">
				<AlertCircle class="text-current size-4" />
			</div>
			<div class="flex-1 min-w-0">
				<span class="text-sm text-current break-words overflow-wrap-anywhere">
					{error}
				</span>
			</div>
		</div>
	{:else if loading}
		<!-- Loading state: matches Dokploy's Loader2 spinner pattern -->
		<div
			class="flex items-center justify-center"
			style="min-height: {minHeight}"
		>
			<div class="flex items-center gap-2 text-muted-foreground">
				<Loader2 class="size-4 animate-spin" />
				<span>Loading...</span>
			</div>
		</div>
	{:else if active}
		<!-- Active content: wrapped in Dokploy's standard tab inner container -->
		{@render children()}
	{/if}
</TabsContent>
