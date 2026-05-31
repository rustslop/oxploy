<!--
  //! Maps to: dokploy/apps/dokploy/pages/_error.tsx
  //! References: dokploy/apps/dokploy/components/shared/alert-block.tsx (error variant)
  //! Used in: page-level error boundaries and section-level error isolation

  Error boundary component that catches rendering errors in children and
  displays a fallback UI with the error message and a retry button.
  Visual parity: matches Dokploy's _error.tsx error display pattern —
  same centered layout, same text-7xl status code, same text-muted-foreground
  description, same secondary button with home icon.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import AlertBlock from "./AlertBlock.svelte";
	import RetryButton from "./RetryButton.svelte";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ErrorBoundaryProps {
		/** HTTP-like status code to display (default 400) */
		statusCode?: number;
		/** Title text shown above the error message */
		title?: string;
		/** Error object or error message string */
		error?: Error | string | null;
		/** Callback fired when the user clicks retry */
		onRetry?: () => void;
		/** Whether to show the full-page centered layout (default false = inline) */
		fullPage?: boolean;
		/** Additional CSS class */
		class?: string;
		/** Custom fallback snippet (overrides default error display) */
		fallback?: Snippet<[error: Error | string | null, retry: () => void]>;
		/** Children to render when there is no error */
		children: Snippet;
	}

	let {
		statusCode = 400,
		title,
		error = null,
		onRetry,
		fullPage = false,
		class: className,
		fallback,
		children,
	}: ErrorBoundaryProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let hasError = $state(false);
	let caughtError: Error | string | null = $state(null);

	// Propagate external error into internal state
	$effect(() => {
		if (error !== undefined) {
			hasError = !!error;
			caughtError = error;
		}
	});

	/**
	 * Extract a display message from an error value.
	 * Matches Dokploy's pattern of showing error.message or raw string.
	 */
	function getErrorMessage(err: Error | string | null): string {
		if (err instanceof Error) return err.message;
		if (typeof err === "string") return err;
		return "An unexpected error occurred.";
	}

	let errorMessage = $derived(getErrorMessage(caughtError));

	/**
	 * Default title text. Matches Dokploy's _error.tsx which shows
	 * "Sorry, we couldn't find your page." for 404 and
	 * "Oops, something went wrong." for others.
	 */
	let displayTitle = $derived(
		title ?? (statusCode === 404
			? "Sorry, we couldn't find your page."
			: "Oops, something went wrong."),
	);

	/**
	 * Retry handler: resets the error state and calls the external onRetry.
	 */
	function handleRetry(): void {
		hasError = false;
		caughtError = null;
		onRetry?.();
	}
</script>

{#if hasError}
	{#if fallback}
		{@render fallback(caughtError, handleRetry)}
	{:else if fullPage}
		<!--
			Full-page error layout.
			Visual parity: matches Dokploy's _error.tsx exactly —
			same h-screen, same max-w-[50rem] centered, same text-7xl font-bold
			text-primary status code, same text-muted-foreground description,
			same secondary button with chevron-left icon.
		-->
		<div class={cn("h-screen", className)}>
			<div class="max-w-[50rem] flex flex-col mx-auto size-full">
				<main id="content">
					<div class="text-center py-10 px-4 sm:px-6 lg:px-8">
						<h1 class="block text-7xl font-bold text-primary sm:text-9xl">
							{statusCode}
						</h1>
						<p class="mt-3 text-muted-foreground">{displayTitle}</p>
						<div class="mt-3">
							<AlertBlock type="error">{errorMessage}</AlertBlock>
						</div>
						<div class="mt-5 flex flex-col justify-center items-center gap-2 sm:flex-row sm:gap-3">
							<RetryButton onRetry={handleRetry} variant="secondary">
								Go to homepage
							</RetryButton>
						</div>
					</div>
				</main>
			</div>
		</div>
	{:else}
		<!--
			Inline error layout.
			Visual parity: matches Dokploy's AlertBlock type="error" pattern
			used throughout form submissions (update-database-password, register,
			sign-in). Same flex-row gap-2 rounded-lg bg-red-50 dark:bg-red-950
			with AlertTriangle icon.
		-->
		<div class={cn("flex flex-col gap-4", className)}>
			<AlertBlock type="error">{errorMessage}</AlertBlock>
			{#if onRetry}
				<div class="flex justify-start">
					<RetryButton onRetry={handleRetry} />
				</div>
			{/if}
		</div>
	{/if}
{:else}
	{@render children()}
{/if}
