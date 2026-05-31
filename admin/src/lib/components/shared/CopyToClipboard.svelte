<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/toggle-visibility-input.tsx (copy wrapper pattern)
  //! and: dokploy/apps/dokploy/components/dashboard/settings/servers/setup-server.tsx (copyToClipboard utility)
  //! and: dokploy/apps/dokploy/components/dashboard/settings/servers/welcome-stripe/create-ssh-key.tsx (inline copy)

  A wrapper component that adds copy-to-clipboard functionality to any content.
  Visual parity: matches Dokploy's copy wrapper pattern exactly — same flex layout,
  same Clipboard icon button, same toast feedback, same relative positioning for overlay buttons.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import ClipboardIcon from "@lucide/svelte/icons/clipboard";
	import CheckIcon from "@lucide/svelte/icons/check";
	import type { Snippet } from "svelte";
	import type { ButtonVariant } from "$lib/components/ui/button/button.svelte";

	// -- Props ---------------------------------------------------------------

	export interface CopyToClipboardProps {
		/** The text to copy to the clipboard */
		value: string;
		/** Toast message shown on successful copy (empty string to suppress toast) */
		toastMessage?: string;
		/** Duration in ms to show the check icon after copying (default: 2000) */
		feedbackDuration?: number;
		/** Button variant for the copy button (default: "secondary") */
		buttonVariant?: ButtonVariant;
		/** Whether the copy button is disabled */
		disabled?: boolean;
		/** Show the copy button inline with content or as an overlay (default: "inline") */
		position?: "inline" | "overlay";
		/** Additional CSS class for the wrapper */
		class?: string;
		/** Additional CSS class for the copy button */
		buttonClass?: string;
		/** Content to wrap — receives copied state and copy function as children snippet */
		children: Snippet<[boolean, () => Promise<void>]>;
	}

	let {
		value,
		toastMessage = "Copied to clipboard",
		feedbackDuration = 2000,
		buttonVariant = "secondary",
		disabled = false,
		position = "inline",
		class: className = "",
		buttonClass = "",
		children,
	}: CopyToClipboardProps = $props();

	// -- State ---------------------------------------------------------------

	let copied = $state(false);

	// -- Handlers ------------------------------------------------------------

	async function copyToClipboard() {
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
  Visual parity: matches Dokploy's copy wrapper patterns exactly.

  Inline mode: matches toggle-visibility-input.tsx — flex row with content + clipboard button,
  same space-x-2 gap, same secondary variant button with Clipboard/size-4 icon.

  Overlay mode: matches create-ssh-key.tsx — relative wrapper with absolute-positioned
  copy button at right-2 top-2, same ghost button with icon toggle (Copy -> Check).
-->
{#if position === "overlay"}
	<div class={cn("relative", className)}>
		{@render children(copied, copyToClipboard)}
		<Button
			variant="ghost"
			size="icon-xs"
			class={cn(
				"absolute right-2 top-2",
				buttonClass,
			)}
			disabled={disabled}
			onclick={copyToClipboard}
			aria-label="Copy to clipboard"
		>
			{#if copied}
				<CheckIcon class="size-4 text-muted-foreground" />
			{:else}
				<ClipboardIcon class="size-4 text-muted-foreground" />
			{/if}
		</Button>
	</div>
{:else}
	<!--
	  Inline layout: matches Dokploy's toggle-visibility-input.tsx exactly —
	  flex w-full items-center space-x-2 wrapper with content + clipboard button.
	-->
	<div class={cn("flex w-full items-center space-x-2", className)}>
		<div class="flex-1 min-w-0">
			{@render children(copied, copyToClipboard)}
		</div>
		<Button
			variant={buttonVariant}
			size="icon"
			class={cn("shrink-0", buttonClass)}
			disabled={disabled}
			onclick={copyToClipboard}
			aria-label="Copy to clipboard"
		>
			{#if copied}
				<CheckIcon class="size-4 text-muted-foreground" />
			{:else}
				<ClipboardIcon class="size-4 text-muted-foreground" />
			{/if}
		</Button>
	</div>
{/if}
