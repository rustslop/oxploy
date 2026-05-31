<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/alert-block.tsx (error variant)
  //! References: dokploy/apps/dokploy/pages/register.tsx (inline error pattern),
  //!             dokploy/apps/dokploy/components/shared/update-database-password.tsx
  //! Used in: form submissions, API error displays, mutation error feedback

  Error alert component for displaying error messages with an optional retry button.
  Visual parity: matches Dokploy's inline error pattern from register.tsx —
  same flex-row items-center gap-2 rounded-lg bg-red-50 p-2 dark:bg-red-950,
  same AlertTriangle icon in text-red-600 dark:text-red-400,
  same text-sm error message styling.
  Also matches the AlertBlock type="error" usage pattern from update-database-password.tsx
  where {error && <AlertBlock type="error">{error}</AlertBlock>} appears above forms.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import TriangleAlert from "@lucide/svelte/icons/triangle-alert";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ErrorAlertProps {
		/** The error message to display (string or Error object) */
		message: Error | string | null | undefined;
		/** Optional title displayed above the error message */
		title?: string;
		/** Callback fired when the retry button is clicked */
		onRetry?: () => void;
		/** Label for the retry button (default "Retry") */
		retryLabel?: string;
		/** Whether a retry operation is currently in progress */
		isRetrying?: boolean;
		/** Whether to show the retry button (default true when onRetry is provided) */
		showRetry?: boolean;
		/** Whether to show the alert icon (default true) */
		showIcon?: boolean;
		/** Additional CSS class */
		class?: string;
		/** Custom content snippet (overrides default message display) */
		children?: Snippet;
	}

	let {
		message,
		title,
		onRetry,
		retryLabel = "Retry",
		isRetrying = false,
		showRetry = true,
		showIcon = true,
		class: className,
		children,
	}: ErrorAlertProps = $props();

	// ── Helpers ──────────────────────────────────────────────────────────

	/**
	 * Extract a display message from the error value.
	 * Matches Dokploy's pattern: error.message || "An error occurred".
	 */
	function getErrorMessage(err: Error | string | null | undefined): string {
		if (err instanceof Error) return err.message;
		if (typeof err === "string") return err;
		return "An error occurred";
	}

	// ── Derived ──────────────────────────────────────────────────────────

	let displayMessage = $derived(getErrorMessage(message));

	/** Whether to actually show the retry button */
	let showRetryButton = $derived(showRetry && !!onRetry);
</script>

{#if message}
	<!--
		Visual parity: matches Dokploy's register.tsx inline error pattern exactly.
		Same flex-row items-center gap-2 rounded-lg bg-red-50 p-2 dark:bg-red-950,
		same AlertTriangle in text-red-600 dark:text-red-400,
		same text-sm styling. Also matches the AlertBlock type="error" variant
		from update-database-password.tsx.
	-->
	<div
		class={cn(
			"flex items-start flex-row gap-4 rounded-lg p-2",
			"bg-red-50 dark:bg-red-950 text-red-600 dark:text-red-400",
			className,
		)}
	>
		{#if showIcon}
			<div class="flex-shrink-0 mt-0.5">
				<TriangleAlert class="text-current" />
			</div>
		{/if}
		<div class="flex-1 min-w-0 flex flex-col gap-2">
			{#if title}
				<span class="text-sm font-medium text-current">{title}</span>
			{/if}
			{#if children}
				{@render children()}
			{:else}
				<span class="text-sm text-current break-words overflow-wrap-anywhere whitespace-pre-wrap">
					{displayMessage}
				</span>
			{/if}
			{#if showRetryButton}
				<div class="mt-1">
					<Button
						variant="outline"
						size="sm"
						disabled={isRetrying}
						onclick={onRetry}
						class="flex flex-row gap-2 text-current border-current/20 hover:bg-red-100 dark:hover:bg-red-900"
					>
						{#if isRetrying}
							<Loader2 class="size-3.5 animate-spin" />
						{/if}
						{retryLabel}
					</Button>
				</div>
			{/if}
		</div>
	</div>
{/if}
