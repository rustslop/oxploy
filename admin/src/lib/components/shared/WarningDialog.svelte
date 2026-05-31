<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/web-server/update-webserver.tsx (warning dialog pattern)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/projects/show.tsx (warning with AlertTriangle)
  //! Also maps to: dokploy/apps/dokploy/components/shared/alert-block.tsx (warning icon/color pattern)

  Warning dialog for potentially dangerous actions that are not outright destructive.
  Shows a warning with Proceed/Cancel buttons.
  Visual parity: matches Dokploy's warning dialog patterns exactly —
  same "bg-yellow-50 dark:bg-yellow-950" warning block,
  same AlertTriangle icon, same proceed button styling,
  same optional description bullet lists from rebuild-database.tsx.

  Usage:
    <WarningDialog
      title="Services will restart"
      description="All running services will be temporarily unavailable."
      onproceed={() => restartServices()}
    >
      <Button variant="outline">Restart Services</Button>
    </WarningDialog>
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
	import TriangleAlert from "@lucide/svelte/icons/triangle-alert";
	import type { Snippet } from "svelte";

	// ── Props ────────────────────────────────────────────────────────────

	export interface WarningDialogProps {
		/** Dialog title (default: "Are you sure you want to proceed?") */
		title?: string;
		/** Warning message displayed in the yellow warning block */
		warning?: string;
		/**
		 * Dialog description shown below the title.
		 * Can be plain text or, when used with the children snippet,
		 * a summary line before rich content.
		 */
		description?: string;
		/** Callback when the user clicks Proceed */
		onproceed: () => void;
		/** Whether the proceed button is disabled */
		disabled?: boolean;
		/** Custom label for the proceed button (default: "Proceed") */
		proceedLabel?: string;
		/** Custom label for the cancel button (default: "Cancel") */
		cancelLabel?: string;
		/** Whether the dialog is open (controlled mode) */
		open?: boolean;
		/** Callback when open state changes (for controlled mode) */
		onopenchange?: (open: boolean) => void;
		/** Trigger element — renders as the dialog trigger */
		children: Snippet;
		/**
		 * Optional custom content rendered between the warning block and the footer.
		 * Useful for bullet lists (like rebuild-database.tsx) or status indicators.
		 */
		content?: Snippet;
	}

	let {
		title = "Are you sure you want to proceed?",
		warning,
		description,
		onproceed,
		disabled = false,
		proceedLabel = "Proceed",
		cancelLabel = "Cancel",
		open = $bindable(false),
		onopenchange,
		children,
		content,
	}: WarningDialogProps = $props();

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleOpenChange(value: boolean) {
		open = value;
		onopenchange?.(value);
	}

	function handleProceed() {
		onproceed();
		handleOpenChange(false);
	}
</script>

<!--
  Visual parity: matches Dokploy's warning dialog patterns exactly.
  Warning dialogs use:
  - AlertTriangle icon in warning title (from update-webserver.tsx, projects/show.tsx)
  - Same "bg-yellow-50 dark:bg-yellow-950" warning block pattern
  - AlertDialogAction for proceed button (secondary style, not destructive)
  - Same header/footer layout as DialogAction
-->
<AlertDialog bind:open onOpenChange={handleOpenChange}>
	<AlertDialogTrigger>
		{@render children()}
	</AlertDialogTrigger>
	<AlertDialogContent>
		<AlertDialogHeader>
			<AlertDialogTitle class="flex items-center gap-2">
				<TriangleAlert class="h-5 w-5 text-yellow-600 dark:text-yellow-400" />
				{title}
			</AlertDialogTitle>
			{#if description}
				<AlertDialogDescription>
					{description}
				</AlertDialogDescription>
			{/if}
		</AlertDialogHeader>

		{#if warning}
			<!--
			  Visual parity: matches Dokploy's warning block from projects/show.tsx and
			  update-webserver.tsx exactly:
			  "flex flex-row gap-4 rounded-lg bg-yellow-50 p-2 dark:bg-yellow-950"
			-->
			<div class="flex flex-row gap-4 rounded-lg bg-yellow-50 p-2 dark:bg-yellow-950">
				<TriangleAlert class="text-yellow-600 dark:text-yellow-400 shrink-0" />
				<span class="text-sm text-yellow-600 dark:text-yellow-400">
					{warning}
				</span>
			</div>
		{/if}

		{#if content}
			{@render content()}
		{/if}

		<AlertDialogFooter>
			<AlertDialogCancel>
				{cancelLabel}
			</AlertDialogCancel>
			<AlertDialogAction
				onclick={handleProceed}
				disabled={disabled}
				class="bg-primary text-primary-foreground hover:bg-primary/80"
			>
				{proceedLabel}
			</AlertDialogAction>
		</AlertDialogFooter>
	</AlertDialogContent>
</AlertDialog>
