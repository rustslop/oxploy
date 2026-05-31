<!--
  //! Maps to: dokploy/apps/dokploy/components/ui/button.tsx (Loader2 pattern),
  //!          dokploy/apps/dokploy/components/shared/drawer-logs.tsx (loading spinner),
  //!          dokploy/apps/dokploy/components/dashboard/swarm/monitoring-card.tsx (loading state),
  //!          Used in: every loading state across the admin SPA

  Loading spinner component wrapping the Lucide Loader2 icon with animate-spin.
  Visual parity: matches Dokploy's ubiquitous Loader2 className="animate-spin" pattern
  used throughout the app — same icon, same animation, same size variants.
  Dokploy consistently uses Loader2 for all loading states (button loading,
  page loading, data fetching, form submission).
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Loader2 } from "lucide-svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export type SpinnerSize = "sm" | "md" | "lg" | "xl";

	export interface SpinnerProps {
		/** Size of the spinner (default "md") */
		size?: SpinnerSize;
		/** Additional CSS class */
		class?: string;
	}

	let {
		size = "md",
		class: className,
	}: SpinnerProps = $props();

	// ── Size class map (matches Dokploy's Loader2 size patterns) ──────────
	// Dokploy uses: size-4 (buttons, inline), size-6 (centred loaders), size-8 (full-page)

	const sizeClasses: Record<SpinnerSize, string> = {
		sm: "size-4",
		md: "size-6",
		lg: "size-8",
		xl: "size-10",
	};
</script>

<!--
  Visual parity: matches Dokploy's Loader2 pattern exactly.
  Same animate-spin class, same sizes used across the app:
  - size-4 for buttons and inline loading (button.tsx, monitoring-card.tsx)
  - size-6 for centred content loading (drawer-logs.tsx, enterprise-feature-gate.tsx)
  - size-8 for full-page loading (show-nodes.tsx)
-->
<Loader2 class={cn("animate-spin", sizeClasses[size], className)} />
