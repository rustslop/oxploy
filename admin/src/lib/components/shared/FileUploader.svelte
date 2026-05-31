<!--
  FileUploader — drag-and-drop file upload with progress indication.
  Maps to: dokploy/apps/dokploy/components/dashboard/docker/upload/upload-file-modal.tsx
           dokploy/apps/dokploy/components/dashboard/application/general/generic/save-drag-n-drop.tsx

  Combines DropZone with:
  - File selection state & preview (name, size)
  - Upload progress bar
  - Remove / clear selected file
  - Error state display
  - Submit callback with the selected File

  Visual parity: matches Dokploy's file upload UI patterns exactly:
  - DropZone for drag-drop
  - File info row: text-sm text-muted-foreground + ghost Remove button
  - Progress bar from shadcn-svelte Progress
  - Submit button with loading spinner
-->
<script lang="ts">
	import { Upload, TrashIcon, Loader2, X } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Progress } from "$lib/components/ui/progress";
	import DropZone from "./DropZone.svelte";
	import { cn } from "$lib/utils.js";

	/**
	 * Upload status enum for tracking the upload lifecycle.
	 */
	export type UploadStatus = "idle" | "selecting" | "uploading" | "success" | "error";

	/**
	 * Props for the FileUploader component.
	 */
	export interface FileUploaderProps {
		/** Message displayed inside the drop zone */
		dropMessage?: string;
		/** HTML `accept` attribute for file filtering (e.g. ".zip,image/*") */
		accept?: string;
		/** Whether to allow multiple files */
		multiple?: boolean;
		/** Whether the upload is currently in progress (controlled mode) */
		uploading?: boolean;
		/** Upload progress percentage (0-100), used when `uploading` is true */
		progress?: number;
		/** Error message to display */
		error?: string | null;
		/** Label for the submit button */
		submitLabel?: string;
		/** Whether to show the submit button (default: true) */
		showSubmit?: boolean;
		/** Whether the submit button is disabled */
		disabled?: boolean;
		/** Additional CSS class for the wrapper */
		class?: string;
		/** Called when a file is selected or cleared */
		onFileChange?: (file: File | null) => void;
		/** Called when the user triggers upload / submit */
		onSubmit?: (file: File) => void;
		/** Called when the user clicks remove on the selected file */
		onRemove?: () => void;
	}

	let {
		dropMessage = "Drop files or click here",
		accept,
		multiple = false,
		uploading = false,
		progress = 0,
		error = null,
		submitLabel = "Upload",
		showSubmit = true,
		disabled = false,
		class: className,
		onFileChange,
		onSubmit,
		onRemove,
	}: FileUploaderProps = $props();

	let selectedFile: File | null = $state(null);

	/** Format file size as human-readable string */
	function formatFileSize(bytes: number): string {
		if (bytes < 1024) return `${bytes} bytes`;
		if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(2)} KB`;
		return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
	}

	/** Derived: human-readable file size string */
	let fileSize = $derived.by(() => {
		if (!selectedFile) return "";
		return formatFileSize(selectedFile.size);
	});

	/** Derived: whether the submit button should be disabled */
	let submitDisabled = $derived(
		!selectedFile || uploading || disabled,
	);

	/** Handle file selection from DropZone */
	function handleFiles(files: FileList | null) {
		if (files && files.length > 0) {
			selectedFile = files[0];
			onFileChange?.(selectedFile);
		} else {
			// null from drag-over reset — do not clear the file
		}
	}

	/** Remove the selected file */
	function handleRemove() {
		selectedFile = null;
		onFileChange?.(null);
		onRemove?.();
	}

	/** Submit the selected file */
	function handleSubmit() {
		if (selectedFile && onSubmit) {
			onSubmit(selectedFile);
		}
	}
</script>

<div class={cn("flex flex-col gap-4", className)}>
	<!-- Drop zone -->
	<DropZone
		{dropMessage}
		{accept}
		{multiple}
		onChange={handleFiles}
	/>

	<!-- Selected file preview -->
	{#if selectedFile}
		<div class="flex items-center gap-2 p-2 bg-muted rounded-md">
			<span class="text-sm text-muted-foreground flex-1">
				{selectedFile.name} ({fileSize})
			</span>
			<Button
				type="button"
				variant="ghost"
				size="sm"
				onclick={handleRemove}
			>
				<TrashIcon class="w-4 h-4 text-muted-foreground" />
			</Button>
		</div>
	{/if}

	<!-- Upload progress -->
	{#if uploading}
		<div class="space-y-1">
			<Progress value={progress} class="h-2" />
			<p class="text-xs text-muted-foreground text-center">
				{progress}%
			</p>
		</div>
	{/if}

	<!-- Error state -->
	{#if error}
		<div class="flex items-center gap-2 p-3 bg-destructive/10 border border-destructive/20 rounded-md text-sm text-destructive">
			<X class="size-4 shrink-0" />
			<span>{error}</span>
		</div>
	{/if}

	<!-- Submit button -->
	{#if showSubmit}
		<div class="flex flex-row justify-end">
			<Button
				type="button"
				class="w-fit"
				disabled={submitDisabled}
				onclick={handleSubmit}
			>
				{#if uploading}
					<Loader2 class="size-4 mr-2 animate-spin" />
					Uploading...
				{:else}
					<Upload class="size-4 mr-2" />
					{submitLabel}
				{/if}
			</Button>
		</div>
	{/if}
</div>
