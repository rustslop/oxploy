<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/dialog-action.tsx

  Confirmation dialog with title, description, and Confirm/Cancel buttons.
  Visual parity: matches Dokploy's DialogAction component exactly — same
  AlertDialog structure, same header/footer layout, same button text
  ("Cancel" / "Confirm"), same destructive variant support.

  Usage:
    <ConfirmDialog onconfirm={() => doSomething()}>
      <Button>Trigger</Button>
    </ConfirmDialog>
-->
<script lang="ts">
	import {
		AlertDialog,
		AlertDialogAction,
		AlertDialogCancel,
		AlertDialogContent,
		AlertDialogDescription,
		AlertDialogFooter,
		AlertDialogHeader,
		AlertDialogTitle,
		AlertDialogTrigger,
	} from "$lib/components/ui/alert-dialog";
	import type { Snippet } from "svelte";

	// ── Props ────────────────────────────────────────────────────────────

	export interface ConfirmDialogProps {
		/** Dialog title (default: "Are you absolutely sure?") */
		title?: string;
		/** Dialog description (default: "This action cannot be undone.") */
		description?: string;
		/** Callback when the user confirms */
		onconfirm: () => void;
		/** Whether the confirm button is disabled */
		disabled?: boolean;
		/** Dialog variant — "destructive" shows the action button in destructive style */
		variant?: "default" | "destructive";
		/** Custom label for the confirm button (default: "Confirm") */
		confirmLabel?: string;
		/** Custom label for the cancel button (default: "Cancel") */
		cancelLabel?: string;
		/** Whether the dialog is open (controlled mode) */
		open?: boolean;
		/** Callback when open state changes (for controlled mode) */
		onopenchange?: (open: boolean) => void;
		/** Trigger element — renders as the dialog trigger */
		children: Snippet;
	}

	let {
		title = "Are you absolutely sure?",
		description = "This action cannot be undone.",
		onconfirm,
		disabled = false,
		variant = "destructive",
		confirmLabel = "Confirm",
		cancelLabel = "Cancel",
		open = $bindable(false),
		onopenchange,
		children,
	}: ConfirmDialogProps = $props();

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleOpenChange(value: boolean) {
		open = value;
		onopenchange?.(value);
	}

	function handleConfirm() {
		onconfirm();
		handleOpenChange(false);
	}
</script>

<!--
  Visual parity: matches Dokploy's DialogAction component exactly.
  Same AlertDialog structure with Header, Title, Description, Footer.
  Action button uses destructive variant (Dokploy default).
-->
<AlertDialog bind:open onOpenChange={handleOpenChange}>
	<AlertDialogTrigger>
		{@render children()}
	</AlertDialogTrigger>
	<AlertDialogContent>
		<AlertDialogHeader>
			<AlertDialogTitle>
				{title}
			</AlertDialogTitle>
			<AlertDialogDescription>
				{description}
			</AlertDialogDescription>
		</AlertDialogHeader>
		<AlertDialogFooter>
			<AlertDialogCancel>
				{cancelLabel}
			</AlertDialogCancel>
			<AlertDialogAction
				onclick={handleConfirm}
				class={variant === "default" ? "bg-primary text-primary-foreground hover:bg-primary/80" : undefined}
			>
				{confirmLabel}
			</AlertDialogAction>
		</AlertDialogFooter>
	</AlertDialogContent>
</AlertDialog>
