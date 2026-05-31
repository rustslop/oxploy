<!--
  //! Maps to: dokploy/apps/dokploy/pages/_error.tsx (retry/home button pattern)
  //! References: dokploy/apps/dokploy/components/ui/button.tsx (buttonVariants),
  //!             dokploy/apps/dokploy/pages/_error.tsx (secondary button with icon)
  //! Used in: error boundaries, error alerts, query error states, mutation failures

  Retry button component with loading state support.
  Visual parity: matches Dokploy's button usage pattern from _error.tsx —
  same secondary variant button with chevron-left icon for navigation,
  same isLoading pattern used throughout Dokploy's forms
  (Button isLoading={form.formState.isSubmitting}).
  The refresh icon is used for retry actions, matching Dokploy's
  general refresh/retry UI patterns.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import type { ButtonVariant, ButtonSize } from "$lib/components/ui/button/button.svelte";
	import RefreshCw from "@lucide/svelte/icons/refresh-cw";
	import ChevronLeft from "@lucide/svelte/icons/chevron-left";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	/** Icon to display in the button */
	export type RetryButtonIcon = "refresh" | "chevron-left" | "none";

	export interface RetryButtonProps {
		/** Callback fired when the button is clicked */
		onRetry: () => void;
		/** Button variant (default "outline") */
		variant?: ButtonVariant;
		/** Button size (default "default") */
		size?: ButtonSize;
		/** Whether a retry operation is currently in progress */
		isLoading?: boolean;
		/** Whether the button is disabled */
		disabled?: boolean;
		/** Icon to show (default "refresh") */
		icon?: RetryButtonIcon;
		/** Label text for the button (default "Retry") */
		label?: string;
		/** Whether to show the label text (default true; icon-only when false) */
		showLabel?: boolean;
		/** Additional CSS class */
		class?: string;
		/** Custom content snippet (overrides default label/icon) */
		children?: Snippet;
	}

	let {
		onRetry,
		variant = "outline",
		size = "default",
		isLoading = false,
		disabled = false,
		icon = "refresh",
		label = "Retry",
		showLabel = true,
		class: className,
		children,
	}: RetryButtonProps = $props();

	/** Resolve the icon component based on the icon prop */
	let iconComponent = $derived(
		icon === "refresh" ? RefreshCw : icon === "chevron-left" ? ChevronLeft : null,
	);

	/** Whether the button should be in icon-only mode */
	let isIconOnly = $derived(!showLabel);
</script>

{#if children}
	{@render children()}
{:else}
	<Button
		{variant}
		size={isIconOnly ? "icon" : size}
		disabled={disabled || isLoading}
		onclick={onRetry}
		class={cn("flex flex-row gap-2", className)}
	>
		{#if isLoading}
			<Loader2 class={cn("animate-spin", isIconOnly ? "size-4" : "size-3.5")} />
		{:else if iconComponent}
			{@const Icon = iconComponent}
			<Icon class={cn(isIconOnly ? "size-4" : "size-3.5")} />
		{/if}
		{#if showLabel}
			{label}
		{/if}
	</Button>
{/if}
