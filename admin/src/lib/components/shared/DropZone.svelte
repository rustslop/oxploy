<!--
  DropZone — drag-and-drop file target area.
  Maps to: dokploy/apps/dokploy/components/ui/dropzone.tsx

  Visual parity: border-2 border-dashed bg-muted/20 hover:cursor-pointer hover:border-muted-foreground/50
  with FolderIcon, same Card + CardContent wrapper, same flex-col centering.
-->
<script lang="ts">
	import { FolderIcon } from "lucide-svelte";
	import { Card, CardContent } from "$lib/components/ui/card";
	import { cn } from "$lib/utils.js";

	/**
	 * Props for the DropZone component.
	 * Mirrors Dokploy's DropzoneProps interface.
	 */
	export interface DropZoneProps {
		/** Additional CSS classes for the outer Card wrapper */
		classWrapper?: string;
		/** Additional CSS classes for the hidden file input */
		class?: string;
		/** Message shown in the center of the drop zone */
		dropMessage: string;
		/** HTML `accept` attribute for the file input (e.g. ".zip,image/*") */
		accept?: string;
		/** Whether to allow multiple file selection */
		multiple?: boolean;
		/** Called when files are selected or dropped. Null when drag-over resets. */
		onChange: (files: FileList | null) => void;
	}

	let {
		class: className,
		classWrapper,
		dropMessage,
		accept,
		multiple = false,
		onChange,
	}: DropZoneProps = $props();

	let inputRef: HTMLInputElement | null = $state(null);

	/** Handle drag over — prevent default to allow drop */
	function handleDragOver(e: DragEvent) {
		e.preventDefault();
		e.stopPropagation();
		onChange(null);
	}

	/** Handle drop — transfer files to the hidden input and emit */
	function handleDrop(e: DragEvent) {
		e.preventDefault();
		e.stopPropagation();
		if (e.dataTransfer && inputRef) {
			inputRef.files = e.dataTransfer.files;
			onChange(e.dataTransfer.files);
		}
	}

	/** Simulate a click on the hidden file input */
	function handleButtonClick() {
		inputRef?.click();
	}

	/** Handle the file input change event */
	function handleInputChange(e: Event) {
		const target = e.target as HTMLInputElement;
		onChange(target.files);
		target.value = "";
	}
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<Card
	class={cn(
		"border-2 border-dashed bg-muted/20 hover:cursor-pointer hover:border-muted-foreground/50",
		classWrapper,
	)}
>
	<CardContent
		class="flex flex-col items-center justify-center space-y-2 px-2 py-4 text-xs h-96"
		ondragover={handleDragOver}
		ondrop={handleDrop}
		onclick={handleButtonClick}
	>
		<div class="flex flex-col items-center justify-center text-muted-foreground">
			<FolderIcon class="size-6 text-muted-foreground" />
			<span class="font-medium text-xl text-center">
				{dropMessage}
			</span>
			<input
				bind:this={inputRef}
				type="file"
				{accept}
				{multiple}
				class={cn("hidden", className)}
				onchange={handleInputChange}
			/>
		</div>
	</CardContent>
</Card>
