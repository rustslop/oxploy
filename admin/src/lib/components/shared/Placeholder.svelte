<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/projects/show.tsx (loading state)
  //!   ("Loading..." text with Loader2 spinner)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/swarm/containers/show-swarm-containers.tsx
  //!   (loading: "Loading containers..." with Loader2 spinner)
  //! Also maps to: dokploy/apps/dokploy/components/ui/skeleton.tsx (Skeleton primitive)

  Loading placeholder component with optional skeleton lines or spinner.
  Visual parity: matches Dokploy's loading patterns exactly —
  same "flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground"
  with Loader2 "animate-spin size-4" for spinner mode.
  Skeleton mode uses the shadcn-svelte Skeleton primitive with animate-pulse.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export type PlaceholderVariant = "spinner" | "skeleton" | "card" | "list";

	export interface PlaceholderProps {
		/** Placeholder variant (default "skeleton") */
		variant?: PlaceholderVariant;
		/** Text to show next to spinner (spinner variant only, default "Loading...") */
		text?: string;
		/** Whether to show text (spinner variant, default true) */
		showText?: boolean;
		/** Number of skeleton lines (skeleton/list variant, default 3) */
		lines?: number;
		/** Minimum height for the placeholder container (default "40vh") */
		minHeight?: string;
		/** Additional CSS class for the container */
		class?: string;
		/** Custom content snippet (overrides default content) */
		children?: Snippet;
	}

	let {
		variant = "skeleton",
		text = "Loading...",
		showText = true,
		lines = 3,
		minHeight = "40vh",
		class: className,
		children,
	}: PlaceholderProps = $props();
</script>

<!--
  Visual parity: matches Dokploy's loading patterns exactly.
  Projects loading: "flex flex-row gap-2 items-center justify-center text-sm
  text-muted-foreground min-h-[60vh]" with Loader2 "animate-spin size-4".
  Swarm loading: same pattern with "min-h-[40vh]".
  Skeleton: uses shadcn-svelte Skeleton with "bg-muted rounded-md animate-pulse".
-->
<div
	class={cn(
		"flex items-center justify-center",
		className,
	)}
	style="min-height: {minHeight};"
>
	{#if children}
		{@render children()}
	{:else if variant === "spinner"}
		<!--
		  Visual parity: matches Dokploy's loading spinner exactly.
		  Same flex-row, gap-2, text-sm text-muted-foreground with animate-spin Loader2.
		-->
		<div class="flex flex-row gap-2 items-center text-sm text-muted-foreground">
			{#if showText}
				<span>{text}</span>
			{/if}
			<Loader2 class="animate-spin size-4" />
		</div>
	{:else if variant === "skeleton"}
		<!--
		  Skeleton lines — mimics common loading states for text content.
		  Uses shadcn-svelte Skeleton with animate-pulse.
		-->
		<div class="w-full max-w-lg space-y-3">
			{#each Array(lines) as _, i}
				<Skeleton
					class={cn(
						"h-4",
						i === lines - 1 && "w-3/4",
					)}
				/>
			{/each}
		</div>
	{:else if variant === "card"}
		<!--
		  Card skeleton — mimics loading card placeholders.
		  Matches Dokploy's project card grid pattern.
		-->
		<div class="w-full max-w-md space-y-4">
			<Skeleton class="h-40 w-full rounded-xl" />
			<div class="space-y-2">
				<Skeleton class="h-4 w-2/3" />
				<Skeleton class="h-3 w-1/2" />
			</div>
		</div>
	{:else if variant === "list"}
		<!--
		  List skeleton — mimics loading list/table row placeholders.
		-->
		<div class="w-full space-y-3">
			{#each Array(lines) as _, i}
				<div class="flex items-center gap-3">
					<Skeleton class="size-8 rounded-full" />
					<div class="flex-1 space-y-1.5">
						<Skeleton class="h-3.5 w-3/4" />
						<Skeleton class="h-3 w-1/2" />
					</div>
				</div>
			{/each}
		</div>
	{/if}
</div>
