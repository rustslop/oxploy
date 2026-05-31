<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/docker/logs/docker-logs-id.tsx (handleCopy pattern)
  //! and: dokploy/apps/dokploy/components/dashboard/settings/api/add-api-key.tsx (copy button pattern)

  A button that copies text to the clipboard and shows visual feedback.
  Visual parity: matches Dokploy's copy button pattern exactly — same Copy/Check icon toggle,
  same Button variant, same 2-second feedback timeout, same toast notification.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import CopyIcon from "@lucide/svelte/icons/copy";
	import CheckIcon from "@lucide/svelte/icons/check";
	import type { Snippet } from "svelte";
	import type { ButtonVariant, ButtonSize } from "$lib/components/ui/button/button.svelte";

	// -- Props ---------------------------------------------------------------

	export interface CopyButtonProps {
		/** The text to copy to the clipboard */
		value: string;
		/** Toast message shown on successful copy (empty string to suppress toast) */
		toastMessage?: string;
		/** Duration in ms to show the check icon after copying (default: 2000) */
		feedbackDuration?: number;
		/** Button variant (default: "ghost") */
		variant?: ButtonVariant;
		/** Button size (default: "icon") */
		size?: ButtonSize;
		/** Whether the button is disabled */
		disabled?: boolean;
		/** Tooltip text shown on hover (default: "Copy to clipboard") */
		tooltip?: string;
		/** Additional CSS class */
		class?: string;
		/** Accessible label for the button (default: "Copy to clipboard") */
		ariaLabel?: string;
		/** Custom button content — receives copied state as children snippet */
		children?: Snippet<[boolean]>;
	}

	let {
		value,
		toastMessage = "Copied to clipboard",
		feedbackDuration = 2000,
		variant = "ghost",
		size = "icon",
		disabled = false,
		tooltip = "Copy to clipboard",
		class: className = "",
		ariaLabel = "Copy to clipboard",
		children,
	}: CopyButtonProps = $props();

	// -- State ---------------------------------------------------------------

	let copied = $state(false);

	// -- Handlers ------------------------------------------------------------

	async function handleCopy() {
		if (disabled || copied) return;
		try {
			await navigator.clipboard.writeText(value);
			copied = true;
			if (toastMessage) {
				const { toast } = await import("svelte-sonner");
				toast.success(toastMessage);
			}
			setTimeout(() => {
				copied = false;
			}, feedbackDuration);
		} catch {
			// Fallback: use execCommand for older browsers or insecure contexts
			try {
				const textarea = document.createElement("textarea");
				textarea.value = value;
				textarea.style.position = "fixed";
				textarea.style.opacity = "0";
				document.body.appendChild(textarea);
				textarea.select();
				document.execCommand("copy");
				document.body.removeChild(textarea);
				copied = true;
				if (toastMessage) {
					const { toast } = await import("svelte-sonner");
					toast.success(toastMessage);
				}
				setTimeout(() => {
					copied = false;
				}, feedbackDuration);
			} catch {
				// Silent fail — clipboard API unavailable
			}
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's copy button pattern exactly.
  In Dokploy: <Button><Copy className="size-4" /></Button> toggles to
  <Check className="size-4" /> for 2 seconds after copying.
-->
<Button
	{variant}
	{size}
	{disabled}
	title={tooltip}
	aria-label={ariaLabel}
	class={cn("shrink-0", className)}
	onclick={handleCopy}
>
	{#if children}
		{@render children(copied)}
	{:else}
		{#if copied}
			<CheckIcon class="size-4" />
		{:else}
			<CopyIcon class="size-4" />
		{/if}
	{/if}
</Button>
