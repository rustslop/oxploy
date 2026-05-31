<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/dialog-action.tsx (extended with type-to-confirm)
  //! Pattern references:
  //!   - dokploy/apps/dokploy/components/dashboard/projects/show.tsx (delete project with AlertDialog)
  //!   - dokploy/apps/dokploy/components/dashboard/docker/remove/remove-container.tsx (remove with confirm)
  //!   - dokploy/apps/dokploy/components/dashboard/shared/rebuild-database.tsx (danger zone + destructive action)

  Destructive-action confirmation dialog with type-to-confirm safety mechanism.
  Visual parity: matches Dokploy's destructive AlertDialog patterns exactly —
  same destructive styling, same "bg-yellow-50 dark:bg-yellow-950" warning blocks,
  same AlertTriangle icon, same disabled state until confirmation text matches.

  Usage:
    <DeleteDialog
      confirmText="my-project"
      ondelete={() => deleteProject(id)}
    >
      <Button variant="destructive"><Trash2 /> Delete</Button>
    </DeleteDialog>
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
	import { Input } from "$lib/components/ui/input";
	import TriangleAlert from "@lucide/svelte/icons/triangle-alert";
	import type { Snippet } from "svelte";

	// ── Props ────────────────────────────────────────────────────────────

	export interface DeleteDialogProps {
		/** Dialog title (default: "Are you absolutely sure?") */
		title?: string;
		/** Dialog description explaining the consequences */
		description?: string;
		/**
		 * Text the user must type to enable the delete button.
		 * When provided, shows a type-to-confirm input.
		 * When omitted, the delete button is always enabled (not disabled).
		 */
		confirmText?: string;
		/** Callback when the user confirms deletion */
		ondelete: () => void;
		/** Whether the delete button is disabled independently of the confirmation check */
		disabled?: boolean;
		/** Custom label for the delete button (default: "Delete") */
		deleteLabel?: string;
		/** Custom label for the cancel button (default: "Cancel") */
		cancelLabel?: string;
		/** Placeholder text for the confirmation input (default: 'Type "{confirmText}" to confirm') */
		inputPlaceholder?: string;
		/** Whether the dialog is open (controlled mode) */
		open?: boolean;
		/** Callback when open state changes (for controlled mode) */
		onopenchange?: (open: boolean) => void;
		/** Trigger element — renders as the dialog trigger */
		children: Snippet;
		/**
		 * Optional warning message rendered in a yellow warning block.
		 * Matches Dokploy's pattern from projects/show.tsx:
		 * "flex flex-row gap-4 rounded-lg bg-yellow-50 p-2 dark:bg-yellow-950"
		 */
		warning?: string;
	}

	let {
		title = "Are you absolutely sure?",
		description = "This action cannot be undone.",
		confirmText,
		ondelete,
		disabled = false,
		deleteLabel = "Delete",
		cancelLabel = "Cancel",
		inputPlaceholder,
		open = $bindable(false),
		onopenchange,
		children,
		warning,
	}: DeleteDialogProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let confirmInput = $state("");

	// ── Derived ──────────────────────────────────────────────────────────

	let confirmMatches = $derived(
		!confirmText || confirmInput === confirmText,
	);

	let placeholder = $derived(
		inputPlaceholder ?? (confirmText ? `Type "${confirmText}" to confirm` : ""),
	);

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleOpenChange(value: boolean) {
		open = value;
		onopenchange?.(value);
		if (!value) {
			confirmInput = "";
		}
	}

	function handleDelete() {
		if (!confirmMatches || disabled) return;
		ondelete();
		confirmInput = "";
		handleOpenChange(false);
	}
</script>

<!--
  Visual parity: matches Dokploy's destructive AlertDialog patterns exactly.
  Delete dialog uses:
  - Same AlertDialog structure as DialogAction
  - Same "bg-yellow-50 dark:bg-yellow-950" warning block from projects/show.tsx
  - AlertTriangle icon in destructive red
  - Destructive-styled action button (default from AlertDialogAction)
  - Type-to-confirm input with matching validation
-->
<AlertDialog bind:open onOpenChange={handleOpenChange}>
	<AlertDialogTrigger>
		{@render children()}
	</AlertDialogTrigger>
	<AlertDialogContent>
		<AlertDialogHeader>
			<AlertDialogTitle class="flex items-center gap-2">
				<TriangleAlert class="h-5 w-5 text-destructive" />
				{title}
			</AlertDialogTitle>
			<AlertDialogDescription>
				{description}
			</AlertDialogDescription>
		</AlertDialogHeader>

		{#if warning}
			<!--
			  Visual parity: matches Dokploy's warning block from projects/show.tsx exactly:
			  "flex flex-row gap-4 rounded-lg bg-yellow-50 p-2 dark:bg-yellow-950"
			-->
			<div class="flex flex-row gap-4 rounded-lg bg-yellow-50 p-2 dark:bg-yellow-950">
				<TriangleAlert class="text-yellow-600 dark:text-yellow-400 shrink-0" />
				<span class="text-sm text-yellow-600 dark:text-yellow-400">
					{warning}
				</span>
			</div>
		{/if}

		{#if confirmText}
			<div class="space-y-2">
				<label for="delete-confirm-input" class="text-sm font-medium">
					Type <span class="font-mono bg-muted px-1.5 py-0.5 rounded">{confirmText}</span> to confirm
				</label>
				<Input
					id="delete-confirm-input"
					bind:value={confirmInput}
					placeholder={placeholder}
					autocomplete="off"
				/>
			</div>
		{/if}

		<AlertDialogFooter>
			<AlertDialogCancel>
				{cancelLabel}
			</AlertDialogCancel>
			<AlertDialogAction
				onclick={handleDelete}
				disabled={disabled || !confirmMatches}
			>
				{deleteLabel}
			</AlertDialogAction>
		</AlertDialogFooter>
	</AlertDialogContent>
</AlertDialog>
